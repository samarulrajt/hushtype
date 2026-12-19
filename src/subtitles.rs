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

/// Start the translator thread (using the app's one shared translator): English lines in,
/// lines in `lang` out. Each job is (final, text): every final line is translated, in order;
/// of the drafts only the newest, and only when no final line is waiting, so drafts never delay
/// the real lines.
fn start_translator(lang: &str, spoken_style: bool, send: &impl Fn(SubMsg)) -> Result<(mpsc::Sender<(bool, String)>, mpsc::Receiver<(bool, String)>), String> {
    crate::bridge::ensure_translator(|s| send(SubMsg::Status(s.to_string())))?;
    let (job_tx, job_rx) = mpsc::channel::<(bool, String)>();
    let (out_tx, out_rx) = mpsc::channel::<(bool, String)>();
    let lang = lang.to_string();
    std::thread::spawn(move || {
        while let Ok(first) = job_rx.recv() {
            let mut jobs = vec![first];
            while let Ok(more) = job_rx.try_recv() {
                jobs.push(more);
            }
            let finals: Vec<String> = jobs.iter().filter(|j| j.0).map(|j| j.1.clone()).collect();
            // Far behind: only the last few final lines are worth showing.
            let skip = finals.len().saturating_sub(2);
            let mut todo: Vec<(bool, String)> = finals.into_iter().skip(skip).map(|t| (true, t)).collect();
            if let Some(last) = jobs.last().filter(|j| !j.0) {
                if todo.is_empty() {
                    todo.push(last.clone());
                }
            }
            for (is_final, line) in todo {
                if let Some(t) = crate::bridge::translate_line(&line, &lang, spoken_style) {
                    if (!t.is_empty() || is_final) && out_tx.send((is_final, t)).is_err() {
                        return;
                    }
                }
            }
        }
    });
    Ok((job_tx, out_rx))
}

/// Seconds of sound playing while we hear pure silence before we call it blocked (DRM).
const BLOCKED_AFTER_SECS: f32 = 8.0;

/// Runs until `stop` is set. Must run on its own thread.
/// `language` is what the subtitles are shown in: "en", "original", or a translate::LANGUAGES code.
/// `spoken`: everyday spoken style for translations (None: the app's setting).
pub fn run(model_id: String, draft_id: String, language: String, spoken: Option<bool>, stop: Arc<AtomicBool>, send: impl Fn(SubMsg)) {
    let accurate = match load(&model_id, "subtitle", &send) {
        Ok(e) => e,
        Err(e) => return send(SubMsg::Error(e)),
    };
    let translated = translate::language_name(&language).is_some();
    let translator = if translated {
        let spoken = spoken.unwrap_or_else(|| config::Config::load().map(|c| c.subtitle_spoken).unwrap_or(true));
        match start_translator(&language, spoken, &send) {
            Ok(t) => Some(t),
            Err(e) => return send(SubMsg::Error(e)),
        }
    } else {
        None
    };
    // Drafts: what is being said, a moment after it's said (translated too, when translating).
    let fast = if draft_id.is_empty() { None } else { load(&draft_id, "fast draft", &send).ok() };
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
            while let Ok((is_final, t)) = done.try_recv() {
                send(if is_final { SubMsg::Line(t) } else { SubMsg::Draft(t) });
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
                    if o.text.is_empty() {
                        send(SubMsg::Line(String::new()));
                    } else {
                        let _ = jobs.send((true, o.text));
                    }
                }
                (Some((jobs, _)), Kind::Draft) => {
                    let _ = jobs.send((false, o.text));
                }
                (_, Kind::Final) => send(SubMsg::Line(o.text)),
                (_, Kind::Draft) => send(SubMsg::Draft(o.text)),
            }
        }
    }
}
