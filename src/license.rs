//! Free trial and Gumroad license keys.
//!
//! - The trial starts the first time the app runs and lasts TRIAL_DAYS.
//! - A key is checked once against Gumroad's license API when the user activates it, then
//!   re-checked quietly every RECHECK_DAYS. Dictation itself never needs the internet: if a
//!   re-check can't reach Gumroad the app keeps working; only a refunded, disputed or
//!   unknown key is removed.
//! - Gumroad counts activations; a key works on up to MAX_DEVICES computers.

use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

pub const TRIAL_DAYS: u64 = 14;
pub const RECHECK_DAYS: u64 = 30;
pub const MAX_DEVICES: u64 = 5;
const DAY: u64 = 86_400;

/// Gumroad product id; override with HUSHTYPE_GUMROAD_PRODUCT_ID when building.
pub const PRODUCT_ID: &str = match option_env!("HUSHTYPE_GUMROAD_PRODUCT_ID") {
    Some(s) => s,
    None => "5Jid7TbOYVRnYd0qBQnFgQ==",
};
/// Where "Buy" goes.
pub const BUY_URL: &str = match option_env!("HUSHTYPE_BUY_URL") {
    Some(s) => s,
    None => "https://ideatoreels.gumroad.com/l/fqvil",
};
const VERIFY_URL: &str = "https://api.gumroad.com/v2/licenses/verify";

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct State {
    /// Seconds since 1970 when the app first ran.
    pub first_run: u64,
    pub key: Option<String>,
    /// When Gumroad last confirmed the key.
    pub verified_at: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Access {
    Trial { days_left: u64 },
    Licensed,
    Expired,
}

impl Access {
    pub fn can_dictate(&self) -> bool {
        !matches!(self, Access::Expired)
    }

    /// Short text for the tray menu.
    pub fn label(&self) -> String {
        match self {
            Access::Trial { days_left: 1 } => "Free trial: last day — Buy…".into(),
            Access::Trial { days_left } => format!("Free trial: {days_left} days left — Buy…"),
            Access::Licensed => "Licensed — thank you!".into(),
            Access::Expired => "Trial ended — Buy or enter key…".into(),
        }
    }
}

pub fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

impl State {
    pub fn access(&self, now: u64) -> Access {
        if self.key.is_some() {
            return Access::Licensed;
        }
        let used = now.saturating_sub(self.first_run) / DAY;
        if used < TRIAL_DAYS { Access::Trial { days_left: TRIAL_DAYS - used } } else { Access::Expired }
    }

    pub fn needs_recheck(&self, now: u64) -> bool {
        self.key.is_some() && now.saturating_sub(self.verified_at) >= RECHECK_DAYS * DAY
    }

    /// The key with all but the last block hidden, for display.
    pub fn masked_key(&self) -> Option<String> {
        self.key.as_ref().map(|k| {
            let tail: String = k.chars().rev().take(8).collect::<Vec<_>>().into_iter().rev().collect();
            format!("••••-••••-{tail}")
        })
    }
}

fn path() -> Result<PathBuf> {
    Ok(crate::config::dirs()?.data_dir().join("license.json"))
}

/// Load the state, starting the trial clock on first run.
pub fn load() -> State {
    let mut s: State = path()
        .ok()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    if s.first_run == 0 {
        s.first_run = now();
        let _ = save(&s);
    }
    s
}

pub fn save(s: &State) -> Result<()> {
    let p = path()?;
    std::fs::create_dir_all(p.parent().unwrap())?;
    std::fs::write(p, serde_json::to_string_pretty(s)?)?;
    Ok(())
}

/// What Gumroad said about a key.
#[derive(Debug, PartialEq)]
pub enum Verdict {
    Valid { uses: u64 },
    /// The key doesn't exist, or the sale was refunded, disputed or charged back.
    Invalid(String),
}

/// Read Gumroad's /licenses/verify reply.
pub fn parse_verify(status: u16, body: &str) -> Result<Verdict> {
    let v: serde_json::Value = serde_json::from_str(body)
        .map_err(|_| anyhow::anyhow!("Gumroad sent an unexpected reply (HTTP {status})"))?;
    if v["success"].as_bool() != Some(true) {
        if status == 404 || status == 200 {
            let msg = v["message"].as_str().unwrap_or("That license key wasn't recognised.");
            return Ok(Verdict::Invalid(msg.to_string()));
        }
        anyhow::bail!("Gumroad couldn't check the key right now (HTTP {status}). Try again in a minute.");
    }
    let p = &v["purchase"];
    for (field, why) in [("refunded", "refunded"), ("chargebacked", "charged back"), ("disputed", "disputed")] {
        if p[field].as_bool() == Some(true) {
            return Ok(Verdict::Invalid(format!("This purchase was {why}, so the key no longer works.")));
        }
    }
    for f in ["subscription_ended_at", "subscription_cancelled_at", "subscription_failed_at"] {
        if p[f].as_str().is_some_and(|s| !s.is_empty()) {
            return Ok(Verdict::Invalid("This subscription has ended.".into()));
        }
    }
    Ok(Verdict::Valid { uses: v["uses"].as_u64().unwrap_or(0) })
}

/// Ask Gumroad about a key. `count` adds one to the key's activation count.
pub fn verify(key: &str, count: bool) -> Result<Verdict> {
    if PRODUCT_ID.is_empty() {
        anyhow::bail!("This build has no store product set, so keys can't be checked yet.");
    }
    let mut resp = ureq::post(VERIFY_URL)
        .config()
        .http_status_as_error(false)
        .build()
        .send_form([
            ("product_id", PRODUCT_ID),
            ("license_key", key.trim()),
            ("increment_uses_count", if count { "true" } else { "false" }),
        ])
        .map_err(|e| anyhow::anyhow!("Couldn't reach Gumroad to check the key ({e}). Check your internet connection."))?;
    let status = resp.status().as_u16();
    let body = resp.body_mut().read_to_string()?;
    parse_verify(status, &body)
}

/// Activate a key on this computer. Returns the new state on success, or a message for the user.
pub fn activate(mut s: State, key: &str) -> Result<State, String> {
    let key = key.trim();
    if key.is_empty() {
        return Err("Paste your license key first.".into());
    }
    match verify(key, true) {
        Ok(Verdict::Valid { uses }) if uses > MAX_DEVICES => Err(format!(
            "This key is already active on {MAX_DEVICES} computers. Reply to your Gumroad receipt email to reset it."
        )),
        Ok(Verdict::Valid { .. }) => {
            s.key = Some(key.to_string());
            s.verified_at = now();
            save(&s).map_err(|e| format!("Couldn't save the license: {e:#}"))?;
            Ok(s)
        }
        Ok(Verdict::Invalid(m)) => Err(m),
        Err(e) => Err(format!("{e:#}")),
    }
}

/// Quiet periodic check. Network trouble changes nothing; a dead key is removed.
pub fn recheck(mut s: State) -> State {
    let Some(key) = s.key.clone() else { return s };
    match verify(&key, false) {
        Ok(Verdict::Valid { .. }) => s.verified_at = now(),
        Ok(Verdict::Invalid(_)) => s.key = None,
        Err(_) => return s,
    }
    let _ = save(&s);
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trial_counts_down_then_expires() {
        let s = State { first_run: 1_000_000, ..Default::default() };
        assert_eq!(s.access(1_000_000), Access::Trial { days_left: 14 });
        assert_eq!(s.access(1_000_000 + 13 * DAY + 5), Access::Trial { days_left: 1 });
        assert_eq!(s.access(1_000_000 + 14 * DAY), Access::Expired);
        // A clock set back before first run doesn't break anything.
        assert_eq!(s.access(0), Access::Trial { days_left: 14 });
    }

    #[test]
    fn key_unlocks_and_rechecks_monthly() {
        let s = State { first_run: 0, key: Some("85DB562A-C11D4B06-A2335A6B-8C079166".into()), verified_at: 100 };
        assert_eq!(s.access(999 * DAY), Access::Licensed);
        assert!(!s.needs_recheck(100 + DAY));
        assert!(s.needs_recheck(100 + RECHECK_DAYS * DAY));
        assert_eq!(s.masked_key().unwrap(), "••••-••••-8C079166");
    }

    #[test]
    fn gumroad_replies() {
        let ok = r#"{"success":true,"uses":2,"purchase":{"refunded":false,"chargebacked":false,"disputed":false,"subscription_ended_at":null}}"#;
        assert_eq!(parse_verify(200, ok).unwrap(), Verdict::Valid { uses: 2 });
        let refunded = r#"{"success":true,"uses":1,"purchase":{"refunded":true}}"#;
        assert!(matches!(parse_verify(200, refunded).unwrap(), Verdict::Invalid(m) if m.contains("refunded")));
        let unknown = r#"{"success":false,"message":"That license does not exist for the provided product."}"#;
        assert!(matches!(parse_verify(404, unknown).unwrap(), Verdict::Invalid(m) if m.contains("does not exist")));
        assert!(parse_verify(500, r#"{"success":false}"#).is_err());
        assert!(parse_verify(502, "<html>").is_err());
    }
}
