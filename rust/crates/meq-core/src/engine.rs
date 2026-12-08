//! Motore di MinimalEQ: tiene le impostazioni, decide quale profilo è attivo (cambio automatico)
//! e lo applica all'audio tramite il backend del sistema operativo. Nessuna dipendenza dalle
//! finestre.
//!
//! I timer di `setTimeout` diventano scadenze controllate da `tick()`, che l'applicazione chiama
//! ogni ~16 ms: stesso comportamento, nessuna closure che si richiama da sola.

use crate::api::{
    BackendKind, BackendStatus, EngineMode, EditPatch, PerAppApp, PerAppState, ProfileView, SkippedApp,
};
use crate::apply::Applier;
use crate::dsp::profile_preamp;
use crate::i18n::{t, tf, tr};
use crate::model::{
    clone_profile, family, find_index, flat_profile, is_listenable_app, limits, plays_for, short_output_name,
    unique_name, Band, Profile, Settings,
};
use crate::platform::{
    AppSnapshot, EngineBase, EngineChannel, EngineConfig, EngineStatus, Platform,
};
use crate::store::Store;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// durante il trascinamento: al massimo un'applicazione ogni 60 ms
const APPLY_SOON: Duration = Duration::from_millis(60);
/// raggruppa i cambi ravvicinati verso il motore audio: al massimo un invio ogni 50 ms
const PUSH_ENGINE: Duration = Duration::from_millis(50);

pub struct ImportOutcome {
    pub name: String,
    pub skipped: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RenameOutcome {
    Ok,
    Same,
    Exists,
}

/// I campi non sono pubblici: chi cambia lo stato passa dai metodi, che segnano da soli il
/// cambiamento per l'interfaccia (glossario: «Notifica alla UI»).
pub struct Engine {
    s: Settings,
    selected: String,
    active: String,
    backend_status: BackendStatus,
    autostart: bool,
    /// la finestra è in primo piano: l'editor non deve saltare al profilo attivo mentre ci lavori
    window_focused: bool,

    platform: Platform,
    store: Option<Arc<Store>>,
    applier: Applier,

    last_auto_target: Option<String>,
    /// scelto dal menu dell'icona...
    picked_profile: Option<String>,
    /// ...e profilo automatico di quel momento
    picked_base: Option<String>,
    /// profilo che l'editor mostra perché segue un'app (None = scelto a mano, o nessuno): solo
    /// questo torna da sé al profilo che suona quando l'app smette di essere usata
    followed: Option<String>,
    snap: AppSnapshot,
    playing_key: String,
    apply_at: Option<Instant>,
    push_at: Option<Instant>,
    /// confronto A/B: mentre lo tieni premuto senti l'audio originale. Non si salva
    compare: bool,
    engine_status: Option<EngineStatus>,
    engine_key: String,
    /// Le modifiche all'EQ si sentono subito ma restano "in prova" finché non premi Salva:
    /// qui c'è la copia salvata di ogni profilo modificato (chiave = nome del profilo).
    saved: BTreeMap<String, Profile>,
    changed: bool,
    /// loudness mandato al motore l'ultima volta (dB): si rimanda solo se cambia di almeno 1 dB
    loud_atten: f64,
}

impl Engine {
    pub fn new(s: Settings, platform: Platform, store: Option<Arc<Store>>) -> Self {
        let selected = find_index(&s, s.manual_profile.as_deref())
            .or_else(|| find_index(&s, Some(&s.default_profile)))
            .map(|i| s.profiles[i].name.clone())
            .unwrap_or_else(|| s.profiles[0].name.clone());
        let applier = Applier::new(Arc::clone(&platform.backend));
        Self {
            s,
            selected,
            active: String::new(),
            backend_status: BackendStatus::unsupported(),
            autostart: false,
            window_focused: false,
            platform,
            store,
            applier,
            last_auto_target: None,
            picked_profile: None,
            picked_base: None,
            followed: None,
            snap: AppSnapshot::default(),
            playing_key: String::new(),
            apply_at: None,
            push_at: None,
            compare: false,
            engine_status: None,
            engine_key: String::new(),
            saved: BTreeMap::new(),
            changed: false,
            loud_atten: 0.0,
        }
    }

    pub fn platform(&self) -> &Platform {
        &self.platform
    }

    /// L'applicazione la chiama appena il motore è pronto a ricevere le istantanee delle app.
    /// I profili pronti («Profili default»), una volta sola nella vita dell'installazione: chi
    /// ne elimina uno non se lo ritrova. Un nome già usato dall'utente non si tocca
    pub fn add_presets(&mut self) {
        // profili pronti di una versione passata, mai toccati: passano a quella nuova
        let fresh = crate::model::preset_profiles();
        let mut upgraded = false;
        for p in self.s.profiles.iter_mut().filter(|p| p.preset) {
            let untouched = crate::model::preset_old_versions(&p.name).contains(&p.bands);
            if let Some(n) = fresh.iter().find(|n| n.name == p.name).filter(|_| untouched) {
                p.bands = n.bands.clone();
                upgraded = true;
            }
        }
        if upgraded {
            self.push_engine();
            self.evaluate(true);
            self.save(false);
            self.mark_changed();
        }
        if self.s.presets_added {
            return;
        }
        for p in crate::model::preset_profiles() {
            if self.s.profiles.len() >= limits::MAX_PROFILES {
                break;
            }
            if find_index(&self.s, Some(&p.name)).is_none() {
                self.s.profiles.push(p);
            }
        }
        self.s.presets_added = true;
        self.save(false);
        self.mark_changed();
    }

    pub fn start(&mut self) {
        self.watch_apps();
        self.evaluate(true);
        self.push_engine();
    }

    // ---------- avvisi all'interfaccia ----------

    pub(crate) fn mark_changed(&mut self) {
        self.changed = true;
    }

    /// `true` una volta sola per ogni gruppo di modifiche: l'applicazione invia lo stato.
    pub fn take_changed(&mut self) -> bool {
        std::mem::take(&mut self.changed)
    }

    pub fn take_apply_errors(&self) -> Vec<String> {
        self.applier.take_errors()
    }

    // ---------- timer ----------

    /// Da chiamare ogni ~16 ms: fa scattare le scadenze (applicazione e invio al motore audio).
    pub fn tick(&mut self) {
        let now = Instant::now();
        if matches!(self.push_at, Some(t) if t <= now) {
            self.push_at = None;
            if let Some(p) = self.platform.per_app.clone() {
                p.configure(&self.engine_config());
            }
        }
        if matches!(self.apply_at, Some(t) if t <= now) {
            self.apply_now();
        }
    }

    // ---------- EQ per app ----------

    pub fn per_app(&self) -> PerAppState {
        let st = self.engine_status.as_ref();
        PerAppState {
            supported: self.platform.per_app.is_some(),
            devices: st.map(|x| x.devices.clone()).unwrap_or_default(),
            running: st.map(|x| x.running).unwrap_or(false),
            latency_ms: st.and_then(|x| x.latency_ms),
            error: st.and_then(|x| x.error.clone()),
            apps: st
                .map(|x| {
                    x.apps
                        .iter()
                        .map(|a| PerAppApp { app: a.app.clone(), channel: a.channel.clone() })
                        .collect()
                })
                .unwrap_or_default(),
            skipped: st
                .map(|x| {
                    x.skipped
                        .iter()
                        .map(|a| SkippedApp { app: a.app.clone(), why: a.why })
                        .collect()
                })
                .unwrap_or_default(),
            mode: st.map(|x| x.mode).unwrap_or(EngineMode::Shared),
            output: st.map(|x| x.output.clone()).unwrap_or_default(),
            output_short: st.map(|x| short_output_name(&x.output).to_string()).unwrap_or_default(),
            output_id: st.map(|x| x.output_id.clone()).unwrap_or_default(),
            chosen_id: st.map(|x| x.chosen_id.clone()).unwrap_or_default(),
            chosen_name: st.map(|x| x.chosen_name.clone()).unwrap_or_default(),
            format: st.map(|x| x.format.clone()).unwrap_or_default(),
            hw_volume: st.map(|x| x.hw_volume).unwrap_or(false),
            fallback: st.and_then(|x| x.fallback.clone()),
            pinned: st
                .map(|x| {
                    x.pinned
                        .iter()
                        .filter(|a| a.as_str() != "minimaleq.exe")
                        .cloned()
                        .collect()
                })
                .unwrap_or_default(),
            pinned_own: st.map(|x| x.pinned_own.clone()).unwrap_or_default(),
            engine_fixed: cfg!(windows),
        }
    }

    /// Loudness: quanto più piano del volume pieno stai ascoltando (dB), arrotondato al dB.
    /// Il più alto tra il volume di Windows e il tuo "di solito ascolto"; 0 se è spento
    pub fn loudness_atten(&self) -> f64 {
        if !self.s.loudness {
            return 0.0;
        }
        let windows = self.engine_status.as_ref().and_then(|x| x.volume_db).map_or(0.0, |db| (-db).max(0.0));
        windows.max(self.s.loudness_level).min(40.0).round()
    }

    /// consigli sull'equalizzazione (solo interfaccia: l'audio non cambia)
    /// nome dato a mano a un'app; vuoto = torna quello automatico
    pub fn set_app_name(&mut self, exe: &str, name: Option<String>) {
        match name {
            Some(n) => { self.s.app_names.insert(exe.to_string(), n); }
            None => { self.s.app_names.remove(exe); }
        }
        self.save(false);
        self.mark_changed();
    }

    pub fn set_tips(&mut self, on: bool) {
        self.s.tips = on;
        self.save(false);
        self.mark_changed();
    }

    pub fn set_overlay(&mut self, on: bool) {
        self.s.overlay = on;
        self.save(false);
        self.mark_changed();
    }

    pub fn set_keys(&mut self, keys: crate::model::HotKeys) {
        self.s.keys = keys;
        self.save(false);
        self.mark_changed();
    }

    /// l'app in primo piano adesso (minuscolo, es. "rainbowsix.exe")
    pub fn foreground_app(&self) -> Option<String> {
        self.snap.foreground.clone().filter(|x| !x.is_empty())
    }

    /// l'app da analizzare col tasto rapido: quella in primo piano se sta suonando, altrimenti
    /// l'unica che suona (es. un gioco il cui audio esce da un altro programma)
    pub fn foreground_playing(&self) -> Option<String> {
        let playing = self.playing_apps();
        if let Some(fg) = self.snap.foreground.as_deref().filter(|x| !x.is_empty()) {
            if let Some(a) = playing.iter().find(|a| *a == fg) {
                return Some(a.clone());
            }
        }
        (playing.len() == 1).then(|| playing[0].clone())
    }

    /// il volume di Windows in dB, se il motore lo conosce
    pub fn windows_volume_db(&self) -> Option<f64> {
        self.engine_status.as_ref().and_then(|x| x.volume_db)
    }

    pub fn set_loudness(&mut self, on: bool, level: f64) {
        self.s.loudness = on;
        if level.is_finite() {
            self.s.loudness_level = level.clamp(0.0, 40.0);
        }
        self.loud_atten = self.loudness_atten();
        self.push_engine();
        self.save(false);
        self.mark_changed();
    }

    /// Le cuffie (correzione, bassi e acuti, crossfeed) valgono sull'uscita che suona adesso? Sì
    /// se non ne hai scelta una; altrimenti solo quando suona proprio quella. Finché il motore non
    /// ha detto niente vale l'uscita scelta
    pub fn headphones_here(&self) -> bool {
        let Some(o) = &self.s.headphones_output else { return true };
        match self.engine_status.as_ref().map(|st| st.output_id.as_str()).filter(|id| !id.is_empty()) {
            Some(now) => now == o.id,
            None => self.s.output.as_deref() == Some(o.id.as_str()),
        }
    }

    pub fn on_engine_status(&mut self, st: EngineStatus) {
        let here = self.headphones_here();
        self.engine_status = Some(st);
        // cuffie staccate o ricollegate: la loro correzione si spegne o si riaccende
        if self.headphones_here() != here {
            self.push_engine();
            self.mark_changed();
        }
        // il volume di Windows è cambiato abbastanza da cambiare il loudness: al motore
        let atten = self.loudness_atten();
        if (atten - self.loud_atten).abs() >= 1.0 {
            self.loud_atten = atten;
            self.push_engine();
            self.mark_changed();
        }
        // si aggiorna l'interfaccia solo se cambia qualcosa di visibile (i livelli cambiano sempre: esclusi)
        let key = serde_json::to_string(&self.per_app()).unwrap_or_default();
        if key != self.engine_key {
            self.engine_key = key;
            self.mark_changed();
            // il messaggio in basso racconta il motore: cambia con lui
            self.refresh_backend();
        }
        // l'uscita di parcheggio la sceglie MinimalEQ: VB-CABLE quando c'è (l'utente non deve pensarci)
        if self.per_app_on() {
            let cable = self
                .engine_status
                .as_ref()
                .and_then(|st| {
                    st.devices
                        .iter()
                        .filter(|d| !d.default)
                        .filter_map(|d| crate::model::cable_input_rank(&d.name).map(|r| (r, d)))
                        .min_by_key(|(r, _)| *r)
                        .map(|(_, d)| d)
                })
                .map(|d| d.id.clone());
            if let Some(id) = cable {
                if Some(&id) != self.s.park_device.as_ref() {
                    self.s.park_device = Some(id);
                    self.save(false);
                    self.push_engine();
                }
            }
            // L'uscita scelta può cambiare anche da fuori (menu del volume di Windows): quella
            // che dice il motore è la verità, e MinimalEQ se la ricorda per il prossimo avvio.
            // Niente `push_engine()`: è già quella che il motore sta usando.
            let chosen = self
                .engine_status
                .as_ref()
                .map(|st| st.chosen_id.clone())
                .filter(|id| !id.is_empty());
            if let Some(id) = chosen {
                if Some(&id) != self.s.output.as_ref() {
                    self.s.output = Some(id);
                    self.save(false);
                }
            }
        }
    }

    /// «Riporta su Predefinito»: l'app fissata sull'uscita vera torna a passare per MinimalEQ
    pub fn unpin_app(&self, exe: &str) {
        if let Some(p) = &self.platform.per_app {
            p.unpin(exe);
        }
    }

    /// Scegli tu dove sentire l'audio, dentro MinimalEQ: il motore ci sposta il suono e Windows
    /// resta com'è (le app continuano a passare dal cavo).
    pub fn set_output(&mut self, id: String) {
        if self.s.output.as_deref() == Some(id.as_str()) {
            return;
        }
        self.s.output = Some(id);
        self.push_engine();
        self.save(true);
        self.mark_changed();
    }

    /// Ogni profilo (tranne il predefinito) con app collegate è un canale. Alla fine il motore
    /// applica una volta sola il profilo di base a tutto il mix, quindi ogni canale porta il suo
    /// EQ più l'inverso di quello di base (un filtro peaking con guadagno opposto lo annulla
    /// esattamente): il risultato è `base(TUTTO − ΣXi) + Σ Pi(Xi)`, con un solo EQ finale.
    pub fn engine_config(&self) -> EngineConfig {
        let s = &self.s;
        // EQ spento, o confronto A/B in corso: audio originale
        let off = s.bypass || self.compare;
        let exclusive = self.new_engine_on();
        // l'EQ passa tutto da qui: in esclusiva nessun effetto di sistema agisce sull'uscita
        let per_app = self.per_app_on();
        if !per_app {
            return EngineConfig {
                on: false,
                park: s.park_device.clone(),
                output: s.output.clone(),
                channels: Vec::new(),
                exclusive,
                base: None,
            };
        }
        // un profilo spento vale come piatto: niente EQ, si sente l'audio originale
        let active_p = find_index(s, Some(&self.active)).map(|i| &s.profiles[i]);
        let base: Option<&Profile> = match active_p {
            Some(p) if !off && !p.off => Some(p),
            _ => None,
        };
        // loudness: due mensole sul suono finale (tutte le app). Con l'EQ spento niente: è l'audio
        // originale
        let loud = if off { Vec::new() } else { crate::dsp::loudness_bands(self.loudness_atten()) };
        // correzione delle cuffie (AutoEQ): sotto tutto, anche sotto i profili delle app (che
        // annullano solo il profilo di base)
        // e solo sull'uscita delle cuffie, se ne hai scelta una: sulle casse si spegne da sola
        let here = self.headphones_here();
        let hp: Vec<crate::model::Band> = match &s.headphones {
            Some(h) if h.on && !off && here => h.filters(),
            _ => Vec::new(),
        };
        let crossfeed = s.crossfeed && !off && here;
        let extra: Vec<crate::model::Band> = loud.iter().copied().chain(hp.iter().copied()).collect();
        // il preamp di ogni catena guarda la sua curva intera, filtri di sotto compresi: così non
        // distorce mai e non abbassa più del necessario (`chain_preamp`)
        let base_pre = crate::dsp::chain_preamp(base, &extra, s);
        let channels = s
            .profiles
            .iter()
            .filter(|p| per_app && p.name != s.default_profile)
            // un'app con più profili sta solo nel canale di quello scelto
            .map(|p| (p, p.apps.iter().filter(|a| plays_for(s, p, a)).cloned().collect::<Vec<_>>()))
            .filter(|(_, apps)| !apps.is_empty())
            .map(|(p, apps)| EngineChannel {
                name: p.name.clone(),
                apps,
                gain: if off {
                    0.0
                } else {
                    // il canale passa poi dal guadagno di base: qui solo la differenza
                    let own = crate::dsp::chain_preamp(if p.off { None } else { Some(p) }, &extra, s);
                    ((own - base_pre) * 100.0).round() / 100.0
                },
                filters: if off {
                    Vec::new()
                } else {
                    let own = if p.off { &[][..] } else { &p.bands[..] };
                    // i suoi filtri, poi l'inverso di quelli del profilo di base. Si annullano
                    // esattamente solo campane e mensole (guadagno opposto): un passa-alto, un
                    // passa-basso o un notch del profilo di base toglie davvero quelle frequenze,
                    // e vale anche per le app con un profilo proprio
                    own.iter()
                        .filter(|b| b.active())
                        .copied()
                        .chain(
                            base.map(|b| &b.bands[..])
                                .unwrap_or(&[])
                                .iter()
                                .filter(|b| b.active() && b.kind.invertible())
                                .map(|b| crate::model::Band { gain: -b.gain, ..*b }),
                        )
                        .collect()
                },
            })
            .collect();
        // motore nuovo: tutto passa dal motore, che applica anche il profilo di base (prima delle uscite)
        let base_cfg = match base {
            Some(b) if !off => Some(EngineBase {
                gain: (base_pre * 100.0).round() / 100.0,
                filters: b.bands.iter().filter(|x| x.active()).copied().chain(extra.iter().copied()).collect(),
                crossfeed,
            }),
            // profilo di base spento, ma loudness, cuffie e crossfeed valgono lo stesso per tutto
            _ if !extra.is_empty() || crossfeed => {
                Some(EngineBase { gain: (base_pre * 100.0).round() / 100.0, filters: extra, crossfeed })
            }
            _ => None,
        };
        EngineConfig {
            on: true,
            park: s.park_device.clone(),
            output: s.output.clone(),
            channels,
            exclusive,
            base: base_cfg,
        }
    }

    fn push_engine(&mut self) {
        if self.platform.per_app.is_none() || self.push_at.is_some() {
            return;
        }
        self.push_at = Some(Instant::now() + PUSH_ENGINE);
    }

    /// motore esclusivo (docs/motore-esclusivo.md): c'è solo su Windows, ed è sempre acceso
    pub fn new_engine_on(&self) -> bool {
        cfg!(windows)
    }

    pub fn set_park_device(&mut self, id: String) {
        self.s.park_device = Some(id);
        self.push_engine();
        self.save(false);
        self.mark_changed();
    }

    /// le impostazioni (solo lettura: si cambiano con le azioni)
    pub fn settings(&self) -> &Settings {
        &self.s
    }

    /// il profilo applicato all'audio adesso
    pub fn active(&self) -> &str {
        &self.active
    }

    pub fn backend_status(&self) -> &BackendStatus {
        &self.backend_status
    }

    /// lo stato del backend letto da fuori (componenti di sistema, errori di scrittura)
    pub fn set_backend_status(&mut self, st: BackendStatus) {
        if st != self.backend_status {
            self.backend_status = st;
            self.mark_changed();
        }
    }

    pub fn autostart(&self) -> bool {
        self.autostart
    }

    /// avvio con Windows: com'è davvero, riletto dal sistema
    pub fn set_autostart(&mut self, on: bool) {
        if on != self.autostart {
            self.autostart = on;
            self.mark_changed();
        }
    }

    pub fn set_window_focused(&mut self, on: bool) {
        self.window_focused = on;
    }

    pub fn refresh_backend(&mut self) {
        // dove c'è il motore nuovo l'EQ è tutto suo: niente componenti esterni da installare o
        // collegare, quindi lo stato racconta semplicemente se sta suonando e dove
        let st = if self.per_app_on() {
            self.engine_backend_status()
        } else {
            self.platform.backend.status()
        };
        if st != self.backend_status {
            self.backend_status = st;
            self.mark_changed();
        }
    }

    /// Il messaggio in basso nella finestra. Solo parole: lo stato (pronto, avvio, problema) lo
    /// dice il pallino che l'interfaccia disegna accanto, da `kind` — non un carattere infilato
    /// nel testo.
    fn engine_backend_status(&self) -> BackendStatus {
        let st = self.per_app();
        if let Some(why) = st.error.or(st.fallback) {
            return BackendStatus {
                kind: BackendKind::Error,
                message: tr(&why),
                action: None,
            };
        }
        if !st.running || st.output.is_empty() {
            return BackendStatus {
                kind: BackendKind::Missing,
                message: t("Avvio del motore audio…").into(),
                action: None,
            };
        }
        // Dove sta suonando, e basta: il pallino verde accanto dice già che funziona, e MinimalEQ
        // non ha bisogno di ripetere il proprio nome. Il nome completo dell'uscita sta nel
        // suggerimento e nelle impostazioni: qui ci va la parte che la distingue.
        let extra = if st.format.is_empty() {
            String::new()
        } else {
            format!(" \u{b7} {}", st.format)
        };
        BackendStatus {
            kind: BackendKind::Ready,
            message: format!("{}{extra}", st.output_short),
            action: None,
        }
    }

    // ---------- helper ----------

    fn save(&mut self, now: bool) {
        if let Some(store) = self.store.clone() {
            store.schedule(&self.persistable(), if now { 0 } else { 600 });
        }
    }

    fn watch_apps(&self) {
        let apps: Vec<String> = self
            .s
            .profiles
            .iter()
            .flat_map(|p| p.apps.iter().cloned())
            .collect();
        self.platform.monitor.watch(&apps);
    }

    /// EQ per app: non è un'opzione, è il senso di MinimalEQ. È attivo ovunque ci sia un motore
    /// che lo sappia fare (per ora Windows); altrove resta spento perché non c'è come farlo.
    pub fn per_app_on(&self) -> bool {
        self.platform.per_app.is_some()
    }

    pub fn selected_profile(&self) -> &Profile {
        find_index(&self.s, Some(&self.selected))
            .map(|i| &self.s.profiles[i])
            .unwrap_or(&self.s.profiles[0])
    }

    /// Una riga sola, e risponde a una domanda sola: **l'EQ sta funzionando adesso?**
    /// L'elenco delle app e il nome dell'uscita non stanno qui: le app sono già le loro icone
    /// sotto il grafico, l'uscita (con il suo formato) è nel pannello delle impostazioni.
    pub fn status_text(&self) -> String {
        if self.compare {
            return t("Confronto: stai sentendo l'audio originale").to_string();
        }
        if self.s.bypass {
            return t("EQ spento: senti l'audio originale").to_string();
        }
        if self.per_app_on() {
            let st = self.per_app();
            if let Some(e) = st.error {
                return tf("EQ non attivo: {why}", &[("why", &tr(&e))]);
            }
            if let Some(f) = st.fallback {
                return tf("EQ non attivo: {why}", &[("why", &tr(&f))]);
            }
            if !st.running {
                return t("Avvio del motore…").to_string();
            }
            return t("EQ attivo   ·   ogni app con un profilo suona col suo").to_string();
        }
        let active_off = find_index(&self.s, Some(&self.active))
            .map(|i| self.s.profiles[i].off)
            .unwrap_or(false);
        if active_off {
            return tf("Attivo ora:  {profile} (spento: audio originale)", &[("profile", &crate::i18n::shown_name(&self.active))]);
        }
        let mode = if !self.s.auto_switch {
            t("manuale")
        } else if Some(&self.active) == self.picked_profile.as_ref() {
            t("scelto a mano, poi cambio automatico")
        } else {
            t("cambio automatico")
        };
        tf("Attivo ora:  {profile}   ·   {mode}", &[("profile", &crate::i18n::shown_name(&self.active)), ("mode", &mode)])
    }

    // ---------- quale profilo è attivo ----------

    pub fn on_snapshot(&mut self, snap: AppSnapshot) {
        self.snap = snap;
        // chi sta suonando serve all'interfaccia (spettro del profilo): si avvisa solo quando cambia
        // e chi è in primo piano: l'overlay mostra il profilo del gioco
        let key = format!("{}#{}", self.playing().join("|"), self.snap.foreground.as_deref().unwrap_or(""));
        if key != self.playing_key {
            self.playing_key = key;
            self.mark_changed();
        }
        self.evaluate(false);
    }

    fn any_app_running(&self, p: &Profile) -> bool {
        p.apps.iter().any(|a| self.snap.running.contains(a) && plays_for(&self.s, p, a))
    }

    fn auto_target(&mut self) -> String {
        let s = &self.s;
        // '' = desktop o MinimalEQ stesso: non è un'app da seguire
        let exe = self.snap.foreground.as_deref().unwrap_or("");
        // 1) l'app collegata in primo piano (es. un gioco); 2) un'app collegata che sta suonando
        // (es. Spotify); 3) il profilo dell'ultima app collegata usata, finché resta aperta;
        // 4) se non ce n'è una recente, un'app collegata già aperta
        let mut found: Option<String> = None;
        if !exe.is_empty() {
            found = s
                .profiles
                .iter()
                .find(|p| p.apps.iter().any(|a| a == exe && plays_for(s, p, a)))
                .map(|p| p.name.clone());
        }
        if found.is_none() {
            found = s
                .profiles
                .iter()
                .find(|p| p.apps.iter().any(|a| self.snap.playing.contains(a) && plays_for(s, p, a)))
                .map(|p| p.name.clone());
        }
        if found.is_none() {
            if let Some(i) = find_index(s, self.last_auto_target.as_deref()) {
                let last = &s.profiles[i];
                if last.name != s.default_profile && self.any_app_running(last) {
                    found = Some(last.name.clone());
                }
            }
        }
        if found.is_none()
            && (self.last_auto_target.is_none()
                || self.last_auto_target.as_deref() == Some(s.default_profile.as_str()))
        {
            found = s
                .profiles
                .iter()
                .find(|p| p.name != s.default_profile && self.any_app_running(p))
                .map(|p| p.name.clone());
        }
        let target = found.unwrap_or_else(|| s.default_profile.clone());
        self.last_auto_target = Some(target.clone());
        target
    }

    fn compute_target(&mut self) -> String {
        // con l'EQ per app il profilo di base copre tutte le app che non ne hanno uno proprio:
        // non c'è niente da "cambiare in automatico", ogni app ha già il suo canale
        if self.per_app_on() {
            // il profilo scelto con «usa» al posto del predefinito, se c'è ancora
            return match find_index(&self.s, self.s.base_profile.as_deref()) {
                Some(i) => self.s.profiles[i].name.clone(),
                None => self.s.default_profile.clone(),
            };
        }
        if !self.s.auto_switch {
            return match find_index(&self.s, self.s.manual_profile.as_deref()) {
                Some(_) => self.s.manual_profile.clone().unwrap(),
                None => self.s.default_profile.clone(),
            };
        }
        let auto = self.auto_target();
        // profilo scelto dal menu dell'icona: resta finché il cambio automatico non vorrebbe passare ad altro
        if let Some(picked) = self.picked_profile.clone() {
            if find_index(&self.s, Some(&picked)).is_some()
                && Some(&auto) == self.picked_base.as_ref()
            {
                return picked;
            }
            self.picked_profile = None;
            self.picked_base = None;
        }
        auto
    }

    /// Con l'EQ per app ogni app suona già col suo profilo: non c'è niente da cambiare
    /// nell'audio. L'editor invece una scelta la deve fare, e la cosa sensata è mostrare il
    /// profilo che si sente adesso: quello dell'app che stai usando o che sta suonando, e se non
    /// ce n'è nessuna quello che suona per tutto il PC.
    ///
    /// Prima seguiva anche le app soltanto aperte e, senza app, restava sull'ultimo profilo: il
    /// menu mostrava il profilo di un'app chiusa o silenziosa in sottofondo (Discord nell'area di
    /// notifica) invece di quello che suonava (27/11/2026)
    fn follow_target(&mut self) -> Option<String> {
        if !self.per_app_on() || !self.s.auto_switch || self.window_focused {
            return None;
        }
        // 1) l'app con un profilo in primo piano; 2) una che sta suonando. Un profilo spento non
        // conta: la sua app suona con l'audio originale, non si sente
        let exe = self.snap.foreground.as_deref().unwrap_or("");
        let pick = |me: &Self, f: &dyn Fn(&Profile) -> bool| -> Option<String> {
            me.s
                .profiles
                .iter()
                .find(|p| p.name != me.s.default_profile && !p.off && !p.apps.is_empty() && f(p))
                .map(|p| p.name.clone())
        };
        let t = pick(self, &|p: &Profile| !exe.is_empty() && p.apps.iter().any(|a| a == exe && plays_for(&self.s, p, a)))
            .or_else(|| pick(self, &|p: &Profile| p.apps.iter().any(|a| self.snap.playing.contains(a) && plays_for(&self.s, p, a))));
        let t = match t {
            Some(t) => {
                self.followed = Some(t.clone());
                t
            }
            // nessuna app in uso: si torna al profilo che suona per tutto il PC, ma solo se
            // l'editor era lì perché seguiva un'app. Un profilo aperto a mano resta aperto
            None if self.followed.as_deref() == Some(self.selected.as_str()) => {
                self.followed = None;
                self.active.clone()
            }
            None => return None,
        };
        (t != self.selected).then_some(t)
    }

    pub fn evaluate(&mut self, force: bool) {
        let target = self.compute_target();
        let name = find_index(&self.s, Some(&target))
            .map(|i| self.s.profiles[i].name.clone())
            .unwrap_or_else(|| self.s.profiles[0].name.clone());
        let changed = name.to_lowercase() != self.active.to_lowercase();
        if force || changed {
            self.active = name;
            self.apply_now();
        }
        // col cambio automatico l'editor segue il profilo attivo, se non ci stai lavorando
        if changed && self.s.auto_switch && !self.window_focused {
            self.selected = self.active.clone();
        }
        // con l'EQ per app il profilo attivo non cambia mai (è quello di base): l'editor segue
        // l'app che stai usando
        if let Some(follow) = self.follow_target() {
            self.selected = follow;
            self.mark_changed();
        }
        if force || changed {
            self.mark_changed();
        }
    }

    // ---------- applicazione all'audio ----------

    fn apply_now(&mut self) {
        self.push_engine();
        self.apply_at = None;
        let Some(i) = find_index(&self.s, Some(&self.active)) else { return };
        let mut p = self.s.profiles[i].clone();
        // volume uguale: il preamp dipende anche dagli altri profili, che chi applica (Linux,
        // Mac) non vede. Gli arriva già deciso
        if self.s.equal_loudness && p.auto_preamp {
            p.preamp = profile_preamp(&p, &self.s);
            p.auto_preamp = false;
        }
        let bypass = self.s.bypass || self.compare || p.off;
        self.applier.apply(p, bypass);
    }

    /// volume uguale tra i profili (vedi `dsp::profile_preamp`)
    pub fn set_equal_loudness(&mut self, on: bool) {
        self.s.equal_loudness = on;
        self.apply_now();
        self.save(false);
        self.mark_changed();
    }

    fn apply_soon(&mut self) {
        if self.apply_at.is_some() {
            return;
        }
        self.apply_at = Some(Instant::now() + APPLY_SOON);
    }

    // ---------- azioni ----------

    pub fn select(&mut self, name: &str) {
        let Some(i) = find_index(&self.s, Some(name)) else { return };
        let real = self.s.profiles[i].name.clone();
        self.selected = real.clone();
        // un profilo di una famiglia (es. Gray Zone · PvE e · PvP): sceglierlo lo fa anche suonare
        // per le sue app, come «usa» o il tasto del profilo successivo. Si modifica quello che si sente
        let fam_apps: Vec<String> = self.s.profiles[i]
            .apps
            .iter()
            .filter(|a| family(&self.s, a).len() > 1 && self.s.chosen.get(*a) != Some(&real))
            .cloned()
            .collect();
        if !fam_apps.is_empty() {
            for a in fam_apps {
                self.s.chosen.insert(a, real.clone());
            }
            self.after_apps_changed();
        }
        if !self.s.auto_switch && self.s.manual_profile.as_ref() != Some(&real) {
            self.s.manual_profile = Some(real);
            self.evaluate(true);
            self.save(false);
        }
        self.mark_changed();
    }

    /// scelta dal menu dell'icona nell'area di notifica
    pub fn pick_from_tray(&mut self, name: &str) {
        let Some(i) = find_index(&self.s, Some(name)) else { return };
        let real = self.s.profiles[i].name.clone();
        if self.s.auto_switch {
            // il cambio automatico resta acceso: la scelta vale fino al prossimo cambio automatico
            let base = self.auto_target();
            self.picked_base = Some(base.clone());
            self.picked_profile = if real == base { None } else { Some(real.clone()) };
        } else {
            self.s.manual_profile = Some(real.clone());
            self.save(false);
        }
        self.selected = real;
        self.evaluate(true);
    }

    pub fn create(&mut self) -> String {
        let p = flat_profile(&unique_name(&self.s, t("Nuovo profilo")));
        let name = p.name.clone();
        self.s.profiles.push(p);
        self.select(&name);
        self.save(false);
        name
    }

    pub fn duplicate(&mut self, name: &str) {
        let Some(i) = find_index(&self.s, Some(name)) else { return };
        let base = self.s.profiles[i].clone();
        let mut label = format!("{} copia", base.name);
        label = label.chars().take(64).collect();
        let copy = clone_profile(&base, &unique_name(&self.s, &label));
        let copy_name = copy.name.clone();
        self.s.profiles.insert(i + 1, copy);
        self.select(&copy_name);
        self.save(false);
    }

    /// Profilo da un file .meq: nome libero (con " 2" se c'è già), mai sovrascritto niente.
    /// Le app già collegate a un altro profilo restano dove sono (restituite in `skipped`).
    pub fn import_profile(&mut self, p: &Profile) -> Option<ImportOutcome> {
        if self.s.profiles.len() >= limits::MAX_PROFILES {
            return None;
        }
        let used: Vec<String> = self
            .s
            .profiles
            .iter()
            .flat_map(|x| x.apps.iter().cloned())
            .collect();
        let apps: Vec<String> = p.apps.iter().filter(|a| !used.contains(a)).cloned().collect();
        let skipped: Vec<String> = p.apps.iter().filter(|a| used.contains(a)).cloned().collect();
        let mut np = clone_profile(p, &unique_name(&self.s, &p.name));
        np.apps = apps.clone();
        let name = np.name.clone();
        self.s.profiles.push(np);
        if !apps.is_empty() {
            self.push_engine();
            self.last_auto_target = None;
            self.watch_apps();
            self.evaluate(false);
        }
        self.select(&name);
        self.save(false);
        Some(ImportOutcome { name, skipped })
    }

    pub fn rename(&mut self, from: &str, to: &str) -> RenameOutcome {
        let Some(i) = find_index(&self.s, Some(from)) else { return RenameOutcome::Same };
        let old = self.s.profiles[i].name.clone();
        // i profili pronti restano come sono: sono lo spunto per i propri (si copiano)
        if to == old || self.s.profiles[i].preset {
            return RenameOutcome::Same;
        }
        if let Some(j) = find_index(&self.s, Some(to)) {
            if j != i {
                return RenameOutcome::Exists;
            }
        }
        self.s.profiles[i].name = to.to_string();
        if let Some(mut orig) = self.saved.remove(&old) {
            orig.name = to.to_string();
            self.saved.insert(to.to_string(), orig);
        }
        let swap = |v: &mut Option<String>| {
            if v.as_deref() == Some(old.as_str()) {
                *v = Some(to.to_string());
            }
        };
        if self.s.default_profile == old {
            self.s.default_profile = to.to_string();
        }
        swap(&mut self.s.manual_profile);
        swap(&mut self.s.base_profile);
        swap(&mut self.last_auto_target);
        swap(&mut self.picked_profile);
        swap(&mut self.picked_base);
        for v in self.s.chosen.values_mut() {
            if *v == old {
                *v = to.to_string();
            }
        }
        if self.selected == old {
            self.selected = to.to_string();
        }
        if self.active == old {
            self.active = to.to_string();
            self.apply_now();
        }
        self.push_engine();
        self.save(false);
        self.mark_changed();
        RenameOutcome::Ok
    }

    /// Il profilo predefinito non si elimina: vale per tutto l'audio senza un profilo dedicato.
    /// Nemmeno i profili pronti: restano sempre, come spunto (si copiano e si modifica la copia)
    /// il predefinito e i profili pronti: si usano così come sono (si duplicano per cambiarli)
    pub fn is_locked(&self, p: &Profile) -> bool {
        p.preset || p.name == self.s.default_profile
    }

    pub fn can_remove(&self, name: &str) -> bool {
        find_index(&self.s, Some(name)).is_some_and(|i| !self.is_locked(&self.s.profiles[i]) && self.s.profiles.len() > 1)
    }

    /// il preamp del profilo (glossario), 0 se il profilo non c'è
    pub fn preamp_of(&self, name: &str) -> f64 {
        find_index(&self.s, Some(name)).map_or(0.0, |i| profile_preamp(&self.s.profiles[i], &self.s))
    }

    /// Le regole di ogni profilo per l'interfaccia, nello stesso ordine di `s.profiles`
    /// (glossario: «Vista del profilo»). `per_app` è lo stato del motore appena letto.
    pub fn profile_views(&self, per_app: &PerAppState) -> Vec<ProfileView> {
        self.s
            .profiles
            .iter()
            .map(|p| {
                let enabled = !self.s.bypass && !p.off;
                ProfileView {
                    name: p.name.clone(),
                    locked: self.is_locked(p),
                    enabled,
                    playing: enabled
                        && (p.name == self.active || (per_app.supported && per_app.apps.iter().any(|a| a.channel == p.name))),
                    preamp: profile_preamp(p, &self.s),
                    can_remove: self.can_remove(&p.name),
                }
            })
            .collect()
    }

    pub fn remove(&mut self, name: &str) {
        let Some(i) = find_index(&self.s, Some(name)) else { return };
        let real = self.s.profiles[i].name.clone();
        if !self.can_remove(&real) {
            return;
        }
        let was_selected = real == self.selected;
        self.s.profiles.remove(i);
        self.saved.remove(&real);
        self.s.chosen.retain(|_, v| *v != real);
        if find_index(&self.s, self.s.manual_profile.as_deref()).is_none() {
            self.s.manual_profile = Some(self.s.default_profile.clone());
        }
        // era quello che suonava per tutto il PC: torna il predefinito
        if self.s.base_profile.as_deref() == Some(real.as_str()) {
            self.s.base_profile = None;
        }
        self.last_auto_target = None;
        if was_selected {
            self.selected = self.s.default_profile.clone();
        }
        self.watch_apps();
        self.push_engine();
        self.evaluate(true);
        self.save(false);
    }

    // ---------- modifiche, salvataggio e ripristino ----------

    pub fn dirty(&self) -> Vec<String> {
        self.saved.keys().cloned().collect()
    }

    /// quello che finisce su disco: i profili in prova vengono scritti nella versione salvata
    pub fn persistable(&self) -> Settings {
        if self.saved.is_empty() {
            return self.s.clone();
        }
        let mut out = self.s.clone();
        for p in out.profiles.iter_mut() {
            // dalla copia salvata solo l'EQ: app collegate e ON/OFF restano quelli di adesso
            if let Some(o) = self.saved.get(&p.name) {
                p.preamp = o.preamp;
                p.auto_preamp = o.auto_preamp;
                p.bands = o.bands.clone();
            }
        }
        out
    }

    fn same_eq(a: &Profile, b: &Profile) -> bool {
        a.auto_preamp == b.auto_preamp && a.preamp == b.preamp && a.bands == b.bands
    }

    pub fn edit(&mut self, name: &str, patch: EditPatch, final_edit: bool) {
        let Some(i) = find_index(&self.s, Some(name)) else { return };
        // il predefinito e i profili pronti si usano così come sono: per cambiarli si duplicano
        if self.s.profiles[i].preset || self.s.profiles[i].name == self.s.default_profile {
            return;
        }
        let pname = self.s.profiles[i].name.clone();
        let was_dirty = self.saved.contains_key(&pname);
        // il preamp (manuale o automatico) si salva subito, non resta "in prova" come le bande:
        // chi lo cambia lo pensa come un'impostazione, e senza "Salva" tornava com'era al riavvio
        let preamp_changed = patch.preamp.is_some() || patch.auto_preamp.is_some();
        if !was_dirty {
            let snapshot = clone_profile(&self.s.profiles[i], &pname);
            self.saved.insert(pname.clone(), snapshot);
        }
        {
            let p = &mut self.s.profiles[i];
            if let Some(b) = patch.bands {
                p.bands = b;
            }
            if let Some(ap) = patch.auto_preamp {
                p.auto_preamp = ap;
            }
            if let Some(pre) = patch.preamp {
                p.preamp = pre;
            }
        }
        if preamp_changed {
            let (pre, ap) = (self.s.profiles[i].preamp, self.s.profiles[i].auto_preamp);
            if let Some(orig) = self.saved.get_mut(&pname) {
                orig.preamp = pre;
                orig.auto_preamp = ap;
            }
        }
        // tornato esattamente com'era salvato: non c'è più niente da salvare
        if let Some(orig) = self.saved.get(&pname) {
            if Self::same_eq(&self.s.profiles[i], orig) {
                self.saved.remove(&pname);
            }
        }
        self.push_engine();
        if pname == self.active {
            if final_edit {
                self.apply_now();
            } else {
                self.apply_soon();
            }
        }
        if preamp_changed {
            self.save(final_edit);
        }
        if final_edit || was_dirty != self.saved.contains_key(&pname) {
            self.mark_changed();
        }
    }

    pub fn save_profile(&mut self, name: &str) {
        let Some(i) = find_index(&self.s, Some(name)) else { return };
        let pname = self.s.profiles[i].name.clone();
        if self.saved.remove(&pname).is_none() {
            return;
        }
        self.save(true);
        self.mark_changed();
    }

    pub fn revert_profile(&mut self, name: &str) {
        let Some(i) = find_index(&self.s, Some(name)) else { return };
        let pname = self.s.profiles[i].name.clone();
        let Some(orig) = self.saved.remove(&pname) else { return };
        {
            let p = &mut self.s.profiles[i];
            p.bands = orig.bands;
            p.preamp = orig.preamp;
            p.auto_preamp = orig.auto_preamp;
        }
        self.push_engine();
        if pname == self.active {
            self.apply_now();
        }
        self.mark_changed();
    }

    /// tutte le app che stanno suonando adesso (nomi dei file, in ordine)
    pub fn playing(&self) -> Vec<String> {
        self.snap.playing.iter().cloned().collect()
    }

    /// app che si possono ascoltare con l'analisi intelligente
    pub fn playing_apps(&self) -> Vec<String> {
        self.playing()
            .into_iter()
            .filter(|a| is_listenable_app(a))
            .collect()
    }

    /// Profilo proposto dall'analisi: nuovo, già salvato, collegato all'app ascoltata e mostrato nell'editor
    pub fn create_from_analysis(&mut self, name: &str, bands: Vec<Band>, exe: &str) -> String {
        let mut p = flat_profile(&unique_name(&self.s, name));
        p.bands = bands;
        let pname = p.name.clone();
        self.s.profiles.push(p);
        self.add_app(&pname, exe);
        self.select(&pname);
        self.save(true);
        pname
    }

    /// Collega un'app a un profilo; restituisce il profilo da cui è stata spostata (se c'era).
    /// Collega un'app a un profilo. Se era già collegata ad altri resta anche lì (la sua
    /// "famiglia", es. Gray Zone · PvE e · PvP), e da adesso suona con questo.
    pub fn add_app(&mut self, name: &str, exe: &str) {
        let Some(i) = find_index(&self.s, Some(name)) else { return };
        let p = &mut self.s.profiles[i];
        if !p.apps.iter().any(|a| a == exe) {
            p.apps.push(exe.to_string());
        }
        let pname = p.name.clone();
        self.s.chosen.insert(exe.to_string(), pname);
        self.after_apps_changed();
    }

    /// Sceglie con quale profilo della sua famiglia suona un'app
    pub fn choose_for_app(&mut self, exe: &str, name: &str) {
        let Some(p) = family(&self.s, exe).into_iter().find(|p| p.name.to_lowercase() == name.to_lowercase()) else { return };
        let n = p.name.clone();
        self.s.chosen.insert(exe.to_string(), n.clone());
        self.follow_family(exe, &n);
        self.after_apps_changed();
    }

    /// la finestra mostrava un profilo della stessa famiglia: passa a quello che ora suona, così
    /// curva e spettro sono quelli che senti
    fn follow_family(&mut self, exe: &str, now: &str) {
        if family(&self.s, exe).iter().any(|p| p.name == self.selected) {
            self.selected = now.to_string();
        }
    }

    /// Passa al profilo successivo della famiglia dell'app in primo piano (o, se in primo piano
    /// non c'è un'app con un profilo, di quella che sta suonando): restituisce il profilo nuovo.
    /// Niente se l'app ha un profilo solo
    pub fn cycle_foreground(&mut self) -> Option<String> {
        let fg = self.snap.foreground.clone().unwrap_or_default();
        let exe = if !fg.is_empty() && !family(&self.s, &fg).is_empty() {
            fg
        } else {
            self.snap.playing.iter().find(|a| family(&self.s, a).len() > 1)?.clone()
        };
        let fam: Vec<String> = family(&self.s, &exe).iter().map(|p| p.name.clone()).collect();
        if fam.len() < 2 {
            return None;
        }
        let cur = crate::model::app_profile(&self.s, &exe).map(|p| p.name.clone()).unwrap_or_default();
        let i = fam.iter().position(|n| *n == cur).unwrap_or(0);
        let next = fam[(i + 1) % fam.len()].clone();
        self.s.chosen.insert(exe.clone(), next.clone());
        self.follow_family(&exe, &next);
        self.after_apps_changed();
        Some(next)
    }

    pub fn remove_app(&mut self, name: &str, exe: &str) {
        let Some(i) = find_index(&self.s, Some(name)) else { return };
        self.s.profiles[i].apps.retain(|a| a != exe);
        // era quello scelto per l'app: torna il primo della famiglia che resta
        let pname = self.s.profiles[i].name.clone();
        if self.s.chosen.get(exe) == Some(&pname) {
            self.s.chosen.remove(exe);
        }
        self.after_apps_changed();
    }

    fn after_apps_changed(&mut self) {
        self.push_engine();
        self.last_auto_target = None;
        self.watch_apps();
        self.evaluate(false);
        self.save(false);
        self.mark_changed();
    }

    pub fn set_auto_switch(&mut self, on: bool) {
        self.s.auto_switch = on;
        if !on {
            self.s.manual_profile = Some(self.selected_profile().name.clone());
        }
        self.last_auto_target = None;
        self.picked_profile = None;
        self.picked_base = None;
        self.evaluate(true);
        if on {
            // mostra subito il profilo trovato
            self.selected = self.active.clone();
        }
        self.save(true);
        self.mark_changed();
    }

    /// ON/OFF di un solo profilo (gli altri non cambiano); si salva subito
    pub fn set_profile_on(&mut self, name: &str, on: bool) {
        let Some(i) = find_index(&self.s, Some(name)) else { return };
        if !self.s.profiles[i].off == on {
            return;
        }
        self.s.profiles[i].off = !on;
        self.apply_now();
        self.save(true);
        self.mark_changed();
    }

    /// Il profilo che suona per tutto il PC (le app senza un profilo loro): «usa» nel menu dei
    /// profili. Il predefinito (o un nome che non c'è) torna alla normalità
    pub fn set_base_profile(&mut self, name: &str) {
        let Some(i) = find_index(&self.s, Some(name)) else { return };
        let real = self.s.profiles[i].name.clone();
        // la finestra passa al profilo che ora suona: si vede e si modifica quello che si sente
        self.selected = real.clone();
        self.s.base_profile = (real != self.s.default_profile).then_some(real);
        self.push_engine();
        self.evaluate(true);
        self.save(false);
        self.mark_changed();
    }

    /// correzione delle cuffie importata da AutoEQ (None = tolta)
    pub fn set_headphones(&mut self, h: Option<crate::model::Headphones>) {
        self.s.headphones = h;
        self.push_engine();
        self.save(true);
        self.mark_changed();
    }

    pub fn set_headphones_on(&mut self, on: bool) {
        if let Some(h) = self.s.headphones.as_mut() {
            h.on = on;
            self.push_engine();
            self.save(true);
            self.mark_changed();
        }
    }

    /// bassi e acuti personali sopra la correzione delle cuffie (dB, ±3)
    pub fn set_headphones_tone(&mut self, bass: f64, treble: f64) {
        if let Some(h) = self.s.headphones.as_mut() {
            h.bass = crate::model::clean_tone(bass);
            h.treble = crate::model::clean_tone(treble);
            self.push_engine();
            self.save(true);
            self.mark_changed();
        }
    }

    pub fn set_crossfeed(&mut self, on: bool) {
        self.s.crossfeed = on;
        self.push_engine();
        self.save(false);
        self.mark_changed();
    }

    /// «Solo su questa uscita»: le cuffie valgono solo sull'uscita che suona adesso (`true`), o su
    /// tutte (`false`). Senza un'uscita conosciuta non cambia niente
    pub fn set_headphones_only_here(&mut self, on: bool) {
        let now = self
            .engine_status
            .as_ref()
            .filter(|st| !st.output_id.is_empty())
            .map(|st| crate::model::OutputRef { id: st.output_id.clone(), name: st.output.clone() });
        self.s.headphones_output = match (on, now) {
            (true, Some(o)) => Some(o),
            (true, None) => return,
            (false, _) => None,
        };
        self.push_engine();
        self.save(false);
        self.mark_changed();
    }

    /// confronto A/B: `true` finché tieni premuto il pulsante (o il tasto), poi torna il profilo.
    /// Come l'EQ spento, ma non si salva e non cambia l'interruttore
    pub fn set_compare(&mut self, on: bool) {
        if self.compare == on {
            return;
        }
        self.compare = on;
        self.evaluate(true);
        self.mark_changed();
    }

    pub fn set_bypass(&mut self, on: bool) {
        self.s.bypass = on;
        self.evaluate(true);
        self.save(true);
    }

    pub fn set_spectrum(&mut self, on: bool) {
        self.s.spectrum = on;
        self.save(false);
        self.mark_changed();
    }

    pub fn set_look(&mut self, light: bool, oled: bool, wave: &str) {
        self.s.light = light;
        self.s.oled = oled;
        self.s.wave = Some(wave.to_string());
        self.save(false);
        self.mark_changed();
    }

    pub fn dispose(&mut self) {
        self.push_at = None;
        // il motore riporta le app spostate all'uscita normale prima di chiudersi (va atteso)
        self.platform.monitor.dispose();
        // le modifiche in prova non salvate tornano alla versione salvata (il preamp è già salvato)
        let active = self.active.clone();
        if self.saved.contains_key(&active) {
            self.revert_profile(&active);
        }
        self.apply_at = None;
        self.applier.wait_idle(Duration::from_millis(1500));
        // poi il backend lascia l'audio senza filtri finché MinimalEQ non riparte
        self.applier.dispose();
        self.applier.wait_idle(Duration::from_millis(1500));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::{AppCatalog, BackendStatus};
    use crate::model::{sanitize_settings, DEFAULT_PROFILE_NAME};
    use crate::platform::*;
    use std::sync::Mutex;

    #[derive(Default)]
    struct FakeBackend {
        pub applied: Mutex<Vec<(String, bool)>>,
    }

    impl AudioBackend for FakeBackend {
        fn status(&self) -> BackendStatus {
            BackendStatus::unsupported()
        }
        fn apply(&self, p: &Profile, bypass: bool) -> Result<(), String> {
            self.applied.lock().unwrap().push((p.name.clone(), bypass));
            Ok(())
        }
        fn link(&self) -> bool {
            false
        }
        fn dispose(&self) {}
    }

    struct NoMonitor;
    impl AppMonitor for NoMonitor {
        fn start(&self, _cb: SnapshotCb) {}
        fn watch(&self, _apps: &[String]) {}
        fn dispose(&self) {}
    }

    struct NoAutostart;
    impl Autostart for NoAutostart {
        fn get(&self) -> bool {
            false
        }
        fn set(&self, _on: bool) -> Result<(), String> {
            Ok(())
        }
    }

    struct FakePerApp(Mutex<Option<EngineConfig>>);
    impl PerAppEngine for FakePerApp {
        fn configure(&self, cfg: &EngineConfig) {
            *self.0.lock().unwrap() = Some(cfg.clone());
        }
        fn on_status(&self, _cb: EngineStatusCb) {}
    }

    struct NoCatalog;
    impl AppCatalogSource for NoCatalog {
        fn list(&self) -> AppCatalog {
            AppCatalog { supported: false, apps: vec![], error: None }
        }
    }

    fn platform(per_app: Option<Arc<FakePerApp>>) -> Platform {
        Platform {
            backend: Arc::new(FakeBackend::default()),
            monitor: Arc::new(NoMonitor),
            autostart: Arc::new(NoAutostart),
            per_app: per_app.map(|p| p as Arc<dyn PerAppEngine>),
            setup: None,
            spectrum: None,
            analysis: None,
            catalog: Some(Arc::new(NoCatalog)),
            app_filters: vec![],
            app_hint: "file .exe".into(),
        }
    }

    fn engine_with(raw: serde_json::Value) -> Engine {
        Engine::new(sanitize_settings(Some(&raw)), platform(None), None)
    }

    #[test]
    fn il_cambio_automatico_segue_lapp_in_primo_piano() {
        let mut e = engine_with(serde_json::json!({
            "Profiles": [{ "Name": "Predefinito" }, { "Name": "Gioco", "Apps": ["cs2.exe"] }],
            "DefaultProfile": "Predefinito",
            "AutoSwitch": true,
        }));
        e.start();
        assert_eq!(e.active, "Predefinito");

        let mut snap = AppSnapshot { foreground: Some("cs2.exe".into()), ..Default::default() };
        snap.running.insert("cs2.exe".into());
        e.on_snapshot(snap);
        assert_eq!(e.active, "Gioco");

        // chiuso il gioco si torna al predefinito
        e.on_snapshot(AppSnapshot::default());
        assert_eq!(e.active, "Predefinito");
    }

    #[test]
    fn unapp_che_suona_vince_sul_desktop() {
        let mut e = engine_with(serde_json::json!({
            "Profiles": [{ "Name": "Predefinito" }, { "Name": "Musica", "Apps": ["spotify.exe"] }],
            "DefaultProfile": "Predefinito",
        }));
        e.start();
        let mut snap = AppSnapshot { foreground: Some("".into()), ..Default::default() };
        snap.playing.insert("spotify.exe".into());
        snap.running.insert("spotify.exe".into());
        e.on_snapshot(snap);
        assert_eq!(e.active, "Musica");
    }

    /// Con l'EQ per app l'audio non cambia profilo (ogni app ha il suo canale), ma l'editor deve
    /// mostrare l'app che stai usando: chiuso Spotify, se Edge è ancora aperto si passa al suo.
    #[test]
    fn con_leq_per_app_leditor_mostra_quello_che_suona() {
        let per_app = Arc::new(FakePerApp(Mutex::new(None)));
        let raw = serde_json::json!({
            "Profiles": [
                { "Name": "Predefinito" },
                { "Name": "Musica", "Apps": ["spotify.exe"] },
                { "Name": "Video", "Apps": ["msedge.exe"] },
            ],
            "DefaultProfile": "Predefinito",
            "AutoSwitch": true,
        });
        let mut e = Engine::new(sanitize_settings(Some(&raw)), platform(Some(per_app)), None);
        e.start();

        let mut snap = AppSnapshot { foreground: Some("spotify.exe".into()), ..Default::default() };
        snap.running.insert("spotify.exe".into());
        snap.running.insert("msedge.exe".into());
        e.on_snapshot(snap);
        // l'audio resta sul profilo di base: l'EQ per app non "cambia profilo"
        assert_eq!(e.active, "Predefinito");
        assert_eq!(e.selected, "Musica");

        // Spotify chiuso, Edge aperto ma muto: Edge non suona, si torna al profilo che si sente
        let mut snap = AppSnapshot::default();
        snap.running.insert("msedge.exe".into());
        e.on_snapshot(snap);
        assert_eq!(e.active, "Predefinito");
        assert_eq!(e.selected, "Predefinito");

        // Edge comincia a suonare: l'editor passa al suo profilo
        let mut snap = AppSnapshot::default();
        snap.running.insert("msedge.exe".into());
        snap.playing.insert("msedge.exe".into());
        e.on_snapshot(snap);
        assert_eq!(e.selected, "Video");

        // niente app con un profilo: torna al profilo che suona per tutto il PC
        e.on_snapshot(AppSnapshot::default());
        assert_eq!(e.selected, "Predefinito");

        // un profilo aperto a mano resta aperto anche senza app
        e.selected = "Musica".into();
        e.on_snapshot(AppSnapshot::default());
        assert_eq!(e.selected, "Musica");

        // Edge in primo piano col profilo spento: non suona, si mostra quello che si sente
        e.selected = "Predefinito".into();
        e.set_profile_on("Video", false);
        let mut snap = AppSnapshot { foreground: Some("msedge.exe".into()), ..Default::default() };
        snap.running.insert("msedge.exe".into());
        snap.playing.insert("msedge.exe".into());
        e.on_snapshot(snap);
        assert_eq!(e.selected, "Predefinito");
    }

    /// mentre lavori nella finestra l'editor non si muove da solo
    #[test]
    fn con_la_finestra_in_primo_piano_leditor_non_salta() {
        let per_app = Arc::new(FakePerApp(Mutex::new(None)));
        let raw = serde_json::json!({
            "Profiles": [{ "Name": "Predefinito" }, { "Name": "Musica", "Apps": ["spotify.exe"] }],
            "DefaultProfile": "Predefinito",
            "AutoSwitch": true,
        });
        let mut e = Engine::new(sanitize_settings(Some(&raw)), platform(Some(per_app)), None);
        e.start();
        e.window_focused = true;
        let mut snap = AppSnapshot { foreground: Some("spotify.exe".into()), ..Default::default() };
        snap.running.insert("spotify.exe".into());
        e.on_snapshot(snap);
        assert_eq!(e.selected, "Predefinito");
    }

    #[test]
    fn senza_cambio_automatico_resta_il_profilo_scelto() {
        let mut e = engine_with(serde_json::json!({
            "Profiles": [{ "Name": "Predefinito" }, { "Name": "Gioco", "Apps": ["cs2.exe"] }],
            "DefaultProfile": "Predefinito",
            "AutoSwitch": false,
        }));
        e.start();
        e.select("Gioco");
        assert_eq!(e.active, "Gioco");
        let snap = AppSnapshot { foreground: Some("altro.exe".into()), ..Default::default() };
        e.on_snapshot(snap);
        assert_eq!(e.active, "Gioco");
    }

    #[test]
    fn salva_e_annulla_le_modifiche_in_prova() {
        let mut e = engine_with(serde_json::json!({ "Profiles": [{ "Name": "Predefinito" }, { "Name": "Mio" }] }));
        e.start();
        let mut bands = e.s.profiles[1].bands.clone();
        bands[0].gain = 5.0;
        e.edit("Mio", EditPatch { bands: Some(bands), ..Default::default() }, true);
        assert_eq!(e.dirty(), vec!["Mio".to_string()]);
        // su disco va ancora la versione salvata (piatta)
        assert_eq!(e.persistable().profiles[1].bands[0].gain, 0.0);
        e.revert_profile("Mio");
        assert!(e.dirty().is_empty());
        assert_eq!(e.s.profiles[1].bands[0].gain, 0.0);
    }

    #[test]
    fn il_preamp_si_salva_da_solo() {
        let mut e = engine_with(serde_json::json!({ "Profiles": [{ "Name": "Predefinito" }, { "Name": "Mio" }] }));
        e.start();
        e.edit("Mio", EditPatch { auto_preamp: Some(false), preamp: Some(-4.0), ..Default::default() }, true);
        // niente "non salvato": su disco c'è già il preamp nuovo
        assert!(e.dirty().is_empty());
        assert_eq!(e.persistable().profiles[1].preamp, -4.0);
        assert!(!e.persistable().profiles[1].auto_preamp);
        // con le bande in prova: le bande restano in prova, il preamp no (e annullare non lo tocca)
        let mut bands = e.s.profiles[1].bands.clone();
        bands[0].gain = 5.0;
        e.edit("Mio", EditPatch { bands: Some(bands), ..Default::default() }, true);
        e.edit("Mio", EditPatch { preamp: Some(2.0), ..Default::default() }, true);
        assert_eq!(e.dirty(), vec!["Mio".to_string()]);
        assert_eq!(e.persistable().profiles[1].preamp, 2.0);
        assert_eq!(e.persistable().profiles[1].bands[0].gain, 0.0);
        e.revert_profile("Mio");
        assert!(e.dirty().is_empty());
        assert_eq!(e.s.profiles[1].preamp, 2.0);
        assert_eq!(e.s.profiles[1].bands[0].gain, 0.0);
        // e all'uscita resta
        e.edit("Mio", EditPatch { preamp: Some(1.5), ..Default::default() }, true);
        e.dispose();
        assert_eq!(e.persistable().profiles[1].preamp, 1.5);
    }

    #[test]
    fn salvare_fissa_le_modifiche() {
        let mut e = engine_with(serde_json::json!({ "Profiles": [{ "Name": "Predefinito" }, { "Name": "Mio" }] }));
        e.start();
        let mut bands = e.s.profiles[1].bands.clone();
        bands[3].gain = -2.5;
        e.edit("Mio", EditPatch { bands: Some(bands), ..Default::default() }, true);
        e.save_profile("Mio");
        assert!(e.dirty().is_empty());
        assert_eq!(e.persistable().profiles[1].bands[3].gain, -2.5);
    }

    #[test]
    fn tornare_al_valore_salvato_non_lascia_modifiche_in_sospeso() {
        let mut e = engine_with(serde_json::json!({ "Profiles": [{ "Name": "Predefinito" }, { "Name": "Mio" }] }));
        e.start();
        let orig = e.s.profiles[1].bands.clone();
        let mut bands = orig.clone();
        bands[0].gain = 3.0;
        e.edit("Mio", EditPatch { bands: Some(bands), ..Default::default() }, false);
        assert_eq!(e.dirty().len(), 1);
        e.edit("Mio", EditPatch { bands: Some(orig), ..Default::default() }, true);
        assert!(e.dirty().is_empty());
    }

    #[test]
    fn il_predefinito_non_si_elimina() {
        let mut e = engine_with(serde_json::json!({
            "Profiles": [{ "Name": "Predefinito" }, { "Name": "Altro" }],
            "DefaultProfile": "Predefinito",
        }));
        assert!(!e.can_remove("Predefinito"));
        assert!(e.can_remove("Altro"));
        e.remove("Predefinito");
        assert_eq!(e.s.profiles.len(), 2);
        e.remove("Altro");
        assert_eq!(e.s.profiles.len(), 1);
    }

    /// ogni azione riuscita segna il motore come cambiato: il ticker manderà lo stato
    #[test]
    fn ogni_azione_avvisa_l_interfaccia() {
        use crate::action::{Action, Reply};
        let mut e = engine_with(serde_json::json!({ "Profiles": [{ "Name": "Predefinito" }, { "Name": "Mio" }] }));
        e.start();
        e.take_changed();
        assert_eq!(e.dispatch(Action::SetTips { on: false }), Ok(Reply::Done));
        assert!(e.take_changed());
        // anche le azioni che cambiano solo cosa si vede (il profilo mostrato)
        assert_eq!(e.dispatch(Action::Select { name: "Mio".into() }), Ok(Reply::Done));
        assert!(e.take_changed());
        let r = e.dispatch(Action::Create);
        assert!(matches!(r, Ok(Reply::Name(ref n)) if n.as_str() != "Mio"));
        assert!(e.take_changed());
    }

    /// la validazione sta nel motore: un'azione rifiutata non cambia niente e non avvisa
    #[test]
    fn le_azioni_non_valide_si_rifiutano() {
        use crate::action::Action;
        let mut e = engine_with(serde_json::json!({ "Profiles": [{ "Name": "Predefinito" }, { "Name": "Mio" }] }));
        e.start();
        e.take_changed();
        // solo un'app che il motore segnala fissata sull'uscita
        assert!(e.dispatch(Action::UnpinApp { app: "spotify.exe".into() }).is_err());
        // solo un'uscita collegata adesso
        assert!(e.dispatch(Action::SetOutput { id: "nessuna".into() }).is_err());
        assert!(e.dispatch(Action::SetLook { theme: crate::action::Theme::Dark, wave: "Fucsia".into() }).is_err());
        let bad = serde_json::json!([{ "Freq": "tanti" }]);
        let patch = crate::api::EditPatchRaw { bands: Some(bad), ..Default::default() };
        assert!(e.dispatch(Action::Edit { name: "Mio".into(), patch, final_edit: true }).is_err());
        assert!(e.dispatch(Action::Select { name: "x".repeat(301) }).is_err());
        assert!(!e.take_changed());
        assert!(e.s.tips);
    }

    /// la modifica restituisce il preamp del profilo ricalcolato dal motore
    #[test]
    fn la_modifica_restituisce_il_preamp_del_profilo() {
        use crate::action::{Action, Reply};
        let mut e = engine_with(serde_json::json!({ "Profiles": [{ "Name": "Predefinito" }, { "Name": "Mio" }] }));
        e.start();
        let mut bands = e.s.profiles[1].bands.clone();
        bands[5].gain = 4.0;
        let patch = crate::api::EditPatchRaw { bands: Some(serde_json::to_value(&bands).unwrap()), ..Default::default() };
        let r = e.dispatch(Action::Edit { name: "Mio".into(), patch, final_edit: false });
        assert_eq!(r, Ok(Reply::Preamp(e.preamp_of("Mio"))));
        assert!(e.preamp_of("Mio") < -3.9);
        // trascinando ancora (già "da salvare") lo stato completo non riparte a ogni movimento
        e.take_changed();
        bands[5].gain = 5.0;
        let patch = crate::api::EditPatchRaw { bands: Some(serde_json::to_value(&bands).unwrap()), ..Default::default() };
        assert!(e.dispatch(Action::Edit { name: "Mio".into(), patch, final_edit: false }).is_ok());
        assert!(!e.take_changed());
    }

    /// la vista del profilo: le regole che l'interfaccia mostra senza ricalcolarle
    #[test]
    fn la_vista_dei_profili_porta_le_regole_gia_calcolate() {
        let mut e = engine_with(serde_json::json!({
            "Profiles": [
                { "Name": "Predefinito" },
                { "Name": "Pronto", "Preset": true },
                { "Name": "Mio", "AutoPreamp": false, "Preamp": -3.5 },
                { "Name": "Spento", "Off": true },
            ],
            "DefaultProfile": "Predefinito",
        }));
        e.start();
        let v = e.profile_views(&e.per_app());
        let names: Vec<&str> = v.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["Predefinito", "Pronto", "Mio", "Spento"]);
        assert_eq!(v.iter().map(|p| p.locked).collect::<Vec<_>>(), [true, true, false, false]);
        assert_eq!(v.iter().map(|p| p.can_remove).collect::<Vec<_>>(), [false, false, true, true]);
        assert_eq!(v.iter().map(|p| p.enabled).collect::<Vec<_>>(), [true, true, true, false]);
        // suona quello attivo, e solo se è acceso
        assert_eq!(v.iter().map(|p| p.playing).collect::<Vec<_>>(), [true, false, false, false]);
        assert_eq!(v[2].preamp, -3.5);
        // EQ in pausa: nessuno è acceso né suona
        e.set_bypass(true);
        let v = e.profile_views(&e.per_app());
        assert!(v.iter().all(|p| !p.enabled && !p.playing));
    }

    #[test]
    fn unapp_collegata_a_un_altro_profilo_resta_anche_nel_primo() {
        let mut e = engine_with(serde_json::json!({
            "Profiles": [{ "Name": "Predefinito" }, { "Name": "A", "Apps": ["x.exe"] }, { "Name": "B" }],
        }));
        e.add_app("B", "x.exe");
        assert_eq!(e.s.profiles[1].apps, vec!["x.exe"]);
        assert_eq!(e.s.profiles[2].apps, vec!["x.exe"]);
        // suona con l'ultimo a cui l'hai collegata
        assert_eq!(crate::model::app_profile(&e.s, "x.exe").map(|p| p.name.as_str()), Some("B"));
        // tolta da B torna su A
        e.remove_app("B", "x.exe");
        assert_eq!(crate::model::app_profile(&e.s, "x.exe").map(|p| p.name.as_str()), Some("A"));
    }

    #[test]
    fn rinominare_aggiorna_ogni_riferimento() {
        let mut e = engine_with(serde_json::json!({
            "Profiles": [{ "Name": "Predefinito" }, { "Name": "Vecchio" }],
            "DefaultProfile": "Vecchio",
            "AutoSwitch": false,
            "ManualProfile": "Vecchio",
        }));
        e.start();
        assert_eq!(e.rename("Vecchio", "Nuovo"), RenameOutcome::Ok);
        assert_eq!(e.s.default_profile, "Nuovo");
        assert_eq!(e.s.manual_profile.as_deref(), Some("Nuovo"));
        assert_eq!(e.active, "Nuovo");
        assert_eq!(e.rename("Nuovo", "Predefinito"), RenameOutcome::Exists);
    }

    #[test]
    fn i_canali_annullano_leq_del_profilo_di_base() {
        let per_app = Arc::new(FakePerApp(Mutex::new(None)));
        let raw = serde_json::json!({
            "Profiles": [
                { "Name": "Predefinito", "Bands": [{ "Freq": 1000, "Gain": 3, "Q": 1 }] },
                { "Name": "Gioco", "Apps": ["cs2.exe"], "Bands": [{ "Freq": 100, "Gain": 2, "Q": 1 }] },
            ],
            "DefaultProfile": "Predefinito",
        });
        let mut e = Engine::new(
            sanitize_settings(Some(&raw)),
            platform(Some(Arc::clone(&per_app))),
            None,
        );
        e.start();
        let cfg = e.engine_config();
        assert!(cfg.on, "motore di prova senza EQ per app");
        assert!(cfg.on);
        assert_eq!(cfg.channels.len(), 1);
        let f = &cfg.channels[0].filters;
        // il filtro del canale, poi l'inverso del profilo di base
        assert_eq!((f[0].freq, f[0].gain, f[0].q), (100.0, 2.0, 1.0));
        assert_eq!((f[1].freq, f[1].gain, f[1].q), (1000.0, -3.0, 1.0));
    }

    fn status_with_volume(db: Option<f64>) -> EngineStatus {
        EngineStatus {
            devices: Vec::new(),
            running: true,
            latency_ms: None,
            error: None,
            apps: Vec::new(),
            skipped: Vec::new(),
            mode: crate::api::EngineMode::Exclusive,
            output: "DAC".into(),
            output_id: "dac".into(),
            chosen_id: String::new(),
            chosen_name: String::new(),
            format: String::new(),
            hw_volume: true,
            volume_db: db,
            fallback: None,
            pinned: Vec::new(),
            pinned_own: Vec::new(),
        }
    }

    /// Loudness: compensa per il più alto tra il volume di Windows e il "di solito ascolto";
    /// due mensole sul suono finale e il volume giù quanto basta per non distorcere
    #[test]
    fn il_loudness_segue_il_volume_e_il_cursore() {
        use crate::model::FilterKind;
        let per_app = Arc::new(FakePerApp(Mutex::new(None)));
        let raw = serde_json::json!({
            "Profiles": [{ "Name": "Predefinito" }],
            "DefaultProfile": "Predefinito",
            "Loudness": true,
            "LoudnessLevel": 10,
        });
        let mut e = Engine::new(sanitize_settings(Some(&raw)), platform(Some(Arc::clone(&per_app))), None);
        e.start();
        // Windows al massimo (come tieni tu): vale il cursore, 10 dB
        e.on_engine_status(status_with_volume(Some(0.0)));
        assert_eq!(e.loudness_atten(), 10.0);
        let base = e.engine_config().base.expect("il loudness vale anche col profilo piatto");
        assert!(base.filters.iter().any(|b| b.kind == FilterKind::LowShelf && b.gain > 3.0), "{base:?}");
        assert!(base.gain < -3.0, "il volume scende quanto alzano i bassi: {}", base.gain);
        // Windows 25 dB giù: vale lui, più bassi
        e.on_engine_status(status_with_volume(Some(-25.0)));
        assert_eq!(e.loudness_atten(), 25.0);
        let more = e.engine_config().base.unwrap();
        let bass = |b: &crate::platform::EngineBase| b.filters.iter().find(|x| x.kind == FilterKind::LowShelf).unwrap().gain;
        assert!(bass(&more) > bass(&base));
        // spento: il profilo di base (piatto) torna senza filtri e senza volume giù
        e.set_loudness(false, 10.0);
        assert_eq!(e.loudness_atten(), 0.0);
        let off = e.engine_config().base.unwrap();
        assert!(off.filters.is_empty() && off.gain == 0.0, "{off:?}");
    }

    /// Nel profilo di base, una mensola si annulla per le app con un profilo proprio; un
    /// passa-alto no: toglie davvero i bassi, e vale anche per loro. I filtri del profilo dell'app
    /// arrivano col loro tipo
    #[test]
    fn il_passa_alto_del_profilo_di_base_vale_per_tutti() {
        use crate::model::FilterKind;
        let per_app = Arc::new(FakePerApp(Mutex::new(None)));
        let raw = serde_json::json!({
            "Profiles": [
                { "Name": "Predefinito", "Bands": [
                    { "Freq": 30, "Gain": 0, "Q": 0.71, "Type": "highpass" },
                    { "Freq": 8000, "Gain": 4, "Q": 0.71, "Type": "highshelf" },
                ] },
                { "Name": "Film", "Apps": ["vlc.exe"], "Bands": [{ "Freq": 100, "Gain": 3, "Q": 0.71, "Type": "lowshelf" }] },
            ],
            "DefaultProfile": "Predefinito",
        });
        let mut e = Engine::new(sanitize_settings(Some(&raw)), platform(Some(Arc::clone(&per_app))), None);
        e.start();
        let cfg = e.engine_config();
        assert!(cfg.on, "motore di prova senza EQ per app");
        let base = cfg.base.unwrap();
        assert_eq!(base.filters.len(), 2, "il passa-alto senza guadagno è un filtro vero");
        let f = &cfg.channels[0].filters;
        assert_eq!(f.len(), 2, "{f:?}");
        assert_eq!((f[0].kind, f[0].gain), (FilterKind::LowShelf, 3.0));
        // la mensola del profilo di base si annulla, il passa-alto no
        assert_eq!((f[1].kind, f[1].gain), (FilterKind::HighShelf, -4.0));
        assert!(f.iter().all(|x| x.kind != FilterKind::HighPass));
    }

    /// l'EQ per app non si accende: c'è un motore, quindi c'è
    #[test]
    fn leq_per_app_e_attivo_senza_impostazioni() {
        let per_app = Arc::new(FakePerApp(Mutex::new(None)));
        let raw = serde_json::json!({
            "Profiles": [{ "Name": "Predefinito" }],
            "DefaultProfile": "Predefinito",
        });
        let e = Engine::new(sanitize_settings(Some(&raw)), platform(Some(per_app)), None);
        assert!(e.per_app_on());
        // senza motore (Linux, Mac) resta spento: non c'è come farlo
        let e2 = Engine::new(sanitize_settings(Some(&raw)), platform(None), None);
        assert!(!e2.per_app_on());
    }

    #[test]
    fn con_leq_per_app_il_profilo_di_base_copre_tutto() {
        let per_app = Arc::new(FakePerApp(Mutex::new(None)));
        let raw = serde_json::json!({
            "Profiles": [{ "Name": "Predefinito" }, { "Name": "Gioco", "Apps": ["cs2.exe"] }],
            "DefaultProfile": "Predefinito",
            "AutoSwitch": true,
        });
        let mut e = Engine::new(sanitize_settings(Some(&raw)), platform(Some(per_app)), None);
        e.start();
        let mut snap = AppSnapshot { foreground: Some("cs2.exe".into()), ..Default::default() };
        snap.running.insert("cs2.exe".into());
        e.on_snapshot(snap);
        assert_eq!(e.active, DEFAULT_PROFILE_NAME);
    }

    #[test]
    fn bypass_spegne_tutto() {
        let mut e = engine_with(serde_json::json!({ "Profiles": [{ "Name": "Predefinito" }] }));
        e.start();
        e.set_bypass(true);
        assert_eq!(e.status_text(), "EQ spento: senti l'audio originale");
    }

    /// confronto A/B: finché è premuto niente EQ (né base né canali), poi torna tutto; non tocca
    /// l'interruttore salvato
    #[test]
    fn il_confronto_fa_sentire_l_originale_e_poi_torna() {
        let mut e = engine_with(serde_json::json!({ "Profiles": [
            { "Name": "Predefinito", "Bands": [{ "Freq": 1000.0, "Gain": 3.0, "Q": 1.0 }] },
            { "Name": "Gioco", "Apps": ["cs2.exe"], "Bands": [{ "Freq": 100.0, "Gain": 4.0, "Q": 1.0 }] },
        ]}));
        e.start();
        let prima = e.engine_config();
        e.set_compare(true);
        let ab = e.engine_config();
        assert!(ab.base.is_none());
        assert!(ab.channels.iter().all(|c| c.filters.is_empty() && c.gain == 0.0));
        assert!(e.status_text().starts_with("Confronto"));
        assert!(!e.s.bypass);
        e.set_compare(false);
        let dopo = e.engine_config();
        assert_eq!(dopo.base.is_some(), prima.base.is_some());
        assert_eq!(dopo.channels.len(), prima.channels.len());
    }

    /// scegliere a mano un profilo della famiglia lo fa suonare per la sua app (come F7 o «usa»)
    #[test]
    fn scegliere_un_profilo_della_famiglia_lo_fa_suonare() {
        let mut e = engine_with(serde_json::json!({ "Profiles": [
            { "Name": "Predefinito" },
            { "Name": "PvE", "Apps": ["gzw.exe"] },
            { "Name": "PvP", "Apps": ["gzw.exe"] },
            { "Name": "Musica", "Apps": ["spotify.exe"] },
        ]}));
        e.start();
        assert_eq!(crate::model::app_profile(&e.s, "gzw.exe").map(|p| p.name.as_str()), Some("PvE"));
        e.select("PvP");
        assert_eq!(crate::model::app_profile(&e.s, "gzw.exe").map(|p| p.name.as_str()), Some("PvP"));
        // e il contrario: «usa» su PvE mentre la finestra mostra PvP, la finestra lo segue
        e.choose_for_app("gzw.exe", "PvE");
        assert_eq!(e.selected, "PvE");
        // un profilo senza famiglia non tocca le scelte
        e.select("Musica");
        assert_eq!(crate::model::app_profile(&e.s, "gzw.exe").map(|p| p.name.as_str()), Some("PvE"));
        assert!(!e.s.chosen.contains_key("spotify.exe"));
    }

    /// la correzione delle cuffie vale per tutto il suono (nel profilo di base), anche col
    /// predefinito piatto; spenta o in confronto A/B non c'è
    #[test]
    fn la_correzione_delle_cuffie_sta_sotto_tutto() {
        let per_app = Arc::new(FakePerApp(Mutex::new(None)));
        let raw = serde_json::json!({ "Profiles": [{ "Name": "Predefinito" }, { "Name": "Gioco", "Apps": ["cs2.exe"] }] });
        let mut e = Engine::new(sanitize_settings(Some(&raw)), platform(Some(per_app)), None);
        e.start();
        let hp = crate::model::Headphones::new(
            "HD 650".into(),
            vec![crate::model::Band { freq: 100.0, gain: 4.0, q: 0.7, kind: crate::model::FilterKind::LowShelf }],
        );
        e.set_headphones(Some(hp));
        let cfg = e.engine_config();
        assert!(cfg.on, "motore di prova senza EQ per app");
        if cfg.on {
            let b = cfg.base.expect("correzione nel profilo di base");
            assert!(b.filters.iter().any(|f| f.freq == 100.0 && f.gain == 4.0));
            assert!(b.gain <= -3.9, "preamp {}", b.gain);
            e.set_headphones_on(false);
            assert!(e.engine_config().base.map(|b| b.filters.iter().all(|f| f.freq != 100.0)).unwrap_or(true));
            e.set_headphones_on(true);
            // il gusto personale: due mensole in più, entro ±3 dB
            e.set_headphones_tone(9.0, -1.2);
            let b = e.engine_config().base.expect("correzione nel profilo di base");
            assert!(b.filters.iter().any(|f| f.freq == 105.0 && f.gain == 3.0 && f.kind == crate::model::FilterKind::LowShelf));
            assert!(b.filters.iter().any(|f| f.freq == 10000.0 && f.gain == -1.0 && f.kind == crate::model::FilterKind::HighShelf));
            e.set_headphones_tone(0.0, 0.0);
            assert!(e.engine_config().base.expect("correzione").filters.iter().all(|f| f.freq != 105.0 && f.freq != 10000.0));
            e.set_compare(true);
            assert!(e.engine_config().base.is_none());
        }
        assert!(e.s.headphones.is_some());
    }

    /// «Solo su questa uscita»: correzione e crossfeed valgono sul DAC delle cuffie e si spengono
    /// da soli quando suona il monitor; tolta la scelta, valgono ovunque
    #[test]
    fn le_cuffie_valgono_solo_sulla_loro_uscita() {
        let per_app = Arc::new(FakePerApp(Mutex::new(None)));
        let raw = serde_json::json!({ "Profiles": [{ "Name": "Predefinito" }, { "Name": "Gioco", "Apps": ["cs2.exe"] }] });
        let mut e = Engine::new(sanitize_settings(Some(&raw)), platform(Some(per_app)), None);
        e.start();
        if !e.engine_config().on {
            return;
        }
        e.set_headphones(Some(crate::model::Headphones::new(
            "TYGR".into(),
            vec![crate::model::Band { freq: 100.0, gain: 4.0, q: 0.7, kind: crate::model::FilterKind::LowShelf }],
        )));
        e.set_crossfeed(true);
        let has_hp = |e: &Engine| e.engine_config().base.is_some_and(|b| b.filters.iter().any(|f| f.freq == 100.0));
        let xfeed = |e: &Engine| e.engine_config().base.is_some_and(|b| b.crossfeed);
        // senza un'uscita conosciuta non si può legare: resta su tutte
        e.set_headphones_only_here(true);
        assert!(e.s.headphones_output.is_none());
        e.on_engine_status(status_with_volume(Some(0.0))); // suona il DAC
        e.set_headphones_only_here(true);
        assert_eq!(e.s.headphones_output.as_ref().map(|o| (o.id.as_str(), o.name.as_str())), Some(("dac", "DAC")));
        assert!(has_hp(&e) && xfeed(&e));
        // ora suona il monitor: niente correzione né crossfeed
        let mut lg = status_with_volume(Some(0.0));
        lg.output = "LG ULTRAWIDE".into();
        lg.output_id = "lg".into();
        e.on_engine_status(lg);
        assert!(!has_hp(&e) && !xfeed(&e));
        // di nuovo il DAC: tornano
        e.on_engine_status(status_with_volume(Some(0.0)));
        assert!(has_hp(&e) && xfeed(&e));
        // su tutte le uscite
        e.set_headphones_only_here(false);
        assert!(e.s.headphones_output.is_none());
        // si salva e si rilegge
        e.set_headphones_only_here(true);
        let back = sanitize_settings(Some(&serde_json::to_value(e.persistable()).unwrap()));
        assert!(back.crossfeed);
        assert_eq!(back.headphones_output, e.s.headphones_output);
    }

    /// un profilo senza app si usa per tutto il PC al posto del predefinito; le app con un
    /// profilo loro restano col loro; eliminandolo torna il predefinito
    #[test]
    fn un_profilo_senza_app_si_usa_per_tutto() {
        let per_app = Arc::new(FakePerApp(Mutex::new(None)));
        let raw = serde_json::json!({ "Profiles": [
            { "Name": "Predefinito" },
            { "Name": "Serata film", "Bands": [{ "Freq": 60.0, "Gain": 4.0, "Q": 1.0 }] },
            { "Name": "Spotify", "Apps": ["spotify.exe"] },
        ]});
        let mut e = Engine::new(sanitize_settings(Some(&raw)), platform(Some(per_app)), None);
        e.start();
        assert_eq!(e.active, "Predefinito");
        e.set_base_profile("Serata film");
        assert_eq!(e.active, "Serata film");
        assert_eq!(e.selected, "Serata film");
        assert_eq!(e.s.base_profile.as_deref(), Some("Serata film"));
        let cfg = e.engine_config();
        assert!(cfg.base.map(|b| b.filters.iter().any(|f| f.freq == 60.0)).unwrap_or(false));
        assert!(cfg.channels.iter().any(|c| c.name == "Spotify"));
        e.rename("Serata film", "Cinema");
        assert_eq!(e.s.base_profile.as_deref(), Some("Cinema"));
        e.remove("Cinema");
        assert_eq!(e.active, "Predefinito");
        assert!(e.s.base_profile.is_none());
        e.set_base_profile("Predefinito");
        assert!(e.s.base_profile.is_none());
    }

    /// i profili pronti arrivano una volta sola, senza toccare un profilo con lo stesso nome
    #[test]
    fn i_profili_pronti_arrivano_una_volta_sola() {
        let mut e = engine_with(serde_json::json!({ "Profiles": [{ "Name": "Predefinito" }, { "Name": "Cinema", "Apps": ["vlc.exe"] }] }));
        e.start();
        e.add_presets();
        let n = e.s.profiles.len();
        assert_eq!(n, 2 + 6);
        assert!(e.s.presets_added);
        // il «Cinema» dell'utente resta suo
        let c = crate::model::find_profile(&e.s, Some("Cinema")).unwrap();
        assert!(!c.preset && c.apps == vec!["vlc.exe".to_string()]);
        // la loro curva non si modifica
        let before = crate::model::find_profile(&e.s, Some("Notturno")).unwrap().bands.clone();
        e.edit("Notturno", EditPatch { bands: Some(crate::model::flat_profile("x").bands), ..Default::default() }, true);
        assert_eq!(crate::model::find_profile(&e.s, Some("Notturno")).unwrap().bands, before);
        // e nemmeno quella del predefinito
        let def = e.s.profiles[0].bands.clone();
        e.edit("Predefinito", EditPatch { bands: Some(crate::model::preset_by_key("Bassi pieni").unwrap().bands), ..Default::default() }, true);
        assert_eq!(e.s.profiles[0].bands, def);
        // i profili pronti non si eliminano né si rinominano
        e.remove("Bassi pieni");
        assert_eq!(e.s.profiles.len(), n);
        assert_eq!(e.rename("Bassi pieni", "Miei bassi"), RenameOutcome::Same);
        assert!(crate::model::find_profile(&e.s, Some("Bassi pieni")).is_some());
        e.add_presets();
        assert_eq!(e.s.profiles.len(), n);
        // la copia di un profilo pronto è un profilo tuo
        e.duplicate("Notturno");
        assert!(!crate::model::find_profile(&e.s, Some("Notturno copia")).unwrap().preset);
    }

    /// i profili pronti usano i filtri giusti (mensole, passa-alto), con picchi moderati; quelli
    /// della prima prova, solo campane e mai toccati, passano ai filtri nuovi
    #[test]
    fn i_profili_pronti_hanno_i_filtri_giusti() {
        use crate::model::{preset_first_draft, preset_profiles, FilterKind};
        let all = preset_profiles();
        let kind = |n: &str, k: FilterKind| all.iter().find(|p| p.name == n).unwrap().bands.iter().any(|b| b.kind == k);
        assert!(kind("Bassi pieni", FilterKind::LowShelf));
        assert!(kind("Notturno", FilterKind::HighPass));
        assert!(kind("Acuti morbidi", FilterKind::HighShelf));
        for p in &all {
            assert_eq!(p.bands.len(), 10, "{}", p.name);
            assert!(crate::dsp::max_response(&p.bands) <= 6.0, "{} troppo spinto", p.name);
        }
        // la prima prova: «Cinema» solo campane, non toccato → coi filtri nuovi
        let old = preset_first_draft("Cinema").unwrap();
        let bands: Vec<serde_json::Value> = crate::model::DEFAULT_FREQS.iter().zip(old).map(|(f, g)| serde_json::json!({ "Freq": f, "Gain": g, "Q": 1.41 })).collect();
        let mut e = engine_with(serde_json::json!({ "PresetsAdded": true, "Profiles": [{ "Name": "Predefinito" }, { "Name": "Cinema", "Preset": true, "Bands": bands }] }));
        e.add_presets();
        let c = crate::model::find_profile(&e.s, Some("Cinema")).unwrap();
        assert!(c.bands.iter().any(|b| b.kind == FilterKind::LowShelf));
        // «Passi in risalto» della versione che tagliava tutti i bassi → quella provata in gioco
        let old = crate::model::preset_old_versions("Passi in risalto").pop().unwrap();
        let mut e = engine_with(serde_json::json!({ "PresetsAdded": true, "Profiles": [{ "Name": "Predefinito" }, { "Name": "Passi in risalto", "Preset": true }] }));
        e.s.profiles[1].bands = old;
        e.add_presets();
        let p = crate::model::find_profile(&e.s, Some("Passi in risalto")).unwrap();
        assert!(p.bands.iter().any(|b| b.freq == 125.0 && b.gain == 3.0), "{:?}", p.bands);
        // modificato a mano: resta com'è
        let mut e2 = engine_with(serde_json::json!({ "PresetsAdded": true, "Profiles": [{ "Name": "Predefinito" }, { "Name": "Passi in risalto", "Preset": true }] }));
        e2.s.profiles[1].bands[4].gain = 1.0;
        let mine = e2.s.profiles[1].bands.clone();
        e2.add_presets();
        assert_eq!(e2.s.profiles[1].bands, mine);
    }

    #[test]
    fn un_profilo_spento_lascia_laudio_originale() {
        let mut e = engine_with(serde_json::json!({ "Profiles": [{ "Name": "Predefinito" }] }));
        e.start();
        e.set_profile_on("Predefinito", false);
        assert!(e.s.profiles[0].off);
        assert!(e.status_text().contains("spento: audio originale"));
        e.set_profile_on("Predefinito", true);
        assert!(!e.s.profiles[0].off);
    }

    #[test]
    fn importare_non_sovrascrive_mai() {
        let mut e = engine_with(serde_json::json!({
            "Profiles": [{ "Name": "Predefinito" }, { "Name": "Gioco", "Apps": ["cs2.exe"] }],
        }));
        let mut p = flat_profile("Gioco");
        p.apps = vec!["cs2.exe".into(), "altro.exe".into()];
        let out = e.import_profile(&p).unwrap();
        assert_eq!(out.name, "Gioco 2");
        assert_eq!(out.skipped, vec!["cs2.exe".to_string()]);
        assert_eq!(e.s.profiles[2].apps, vec!["altro.exe"]);
    }

    /// Gray Zone in due profili (PvE cinematico, PvP competitivo): l'app non viene tolta dal
    /// primo, suona con quello scelto, e F7 passa all'altro
    #[test]
    fn una_app_in_piu_profili_suona_con_quello_scelto() {
        let per_app = Arc::new(FakePerApp(Mutex::new(None)));
        let raw = serde_json::json!({
            "Profiles": [
                { "Name": "Predefinito" },
                { "Name": "Gray Zone · PvE", "Apps": ["gzw.exe"] },
                { "Name": "Gray Zone · PvP" },
            ],
            "DefaultProfile": "Predefinito",
            "AutoSwitch": true,
        });
        let mut e = Engine::new(sanitize_settings(Some(&raw)), platform(Some(per_app)), None);
        e.start();
        // collegarla al secondo non la toglie dal primo, e da adesso suona col secondo
        e.add_app("Gray Zone · PvP", "gzw.exe");
        assert_eq!(crate::model::family(&e.s, "gzw.exe").len(), 2);
        let chan = |e: &Engine| -> Vec<String> {
            e.engine_config().channels.iter().filter(|c| c.apps.iter().any(|a| a == "gzw.exe")).map(|c| c.name.clone()).collect()
        };
        assert_eq!(chan(&e), vec!["Gray Zone · PvP".to_string()]);

        // F7 col gioco in primo piano: si torna a PvE, e l'app passa in quel canale soltanto
        let mut snap = AppSnapshot { foreground: Some("gzw.exe".into()), ..Default::default() };
        snap.running.insert("gzw.exe".into());
        e.on_snapshot(snap);
        assert_eq!(e.cycle_foreground().as_deref(), Some("Gray Zone · PvE"));
        assert_eq!(chan(&e), vec!["Gray Zone · PvE".to_string()]);
        assert_eq!(e.selected, "Gray Zone · PvE");

        // la scelta si salva: rilette le impostazioni vale ancora PvE
        let back = sanitize_settings(Some(&serde_json::to_value(&e.s).unwrap()));
        assert_eq!(crate::model::app_profile(&back, "gzw.exe").map(|p| p.name.as_str()), Some("Gray Zone · PvE"));

        // rinominato ed eliminato: la scelta segue il nome, poi torna all'altro
        e.rename("Gray Zone · PvE", "GZ cinema");
        assert_eq!(chan(&e), vec!["GZ cinema".to_string()]);
        e.remove("GZ cinema");
        assert_eq!(chan(&e), vec!["Gray Zone · PvP".to_string()]);
        // con un profilo solo F7 non fa niente
        assert_eq!(e.cycle_foreground(), None);
    }
}
