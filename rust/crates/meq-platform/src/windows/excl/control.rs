//! Il controllo del motore nuovo, una volta al secondo (e subito a ogni cambio di configurazione):
//! uscita predefinita su CABLE, uscita vera, catture delle app, allineamento, stato per l'app.
//! Porta di `ExclEngine.TickCore` (C#), con tutte le correzioni.

use super::capture;
use super::render::{self, OutFormat, Plan, Shared};
use super::wasapi::{self, Com, Session};
use crate::excl::align::Aligner;
use crate::excl::dsp::FilterSet;
use crate::excl::log;
use crate::excl::ring::Track;
use meq_core::api::{AudioDevice, EngineMode, SkipReason};
use meq_core::model::CALL_APPS;
use meq_core::platform::{EngineApp, EngineBase, EngineChannel, EngineSkipped, EngineStatus, EngineStatusCb};
use parking_lot::{Condvar, Mutex};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use windows::Win32::Media::Audio::IMMDeviceEnumerator;

const RUN_ONCE_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\RunOnce";
const RUN_ONCE_NAME: &str = "MinimalEQ - ripristino audio";

#[derive(Clone, Default)]
struct Cfg {
    on: bool,
    channels: Vec<EngineChannel>,
    base: Option<EngineBase>,
    /// l'uscita scelta dentro MinimalEQ (`None` = quella che usavi)
    output: Option<String>,
}

struct Wanted {
    cfg: Cfg,
    changed: bool,
    shutdown: bool,
    reset: bool,
    /// app da riportare su «Predefinito» (pulsante nell'avviso delle app fissate sull'uscita)
    unpin: Vec<String>,
}

pub struct NativeEngine {
    want: Mutex<Wanted>,
    wake: Condvar,
    cb: Mutex<Option<EngineStatusCb>>,
    /// motivo per cui il motore nuovo non può funzionare su quest'uscita (si torna a quello di oggi)
    failed: Mutex<Option<String>>,
    /// il thread di controllo ha finito di spegnere tutto (uscita predefinita rimessa)
    off: Mutex<bool>,
    off_cv: Condvar,
    exe: PathBuf,
    started: Mutex<bool>,
}

fn data_dir() -> PathBuf {
    std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_default().join("MinimalEQ")
}

fn state_file() -> PathBuf {
    data_dir().join("real-output.txt")
}

/// La scorta e il minimo imparati (ms, "scorta minimo"): sopravvivono al riavvio dell'app e del
/// PC. Prima a ogni avvio si ripartiva da 18 ms e il minimo si reimparava con uno scatto
fn lead_file() -> PathBuf {
    data_dir().join("anticipo.txt")
}

fn load_lead() -> (i64, i64) {
    let s = std::fs::read_to_string(lead_file()).unwrap_or_default();
    let mut v = s.split_whitespace().map(|x| x.parse::<i64>().unwrap_or(0).clamp(0, 60));
    (v.next().unwrap_or(0), v.next().unwrap_or(0))
}

use meq_core::model::is_virtual_cable as is_cable;

impl NativeEngine {
    pub fn new(exe: PathBuf) -> Arc<Self> {
        log::init(data_dir().join("engine.log"));
        Arc::new(Self {
            want: Mutex::new(Wanted { cfg: Cfg::default(), changed: false, shutdown: false, reset: false, unpin: Vec::new() }),
            wake: Condvar::new(),
            cb: Mutex::new(None),
            failed: Mutex::new(None),
            off: Mutex::new(true),
            off_cv: Condvar::new(),
            exe,
            started: Mutex::new(false),
        })
    }

    pub fn on_status(&self, cb: EngineStatusCb) {
        *self.cb.lock() = Some(cb);
    }

    /// `on` = il motore nuovo deve suonare (EQ per app acceso e motore nuovo scelto)
    pub fn configure(
        self: &Arc<Self>,
        on: bool,
        channels: Vec<EngineChannel>,
        base: Option<EngineBase>,
        output: Option<String>,
    ) {
        {
            let mut w = self.want.lock();
            w.cfg = Cfg { on, channels, base, output };
            w.changed = true;
            if on {
                *self.off.lock() = false;
            }
        }
        self.wake.notify_all();
        self.ensure_thread();
    }

    /// si riprova da capo (dopo che il motore nuovo si era arreso)
    pub fn reset(&self) {
        *self.failed.lock() = None;
        self.want.lock().reset = true;
        self.wake.notify_all();
    }

    /// riporta un'app su «Predefinito» al prossimo giro del controllo (che sa i suoi processi)
    pub fn unpin(&self, exe: &str) {
        let mut w = self.want.lock();
        if !w.unpin.iter().any(|e| e == exe) {
            w.unpin.push(exe.to_lowercase());
        }
        drop(w);
        self.wake.notify_all();
    }

    /// chiusura di MinimalEQ: si ferma tutto e si rimette l'uscita predefinita di prima (atteso,
    /// al massimo 2 secondi)
    pub fn shutdown(&self) {
        {
            let mut w = self.want.lock();
            w.shutdown = true;
            w.cfg.on = false;
        }
        self.wake.notify_all();
        let mut off = self.off.lock();
        if !*off {
            self.off_cv.wait_for(&mut off, Duration::from_millis(2000));
        }
        drop(off);
        // nel caso il thread non sia mai partito o sia bloccato: si rimette comunque
        let _com = Com::init();
        restore_defaults(&self.exe);
    }

    fn ensure_thread(self: &Arc<Self>) {
        let mut s = self.started.lock();
        if *s {
            return;
        }
        *s = true;
        let me = Arc::clone(self);
        let _ = std::thread::Builder::new().name("motore nuovo".into()).spawn(move || {
            let _com = Com::init();
            // si scrive subito: se il motore non arriva mai a suonare, il registro dice almeno
            // fin dove è arrivato (il giro dopo scrive da solo una volta al secondo)
            log::add("motore: controllo avviato".into());
            log::flush();
            // un'uscita predefinita rimasta su CABLE da una chiusura brusca torna com'era
            restore_defaults(&me.exe);
            let mut ctl = Control::new(me.exe.clone());
            let mut last_tick = Instant::now();
            loop {
                // dopo un buco di TUTTO le app si ricontrollano ogni 100 ms (sono senza correzione
                // finché non tornano confermate); il giro completo resta una volta al secondo
                let quick = ctl.align_pending();
                let (cfg, shutdown, reset, changed, unpin) = {
                    let mut w = me.want.lock();
                    if !w.changed && !w.shutdown && w.unpin.is_empty() {
                        let full = Duration::from_millis(1000).saturating_sub(last_tick.elapsed());
                        let wait = if quick { full.min(Duration::from_millis(100)) } else { full };
                        me.wake.wait_for(&mut w, wait);
                    }
                    (
                        w.cfg.clone(),
                        w.shutdown,
                        std::mem::take(&mut w.reset),
                        std::mem::take(&mut w.changed),
                        std::mem::take(&mut w.unpin),
                    )
                };
                ctl.unpin_req.extend(unpin);
                if !changed && !reset && !shutdown && ctl.unpin_req.is_empty() && last_tick.elapsed() < Duration::from_millis(950) {
                    ctl.align_quick();
                    continue;
                }
                last_tick = Instant::now();
                if reset {
                    ctl.stop_all();
                    *me.failed.lock() = None;
                }
                if changed {
                    ctl.set_cfg(cfg.clone());
                }
                let st = if shutdown { None } else { Some(ctl.tick(&cfg, &me.failed)) };
                log::flush();
                if !cfg.on || shutdown {
                    let mut off = me.off.lock();
                    if !*off && !ctl.busy() {
                        *off = true;
                        me.off_cv.notify_all();
                    }
                }
                if shutdown {
                    ctl.stop_all();
                    *me.off.lock() = true;
                    me.off_cv.notify_all();
                    log::flush();
                    return;
                }
                if let (Some(st), Some(cb)) = (st, me.cb.lock().as_ref()) {
                    if cfg.on {
                        cb(st);
                    }
                }
            }
        });
    }
}

// ---------- uscita predefinita di prima ----------

fn save_state(saved: &[Option<String>; 3], cable: &str, exe: &Path) {
    let p = state_file();
    if let Some(d) = p.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let s = format!(
        "{}\r\n{}\r\n{}\r\n{}\r\n",
        saved[0].as_deref().unwrap_or(""),
        saved[1].as_deref().unwrap_or(""),
        saved[2].as_deref().unwrap_or(""),
        cable
    );
    let _ = std::fs::write(&p, s);
    run_once(exe, true);
}

/// Rimette le uscite predefinite di prima (anche dopo una chiusura brusca: il file è rimasto).
/// Un ruolo si rimette solo se adesso è ancora su CABLE: se nel frattempo l'hai cambiato tu, resta.
pub fn restore_defaults(exe: &Path) {
    let p = state_file();
    if let Ok(text) = std::fs::read_to_string(&p) {
        let l: Vec<&str> = text.lines().collect();
        if l.len() >= 4 {
            if let Ok(en) = wasapi::enumerator() {
                let now = wasapi::defaults(&en);
                for role in 0..3 {
                    if l[role].is_empty() || now[role].as_deref() != Some(l[3]) {
                        continue;
                    }
                    if wasapi::device_state(&en, l[role]) == Some(1) {
                        wasapi::set_default(l[role], role as u32);
                    }
                }
            }
        }
        let _ = std::fs::remove_file(&p);
    }
    run_once(exe, false);
}

/// Voce RunOnce "ripristino audio al prossimo accesso": se il PC si spegne di colpo con l'uscita
/// predefinita su CABLE, al prossimo accesso MinimalEQ (`--restore`, senza finestra) la rimette
/// com'era.
fn run_once(exe: &Path, on: bool) {
    use windows::core::PCWSTR;
    use windows::Win32::System::Registry::{RegDeleteKeyValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ};
    let key = wasapi::wide(RUN_ONCE_KEY);
    let name = wasapi::wide(RUN_ONCE_NAME);
    unsafe {
        if on {
            let v = wasapi::wide(&format!("\"{}\" --restore", exe.display()));
            let _ = RegSetKeyValueW(
                HKEY_CURRENT_USER,
                PCWSTR(key.as_ptr()),
                PCWSTR(name.as_ptr()),
                REG_SZ.0,
                Some(v.as_ptr() as *const _),
                (v.len() * 2) as u32,
            );
        } else {
            let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, PCWSTR(key.as_ptr()), PCWSTR(name.as_ptr()));
        }
    }
}

// ---------- il controllo ----------

struct Cap {
    track: Arc<Track>,
    handle: Option<JoinHandle<()>>,
}

struct Control {
    exe: PathBuf,
    own_pid: u32,
    en: Option<IMMDeviceEnumerator>,
    names: Vec<(String, String)>,
    saved: Option<[Option<String>; 3]>,
    manage_comm: bool,
    out_id: Option<String>,
    cable_id: Option<String>,
    out_name: String,
    format: Option<OutFormat>,
    master: Option<Cap>,
    shared: Option<Arc<Shared>>,
    render: Option<JoinHandle<()>>,
    apps: HashMap<u32, Cap>,
    vol_from_dac: bool,
    /// anticipo raggiunto dall'uscita (ms): si riparte da lì quando si riapre
    lead_ms: i64,
    /// il pavimento dell'anticipo (ms), tenuto quando l'uscita si riapre
    floor_ms: i64,
    /// ultima scorta e minimo scritti in `anticipo.txt`
    saved_lead: (i64, i64),
    restart_wait: u32,
    pinned: Vec<String>,
    /// app da riportare su «Predefinito» al prossimo giro
    pub unpin_req: Vec<String>,
    /// app riportate su «Predefinito» e quando: se dopo qualche secondo suonano ancora sull'uscita
    /// vera, vanno riaperte (molte cambiano uscita solo allora) o la scelgono da un loro menu
    unpin_at: HashMap<String, Instant>,
    pinned_own: Vec<String>,
    pin_ticks: HashMap<String, u32>,
    skipped: Vec<(String, SkipReason)>,
    mic_until: HashMap<String, Instant>,
    dup_logged: HashSet<u32>,
    aligner: Aligner,
    cfg: Cfg,
    started_at: Instant,
    /// ultimo motivo scritto nel registro: non si ripete a ogni giro
    last_note: Option<String>,
    /// uscita appena chiesta da MinimalEQ: si applica al primo giro utile, poi è storia
    want_out: Option<String>,
    /// uscite viste all'ultimo giro: dicono se l'audio del PC è cambiato
    last_outs: Vec<String>,
}

impl Control {
    fn new(exe: PathBuf) -> Self {
        let saved = load_lead();
        if saved.1 > 0 {
            log::add(format!("anticipo ripreso: {} ms (non scendo sotto {} ms)", saved.0.max(saved.1), saved.1));
        }
        Self {
            exe,
            own_pid: std::process::id(),
            en: None,
            names: Vec::new(),
            saved: None,
            manage_comm: false,
            out_id: None,
            cable_id: None,
            out_name: String::new(),
            format: None,
            master: None,
            shared: None,
            render: None,
            apps: HashMap::new(),
            vol_from_dac: false,
            lead_ms: saved.0,
            floor_ms: saved.1,
            saved_lead: saved,
            restart_wait: 0,
            pinned: Vec::new(),
            unpin_req: Vec::new(),
            unpin_at: HashMap::new(),
            pinned_own: Vec::new(),
            pin_ticks: HashMap::new(),
            skipped: Vec::new(),
            mic_until: HashMap::new(),
            dup_logged: HashSet::new(),
            aligner: Aligner::new(),
            cfg: Cfg::default(),
            started_at: Instant::now(),
            last_note: None,
            last_outs: Vec::new(),
            want_out: None,
        }
    }

    /// c'è ancora qualcosa acceso (uscita, catture o uscita predefinita su CABLE)
    fn busy(&self) -> bool {
        self.render.is_some() || self.master.is_some() || self.saved.is_some()
    }

    /// qualche app aspetta di essere ricontrollata dopo un buco di TUTTO
    fn align_pending(&self) -> bool {
        let Some(m) = &self.master else { return false };
        self.apps.values().any(|c| c.track.pending(&m.track))
    }

    /// solo il controllo dell'allineamento (tra un giro completo e l'altro)
    fn align_quick(&mut self) {
        let Some(m) = self.master.as_ref().map(|m| Arc::clone(&m.track)) else { return };
        if !self.apps.values().any(|c| c.track.pending(&m)) {
            return;
        }
        let tracks: Vec<Arc<Track>> = self.apps.values().map(|c| Arc::clone(&c.track)).collect();
        let now = self.started_at.elapsed().as_millis() as u64;
        self.aligner.check(&m, &tracks, now, &|_| "controllo dopo un buco di tutto".to_string());
    }

    fn name(&self, id: &str) -> String {
        self.names.iter().find(|(i, _)| i == id).map(|(_, n)| n.clone()).unwrap_or_else(|| id.to_string())
    }

    /// Si chiude la presa sull'audio di Windows: al giro dopo se ne apre una nuova. Serve quando
    /// qualcosa cambia sotto (un driver installato adesso, il servizio audio riavviato): quella
    /// di prima resta morta e non vedrebbe mai quello che è arrivato dopo. I nomi già letti si
    /// tengono: sono quelli veri (si memorizzano solo quando Windows li dà davvero).
    fn forget_audio(&mut self) {
        self.en = None;
    }

    /// `true` se l'elenco delle uscite non è più quello dell'ultimo giro: si riparte da una presa
    /// nuova sull'audio di Windows (quella di prima, dopo un riavvio del servizio audio, è morta).
    fn audio_changed(&mut self) -> bool {
        self.forget_audio();
        let Ok(en) = wasapi::enumerator() else { return false };
        let ids: Vec<String> = wasapi::outputs(&en).into_iter().map(|(id, _)| id).collect();
        self.en = Some(en);
        let changed = ids != self.last_outs;
        self.last_outs = ids;
        changed
    }

    /// una riga nel registro solo quando il motivo cambia (il giro è una volta al secondo)
    fn note(&mut self, msg: &str) {
        if self.last_note.as_deref() == Some(msg) {
            return;
        }
        self.last_note = Some(msg.to_string());
        log::add(msg.to_string());
    }

    fn plan(&self, rate: u32) -> Arc<Plan> {
        let base = match &self.cfg.base {
            Some(b) => FilterSet::new(&b.filters, b.gain, rate),
            None => FilterSet::new(&[], 0.0, rate),
        };
        let mut corr = HashMap::new();
        let mut chan = HashMap::new();
        for ch in &self.cfg.channels {
            let f = Arc::new(FilterSet::new(&ch.filters, ch.gain, rate));
            for a in &ch.apps {
                corr.insert(a.to_lowercase(), Arc::clone(&f));
                chan.insert(a.to_lowercase(), ch.name.clone());
            }
        }
        let crossfeed = self.cfg.base.as_ref().is_some_and(|b| b.crossfeed);
        Arc::new(Plan { base, corr, chan, crossfeed })
    }

    fn set_cfg(&mut self, cfg: Cfg) {
        // Hai scelto un'uscita dentro MinimalEQ: è una richiesta, e vale una volta. Non si
        // riapplica a ogni giro, altrimenti litigherebbe con la scelta fatta dal menu del volume
        // di Windows (che per il motore è altrettanto valida: è sempre la tua).
        if cfg.output != self.cfg.output {
            if let Some(id) = cfg.output.clone() {
                self.want_out = Some(id);
            }
        }
        self.cfg = cfg;
        if let (Some(sh), Some(f)) = (&self.shared, &self.format) {
            *sh.plan.lock() = self.plan(f.rate);
        }
    }

    fn channel_of(&self, exe: &str) -> Option<&EngineChannel> {
        self.cfg.channels.iter().find(|c| c.apps.iter().any(|a| a.eq_ignore_ascii_case(exe)))
    }

    fn start_pipeline(&mut self, failed: &Mutex<Option<String>>) {
        let (Some(en), Some(id)) = (self.en.clone(), self.out_id.clone()) else { return };
        let Some(dev) = wasapi::device(&en, &id) else {
            // l'uscita c'era nell'elenco ma non si apre: la presa sull'audio di Windows non vale
            // più (servizio audio riavviato). Si riparte da zero al giro dopo, senza restare fermi.
            self.note("uscita non apribile: ricontrollo l'audio di Windows");
            self.forget_audio();
            return;
        };
        let f = match OutFormat::pick(&dev) {
            Ok(f) => f,
            Err(why) => {
                *failed.lock() = Some(why);
                return;
            }
        };
        self.out_name = self.name(&id);
        self.format = Some(f);
        let master = Track::new(self.own_pid, "tutto", f.rate, true);
        let mh = capture::start(Arc::clone(&master), None, true, self.cable_id.clone());
        self.master = Some(Cap { track: Arc::clone(&master), handle: mh });
        log::add(format!(
            "EQ all'avvio: {} · per app: {}",
            match &self.cfg.base {
                Some(b) => format!("profilo di base {} filtri, preamp {} dB", b.filters.len(), b.gain),
                None => "nessun profilo di base".into(),
            },
            if self.cfg.channels.is_empty() {
                "nessuna".into()
            } else {
                self.cfg
                    .channels
                    .iter()
                    .map(|c| format!("{} ({} filtri, {} dB)", c.name, c.filters.len(), c.gain))
                    .collect::<Vec<_>>()
                    .join(", ")
            }
        ));
        let sh = Shared::new(self.plan(f.rate));
        sh.vol_from_dac.store(self.vol_from_dac, Ordering::Release);
        if self.lead_ms > 0 {
            sh.last_lead.store(self.lead_ms * f.rate as i64 / 1000, Ordering::Relaxed);
        }
        if self.floor_ms > 0 {
            sh.lead_floor.store(self.floor_ms * f.rate as i64 / 1000, Ordering::Relaxed);
        }
        self.vol_from_dac = false;
        self.render = render::start(Arc::clone(&sh), master, id, self.cable_id.clone(), f);
        self.shared = Some(sh);
    }

    /// scrive scorta e minimo quando cambiano (al più ogni paio di minuti, di solito dopo uno
    /// scatto): fuori dal filo dell'audio, che non deve mai aspettare il disco
    fn save_lead(&mut self) {
        let (Some(sh), Some(f)) = (&self.shared, &self.format) else { return };
        let ms = |v: i64| v * 1000 / f.rate as i64;
        let now = (ms(sh.last_lead.load(Ordering::Relaxed)), ms(sh.lead_floor.load(Ordering::Relaxed)));
        if now.1 > 0 && now != self.saved_lead && std::fs::write(lead_file(), format!("{} {}", now.0, now.1)).is_ok() {
            self.saved_lead = now;
        }
    }

    fn stop_pipeline(&mut self) {
        if let Some(sh) = &self.shared {
            sh.stop.store(true, Ordering::Release);
        }
        if let Some(h) = self.render.take() {
            let _ = h.join();
        }
        for (_, c) in self.apps.drain() {
            stop_cap(c);
        }
        if let Some(m) = self.master.take() {
            stop_cap(m);
        }
        if let (Some(sh), Some(f)) = (&self.shared, &self.format) {
            let l = sh.last_lead.load(Ordering::Relaxed);
            if l > 0 {
                self.lead_ms = l * 1000 / f.rate as i64;
            }
            let fl = sh.lead_floor.load(Ordering::Relaxed);
            if fl > 0 {
                self.floor_ms = fl * 1000 / f.rate as i64;
            }
        }
        self.shared = None;
        self.format = None;
    }

    /// L'uscita su cui vuoi sentire, da qualunque parte tu l'abbia scelta (MinimalEQ o il menu
    /// del volume di Windows): diventa l'uscita vera, si ricorda, e il suono riparte lì.
    fn choose(&mut self, id: Option<String>, cable: &str) {
        self.out_id = id.clone();
        if let Some(s) = self.saved.as_mut() {
            s[0] = id.clone();
            s[1] = id.clone();
            if self.manage_comm {
                s[2] = id;
            }
        }
        save_state(self.saved.as_ref().unwrap(), cable, &self.exe);
        self.stop_pipeline();
    }

    fn stop_all(&mut self) {
        self.stop_pipeline();
        if self.saved.is_some() {
            restore_defaults(&self.exe);
            self.saved = None;
        }
        self.out_id = None;
    }

    fn tick(&mut self, cfg: &Cfg, failed: &Mutex<Option<String>>) -> EngineStatus {
        self.save_lead();
        let mut error: Option<String> = None;
        if !cfg.on {
            self.stop_all();
            return self.status(None, failed);
        }
        if failed.lock().is_some() {
            self.stop_all();
            // Il motore si è arreso su quest'uscita. Se da allora l'audio del PC è cambiato
            // (VB-CABLE installato adesso, cuffie collegate, servizio audio riavviato) vale la
            // pena riprovare subito: non si resta fermi fino al riavvio del PC.
            if !self.audio_changed() {
                return self.status(None, failed);
            }
            *failed.lock() = None;
            self.note("l'audio del PC è cambiato: il motore riprova");
        }
        if self.en.is_none() {
            match wasapi::enumerator() {
                Ok(e) => self.en = Some(e),
                Err(_) => return self.status(Some("audio di Windows non disponibile".into()), failed),
            }
        }
        let en = self.en.clone().unwrap();

        // uscite attive
        let outs: Vec<String> = wasapi::outputs(&en)
            .into_iter()
            .map(|(id, d)| {
                // il nome si tiene solo quando Windows lo dà davvero: un dispositivo appena
                // installato può non averlo ancora pronto, e un nome sbagliato resterebbe per
                // sempre (VB-CABLE non riconosciuto fino al riavvio)
                if !self.names.iter().any(|(i, _)| *i == id) {
                    if let Some(n) = wasapi::friendly_name(&d) {
                        self.names.push((id.clone(), n));
                    }
                }
                id
            })
            .collect();
        self.last_outs = outs.clone();
        // l'ingresso stereo di VB-CABLE, anche col nome provvisorio che ha appena installato
        // («Speakers (VB-Audio Virtual Cable)»): così il motore parte subito, non al riavvio
        self.cable_id = outs
            .iter()
            .filter_map(|id| meq_core::model::cable_input_rank(&self.name(id)).map(|r| (r, id)))
            .min_by_key(|(r, _)| *r)
            .map(|(_, id)| id.clone());
        let Some(cable) = self.cable_id.clone() else {
            self.stop_all();
            // Niente cavo: può essere davvero assente, oppure questa presa sull'audio di Windows
            // non vale più (l'installazione di VB-CABLE riavvia il servizio audio: le interfacce
            // aperte prima restano morte e non vedranno mai il cavo nuovo). Si riparte da zero al
            // giro dopo: se il cavo c'è, il motore si avvia da solo senza riavviare il PC.
            let seen = if outs.is_empty() {
                "nessuna".to_string()
            } else {
                outs.iter().map(|o| self.name(o)).collect::<Vec<_>>().join(", ")
            };
            self.forget_audio();
            self.note(&format!(
                "nessun VB-CABLE tra le uscite ({seen}): ricontrollo l'audio di Windows"
            ));
            return self.status(Some("serve VB-CABLE (Impostazioni → Configurazione audio)".into()), failed);
        };
        let real = |me: &Self, id: Option<&str>| id.is_some_and(|id| outs.iter().any(|o| o == id) && !is_cable(&me.name(id)));

        // l'uscita chiesta da MinimalEQ, se è davvero collegata adesso
        let want = self.want_out.take().filter(|id| real(self, Some(id)));

        let def = wasapi::defaults(&en);
        if self.saved.is_none() {
            // si parte: l'uscita vera è quella predefinita adesso (o quella di prima, se era già su CABLE)
            let mut saved: [Option<String>; 3] = [None, None, None];
            // stavi ascoltando direttamente l'uscita vera: il volume da tenere è il suo
            self.vol_from_dac = def[0].as_deref() != Some(cable.as_str());
            if let Ok(t) = std::fs::read_to_string(state_file()) {
                let l: Vec<&str> = t.lines().collect();
                if l.len() >= 3 {
                    for r in 0..3 {
                        saved[r] = (!l[r].is_empty()).then(|| l[r].to_string());
                    }
                }
            }
            for r in 0..3 {
                if real(self, def[r].as_deref()) {
                    saved[r] = def[r].clone();
                }
            }
            // all'avvio vale l'uscita che hai scelto l'ultima volta dentro MinimalEQ
            let prev = want
                .clone()
                .or_else(|| saved[0].clone().filter(|s| real(self, Some(s))))
                .or_else(|| outs.iter().find(|o| real(self, Some(o))).cloned());
            let Some(prev) = prev else {
                return self.status(Some("nessuna uscita audio a cui mandare il suono".into()), failed);
            };
            saved[0] = Some(prev.clone());
            if saved[1].is_none() {
                saved[1] = Some(prev.clone());
            }
            self.manage_comm = saved[2].is_none() || saved[2] == saved[0];
            if saved[2].is_none() {
                saved[2] = Some(prev.clone());
            }
            save_state(&saved, &cable, &self.exe);
            self.saved = Some(saved);
            self.out_id = Some(prev);
        } else if let Some(w) = want.filter(|w| Some(w) != self.saved.as_ref().unwrap()[0].as_ref()) {
            // hai scelto l'uscita dentro MinimalEQ
            log::add(format!("uscita scelta da MinimalEQ: {}", self.name(&w)));
            self.choose(Some(w), &cable);
        } else if def[0].as_deref() != Some(cable.as_str()) && real(self, def[0].as_deref()) && def[0] != self.out_id {
            // hai scelto un'altra uscita dal menu del volume di Windows: vale come quella scelta qui
            self.choose(def[0].clone(), &cable);
        } else if self.out_id != self.saved.as_ref().unwrap()[0] && real(self, self.saved.as_ref().unwrap()[0].as_deref()) {
            // l'uscita scelta è tornata (DAC ricollegato, cuffie Bluetooth riconnesse): si torna lì
            self.stop_pipeline();
            self.out_id = self.saved.as_ref().unwrap()[0].clone();
            log::add(format!("uscita scelta di nuovo disponibile: {}", self.name(self.out_id.as_deref().unwrap_or(""))));
        } else if !real(self, self.out_id.as_deref()) {
            // uscita staccata: si passa alla prima disponibile, finché quella scelta non torna
            self.stop_pipeline();
            self.out_id = outs.iter().find(|o| real(self, Some(o))).cloned();
            let Some(o) = self.out_id.clone() else {
                return self.status(Some("nessuna uscita audio a cui mandare il suono".into()), failed);
            };
            log::add(format!("uscita scelta scollegata: ripiego su {}", self.name(&o)));
        }
        // il file può sparire (es. un ripristino `--restore` lo ha usato): si riscrive
        if !state_file().exists() {
            if let Some(s) = &self.saved {
                save_state(s, &cable, &self.exe);
            }
        }
        // tutte le app sull'uscita predefinita = CABLE
        for role in 0..3u32 {
            if role == 2 && !self.manage_comm {
                continue;
            }
            if def[role as usize].as_deref() != Some(cable.as_str()) {
                wasapi::set_default(&cable, role);
            }
        }

        // uscita esclusiva
        if self.render.as_ref().is_some_and(|h| h.is_finished()) {
            let sh = self.shared.clone();
            let err = sh.as_ref().and_then(|s| s.error.lock().clone());
            if sh.as_ref().is_some_and(|s| s.fatal.load(Ordering::Acquire)) {
                *failed.lock() = err;
                self.stop_all();
                return self.status(None, failed);
            }
            error = err;
            self.stop_pipeline();
            self.restart_wait = 1;
        }
        if self.render.is_none() {
            if self.restart_wait > 0 {
                self.restart_wait -= 1;
                return self.status(error, failed);
            }
            self.start_pipeline(failed);
            if let Some(why) = failed.lock().clone() {
                log::add(format!("motore non avviato: {why}"));
                drop(why);
                self.stop_all();
                return self.status(None, failed);
            }
            if let Some(f) = &self.format {
                log::add(format!("uscita avviata: {} ({}) · motore Rust", self.out_name, f.describe()));
            }
        }

        // sessioni: chi suona dove, chi usa il microfono (ingressi solo letti)
        let mut exe_cache = HashMap::new();
        let sessions = wasapi::sessions(&en, false, self.own_pid, &mut exe_cache);
        let until = Instant::now() + Duration::from_secs(15);
        for m in wasapi::sessions(&en, true, self.own_pid, &mut exe_cache) {
            if m.state == 1 {
                self.mic_until.insert(m.exe, until);
            }
        }
        self.mic_until.retain(|_, t| *t > Instant::now());

        // app che suonano direttamente sull'uscita vera: in esclusiva restano mute
        // (solo dopo 3 secondi di fila: appena cambiata l'uscita le app ci mettono un attimo)
        let on_out: HashSet<String> = sessions
            .iter()
            .filter(|s| Some(&s.device) == self.out_id.as_ref() && s.state == 1)
            .map(|s| s.exe.clone())
            .collect();
        self.pin_ticks.retain(|e, _| on_out.contains(e));
        for e in &on_out {
            *self.pin_ticks.entry(e.clone()).or_insert(0) += 1;
        }
        self.pinned = self.pin_ticks.iter().filter(|(_, n)| **n >= 3).map(|(e, _)| e.clone()).collect();
        self.pinned.sort();
        // pulsante «Riporta su Predefinito»: si toglie l'uscita scelta per l'app in Windows
        for exe in std::mem::take(&mut self.unpin_req) {
            let pids: HashSet<u32> = sessions
                .iter()
                .filter(|s| s.exe == exe && Some(&s.device) == self.out_id.as_ref())
                .map(|s| s.pid)
                .collect();
            let ok = pids.iter().fold(!pids.is_empty(), |ok, &pid| wasapi::reset_app_output(pid) && ok);
            log::add(format!("{exe}: riportata su Predefinito ({})", if ok { "fatto" } else { "Windows non ha accettato" }));
            self.unpin_at.insert(exe, Instant::now());
        }
        for (exe, at) in self.unpin_at.iter() {
            if !on_out.contains(exe) && at.elapsed().as_secs() < 60 {
                log::add(format!("{exe}: ora passa da MinimalEQ"));
            }
        }
        // tornata su CABLE: non serve più ricordarla
        self.unpin_at.retain(|e, _| on_out.contains(e));
        // ancora lì dopo 3 secondi: va riaperta, o sceglie l'uscita da un suo menu
        self.pinned_own = self
            .pinned
            .iter()
            .filter(|e| self.unpin_at.get(*e).is_some_and(|t| t.elapsed().as_secs() >= 3))
            .cloned()
            .collect();

        // una cattura per ogni processo di un'app con un profilo, anche se ora non cambia niente:
        // così, quando si riaccende, la cattura è già allineata
        self.skipped.clear();
        let mut want: HashMap<u32, Session> = HashMap::new();
        for s in &sessions {
            if s.state == 2 || self.channel_of(&s.exe).is_none() {
                continue;
            }
            if CALL_APPS.contains(&s.exe.as_str()) {
                push_skip(&mut self.skipped, &s.exe, SkipReason::Call);
                continue;
            }
            if self.mic_until.contains_key(&s.exe) {
                push_skip(&mut self.skipped, &s.exe, SkipReason::Mic);
                continue;
            }
            want.insert(s.pid, s.clone());
        }
        // La cattura di un processo include anche i suoi figli: se padre e figlio hanno entrambi una
        // sessione, l'audio del figlio verrebbe tolto e corretto due volte. Si tiene il più in alto.
        if want.len() > 1 {
            let parents = wasapi::parents();
            let pids: Vec<u32> = want.keys().copied().collect();
            for pid in pids {
                let mut up = pid;
                for _ in 0..32 {
                    match parents.get(&up) {
                        Some(&p) if p > 4 => up = p,
                        _ => break,
                    }
                    if up != pid && want.contains_key(&up) {
                        if !self.apps.contains_key(&pid) && self.dup_logged.insert(pid) {
                            log::add(format!(
                                "{}: processo {pid} già incluso nella cattura del processo {up}, non si cattura due volte",
                                want[&pid].exe
                            ));
                        }
                        want.remove(&pid);
                        break;
                    }
                }
            }
        }
        let master = self.master.as_ref().map(|m| Arc::clone(&m.track));
        if let (Some(master), Some(f)) = (master.clone(), self.format) {
            let mut changed = false;
            for (pid, s) in &want {
                if let Some(c) = self.apps.get(pid) {
                    if c.track.alive.load(Ordering::Acquire) || c.track.error.lock().is_some() {
                        continue;
                    }
                }
                let t = Track::new(*pid, &s.exe, f.rate, false);
                let l = master.learned.load(Ordering::Acquire);
                if l != i64::MIN {
                    t.offset.store(l, Ordering::Release);
                }
                let h = capture::start(Arc::clone(&t), Some(Arc::clone(&master)), false, None);
                if let Some(old) = self.apps.insert(*pid, Cap { track: t, handle: h }) {
                    stop_cap(old);
                }
                log::add(format!("{}: cattura avviata (processo {pid})", s.exe));
                changed = true;
            }
            let gone: Vec<u32> = self.apps.keys().filter(|p| !want.contains_key(p)).copied().collect();
            for pid in gone {
                if let Some(c) = self.apps.remove(&pid) {
                    log::add(format!("{}: cattura fermata (processo {pid})", c.track.exe));
                    stop_cap(c);
                    changed = true;
                }
            }
            if changed {
                if let Some(sh) = &self.shared {
                    *sh.apps.lock() = Arc::new(self.apps.values().map(|c| Arc::clone(&c.track)).collect());
                }
            }
        }
        for c in self.apps.values() {
            if let Some(e) = c.track.error.lock().clone() {
                error = Some(format!("{}: {e}", c.track.exe));
            }
        }

        // allineamento (fuori dal thread audio)
        if let Some(m) = &master {
            let tracks: Vec<Arc<Track>> = self.apps.values().map(|c| Arc::clone(&c.track)).collect();
            let names = &self.names;
            let where_is = |exe: &str| -> String {
                let mut v: Vec<String> = sessions
                    .iter()
                    .filter(|s| s.exe == exe && s.state != 2)
                    .map(|s| {
                        let dn = names.iter().find(|(i, _)| *i == s.device).map(|(_, n)| n.as_str()).unwrap_or("?");
                        format!("processo {} {} su {dn}", s.pid, if s.state == 1 { "attivo" } else { "fermo" })
                    })
                    .collect();
                v.dedup();
                v.join(", ")
            };
            let now = self.started_at.elapsed().as_millis() as u64;
            self.aligner.check(m, &tracks, now, &where_is);
            if let Some(e) = m.error.lock().clone() {
                error = Some(format!("cattura dell'audio: {e}"));
            }
        }
        let render_err = self.shared.as_ref().and_then(|s| s.error.lock().clone());
        self.status(error.or(render_err), failed)
    }

    fn status(&self, err: Option<String>, failed: &Mutex<Option<String>>) -> EngineStatus {
        let running = self.render.as_ref().is_some_and(|h| !h.is_finished());
        // l'uscita scelta si sa anche quando è staccata: il nome resta in memoria
        let chosen = self.saved.as_ref().and_then(|s| s[0].clone());
        let sh = self.shared.as_ref();
        let mut seen = HashSet::new();
        let apps = self
            .apps
            .values()
            .filter_map(|c| {
                let ch = self.channel_of(&c.track.exe)?;
                seen.insert(c.track.exe.clone()).then(|| EngineApp {
                    app: c.track.exe.clone(),
                    channel: ch.name.clone(),
                    level: -120.0,
                })
            })
            .collect();
        EngineStatus {
            // solo le uscite collegate adesso: è l'elenco da cui si sceglie
            devices: self
                .last_outs
                .iter()
                .map(|id| {
                    let name = self.name(id);
                    AudioDevice {
                        id: id.clone(),
                        cable: is_cable(&name),
                        name,
                        default: Some(id) == self.cable_id.as_ref() && self.saved.is_some(),
                    }
                })
                .collect(),
            running,
            latency_ms: if running { sh.and_then(|s| s.latency_ms()).map(|v| v.round() as f64) } else { None },
            error: err,
            apps,
            skipped: self.skipped.iter().map(|(a, w)| EngineSkipped { app: a.clone(), why: *w }).collect(),
            mode: EngineMode::Exclusive,
            output: if running { self.out_name.clone() } else { String::new() },
            output_id: self.out_id.clone().unwrap_or_default(),
            chosen_id: chosen.clone().unwrap_or_default(),
            chosen_name: chosen.map(|id| self.name(&id)).unwrap_or_default(),
            format: if running { self.format.map(|f| f.describe()).unwrap_or_default() } else { String::new() },
            hw_volume: running && sh.is_some_and(|s| s.hw_volume.load(Ordering::Acquire)),
            // arrotondato al mezzo dB: lo stato si riscrive solo quando il volume cambia davvero
            volume_db: if running { sh.and_then(|s| s.volume_db()).map(|v| (v as f64 * 2.0).round() / 2.0) } else { None },
            fallback: failed.lock().clone(),
            pinned: self.pinned.clone(),
            pinned_own: self.pinned_own.clone(),
        }
    }
}

fn push_skip(v: &mut Vec<(String, SkipReason)>, exe: &str, why: SkipReason) {
    if !v.iter().any(|(e, _)| e == exe) {
        v.push((exe.to_string(), why));
    }
}

fn stop_cap(c: Cap) {
    c.track.stop.store(true, Ordering::Release);
    if let Some(h) = c.handle {
        let _ = h.join();
    }
}
