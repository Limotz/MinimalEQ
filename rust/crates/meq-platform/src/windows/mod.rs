//! Windows: l'audio lo equalizza il motore di MinimalEQ (`excl`, uscita in esclusiva); app in
//! primo piano e che suonano, spettro, analisi, catalogo e configurazione guidata in Rust.
//! L'unica operazione da amministratore è l'installazione di VB-CABLE, che fa MinimalEQ stesso
//! rilanciato con `--admin` (vedi `admin.rs`).

pub mod admin;
pub mod analysis;
pub mod apps;
pub mod excl;
pub mod native;
pub mod overlay;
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

/// Avvio automatico con Windows: una voce nella chiave `Run` del registro dell'utente, con
/// `--hidden` per partire nell'area di notifica.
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
    /// eseguibile di MinimalEQ (per l'avvio automatico)
    pub exe: PathBuf,
    /// cartella temporanea per i download della configurazione guidata
    pub temp: PathBuf,
}

pub fn create_windows_platform(paths: WindowsPaths) -> Platform {
    let setup = setup::WindowsSetup::new(paths.temp);
    let router = excl::Router::new(paths.exe.clone());
    // app in primo piano e che suonano: servono al cambio automatico e all'analisi (chi ascoltare)
    let watcher = apps::AppWatcher::new();
    let monitor = excl::Monitor { router: Arc::clone(&router), apps: Arc::clone(&watcher) };
    Platform {
        backend: Arc::new(native::NativeBackend) as Arc<dyn AudioBackend>,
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
