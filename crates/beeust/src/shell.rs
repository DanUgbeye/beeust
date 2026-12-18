//! Client for Beeust's overlay provider (org.beeust.Shell), which draws the
//! "agent in control" border and reports open windows. On GNOME that's the
//! Beeust Shell extension; the contract is in docs/shell-protocol.md so other
//! desktops can provide it too.

use anyhow::{Context, Result};
use serde::Deserialize;

#[zbus::proxy(
    interface = "org.beeust.Shell",
    default_service = "org.beeust.Shell",
    default_path = "/org/beeust/Shell"
)]
trait BeeustShell {
    fn set_state(&self, state: u32, color: &str, size: u32, label: &str) -> zbus::Result<()>;
    fn get_windows(&self) -> zbus::Result<String>;
    fn show_hint(&self, x: f64, y: f64, text: &str) -> zbus::Result<()>;
    fn get_pointer(&self) -> zbus::Result<(f64, f64)>;
    fn get_layout_generation(&self) -> zbus::Result<u32>;
    fn set_area(&self, x: i32, y: i32, w: i32, h: i32) -> zbus::Result<()>;
}

/// Mirrors `WindowInfo` in gnome-extension/src/extension.ts.
#[derive(Debug, Clone, Deserialize)]
pub struct ShellWindow {
    pub app_id: String,
    pub app_name: String,
    #[allow(dead_code)]
    pub wm_class: String,
    #[allow(dead_code)]
    pub title: String,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub focused: bool,
    pub visible: bool,
}

impl ShellWindow {
    pub fn contains(&self, x: f64, y: f64) -> bool {
        x >= self.x as f64 && y >= self.y as f64 && x < (self.x + self.w) as f64 && y < (self.y + self.h) as f64
    }

    pub fn label(&self) -> &str {
        if self.app_name.is_empty() { &self.app_id } else { &self.app_name }
    }
}

/// Screen-edge glow. Mirrors `GlowState` in gnome-extension/src/extension.ts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum GlowState {
    Off = 0,
    /// An agent session is running, between actions (dim pulse).
    Session = 1,
    /// The agent is acting right now (steady, bright).
    Acting = 2,
}

pub struct Shell {
    proxy: BeeustShellProxy<'static>,
}

impl Shell {
    pub async fn connect() -> Result<Self> {
        let conn = zbus::Connection::session().await?;
        Ok(Self { proxy: BeeustShellProxy::new(&conn).await? })
    }

    pub async fn set_state(&self, state: GlowState, color: &str, size: u32, label: &str) -> Result<()> {
        self.proxy.set_state(state as u32, color, size, label).await?;
        Ok(())
    }

    /// A short caption near the cursor saying what the agent is doing right
    /// now (the same idea as Claude Desktop's own computer-use overlay),
    /// plus a small ripple at the point. `x`/`y` are logical coordinates,
    /// same space as pointer motion. Best-effort: errors are for the caller
    /// to ignore, since a missing hint is never worth failing the real action.
    pub async fn show_hint(&self, x: f64, y: f64, text: &str) -> Result<()> {
        self.proxy.show_hint(x, y, text).await?;
        Ok(())
    }

    /// Limit the glow to the screen at this logical rectangle (the one the
    /// agent was given). A zero-size area means every screen. Fails on an
    /// extension from before this was added; it then lights every screen.
    pub async fn set_area(&self, x: i32, y: i32, w: i32, h: i32) -> Result<()> {
        self.proxy.set_area(x, y, w, h).await?;
        Ok(())
    }

    /// Where the pointer is right now, in the same logical coordinates as
    /// pointer motion. Fails on an extension from before this was added.
    pub async fn pointer(&self) -> Result<(f64, f64)> {
        Ok(self.proxy.get_pointer().await?)
    }

    /// Counter that changes whenever monitors are added, removed or moved.
    /// Fails on an extension from before this was added.
    pub async fn layout_generation(&self) -> Result<u32> {
        Ok(self.proxy.get_layout_generation().await?)
    }

    /// Windows, topmost first.
    pub async fn windows(&self) -> Result<Vec<ShellWindow>> {
        let json = self
            .proxy
            .get_windows()
            .await
            .context("Beeust's overlay (org.beeust.Shell on the session bus) isn't reachable")?;
        Ok(serde_json::from_str(&json)?)
    }
}
