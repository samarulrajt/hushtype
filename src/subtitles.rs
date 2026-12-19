//! Live subtitles: listen to what the computer plays, cut it into phrases, and show each phrase
//! in English (Whisper's built-in translation) in a floating strip over the video.

use crate::sysaudio::SystemAudio;
use hushtype::{config, engine::Engine, models, segmenter::Segmenter, text};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::Duration;

#[derive(Debug)]
pub enum SubMsg {
    /// A finished subtitle line.
    Line(String),
    /// Progress or information for the status chip.
    Status(String),
    /// Subtitles stopped because of this problem.
    Error(String),
    /// Close the subtitle strip (sent a while after an error, so the message can be read).
    Close,
}

/// If we fall this far behind (slow computer), skip ahead to stay in sync with the video.
const MAX_BACKLOG_SECS: f32 = 10.0;

/// Runs until `stop` is set. Must run on its own thread.
pub fn run(model_id: String, stop: Arc<AtomicBool>, send: impl Fn(SubMsg)) {
    let Some(m) = models::find(&model_id) else {
        send(SubMsg::Error(format!("Unknown subtitle model \"{model_id}\"")));
        return;
    };
    let dir = match config::models_dir() {
        Ok(d) => d,
        Err(e) => return send(SubMsg::Error(format!("{e:#}"))),
    };
    let mut last = u64::MAX;
    let path = models::ensure(&dir, m, |done, total| {
        let pct = if total > 0 { done * 100 / total } else { 0 };
        if pct != last {
            last = pct;
            send(SubMsg::Status(format!("Downloading the subtitle model… {pct}% of {} MB (one time)", m.size_mb)));
        }
    });
    let path = match path {
        Ok(p) => p,
        Err(e) => return send(SubMsg::Error(format!("{e:#}"))),
    };
    if stop.load(Ordering::Relaxed) {
        return;
    }
    send(SubMsg::Status("Loading the subtitle model…".into()));
    let engine = match Engine::load(&path) {
        Ok(e) => e,
        Err(e) => return send(SubMsg::Error(format!("{e:#}"))),
    };
    let capture = match SystemAudio::start(Arc::new(AtomicU32::new(0))) {
        Ok(c) => c,
        Err(e) => return send(SubMsg::Error(format!("{e:#}"))),
    };
    send(SubMsg::Status("Subtitles on · play a video".into()));

    let mut seg = Segmenter::new();
    while !stop.load(Ordering::Relaxed) {
        std::thread::sleep(Duration::from_millis(200));
        let mut audio = capture.take();
        let backlog = audio.len() as f32 / hushtype::audio::TARGET_RATE as f32 + seg.pending_secs();
        if backlog > MAX_BACKLOG_SECS {
            // Keep only the most recent few seconds.
            let keep = hushtype::audio::TARGET_RATE as usize * 4;
            if audio.len() > keep {
                audio.drain(..audio.len() - keep);
            }
            seg = Segmenter::new();
        }
        for chunk in seg.push(&audio) {
            if stop.load(Ordering::Relaxed) {
                return;
            }
            match engine.translate(&chunk, None) {
                Ok(raw) => {
                    let out = text::finish(&raw, &[]);
                    if !is_noise(&out) {
                        send(SubMsg::Line(out));
                    }
                }
                Err(e) => send(SubMsg::Status(format!("Missed a line: {e:#}"))),
            }
        }
    }
}

/// Lines Whisper produces for music, effects or silence rather than speech.
fn is_noise(s: &str) -> bool {
    let letters = s.chars().filter(|c| c.is_alphanumeric()).count();
    letters < 2 || text::is_silence_hallucination(s) || {
        let t = s.to_lowercase();
        ["subtitles by", "subscribe", "amara.org", "thanks for watching"].iter().any(|p| t.contains(p))
    }
}
