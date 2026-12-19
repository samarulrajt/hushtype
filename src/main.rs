//! Hushtype tray app: hold the hotkey, speak, release; the text is typed where your cursor is.
#![cfg_attr(windows, windows_subsystem = "windows")]

use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState, hotkey::HotKey};
mod pill;

use hushtype::{audio, config::{self, Config}, engine::Engine, models, paste, text};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, mpsc};
use std::time::Instant;
use tao::event::{Event, StartCause};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy};
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};

#[derive(Debug, Clone)]
enum Status {
    Loading(String),
    Idle,
    Recording,
    Working,
    /// Text was inserted; carries the word count.
    Done(usize),
    /// The recording was too short, silent, or only noise.
    NothingHeard,
    Error(String),
}

#[derive(Debug)]
enum UserEvent {
    Hotkey(GlobalHotKeyEvent),
    Menu(MenuEvent),
    Status(Status),
}

enum Cmd {
    Start,
    Stop,
    Reload,
}

fn main() {
    let mut event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    #[cfg(target_os = "macos")]
    {
        use tao::platform::macos::{ActivationPolicy, EventLoopExtMacOS};
        event_loop.set_activation_policy(ActivationPolicy::Accessory); // no Dock icon
    }

    let proxy = event_loop.create_proxy();
    let p = proxy.clone();
    GlobalHotKeyEvent::set_event_handler(Some(move |e| {
        let _ = p.send_event(UserEvent::Hotkey(e));
    }));
    let p = proxy.clone();
    MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |e: MenuEvent| {
        let _ = p.send_event(UserEvent::Menu(e));
    })));

    let mut cfg = Config::load().unwrap_or_else(|e| {
        eprintln!("{e:#}");
        Config::default()
    });
    let (tx, rx) = mpsc::channel::<Cmd>();
    let worker_proxy = proxy.clone();
    let level = Arc::new(AtomicU32::new(0));
    let worker_level = level.clone();
    std::thread::spawn(move || worker(rx, worker_proxy, worker_level));

    let hotkeys = GlobalHotKeyManager::new().expect("hotkey system unavailable");
    let mut hotkey = register(&hotkeys, &cfg, None, &proxy);

    let status_item = MenuItem::new("Starting…", false, None);
    let hint_item = MenuItem::new(hint(&cfg), false, None);
    let settings_item = MenuItem::new("Open settings…", true, None);
    let reload_item = MenuItem::new("Reload settings", true, None);
    let quit_item = MenuItem::new("Quit Hushtype", true, None);
    let mut tray: Option<TrayIcon> = None;
    let mut recording = false;
    let mut pill: Option<pill::Pill> = None;
    let mut quit = false;

    event_loop.run(move |event, target, flow| {
        match event {
            Event::NewEvents(StartCause::Init) => {
                let menu = Menu::new();
                let _ = menu.append_items(&[
                    &status_item,
                    &hint_item,
                    &PredefinedMenuItem::separator(),
                    &settings_item,
                    &reload_item,
                    &PredefinedMenuItem::separator(),
                    &quit_item,
                ]);
                tray = TrayIconBuilder::new()
                    .with_menu(Box::new(menu))
                    .with_tooltip("Hushtype")
                    .with_icon(icon([150, 150, 150]))
                    .build()
                    .map_err(|e| eprintln!("tray: {e}"))
                    .ok();
                pill = pill::Pill::new(target).map_err(|e| eprintln!("pill: {e:#}")).ok();
                if std::env::var_os("HUSHTYPE_DEMO").is_some() {
                    demo(proxy.clone(), level.clone());
                }
            }
            Event::NewEvents(StartCause::ResumeTimeReached { .. }) => {
                if let Some(p) = &mut pill {
                    p.tick(f32::from_bits(level.load(Ordering::Relaxed)));
                }
            }
            Event::RedrawRequested(id) => {
                if let Some(p) = pill.as_mut().filter(|p| p.id() == id) {
                    p.redraw();
                }
            }
            Event::UserEvent(UserEvent::Hotkey(e)) => {
                if Some(e.id) != hotkey.map(|h| h.id()) {
                    return;
                }
                let toggle = cfg.mode == "toggle";
                match (e.state, toggle, recording) {
                    (HotKeyState::Pressed, false, false) | (HotKeyState::Pressed, true, false) => {
                        recording = true;
                        let _ = tx.send(Cmd::Start);
                    }
                    (HotKeyState::Released, false, true) | (HotKeyState::Pressed, true, true) => {
                        recording = false;
                        let _ = tx.send(Cmd::Stop);
                    }
                    _ => {}
                }
            }
            Event::UserEvent(UserEvent::Menu(e)) => {
                if e.id == quit_item.id() {
                    quit = true;
                } else if e.id == settings_item.id() {
                    if let Ok(p) = config::config_path() {
                        open_in_editor(&p);
                    }
                } else if e.id == reload_item.id() {
                    match Config::load() {
                        Ok(c) => {
                            hotkey = register(&hotkeys, &c, hotkey, &proxy);
                            hint_item.set_text(hint(&c));
                            cfg = c;
                            let _ = tx.send(Cmd::Reload);
                        }
                        Err(e) => {
                            let _ = proxy.send_event(UserEvent::Status(Status::Error(format!("{e:#}"))));
                        }
                    }
                }
            }
            Event::UserEvent(UserEvent::Status(s)) => {
                let (label, rgb) = match &s {
                    Status::Loading(m) => (m.clone(), [150, 150, 150]),
                    Status::Idle => ("Ready".to_string(), [60, 170, 90]),
                    Status::Recording => ("Listening…".to_string(), [220, 50, 50]),
                    Status::Working => ("Transcribing…".to_string(), [230, 160, 20]),
                    Status::Done(_) | Status::NothingHeard => ("Ready".to_string(), [60, 170, 90]),
                    Status::Error(m) => (format!("Error: {m}"), [120, 120, 120]),
                };
                if let Some(p) = pill.as_mut().filter(|_| cfg.show_pill) {
                    match &s {
                        Status::Recording => p.listening(),
                        Status::Working => p.working(),
                        Status::Done(n) => p.done(*n),
                        Status::NothingHeard => p.nothing_heard(),
                        Status::Error(m) => p.error(m),
                        Status::Idle | Status::Loading(_) => p.idle(),
                    }
                }
                status_item.set_text(&label);
                if let Some(t) = &tray {
                    let _ = t.set_icon(Some(icon(rgb)));
                    let _ = t.set_tooltip(Some(format!("Hushtype — {label}")));
                }
            }
            _ => {}
        }
        *flow = if quit {
            ControlFlow::Exit
        } else if let Some(t) = pill.as_ref().and_then(|p| p.next_wake()) {
            ControlFlow::WaitUntil(t)
        } else {
            ControlFlow::Wait
        };
    });
}

fn hint(c: &Config) -> String {
    let verb = if c.mode == "toggle" { "Press" } else { "Hold" };
    format!("{verb} {} to dictate", c.hotkey)
}

fn register(m: &GlobalHotKeyManager, c: &Config, old: Option<HotKey>, proxy: &EventLoopProxy<UserEvent>) -> Option<HotKey> {
    if let Some(o) = old {
        let _ = m.unregister(o);
    }
    let parsed: Result<HotKey, _> = c.hotkey.replace(' ', "").parse();
    match parsed.map_err(|e| e.to_string()).and_then(|h| m.register(h).map(|_| h).map_err(|e| e.to_string())) {
        Ok(h) => Some(h),
        Err(e) => {
            let _ = proxy.send_event(UserEvent::Status(Status::Error(format!("hotkey \"{}\": {e}", c.hotkey))));
            None
        }
    }
}

fn worker(rx: mpsc::Receiver<Cmd>, proxy: EventLoopProxy<UserEvent>, level: Arc<AtomicU32>) {
    let send = |s: Status| {
        let _ = proxy.send_event(UserEvent::Status(s));
    };
    let mut cfg = Config::load().unwrap_or_default();
    let mut engine = load_engine(&cfg, &send);
    let mut rec: Option<(audio::Recorder, Instant)> = None;

    for cmd in rx {
        match cmd {
            Cmd::Reload => {
                let new = Config::load().unwrap_or_default();
                if new.model != cfg.model || engine.is_none() {
                    drop(engine.take()); // free the old model before loading the new one
                    cfg = new;
                    engine = load_engine(&cfg, &send);
                } else {
                    cfg = new;
                    send(Status::Idle);
                }
            }
            Cmd::Start => {
                if rec.is_some() || engine.is_none() {
                    continue;
                }
                level.store(0, Ordering::Relaxed);
                match audio::Recorder::start(level.clone()) {
                    Ok(r) => {
                        rec = Some((r, Instant::now()));
                        send(Status::Recording);
                    }
                    Err(e) => send(Status::Error(format!("{e:#}"))),
                }
            }
            Cmd::Stop => {
                let Some((r, started)) = rec.take() else { continue };
                let pcm = r.finish();
                let Some(eng) = &engine else { continue };
                if started.elapsed().as_millis() < 300 || audio::rms(&pcm) < 0.003 {
                    send(Status::NothingHeard);
                    continue;
                }
                send(Status::Working);
                match eng.transcribe(&pcm, cfg.language(), &cfg.vocabulary) {
                    Ok(raw) => {
                        let out = text::finish_with_vocabulary(&raw, &cfg.replacements, &cfg.vocabulary);
                        if out.is_empty() || (text::is_silence_hallucination(&out) && audio::rms(&pcm) < 0.02) {
                            send(Status::NothingHeard);
                            continue;
                        }
                        if let Err(e) = paste::insert(&format!("{out} ")) {
                            send(Status::Error(format!("{e:#}")));
                            continue;
                        }
                        send(Status::Done(out.split_whitespace().count()));
                    }
                    Err(e) => send(Status::Error(format!("{e:#}"))),
                }
            }
        }
    }
}

fn load_engine(cfg: &Config, send: &impl Fn(Status)) -> Option<Engine> {
    let Some(m) = models::find(&cfg.model) else {
        send(Status::Error(format!("unknown model \"{}\"", cfg.model)));
        return None;
    };
    let dir = match config::models_dir() {
        Ok(d) => d,
        Err(e) => {
            send(Status::Error(format!("{e:#}")));
            return None;
        }
    };
    let mut last = 0u64;
    let path = models::ensure(&dir, m, |done, total| {
        let pct = if total > 0 { done * 100 / total } else { 0 };
        if pct != last {
            last = pct;
            send(Status::Loading(format!("Downloading {} model… {pct}%", m.label)));
        }
    });
    let path = match path {
        Ok(p) => p,
        Err(e) => {
            send(Status::Error(format!("{e:#}")));
            return None;
        }
    };
    send(Status::Loading(format!("Loading {} model…", m.label)));
    match Engine::load(&path) {
        Ok(e) => {
            send(Status::Idle);
            Some(e)
        }
        Err(e) => {
            send(Status::Error(format!("{e:#}")));
            None
        }
    }
}

/// A filled circle on a transparent background, used as the tray icon.
fn icon(rgb: [u8; 3]) -> Icon {
    const N: u32 = 32;
    let mut px = Vec::with_capacity((N * N * 4) as usize);
    let c = (N as f32 - 1.0) / 2.0;
    for y in 0..N {
        for x in 0..N {
            let d = ((x as f32 - c).powi(2) + (y as f32 - c).powi(2)).sqrt();
            let a = ((13.0 - d).clamp(0.0, 1.0) * 255.0) as u8;
            px.extend_from_slice(&[rgb[0], rgb[1], rgb[2], a]);
        }
    }
    Icon::from_rgba(px, N, N).expect("valid icon")
}

fn open_in_editor(path: &std::path::Path) {
    #[cfg(target_os = "windows")]
    let _ = std::process::Command::new("notepad").arg(path).spawn();
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("open").arg("-t").arg(path).spawn();
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let _ = std::process::Command::new("xdg-open").arg(path).spawn();
}

/// HUSHTYPE_DEMO=1: play every pill state once, with a fake voice level, for screenshots and UI work.
fn demo(proxy: EventLoopProxy<UserEvent>, level: Arc<AtomicU32>) {
    std::thread::spawn(move || {
        let send = |s| {
            let _ = proxy.send_event(UserEvent::Status(s));
        };
        let pause = |ms| std::thread::sleep(std::time::Duration::from_millis(ms));
        pause(2500);
        send(Status::Recording);
        for i in 0..150u32 {
            let t = i as f32 * 0.21;
            let v = 0.02 + 0.12 * ((t.sin() * (t * 0.37).cos()).abs());
            level.store(v.to_bits(), Ordering::Relaxed);
            pause(40);
        }
        send(Status::Working);
        pause(1500);
        send(Status::Done(23));
        pause(2500);
        send(Status::NothingHeard);
        pause(2500);
        send(Status::Error("Microphone is in use by another app".into()));
    });
}
