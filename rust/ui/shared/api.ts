// Contratto tra il processo nativo e l'interfaccia. Il ponte espone SOLO queste funzioni
// (window.meq), mai un canale generico: la pagina non può chiedere "esegui questo".
// Gemello di `rust/crates/meq-core/src/api.rs`: i nomi dei campi sono gli stessi.
import type { Band, Settings, ThemeName } from './model';

export const CH = {
  getState: 'meq:get-state',
  state: 'meq:state',          // main -> interfaccia
  select: 'meq:select',
  create: 'meq:create',
  duplicate: 'meq:duplicate',
  exportProfile: 'meq:export-profile',
  importProfiles: 'meq:import-profiles',
  rename: 'meq:rename',
  remove: 'meq:remove',
  setDefault: 'meq:set-default',
  setProfileOn: 'meq:set-profile-on',
  edit: 'meq:edit',
  addApps: 'meq:add-apps',
  addApp: 'meq:add-app',
  appCatalog: 'meq:app-catalog',
  removeApp: 'meq:remove-app',
  setAutoSwitch: 'meq:set-auto-switch',
  setBypass: 'meq:set-bypass',
  setLook: 'meq:set-look',
  setAutostart: 'meq:set-autostart',
  backendAction: 'meq:backend-action',
  setParkDevice: 'meq:set-park-device',
  setupAction: 'meq:setup-action',
  saveProfile: 'meq:save-profile',
  revertProfile: 'meq:revert-profile',
  spectrum: 'meq:spectrum',      // main -> interfaccia, ~30 volte al secondo
  setSpectrum: 'meq:set-spectrum',
  setEqualLoudness: 'meq:set-equal-loudness',
  setLoudness: 'meq:set-loudness',
  setTips: 'meq:set-tips',
  setOverlay: 'meq:set-overlay',
  setKeys: 'meq:set-keys',
  hotkey: 'meq:hotkey',          // main -> overlay: tasto rapido premuto ("panel", "start", "create")
  setNewEngine: 'meq:set-new-engine',
  openLink: 'meq:open-link',
  analysis: 'meq:analysis',      // main -> interfaccia, durante l'analisi intelligente
  analysisApps: 'meq:analysis-apps',
  analysisStart: 'meq:analysis-start',
  analysisFinish: 'meq:analysis-finish',
  analysisStop: 'meq:analysis-stop',
  analysisCreate: 'meq:analysis-create',
  dialog: 'meq:dialog',          // main -> interfaccia: mostra una finestra di messaggio
  dialogReply: 'meq:dialog-reply',
  update: 'meq:update',          // main -> interfaccia: com'è andato il controllo aggiornamenti
  updateState: 'meq:update-state',
  updateCheck: 'meq:update-check',
  updateInstall: 'meq:update-install',
} as const;

// ---------- aggiornamenti ----------

// Il controllo e lo scaricamento li fa il processo nativo: la pagina non ha rete e non vede
// né l'indirizzo né la firma. Qui arriva solo "a che punto siamo".
export type UpdatePhase =
  | 'idle'          // non ancora guardato
  | 'checking'
  | 'current'       // questa è già l'ultima versione
  | 'available'
  | 'downloading'
  | 'installing'    // l'installer sta partendo: l'app si chiude e si riapre da sé
  | 'error';

export interface UpdateState {
  phase: UpdatePhase;
  version: string | null;    // la versione nuova, quando c'è
  notes: string | null;      // note di rilascio, se ce ne sono
  percent: number | null;    // 0-100 mentre scarica
  error: string | null;
  announce: number;          // cresce a ogni versione nuova da annunciare: si mostra una volta sola
}

// ---------- finestre di messaggio (disegnate dall'interfaccia, non quelle di Windows) ----------

export interface DialogRequest {
  id: number;
  title: string;
  message: string;
  buttons: string[];   // [0] = azione principale; l'ultimo = annulla (se ce n'è più di uno)
  danger: boolean;     // azione distruttiva: bottone rosso e focus iniziale su "Annulla"
}

// ---------- analisi intelligente ----------

/** tasti rapidi dell'overlay: mostra il pannello, avvia l'analisi, fermala e crea il profilo */
export type HotkeyAction = 'panel' | 'start' | 'create' | 'cancel' | 'cycle';

export type AnalysisGoal = 'smart' | 'balanced' | 'competitive' | 'cinematic' | 'playlist';

export interface AnalysisProposal {
  gains: number[];              // 10 bande standard (31 Hz - 16 kHz)
  goal: Exclude<AnalysisGoal, 'smart'>;
  recognized: string | null;    // solo per "smart": cosa ha riconosciuto
  bands: Band[];                // il profilo proposto, filtro per filtro (mensole, passa-alto, notch…)
  filters: string[];            // cosa ha scelto oltre alle campane, in parole
}

export type AnalysisMsg =
  | { state: 'listen'; useful: number; total: number; live: number[]; avg: number[] | null }
  | { state: 'error'; msg: string }
  | { state: 'result'; useful: number; results: Partial<Record<AnalysisGoal, AnalysisProposal>> };

// ---------- configurazione guidata ----------

// L'unica cosa da installare è VB-CABLE: tutto il resto lo fa MinimalEQ da sé
export type SetupActionId = 'install-cable';
export type SetupStepState = 'done' | 'todo' | 'busy' | 'error' | 'waiting';

export interface SetupStep {
  id: 'cable' | 'device';
  state: SetupStepState;
  title: string;
  detail: string;
  progress: number | null;      // 0-100 durante un download
  optional: boolean;
  action: { id: SetupActionId; label: string } | null;
}

export interface SetupState {
  supported: boolean;
  checked: boolean;             // arrivato il primo controllo del sistema
  ready: boolean;               // l'EQ funziona su tutto l'audio
  steps: SetupStep[];
  openSeq: number;              // cresce quando l'app vuole mostrare la configurazione
}

// ---------- catalogo delle app installate (selettore) ----------

export interface AppCatalogEntry {
  exe: string;            // nome del file, minuscolo: la chiave usata dai profili
  name: string;           // nome leggibile ("Counter-Strike 2")
  open: boolean;          // aperta adesso
  playing: boolean;       // sta suonando adesso
  icon: string | null;    // PNG in base64 (48x48), null se l'eseguibile non ha icona
}

export interface AppCatalog {
  supported: boolean;
  apps: AppCatalogEntry[];
  error: string | null;
}

export interface AudioDevice { id: string; name: string; default: boolean }

export interface PerAppState {
  supported: boolean;
  devices: AudioDevice[];       // uscite audio attive
  running: boolean;
  latencyMs: number | null;
  error: string | null;
  apps: Array<{ app: string; channel: string }>; // app che passano dal motore adesso
  skipped: Array<{ app: string; why: 'call' | 'mic' | 'split' }>; // collegate ma lasciate sull'audio normale
  // motore nuovo (esclusiva)
  mode: 'shared' | 'exclusive';
  output: string;              // uscita vera, nome completo di Windows; vuoto se non sta suonando
  outputShort: string;         // la parte che conta ("Cuffie Blu"): è quella che si mostra
  outputId: string;            // id dell'uscita su cui sta suonando adesso
  chosenId: string;            // id dell'uscita scelta (diverso solo se quella scelta è staccata)
  chosenName: string;          // nome dell'uscita scelta: si sa anche quando è staccata
  format: string;              // es. "24 bit · 48 kHz"
  hwVolume: boolean;           // il volume lo regola l'uscita stessa (hardware)
  fallback: string | null;     // il motore nuovo non può funzionare qui: si usa quello di oggi (motivo)
  pinned: string[];            // app impostate direttamente sull'uscita vera: in esclusiva restano mute
  engineFixed?: boolean;       // il motore nuovo è l'unico (versione Rust su Windows): niente interruttore
}

export type BackendKind = 'ready' | 'needs-link' | 'missing' | 'unsupported' | 'error';

export interface BackendStatus {
  kind: BackendKind;
  message: string;
  // pulsante mostrato in basso a destra (null = nessuno)
  action: { id: 'link' | 'download'; label: string } | null;
}

export interface AppState {
  version: string;
  platform: 'win32' | 'linux' | 'darwin' | 'other';
  settings: Settings;
  selected: string;     // profilo mostrato nell'editor
  active: string;       // profilo applicato all'audio adesso
  statusText: string;
  backend: BackendStatus;
  autostart: boolean;
  appHint: string;      // "file .exe" su Windows, "programma" su Linux/Mac
  perApp: PerAppState;
  setup: SetupState;
  dirty: string[];      // profili con modifiche non ancora salvate
  analysis: boolean;    // analisi intelligente disponibile
  spectrum: boolean;    // spettro dal vivo disponibile
  playing: string[];    // app che stanno suonando adesso
  loudnessAtten: number; // loudness: per quanti dB più piano del volume pieno sta compensando (0 = niente)
  volumeDb: number | null; // il volume di Windows in dB, se il motore lo conosce (0 = massimo)
  foreground: string | null; // l'app in primo piano adesso (es. il gioco): l'overlay mostra il suo profilo
  lang: 'it' | 'en';         // lingua dell'app, dalla lingua di Windows
}

export interface EditPatch {
  bands?: Band[];
  preamp?: number;
  autoPreamp?: boolean;
}

export interface MeqApi {
  getState(): Promise<AppState>;
  onState(cb: (s: AppState) => void): () => void;
  select(name: string): Promise<void>;
  create(): Promise<string>;
  duplicate(name: string): Promise<void>;
  // file .meq: le finestre di scelta del file le apre il processo principale
  exportProfile(name: string): Promise<void>;
  importProfiles(): Promise<void>;
  rename(from: string, to: string): Promise<boolean>;
  remove(name: string): Promise<void>;
  setDefault(name: string): Promise<void>;
  // ON/OFF di un solo profilo
  setProfileOn(name: string, on: boolean): Promise<void>;
  // final = modifica conclusa (si salva); false = trascinamento in corso (si applica soltanto)
  edit(name: string, patch: EditPatch, final: boolean): Promise<void>;
  addApps(name: string): Promise<void>;
  // collega un'app scelta dal catalogo (nome del file, es. "cs2.exe")
  addApp(name: string, exe: string): Promise<void>;
  // app installate con nome e icona, per il selettore
  appCatalog(): Promise<AppCatalog>;
  removeApp(name: string, app: string): Promise<void>;
  setAutoSwitch(on: boolean): Promise<void>;
  setBypass(on: boolean): Promise<void>;
  setLook(theme: ThemeName, wave: string): Promise<void>;
  setAutostart(on: boolean): Promise<void>;
  backendAction(id: 'link' | 'download'): Promise<void>;
  setParkDevice(id: string): Promise<void>;
  // l'uscita su cui vuoi sentire l'audio, scelta dentro MinimalEQ
  setOutput(id: string): Promise<void>;
  setupAction(id: SetupActionId): Promise<void>;
  saveProfile(name: string): Promise<void>;
  revertProfile(name: string): Promise<void>;
  // spettro: livelli 0-255 (= -90..0 dB) su bande logaritmiche da 20 Hz a 20 kHz
  onSpectrum(cb: (levels: Uint8Array) => void): () => void;
  setSpectrum(on: boolean): Promise<void>;
  setEqualLoudness(on: boolean): Promise<void>;
  setLoudness(on: boolean, level: number): Promise<void>;
  setTips(on: boolean): Promise<void>;
  setOverlay(on: boolean): Promise<void>;
  /** i tre tasti rapidi; rifiuta con il motivo se uno non si può usare */
  setKeys(panel: string, start: string, create: string, cancel: string, cycle: string): Promise<void>;
  /** con quale profilo della sua famiglia suona un'app */
  chooseForApp(exe: string, name: string): Promise<void>;
  /** overlay: una riga nel registro di MinimalEQ */
  overlayNote(msg: string): Promise<void>;
  /** sospende i tasti rapidi mentre se ne sceglie uno nuovo (true), poi li rimette (false) */
  pauseKeys(paused: boolean): Promise<void>;
  /** overlay: la pagina è pronta, la finestra si mostra */
  overlayReady(): Promise<void>;
  /** overlay: avvia l'analisi sull'app in primo piano che suona; restituisce quale */
  analysisStartForeground(): Promise<string>;
  onHotkey(cb: (action: HotkeyAction) => void): () => void;
  setNewEngine(on: boolean): Promise<void>;
  openLink(id: 'vb-cable'): Promise<void>;
  // analisi intelligente
  analysisApps(): Promise<string[]>;               // app che stanno suonando adesso
  analysisStart(exe: string): Promise<void>;
  analysisFinish(): Promise<void>;
  analysisStop(): Promise<void>;
  // crea il profilo, lo collega all'app e lo seleziona; restituisce il nome usato
  analysisCreate(name: string, bands: Band[], exe: string): Promise<string | null>;
  onAnalysis(cb: (m: AnalysisMsg) => void): () => void;
  // finestre di messaggio: il processo principale chiede, l'interfaccia risponde col bottone scelto
  onDialog(cb: (d: DialogRequest) => void): () => void;
  dialogReply(id: number, button: number): Promise<void>;
  // aggiornamenti: guarda se c'è una versione nuova, e installala quando te lo chiedono
  updateState(): Promise<UpdateState>;
  onUpdate(cb: (u: UpdateState) => void): () => void;
  updateCheck(): Promise<void>;
  updateInstall(): Promise<void>;
}
