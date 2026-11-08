// Ponte tra l'interfaccia e il processo nativo: espone esattamente `window.meq`, lo stesso
// contratto del preload di Electron (`src/shared/api.ts`), ma sopra i comandi di Tauri.
// Così l'interfaccia (HTML, CSS, TypeScript) resta quella di prima, riga per riga.
import type {
  AnalysisMsg, AppCatalog, AppState, DialogRequest, MeqApi, SetupActionId,
} from '../../src/shared/api';
import type { Band, ThemeName } from '../../src/shared/model';

type Payload = Record<string, unknown>;

interface TauriGlobal {
  core: { invoke(cmd: string, args?: Payload): Promise<unknown> };
  event: {
    listen(event: string, cb: (e: { payload: unknown }) => void): Promise<() => void>;
  };
}

const T = (window as unknown as { __TAURI__: TauriGlobal }).__TAURI__;

const call = <T>(cmd: string, args?: Payload): Promise<T> => T.core.invoke(cmd, args) as Promise<T>;

// Gli eventi di Tauri si registrano in modo asincrono: chi smonta subito non deve restare appeso.
const on = <T>(event: string, cb: (payload: T) => void): (() => void) => {
  let off: (() => void) | null = null;
  let dropped = false;
  void T.event.listen(event, e => cb(e.payload as T)).then(u => {
    if (dropped) u();
    else off = u;
  });
  return () => {
    dropped = true;
    if (off) off();
  };
};

const api: MeqApi = {
  getState: () => call<AppState>('get_state'),
  onState: cb => on<AppState>('meq:state', cb),
  select: name => call('select', { name }),
  create: () => call<string>('create'),
  duplicate: name => call('duplicate', { name }),
  exportProfile: name => call('export_profile', { name }),
  importProfiles: () => call('import_profiles'),
  rename: (from, to) => call<boolean>('rename', { from, to }),
  remove: name => call('remove', { name }),
  setDefault: name => call('set_default', { name }),
  setProfileOn: (name, on_) => call('set_profile_on', { name, on: on_ }),
  // final = modifica conclusa (si salva); false = trascinamento in corso (si applica soltanto)
  edit: (name, patch, final) => call('edit', { name, patch, finalEdit: final }),
  addApps: name => call('add_apps', { name }),
  addApp: (name, exe) => call('add_app', { name, exe }),
  appCatalog: () => call<AppCatalog>('app_catalog'),
  removeApp: (name, app) => call('remove_app', { name, app }),
  setAutoSwitch: on_ => call('set_auto_switch', { on: on_ }),
  setBypass: on_ => call('set_bypass', { on: on_ }),
  setLook: (theme: ThemeName, wave: string) => call('set_look', { theme, wave }),
  setAutostart: on_ => call('set_autostart', { on: on_ }),
  backendAction: id => call('backend_action', { id }),
  setPerApp: on_ => call('set_per_app', { on: on_ }),
  setParkDevice: id => call('set_park_device', { id }),
  setupAction: (id: SetupActionId) => call('setup_action', { id }),
  saveProfile: name => call('save_profile', { name }),
  revertProfile: name => call('revert_profile', { name }),
  // lo spettro arriva come array di byte: l'interfaccia vuole una Uint8Array
  onSpectrum: cb => on<number[]>('meq:spectrum', levels => cb(new Uint8Array(levels))),
  setSpectrum: on_ => call('set_spectrum', { on: on_ }),
  setNewEngine: on_ => call('set_new_engine', { on: on_ }),
  openLink: id => call('open_link', { id }),
  analysisApps: () => call<string[]>('analysis_apps'),
  analysisStart: exe => call('analysis_start', { exe }),
  analysisFinish: () => call('analysis_finish'),
  analysisStop: () => call('analysis_stop'),
  analysisCreate: (name, bands: Band[], exe) => call<string | null>('analysis_create', { name, bands, exe }),
  onAnalysis: cb => on<AnalysisMsg>('meq:analysis', cb),
  onDialog: cb => on<DialogRequest>('meq:dialog', cb),
  dialogReply: (id, button) => call('dialog_reply', { id, button }),
};

(window as unknown as { meq: MeqApi }).meq = Object.freeze(api);

// ---------- barra del titolo disegnata dall'app ----------
// Senza decorazioni di sistema i tre pulsanti li mette l'interfaccia, come in Electron
// (dove li disegnava `titleBarOverlay`).

function addWindowButtons(): void {
  const bar = document.querySelector('.titlebar');
  if (!bar || bar.querySelector('.winbtns')) return;
  const box = document.createElement('div');
  box.className = 'winbtns';
  const shapes: Array<[string, string, string]> = [
    ['minimize', 'Riduci a icona', 'M3 8h10'],
    ['maximize', 'Ingrandisci', 'M3.5 3.5h9v9h-9z'],
    ['close', 'Chiudi', 'M3.5 3.5l9 9M12.5 3.5l-9 9'],
  ];
  for (const [id, label, d] of shapes) {
    const b = document.createElement('button');
    b.className = 'winbtn ' + id;
    b.type = 'button';
    b.title = label;
    b.setAttribute('aria-label', label);
    b.innerHTML = `<svg viewBox="0 0 16 16" aria-hidden="true"><path d="${d}"/></svg>`;
    b.addEventListener('click', () => void call('window_action', { id }));
    box.appendChild(b);
  }
  bar.appendChild(box);
}

function start(): void {
  addWindowButtons();
  // Ricaricando la pagina l'analisi in corso resterebbe senza nessuno che la guarda: la si ferma
  // prima di andarsene (in Electron lo faceva il processo principale, su `did-start-navigation`).
  window.addEventListener('pagehide', () => void call('analysis_stop'));
  // la finestra si apre col colore del tema solo quando la pagina ha qualcosa da mostrare
  requestAnimationFrame(() => requestAnimationFrame(() => void call('ui_ready')));
}

if (document.readyState === 'loading') {
  document.addEventListener('DOMContentLoaded', start, { once: true });
} else {
  start();
}
