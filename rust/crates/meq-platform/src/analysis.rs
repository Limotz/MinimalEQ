//! Analisi intelligente: dall'audio di una sola app (mono, 48 kHz) lo spettro medio sulle 10 bande
//! dell'EQ, il riconoscimento del tipo di audio e i profili proposti per ogni obiettivo.
//! Porta di `BandAnalyzer` in `native/windows/Analysis.cs` (stessi numeri).

use meq_core::api::{AnalysisGoal, AnalysisMsg, AnalysisProposal};
use std::collections::BTreeMap;

pub const RATE: u32 = 48000;
const N: usize = 8192;
const HOP: usize = 4096;
const SILENCE_DB: f64 = -55.0;
const FREQS: [f64; 10] = [31.0, 62.0, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0, 16000.0];
/// l'ascolto si chiude da solo dopo 10 minuti utili
pub const MAX_SECONDS: f64 = 600.0;

/// spettro medio (energia per ottava) di un mix commerciale ben bilanciato: il riferimento verso
/// cui correggere
const REFERENCE: [f64; 10] = [-3.0, 1.0, 1.0, 0.0, 0.0, -1.0, -2.5, -4.0, -6.0, -11.0];

const MUSIC_APPS: &[&str] = &[
    "spotify.exe",
    "music.ui.exe",
    "applemusic.exe",
    "itunes.exe",
    "tidal.exe",
    "deezer.exe",
    "amazon music.exe",
    "foobar2000.exe",
    "musicbee.exe",
    "aimp.exe",
    "winamp.exe",
    "youtube music desktop app.exe",
    "qobuz.exe",
];

/// carattere aggiunto da ciascun obiettivo, sopra la correzione
fn style(g: AnalysisGoal) -> [f64; 10] {
    match g {
        AnalysisGoal::Competitive => [-4.0, -3.0, -1.5, -1.0, 0.0, 0.0, 2.0, 3.5, 2.0, 0.0],
        AnalysisGoal::Cinematic => [3.0, 3.5, 2.0, 0.0, -0.5, -0.5, 0.0, 0.5, 1.5, 1.0],
        _ => [0.0; 10],
    }
}

pub struct BandAnalyzer {
    ring: Vec<f32>,
    filled: usize,
    since_hop: usize,
    window: Vec<f64>,
    lo: [usize; 10],
    hi: [usize; 10],
    re: Vec<f64>,
    im: Vec<f64>,
    shape_sum: [f64; 10],
    live: [f64; 10],
    frames: u32,
    silent: u32,
    transients: u32,
    level_sum: f64,
    level_sq: f64,
    voice_sum: f64,
    prev_high: f64,
}

impl Default for BandAnalyzer {
    fn default() -> Self {
        Self::new()
    }
}

impl BandAnalyzer {
    pub fn new() -> Self {
        let hz = RATE as f64 / N as f64;
        let (mut lo, mut hi) = ([0usize; 10], [0usize; 10]);
        for b in 0..10 {
            let f_lo = if b == 0 { 22.0 } else { (FREQS[b - 1] * FREQS[b]).sqrt() };
            let f_hi = if b == 9 { 20000.0 } else { (FREQS[b] * FREQS[b + 1]).sqrt() };
            lo[b] = ((f_lo / hz).round() as usize).max(1);
            hi[b] = ((f_hi / hz).round() as usize).min(N / 2 - 1);
        }
        Self {
            ring: vec![0.0; N],
            filled: 0,
            since_hop: 0,
            window: (0..N).map(|i| 0.5 - 0.5 * (2.0 * std::f64::consts::PI * i as f64 / (N - 1) as f64).cos()).collect(),
            lo,
            hi,
            re: vec![0.0; N],
            im: vec![0.0; N],
            shape_sum: [0.0; 10],
            live: [-60.0; 10],
            frames: 0,
            silent: 0,
            transients: 0,
            level_sum: 0.0,
            level_sq: 0.0,
            voice_sum: 0.0,
            prev_high: f64::NAN,
        }
    }

    pub fn useful_seconds(&self) -> f64 {
        self.frames as f64 * HOP as f64 / RATE as f64
    }

    pub fn total_seconds(&self) -> f64 {
        (self.frames + self.silent) as f64 * HOP as f64 / RATE as f64
    }

    pub fn live(&self) -> Vec<f64> {
        self.live.to_vec()
    }

    /// forma media dello spettro misurato (dB relativi, media 0 sulle bande centrali)
    pub fn shape(&self) -> [f64; 10] {
        let mut s = [0.0; 10];
        if self.frames == 0 {
            return s;
        }
        for b in 0..10 {
            s[b] = self.shape_sum[b] / self.frames as f64;
        }
        let mid = (s[3] + s[4] + s[5] + s[6] + s[7]) / 5.0;
        for v in s.iter_mut() {
            *v -= mid;
        }
        s
    }

    /// campioni mono a 48 kHz
    pub fn add(&mut self, samples: &[f32]) {
        for &v in samples {
            self.ring[self.filled % N] = v;
            self.filled += 1;
            self.since_hop += 1;
            if self.since_hop >= HOP && self.filled >= N {
                self.since_hop = 0;
                self.frame(self.filled % N);
            }
        }
        if self.filled > 1 << 30 {
            self.filled = self.filled % N + N;
        }
    }

    fn frame(&mut self, end: usize) {
        let mut sum_sq = 0.0;
        for i in 0..N {
            let v = self.ring[(end + i) % N] as f64;
            sum_sq += v * v;
            self.re[i] = v * self.window[i];
            self.im[i] = 0.0;
        }
        let rms_db = 10.0 * (sum_sq / N as f64 + 1e-20).log10();
        if rms_db < SILENCE_DB {
            self.silent += 1;
            return;
        }
        fft(&mut self.re, &mut self.im);
        let mut band = [0.0f64; 10];
        let mut total = 0.0;
        let hz = RATE as f64 / N as f64;
        for b in 0..10 {
            let s: f64 = (self.lo[b]..=self.hi[b]).map(|k| self.re[k] * self.re[k] + self.im[k] * self.im[k]).sum();
            band[b] = s;
            total += s;
        }
        let voice: f64 = ((250.0 / hz) as usize..=(4000.0 / hz) as usize)
            .map(|k| self.re[k] * self.re[k] + self.im[k] * self.im[k])
            .sum();
        if total <= 0.0 {
            self.silent += 1;
            return;
        }
        self.frames += 1;
        for b in 0..10 {
            let db = 10.0 * (band[b] / total + 1e-12).log10();
            self.shape_sum[b] += db;
            self.live[b] = self.live[b] * 0.6 + db * 0.4;
        }
        self.level_sum += rms_db;
        self.level_sq += rms_db * rms_db;
        self.voice_sum += voice / total;
        // colpi improvvisi negli acuti (passi, spari, impatti): salto di almeno 6 dB tra un
        // fotogramma e l'altro
        let high = 10.0 * (band[6] + band[7] + band[8] + 1e-20).log10();
        if !self.prev_high.is_nan() && high - self.prev_high > 6.0 {
            self.transients += 1;
        }
        self.prev_high = high;
    }

    /// che tipo di audio è (e l'obiettivo che gli si addice)
    pub fn recognize(&self, exe: &str) -> (AnalysisGoal, &'static str) {
        if MUSIC_APPS.contains(&exe.to_lowercase().as_str()) {
            return (AnalysisGoal::Balanced, "musica");
        }
        if self.frames == 0 {
            return (AnalysisGoal::Balanced, "audio");
        }
        let f = self.frames as f64;
        let secs = f * HOP as f64 / RATE as f64;
        let mean = self.level_sum / f;
        let dyn_ = (self.level_sq / f - mean * mean).max(0.0).sqrt();
        let gaps = self.silent as f64 / (self.frames + self.silent) as f64;
        let hits = self.transients as f64 / secs;
        let voice = self.voice_sum / f;
        if hits > 0.8 || (dyn_ > 7.0 && gaps > 0.1) {
            return (AnalysisGoal::Competitive, "gioco con molti effetti");
        }
        if voice > 0.55 && dyn_ > 4.0 {
            return (AnalysisGoal::Cinematic, "film o gioco con molti dialoghi");
        }
        if dyn_ < 4.5 {
            return (AnalysisGoal::Balanced, "musica");
        }
        (AnalysisGoal::Cinematic, "gioco o film")
    }

    pub fn compute(&self, goal: AnalysisGoal, exe: &str) -> Option<AnalysisProposal> {
        if self.useful_seconds() <= 0.0 {
            return None;
        }
        let (goal, what) = if goal == AnalysisGoal::Smart {
            let (g, w) = self.recognize(exe);
            (g, Some(w.to_string()))
        } else {
            (goal, None)
        };
        let m = self.shape();
        let mut diff = [0.0; 10];
        for b in 0..10 {
            diff[b] = REFERENCE[b] - m[b];
        }
        let anchor = (diff[3] + diff[4] + diff[5] + diff[6] + diff[7]) / 5.0;
        for d in diff.iter_mut() {
            *d -= anchor;
        }
        // correzione parziale e morbida: avvicina al riferimento senza stravolgere il mix
        let mut smooth = [0.0; 10];
        for b in 0..10usize {
            let (l, c, r) = (diff[b.saturating_sub(1)], diff[b], diff[(b + 1).min(9)]);
            smooth[b] = 0.5 * (0.25 * l + 0.5 * c + 0.25 * r);
        }
        smooth[0] = smooth[0].min(3.0); // niente rimbombo nei sub-bassi
        smooth[9] = smooth[9].min(3.0); // molti audio compressi non hanno nulla sopra i 16 kHz
        let st = style(goal);
        let gains = (0..10).map(|b| ((smooth[b] + st[b]).clamp(-6.0, 6.0) * 2.0).round() / 2.0).collect();
        Some(AnalysisProposal { gains, goal, recognized: what })
    }

    /// stato dal vivo per l'interfaccia
    pub fn listen_msg(&self) -> AnalysisMsg {
        let r2 = |v: f64| (v * 100.0).round() / 100.0;
        AnalysisMsg::Listen {
            useful: r2(self.useful_seconds()),
            total: r2(self.total_seconds()),
            live: self.live.iter().map(|v| r2(*v)).collect(),
            avg: (self.useful_seconds() > 3.0).then(|| self.shape().iter().map(|v| r2(*v)).collect()),
        }
    }

    /// i profili per tutti gli obiettivi: cambiarlo dopo non richiede altro
    pub fn result_msg(&self, exe: &str) -> AnalysisMsg {
        let mut results = BTreeMap::new();
        for (id, g) in [
            ("smart", AnalysisGoal::Smart),
            ("balanced", AnalysisGoal::Balanced),
            ("competitive", AnalysisGoal::Competitive),
            ("cinematic", AnalysisGoal::Cinematic),
        ] {
            if let Some(r) = self.compute(g, exe) {
                results.insert(id.to_string(), r);
            }
        }
        AnalysisMsg::Result { useful: (self.useful_seconds() * 100.0).round() / 100.0, results }
    }
}

fn fft(re: &mut [f64], im: &mut [f64]) {
    let n = re.len();
    let mut j = 0;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j ^= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= n {
        let ang = -2.0 * std::f64::consts::PI / len as f64;
        let (wr, wi) = (ang.cos(), ang.sin());
        for i in (0..n).step_by(len) {
            let (mut cr, mut ci) = (1.0f64, 0.0f64);
            for k in 0..len / 2 {
                let (a, b) = (i + k, i + k + len / 2);
                let tr = re[b] * cr - im[b] * ci;
                let ti = re[b] * ci + im[b] * cr;
                re[b] = re[a] - tr;
                im[b] = im[a] - ti;
                re[a] += tr;
                im[a] += ti;
                let ncr = cr * wr - ci * wi;
                ci = cr * wi + ci * wr;
                cr = ncr;
            }
        }
        len <<= 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn noise(n: usize, seed: u32, amp: f32) -> Vec<f32> {
        let mut x = seed;
        (0..n)
            .map(|_| {
                x = x.wrapping_mul(1664525).wrapping_add(1013904223);
                ((x >> 8) as f32 / (1u32 << 24) as f32 - 0.5) * amp
            })
            .collect()
    }

    #[test]
    fn silence_is_not_useful() {
        let mut a = BandAnalyzer::new();
        a.add(&vec![0.0; RATE as usize * 2]);
        assert_eq!(a.useful_seconds(), 0.0);
        assert!(a.total_seconds() > 1.5);
        assert!(a.compute(AnalysisGoal::Balanced, "x.exe").is_none());
    }

    #[test]
    fn white_noise_is_bright_so_the_proposal_cuts_highs() {
        // il rumore bianco ha molta più energia negli acuti del riferimento
        let mut a = BandAnalyzer::new();
        a.add(&noise(RATE as usize * 4, 3, 0.5));
        assert!(a.useful_seconds() > 3.0);
        let s = a.shape();
        assert!(s[9] > s[1] + 20.0, "forma {s:?}");
        let p = a.compute(AnalysisGoal::Balanced, "x.exe").unwrap();
        assert_eq!(p.gains.len(), 10);
        assert!(p.gains[8] < 0.0 && p.gains[1] > 0.0, "guadagni {:?}", p.gains);
        assert!(p.gains.iter().all(|g| (-6.0..=6.0).contains(g) && (g * 2.0).fract() == 0.0));
    }

    #[test]
    fn music_apps_are_recognized_by_name() {
        let a = BandAnalyzer::new();
        assert_eq!(a.recognize("Spotify.exe"), (AnalysisGoal::Balanced, "musica"));
        let mut b = BandAnalyzer::new();
        b.add(&noise(RATE as usize * 2, 9, 0.5));
        let AnalysisMsg::Result { results, .. } = b.result_msg("spotify.exe") else { panic!() };
        assert_eq!(results.len(), 4);
        assert_eq!(results["smart"].goal, AnalysisGoal::Balanced);
        assert_eq!(results["smart"].recognized.as_deref(), Some("musica"));
        assert_eq!(results["competitive"].goal, AnalysisGoal::Competitive);
    }
}
