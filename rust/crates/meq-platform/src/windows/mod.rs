//! Windows: audio tramite Equalizer APO; app in primo piano e che suonano, spettro e analisi in
//! Rust; catalogo, configurazione e motore di oggi ancora dall'helper MinimalEQHelper.exe.

pub mod analysis;
pub mod apo;
pub mod apps;
pub mod excl;
pub mod helper;
pub mod setup;
pub mod spectrum;
pub mod sysinfo;
pub mod catalog;

use crate::run::run;
use meq_core::platform::{
    AnalysisSource, AppCatalogSource, AppMonitor, Autostart, AudioBackend, PerAppEngine, Platform,
    SetupProvider, SpectrumSource,
};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

const RUN_KEY: &str = "HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const RUN_NAME: &str = "MinimalEQ";

/// Avvio automatico con Windows: la stessa chiave del registro che usava Electron
/// (`setLoginItemSettings`), con `--hidden` per partire nell'area di notifica.
struct WindowsAutostart {
    exe: PathBuf,
}

impl Autostart for WindowsAutostart {
    fn get(&self) -> bool {
        run(
            "reg.exe",
            &["query", RUN_KEY, "/v", RUN_NAME],
            Duration::from_millis(4000),
        )
        .code
            == 0
    }

    fn set(&self, on: bool) -> Result<(), String> {
        let r = if on {
            let value = format!("\"{}\" --hidden", self.exe.display());
            run(
                "reg.exe",
                &["add", RUN_KEY, "/v", RUN_NAME, "/t", "REG_SZ", "/d", &value, "/f"],
                Duration::from_millis(6000),
            )
        } else {
            run(
                "reg.exe",
                &["delete", RUN_KEY, "/v", RUN_NAME, "/f"],
                Duration::from_millis(6000),
            )
        };
        if r.code == 0 {
            Ok(())
        } else {
            Err("registro non scrivibile".into())
        }
    }
}

pub struct WindowsPaths {
    /// MinimalEQHelper.exe
    pub helper: PathBuf,
    /// eseguibile di MinimalEQ (per l'avvio automatico)
    pub exe: PathBuf,
    /// cartella temporanea per i download della configurazione guidata
    pub temp: PathBuf,
}

pub fn create_windows_platform(paths: WindowsPaths) -> Platform {
    let helper = helper::Helper::new(paths.helper.clone());
    let setup = setup::WindowsSetup::new(paths.helper.clone(), Arc::clone(&helper), paths.temp);
    // motore nuovo in Rust; il motore di oggi resta nell'helper (ripiego e motore nuovo spento)
    let router = excl::Router::new(Arc::clone(&helper), paths.helper.clone());
    // app in primo piano e che suonano: servono al cambio automatico e all'analisi (chi ascoltare)
    let watcher = apps::AppWatcher::new();
    let monitor = excl::Monitor { helper: Arc::clone(&helper), router: Arc::clone(&router), apps: Arc::clone(&watcher) };
    Platform {
        backend: Arc::new(apo::EqualizerApo::new(paths.helper)) as Arc<dyn AudioBackend>,
        monitor: Arc::new(monitor) as Arc<dyn AppMonitor>,
        autostart: Arc::new(WindowsAutostart { exe: paths.exe }),
        per_app: Some(router as Arc<dyn PerAppEngine>),
        setup: Some(Arc::new(setup) as Arc<dyn SetupProvider>),
        spectrum: Some(Arc::new(spectrum::SpectrumHandle(spectrum::Spectrum::new())) as Arc<dyn SpectrumSource>),
        analysis: Some(Arc::new(analysis::AnalysisHandle(analysis::Analysis::new(Arc::clone(&watcher)))) as Arc<dyn AnalysisSource>),
        catalog: Some(catalog::Catalog::new(Arc::clone(&watcher)) as Arc<dyn AppCatalogSource>),
        app_filters: vec![("Programmi".to_string(), vec!["exe".to_string()])],
        app_hint: "file .exe".to_string(),
    }
}
