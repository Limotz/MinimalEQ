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
use crate::i18n::{t, tf, tr};
use crate::platform::{SetupResult, SysInfo};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// quanto si aspetta che il motore parta prima di dire che qualcosa non va
const ENGINE_WAIT: Duration = Duration::from_secs(20);

pub fn fail_text(r: SetupResult) -> &'static str {
    match r {
        SetupResult::Ok => "",
        SetupResult::Denied => {
            t("Serve il permesso di Windows (finestra \"Consentire modifiche?\"): riprova e premi Sì.")
        }
        SetupResult::Verify => {
            t("Il file scaricato non è quello originale: non è stato installato. Riprova più tardi.")
        }
        SetupResult::Network => t("Download non riuscito: controlla la connessione a internet e riprova."),
        SetupResult::Timeout => t("L'installazione non si è conclusa. Riprova."),
        SetupResult::Error => t("Installazione non riuscita. Riprova."),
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
    /// quello che il motore sta dicendo mentre non suona ancora (serve se non parte mai)
    engine_error: Option<String>,
    /// da quando si aspetta che il motore parta: dopo un po' non è più "un momento"
    waiting_since: Option<Instant>,
    /// VB-CABLE appena installato: MinimalEQ sta per riavviarsi per usarlo
    restarting: bool,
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
            engine_error: None,
            waiting_since: None,
            restarting: false,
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
    /// `engine_error` è quello che il motore racconta mentre non suona: non si mostra subito
    /// (all'avvio un secondo di attesa è normale), ma se il motore non parte mai si dice, invece
    /// di lasciare un'attesa senza fine.
    pub fn set_engine(
        &mut self,
        real_output: Option<String>,
        fallback: Option<String>,
        engine_error: Option<String>,
    ) {
        let waiting = real_output.as_deref().unwrap_or("").is_empty() && fallback.is_none();
        self.waiting_since = match (waiting, self.waiting_since) {
            (true, Some(t)) => Some(t),
            (true, None) => Some(Instant::now()),
            (false, _) => None,
        };
        self.real_output = real_output;
        self.fallback = fallback;
        self.engine_error = engine_error;
    }

    /// il motore non parte da troppo tempo: non è più un'attesa, è un problema
    fn stuck(&self) -> bool {
        matches!(self.waiting_since, Some(t) if t.elapsed() >= ENGINE_WAIT)
    }

    pub fn has_cable(&self) -> bool {
        self.sys.as_ref().map(|s| s.cable).unwrap_or(false)
    }

    /// l'uscita stereo di VB-CABLE ("CABLE Input"), da usare come parcheggio per l'EQ per app
    pub fn cable_id(&self) -> Option<String> {
        let s = self.sys.as_ref()?;
        // l'ingresso stereo, anche col nome provvisorio di appena installato; mai quello a 16 canali
        s.outputs
            .iter()
            .filter(|o| o.cable)
            .filter_map(|o| crate::model::cable_input_rank(&o.name).map(|r| (r, o)))
            .min_by_key(|(r, _)| *r)
            .map(|(_, o)| o.id.clone())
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

        // Senza il cavo il motore non può partire: l'attesa del motore conta da quando il cavo
        // c'è (appena installato gli si dà tutto il tempo, come a un avvio normale).
        if !self.has_cable() || !had_cable {
            self.waiting_since = None;
        }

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

    /// VB-CABLE installato: il motore lo vede bene solo ripartendo, quindi MinimalEQ si riavvia.
    /// Prima lo dice nella configurazione; la prima configurazione automatica è comunque fatta.
    pub fn restart_after_install(&mut self) {
        self.auto = AutoState::Done;
        self.save();
        self.restarting = true;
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
                    title: t("Controllo del sistema").into(),
                    detail: self
                        .failure
                        .clone()
                        .unwrap_or_else(|| t("Sto leggendo la configurazione audio di Windows…").into()),
                    progress: None,
                    optional: false,
                    action: None,
                }],
            };
        };

        let mut steps: Vec<SetupStep> = Vec::new();
        let err = self.errors.get(&SetupActionId::InstallCable).cloned();

        // 1) VB-CABLE: tutto l'audio del PC passa da qui prima di arrivare al motore
        if self.restarting {
            steps.push(SetupStep {
                id: SetupStepId::Cable,
                state: SetupStepState::Done,
                title: "VB-CABLE".into(),
                detail: t("Installato. MinimalEQ si riavvia tra qualche secondo per usarlo…").into(),
                progress: None,
                optional: false,
                action: None,
            });
        } else if let Some((SetupActionId::InstallCable, pct)) = self.busy {
            let detail = match pct {
                Some(p) => tf("Download in corso… {p}%", &[("p", &p)]),
                None => t("Installazione in corso… premi Sì / Installa se Windows lo chiede.").into(),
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
                detail: t("Installato · tutto l'audio del PC passa da MinimalEQ.").into(),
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
                    t("Il cavo audio virtuale, gratuito, da cui MinimalEQ raccoglie l'audio del PC per dare a ogni app il suo EQ. Lo scarico e lo installo io.").into()
                }),
                progress: None,
                optional: false,
                action: Some(SetupAction {
                    id: SetupActionId::InstallCable,
                    label: if err.is_some() { t("Riprova").into() } else { t("Installa").into() },
                }),
            });
        }

        // 2) il motore suona davvero sull'uscita che usi: l'unica cosa che può ancora andare storta
        let (state, title, detail) = if !s.cable {
            (
                SetupStepState::Waiting,
                t("EQ sull'uscita che usi").to_string(),
                t("Appena VB-CABLE è installato, MinimalEQ parte da solo.").to_string(),
            )
        } else if s.outputs.iter().all(|o| o.cable) {
            (
                SetupStepState::Error,
                t("Uscita audio").to_string(),
                t("Nessuna uscita audio attiva: collega cuffie, casse o un DAC.").to_string(),
            )
        } else if let Some(why) = self.fallback.as_deref() {
            (
                SetupStepState::Error,
                t("EQ sull'uscita che usi").to_string(),
                format!(
                    "{} {}",
                    tr(why),
                    t("Scegli un'altra uscita dal menu del volume di Windows, oppure riattiva la modalità esclusiva: Impostazioni audio → la tua uscita → Proprietà → Avanzate → «Consenti alle applicazioni di assumere il controllo esclusivo».")
                ),
            )
        } else if let Some(out) = self.real_output.as_deref().filter(|o| !o.is_empty()) {
            (
                SetupStepState::Done,
                // il nome come lo riconosci tu, senza virgolette: è un titolo, non una citazione
                tf("EQ su {out}", &[("out", &crate::model::short_output_name(out))]),
                t("MinimalEQ suona qui: l'EQ è attivo su tutto l'audio del PC.").to_string(),
            )
        } else if self.stuck() {
            // il motore non parte: si dice quello che dice lui, con la via d'uscita. Meglio una
            // frase scomoda che un'attesa senza fine (succedeva appena installato VB-CABLE).
            (
                SetupStepState::Error,
                t("EQ sull'uscita che usi").to_string(),
                match self.engine_error.as_deref() {
                    Some(why) => tf(
                        "Il motore audio non parte: {why}. Chiudi e riapri MinimalEQ; se non basta, riavvia il PC.",
                        &[("why", &tr(why.trim_end_matches(['.', ' '])))],
                    ),
                    None => t("Il motore audio non parte. Chiudi e riapri MinimalEQ; se non basta, riavvia il PC.").to_string(),
                },
            )
        } else {
            (
                SetupStepState::Busy,
                t("EQ sull'uscita che usi").to_string(),
                t("Avvio del motore audio…").to_string(),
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
        m.set_engine(Some("Cuffie".into()), None, None);
        m.on_sys(sys(true));
        let st = m.state();
        assert!(st.checked);
        assert!(st.ready, "passi: {:?}", st.steps);
        assert_eq!(st.steps.len(), 2);
        assert_eq!(st.steps[1].title, "EQ su Cuffie");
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
        m.set_engine(None, Some("L'uscita non accetta la modalità esclusiva.".into()), None);
        m.on_sys(sys(true));
        let st = m.state();
        assert!(!st.ready);
        assert_eq!(st.steps[1].state, SetupStepState::Error);
        assert!(st.steps[1].detail.contains("controllo esclusivo"));
    }

    /// il motore che non parte mai non resta un'attesa senza fine: diventa un problema con il
    /// motivo e la via d'uscita (succedeva appena installato VB-CABLE, prima del riavvio)
    #[test]
    fn se_il_motore_non_parte_mai_lo_dice() {
        let mut m = SetupManager::new(true, tmp("g"));
        m.set_engine(None, None, Some("serve VB-CABLE".into()));
        m.on_sys(sys(true));
        // appena partiti è solo un'attesa
        assert_eq!(m.state().steps[1].state, SetupStepState::Busy);
        m.waiting_since = Some(Instant::now() - ENGINE_WAIT - Duration::from_secs(1));
        let s = &m.state().steps[1];
        assert_eq!(s.state, SetupStepState::Error);
        assert!(s.detail.contains("serve VB-CABLE"), "dettaglio: {}", s.detail);
        // il motore parte: l'attesa riparte da zero
        m.set_engine(Some("Cuffie".into()), None, None);
        assert!(m.state().ready);
    }

    /// cavo appena installato: la configurazione dice che MinimalEQ si riavvia, e la prima
    /// configurazione automatica non riparte al riavvio
    #[test]
    fn dopo_l_installazione_avvisa_del_riavvio() {
        let mut m = SetupManager::new(true, tmp("r"));
        m.on_sys(sys(false));
        assert_eq!(m.maybe_auto(), Some(SetupActionId::InstallCable));
        m.restart_after_install();
        let s = &m.state().steps[0];
        assert_eq!(s.state, SetupStepState::Done);
        assert!(s.detail.contains("riavvia"), "dettaglio: {}", s.detail);
        assert_eq!(m.maybe_auto(), None);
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
