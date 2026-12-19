//! Asks KWin for windows and the pointer. KWin has no D-Bus call that lists
//! windows, so each query loads a tiny KWin script (the same approach as
//! kdotool), runs it, and the script calls back `org.beeust.KWinBridge.Report`
//! with a JSON answer. Nothing is installed into KWin; the script is unloaded
//! straight after. Answers are accepted only from KWin's own bus connection
//! and only with the random token of the query in flight.

use std::collections::HashMap;
use std::io::Read as _;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use tokio::sync::oneshot;
use zbus::Connection;

const KWIN: &str = "org.kde.KWin";
pub const BRIDGE_PATH: &str = "/org/beeust/KWinBridge";
const QUERY_TIMEOUT: Duration = Duration::from_secs(2);

/// One window as the KWin script reports it.
#[derive(Debug, Deserialize)]
struct KWinWindow {
    desktop_file: String,
    resource_class: String,
    title: String,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    focused: bool,
    minimized: bool,
    on_desktop: bool,
    on_activity: bool,
}

/// The window schema of docs/shell-protocol.md (mirrors the GNOME extension).
#[derive(Debug, Serialize, PartialEq)]
pub struct WindowInfo {
    pub app_id: String,
    pub app_name: String,
    pub wm_class: String,
    pub title: String,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub focused: bool,
    pub minimized: bool,
    pub visible: bool,
}

/// Windows, topmost first. Panels, the desktop and popups are left out, the
/// same as on GNOME; everything a user can click on is in.
const WINDOWS_JS: &str = r#"
var act = workspace.activeWindow;
var actId = act ? String(act.internalId) : "";
var desk = workspace.currentDesktop;
var activity = workspace.currentActivity;
var order = workspace.stackingOrder;
out = [];
for (var i = order.length - 1; i >= 0; i--) {
    var w = order[i];
    if (!w || w.deleted || w.specialWindow || w.desktopWindow || w.dock || w.popupWindow || w.outline)
        continue;
    if (!(w.normalWindow || w.dialog || w.utility || w.splash))
        continue;
    var onDesk = !!w.onAllDesktops;
    var ds = w.desktops || [];
    for (var j = 0; !onDesk && j < ds.length; j++)
        if (ds[j] && desk && String(ds[j].id) === String(desk.id)) onDesk = true;
    var acts = w.activities || [];
    var onAct = acts.length === 0;
    for (var k = 0; !onAct && k < acts.length; k++)
        if (acts[k] === activity) onAct = true;
    var g = w.frameGeometry;
    out.push({
        desktop_file: w.desktopFileName || "",
        resource_class: w.resourceClass || "",
        title: w.caption || "",
        x: g.x, y: g.y, w: g.width, h: g.height,
        focused: String(w.internalId) === actId,
        minimized: !!w.minimized,
        on_desktop: onDesk,
        on_activity: onAct,
    });
}
"#;

const POINTER_JS: &str = r#"
var p = workspace.cursorPos;
out = [p.x, p.y];
"#;

pub struct KWin {
    conn: Connection,
    dir: PathBuf,
    seq: AtomicU64,
    /// One query at a time keeps KWin's script list short.
    busy: tokio::sync::Mutex<()>,
    pending: Mutex<HashMap<String, oneshot::Sender<String>>>,
}

impl KWin {
    pub fn new(conn: Connection) -> Result<Self> {
        let runtime = std::env::var_os("XDG_RUNTIME_DIR").context("XDG_RUNTIME_DIR isn't set")?;
        let dir = PathBuf::from(runtime).join("beeust");
        std::fs::create_dir_all(&dir)?;
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700))?;
        Ok(Self {
            conn,
            dir,
            seq: AtomicU64::new(0),
            busy: tokio::sync::Mutex::new(()),
            pending: Mutex::new(HashMap::new()),
        })
    }

    pub async fn windows(&self) -> Result<Vec<WindowInfo>> {
        let raw = self.query(WINDOWS_JS).await?;
        let wins: Vec<KWinWindow> = serde_json::from_str(&raw).context("KWin sent an unexpected window list")?;
        Ok(wins.into_iter().map(convert).collect())
    }

    pub async fn pointer(&self) -> Result<(f64, f64)> {
        let raw = self.query(POINTER_JS).await?;
        let (x, y): (f64, f64) = serde_json::from_str(&raw).context("KWin sent an unexpected pointer position")?;
        Ok((x, y))
    }

    /// Called by the bridge interface when a script reports back.
    pub async fn report(&self, sender: Option<&str>, token: &str, json: String) -> Result<()> {
        let kwin = zbus::fdo::DBusProxy::new(&self.conn)
            .await?
            .get_name_owner(KWIN.try_into()?)
            .await
            .context("KWin isn't on the bus")?;
        if sender != Some(kwin.as_str()) {
            bail!("only KWin may report");
        }
        let tx = self.pending.lock().unwrap().remove(token).ok_or_else(|| anyhow!("no such query"))?;
        let _ = tx.send(json);
        Ok(())
    }

    async fn query(&self, body: &str) -> Result<String> {
        let _one = self.busy.lock().await;
        let token = random_token()?;
        let n = self.seq.fetch_add(1, Ordering::Relaxed);
        let plugin = format!("beeust-query-{}-{n}", std::process::id());
        let path = self.dir.join(format!("{plugin}.js"));
        let script = format!(
            "(function() {{ var out = null;\n{body}\ncallDBus(\"org.beeust.Shell\", \"{BRIDGE_PATH}\", \
             \"org.beeust.KWinBridge\", \"Report\", \"{token}\", JSON.stringify(out)); }})();\n"
        );
        std::fs::write(&path, script)?;
        let (tx, rx) = oneshot::channel();
        self.pending.lock().unwrap().insert(token.clone(), tx);

        let result = self.run_script(&path, &plugin, rx).await;

        self.pending.lock().unwrap().remove(&token);
        let _ = std::fs::remove_file(&path);
        let scripting = zbus::Proxy::new(&self.conn, KWIN, "/Scripting", "org.kde.kwin.Scripting").await?;
        let _: zbus::Result<bool> = scripting.call("unloadScript", &(plugin.as_str(),)).await;
        result
    }

    async fn run_script(&self, path: &std::path::Path, plugin: &str, rx: oneshot::Receiver<String>) -> Result<String> {
        let scripting = zbus::Proxy::new(&self.conn, KWIN, "/Scripting", "org.kde.kwin.Scripting")
            .await
            .context("KWin scripting isn't available")?;
        let id: i32 = scripting
            .call("loadScript", &(path.to_string_lossy().as_ref(), plugin))
            .await
            .context("KWin couldn't load the query script (is this KDE Plasma 6?)")?;
        if id < 0 {
            bail!("KWin refused the query script");
        }
        // Plasma 6 puts scripts at /Scripting/Script<id>; Plasma 5 used /<id>.
        let script = zbus::Proxy::new(&self.conn, KWIN, format!("/Scripting/Script{id}"), "org.kde.kwin.Script").await?;
        script.call::<_, _, ()>("run", &()).await.context("KWin couldn't run the query script")?;
        tokio::time::timeout(QUERY_TIMEOUT, rx)
            .await
            .map_err(|_| anyhow!("KWin didn't answer within {} s", QUERY_TIMEOUT.as_secs()))?
            .map_err(|_| anyhow!("query cancelled"))
    }
}

fn convert(w: KWinWindow) -> WindowInfo {
    let app_id = app_id(&w.desktop_file, &w.resource_class);
    let app_name = crate::apps::name(&app_id).unwrap_or_else(|| w.resource_class.clone());
    WindowInfo {
        app_id,
        app_name,
        wm_class: w.resource_class,
        title: w.title,
        x: w.x.round() as i32,
        y: w.y.round() as i32,
        w: w.w.round() as i32,
        h: w.h.round() as i32,
        focused: w.focused,
        minimized: w.minimized,
        visible: !w.minimized && w.on_desktop && w.on_activity,
    }
}

/// The desktop-file id, the same form GNOME reports (`org.kde.dolphin.desktop`),
/// so a block list made on one desktop means the same apps on another.
/// Falls back to the window class for apps without a desktop file.
fn app_id(desktop_file: &str, resource_class: &str) -> String {
    let d = desktop_file.trim();
    if d.is_empty() {
        resource_class.trim().to_string()
    } else if d.ends_with(".desktop") {
        d.to_string()
    } else {
        format!("{d}.desktop")
    }
}

fn random_token() -> Result<String> {
    let mut b = [0u8; 16];
    std::fs::File::open("/dev/urandom")?.read_exact(&mut b)?;
    Ok(b.iter().map(|x| format!("{x:02x}")).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_ids_match_gnome_form() {
        assert_eq!(app_id("org.kde.dolphin", "dolphin"), "org.kde.dolphin.desktop");
        assert_eq!(app_id("firefox.desktop", "firefox"), "firefox.desktop");
        assert_eq!(app_id("", "xterm"), "xterm");
    }

    #[test]
    fn hidden_windows_are_reported_not_visible() {
        let json = r#"[
            {"desktop_file":"foot","resource_class":"foot","title":"t","x":10.4,"y":20,"w":300,"h":200,
             "focused":true,"minimized":false,"on_desktop":true,"on_activity":true},
            {"desktop_file":"","resource_class":"x","title":"","x":0,"y":0,"w":1,"h":1,
             "focused":false,"minimized":false,"on_desktop":false,"on_activity":true},
            {"desktop_file":"","resource_class":"y","title":"","x":0,"y":0,"w":1,"h":1,
             "focused":false,"minimized":true,"on_desktop":true,"on_activity":true}
        ]"#;
        let wins: Vec<WindowInfo> = serde_json::from_str::<Vec<KWinWindow>>(json).unwrap().into_iter().map(convert).collect();
        assert_eq!(wins.len(), 3);
        assert_eq!((wins[0].app_id.as_str(), wins[0].x, wins[0].visible, wins[0].focused), ("foot.desktop", 10, true, true));
        assert!(!wins[1].visible, "other virtual desktop");
        assert!(!wins[2].visible, "minimised");
    }
}
