//! Prova: stampa per 3 secondi lo stato delle app letto da Windows (primo piano, suonano, aperte).

#[cfg(windows)]
fn main() {
    use meq_core::platform::AppSnapshot;
    let w = meq_platform::windows::apps::AppWatcher::new();
    w.watch(&["spotify.exe".into(), "discord.exe".into(), "msedge.exe".into()]);
    w.start(Box::new(|s: AppSnapshot| println!("{s:?}")));
    std::thread::sleep(std::time::Duration::from_millis(3500));
    w.stop();
}

#[cfg(not(windows))]
fn main() {}
