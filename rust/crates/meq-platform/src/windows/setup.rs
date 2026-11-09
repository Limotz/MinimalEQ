//! Configurazione guidata (Windows): scarica VB-CABLE e lo fa installare a MinimalEQ stesso
//! rilanciato come amministratore (`admin.rs`), che ne controlla la firma digitale sulla sua
//! copia protetta.
//!
//! È l'unica installazione che serve: l'EQ lo applica il motore di MinimalEQ (vedi `native.rs`).

use crate::download::{download_file, fetch_text};
use crate::windows::admin;
use meq_core::platform::{FailCb, ProgressCb, SetupProvider, SetupResult, SysCb};
use std::path::PathBuf;
use std::sync::Arc;

// VB-CABLE (VB-Audio, donationware): si cerca l'ultimo pacchetto sulla pagina ufficiale; la firma
// digitale di VB-Audio sul programma di installazione si controlla come amministratore.
const CABLE_PAGE: &str = "https://vb-audio.com/Cable/";
const CABLE_FALLBACK: &str =
    "https://download.vb-audio.com/Download_CABLE/VBCABLE_Driver_Pack46.zip";

fn result_of(code: i32) -> SetupResult {
    match code {
        0 => SetupResult::Ok,
        3 => SetupResult::Denied,
        4 => SetupResult::Verify,
        5 => SetupResult::Timeout,
        _ => SetupResult::Error,
    }
}

fn latest_cable_url() -> String {
    // pagina non raggiungibile: si prova il pacchetto noto
    let Ok(html) = fetch_text(CABLE_PAGE, 2 * 1024 * 1024) else {
        return CABLE_FALLBACK.to_string();
    };
    let prefix = "https://download.vb-audio.com/Download_CABLE/VBCABLE_Driver_Pack";
    let mut best: Option<(u32, String)> = None;
    let mut rest = html.as_str();
    while let Some(i) = rest.find(prefix) {
        rest = &rest[i..];
        let after = &rest[prefix.len()..];
        let digits: String = after.chars().take_while(|c| c.is_ascii_digit()).collect();
        if !digits.is_empty() && after[digits.len()..].starts_with(".zip") {
            if let Ok(n) = digits.parse::<u32>() {
                let url = format!("{prefix}{digits}.zip");
                if best.as_ref().map(|(b, _)| n > *b).unwrap_or(true) {
                    best = Some((n, url));
                }
            }
        }
        rest = &rest[prefix.len()..];
    }
    best.map(|(_, u)| u).unwrap_or_else(|| CABLE_FALLBACK.to_string())
}

pub struct WindowsSetup {
    /// stato della configurazione, letto in Rust ogni 2 secondi
    sys: Arc<super::sysinfo::SysWatcher>,
    temp: PathBuf,
}

impl WindowsSetup {
    pub fn new(temp: PathBuf) -> Self {
        Self { sys: super::sysinfo::SysWatcher::new(), temp: temp.join("MinimalEQ-setup") }
    }

    fn cable_file(&self) -> PathBuf {
        self.temp.join("VBCABLE_Driver_Pack.zip")
    }
}

impl SetupProvider for WindowsSetup {
    fn on_sys(&self, cb: SysCb) {
        self.sys.on_sys(cb);
    }

    /// niente programma di supporto: non c'è niente che possa mancare
    fn on_fail(&self, _cb: FailCb) {}

    fn install_cable(&self, progress: ProgressCb<'_>) -> SetupResult {
        let file = self.cable_file();
        if download_file(&latest_cable_url(), &file, progress).is_err() {
            return SetupResult::Network;
        }
        progress(None);
        let r = admin::setup_cable(&file);
        let _ = std::fs::remove_file(&file);
        result_of(r)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn gli_esiti_dellinstallazione_diventano_messaggi() {
        use super::result_of;
        use meq_core::platform::SetupResult;
        assert_eq!(result_of(0), SetupResult::Ok);
        assert_eq!(result_of(3), SetupResult::Denied);
        assert_eq!(result_of(4), SetupResult::Verify);
        assert_eq!(result_of(5), SetupResult::Timeout);
        assert_eq!(result_of(1), SetupResult::Error);
        assert_eq!(result_of(-1), SetupResult::Error);
    }
}
