//! Icona nell'area di notifica, con il menu dei profili. Porta di `createTray()`/`updateTray()`
//! in `src/main/main.ts`: stesse voci, stesso ordine, stessa icona nel colore delle onde.

use crate::core::Shared;
use crate::{emit, resources, show_main};
use meq_core::edition::EDITION_NAME;
use meq_core::model::wave_of;
use parking_lot::Mutex;
use std::collections::HashMap;
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::AppHandle;

const TRAY_ID: &str = "meq-tray";

/// le icone già caricate: una per colore delle onde
static CACHE: Mutex<Option<HashMap<String, tauri::image::Image<'static>>>> = Mutex::new(None);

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
    update(app, shared);
}

pub fn update(app: &AppHandle, shared: &Shared) {
    let Some(tray) = app.tray_by_id(TRAY_ID) else { return };
    let (tip, wave, items, auto, eq_on) = {
        let c = shared.lock();
        let e = &c.engine;
        let tip = format!(
            "MinimalEQ {EDITION_NAME} \u{2014} {}",
            if e.s.bypass { "EQ spento".to_string() } else { e.active.clone() }
        );
        let items: Vec<(String, bool)> = e
            .s
            .profiles
            .iter()
            .map(|p| (p.name.clone(), p.name == e.active))
            .collect();
        (
            // Windows taglia il suggerimento a 64 caratteri
            tip.chars().take(63).collect::<String>(),
            wave_of(&e.s).to_string(),
            items,
            e.s.auto_switch,
            !e.s.bypass,
        )
    };

    let _ = tray.set_tooltip(Some(&tip));
    if let Some(img) = tray_image(app, &wave) {
        let _ = tray.set_icon(Some(img));
    }

    let Ok(menu) = Menu::new(app) else { return };
    let ok = (|| -> tauri::Result<()> {
        menu.append(&MenuItem::with_id(app, "open", "Apri MinimalEQ", true, None::<&str>)?)?;
        menu.append(&PredefinedMenuItem::separator(app)?)?;
        for (name, checked) in &items {
            // il menu di Windows usa "&" per le scorciatoie: va raddoppiato
            let label = name.replace('&', "&&");
            menu.append(&CheckMenuItem::with_id(
                app,
                format!("p:{name}"),
                label,
                true,
                *checked,
                None::<&str>,
            )?)?;
        }
        menu.append(&PredefinedMenuItem::separator(app)?)?;
        menu.append(&CheckMenuItem::with_id(
            app,
            "auto",
            "Cambio automatico",
            true,
            auto,
            None::<&str>,
        )?)?;
        menu.append(&CheckMenuItem::with_id(app, "bypass", "EQ acceso", true, eq_on, None::<&str>)?)?;
        menu.append(&PredefinedMenuItem::separator(app)?)?;
        menu.append(&MenuItem::with_id(app, "quit", "Esci", true, None::<&str>)?)?;
        Ok(())
    })();
    if ok.is_err() {
        return;
    }
    let _ = tray.set_menu(Some(menu));
    let _ = tray.set_show_menu_on_left_click(false);
}

/// Scelta dal menu dell'icona.
pub fn on_menu(app: &AppHandle, shared: &Shared, id: &str) {
    match id {
        "open" => show_main(app),
        "quit" => crate::quit(app),
        "auto" => {
            let on = shared.lock().engine.s.auto_switch;
            shared.lock().engine.set_auto_switch(!on);
            emit::state(app, shared);
        }
        "bypass" => {
            let on = shared.lock().engine.s.bypass;
            {
                let mut c = shared.lock();
                c.engine.set_bypass(!on);
                c.touch();
            }
            emit::state(app, shared);
        }
        other => {
            if let Some(name) = other.strip_prefix("p:") {
                shared.lock().engine.pick_from_tray(name);
                emit::state(app, shared);
            }
        }
    }
    update(app, shared);
}
