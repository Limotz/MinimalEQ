//! Overlay sopra le altre finestre (anche i giochi in finestra senza bordi): l'indicatore del
//! profilo che suona e il mini pannello dell'analisi intelligente, comandato da tasti rapidi.
//!
//! La finestra è trasparente, non prende mai il focus e lascia passare i clic: il gioco resta in
//! primo piano. Niente iniezione nei giochi (è quello che gli anti-cheat puniscono): nello schermo
//! intero "esclusivo" Windows non mostra nessuna finestra sopra, e l'overlay semplicemente non si vede.
//!
//! I tasti li riceve il processo nativo; la pagina dell'overlay (`ui/renderer/overlay.ts`) decide
//! cosa fare e usa gli stessi comandi dell'analisi della finestra principale.

use crate::core::Shared;
use meq_core::model::HotKeys;
use parking_lot::Mutex;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutEvent, ShortcutState};

pub const LABEL: &str = "overlay";
/// la pagina dell'overlay riceve i tasti su questo canale: "panel", "start", "create", "cancel"
pub const HOTKEY: &str = "meq:hotkey";

/// dimensioni (logiche) della finestra: l'indicatore e, sotto, il pannello
const W: f64 = 300.0;
const H: f64 = 260.0;
const MARGIN: f64 = 12.0;

/// i tasti registrati adesso, con l'azione di ciascuno
static KEYS: Mutex<Vec<(Shortcut, &'static str)>> = Mutex::new(Vec::new());

/// Crea la finestra (nascosta: la mostra la pagina quando è pronta, niente lampo bianco)
pub fn create(app: &AppHandle) {
    let (x, y) = match app.primary_monitor().ok().flatten() {
        Some(m) => {
            let s = m.scale_factor();
            let (px, py) = (m.position().x as f64 / s, m.position().y as f64 / s);
            let mw = m.size().width as f64 / s;
            (px + mw - W - MARGIN, py + MARGIN)
        }
        None => (MARGIN, MARGIN),
    };
    let built = WebviewWindowBuilder::new(app, LABEL, WebviewUrl::App("overlay.html".into()))
        .title("MinimalEQ")
        .inner_size(W, H)
        .position(x, y)
        .decorations(false)
        .transparent(true)
        .background_color(tauri::window::Color(0, 0, 0, 0))
        .shadow(false)
        .resizable(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .focused(false)
        .focusable(false)
        .visible(false)
        .build();
    let Ok(w) = built else { return };
    let _ = w.set_ignore_cursor_events(true);
    #[cfg(windows)]
    if let Ok(h) = w.hwnd() {
        meq_platform::windows::overlay::prepare(h.0 as isize);
    }
    keep_on_top(app);
}

/// La pagina è pronta: si mostra (senza prendere il focus)
pub fn ready(app: &AppHandle) {
    if let Some(w) = app.get_webview_window(LABEL) {
        let _ = w.show();
        #[cfg(windows)]
        if let Ok(h) = w.hwnd() {
            meq_platform::windows::overlay::keep_on_top(h.0 as isize);
        }
    }
}

/// Ogni due secondi di nuovo in cima: un gioco che prende il focus si mette sopra a tutto
fn keep_on_top(app: &AppHandle) {
    let app = app.clone();
    let _ = std::thread::Builder::new().name("meq-overlay".into()).spawn(move || loop {
        std::thread::sleep(Duration::from_secs(2));
        let Some(w) = app.get_webview_window(LABEL) else { return };
        #[cfg(windows)]
        if w.is_visible().unwrap_or(false) {
            if let Ok(h) = w.hwnd() {
                meq_platform::windows::overlay::keep_on_top(h.0 as isize);
            }
        }
        #[cfg(not(windows))]
        let _ = w;
    });
}

/// Registra i tasti rapidi. Se un tasto è già preso da un altro programma restano quelli di prima
/// e si dice quale non va
pub fn register(app: &AppHandle, keys: &HotKeys) -> Result<(), String> {
    let mut parsed = Vec::new();
    for (k, action) in [(&keys.panel, "panel"), (&keys.start, "start"), (&keys.create, "create"), (&keys.cancel, "cancel"), (&keys.cycle, "cycle"), (&keys.compare, "compare")] {
        if k.is_empty() {
            continue;
        }
        let sc: Shortcut = k.parse().map_err(|_| meq_core::i18n::tf("tasto non valido: {key}", &[("key", &k)]))?;
        if parsed.iter().any(|(s, _)| *s == sc) {
            return Err(meq_core::i18n::tf("{key} è usato due volte", &[("key", &k)]));
        }
        parsed.push((sc, action));
    }
    let gs = app.global_shortcut();
    let old: Vec<Shortcut> = KEYS.lock().iter().map(|(s, _)| *s).collect();
    let _ = gs.unregister_multiple(old.clone());
    for (i, (sc, _)) in parsed.iter().enumerate() {
        if gs.register(*sc).is_err() {
            // si torna ai tasti di prima
            for (s, _) in &parsed[..i] {
                let _ = gs.unregister(*s);
            }
            for s in old {
                let _ = gs.register(s);
            }
            let name = [&keys.panel, &keys.start, &keys.create, &keys.cancel, &keys.cycle, &keys.compare]
                .into_iter()
                .find(|k| k.parse::<Shortcut>().ok() == Some(*sc))
                .cloned()
                .unwrap_or_default();
            return Err(meq_core::i18n::tf("{key} è già usato da un altro programma", &[("key", &name)]));
        }
    }
    *KEYS.lock() = parsed;
    Ok(())
}

/// Un tasto rapido premuto: lo si passa alla pagina dell'overlay
pub fn on_key(app: &AppHandle, sc: &Shortcut, ev: ShortcutEvent) {
    let action = KEYS.lock().iter().find(|(s, _)| s == sc).map(|(_, a)| *a);
    let Some(a) = action else { return };
    // confronto A/B: premuto = audio originale, lasciato = torna il profilo
    if a == "compare" {
        if let Some(shared) = app.try_state::<Shared>() {
            let shared = (*shared).clone();
            let mut c = shared.lock();
            c.engine.set_compare(ev.state() == ShortcutState::Pressed);
            c.touch();
        }
        return;
    }
    if ev.state() != ShortcutState::Pressed {
        return;
    }
    note(&format!("tasto rapido: {a}"));
    // profilo successivo della famiglia del gioco: lo fa il nativo, l'overlay lo vede dallo
    // stato (si riallarga col nome nuovo)
    if a == "cycle" {
        if let Some(shared) = app.try_state::<Shared>() {
            let shared = (*shared).clone();
            let next = shared.lock().engine.cycle_foreground();
            let changed = next.is_some();
            match next {
                Some(n) => note(&format!("profilo del gioco: {n}")),
                None => note("cambio profilo: l'app in primo piano ha un profilo solo"),
            }
            shared.lock().touch();
            // l'overlay mostra sotto il nome la famiglia del gioco, per qualche secondo
            if changed {
                let _ = app.emit_to(LABEL, HOTKEY, "cycle");
            }
        }
        return;
    }
    let _ = app.emit_to(LABEL, HOTKEY, a);
}

/// Sospende i tasti rapidi mentre nelle impostazioni se ne sceglie uno nuovo: registrati, Windows
/// li consegnerebbe come comando e il campo non li vedrebbe mai. `false` li rimette (quelli salvati)
pub fn pause(app: &AppHandle, shared: &Shared, paused: bool) {
    let gs = app.global_shortcut();
    if paused {
        let all: Vec<Shortcut> = KEYS.lock().iter().map(|(s, _)| *s).collect();
        let _ = gs.unregister_multiple(all);
    } else {
        let keys = shared.lock().engine.settings().keys.clone();
        // `register` toglie quelli in elenco (già tolti: niente di male) e rimette quelli salvati
        let _ = register(app, &keys);
    }
}

/// all'avvio: i tasti salvati
pub fn start(app: &AppHandle, shared: &Shared) {
    let keys = shared.lock().engine.settings().keys.clone();
    let Err(why) = register(app, &keys) else { return };
    note(&format!("tasti salvati non usabili ({why}): si torna a quelli di serie"));
    // tasti salvati non più usabili (presi da un altro programma, o doppi): quelli di serie,
    // e se neanche quelli vanno si parte senza; si cambiano dalle impostazioni
    let def = HotKeys::default();
    if register(app, &def).is_ok() {
        shared.lock().engine.set_keys(def);
    } else {
        let _ = register(app, &HotKeys { panel: String::new(), start: String::new(), create: String::new(), cancel: String::new(), cycle: String::new(), compare: String::new() });
    }
}

/// una riga nel registro di MinimalEQ (`engine.log`): serve a capire cosa è successo con l'overlay
pub fn note(msg: &str) {
    let msg: String = msg.chars().filter(|c| !c.is_control()).take(200).collect();
    meq_platform::excl::log::add(format!("overlay: {msg}"));
}
