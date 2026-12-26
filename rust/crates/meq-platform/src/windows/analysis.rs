//! Analisi intelligente su Windows: ascolta l'audio di una sola
//! app con la cattura per processo, PRIMA dell'EQ, e alla fine propone un profilo. Una sessione
//! alla volta; stato dal vivo 10 volte al secondo. Solo lettura: niente viene cambiato.

use super::apps::AppWatcher;
use super::excl::capture;
use super::excl::wasapi::{self, Com};
use crate::analysis::{classify, AppKind, BandAnalyzer, MAX_SECONDS, RATE};
use meq_core::api::AnalysisMsg;
use meq_core::model::CALL_APPS;
use meq_core::platform::{AnalysisCb, AnalysisSource};
use parking_lot::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::CLSCTX_ALL;
use windows::Win32::System::Threading::WaitForSingleObject;

/// una sessione di ascolto
struct Run {
    seq: u64,
    exe: String,
    an: Arc<Mutex<BandAnalyzer>>,
    stop: Arc<AtomicBool>,
    error: Arc<Mutex<Option<String>>>,
}

pub struct Analysis {
    apps: Arc<AppWatcher>,
    cb: Mutex<Option<Arc<AnalysisCb>>>,
    cur: Mutex<Option<Run>>,
    seq: Mutex<u64>,
}

impl Analysis {
    pub fn new(apps: Arc<AppWatcher>) -> Arc<Self> {
        Arc::new(Self { apps, cb: Mutex::new(None), cur: Mutex::new(None), seq: Mutex::new(0) })
    }

    fn emit(&self, m: AnalysisMsg) {
        let cb = self.cb.lock().clone();
        if let Some(cb) = cb {
            cb(m);
        }
    }

    fn error(&self, msg: &str) {
        self.emit(AnalysisMsg::Error { msg: msg.into() });
    }

    /// ferma la cattura in corso (senza risultato); restituisce la sessione tolta
    fn take(&self) -> Option<Run> {
        let r = self.cur.lock().take();
        if let Some(r) = &r {
            r.stop.store(true, Ordering::Release);
        }
        r
    }

    fn begin(self: &Arc<Self>, exe: &str) {
        let exe = exe.to_lowercase();
        // le app di chiamata non si ascoltano: catturarne l'audio blocca il loro microfono
        if CALL_APPS.contains(&exe.as_str()) {
            self.error(meq_core::i18n::t("le app di chiamata non si possono analizzare"));
            return;
        }
        let pid = self.apps.pid_of(&exe).filter(|p| wasapi::exe_of(*p).is_some());
        let Some(pid) = pid else {
            self.error(meq_core::i18n::t("l'app ha smesso di suonare: falla ripartire e riprova"));
            return;
        };
        self.take();
        let seq = {
            let mut s = self.seq.lock();
            *s += 1;
            *s
        };
        let run = Run {
            seq,
            exe,
            an: Arc::new(Mutex::new(BandAnalyzer::new())),
            stop: Arc::new(AtomicBool::new(false)),
            error: Arc::new(Mutex::new(None)),
        };
        let (an, stop, error) = (Arc::clone(&run.an), Arc::clone(&run.stop), Arc::clone(&run.error));
        *self.cur.lock() = Some(run);
        let _ = std::thread::Builder::new().name("analisi".into()).spawn(move || {
            let _com = Com::init();
            if let Err(e) = listen(pid, &an, &stop) {
                *error.lock() = Some(e);
            }
        });
        let me = Arc::clone(self);
        let _ = std::thread::Builder::new().name("analisi stato".into()).spawn(move || me.report(seq));
    }

    /// stato dal vivo 10 volte al secondo, finché la sessione resta la stessa
    fn report(&self, seq: u64) {
        loop {
            std::thread::sleep(Duration::from_millis(100));
            let msg = {
                let cur = self.cur.lock();
                let Some(r) = cur.as_ref().filter(|r| r.seq == seq) else { return };
                let err = r.error.lock().clone();
                if let Some(e) = err {
                    drop(cur);
                    self.take();
                    self.error(&e);
                    return;
                }
                let an = r.an.lock();
                if an.useful_seconds() >= MAX_SECONDS {
                    drop(an);
                    drop(cur);
                    self.end();
                    return;
                }
                an.listen_msg()
            };
            self.emit(msg);
        }
    }

    /// ferma l'ascolto e manda i profili per tutti gli obiettivi
    fn end(&self) {
        let Some(r) = self.take() else { return };
        let msg = r.an.lock().result_msg(&r.exe);
        self.emit(msg);
    }
}

/// cattura stereo 48 kHz dell'app (e dei suoi sotto-processi) finché `stop`
fn listen(pid: u32, an: &Mutex<BandAnalyzer>, stop: &AtomicBool) -> Result<(), String> {
    pump(capture::activate(pid, false)?, an, &|| stop.load(Ordering::Acquire))
}

/// Che suono esce dal PC: qualche secondo dell'uscita predefinita, senza toccare le app (catturare
/// un browser in chiamata può bloccargli il microfono). Vale come per un browser o un lettore.
fn output_is_music(secs: Duration) -> Option<bool> {
    let _com = Com::init();
    let cl: IAudioClient = unsafe {
        let dev = wasapi::enumerator().ok()?.GetDefaultAudioEndpoint(eRender, eConsole).ok()?;
        dev.Activate(CLSCTX_ALL, None).ok()?
    };
    let an = Mutex::new(BandAnalyzer::new());
    let end = Instant::now() + secs;
    pump(cl, &an, &|| Instant::now() >= end).ok()?;
    let an = an.into_inner();
    // quasi tutto silenzio: troppo poco per dirlo
    (an.useful_seconds() >= secs.as_secs_f64() / 2.0).then(|| classify(AppKind::Video, &an.traits()).1 == "musica")
}

/// dalla cattura all'analizzatore finché `stop`
fn pump(cl: IAudioClient, an: &Mutex<BandAnalyzer>, stop: &dyn Fn() -> bool) -> Result<(), String> {
    let fmt = wasapi::float_format(RATE);
    unsafe {
        // loopback + evento + conversione automatica + ricampionamento di qualità
        let flags = 0x0002_0000 | 0x0004_0000 | 0x8000_0000 | 0x0800_0000;
        cl.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 2_000_000, 0, &fmt, None)
            .map_err(|e| meq_core::i18n::tf("formato non accettato ({code})", &[("code", &format!("0x{:08X}", wasapi::hr_of(&e)))]))?;
        let ev = wasapi::event();
        let res = (|| {
            cl.SetEventHandle(ev).map_err(|_| meq_core::i18n::t("cattura non disponibile").to_string())?;
            let cap: IAudioCaptureClient = cl.GetService().map_err(|_| meq_core::i18n::t("cattura non disponibile").to_string())?;
            cl.Start().map_err(|_| meq_core::i18n::t("cattura non avviata").to_string())?;
            let mut lr = vec![0f32; RATE as usize * 2];
            while !stop() {
                WaitForSingleObject(ev, 100);
                while !stop() {
                    match cap.GetNextPacketSize() {
                        Ok(n) if n > 0 => {}
                        _ => break,
                    }
                    let mut data: *mut u8 = std::ptr::null_mut();
                    let (mut fr, mut fl) = (0u32, 0u32);
                    if cap.GetBuffer(&mut data, &mut fr, &mut fl, None, None).is_err() {
                        break;
                    }
                    // stereo: quanto è largo l'audio aiuta a riconoscerlo (i podcast sono mono)
                    let n = fr as usize * 2;
                    if n > lr.len() {
                        lr.resize(n, 0.0);
                    }
                    if fl & 2 != 0 || data.is_null() {
                        lr[..n].fill(0.0);
                    } else {
                        lr[..n].copy_from_slice(std::slice::from_raw_parts(data as *const f32, n));
                    }
                    let _ = cap.ReleaseBuffer(fr);
                    an.lock().add_stereo(&lr[..n]);
                }
            }
            let _ = cl.Stop();
            Ok(())
        })();
        wasapi::close(ev);
        res
    }
}

/// il tratto della piattaforma
pub struct AnalysisHandle(pub Arc<Analysis>);

impl AnalysisSource for AnalysisHandle {
    fn start(&self, exe: &str) {
        self.0.begin(exe);
    }

    fn finish(&self) {
        self.0.end();
    }

    fn stop(&self) {
        self.0.take();
    }

    fn on_data(&self, cb: AnalysisCb) {
        *self.0.cb.lock() = Some(Arc::new(cb));
    }

    fn output_is_music(&self, secs: Duration) -> bool {
        output_is_music(secs).unwrap_or(false)
    }
}
