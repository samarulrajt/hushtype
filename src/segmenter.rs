//! Cuts a continuous 16 kHz audio stream (a movie, a video call) into phrase-sized chunks
//! for live subtitles: at a pause when there is one, otherwise at the quietest moment
//! before MAX_SECS, so words are rarely split.

use crate::audio::{TARGET_RATE, rms};

const FRAME: usize = TARGET_RATE as usize / 50; // 20 ms
const MIN_SECS: f32 = 1.0;
const MAX_SECS: f32 = 4.0;
/// How long the sound must stay low to count as a pause.
const PAUSE_SECS: f32 = 0.25;
/// Below this the stream is silent (nothing playing).
const SILENCE: f32 = 0.004;

/// Speech probability (0..1) for each VAD_FRAME of the given audio.
pub type SpeechScorer = Box<dyn FnMut(&[f32]) -> Option<Vec<f32>> + Send>;

/// Samples per speech-detector frame (Silero: 32 ms at 16 kHz).
pub const VAD_FRAME: usize = 512;

#[derive(Default)]
pub struct Segmenter {
    pending: Vec<f32>,
    /// Stream position (in samples) of pending[0].
    offset: u64,
    /// With a speech detector, phrases are cut by speech/no-speech instead of loudness,
    /// so music and effects don't count as talking.
    speech: Option<SpeechScorer>,
}

/// A phrase cut from the stream; `start` is its position in samples since the stream began.
pub struct Chunk {
    pub start: u64,
    pub audio: Vec<f32>,
}

impl Chunk {
    pub fn start_secs(&self) -> f32 {
        self.start as f32 / TARGET_RATE as f32
    }
    pub fn end_secs(&self) -> f32 {
        (self.start + self.audio.len() as u64) as f32 / TARGET_RATE as f32
    }
}

impl Segmenter {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_speech_detector(scorer: SpeechScorer) -> Self {
        Self { speech: Some(scorer), ..Self::default() }
    }

    /// Keep the detector, forget the audio (catching up after falling behind).
    pub fn clear(&mut self) {
        self.offset += self.pending.len() as u64;
        self.pending.clear();
    }

    /// Seconds of audio waiting to be cut.
    pub fn pending_secs(&self) -> f32 {
        self.pending.len() as f32 / TARGET_RATE as f32
    }

    /// The phrase still being spoken (not yet cut).
    pub fn pending(&self) -> &[f32] {
        &self.pending
    }

    pub fn pending_start_secs(&self) -> f32 {
        self.offset as f32 / TARGET_RATE as f32
    }

    /// Add audio; returns any chunks that are ready, oldest first.
    pub fn push(&mut self, samples: &[f32]) -> Vec<Chunk> {
        self.pending.extend_from_slice(samples);
        let mut out = Vec::new();
        loop {
            let before = self.offset;
            let Some(audio) = self.cut() else { break };
            if rms(&audio) >= SILENCE {
                out.push(Chunk { start: before, audio });
            }
        }
        out
    }

    fn cut(&mut self) -> Option<Vec<f32>> {
        if self.speech.is_some() {
            if let Some(r) = self.cut_by_speech() {
                return r;
            }
        }
        self.cut_by_level()
    }

    /// Drop the first `n` samples of pending.
    fn skip(&mut self, n: usize) {
        let n = n.min(self.pending.len());
        self.pending.drain(..n);
        self.offset += n as u64;
    }

    fn take_front(&mut self, n: usize) -> Vec<f32> {
        let rest = self.pending.split_off(n.min(self.pending.len()));
        self.offset += (self.pending.len()) as u64;
        std::mem::replace(&mut self.pending, rest)
    }

    /// Returns None when the detector failed (fall back to loudness), else the decision.
    fn cut_by_speech(&mut self) -> Option<Option<Vec<f32>>> {
        let rate = TARGET_RATE as usize;
        let len = self.pending.len();
        if len < (MIN_SECS * rate as f32) as usize {
            return Some(None);
        }
        let probs = (self.speech.as_mut()?)(&self.pending)?;
        if probs.is_empty() {
            return None;
        }
        let is_speech: Vec<bool> = probs.iter().map(|p| *p >= 0.5).collect();
        let pad = rate / 8; // keep 125 ms around speech
        let Some(first) = is_speech.iter().position(|s| *s) else {
            // No one is talking: keep only a short tail for context.
            self.skip(len.saturating_sub(pad * 2));
            return Some(None);
        };
        // Trim music/effects before the first word.
        let lead = (first * VAD_FRAME).saturating_sub(pad);
        if lead > pad {
            self.skip(lead);
            return Some(None); // re-evaluate next time with fresh probabilities
        }
        let last = is_speech.iter().rposition(|s| *s).unwrap_or(first);
        let trailing = (is_speech.len() - 1 - last) * VAD_FRAME;
        if trailing as f32 >= PAUSE_SECS * rate as f32 {
            let end = ((last + 1) * VAD_FRAME + pad).min(len);
            return Some(Some(self.take_front(end)));
        }
        if len as f32 >= MAX_SECS * rate as f32 {
            // Still talking: cut at the least speech-like frame in the last third.
            let max_f = probs.len();
            let from = max_f * 2 / 3;
            let at = (from..max_f).min_by(|&a, &b| probs[a].total_cmp(&probs[b])).unwrap_or(max_f - 1);
            return Some(Some(self.take_front(((at + 1) * VAD_FRAME).min(len))));
        }
        Some(None)
    }

    fn cut_by_level(&mut self) -> Option<Vec<f32>> {
        let rate = TARGET_RATE as f32;
        let len = self.pending.len();
        let min = (MIN_SECS * rate) as usize;
        let max = (MAX_SECS * rate) as usize;
        let pause = (PAUSE_SECS * rate) as usize;

        // Long silence with nothing said: drop it so it doesn't pile up.
        if len >= min && rms(&self.pending) < SILENCE {
            let keep = pause.min(len);
            self.pending.drain(..len - keep);
            self.offset += (len - keep) as u64;
            return None;
        }
        if len >= min {
            let tail = &self.pending[len - pause..];
            let speech = rms(&self.pending[..len - pause]);
            if rms(tail) < (speech * 0.35).max(SILENCE) {
                self.offset += len as u64;
                return Some(std::mem::take(&mut self.pending));
            }
        }
        if len >= max {
            // Cut at the quietest 20 ms frame in the last third.
            let from = max * 2 / 3;
            let at = (from / FRAME..max / FRAME)
                .min_by(|&a, &b| {
                    let ra = rms(&self.pending[a * FRAME..(a + 1) * FRAME]);
                    let rb = rms(&self.pending[b * FRAME..(b + 1) * FRAME]);
                    ra.total_cmp(&rb)
                })
                .map(|f| (f + 1) * FRAME)
                .unwrap_or(max);
            let rest = self.pending.split_off(at);
            self.offset += at as u64;
            return Some(std::mem::replace(&mut self.pending, rest));
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(secs: f32, amp: f32) -> Vec<f32> {
        let n = (secs * TARGET_RATE as f32) as usize;
        (0..n).map(|i| amp * (i as f32 * 0.07).sin()).collect()
    }

    #[test]
    fn cuts_at_pause() {
        let mut s = Segmenter::new();
        let mut audio = tone(2.0, 0.3);
        audio.extend(tone(0.5, 0.0));
        let chunks = s.push(&audio);
        assert_eq!(chunks.len(), 1);
        assert!(chunks[0].audio.len() >= 2 * TARGET_RATE as usize);
        assert_eq!(chunks[0].start, 0);
    }

    #[test]
    fn long_speech_is_cut_by_max() {
        let mut s = Segmenter::new();
        let chunks = s.push(&tone(13.0, 0.3));
        assert_eq!(chunks.len(), 3);
        assert!(chunks.iter().all(|c| c.audio.len() <= 4 * TARGET_RATE as usize));
        assert_eq!(chunks[1].start, chunks[0].audio.len() as u64);
        assert!(s.pending_secs() < 4.0);
    }

    /// Pretend detector: "speech" wherever the tone is loud (amp 0.3), not for quieter music (0.1).
    fn fake_vad() -> SpeechScorer {
        Box::new(|a: &[f32]| Some(a.chunks(VAD_FRAME).map(|f| if rms(f) > 0.15 { 0.9 } else { 0.1 }).collect()))
    }

    #[test]
    fn speech_detector_ignores_music_and_trims() {
        let mut s = Segmenter::with_speech_detector(fake_vad());
        let mut audio = tone(3.0, 0.1); // loud-ish music, no speech
        audio.extend(tone(2.0, 0.3)); // speech
        audio.extend(tone(1.0, 0.1)); // music again
        let mut chunks = Vec::new();
        for piece in audio.chunks(3200) {
            chunks.extend(s.push(piece));
        }
        assert_eq!(chunks.len(), 1, "one phrase");
        let c = &chunks[0];
        assert!(c.start_secs() > 2.5 && c.start_secs() < 3.0, "starts at the speech: {}", c.start_secs());
        assert!(c.end_secs() < 5.4, "ends soon after the speech: {}", c.end_secs());
    }

    #[test]
    fn silence_is_dropped() {
        let mut s = Segmenter::new();
        assert!(s.push(&tone(10.0, 0.0)).is_empty());
        assert!(s.pending_secs() < 1.0);
    }

    #[test]
    fn music_bed_with_quieter_gap_still_cuts() {
        // Loud dialogue over quiet music, then only the music.
        let mut s = Segmenter::new();
        let mut audio = tone(2.5, 0.3);
        audio.extend(tone(0.6, 0.05));
        assert_eq!(s.push(&audio).len(), 1);
    }
}
