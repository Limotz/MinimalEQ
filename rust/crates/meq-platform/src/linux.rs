//! Linux: audio tramite PipeWire. MinimalEQ avvia un suo "filter-chain" (un processo pipewire con
//! la propria configurazione) che crea l'uscita virtuale "MinimalEQ": una catena di filtri
//! bq_peaking identici a quelli di Equalizer APO. I valori si cambiano al volo con pw-cli, senza
//! interruzioni. Le app che suonano si leggono con pactl (pipewire-pulse), la finestra in primo
//! piano con xdotool (X11).
//!
//! **Non ancora provato su una macchina Linux vera.**

use crate::run::{command, has_command, run};
use meq_core::api::{BackendKind, BackendStatus};
use meq_core::dsp::{effective_preamp, to_fixed};
use meq_core::model::{FilterKind, Profile};
use meq_core::platform::{
    AppMonitor, AppSnapshot, AudioBackend, Autostart, Platform, SnapshotCb,
};
use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::process::{Child, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// nome del nodo d'ingresso (l'uscita audio che vedi nel sistema)
const SINK: &str = "minimaleq_eq";
/// nodo d'uscita verso le cuffie/casse vere
const OUT: &str = "minimaleq_eq_out";

fn pw_node_id(name: &str) -> Option<u64> {
    let r = run("pw-dump", &[], Duration::from_secs(6));
    if r.code != 0 {
        return None;
    }
    let all: Vec<serde_json::Value> = serde_json::from_str(&r.stdout).ok()?;
    all.iter()
        .filter(|o| o.get("type").and_then(|t| t.as_str()) == Some("PipeWire:Interface:Node"))
        .find(|o| {
            o.pointer("/info/props/node.name").and_then(|v| v.as_str()) == Some(name)
        })
        .and_then(|o| o.get("id").and_then(|v| v.as_u64()))
}

fn default_sink_name() -> Option<String> {
    let r = run("pactl", &["get-default-sink"], Duration::from_secs(3));
    let name = r.stdout.trim().to_string();
    (r.code == 0 && !name.is_empty()).then_some(name)
}

/// il filtro di PipeWire per ogni tipo di banda (gli stessi RBJ di `meq_core::dsp::coeffs`)
fn label(kind: FilterKind) -> &'static str {
    match kind {
        FilterKind::Peak => "bq_peaking",
        FilterKind::LowShelf => "bq_lowshelf",
        FilterKind::HighShelf => "bq_highshelf",
        FilterKind::HighPass => "bq_highpass",
        FilterKind::LowPass => "bq_lowpass",
        FilterKind::Notch => "bq_notch",
    }
}

fn chain_config(kinds: &[FilterKind], target: Option<&str>) -> String {
    // preamp = filtro shelf a 0 Hz (sposta tutta la curva), poi un filtro per banda, del suo tipo
    let mut nodes = vec![
        "{ type = builtin name = pre label = bq_highshelf control = { \"Freq\" = 0 \"Q\" = 1.0 \"Gain\" = 0.0 } }"
            .to_string(),
    ];
    let mut links: Vec<String> = Vec::new();
    let mut prev = "pre".to_string();
    for (k, kind) in kinds.iter().enumerate() {
        let i = k + 1;
        let l = label(*kind);
        nodes.push(format!(
            "{{ type = builtin name = b{i} label = {l} control = {{ \"Freq\" = 1000 \"Q\" = 1.41 \"Gain\" = 0.0 }} }}"
        ));
        links.push(format!("{{ output = \"{prev}:Out\" input = \"b{i}:In\" }}"));
        prev = format!("b{i}");
    }
    let target_line = match target {
        Some(t) => {
            let clean: String = t.chars().filter(|c| *c != '"' && *c != '\\').collect();
            format!("target.object = \"{clean}\"")
        }
        None => String::new(),
    };
    format!(
        r#"context.properties = {{ log.level = 0 }}
context.spa-libs = {{ audio.convert.* = audioconvert/libspa-audioconvert support.* = support/libspa-support }}
context.modules = [
  {{ name = libpipewire-module-rt flags = [ ifexists nofail ] }}
  {{ name = libpipewire-module-protocol-native }}
  {{ name = libpipewire-module-client-node }}
  {{ name = libpipewire-module-adapter }}
  {{ name = libpipewire-module-filter-chain
    args = {{
      node.description = "MinimalEQ"
      media.name = "MinimalEQ"
      filter.graph = {{
        nodes = [ {nodes} ]
        links = [ {links} ]
      }}
      audio.channels = 2
      audio.position = [ FL FR ]
      capture.props = {{ node.name = "{SINK}" media.class = Audio/Sink }}
      playback.props = {{ node.name = "{OUT}" node.passive = true {target_line} }}
    }}
  }}
]
"#,
        nodes = nodes.join("\n          "),
        links = links.join(" "),
    )
}

#[derive(Default)]
struct ChainState {
    proc: Option<Child>,
    /// il tipo di ogni filtro della catena: se cambia, la catena si rifà
    kinds: Vec<FilterKind>,
    node_id: Option<u64>,
    available: Option<bool>,
    last_error: String,
}

pub struct PipeWireBackend {
    user_data: PathBuf,
    state: Mutex<ChainState>,
}

impl PipeWireBackend {
    pub fn new(user_data: PathBuf) -> Self {
        Self { user_data, state: Mutex::new(ChainState::default()) }
    }

    fn available(&self) -> bool {
        let known = self.state.lock().unwrap().available;
        if let Some(v) = known {
            return v;
        }
        let v = has_command("pw-cli", &["--version"]) && has_command("pipewire", &["--version"]);
        self.state.lock().unwrap().available = Some(v);
        v
    }

    fn ensure_chain(&self, kinds: &[FilterKind]) {
        {
            let st = self.state.lock().unwrap();
            if st.proc.is_some() && st.kinds == kinds && st.node_id.is_some() {
                return;
            }
        }
        self.stop_chain();
        let real_sink = default_sink_name();
        let target = real_sink.as_deref().filter(|s| *s != SINK);
        let dir = self.user_data.join("pipewire");
        if std::fs::create_dir_all(&dir).is_err() {
            self.state.lock().unwrap().last_error = "cartella non scrivibile".into();
            return;
        }
        let conf = dir.join("minimaleq-filter-chain.conf");
        if std::fs::write(&conf, chain_config(kinds, target)).is_err() {
            self.state.lock().unwrap().last_error = "configurazione non scrivibile".into();
            return;
        }
        let child = command("pipewire")
            .arg("-c")
            .arg(&conf)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        match child {
            Ok(c) => {
                let mut st = self.state.lock().unwrap();
                st.proc = Some(c);
                st.kinds = kinds.to_vec();
            }
            Err(e) => {
                self.state.lock().unwrap().last_error = e.to_string();
                return;
            }
        }
        // attende che il nodo compaia (max ~3 s), poi lo rende l'uscita predefinita
        let mut node_id = None;
        for _ in 0..15 {
            std::thread::sleep(Duration::from_millis(200));
            node_id = pw_node_id(SINK);
            if node_id.is_some() {
                break;
            }
        }
        let Some(id) = node_id else {
            self.state.lock().unwrap().last_error = "il filtro non si è avviato".into();
            return;
        };
        {
            let mut st = self.state.lock().unwrap();
            st.node_id = Some(id);
            st.last_error.clear();
        }
        run("wpctl", &["set-default", &id.to_string()], Duration::from_secs(3));
    }

    fn stop_chain(&self) {
        let proc = {
            let mut st = self.state.lock().unwrap();
            st.node_id = None;
            st.proc.take()
        };
        if let Some(mut c) = proc {
            let _ = c.kill();
            let start = Instant::now();
            while start.elapsed() < Duration::from_millis(1500) {
                if matches!(c.try_wait(), Ok(Some(_)) | Err(_)) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        }
    }
}

impl AudioBackend for PipeWireBackend {
    fn status(&self) -> BackendStatus {
        if !self.available() {
            return BackendStatus {
                kind: BackendKind::Missing,
                // solo parole: il pallino accanto lo disegna l'interfaccia da `kind`
                message: "PipeWire non trovato: i profili vengono salvati ma non applicati \
                          all'audio."
                    .into(),
                action: None,
            };
        }
        let err = self.state.lock().unwrap().last_error.clone();
        if !err.is_empty() {
            return BackendStatus {
                kind: BackendKind::Error,
                message: format!("Errore PipeWire: {err}"),
                action: None,
            };
        }
        BackendStatus {
            kind: BackendKind::Ready,
            message: "PipeWire attivo: scegli \"MinimalEQ\" come uscita audio (lo fa da solo \
                      all'avvio)."
                .into(),
            action: None,
        }
    }

    fn apply(&self, p: &Profile, bypass: bool) -> Result<(), String> {
        if !self.available() {
            return Ok(());
        }
        let kinds: Vec<FilterKind> = p.bands.iter().map(|b| b.kind).collect();
        self.ensure_chain(&kinds);
        let Some(id) = self.state.lock().unwrap().node_id else { return Ok(()) };
        let mut params: Vec<String> = vec![format!(
            "\"pre:Gain\" {}",
            if bypass { "0".to_string() } else { to_fixed(effective_preamp(p), 1) }
        )];
        for (i, b) in p.bands.iter().enumerate() {
            let n = i + 1;
            // EQ spento: le campane e le mensole vanno a 0 dB; i filtri senza guadagno si portano
            // dove non toccano niente di udibile (passa-alto a 5 Hz, passa-basso e notch fuori banda)
            let freq = match (bypass, b.kind) {
                (true, FilterKind::HighPass) => 5.0,
                (true, FilterKind::LowPass) => 23000.0,
                (true, FilterKind::Notch) => 1.0,
                _ => b.freq,
            };
            params.push(format!("\"b{n}:Freq\" {}", freq.round() as i64));
            params.push(format!("\"b{n}:Q\" {}", to_fixed(b.q, 2)));
            params.push(format!(
                "\"b{n}:Gain\" {}",
                if bypass { "0".to_string() } else { to_fixed(b.gain, 1) }
            ));
        }
        let props = format!("{{ params = [ {} ] }}", params.join(" "));
        let r = run(
            "pw-cli",
            &["set-param", &id.to_string(), "Props", &props],
            Duration::from_secs(3),
        );
        let mut st = self.state.lock().unwrap();
        st.last_error = if r.code == 0 {
            String::new()
        } else if r.stderr.trim().is_empty() {
            "pw-cli non ha risposto".into()
        } else {
            r.stderr.trim().to_string()
        };
        Ok(())
    }

    fn link(&self) -> bool {
        true
    }

    /// chiudendo il filtro WirePlumber torna da solo all'uscita audio precedente
    fn dispose(&self) {
        self.stop_chain();
    }
}

// ---------- monitor delle app ----------

const HOLD: Duration = Duration::from_secs(8);

fn running_binaries() -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let Ok(dir) = std::fs::read_dir("/proc") else { return out };
    for e in dir.flatten() {
        let name = e.file_name();
        let Some(pid) = name.to_str() else { continue };
        if !pid.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        // processo di un altro utente: niente da leggere, si passa oltre
        if let Ok(exe) = std::fs::read_link(format!("/proc/{pid}/exe")) {
            if let Some(b) = exe.file_name().and_then(|x| x.to_str()) {
                out.insert(b.to_lowercase());
            }
        }
        if let Ok(comm) = std::fs::read_to_string(format!("/proc/{pid}/comm")) {
            out.insert(comm.trim().to_lowercase());
        }
    }
    out
}

fn binary_of_pid(pid: u32) -> Option<String> {
    std::fs::read_link(format!("/proc/{pid}/exe"))
        .ok()?
        .file_name()?
        .to_str()
        .map(|x| x.to_lowercase())
}

pub struct LinuxMonitor {
    apps: Mutex<BTreeSet<String>>,
    /// ultima volta che un'app ha suonato
    heard: Mutex<HashMap<String, Instant>>,
    xdotool: Mutex<Option<bool>>,
    stop: AtomicBool,
    /// il tratto `AppMonitor` dà solo `&self`: così il thread di lettura risale all'`Arc`
    me: Mutex<std::sync::Weak<LinuxMonitor>>,
}

impl LinuxMonitor {
    pub fn new() -> Arc<Self> {
        let me = Arc::new(Self {
            apps: Mutex::new(BTreeSet::new()),
            heard: Mutex::new(HashMap::new()),
            xdotool: Mutex::new(None),
            stop: AtomicBool::new(false),
            me: Mutex::new(std::sync::Weak::new()),
        });
        *me.me.lock().unwrap() = Arc::downgrade(&me);
        me
    }

    fn foreground(&self) -> Option<String> {
        // Wayland non permette di sapere la finestra attiva: la regola "app in primo piano" si salta
        if std::env::var("XDG_SESSION_TYPE").as_deref() == Ok("wayland")
            && std::env::var("DISPLAY").is_err()
        {
            return None;
        }
        {
            let mut g = self.xdotool.lock().unwrap();
            if g.is_none() {
                *g = Some(has_command("xdotool", &["version"]));
            }
            if g != &Some(true) {
                return None;
            }
        }
        let r = run(
            "xdotool",
            &["getactivewindow", "getwindowpid"],
            Duration::from_millis(1500),
        );
        let pid: u32 = r.stdout.trim().parse().ok()?;
        if r.code != 0 {
            return None;
        }
        if pid == std::process::id() {
            return Some(String::new());
        }
        binary_of_pid(pid)
    }

    fn playing(&self) -> BTreeSet<String> {
        let r = run(
            "pactl",
            &["-f", "json", "list", "sink-inputs"],
            Duration::from_secs(2),
        );
        if r.code == 0 {
            if let Ok(list) = serde_json::from_str::<Vec<serde_json::Value>>(&r.stdout) {
                let mut heard = self.heard.lock().unwrap();
                for s in list {
                    if s.get("corked") == Some(&serde_json::Value::Bool(true)) {
                        continue;
                    }
                    let props = s.get("properties");
                    let pid = props
                        .and_then(|p| p.get("application.process.id"))
                        .and_then(|v| v.as_str())
                        .and_then(|v| v.parse::<u32>().ok());
                    if pid == Some(std::process::id()) {
                        continue;
                    }
                    let bin = props
                        .and_then(|p| p.get("application.process.binary"))
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_lowercase();
                    if !bin.is_empty() {
                        heard.insert(bin, Instant::now());
                    }
                }
            }
        }
        let heard = self.heard.lock().unwrap();
        heard
            .iter()
            .filter(|(_, t)| t.elapsed() < HOLD)
            .map(|(k, _)| k.clone())
            .collect()
    }

    fn snapshot(&self) -> AppSnapshot {
        let foreground = self.foreground();
        let playing = self.playing();
        let watched = self.apps.lock().unwrap().clone();
        let all = if watched.is_empty() { BTreeSet::new() } else { running_binaries() };
        let running = watched.into_iter().filter(|a| all.contains(a)).collect();
        AppSnapshot { foreground, playing, running }
    }
}

impl AppMonitor for LinuxMonitor {
    fn start(&self, on_snapshot: SnapshotCb) {
        // una fotografia al secondo
        let Some(me) = self.me.lock().unwrap().upgrade() else { return };
        std::thread::Builder::new()
            .name("meq-linux-monitor".into())
            .spawn(move || {
                while !me.stop.load(Ordering::SeqCst) {
                    on_snapshot(me.snapshot());
                    std::thread::sleep(Duration::from_secs(1));
                }
            })
            .ok();
    }

    fn watch(&self, apps: &[String]) {
        *self.apps.lock().unwrap() = apps.iter().cloned().collect();
    }

    fn dispose(&self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

// ---------- avvio automatico (file .desktop in ~/.config/autostart) ----------

struct LinuxAutostart {
    exe: PathBuf,
}

fn autostart_file() -> PathBuf {
    let base = std::env::var("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| {
            PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| ".".into())).join(".config")
        });
    base.join("autostart").join("minimaleq.desktop")
}

impl Autostart for LinuxAutostart {
    fn get(&self) -> bool {
        autostart_file().exists()
    }

    fn set(&self, on: bool) -> Result<(), String> {
        let f = autostart_file();
        if !on {
            let _ = std::fs::remove_file(&f);
            return Ok(());
        }
        // in un AppImage il percorso dell'eseguibile punta a una cartella temporanea
        let exe = std::env::var("APPIMAGE")
            .map(PathBuf::from)
            .unwrap_or_else(|_| self.exe.clone());
        let exe = exe.to_string_lossy().replace('"', "");
        if let Some(dir) = f.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        std::fs::write(
            &f,
            format!(
                "[Desktop Entry]\nType=Application\nName=MinimalEQ\nExec=\"{exe}\" --hidden\n\
                 X-GNOME-Autostart-enabled=true\n"
            ),
        )
        .map_err(|e| e.to_string())
    }
}

pub struct LinuxPaths {
    pub user_data: PathBuf,
    pub exe: PathBuf,
}

pub fn create_linux_platform(paths: LinuxPaths) -> Platform {
    Platform {
        backend: Arc::new(PipeWireBackend::new(paths.user_data)),
        monitor: LinuxMonitor::new(),
        autostart: Arc::new(LinuxAutostart { exe: paths.exe }),
        per_app: None,
        setup: None,
        spectrum: None,
        analysis: None,
        catalog: None,
        app_filters: vec![],
        app_hint: "programma".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn la_catena_ha_un_filtro_per_banda() {
        let c = chain_config(&[FilterKind::Peak; 3], Some("alsa_output.pci"));
        assert_eq!(c.matches("bq_peaking").count(), 3);
        assert!(c.contains("name = b3"));
        assert!(c.contains("{ output = \"b2:Out\" input = \"b3:In\" }"));
        assert!(c.contains("target.object = \"alsa_output.pci\""));
        assert!(c.contains("node.name = \"minimaleq_eq\""));
    }

    #[test]
    fn senza_uscita_vera_non_c_e_il_target() {
        let c = chain_config(&[FilterKind::Peak], None);
        assert!(!c.contains("target.object"));
    }

    #[test]
    fn ogni_banda_ha_il_filtro_del_suo_tipo() {
        let c = chain_config(&[FilterKind::HighPass, FilterKind::Peak, FilterKind::HighShelf], None);
        assert!(c.contains("name = b1 label = bq_highpass"));
        assert!(c.contains("name = b2 label = bq_peaking"));
        assert!(c.contains("name = b3 label = bq_highshelf"));
    }
}
