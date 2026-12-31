//! Screen capture for the screen colour picker (F04.01): every monitor's pixels and ICC profile,
//! taken once when the picker opens. The UI side is `craft_color_ui::ui::screen_picker`.
//!
//! Backends: X11 (`GetImage` per RandR monitor, `_ICC_PROFILE` properties), Wayland (the
//! Screenshot portal's `PickColor`, where the compositor's own picker returns one colour), macOS (CoreGraphics window-list image per display, the
//! image's colour space), Windows (`xcap` per monitor, no profile), the web (the browser's
//! EyeDropper, which returns one colour). Sessions without a display and browsers without the
//! EyeDropper have no capture: [`capture`] returns [`ScreenError::Unsupported`].

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError};

use craft_host::Wake;

/// One monitor's capture.
#[derive(Clone, Debug, PartialEq)]
pub struct ScreenImage {
    /// Where the monitor sits in the virtual desktop, in physical pixels. macOS lays displays out in points, so there it
    /// is the display's origin in points times its own `scale`: with displays at different scales these pixel rects can
    /// overlap, and `origin / scale` (the rect in points) tells which display holds a point.
    pub origin: [i32; 2],
    /// Pixels per row and rows.
    pub size: [u32; 2],
    /// The monitor's scale factor (points to pixels).
    pub scale: f32,
    /// Straight RGBA, row-major, `size[0] * size[1] * 4` bytes.
    pub rgba: Arc<Vec<u8>>,
    /// The monitor's ICC profile bytes when the system has one; the picker converts samples to
    /// sRGB through it.
    pub icc_profile: Option<Arc<Vec<u8>>>,
    /// The monitor's name as the system gives it ("DP-1", "Built-in Retina Display").
    pub name: String,
}

/// What a finished capture holds.
#[derive(Clone, Debug, PartialEq)]
pub enum Capture {
    /// Every monitor's pixels, primary first; the picker shows them and the user picks one.
    Images(Vec<ScreenImage>),
    /// The colour the user picked in the compositor's own picker (Wayland), as sRGB, 0 to 1 each.
    Color([f32; 3]),
}

/// Why a capture failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ScreenError {
    /// No backend on this platform (web) or display session.
    Unsupported,
    /// The user declined the portal's request (Wayland) or the OS's screen-recording permission
    /// (macOS).
    Denied,
    /// [`CaptureHandle::cancel`] was called before the capture finished.
    Cancelled,
    /// Something else, with the backend's message.
    Failed(String),
}

/// A capture in flight on a worker thread; dropping it cancels.
pub struct CaptureHandle {
    stop: Arc<AtomicBool>,
    result: Receiver<Result<Capture, ScreenError>>,
}

impl CaptureHandle {
    /// The capture, once it has finished; `None` while it is still running.
    pub fn try_take(&self) -> Option<Result<Capture, ScreenError>> {
        match self.result.try_recv() {
            Ok(result) => Some(result),
            Err(TryRecvError::Empty) if self.stop.load(Ordering::Relaxed) => Some(Err(ScreenError::Cancelled)),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) if self.stop.load(Ordering::Relaxed) => Some(Err(ScreenError::Cancelled)),
            Err(TryRecvError::Disconnected) => Some(Err(ScreenError::Failed("the capture thread ended without a result".into()))),
        }
    }

    /// Stops a capture that has not finished; a later `try_take` gives `Cancelled`.
    pub fn cancel(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl Drop for CaptureHandle {
    fn drop(&mut self) {
        self.cancel();
    }
}

/// Starts capturing on a worker thread: every monitor's image, in monitor order with the primary
/// first (sizes validated against [`MAX_PIXELS`] per image), or on Wayland the one colour the
/// compositor's picker returns. `scale` is the app's native pixels per point, the monitors'
/// scale on X11, which reports none. `wake` runs once the result (or a failure) is ready to
/// take, so the UI polls with [`CaptureHandle::try_take`] only in the frame that follows. On the
/// web the browser's EyeDropper picks the one colour; the browser has no threads, so its promise
/// settles on the page's event loop instead of a worker.
pub fn capture(scale: f32, wake: Wake) -> CaptureHandle {
    #[cfg(target_arch = "wasm32")]
    {
        let _ = scale;
        web::capture(wake)
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        spawn(wake, move |stop| run(stop, scale))
    }
}

/// Whether the browser has the EyeDropper API. The runtime's install sets `Caps::SCREEN_CAPTURE` from it, so the
/// picker's button shows only where a pick can work. Native builds take the capability from `Caps::native`; a session
/// without a display answers [`ScreenError::Unsupported`] at its first capture.
#[cfg(target_arch = "wasm32")]
pub fn available() -> bool {
    web::available()
}

/// Runs `job` on the capture thread and calls `wake` after its result is queued.
#[cfg(not(target_arch = "wasm32"))]
fn spawn(wake: Wake, job: impl FnOnce(&AtomicBool) -> Result<Capture, ScreenError> + Send + 'static) -> CaptureHandle {
    let stop = Arc::new(AtomicBool::new(false));
    let (tx, rx) = std::sync::mpsc::channel();
    let worker_stop = stop.clone();
    let fallback = tx.clone();
    let worker_wake = wake.clone();
    let spawned = std::thread::Builder::new().name("screen-capture".into()).spawn(move || {
        let _ = tx.send(job(&worker_stop));
        worker_wake.wake();
    });
    if let Err(e) = spawned {
        let _ = fallback.send(Err(ScreenError::Failed(format!("could not start the capture thread: {e}"))));
        wake.wake();
    }
    CaptureHandle { stop, result: rx }
}

#[cfg(all(unix, not(target_os = "macos"), not(target_arch = "wasm32")))]
fn run(stop: &AtomicBool, scale: f32) -> Result<Capture, ScreenError> {
    backend::capture(stop, scale)
}

#[cfg(not(any(all(unix, not(target_os = "macos"), not(target_arch = "wasm32")), target_arch = "wasm32")))]
fn run(stop: &AtomicBool, _scale: f32) -> Result<Capture, ScreenError> {
    backend::capture(stop).map(Capture::Images)
}

/// The scale a monitor image gets: the app's native pixels per point, or 1 when it has none.
#[cfg(all(unix, not(target_os = "macos"), not(target_arch = "wasm32")))]
fn usable_scale(scale: f32) -> f32 {
    if scale.is_finite() && scale > 0.0 { scale } else { 1.0 }
}

/// The portal's `PickColor` answer as sRGB, `Failed` when a channel is outside 0 to 1.
#[cfg(all(unix, not(target_os = "macos"), not(target_arch = "wasm32")))]
fn picked_color(rgb: [f64; 3]) -> Result<Capture, ScreenError> {
    if rgb.iter().any(|v| !v.is_finite() || !(0.0..=1.0).contains(v)) {
        return Err(ScreenError::Failed("the desktop color picker returned an invalid color".into()));
    }
    Ok(Capture::Color(rgb.map(|v| v as f32)))
}

/// The browser EyeDropper's `sRGBHex` answer, `#rrggbb`, as sRGB, 0 to 1 each. `None` for any other text.
#[cfg(any(test, all(target_arch = "wasm32", feature = "browser")))]
fn eyedropper_color(hex: &str) -> Option<[f32; 3]> {
    let digits = hex.strip_prefix('#')?;
    // `from_str_radix` accepts a leading '+', so require plain hex digits first.
    if digits.len() != 6 || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let channel = |i: usize| digits.get(i..i + 2).and_then(|pair| u8::from_str_radix(pair, 16).ok()).map(|v| f32::from(v) / 255.0);
    Some([channel(0)?, channel(2)?, channel(4)?])
}

/// The colour in the portal's `PickColor` answer, a `(ddd)` structure; `None` for a value of another shape.
#[cfg(all(unix, not(target_os = "macos"), not(target_arch = "wasm32")))]
fn portal_color(value: &zbus::zvariant::Value<'_>) -> Option<[f64; 3]> {
    use zbus::zvariant::Value;
    match value {
        Value::Structure(s) => match s.fields() {
            [Value::F64(r), Value::F64(g), Value::F64(b)] => Some([*r, *g, *b]),
            _ => None,
        },
        _ => None,
    }
}

/// The most pixels one monitor image may hold (64 M); larger captures fail with `Failed`.
pub const MAX_PIXELS: usize = 64 * 1024 * 1024;

/// The most monitors one capture covers.
#[cfg(any(all(unix, not(target_os = "macos"), not(target_arch = "wasm32")), target_os = "macos", windows))]
const MAX_MONITORS: usize = 16;

/// Pixel count of a `width` x `height` image, within `1..=MAX_PIXELS`.
#[cfg(any(all(unix, not(target_os = "macos"), not(target_arch = "wasm32")), target_os = "macos", windows, test))]
fn pixel_count(width: usize, height: usize) -> Result<usize, ScreenError> {
    width
        .checked_mul(height)
        .filter(|&n| n > 0 && n <= MAX_PIXELS)
        .ok_or_else(|| ScreenError::Failed("the screen capture exceeds the 64 MP memory budget".into()))
}

/// Adds one image's pixels to the running total of a capture; the sum stays within `MAX_PIXELS`.
#[cfg(any(all(unix, not(target_os = "macos"), not(target_arch = "wasm32")), target_os = "macos", windows))]
fn add_to_budget(total: usize, width: usize, height: usize) -> Result<usize, ScreenError> {
    total
        .checked_add(pixel_count(width, height)?)
        .filter(|&n| n <= MAX_PIXELS)
        .ok_or_else(|| ScreenError::Failed("the monitors together exceed the 64 MP memory budget".into()))
}

/// Validates the row stride of a padded pixel buffer and returns the buffer length it implies.
#[cfg(any(target_os = "macos", test))]
fn checked_stride(width: usize, height: usize, stride: usize) -> Result<usize, ScreenError> {
    pixel_count(width, height)?;
    let row = width.checked_mul(4).ok_or_else(|| ScreenError::Failed("invalid screen row".into()))?;
    if stride < row || stride > row.saturating_add(4096) {
        return Err(ScreenError::Failed("invalid screen row stride".into()));
    }
    stride
        .checked_mul(height)
        .filter(|&n| n <= MAX_PIXELS.saturating_mul(4))
        .ok_or_else(|| ScreenError::Failed("the screen buffer exceeds the memory budget".into()))
}

/// Unpacks a strided 8-bit-per-channel buffer to straight, opaque RGBA. `order` gives the byte
/// index of R, G, B and A in a source pixel; `premultiplied` colours are divided by alpha;
/// `opaque` ignores the alpha byte.
#[cfg(any(target_os = "macos", test))]
fn unpack_rgba(
    bytes: &[u8],
    width: usize,
    height: usize,
    stride: usize,
    order: [usize; 4],
    premultiplied: bool,
    opaque: bool,
) -> Result<Vec<u8>, ScreenError> {
    let length = checked_stride(width, height, stride)?;
    if bytes.len() < length || order.iter().any(|&i| i > 3) {
        return Err(ScreenError::Failed("invalid screen pixel buffer".into()));
    }
    let mut out = Vec::with_capacity(pixel_count(width, height)?.saturating_mul(4));
    for row in bytes.chunks_exact(stride).take(height) {
        for p in row[..width * 4].as_chunks::<4>().0 {
            let a = if opaque { 255 } else { p[order[3]] };
            for &i in &order[..3] {
                let v = u32::from(p[i]);
                out.push(if premultiplied && a != 255 {
                    if a == 0 { 0 } else { ((v * 255 + u32::from(a) / 2) / u32::from(a)).min(255) as u8 }
                } else {
                    v as u8
                });
            }
            out.push(255);
        }
    }
    Ok(out)
}

#[cfg(all(unix, not(target_os = "macos"), not(target_arch = "wasm32")))]
mod backend {
    use super::{
        Arc, AtomicBool, Capture, MAX_MONITORS, Ordering, ScreenError, ScreenImage, add_to_budget, picked_color, pixel_count, portal_answer,
        portal_color, usable_scale,
    };

    const MAX_ICC_PROFILE_BYTES: usize = 1024 * 1024;
    /// Length limit of the property reads, in 32-bit units.
    const ICC_PROPERTY_LONG_LENGTH: u32 = 256 * 1024;
    const PORTAL_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(120);

    /// X11 sessions use `GetImage`; Wayland sessions (also when XWayland is present, which
    /// shows only black for other clients) go through the portal's `PickColor`.
    pub fn capture(stop: &AtomicBool, scale: f32) -> Result<Capture, ScreenError> {
        let wayland =
            std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty()) || std::env::var("XDG_SESSION_TYPE").is_ok_and(|v| v == "wayland");
        if wayland {
            pick_color(stop)
        } else if std::env::var_os("DISPLAY").is_some_and(|v| !v.is_empty()) {
            x11(stop, scale).map(Capture::Images)
        } else {
            Err(ScreenError::Unsupported)
        }
    }

    fn failed(e: impl std::fmt::Display) -> ScreenError {
        ScreenError::Failed(e.to_string())
    }

    /// The profile bytes when they are a plausible RGB ICC profile: size field matching, the
    /// `acsp` signature and an `RGB ` data colour space.
    fn icc_profile(bytes: Vec<u8>) -> Option<Vec<u8>> {
        let header_ok = bytes.len() >= 128
            && bytes.len() <= MAX_ICC_PROFILE_BYTES
            && u32::from_be_bytes(bytes[0..4].try_into().ok()?) as usize == bytes.len()
            && &bytes[36..40] == b"acsp"
            && &bytes[16..20] == b"RGB ";
        header_ok.then_some(bytes)
    }

    fn atom<C: x11rb::connection::RequestConnection>(conn: &C, name: &str) -> Option<u32> {
        use x11rb::protocol::xproto::ConnectionExt as _;
        let atom = conn.intern_atom(true, name.as_bytes()).ok()?.reply().ok()?.atom;
        (atom != 0).then_some(atom)
    }

    fn output_profile<C: x11rb::connection::RequestConnection>(conn: &C, output: u32, atom: u32) -> Option<Vec<u8>> {
        use x11rb::protocol::{randr::ConnectionExt as _, xproto::AtomEnum};
        let reply = conn.randr_get_output_property(output, atom, AtomEnum::CARDINAL, 0, ICC_PROPERTY_LONG_LENGTH, false, false).ok()?.reply().ok()?;
        if reply.type_ != u32::from(AtomEnum::CARDINAL) || reply.format != 8 || reply.bytes_after != 0 {
            return None;
        }
        icc_profile(reply.data)
    }

    fn root_profile<C: x11rb::connection::RequestConnection>(conn: &C, root: u32, atom: u32) -> Option<Vec<u8>> {
        use x11rb::protocol::xproto::{AtomEnum, ConnectionExt as _};
        let reply = conn.get_property(false, root, atom, AtomEnum::ANY, 0, ICC_PROPERTY_LONG_LENGTH).ok()?.reply().ok()?;
        if reply.format != 8 || reply.bytes_after != 0 {
            return None;
        }
        icc_profile(reply.value)
    }

    struct Region {
        x: i16,
        y: i16,
        width: u16,
        height: u16,
        primary: bool,
        name: String,
        outputs: Vec<u32>,
    }

    fn x11(stop: &AtomicBool, scale: f32) -> Result<Vec<ScreenImage>, ScreenError> {
        use x11rb::{
            connection::Connection,
            image::{Image, PixelLayout},
            protocol::{
                randr::ConnectionExt as _,
                xproto::{ConnectionExt as _, VisualClass},
            },
        };
        let (conn, index) = x11rb::connect(None).map_err(failed)?;
        let screen = conn.setup().roots.get(index).ok_or_else(|| failed("the X11 screen is missing"))?;
        let (root_w, root_h) = (screen.width_in_pixels, screen.height_in_pixels);
        pixel_count(usize::from(root_w), usize::from(root_h))?;

        let monitors = conn.randr_get_monitors(screen.root, true).ok().and_then(|c| c.reply().ok()).map(|r| r.monitors).unwrap_or_default();
        let mut regions = Vec::new();
        for m in monitors {
            let name = conn
                .get_atom_name(m.name)
                .ok()
                .and_then(|c| c.reply().ok())
                .map(|r| String::from_utf8_lossy(&r.name).into_owned())
                .unwrap_or_default();
            regions.push(Region { x: m.x, y: m.y, width: m.width, height: m.height, primary: m.primary, name, outputs: m.outputs });
        }
        if regions.is_empty() {
            regions.push(Region { x: 0, y: 0, width: root_w, height: root_h, primary: true, name: "Screen".into(), outputs: Vec::new() });
        }
        if regions.len() > MAX_MONITORS {
            return Err(failed("too many monitors for the screen picker"));
        }
        regions.sort_by_key(|r| !r.primary);
        regions[0].primary = true;
        let mut total = 0usize;
        for r in &regions {
            let inside = r.x >= 0
                && r.y >= 0
                && i32::from(r.x) + i32::from(r.width) <= i32::from(root_w)
                && i32::from(r.y) + i32::from(r.height) <= i32::from(root_h);
            if !inside {
                return Err(failed("invalid X11 monitor geometry"));
            }
            total = add_to_budget(total, usize::from(r.width), usize::from(r.height))?;
        }

        let profile_atom = atom(&conn, "_ICC_PROFILE");
        let byte = |v: u16| ((u32::from(v) + 128) / 257) as u8;
        let mut images = Vec::new();
        for r in regions {
            if stop.load(Ordering::Relaxed) {
                return Err(ScreenError::Cancelled);
            }
            let (image, visual_id) =
                Image::get(&conn, screen.root, r.x, r.y, r.width, r.height).map_err(|e| failed(format!("screen capture failed: {e}")))?;
            let visual = screen
                .allowed_depths
                .iter()
                .flat_map(|d| &d.visuals)
                .find(|v| v.visual_id == visual_id)
                .ok_or_else(|| failed("unsupported X11 screen visual"))?;
            if visual.class != VisualClass::TRUE_COLOR {
                return Err(failed("the screen picker needs an X11 TrueColor visual"));
            }
            let layout = PixelLayout::from_visual_type(*visual).map_err(failed)?;
            let mut rgba = Vec::with_capacity(pixel_count(usize::from(r.width), usize::from(r.height))? * 4);
            for row in 0..r.height {
                for col in 0..r.width {
                    let (red, green, blue) = layout.decode(image.get_pixel(col, row));
                    rgba.extend_from_slice(&[byte(red), byte(green), byte(blue), 255]);
                }
            }
            let profile = profile_atom
                .and_then(|a| r.outputs.iter().find_map(|&o| output_profile(&conn, o, a)))
                .or_else(|| if r.primary { profile_atom.and_then(|a| root_profile(&conn, screen.root, a)) } else { None });
            images.push(ScreenImage {
                origin: [i32::from(r.x), i32::from(r.y)],
                size: [u32::from(r.width), u32::from(r.height)],
                scale: usable_scale(scale),
                rgba: Arc::new(rgba),
                icc_profile: profile.map(Arc::new),
                name: r.name,
            });
        }
        Ok(images)
    }

    /// The Screenshot portal's `PickColor`: the compositor's own picker asks the user and returns
    /// one colour. A client cannot place windows over the monitors on Wayland, so the picker
    /// shows no capture view of its own.
    // pc: apps/photocraft/src/screen_color.rs:196 `wayland_color`.
    fn pick_color(stop: &AtomicBool) -> Result<Capture, ScreenError> {
        use futures_lite::StreamExt;
        use std::collections::HashMap;
        use zbus::{
            blocking::Proxy,
            zvariant::{OwnedObjectPath, OwnedValue, Value},
        };
        const PORTAL: &str = "org.freedesktop.portal.Desktop";
        let conn = zbus::blocking::connection::Builder::session()
            .map_err(failed)?
            .method_timeout(std::time::Duration::from_secs(10))
            .build()
            .map_err(failed)?;
        let unique =
            conn.unique_name().ok_or_else(|| failed("the portal connection has no unique name"))?.as_str().trim_start_matches(':').replace('.', "_");
        // random/source: allow(the token only has to be unique on this bus connection)
        let token = format!("craft_screen_{}", std::process::id());
        let path = format!("/org/freedesktop/portal/desktop/request/{unique}/{token}");
        let request = Proxy::new(&conn, PORTAL, path.as_str(), "org.freedesktop.portal.Request").map_err(failed)?;
        // Subscribe before the call: the response can arrive before the call returns.
        let mut replies = futures_lite::future::block_on(request.inner().receive_signal("Response")).map_err(failed)?;
        let screenshot = Proxy::new(&conn, PORTAL, "/org/freedesktop/portal/desktop", "org.freedesktop.portal.Screenshot").map_err(failed)?;
        let options: HashMap<&str, Value<'_>> = HashMap::from([("handle_token", Value::from(token.as_str()))]);
        let _handle: OwnedObjectPath =
            screenshot.call("PickColor", &("", options)).map_err(|e| failed(format!("the desktop portal does not support color picking: {e}")))?;

        let deadline = std::time::Instant::now() + PORTAL_TIMEOUT;
        let reply = loop {
            if stop.load(Ordering::Relaxed) || std::time::Instant::now() >= deadline {
                let _: Result<(), _> = request.call("Close", &());
                return Err(ScreenError::Cancelled);
            }
            let next = futures_lite::future::block_on(futures_lite::future::race(async { Some(replies.next().await) }, async {
                async_io::Timer::after(std::time::Duration::from_millis(50)).await;
                None
            }));
            if let Some(message) = next {
                break message.ok_or_else(|| failed("the desktop portal closed without a result"))?;
            }
        };
        let (code, values): (u32, HashMap<String, OwnedValue>) = reply.body().deserialize().map_err(failed)?;
        portal_answer(code)?;
        let value = values.get("color").ok_or_else(|| failed("the desktop color picker returned no color"))?;
        picked_color(portal_color(value).ok_or_else(|| failed("the desktop color picker returned no color"))?)
    }
}

/// What a portal `Response` code means for a pick: 0 goes on to read the colour, 1 is the user's cancel (no
/// result, no error), and any other code is the desktop's own failure, reported as one.
#[cfg(all(unix, not(target_os = "macos"), not(target_arch = "wasm32")))]
fn portal_answer(code: u32) -> Result<(), ScreenError> {
    match code {
        0 => Ok(()),
        1 => Err(ScreenError::Cancelled),
        _ => Err(ScreenError::Failed("the desktop color picker could not sample this screen".into())),
    }
}

#[cfg(windows)]
mod backend {
    use super::{Arc, AtomicBool, MAX_MONITORS, Ordering, ScreenError, ScreenImage, add_to_budget};

    /// `xcap` captures each monitor through GDI. It gives no ICC profile, so samples are taken as
    /// sRGB.
    pub fn capture(stop: &AtomicBool) -> Result<Vec<ScreenImage>, ScreenError> {
        let failed = |e: &dyn std::fmt::Display| ScreenError::Failed(e.to_string());
        let mut monitors = xcap::Monitor::all().map_err(|e| failed(&e))?;
        if monitors.is_empty() || monitors.len() > MAX_MONITORS {
            return Err(ScreenError::Failed("no supported screen is available".into()));
        }
        monitors.sort_by_key(|m| !m.is_primary().unwrap_or(false));
        let mut total = 0usize;
        let mut images = Vec::new();
        for m in monitors {
            if stop.load(Ordering::Relaxed) {
                return Err(ScreenError::Cancelled);
            }
            let scale = m.scale_factor().map_err(|e| failed(&e))?;
            if !scale.is_finite() || scale <= 0.0 || scale > 16.0 {
                return Err(ScreenError::Failed("invalid display scale".into()));
            }
            let (x, y) = (m.x().map_err(|e| failed(&e))?, m.y().map_err(|e| failed(&e))?);
            let name = m.name().unwrap_or_default();
            let captured = m.capture_image().map_err(|e| ScreenError::Failed(format!("screen capture failed: {e}")))?;
            let (width, height) = (captured.width(), captured.height());
            total = add_to_budget(total, width as usize, height as usize)?;
            images.push(ScreenImage { origin: [x, y], size: [width, height], scale, rgba: Arc::new(captured.into_raw()), icc_profile: None, name });
        }
        Ok(images)
    }
}

#[cfg(target_os = "macos")]
mod backend {
    use super::{Arc, AtomicBool, MAX_MONITORS, Ordering, ScreenError, ScreenImage, add_to_budget, checked_stride, pixel_count, unpack_rgba};
    use craft_appkit::display::{active_displays, with_image_bytes};
    use objc2_core_graphics::{
        CGColorSpace, CGDisplayBounds, CGDisplayCopyDisplayMode, CGDisplayIsMain, CGDisplayMode, CGImage, CGImageAlphaInfo as Alpha,
        CGPreflightScreenCaptureAccess, CGRequestScreenCaptureAccess, CGWindowImageOption, CGWindowListOption, kCGNullWindowID,
    };

    /// Captures each display's composed image at native resolution. Without the Screen Recording
    /// permission the system prompt is shown once; a refusal is `Denied`.
    pub fn capture(stop: &AtomicBool) -> Result<Vec<ScreenImage>, ScreenError> {
        let failed = |m: &str| ScreenError::Failed(m.into());
        if !CGPreflightScreenCaptureAccess() && !CGRequestScreenCaptureAccess() {
            return Err(ScreenError::Denied);
        }
        let mut displays = active_displays(MAX_MONITORS + 1).ok_or_else(|| failed("could not enumerate the displays"))?;
        if displays.is_empty() || displays.len() > MAX_MONITORS {
            return Err(failed("no supported screen is available"));
        }
        displays.sort_by_key(|&d| !CGDisplayIsMain(d));
        let mut total = 0usize;
        for &display in &displays {
            let mode = CGDisplayCopyDisplayMode(display).ok_or_else(|| failed("the display mode is unavailable"))?;
            total = add_to_budget(total, CGDisplayMode::pixel_width(Some(&mode)), CGDisplayMode::pixel_height(Some(&mode)))?;
        }
        let mut images = Vec::new();
        for (n, display) in displays.into_iter().enumerate() {
            if stop.load(Ordering::Relaxed) {
                return Err(ScreenError::Cancelled);
            }
            let bounds = CGDisplayBounds(display);
            let (w, h) = (bounds.size.width, bounds.size.height);
            let (x, y) = (bounds.origin.x, bounds.origin.y);
            if ![w, h, x, y].iter().all(|v| v.is_finite()) || w <= 0.0 || h <= 0.0 {
                return Err(failed("invalid display geometry"));
            }
            #[allow(deprecated, reason = "deprecated in favor of ScreenCaptureKit")]
            let retained = objc2_core_graphics::CGWindowListCreateImage(
                bounds,
                CGWindowListOption::OptionOnScreenOnly,
                kCGNullWindowID,
                CGWindowImageOption::BestResolution | CGWindowImageOption::ShouldBeOpaque,
            )
            .ok_or(ScreenError::Denied)?;
            let image = Some(&*retained);
            let (width, height) = (CGImage::width(image), CGImage::height(image));
            pixel_count(width, height)?;
            let profile = CGColorSpace::icc_data(CGImage::color_space(image).as_deref());
            if profile.as_ref().is_some_and(|p| p.len() > 1024 * 1024) {
                return Err(failed("the display profile exceeds the memory budget"));
            }
            let info = CGImage::bitmap_info(image).0;
            if CGImage::bits_per_component(image) != 8 || CGImage::bits_per_pixel(image) != 32 || info & (1 << 8) != 0 {
                return Err(failed("unsupported screen capture pixel format"));
            }
            let (first, premultiplied, opaque) = match CGImage::alpha_info(image) {
                Alpha::PremultipliedFirst => (true, true, false),
                Alpha::PremultipliedLast => (false, true, false),
                Alpha::First => (true, false, false),
                Alpha::Last => (false, false, false),
                Alpha::NoneSkipFirst => (true, false, true),
                Alpha::NoneSkipLast => (false, false, true),
                _ => return Err(failed("unsupported screen capture alpha layout")),
            };
            let little = match info & 0x7000 {
                0 => cfg!(target_endian = "little"),
                0x2000 => true,
                0x4000 => false,
                _ => return Err(failed("unsupported screen capture byte order")),
            };
            let order = match (first, little) {
                (true, true) => [2, 1, 0, 3],
                (true, false) => [1, 2, 3, 0],
                (false, true) => [3, 2, 1, 0],
                (false, false) => [0, 1, 2, 3],
            };
            let stride = CGImage::bytes_per_row(image);
            checked_stride(width, height, stride)?;
            let rgba = with_image_bytes(&retained, |bytes| unpack_rgba(bytes, width, height, stride, order, premultiplied, opaque))
                .ok_or_else(|| failed("the screen image has no pixels"))??;
            let scale = width as f32 / w as f32;
            images.push(ScreenImage {
                origin: [(x as f32 * scale).round() as i32, (y as f32 * scale).round() as i32],
                size: [width as u32, height as u32],
                scale,
                rgba: Arc::new(rgba),
                icc_profile: profile.map(|p| Arc::new(p.to_vec())),
                name: if CGDisplayIsMain(display) { "Main Display".into() } else { format!("Display {}", n + 1) },
            });
        }
        Ok(images)
    }
}

/// The browser's EyeDropper: the user picks one colour, returned as [`Capture::Color`]. The
/// EyeDropper and its `AbortController` are reached through `Reflect`, so the backend needs only
/// the `Window` binding of web-sys; the promise settles through one `allSettled` callback, so no
/// future executor is needed.
#[cfg(all(target_arch = "wasm32", feature = "browser"))]
mod web {
    use super::{Arc, AtomicBool, Capture, CaptureHandle, Ordering, ScreenError, Wake, eyedropper_color};
    use js_sys::{Array, Function, Object, Promise, Reflect};
    use std::sync::mpsc::Sender;
    use wasm_bindgen::{JsCast, JsValue, closure::Closure};

    /// How often the page checks whether the capture was cancelled, in milliseconds.
    const STOP_POLL_MS: i32 = 50;

    /// The browser's `EyeDropper` constructor, when it has one.
    fn eye_dropper() -> Option<Function> {
        let window = web_sys::window()?;
        Reflect::get(&window, &JsValue::from_str("EyeDropper")).ok()?.dyn_into::<Function>().ok()
    }

    /// Whether the browser has the EyeDropper API.
    pub fn available() -> bool {
        eye_dropper().is_some()
    }

    /// Opens the EyeDropper; its answer is queued and `wake` runs when the promise settles. A browser
    /// without the EyeDropper answers `Unsupported` at once.
    pub fn capture(wake: Wake) -> CaptureHandle {
        let stop = Arc::new(AtomicBool::new(false));
        let (tx, rx) = std::sync::mpsc::channel();
        let handle = CaptureHandle { stop: stop.clone(), result: rx };
        if let Err(e) = open(stop, tx.clone(), wake.clone()) {
            let _ = tx.send(Err(e));
            wake.wake();
        }
        handle
    }

    fn failed(what: &str, e: JsValue) -> ScreenError {
        ScreenError::Failed(format!("{what}: {e:?}"))
    }

    /// `target[name]` as a function.
    fn method(target: &JsValue, name: &str) -> Result<Function, ScreenError> {
        Reflect::get(target, &JsValue::from_str(name))
            .map_err(|e| failed(&format!("could not read {name}"), e))?
            .dyn_into::<Function>()
            .map_err(|_| ScreenError::Failed(format!("{name} is not a function")))
    }

    fn open(stop: Arc<AtomicBool>, tx: Sender<Result<Capture, ScreenError>>, wake: Wake) -> Result<(), ScreenError> {
        let window = web_sys::window().ok_or(ScreenError::Unsupported)?;
        let constructor = eye_dropper().ok_or(ScreenError::Unsupported)?;
        let eye = Reflect::construct(&constructor, &Array::new()).map_err(|e| failed("could not start the browser eyedropper", e))?;
        let controller = Reflect::construct(&method(&window, "AbortController")?, &Array::new())
            .map_err(|e| failed("could not create the eyedropper's cancellation", e))?;
        let abort = method(&controller, "abort")?;
        let signal = Reflect::get(&controller, &JsValue::from_str("signal")).map_err(|e| failed("could not read the cancellation signal", e))?;
        let options = Object::new();
        Reflect::set(&options, &JsValue::from_str("signal"), &signal).map_err(|e| failed("could not set the eyedropper's options", e))?;
        let promise = method(&eye, "open")?
            .call1(&eye, &options)
            .map_err(|e| failed("could not open the browser eyedropper", e))?
            .dyn_into::<Promise>()
            .map_err(|_| ScreenError::Failed("the browser eyedropper returned no promise".into()))?;
        let (timer_abort, timer_controller) = (abort.clone(), controller.clone());
        let timer = Closure::<dyn FnMut()>::new(move || {
            if stop.load(Ordering::Relaxed) {
                let _ = timer_abort.call0(&timer_controller);
            }
        });
        let interval = window.set_interval_with_callback_and_timeout_and_arguments_0(timer.as_ref().unchecked_ref(), STOP_POLL_MS).map_err(|e| {
            let _ = abort.call0(&controller);
            failed("could not watch the eyedropper's cancellation", e)
        })?;
        // `allSettled` turns the pick and its rejection into one fulfilled value, so a single
        // one-shot callback handles both and frees itself after it runs.
        let settled = Promise::all_settled(&Array::of1(&promise));
        let settle_window = window.clone();
        let on_settle = Closure::once_into_js(move |outcome: JsValue| {
            settle_window.clear_interval_with_handle(interval);
            drop(timer);
            let _ = tx.send(answer(&Array::from(&outcome).get(0)));
            wake.wake();
        });
        method(&settled, "then")?.call1(&settled, &on_settle).map_err(|e| {
            window.clear_interval_with_handle(interval);
            let _ = abort.call0(&controller);
            failed("could not wait for the browser eyedropper", e)
        })?;
        Ok(())
    }

    /// The pick from one `allSettled` entry. An abort (the handle stopped, or Esc in the browser's
    /// picker) is `Cancelled`.
    fn answer(entry: &JsValue) -> Result<Capture, ScreenError> {
        let field = |target: &JsValue, name: &str| Reflect::get(target, &JsValue::from_str(name)).unwrap_or(JsValue::UNDEFINED);
        if field(entry, "status").as_string().as_deref() == Some("fulfilled") {
            return field(&field(entry, "value"), "sRGBHex")
                .as_string()
                .and_then(|hex| eyedropper_color(&hex))
                .map(Capture::Color)
                .ok_or_else(|| ScreenError::Failed("the browser eyedropper returned an invalid color".into()));
        }
        let reason = field(entry, "reason");
        if field(&reason, "name").as_string().as_deref() == Some("AbortError") {
            return Err(ScreenError::Cancelled);
        }
        Err(failed("browser screen color selection failed", reason))
    }
}

/// A wasm32 build without the browser bindings has no capture.
#[cfg(all(target_arch = "wasm32", not(feature = "browser")))]
mod web {
    use super::{Arc, AtomicBool, CaptureHandle, ScreenError, Wake};

    pub fn available() -> bool {
        false
    }

    pub fn capture(wake: Wake) -> CaptureHandle {
        let (tx, rx) = std::sync::mpsc::channel();
        let _ = tx.send(Err(ScreenError::Unsupported));
        wake.wake();
        CaptureHandle { stop: Arc::new(AtomicBool::new(false)), result: rx }
    }
}

#[cfg(not(any(all(unix, not(target_os = "macos"), not(target_arch = "wasm32")), target_os = "macos", windows, target_arch = "wasm32")))]
mod backend {
    use super::{AtomicBool, ScreenError, ScreenImage};

    pub fn capture(_stop: &AtomicBool) -> Result<Vec<ScreenImage>, ScreenError> {
        Err(ScreenError::Unsupported)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A premultiplied BGRA capture with a stride unpacks to straight RGBA in row order.
    #[test]
    fn unpacks_strided_premultiplied_pixels() {
        // Two rows of one BGRA pixel with 4 bytes of row padding; alpha ignored (opaque).
        assert_eq!(
            unpack_rgba(&[10, 20, 30, 0, 99, 99, 99, 99, 40, 50, 60, 0, 99, 99, 99, 99], 1, 2, 8, [2, 1, 0, 3], false, true).unwrap(),
            [30, 20, 10, 255, 60, 50, 40, 255]
        );
        // Premultiplied ARGB at half alpha is divided back out.
        assert_eq!(unpack_rgba(&[128, 64, 32, 16], 1, 1, 4, [1, 2, 3, 0], true, false).unwrap(), [128, 64, 32, 255]);
        assert_eq!(unpack_rgba(&[0, 0, 0, 0], 1, 1, 4, [0, 1, 2, 3], true, false).unwrap(), [0, 0, 0, 255]);
        assert_eq!(unpack_rgba(&[50, 100, 150, 128], 1, 1, 4, [0, 1, 2, 3], true, false).unwrap(), [100, 199, 255, 255]);
        // Truncated buffers and oversized strides fail.
        assert!(unpack_rgba(&[0; 3], 1, 1, 4, [0, 1, 2, 3], false, true).is_err());
        assert!(checked_stride(1, 1, usize::MAX).is_err());
    }

    /// The EyeDropper's `#rrggbb` reads as its three channels, either case; any other text gives no colour.
    #[test]
    fn eyedropper_hex_reads_as_its_channels() {
        assert_eq!(eyedropper_color("#ff8000"), Some([1.0, 128.0 / 255.0, 0.0]));
        assert_eq!(eyedropper_color("#00FFaa"), Some([0.0, 1.0, 170.0 / 255.0]));
        for text in ["ff8000", "#f80", "#ff8000ff", "#ff80", "#ff800g", "#+f8000", "# ff8000", "", "#", "#ff8000 "] {
            assert_eq!(eyedropper_color(text), None, "{text:?}");
        }
    }

    /// A `color` of another shape than `(ddd)` (a structure with fewer, other or more fields, a string, an array)
    /// gives no colour; a `(ddd)` value gives its channels.
    #[cfg(all(unix, not(target_os = "macos"), not(target_arch = "wasm32")))]
    #[test]
    fn a_color_of_another_shape_is_not_read() {
        use zbus::zvariant::Value;
        let malformed = [
            Value::from((0.5f64,)),
            Value::from((0.5f64, 0.25f64)),
            Value::from((0.5f64, 0.25f64, 1u32)),
            Value::from(("red".to_string(), 0.25f64, 0.75f64)),
            Value::from((0.5f64, 0.25f64, 0.75f64, 1.0f64)),
            Value::from("red"),
            Value::from(vec![0.5f64, 0.25, 0.75]),
        ];
        for color in malformed {
            let shape = color.value_signature().to_string();
            assert_eq!(portal_color(&color), None, "{shape}");
        }
        assert_eq!(portal_color(&Value::from((0.5f64, 0.25f64, 0.75f64))), Some([0.5, 0.25, 0.75]));
    }

    /// Only the portal's cancel code ends a pick quietly; success goes on to the colour, and any other code is a
    /// failure the picker reports, never mistaken for the user's cancel.
    #[cfg(all(unix, not(target_os = "macos"), not(target_arch = "wasm32")))]
    #[test]
    fn only_the_cancel_code_ends_a_portal_pick_quietly_and_other_codes_fail() {
        assert_eq!(portal_answer(0), Ok(()), "a pick goes on to its colour");
        assert_eq!(portal_answer(1), Err(ScreenError::Cancelled));
        for code in [2, 3, u32::MAX] {
            assert!(matches!(portal_answer(code), Err(ScreenError::Failed(_))), "code {code} is the desktop's own failure");
        }
    }
}
