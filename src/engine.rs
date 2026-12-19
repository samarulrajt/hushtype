//! Offline speech recognition with whisper.cpp.

use anyhow::{Context, Result};
use std::path::Path;
use whisper_rs::{FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters};

pub struct Engine {
    ctx: WhisperContext,
}

impl Engine {
    pub fn load(model: &Path) -> Result<Self> {
        whisper_rs::install_logging_hooks(); // routes whisper.cpp's console noise into `log` (silent by default)
        let path = model.to_str().context("Model path is not valid UTF-8")?;
        let ctx = WhisperContext::new_with_params(path, WhisperContextParameters::default())
            .with_context(|| format!("Could not load speech model {path}"))?;
        Ok(Self { ctx })
    }

    /// Transcribe 16 kHz mono audio. `language` is an ISO code like "en", or None to auto-detect.
    /// `vocabulary` biases recognition towards names and jargon the user listed.
    pub fn transcribe(&self, audio: &[f32], language: Option<&str>, vocabulary: &[String]) -> Result<String> {
        self.run(audio, language, vocabulary, false)
    }

    /// Speech in any language, written out in English (Whisper's built-in translation).
    pub fn translate(&self, audio: &[f32], language: Option<&str>) -> Result<String> {
        self.run(audio, language, &[], true)
    }

    fn run(&self, audio: &[f32], language: Option<&str>, vocabulary: &[String], translate: bool) -> Result<String> {
        // whisper.cpp needs at least ~1 s of audio; pad short clips with silence.
        let min = crate::audio::TARGET_RATE as usize * 11 / 10;
        let mut padded;
        let audio = if audio.len() < min {
            padded = audio.to_vec();
            padded.resize(min, 0.0);
            &padded[..]
        } else {
            audio
        };

        let mut state = self.ctx.create_state().context("Speech engine could not start")?;
        let mut p = FullParams::new(SamplingStrategy::Greedy { best_of: 1 });
        let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).clamp(1, 8);
        p.set_n_threads(threads as i32);
        p.set_language(language);
        p.set_translate(translate);
        p.set_no_context(true);
        p.set_suppress_blank(true);
        p.set_print_progress(false);
        p.set_print_realtime(false);
        p.set_print_special(false);
        p.set_print_timestamps(false);
        let prompt;
        if !vocabulary.is_empty() {
            prompt = format!("Glossary: {}.", vocabulary.join(", "));
            p.set_initial_prompt(&prompt);
        }
        state.full(p, audio).context("Speech recognition failed")?;

        let mut text = String::new();
        for i in 0..state.full_n_segments() {
            if let Some(seg) = state.get_segment(i) {
                text.push_str(&seg.to_str_lossy().unwrap_or_default());
            }
        }
        Ok(text.trim().to_string())
    }
}

/// Speech probability per 32 ms frame, from the Silero detector (see segmenter::SpeechScorer).
pub fn speech_scorer(model: &Path) -> Result<crate::segmenter::SpeechScorer> {
    use whisper_rs::{WhisperVadContext, WhisperVadContextParams};
    let path = model.to_str().context("Model path is not valid UTF-8")?;
    let mut p = WhisperVadContextParams::new();
    p.set_n_threads(2);
    p.set_use_gpu(false); // tiny model; keep the GPU for the speech models
    let mut vad = WhisperVadContext::new(path, p).map_err(|e| anyhow::anyhow!("Could not load the speech detector: {e:?}"))?;
    Ok(Box::new(move |audio: &[f32]| {
        vad.detect_speech(audio).ok()?;
        Some(vad.probabilities().to_vec())
    }))
}
