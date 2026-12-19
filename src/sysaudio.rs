//! What the computer is playing (a movie, a video, a call), as 16 kHz mono for live subtitles.
//! macOS: ScreenCaptureKit (asks for "Screen & System Audio Recording" the first time).
//! Windows: WASAPI loopback of the default speakers.

use anyhow::Result;
use std::sync::Arc;
use std::sync::atomic::AtomicU32;

#[cfg(target_os = "macos")]
pub use mac::SystemAudio;

#[cfg(windows)]
pub struct SystemAudio(hushtype::audio::Recorder);

#[cfg(windows)]
impl SystemAudio {
    pub fn start(level: Arc<AtomicU32>) -> Result<Self> {
        Ok(Self(hushtype::audio::Recorder::loopback(level)?))
    }
    pub fn take(&self) -> Vec<f32> {
        self.0.take()
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
pub struct SystemAudio;

#[cfg(not(any(windows, target_os = "macos")))]
impl SystemAudio {
    pub fn start(_level: Arc<AtomicU32>) -> Result<Self> {
        anyhow::bail!("Live subtitles aren't available on this system yet")
    }
    pub fn take(&self) -> Vec<f32> {
        Vec::new()
    }
}

/// Open the macOS pane where the user allows system audio capture.
pub fn open_permission_settings() {
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("open")
        .arg("x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture")
        .spawn();
}

#[cfg(target_os = "macos")]
mod mac {
    use super::*;
    use screencapturekit::prelude::*;
    use std::sync::Mutex;
    use std::sync::atomic::Ordering;

    pub struct SystemAudio {
        stream: SCStream,
        buf: Arc<Mutex<Vec<f32>>>,
    }

    struct Sink {
        buf: Arc<Mutex<Vec<f32>>>,
        level: Arc<AtomicU32>,
    }

    impl SCStreamOutputTrait for Sink {
        fn did_output_sample_buffer(&self, sample: CMSampleBuffer, of_type: SCStreamOutputType) {
            if !matches!(of_type, SCStreamOutputType::Audio) {
                return;
            }
            let Ok(list) = sample.audio_buffer_list() else { return };
            // Mono, 32-bit float, 16 kHz as configured below; take the first channel buffer.
            let Some(b) = list.get(0) else { return };
            let bytes = b.data();
            let samples: Vec<f32> = bytes.chunks_exact(4).map(|c| f32::from_ne_bytes([c[0], c[1], c[2], c[3]])).collect();
            if samples.is_empty() {
                return;
            }
            self.level.store(hushtype::audio::rms(&samples).to_bits(), Ordering::Relaxed);
            if let Ok(mut buf) = self.buf.lock() {
                buf.extend_from_slice(&samples);
                // Never hold more than a minute if nobody is reading.
                let max = hushtype::audio::TARGET_RATE as usize * 60;
                if buf.len() > max {
                    let extra = buf.len() - max;
                    buf.drain(..extra);
                }
            }
        }
    }

    impl SystemAudio {
        pub fn start(level: Arc<AtomicU32>) -> Result<Self> {
            let content = SCShareableContent::get().map_err(|e| {
                anyhow::anyhow!(
                    "Hushtype needs permission to hear your computer's sound. Turn on Hushtype in \
                     System Settings → Privacy & Security → Screen & System Audio Recording, then start subtitles again. ({e})"
                )
            })?;
            let display = content.displays().into_iter().next().ok_or_else(|| anyhow::anyhow!("No display found"))?;
            let filter = SCContentFilter::create().with_display(&display).with_excluding_windows(&[]).build()?;
            // Audio only: keep the (required) video side as small and slow as possible.
            let config = SCStreamConfiguration::new()
                .with_width(2)
                .with_height(2)
                .with_minimum_frame_interval(&CMTime::new(1, 1))
                .with_captures_audio(true)
                .with_excludes_current_process_audio(true)
                .with_sample_rate(hushtype::audio::TARGET_RATE as i32)
                .with_channel_count(1);
            let buf = Arc::new(Mutex::new(Vec::new()));
            let mut stream = SCStream::new(&filter, &config)?;
            stream.add_output_handler(Sink { buf: buf.clone(), level }, SCStreamOutputType::Audio)?;
            stream.start_capture()?;
            Ok(Self { stream, buf })
        }

        /// Audio captured since the last call (16 kHz mono).
        pub fn take(&self) -> Vec<f32> {
            std::mem::take(&mut *self.buf.lock().unwrap())
        }
    }

    impl Drop for SystemAudio {
        fn drop(&mut self) {
            let _ = self.stream.stop_capture();
        }
    }
}
