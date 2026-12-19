//! Microphone capture, converted to the 16 kHz mono f32 the speech model expects.

use anyhow::{Context, Result, anyhow};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

pub const TARGET_RATE: u32 = 16_000;

/// Name of the default microphone, for display.
pub fn input_device_name() -> Option<String> {
    let device = cpal::default_host().default_input_device()?;
    device.description().ok().map(|d| d.name().to_string())
}

/// Records from the default input device while alive. Must stay on the thread that created it.
pub struct Recorder {
    stream: cpal::Stream,
    buf: Arc<Mutex<Vec<f32>>>,
    rate: u32,
}

impl Recorder {
    /// Start recording. `level` receives the live input level (RMS, as f32 bits) for the on-screen meter.
    pub fn start(level: Arc<AtomicU32>) -> Result<Self> {
        let host = cpal::default_host();
        let device = host.default_input_device().context("No microphone found")?;
        let config = device.default_input_config().context("Microphone has no usable format")?;
        Self::start_on(&device, config, level)
    }

    /// Record whatever the speakers are playing, for live subtitles. Audio only, no screen.
    /// Windows: WASAPI loopback. macOS 14.6+: Core Audio process tap ("System Audio Recording Only").
    #[cfg(any(windows, target_os = "macos"))]
    pub fn loopback(level: Arc<AtomicU32>) -> Result<Self> {
        let host = cpal::default_host();
        let device = host.default_output_device().context("No speakers or headphones found")?;
        let config = device.default_output_config().context("Speakers have no usable format")?;
        Self::start_on(&device, config, level)
    }

    fn start_on(device: &cpal::Device, config: cpal::SupportedStreamConfig, level: Arc<AtomicU32>) -> Result<Self> {
        let device = device.clone();
        let rate = config.sample_rate();
        let channels = config.channels() as usize;
        let buf = Arc::new(Mutex::new(Vec::<f32>::with_capacity(rate as usize * 30)));
        let stream = match config.sample_format() {
            SampleFormat::F32 => build::<f32>(&device, config.into(), channels, buf.clone(), level.clone())?,
            SampleFormat::I16 => build::<i16>(&device, config.into(), channels, buf.clone(), level.clone())?,
            SampleFormat::I32 => build::<i32>(&device, config.into(), channels, buf.clone(), level.clone())?,
            SampleFormat::U16 => build::<u16>(&device, config.into(), channels, buf.clone(), level.clone())?,
            SampleFormat::I8 => build::<i8>(&device, config.into(), channels, buf.clone(), level.clone())?,
            f => return Err(anyhow!("Unsupported audio format {f}")),
        };
        stream.play().context("Could not start recording")?;
        Ok(Self { stream, buf, rate })
    }

    /// What has been recorded since the last call, as 16 kHz mono. Keeps recording.
    pub fn take(&self) -> Vec<f32> {
        let samples = std::mem::take(&mut *self.buf.lock().unwrap());
        resample(&samples, self.rate, TARGET_RATE)
    }

    /// Stop recording and return 16 kHz mono samples.
    pub fn finish(self) -> Vec<f32> {
        drop(self.stream);
        let samples = std::mem::take(&mut *self.buf.lock().unwrap());
        resample(&samples, self.rate, TARGET_RATE)
    }
}

fn build<T>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    channels: usize,
    buf: Arc<Mutex<Vec<f32>>>,
    level: Arc<AtomicU32>,
) -> Result<cpal::Stream>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    let stream = device.build_input_stream::<T, _, _>(
        config,
        move |data: &[T], _| {
            if let Ok(mut b) = buf.lock() {
                let start = b.len();
                for frame in data.chunks(channels.max(1)) {
                    let sum: f32 = frame.iter().map(|s| s.to_sample::<f32>()).sum();
                    b.push(sum / frame.len() as f32);
                }
                level.store(rms(&b[start..]).to_bits(), Ordering::Relaxed);
            }
        },
        |e| eprintln!("microphone error: {e}"),
        None,
    )?;
    Ok(stream)
}

/// Resample mono audio. Downsampling averages over each output step (a box low-pass filter),
/// which is adequate for speech; upsampling interpolates linearly.
pub fn resample(input: &[f32], from: u32, to: u32) -> Vec<f32> {
    if from == to || input.is_empty() {
        return input.to_vec();
    }
    let ratio = from as f64 / to as f64;
    let out_len = ((input.len() as f64) / ratio).floor() as usize;
    let mut out = Vec::with_capacity(out_len);
    for i in 0..out_len {
        let start = i as f64 * ratio;
        if ratio > 1.0 {
            let a = start.floor() as usize;
            let b = (((i + 1) as f64 * ratio).ceil() as usize).min(input.len()).max(a + 1);
            let slice = &input[a..b];
            out.push(slice.iter().sum::<f32>() / slice.len() as f32);
        } else {
            let a = start.floor() as usize;
            let t = (start - a as f64) as f32;
            let x0 = input[a];
            let x1 = *input.get(a + 1).unwrap_or(&x0);
            out.push(x0 + (x1 - x0) * t);
        }
    }
    out
}

/// Root-mean-square level, used to skip silent recordings.
pub fn rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    (samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32).sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resample_lengths() {
        let x = vec![0.5f32; 48_000];
        let y = resample(&x, 48_000, 16_000);
        assert_eq!(y.len(), 16_000);
        assert!((y[100] - 0.5).abs() < 1e-6);
        let y = resample(&x[..8000], 8_000, 16_000);
        assert_eq!(y.len(), 16_000);
        let y = resample(&vec![0.1; 44_100], 44_100, 16_000);
        assert_eq!(y.len(), 16_000);
    }

    #[test]
    fn rms_of_silence_and_tone() {
        assert_eq!(rms(&[0.0; 100]), 0.0);
        let tone: Vec<f32> = (0..16000).map(|i| (i as f32 * 0.1).sin() * 0.5).collect();
        assert!((rms(&tone) - 0.3535).abs() < 0.01);
    }
}
