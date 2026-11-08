//! Esecuzione di un'azione della configurazione guidata (download, installazione, riavvio).
//! Gira su un thread di lavoro: il lock del motore si prende solo per aggiornare lo stato,
//! mai mentre un installatore è in corso. Porta di `SetupManager.run()` in `src/main/setup.ts`.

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

    let mut result = SetupResult::Ok;
    match id {
        SetupActionId::InstallApo => {
            result = p.install_apo(&progress);
            if result == SetupResult::Ok {
                let mut c = shared.lock();
                c.setup.installed_apo();
                c.engine.evaluate(true);
            }
        }
        SetupActionId::InstallCable => {
            result = p.install_cable(&progress);
            if result == SetupResult::Ok {
                shared.lock().park_on_cable = true;
            }
        }
        SetupActionId::InstallAll => {
            let (need_apo, need_cable) = shared.lock().setup.needs();
            let (apo, cable) = p.install_all(need_apo, need_cable, &progress);
            let mut c = shared.lock();
            if need_apo && apo == SetupResult::Ok {
                c.setup.installed_apo();
                c.engine.evaluate(true);
            }
            if need_cable && cable == SetupResult::Ok {
                c.park_on_cable = true;
            }
            // l'esito si registra sui singoli passi: ognuno mostra il suo errore e il suo "Riprova"
            if need_apo {
                c.setup.fail(SetupActionId::InstallApo, apo);
            }
            if need_cable {
                c.setup.fail(SetupActionId::InstallCable, cable);
            }
        }
        SetupActionId::SelectDevice => result = p.open_device_selector(),
        SetupActionId::Link => {
            let backend = shared.lock().platform.backend.clone();
            result = if backend.link() { SetupResult::Ok } else { SetupResult::Denied };
        }
        SetupActionId::Restart => p.restart_pc(),
    }

    {
        let mut c = shared.lock();
        // 'install-all' ha già registrato gli errori sui due passi: qui si chiude solo l'attesa
        if id == SetupActionId::InstallAll {
            c.setup.end(id, SetupResult::Ok);
        } else {
            c.setup.end(id, result);
        }
        c.touch();
    }
    emit::state(app, shared);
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
