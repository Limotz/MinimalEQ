//! Prova: cattura per 2 minuti l'uscita predefinita (con MinimalEQ acceso è il CABLE) con il loopback
//! classico del dispositivo, non quello per processi. Scrive `%APPDATA%\MinimalEQ\rec-cable.wav` e
//! dice quante discontinuità segnala Windows e quanti campioni arrivano al secondo.
//! Legge soltanto: nessun dispositivo viene cambiato.
//! cargo run --release -p meq-platform --example loopcab

#[cfg(windows)]
fn main() {
    use std::io::{Seek, SeekFrom, Write};
    use windows::Win32::Media::Audio::*;
    use windows::Win32::System::Com::*;

    const SECONDS: u64 = 180;
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).unwrap();
        let dev = en.GetDefaultAudioEndpoint(eRender, eConsole).unwrap();
        let cl: IAudioClient = dev.Activate(CLSCTX_ALL, None).unwrap();
        let rate = 48000u32;
        let fmt = WAVEFORMATEX {
            wFormatTag: 3,
            nChannels: 2,
            nSamplesPerSec: rate,
            nAvgBytesPerSec: rate * 8,
            nBlockAlign: 8,
            wBitsPerSample: 32,
            cbSize: 0,
        };
        // loopback + conversione automatica di qualità
        cl.Initialize(AUDCLNT_SHAREMODE_SHARED, 0x0002_0000 | 0x8000_0000 | 0x0800_0000, 1_000_000, 0, &fmt, None).unwrap();
        let cap: IAudioCaptureClient = cl.GetService().unwrap();
        let path = std::path::PathBuf::from(std::env::var_os("APPDATA").unwrap()).join("MinimalEQ").join("rec-cable.wav");
        let mut f = std::fs::File::create(&path).unwrap();
        f.write_all(&[0u8; 44]).unwrap();
        cl.Start().unwrap();
        println!("registro {} s in {}", SECONDS, path.display());
        let start = std::time::Instant::now();
        let (mut frames_all, mut disc, mut silent, mut last_pos, mut pos_jumps) = (0u64, 0u32, 0u32, None::<u64>, 0u32);
        let (mut sec_frames, mut sec_t) = (0u64, std::time::Instant::now());
        while start.elapsed().as_secs() < SECONDS {
            std::thread::sleep(std::time::Duration::from_millis(3));
            loop {
                let n = cap.GetNextPacketSize().unwrap_or(0);
                if n == 0 {
                    break;
                }
                let mut data: *mut u8 = std::ptr::null_mut();
                let (mut fr, mut fl, mut pos, mut qpc) = (0u32, 0u32, 0u64, 0u64);
                if cap.GetBuffer(&mut data, &mut fr, &mut fl, Some(&mut pos), Some(&mut qpc)).is_err() {
                    break;
                }
                let n = fr as usize * 2;
                let mut buf = vec![0f32; n];
                if fl & 2 == 0 && !data.is_null() {
                    std::ptr::copy_nonoverlapping(data as *const f32, buf.as_mut_ptr(), n);
                } else {
                    silent += 1;
                }
                let _ = cap.ReleaseBuffer(fr);
                if fl & 1 != 0 {
                    disc += 1;
                    println!("{:7.3} s  discontinuità segnalata da Windows", start.elapsed().as_secs_f64());
                }
                if let Some(lp) = last_pos {
                    if pos != lp {
                        pos_jumps += 1;
                        if pos_jumps <= 20 {
                            println!("{:7.3} s  posizione saltata di {} campioni", start.elapsed().as_secs_f64(), pos as i64 - lp as i64);
                        }
                    }
                }
                last_pos = Some(pos + fr as u64);
                let b: Vec<u8> = buf.iter().flat_map(|v| v.to_le_bytes()).collect();
                f.write_all(&b).unwrap();
                frames_all += fr as u64;
                sec_frames += fr as u64;
            }
            if sec_t.elapsed().as_secs() >= 10 {
                println!("{:7.1} s  {:.0} campioni/s", start.elapsed().as_secs_f64(), sec_frames as f64 / sec_t.elapsed().as_secs_f64());
                sec_frames = 0;
                sec_t = std::time::Instant::now();
            }
        }
        let _ = cl.Stop();
        let bytes = (frames_all * 8) as u32;
        let mut h = Vec::new();
        h.extend_from_slice(b"RIFF");
        h.extend_from_slice(&(36 + bytes).to_le_bytes());
        h.extend_from_slice(b"WAVEfmt ");
        h.extend_from_slice(&16u32.to_le_bytes());
        h.extend_from_slice(&3u16.to_le_bytes());
        h.extend_from_slice(&2u16.to_le_bytes());
        h.extend_from_slice(&rate.to_le_bytes());
        h.extend_from_slice(&(rate * 8).to_le_bytes());
        h.extend_from_slice(&8u16.to_le_bytes());
        h.extend_from_slice(&32u16.to_le_bytes());
        h.extend_from_slice(b"data");
        h.extend_from_slice(&bytes.to_le_bytes());
        f.seek(SeekFrom::Start(0)).unwrap();
        f.write_all(&h).unwrap();
        println!(
            "fine: {:.1} s di audio in {:.1} s, discontinuità {disc}, pacchetti silenziosi {silent}, salti di posizione {pos_jumps}",
            frames_all as f64 / rate as f64,
            start.elapsed().as_secs_f64()
        );
    }
}

#[cfg(not(windows))]
fn main() {}
