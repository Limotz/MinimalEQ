//! Esecuzione di un'azione della configurazione guidata (download e installazione di VB-CABLE).
//! Gira su un thread di lavoro: il lock del motore si prende solo per aggiornare lo stato,
//! mai mentre un installatore è in corso.

use crate::core::Shared;
use crate::emit;
use meq_core::api::SetupActionId;
use meq_core::platform::SetupResult;
use tauri::AppHandle;

pub fn run(shared: &Shared, app: &AppHandle, id: SetupActionId) {
    let provider = {
        let mut c = shared.lock();
        if !c.setup.begin(id) {
            return;
        }
        c.touch();
        c.platform.setup.clone()
    };
    let Some(p) = provider else { return };
    emit::state(app, shared);

    // la barra di avanzamento arriva all'interfaccia mentre il download va avanti
    let progress = {
        let shared = shared.clone();
        let app = app.clone();
        move |pct: Option<u8>| {
            {
                let mut c = shared.lock();
                c.setup.progress(id, pct);
                c.touch();
            }
            emit::state(&app, &shared);
        }
    };

    let result = match id {
        SetupActionId::InstallCable => {
            let r = p.install_cable(&progress);
            if r == SetupResult::Ok {
                // appena Windows mostra il cavo diventa l'uscita di parcheggio del motore
                shared.lock().park_on_cable = true;
            }
            r
        }
    };

    {
        let mut c = shared.lock();
        c.setup.end(id, result);
        c.touch();
    }
    emit::state(app, shared);

    if id == SetupActionId::InstallCable && result == SetupResult::Ok {
        restart_for_cable(shared, app);
    }
}

/// Il cavo appena installato il motore lo usa bene solo ripartendo: lo diciamo nella
/// configurazione, lasciamo qualche secondo per leggerlo, poi MinimalEQ si riavvia da solo
/// (profili salvati e audio rimesso com'era, come quando esci dal menu dell'icona).
fn restart_for_cable(shared: &Shared, app: &AppHandle) {
    {
        let mut c = shared.lock();
        c.setup.restart_after_install();
        c.touch();
    }
    emit::state(app, shared);
    std::thread::sleep(std::time::Duration::from_secs(4));
    crate::restart(app);
}

/// Prima configurazione automatica al primo avvio: una sola richiesta di permessi, nessun
/// pulsante da premere. Si tenta una volta sola nella vita dell'installazione.
pub fn maybe_auto(shared: &Shared, app: &AppHandle) {
    let action = {
        let mut c = shared.lock();
        c.setup.maybe_auto()
    };
    let Some(id) = action else { return };
    let shared = shared.clone();
    let app = app.clone();
    std::thread::Builder::new()
        .name("meq-setup-auto".into())
        .spawn(move || {
            // la finestra si apre: l'utente vede cosa sta succedendo mentre succede
            emit::state(&app, &shared);
            run(&shared, &app, id);
            {
                let mut c = shared.lock();
                c.setup.auto_finished();
                c.touch();
            }
            emit::state(&app, &shared);
        })
        .ok();
}
