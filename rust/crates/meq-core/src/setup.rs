//! Configurazione guidata: trasforma quello che l'helper vede sul PC (Equalizer APO, uscite,
//! VB-CABLE) in una lista di passi chiari. L'utente non deve cercare nulla sul web né
//! configurare a mano. Porta fedele di `src/main/setup.ts`.
//!
//! Qui c'è solo lo stato: l'esecuzione delle azioni (download, installazione, riavvio) la guida
//! l'applicazione su un thread di lavoro, perché non deve mai tenere il lock del motore.

use crate::api::{
    SetupAction, SetupActionId, SetupState, SetupStep, SetupStepId, SetupStepState,
};
use crate::edition::IS_PRO;
use crate::platform::{SetupResult, SysInfo, SysOutput};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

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
    /// ms dall'epoca: momento dell'ultima configurazione che richiede un riavvio
    restart_after: u64,
    open_seq: u64,
    last_default: Option<String>,
    /// uscite viste da quando è aperta: id -> EQ attivo
    apo_seen: HashMap<String, bool>,
    key: String,
    /// il programma di supporto non risponde
    failure: Option<String>,
    /// prima configurazione automatica
    auto: AutoState,
    /// Motore nuovo (EQ per app in esclusiva): l'uscita predefinita di Windows è VB-CABLE e quella
    /// che senti è un'altra. `None` = motore nuovo spento, `Some("")` = non si sa ancora.
    real_output: Option<String>,
}

impl SetupManager {
    pub fn new(supported: bool, file: PathBuf) -> Self {
        let mut m = Self {
            supported,
            file,
            sys: None,
            busy: None,
            errors: HashMap::new(),
            restart_after: 0,
            open_seq: 0,
            last_default: None,
            apo_seen: HashMap::new(),
            key: String::new(),
            failure: None,
            auto: AutoState::Idle,
            real_output: None,
        };
        m.load();
        m
    }

    fn load(&mut self) {
        let Ok(txt) = std::fs::read_to_string(&self.file) else { return };
        let Ok(v) = serde_json::from_str::<serde_json::Value>(&txt) else { return };
        if let Some(n) = v.get("restartAfter").and_then(|x| x.as_f64()) {
            self.restart_after = n.max(0.0) as u64;
        }
        if v.get("autoDone") == Some(&serde_json::Value::Bool(true)) {
            self.auto = AutoState::Done;
        }
    }

    fn save(&self) {
        let v = serde_json::json!({
            "restartAfter": self.restart_after,
            "autoDone": self.auto == AutoState::Done,
        });
        if let Some(dir) = self.file.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(&self.file, v.to_string());
    }

    pub fn set_real_output(&mut self, v: Option<String>) {
        self.real_output = v;
    }

    fn now_ms() -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0)
    }

    fn boot_time_ms() -> u64 {
        Self::now_ms().saturating_sub(uptime_ms())
    }

    fn restart_needed(&self) -> bool {
        self.restart_after > Self::boot_time_ms()
    }

    fn mark_restart(&mut self) {
        self.restart_after = Self::now_ms();
        self.save();
    }

    /// uscita che stai usando davvero; `skip` = motore nuovo appena partito, non si sa ancora quale
    fn used_output<'a>(&self, s: &'a SysInfo) -> (Option<&'a SysOutput>, bool) {
        let def = s.outputs.iter().find(|o| o.default);
        let Some(real) = self.real_output.as_deref() else { return (def, false) };
        if !def.map(|d| d.cable).unwrap_or(false) {
            return (def, false);
        }
        let out = s.outputs.iter().find(|o| o.name == real);
        (out, out.is_none())
    }

    pub fn has_cable(&self) -> bool {
        self.sys.as_ref().map(|s| s.cable).unwrap_or(false)
    }

    /// l'uscita stereo di VB-CABLE ("CABLE Input"), da usare come parcheggio per l'EQ per app
    pub fn cable_id(&self) -> Option<String> {
        let s = self.sys.as_ref()?;
        let outs: Vec<&SysOutput> = s.outputs.iter().filter(|o| o.cable).collect();
        outs.iter()
            .find(|o| o.name.to_lowercase().starts_with("cable input"))
            .or(outs.first())
            .map(|o| o.id.clone())
    }

    /// l'interfaccia chiede di mostrare la configurazione (es. EQ per app senza VB-CABLE)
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
        // l'helper risponde: l'eventuale errore precedente non vale più
        self.failure = None;
        // Equalizer APO appena attivato su un'uscita (dalla sua finestra): Windows lo carica dopo il
        // riavvio. Solo un'uscita già vista SENZA EQ che ora lo ha: un DAC ricollegato o cuffie
        // riconnesse ricompaiono con l'EQ già attivo, e non serve riavviare.
        if !first
            && s.outputs
                .iter()
                .any(|o| o.apo && self.apo_seen.get(&o.id) == Some(&false))
        {
            self.mark_restart();
        }
        for o in &s.outputs {
            self.apo_seen.insert(o.id.clone(), o.apo);
        }
        self.sys = Some(s);

        // si apre la configurazione: al primo controllo se manca qualcosa, e quando passi a un'uscita senza EQ
        let sys = self.sys.clone().unwrap();
        let (def, skip) = self.used_output(&sys);
        let def_id = def.map(|d| d.id.clone());
        let def_has_apo = def.map(|d| d.apo).unwrap_or(false);
        if first && !self.state().ready {
            self.open_seq += 1;
        } else if !first
            && !skip
            && def_id.is_some()
            && def_id != self.last_default
            && sys.apo.installed
            && !def_has_apo
        {
            self.open_seq += 1;
        }
        if !skip {
            self.last_default = def_id;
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
        let need_install = !s.apo.installed || (IS_PRO && !s.cable); // VB-CABLE serve solo alla Pro
        let need_link = s.apo.installed && !s.apo.linked;
        if !need_install && !need_link {
            self.auto = AutoState::Done;
            self.save();
            return None;
        }
        self.auto = AutoState::Running;
        // la finestra si apre: l'utente vede cosa sta succedendo mentre succede
        self.request_open();
        Some(if need_install {
            SetupActionId::InstallAll
        } else {
            SetupActionId::Link
        })
    }

    pub fn auto_finished(&mut self) {
        self.auto = AutoState::Done;
        self.save();
    }

    pub fn needs(&self) -> (bool, bool) {
        let s = self.sys.as_ref();
        (
            !s.map(|x| x.apo.installed).unwrap_or(false),
            IS_PRO && !s.map(|x| x.cable).unwrap_or(false),
        )
    }

    // ---------- esecuzione di un'azione ----------

    /// `false` = c'è già un'azione in corso
    pub fn begin(&mut self, id: SetupActionId) -> bool {
        if !self.supported || self.busy.is_some() {
            return false;
        }
        self.errors.remove(&id);
        if id == SetupActionId::InstallAll {
            self.errors.remove(&SetupActionId::InstallApo);
            self.errors.remove(&SetupActionId::InstallCable);
        }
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

    /// Equalizer APO installato: Windows lo attiva sulla nuova uscita dopo il riavvio.
    pub fn installed_apo(&mut self) {
        self.mark_restart();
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
                    id: SetupStepId::Apo,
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
        let busy = self.busy;
        let err = |id: SetupActionId| self.errors.get(&id).cloned();
        let step = |steps: &mut Vec<SetupStep>,
                    id: SetupStepId,
                    state: SetupStepState,
                    title: String,
                    detail: String,
                    progress: Option<u8>,
                    optional: bool,
                    action: Option<SetupAction>| {
            steps.push(SetupStep { id, state, title, detail, progress, optional, action });
        };

        // 0) configurazione automatica in corso: un passo solo, niente pulsanti da premere
        if let Some((SetupActionId::InstallAll, pct)) = busy {
            let detail = match pct {
                Some(p) => format!(
                    "Scarico Equalizer APO{}… {p}%",
                    if IS_PRO { " e VB-CABLE" } else { "" }
                ),
                None => "Installazione in corso. Se Windows chiede il permesso premi Sì; alla fine \
                         Equalizer APO apre la scelta delle uscite: spunta quella che usi e premi OK."
                    .into(),
            };
            step(
                &mut steps,
                SetupStepId::Apo,
                SetupStepState::Busy,
                "Configurazione automatica".into(),
                detail,
                pct,
                false,
                None,
            );
            return SetupState { supported, checked: true, ready: false, steps, open_seq: self.open_seq };
        }

        // 1) Equalizer APO
        if let Some((SetupActionId::InstallApo, pct)) = busy {
            let detail = match pct {
                Some(p) => format!("Download in corso… {p}%"),
                None if s.apo.selector => {
                    "Installato. Ora scegli l'uscita nella finestra di Equalizer APO (passo qui sotto).".into()
                }
                None => "Installazione in corso… se Windows chiede il permesso, premi Sì.".into(),
            };
            step(&mut steps, SetupStepId::Apo, SetupStepState::Busy, "Equalizer APO".into(), detail, pct, false, None);
        } else if !s.apo.installed {
            let e = err(SetupActionId::InstallApo);
            step(
                &mut steps,
                SetupStepId::Apo,
                if e.is_some() { SetupStepState::Error } else { SetupStepState::Todo },
                "Equalizer APO".into(),
                e.clone().unwrap_or_else(|| {
                    "Il motore gratuito e open source che applica l'EQ a tutto l'audio di Windows. \
                     Lo scarico e lo installo io."
                        .into()
                }),
                None,
                false,
                Some(SetupAction {
                    id: SetupActionId::InstallApo,
                    label: if e.is_some() { "Riprova".into() } else { "Installa".into() },
                }),
            );
        } else if !s.apo.linked {
            let e = err(SetupActionId::Link);
            step(
                &mut steps,
                SetupStepId::Apo,
                if e.is_some() { SetupStepState::Error } else { SetupStepState::Todo },
                "Equalizer APO".into(),
                e.unwrap_or_else(|| {
                    format!(
                        "Installato (versione {}), manca solo il collegamento a MinimalEQ.",
                        short(&s.apo.version)
                    )
                }),
                None,
                false,
                Some(SetupAction { id: SetupActionId::Link, label: "Collega".into() }),
            );
        } else {
            step(
                &mut steps,
                SetupStepId::Apo,
                SetupStepState::Done,
                "Equalizer APO".into(),
                format!("Installato e collegato · versione {}", short(&s.apo.version)),
                None,
                false,
                None,
            );
        }

        // 2) Equalizer APO attivo sull'uscita che usi (con il motore nuovo: quella dove suona MinimalEQ)
        let (def, skip) = self.used_output(s);
        if skip {
            // motore nuovo appena partito: l'uscita vera arriva tra un attimo
        } else if def.is_none() {
            step(
                &mut steps,
                SetupStepId::Device,
                SetupStepState::Error,
                "Uscita audio".into(),
                "Nessuna uscita audio attiva: collega cuffie, casse o DAC.".into(),
                None,
                false,
                None,
            );
        } else {
            let d = def.unwrap();
            let title = format!("EQ su «{}»", d.name);
            if !s.apo.installed {
                step(
                    &mut steps,
                    SetupStepId::Device,
                    SetupStepState::Waiting,
                    title,
                    "Dopo l'installazione scegli su quale uscita usare l'EQ.".into(),
                    None,
                    false,
                    None,
                );
            } else if d.apo {
                step(
                    &mut steps,
                    SetupStepId::Device,
                    SetupStepState::Done,
                    title,
                    "Equalizer APO è attivo sull'uscita che stai usando.".into(),
                    None,
                    false,
                    None,
                );
            } else if s.apo.selector {
                step(
                    &mut steps,
                    SetupStepId::Device,
                    SetupStepState::Busy,
                    title,
                    format!("Nella finestra di Equalizer APO spunta «{}», poi premi OK.", d.name),
                    None,
                    false,
                    None,
                );
            } else {
                let e = err(SetupActionId::SelectDevice);
                step(
                    &mut steps,
                    SetupStepId::Device,
                    if e.is_some() { SetupStepState::Error } else { SetupStepState::Todo },
                    title,
                    e.unwrap_or_else(|| {
                        "Equalizer APO non è ancora attivo su questa uscita: si apre la sua \
                         finestra, spunti l'uscita e premi OK."
                            .into()
                    }),
                    None,
                    false,
                    Some(SetupAction { id: SetupActionId::SelectDevice, label: "Attiva".into() }),
                );
            }
        }

        // 3) riavvio, solo se serve
        if self.restart_needed() {
            step(
                &mut steps,
                SetupStepId::Restart,
                SetupStepState::Todo,
                "Riavvia il PC".into(),
                "Windows attiva Equalizer APO sulla nuova uscita dopo il riavvio.".into(),
                None,
                false,
                Some(SetupAction { id: SetupActionId::Restart, label: "Riavvia ora".into() }),
            );
        }

        // 4) VB-CABLE (facoltativo: solo per l'EQ per app, quindi solo nella Pro)
        if !IS_PRO {
            // la Lite non lo usa
        } else if let Some((SetupActionId::InstallCable, pct)) = busy {
            let detail = match pct {
                Some(p) => format!("Download in corso… {p}%"),
                None => "Installazione in corso… premi Sì / Installa se Windows lo chiede.".into(),
            };
            step(&mut steps, SetupStepId::Cable, SetupStepState::Busy, "VB-CABLE".into(), detail, pct, true, None);
        } else if s.cable {
            step(
                &mut steps,
                SetupStepId::Cable,
                SetupStepState::Done,
                "VB-CABLE".into(),
                "Installato · usato per l'EQ diverso per ogni app.".into(),
                None,
                true,
                None,
            );
        } else {
            let e = err(SetupActionId::InstallCable);
            step(
                &mut steps,
                SetupStepId::Cable,
                if e.is_some() { SetupStepState::Error } else { SetupStepState::Todo },
                "VB-CABLE".into(),
                e.clone().unwrap_or_else(|| {
                    "Serve solo per avere un EQ diverso per ogni app. Lo installo io, in silenzio.".into()
                }),
                None,
                true,
                Some(SetupAction {
                    id: SetupActionId::InstallCable,
                    label: if e.is_some() { "Riprova".into() } else { "Installa".into() },
                }),
            );
        }

        let ready = steps
            .iter()
            .filter(|x| !x.optional)
            .all(|x| x.state == SetupStepState::Done);
        SetupState { supported, checked: true, ready, steps, open_seq: self.open_seq }
    }
}

fn short(v: &str) -> String {
    let mut s = v;
    while let Some(rest) = s.strip_suffix(".0") {
        s = rest;
    }
    if s.is_empty() {
        "?".to_string()
    } else {
        s.to_string()
    }
}

pub fn setup_file(user_data: &Path) -> PathBuf {
    user_data.join("setup.json")
}

/// Da quanto è accesa questa sessione di Windows/Linux: serve a capire se il riavvio è già stato fatto.
fn uptime_ms() -> u64 {
    #[cfg(windows)]
    {
        extern "system" {
            fn GetTickCount64() -> u64;
        }
        unsafe { GetTickCount64() }
    }
    #[cfg(not(windows))]
    {
        std::fs::read_to_string("/proc/uptime")
            .ok()
            .and_then(|t| t.split_whitespace().next()?.parse::<f64>().ok())
            .map(|secs| (secs * 1000.0) as u64)
            .unwrap_or(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::ApoInfo;

    fn tmp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("meq-setup-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir.join("setup.json")
    }

    fn sys(installed: bool, linked: bool, apo_on_default: bool, cable: bool) -> SysInfo {
        SysInfo {
            apo: ApoInfo { installed, version: "1.4.2.0".into(), linked, selector: false },
            outputs: vec![SysOutput {
                id: "{dev-1}".into(),
                name: "Cuffie".into(),
                default: true,
                apo: apo_on_default,
                cable: false,
            }],
            cable,
        }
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
    fn tutto_a_posto_vuol_dire_pronto() {
        let mut m = SetupManager::new(true, tmp("b"));
        m.on_sys(sys(true, true, true, true));
        let st = m.state();
        assert!(st.checked);
        assert!(st.ready, "passi: {:?}", st.steps);
    }

    #[test]
    fn apo_mancante_offre_installa() {
        let mut m = SetupManager::new(true, tmp("c"));
        m.on_sys(sys(false, false, false, false));
        let st = m.state();
        assert!(!st.ready);
        let a = st.steps[0].action.as_ref().unwrap();
        assert_eq!(a.id, SetupActionId::InstallApo);
        assert_eq!(a.label, "Installa");
    }

    #[test]
    fn apo_installato_ma_non_collegato_offre_collega() {
        let mut m = SetupManager::new(true, tmp("d"));
        m.on_sys(sys(true, false, true, true));
        let a = m.state().steps[0].action.clone().unwrap();
        assert_eq!(a.id, SetupActionId::Link);
        assert_eq!(a.label, "Collega");
        assert!(m.state().steps[0].detail.contains("versione 1.4.2"));
    }

    #[test]
    fn la_prima_configurazione_parte_da_sola_una_volta_sola() {
        let mut m = SetupManager::new(true, tmp("e"));
        m.on_sys(sys(false, false, false, false));
        assert_eq!(m.maybe_auto(), Some(SetupActionId::InstallAll));
        m.auto_finished();
        assert_eq!(m.maybe_auto(), None);
    }

    #[test]
    fn un_errore_diventa_riprova() {
        let mut m = SetupManager::new(true, tmp("f"));
        m.on_sys(sys(false, false, false, false));
        assert!(m.begin(SetupActionId::InstallApo));
        m.end(SetupActionId::InstallApo, SetupResult::Denied);
        let s = &m.state().steps[0];
        assert_eq!(s.state, SetupStepState::Error);
        assert_eq!(s.action.as_ref().unwrap().label, "Riprova");
        assert!(s.detail.contains("permesso di Windows"));
    }
}
