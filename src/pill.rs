//! The on-screen "recording pill" window: a small always-on-top bar near the bottom of the screen
//! that shows Hushtype is listening, then what happened. It never takes keyboard focus and lets
//! clicks pass through, so the user's app keeps the cursor. Drawing lives in `hushtype::pillview`.

use hushtype::pillview::{self, BARS, GREEN, GREY, RED, View};
use std::collections::VecDeque;
use std::num::NonZeroU32;
use std::rc::Rc;
use std::time::{Duration, Instant};
use tao::dpi::{LogicalSize, PhysicalPosition};
use tao::event_loop::EventLoopWindowTarget;
use tao::window::{Window, WindowBuilder, WindowId};

const FRAME: Duration = Duration::from_millis(33);

enum Mode {
    Listening { since: Instant },
    Working,
    Message { text: String, dot: [u8; 3], until: Instant },
}

pub struct Pill {
    window: Rc<Window>,
    surface: softbuffer::Surface<Rc<Window>, Rc<Window>>,
    font: Option<fontdue::Font>,
    levels: VecDeque<f32>,
    mode: Option<Mode>,
}

impl Pill {
    pub fn new<T: 'static>(target: &EventLoopWindowTarget<T>) -> anyhow::Result<Self> {
        let builder = WindowBuilder::new()
            .with_title("Hushtype")
            .with_decorations(false)
            .with_resizable(false)
            .with_always_on_top(true)
            .with_focusable(false)
            .with_focused(false)
            .with_visible(false)
            .with_inner_size(LogicalSize::new(pillview::W as f64, pillview::H as f64));
        #[cfg(windows)]
        let builder = {
            use tao::platform::windows::WindowBuilderExtWindows;
            builder.with_skip_taskbar(true).with_undecorated_shadow(true)
        };
        let window = Rc::new(builder.build(target)?);
        let _ = window.set_ignore_cursor_events(true);
        #[cfg(windows)]
        win::round_corners(&window);
        let context = softbuffer::Context::new(window.clone()).map_err(|e| anyhow::anyhow!("{e}"))?;
        let surface = softbuffer::Surface::new(&context, window.clone()).map_err(|e| anyhow::anyhow!("{e}"))?;
        Ok(Self { window, surface, font: pillview::load_font(), levels: VecDeque::from(vec![0.0; BARS]), mode: None })
    }

    pub fn id(&self) -> WindowId {
        self.window.id()
    }

    pub fn listening(&mut self) {
        self.levels.iter_mut().for_each(|l| *l = 0.0);
        self.mode = Some(Mode::Listening { since: Instant::now() });
        self.show();
    }

    pub fn working(&mut self) {
        self.mode = Some(Mode::Working);
        self.show();
    }

    pub fn done(&mut self, words: usize) {
        let text = if words == 1 { "Inserted 1 word".to_string() } else { format!("Inserted {words} words") };
        self.message(text, GREEN, Duration::from_millis(1400));
    }

    pub fn nothing_heard(&mut self) {
        self.message("Didn't catch that".into(), GREY, Duration::from_millis(1600));
    }

    pub fn error(&mut self, text: &str) {
        self.message(text.to_string(), RED, Duration::from_secs(4));
    }

    /// Hide unless a timed message is still showing.
    pub fn idle(&mut self) {
        if !matches!(self.mode, Some(Mode::Message { .. })) {
            self.hide();
        }
    }

    fn message(&mut self, text: String, dot: [u8; 3], dur: Duration) {
        self.mode = Some(Mode::Message { text, dot, until: Instant::now() + dur });
        self.show();
    }

    fn show(&mut self) {
        if !self.window.is_visible() {
            self.place();
            #[cfg(windows)]
            win::show_no_activate(&self.window);
            #[cfg(not(windows))]
            self.window.set_visible(true);
        }
        self.redraw();
    }

    fn hide(&mut self) {
        self.mode = None;
        #[cfg(windows)]
        win::hide(&self.window);
        #[cfg(not(windows))]
        self.window.set_visible(false);
    }

    /// Bottom-centre of the monitor the mouse is on, above the taskbar / Dock.
    fn place(&self) {
        let w = &self.window;
        let cursor = w.cursor_position().ok();
        let mon = w
            .available_monitors()
            .find(|m| {
                let (p, s) = (m.position(), m.size());
                cursor.is_some_and(|c| {
                    c.x >= p.x as f64 && c.x < (p.x + s.width as i32) as f64 && c.y >= p.y as f64 && c.y < (p.y + s.height as i32) as f64
                })
            })
            .or_else(|| w.primary_monitor());
        let Some(m) = mon else { return };
        let scale = m.scale_factor();
        let size = w.outer_size();
        let x = m.position().x + (m.size().width as i32 - size.width as i32) / 2;
        let y = m.position().y + m.size().height as i32 - size.height as i32 - (110.0 * scale) as i32;
        w.set_outer_position(PhysicalPosition::new(x, y));
        if std::env::var_os("HUSHTYPE_DEMO").is_some() {
            eprintln!("pill-rect {} {} {} {} scale {scale}", x, y, size.width, size.height);
        }
    }

    /// When the event loop should wake us next, if we are animating or waiting to hide.
    pub fn next_wake(&self) -> Option<Instant> {
        match &self.mode {
            Some(Mode::Listening { .. }) | Some(Mode::Working) => Some(Instant::now() + FRAME),
            Some(Mode::Message { until, .. }) => Some(*until),
            None => None,
        }
    }

    /// Advance the animation with the latest microphone level, and expire messages.
    pub fn tick(&mut self, level: f32) {
        match &self.mode {
            Some(Mode::Message { until, .. }) if Instant::now() >= *until => self.hide(),
            Some(Mode::Listening { .. }) => {
                self.levels.pop_front();
                self.levels.push_back(pillview::bar_level(level));
                self.redraw();
            }
            Some(Mode::Working) => self.redraw(),
            _ => {}
        }
    }

    pub fn redraw(&mut self) {
        let Some(mode) = &self.mode else { return };
        let levels: Vec<f32> = self.levels.iter().copied().collect();
        let phase = (std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_millis() / 250) as usize;
        let view = match mode {
            Mode::Listening { since } => View::Listening { secs: since.elapsed().as_secs(), levels: &levels },
            Mode::Working => View::Working { phase },
            Mode::Message { text, dot, .. } => View::Message { text, dot: *dot },
        };
        let Some(pm) = pillview::render(&view, self.window.scale_factor() as f32, self.font.as_ref()) else { return };
        let (Some(wn), Some(hn)) = (NonZeroU32::new(pm.width()), NonZeroU32::new(pm.height())) else { return };
        let Ok(()) = self.surface.resize(wn, hn) else { return };
        let Ok(mut buf) = self.surface.buffer_mut() else { return };
        for (dst, px) in buf.iter_mut().zip(pm.pixels()) {
            *dst = (px.red() as u32) << 16 | (px.green() as u32) << 8 | px.blue() as u32;
        }
        let _ = buf.present();
    }
}

#[cfg(windows)]
mod win {
    use tao::platform::windows::WindowExtWindows;
    use tao::window::Window;
    use windows_sys::Win32::Graphics::Dwm::{DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DwmSetWindowAttribute};
    use windows_sys::Win32::UI::WindowsAndMessaging::{SW_HIDE, SW_SHOWNOACTIVATE, ShowWindow};

    /// Windows 11 draws rounded corners on request; older Windows ignores this.
    pub fn round_corners(w: &Window) {
        let pref = DWMWCP_ROUND;
        unsafe {
            DwmSetWindowAttribute(
                w.hwnd() as _,
                DWMWA_WINDOW_CORNER_PREFERENCE as u32,
                &pref as *const _ as *const core::ffi::c_void,
                std::mem::size_of_val(&pref) as u32,
            );
        }
    }

    /// Show without stealing focus from the app the user is dictating into.
    pub fn show_no_activate(w: &Window) {
        unsafe {
            ShowWindow(w.hwnd() as _, SW_SHOWNOACTIVATE);
        }
    }

    /// Hidden directly too: tao never saw our ShowWindow, so its own hide would be a no-op.
    pub fn hide(w: &Window) {
        unsafe {
            ShowWindow(w.hwnd() as _, SW_HIDE);
        }
    }
}
