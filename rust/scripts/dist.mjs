// Il pacchetto di MinimalEQ: l'installer NSIS, in `rust/release/`.
//
//   node scripts/dist.mjs              l'installer
//   node scripts/dist.mjs --notes "…"  le note di rilascio che l'app mostra nell'avviso
//
// Esce firmato (`.sig`), e accanto nasce `latest.json`: è il manifest che l'aggiornamento
// automatico legge: l'installer va allegato al rilascio v<versione> su GitHub, e solo dopo
// `latest.json` si copia in `updates/` del repo e si fa push.
// Vedi `docs/aggiornamenti.md`.
import { spawnSync } from 'node:child_process';
import { cp, mkdir, readFile, stat, writeFile } from 'node:fs/promises';
import { existsSync } from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const here = path.dirname(fileURLToPath(import.meta.url));
const rustDir = path.resolve(here, '..');
const repo = path.resolve(rustDir, '..');
const out = path.join(rustDir, 'release');

const argAfter = flag => {
  const i = process.argv.indexOf(flag);
  return i >= 0 ? process.argv[i + 1] : undefined;
};

const conf = JSON.parse(await readFile(path.join(rustDir, 'src-tauri', 'tauri.conf.json'), 'utf8'));
const version = conf.version;

// Il nome del file che l'aggiornamento scaricherà: lo stesso che carichi su GitHub Releases.
const setupName = `MinimalEQ-Setup-${version}.exe`;
// Dove sta l'installer: il manifest lo dice all'app. È l'allegato del rilascio v<versione> su
// GitHub (repo pubblico dal 21/12/2026; prima stava sul sito, perché da un repo privato non si scarica)
const urlBase = process.env.MEQ_UPDATE_URL_BASE ?? `https://github.com/Limotz/MinimalEQ/releases/download/v${version}`;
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

console.log('');
for (const [f, size] of made) console.log(`  ${path.relative(repo, f)}  (${mb(size)})`);
