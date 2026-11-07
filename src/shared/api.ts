// Contratto tra processo principale e interfaccia. Il preload espone SOLO queste funzioni
// (window.meq), mai ipcRenderer: la guida Sicurezza di Electron (punto 20) lo richiede.
import type { Band, Settings, ThemeName } from './model';

export const CH = {
  getState: 'meq:get-state',
  state: 'meq:state',          // main -> interfaccia
  select: 'meq:select',
  create: 'meq:create',
  duplicate: 'meq:duplicate',
  rename: 'meq:rename',
  remove: 'meq:remove',
  setDefault: 'meq:set-default',
  edit: 'meq:edit',
  addApps: 'meq:add-apps',
  removeApp: 'meq:remove-app',
  setAutoSwitch: 'meq:set-auto-switch',
  setBypass: 'meq:set-bypass',
  setLook: 'meq:set-look',
  setAutostart: 'meq:set-autostart',
  backendAction: 'meq:backend-action',
  setPerApp: 'meq:set-per-app',
  setParkDevice: 'meq:set-park-device',
  setupAction: 'meq:setup-action',
  openLink: 'meq:open-link',
} as const;

// ---------- configurazione guidata ----------

export type SetupActionId = 'install-apo' | 'link' | 'select-device' | 'restart' | 'install-cable';
export type SetupStepState = 'done' | 'todo' | 'busy' | 'error' | 'waiting';

export interface SetupStep {
  id: 'apo' | 'device' | 'restart' | 'cable';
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

export interface AudioDevice { id: string; name: string; default: boolean }

export interface PerAppState {
  supported: boolean;
  devices: AudioDevice[];       // uscite audio attive
  running: boolean;
  latencyMs: number | null;
  error: string | null;
  apps: Array<{ app: string; channel: string }>; // app che passano dal motore adesso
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
  rename(from: string, to: string): Promise<boolean>;
  remove(name: string): Promise<void>;
  setDefault(name: string): Promise<void>;
  // final = modifica conclusa (si salva); false = trascinamento in corso (si applica soltanto)
  edit(name: string, patch: EditPatch, final: boolean): Promise<void>;
  addApps(name: string): Promise<void>;
  removeApp(name: string, app: string): Promise<void>;
  setAutoSwitch(on: boolean): Promise<void>;
  setBypass(on: boolean): Promise<void>;
  setLook(theme: ThemeName, wave: string): Promise<void>;
  setAutostart(on: boolean): Promise<void>;
  backendAction(id: 'link' | 'download'): Promise<void>;
  setPerApp(on: boolean): Promise<void>;
  setParkDevice(id: string): Promise<void>;
  setupAction(id: SetupActionId): Promise<void>;
  openLink(id: 'vb-cable' | 'apo'): Promise<void>;
}
