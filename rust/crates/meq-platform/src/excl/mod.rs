//! Motore nuovo (esclusiva), la parte che non dipende da Windows: filtri, ricampionatore, tracce
//! di cattura, controllo dell'allineamento, registro. La parte Windows (WASAPI) è in
//! `windows/excl/`. Progetto e misure: `docs/motore-esclusivo.md`.

pub mod align;
pub mod dsp;
pub mod log;
pub mod ring;
