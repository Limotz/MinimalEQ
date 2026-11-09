//! Stato dell'applicazione: motore, configurazione guidata, salvataggio e finestre di messaggio.
//! Fa il lavoro che nella versione Electron era diviso tra `main.ts` e `ipc.ts`.

use meq_core::api::{AppState, DialogRequest, SetupState};
use meq_core::edition::EDITION;
use meq_core::engine::Engine;
use meq_core::model::Settings;
use meq_core::platform::Platform;
use meq_core::setup::SetupManager;
use meq_core::Store;
use parking_lot::Mutex;
use std::collections::HashMap;
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::time::Instant;

pub type Shared = Arc<Mutex<Core>>;

pub const PLATFORM: &str = if cfg!(windows) {
    "win32"
} else if cfg!(target_os = "linux") {
    "linux"
} else if cfg!(target_os = "macos") {
    "darwin"
} else {
    "other"
};

pub struct Core {
    pub engine: Engine,
    pub setup: SetupManager,
    pub store: Arc<Store>,
    pub platform: Platform,
    pub app_hint: String,
    /// VB-CABLE appena installato dal wizard: diventa l'uscita di parcheggio appena Windows la mostra
    pub park_on_cable: bool,
    /// Equalizer APO installato/collegato da fuori: si rilegge lo stato del backend poco dopo
    pub recheck_backend_at: Option<Instant>,
    /// finestra visibile e non ridotta a icona: lo spettro gira solo così
    pub window_visible: bool,
    pub window_minimized: bool,
    // ---------- finestre di messaggio ----------
    pub dialog_next: u64,
    pub dialog_waiting: HashMap<u64, Sender<usize>>,
    /// c'è uno stato nuovo da mandare all'interfaccia (cambi che non passano dal motore:
    /// configurazione guidata, avvio automatico, bypass dal menu dell'icona…)
    pending_state: bool,
}

impl Core {
    pub fn new(settings: Settings, platform: Platform, store: Arc<Store>, setup_file: std::path::PathBuf) -> Self {
        let app_hint = platform.app_hint.clone();
        let supported = platform.setup.is_some();
        let engine = Engine::new(settings, platform.clone(), Some(Arc::clone(&store)));
        Self {
            engine,
            setup: SetupManager::new(supported, setup_file),
            store,
            platform,
            app_hint,
            park_on_cable: false,
            recheck_backend_at: None,
            window_visible: true,
            window_minimized: false,
            dialog_next: 1,
            dialog_waiting: HashMap::new(),
            pending_state: false,
        }
    }

    /// c'è qualcosa di nuovo da far vedere all'interfaccia
    pub fn touch(&mut self) {
        self.pending_state = true;
    }

    /// `true` una volta sola per ogni gruppo di modifiche (motore compreso)
    pub fn take_pending(&mut self) -> bool {
        let engine = self.engine.take_changed();
        let own = std::mem::take(&mut self.pending_state);
        engine || own
    }

    pub fn state(&self) -> AppState {
        let e = &self.engine;
        // nella Lite l'EQ per app risulta spento (l'impostazione salvata resta per un ritorno alla Pro)
        let settings = if e.per_app_on() == e.s.per_app {
            e.s.clone()
        } else {
            let mut s = e.s.clone();
            s.per_app = false;
            s
        };
        // motore nuovo sempre acceso su Windows: l'interfaccia lo vede acceso
        let mut settings = settings;
        settings.new_engine = e.new_engine_on();
        AppState {
            version: env!("CARGO_PKG_VERSION").to_string(),
            platform: PLATFORM,
            settings,
            selected: e.selected_profile().name.clone(),
            active: e.active.clone(),
            status_text: e.status_text(),
            backend: e.backend_status.clone(),
            autostart: e.autostart,
            app_hint: self.app_hint.clone(),
            per_app: e.per_app(),
            setup: self.setup_state(),
            dirty: e.dirty(),
            analysis: self.platform.analysis.is_some(),
            spectrum: self.platform.spectrum.is_some(),
            playing: e.playing(),
            edition: EDITION,
        }
    }

    fn setup_state(&self) -> SetupState {
        self.setup.state()
    }

    /// Lo spettro gira solo con la finestra aperta e visibile (in area di notifica o ridotta a
    /// icona: fermo). Porta di `updateSpectrum()` in `main.ts`.
    pub fn update_spectrum(&self) {
        let Some(spec) = self.platform.spectrum.as_ref() else { return };
        let e = &self.engine;
        let on = e.s.spectrum && self.window_visible && !self.window_minimized;
        spec.set_active(on);
        // motore nuovo attivo: un profilo con app mostra lo spettro delle sole sue app
        let p = e.selected_profile();
        let st = e.per_app();
        let own = e.per_app_on()
            && e.new_engine_on()
            && st.mode == meq_core::api::EngineMode::Exclusive
            && st.fallback.is_none()
            && !p.apps.is_empty()
            && p.name != e.s.default_profile;
        spec.set_channel(if own { Some(p.name.as_str()) } else { None });
    }

    /// uscita che senti davvero col motore nuovo (per la configurazione guidata)
    pub fn real_output(&self) -> Option<String> {
        let e = &self.engine;
        // motore acceso anche con l'EQ per app spento (profilo di base a tutto): l'uscita vera è la sua
        if e.engine_config().on && e.new_engine_on() && e.per_app().fallback.is_none() {
            Some(e.per_app().output)
        } else {
            None
        }
    }

    pub fn new_dialog(
        &mut self,
        title: String,
        message: String,
        buttons: Vec<String>,
        danger: bool,
    ) -> (DialogRequest, std::sync::mpsc::Receiver<usize>) {
        let id = self.dialog_next;
        self.dialog_next += 1;
        let (tx, rx) = std::sync::mpsc::channel();
        self.dialog_waiting.insert(id, tx);
        (DialogRequest { id, title, message, buttons, danger }, rx)
    }

    pub fn dialog_reply(&mut self, id: u64, button: usize) {
        if let Some(tx) = self.dialog_waiting.remove(&id) {
            let _ = tx.send(button);
        }
    }

    /// se la finestra si chiude prima della risposta vale "annulla"
    pub fn cancel_dialogs(&mut self) {
        for (_, tx) in self.dialog_waiting.drain() {
            let _ = tx.send(usize::MAX);
        }
    }
}
