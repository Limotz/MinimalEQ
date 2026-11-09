//! Avvia un programma senza shell (gli argomenti non vengono mai interpretati) e senza finestra.

use std::ffi::OsStr;
use std::io::Read;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Default)]
pub struct RunResult {
    pub code: i32,
    pub stdout: String,
    pub stderr: String,
}

#[cfg(windows)]
fn no_window(cmd: &mut Command) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    cmd.creation_flags(CREATE_NO_WINDOW);
}

#[cfg(not(windows))]
fn no_window(_cmd: &mut Command) {}

pub fn command<S: AsRef<OsStr>>(file: S) -> Command {
    let mut cmd = Command::new(file);
    no_window(&mut cmd);
    cmd
}

/// Bloccante: va chiamata da un thread di lavoro. `code = -1` se il programma non parte
/// o se il tempo scade.
pub fn run<S: AsRef<OsStr>>(file: S, args: &[&str], timeout: Duration) -> RunResult {
    let mut cmd = command(file);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let Ok(mut child) = cmd.spawn() else {
        return RunResult { code: -1, ..Default::default() };
    };
    let out = child.stdout.take();
    let err = child.stderr.take();
    let t_out = std::thread::spawn(move || read_all(out));
    let t_err = std::thread::spawn(move || read_all(err));

    let start = Instant::now();
    let code = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st.code().unwrap_or(-1),
            Ok(None) => {
                if start.elapsed() >= timeout {
                    let _ = child.kill();
                    let _ = child.wait();
                    break -1;
                }
                std::thread::sleep(Duration::from_millis(15));
            }
            Err(_) => break -1,
        }
    };
    RunResult {
        code,
        stdout: t_out.join().unwrap_or_default(),
        stderr: t_err.join().unwrap_or_default(),
    }
}

fn read_all<R: Read>(r: Option<R>) -> String {
    let Some(mut r) = r else { return String::new() };
    let mut buf = Vec::new();
    // 8 MB al massimo: nessun comando che lanciamo scrive tanto, e un output impazzito non
    // deve far crescere la memoria senza limite
    let _ = r.by_ref().take(8 * 1024 * 1024).read_to_end(&mut buf);
    String::from_utf8_lossy(&buf).into_owned()
}

pub fn has_command<S: AsRef<OsStr>>(cmd: S, args: &[&str]) -> bool {
    run(cmd, args, Duration::from_secs(4)).code == 0
}
