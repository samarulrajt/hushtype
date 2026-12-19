//! Put text into whatever app has focus: via the clipboard and a paste shortcut, then restore
//! the user's clipboard. Pasting is far more reliable than simulating each keystroke.

use anyhow::{Context, Result};
use enigo::{Direction, Enigo, Key, Keyboard, Settings};
use std::time::Duration;

pub fn insert(text: &str) -> Result<()> {
    if text.is_empty() {
        return Ok(());
    }
    let mut clip = arboard::Clipboard::new().context("Clipboard unavailable")?;
    let previous = clip.get_text().ok();
    clip.set_text(text.to_string()).context("Could not write to the clipboard")?;
    std::thread::sleep(Duration::from_millis(30));

    let mut kb = Enigo::new(&Settings::default()).context("Keyboard control unavailable")?;
    #[cfg(target_os = "macos")]
    let (modifier, v) = (Key::Meta, Key::Unicode('v'));
    #[cfg(target_os = "windows")]
    let (modifier, v) = (Key::Control, Key::V);
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let (modifier, v) = (Key::Control, Key::Unicode('v'));
    kb.key(modifier, Direction::Press)?;
    let r = kb.key(v, Direction::Click);
    kb.key(modifier, Direction::Release)?;
    r?;

    // Give the target app time to read the clipboard before restoring it.
    std::thread::sleep(Duration::from_millis(250));
    if let Some(prev) = previous {
        let _ = clip.set_text(prev);
    }
    Ok(())
}
