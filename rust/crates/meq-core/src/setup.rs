//! Configurazione guidata: trasforma quello che MinimalEQ vede sul PC (uscite audio, VB-CABLE)
//! in una lista di passi chiari. L'utente non deve cercare nulla sul web né configurare a mano.
//!
//! Da quando l'EQ lo applica il motore di MinimalEQ (uscita in modalità esclusiva, vedi
//! `docs/motore-esclusivo.md`) **non c'è nessun componente di sistema da installare o collegare**:
//! l'unica cosa che serve è il cavo virtuale VB-CABLE, da cui passa tutto l'audio del PC prima di
//! arrivare al motore. Due passi in tutto, e il secondo è solo una conferma.
//!
//! Qui c'è solo lo stato: l'esecuzione delle azioni (download, installazione) la guida
//! l'applicazione su un thread di lavoro, perché non deve mai tenere il lock del motore.

use crate::api::{
    SetupAction, SetupActionId, SetupState, SetupStep, SetupStepId, SetupStepState,
};
use crate::platform::{SetupResult, SysInfo};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

pub fn fail_text(r: SetupResult) -> &'static str {
    match r {
        SetupResult::Ok => "",
        SetupResult::Denied => {
            "Serve il permesso di Windows (finestra \"Consentire modifiche?\"): riprova e premi Sì."
        }
        SetupResult::Verify => {
            "Il file scaricato non è quello originale: non è stato installato. Riprova più tardi."
        }
        SetupResult::Network => "Download non riuscito: controlla la connessione a internet e riprova.",
        SetupResult::Timeout => "L'installazione non si è conclusa. Riprova.",
        SetupResult::Error => "Installazione non riuscita. Riprova.",
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AutoState {
    Idle,
    Running,
    Done,
}

/// Cosa è cambiato dopo un controllo del sistema: l'applicazione reagisce (parcheggio, backend…).
#[derive(Debug, Clone, Default)]
pub struct SysEffects {
    pub changed: bool,
    pub cable_appeared: bool,
}

pub struct SetupManager {
    supported: bool,
    file: PathBuf,
    sys: Option<SysInfo>,
    busy: Option<(SetupActionId, Option<u8>)>,
    errors: HashMap<SetupActionId, String>,
    open_seq: u64,
    key: String,
    /// il controllo del sistema non risponde
    failure: Option<String>,
    /// prima configurazione automatica
    auto: AutoState,
    /// uscita su cui il motore sta suonando davvero; `None` = non sta suonando
    real_output: Option<String>,
    /// il motore non può funzionare sull'uscita scelta, e perché
    fallback: Option<String>,
}

impl SetupManager {
    pub fn new(supported: bool, file: PathBuf) -> Self {
        let mut m = Self {
            supported,
            file,
            sys: None,
            busy: None,
            errors: HashMap::new(),
            open_seq: 0,
            key: String::new(),
            failure: None,
            auto: AutoState::Idle,
            real_output: None,
            fallback: None,
        };
        m.load();
        m
    }

    fn load(&mut self) {
        let Ok(txt) = std::fs::read_to_string(&self.file) else { return };
        let Ok(v) = serde_json::from_str::<serde_json::Value>(&txt) else { return };
        if v.get("autoDone") == Some(&serde_json::Value::Bool(true)) {
            self.auto = AutoState::Done;
        }
    }

    fn save(&self) {
        let v = serde_json::json!({ "autoDone": self.auto == AutoState::Done });
        if let Some(dir) = self.file.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(&self.file, v.to_string());
    }

    /// Stato del motore, da `Core::real_output()`: dove sta suonando e, se non ce la fa, perché.
    pub fn set_engine(&mut self, real_output: Option<String>, fallback: Option<String>) {
        self.real_output = real_output;
        self.fallback = fallback;
    }

    pub fn has_cable(&self) -> bool {
        self.sys.as_ref().map(|s| s.cable).unwrap_or(false)
    }

    /// l'uscita stereo di VB-CABLE ("CABLE Input"), da usare come parcheggio per l'EQ per app
    pub fn cable_id(&self) -> Option<String> {
        let s = self.sys.as_ref()?;
        let outs: Vec<&crate::platform::SysOutput> = s.outputs.iter().filter(|o| o.cable).collect();
        outs.iter()
            .find(|o| o.name.to_lowercase().starts_with("cable input"))
            .or(outs.first())
            .map(|o| o.id.clone())
    }

    /// l'interfaccia chiede di mostrare la configurazione (es. manca VB-CABLE)
    pub fn request_open(&mut self) {
        self.open_seq += 1;
    }

    pub fn on_fail(&mut self, reason: String) -> bool {
        if self.failure.as_deref() == Some(reason.as_str()) {
            return false;
        }
        self.failure = Some(reason);
        self.key.clear();
        true
    }

    pub fn on_sys(&mut self, s: SysInfo) -> SysEffects {
        let first = self.sys.is_none();
        let had_cable = self.has_cable();
        // il controllo risponde: l'eventuale errore precedente non vale più
        self.failure = None;
        self.sys = Some(s);

        // si apre la configurazione al primo controllo, se manca qualcosa
        if first && !self.state().ready {
            self.open_seq += 1;
        }

        let k = serde_json::to_string(&self.state()).unwrap_or_default();
        let changed = k != self.key;
        if changed {
            self.key = k;
        }
        SysEffects { changed, cable_appeared: !had_cable && self.has_cable() }
    }

    // ---------- prima configurazione automatica ----------

    /// Al primo avvio MinimalEQ installa da solo quello che manca: una sola richiesta di permessi,
    /// nessun pulsante da premere. Si tenta UNA volta sola nella vita dell'installazione.
    /// Restituisce l'azione da eseguire, se c'è.
    pub fn maybe_auto(&mut self) -> Option<SetupActionId> {
        if self.auto != AutoState::Idle || !self.supported || self.busy.is_some() {
            return None;
        }
        let s = self.sys.as_ref()?;
        if s.cable {
            self.auto = AutoState::Done;
            self.save();
            return None;
        }
        self.auto = AutoState::Running;
        // la finestra si apre: l'utente vede cosa sta succedendo mentre succede
        self.request_open();
        Some(SetupActionId::InstallCable)
    }

    pub fn auto_finished(&mut self) {
        self.auto = AutoState::Done;
        self.save();
    }

    // ---------- esecuzione di un'azione ----------

    /// `false` = c'è già un'azione in corso
    pub fn begin(&mut self, id: SetupActionId) -> bool {
        if !self.supported || self.busy.is_some() {
            return false;
        }
        self.errors.remove(&id);
        self.busy = Some((id, None));
        true
    }

    pub fn progress(&mut self, id: SetupActionId, pct: Option<u8>) {
        if self.busy.map(|b| b.0) == Some(id) {
            self.busy = Some((id, pct));
        }
    }

    pub fn fail(&mut self, id: SetupActionId, r: SetupResult) {
        if r != SetupResult::Ok {
            self.errors.insert(id, fail_text(r).to_string());
        }
    }

    pub fn end(&mut self, id: SetupActionId, r: SetupResult) {
        self.fail(id, r);
        if self.busy.map(|b| b.0) == Some(id) {
            self.busy = None;
        }
    }

    pub fn state(&self) -> SetupState {
        let supported = self.supported;
        if !supported {
            return SetupState::empty(false, self.open_seq);
        }
        // Nessun controllo ancora arrivato: NON si può dire che tutto è pronto.
        let Some(s) = self.sys.as_ref() else {
            return SetupState {
                supported,
                checked: false,
                ready: false,
                open_seq: self.open_seq,
                steps: vec![SetupStep {
                    id: SetupStepId::Cable,
                    state: if self.failure.is_some() {
                        SetupStepState::Error
                    } else {
                        SetupStepState::Busy
                    },
                    title: "Controllo del sistema".into(),
                    detail: self
                        .failure
                        .clone()
                        .unwrap_or_else(|| "Sto leggendo la configurazione audio di Windows…".into()),
                    progress: None,
                    optional: false,
                    action: None,
                }],
            };
        };

        let mut steps: Vec<SetupStep> = Vec::new();
        let err = self.errors.get(&SetupActionId::InstallCable).cloned();

        // 1) VB-CABLE: tutto l'audio del PC passa da qui prima di arrivare al motore
        if let Some((SetupActionId::InstallCable, pct)) = self.busy {
            let detail = match pct {
                Some(p) => format!("Download in corso… {p}%"),
                None => "Installazione in corso… premi Sì / Installa se Windows lo chiede.".into(),
            };
            steps.push(SetupStep {
                id: SetupStepId::Cable,
                state: SetupStepState::Busy,
                title: "VB-CABLE".into(),
                detail,
                progress: pct,
                optional: false,
                action: None,
            });
        } else if s.cable {
            steps.push(SetupStep {
                id: SetupStepId::Cable,
                state: SetupStepState::Done,
                title: "VB-CABLE".into(),
                detail: "Installato · tutto l'audio del PC passa da MinimalEQ.".into(),
                progress: None,
                optional: false,
                action: None,
            });
        } else {
            steps.push(SetupStep {
                id: SetupStepId::Cable,
                state: if err.is_some() { SetupStepState::Error } else { SetupStepState::Todo },
                title: "VB-CABLE".into(),
                detail: err.clone().unwrap_or_else(|| {
                    "Il cavo audio virtuale, gratuito, da cui MinimalEQ raccoglie l'audio del PC \
                     per dare a ogni app il suo EQ. Lo scarico e lo installo io."
                        .into()
                }),
                progress: None,
                optional: false,
                action: Some(SetupAction {
                    id: SetupActionId::InstallCable,
                    label: if err.is_some() { "Riprova".into() } else { "Installa".into() },
                }),
            });
        }

        // 2) il motore suona davvero sull'uscita che usi: l'unica cosa che può ancora andare storta
        let (state, title, detail) = if !s.cable {
            (
                SetupStepState::Waiting,
                "EQ sull'uscita che usi".to_string(),
                "Appena VB-CABLE è installato, MinimalEQ parte da solo.".to_string(),
            )
        } else if s.outputs.iter().all(|o| o.cable) {
            (
                SetupStepState::Error,
                "Uscita audio".to_string(),
                "Nessuna uscita audio attiva: collega cuffie, casse o un DAC.".to_string(),
            )
        } else if let Some(why) = self.fallback.as_deref() {
            (
                SetupStepState::Error,
                "EQ sull'uscita che usi".to_string(),
                format!(
                    "{why} Scegli un'altra uscita dal menu del volume di Windows, oppure riattiva \
                     la modalità esclusiva: Impostazioni audio → la tua uscita → Proprietà → \
                     Avanzate → «Consenti alle applicazioni di assumere il controllo esclusivo»."
                ),
            )
        } else if let Some(out) = self.real_output.as_deref().filter(|o| !o.is_empty()) {
            (
                SetupStepState::Done,
                format!("EQ su «{out}»"),
                "MinimalEQ suona qui: l'EQ è attivo su tutto l'audio del PC.".to_string(),
            )
        } else {
            (
                SetupStepState::Busy,
                "EQ sull'uscita che usi".to_string(),
                "Avvio del motore audio…".to_string(),
            )
        };
        steps.push(SetupStep {
            id: SetupStepId::Device,
            state,
            title,
            detail,
            progress: None,
            optional: false,
            action: None,
        });

        let ready = steps
            .iter()
            .filter(|x| !x.optional)
            .all(|x| x.state == SetupStepState::Done);
        SetupState { supported, checked: true, ready, steps, open_seq: self.open_seq }
    }
}

pub fn setup_file(user_data: &Path) -> PathBuf {
    user_data.join("setup.json")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::SysOutput;

    fn tmp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("meq-setup-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir.join("setup.json")
    }

    fn sys(cable: bool) -> SysInfo {
        let mut outputs = vec![SysOutput {
            id: "{dev-1}".into(),
            name: "Cuffie".into(),
            default: !cable,
            cable: false,
        }];
        if cable {
            outputs.push(SysOutput {
                id: "{cable}".into(),
                name: "CABLE Input (VB-Audio Virtual Cable)".into(),
                default: true,
                cable: true,
            });
        }
        SysInfo { outputs, cable }
    }

    #[test]
    fn prima_del_primo_controllo_non_e_pronto() {
        let m = SetupManager::new(true, tmp("a"));
        let st = m.state();
        assert!(!st.checked);
        assert!(!st.ready);
        assert_eq!(st.steps.len(), 1);
        assert_eq!(st.steps[0].state, SetupStepState::Busy);
    }

    #[test]
    fn con_il_cavo_e_il_motore_che_suona_e_pronto() {
        let mut m = SetupManager::new(true, tmp("b"));
        m.set_engine(Some("Cuffie".into()), None);
        m.on_sys(sys(true));
        let st = m.state();
        assert!(st.checked);
        assert!(st.ready, "passi: {:?}", st.steps);
        assert_eq!(st.steps.len(), 2);
        assert_eq!(st.steps[1].title, "EQ su «Cuffie»");
    }

    #[test]
    fn senza_il_cavo_si_offre_installa() {
        let mut m = SetupManager::new(true, tmp("c"));
        m.on_sys(sys(false));
        let st = m.state();
        assert!(!st.ready);
        let a = st.steps[0].action.as_ref().unwrap();
        assert_eq!(a.id, SetupActionId::InstallCable);
        assert_eq!(a.label, "Installa");
        // il secondo passo aspetta il primo, non è un errore
        assert_eq!(st.steps[1].state, SetupStepState::Waiting);
    }

    /// l'esclusiva non si apre (es. Bluetooth): si dice perché e come rimediare
    #[test]
    fn se_lesclusiva_non_si_apre_lo_dice() {
        let mut m = SetupManager::new(true, tmp("d"));
        m.set_engine(None, Some("L'uscita non accetta la modalità esclusiva.".into()));
        m.on_sys(sys(true));
        let st = m.state();
        assert!(!st.ready);
        assert_eq!(st.steps[1].state, SetupStepState::Error);
        assert!(st.steps[1].detail.contains("controllo esclusivo"));
    }

    #[test]
    fn la_prima_configurazione_parte_da_sola_una_volta_sola() {
        let mut m = SetupManager::new(true, tmp("e"));
        m.on_sys(sys(false));
        assert_eq!(m.maybe_auto(), Some(SetupActionId::InstallCable));
        m.auto_finished();
        assert_eq!(m.maybe_auto(), None);
    }

    #[test]
    fn un_errore_diventa_riprova() {
        let mut m = SetupManager::new(true, tmp("f"));
        m.on_sys(sys(false));
        assert!(m.begin(SetupActionId::InstallCable));
        m.end(SetupActionId::InstallCable, SetupResult::Denied);
        let s = &m.state().steps[0];
        assert_eq!(s.state, SetupStepState::Error);
        assert_eq!(s.action.as_ref().unwrap().label, "Riprova");
        assert!(s.detail.contains("permesso di Windows"));
    }
}
