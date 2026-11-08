//! Edizione di MinimalEQ, decisa alla compilazione (`cargo build --features lite`):
//!   Pro  = tutto: EQ per app, Analisi intelligente, spettro dal vivo
//!   Lite = le funzioni di base (profili, cambio automatico, bypass, Equalizer APO)
//! In Rust è una costante: il compilatore toglie da solo i rami non usati.

pub const IS_PRO: bool = !cfg!(feature = "lite");
pub const EDITION: &str = if IS_PRO { "pro" } else { "lite" };
pub const EDITION_NAME: &str = if IS_PRO { "Pro" } else { "Lite" };
