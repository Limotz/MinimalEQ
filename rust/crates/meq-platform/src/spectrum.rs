//! Spettro dal vivo: 96 bande logaritmiche da 20 Hz a 20 kHz, livelli 0-255 (= -96..0 dB).
//! Porta di `SpectrumCapture` in `native/windows/Spectrum.cs` (stessa FFT, stesse bande).

pub const BANDS: usize = 96;
/// campioni per FFT: ~11,7 Hz di risoluzione a 48 kHz
pub const N: usize = 4096;
const FLOOR_DB: f64 = -96.0;
/// un fotogramma ogni 33 ms (~30 al secondo)
pub const FRAME_MS: u64 = 33;

pub struct Analyzer {
    ring: Vec<f32>,
    pos: usize,
    window: Vec<f64>,
    window_sum: f64,
    cos_t: Vec<f64>,
    sin_t: Vec<f64>,
    rev: Vec<usize>,
    re: Vec<f64>,
    im: Vec<f64>,
    power: Vec<f64>,
    rate: u32,
    edges: Vec<f64>,
}

impl Default for Analyzer {
    fn default() -> Self {
        Self::new()
    }
}

impl Analyzer {
    pub fn new() -> Self {
        let window: Vec<f64> =
            (0..N).map(|i| 0.5 - 0.5 * (2.0 * std::f64::consts::PI * i as f64 / (N - 1) as f64).cos()).collect();
        let window_sum = window.iter().sum();
        let bits = N.trailing_zeros();
        Self {
            ring: vec![0.0; N],
            pos: 0,
            window,
            window_sum,
            cos_t: (0..N / 2).map(|i| (-2.0 * std::f64::consts::PI * i as f64 / N as f64).cos()).collect(),
            sin_t: (0..N / 2).map(|i| (-2.0 * std::f64::consts::PI * i as f64 / N as f64).sin()).collect(),
            rev: (0..N).map(|i| i.reverse_bits() >> (usize::BITS - bits)).collect(),
            re: vec![0.0; N],
            im: vec![0.0; N],
            power: vec![0.0; N / 2],
            rate: 0,
            edges: Vec::new(),
        }
    }

    /// aggiunge audio a `channels` canali interlacciati (si fa la media: mono)
    pub fn push(&mut self, data: &[f32], channels: usize) {
        let ch = channels.max(1);
        for f in data.chunks_exact(ch) {
            self.ring[self.pos] = f.iter().sum::<f32>() / ch as f32;
            self.pos = (self.pos + 1) % N;
        }
    }

    /// silenzio (quando Windows non manda pacchetti, lo spettro deve scendere)
    pub fn push_zeros(&mut self, n: usize) {
        for _ in 0..n.min(N) {
            self.ring[self.pos] = 0.0;
            self.pos = (self.pos + 1) % N;
        }
    }

    /// un fotogramma dello spettro sugli ultimi `N` campioni
    pub fn frame(&mut self, rate: u32) -> Vec<u8> {
        if rate != self.rate {
            self.rate = rate;
            let lo = 20.0f64;
            let hi = 20000f64.min(rate as f64 / 2.0);
            self.edges = (0..=BANDS).map(|i| lo * (hi / lo).powf(i as f64 / BANDS as f64)).collect();
        }
        self.fft();
        (0..BANDS)
            .map(|b| {
                let db = self.band_db(self.edges[b], self.edges[b + 1]);
                ((db - FLOOR_DB) / -FLOOR_DB * 255.0).round().clamp(0.0, 255.0) as u8
            })
            .collect()
    }

    /// FFT radix-2 della finestra più recente; power[k] = ampiezza² normalizzata (sinusoide a fondo
    /// scala = 1)
    fn fft(&mut self) {
        for i in 0..N {
            let j = self.rev[i];
            self.re[j] = self.ring[(self.pos + i) % N] as f64 * self.window[i];
            self.im[j] = 0.0;
        }
        let mut size = 2;
        while size <= N {
            let half = size / 2;
            let step = N / size;
            for s in (0..N).step_by(size) {
                for k in 0..half {
                    let (wr, wi) = (self.cos_t[k * step], self.sin_t[k * step]);
                    let (a, b) = (s + k, s + k + half);
                    let tr = self.re[b] * wr - self.im[b] * wi;
                    let ti = self.re[b] * wi + self.im[b] * wr;
                    self.re[b] = self.re[a] - tr;
                    self.im[b] = self.im[a] - ti;
                    self.re[a] += tr;
                    self.im[a] += ti;
                }
            }
            size <<= 1;
        }
        let norm = 2.0 / self.window_sum;
        for k in 0..N / 2 {
            let (mr, mi) = (self.re[k] * norm, self.im[k] * norm);
            self.power[k] = mr * mr + mi * mi;
        }
    }

    /// banda: somma dell'energia dei suoi bin; le bande più strette di un bin (bassi) prendono il
    /// valore interpolato
    fn band_db(&self, f0: f64, f1: f64) -> f64 {
        let bin_hz = self.rate as f64 / N as f64;
        let k0 = (f0 / bin_hz).ceil() as usize;
        let k1 = (f1 / bin_hz).floor() as usize;
        let mut p = 0.0;
        if k1 >= k0 {
            for k in k0.max(1)..=k1.min(self.power.len() - 1) {
                p += self.power[k];
            }
        } else {
            let pos = (f0 * f1).sqrt() / bin_hz;
            let k = pos as usize;
            let t = pos - k as f64;
            if k + 1 < self.power.len() {
                p = self.power[k] * (1.0 - t) + self.power[k + 1] * t;
            }
        }
        if p > 1e-12 {
            10.0 * p.log10()
        } else {
            FLOOR_DB
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(freq: f64, rate: u32, n: usize, amp: f32) -> Vec<f32> {
        (0..n).map(|i| amp * (2.0 * std::f64::consts::PI * freq * i as f64 / rate as f64).sin() as f32).collect()
    }

    #[test]
    fn a_sine_lights_its_band_at_full_scale() {
        let mut a = Analyzer::new();
        a.push(&sine(1000.0, 48000, N, 1.0), 1);
        let s = a.frame(48000);
        let (peak, v) = s.iter().enumerate().max_by_key(|(_, v)| **v).unwrap();
        // banda che contiene 1 kHz
        let want = ((1000f64 / 20.0).ln() / (20000f64 / 20.0).ln() * BANDS as f64) as usize;
        assert!((peak as i64 - want as i64).abs() <= 1, "picco {peak}, atteso {want}");
        assert!(*v >= 250, "livello {v}");
        // lontano dalla sinusoide quasi niente
        assert!(s[5] < 60 && s[90] < 60);
    }

    #[test]
    fn silence_is_floor_and_stereo_is_averaged() {
        let mut a = Analyzer::new();
        a.push_zeros(N);
        assert!(a.frame(48000).iter().all(|v| *v == 0));
        // stessi campioni su due canali = stesso spettro del mono
        let m = sine(440.0, 48000, N, 0.5);
        let st: Vec<f32> = m.iter().flat_map(|v| [*v, *v]).collect();
        let mut b = Analyzer::new();
        b.push(&m, 1);
        let sm = b.frame(48000);
        let mut c = Analyzer::new();
        c.push(&st, 2);
        assert_eq!(sm, c.frame(48000));
    }
}
