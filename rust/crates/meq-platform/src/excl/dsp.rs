//! Calcoli del motore nuovo, senza nulla di Windows (si provano con `cargo test` ovunque):
//! filtri peaking RBJ (gli stessi di Equalizer APO) e ricampionatore per la deriva degli orologi.
//!
//! Tutto quello che gira nel thread audio lavora su memoria preparata prima: nessuna allocazione
//! mentre il suono scorre.

use meq_core::dsp::coeffs;
use meq_core::model::Band;

/// massimo numero di filtri in una catena (il profilo ne ha al massimo poche decine)
pub const MAX_STAGES: usize = 64;
/// blocco massimo filtrato in un colpo (i blocchi più lunghi si fanno a pezzi)
const CHUNK: usize = 2048;

/// Catena di filtri peaking + guadagno finale, pronta a una frequenza di campionamento.
#[derive(Debug, Clone, PartialEq)]
pub struct FilterSet {
    /// b0 b1 b2 a1 a2 (normalizzati su a0)
    c: Vec<[f64; 5]>,
    gain: f64,
    /// frame della dissolvenza quando si passa a questa catena da una con altri filtri (10 ms)
    fade: usize,
}

impl FilterSet {
    /// I filtri delle bande (campane, mensole, passa-alto…): i coefficienti sono quelli di
    /// `meq_core::dsp::coeffs`, gli stessi con cui l'interfaccia disegna la curva. Quelli che non
    /// cambiano niente (campana o mensola sotto 0,05 dB) si saltano
    pub fn new(filters: &[Band], gain_db: f64, rate: u32) -> Self {
        let c = filters
            .iter()
            .filter(|b| b.active() && b.freq.is_finite() && b.gain.is_finite())
            .take(MAX_STAGES)
            .map(|b| {
                let [b0, b1, b2, a0, a1, a2] = coeffs(b, rate as f64);
                [b0 / a0, b1 / a0, b2 / a0, a1 / a0, a2 / a0]
            })
            .collect();
        let gain = if gain_db.is_finite() { 10f64.powf(gain_db / 20.0) } else { 1.0 };
        Self { c, gain, fade: (rate as usize / 100).max(1) }
    }

    pub fn stages(&self) -> usize {
        self.c.len()
    }

    /// nessun filtro e guadagno 0 dB: non cambia niente
    pub fn identity(&self) -> bool {
        self.c.is_empty() && (self.gain - 1.0).abs() < 1e-6
    }
}

/// Lo stato di una catena per un flusso stereo. I filtri girano in doppia precisione con L e R
/// insieme (SSE2: due canali in un'istruzione) e una catena intera per volta sul blocco.
///
/// Quando arriva una catena con un altro numero di filtri (una banda che passa per 0 dB, un altro
/// profilo) lo stato vecchio non si può riusare. Azzerarlo dava uno scatto (misurato: un salto 45
/// volte quello normale), quindi, come fa Equalizer APO, per 10 ms girano tutte e due le catene,
/// la vecchia col suo stato e la nuova da zero, e si passa dall'una all'altra con una curva
/// morbida (coseno rialzato). Con lo stesso numero di filtri si tiene lo stato e basta: lì il
/// cambio è già liscio (muovere un cursore).
pub struct EqState {
    /// per stadio: z1 L, z1 R, z2 L, z2 R
    z: Box<[[f64; 4]; MAX_STAGES]>,
    /// catena con cui è stato calcolato lo stato (indirizzo): un'altra = stato da rifare
    last: usize,
    stages: usize,
    /// copia dei coefficienti in uso: alla catena dopo serve, e quella originale può sparire
    cur: Box<[[f64; 5]; MAX_STAGES]>,
    cur_gain: f64,
    /// la catena di prima, durante la dissolvenza, col suo stato
    old: Box<[[f64; 5]; MAX_STAGES]>,
    old_n: usize,
    old_gain: f64,
    z_old: Box<[[f64; 4]; MAX_STAGES]>,
    /// frame di dissolvenza già fatti, e quanti in tutto (0 = nessuna dissolvenza)
    fade_pos: usize,
    fade_len: usize,
    work: Box<[f64; CHUNK * 2]>,
    work_old: Box<[f64; CHUNK * 2]>,
}

impl Default for EqState {
    fn default() -> Self {
        Self::new()
    }
}

impl EqState {
    pub fn new() -> Self {
        Self {
            z: Box::new([[0.0; 4]; MAX_STAGES]),
            last: 0,
            stages: 0,
            cur: Box::new([[0.0; 5]; MAX_STAGES]),
            cur_gain: 1.0,
            old: Box::new([[0.0; 5]; MAX_STAGES]),
            old_n: 0,
            old_gain: 1.0,
            z_old: Box::new([[0.0; 4]; MAX_STAGES]),
            fade_pos: 0,
            fade_len: 0,
            work: Box::new([0.0; CHUNK * 2]),
            work_old: Box::new([0.0; CHUNK * 2]),
        }
    }

    /// si riparte da zero (filtro rimasto fermo: lo stato vecchio darebbe uno scatto)
    pub fn reset(&mut self) {
        self.last = 0;
        self.stages = 0;
        self.fade_len = 0;
        for z in self.z.iter_mut() {
            *z = [0.0; 4];
        }
    }

    /// filtra `s` (stereo interlacciato, `frames` frame) sul posto
    pub fn run(&mut self, f: &FilterSet, s: &mut [f32], frames: usize) {
        let key = f as *const FilterSet as usize;
        if key != self.last {
            let n = f.stages();
            if self.last != 0 && self.stages != n {
                // altri filtri: la catena in uso continua col suo stato e sfuma. Se ne stava già
                // sfumando una, resta quella (è ciò che si sente ancora) e si rifà solo la nuova
                if self.fade_len == 0 {
                    let m = self.stages;
                    self.old[..m].copy_from_slice(&self.cur[..m]);
                    self.z_old[..m].copy_from_slice(&self.z[..m]);
                    self.old_n = m;
                    self.old_gain = self.cur_gain;
                }
                self.fade_pos = 0;
                self.fade_len = f.fade;
            }
            // catena nuova con lo stesso numero di filtri: si tiene lo stato (niente scatti mentre
            // muovi un cursore); con un numero diverso la nuova parte da zero
            if self.last == 0 || self.stages != n {
                for z in self.z.iter_mut() {
                    *z = [0.0; 4];
                }
            }
            self.cur[..n].copy_from_slice(&f.c);
            self.cur_gain = f.gain;
            self.last = key;
            self.stages = n;
        }
        let mut done = 0;
        while done < frames {
            let n = (frames - done).min(CHUNK);
            let part = &mut s[done * 2..(done + n) * 2];
            for (w, x) in self.work.iter_mut().zip(part.iter()) {
                *w = *x as f64;
            }
            let fading = self.fade_len > 0;
            if fading {
                self.work_old[..n * 2].copy_from_slice(&self.work[..n * 2]);
                for k in 0..self.old_n {
                    biquad(&self.old[k], &mut self.z_old[k], &mut self.work_old[..n * 2]);
                }
            }
            for (k, c) in f.c.iter().enumerate() {
                biquad(c, &mut self.z[k], &mut self.work[..n * 2]);
            }
            let g = f.gain;
            if fading {
                let len = self.fade_len as f64;
                for (i, x) in part.chunks_exact_mut(2).enumerate() {
                    let p = (self.fade_pos + i) as f64;
                    let t = if p >= len { 1.0 } else { 0.5 * (1.0 - (std::f64::consts::PI * p / len).cos()) };
                    let (go, gn) = (self.old_gain * (1.0 - t), g * t);
                    x[0] = (self.work_old[i * 2] * go + self.work[i * 2] * gn) as f32;
                    x[1] = (self.work_old[i * 2 + 1] * go + self.work[i * 2 + 1] * gn) as f32;
                }
                self.fade_pos += n;
                if self.fade_pos >= self.fade_len {
                    self.fade_len = 0;
                }
            } else {
                for (x, w) in part.iter_mut().zip(self.work.iter()) {
                    *x = (*w * g) as f32;
                }
            }
            done += n;
        }
    }
}

/// uno stadio (forma diretta II trasposta) su tutto il blocco, L e R insieme
#[cfg(target_arch = "x86_64")]
fn biquad(c: &[f64; 5], z: &mut [f64; 4], w: &mut [f64]) {
    use std::arch::x86_64::*;
    // SSE2 c'è sempre sui processori a 64 bit
    unsafe {
        let b0 = _mm_set1_pd(c[0]);
        let b1 = _mm_set1_pd(c[1]);
        let b2 = _mm_set1_pd(c[2]);
        let a1 = _mm_set1_pd(c[3]);
        let a2 = _mm_set1_pd(c[4]);
        let mut z1 = _mm_loadu_pd(z.as_ptr());
        let mut z2 = _mm_loadu_pd(z.as_ptr().add(2));
        let p = w.as_mut_ptr();
        let mut i = 0;
        while i + 1 < w.len() {
            let x = _mm_loadu_pd(p.add(i));
            let y = _mm_add_pd(_mm_mul_pd(b0, x), z1);
            z1 = _mm_add_pd(_mm_sub_pd(_mm_mul_pd(b1, x), _mm_mul_pd(a1, y)), z2);
            z2 = _mm_sub_pd(_mm_mul_pd(b2, x), _mm_mul_pd(a2, y));
            _mm_storeu_pd(p.add(i), y);
            i += 2;
        }
        _mm_storeu_pd(z.as_mut_ptr(), z1);
        _mm_storeu_pd(z.as_mut_ptr().add(2), z2);
    }
}

#[cfg(not(target_arch = "x86_64"))]
fn biquad(c: &[f64; 5], z: &mut [f64; 4], w: &mut [f64]) {
    for fr in w.chunks_exact_mut(2) {
        for ch in 0..2 {
            let x = fr[ch];
            let y = c[0] * x + z[ch];
            z[ch] = c[1] * x - c[3] * y + z[ch + 2];
            z[ch + 2] = c[2] * x - c[4] * y;
            fr[ch] = y;
        }
    }
}

// ---------- ricampionatore ----------

/// campioni per lato del filtro di interpolazione
const HALF: usize = 16;
const TAPS: usize = HALF * 2;
const PHASES: usize = 512;

/// Interpolazione a banda limitata (sinc con finestra di Blackman-Harris, 32 punti, 512 fasi):
/// il rapporto resta vicino a 1 (al massimo ±1,5%) e serve solo a seguire la deriva tra gli
/// orologi di CABLE e dell'uscita vera, senza il "granuloso" dell'interpolazione lineare.
pub struct Resampler {
    /// PHASES+1 righe da TAPS coefficienti
    table: Vec<f32>,
    /// sorgente: HALF-1 campioni di storia prima della posizione di lettura
    fifo: Vec<f32>,
    len: usize,
    frac: f64,
}

impl Resampler {
    /// `max_block` = frame massimi per blocco d'uscita (si prepara la memoria una volta sola)
    pub fn new(max_block: usize) -> Self {
        let mut table = vec![0f32; (PHASES + 1) * TAPS];
        let cutoff = 0.97; // frazione di Nyquist: oltre 23 kHz a 48 kHz
        for p in 0..=PHASES {
            let t = p as f64 / PHASES as f64;
            let row = &mut table[p * TAPS..(p + 1) * TAPS];
            let mut sum = 0.0;
            let mut tmp = [0f64; TAPS];
            for (j, v) in tmp.iter_mut().enumerate() {
                // campione j = posizione (j - (HALF-1)) rispetto a quello prima del punto letto
                let x = j as f64 - (HALF as f64 - 1.0) - t;
                let s = if x.abs() < 1e-12 {
                    1.0
                } else {
                    let a = std::f64::consts::PI * cutoff * x;
                    a.sin() / a
                };
                // Blackman-Harris su [-HALF, HALF]
                let u = (x + HALF as f64) / (2.0 * HALF as f64);
                let w = if (0.0..=1.0).contains(&u) {
                    let k = 2.0 * std::f64::consts::PI * u;
                    0.35875 - 0.48829 * k.cos() + 0.14128 * (2.0 * k).cos() - 0.01168 * (3.0 * k).cos()
                } else {
                    0.0
                };
                *v = s * w;
                sum += *v;
            }
            for (r, v) in row.iter_mut().zip(tmp.iter()) {
                *r = (*v / sum) as f32; // guadagno 1 a frequenza zero, per ogni fase
            }
        }
        let cap = (max_block * 2 + TAPS * 2 + 64) * 2;
        let mut r = Self { table, fifo: vec![0f32; cap], len: 0, frac: 0.0 };
        r.reset();
        r
    }

    /// si riparte da zero (dopo uno scatto o un riaggancio)
    pub fn reset(&mut self) {
        for v in self.fifo.iter_mut() {
            *v = 0.0;
        }
        self.len = HALF - 1;
        self.frac = 0.0;
    }

    /// frame di sorgente già pronti oltre la posizione di lettura (per il conto dell'anticipo)
    pub fn pending(&self) -> f64 {
        (self.len - (HALF - 1)) as f64 - self.frac
    }

    /// quanta sorgente va aggiunta per produrre `frames` frame con `ratio`
    pub fn need(&self, frames: usize, ratio: f64) -> usize {
        let last = (self.frac + (frames as f64 - 1.0) * ratio).floor() as usize;
        let total = (HALF - 1) + last + HALF + 1;
        total.saturating_sub(self.len)
    }

    /// spazio dove scrivere `n` frame di sorgente nuova (poi `commit`)
    pub fn input(&mut self, n: usize) -> &mut [f32] {
        let n = n.min(self.fifo.len() / 2 - self.len);
        let s = self.len * 2;
        &mut self.fifo[s..s + n * 2]
    }

    pub fn commit(&mut self, n: usize) {
        self.len = (self.len + n).min(self.fifo.len() / 2);
    }

    /// produce `out.len()/2` frame; `ratio` > 1 consuma più sorgente (si recupera anticipo)
    pub fn process(&mut self, out: &mut [f32], ratio: f64) {
        let frames = out.len() / 2;
        for i in 0..frames {
            let pos = self.frac + i as f64 * ratio;
            let mut k = pos.floor() as usize;
            let mut t = pos - k as f64;
            // sorgente che manca (non dovrebbe succedere: `need` lo evita): si tiene l'ultima
            if k + TAPS > self.len {
                k = self.len.saturating_sub(TAPS);
                t = 0.0;
            }
            let pf = t * PHASES as f64;
            let pi = (pf as usize).min(PHASES - 1);
            let a = (pf - pi as f64) as f32;
            let r0 = &self.table[pi * TAPS..(pi + 1) * TAPS];
            let r1 = &self.table[(pi + 1) * TAPS..(pi + 2) * TAPS];
            let src = &self.fifo[k * 2..(k + TAPS) * 2];
            let (mut l, mut r) = (0f32, 0f32);
            for j in 0..TAPS {
                let h = r0[j] + (r1[j] - r0[j]) * a;
                l += src[j * 2] * h;
                r += src[j * 2 + 1] * h;
            }
            out[i * 2] = l;
            out[i * 2 + 1] = r;
        }
        self.frac += frames as f64 * ratio;
        let used = (self.frac.floor() as usize).min(self.len.saturating_sub(HALF - 1));
        if used > 0 {
            self.fifo.copy_within(used * 2..self.len * 2, 0);
            self.len -= used;
            self.frac -= used as f64;
        }
    }
}

/// Crossfeed per le cuffie. Con le casse ogni orecchio sente anche la cassa dell'altro lato, un po'
/// più piano, un po' dopo e senza acuti (la testa li ferma); in cuffia no, e i brani mixati molto
/// larghi (la batteria tutta da un lato) stancano. Qui la differenza tra i lati, S = L − R, passa
/// da un passa-basso del primo ordine a 700 Hz e in parte nell'altro orecchio:
///
///   L' = L − k·LP(S),   R' = R + k·LP(S)
///
/// È come mandare all'altro orecchio i bassi a −6 dB, con `k = g/(1+g)` e g = 0,5, tenendo il
/// totale: un suono al centro (L = R) resta identico al bit, e gli acuti restano dove sono. Il
/// passa-basso ritarda di ~0,23 ms, più o meno quanto il suono ci mette a girare attorno alla testa.
/// Si accende e si spegne sfumando in 50 ms, senza scatti; spento non tocca niente
pub struct Crossfeed {
    /// coefficiente del passa-basso
    a: f64,
    /// uscita del passa-basso (S filtrato)
    z: f64,
    k: f64,
    /// quanto è acceso adesso (0..1) e di quanto si muove a ogni frame
    w: f64,
    step: f64,
}

impl Crossfeed {
    pub const FC: f64 = 700.0;
    pub const FEED_DB: f64 = -6.0;

    pub fn new(rate: u32) -> Self {
        let rate = rate.max(8000) as f64;
        let g = 10f64.powf(Self::FEED_DB / 20.0);
        Self {
            a: 1.0 - (-2.0 * std::f64::consts::PI * Self::FC / rate).exp(),
            z: 0.0,
            k: g / (1.0 + g),
            w: 0.0,
            step: 1.0 / (0.05 * rate),
        }
    }

    /// `s` stereo interlacciato, sul posto
    pub fn run(&mut self, s: &mut [f32], on: bool) {
        let target = if on { 1.0 } else { 0.0 };
        if self.w == 0.0 && !on {
            self.z = 0.0;
            return;
        }
        for fr in s.chunks_exact_mut(2) {
            let (l, r) = (fr[0] as f64, fr[1] as f64);
            self.z += self.a * ((l - r) - self.z);
            if self.w < target {
                self.w = (self.w + self.step).min(1.0);
            } else if self.w > target {
                self.w = (self.w - self.step).max(0.0);
            }
            let c = self.k * self.w * self.z;
            fr[0] = (l - c) as f32;
            fr[1] = (r + c) as f32;
        }
    }

    pub fn reset(&mut self) {
        self.z = 0.0;
    }
}

/// Limitatore morbido sul mix finale: dove il suono supererebbe il massimo (più app forti
/// insieme, bassi alzati da un profilo) lo abbassa tutto insieme, sinistra e destra, invece di
/// tagliare le punte (il taglio netto gracchia). Scende subito, così non si supera mai il tetto,
/// e risale piano (~150 ms), così non "pompa". Sotto il tetto non fa niente: il suono resta
/// identico al bit
pub struct Limiter {
    /// tetto: −0,5 dBFS, un filo sotto il massimo per i convertitori che sforano tra un campione e l'altro
    ceil: f32,
    /// quanto risale a ogni campione verso 1
    release: f64,
    /// in f64: in f32 vicino a 1 i passi della risalita sono più piccoli della precisione e il
    /// guadagno restava fermo a −0,002 dB
    g: f64,
    /// da leggere e azzerare fuori dal ciclo: campioni in cui è intervenuto e il picco più alto
    pub hits: u32,
    pub peak: f32,
}

impl Limiter {
    pub const CEIL_DB: f32 = -0.5;

    pub fn new(rate: u32) -> Self {
        Self {
            ceil: 10f32.powf(Self::CEIL_DB / 20.0),
            release: 1.0 - (-1.0 / (0.15 * rate as f64)).exp(),
            g: 1.0,
            hits: 0,
            peak: 0.0,
        }
    }

    /// un frame stereo: restituisce (sinistra, destra) entro il tetto
    #[inline]
    pub fn run(&mut self, l: f32, r: f32) -> (f32, f32) {
        let p = l.abs().max(r.abs());
        let target = if p > self.ceil {
            self.hits += 1;
            self.peak = self.peak.max(p);
            (self.ceil / p) as f64
        } else {
            1.0
        };
        if target < self.g {
            self.g = target;
        } else {
            self.g += (target - self.g) * self.release;
            if self.g > 0.999_99 {
                self.g = 1.0;
            }
        }
        if self.g == 1.0 {
            return (l, r);
        }
        let g = self.g as f32;
        (l * g, r * g)
    }

    pub fn reset(&mut self) {
        self.g = 1.0;
    }
}

/// Quanto di un'app c'è davvero in TUTTO (1 = tutta; meno quando Windows o Discord la abbassano
/// durante una chiamata). Minimi quadrati tra TUTTO e la cattura dell'app, con le somme che
/// sbiadiscono in circa un secondo: su un blocco solo (10 ms) l'altro audio del PC (un gioco, il
/// browser) entra nella stima e la fa saltare da 0,2 a 1,2 (misurato su Spotify con altro audio
/// allo stesso volume), e il volume dell'app corretta andava su e giù. Così resta entro qualche
/// centesimo, e un'abbassata vera si segue in pochi secondi.
pub struct MixLevel {
    num: f64,
    den: f64,
    level: f32,
}

impl Default for MixLevel {
    fn default() -> Self {
        Self::new()
    }
}

impl MixLevel {
    /// costante di tempo delle somme, in secondi
    pub const TAU: f64 = 1.0;

    pub fn new() -> Self {
        Self { num: 0.0, den: 0.0, level: 1.0 }
    }

    pub fn reset(&mut self) {
        *self = Self::new();
    }

    pub fn level(&self) -> f32 {
        self.level
    }

    /// un blocco: `mix` (TUTTO) e `app` interlacciati e lunghi uguali; `secs` la sua durata
    pub fn update(&mut self, mix: &[f32], app: &[f32], secs: f64) -> f32 {
        let d = (-secs / Self::TAU).exp();
        let (mut num, mut den) = (0f64, 0f64);
        for (m, v) in mix.iter().zip(app.iter()) {
            num += (*m as f64) * (*v as f64);
            den += (*v as f64) * (*v as f64);
        }
        self.num = self.num * d + num;
        self.den = self.den * d + den;
        // con l'app in silenzio le somme si svuotano: il livello resta quello di prima
        if self.den > 1e-3 {
            self.level = (self.num / self.den).clamp(0.0, 1.0) as f32;
        }
        self.level
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meq_core::model::FilterKind;

    fn pk(freq: f64, gain: f64, q: f64) -> Band {
        Band { freq, gain, q, kind: FilterKind::Peak }
    }

    /// un passa-alto a 100 Hz nel motore: un tono a 30 Hz quasi sparisce, uno a 1 kHz passa intatto
    #[test]
    fn il_passa_alto_toglie_i_bassi_nel_motore() {
        let f = FilterSet::new(&[Band { freq: 100.0, gain: 0.0, q: 0.71, kind: FilterKind::HighPass }], 0.0, 48000);
        assert_eq!(f.stages(), 1, "senza guadagno, ma è un filtro vero");
        let level = |hz: f32| {
            let mut s: Vec<f32> = (0..48000 * 2)
                .map(|i| (std::f32::consts::TAU * hz * (i / 2) as f32 / 48000.0).sin() * 0.5)
                .collect();
            EqState::new().run(&f, &mut s, 48000);
            // ultimo mezzo secondo, a regime
            let tail = &s[48000..];
            (tail.iter().map(|v| v * v).sum::<f32>() / tail.len() as f32).sqrt() / (0.5 / 2f32.sqrt())
        };
        assert!(level(30.0) < 0.15, "30 Hz: {}", level(30.0));
        assert!((level(1000.0) - 1.0).abs() < 0.02, "1 kHz: {}", level(1000.0));
    }

    /// riferimento: la stessa formula del C#, campione per campione
    fn reference(f: &FilterSet, s: &mut [f32]) {
        let mut st = vec![0f64; f.stages() * 4];
        for fr in s.chunks_exact_mut(2) {
            let (mut l, mut r) = (fr[0] as f64, fr[1] as f64);
            for (k, c) in f.c.iter().enumerate() {
                let z = &mut st[k * 4..k * 4 + 4];
                let yl = c[0] * l + z[0];
                z[0] = c[1] * l - c[3] * yl + z[1];
                z[1] = c[2] * l - c[4] * yl;
                l = yl;
                let yr = c[0] * r + z[2];
                z[2] = c[1] * r - c[3] * yr + z[3];
                z[3] = c[2] * r - c[4] * yr;
                r = yr;
            }
            fr[0] = (l * f.gain) as f32;
            fr[1] = (r * f.gain) as f32;
        }
    }

    fn noise(n: usize) -> Vec<f32> {
        let mut x: u32 = 12345;
        (0..n)
            .map(|_| {
                x = x.wrapping_mul(1664525).wrapping_add(1013904223);
                (x >> 8) as f32 / (1u32 << 24) as f32 - 0.5
            })
            .collect()
    }

    #[test]
    fn filters_match_reference() {
        let f = FilterSet::new(&[pk(100.0, 6.0, 0.7), pk(1000.0, -4.0, 1.4), pk(8000.0, 3.0, 2.0)], -2.5, 48000);
        let src = noise(5000 * 2);
        let mut a = src.clone();
        let mut b = src.clone();
        reference(&f, &mut a);
        let mut st = EqState::new();
        // a pezzi di misura diversa: lo stato deve passare da un blocco all'altro
        st.run(&f, &mut b[..480 * 2], 480);
        st.run(&f, &mut b[480 * 2..], 4520);
        let err = a.iter().zip(b.iter()).map(|(x, y)| (x - y).abs()).fold(0f32, f32::max);
        assert!(err < 1e-6, "differenza {err}");
    }

    /// basso a 60 Hz, mezzo volume, stereo
    fn bass(frames: usize) -> Vec<f32> {
        (0..frames * 2).map(|i| (std::f32::consts::TAU * 60.0 * (i / 2) as f32 / 48000.0).sin() * 0.5).collect()
    }

    /// il salto più grande tra due campioni di fila (sinistra) nei frame `r`
    fn jump(s: &[f32], r: std::ops::Range<usize>) -> f32 {
        r.map(|i| (s[i * 2] - s[i * 2 - 2]).abs()).fold(0f32, f32::max)
    }

    fn shelf(gain: f64) -> Band {
        Band { freq: 100.0, gain, q: 0.71, kind: FilterKind::LowShelf }
    }

    /// Una banda che passa per 0 dB toglie un filtro dalla catena. Prima lo stato si azzerava e il
    /// basso faceva un salto 45 volte quello normale; ora si sfuma in 10 ms e non si sente niente.
    /// Finita la dissolvenza resta la catena nuova, identica a una partita da zero
    #[test]
    fn il_cambio_del_numero_di_filtri_non_scatta() {
        let a = FilterSet::new(&[shelf(6.0), pk(1000.0, 0.1, 1.0)], -6.0, 48000);
        let b = FilterSet::new(&[shelf(6.0), pk(1000.0, 0.0, 1.0)], -6.0, 48000);
        assert_eq!((a.stages(), b.stages()), (2, 1));
        let src = bass(9600);
        let mut s = src.clone();
        let mut st = EqState::new();
        st.run(&a, &mut s[..4800 * 2], 4800);
        // a blocchi da 128: la dissolvenza (480 frame) passa da un blocco all'altro
        for k in 0..(4800 / 128) {
            let r = (4800 + k * 128) * 2..(4800 + (k + 1) * 128) * 2;
            st.run(&b, &mut s[r], 128);
        }
        let tail = 4800 + (4800 / 128) * 128;
        st.run(&b, &mut s[tail * 2..], 9600 - tail);
        let normal = jump(&s, 2000..4790);
        let at = jump(&s, 4790..5400);
        assert!(at < normal * 1.2, "salto normale {normal}, al cambio {at}");
        // dopo la dissolvenza: come la catena nuova partita da zero allo stesso punto
        let mut want = src[4800 * 2..].to_vec();
        EqState::new().run(&b, &mut want, 4800);
        let err = s[6000 * 2..].iter().zip(&want[1200 * 2..]).map(|(x, y)| (x - y).abs()).fold(0f32, f32::max);
        assert!(err < 1e-6, "differenza dopo la dissolvenza {err}");
    }

    /// un altro cambio a metà dissolvenza (cursore che torna indietro): niente scatti né NaN
    #[test]
    fn un_cambio_a_meta_dissolvenza_resta_liscio() {
        let a = FilterSet::new(&[shelf(6.0), pk(1000.0, 0.1, 1.0)], -6.0, 48000);
        let b = FilterSet::new(&[shelf(6.0)], -6.0, 48000);
        let c = FilterSet::new(&[shelf(6.0), pk(1000.0, 0.2, 1.0)], -6.0, 48000);
        let mut s = bass(9600);
        let mut st = EqState::new();
        st.run(&a, &mut s[..4800 * 2], 4800);
        st.run(&b, &mut s[4800 * 2..5000 * 2], 200);
        st.run(&c, &mut s[5000 * 2..], 4600);
        assert!(s.iter().all(|v| v.is_finite()));
        let normal = jump(&s, 2000..4790);
        let at = jump(&s, 4790..6000);
        assert!(at < normal * 1.2, "salto normale {normal}, ai cambi {at}");
    }

    #[test]
    fn identity_and_skip() {
        assert!(FilterSet::new(&[pk(1000.0, 0.01, 1.0)], 0.0, 48000).identity());
        assert!(!FilterSet::new(&[], -1.0, 48000).identity());
        // oltre Nyquist non esplode
        let f = FilterSet::new(&[pk(30000.0, 6.0, 1.0)], 0.0, 44100);
        let mut s = noise(2000);
        EqState::new().run(&f, &mut s, 1000);
        assert!(s.iter().all(|v| v.is_finite()));
    }

    /// seno a 1 kHz attraverso il ricampionatore con un rapporto leggermente diverso da 1:
    /// ampiezza e forma restano quelle (errore molto sotto l'udibile)
    #[test]
    fn resampler_keeps_sine() {
        let rate = 48000.0;
        let ratio = 1.0015;
        let mut rs = Resampler::new(480);
        let mut t_in = 0usize;
        let mut out = vec![0f32; 480 * 2];
        let mut max_err = 0f32;
        let mut produced = 0usize;
        for block in 0..200 {
            let need = rs.need(480, ratio);
            let buf = rs.input(need);
            for i in 0..need {
                let v = (2.0 * std::f64::consts::PI * 1000.0 * (t_in + i) as f64 / rate).sin() as f32 * 0.5;
                buf[i * 2] = v;
                buf[i * 2 + 1] = -v;
            }
            rs.commit(need);
            t_in += need;
            rs.process(&mut out, ratio);
            if block > 10 {
                // l'uscita i corrisponde alla sorgente nel punto (produced+i)*ratio
                for i in 0..480 {
                    let pos = (produced + i) as f64 * ratio;
                    let want = (2.0 * std::f64::consts::PI * 1000.0 * pos / rate).sin() as f32 * 0.5;
                    max_err = max_err.max((out[i * 2] - want).abs()).max((out[i * 2 + 1] + want).abs());
                }
            }
            produced += 480;
        }
        assert!(max_err < 2e-3, "errore {max_err}");
    }

    #[test]
    fn resampler_pending_tracks_input() {
        let mut rs = Resampler::new(480);
        assert_eq!(rs.pending(), 0.0);
        let n = rs.need(480, 1.0);
        rs.input(n);
        rs.commit(n);
        assert!(rs.pending() >= 480.0);
        let mut out = vec![0f32; 960];
        rs.process(&mut out, 1.0);
        assert!(rs.pending() >= 0.0 && rs.pending() < 480.0);
    }

    fn tone(hz: f32, frames: usize, l: f32, r: f32) -> Vec<f32> {
        (0..frames * 2)
            .map(|i| (std::f32::consts::TAU * hz * (i / 2) as f32 / 48000.0).sin() * if i % 2 == 0 { l } else { r })
            .collect()
    }

    fn rms(s: &[f32], ch: usize) -> f32 {
        let v: Vec<f32> = s.chunks_exact(2).map(|f| f[ch]).collect();
        (v.iter().map(|x| x * x).sum::<f32>() / v.len() as f32).sqrt()
    }

    /// Crossfeed: un suono tutto a sinistra arriva anche a destra, i bassi 6 dB più piano e gli acuti
    /// quasi per niente; un suono al centro resta identico; spento non tocca niente
    #[test]
    fn il_crossfeed_passa_i_bassi_all_altro_orecchio() {
        let db = |x: f32| 20.0 * x.log10();
        let side = |hz: f32| {
            let mut s = tone(hz, 48000, 0.5, 0.0);
            let mut cf = Crossfeed::new(48000);
            cf.run(&mut s, true);
            let tail = &s[24000 * 2..];
            db(rms(tail, 1)) - db(rms(tail, 0))
        };
        let (low, high) = (side(60.0), side(10000.0));
        assert!((low + 6.0).abs() < 0.3, "60 Hz dall'altra parte: {low} dB");
        assert!(high < -25.0, "10 kHz dall'altra parte: {high} dB");
        // al centro: identico
        let src = tone(100.0, 4800, 0.5, 0.5);
        let mut s = src.clone();
        let mut cf = Crossfeed::new(48000);
        cf.run(&mut s, true);
        assert_eq!(s, src);
        // spento: identico, anche un suono tutto da un lato
        let src = tone(100.0, 4800, 0.5, 0.0);
        let mut s = src.clone();
        Crossfeed::new(48000).run(&mut s, false);
        assert_eq!(s, src);
    }

    /// acceso e spento a metà brano: nessun salto più grande di quelli normali
    #[test]
    fn il_crossfeed_si_accende_senza_scatti() {
        let mut s = tone(60.0, 19200, 0.5, -0.2);
        let mut cf = Crossfeed::new(48000);
        cf.run(&mut s[..4800 * 2], false);
        cf.run(&mut s[4800 * 2..9600 * 2], true);
        cf.run(&mut s[9600 * 2..], false);
        let jump = |ch: usize, r: std::ops::Range<usize>| r.map(|i| (s[i * 2 + ch] - s[i * 2 - 2 + ch]).abs()).fold(0f32, f32::max);
        for ch in 0..2 {
            let normal = jump(ch, 100..4790);
            let at = jump(ch, 4790..19199);
            assert!(at < normal * 1.1, "lato {ch}: normale {normal}, ai cambi {at}");
        }
    }

    /// sotto il tetto il suono passa identico; sopra non supera mai il tetto, e dopo il picco
    /// torna a guadagno pieno (esatto, al bit) entro un paio di secondi
    #[test]
    fn il_limitatore_tiene_sotto_il_tetto_e_poi_si_rilascia() {
        let rate = 48000;
        let mut lim = Limiter::new(rate);
        let ceil = 10f32.powf(Limiter::CEIL_DB / 20.0);
        let tone = |i: usize, a: f32| a * (2.0 * std::f32::consts::PI * 1000.0 * i as f32 / rate as f32).sin();
        for i in 0..4800 {
            let x = tone(i, 0.5);
            assert_eq!(lim.run(x, -x), (x, -x));
        }
        assert_eq!(lim.hits, 0);
        // 6 dB sopra il massimo per mezzo secondo
        for i in 0..24000 {
            let x = tone(i, 2.0);
            let (l, r) = lim.run(x, x * 0.5);
            assert!(l.abs() <= ceil + 1e-6 && r.abs() <= ceil + 1e-6, "{l} {r}");
        }
        assert!(lim.hits > 0 && lim.peak > 1.9);
        for i in 0..96000 {
            lim.run(tone(i, 0.5), 0.0);
        }
        let x = tone(12, 0.5);
        assert_eq!(lim.run(x, 0.0).0, x);
    }

    /// rumore deterministico (generatore congruenziale), valori in -1..1
    fn lcg(seed: &mut u64) -> f32 {
        *seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((*seed >> 40) as f32 / (1u64 << 23) as f32) - 1.0
    }

    /// altro audio allo stesso volume dell'app: la stima resta vicina a 1 (prima saltava tra 0,2 e 1,2);
    /// poi Windows abbassa l'app all'80%: la stima ci arriva in pochi secondi
    #[test]
    fn mix_level_ignores_other_audio_and_follows_a_real_duck() {
        let (mut s1, mut s2) = (1u64, 2u64);
        let mut ml = MixLevel::new();
        let blk = 480;
        let (mut app, mut mix) = (vec![0f32; blk * 2], vec![0f32; blk * 2]);
        let mut run = |ml: &mut MixLevel, secs: usize, true_lv: f32| -> (f32, f32) {
            let (mut lo, mut hi) = (f32::MAX, f32::MIN);
            for _ in 0..secs * 100 {
                for i in 0..blk * 2 {
                    app[i] = lcg(&mut s1) * 0.3;
                    mix[i] = app[i] * true_lv + lcg(&mut s2) * 0.3;
                }
                let l = ml.update(&mix, &app, 0.01);
                lo = lo.min(l);
                hi = hi.max(l);
            }
            (lo, hi)
        };
        run(&mut ml, 1, 1.0);
        let (lo, hi) = run(&mut ml, 10, 1.0);
        assert!(lo > 0.9 && hi <= 1.0, "stima tra {lo} e {hi}");
        run(&mut ml, 5, 0.2);
        let (lo, hi) = run(&mut ml, 5, 0.2);
        assert!(lo > 0.1 && hi < 0.3, "abbassata: stima tra {lo} e {hi}");
        // app in silenzio: il livello resta quello di prima
        let before = ml.level();
        for _ in 0..1000 {
            ml.update(&[0.0; 960], &[0.0; 960], 0.01);
        }
        assert_eq!(ml.level(), before);
    }
}
