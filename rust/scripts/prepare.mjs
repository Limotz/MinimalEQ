// Tutto quello che va preparato prima di compilare l'app: l'interfaccia. È il comando che Tauri
// lancia da solo (beforeDevCommand / beforeBuildCommand), e si può lanciare a mano:
//
//   node scripts/prepare.mjs            sviluppo
//   node scripts/prepare.mjs --prod     pacchetto (interfaccia minificata)
//
// Prima si rigenerano i tipi condivisi (ts-rs, in ui/shared/gen) dai tipi Rust di meq-core, così
// l'interfaccia non può restare indietro rispetto al nativo. Il resto (motore audio, catalogo,
// configurazione e installazioni) è tutto nel nativo.
import { execFileSync } from 'node:child_process';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const rust = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
execFileSync('cargo', ['test', '-q', '-p', 'meq-core', 'export_bindings'], { cwd: rust, stdio: ['ignore', 'ignore', 'inherit'] });

// l'interfaccia legge da sola --prod da process.argv
await import('../ui/build.mjs');
