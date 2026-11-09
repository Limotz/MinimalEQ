// Tutto quello che va preparato prima di compilare l'app: l'interfaccia. È il comando che Tauri
// lancia da solo (beforeDevCommand / beforeBuildCommand), e si può lanciare a mano:
//
//   node scripts/prepare.mjs            sviluppo
//   node scripts/prepare.mjs --prod     pacchetto (interfaccia minificata)
//
// Non c'è nient'altro da preparare: motore audio, catalogo, configurazione e installazioni
// sono tutti nel nativo.

// l'interfaccia legge da sola --prod da process.argv
await import('../ui/build.mjs');
