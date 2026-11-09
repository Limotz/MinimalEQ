// Tutto quello che va preparato prima di compilare l'app: l'interfaccia. È il comando che Tauri
// lancia da solo (beforeDevCommand / beforeBuildCommand), e si può lanciare a mano:
//
//   node scripts/prepare.mjs            sviluppo
//   node scripts/prepare.mjs --prod     pacchetto (interfaccia minificata)
//   node scripts/prepare.mjs --lite     edizione Lite
//
// Il programma di supporto C# (MinimalEQHelper.exe) non serve più: tutto è in Rust.

// l'interfaccia legge da sola --prod e --lite da process.argv
await import('../ui/build.mjs');
