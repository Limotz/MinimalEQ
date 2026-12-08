//! Le azioni che l'interfaccia può chiedere al motore (glossario: «Azione»).
//!
//! L'elenco è chiuso e tipizzato: niente canale generico tipo "esegui questo". Ogni azione arriva
//! da un solo comando, `dispatch`, e qui viene validata ed eseguita. Il motore si segna da solo
//! che qualcosa è cambiato: l'interfaccia riceve lo stato nuovo dal ticker, mai da qui
//! (glossario: «Notifica alla UI»).
//!
//! Le azioni che hanno bisogno della shell (finestre di scelta file, conferme, tasti rapidi,
//! installazioni, aggiornamenti, la finestra stessa) restano comandi a parte in `src-tauri`.

use crate::api::{EditPatch, EditPatchRaw};
use crate::engine::Engine;
use crate::model::{clean_app, clean_bands, clean_name, clean_preamp, Band, WAVES};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// Tema scelto nelle impostazioni
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
#[ts(export, rename = "ThemeName")]
pub enum Theme {
    Dark,
    Light,
    Oled,
}

#[derive(Debug, Clone, Deserialize, TS)]
#[serde(tag = "type", rename_all = "camelCase", rename_all_fields = "camelCase")]
#[ts(export)]
pub enum Action {
    /// il profilo mostrato nell'editor
    Select { name: String },
    /// un profilo nuovo, piatto: restituisce il nome
    Create,
    Duplicate { name: String },
    /// ON/OFF di un solo profilo
    SetProfileOn { name: String, on: bool },
    /// `final_edit` = modifica conclusa (si salva); false = trascinamento in corso (si applica
    /// soltanto). Restituisce il preamp del profilo ricalcolato
    Edit { name: String, patch: EditPatchRaw, final_edit: bool },
    SaveProfile { name: String },
    RevertProfile { name: String },
    /// collega un'app scelta dal catalogo (nome del file, es. "cs2.exe")
    AddApp { name: String, exe: String },
    /// con quale profilo della sua famiglia suona un'app
    ChooseForApp { exe: String, name: String },
    RemoveApp { name: String, app: String },
    SetAutoSwitch { on: bool },
    /// nome dato a mano a un'app (titolo della famiglia); vuoto = quello automatico
    SetAppName { exe: String, name: String },
    /// confronto A/B: true finché tieni premuto
    SetCompare { on: bool },
    /// il profilo che suona per tutto il PC al posto del predefinito
    SetBaseProfile { name: String },
    SetTips { on: bool },
    SetOverlay { on: bool },
    SetLoudness { on: bool, level: f64 },
    SetEqualLoudness { on: bool },
    SetSpectrum { on: bool },
    SetLook { theme: Theme, wave: String },
    /// «Riporta su Predefinito»: solo per un'app che il motore segnala fissata sull'uscita vera
    UnpinApp { app: String },
    /// l'uscita su cui vuoi sentire l'audio: una collegata adesso, mai il cavo
    SetOutput { id: String },
    SetHeadphonesOn { on: bool },
    /// bassi e acuti personali sopra la correzione delle cuffie (dB, ±3)
    SetHeadphonesTone { bass: f64, treble: f64 },
    RemoveHeadphones,
    SetCrossfeed { on: bool },
    /// cuffie (correzione e crossfeed) solo sull'uscita che suona adesso, o su tutte
    SetHeadphonesOnlyHere { on: bool },
    /// il profilo proposto dall'analisi: creato, collegato all'app e mostrato. Restituisce il nome
    AnalysisCreate {
        name: String,
        #[ts(as = "Vec<Band>")]
        bands: serde_json::Value,
        exe: String,
    },
}

/// La risposta diretta di un'azione; lo stato completo arriva comunque dal ticker
#[derive(Debug, Clone, PartialEq, Serialize, TS)]
#[serde(untagged)]
#[ts(export, rename = "ActionReply")]
pub enum Reply {
    Done,
    /// il preamp del profilo (dopo `Edit`)
    Preamp(f64),
    /// il nome del profilo creato (dopo `Create` e `AnalysisCreate`)
    Name(String),
}

/// niente stringhe oltre i 300 caratteri: nessun campo legittimo è così lungo
fn text(v: &str) -> Result<&str, String> {
    if v.chars().count() > 300 {
        Err("stringa non valida".into())
    } else {
        Ok(v)
    }
}

fn app(v: &str) -> Result<String, String> {
    clean_app(v).ok_or_else(|| "app non valida".into())
}

impl Engine {
    /// Valida ed esegue un'azione dell'interfaccia. Ogni azione riuscita segna il motore come
    /// cambiato: il ticker manderà lo stato nuovo (una volta sola, entro un fotogramma).
    ///
    /// Unica eccezione: le bande mentre le trascini. Lì decide `edit` (avvisa solo quando il
    /// profilo diventa "da salvare"): niente stato completo 60 volte al secondo, la pagina ha già
    /// il preamp dalla risposta.
    pub fn dispatch(&mut self, action: Action) -> Result<Reply, String> {
        let dragging = matches!(action, Action::Edit { final_edit: false, .. });
        let reply = self.run(action)?;
        if !dragging {
            self.mark_changed();
        }
        Ok(reply)
    }

    fn run(&mut self, action: Action) -> Result<Reply, String> {
        use Action as A;
        match action {
            A::Select { name } => self.select(text(&name)?),
            A::Create => return Ok(Reply::Name(self.create())),
            A::Duplicate { name } => self.duplicate(text(&name)?),
            A::SetProfileOn { name, on } => self.set_profile_on(text(&name)?, on),
            A::Edit { name, patch, final_edit } => {
                let mut clean = EditPatch::default();
                if let Some(b) = patch.bands.as_ref() {
                    clean.bands = Some(clean_bands(b).ok_or("bande non valide")?);
                }
                if let Some(p) = patch.preamp.as_ref() {
                    clean.preamp = Some(clean_preamp(p).ok_or("preamp non valido")?);
                }
                clean.auto_preamp = patch.auto_preamp;
                let name = text(&name)?;
                self.edit(name, clean, final_edit);
                return Ok(Reply::Preamp(self.preamp_of(name)));
            }
            A::SaveProfile { name } => self.save_profile(text(&name)?),
            A::RevertProfile { name } => self.revert_profile(text(&name)?),
            A::AddApp { name, exe } => self.add_app(text(&name)?, &app(&exe)?),
            A::ChooseForApp { exe, name } => self.choose_for_app(&app(&exe)?, text(&name)?),
            A::RemoveApp { name, app: a } => self.remove_app(text(&name)?, &app(&a)?),
            A::SetAutoSwitch { on } => self.set_auto_switch(on),
            A::SetAppName { exe, name } => self.set_app_name(&app(&exe)?, clean_name(&name)),
            A::SetCompare { on } => self.set_compare(on),
            A::SetBaseProfile { name } => self.set_base_profile(text(&name)?),
            A::SetTips { on } => self.set_tips(on),
            A::SetOverlay { on } => self.set_overlay(on),
            A::SetLoudness { on, level } => self.set_loudness(on, level),
            A::SetEqualLoudness { on } => self.set_equal_loudness(on),
            A::SetSpectrum { on } => self.set_spectrum(on),
            A::SetLook { theme, wave } => {
                if !WAVES.iter().any(|w| w.name == wave) {
                    return Err("tema non valido".into());
                }
                self.set_look(theme == Theme::Light, theme == Theme::Oled, &wave);
            }
            A::UnpinApp { app } => {
                let exe = text(&app)?.to_lowercase();
                if !self.per_app().pinned.contains(&exe) {
                    return Err("app non fissata sull'uscita".into());
                }
                self.unpin_app(&exe);
            }
            A::SetOutput { id } => {
                let id = text(&id)?;
                // solo un'uscita collegata adesso, e mai il cavo: da lì l'audio tornerebbe su se stesso
                if !self.per_app().devices.iter().any(|d| d.id == id && !d.cable) {
                    return Err("uscita non valida".into());
                }
                self.set_output(id.to_string());
            }
            A::SetHeadphonesOn { on } => self.set_headphones_on(on),
            A::SetHeadphonesTone { bass, treble } => self.set_headphones_tone(bass, treble),
            A::RemoveHeadphones => self.set_headphones(None),
            A::SetCrossfeed { on } => self.set_crossfeed(on),
            A::SetHeadphonesOnlyHere { on } => self.set_headphones_only_here(on),
            A::AnalysisCreate { name, bands, exe } => {
                let n = clean_name(&name).ok_or("profilo non valido")?;
                let b = clean_bands(&bands).ok_or("filtri non validi")?;
                let a = app(&exe)?;
                return Ok(Reply::Name(self.create_from_analysis(&n, b, &a)));
            }
        }
        Ok(Reply::Done)
    }
}
