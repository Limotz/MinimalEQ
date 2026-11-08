// Build di MinimalEQ con esbuild: un bundle per processo (main, preload, renderer).
// Un unico file per processo = avvio più veloce (meno require da disco), come consiglia la guida
// "Performance" di Electron. Con --prod il codice viene minificato e senza sourcemap.
import { build } from 'esbuild';
import { spawnSync } from 'node:child_process';
import { cp, mkdir, rm } from 'node:fs/promises';
import { existsSync } from 'node:fs';

const prod = process.argv.includes('--prod');
// edizione: --lite = solo le funzioni di base; senza niente (o --pro) = tutto
const edition = process.argv.includes('--lite') ? 'lite' : 'pro';
console.log(`MinimalEQ ${edition === 'pro' ? 'Pro' : 'Lite'}`);
const common = {
  bundle: true,
  minify: prod,
  sourcemap: prod ? false : 'linked',
  legalComments: 'none',
  logLevel: 'info',
  define: { 'process.env.NODE_ENV': JSON.stringify(prod ? 'production' : 'development'), __EDITION__: JSON.stringify(edition) },
};

// Helper nativo di Windows: senza di lui niente cambio automatico, EQ per app, spettro, analisi
// e configurazione guidata. Va compilato SEMPRE prima del pacchetto, altrimenti electron-builder
// salta in silenzio la voce extraResources e l'app installata resta senza motore.
function buildHelper() {
  if (process.platform !== 'win32') return;
  const r = spawnSync('powershell.exe',
    ['-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', 'native/windows/build.ps1'],
    { stdio: 'inherit' });
  if (r.status !== 0 || !existsSync('native/windows/bin/MinimalEQHelper.exe')) {
    throw new Error('MinimalEQHelper.exe non compilato: il pacchetto sarebbe inutilizzabile');
  }
}

buildHelper();

await rm('dist', { recursive: true, force: true });
await mkdir('dist/renderer', { recursive: true });

await Promise.all([
  // Processo principale: Node, CommonJS; "electron" resta esterno (lo fornisce il runtime)
  build({ ...common, entryPoints: ['src/main/main.ts'], outfile: 'dist/main/main.js', platform: 'node', format: 'cjs', target: 'node22', external: ['electron'] }),
  // Preload in sandbox: può usare solo "electron" (contextBridge/ipcRenderer), quindi CommonJS e tutto incluso
  build({ ...common, entryPoints: ['src/preload/preload.ts'], outfile: 'dist/preload/preload.js', platform: 'node', format: 'cjs', target: 'node22', external: ['electron'] }),
  // Interfaccia: codice da browser, nessun accesso a Node
  build({ ...common, entryPoints: ['src/renderer/app.ts'], outfile: 'dist/renderer/app.js', platform: 'browser', format: 'esm', target: 'chrome130' }),
  // i font restano file a parte (fonts/*.woff2), copiati qui sotto: il CSS li indica per nome
  build({ ...common, entryPoints: ['src/renderer/styles.css'], outfile: 'dist/renderer/styles.css', loader: { '.css': 'css' }, external: ['fonts/*'] }),
]);
await cp('src/renderer/index.html', 'dist/renderer/index.html');
await cp('src/renderer/fonts', 'dist/renderer/fonts', { recursive: true, filter: f => !f.endsWith('.txt') || f.endsWith('OFL.txt') });
