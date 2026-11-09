//! Curva dell'EQ: filtri peaking RBJ, gli stessi che usano Equalizer APO e PipeWire (bq_peaking).
//! Gemello di `rust/ui/shared/dsp.ts`: l'interfaccia disegna la stessa curva che si sente.

use crate::model::{Band, Profile};

const FS: f64 = 48000.0;

pub fn peak_db(f: f64, f0: f64, gain: f64, q: f64) -> f64 {
    if gain.abs() < 1e-6 {
        return 0.0;
    }
    let a = 10f64.powf(gain / 40.0);
    let w0 = (2.0 * std::f64::consts::PI * f0) / FS;
    let alpha = w0.sin() / (2.0 * q);
    let cw0 = w0.cos();
    let (b0, b1, b2) = (1.0 + alpha * a, -2.0 * cw0, 1.0 - alpha * a);
    let (a0, a1, a2) = (1.0 + alpha / a, -2.0 * cw0, 1.0 - alpha / a);
    let w = (2.0 * std::f64::consts::PI * f) / FS;
    let (c1, s1, c2, s2) = (w.cos(), w.sin(), (2.0 * w).cos(), (2.0 * w).sin());
    let nr = b0 + b1 * c1 + b2 * c2;
    let ni = b1 * s1 + b2 * s2;
    let dr = a0 + a1 * c1 + a2 * c2;
    let di = a1 * s1 + a2 * s2;
    10.0 * ((nr * nr + ni * ni) / (dr * dr + di * di)).log10()
}

pub fn response_db(bands: &[Band], f: f64) -> f64 {
    bands
        .iter()
        .map(|b| peak_db(f, b.freq, b.gain, b.q))
        .sum()
}

pub fn max_response(bands: &[Band]) -> f64 {
    let mut max = f64::NEG_INFINITY;
    for i in 0..400 {
        let f = 20.0 * 1000f64.powf(i as f64 / 399.0);
        max = max.max(response_db(bands, f));
    }
    max
}

/// Preamp automatico: abbassa il volume quanto basta per evitare la distorsione (clipping).
pub fn effective_preamp(p: &Profile) -> f64 {
    if !p.auto_preamp {
        return p.preamp;
    }
    let m = max_response(&p.bands);
    if m > 0.05 {
        -(m * 10.0).ceil() / 10.0
    } else {
        0.0
    }
}

/// Come `Number.prototype.toFixed` di JavaScript: la metà esatta si arrotonda allontanandosi da
/// zero (Rust userebbe il pari più vicino). Serve perché il file di Equalizer APO scritto dalla
/// nativo deve essere identico, cifra per cifra, a quello che calcola l'interfaccia.
pub fn to_fixed(v: f64, digits: u32) -> String {
    let f = 10f64.powi(digits as i32);
    let r = (v * f).round() / f;
    format!("{:.*}", digits as usize, r)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{flat_profile, DEFAULT_Q};

    #[test]
    fn to_fixed_arrotonda_come_javascript() {
        assert_eq!(to_fixed(1.25, 1), "1.3");
        assert_eq!(to_fixed(-1.25, 1), "-1.3");
        assert_eq!(to_fixed(0.0, 1), "0.0");
        assert_eq!(to_fixed(1.41, 2), "1.41");
        assert_eq!(to_fixed(-3.0, 1), "-3.0");
    }

    #[test]
    fn un_profilo_piatto_non_tocca_niente() {
        let p = flat_profile("x");
        assert_eq!(response_db(&p.bands, 1000.0), 0.0);
        assert_eq!(effective_preamp(&p), 0.0);
    }

    #[test]
    fn il_picco_vale_il_guadagno_alla_sua_frequenza() {
        // un peaking a 1 kHz con +6 dB fa esattamente +6 dB a 1 kHz
        let got = peak_db(1000.0, 1000.0, 6.0, DEFAULT_Q);
        assert!((got - 6.0).abs() < 1e-9, "atteso 6 dB, ottenuto {got}");
    }

    #[test]
    fn il_preamp_automatico_compensa_il_picco() {
        let mut p = flat_profile("x");
        p.bands[5].gain = 6.0; // 1 kHz
        let pre = effective_preamp(&p);
        assert!(pre <= -6.0 && pre > -6.2, "preamp inatteso: {pre}");
    }
}
