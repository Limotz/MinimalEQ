//! MinimalEQ: un processo unico, nativo. Avvia il motore, tiene lo stato, serve l'interfaccia
//! (`rust/ui`) in una WebView2 via Tauri e gestisce finestra, icona e uscita.

mod commands;
mod core;
mod dialogs;
mod emit;
mod overlay;
mod setup_run;
mod tray;
mod update;
mod visitor;

use crate::core::{Core, Shared};
use meq_core::api::{BackendKind, BackendStatus};
use meq_core::model::theme_of;
use meq_core::Store;
use tauri_plugin_notification::NotificationExt;
use parking_lot::Mutex;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Manager, WindowEvent};
use tauri_plugin_opener::OpenerExt;

/// il ciclo dell'interfaccia: 16 ms, cioè un fotogramma, per raggruppare gli aggiornamenti
const TICK: Duration = Duration::from_millis(16);

static QUITTING: AtomicBool = AtomicBool::new(false);
static BALLOON_SHOWN: AtomicBool = AtomicBool::new(false);

/// Impostazioni nella stessa cartella della versione 1.x e della 2.0, così i profili
/// esistenti si aprono senza conversioni: `%APPDATA%\MinimalEQ` su Windows.
pub(crate) fn user_data_dir() -> PathBuf {
    #[cfg(windows)]
    {
        if let Ok(appdata) = std::env::var("APPDATA") {
            return PathBuf::from(appdata).join("MinimalEQ");
        }
    }
    #[cfg(target_os = "macos")]
    {
        if let Ok(home) = std::env::var("HOME") {
            return PathBuf::from(home)
                .join("Library/Application Support")
                .join("MinimalEQ");
        }
    }
    #[cfg(target_os = "linux")]
    {
        let base = std::env::var("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|_| {
                PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| ".".into())).join(".config")
            });
        return base.join("MinimalEQ");
    }
    #[allow(unreachable_code)]
    PathBuf::from("MinimalEQ")
}

/// Icone e altri file di contorno: dall'installazione o, in sviluppo, dal repo.
pub fn resources(app: &AppHandle) -> PathBuf {
    if let Ok(dir) = app.path().resource_dir() {
        let packaged = dir.join("resources");
        if packaged.is_dir() {
            return packaged;
        }
    }
    repo_root().join("resources")
}

fn repo_root() -> PathBuf {
    // in sviluppo l'eseguibile sta in rust/target/debug: la radice è due cartelle più su
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| PathBuf::from("."))
}

/// L'icona di MinimalEQ è sempre arancione (finestra, barra delle applicazioni, area di notifica e
/// logo nella pagina): è il marchio dell'app, non segue il colore delle onde scelto.
pub(crate) const LOGO_COLOR: &str = "arancione";

/// Icona della finestra (barra delle applicazioni e Alt+Tab)
fn window_image(app: &AppHandle) -> Option<tauri::image::Image<'static>> {
    let file = resources(app).join("icons").join(format!("window-{LOGO_COLOR}.png"));
    tauri::image::Image::from_path(file).ok()
}

/// "#rrggbb" -> colore di Tauri. I valori sono quelli del CSS (`--bg` di ogni tema).
fn hex_color(hex: &str) -> Option<tauri::window::Color> {
    let h = hex.strip_prefix('#')?;
    if h.len() != 6 {
        return None;
    }
    let v = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).ok();
    Some(tauri::window::Color(v(0)?, v(2)?, v(4)?, 255))
}

/// Tema e colore delle onde applicati alla finestra vera e propria: icona, sfondo sotto la
/// pagina (si vede solo mentre ridimensioni) e icona nell'area di notifica.
pub fn apply_look(app: &AppHandle, shared: &Shared) {
    let theme = theme_of(shared.lock().engine.settings());
    if let Some(w) = app.get_webview_window("main") {
        if let Some(img) = window_image(app) {
            let _ = w.set_icon(img);
        }
        let _ = w.set_background_color(hex_color(theme.bg()));
    }
    tray::update(app, shared);
}

pub fn show_main(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        if w.is_minimized().unwrap_or(false) {
            let _ = w.unminimize();
        }
        let _ = w.show();
        let _ = w.set_focus();
    }
}

/// `shell.openExternal` apriva solo indirizzi fissi: qui vale la stessa regola, i comandi
/// passano solo le due pagine ufficiali.
pub fn open_link_safe(app: &AppHandle, url: &str) {
    if url.starts_with("https://") {
        let _ = app.opener().open_url(url, None::<&str>);
    }
}

/// Lo stato del backend si legge fuori dal lock: dove l'audio passa da un componente di sistema
/// (PipeWire su Linux) interrogarlo può prendersi qualche decina di millisecondi. Dove invece
/// l'EQ lo applica il motore di MinimalEQ lo stato è già in memoria e si legge subito.
fn refresh_backend_async(shared: &Shared) {
    {
        let mut c = shared.lock();
        if c.engine.per_app_on() {
            c.engine.refresh_backend();
            return;
        }
    }
    let shared = shared.clone();
    std::thread::Builder::new()
        .name("meq-backend".into())
        .spawn(move || {
            let backend = shared.lock().platform.backend.clone();
            let st = backend.status();
            // se è cambiato il motore lo segna, e il ticker lo manda
            shared.lock().engine.set_backend_status(st);
        })
        .ok();
}

/// Chiude in ordine la parte che tocca il sistema: i profili sul disco, l'uscita predefinita
/// rimessa com'era e l'audio senza filtri. La usano sia l'uscita vera e propria sia
/// l'aggiornamento, prima che l'installer sostituisca l'eseguibile.
pub fn teardown(app: &AppHandle) {
    if let Some(shared) = app.try_state::<Shared>() {
        let shared = (*shared).clone();
        let store = shared.lock().store.clone();
        store.flush(Duration::from_millis(1500));
        // il motore rimette l'uscita predefinita di prima e lascia l'audio senza filtri:
        // va atteso, ma non oltre i 3 secondi: chiudere non deve mai sembrare un blocco
        shared.lock().engine.dispose();
    }
}

/// Riavvia MinimalEQ (VB-CABLE appena installato, aggiornamento). Profili salvati e audio
/// rimesso com'era prima, come all'uscita. Va segnato che stiamo uscendo: altrimenti la richiesta
/// di uscita che Tauri manda per riavviare verrebbe fermata (l'app resta nell'area di notifica).
pub fn restart(app: &AppHandle) -> ! {
    QUITTING.store(true, Ordering::SeqCst);
    teardown(app);
    app.restart()
}

pub fn quit(app: &AppHandle) {
    if QUITTING.swap(true, Ordering::SeqCst) {
        return;
    }
    let app = app.clone();
    std::thread::Builder::new()
        .name("meq-quit".into())
        .spawn(move || {
            teardown(&app);
            app.exit(0);
        })
        .ok();
}

// ---------- avvio ----------

/// Avvio nell'area di notifica: `--hidden` (avvio automatico con Windows) o `--tray`.
fn start_hidden() -> bool {
    std::env::args().any(|a| a == "--hidden" || a == "--tray")
}

pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            show_main(app);
        }))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(overlay::on_key)
                .build(),
        )
        .setup(|app| {
            let handle = app.handle().clone();
            let settings_file = user_data_dir().join("settings.json");
            let settings = Store::load(&settings_file);
            let store = Arc::new(Store::new(settings_file));

            let platform = meq_platform::load_platform(meq_platform::Paths {
                user_data: user_data_dir(),
                exe: std::env::current_exe().unwrap_or_default(),
                temp: std::env::temp_dir(),
            });

            let setup_file = meq_core::setup::setup_file(&user_data_dir());
            let shared: Shared = Arc::new(Mutex::new(Core::new(
                settings,
                platform.clone(),
                Arc::clone(&store),
                setup_file,
            )));
            app.manage(Arc::clone(&shared));

            // ---------- la finestra ----------
            // si apre quando la pagina è pronta (comando `ui_ready`): niente lampo bianco
            if let Some(w) = handle.get_webview_window("main") {
                let _ = w.set_title("MinimalEQ");
            }

            // ---------- quello che arriva dal sistema ----------
            wire_platform(&handle, &shared);

            tray::create(&handle, &shared);
            // icona e sfondo nel tema e nel colore delle onde salvati
            apply_look(&handle, &shared);

            {
                let mut c = shared.lock();
                // i profili pronti («Profili default»), la prima volta
                c.engine.add_presets();
                c.engine.start();
                let autostart = c.platform.autostart.clone();
                drop(c);
                let shared2 = shared.clone();
                std::thread::spawn(move || {
                    let on = autostart.get();
                    shared2.lock().engine.set_autostart(on);
                });
            }
            refresh_backend_async(&shared);
            start_ticker(&handle, &shared);

            // overlay sopra i giochi e tasti rapidi
            overlay::create(&handle);
            overlay::start(&handle, &shared);

            // aggiornamenti: il primo sguardo dopo dieci secondi, poi ogni sei ore
            app.manage(Arc::new(update::Updates::default()));
            update::start(&handle);

            Ok(())
        })
        .on_menu_event(|app, event| {
            if let Some(shared) = app.try_state::<Shared>() {
                let shared = (*shared).clone();
                tray::on_menu(app, &shared, event.id().as_ref());
            }
        })
        .on_window_event(|window, event| {
            // solo la finestra principale: l'overlay non si chiude, non si riduce e non conta come finestra aperta
            if window.label() != "main" {
                return;
            }
            let app = window.app_handle().clone();
            let Some(shared) = app.try_state::<Shared>() else { return };
            let shared = (*shared).clone();
            match event {
                WindowEvent::CloseRequested { api, .. } => {
                    if QUITTING.load(Ordering::SeqCst) {
                        return;
                    }
                    // chiudendo la finestra MinimalEQ resta nell'area di notifica
                    api.prevent_close();
                    let _ = window.hide();
                    {
                        let mut c = shared.lock();
                        c.window_visible = false;
                        c.update_spectrum();
                        c.cancel_dialogs();
                        c.store.clone().flush(Duration::from_millis(800));
                    }
                    if !BALLOON_SHOWN.swap(true, Ordering::SeqCst) {
                        // l'avviso "sono qui nell'area di notifica", una volta sola per sessione
                        let _ = app
                            .notification()
                            .builder()
                            .title("MinimalEQ")
                            .body(
                                "Continuo a funzionare qui. Clic sull'icona per riaprire, \
                                 clic destro per i profili.",
                            )
                            .show();
                    }
                }
                WindowEvent::Focused(on) => {
                    {
                        let mut c = shared.lock();
                        c.engine.set_window_focused(*on);
                        if *on {
                            c.window_visible = true;
                            c.window_minimized = false;
                            c.update_spectrum();
                        }
                    }
                    if *on {
                        refresh_backend_async(&shared);
                    }
                }
                WindowEvent::Resized(_) => {
                    let min = window.is_minimized().unwrap_or(false);
                    let vis = window.is_visible().unwrap_or(false);
                    let mut c = shared.lock();
                    if c.window_minimized != min || c.window_visible != vis {
                        c.window_minimized = min;
                        c.window_visible = vis;
                        c.update_spectrum();
                    }
                }
                WindowEvent::Destroyed => {
                    let mut c = shared.lock();
                    c.window_visible = false;
                    c.dancing = false;
                    c.update_spectrum();
                    c.cancel_dialogs();
                    if let Some(an) = c.platform.analysis.clone() {
                        // ricaricando la pagina l'analisi resterebbe senza nessuno che la guarda
                        an.stop();
                    }
                }
                _ => {}
            }
        })
        .invoke_handler(tauri::generate_handler![
            ui_ready,
            commands::get_state,
            commands::dialog_reply,
            commands::dispatch,
            commands::rename,
            commands::remove,
            commands::export_profile,
            commands::import_profiles,
            commands::export_diagnostics,
            commands::import_headphones,
            commands::drop_headphones,
            commands::add_apps,
            commands::app_catalog,
            commands::set_keys,
            commands::pause_keys,
            commands::overlay_ready,
            commands::overlay_note,
            commands::analysis_start_foreground,
            commands::set_autostart,
            commands::backend_action,
            commands::setup_action,
            commands::open_link,
            commands::analysis_apps,
            commands::analysis_start,
            commands::analysis_finish,
            commands::analysis_stop,
            commands::window_action,
            commands::update_state,
            commands::update_check,
            commands::update_install,
            commands::visitor_ready,
            commands::visitor_dance,
        ])
        .build(tauri::generate_context!())
        .expect("MinimalEQ non si avvia")
        .run(|_app, event| {
            // con la finestra chiusa l'app resta nell'area di notifica
            if let tauri::RunEvent::ExitRequested { api, .. } = event {
                if !QUITTING.load(Ordering::SeqCst) {
                    api.prevent_exit();
                }
            }
        });
}

/// La pagina è pronta: la finestra si apre col colore del tema, mai bianca.
#[tauri::command]
fn ui_ready(app: AppHandle, shared: tauri::State<'_, Shared>) {
    if !start_hidden() {
        if let Some(w) = app.get_webview_window("main") {
            let _ = w.show();
        }
        shared.lock().window_visible = true;
    }
    shared.lock().update_spectrum();
}

/// Collega i messaggi del sistema operativo al motore: istantanee delle app, stato del motore
/// "EQ per app", spettro, analisi e controllo del PC per la configurazione guidata.
fn wire_platform(app: &AppHandle, shared: &Shared) {
    let platform = shared.lock().platform.clone();

    // app in primo piano / che suonano / aperte: circa una volta al secondo
    {
        let shared = shared.clone();
        platform.monitor.start(Box::new(move |snap| {
            shared.lock().engine.on_snapshot(snap);
            visitor::on_snapshot(&shared);
        }));
    }

    if let Some(per_app) = platform.per_app.as_ref() {
        let shared = shared.clone();
        per_app.on_status(Box::new(move |st| {
            shared.lock().engine.on_engine_status(st);
        }));
    }

    if let Some(spec) = platform.spectrum.as_ref() {
        let app = app.clone();
        spec.on_data(Box::new(move |levels| {
            emit::spectrum(&app, &levels);
        }));
    }

    if let Some(an) = platform.analysis.as_ref() {
        let app = app.clone();
        an.on_data(Box::new(move |m| {
            emit::analysis(&app, &m);
        }));
    }

    if let Some(setup) = platform.setup.as_ref() {
        {
            let shared = shared.clone();
            let app = app.clone();
            setup.on_sys(Box::new(move |sys| {
                let park = {
                    let mut c = shared.lock();
                    let (real, fallback, why) = c.engine_where();
                    c.setup.set_engine(real, fallback, why);
                    let effects = c.setup.on_sys(sys);
                    // qualcosa è cambiato sotto: si rilegge anche il messaggio in basso
                    if effects.changed {
                        c.touch();
                        c.recheck_backend_at = Some(Instant::now() + Duration::from_millis(500));
                    }
                    // VB-CABLE appena installato: diventa l'uscita di parcheggio
                    if c.park_on_cable {
                        c.setup.cable_id()
                    } else {
                        None
                    }
                };
                if let Some(id) = park {
                    let mut c = shared.lock();
                    c.park_on_cable = false;
                    c.engine.set_park_device(id);
                }
                // la prima configurazione la fa l'app da sola, una volta sola
                setup_run::maybe_auto(&shared, &app);
            }));
        }
        {
            let shared = shared.clone();
            setup.on_fail(Box::new(move |reason| {
                let mut c = shared.lock();
                if c.setup.on_fail(reason) {
                    c.touch();
                }
            }));
        }
    }
}

/// Un solo filo che fa scattare i tempi del motore e manda lo stato all'interfaccia al massimo
/// una volta ogni 16 ms: fa scattare le scadenze del motore (applicazione e invio al motore).
fn start_ticker(app: &AppHandle, shared: &Shared) {
    let app = app.clone();
    let shared = shared.clone();
    std::thread::Builder::new()
        .name("meq-tick".into())
        .spawn(move || loop {
            std::thread::sleep(TICK);
            if QUITTING.load(Ordering::SeqCst) {
                return;
            }
            let (send, recheck) = {
                let mut c = shared.lock();
                c.engine.tick();
                for e in c.engine.take_apply_errors() {
                    c.engine.set_backend_status(BackendStatus {
                        kind: BackendKind::Error,
                        message: meq_core::i18n::tf("Errore nello scrivere il profilo: {why}", &[("why", &e)]),
                        action: None,
                    });
                }
                let recheck = match c.recheck_backend_at {
                    Some(t) if t <= Instant::now() => {
                        c.recheck_backend_at = None;
                        true
                    }
                    _ => false,
                };
                let send = c.take_pending();
                if send {
                    c.update_spectrum();
                }
                (send, recheck)
            };
            if recheck {
                refresh_backend_async(&shared);
            }
            if send {
                emit::state(&app, &shared);
                tray::update(&app, &shared);
            }
        })
        .ok();
}

