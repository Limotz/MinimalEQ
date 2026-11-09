//! Controllo della configurazione: le uscite audio e VB-CABLE, ogni 2 secondi. Solo letture,
//! senza permessi speciali: registro, file e audio di Windows.

use super::excl::wasapi::{self, Com};
use meq_core::platform::{SysCb, SysInfo, SysOutput};
use parking_lot::Mutex;
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use windows::core::PCWSTR;
use windows::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};
use windows::Win32::System::Registry::*;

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
    let mut outputs = Vec::new();
    if let Ok(en) = wasapi::enumerator() {
        let def = wasapi::defaults(&en)[0].clone();
        for (id, dev) in wasapi::outputs(&en) {
            // il nome si ricorda solo se Windows lo dà: un dispositivo appena installato può non
            // averlo ancora pronto, e ricordarsi un nome vuoto lo renderebbe irriconoscibile
            // (VB-CABLE mai visto) fino al riavvio del PC
            let name = match names.get(&id) {
                Some(n) => n.clone(),
                None => match wasapi::friendly_name(&dev) {
                    Some(n) => {
                        names.insert(id.clone(), n.clone());
                        n
                    }
                    None => id.clone(),
                },
            };
            outputs.push(SysOutput {
                default: def.as_deref() == Some(id.as_str()),
                cable: is_cable(&name),
                name,
                id,
            });
        }
    }
    SysInfo { cable: outputs.iter().any(|o| o.cable), outputs }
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
