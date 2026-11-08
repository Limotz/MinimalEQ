// Tutto quello che va preparato prima di compilare l'app: il programma di supporto nativo e
// l'interfaccia. È il comando che Tauri lancia da solo (beforeDevCommand / beforeBuildCommand),
// e si può lanciare a mano:
//
//   node scripts/prepare.mjs            sviluppo
//   node scripts/prepare.mjs --prod     pacchetto (interfaccia minificata)
//   node scripts/prepare.mjs --lite     edizione Lite
import { buildHelper } from './helper.mjs';

buildHelper();
// l'interfaccia legge da sola --prod e --lite da process.argv
await import('../ui/build.mjs');
