// Contratto tra il processo nativo e l'interfaccia. Il ponte espone SOLO queste funzioni
// (window.meq), mai un canale generico: la pagina non può chiedere "esegui questo".
// I tipi dei dati nascono in Rust (meq-core/src/api.rs, src-tauri/src/update.rs) e arrivano
// qui generati da ts-rs in ./gen: `cargo test` li riscrive, non si modificano a mano.
import type { Band, ThemeName } from './model';
import type { EditPatch } from './gen/EditPatch';
import type { AnalysisMsg } from './gen/AnalysisMsg';
import type { AppCatalog } from './gen/AppCatalog';
import type { AppState } from './gen/AppState';
import type { DialogRequest } from './gen/DialogRequest';
import type { SetupActionId } from './gen/SetupActionId';
import type { UpdateState } from './gen/UpdateState';

export type { Action } from './gen/Action';
export type { ActionReply } from './gen/ActionReply';
export type { EditPatch } from './gen/EditPatch';
export type { AnalysisGoal } from './gen/AnalysisGoal';
export type { AnalysisMsg } from './gen/AnalysisMsg';
export type { AnalysisProposal } from './gen/AnalysisProposal';
export type { AppCatalog } from './gen/AppCatalog';
export type { AppCatalogEntry } from './gen/AppCatalogEntry';
export type { AppState } from './gen/AppState';
export type { AudioDevice } from './gen/AudioDevice';
export type { BackendKind } from './gen/BackendKind';
export type { BackendStatus } from './gen/BackendStatus';
export type { DialogRequest } from './gen/DialogRequest';
export type { PerAppState } from './gen/PerAppState';
export type { ProfileView } from './gen/ProfileView';
export type { SetupActionId } from './gen/SetupActionId';
export type { SetupState } from './gen/SetupState';
export type { SetupStep } from './gen/SetupStep';
export type { UpdatePhase } from './gen/UpdatePhase';
export type { UpdateState } from './gen/UpdateState';

/** tasti rapidi dell'overlay: mostra il pannello, avvia l'analisi, fermala e crea il profilo */
export type HotkeyAction = 'panel' | 'start' | 'create' | 'cancel' | 'cycle';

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
  // ON/OFF di un solo profilo
  setProfileOn(name: string, on: boolean): Promise<void>;
  // final = modifica conclusa (si salva); false = trascinamento in corso (si applica soltanto).
  // Restituisce il preamp del profilo ricalcolato dal motore
  edit(name: string, patch: EditPatch, final: boolean): Promise<number>;
  addApps(name: string): Promise<void>;
  // collega un'app scelta dal catalogo (nome del file, es. "cs2.exe")
  addApp(name: string, exe: string): Promise<void>;
  // app installate con nome e icona, per il selettore
  appCatalog(): Promise<AppCatalog>;
  removeApp(name: string, app: string): Promise<void>;
  setAutoSwitch(on: boolean): Promise<void>;
  setLook(theme: ThemeName, wave: string): Promise<void>;
  setAutostart(on: boolean): Promise<void>;
  backendAction(id: 'link' | 'download'): Promise<void>;
  // l'uscita su cui vuoi sentire l'audio, scelta dentro MinimalEQ
  setOutput(id: string): Promise<void>;
  unpinApp(app: string): Promise<void>;
  setupAction(id: SetupActionId): Promise<void>;
  saveProfile(name: string): Promise<void>;
  revertProfile(name: string): Promise<void>;
  // spettro: livelli 0-255 (= -90..0 dB) su bande logaritmiche da 20 Hz a 20 kHz
  onSpectrum(cb: (levels: Uint8Array) => void): () => void;
  setSpectrum(on: boolean): Promise<void>;
  // la sorpresa dopo un po' di musica (renderer/visitor.ts)
  visitorReady(): Promise<boolean>;
  visitorDance(on: boolean): Promise<void>;
  setEqualLoudness(on: boolean): Promise<void>;
  setLoudness(on: boolean, level: number): Promise<void>;
  setTips(on: boolean): Promise<void>;
  // il profilo che suona per tutto il PC al posto del predefinito (il predefinito = torna normale)
  setBaseProfile(name: string): Promise<void>;
  setAppName(exe: string, name: string): Promise<void>;
  setOverlay(on: boolean): Promise<void>;
  /** i tre tasti rapidi; rifiuta con il motivo se uno non si può usare */
  setKeys(panel: string, start: string, create: string, cancel: string, cycle: string, compare: string): Promise<void>;
  // confronto A/B: true finché tieni premuto, poi false
  setCompare(on: boolean): Promise<void>;
  // un file di testo con versione, stato, impostazioni e registro, da mandare quando c'è un problema
  exportDiagnostics(): Promise<void>;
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
  openLink(id: 'vb-cable' | 'autoeq' | 'donate' | 'review'): Promise<void>;
  // correzione delle cuffie scaricata da autoeq.app (il file lo sceglie il processo nativo)
  importHeadphones(): Promise<void>;
  // il file trascinato sul riquadro: nome e testo (letto dalla pagina)
  dropHeadphones(file: string, text: string): Promise<void>;
  setHeadphonesOn(on: boolean): Promise<void>;
  /** bassi e acuti personali sopra la correzione delle cuffie (dB, ±3) */
  setHeadphonesTone(bass: number, treble: number): Promise<void>;
  removeHeadphones(): Promise<void>;
  /** crossfeed per le cuffie */
  setCrossfeed(on: boolean): Promise<void>;
  /** cuffie (correzione e crossfeed) solo sull'uscita che suona adesso, o su tutte */
  setHeadphonesOnlyHere(on: boolean): Promise<void>;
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
