// Compila il programma di supporto nativo MinimalEQHelper.exe (C#, ../../native/windows).
//
// Senza di lui restano fuori uso cambio automatico, EQ per app, spettro, analisi intelligente e
// configurazione guidata: come nella versione Electron, va compilato SEMPRE prima del pacchetto,
// altrimenti l'app installata resta senza motore.
//
// Si ricompila solo quando serve: se l'eseguibile è più recente di tutti i sorgenti, si salta.
import { spawnSync } from 'node:child_process';
import { existsSync, readdirSync, statSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const here = path.dirname(fileURLToPath(import.meta.url));
const repo = path.resolve(here, '..', '..');
const srcDir = path.join(repo, 'native', 'windows');
const exe = path.join(srcDir, 'bin', 'MinimalEQHelper.exe');

/** @returns {number} il momento dell'ultima modifica, 0 se il file non c'è */
const mtime = f => (existsSync(f) ? statSync(f).mtimeMs : 0);

/**
 * @param {{ force?: boolean }} [opts]
 * @returns {string} il percorso dell'eseguibile
 */
export function buildHelper(opts = {}) {
  if (process.platform !== 'win32') {
    console.log('helper: solo su Windows, salto');
    return exe;
  }
  const sources = readdirSync(srcDir)
    .filter(f => f.endsWith('.cs') || f === 'helper.ico')
    .map(f => path.join(srcDir, f));
  const newest = Math.max(...sources.map(mtime));
  if (!opts.force && mtime(exe) > newest) {
    console.log('helper: già aggiornato');
    return exe;
  }

  console.log('helper: compilo MinimalEQHelper.exe…');
  const r = spawnSync(
    'powershell.exe',
    ['-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', path.join(srcDir, 'build.ps1')],
    { stdio: 'inherit' },
  );
  if (r.status !== 0 || !existsSync(exe)) {
    throw new Error(
      'MinimalEQHelper.exe non compilato: il pacchetto sarebbe inutilizzabile.\n' +
        'Serve il compilatore C# di Windows in %WINDIR%\\Microsoft.NET\\Framework64\\v4.0.30319\\csc.exe.',
    );
  }
  return exe;
}

// eseguibile anche da solo:  node scripts/helper.mjs [--force]
// (su Windows il confronto va fatto con pathToFileURL: "file:///C:/..." ha tre barre)
if (process.argv[1] && pathToFileURL(process.argv[1]).href === import.meta.url) {
  buildHelper({ force: process.argv.includes('--force') });
}
