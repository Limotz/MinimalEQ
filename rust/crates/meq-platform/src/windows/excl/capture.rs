//! Cattura per processo (loopback, Windows 10 2004+ / 11): TUTTO = tutti i processi tranne
//! MinimalEQ, poi una cattura per ogni app con un profilo (il processo e i suoi figli).

use super::wasapi::{self, Com};
use crate::excl::ring::{Track, Writer};
use std::sync::atomic::Ordering;
use std::sync::mpsc::{sync_channel, SyncSender};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;
use windows::core::{implement, Interface, IUnknown};
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::Win32::System::Com::BLOB;
use windows::Win32::System::Threading::WaitForSingleObject;
use windows::Win32::System::Variant::VT_BLOB;

#[implement(IActivateAudioInterfaceCompletionHandler)]
struct Done {
    tx: parking_lot::Mutex<Option<SyncSender<()>>>,
}

impl IActivateAudioInterfaceCompletionHandler_Impl for Done_Impl {
    fn ActivateCompleted(&self, _op: windows_core::Ref<IActivateAudioInterfaceAsyncOperation>) -> windows::core::Result<()> {
        if let Some(tx) = self.tx.lock().take() {
            let _ = tx.send(());
        }
        Ok(())
    }
}


/// IAudioClient per la cattura di `pid` (con `exclude` = tutti tranne lui e i suoi figli)
pub(crate) fn activate(pid: u32, exclude: bool) -> Result<IAudioClient, String> {
    unsafe {
        let mut params = AUDIOCLIENT_ACTIVATION_PARAMS {
            ActivationType: AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
            ..Default::default()
        };
        params.Anonymous.ProcessLoopbackParams = AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS {
            TargetProcessId: pid,
            ProcessLoopbackMode: if exclude {
                PROCESS_LOOPBACK_MODE_EXCLUDE_TARGET_PROCESS_TREE
            } else {
                PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE
            },
        };
        // ATTENZIONE: PROPVARIANT di questa libreria si libera da solo (PropVariantClear) quando esce
        // di scena, e libererebbe come memoria dinamica il blob, che qui sta sullo stack: memoria
        // danneggiata e chiusura di MinimalEQ. Va tenuto in ManuallyDrop.
        let mut pv = std::mem::ManuallyDrop::new(PROPVARIANT::default());
        (*pv.Anonymous.Anonymous).vt = VT_BLOB;
        (*pv.Anonymous.Anonymous).Anonymous.blob = BLOB {
            cbSize: std::mem::size_of::<AUDIOCLIENT_ACTIVATION_PARAMS>() as u32,
            pBlobData: &mut params as *mut _ as *mut u8,
        };
        let (tx, rx) = sync_channel(1);
        let handler: IActivateAudioInterfaceCompletionHandler = Done { tx: parking_lot::Mutex::new(Some(tx)) }.into();
        let op = ActivateAudioInterfaceAsync(
            windows::core::w!("VAD\\Process_Loopback"),
            &IAudioClient::IID,
            Some(&*pv as *const PROPVARIANT),
            &handler,
        )
        .map_err(|e| format!("cattura non disponibile (0x{:08X})", wasapi::hr_of(&e)))?;
        if rx.recv_timeout(Duration::from_secs(5)).is_err() {
            return Err("Windows non ha risposto".into());
        }
        let mut hr = windows::core::HRESULT(0);
        let mut unk: Option<IUnknown> = None;
        op.GetActivateResult(&mut hr, &mut unk)
            .map_err(|e| format!("cattura non disponibile (0x{:08X})", wasapi::hr_of(&e)))?;
        if hr.is_err() {
            return Err(format!("cattura non disponibile (0x{:08X})", hr.0 as u32));
        }
        unk.ok_or("cattura non disponibile")?
            .cast::<IAudioClient>()
            .map_err(|_| "cattura non disponibile".to_string())
    }
}

pub fn probe(pid: u32, exclude: bool) -> Result<(), String> {
    activate(pid, exclude).map(|_| ())
}

/// avvia il thread di cattura; la traccia dice quando è viva e se ha avuto un errore
pub fn start(track: Arc<Track>, master: Option<Arc<Track>>, exclude: bool) -> Option<JoinHandle<()>> {
    track.alive.store(true, Ordering::Release);
    let name = format!("cattura {}", track.exe);
    let t2 = Arc::clone(&track);
    let r = std::thread::Builder::new().name(name).spawn(move || {
        let _com = Com::init();
        wasapi::mmcss("Audio");
        if let Err(e) = run(&t2, master, exclude) {
            *t2.error.lock() = Some(e);
        }
        t2.alive.store(false, Ordering::Release);
    });
    match r {
        Ok(h) => Some(h),
        Err(_) => {
            track.alive.store(false, Ordering::Release);
            *track.error.lock() = Some("thread di cattura non avviato".into());
            None
        }
    }
}

fn run(track: &Arc<Track>, master: Option<Arc<Track>>, exclude: bool) -> Result<(), String> {
    let cl = activate(track.pid, exclude)?;
    let fmt = wasapi::float_format(track.rate);
    unsafe {
        // loopback + evento + conversione automatica + ricampionamento di qualità
        let flags = 0x0002_0000 | 0x0004_0000 | 0x8000_0000 | 0x0800_0000;
        cl.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 1_000_000, 0, &fmt, None)
            .map_err(|e| format!("formato non accettato (0x{:08X})", wasapi::hr_of(&e)))?;
        let ev = wasapi::event();
        let res = (|| {
            cl.SetEventHandle(ev).map_err(|_| "cattura non disponibile".to_string())?;
            let cap: IAudioCaptureClient = cl.GetService().map_err(|_| "cattura non disponibile".to_string())?;
            cl.Start().map_err(|_| "cattura non avviata".to_string())?;
            let mut w = Writer::new(Arc::clone(track), master);
            let mut tmp = vec![0f32; track.rate as usize * 2];
            let mut first = true;
            while !track.stop.load(Ordering::Acquire) {
                WaitForSingleObject(ev, 50);
                while !track.stop.load(Ordering::Acquire) {
                    let n = match cap.GetNextPacketSize() {
                        Ok(n) if n > 0 => n,
                        _ => break,
                    };
                    let _ = n;
                    let mut data: *mut u8 = std::ptr::null_mut();
                    let (mut fr, mut fl, mut qpc, mut pos) = (0u32, 0u32, 0u64, 0u64);
                    if cap.GetBuffer(&mut data, &mut fr, &mut fl, Some(&mut pos), Some(&mut qpc)).is_err() {
                        break;
                    }
                    let frames = fr as usize;
                    if frames * 2 > tmp.len() {
                        tmp.resize(frames * 2, 0.0); // pacchetto enorme: succede solo all'avvio
                    }
                    if fl & 2 == 0 && !data.is_null() {
                        std::ptr::copy_nonoverlapping(data as *const f32, tmp.as_mut_ptr(), frames * 2);
                    }
                    let _ = cap.ReleaseBuffer(fr);
                    let q = if qpc != 0 { qpc as i64 } else { wasapi::now_hns() };
                    // posizione 0 dopo il primo pacchetto = Windows non la dà: si usa l'orario
                    let p = (pos != 0 || first).then_some(pos);
                    first = false;
                    w.write_at(&tmp[..frames * 2], frames, fl, q, p);
                }
            }
            let _ = cl.Stop();
            Ok(())
        })();
        wasapi::close(ev);
        res
    }
}
