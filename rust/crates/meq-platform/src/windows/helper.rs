//! Il programma di supporto nativo `MinimalEQHelper.exe`: sessioni audio di Windows, finestra in
//! primo piano, processi aperti, motore "EQ per app" (anche in esclusiva), spettro dal vivo,
//! analisi intelligente, catalogo delle app e lettura della configurazione audio.
//!
//! Parla con l'app su stdin/stdout con righe di testo: nessuna porta di rete, nessuna libreria
//! nativa caricata dentro l'app. È lo STESSO helper della versione Electron, con lo stesso
//! protocollo: il motore in esclusiva (WASAPI) non è stato riscritto, è già nativo.
//! Porta di `HelperMonitor` in `src/main/platform/windows.ts`.

use base64::Engine as _;
use meq_core::api::{
    AnalysisGoal, AnalysisMsg, AnalysisProposal, AppCatalog, AppCatalogEntry, AudioDevice,
    EngineMode, SkipReason,
};
use meq_core::model::clean_app;
use meq_core::platform::{
    AnalysisCb, AnalysisSource, ApoInfo, AppCatalogSource, AppMonitor, AppSnapshot, EngineApp,
    EngineConfig, EngineSkipped, EngineStatus, EngineStatusCb, FailCb, PerAppEngine, SnapshotCb,
    SpectrumCb, SpectrumSource, SysCb, SysInfo, SysOutput,
};
use serde_json::Value;
use std::collections::BTreeSet;
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Condvar, Mutex, Weak};
use std::time::{Duration, Instant};

const MAX_RESTARTS: u32 = 5;
const CATALOG_TIMEOUT: Duration = Duration::from_secs(45);

#[derive(Default)]
struct Callbacks {
    snapshot: Option<SnapshotCb>,
    engine: Option<EngineStatusCb>,
    sys: Option<SysCb>,
    fail: Option<FailCb>,
    spectrum: Option<SpectrumCb>,
    analysis: Option<AnalysisCb>,
}

#[derive(Default)]
struct Proc {
    child: Option<Child>,
    stdin: Option<ChildStdin>,
}

#[derive(Default)]
struct Wanted {
    apps: Vec<String>,
    engine_cfg: Option<String>,
    spectrum_on: bool,
    spec_channel: String,
}

pub struct Helper {
    exe: PathBuf,
    me: Mutex<Weak<Helper>>,
    proc: Mutex<Proc>,
    cbs: Mutex<Callbacks>,
    want: Mutex<Wanted>,
    /// una richiesta di catalogo alla volta: chi arriva dopo aspetta la stessa risposta
    catalog: (Mutex<CatalogState>, Condvar),
    disposed: AtomicBool,
    started: AtomicBool,
    restarts: AtomicU32,
    analyzing: AtomicBool,
    failed: AtomicBool,
}

#[derive(Default)]
struct CatalogState {
    waiting: usize,
    answer: Option<AppCatalog>,
    round: u64,
}

impl Helper {
    pub fn new(exe: PathBuf) -> Arc<Self> {
        let me = Arc::new(Self {
            exe,
            me: Mutex::new(Weak::new()),
            proc: Mutex::new(Proc::default()),
            cbs: Mutex::new(Callbacks::default()),
            want: Mutex::new(Wanted::default()),
            catalog: (Mutex::new(CatalogState::default()), Condvar::new()),
            disposed: AtomicBool::new(false),
            started: AtomicBool::new(false),
            restarts: AtomicU32::new(0),
            analyzing: AtomicBool::new(false),
            failed: AtomicBool::new(false),
        });
        *me.me.lock().unwrap() = Arc::downgrade(&me);
        me
    }

    fn arc(&self) -> Option<Arc<Helper>> {
        self.me.lock().unwrap().upgrade()
    }

    fn spawn(self: &Arc<Self>) {
        if self.disposed.load(Ordering::SeqCst) {
            return;
        }
        let mut cmd = crate::run::command(&self.exe);
        cmd.arg("serve")
            .arg(std::process::id().to_string())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => {
                // Senza helper si fermano cambio automatico, EQ per app, spettro, analisi e
                // configurazione guidata: non è un dettaglio da ignorare, va detto all'utente.
                let msg = if e.kind() == std::io::ErrorKind::NotFound {
                    "Il programma di supporto (MinimalEQHelper.exe) non è presente in questa \
                     installazione: reinstalla MinimalEQ."
                } else {
                    "Il programma di supporto non parte: controlla che l'antivirus non lo stia bloccando."
                };
                self.fail(msg);
                return;
            }
        };
        let stdout = child.stdout.take();
        {
            let mut p = self.proc.lock().unwrap();
            p.stdin = child.stdin.take();
            p.child = Some(child);
        }

        // quello che l'helper deve sapere di nuovo (anche dopo un suo riavvio)
        self.send_watch();
        let (cfg, spec_on, chan) = {
            let w = self.want.lock().unwrap();
            (w.engine_cfg.clone(), w.spectrum_on, w.spec_channel.clone())
        };
        if let Some(c) = cfg {
            self.write(&format!("engine\t{c}"));
        }
        if spec_on {
            self.write("spectrum\ton");
        }
        if !chan.is_empty() {
            self.write(&format!("specchannel\t{chan}"));
        }

        let me = Arc::clone(self);
        std::thread::Builder::new()
            .name("meq-helper".into())
            .spawn(move || {
                if let Some(out) = stdout {
                    for line in BufReader::new(out).lines() {
                        match line {
                            Ok(l) => me.on_line(&l),
                            Err(_) => break,
                        }
                    }
                }
                me.on_exit();
            })
            .ok();
    }

    fn on_exit(self: &Arc<Self>) {
        {
            let mut p = self.proc.lock().unwrap();
            p.stdin = None;
            if let Some(mut c) = p.child.take() {
                let _ = c.wait();
            }
        }
        // l'analisi in corso si perde con l'helper: lo si dice all'interfaccia
        if self.analyzing.swap(false, Ordering::SeqCst) {
            self.emit_analysis(AnalysisMsg::Error {
                msg: "il programma di supporto si è riavviato".into(),
            });
        }
        // chi aspetta il catalogo non deve restare appeso
        self.settle_catalog(AppCatalog {
            supported: true,
            apps: vec![],
            error: Some("Lettura delle app interrotta: riprova.".into()),
        });
        if self.disposed.load(Ordering::SeqCst) {
            return;
        }
        // se l'helper si chiude da solo lo si riavvia, con calma (max 5 volte)
        if self.restarts.fetch_add(1, Ordering::SeqCst) < MAX_RESTARTS {
            let me = Arc::clone(self);
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(2000));
                me.spawn();
            });
        } else {
            self.fail("Il programma di supporto si chiude subito dopo l'avvio: reinstalla MinimalEQ.");
        }
    }

    fn write(&self, line: &str) {
        let mut p = self.proc.lock().unwrap();
        if let Some(stdin) = p.stdin.as_mut() {
            // helper chiuso: riparte da solo, la riga si perde (come nella versione Electron)
            if stdin.write_all(line.as_bytes()).is_ok() {
                let _ = stdin.write_all(b"\n");
                let _ = stdin.flush();
            }
        }
    }

    fn running(&self) -> bool {
        self.proc.lock().unwrap().stdin.is_some()
    }

    /// si segnala una volta sola: i tentativi di riavvio non devono riempire l'interfaccia di errori
    fn fail(&self, reason: &str) {
        if self.failed.swap(true, Ordering::SeqCst) {
            return;
        }
        if let Some(cb) = self.cbs.lock().unwrap().fail.as_ref() {
            cb(reason.to_string());
        }
    }

    pub fn on_fail_cb(&self, cb: FailCb) {
        self.cbs.lock().unwrap().fail = Some(cb);
    }

    pub fn on_sys_cb(&self, cb: SysCb) {
        self.cbs.lock().unwrap().sys = Some(cb);
    }

    fn emit_analysis(&self, m: AnalysisMsg) {
        if let Some(cb) = self.cbs.lock().unwrap().analysis.as_ref() {
            cb(m);
        }
    }

    fn send_watch(&self) {
        // nomi già ripuliti (niente a capo né tabulazioni) da clean_app
        let apps = self.want.lock().unwrap().apps.join("\t");
        self.write(&format!("watch\t{apps}"));
    }

    // ---------- lettura delle righe ----------

    fn on_line(&self, line: &str) {
        // righe dello spettro: "S\t<base64>" (tante al secondo: niente JSON)
        if let Some(rest) = line.strip_prefix("S\t") {
            if !self.want.lock().unwrap().spectrum_on {
                return;
            }
            if let Ok(b) = base64::engine::general_purpose::STANDARD.decode(rest) {
                if b.len() == 96 {
                    if let Some(cb) = self.cbs.lock().unwrap().spectrum.as_ref() {
                        cb(b);
                    }
                }
            }
            return;
        }
        // catalogo delle app: "C\t<json>" (una riga grande, arriva una volta per richiesta)
        if let Some(rest) = line.strip_prefix("C\t") {
            self.settle_catalog(parse_catalog(rest));
            return;
        }
        if let Some(rest) = line.strip_prefix("A\t") {
            if !self.analyzing.load(Ordering::SeqCst) {
                return;
            }
            let Some(m) = parse_analysis(rest) else { return };
            if !matches!(m, AnalysisMsg::Listen { .. }) {
                self.analyzing.store(false, Ordering::SeqCst);
            }
            self.emit_analysis(m);
            return;
        }
        let Ok(msg) = serde_json::from_str::<Value>(line) else { return };
        let Some(m) = msg.as_object() else { return };
        if let Some(eng) = m.get("engine").and_then(parse_engine) {
            if let Some(cb) = self.cbs.lock().unwrap().engine.as_ref() {
                cb(eng);
            }
        }
        if let Some(sys) = m.get("sys").and_then(parse_sys) {
            if let Some(cb) = self.cbs.lock().unwrap().sys.as_ref() {
                cb(sys);
            }
        }
        self.restarts.store(0, Ordering::SeqCst);
        let snap = AppSnapshot {
            foreground: m.get("fg").and_then(|v| v.as_str()).map(|s| s.to_lowercase()),
            playing: lower_set(m.get("playing")),
            running: lower_set(m.get("running")),
        };
        if let Some(cb) = self.cbs.lock().unwrap().snapshot.as_ref() {
            cb(snap);
        }
    }

    // ---------- catalogo delle app installate ----------

    fn settle_catalog(&self, c: AppCatalog) {
        let (lock, cv) = &self.catalog;
        let mut g = lock.lock().unwrap();
        if g.waiting == 0 {
            return;
        }
        g.answer = Some(c);
        g.round += 1;
        cv.notify_all();
    }

    // ---------- spettro ----------

    pub fn spectrum_on(&self) -> bool {
        self.want.lock().unwrap().spectrum_on
    }
}

// ---------- i tratti della piattaforma ----------

impl AppMonitor for Helper {
    fn start(&self, on_snapshot: SnapshotCb) {
        self.cbs.lock().unwrap().snapshot = Some(on_snapshot);
        if !self.started.swap(true, Ordering::SeqCst) {
            if let Some(me) = self.arc() {
                me.spawn();
            }
        }
    }

    fn watch(&self, apps: &[String]) {
        self.want.lock().unwrap().apps = apps.to_vec();
        self.send_watch();
    }

    /// Uscendo, l'helper deve avere il tempo di riportare le app spostate su CABLE all'uscita
    /// normale: si chiede "quit" e si aspetta che finisca (al massimo 2 secondi, poi si continua).
    fn dispose(&self) {
        self.disposed.store(true, Ordering::SeqCst);
        if !self.running() {
            return;
        }
        self.write("quit");
        {
            // chiudendo stdin l'helper vede la pipe chiusa anche se "quit" si è perso
            let mut p = self.proc.lock().unwrap();
            p.stdin = None;
        }
        let start = Instant::now();
        loop {
            let done = {
                let mut p = self.proc.lock().unwrap();
                match p.child.as_mut() {
                    Some(c) => matches!(c.try_wait(), Ok(Some(_)) | Err(_)),
                    None => true,
                }
            };
            // se ci mette di più non lo si chiude a forza: finisce il lavoro da solo
            if done || start.elapsed() > Duration::from_millis(2000) {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

impl PerAppEngine for Helper {
    fn configure(&self, cfg: &EngineConfig) {
        // JSON su una riga: nomi e app sono già ripuliti (niente a capo né tabulazioni)
        let json = serde_json::to_string(cfg).unwrap_or_else(|_| "{}".into());
        self.want.lock().unwrap().engine_cfg = Some(json.clone());
        self.write(&format!("engine\t{json}"));
    }

    fn on_status(&self, cb: EngineStatusCb) {
        self.cbs.lock().unwrap().engine = Some(cb);
    }
}

impl SpectrumSource for Helper {
    fn set_active(&self, on: bool) {
        {
            let mut w = self.want.lock().unwrap();
            if w.spectrum_on == on {
                return;
            }
            w.spectrum_on = on;
        }
        self.write(if on { "spectrum\ton" } else { "spectrum\toff" });
    }

    fn set_channel(&self, name: Option<&str>) {
        let v: String = name
            .unwrap_or("")
            .chars()
            .map(|c| if c == '\t' || c == '\r' || c == '\n' { ' ' } else { c })
            .collect();
        {
            let mut w = self.want.lock().unwrap();
            if w.spec_channel == v {
                return;
            }
            w.spec_channel = v.clone();
        }
        self.write(&format!("specchannel\t{v}"));
    }

    fn on_data(&self, cb: SpectrumCb) {
        self.cbs.lock().unwrap().spectrum = Some(cb);
    }
}

impl AnalysisSource for Helper {
    fn start(&self, exe: &str) {
        // nome già ripulito da clean_app (niente a capo né tabulazioni)
        self.analyzing.store(true, Ordering::SeqCst);
        self.write(&format!("analyze\tstart\t{exe}"));
    }

    fn finish(&self) {
        self.write("analyze\tfinish");
    }

    fn stop(&self) {
        self.analyzing.store(false, Ordering::SeqCst);
        self.write("analyze\tstop");
    }

    fn on_data(&self, cb: AnalysisCb) {
        self.cbs.lock().unwrap().analysis = Some(cb);
    }
}

impl AppCatalogSource for Helper {
    fn list(&self) -> AppCatalog {
        if !self.running() {
            return AppCatalog {
                supported: true,
                apps: vec![],
                error: Some("Il programma di supporto non è in esecuzione.".into()),
            };
        }
        let (lock, cv) = &self.catalog;
        let (round, first) = {
            let mut g = lock.lock().unwrap();
            g.waiting += 1;
            (g.round, g.waiting == 1)
        };
        if first {
            self.write("apps");
        }
        let mut g = lock.lock().unwrap();
        let start = Instant::now();
        while g.round == round && start.elapsed() < CATALOG_TIMEOUT {
            let (next, _) = cv.wait_timeout(g, Duration::from_millis(200)).unwrap();
            g = next;
        }
        g.waiting = g.waiting.saturating_sub(1);
        let answer = if g.round == round {
            // l'helper non risponde (chiuso nel frattempo): non si resta in attesa per sempre
            AppCatalog {
                supported: true,
                apps: vec![],
                error: Some("Lettura delle app non riuscita: riprova.".into()),
            }
        } else {
            g.answer.clone().unwrap_or(AppCatalog {
                supported: true,
                apps: vec![],
                error: Some("Risposta non valida.".into()),
            })
        };
        if g.waiting == 0 {
            g.answer = None;
        }
        answer
    }
}

// ---------- lettura dei messaggi dell'helper ----------

fn lower_set(v: Option<&Value>) -> BTreeSet<String> {
    match v {
        Some(Value::Array(a)) => a
            .iter()
            .filter_map(|x| x.as_str())
            .map(|x| x.to_lowercase())
            .collect(),
        _ => BTreeSet::new(),
    }
}

fn cut(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

fn parse_engine(v: &Value) -> Option<EngineStatus> {
    let e = v.as_object()?;
    let arr = |k: &str| -> Vec<&Value> {
        match e.get(k) {
            Some(Value::Array(a)) => a.iter().collect(),
            _ => Vec::new(),
        }
    };
    Some(EngineStatus {
        devices: arr("devices")
            .into_iter()
            .filter_map(|d| {
                let o = d.as_object()?;
                let id = o.get("id")?.as_str()?.to_string();
                Some(AudioDevice {
                    name: o.get("name").and_then(|x| x.as_str()).unwrap_or(&id).to_string(),
                    default: o.get("default") == Some(&Value::Bool(true)),
                    id,
                })
            })
            .collect(),
        running: e.get("running") == Some(&Value::Bool(true)),
        latency_ms: e.get("latencyMs").and_then(|x| x.as_f64()),
        error: e.get("error").and_then(|x| x.as_str()).map(|x| x.to_string()),
        apps: arr("apps")
            .into_iter()
            .filter_map(|a| {
                let o = a.as_object()?;
                Some(EngineApp {
                    app: o.get("app")?.as_str()?.to_string(),
                    channel: o
                        .get("channel")
                        .and_then(|x| x.as_str())
                        .unwrap_or("")
                        .to_string(),
                    level: o.get("level").and_then(|x| x.as_f64()).unwrap_or(-120.0),
                })
            })
            .collect(),
        skipped: arr("skipped")
            .into_iter()
            .filter_map(|a| {
                let o = a.as_object()?;
                let why = match o.get("why")?.as_str()? {
                    "call" => SkipReason::Call,
                    "mic" => SkipReason::Mic,
                    "split" => SkipReason::Split,
                    _ => return None,
                };
                Some(EngineSkipped { app: o.get("app")?.as_str()?.to_string(), why })
            })
            .collect(),
        mode: if e.get("mode").and_then(|x| x.as_str()) == Some("exclusive") {
            EngineMode::Exclusive
        } else {
            EngineMode::Shared
        },
        output: e
            .get("output")
            .and_then(|x| x.as_str())
            .map(|x| cut(x, 120))
            .unwrap_or_default(),
        format: e
            .get("format")
            .and_then(|x| x.as_str())
            .map(|x| cut(x, 60))
            .unwrap_or_default(),
        hw_volume: e.get("hwVolume") == Some(&Value::Bool(true)),
        fallback: e.get("fallback").and_then(|x| x.as_str()).map(|x| cut(x, 300)),
        pinned: match e.get("pinned") {
            Some(Value::Array(a)) => a
                .iter()
                .filter_map(|x| x.as_str())
                .map(|x| x.to_string())
                .take(20)
                .collect(),
            _ => Vec::new(),
        },
    })
}

fn parse_sys(v: &Value) -> Option<SysInfo> {
    let s = v.as_object()?;
    let apo = s.get("apo").and_then(|x| x.as_object());
    let get = |k: &str| apo.and_then(|a| a.get(k));
    Some(SysInfo {
        apo: ApoInfo {
            installed: get("installed") == Some(&Value::Bool(true)),
            version: get("version")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .to_string(),
            linked: get("linked") == Some(&Value::Bool(true)),
            selector: get("selector") == Some(&Value::Bool(true)),
        },
        outputs: match s.get("outputs") {
            Some(Value::Array(a)) => a
                .iter()
                .filter_map(|o| {
                    let m = o.as_object()?;
                    let id = m.get("id")?.as_str()?.to_string();
                    Some(SysOutput {
                        name: m.get("name").and_then(|x| x.as_str()).unwrap_or(&id).to_string(),
                        default: m.get("default") == Some(&Value::Bool(true)),
                        apo: m.get("apo") == Some(&Value::Bool(true)),
                        cable: m.get("cable") == Some(&Value::Bool(true)),
                        id,
                    })
                })
                .collect(),
            _ => Vec::new(),
        },
        cable: s.get("cable") == Some(&Value::Bool(true)),
    })
}

fn parse_catalog(json: &str) -> AppCatalog {
    let bad = |msg: &str| AppCatalog {
        supported: true,
        apps: vec![],
        error: Some(msg.to_string()),
    };
    let Ok(v) = serde_json::from_str::<Value>(json) else { return bad("Risposta non valida.") };
    let Some(m) = v.as_object() else { return bad("Risposta non valida.") };
    if let Some(e) = m.get("error").and_then(|x| x.as_str()) {
        return bad(&cut(e, 200));
    }
    let mut apps = Vec::new();
    if let Some(Value::Array(raw)) = m.get("apps") {
        for a in raw {
            let Some(o) = a.as_object() else { continue };
            let Some(exe) = o.get("exe").and_then(|x| x.as_str()).and_then(clean_app) else {
                continue;
            };
            let name = o
                .get("name")
                .and_then(|x| x.as_str())
                .map(|x| x.trim())
                .filter(|x| !x.is_empty())
                .map(|x| cut(x, 80))
                .unwrap_or_else(|| exe.clone());
            // base64 e nulla più: finisce in un src="data:image/png;base64,…" nella pagina
            let icon = o
                .get("icon")
                .and_then(|x| x.as_str())
                .filter(|x| {
                    !x.is_empty()
                        && x.bytes()
                            .all(|c| c.is_ascii_alphanumeric() || c == b'+' || c == b'/' || c == b'=')
                })
                .map(|x| x.to_string());
            apps.push(AppCatalogEntry {
                exe,
                name,
                open: o.get("open") == Some(&Value::Bool(true)),
                playing: o.get("playing") == Some(&Value::Bool(true)),
                icon,
            });
        }
    }
    AppCatalog { supported: true, apps, error: None }
}

fn nums(v: Option<&Value>, n: usize) -> Option<Vec<f64>> {
    let a = v?.as_array()?;
    if a.len() != n {
        return None;
    }
    let out: Option<Vec<f64>> = a
        .iter()
        .map(|x| x.as_f64().filter(|y| y.is_finite()))
        .collect();
    out
}

fn parse_analysis(json: &str) -> Option<AnalysisMsg> {
    let v: Value = serde_json::from_str(json).ok()?;
    let m = v.as_object()?;
    let num = |k: &str| m.get(k).and_then(|x| x.as_f64()).filter(|x| x.is_finite()).unwrap_or(0.0);
    match m.get("state").and_then(|x| x.as_str())? {
        "error" => Some(AnalysisMsg::Error {
            msg: m
                .get("msg")
                .and_then(|x| x.as_str())
                .map(|x| cut(x, 200))
                .unwrap_or_else(|| "errore".into()),
        }),
        "listen" => Some(AnalysisMsg::Listen {
            useful: num("useful"),
            total: num("total"),
            live: nums(m.get("live"), 10)?,
            avg: nums(m.get("avg"), 10),
        }),
        "result" => {
            let results = m.get("results")?.as_object()?;
            let mut out = std::collections::BTreeMap::new();
            for id in ["smart", "balanced", "competitive", "cinematic"] {
                let Some(r) = results.get(id).and_then(|x| x.as_object()) else { continue };
                let Some(gains) = nums(r.get("gains"), 10) else { continue };
                let goal = match r.get("goal").and_then(|x| x.as_str()) {
                    Some("balanced") => AnalysisGoal::Balanced,
                    Some("competitive") => AnalysisGoal::Competitive,
                    Some("cinematic") => AnalysisGoal::Cinematic,
                    _ => continue,
                };
                out.insert(
                    id.to_string(),
                    AnalysisProposal {
                        gains,
                        goal,
                        recognized: r
                            .get("recognized")
                            .and_then(|x| x.as_str())
                            .map(|x| cut(x, 80)),
                    },
                );
            }
            Some(AnalysisMsg::Result { useful: num("useful"), results: out })
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legge_lo_stato_del_motore() {
        let v: Value = serde_json::from_str(
            r#"{"devices":[{"id":"{a}","name":"Cuffie","default":true}],"running":true,
                "latencyMs":40.5,"apps":[{"app":"cs2.exe","channel":"Gioco","level":-12}],
                "skipped":[{"app":"discord.exe","why":"call"}],"mode":"exclusive",
                "output":"DAC","format":"24 bit","hwVolume":true,"pinned":["x.exe"]}"#,
        )
        .unwrap();
        let st = parse_engine(&v).unwrap();
        assert_eq!(st.devices[0].name, "Cuffie");
        assert!(st.running);
        assert_eq!(st.latency_ms, Some(40.5));
        assert_eq!(st.mode, EngineMode::Exclusive);
        assert_eq!(st.skipped[0].why, SkipReason::Call);
        assert!(st.hw_volume);
        assert_eq!(st.pinned, vec!["x.exe"]);
    }

    #[test]
    fn legge_la_configurazione_del_pc() {
        let v: Value = serde_json::from_str(
            r#"{"apo":{"installed":true,"version":"1.4.2.0","linked":true},
                "outputs":[{"id":"{a}","name":"Cuffie","default":true,"apo":true}],"cable":false}"#,
        )
        .unwrap();
        let s = parse_sys(&v).unwrap();
        assert!(s.apo.installed && s.apo.linked && !s.apo.selector);
        assert_eq!(s.outputs[0].name, "Cuffie");
        assert!(!s.cable);
    }

    #[test]
    fn il_catalogo_scarta_le_icone_non_base64() {
        let c = parse_catalog(
            r#"{"apps":[{"exe":"CS2.EXE","name":" Counter-Strike 2 ","open":true,"icon":"<script>"},
                        {"exe":"x.exe","icon":"QUJD"}]}"#,
        );
        assert_eq!(c.apps[0].exe, "cs2.exe");
        assert_eq!(c.apps[0].name, "Counter-Strike 2");
        assert!(c.apps[0].icon.is_none());
        assert_eq!(c.apps[1].icon.as_deref(), Some("QUJD"));
        assert_eq!(c.apps[1].name, "x.exe");
    }

    #[test]
    fn un_errore_del_catalogo_arriva_allinterfaccia() {
        let c = parse_catalog(r#"{"error":"niente menu Start"}"#);
        assert!(c.apps.is_empty());
        assert_eq!(c.error.as_deref(), Some("niente menu Start"));
    }

    #[test]
    fn legge_i_messaggi_dellanalisi() {
        let m = parse_analysis(
            r#"{"state":"listen","useful":3,"total":10,"live":[0,1,2,3,4,5,6,7,8,9],"avg":null}"#,
        )
        .unwrap();
        match m {
            AnalysisMsg::Listen { useful, live, avg, .. } => {
                assert_eq!(useful, 3.0);
                assert_eq!(live.len(), 10);
                assert!(avg.is_none());
            }
            _ => panic!("messaggio sbagliato"),
        }
        // live con il numero di bande sbagliato non è un messaggio valido
        assert!(parse_analysis(r#"{"state":"listen","live":[1,2]}"#).is_none());
    }

    #[test]
    fn legge_il_risultato_dellanalisi() {
        let m = parse_analysis(
            r#"{"state":"result","useful":42,"results":{
                 "smart":{"gains":[0,0,0,0,0,0,0,0,0,0],"goal":"balanced","recognized":"Musica"},
                 "rotto":{"gains":[1]}}}"#,
        )
        .unwrap();
        match m {
            AnalysisMsg::Result { useful, results } => {
                assert_eq!(useful, 42.0);
                assert_eq!(results.len(), 1);
                assert_eq!(results["smart"].recognized.as_deref(), Some("Musica"));
            }
            _ => panic!("messaggio sbagliato"),
        }
    }
}
