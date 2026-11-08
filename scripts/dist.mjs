// Pacchetti di MinimalEQ per edizione: node scripts/dist.mjs <win|linux|mac> [pro|lite|all]
// Ogni edizione finisce nella sua cartella (release/pro, release/lite) con il nome nei file:
//   MinimalEQ-Pro-Setup-2.0.0.exe, MinimalEQ-Lite-2.0.0-win.zip, ...
// Le due edizioni condividono appId, cartella d'installazione e impostazioni: installare la Pro
// sopra la Lite la aggiorna e tiene i profili.
import { spawnSync } from 'node:child_process';

const [os = 'win', which = 'all'] = process.argv.slice(2);
if (!['win', 'linux', 'mac'].includes(os)) throw new Error(`sistema sconosciuto: ${os}`);
const editions = which === 'all' ? ['pro', 'lite'] : [which];

// tries > 1: su Windows makensis ogni tanto fallisce a caso (l'archivio appena scritto è ancora
// bloccato, di solito dall'antivirus): si riprova invece di fermare tutto
const run = (cmd, args, tries = 1) => {
  for (let i = 1; ; i++) {
    const r = spawnSync(cmd, args, { stdio: 'inherit', shell: process.platform === 'win32' });
    if (r.status === 0) return;
    if (i >= tries) process.exit(r.status ?? 1);
    console.log(`\nNon riuscito, riprovo (${i + 1}/${tries})…\n`);
  }
};

for (const ed of editions) {
  if (!['pro', 'lite'].includes(ed)) throw new Error(`edizione sconosciuta: ${ed}`);
  const Name = ed === 'pro' ? 'Pro' : 'Lite';
  run('node', ['build.mjs', '--prod', `--${ed}`]);
  run('npx', ['electron-builder', `--${os}`,
    `-c.directories.output=release/${ed}`,
    `-c.artifactName=MinimalEQ-${Name}-\${version}-\${os}.\${ext}`,
    `-c.nsis.artifactName=MinimalEQ-${Name}-Setup-\${version}.\${ext}`,
    // Electron già installato in node_modules (stessa versione): senza, electron-builder riscarica
    // da GitHub a ogni build e, quando GitHub è lento (504), la build resta bloccata per minuti
    ...(os === 'win' && process.platform === 'win32' ? ['-c.electronDist=node_modules/electron/dist'] : []),
  ], 3);
}
