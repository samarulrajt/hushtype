//! Speech models: which ones we offer, and downloading them on first use.

use anyhow::{Context, Result, bail};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

pub struct Model {
    pub id: &'static str,
    pub label: &'static str,
    pub file: &'static str,
    /// Approximate download size, for display.
    pub size_mb: u32,
    /// Download location when not the whisper.cpp model repository.
    pub url: Option<&'static str>,
}

/// Silero speech detector (for live subtitles): tells speech from music and effects.
pub const SPEECH_DETECTOR: Model = Model {
    id: "silero-vad",
    label: "Speech detector",
    file: "ggml-silero-v5.1.2.bin",
    size_mb: 1,
    url: Some("https://huggingface.co/ggml-org/whisper-vad/resolve/main/ggml-silero-v5.1.2.bin"),
};

const BASE_URL: &str = "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/";

pub const CATALOG: &[Model] = &[
    Model { id: "base.en", label: "Fast (English)", file: "ggml-base.en.bin", size_mb: 142, url: None },
    Model { id: "base", label: "Fast (99 languages)", file: "ggml-base.bin", size_mb: 142, url: None },
    Model { id: "small.en", label: "Accurate (English)", file: "ggml-small.en.bin", size_mb: 466, url: None },
    Model { id: "small", label: "Accurate (99 languages)", file: "ggml-small.bin", size_mb: 466, url: None },
    Model { id: "large-v3-turbo-q5", label: "Best (99 languages)", file: "ggml-large-v3-turbo-q5_0.bin", size_mb: 547, url: None },
    Model { id: "medium-q5", label: "Medium (99 languages)", file: "ggml-medium-q5_0.bin", size_mb: 539, url: None },
    Model { id: "large-v3-q5", label: "Large (99 languages)", file: "ggml-large-v3-q5_0.bin", size_mb: 1081, url: None },
];

pub fn find(id: &str) -> Option<&'static Model> {
    CATALOG.iter().find(|m| m.id == id)
}

pub fn path_for(dir: &Path, m: &Model) -> PathBuf {
    dir.join(m.file)
}

/// Download `m` into `dir` unless it is already there. `progress` gets (downloaded, total) bytes.
pub fn ensure(dir: &Path, m: &Model, mut progress: impl FnMut(u64, u64)) -> Result<PathBuf> {
    let dest = path_for(dir, m);
    if dest.exists() {
        return Ok(dest);
    }
    std::fs::create_dir_all(dir)?;
    let url = m.url.map(str::to_string).unwrap_or_else(|| format!("{BASE_URL}{}", m.file));
    let resp = ureq::get(&url).call().with_context(|| format!("Could not download the speech model from {url}"))?;
    let total: u64 = resp
        .headers()
        .get("content-length")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    let part = dest.with_extension("part");
    let mut out = std::fs::File::create(&part)?;
    let mut reader = resp.into_body().into_reader();
    let mut buf = vec![0u8; 1 << 16];
    let mut done = 0u64;
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        out.write_all(&buf[..n])?;
        done += n as u64;
        progress(done, total);
    }
    out.flush()?;
    drop(out);
    if total > 0 && done != total {
        let _ = std::fs::remove_file(&part);
        bail!("Model download was cut off ({done} of {total} bytes). Try again.");
    }
    std::fs::rename(&part, &dest)?;
    Ok(dest)
}
