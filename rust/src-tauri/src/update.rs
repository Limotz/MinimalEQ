//! Aggiornamenti. MinimalEQ guarda da sé se c'è una versione nuova, lo dice una volta e aggiorna
//! solo quando glielo chiedi: niente installazione pulita da rifare a ogni versione.
//!
//! Il controllo, lo scaricamento e la verifica della firma li fa il processo nativo. La pagina non
//! ha rete (il CSP non la lascia uscire) e non sa nemmeno da quale indirizzo arriva il file: vede
//! solo lo stato qui sotto e due comandi, "guarda" e "aggiorna". Il file viene installato solo se
//! la firma corrisponde alla chiave pubblica in `tauri.conf.json`: un manifest manomesso non passa.

use parking_lot::Mutex;
use serde::Serialize;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_notification::NotificationExt;
use tauri_plugin_updater::UpdaterExt;

/// canale verso l'interfaccia: gemello di `CH.update` in `rust/ui/shared/api.ts`
pub const UPDATE: &str = "meq:update";

/// Il primo controllo arriva tardi: all'avvio contano l'audio e la finestra, non questo.
const FIRST_CHECK: Duration = Duration::from_secs(10);
/// Poi una volta ogni sei ore, per chi non spegne mai il PC.
const EVERY: Duration = Duration::from_secs(6 * 60 * 60);

#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Phase {
    /// non ancora guardato
    Idle,
    Checking,
    /// questa è già l'ultima versione
    Current,
    Available,
    Downloading,
    /// l'installer sta partendo: MinimalEQ si chiude e si riapre da sé
    Installing,
    /// questo è il portable: si aggiorna a mano, scaricando la versione nuova
    Portable,
    Error,
}

/// Il portable non si aggiorna da sé: l'installer NSIS lo trasformerebbe in un'installazione
/// vera, con il registro e il menu Start, e chi usa il portable l'ha scelto proprio per non
/// averli. Il file accanto all'eseguibile ce lo mette `rust/scripts/dist.mjs`.
fn portable() -> bool {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("minimaleq.portable").is_file()))
        .unwrap_or(false)
}

/// Quello che l'interfaccia sa degli aggiornamenti: niente indirizzi, niente firme.
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateState {
    pub phase: Phase,
    /// la versione nuova, quando c'è
    pub version: Option<String>,
    /// le note di rilascio del manifest, se ce ne sono
    pub notes: Option<String>,
    /// 0-100 mentre scarica; assente se il server non dice quanto pesa il file
    pub percent: Option<u8>,
    pub error: Option<String>,
    /// cresce quando c'è una versione nuova da annunciare: l'interfaccia la mostra una volta sola
    pub announce: u32,
}

impl Default for UpdateState {
    fn default() -> Self {
        Self {
            phase: Phase::Idle,
            version: None,
            notes: None,
            percent: None,
            error: None,
            announce: 0,
        }
    }
}

#[derive(Default)]
pub struct Updates {
    state: Mutex<UpdateState>,
    /// un controllo (o uno scaricamento) per volta
    busy: AtomicBool,
}

impl Updates {
    pub fn state(&self) -> UpdateState {
        self.state.lock().clone()
    }

    /// cambia lo stato e lo manda all'interfaccia, sempre fuori dal lock
    fn set(&self, app: &AppHandle, f: impl FnOnce(&mut UpdateState)) {
        let s = {
            let mut st = self.state.lock();
            f(&mut st);
            st.clone()
        };
        let _ = app.emit(UPDATE, s);
    }
}

/// In sviluppo l'indirizzo del manifest si può spostare su un server locale
/// (`MEQ_UPDATE_ENDPOINT`), per provare tutto il giro prima di pubblicare davvero. Nella versione
/// di rilascio quel ramo non viene nemmeno compilato: l'unico indirizzo è quello di
/// `tauri.conf.json`. La firma si verifica in ogni caso — un file che non è firmato con la nostra
/// chiave non viene installato, da qualunque indirizzo arrivi.
fn updater(app: &AppHandle) -> tauri_plugin_updater::Result<tauri_plugin_updater::Updater> {
    let b = app.updater_builder();
    #[cfg(debug_assertions)]
    let b = match std::env::var("MEQ_UPDATE_ENDPOINT")
        .ok()
        .and_then(|u| u.parse().ok())
    {
        Some(url) => b.endpoints(vec![url])?,
        None => b,
    };
    b.build()
}

fn shared(app: &AppHandle) -> Option<Arc<Updates>> {
    app.try_state::<Arc<Updates>>().map(|u| (*u).clone())
}

/// Lo stato che l'interfaccia chiede appena si apre.
pub fn current(app: &AppHandle) -> UpdateState {
    shared(app).map(|u| u.state()).unwrap_or_default()
}

// ---------- controllo ----------

/// Guarda se c'è una versione nuova. `manual` = l'hai chiesto tu dal pannello: la risposta la
/// vedi comunque, anche quando è "sei già aggiornato".
pub fn check(app: &AppHandle, manual: bool) {
    let Some(up) = shared(app) else { return };
    if portable() {
        up.set(app, |s| s.phase = Phase::Portable);
        return;
    }
    if up.busy.swap(true, Ordering::SeqCst) {
        return; // ce n'è già uno in corso
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        up.set(&app, |s| {
            s.phase = Phase::Checking;
            s.error = None;
            s.percent = None;
        });
        let found = match updater(&app) {
            Ok(u) => u.check().await,
            Err(e) => Err(e),
        };
        match found {
            Ok(Some(u)) => {
                let version = u.version.clone();
                let notes = u.body.clone().filter(|b| !b.trim().is_empty());
                let announce = {
                    // la stessa versione non si annuncia due volte
                    let st = up.state.lock();
                    st.version.as_deref() != Some(version.as_str()) || st.announce == 0
                };
                up.set(&app, |s| {
                    s.phase = Phase::Available;
                    s.version = Some(version.clone());
                    s.notes = notes;
                    if announce {
                        s.announce = s.announce.wrapping_add(1).max(1);
                    }
                });
                // con la finestra chiusa l'app vive nell'area di notifica: lì l'avviso si vede
                let hidden = app
                    .get_webview_window("main")
                    .and_then(|w| w.is_visible().ok())
                    .map(|v| !v)
                    .unwrap_or(true);
                if announce && hidden {
                    let _ = app
                        .notification()
                        .builder()
                        .title("MinimalEQ")
                        .body(format!(
                            "Versione {version} disponibile. Apri MinimalEQ per aggiornare."
                        ))
                        .show();
                }
            }
            Ok(None) => up.set(&app, |s| {
                s.phase = Phase::Current;
                s.version = None;
                s.notes = None;
            }),
            // il controllo automatico non disturba: l'errore si legge solo nel pannello
            Err(e) => up.set(&app, |s| {
                s.phase = Phase::Error;
                s.error = Some(reason(&e, manual));
            }),
        }
        up.busy.store(false, Ordering::SeqCst);
    });
}

/// Un errore di rete non si racconta con la sua riga inglese: una frase, e il dettaglio solo a
/// chi l'ha chiesto apposta.
fn reason(e: &tauri_plugin_updater::Error, manual: bool) -> String {
    let short = "Non riesco a controllare gli aggiornamenti: controlla la connessione.";
    if manual {
        format!("{short} ({e})")
    } else {
        short.into()
    }
}

// ---------- installazione ----------

/// Scarica la versione nuova e lancia l'installer. Il manifest si rilegge adesso: è un file di
/// poche righe, e così si installa esattamente quello che il server offre in questo momento.
pub fn install(app: &AppHandle) {
    let Some(up) = shared(app) else { return };
    if portable() || up.busy.swap(true, Ordering::SeqCst) {
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        up.set(&app, |s| {
            s.phase = Phase::Downloading;
            s.percent = Some(0);
            s.error = None;
        });
        let found = match updater(&app) {
            Ok(u) => u.check().await,
            Err(e) => Err(e),
        };
        let update = match found {
            Ok(Some(u)) => u,
            Ok(None) => {
                up.set(&app, |s| {
                    s.phase = Phase::Current;
                    s.version = None;
                    s.percent = None;
                });
                up.busy.store(false, Ordering::SeqCst);
                return;
            }
            Err(e) => {
                up.set(&app, |s| {
                    s.phase = Phase::Error;
                    s.percent = None;
                    s.error = Some(reason(&e, true));
                });
                up.busy.store(false, Ordering::SeqCst);
                return;
            }
        };

        let bytes = {
            let up = up.clone();
            let app2 = app.clone();
            let mut done: u64 = 0;
            let mut last = 0u8;
            update
                .download(
                    move |chunk, total| {
                        done += chunk as u64;
                        let Some(total) = total.filter(|t| *t > 0) else { return };
                        let pct = ((done * 100) / total).min(100) as u8;
                        // un messaggio per punto percentuale, non uno per pacchetto TCP
                        if pct != last {
                            last = pct;
                            up.set(&app2, |s| s.percent = Some(pct));
                        }
                    },
                    || {},
                )
                .await
        };
        let bytes = match bytes {
            Ok(b) => b,
            Err(e) => {
                up.set(&app, |s| {
                    s.phase = Phase::Error;
                    s.percent = None;
                    s.error = Some(format!("Scaricamento non riuscito: {e}"));
                });
                up.busy.store(false, Ordering::SeqCst);
                return;
            }
        };

        up.set(&app, |s| {
            s.phase = Phase::Installing;
            s.percent = Some(100);
        });
        // L'installer chiude MinimalEQ per sostituire l'eseguibile: prima i profili vanno sul
        // disco e l'audio torna senza filtri, come quando esci dal menu dell'icona.
        crate::teardown(&app);
        if let Err(e) = update.install(bytes) {
            up.set(&app, |s| {
                s.phase = Phase::Error;
                s.percent = None;
                s.error = Some(format!("Installazione non riuscita: {e}"));
            });
            up.busy.store(false, Ordering::SeqCst);
            return;
        }
        // in modalità "passive" l'installer chiude l'app da sé; se torna qui ci pensiamo noi
        app.restart();
    });
}

// ---------- il filo che guarda ----------

pub fn start(app: &AppHandle) {
    if portable() {
        if let Some(up) = shared(app) {
            up.set(app, |s| s.phase = Phase::Portable);
        }
        return;
    }
    let app = app.clone();
    std::thread::Builder::new()
        .name("meq-update".into())
        .spawn(move || {
            std::thread::sleep(FIRST_CHECK);
            loop {
                if crate::QUITTING.load(Ordering::SeqCst) {
                    return;
                }
                check(&app, false);
                std::thread::sleep(EVERY);
            }
        })
        .ok();
}
