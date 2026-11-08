//! Cuore di MinimalEQ in Rust nativo: dati, DSP, motore dei profili, salvataggio e
//! configurazione guidata. Nessuna dipendenza dall'interfaccia né dal sistema operativo:
//! tutto quello che tocca Windows/Linux sta in `meq-platform`.
//!
//! I file corrispondono uno a uno alla versione Electron (`src/shared` + `src/main`), così le
//! due versioni restano confrontabili:
//!
//! | Electron                   | Rust                  |
//! |----------------------------|-----------------------|
//! | `src/shared/model.ts`      | `model.rs`            |
//! | `src/shared/dsp.ts`        | `dsp.rs`              |
//! | `src/shared/api.ts`        | `api.rs`              |
//! | `src/shared/edition.ts`    | `edition.rs`          |
//! | `src/main/engine.ts`       | `engine.rs`           |
//! | `src/main/store.ts`        | `store.rs`            |
//! | `src/main/setup.ts`        | `setup.rs`            |
//! | `src/main/platform/types.ts` | `platform.rs`       |

pub mod api;
pub mod apply;
pub mod dsp;
pub mod edition;
pub mod engine;
pub mod model;
pub mod platform;
pub mod setup;
pub mod store;

pub use engine::Engine;
pub use model::{Band, Profile, Settings};
pub use store::Store;
