//! Controllo dell'allineamento (una volta al secondo, fuori dal thread audio): l'app sottratta da
//! TUTTO deve sparire. Stessa logica del motore C# con le correzioni di questi giorni:
//! - si prova lo spostamento in uso e ±1..3 pacchetti (10 ms);
//! - l'app conta come "trovata" solo se uno spostamento spicca sugli altri (o la toglie oltre
//!   30 dB): altrimenti resta senza EQ, invece di sottrarre fuori fase (rumore);
//! - allineata a pacchetti interi ma con annullamento scarso: ricerca campione per campione.

use super::log;
use super::ring::Track;
use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::Arc;

#[derive(Default, Clone, Copy)]
struct Timers {
    low: Option<u64>,
    fine: Option<u64>,
    lost: Option<u64>,
    /// controlli di fila in cui l'app non si è trovata
    misses: u32,
    /// spostamento che sembra migliore di quello in uso, e in quanti controlli di fila
    cand: i64,
    cand_n: u32,
}

/// controlli di fila senza trovarla prima di togliere l'EQ a un'app già agganciata: con altro audio
/// forte insieme (un gioco, il browser) un controllo isolato può non trovarla anche se è allineata
/// (misurato su Spotify: 1-3 su 115 controlli, mai due di fila). Intanto la correzione segue il
/// livello nel mix (MixLevel), che va a zero se l'app non c'è davvero. Lo stesso vale per uno
/// spostamento che sembra migliore: con altro audio forte uno vicino può vincere un controllo per
/// caso, e saltarci sfasava l'app (poi tornava indietro al controllo dopo).
const MISSES: u32 = 3;

fn older(t: Option<u64>, now: u64, ms: u64) -> bool {
    t.is_none_or(|t| now.saturating_sub(t) > ms)
}

pub struct Aligner {
    a: Vec<f32>,
    x: Vec<f32>,
    y: Vec<f32>,
    timers: HashMap<u32, Timers>,
}

impl Default for Aligner {
    fn default() -> Self {
        Self::new()
    }
}

impl Aligner {
    pub fn new() -> Self {
        Self { a: Vec::new(), x: Vec::new(), y: Vec::new(), timers: HashMap::new() }
    }

    /// `now` in ms; `where_is(exe)` descrive dove suona l'app (per il registro)
    pub fn check(&mut self, master: &Track, apps: &[Arc<Track>], now: u64, where_is: &dyn Fn(&str) -> String) {
        self.timers.retain(|pid, _| apps.iter().any(|a| a.pid == *pid));
        if apps.is_empty() {
            return;
        }
        let rate = master.rate as i64;
        let n = (rate / 5) as usize; // 200 ms
        let pk = rate / 100; // un pacchetto, 10 ms
        let end = master.head() - rate / 10;
        if end < n as i64 {
            return;
        }
        self.a.resize(n * 2, 0.0);
        self.x.resize(n * 2, 0.0);
        master.read(end - n as i64, &mut self.a, n, Some(0));
        let total: f64 = self.a.iter().map(|v| (*v as f64) * (*v as f64)).sum();
        let ws = end - n as i64;
        // buco recente di TUTTO: il tratto controllato deve stare tutto dopo (buco compreso)
        let gap = master.gap_at.load(Ordering::Acquire);
        for c in apps {
            if c.head() < 0 {
                continue;
            }
            if c.trusted.load(Ordering::Acquire) {
                master.learned.store(c.offset.load(Ordering::Acquire), Ordering::Release);
            }
            let pending = c.pending(master);
            if pending && ws <= gap + rate / 10 {
                continue; // si riprova tra poco, quando il tratto è tutto dopo il buco
            }
            let mut tm = self.timers.get(&c.pid).copied().unwrap_or_default();
            let keep = c.offset.load(Ordering::Acquire);
            let mut keep_res = 0.0f64;
            let (mut best_res, mut second_res, mut best_off) = (f64::MAX, f64::MAX, keep);
            let (mut best_g, mut best_xx) = (1.0f64, 0.0f64);
            for off in [keep, keep - pk, keep + pk, keep - 2 * pk, keep + 2 * pk, keep - 3 * pk, keep + 3 * pk] {
                c.read(end - n as i64, &mut self.x, n, Some(off));
                let (mut ax, mut xx) = (0.0f64, 0.0f64);
                for (a, x) in self.a.iter().zip(self.x.iter()) {
                    ax += (*a as f64) * (*x as f64);
                    xx += (*x as f64) * (*x as f64);
                }
                // l'app può stare nel tutto più bassa (durante una chiamata Windows o Discord la
                // abbassano): si confronta con la quantità che ci sta davvero (minimi quadrati)
                let g = if xx > 0.0 { (ax / xx).clamp(0.0, 1.2) } else { 1.0 };
                let res = (total - 2.0 * g * ax + g * g * xx).max(0.0);
                if off == keep {
                    keep_res = res;
                }
                if res < best_res {
                    second_res = best_res;
                    best_res = res;
                    best_off = off;
                    best_g = g;
                    best_xx = xx;
                } else if res < second_res {
                    second_res = res;
                }
            }
            if best_xx < 1e-3 {
                continue; // app in silenzio: niente da confrontare
            }
            // App molto più bassa del resto (oltre 20 dB sotto, es. una scheda quasi muta mentre
            // suona Spotify): il confronto è dominato dall'altro audio e darebbe spostamenti a caso.
            // Non si decide niente: resta com'era finché non si sente abbastanza.
            if best_xx < total * 0.01 {
                continue;
            }
            // energia dell'app dentro il tutto; se non c'è quasi per niente si misura sulla sua
            // (così risulta "non si ritrova")
            let energy = if best_g >= 0.1 { best_xx * best_g * best_g } else { best_xx };
            let db = |r: f64| 10.0 * (energy / r.max(1e-12)).log10();
            // L'app si trova davvero nel tutto solo se uno spostamento spicca sugli altri (allineata
            // toglie la sua energia, gli altri la aggiungono), o se il migliore la toglie quasi
            // tutta (con musica molto regolare anche gli spostamenti vicini si somigliano).
            let found = second_res - best_res > energy * 0.5 || best_res < energy * 0.001;
            if found {
                tm.misses = 0;
            } else {
                tm.misses += 1;
            }
            if !found && c.trusted.load(Ordering::Acquire) && tm.misses < MISSES {
                // già agganciata: un controllo storto da solo non basta (resta com'è)
                self.timers.insert(c.pid, tm);
                continue;
            }
            if !found {
                // può essere spostata di una frazione di pacchetto (nessun pacchetto intero coincide):
                // prima di arrendersi si cerca campione per campione (al massimo ogni 5 s)
                if older(tm.fine, now, 5_000) {
                    if self.fine(c, end, n, pk, keep, keep_res, energy, rate)
                        || self.wide(c, end, n, keep, keep_res, energy, rate)
                    {
                        c.trusted.store(true, Ordering::Release);
                        self.timers.insert(c.pid, tm);
                        continue;
                    }
                    tm.fine = Some(now);
                }
                c.trusted.store(false, Ordering::Release);
                c.set_last_cancel(db(keep_res));
                if older(tm.lost, now, 10_000) {
                    tm.lost = Some(now);
                    log::add(format!(
                        "{}: il suo audio non si ritrova nel tutto (annullamento {} dB): senza EQ finché non torna · {}",
                        c.exe,
                        db(keep_res).round(),
                        where_is(&c.exe)
                    ));
                }
                self.timers.insert(c.pid, tm);
                continue;
            }
            c.set_last_cancel(db(keep_res));
            let better = best_off != keep && keep_res - best_res > energy * 0.5;
            if better && best_off == tm.cand {
                tm.cand_n += 1;
            } else if better {
                tm.cand = best_off;
                tm.cand_n = 1;
            } else {
                tm.cand_n = 0;
            }
            if !c.trusted.load(Ordering::Acquire) {
                // appena agganciata ma tolta poco (meno di 10 dB): con la musica uno spostamento sbagliato
                // può spiccare di poco e sembrare giusto. Prima si prova la ricerca larga (±150 ms)
                if best_res > energy * 0.1 && self.wide(c, end, n, keep, keep_res, energy, rate) {
                    c.trusted.store(true, Ordering::Release);
                    self.timers.insert(c.pid, tm);
                    continue;
                }
                // appena agganciata: si prende subito lo spostamento migliore e da qui si corregge
                if better {
                    c.offset.store(best_off, Ordering::Release);
                    c.set_last_cancel(db(best_res));
                }
                log::add(format!(
                    "{}: allineata{}, annullamento {} dB",
                    c.exe,
                    if better { format!(" (spostata di {} ms)", (best_off - keep) * 1000 / rate) } else { String::new() },
                    c.last_cancel().round()
                ));
                c.verified.store(ws, Ordering::Release);
                c.trusted.store(true, Ordering::Release);
            } else if better && pending {
                // dopo un buco di TUTTO che non era una perdita vera: lo spostamento giusto si
                // prende subito (intanto l'app era già senza correzione)
                c.offset.store(best_off, Ordering::Release);
                c.set_last_cancel(db(best_res));
                c.verified.store(ws, Ordering::Release);
                log::add(format!(
                    "{}: riallineata dopo un buco di tutto (spostata di {} ms), annullamento {} dB",
                    c.exe,
                    (best_off - keep) * 1000 / rate,
                    c.last_cancel().round()
                ));
            } else if better && tm.cand_n >= MISSES {
                // lo stesso spostamento è risultato migliore per MISSES controlli di fila: si prende
                c.offset.store(best_off, Ordering::Release);
                c.set_last_cancel(db(best_res));
                c.verified.store(ws, Ordering::Release);
                tm.cand_n = 0;
                log::add(format!(
                    "{}: sfasata di {} ms, riallineata: annullamento {} dB",
                    c.exe,
                    (best_off - keep) * 1000 / rate,
                    c.last_cancel().round()
                ));
            } else if better {
                // un controllo solo non basta (con altro audio forte può essere un caso): si aspetta
            } else {
                // allineata a pacchetti interi ma l'app non sparisce del tutto: resto udibile.
                // Succede quando è spostata di una frazione di pacchetto: si cerca campione per campione.
                c.verified.store(ws, Ordering::Release);
                let mut fixed = false;
                if c.last_cancel() < 40.0 && older(tm.fine, now, 5_000) {
                    fixed = self.fine(c, end, n, pk, keep, keep_res, energy, rate);
                    if !fixed {
                        tm.fine = Some(now);
                    }
                }
                if c.last_cancel() < 40.0 && !fixed && older(tm.low, now, 10_000) {
                    // può essere anche altro audio del PC insieme: solo registro
                    tm.low = Some(now);
                    log::add(format!(
                        "{}: annullamento scarso {} dB (resta un po' dell'originale, o suona altro audio insieme)",
                        c.exe,
                        c.last_cancel().round()
                    ));
                }
            }
            self.timers.insert(c.pid, tm);
        }
    }

    /// Ricerca fine: spostamenti di singoli campioni entro ±1 pacchetto. Si adotta solo se toglie
    /// davvero l'app (almeno metà della sua energia), così l'altro audio del PC non inganna.
    #[allow(clippy::too_many_arguments)]
    fn fine(&mut self, c: &Track, end: i64, n: usize, pk: i64, keep: i64, keep_res: f64, energy: f64, rate: i64) -> bool {
        let m = n + 2 * pk as usize;
        self.y.resize(m * 2, 0.0);
        // y[g] = app allo spostamento in uso, da pk campioni prima
        c.read(end - n as i64 - pk, &mut self.y, m, Some(keep));
        let (mut best_d, mut best_res) = (0i64, keep_res);
        for d in -pk..=pk {
            if d == 0 {
                continue;
            }
            let g0 = ((pk - d) * 2) as usize; // spostamento keep + d
            let mut res = 0.0f64;
            for i in 0..n * 2 {
                let v = (self.a[i] - self.y[g0 + i]) as f64;
                res += v * v;
                if res >= best_res {
                    break;
                }
            }
            if res < best_res {
                best_res = res;
                best_d = d;
            }
        }
        if best_d == 0 || keep_res - best_res <= energy * 0.5 {
            return false;
        }
        c.offset.store(keep + best_d, Ordering::Release);
        c.verified.store(end - n as i64, Ordering::Release);
        let db = 10.0 * (energy / best_res.max(1e-12)).log10();
        c.set_last_cancel(db);
        log::add(format!(
            "{}: sfasata di {} campioni ({:.1} ms), corretta: annullamento {} dB",
            c.exe,
            best_d,
            best_d as f64 * 1000.0 / rate as f64,
            db.round()
        ));
        true
    }

    /// Ricerca larga (±150 ms): l'orario dei pacchetti di TUTTO (loopback del CABLE) e quello delle
    /// catture per processo non coincidono sempre, e l'aggancio può cadere oltre i ±30 ms della
    /// ricerca normale. Prima a passi di 2,5 ms sulle versioni smussate, poi campione per campione
    /// attorno al migliore. Vale solo se spicca davvero sugli altri spostamenti.
    #[allow(clippy::too_many_arguments)]
    fn wide(&mut self, c: &Track, end: i64, n: usize, keep: i64, keep_res: f64, energy: f64, rate: i64) -> bool {
        let w = rate * 150 / 1000;
        let step = (rate / 400).max(1);
        let m = n + 2 * w as usize;
        self.y.resize(m * 2, 0.0);
        c.read(end - n as i64 - w, &mut self.y, m, Some(keep));
        let total: f64 = self.a.iter().map(|v| (*v as f64) * (*v as f64)).sum();
        let a = &self.a[..n * 2];
        let y = &self.y;
        let res_at = |d: i64| -> (f64, f64) {
            let g0 = ((w - d) * 2) as usize; // spostamento keep + d
            let (mut ax, mut xx) = (0.0f64, 0.0f64);
            for (p, q) in a.iter().zip(&y[g0..g0 + n * 2]) {
                ax += (*p as f64) * (*q as f64);
                xx += (*q as f64) * (*q as f64);
            }
            let g = if xx > 0.0 { (ax / xx).clamp(0.0, 1.2) } else { 1.0 };
            ((total - 2.0 * g * ax + g * g * xx).max(0.0), g)
        };
        // a passi grossi si confrontano le versioni smussate (media su `step` campioni, mono): così la
        // somiglianza non si perde tra un passo e l'altro anche con suoni molto acuti
        let smooth = |v: &[f32], len: usize| -> Vec<f32> {
            let mut out = vec![0f32; len];
            let mut acc = 0f32;
            for i in 0..len {
                acc += v[i * 2] + v[i * 2 + 1];
                if i >= step as usize {
                    acc -= v[(i - step as usize) * 2] + v[(i - step as usize) * 2 + 1];
                }
                out[i] = acc;
            }
            out
        };
        let sa = smooth(a, n);
        let sy = smooth(y, m);
        let saa: f64 = sa.iter().map(|v| (*v as f64) * (*v as f64)).sum();
        let mut coarse = (f64::MIN, 0i64);
        let mut all = Vec::with_capacity((2 * w / step + 1) as usize);
        let mut d = -w;
        while d <= w {
            let g0 = (w - d) as usize;
            let (mut ax, mut xx) = (0.0f64, 0.0f64);
            for (p, q) in sa.iter().zip(&sy[g0..g0 + n]) {
                ax += (*p as f64) * (*q as f64);
                xx += (*q as f64) * (*q as f64);
            }
            let rho = ax / (saa * xx).sqrt().max(1e-12);
            if rho > coarse.0 {
                coarse = (rho, d);
            }
            all.push(res_at(d).0);
            d += step;
        }
        let mut best = (res_at(coarse.1).0, coarse.1);
        all.sort_by(|a, b| a.total_cmp(b));
        let median = all[all.len() / 2];
        let (lo, hi) = ((best.1 - step).max(-w), (best.1 + step).min(w));
        for d in lo..=hi {
            let (r, _) = res_at(d);
            if r < best.0 {
                best = (r, d);
            }
        }
        let (best_res, best_d) = best;
        // vale solo se spicca: residuo sotto metà di quello tipico degli altri spostamenti (oltre 3 dB)
        // e molto meglio di quello in uso
        let _ = energy;
        if best_d == 0 || best_res > median * 0.5 || keep_res - best_res <= median * 0.25 {
            return false;
        }
        c.offset.store(keep + best_d, Ordering::Release);
        c.verified.store(end - n as i64, Ordering::Release);
        // annullamento = energia tolta rispetto a quella che resta
        let db = 10.0 * ((total - best_res).max(1e-12) / best_res.max(1e-12)).log10();
        c.set_last_cancel(db);
        log::add(format!(
            "{}: ritrovata spostata di {:.1} ms (ricerca larga): annullamento {} dB",
            c.exe,
            best_d as f64 * 1000.0 / rate as f64,
            db.round()
        ));
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::excl::ring::{Writer, HNS};

    fn signal(n: usize, seed: u32) -> Vec<f32> {
        let mut x = seed;
        (0..n * 2)
            .map(|_| {
                x = x.wrapping_mul(1664525).wrapping_add(1013904223);
                ((x >> 8) as f32 / (1u32 << 24) as f32 - 0.5) * 0.3
            })
            .collect()
    }

    /// TUTTO = app spostata di `shift` campioni + `other`; l'app è scritta senza spostamento
    fn setup(shift: usize, other: f32) -> (Arc<Track>, Arc<Track>) {
        setup_scaled(shift, other, 1.0)
    }

    /// come `setup`, con l'app nel tutto a volume `scale` (abbassata durante una chiamata)
    fn setup_scaled(shift: usize, other: f32, scale: f32) -> (Arc<Track>, Arc<Track>) {
        let rate = 48000u32;
        let frames = rate as usize * 2;
        let app_sig = signal(frames, 7);
        let noise = signal(frames, 99);
        let master = Track::new(0, "tutto", rate, true);
        let app = Track::new(5, "app.exe", rate, false);
        let mut all = vec![0f32; frames * 2];
        for f in 0..frames {
            for ch in 0..2 {
                let src = if f >= shift { app_sig[(f - shift) * 2 + ch] * scale } else { 0.0 };
                all[f * 2 + ch] = src + noise[f * 2 + ch] * other;
            }
        }
        let mut mw = Writer::new(Arc::clone(&master), None);
        let mut aw = Writer::new(Arc::clone(&app), None);
        let pkt = 480;
        for k in 0..frames / pkt {
            let q = k as i64 * pkt as i64 * HNS / rate as i64;
            mw.write(&all[k * pkt * 2..(k + 1) * pkt * 2], pkt, 0, q);
            aw.write(&app_sig[k * pkt * 2..(k + 1) * pkt * 2], pkt, 0, q);
        }
        (master, app)
    }

    #[test]
    fn aligned_app_is_trusted() {
        let (m, a) = setup(0, 0.0);
        let mut al = Aligner::new();
        al.check(&m, &[Arc::clone(&a)], 0, &|_| String::new());
        assert!(a.trusted.load(Ordering::Acquire));
        assert!(a.last_cancel() > 60.0);
    }

    #[test]
    fn after_a_false_gap_the_app_is_realigned_at_once() {
        // TUTTO ha lasciato un buco ma il pacchetto non era perso: l'app risulta 10 ms indietro
        let (m, a) = setup(480, 0.5);
        a.trusted.store(true, Ordering::Release);
        m.gap_at.store(1000, Ordering::Release);
        // prima del buco si corregge, dopo no finché non è ricontrollata
        assert!(a.usable(&m, 900));
        assert!(!a.usable(&m, 2000));
        assert!(a.pending(&m));
        let mut al = Aligner::new();
        al.check(&m, &[Arc::clone(&a)], 0, &|_| String::new());
        assert_eq!(a.offset.load(Ordering::Acquire), 480);
        assert!(a.trusted.load(Ordering::Acquire));
        assert!(!a.pending(&m));
        assert!(a.usable(&m, m.head()));
    }

    #[test]
    fn app_turned_down_during_a_call_is_still_found() {
        // Windows la abbassa dell'80% nel tutto, la sua cattura è a volume pieno
        let (m, a) = setup_scaled(480, 0.1, 0.2);
        let mut al = Aligner::new();
        al.check(&m, &[Arc::clone(&a)], 0, &|_| String::new());
        assert_eq!(a.offset.load(Ordering::Acquire), 480);
        assert!(a.trusted.load(Ordering::Acquire));
        al.check(&m, &[Arc::clone(&a)], 1000, &|_| String::new());
        assert!(a.trusted.load(Ordering::Acquire));
    }

    /// loopback del CABLE: l'app ci arriva ~92 ms dopo, oltre la ricerca normale (±30 ms)
    #[test]
    fn far_shift_is_found_by_wide_search() {
        let (m, a) = setup(4416, 0.3);
        let mut al = Aligner::new();
        al.check(&m, &[Arc::clone(&a)], 0, &|_| String::new());
        assert_eq!(a.offset.load(Ordering::Acquire), 4416);
        assert!(a.trusted.load(Ordering::Acquire));
        assert_eq!(m.learned.load(Ordering::Acquire), i64::MIN);
        al.check(&m, &[Arc::clone(&a)], 1000, &|_| String::new());
        assert_eq!(m.learned.load(Ordering::Acquire), 4416);
    }

    #[test]
    fn whole_packet_shift_is_found() {
        let (m, a) = setup(480, 0.5);
        let mut al = Aligner::new();
        al.check(&m, &[Arc::clone(&a)], 0, &|_| String::new());
        assert_eq!(a.offset.load(Ordering::Acquire), 480);
        assert!(a.trusted.load(Ordering::Acquire));
    }

    #[test]
    fn sub_packet_shift_is_fixed_by_fine_search() {
        let (m, a) = setup(137, 0.0);
        let mut al = Aligner::new();
        al.check(&m, &[Arc::clone(&a)], 0, &|_| String::new()); // si fida a pacchetti interi
        al.check(&m, &[Arc::clone(&a)], 1000, &|_| String::new()); // ricerca fine
        assert_eq!(a.offset.load(Ordering::Acquire), 137);
        assert!(a.last_cancel() > 60.0);
    }

    /// app 30 dB sotto l'altro audio: nessuna decisione (né spostamenti né "sfasata")
    #[test]
    fn very_quiet_app_is_left_alone() {
        let rate = 48000u32;
        let frames = rate as usize;
        let master = Track::new(0, "tutto", rate, true);
        let app = Track::new(5, "app.exe", rate, false);
        let loud = signal(frames, 3);
        let quiet: Vec<f32> = signal(frames, 4).iter().map(|v| v * 0.03).collect();
        let mix: Vec<f32> = loud.iter().zip(quiet.iter()).map(|(a, b)| a + b).collect();
        let mut mw = Writer::new(Arc::clone(&master), None);
        let mut aw = Writer::new(Arc::clone(&app), None);
        for k in 0..frames / 480 {
            let q = k as i64 * 480 * HNS / rate as i64;
            mw.write(&mix[k * 960..(k + 1) * 960], 480, 0, q);
            aw.write(&quiet[k * 960..(k + 1) * 960], 480, 0, q);
        }
        app.trusted.store(true, Ordering::Release);
        let mut al = Aligner::new();
        al.check(&master, &[Arc::clone(&app)], 0, &|_| String::new());
        assert!(app.trusted.load(Ordering::Acquire));
        assert_eq!(app.offset.load(Ordering::Acquire), 0);
    }

    #[test]
    fn app_missing_from_mix_is_not_trusted() {
        let rate = 48000u32;
        let frames = rate as usize;
        let master = Track::new(0, "tutto", rate, true);
        let app = Track::new(5, "app.exe", rate, false);
        let other = signal(frames, 3);
        let mine = signal(frames, 4);
        let mut mw = Writer::new(Arc::clone(&master), None);
        let mut aw = Writer::new(Arc::clone(&app), None);
        for k in 0..frames / 480 {
            let q = k as i64 * 480 * HNS / rate as i64;
            mw.write(&other[k * 960..(k + 1) * 960], 480, 0, q);
            aw.write(&mine[k * 960..(k + 1) * 960], 480, 0, q);
        }
        app.trusted.store(true, Ordering::Release);
        let mut al = Aligner::new();
        // un controllo storto da solo non le toglie l'EQ (con altro audio forte succede anche
        // allineata); dopo MISSES di fila sì
        for k in 0..MISSES as u64 - 1 {
            al.check(&master, &[Arc::clone(&app)], k * 1000, &|_| String::new());
            assert!(app.trusted.load(Ordering::Acquire));
        }
        al.check(&master, &[Arc::clone(&app)], MISSES as u64 * 1000, &|_| String::new());
        assert!(!app.trusted.load(Ordering::Acquire));
    }

    /// già agganciata, e uno spostamento vicino risulta migliore: si prende solo se vince MISSES
    /// controlli di fila (con altro audio forte uno vicino può vincere una volta per caso)
    #[test]
    fn better_offset_is_taken_only_after_consecutive_wins() {
        let (m, a) = setup(480, 0.5);
        a.trusted.store(true, Ordering::Release);
        let mut al = Aligner::new();
        for k in 0..MISSES as u64 - 1 {
            al.check(&m, &[Arc::clone(&a)], k * 1000, &|_| String::new());
            assert_eq!(a.offset.load(Ordering::Acquire), 0);
            assert!(a.trusted.load(Ordering::Acquire));
        }
        al.check(&m, &[Arc::clone(&a)], MISSES as u64 * 1000, &|_| String::new());
        assert_eq!(a.offset.load(Ordering::Acquire), 480);
        assert!(a.trusted.load(Ordering::Acquire));
    }
}
