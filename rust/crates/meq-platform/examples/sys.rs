//! Prova: stampa lo stato della configurazione letto da Windows (Equalizer APO, uscite, VB-CABLE).

#[cfg(windows)]
fn main() {
    let _com = meq_platform::windows::excl::com_init();
    let mut names = std::collections::HashMap::new();
    println!("{:#?}", meq_platform::windows::sysinfo::read(&mut names));
}

#[cfg(not(windows))]
fn main() {}
