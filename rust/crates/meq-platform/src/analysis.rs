//! Analisi intelligente: dall'audio di una sola app (stereo, 48 kHz) lo spettro medio sulle 10 bande
//! dell'EQ, il riconoscimento del tipo di audio e i profili proposti per ogni obiettivo.

use meq_core::api::{AnalysisGoal, AnalysisMsg, AnalysisProposal};
use meq_core::dsp::band_db;
use meq_core::model::{Band, FilterKind, DEFAULT_Q};
use std::collections::BTreeMap;

pub const RATE: u32 = 48000;
const N: usize = 8192;
const HOP: usize = 4096;
const SILENCE_DB: f64 = -55.0;
const FREQS: [f64; 10] = [31.0, 62.0, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0, 16000.0];
/// l'ascolto si chiude da solo dopo 15 minuti utili (e il profilo si crea da sé)
pub const MAX_SECONDS: f64 = 900.0;

/// spettro medio (energia per ottava, come `shape()`) di un mix commerciale ben bilanciato: il
/// riferimento verso cui correggere. Misurato (29/11/2026) come media di 104 brani interi, 8 per
/// ognuno di 13 generi (acustica, classica, colonne sonore, elettronica, indie, jazz e blues,
/// latino, lofi e ambient, metal, pop, rap, rnb e soul, rock), con lo spettro medio dell'energia.
/// Quello di prima, scritto a mano, voleva ~11 dB di acuti in più della musica vera: l'analisi
/// alzava gli acuti a tutto, e il preamp poi abbassava tutto il resto.
/// Resta per la Playlist (generi mescolati) e per tutto quello che non è musica
const REFERENCE: [f64; 10] = [-7.5, 4.5, 4.5, 3.2, 2.9, 1.5, -1.5, -6.1, -10.9, -19.2];

/// La musica però non ha una forma sola: fra un brano pop e uno di classica, a 8 kHz, ci sono ~20 dB.
/// Con un riferimento unico l'analisi toglieva acuti al pop e al rock, li alzava al jazz e tagliava
/// i bassi al rap: correggeva il genere invece del brano. Pestana e altri (AES 2013, 772 numeri uno
/// 1950-2010) trovano la stessa cosa: bassi molto estesi in elettronica e hip-hop, acuti che scendono
/// di più in jazz e folk. Medie dei 104 brani (29/11/2026), per famiglia. Sui campioni, tenendo
/// fuori ogni volta il brano provato, la correzione media scende da 1.2 a 1.0 dB e i brani con una
/// banda corretta di oltre 3 dB da 42 a 26; spostare un genere di famiglia cambia poco (±0.01 dB)
/// e questa divisione è quella in cui ogni brano finisce più spesso nella famiglia del suo genere
/// (75 su 104). Il pop, misurato bene, ha i bassi dell'elettronica (62 Hz +8.7) e sta con lei.
/// rap, elettronica, pop, latino, rnb e soul (40 brani)
const REFERENCE_MUSIC_BASS: [f64; 10] = [-1.1, 7.9, 4.5, 2.7, 2.7, 1.1, -1.8, -4.6, -6.7, -13.7];
/// rock, indie, metal (24 brani)
const REFERENCE_MUSIC_BAND: [f64; 10] = [-10.0, 3.4, 4.0, 1.8, 0.9, 0.9, -0.2, -3.4, -8.2, -16.1];
/// jazz e blues, classica, lofi e ambient, colonne sonore, acustica (40 brani)
const REFERENCE_MUSIC_ACOUSTIC: [f64; 10] = [-12.3, 1.8, 4.8, 4.6, 4.4, 2.4, -2.1, -9.3, -16.8, -26.5];

/// la famiglia di un brano di musica: decide verso quale forma si corregge
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MusicFamily {
    Bass,
    Band,
    Acoustic,
}

impl MusicFamily {
    const ALL: [MusicFamily; 3] = [MusicFamily::Bass, MusicFamily::Band, MusicFamily::Acoustic];

    fn reference(self) -> &'static [f64; 10] {
        match self {
            MusicFamily::Bass => &REFERENCE_MUSIC_BASS,
            MusicFamily::Band => &REFERENCE_MUSIC_BAND,
            MusicFamily::Acoustic => &REFERENCE_MUSIC_ACOUSTIC,
        }
    }

    /// come la si legge nel risultato ("musica · band")
    pub fn label(self) -> &'static str {
        match self {
            MusicFamily::Bass => "bassi forti",
            MusicFamily::Band => "band",
            MusicFamily::Acoustic => "acustica",
        }
    }
}

/// la famiglia la cui forma è più vicina a quella misurata (dopo aver allineato i medi, come fa la
/// correzione). Si guarda da 62 Hz a 8 kHz: sotto e sopra conta troppo la sorgente (sub, codec).
/// Quanto aiuta sui 104 brani dei campioni è scritto sopra i riferimenti. Quando "sbaglia"
/// (una colonna sonora piena di bassi presa per elettronica) è perché il brano somiglia davvero
/// all'altra famiglia, e la correzione resta piccola
pub fn music_family(m: &[f64; 10]) -> MusicFamily {
    let distance = |r: &[f64; 10]| {
        let d: Vec<f64> = (0..10).map(|b| r[b] - m[b]).collect();
        let anchor = (d[3] + d[4] + d[5] + d[6] + d[7]) / 5.0;
        (1..=8).map(|b| (d[b] - anchor).powi(2)).sum::<f64>()
    };
    MusicFamily::ALL
        .into_iter()
        .min_by(|a, b| distance(a.reference()).total_cmp(&distance(b.reference())))
        .unwrap_or(MusicFamily::Band)
}

/// Giochi e film non sono mixati come una canzone: hanno molti più acuti (gli sparatutto ~10 dB a
/// 16 kHz). Confrontati con la musica sembravano "troppo brillanti" e l'analisi tagliava gli acuti a
/// tutti, anche al profilo competitivo, che vuole proprio quelli. Ognuno si confronta con la media
/// della sua categoria, misurata (17/11/2026) sui campioni:
/// sparatutto competitivi e battle royale (16 clip)
/// (ricalcolati il 28/11/2026 con lo spettro medio dell'energia, non più dei dB)
const REFERENCE_GAME_COMPETITIVE: [f64; 10] = [1.1, 6.0, 4.3, 2.0, 0.9, 0.2, -0.7, -2.4, -3.8, -9.9];
/// tutti gli altri giochi: storia, open-world, rpg, horror, tattici, corse, sport, strategia (81 clip)
const REFERENCE_GAME_CINEMATIC: [f64; 10] = [-4.0, 2.6, 3.1, 2.4, 2.4, 0.9, -1.2, -4.5, -7.5, -16.5];
/// film e serie: le 35 clip (su 64, 8 generi, 30/11/2026) che l'analisi riconosce come film. Le
/// altre suonano da voce (dialoghi, sitcom, documentari) o da musica e usano quei riferimenti.
/// Prime Video taglia sopra i 16 kHz, ma lì un film ha così poca energia che la banda dei 16 kHz
/// cambia di ~0.2 dB (misurato sulle clip di RaiPlay, che arrivano a 19 kHz).
/// Famiglie per genere come la musica: correzione media 0.82 -> 0.70 dB, troppo poco per valerne la
/// pena, anche perché sul profilo Cinema la correzione resta entro ±3 dB
const REFERENCE_FILM: [f64; 10] = [-0.9, 4.8, 3.3, 2.8, 3.1, 1.6, -1.6, -5.8, -8.7, -17.6];

/// il riferimento giusto per l'obiettivo e per chi suona: la musica (e la voce) col suo, i
/// giochi e i film col loro
fn reference(goal: AnalysisGoal, kind: AppKind) -> &'static [f64; 10] {
    match goal {
        AnalysisGoal::Competitive => &REFERENCE_GAME_COMPETITIVE,
        AnalysisGoal::Cinematic if kind == AppKind::Video => &REFERENCE_FILM,
        AnalysisGoal::Cinematic => &REFERENCE_GAME_CINEMATIC,
        _ => &REFERENCE,
    }
}

/// Playlist: al massimo così su o giù (dB), perché il profilo vale per ogni genere che ascolti
const PLAYLIST_LIMIT_DB: f64 = 3.0;

const MUSIC_APPS: &[&str] = &[
    "spotify.exe",
    "music.ui.exe",
    "applemusic.exe",
    "itunes.exe",
    "tidal.exe",
    "deezer.exe",
    "amazon music.exe",
    "foobar2000.exe",
    "musicbee.exe",
    "aimp.exe",
    "winamp.exe",
    "youtube music desktop app.exe",
    "qobuz.exe",
];

/// browser e lettori: da qui arrivano film, serie, video, ma anche musica e podcast (decide
/// l'ascolto). Un programma che non è in nessun elenco è quasi sempre un gioco
const VIDEO_APPS: &[&str] = &[
    "msedge.exe",
    "chrome.exe",
    "firefox.exe",
    "brave.exe",
    "opera.exe",
    "vivaldi.exe",
    "arc.exe",
    "librewolf.exe",
    "waterfox.exe",
    "vlc.exe",
    "mpv.exe",
    "mpc-hc.exe",
    "mpc-hc64.exe",
    "mpc-be.exe",
    "mpc-be64.exe",
    "potplayer.exe",
    "potplayermini.exe",
    "potplayermini64.exe",
    "smplayer.exe",
    "wmplayer.exe",
    "video.ui.exe",
    "microsoft.media.player.exe",
    "wwahost.exe",
    "primevideo.exe",
    "netflix.exe",
    "kodi.exe",
    "plex.exe",
    "stremio.exe",
    "jellyfin media player.exe",
];

/// chiamate e chat vocali
const VOICE_APPS: &[&str] = &[
    "discord.exe",
    "ms-teams.exe",
    "teams.exe",
    "zoom.exe",
    "skype.exe",
    "whatsapp.exe",
    "whatsapp.root.exe",
    "telegram.exe",
    "teamspeak.exe",
    "ts3client_win64.exe",
];

/// da dove arriva l'audio
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppKind {
    Music,
    Video,
    Voice,
    /// non in elenco: di solito un gioco
    Other,
}

pub fn app_kind(exe: &str) -> AppKind {
    let exe = exe.to_lowercase();
    if MUSIC_APPS.contains(&exe.as_str()) {
        AppKind::Music
    } else if VIDEO_APPS.contains(&exe.as_str()) {
        AppKind::Video
    } else if VOICE_APPS.contains(&exe.as_str()) {
        AppKind::Voice
    } else {
        AppKind::Other
    }
}

/// Le misure del carattere dell'audio, tarate su campioni veri (musica di sei generi, film,
/// serie, video parlati, podcast, giochi)
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Traits {
    /// colpi improvvisi negli acuti al secondo (spari, passi, impatti)
    pub hits: f64,
    /// quanto è stereo: energia dei lati / energia del centro (0 = mono)
    pub width: f64,
    /// piattezza dello spettro (0 = note pure, 1 = fruscio)
    pub flat: f64,
    /// stabilità dello spettro a 250 ms di distanza: note tenute
    pub stab: f64,
    /// ritmo: quanto si ripetono gli attacchi tra 0.25 e 1.5 s
    pub beat: f64,
    /// quota di micro-pause (10 dB sotto il secondo attorno): le pause tra le sillabe
    pub pauses: f64,
    /// bassi profondi attorno ai 62 Hz rispetto ai medi (dB)
    pub sub: f64,
    /// gamma dinamica (LU, EBU Tech 3342): quanto cambia il volume tra le parti piano e forti.
    /// Misurata ma non usata per riconoscere: sulle clip (27/11/2026) le categorie si sovrappongono
    /// troppo (film 3.8-21.5, sandbox 4.7-29.6); serve per tarature future con ascolti più lunghi
    pub lra: f64,
}

/// ritmo regolare, note tenute, o suono "pulito" e senza pause
fn sounds_like_music(t: &Traits) -> bool {
    // "pulito e senza pause": il jazz ha qualche pausa tra le note (fino a ~0.11), il parlato
    // con musica sotto (documentari) parte da ~0.16
    t.beat >= 0.23 || t.stab >= 0.75 || (t.flat < 0.022 && t.pauses < 0.13)
}

/// tante micro-pause, quasi mono, niente bassi profondi
fn sounds_like_voice(t: &Traits) -> bool {
    // bassi: un po' di musica o di gioco sotto la voce (audiolibri, dirette) resta voce; i film
    // col parlato hanno bassi più profondi (sopra i +3 dB)
    t.pauses >= 0.14 && t.width < 0.1 && t.sub < 3.0
}

/// che tipo di audio è (e l'obiettivo che gli si addice), dal programma e dal suono
pub fn classify(kind: AppKind, t: &Traits) -> (AnalysisGoal, &'static str) {
    match kind {
        AppKind::Music => return (AnalysisGoal::Balanced, "musica"),
        AppKind::Voice => return (AnalysisGoal::Balanced, "voce"),
        _ => {}
    }
    if kind == AppKind::Video {
        // musica e voce si cercano solo nei browser e nelle app video. Un'app fuori dagli elenchi è
        // quasi sempre un gioco, e i giochi ingannano: il looting di Tarkov (clic secchi, silenzi,
        // quasi mono) misura come un podcast, la radio di Forza o la colonna sonora degli scontri di
        // Cyberpunk come musica. Un gioco resta un gioco.
        if sounds_like_music(t) {
            return (AnalysisGoal::Balanced, "musica");
        }
        if sounds_like_voice(t) {
            return (AnalysisGoal::Balanced, "voce o podcast");
        }
        return (AnalysisGoal::Cinematic, "film o serie");
    }
    if sounds_competitive(t) {
        (AnalysisGoal::Competitive, "gioco d'azione")
    } else {
        (AnalysisGoal::Cinematic, "gioco")
    }
}

/// sparatutto competitivi e battle royale (36 clip di gioco): suono "ruvido", con spettro piatto e
/// poco tenuto (CS2, Valorant, Warzone, PUBG: piattezza 0.10-0.14, stabilità 0.48-0.62), con
/// qualche pausa. I giochi di storia, horror e tattici hanno uno spettro più pieno e tenuto (piattezza
/// 0.03-0.07) anche quando sparano tanto (Tarkov, Ready or Not, Hogwarts): contare i colpi da solo li
/// scambiava per competitivi. R6 è più pulito degli altri, ma ha colpi fittissimi.
fn sounds_competitive(t: &Traits) -> bool {
    // fruscio forte e uniforme (vento e pioggia di Gray Zone, 0.19) non è uno sparatutto
    // senza pause (combattimento continuo) serve uno spettro che cambia ancora di più: Overwatch
    // (stabilità 0.43) sì, gli scontri di Dead Space (0.58) no
    let rough = t.flat >= 0.09 && t.flat < 0.16 && t.stab < 0.62 && (t.pauses >= 0.03 || t.stab < 0.5);
    // quasi tutto silenzio con qualche suono isolato (Minecraft: 0.42) è un gioco tranquillo; gli
    // sparatutto, anche i più silenziosi (R6, CS2), stanno sotto 0.3
    (rough || (t.hits >= 1.4 && t.flat >= 0.06)) && t.pauses < 0.35
}

/// soglia relativa sotto il volume medio (LU): sotto non conta, come in EBU Tech 3342
const GATE_LU: f64 = 20.0;

/// Il filtro K di ITU-R BS.1770 (le due sezioni a 48 kHz dello standard): quanto l'orecchio
/// pesa la frequenza `f`, come potenza. Una mensola di +4 dB sugli acuti e un passa-alto sotto i 60 Hz
fn k_weight(f: f64) -> f64 {
    let w = 2.0 * std::f64::consts::PI * f / RATE as f64;
    let biquad = |b: [f64; 3], a: [f64; 3]| {
        let (c1, s1, c2, s2) = (w.cos(), w.sin(), (2.0 * w).cos(), (2.0 * w).sin());
        let num = (b[0] + b[1] * c1 + b[2] * c2).powi(2) + (b[1] * s1 + b[2] * s2).powi(2);
        let den = (a[0] + a[1] * c1 + a[2] * c2).powi(2) + (a[1] * s1 + a[2] * s2).powi(2);
        num / den
    };
    biquad([1.53512485958697, -2.69169618940638, 1.19839281085285], [1.0, -1.69065929318241, 0.73248077421585])
        * biquad([1.0, -2.0, 1.0], [1.0, -1.99004745483398, 0.99007225036621])
}

/// media delle potenze (non dei dB) di una serie di livelli in dB, in dB
fn power_mean_db(db: &[f32]) -> f64 {
    if db.is_empty() {
        return -200.0;
    }
    let m = db.iter().map(|&x| 10f64.powf(x as f64 / 10.0)).sum::<f64>() / db.len() as f64;
    10.0 * (m + 1e-30).log10()
}

/// Gamma dinamica (LRA, EBU Tech 3342): il volume su finestre di 3 s, un passo al secondo; tolte
/// quelle 20 LU sotto la media, la distanza tra il 10° e il 95° percentile. Musica e sparatutto
/// stanno sui 5-10 LU, i film sui 15-20
fn loudness_range(frame_lk: &[f32]) -> f64 {
    let win = (3.0 * RATE as f64 / HOP as f64).round() as usize;
    let step = (RATE as f64 / HOP as f64).round() as usize;
    if frame_lk.len() < win + 5 * step {
        return 0.0;
    }
    let short: Vec<f32> = (0..=frame_lk.len() - win).step_by(step).map(|i| power_mean_db(&frame_lk[i..i + win]) as f32).collect();
    let gate = power_mean_db(&short) - GATE_LU;
    let mut kept: Vec<f64> = short.iter().map(|&x| x as f64).filter(|&x| x >= gate).collect();
    if kept.len() < 5 {
        return 0.0;
    }
    kept.sort_by(|a, b| a.total_cmp(b));
    let at = |p: f64| kept[((kept.len() - 1) as f64 * p).round() as usize];
    at(0.95) - at(0.10)
}

/// Importanza di ogni banda per capire il parlato (ANSI S3.5-1997, Speech Intelligibility Index,
/// tabella 4, bande d'ottava: 250 Hz - 8 kHz, somma 1). Le altre bande non contano per le parole.
/// Valori verificati (27/11/2026) con la libreria phonometry (jmrplens), che implementa lo standard
const SII_OCTAVE: [f64; 10] = [0.0, 0.0, 0.0, 0.0617, 0.1671, 0.2373, 0.2648, 0.2142, 0.0549, 0.0];

/// di quanto la correzione può abbassare ogni banda quando si parla (dB): 6 dove le parole non
/// contano, 1.5 a 2 kHz, la banda più importante
fn voice_cut_limits() -> [f64; 10] {
    let top = SII_OCTAVE.iter().cloned().fold(0.0, f64::max);
    SII_OCTAVE.map(|w| 6.0 - 4.5 * w / top)
}

/// finestra corta per il carattere (~43 ms, un passo ogni ~21 ms)
const CN: usize = 2048;
const CHOP: usize = 1024;
/// stabilità: spettri a 12 passi (~250 ms) di distanza
const STAB_LAG: usize = 12;
/// banda per piattezza e stabilità: 100 Hz - 8 kHz; inviluppo del parlato: 300 - 3400 Hz
const CHAR_HZ: (f64, f64) = (100.0, 8000.0);
const SPEECH_HZ: (f64, f64) = (300.0, 3400.0);

/// quanto l'analisi può spostare un profilo pronto, banda per banda
const PRESET_CORRECTION_DB: f64 = 3.0;

/// una banda è "vuota" se sta così sotto il riferimento (dB): lì la correzione alza al massimo
/// `EMPTY_BAND_BOOST_DB`
const EMPTY_BAND_DB: f64 = 10.0;
const EMPTY_BAND_BOOST_DB: f64 = 2.0;
/// le spinte della correzione contano così rispetto ai tagli
const BOOST_SHARE: f64 = 0.8;
/// bassi (31 o 62 Hz) alzati almeno di tanto: 250 Hz scende di 1 dB
const BASS_LIFT_DB: f64 = 3.0;

/// il profilo pronto da cui parte un obiettivo (None = si parte da piatto, con lo stile)
fn preset_start(g: AnalysisGoal) -> Option<meq_core::model::Profile> {
    match g {
        AnalysisGoal::Competitive => meq_core::model::preset_by_key("Passi in risalto"),
        AnalysisGoal::Cinematic => meq_core::model::preset_by_key("Cinema"),
        _ => None,
    }
}

/// carattere aggiunto da ciascun obiettivo, sopra la correzione (Competitivo e Cinematico ora
/// partono dal profilo pronto: lo stile resta per Bilanciato e Playlist, e come riferimento)
fn style(g: AnalysisGoal) -> [f64; 10] {
    match g {
        // come «Passi in risalto» provato in gioco: giù solo il rimbombo, il corpo dei passi a 125 Hz,
        // meno fango a 250, presenza a 2-4 kHz, spari meno pungenti a 8 kHz. Tagliare tutti i bassi
        // (prima: -4/-3 dB sotto i 125 Hz) svuotava il suono e allontanava i passi
        AnalysisGoal::Competitive => [-4.0, -1.0, 3.0, -2.5, 0.0, 0.0, 1.5, 2.0, -1.5, 0.0],
        AnalysisGoal::Cinematic => [3.0, 3.5, 2.0, 0.0, -0.5, -0.5, 0.0, 0.5, 1.5, 1.0],
        // musica di ogni genere: un filo di bassi e d'aria (la "V" leggera che piace quasi sempre),
        // niente medi toccati: voci e strumenti restano dove li ha messi il mix
        AnalysisGoal::Playlist => [1.5, 2.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.5, 1.5],
        _ => [0.0; 10],
    }
}

pub struct BandAnalyzer {
    ring: Vec<f32>,
    filled: usize,
    since_hop: usize,
    window: Vec<f64>,
    lo: [usize; 10],
    hi: [usize; 10],
    re: Vec<f64>,
    im: Vec<f64>,
    /// per fotogramma non muto: l'energia di ogni banda e il volume percepito (filtro K, dB)
    frame_energy: Vec<[f32; 10]>,
    frame_lk: Vec<f32>,
    /// il filtro K (ITU-R BS.1770) riga per riga dello spettro, come potenza
    k_weight: Vec<f64>,
    live: [f64; 10],
    frames: u32,
    silent: u32,
    transients: u32,
    prev_high: f64,
    /// ronzio: in quanti fotogrammi c'è un picco stretto a 50, 100, 60, 120 Hz (`HUM_HZ`)
    hum_hits: [u32; 4],
    // ---- carattere (`Traits`), su finestre corte ----
    since_chop: usize,
    cwin: Vec<f64>,
    cre: Vec<f64>,
    cim: Vec<f64>,
    /// spettri (dB) degli ultimi passi, per la stabilità
    hist: std::collections::VecDeque<Vec<f64>>,
    /// per passo non muto: attacchi (flusso spettrale) e livello della banda del parlato
    onset: Vec<f32>,
    speech: Vec<f32>,
    flat_sum: f64,
    flat_n: f64,
    stab_sum: f64,
    stab_n: f64,
    /// energia del centro e dei lati (stereo)
    mid: f64,
    side: f64,
    scratch: Vec<f32>,
}

/// le frequenze dei ronzii elettrici: la rete a 50 Hz (Europa) col primo armonico, e a 60 Hz (USA)
const HUM_HZ: [f64; 4] = [50.0, 100.0, 60.0, 120.0];
/// un picco è "stretto" se sta almeno così sopra le frequenze a fianco (dB)
const HUM_PEAK_DB: f64 = 12.0;
/// un ronzio c'è quasi sempre: in almeno questa quota dei fotogrammi. Una nota di basso cambia
const HUM_FRACTION: f64 = 0.7;

impl Default for BandAnalyzer {
    fn default() -> Self {
        Self::new()
    }
}

impl BandAnalyzer {
    pub fn new() -> Self {
        let hz = RATE as f64 / N as f64;
        let (mut lo, mut hi) = ([0usize; 10], [0usize; 10]);
        for b in 0..10 {
            let f_lo = if b == 0 { 22.0 } else { (FREQS[b - 1] * FREQS[b]).sqrt() };
            let f_hi = if b == 9 { 20000.0 } else { (FREQS[b] * FREQS[b + 1]).sqrt() };
            lo[b] = ((f_lo / hz).round() as usize).max(1);
            hi[b] = ((f_hi / hz).round() as usize).min(N / 2 - 1);
        }
        Self {
            ring: vec![0.0; N],
            filled: 0,
            since_hop: 0,
            window: (0..N).map(|i| 0.5 - 0.5 * (2.0 * std::f64::consts::PI * i as f64 / (N - 1) as f64).cos()).collect(),
            lo,
            hi,
            re: vec![0.0; N],
            im: vec![0.0; N],
            frame_energy: Vec::new(),
            frame_lk: Vec::new(),
            k_weight: (0..=N / 2).map(|k| k_weight(k as f64 * hz)).collect(),
            live: [-60.0; 10],
            frames: 0,
            silent: 0,
            transients: 0,
            prev_high: f64::NAN,
            hum_hits: [0; 4],
            since_chop: 0,
            cwin: (0..CN).map(|i| 0.5 - 0.5 * (2.0 * std::f64::consts::PI * i as f64 / (CN - 1) as f64).cos()).collect(),
            cre: vec![0.0; CN],
            cim: vec![0.0; CN],
            hist: std::collections::VecDeque::with_capacity(STAB_LAG + 1),
            onset: Vec::new(),
            speech: Vec::new(),
            flat_sum: 0.0,
            flat_n: 0.0,
            stab_sum: 0.0,
            stab_n: 0.0,
            mid: 0.0,
            side: 0.0,
            scratch: Vec::new(),
        }
    }

    /// campioni stereo interlacciati (sinistro, destro) a 48 kHz: come `add`, più quanto è largo
    pub fn add_stereo(&mut self, lr: &[f32]) {
        let mut mono = std::mem::take(&mut self.scratch);
        mono.clear();
        for f in lr.chunks_exact(2) {
            let (m, s) = (0.5 * (f[0] + f[1]) as f64, 0.5 * (f[0] - f[1]) as f64);
            self.mid += m * m;
            self.side += s * s;
            mono.push(0.5 * (f[0] + f[1]));
        }
        self.add(&mono);
        self.scratch = mono;
    }

    pub fn useful_seconds(&self) -> f64 {
        self.frames as f64 * HOP as f64 / RATE as f64
    }

    pub fn total_seconds(&self) -> f64 {
        (self.frames + self.silent) as f64 * HOP as f64 / RATE as f64
    }

    pub fn live(&self) -> Vec<f64> {
        self.live.to_vec()
    }

    /// forma media dello spettro misurato (dB relativi, media 0 sulle bande centrali)
    pub fn shape(&self) -> [f64; 10] {
        let mut s = [0.0; 10];
        if self.frame_energy.is_empty() {
            return s;
        }
        // come la misura del volume (ITU-R BS.1770, EBU Tech 3342): contano solo i fotogrammi a
        // meno di 20 dB sotto il volume medio. Menu, dissolvenze e momenti quasi muti non sono il
        // suono dell'app, e il loro spettro (spesso solo fruscio o un ronzio) sporcava la media
        let gate = power_mean_db(&self.frame_lk) - GATE_LU;
        // spettro medio a lungo termine: si somma l'energia, poi si passa ai dB (Pestana, Ma e
        // Reiss). Prima si faceva la media dei dB di ogni fotogramma: un basso che va e viene (808,
        // cassa) nei fotogrammi senza colpo scendeva a −40/−50 dB e trascinava giù tutta la banda.
        // «God's Plan», pieno di bassi, misurava −22 dB a 31 Hz invece di circa +8 (28/11/2026)
        let mut n = 0usize;
        for (f, &lk) in self.frame_energy.iter().zip(&self.frame_lk) {
            if lk as f64 >= gate {
                n += 1;
                for (v, &e) in s.iter_mut().zip(f) {
                    *v += e as f64;
                }
            }
        }
        // troppo poco sopra la soglia (audio quasi tutto silenzio): si torna alla media di tutto
        if n < 10 {
            s = [0.0; 10];
            for f in &self.frame_energy {
                for (v, &e) in s.iter_mut().zip(f) {
                    *v += e as f64;
                }
            }
        }
        let total: f64 = s.iter().sum();
        for v in s.iter_mut() {
            *v = 10.0 * (*v / total.max(1e-30) + 1e-12).log10();
        }
        let mid = (s[3] + s[4] + s[5] + s[6] + s[7]) / 5.0;
        for v in s.iter_mut() {
            *v -= mid;
        }
        s
    }

    /// campioni mono a 48 kHz
    pub fn add(&mut self, samples: &[f32]) {
        for &v in samples {
            self.ring[self.filled % N] = v;
            self.filled += 1;
            self.since_hop += 1;
            self.since_chop += 1;
            if self.since_chop >= CHOP && self.filled >= CN {
                self.since_chop = 0;
                self.char_frame(self.filled % N);
            }
            if self.since_hop >= HOP && self.filled >= N {
                self.since_hop = 0;
                self.frame(self.filled % N);
            }
        }
        if self.filled > 1 << 30 {
            self.filled = self.filled % N + N;
        }
    }

    fn frame(&mut self, end: usize) {
        let mut sum_sq = 0.0;
        for i in 0..N {
            let v = self.ring[(end + i) % N] as f64;
            sum_sq += v * v;
            self.re[i] = v * self.window[i];
            self.im[i] = 0.0;
        }
        let rms_db = 10.0 * (sum_sq / N as f64 + 1e-20).log10();
        if rms_db < SILENCE_DB {
            self.silent += 1;
            return;
        }
        fft(&mut self.re, &mut self.im);
        let mut band = [0.0f64; 10];
        let mut total = 0.0;
        let hz = RATE as f64 / N as f64;
        for (b, slot) in band.iter_mut().enumerate() {
            let s: f64 = (self.lo[b]..=self.hi[b]).map(|k| self.re[k] * self.re[k] + self.im[k] * self.im[k]).sum();
            *slot = s;
            total += s;
        }
        if total <= 0.0 {
            self.silent += 1;
            return;
        }
        self.frames += 1;
        let mut energy = [0.0f32; 10];
        for (b, &e) in band.iter().enumerate() {
            let db = 10.0 * (e / total + 1e-12).log10();
            energy[b] = e as f32;
            self.live[b] = self.live[b] * 0.6 + db * 0.4;
        }
        // volume percepito del fotogramma: lo spettro pesato col filtro K. Serve solo per
        // confrontare i fotogrammi tra loro, quindi niente taratura in LUFS assoluti
        let lk: f64 = (1..=N / 2).map(|k| self.k_weight[k] * (self.re[k] * self.re[k] + self.im[k] * self.im[k])).sum();
        // 44 byte ogni 85 ms: un'ora d'ascolto è meno di 2 MB
        self.frame_energy.push(energy);
        self.frame_lk.push((10.0 * (lk + 1e-30).log10()) as f32);
        // colpi improvvisi negli acuti (passi, spari, impatti): salto di almeno 6 dB tra un
        // fotogramma e l'altro
        let high = 10.0 * (band[6] + band[7] + band[8] + 1e-20).log10();
        if !self.prev_high.is_nan() && high - self.prev_high > 6.0 {
            self.transients += 1;
        }
        self.prev_high = high;
        // ronzio: un picco stretto (un paio di righe dello spettro, 6 Hz l'una) ben sopra le
        // frequenze a fianco, alla frequenza della rete elettrica
        let power = |k: usize| self.re[k] * self.re[k] + self.im[k] * self.im[k];
        for (i, f) in HUM_HZ.iter().enumerate() {
            let c = f / hz;
            let centre = power(c.floor() as usize).max(power(c.ceil() as usize));
            // a fianco: oltre il lobo della finestra di Hann (±2 righe), da tutte e due le parti
            let k = c.round() as usize;
            let side = (power(k - 4) + power(k - 3) + power(k + 3) + power(k + 4)) / 4.0;
            if centre > side * 10f64.powf(HUM_PEAK_DB / 10.0) {
                self.hum_hits[i] += 1;
            }
        }
    }

    /// un passo corto (gli ultimi `CN` campioni, che finiscono in `end`) per il carattere
    fn char_frame(&mut self, end: usize) {
        if self.onset.len() as f64 * CHOP as f64 / RATE as f64 > MAX_SECONDS {
            return;
        }
        let mut sum_sq = 0.0;
        for i in 0..CN {
            let v = self.ring[(end + N - CN + i) % N] as f64;
            sum_sq += v * v;
            self.cre[i] = v * self.cwin[i];
            self.cim[i] = 0.0;
        }
        // i passi muti non contano: l'app in pausa non è "parlato con pause"
        if 10.0 * (sum_sq / CN as f64 + 1e-20).log10() < SILENCE_DB {
            self.hist.clear();
            return;
        }
        fft(&mut self.cre, &mut self.cim);
        let hz = RATE as f64 / CN as f64;
        let power = |k: usize| self.cre[k] * self.cre[k] + self.cim[k] * self.cim[k];
        let (lo, hi) = ((CHAR_HZ.0 / hz) as usize, (CHAR_HZ.1 / hz) as usize);
        let p: Vec<f64> = (lo..hi).map(|k| power(k) + 1e-12).collect();
        let speech: f64 = ((SPEECH_HZ.0 / hz) as usize..(SPEECH_HZ.1 / hz) as usize).map(power).sum();
        let mean = p.iter().sum::<f64>() / p.len() as f64;
        let db: Vec<f64> = p.iter().map(|x| 10.0 * x.log10()).collect();
        if mean > 1e-7 {
            let geo = (db.iter().sum::<f64>() / db.len() as f64 / 10.0 * std::f64::consts::LN_10).exp();
            self.flat_sum += geo / mean;
            self.flat_n += 1.0;
        }
        let flux = match self.hist.back() {
            Some(prev) => db.iter().zip(prev).map(|(a, b)| (a - b).max(0.0)).sum::<f64>() / db.len() as f64,
            None => 0.0,
        };
        self.onset.push(flux as f32);
        self.speech.push((10.0 * (speech + 1e-12).log10()) as f32);
        if self.hist.len() == STAB_LAG {
            if let Some(r) = correlation(&db, &self.hist[0]) {
                self.stab_sum += r;
                self.stab_n += 1.0;
            }
            self.hist.pop_front();
        }
        self.hist.push_back(db);
    }

    /// il carattere dell'audio ascoltato finora
    pub fn traits(&self) -> Traits {
        let secs = self.useful_seconds().max(1e-9);
        // ritmo: autocorrelazione degli attacchi, il picco tra 0.25 e 1.5 s
        let n = self.onset.len();
        let m = self.onset.iter().map(|&x| x as f64).sum::<f64>() / n.max(1) as f64;
        let o: Vec<f64> = self.onset.iter().map(|&x| x as f64 - m).collect();
        let r0: f64 = o.iter().map(|x| x * x).sum::<f64>() + 1e-12;
        let mut beat: f64 = 0.0;
        for lag in 12..70.min(n) {
            let r: f64 = (lag..n).map(|t| o[t] * o[t - lag]).sum::<f64>() / r0;
            beat = beat.max(r);
        }
        // micro-pause: passi 10 dB sotto la media di potenza del secondo attorno
        let w = 24;
        let mut pauses = 0.0;
        if self.speech.len() > 2 * w {
            let lin: Vec<f64> = self.speech.iter().map(|&x| 10f64.powf(x as f64 / 10.0)).collect();
            let mut run: f64 = lin[..2 * w].iter().sum();
            for t in w..lin.len() - w {
                if t > w {
                    run += lin[t + w - 1] - lin[t - w - 1];
                }
                let around = 10.0 * (run.max(1e-30) / (2 * w) as f64).log10();
                if (self.speech[t] as f64) < around - 10.0 {
                    pauses += 1.0;
                }
            }
            pauses /= (lin.len() - 2 * w) as f64;
        }
        Traits {
            hits: self.transients as f64 / secs,
            width: self.side / (self.mid + 1e-12),
            flat: if self.flat_n > 0.0 { self.flat_sum / self.flat_n } else { 1.0 },
            stab: if self.stab_n > 0.0 { self.stab_sum / self.stab_n } else { 0.0 },
            beat,
            pauses,
            sub: self.shape()[1],
            lra: loudness_range(&self.frame_lk),
        }
    }

    /// Il ronzio elettrico, se c'è: la frequenza della rete (50 o 60 Hz) e se c'è anche il suo
    /// primo armonico (100 o 120 Hz). Una nota di basso a 50 Hz dura poco; un ronzio c'è sempre
    pub fn hum(&self) -> Option<(f64, bool)> {
        if self.frames < 20 {
            return None;
        }
        let share = |i: usize| self.hum_hits[i] as f64 / self.frames as f64;
        let (base, harm) = if share(0) >= share(2) { (0, 1) } else { (2, 3) };
        (share(base) >= HUM_FRACTION).then(|| (HUM_HZ[base], share(harm) >= HUM_FRACTION))
    }

    /// che tipo di audio è (e l'obiettivo che gli si addice): dal programma e dal suono
    pub fn recognize(&self, exe: &str) -> (AnalysisGoal, &'static str) {
        let kind = app_kind(exe);
        if self.frames == 0 && kind != AppKind::Music {
            return (AnalysisGoal::Balanced, "audio");
        }
        classify(kind, &self.traits())
    }

    pub fn compute(&self, goal: AnalysisGoal, exe: &str) -> Option<AnalysisProposal> {
        if self.useful_seconds() <= 0.0 {
            return None;
        }
        let (goal, mut what) = if goal == AnalysisGoal::Smart {
            let (g, w) = self.recognize(exe);
            (g, Some(meq_core::i18n::t(w).to_string()))
        } else {
            (goal, None)
        };
        let m = self.shape();
        let mut reference = reference(goal, app_kind(exe));
        // musica (non la playlist, che mescola i generi): si corregge verso la sua famiglia
        let music = goal == AnalysisGoal::Balanced
            && match app_kind(exe) {
                AppKind::Music => true,
                AppKind::Video => sounds_like_music(&self.traits()),
                _ => false,
            };
        if music {
            let family = music_family(&m);
            reference = family.reference();
            if let Some(w) = what.as_mut() {
                *w = format!("{w} · {}", meq_core::i18n::t(family.label()));
            }
        }
        let mut diff = [0.0; 10];
        for b in 0..10 {
            diff[b] = reference[b] - m[b];
        }
        let anchor = (diff[3] + diff[4] + diff[5] + diff[6] + diff[7]) / 5.0;
        for d in diff.iter_mut() {
            *d -= anchor;
        }
        // correzione parziale e morbida: avvicina al riferimento senza stravolgere il mix
        let mut smooth = [0.0; 10];
        for b in 0..10usize {
            let (l, c, r) = (diff[b.saturating_sub(1)], diff[b], diff[(b + 1).min(9)]);
            smooth[b] = 0.5 * (0.25 * l + 0.5 * c + 0.25 * r);
        }
        smooth[0] = smooth[0].min(3.0); // niente rimbombo nei sub-bassi
        smooth[9] = smooth[9].min(3.0); // molti audio compressi non hanno nulla sopra i 16 kHz
        // non si alza quello che nel suono non c'è (Owsinski): una banda molto sotto il riferimento
        // è vuota per scelta o per limite della sorgente, e alzarla porta su solo rumore
        for (s, d) in smooth.iter_mut().zip(&diff) {
            if *d > EMPTY_BAND_DB {
                *s = s.min(EMPTY_BAND_BOOST_DB);
            }
        }
        // meglio togliere che aggiungere (Owsinski, Katz): le spinte valgono un po' meno dei tagli
        for s in smooth.iter_mut().filter(|s| **s > 0.0) {
            *s *= BOOST_SHARE;
        }
        // dove si parla, la correzione non svuota le bande che servono a capire le parole: più una
        // banda pesa per l'intelligibilità (SII), meno la si può abbassare
        let kind = app_kind(exe);
        let voices = match goal {
            AnalysisGoal::Cinematic => true,
            AnalysisGoal::Balanced => kind == AppKind::Voice || (kind == AppKind::Video && sounds_like_voice(&self.traits())),
            _ => false,
        };
        if voices {
            for (s, limit) in smooth.iter_mut().zip(voice_cut_limits()) {
                *s = s.max(-limit);
            }
        }
        // solo parlato (podcast, audiolibri, dirette): sotto i 250 Hz non si alza niente. Il
        // riferimento è quello della musica, e ai podcast dava fino a +4.5 dB a 125 Hz: lì la voce
        // ha solo rimbombo e rumori del microfono, che non aiutano a capire (SII ~0), e chi fa radio
        // e podcast di solito li taglia
        if goal == AnalysisGoal::Balanced && voices {
            for s in smooth.iter_mut().take(3) {
                *s = s.min(0.0);
            }
        }
        // Competitivo e Cinematico partono dal profilo pronto («Passi in risalto», «Cinema»), filtri
        // compresi: l'analisi ci aggiunge solo la correzione per quell'app, al massimo ±3 dB, così
        // non può mai allontanarsi troppo da un suono provato e che funziona
        if let Some(start) = preset_start(goal) {
            return Some(self.proposal_from_preset(start, &smooth, goal, what));
        }
        let st = style(goal);
        // playlist: tanti generi insieme, il profilo deve andare bene per tutti: correzioni piccole
        let lim = if goal == AnalysisGoal::Playlist { PLAYLIST_LIMIT_DB } else { 6.0 };
        let mut g = [0.0; 10];
        for b in 0..10 {
            g[b] = ((smooth[b] + st[b]).clamp(-lim, lim) * 2.0).round() / 2.0;
        }
        // bassi alzati di parecchio: un filo in meno a 250 Hz, così la voce e gli strumenti non si
        // impastano (la mensola "con la conca" di Gerzon, raccontata da Katz)
        if g[0].max(g[1]) >= BASS_LIFT_DB && g[3] > -1.0 {
            g[3] -= 1.0;
        }
        let (bands, filters) = choose_filters(&g, self.hum());
        Some(AnalysisProposal { gains: g.to_vec(), goal, recognized: what, bands, filters })
    }

    /// il profilo pronto più la correzione (±3 dB) sulle sue stesse bande: una campana o una
    /// mensola prende la correzione della sua zona; un passa-alto resta com'è
    fn proposal_from_preset(&self, start: meq_core::model::Profile, corr: &[f64; 10], goal: AnalysisGoal, what: Option<String>) -> AnalysisProposal {
        let mut bands = start.bands.clone();
        // 31 Hz sotto una mensola sui bassi (o 16 kHz sopra una sugli acuti) è già coperto da lei:
        // correggerlo di nuovo sommerebbe due spinte nello stesso punto (+8 dB di sub-bassi)
        let covered = |i: usize, bands: &[Band]| {
            (i == 0 && bands.get(1).is_some_and(|b| b.kind == FilterKind::LowShelf))
                || (i == 9 && bands.get(8).is_some_and(|b| b.kind == FilterKind::HighShelf))
        };
        let skip: Vec<bool> = (0..10).map(|i| covered(i, &bands)).collect();
        let mut g = [0.0; 10];
        for (i, b) in bands.iter_mut().enumerate().take(10) {
            let mut c = if skip[i] { 0.0 } else { (corr[i].clamp(-PRESET_CORRECTION_DB, PRESET_CORRECTION_DB) * 2.0).round() / 2.0 };
            // la mensola dei bassi del profilo pronto è già la spinta voluta: la correzione può solo
            // abbassarla. Sommata alla curva delle cuffie (Harman, già +5/+6 dB) arrivava a +10 dB,
            // oltre i circa 6 dB che Toole indica come limite (cap. 21)
            if b.kind == FilterKind::LowShelf {
                c = c.min(0.0);
            }
            // film e giochi cinematici: i dialoghi non perdono definizione (2 e 4 kHz non scendono).
            // I film sono mixati partendo dalle voci (Netflix, dialog-gated)
            if goal == AnalysisGoal::Cinematic && (i == 6 || i == 7) {
                c = c.max(0.0);
            }
            if b.kind.has_gain() {
                b.gain = ((b.gain + c).clamp(-12.0, 12.0) * 10.0).round() / 10.0;
            }
            g[i] = b.gain;
        }
        // come per i profili che partono da piatto: bassi alzati di parecchio, un filo in meno a
        // 250 Hz perché voci e strumenti non si impastino (Katz)
        if g[0].max(g[1]) >= BASS_LIFT_DB && g[3] > -1.0 {
            if let Some(b) = bands.get_mut(3).filter(|b| b.kind.has_gain()) {
                // sempre entro ±3 dB dal profilo pronto
                let floor = start.bands.get(3).map_or(b.gain - 1.0, |s| s.gain - PRESET_CORRECTION_DB);
                b.gain = ((b.gain - 1.0).max(floor) * 10.0).round() / 10.0;
                g[3] = b.gain;
            }
        }
        let mut filters = vec![meq_core::i18n::tf("parte da «{preset}»", &[("preset", &start.name)])];
        if let Some((f, harmonic)) = self.hum() {
            bands.push(Band { freq: f, gain: 0.0, q: 8.0, kind: FilterKind::Notch });
            if harmonic {
                bands.push(Band { freq: 2.0 * f, gain: 0.0, q: 8.0, kind: FilterKind::Notch });
            }
            filters.push(meq_core::i18n::tf("ronzio a {f} Hz eliminato", &[("f", &f)]));
        }
        AnalysisProposal { gains: g.to_vec(), goal, recognized: what, bands, filters }
    }

    /// stato dal vivo per l'interfaccia
    pub fn listen_msg(&self) -> AnalysisMsg {
        let r2 = |v: f64| (v * 100.0).round() / 100.0;
        AnalysisMsg::Listen {
            useful: r2(self.useful_seconds()),
            total: r2(self.total_seconds()),
            live: self.live.iter().map(|v| r2(*v)).collect(),
            avg: (self.useful_seconds() > 3.0).then(|| self.shape().iter().map(|v| r2(*v)).collect()),
        }
    }

    /// i profili per tutti gli obiettivi: cambiarlo dopo non richiede altro
    pub fn result_msg(&self, exe: &str) -> AnalysisMsg {
        let mut results = BTreeMap::new();
        for (id, g) in [
            ("smart", AnalysisGoal::Smart),
            ("balanced", AnalysisGoal::Balanced),
            ("competitive", AnalysisGoal::Competitive),
            ("cinematic", AnalysisGoal::Cinematic),
            ("playlist", AnalysisGoal::Playlist),
        ] {
            if let Some(r) = self.compute(g, exe) {
                results.insert(id.to_string(), r);
            }
        }
        AnalysisMsg::Result { useful: (self.useful_seconds() * 100.0).round() / 100.0, results }
    }
}

/// correlazione di Pearson tra due spettri (None se uno è piatto)
fn correlation(a: &[f64], b: &[f64]) -> Option<f64> {
    let ma = a.iter().sum::<f64>() / a.len() as f64;
    let mb = b.iter().sum::<f64>() / b.len() as f64;
    let (mut num, mut da, mut db) = (0.0, 0.0, 0.0);
    for (x, y) in a.iter().zip(b) {
        let (x, y) = (x - ma, y - mb);
        num += x * y;
        da += x * x;
        db += y * y;
    }
    (da > 0.0 && db > 0.0).then(|| num / (da * db).sqrt())
}

// ---------- dai guadagni ai filtri ----------

/// due bande vicine vogliono la stessa cosa (alzare o abbassare, di quantità simili): è
/// un'inclinazione, e una mensola la fa con un filtro solo, più dolce di due campane
fn same_tilt(a: f64, b: f64) -> bool {
    a.abs() >= 1.0 && b.abs() >= 1.0 && a.signum() == b.signum() && (a - b).abs() <= 1.5
}

fn half(v: f64) -> f64 {
    (v.clamp(-6.0, 6.0) * 2.0).round() / 2.0
}

/// Le correzioni volute (10 guadagni sulle frequenze standard) come profilo, filtro per filtro:
/// - **sub-bassi in eccesso** (taglia i 31 Hz più dei 62): un passa-alto a 30 Hz;
/// - **inclinazione sui bassi** (31 e 62 Hz insieme): una mensola bassi a 100 Hz;
/// - **inclinazione sugli acuti** (8 e 16 kHz insieme): una mensola acuti a 7 kHz;
/// - **ronzio** elettrico: un notch stretto sulla sua frequenza (e sull'armonico, se c'è).
///
/// Dove una mensola o un passa-alto prende il posto di una campana, la banda vicina si corregge
/// di quanto il nuovo filtro le aggiunge, così la curva resta quella voluta.
pub fn choose_filters(g: &[f64; 10], hum: Option<(f64, bool)>) -> (Vec<Band>, Vec<String>) {
    let peak = |freq: f64, gain: f64| Band { freq, gain, q: DEFAULT_Q, kind: FilterKind::Peak };
    let mut bands: Vec<Band> = (0..10).map(|b| peak(FREQS[b], g[b])).collect();
    let mut notes = Vec::new();

    if g[0] <= -1.5 && g[1] > g[0] + 1.0 {
        let hp = Band { freq: 30.0, gain: 0.0, q: 0.71, kind: FilterKind::HighPass };
        bands[1].gain = half(g[1] - band_db(FREQS[1], &hp));
        bands[0] = hp;
        notes.push(meq_core::i18n::t("passa-alto a 30 Hz: via il rimbombo").to_string());
    } else if same_tilt(g[0], g[1]) {
        let shelf = Band { freq: 100.0, gain: half((g[0] + g[1]) / 2.0), q: 0.71, kind: FilterKind::LowShelf };
        bands[2].gain = half(g[2] - band_db(FREQS[2], &shelf));
        bands[0] = peak(FREQS[0], 0.0);
        bands[1] = shelf;
        notes.push(meq_core::i18n::tf("mensola sui bassi ({gain} dB)", &[("gain", &format!("{}{}", if shelf.gain > 0.0 { "+" } else { "" }, shelf.gain))]));
    }

    if same_tilt(g[8], g[9]) {
        let shelf = Band { freq: 7000.0, gain: half((g[8] + g[9]) / 2.0), q: 0.71, kind: FilterKind::HighShelf };
        bands[7].gain = half(g[7] - band_db(FREQS[7], &shelf));
        bands[8] = shelf;
        bands[9] = peak(FREQS[9], 0.0);
        notes.push(meq_core::i18n::tf("mensola sugli acuti ({gain} dB)", &[("gain", &format!("{}{}", if shelf.gain > 0.0 { "+" } else { "" }, shelf.gain))]));
    }

    if let Some((f, harmonic)) = hum {
        bands.push(Band { freq: f, gain: 0.0, q: 8.0, kind: FilterKind::Notch });
        if harmonic {
            bands.push(Band { freq: 2.0 * f, gain: 0.0, q: 8.0, kind: FilterKind::Notch });
        }
        notes.push(meq_core::i18n::tf("ronzio a {f} Hz eliminato", &[("f", &f)]));
    }
    (bands, notes)
}

fn fft(re: &mut [f64], im: &mut [f64]) {
    let n = re.len();
    let mut j = 0;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j ^= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= n {
        let ang = -2.0 * std::f64::consts::PI / len as f64;
        let (wr, wi) = (ang.cos(), ang.sin());
        for i in (0..n).step_by(len) {
            let (mut cr, mut ci) = (1.0f64, 0.0f64);
            for k in 0..len / 2 {
                let (a, b) = (i + k, i + k + len / 2);
                let tr = re[b] * cr - im[b] * ci;
                let ti = re[b] * ci + im[b] * cr;
                re[b] = re[a] - tr;
                im[b] = im[a] - ti;
                re[a] += tr;
                im[a] += ti;
                let ncr = cr * wr - ci * wi;
                ci = cr * wi + ci * wr;
                cr = ncr;
            }
        }
        len <<= 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn noise(n: usize, seed: u32, amp: f32) -> Vec<f32> {
        let mut x = seed;
        (0..n)
            .map(|_| {
                x = x.wrapping_mul(1664525).wrapping_add(1013904223);
                ((x >> 8) as f32 / (1u32 << 24) as f32 - 0.5) * amp
            })
            .collect()
    }

    #[test]
    fn silence_is_not_useful() {
        let mut a = BandAnalyzer::new();
        a.add(&vec![0.0; RATE as usize * 2]);
        assert_eq!(a.useful_seconds(), 0.0);
        assert!(a.total_seconds() > 1.5);
        assert!(a.compute(AnalysisGoal::Balanced, "x.exe").is_none());
    }

    #[test]
    fn white_noise_is_bright_so_the_proposal_cuts_highs() {
        // il rumore bianco ha molta più energia negli acuti del riferimento
        let mut a = BandAnalyzer::new();
        a.add(&noise(RATE as usize * 4, 3, 0.5));
        assert!(a.useful_seconds() > 3.0);
        let s = a.shape();
        assert!(s[9] > s[1] + 20.0, "forma {s:?}");
        let p = a.compute(AnalysisGoal::Balanced, "x.exe").unwrap();
        assert_eq!(p.gains.len(), 10);
        assert!(p.gains[8] < 0.0 && p.gains[1] > 0.0, "guadagni {:?}", p.gains);
        assert!(p.gains.iter().all(|g| (-6.0..=6.0).contains(g) && (g * 2.0).fract() == 0.0));
    }

    /// Competitivo e Cinematico partono dal profilo pronto, filtri compresi, e se ne allontanano
    /// al massimo di 3 dB per banda (anche con un audio "strano" come il rumore bianco)
    #[test]
    fn competitivo_e_cinematico_partono_dal_profilo_pronto() {
        let mut a = BandAnalyzer::new();
        a.add(&noise(RATE as usize * 4, 3, 0.5));
        for (goal, key) in [(AnalysisGoal::Competitive, "Passi in risalto"), (AnalysisGoal::Cinematic, "Cinema")] {
            let start = meq_core::model::preset_by_key(key).unwrap();
            let p = a.compute(goal, "x.exe").unwrap();
            assert!(p.filters[0].contains(&start.name), "{:?}", p.filters);
            for (b, s) in p.bands.iter().zip(&start.bands) {
                assert_eq!((b.freq, b.q, b.kind), (s.freq, s.q, s.kind), "{key}");
                assert!((b.gain - s.gain).abs() <= 3.0 + 1e-9, "{key}: {} invece di {}", b.gain, s.gain);
            }
        }
    }

    /// ogni famiglia riconosce la sua forma (anche spostata di volume), e un brano con la forma della
    /// sua famiglia non viene quasi corretto: il jazz resta jazz, il rap resta rap
    #[test]
    fn la_musica_si_corregge_verso_la_sua_famiglia() {
        for f in MusicFamily::ALL {
            let shifted: [f64; 10] = std::array::from_fn(|b| f.reference()[b] - 7.0);
            assert_eq!(music_family(&shifted), f);
        }
        // un brano jazz-forma confrontato col vecchio riferimento unico chiederebbe acuti in più
        let jazz = REFERENCE_MUSIC_ACOUSTIC;
        let old = REFERENCE[8] - jazz[8] - ((3..8).map(|b| REFERENCE[b] - jazz[b]).sum::<f64>() / 5.0);
        assert!(old > 5.0, "col riferimento unico: {old}");
        assert_eq!(music_family(&jazz), MusicFamily::Acoustic);
    }

    /// cinematico: la mensola dei bassi non supera quella del «Cinema», 250 Hz scende di 1 dB
    /// (bassi già alzati dal profilo pronto) e le voci a 2-4 kHz non vengono tagliate
    #[test]
    fn cinematico_non_gonfia_i_bassi_e_tiene_le_voci() {
        let start = meq_core::model::preset_by_key("Cinema").unwrap();
        // tanti medi-alti e pochi bassi: la correzione da sola alzerebbe i bassi e taglierebbe 2-4 kHz
        let mut a = BandAnalyzer::new();
        a.add(&noise(RATE as usize * 4, 3, 0.5));
        let p = a.compute(AnalysisGoal::Cinematic, "msedge.exe").unwrap();
        let shelf = start.bands.iter().position(|b| b.kind == FilterKind::LowShelf).unwrap();
        assert!(p.bands[shelf].gain <= start.bands[shelf].gain + 1e-9, "mensola {}", p.bands[shelf].gain);
        for i in [6, 7] {
            assert!(p.bands[i].gain >= start.bands[i].gain - 1e-9, "banda {i}: {}", p.bands[i].gain);
        }
        if start.bands[shelf].gain >= BASS_LIFT_DB {
            // la correzione arriva al massimo a +3, la regola toglie 1 dB
            assert!(p.bands[3].gain <= start.bands[3].gain + PRESET_CORRECTION_DB - 1.0 + 1e-9, "250 Hz {}", p.bands[3].gain);
        }
    }

    // ---------- filtri nelle proposte ----------

    fn gains(v: [(usize, f64); 2]) -> [f64; 10] {
        let mut g = [0.0; 10];
        for (b, x) in v {
            g[b] = x;
        }
        g
    }

    /// la curva dei filtri scelti resta quella voluta (le campane di partenza), entro poco
    fn curve_kept(g: &[f64; 10], bands: &[Band]) {
        let peaks: Vec<Band> =
            (0..10).map(|b| Band { freq: FREQS[b], gain: g[b], q: DEFAULT_Q, kind: FilterKind::Peak }).collect();
        for f in [62.0, 125.0, 250.0, 1000.0, 4000.0] {
            let (want, got) = (meq_core::dsp::response_db(&peaks, f), meq_core::dsp::response_db(bands, f));
            assert!((want - got).abs() < 2.5, "a {f} Hz: voluto {want:.1}, ottenuto {got:.1}");
        }
    }

    #[test]
    fn bassi_inclinati_diventano_una_mensola() {
        let g = gains([(0, 3.0), (1, 3.5)]);
        let (bands, notes) = choose_filters(&g, None);
        assert_eq!((bands[1].kind, bands[1].gain), (FilterKind::LowShelf, 3.5));
        assert_eq!(bands[0].gain, 0.0);
        assert!(notes[0].contains("bassi"), "{notes:?}");
        curve_kept(&g, &bands);
    }

    #[test]
    fn acuti_inclinati_diventano_una_mensola() {
        let g = gains([(8, 2.0), (9, 3.0)]);
        let (bands, notes) = choose_filters(&g, None);
        assert_eq!((bands[8].kind, bands[8].gain), (FilterKind::HighShelf, 2.5));
        assert_eq!(bands[9].gain, 0.0);
        assert!(notes[0].contains("acuti"));
        curve_kept(&g, &bands);
    }

    #[test]
    fn troppi_sub_bassi_diventano_un_passa_alto() {
        let g = gains([(0, -3.0), (1, 0.0)]);
        let (bands, notes) = choose_filters(&g, None);
        assert_eq!(bands[0].kind, FilterKind::HighPass);
        assert!(notes[0].contains("passa-alto"));
        curve_kept(&g, &bands);
    }

    /// correzioni sparse, niente inclinazioni: restano campane, come prima
    #[test]
    fn senza_inclinazioni_restano_campane() {
        let g = [1.5, -1.0, 0.5, 0.0, -0.5, 0.0, 1.0, 2.0, -1.0, 2.0];
        let (bands, notes) = choose_filters(&g, None);
        assert!(notes.is_empty(), "{notes:?}");
        assert!(bands.iter().all(|b| b.kind == FilterKind::Peak) && bands.len() == 10);
        assert!(bands.iter().zip(g).all(|(b, x)| b.gain == x));
    }

    #[test]
    fn un_ronzio_aggiunge_i_notch() {
        let (bands, notes) = choose_filters(&[0.0; 10], Some((50.0, true)));
        assert_eq!(bands.len(), 12);
        assert_eq!((bands[10].kind, bands[10].freq), (FilterKind::Notch, 50.0));
        assert_eq!((bands[11].kind, bands[11].freq), (FilterKind::Notch, 100.0));
        assert!(notes[0].contains("50 Hz"));
    }

    fn sine(n: usize, hz: f64, amp: f32) -> impl Iterator<Item = f32> {
        (0..n).map(move |t| (std::f64::consts::TAU * hz * t as f64 / RATE as f64).sin() as f32 * amp)
    }

    /// un ronzio a 50 Hz (col suo armonico) sotto del rumore: si trova
    #[test]
    fn trova_il_ronzio_a_50_hz() {
        let n = RATE as usize * 10;
        let mut s = noise(n, 4, 0.3);
        for (v, (h1, h2)) in s.iter_mut().zip(sine(n, 50.0, 0.05).zip(sine(n, 100.0, 0.03))) {
            *v += h1 + h2;
        }
        let mut a = BandAnalyzer::new();
        a.add(&s);
        assert_eq!(a.hum(), Some((50.0, true)));
        let p = a.compute(AnalysisGoal::Balanced, "x.exe").unwrap();
        assert!(p.bands.iter().any(|b| b.kind == FilterKind::Notch && b.freq == 50.0));
        // senza ronzio, niente notch
        let mut b = BandAnalyzer::new();
        b.add(&noise(n, 4, 0.3));
        assert_eq!(b.hum(), None);
    }

    /// una linea di basso che cambia nota ogni mezzo secondo (49, 55, 65, 41 Hz) non è un ronzio,
    /// anche se a volte suona proprio a 50 Hz
    #[test]
    fn una_linea_di_basso_non_e_un_ronzio() {
        let mut s = noise(RATE as usize * 10, 5, 0.1);
        let notes = [49.0, 55.0, 65.0, 41.0];
        let half_s = RATE as usize / 2;
        for (i, v) in s.iter_mut().enumerate() {
            let f = notes[(i / half_s) % notes.len()];
            *v += (std::f64::consts::TAU * f * i as f64 / RATE as f64).sin() as f32 * 0.4;
        }
        let mut a = BandAnalyzer::new();
        a.add(&s);
        assert_eq!(a.hum(), None);
    }

    #[test]
    fn music_apps_are_recognized_by_name() {
        let a = BandAnalyzer::new();
        assert_eq!(a.recognize("Spotify.exe"), (AnalysisGoal::Balanced, "musica"));
        let mut b = BandAnalyzer::new();
        b.add(&noise(RATE as usize * 2, 9, 0.5));
        let AnalysisMsg::Result { results, .. } = b.result_msg("spotify.exe") else { panic!() };
        assert_eq!(results.len(), 5);
        // playlist: correzione contenuta, va bene per ogni genere
        assert!(results["playlist"].gains.iter().all(|g| g.abs() <= PLAYLIST_LIMIT_DB));
        assert_eq!(results["smart"].goal, AnalysisGoal::Balanced);
        // musica, con la famiglia verso cui si è corretto
        let what = results["smart"].recognized.as_deref().unwrap_or_default();
        assert!(what.starts_with("musica · "), "{what}");
        assert_eq!(results["competitive"].goal, AnalysisGoal::Competitive);
    }

    /// Le misure dei campioni veri registrati per la taratura (12/11/2026):
    /// (nome, programma, hits, width, flat, stab, beat, pauses, sub, riconoscimento atteso)
    // un audiolibro misura 3.14 colpi al secondo: non è pi greco
    #[allow(clippy::approx_constant)]
    const SAMPLES: &[(&str, AppKind, [f64; 7], &str)] = &[
        ("harry potter, azione", AppKind::Video, [0.25, 0.502, 0.057, 0.690, 0.067, 0.000, -5.0], "film o serie"),
        ("the lioness, azione", AppKind::Video, [1.09, 0.097, 0.065, 0.655, 0.041, 0.017, 8.9], "film o serie"),
        ("world invasion, azione", AppKind::Video, [1.09, 0.165, 0.088, 0.549, 0.085, 0.055, 3.0], "film o serie"),
        ("harry potter, dialogo", AppKind::Video, [1.05, 0.183, 0.043, 0.639, 0.060, 0.145, 3.9], "film o serie"),
        // l'unico sbagliato: dialogo mono, senza bassi, a ritmo di parlato. Suona come un podcast
        ("the lioness, dialogo", AppKind::Video, [2.14, 0.000, 0.050, 0.479, 0.071, 0.321, -13.6], "voce o podcast"),
        ("world invasion, dialogo", AppKind::Video, [2.09, 0.096, 0.031, 0.585, 0.066, 0.232, 5.6], "film o serie"),
        ("metro (storia: cinematico)", AppKind::Other, [0.93, 0.218, 0.068, 0.573, 0.043, 0.093, 8.5], "gioco"),
        ("gray zone pve (tattico: cinematico)", AppKind::Other, [0.44, 0.007, 0.189, 0.462, 0.119, 0.060, 3.8], "gioco"),
        ("need for speed, con musica", AppKind::Other, [0.16, 0.036, 0.061, 0.664, 0.134, 0.009, 1.6], "gioco"),
        ("need for speed, senza musica", AppKind::Other, [0.07, 0.028, 0.055, 0.674, 0.043, 0.012, -7.9], "gioco"),
        ("rainbow six", AppKind::Other, [1.46, 0.234, 0.071, 0.593, 0.034, 0.263, 4.4], "gioco d'azione"),
        // Tarkov a pezzi da 30 s: il looting sembra una voce ma da un gioco resta un gioco
        ("tarkov, looting", AppKind::Other, [3.05, 0.013, 0.077, 0.609, 0.130, 0.673, -15.9], "gioco"),
        ("tarkov, looting 2", AppKind::Other, [2.14, 0.018, 0.037, 0.631, 0.092, 0.382, -17.9], "gioco"),
        ("tarkov, scontro", AppKind::Other, [0.94, 0.452, 0.065, 0.657, 0.119, 0.130, -24.9], "gioco"),
        // clip di gioco (anche da YouTube senza commento): sparatutto competitivi e battle royale
        // "gioco d'azione", il resto cinematico
        ("Action rpg/cyberpunk2077 01", AppKind::Other, [1.58, 0.149, 0.028, 0.616, 0.040, 0.151, 14.3], "gioco"),
        ("Action rpg/cyberpunk2077 02 - spari", AppKind::Other, [0.81, 0.194, 0.076, 0.590, 0.236, 0.025, 7.7], "gioco"),
        ("battle-royale/PUBG-01", AppKind::Other, [1.88, 0.206, 0.129, 0.531, 0.049, 0.212, -2.5], "gioco d'azione"),
        ("battle-royale/PUBG-02", AppKind::Other, [0.38, 0.121, 0.103, 0.616, 0.067, 0.037, -1.3], "gioco d'azione"),
        ("battle-royale/apex legends-01", AppKind::Other, [1.17, 0.249, 0.144, 0.403, 0.047, 0.122, -1.3], "gioco d'azione"),
        ("battle-royale/apex legends-02", AppKind::Other, [1.23, 0.210, 0.119, 0.475, 0.089, 0.090, -0.2], "gioco d'azione"),
        // Overwatch (rifatto in stereo): combattimento continuo, quasi senza pause; la 02 resta fuori
        ("fps-competitivi/overwatch-01", AppKind::Other, [0.90, 0.135, 0.132, 0.367, 0.040, 0.054, 9.0], "gioco d'azione"),
        ("fps-competitivi/overwatch-03", AppKind::Other, [0.58, 0.119, 0.118, 0.425, 0.081, 0.014, 11.4], "gioco d'azione"),
        // terza tornata: strategia e sandbox cinematici (Minecraft, quasi tutto silenzio, non è uno
        // sparatutto), altre clip di Rainbow Six. Fuori Overwatch (registrato in mono), Rainbow Six 02,
        // Rust 01 e Terraria 03, che misurano dall'altra parte
        ("fps-competitivi/rainbow six-01", AppKind::Other, [1.29, 0.281, 0.094, 0.557, 0.034, 0.141, 2.4], "gioco d'azione"),
        ("fps-competitivi/rainbow six-03", AppKind::Other, [1.36, 0.158, 0.092, 0.568, 0.038, 0.137, -0.5], "gioco d'azione"),
        ("sandbox/minecraft-01", AppKind::Other, [1.81, 0.096, 0.162, 0.464, 0.046, 0.417, -3.1], "gioco"),
        ("sandbox/minecraft-02", AppKind::Other, [2.69, 0.073, 0.118, 0.500, 0.047, 0.416, -2.5], "gioco"),
        ("sandbox/minecraft-03", AppKind::Other, [1.40, 0.225, 0.032, 0.697, 0.037, 0.181, 0.2], "gioco"),
        ("sandbox/rust-02", AppKind::Other, [1.38, 0.123, 0.032, 0.602, 0.048, 0.210, 3.4], "gioco"),
        ("sandbox/rust-03", AppKind::Other, [1.25, 0.076, 0.084, 0.631, 0.052, 0.146, -2.6], "gioco"),
        ("sandbox/terraria-01", AppKind::Other, [2.02, 0.419, 0.034, 0.593, 0.201, 0.070, -7.1], "gioco"),
        ("sandbox/terraria-02", AppKind::Other, [1.12, 0.191, 0.069, 0.535, 0.274, 0.044, 0.3], "gioco"),
        ("strategia/Age of Empires IV-01", AppKind::Other, [1.39, 0.132, 0.065, 0.564, 0.033, 0.130, -3.1], "gioco"),
        ("strategia/Age of Empires IV-02", AppKind::Other, [1.39, 0.207, 0.060, 0.559, 0.026, 0.090, -5.0], "gioco"),
        ("strategia/Age of Empires IV-03", AppKind::Other, [1.29, 0.207, 0.061, 0.577, 0.081, 0.107, -1.9], "gioco"),
        ("strategia/Civilization 6-01", AppKind::Other, [0.69, 0.139, 0.054, 0.574, 0.054, 0.057, -7.1], "gioco"),
        ("strategia/Civilization 6-02", AppKind::Other, [0.23, 0.314, 0.027, 0.748, 0.032, 0.007, -2.8], "gioco"),
        ("strategia/Civilization 6-03", AppKind::Other, [0.65, 0.215, 0.057, 0.641, 0.079, 0.014, -0.3], "gioco"),
        ("strategia/Total War WARHAMMER III-01", AppKind::Other, [0.57, 0.148, 0.033, 0.671, 0.045, 0.033, 6.1], "gioco"),
        ("strategia/Total War WARHAMMER III-02", AppKind::Other, [0.18, 0.219, 0.044, 0.708, 0.038, 0.006, 6.6], "gioco"),
        ("strategia/Total War WARHAMMER III-03", AppKind::Other, [0.77, 0.221, 0.033, 0.641, 0.043, 0.062, 1.6], "gioco"),
        // seconda tornata: Diablo 4, The Witcher 3, Outlast 2, WRC, For Honor e Assassin's Creed 2
        // (cinematici anche nei duelli: chi li vuole competitivi lo sceglie nell'analisi), sport
        // cinematici. Restano fuori i duelli che misurano come uno sparatutto (Ghost of Yōtei
        // 01-02, Assassin's Creed 2-03)
        ("Action rpg/diablo 4-01", AppKind::Other, [0.91, 0.236, 0.058, 0.635, 0.057, 0.056, 5.8], "gioco"),
        ("Action rpg/diablo 4-02", AppKind::Other, [0.70, 0.254, 0.079, 0.574, 0.042, 0.043, -1.5], "gioco"),
        ("Action rpg/diablo 4-03", AppKind::Other, [0.62, 0.146, 0.113, 0.570, 0.093, 0.010, 1.2], "gioco"),
        ("Action rpg/the witcher 3-01", AppKind::Other, [1.30, 0.130, 0.026, 0.634, 0.068, 0.048, -1.4], "gioco"),
        ("Action rpg/the witcher 3-02", AppKind::Other, [1.30, 0.277, 0.061, 0.562, 0.078, 0.152, 1.8], "gioco"),
        ("Action rpg/the witcher 3-03", AppKind::Other, [0.38, 0.226, 0.071, 0.630, 0.105, 0.022, 2.5], "gioco"),
        ("corse/wrc-01", AppKind::Other, [0.76, 0.000, 0.057, 0.588, 0.059, 0.012, -6.2], "gioco"),
        ("horror/outlast 2-01", AppKind::Other, [0.82, 0.155, 0.068, 0.623, 0.049, 0.033, 0.1], "gioco"),
        ("horror/outlast 2-02", AppKind::Other, [0.51, 0.295, 0.061, 0.663, 0.250, 0.015, 1.9], "gioco"),
        ("horror/outlast 2-03", AppKind::Other, [0.93, 0.150, 0.085, 0.535, 0.069, 0.064, -2.0], "gioco"),
        ("open-world/assassins creed 2-01", AppKind::Other, [0.60, 0.345, 0.027, 0.740, 0.129, 0.016, 10.3], "gioco"),
        ("open-world/assassins creed 2-02", AppKind::Other, [1.40, 0.157, 0.046, 0.569, 0.063, 0.124, 9.8], "gioco"),
        ("open-world/for honor-01", AppKind::Other, [1.25, 0.041, 0.162, 0.410, 0.035, 0.198, -2.7], "gioco"),
        ("open-world/for honor-02", AppKind::Other, [1.03, 0.076, 0.076, 0.574, 0.041, 0.157, -0.8], "gioco"),
        ("open-world/for honor-03", AppKind::Other, [1.03, 0.091, 0.085, 0.536, 0.051, 0.092, 4.4], "gioco"),
        ("sport/UFC 5 carrer mode-01", AppKind::Other, [1.62, 0.107, 0.028, 0.565, 0.036, 0.219, 12.1], "gioco"),
        ("sport/UFC-01", AppKind::Other, [0.48, 0.168, 0.075, 0.607, 0.050, 0.005, -11.7], "gioco"),
        ("sport/fc26-01", AppKind::Other, [0.01, 0.724, 0.053, 0.756, 0.031, 0.000, -6.4], "gioco"),
        ("sport/fc26-02", AppKind::Other, [0.26, 0.427, 0.033, 0.777, 0.050, 0.006, -17.0], "gioco"),
        ("sport/nba 2k27-01", AppKind::Other, [0.75, 0.274, 0.049, 0.697, 0.041, 0.042, -9.5], "gioco"),
        ("sport/nba 2k27-02", AppKind::Other, [0.44, 0.455, 0.070, 0.668, 0.057, 0.011, -12.2], "gioco"),
        // open-world e rpg: clip mai viste quando la regola è stata tarata (17 su 19 giuste;
        // Ghost of Yotei 01-02, duelli di spada col vento, escono competitivi)
        ("open-world/elden ring-01", AppKind::Other, [0.50, 0.120, 0.054, 0.664, 0.033, 0.010, 10.9], "gioco"),
        ("open-world/elden ring-02", AppKind::Other, [0.24, 0.106, 0.085, 0.597, 0.064, 0.004, 4.0], "gioco"),
        ("open-world/elden ring-03", AppKind::Other, [0.71, 0.120, 0.063, 0.586, 0.042, 0.028, -0.3], "gioco"),
        ("open-world/ghost of yotei-03", AppKind::Other, [0.73, 0.461, 0.076, 0.551, 0.034, 0.021, 5.0], "gioco"),
        ("open-world/gta V-01", AppKind::Other, [1.47, 0.197, 0.053, 0.553, 0.205, 0.151, 0.3], "gioco"),
        ("open-world/gta V-02- free roaming", AppKind::Other, [0.19, 0.051, 0.016, 0.752, 0.042, 0.004, 2.3], "gioco"),
        ("open-world/red dead 2-01", AppKind::Other, [0.67, 0.048, 0.163, 0.443, 0.037, 0.113, -5.6], "gioco"),
        ("open-world/red dead 2-02", AppKind::Other, [0.81, 0.139, 0.049, 0.640, 0.032, 0.066, -0.5], "gioco"),
        ("open-world/red dead 2-03", AppKind::Other, [1.13, 0.096, 0.052, 0.570, 0.047, 0.119, 0.3], "gioco"),
        ("rpg/baldurs gate 3-01", AppKind::Other, [1.17, 0.203, 0.033, 0.637, 0.050, 0.052, -0.1], "gioco"),
        ("rpg/baldurs gate 3-02", AppKind::Other, [1.08, 0.187, 0.041, 0.647, 0.146, 0.056, 11.5], "gioco"),
        ("rpg/mass effect-01", AppKind::Other, [1.05, 0.281, 0.017, 0.695, 0.120, 0.148, 9.0], "gioco"),
        ("rpg/mass effect-02", AppKind::Other, [1.36, 0.058, 0.016, 0.669, 0.055, 0.157, 5.1], "gioco"),
        ("rpg/mass effect-03", AppKind::Other, [0.84, 0.109, 0.062, 0.616, 0.045, 0.036, 13.2], "gioco"),
        ("rpg/skyrim-01", AppKind::Other, [1.22, 0.276, 0.025, 0.635, 0.060, 0.089, 9.5], "gioco"),
        ("rpg/skyrim-02", AppKind::Other, [0.61, 0.247, 0.085, 0.523, 0.134, 0.058, 3.7], "gioco"),
        ("rpg/skyrim-03", AppKind::Other, [0.50, 1.097, 0.015, 0.720, 0.039, 0.024, 21.3], "gioco"),
        ("battle-royale/warzone-01", AppKind::Other, [1.53, 0.145, 0.106, 0.541, 0.045, 0.155, 5.7], "gioco d'azione"),
        ("battle-royale/warzone-02", AppKind::Other, [0.98, 0.100, 0.137, 0.481, 0.105, 0.086, 2.4], "gioco d'azione"),
        ("corse/Star Wars Galactic Racer-01", AppKind::Other, [0.28, 0.088, 0.081, 0.626, 0.059, 0.010, -1.9], "gioco"),
        ("corse/forza horizon 6-01", AppKind::Other, [0.14, 0.101, 0.076, 0.631, 0.287, 0.005, 3.4], "gioco"),
        ("corse/forza horizon 6-02-gameplay", AppKind::Other, [0.09, 0.083, 0.060, 0.688, 0.087, 0.006, -2.6], "gioco"),
        ("corse/forza horizon 6-02-intro gameplay + gameplay + menu gioco", AppKind::Other, [0.32, 0.074, 0.060, 0.661, 0.097, 0.006, -0.3], "gioco"),
        ("fps-competitivi/cs2-01", AppKind::Other, [1.75, 0.073, 0.099, 0.532, 0.059, 0.223, -2.5], "gioco d'azione"),
        ("fps-competitivi/cs2-02", AppKind::Other, [1.68, 0.136, 0.097, 0.536, 0.049, 0.254, -0.9], "gioco d'azione"),
        ("fps-competitivi/valorant-01", AppKind::Other, [1.21, 0.239, 0.125, 0.500, 0.091, 0.145, -3.0], "gioco d'azione"),
        ("fps-competitivi/valorant-02", AppKind::Other, [1.36, 0.295, 0.113, 0.492, 0.114, 0.118, 3.6], "gioco d'azione"),
        ("horror/Outlast-01", AppKind::Other, [0.59, 0.349, 0.048, 0.677, 0.071, 0.035, -2.4], "gioco"),
        ("horror/Visage-01- investigazione", AppKind::Other, [0.73, 0.550, 0.035, 0.682, 0.056, 0.089, 3.3], "gioco"),
        ("horror/deadspace2-01-moviemento dialoghi", AppKind::Other, [0.72, 0.230, 0.046, 0.690, 0.046, 0.049, 3.2], "gioco"),
        ("horror/deadspace2-02-combattimento", AppKind::Other, [0.52, 0.138, 0.103, 0.580, 0.044, 0.014, 6.2], "gioco"),
        ("horror/visage-02- momenti paranormali", AppKind::Other, [0.69, 0.546, 0.013, 0.710, 0.108, 0.090, 9.9], "gioco"),
        ("horror/visage-03- momenti paranorlmali + investigazione", AppKind::Other, [0.69, 0.186, 0.050, 0.613, 0.131, 0.122, 7.2], "gioco"),
        ("storia-singleplayer/blackops-01", AppKind::Other, [0.73, 0.224, 0.067, 0.613, 0.065, 0.066, 7.9], "gioco"),
        ("storia-singleplayer/hogwarts legacy-01-dialoghi + intro", AppKind::Other, [1.55, 0.188, 0.035, 0.618, 0.058, 0.205, -1.8], "gioco"),
        ("storia-singleplayer/hogwarts legacy-02-dialoghi +azione", AppKind::Other, [1.02, 0.215, 0.038, 0.658, 0.068, 0.097, 2.9], "gioco"),
        ("storia-singleplayer/hogwarts legacy-03-gameplay", AppKind::Other, [0.93, 0.217, 0.027, 0.686, 0.064, 0.043, 6.6], "gioco"),
        ("tattici/readyornotsteam-win64-shipping-01", AppKind::Other, [1.48, 0.180, 0.040, 0.653, 0.051, 0.176, 2.9], "gioco"),
        ("tattici/EscapeFromTarkov.exe", AppKind::Other, [1.98, 0.251, 0.051, 0.628, 0.094, 0.298, -19.9], "gioco"),
        ("tattici/Hunt Showdown-01", AppKind::Other, [0.62, 0.230, 0.053, 0.699, 0.032, 0.042, 2.5], "gioco"),
        ("acustica 1", AppKind::Video, [1.10, 0.254, 0.017, 0.682, 0.220, 0.073, -5.9], "musica"),
        ("acustica 2", AppKind::Video, [1.22, 0.223, 0.019, 0.555, 0.055, 0.079, -13.6], "musica"),
        ("acustica 3", AppKind::Video, [1.30, 0.035, 0.019, 0.551, 0.384, 0.038, -7.9], "musica"),
        ("classica 1", AppKind::Video, [0.17, 0.227, 0.000, 0.912, 0.204, 0.000, -12.7], "musica"),
        ("classica 2", AppKind::Video, [0.17, 0.159, 0.002, 0.778, 0.169, 0.001, -13.4], "musica"),
        ("classica 3", AppKind::Video, [0.73, 0.822, 0.000, 0.890, 0.104, 0.016, -3.5], "musica"),
        ("elettronica 1", AppKind::Video, [1.75, 0.040, 0.091, 0.384, 0.586, 0.086, 9.2], "musica"),
        ("elettronica 2", AppKind::Video, [1.64, 0.023, 0.059, 0.489, 0.779, 0.135, 12.2], "musica"),
        ("elettronica 3", AppKind::Video, [1.01, 0.041, 0.074, 0.500, 0.713, 0.076, 0.5], "musica"),
        ("pop 1", AppKind::Video, [0.65, 0.158, 0.052, 0.529, 0.246, 0.035, -0.5], "musica"),
        ("pop 2", AppKind::Video, [0.50, 0.187, 0.105, 0.400, 0.383, 0.032, -1.4], "musica"),
        ("pop 3", AppKind::Video, [0.80, 0.184, 0.044, 0.551, 0.512, 0.007, 4.6], "musica"),
        ("rap 1", AppKind::Video, [1.60, 0.033, 0.025, 0.610, 0.401, 0.041, 7.7], "musica"),
        ("rap 2", AppKind::Video, [1.24, 0.023, 0.028, 0.664, 0.621, 0.013, 12.9], "musica"),
        ("rap 3", AppKind::Video, [1.19, 0.065, 0.034, 0.637, 0.680, 0.019, 11.3], "musica"),
        ("rock 1", AppKind::Video, [1.37, 0.079, 0.052, 0.524, 0.429, 0.056, -2.0], "musica"),
        ("rock 2", AppKind::Video, [0.40, 0.155, 0.071, 0.509, 0.254, 0.027, -5.3], "musica"),
        ("rock 3", AppKind::Video, [1.24, 0.387, 0.029, 0.679, 0.517, 0.082, -2.2], "musica"),
        ("video parlato 1", AppKind::Video, [1.45, 0.083, 0.042, 0.574, 0.114, 0.150, -3.0], "voce o podcast"),
        ("video parlato 2", AppKind::Video, [1.67, 0.002, 0.043, 0.560, 0.076, 0.312, -9.6], "voce o podcast"),
        ("video parlato 3", AppKind::Video, [2.67, 0.001, 0.028, 0.476, 0.042, 0.312, -13.4], "voce o podcast"),
        ("podcast 1", AppKind::Video, [2.09, 0.000, 0.053, 0.464, 0.041, 0.312, -16.5], "voce o podcast"),
        ("podcast 2", AppKind::Video, [3.21, 0.000, 0.031, 0.374, 0.078, 0.355, -26.9], "voce o podcast"),
        ("podcast 3", AppKind::Video, [3.08, 0.000, 0.019, 0.455, 0.051, 0.347, -26.0], "voce o podcast"),
        // 13/11/2026: altri 34 campioni (anime, documentari, fantascienza, horror; colonne sonore,
        // indie, jazz, lofi, metal; audiolibri, dirette). Sbagliato solo l'anime e3, tutto parlato:
        // come il dialogo di The Lioness, suona come un podcast. I documentari vanno bene in tutti e due i modi
        ("film/animazione-anime/e1", AppKind::Video, [0.86, 0.150, 0.083, 0.554, 0.048, 0.064, -10.3], "film o serie"),
        ("film/animazione-anime/e2", AppKind::Video, [0.56, 0.168, 0.075, 0.608, 0.117, 0.012, 0.3], "film o serie"),
        ("film/animazione-anime/e3", AppKind::Video, [1.91, 0.028, 0.079, 0.365, 0.064, 0.249, -9.3], "voce o podcast"),
        ("film/documentari/e1", AppKind::Video, [2.32, 0.000, 0.013, 0.685, 0.047, 0.189, -18.8], "voce o podcast"),
        ("film/documentari/e2", AppKind::Video, [1.28, 0.099, 0.026, 0.635, 0.093, 0.166, -5.9], "voce o podcast"),
        ("film/documentari/e3", AppKind::Video, [1.66, 0.086, 0.017, 0.657, 0.067, 0.157, -0.0], "voce o podcast"),
        ("film/fantascienza-fantasy/e1", AppKind::Video, [0.97, 0.235, 0.033, 0.633, 0.075, 0.037, 8.4], "film o serie"),
        ("film/fantascienza-fantasy/e2-world war z parlato + azione", AppKind::Video, [0.47, 0.332, 0.046, 0.672, 0.052, 0.020, 0.4], "film o serie"),
        ("film/fantascienza-fantasy/e3-world war z parlato + azione", AppKind::Video, [0.53, 0.190, 0.052, 0.655, 0.053, 0.018, 7.9], "film o serie"),
        ("film/fantascienza-fantasy/e4", AppKind::Video, [0.46, 0.160, 0.029, 0.713, 0.034, 0.027, 8.6], "film o serie"),
        ("film/horror-thriller/e1", AppKind::Video, [0.97, 0.475, 0.046, 0.646, 0.092, 0.126, 4.1], "film o serie"),
        ("film/horror-thriller/e2", AppKind::Video, [1.11, 0.331, 0.028, 0.645, 0.049, 0.116, 12.8], "film o serie"),
        ("film/horror-thriller/e3", AppKind::Video, [1.66, 0.041, 0.039, 0.564, 0.033, 0.141, 19.4], "film o serie"),
        ("musica/colonne-sonore/s1", AppKind::Video, [0.08, 0.657, 0.002, 0.870, 0.255, 0.001, 1.2], "musica"),
        ("musica/colonne-sonore/s2", AppKind::Video, [0.33, 0.322, 0.040, 0.650, 0.508, 0.000, 8.7], "musica"),
        ("musica/colonne-sonore/s3", AppKind::Video, [0.13, 0.331, 0.001, 0.877, 0.184, 0.018, 27.1], "musica"),
        ("musica/indie/s1", AppKind::Video, [1.19, 0.084, 0.050, 0.506, 0.406, 0.066, -1.8], "musica"),
        ("musica/indie/s2", AppKind::Video, [1.22, 0.122, 0.009, 0.652, 0.292, 0.034, 2.0], "musica"),
        ("musica/indie/s3", AppKind::Video, [0.25, 0.198, 0.033, 0.684, 0.338, 0.004, -3.0], "musica"),
        ("musica/jazz-blues/s1", AppKind::Video, [1.48, 0.520, 0.001, 0.743, 0.057, 0.108, 3.5], "musica"),
        ("musica/jazz-blues/s2", AppKind::Video, [1.53, 0.000, 0.014, 0.573, 0.467, 0.175, -1.6], "musica"),
        ("musica/jazz-blues/s3", AppKind::Video, [1.48, 0.000, 0.001, 0.737, 0.169, 0.106, -2.9], "musica"),
        ("musica/lofi-ambient/s1", AppKind::Video, [1.20, 0.372, 0.001, 0.890, 0.293, 0.037, 8.1], "musica"),
        ("musica/lofi-ambient/s2", AppKind::Video, [0.91, 0.153, 0.001, 0.861, 0.573, 0.022, -12.2], "musica"),
        ("musica/lofi-ambient/s3", AppKind::Video, [1.84, 0.131, 0.000, 0.895, 0.368, 0.011, 6.3], "musica"),
        ("musica/metal/s1", AppKind::Video, [0.05, 0.311, 0.130, 0.497, 0.349, 0.000, 5.2], "musica"),
        ("musica/metal/s2", AppKind::Video, [0.12, 0.274, 0.124, 0.489, 0.516, 0.000, -1.1], "musica"),
        ("musica/metal/s3", AppKind::Video, [0.05, 0.388, 0.155, 0.459, 0.487, 0.000, 4.5], "musica"),
        ("voce/audiolibri/s1", AppKind::Video, [2.84, 0.000, 0.034, 0.399, 0.046, 0.467, -6.4], "voce o podcast"),
        ("voce/audiolibri/s2", AppKind::Video, [3.14, 0.000, 0.021, 0.532, 0.033, 0.317, -8.5], "voce o podcast"),
        ("voce/audiolibri/s3", AppKind::Video, [2.77, 0.000, 0.034, 0.389, 0.062, 0.234, 1.7], "voce o podcast"),
        ("voce/dirette-streaming/e1", AppKind::Video, [1.79, 0.040, 0.061, 0.470, 0.051, 0.238, -9.1], "voce o podcast"),
        ("voce/dirette-streaming/e2", AppKind::Video, [1.84, 0.032, 0.086, 0.524, 0.051, 0.348, -0.8], "voce o podcast"),
        ("voce/dirette-streaming/e3", AppKind::Video, [1.53, 0.001, 0.050, 0.491, 0.066, 0.303, -12.0], "voce o podcast"),
    ];

    fn traits(v: [f64; 7]) -> Traits {
        Traits { hits: v[0], width: v[1], flat: v[2], stab: v[3], beat: v[4], pauses: v[5], sub: v[6], lra: 0.0 }
    }

    /// ogni obiettivo si confronta con la sua categoria: la musica con la musica, i giochi con i
    /// giochi, film e serie (app video) coi film
    #[test]
    fn ogni_obiettivo_ha_il_suo_riferimento() {
        assert_eq!(reference(AnalysisGoal::Balanced, AppKind::Music), &REFERENCE);
        assert_eq!(reference(AnalysisGoal::Playlist, AppKind::Music), &REFERENCE);
        assert_eq!(reference(AnalysisGoal::Competitive, AppKind::Other), &REFERENCE_GAME_COMPETITIVE);
        assert_eq!(reference(AnalysisGoal::Cinematic, AppKind::Other), &REFERENCE_GAME_CINEMATIC);
        assert_eq!(reference(AnalysisGoal::Cinematic, AppKind::Video), &REFERENCE_FILM);
        // giochi e film hanno più acuti della musica: il riferimento non li deve tagliare
        const { assert!(REFERENCE_GAME_COMPETITIVE[8] > REFERENCE[8] + 5.0) };
    }

    #[test]
    fn i_campioni_veri_sono_riconosciuti() {
        for (name, kind, v, want) in SAMPLES {
            assert_eq!(classify(*kind, &traits(*v)).1, *want, "{name}");
        }
    }

    #[test]
    fn una_serie_d_azione_non_e_un_gioco_competitivo() {
        // il caso segnalato: The Lioness era finita in "Competitivo"
        let t = traits(SAMPLES[1].2);
        assert_eq!(classify(AppKind::Video, &t), (AnalysisGoal::Cinematic, "film o serie"));
        // da un gioco quel suono resta cinematico; il competitivo è per i colpi fitti di R6
        assert_eq!(classify(AppKind::Other, &t), (AnalysisGoal::Cinematic, "gioco"));
        let r6 = SAMPLES.iter().find(|s| s.0 == "rainbow six").unwrap();
        assert_eq!(classify(AppKind::Other, &traits(r6.2)), (AnalysisGoal::Competitive, "gioco d'azione"));
    }

    #[test]
    fn il_programma_decide_per_musica_e_chiamate() {
        let podcast = traits(SAMPLES.iter().find(|s| s.0 == "podcast 3").unwrap().2);
        assert_eq!(classify(AppKind::Music, &podcast).0, AnalysisGoal::Balanced);
        assert_eq!(classify(AppKind::Voice, &traits(SAMPLES[1].2)), (AnalysisGoal::Balanced, "voce"));
        assert_eq!(app_kind("MSEdge.exe"), AppKind::Video);
        assert_eq!(app_kind("RainbowSix.exe"), AppKind::Other);
    }

    #[test]
    fn mono_e_stereo() {
        let n = noise(RATE as usize * 3, 4, 0.4);
        let mut mono = BandAnalyzer::new();
        mono.add_stereo(&n.iter().flat_map(|&v| [v, v]).collect::<Vec<_>>());
        assert!(mono.traits().width < 1e-6);
        let m = noise(RATE as usize * 3, 77, 0.4);
        let mut wide = BandAnalyzer::new();
        wide.add_stereo(&n.iter().zip(&m).flat_map(|(&l, &r)| [l, r]).collect::<Vec<_>>());
        assert!(wide.traits().width > 0.8);
    }

    #[test]
    fn colpi_a_tempo_sono_ritmo_e_una_nota_tenuta_e_stabile() {
        // un colpo di rumore ogni mezzo secondo, sopra un fondo debole
        let mut beat = BandAnalyzer::new();
        let mut s = noise(RATE as usize * 8, 3, 0.02);
        let burst = noise(2400, 5, 0.8);
        for start in (0..s.len() - 2400).step_by(RATE as usize / 2) {
            for (i, b) in burst.iter().enumerate() {
                s[start + i] += b;
            }
        }
        beat.add(&s);
        assert!(beat.traits().beat >= 0.23, "{:?}", beat.traits());
        // un accordo tenuto
        let mut held = BandAnalyzer::new();
        let chord: Vec<f32> = sine(RATE as usize * 5, 220.0, 0.3)
            .zip(sine(RATE as usize * 5, 330.0, 0.2))
            .zip(sine(RATE as usize * 5, 440.0, 0.1))
            .map(|((a, b), c)| a + b + c)
            .collect();
        held.add(&chord);
        let t = held.traits();
        assert!(t.stab >= 0.75 && t.pauses < 0.01, "{t:?}");
        assert_eq!(classify(AppKind::Video, &t).1, "musica");
    }

    /// il filtro K dello standard: ~+0.7 dB a 1 kHz (da qui il −0.691 della formula dei LUFS),
    /// ~+4 dB sugli acuti, i sub-bassi molto attenuati
    #[test]
    fn filtro_k_come_lo_standard() {
        let db = |f: f64| 10.0 * k_weight(f).log10();
        assert!((db(1000.0) - 0.69).abs() < 0.1, "{}", db(1000.0));
        assert!((db(10000.0) - 4.0).abs() < 0.3, "{}", db(10000.0));
        assert!(db(20.0) < -10.0, "{}", db(20.0));
    }

    /// volume sempre uguale: dinamica nulla; metà a −10 dB: dinamica 10 LU
    #[test]
    fn dinamica_misurata() {
        let fps = RATE as usize / HOP;
        let flat = vec![-20.0f32; 60 * fps];
        assert!(loudness_range(&flat) < 0.1);
        let steps: Vec<f32> = (0..120 * fps).map(|i| if (i / (20 * fps)) % 2 == 0 { -20.0 } else { -30.0 }).collect();
        let lra = loudness_range(&steps);
        assert!((lra - 10.0).abs() < 0.5, "{lra}");
    }

    /// dove si parla, le bande delle parole si abbassano poco: 2 kHz al minimo, bassi e 16 kHz liberi
    #[test]
    fn voci_protette() {
        let l = voice_cut_limits();
        assert_eq!(l[0], 6.0);
        assert_eq!(l[9], 6.0);
        assert!((l[6] - 1.5).abs() < 1e-9);
        assert!(l[5] < 2.5 && l[7] < 3.0);
    }
}
