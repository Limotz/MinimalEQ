//! Catalogo delle app su Windows (prima nell'helper, `Catalog.cs`): collegamenti del menu Start e
//! del desktop, processi con una finestra, icone a 48 px in PNG base64. Solo letture.

use super::apps::AppWatcher;
use super::excl::wasapi::{self, Com};
use super::sysinfo::version_string;
use crate::catalog::Builder;
use base64::Engine as _;
use meq_core::api::AppCatalog;
use meq_core::platform::AppCatalogSource;
use parking_lot::Mutex;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::SystemTime;
use windows::core::{Interface, PWSTR};
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const ICON_PX: i32 = 48;

pub struct Catalog {
    apps: Arc<AppWatcher>,
}

impl Catalog {
    pub fn new(apps: Arc<AppWatcher>) -> Arc<Self> {
        Arc::new(Self { apps })
    }
}

impl AppCatalogSource for Catalog {
    fn list(&self) -> AppCatalog {
        let playing = self.apps.playing();
        // thread a parte: COM tutto suo, qualunque sia quello di chi chiama
        let r = std::thread::Builder::new()
            .name("catalogo".into())
            .spawn(move || {
                let _com = Com::init();
                build(&playing)
            })
            .ok()
            .and_then(|h| h.join().ok());
        r.unwrap_or(AppCatalog {
            supported: true,
            apps: vec![],
            error: Some("Lettura delle app non riuscita: riprova.".into()),
        })
    }
}

fn build(playing: &std::collections::BTreeSet<String>) -> AppCatalog {
    let windir = std::env::var_os("SystemRoot").or_else(|| std::env::var_os("windir")).unwrap_or("C:\\Windows".into());
    let mut b = Builder::new(PathBuf::from(windir));
    add_links(&mut b);
    for path in window_processes() {
        let desc = version_string(&path, "FileDescription");
        b.add_running(&path, desc.as_deref());
    }
    let apps = b
        .finish(playing)
        .into_iter()
        .map(|(mut e, path)| {
            e.icon = icon_cached(&path);
            e
        })
        .collect();
    AppCatalog { supported: true, apps, error: None }
}

// ---------- collegamenti ----------

fn known_folder(id: &windows::core::GUID) -> Option<PathBuf> {
    unsafe {
        let p = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as *const _));
        s.map(PathBuf::from)
    }
}

fn lnk_files(dir: &Path, out: &mut Vec<PathBuf>, depth: u32) {
    if depth > 8 {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let Ok(ft) = e.file_type() else { continue };
        let p = e.path();
        if ft.is_dir() {
            lnk_files(&p, out, depth + 1);
        } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("lnk")) {
            out.push(p);
        }
    }
}

fn add_links(b: &mut Builder) {
    let Ok(link) = (unsafe { CoCreateInstance::<_, IShellLinkW>(&ShellLink, None, CLSCTX_INPROC_SERVER) }) else { return };
    let Ok(file) = link.cast::<IPersistFile>() else { return };
    for id in [&FOLDERID_Programs, &FOLDERID_CommonPrograms, &FOLDERID_Desktop] {
        let Some(root) = known_folder(id) else { continue };
        let mut links = Vec::new();
        lnk_files(&root, &mut links, 0);
        for lnk in links {
            if b.full() {
                return;
            }
            let Some(target) = target_of(&link, &file, &lnk) else { continue };
            if !target.is_file() {
                continue;
            }
            let name = lnk.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
            b.add_link(&name, &target);
        }
    }
}

fn target_of(link: &IShellLinkW, file: &IPersistFile, lnk: &Path) -> Option<PathBuf> {
    let w = wasapi::wide(&lnk.to_string_lossy());
    let mut buf = [0u16; 1024];
    unsafe {
        file.Load(windows::core::PCWSTR(w.as_ptr()), STGM_READ).ok()?;
        link.GetPath(&mut buf, std::ptr::null_mut(), 0).ok()?;
    }
    let end = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
    (end > 0).then(|| PathBuf::from(String::from_utf16_lossy(&buf[..end])))
}

// ---------- processi con una finestra ----------

/// percorsi degli eseguibili che hanno una finestra principale (visibile e senza proprietario)
fn window_processes() -> Vec<PathBuf> {
    unsafe extern "system" fn each(hwnd: HWND, lp: LPARAM) -> windows::core::BOOL {
        unsafe {
            let pids = &mut *(lp.0 as *mut HashSet<u32>);
            if IsWindowVisible(hwnd).as_bool() && GetWindow(hwnd, GW_OWNER).map_or(true, |o| o.is_invalid()) {
                let mut pid = 0u32;
                GetWindowThreadProcessId(hwnd, Some(&mut pid));
                if pid != 0 {
                    pids.insert(pid);
                }
            }
        }
        true.into()
    }
    let mut pids: HashSet<u32> = HashSet::new();
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&mut pids as *mut _ as isize));
    }
    let own = std::process::id();
    let mut seen = HashSet::new();
    pids.into_iter()
        .filter(|p| *p != own)
        .filter_map(full_path)
        .filter(|p| seen.insert(p.to_string_lossy().to_lowercase()))
        .collect()
}

fn full_path(pid: u32) -> Option<PathBuf> {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len).is_ok();
        let _ = CloseHandle(h);
        ok.then(|| PathBuf::from(String::from_utf16_lossy(&buf[..len as usize])))
    }
}

// ---------- icone ----------

/// le icone non cambiano finché l'eseguibile resta lo stesso: si rifanno solo se il file cambia
/// eseguibile → (data di modifica, icona in PNG base64)
type IconCache = HashMap<PathBuf, (Option<SystemTime>, Option<String>)>;

fn icon_cached(path: &Path) -> Option<String> {
    static CACHE: OnceLock<Mutex<IconCache>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let mtime = std::fs::metadata(path).and_then(|m| m.modified()).ok();
    if let Some((t, icon)) = cache.lock().get(path) {
        if *t == mtime {
            return icon.clone();
        }
    }
    let icon = icon_png(path).map(|png| base64::engine::general_purpose::STANDARD.encode(png));
    cache.lock().insert(path.to_path_buf(), (mtime, icon.clone()));
    icon
}

/// prima icona dell'eseguibile a 48x48, in PNG (con trasparenza)
fn icon_png(file: &Path) -> Option<Vec<u8>> {
    let w = wasapi::wide(&file.to_string_lossy());
    if w.len() > 260 {
        return None;
    }
    let mut name = [0u16; 260];
    name[..w.len()].copy_from_slice(&w);
    let mut icons = [HICON::default()];
    let mut ids = 0u32;
    unsafe {
        let n = PrivateExtractIconsW(&name, 0, ICON_PX, ICON_PX, Some(&mut icons), Some(&mut ids), 0);
        if n == 0 || n == u32::MAX || icons[0].is_invalid() {
            return None;
        }
        let rgba = icon_rgba(icons[0]);
        let _ = DestroyIcon(icons[0]);
        encode_png(&rgba?, ICON_PX as u32)
    }
}

/// pixel RGBA dell'icona; le icone vecchie senza canale alfa usano la maschera
unsafe fn icon_rgba(icon: HICON) -> Option<Vec<u8>> {
    unsafe {
        let mut info = ICONINFO::default();
        GetIconInfo(icon, &mut info).ok()?;
        let px = (ICON_PX * ICON_PX) as usize;
        let dc = GetDC(None);
        let read = |bm: HBITMAP| -> Option<Vec<u8>> {
            if bm.is_invalid() {
                return None;
            }
            let mut bi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: ICON_PX,
                    biHeight: -ICON_PX, // dall'alto in basso
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut buf = vec![0u8; px * 4];
            let got = GetDIBits(dc, bm, 0, ICON_PX as u32, Some(buf.as_mut_ptr() as *mut _), &mut bi, DIB_RGB_COLORS);
            (got == ICON_PX).then_some(buf)
        };
        let color = read(info.hbmColor);
        let mask = read(info.hbmMask);
        ReleaseDC(None, dc);
        if !info.hbmColor.is_invalid() {
            let _ = DeleteObject(info.hbmColor.into());
        }
        if !info.hbmMask.is_invalid() {
            let _ = DeleteObject(info.hbmMask.into());
        }
        let mut c = color?;
        let has_alpha = c.chunks_exact(4).any(|p| p[3] != 0);
        for (i, p) in c.chunks_exact_mut(4).enumerate() {
            p.swap(0, 2); // BGRA -> RGBA
            if !has_alpha {
                // maschera: bianco = trasparente
                let transparent = mask.as_ref().is_some_and(|m| m[i * 4] != 0);
                p[3] = if transparent { 0 } else { 255 };
            }
        }
        Some(c)
    }
}

fn encode_png(rgba: &[u8], size: u32) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, size, size);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut w = enc.write_header().ok()?;
        w.write_image_data(rgba).ok()?;
    }
    Some(out)
}
