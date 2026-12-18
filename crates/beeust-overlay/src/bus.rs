//! The `org.beeust.Shell` service (docs/shell-protocol.md) and its safety
//! rules: the glow goes dark 30 s after the last SetState, and at once when
//! the client that lit it leaves the bus.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use futures_util::StreamExt as _;
use tokio::sync::mpsc::UnboundedSender;
use zbus::message::Header;
use zbus::{fdo, interface};

use crate::ewmh::Ewmh;
use crate::kwin::{BRIDGE_PATH, KWin, WindowInfo};

pub const NAME: &str = "org.beeust.Shell";
const PATH: &str = "/org/beeust/Shell";
/// Go dark if Beeust stops sending state/heartbeats for this long.
const WATCHDOG: Duration = Duration::from_secs(30);

/// What the GTK side should draw.
#[derive(Debug, Clone)]
pub enum Cmd {
    State { state: u32, color: String, size: u32, label: String },
    Area { x: i32, y: i32, w: i32, h: i32 },
    Hint { x: f64, y: f64, text: String },
}

/// Where windows and the pointer come from.
pub enum Source {
    KWin(Arc<KWin>),
    X11(Mutex<Ewmh>),
}

impl Source {
    async fn windows(&self) -> anyhow::Result<Vec<WindowInfo>> {
        match self {
            Source::KWin(k) => k.windows().await,
            Source::X11(e) => e.lock().unwrap().windows(),
        }
    }

    async fn pointer(&self) -> anyhow::Result<(f64, f64)> {
        match self {
            Source::KWin(k) => k.pointer().await,
            Source::X11(e) => e.lock().unwrap().pointer(),
        }
    }
}

/// Written by the GTK side, read over D-Bus.
#[derive(Default)]
pub struct Shared {
    pub layout_generation: AtomicU32,
}

/// Who lit the glow and when we last heard from them.
#[derive(Default)]
struct Lit {
    owner: Option<String>,
    last: Option<Instant>,
}

struct Shell {
    tx: UnboundedSender<Cmd>,
    shared: Arc<Shared>,
    source: Arc<Source>,
    lit: Arc<Mutex<Lit>>,
}

#[interface(name = "org.beeust.Shell")]
impl Shell {
    #[zbus(property)]
    fn version(&self) -> u32 {
        4
    }

    fn set_state(&self, #[zbus(header)] hdr: Header<'_>, state: u32, color: String, size: u32, label: String) {
        {
            let mut lit = self.lit.lock().unwrap();
            if state == 0 {
                *lit = Lit::default();
            } else {
                lit.owner = hdr.sender().map(|s| s.to_string());
                lit.last = Some(Instant::now());
            }
        }
        let _ = self.tx.send(Cmd::State { state, color, size, label });
    }

    fn set_area(&self, x: i32, y: i32, w: i32, h: i32) {
        let _ = self.tx.send(Cmd::Area { x, y, w, h });
    }

    fn show_hint(&self, x: f64, y: f64, text: String) {
        let _ = self.tx.send(Cmd::Hint { x, y, text });
    }

    async fn get_windows(&self) -> fdo::Result<String> {
        let wins = self.source.windows().await.map_err(failed)?;
        serde_json::to_string(&wins).map_err(|e| fdo::Error::Failed(e.to_string()))
    }

    async fn get_pointer(&self) -> fdo::Result<(f64, f64)> {
        self.source.pointer().await.map_err(failed)
    }

    fn get_layout_generation(&self) -> u32 {
        self.shared.layout_generation.load(Ordering::Relaxed)
    }
}

/// Where the KWin query scripts send their answers.
struct Bridge {
    kwin: Arc<KWin>,
}

#[interface(name = "org.beeust.KWinBridge")]
impl Bridge {
    async fn report(&self, #[zbus(header)] hdr: Header<'_>, token: String, json: String) -> fdo::Result<()> {
        let sender = hdr.sender().map(|s| s.to_string());
        self.kwin.report(sender.as_deref(), &token, json).await.map_err(failed)
    }
}

fn failed(e: anyhow::Error) -> fdo::Error {
    fdo::Error::Failed(format!("{e:#}"))
}

/// Serve until the process exits. Fails if another provider (the GNOME
/// extension, or another copy of this) already owns the name.
pub async fn run(tx: UnboundedSender<Cmd>, shared: Arc<Shared>, x11: bool) -> Result<()> {
    let conn = zbus::Connection::session().await.context("no session bus")?;
    let source = if x11 {
        Source::X11(Mutex::new(Ewmh::connect()?))
    } else {
        let kwin = Arc::new(KWin::new(conn.clone())?);
        conn.object_server().at(BRIDGE_PATH, Bridge { kwin: kwin.clone() }).await?;
        Source::KWin(kwin)
    };
    let lit = Arc::new(Mutex::new(Lit::default()));
    conn.object_server()
        .at(PATH, Shell { tx: tx.clone(), shared, source: Arc::new(source), lit: lit.clone() })
        .await?;
    let flags = fdo::RequestNameFlags::ALLOW_REPLACEMENT | fdo::RequestNameFlags::DO_NOT_QUEUE;
    match conn.request_name_with_flags(NAME, flags).await? {
        fdo::RequestNameReply::PrimaryOwner | fdo::RequestNameReply::AlreadyOwner => {}
        _ => anyhow::bail!("{NAME} is already provided by something else (the GNOME extension, or another beeust-overlay)"),
    }

    let dbus = fdo::DBusProxy::new(&conn).await?;
    let mut owners = dbus.receive_name_owner_changed().await?;
    let mut lost = dbus.receive_name_lost().await?;
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    let off = || {
        let _ = tx.send(Cmd::State { state: 0, color: String::new(), size: 0, label: String::new() });
    };
    loop {
        tokio::select! {
            _ = tick.tick() => {
                let mut l = lit.lock().unwrap();
                if l.last.is_some_and(|t| t.elapsed() >= WATCHDOG) {
                    *l = Lit::default();
                    off();
                }
            }
            Some(change) = owners.next() => {
                let Ok(args) = change.args() else { continue };
                if args.new_owner().is_none() {
                    let mut l = lit.lock().unwrap();
                    if l.owner.as_deref() == Some(args.name().as_str()) {
                        *l = Lit::default();
                        off();
                    }
                }
            }
            Some(_) = lost.next() => {
                // A newer provider took over: stop drawing and leave.
                off();
                anyhow::bail!("another provider replaced this one");
            }
        }
    }
}
