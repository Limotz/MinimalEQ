//! Cuore di MinimalEQ in Rust nativo: dati, DSP, motore dei profili, salvataggio e
//! configurazione guidata. Nessuna dipendenza dall'interfaccia né dal sistema operativo:
//! tutto quello che tocca Windows/Linux sta in `meq-platform`.
//!
//! | file          | cosa c'è dentro                                               |
//! |---------------|---------------------------------------------------------------|
//! | `model.rs`    | profili e impostazioni, validazione, file `.meq`              |
//! | `dsp.rs`      | curva dei filtri peaking RBJ, preamp automatico               |
//! | `api.rs`      | il contratto con l'interfaccia                                |
//! | `engine.rs`   | quale profilo è attivo, canali per app, modifiche "in prova"   |
//! | `store.rs`    | salvataggio raggruppato e atomico                             |
//! | `setup.rs`    | i passi della configurazione guidata                          |
//! | `platform.rs` | i tratti che ogni sistema operativo implementa                |
//!
//! Tre file hanno un gemello in TypeScript sotto `rust/ui/shared/` (`model`, `dsp`, `api`):
//! l'interfaccia deve validare gli stessi dati e disegnare la stessa curva che si sente.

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
