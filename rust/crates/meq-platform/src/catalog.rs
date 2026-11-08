//! Catalogo delle app installate per il selettore: nome leggibile, eseguibile, aperta/suona.
//! La parte che non dipende dal sistema (porta di `native/windows/Catalog.cs`). Le voci arrivano
//! da due fonti, unite per nome dell'eseguibile:
//! 1) i collegamenti del menu Start (e del desktop): hanno il nome che l'utente conosce
//!    ("Counter-Strike 2" e non "cs2.exe") e coprono anche i giochi di Steam o Epic;
//! 2) i processi aperti adesso con una finestra: così si trovano anche i programmi portable.

use meq_core::api::AppCatalogEntry;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

pub const MAX_APPS: usize = 400;

const SKIP_WORDS: &[&str] = &[
    "uninstall",
    "disinstall",
    "unins",
    "readme",
    "leggimi",
    "licen",
    "manual",
    "documentation",
    "support",
    "help in linea",
    "crash",
    "repair",
    "ripristina",
    "setup",
    "config editor",
];

#[derive(Debug, Clone)]
pub struct Entry {
    /// nome del file, minuscolo ("cs2.exe"): la chiave usata dai profili
    pub exe: String,
    pub name: String,
    /// percorso completo, per l'icona
    pub path: PathBuf,
    /// viene da un collegamento (nome più affidabile)
    pub from_start: bool,
}

fn exe_of(path: &Path) -> String {
    path.file_name().map(|s| s.to_string_lossy().to_lowercase()).unwrap_or_default()
}

/// niente disinstallatori, guide, MinimalEQ stesso o strumenti di Windows (cmd, regedit... non
/// suonano)
pub fn interesting(exe_path: &Path, name: &str, windows_dir: &Path) -> bool {
    let lower = name.to_lowercase();
    if SKIP_WORDS.iter().any(|w| lower.contains(w)) {
        return false;
    }
    let exe = exe_of(exe_path);
    if exe == "minimaleq.exe" || exe == "minimaleqhelper.exe" {
        return false;
    }
    let p = exe_path.to_string_lossy().to_lowercase();
    let w = format!("{}\\", windows_dir.to_string_lossy().to_lowercase().trim_end_matches('\\'));
    !p.starts_with(&w)
}

#[derive(Default)]
pub struct Builder {
    found: HashMap<String, Entry>,
    open: HashSet<String>,
    windows_dir: PathBuf,
}

impl Builder {
    pub fn new(windows_dir: PathBuf) -> Self {
        Self { windows_dir, ..Default::default() }
    }

    pub fn full(&self) -> bool {
        self.found.len() >= MAX_APPS
    }

    /// un collegamento `name` che punta a `target`
    pub fn add_link(&mut self, name: &str, target: &Path) {
        if self.full() || !target.to_string_lossy().to_lowercase().ends_with(".exe") {
            return;
        }
        if !interesting(target, name, &self.windows_dir) {
            return;
        }
        let exe = exe_of(target);
        // il collegamento vince sempre sul nome del processo, ed è preferito quello più corto
        if let Some(old) = self.found.get(&exe) {
            if old.from_start && old.name.chars().count() <= name.chars().count() {
                return;
            }
        }
        self.found.insert(exe.clone(), Entry { exe, name: name.to_string(), path: target.to_path_buf(), from_start: true });
    }

    /// un processo aperto con una finestra; `description` = quella scritta nell'eseguibile
    pub fn add_running(&mut self, path: &Path, description: Option<&str>) {
        let stem = path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
        if !interesting(path, &stem, &self.windows_dir) {
            return;
        }
        let exe = exe_of(path);
        self.open.insert(exe.clone());
        if self.found.contains_key(&exe) || self.full() {
            return;
        }
        // il nome della finestra cambia di continuo ("documento - Blocco note"): si usa la
        // descrizione dell'eseguibile, che è quella che l'utente riconosce
        let name = description
            .map(str::trim)
            .filter(|d| !d.is_empty() && d.chars().count() <= 60)
            .unwrap_or(&stem)
            .to_string();
        self.found.insert(exe.clone(), Entry { exe, name, path: path.to_path_buf(), from_start: false });
    }

    /// voci ordinate per nome, senza icona (la aggiunge chi chiama), con il percorso per l'icona
    pub fn finish(self, playing: &BTreeSet<String>) -> Vec<(AppCatalogEntry, PathBuf)> {
        let mut open = self.open;
        // un'app che sta suonando ma non ha finestra (es. un servizio musicale) resta "aperta"
        open.extend(playing.iter().cloned());
        let mut list: Vec<Entry> = self.found.into_values().collect();
        list.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()).then(a.exe.cmp(&b.exe)));
        list.into_iter()
            .map(|e| {
                (
                    AppCatalogEntry {
                        open: open.contains(&e.exe),
                        playing: playing.contains(&e.exe),
                        exe: e.exe,
                        name: e.name,
                        icon: None,
                    },
                    e.path,
                )
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn b() -> Builder {
        Builder::new(PathBuf::from(r"C:\Windows"))
    }

    #[test]
    fn skips_uninstallers_tools_and_self() {
        let w = Path::new(r"C:\Windows");
        assert!(!interesting(Path::new(r"C:\Games\x\unins000.exe"), "Uninstall X", w));
        assert!(!interesting(Path::new(r"C:\Windows\System32\cmd.exe"), "Prompt", w));
        assert!(!interesting(Path::new(r"C:\Apps\MinimalEQ.exe"), "MinimalEQ", w));
        assert!(interesting(Path::new(r"C:\Games\cs2\cs2.exe"), "Counter-Strike 2", w));
        // "C:\WindowsApps" non è la cartella di Windows
        assert!(interesting(Path::new(r"C:\WindowsApps\a.exe"), "A", w));
    }

    #[test]
    fn links_win_over_processes_and_shorter_names_win() {
        let mut c = b();
        c.add_running(Path::new(r"C:\Games\cs2\cs2.exe"), Some("Counter-Strike 2 game client"));
        c.add_link("Counter-Strike 2 (Steam)", Path::new(r"C:\Games\cs2\cs2.exe"));
        c.add_link("Counter-Strike 2", Path::new(r"C:\Games\cs2\cs2.exe"));
        c.add_link("Counter-Strike 2 lungo", Path::new(r"C:\Games\cs2\cs2.exe"));
        c.add_link("readme", Path::new(r"C:\Games\cs2\readme.txt"));
        let v = c.finish(&BTreeSet::new());
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].0.name, "Counter-Strike 2");
        assert!(v[0].0.open);
    }

    #[test]
    fn running_apps_use_description_and_playing_counts_as_open() {
        let mut c = b();
        c.add_running(Path::new(r"C:\Tools\np\notepad2.exe"), Some("Blocco note 2"));
        c.add_running(Path::new(r"C:\Tools\x\x.exe"), None);
        c.add_link("Spotify", Path::new(r"C:\Users\u\Spotify\Spotify.exe"));
        let playing: BTreeSet<String> = ["spotify.exe".to_string()].into();
        let v = c.finish(&playing);
        let names: Vec<&str> = v.iter().map(|(e, _)| e.name.as_str()).collect();
        assert_eq!(names, ["Blocco note 2", "Spotify", "x"]);
        let sp = &v[1].0;
        assert!(sp.open && sp.playing && sp.exe == "spotify.exe");
    }

    #[test]
    fn stops_at_the_limit() {
        let mut c = b();
        for i in 0..MAX_APPS + 20 {
            c.add_link(&format!("App {i}"), &PathBuf::from(format!(r"C:\A\{i}.exe")));
        }
        assert_eq!(c.finish(&BTreeSet::new()).len(), MAX_APPS);
    }
}
