//! Dati di MinimalEQ. Il formato JSON (chiavi in PascalCase) è quello della 1.x e della 2.0,
//! così lo stesso `settings.json` viene letto senza conversioni.
//! I tipi che vede l'interfaccia generano da soli i loro gemelli TypeScript (ts-rs, `ui/shared/gen`).

use serde::{Deserialize, Serialize};
use ts_rs::TS;
use serde_json::Value;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, TS)]
#[serde(rename_all = "PascalCase")]
#[ts(export)]
pub struct Band {
    pub freq: f64,
    pub gain: f64,
    pub q: f64,
    /// che filtro è. Manca nei file vecchi (e non si scrive per le campane): così i profili di
    /// sempre restano identici e le versioni precedenti li leggono ancora
    #[serde(rename = "Type", default, skip_serializing_if = "FilterKind::is_peak")]
    #[ts(optional, as = "Option<FilterKind>")]
    pub kind: FilterKind,
}

/// I tipi di filtro (formule "Audio EQ Cookbook" di R. Bristow-Johnson, `dsp::coeffs`).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default, TS)]
#[serde(rename_all = "lowercase")]
#[ts(export)]
pub enum FilterKind {
    /// campana: alza o abbassa una zona attorno alla frequenza
    #[default]
    Peak,
    /// mensola sui bassi: alza o abbassa tutto SOTTO la frequenza, con una rampa dolce
    LowShelf,
    /// mensola sugli acuti: alza o abbassa tutto SOPRA la frequenza
    HighShelf,
    /// passa-alto: toglie tutto sotto la frequenza (rimbombo, vibrazioni)
    HighPass,
    /// passa-basso: toglie tutto sopra la frequenza
    LowPass,
    /// taglio strettissimo alla frequenza (es. il ronzio della corrente a 50 Hz)
    Notch,
}

impl FilterKind {
    pub fn is_peak(&self) -> bool {
        *self == FilterKind::Peak
    }

    /// ha un guadagno (campana e mensole); passa-alto, passa-basso e notch no
    pub fn has_gain(&self) -> bool {
        matches!(self, FilterKind::Peak | FilterKind::LowShelf | FilterKind::HighShelf)
    }

    /// Il filtro col guadagno opposto lo annulla esattamente: vale per campana e mensole. Un
    /// passa-alto/basso o un notch toglie davvero quelle frequenze, e non si può rimettere
    pub fn invertible(&self) -> bool {
        self.has_gain()
    }
}

impl Band {
    /// fa qualcosa all'audio: un filtro col guadagno solo se il guadagno non è quasi zero
    pub fn active(&self) -> bool {
        !self.kind.has_gain() || self.gain.abs() >= 0.05
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, TS)]
#[serde(rename_all = "PascalCase")]
#[ts(export)]
pub struct Profile {
    pub name: String,
    pub preamp: f64,
    pub auto_preamp: bool,
    pub bands: Vec<Band>,
    pub apps: Vec<String>,
    /// profilo spento (interruttore ON/OFF): le sue app sentono l'audio originale
    #[serde(default, skip_serializing_if = "is_false")]
    #[ts(optional, as = "Option<bool>")]
    pub off: bool,
    /// uno dei profili pronti che MinimalEQ crea al primo avvio («Profili default» nel menu)
    #[serde(default, skip_serializing_if = "is_false")]
    #[ts(optional, as = "Option<bool>")]
    pub preset: bool,
}

fn is_zero(v: &f64) -> bool {
    *v == 0.0
}

fn is_false(v: &bool) -> bool {
    !*v
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "PascalCase")]
#[ts(export)]
pub struct Settings {
    pub profiles: Vec<Profile>,
    pub default_profile: String,
    pub manual_profile: Option<String>,
    pub auto_switch: bool,
    pub bypass: bool,
    pub light: bool,
    pub oled: bool,
    pub wave: Option<String>,
    /// uscita "di parcheggio" (es. VB-CABLE) dove vengono spostate le app
    pub park_device: Option<String>,
    /// L'uscita su cui vuoi sentire l'audio, scelta dentro MinimalEQ. `None` = quella che usavi
    /// (la predefinita di Windows quando MinimalEQ è partito). Se la stacchi, il motore ripiega
    /// su un'altra e torna qui appena la ricolleghi.
    pub output: Option<String>,
    /// spettro audio dal vivo dietro la curva
    pub spectrum: bool,
    /// volume uguale: i profili col preamp automatico suonano tutti forte uguale (`dsp::profile_preamp`)
    #[serde(default)]
    pub equal_loudness: bool,
    /// loudness: più bassi quando si ascolta piano (`dsp::loudness_bands`)
    #[serde(default)]
    pub loudness: bool,
    /// "di solito ascolto": quanto più piano del volume pieno (dB, 0–40), per chi abbassa
    /// dentro le app e tiene Windows al massimo. Vale il più alto tra questo e il volume di Windows
    #[serde(default = "default_loudness_level")]
    pub loudness_level: f64,
    /// consigli sull'equalizzazione (es. l'avviso sui medio-alti sotto il grafico): accesi di serie
    #[serde(default = "yes")]
    pub tips: bool,
    /// l'indicatore del profilo sopra le altre finestre (anche i giochi senza bordi): acceso di serie
    #[serde(default = "yes")]
    pub overlay: bool,
    /// tasti rapidi, validi anche mentre giochi
    #[serde(default)]
    pub keys: HotKeys,
    /// Un'app può stare in più profili (es. Gray Zone "· PvE" cinematico e "· PvP" competitivo):
    /// qui il profilo scelto per ciascuna. Senza scelta vale il primo che la contiene
    #[serde(default)]
    pub chosen: std::collections::BTreeMap<String, String>,
    /// Nomi dati a mano alle app ("Gray Zone Warfare" invece di "gzwclientsteam-win64-shipping"),
    /// per quelle che il catalogo non conosce: titolo della famiglia, chip, overlay
    #[serde(default)]
    pub app_names: std::collections::BTreeMap<String, String>,
    /// correzione delle cuffie importata da AutoEQ: vale sotto tutti i profili
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub headphones: Option<Headphones>,
    /// crossfeed per le cuffie: un po' dei bassi di ogni lato passa nell'altro orecchio, come
    /// con le casse (`excl::dsp::Crossfeed`). Spento di serie
    #[serde(default, skip_serializing_if = "is_false")]
    #[ts(optional, as = "Option<bool>")]
    pub crossfeed: bool,
    /// l'uscita delle cuffie: correzione, bassi e acuti e crossfeed valgono solo lì, e sulle
    /// casse si spengono da soli. None = su tutte le uscite
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub headphones_output: Option<OutputRef>,
    /// il profilo che suona per tutto il PC (le app senza un profilo loro) al posto del
    /// predefinito, scelto con «usa». None = il predefinito
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub base_profile: Option<String>,
    /// i profili pronti sono già stati aggiunti: se l'utente ne elimina uno non torna più
    #[serde(default, skip_serializing_if = "is_false")]
    #[ts(optional, as = "Option<bool>")]
    pub presets_added: bool,
}

/// La correzione di un modello di cuffie (file «ParametricEQ» di AutoEQ, formato Equalizer APO).
/// Raddrizza i difetti delle cuffie; i profili ci vanno sopra, uguali per tutti
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, TS)]
#[serde(rename_all = "PascalCase")]
#[ts(export)]
pub struct Headphones {
    pub name: String,
    pub on: bool,
    pub bands: Vec<Band>,
    /// gusto personale sopra la misura (dB, da −3 a +3): quanti bassi e acuti in più o in meno.
    /// La curva Harman di AutoEQ va bene per la media; chi ascolta spesso con attenzione vuole un po'
    /// meno bassi e acuti, chi è più giovane un po' di più (Olive, Welti, Khonsaripour, 2017)
    #[serde(default, skip_serializing_if = "is_zero")]
    #[ts(optional, as = "Option<f64>")]
    pub bass: f64,
    #[serde(default, skip_serializing_if = "is_zero")]
    #[ts(optional, as = "Option<f64>")]
    pub treble: f64,
}

/// Un'uscita audio ricordata: l'id per riconoscerla, il nome per mostrarla anche quando è staccata
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, TS)]
#[serde(rename_all = "PascalCase")]
#[ts(export)]
pub struct OutputRef {
    pub id: String,
    pub name: String,
}

/// quanto possono spostare i cursori bassi e acuti delle cuffie (dB)
pub const HEADPHONES_TONE_MAX: f64 = 3.0;
/// dove agiscono: le stesse mensole che usa AutoEQ per regolare bassi e acuti
pub const HEADPHONES_BASS_HZ: f64 = 105.0;
pub const HEADPHONES_TREBLE_HZ: f64 = 10000.0;

impl Headphones {
    pub fn new(name: String, bands: Vec<Band>) -> Self {
        Self { name, on: true, bands, bass: 0.0, treble: 0.0 }
    }

    /// i filtri da suonare: la correzione misurata più le due mensole del gusto personale
    pub fn filters(&self) -> Vec<Band> {
        let tone = [
            Band { freq: HEADPHONES_BASS_HZ, gain: self.bass, q: 0.71, kind: FilterKind::LowShelf },
            Band { freq: HEADPHONES_TREBLE_HZ, gain: self.treble, q: 0.71, kind: FilterKind::HighShelf },
        ];
        self.bands.iter().copied().chain(tone).filter(|b| b.active()).collect()
    }
}

/// un cursore di bassi o acuti: entro ±3 dB, a passi di mezzo dB
pub fn clean_tone(v: f64) -> f64 {
    if v.is_finite() { (v.clamp(-HEADPHONES_TONE_MAX, HEADPHONES_TONE_MAX) * 2.0).round() / 2.0 } else { 0.0 }
}

/// Legge un file di Equalizer APO / AutoEQ («ParametricEQ.txt»):
///   Preamp: -6.4 dB
///   Filter 1: ON LSC Fc 105 Hz Gain 5.5 dB Q 0.70
///   Filter 2: ON PK Fc 2400 Hz Gain -3.1 dB Q 1.41
/// Il preamp non serve: lo ricalcola MinimalEQ. None = non è un file di correzione
pub fn parse_parametric_eq(text: &str) -> Option<Vec<Band>> {
    let mut out = Vec::new();
    for line in text.lines() {
        let l = line.trim();
        if !l.to_lowercase().starts_with("filter") {
            continue;
        }
        let Some((_, rest)) = l.split_once(':') else { continue };
        let w: Vec<&str> = rest.split_whitespace().collect();
        if w.first().map(|x| x.eq_ignore_ascii_case("on")) != Some(true) {
            continue;
        }
        let Some(kind) = w.get(1).map(|x| x.to_uppercase()) else { continue };
        let kind = match kind.as_str() {
            "PK" | "PEQ" | "MODAL" => FilterKind::Peak,
            "LS" | "LSC" | "LSQ" => FilterKind::LowShelf,
            "HS" | "HSC" | "HSQ" => FilterKind::HighShelf,
            "LP" | "LPQ" => FilterKind::LowPass,
            "HP" | "HPQ" => FilterKind::HighPass,
            "NO" => FilterKind::Notch,
            _ => continue,
        };
        // il numero dopo una parola chiave ("Fc 105", "Gain -3.1", "Q 0.70")
        let after = |key: &str| {
            w.iter()
                .position(|x| x.eq_ignore_ascii_case(key))
                .and_then(|i| w.get(i + 1))
                .and_then(|x| x.replace(',', ".").parse::<f64>().ok())
                .filter(|v| v.is_finite())
        };
        let Some(freq) = after("Fc") else { continue };
        let gain = after("Gain").unwrap_or(0.0);
        let q = after("Q").unwrap_or(if kind == FilterKind::Peak { DEFAULT_Q } else { 0.71 });
        let v = serde_json::json!({ "Freq": freq, "Gain": gain, "Q": q, "Type": kind });
        out.push(clean_band(&v)?);
        if out.len() > limits::MAX_BANDS {
            return None;
        }
    }
    if out.is_empty() {
        return parse_autoeq_table(text);
    }
    Some(out)
}

/// La tabella dei filtri copiata da autoeq.app (scelto «EqualizerAPO ParametricEq»):
///   Filter Type  Center frequency (Hz)  Q factor  Gain (dB)
///   Low-shelf    105                    0.70      7.7
///   Peaking      89                     0.52      -3.0
/// Le celle possono arrivare separate da tab, spazi o a capo: conta l'ordine tipo, frequenza, Q, guadagno
fn parse_autoeq_table(text: &str) -> Option<Vec<Band>> {
    let words: Vec<&str> = text.split_whitespace().collect();
    let num = |i: usize| words.get(i).and_then(|x| x.replace(',', ".").parse::<f64>().ok()).filter(|v| v.is_finite());
    let mut out = Vec::new();
    let mut i = 0;
    while i < words.len() {
        let kind = match words[i].to_lowercase().as_str() {
            "peaking" | "peak" => Some(FilterKind::Peak),
            "low-shelf" | "lowshelf" => Some(FilterKind::LowShelf),
            "high-shelf" | "highshelf" => Some(FilterKind::HighShelf),
            "low-pass" | "lowpass" => Some(FilterKind::LowPass),
            "high-pass" | "highpass" => Some(FilterKind::HighPass),
            _ => None,
        };
        if let (Some(kind), Some(freq), Some(q), Some(gain)) = (kind, num(i + 1), num(i + 2), num(i + 3)) {
            let v = serde_json::json!({ "Freq": freq, "Gain": gain, "Q": q, "Type": kind });
            out.push(clean_band(&v)?);
            if out.len() > limits::MAX_BANDS {
                return None;
            }
            i += 4;
        } else {
            i += 1;
        }
    }
    if out.is_empty() {
        return parse_graphic_table(text);
    }
    Some(out)
}

/// La tabella «10-band Graphic Eq» di autoeq.app: solo frequenza e guadagno
///   Frequency (Hz)  Gain (dB)
///   31              4.3
///   63              0.2
/// Diventano campane larghe un'ottava (Q 1.41), come le bande di partenza di MinimalEQ.
/// Si legge solo se c'è l'intestazione: due numeri qualsiasi non bastano a fare una correzione
fn parse_graphic_table(text: &str) -> Option<Vec<Band>> {
    let low = text.to_lowercase();
    if !(low.contains("frequency") && low.contains("gain")) {
        return None;
    }
    let nums: Vec<f64> = text
        .split_whitespace()
        .filter_map(|x| x.replace(',', ".").parse::<f64>().ok())
        .filter(|v| v.is_finite())
        .collect();
    let mut out = Vec::new();
    for pair in nums.chunks_exact(2) {
        let (freq, gain) = (pair[0], pair[1]);
        if !(limits::FREQ_MIN..=limits::FREQ_MAX).contains(&freq) {
            return None;
        }
        let v = serde_json::json!({ "Freq": freq, "Gain": gain, "Q": DEFAULT_Q });
        out.push(clean_band(&v)?);
        if out.len() > limits::MAX_BANDS {
            return None;
        }
    }
    (out.len() >= 3).then_some(out)
}

/// il nome delle cuffie dal nome del file: "Sennheiser HD 650 ParametricEQ.txt" → "Sennheiser HD 650"
pub fn headphones_name(file: &str) -> String {
    let base = file.rsplit(['\\', '/']).next().unwrap_or(file);
    let base = base.strip_suffix(".txt").or_else(|| base.strip_suffix(".TXT")).unwrap_or(base);
    let mut n = base.to_string();
    for tail in [" ParametricEQ", " ParametricEq", " parametriceq", " FixedBandEQ", " GraphicEQ"] {
        if let Some(x) = n.strip_suffix(tail) {
            n = x.to_string();
        }
    }
    clean_name(n.trim()).unwrap_or_else(|| "Cuffie".into())
}

/// I profili a cui è collegata un'app: la sua "famiglia", nell'ordine dell'elenco
pub fn family<'a>(s: &'a Settings, exe: &str) -> Vec<&'a Profile> {
    s.profiles.iter().filter(|p| p.apps.iter().any(|a| a == exe)).collect()
}

/// Il profilo che suona per un'app: quello scelto, se è ancora collegato, se no il primo
pub fn app_profile<'a>(s: &'a Settings, exe: &str) -> Option<&'a Profile> {
    let fam = family(s, exe);
    let chosen = s.chosen.get(exe).map(|n| n.to_lowercase());
    fam.iter()
        .find(|p| Some(p.name.to_lowercase()) == chosen)
        .or_else(|| fam.first())
        .copied()
}

/// il profilo è quello che suona per questa app (e non un altro della sua famiglia)
pub fn plays_for(s: &Settings, p: &Profile, exe: &str) -> bool {
    app_profile(s, exe).map(|x| x.name == p.name).unwrap_or(false)
}

/// I tasti rapidi: mostra il pannello dell'analisi, avviala sul gioco in primo piano, fermala e
/// crea il profilo. Nel formato dei tasti di Tauri ("F9", "Ctrl+Shift+A"); vuoto = nessun tasto
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "PascalCase")]
#[ts(export)]
pub struct HotKeys {
    pub panel: String,
    pub start: String,
    pub create: String,
    /// annulla l'analisi avviata per errore
    #[serde(default)]
    pub cancel: String,
    /// passa al profilo successivo dell'app in primo piano (se ne ha più di uno)
    #[serde(default)]
    pub cycle: String,
    /// confronto A/B: tenuto premuto fa sentire l'audio originale
    #[serde(default)]
    pub compare: String,
}

impl Default for HotKeys {
    fn default() -> Self {
        Self { panel: "F8".into(), start: "F9".into(), create: "F10".into(), cancel: "F11".into(), cycle: "F7".into(), compare: "F6".into() }
    }
}

/// un tasto rapido accettabile: lettere, numeri, F1-F24, con Ctrl/Alt/Shift; vuoto = nessuno
pub fn clean_key(s: &str) -> Option<String> {
    let s = s.trim();
    if s.is_empty() {
        return Some(String::new());
    }
    if s.len() > 40 || !s.chars().all(|c| c.is_ascii_alphanumeric() || c == '+') {
        return None;
    }
    Some(s.to_string())
}

fn sanitize_keys(v: Option<&Value>) -> HotKeys {
    let d = HotKeys::default();
    let Some(o) = v.and_then(|v| v.as_object()) else { return d };
    let k = |name: &str, def: String| match o.get(name).and_then(|x| x.as_str()) {
        Some(s) => clean_key(s).unwrap_or(def),
        None => def,
    };
    HotKeys {
        panel: k("Panel", d.panel.clone()),
        start: k("Start", d.start.clone()),
        create: k("Create", d.create.clone()),
        cancel: k("Cancel", d.cancel.clone()),
        cycle: k("Cycle", d.cycle.clone()),
        compare: k("Compare", d.compare.clone()),
    }
}

fn yes() -> bool {
    true
}

/// "di solito ascolto" di partenza: 0, cioè il loudness segue solo il volume di Windows. Il
/// cursore serve a chi tiene Windows al massimo e abbassa dentro le app
pub fn default_loudness_level() -> f64 {
    0.0
}

pub const DEFAULT_FREQS: [f64; 10] = [
    31.0, 62.0, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0, 16000.0,
];
pub const DEFAULT_Q: f64 = 1.41;
pub const DEFAULT_PROFILE_NAME: &str = "Predefinito";

/// App di chiamata: MinimalEQ non ne cattura mai l'audio (né EQ per app né Analisi intelligente),
/// altrimenti il loro microfono smette di funzionare.
pub const CALL_APPS: &[&str] = &[
    "discord.exe",
    "discordptb.exe",
    "discordcanary.exe",
    "teams.exe",
    "ms-teams.exe",
    "zoom.exe",
    "skype.exe",
    "slack.exe",
    "whatsapp.exe",
    "telegram.exe",
    "signal.exe",
    "webex.exe",
    "ciscocollabhost.exe",
    "mumble.exe",
    "teamspeak.exe",
    "ts3client_win64.exe",
    "element.exe",
];

/// App che si possono ascoltare/collegare dall'elenco "sta suonando": niente MinimalEQ stesso
/// e niente app di chiamata.
pub fn is_listenable_app(exe: &str) -> bool {
    exe != "minimaleq.exe" && !CALL_APPS.contains(&exe)
}

pub mod limits {
    pub const GAIN: f64 = 12.0; // il grafico va da -12 a +12 dB
    pub const PREAMP_MIN: f64 = -24.0;
    pub const PREAMP_MAX: f64 = 12.0;
    pub const Q_MIN: f64 = 0.3;
    pub const Q_MAX: f64 = 8.0;
    pub const FREQ_MIN: f64 = 10.0;
    pub const FREQ_MAX: f64 = 24000.0;
    pub const MAX_BANDS: usize = 31;
    pub const MAX_PROFILES: usize = 200;
    pub const MAX_NAME: usize = 64;
    pub const MAX_APPS: usize = 100;
    pub const MAX_APP: usize = 260;
}

pub struct Wave {
    pub name: &'static str,
    pub rgb: (u8, u8, u8),
}

pub const WAVES: &[Wave] = &[
    Wave { name: "Arancione", rgb: (255, 106, 61) },
    Wave { name: "Rosso", rgb: (235, 64, 80) },
    Wave { name: "Rosa", rgb: (236, 72, 153) },
    Wave { name: "Viola", rgb: (139, 92, 246) },
    Wave { name: "Blu", rgb: (59, 130, 246) },
    Wave { name: "Ciano", rgb: (20, 184, 206) },
    Wave { name: "Verde", rgb: (34, 197, 94) },
    Wave { name: "Giallo", rgb: (234, 179, 8) },
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThemeName {
    Dark,
    Light,
    Oled,
}

impl ThemeName {
    pub fn as_str(self) -> &'static str {
        match self {
            ThemeName::Dark => "dark",
            ThemeName::Light => "light",
            ThemeName::Oled => "oled",
        }
    }

    /// colore di fondo della finestra (stessi valori del CSS)
    pub fn bg(self) -> &'static str {
        match self {
            ThemeName::Dark => "#121214",
            ThemeName::Light => "#f6f6f8",
            ThemeName::Oled => "#000000",
        }
    }
}

pub fn theme_of(s: &Settings) -> ThemeName {
    if s.oled {
        ThemeName::Oled
    } else if s.light {
        ThemeName::Light
    } else {
        ThemeName::Dark
    }
}

pub fn wave_of(s: &Settings) -> &str {
    match s.wave.as_deref() {
        Some(w) if WAVES.iter().any(|x| x.name == w) => w,
        _ => WAVES[0].name,
    }
}

pub fn flat_profile(name: &str) -> Profile {
    Profile {
        name: name.to_string(),
        preamp: 0.0,
        auto_preamp: true,
        bands: DEFAULT_FREQS
            .iter()
            .map(|f| Band { freq: *f, gain: 0.0, q: DEFAULT_Q, kind: FilterKind::Peak })
            .collect(),
        apps: Vec::new(),
        off: false,
        preset: false,
    }
}

/// I profili pronti da provare, creati una volta al primo avvio. Come quelli dell'analisi usano
/// i filtri giusti per ogni zona: mensole per bassi e acuti (una pendenza dolce invece di tre
/// campane), passa-alto per togliere il rimbombo, campane solo dove serve un punto preciso.
/// Partono dalle 10 bande di sempre: le bande non toccate restano campane a 0 dB
pub fn preset_profiles() -> Vec<Profile> {
    use crate::i18n::t;
    use FilterKind::{HighPass, HighShelf, LowShelf, Peak};
    // (banda da 0 a 9, tipo, frequenza, guadagno, Q)
    type Edit = (usize, FilterKind, f64, f64, f64);
    let presets: [(&str, &[Edit]); 7] = [
        ("Bassi pieni", &[(1, LowShelf, 110.0, 5.0, 0.71), (3, Peak, 250.0, 0.5, 1.0)]),
        ("Voce chiara", &[(0, HighPass, 80.0, 0.0, 0.71), (2, Peak, 150.0, -1.5, 0.9), (6, Peak, 2500.0, 3.0, 1.0), (7, Peak, 4500.0, 1.5, 1.2), (9, HighShelf, 12000.0, -1.0, 0.71)]),
        // provato in Rainbow Six (18/11/2026): via il rimbombo sotto i 31 Hz, il corpo dei passi a
        // 125 Hz, meno «fango» a 250, presenza a 2-4 kHz e spari meno pungenti a 8 kHz. Tagliare
        // tutti i bassi (la prima versione) toglieva anche il tonfo dei passi: suono vuoto e lontano
        ("Passi in risalto", &[(0, LowShelf, 31.0, -4.0, 1.41), (1, Peak, 62.0, -1.0, 1.41), (2, Peak, 125.0, 3.0, 1.98), (3, Peak, 250.0, -2.5, 1.41), (6, Peak, 2000.0, 1.5, 1.41), (7, Peak, 4000.0, 2.0, 1.41), (8, Peak, 8000.0, -1.5, 2.22)]),
        ("Cinema", &[(1, LowShelf, 90.0, 4.0, 0.71), (4, Peak, 500.0, -0.5, 1.0), (8, HighShelf, 8000.0, 1.5, 0.71)]),
        ("Musica a V", &[(1, LowShelf, 100.0, 3.0, 0.71), (5, Peak, 1000.0, -1.0, 0.7), (8, HighShelf, 8000.0, 2.5, 0.71)]),
        ("Notturno", &[(0, HighPass, 60.0, 0.0, 0.71), (1, LowShelf, 150.0, -3.0, 0.71), (6, Peak, 2000.0, 1.5, 1.0), (9, HighShelf, 12000.0, -1.0, 0.71)]),
        ("Acuti morbidi", &[(7, HighShelf, 5000.0, -3.0, 0.71)]),
    ];
    presets
        .iter()
        .map(|(name, edits)| {
            let mut p = flat_profile(t(name));
            for &(i, kind, freq, gain, q) in edits.iter() {
                p.bands[i] = Band { freq, gain, q, kind };
            }
            p.preset = true;
            p
        })
        .collect()
}

/// Un profilo pronto per nome italiano (quello nel codice, tradotto nel nome che si vede): da
/// qui parte l'analisi intelligente per il Competitivo e il Cinematico
pub fn preset_by_key(key: &'static str) -> Option<Profile> {
    let name = crate::i18n::t(key);
    preset_profiles().into_iter().find(|p| p.name == name)
}

/// Le versioni passate di un profilo pronto (mai pubblicate): chi ne ha una ancora così, non
/// toccata, riceve quella nuova. La prima prova (solo campane), poi «Passi in risalto» che
/// tagliava tutti i bassi
pub fn preset_old_versions(name: &str) -> Vec<Vec<Band>> {
    let mut out = Vec::new();
    if let Some(g) = preset_first_draft(name) {
        let mut p = flat_profile(name);
        for (b, v) in p.bands.iter_mut().zip(g) {
            b.gain = v;
        }
        out.push(p.bands);
    }
    if crate::i18n::t("Passi in risalto") == name {
        let mut p = flat_profile(name);
        for (i, kind, freq, gain, q) in [
            (1, FilterKind::LowShelf, 140.0, -3.5, 0.71),
            (6, FilterKind::Peak, 2000.0, 2.0, 1.0),
            (7, FilterKind::Peak, 4000.0, 3.5, 1.2),
            (8, FilterKind::Peak, 7500.0, 2.0, 1.4),
        ] {
            p.bands[i] = Band { freq, gain, q, kind };
        }
        out.push(p.bands);
    }
    out
}

/// La prima prova dei profili pronti (solo campane, mai pubblicata)
pub fn preset_first_draft(name: &str) -> Option<[f64; 10]> {
    let all: [(&str, [f64; 10]); 7] = [
        ("Bassi pieni", [5.0, 4.5, 3.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]),
        ("Voce chiara", [-2.0, -1.0, 0.0, -1.0, 0.0, 1.5, 3.0, 2.0, 0.0, -1.0]),
        ("Passi in risalto", [-4.0, -3.0, -1.5, -1.0, 0.0, 0.0, 2.0, 3.5, 2.0, 0.0]),
        ("Cinema", [3.0, 3.5, 2.0, 0.0, -0.5, -0.5, 0.0, 0.5, 1.5, 1.0]),
        ("Musica a V", [3.0, 2.5, 1.0, 0.0, -0.5, -0.5, 0.0, 1.0, 2.0, 2.0]),
        ("Notturno", [-4.0, -3.0, -1.0, 0.0, 0.0, 1.0, 1.5, 1.0, 0.0, -1.0]),
        ("Acuti morbidi", [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, -1.0, -2.0, -3.0, -2.0]),
    ];
    all.iter().find(|(n, _)| crate::i18n::t(n) == name).map(|(_, g)| *g)
}

/// Le app non vengono copiate: un'app appartiene a un solo profilo.
pub fn clone_profile(p: &Profile, name: &str) -> Profile {
    Profile {
        name: name.to_string(),
        preamp: p.preamp,
        auto_preamp: p.auto_preamp,
        bands: p.bands.clone(),
        apps: Vec::new(),
        off: false,
        preset: false,
    }
}

pub fn find_index(s: &Settings, name: Option<&str>) -> Option<usize> {
    let n = name?.to_lowercase();
    s.profiles.iter().position(|p| p.name.to_lowercase() == n)
}

pub fn find_profile<'a>(s: &'a Settings, name: Option<&str>) -> Option<&'a Profile> {
    find_index(s, name).map(|i| &s.profiles[i])
}

pub fn unique_name(s: &Settings, base: &str) -> String {
    if find_index(s, Some(base)).is_none() {
        return base.to_string();
    }
    for i in 2.. {
        let candidate = format!("{base} {i}");
        if find_index(s, Some(&candidate)).is_none() {
            return candidate;
        }
    }
    unreachable!()
}

// ---------- validazione ----------
// Tutto ciò che arriva da disco o dall'interfaccia passa da qui: tipi controllati e valori nei limiti.

fn clamp(v: f64, lo: f64, hi: f64) -> f64 {
    v.max(lo).min(hi)
}

fn round_to(v: f64, places: i32) -> f64 {
    let f = 10f64.powi(places);
    (v * f).round() / f
}

fn as_num(v: Option<&Value>) -> Option<f64> {
    match v {
        Some(Value::Number(n)) => n.as_f64().filter(|x| x.is_finite()),
        _ => None,
    }
}

fn as_bool(v: Option<&Value>) -> Option<bool> {
    match v {
        Some(Value::Bool(b)) => Some(*b),
        _ => None,
    }
}

fn as_str(v: Option<&Value>) -> Option<&str> {
    match v {
        Some(Value::String(s)) => Some(s),
        _ => None,
    }
}

/// niente caratteri di controllo: il nome finisce in file di testo e menu
pub fn clean_name(v: &str) -> Option<String> {
    let n: String = v
        .chars()
        .filter(|c| !(*c <= '\u{1f}' || *c == '\u{7f}'))
        .collect();
    let n = n.trim();
    let n: String = n.chars().take(limits::MAX_NAME).collect();
    if n.is_empty() {
        None
    } else {
        Some(n)
    }
}

/// L'ingresso stereo di VB-CABLE, quello su cui suonano le app. Di solito «CABLE Input»; appena
/// installato, prima che Windows lo rinomini, «Speakers (VB-Audio Virtual Cable)». Mai «CABLE In
/// 16 Ch», il cavo a 16 canali che il pacchetto installa accanto. 0 = il nome giusto, 1 = quello
/// provvisorio, None = non è lui
pub fn cable_input_rank(name: &str) -> Option<u8> {
    let n = name.to_lowercase();
    if n.contains("16 ch") || n.contains("16ch") {
        return None;
    }
    if n.starts_with("cable input") {
        Some(0)
    } else if n.contains("vb-audio virtual cable") {
        Some(1)
    } else {
        None
    }
}

/// Un'uscita qualsiasi di VB-CABLE («CABLE Input», «CABLE In 16 Ch», o «Speakers (VB-Audio Virtual
/// Cable)» appena installato). Non è mai un'uscita vera: da lì l'audio tornerebbe su se stesso.
/// Quale ingresso del cavo usare lo dice `cable_input_rank`.
pub fn is_virtual_cable(name: &str) -> bool {
    let n = name.to_lowercase();
    n.starts_with("cable ") || n.contains("vb-audio virtual cable")
}

pub fn clean_app(v: &str) -> Option<String> {
    let base = v.rsplit(['\\', '/']).next().unwrap_or("");
    let a: String = base
        .chars()
        .filter(|c| !(*c <= '\u{1f}' || *c == '\u{7f}' || *c == '"'))
        .collect();
    let a = a.trim().to_lowercase();
    let a: String = a.chars().take(limits::MAX_APP).collect();
    if a.is_empty() {
        None
    } else {
        Some(a)
    }
}

pub fn clean_band(v: &Value) -> Option<Band> {
    let o = v.as_object()?;
    let freq = as_num(o.get("Freq"))?;
    let mut q = as_num(o.get("Q")).unwrap_or(DEFAULT_Q);
    if q <= 0.0 {
        q = DEFAULT_Q;
    }
    // un tipo sconosciuto (da una versione futura) vale come campana, invece di rifiutare il profilo
    let kind: FilterKind = o.get("Type").and_then(|t| serde_json::from_value(t.clone()).ok()).unwrap_or_default();
    Some(Band {
        freq: clamp(freq, limits::FREQ_MIN, limits::FREQ_MAX),
        // senza guadagno (passa-alto, passa-basso, notch): sempre 0, così i confronti tornano
        gain: if kind.has_gain() {
            round_to(clamp(as_num(o.get("Gain")).unwrap_or(0.0), -limits::GAIN, limits::GAIN), 2)
        } else {
            0.0
        },
        q: round_to(clamp(q, limits::Q_MIN, limits::Q_MAX), 2),
        kind,
    })
}

pub fn clean_bands(v: &Value) -> Option<Vec<Band>> {
    let arr = v.as_array()?;
    if arr.is_empty() || arr.len() > limits::MAX_BANDS {
        return None;
    }
    let mut out = Vec::with_capacity(arr.len());
    for x in arr {
        out.push(clean_band(x)?);
    }
    Some(out)
}

pub fn clean_preamp(v: &Value) -> Option<f64> {
    let n = as_num(Some(v))?;
    Some(round_to(clamp(n, limits::PREAMP_MIN, limits::PREAMP_MAX), 1))
}

// ---------- file .meq (condividere un profilo) ----------

pub const PROFILE_FILE_EXT: &str = "meq";
/// un profilo vero pesa ~1 KB: oltre è un file sbagliato
pub const PROFILE_FILE_MAX: u64 = 64 * 1024;

pub fn profile_file(p: &Profile) -> String {
    let v = serde_json::json!({
        "MinimalEQ": 1,
        "Name": p.name,
        "Preamp": p.preamp,
        "AutoPreamp": p.auto_preamp,
        "Bands": p.bands.iter().map(|b| serde_json::to_value(b).unwrap_or_default()).collect::<Vec<_>>(),
        "Apps": p.apps,
    });
    serde_json::to_string_pretty(&v).unwrap_or_default() + "\n"
}

/// `None` = non è un profilo di MinimalEQ (o è rovinato). Valori fuori misura vengono riportati nei limiti.
pub fn parse_profile_file(text: &str) -> Option<Profile> {
    let raw: Value = serde_json::from_str(text).ok()?;
    let r = raw.as_object()?;
    if r.get("MinimalEQ") != Some(&Value::from(1)) {
        return None;
    }
    let name = clean_name(as_str(r.get("Name"))?)?;
    let bands = clean_bands(r.get("Bands")?)?;
    let mut apps: Vec<String> = Vec::new();
    if let Some(Value::Array(list)) = r.get("Apps") {
        for a in list.iter().take(limits::MAX_APPS) {
            if let Some(app) = as_str(Some(a)).and_then(clean_app) {
                if !apps.contains(&app) {
                    apps.push(app);
                }
            }
        }
    }
    Some(Profile {
        name,
        preamp: r.get("Preamp").and_then(clean_preamp).unwrap_or(0.0),
        auto_preamp: as_bool(r.get("AutoPreamp")).unwrap_or(true),
        bands,
        apps,
        off: false,
        preset: false,
    })
}

/// Porta fedele di `sanitizeSettings`: qualsiasi JSON (o niente) diventa impostazioni valide.
pub fn sanitize_settings(raw: Option<&Value>) -> Settings {
    let empty = serde_json::Map::new();
    let r = raw.and_then(|v| v.as_object()).unwrap_or(&empty);

    let mut s = Settings {
        profiles: Vec::new(),
        default_profile: String::new(),
        manual_profile: as_str(r.get("ManualProfile")).map(|x| x.to_string()),
        auto_switch: as_bool(r.get("AutoSwitch")).unwrap_or(true),
        bypass: r.get("Bypass") == Some(&Value::Bool(true)),
        light: r.get("Light") == Some(&Value::Bool(true)),
        oled: r.get("Oled") == Some(&Value::Bool(true)),
        wave: as_str(r.get("Wave")).map(|x| x.to_string()),
        // "PerApp" nei file vecchi si ignora: l'EQ per app è il senso stesso di MinimalEQ e
        // ora è sempre attivo dove il motore c'è (vedi `Engine::per_app_on`)
        park_device: as_str(r.get("ParkDevice"))
            .filter(|x| x.len() < 300)
            .map(|x| x.to_string()),
        output: as_str(r.get("Output"))
            .filter(|x| !x.is_empty() && x.len() < 300)
            .map(|x| x.to_string()),
        // spento di serie: lo accendi tu (MinimalEQ è pensato anche per giocare: zero lavoro inutile)
        spectrum: r.get("Spectrum") == Some(&Value::Bool(true)),
        // spento di serie: abbassa un po' tutti i profili, lo accendi tu
        equal_loudness: r.get("EqualLoudness") == Some(&Value::Bool(true)),
        loudness: r.get("Loudness") == Some(&Value::Bool(true)),
        loudness_level: r.get("LoudnessLevel").and_then(|v| v.as_f64()).filter(|v| v.is_finite()).map_or(default_loudness_level(), |v| v.clamp(0.0, 40.0)),
        tips: r.get("Tips") != Some(&Value::Bool(false)),
        overlay: r.get("Overlay") != Some(&Value::Bool(false)),
        keys: sanitize_keys(r.get("Keys")),
        chosen: Default::default(),
        app_names: Default::default(),
        headphones: None,
        crossfeed: r.get("Crossfeed") == Some(&Value::Bool(true)),
        headphones_output: match r.get("HeadphonesOutput") {
            Some(Value::Object(o)) => match (as_str(o.get("Id")), as_str(o.get("Name"))) {
                (Some(id), Some(name)) if !id.is_empty() && id.len() < 300 => {
                    Some(OutputRef { id: id.to_string(), name: name.chars().take(80).collect() })
                }
                _ => None,
            },
            _ => None,
        },
        base_profile: None,
        presets_added: r.get("PresetsAdded") == Some(&Value::Bool(true)),
    };
    let list: Vec<&Value> = match r.get("Profiles") {
        Some(Value::Array(a)) => a.iter().take(limits::MAX_PROFILES).collect(),
        _ => Vec::new(),
    };
    for item in list {
        let Some(p) = item.as_object() else { continue };
        let Some(name) = as_str(p.get("Name")).and_then(clean_name) else { continue };
        if find_index(&s, Some(&name)).is_some() {
            continue;
        }
        let mut apps: Vec<String> = Vec::new();
        if let Some(Value::Array(a)) = p.get("Apps") {
            for x in a.iter().take(limits::MAX_APPS) {
                // la stessa app può stare in più profili, ma una volta sola per profilo
                if let Some(app) = as_str(Some(x)).and_then(clean_app) {
                    if !apps.contains(&app) {
                        apps.push(app);
                    }
                }
            }
        }
        let bands = p
            .get("Bands")
            .and_then(clean_bands)
            .unwrap_or_else(|| flat_profile(&name).bands);
        s.profiles.push(Profile {
            name,
            preamp: p.get("Preamp").and_then(clean_preamp).unwrap_or(0.0),
            auto_preamp: as_bool(p.get("AutoPreamp")).unwrap_or(true),
            bands,
            apps,
            off: p.get("Off") == Some(&Value::Bool(true)),
            preset: p.get("Preset") == Some(&Value::Bool(true)),
        });
    }
    if s.profiles.is_empty() {
        s.profiles.push(flat_profile(DEFAULT_PROFILE_NAME));
    }

    let def_name = as_str(r.get("DefaultProfile"))
        .and_then(|n| find_index(&s, Some(n)))
        .map(|i| s.profiles[i].name.clone())
        .unwrap_or_else(|| s.profiles[0].name.clone());
    // Le versioni precedenti chiamavano il profilo di base "Flat": diventa "Predefinito"
    let def_name = if def_name.to_lowercase() == "flat"
        && find_index(&s, Some(DEFAULT_PROFILE_NAME)).is_none()
    {
        if s.manual_profile.as_deref().map(|x| x.to_lowercase()) == Some("flat".into()) {
            s.manual_profile = Some(DEFAULT_PROFILE_NAME.to_string());
        }
        let i = find_index(&s, Some(&def_name)).unwrap();
        s.profiles[i].name = DEFAULT_PROFILE_NAME.to_string();
        DEFAULT_PROFILE_NAME.to_string()
    } else {
        def_name
    };
    s.default_profile = def_name;
    s.manual_profile = s
        .manual_profile
        .as_deref()
        .and_then(|n| find_index(&s, Some(n)))
        .map(|i| s.profiles[i].name.clone());
    // il profilo scelto per ogni app: solo se esiste ed è davvero collegato a quell'app
    if let Some(Value::Object(m)) = r.get("Chosen") {
        for (exe, v) in m.iter().take(limits::MAX_PROFILES * limits::MAX_APPS) {
            let (Some(exe), Some(name)) = (clean_app(exe), as_str(Some(v))) else { continue };
            if let Some(p) = family(&s, &exe).into_iter().find(|p| p.name.to_lowercase() == name.to_lowercase()) {
                let n = p.name.clone();
                s.chosen.insert(exe, n);
            }
        }
    }
    // correzione delle cuffie: nome, acceso o spento, filtri come quelli dei profili
    if let Some(Value::Object(h)) = r.get("Headphones") {
        if let (Some(name), Some(bands)) = (as_str(h.get("Name")).and_then(clean_name), h.get("Bands").and_then(clean_bands)) {
            let tone = |k: &str| h.get(k).and_then(|v| v.as_f64()).map_or(0.0, clean_tone);
            s.headphones = Some(Headphones { name, on: h.get("On") != Some(&Value::Bool(false)), bands, bass: tone("Bass"), treble: tone("Treble") });
        }
    }
    // il profilo scelto per tutto il PC: solo se esiste (e non è già il predefinito)
    s.base_profile = as_str(r.get("BaseProfile"))
        .and_then(|n| find_index(&s, Some(n)))
        .map(|i| s.profiles[i].name.clone())
        .filter(|n| *n != s.default_profile);
    if let Some(Value::Object(m)) = r.get("AppNames") {
        for (exe, v) in m.iter().take(limits::MAX_PROFILES * limits::MAX_APPS) {
            let (Some(exe), Some(name)) = (clean_app(exe), as_str(Some(v)).and_then(clean_name)) else { continue };
            s.app_names.insert(exe, name);
        }
    }
    s
}

/// Nomi che Windows dà a un'uscita quando non sa come si chiama davvero: da soli non dicono
/// niente (due paia di casse sono entrambe "Altoparlanti"), quindi in quel caso si mostra il
/// nome del dispositivo, che sta tra parentesi.
const GENERIC_OUTPUTS: &[&str] = &[
    "altoparlanti", "speakers", "speaker", "cuffie", "cuffia", "headphones", "headphone",
    "headset", "auricolari", "earphones", "dispositivo audio", "audio device", "uscita audio",
    "audio output", "uscita linea", "line out", "digital output", "uscita digitale",
];

/// La parte che conta del nome di un'uscita audio. Windows li scrive come
/// "<nome dell'uscita> (<nome del dispositivo>)": si tiene il primo, perché è quello che l'utente
/// riconosce ("Cuffie Blu", "G27Q"), tranne quando è una parola generica buona per qualsiasi cosa
/// — lì vale il secondo ("Altoparlanti (Creative Pebble Pro)" → "Creative Pebble Pro").
pub fn short_output_name(name: &str) -> &str {
    let name = name.trim();
    let Some(open) = name.find(" (") else { return name };
    if !name.ends_with(')') {
        return name;
    }
    let head = name[..open].trim();
    let tail = name[open + 2..name.len() - 1].trim();
    if tail.is_empty() {
        return if head.is_empty() { name } else { head };
    }
    if head.is_empty() || GENERIC_OUTPUTS.contains(&head.to_lowercase().as_str()) {
        return tail;
    }
    head
}

#[cfg(test)]
mod tests {
    use super::*;

    /// i nomi veri di una macchina Windows: si mostra la parte che distingue un'uscita dall'altra
    #[test]
    fn del_nome_di_unuscita_si_mostra_la_parte_che_conta() {
        let short = short_output_name;
        assert_eq!(short("Cuffie Blu (Realtek USB Audio)"), "Cuffie Blu");
        assert_eq!(short("G27Q (NVIDIA High Definition Audio)"), "G27Q");
        assert_eq!(short("Realtek Digital Output (Realtek USB Audio)"), "Realtek Digital Output");
        // "Altoparlanti" da solo non distingue niente: vale il nome del dispositivo
        assert_eq!(short("Altoparlanti (Creative Pebble Pro)"), "Creative Pebble Pro");
        assert_eq!(short("Altoparlanti (Yeti Classic)"), "Yeti Classic");
        assert_eq!(short("Speakers (2- USB Audio Device)"), "2- USB Audio Device");
        // niente parentesi, parentesi vuote o nome strano: si lascia com'è
        assert_eq!(short("Cuffie Blu"), "Cuffie Blu");
        assert_eq!(short("Altoparlanti ()"), "Altoparlanti");
        assert_eq!(short("CABLE Input (VB-Audio Virtual Cable"), "CABLE Input (VB-Audio Virtual Cable");
        assert_eq!(short(""), "");
    }

    #[test]
    fn settings_vuote_danno_il_profilo_predefinito() {
        let s = sanitize_settings(None);
        assert_eq!(s.profiles.len(), 1);
        assert_eq!(s.default_profile, DEFAULT_PROFILE_NAME);
        assert_eq!(s.profiles[0].bands.len(), 10);
        assert!(s.auto_switch);
    }

    #[test]
    fn flat_diventa_predefinito() {
        let raw = serde_json::json!({
            "Profiles": [{ "Name": "Flat", "Bands": [{ "Freq": 100, "Gain": 1, "Q": 1 }] }],
            "DefaultProfile": "Flat",
            "ManualProfile": "flat",
        });
        let s = sanitize_settings(Some(&raw));
        assert_eq!(s.default_profile, DEFAULT_PROFILE_NAME);
        assert_eq!(s.manual_profile.as_deref(), Some(DEFAULT_PROFILE_NAME));
    }

    #[test]
    fn l_ingresso_di_vb_cable_si_riconosce_anche_appena_installato() {
        assert_eq!(cable_input_rank("CABLE Input (VB-Audio Virtual Cable)"), Some(0));
        assert_eq!(cable_input_rank("Speakers (VB-Audio Virtual Cable)"), Some(1));
        assert_eq!(cable_input_rank("CABLE In 16 Ch (VB-Audio Virtual Cable)"), None);
        assert_eq!(cable_input_rank("CABLE In 16ch (VB-Audio Virtual Cable)"), None);
        assert_eq!(cable_input_rank("Realtek HD Audio 2nd output (Realtek(R) Audio)"), None);
    }

    /// ogni uscita del cavo (anche quella a 16 canali) non è un'uscita vera
    #[test]
    fn ogni_uscita_di_vb_cable_e_il_cavo() {
        assert!(is_virtual_cable("CABLE Input (VB-Audio Virtual Cable)"));
        assert!(is_virtual_cable("CABLE In 16 Ch (VB-Audio Virtual Cable)"));
        assert!(is_virtual_cable("Speakers (VB-Audio Virtual Cable)"));
        assert!(is_virtual_cable("cable input"));
        assert!(!is_virtual_cable("Cuffie Blu (Realtek USB Audio)"));
        assert!(!is_virtual_cable("Cablecom Speakers"));
    }

    #[test]
    fn un_file_di_autoeq_diventa_una_correzione() {
        let txt = "Preamp: -6.4 dB
Filter 1: ON LSC Fc 105 Hz Gain 5.5 dB Q 0.70
Filter 2: ON PK Fc 2400 Hz Gain -3.1 dB Q 1.41
Filter 3: OFF PK Fc 3000 Hz Gain 2 dB Q 1
Filter 4: ON HSC Fc 10000 Hz Gain -2.0 dB Q 0.70
";
        let b = parse_parametric_eq(txt).unwrap();
        assert_eq!(b.len(), 3);
        assert_eq!(b[0].kind, FilterKind::LowShelf);
        assert_eq!((b[0].freq, b[0].gain, b[0].q), (105.0, 5.5, 0.7));
        assert_eq!(b[1].kind, FilterKind::Peak);
        assert_eq!(b[2].kind, FilterKind::HighShelf);
        assert!(parse_parametric_eq("ciao").is_none());
        // la tabella copiata dal sito, con tab o una cella per riga
        let table = "Filter Type\tCenter frequency (Hz)\tQ factor\tGain (dB)\nLow-shelf\t105\t0.70\t7.7\nPeaking\t89\t0.52\t-3.0\nHigh-shelf\t10000\t0.70\t-1.4";
        let t = parse_parametric_eq(table).unwrap();
        assert_eq!(t.len(), 3);
        assert_eq!((t[0].kind, t[0].freq, t[0].q, t[0].gain), (FilterKind::LowShelf, 105.0, 0.7, 7.7));
        assert_eq!((t[1].kind, t[1].freq, t[1].q, t[1].gain), (FilterKind::Peak, 89.0, 0.52, -3.0));
        let per_riga = table.replace('\t', "\n");
        assert_eq!(parse_parametric_eq(&per_riga).unwrap().len(), 3);
        // la tabella «10-band Graphic Eq»: frequenza e guadagno, campane d'ottava
        let graphic = "Frequency (Hz)\tGain (dB)\n31\t4.3\n63\t0.2\n125\t-1.4\n250\t-3.5\n500\t1.9\n1000\t0.8\n2000\t2.0\n4000\t1.1\n8000\t-1.9\n16000\t-11.5";
        let g = parse_parametric_eq(graphic).unwrap();
        assert_eq!(g.len(), 10);
        assert_eq!((g[0].kind, g[0].freq, g[0].gain), (FilterKind::Peak, 31.0, 4.3));
        assert_eq!((g[9].freq, g[9].gain), (16000.0, -11.5));
        // numeri senza intestazione non sono una correzione
        assert!(parse_parametric_eq("31 4.3\n63 0.2\n125 -1.4").is_none());
        assert_eq!(headphones_name("C:\\Download\\Sennheiser HD 650 ParametricEQ.txt"), "Sennheiser HD 650");
        // e si legge dal file delle impostazioni
        let raw = serde_json::json!({ "Headphones": { "Name": "HD 650", "On": false, "Bands": [{ "Freq": 105.0, "Gain": 5.5, "Q": 0.7, "Type": "lowshelf" }] } });
        let s = sanitize_settings(Some(&raw));
        let h = s.headphones.unwrap();
        assert!(!h.on);
        assert_eq!(h.bands[0].kind, FilterKind::LowShelf);
    }

    #[test]
    fn i_nomi_delle_app_si_leggono_ripuliti() {
        let raw = serde_json::json!({
            "AppNames": { "C:\\Giochi\\MSEDGE.EXE": "  Microsoft Edge ", "vuota.exe": "   ", "n.exe": 3 },
        });
        let s = sanitize_settings(Some(&raw));
        assert_eq!(s.app_names.get("msedge.exe").map(String::as_str), Some("Microsoft Edge"));
        assert_eq!(s.app_names.len(), 1);
        // e tornano uguali nel file
        let back = serde_json::to_value(&s).unwrap();
        assert_eq!(back["AppNames"]["msedge.exe"], "Microsoft Edge");
    }

    #[test]
    fn unapp_puo_stare_in_piu_profili_e_ne_suona_uno() {
        let raw = serde_json::json!({
            "Profiles": [
                { "Name": "A", "Apps": ["SPOTIFY.EXE", "c:\\x\\game.exe", "spotify.exe"] },
                { "Name": "B", "Apps": ["spotify.exe"] },
            ],
            "Chosen": { "spotify.exe": "b", "game.exe": "B", "altro.exe": "A" },
        });
        let s = sanitize_settings(Some(&raw));
        // una volta sola per profilo, ma in tutti e due
        assert_eq!(s.profiles[0].apps, vec!["spotify.exe", "game.exe"]);
        assert_eq!(s.profiles[1].apps, vec!["spotify.exe"]);
        // la scelta vale solo se il profilo contiene davvero l'app
        assert_eq!(s.chosen.get("spotify.exe").map(String::as_str), Some("B"));
        assert!(!s.chosen.contains_key("game.exe"));
        assert!(!s.chosen.contains_key("altro.exe"));
        assert_eq!(app_profile(&s, "spotify.exe").map(|p| p.name.as_str()), Some("B"));
        assert_eq!(app_profile(&s, "game.exe").map(|p| p.name.as_str()), Some("A"));
    }

    #[test]
    fn valori_fuori_misura_rientrano_nei_limiti() {
        let b = clean_band(&serde_json::json!({ "Freq": 999999, "Gain": 99, "Q": -1 })).unwrap();
        assert_eq!(b.freq, limits::FREQ_MAX);
        assert_eq!(b.gain, limits::GAIN);
        assert_eq!(b.q, DEFAULT_Q);
    }

    #[test]
    fn file_meq_va_e_torna() {
        let mut p = flat_profile("Test");
        p.bands[0].gain = 3.5;
        p.apps.push("cs2.exe".into());
        let round = parse_profile_file(&profile_file(&p)).unwrap();
        assert_eq!(round.name, "Test");
        assert_eq!(round.bands[0].gain, 3.5);
        assert_eq!(round.apps, vec!["cs2.exe"]);
        assert!(parse_profile_file("{\"MinimalEQ\":2}").is_none());
        assert!(parse_profile_file("non json").is_none());
    }

    #[test]
    fn tasti_rapidi_e_overlay() {
        let s = sanitize_settings(Some(&serde_json::json!({})));
        assert!(s.overlay);
        assert_eq!(s.keys, HotKeys::default());
        let s = sanitize_settings(Some(&serde_json::json!({
            "Overlay": false,
            "Keys": { "Panel": "Ctrl+Shift+A", "Start": "", "Create": "F11; rm -rf" }
        })));
        assert!(!s.overlay);
        assert_eq!(s.keys.panel, "Ctrl+Shift+A");
        assert_eq!(s.keys.start, "");
        assert_eq!(s.keys.create, "F10");
    }
}
