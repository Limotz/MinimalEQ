//! Salvataggio delle impostazioni: su un thread a parte (non blocca mai l'interfaccia),
//! raggruppato (una scrittura ogni 600 ms al massimo) e atomico (file temporaneo + rinomina:
//! un crash a metà scrittura non lascia mai un settings.json rovinato).
//!
//! Il JSON viene preparato quando la modifica avviene, così il thread di scrittura non deve
//! richiamare il motore (niente lock incrociati).

use crate::model::{sanitize_settings, Settings};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

#[derive(Default)]
struct Inner {
    pending: Option<String>,
    deadline: Option<Instant>,
    stop: bool,
    /// cresce a ogni scrittura conclusa: serve a `flush` per sapere di aver atteso abbastanza
    written: u64,
}

pub struct Store {
    file: PathBuf,
    inner: Arc<(Mutex<Inner>, Condvar)>,
    worker: Option<std::thread::JoinHandle<()>>,
}

impl Store {
    pub fn load(file: &Path) -> Settings {
        match std::fs::read_to_string(file) {
            // la versione 1.x scriveva UTF-8 senza BOM; il BOM viene comunque tollerato
            Ok(txt) => {
                let txt = txt.trim_start_matches('\u{feff}');
                match serde_json::from_str::<serde_json::Value>(txt) {
                    Ok(v) => sanitize_settings(Some(&v)),
                    Err(_) => sanitize_settings(None),
                }
            }
            // niente file: è la prima volta. Chi parte da zero trova il volume uguale già acceso;
            // chi aggiorna (il file c'è, senza "EqualLoudness") lo trova spento finché non lo
            // accende, così il volume non gli cambia da solo con un aggiornamento
            Err(_) => {
                let mut s = sanitize_settings(None);
                s.equal_loudness = true;
                s
            }
        }
    }

    pub fn new(file: PathBuf) -> Self {
        let inner = Arc::new((Mutex::new(Inner::default()), Condvar::new()));
        let worker = {
            let inner = Arc::clone(&inner);
            let file = file.clone();
            std::thread::Builder::new()
                .name("meq-store".into())
                .spawn(move || worker_loop(&file, &inner))
                .ok()
        };
        Self { file, inner, worker }
    }

    pub fn file(&self) -> &Path {
        &self.file
    }

    /// Mette in coda il prossimo salvataggio. `delay_ms = 0` = subito.
    pub fn schedule(&self, settings: &Settings, delay_ms: u64) {
        let Ok(json) = serde_json::to_string(settings) else { return };
        let (lock, cv) = &*self.inner;
        let mut g = lock.lock().unwrap();
        g.pending = Some(json);
        g.deadline = Some(Instant::now() + Duration::from_millis(delay_ms));
        cv.notify_all();
    }

    pub fn pending(&self) -> bool {
        self.inner.0.lock().unwrap().pending.is_some()
    }

    /// Scrive subito quello che è in coda e aspetta che finisca (al massimo `timeout`).
    pub fn flush(&self, timeout: Duration) {
        let (lock, cv) = &*self.inner;
        let mut g = lock.lock().unwrap();
        if g.pending.is_none() {
            return;
        }
        g.deadline = Some(Instant::now());
        let target = g.written + 1;
        cv.notify_all();
        let start = Instant::now();
        while g.written < target && start.elapsed() < timeout {
            let (next, _) = cv.wait_timeout(g, Duration::from_millis(50)).unwrap();
            g = next;
        }
    }
}

impl Drop for Store {
    fn drop(&mut self) {
        {
            let (lock, cv) = &*self.inner;
            let mut g = lock.lock().unwrap();
            g.stop = true;
            cv.notify_all();
        }
        if let Some(w) = self.worker.take() {
            let _ = w.join();
        }
    }
}

fn worker_loop(file: &Path, inner: &Arc<(Mutex<Inner>, Condvar)>) {
    let (lock, cv) = &**inner;
    loop {
        let json = {
            let mut g = lock.lock().unwrap();
            loop {
                if g.stop && g.pending.is_none() {
                    return;
                }
                match g.deadline {
                    Some(d) if d <= Instant::now() => break,
                    Some(d) => {
                        let wait = d - Instant::now();
                        let (next, _) = cv.wait_timeout(g, wait).unwrap();
                        g = next;
                    }
                    None => {
                        let (next, _) = cv.wait_timeout(g, Duration::from_millis(250)).unwrap();
                        g = next;
                    }
                }
            }
            g.deadline = None;
            match g.pending.take() {
                Some(j) => j,
                None => continue,
            }
        };
        let ok = write_atomic(file, &json).is_ok();
        let mut g = lock.lock().unwrap();
        if ok {
            g.written += 1;
        } else if g.pending.is_none() {
            // riprova al prossimo giro: le impostazioni non vanno perse
            g.pending = Some(json);
            g.deadline = Some(Instant::now() + Duration::from_millis(2000));
        }
        cv.notify_all();
    }
}

fn write_atomic(file: &Path, json: &str) -> std::io::Result<()> {
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = file.with_extension("json.tmp");
    std::fs::write(&tmp, json)?;
    match std::fs::rename(&tmp, file) {
        Ok(()) => Ok(()),
        Err(e) => {
            let _ = std::fs::remove_file(&tmp);
            Err(e)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::sanitize_settings;

    /// installazione nuova: volume uguale acceso. Aggiornamento (file senza la chiave): spento,
    /// così il volume non cambia da solo. E una volta scelto, resta quello
    #[test]
    fn volume_uguale_acceso_solo_per_chi_parte_da_zero() {
        let dir = std::env::temp_dir().join(format!("meq-store-loud-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("settings.json");
        let _ = std::fs::remove_file(&file);
        assert!(Store::load(&file).equal_loudness, "installazione nuova");
        std::fs::write(&file, r#"{ "Profiles": [{ "Name": "Predefinito" }], "DefaultProfile": "Predefinito" }"#).unwrap();
        assert!(!Store::load(&file).equal_loudness, "aggiornamento da una versione precedente");
        std::fs::write(&file, r#"{ "Profiles": [{ "Name": "Predefinito" }], "EqualLoudness": true }"#).unwrap();
        assert!(Store::load(&file).equal_loudness, "acceso da te");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn salva_e_rilegge() {
        let dir = std::env::temp_dir().join(format!("meq-store-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("settings.json");
        let mut s = sanitize_settings(None);
        s.profiles[0].bands[2].gain = 4.5;
        s.bypass = true;
        {
            let store = Store::new(file.clone());
            store.schedule(&s, 0);
            store.flush(Duration::from_secs(3));
        }
        let back = Store::load(&file);
        assert_eq!(back.profiles[0].bands[2].gain, 4.5);
        assert!(back.bypass);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn un_file_rovinato_non_blocca_lavvio() {
        let dir = std::env::temp_dir().join(format!("meq-store-bad-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("settings.json");
        std::fs::write(&file, "{ questo non e json").unwrap();
        let s = Store::load(&file);
        assert_eq!(s.profiles.len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
