//! App in primo piano, che suonano e aperte, lette direttamente da Windows una volta al secondo
//! (prima le mandava l'helper C#). Si leggono soltanto: niente viene cambiato.

use super::excl::wasapi::{self, Com};
use crate::apps::{self, Heard, MIN_PEAK};
use meq_core::platform::{AppSnapshot, SnapshotCb};
use parking_lot::{Condvar, Mutex};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows::core::Interface;
use windows::Win32::Foundation::{CloseHandle, HWND};
use windows::Win32::Media::Audio::Endpoints::IAudioMeterInformation;
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::CLSCTX_ALL;
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::UI::WindowsAndMessaging::{GetClassNameW, GetForegroundWindow, GetWindowThreadProcessId};

#[derive(Default)]
struct Want {
    watched: Vec<String>,
    stop: bool,
}

pub struct AppWatcher {
    want: Mutex<Want>,
    wake: Condvar,
    heard: Mutex<Heard>,
    started: Mutex<bool>,
}

impl AppWatcher {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            want: Mutex::new(Want::default()),
            wake: Condvar::new(),
            heard: Mutex::new(Heard::default()),
            started: Mutex::new(false),
        })
    }

    pub fn start(self: &Arc<Self>, cb: SnapshotCb) {
        let mut s = self.started.lock();
        if *s {
            return;
        }
        *s = true;
        let me = Arc::clone(self);
        let _ = std::thread::Builder::new().name("app".into()).spawn(move || me.run(cb));
    }

    pub fn watch(&self, apps: &[String]) {
        self.want.lock().watched = apps.iter().map(|a| a.to_lowercase()).collect();
    }

    pub fn stop(&self) {
        self.want.lock().stop = true;
        self.wake.notify_all();
    }

    /// app che hanno suonato negli ultimi secondi
    pub fn playing(&self) -> std::collections::BTreeSet<String> {
        self.heard.lock().playing(Instant::now())
    }

    /// ultimo processo che ha suonato per quell'app (chi ascoltare per l'analisi)
    pub fn pid_of(&self, exe: &str) -> Option<u32> {
        self.heard.lock().pid_of(&exe.to_lowercase())
    }

    fn run(&self, cb: SnapshotCb) {
        let _com = Com::init();
        let own = std::process::id();
        let mut en: Option<IMMDeviceEnumerator> = None;
        loop {
            let t = Instant::now();
            let procs = processes();
            let names: HashSet<String> = procs.values().cloned().collect();
            if en.is_none() {
                en = wasapi::enumerator().ok();
            }
            // servizio audio riavviato o dispositivo sparito: si riprova al giro dopo
            if let Some(e) = &en {
                if !self.scan(e, own, &procs) {
                    en = None;
                }
            }
            let watched = self.want.lock().watched.clone();
            let snap = AppSnapshot {
                foreground: foreground(own, &procs),
                playing: self.heard.lock().playing(Instant::now()),
                running: apps::running(&watched, &names),
            };
            cb(snap);
            let mut w = self.want.lock();
            if w.stop {
                return;
            }
            let rest = Duration::from_secs(1).saturating_sub(t.elapsed());
            self.wake.wait_for(&mut w, rest);
            if w.stop {
                return;
            }
        }
    }

    /// sessioni attive e non mute su tutte le uscite; `false` = enumeratore da rifare
    fn scan(&self, en: &IMMDeviceEnumerator, own: u32, procs: &HashMap<u32, String>) -> bool {
        let now = Instant::now();
        unsafe {
            let Ok(col) = en.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE) else { return false };
            let n = col.GetCount().unwrap_or(0);
            for i in 0..n {
                let Ok(dev) = col.Item(i) else { continue };
                let Ok(mgr) = dev.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) else { continue };
                let Ok(se) = mgr.GetSessionEnumerator() else { continue };
                for k in 0..se.GetCount().unwrap_or(0) {
                    let Ok(s) = se.GetSession(k) else { continue };
                    if s.GetState().map(|st| st != AudioSessionStateActive).unwrap_or(true) {
                        continue;
                    }
                    let Ok(s2) = s.cast::<IAudioSessionControl2>() else { continue };
                    let pid = s2.GetProcessId().unwrap_or(0);
                    if pid == 0 || pid == own {
                        continue;
                    }
                    let Ok(meter) = s.cast::<IAudioMeterInformation>() else { continue };
                    if meter.GetPeakValue().unwrap_or(0.0) < MIN_PEAK {
                        continue; // aperta ma muta
                    }
                    if let Some(exe) = exe_name(pid, procs) {
                        self.heard.lock().hear(&exe, pid, now);
                    }
                }
            }
        }
        true
    }
}

/// nome dell'eseguibile: dalla fotografia dei processi (vale anche per i giochi avviati come
/// amministratore o protetti dall'anti-cheat), se manca dal percorso del processo
fn exe_name(pid: u32, procs: &HashMap<u32, String>) -> Option<String> {
    procs.get(&pid).cloned().or_else(|| wasapi::exe_of(pid))
}

/// pid -> eseguibile (minuscolo) di tutti i processi aperti
pub(crate) fn processes() -> HashMap<u32, String> {
    let mut r = HashMap::new();
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return r };
        let mut e = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut ok = Process32FirstW(snap, &mut e).is_ok();
        while ok {
            let len = e.szExeFile.iter().position(|c| *c == 0).unwrap_or(e.szExeFile.len());
            if e.th32ProcessID != 0 && len > 0 {
                r.insert(e.th32ProcessID, String::from_utf16_lossy(&e.szExeFile[..len]).to_lowercase());
            }
            ok = Process32NextW(snap, &mut e).is_ok();
        }
        let _ = CloseHandle(snap);
    }
    r
}

fn foreground(own: u32, procs: &HashMap<u32, String>) -> Option<String> {
    unsafe {
        let h: HWND = GetForegroundWindow();
        if h.0.is_null() {
            return None;
        }
        let mut buf = [0u16; 256];
        let n = GetClassNameW(h, &mut buf).max(0) as usize;
        let class = String::from_utf16_lossy(&buf[..n]);
        let mut pid = 0u32;
        GetWindowThreadProcessId(h, Some(&mut pid));
        let exe = if pid != 0 { exe_name(pid, procs) } else { None };
        apps::foreground(&class, pid, own, exe.as_deref())
    }
}

/// eseguibili aperti (minuscoli)
pub(crate) fn process_names() -> HashSet<String> {
    processes().into_values().collect()
}
