//! Recent dictations, kept on this computer only, so a failed paste never loses text.

use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

const KEEP: usize = 100;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Entry {
    /// Seconds since 1970 (UTC).
    pub at: u64,
    pub text: String,
    pub words: usize,
}

fn path() -> Result<PathBuf> {
    Ok(crate::config::dirs()?.data_dir().join("history.json"))
}

/// Newest first.
pub fn load() -> Vec<Entry> {
    path()
        .ok()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

pub fn add(text: &str) -> Result<()> {
    let mut all = load();
    let at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    all.insert(0, Entry { at, text: text.to_string(), words: text.split_whitespace().count() });
    all.truncate(KEEP);
    save(&all)
}

pub fn clear() -> Result<()> {
    save(&[])
}

fn save(all: &[Entry]) -> Result<()> {
    let p = path()?;
    std::fs::create_dir_all(p.parent().unwrap())?;
    std::fs::write(p, serde_json::to_string(all)?)?;
    Ok(())
}
