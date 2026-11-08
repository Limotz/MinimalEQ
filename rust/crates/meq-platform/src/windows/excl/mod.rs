//! Motore nuovo (esclusiva) nativo in Rust, al posto di `ExclEngine.cs` nel programma di supporto.
//!
//! `Router` sceglie chi suona, come faceva `EngineRouter` in C#:
//! - EQ per app acceso + motore nuovo → il motore Rust; l'helper resta col suo motore spento
//!   (riporta solo all'uscita normale eventuali app spostate dal motore di oggi);
//! - motore nuovo spento, o non può funzionare su quest'uscita → il motore di oggi nell'helper,
//!   dicendo il perché.

pub(crate) mod capture;
mod control;
mod render;
pub(crate) mod wasapi;

use super::apps::AppWatcher;
use super::helper::Helper;
use control::NativeEngine;
use meq_core::api::EngineMode;
use meq_core::platform::{AppMonitor, EngineConfig, EngineStatusCb, PerAppEngine, SnapshotCb};
use parking_lot::Mutex;
use std::path::PathBuf;
use std::sync::Arc;

/// prova diagnostica: solo l'attivazione di una cattura (per `examples/probe.rs`)
#[doc(hidden)]
pub fn probe_activate(pid: u32, exclude: bool) -> Result<(), String> {
    let _com = wasapi::Com::init();
    capture::probe(pid, exclude)
}

pub struct Router {
    helper: Arc<Helper>,
    native: Arc<NativeEngine>,
    last: Mutex<Option<EngineConfig>>,
    cb: Arc<Mutex<Option<EngineStatusCb>>>,
    /// motore nuovo voluto (EQ per app acceso e motore nuovo scelto)
    want_native: Arc<Mutex<bool>>,
    /// la configurazione mandata all'helper per ultima riguarda il ripiego
    fallback_sent: Mutex<bool>,
}

impl Router {
    pub fn new(helper: Arc<Helper>, helper_exe: PathBuf) -> Arc<Self> {
        let native = NativeEngine::new(helper_exe);
        let r = Arc::new(Self {
            helper,
            native,
            last: Mutex::new(None),
            cb: Arc::new(Mutex::new(None)),
            want_native: Arc::new(Mutex::new(false)),
            fallback_sent: Mutex::new(false),
        });
        // stato dal motore Rust: passa solo quando è lui a suonare; se si arrende, si passa al
        // motore di oggi (nell'helper) con l'ultima configurazione
        let weak = Arc::downgrade(&r);
        r.native.on_status(Box::new(move |st| {
            let Some(me) = weak.upgrade() else { return };
            if st.fallback.is_some() {
                me.send_fallback();
                return;
            }
            if *me.want_native.lock() {
                let cb = me.cb.lock();
                if let Some(cb) = cb.as_ref() {
                    cb(st);
                }
            }
        }));
        // stato dall'helper: passa quando suona il motore di oggi (con il motivo del ripiego)
        let weak = Arc::downgrade(&r);
        PerAppEngine::on_status(&*r.helper, Box::new(move |mut st| {
            let Some(me) = weak.upgrade() else { return };
            let failed = me.native.failed();
            if *me.want_native.lock() && failed.is_none() {
                return;
            }
            if *me.want_native.lock() {
                st.mode = EngineMode::Shared;
                st.fallback = failed;
            }
            let cb = me.cb.lock();
            if let Some(cb) = cb.as_ref() {
                cb(st);
            }
        }));
        r
    }

    /// il motore nuovo non può funzionare: suona quello di oggi, nell'helper
    fn send_fallback(&self) {
        let Some(cfg) = self.last.lock().clone() else { return };
        let mut sent = self.fallback_sent.lock();
        if *sent {
            return;
        }
        *sent = true;
        let mut c = cfg;
        c.exclusive = false;
        PerAppEngine::configure(&*self.helper, &c);
    }

    pub fn shutdown(&self) {
        self.native.shutdown();
    }
}

impl PerAppEngine for Router {
    fn configure(&self, cfg: &EngineConfig) {
        let prev = self.last.lock().replace(cfg.clone());
        let native = cfg.on && cfg.exclusive;
        // si sceglie di nuovo il motore nuovo: si riprova da capo anche se prima si era arreso
        if cfg.exclusive && !prev.as_ref().is_some_and(|p| p.exclusive) {
            self.native.reset();
        }
        *self.want_native.lock() = native;
        if native && self.native.failed().is_none() {
            *self.fallback_sent.lock() = false;
            // l'helper con il suo motore spento (riporta indietro eventuali app spostate)
            let mut off = cfg.clone();
            off.on = false;
            off.exclusive = false;
            PerAppEngine::configure(&*self.helper, &off);
            self.native.configure(true, cfg.channels.clone(), cfg.base.clone());
        } else {
            self.native.configure(false, Vec::new(), None);
            let mut c = cfg.clone();
            c.exclusive = false;
            *self.fallback_sent.lock() = native;
            PerAppEngine::configure(&*self.helper, &c);
        }
    }

    fn on_status(&self, cb: EngineStatusCb) {
        *self.cb.lock() = Some(cb);
    }
}

/// App in primo piano, che suonano e aperte: le legge Rust (`windows/apps.rs`). L'helper si avvia
/// comunque (spettro, analisi, catalogo, motore di oggi) ma il suo stato delle app si ignora.
/// Chiudendo MinimalEQ prima si ferma il motore nuovo (uscita predefinita rimessa com'era), poi
/// l'helper.
pub struct Monitor {
    pub helper: Arc<Helper>,
    pub router: Arc<Router>,
    pub apps: Arc<AppWatcher>,
}

impl AppMonitor for Monitor {
    fn start(&self, on_snapshot: SnapshotCb) {
        AppMonitor::start(&*self.helper, Box::new(|_| {}));
        self.apps.start(on_snapshot);
    }

    fn watch(&self, apps: &[String]) {
        self.apps.watch(apps);
    }

    fn dispose(&self) {
        self.apps.stop();
        self.router.shutdown();
        AppMonitor::dispose(&*self.helper);
    }
}

/// COM nel thread corrente (per le prove in `examples/`)
#[doc(hidden)]
pub fn com_init() -> impl Drop {
    wasapi::Com::init()
}
