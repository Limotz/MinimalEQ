//! Cuore di MinimalEQ in Rust nativo: dati, DSP, motore dei profili, salvataggio e
//! configurazione guidata. Nessuna dipendenza dall'interfaccia né dal sistema operativo:
//! tutto quello che tocca Windows/Linux sta in `meq-platform`.
//!
//! | file          | cosa c'è dentro                                               |
//! |---------------|---------------------------------------------------------------|
//! | `model.rs`    | profili e impostazioni, validazione, file `.meq`              |
//! | `dsp.rs`      | curva dei filtri peaking RBJ, preamp automatico               |
//! | `api.rs`      | il contratto con l'interfaccia (tipi generati in TS da ts-rs) |
//! | `action.rs`   | le azioni dell'interfaccia, validate ed eseguite (`dispatch`) |
//! | `engine.rs`   | quale profilo è attivo, canali per app, modifiche "in prova"   |
//! | `store.rs`    | salvataggio raggruppato e atomico                             |
//! | `setup.rs`    | i passi della configurazione guidata                          |
//! | `platform.rs` | i tratti che ogni sistema operativo implementa                |
//!
//! I tipi che vede l'interfaccia generano da soli il loro TypeScript (ts-rs, `rust/ui/shared/gen`).
//! A mano resta solo `rust/ui/shared/dsp.ts`, per disegnare la stessa curva che si sente.

pub mod action;
pub mod api;
pub mod apply;
pub mod dsp;
pub mod engine;
pub mod i18n;
mod i18n_en;
pub mod model;
pub mod platform;
pub mod setup;
pub mod store;

pub use engine::Engine;
pub use model::{Band, Profile, Settings};
pub use store::Store;
