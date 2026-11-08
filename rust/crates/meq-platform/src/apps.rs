//! App in primo piano, che suonano e aperte: la parte che non dipende dal sistema (porta della
//! logica di `MinimalEQHelper.cs`, `AudioMonitor` + `ForegroundExe` + `Running`).

use std::collections::{BTreeSet, HashMap};
use std::time::{Duration, Instant};

/// un'app resta "in riproduzione" per qualche secondo dopo l'ultimo suono, così le pause tra un
/// brano e l'altro non fanno saltare il profilo
pub const HOLD: Duration = Duration::from_secs(8);

/// sotto questo picco una sessione è aperta ma muta
pub const MIN_PEAK: f32 = 0.0001;

/// desktop, barra delle applicazioni, Start, ricerca, Alt+Tab e widget non sono "app"
pub const SHELL_CLASSES: &[&str] = &[
    "Progman",
    "WorkerW",
    "Shell_TrayWnd",
    "Shell_SecondaryTrayWnd",
    "NotifyIconOverflowWindow",
    "TopLevelWindowForOverflowXamlIsland",
    "MultitaskingViewFrame",
    "XamlExplorerHostIslandWindow",
    "ForegroundStaging",
];

pub const SHELL_EXES: &[&str] = &[
    "startmenuexperiencehost.exe",
    "searchhost.exe",
    "searchapp.exe",
    "shellexperiencehost.exe",
    "shellhost.exe",
    "lockapp.exe",
    "widgets.exe",
];

/// La finestra in primo piano come la vuole il motore dei profili: `None` = nessuna finestra (o
/// processo sconosciuto), `Some("")` = desktop, interfaccia di Windows o MinimalEQ stesso.
pub fn foreground(class: &str, pid: u32, own_pid: u32, exe: Option<&str>) -> Option<String> {
    if SHELL_CLASSES.contains(&class) {
        return Some(String::new());
    }
    if pid == 0 {
        return None;
    }
    if pid == own_pid {
        return Some(String::new());
    }
    let exe = exe?.to_lowercase();
    if SHELL_EXES.contains(&exe.as_str()) {
        return Some(String::new());
    }
    Some(exe)
}

/// Chi ha suonato di recente.
#[derive(Default)]
pub struct Heard {
    last: HashMap<String, Instant>,
    /// ultimo processo udito di ogni app (per l'analisi)
    pids: HashMap<String, u32>,
}

impl Heard {
    pub fn hear(&mut self, exe: &str, pid: u32, now: Instant) {
        self.last.insert(exe.to_string(), now);
        self.pids.insert(exe.to_string(), pid);
    }

    /// le app udite negli ultimi `HOLD` secondi (le altre si dimenticano)
    pub fn playing(&mut self, now: Instant) -> BTreeSet<String> {
        self.last.retain(|_, t| now.saturating_duration_since(*t) < HOLD);
        self.last.keys().cloned().collect()
    }

    pub fn pid_of(&self, exe: &str) -> Option<u32> {
        self.pids.get(exe).copied()
    }
}

/// tra le app collegate ai profili, quelle con un processo aperto (`procs` = eseguibili aperti,
/// minuscoli)
pub fn running(watched: &[String], procs: &std::collections::HashSet<String>) -> BTreeSet<String> {
    watched
        .iter()
        .map(|a| a.to_lowercase())
        .filter(|a| procs.contains(a))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn shell_and_self_are_not_apps() {
        assert_eq!(foreground("Shell_TrayWnd", 10, 1, Some("explorer.exe")), Some(String::new()));
        assert_eq!(foreground("Chrome_WidgetWin_1", 1, 1, Some("minimaleq.exe")), Some(String::new()));
        assert_eq!(foreground("Windows.UI.Core", 5, 1, Some("SearchHost.exe")), Some(String::new()));
        assert_eq!(foreground("X", 0, 1, None), None);
        assert_eq!(foreground("X", 7, 1, None), None);
        assert_eq!(foreground("X", 7, 1, Some("RainbowSix.exe")), Some("rainbowsix.exe".into()));
    }

    #[test]
    fn playing_holds_for_eight_seconds() {
        let t0 = Instant::now();
        let mut h = Heard::default();
        h.hear("spotify.exe", 42, t0);
        assert!(h.playing(t0 + Duration::from_secs(7)).contains("spotify.exe"));
        assert!(h.playing(t0 + Duration::from_secs(9)).is_empty());
        assert_eq!(h.pid_of("spotify.exe"), Some(42));
    }

    #[test]
    fn running_matches_watched_apps_ignoring_case() {
        let procs: HashSet<String> = ["spotify.exe", "explorer.exe"].iter().map(|s| s.to_string()).collect();
        let r = running(&["Spotify.exe".into(), "game.exe".into()], &procs);
        assert_eq!(r.into_iter().collect::<Vec<_>>(), vec!["spotify.exe".to_string()]);
    }
}
