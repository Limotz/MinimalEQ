//! Le catture su una linea del tempo comune.
//!
//! TUTTO scrive di seguito; le app si agganciano a TUTTO con l'orario (qpc) del primo pacchetto e
//! poi proseguono di seguito: così l'audio di un'app sta esattamente dove sta dentro TUTTO e si può
//! sottrarre. Un solo thread scrive ogni traccia; il thread d'uscita e i controlli leggono senza
//! lock (ogni frame stereo è una parola atomica da 64 bit).

use super::log;
use parking_lot::Mutex;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::sync::Arc;

/// secondi di storia
const SECONDS: usize = 4;
/// pacchetti recenti di TUTTO ricordati per agganciare le app (≈4 s a 10 ms)
const TIMES: usize = 400;
/// 100 ns per secondo (unità degli orari audio di Windows)
pub const HNS: i64 = 10_000_000;

fn pack(l: f32, r: f32) -> u64 {
    l.to_bits() as u64 | ((r.to_bits() as u64) << 32)
}

fn unpack(v: u64) -> (f32, f32) {
    (f32::from_bits(v as u32), f32::from_bits((v >> 32) as u32))
}

/// orari (qpc, indice) dei pacchetti recenti di TUTTO
struct Times {
    q: Box<[(i64, i64); TIMES]>,
    n: usize,
    next: usize,
}

pub struct Track {
    pub pid: u32,
    pub exe: String,
    pub rate: u32,
    size: usize,
    buf: Box<[AtomicU64]>,
    /// indice (frame) dopo l'ultimo campione scritto; -1 = ancora niente
    head: AtomicI64,
    /// spostamento in uso (solo app): l'audio dell'app al frame i di TUTTO è il suo frame i - offset
    pub offset: AtomicI64,
    /// allineamento confermato dal controllo: finché non lo è (appena agganciata o riagganciata
    /// dopo un buco) l'app non si corregge e suona com'è, invece di una sottrazione sfasata
    pub trusted: AtomicBool,
    /// ultima verifica: di quanti dB sparisce l'app sottratta da TUTTO (bit di un f64, NaN = mai)
    last_cancel: AtomicU64,
    pub gaps: AtomicU64,
    times: Option<Mutex<Times>>,
    pub error: Mutex<Option<String>>,
    pub alive: AtomicBool,
    pub stop: AtomicBool,
}

impl Track {
    pub fn new(pid: u32, exe: &str, rate: u32, master: bool) -> Arc<Self> {
        let size = rate as usize * SECONDS;
        Arc::new(Self {
            pid,
            exe: exe.to_string(),
            rate,
            size,
            buf: (0..size).map(|_| AtomicU64::new(0)).collect(),
            head: AtomicI64::new(-1),
            offset: AtomicI64::new(0),
            trusted: AtomicBool::new(false),
            last_cancel: AtomicU64::new(f64::NAN.to_bits()),
            gaps: AtomicU64::new(0),
            times: master.then(|| {
                Mutex::new(Times { q: Box::new([(0, 0); TIMES]), n: 0, next: 0 })
            }),
            error: Mutex::new(None),
            alive: AtomicBool::new(false),
            stop: AtomicBool::new(false),
        })
    }

    pub fn head(&self) -> i64 {
        self.head.load(Ordering::Acquire)
    }

    pub fn last_cancel(&self) -> f64 {
        f64::from_bits(self.last_cancel.load(Ordering::Relaxed))
    }

    pub fn set_last_cancel(&self, v: f64) {
        self.last_cancel.store(v.to_bits(), Ordering::Relaxed);
    }

    /// `frames` frame dall'indice `idx` (zeri dove non c'è audio); `off` = spostamento da provare
    /// (controllo di allineamento) senza toccare quello in uso
    pub fn read(&self, idx: i64, dst: &mut [f32], frames: usize, off: Option<i64>) {
        let head = self.head();
        let o = off.unwrap_or_else(|| self.offset.load(Ordering::Acquire));
        let lo = head - self.size as i64 + 1;
        for f in 0..frames {
            let i = idx + f as i64 - o;
            let (l, r) = if head < 0 || i < 0 || i >= head || i < lo {
                (0.0, 0.0)
            } else {
                unpack(self.buf[(i as usize) % self.size].load(Ordering::Relaxed))
            };
            dst[f * 2] = l;
            dst[f * 2 + 1] = r;
        }
    }

    /// aggiunge (somma) alla destinazione, con un segno: -1 per togliere l'originale
    pub fn read_add(&self, idx: i64, dst: &mut [f32], frames: usize, sign: f32) {
        let head = self.head();
        let o = self.offset.load(Ordering::Acquire);
        let lo = head - self.size as i64 + 1;
        if head < 0 {
            return;
        }
        for f in 0..frames {
            let i = idx + f as i64 - o;
            if i < 0 || i >= head || i < lo {
                continue;
            }
            let (l, r) = unpack(self.buf[(i as usize) % self.size].load(Ordering::Relaxed));
            dst[f * 2] += l * sign;
            dst[f * 2 + 1] += r * sign;
        }
    }

    /// indice su TUTTO del pacchetto con l'orario più vicino (entro 15 ms)
    pub fn index_of_qpc(&self, qpc: i64) -> Option<i64> {
        let t = self.times.as_ref()?.lock();
        let mut best = None;
        let mut best_d = i64::MAX;
        for &(q, i) in t.q[..t.n].iter() {
            let d = (q - qpc).abs();
            if d < best_d {
                best_d = d;
                best = Some(i);
            }
        }
        if best_d <= 150_000 {
            best
        } else {
            None
        }
    }

    /// scrive un pacchetto all'indice `idx` (lo spazio dal vecchio head resta a zero)
    fn put(&self, idx: i64, data: &[f32], frames: usize, silent: bool) {
        let head = self.head();
        if head >= 0 && idx > head {
            let end = idx.min(head + self.size as i64);
            for i in head..end {
                self.buf[(i as usize) % self.size].store(0, Ordering::Relaxed);
            }
        }
        for f in 0..frames {
            let v = if silent { 0 } else { pack(data[f * 2], data[f * 2 + 1]) };
            self.buf[((idx + f as i64) as usize) % self.size].store(v, Ordering::Relaxed);
        }
        self.head.store(idx + frames as i64, Ordering::Release);
    }
}

/// Lo scrittore di una traccia (vive nel thread di cattura).
pub struct Writer {
    pub track: Arc<Track>,
    /// solo app: TUTTO, per agganciarsi con l'orario
    pub master: Option<Arc<Track>>,
    last_qpc: i64,
}

impl Writer {
    pub fn new(track: Arc<Track>, master: Option<Arc<Track>>) -> Self {
        Self { track, master, last_qpc: 0 }
    }

    /// `flags` come WASAPI: 1 = discontinuità, 2 = silenzio
    pub fn write(&mut self, data: &[f32], frames: usize, flags: u32, qpc: i64) {
        let t = &self.track;
        let rate = t.rate as i64;
        let head = t.head();
        let idx;
        match &self.master {
            None => {
                // TUTTO: di seguito, ma se Windows perde un pacchetto (l'orario salta senza avvisare)
                // si lascia il suo posto vuoto. Senza, tutto scorrerebbe indietro di 10 ms rispetto
                // alle app, che controllano l'orario: la sottrazione sarebbe sfasata.
                let expect = self.last_qpc + frames as i64 * HNS / rate;
                let gap = qpc - expect;
                let mut i = head.max(0);
                // si perdono pacchetti interi: il buco vale un numero intero di pacchetti. All'avvio
                // (primo mezzo secondo) Windows consegna a scatti e gli orari non dicono niente.
                let pkt = frames as i64 * HNS / rate;
                let lost = if pkt > 0 { (gap + pkt / 2) / pkt } else { 0 };
                if head >= rate / 2 && lost >= 1 && gap < HNS {
                    let add = lost * frames as i64;
                    i += add;
                    t.gaps.fetch_add(1, Ordering::Relaxed);
                    log::add(format!("tutto: persi {} ms di cattura, posto lasciato vuoto", add * 1000 / rate));
                }
                self.last_qpc = qpc;
                idx = i;
            }
            Some(master) => {
                // si riaggancia solo con un buco vero: segnalato da Windows o orario fuori di oltre 5 ms
                let expect = self.last_qpc + frames as i64 * HNS / rate;
                let broken = head < 0 || flags & 1 != 0 || (qpc - expect).abs() > 50_000;
                self.last_qpc = qpc;
                if broken {
                    let Some(want) = master.index_of_qpc(qpc) else { return };
                    if head >= 0 && want != head {
                        t.gaps.fetch_add(1, Ordering::Relaxed);
                        log::add(format!(
                            "{}: buco nella cattura, riaggancio ({} ms)",
                            t.exe,
                            (want - head) * 1000 / rate
                        ));
                    }
                    if head < 0 || want != head {
                        t.trusted.store(false, Ordering::Release);
                    }
                    idx = want;
                } else {
                    idx = head;
                }
            }
        }
        t.put(idx, data, frames, flags & 2 != 0);
        if let Some(times) = &t.times {
            let mut tm = times.lock();
            let n = tm.next;
            tm.q[n] = (qpc, idx);
            tm.next = (n + 1) % TIMES;
            tm.n = (tm.n + 1).min(TIMES);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(v: f32, n: usize) -> Vec<f32> {
        (0..n * 2).map(|i| v + i as f32 * 1e-4).collect()
    }

    #[test]
    fn master_then_app_lines_up_by_time() {
        let rate = 48000;
        let master = Track::new(0, "tutto", rate, true);
        let app = Track::new(1, "app.exe", rate, false);
        let mut mw = Writer::new(Arc::clone(&master), None);
        let mut aw = Writer::new(Arc::clone(&app), Some(Arc::clone(&master)));
        let pkt = 480;
        let dt = pkt as i64 * HNS / rate as i64;
        // TUTTO parte per primo
        for k in 0..100 {
            mw.write(&block(k as f32, pkt), pkt, 0, 1_000_000 + k * dt);
        }
        // l'app arriva con l'orario del pacchetto 50 di TUTTO
        aw.write(&block(7.0, pkt), pkt, 0, 1_000_000 + 50 * dt);
        assert_eq!(app.head(), 51 * pkt as i64);
        let mut x = vec![0f32; pkt * 2];
        app.read(50 * pkt as i64, &mut x, pkt, None);
        assert_eq!(x[0], 7.0);
        // il pacchetto dopo prosegue di seguito
        aw.write(&block(8.0, pkt), pkt, 0, 1_000_000 + 51 * dt);
        assert_eq!(app.head(), 52 * pkt as i64);
    }

    #[test]
    fn master_leaves_lost_packets_empty() {
        let rate = 48000;
        let master = Track::new(0, "tutto", rate, true);
        let mut mw = Writer::new(Arc::clone(&master), None);
        let pkt = 480;
        let dt = pkt as i64 * HNS / rate as i64;
        for k in 0..60 {
            mw.write(&block(1.0, pkt), pkt, 0, k * dt);
        }
        // salta un pacchetto (orario +2)
        mw.write(&block(1.0, pkt), pkt, 0, 61 * dt);
        assert_eq!(master.head(), 62 * pkt as i64);
        assert_eq!(master.gaps.load(Ordering::Relaxed), 1);
        let mut x = vec![1f32; pkt * 2];
        master.read(60 * pkt as i64, &mut x, pkt, None);
        assert!(x.iter().all(|v| *v == 0.0));
    }

    #[test]
    fn read_add_subtracts_with_offset() {
        let t = Track::new(1, "a.exe", 48000, false);
        let mut w = Writer::new(Arc::clone(&t), None);
        w.write(&[1.0, 2.0, 3.0, 4.0], 2, 0, 0);
        t.offset.store(1, Ordering::Release);
        let mut d = vec![10.0f32; 6];
        t.read_add(0, &mut d, 3, -1.0);
        assert_eq!(d, vec![10.0, 10.0, 9.0, 8.0, 7.0, 6.0]);
    }
}
