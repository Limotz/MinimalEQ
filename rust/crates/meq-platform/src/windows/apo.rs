//! Windows: l'audio passa da Equalizer APO. MinimalEQ gli scrive un solo file di configurazione
//! (`minimaleq-active.txt`), che APO rilegge appena cambia.
//! Porta di `EqualizerApo` in `src/main/platform/windows.ts`.

use crate::run::run;
use meq_core::api::{BackendAction, BackendActionId, BackendKind, BackendStatus};
use meq_core::dsp::{effective_preamp, to_fixed};
use meq_core::model::Profile;
use meq_core::platform::AudioBackend;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

const ACTIVE_FILE: &str = "minimaleq-active.txt";
pub const APO_DOWNLOAD: &str = "https://sourceforge.net/projects/equalizerapo/";

fn apo_config_dir() -> Option<PathBuf> {
    for key in [
        "HKLM\\SOFTWARE\\EqualizerAPO",
        "HKLM\\SOFTWARE\\EQAPO\\Child APO",
    ] {
        let r = run(
            "reg.exe",
            &["query", key, "/v", "ConfigPath", "/reg:64"],
            Duration::from_millis(4000),
        );
        if r.code != 0 {
            continue;
        }
        // "    ConfigPath    REG_SZ    C:\Program Files\EqualizerAPO\config"
        for line in r.stdout.lines() {
            let low = line.to_lowercase();
            let Some(pos) = low.find("configpath") else { continue };
            let rest = &line[pos + "configpath".len()..];
            let rest = rest.trim_start();
            let Some(sz) = ["REG_SZ", "REG_EXPAND_SZ"]
                .iter()
                .find_map(|t| rest.find(t).map(|i| i + t.len()))
            else {
                continue;
            };
            let dir = rest[sz..].trim();
            if !dir.is_empty() && Path::new(dir).is_dir() {
                return Some(PathBuf::from(dir));
            }
        }
    }
    let fallback = Path::new("C:\\Program Files\\EqualizerAPO\\config");
    fallback.is_dir().then(|| fallback.to_path_buf())
}

/// Equalizer APO rilegge la configurazione appena il file cambia. Con una scrittura diretta può
/// leggerlo a metà (vuoto, o con l'ultima riga tagliata, es. "Q 0." = filtro instabile = suono
/// distorto) e restare così finché non cambia di nuovo. Si scrive quindi un file a parte e lo si
/// mette al posto di quello vero in un colpo solo; se Windows non lo permette, scrittura diretta.
fn write_apo_file(file: &Path, text: &str) -> std::io::Result<()> {
    let tmp = file.with_extension("txt.tmp");
    let direct = |e: std::io::Error| -> std::io::Result<()> {
        let _ = std::fs::remove_file(&tmp);
        match std::fs::write(file, text) {
            Ok(()) => Ok(()),
            Err(_) => Err(e),
        }
    };
    if let Err(e) = std::fs::write(&tmp, text) {
        return direct(e);
    }
    for i in 0.. {
        match std::fs::rename(&tmp, file) {
            Ok(()) => return Ok(()),
            Err(e) => {
                if i >= 4 {
                    return direct(e);
                }
                std::thread::sleep(Duration::from_millis(15));
            }
        }
    }
    unreachable!()
}

pub fn render_apo(p: &Profile, bypass: bool) -> String {
    let mut lines = vec![format!(
        "# MinimalEQ - {}",
        if bypass {
            "bypass".to_string()
        } else {
            format!("profilo: {}", p.name)
        }
    )];
    if !bypass {
        lines.push(format!("Preamp: {} dB", to_fixed(effective_preamp(p), 1)));
        let mut i = 1;
        for b in &p.bands {
            if b.gain.abs() < 0.05 {
                continue;
            }
            lines.push(format!(
                "Filter {i}: ON PK Fc {} Hz Gain {} dB Q {}",
                b.freq.round() as i64,
                to_fixed(b.gain, 1),
                to_fixed(b.q, 2)
            ));
            i += 1;
        }
    }
    lines.join("\r\n") + "\r\n"
}

pub struct EqualizerApo {
    helper: PathBuf,
    /// `None` = non ancora cercata
    dir: Mutex<Option<Option<PathBuf>>>,
}

impl EqualizerApo {
    pub fn new(helper: PathBuf) -> Self {
        Self { helper, dir: Mutex::new(None) }
    }

    fn config_dir(&self, refresh: bool) -> Option<PathBuf> {
        let mut g = self.dir.lock().unwrap();
        if refresh || g.is_none() {
            *g = Some(apo_config_dir());
        }
        g.clone().flatten()
    }

    fn linked(dir: &Path) -> bool {
        let Ok(txt) = std::fs::read_to_string(dir.join("config.txt")) else { return false };
        let want = format!("Include: {}", dir.join(ACTIVE_FILE).display()).to_lowercase();
        txt.to_lowercase().contains(&want)
    }
}

impl AudioBackend for EqualizerApo {
    fn status(&self) -> BackendStatus {
        let Some(dir) = self.config_dir(true) else {
            return BackendStatus {
                kind: BackendKind::Missing,
                message: "\u{26a0}   Equalizer APO non installato: i profili vengono salvati ma non \
                          applicati all'audio."
                    .into(),
                action: Some(BackendAction {
                    id: BackendActionId::Download,
                    label: "Scarica Equalizer APO".into(),
                }),
            };
        };
        if !Self::linked(&dir) {
            return BackendStatus {
                kind: BackendKind::NeedsLink,
                message: "Equalizer APO trovato, ma non ancora collegato a MinimalEQ.".into(),
                action: Some(BackendAction {
                    id: BackendActionId::Link,
                    label: "Collega a Equalizer APO".into(),
                }),
            };
        }
        BackendStatus {
            kind: BackendKind::Ready,
            message: "\u{25cf}  Equalizer APO collegato: i profili vengono applicati in tempo reale."
                .into(),
            action: None,
        }
    }

    fn apply(&self, p: &Profile, bypass: bool) -> Result<(), String> {
        let Some(dir) = self.config_dir(false) else { return Ok(()) };
        match write_apo_file(&dir.join(ACTIVE_FILE), &render_apo(p, bypass)) {
            Ok(()) => Ok(()),
            // prima del collegamento la cartella di Equalizer APO di solito non è scrivibile: è previsto
            Err(e) => {
                if Self::linked(&dir) {
                    Err(e.to_string())
                } else {
                    Ok(())
                }
            }
        }
    }

    /// Il collegamento lo fa l'helper: prova direttamente e, se servono, chiede i permessi di
    /// amministratore (finestra UAC di Windows). Così MinimalEQ non gira mai come amministratore.
    fn link(&self) -> bool {
        let Some(dir) = self.config_dir(true) else { return false };
        run(
            &self.helper,
            &["link", &dir.to_string_lossy()],
            Duration::from_secs(5 * 60),
        );
        Self::linked(&dir)
    }

    fn download_url(&self) -> Option<&str> {
        Some(APO_DOWNLOAD)
    }

    /// Uscendo da MinimalEQ l'audio torna "normale": Equalizer APO resta installato ma non applica
    /// più nessun filtro finché MinimalEQ non riparte (all'avvio riscrive il profilo attivo).
    fn dispose(&self) {
        if let Some(dir) = self.config_dir(false) {
            let _ = write_apo_file(
                &dir.join(ACTIVE_FILE),
                "# MinimalEQ - chiuso: nessun filtro\r\n",
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meq_core::model::flat_profile;

    #[test]
    fn il_file_di_apo_salta_le_bande_a_zero() {
        let mut p = flat_profile("Gioco");
        p.bands[0].gain = 3.0;
        p.bands[5].gain = -1.25;
        let txt = render_apo(&p, false);
        let lines: Vec<&str> = txt.trim_end().split("\r\n").collect();
        assert_eq!(lines[0], "# MinimalEQ - profilo: Gioco");
        assert!(lines[1].starts_with("Preamp: -3.0 dB"), "{}", lines[1]);
        assert_eq!(lines[2], "Filter 1: ON PK Fc 31 Hz Gain 3.0 dB Q 1.41");
        assert_eq!(lines[3], "Filter 2: ON PK Fc 1000 Hz Gain -1.3 dB Q 1.41");
        assert_eq!(lines.len(), 4);
    }

    #[test]
    fn in_bypass_non_c_e_nessun_filtro() {
        let mut p = flat_profile("x");
        p.bands[0].gain = 9.0;
        assert_eq!(render_apo(&p, true), "# MinimalEQ - bypass\r\n");
    }
}
