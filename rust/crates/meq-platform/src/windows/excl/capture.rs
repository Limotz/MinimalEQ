//! Catture (loopback): TUTTO = il loopback classico del CABLE (dove suonano tutte le app); poi
//! una cattura per processo (Windows 10 2004+ / 11) per ogni app con un profilo (lei e i figli).

use super::wasapi::{self, Com};
use crate::excl::log;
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

/// IAudioClient del loopback classico di un'uscita: legge quello che le arriva, non tocca niente.
/// Per TUTTO si usa il CABLE: in una chiamata Discord la cattura per processi di Windows perde
/// ~31 ms ogni 1-2 s (zeri senza nessun segnale), il loopback del CABLE nello stesso momento no
fn activate_endpoint(id: &str) -> Result<IAudioClient, String> {
    let en = wasapi::enumerator().map_err(|_| "uscite non leggibili".to_string())?;
    let dev = wasapi::device(&en, id).ok_or("uscita CABLE non trovata")?;
    unsafe {
        dev.Activate::<IAudioClient>(windows::Win32::System::Com::CLSCTX_ALL, None)
            .map_err(|e| format!("cattura del CABLE non disponibile (0x{:08X})", wasapi::hr_of(&e)))
    }
}

pub fn probe(pid: u32, exclude: bool) -> Result<(), String> {
    activate(pid, exclude).map(|_| ())
}

/// avvia il thread di cattura; la traccia dice quando è viva e se ha avuto un errore
/// `endpoint` = TUTTO dal loopback classico di quell'uscita (il CABLE) invece che dai processi
pub fn start(track: Arc<Track>, master: Option<Arc<Track>>, exclude: bool, endpoint: Option<String>) -> Option<JoinHandle<()>> {
    track.alive.store(true, Ordering::Release);
    let name = format!("cattura {}", track.exe);
    let t2 = Arc::clone(&track);
    let r = std::thread::Builder::new().name(name).spawn(move || {
        let _com = Com::init();
        wasapi::mmcss("Audio");
        if let Err(e) = run(&t2, master, exclude, endpoint.as_deref()) {
            // anche nel registro: la finestra lo mostra, ma la diagnostica deve poterlo vedere
            log::add(format!("cattura di {}: {e}", t2.exe));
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

fn run(track: &Arc<Track>, master: Option<Arc<Track>>, exclude: bool, endpoint: Option<&str>) -> Result<(), String> {
    let cl = match endpoint {
        Some(id) => activate_endpoint(id)?,
        None => activate(track.pid, exclude)?,
    };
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
            // col loopback del CABLE: silenzio suonato sul CABLE, così Windows manda pacchetti anche
            // quando nessuna app suona (altrimenti TUTTO si ferma e sembrerebbe audio in ritardo)
            let keep = endpoint.and_then(|id| Silence::open(id, &fmt));
            while !track.stop.load(Ordering::Acquire) {
                if let Some(k) = &keep {
                    k.top_up();
                }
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
                    } else {
                        tmp[..frames * 2].fill(0.0); // pacchetto segnato silenzioso: zeri, non il pacchetto di prima
                    }
                    super::rec::push(if exclude { super::rec::TUTTO_GREZZO } else { super::rec::APP_GREZZO }, track.rate, &tmp[..frames * 2]);
                    if fl != 0 {
                        super::rec::flag(exclude, fl, frames);
                    }
                    let _ = cap.ReleaseBuffer(fr);
                    let q = if qpc != 0 { qpc as i64 } else { wasapi::now_hns() };
                    // posizione 0 dopo il primo pacchetto = Windows non la dà: si usa l'orario
                    let p = (pos != 0 || first).then_some(pos);
                    first = false;
                    w.write_at(&tmp[..frames * 2], frames, fl, q, p);
                }
            }
            if let Some(k) = &keep {
                k.stop();
            }
            let _ = cl.Stop();
            Ok(())
        })();
        wasapi::close(ev);
        res
    }
}

/// Un flusso di solo silenzio su un'uscita (il CABLE): tiene sveglio il suo loopback.
/// È un'uscita come quella di qualsiasi app, a volume zero: non cambia niente nel sistema.
/// Il periodo a cui lavora VB-CABLE (frame), letto quando si apre il silenzio: 0 = non si sa
/// (si fa conto su 10 ms). Il motore lo usa per decidere quanto anticipo serve
static CABLE_PERIOD: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

pub fn cable_period_frames() -> u32 {
    CABLE_PERIOD.load(Ordering::Relaxed)
}

/// periodo chiesto a VB-CABLE: 10 ms, quello normale di Windows. Con 5 ms (fino all'1/12/2026)
/// Windows fa lavorare a 5 ms anche i giochi che suonano sul CABLE: sotto carico il loro audio
/// non stava al passo e crepitava, senza che il motore vedesse niente (nessuno scatto, nessun
/// pacchetto perso su TUTTO). 10 ms costa ~5 ms di latenza in più ma regge i giochi pesanti
const CABLE_PERIOD_MS: u32 = 10;

struct Silence {
    cl: IAudioClient,
    rc: IAudioRenderClient,
    size: u32,
}

impl Silence {
    fn open(id: &str, fmt: &windows::Win32::Media::Audio::WAVEFORMATEX) -> Option<Self> {
        let en = wasapi::enumerator().ok()?;
        let dev = wasapi::device(&en, id)?;
        unsafe {
            // Prima si prova col periodo corto: questo flusso di silenzio è sempre aperto, e finché
            // c'è Windows fa lavorare VB-CABLE a quel periodo, quindi anche la cattura di TUTTO
            // arriva a pacchetti da 10 ms. Se non va (driver o Windows vecchi), il flusso normale
            if let Some(s) = Self::open_short(&dev) {
                return Some(s);
            }
            CABLE_PERIOD.store(0, Ordering::Relaxed);
            let cl: IAudioClient = dev.Activate(windows::Win32::System::Com::CLSCTX_ALL, None).ok()?;
            // conversione automatica; buffer da 1 s riempito a ogni giro (al massimo ogni 50 ms)
            cl.Initialize(AUDCLNT_SHAREMODE_SHARED, 0x8000_0000 | 0x0800_0000, 10_000_000, 0, fmt, None).ok()?;
            let size = cl.GetBufferSize().ok()?;
            let rc: IAudioRenderClient = cl.GetService().ok()?;
            let s = Self { cl, rc, size };
            s.top_up();
            s.cl.Start().ok()?;
            Some(s)
        }
    }

    /// flusso a periodo corto (IAudioClient3), nel formato del mixer di VB-CABLE
    unsafe fn open_short(dev: &IMMDevice) -> Option<Self> {
        let c3: IAudioClient3 = dev.Activate(windows::Win32::System::Com::CLSCTX_ALL, None).ok()?;
        let mix = c3.GetMixFormat().ok()?;
        let rate = (*mix).nSamplesPerSec;
        let (mut def, mut fund, mut min, mut max) = (0u32, 0u32, 0u32, 0u32);
        let ok = c3.GetSharedModeEnginePeriod(mix, &mut def, &mut fund, &mut min, &mut max).is_ok();
        let want = rate * CABLE_PERIOD_MS / 1000;
        let res = if ok && fund > 0 && min < def {
            // il multiplo del passo più vicino ai 10 ms, dentro i limiti del driver
            let period = (want.div_ceil(fund) * fund).clamp(min, max);
            c3.InitializeSharedAudioStream(0, period, mix, None).ok().map(|_| period)
        } else {
            None
        };
        windows::Win32::System::Com::CoTaskMemFree(Some(mix as *const _));
        res?;
        // il periodo ottenuto davvero: se un'altra app teneva già VB-CABLE a 10 ms resta 10
        let mut cur_fmt: *mut windows::Win32::Media::Audio::WAVEFORMATEX = std::ptr::null_mut();
        let mut cur = 0u32;
        if c3.GetCurrentSharedModeEnginePeriod(&mut cur_fmt, &mut cur).is_ok() {
            windows::Win32::System::Com::CoTaskMemFree(Some(cur_fmt as *const _));
        }
        CABLE_PERIOD.store(cur, Ordering::Relaxed);
        log::add(format!("VB-CABLE: pacchetti da {:.1} ms", cur as f64 * 1000.0 / rate as f64));
        let cl: IAudioClient = c3.cast().ok()?;
        let size = cl.GetBufferSize().ok()?;
        let rc: IAudioRenderClient = cl.GetService().ok()?;
        let s = Self { cl, rc, size };
        s.top_up();
        s.cl.Start().ok()?;
        Some(s)
    }

    fn top_up(&self) {
        unsafe {
            let pad = self.cl.GetCurrentPadding().unwrap_or(self.size);
            let n = self.size.saturating_sub(pad);
            if n > 0 && self.rc.GetBuffer(n).is_ok() {
                let _ = self.rc.ReleaseBuffer(n, AUDCLNT_BUFFERFLAGS_SILENT.0 as u32);
            }
        }
    }

    fn stop(&self) {
        unsafe {
            let _ = self.cl.Stop();
        }
    }
}
