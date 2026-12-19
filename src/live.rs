//! Live subtitles pipeline, shared by the app and the benchmark.
//!
//! Two passes, so text appears while people are still talking:
//! - Draft: every DRAFT_EVERY seconds a fast model re-reads the phrase still being spoken
//!   and the subtitle shows what it has so far.
//! - Final: when the phrase ends (pause, or MAX length), the accurate model writes the line
//!   that replaces the draft.

use crate::engine::Engine;
use crate::segmenter::{Segmenter, SpeechScorer};
use crate::{audio, text};
use std::time::Instant;

const DRAFT_EVERY: f32 = 0.7;
const DRAFT_MIN: f32 = 0.8;

pub enum Kind {
    Draft,
    Final,
}

pub struct Out {
    pub kind: Kind,
    pub text: String,
    /// Stream time (seconds) the text covers.
    pub from: f32,
    pub to: f32,
    /// Seconds the model took.
    pub took: f32,
}

pub struct Live {
    seg: Segmenter,
    accurate: Engine,
    fast: Option<Engine>,
    language: Option<String>,
    /// Translate into English (true) or keep the language that is spoken (false).
    to_english: bool,
    drafted_at: f32,
}

impl Live {
    /// `fast` writes drafts; without it only final lines are shown. `speech` (a speech
    /// detector) cuts phrases by speech instead of loudness.
    pub fn new(accurate: Engine, fast: Option<Engine>, speech: Option<SpeechScorer>, language: Option<String>) -> Self {
        let seg = match speech {
            Some(s) => Segmenter::with_speech_detector(s),
            None => Segmenter::new(),
        };
        Self { seg, accurate, fast, language, to_english: true, drafted_at: 0.0 }
    }

    /// Write lines in the language being spoken instead of translating them into English.
    pub fn as_spoken(mut self) -> Self {
        self.to_english = false;
        self
    }

    /// Seconds of audio waiting in the current phrase.
    pub fn pending_secs(&self) -> f32 {
        self.seg.pending_secs()
    }

    /// Drop everything queued (used to catch up when far behind).
    pub fn reset(&mut self) {
        self.seg.clear();
        self.drafted_at = 0.0;
    }

    /// Feed new audio; returns finished lines and, if due, a draft of the phrase in progress.
    /// `spare_time` says the caller is keeping up; drafts are skipped when it isn't, so they
    /// never delay final lines.
    pub fn feed(&mut self, samples: &[f32], spare_time: bool) -> Vec<Out> {
        let (lang, to_english) = (self.language.clone(), self.to_english);
        let run = |engine: &Engine, audio: &[f32]| {
            let lang = lang.as_deref();
            if to_english { engine.translate(audio, lang) } else { engine.transcribe(audio, lang, &[]) }
        };
        let mut out = Vec::new();
        for chunk in self.seg.push(samples) {
            self.drafted_at = 0.0;
            let t = Instant::now();
            let Ok(raw) = run(&self.accurate, &chunk.audio) else { continue };
            let line = text::subtitle_clean(&text::finish(&raw, &[]));
            out.push(Out {
                kind: Kind::Final,
                text: if text::is_subtitle_noise(&line) { String::new() } else { line },
                from: chunk.start_secs(),
                to: chunk.end_secs(),
                took: t.elapsed().as_secs_f32(),
            });
        }
        let pending = self.seg.pending_secs();
        if let Some(fast) = self.fast.as_ref().filter(|_| spare_time && out.is_empty()) {
            if pending >= DRAFT_MIN && pending - self.drafted_at >= DRAFT_EVERY && audio::rms(self.seg.pending()) > 0.01 {
                self.drafted_at = pending;
                let t = Instant::now();
                if let Ok(raw) = run(fast, self.seg.pending()) {
                    let line = text::subtitle_clean(&text::finish(&raw, &[]));
                    if !text::is_subtitle_noise(&line) {
                        let to = self.seg.pending_start_secs() + pending;
                        out.push(Out { kind: Kind::Draft, text: line, from: self.seg.pending_start_secs(), to, took: t.elapsed().as_secs_f32() });
                    }
                }
            }
        }
        out
    }
}
