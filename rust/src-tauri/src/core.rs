//! Stato dell'applicazione: motore, configurazione guidata, salvataggio e finestre di messaggio.
//! È la fotografia che l'interfaccia riceve a ogni cambiamento (`AppState`).

use meq_core::api::{AppState, DialogRequest, SetupState};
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
    /// qualcosa è cambiato sotto (nuova uscita, VB-CABLE appena installato): si rilegge lo stato
    /// del backend poco dopo
    pub recheck_backend_at: Option<Instant>,
    /// finestra visibile e non ridotta a icona: lo spettro gira solo così
    pub window_visible: bool,
    pub window_minimized: bool,
    /// quanta musica è suonata: dopo un po' arriva una sorpresa (`visitor.rs`)
    pub music: crate::visitor::MusicClock,
    /// il personaggio balla: gli serve il suono anche con lo spettro spento
    pub dancing: bool,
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
            music: Default::default(),
            dancing: false,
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
        let per_app = e.per_app();
        AppState {
            version: env!("CARGO_PKG_VERSION").to_string(),
            platform: PLATFORM,
            settings: e.settings().clone(),
            profiles: e.profile_views(&per_app),
            selected: e.selected_profile().name.clone(),
            active: e.active().to_string(),
            status_text: e.status_text(),
            backend: e.backend_status().clone(),
            autostart: e.autostart(),
            app_hint: self.app_hint.clone(),
            per_app,
            setup: self.setup_state(),
            dirty: e.dirty(),
            analysis: self.platform.analysis.is_some(),
            spectrum: self.platform.spectrum.is_some(),
            playing: e.playing(),
            loudness_atten: e.loudness_atten(),
            volume_db: e.windows_volume_db(),
            foreground: e.foreground_app(),
            lang: meq_core::i18n::lang(),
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
        let on = (e.settings().spectrum || self.dancing) && self.window_visible && !self.window_minimized;
        spec.set_active(on);
        // motore nuovo attivo: un profilo con app mostra lo spettro delle sole sue app
        let p = e.selected_profile();
        let st = e.per_app();
        let own = e.settings().spectrum
            && e.per_app_on()
            && e.new_engine_on()
            && st.mode == meq_core::api::EngineMode::Exclusive
            && st.fallback.is_none()
            && !p.apps.is_empty()
            && p.name != e.settings().default_profile
            // il personaggio balla con quello che suona davvero, anche se non è un'app di questo
            // profilo (il grafico intanto resta fermo: lo decide la pagina)
            && !(self.dancing && !e.playing().iter().any(|x| p.apps.contains(x)));
        spec.set_channel(if own { Some(p.name.as_str()) } else { None });
    }

    /// Stato del motore per la configurazione guidata: dove stai davvero sentendo l'audio, se il
    /// motore non ce la fa su quell'uscita perché (`fallback`), e cosa sta dicendo mentre non
    /// suona ancora (terzo valore: si mostra solo se il motore non parte mai).
    pub fn engine_where(&self) -> (Option<String>, Option<String>, Option<String>) {
        let e = &self.engine;
        let st = e.per_app();
        if st.fallback.is_some() {
            return (None, st.fallback, st.error);
        }
        if e.engine_config().on && e.new_engine_on() && st.running {
            (Some(st.output), None, None)
        } else {
            (None, None, st.error)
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
