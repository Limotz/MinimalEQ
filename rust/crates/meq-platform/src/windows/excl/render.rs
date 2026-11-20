//! Uscita vera in esclusiva: mix = Base( TUTTO + Σ (Corr_i(X_i) − X_i) ), poi ricampionato di
//! pochissimo per seguire la deriva degli orologi e mandato al DAC.
//!
//! Il thread d'uscita non alloca memoria e non aspetta lock: configurazione ed elenco delle app
//! si prendono con `try_lock` (se il controllo li sta cambiando proprio ora, si usa la copia di un
//! attimo prima).

use super::wasapi::{self, Com};
use crate::excl::dsp::{EqState, FilterSet, Resampler};
use crate::excl::log;
use crate::excl::ring::Track;
use parking_lot::Mutex;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Instant;
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::{CoTaskMemFree, CLSCTX_ALL};
use windows::Win32::System::Threading::WaitForSingleObject;

const E_DEVICE_INVALIDATED: u32 = 0x8889_0004;
const E_DEVICE_IN_USE: u32 = 0x8889_000A;
const E_EXCLUSIVE_NOT_ALLOWED: u32 = 0x8889_000E;
const E_BUFFER_NOT_ALIGNED: u32 = 0x8889_0019;

/// filtri pronti alla frequenza dell'uscita (si sostituiscono in blocco)
pub struct Plan {
    pub base: FilterSet,
    /// exe -> correzione del suo canale (profilo dell'app + inverso del profilo di base)
    pub corr: HashMap<String, Arc<FilterSet>>,
    /// exe -> nome del suo canale (profilo), per lo spettro di un solo profilo
    pub chan: HashMap<String, String>,
}

/// stato condiviso tra il controllo e il thread d'uscita
pub struct Shared {
    pub plan: Mutex<Arc<Plan>>,
    pub apps: Mutex<Arc<Vec<Arc<Track>>>>,
    pub stop: AtomicBool,
    pub running: AtomicBool,
    pub fatal: AtomicBool,
    pub error: Mutex<Option<String>>,
    /// ms (bit di un f32), NaN = non ancora
    latency: AtomicU32,
    pub hw_volume: AtomicBool,
    pub underruns: AtomicU64,
    /// anticipo raggiunto (frame): si riparte da lì quando l'uscita si riapre
    pub last_lead: AtomicI64,
    /// alla prima sincronizzazione vince il volume dell'uscita vera (altrimenti quello di CABLE)
    pub vol_from_dac: AtomicBool,
    /// il volume di Windows in dB (bit di un f32), NaN = non ancora
    volume_db: AtomicU32,
}

impl Shared {
    pub fn new(plan: Arc<Plan>) -> Arc<Self> {
        Arc::new(Self {
            plan: Mutex::new(plan),
            apps: Mutex::new(Arc::new(Vec::new())),
            stop: AtomicBool::new(false),
            running: AtomicBool::new(false),
            fatal: AtomicBool::new(false),
            error: Mutex::new(None),
            latency: AtomicU32::new(f32::NAN.to_bits()),
            hw_volume: AtomicBool::new(false),
            underruns: AtomicU64::new(0),
            last_lead: AtomicI64::new(0),
            vol_from_dac: AtomicBool::new(false),
            volume_db: AtomicU32::new(f32::NAN.to_bits()),
        })
    }

    pub fn volume_db(&self) -> Option<f32> {
        let v = f32::from_bits(self.volume_db.load(Ordering::Relaxed));
        v.is_finite().then_some(v)
    }

    pub fn latency_ms(&self) -> Option<f32> {
        let v = f32::from_bits(self.latency.load(Ordering::Relaxed));
        v.is_finite().then_some(v)
    }
}

// ---------- formato ----------

#[derive(Clone, Copy, Debug)]
pub struct OutFormat {
    pub rate: u32,
    pub channels: u16,
    pub container: u16,
    pub valid: u16,
    pub float: bool,
    pub mask: u32,
}

#[repr(C, align(8))]
struct Fmt([u8; 40]);

impl OutFormat {
    fn block_align(&self) -> u16 {
        self.channels * self.container / 8
    }

    fn bytes(&self) -> Fmt {
        let mut b = [0u8; 40];
        let put16 = |b: &mut [u8; 40], o: usize, v: u16| b[o..o + 2].copy_from_slice(&v.to_le_bytes());
        let put32 = |b: &mut [u8; 40], o: usize, v: u32| b[o..o + 4].copy_from_slice(&v.to_le_bytes());
        put16(&mut b, 0, 0xFFFE);
        put16(&mut b, 2, self.channels);
        put32(&mut b, 4, self.rate);
        put32(&mut b, 8, self.rate * self.block_align() as u32);
        put16(&mut b, 12, self.block_align());
        put16(&mut b, 14, self.container);
        put16(&mut b, 16, 22);
        put16(&mut b, 18, self.valid);
        put32(&mut b, 20, self.mask);
        let guid: u128 = if self.float { 0x00000003_0000_0010_8000_00aa00389b71 } else { 0x00000001_0000_0010_8000_00aa00389b71 };
        let g = windows::core::GUID::from_u128(guid);
        b[24..28].copy_from_slice(&g.data1.to_le_bytes());
        b[28..30].copy_from_slice(&g.data2.to_le_bytes());
        b[30..32].copy_from_slice(&g.data3.to_le_bytes());
        b[32..40].copy_from_slice(&g.data4);
        Fmt(b)
    }

    pub fn describe(&self) -> String {
        let bits = if self.float { "32 bit float".to_string() } else { format!("{} bit", self.valid) };
        let khz = if self.rate % 1000 == 0 {
            format!("{}", self.rate / 1000)
        } else {
            format!("{:.1}", self.rate as f64 / 1000.0)
        };
        let ch = if self.channels != 2 { format!(" · {} canali", self.channels) } else { String::new() };
        format!("{bits} · {khz} kHz{ch}")
    }

    /// il formato migliore che l'uscita accetta in esclusiva
    pub fn pick(dev: &IMMDevice) -> Result<OutFormat, String> {
        unsafe {
            let cl: IAudioClient = dev.Activate(CLSCTX_ALL, None).map_err(|_| "uscita non disponibile".to_string())?;
            let mix = cl.GetMixFormat().map_err(|_| "formato dell'uscita sconosciuto".to_string())?;
            let p = mix as *const u8;
            let tag = (p as *const u16).read_unaligned();
            let mut ch = (p.add(2) as *const u16).read_unaligned();
            let rate = (p.add(4) as *const u32).read_unaligned();
            let mask = if tag == 0xFFFE {
                (p.add(20) as *const u32).read_unaligned()
            } else if ch == 1 {
                4
            } else if ch == 2 {
                3
            } else {
                0
            };
            CoTaskMemFree(Some(mix as *const _));
            if !(1..=8).contains(&ch) {
                ch = 2;
            }
            // prima la frequenza scelta in Windows per quell'uscita, poi le più comuni
            let mut rates = vec![rate];
            for r in [48000, 44100, 96000] {
                if !rates.contains(&r) {
                    rates.push(r);
                }
            }
            for r in rates {
                for (container, valid, float) in [(32, 24, false), (24, 24, false), (32, 32, true), (32, 32, false), (16, 16, false)] {
                    let f = OutFormat { rate: r, channels: ch, container, valid, float, mask };
                    let b = f.bytes();
                    let hr = cl.IsFormatSupported(AUDCLNT_SHAREMODE_EXCLUSIVE, b.0.as_ptr() as *const WAVEFORMATEX, None);
                    if hr.0 == 0 {
                        return Ok(f);
                    }
                    if hr.0 as u32 == E_EXCLUSIVE_NOT_ALLOWED {
                        return Err("modalità esclusiva disattivata per questa uscita (Proprietà → Avanzate → «Consenti alle applicazioni il controllo esclusivo»)".into());
                    }
                }
            }
            Err("questa uscita non accetta la modalità esclusiva".into())
        }
    }
}

// ---------- volume ----------

/// Volume hardware: CABLE (che regoli con i tasti e il menu del volume) e l'uscita vera restano
/// allineati nei due sensi; il suono esce a piena scala e lo abbassa il DAC, senza perdere bit.
/// Restituisce il guadagno software: 1, oppure 0 se è muto.
fn sync_volume(cab: &IAudioEndpointVolume, dac: &IAudioEndpointVolume, last: &mut Option<(f32, bool)>, dac_first: bool) -> f32 {
    unsafe {
        let (Ok(mut cv), Ok(mut dv)) = (cab.GetMasterVolumeLevelScalar(), dac.GetMasterVolumeLevelScalar()) else { return 1.0 };
        let mut cm = cab.GetMute().map(|b| b.as_bool()).unwrap_or(false);
        let mut dm = dac.GetMute().map(|b| b.as_bool()).unwrap_or(false);
        // chi è cambiato dall'ultima volta vince; la prima volta vince l'uscita vera solo se è
        // quella che stavi già sentendo, altrimenti CABLE: il volume non salta all'accensione
        let (vol_from_dac, mute_from_dac) = match *last {
            None => (dac_first, dac_first),
            Some((lv, lm)) => ((dv - lv).abs() > 0.005 && (cv - lv).abs() <= 0.005, dm != lm && cm == lm),
        };
        if (cv - dv).abs() > 0.005 {
            if vol_from_dac {
                log::add(format!("volume: CABLE {}% -> {}% (dall'uscita)", (cv * 100.0).round(), (dv * 100.0).round()));
                let _ = cab.SetMasterVolumeLevelScalar(dv, std::ptr::null());
                cv = dv;
            } else {
                log::add(format!("volume: uscita {}% -> {}% (da Windows)", (dv * 100.0).round(), (cv * 100.0).round()));
                let _ = dac.SetMasterVolumeLevelScalar(cv, std::ptr::null());
                dv = cv;
            }
        }
        let _ = dv;
        if cm != dm {
            if mute_from_dac {
                let _ = cab.SetMute(dm, std::ptr::null());
                cm = dm;
            } else {
                let _ = dac.SetMute(cm, std::ptr::null());
                dm = cm;
            }
        }
        let _ = dm;
        *last = Some((cv, cm));
        if cm {
            0.0
        } else {
            1.0
        }
    }
}

// ---------- il thread ----------

pub fn start(shared: Arc<Shared>, master: Arc<Track>, out_id: String, cable_id: Option<String>, fmt: OutFormat) -> Option<std::thread::JoinHandle<()>> {
    shared.running.store(true, Ordering::Release);
    let s2 = Arc::clone(&shared);
    let r = std::thread::Builder::new().name("uscita esclusiva".into()).spawn(move || {
        let _com = Com::init();
        wasapi::mmcss("Pro Audio");
        wasapi::no_denormals();
        if let Err(e) = run(&s2, &master, &out_id, cable_id.as_deref(), fmt) {
            log::add(format!("uscita fermata: {e}"));
            *s2.error.lock() = Some(e);
        }
        s2.hw_volume.store(false, Ordering::Release);
        s2.running.store(false, Ordering::Release);
    });
    match r {
        Ok(h) => Some(h),
        Err(_) => {
            shared.running.store(false, Ordering::Release);
            None
        }
    }
}

fn run(sh: &Shared, master: &Track, out_id: &str, cable_id: Option<&str>, f: OutFormat) -> Result<(), String> {
    let en = wasapi::enumerator().map_err(|_| "audio di Windows non disponibile".to_string())?;
    let dev = wasapi::device(&en, out_id).ok_or("uscita non trovata")?;
    unsafe {
        let vol: Option<IAudioEndpointVolume> = cable_id
            .and_then(|c| wasapi::device(&en, c))
            .and_then(|d| d.Activate(CLSCTX_ALL, None).ok());
        // volume dell'uscita vera: se è hardware (lo regola il DAC stesso) vale anche in esclusiva
        let dvol: Option<IAudioEndpointVolume> = dev
            .Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None)
            .ok()
            .filter(|v| v.QueryHardwareSupport().map(|hw| hw & 1 != 0).unwrap_or(false));
        sh.hw_volume.store(dvol.is_some(), Ordering::Release);

        let activate = || -> Result<IAudioClient, String> { dev.Activate(CLSCTX_ALL, None).map_err(|_| "uscita non disponibile".to_string()) };
        let mut cl = activate()?;
        let (mut _def_p, mut min_p) = (0i64, 0i64);
        let _ = cl.GetDevicePeriod(Some(&mut _def_p), Some(&mut min_p));
        // 10 ms: con 5 ms un gioco che carica CPU e GPU fa arrivare il thread in ritardo e il DAC
        // suona un blocco vecchio (crepitio). 10 ms = margine doppio.
        let mut period = min_p.max(100_000);
        let fb = f.bytes();
        let fp = fb.0.as_ptr() as *const WAVEFORMATEX;
        let init = |cl: &IAudioClient, period: i64| -> u32 {
            match cl.Initialize(AUDCLNT_SHAREMODE_EXCLUSIVE, AUDCLNT_STREAMFLAGS_EVENTCALLBACK, period, period, fp, None) {
                Ok(()) => 0,
                Err(e) => wasapi::hr_of(&e),
            }
        };
        let mut hr = init(&cl, period);
        if hr == E_BUFFER_NOT_ALIGNED {
            // dimensione non allineata: si ricalcola e si riapre
            let fr = cl.GetBufferSize().unwrap_or(0);
            period = (10_000_000.0 * fr as f64 / f.rate as f64 + 0.5) as i64;
            cl = activate()?;
            hr = init(&cl, period);
        }
        // appena cambiata l'uscita predefinita le app ci mettono qualche secondo a lasciarla
        let wait = Instant::now();
        while hr == E_DEVICE_IN_USE && wait.elapsed().as_millis() < 15_000 && !sh.stop.load(Ordering::Acquire) {
            std::thread::sleep(std::time::Duration::from_millis(500));
            cl = activate()?;
            hr = init(&cl, period);
        }
        if sh.stop.load(Ordering::Acquire) {
            return Ok(());
        }
        if hr != 0 {
            sh.fatal.store(true, Ordering::Release);
            return Err(match hr {
                E_DEVICE_IN_USE => "l'uscita è occupata da un altro programma in modalità esclusiva".into(),
                E_EXCLUSIVE_NOT_ALLOWED => "modalità esclusiva disattivata per questa uscita".into(),
                _ => format!("modalità esclusiva non disponibile (0x{hr:08X})"),
            });
        }
        let ev = wasapi::event();
        let r = (|| {
            cl.SetEventHandle(ev).map_err(|_| "uscita non disponibile".to_string())?;
            let frames = cl.GetBufferSize().map_err(|_| "uscita non disponibile".to_string())? as usize;
            let dev_lat = cl.GetStreamLatency().unwrap_or(0);
            let rc: IAudioRenderClient = cl.GetService().map_err(|_| "uscita non disponibile".to_string())?;
            if let Ok(p) = rc.GetBuffer(frames as u32) {
                let _ = p;
                let _ = rc.ReleaseBuffer(frames as u32, 2); // primo buffer muto
            }
            cl.Start().map_err(|_| "uscita non avviata".to_string())?;
            let res = mix_loop(sh, master, &rc, ev, frames, dev_lat, f, vol.as_ref(), dvol.as_ref());
            let _ = cl.Stop();
            res
        })();
        wasapi::close(ev);
        r
    }
}

/// correzione di un'app nel thread d'uscita
struct AppCorr {
    pid: u32,
    eq: EqState,
    /// quanto è accesa la correzione (0..1, in dissolvenza)
    w: f32,
    /// quanto dell'app c'è davvero in TUTTO (1 = tutta; meno durante una chiamata)
    level: f32,
    ducked: bool,
}

impl AppCorr {
    fn new(pid: u32) -> Self {
        Self { pid, eq: EqState::new(), w: 0.0, level: 1.0, ducked: false }
    }
}

#[allow(clippy::too_many_arguments)]
unsafe fn mix_loop(
    sh: &Shared,
    master: &Track,
    rc: &IAudioRenderClient,
    ev: windows::Win32::Foundation::HANDLE,
    frames: usize,
    dev_lat: i64,
    f: OutFormat,
    vol: Option<&IAudioEndpointVolume>,
    dvol: Option<&IAudioEndpointVolume>,
) -> Result<(), String> {
    let rate = f.rate as i64;
    let chs = f.channels as usize;
    let bytes_per = (f.container / 8) as usize;
    // ---- memoria preparata una volta sola ----
    let cap = frames * 2 + 64;
    let mut x = vec![0f32; cap * 2];
    // spettro di un solo profilo: le sue app (EQ compreso) e l'originale prima della correzione
    let mut chmix = vec![0f32; cap * 2];
    let mut raw = vec![0f32; cap * 2];
    let mut spec_eq = EqState::new();
    let mut spec_name: Option<String> = None;
    let mut spec_ver = u64::MAX;
    let fd = crate::windows::spectrum::feed();
    let mut outb = vec![0f32; frames * 2];
    let mut rs = Resampler::new(frames);
    let mut base_eq = EqState::new();
    // per app: stato del suo EQ e quanto è accesa la correzione (0..1, in dissolvenza)
    let mut corr: Vec<AppCorr> = Vec::with_capacity(32);
    let fade_step = 100.0 / rate as f32;
    let mut plan = Arc::clone(&sh.plan.lock());
    let mut apps = Arc::clone(&sh.apps.lock());

    // Anticipo su TUTTO (= ritardo aggiunto, la parte più grande della latenza): TUTTO arriva a
    // pacchetti da 10 ms con pochi ms di variazione, ma ogni tanto Windows lo consegna più tardi.
    // Prima si partiva da 40 ms e non si scendeva sotto 35: sui PC dove non arriva mai tardi (il
    // registro senza un solo scatto) era ritardo regalato, che nei giochi si sente. Ora si parte
    // da 25 ms (o da quanto era servito prima del riavvio dell'uscita), si scende fino a 20, e lo
    // si stringe di 1 ms ogni 2 minuti senza scatti. Se arriva tardi (scatto) si allarga di 10 ms,
    // fino a 60: i PC «ballerini» e le chiamate Discord (Windows salta un giro da 10 ms ogni ~2 s
    // entrando in una stanza) pagano un taglio e poi restano protetti
    let lead_min = rate * 20 / 1000;
    let lead_max = rate * 60 / 1000;
    let max_ahead = rate * 100 / 1000;
    let last = sh.last_lead.load(Ordering::Relaxed);
    let mut lead = (if last > 0 { last } else { rate * 25 / 1000 }).clamp(lead_min, lead_max);
    let mut calm_since = Instant::now();
    let mut src: i64 = -1;
    let mut avg = lead as f64;
    // parte "integrale" del correttore di velocità: la differenza costante tra gli orologi (in una
    // chiamata Discord la sorgente va ~0,8% più lenta), imparata e tenuta anche dopo uno scatto
    let mut drift = 0f64;
    let mut drift_logged = 0f64;
    let mut since_vol = 1000;
    let mut gain = 1f32;
    let (mut last_l, mut last_r) = (0f32, 0f32);
    let mut fade_in = false;
    let mut vol_sync: Option<(f32, bool)> = None;
    // ritardi del thread: un risveglio oltre 1,5 blocchi dopo il precedente = blocco non pronto
    let clock = Instant::now();
    let block_ms = frames as f64 * 1000.0 / rate as f64;
    let (mut last_wake, mut worst_late, mut late_count) = (-1f64, 0f64, 0u32);
    let mut late_logged = Instant::now();

    while !sh.stop.load(Ordering::Acquire) {
        if WaitForSingleObject(ev, 200).0 != 0 {
            return Err("l'uscita non risponde".into());
        }
        let now_ms = clock.elapsed().as_secs_f64() * 1000.0;
        if last_wake >= 0.0 && now_ms - last_wake > block_ms * 1.5 {
            late_count += 1;
            worst_late = worst_late.max(now_ms - last_wake);
        }
        last_wake = now_ms;
        if late_count > 0 && late_logged.elapsed().as_millis() > 1000 {
            log::add(format!(
                "uscita in ritardo: {late_count} volte, la peggiore {} ms (blocco da {} ms)",
                worst_late.round(),
                block_ms.round()
            ));
            late_count = 0;
            worst_late = 0.0;
            late_logged = Instant::now();
        }
        // volume e muto di Windows (ora regolano CABLE): ogni ~50 ms
        since_vol += 1;
        if since_vol >= 5 {
            if let Some(v) = vol {
                since_vol = 0;
                if let Some(d) = dvol {
                    gain = sync_volume(v, d, &mut vol_sync, sh.vol_from_dac.swap(false, Ordering::AcqRel));
                } else {
                    let mut g = v.GetMasterVolumeLevel().map(|db| 10f32.powf(db / 20.0)).unwrap_or(1.0);
                    if v.GetMute().map(|m| m.as_bool()).unwrap_or(false) {
                        g = 0.0;
                    }
                    gain = g;
                }
                // il volume di Windows in dB, per il loudness (più bassi e acuti ascoltando piano)
                if let Ok(db) = v.GetMasterVolumeLevel() {
                    sh.volume_db.store(db.to_bits(), Ordering::Relaxed);
                }
            }
        }
        // configurazione ed elenco delle app: senza aspettare (se occupati, si tiene la copia)
        if let Some(p) = sh.plan.try_lock() {
            if !Arc::ptr_eq(&p, &plan) {
                plan = Arc::clone(&p);
            }
        }
        if let Some(a) = sh.apps.try_lock() {
            if !Arc::ptr_eq(&a, &apps) {
                apps = Arc::clone(&a);
                corr.retain(|a| apps.iter().any(|t| t.pid == a.pid));
            }
        }

        let head = master.head();
        let mut silent = head < 0;
        let mut ratio = 1.0;
        if !silent {
            if src < 0 {
                src = head - lead;
                rs.reset();
                avg = lead as f64;
            }
            let ahead = (head - src) as f64 + rs.pending();
            if ahead < frames as f64 || ahead > max_ahead as f64 {
                if ahead < frames as f64 {
                    sh.underruns.fetch_add(1, Ordering::Relaxed);
                    lead = (lead + rate * 10 / 1000).min(lead_max);
                    sh.last_lead.store(lead, Ordering::Relaxed);
                    log::add(format!("scatto: l'audio catturato è arrivato tardi, anticipo ora {} ms", lead * 1000 / rate));
                } else {
                    log::add(format!("riallineo l'uscita: troppo avanti ({} ms)", (ahead * 1000.0 / rate as f64).round()));
                }
                calm_since = Instant::now();
                src = head - lead;
                rs.reset();
                avg = lead as f64;
                silent = true;
            } else {
                avg += (ahead - avg) * 0.02;
                if lead > lead_min && calm_since.elapsed().as_secs() > 120 {
                    lead -= rate / 1000;
                    sh.last_lead.store(lead, Ordering::Relaxed);
                    calm_since = Instant::now();
                    // nel registro ogni 5 ms (e al minimo): si vede fin dove scende su quel PC
                    let ms = lead * 1000 / rate;
                    if ms % 5 == 0 || lead <= lead_min {
                        log::add(format!("nessuno scatto: anticipo ora {ms} ms"));
                    }
                }
                // correttore PI: 1 ms di troppo (48 campioni) = +0,05% subito, e la parte integrale
                // impara la differenza costante tra gli orologi (fino a ±1,2%) in pochi secondi.
                // Smorzamento ~0,5: dopo un cambio di velocità lo scarto massimo resta sui 10 ms,
                // sotto l'anticipo (20 ms e più)
                let err = (avg - lead as f64) * 48000.0 / rate as f64;
                drift = (drift + err * 5e-8).clamp(-0.012, 0.012);
                if (drift - drift_logged).abs() >= 0.002 {
                    drift_logged = drift;
                    log::add(format!("velocità della sorgente: correzione {:+.2}% (orologi diversi, es. chiamata Discord)", drift * 100.0));
                }
                ratio = 1.0 + (err * 1e-5 + drift).clamp(-0.015, 0.015);
            }
        }
        if silent {
            // dall'ultimo campione suonato a zero, senza salto (un taglio netto = graffio)
            for i in 0..frames {
                let k = 1.0 - (i as f32 + 1.0) / frames as f32;
                outb[i * 2] = last_l * k;
                outb[i * 2 + 1] = last_r * k;
            }
            fade_in = true;
        } else {
            let take = rs.need(frames, ratio).min(cap);
            if take > 0 {
                let mix = rs.input(take);
                let take = mix.len() / 2;
                master.read(src, mix, take, Some(0));
                // campioni persi da TUTTO (le catture delle app li hanno): il buco si riempie con
                // le app allineate, così la musica non si interrompe; manca solo il resto del PC
                let (holes, nh) = master.holes_in(src, src + take as i64);
                for &(a, b) in &holes[..nh] {
                    let off = (a - src) as usize;
                    let len = (b - a) as usize;
                    for c in apps.iter() {
                        if c.head() >= 0 && c.trusted.load(Ordering::Acquire) {
                            // al volume a cui l'app sta nel mix (abbassata durante una chiamata)
                            let lv = corr.iter().find(|x| x.pid == c.pid).map_or(1.0, |x| x.level);
                            c.read_add(a, &mut mix[off * 2..(off + len) * 2], len, lv);
                        }
                    }
                }
                super::rec::push(super::rec::TUTTO, master.rate, mix);
                // spettro di un solo profilo (scelto nella finestra): si legge il nome solo se è cambiato
                let spec_on = fd.active.load(Ordering::Relaxed);
                if spec_on {
                    let v = fd.channel_ver.load(Ordering::Acquire);
                    if v != spec_ver {
                        if let Some(c) = fd.channel() {
                            spec_name = c;
                            spec_ver = v;
                            spec_eq.reset();
                        }
                    }
                }
                let spec_ch = if spec_on { spec_name.as_deref() } else { None };
                if spec_ch.is_some() {
                    chmix[..take * 2].fill(0.0);
                }
                for c in apps.iter() {
                    if c.head() < 0 {
                        continue;
                    }
                    let Some(cf) = plan.corr.get(&c.exe) else { continue };
                    let spec = spec_ch.is_some() && plan.chan.get(&c.exe).map(|s| s.as_str()) == spec_ch;
                    let slot = match corr.iter().position(|a| a.pid == c.pid) {
                        Some(i) => i,
                        None => {
                            corr.push(AppCorr::new(c.pid));
                            corr.len() - 1
                        }
                    };
                    let ac = &mut corr[slot];
                    // si corregge solo con l'allineamento confermato (anche dopo un buco di TUTTO)
                    let on = !cf.identity() && c.usable(master, src + take as i64);
                    if !on && ac.w <= 0.0 {
                        ac.eq.reset(); // togliere e rimettere lo stesso audio: niente da fare
                        ac.level = 1.0;
                        if spec {
                            c.read_add(src, &mut chmix[..take * 2], take, 1.0);
                        }
                        continue;
                    }
                    c.read(src, &mut x[..take * 2], take, None);
                    if spec {
                        raw[..take * 2].copy_from_slice(&x[..take * 2]);
                    }
                    // Quanto dell'app c'è davvero in TUTTO: durante una chiamata Windows (o Discord)
                    // abbassa le altre app, e la cattura dell'app può non saperlo. Sottrarla per
                    // intero lascerebbe l'originale in controfase (suono distorto): si misura il
                    // rapporto (minimi quadrati sul blocco) e si sottrae quella quantità.
                    let (mut num, mut den) = (0f64, 0f64);
                    for (m, v) in mix.iter().zip(x[..take * 2].iter()) {
                        num += (*m as f64) * (*v as f64);
                        den += (*v as f64) * (*v as f64);
                    }
                    if den > 1e-4 {
                        let est = (num / den).clamp(0.0, 1.2) as f32;
                        ac.level += (est - ac.level) * 0.1;
                    }
                    let lv = ac.level;
                    let low = lv < 0.85;
                    if low != ac.ducked && (low || lv > 0.95) {
                        ac.ducked = low;
                        log::add(if low {
                            format!("{}: abbassata nel mix ({}%), la correzione segue il volume", c.exe, (lv * 100.0).round())
                        } else {
                            format!("{}: di nuovo a volume pieno nel mix", c.exe)
                        });
                    }
                    // accensione e spegnimento della correzione in 10 ms: un passaggio netto tra
                    // audio corretto e originale sarebbe uno scatto
                    let w0 = ac.w;
                    let k = |f: usize| -> f32 {
                        lv * if on {
                            (w0 + fade_step * (f + 1) as f32).min(1.0)
                        } else {
                            (w0 - fade_step * (f + 1) as f32).max(0.0)
                        }
                    };
                    for f in 0..take {
                        let g = k(f);
                        mix[f * 2] -= x[f * 2] * g; // via l'originale...
                        mix[f * 2 + 1] -= x[f * 2 + 1] * g;
                    }
                    ac.eq.run(cf, &mut x[..take * 2], take);
                    for f in 0..take {
                        let g = k(f);
                        mix[f * 2] += x[f * 2] * g; // ...dentro la versione col suo EQ
                        mix[f * 2 + 1] += x[f * 2 + 1] * g;
                    }
                    if spec {
                        // quello che di quest'app arriva all'uscita: la parte corretta più quella originale
                        for f in 0..take {
                            let g = k(f);
                            chmix[f * 2] += x[f * 2] * g + raw[f * 2] * (lv - g);
                            chmix[f * 2 + 1] += x[f * 2 + 1] * g + raw[f * 2 + 1] * (lv - g);
                        }
                    }
                    ac.w = if on { (w0 + fade_step * take as f32).min(1.0) } else { (w0 - fade_step * take as f32).max(0.0) };
                }
                if spec_ch.is_some() {
                    spec_eq.run(&plan.base, &mut chmix[..take * 2], take);
                    fd.push_stereo(&chmix[..take * 2], take, master.rate);
                }
                base_eq.run(&plan.base, mix, take);
                rs.commit(take);
                src += take as i64;
            }
            rs.process(&mut outb, ratio);
            if fade_in {
                for i in 0..frames {
                    let k = (i as f32 + 1.0) / frames as f32;
                    outb[i * 2] *= k;
                    outb[i * 2 + 1] *= k;
                }
                fade_in = false;
            }
        }
        super::rec::push(super::rec::USCITA, f.rate, &outb[..frames * 2]);
        // spettro di tutto quello che senti: il suono finale (prima del volume)
        if fd.active.load(Ordering::Relaxed) && spec_name.is_none() {
            fd.push_stereo(&outb, frames, f.rate);
        }
        last_l = outb[frames * 2 - 2];
        last_r = outb[frames * 2 - 1];
        // un valore non valido (NaN/infinito) in un filtro resterebbe lì per sempre e al DAC
        // arriverebbe rumore a tutto volume: si azzera la catena
        if !last_l.is_finite() || !last_r.is_finite() {
            log::add("audio non valido in uscita (NaN): filtri azzerati".into());
            base_eq.reset();
            for a in corr.iter_mut() {
                a.w = 0.0;
                a.level = 1.0;
                a.eq.reset();
            }
            rs.reset();
            src = -1;
            for v in outb.iter_mut() {
                *v = 0.0;
            }
            last_l = 0.0;
            last_r = 0.0;
        }
        // float -> formato dell'uscita; stereo sui primi due canali (mono: media)
        let data = match rc.GetBuffer(frames as u32) {
            Ok(p) => p,
            Err(e) if wasapi::hr_of(&e) == E_DEVICE_INVALIDATED => return Err("uscita scollegata".into()),
            Err(_) => continue,
        };
        for fr in 0..frames {
            let l = outb[fr * 2] * gain;
            let r = outb[fr * 2 + 1] * gain;
            for c in 0..chs {
                let v = if chs == 1 {
                    (l + r) * 0.5
                } else if c == 0 {
                    l
                } else if c == 1 {
                    r
                } else {
                    0.0
                }
                .clamp(-1.0, 1.0);
                let ob = data.add((fr * chs + c) * bytes_per);
                if f.float {
                    (ob as *mut f32).write_unaligned(v);
                } else if bytes_per == 2 {
                    (ob as *mut i16).write_unaligned((v * 32767.0) as i16);
                } else if f.valid == 24 {
                    let s = (v * 8_388_607.0) as i32;
                    let o = if bytes_per == 4 {
                        *ob = 0;
                        ob.add(1)
                    } else {
                        ob
                    };
                    *o = s as u8;
                    *o.add(1) = (s >> 8) as u8;
                    *o.add(2) = (s >> 16) as u8;
                } else {
                    (ob as *mut i32).write_unaligned((v as f64 * 2_147_483_647.0) as i32);
                }
            }
        }
        let _ = rc.ReleaseBuffer(frames as u32, 0);
        if !silent {
            let lat = avg * 1000.0 / rate as f64 + block_ms + dev_lat as f64 / 10_000.0 + 10.0;
            sh.latency.store((lat as f32).to_bits(), Ordering::Relaxed);
        }
    }
    Ok(())
}
