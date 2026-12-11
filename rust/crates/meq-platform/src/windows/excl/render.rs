//! Uscita vera in esclusiva: mix = Base( TUTTO + Σ (Corr_i(X_i) − X_i) ), poi ricampionato di
//! pochissimo per seguire la deriva degli orologi e mandato al DAC.
//!
//! Il thread d'uscita non alloca memoria e non aspetta lock: configurazione ed elenco delle app
//! si prendono con `try_lock` (se il controllo li sta cambiando proprio ora, si usa la copia di un
//! attimo prima).

use super::wasapi::{self, Com};
use crate::excl::dsp::{Crossfeed, EqState, FilterSet, Limiter, Resampler};
use crate::excl::log;
use crate::excl::ring::Track;
use crate::windows::spectrum::Feed;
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
    /// crossfeed per le cuffie sul mix finale, dopo i filtri
    pub crossfeed: bool,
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
    /// sotto questo l'anticipo non scende più (frame): l'ultimo che non era bastato + 5 ms
    pub lead_floor: AtomicI64,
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
            lead_floor: AtomicI64::new(0),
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

/// riallineamenti "troppo avanti" in 5 secondi oltre i quali l'uscita si riapre
const REALIGN_LIMIT: u32 = 8;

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

/// Spettro di un solo profilo (scelto nella finestra): l'audio delle sue app passato per il
/// profilo di base, invece di tutto il suono che senti
struct ProfileSpectrum {
    eq: EqState,
    /// il profilo scelto (None = tutto il suono) e la versione della scelta già letta
    name: Option<String>,
    ver: u64,
    /// in questo giro lo spettro mostra il profilo (ha l'audio delle sue app)
    fed: bool,
}

impl ProfileSpectrum {
    fn new() -> Self {
        Self { eq: EqState::new(), name: None, ver: u64::MAX, fed: false }
    }

    /// Decide il giro: lo spettro mostra il profilo se è acceso, un profilo è scelto e almeno una
    /// sua app ha la cattura pronta. Appena partita il motore la aggancia in un paio di secondi:
    /// intanto si mostra tutto il suono, non il vuoto
    fn select(&mut self, fd: &Feed, plan: &Plan, apps: &[Arc<Track>]) -> bool {
        let on = fd.active.load(Ordering::Relaxed);
        // si legge il nome solo se la scelta è cambiata
        let v = fd.channel_ver.load(Ordering::Acquire);
        if on && v != self.ver {
            if let Some(c) = fd.channel() {
                self.name = c;
                self.ver = v;
                self.eq.reset();
            }
        }
        let fed = on && apps.iter().any(|c| c.head() >= 0 && self.has(plan, &c.exe));
        // si riparte da zero quando l'audio delle app arriva (prima c'era tutto il suono)
        if fed && !self.fed {
            self.eq.reset();
        }
        self.fed = fed;
        fed
    }

    /// l'app `exe` è del profilo scelto
    fn has(&self, plan: &Plan, exe: &str) -> bool {
        self.name.as_deref().is_some_and(|ch| plan.chan.get(exe).is_some_and(|s| s == ch))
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
    let mut pspec = ProfileSpectrum::new();
    let fd = crate::windows::spectrum::feed();
    let mut outb = vec![0f32; frames * 2];
    let mut rs = Resampler::new(frames);
    let mut base_eq = EqState::new();
    let mut xfeed = Crossfeed::new(master.rate);
    // per app: stato del suo EQ e quanto è accesa la correzione (0..1, in dissolvenza)
    let mut corr: Vec<AppCorr> = Vec::with_capacity(32);
    let fade_step = 100.0 / rate as f32;
    let mut plan = Arc::clone(&sh.plan.lock());
    let mut apps = Arc::clone(&sh.apps.lock());

    // Anticipo su TUTTO (= ritardo aggiunto, la parte più grande della latenza): TUTTO arriva a
    // pacchetti (10 ms, o 5 se VB-CABLE accetta il periodo corto) con pochi ms di variazione, ma
    // ogni tanto Windows lo consegna più tardi. Si parte da poco (25 ms coi pacchetti da 10, 18 con
    // quelli da 5) e lo si stringe di 1 ms ogni 2 minuti senza scatti, fino al minimo (20 / 12).
    // Uno scatto lo allarga di 10 ms (fino a 60) e alza il «pavimento»: da lì in poi non si scende
    // più sotto l'anticipo che non era bastato + 5 ms. Prima si tornava giù ogni volta e lo scatto
    // si ripeteva (~35 al giorno, quasi tutti a 20 ms); il pavimento si riabbassa di 1 ms solo
    // dopo un'ora senza scatti, per riprovare piano
    let small = |r: i64| {
        let p = crate::windows::excl::capture::cable_period_frames() as i64;
        p > 0 && p * 1000 <= r * 6
    };
    // pacchetti da 5 ms: mai sotto 18 ms (a 15 ms, il 27/11, è arrivato uno scatto dopo 6 minuti)
    let lead_min_for = |r: i64| if small(r) { r * 18 / 1000 } else { r * 20 / 1000 };
    let lead_max = rate * 60 / 1000;
    let max_ahead = rate * 100 / 1000;
    let last = sh.last_lead.load(Ordering::Relaxed);
    let start = if small(rate) { rate * 20 / 1000 } else { rate * 25 / 1000 };
    let mut floor = sh.lead_floor.load(Ordering::Relaxed).max(lead_min_for(rate));
    let mut lead = (if last > 0 { last } else { start }).clamp(floor, lead_max);
    let mut floor_calm = Instant::now();
    let began = Instant::now();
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
    // limitatore sul mix finale; nel registro al massimo una riga ogni 10 s, solo se è intervenuto
    let mut lim = Limiter::new(f.rate);
    let mut lim_logged = Instant::now();
    let mut spare_min = f64::MAX;
    let mut spare_logged = Instant::now();
    // margine minimo dell'ultimo minuto (per alzare subito l'anticipo) e dell'ultima ora (per
    // decidere se il pavimento può riabbassarsi)
    let mut spare_short = f64::MAX;
    let mut spare_short_at = Instant::now();
    let mut spare_hour_ms = f64::MAX;
    // Riallineamenti "troppo avanti" di fila: uno ogni tanto è normale (l'app ha mandato audio
    // a scatti), tanti in pochi secondi vogliono dire che l'uscita consuma più piano di quanto
    // arriva. L'11/12 dopo la sospensione il DAC-X6 è ripartito a metà velocità: un
    // riallineamento ogni 120 ms per minuti, audio al rallentatore. Lì l'uscita si riapre.
    let mut realigns = 0u32;
    let mut realign_window = Instant::now();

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
                    // non era bastato: da qui in poi non si scende più sotto questo + 5 ms. Non nel
                    // primo minuto: all'avvio (PC appena acceso, app che si aprono) gli scatti
                    // dicono poco del PC, e il minimo ora resta salvato per i giorni dopo
                    if began.elapsed().as_secs() >= 60 {
                        floor = floor.max((lead + rate * 5 / 1000).min(lead_max));
                        sh.lead_floor.store(floor, Ordering::Relaxed);
                    }
                    floor_calm = Instant::now();
                    spare_short = f64::MAX;
                    spare_short_at = Instant::now();
                    spare_hour_ms = f64::MAX;
                    lead = (lead + rate * 10 / 1000).min(lead_max);
                    sh.last_lead.store(lead, Ordering::Relaxed);
                    log::add(format!(
                        "scatto: l'audio catturato è arrivato tardi, anticipo ora {} ms (non scendo sotto {} ms)",
                        lead * 1000 / rate,
                        floor * 1000 / rate
                    ));
                } else {
                    log::add(format!("riallineo l'uscita: troppo avanti ({} ms)", (ahead * 1000.0 / rate as f64).round()));
                    if realign_window.elapsed().as_secs() >= 5 {
                        realigns = 0;
                        realign_window = Instant::now();
                    }
                    realigns += 1;
                    if realigns >= REALIGN_LIMIT {
                        return Err("l'uscita va più piano dell'audio: la riapro".into());
                    }
                }
                calm_since = Instant::now();
                src = head - lead;
                rs.reset();
                avg = lead as f64;
                silent = true;
            } else {
                avg += (ahead - avg) * 0.02;
                // margine: quanto audio avanzava nel momento più stretto (0 = scatto). Dice quanto
                // anticipo serve davvero su questo PC, senza aspettare uno scatto per saperlo
                spare_min = spare_min.min(ahead - frames as f64);
                spare_short = spare_short.min(ahead - frames as f64);
                // Margine stretto (sotto 4 ms in un minuto): l'anticipo sale subito, prima che arrivi
                // lo scatto. L'1/12 coi pacchetti di VB-CABLE da 10 ms, a 21-22 ms di anticipo,
                // avanzavano solo 0,7-2 ms: il motore non vedeva scatti ma si era al limite.
                // Si riporta il margine a ~8 ms e il pavimento sale con lui (salvato per dopo).
                // Il correttore di velocità ci arriva piano (~0,25% per qualche secondo): niente salti
                if spare_short_at.elapsed().as_secs() >= 60 {
                    let spare_ms = spare_short * 1000.0 / rate as f64;
                    if spare_ms < 4.0 {
                        let add = ((8.0 - spare_ms).ceil() as i64) * rate / 1000;
                        lead = (lead + add).min(lead_max);
                        floor = floor.max(lead);
                        sh.lead_floor.store(floor, Ordering::Relaxed);
                        sh.last_lead.store(lead, Ordering::Relaxed);
                        floor_calm = Instant::now();
                        calm_since = Instant::now();
                        log::add(format!(
                            "margine stretto: {spare_ms:.1} ms nell'ultimo minuto, anticipo ora {} ms (non scendo sotto)",
                            lead * 1000 / rate
                        ));
                    }
                    spare_hour_ms = spare_hour_ms.min(spare_ms);
                    spare_short = f64::MAX;
                    spare_short_at = Instant::now();
                }
                if spare_logged.elapsed().as_secs() >= 600 {
                    let spare_ms = spare_min * 1000.0 / rate as f64;
                    // Molto margine per 10 minuti di fila: il pavimento scende di 1 ms subito, senza
                    // aspettare l'ora. Misurato l'1/12 sul DAC-X6: con 27 ms di anticipo ne
                    // avanzavano 17, eppure dopo uno scatto il pavimento ci metteva ~10 ore a
                    // tornare giù. Gli scatti veri arrivano da ritardi rari di ~10 ms: 12 ms di
                    // margine minimo lasciano comunque la scorta per quelli
                    let lead_min = lead_min_for(rate);
                    let roomy = spare_ms >= 12.0 && floor > lead_min;
                    if roomy {
                        floor -= rate / 1000;
                        sh.lead_floor.store(floor, Ordering::Relaxed);
                        floor_calm = Instant::now();
                    }
                    log::add(format!(
                        "margine: il minimo negli ultimi 10 minuti è stato {spare_ms:.1} ms (anticipo {} ms{})",
                        lead * 1000 / rate,
                        if roomy { format!(", minimo ora {} ms", floor * 1000 / rate) } else { String::new() }
                    ));
                    spare_min = f64::MAX;
                    spare_logged = Instant::now();
                }
                // il pavimento si riabbassa piano: 1 ms dopo un'ora senza scatti, e solo se in
                // quell'ora sono sempre avanzati almeno 8 ms (l'1/12 sceso a 21 ms con 2 ms di margine
                // lo ha portato a 0,7)
                let lead_min = lead_min_for(rate);
                if floor_calm.elapsed().as_secs() > 3600 {
                    if floor > lead_min && spare_hour_ms >= 8.0 {
                        floor -= rate / 1000;
                        sh.lead_floor.store(floor, Ordering::Relaxed);
                    }
                    floor_calm = Instant::now();
                    spare_hour_ms = f64::MAX;
                }
                let low = floor.max(lead_min);
                if lead > low && calm_since.elapsed().as_secs() > 120 {
                    lead -= rate / 1000;
                    sh.last_lead.store(lead, Ordering::Relaxed);
                    calm_since = Instant::now();
                    // nel registro ogni 5 ms (e al minimo): si vede fin dove scende su quel PC
                    let ms = lead * 1000 / rate;
                    if ms % 5 == 0 || lead <= low {
                        log::add(format!("nessuno scatto: anticipo ora {ms} ms"));
                    }
                }
                // correttore PI: 1 ms di troppo (48 campioni) = +0,05% subito, e la parte integrale
                // impara la differenza costante tra gli orologi (fino a ±1,2%) in pochi secondi.
                // Smorzamento ~0,5: dopo un cambio di velocità lo scarto massimo resta sui 10 ms,
                // sotto l'anticipo (12 ms e più)
                let err = (avg - lead as f64) * 48000.0 / rate as f64;
                drift = (drift + err * 5e-8).clamp(-0.012, 0.012);
                if (drift - drift_logged).abs() >= 0.002 {
                    drift_logged = drift;
                    log::add(format!("velocità della sorgente: correzione {:+.2}% (orologi diversi, es. chiamata Discord)", drift * 100.0));
                }
                ratio = 1.0 + (err * 1e-5 + drift).clamp(-0.015, 0.015);
            }
        }
        // lo spettro di un profilo ha ricevuto in questo giro l'audio delle sue app (altrimenti
        // riceve tutto il suono, in fondo al giro)
        let mut spec_fed = false;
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
                spec_fed = pspec.select(fd, &plan, &apps);
                if spec_fed {
                    chmix[..take * 2].fill(0.0);
                }
                for c in apps.iter() {
                    if c.head() < 0 {
                        continue;
                    }
                    let Some(cf) = plan.corr.get(&c.exe) else { continue };
                    let spec = spec_fed && pspec.has(&plan, &c.exe);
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
                if spec_fed {
                    pspec.eq.run(&plan.base, &mut chmix[..take * 2], take);
                    fd.push_stereo(&chmix[..take * 2], take, master.rate);
                }
                base_eq.run(&plan.base, mix, take);
                xfeed.run(&mut mix[..take * 2], plan.crossfeed);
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
        if fd.active.load(Ordering::Relaxed) && !spec_fed {
            fd.push_stereo(&outb, frames, f.rate);
        }
        last_l = outb[frames * 2 - 2];
        last_r = outb[frames * 2 - 1];
        // un valore non valido (NaN/infinito) in un filtro resterebbe lì per sempre e al DAC
        // arriverebbe rumore a tutto volume: si azzera la catena
        if !last_l.is_finite() || !last_r.is_finite() {
            log::add("audio non valido in uscita (NaN): filtri azzerati".into());
            base_eq.reset();
            xfeed.reset();
            for a in corr.iter_mut() {
                a.w = 0.0;
                a.level = 1.0;
                a.eq.reset();
            }
            rs.reset();
            lim.reset();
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
            // dopo il volume: è quello che arriva davvero al DAC
            let (l, r) = lim.run(outb[fr * 2] * gain, outb[fr * 2 + 1] * gain);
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
        if lim.hits > 0 && lim_logged.elapsed().as_secs() >= 10 {
            log::add(format!(
                "limitatore: abbassato il suono per {} ms, il picco era {:+.1} dB sopra il massimo",
                lim.hits as u64 * 1000 / rate as u64,
                20.0 * lim.peak.log10()
            ));
            lim.hits = 0;
            lim.peak = 0.0;
            lim_logged = Instant::now();
        }
        if !silent {
            let lat = avg * 1000.0 / rate as f64 + block_ms + dev_lat as f64 / 10_000.0 + 10.0;
            sh.latency.store((lat as f32).to_bits(), Ordering::Relaxed);
        }
    }
    Ok(())
}
