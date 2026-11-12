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
        Self { c, gain }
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
pub struct EqState {
    /// per stadio: z1 L, z1 R, z2 L, z2 R
    z: Box<[[f64; 4]; MAX_STAGES]>,
    /// catena con cui è stato calcolato lo stato (indirizzo): un'altra = stato da rifare
    last: usize,
    stages: usize,
    work: Box<[f64; CHUNK * 2]>,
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
            work: Box::new([0.0; CHUNK * 2]),
        }
    }

    /// si riparte da zero (filtro rimasto fermo: lo stato vecchio darebbe uno scatto)
    pub fn reset(&mut self) {
        self.last = 0;
        self.stages = 0;
        for z in self.z.iter_mut() {
            *z = [0.0; 4];
        }
    }

    /// filtra `s` (stereo interlacciato, `frames` frame) sul posto
    pub fn run(&mut self, f: &FilterSet, s: &mut [f32], frames: usize) {
        let key = f as *const FilterSet as usize;
        if key != self.last {
            // catena nuova con lo stesso numero di filtri: si tiene lo stato (niente scatti mentre
            // muovi un cursore); con un numero diverso si riparte da zero
            if self.last == 0 || self.stages != f.stages() {
                for z in self.z.iter_mut() {
                    *z = [0.0; 4];
                }
            }
            self.last = key;
            self.stages = f.stages();
        }
        let mut done = 0;
        while done < frames {
            let n = (frames - done).min(CHUNK);
            let part = &mut s[done * 2..(done + n) * 2];
            for (w, x) in self.work.iter_mut().zip(part.iter()) {
                *w = *x as f64;
            }
            for (k, c) in f.c.iter().enumerate() {
                biquad(c, &mut self.z[k], &mut self.work[..n * 2]);
            }
            let g = f.gain;
            for (x, w) in part.iter_mut().zip(self.work.iter()) {
                *x = (*w * g) as f32;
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
}
