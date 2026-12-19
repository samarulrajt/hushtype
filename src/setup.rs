//! First-run setup window: microphone check, model download, (macOS) Accessibility permission,
//! and a practice box. The page is src/ui/setup.html, shown in the system webview.

use tao::dpi::LogicalSize;
use tao::event_loop::EventLoopWindowTarget;
use tao::window::{Window, WindowBuilder, WindowId};

pub struct Setup {
    window: Window,
    webview: wry::WebView,
}

impl Setup {
    /// `on_message` receives the page's messages: ready, open_access, finish.
    pub fn open<T: 'static>(target: &EventLoopWindowTarget<T>, on_message: impl Fn(String) + 'static) -> anyhow::Result<Self> {
        let window = WindowBuilder::new()
            .with_title("Welcome to Hushtype")
            .with_inner_size(LogicalSize::new(560.0, 700.0))
            .with_resizable(false)
            .build(target)?;
        let webview = wry::WebViewBuilder::new()
            .with_html(include_str!("ui/setup.html"))
            .with_ipc_handler(move |req| on_message(req.body().clone()))
            .build(&window)?;
        window.set_focus();
        Ok(Self { window, webview })
    }

    pub fn id(&self) -> WindowId {
        self.window.id()
    }

    /// Send a state update (a JSON object) to the page.
    pub fn push(&self, state: &serde_json::Value) {
        let _ = self.webview.evaluate_script(&format!("window.hush && window.hush.state({state})"));
    }
}

/// Whether this process may send keystrokes to other apps (macOS Accessibility).
#[cfg(target_os = "macos")]
pub fn accessibility_ok() -> bool {
    #[link(name = "ApplicationServices", kind = "framework")]
    unsafe extern "C" {
        fn AXIsProcessTrusted() -> u8;
    }
    unsafe { AXIsProcessTrusted() != 0 }
}

#[cfg(not(target_os = "macos"))]
pub fn accessibility_ok() -> bool {
    true
}

pub fn open_accessibility_settings() {
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("open")
        .arg("x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility")
        .spawn();
}
