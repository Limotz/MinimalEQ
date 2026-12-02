//! Contratto tra il processo nativo e l'interfaccia: gli stessi nomi di campo di
//! `rust/ui/shared/api.ts`, che l'interfaccia legge dall'altra parte del ponte.

use crate::model::Settings;
use serde::{Deserialize, Serialize};

// ---------- finestre di messaggio (disegnate dall'interfaccia, non quelle di Windows) ----------

#[derive(Debug, Clone, Serialize)]
pub struct DialogRequest {
    pub id: u64,
    pub title: String,
    pub message: String,
    /// [0] = azione principale; l'ultimo = annulla (se ce n'è più di uno)
    pub buttons: Vec<String>,
    /// azione distruttiva: bottone rosso e focus iniziale su "Annulla"
    pub danger: bool,
}

// ---------- analisi intelligente ----------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AnalysisGoal {
    Smart,
    Balanced,
    Competitive,
    Cinematic,
    /// musica di tutti i generi: si ascolta una playlist per 5-10 minuti, correzione leggera
    Playlist,
}

#[derive(Debug, Clone, Serialize)]
pub struct AnalysisProposal {
    /// 10 bande standard (31 Hz - 16 kHz): la correzione voluta, banda per banda
    pub gains: Vec<f64>,
    pub goal: AnalysisGoal,
    /// solo per "smart": cosa ha riconosciuto
    pub recognized: Option<String>,
    /// il profilo proposto, filtro per filtro: le stesse correzioni di `gains`, ma con mensole,
    /// passa-alto e notch dove fanno meglio delle campane (più eventuali notch sui ronzii)
    pub bands: Vec<crate::model::Band>,
    /// cosa ha scelto oltre alle campane, in parole (es. "mensola sui bassi")
    pub filters: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "state", rename_all = "lowercase")]
pub enum AnalysisMsg {
    Listen {
        useful: f64,
        total: f64,
        live: Vec<f64>,
        avg: Option<Vec<f64>>,
    },
    Error {
        msg: String,
    },
    Result {
        useful: f64,
        /// chiavi: smart | balanced | competitive | cinematic
        results: std::collections::BTreeMap<String, AnalysisProposal>,
    },
}

// ---------- configurazione guidata ----------

/// L'unica cosa da installare è VB-CABLE: tutto il resto lo fa MinimalEQ da sé.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SetupActionId {
    InstallCable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum SetupStepState {
    Done,
    Todo,
    Busy,
    Error,
    Waiting,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum SetupStepId {
    Cable,
    /// l'EQ sta davvero suonando sull'uscita che usi
    Device,
}

#[derive(Debug, Clone, Serialize)]
pub struct SetupAction {
    pub id: SetupActionId,
    pub label: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct SetupStep {
    pub id: SetupStepId,
    pub state: SetupStepState,
    pub title: String,
    pub detail: String,
    /// 0-100 durante un download
    pub progress: Option<u8>,
    pub optional: bool,
    pub action: Option<SetupAction>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SetupState {
    pub supported: bool,
    /// arrivato il primo controllo del sistema
    pub checked: bool,
    /// l'EQ funziona su tutto l'audio
    pub ready: bool,
    pub steps: Vec<SetupStep>,
    /// cresce quando l'app vuole mostrare la configurazione
    pub open_seq: u64,
}

// serde: l'interfaccia legge `openSeq`
impl SetupState {
    pub fn empty(supported: bool, open_seq: u64) -> Self {
        Self { supported, checked: false, ready: true, steps: Vec::new(), open_seq }
    }
}

// ---------- catalogo delle app installate (selettore) ----------

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppCatalogEntry {
    /// nome del file, minuscolo: la chiave usata dai profili
    pub exe: String,
    /// nome leggibile ("Counter-Strike 2")
    pub name: String,
    /// aperta adesso
    pub open: bool,
    /// sta suonando adesso
    pub playing: bool,
    /// PNG in base64 (48x48), null se l'eseguibile non ha icona
    pub icon: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppCatalog {
    pub supported: bool,
    pub apps: Vec<AppCatalogEntry>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioDevice {
    pub id: String,
    pub name: String,
    pub default: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PerAppApp {
    pub app: String,
    pub channel: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SkipReason {
    Call,
    Mic,
    Split,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SkippedApp {
    pub app: String,
    pub why: SkipReason,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum EngineMode {
    Shared,
    Exclusive,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PerAppState {
    pub supported: bool,
    /// uscite audio attive
    pub devices: Vec<AudioDevice>,
    pub running: bool,
    pub latency_ms: Option<f64>,
    pub error: Option<String>,
    /// app che passano dal motore adesso
    pub apps: Vec<PerAppApp>,
    /// collegate ma lasciate sull'audio normale
    pub skipped: Vec<SkippedApp>,
    // motore nuovo (esclusiva)
    pub mode: EngineMode,
    /// uscita vera, nome completo di Windows (es. "Cuffie Blu (Realtek USB Audio)"); vuoto se
    /// non sta suonando. Per mostrarlo c'è `output_short`: questo è il nome per intero.
    pub output: String,
    /// la parte del nome che conta ("Cuffie Blu", "Creative Pebble Pro"): è quella che si legge
    /// nell'interfaccia, il nome per intero resta nel suggerimento e nelle impostazioni
    pub output_short: String,
    /// id dell'uscita su cui sta suonando adesso
    pub output_id: String,
    /// id dell'uscita scelta: diversa da `output_id` solo mentre quella scelta è staccata
    pub chosen_id: String,
    /// nome dell'uscita scelta: si sa anche quando è staccata e non è più tra `devices`
    pub chosen_name: String,
    /// es. "24 bit · 48 kHz"
    pub format: String,
    /// il volume lo regola l'uscita stessa (hardware)
    pub hw_volume: bool,
    /// il motore nuovo non può funzionare qui: si usa quello di oggi (motivo)
    pub fallback: Option<String>,
    /// app impostate direttamente sull'uscita vera: in esclusiva restano mute
    pub pinned: Vec<String>,
    /// quelle che restano lì anche dopo «Riporta su Predefinito»: da riaprire, o con un loro menu dell'uscita
    pub pinned_own: Vec<String>,
    /// il motore nuovo è l'unico (versione Rust su Windows): niente interruttore, niente ripiego
    pub engine_fixed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum BackendKind {
    Ready,
    NeedsLink,
    Missing,
    Unsupported,
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BackendActionId {
    Link,
    Download,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct BackendAction {
    pub id: BackendActionId,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct BackendStatus {
    pub kind: BackendKind,
    pub message: String,
    /// pulsante mostrato in basso a destra (null = nessuno)
    pub action: Option<BackendAction>,
}

impl BackendStatus {
    pub fn unsupported() -> Self {
        Self { kind: BackendKind::Unsupported, message: String::new(), action: None }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppState {
    pub version: String,
    pub platform: &'static str,
    pub settings: Settings,
    /// profilo mostrato nell'editor
    pub selected: String,
    /// profilo applicato all'audio adesso
    pub active: String,
    pub status_text: String,
    pub backend: BackendStatus,
    pub autostart: bool,
    /// "file .exe" su Windows, "programma" su Linux/Mac
    pub app_hint: String,
    pub per_app: PerAppState,
    pub setup: SetupState,
    /// profili con modifiche non ancora salvate
    pub dirty: Vec<String>,
    /// analisi intelligente disponibile
    pub analysis: bool,
    /// spettro dal vivo disponibile
    pub spectrum: bool,
    /// app che stanno suonando adesso
    pub playing: Vec<String>,
    /// loudness: per quanti dB più piano del volume pieno sta compensando adesso (0 = niente)
    pub loudness_atten: f64,
    /// il volume di Windows in dB, se il motore lo conosce (0 = massimo)
    pub volume_db: Option<f64>,
    /// l'app in primo piano adesso (es. il gioco): l'overlay mostra il suo profilo
    pub foreground: Option<String>,
    /// lingua dell'app ("it" o "en"), dalla lingua di Windows
    pub lang: crate::i18n::Lang,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EditPatchRaw {
    pub bands: Option<serde_json::Value>,
    pub preamp: Option<serde_json::Value>,
    pub auto_preamp: Option<bool>,
}

#[derive(Debug, Clone, Default)]
pub struct EditPatch {
    pub bands: Option<Vec<crate::model::Band>>,
    pub preamp: Option<f64>,
    pub auto_preamp: Option<bool>,
}
