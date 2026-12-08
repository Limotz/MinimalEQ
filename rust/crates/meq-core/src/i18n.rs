//! Lingua dell'app: italiano o inglese, scelta da sola dalla lingua di Windows (italiano se Windows
//! è in italiano, inglese in tutti gli altri casi).
//!
//! I testi nel codice restano in italiano e sono anche la chiave: `t("Avvia con Windows")` dà
//! "Start with Windows" in inglese. Per un'altra lingua basta un altro dizionario come `EN`
//! (`i18n_en.rs`); un testo che manca resta in italiano invece di sparire.
//! Il registro (`engine.log`) resta in italiano: serve a noi, non a chi usa l'app.

use serde::Serialize;
use ts_rs::TS;
use std::collections::HashMap;
use std::fmt::Display;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::OnceLock;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "lowercase")]
#[ts(export)]
pub enum Lang {
    It,
    En,
}

static LANG: AtomicU8 = AtomicU8::new(0);

/// all'avvio, dalla lingua del sistema
pub fn set_lang(l: Lang) {
    LANG.store(if l == Lang::En { 1 } else { 0 }, Ordering::Relaxed);
}

pub fn lang() -> Lang {
    if LANG.load(Ordering::Relaxed) == 1 {
        Lang::En
    } else {
        Lang::It
    }
}

/// "it-IT", "it", "en-US", "de-DE"… → italiano solo se è italiano, inglese tutto il resto
pub fn from_tag(tag: &str) -> Lang {
    if tag.to_lowercase().starts_with("it") {
        Lang::It
    } else {
        Lang::En
    }
}

fn en() -> &'static HashMap<&'static str, &'static str> {
    static MAP: OnceLock<HashMap<&'static str, &'static str>> = OnceLock::new();
    MAP.get_or_init(|| crate::i18n_en::EN.iter().copied().collect())
}

/// il testo nella lingua dell'app (la chiave è il testo italiano)
pub fn t(it: &'static str) -> &'static str {
    match lang() {
        Lang::It => it,
        Lang::En => en().get(it).copied().unwrap_or(it),
    }
}

/// come `t`, per un testo che arriva già fatto (es. il motivo di un errore del motore audio)
pub fn tr(it: &str) -> String {
    match lang() {
        Lang::It => it.to_string(),
        Lang::En => en().get(it).map(|s| s.to_string()).unwrap_or_else(|| it.to_string()),
    }
}

/// Il nome di un profilo come si mostra: quello di base si chiama "Predefinito" nelle impostazioni
/// (è il suo nome vero, e non si rinomina) ma in inglese si vede "Default"
pub fn shown_name(name: &str) -> String {
    if name == crate::model::DEFAULT_PROFILE_NAME {
        t(crate::model::DEFAULT_PROFILE_NAME).to_string()
    } else {
        name.to_string()
    }
}

/// come `t`, con i segnaposto `{nome}` riempiti: `tf("Download in corso… {p}%", &[("p", &40)])`
pub fn tf(it: &'static str, args: &[(&str, &dyn Display)]) -> String {
    let mut s = t(it).to_string();
    for (k, v) in args {
        s = s.replace(&format!("{{{k}}}"), &v.to_string());
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn italiano_o_inglese() {
        assert_eq!(from_tag("it-IT"), Lang::It);
        assert_eq!(from_tag("en-US"), Lang::En);
        assert_eq!(from_tag("de-DE"), Lang::En);
        assert_eq!(from_tag(""), Lang::En);
    }

    #[test]
    fn ogni_testo_inglese_ha_i_suoi_segnaposto() {
        // una traduzione non perde né inventa i {segnaposto} dell'italiano
        let ph = |s: &str| {
            let mut v: Vec<String> = s.split('{').skip(1).filter_map(|p| p.split_once('}').map(|x| x.0.to_string())).collect();
            v.sort();
            v
        };
        for (it, en) in crate::i18n_en::EN {
            assert_eq!(ph(it), ph(en), "{it}");
        }
    }
}
