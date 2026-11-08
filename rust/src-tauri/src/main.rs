// Senza console su Windows in release: MinimalEQ è un'app con finestra, non un comando.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    minimaleq_lib::run();
}
