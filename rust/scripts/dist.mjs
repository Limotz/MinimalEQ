// Pacchetti di MinimalEQ, entrambi in `rust/release/`:
//
//   node scripts/dist.mjs              installer + portable
//   node scripts/dist.mjs --installer  solo l'installer (NSIS)
//   node scripts/dist.mjs --portable   solo il portable (usa l'eseguibile già compilato)
//
// L'installer lo costruisce Tauri (bundle NSIS). Il portable è l'eseguibile con la cartella
// `resources/` accanto: `resources()` in `src-tauri/src/lib.rs` cerca prima lì, quindi l'app
// trova le icone senza essere installata e senza toccare il registro.
import { spawnSync } from 'node:child_process';
import { cp, mkdir, readFile, rm, stat } from 'node:fs/promises';
import { existsSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const here = path.dirname(fileURLToPath(import.meta.url));
const rustDir = path.resolve(here, '..');
const repo = path.resolve(rustDir, '..');
const out = path.join(rustDir, 'release');

const only = process.argv.includes('--installer') ? 'installer'
  : process.argv.includes('--portable') ? 'portable'
  : 'both';

const conf = JSON.parse(await readFile(path.join(rustDir, 'src-tauri', 'tauri.conf.json'), 'utf8'));
const version = conf.version;

const run = (cmd, args, cwd) => {
  const r = spawnSync(cmd, args, { stdio: 'inherit', cwd, shell: process.platform === 'win32' });
  if (r.status !== 0) process.exit(r.status ?? 1);
};

const mb = n => `${(n / 1024 / 1024).toLocaleString('it-IT', { maximumFractionDigits: 2 })} MB`;
const sizeOf = async f => (await stat(f)).size;

await mkdir(out, { recursive: true });
const made = [];

// ---------- installer (NSIS), costruito da Tauri ----------
if (only !== 'portable') {
  // `tauri build` lancia da solo `prepare.mjs --prod`: l'interfaccia è sempre aggiornata
  run('npx', ['--yes', '@tauri-apps/cli@^2', 'build'], rustDir);

  const nsisDir = path.join(rustDir, 'target', 'release', 'bundle', 'nsis');
  const setup = path.join(nsisDir, `MinimalEQ_${version}_x64-setup.exe`);
  if (!existsSync(setup)) {
    throw new Error(`installer non trovato in ${nsisDir}: controlla l'esito di tauri build`);
  }
  const dest = path.join(out, `MinimalEQ-Setup-${version}.exe`);
  await cp(setup, dest);
  made.push([dest, await sizeOf(dest)]);
}

// ---------- portable: eseguibile + resources/ ----------
if (only !== 'installer') {
  const exe = path.join(rustDir, 'target', 'release', 'minimaleq.exe');
  if (!existsSync(exe)) {
    throw new Error('minimaleq.exe non trovato: lancia prima il build (senza --portable)');
  }
  const name = `MinimalEQ-${version}-portable`;
  const dir = path.join(out, name);
  await rm(dir, { recursive: true, force: true });
  await mkdir(dir, { recursive: true });
  await cp(exe, path.join(dir, 'minimaleq.exe'));
  // le stesse risorse che l'installer mette accanto all'eseguibile
  await cp(path.join(repo, 'resources', 'icons'), path.join(dir, 'resources', 'icons'), { recursive: true });
  await cp(path.join(repo, 'resources', 'icon.png'), path.join(dir, 'resources', 'icon.png'));

  // zip con il tar di Windows (legge e scrive anche gli zip), come fa già windows/admin.rs
  const zip = path.join(out, `${name}.zip`);
  await rm(zip, { force: true });
  run('tar', ['-a', '-c', '-f', zip, '-C', out, name]);
  made.push([zip, await sizeOf(zip)]);
}

console.log('');
for (const [f, size] of made) console.log(`  ${path.relative(repo, f)}  (${mb(size)})`);
