//! L'unica operazione che richiede i permessi di amministratore: installare VB-CABLE. MinimalEQ
//! si rilancia come amministratore con `--admin …` (una richiesta UAC), fa solo quel lavoro senza
//! finestre ed esce con un codice. L'app normale non è mai amministratore.
//!
//! Codici di uscita: 0 fatto, 1 errore, 3 permessi negati, 4 verifica del file non riuscita,
//! 5 tempo scaduto.
//!
//! Sicurezza: l'installer si copia in una cartella creata dall'amministratore in `%windir%\Temp`
//! (un programma senza permessi non può cambiarli) e si verifica lì, con la firma digitale di
//! VB-Audio. Solo uscite: gli ingressi non si toccano mai.

use super::excl::control::restore_defaults;
use super::excl::wasapi::{self, Com};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use windows::core::PCWSTR;
use windows::Win32::Foundation::*;
use windows::Win32::Security::Cryptography::*;
use windows::Win32::Security::WinTrust::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Shell::*;

const VB_SIGNER: &[&str] = &["CN=BUREL VINCENT", "SERIALNUMBER=423 734 177"];

pub const OK: i32 = 0;
pub const ERROR: i32 = 1;
pub const DENIED: i32 = 3;
pub const VERIFY: i32 = 4;
pub const TIMEOUT: i32 = 5;

// ---------- riga di comando ----------

/// Da chiamare all'inizio di `main`: `Some(codice)` se MinimalEQ è stato avviato per un lavoro
/// senza finestra (`--admin …` o `--restore`), da cui uscire subito.
pub fn command_line() -> Option<i32> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    let code = match a.as_slice() {
        ["--restore", ..] => {
            let _com = Com::init();
            restore_defaults(&std::env::current_exe().unwrap_or_default());
            OK
        }
        // dal programma di disinstallazione: "--uninstall" o "--uninstall cable"
        ["--uninstall", rest @ ..] => uninstall(rest.contains(&"cable")),
        ["--admin", "setup-cable", zip, defaults] => cable_admin(Path::new(zip), defaults),
        ["--admin", "remove-cable"] => remove_cable_admin(),
        ["--admin", ..] => ERROR,
        _ => return None,
    };
    Some(code)
}

// ---------- disinstallazione ----------

/// Prima che il disinstallatore cancelli i file: MinimalEQ si chiude, l'uscita audio predefinita
/// torna quella di prima (se è ancora su CABLE), sparisce l'avvio con Windows. Con `cable` toglie
/// anche VB-CABLE (una richiesta UAC). I profili in %APPDATA% restano.
fn uninstall(cable: bool) -> i32 {
    close_others();
    let _com = Com::init();
    restore_defaults(&std::env::current_exe().unwrap_or_default());
    let _ = crate::run::command(Path::new("reg.exe"))
        .args(["delete", r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run", "/v", "MinimalEQ", "/f"])
        .status();
    if cable {
        return elevate(&["--admin", "remove-cable"], Duration::from_secs(3 * 60));
    }
    OK
}

/// chiude le altre copie di MinimalEQ in esecuzione (altrimenti rimetterebbero CABLE predefinito)
fn close_others() {
    use windows::Win32::System::Diagnostics::ToolHelp::*;
    let me = std::process::id();
    let mut pids = Vec::new();
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return };
        let mut e = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut ok = Process32FirstW(snap, &mut e).is_ok();
        while ok {
            let len = e.szExeFile.iter().position(|&c| c == 0).unwrap_or(e.szExeFile.len());
            let name = String::from_utf16_lossy(&e.szExeFile[..len]).to_lowercase();
            if name == "minimaleq.exe" && e.th32ProcessID != me {
                pids.push(e.th32ProcessID);
            }
            ok = Process32NextW(snap, &mut e).is_ok();
        }
        let _ = CloseHandle(snap);
        for pid in pids {
            if let Ok(h) = OpenProcess(PROCESS_TERMINATE | PROCESS_SYNCHRONIZE, false, pid) {
                let _ = TerminateProcess(h, 0);
                WaitForSingleObject(h, 3000);
                let _ = CloseHandle(h);
            }
        }
    }
}

/// Toglie il driver di VB-CABLE (solo il cavo base: non i cavi A/B né Voicemeeter). Si riconosce
/// dal catalogo firmato indicato nel suo .inf in %windir%\INF; lo toglie `pnputil` di Windows.
fn remove_cable_admin() -> i32 {
    let win = std::env::var_os("SystemRoot").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    let pnputil = win.join("System32").join("pnputil.exe");
    let mut found = false;
    let mut failed = false;
    for inf in cable_infs(&win.join("INF")) {
        found = true;
        let name = inf.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        if run_wait(&pnputil, &["/delete-driver", &name, "/uninstall", "/force"], &win, Duration::from_secs(120)) != Some(0) {
            failed = true;
        }
    }
    if !found || failed {
        ERROR
    } else {
        OK
    }
}

/// i file oem*.inf del driver di VB-CABLE (catalogo "vbMmeCable…_win…cat")
fn cable_infs(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir(dir) else { return out };
    for e in rd.flatten() {
        let p = e.path();
        let n = p.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
        if !(n.starts_with("oem") && n.ends_with(".inf")) {
            continue;
        }
        let Ok(bytes) = std::fs::read(&p) else { continue };
        let text = if bytes.starts_with(&[0xFF, 0xFE]) {
            let w: Vec<u16> = bytes[2..].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
            String::from_utf16_lossy(&w)
        } else {
            String::from_utf8_lossy(&bytes).into_owned()
        };
        if text.lines().any(|l| is_cable_catalog(l)) {
            out.push(p);
        }
    }
    out
}

/// "CatalogFile = vbMmeCable64_win10.cat": il cavo base sì, "vbMmeCableA…" (cavi A/B) no
fn is_cable_catalog(line: &str) -> bool {
    let l = line.trim().to_lowercase().replace(' ', "");
    let Some(v) = l.strip_prefix("catalogfile").and_then(|r| r.split_once('=').map(|(_, v)| v.to_string())) else {
        return false;
    };
    let v = v.split(';').next().unwrap_or("").trim().to_string();
    let Some(rest) = v.strip_prefix("vbaudio_cable").or_else(|| v.strip_prefix("vbmmecable")) else { return false };
    let rest = ["64arm", "arm64", "64"].iter().find_map(|p| rest.strip_prefix(p)).unwrap_or(rest);
    rest.starts_with("_win") && rest.ends_with(".cat")
}

#[cfg(test)]
mod cable_tests {
    use super::is_cable_catalog;

    #[test]
    fn riconosce_solo_il_cavo_base() {
        assert!(is_cable_catalog("CatalogFile=vbaudio_cable64_win10.cat"));
        assert!(is_cable_catalog("CatalogFile = vbMmeCable64_win10.cat ; commento"));
        assert!(is_cable_catalog("CatalogFile=vbaudio_cable64arm_win10.cat"));
        assert!(!is_cable_catalog("CatalogFile=vbaudio_cablea64_win10.cat"));
        assert!(!is_cable_catalog("CatalogFile=vbaudio_cableb64_win10.cat"));
        assert!(!is_cable_catalog("CatalogFile=vbaudiovmvaio64_win10.cat"));
        assert!(!is_cable_catalog("DriverVer = 10/31/2026,3.5.2.0"));
    }
}

// ---------- lato utente (MinimalEQ normale) ----------

/// installa VB-CABLE dal pacchetto zip ufficiale
pub fn setup_cable(zip: &Path) -> i32 {
    if !zip.is_file() {
        return ERROR;
    }
    elevate(&["--admin", "setup-cable", &zip.to_string_lossy(), &output_defaults()], Duration::from_secs(12 * 60))
}

/// uscite predefinite adesso (console, multimedia, comunicazioni), lette nella sessione
/// dell'utente e passate all'amministratore
fn output_defaults() -> String {
    let _com = Com::init();
    let d = wasapi::enumerator().map(|en| wasapi::defaults(&en)).unwrap_or_default();
    d.iter().map(|s| s.clone().unwrap_or_default()).collect::<Vec<_>>().join(",")
}

fn quote(a: &str) -> String {
    // niente virgolette dentro, e una "\" finale chiuderebbe male l'argomento
    format!("\"{}\"", a.replace('"', "").trim_end_matches('\\'))
}

/// avvia `exe` con "Esegui come amministratore"; `wait` = aspetta e restituisce il codice
fn shell_runas(exe: &Path, params: &str, dir: Option<&Path>, wait: bool) -> Result<Option<HANDLE>, i32> {
    let f = wasapi::wide(&exe.to_string_lossy());
    let p = wasapi::wide(params);
    let d = dir.map(|d| wasapi::wide(&d.to_string_lossy()));
    let verb = wasapi::wide("runas");
    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: if wait { SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC } else { SEE_MASK_NOASYNC },
        lpVerb: PCWSTR(verb.as_ptr()),
        lpFile: PCWSTR(f.as_ptr()),
        lpParameters: PCWSTR(p.as_ptr()),
        lpDirectory: d.as_ref().map_or(PCWSTR::null(), |d| PCWSTR(d.as_ptr())),
        nShow: if wait { 0 } else { 1 }, // SW_HIDE / SW_SHOWNORMAL
        ..Default::default()
    };
    unsafe {
        if let Err(e) = ShellExecuteExW(&mut info) {
            // l'utente ha detto no alla richiesta UAC
            return Err(if e.code() == ERROR_CANCELLED.to_hresult() { DENIED } else { ERROR });
        }
    }
    Ok((!info.hProcess.is_invalid()).then_some(info.hProcess))
}

/// MinimalEQ stesso come amministratore, con questi argomenti; aspetta il codice di uscita
fn elevate(args: &[&str], timeout: Duration) -> i32 {
    let Ok(exe) = std::env::current_exe() else { return ERROR };
    let params = args.iter().map(|a| quote(a)).collect::<Vec<_>>().join(" ");
    match shell_runas(&exe, &params, None, true) {
        Err(c) => c,
        Ok(None) => ERROR,
        Ok(Some(h)) => unsafe {
            let r = WaitForSingleObject(h, timeout.as_millis().min(u32::MAX as u128) as u32);
            let mut code = 1u32;
            let ok = r == WAIT_OBJECT_0 && GetExitCodeProcess(h, &mut code).is_ok();
            let _ = CloseHandle(h);
            if r != WAIT_OBJECT_0 {
                TIMEOUT
            } else if ok {
                code as i32
            } else {
                ERROR
            }
        },
    }
}

// ---------- lato amministratore ----------

/// cartella in %windir%\Temp creata dall'amministratore: chi non ha i permessi non la cambia
struct SafeDir(PathBuf);

impl SafeDir {
    fn new() -> Option<Self> {
        let win = std::env::var_os("SystemRoot").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        let dir = win.join("Temp").join(format!("MinimalEQ-setup-{:x}{:x}", std::process::id(), nanos));
        std::fs::create_dir(&dir).ok()?;
        Some(Self(dir))
    }
}

impl Drop for SafeDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// esegue e aspetta al massimo `timeout`; `None` = tempo scaduto o non partito
fn run_wait(exe: &Path, args: &[&str], cwd: &Path, timeout: Duration) -> Option<i32> {
    let mut child = crate::run::command(exe).args(args).current_dir(cwd).spawn().ok()?;
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(st)) => return Some(st.code().unwrap_or(-1)),
            Ok(None) if start.elapsed() < timeout => std::thread::sleep(Duration::from_millis(200)),
            _ => {
                let _ = child.kill();
                return None;
            }
        }
    }
}

fn find_file(dir: &Path, name: &str) -> Option<PathBuf> {
    for e in std::fs::read_dir(dir).ok()?.flatten() {
        let p = e.path();
        if p.is_dir() {
            if let Some(f) = find_file(&p, name) {
                return Some(f);
            }
        } else if p.file_name().is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case(name)) {
            return Some(p);
        }
    }
    None
}

fn cable_admin(zip: &Path, defaults: &str) -> i32 {
    let Some(dir) = SafeDir::new() else { return ERROR };
    let copy = dir.0.join("pack.zip");
    let files = dir.0.join("pack");
    if std::fs::copy(zip, &copy).is_err() || std::fs::create_dir(&files).is_err() {
        return ERROR;
    }
    // estrazione con tar.exe di Windows (legge anche gli zip)
    let win = std::env::var_os("SystemRoot").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    let tar = win.join("System32").join("tar.exe");
    let (c, f) = (copy.to_string_lossy().to_string(), files.to_string_lossy().to_string());
    if run_wait(&tar, &["-xf", &c, "-C", &f], &dir.0, Duration::from_secs(120)) != Some(0) {
        return ERROR;
    }
    // Windows su ARM64 ha la cartella SysArm32 (anche visto da un programma x64 emulato)
    let arm = win.join("SysArm32").is_dir();
    let exe = arm
        .then(|| find_file(&files, "VBCABLE_Setup_ARM64.exe"))
        .flatten()
        .or_else(|| find_file(&files, "VBCABLE_Setup_x64.exe"));
    let Some(exe) = exe else { return VERIFY };
    if !signed_by(&exe, VB_SIGNER) {
        return VERIFY;
    }
    // -i = installa, -h = senza finestre (Windows può comunque chiedere conferma per il driver)
    let cwd = exe.parent().unwrap_or(&dir.0).to_path_buf();
    if run_wait(&exe, &["-i", "-h"], &cwd, Duration::from_secs(10 * 60)).is_none() {
        return TIMEOUT;
    }
    // Windows a volte rende predefinito il nuovo cavo: si rimette l'uscita di prima, più volte per
    // qualche secondo perché il cambio può arrivare in ritardo
    let _com = Com::init();
    let wanted: Vec<&str> = defaults.split(',').collect();
    for _ in 0..12 {
        restore_outputs(&wanted);
        std::thread::sleep(Duration::from_secs(1));
    }
    OK
}

fn restore_outputs(wanted: &[&str]) {
    if wanted.len() != 3 {
        return;
    }
    let Ok(en) = wasapi::enumerator() else { return };
    let now = wasapi::defaults(&en);
    for (role, id) in wanted.iter().enumerate() {
        if !id.is_empty() && now[role].as_deref() != Some(*id) {
            wasapi::set_default(id, role as u32);
        }
    }
}

// ---------- firma digitale ----------

/// firma valida per Windows e il certificato contiene tutte le parti indicate
fn signed_by(file: &Path, required: &[&str]) -> bool {
    let w = wasapi::wide(&file.to_string_lossy());
    unsafe {
        let mut fi = WINTRUST_FILE_INFO {
            cbStruct: std::mem::size_of::<WINTRUST_FILE_INFO>() as u32,
            pcwszFilePath: PCWSTR(w.as_ptr()),
            ..Default::default()
        };
        let mut data = WINTRUST_DATA {
            cbStruct: std::mem::size_of::<WINTRUST_DATA>() as u32,
            dwUIChoice: WINTRUST_DATA_UICHOICE(2), // nessuna finestra
            fdwRevocationChecks: WTD_REVOKE_NONE,
            dwUnionChoice: WTD_CHOICE_FILE,
            dwStateAction: WTD_STATEACTION_VERIFY,
            ..Default::default()
        };
        data.Anonymous.pFile = &mut fi;
        let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
        let trusted = WinVerifyTrust(HWND(-1isize as *mut _), &mut action, &mut data as *mut _ as *mut _) == 0;
        let mut ok = false;
        if trusted {
            if let Some(subject) = signer_subject(data.hWVTStateData) {
                let s = subject.to_uppercase();
                ok = required.iter().all(|r| s.contains(&r.to_uppercase()));
            }
        }
        data.dwStateAction = WTD_STATEACTION_CLOSE;
        WinVerifyTrust(HWND(-1isize as *mut _), &mut action, &mut data as *mut _ as *mut _);
        ok
    }
}

/// "CN=…, SERIALNUMBER=…" del certificato che ha firmato
unsafe fn signer_subject(state: HANDLE) -> Option<String> {
    unsafe {
        let prov = WTHelperProvDataFromStateData(state);
        if prov.is_null() {
            return None;
        }
        let sgnr = WTHelperGetProvSignerFromChain(prov, 0, false, 0);
        if sgnr.is_null() || (*sgnr).csCertChain == 0 || (*sgnr).pasCertChain.is_null() {
            return None;
        }
        let cert = (*(*sgnr).pasCertChain).pCert;
        if cert.is_null() || (*cert).pCertInfo.is_null() {
            return None;
        }
        let name = &(*(*cert).pCertInfo).Subject;
        let n = CertNameToStrW(X509_ASN_ENCODING, name, CERT_X500_NAME_STR, None);
        if n <= 1 {
            return None;
        }
        let mut buf = vec![0u16; n as usize];
        CertNameToStrW(X509_ASN_ENCODING, name, CERT_X500_NAME_STR, Some(&mut buf));
        Some(String::from_utf16_lossy(&buf[..n as usize - 1]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arguments_are_quoted_safely() {
        assert_eq!(quote(r"C:\Users\io\AppData\Local\Temp\MinimalEQ-setup\"), r#""C:\Users\io\AppData\Local\Temp\MinimalEQ-setup""#);
        assert_eq!(quote(r#"a"b"#), r#""ab""#);
    }

    #[test]
    fn signature_check_rejects_unsigned_and_other_signers() {
        // un file qualsiasi senza firma
        let tmp = std::env::temp_dir().join("meq-unsigned-test.exe");
        std::fs::write(&tmp, b"MZ").unwrap();
        assert!(!signed_by(&tmp, &[""]));
        let _ = std::fs::remove_file(&tmp);
        // un programma firmato da Microsoft non passa come VB-Audio
        let np = PathBuf::from(std::env::var("SystemRoot").unwrap_or_default()).join(r"System32\tar.exe");
        if np.is_file() {
            assert!(!signed_by(&np, VB_SIGNER));
        }
        // un programma firmato con la firma dentro il file: il firmatario si legge
        let edge = PathBuf::from(r"C:Program Files (x86)MicrosoftdgeApplicationmsedge.exe");
        if edge.is_file() {
            assert!(signed_by(&edge, &["CN=Microsoft Corporation"]));
            assert!(!signed_by(&edge, VB_SIGNER));
        }
    }
}
