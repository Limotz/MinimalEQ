//! Download dei componenti esterni (Equalizer APO, VB-CABLE).
//! Solo https, reindirizzamenti limitati, dimensione massima, timeout di inattività.
//! La verifica del file (impronta o firma digitale) la fa poi l'helper, da amministratore,
//! sulla sua copia protetta. Porta di `src/main/download.ts`.

use std::io::{Read, Write};
use std::path::Path;
use std::time::Duration;

const MAX_BYTES: u64 = 64 * 1024 * 1024;
const IDLE: Duration = Duration::from_secs(30);
const UA: &str = "MinimalEQ-Setup/2.0";

#[derive(Debug)]
pub struct DownloadError(pub String);

impl std::fmt::Display for DownloadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for DownloadError {}

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .user_agent(UA)
        .timeout_connect(IDLE)
        .timeout_read(IDLE)
        .timeout_write(IDLE)
        .redirects(8)
        .build()
}

fn open(url: &str) -> Result<ureq::Response, DownloadError> {
    if !url.starts_with("https://") {
        return Err(DownloadError("indirizzo non sicuro".into()));
    }
    match agent().get(url).call() {
        Ok(r) => Ok(r),
        Err(ureq::Error::Status(code, _)) => {
            Err(DownloadError(format!("il server ha risposto {code}")))
        }
        Err(_) => Err(DownloadError("connessione non riuscita".into())),
    }
}

/// Scarica in un file; restituisce l'MD5 in esadecimale (primo controllo veloce prima di
/// chiedere i permessi di amministratore).
pub fn download_file(
    url: &str,
    file: &Path,
    progress: &(dyn Fn(Option<u8>) + Send + Sync),
) -> Result<String, DownloadError> {
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir).map_err(|_| DownloadError("cartella non scrivibile".into()))?;
    }
    let res = open(url)?;
    let total: u64 = res
        .header("content-length")
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    if total > MAX_BYTES {
        return Err(DownloadError("file troppo grande".into()));
    }

    let outcome = (|| -> Result<String, DownloadError> {
        let mut out = std::fs::File::create(file)
            .map_err(|_| DownloadError("file non scrivibile".into()))?;
        let mut ctx = md5::Context::new();
        let mut reader = res.into_reader();
        let mut buf = vec![0u8; 64 * 1024];
        let mut got: u64 = 0;
        let mut last_pct: i32 = -1;
        loop {
            let n = reader
                .read(&mut buf)
                .map_err(|_| DownloadError("download interrotto".into()))?;
            if n == 0 {
                break;
            }
            got += n as u64;
            if got > MAX_BYTES {
                return Err(DownloadError("file troppo grande".into()));
            }
            ctx.consume(&buf[..n]);
            out.write_all(&buf[..n])
                .map_err(|_| DownloadError("scrittura non riuscita".into()))?;
            if total > 0 {
                let pct = ((got as f64 / total as f64) * 100.0).floor() as i32;
                if pct != last_pct {
                    last_pct = pct;
                    progress(Some(pct.clamp(0, 100) as u8));
                }
            } else if last_pct != -2 {
                last_pct = -2;
                progress(None);
            }
        }
        out.flush().ok();
        Ok(format!("{:x}", ctx.compute()))
    })();

    if outcome.is_err() {
        let _ = std::fs::remove_file(file);
    }
    outcome
}

/// Testo di una pagina (piccola): serve a trovare il nome dell'ultimo pacchetto di VB-CABLE.
pub fn fetch_text(url: &str, max_bytes: u64) -> Result<String, DownloadError> {
    let res = open(url)?;
    let mut buf = Vec::new();
    res.into_reader()
        .take(max_bytes + 1)
        .read_to_end(&mut buf)
        .map_err(|_| DownloadError("connessione non riuscita".into()))?;
    if buf.len() as u64 > max_bytes {
        return Err(DownloadError("pagina troppo grande".into()));
    }
    Ok(String::from_utf8_lossy(&buf).into_owned())
}
