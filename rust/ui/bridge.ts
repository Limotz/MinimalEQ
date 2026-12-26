// Ponte tra l'interfaccia e il processo nativo: espone esattamente `window.meq`, il contratto
// descritto in `shared/api.ts`, sopra i comandi di Tauri. La pagina non sa che c'è Tauri sotto:
// chiama funzioni con un nome, e nient'altro.
//
// Le azioni sul motore passano tutte dal comando `dispatch`, con un'azione dell'elenco chiuso
// `Action` (generato da meq-core): il motore la valida. Gli altri comandi sono quelli che hanno
// bisogno della shell (finestre di scelta file e di conferma, tasti rapidi, aggiornamenti…).
import type {
  Action, ActionReply, AnalysisMsg, AppCatalog, AppState, DialogRequest, HotkeyAction, MeqApi, SetupActionId, UpdateState,
} from './shared/api';

type Payload = Record<string, unknown>;

interface TauriGlobal {
  core: { invoke(cmd: string, args?: Payload): Promise<unknown> };
  event: {
    listen(event: string, cb: (e: { payload: unknown }) => void): Promise<() => void>;
  };
}

const T = (window as unknown as { __TAURI__: TauriGlobal }).__TAURI__;

const call = <T>(cmd: string, args?: Payload): Promise<T> => T.core.invoke(cmd, args) as Promise<T>;

/** un'azione sul motore; la risposta diretta (preamp, nome creato) quando c'è */
const act = <R extends ActionReply = null>(action: Action): Promise<R> => call<R>('dispatch', { action });
const done = (p: Promise<unknown>): Promise<void> => p.then(() => undefined);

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
  select: name => done(act({ type: 'select', name })),
  create: () => act<string>({ type: 'create' }),
  duplicate: name => done(act({ type: 'duplicate', name })),
  exportProfile: name => call('export_profile', { name }),
  importProfiles: () => call('import_profiles'),
  rename: (from, to) => call<boolean>('rename', { from, to }),
  remove: name => call('remove', { name }),
  setProfileOn: (name, on) => done(act({ type: 'setProfileOn', name, on })),
  // final = modifica conclusa (si salva); false = trascinamento in corso (si applica soltanto)
  edit: (name, patch, finalEdit) => act<number>({ type: 'edit', name, patch, finalEdit }),
  addApps: name => call('add_apps', { name }),
  addApp: (name, exe) => done(act({ type: 'addApp', name, exe })),
  appCatalog: () => call<AppCatalog>('app_catalog'),
  removeApp: (name, app) => done(act({ type: 'removeApp', name, app })),
  setAutoSwitch: on => done(act({ type: 'setAutoSwitch', on })),
  setLook: (theme, wave) => done(act({ type: 'setLook', theme, wave })),
  setAutostart: on_ => call('set_autostart', { on: on_ }),
  backendAction: id => call('backend_action', { id }),
  setOutput: id => done(act({ type: 'setOutput', id })),
  unpinApp: app => done(act({ type: 'unpinApp', app })),
  setupAction: (id: SetupActionId) => call('setup_action', { id }),
  saveProfile: name => done(act({ type: 'saveProfile', name })),
  revertProfile: name => done(act({ type: 'revertProfile', name })),
  // lo spettro arriva come array di byte: l'interfaccia vuole una Uint8Array
  onSpectrum: cb => on<number[]>('meq:spectrum', levels => cb(new Uint8Array(levels))),
  visitorReady: () => call<boolean>('visitor_ready'),
  visitorDance: on => call('visitor_dance', { on }),
  setSpectrum: on => done(act({ type: 'setSpectrum', on })),
  setEqualLoudness: on => done(act({ type: 'setEqualLoudness', on })),
  setLoudness: (on, level) => done(act({ type: 'setLoudness', on, level })),
  setTips: on => done(act({ type: 'setTips', on })),
  setBaseProfile: name => done(act({ type: 'setBaseProfile', name })),
  setAppName: (exe, name) => done(act({ type: 'setAppName', exe, name })),
  setOverlay: on => done(act({ type: 'setOverlay', on })),
  setKeys: (panel, start, create, cancel, cycle, compare) => call('set_keys', { panel, start, create, cancel, cycle, compare }),
  setCompare: on => done(act({ type: 'setCompare', on })),
  exportDiagnostics: () => call('export_diagnostics'),
  importHeadphones: () => call('import_headphones'),
  dropHeadphones: (file, text) => call('drop_headphones', { file, text }),
  setHeadphonesOn: on => done(act({ type: 'setHeadphonesOn', on })),
  setHeadphonesTone: (bass, treble) => done(act({ type: 'setHeadphonesTone', bass, treble })),
  removeHeadphones: () => done(act({ type: 'removeHeadphones' })),
  setCrossfeed: on => done(act({ type: 'setCrossfeed', on })),
  setHeadphonesOnlyHere: on => done(act({ type: 'setHeadphonesOnlyHere', on })),
  chooseForApp: (exe, name) => done(act({ type: 'chooseForApp', exe, name })),
  overlayNote: msg => call('overlay_note', { msg }),
  pauseKeys: paused => call('pause_keys', { paused }),
  overlayReady: () => call('overlay_ready'),
  analysisStartForeground: () => call<string>('analysis_start_foreground'),
  onHotkey: cb => on<HotkeyAction>('meq:hotkey', cb),
  openLink: id => call('open_link', { id }),
  analysisApps: () => call<string[]>('analysis_apps'),
  analysisStart: exe => call('analysis_start', { exe }),
  analysisFinish: () => call('analysis_finish'),
  analysisStop: () => call('analysis_stop'),
  analysisCreate: (name, bands, exe) => act<string>({ type: 'analysisCreate', name, bands, exe }),
  onAnalysis: cb => on<AnalysisMsg>('meq:analysis', cb),
  onDialog: cb => on<DialogRequest>('meq:dialog', cb),
  dialogReply: (id, button) => call('dialog_reply', { id, button }),
  updateState: () => call<UpdateState>('update_state'),
  onUpdate: cb => on<UpdateState>('meq:update', cb),
  updateCheck: () => call('update_check'),
  updateInstall: () => call('update_install'),
};

(window as unknown as { meq: MeqApi }).meq = Object.freeze(api);

// ---------- barra del titolo disegnata dall'app ----------
// La finestra non ha le decorazioni di sistema: riduci, ingrandisci e chiudi li mette qui
// l'interfaccia (lo stile sta in `window.css`, generato da `build.mjs`).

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
  // prima di andarsene.
  window.addEventListener('pagehide', () => void call('analysis_stop'));
  // la finestra si apre col colore del tema solo quando la pagina ha qualcosa da mostrare
  requestAnimationFrame(() => requestAnimationFrame(() => void call('ui_ready')));
}

if (document.readyState === 'loading') {
  document.addEventListener('DOMContentLoaded', start, { once: true });
} else {
  start();
}
