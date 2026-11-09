//! Windows: l'EQ lo applica il motore di MinimalEQ (`excl`), non un componente di sistema.
//!
//! Prima di qui passava Equalizer APO, che riceveva il profilo attivo in un file di testo. Non
//! serve più: il motore raccoglie l'audio del PC da VB-CABLE, applica il profilo di base e i
//! canali per app, e suona sull'uscita vera in modalità **esclusiva** — dove per definizione
//! nessun effetto di sistema può intervenire. Scrivere un profilo da qualche altra parte non
//! cambierebbe un campione di quello che senti.
//!
//! Resta un `AudioBackend` perché il motore dei profili è lo stesso su tutti i sistemi (su Linux
//! l'audio passa davvero per PipeWire). Su Windows non ha niente da fare, e il messaggio in basso
//! nella finestra lo scrive il motore stesso (`Engine::refresh_backend`).

use meq_core::api::BackendStatus;
use meq_core::model::Profile;
use meq_core::platform::AudioBackend;

pub struct NativeBackend;

impl AudioBackend for NativeBackend {
    /// non lo guarda nessuno: con il motore nuovo lo stato lo racconta `Engine::refresh_backend`
    fn status(&self) -> BackendStatus {
        BackendStatus::unsupported()
    }

    /// il profilo arriva al motore da `Engine::engine_config()`, non da un file
    fn apply(&self, _p: &Profile, _bypass: bool) -> Result<(), String> {
        Ok(())
    }

    /// niente da collegare
    fn link(&self) -> bool {
        true
    }

    fn dispose(&self) {}
}
