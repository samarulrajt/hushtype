//! Settings stored as JSON in the user's config folder, plus model locations.

use crate::text::Replacement;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::io::{Read, Write};
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// e.g. "Ctrl+Shift+Space". See global-hotkey's accepted names.
    pub hotkey: String,
    /// "hold" = talk while the hotkey is held, "toggle" = press once to start, again to stop.
    pub mode: String,
    /// One of models::CATALOG ids.
    pub model: String,
    /// ISO language code, or "auto".
    pub language: String,
    /// Names and jargon to bias recognition toward.
    pub vocabulary: Vec<String>,
    pub replacements: Vec<Replacement>,
    /// Show the on-screen bar while listening and after inserting.
    pub show_pill: bool,
    /// Set when the user finishes the first-run setup window.
    pub setup_done: bool,
    /// Keep recent dictations (on this computer only) in the History tab.
    pub keep_history: bool,
    /// Model used for live movie subtitles (needs one that can translate; "turbo" can't).
    pub subtitle_model: String,
    /// Shortcut that turns live movie subtitles on and off.
    pub subtitles_hotkey: String,
    /// Fast model for draft text while people are still talking ("" = off).
    pub subtitle_draft_model: String,
    /// Language subtitles are shown in: "en", "original" (as spoken), or a translate::LANGUAGES code.
    pub subtitle_language: String,
    /// Translated subtitles in everyday spoken style (as with friends) instead of formal written style.
    pub subtitle_spoken: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            hotkey: "Ctrl+Shift+Space".into(),
            mode: "hold".into(),
            model: "base.en".into(),
            language: "en".into(),
            vocabulary: vec![],
            replacements: vec![],
            show_pill: true,
            setup_done: false,
            keep_history: true,
            subtitle_model: "medium-q5".into(),
            subtitle_draft_model: "base".into(),
            subtitles_hotkey: "Ctrl+Shift+S".into(),
            subtitle_language: "en".into(),
            subtitle_spoken: true,
        }
    }
}

pub fn dirs() -> Result<directories::ProjectDirs> {
    directories::ProjectDirs::from("app", "Hushtype", "Hushtype").context("Could not find the home folder")
}

pub fn config_path() -> Result<PathBuf> {
    Ok(dirs()?.config_dir().join("settings.json"))
}

pub fn models_dir() -> Result<PathBuf> {
    Ok(dirs()?.data_dir().join("models"))
}

impl Config {
    /// Load settings, writing defaults on first run so the user has a file to edit.
    pub fn load() -> Result<Self> {
        let path = config_path()?;
        if !path.exists() {
            let c = Config::default();
            c.save()?;
            return Ok(c);
        }
        let mut s = String::new();
        std::fs::File::open(&path)?.read_to_string(&mut s)?;
        serde_json::from_str(&s).with_context(|| format!("Settings file has an error: {}", path.display()))
    }

    pub fn save(&self) -> Result<()> {
        let path = config_path()?;
        std::fs::create_dir_all(path.parent().unwrap())?;
        let mut f = std::fs::File::create(&path)?;
        f.write_all(serde_json::to_string_pretty(self)?.as_bytes())?;
        Ok(())
    }

    pub fn language(&self) -> Option<&str> {
        match self.language.as_str() {
            "" | "auto" => None,
            l => Some(l),
        }
    }
}
