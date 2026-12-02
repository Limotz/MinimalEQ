//! Le chiamate all'audio di Windows usate dal motore nuovo: uscite, nomi, sessioni, uscita
//! predefinita, processi. SOLO USCITE vengono modificate: gli ingressi si leggono soltanto (chi
//! usa il microfono), mai cambiati.
// i metodi delle interfacce COM tengono i nomi di Windows
#![allow(non_snake_case)]

use std::collections::HashMap;
use windows::core::{Interface, GUID, HRESULT, PCWSTR, PWSTR};
use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows::Win32::System::Threading::{
    AvSetMmThreadCharacteristicsW, OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::System::Com::StructuredStorage::PropVariantToStringAlloc;
use windows_core::{interface, IUnknown, IUnknown_Vtbl};

/// COM nel thread corrente (multithread), chiuso quando la guardia esce
pub struct Com;

impl Com {
    pub fn init() -> Self {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        Com
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}

/// Servizio "multimedia" di Windows (MMCSS): i thread audio hanno la precedenza anche quando un
/// gioco carica la CPU
pub fn mmcss(task: &str) {
    let w = wide(task);
    let mut idx = 0u32;
    unsafe {
        let _ = AvSetMmThreadCharacteristicsW(PCWSTR(w.as_ptr()), &mut idx);
    }
}

/// I valori minuscoli molto piccoli (denormali) rallentano i filtri di 100 volte quando il suono
/// si spegne: nel thread audio si arrotondano a zero (flush-to-zero + denormals-are-zero).
pub fn no_denormals() {
    #[cfg(target_arch = "x86_64")]
    #[allow(deprecated)]
    unsafe {
        use std::arch::x86_64::{_mm_getcsr, _mm_setcsr};
        _mm_setcsr(_mm_getcsr() | 0x8040);
    }
}

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

unsafe fn take_pwstr(p: PWSTR) -> String {
    if p.is_null() {
        return String::new();
    }
    let s = p.to_string().unwrap_or_default();
    CoTaskMemFree(Some(p.0 as *const _));
    s
}

/// tempo attuale nella stessa unità degli orari audio (100 ns)
pub fn now_hns() -> i64 {
    unsafe {
        let mut c = 0i64;
        let mut f = 0i64;
        let _ = QueryPerformanceCounter(&mut c);
        let _ = QueryPerformanceFrequency(&mut f);
        if f <= 0 {
            return 0;
        }
        ((c as i128) * 10_000_000 / f as i128) as i64
    }
}

pub fn enumerator() -> windows::core::Result<IMMDeviceEnumerator> {
    unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
}

pub fn device_id(d: &IMMDevice) -> Option<String> {
    unsafe { d.GetId().ok().map(|p| take_pwstr(p)) }
}

pub fn friendly_name(d: &IMMDevice) -> Option<String> {
    unsafe {
        let store = d.OpenPropertyStore(STGM_READ).ok()?;
        // il PROPVARIANT si libera da solo uscendo di scena (niente PropVariantClear a mano)
        let pv = store.GetValue(&PKEY_Device_FriendlyName).ok()?;
        let s = PropVariantToStringAlloc(&pv).ok().map(|p| take_pwstr(p));
        s.filter(|x| !x.is_empty())
    }
}

/// uscite attive: (id, dispositivo)
pub fn outputs(en: &IMMDeviceEnumerator) -> Vec<(String, IMMDevice)> {
    let mut v = Vec::new();
    unsafe {
        let Ok(col) = en.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE) else { return v };
        let n = col.GetCount().unwrap_or(0);
        for i in 0..n {
            if let Ok(d) = col.Item(i) {
                if let Some(id) = device_id(&d) {
                    v.push((id, d));
                }
            }
        }
    }
    v
}

/// uscite predefinite per i ruoli 0 (console), 1 (multimedia), 2 (comunicazioni)
pub fn defaults(en: &IMMDeviceEnumerator) -> [Option<String>; 3] {
    let mut r: [Option<String>; 3] = [None, None, None];
    for (role, slot) in r.iter_mut().enumerate() {
        unsafe {
            if let Ok(d) = en.GetDefaultAudioEndpoint(eRender, ERole(role as i32)) {
                *slot = device_id(&d);
            }
        }
    }
    r
}

pub fn device_state(en: &IMMDeviceEnumerator, id: &str) -> Option<u32> {
    let w = wide(id);
    unsafe {
        let d = en.GetDevice(PCWSTR(w.as_ptr())).ok()?;
        d.GetState().ok().map(|s| s.0)
    }
}

pub fn device(en: &IMMDeviceEnumerator, id: &str) -> Option<IMMDevice> {
    let w = wide(id);
    unsafe { en.GetDevice(PCWSTR(w.as_ptr())).ok() }
}

// Interfaccia non documentata (usata da EarTrumpet, SoundSwitch...): cambia l'uscita predefinita
#[interface("f8679f50-850a-41cf-9c72-430f290290c8")]
unsafe trait IPolicyConfig: IUnknown {
    fn GetMixFormat(&self, a: PCWSTR, b: *mut *mut WAVEFORMATEX) -> HRESULT;
    fn GetDeviceFormat(&self, a: PCWSTR, b: i32, c: *mut *mut WAVEFORMATEX) -> HRESULT;
    fn ResetDeviceFormat(&self, a: PCWSTR) -> HRESULT;
    fn SetDeviceFormat(&self, a: PCWSTR, b: *const WAVEFORMATEX, c: *const WAVEFORMATEX) -> HRESULT;
    fn GetProcessingPeriod(&self, a: PCWSTR, b: i32, c: *mut i64, d: *mut i64) -> HRESULT;
    fn SetProcessingPeriod(&self, a: PCWSTR, b: *const i64) -> HRESULT;
    fn GetShareMode(&self, a: PCWSTR, b: *mut core::ffi::c_void) -> HRESULT;
    fn SetShareMode(&self, a: PCWSTR, b: *const core::ffi::c_void) -> HRESULT;
    fn GetPropertyValue(&self, a: PCWSTR, b: *const core::ffi::c_void, c: *mut core::ffi::c_void) -> HRESULT;
    fn SetPropertyValue(&self, a: PCWSTR, b: *const core::ffi::c_void, c: *const core::ffi::c_void) -> HRESULT;
    fn SetDefaultEndpoint(&self, id: PCWSTR, role: ERole) -> HRESULT;
    fn SetEndpointVisibility(&self, a: PCWSTR, b: i32) -> HRESULT;
}

const CLSID_POLICY_CONFIG: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);

/// SOLO USCITE: gli id degli ingressi ({0.0.1.…}) non passano mai di qui
pub fn set_default(id: &str, role: u32) {
    if !id.starts_with("{0.0.0.") {
        return;
    }
    unsafe {
        let Ok(pc) = CoCreateInstance::<_, IPolicyConfig>(&CLSID_POLICY_CONFIG, None, CLSCTX_ALL) else { return };
        let w = wide(id);
        let _ = pc.SetDefaultEndpoint(PCWSTR(w.as_ptr()), ERole(role as i32));
    }
}

// Interfaccia non documentata (la usa EarTrumpet): l'uscita scelta per una singola app in
// Impostazioni → Volume e dispositivi delle app. Due versioni con lo stesso elenco di metodi:
// Windows 10 21H2 / Windows 11 e prima. Contano solo le posizioni nella tabella dei metodi:
// quelli che non si usano hanno firme segnaposto e non vengono mai chiamati.
macro_rules! audio_policy_config {
    ($name:ident, $iid:literal) => {
        #[interface($iid)]
        unsafe trait $name: IUnknown {
            // i tre metodi di IInspectable
            fn GetIids(&self) -> HRESULT;
            fn GetRuntimeClassName(&self) -> HRESULT;
            fn GetTrustLevel(&self) -> HRESULT;
            fn add_CtxVolumeChange(&self) -> HRESULT;
            fn remove_CtxVolumeChanged(&self) -> HRESULT;
            fn add_RingerVibrateStateChanged(&self) -> HRESULT;
            fn remove_RingerVibrateStateChange(&self) -> HRESULT;
            fn SetVolumeGroupGainForId(&self) -> HRESULT;
            fn GetVolumeGroupGainForId(&self) -> HRESULT;
            fn GetActiveVolumeGroupForEndpointId(&self) -> HRESULT;
            fn GetVolumeGroupsForEndpoint(&self) -> HRESULT;
            fn GetCurrentVolumeContext(&self) -> HRESULT;
            fn SetVolumeGroupMuteForId(&self) -> HRESULT;
            fn GetVolumeGroupMuteForId(&self) -> HRESULT;
            fn SetRingerVibrateState(&self) -> HRESULT;
            fn GetRingerVibrateState(&self) -> HRESULT;
            fn SetPreferredChatApplication(&self) -> HRESULT;
            fn ResetPreferredChatApplication(&self) -> HRESULT;
            fn GetPreferredChatApplication(&self) -> HRESULT;
            fn GetCurrentChatApplications(&self) -> HRESULT;
            fn add_ChatContextChanged(&self) -> HRESULT;
            fn remove_ChatContextChanged(&self) -> HRESULT;
            /// `device` = HSTRING dell'uscita; nullo = di nuovo «Predefinito»
            fn SetPersistedDefaultAudioEndpoint(&self, pid: u32, flow: EDataFlow, role: ERole, device: *mut core::ffi::c_void) -> HRESULT;
        }
    };
}
audio_policy_config!(IAudioPolicyConfigFactory, "ab3d4648-e242-459f-b02f-541c70306324");
audio_policy_config!(IAudioPolicyConfigFactoryOld, "2a59116d-6c4f-45e0-a74f-707e3fef9258");

/// Riporta un'app su «Predefinito» (cioè sul CABLE, dove passa per MinimalEQ): toglie l'uscita
/// scelta per lei in Volume e dispositivi delle app. Non può nulla se l'app sceglie l'uscita da
/// un suo menu (Discord, OBS, alcuni giochi). `false` = Windows non ha accettato
pub fn reset_app_output(pid: u32) -> bool {
    use windows::Win32::System::WinRT::RoGetActivationFactory;
    unsafe {
        let class = windows_core::HSTRING::from("Windows.Media.Internal.AudioPolicyConfig");
        let Ok(f) = RoGetActivationFactory::<IUnknown>(&class) else { return false };
        let set = |role: ERole| -> bool {
            if let Ok(n) = f.cast::<IAudioPolicyConfigFactory>() {
                n.SetPersistedDefaultAudioEndpoint(pid, eRender, role, std::ptr::null_mut()).is_ok()
            } else if let Ok(o) = f.cast::<IAudioPolicyConfigFactoryOld>() {
                o.SetPersistedDefaultAudioEndpoint(pid, eRender, role, std::ptr::null_mut()).is_ok()
            } else {
                false
            }
        };
        // Multimedia e Console: le due voci che Windows imposta insieme quando la scegli a mano
        set(eMultimedia) & set(eConsole)
    }
}

/// nome dell'eseguibile in minuscolo ("spotify.exe")
pub fn exe_of(pid: u32) -> Option<String> {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len).is_ok();
        let _ = CloseHandle(h);
        if !ok {
            return None;
        }
        let path = String::from_utf16_lossy(&buf[..len as usize]);
        path.rsplit('\\').next().map(|s| s.to_lowercase())
    }
}

/// pid -> pid del processo padre
pub fn parents() -> HashMap<u32, u32> {
    let mut r = HashMap::new();
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return r };
        let mut e = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut ok = Process32FirstW(snap, &mut e).is_ok();
        while ok {
            if e.th32ParentProcessID != e.th32ProcessID {
                r.insert(e.th32ProcessID, e.th32ParentProcessID);
            }
            ok = Process32NextW(snap, &mut e).is_ok();
        }
        let _ = CloseHandle(snap);
    }
    r
}

#[derive(Clone, Debug)]
pub struct Session {
    pub pid: u32,
    pub exe: String,
    pub device: String,
    /// 0 = inattiva, 1 = attiva, 2 = scaduta
    pub state: i32,
}

/// sessioni audio di tutte le uscite (`capture` = false) o di tutti gli ingressi (solo lettura)
pub fn sessions(en: &IMMDeviceEnumerator, capture: bool, own_pid: u32, exe_cache: &mut HashMap<u32, Option<String>>) -> Vec<Session> {
    let mut list = Vec::new();
    unsafe {
        let flow = if capture { eCapture } else { eRender };
        let Ok(col) = en.EnumAudioEndpoints(flow, DEVICE_STATE_ACTIVE) else { return list };
        let n = col.GetCount().unwrap_or(0);
        for i in 0..n {
            let Ok(dev) = col.Item(i) else { continue };
            let Some(id) = device_id(&dev) else { continue };
            let Ok(mgr) = dev.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) else { continue };
            let Ok(se) = mgr.GetSessionEnumerator() else { continue };
            let count = se.GetCount().unwrap_or(0);
            for k in 0..count {
                let Ok(s) = se.GetSession(k) else { continue };
                let Ok(s2) = s.cast::<IAudioSessionControl2>() else { continue };
                let pid = s2.GetProcessId().unwrap_or(0);
                if pid == 0 || pid == own_pid {
                    continue;
                }
                let Ok(st) = s.GetState() else { continue };
                let exe = exe_cache.entry(pid).or_insert_with(|| exe_of(pid)).clone();
                if let Some(exe) = exe {
                    list.push(Session { pid, exe, device: id.clone(), state: st.0 });
                }
            }
        }
    }
    list
}

/// formato float stereo usato per le catture (Windows converte dal formato dell'app)
pub fn float_format(rate: u32) -> WAVEFORMATEX {
    WAVEFORMATEX {
        wFormatTag: 3, // WAVE_FORMAT_IEEE_FLOAT
        nChannels: 2,
        nSamplesPerSec: rate,
        nAvgBytesPerSec: rate * 8,
        nBlockAlign: 8,
        wBitsPerSample: 32,
        cbSize: 0,
    }
}

pub fn event() -> HANDLE {
    unsafe { windows::Win32::System::Threading::CreateEventW(None, false, false, None).unwrap_or_default() }
}

pub fn close(h: HANDLE) {
    if !h.is_invalid() {
        unsafe {
            let _ = CloseHandle(h);
        }
    }
}

pub fn hr_of(e: &windows::core::Error) -> u32 {
    e.code().0 as u32
}
