//! PipeWire frame grabber. Runs its own PipeWire main loop on a dedicated
//! thread and keeps only the most recent frame in memory.

use std::os::fd::OwnedFd;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, anyhow};
use pipewire as pw;
use pw::spa;
use spa::param::video::VideoFormat;
use spa::pod::Pod;

#[derive(Clone)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub stride: usize,
    pub format: VideoFormat,
    pub data: Vec<u8>,
    pub at: Instant,
}

impl Frame {
    /// Convert to packed RGB8.
    pub fn to_rgb(&self) -> Result<image::RgbImage> {
        let (w, h) = (self.width as usize, self.height as usize);
        let (bpp, order): (usize, [usize; 3]) = match self.format {
            VideoFormat::BGRx | VideoFormat::BGRA => (4, [2, 1, 0]),
            VideoFormat::RGBx | VideoFormat::RGBA => (4, [0, 1, 2]),
            VideoFormat::xRGB | VideoFormat::ARGB => (4, [1, 2, 3]),
            VideoFormat::xBGR | VideoFormat::ABGR => (4, [3, 2, 1]),
            VideoFormat::RGB => (3, [0, 1, 2]),
            VideoFormat::BGR => (3, [2, 1, 0]),
            f => return Err(anyhow!("unsupported pixel format {f:?}")),
        };
        let mut out = Vec::with_capacity(w * h * 3);
        for row in 0..h {
            let line = &self.data[row * self.stride..row * self.stride + w * bpp];
            for px in line.chunks_exact(bpp) {
                out.extend_from_slice(&[px[order[0]], px[order[1]], px[order[2]]]);
            }
        }
        image::RgbImage::from_raw(self.width, self.height, out).context("frame buffer size mismatch")
    }
}

pub type Latest = Arc<Mutex<Option<Frame>>>;

struct UserData {
    info: spa::param::video::VideoInfoRaw,
    latest: Latest,
}

/// Stops the capture thread when sent `()` (or dropped along with Desktop).
pub type Quit = pw::channel::Sender<()>;

/// Spawn the capture thread for `node` on the portal-provided PipeWire `fd`.
pub fn spawn(fd: OwnedFd, node: u32) -> (Latest, Quit) {
    let latest: Latest = Arc::new(Mutex::new(None));
    let out = latest.clone();
    let (quit_tx, quit_rx) = pw::channel::channel::<()>();
    std::thread::Builder::new()
        .name("pipewire-capture".into())
        .spawn(move || {
            if let Err(e) = run(fd, node, out, quit_rx) {
                eprintln!("beeust: capture thread stopped: {e:#}");
            }
        })
        .expect("spawn capture thread");
    (latest, quit_tx)
}

fn run(fd: OwnedFd, node: u32, latest: Latest, quit: pw::channel::Receiver<()>) -> Result<()> {
    pw::init();
    let mainloop = pw::main_loop::MainLoopRc::new(None)?;
    let _quit = quit.attach(mainloop.loop_(), {
        let mainloop = mainloop.clone();
        move |()| mainloop.quit()
    });
    let context = pw::context::ContextRc::new(&mainloop, None)?;
    let core = context.connect_fd_rc(fd, None)?;

    let stream = pw::stream::StreamBox::new(
        &core,
        "beeust-capture",
        pw::properties::properties! {
            *pw::keys::MEDIA_TYPE => "Video",
            *pw::keys::MEDIA_CATEGORY => "Capture",
            *pw::keys::MEDIA_ROLE => "Screen",
        },
    )?;

    let _listener = stream
        .add_local_listener_with_user_data(UserData { info: Default::default(), latest })
        .param_changed(|_, ud, id, param| {
            let Some(param) = param else { return };
            if id != spa::param::ParamType::Format.as_raw() {
                return;
            }
            if ud.info.parse(param).is_err() {
                eprintln!("beeust: could not parse video format");
            }
        })
        .process(|stream, ud| {
            let Some(mut buffer) = stream.dequeue_buffer() else { return };
            let datas = buffer.datas_mut();
            let Some(d) = datas.first_mut() else { return };
            let (offset, stride) =
                (d.chunk().offset() as usize, d.chunk().stride());
            let Some(bytes) = d.data() else { return };
            let size = ud.info.size();
            let (w, h) = (size.width, size.height);
            let stride = if stride > 0 { stride as usize } else { bytes.len() / h.max(1) as usize };
            let needed = stride * h as usize;
            if w == 0 || h == 0 || bytes.len() < offset + needed {
                return;
            }
            let frame = Frame {
                width: w,
                height: h,
                stride,
                format: ud.info.format(),
                data: bytes[offset..offset + needed].to_vec(),
                at: Instant::now(),
            };
            *ud.latest.lock().unwrap() = Some(frame);
        })
        .register()?;

    // Ask for packed RGB-ish formats in shared memory (no DMA-BUF modifiers).
    let obj = spa::pod::object!(
        spa::utils::SpaTypes::ObjectParamFormat,
        spa::param::ParamType::EnumFormat,
        spa::pod::property!(spa::param::format::FormatProperties::MediaType, Id,
            spa::param::format::MediaType::Video),
        spa::pod::property!(spa::param::format::FormatProperties::MediaSubtype, Id,
            spa::param::format::MediaSubtype::Raw),
        spa::pod::property!(spa::param::format::FormatProperties::VideoFormat, Choice, Enum, Id,
            VideoFormat::BGRx, VideoFormat::BGRx, VideoFormat::BGRA, VideoFormat::RGBx,
            VideoFormat::RGBA, VideoFormat::xRGB, VideoFormat::xBGR, VideoFormat::RGB, VideoFormat::BGR),
        spa::pod::property!(spa::param::format::FormatProperties::VideoSize, Choice, Range, Rectangle,
            spa::utils::Rectangle { width: 1920, height: 1080 },
            spa::utils::Rectangle { width: 1, height: 1 },
            spa::utils::Rectangle { width: 16384, height: 16384 }),
        spa::pod::property!(spa::param::format::FormatProperties::VideoFramerate, Choice, Range, Fraction,
            spa::utils::Fraction { num: 30, denom: 1 },
            spa::utils::Fraction { num: 0, denom: 1 },
            spa::utils::Fraction { num: 240, denom: 1 }),
    );
    let values: Vec<u8> = spa::pod::serialize::PodSerializer::serialize(
        std::io::Cursor::new(Vec::new()),
        &spa::pod::Value::Object(obj),
    )?
    .0
    .into_inner();
    let mut params = [Pod::from_bytes(&values).context("bad format pod")?];

    stream.connect(
        spa::utils::Direction::Input,
        Some(node),
        pw::stream::StreamFlags::AUTOCONNECT | pw::stream::StreamFlags::MAP_BUFFERS,
        &mut params,
    )?;

    mainloop.run();
    Ok(())
}

/// Return the latest frame once the screen has settled: no new frame for
/// `quiet`, measured from the newest of (latest frame, `since`). GNOME only
/// sends frames on damage, so a static screen settles immediately, while a
/// repainting app is waited out (up to `max`).
pub fn wait_settled(latest: &Latest, since: Instant, quiet: Duration, max: Duration) -> Option<Frame> {
    let deadline = Instant::now() + max;
    loop {
        let now = Instant::now();
        let guard = latest.lock().unwrap();
        if let Some(f) = guard.as_ref() {
            if now.saturating_duration_since(f.at.max(since)) >= quiet || now >= deadline {
                return Some(f.clone());
            }
        } else if now >= deadline {
            return None;
        }
        drop(guard);
        std::thread::sleep(Duration::from_millis(10));
    }
}
