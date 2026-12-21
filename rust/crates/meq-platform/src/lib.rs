//! Tutto quello che tocca il sistema operativo: un modulo per sistema. Il resto dell'app non sa
//! su cosa sta girando, e aggiungere un sistema vuol dire aggiungere un file qui.
//!
//! Su Windows il motore nuovo (esclusiva: cattura per processo, mix e uscita) è in Rust
//! (`excl` + `windows/excl`), come la lettura delle app in primo piano, che suonano e aperte
//! (`apps` + `windows/apps`), lo spettro (`spectrum` + `windows/spectrum`) e l'analisi
//! intelligente (`analysis` + `windows/analysis`), il catalogo delle app (`catalog` +
//! `windows/catalog`), la configurazione guidata (`windows/sysinfo`, `windows/setup`) e le
//! installazioni come amministratore (`windows/admin`): tutto nativo, nessun processo esterno.

pub mod analysis;
pub mod apps;
pub mod catalog;
pub mod download;
pub mod excl;
pub mod run;
pub mod spectrum;

#[cfg(target_os = "linux")]
pub mod linux;
#[cfg(target_os = "macos")]
pub mod mac;
#[cfg(windows)]
pub mod windows;

use meq_core::platform::Platform;
use std::path::PathBuf;

pub struct Paths {
    /// cartella delle impostazioni (`%APPDATA%\MinimalEQ`)
    pub user_data: PathBuf,
    /// eseguibile di MinimalEQ
    pub exe: PathBuf,
    /// cartella temporanea
    pub temp: PathBuf,
}

/// La lingua dell'app, da quella del sistema: italiano se è italiano, altrimenti inglese.
/// Su Windows è la prima lingua di visualizzazione preferita dell'utente (Impostazioni › Lingua),
/// letta con Win32_Globalization come tag BCP-47 ("it-IT", "en-US"…), non il formato delle date
pub fn system_lang() -> meq_core::i18n::Lang {
    #[cfg(windows)]
    {
        meq_core::i18n::from_tag(&windows_ui_language().unwrap_or_default())
    }
    #[cfg(not(windows))]
    {
        let tag = std::env::var("LC_ALL").or_else(|_| std::env::var("LC_MESSAGES")).or_else(|_| std::env::var("LANG")).unwrap_or_default();
        meq_core::i18n::from_tag(&tag)
    }
}

/// la prima lingua dell'interfaccia scelta dall'utente in Windows, come tag ("it-IT")
#[cfg(windows)]
fn windows_ui_language() -> Option<String> {
    use ::windows::Win32::Globalization::{GetUserPreferredUILanguages, MUI_LANGUAGE_NAME};
    use windows_core::PWSTR;
    let (mut count, mut len) = (0u32, 0u32);
    // prima chiamata: solo la lunghezza dell'elenco
    unsafe { GetUserPreferredUILanguages(MUI_LANGUAGE_NAME, &mut count, None, &mut len) }.ok()?;
    if len == 0 {
        return None;
    }
    let mut buf = vec![0u16; len as usize];
    unsafe { GetUserPreferredUILanguages(MUI_LANGUAGE_NAME, &mut count, Some(PWSTR(buf.as_mut_ptr())), &mut len) }.ok()?;
    // elenco di tag separati da zeri: basta il primo
    let first = buf.split(|&c| c == 0).next()?;
    (!first.is_empty()).then(|| String::from_utf16_lossy(first))
}

/// Sceglie l'implementazione del sistema in uso. Non ci sono edizioni: quello che un sistema sa
/// fare lo fa, e l'interfaccia nasconde da sé quello che non c'è.
pub fn load_platform(paths: Paths) -> Platform {
    build(paths)
}

#[cfg(windows)]
fn build(paths: Paths) -> Platform {
    windows::create_windows_platform(windows::WindowsPaths {
        exe: paths.exe,
        temp: paths.temp,
    })
}

#[cfg(target_os = "linux")]
fn build(paths: Paths) -> Platform {
    linux::create_linux_platform(linux::LinuxPaths {
        user_data: paths.user_data,
        exe: paths.exe,
    })
}

#[cfg(target_os = "macos")]
fn build(paths: Paths) -> Platform {
    mac::create_mac_platform(paths.exe)
}
