// Preload (in sandbox): espone alla pagina solo le funzioni di MinimalEQ, una per azione.
// ipcRenderer non viene mai dato alla pagina (guida Sicurezza, punto 20).
import { contextBridge, ipcRenderer, type IpcRendererEvent } from 'electron';
import { CH, type AnalysisMsg, type AppState, type DialogRequest, type MeqApi } from '../shared/api';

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
  exportProfile: name => call(CH.exportProfile, name),
  importProfiles: () => call(CH.importProfiles),
  rename: (from, to) => call(CH.rename, from, to),
  remove: name => call(CH.remove, name),
  setDefault: name => call(CH.setDefault, name),
  setProfileOn: (name, on) => call(CH.setProfileOn, name, on),
  edit: (name, patch, final) => call(CH.edit, name, patch, final),
  addApps: name => call(CH.addApps, name),
  addApp: (name, exe) => call(CH.addApp, name, exe),
  appCatalog: () => call(CH.appCatalog),
  removeApp: (name, app) => call(CH.removeApp, name, app),
  setAutoSwitch: on => call(CH.setAutoSwitch, on),
  setBypass: on => call(CH.setBypass, on),
  setLook: (theme, wave) => call(CH.setLook, theme, wave),
  setAutostart: on => call(CH.setAutostart, on),
  backendAction: id => call(CH.backendAction, id),
  setPerApp: on => call(CH.setPerApp, on),
  setParkDevice: id => call(CH.setParkDevice, id),
  setupAction: id => call(CH.setupAction, id),
  saveProfile: name => call(CH.saveProfile, name),
  revertProfile: name => call(CH.revertProfile, name),
  onSpectrum: cb => {
    const listener = (_e: IpcRendererEvent, levels: Uint8Array) => cb(levels);
    ipcRenderer.on(CH.spectrum, listener);
    return () => { ipcRenderer.removeListener(CH.spectrum, listener); };
  },
  setSpectrum: on => call(CH.setSpectrum, on),
  setNewEngine: on => call(CH.setNewEngine, on),
  openLink: id => call(CH.openLink, id),
  analysisApps: () => call(CH.analysisApps),
  analysisStart: exe => call(CH.analysisStart, exe),
  analysisFinish: () => call(CH.analysisFinish),
  analysisStop: () => call(CH.analysisStop),
  analysisCreate: (name, bands, exe) => call(CH.analysisCreate, name, bands, exe),
  onAnalysis: cb => {
    const listener = (_e: IpcRendererEvent, m: AnalysisMsg) => cb(m);
    ipcRenderer.on(CH.analysis, listener);
    return () => { ipcRenderer.removeListener(CH.analysis, listener); };
  },
  onDialog: cb => {
    const listener = (_e: IpcRendererEvent, d: DialogRequest) => cb(d);
    ipcRenderer.on(CH.dialog, listener);
    return () => { ipcRenderer.removeListener(CH.dialog, listener); };
  },
  dialogReply: (id, button) => call(CH.dialogReply, id, button),
};

contextBridge.exposeInMainWorld('meq', Object.freeze(api));
