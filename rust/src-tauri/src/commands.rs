//! Le azioni sul motore passano tutte da `dispatch` (elenco chiuso in `meq_core::action`,
//! validato dal motore). Qui restano solo i comandi che hanno bisogno della shell: finestre di
//! scelta file e di conferma, tasti rapidi, installazioni, aggiornamenti e la finestra stessa.
//! Nessun canale generico tipo "esegui questo" o "leggi questo file".
//!
//! Nessun comando manda lo stato all'interfaccia: lo fa il ticker (`lib.rs`), una volta sola,
//! quando il motore o la shell (`Core::touch`) segnano un cambiamento.
//!
//! I comandi che possono durare (finestre di scelta file, catalogo delle app, installazioni)
//! girano su un thread di lavoro: l'interfaccia non si blocca mai.

use crate::core::Shared;
use crate::{dialogs, setup_run};
use meq_core::action::{Action, Reply};
use meq_core::api::{AppCatalog, AppState, BackendActionId, SetupActionId};
use meq_core::engine::RenameOutcome;
use meq_core::i18n::{t, tf};
use meq_core::model::{
    clean_app, clean_name, find_profile, limits, parse_profile_file,
    profile_file, PROFILE_FILE_EXT, PROFILE_FILE_MAX,
};
use tauri::{AppHandle, Manager, State};
use tauri_plugin_dialog::DialogExt;

type R<T> = Result<T, String>;

/// niente stringhe oltre i 300 caratteri: nessun campo legittimo è così lungo
fn str_ok(v: &str) -> R<&str> {
    if v.chars().count() > 300 {
        Err("stringa non valida".into())
    } else {
        Ok(v)
    }
}

async fn blocking<F, T>(f: F) -> R<T>
where
    F: FnOnce() -> T + Send + 'static,
    T: Send + 'static,
{
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(|_| "operazione interrotta".to_string())
}

// ---------- stato e azioni ----------

/// Un'azione dell'interfaccia sul motore. Dopo, gli effetti che toccano la shell: lo spettro
/// (dipende dalla finestra), il colore della finestra e dell'icona, il registro dell'overlay.
#[tauri::command]
pub fn dispatch(app: AppHandle, shared: State<'_, Shared>, action: Action) -> R<Reply> {
    let spectrum = matches!(action, Action::SetSpectrum { .. });
    let look = matches!(action, Action::SetLook { .. });
    let analysis_for = match &action {
        Action::AnalysisCreate { exe, .. } => Some(exe.clone()),
        _ => None,
    };
    let r = {
        let mut c = shared.lock();
        let r = c.engine.dispatch(action);
        if spectrum && r.is_ok() {
            c.update_spectrum();
        }
        r
    };
    if look && r.is_ok() {
        crate::apply_look(&app, shared.inner());
    }
    if let Some(exe) = analysis_for {
        crate::overlay::note(&match &r {
            Ok(Reply::Name(n)) => format!("profilo creato: {n} per {exe}"),
            Ok(_) => format!("profilo creato per {exe}"),
            Err(e) => format!("profilo non creato per {exe}: {e}"),
        });
    }
    r
}

#[tauri::command]
pub fn get_state(shared: State<'_, Shared>) -> AppState {
    shared.lock().state()
}

#[tauri::command]
pub fn dialog_reply(shared: State<'_, Shared>, id: u64, button: i64) -> R<()> {
    if button < 0 {
        return Err("risposta non valida".into());
    }
    shared.lock().dialog_reply(id, button as usize);
    Ok(())
}

// ---------- profili ----------

#[tauri::command]
pub async fn rename(app: AppHandle, shared: State<'_, Shared>, from: String, to: String) -> R<bool> {
    let Some(n) = clean_name(&to) else { return Ok(false) };
    str_ok(&from)?;
    let core = shared.inner().clone();
    blocking(move || {
        let r = core.lock().engine.rename(&from, &n);
        if r == RenameOutcome::Exists {
            dialogs::info(
                &core,
                &app,
                t("Nome già usato"),
                &tf("Esiste già un profilo chiamato \"{name}\": scegline un altro.", &[("name", &n)]),
            );
            return false;
        }
        core.lock().touch();
        r == RenameOutcome::Ok
    })
    .await
}

#[tauri::command]
pub async fn remove(app: AppHandle, shared: State<'_, Shared>, name: String) -> R<()> {
    let n = str_ok(&name)?.to_string();
    let core = shared.inner().clone();
    blocking(move || {
        // il predefinito non si elimina (l'interfaccia non lo propone)
        if !core.lock().engine.can_remove(&n) {
            return;
        }
        let answer = dialogs::ask(
            &core,
            &app,
            &tf("Eliminare \"{name}\"?", &[("name", &n)]),
            t("Le app collegate torneranno all'audio normale. Non si può annullare."),
            &[t("Elimina"), t("Annulla")],
            true,
        );
        if answer == 0 {
            core.lock().engine.remove(&n);
            core.lock().touch();
        }
    })
    .await
}

// ---------- file .meq (condividere un profilo) ----------
// Il percorso lo sceglie l'utente nella finestra di sistema: la pagina non vede né passa
// mai percorsi. Il predefinito non si esporta.

#[tauri::command]
pub async fn export_profile(app: AppHandle, shared: State<'_, Shared>, name: String) -> R<()> {
    let n = str_ok(&name)?.to_string();
    let core = shared.inner().clone();
    blocking(move || {
        let (text, title) = {
            let c = core.lock();
            let Some(p) = find_profile(c.engine.settings(), Some(&n)) else { return };
            // il predefinito e i profili pronti non si esportano: li ha già chiunque
            if c.engine.is_locked(p) {
                return;
            }
            (profile_file(p), p.name.clone())
        };
        let safe: String = title
            .chars()
            .map(|c| if "<>:\"/\\|?*".contains(c) { '_' } else { c })
            .collect();
        let file = app
            .dialog()
            .file()
            .set_title(tf("Esporta \"{name}\"", &[("name", &title)]))
            .add_filter(t("Profilo MinimalEQ"), &[PROFILE_FILE_EXT])
            .set_file_name(format!("{safe}.{PROFILE_FILE_EXT}"))
            .blocking_save_file();
        let Some(path) = file.and_then(|p| p.into_path().ok()) else { return };
        if std::fs::write(&path, text).is_err() {
            dialogs::info(
                &core,
                &app,
                t("Esportazione non riuscita"),
                t("Non è stato possibile scrivere il file in quella cartella. Prova a salvarlo altrove."),
            );
        }
    })
    .await
}

/// Un file di testo con tutto quello che serve per capire un problema: versione, stato del
/// motore, impostazioni e la coda del registro. Lo salvi dove vuoi e lo mandi a chi ti aiuta.
#[tauri::command]
pub async fn export_diagnostics(app: AppHandle, shared: State<'_, Shared>) -> R<()> {
    let core = shared.inner().clone();
    blocking(move || {
        let dir = crate::user_data_dir();
        let (status, per_app) = {
            let c = core.lock();
            (c.engine.status_text(), serde_json::to_string_pretty(&c.engine.per_app()).unwrap_or_default())
        };
        // un registro interrotto a metà (PC bloccato o spento di colpo) può avere dei caratteri
        // nulli: via, così il file resta testo per qualsiasi programma
        let read = |name: &str| {
            std::fs::read(dir.join(name))
                .map(|b| String::from_utf8_lossy(&b).replace('\0', ""))
                .unwrap_or_else(|_| "(non c'è)".into())
        };
        // del registro basta la fine: è lì che c'è il problema di adesso
        let tail = |name: &str, n: usize| {
            let all = read(name);
            let lines: Vec<&str> = all.lines().collect();
            lines[lines.len().saturating_sub(n)..].join("\r\n")
        };
        let mut text = String::new();
        let mut section = |title: &str, body: &str| {
            text.push_str(&format!("===== {title} =====\r\n{body}\r\n\r\n"));
        };
        section("MinimalEQ", &format!("versione {}\r\nsistema {} {}", env!("CARGO_PKG_VERSION"), std::env::consts::OS, std::env::consts::ARCH));
        section("stato", &status);
        section("motore audio", &per_app);
        section("settings.json", &read("settings.json"));
        section("setup.json", &read("setup.json"));
        section("real-output.txt", &read("real-output.txt"));
        section("engine.log (ultime 2000 righe)", &tail("engine.log", 2000));
        section("engine.log.old (ultime 300 righe)", &tail("engine.log.old", 300));
        let file = app
            .dialog()
            .file()
            .set_title(t("Esporta diagnostica"))
            .add_filter(t("File di testo"), &["txt"])
            .set_file_name("MinimalEQ-diagnostica.txt")
            .blocking_save_file();
        let Some(path) = file.and_then(|p| p.into_path().ok()) else { return };
        if std::fs::write(&path, text).is_err() {
            dialogs::info(
                &core,
                &app,
                t("Esportazione non riuscita"),
                t("Non è stato possibile scrivere il file in quella cartella. Prova a salvarlo altrove."),
            );
        }
    })
    .await
}

// ---------- correzione delle cuffie (AutoEQ) ----------
// MinimalEQ non contiene misure di cuffie: l'utente scarica la correzione del suo modello da
// autoeq.app (formato Equalizer APO «ParametricEQ») e la importa qui.

#[tauri::command]
pub async fn import_headphones(app: AppHandle, shared: State<'_, Shared>) -> R<()> {
    let core = shared.inner().clone();
    blocking(move || {
        let picked = app
            .dialog()
            .file()
            .set_title(t("Importa la correzione delle cuffie"))
            .add_filter(t("Correzione AutoEQ (ParametricEQ)"), &["txt"])
            .blocking_pick_file();
        let Some(path) = picked.and_then(|p| p.into_path().ok()) else { return };
        // una correzione vera pesa meno di 1 KB
        let text = std::fs::metadata(&path)
            .ok()
            .filter(|m| m.len() <= 64 * 1024)
            .and_then(|_| std::fs::read(&path).ok())
            .map(|b| String::from_utf8_lossy(&b).into_owned());
        let bands = text.as_deref().and_then(meq_core::model::parse_parametric_eq);
        let Some(bands) = bands else {
            dialogs::info(
                &core,
                &app,
                t("File non valido"),
                t("Questo file non è una correzione di AutoEQ. Su autoeq.app scegli le tue cuffie, come formato «Equalizer APO ParametricEQ», e scarica il file .txt."),
            );
            return;
        };
        let name = meq_core::model::headphones_name(&path.to_string_lossy());
        {
            let mut c = core.lock();
            c.engine.set_headphones(Some(meq_core::model::Headphones::new(name, bands)));
            c.touch();
        }
    })
    .await
}

/// il file trascinato sul riquadro del pannello cuffie: la pagina lo legge e manda nome e testo
#[tauri::command]
pub async fn drop_headphones(app: AppHandle, shared: State<'_, Shared>, file: String, text: String) -> R<()> {
    let core = shared.inner().clone();
    blocking(move || {
        let bands = (text.len() <= 64 * 1024).then(|| meq_core::model::parse_parametric_eq(&text)).flatten();
        let Some(bands) = bands else {
            dialogs::info(
                &core,
                &app,
                t("File non valido"),
                t("Questo file non è una correzione di AutoEQ. Su autoeq.app scegli le tue cuffie, come formato «Equalizer APO ParametricEQ», e scarica il file .txt."),
            );
            return;
        };
        let name = meq_core::model::headphones_name(&file);
        {
            let mut c = core.lock();
            c.engine.set_headphones(Some(meq_core::model::Headphones::new(name, bands)));
            c.touch();
        }
    })
    .await
}

#[tauri::command]
pub async fn import_profiles(app: AppHandle, shared: State<'_, Shared>) -> R<()> {
    let core = shared.inner().clone();
    blocking(move || {
        let picked = app
            .dialog()
            .file()
            .set_title(t("Importa profili"))
            .add_filter(t("Profilo MinimalEQ"), &[PROFILE_FILE_EXT])
            .blocking_pick_files();
        let Some(files) = picked else { return };
        let total = files.len();
        let mut bad: Vec<String> = Vec::new();
        let mut notes: Vec<String> = Vec::new();
        for f in files.into_iter().take(50) {
            let Ok(path) = f.into_path() else { continue };
            let label = path
                .file_name()
                .map(|x| x.to_string_lossy().to_string())
                .unwrap_or_default();
            // illeggibile o troppo grande: vale come non valido
            let parsed = std::fs::metadata(&path)
                .ok()
                .filter(|m| m.len() <= PROFILE_FILE_MAX)
                .and_then(|_| std::fs::read_to_string(&path).ok())
                .and_then(|t| parse_profile_file(&t));
            let Some(p) = parsed else {
                bad.push(label);
                continue;
            };
            let res = core.lock().engine.import_profile(&p);
            let Some(res) = res else {
                notes.push(tf("\"{name}\": hai già il numero massimo di profili.", &[("name", &p.name)]));
                break;
            };
            if res.name != p.name {
                notes.push(tf("\"{name}\" esisteva già: importato come \"{new}\".", &[("name", &p.name), ("new", &res.name)]));
            }
            if !res.skipped.is_empty() {
                let many = res.skipped.len() > 1;
                notes.push(if many {
                    tf("\"{name}\": {apps} sono già collegate a un tuo profilo e non sono state spostate.", &[("name", &res.name), ("apps", &res.skipped.join(", "))])
                } else {
                    tf("\"{name}\": {apps} è già collegata a un tuo profilo e non è stata spostata.", &[("name", &res.name), ("apps", &res.skipped.join(", "))])
                });
            }
        }
        if !bad.is_empty() {
            notes.push(if bad.len() > 1 {
                tf("Questi file non sono profili di MinimalEQ validi: {files}.", &[("files", &bad.join(", "))])
            } else {
                tf("Questo file non è un profilo di MinimalEQ valido: {files}.", &[("files", &bad.join(", "))])
            });
        }
        core.lock().touch();
        if !notes.is_empty() {
            let all_bad = !bad.is_empty() && bad.len() == total;
            dialogs::info(
                &core,
                &app,
                if all_bad { t("Nessun profilo importato") } else { t("Profili importati") },
                &notes.join("\n"),
            );
        }
    })
    .await
}

// ---------- app collegate ----------

/// La finestra di scelta del file la apre il processo nativo: la pagina riceve solo il risultato.
#[tauri::command]
pub async fn add_apps(app: AppHandle, shared: State<'_, Shared>, name: String) -> R<()> {
    let n = str_ok(&name)?.to_string();
    let core = shared.inner().clone();
    blocking(move || {
        let filters = core.lock().platform.app_filters.clone();
        let mut dlg = app
            .dialog()
            .file()
            .set_title(tf("Scegli il gioco o l'app da collegare a \"{name}\"", &[("name", &n)]));
        for (label, exts) in &filters {
            let ext: Vec<&str> = exts.iter().map(|s| s.as_str()).collect();
            dlg = dlg.add_filter(label, &ext);
        }
        let Some(files) = dlg.blocking_pick_files() else { return };
        for f in files.into_iter().take(limits::MAX_APPS) {
            let Ok(path) = f.into_path() else { continue };
            let Some(exe) = clean_app(&path.to_string_lossy()) else { continue };
            // se era già collegata ad altri profili ci resta (famiglia): da adesso suona con questo
            core.lock().engine.add_app(&n, &exe);
            core.lock().touch();
        }
    })
    .await
}

#[tauri::command]
pub async fn app_catalog(shared: State<'_, Shared>) -> R<AppCatalog> {
    let core = shared.inner().clone();
    blocking(move || {
        // la lettura del menu Start può durare: niente lock tenuto nel frattempo
        let cat = core.lock().platform.catalog.clone();
        match cat {
            Some(c) => c.list(),
            None => AppCatalog { supported: false, apps: vec![], error: None },
        }
    })
    .await
}

// ---------- interruttori ----------

// ---------- overlay e tasti rapidi ----------

/// i tasti rapidi; se uno non si può usare restano quelli di prima e si dice perché.
/// Un argomento per tasto: è così che arrivano dalla pagina
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub fn set_keys(
    app: AppHandle,
    shared: State<'_, Shared>,
    panel: String,
    start: String,
    create: String,
    cancel: String,
    cycle: String,
    compare: String,
) -> R<()> {
    let clean = |k: &str| meq_core::model::clean_key(k).ok_or_else(|| tf("tasto non valido: {key}", &[("key", &k)]));
    let keys = meq_core::model::HotKeys {
        panel: clean(&panel)?,
        start: clean(&start)?,
        create: clean(&create)?,
        cancel: clean(&cancel)?,
        cycle: clean(&cycle)?,
        compare: clean(&compare)?,
    };
    crate::overlay::register(&app, &keys)?;
    shared.lock().engine.set_keys(keys);
    shared.lock().touch();
    Ok(())
}

/// tasti rapidi sospesi mentre se ne sceglie uno nuovo nelle impostazioni
#[tauri::command]
pub fn pause_keys(app: AppHandle, shared: State<'_, Shared>, paused: bool) {
    crate::overlay::pause(&app, &shared, paused);
}

/// l'overlay annota nel registro cosa non è andato (es. analisi finita senza risultato)
#[tauri::command]
pub fn overlay_note(msg: String) {
    crate::overlay::note(&msg);
}

/// la pagina dell'overlay è pronta: la finestra si mostra
#[tauri::command]
pub fn overlay_ready(app: AppHandle) {
    crate::overlay::ready(&app);
}

/// Avvia l'analisi sull'app in primo piano che sta suonando (il gioco): restituisce quale
#[tauri::command]
pub fn analysis_start_foreground(shared: State<'_, Shared>) -> R<String> {
    let (an, exe) = {
        let c = shared.lock();
        (c.platform.analysis.clone(), c.engine.foreground_playing())
    };
    let Some(an) = an else { return Err("analisi non disponibile".into()) };
    let Some(exe) = exe else {
        crate::overlay::note("avvio: nessuna app in primo piano sta suonando");
        return Err(t("Nessun gioco sta suonando").into());
    };
    crate::overlay::note(&format!("analisi avviata su {exe}"));
    an.start(&exe);
    Ok(exe)
}

#[tauri::command]
pub async fn set_autostart(shared: State<'_, Shared>, on: bool) -> R<()> {
    let core = shared.inner().clone();
    blocking(move || {
        let autostart = core.lock().platform.autostart.clone();
        // se non riesce, l'impostazione resta com'era
        let _ = autostart.set(on);
        let now = autostart.get();
        {
            let mut c = core.lock();
            c.engine.set_autostart(now);
        }
    })
    .await
}

// ---------- backend e configurazione guidata ----------

#[tauri::command]
pub async fn backend_action(
    app: AppHandle,
    shared: State<'_, Shared>,
    id: BackendActionId,
) -> R<()> {
    let core = shared.inner().clone();
    blocking(move || {
        let backend = core.lock().platform.backend.clone();
        if id == BackendActionId::Download {
            if let Some(url) = backend.download_url() {
                crate::open_link_safe(&app, url);
            }
            return;
        }
        let ok = backend.link();
        {
            let mut c = core.lock();
            // scrive subito il profilo attivo nel file appena collegato
            c.engine.evaluate(true);
            c.engine.refresh_backend();
        }
        core.lock().touch();
        if ok {
            dialogs::info(
                &core,
                &app,
                t("Collegato"),
                t("MinimalEQ è collegato al motore audio di sistema: i profili vengono applicati in tempo reale."),
            );
        } else {
            dialogs::info(
                &core,
                &app,
                t("Collegamento non riuscito"),
                t("Servono i permessi di amministratore e la richiesta è stata annullata."),
            );
        }
    })
    .await
}

#[tauri::command]
pub async fn setup_action(app: AppHandle, shared: State<'_, Shared>, id: SetupActionId) -> R<()> {
    let core = shared.inner().clone();
    blocking(move || {
        setup_run::run(&core, &app, id);
        {
            let mut c = core.lock();
            c.engine.evaluate(true);
            c.engine.refresh_backend();
        }
        core.lock().touch();
    })
    .await
}

/// La pagina Ko-fi delle donazioni (MinimalEQ è gratis)
const DONATE_URL: &str = "https://ko-fi.com/minimaleq";

#[tauri::command]
pub fn open_link(app: AppHandle, id: String) -> R<()> {
    match id.as_str() {
        "vb-cable" => crate::open_link_safe(&app, "https://vb-audio.com/Cable/"),
        "autoeq" => crate::open_link_safe(&app, "https://autoeq.app/"),
        "donate" => crate::open_link_safe(&app, DONATE_URL),
        // la recensione sul Microsoft Store: l'indirizzo c'è solo quando l'app è pubblicata
        // (finché STORE_REVIEW in donate.ts è false l'interfaccia non la propone)
        "review" => return Err("MinimalEQ non è ancora sul Microsoft Store".into()),
        _ => return Err("indirizzo non valido".into()),
    }
    Ok(())
}

// ---------- analisi intelligente ----------
// si può ascoltare solo un'app che sta suonando adesso (nessun processo a scelta della pagina)

#[tauri::command]
pub fn analysis_apps(shared: State<'_, Shared>) -> Vec<String> {
    let c = shared.lock();
    if c.platform.analysis.is_some() {
        c.engine.playing_apps()
    } else {
        Vec::new()
    }
}

#[tauri::command]
pub fn analysis_start(shared: State<'_, Shared>, exe: String) -> R<()> {
    let a = clean_app(&exe).ok_or("app non valida")?;
    let (an, playing) = {
        let c = shared.lock();
        (c.platform.analysis.clone(), c.engine.playing_apps())
    };
    let Some(an) = an else { return Err("app non valida".into()) };
    if !playing.contains(&a) {
        return Err("app non valida".into());
    }
    an.start(&a);
    Ok(())
}

#[tauri::command]
pub fn analysis_finish(shared: State<'_, Shared>) {
    let an = shared.lock().platform.analysis.clone();
    if let Some(an) = an {
        an.finish();
    }
}

#[tauri::command]
pub fn analysis_stop(shared: State<'_, Shared>) {
    let an = shared.lock().platform.analysis.clone();
    if let Some(an) = an {
        an.stop();
    }
}

// ---------- aggiornamenti ----------
//
// Tre comandi, e nessuno di loro prende un indirizzo: l'unico endpoint è quello scritto in
// `tauri.conf.json`, la firma la verifica il plugin. La pagina chiede "guarda" e "aggiorna".

#[tauri::command]
pub fn update_state(app: AppHandle) -> crate::update::UpdateState {
    crate::update::current(&app)
}

#[tauri::command]
pub fn update_check(app: AppHandle) {
    crate::update::check(&app, true);
}

#[tauri::command]
pub fn update_install(app: AppHandle) {
    crate::update::install(&app);
}

// ---------- finestra ----------

/// La barra del titolo la disegna l'interfaccia: i tre pulsanti della finestra passano da qui.
#[tauri::command]
pub fn window_action(app: AppHandle, id: String) -> R<()> {
    let Some(w) = app.get_webview_window("main") else { return Ok(()) };
    match id.as_str() {
        "minimize" => {
            let _ = w.minimize();
        }
        "maximize" => {
            let _ = if w.is_maximized().unwrap_or(false) {
                w.unmaximize()
            } else {
                w.maximize()
            };
        }
        // chiudendo la finestra MinimalEQ resta nell'area di notifica
        "close" => {
            let _ = w.close();
        }
        _ => return Err("azione non valida".into()),
    }
    Ok(())
}

// ---------- la sorpresa (visitor.rs) ----------

/// è suonata abbastanza musica, e sta suonando adesso?
#[tauri::command]
pub fn visitor_ready(shared: State<'_, Shared>) -> bool {
    shared.lock().music.ready()
}

/// il personaggio è in scena (e intanto riceve lo spettro, per ballare a tempo) o se n'è andato
#[tauri::command]
pub fn visitor_dance(shared: State<'_, Shared>, on: bool) {
    let mut c = shared.lock();
    c.dancing = on;
    if on {
        c.music.reset();
    }
    c.update_spectrum();
}
