//! Icona nell'area di notifica, con il menu dei profili: l'icona segue il colore delle onde
//! scelto nel tema.
//!
//! Il menu si costruisce UNA VOLTA SOLA, all'avvio. Dopo si cambiano solo i segni di spunta e le
//! scritte, e soltanto quando lo stato cambia davvero; si rifà da zero unicamente se l'elenco dei
//! profili non è più lo stesso. Rifarlo a ogni giro di orologio — come faceva la prima versione —
//! vuol dire sostituire il menu mentre l'utente ce l'ha aperto davanti: Windows si mette in
//! attesa, compare la rotella e i clic non arrivano.

use crate::core::Shared;
use crate::{resources, show_main};
use meq_core::i18n::t;
use meq_core::model::wave_of;
use parking_lot::Mutex;
use std::collections::HashMap;
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Wry};

const TRAY_ID: &str = "meq-tray";

/// le icone già caricate: una per colore delle onde
static CACHE: Mutex<Option<HashMap<String, tauri::image::Image<'static>>>> = Mutex::new(None);

/// Le voci che cambiano faccia con lo stato: le teniamo per nome, non le ricreiamo.
struct Items {
    /// i profili nell'ordine in cui stanno nel menu, col nome con cui li abbiamo costruiti
    profiles: Vec<(String, CheckMenuItem<Wry>)>,
    auto: CheckMenuItem<Wry>,
    bypass: CheckMenuItem<Wry>,
}

/// quello che il vassoio sta già mostrando: se non è cambiato, non si tocca niente
#[derive(PartialEq)]
struct Shown {
    tip: String,
    wave: String,
    profiles: Vec<String>,
    active: String,
    auto: bool,
    eq_on: bool,
}

static ITEMS: Mutex<Option<Items>> = Mutex::new(None);
static SHOWN: Mutex<Option<Shown>> = Mutex::new(None);

fn tray_image(app: &AppHandle, wave: &str) -> Option<tauri::image::Image<'static>> {
    let key = wave.to_lowercase();
    let mut cache = CACHE.lock();
    let map = cache.get_or_insert_with(HashMap::new);
    if let Some(img) = map.get(&key) {
        return Some(img.clone());
    }
    // su schermi grandi Windows usa la @2x: si prova prima quella
    let dir = resources(app).join("icons");
    for name in [format!("tray-{key}@2x.png"), format!("tray-{key}.png")] {
        if let Ok(img) = tauri::image::Image::from_path(dir.join(&name)) {
            map.insert(key, img.clone());
            return Some(img);
        }
    }
    None
}

/// L'icona la crea solo questo codice (niente "trayIcon" in tauri.conf.json: sarebbe una seconda
/// icona con lo stesso id, vuota e invisibile nell'area di notifica)
pub fn create(app: &AppHandle, shared: &Shared) {
    if app.tray_by_id(TRAY_ID).is_some() {
        update(app, shared);
        return;
    }
    let Ok(tray) = TrayIconBuilder::with_id(TRAY_ID)
        .icon_as_template(false)
        .on_tray_icon_event(|tray, event| {
            // clic (singolo o doppio) sull'icona: si riapre la finestra
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = event {
                show_main(tray.app_handle());
            }
            if let TrayIconEvent::DoubleClick { button: MouseButton::Left, .. } = event {
                show_main(tray.app_handle());
            }
        })
        .build(app)
    else {
        return;
    };
    let _ = tray;
    *ITEMS.lock() = None;
    *SHOWN.lock() = None;
    update(app, shared);
}

/// Lo stato da mostrare, letto in una volta sola per non tenere il lucchetto mentre si parla con
/// Windows.
fn snapshot(shared: &Shared) -> Shown {
    let c = shared.lock();
    let e = &c.engine;
    let tip = format!(
        "MinimalEQ \u{2014} {}",
        if e.settings().bypass { t("EQ spento").to_string() } else { meq_core::i18n::shown_name(e.active()) }
    );
    Shown {
        // Windows taglia il suggerimento a 64 caratteri
        tip: tip.chars().take(63).collect(),
        wave: wave_of(e.settings()).to_string(),
        profiles: e.settings().profiles.iter().map(|p| p.name.clone()).collect(),
        active: e.active().to_string(),
        auto: e.settings().auto_switch,
        eq_on: !e.settings().bypass,
    }
}

/// Costruisce il menu da zero: all'avvio, e poi solo se l'elenco dei profili è cambiato.
fn build(app: &AppHandle, now: &Shown) -> tauri::Result<(Menu<Wry>, Items)> {
    let menu = Menu::new(app)?;
    menu.append(&MenuItem::with_id(app, "open", t("Apri MinimalEQ"), true, None::<&str>)?)?;
    menu.append(&PredefinedMenuItem::separator(app)?)?;
    let mut profiles = Vec::with_capacity(now.profiles.len());
    for name in &now.profiles {
        // il menu di Windows usa "&" per le scorciatoie: va raddoppiato
        let label = meq_core::i18n::shown_name(name).replace('&', "&&");
        let item = CheckMenuItem::with_id(
            app,
            format!("p:{name}"),
            label,
            true,
            *name == now.active,
            None::<&str>,
        )?;
        menu.append(&item)?;
        profiles.push((name.clone(), item));
    }
    menu.append(&PredefinedMenuItem::separator(app)?)?;
    let auto = CheckMenuItem::with_id(app, "auto", t("Cambio automatico"), true, now.auto, None::<&str>)?;
    let bypass = CheckMenuItem::with_id(app, "bypass", t("EQ acceso"), true, now.eq_on, None::<&str>)?;
    menu.append(&auto)?;
    menu.append(&bypass)?;
    menu.append(&PredefinedMenuItem::separator(app)?)?;
    menu.append(&MenuItem::with_id(app, "quit", t("Esci"), true, None::<&str>)?)?;
    Ok((menu, Items { profiles, auto, bypass }))
}

/// Allinea il vassoio allo stato. Se non è cambiato niente esce subito: la chiama anche
/// l'orologio di fondo, fino a sessanta volte al secondo.
///
/// Il lavoro vero si fa SEMPRE sul thread principale. Dal thread principale (comandi
/// dell'interfaccia, menu) `run_on_main_thread` esegue subito; dall'orologio di fondo
/// (`meq-tick`) mette in coda e torna senza aspettare. Prima `update` girava su entrambi i
/// thread: l'orologio teneva `SHOWN` e dentro `set_icon` aspettava il thread principale, che
/// intanto (es. `set_look` dopo il cambio del colore delle onde) aspettava `SHOWN`. Stallo:
/// l'app si bloccava ("Non risponde").
pub fn update(app: &AppHandle, shared: &Shared) {
    let (a, s) = (app.clone(), shared.clone());
    let _ = app.run_on_main_thread(move || apply(&a, &s));
}

fn apply(app: &AppHandle, shared: &Shared) {
    let Some(tray) = app.tray_by_id(TRAY_ID) else { return };
    let now = snapshot(shared);

    let mut shown = SHOWN.lock();
    if shown.as_ref() == Some(&now) {
        return;
    }
    // il suggerimento e l'icona si toccano solo se sono davvero cambiati: ogni cambio è una
    // chiamata a Windows
    let before = shown.take();
    if before.as_ref().map(|b| &b.tip) != Some(&now.tip) {
        let _ = tray.set_tooltip(Some(&now.tip));
    }
    if before.as_ref().map(|b| &b.wave) != Some(&now.wave) {
        if let Some(img) = tray_image(app, &now.wave) {
            let _ = tray.set_icon(Some(img));
        }
    }

    let mut items = ITEMS.lock();
    // l'elenco dei profili è cambiato (aggiunto, rinominato, cancellato): qui il menu va rifatto,
    // ma capita quando lo tocca l'utente, non a orologeria
    let same_profiles =
        items.as_ref().is_some_and(|i| i.profiles.len() == now.profiles.len() && i.profiles.iter().map(|(n, _)| n).eq(now.profiles.iter()));
    if !same_profiles {
        let Ok((menu, built)) = build(app, &now) else { return };
        let _ = tray.set_menu(Some(menu));
        let _ = tray.set_show_menu_on_left_click(false);
        *items = Some(built);
        *shown = Some(now);
        return;
    }

    let Some(items) = items.as_ref() else { return };
    for (name, item) in &items.profiles {
        let _ = item.set_checked(*name == now.active);
    }
    let _ = items.auto.set_checked(now.auto);
    let _ = items.bypass.set_checked(now.eq_on);
    *shown = Some(now);
}

/// Scelta dal menu dell'icona.
pub fn on_menu(app: &AppHandle, shared: &Shared, id: &str) {
    match id {
        "open" => show_main(app),
        "quit" => crate::quit(app),
        // un lock solo per leggere e cambiare: niente modifiche in mezzo
        "auto" => {
            let mut c = shared.lock();
            let on = c.engine.settings().auto_switch;
            c.engine.set_auto_switch(!on);
            c.touch();
        }
        "bypass" => {
            let mut c = shared.lock();
            let on = c.engine.settings().bypass;
            c.engine.set_bypass(!on);
            c.touch();
        }
        other => {
            if let Some(name) = other.strip_prefix("p:") {
                let mut c = shared.lock();
                c.engine.pick_from_tray(name);
                c.touch();
            }
        }
    }
    update(app, shared);
}
