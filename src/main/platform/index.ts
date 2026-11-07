// Sceglie l'implementazione del sistema operativo in uso. Il modulo viene caricato solo quando
// serve (import dinamico), come consiglia la guida Performance di Electron.
import type { Platform } from './types';

export async function loadPlatform(): Promise<Platform> {
  switch (process.platform) {
    case 'win32': return (await import('./windows')).createWindowsPlatform();
    case 'linux': return (await import('./linux')).createLinuxPlatform();
    default: return (await import('./mac')).createMacPlatform();
  }
}
