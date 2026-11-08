fn main() {
    // Il programma di supporto nativo non sta nel repo (lo ignora .gitignore): va compilato con
    // `npm run helper:win` o `node scripts/prepare.mjs`. Senza, l'app parte ma restano fuori uso
    // cambio automatico, EQ per app, spettro, analisi e configurazione guidata; e il pacchetto
    // non si costruisce proprio, perché manca una risorsa.
    #[cfg(windows)]
    {
        let helper = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../native/windows/bin/MinimalEQHelper.exe");
        if !helper.exists() {
            println!(
                "cargo:warning=MinimalEQHelper.exe non trovato: esegui `node scripts/prepare.mjs` \
                 dalla cartella rust/ (oppure `npm run helper:win` dalla radice)."
            );
        }
    }
    tauri_build::build()
}
