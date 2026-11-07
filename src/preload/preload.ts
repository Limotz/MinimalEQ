// Preload (in sandbox): espone alla pagina solo le funzioni di MinimalEQ, una per azione.
// ipcRenderer non viene mai dato alla pagina (guida Sicurezza, punto 20).
import { contextBridge, ipcRenderer, type IpcRendererEvent } from 'electron';
import { CH, type AppState, type MeqApi } from '../shared/api';

const call = <T>(channel: string, ...args: unknown[]) => ipcRenderer.invoke(channel, ...args) as Promise<T>;

const api: MeqApi = {
  getState: () => call(CH.getState),
  onState: cb => {
    // la pagina riceve solo lo stato, non l'evento IPC (che darebbe accesso al mittente)
    const listener = (_e: IpcRendererEvent, s: AppState) => cb(s);
    ipcRenderer.on(CH.state, listener);
    return () => { ipcRenderer.removeListener(CH.state, listener); };
  },
  select: name => call(CH.select, name),
  create: () => call(CH.create),
  duplicate: name => call(CH.duplicate, name),
  rename: (from, to) => call(CH.rename, from, to),
  remove: name => call(CH.remove, name),
  setDefault: name => call(CH.setDefault, name),
  edit: (name, patch, final) => call(CH.edit, name, patch, final),
  addApps: name => call(CH.addApps, name),
  removeApp: (name, app) => call(CH.removeApp, name, app),
  setAutoSwitch: on => call(CH.setAutoSwitch, on),
  setBypass: on => call(CH.setBypass, on),
  setLook: (theme, wave) => call(CH.setLook, theme, wave),
  setAutostart: on => call(CH.setAutostart, on),
  backendAction: id => call(CH.backendAction, id),
  setPerApp: on => call(CH.setPerApp, on),
  setParkDevice: id => call(CH.setParkDevice, id),
  setupAction: id => call(CH.setupAction, id),
  openLink: id => call(CH.openLink, id),
};

contextBridge.exposeInMainWorld('meq', Object.freeze(api));
