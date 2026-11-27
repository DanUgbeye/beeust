//! Registers Beeust as a native-messaging host with the browsers found on this
//! computer, so the Beeust browser extension can reach the `beeust` binary.
//! Part of `beeust install` / `uninstall` / `status`.
//!
//! A browser only starts a native host that a manifest file names, in a folder
//! it chooses. The file says which binary to run and which extension may talk
//! to it: Chromium browsers match the extension's ID, Firefox its add-on id.
//! Only browsers that are already installed are touched; a file that is not
//! ours is never overwritten or removed.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde_json::{Value, json};

/// The name the extension connects to (`connectNative`).
pub const HOST_NAME: &str = "dev.beeust.browser";

/// Extension IDs allowed to start the host. The first is the one every build
/// distributed on GitHub has (it is pinned by the key in the extension's
/// manifest); IDs the Chrome Web Store assigns are added here when a store
/// build exists.
const CHROME_EXTENSION_IDS: &[&str] = &["opkofllfnbfhjfjmgojogmenedhphgch"];
const FIREFOX_EXTENSION_ID: &str = "browser@beeust.dev";

#[derive(Clone, Copy, PartialEq, Debug)]
enum Family {
    Chromium,
    Firefox,
}

pub struct Browser {
    pub id: &'static str,
    pub name: &'static str,
    family: Family,
    /// Exists ⇒ the browser is installed for this user.
    detect: PathBuf,
    /// The folder it reads native-messaging manifests from.
    dir: PathBuf,
}

impl Browser {
    pub fn detect_exists(&self) -> bool {
        self.detect.exists()
    }

    pub fn manifest_path(&self) -> PathBuf {
        self.dir.join(format!("{HOST_NAME}.json"))
    }
}

/// Browsers Beeust knows how to register with, for a user whose home folder
/// and config folder are given (so tests can use a scratch folder).
pub fn browsers_in(home: &Path, config: &Path) -> Vec<Browser> {
    let chromium = |id, name, base: PathBuf| Browser {
        id,
        name,
        family: Family::Chromium,
        dir: base.join("NativeMessagingHosts"),
        detect: base,
    };
    vec![
        chromium("chrome", "Google Chrome", config.join("google-chrome")),
        chromium("chromium", "Chromium", config.join("chromium")),
        chromium("edge", "Microsoft Edge", config.join("microsoft-edge")),
        chromium("brave", "Brave", config.join("BraveSoftware/Brave-Browser")),
        Browser {
            id: "firefox",
            name: "Firefox",
            family: Family::Firefox,
            detect: home.join(".mozilla"),
            dir: home.join(".mozilla/native-messaging-hosts"),
        },
    ]
}

pub fn browsers() -> Vec<Browser> {
    let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    let config = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).unwrap_or_else(|| home.join(".config"));
    browsers_in(&home, &config)
}

/// The manifest a browser reads to find and start the host.
fn manifest(family: Family, bin: &str) -> Value {
    let mut m = json!({
        "name": HOST_NAME,
        "description": "Beeust browser control",
        "path": bin,
        "type": "stdio",
    });
    match family {
        Family::Chromium => {
            m["allowed_origins"] = CHROME_EXTENSION_IDS.iter().map(|id| format!("chrome-extension://{id}/")).collect();
        }
        Family::Firefox => m["allowed_extensions"] = json!([FIREFOX_EXTENSION_ID]),
    }
    m
}

/// Whether a manifest file on disk is Beeust's (so it is safe to replace or delete).
fn is_ours(path: &Path) -> bool {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .is_some_and(|v| v["name"] == HOST_NAME)
}

/// Register, or with `uninstall` remove, the host for one browser.
pub fn apply(b: &Browser, bin: &str, uninstall: bool, dry: bool) -> Result<String> {
    let path = b.manifest_path();
    if uninstall {
        if !path.exists() {
            return Ok("not registered".into());
        }
        if !is_ours(&path) {
            bail!("{} is not Beeust's, so it was left alone", path.display());
        }
        if !dry {
            std::fs::remove_file(&path).with_context(|| format!("removing {}", path.display()))?;
        }
        return Ok(format!("{} {}", if dry { "would remove" } else { "removed" }, path.display()));
    }

    if path.exists() && !is_ours(&path) {
        bail!("{} exists and is not Beeust's, so it was left alone", path.display());
    }
    let want = serde_json::to_string_pretty(&manifest(b.family, bin))? + "\n";
    if std::fs::read_to_string(&path).is_ok_and(|have| have == want) {
        return Ok(format!("already registered ({})", path.display()));
    }
    if !dry {
        std::fs::create_dir_all(&b.dir).with_context(|| format!("creating {}", b.dir.display()))?;
        let tmp = path.with_extension("json.beeust-tmp");
        std::fs::write(&tmp, want)?;
        std::fs::rename(&tmp, &path)?;
    }
    Ok(format!("{} {}", if dry { "would write" } else { "registered" }, path.display()))
}

/// One line per browser for `beeust status`.
pub fn status_line(b: &Browser, bin: &str) -> String {
    if !b.detect.exists() {
        return format!("· {:<18} not installed", b.name);
    }
    let path = b.manifest_path();
    let state = if !path.exists() {
        "host ✗ (run: beeust install)".to_owned()
    } else if !is_ours(&path) {
        "host file is not Beeust's".to_owned()
    } else {
        match std::fs::read_to_string(&path).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()) {
            Some(v) if v["path"] == bin => "host ✓".to_owned(),
            Some(v) => format!("host points elsewhere ({})", v["path"].as_str().unwrap_or("?")),
            None => "host ?".to_owned(),
        }
    };
    format!("● {:<18} {state}   {}", b.name, path.display())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Scratch(PathBuf);

    impl Scratch {
        fn new(tag: &str) -> Self {
            let p = std::env::temp_dir().join(format!("beeust-nh-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&p);
            std::fs::create_dir_all(&p).unwrap();
            Self(p)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn list(s: &Scratch) -> Vec<Browser> {
        browsers_in(&s.0, &s.0.join(".config"))
    }

    fn get<'a>(all: &'a [Browser], id: &str) -> &'a Browser {
        all.iter().find(|b| b.id == id).unwrap()
    }

    #[test]
    fn chromium_and_firefox_manifests_name_the_right_extensions() {
        let c = manifest(Family::Chromium, "/opt/beeust");
        assert_eq!(c["name"], HOST_NAME);
        assert_eq!(c["path"], "/opt/beeust");
        assert_eq!(c["allowed_origins"][0], "chrome-extension://opkofllfnbfhjfjmgojogmenedhphgch/");
        assert!(c.get("allowed_extensions").is_none());
        let f = manifest(Family::Firefox, "/opt/beeust");
        assert_eq!(f["allowed_extensions"][0], FIREFOX_EXTENSION_ID);
        assert!(f.get("allowed_origins").is_none());
    }

    #[test]
    fn registers_idempotently_and_removes_only_its_own_file() {
        let s = Scratch::new("roundtrip");
        let all = list(&s);
        let chrome = get(&all, "chrome");
        std::fs::create_dir_all(&chrome.detect).unwrap();

        assert!(apply(chrome, "/opt/beeust", false, false).unwrap().starts_with("registered"));
        assert!(chrome.manifest_path().exists());
        assert!(apply(chrome, "/opt/beeust", false, false).unwrap().starts_with("already registered"));
        // A moved binary is repaired in place.
        assert!(apply(chrome, "/new/beeust", false, false).unwrap().starts_with("registered"));
        let v: Value = serde_json::from_str(&std::fs::read_to_string(chrome.manifest_path()).unwrap()).unwrap();
        assert_eq!(v["path"], "/new/beeust");

        assert!(apply(chrome, "/new/beeust", true, false).unwrap().starts_with("removed"));
        assert!(!chrome.manifest_path().exists());
        assert_eq!(apply(chrome, "/new/beeust", true, false).unwrap(), "not registered");
    }

    #[test]
    fn a_dry_run_changes_nothing() {
        let s = Scratch::new("dry");
        let all = list(&s);
        let ff = get(&all, "firefox");
        std::fs::create_dir_all(&ff.detect).unwrap();
        assert!(apply(ff, "/opt/beeust", false, true).unwrap().starts_with("would write"));
        assert!(!ff.dir.exists());
        apply(ff, "/opt/beeust", false, false).unwrap();
        assert!(apply(ff, "/opt/beeust", true, true).unwrap().starts_with("would remove"));
        assert!(ff.manifest_path().exists());
    }

    #[test]
    fn someone_elses_file_is_never_touched() {
        let s = Scratch::new("foreign");
        let all = list(&s);
        let brave = get(&all, "brave");
        std::fs::create_dir_all(&brave.dir).unwrap();
        std::fs::write(brave.manifest_path(), r#"{"name":"something.else","path":"/x"}"#).unwrap();
        assert!(apply(brave, "/opt/beeust", false, false).is_err());
        assert!(apply(brave, "/opt/beeust", true, false).is_err());
        assert!(std::fs::read_to_string(brave.manifest_path()).unwrap().contains("something.else"));
    }

    #[test]
    fn status_reports_each_state() {
        let s = Scratch::new("status");
        let all = list(&s);
        let edge = get(&all, "edge");
        assert!(status_line(edge, "/opt/beeust").contains("not installed"));
        std::fs::create_dir_all(&edge.detect).unwrap();
        assert!(status_line(edge, "/opt/beeust").contains("host ✗"));
        apply(edge, "/opt/beeust", false, false).unwrap();
        assert!(status_line(edge, "/opt/beeust").contains("host ✓"));
        assert!(status_line(edge, "/elsewhere/beeust").contains("points elsewhere"));
    }
}
