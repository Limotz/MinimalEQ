//! Registro degli eventi del motore (`%APPDATA%\MinimalEQ\engine.log`): scatti, app che si
//! sganciano o si riallineano, volume, riavvii dell'uscita. Serve a capire un disturbo sapendo
//! solo l'ora. Stesso file e stesse frasi del motore C#, per confrontare i due registri.
//!
//! I thread audio mettono solo in coda (succede di rado: solo agli eventi); il file lo scrive il
//! controllo, una volta al secondo.

use parking_lot::Mutex;
use std::io::Write;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::SystemTime;

static QUEUE: Mutex<Vec<String>> = Mutex::new(Vec::new());
static FILE: OnceLock<PathBuf> = OnceLock::new();

pub fn init(path: PathBuf) {
    let _ = FILE.set(path);
}

pub fn add(msg: String) {
    let line = format!("{}  {}", stamp(), msg);
    let mut q = QUEUE.lock();
    if q.len() < 500 {
        q.push(line);
    }
}

pub fn flush() {
    let lines = std::mem::take(&mut *QUEUE.lock());
    if lines.is_empty() {
        return;
    }
    let Some(path) = FILE.get() else { return };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    // tiene ~1 MB in tutto: oltre 512 KB il file diventa .old
    if std::fs::metadata(path).map(|m| m.len() > 512 * 1024).unwrap_or(false) {
        let old = path.with_extension("log.old");
        let _ = std::fs::rename(path, old);
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let mut s = String::new();
        for l in lines {
            s.push_str(&l);
            s.push_str("\r\n");
        }
        let _ = f.write_all(s.as_bytes());
    }
}

/// "2026-11-08 21:38:32.783" nell'ora locale
fn stamp() -> String {
    #[cfg(windows)]
    {
        if let Some(s) = local_time() {
            return s;
        }
    }
    let ms = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    format!("{ms}")
}

#[cfg(windows)]
fn local_time() -> Option<String> {
    use windows::Win32::System::SystemInformation::GetLocalTime;
    let t = unsafe { GetLocalTime() };
    Some(format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}.{:03}",
        t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond, t.wMilliseconds
    ))
}
