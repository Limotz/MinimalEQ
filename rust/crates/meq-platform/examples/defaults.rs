//! stampa le uscite predefinite (console, multimedia, comunicazioni). Solo lettura.
#[cfg(windows)]
fn main() {
    use windows::Win32::Media::Audio::*;
    use windows::Win32::System::Com::*;
    use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;
    use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).unwrap();
        for (n, r) in [("console", eConsole), ("multimedia", eMultimedia), ("comunicazioni", eCommunications)] {
            let d = en.GetDefaultAudioEndpoint(eRender, r).unwrap();
            let ps: IPropertyStore = d.OpenPropertyStore(STGM_READ).unwrap();
            let v = ps.GetValue(&PKEY_Device_FriendlyName).unwrap();
            println!("{n}: {}", v);
            let cl: IAudioClient = d.Activate(CLSCTX_ALL, None).unwrap();
            let f = cl.GetMixFormat().unwrap();
            let w = std::ptr::read_unaligned(f); let (r, b, c) = (w.nSamplesPerSec, w.wBitsPerSample, w.nChannels); println!("   formato del mix: {r} Hz, {b} bit, {c} canali");
        }
    }
}
#[cfg(not(windows))]
fn main() {}
