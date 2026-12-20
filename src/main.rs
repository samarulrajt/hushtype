//! Hushtype tray app: hold the hotkey, speak, release; the text is typed where your cursor is.
#![cfg_attr(windows, windows_subsystem = "windows")]

use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState, hotkey::HotKey};
mod bridge;
mod pill;
mod subtitles;
mod sysaudio;
mod webwin;

use hushtype::{audio, config::{self, Config}, engine::Engine, history, license, models, paste, text};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, mpsc};
use serde_json::json;
use std::time::{Duration, Instant};
use tao::event::{Event, StartCause};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy};
use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};

#[derive(Debug, Clone)]
enum Status {
    /// Model download or load in progress: message and download percent.
    Loading(String, Option<u64>),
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
    /// A message from the setup page.
    Setup(String),
    /// A message (JSON) from the settings page.
    Settings(String),
    /// Result of activating a key (from a background thread).
    Activated(Result<license::State, String>),
    /// Result of the quiet monthly key re-check.
    Rechecked(license::State),
    /// From the live-subtitles thread, tagged with its run number.
    Sub(u64, subtitles::SubMsg),
}

/// A live-subtitles session: its floating window and the flag that stops its thread.
struct SubsRun {
    id: u64,
    win: webwin::WebWindow,
    stop: Arc<std::sync::atomic::AtomicBool>,
}

enum Cmd {
    Start,
    Stop,
    Reload,
    /// Run the microphone without dictating, so the setup page can show a level meter.
    MicTest(bool),
}

fn main() {
    let mut event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    #[cfg(target_os = "macos")]
    {
        use tao::platform::macos::{ActivationPolicy, EventLoopExtMacOS};
        event_loop.set_activation_policy(ActivationPolicy::Regular); // Dock icon; clicking it opens Settings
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
    // Second shortcut: live movie subtitles on/off.
    let subs_hotkey: Option<HotKey> = match cfg.subtitles_hotkey.replace(' ', "").parse::<HotKey>() {
        Ok(h) => match hotkeys.register(h) {
            Ok(()) => {
                eprintln!("subtitles shortcut {} ready", cfg.subtitles_hotkey);
                Some(h)
            }
            Err(e) => {
                eprintln!("subtitles shortcut {} unavailable: {e}", cfg.subtitles_hotkey);
                None
            }
        },
        Err(e) => {
            eprintln!("subtitles shortcut {}: {e}", cfg.subtitles_hotkey);
            None
        }
    };

    let cfg_subs_key = cfg.subtitles_hotkey.clone();
    let status_item = MenuItem::new("Starting…", false, None);
    let hint_item = MenuItem::new(hint(&cfg), false, None);
    let setup_item = MenuItem::new("Setup and test…", true, None);
    let settings_item = MenuItem::new("Settings…", true, None);
    let subs_label = move |on: bool| format!("{} movie subtitles ({})", if on { "Stop" } else { "Start" }, cfg_subs_key);
    let subs_item = MenuItem::new(subs_label(false), true, None);
    let mut subs: Option<SubsRun> = None;
    let mut subs_runs: u64 = 0;
    // "Subtitle language" submenu: (language code, its menu entry).
    let lang_menu = Submenu::new("Subtitle language", true);
    let lang_items: Vec<(String, CheckMenuItem)> = subtitle_languages()
        .into_iter()
        .map(|(code, name)| {
            let item = CheckMenuItem::new(name, true, code == cfg.subtitle_language, None);
            let _ = lang_menu.append(&item);
            (code, item)
        })
        .collect();
    let quit_item = MenuItem::new("Quit Hushtype", true, None);
    let mut lic = license::load();
    let license_item = MenuItem::new(lic.access(license::now()).label(), true, None);
    // Settings tab to show when the settings page next loads.
    let mut settings_tab: Option<&'static str> = None;
    let mut tray: Option<TrayIcon> = None;
    let mut recording = false;
    let mut pill: Option<pill::Pill> = None;
    let mut quit = false;
    let mut setup_win: Option<webwin::WebWindow> = None;
    let mut settings_win: Option<webwin::WebWindow> = None;
    // Latest model state, replayed to the setup page when it opens.
    let mut model_state = json!({"text": "Starting…", "pct": 0, "ready": false});
    let mut model_ready = false;
    let mut ticks: u64 = 0;

    event_loop.run(move |event, target, flow| {
        match event {
            Event::NewEvents(StartCause::Init) => {
                let menu = Menu::new();
                let _ = menu.append_items(&[
                    &status_item,
                    &hint_item,
                    &license_item,
                    &PredefinedMenuItem::separator(),
                    &subs_item,
                    &lang_menu,
                    &PredefinedMenuItem::separator(),
                    &setup_item,
                    &settings_item,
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
                no_app_nap();
                bridge::start();
                pill = pill::Pill::new(target).map_err(|e| eprintln!("pill: {e:#}")).ok();
                if std::env::var_os("HUSHTYPE_DEMO").is_some() {
                    demo(proxy.clone(), level.clone());
                }
                if !cfg.setup_done || std::env::var_os("HUSHTYPE_SETUP").is_some() {
                    setup_win = open_setup(target, &proxy);
                }
                if std::env::var_os("HUSHTYPE_SUBTITLES").is_some() {
                    // Test switch: start live subtitles at launch, as if chosen from the menu.
                    let _ = proxy.send_event(UserEvent::Menu(MenuEvent { id: subs_item.id().clone() }));
                }
                if lic.needs_recheck(license::now()) {
                    let (s, p) = (lic.clone(), proxy.clone());
                    std::thread::spawn(move || {
                        let _ = p.send_event(UserEvent::Rechecked(license::recheck(s)));
                    });
                }
            }
            // Opening the app again (Finder, Spotlight, Dock) while it runs: show Settings,
            // since a menu-bar app has nothing else to show.
            Event::Reopen { .. } => {
                let tab = if lic.access(license::now()) == license::Access::Licensed { "general" } else { "license" };
                match &settings_win {
                    Some(w) => {
                        w.focus();
                        w.call("tab", &json!(tab));
                    }
                    None => {
                        settings_tab = Some(tab);
                        settings_win = open_settings(target, &proxy);
                    }
                }
            }
            Event::WindowEvent { window_id, event: tao::event::WindowEvent::CloseRequested, .. } => {
                if setup_win.as_ref().is_some_and(|w| w.id() == window_id) {
                    setup_win = None;
                    let _ = tx.send(Cmd::MicTest(false));
                }
                if settings_win.as_ref().is_some_and(|w| w.id() == window_id) {
                    settings_win = None;
                }
            }
            Event::NewEvents(StartCause::ResumeTimeReached { .. }) => {
                let lvl = f32::from_bits(level.load(Ordering::Relaxed));
                if let Some(p) = &mut pill {
                    p.tick(lvl);
                }
                if let Some(w) = &setup_win {
                    ticks += 1;
                    let mut st = json!({"mic": {"level": hushtype::pillview::bar_level(lvl)}});
                    if ticks % 20 == 0 {
                        st["access"] = access_state();
                    }
                    w.call("state", &st);
                }
            }
            Event::RedrawRequested(id) => {
                if let Some(p) = pill.as_mut().filter(|p| p.id() == id) {
                    p.redraw();
                }
            }
            Event::UserEvent(UserEvent::Hotkey(e)) if Some(e.id) == subs_hotkey.map(|h| h.id()) => {
                eprintln!("subtitles shortcut {:?}", e.state);
                if e.state == HotKeyState::Pressed {
                    let _ = proxy.send_event(UserEvent::Menu(MenuEvent { id: subs_item.id().clone() }));
                }
            }
            Event::UserEvent(UserEvent::Hotkey(e)) => {
                if Some(e.id) != hotkey.map(|h| h.id()) {
                    return;
                }
                let toggle = cfg.mode == "toggle";
                if !recording && e.state == HotKeyState::Pressed && !lic.access(license::now()).can_dictate() {
                    if let Some(p) = &mut pill {
                        p.error("Free trial ended · buy or enter a key");
                    }
                    license_item.set_text(lic.access(license::now()).label());
                    settings_tab = Some("license");
                    match &settings_win {
                        Some(w) => {
                            w.focus();
                            w.call("tab", &json!("license"));
                        }
                        None => settings_win = open_settings(target, &proxy),
                    }
                    return;
                }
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
                } else if e.id == subs_item.id() {
                    eprintln!("subtitles: toggle (running: {})", subs.as_ref().is_some_and(|r| !r.stop.load(Ordering::Relaxed)));
                    if let Some(run) = subs.take().filter(|r| !r.stop.load(Ordering::Relaxed)) {
                        run.stop.store(true, Ordering::Relaxed);
                        subs_item.set_text(subs_label(false));
                    } else if !lic.access(license::now()).can_dictate() {
                        settings_tab = Some("license");
                        if settings_win.is_none() {
                            settings_win = open_settings(target, &proxy);
                        }
                    } else {
                        match webwin::WebWindow::open_overlay(target, include_str!("ui/subtitles.html"), subtitle_rect(target)) {
                            Ok(win) => {
                                subs_runs += 1;
                                let (id, stop) = (subs_runs, Arc::new(std::sync::atomic::AtomicBool::new(false)));
                                let (p, st, model, draft) = (proxy.clone(), stop.clone(), cfg.subtitle_model.clone(), cfg.subtitle_draft_model.clone());
                                let lang = cfg.subtitle_language.clone();
                                std::thread::spawn(move || {
                                    subtitles::run(model, draft, lang, None, st, |m| {
                                        let _ = p.send_event(UserEvent::Sub(id, m));
                                    })
                                });
                                subs = Some(SubsRun { id, win, stop });
                                subs_item.set_text(subs_label(true));
                            }
                            Err(e) => eprintln!("subtitles window: {e:#}"),
                        }
                    }
                } else if let Some((code, _)) = lang_items.iter().find(|(_, i)| *i.id() == e.id) {
                    let code = code.clone();
                    for (c, i) in &lang_items {
                        i.set_checked(*c == code);
                    }
                    if code != cfg.subtitle_language {
                        cfg.subtitle_language = code;
                        if let Err(e) = cfg.save() {
                            eprintln!("save settings: {e:#}");
                        }
                        if let Some(w) = &settings_win {
                            w.call("subtitleLanguage", &json!(cfg.subtitle_language));
                        }
                        restart_subtitles(&mut subs, &proxy, &subs_item);
                    }
                } else if e.id == setup_item.id() {
                    match &setup_win {
                        Some(w) => w.focus(),
                        None => setup_win = open_setup(target, &proxy),
                    }
                } else if e.id == settings_item.id() || e.id == license_item.id() {
                    let tab = if e.id == license_item.id() { "license" } else { "general" };
                    match &settings_win {
                        Some(w) => {
                            w.focus();
                            w.call("tab", &json!(tab));
                        }
                        None => {
                            settings_tab = Some(tab);
                            settings_win = open_settings(target, &proxy);
                        }
                    }
                }
            }
            Event::UserEvent(UserEvent::Setup(msg)) => match msg.as_str() {
                "ready" => {
                    if let Some(w) = &setup_win {
                        w.call("state", &json!({
                            "hotkey": cfg.hotkey,
                            "mic": {"level": 0, "name": audio::input_device_name()},
                            "model": model_state,
                            "access": access_state(),
                        }));
                    }
                    let _ = tx.send(Cmd::MicTest(true));
                }
                "open_access" => webwin::open_accessibility_settings(),
                "finish" => {
                    setup_win = None;
                    let _ = tx.send(Cmd::MicTest(false));
                    cfg.setup_done = true;
                    if let Err(e) = cfg.save() {
                        eprintln!("saving settings: {e:#}");
                    }
                }
                _ => {}
            },
            Event::UserEvent(UserEvent::Settings(msg)) => {
                let Some(w) = &settings_win else { return };
                let m: serde_json::Value = serde_json::from_str(&msg).unwrap_or_default();
                match m["t"].as_str().unwrap_or("") {
                    "load" => {
                        let mut d = settings_payload(&cfg, &model_state);
                        d["tab"] = json!(settings_tab.take().unwrap_or("general"));
                        d["license"] = license_payload(&lic);
                        w.call("load", &d);
                    }
                    "buy" => webwin::open_url(license::BUY_URL),
                    "activate" => {
                        let key = m["key"].as_str().unwrap_or("").to_string();
                        let (s, p) = (lic.clone(), proxy.clone());
                        std::thread::spawn(move || {
                            let _ = p.send_event(UserEvent::Activated(license::activate(s, &key)));
                        });
                    }
                    "remove_license" => {
                        lic.key = None;
                        let _ = license::save(&lic);
                        license_item.set_text(lic.access(license::now()).label());
                        w.call("license", &license_payload(&lic));
                    }
                    "history" => w.call("history", &json!(history::load())),
                    "clear_history" => {
                        let _ = history::clear();
                        w.call("history", &json!(history::load()));
                    }
                    "copy" => {
                        if let (Some(t), Ok(mut c)) = (m["text"].as_str(), arboard::Clipboard::new()) {
                            let _ = c.set_text(t.to_string());
                        }
                    }
                    "save" => {
                        let mut new: Config = match serde_json::from_value(m["config"].clone()) {
                            Ok(c) => c,
                            Err(e) => {
                                w.call("saved", &json!({"ok": false, "error": format!("Could not read the settings: {e}")}));
                                return;
                            }
                        };
                        new.setup_done = cfg.setup_done;
                        if let Err(e) = new.hotkey.replace(' ', "").parse::<HotKey>() {
                            w.call("saved", &json!({"ok": false, "error": format!("That shortcut isn't supported ({e}).")}));
                            return;
                        }
                        let registered = register(&hotkeys, &new, hotkey, &proxy);
                        if registered.is_none() {
                            hotkey = register(&hotkeys, &cfg, None, &proxy);
                            w.call("saved", &json!({"ok": false, "error": "That shortcut is taken by another app. Try a different one."}));
                            return;
                        }
                        hotkey = registered;
                        if let Err(e) = new.save() {
                            w.call("saved", &json!({"ok": false, "error": format!("Could not save: {e:#}")}));
                            return;
                        }
                        hint_item.set_text(hint(&new));
                        let lang_changed = new.subtitle_language != cfg.subtitle_language;
                        cfg = new;
                        for (c, i) in &lang_items {
                            i.set_checked(*c == cfg.subtitle_language);
                        }
                        if lang_changed {
                            restart_subtitles(&mut subs, &proxy, &subs_item);
                        }
                        let _ = tx.send(Cmd::Reload);
                        w.call("saved", &json!({"ok": true, "config": cfg}));
                    }
                    _ => {}
                }
            }
            Event::UserEvent(UserEvent::Activated(r)) => {
                let mut msg = json!(null);
                match r {
                    Ok(s) => {
                        lic = s;
                        msg = json!({"ok": "Activated. Thank you for buying Hushtype!"});
                    }
                    Err(e) => msg = json!({"error": e}),
                }
                license_item.set_text(lic.access(license::now()).label());
                if let Some(w) = &settings_win {
                    let mut d = license_payload(&lic);
                    d["result"] = msg;
                    w.call("license", &d);
                }
            }
            Event::UserEvent(UserEvent::Sub(id, m)) => {
                let Some(run) = subs.as_ref().filter(|r| r.id == id) else { return };
                eprintln!("subtitles: {m:?}");
                match m {
                    subtitles::SubMsg::Line(t) => {
                        if std::env::var_os("HUSHTYPE_SUBTITLES").is_some() && !t.is_empty() {
                            eprintln!("subtitle: {t}");
                        }
                        run.win.call("line", &json!(t))
                    }
                    subtitles::SubMsg::Draft(t) => {
                        if std::env::var_os("HUSHTYPE_SUBTITLES").is_some() {
                            eprintln!("  draft: {t}");
                        }
                        run.win.call("draft", &json!(t))
                    }
                    subtitles::SubMsg::Status(t) => {
                        let blocked = t.starts_with("Can't hear");
                        run.win.call("status", &json!({"text": t, "error": blocked, "keep": blocked || t.contains('%') || t.starts_with("Loading")}))
                    }
                    subtitles::SubMsg::Error(t) => {
                        if t.contains("Screen & System Audio Recording") {
                            sysaudio::open_permission_settings();
                        }
                        run.win.call("status", &json!({"text": t, "error": true, "keep": true}));
                        run.stop.store(true, Ordering::Relaxed);
                        subs_item.set_text(subs_label(false));
                        let p = proxy.clone();
                        std::thread::spawn(move || {
                            std::thread::sleep(Duration::from_secs(12));
                            let _ = p.send_event(UserEvent::Sub(id, subtitles::SubMsg::Close));
                        });
                    }
                    subtitles::SubMsg::Close => subs = None,
                }
            }
            Event::UserEvent(UserEvent::Rechecked(s)) => {
                lic = s;
                license_item.set_text(lic.access(license::now()).label());
            }
            Event::UserEvent(UserEvent::Status(s)) => {
                match &s {
                    Status::Loading(m, pct) => {
                        model_ready = false;
                        model_state = json!({"text": m, "pct": pct.unwrap_or(100), "ready": false});
                    }
                    Status::Idle if !model_ready => {
                        model_ready = true;
                        model_state = json!({"text": "Ready · stored on this computer", "pct": 100, "ready": true});
                    }
                    Status::Error(m) if !model_ready => model_state = json!({"text": m, "pct": 0, "ready": false, "error": true}),
                    _ => {}
                }
                if let Some(w) = &setup_win {
                    w.call("state", &json!({"model": model_state}));
                    match &s {
                        Status::Done(n) => w.call("state", &json!({"dictated": n})),
                        Status::NothingHeard => w.call("state", &json!({"heard": false})),
                        Status::Error(m) if model_ready => w.call("state", &json!({"mic": {"level": 0, "error": m}})),
                        _ => {}
                    }
                }
                if let Some(w) = &settings_win {
                    w.call("model", &model_state["text"]);
                }
                let (label, rgb) = match &s {
                    Status::Loading(m, _) => (m.clone(), [150, 150, 150]),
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
                        Status::Idle | Status::Loading(..) => p.idle(),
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
        } else if setup_win.is_some() {
            ControlFlow::WaitUntil(Instant::now() + Duration::from_millis(50))
        } else if let Some(t) = pill.as_ref().and_then(|p| p.next_wake()) {
            ControlFlow::WaitUntil(t)
        } else {
            ControlFlow::Wait
        };
    });
}

/// Hushtype works in the background with no window, so macOS "App Nap" (and Windows power throttling) would throttle it: the
/// translator then took minutes to get ready and seconds per line, and listening fell behind.
/// Tell macOS this is work the user asked for (Info.plist's NSAppSleepDisabled only applies when
/// macOS launches the app itself). The computer can still sleep when idle.
fn no_app_nap() {
    #[cfg(target_os = "macos")]
    unsafe {
        use objc2::runtime::AnyObject;
        use objc2::{class, msg_send};
        // NSActivityUserInitiatedAllowingIdleSystemSleep
        const OPTIONS: u64 = 0x00FF_FFFF & !(1u64 << 20);
        let info: *mut AnyObject = msg_send![class!(NSProcessInfo), processInfo];
        let reason: *mut AnyObject = msg_send![class!(NSString), stringWithUTF8String: c"Live subtitles and dictation".as_ptr()];
        let token: *mut AnyObject = msg_send![info, beginActivityWithOptions: OPTIONS, reason: reason];
        // Keep the activity for the app's whole life.
        let _: *mut AnyObject = msg_send![token, retain];
    }
    // Windows 11 does the same to background apps ("power throttling" / Efficiency mode): opt out
    // of execution-speed throttling so translation and listening keep up.
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::Threading::{
            GetCurrentProcess, ProcessPowerThrottling, SetProcessInformation, PROCESS_POWER_THROTTLING_CURRENT_VERSION,
            PROCESS_POWER_THROTTLING_EXECUTION_SPEED, PROCESS_POWER_THROTTLING_STATE,
        };
        let state = PROCESS_POWER_THROTTLING_STATE {
            Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
            ControlMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
            StateMask: 0,
        };
        SetProcessInformation(
            GetCurrentProcess(),
            ProcessPowerThrottling,
            &state as *const _ as *const _,
            std::mem::size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32,
        );
    }
}

fn open_setup(target: &tao::event_loop::EventLoopWindowTarget<UserEvent>, proxy: &EventLoopProxy<UserEvent>) -> Option<webwin::WebWindow> {
    let p = proxy.clone();
    webwin::WebWindow::open(target, "Welcome to Hushtype", (560.0, 700.0), include_str!("ui/setup.html"), move |m| {
        let _ = p.send_event(UserEvent::Setup(m));
    })
    .map_err(|e| eprintln!("setup window: {e:#}"))
    .ok()
}

fn open_settings(target: &tao::event_loop::EventLoopWindowTarget<UserEvent>, proxy: &EventLoopProxy<UserEvent>) -> Option<webwin::WebWindow> {
    let p = proxy.clone();
    webwin::WebWindow::open(target, "Hushtype Settings", (760.0, 600.0), include_str!("ui/settings.html"), move |m| {
        let _ = p.send_event(UserEvent::Settings(m));
    })
    .map_err(|e| eprintln!("settings window: {e:#}"))
    .ok()
}

/// Subtitle language choices for the menu and settings: (code, name).
fn subtitle_languages() -> Vec<(String, String)> {
    let mut v = vec![("en".to_string(), "English".to_string()), ("original".to_string(), "As spoken (no translation)".to_string())];
    v.extend(hushtype::translate::LANGUAGES.iter().map(|(c, n)| (c.to_string(), n.to_string())));
    v
}

/// If subtitles are on, stop them and start again (so a new language takes effect now).
fn restart_subtitles(subs: &mut Option<SubsRun>, proxy: &EventLoopProxy<UserEvent>, subs_item: &MenuItem) {
    if let Some(run) = subs.take().filter(|r| !r.stop.load(Ordering::Relaxed)) {
        run.stop.store(true, Ordering::Relaxed);
        let _ = proxy.send_event(UserEvent::Menu(MenuEvent { id: subs_item.id().clone() }));
    }
}

/// Everything the settings page needs to draw itself.
fn settings_payload(cfg: &Config, model_state: &serde_json::Value) -> serde_json::Value {
    let dir = config::models_dir().ok();
    let models: Vec<_> = models::CATALOG
        .iter()
        .map(|m| {
            json!({
                "id": m.id, "label": m.label, "size_mb": m.size_mb,
                "english_only": m.id.ends_with(".en"),
                "downloaded": dir.as_ref().is_some_and(|d| models::path_for(d, m).exists()),
            })
        })
        .collect();
    let platform = if cfg!(target_os = "macos") { "macos" } else if cfg!(windows) { "windows" } else { "linux" };
    let langs: Vec<_> = subtitle_languages().into_iter().map(|(code, name)| json!({"code": code, "name": name})).collect();
    json!({"config": cfg, "models": models, "subtitleLanguages": langs, "platform": platform, "modelStatus": model_state["text"]})
}

/// Bottom of the main screen, 80% wide: where TV subtitles sit.
fn subtitle_rect(target: &tao::event_loop::EventLoopWindowTarget<UserEvent>) -> (f64, f64, f64, f64) {
    let Some(m) = target.primary_monitor() else { return (100.0, 600.0, 1000.0, 220.0) };
    let scale = m.scale_factor();
    let size = m.size().to_logical::<f64>(scale);
    let pos = m.position().to_logical::<f64>(scale);
    let (w, h) = (size.width * 0.8, 220.0);
    (pos.x + (size.width - w) / 2.0, pos.y + size.height - h - 70.0, w, h)
}

fn license_payload(l: &license::State) -> serde_json::Value {
    json!({
        "access": l.access(license::now()),
        "key": l.masked_key(),
        "trial_days": license::TRIAL_DAYS,
        "max_devices": license::MAX_DEVICES,
        "store_ready": !license::PRODUCT_ID.is_empty(),
    })
}

fn access_state() -> serde_json::Value {
    json!({"needed": cfg!(target_os = "macos"), "ok": webwin::accessibility_ok()})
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
    let mut _mic_test: Option<audio::Recorder> = None;
    let mut mic_test_wanted = false;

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
            Cmd::MicTest(on) => {
                _mic_test = None;
                mic_test_wanted = on;
                if on && rec.is_none() {
                    match audio::Recorder::start(level.clone()) {
                        Ok(r) => _mic_test = Some(r),
                        Err(e) => send(Status::Error(format!("{e:#}"))),
                    }
                }
            }
            Cmd::Start => {
                if rec.is_some() || engine.is_none() {
                    continue;
                }
                _mic_test = None; // one microphone stream at a time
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
                if mic_test_wanted {
                    _mic_test = audio::Recorder::start(level.clone()).ok();
                }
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
                        if cfg.keep_history {
                            let _ = history::add(&out);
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
            send(Status::Loading(format!("Downloading {} model… {pct}% of {} MB", m.label, m.size_mb), Some(pct)));
        }
    });
    let path = match path {
        Ok(p) => p,
        Err(e) => {
            send(Status::Error(format!("{e:#}")));
            return None;
        }
    };
    send(Status::Loading(format!("Loading {} model…", m.label), None));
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

/// A microphone in the status colour, used as the tray icon.
fn icon(rgb: [u8; 3]) -> Icon {
    const N: u32 = 44;
    let mut px = Vec::with_capacity((N * N * 4) as usize);
    // Signed distance (in px) to the microphone outline: capsule, cradle arc, stem and base.
    let dist = |x: f32, y: f32| -> f32 {
        let cx = 22.0;
        // Capsule head: x in [15,29], y in [4,26], radius 7.
        let qy = y.clamp(11.0, 19.0);
        let head = ((x - cx).powi(2) + (y - qy).powi(2)).sqrt() - 7.0;
        // Cradle: lower half of a ring centred (22,19), radius 11, 3 px thick.
        let r = ((x - cx).powi(2) + (y - 19.0).powi(2)).sqrt();
        let cradle = if y >= 19.0 { (r - 11.0).abs() - 1.6 } else { f32::MAX };
        // Stem and base.
        let stem = ((x - cx).abs() - 1.6).max((y - 34.5).abs() - 4.5);
        let base = ((x - cx).abs() - 8.0).max((y - 39.5).abs() - 1.6);
        head.min(cradle).min(stem).min(base)
    };
    for y in 0..N {
        for x in 0..N {
            let a = ((0.5 - dist(x as f32 + 0.5, y as f32 + 0.5)).clamp(0.0, 1.0) * 255.0) as u8;
            px.extend_from_slice(&[rgb[0], rgb[1], rgb[2], a]);
        }
    }
    Icon::from_rgba(px, N, N).expect("valid icon")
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
