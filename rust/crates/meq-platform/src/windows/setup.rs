//! Configurazione guidata (Windows): scarica Equalizer APO e VB-CABLE e li fa installare
//! all'helper, che si eleva una volta sola e verifica i file sulla sua copia protetta.
//! Porta di `WindowsSetup` in `src/main/platform/windows.ts`.

use crate::download::{download_file, fetch_text};
use crate::run::run;
use crate::windows::helper::Helper;
use meq_core::platform::{FailCb, ProgressCb, SetupProvider, SetupResult, SysCb};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

// Equalizer APO 1.4.2 (x64) dal progetto ufficiale su SourceForge; l'MD5 è quello pubblicato nel
// feed dei file del progetto e viene ricontrollato dall'helper prima di eseguire l'installazione.
const APO_URL: &str =
    "https://downloads.sourceforge.net/project/equalizerapo/1.4.2/EqualizerAPO-x64-1.4.2.exe";
const APO_MD5: &str = "410aab9749ae4673b950bc29a4eb226f";
// VB-CABLE (VB-Audio, donationware): si cerca l'ultimo pacchetto sulla pagina ufficiale; la firma
// digitale di VB-Audio sul programma di installazione la controlla l'helper.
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
    helper_exe: PathBuf,
    helper: Arc<Helper>,
    /// stato della configurazione, letto in Rust ogni 2 secondi
    sys: Arc<super::sysinfo::SysWatcher>,
    temp: PathBuf,
}

impl WindowsSetup {
    pub fn new(helper_exe: PathBuf, helper: Arc<Helper>, temp: PathBuf) -> Self {
        Self { helper_exe, helper, sys: super::sysinfo::SysWatcher::new(), temp: temp.join("MinimalEQ-setup") }
    }

    fn apo_file(&self) -> PathBuf {
        self.temp.join("EqualizerAPO-x64-1.4.2.exe")
    }

    fn cable_file(&self) -> PathBuf {
        self.temp.join("VBCABLE_Driver_Pack.zip")
    }
}

impl SetupProvider for WindowsSetup {
    fn on_sys(&self, cb: SysCb) {
        self.sys.on_sys(cb);
    }

    fn on_fail(&self, cb: FailCb) {
        self.helper.on_fail_cb(cb);
    }

    fn install_apo(&self, progress: ProgressCb<'_>) -> SetupResult {
        let file = self.apo_file();
        match download_file(APO_URL, &file, progress) {
            Ok(md5) if md5 == APO_MD5 => {}
            Ok(_) => {
                let _ = std::fs::remove_file(&file);
                return SetupResult::Verify;
            }
            Err(_) => return SetupResult::Network,
        }
        progress(None);
        // l'installazione aspetta che l'utente chiuda la scelta dei dispositivi: tempo abbondante
        let r = run(
            &self.helper_exe,
            &["setup-apo", &file.to_string_lossy()],
            Duration::from_secs(35 * 60),
        );
        let _ = std::fs::remove_file(&file);
        result_of(r.code)
    }

    fn install_cable(&self, progress: ProgressCb<'_>) -> SetupResult {
        let file = self.cable_file();
        if download_file(&latest_cable_url(), &file, progress).is_err() {
            return SetupResult::Network;
        }
        progress(None);
        let r = run(
            &self.helper_exe,
            &["setup-cable", &file.to_string_lossy()],
            Duration::from_secs(12 * 60),
        );
        let _ = std::fs::remove_file(&file);
        result_of(r.code)
    }

    /// Prima configurazione automatica: si scarica tutto quello che manca, poi l'helper si eleva
    /// UNA volta sola e installa Equalizer APO e VB-CABLE di fila.
    fn install_all(
        &self,
        need_apo: bool,
        need_cable: bool,
        progress: ProgressCb<'_>,
    ) -> (SetupResult, SetupResult) {
        let apo_file = self.apo_file();
        let cable_file = self.cable_file();
        let both = need_apo && need_cable;
        // due download in uno: la barra va da 0 a 100 una volta sola
        let slice = |from: u32, to: u32| {
            move |pct: Option<u8>| {
                progress(pct.map(|p| (from + (p as u32 * (to - from)) / 100).min(100) as u8))
            }
        };
        let cleanup = || {
            let _ = std::fs::remove_file(&apo_file);
            let _ = std::fs::remove_file(&cable_file);
        };

        if need_apo {
            let p = if both { slice(0, 50) } else { slice(0, 100) };
            match download_file(APO_URL, &apo_file, &p) {
                Ok(md5) if md5 == APO_MD5 => {}
                Ok(_) => {
                    let _ = std::fs::remove_file(&apo_file);
                    return (SetupResult::Verify, SetupResult::Error);
                }
                Err(_) => {
                    cleanup();
                    return (SetupResult::Network, SetupResult::Network);
                }
            }
        }
        if need_cable {
            let p = if both { slice(50, 100) } else { slice(0, 100) };
            if download_file(&latest_cable_url(), &cable_file, &p).is_err() {
                cleanup();
                return (
                    if need_apo { SetupResult::Network } else { SetupResult::Ok },
                    SetupResult::Network,
                );
            }
        }
        progress(None);
        let apo_arg = if need_apo { apo_file.to_string_lossy().to_string() } else { "-".into() };
        let cable_arg =
            if need_cable { cable_file.to_string_lossy().to_string() } else { "-".into() };
        let r = run(
            &self.helper_exe,
            &["setup-all", &apo_arg, &cable_arg],
            Duration::from_secs(40 * 60),
        );
        cleanup();
        // 10 = Equalizer APO installato, VB-CABLE no (succede, e non blocca l'EQ su tutto l'audio)
        if r.code == 10 {
            return (SetupResult::Ok, SetupResult::Error);
        }
        let res = result_of(r.code);
        (
            if need_apo { res } else { SetupResult::Ok },
            if need_cable { res } else { SetupResult::Ok },
        )
    }

    fn open_device_selector(&self) -> SetupResult {
        result_of(run(&self.helper_exe, &["devsel"], Duration::from_secs(60)).code)
    }

    fn restart_pc(&self) {
        // riavvio normale di Windows (le app possono ancora chiedere di salvare)
        run(
            "shutdown.exe",
            &[
                "/r",
                "/t",
                "5",
                "/d",
                "p:4:2",
                "/c",
                "MinimalEQ: riavvio per attivare Equalizer APO",
            ],
            Duration::from_secs(8),
        );
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn gli_esiti_dellhelper_diventano_messaggi() {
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
