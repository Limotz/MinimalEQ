//! dove sta l'audio di un'app dentro TUTTO e quanto si annulla: `xcorr tutto.wav app.wav`
fn load(p: &str) -> Vec<f32> {
    let b = std::fs::read(p).unwrap();
    b[44..].chunks_exact(8).map(|c| 0.5 * (f32::from_le_bytes(c[0..4].try_into().unwrap()) + f32::from_le_bytes(c[4..8].try_into().unwrap()))).collect()
}
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let t = load(&a[1]);
    let x = load(&a[2]);
    let blk = 240;
    let env = |v: &[f32]| v.chunks(blk).map(|c| c.iter().map(|s| s * s).sum::<f32>().sqrt()).collect::<Vec<f32>>();
    let et = env(&t);
    let ex = env(&x);
    let win = 400; // blocchi da 5 ms = 2 s
    let mut prev: Option<i64> = None;
    let mut s = 200;
    while s + win < ex.len() {
        // ricerca grossolana sull'inviluppo
        let w = &ex[s..s + win];
        let mut best = (f32::MIN, 0usize);
        for l in 0..et.len().saturating_sub(win) {
            let c: f32 = w.iter().zip(&et[l..l + win]).map(|(a, b)| a * b).sum::<f32>()
                / (et[l..l + win].iter().map(|b| b * b).sum::<f32>().sqrt() + 1e-9);
            if c > best.0 {
                best = (c, l);
            }
        }
        // fine, campione per campione (±2 blocchi), sottrazione con guadagno ai minimi quadrati
        let xs = s * blk;
        let n = 48000;
        let mut fine = (f64::MAX, 0i64, 0f64);
        for d in -(2 * blk as i64)..=(2 * blk as i64) {
            let ts = best.1 as i64 * blk as i64 + d;
            if ts < 0 || ts as usize + n > t.len() {
                continue;
            }
            let ts = ts as usize;
            let (mut xy, mut xx, mut yy) = (0f64, 0f64, 0f64);
            for i in 0..n {
                let (p, q) = (x[xs + i] as f64, t[ts + i] as f64);
                xy += p * q;
                xx += p * p;
                yy += q * q;
            }
            let g = xy / xx.max(1e-12);
            let res = yy - 2.0 * g * xy + g * g * xx;
            let r = res / yy.max(1e-12);
            if r < fine.0 {
                fine = (r, ts as i64 - xs as i64, g);
            }
        }
        let jump = prev.map(|p| fine.1 - p).unwrap_or(0);
        println!(
            "app {:6.1} s: in tutto a {:+8} campioni (salto {:+6}), guadagno {:.3}, annullamento {:5.1} dB",
            xs as f64 / 48000.0,
            fine.1,
            jump,
            fine.2,
            -10.0 * fine.0.max(1e-15).log10()
        );
        prev = Some(fine.1);
        s += win;
    }
}
