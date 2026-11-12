//! Curva dell'EQ: filtri RBJ ("Audio EQ Cookbook"), gli stessi che usano Equalizer APO e PipeWire
//! (bq_peaking, bq_lowshelf, …). Gemello di `rust/ui/shared/dsp.ts`: l'interfaccia disegna la
//! stessa curva che si sente. Anche il motore audio prende i coefficienti da qui (`coeffs`).

use crate::model::{Band, FilterKind, Profile};

const FS: f64 = 48000.0;

/// I coefficienti del filtro di una banda a `fs` Hz, non normalizzati: `[b0, b1, b2, a0, a1, a2]`.
/// Formule di R. Bristow-Johnson, "Audio EQ Cookbook" (A = 10^(guadagno/40), alpha = sin(w0)/2Q).
pub fn coeffs(b: &Band, fs: f64) -> [f64; 6] {
    // oltre metà della frequenza di campionamento il filtro non esiste
    let f0 = b.freq.clamp(1.0, fs * 0.49);
    let q = if b.q.is_finite() { b.q.max(0.1) } else { 1.0 };
    let a = 10f64.powf(b.gain / 40.0);
    let w0 = 2.0 * std::f64::consts::PI * f0 / fs;
    let (cw, alpha) = (w0.cos(), w0.sin() / (2.0 * q));
    let sa = 2.0 * a.sqrt() * alpha;
    match b.kind {
        FilterKind::Peak => [1.0 + alpha * a, -2.0 * cw, 1.0 - alpha * a, 1.0 + alpha / a, -2.0 * cw, 1.0 - alpha / a],
        FilterKind::LowShelf => [
            a * ((a + 1.0) - (a - 1.0) * cw + sa),
            2.0 * a * ((a - 1.0) - (a + 1.0) * cw),
            a * ((a + 1.0) - (a - 1.0) * cw - sa),
            (a + 1.0) + (a - 1.0) * cw + sa,
            -2.0 * ((a - 1.0) + (a + 1.0) * cw),
            (a + 1.0) + (a - 1.0) * cw - sa,
        ],
        FilterKind::HighShelf => [
            a * ((a + 1.0) + (a - 1.0) * cw + sa),
            -2.0 * a * ((a - 1.0) + (a + 1.0) * cw),
            a * ((a + 1.0) + (a - 1.0) * cw - sa),
            (a + 1.0) - (a - 1.0) * cw + sa,
            2.0 * ((a - 1.0) - (a + 1.0) * cw),
            (a + 1.0) - (a - 1.0) * cw - sa,
        ],
        FilterKind::HighPass => {
            [(1.0 + cw) / 2.0, -(1.0 + cw), (1.0 + cw) / 2.0, 1.0 + alpha, -2.0 * cw, 1.0 - alpha]
        }
        FilterKind::LowPass => [(1.0 - cw) / 2.0, 1.0 - cw, (1.0 - cw) / 2.0, 1.0 + alpha, -2.0 * cw, 1.0 - alpha],
        FilterKind::Notch => [1.0, -2.0 * cw, 1.0, 1.0 + alpha, -2.0 * cw, 1.0 - alpha],
    }
}

/// quanto una banda alza o abbassa (dB) alla frequenza `f`
pub fn band_db(f: f64, b: &Band) -> f64 {
    if !b.active() {
        return 0.0;
    }
    let [b0, b1, b2, a0, a1, a2] = coeffs(b, FS);
    let w = (2.0 * std::f64::consts::PI * f) / FS;
    let (c1, s1, c2, s2) = (w.cos(), w.sin(), (2.0 * w).cos(), (2.0 * w).sin());
    let nr = b0 + b1 * c1 + b2 * c2;
    let ni = b1 * s1 + b2 * s2;
    let dr = a0 + a1 * c1 + a2 * c2;
    let di = a1 * s1 + a2 * s2;
    // il notch esattamente alla sua frequenza vale zero: -∞ dB. Lo si ferma a -120
    (10.0 * ((nr * nr + ni * ni) / (dr * dr + di * di)).log10()).max(-120.0)
}

/// una campana (il filtro di sempre)
pub fn peak_db(f: f64, f0: f64, gain: f64, q: f64) -> f64 {
    band_db(f, &Band { freq: f0, gain, q, kind: FilterKind::Peak })
}

pub fn response_db(bands: &[Band], f: f64) -> f64 {
    bands.iter().map(|b| band_db(f, b)).sum()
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

// ---------- volume uguale tra i profili ----------
//
// Il preamp automatico guarda solo il picco della curva: abbassa quanto basta per non distorcere.
// Ma due curve con lo stesso picco possono suonare forti in modo molto diverso: +6 dB a 31 Hz si
// sente appena, +6 dB a 4 kHz (dove l'orecchio è più sensibile) sembra molto più forte. E
// all'ascolto "più forte" sembra "migliore", o diventa fastidioso.
//
// Con il volume uguale ogni profilo suona forte uguale: cambia il colore, non il volume.

/// Risposta in potenza (dB) del filtro K di ITU-R BS.1770 (la misura dei LUFS) a `f` Hz: un
/// passa-alto verso i 40 Hz e una mensola di +4 dB sopra i 1,5 kHz, come l'orecchio pesa il
/// volume. Coefficienti ufficiali a 48 kHz.
fn k_weight_db(f: f64) -> f64 {
    let stage = |b: [f64; 3], a: [f64; 3]| {
        let w = 2.0 * std::f64::consts::PI * f / FS;
        let (c1, s1, c2, s2) = (w.cos(), w.sin(), (2.0 * w).cos(), (2.0 * w).sin());
        let (nr, ni) = (b[0] + b[1] * c1 + b[2] * c2, -(b[1] * s1 + b[2] * s2));
        let (dr, di) = (a[0] + a[1] * c1 + a[2] * c2, -(a[1] * s1 + a[2] * s2));
        10.0 * ((nr * nr + ni * ni) / (dr * dr + di * di)).log10()
    };
    stage([1.53512485958697, -2.69169618940638, 1.19839281085285], [1.0, -1.69065929318241, 0.73248077421585])
        + stage([1.0, -2.0, 1.0], [1.0, -1.99004745483398, 0.99007225036621])
}

/// Di quanto la curva cambia il volume percepito (dB): la loudness di un rumore rosa (energia
/// uguale per ottava, come la musica in media) pesata col filtro K, con e senza la curva.
pub fn loudness_db(bands: &[Band]) -> f64 {
    let (mut with, mut without) = (0.0, 0.0);
    for i in 0..300 {
        let f = 20.0 * 1000f64.powf(i as f64 / 299.0);
        let w = 10f64.powf(k_weight_db(f) / 10.0);
        with += w * 10f64.powf(response_db(bands, f) / 10.0);
        without += w;
    }
    10.0 * (with / without).log10()
}

/// Il margine che serve a questa curva per non distorcere a volume percepito invariato: quanto
/// il picco supera il volume percepito
fn headroom(bands: &[Band]) -> f64 {
    (max_response(bands) - loudness_db(bands)).max(0.0)
}

/// Il preamp di un profilo, tenendo conto delle impostazioni.
///
/// - preamp manuale: quello che hai scelto;
/// - preamp automatico: quanto basta per non distorcere (il picco della curva);
/// - automatico con **volume uguale**: tutti i profili automatici allo stesso volume percepito.
///   Il margine contro la distorsione è quello del profilo che ne ha bisogno di più, così nessuno
///   distorce: preamp = −(volume percepito della curva + margine comune). Il prezzo è qualche dB
///   in meno per tutti, da recuperare col volume di Windows.
pub fn profile_preamp(p: &Profile, s: &crate::model::Settings) -> f64 {
    if !p.auto_preamp || !s.equal_loudness {
        return effective_preamp(p);
    }
    let common = s
        .profiles
        .iter()
        .filter(|x| x.auto_preamp && !x.off)
        .map(|x| headroom(&x.bands))
        .fold(0.0, f64::max);
    let v = loudness_db(&p.bands) + common;
    if v > 0.05 {
        -(v * 10.0).ceil() / 10.0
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
    use crate::model::{flat_profile, Band, FilterKind, DEFAULT_Q};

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

    // ---------- tipi di filtro ----------

    fn band(kind: FilterKind, freq: f64, gain: f64, q: f64) -> Band {
        Band { freq, gain, q, kind }
    }

    #[test]
    fn le_mensole_alzano_tutto_da_una_parte() {
        let low = band(FilterKind::LowShelf, 100.0, 6.0, 0.71);
        assert!((band_db(20.0, &low) - 6.0).abs() < 0.3, "{}", band_db(20.0, &low));
        assert!(band_db(5000.0, &low).abs() < 0.1);
        let high = band(FilterKind::HighShelf, 8000.0, 6.0, 0.71);
        assert!((band_db(20000.0, &high) - 6.0).abs() < 0.6, "{}", band_db(20000.0, &high));
        assert!(band_db(100.0, &high).abs() < 0.1);
    }

    #[test]
    fn passa_alto_e_passa_basso_tolgono_da_una_parte() {
        let hp = band(FilterKind::HighPass, 100.0, 0.0, 0.71);
        assert!((band_db(100.0, &hp) + 3.0).abs() < 0.2, "-3 dB al taglio: {}", band_db(100.0, &hp));
        assert!(band_db(20.0, &hp) < -20.0);
        assert!(band_db(2000.0, &hp).abs() < 0.1);
        let lp = band(FilterKind::LowPass, 5000.0, 0.0, 0.71);
        assert!((band_db(5000.0, &lp) + 3.0).abs() < 0.2);
        assert!(band_db(100.0, &lp).abs() < 0.1);
        assert!(band_db(18000.0, &lp) < -15.0);
        // senza guadagno, ma lavorano lo stesso
        assert!(hp.active() && lp.active());
    }

    /// il ronzio della corrente: via i 50 Hz, i 100 Hz quasi intatti
    #[test]
    fn il_notch_toglie_solo_la_sua_frequenza() {
        let n = band(FilterKind::Notch, 50.0, 0.0, 10.0);
        assert!(band_db(50.0, &n) < -40.0, "{}", band_db(50.0, &n));
        assert!(band_db(100.0, &n) > -0.5, "{}", band_db(100.0, &n));
    }

    /// Campana e mensole col guadagno opposto si annullano esattamente: il motore lo usa per
    /// togliere il profilo di base alle app che ne hanno uno proprio
    #[test]
    fn campana_e_mensole_si_annullano_col_guadagno_opposto() {
        for kind in [FilterKind::Peak, FilterKind::LowShelf, FilterKind::HighShelf] {
            assert!(kind.invertible());
            let (up, down) = (band(kind, 1000.0, 7.5, 0.9), band(kind, 1000.0, -7.5, 0.9));
            for f in [20.0, 200.0, 1000.0, 5000.0, 19000.0] {
                let sum = band_db(f, &up) + band_db(f, &down);
                assert!(sum.abs() < 1e-6, "{kind:?} a {f} Hz: {sum}");
            }
        }
        for kind in [FilterKind::HighPass, FilterKind::LowPass, FilterKind::Notch] {
            assert!(!kind.invertible());
        }
    }

    /// i profili di sempre (solo campane) si salvano senza "Type": identici a prima
    #[test]
    fn le_campane_si_salvano_come_prima() {
        let v = serde_json::to_value(band(FilterKind::Peak, 1000.0, 3.0, 1.41)).unwrap();
        assert_eq!(v, serde_json::json!({ "Freq": 1000.0, "Gain": 3.0, "Q": 1.41 }));
        let v = serde_json::to_value(band(FilterKind::HighPass, 30.0, 0.0, 0.71)).unwrap();
        assert_eq!(v["Type"], "highpass");
        let back = crate::model::clean_band(&v).unwrap();
        assert_eq!(back.kind, FilterKind::HighPass);
        // un tipo sconosciuto (da una versione futura) vale come campana
        let odd = crate::model::clean_band(&serde_json::json!({ "Freq": 100, "Gain": 2, "Type": "boh" })).unwrap();
        assert_eq!(odd.kind, FilterKind::Peak);
    }

    // ---------- volume uguale ----------

    fn with(name: &str, gains: [(usize, f64); 1]) -> Profile {
        let mut p = flat_profile(name);
        for (b, g) in gains {
            p.bands[b].gain = g;
        }
        p
    }

    /// il filtro K vale circa 0 dB a 1 kHz, +4 dB negli acuti e taglia sotto i 40 Hz
    #[test]
    fn il_filtro_k_pesa_come_l_orecchio() {
        assert!(k_weight_db(1000.0).abs() < 0.8, "{}", k_weight_db(1000.0));
        assert!((k_weight_db(10000.0) - 4.0).abs() < 0.5, "{}", k_weight_db(10000.0));
        assert!(k_weight_db(20.0) < -3.0, "{}", k_weight_db(20.0));
    }

    /// stesso picco, volume percepito molto diverso: è il motivo del volume uguale
    #[test]
    fn i_bassi_si_sentono_meno_degli_acuti_medi() {
        let bass = with("bassi", [(0, 6.0)]); // 31 Hz
        let presence = with("presenza", [(7, 6.0)]); // 4 kHz
        assert!((max_response(&bass.bands) - max_response(&presence.bands)).abs() < 0.3);
        let (lb, lp) = (loudness_db(&bass.bands), loudness_db(&presence.bands));
        assert!(lp > lb + 0.5, "presenza {lp} dB, bassi {lb} dB");
        assert!(loudness_db(&flat_profile("x").bands).abs() < 1e-9);
    }

    fn settings(profiles: Vec<Profile>, equal: bool) -> crate::model::Settings {
        let mut s = crate::model::sanitize_settings(None);
        s.profiles = profiles;
        s.equal_loudness = equal;
        s
    }

    /// con il volume uguale tutti i profili suonano forte uguale, e nessuno distorce
    #[test]
    fn con_il_volume_uguale_i_profili_suonano_forte_uguale() {
        let (flat, bass, presence) = (flat_profile("piatto"), with("bassi", [(0, 6.0)]), with("presenza", [(7, 6.0)]));
        let s = settings(vec![flat.clone(), bass.clone(), presence.clone()], true);
        let heard = |p: &Profile| loudness_db(&p.bands) + profile_preamp(p, &s);
        let levels = [heard(&flat), heard(&bass), heard(&presence)];
        for l in levels {
            assert!((l - levels[0]).abs() <= 0.1, "volumi percepiti {levels:?}");
        }
        for p in [&flat, &bass, &presence] {
            assert!(max_response(&p.bands) + profile_preamp(p, &s) <= 0.0, "{} distorce", p.name);
        }
    }

    /// spento: il preamp di sempre. E un preamp manuale resta tuo
    #[test]
    fn senza_volume_uguale_non_cambia_niente() {
        let presence = with("presenza", [(7, 6.0)]);
        let s = settings(vec![flat_profile("piatto"), presence.clone()], false);
        assert_eq!(profile_preamp(&presence, &s), effective_preamp(&presence));
        let mut manual = presence.clone();
        manual.auto_preamp = false;
        manual.preamp = -2.0;
        let s = settings(vec![manual.clone()], true);
        assert_eq!(profile_preamp(&manual, &s), -2.0);
    }
}
