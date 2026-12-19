//! Small app windows (first-run setup, settings) drawn by the system webview from pages in src/ui/.
//! Pages talk to Rust with window.ipc.postMessage(string); Rust calls window.hush.<fn>(json).

use tao::dpi::LogicalSize;
use tao::event_loop::EventLoopWindowTarget;
use tao::window::{Window, WindowBuilder, WindowId};

pub struct WebWindow {
    window: Window,
    webview: wry::WebView,
}

impl WebWindow {
    pub fn open<T: 'static>(
        target: &EventLoopWindowTarget<T>,
        title: &str,
        size: (f64, f64),
        html: &str,
        on_message: impl Fn(String) + 'static,
    ) -> anyhow::Result<Self> {
        let window = WindowBuilder::new()
            .with_title(title)
            .with_inner_size(LogicalSize::new(size.0, size.1))
            .with_resizable(false)
            .build(target)?;
        let webview = wry::WebViewBuilder::new()
            .with_html(html)
            .with_ipc_handler(move |req| on_message(req.body().clone()))
            .build(&window)?;
        window.set_focus();
        Ok(Self { window, webview })
    }

    /// A see-through, click-through strip that floats over everything, including full-screen
    /// video, for live subtitles. `rect` is (x, y, width, height) in logical pixels.
    pub fn open_overlay<T: 'static>(target: &EventLoopWindowTarget<T>, html: &str, rect: (f64, f64, f64, f64)) -> anyhow::Result<Self> {
        let window = WindowBuilder::new()
            .with_title("Hushtype subtitles")
            .with_decorations(false)
            .with_transparent(true)
            .with_always_on_top(true)
            .with_focusable(false)
            .with_resizable(false)
            .with_visible_on_all_workspaces(true)
            .with_inner_size(LogicalSize::new(rect.2, rect.3))
            .with_position(tao::dpi::LogicalPosition::new(rect.0, rect.1))
            .build(target)?;
        let _ = window.set_ignore_cursor_events(true);
        #[cfg(target_os = "macos")]
        unsafe {
            use objc2::{msg_send, runtime::AnyObject};
            use tao::platform::macos::WindowExtMacOS;
            let w = window.ns_window() as *mut AnyObject;
            // canJoinAllSpaces | stationary | ignoresCycle | fullScreenAuxiliary: shows over full-screen apps.
            let behavior: usize = (1 << 0) | (1 << 4) | (1 << 6) | (1 << 8);
            let _: () = msg_send![w, setCollectionBehavior: behavior];
            let _: () = msg_send![w, setLevel: 1000isize]; // above full-screen video
            let _: () = msg_send![w, setHasShadow: false];
        }
        let webview = wry::WebViewBuilder::new().with_transparent(true).with_html(html).build(&window)?;
        Ok(Self { window, webview })
    }

    pub fn id(&self) -> WindowId {
        self.window.id()
    }

    pub fn focus(&self) {
        self.window.set_focus();
    }

    /// Call `window.hush.<func>(arg)` in the page.
    pub fn call(&self, func: &str, arg: &serde_json::Value) {
        let _ = self.webview.evaluate_script(&format!("window.hush && window.hush.{func}({arg})"));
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

/// Open a web page in the default browser.
pub fn open_url(url: &str) {
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("open").arg(url).spawn();
    #[cfg(windows)]
    let _ = std::process::Command::new("explorer").arg(url).spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    let _ = std::process::Command::new("xdg-open").arg(url).spawn();
}
