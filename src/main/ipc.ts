// Gestori IPC. Ogni canale: (1) controlla che il messaggio arrivi dalla nostra pagina,
// (2) valida tipi e valori degli argomenti, (3) chiama il motore. Nessun canale generico
// tipo "esegui questo" o "leggi questo file": solo azioni precise.
import { dialog, ipcMain, type BrowserWindow, type IpcMainInvokeEvent } from 'electron';
import { CH, type AppState, type EditPatch, type SetupActionId } from '../shared/api';
import { cleanApp, cleanBands, cleanName, cleanPreamp, LIMITS, WAVES } from '../shared/model';
import type { Engine } from './engine';
import type { Platform } from './platform/types';
import type { SetupManager } from './setup';
import { openExternalSafe, trustedSender } from './security';

interface Deps {
  engine: Engine;
  setup: SetupManager;
  platform: Platform;
  getWindow: () => BrowserWindow | null;
  state: () => AppState;
  onLook: () => void;
}

class BadInput extends Error {}

const str = (v: unknown): string => {
  if (typeof v !== 'string' || v.length > 300) throw new BadInput('stringa non valida');
  return v;
};
const bool = (v: unknown): boolean => {
  if (typeof v !== 'boolean') throw new BadInput('booleano non valido');
  return v;
};

export function registerIpc(d: Deps): void {
  const { engine } = d;
  const wc = () => { const w = d.getWindow(); return w && !w.isDestroyed() ? w.webContents : null; };

  const handle = <A extends unknown[], R>(channel: string, fn: (...args: A) => R | Promise<R>) => {
    ipcMain.handle(channel, async (e: IpcMainInvokeEvent, ...args: unknown[]) => {
      if (!trustedSender(e, wc)) throw new Error('mittente non autorizzato');
      return fn(...(args as A));
    });
  };

  const box = async (message: string, type: 'info' | 'warning' | 'question' = 'info', buttons = ['OK']) => {
    const w = d.getWindow();
    const opts = { message, type, buttons, title: 'MinimalEQ', defaultId: 0, cancelId: buttons.length - 1, noLink: true };
    return (w ? await dialog.showMessageBox(w, opts) : await dialog.showMessageBox(opts)).response;
  };

  handle(CH.getState, () => d.state());

  handle(CH.select, (name: unknown) => engine.select(str(name)));
  handle(CH.create, () => engine.create());
  handle(CH.duplicate, (name: unknown) => engine.duplicate(str(name)));
  handle(CH.setDefault, (name: unknown) => engine.setDefault(str(name)));

  handle(CH.rename, async (from: unknown, to: unknown) => {
    const n = cleanName(to);
    if (!n) return false;
    const r = engine.rename(str(from), n);
    if (r === 'exists') { await box(`Esiste già un profilo chiamato "${n}".`); return false; }
    return r === 'ok';
  });

  handle(CH.remove, async (name: unknown) => {
    const n = str(name);
    if (!engine.canRemove(n)) return; // il predefinito non si elimina (l'interfaccia non lo propone)
    const answer = await box(`Eliminare il profilo "${n}"?`, 'question', ['Elimina', 'Annulla']);
    if (answer === 0) engine.remove(n);
  });

  handle(CH.edit, (name: unknown, patch: unknown, final: unknown) => {
    if (typeof patch !== 'object' || patch === null) throw new BadInput('modifica non valida');
    const raw = patch as Record<string, unknown>;
    const clean: EditPatch = {};
    if (raw.bands !== undefined) {
      const b = cleanBands(raw.bands);
      if (!b) throw new BadInput('bande non valide');
      clean.bands = b;
    }
    if (raw.preamp !== undefined) {
      const p = cleanPreamp(raw.preamp);
      if (p === null) throw new BadInput('preamp non valido');
      clean.preamp = p;
    }
    if (raw.autoPreamp !== undefined) clean.autoPreamp = bool(raw.autoPreamp);
    engine.edit(str(name), clean, bool(final));
  });

  // La finestra di scelta del file la apre il processo principale: la pagina riceve solo il risultato
  handle(CH.addApps, async (name: unknown) => {
    const n = str(name);
    const w = d.getWindow();
    const opts: Electron.OpenDialogOptions = {
      title: `Scegli il gioco o l'app da collegare a "${n}"`,
      properties: ['openFile', 'multiSelections'],
      filters: d.platform.appFilters,
    };
    const r = w ? await dialog.showOpenDialog(w, opts) : await dialog.showOpenDialog(opts);
    if (r.canceled) return;
    for (const file of r.filePaths.slice(0, LIMITS.maxApps)) {
      const app = cleanApp(file);
      if (!app) continue;
      const movedFrom = engine.addApp(n, app);
      if (movedFrom) await box(`${app} era collegata al profilo "${movedFrom}": ora è collegata a "${n}".`);
    }
  });

  // app scelta dal selettore: non è un percorso, è il nome del file che i profili usano
  handle(CH.addApp, async (name: unknown, exe: unknown) => {
    const n = str(name);
    const a = cleanApp(exe);
    if (!a) throw new BadInput('app non valida');
    const movedFrom = engine.addApp(n, a);
    if (movedFrom) await box(`${a} era collegata al profilo "${movedFrom}": ora è collegata a "${n}".`);
  });

  handle(CH.appCatalog, async () => {
    const c = d.platform.catalog;
    if (!c) return { supported: false, apps: [], error: null };
    return c.list();
  });

  handle(CH.removeApp, (name: unknown, app: unknown) => {
    const a = cleanApp(app);
    if (a) engine.removeApp(str(name), a);
  });

  handle(CH.saveProfile, (name: unknown) => engine.saveProfile(str(name)));
  handle(CH.revertProfile, (name: unknown) => engine.revertProfile(str(name)));
  handle(CH.setSpectrum, (on: unknown) => engine.setSpectrum(bool(on)));

  handle(CH.setAutoSwitch, (on: unknown) => engine.setAutoSwitch(bool(on)));
  handle(CH.setBypass, (on: unknown) => engine.setBypass(bool(on)));

  handle(CH.setLook, (theme: unknown, wave: unknown) => {
    const t = str(theme);
    const w = str(wave);
    if (!['dark', 'light', 'oled'].includes(t) || !WAVES.some(x => x.name === w)) throw new BadInput('tema non valido');
    engine.setLook(t === 'light', t === 'oled', w);
    d.onLook();
  });

  handle(CH.setPerApp, (on: unknown) => {
    const v = bool(on);
    engine.setPerApp(v);
    // senza VB-CABLE si mostra la configurazione con il passo per installarlo
    if (v && d.platform.setup && !d.setup.hasCable) d.setup.requestOpen();
  });

  // 'install-all' la decide l'app al primo avvio, non la pagina
  const SETUP_ACTIONS: readonly SetupActionId[] = ['install-apo', 'link', 'select-device', 'restart', 'install-cable'];
  handle(CH.setupAction, async (id: unknown) => {
    const a = str(id) as SetupActionId;
    if (!SETUP_ACTIONS.includes(a)) throw new BadInput('azione non valida');
    if (a === 'restart') {
      const answer = await box('Riavviare il PC adesso?\n\nSalva prima il lavoro aperto nelle altre app.', 'question', ['Riavvia', 'Annulla']);
      if (answer !== 0) return;
    }
    await d.setup.run(a);
    engine.evaluate(true); // scrive subito il profilo attivo (anche nel file appena collegato)
    await engine.refreshBackend();
  });

  handle(CH.openLink, (id: unknown) => {
    const v = str(id);
    if (v === 'vb-cable') openExternalSafe('https://vb-audio.com/Cable/');
    else if (v === 'apo') openExternalSafe('https://sourceforge.net/projects/equalizerapo/');
  });

  // ---------- analisi intelligente ----------
  // si può ascoltare solo un'app che sta suonando adesso (nessun processo a scelta della pagina)
  const an = d.platform.analysis;
  handle(CH.analysisApps, () => (an ? engine.playingApps : []));
  handle(CH.analysisStart, (exe: unknown) => {
    const a = cleanApp(exe);
    if (!an || !a || !engine.playingApps.includes(a)) throw new BadInput('app non valida');
    an.start(a);
  });
  handle(CH.analysisFinish, () => an?.finish());
  handle(CH.analysisStop, () => an?.stop());
  handle(CH.analysisCreate, (name: unknown, bands: unknown, exe: unknown) => {
    const n = cleanName(name);
    const b = cleanBands(bands);
    const a = cleanApp(exe);
    if (!n || !b || !a) throw new BadInput('profilo non valido');
    return engine.createFromAnalysis(n, b, a);
  });

  handle(CH.setParkDevice, (id: unknown) => {
    const v = str(id);
    // solo un'uscita che esiste davvero e non è quella predefinita
    const dev = engine.perApp.devices.find(d => d.id === v);
    if (!dev || dev.default) throw new BadInput('uscita non valida');
    engine.setParkDevice(v);
  });

  handle(CH.setAutostart, async (on: unknown) => {
    const v = bool(on);
    try {
      await d.platform.autostart.set(v);
      engine.autostart = await d.platform.autostart.get();
    } catch { /* lasciato com'era */ }
    engine.emit('change');
  });

  handle(CH.backendAction, async (id: unknown) => {
    const action = str(id);
    if (action === 'download') {
      if (d.platform.backend.downloadUrl) openExternalSafe(d.platform.backend.downloadUrl);
      return;
    }
    if (action !== 'link') return;
    const ok = await d.platform.backend.link();
    engine.evaluate(true); // scrive subito il profilo attivo nel file appena collegato
    await engine.refreshBackend();
    if (ok) await box('Collegato!\n\nSe l\'audio non cambia, apri il Configurator di Equalizer APO, verifica che sia spuntato il dispositivo audio che usi (cuffie, DAC o scheda audio) e riavvia il PC.');
    else await box('Collegamento non riuscito: servono i permessi di amministratore e la richiesta è stata annullata.', 'warning');
  });
}
