//! Un comando per azione, ognuno con la sua validazione: nessun canale generico tipo "esegui
//! questo" o "leggi questo file".
//!
//! I comandi che possono durare (finestre di scelta file, catalogo delle app, installazioni)
//! girano su un thread di lavoro: l'interfaccia non si blocca mai.

use crate::core::Shared;
use crate::{dialogs, emit, setup_run};
use meq_core::api::{
    AppCatalog, AppState, BackendActionId, EditPatch, EditPatchRaw, SetupActionId,
};
use meq_core::engine::RenameOutcome;
use meq_core::i18n::{t, tf};
use meq_core::model::{
    clean_app, clean_bands, clean_name, clean_preamp, find_profile, limits, parse_profile_file,
    profile_file, ThemeName, PROFILE_FILE_EXT, PROFILE_FILE_MAX, WAVES,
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

// ---------- stato ----------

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
pub fn select(app: AppHandle, shared: State<'_, Shared>, name: String) -> R<()> {
    shared.lock().engine.select(str_ok(&name)?);
    emit::state(&app, &shared);
    Ok(())
}

#[tauri::command]
pub fn create(app: AppHandle, shared: State<'_, Shared>) -> String {
    let name = shared.lock().engine.create();
    emit::state(&app, &shared);
    name
}

#[tauri::command]
pub fn duplicate(app: AppHandle, shared: State<'_, Shared>, name: String) -> R<()> {
    shared.lock().engine.duplicate(str_ok(&name)?);
    emit::state(&app, &shared);
    Ok(())
}

#[tauri::command]
pub fn set_profile_on(app: AppHandle, shared: State<'_, Shared>, name: String, on: bool) -> R<()> {
    shared.lock().engine.set_profile_on(str_ok(&name)?, on);
    emit::state(&app, &shared);
    Ok(())
}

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
        emit::state(&app, &core);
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
            emit::state(&app, &core);
        }
    })
    .await
}

#[tauri::command]
pub fn edit(
    app: AppHandle,
    shared: State<'_, Shared>,
    name: String,
    patch: EditPatchRaw,
    final_edit: bool,
) -> R<()> {
    let mut clean = EditPatch::default();
    if let Some(b) = patch.bands.as_ref() {
        clean.bands = Some(clean_bands(b).ok_or("bande non valide")?);
    }
    if let Some(p) = patch.preamp.as_ref() {
        clean.preamp = Some(clean_preamp(p).ok_or("preamp non valido")?);
    }
    clean.auto_preamp = patch.auto_preamp;
    shared.lock().engine.edit(str_ok(&name)?, clean, final_edit);
    // durante il trascinamento lo stato lo manda il ticker: niente invio per ogni pixel
    if final_edit {
        emit::state(&app, &shared);
    }
    Ok(())
}

#[tauri::command]
pub fn save_profile(app: AppHandle, shared: State<'_, Shared>, name: String) -> R<()> {
    shared.lock().engine.save_profile(str_ok(&name)?);
    emit::state(&app, &shared);
    Ok(())
}

#[tauri::command]
pub fn revert_profile(app: AppHandle, shared: State<'_, Shared>, name: String) -> R<()> {
    shared.lock().engine.revert_profile(str_ok(&name)?);
    emit::state(&app, &shared);
    Ok(())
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
            let Some(p) = find_profile(&c.engine.s, Some(&n)) else { return };
            // il predefinito e i profili pronti non si esportano: li ha già chiunque
            if p.name == c.engine.s.default_profile || p.preset {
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
        emit::state(&app, &core);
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
        emit::state(&app, &core);
    })
    .await
}

#[tauri::command]
pub fn set_headphones_on(app: AppHandle, shared: State<'_, Shared>, on: bool) {
    shared.lock().engine.set_headphones_on(on);
    emit::state(&app, &shared);
}

#[tauri::command]
pub fn set_headphones_tone(app: AppHandle, shared: State<'_, Shared>, bass: f64, treble: f64) {
    shared.lock().engine.set_headphones_tone(bass, treble);
    emit::state(&app, &shared);
}

#[tauri::command]
pub fn remove_headphones(app: AppHandle, shared: State<'_, Shared>) {
    shared.lock().engine.set_headphones(None);
    emit::state(&app, &shared);
}

#[tauri::command]
pub fn set_crossfeed(app: AppHandle, shared: State<'_, Shared>, on: bool) {
    shared.lock().engine.set_crossfeed(on);
    emit::state(&app, &shared);
}

#[tauri::command]
pub fn set_headphones_only_here(app: AppHandle, shared: State<'_, Shared>, on: bool) {
    shared.lock().engine.set_headphones_only_here(on);
    emit::state(&app, &shared);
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
        emit::state(&app, &core);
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
            emit::state(&app, &core);
        }
    })
    .await
}

/// app scelta dal selettore: non è un percorso, è il nome del file che i profili usano
#[tauri::command]
pub async fn add_app(app: AppHandle, shared: State<'_, Shared>, name: String, exe: String) -> R<()> {
    let n = str_ok(&name)?.to_string();
    let a = clean_app(&exe).ok_or("app non valida")?;
    let core = shared.inner().clone();
    blocking(move || {
        core.lock().engine.add_app(&n, &a);
        emit::state(&app, &core);
    })
    .await
}

/// con quale profilo della sua famiglia suona un'app
#[tauri::command]
pub fn choose_for_app(app: AppHandle, shared: State<'_, Shared>, exe: String, name: String) -> R<()> {
    let a = clean_app(&exe).ok_or("app non valida")?;
    shared.lock().engine.choose_for_app(&a, &name);
    emit::state(&app, &shared);
    Ok(())
}

#[tauri::command]
pub fn remove_app(
    handle: AppHandle,
    shared: State<'_, Shared>,
    name: String,
    app: String,
) -> R<()> {
    if let Some(a) = clean_app(&app) {
        shared.lock().engine.remove_app(str_ok(&name)?, &a);
        emit::state(&handle, &shared);
    }
    Ok(())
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

#[tauri::command]
pub fn set_auto_switch(app: AppHandle, shared: State<'_, Shared>, on: bool) {
    shared.lock().engine.set_auto_switch(on);
    emit::state(&app, &shared);
}

/// nome dato a mano a un'app (titolo della famiglia); vuoto = quello automatico
#[tauri::command]
pub fn set_app_name(app: AppHandle, shared: State<'_, Shared>, exe: String, name: String) -> R<()> {
    let a = clean_app(&exe).ok_or("app non valida")?;
    shared.lock().engine.set_app_name(&a, meq_core::model::clean_name(&name));
    emit::state(&app, &shared);
    Ok(())
}

/// confronto A/B: `true` finché tieni premuto il pulsante sul grafico
#[tauri::command]
pub fn set_compare(app: AppHandle, shared: State<'_, Shared>, on: bool) {
    shared.lock().engine.set_compare(on);
    emit::state(&app, &shared);
}

/// il profilo che suona per tutto il PC al posto del predefinito («usa» nel menu dei profili)
#[tauri::command]
pub fn set_base_profile(app: AppHandle, shared: State<'_, Shared>, name: String) -> R<()> {
    shared.lock().engine.set_base_profile(str_ok(&name)?);
    emit::state(&app, &shared);
    Ok(())
}

#[tauri::command]
pub fn set_tips(app: AppHandle, shared: State<'_, Shared>, on: bool) {
    shared.lock().engine.set_tips(on);
    emit::state(&app, &shared);
}

// ---------- overlay e tasti rapidi ----------

#[tauri::command]
pub fn set_overlay(app: AppHandle, shared: State<'_, Shared>, on: bool) {
    shared.lock().engine.set_overlay(on);
    emit::state(&app, &shared);
}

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
    emit::state(&app, &shared);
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
pub fn set_loudness(app: AppHandle, shared: State<'_, Shared>, on: bool, level: f64) {
    shared.lock().engine.set_loudness(on, level);
    emit::state(&app, &shared);
}

#[tauri::command]
pub fn set_equal_loudness(app: AppHandle, shared: State<'_, Shared>, on: bool) {
    shared.lock().engine.set_equal_loudness(on);
    emit::state(&app, &shared);
}

#[tauri::command]
pub fn set_spectrum(app: AppHandle, shared: State<'_, Shared>, on: bool) {
    {
        let mut c = shared.lock();
        c.engine.set_spectrum(on);
        c.update_spectrum();
    }
    emit::state(&app, &shared);
}

#[tauri::command]
pub fn set_look(app: AppHandle, shared: State<'_, Shared>, theme: String, wave: String) -> R<()> {
    let t = match theme.as_str() {
        "dark" => ThemeName::Dark,
        "light" => ThemeName::Light,
        "oled" => ThemeName::Oled,
        _ => return Err("tema non valido".into()),
    };
    if !WAVES.iter().any(|w| w.name == wave) {
        return Err("tema non valido".into());
    }
    shared
        .lock()
        .engine
        .set_look(t == ThemeName::Light, t == ThemeName::Oled, &wave);
    // icona della finestra, sfondo sotto la pagina e icona nell'area di notifica
    crate::apply_look(&app, shared.inner());
    emit::state(&app, &shared);
    Ok(())
}

/// «Riporta su Predefinito»: un'app che suona direttamente sull'uscita vera (e in esclusiva non si
/// sente) torna sull'uscita predefinita, cioè su MinimalEQ. Solo app segnalate dal motore.
#[tauri::command]
pub fn unpin_app(shared: State<'_, Shared>, app: String) -> R<()> {
    let exe = str_ok(&app)?.to_lowercase();
    let c = shared.lock();
    if !c.engine.per_app().pinned.contains(&exe) {
        return Err("app non fissata sull'uscita".into());
    }
    c.engine.unpin_app(&exe);
    Ok(())
}

/// L'uscita su cui vuoi sentire l'audio, scelta dentro MinimalEQ.
#[tauri::command]
pub fn set_output(app: AppHandle, shared: State<'_, Shared>, id: String) -> R<()> {
    let v = str_ok(&id)?.to_string();
    {
        let mut c = shared.lock();
        // solo un'uscita collegata adesso, e mai il cavo: da lì l'audio tornerebbe su se stesso
        let ok = c
            .engine
            .per_app()
            .devices
            .iter()
            .any(|d| d.id == v && !d.name.to_lowercase().starts_with("cable "));
        if !ok {
            return Err("uscita non valida".into());
        }
        c.engine.set_output(v);
    }
    emit::state(&app, &shared);
    Ok(())
}

#[tauri::command]
pub async fn set_autostart(app: AppHandle, shared: State<'_, Shared>, on: bool) -> R<()> {
    let core = shared.inner().clone();
    blocking(move || {
        let autostart = core.lock().platform.autostart.clone();
        // se non riesce, l'impostazione resta com'era
        let _ = autostart.set(on);
        let now = autostart.get();
        {
            let mut c = core.lock();
            c.engine.autostart = now;
            c.touch();
        }
        emit::state(&app, &core);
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
        emit::state(&app, &core);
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
        emit::state(&app, &core);
    })
    .await
}

/// La pagina Ko-fi delle donazioni (MinimalEQ è gratis)
// DA CONFERMARE: il nome della pagina Ko-fi dell'autore, prima di pubblicare
const DONATE_URL: &str = "https://ko-fi.com/minimaleq";

#[tauri::command]
pub fn open_link(app: AppHandle, id: String) -> R<()> {
    match id.as_str() {
        "vb-cable" => crate::open_link_safe(&app, "https://vb-audio.com/Cable/"),
        "autoeq" => crate::open_link_safe(&app, "https://autoeq.app/"),
        "donate" => crate::open_link_safe(&app, DONATE_URL),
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

#[tauri::command]
pub fn analysis_create(
    app: AppHandle,
    shared: State<'_, Shared>,
    name: String,
    bands: serde_json::Value,
    exe: String,
) -> R<Option<String>> {
    let n = clean_name(&name).ok_or("profilo non valido")?;
    let Some(b) = clean_bands(&bands) else {
        crate::overlay::note("profilo non creato: filtri non validi");
        return Err("profilo non valido".into());
    };
    let a = clean_app(&exe).ok_or("profilo non valido")?;
    let created = shared.lock().engine.create_from_analysis(&n, b, &a);
    crate::overlay::note(&format!("profilo creato: {created} per {a}"));
    emit::state(&app, &shared);
    Ok(Some(created))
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
