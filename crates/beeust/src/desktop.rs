//! The screen an agent controls: input, and screenshots of the one monitor it
//! was given. Two backends with the same surface: the XDG portals on Wayland
//! (GNOME, KDE Plasma) and XTest/GetImage on X11. Which one is used comes from
//! `beeust_config::platform`.

use std::io::Cursor;

use anyhow::Result;
use beeust_config::platform::{Platform, SessionType};
use image::imageops::FilterType;

use crate::portal::Portal;
use crate::x11::X11;

pub const BTN_LEFT: i32 = 0x110;
pub const BTN_RIGHT: i32 = 0x111;
pub const BTN_MIDDLE: i32 = 0x112;

enum Backend {
    Portal(Portal),
    X11(X11),
}

pub struct Desktop {
    backend: Backend,
    /// Logical size of the shared monitor: the coordinate space for pointer motion.
    pub size: (u32, u32),
    /// Where the shared monitor sits in the desktop layout (logical), if known.
    /// Lets the glow light only that screen.
    pub area: Option<(i32, i32, i32, i32)>,
}

impl Desktop {
    pub async fn connect() -> Result<Self> {
        if Platform::detect().session == SessionType::X11 {
            Ok(Self::from_x11(X11::connect().await?))
        } else {
            Ok(Self::from_portal(Portal::connect().await?))
        }
    }

    /// Re-share the same screen after a display change, without asking again.
    pub async fn reconnect() -> Result<Self> {
        if Platform::detect().session == SessionType::X11 {
            Ok(Self::from_x11(X11::connect().await?))
        } else {
            Ok(Self::from_portal(Portal::reconnect().await?))
        }
    }

    fn from_portal(p: Portal) -> Self {
        Self { size: p.size, area: p.area, backend: Backend::Portal(p) }
    }

    fn from_x11(x: X11) -> Self {
        Self { size: x.size, area: Some(x.area), backend: Backend::X11(x) }
    }

    /// Top-left of the shared screen in the desktop layout. Pointer motion
    /// and `size` are relative to this; the Shell reports global coordinates.
    pub fn origin(&self) -> (i32, i32) {
        match &self.backend {
            Backend::Portal(p) => p.origin(),
            Backend::X11(x) => x.origin(),
        }
    }

    /// PNG screenshot scaled to at most `max_width`, with `redact` rectangles
    /// (logical, relative to the shared screen) blacked out. Returns (png,
    /// scale, image size) where logical_px = image_px * scale.
    pub async fn screenshot_png(
        &self,
        max_width: u32,
        redact: Vec<(i32, i32, i32, i32)>,
    ) -> Result<(Vec<u8>, f64, (u32, u32))> {
        let img = match &self.backend {
            Backend::Portal(p) => p.frame_rgb().await?,
            Backend::X11(x) => x.frame_rgb().await?,
        };
        let logical_w = self.size.0.max(1);
        tokio::task::spawn_blocking(move || encode(img, logical_w, redact, max_width)).await?
    }

    /// End the session's hold on the screen (on Wayland the screen-sharing
    /// indicator goes away). Saved approvals stay.
    pub async fn close(&self) {
        match &self.backend {
            Backend::Portal(p) => p.close().await,
            Backend::X11(x) => x.close().await,
        }
    }

    pub async fn move_to(&self, x: f64, y: f64) -> Result<()> {
        match &self.backend {
            Backend::Portal(p) => p.move_to(x, y).await,
            Backend::X11(d) => d.move_to(x, y).await,
        }
    }

    pub async fn button(&self, button: i32, pressed: bool) -> Result<()> {
        match &self.backend {
            Backend::Portal(p) => p.button(button, pressed).await,
            Backend::X11(x) => x.button(button, pressed).await,
        }
    }

    pub async fn scroll(&self, dx: i32, dy: i32) -> Result<()> {
        match &self.backend {
            Backend::Portal(p) => p.scroll(dx, dy).await,
            Backend::X11(x) => x.scroll(dx, dy).await,
        }
    }

    pub async fn keysym(&self, sym: u32, pressed: bool) -> Result<()> {
        match &self.backend {
            Backend::Portal(p) => p.keysym(sym, pressed).await,
            Backend::X11(x) => x.keysym(sym, pressed).await,
        }
    }
}

fn encode(
    mut img: image::RgbImage,
    logical_w: u32,
    redact: Vec<(i32, i32, i32, i32)>,
    max_width: u32,
) -> Result<(Vec<u8>, f64, (u32, u32))> {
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
}
