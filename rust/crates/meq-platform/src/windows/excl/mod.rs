//! Motore in esclusiva, nativo: l'unico motore dell'EQ su Windows. Raccoglie l'audio del PC da
//! VB-CABLE, applica il profilo di base e i canali per app, e suona sull'uscita vera in modalità
//! esclusiva — così chi cattura lo schermo non sente l'audio una seconda volta.
//!
//! Se l'esclusiva non si apre sull'uscita scelta (certe Bluetooth, HDMI, o l'opzione disattivata
//! in Windows) il motore **non equalizza** e lo stato dice il perché: non c'è nessun ripiego che
//! possa farlo al suo posto.

pub(crate) mod capture;
pub(crate) mod control;
mod rec;
mod render;
pub(crate) mod wasapi;

use super::apps::AppWatcher;
use control::NativeEngine;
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
    native: Arc<NativeEngine>,
    /// EQ per app acceso adesso
    on: Mutex<bool>,
}

impl Router {
    /// `exe` = MinimalEQ stesso (per il ripristino al prossimo accesso dopo un crash)
    pub fn new(exe: PathBuf) -> Arc<Self> {
        Arc::new(Self { native: NativeEngine::new(exe), on: Mutex::new(false) })
    }

    pub fn shutdown(&self) {
        self.native.shutdown();
    }
}

impl PerAppEngine for Router {
    fn configure(&self, cfg: &EngineConfig) {
        let mut on = self.on.lock();
        // si riaccende: si riprova da capo anche se prima si era arreso
        if cfg.on && !*on {
            self.native.reset();
        }
        *on = cfg.on;
        if cfg.on {
            self.native.configure(true, cfg.channels.clone(), cfg.base.clone(), cfg.output.clone());
        } else {
            self.native.configure(false, Vec::new(), None, cfg.output.clone());
        }
    }

    fn on_status(&self, cb: EngineStatusCb) {
        self.native.on_status(cb);
    }

    fn unpin(&self, exe: &str) {
        self.native.unpin(exe);
    }
}

/// App in primo piano, che suonano e aperte (`windows/apps.rs`). Chiudendo MinimalEQ si ferma il
/// motore nuovo e l'uscita predefinita torna com'era.
pub struct Monitor {
    pub router: Arc<Router>,
    pub apps: Arc<AppWatcher>,
}

impl AppMonitor for Monitor {
    fn start(&self, on_snapshot: SnapshotCb) {
        self.apps.start(on_snapshot);
    }

    fn watch(&self, apps: &[String]) {
        self.apps.watch(apps);
    }

    fn dispose(&self) {
        self.apps.stop();
        self.router.shutdown();
    }
}

/// COM nel thread corrente (per le prove in `examples/`)
#[doc(hidden)]
pub fn com_init() -> impl Drop {
    wasapi::Com::init()
}
