//! apre la scelta dei dispositivi di Equalizer APO come fa la configurazione guidata:
//! `cargo run -p meq-platform --example devsel`
#[cfg(windows)]
fn main() {
    let code = meq_platform::windows::admin::device_selector();
    println!("codice: {code} (0 = aperto, 3 = permessi negati, 1 = errore)");
}
#[cfg(not(windows))]
fn main() {}
