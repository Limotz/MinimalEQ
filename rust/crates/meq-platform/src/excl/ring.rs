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
/// buchi di TUTTO ricordati (bastano per i secondi di storia anche con un buco ogni 100 ms)
const HOLES: usize = 64;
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
    /// (solo TUTTO) l'ultimo spostamento confermato di un'app: le app nuove partono da lì (col
    /// loopback del CABLE l'audio ci arriva ~90 ms dopo la cattura per processo, oltre la ricerca normale)
    pub learned: AtomicI64,
    /// allineamento confermato dal controllo: finché non lo è (appena agganciata o riagganciata
    /// dopo un buco) l'app non si corregge e suona com'è, invece di una sottrazione sfasata
    pub trusted: AtomicBool,
    /// ultima verifica: di quanti dB sparisce l'app sottratta da TUTTO (bit di un f64, NaN = mai)
    last_cancel: AtomicU64,
    pub gaps: AtomicU64,
    /// solo TUTTO: indice dove inizia l'ultimo buco lasciato vuoto (-1 = mai). Dopo un buco
    /// l'allineamento delle app va riconfermato: se il pacchetto non era perso davvero (solo
    /// l'orario in ritardo) TUTTO è avanti di 10 ms e la sottrazione sarebbe sfasata.
    pub gap_at: AtomicI64,
    /// solo TUTTO: gli ultimi buchi (inizio, fine), per riempirli con l'audio delle app catturate
    holes: [(AtomicI64, AtomicI64); HOLES],
    hole_next: AtomicU64,
    /// solo app: inizio dell'ultimo tratto in cui il controllo l'ha trovata allineata (-1 = mai)
    pub verified: AtomicI64,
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
            learned: AtomicI64::new(i64::MIN),
            trusted: AtomicBool::new(false),
            last_cancel: AtomicU64::new(f64::NAN.to_bits()),
            gaps: AtomicU64::new(0),
            gap_at: AtomicI64::new(-1),
            holes: std::array::from_fn(|_| (AtomicI64::new(-1), AtomicI64::new(-1))),
            hole_next: AtomicU64::new(0),
            verified: AtomicI64::new(-1),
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

    /// l'app si può correggere sul tratto di TUTTO che finisce a `upto`: allineamento confermato
    /// e nessun buco di TUTTO non ancora ricontrollato prima di `upto`
    pub fn usable(&self, master: &Track, upto: i64) -> bool {
        if !self.trusted.load(Ordering::Acquire) {
            return false;
        }
        let g = master.gap_at.load(Ordering::Acquire);
        g < 0 || upto <= g || self.verified.load(Ordering::Acquire) > g
    }

    fn note_hole(&self, a: i64, b: i64) {
        let k = (self.hole_next.fetch_add(1, Ordering::AcqRel) as usize) % HOLES;
        // prima si invalida, poi la fine, poi l'inizio: chi legge a metà vede un buco vuoto
        self.holes[k].0.store(-1, Ordering::Release);
        self.holes[k].1.store(b, Ordering::Release);
        self.holes[k].0.store(a, Ordering::Release);
    }

    /// i buchi che toccano [lo, hi), già tagliati a quel tratto (al massimo 4)
    pub fn holes_in(&self, lo: i64, hi: i64) -> ([(i64, i64); 4], usize) {
        let mut out = [(0i64, 0i64); 4];
        let mut n = 0;
        for (a, b) in self.holes.iter() {
            let a = a.load(Ordering::Acquire);
            let b = b.load(Ordering::Acquire);
            if a < 0 || b <= lo || a >= hi || b <= a {
                continue;
            }
            if n < 4 {
                out[n] = (a.max(lo), b.min(hi));
                n += 1;
            }
        }
        (out, n)
    }

    /// dopo l'ultimo buco di TUTTO l'app (allineata) non è ancora stata ricontrollata
    pub fn pending(&self, master: &Track) -> bool {
        let g = master.gap_at.load(Ordering::Acquire);
        g >= 0 && self.verified.load(Ordering::Acquire) <= g && self.trusted.load(Ordering::Acquire)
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
    /// orario dell'ultimo pacchetto di TUTTO (0 se non c'è)
    pub fn last_qpc(&self) -> i64 {
        self.times.as_ref().map(|t| { let t = t.lock(); t.q[..t.n].iter().map(|x| x.0).max().unwrap_or(0) }).unwrap_or(0)
    }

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
    last_frames: i64,
    last_pos: Option<u64>,
    pos_good: u32,
    packets: u64,
    /// registro dei buchi di TUTTO: orario dell'ultima riga scritta e buchi non scritti da allora
    /// (dopo una sospensione ne arrivano centinaia di fila)
    log_qpc: i64,
    quiet_n: u32,
    quiet_ms: i64,
    /// misura di TUTTO ogni 10 s: campioni ricevuti, discontinuità segnalate da Windows, buchi
    /// messi da noi (perdita vera o solo ritardo dell'orario?)
    win_qpc: i64,
    win_frames: i64,
    win_disc: u32,
    win_holes: u32,
}

impl Writer {
    pub fn new(track: Arc<Track>, master: Option<Arc<Track>>) -> Self {
        Self { track, master, last_qpc: 0, last_frames: 0, last_pos: None, pos_good: 0, packets: 0, log_qpc: i64::MIN, quiet_n: 0, quiet_ms: 0, win_qpc: 0, win_frames: 0, win_disc: 0, win_holes: 0 }
    }

    /// una riga di registro al massimo ogni 2 s (dopo una sospensione i buchi arrivano a centinaia):
    /// quelle saltate si contano nella successiva
    fn note(&mut self, qpc: i64, ms: i64, line: impl FnOnce() -> String) {
        if self.log_qpc == i64::MIN || qpc - self.log_qpc >= 2 * HNS {
            let more = if self.quiet_n > 0 {
                format!(" · prima altri {} casi, {} ms persi", self.quiet_n, self.quiet_ms)
            } else {
                String::new()
            };
            log::add(format!("{}{more}", line()));
            self.log_qpc = qpc;
            self.quiet_n = 0;
            self.quiet_ms = 0;
        } else {
            self.quiet_n += 1;
            self.quiet_ms += ms;
        }
    }

    /// `flags` come WASAPI: 1 = discontinuità, 2 = silenzio
    pub fn write(&mut self, data: &[f32], frames: usize, flags: u32, qpc: i64) {
        self.write_at(data, frames, flags, qpc, None);
    }

    /// come `write`, con la posizione del flusso data da Windows (frame dall'avvio della cattura)
    pub fn write_at(&mut self, data: &[f32], frames: usize, flags: u32, qpc: i64, pos: Option<u64>) {
        let t = Arc::clone(&self.track);
        let rate = t.rate as i64;
        let head = t.head();
        // durata del pacchetto PRECEDENTE: è quella che separa i due orari (i pacchetti non sono
        // sempre da 10 ms, per esempio quando un'app chiede a Windows un periodo più corto)
        let prev = if self.last_frames > 0 { self.last_frames } else { frames as i64 };
        let idx;
        match &self.master {
            None => {
                // TUTTO: di seguito, ma se Windows perde dei campioni si lascia il loro posto vuoto.
                // Senza, tutto scorrerebbe indietro rispetto alle app, che si agganciano con
                // l'orario: la sottrazione sarebbe sfasata. Chi decide è la posizione del flusso
                // (esatta); l'orario solo se Windows non la dà. Un orario in ritardo con la
                // posizione di seguito NON è una perdita: niente buco.
                let gap_t = qpc - (self.last_qpc + prev * HNS / rate);
                let mut i = head.max(0);
                let (lost, by_pos) = match (pos, self.last_pos) {
                    (Some(p), Some(lp)) if p >= lp && self.pos_good >= 20 => (p as i64 - lp as i64 - prev, true),
                    _ => {
                        // si perdono pacchetti interi: il buco vale un numero intero di pacchetti.
                        // Solo se Windows segnala la discontinuità o il salto è grande (oltre 3
                        // pacchetti): durante le chiamate Windows salta un giro ogni ~2 s SENZA
                        // perdere niente (arrivano ~47600 campioni/s, discontinuità 0). Lì un buco
                        // sarebbe silenzio inventato: il taglio che si sente. La lentezza la
                        // assorbe il ricampionatore dell'uscita.
                        let pkt = frames as i64 * HNS / rate;
                        let real = flags & 1 != 0 || gap_t >= 3 * pkt;
                        let n = if pkt > 0 && real && gap_t < HNS { (gap_t + pkt / 2) / pkt } else { 0 };
                        (n * frames as i64, false)
                    }
                };
                // all'avvio (primo mezzo secondo) Windows consegna a scatti: non si decide niente
                let warm = head >= rate / 2;
                if warm && lost >= frames as i64 / 2 && lost < rate {
                    self.win_holes += 1;
                    t.gap_at.store(i, Ordering::Release);
                    t.note_hole(i, i + lost);
                    i += lost;
                    t.gaps.fetch_add(1, Ordering::Relaxed);
                    self.note(qpc, lost * 1000 / rate, || {
                        format!(
                            "tutto: persi {} ms di cattura, posto lasciato vuoto ({}orario +{} ms)",
                            lost * 1000 / rate,
                            if by_pos { "posizione del flusso, " } else { "" },
                            gap_t / 10_000
                        )
                    });
                } else if warm && by_pos && gap_t >= prev * HNS / rate / 2 {
                    self.note(qpc, 0, || {
                        format!("tutto: orario in ritardo di {} ms ma nessun campione perso", gap_t / 10_000)
                    });
                }
                self.last_qpc = qpc;
                idx = i;
                // ogni 10 s, solo se ci sono stati buchi: quanti campioni sono arrivati davvero al
                // secondo. Circa 48000 = Windows non ha perso niente (i buchi li mettiamo noi per un
                // orario in ritardo); meno = perdita vera
                if flags & 1 != 0 {
                    self.win_disc += 1;
                }
                if self.win_qpc == 0 {
                    self.win_qpc = qpc;
                } else if qpc - self.win_qpc >= 10 * HNS {
                    if self.win_holes > 0 || self.win_disc > 0 {
                        let secs = (qpc - self.win_qpc) as f64 / HNS as f64;
                        log::add(format!(
                            "tutto: in {:.1} s arrivati {:.0} campioni/s (attesi {}), discontinuità di Windows {}, buchi messi {}",
                            secs,
                            self.win_frames as f64 / secs,
                            rate,
                            self.win_disc,
                            self.win_holes
                        ));
                    }
                    self.win_qpc = qpc;
                    self.win_frames = 0;
                    self.win_disc = 0;
                    self.win_holes = 0;
                }
                self.win_frames += frames as i64;
            }
            Some(master) => {
                // si riaggancia solo con un buco vero: segnalato da Windows o orario fuori di oltre 3
                // pacchetti. Stessa regola di TUTTO: in chiamata Windows salta un giro ogni ~2 s su
                // tutte e due le catture senza perdere niente; riagganciarsi lì sfasava l'app di 10 ms
                // rispetto a TUTTO (che prosegue di seguito) e la sottrazione non tornava più
                let expect = self.last_qpc + prev * HNS / rate;
                let pkt = prev * HNS / rate;
                let broken = head < 0 || flags & 1 != 0 || (qpc - expect).abs() >= 3 * pkt;
                self.last_qpc = qpc;
                if broken {
                    let Some(want) = master.index_of_qpc(qpc) else { return };
                    if head < 0 {
                        log::add(format!(
                            "{}: agganciata a tutto: {} ms prima della sua testa (orario app {}, ultimo di tutto {})",
                            t.exe,
                            (master.head() - want) * 1000 / rate,
                            qpc / 10_000,
                            master.last_qpc() / 10_000
                        ));
                    }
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
        let prev_frames = self.last_frames;
        t.put(idx, data, frames, flags & 2 != 0);
        self.last_frames = frames as i64;
        // la posizione vale solo se per 20 pacchetti di fila è avanzata esattamente dei campioni
        // ricevuti (con unità diverse si resterebbe sull'orario)
        if let (Some(p), Some(lp)) = (pos, self.last_pos) {
            if self.pos_good < 20 {
                self.pos_good = if p >= lp && (p - lp) as i64 == prev_frames { self.pos_good + 1 } else { 0 };
                if self.pos_good == 20 && self.master.is_none() {
                    log::add("tutto: i buchi si decidono dalla posizione del flusso".into());
                }
            }
        }
        self.packets += 1;
        if self.packets == 500 && self.pos_good < 20 && self.master.is_none() {
            log::add(format!(
                "tutto: posizione del flusso non usabile (ora {:?}, prima {:?}, pacchetto {} campioni): buchi decisi dall'orario",
                pos, self.last_pos, prev_frames
            ));
        }
        self.last_pos = pos;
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
        // salta un pacchetto (orario +2) e Windows segnala la discontinuità
        mw.write(&block(1.0, pkt), pkt, 1, 61 * dt);
        assert_eq!(master.head(), 62 * pkt as i64);
        assert_eq!(master.gaps.load(Ordering::Relaxed), 1);
        let mut x = vec![1f32; pkt * 2];
        master.read(60 * pkt as i64, &mut x, pkt, None);
        assert!(x.iter().all(|v| *v == 0.0));
        let (h, n) = master.holes_in(0, 100 * pkt as i64);
        assert_eq!(n, 1);
        assert_eq!(h[0], (60 * pkt as i64, 61 * pkt as i64));
        assert_eq!(master.holes_in(61 * pkt as i64, 70 * pkt as i64).1, 0);
    }

    /// chiamata Discord: Windows salta un giro (orario +1 pacchetto) senza segnalare niente e
    /// senza perdere campioni: nessun silenzio inventato, si continua di seguito
    #[test]
    fn late_time_without_discontinuity_is_not_a_loss() {
        let rate = 48000;
        let master = Track::new(0, "tutto", rate, true);
        let mut mw = Writer::new(Arc::clone(&master), None);
        let pkt = 480;
        let dt = pkt as i64 * HNS / rate as i64;
        for k in 0..60 {
            mw.write(&block(1.0, pkt), pkt, 0, k * dt);
        }
        mw.write(&block(1.0, pkt), pkt, 0, 61 * dt);
        assert_eq!(master.head(), 61 * pkt as i64);
        assert_eq!(master.gaps.load(Ordering::Relaxed), 0);
        assert_eq!(master.holes_in(0, 100 * pkt as i64).1, 0);
        // un salto grande (oltre 3 pacchetti, es. dopo una sospensione) resta un buco
        mw.write(&block(1.0, pkt), pkt, 0, 66 * dt);
        assert_eq!(master.gaps.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn late_time_with_continuous_position_is_not_a_loss() {
        let rate = 48000;
        let master = Track::new(0, "tutto", rate, true);
        let mut mw = Writer::new(Arc::clone(&master), None);
        let pkt = 480usize;
        let dt = pkt as i64 * HNS / rate as i64;
        for k in 0..60u64 {
            mw.write_at(&block(1.0, pkt), pkt, 0, k as i64 * dt, Some(k * pkt as u64));
        }
        // orario +10 ms ma posizione di seguito: niente buco
        mw.write_at(&block(1.0, pkt), pkt, 0, 61 * dt, Some(60 * pkt as u64));
        assert_eq!(master.head(), 61 * pkt as i64);
        assert_eq!(master.gaps.load(Ordering::Relaxed), 0);
        // posizione che salta di 300 campioni: buco esatto di 300
        mw.write_at(&block(1.0, pkt), pkt, 0, 62 * dt, Some(61 * pkt as u64 + 300));
        assert_eq!(master.head(), 62 * pkt as i64 + 300);
        assert_eq!(master.gaps.load(Ordering::Relaxed), 1);
        assert_eq!(master.gap_at.load(Ordering::Relaxed), 61 * pkt as i64);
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
