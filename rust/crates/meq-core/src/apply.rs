//! Scrittura del profilo sull'audio, su un thread a parte: una alla volta e nell'ordine
//! (l'ultima vince sempre), così l'interfaccia non aspetta mai il disco né `reg.exe`.

use crate::model::Profile;
use crate::platform::AudioBackend;
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

enum Msg {
    Apply(Profile, bool),
    Dispose,
}

pub struct Applier {
    tx: Sender<Msg>,
    errors: Arc<Mutex<Vec<String>>>,
    inflight: Arc<Mutex<usize>>,
    worker: Option<std::thread::JoinHandle<()>>,
}

impl Applier {
    pub fn new(backend: Arc<dyn AudioBackend>) -> Self {
        let (tx, rx) = channel::<Msg>();
        let errors: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let inflight = Arc::new(Mutex::new(0usize));
        let worker = {
            let errors = Arc::clone(&errors);
            let inflight = Arc::clone(&inflight);
            std::thread::Builder::new()
                .name("meq-apply".into())
                .spawn(move || {
                    while let Ok(msg) = rx.recv() {
                        match msg {
                            Msg::Apply(p, bypass) => {
                                if let Err(e) = backend.apply(&p, bypass) {
                                    let mut g = errors.lock().unwrap();
                                    if g.len() < 8 {
                                        g.push(e);
                                    }
                                }
                            }
                            // uscendo, il backend lascia l'audio senza filtri finché MinimalEQ non riparte
                            Msg::Dispose => backend.dispose(),
                        }
                        *inflight.lock().unwrap() -= 1;
                    }
                })
                .ok()
        };
        Self { tx, errors, inflight, worker }
    }

    pub fn apply(&self, p: Profile, bypass: bool) {
        *self.inflight.lock().unwrap() += 1;
        if self.tx.send(Msg::Apply(p, bypass)).is_err() {
            *self.inflight.lock().unwrap() -= 1;
        }
    }

    pub fn dispose(&self) {
        *self.inflight.lock().unwrap() += 1;
        if self.tx.send(Msg::Dispose).is_err() {
            *self.inflight.lock().unwrap() -= 1;
        }
    }

    pub fn take_errors(&self) -> Vec<String> {
        std::mem::take(&mut *self.errors.lock().unwrap())
    }

    pub fn wait_idle(&self, timeout: Duration) {
        let start = Instant::now();
        while *self.inflight.lock().unwrap() > 0 && start.elapsed() < timeout {
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

impl Drop for Applier {
    fn drop(&mut self) {
        // chiudendo il canale il thread esce da solo
        let (dead, _) = channel::<Msg>();
        let _ = std::mem::replace(&mut self.tx, dead);
        if let Some(w) = self.worker.take() {
            let _ = w.join();
        }
    }
}
