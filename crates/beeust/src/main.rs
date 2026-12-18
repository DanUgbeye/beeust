//! Beeust: an MCP server that gives agents computer use on the Linux desktop
//! (GNOME on Wayland today; see beeust_config::platform for what other desktops need).
//! All tool coordinates are in the pixel space of the most recent screenshot.
//!
//! Agents work inside an explicit session. `start_session` takes the screen
//! (one agent at a time, across processes), lights the screen edges and
//! returns a session token; every other tool requires that token, and
//! `end_session(token)` releases the screen. A session also ends after
//! `session_idle_secs` without tool calls. Every call re-reads the user's
//! settings, so the pause switch and block list apply immediately.

mod browser;
mod capture;
mod desktop;
mod install;
mod keys;
mod lock;
mod native_host;
mod portal;
mod shell;
mod x11;

use std::future::Future;
use std::io::Read as _;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Context as _, anyhow, bail};
use base64::Engine as _;
use beeust_config::{Config, platform};
use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::*;
use rmcp::{ServerHandler, ServiceExt, tool, tool_handler, tool_router};
use schemars::JsonSchema;
use serde::Deserialize;
use tokio::sync::{Mutex, OnceCell};

use desktop::{BTN_LEFT, BTN_MIDDLE, BTN_RIGHT, Desktop};
use lock::SessionLock;
use shell::{GlowState, Shell, ShellWindow};

/// An agent's hold on the screen.
struct Session {
    /// Secret handed to the agent that started the session; required by every tool.
    token: String,
    _lock: SessionLock,
    desk: Arc<Desktop>,
    task: String,
    started: Instant,
    last_call: Instant,
    /// Shell layout counter when `desk` was connected; a change means the
    /// monitors moved and the portal stream and offsets are stale.
    layout_gen: Option<u32>,
}

/// 128-bit random token from the kernel CSPRNG.
fn new_token() -> anyhow::Result<String> {
    let mut b = [0u8; 16];
    std::fs::File::open("/dev/urandom")?.read_exact(&mut b)?;
    Ok(format!("bst_{}", b.iter().map(|x| format!("{x:02x}")).collect::<String>()))
}

/// Compare without short-circuiting on the first differing byte.
fn token_eq(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

#[derive(Clone)]
struct Beeust {
    session: Arc<Mutex<Option<Session>>>,
    /// Why the last session ended on its own, told to its agent once.
    ended_reason: Arc<std::sync::Mutex<Option<String>>>,
    shell: Arc<OnceCell<Shell>>,
    /// screenshot px → logical px, stored as f64 bits.
    scale: Arc<AtomicU64>,
    /// The glow state last sent, plus the task shown in the pill.
    glow: Arc<std::sync::Mutex<(GlowState, String)>>,
    /// Bumped on every action so stale "back to Session" timers do nothing.
    glow_generation: Arc<AtomicU64>,
    heartbeat_running: Arc<AtomicBool>,
    /// Serialises input so chords and drags don't interleave.
    input: Arc<Mutex<()>>,
    /// Last logical cursor position, in screenshot-independent screen
    /// pixels. Lets `type_text`/`key` — which have no coordinates of their
    /// own — still show their action hint somewhere sensible.
    last_xy: Arc<std::sync::Mutex<(f64, f64)>>,
    /// Top-left of the shared screen in the desktop layout. Tool coordinates
    /// are relative to it; the Shell's pointer, hints and windows are global.
    origin: Arc<std::sync::Mutex<(i32, i32)>>,
    /// Set after a mid-session reconnect until the next screenshot, so the
    /// agent never acts on coordinates from the old layout.
    stale_view: Arc<AtomicBool>,
    /// This agent's identity for browser tools: a random id, and the MCP
    /// client's name once it has introduced itself.
    agent: Arc<std::sync::Mutex<(String, String)>>,
    tool_router: ToolRouter<Self>,
}

type R = Result<CallToolResult, ErrorData>;

/// Per-call snapshot of settings, window state and the session's screen.
struct Ctx {
    cfg: Config,
    /// None when the extension isn't running and isn't required.
    windows: Option<Vec<ShellWindow>>,
    desk: Arc<Desktop>,
}

impl Ctx {
    fn blocked_at(&self, x: f64, y: f64) -> Option<&ShellWindow> {
        let top = self.windows.as_ref()?.iter().find(|w| w.visible && w.contains(x, y))?;
        self.cfg.is_blocked(&top.app_id).then_some(top)
    }

    fn focused_blocked(&self) -> Option<&ShellWindow> {
        let f = self.windows.as_ref()?.iter().find(|w| w.focused)?;
        self.cfg.is_blocked(&f.app_id).then_some(f)
    }

    fn check_point(&self, x: f64, y: f64) -> anyhow::Result<()> {
        if let Some(w) = self.blocked_at(x, y) {
            bail!("Refused: that point is on {}, which the user has blocked in Beeust Settings.", w.label());
        }
        Ok(())
    }

    fn check_keyboard(&self) -> anyhow::Result<()> {
        if let Some(w) = self.focused_blocked() {
            bail!(
                "Refused: keyboard focus is on {}, which the user has blocked in Beeust Settings. \
                 Click another window first.",
                w.label()
            );
        }
        Ok(())
    }
}

/// The session token returned by start_session. Required by every screen tool.
type Token = String;

#[derive(Deserialize, JsonSchema)]
struct StartArgs {
    /// One line telling the user what you're about to do, e.g. "Sending hello in Claude".
    /// Shown on screen while the session is active.
    task: String,
}
#[derive(Deserialize, JsonSchema)]
struct SessionArgs {
    /// Session token from start_session
    session: Token,
}
#[derive(Deserialize, JsonSchema)]
struct Point {
    /// Session token from start_session
    session: Token,
    x: f64,
    y: f64,
}
#[derive(Deserialize, JsonSchema)]
struct ClickArgs {
    /// Session token from start_session
    session: Token,
    x: f64,
    y: f64,
    /// left | right | middle
    #[serde(default)]
    button: Option<String>,
    /// 2 for a double-click
    #[serde(default)]
    count: Option<u32>,
}
#[derive(Deserialize, JsonSchema)]
struct DragArgs {
    /// Session token from start_session
    session: Token,
    x1: f64,
    y1: f64,
    x2: f64,
    y2: f64,
}
#[derive(Deserialize, JsonSchema)]
struct ScrollArgs {
    /// Session token from start_session
    session: Token,
    x: f64,
    y: f64,
    /// Wheel clicks; positive scrolls down
    #[serde(default)]
    dy: i32,
    /// Wheel clicks; positive scrolls right
    #[serde(default)]
    dx: i32,
}
#[derive(Deserialize, JsonSchema)]
struct TextArgs {
    /// Session token from start_session
    session: Token,
    text: String,
}
#[derive(Deserialize, JsonSchema)]
struct KeyArgs {
    /// Session token from start_session
    session: Token,
    /// e.g. "Return", "ctrl+c", "ctrl+shift+t", "super", "alt+F4"
    combo: String,
}
#[derive(Deserialize, JsonSchema)]
struct WaitArgs {
    /// Session token from start_session
    session: Token,
    seconds: f64,
}

impl Beeust {
    fn new() -> Self {
        Self {
            session: Arc::new(Mutex::new(None)),
            ended_reason: Arc::new(std::sync::Mutex::new(None)),
            shell: Arc::new(OnceCell::new()),
            scale: Arc::new(AtomicU64::new(0)),
            glow: Arc::new(std::sync::Mutex::new((GlowState::Off, String::new()))),
            glow_generation: Arc::new(AtomicU64::new(0)),
            heartbeat_running: Arc::new(AtomicBool::new(false)),
            input: Arc::new(Mutex::new(())),
            last_xy: Arc::new(std::sync::Mutex::new((0.0, 0.0))),
            origin: Arc::new(std::sync::Mutex::new((0, 0))),
            stale_view: Arc::new(AtomicBool::new(false)),
            agent: Arc::new(std::sync::Mutex::new((
                new_token().map(|t| t[4..20].to_owned()).unwrap_or_else(|_| format!("{:x}", std::process::id())),
                "an agent".into(),
            ))),
            tool_router: Self::tool_router() + Self::browser_router(),
        }
    }

    async fn shell(&self) -> anyhow::Result<&Shell> {
        self.shell.get_or_try_init(Shell::connect).await
    }

    /// Best-effort: a missing action caption is never worth failing the
    /// real action over, so errors are swallowed. Also remembers `(x, y)`
    /// for the next hint that has no coordinates of its own (type_text/key).
    async fn hint(&self, x: f64, y: f64, text: impl Into<String>) {
        *self.last_xy.lock().unwrap() = (x, y);
        let (ox, oy) = *self.origin.lock().unwrap();
        if let Ok(shell) = self.shell().await {
            let _ = shell.show_hint(x + ox as f64, y + oy as f64, &text.into()).await;
        }
    }

    /// A hint for an action with no position of its own (typing, keys):
    /// shown by the pointer, wherever it really is.
    async fn hint_at_pointer(&self, text: impl Into<String>) {
        let (x, y) = self.pointer().await;
        self.hint(x, y, text).await;
    }

    /// The pointer's real position in shared-screen coordinates, or the last
    /// place we put it if the extension can't say. Off the shared screen it
    /// is clamped onto it, so a glide never starts from another monitor.
    async fn pointer(&self) -> (f64, f64) {
        if let Ok(shell) = self.shell().await {
            if let Ok((gx, gy)) = shell.pointer().await {
                let (ox, oy) = *self.origin.lock().unwrap();
                let size = match self.session.lock().await.as_ref() {
                    Some(s) => s.desk.size,
                    None => (u32::MAX, u32::MAX),
                };
                let x = (gx - ox as f64).clamp(0.0, (size.0 as f64 - 1.0).max(0.0));
                let y = (gy - oy as f64).clamp(0.0, (size.1 as f64 - 1.0).max(0.0));
                return (x, y);
            }
        }
        *self.last_xy.lock().unwrap()
    }

    /// Move the pointer to (x, y) the way a hand would: travelling there,
    /// easing in and out, rather than vanishing and reappearing. Longer
    /// trips take longer, up to under half a second.
    async fn glide_to(&self, d: &Desktop, x: f64, y: f64) -> anyhow::Result<()> {
        let (x0, y0) = self.pointer().await;
        let dist = (x - x0).hypot(y - y0);
        if dist > 2.0 {
            let steps = ((90.0 + dist * 0.35).min(420.0) / 8.0) as u32;
            for i in 1..steps {
                let t = i as f64 / steps as f64;
                let e = t * t * (3.0 - 2.0 * t);
                d.move_to(x0 + (x - x0) * e, y0 + (y - y0) * e).await?;
                tokio::time::sleep(Duration::from_millis(8)).await;
            }
        }
        d.move_to(x, y).await?;
        *self.last_xy.lock().unwrap() = (x, y);
        Ok(())
    }

    fn load_unpaused() -> anyhow::Result<Config> {
        let cfg = Config::load()?;
        if cfg.paused {
            bail!("Paused: the user has paused agent control in Beeust Settings.");
        }
        Ok(cfg)
    }

    /// Fetch windows from the extension, enforcing `require_extension`.
    async fn windows(&self, cfg: &Config) -> anyhow::Result<Option<Vec<ShellWindow>>> {
        let windows = match self.shell().await {
            Ok(s) => s.windows().await,
            Err(e) => Err(e),
        };
        match windows {
            Ok(w) => Ok(Some(w)),
            Err(e) if cfg.require_extension || !cfg.blocked_apps.is_empty() => Err(e.context(format!(
                "Beeust needs its overlay for the screen glow and block list. {}",
                platform::Platform::detect().overlay_hint()
            ))),
            Err(_) => Ok(None),
        }
    }

    /// Check the token against the active session and record the call.
    /// `acting` brightens the glow.
    async fn touch(&self, token: &str, acting: bool) -> anyhow::Result<(Config, Arc<Desktop>)> {
        let cfg = match Self::load_unpaused() {
            Ok(c) => c,
            Err(e) => {
                self.release("the user paused agent control").await;
                return Err(e);
            }
        };
        let desk = {
            let mut guard = self.session.lock().await;
            match guard.as_mut() {
                Some(s) if token_eq(&s.token, token) => {
                    s.last_call = Instant::now();
                    s.desk.clone()
                }
                Some(_) => bail!(
                    "Invalid session token: the screen is held by another agent's session. \
                     Use the token your own start_session returned."
                ),
                None => {
                    let why = self.ended_reason.lock().unwrap().take();
                    match why {
                        Some(why) => bail!("Your session ended ({why}). Call start_session again to continue."),
                        None => bail!("No active session. Call start_session(task) and pass its token."),
                    }
                }
            }
        };
        self.refresh_layout().await?;
        // Re-read: a reconnect swaps the desktop out.
        let desk = match self.session.lock().await.as_ref() {
            Some(s) => s.desk.clone(),
            None => desk,
        };
        if acting {
            self.flash_acting(&cfg).await;
        }
        Ok((cfg, desk))
    }

    /// Everything an acting tool needs: session check, settings, windows, glow.
    /// Coordinates here are shared-screen pixels, so refuse until the agent
    /// has re-screenshotted after a display change.
    async fn ctx(&self, token: &str) -> anyhow::Result<Ctx> {
        self.ctx_inner(token, true).await
    }

    /// For tools that take no coordinates (typing, keys, screenshots).
    async fn ctx_inner(&self, token: &str, needs_fresh_view: bool) -> anyhow::Result<Ctx> {
        let (cfg, desk) = self.touch(token, true).await?;
        if needs_fresh_view && self.stale_view.load(Ordering::SeqCst) {
            bail!(
                "The display layout changed (a monitor was added, removed or moved) and \
                 Beeust reconnected to your screen. Take a new screenshot and use its \
                 coordinates before continuing."
            );
        }
        let mut windows = self.windows(&cfg).await?;
        // The Shell reports desktop-global rectangles; the rest of Beeust
        // works relative to the shared screen.
        let (ox, oy) = desk.origin();
        for w in windows.iter_mut().flatten() {
            w.x -= ox;
            w.y -= oy;
        }
        Ok(Ctx { cfg, windows, desk })
    }

    /// If monitors changed since the portal stream was set up, swap in a
    /// fresh one for the same screen. On failure the session ends with a
    /// reason rather than leaving the agent with a dead mouse.
    async fn refresh_layout(&self) -> anyhow::Result<()> {
        let Ok(shell) = self.shell().await else { return Ok(()) };
        let Ok(generation) = shell.layout_generation().await else { return Ok(()) };
        let mut guard = self.session.lock().await;
        let Some(s) = guard.as_mut() else { return Ok(()) };
        match s.layout_gen {
            None => {
                s.layout_gen = Some(generation);
                return Ok(());
            }
            Some(g) if g == generation => return Ok(()),
            _ => {}
        }
        eprintln!("beeust: display layout changed (generation {generation}); reconnecting the screen");
        s.desk.close().await;
        match Desktop::reconnect().await {
            Ok(d) => {
                let area = d.area.unwrap_or((0, 0, 0, 0));
                *self.origin.lock().unwrap() = d.origin();
                s.desk = Arc::new(d);
                s.layout_gen = Some(generation);
                drop(guard);
                self.scale.store(0, Ordering::Relaxed);
                self.stale_view.store(true, Ordering::SeqCst);
                let _ = shell.set_area(area.0, area.1, area.2, area.3).await;
                Ok(())
            }
            Err(e) => {
                drop(guard);
                eprintln!("beeust: reconnect failed: {e:#}");
                self.release("the display layout changed and the screen couldn't be re-shared").await;
                Err(e.context(
                    "The display layout changed and Beeust couldn't re-share the screen. \
                     Your session has ended; call start_session again.",
                ))
            }
        }
    }

    // ---------------- glow ----------------

    async fn send_glow(&self, cfg: &Config) {
        let (state, label) = self.glow.lock().unwrap().clone();
        if let Ok(shell) = self.shell().await {
            let _ = shell.set_state(state, &cfg.border_color, cfg.border_width, &label).await;
        }
    }

    async fn set_glow(&self, cfg: &Config, state: GlowState) {
        self.glow.lock().unwrap().0 = state;
        self.send_glow(cfg).await;
    }

    /// Bright glow now, back to the session pulse `border_linger_secs` later.
    async fn flash_acting(&self, cfg: &Config) {
        let generation = self.glow_generation.fetch_add(1, Ordering::SeqCst) + 1;
        self.set_glow(cfg, GlowState::Acting).await;
        let (me, cfg) = (self.clone(), cfg.clone());
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(cfg.border_linger_secs.max(1) as u64)).await;
            let live = me.session.lock().await.is_some();
            if live && me.glow_generation.load(Ordering::SeqCst) == generation {
                me.set_glow(&cfg, GlowState::Session).await;
            }
        });
    }

    // ---------------- session lifecycle ----------------

    async fn begin_session(&self, task: &str) -> anyhow::Result<String> {
        let task: String = task.trim().chars().take(80).collect();
        if task.is_empty() {
            bail!("Give a short task description so the user can see what you're doing.");
        }
        let cfg = Self::load_unpaused()?;
        // Check the extension before taking anything, so we never act unlit.
        self.windows(&cfg).await?;

        let mut guard = self.session.lock().await;
        if let Some(s) = guard.as_ref() {
            bail!(
                "The screen is already held by a session on this server: \"{}\". \
                 If it's yours, keep using its token; otherwise wait for it to end.",
                s.task
            );
        }
        let lock = SessionLock::acquire(&task)?;
        let desk = Desktop::connect().await.context("couldn't connect to the screen")?;
        let area = desk.area.unwrap_or((0, 0, 0, 0));
        *self.origin.lock().unwrap() = desk.origin();
        self.stale_view.store(false, Ordering::SeqCst);
        let layout_gen = match self.shell().await {
            Ok(sh) => sh.layout_generation().await.ok(),
            Err(_) => None,
        };
        let token = new_token()?;
        *guard = Some(Session {
            token: token.clone(),
            _lock: lock,
            desk: Arc::new(desk),
            task: task.clone(),
            started: Instant::now(),
            last_call: Instant::now(),
            layout_gen,
        });
        drop(guard);
        self.ended_reason.lock().unwrap().take();
        *self.glow.lock().unwrap() = (GlowState::Session, task);
        // Never hand out control the user can't see: the glow must come on.
        let label = self.glow.lock().unwrap().1.clone();
        let lit = match self.shell().await {
            Ok(shell) => {
                // Only the shared screen glows; older extensions light them all.
                let _ = shell.set_area(area.0, area.1, area.2, area.3).await;
                shell.set_state(GlowState::Session, &cfg.border_color, cfg.border_width, &label).await
            }
            Err(e) => Err(e),
        };
        if let Err(e) = lit {
            if cfg.require_extension {
                self.release("the screen glow couldn't be shown").await;
                self.ended_reason.lock().unwrap().take();
                let platform = platform::Platform::detect();
                return Err(e.context(if platform.provider() == platform::Provider::GnomeExtension {
                    "couldn't show the screen glow (is the current Beeust GNOME Shell extension \
                     loaded? log out and back in after updating it)"
                        .to_string()
                } else {
                    format!("couldn't show the screen glow. {}", platform.overlay_hint())
                }));
            }
        }
        self.start_heartbeat();
        Ok(format!(
            "Session started; you have the screen.\nsession token: {token}\n\
             Pass this token as `session` to every tool, and call end_session with it as soon \
             as you're done so other agents can use the screen. The session ends automatically \
             after {} s without tool calls.",
            cfg.session_idle_secs.max(10)
        ))
    }

    /// Release the screen: drop the lock, close the portal session (GNOME's
    /// sharing indicator goes away), and switch the glow off. Returns whether
    /// a session existed.
    async fn release(&self, reason: &str) -> bool {
        let Some(s) = self.session.lock().await.take() else { return false };
        s.desk.close().await;
        drop(s);
        self.scale.store(0, Ordering::Relaxed);
        self.glow_generation.fetch_add(1, Ordering::SeqCst);
        *self.ended_reason.lock().unwrap() = Some(reason.to_owned());
        let cfg = Config::load().unwrap_or_default();
        *self.glow.lock().unwrap() = (GlowState::Off, String::new());
        self.send_glow(&cfg).await;
        true
    }

    /// While a session is live: re-send the glow (the extension goes dark
    /// after 30 s without one) and end the session after `session_idle_secs`
    /// without tool calls, or when the user pauses.
    fn start_heartbeat(&self) {
        if self.heartbeat_running.swap(true, Ordering::SeqCst) {
            return;
        }
        let me = self.clone();
        tokio::spawn(async move {
            let mut tick = 0u32;
            loop {
                // Look for a Stop request every second so the pill's Stop
                // button feels immediate; the rest runs every 5th tick.
                tokio::time::sleep(Duration::from_secs(1)).await;
                tick += 1;
                let end_req = beeust_config::end_request_path();
                let asked = std::fs::read_to_string(&end_req)
                    .is_ok_and(|p| p.trim() == std::process::id().to_string());
                if !asked && tick % 5 != 0 {
                    continue;
                }
                let cfg = Config::load().unwrap_or_default();
                let idle = me.session.lock().await.as_ref().map(|s| s.last_call.elapsed());
                let Some(idle) = idle else { continue };
                let limit = cfg.session_idle_secs.max(10) as u64;
                if asked {
                    let _ = std::fs::remove_file(&end_req);
                    me.release("the user ended it").await;
                } else if cfg.paused {
                    me.release("the user paused agent control").await;
                } else if idle > Duration::from_secs(limit) {
                    me.release(&format!("no tool calls for {limit} s")).await;
                } else {
                    me.send_glow(&cfg).await;
                }
            }
        });
    }

    fn xy(&self, ctx: &Ctx, x: f64, y: f64) -> (f64, f64) {
        let mut s = f64::from_bits(self.scale.load(Ordering::Relaxed));
        if s == 0.0 {
            // No screenshot yet: assume the default downscale.
            s = (ctx.desk.size.0 as f64 / ctx.cfg.max_screenshot_width.max(320) as f64).max(1.0);
        }
        (x * s, y * s)
    }

    /// Run a tool body, turning failures into tool errors the agent can read.
    async fn run<F>(&self, body: F) -> R
    where
        F: Future<Output = anyhow::Result<Vec<ContentBlock>>>,
    {
        Ok(match body.await {
            Ok(content) => CallToolResult::success(content),
            Err(e) => CallToolResult::error(vec![ContentBlock::text(format!("{e:#}"))]),
        })
    }
}

fn ok() -> anyhow::Result<Vec<ContentBlock>> {
    Ok(vec![ContentBlock::text("ok")])
}

#[tool_router]
impl Beeust {
    #[tool(description = "Take the screen before using any other tool. Returns a session token \
                          that every other tool requires, and that end_session needs to release \
                          the screen. Only one agent can hold the screen at a time; if another \
                          agent has it, this fails with who and why. The user sees your task on \
                          screen while the session is active.")]
    async fn start_session(&self, Parameters(a): Parameters<StartArgs>) -> R {
        self.run(async { Ok(vec![ContentBlock::text(self.begin_session(&a.task).await?)]) }).await
    }

    #[tool(description = "Release the screen as soon as you're done (pass your session token), so \
                          the glow turns off and other agents can use it.")]
    async fn end_session(&self, Parameters(a): Parameters<SessionArgs>) -> R {
        self.run(async {
            self.touch(&a.session, false).await?;
            self.release("ended by the agent").await;
            self.ended_reason.lock().unwrap().take();
            Ok(vec![ContentBlock::text("Session ended. The screen is free.")])
        })
        .await
    }

    #[tool(description = "Capture the screen. Use its pixel coordinates for every other tool. \
                          Apps the user has blocked appear blacked out.")]
    async fn screenshot(&self, Parameters(a): Parameters<SessionArgs>) -> R {
        self.run(async {
            let ctx = self.ctx_inner(&a.session, false).await?;
            let redact = if ctx.cfg.redact_blocked {
                ctx.windows
                    .iter()
                    .flatten()
                    .filter(|w| w.visible && ctx.cfg.is_blocked(&w.app_id))
                    .map(|w| (w.x, w.y, w.w, w.h))
                    .collect()
            } else {
                Vec::new()
            };
            let d = ctx.desk.clone();
            let max_w = ctx.cfg.max_screenshot_width.clamp(320, 3840);
            let (png, scale, (w, h)) = d.screenshot_png(max_w, redact).await?;
            self.scale.store(scale.to_bits(), Ordering::Relaxed);
            self.stale_view.store(false, Ordering::SeqCst);
            let b64 = base64::engine::general_purpose::STANDARD.encode(png);
            Ok(vec![ContentBlock::image(b64, "image/png"), ContentBlock::text(format!("{w}x{h} screenshot"))])
        })
        .await
    }

    #[tool(description = "Beeust status: whether a session is active, screen size, scale factor. \
                          Needs no token.")]
    async fn screen_info(&self) -> R {
        self.run(async {
            let cfg = Config::load()?;
            let platform = platform::Platform::detect();
            let guard = self.session.lock().await;
            let mut info = match guard.as_ref() {
                Some(s) => serde_json::json!({
                    "session_active": true, "task": s.task,
                    "active_secs": s.started.elapsed().as_secs(),
                    "width": s.desk.size.0, "height": s.desk.size.1,
                    "scale": f64::from_bits(self.scale.load(Ordering::Relaxed)),
                    "ends_after_idle_secs": cfg.session_idle_secs.max(10),
                    "paused": cfg.paused, "blocked_apps": cfg.blocked_apps,
                }),
                None => serde_json::json!({
                    "session_active": false, "paused": cfg.paused,
                    "hint": "call start_session(task) to take the screen",
                }),
            };
            info["desktop"] = serde_json::json!({
                "name": platform.to_string(),
                "session_type": platform.session.as_str(),
                "computer_use": platform.support().as_str(),
                "glow": platform.glow_trust(),
            });
            if guard.is_none() && platform.support() != platform::Support::Supported && !platform.may_be_gnome() {
                info["hint"] = platform.overlay_hint().into();
            }
            Ok(vec![ContentBlock::text(info.to_string())])
        })
        .await
    }

    #[tool(description = "List open windows (topmost first) with app ids and positions in screenshot pixels. \
                          Blocked apps are listed without titles.")]
    async fn list_windows(&self, Parameters(a): Parameters<SessionArgs>) -> R {
        self.run(async {
            let ctx = self.ctx(&a.session).await?;
            let wins = ctx.windows.as_ref().with_context(|| {
                format!("the window list needs Beeust's overlay. {}", platform::Platform::detect().overlay_hint())
            })?;
            let s = f64::from_bits(self.scale.load(Ordering::Relaxed));
            let s = if s == 0.0 { 1.0 } else { s };
            let out: Vec<_> = wins
                .iter()
                .filter(|w| w.visible)
                .map(|w| {
                    let blocked = ctx.cfg.is_blocked(&w.app_id);
                    serde_json::json!({
                        "app": w.label(), "app_id": w.app_id,
                        "title": if blocked { "[blocked]" } else { &w.title },
                        "blocked": blocked, "focused": w.focused,
                        "x": (w.x as f64 / s).round(), "y": (w.y as f64 / s).round(),
                        "w": (w.w as f64 / s).round(), "h": (w.h as f64 / s).round(),
                    })
                })
                .collect();
            Ok(vec![ContentBlock::text(serde_json::to_string_pretty(&out)?)])
        })
        .await
    }

    #[tool(description = "Move the pointer to (x, y).")]
    async fn mouse_move(&self, Parameters(p): Parameters<Point>) -> R {
        self.run(async {
            let ctx = self.ctx(&p.session).await?;
            let (x, y) = self.xy(&ctx, p.x, p.y);
            let _g = self.input.lock().await;
            self.glide_to(&ctx.desk, x, y).await?;
            ok()
        })
        .await
    }

    #[tool(description = "Click at (x, y). button: left|right|middle (default left). count=2 double-clicks.")]
    async fn click(&self, Parameters(a): Parameters<ClickArgs>) -> R {
        self.run(async {
            let btn = match a.button.as_deref().unwrap_or("left") {
                "left" => BTN_LEFT,
                "right" => BTN_RIGHT,
                "middle" => BTN_MIDDLE,
                b => bail!("unknown button {b}"),
            };
            let ctx = self.ctx(&a.session).await?;
            let (x, y) = self.xy(&ctx, a.x, a.y);
            ctx.check_point(x, y)?;
            let d = ctx.desk.clone();
            let _g = self.input.lock().await;
            let what = match (a.button.as_deref().unwrap_or("left"), a.count.unwrap_or(1)) {
                (_, c) if c >= 2 => "Double-click".to_owned(),
                ("right", _) => "Right click".to_owned(),
                ("middle", _) => "Middle click".to_owned(),
                _ => "Left click".to_owned(),
            };
            self.glide_to(&d, x, y).await?;
            self.hint(x, y, what).await;
            tokio::time::sleep(Duration::from_millis(30)).await;
            for _ in 0..a.count.unwrap_or(1).clamp(1, 3) {
                d.button(btn, true).await?;
                d.button(btn, false).await?;
                tokio::time::sleep(Duration::from_millis(60)).await;
            }
            ok()
        })
        .await
    }

    #[tool(description = "Left-drag from (x1, y1) to (x2, y2).")]
    async fn drag(&self, Parameters(a): Parameters<DragArgs>) -> R {
        self.run(async {
            let ctx = self.ctx(&a.session).await?;
            let (x1, y1) = self.xy(&ctx, a.x1, a.y1);
            let (x2, y2) = self.xy(&ctx, a.x2, a.y2);
            ctx.check_point(x1, y1)?;
            ctx.check_point(x2, y2)?;
            let d = ctx.desk.clone();
            let _g = self.input.lock().await;
            self.glide_to(&d, x1, y1).await?;
            self.hint(x1, y1, "Dragging").await;
            d.button(BTN_LEFT, true).await?;
            const STEPS: u32 = 20;
            for i in 1..=STEPS {
                let t = i as f64 / STEPS as f64;
                d.move_to(x1 + (x2 - x1) * t, y1 + (y2 - y1) * t).await?;
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            d.button(BTN_LEFT, false).await?;
            ok()
        })
        .await
    }

    #[tool(description = "Scroll at (x, y) by wheel clicks. Positive dy = down, positive dx = right.")]
    async fn scroll(&self, Parameters(a): Parameters<ScrollArgs>) -> R {
        self.run(async {
            let ctx = self.ctx(&a.session).await?;
            let (x, y) = self.xy(&ctx, a.x, a.y);
            ctx.check_point(x, y)?;
            let d = ctx.desk.clone();
            let _g = self.input.lock().await;
            self.glide_to(&d, x, y).await?;
            self.hint(x, y, "Scrolling").await;
            d.scroll(a.dx, a.dy).await?;
            ok()
        })
        .await
    }

    #[tool(description = "Type text into the focused window.")]
    async fn type_text(&self, Parameters(a): Parameters<TextArgs>) -> R {
        self.run(async {
            let ctx = self.ctx_inner(&a.session, false).await?;
            ctx.check_keyboard()?;
            let d = ctx.desk.clone();
            let _g = self.input.lock().await;
            // Never the text itself: it may be a password or something private.
            self.hint_at_pointer("Typing").await;
            for c in a.text.chars() {
                let sym = keys::char_to_keysym(c);
                d.keysym(sym, true).await?;
                d.keysym(sym, false).await?;
                tokio::time::sleep(Duration::from_millis(8)).await;
            }
            ok()
        })
        .await
    }

    #[tool(description = "Press a key or chord, e.g. 'Return', 'ctrl+c', 'ctrl+shift+t', 'super', 'alt+F4'.")]
    async fn key(&self, Parameters(a): Parameters<KeyArgs>) -> R {
        self.run(async {
            let syms = a
                .combo
                .split('+')
                .map(|k| keys::name_to_keysym(k.trim()))
                .collect::<anyhow::Result<Vec<_>>>()?;
            let ctx = self.ctx_inner(&a.session, false).await?;
            ctx.check_keyboard()?;
            let d = ctx.desk.clone();
            let _g = self.input.lock().await;
            self.hint_at_pointer(format!("Pressing {}", keys::display_combo(&a.combo))).await;
            for &s in &syms {
                d.keysym(s, true).await?;
            }
            for &s in syms.iter().rev() {
                d.keysym(s, false).await?;
            }
            ok()
        })
        .await
    }

    #[tool(description = "List the web browsers whose Beeust extension is connected, with their \
                          capabilities. Needs no token. An empty list means no browser is \
                          connected: the user has to install and enable the Beeust browser \
                          extension.")]
    async fn browser_status(&self) -> R {
        self.run(async {
            let mut browsers = Vec::new();
            for b in beeust_browser::client::discover().await {
                let h = &b.hello;
                let mut info = serde_json::json!({
                    "id": b.id, "browser": h.browser.name, "version": h.browser.version,
                    "extension_version": h.extension.version, "protocol": h.protocol,
                    "capabilities": h.capabilities,
                });
                let started = Instant::now();
                let ping = async {
                    let c = beeust_browser::Connection::connect(&b.socket).await?;
                    c.request("ping", serde_json::Value::Null, Duration::from_secs(3)).await
                };
                match ping.await {
                    Ok(_) => info["ping_ms"] = (started.elapsed().as_millis() as u64).into(),
                    Err(e) => info["error"] = format!("{e:#}").into(),
                }
                browsers.push(info);
            }
            let out = if browsers.is_empty() {
                serde_json::json!({
                    "browsers": [],
                    "hint": "no browser extension is connected; install the Beeust extension in Chrome or Firefox",
                })
            } else {
                serde_json::json!({ "browsers": browsers })
            };
            Ok(vec![ContentBlock::text(serde_json::to_string_pretty(&out)?)])
        })
        .await
    }

    #[tool(description = "Wait (max 30 s), e.g. while an app launches.")]
    async fn wait(&self, Parameters(a): Parameters<WaitArgs>) -> R {
        self.run(async {
            self.touch(&a.session, false).await?;
            tokio::time::sleep(Duration::from_secs_f64(a.seconds.clamp(0.0, 30.0))).await;
            ok()
        })
        .await
    }
}

/// The usage guide, shipped as an agent skill and served as an MCP prompt.
pub const SKILL_MD: &str = include_str!("../../../skills/beeust-computer-use/SKILL.md");
const PROMPT_NAME: &str = "beeust-computer-use";

/// SKILL.md without its YAML frontmatter.
fn skill_body() -> &'static str {
    SKILL_MD
        .strip_prefix("---")
        .and_then(|rest| rest.find("\n---").map(|i| rest[i + 4..].trim_start()))
        .unwrap_or(SKILL_MD)
}

// Serve the combined router held in the struct (screen tools + browser tools),
// not just the default one.
#[tool_handler(router = self.tool_router)]
impl ServerHandler for Beeust {
    async fn list_prompts(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: rmcp::service::RequestContext<rmcp::RoleServer>,
    ) -> Result<ListPromptsResult, ErrorData> {
        Ok(ListPromptsResult::with_all_items(vec![Prompt::new(
            PROMPT_NAME,
            Some("How to use the Beeust desktop tools safely: sessions, the look-act-verify loop, focus, refusals."),
            None,
        )]))
    }

    async fn get_prompt(
        &self,
        request: GetPromptRequestParams,
        _context: rmcp::service::RequestContext<rmcp::RoleServer>,
    ) -> Result<GetPromptResponse, ErrorData> {
        if request.name != PROMPT_NAME {
            return Err(ErrorData::invalid_params(format!("unknown prompt {}", request.name), None));
        }
        Ok(GetPromptResult::new(vec![PromptMessage::new_text(Role::User, skill_body())]).into())
    }

    async fn initialize(
        &self,
        request: InitializeRequestParams,
        context: rmcp::service::RequestContext<rmcp::RoleServer>,
    ) -> Result<InitializeResult, ErrorData> {
        let name: String = request.client_info.name.chars().filter(|c| !c.is_control()).take(40).collect();
        if !name.trim().is_empty() {
            self.agent.lock().unwrap().1 = name;
        }
        context.peer.set_peer_info(request.clone());
        self.negotiate_initialize(&request)
    }

    fn get_info(&self) -> ServerConfig {
        let mut info = ServerConfig::new(ServerCapabilities::builder().enable_tools().enable_prompts().build());
        info.server_info = Implementation::new("beeust", env!("CARGO_PKG_VERSION"));
        info.instructions = Some(
            "Controls the user's Linux desktop. Call start_session(task) first and pass the \
             token it returns as `session` to every tool; call end_session(session) as soon as \
             you're done. Only one agent can hold the screen at a time. Take a screenshot before \
             acting: all coordinates are in the pixel space of the latest screenshot, and take a \
             new one after actions. Some apps may be blocked by the user: don't try to work \
             around a refusal. Before your first session, read the `beeust-computer-use` skill \
             (also served as the MCP prompt of the same name)."
                .into(),
        );
        info
    }
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    // A browser launched us as its native-messaging host (stdout is the
    // protocol channel, so this must run before anything can print).
    if beeust_browser::host::is_launch(&args[1..]) {
        return beeust_browser::host::run().await;
    }
    match args.get(1).map(String::as_str) {
        Some("--border-test") => return border_test().await,
        Some("status") => return install::print_status(args.iter().any(|a| a == "--json")),
        Some("config") => return install::print_config(&args[2..]),
        Some(cmd @ ("install" | "uninstall")) => {
            let mut opts = install::parse_args(&args[2..])?;
            opts.uninstall = cmd == "uninstall";
            return install::run(opts);
        }
        _ => {}
    }
    let server = Beeust::new();
    let service = server.clone().serve(rmcp::transport::stdio()).await?;
    let result = service.waiting().await;
    // Client went away: free the screen and switch the glow off. (If we crash
    // instead, the OS drops the lock and the extension notices we're gone.)
    server.release("the agent disconnected").await;
    result?;
    Ok(())
}

/// Print the window list and cycle the glow states. Touches no input.
async fn border_test() -> anyhow::Result<()> {
    let cfg = Config::load()?;
    let platform = platform::Platform::detect();
    println!("desktop: {platform} (computer use {})", platform.support().as_str());
    let shell = Shell::connect().await?;
    let wins = shell.windows().await.with_context(|| platform.overlay_hint())?;
    for w in &wins {
        println!(
            "{:<40} {:>5},{:<5} {:>5}x{:<5} focused={} visible={} blocked={}",
            w.app_id, w.x, w.y, w.w, w.h, w.focused, w.visible, cfg.is_blocked(&w.app_id)
        );
    }
    let (c, w) = (cfg.border_color.as_str(), cfg.border_width);
    shell.set_state(GlowState::Session, c, w, "Glow test").await?;
    println!("session glow (pulsing) for 4s");
    tokio::time::sleep(Duration::from_secs(4)).await;
    shell.set_state(GlowState::Acting, c, w, "Glow test").await?;
    println!("acting glow (steady) for 3s");
    tokio::time::sleep(Duration::from_secs(3)).await;
    shell.set_state(GlowState::Off, c, w, "").await.map_err(|e| anyhow!(e))?;
    println!("off");
    Ok(())
}
