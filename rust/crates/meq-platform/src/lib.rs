//! Tutto quello che tocca il sistema operativo: un modulo per sistema, come nella versione
//! Electron (`src/main/platform/`). Il resto dell'app non sa su cosa sta girando.
//!
//! Su Windows il motore nuovo (esclusiva: cattura per processo, mix e uscita) è in Rust
//! (`excl` + `windows/excl`), come la lettura delle app in primo piano, che suonano e aperte
//! (`apps` + `windows/apps`), lo spettro (`spectrum` + `windows/spectrum`) e l'analisi
//! intelligente (`analysis` + `windows/analysis`). Il resto (motore di oggi, catalogo,
//! configurazione) passa ancora dal programma di supporto `MinimalEQHelper.exe`
//! (`native/windows/*.cs`), che si porta in Rust a fasi.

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

/// Pagina ufficiale di Equalizer APO: l'unico indirizzo che l'app apre nel browser insieme a
/// quello di VB-CABLE (come la versione Electron, che passava solo indirizzi fissi).
pub const APO_DOWNLOAD: &str = "https://sourceforge.net/projects/equalizerapo/";

pub struct Paths {
    /// cartella delle impostazioni (`%APPDATA%\MinimalEQ`)
    pub user_data: PathBuf,
    /// eseguibile di MinimalEQ
    pub exe: PathBuf,
    /// `MinimalEQHelper.exe` (solo Windows)
    pub helper: PathBuf,
    /// cartella temporanea
    pub temp: PathBuf,
}

/// Sceglie l'implementazione del sistema in uso. Nella Lite le parti Pro vengono tolte, così il
/// resto dell'app si comporta come su un sistema che non le supporta (interruttori nascosti).
pub fn load_platform(paths: Paths) -> Platform {
    #[allow(unused_mut)]
    let mut p = build(paths);
    if !meq_core::edition::IS_PRO {
        p.per_app = None;
        p.analysis = None;
        p.spectrum = None;
    }
    p
}

#[cfg(windows)]
fn build(paths: Paths) -> Platform {
    windows::create_windows_platform(windows::WindowsPaths {
        helper: paths.helper,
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
