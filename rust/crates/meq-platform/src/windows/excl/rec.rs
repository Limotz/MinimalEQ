//! Registrazione di prova (solo diagnosi): se esiste il file `%APPDATA%\MinimalEQ\record`, il
//! motore salva per 3 minuti due WAV accanto alle impostazioni:
//! - `rec-tutto.wav`: l'audio di TUTTO come arriva da Windows (prima delle correzioni per app);
//! - `rec-uscita.wav`: quello che va al DAC.
//!
//! Il thread audio copia solo i blocchi in una coda; scrive su disco un thread a parte.

use crate::excl::log;
use std::io::{Seek, SeekFrom, Write};
use std::path::PathBuf;
use std::sync::mpsc::{sync_channel, SyncSender};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

const SECONDS: u64 = 180;

pub const TUTTO: u8 = 0;
pub const USCITA: u8 = 1;
pub const TUTTO_GREZZO: u8 = 2;
pub const APP_GREZZO: u8 = 3;

const NAMES: [&str; 4] = ["rec-tutto.wav", "rec-uscita.wav", "rec-tutto-grezzo.wav", "rec-app-grezzo.wav"];

struct Rec {
    tx: SyncSender<(u8, u32, Vec<f32>)>,
}

static REC: OnceLock<Option<Rec>> = OnceLock::new();

fn dir() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join("MinimalEQ"))
}

fn get() -> Option<&'static Rec> {
    REC.get_or_init(|| {
        let d = dir()?;
        if !d.join("record").exists() {
            return None;
        }
        let (tx, rx) = sync_channel::<(u8, u32, Vec<f32>)>(4096);
        let _ = std::thread::Builder::new().name("registrazione".into()).spawn(move || {
            let mut files: [Option<Wav>; 4] = [None, None, None, None];
            let start = Instant::now();
            log::add("registrazione di prova avviata (3 minuti): rec-tutto, rec-uscita e le catture grezze".into());
            while start.elapsed() < Duration::from_secs(SECONDS) {
                let Ok((which, rate, data)) = rx.recv_timeout(Duration::from_millis(500)) else { continue };
                let i = which as usize;
                if files[i].is_none() {
                    files[i] = Wav::create(d.join(NAMES[i]), rate);
                }
                if let Some(w) = files[i].as_mut() {
                    w.write(&data);
                }
            }
            for w in files.iter_mut().flatten() {
                w.finish();
            }
            log::add("registrazione di prova finita".into());
        });
        Some(Rec { tx })
    })
    .as_ref()
}

static FLAGS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// un pacchetto con segnali di Windows (discontinuità, silenzio, errore d'orario): nel log, al massimo 300
pub fn flag(tutto: bool, fl: u32, frames: usize) {
    if get().is_none() || FLAGS.fetch_add(1, std::sync::atomic::Ordering::Relaxed) >= 300 {
        return;
    }
    let who = if tutto { "tutto" } else { "app" };
    log::add(format!("registrazione: {who} pacchetto con segnali 0x{fl:x} ({frames} campioni)"));
}

/// un blocco stereo interlacciato (copiato: chiamata dal thread audio, non aspetta mai)
pub fn push(which: u8, rate: u32, data: &[f32]) {
    if let Some(r) = get() {
        let _ = r.tx.try_send((which, rate, data.to_vec()));
    }
}

struct Wav {
    f: std::fs::File,
    frames: u64,
    last_fix: Instant,
}

impl Wav {
    fn create(path: PathBuf, rate: u32) -> Option<Self> {
        let mut f = std::fs::File::create(path).ok()?;
        let mut h = Vec::with_capacity(44);
        h.extend_from_slice(b"RIFF");
        h.extend_from_slice(&0u32.to_le_bytes());
        h.extend_from_slice(b"WAVEfmt ");
        h.extend_from_slice(&16u32.to_le_bytes());
        h.extend_from_slice(&3u16.to_le_bytes()); // float
        h.extend_from_slice(&2u16.to_le_bytes());
        h.extend_from_slice(&rate.to_le_bytes());
        h.extend_from_slice(&(rate * 8).to_le_bytes());
        h.extend_from_slice(&8u16.to_le_bytes());
        h.extend_from_slice(&32u16.to_le_bytes());
        h.extend_from_slice(b"data");
        h.extend_from_slice(&0u32.to_le_bytes());
        f.write_all(&h).ok()?;
        Some(Self { f, frames: 0, last_fix: Instant::now() })
    }

    fn write(&mut self, data: &[f32]) {
        let mut b = Vec::with_capacity(data.len() * 4);
        for v in data {
            b.extend_from_slice(&v.to_le_bytes());
        }
        let _ = self.f.write_all(&b);
        self.frames += data.len() as u64 / 2;
        // dimensioni aggiornate ogni secondo: il file resta leggibile anche se MinimalEQ si chiude
        if self.last_fix.elapsed() > Duration::from_secs(1) {
            self.finish();
            self.last_fix = Instant::now();
        }
    }

    fn finish(&mut self) {
        let bytes = (self.frames * 8) as u32;
        let _ = self.f.seek(SeekFrom::Start(4));
        let _ = self.f.write_all(&(36 + bytes).to_le_bytes());
        let _ = self.f.seek(SeekFrom::Start(40));
        let _ = self.f.write_all(&bytes.to_le_bytes());
        let _ = self.f.seek(SeekFrom::End(0));
        let _ = self.f.flush();
    }
}
