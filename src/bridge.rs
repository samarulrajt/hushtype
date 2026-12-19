//! Local translation service for the Hushtype browser extension.
//!
//! Listens on 127.0.0.1 only. The extension sends a film's subtitle lines (taken from the
//! streaming site's own subtitle file) and gets them back translated, offline, ahead of
//! playback, so translated subtitles appear exactly on time.
//!
//! GET  /status     → {"app":"hushtype","version":…,"translator":"idle|downloading|loading|ready|failed",…}
//! POST /translate  {"to":"ta","lines":["…"],"style":"spoken"|"formal"} → 200 {"lines":["…"]}, or 202 while the model is
//!                  being downloaded/loaded (call again), 402 when the trial has ended.

use hushtype::{config, license, models, translate};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::Read;
use std::sync::{Arc, Mutex};
use tiny_http::{Header, Method, Request, Response, Server};

pub const PORT: u16 = 47321;
/// Most lines per request, and longest line we translate.
const MAX_LINES: usize = 20;
const MAX_CHARS: usize = 500;

enum Tr {
    Idle,
    Downloading(u64),
    Loading,
    Ready(Box<translate::Translator>),
    Failed(String),
}

/// Start the service on its own thread. Logs and gives up if the port is taken.
pub fn start() {
    let server = match Server::http(("127.0.0.1", PORT)) {
        Ok(s) => s,
        Err(e) => return eprintln!("extension bridge: port {PORT} unavailable: {e}"),
    };
    eprintln!("extension bridge on 127.0.0.1:{PORT}");
    std::thread::spawn(move || {
        let state = Arc::new(Mutex::new(Tr::Idle));
        let mut cache: HashMap<(String, String), String> = HashMap::new();
        for req in server.incoming_requests() {
            handle(req, &state, &mut cache);
        }
    });
}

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

fn translator_state(tr: &Tr) -> Value {
    match tr {
        Tr::Idle => json!({"translator": "idle"}),
        Tr::Downloading(p) => json!({"translator": "downloading", "pct": p, "size_mb": translate::MODEL.size_mb}),
        Tr::Loading => json!({"translator": "loading"}),
        Tr::Ready(_) => json!({"translator": "ready"}),
        Tr::Failed(e) => json!({"translator": "failed", "error": e}),
    }
}

fn handle(mut req: Request, state: &Arc<Mutex<Tr>>, cache: &mut HashMap<(String, String), String>) {
    if !allowed(&req) {
        return reply(req, 403, json!({"error": "not allowed"}));
    }
    let path = req.url().split('?').next().unwrap_or("").to_string();
    match (req.method().clone(), path.as_str()) {
        (Method::Options, _) => reply(req, 204, json!(null)),
        (Method::Get, "/status") => {
            let access = license::load().access(license::now());
            let mut s = translator_state(&state.lock().unwrap());
            s["app"] = json!("hushtype");
            s["version"] = json!(env!("CARGO_PKG_VERSION"));
            s["can_use"] = json!(access.can_dictate());
            s["license"] = json!(access.label());
            reply(req, 200, s)
        }
        (Method::Post, "/translate") => {
            let mut body = String::new();
            if req.as_reader().take(256 * 1024).read_to_string(&mut body).is_err() {
                return reply(req, 400, json!({"error": "bad body"}));
            }
            let v: Value = serde_json::from_str(&body).unwrap_or_default();
            let to = v["to"].as_str().unwrap_or("").to_string();
            let formal = v["style"].as_str() == Some("formal");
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
            let access = license::load().access(license::now());
            if !access.can_dictate() {
                return reply(req, 402, json!({"error": "Your Hushtype free trial has ended. Open Hushtype to buy or enter a license key."}));
            }
            let mut tr = state.lock().unwrap();
            match &mut *tr {
                Tr::Ready(t) => {
                    let mut out = Vec::with_capacity(lines.len());
                    for line in &lines {
                        let key = (to.clone(), line.clone());
                        let text = match cache.get(&key) {
                            Some(c) => c.clone(),
                            None => {
                                let t = t.translate(line, &to).unwrap_or_else(|e| {
                                    eprintln!("translate: {e:#}");
                                    String::new()
                                });
                                cache.insert(key, t.clone());
                                t
                            }
                        };
                        out.push(if formal { text } else { hushtype::spoken::spoken(&to, &text) });
                    }
                    drop(tr);
                    reply(req, 200, json!({"lines": out}))
                }
                Tr::Idle | Tr::Failed(_) => {
                    *tr = Tr::Downloading(0);
                    drop(tr);
                    let s = state.clone();
                    std::thread::spawn(move || load(s));
                    reply(req, 202, json!({"translator": "loading"}))
                }
                other => {
                    let s = translator_state(other);
                    drop(tr);
                    reply(req, 202, s)
                }
            }
        }
        _ => reply(req, 404, json!({"error": "not found"})),
    }
}

/// Download (first time) and load the translator, updating `state` as it goes.
fn load(state: Arc<Mutex<Tr>>) {
    let result = (|| -> anyhow::Result<translate::Translator> {
        let dir = config::models_dir()?;
        let s = state.clone();
        let weights = models::ensure(&dir, &translate::MODEL, |done, total| {
            if total > 0 {
                *s.lock().unwrap() = Tr::Downloading(done * 100 / total);
            }
        })?;
        let vocab = models::ensure(&dir, &translate::TOKENIZER, |_, _| {})?;
        *state.lock().unwrap() = Tr::Loading;
        translate::Translator::load(&weights, &vocab)
    })();
    *state.lock().unwrap() = match result {
        Ok(t) => Tr::Ready(Box::new(t)),
        Err(e) => {
            eprintln!("extension bridge: translator failed: {e:#}");
            Tr::Failed(format!("{e:#}"))
        }
    };
}
