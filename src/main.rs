//! Hushtype tray app: hold the hotkey, speak, release; the text is typed where your cursor is.
#![cfg_attr(windows, windows_subsystem = "windows")]

use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState, hotkey::HotKey};
use hushtype::{audio, config::{self, Config}, engine::Engine, models, paste, text};
use std::sync::mpsc;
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
    std::thread::spawn(move || worker(rx, worker_proxy));

    let hotkeys = GlobalHotKeyManager::new().expect("hotkey system unavailable");
    let mut hotkey = register(&hotkeys, &cfg, None, &proxy);

    let status_item = MenuItem::new("Starting…", false, None);
    let hint_item = MenuItem::new(hint(&cfg), false, None);
    let settings_item = MenuItem::new("Open settings…", true, None);
    let reload_item = MenuItem::new("Reload settings", true, None);
    let quit_item = MenuItem::new("Quit Hushtype", true, None);
    let mut tray: Option<TrayIcon> = None;
    let mut recording = false;

    event_loop.run(move |event, _, flow| {
        *flow = ControlFlow::Wait;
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
                    *flow = ControlFlow::Exit;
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
                    Status::Error(m) => (format!("Error: {m}"), [120, 120, 120]),
                };
                status_item.set_text(&label);
                if let Some(t) = &tray {
                    let _ = t.set_icon(Some(icon(rgb)));
                    let _ = t.set_tooltip(Some(format!("Hushtype — {label}")));
                }
            }
            _ => {}
        }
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

fn worker(rx: mpsc::Receiver<Cmd>, proxy: EventLoopProxy<UserEvent>) {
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
                match audio::Recorder::start() {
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
                    send(Status::Idle);
                    continue;
                }
                send(Status::Working);
                match eng.transcribe(&pcm, cfg.language(), &cfg.vocabulary) {
                    Ok(raw) => {
                        let out = text::finish_with_vocabulary(&raw, &cfg.replacements, &cfg.vocabulary);
                        if text::is_silence_hallucination(&out) && audio::rms(&pcm) < 0.02 {
                            send(Status::Idle);
                            continue;
                        }
                        if let Err(e) = paste::insert(&format!("{out} ")) {
                            send(Status::Error(format!("{e:#}")));
                            continue;
                        }
                        send(Status::Idle);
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
