// Senza console su Windows in release: MinimalEQ è un'app con finestra, non un comando.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // la lingua di Windows, prima di tutto il resto: italiano se è italiano, se no inglese
    // (MINIMALEQ_LANG=en o =it la forza: per provare l'altra lingua senza cambiare quella di Windows)
    let lang = match std::env::var("MINIMALEQ_LANG") {
        Ok(tag) if !tag.trim().is_empty() => meq_core::i18n::from_tag(&tag),
        _ => meq_platform::system_lang(),
    };
    meq_core::i18n::set_lang(lang);
    // lavori senza finestra (installazioni come amministratore, ripristino dopo un crash): si
    // fanno prima di Tauri, così non scatta l'istanza unica e non si apre niente
    #[cfg(windows)]
    if let Some(code) = meq_platform::windows::admin::command_line() {
        std::process::exit(code);
    }
    minimaleq_lib::run();
}
