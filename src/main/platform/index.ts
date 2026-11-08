// Sceglie l'implementazione del sistema operativo in uso. Il modulo viene caricato solo quando
// serve (import dinamico), come consiglia la guida Performance di Electron.
import { IS_PRO } from '../../shared/edition';
import type { Platform } from './types';

async function load(): Promise<Platform> {
  switch (process.platform) {
    case 'win32': return (await import('./windows')).createWindowsPlatform();
    case 'linux': return (await import('./linux')).createLinuxPlatform();
    default: return (await import('./mac')).createMacPlatform();
  }
}

export async function loadPlatform(): Promise<Platform> {
  const p = await load();
  // Lite: niente EQ per app, Analisi intelligente e spettro. Senza queste parti il resto dell'app
  // si comporta come su un sistema che non le supporta (interruttori e bottoni nascosti).
  if (!IS_PRO) {
    delete p.perApp;
    delete p.analysis;
    delete p.spectrum;
  }
  return p;
}
