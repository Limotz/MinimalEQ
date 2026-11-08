//! stampa il catalogo delle app: `cargo run -p meq-platform --example catalog`
#[cfg(windows)]
fn main() {
    use meq_core::platform::AppCatalogSource;
    use meq_platform::windows::{apps::AppWatcher, catalog::Catalog};
    let t = std::time::Instant::now();
    let c = Catalog::new(AppWatcher::new()).list();
    let ms = t.elapsed().as_millis();
    for a in &c.apps {
        println!("{:<40} {:<28} open={} icon={}", a.name, a.exe, a.open, a.icon.as_ref().map_or(0, |i| i.len()));
    }
    let t2 = std::time::Instant::now();
    let again = Catalog::new(AppWatcher::new()).list();
    println!("{} app ({} con icona), errore {:?}, {} ms; seconda volta {} ms", c.apps.len(), c.apps.iter().filter(|a| a.icon.is_some()).count(), c.error, ms, t2.elapsed().as_millis());
    let _ = again;
    if let Some(a) = c.apps.iter().find(|a| a.icon.is_some()) {
        use base64::Engine as _;
        let png = base64::engine::general_purpose::STANDARD.decode(a.icon.as_ref().unwrap()).unwrap();
        std::fs::write(std::env::temp_dir().join("meq-icon.png"), png).unwrap();
    }
}
#[cfg(not(windows))]
fn main() {}
