//! Prova diagnostica del motore nuovo: attiva una cattura per processo e dice se riesce.
//! cargo run -p meq-platform --example probe

fn main() {
    #[cfg(windows)]
    for i in 0..5 {
        let r = meq_platform::windows::excl::probe_activate(std::process::id(), true);
        println!("prova {i}: {r:?}");
    }
    println!("fine");
}
