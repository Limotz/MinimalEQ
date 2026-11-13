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
/// Su Windows è la lingua dell'interfaccia di Windows (quella dei menu), non il formato delle date
pub fn system_lang() -> meq_core::i18n::Lang {
    #[cfg(windows)]
    {
        #[link(name = "kernel32")]
        extern "system" {
            fn GetUserDefaultUILanguage() -> u16;
        }
        // l'id della lingua principale sta nei 10 bit bassi: 0x10 = italiano
        let id = unsafe { GetUserDefaultUILanguage() };
        if id & 0x3FF == 0x10 {
            meq_core::i18n::Lang::It
        } else {
            meq_core::i18n::Lang::En
        }
    }
    #[cfg(not(windows))]
    {
        let tag = std::env::var("LC_ALL").or_else(|_| std::env::var("LC_MESSAGES")).or_else(|_| std::env::var("LANG")).unwrap_or_default();
        meq_core::i18n::from_tag(&tag)
    }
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
