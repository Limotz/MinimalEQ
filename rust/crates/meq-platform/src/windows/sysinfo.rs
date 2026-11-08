//! Controllo della configurazione (prima nell'helper, `Setup.Json()`): Equalizer APO, uscite e
//! VB-CABLE, ogni 2 secondi. Solo letture, senza permessi speciali: registro, file, processi e
//! audio di Windows.

use super::excl::wasapi::{self, Com};
use meq_core::platform::{ApoInfo, SysCb, SysInfo, SysOutput};
use parking_lot::Mutex;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};
use windows::Win32::System::Registry::*;

const APO_CLSID: &str = "{EACD2258-FCAC-4FF4-B36D-419E924A6D79}";
const APO_KEY: &str = r"SOFTWARE\EqualizerAPO";

// ---------- letture di sistema (servono anche al catalogo) ----------

/// valore testo da HKLM (vista a 64 bit)
pub fn hklm_string(key: &str, value: &str) -> Option<String> {
    let k = wasapi::wide(key);
    let v = wasapi::wide(value);
    let mut buf = vec![0u16; 1024];
    let mut size = (buf.len() * 2) as u32;
    unsafe {
        let r = RegGetValueW(
            HKEY_LOCAL_MACHINE,
            PCWSTR(k.as_ptr()),
            PCWSTR(v.as_ptr()),
            RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ | RRF_SUBKEY_WOW6464KEY,
            None,
            Some(buf.as_mut_ptr() as *mut _),
            Some(&mut size),
        );
        if r.is_err() {
            return None;
        }
    }
    let n = (size as usize / 2).min(buf.len());
    let s = String::from_utf16_lossy(&buf[..n]);
    Some(s.trim_end_matches('\0').to_string())
}

/// testo dalle informazioni di versione di un eseguibile/dll ("ProductVersion", "FileDescription")
pub fn version_string(file: &Path, what: &str) -> Option<String> {
    let f = wasapi::wide(&file.to_string_lossy());
    unsafe {
        let size = GetFileVersionInfoSizeW(PCWSTR(f.as_ptr()), None);
        if size == 0 {
            return None;
        }
        let mut data = vec![0u8; size as usize];
        GetFileVersionInfoW(PCWSTR(f.as_ptr()), None, size, data.as_mut_ptr() as *mut _).ok()?;
        // lingua e codifica della prima traduzione, poi la voce cercata
        let mut p: *mut core::ffi::c_void = std::ptr::null_mut();
        let mut len = 0u32;
        let tr = wasapi::wide(r"\VarFileInfo\Translation");
        let mut tries: Vec<String> = Vec::new();
        if VerQueryValueW(data.as_ptr() as *const _, PCWSTR(tr.as_ptr()), &mut p, &mut len).as_bool() && len >= 4 {
            let pair = std::slice::from_raw_parts(p as *const u16, 2);
            tries.push(format!(r"\StringFileInfo\{:04x}{:04x}\{what}", pair[0], pair[1]));
        }
        tries.push(format!(r"\StringFileInfo\040904b0\{what}"));
        tries.push(format!(r"\StringFileInfo\040904e4\{what}"));
        for q in tries {
            let w = wasapi::wide(&q);
            if VerQueryValueW(data.as_ptr() as *const _, PCWSTR(w.as_ptr()), &mut p, &mut len).as_bool() && len > 0 {
                let s = std::slice::from_raw_parts(p as *const u16, len as usize);
                let end = s.iter().position(|c| *c == 0).unwrap_or(s.len());
                let t = String::from_utf16_lossy(&s[..end]).trim().to_string();
                if !t.is_empty() {
                    return Some(t);
                }
            }
        }
    }
    None
}

// ---------- Equalizer APO ----------

pub fn apo_install_path() -> Option<PathBuf> {
    let p = PathBuf::from(hklm_string(APO_KEY, "InstallPath")?);
    p.join("EqualizerAPO.dll").exists().then_some(p)
}

pub fn apo_config_path() -> Option<PathBuf> {
    let p = PathBuf::from(hklm_string(APO_KEY, "ConfigPath")?);
    p.is_dir().then_some(p)
}

/// config.txt rimanda al file di MinimalEQ
pub fn apo_linked(cfg: &Path) -> bool {
    let Ok(txt) = std::fs::read_to_string(cfg.join("config.txt")) else { return false };
    let want = format!("Include: {}", cfg.join("minimaleq-active.txt").display()).to_lowercase();
    txt.to_lowercase().contains(&want)
}

/// Equalizer APO è attivo su un'uscita se tra i suoi effetti (FxProperties) c'è la sua classe
fn apo_on_device(device_id: &str) -> bool {
    let guid = device_id.rsplit('.').next().unwrap_or(device_id);
    let path = wasapi::wide(&format!(r"SOFTWARE\Microsoft\Windows\CurrentVersion\MMDevices\Audio\Render\{guid}\FxProperties"));
    let want = APO_CLSID.to_lowercase();
    unsafe {
        let mut key = HKEY::default();
        if RegOpenKeyExW(HKEY_LOCAL_MACHINE, PCWSTR(path.as_ptr()), Some(0), KEY_READ | KEY_WOW64_64KEY, &mut key).is_err() {
            return false;
        }
        let mut found = false;
        let mut i = 0u32;
        loop {
            let mut name = [0u16; 256];
            let mut name_len = name.len() as u32;
            let mut kind = 0u32;
            let mut data = vec![0u8; 4096];
            let mut data_len = data.len() as u32;
            let r = RegEnumValueW(
                key,
                i,
                Some(PWSTR(name.as_mut_ptr())),
                &mut name_len,
                None,
                Some(&mut kind),
                Some(data.as_mut_ptr()),
                Some(&mut data_len),
            );
            if r.is_err() {
                if r == windows::Win32::Foundation::ERROR_MORE_DATA {
                    i += 1;
                    continue; // valore binario grande: non è testo
                }
                break;
            }
            i += 1;
            if kind == REG_SZ.0 || kind == REG_MULTI_SZ.0 || kind == REG_EXPAND_SZ.0 {
                let w: Vec<u16> = data[..data_len as usize].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
                if String::from_utf16_lossy(&w).to_lowercase().contains(&want) {
                    found = true;
                    break;
                }
            }
        }
        let _ = RegCloseKey(key);
        found
    }
}

fn is_cable(name: &str) -> bool {
    name.to_lowercase().contains("vb-audio virtual cable") || name.to_lowercase().starts_with("cable input")
}

// ---------- il controllo ----------

pub struct SysWatcher {
    cb: Mutex<Option<Arc<SysCb>>>,
    started: Mutex<bool>,
}

impl SysWatcher {
    pub fn new() -> Arc<Self> {
        Arc::new(Self { cb: Mutex::new(None), started: Mutex::new(false) })
    }

    pub fn on_sys(self: &Arc<Self>, cb: SysCb) {
        *self.cb.lock() = Some(Arc::new(cb));
        let mut s = self.started.lock();
        if *s {
            return;
        }
        *s = true;
        let me = Arc::clone(self);
        let _ = std::thread::Builder::new().name("configurazione".into()).spawn(move || me.run());
    }

    fn run(&self) {
        let _com = Com::init();
        let mut names: HashMap<String, String> = HashMap::new();
        loop {
            let info = read(&mut names);
            let cb = self.cb.lock().clone();
            if let Some(cb) = cb {
                cb(info);
            }
            std::thread::sleep(Duration::from_secs(2));
        }
    }
}

/// stato attuale; `names` = nomi delle uscite già letti (non cambiano)
pub fn read(names: &mut HashMap<String, String>) -> SysInfo {
    let install = apo_install_path();
    let version = install
        .as_ref()
        .and_then(|p| version_string(&p.join("EqualizerAPO.dll"), "ProductVersion"))
        .unwrap_or_default();
    let linked = apo_config_path().is_some_and(|c| apo_linked(&c));
    let selector = super::apps::process_names().iter().any(|n| n == "deviceselector.exe" || n == "configurator.exe");
    let mut outputs = Vec::new();
    if let Ok(en) = wasapi::enumerator() {
        let def = wasapi::defaults(&en)[0].clone();
        for (id, dev) in wasapi::outputs(&en) {
            let name = names
                .entry(id.clone())
                .or_insert_with(|| wasapi::friendly_name(&dev).unwrap_or_else(|| id.clone()))
                .clone();
            outputs.push(SysOutput {
                default: def.as_deref() == Some(id.as_str()),
                apo: apo_on_device(&id),
                cable: is_cable(&name),
                name,
                id,
            });
        }
    }
    SysInfo {
        apo: ApoInfo { installed: install.is_some(), version, linked, selector },
        cable: outputs.iter().any(|o| o.cable),
        outputs,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cable_is_recognized_by_name() {
        assert!(is_cable("CABLE Input (VB-Audio Virtual Cable)"));
        assert!(is_cable("cable input"));
        assert!(!is_cable("Uscita digitale (DAC-X6)"));
    }
}
