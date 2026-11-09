//! cerca i tagli in una registrazione di prova: `cargo run -p meq-platform --example wavscan -- file.wav`
//! - silenzi improvvisi (>= 3 ms sotto -60 dB con audio prima e dopo)
//! - salti netti (un campione che si stacca dalla curva molto più del normale)
//! - cali di volume (blocchi da 10 ms 12 dB sotto la media del secondo prima)
fn main() {
    let path = std::env::args().nth(1).expect("file wav");
    let b = std::fs::read(&path).unwrap();
    let rate = u32::from_le_bytes(b[24..28].try_into().unwrap()) as usize;
    let data = &b[44..];
    let n = data.len() / 8;
    let mono: Vec<f32> = (0..n)
        .map(|i| {
            let l = f32::from_le_bytes(data[i * 8..i * 8 + 4].try_into().unwrap());
            let r = f32::from_le_bytes(data[i * 8 + 4..i * 8 + 8].try_into().unwrap());
            0.5 * (l + r)
        })
        .collect();
    println!("{path}: {:.1} s a {rate} Hz", n as f64 / rate as f64);
    let t = |i: usize| i as f64 / rate as f64;
    // blocchi da 10 ms
    let blk = rate / 100;
    let rms: Vec<f32> = mono.chunks(blk).map(|c| (c.iter().map(|v| v * v).sum::<f32>() / c.len() as f32).sqrt()).collect();
    let db = |v: f32| 20.0 * (v.max(1e-9)).log10();
    let mut found = 0;
    // silenzi improvvisi
    let mut i = 0;
    while i < mono.len() {
        if mono[i].abs() < 0.001 {
            let s = i;
            while i < mono.len() && mono[i].abs() < 0.001 {
                i += 1;
            }
            let len = i - s;
            let before = s.checked_sub(rate / 20).map(|a| rms_of(&mono[a..s])).unwrap_or(0.0);
            let after = if i + rate / 20 <= mono.len() { rms_of(&mono[i..i + rate / 20]) } else { 0.0 };
            if len >= rate * 3 / 1000 && len < rate && before > 0.01 && after > 0.01 {
                println!("  {:7.3} s  silenzio di {:.1} ms (prima {:.0} dB, dopo {:.0} dB)", t(s), len as f64 * 1000.0 / rate as f64, db(before), db(after));
                found += 1;
            }
        }
        i += 1;
    }
    // cali di volume
    for k in 100..rms.len() {
        let prev = rms[k - 100..k].iter().sum::<f32>() / 100.0;
        if prev > 0.02 && db(rms[k]) < db(prev) - 12.0 {
            println!("  {:7.3} s  calo di volume: {:.0} dB (media del secondo prima {:.0} dB)", t(k * blk), db(rms[k]), db(prev));
            found += 1;
        }
    }
    // salti netti: seconda differenza molto sopra quella tipica dei 50 ms intorno
    let d2: Vec<f32> = (2..mono.len()).map(|i| (mono[i] - 2.0 * mono[i - 1] + mono[i - 2]).abs()).collect();
    let w = rate / 20;
    let mut k = w;
    while k + w < d2.len() {
        let local = d2[k - w..k + w].iter().sum::<f32>() / (2 * w) as f32;
        if d2[k] > 0.05 && d2[k] > local * 25.0 {
            println!("  {:7.3} s  salto netto ({:.3}, tipico {:.4})", t(k + 2), d2[k], local);
            found += 1;
            k += w;
        }
        k += 1;
    }
    println!("trovati {found}");
}

fn rms_of(x: &[f32]) -> f32 {
    (x.iter().map(|v| v * v).sum::<f32>() / x.len().max(1) as f32).sqrt()
}
