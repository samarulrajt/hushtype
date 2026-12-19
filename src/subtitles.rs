//! Live subtitles: listen to what the computer plays, cut it into phrases, and show each phrase
//! in a floating strip over the video, in the viewer's language:
//! - English: Whisper's built-in translation.
//! - As spoken: Whisper writes down what is said, in its own language.
//! - Any other language: Whisper translates into English, then the offline translator
//!   (translate.rs) turns that into the chosen language, on its own thread.

use crate::sysaudio::SystemAudio;
use hushtype::{config, engine::Engine, live::{Kind, Live}, models, translate};
use std::sync::{Arc, mpsc};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::Duration;

#[derive(Debug)]
pub enum SubMsg {
    /// A finished subtitle line (replaces the draft). Empty: clear the draft.
    Line(String),
    /// What is being said right now, from the fast model; replaced by the next Line.
    Draft(String),
    /// Progress or information for the status chip.
    Status(String),
    /// Subtitles stopped because of this problem.
    Error(String),
    /// Close the subtitle strip (sent a while after an error, so the message can be read).
    Close,
}

/// If we fall this far behind (slow computer), skip ahead to stay in sync with the video.
const MAX_BACKLOG_SECS: f32 = 10.0;

/// Download (once) and load a model, reporting progress.
fn load(model_id: &str, what: &str, send: &impl Fn(SubMsg)) -> Result<Engine, String> {
    let m = models::find(model_id).ok_or_else(|| format!("Unknown subtitle model \"{model_id}\""))?;
    let path = fetch(m, what, send)?;
    send(SubMsg::Status(format!("Loading the {what} model…")));
    Engine::load(&path).map_err(|e| format!("{e:#}"))
}

/// Download a model file once, reporting progress.
fn fetch(m: &models::Model, what: &str, send: &impl Fn(SubMsg)) -> Result<std::path::PathBuf, String> {
    let dir = config::models_dir().map_err(|e| format!("{e:#}"))?;
    let mut last = u64::MAX;
    models::ensure(&dir, m, |done, total| {
        let pct = if total > 0 { done * 100 / total } else { 0 };
        if pct != last {
            last = pct;
            send(SubMsg::Status(format!("Downloading the {what} model… {pct}% of {} MB (one time)", m.size_mb)));
        }
    })
    .map_err(|e| format!("{e:#}"))
}

/// Start the translator thread: English lines in, lines in `lang` out.
fn start_translator(lang: &str, send: &impl Fn(SubMsg)) -> Result<(mpsc::Sender<String>, mpsc::Receiver<String>), String> {
    let weights = fetch(&translate::MODEL, "translation", send)?;
    let vocab = fetch(&translate::TOKENIZER, "translation vocabulary", send)?;
    send(SubMsg::Status("Loading the translation model…".into()));
    let mut tr = translate::Translator::load(&weights, &vocab).map_err(|e| format!("Could not load the translator: {e:#}"))?;
    let (job_tx, job_rx) = mpsc::channel::<String>();
    let (out_tx, out_rx) = mpsc::channel::<String>();
    let lang = lang.to_string();
    let spoken_style = config::Config::load().map(|c| c.subtitle_spoken).unwrap_or(true);
    std::thread::spawn(move || {
        while let Ok(mut line) = job_rx.recv() {
            // Behind (lines arrive faster than we translate): keep only the newest.
            while let Ok(newer) = job_rx.try_recv() {
                line = newer;
            }
            match tr.translate(&line, &lang) {
                Ok(t) if !t.is_empty() => {
                    let t = if spoken_style { hushtype::spoken::spoken(&lang, &t) } else { t };
                    if out_tx.send(t).is_err() {
                        return;
                    }
                }
                Ok(_) => {}
                Err(e) => eprintln!("translate: {e:#}"),
            }
        }
    });
    Ok((job_tx, out_rx))
}

/// Seconds of sound playing while we hear pure silence before we call it blocked (DRM).
const BLOCKED_AFTER_SECS: f32 = 8.0;

/// Runs until `stop` is set. Must run on its own thread.
/// `language` is what the subtitles are shown in: "en", "original", or a translate::LANGUAGES code.
pub fn run(model_id: String, draft_id: String, language: String, stop: Arc<AtomicBool>, send: impl Fn(SubMsg)) {
    let accurate = match load(&model_id, "subtitle", &send) {
        Ok(e) => e,
        Err(e) => return send(SubMsg::Error(e)),
    };
    let translated = translate::language_name(&language).is_some();
    let translator = if translated {
        match start_translator(&language, &send) {
            Ok(t) => Some(t),
            Err(e) => return send(SubMsg::Error(e)),
        }
    } else {
        None
    };
    // Drafts are English, which would flash before each translated line: only when not translating.
    let fast = if draft_id.is_empty() || translated { None } else { load(&draft_id, "fast draft", &send).ok() };
    if stop.load(Ordering::Relaxed) {
        return;
    }
    let capture = match SystemAudio::start(Arc::new(AtomicU32::new(0))) {
        Ok(c) => c,
        Err(e) => return send(SubMsg::Error(format!("{e:#}"))),
    };
    let shown_in = match language.as_str() {
        "original" => "as spoken",
        l => translate::language_name(l).unwrap_or("English"),
    };
    send(SubMsg::Status(format!("Subtitles on · {shown_in} · play a video")));

    let rate = hushtype::audio::TARGET_RATE as f32;
    let speech = config::models_dir()
        .and_then(|d| models::ensure(&d, &models::SPEECH_DETECTOR, |_, _| {}))
        .and_then(|p| hushtype::engine::speech_scorer(&p))
        .map_err(|e| eprintln!("speech detector unavailable, using loudness: {e:#}"))
        .ok();
    let mut live = Live::new(accurate, fast, speech, None);
    if language == "original" {
        live = live.as_spoken();
    }
    let mut blocked_for = 0f32;
    let mut warned = false;
    // Once we've heard real sound, later silence is a pause, not copy protection.
    let mut heard_sound = false;
    while !stop.load(Ordering::Relaxed) {
        std::thread::sleep(Duration::from_millis(200));
        if let Some((_, done)) = &translator {
            while let Ok(t) = done.try_recv() {
                send(SubMsg::Line(t));
            }
        }
        let mut audio = capture.take();
        let got = audio.len() as f32 / rate;

        // Sound is playing but we get exact digital silence: the app blocks capture (DRM).
        let silent = audio.iter().all(|s| *s == 0.0);
        if !silent && got > 0.0 {
            heard_sound = true;
        }
        if silent && !heard_sound && crate::sysaudio::output_active() == Some(true) {
            blocked_for += got.max(0.2);
            if blocked_for >= BLOCKED_AFTER_SECS && !warned {
                warned = true;
                send(SubMsg::Status(
                    "Can't hear this video: its sound is copy-protected. Subtitles work with YouTube, local videos and most sites.".into(),
                ));
            }
        } else if !silent {
            blocked_for = 0.0;
            warned = false;
        }

        if got + live.pending_secs() > MAX_BACKLOG_SECS {
            // Far behind (slow computer): skip to the most recent few seconds.
            let keep = rate as usize * 4;
            if audio.len() > keep {
                audio.drain(..audio.len() - keep);
            }
            live.reset();
        }
        // Keeping up if this tick brought no more than ~2 ticks' worth of audio.
        let spare = got <= 0.45;
        for o in live.feed(&audio, spare) {
            if stop.load(Ordering::Relaxed) {
                return;
            }
            match (&translator, o.kind) {
                (Some((jobs, _)), Kind::Final) => {
                    if !o.text.is_empty() {
                        let _ = jobs.send(o.text);
                    }
                }
                (_, Kind::Final) => send(SubMsg::Line(o.text)),
                (_, Kind::Draft) => send(SubMsg::Draft(o.text)),
            }
        }
    }
}
