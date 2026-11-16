//! Spettro dal vivo su Windows (prima nell'helper, `Spectrum.cs`). Gira solo quando la finestra è
//! visibile. Due sorgenti:
//! - motore nuovo acceso: l'uscita predefinita è CABLE (senza EQ), quindi il motore passa qui il
//!   suono finale, o solo le app del profilo mostrato nella finestra (`FEED`);
//! - altrimenti: cattura (loopback) dell'uscita predefinita, già con l'EQ di Equalizer APO.
//!
//! Solo lettura: niente viene cambiato.

use super::excl::wasapi::{self, Com};
use crate::spectrum::{Analyzer, FRAME_MS, N};
use meq_core::platform::{SpectrumCb, SpectrumSource};
use parking_lot::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::{CoTaskMemFree, CLSCTX_ALL};

const FEED_SIZE: usize = N * 4;

/// Il suono passato dal motore nuovo: un solo scrittore (il thread d'uscita), senza attese.
pub struct Feed {
    ring: Box<[AtomicU32]>,
    /// campioni scritti in tutto
    pos: AtomicU64,
    rate: AtomicU32,
    /// ms (dall'avvio di `clock`) dell'ultimo blocco ricevuto
    last: AtomicU64,
    clock: Instant,
    /// lo spettro è visibile: solo allora il motore passa il suono
    pub active: AtomicBool,
    channel: Mutex<Option<String>>,
    /// cambia a ogni nuovo profilo scelto (il thread d'uscita rilegge il nome solo allora)
    pub channel_ver: AtomicU64,
}

pub fn feed() -> &'static Feed {
    static F: OnceLock<Feed> = OnceLock::new();
    F.get_or_init(|| Feed {
        ring: (0..FEED_SIZE).map(|_| AtomicU32::new(0)).collect(),
        pos: AtomicU64::new(0),
        rate: AtomicU32::new(48000),
        last: AtomicU64::new(0),
        clock: Instant::now(),
        active: AtomicBool::new(false),
        channel: Mutex::new(None),
        channel_ver: AtomicU64::new(0),
    })
}

impl Feed {
    /// dal thread d'uscita: audio stereo interlacciato
    pub fn push_stereo(&self, data: &[f32], frames: usize, rate: u32) {
        let mut p = self.pos.load(Ordering::Relaxed);
        for f in 0..frames {
            let m = (data[f * 2] + data[f * 2 + 1]) * 0.5;
            self.ring[(p as usize) % FEED_SIZE].store(m.to_bits(), Ordering::Relaxed);
            p += 1;
        }
        self.pos.store(p, Ordering::Release);
        self.rate.store(rate, Ordering::Relaxed);
        self.last.store(self.clock.elapsed().as_millis() as u64 + 1, Ordering::Release);
    }

    /// dal thread d'uscita, senza attendere: il profilo da mostrare (None = tutto), se è cambiato
    pub fn channel(&self) -> Option<Option<String>> {
        self.channel.try_lock().map(|c| c.clone())
    }

    fn fed(&self) -> bool {
        let l = self.last.load(Ordering::Acquire);
        l > 0 && (self.clock.elapsed().as_millis() as u64 + 1).saturating_sub(l) < 300
    }
}

pub struct Spectrum {
    cb: Mutex<Option<Arc<SpectrumCb>>>,
    running: Mutex<bool>,
}

impl Spectrum {
    pub fn new() -> Arc<Self> {
        Arc::new(Self { cb: Mutex::new(None), running: Mutex::new(false) })
    }

    fn emit(&self, v: Vec<u8>) {
        let cb = self.cb.lock().clone();
        if let Some(cb) = cb {
            cb(v);
        }
    }

    fn run(self: Arc<Self>) {
        let _com = Com::init();
        let fd = feed();
        let mut an = Analyzer::new();
        while fd.active.load(Ordering::Acquire) {
            if fd.fed() {
                self.run_fed(&mut an);
                continue;
            }
            match wasapi::enumerator() {
                Ok(en) => {
                    if self.capture(&en, &mut an).is_err() {
                        std::thread::sleep(Duration::from_millis(500)); // uscita sparita o cambiata
                    }
                }
                Err(_) => std::thread::sleep(Duration::from_millis(500)),
            }
        }
        *self.running.lock() = false;
        // spento e riacceso in quel momento: si riparte
        if fd.active.load(Ordering::Acquire) {
            self.ensure();
        }
    }

    fn ensure(self: &Arc<Self>) {
        let mut r = self.running.lock();
        if *r {
            return;
        }
        *r = true;
        let me = Arc::clone(self);
        if std::thread::Builder::new().name("spettro".into()).spawn(move || me.run()).is_err() {
            *r = false;
        }
    }

    /// suono passato dal motore nuovo
    fn run_fed(&self, an: &mut Analyzer) {
        let fd = feed();
        let mut read = fd.pos.load(Ordering::Acquire).saturating_sub(N as u64);
        let mut next = Instant::now();
        let mut tmp = vec![0f32; N];
        while fd.active.load(Ordering::Acquire) && fd.fed() {
            std::thread::sleep(Duration::from_millis(5));
            if Instant::now() < next {
                continue;
            }
            next = later(next);
            let p = fd.pos.load(Ordering::Acquire);
            read = read.max(p.saturating_sub(N as u64));
            let n = (p - read) as usize;
            for (i, v) in tmp[..n].iter_mut().enumerate() {
                *v = f32::from_bits(fd.ring[((read + i as u64) as usize) % FEED_SIZE].load(Ordering::Relaxed));
            }
            read = p;
            an.push(&tmp[..n], 1);
            self.emit(an.frame(fd.rate.load(Ordering::Relaxed)));
        }
    }

    /// cattura dell'uscita predefinita finché serve e resta la stessa
    fn capture(&self, en: &IMMDeviceEnumerator, an: &mut Analyzer) -> Result<(), ()> {
        let fd = feed();
        unsafe {
            let dev = en.GetDefaultAudioEndpoint(eRender, eConsole).map_err(|_| ())?;
            let id = wasapi::device_id(&dev);
            let cl: IAudioClient = dev.Activate(CLSCTX_ALL, None).map_err(|_| ())?;
            let fmt = cl.GetMixFormat().map_err(|_| ())?;
            let (channels, rate, bits) = ((*fmt).nChannels as usize, (*fmt).nSamplesPerSec, (*fmt).wBitsPerSample);
            let init = if bits == 32 && channels >= 1 {
                // 0x20000 = loopback: si "ascolta" l'uscita come la sentono le cuffie
                cl.Initialize(AUDCLNT_SHAREMODE_SHARED, 0x0002_0000, 400_000, 0, fmt, None)
            } else {
                Err(windows::core::Error::from_hresult(windows::core::HRESULT(-1)))
            };
            CoTaskMemFree(Some(fmt as *const _));
            init.map_err(|_| ())?;
            let cap: IAudioCaptureClient = cl.GetService().map_err(|_| ())?;
            cl.Start().map_err(|_| ())?;
            let mut buf = vec![0f32; rate as usize * channels];
            let start = Instant::now();
            let ms = |t: Instant| t.duration_since(start).as_millis() as u64;
            let (mut last_data, mut last_silence, mut last_check) = (0u64, 0u64, 0u64);
            let mut next = Instant::now();
            while fd.active.load(Ordering::Acquire) {
                std::thread::sleep(Duration::from_millis(5));
                let now = ms(Instant::now());
                let mut got = false;
                while let Ok(n) = cap.GetNextPacketSize() {
                    if n == 0 {
                        break;
                    }
                    let mut data: *mut u8 = std::ptr::null_mut();
                    let (mut fr, mut fl) = (0u32, 0u32);
                    if cap.GetBuffer(&mut data, &mut fr, &mut fl, None, None).is_err() {
                        break;
                    }
                    let k = fr as usize * channels;
                    if k > buf.len() {
                        buf.resize(k, 0.0);
                    }
                    if fl & 2 != 0 || data.is_null() {
                        buf[..k].fill(0.0);
                    } else {
                        std::ptr::copy_nonoverlapping(data as *const f32, buf.as_mut_ptr(), k);
                    }
                    let _ = cap.ReleaseBuffer(fr);
                    an.push(&buf[..k], channels);
                    got = true;
                }
                // nessun suono: Windows non manda pacchetti, si fa scendere lo spettro con silenzio
                if got {
                    last_data = now;
                    last_silence = now;
                } else if now - last_data > 60 && now > last_silence {
                    an.push_zeros(((now - last_silence) * rate as u64 / 1000) as usize);
                    last_silence = now;
                }
                if Instant::now() >= next {
                    next = later(next);
                    self.emit(an.frame(rate));
                }
                // ogni mezzo secondo: l'uscita predefinita è cambiata? si riapre su quella nuova
                if now - last_check >= 500 {
                    last_check = now;
                    let cur = en.GetDefaultAudioEndpoint(eRender, eConsole).ok().and_then(|d| wasapi::device_id(&d));
                    if cur != id {
                        break;
                    }
                }
                if fd.fed() {
                    break; // il motore nuovo ha cominciato a passare il suono finale
                }
            }
            let _ = cl.Stop();
        }
        Ok(())
    }
}

/// passo fisso di 33 ms (non "adesso"): la media resta 30 fotogrammi al secondo
fn later(next: Instant) -> Instant {
    let step = Duration::from_millis(FRAME_MS);
    let now = Instant::now();
    if now.duration_since(next) > Duration::from_millis(100) {
        now + step
    } else {
        next + step
    }
}

/// Il tratto della piattaforma: c'è un solo spettro, quindi `Arc<Spectrum>` comanda il `FEED`
pub struct SpectrumHandle(pub Arc<Spectrum>);

impl SpectrumSource for SpectrumHandle {
    fn set_active(&self, on: bool) {
        feed().active.store(on, Ordering::Release);
        if on {
            self.0.ensure();
        }
    }

    fn set_channel(&self, name: Option<&str>) {
        let fd = feed();
        let mut c = fd.channel.lock();
        let v = name.filter(|n| !n.is_empty()).map(|n| n.to_string());
        if *c != v {
            *c = v;
            fd.channel_ver.fetch_add(1, Ordering::AcqRel);
        }
    }

    fn on_data(&self, cb: SpectrumCb) {
        *self.0.cb.lock() = Some(Arc::new(cb));
    }
}
