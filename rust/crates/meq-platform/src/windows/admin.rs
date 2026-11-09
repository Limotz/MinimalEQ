//! Operazioni che richiedono i permessi di amministratore (prima nell'helper, `Setup.cs` e
//! `Link`): MinimalEQ si rilancia come amministratore con `--admin …` (una richiesta UAC), fa
//! solo quel lavoro senza finestre ed esce con un codice. L'app normale non è mai amministratore.
//!
//! Codici di uscita (gli stessi dell'helper): 0 fatto, 1 errore, 3 permessi negati, 4 verifica
//! del file non riuscita, 5 tempo scaduto, 10 Equalizer APO sì ma VB-CABLE no.
//!
//! Sicurezza: gli installer si copiano in una cartella creata dall'amministratore in
//! `%windir%\Temp` (un programma senza permessi non può cambiarli) e si verificano lì: MD5 per
//! Equalizer APO, firma digitale di VB-Audio per VB-CABLE. Solo uscite: gli ingressi non si
//! toccano mai.

use super::excl::control::restore_defaults;
use super::excl::wasapi::{self, Com};
use super::sysinfo::{apo_config_path, apo_install_path, apo_linked};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Security::Authorization::*;
use windows::Win32::Security::Cryptography::*;
use windows::Win32::Security::WinTrust::*;
use windows::Win32::Security::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Shell::*;

pub const APO_MD5: &str = "410aab9749ae4673b950bc29a4eb226f";
const VB_SIGNER: &[&str] = &["CN=BUREL VINCENT", "SERIALNUMBER=423 734 177"];
pub const ACTIVE_FILE: &str = "minimaleq-active.txt";

pub const OK: i32 = 0;
pub const ERROR: i32 = 1;
pub const DENIED: i32 = 3;
pub const VERIFY: i32 = 4;
pub const TIMEOUT: i32 = 5;
pub const APO_ONLY: i32 = 10;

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
        ["--admin", "setup-apo", sid, installer] => apo_admin(sid, Path::new(installer)),
        ["--admin", "setup-cable", zip, defaults] => cable_admin(Path::new(zip), defaults),
        ["--admin", "setup-all", sid, apo, cable, defaults] => all_admin(sid, apo, cable, defaults),
        ["--admin", "link", sid, dir] => match do_link(sid, Path::new(dir)) {
            Ok(()) => OK,
            Err(_) => ERROR,
        },
        ["--admin", ..] => ERROR,
        _ => return None,
    };
    Some(code)
}

// ---------- lato utente (MinimalEQ normale) ----------

/// installa Equalizer APO (installer già scaricato) e lo collega
pub fn setup_apo(installer: &Path) -> i32 {
    if !installer.is_file() {
        return ERROR;
    }
    let Some(sid) = user_sid() else { return ERROR };
    elevate(&["--admin", "setup-apo", &sid, &installer.to_string_lossy()], Duration::from_secs(35 * 60))
}

/// installa VB-CABLE dal pacchetto zip ufficiale
pub fn setup_cable(zip: &Path) -> i32 {
    if !zip.is_file() {
        return ERROR;
    }
    elevate(&["--admin", "setup-cable", &zip.to_string_lossy(), &output_defaults()], Duration::from_secs(12 * 60))
}

/// entrambi con UNA sola richiesta di permessi; `None` = quel pezzo non serve
pub fn setup_all(apo: Option<&Path>, cable: Option<&Path>) -> i32 {
    if apo.is_none() && cable.is_none() {
        return OK;
    }
    if apo.is_some_and(|p| !p.is_file()) || cable.is_some_and(|p| !p.is_file()) {
        return ERROR;
    }
    let Some(sid) = user_sid() else { return ERROR };
    let arg = |p: Option<&Path>| p.map_or("-".to_string(), |p| p.to_string_lossy().to_string());
    elevate(
        &["--admin", "setup-all", &sid, &arg(apo), &arg(cable), &output_defaults()],
        Duration::from_secs(40 * 60),
    )
}

/// collega Equalizer APO a MinimalEQ: prova direttamente, poi con i permessi (UAC)
pub fn link(dir: &Path) -> bool {
    if !dir.is_dir() {
        return false;
    }
    let Some(sid) = user_sid() else { return false };
    if do_link(&sid, dir).is_ok() && apo_linked(dir) {
        return true;
    }
    elevate(&["--admin", "link", &sid, &dir.to_string_lossy()], Duration::from_secs(5 * 60));
    apo_linked(dir)
}

/// la scelta dei dispositivi di Equalizer APO: chiede da sola i permessi
pub fn device_selector() -> i32 {
    let Some(install) = apo_install_path() else { return ERROR };
    let exe = ["DeviceSelector.exe", "Configurator.exe"].iter().map(|n| install.join(n)).find(|p| p.is_file());
    let Some(exe) = exe else { return ERROR };
    match shell_runas(&exe, "", Some(&install), false) {
        Ok(_) => OK,
        Err(c) => c,
    }
}

/// uscite predefinite adesso (console, multimedia, comunicazioni), lette nella sessione
/// dell'utente e passate all'amministratore
fn output_defaults() -> String {
    let _com = Com::init();
    let d = wasapi::enumerator().map(|en| wasapi::defaults(&en)).unwrap_or_default();
    d.iter().map(|s| s.clone().unwrap_or_default()).collect::<Vec<_>>().join(",")
}

/// SID dell'utente che ha avviato MinimalEQ (riceve il permesso di scrivere il file dell'EQ)
fn user_sid() -> Option<String> {
    unsafe {
        let mut tok = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut tok).ok()?;
        let mut len = 0u32;
        let _ = GetTokenInformation(tok, TokenUser, None, 0, &mut len);
        let mut buf = vec![0u8; len.max(64) as usize];
        let r = GetTokenInformation(tok, TokenUser, Some(buf.as_mut_ptr() as *mut _), buf.len() as u32, &mut len);
        let _ = CloseHandle(tok);
        r.ok()?;
        let user = &*(buf.as_ptr() as *const TOKEN_USER);
        let mut s = PWSTR::null();
        ConvertSidToStringSidW(user.User.Sid, &mut s).ok()?;
        let out = s.to_string().ok();
        let _ = LocalFree(Some(HLOCAL(s.0 as *mut _)));
        out
    }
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

fn apo_admin(sid: &str, installer: &Path) -> i32 {
    // copia + verifica nella cartella protetta: si esegue esattamente il file controllato
    let Ok(data) = std::fs::read(installer) else { return ERROR };
    if format!("{:x}", md5::compute(&data)) != APO_MD5 {
        return VERIFY;
    }
    let Some(dir) = SafeDir::new() else { return ERROR };
    let exe = dir.0.join("EqualizerAPO-x64-1.4.2.exe");
    if std::fs::write(&exe, &data).is_err() {
        return ERROR;
    }
    // /S = senza domande. Alla fine Equalizer APO apre da solo la scelta dei dispositivi e
    // aspetta che l'utente la chiuda (MinimalEQ intanto spiega cosa spuntare).
    if run_wait(&exe, &["/S"], &dir.0, Duration::from_secs(30 * 60)).is_none() {
        return TIMEOUT;
    }
    let Some(cfg) = apo_config_path() else { return ERROR };
    match do_link(sid, &cfg) {
        Ok(()) => OK,
        Err(_) => ERROR,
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

fn all_admin(sid: &str, apo: &str, cable: &str, defaults: &str) -> i32 {
    if apo != "-" {
        let r = apo_admin(sid, Path::new(apo));
        if r != OK {
            return r;
        }
    }
    if cable != "-" && cable_admin(Path::new(cable), defaults) != OK {
        return APO_ONLY;
    }
    OK
}

// ---------- collegamento di Equalizer APO ----------

/// config.txt viene salvato come backup e sostituito con un rimando al file di MinimalEQ;
/// l'utente (sid) riceve il permesso di modificare solo quel file
pub fn do_link(sid: &str, dir: &Path) -> std::io::Result<()> {
    let f = dir.join("config.txt");
    let active = dir.join(ACTIVE_FILE);
    let backup = dir.join("config.txt.backup-minimaleq");
    if f.exists() && !backup.exists() {
        std::fs::copy(&f, &backup)?;
    }
    if !active.exists() {
        std::fs::write(&active, "# MinimalEQ\r\n")?;
    }
    grant_modify(&active, sid)?;
    std::fs::write(&f, format!("# Gestito da MinimalEQ (backup: config.txt.backup-minimaleq)\r\nInclude: {}\r\n", active.display()))
}

/// aggiunge "Modifica" per quell'utente all'elenco dei permessi del file
fn grant_modify(file: &Path, sid: &str) -> std::io::Result<()> {
    let err = || std::io::Error::from(std::io::ErrorKind::PermissionDenied);
    let f = wasapi::wide(&file.to_string_lossy());
    let s = wasapi::wide(sid);
    unsafe {
        let mut psid = PSID::default();
        ConvertStringSidToSidW(PCWSTR(s.as_ptr()), &mut psid).map_err(|_| err())?;
        let mut old: *mut ACL = std::ptr::null_mut();
        let mut sd = PSECURITY_DESCRIPTOR::default();
        let r = GetNamedSecurityInfoW(PCWSTR(f.as_ptr()), SE_FILE_OBJECT, DACL_SECURITY_INFORMATION, None, None, Some(&mut old), None, &mut sd);
        let mut result = Err(err());
        if r.is_ok() {
            let ea = EXPLICIT_ACCESS_W {
                grfAccessPermissions: 0x0013_01BF, // FileSystemRights.Modify
                grfAccessMode: GRANT_ACCESS,
                grfInheritance: NO_INHERITANCE,
                Trustee: TRUSTEE_W {
                    TrusteeForm: TRUSTEE_IS_SID,
                    TrusteeType: TRUSTEE_IS_USER,
                    ptstrName: PWSTR(psid.0 as *mut u16),
                    ..Default::default()
                },
            };
            let mut new: *mut ACL = std::ptr::null_mut();
            if SetEntriesInAclW(Some(&[ea]), Some(old), &mut new).is_ok() {
                if SetNamedSecurityInfoW(PCWSTR(f.as_ptr()), SE_FILE_OBJECT, DACL_SECURITY_INFORMATION, None, None, Some(new), None).is_ok() {
                    result = Ok(());
                }
                let _ = LocalFree(Some(HLOCAL(new as *mut _)));
            }
            let _ = LocalFree(Some(HLOCAL(sd.0)));
        }
        let _ = LocalFree(Some(HLOCAL(psid.0)));
        result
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
        assert_eq!(quote(r"C:\Program Files\EqualizerAPO\config\"), r#""C:\Program Files\EqualizerAPO\config""#);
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
