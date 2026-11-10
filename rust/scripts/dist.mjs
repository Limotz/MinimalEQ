// Pacchetti di MinimalEQ, entrambi in `rust/release/`:
//
//   node scripts/dist.mjs              installer + portable
//   node scripts/dist.mjs --installer  solo l'installer (NSIS)
//   node scripts/dist.mjs --portable   solo il portable (usa l'eseguibile già compilato)
//   node scripts/dist.mjs --notes "…"  le note di rilascio che l'app mostra nell'avviso
//
// L'installer lo costruisce Tauri (bundle NSIS). Il portable è l'eseguibile con la cartella
// `resources/` accanto: `resources()` in `src-tauri/src/lib.rs` cerca prima lì, quindi l'app
// trova le icone senza essere installata e senza toccare il registro.
//
// L'installer esce anche firmato (`.sig`), e accanto nasce `latest.json`: è il manifest che
// l'aggiornamento automatico legge. Va caricato sul sito, l'installer su GitHub Releases —
// l'ordine conta: prima il file, poi il manifest che lo indica. Vedi `rust/README.md`.
import { spawnSync } from 'node:child_process';
import { cp, mkdir, readFile, rm, stat, writeFile } from 'node:fs/promises';
import { existsSync } from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const here = path.dirname(fileURLToPath(import.meta.url));
const rustDir = path.resolve(here, '..');
const repo = path.resolve(rustDir, '..');
const out = path.join(rustDir, 'release');

const only = process.argv.includes('--installer') ? 'installer'
  : process.argv.includes('--portable') ? 'portable'
  : 'both';

const argAfter = flag => {
  const i = process.argv.indexOf(flag);
  return i >= 0 ? process.argv[i + 1] : undefined;
};

const conf = JSON.parse(await readFile(path.join(rustDir, 'src-tauri', 'tauri.conf.json'), 'utf8'));
const version = conf.version;

// Il nome del file che l'aggiornamento scaricherà: lo stesso che carichi su GitHub Releases.
const setupName = `MinimalEQ-Setup-${version}.exe`;
// Dove sta il file: il manifest lo dice all'app. Il sito, non GitHub Releases: il repo è privato,
// e gli allegati di un rilascio privato non si scaricano senza credenziali — l'aggiornamento
// prenderebbe un 404. Se un giorno il repo diventa pubblico basta cambiare questa base:
//   $env:MEQ_UPDATE_URL_BASE = "https://github.com/Limotz/MinimalEQ/releases/download/v2.0.1"
const urlBase = process.env.MEQ_UPDATE_URL_BASE ?? 'https://minimaleq.netlify.app/updates';
// La chiave privata che firma l'aggiornamento: fuori dal repo, mai dentro.
const keyPath = process.env.TAURI_SIGNING_PRIVATE_KEY
  ?? path.join(os.homedir(), '.tauri', 'minimaleq.key');

const run = (cmd, args, cwd, env) => {
  const r = spawnSync(cmd, args, {
    stdio: 'inherit', cwd, shell: process.platform === 'win32',
    env: env ? { ...process.env, ...env } : process.env,
  });
  if (r.status !== 0) process.exit(r.status ?? 1);
};

const mb = n => `${(n / 1024 / 1024).toLocaleString('it-IT', { maximumFractionDigits: 2 })} MB`;
const sizeOf = async f => (await stat(f)).size;

await mkdir(out, { recursive: true });
const made = [];

// ---------- installer (NSIS), costruito da Tauri ----------
if (only !== 'portable') {
  // Senza la chiave l'installer uscirebbe senza firma e nessuno potrebbe aggiornarsi: meglio
  // fermarsi qui che accorgersene dopo aver pubblicato.
  if (!existsSync(keyPath) && !keyPath.includes('untrusted comment:')) {
    throw new Error(
      `chiave di firma non trovata in ${keyPath}\n` +
      '  generala una volta sola con:\n' +
      '    npx --yes @tauri-apps/cli@^2 signer generate --ci -w "%USERPROFILE%\\.tauri\\minimaleq.key"\n' +
      '  e tienila fuori dal repo. Se la perdi, nessuno può più aggiornarsi: va rifatta la chiave\n' +
      '  e cambiata la "pubkey" in src-tauri/tauri.conf.json (tutti dovranno reinstallare a mano).',
    );
  }
  // `tauri build` lancia da solo `prepare.mjs --prod`: l'interfaccia è sempre aggiornata
  run('npx', ['--yes', '@tauri-apps/cli@^2', 'build'], rustDir, {
    TAURI_SIGNING_PRIVATE_KEY: keyPath,
    TAURI_SIGNING_PRIVATE_KEY_PASSWORD: process.env.TAURI_SIGNING_PRIVATE_KEY_PASSWORD ?? '',
  });

  const nsisDir = path.join(rustDir, 'target', 'release', 'bundle', 'nsis');
  const setup = path.join(nsisDir, `MinimalEQ_${version}_x64-setup.exe`);
  if (!existsSync(setup)) {
    throw new Error(`installer non trovato in ${nsisDir}: controlla l'esito di tauri build`);
  }
  const dest = path.join(out, setupName);
  await cp(setup, dest);
  made.push([dest, await sizeOf(dest)]);

  // ---------- firma e manifest dell'aggiornamento ----------
  const sigSrc = `${setup}.sig`;
  if (!existsSync(sigSrc)) {
    throw new Error(
      `firma non trovata (${sigSrc}): controlla "createUpdaterArtifacts" in tauri.conf.json`,
    );
  }
  const sigDest = path.join(out, `${setupName}.sig`);
  await cp(sigSrc, sigDest);
  const manifest = path.join(out, 'latest.json');
  await writeFile(manifest, JSON.stringify({
    version,
    notes: argAfter('--notes') ?? '',
    pub_date: new Date().toISOString(),
    platforms: {
      'windows-x86_64': {
        signature: (await readFile(sigSrc, 'utf8')).trim(),
        url: `${urlBase}/${setupName}`,
      },
    },
  }, null, 2) + '\n');
  made.push([sigDest, await sizeOf(sigDest)], [manifest, await sizeOf(manifest)]);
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
  // Questo file dice all'app "sei il portable": niente aggiornamento automatico, perché
  // l'installer NSIS ti trasformerebbe in un'installazione vera (registro, menu Start) — e il
  // portable lo si sceglie proprio per non averli. Lo legge `update::portable()`.
  await writeFile(
    path.join(dir, 'minimaleq.portable'),
    'Questo file dice a MinimalEQ che sta girando come portable: si aggiorna a mano,\n' +
    'scaricando la versione nuova da https://minimaleq.netlify.app/ — non cancellarlo.\n',
  );

  // zip con il tar di Windows (legge e scrive anche gli zip), come fa già windows/admin.rs
  const zip = path.join(out, `${name}.zip`);
  await rm(zip, { force: true });
  run('tar', ['-a', '-c', '-f', zip, '-C', out, name]);
  made.push([zip, await sizeOf(zip)]);
}

console.log('');
for (const [f, size] of made) console.log(`  ${path.relative(repo, f)}  (${mb(size)})`);
