// macOS: l'interfaccia e i profili funzionano; l'audio non è ancora collegato.
// Su Mac non esiste un equalizzatore di sistema come Equalizer APO o PipeWire: servirà un driver
// audio virtuale (es. BlackHole) o un'estensione Audio Server Plug-in. Il resto è già pronto.
import { app } from 'electron';
import type { Platform } from './types';

export function createMacPlatform(): Platform {
  return {
    backend: {
      downloadUrl: null,
      async status() {
        return {
          kind: 'unsupported',
          message: 'Su questo sistema l\'equalizzazione non è ancora disponibile: i profili vengono salvati.',
          action: null,
        };
      },
      async apply() { /* in arrivo */ },
      async link() { return false; },
      async dispose() { /* niente da chiudere */ },
    },
    monitor: {
      start() { /* il cambio automatico non ha ancora dati su questo sistema */ },
      watch() { /* idem */ },
      dispose() { /* idem */ },
    },
    autostart: {
      async get() { return app.getLoginItemSettings().openAtLogin; },
      async set(on) { app.setLoginItemSettings({ openAtLogin: on }); },
    },
    appFilters: [{ name: 'App', extensions: ['app'] }],
    appHint: 'app',
  };
}
