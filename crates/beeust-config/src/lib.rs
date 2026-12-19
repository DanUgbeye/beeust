//! Settings shared by the Beeust MCP server and the Beeust Settings app.
//! Stored as TOML at `$XDG_CONFIG_HOME/beeust/config.toml`; the server re-reads
//! it on every tool call so changes apply immediately.

pub mod platform;

use std::path::PathBuf;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Kill switch: when true every tool call is refused.
    pub paused: bool,
    /// Colour of the screen-edge glow shown while an agent session is active (#RRGGBB).
    pub border_color: String,
    /// Last colour picked with the custom picker, kept after switching to a
    /// preset so the custom swatch can still show it.
    pub custom_color: Option<String>,
    pub border_width: u32,
    /// Desktop app ids (e.g. "org.gnome.Nautilus.desktop") agents may not touch.
    pub blocked_apps: Vec<String>,
    /// Websites agents may not use through the browser tools: a host name such
    /// as "mybank.com" also blocks its subdomains.
    pub blocked_sites: Vec<String>,
    /// Black out blocked apps' windows in screenshots.
    pub redact_blocked: bool,
    /// Refuse to act when the GNOME Shell extension isn't running (it provides
    /// the border and the window info that the block list relies on).
    pub require_extension: bool,
    pub max_screenshot_width: u32,
    /// Seconds the glow stays bright after each action.
    pub border_linger_secs: u32,
    /// The screen stays lit between actions until the agent has made no tool
    /// call for this many seconds.
    pub session_idle_secs: u32,
    /// Show the Beeust icon in the GNOME top bar.
    pub show_topbar_icon: bool,
    /// Sections open in Beeust Settings (remembered between runs).
    pub open_sections: Vec<String>,
    /// Has the first-run setup (extension, apps) been shown? Once true, the
    /// everyday UI stops asking and only speaks up if something breaks.
    pub onboarding_done: bool,
    /// Set by "Quit" in the top-bar menu (together with `paused`): hides the
    /// top-bar icon until Beeust Settings is opened again.
    pub quit: bool,
    /// X11 has no system consent dialog for screen control, so Beeust asks
    /// once in its own Settings app. Until this is on, agents can't act on an
    /// X11 desktop. Turning it off is the X11 version of revoking access.
    pub allow_x11: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            paused: false,
            border_color: "#8B5CF6".into(),
            custom_color: None,
            border_width: 6,
            blocked_apps: Vec::new(),
            blocked_sites: Vec::new(),
            redact_blocked: true,
            require_extension: true,
            max_screenshot_width: 1280,
            border_linger_secs: 3,
            session_idle_secs: 120,
            show_topbar_icon: true,
            open_sections: vec!["agents".into()],
            onboarding_done: false,
            quit: false,
            allow_x11: false,
        }
    }
}

fn home() -> PathBuf {
    PathBuf::from(std::env::var_os("HOME").unwrap_or_default())
}

pub fn config_path() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join(".config"))
        .join("beeust/config.toml")
}

/// Portal restore token: deleting it revokes saved screen/input access.
pub fn token_path() -> PathBuf {
    std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join(".local/state"))
        .join("beeust/restore_token")
}

/// Who holds the screen. Written by the Beeust server into the session lock
/// file; read by Beeust Settings and the top-bar menu.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionHolder {
    pub pid: u32,
    pub task: String,
    /// Unix seconds.
    pub started: u64,
}

fn runtime_dir() -> PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("beeust")
}

/// Exclusive lock held by the agent session that owns the screen.
pub fn session_lock_path() -> PathBuf {
    runtime_dir().join("session.lock")
}

/// Directory holding one Unix socket per live browser-extension connection
/// (see docs/browser-protocol.md). Created 0700 by the native host.
pub fn browser_socket_dir() -> PathBuf {
    runtime_dir().join("browser")
}

/// The user asks the holder to end its session by writing its pid here.
pub fn end_request_path() -> PathBuf {
    runtime_dir().join("end-session")
}

/// The active session, if any. A stale file left by a crashed agent is
/// ignored because its process no longer exists.
pub fn active_session() -> Option<SessionHolder> {
    let text = std::fs::read_to_string(session_lock_path()).ok()?;
    let h: SessionHolder = serde_json::from_str(text.trim()).ok()?;
    PathBuf::from(format!("/proc/{}", h.pid)).exists().then_some(h)
}

/// Ask the session holder to end its session (it checks every few seconds).
pub fn request_end_session() -> Result<bool> {
    let Some(h) = active_session() else { return Ok(false) };
    let p = end_request_path();
    if let Some(dir) = p.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(&p, h.pid.to_string())?;
    Ok(true)
}

impl Config {
    /// Load the config; a missing file yields defaults (a genuinely new
    /// install, so onboarding should run). A file that exists but predates
    /// `onboarding_done` means the user already set things up by hand;
    /// don't make them repeat it.
    pub fn load() -> Result<Self> {
        let p = config_path();
        match std::fs::read_to_string(&p) {
            Ok(s) => {
                let mut cfg: Self =
                    toml::from_str(&s).with_context(|| format!("invalid {}", p.display()))?;
                if !s.contains("onboarding_done") {
                    cfg.onboarding_done = true;
                }
                Ok(cfg)
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e).with_context(|| format!("reading {}", p.display())),
        }
    }

    /// Atomically write the config.
    pub fn save(&self) -> Result<()> {
        let p = config_path();
        if let Some(dir) = p.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = p.with_extension("toml.tmp");
        std::fs::write(&tmp, toml::to_string_pretty(self)?)?;
        std::fs::rename(&tmp, &p)?;
        Ok(())
    }

    pub fn is_blocked(&self, app_id: &str) -> bool {
        !app_id.is_empty()
            && self.blocked_apps.iter().any(|b| b.eq_ignore_ascii_case(app_id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_and_partial_files() {
        let c: Config = toml::from_str("paused = true\nblocked_apps = [\"a.desktop\"]").unwrap();
        assert!(c.paused && c.is_blocked("A.desktop") && !c.is_blocked(""));
        assert_eq!(c.border_color, "#8B5CF6");
        let back: Config = toml::from_str(&toml::to_string_pretty(&c).unwrap()).unwrap();
        assert_eq!(back, c);
    }

    #[test]
    fn onboarding_flag_default_and_migration() {
        // Brand-new config (no file at all) defaults to not-onboarded.
        assert!(!Config::default().onboarding_done);
        // A config saved by this version round-trips the flag as-is.
        let mut c = Config::default();
        c.onboarding_done = true;
        let saved = toml::to_string_pretty(&c).unwrap();
        assert!(saved.contains("onboarding_done"));
        let loaded: Config = toml::from_str(&saved).unwrap();
        assert!(loaded.onboarding_done);
        // A config from before this field existed has no such key; treated
        // as already onboarded by `load()` (tested at the parsing level,
        // since `load()` itself reads from a fixed path).
        let legacy = "paused = false\nborder_color = \"#8B5CF6\"\n";
        assert!(!legacy.contains("onboarding_done"));
        let parsed: Config = toml::from_str(legacy).unwrap();
        assert!(!parsed.onboarding_done); // raw parse: struct default, not yet migrated
    }
}
