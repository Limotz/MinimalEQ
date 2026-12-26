//! La sorpresa: dopo un po' di musica un personaggio con le cuffie si affaccia in fondo alla
//! finestra (`ui/renderer/visitor.ts`). Qui si conta solo la musica ascoltata; quando farsi vedere
//! (una volta al giorno, finestra davanti, niente altro aperto) lo decide l'interfaccia.
//!
//! Musica: un'app di musica che suona, oppure un browser o lettore video il cui suono è musica.
//! Per questi si ascoltano pochi secondi ogni tanto, dall'uscita e mai dall'app: catturare un
//! browser che è in chiamata può bloccargli il microfono. Con un gioco che suona non si conta.

use crate::core::Shared;
use meq_platform::analysis::{app_kind, AppKind};
use std::time::{Duration, Instant};

/// quanta musica serve
const AFTER: Duration = Duration::from_secs(20 * 60);
/// ogni quanto si riascolta un browser, e per quanto
const SAMPLE_EVERY: Duration = Duration::from_secs(3 * 60);
const SAMPLE_FOR: Duration = Duration::from_secs(15);
/// fra due istantanee passa circa un secondo; un salto più lungo è una sospensione del PC
const MAX_STEP: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Source {
    /// niente, o qualcosa che non è musica (giochi, chiamate)
    None,
    MusicApp,
    /// browser o lettore: decide l'ascolto
    Video,
}

fn source<'a>(playing: impl Iterator<Item = &'a str>) -> Source {
    let mut s = Source::None;
    for exe in playing {
        match app_kind(exe) {
            AppKind::Other | AppKind::Voice => return Source::None,
            AppKind::Music => s = Source::MusicApp,
            AppKind::Video if s == Source::None => s = Source::Video,
            AppKind::Video => {}
        }
    }
    s
}

#[derive(Default)]
pub struct MusicClock {
    heard: Duration,
    last: Option<Instant>,
    /// sta suonando musica adesso
    now: bool,
    /// l'ultimo ascolto del browser: quando è partito, e se era musica
    sampled: Option<Instant>,
    video_is_music: bool,
}

impl MusicClock {
    /// a ogni istantanea delle app; `true` = serve un ascolto dell'uscita
    fn step<'a>(&mut self, playing: impl Iterator<Item = &'a str>, at: Instant) -> bool {
        let dt = self.last.map_or(Duration::ZERO, |l| at.duration_since(l));
        self.last = Some(at);
        let src = source(playing);
        if src != Source::Video {
            // la prossima volta il browser si riascolta da capo
            self.video_is_music = false;
            self.sampled = None;
        }
        self.now = src == Source::MusicApp || (src == Source::Video && self.video_is_music);
        if self.now && dt <= MAX_STEP {
            self.heard += dt;
        }
        let sample = src == Source::Video && self.sampled.is_none_or(|s| at.duration_since(s) >= SAMPLE_EVERY);
        if sample {
            self.sampled = Some(at);
        }
        sample
    }

    /// è il momento buono?
    pub fn ready(&self) -> bool {
        self.now && self.heard >= AFTER
    }

    /// si è fatto vedere: si ricomincia a contare
    pub fn reset(&mut self) {
        self.heard = Duration::ZERO;
    }
}

/// Dopo ogni istantanea delle app. L'eventuale ascolto gira su un suo filo, fuori dal lock.
pub fn on_snapshot(shared: &Shared) {
    let an = {
        let mut c = shared.lock();
        let playing = c.engine.playing();
        if !c.music.step(playing.iter().map(String::as_str), Instant::now()) {
            return;
        }
        c.platform.analysis.clone()
    };
    let Some(an) = an else { return };
    let shared = shared.clone();
    let _ = std::thread::Builder::new().name("meq-musica".into()).spawn(move || {
        let music = an.output_is_music(SAMPLE_FOR);
        let mut c = shared.lock();
        // nel frattempo il browser ha smesso: l'ascolto non vale più
        if c.music.sampled.is_some() {
            c.music.video_is_music = music;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(c: &mut MusicClock, apps: &[&str], from: Instant, secs: u64) -> usize {
        (0..=secs).filter(|s| c.step(apps.iter().copied(), from + Duration::from_secs(*s))).count()
    }

    #[test]
    fn counts_music_apps_and_keeps_the_count_through_pauses() {
        let (mut c, t) = (MusicClock::default(), Instant::now());
        run(&mut c, &["spotify.exe"], t, 700);
        run(&mut c, &[], t + Duration::from_secs(701), 300);
        assert!(!c.ready());
        run(&mut c, &["spotify.exe"], t + Duration::from_secs(1002), 600);
        assert!(c.ready());
        c.reset();
        assert!(!c.ready());
    }

    #[test]
    fn never_with_a_game_or_a_call() {
        let (mut c, t) = (MusicClock::default(), Instant::now());
        run(&mut c, &["spotify.exe"], t, 1300);
        assert!(c.ready());
        for other in ["cs2.exe", "discord.exe"] {
            c.step(["spotify.exe", other].into_iter(), t + Duration::from_secs(1301));
            assert!(!c.ready());
        }
    }

    #[test]
    fn a_browser_counts_only_when_it_sounds_like_music() {
        let (mut c, t) = (MusicClock::default(), Instant::now());
        // un ascolto subito, poi uno ogni 3 minuti
        assert_eq!(run(&mut c, &["chrome.exe"], t, 1300), 8);
        assert!(!c.ready());
        c.video_is_music = true;
        run(&mut c, &["chrome.exe"], t + Duration::from_secs(1301), 1300);
        assert!(c.ready());
    }

    #[test]
    fn sleep_is_not_music() {
        let (mut c, t) = (MusicClock::default(), Instant::now());
        run(&mut c, &["spotify.exe"], t, 10);
        c.step(["spotify.exe"].into_iter(), t + Duration::from_secs(9000));
        assert!(!c.ready());
    }
}
