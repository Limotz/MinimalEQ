// Senza console su Windows in release: MinimalEQ è un'app con finestra, non un comando.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // lavori senza finestra (installazioni come amministratore, ripristino dopo un crash): si
    // fanno prima di Tauri, così non scatta l'istanza unica e non si apre niente
    #[cfg(windows)]
    if let Some(code) = meq_platform::windows::admin::command_line() {
        std::process::exit(code);
    }
    minimaleq_lib::run();
}
