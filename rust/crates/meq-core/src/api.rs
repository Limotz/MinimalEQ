//! Contratto tra il processo nativo e l'interfaccia. I tipi qui sotto generano da soli i loro
//! gemelli TypeScript (ts-rs, in `rust/ui/shared/gen`): non si scrivono a mano dall'altra parte.

use crate::model::Settings;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

// ---------- finestre di messaggio (disegnate dall'interfaccia, non quelle di Windows) ----------

#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
pub struct DialogRequest {
    #[ts(type = "number")]
    pub id: u64,
    pub title: String,
    pub message: String,
    /// [0] = azione principale; l'ultimo = annulla (se ce n'è più di uno)
    pub buttons: Vec<String>,
    /// azione distruttiva: bottone rosso e focus iniziale su "Annulla"
    pub danger: bool,
}

// ---------- analisi intelligente ----------

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
#[ts(export)]
pub enum AnalysisGoal {
    Smart,
    Balanced,
    Competitive,
    Cinematic,
    /// musica di tutti i generi: si ascolta una playlist per 5-10 minuti, correzione leggera
    Playlist,
}

#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
pub struct AnalysisProposal {
    /// 10 bande standard (31 Hz - 16 kHz): la correzione voluta, banda per banda
    pub gains: Vec<f64>,
    /// l'obiettivo vero: con "smart" è quello riconosciuto, mai "smart" stesso
    #[ts(type = "\"balanced\" | \"competitive\" | \"cinematic\" | \"playlist\"")]
    pub goal: AnalysisGoal,
    /// solo per "smart": cosa ha riconosciuto
    pub recognized: Option<String>,
    /// il profilo proposto, filtro per filtro: le stesse correzioni di `gains`, ma con mensole,
    /// passa-alto e notch dove fanno meglio delle campane (più eventuali notch sui ronzii)
    pub bands: Vec<crate::model::Band>,
    /// cosa ha scelto oltre alle campane, in parole (es. "mensola sui bassi")
    pub filters: Vec<String>,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(tag = "state", rename_all = "lowercase")]
#[ts(export)]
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
        /// un profilo per obiettivo (manca se non c'era abbastanza audio per quello)
        results: std::collections::BTreeMap<AnalysisGoal, AnalysisProposal>,
    },
}

// ---------- configurazione guidata ----------

/// L'unica cosa da installare è VB-CABLE: tutto il resto lo fa MinimalEQ da sé.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "kebab-case")]
#[ts(export)]
pub enum SetupActionId {
    InstallCable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "lowercase")]
#[ts(export)]
pub enum SetupStepState {
    Done,
    Todo,
    Busy,
    Error,
    Waiting,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "lowercase")]
#[ts(export)]
pub enum SetupStepId {
    Cable,
    /// l'EQ sta davvero suonando sull'uscita che usi
    Device,
}

#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
pub struct SetupAction {
    pub id: SetupActionId,
    pub label: String,
}

#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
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

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct SetupState {
    pub supported: bool,
    /// arrivato il primo controllo del sistema
    pub checked: bool,
    /// l'EQ funziona su tutto l'audio
    pub ready: bool,
    pub steps: Vec<SetupStep>,
    /// cresce quando l'app vuole mostrare la configurazione
    #[ts(type = "number")]
    pub open_seq: u64,
}

// serde: l'interfaccia legge `openSeq`
impl SetupState {
    pub fn empty(supported: bool, open_seq: u64) -> Self {
        Self { supported, checked: false, ready: true, steps: Vec::new(), open_seq }
    }
}

// ---------- catalogo delle app installate (selettore) ----------

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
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

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct AppCatalog {
    pub supported: bool,
    pub apps: Vec<AppCatalogEntry>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct AudioDevice {
    pub id: String,
    pub name: String,
    pub default: bool,
    /// è un'uscita di VB-CABLE (`model::is_virtual_cable`): non si sceglie come uscita vera
    pub cable: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct PerAppApp {
    pub app: String,
    pub channel: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
#[ts(export)]
pub enum SkipReason {
    Call,
    Mic,
    Split,
}

#[derive(Debug, Clone, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct SkippedApp {
    pub app: String,
    pub why: SkipReason,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "lowercase")]
#[ts(export)]
pub enum EngineMode {
    Shared,
    Exclusive,
}

#[derive(Debug, Clone, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "kebab-case")]
#[ts(export)]
pub enum BackendKind {
    Ready,
    NeedsLink,
    Missing,
    Unsupported,
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
#[ts(export)]
pub enum BackendActionId {
    Link,
    Download,
}

#[derive(Debug, Clone, PartialEq, Serialize, TS)]
#[ts(export)]
pub struct BackendAction {
    pub id: BackendActionId,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, TS)]
#[ts(export)]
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

/// Un profilo con le sue regole già calcolate dal motore (glossario: «Vista del profilo»).
/// L'interfaccia le mostra e non le ricalcola; i dati salvati restano in `settings.Profiles`.
#[derive(Debug, Clone, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ProfileView {
    pub name: String,
    /// il predefinito o un profilo pronto: curva bloccata, non si rinomina, non si esporta
    pub locked: bool,
    /// acceso: l'EQ non è in pausa e il profilo non è spento
    pub enabled: bool,
    /// sta suonando adesso: è quello attivo, o un'app che passa dal motore usa lui
    pub playing: bool,
    /// il preamp del profilo (glossario), quello che si mostra; il motore applica `chain_preamp`
    pub preamp: f64,
    /// si può eliminare: non bloccato, e non è l'ultimo
    pub can_remove: bool,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct AppState {
    pub version: String,
    #[ts(type = "\"win32\" | \"linux\" | \"darwin\" | \"other\"")]
    pub platform: &'static str,
    pub settings: Settings,
    /// le regole di ogni profilo, nello stesso ordine di `settings.Profiles`
    pub profiles: Vec<ProfileView>,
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

/// Una modifica a un profilo come arriva dalla pagina: bande e preamp si validano nel motore
/// (`Action::Edit`), per questo restano JSON grezzo fino a lì
#[derive(Debug, Clone, Default, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, rename = "EditPatch")]
pub struct EditPatchRaw {
    #[ts(optional, as = "Option<Vec<crate::model::Band>>")]
    pub bands: Option<serde_json::Value>,
    #[ts(optional, as = "Option<f64>")]
    pub preamp: Option<serde_json::Value>,
    #[ts(optional)]
    pub auto_preamp: Option<bool>,
}

#[derive(Debug, Clone, Default)]
pub struct EditPatch {
    pub bands: Option<Vec<crate::model::Band>>,
    pub preamp: Option<f64>,
    pub auto_preamp: Option<bool>,
}
