//! Wayland desktop control via the XDG RemoteDesktop + ScreenCast portals.
//! One consent dialog grants input injection and a PipeWire video stream; the
//! restore token is persisted so later runs reconnect silently.

use std::io::Cursor;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow};
use ashpd::desktop::remote_desktop::{Axis, DeviceType, KeyState, RemoteDesktop, SelectDevicesOptions};
use ashpd::desktop::screencast::{CursorMode, Screencast, SelectSourcesOptions, SourceType};
use ashpd::desktop::{PersistMode, Session};
use image::imageops::FilterType;

use beeust_config::token_path;

use crate::capture::{self, Latest};

pub const BTN_LEFT: i32 = 0x110;
pub const BTN_RIGHT: i32 = 0x111;
pub const BTN_MIDDLE: i32 = 0x112;


/// The portal session started but granted no screen stream.
#[derive(Debug)]
struct NoStream;

impl std::fmt::Display for NoStream {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("no screen stream granted")
    }
}

impl std::error::Error for NoStream {}

pub struct Desktop {
    rd: RemoteDesktop,
    session: Session<RemoteDesktop>,
    pub node: u32,
    /// Logical stream size: the coordinate space for absolute pointer motion.
    pub size: (u32, u32),
    /// Where the shared monitor sits in the desktop layout (logical), if the
    /// portal said. Lets the glow light only that screen.
    pub area: Option<(i32, i32, i32, i32)>,
    latest: Latest,
    quit: capture::Quit,
}

impl Desktop {
    /// Connect using the saved approval. If GNOME accepts it but grants no
    /// screen (the saved monitor is gone, e.g. after a display change), drop
    /// it and ask again with the consent dialog.
    pub async fn connect() -> Result<Self> {
        let token = std::fs::read_to_string(token_path()).ok().map(|s| s.trim().to_owned());
        match Self::connect_with(token.as_deref()).await {
            Err(e) if token.is_some() && e.is::<NoStream>() => {
                let _ = std::fs::remove_file(token_path());
                Self::connect_with(None).await
            }
            r => r,
        }
    }

    async fn connect_with(token: Option<&str>) -> Result<Self> {
        let rd = RemoteDesktop::new().await.context("RemoteDesktop portal unavailable")?;
        let sc = Screencast::new().await.context("ScreenCast portal unavailable")?;
        let session = rd.create_session(Default::default()).await?;

        rd.select_devices(
            &session,
            SelectDevicesOptions::default()
                .set_devices(DeviceType::KEYBOARD | DeviceType::POINTER)
                .set_persist_mode(PersistMode::ExplicitlyRevoked)
                .set_restore_token(token),
        )
        .await?;
        sc.select_sources(
            &session,
            SelectSourcesOptions::default()
                .set_sources(SourceType::MONITOR)
                .set_multiple(false)
                .set_cursor_mode(CursorMode::EMBEDDED),
        )
        .await?;

        let started = rd
            .start(&session, None, Default::default())
            .await?
            .response()
            .context("access was denied in the consent dialog")?;
        if let Some(tok) = started.restore_token() {
            let p = token_path();
            if let Some(dir) = p.parent() {
                std::fs::create_dir_all(dir)?;
            }
            std::fs::write(&p, tok)?;
        }
        let Some(stream) = started.streams().first() else {
            let _ = session.close().await;
            return Err(NoStream.into());
        };
        let node = stream.pipe_wire_node_id();
        let (w, h) = stream.size().unwrap_or((0, 0));
        let area = stream.position().filter(|_| w > 0 && h > 0).map(|(x, y)| (x, y, w, h));

        let fd = sc.open_pipe_wire_remote(&session, Default::default()).await?;
        let (latest, quit) = capture::spawn(fd, node);

        let mut d = Desktop {
            rd,
            session,
            node,
            size: (w as u32, h as u32),
            area,
            latest,
            quit,
        };
        if d.size.0 == 0 {
            let f = d.frame(Duration::from_secs(3)).await?;
            d.size = (f.width, f.height);
        }
        Ok(d)
    }

    async fn frame(&self, max: Duration) -> Result<capture::Frame> {
        let latest = self.latest.clone();
        // Input always precedes this call, so measuring quiet from now covers
        // both the app's repaint and the border appearing.
        let since = Instant::now();
        tokio::task::spawn_blocking(move || {
            capture::wait_settled(&latest, since, Duration::from_millis(250), max)
        })
        .await?
        .ok_or_else(|| anyhow!("no frame received from PipeWire yet"))
    }

    /// PNG screenshot scaled to at most `max_width`. Returns (png, scale) where
    /// logical_px = image_px * scale.
    pub async fn screenshot_png(
        &self,
        max_width: u32,
        redact: Vec<(i32, i32, i32, i32)>,
    ) -> Result<(Vec<u8>, f64, (u32, u32))> {
        let frame = self.frame(Duration::from_millis(2000)).await?;
        let logical_w = self.size.0.max(1);
        tokio::task::spawn_blocking(move || {
            let mut img = frame.to_rgb()?;
            // Logical → frame pixels (differs under fractional/HiDPI scaling).
            let k = img.width() as f64 / logical_w as f64;
            for (x, y, w, h) in redact {
                let x0 = ((x as f64 * k).floor().max(0.0) as u32).min(img.width());
                let y0 = ((y as f64 * k).floor().max(0.0) as u32).min(img.height());
                let x1 = (((x + w) as f64 * k).ceil().max(0.0) as u32).min(img.width());
                let y1 = (((y + h) as f64 * k).ceil().max(0.0) as u32).min(img.height());
                for py in y0..y1 {
                    for px in x0..x1 {
                        img.put_pixel(px, py, image::Rgb([24, 24, 27]));
                    }
                }
            }
            if img.width() > max_width {
                let h = (img.height() as f64 * max_width as f64 / img.width() as f64).round() as u32;
                img = image::imageops::resize(&img, max_width, h, FilterType::Triangle);
            }
            let mut png = Vec::new();
            img.write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)?;
            Ok((png, logical_w as f64 / img.width() as f64, (img.width(), img.height())))
        })
        .await?
    }

    /// End the portal session (GNOME's screen-sharing indicator goes away)
    /// and stop capturing. The saved approval stays, so the next session
    /// reconnects without a dialog.
    pub async fn close(&self) {
        let _ = self.quit.send(());
        let _ = self.session.close().await;
    }

    pub async fn move_to(&self, x: f64, y: f64) -> Result<()> {
        let x = x.clamp(0.0, self.size.0 as f64 - 1.0);
        let y = y.clamp(0.0, self.size.1 as f64 - 1.0);
        self.rd
            .notify_pointer_motion_absolute(&self.session, self.node, x, y, Default::default())
            .await?;
        Ok(())
    }

    pub async fn button(&self, button: i32, pressed: bool) -> Result<()> {
        self.rd
            .notify_pointer_button(&self.session, button, state(pressed), Default::default())
            .await?;
        Ok(())
    }

    pub async fn scroll(&self, dx: i32, dy: i32) -> Result<()> {
        if dy != 0 {
            self.rd
                .notify_pointer_axis_discrete(&self.session, Axis::Vertical, dy, Default::default())
                .await?;
        }
        if dx != 0 {
            self.rd
                .notify_pointer_axis_discrete(&self.session, Axis::Horizontal, dx, Default::default())
                .await?;
        }
        Ok(())
    }

    pub async fn keysym(&self, sym: u32, pressed: bool) -> Result<()> {
        self.rd
            .notify_keyboard_keysym(&self.session, sym as i32, state(pressed), Default::default())
            .await?;
        Ok(())
    }

}

fn state(pressed: bool) -> KeyState {
    if pressed { KeyState::Pressed } else { KeyState::Released }
}
