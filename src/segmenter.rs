//! Cuts a continuous 16 kHz audio stream (a movie, a video call) into phrase-sized chunks
//! for live subtitles: at a pause when there is one, otherwise at the quietest moment
//! before MAX_SECS, so words are rarely split.

use crate::audio::{TARGET_RATE, rms};

const FRAME: usize = TARGET_RATE as usize / 50; // 20 ms
const MIN_SECS: f32 = 1.2;
const MAX_SECS: f32 = 6.0;
/// How long the sound must stay low to count as a pause.
const PAUSE_SECS: f32 = 0.35;
/// Below this the stream is silent (nothing playing).
const SILENCE: f32 = 0.004;

#[derive(Default)]
pub struct Segmenter {
    pending: Vec<f32>,
}

impl Segmenter {
    pub fn new() -> Self {
        Self::default()
    }

    /// Seconds of audio waiting to be cut.
    pub fn pending_secs(&self) -> f32 {
        self.pending.len() as f32 / TARGET_RATE as f32
    }

    /// Add audio; returns any chunks that are ready, oldest first.
    pub fn push(&mut self, samples: &[f32]) -> Vec<Vec<f32>> {
        self.pending.extend_from_slice(samples);
        let mut out = Vec::new();
        while let Some(chunk) = self.cut() {
            if rms(&chunk) >= SILENCE {
                out.push(chunk);
            }
        }
        out
    }

    fn cut(&mut self) -> Option<Vec<f32>> {
        let rate = TARGET_RATE as f32;
        let len = self.pending.len();
        let min = (MIN_SECS * rate) as usize;
        let max = (MAX_SECS * rate) as usize;
        let pause = (PAUSE_SECS * rate) as usize;

        // Long silence with nothing said: drop it so it doesn't pile up.
        if len >= min && rms(&self.pending) < SILENCE {
            let keep = pause.min(len);
            self.pending.drain(..len - keep);
            return None;
        }
        if len >= min {
            let tail = &self.pending[len - pause..];
            let speech = rms(&self.pending[..len - pause]);
            if rms(tail) < (speech * 0.35).max(SILENCE) {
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
        assert!(chunks[0].len() >= 2 * TARGET_RATE as usize);
    }

    #[test]
    fn long_speech_is_cut_by_max() {
        let mut s = Segmenter::new();
        let chunks = s.push(&tone(13.0, 0.3));
        assert_eq!(chunks.len(), 2);
        assert!(chunks.iter().all(|c| c.len() <= 6 * TARGET_RATE as usize));
        assert!(s.pending_secs() < 6.0);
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
