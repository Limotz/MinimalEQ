//! Interfacce che ogni sistema operativo implementa. Il resto dell'app (motore, interfaccia,
//! profili) è identico ovunque: per supportare un nuovo sistema basta un nuovo file in
//! `meq-platform`.

use crate::api::{
    AnalysisMsg, AppCatalog, AudioDevice, BackendStatus, EngineMode, SkipReason,
};
use crate::model::Profile;
use serde::Serialize;
use std::collections::BTreeSet;
use std::sync::Arc;

/// Istantanea delle app: cosa è in primo piano, cosa suona, quali app collegate sono aperte.
#[derive(Debug, Clone, Default)]
pub struct AppSnapshot {
    /// `None` = nessuna finestra; `Some("")` = desktop/interfaccia di sistema o MinimalEQ stesso
    pub foreground: Option<String>,
    pub playing: BTreeSet<String>,
    pub running: BTreeSet<String>,
}

/// Motore "EQ per app": ogni canale ha le sue app, i suoi filtri e il suo guadagno.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct EngineChannel {
    pub name: String,
    pub apps: Vec<String>,
    /// dB
    pub gain: f64,
    /// i filtri, ciascuno col suo tipo (campana, mensola, passa-alto…)
    pub filters: Vec<crate::model::Band>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct EngineBase {
    pub gain: f64,
    pub filters: Vec<crate::model::Band>,
    /// crossfeed per le cuffie sul mix finale, dopo i filtri
    pub crossfeed: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct EngineConfig {
    pub on: bool,
    pub park: Option<String>,
    /// l'uscita su cui vuoi sentire, scelta dentro MinimalEQ (`None` = quella che usavi)
    pub output: Option<String>,
    pub channels: Vec<EngineChannel>,
    /// uscita in modalità esclusiva: il profilo di base lo applica il motore stesso
    pub exclusive: bool,
    pub base: Option<EngineBase>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct EngineApp {
    pub app: String,
    pub channel: String,
    pub level: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct EngineSkipped {
    pub app: String,
    pub why: SkipReason,
}

#[derive(Debug, Clone, PartialEq)]
pub struct EngineStatus {
    pub devices: Vec<AudioDevice>,
    pub running: bool,
    pub latency_ms: Option<f64>,
    pub error: Option<String>,
    pub apps: Vec<EngineApp>,
    /// app collegate che l'EQ per app lascia stare
    pub skipped: Vec<EngineSkipped>,
    pub mode: EngineMode,
    pub output: String,
    /// id dell'uscita su cui sta suonando adesso
    pub output_id: String,
    /// id dell'uscita scelta: di solito è la stessa, diversa solo mentre quella scelta è staccata
    pub chosen_id: String,
    /// nome dell'uscita scelta: si sa anche quando è staccata e non compare più tra le uscite
    pub chosen_name: String,
    pub format: String,
    pub hw_volume: bool,
    /// il volume di Windows in dB (0 = massimo), per il loudness
    pub volume_db: Option<f64>,
    pub fallback: Option<String>,
    pub pinned: Vec<String>,
    /// app fissate sull'uscita vera che restano lì anche dopo «Riporta su Predefinito»: vanno riaperte,
    /// o scelgono l'uscita da un loro menu
    pub pinned_own: Vec<String>,
}

/// Cosa c'è sul PC (Windows): le uscite audio e se VB-CABLE è installato. Niente altro: dal
/// momento che l'EQ lo applica il motore di MinimalEQ, non c'è nessun componente di sistema
/// (un tempo Equalizer APO) da cercare, installare o collegare.
#[derive(Debug, Clone, PartialEq)]
pub struct SysOutput {
    pub id: String,
    pub name: String,
    pub default: bool,
    pub cable: bool,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct SysInfo {
    pub outputs: Vec<SysOutput>,
    pub cable: bool,
}

/// esito di un'installazione: `Denied` = permessi negati, `Verify` = file non autentico
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SetupResult {
    Ok,
    Denied,
    Verify,
    Network,
    Timeout,
    Error,
}

pub type SnapshotCb = Box<dyn Fn(AppSnapshot) + Send + Sync>;
pub type EngineStatusCb = Box<dyn Fn(EngineStatus) + Send + Sync>;
pub type SysCb = Box<dyn Fn(SysInfo) + Send + Sync>;
pub type FailCb = Box<dyn Fn(String) + Send + Sync>;
pub type SpectrumCb = Box<dyn Fn(Vec<u8>) + Send + Sync>;
pub type AnalysisCb = Box<dyn Fn(AnalysisMsg) + Send + Sync>;
pub type ProgressCb<'a> = &'a (dyn Fn(Option<u8>) + Send + Sync);

/// Motore audio: applica il profilo attivo all'audio di sistema.
pub trait AudioBackend: Send + Sync {
    fn status(&self) -> BackendStatus;
    fn apply(&self, p: &Profile, bypass: bool) -> Result<(), String>;
    /// collegamento iniziale (es. il filter-chain di PipeWire su Linux); `true` se riuscito
    fn link(&self) -> bool;
    fn download_url(&self) -> Option<&str> {
        None
    }
    fn dispose(&self);
}

pub trait AppMonitor: Send + Sync {
    /// `on_snapshot` viene chiamato circa una volta al secondo
    fn start(&self, on_snapshot: SnapshotCb);
    /// le app collegate ai profili: solo per queste serve sapere se sono aperte
    fn watch(&self, apps: &[String]);
    fn dispose(&self);
}

pub trait Autostart: Send + Sync {
    fn get(&self) -> bool;
    fn set(&self, on: bool) -> Result<(), String>;
}

pub trait PerAppEngine: Send + Sync {
    fn configure(&self, cfg: &EngineConfig);
    fn on_status(&self, cb: EngineStatusCb);
    /// riporta un'app fissata sull'uscita vera su «Predefinito» (dove passa per MinimalEQ)
    fn unpin(&self, _exe: &str) {}
}

/// Spettro: livelli 0-255 (= -96..0 dB) su 96 bande logaritmiche 20 Hz - 20 kHz, ~30 volte al secondo.
pub trait SpectrumSource: Send + Sync {
    /// acceso solo quando la finestra è visibile
    fn set_active(&self, on: bool);
    /// motore nuovo: mostra solo le app di questo profilo (canale), `None` = tutto l'audio
    fn set_channel(&self, name: Option<&str>);
    fn on_data(&self, cb: SpectrumCb);
}

/// Analisi intelligente: ascolta una sola app e propone un profilo (per ora Windows).
pub trait AnalysisSource: Send + Sync {
    fn start(&self, exe: &str);
    /// ferma l'ascolto e calcola
    fn finish(&self);
    /// annulla
    fn stop(&self);
    fn on_data(&self, cb: AnalysisCb);
    /// ascolta l'uscita per `secs` (bloccante): è musica? `false` anche dove non si può sapere
    fn output_is_music(&self, _secs: std::time::Duration) -> bool {
        false
    }
}

/// Catalogo delle app installate per il selettore (nome leggibile + icona).
pub trait AppCatalogSource: Send + Sync {
    /// bloccante: viene chiamata da un thread di lavoro, non dall'interfaccia
    fn list(&self) -> AppCatalog;
}

pub trait SetupProvider: Send + Sync {
    fn on_sys(&self, cb: SysCb);
    /// il programma di supporto non parte (manca o viene bloccato)
    fn on_fail(&self, cb: FailCb);
    /// l'unica installazione che serve: il cavo virtuale da cui passa l'audio del PC
    fn install_cable(&self, progress: ProgressCb<'_>) -> SetupResult;
}

#[derive(Clone)]
pub struct Platform {
    pub backend: Arc<dyn AudioBackend>,
    pub monitor: Arc<dyn AppMonitor>,
    pub autostart: Arc<dyn Autostart>,
    /// solo dove è disponibile (per ora Windows)
    pub per_app: Option<Arc<dyn PerAppEngine>>,
    /// configurazione guidata (per ora Windows)
    pub setup: Option<Arc<dyn SetupProvider>>,
    /// spettro audio dal vivo (per ora Windows)
    pub spectrum: Option<Arc<dyn SpectrumSource>>,
    pub analysis: Option<Arc<dyn AnalysisSource>>,
    /// selettore app con icone (per ora Windows)
    pub catalog: Option<Arc<dyn AppCatalogSource>>,
    /// filtri per la finestra "Aggiungi app": (nome, estensioni)
    pub app_filters: Vec<(String, Vec<String>)>,
    pub app_hint: String,
}
