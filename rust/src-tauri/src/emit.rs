//! Messaggi dal processo nativo all'interfaccia. I nomi dei canali sono gli stessi che ascolta
//! `rust/ui/bridge.ts` (`on('meq:…')`).

use crate::core::Shared;
use meq_core::api::{AnalysisMsg, DialogRequest};
use tauri::{AppHandle, Emitter, Manager};

pub const STATE: &str = "meq:state";
pub const SPECTRUM: &str = "meq:spectrum";
pub const ANALYSIS: &str = "meq:analysis";
pub const DIALOG: &str = "meq:dialog";

/// Lo stato completo all'interfaccia. Lo chiama solo il ticker (`lib.rs`), quando il motore o
/// la shell hanno segnato un cambiamento: chi cambia qualcosa lo segna e basta (glossario:
/// «Notifica alla UI»).
pub(crate) fn state(app: &AppHandle, shared: &Shared) {
    // lo stato si costruisce col lock preso e si invia dopo averlo lasciato
    let s = { shared.lock().state() };
    let _ = app.emit(STATE, s);
}

/// ~30 volte al secondo: va dritto all'interfaccia, non passa dallo stato
pub fn spectrum(app: &AppHandle, levels: &[u8]) {
    if app
        .get_webview_window("main")
        .and_then(|w| w.is_visible().ok())
        .unwrap_or(false)
    {
        let _ = app.emit(SPECTRUM, levels);
    }
}

/// l'analisi arriva anche a finestra ridotta a icona (intanto giochi)
pub fn analysis(app: &AppHandle, m: &AnalysisMsg) {
    let _ = app.emit(ANALYSIS, m);
}

pub fn dialog(app: &AppHandle, d: &DialogRequest) {
    let _ = app.emit(DIALOG, d);
}
