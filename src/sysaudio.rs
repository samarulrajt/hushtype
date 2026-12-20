//! What the computer is playing (a movie, a video, a call), as 16 kHz mono for live subtitles.
//! macOS 14.6+: Core Audio process tap (asks for "System Audio Recording Only" the first time).
//! Windows: WASAPI loopback of the default speakers.

use anyhow::Result;
use std::sync::Arc;
use std::sync::atomic::AtomicU32;

/// Audio only (never the screen), so streaming sites don't black out the picture.
#[cfg(any(windows, target_os = "macos"))]
pub struct SystemAudio(hushtype::audio::Recorder);

#[cfg(any(windows, target_os = "macos"))]
impl SystemAudio {
    pub fn start(level: Arc<AtomicU32>) -> Result<Self> {
        hushtype::audio::Recorder::loopback(level).map(Self).map_err(|e| {
            #[cfg(target_os = "macos")]
            return anyhow::anyhow!(
                "Hushtype needs permission to hear your computer's sound. Turn on Hushtype under \
                 System Settings → Privacy & Security → Screen & System Audio Recording → System Audio Recording Only, \
                 then start subtitles again. ({e:#})"
            );
            #[cfg(windows)]
            return anyhow::anyhow!(
                "Hushtype couldn't hear your computer's sound. Check that speakers or headphones are connected \
                 and chosen as the output in Windows Sound settings, then start subtitles again. ({e:#})"
            );
        })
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

/// Whether some app is currently playing sound through the default output (macOS).
/// Used to tell "nothing is playing" apart from "playing, but the app blocks capture" (DRM).
#[cfg(target_os = "macos")]
pub fn output_active() -> Option<bool> {
    #[repr(C)]
    struct Addr {
        selector: u32,
        scope: u32,
        element: u32,
    }
    #[link(name = "CoreAudio", kind = "framework")]
    unsafe extern "C" {
        fn AudioObjectGetPropertyData(id: u32, addr: *const Addr, qsize: u32, q: *const std::ffi::c_void, size: *mut u32, data: *mut std::ffi::c_void) -> i32;
    }
    const fn code(s: &[u8; 4]) -> u32 {
        u32::from_be_bytes(*s)
    }
    let glob = code(b"glob");
    unsafe {
        let mut device: u32 = 0;
        let mut size = 4u32;
        let addr = Addr { selector: code(b"dOut"), scope: glob, element: 0 };
        if AudioObjectGetPropertyData(1, &addr, 0, std::ptr::null(), &mut size, &mut device as *mut u32 as *mut _) != 0 {
            return None;
        }
        let mut running: u32 = 0;
        let mut size = 4u32;
        let addr = Addr { selector: code(b"gone"), scope: glob, element: 0 };
        if AudioObjectGetPropertyData(device, &addr, 0, std::ptr::null(), &mut size, &mut running as *mut u32 as *mut _) != 0 {
            return None;
        }
        Some(running != 0)
    }
}

#[cfg(not(target_os = "macos"))]
pub fn output_active() -> Option<bool> {
    None
}

/// Open the macOS pane where the user allows system audio capture.
pub fn open_permission_settings() {
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("open")
        .arg("x-apple.systempreferences:com.apple.preference.security?Privacy_AudioCapture")
        .spawn();
}
