//! zeri esatti attorno a un istante: `wavpeek file.wav secondi`
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let b = std::fs::read(&a[1]).unwrap();
    let t: f64 = a[2].parse().unwrap();
    let d = &b[44..];
    let f = |i: usize| f32::from_le_bytes(d[i * 4..i * 4 + 4].try_into().unwrap());
    let s = (t * 48000.0) as usize - 200;
    let z: Vec<usize> = (s..s + 2200).filter(|&i| f(2 * i) == 0.0 && f(2 * i + 1) == 0.0).collect();
    if z.is_empty() { println!("{t}: nessuno zero esatto"); return; }
    let (z0, z1) = (z[0], *z.last().unwrap());
    println!("{t}: zeri esatti {} (da {} a {}, campioni consecutivi {})", z.len(), z0, z1, z1 - z0 + 1);
    let v: Vec<String> = (z0 - 4..z0 + 2).chain(z1 - 1..z1 + 5).map(|i| format!("{:.4}", f(2 * i))).collect();
    println!("  bordi: {}", v.join(" "));
}
