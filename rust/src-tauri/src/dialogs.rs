//! Finestre di messaggio: le disegna l'interfaccia (stesso tema dell'app) e risponde con l'indice
//! del bottone; annullare (Esc, clic fuori) = ultimo bottone. Se la finestra non è visibile si
//! ripiega su quella di sistema. Porta di `box()` in `src/main/ipc.ts`.

use crate::core::Shared;
use crate::emit;
use std::time::Duration;
use tauri::{AppHandle, Manager};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons};

/// Bloccante: va chiamata da un thread di lavoro (`blocking`), mai dal filo dell'interfaccia.
pub fn ask(
    shared: &Shared,
    app: &AppHandle,
    title: &str,
    message: &str,
    buttons: &[&str],
    danger: bool,
) -> usize {
    let cancel = buttons.len().saturating_sub(1);
    let visible = app
        .get_webview_window("main")
        .and_then(|w| w.is_visible().ok())
        .unwrap_or(false);

    if !visible {
        let d = app
            .dialog()
            .message(message)
            .title(if title.is_empty() { "MinimalEQ" } else { title });
        let d = if buttons.len() > 1 {
            d.buttons(MessageDialogButtons::OkCancelCustom(
                buttons[0].to_string(),
                buttons[cancel].to_string(),
            ))
        } else {
            d.buttons(MessageDialogButtons::OkCustom(buttons[0].to_string()))
        };
        return if d.blocking_show() { 0 } else { cancel };
    }

    let (req, rx) = {
        let mut core = shared.lock();
        core.new_dialog(
            title.to_string(),
            message.to_string(),
            buttons.iter().map(|b| b.to_string()).collect(),
            danger,
        )
    };
    let id = req.id;
    emit::dialog(app, &req);
    // se la finestra si chiude senza risposta vale "annulla"
    loop {
        match rx.recv_timeout(Duration::from_millis(250)) {
            Ok(b) => return if b == usize::MAX { cancel } else { b },
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                let gone = app
                    .get_webview_window("main")
                    .map(|w| w.is_visible().unwrap_or(false))
                    .unwrap_or(false);
                if !gone {
                    shared.lock().dialog_reply(id, cancel);
                    return cancel;
                }
            }
            Err(_) => return cancel,
        }
    }
}

/// una sola informazione, un solo bottone
pub fn info(shared: &Shared, app: &AppHandle, title: &str, message: &str) {
    ask(shared, app, title, message, &["OK"], false);
}
