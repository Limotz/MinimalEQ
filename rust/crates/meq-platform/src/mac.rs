//! macOS: l'interfaccia e i profili funzionano; l'audio non è ancora collegato.
//! Su Mac non esiste un equalizzatore di sistema come Equalizer APO o PipeWire: servirà un driver
//! audio virtuale (es. BlackHole) o un'estensione Audio Server Plug-in. Il resto è già pronto.
//! Porta di `src/main/platform/mac.ts`.

use meq_core::api::{BackendKind, BackendStatus};
use meq_core::model::Profile;
use meq_core::platform::{AppMonitor, AudioBackend, Autostart, Platform, SnapshotCb};
use std::path::PathBuf;
use std::sync::Arc;

struct MacBackend;

impl AudioBackend for MacBackend {
    fn status(&self) -> BackendStatus {
        BackendStatus {
            kind: BackendKind::Unsupported,
            message: "Su questo sistema l'equalizzazione non è ancora disponibile: i profili \
                      vengono salvati."
                .into(),
            action: None,
        }
    }

    fn apply(&self, _p: &Profile, _bypass: bool) -> Result<(), String> {
        Ok(()) // in arrivo
    }

    fn link(&self) -> bool {
        false
    }

    fn dispose(&self) {}
}

struct NoMonitor;

impl AppMonitor for NoMonitor {
    /// il cambio automatico non ha ancora dati su questo sistema
    fn start(&self, _on_snapshot: SnapshotCb) {}
    fn watch(&self, _apps: &[String]) {}
    fn dispose(&self) {}
}

/// Avvio automatico: un LaunchAgent in `~/Library/LaunchAgents`.
struct MacAutostart {
    exe: PathBuf,
}

fn agent_file() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| ".".into()))
        .join("Library/LaunchAgents/com.minimaleq.app.plist")
}

impl Autostart for MacAutostart {
    fn get(&self) -> bool {
        agent_file().exists()
    }

    fn set(&self, on: bool) -> Result<(), String> {
        let f = agent_file();
        if !on {
            let _ = std::fs::remove_file(&f);
            return Ok(());
        }
        if let Some(dir) = f.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let exe = self.exe.to_string_lossy().replace('<', "");
        std::fs::write(
            &f,
            format!(
                r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key><string>com.minimaleq.app</string>
  <key>ProgramArguments</key>
  <array><string>{exe}</string><string>--hidden</string></array>
  <key>RunAtLoad</key><true/>
</dict>
</plist>
"#
            ),
        )
        .map_err(|e| e.to_string())
    }
}

pub fn create_mac_platform(exe: PathBuf) -> Platform {
    Platform {
        backend: Arc::new(MacBackend),
        monitor: Arc::new(NoMonitor),
        autostart: Arc::new(MacAutostart { exe }),
        per_app: None,
        setup: None,
        spectrum: None,
        analysis: None,
        catalog: None,
        app_filters: vec![("App".to_string(), vec!["app".to_string()])],
        app_hint: "app".to_string(),
    }
}
