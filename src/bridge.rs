//! Local service for the Hushtype browser extension, and the one translator the whole app shares.
//!
//! Listens on 127.0.0.1 only.
//!
//! GET  /status     → {"app":"hushtype","version":…,"translator":"idle|downloading|loading|ready|failed",…}
//! POST /translate  {"to":"ta","lines":["…"],"style":"spoken"|"formal"} → 200 {"lines":["…"]}, or 202 while the model is
//!                  being downloaded/loaded (call again), 402 when the trial has ended.
//!                  For videos whose subtitles the site sends: translated ahead of playback.
//! POST /listen     {"to":"ta","style":"spoken","since":0} → {"state":"starting|listening|error","status":…,
//!                  "events":[{"id":1,"kind":"draft|line","text":"…"}],"next":2}
//!                  For videos without subtitles: the app listens to what the computer plays and
//!                  returns what is said, translated, as it is said. Each call keeps listening on;
//!                  it stops a few seconds after the calls stop.

use crate::subtitles::{self, SubMsg};
use hushtype::{config, gemma, license, models, translate};
use serde_json::{Value, json};
use std::collections::{HashMap, VecDeque};
use std::io::Read;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};
use tiny_http::{Header, Method, Request, Response, Server};

pub const PORT: u16 = 47321;
/// Most lines per request, and longest line we translate.
const MAX_LINES: usize = 20;
const MAX_CHARS: usize = 500;
/// Listening stops this long after the extension's last call (tab closed, video paused…).
const LISTEN_IDLE: Duration = Duration::from_secs(4);

enum Tr {
    Idle,
    Downloading(u64),
    Loading,
    Ready(Box<gemma::Gemma>),
    Failed(String),
}

static TR: LazyLock<Mutex<Tr>> = LazyLock::new(|| Mutex::new(Tr::Idle));
/// (language, spoken style, English line) → translation.
static CACHE: LazyLock<Mutex<HashMap<(String, bool, String), String>>> = LazyLock::new(Default::default);

/// Start the service on its own thread. Logs and gives up if the port is taken.
pub fn start() {
    let server = match Server::http(("127.0.0.1", PORT)) {
        Ok(s) => s,
        Err(e) => return eprintln!("extension bridge: port {PORT} unavailable: {e}"),
    };
    eprintln!("extension bridge on 127.0.0.1:{PORT}");
    std::thread::spawn(move || {
        // Each request on its own thread: a long translation never holds up listening.
        for req in server.incoming_requests() {
            std::thread::spawn(move || handle(req));
        }
    });
}

// ---------- the shared translator ----------

/// Start loading the translator if nobody has yet. Returns its state now.
fn kick() -> Value {
    let mut tr = TR.lock().unwrap();
    if matches!(*tr, Tr::Idle | Tr::Failed(_)) {
        *tr = Tr::Downloading(0);
        std::thread::spawn(load);
    }
    translator_state(&tr)
}

/// Wait until the translator is loaded (downloading it the first time), reporting progress.
pub fn ensure_translator(progress: impl Fn(&str)) -> Result<(), String> {
    kick();
    let mut last = String::new();
    loop {
        let msg = match &*TR.lock().unwrap() {
            Tr::Ready(_) => return Ok(()),
            Tr::Failed(e) => return Err(format!("Could not load the translator: {e}")),
            Tr::Downloading(p) => format!("Downloading the translation model… {p}% of {} MB (one time)", gemma::MODEL.size_mb),
            Tr::Loading | Tr::Idle => "Getting the translator ready… (the very first time takes about a minute)".to_string(),
        };
        if msg != last {
            progress(&msg);
            last = msg;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

/// Translate one line (cached). None while the translator isn't loaded.
pub fn translate_line(line: &str, to: &str, spoken: bool) -> Option<String> {
    let key = (to.to_string(), spoken, line.to_string());
    let cached = CACHE.lock().unwrap().get(&key).cloned();
    let text = match cached {
        Some(c) => c,
        None => {
            let mut tr = TR.lock().unwrap();
            let Tr::Ready(t) = &mut *tr else { return None };
            let name = translate::language_name(to).unwrap_or("English");
            let text = t.translate(line, to, name, spoken).unwrap_or_else(|e| {
                eprintln!("translate: {e:#}");
                String::new()
            });
            drop(tr);
            CACHE.lock().unwrap().insert(key, text.clone());
            text
        }
    };
    Some(if spoken { hushtype::spoken::spoken(to, &text) } else { text })
}

/// Download (first time) and load the translator, updating the state as it goes.
fn load() {
    let result = (|| -> anyhow::Result<gemma::Gemma> {
        let dir = config::models_dir()?;
        let vocab = models::ensure(&dir, &gemma::TOKENIZER, |_, _| {})?;
        let weights = models::ensure(&dir, &gemma::MODEL, |done, total| {
            if total > 0 {
                *TR.lock().unwrap() = Tr::Downloading(done * 100 / total);
            }
        })?;
        *TR.lock().unwrap() = Tr::Loading;
        let mut g = gemma::Gemma::load(&weights, &vocab)?;
        // The first line is slow (the graphics chip prepares, the instructions are read): do it now
        // for the language the viewer uses, so their first subtitle isn't late.
        let started = Instant::now();
        let lang = config::Config::load().map(|c| c.subtitle_language).unwrap_or_default();
        let lang = if translate::language_name(&lang).is_some() { lang } else { "ta".to_string() };
        g.translate("Hello.", &lang, translate::language_name(&lang).unwrap_or("Tamil"), true)?;
        eprintln!("translator ready ({lang} warmed up in {:.1}s)", started.elapsed().as_secs_f32());
        Ok(g)
    })();
    *TR.lock().unwrap() = match result {
        Ok(t) => Tr::Ready(Box::new(t)),
        Err(e) => {
            eprintln!("extension bridge: translator failed: {e:#}");
            Tr::Failed(format!("{e:#}"))
        }
    };
}

fn translator_state(tr: &Tr) -> Value {
    match tr {
        Tr::Idle => json!({"translator": "idle"}),
        Tr::Downloading(p) => json!({"translator": "downloading", "pct": p, "size_mb": gemma::MODEL.size_mb}),
        Tr::Loading => json!({"translator": "loading"}),
        Tr::Ready(_) => json!({"translator": "ready"}),
        Tr::Failed(e) => json!({"translator": "failed", "error": e}),
    }
}

// ---------- listening ----------

#[derive(Default)]
struct Heard {
    next: u64,
    events: VecDeque<(u64, &'static str, String)>,
    status: String,
    error: Option<String>,
    listening: bool,
}

struct Listener {
    to: String,
    spoken: bool,
    stop: Arc<AtomicBool>,
    heard: Arc<Mutex<Heard>>,
    last_call: Arc<Mutex<Instant>>,
    done: Arc<AtomicBool>,
}

static LISTENER: LazyLock<Mutex<Option<Listener>>> = LazyLock::new(|| Mutex::new(None));

fn listen(to: &str, spoken: bool, since: u64) -> Value {
    let mut slot = LISTENER.lock().unwrap();
    let reuse = slot.as_ref().is_some_and(|l| l.to == to && l.spoken == spoken && !l.done.load(Ordering::Relaxed));
    if !reuse {
        if let Some(old) = slot.take() {
            old.stop.store(true, Ordering::Relaxed);
        }
        *slot = Some(start_listener(to, spoken));
    }
    let l = slot.as_ref().unwrap();
    *l.last_call.lock().unwrap() = Instant::now();
    let h = l.heard.lock().unwrap();
    let events: Vec<Value> = h
        .events
        .iter()
        .filter(|(id, _, _)| *id >= since)
        .map(|(id, kind, text)| json!({"id": id, "kind": kind, "text": text}))
        .collect();
    let state = if h.error.is_some() { "error" } else if h.listening { "listening" } else { "starting" };
    json!({"state": state, "status": h.status, "error": h.error, "events": events, "next": h.next})
}

fn start_listener(to: &str, spoken: bool) -> Listener {
    let cfg = config::Config::load().unwrap_or_default();
    let stop = Arc::new(AtomicBool::new(false));
    let heard = Arc::new(Mutex::new(Heard { next: 1, ..Default::default() }));
    let last_call = Arc::new(Mutex::new(Instant::now()));
    let done = Arc::new(AtomicBool::new(false));
    eprintln!("bridge: listening, into {to}");
    {
        let (stop, heard, done, to) = (stop.clone(), heard.clone(), done.clone(), to.to_string());
        std::thread::spawn(move || {
            let push = |kind: &'static str, text: String| {
                let mut h = heard.lock().unwrap();
                let id = h.next;
                h.next += 1;
                h.events.push_back((id, kind, text));
                while h.events.len() > 40 {
                    h.events.pop_front();
                }
            };
            subtitles::run(cfg.subtitle_model, cfg.subtitle_draft_model, to, Some(spoken), stop, |m| match m {
                SubMsg::Line(t) => push("line", t),
                SubMsg::Draft(t) => push("draft", t),
                SubMsg::Status(s) => {
                    let mut h = heard.lock().unwrap();
                    h.listening |= s.starts_with("Subtitles on");
                    h.status = s;
                }
                SubMsg::Error(e) => heard.lock().unwrap().error = Some(e),
                SubMsg::Close => {}
            });
            done.store(true, Ordering::Relaxed);
            eprintln!("bridge: stopped listening");
        });
    }
    {
        // Stop when the extension stops asking.
        let (stop, last_call, done) = (stop.clone(), last_call.clone(), done.clone());
        std::thread::spawn(move || {
            while !done.load(Ordering::Relaxed) && !stop.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(500));
                if last_call.lock().unwrap().elapsed() > LISTEN_IDLE {
                    stop.store(true, Ordering::Relaxed);
                }
            }
        });
    }
    Listener { to: to.to_string(), spoken, stop, heard, last_call, done }
}

// ---------- requests ----------

fn header<'a>(req: &'a Request, name: &'static str) -> Option<&'a str> {
    req.headers().iter().find(|h| h.field.equiv(name)).map(|h| h.value.as_str())
}

/// Only the extension (or local tools without an Origin) may call us: web pages can't, and a
/// foreign Host header (DNS rebinding) is refused.
fn allowed(req: &Request) -> bool {
    let host_ok = header(req, "Host").is_some_and(|h| h == format!("127.0.0.1:{PORT}") || h == format!("localhost:{PORT}"));
    let origin_ok = header(req, "Origin").is_none_or(|o| o.starts_with("chrome-extension://"));
    host_ok && origin_ok
}

fn reply(req: Request, status: u16, body: Value) {
    let mut r = Response::from_string(body.to_string()).with_status_code(status);
    r.add_header(Header::from_bytes("Content-Type", "application/json").unwrap());
    if let Some(o) = header(&req, "Origin").filter(|o| o.starts_with("chrome-extension://")) {
        r.add_header(Header::from_bytes("Access-Control-Allow-Origin", o).unwrap());
        r.add_header(Header::from_bytes("Access-Control-Allow-Headers", "content-type").unwrap());
    }
    let _ = req.respond(r);
}

fn body(req: &mut Request) -> Option<Value> {
    let mut s = String::new();
    req.as_reader().take(256 * 1024).read_to_string(&mut s).ok()?;
    serde_json::from_str(&s).ok()
}

const TRIAL_OVER: &str = "Your Hushtype free trial has ended. Open Hushtype to buy or enter a license key.";

fn handle(mut req: Request) {
    if !allowed(&req) {
        return reply(req, 403, json!({"error": "not allowed"}));
    }
    let path = req.url().split('?').next().unwrap_or("").to_string();
    match (req.method().clone(), path.as_str()) {
        (Method::Options, _) => reply(req, 204, json!(null)),
        (Method::Get, "/status") => {
            let access = license::load().access(license::now());
            let mut s = translator_state(&TR.lock().unwrap());
            s["app"] = json!("hushtype");
            s["version"] = json!(env!("CARGO_PKG_VERSION"));
            s["can_use"] = json!(access.can_dictate());
            s["license"] = json!(access.label());
            reply(req, 200, s)
        }
        (Method::Post, "/translate") => {
            let Some(v) = body(&mut req) else { return reply(req, 400, json!({"error": "bad body"})) };
            let to = v["to"].as_str().unwrap_or("").to_string();
            let spoken = v["style"].as_str() != Some("formal");
            let lines: Vec<String> = v["lines"]
                .as_array()
                .map(|a| a.iter().map(|l| l.as_str().unwrap_or("").chars().take(MAX_CHARS).collect()).collect())
                .unwrap_or_default();
            if translate::language_name(&to).is_none() && to != "en" {
                return reply(req, 400, json!({"error": format!("Unknown language \"{to}\"")}));
            }
            if lines.is_empty() || lines.len() > MAX_LINES {
                return reply(req, 400, json!({"error": format!("Send 1 to {MAX_LINES} lines")}));
            }
            if !license::load().access(license::now()).can_dictate() {
                return reply(req, 402, json!({"error": TRIAL_OVER}));
            }
            let state = kick();
            if state["translator"] != "ready" {
                return reply(req, 202, state);
            }
            let started = Instant::now();
            let mut out = Vec::with_capacity(lines.len());
            for line in &lines {
                match translate_line(line, &to, spoken) {
                    Some(t) => out.push(t),
                    None => return reply(req, 202, kick()),
                }
            }
            eprintln!("bridge: {} lines into {to} in {:.1}s", lines.len(), started.elapsed().as_secs_f32());
            reply(req, 200, json!({"lines": out}))
        }
        (Method::Post, "/listen") => {
            let Some(v) = body(&mut req) else { return reply(req, 400, json!({"error": "bad body"})) };
            let to = v["to"].as_str().unwrap_or("en").to_string();
            if translate::language_name(&to).is_none() && to != "en" {
                return reply(req, 400, json!({"error": format!("Unknown language \"{to}\"")}));
            }
            if !license::load().access(license::now()).can_dictate() {
                return reply(req, 402, json!({"error": TRIAL_OVER}));
            }
            let spoken = v["style"].as_str() != Some("formal");
            let since = v["since"].as_u64().unwrap_or(0);
            reply(req, 200, listen(&to, spoken, since))
        }
        _ => reply(req, 404, json!({"error": "not found"})),
    }
}
