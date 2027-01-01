//! Pen tablet events on a window's own Wayland connection (the stable tablet v2 protocol), read on a thread of their
//! own.
//!
//! [`spawn_tablet`] binds `zwp_tablet_manager_v2` and a tablet seat for every `wl_seat` on a private event queue over
//! the window's `wl_display`, and reports each tool event as a [`TabletEvent`]. Tool events only reach the client that
//! owns the surface under the tool, so the reader has to use the window's own connection; a second connection of its
//! own would receive nothing.
//!
//! Once a client has a tablet seat, compositors send a tablet tool's motion, contact and buttons to it as tablet
//! events only and stop moving its pointer with the tool, so the app takes the pen's position from
//! [`TabletEvent::Motion`], its contact from [`TabletEvent::Down`] and [`TabletEvent::Up`], and its buttons from
//! [`TabletEvent::Button`]. Compositors also leave the tool's cursor hidden until the client sets one; when the
//! compositor offers `wp_cursor_shape_manager_v1`, the reader sets the default arrow at each proximity in, or over the
//! window the [`Cursor`] that [`Tablet::set_cursor`] asked for. A compositor without it, but with `wl_compositor` and
//! `wl_shm`, gets a small crosshair bitmap for every cursor but [`Cursor::Hidden`] and [`Cursor::Image`]; when the
//! crosshair's shared memory cannot be made, those cursors hide the tool's cursor. If neither protocol is offered, the
//! reader sets no cursor and the compositor decides what the pen shows.
//! A [`Cursor::Image`] shows on a cursor surface of the tool's own where the compositor offers `wl_compositor` and
//! `wl_shm`; where it does not, the tool shows what `Cursor::Shape(Shape::Crosshair)` shows.
//!
//! When a seat goes away, its tools end with [`TabletEvent::Removed`], so a pen held down at that moment is let go.
//! [`compositor_offers_tablet`] tells before any window exists whether the compositor offers the tablet protocol.
//!
//! This applies to every surface of the connection, not only the window's: the app's other windows, and client-side
//! decorations on subsurfaces of their own, get tablet events too. [`TabletEvent::ProximityIn`] names the surface, and
//! [`surface_id`] gives the id of another window's surface to match it with; decorations that the windowing library
//! draws on subsurfaces of its own do not move with the pen while the reader runs.

use std::collections::HashMap;
use std::ffi::OsString;
use std::io::Write;
use std::os::fd::AsFd;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::io::Errno;
use wayland_backend::client::WaylandError;
use wayland_backend::sys::client::{Backend, ObjectId};
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::wl_buffer::{self, WlBuffer};
use wayland_client::protocol::wl_callback::{self, WlCallback};
use wayland_client::protocol::wl_compositor::{self, WlCompositor};
use wayland_client::protocol::wl_display::WlDisplay;
use wayland_client::protocol::wl_registry::{self, WlRegistry};
use wayland_client::protocol::wl_seat::{self, WlSeat};
use wayland_client::protocol::wl_shm::{self, WlShm};
use wayland_client::protocol::wl_shm_pool::{self, WlShmPool};
use wayland_client::protocol::wl_surface::{self, WlSurface};
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum, event_created_child};
use wayland_protocols::wp::cursor_shape::v1::client::wp_cursor_shape_device_v1::{self, Shape, WpCursorShapeDeviceV1};
use wayland_protocols::wp::cursor_shape::v1::client::wp_cursor_shape_manager_v1::{self, WpCursorShapeManagerV1};
use wayland_protocols::wp::tablet::zv2::client::zwp_tablet_manager_v2::{self, ZwpTabletManagerV2};
use wayland_protocols::wp::tablet::zv2::client::zwp_tablet_pad_group_v2::{self, ZwpTabletPadGroupV2};
use wayland_protocols::wp::tablet::zv2::client::zwp_tablet_pad_ring_v2::{self, ZwpTabletPadRingV2};
use wayland_protocols::wp::tablet::zv2::client::zwp_tablet_pad_strip_v2::{self, ZwpTabletPadStripV2};
use wayland_protocols::wp::tablet::zv2::client::zwp_tablet_pad_v2::{self, ZwpTabletPadV2};
use wayland_protocols::wp::tablet::zv2::client::zwp_tablet_seat_v2::{self, ZwpTabletSeatV2};
use wayland_protocols::wp::tablet::zv2::client::zwp_tablet_tool_v2::{self, ZwpTabletToolV2};
use wayland_protocols::wp::tablet::zv2::client::zwp_tablet_v2::{self, ZwpTabletV2};

/// The physical kind of a tablet tool (`zwp_tablet_tool_v2.type`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolType {
    /// A pen's tip.
    Pen,
    /// A pen's eraser end.
    Eraser,
    /// A brush-like tool.
    Brush,
    /// A pencil-like tool.
    Pencil,
    /// An airbrush, which has a finger slider.
    Airbrush,
    /// A finger.
    Finger,
    /// A tablet puck.
    Mouse,
    /// A lens cursor.
    Lens,
}

/// An axis or control a tablet tool has (`zwp_tablet_tool_v2.capability`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Capability {
    /// Tilt along x and y.
    Tilt,
    /// Pressure.
    Pressure,
    /// Distance from the tablet.
    Distance,
    /// Rotation around the tool's own axis.
    Rotation,
    /// A finger slider.
    Slider,
    /// A scroll wheel.
    Wheel,
}

/// One tablet tool event. `tool` is the protocol id of the tool's object, the same for every event of one tool until
/// [`TabletEvent::Removed`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TabletEvent {
    /// The tool's type, sent once after the tool is added.
    Type {
        /// The tool.
        tool: u32,
        /// Its type.
        kind: ToolType,
    },
    /// An axis or control the tool has, sent after the tool is added.
    Capability {
        /// The tool.
        tool: u32,
        /// The capability.
        capability: Capability,
    },
    /// The tool came into proximity of one of the app's surfaces; `on_window` is whether it is the window's own.
    ProximityIn {
        /// The tool.
        tool: u32,
        /// The protocol id of the surface, as [`surface_id`] gives it for a window.
        surface: u32,
        /// The surface is the window the reader was started for.
        on_window: bool,
    },
    /// The tool left proximity, or left the surface.
    ProximityOut {
        /// The tool.
        tool: u32,
    },
    /// The tool made logical contact with the tablet.
    Down {
        /// The tool.
        tool: u32,
    },
    /// The tool stopped making contact.
    Up {
        /// The tool.
        tool: u32,
    },
    /// The tool moved, in surface-local logical coordinates.
    Motion {
        /// The tool.
        tool: u32,
        /// Surface-local x.
        x: f64,
        /// Surface-local y.
        y: f64,
    },
    /// Pressure, 0..=65535.
    Pressure {
        /// The tool.
        tool: u32,
        /// The value.
        value: u32,
    },
    /// Tilt in degrees, positive when the top of the tool tilts toward +x or +y.
    Tilt {
        /// The tool.
        tool: u32,
        /// Tilt along x.
        x: f64,
        /// Tilt along y.
        y: f64,
    },
    /// Rotation in degrees clockwise from the tool's neutral position.
    Rotation {
        /// The tool.
        tool: u32,
        /// The angle.
        degrees: f64,
    },
    /// The slider position, −65535..=65535 with 0 in the middle.
    Slider {
        /// The tool.
        tool: u32,
        /// The position.
        position: i32,
    },
    /// A button on the tool was pressed or released (Linux input event codes such as `BTN_STYLUS`).
    Button {
        /// The tool.
        tool: u32,
        /// The button code.
        button: u32,
        /// Pressed, or released.
        pressed: bool,
    },
    /// The end of a group of events that belong together.
    Frame {
        /// The tool.
        tool: u32,
    },
    /// The tool is gone; its id may be reused.
    Removed {
        /// The tool.
        tool: u32,
    },
}

/// The cursor a tablet tool shows over the window.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum Cursor {
    /// The compositor's default arrow.
    #[default]
    Default,
    /// No cursor (the app draws its own, a brush outline for example).
    Hidden,
    /// A cursor shape from `cursor_shape_v1`. A shape newer than the version the reader binds (version 1, so
    /// `DndAsk` and `AllResize`) shows as the default arrow.
    Shape(Shape),
    /// A bitmap, one image pixel to one surface-local pixel (buffer scale 1). It needs the compositor's
    /// `wl_compositor` and `wl_shm`; without them, or when its shared memory cannot be made, the tool shows what
    /// `Cursor::Shape(Shape::Crosshair)` shows.
    Image(CursorImage),
}

/// A cursor bitmap for [`Cursor::Image`]. Clones share the pixels, and comparing two clones does not compare pixels.
#[derive(Clone, PartialEq, Eq)]
pub struct CursorImage {
    /// `wl_shm` ARGB8888 with premultiplied alpha: bytes B, G, R, A for each pixel, rows top to bottom.
    pixels: Arc<[u8]>,
    size: [u16; 2],
    hotspot: [u16; 2],
}

impl CursorImage {
    /// The largest width or height, in pixels: the limit winit sets for a window's cursor image.
    pub const MAX_SIDE: u16 = 2048;

    /// An image from straight (not premultiplied) RGBA bytes, rows top to bottom, with the hotspot in pixels from the
    /// top left corner: the form of winit's `CustomCursor::from_rgba` and egui's `CustomCursorImage`.
    ///
    /// # Errors
    ///
    /// A width or height of 0 or above [`Self::MAX_SIDE`], a byte count other than `width × height × 4`, or a
    /// hotspot outside the image.
    pub fn from_rgba(rgba: &[u8], size: [u16; 2], hotspot: [u16; 2]) -> Result<Self, String> {
        let [width, height] = size;
        if width == 0 || height == 0 || width > Self::MAX_SIDE || height > Self::MAX_SIDE {
            return Err(format!("a cursor image of {width}×{height} pixels: each side must be 1 to {}", Self::MAX_SIDE));
        }
        let expected = usize::from(width) * usize::from(height) * 4;
        if rgba.len() != expected {
            return Err(format!("a {width}×{height} cursor image needs {expected} bytes of RGBA, not {}", rgba.len()));
        }
        if hotspot[0] >= width || hotspot[1] >= height {
            return Err(format!("the cursor hotspot ({}, {}) lies outside the {width}×{height} image", hotspot[0], hotspot[1]));
        }
        let pixels = rgba
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|&[r, g, b, a]| {
                let premultiply = |c: u8| ((u16::from(c) * u16::from(a) + 127) / 255) as u8;
                [premultiply(b), premultiply(g), premultiply(r), a]
            })
            .collect();
        Ok(Self { pixels, size, hotspot })
    }

    /// The width and height, in pixels.
    pub fn size(&self) -> [u16; 2] {
        self.size
    }

    /// The hotspot, in pixels from the top left corner.
    pub fn hotspot(&self) -> [u16; 2] {
        self.hotspot
    }
}

impl std::fmt::Debug for CursorImage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CursorImage").field("size", &self.size).field("hotspot", &self.hotspot).finish_non_exhaustive()
    }
}

/// The cursor the app wants over the window, and each tool with the serial of its proximity in over the window.
/// Shared by the reader thread, which records the serials, and [`Tablet::set_cursor`].
#[derive(Default)]
struct Cursors {
    wanted: Cursor,
    tools: HashMap<u32, ToolCursor>,
    /// The cursor bitmaps, where the compositor offers `wl_compositor` and `wl_shm`.
    bitmaps: Option<Bitmaps>,
}

struct ToolCursor {
    tool: ZwpTabletToolV2,
    shape: Option<WpCursorShapeDeviceV1>,
    /// The tool's own cursor surface, for the crosshair and images, where the compositor offers `wl_compositor` and
    /// `wl_shm`.
    surface: Option<WlSurface>,
    /// The `proximity_in` serial while the tool is over the window.
    serial: Option<u32>,
    /// The cursor set for that serial.
    shown: Option<Cursor>,
}

impl Cursors {
    /// Gives every tool over the window the wanted cursor, where it doesn't have it yet.
    fn apply(&mut self) {
        let Self { wanted, tools, bitmaps } = self;
        // An image's buffer is made once for every tool, and only when a tool over the window shows it; the one it
        // replaces goes after each tool has the new one.
        let needed = tools.values().any(|t| t.serial.is_some() && t.shown.as_ref() != Some(wanted));
        let replaced = match (&*wanted, bitmaps.as_mut()) {
            (Cursor::Image(image), Some(bitmaps)) if needed => bitmaps.prepare(image),
            _ => None,
        };
        for t in tools.values_mut() {
            let Some(serial) = t.serial else { continue };
            if t.shown.as_ref() == Some(wanted) {
                continue;
            }
            t.show(serial, wanted, bitmaps.as_ref());
            t.shown = Some(wanted.clone());
        }
        if let Some(buffer) = replaced {
            buffer.destroy();
        }
    }
}

impl ToolCursor {
    /// Sets `cursor` for the proximity `serial`: a shape, or without the cursor-shape protocol the crosshair for every
    /// cursor but a hidden one; an image on the tool's surface, or the crosshair shape where it cannot show.
    fn show(&self, serial: u32, cursor: &Cursor, bitmaps: Option<&Bitmaps>) {
        if let Cursor::Image(image) = cursor {
            match (&self.surface, bitmaps.and_then(|b| b.image_buffer(image))) {
                (Some(surface), Some(buffer)) => {
                    self.attach(serial, surface, buffer, image.size().map(i32::from), image.hotspot().map(i32::from));
                }
                _ => self.show(serial, &Cursor::Shape(Shape::Crosshair), bitmaps),
            }
            return;
        }
        match (cursor, &self.shape, &self.surface, bitmaps.and_then(|b| b.crosshair.as_ref())) {
            (Cursor::Default, Some(device), ..) => device.set_shape(serial, Shape::Default),
            (Cursor::Shape(shape), Some(device), ..) => device.set_shape(serial, shape_at(*shape, device.version())),
            (Cursor::Hidden, Some(_), ..) => self.tool.set_cursor(serial, None, 0, 0),
            (Cursor::Hidden, None, Some(_), _) => self.tool.set_cursor(serial, None, 0, 0),
            (_, None, Some(surface), Some(crosshair)) => self.attach(serial, surface, crosshair, [CROSSHAIR; 2], [CROSSHAIR / 2; 2]),
            // Only images can show (the crosshair's memory could not be made): no image stays over the window.
            (_, None, Some(_), None) => self.tool.set_cursor(serial, None, 0, 0),
            // With neither a shape nor a cursor surface, the reader sets no cursor and the compositor decides what the
            // tool shows.
            _ => {}
        }
    }

    /// Shows `buffer`, of `size` pixels, on the tool's cursor `surface` with its hotspot at `hotspot`.
    fn attach(&self, serial: u32, surface: &WlSurface, buffer: &WlBuffer, size: [i32; 2], hotspot: [i32; 2]) {
        surface.attach(Some(buffer), 0, 0);
        surface.damage(0, 0, size[0], size[1]);
        surface.commit();
        self.tool.set_cursor(serial, Some(surface), hotspot[0], hotspot[1]);
    }

    /// Destroys the tool's cursor objects; the tool itself stays.
    fn destroy(self) {
        if let Some(shape) = self.shape {
            shape.destroy();
        }
        if let Some(surface) = self.surface {
            surface.destroy();
        }
    }
}

/// The side of the crosshair bitmap, in pixels.
const CROSSHAIR: i32 = 15;

/// The crosshair, `wl_shm` ARGB8888 (bytes B, G, R, A): black lines through the middle with a white edge, so it shows
/// on light and dark alike. The fallback cursor of storytold/photocraft#12133.
fn crosshair_pixels() -> Vec<u8> {
    let middle = CROSSHAIR / 2;
    (0..CROSSHAIR * CROSSHAIR)
        .flat_map(|i| match ((i % CROSSHAIR - middle).abs(), (i / CROSSHAIR - middle).abs()) {
            (0, _) | (_, 0) => [0, 0, 0, 255],
            (1, _) | (_, 1) => [255; 4],
            _ => [0; 4],
        })
        .collect()
}

/// The cursor bitmaps: the compositor that makes each tool's cursor surface, the shared memory their buffers are made
/// in, the crosshair's buffer, shared by the surfaces of every tool, and the buffer of the last image shown.
struct Bitmaps {
    compositor: WlCompositor,
    shm: WlShm,
    qh: QueueHandle<Reader>,
    /// Made only without the cursor-shape protocol; `None` also when its memory could not be made.
    crosshair: Option<WlBuffer>,
    /// Kept while other cursors show, so the image comes back without a new buffer.
    image: Option<(CursorImage, WlBuffer)>,
}

impl Bitmaps {
    fn new(compositor: WlCompositor, shm: WlShm, qh: QueueHandle<Reader>, crosshair: bool) -> Self {
        #[cfg(test)]
        let crosshair = crosshair && !tests::refuses_crosshair();
        let crosshair = if crosshair { shm_buffer(&shm, &qh, &crosshair_pixels(), [CROSSHAIR; 2]) } else { None };
        Self { compositor, shm, qh, crosshair, image: None }
    }

    /// A cursor surface for one tool: a surface may be the cursor of one tool only.
    fn surface(&self) -> WlSurface {
        self.compositor.create_surface(&self.qh, ())
    }

    /// Makes the buffer of `image` unless it is the last image's, and returns the buffer it replaces, which the
    /// caller destroys once no tool shows it. When the memory cannot be made, no image has a buffer.
    fn prepare(&mut self, image: &CursorImage) -> Option<WlBuffer> {
        if self.image.as_ref().is_some_and(|(shown, _)| shown == image) {
            return None;
        }
        let made = shm_buffer(&self.shm, &self.qh, &image.pixels, image.size.map(i32::from)).map(|buffer| (image.clone(), buffer));
        std::mem::replace(&mut self.image, made).map(|(_, buffer)| buffer)
    }

    /// The buffer [`Self::prepare`] made for `image`.
    fn image_buffer(&self, image: &CursorImage) -> Option<&WlBuffer> {
        self.image.as_ref().filter(|(shown, _)| shown == image).map(|(_, buffer)| buffer)
    }

    fn destroy(self) {
        self.crosshair.into_iter().chain(self.image.map(|(_, buffer)| buffer)).for_each(|buffer| buffer.destroy());
    }
}

/// An ARGB8888 buffer of `size` pixels holding `pixels`; `None` when the shared memory cannot be made.
fn shm_buffer(shm: &WlShm, qh: &QueueHandle<Reader>, pixels: &[u8], size: [i32; 2]) -> Option<WlBuffer> {
    let mut file = std::fs::File::from(rustix::fs::memfd_create("craft-pen-cursor", rustix::fs::MemfdFlags::CLOEXEC).ok()?);
    file.write_all(pixels).ok()?;
    let pool = shm.create_pool(file.as_fd(), i32::try_from(pixels.len()).ok()?, qh, ());
    let buffer = pool.create_buffer(0, size[0], size[1], size[0] * 4, wl_shm::Format::Argb8888, qh, ());
    // The buffer keeps the memory mapped on the compositor's side.
    pool.destroy();
    Some(buffer)
}

/// The values of the shapes `wp_cursor_shape_device_v1` version 1 offers, `default` (1) to `zoom_out` (34).
const SHAPES_V1: std::ops::RangeInclusive<u32> = 1..=34;

/// `shape` if a cursor-shape device of `version` offers it, else the default arrow, which every version offers. Version
/// 2 adds `dnd_ask` and `all_resize`; a shape the bindings know from a later version is not sent to a device that may
/// not know it, since an unknown shape is a protocol error that ends the connection.
fn shape_at(shape: Shape, version: u32) -> Shape {
    let offered = match shape {
        Shape::DndAsk | Shape::AllResize => version >= 2,
        _ => SHAPES_V1.contains(&u32::from(shape)),
    };
    if offered { shape } else { Shape::Default }
}

/// A running tablet reader. Dropping it stops the reader thread and waits for it to end.
pub struct Tablet {
    stop: Arc<AtomicBool>,
    wake: Arc<Mutex<Option<Waker>>>,
    cursors: Arc<Mutex<Cursors>>,
    thread: Option<JoinHandle<()>>,
}

impl Tablet {
    /// Shows `cursor` for the tools over the window, now and whenever a tool comes in over it; tools over the app's
    /// other surfaces keep the default arrow. [`Cursor::Default`] until this is called. Without the compositor's
    /// `wp_cursor_shape_manager_v1` every cursor but [`Cursor::Hidden`] and [`Cursor::Image`] shows as a crosshair, if
    /// the compositor offers `wl_compositor` and `wl_shm`; when the bitmap cannot be made those cursors hide the tool's
    /// cursor, and without either protocol the cursor is left to the compositor. An image's buffer is made when a tool over the window first shows that image (by this call, or by
    /// the reader thread when a tool comes in over the window); the reader keeps the last image's buffer only.
    pub fn set_cursor(&self, cursor: Cursor) {
        let mut cursors = self.cursors.lock().unwrap_or_else(PoisonError::into_inner);
        if cursors.wanted == cursor {
            return;
        }
        cursors.wanted = cursor;
        cursors.apply();
        drop(cursors);
        if let Some(waker) = self.wake.lock().unwrap_or_else(PoisonError::into_inner).as_ref() {
            let _ = waker.display.backend().upgrade().map(|backend| backend.flush());
        }
    }
}

/// What [`Tablet`]'s drop uses to wake the reader thread: a `wl_display.sync` on its queue, whose answer ends the
/// thread's wait. The thread clears it before it lets go of the window, so the drop never sends on a closed display.
struct Waker {
    display: WlDisplay,
    queue: QueueHandle<Reader>,
}

impl Drop for Tablet {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(waker) = self.wake.lock().unwrap_or_else(PoisonError::into_inner).as_ref() {
            waker.display.sync(&waker.queue, ());
            let _ = waker.display.backend().upgrade().map(|backend| backend.flush());
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl std::fmt::Debug for Tablet {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Tablet").field("running", &self.thread.as_ref().is_some_and(|t| !t.is_finished())).finish()
    }
}

/// Starts reading tablet tool events for `window` in a thread named `thread_name`.
///
/// `Err` when `thread_name` contains a NUL byte, for any window. Otherwise `Ok(None)` when the window is not a Wayland
/// window, and `Err` when the compositor cannot be reached, does not offer `zwp_tablet_manager_v2`, or the thread
/// cannot start. `on_event` runs on the reader thread for each tool event, and `on_closed` once when the thread ends: the connection failed, `on_event` panicked, or the [`Tablet`] was dropped.
/// Neither may wait on the thread that drops the [`Tablet`].
///
/// The reader keeps `window` alive until it stops, since the window keeps the display connection open; drop the
/// [`Tablet`] when the window closes.
pub fn spawn_tablet<W>(
    thread_name: &str,
    window: Arc<W>,
    on_event: impl FnMut(TabletEvent) + Send + 'static,
    on_closed: impl FnOnce() + Send + 'static,
) -> Result<Option<Tablet>, String>
where
    W: HasWindowHandle + HasDisplayHandle + Send + Sync + 'static,
{
    if thread_name.contains('\0') {
        return Err("the tablet thread name contains a NUL byte".to_owned());
    }
    let (Ok(window_handle), Ok(display_handle)) = (window.window_handle(), window.display_handle()) else { return Ok(None) };
    let (RawWindowHandle::Wayland(_), RawDisplayHandle::Wayland(display)) = (window_handle.as_raw(), display_handle.as_raw()) else {
        return Ok(None);
    };
    // SAFETY: the display is the window's open `wl_display`. The reader holds `window` until every object made from this
    // backend has been dropped (`run`), and the window keeps its display open while it lives (the raw-window-handle
    // contract for a handle borrowed from it). A backend made from a foreign display does not close it when dropped.
    let backend = unsafe { Backend::from_foreign_display(display.display.as_ptr().cast()) };
    let connection = Connection::from_backend(backend);
    let surface = surface_id(&*window);
    let mut queue = connection.new_event_queue::<Reader>();
    let qh = queue.handle();
    let display = connection.display();
    let registry = display.get_registry(&qh, ());
    let mut reader = Reader {
        globals: Vec::new(),
        manager: None,
        cursor_shape: None,
        seats: HashMap::new(),
        tablets: Vec::new(),
        tools: HashMap::new(),
        pads: Vec::new(),
        groups: Vec::new(),
        rings: Vec::new(),
        strips: Vec::new(),
        surface,
        shared_cursors: Arc::default(),
        on_event: Box::new(on_event),
        stopping: false,
        panicked: false,
        synced: false,
    };
    queue.roundtrip(&mut reader).map_err(|e| format!("Wayland roundtrip failed: {e}"))?;
    if !reader.globals.iter().any(|(_, interface, _)| interface == ZwpTabletManagerV2::interface().name) {
        return Err("the compositor does not offer the tablet protocol (zwp_tablet_manager_v2)".to_owned());
    }
    let stop = Arc::new(AtomicBool::new(false));
    let wake = Arc::new(Mutex::new(Some(Waker { display, queue: qh })));
    let cursors = Arc::clone(&reader.shared_cursors);
    let (thread_stop, thread_wake) = (Arc::clone(&stop), Arc::clone(&wake));
    // Keeps the display open while a closure that failed to start drops the queue and the connection.
    let keep_open = Arc::clone(&window);
    let thread = std::thread::Builder::new()
        .name(thread_name.to_owned())
        .spawn(move || {
            // Locals drop in reverse order, also when a panic unwinds: the window last, after the connection, and the
            // waker is cleared before either, so a `Tablet` dropped meanwhile never sends on a closed display.
            let window = window;
            let connection = connection;
            let clear_waker = ClearWaker(&thread_wake);
            let (queue, mut reader, registry) = (queue, reader, registry);
            // The tablet seats are bound here, so a thread that fails to start leaves none bound.
            reader.bind_globals(&registry, &queue.handle());
            run(queue, reader, registry, &connection.display(), &thread_stop);
            drop(clear_waker);
            drop(connection);
            drop(window);
            on_closed();
        })
        .map_err(|e| format!("could not start the tablet thread: {e}"));
    if thread.is_err() {
        *wake.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }
    drop(keep_open);
    Ok(Some(Tablet { stop, wake, cursors, thread: Some(thread?) }))
}

/// The protocol id of a Wayland window's surface, as [`TabletEvent::ProximityIn`] names it; `None` for a window that
/// is not a Wayland window.
pub fn surface_id(window: &impl HasWindowHandle) -> Option<u32> {
    let handle = window.window_handle().ok()?;
    let RawWindowHandle::Wayland(handle) = handle.as_raw() else { return None };
    // SAFETY: the pointer is the window's live `wl_surface` proxy, alive while `window` is borrowed; only its protocol
    // id is kept.
    unsafe { ObjectId::from_ptr(WlSurface::interface(), handle.surface.as_ptr().cast()) }.ok().map(|id| id.protocol_id())
}

/// Whether the compositor the app's window will connect to offers the tablet protocol that [`spawn_tablet`] needs,
/// asked on a connection of its own: an app can ask before it creates its window, to choose a native Wayland window
/// over Xwayland for the pen. `Some(false)` when no compositor is named or it cannot be reached.
///
/// `None` when `WAYLAND_SOCKET` is set and not empty: the app's own connection takes that inherited socket in place of
/// `WAYLAND_DISPLAY`, and a second connection cannot be opened on it, so the answer is unknown. The app then tries
/// [`spawn_tablet`] on its window, which reports whether the compositor offers the protocol.
pub fn compositor_offers_tablet() -> Option<bool> {
    let target = probe_target(std::env::var_os("WAYLAND_SOCKET"), std::env::var_os("WAYLAND_DISPLAY"), std::env::var_os("XDG_RUNTIME_DIR"));
    let path = match target {
        ProbeTarget::Unknown => return None,
        ProbeTarget::Nothing => return Some(false),
        ProbeTarget::Socket(path) => path,
    };
    Some(
        craft_unix_connect::connect_unix(path, CONNECT_WAIT)
            .ok()
            .and_then(|stream| Connection::from_socket(stream).ok())
            .is_some_and(|connection| offers_tablet(&connection)),
    )
}

/// How long [`compositor_offers_tablet`] tries to connect to a compositor whose queue of connections is full.
const CONNECT_WAIT: Duration = Duration::from_secs(5);

/// What [`compositor_offers_tablet`] can ask.
#[derive(Debug, PartialEq)]
enum ProbeTarget {
    /// An inherited `WAYLAND_SOCKET`, which only the app's own connection can use.
    Unknown,
    /// No compositor named.
    Nothing,
    /// The compositor's socket.
    Socket(std::path::PathBuf),
}

/// The compositor the app's own connection connects to, from `WAYLAND_SOCKET`, `WAYLAND_DISPLAY` and
/// `XDG_RUNTIME_DIR`: a socket inherited through `WAYLAND_SOCKET` first, as libwayland takes it, then an absolute
/// `WAYLAND_DISPLAY`, or its name in an absolute `XDG_RUNTIME_DIR`. With neither variable set, nothing is named:
/// libwayland would try `wayland-0`, but a windowing library such as winit opens an X11 window then. An empty variable
/// counts as unset, as winit reads them.
fn probe_target(socket: Option<OsString>, display: Option<OsString>, runtime_dir: Option<OsString>) -> ProbeTarget {
    if socket.is_some_and(|socket| !socket.is_empty()) {
        return ProbeTarget::Unknown;
    }
    let Some(name) = display.filter(|name| !name.is_empty()) else { return ProbeTarget::Nothing };
    match runtime_dir {
        _ if Path::new(&name).is_absolute() => ProbeTarget::Socket(PathBuf::from(name)),
        Some(dir) if Path::new(&dir).is_absolute() => ProbeTarget::Socket(Path::new(&dir).join(name)),
        _ => ProbeTarget::Nothing,
    }
}

fn offers_tablet(connection: &Connection) -> bool {
    struct Probe;
    impl Dispatch<WlRegistry, GlobalListContents> for Probe {
        fn event(_: &mut Self, _: &WlRegistry, _: wl_registry::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<Self>) {}
    }
    registry_queue_init::<Probe>(connection).is_ok_and(|(globals, _)| {
        globals.contents().with_list(|list| list.iter().any(|global| global.interface == ZwpTabletManagerV2::interface().name))
    })
}

/// Clears the reader's [`Waker`] when dropped.
struct ClearWaker<'a>(&'a Mutex<Option<Waker>>);

impl Drop for ClearWaker<'_> {
    fn drop(&mut self) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }
}

/// Dispatches the queue until the connection fails, `stop` is set or `on_event` panics, then drops every object made
/// from the connection.
fn run(mut queue: EventQueue<Reader>, mut reader: Reader, registry: WlRegistry, display: &WlDisplay, stop: &AtomicBool) {
    while !stop.load(Ordering::SeqCst) && !reader.panicked {
        if !dispatch_once(&mut queue, &mut reader) {
            break;
        }
    }
    #[cfg(test)]
    tests::count_stop();
    // The window's connection stays open after the reader stops, so the compositor's objects are destroyed here:
    // otherwise its tablet seats would stay bound and keep the pen from moving the pointer. A roundtrip first takes in
    // the tablets, tools and pads announced but not yet dispatched, without reporting their events.
    // The roundtrip and the final flush wait through a full socket, for up to `SHUTDOWN_WAIT` each.
    reader.stopping = true;
    display.sync(&queue.handle(), ShutdownSync);
    let deadline = Instant::now() + SHUTDOWN_WAIT;
    while !reader.synced && Instant::now() < deadline {
        if !dispatch_once(&mut queue, &mut reader) {
            break;
        }
    }
    reader.destroy_all();
    let deadline = Instant::now() + SHUTDOWN_WAIT;
    while Instant::now() < deadline && flush_or_wait(&queue, display) {}
    drop(reader);
    drop(registry);
    drop(queue);
}

/// How long [`dispatch_once`] waits on the socket before the reader checks its stop flag again.
const POLL_INTERVAL: Timespec = Timespec { tv_sec: 0, tv_nsec: 50_000_000 };

/// Dispatches the events that have arrived, sends the requests queued so far, and waits up to [`POLL_INTERVAL`] for
/// more events. `false` when the connection failed.
///
/// A socket too full to take the queued requests (`WouldBlock`) is not a failure: the requests stay queued, the wait
/// also ends when the socket can take them, and the next call sends them. The bounded wait lets the reader see its
/// stop flag even when the wake-up that [`Tablet`]'s drop sends cannot reach the compositor.
fn dispatch_once(queue: &mut EventQueue<Reader>, reader: &mut Reader) -> bool {
    if queue.dispatch_pending(reader).is_err() {
        return false;
    }
    let flushed = match queue.flush() {
        Ok(()) => true,
        Err(WaylandError::Io(e)) if e.kind() == std::io::ErrorKind::WouldBlock => false,
        Err(_) => return false,
    };
    // `None`: events arrived meanwhile, and the next call dispatches them.
    let Some(guard) = queue.prepare_read() else { return true };
    #[cfg(test)]
    tests::count_wait();
    let wanted = if flushed { PollFlags::IN } else { PollFlags::IN | PollFlags::OUT };
    let fd = guard.connection_fd();
    let mut fds = [PollFd::new(&fd, wanted)];
    match poll(&mut fds, Some(&POLL_INTERVAL)) {
        Ok(_) | Err(Errno::INTR) => {}
        Err(_) => return false,
    }
    if !fds[0].revents().intersects(PollFlags::IN | PollFlags::ERR | PollFlags::HUP) {
        return true;
    }
    match guard.read() {
        Ok(_) => true,
        Err(WaylandError::Io(e)) => e.kind() == std::io::ErrorKind::WouldBlock,
        Err(_) => false,
    }
}

/// How long the shutdown's roundtrip and its final flush each wait at most.
const SHUTDOWN_WAIT: Duration = Duration::from_secs(5);

/// Sends the requests queued so far. `true` when the socket was full and the caller should try again: it then waits
/// up to [`POLL_INTERVAL`] for the socket to take more.
fn flush_or_wait(queue: &EventQueue<Reader>, display: &WlDisplay) -> bool {
    match queue.flush() {
        Err(WaylandError::Io(e)) if e.kind() == std::io::ErrorKind::WouldBlock => {}
        Ok(()) | Err(_) => return false,
    }
    let Some(backend) = display.backend().upgrade() else { return false };
    let fd = backend.poll_fd();
    let mut fds = [PollFd::new(&fd, PollFlags::OUT)];
    !matches!(poll(&mut fds, Some(&POLL_INTERVAL)), Err(e) if e != Errno::INTR)
}

/// The user data of the shutdown's `wl_display.sync`, whose answer sets [`Reader::synced`].
struct ShutdownSync;

/// The `wl_seat` version whose `release` request destroys the seat on the compositor's side.
const SEAT_RELEASE_SINCE: u32 = 5;

/// The reader thread's state.
struct Reader {
    /// The globals the first roundtrip listed: (name, interface, version).
    globals: Vec<(u32, String, u32)>,
    manager: Option<ZwpTabletManagerV2>,
    cursor_shape: Option<WpCursorShapeManagerV1>,
    /// Each bound seat by its global name, with its tablet seat.
    seats: HashMap<u32, (WlSeat, ZwpTabletSeatV2)>,
    /// The tablets and pads the tablet seats announced, and the tools by protocol id with their seat's global name.
    tablets: Vec<ZwpTabletV2>,
    tools: HashMap<u32, (u32, ZwpTabletToolV2)>,
    pads: Vec<ZwpTabletPadV2>,
    /// Each pad group with the protocol id of its pad, and each ring and strip with the protocol id of its group.
    groups: Vec<(u32, ZwpTabletPadGroupV2)>,
    rings: Vec<(u32, ZwpTabletPadRingV2)>,
    strips: Vec<(u32, ZwpTabletPadStripV2)>,
    /// The protocol id of the window's surface.
    surface: Option<u32>,
    /// The cursor [`Tablet::set_cursor`] asked for, with each tool's proximity serial over the window.
    shared_cursors: Arc<Mutex<Cursors>>,
    on_event: Box<dyn FnMut(TabletEvent) + Send>,
    /// The reader is shutting down: tool events are no longer reported.
    stopping: bool,
    /// `on_event` panicked: the reader stops and reports nothing more.
    panicked: bool,
    /// The compositor answered the shutdown's `wl_display.sync`.
    synced: bool,
}

impl Reader {
    /// Binds the tablet manager, the cursor shape manager, the compositor and the shared memory for cursor bitmaps when
    /// the compositor offers them, and a tablet seat for every seat, from the globals the first roundtrip listed.
    fn bind_globals(&mut self, registry: &WlRegistry, qh: &QueueHandle<Self>) {
        let globals = std::mem::take(&mut self.globals);
        let find = |wanted: &str| globals.iter().find(|(_, interface, _)| interface == wanted).map(|&(name, _, version)| (name, version));
        let Some((name, version)) = find(ZwpTabletManagerV2::interface().name) else { return };
        self.manager = Some(registry.bind::<ZwpTabletManagerV2, _, _>(name, version.min(1), qh, ()));
        if let Some((name, version)) = find(WpCursorShapeManagerV1::interface().name) {
            self.cursor_shape = Some(registry.bind::<WpCursorShapeManagerV1, _, _>(name, version.min(1), qh, ()));
        }
        if let (Some((compositor, _)), Some((shm, _))) = (find(WlCompositor::interface().name), find(WlShm::interface().name)) {
            let compositor = registry.bind::<WlCompositor, _, _>(compositor, 1, qh, ());
            let shm = registry.bind::<WlShm, _, _>(shm, 1, qh, ());
            let bitmaps = Bitmaps::new(compositor, shm, qh.clone(), self.cursor_shape.is_none());
            self.shared_cursors.lock().unwrap_or_else(PoisonError::into_inner).bitmaps = Some(bitmaps);
        }
        for &(name, ref interface, version) in &globals {
            if interface == WlSeat::interface().name {
                self.add_seat(registry, name, version, qh);
            }
        }
    }

    fn add_seat(&mut self, registry: &WlRegistry, name: u32, version: u32, qh: &QueueHandle<Self>) {
        let Some(manager) = &self.manager else { return };
        let seat = registry.bind::<WlSeat, _, _>(name, version.min(SEAT_RELEASE_SINCE), qh, ());
        let tablet_seat = manager.get_tablet_seat(&seat, qh, ());
        self.seats.insert(name, (seat, tablet_seat));
    }

    /// Forgets tool `id` and destroys it with its cursor objects; `false` for a tool it doesn't know.
    fn remove_tool(&mut self, id: u32) -> bool {
        if let Some(cursor) = self.shared_cursors.lock().unwrap_or_else(PoisonError::into_inner).tools.remove(&id) {
            cursor.destroy();
        }
        let Some((_, tool)) = self.tools.remove(&id) else { return false };
        tool.destroy();
        true
    }

    /// Hands `event` to the app, unless the reader is stopping.
    fn report(&mut self, event: TabletEvent) {
        if self.stopping || self.panicked {
            return;
        }
        let on_event = &mut self.on_event;
        // A panic in the app's callback stops the reader through its normal shutdown.
        if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| on_event(event))).is_err() {
            self.panicked = true;
        }
    }

    /// Destroys every object the reader made on the compositor's side, children first.
    fn destroy_all(&mut self) {
        let bitmaps = {
            let mut cursors = self.shared_cursors.lock().unwrap_or_else(PoisonError::into_inner);
            cursors.tools.drain().for_each(|(_, cursor)| cursor.destroy());
            cursors.bitmaps.take()
        };
        if let Some(bitmaps) = bitmaps {
            bitmaps.destroy();
        }
        self.tools.drain().for_each(|(_, (_, tool))| tool.destroy());
        self.tablets.drain(..).for_each(|tablet| tablet.destroy());
        self.rings.drain(..).for_each(|(_, ring)| ring.destroy());
        self.strips.drain(..).for_each(|(_, strip)| strip.destroy());
        self.groups.drain(..).for_each(|(_, group)| group.destroy());
        self.pads.drain(..).for_each(|pad| pad.destroy());
        for (_, (seat, tablet_seat)) in self.seats.drain() {
            tablet_seat.destroy();
            if seat.version() >= SEAT_RELEASE_SINCE {
                seat.release();
            }
        }
        if let Some(manager) = self.manager.take() {
            manager.destroy();
        }
        if let Some(manager) = self.cursor_shape.take() {
            manager.destroy();
        }
    }
}

impl Dispatch<WlRegistry, ()> for Reader {
    fn event(state: &mut Self, registry: &WlRegistry, event: wl_registry::Event, _: &(), _: &Connection, qh: &QueueHandle<Self>) {
        match event {
            wl_registry::Event::Global { name, interface, version } => {
                if state.manager.is_none() {
                    state.globals.push((name, interface, version));
                } else if interface == WlSeat::interface().name && !state.stopping {
                    // A seat bound while stopping would announce its tablets after the shutdown's roundtrip, too late
                    // for `destroy_all`.
                    state.add_seat(registry, name, version, qh);
                }
            }
            wl_registry::Event::GlobalRemove { name } => {
                // A global removed before `bind_globals` runs must not be bound: the compositor answers a bind of a
                // removed global with a protocol error, which closes the window's connection.
                state.globals.retain(|(global, _, _)| *global != name);
                // The seat's tools end, so the app lets go of what one of them holds.
                let tools: Vec<u32> = state.tools.iter().filter(|(_, (seat, _))| *seat == name).map(|(&id, _)| id).collect();
                for id in tools {
                    if state.remove_tool(id) {
                        state.report(TabletEvent::Removed { tool: id });
                    }
                }
                if let Some((seat, tablet_seat)) = state.seats.remove(&name) {
                    tablet_seat.destroy();
                    if seat.version() >= SEAT_RELEASE_SINCE {
                        seat.release();
                    }
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<WlCallback, ()> for Reader {
    fn event(_: &mut Self, _: &WlCallback, _: wl_callback::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<WlCallback, ShutdownSync> for Reader {
    fn event(state: &mut Self, _: &WlCallback, _: wl_callback::Event, _: &ShutdownSync, _: &Connection, _: &QueueHandle<Self>) {
        state.synced = true;
    }
}

impl Dispatch<WlSeat, ()> for Reader {
    fn event(_: &mut Self, _: &WlSeat, _: wl_seat::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<ZwpTabletManagerV2, ()> for Reader {
    fn event(_: &mut Self, _: &ZwpTabletManagerV2, _: zwp_tablet_manager_v2::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<WpCursorShapeManagerV1, ()> for Reader {
    fn event(_: &mut Self, _: &WpCursorShapeManagerV1, _: wp_cursor_shape_manager_v1::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}

/// The crosshair's objects get no events the reader needs.
macro_rules! ignore_events {
    ($($iface:ty, $event:ty;)*) => {$(
        impl Dispatch<$iface, ()> for Reader {
            fn event(_: &mut Self, _: &$iface, _: $event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
        }
    )*};
}
ignore_events! {
    WlCompositor, wl_compositor::Event;
    WlShm, wl_shm::Event;
    WlShmPool, wl_shm_pool::Event;
    WlBuffer, wl_buffer::Event;
    WlSurface, wl_surface::Event;
}

impl Dispatch<WpCursorShapeDeviceV1, ()> for Reader {
    fn event(_: &mut Self, _: &WpCursorShapeDeviceV1, _: wp_cursor_shape_device_v1::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<ZwpTabletSeatV2, ()> for Reader {
    fn event(state: &mut Self, tablet_seat: &ZwpTabletSeatV2, event: zwp_tablet_seat_v2::Event, _: &(), _: &Connection, qh: &QueueHandle<Self>) {
        match event {
            zwp_tablet_seat_v2::Event::TabletAdded { id } => state.tablets.push(id),
            zwp_tablet_seat_v2::Event::ToolAdded { id } => {
                let shape = state.cursor_shape.as_ref().map(|manager| manager.get_tablet_tool_v2(&id, qh, ()));
                let mut cursors = state.shared_cursors.lock().unwrap_or_else(PoisonError::into_inner);
                let surface = cursors.bitmaps.as_ref().map(Bitmaps::surface);
                cursors.tools.insert(id.id().protocol_id(), ToolCursor { tool: id.clone(), shape, surface, serial: None, shown: None });
                drop(cursors);
                let seat = state.seats.iter().find(|(_, (_, theirs))| theirs == tablet_seat).map_or(0, |(&name, _)| name);
                state.tools.insert(id.id().protocol_id(), (seat, id));
            }
            zwp_tablet_seat_v2::Event::PadAdded { id } => state.pads.push(id),
            _ => {}
        }
    }

    event_created_child!(Reader, ZwpTabletSeatV2, [
        zwp_tablet_seat_v2::EVT_TABLET_ADDED_OPCODE => (ZwpTabletV2, ()),
        zwp_tablet_seat_v2::EVT_TOOL_ADDED_OPCODE => (ZwpTabletToolV2, ()),
        zwp_tablet_seat_v2::EVT_PAD_ADDED_OPCODE => (ZwpTabletPadV2, ()),
    ]);
}

impl Dispatch<ZwpTabletV2, ()> for Reader {
    fn event(state: &mut Self, tablet: &ZwpTabletV2, event: zwp_tablet_v2::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let zwp_tablet_v2::Event::Removed = event {
            state.tablets.retain(|t| t != tablet);
            tablet.destroy();
        }
    }
}

/// Destroys and forgets the children of `owner` in `children`, a list of (owner's protocol id, child).
fn destroy_children<T>(children: &mut Vec<(u32, T)>, owner: u32, destroy: impl Fn(&T)) {
    children.retain(|(of, child)| {
        let theirs = *of == owner;
        if theirs {
            destroy(child);
        }
        !theirs
    });
}

impl Dispatch<ZwpTabletPadV2, ()> for Reader {
    fn event(state: &mut Self, pad: &ZwpTabletPadV2, event: zwp_tablet_pad_v2::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        let pad_id = pad.id().protocol_id();
        match event {
            zwp_tablet_pad_v2::Event::Group { pad_group } => state.groups.push((pad_id, pad_group)),
            zwp_tablet_pad_v2::Event::Removed => {
                // The protocol asks the client to destroy the pad's groups, rings and strips with it.
                let groups: Vec<u32> = state.groups.iter().filter(|(owner, _)| *owner == pad_id).map(|(_, g)| g.id().protocol_id()).collect();
                for group in groups {
                    destroy_children(&mut state.rings, group, ZwpTabletPadRingV2::destroy);
                    destroy_children(&mut state.strips, group, ZwpTabletPadStripV2::destroy);
                }
                destroy_children(&mut state.groups, pad_id, ZwpTabletPadGroupV2::destroy);
                state.pads.retain(|p| p != pad);
                pad.destroy();
            }
            _ => {}
        }
    }

    event_created_child!(Reader, ZwpTabletPadV2, [
        zwp_tablet_pad_v2::EVT_GROUP_OPCODE => (ZwpTabletPadGroupV2, ()),
    ]);
}

impl Dispatch<ZwpTabletPadGroupV2, ()> for Reader {
    fn event(state: &mut Self, group: &ZwpTabletPadGroupV2, event: zwp_tablet_pad_group_v2::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        match event {
            zwp_tablet_pad_group_v2::Event::Ring { ring } => state.rings.push((group.id().protocol_id(), ring)),
            zwp_tablet_pad_group_v2::Event::Strip { strip } => state.strips.push((group.id().protocol_id(), strip)),
            _ => {}
        }
    }

    event_created_child!(Reader, ZwpTabletPadGroupV2, [
        zwp_tablet_pad_group_v2::EVT_RING_OPCODE => (ZwpTabletPadRingV2, ()),
        zwp_tablet_pad_group_v2::EVT_STRIP_OPCODE => (ZwpTabletPadStripV2, ()),
    ]);
}

impl Dispatch<ZwpTabletPadRingV2, ()> for Reader {
    fn event(_: &mut Self, _: &ZwpTabletPadRingV2, _: zwp_tablet_pad_ring_v2::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<ZwpTabletPadStripV2, ()> for Reader {
    fn event(_: &mut Self, _: &ZwpTabletPadStripV2, _: zwp_tablet_pad_strip_v2::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<ZwpTabletToolV2, ()> for Reader {
    fn event(state: &mut Self, tool: &ZwpTabletToolV2, event: zwp_tablet_tool_v2::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        use zwp_tablet_tool_v2::Event;
        let id = tool.id().protocol_id();
        let translated = match event {
            Event::Type { tool_type: WEnum::Value(kind) } => tool_type(kind).map(|kind| TabletEvent::Type { tool: id, kind }),
            Event::Capability { capability: WEnum::Value(capability) } => {
                capability_of(capability).map(|capability| TabletEvent::Capability { tool: id, capability })
            }
            Event::ProximityIn { serial, surface, .. } => {
                let surface = surface.id().protocol_id();
                let on_window = Some(surface) == state.surface;
                state.proximity(id, on_window.then_some(serial));
                if !on_window {
                    let cursors = state.shared_cursors.lock().unwrap_or_else(PoisonError::into_inner);
                    if let Some(cursor) = cursors.tools.get(&id) {
                        cursor.show(serial, &Cursor::Default, cursors.bitmaps.as_ref());
                    }
                }
                Some(TabletEvent::ProximityIn { tool: id, surface, on_window })
            }
            Event::ProximityOut => {
                state.proximity(id, None);
                Some(TabletEvent::ProximityOut { tool: id })
            }
            Event::Down { .. } => Some(TabletEvent::Down { tool: id }),
            Event::Up => Some(TabletEvent::Up { tool: id }),
            Event::Motion { x, y } => Some(TabletEvent::Motion { tool: id, x, y }),
            Event::Pressure { pressure } => Some(TabletEvent::Pressure { tool: id, value: pressure }),
            Event::Tilt { tilt_x, tilt_y } => Some(TabletEvent::Tilt { tool: id, x: tilt_x, y: tilt_y }),
            Event::Rotation { degrees } => Some(TabletEvent::Rotation { tool: id, degrees }),
            Event::Slider { position } => Some(TabletEvent::Slider { tool: id, position }),
            Event::Button { button, state: button_state, .. } => {
                Some(TabletEvent::Button { tool: id, button, pressed: button_state == WEnum::Value(zwp_tablet_tool_v2::ButtonState::Pressed) })
            }
            Event::Frame { .. } => Some(TabletEvent::Frame { tool: id }),
            Event::Removed => {
                if state.remove_tool(id) {
                    Some(TabletEvent::Removed { tool: id })
                } else {
                    // Already ended with its seat (which reported it), or never tracked.
                    tool.destroy();
                    None
                }
            }
            _ => None,
        };
        if let Some(event) = translated {
            state.report(event);
        }
    }
}

impl Reader {
    /// Records whether tool `id` is over the window, with the serial to set its cursor with, and gives it the wanted
    /// cursor.
    fn proximity(&self, id: u32, serial: Option<u32>) {
        let mut cursors = self.shared_cursors.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(t) = cursors.tools.get_mut(&id) {
            t.serial = serial;
            t.shown = None;
        }
        cursors.apply();
    }
}

fn tool_type(kind: zwp_tablet_tool_v2::Type) -> Option<ToolType> {
    use zwp_tablet_tool_v2::Type;
    Some(match kind {
        Type::Pen => ToolType::Pen,
        Type::Eraser => ToolType::Eraser,
        Type::Brush => ToolType::Brush,
        Type::Pencil => ToolType::Pencil,
        Type::Airbrush => ToolType::Airbrush,
        Type::Finger => ToolType::Finger,
        Type::Mouse => ToolType::Mouse,
        Type::Lens => ToolType::Lens,
        _ => return None,
    })
}

fn capability_of(capability: zwp_tablet_tool_v2::Capability) -> Option<Capability> {
    use zwp_tablet_tool_v2::Capability as C;
    Some(match capability {
        C::Tilt => Capability::Tilt,
        C::Pressure => Capability::Pressure,
        C::Distance => Capability::Distance,
        C::Rotation => Capability::Rotation,
        C::Slider => Capability::Slider,
        C::Wheel => Capability::Wheel,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use raw_window_handle::{DisplayHandle, HandleError, WindowHandle};

    /// The name of the reader thread, once for each time a reader started its wait on the socket. A test that counts
    /// waits gives its reader a thread name no other test uses.
    static WAITS: Mutex<Vec<String>> = Mutex::new(Vec::new());
    /// Signaled each time a reader thread records a wait in [`WAITS`].
    static WAIT_RECORDED: std::sync::Condvar = std::sync::Condvar::new();

    /// Records that the current reader thread started a wait on the socket.
    pub(super) fn count_wait() {
        let name = std::thread::current().name().unwrap_or_default().to_owned();
        WAITS.lock().unwrap_or_else(PoisonError::into_inner).push(name);
        WAIT_RECORDED.notify_all();
    }

    /// How many waits on the socket the reader thread named `name` has started.
    fn waits(name: &str) -> usize {
        WAITS.lock().unwrap_or_else(PoisonError::into_inner).iter().filter(|wait| *wait == name).count()
    }

    /// Records in [`CLOSED`] that the reader thread it names stopped, when the reader drops its `on_event` holding it,
    /// also while a panic unwinds.
    struct CountClose(&'static str);

    impl Drop for CountClose {
        fn drop(&mut self) {
            CLOSED.lock().unwrap_or_else(PoisonError::into_inner).push(self.0.to_owned());
            // Taking the wait lock orders this notification after a waiter's check of `CLOSED`.
            drop(WAITS.lock().unwrap_or_else(PoisonError::into_inner));
            WAIT_RECORDED.notify_all();
        }
    }

    /// The names of reader threads that have stopped, recorded by [`CountClose`] and by [`count_stop`].
    static CLOSED: Mutex<Vec<String>> = Mutex::new(Vec::new());

    /// The reader thread named [`NO_CROSSHAIR`] makes no crosshair, as when its shared memory cannot be made.
    const NO_CROSSHAIR: &str = "test-tablet-no-crosshair";

    /// Whether the current reader thread makes no crosshair.
    pub(super) fn refuses_crosshair() -> bool {
        std::thread::current().name() == Some(NO_CROSSHAIR)
    }

    /// Records that the current reader thread left its dispatch loop and polls the socket for events no more.
    pub(super) fn count_stop() {
        let name = std::thread::current().name().unwrap_or_default().to_owned();
        CLOSED.lock().unwrap_or_else(PoisonError::into_inner).push(name);
        // Taking the wait lock orders this notification after a waiter's check of `CLOSED`.
        drop(WAITS.lock().unwrap_or_else(PoisonError::into_inner));
        WAIT_RECORDED.notify_all();
    }

    /// Blocks until the reader thread named `name` has started more than `seen` waits on the socket (`true`), or has
    /// left its dispatch loop or stopped (`false`). A reader in its dispatch loop starts a new wait at least once every
    /// [`POLL_INTERVAL`] while no events arrive, so one of the two always happens.
    fn wait_for_more_waits(name: &str, seen: usize) -> bool {
        let mut waits = WAITS.lock().unwrap_or_else(PoisonError::into_inner);
        loop {
            // Checked first: the shutdown after the dispatch loop also waits on the socket.
            if CLOSED.lock().unwrap_or_else(PoisonError::into_inner).iter().any(|closed| closed == name) {
                return false;
            }
            if waits.iter().filter(|wait| *wait == name).count() > seen {
                return true;
            }
            waits = WAIT_RECORDED.wait(waits).unwrap_or_else(PoisonError::into_inner);
        }
    }

    /// A window whose handles are not Wayland's: a web display and no window handle.
    struct NotWayland;

    impl HasWindowHandle for NotWayland {
        fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
            Err(HandleError::NotSupported)
        }
    }

    impl HasDisplayHandle for NotWayland {
        fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
            Ok(DisplayHandle::web())
        }
    }

    #[test]
    fn a_thread_name_with_a_nul_byte_is_an_error_for_a_window_that_is_not_wayland() {
        let started = spawn_tablet("test-tablet\0nul", Arc::new(NotWayland), |_| {}, || {});
        assert!(matches!(&started, Err(reason) if reason.contains("NUL")), "{started:?}");
    }

    #[test]
    fn a_window_that_is_not_wayland_starts_no_reader() {
        let started = spawn_tablet("test-tablet", Arc::new(NotWayland), |_| {}, || {});
        assert!(matches!(started, Ok(None)), "{started:?}");
    }

    /// An in-process compositor on one end of a socket pair: `wl_compositor`, `wl_seat` and, with `tablet`,
    /// `zwp_tablet_manager_v2`. When a client asks for a tablet seat it announces one tablet and one eraser tool, and
    /// sends the eraser over the client's surface: proximity in, pressure, motion and a frame, then proximity out and
    /// a frame. With [`Options::cursor_shape`] it also offers `wp_cursor_shape_manager_v1` and records the cursors the
    /// client sets; with [`Options::stay`] the eraser stays over the surface after its first frame. With
    /// [`Options::shm`] it offers `wl_shm`, and with [`Options::remove_seat`] the eraser touches the tablet in its first
    /// frame and the seat goes away right after.
    mod server {
        use std::os::unix::net::UnixStream;
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::{Arc, Mutex, PoisonError};

        use wayland_protocols::wp::cursor_shape::v1::server::wp_cursor_shape_device_v1::{self, WpCursorShapeDeviceV1};
        use wayland_protocols::wp::cursor_shape::v1::server::wp_cursor_shape_manager_v1::{self, WpCursorShapeManagerV1};

        use wayland_protocols::wp::tablet::zv2::server::zwp_tablet_manager_v2::{self, ZwpTabletManagerV2};
        use wayland_protocols::wp::tablet::zv2::server::zwp_tablet_pad_group_v2::{self, ZwpTabletPadGroupV2};
        use wayland_protocols::wp::tablet::zv2::server::zwp_tablet_pad_ring_v2::{self, ZwpTabletPadRingV2};
        use wayland_protocols::wp::tablet::zv2::server::zwp_tablet_pad_strip_v2::{self, ZwpTabletPadStripV2};
        use wayland_protocols::wp::tablet::zv2::server::zwp_tablet_pad_v2::{self, ZwpTabletPadV2};
        use wayland_protocols::wp::tablet::zv2::server::zwp_tablet_seat_v2::{self, ZwpTabletSeatV2};
        use wayland_protocols::wp::tablet::zv2::server::zwp_tablet_tool_v2::{self, ZwpTabletToolV2};
        use wayland_protocols::wp::tablet::zv2::server::zwp_tablet_v2::{self, ZwpTabletV2};
        use wayland_server::backend::ClientData;
        use wayland_server::backend::GlobalId;
        use wayland_server::protocol::wl_buffer::{self, WlBuffer};
        use wayland_server::protocol::wl_compositor::{self, WlCompositor};
        use wayland_server::protocol::wl_seat::{self, WlSeat};
        use wayland_server::protocol::wl_shm::{self, WlShm};
        use wayland_server::protocol::wl_shm_pool::{self, WlShmPool};
        use wayland_server::protocol::wl_surface::{self, WlSurface};
        use wayland_server::{Client, DataInit, Dispatch, Display, DisplayHandle, GlobalDispatch, New};

        /// The tablet objects the client destroyed, by interface.
        pub type Destroyed = Arc<Mutex<Vec<&'static str>>>;

        /// The cursors the client set for the tool: a shape's name, or "hidden".
        pub type Cursors = Arc<Mutex<Vec<String>>>;

        /// What the compositor offers beyond the tablet protocol. With `buffers`, each buffer the client makes is
        /// recorded among the cursors as "buffer <width>x<height>".
        #[derive(Clone, Copy, Default)]
        pub struct Options {
            pub cursor_shape: bool,
            pub stay: bool,
            pub shm: bool,
            pub remove_seat: bool,
            pub buffers: bool,
        }

        /// A surface's user data: the size of the buffer attached last.
        type Attached = Mutex<Option<[i32; 2]>>;

        struct State {
            surface: Option<WlSurface>,
            destroyed: Destroyed,
            cursors: Cursors,
            options: Options,
            seat: Option<GlobalId>,
        }

        impl State {
            fn destroyed(&self, interface: &'static str) {
                self.destroyed.lock().unwrap_or_else(PoisonError::into_inner).push(interface);
            }
        }

        struct NoData;
        impl ClientData for NoData {}

        /// Runs the compositor on a thread of its own until `stop` is set, and lists in `destroyed` the tablet
        /// objects the client destroys.
        pub fn start(stream: UnixStream, tablet: bool, stop: Arc<AtomicBool>, destroyed: Destroyed) -> std::thread::JoinHandle<()> {
            start_with(stream, tablet, Options::default(), stop, destroyed, Cursors::default())
        }

        /// [`start`] with `options`, recording in `cursors` the cursors the client sets.
        pub fn start_with(
            stream: UnixStream,
            tablet: bool,
            options: Options,
            stop: Arc<AtomicBool>,
            destroyed: Destroyed,
            cursors: Cursors,
        ) -> std::thread::JoinHandle<()> {
            std::thread::spawn(move || {
                let Ok(mut display) = Display::<State>::new() else { panic!("no display") };
                let handle = display.handle();
                handle.create_global::<State, WlCompositor, ()>(1, ());
                let seat = handle.create_global::<State, WlSeat, ()>(1, ());
                if options.shm {
                    handle.create_global::<State, WlShm, ()>(1, ());
                }
                if tablet {
                    handle.create_global::<State, ZwpTabletManagerV2, ()>(1, ());
                }
                if options.cursor_shape {
                    handle.create_global::<State, WpCursorShapeManagerV1, ()>(1, ());
                }
                if display.handle().insert_client(stream, Arc::new(NoData)).is_err() {
                    panic!("client not inserted");
                }
                let mut state = State { surface: None, destroyed, cursors, options, seat: Some(seat) };
                while !stop.load(Ordering::SeqCst) {
                    if display.dispatch_clients(&mut state).is_err() || display.flush_clients().is_err() {
                        break;
                    }
                    std::thread::yield_now();
                }
            })
        }

        macro_rules! bind_global {
            ($iface:ty) => {
                impl GlobalDispatch<$iface, ()> for State {
                    fn bind(_: &mut Self, _: &DisplayHandle, _: &Client, resource: New<$iface>, _: &(), init: &mut DataInit<'_, Self>) {
                        init.init(resource, ());
                    }
                }
            };
        }
        bind_global!(WlCompositor);
        bind_global!(WlSeat);
        bind_global!(ZwpTabletManagerV2);
        bind_global!(WpCursorShapeManagerV1);
        bind_global!(WlShm);

        impl Dispatch<WlShm, ()> for State {
            fn request(_: &mut Self, _: &Client, _: &WlShm, request: wl_shm::Request, _: &(), _: &DisplayHandle, init: &mut DataInit<'_, Self>) {
                if let wl_shm::Request::CreatePool { id, .. } = request {
                    init.init(id, ());
                }
            }
        }

        impl Dispatch<WlShmPool, ()> for State {
            fn request(
                state: &mut Self,
                _: &Client,
                _: &WlShmPool,
                request: wl_shm_pool::Request,
                _: &(),
                _: &DisplayHandle,
                init: &mut DataInit<'_, Self>,
            ) {
                if let wl_shm_pool::Request::CreateBuffer { id, width, height, .. } = request {
                    init.init(id, [width, height]);
                    if state.options.buffers {
                        state.cursors.lock().unwrap_or_else(PoisonError::into_inner).push(format!("buffer {width}x{height}"));
                    }
                }
            }
        }

        impl Dispatch<WlBuffer, [i32; 2]> for State {
            fn request(_: &mut Self, _: &Client, _: &WlBuffer, _: wl_buffer::Request, _: &[i32; 2], _: &DisplayHandle, _: &mut DataInit<'_, Self>) {}
        }

        impl Dispatch<WpCursorShapeManagerV1, ()> for State {
            fn request(
                _: &mut Self,
                _: &Client,
                _: &WpCursorShapeManagerV1,
                request: wp_cursor_shape_manager_v1::Request,
                _: &(),
                _: &DisplayHandle,
                init: &mut DataInit<'_, Self>,
            ) {
                match request {
                    wp_cursor_shape_manager_v1::Request::GetTabletToolV2 { cursor_shape_device, .. }
                    | wp_cursor_shape_manager_v1::Request::GetPointer { cursor_shape_device, .. } => {
                        init.init(cursor_shape_device, ());
                    }
                    _ => {}
                }
            }
        }

        impl Dispatch<WpCursorShapeDeviceV1, ()> for State {
            fn request(
                state: &mut Self,
                _: &Client,
                device: &WpCursorShapeDeviceV1,
                request: wp_cursor_shape_device_v1::Request,
                _: &(),
                _: &DisplayHandle,
                _: &mut DataInit<'_, Self>,
            ) {
                if let wp_cursor_shape_device_v1::Request::SetShape { shape: wayland_server::WEnum::Value(shape), .. } = request {
                    // Version 2 added `dnd_ask` and `all_resize`: a real compositor ends the connection when an older
                    // device gets one, so they are recorded as such.
                    use wp_cursor_shape_device_v1::Shape;
                    let since_v2 = matches!(shape, Shape::DndAsk | Shape::AllResize);
                    let seen = if since_v2 && wayland_server::Resource::version(device) < 2 {
                        format!("{shape:?}, not in version {}", wayland_server::Resource::version(device))
                    } else {
                        format!("{shape:?}")
                    };
                    state.cursors.lock().unwrap_or_else(PoisonError::into_inner).push(seen);
                }
            }
        }

        impl Dispatch<WlCompositor, ()> for State {
            fn request(
                state: &mut Self,
                _: &Client,
                _: &WlCompositor,
                request: wl_compositor::Request,
                _: &(),
                _: &DisplayHandle,
                init: &mut DataInit<'_, Self>,
            ) {
                if let wl_compositor::Request::CreateSurface { id } = request {
                    // The first surface is the window's; later ones are the reader's cursor surfaces.
                    let surface = init.init(id, Attached::default());
                    state.surface.get_or_insert(surface);
                }
            }
        }

        impl Dispatch<WlSurface, Attached> for State {
            fn request(
                _: &mut Self,
                _: &Client,
                _: &WlSurface,
                request: wl_surface::Request,
                attached: &Attached,
                _: &DisplayHandle,
                _: &mut DataInit<'_, Self>,
            ) {
                if let wl_surface::Request::Attach { buffer, .. } = request {
                    let size = buffer.and_then(|buffer| wayland_server::Resource::data::<[i32; 2]>(&buffer).copied());
                    *attached.lock().unwrap_or_else(PoisonError::into_inner) = size;
                }
            }
        }

        impl Dispatch<WlSeat, ()> for State {
            fn request(_: &mut Self, _: &Client, _: &WlSeat, _: wl_seat::Request, _: &(), _: &DisplayHandle, _: &mut DataInit<'_, Self>) {}
        }

        impl Dispatch<ZwpTabletManagerV2, ()> for State {
            fn request(
                state: &mut Self,
                client: &Client,
                _: &ZwpTabletManagerV2,
                request: zwp_tablet_manager_v2::Request,
                _: &(),
                handle: &DisplayHandle,
                init: &mut DataInit<'_, Self>,
            ) {
                let zwp_tablet_manager_v2::Request::GetTabletSeat { tablet_seat, .. } = request else {
                    state.destroyed("zwp_tablet_manager_v2");
                    return;
                };
                let seat = init.init(tablet_seat, ());
                let (Ok(tablet), Ok(tool), Ok(pad), Ok(group), Ok(ring), Ok(strip), Some(surface)) = (
                    client.create_resource::<ZwpTabletV2, (), Self>(handle, 1, ()),
                    client.create_resource::<ZwpTabletToolV2, (), Self>(handle, 1, ()),
                    client.create_resource::<ZwpTabletPadV2, (), Self>(handle, 1, ()),
                    client.create_resource::<ZwpTabletPadGroupV2, (), Self>(handle, 1, ()),
                    client.create_resource::<ZwpTabletPadRingV2, (), Self>(handle, 1, ()),
                    client.create_resource::<ZwpTabletPadStripV2, (), Self>(handle, 1, ()),
                    state.surface.clone(),
                ) else {
                    panic!("tablet resources not created");
                };
                seat.tablet_added(&tablet);
                tablet.done();
                seat.tool_added(&tool);
                tool._type(zwp_tablet_tool_v2::Type::Eraser);
                tool.capability(zwp_tablet_tool_v2::Capability::Pressure);
                tool.done();
                seat.pad_added(&pad);
                pad.group(&group);
                group.ring(&ring);
                group.strip(&strip);
                group.done();
                pad.done();
                tool.proximity_in(1, &tablet, &surface);
                if state.options.remove_seat {
                    tool.down(2);
                }
                tool.pressure(65_535);
                tool.motion(3.0, 4.0);
                tool.frame(0);
                if state.options.remove_seat
                    && let Some(seat) = state.seat.take()
                {
                    handle.remove_global::<Self>(seat);
                } else if !state.options.stay {
                    tool.proximity_out();
                    tool.frame(1);
                }
                pad.removed();
            }
        }

        /// The only request these objects get from the reader is `destroy`.
        macro_rules! record_destroy {
            ($iface:ty, $request:ty, $name:literal) => {
                impl Dispatch<$iface, ()> for State {
                    fn request(state: &mut Self, _: &Client, _: &$iface, _: $request, _: &(), _: &DisplayHandle, _: &mut DataInit<'_, Self>) {
                        state.destroyed($name);
                    }
                }
            };
        }
        record_destroy!(ZwpTabletSeatV2, zwp_tablet_seat_v2::Request, "zwp_tablet_seat_v2");
        record_destroy!(ZwpTabletV2, zwp_tablet_v2::Request, "zwp_tablet_v2");

        impl Dispatch<ZwpTabletToolV2, ()> for State {
            fn request(
                state: &mut Self,
                _: &Client,
                _: &ZwpTabletToolV2,
                request: zwp_tablet_tool_v2::Request,
                _: &(),
                _: &DisplayHandle,
                _: &mut DataInit<'_, Self>,
            ) {
                match request {
                    zwp_tablet_tool_v2::Request::SetCursor { surface, hotspot_x, hotspot_y, .. } => {
                        let attached = surface.map(|surface| {
                            wayland_server::Resource::data::<Attached>(&surface)
                                .and_then(|attached| *attached.lock().unwrap_or_else(PoisonError::into_inner))
                        });
                        // The crosshair is the 15-pixel bitmap with its hotspot in the middle.
                        let cursor = match attached {
                            None => "hidden".to_owned(),
                            Some(Some([15, 15])) if (hotspot_x, hotspot_y) == (7, 7) => "crosshair".to_owned(),
                            Some(Some([width, height])) => format!("image {width}x{height} at {hotspot_x},{hotspot_y}"),
                            Some(None) => "a surface without a buffer".to_owned(),
                        };
                        state.cursors.lock().unwrap_or_else(PoisonError::into_inner).push(cursor);
                    }
                    zwp_tablet_tool_v2::Request::Destroy => state.destroyed("zwp_tablet_tool_v2"),
                    _ => {}
                }
            }
        }
        record_destroy!(ZwpTabletPadV2, zwp_tablet_pad_v2::Request, "zwp_tablet_pad_v2");
        record_destroy!(ZwpTabletPadGroupV2, zwp_tablet_pad_group_v2::Request, "zwp_tablet_pad_group_v2");
        record_destroy!(ZwpTabletPadRingV2, zwp_tablet_pad_ring_v2::Request, "zwp_tablet_pad_ring_v2");
        record_destroy!(ZwpTabletPadStripV2, zwp_tablet_pad_strip_v2::Request, "zwp_tablet_pad_strip_v2");
    }

    /// A Wayland window on the client end of a socket pair: its connection, one surface, and its own queue.
    struct TestWindow {
        connection: Connection,
        surface: WlSurface,
        queue: Mutex<(EventQueue<Globals>, Globals)>,
    }

    /// The test window's own queue state.
    struct Globals(Vec<(u32, String)>);

    impl Dispatch<WlRegistry, ()> for Globals {
        fn event(state: &mut Self, _: &WlRegistry, event: wl_registry::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
            if let wl_registry::Event::Global { name, interface, .. } = event {
                state.0.push((name, interface));
            }
        }
    }

    impl Dispatch<wayland_client::protocol::wl_compositor::WlCompositor, ()> for Globals {
        fn event(
            _: &mut Self,
            _: &wayland_client::protocol::wl_compositor::WlCompositor,
            _: wayland_client::protocol::wl_compositor::Event,
            _: &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
        }
    }

    impl Dispatch<WlSurface, ()> for Globals {
        fn event(_: &mut Self, _: &WlSurface, _: wayland_client::protocol::wl_surface::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
    }

    impl TestWindow {
        fn connect(stream: std::os::unix::net::UnixStream) -> Self {
            use wayland_client::protocol::wl_compositor::WlCompositor;
            let Ok(connection) = Connection::from_socket(stream) else { panic!("no connection") };
            let mut queue = connection.new_event_queue::<Globals>();
            let qh = queue.handle();
            let registry = connection.display().get_registry(&qh, ());
            let mut globals = Globals(Vec::new());
            if queue.roundtrip(&mut globals).is_err() {
                panic!("roundtrip failed");
            }
            let Some(&(name, _)) = globals.0.iter().find(|(_, interface)| interface == "wl_compositor") else { panic!("no compositor") };
            let compositor = registry.bind::<WlCompositor, _, _>(name, 1, &qh, ());
            let surface = compositor.create_surface(&qh, ());
            if queue.roundtrip(&mut globals).is_err() {
                panic!("roundtrip failed");
            }
            Self { connection, surface, queue: Mutex::new((queue, globals)) }
        }

        /// Waits until the compositor has handled every request sent on the connection so far.
        fn roundtrip(&self) {
            let mut guard = self.queue.lock().unwrap_or_else(PoisonError::into_inner);
            let (queue, globals) = &mut *guard;
            if queue.roundtrip(globals).is_err() {
                panic!("roundtrip failed");
            }
        }
    }

    impl HasWindowHandle for TestWindow {
        fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
            let surface = std::ptr::NonNull::new(self.surface.id().as_ptr().cast()).ok_or(HandleError::Unavailable)?;
            let raw = RawWindowHandle::Wayland(raw_window_handle::WaylandWindowHandle::new(surface));
            // SAFETY: the surface proxy lives as long as `self`.
            Ok(unsafe { WindowHandle::borrow_raw(raw) })
        }
    }

    impl HasDisplayHandle for TestWindow {
        fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
            let display = std::ptr::NonNull::new(self.connection.backend().display_ptr().cast()).ok_or(HandleError::Unavailable)?;
            let raw = RawDisplayHandle::Wayland(raw_window_handle::WaylandDisplayHandle::new(display));
            // SAFETY: the connection, which owns the display, lives as long as `self`.
            Ok(unsafe { DisplayHandle::borrow_raw(raw) })
        }
    }

    #[test]
    fn tool_events_on_the_windows_surface_are_reported_and_dropping_stops_the_reader() {
        let Ok((server_end, client_end)) = std::os::unix::net::UnixStream::pair() else { panic!("no socket pair") };
        let stop_server = Arc::new(AtomicBool::new(false));
        let destroyed = server::Destroyed::default();
        let compositor = server::start(server_end, true, Arc::clone(&stop_server), Arc::clone(&destroyed));
        let window = Arc::new(TestWindow::connect(client_end));
        let (events, received) = std::sync::mpsc::channel();
        let (closed, closed_received) = std::sync::mpsc::channel();
        let started = spawn_tablet(
            "test-tablet",
            Arc::clone(&window),
            move |event| {
                let _ = events.send(event);
            },
            move || {
                let _ = closed.send(());
            },
        );
        let Ok(Some(tablet)) = started else { panic!("the reader did not start: {started:?}") };
        let mut got = Vec::new();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while got.iter().filter(|e| matches!(e, TabletEvent::Frame { .. })).count() < 2 {
            match received.recv_timeout(deadline.saturating_duration_since(std::time::Instant::now())) {
                Ok(event) => got.push(event),
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => panic!("no second frame within 30 s after {got:?}"),
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => panic!("the reader stopped early after {got:?}"),
            }
        }
        let Some(&TabletEvent::Type { tool, .. }) = got.first() else { panic!("{got:?}") };
        let expected = [
            TabletEvent::Type { tool, kind: ToolType::Eraser },
            TabletEvent::Capability { tool, capability: Capability::Pressure },
            TabletEvent::ProximityIn { tool, surface: surface_id(&*window).unwrap_or_default(), on_window: true },
            TabletEvent::Pressure { tool, value: 65_535 },
            TabletEvent::Motion { tool, x: 3.0, y: 4.0 },
            TabletEvent::Frame { tool },
            TabletEvent::ProximityOut { tool },
            TabletEvent::Frame { tool },
        ];
        assert_eq!(got, expected);
        drop(tablet);
        assert_eq!(closed_received.recv(), Ok(()), "on_closed runs when the reader is dropped");
        assert_eq!(Arc::strong_count(&window), 1, "the stopped reader no longer holds the window");
        // The window's connection stays open: the reader destroyed its objects on the compositor's side.
        window.roundtrip();
        // The removed pad's group, ring and strip go with it, before the shutdown destroys the rest.
        let destroyed = destroyed.lock().unwrap_or_else(PoisonError::into_inner).clone();
        let expected = [
            "zwp_tablet_pad_ring_v2",
            "zwp_tablet_pad_strip_v2",
            "zwp_tablet_pad_group_v2",
            "zwp_tablet_pad_v2",
            "zwp_tablet_tool_v2",
            "zwp_tablet_v2",
            "zwp_tablet_seat_v2",
            "zwp_tablet_manager_v2",
        ];
        assert_eq!(destroyed, expected);
        stop_server.store(true, Ordering::SeqCst);
        let _ = compositor.join();
    }

    #[test]
    fn a_shape_newer_than_the_device_falls_back_to_the_arrow() {
        for shape in [Shape::DndAsk, Shape::AllResize] {
            assert_eq!(shape_at(shape, 1), Shape::Default, "{shape:?}");
            assert_eq!(shape_at(shape, 2), shape, "{shape:?}");
        }
        for shape in [Shape::Default, Shape::Crosshair, Shape::ZoomOut] {
            assert_eq!(shape_at(shape, 1), shape, "{shape:?}");
        }
    }

    /// The arrow at proximity in, then the cursors the app asks for, each sent once.
    #[test]
    fn set_cursor_reaches_a_tool_over_the_window() {
        let Ok((server_end, client_end)) = std::os::unix::net::UnixStream::pair() else { panic!("no socket pair") };
        let stop_server = Arc::new(AtomicBool::new(false));
        let cursors = server::Cursors::default();
        let options = server::Options { cursor_shape: true, stay: true, ..Default::default() };
        let compositor = server::start_with(server_end, true, options, Arc::clone(&stop_server), server::Destroyed::default(), Arc::clone(&cursors));
        let window = Arc::new(TestWindow::connect(client_end));
        let (frames, framed) = std::sync::mpsc::channel();
        let started = spawn_tablet(
            "test-tablet",
            Arc::clone(&window),
            move |event| {
                if matches!(event, TabletEvent::Frame { .. }) {
                    let _ = frames.send(());
                }
            },
            || {},
        );
        let Ok(Some(tablet)) = started else { panic!("the reader did not start: {started:?}") };
        assert_eq!(framed.recv_timeout(Duration::from_secs(30)), Ok(()), "no frame within 30 s");
        let seen = || cursors.lock().unwrap_or_else(PoisonError::into_inner).clone();
        let wait_for = |n: usize| {
            let deadline = Instant::now() + Duration::from_secs(30);
            while seen().len() < n && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(5));
            }
            seen()
        };
        assert_eq!(wait_for(1), ["Default"], "the arrow until the app asks for another cursor");
        tablet.set_cursor(Cursor::Shape(Shape::Crosshair));
        tablet.set_cursor(Cursor::Shape(Shape::Crosshair));
        tablet.set_cursor(Cursor::Hidden);
        assert_eq!(wait_for(3), ["Default", "Crosshair", "hidden"], "each change once");
        // The compositor's device is version 1: the version 2 shapes show as the arrow.
        tablet.set_cursor(Cursor::Shape(Shape::DndAsk));
        tablet.set_cursor(Cursor::Shape(Shape::AllResize));
        tablet.set_cursor(Cursor::Shape(Shape::Crosshair));
        assert_eq!(wait_for(6), ["Default", "Crosshair", "hidden", "Default", "Default", "Crosshair"]);
        drop(tablet);
        stop_server.store(true, Ordering::SeqCst);
        let _ = compositor.join();
    }

    /// Without cursor-shape, the crosshair at proximity in, and a hidden cursor now that it can be shown again.
    #[test]
    fn a_compositor_without_cursor_shapes_gets_the_crosshair() {
        let Ok((server_end, client_end)) = std::os::unix::net::UnixStream::pair() else { panic!("no socket pair") };
        let stop_server = Arc::new(AtomicBool::new(false));
        let cursors = server::Cursors::default();
        let options = server::Options { stay: true, shm: true, ..Default::default() };
        let compositor = server::start_with(server_end, true, options, Arc::clone(&stop_server), server::Destroyed::default(), Arc::clone(&cursors));
        let window = Arc::new(TestWindow::connect(client_end));
        let started = spawn_tablet("test-tablet", Arc::clone(&window), |_| {}, || {});
        let Ok(Some(tablet)) = started else { panic!("the reader did not start: {started:?}") };
        let seen = || cursors.lock().unwrap_or_else(PoisonError::into_inner).clone();
        let wait_for = |n: usize| {
            let deadline = Instant::now() + Duration::from_secs(30);
            while seen().len() < n && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(5));
            }
            seen()
        };
        assert_eq!(wait_for(1), ["crosshair"], "the tool shows a cursor at proximity in");
        tablet.set_cursor(Cursor::Hidden);
        tablet.set_cursor(Cursor::Shape(Shape::Text));
        assert_eq!(wait_for(3), ["crosshair", "hidden", "crosshair"]);
        drop(tablet);
        stop_server.store(true, Ordering::SeqCst);
        let _ = compositor.join();
    }

    /// A 4×3 image with its hotspot at (1, 2), filled with one color.
    fn image(rgba: [u8; 4]) -> CursorImage {
        let Ok(image) = CursorImage::from_rgba(&rgba.repeat(12), [4, 3], [1, 2]) else { panic!("a valid image") };
        image
    }

    /// Starts a compositor with `options` and a reader in a thread named `name`, and returns once the reader has
    /// reported the tool's frames (one with [`server::Options::stay`], two without). The returned closure gives the
    /// cursors the compositor recorded once every request sent so far has reached it; the compositor stops when the
    /// returned guard is dropped.
    fn reader_over_the_window(options: server::Options, name: &str) -> (Tablet, impl Fn() -> Vec<String>, StopServer) {
        let Ok((server_end, client_end)) = std::os::unix::net::UnixStream::pair() else { panic!("no socket pair") };
        let stop_server = Arc::new(AtomicBool::new(false));
        let cursors = server::Cursors::default();
        let thread = server::start_with(server_end, true, options, Arc::clone(&stop_server), server::Destroyed::default(), Arc::clone(&cursors));
        let compositor = StopServer(stop_server, Some(thread));
        let window = Arc::new(TestWindow::connect(client_end));
        let (frames, framed) = std::sync::mpsc::channel();
        let started = spawn_tablet(
            name,
            Arc::clone(&window),
            move |event| {
                if matches!(event, TabletEvent::Frame { .. }) {
                    let _ = frames.send(());
                }
            },
            || {},
        );
        let Ok(Some(tablet)) = started else { panic!("the reader did not start: {started:?}") };
        for _ in 0..if options.stay { 1 } else { 2 } {
            assert_eq!(framed.recv_timeout(Duration::from_secs(30)), Ok(()), "no frame within 30 s");
        }
        // The reader queued the proximity's cursor before it reported the frame; the roundtrip sends the connection's
        // queued requests and waits for the compositor to handle them.
        let seen = move || {
            window.roundtrip();
            cursors.lock().unwrap_or_else(PoisonError::into_inner).clone()
        };
        (tablet, seen, compositor)
    }

    /// Stops the test compositor's thread and waits for it when dropped, also when a test fails.
    struct StopServer(Arc<AtomicBool>, Option<std::thread::JoinHandle<()>>);

    impl Drop for StopServer {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
            if let Some(thread) = self.1.take() {
                let _ = thread.join();
            }
        }
    }

    /// An image shows on the tool's own surface where the compositor offers shared memory, also beside cursor shapes;
    /// its buffer is made once and is reused when the image comes back, and a new image gets a buffer of its own.
    #[test]
    fn an_image_cursor_shows_on_the_tools_surface() {
        let options = server::Options { cursor_shape: true, shm: true, buffers: true, stay: true, ..Default::default() };
        let (tablet, seen, _compositor) = reader_over_the_window(options, "test-tablet");
        assert_eq!(seen(), ["Default"]);
        let brush = image([255, 0, 0, 255]);
        tablet.set_cursor(Cursor::Image(brush.clone()));
        tablet.set_cursor(Cursor::Image(brush.clone()));
        assert_eq!(seen(), ["Default", "buffer 4x3", "image 4x3 at 1,2"], "one buffer, shown once");
        tablet.set_cursor(Cursor::Shape(Shape::Crosshair));
        tablet.set_cursor(Cursor::Image(brush));
        assert_eq!(seen()[3..], ["Crosshair", "image 4x3 at 1,2"], "the image comes back without a new buffer");
        let Ok(other) = CursorImage::from_rgba(&[0; 16], [2, 2], [0, 1]) else { panic!("a valid image") };
        tablet.set_cursor(Cursor::Image(other));
        assert_eq!(seen()[5..], ["buffer 2x2", "image 2x2 at 0,1"]);
        drop(tablet);
    }

    /// Without shared memory an image shows as the crosshair shape, so the pen still shows where it points.
    #[test]
    fn an_image_without_shared_memory_shows_the_crosshair_shape() {
        let (tablet, seen, _compositor) =
            reader_over_the_window(server::Options { cursor_shape: true, stay: true, ..Default::default() }, "test-tablet");
        tablet.set_cursor(Cursor::Image(image([0, 0, 0, 255])));
        assert_eq!(seen(), ["Default", "Crosshair"]);
        drop(tablet);
    }

    /// With neither cursor shapes nor shared memory, an image sets no cursor, as every other cursor does there.
    #[test]
    fn an_image_without_shapes_or_shared_memory_sets_no_cursor() {
        let (tablet, seen, _compositor) = reader_over_the_window(server::Options { stay: true, ..Default::default() }, "test-tablet");
        tablet.set_cursor(Cursor::Image(image([0, 0, 0, 255])));
        tablet.set_cursor(Cursor::Hidden);
        assert_eq!(seen(), Vec::<String>::new());
        drop(tablet);
    }

    /// No buffer is made for an image while no tool is over the window.
    #[test]
    fn an_image_makes_no_buffer_while_no_tool_is_over_the_window() {
        let options = server::Options { cursor_shape: true, shm: true, buffers: true, ..Default::default() };
        let (tablet, seen, _compositor) = reader_over_the_window(options, "test-tablet");
        tablet.set_cursor(Cursor::Image(image([0, 255, 0, 255])));
        assert_eq!(seen(), ["Default"], "the tool left after its first frame");
        drop(tablet);
    }

    /// Without cursor shapes the image and the crosshair bitmap take turns on the tool's surface.
    #[test]
    fn the_crosshair_bitmap_comes_back_after_an_image() {
        let (tablet, seen, _compositor) = reader_over_the_window(server::Options { shm: true, stay: true, ..Default::default() }, "test-tablet");
        tablet.set_cursor(Cursor::Image(image([0, 0, 255, 128])));
        tablet.set_cursor(Cursor::Shape(Shape::Text));
        tablet.set_cursor(Cursor::Hidden);
        assert_eq!(seen(), ["crosshair", "image 4x3 at 1,2", "crosshair", "hidden"]);
        drop(tablet);
    }

    /// Where only images can show (the crosshair's memory could not be made), every other cursor hides the tool's
    /// cursor, so an image shown before does not stay over the window.
    #[test]
    fn without_a_crosshair_no_image_stays_after_it_is_replaced() {
        let (tablet, seen, _compositor) = reader_over_the_window(server::Options { shm: true, stay: true, ..Default::default() }, NO_CROSSHAIR);
        tablet.set_cursor(Cursor::Image(image([0, 0, 255, 255])));
        tablet.set_cursor(Cursor::Shape(Shape::Text));
        tablet.set_cursor(Cursor::Image(image([0, 0, 255, 255])));
        tablet.set_cursor(Cursor::Hidden);
        assert_eq!(seen(), ["hidden", "image 4x3 at 1,2", "hidden", "image 4x3 at 1,2", "hidden"]);
        drop(tablet);
    }

    /// The bitmap is premultiplied ARGB8888 (bytes B, G, R, A); invalid sizes and hotspots are refused.
    #[test]
    fn a_cursor_image_is_premultiplied_and_checked() {
        let rgba = [200, 100, 50, 128, 1, 2, 3, 255, 9, 9, 9, 0];
        let Ok(image) = CursorImage::from_rgba(&rgba, [3, 1], [2, 0]) else { panic!("a valid image") };
        assert_eq!(&*image.pixels, [25, 50, 100, 128, 3, 2, 1, 255, 0, 0, 0, 0]);
        assert_eq!((image.size(), image.hotspot()), ([3, 1], [2, 0]));
        for (len, size, hotspot) in [
            (0, [0, 1], [0, 0]),
            (0, [1, 0], [0, 0]),
            (4 * 2049, [2049, 1], [0, 0]),
            (4 * 2049, [1, 2049], [0, 0]),
            (4 * 3, [2, 2], [0, 0]),
            (4 * 5, [2, 2], [0, 0]),
            (4 * 4, [2, 2], [2, 0]),
            (4 * 4, [2, 2], [0, 2]),
        ] {
            let made = CursorImage::from_rgba(&vec![0; len], size, hotspot);
            assert!(made.is_err(), "{size:?} at {hotspot:?} from {len} bytes");
        }
        assert!(CursorImage::from_rgba(&vec![0; 4 * 2048], [2048, 1], [2047, 0]).is_ok(), "the largest side");
    }

    /// The probe asks the compositor the app's connection will use, and does not answer for an inherited socket it
    /// cannot open.
    #[test]
    fn the_probe_follows_the_apps_connection() {
        let os = |s: &str| Some(OsString::from(s));
        assert_eq!(probe_target(os("3"), None, None), ProbeTarget::Unknown, "a socket-only session");
        assert_eq!(probe_target(os("3"), os("wayland-0"), os("/run/user/1")), ProbeTarget::Unknown, "the socket comes first");
        assert_eq!(probe_target(None, os("wayland-0"), os("/run/user/1")), ProbeTarget::Socket(PathBuf::from("/run/user/1/wayland-0")));
        assert_eq!(probe_target(None, os("/tmp/w"), None), ProbeTarget::Socket(PathBuf::from("/tmp/w")));
        assert_eq!(probe_target(None, os("wayland-0"), os("relative")), ProbeTarget::Nothing);
        assert_eq!(probe_target(None, None, os("/run/user/1")), ProbeTarget::Nothing);
        assert_eq!(probe_target(os(""), os(""), os("/run/user/1")), ProbeTarget::Nothing, "empty variables count as unset");
        assert_eq!(probe_target(os(""), os("wayland-0"), os("/run/user/1")), ProbeTarget::Socket(PathBuf::from("/run/user/1/wayland-0")));
    }

    /// A seat that goes away while its pen touches the tablet ends the pen's tool, so the app lets go of the press.
    #[test]
    fn a_removed_seat_ends_its_tools() {
        let Ok((server_end, client_end)) = std::os::unix::net::UnixStream::pair() else { panic!("no socket pair") };
        let stop_server = Arc::new(AtomicBool::new(false));
        let destroyed = server::Destroyed::default();
        let options = server::Options { remove_seat: true, ..Default::default() };
        let compositor = server::start_with(server_end, true, options, Arc::clone(&stop_server), Arc::clone(&destroyed), server::Cursors::default());
        let window = Arc::new(TestWindow::connect(client_end));
        let (events, received) = std::sync::mpsc::channel();
        let started = spawn_tablet(
            "test-tablet",
            Arc::clone(&window),
            move |event| {
                let _ = events.send(event);
            },
            || {},
        );
        let Ok(Some(tablet)) = started else { panic!("the reader did not start: {started:?}") };
        let mut got = Vec::new();
        while !matches!(got.last(), Some(TabletEvent::Removed { .. })) {
            match received.recv_timeout(Duration::from_secs(30)) {
                Ok(event) => got.push(event),
                Err(e) => panic!("no removal after {got:?}: {e}"),
            }
        }
        let Some(&TabletEvent::Type { tool, .. }) = got.first() else { panic!("{got:?}") };
        assert!(got.contains(&TabletEvent::Down { tool }), "{got:?}");
        assert_eq!(got.last(), Some(&TabletEvent::Removed { tool }));
        drop(tablet);
        window.roundtrip();
        let destroyed = destroyed.lock().unwrap_or_else(PoisonError::into_inner).clone();
        assert_eq!(destroyed.iter().filter(|d| **d == "zwp_tablet_tool_v2").count(), 1, "{destroyed:?}");
        stop_server.store(true, Ordering::SeqCst);
        let _ = compositor.join();
    }

    #[test]
    fn the_probe_sees_whether_the_compositor_offers_the_tablet_protocol() {
        for tablet in [true, false] {
            let Ok((server_end, client_end)) = std::os::unix::net::UnixStream::pair() else { panic!("no socket pair") };
            let stop_server = Arc::new(AtomicBool::new(false));
            let compositor = server::start(server_end, tablet, Arc::clone(&stop_server), server::Destroyed::default());
            let Ok(connection) = Connection::from_socket(client_end) else { panic!("no connection") };
            assert_eq!(offers_tablet(&connection), tablet);
            stop_server.store(true, Ordering::SeqCst);
            let _ = compositor.join();
        }
    }

    #[test]
    fn a_panic_in_the_callback_stops_the_reader_through_its_shutdown() {
        let Ok((server_end, client_end)) = std::os::unix::net::UnixStream::pair() else { panic!("no socket pair") };
        let stop_server = Arc::new(AtomicBool::new(false));
        let destroyed = server::Destroyed::default();
        let compositor = server::start(server_end, true, Arc::clone(&stop_server), Arc::clone(&destroyed));
        let window = Arc::new(TestWindow::connect(client_end));
        let (closed, closed_received) = std::sync::mpsc::channel();
        let started = spawn_tablet(
            "test-tablet",
            Arc::clone(&window),
            |event| panic!("the app's callback failed on {event:?}"),
            move || {
                let _ = closed.send(());
            },
        );
        let Ok(Some(tablet)) = started else { panic!("the reader did not start: {started:?}") };
        assert_eq!(closed_received.recv(), Ok(()), "the reader ends and on_closed runs");
        assert_eq!(Arc::strong_count(&window), 1, "the ended reader no longer holds the window");
        drop(tablet);
        window.roundtrip();
        assert!(destroyed.lock().unwrap_or_else(PoisonError::into_inner).contains(&"zwp_tablet_seat_v2"), "the shutdown ran");
        stop_server.store(true, Ordering::SeqCst);
        let _ = compositor.join();
    }

    #[test]
    fn a_reader_stops_when_dropped_even_if_its_wake_up_never_reaches_the_compositor() {
        let Ok((server_end, client_end)) = std::os::unix::net::UnixStream::pair() else { panic!("no socket pair") };
        let stop_server = Arc::new(AtomicBool::new(false));
        let compositor = server::start(server_end, true, Arc::clone(&stop_server), server::Destroyed::default());
        let window = Arc::new(TestWindow::connect(client_end));
        let (events, received) = std::sync::mpsc::channel();
        let thread_name = "test-tablet-unwoken";
        let started = spawn_tablet(
            thread_name,
            Arc::clone(&window),
            // Each event carries the reader's wait count at the time it was handled.
            {
                let closed = CountClose(thread_name);
                move |event| {
                    let _ = &closed;
                    let _ = events.send((event, waits(thread_name)));
                }
            },
            || {},
        );
        let Ok(Some(tablet)) = started else { panic!("the reader did not start: {started:?}") };
        // The compositor has sent everything it will send, so the reader is waiting on the socket.
        let mut frames = 0;
        let mut seen = 0;
        let deadline = Instant::now() + Duration::from_secs(30);
        while frames < 2 {
            match received.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                Ok((TabletEvent::Frame { .. }, count)) => {
                    frames += 1;
                    seen = count;
                }
                Ok(_) => {}
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => panic!("no second frame within 30 s"),
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => panic!("the reader stopped early"),
            }
        }
        // The reader starts a new wait on the socket after the last frame.
        assert!(wait_for_more_waits(thread_name, seen), "the reader stopped before it started a wait of its own on the socket");
        // No wake-up is sent, as when the drop's flush finds the socket full.
        *tablet.wake.lock().unwrap_or_else(PoisonError::into_inner) = None;
        let (dropped, dropped_received) = std::sync::mpsc::channel();
        let dropper = std::thread::spawn(move || {
            drop(tablet);
            let _ = dropped.send(());
        });
        assert_eq!(dropped_received.recv_timeout(std::time::Duration::from_secs(30)), Ok(()), "the drop waits on the reader forever");
        let _ = dropper.join();
        stop_server.store(true, Ordering::SeqCst);
        let _ = compositor.join();
    }

    #[test]
    fn a_reader_dropped_right_after_starting_destroys_what_the_compositor_announced() {
        let Ok((server_end, client_end)) = std::os::unix::net::UnixStream::pair() else { panic!("no socket pair") };
        let stop_server = Arc::new(AtomicBool::new(false));
        let destroyed = server::Destroyed::default();
        let compositor = server::start(server_end, true, Arc::clone(&stop_server), Arc::clone(&destroyed));
        let window = Arc::new(TestWindow::connect(client_end));
        let started = spawn_tablet("test-tablet", Arc::clone(&window), |_| {}, || {});
        let Ok(Some(tablet)) = started else { panic!("the reader did not start: {started:?}") };
        drop(tablet);
        window.roundtrip();
        let mut destroyed = destroyed.lock().unwrap_or_else(PoisonError::into_inner).clone();
        destroyed.sort_unstable();
        let expected = [
            "zwp_tablet_manager_v2",
            "zwp_tablet_pad_group_v2",
            "zwp_tablet_pad_ring_v2",
            "zwp_tablet_pad_strip_v2",
            "zwp_tablet_pad_v2",
            "zwp_tablet_seat_v2",
            "zwp_tablet_tool_v2",
            "zwp_tablet_v2",
        ];
        assert_eq!(destroyed, expected);
        stop_server.store(true, Ordering::SeqCst);
        let _ = compositor.join();
    }

    #[test]
    fn a_compositor_without_the_tablet_protocol_is_refused() {
        let Ok((server_end, client_end)) = std::os::unix::net::UnixStream::pair() else { panic!("no socket pair") };
        let stop_server = Arc::new(AtomicBool::new(false));
        let compositor = server::start(server_end, false, Arc::clone(&stop_server), server::Destroyed::default());
        let window = Arc::new(TestWindow::connect(client_end));
        let started = spawn_tablet("test-tablet", Arc::clone(&window), |_| {}, || {});
        assert!(matches!(&started, Err(reason) if reason.contains("zwp_tablet_manager_v2")), "{started:?}");
        assert_eq!(Arc::strong_count(&window), 1, "a refused reader keeps no window");
        stop_server.store(true, Ordering::SeqCst);
        let _ = compositor.join();
    }

    #[test]
    fn a_thread_name_with_a_nul_byte_is_an_error() {
        let Ok((server_end, client_end)) = std::os::unix::net::UnixStream::pair() else { panic!("no socket pair") };
        let stop_server = Arc::new(AtomicBool::new(false));
        let compositor = server::start(server_end, true, Arc::clone(&stop_server), server::Destroyed::default());
        let window = Arc::new(TestWindow::connect(client_end));
        let started = spawn_tablet("test-tablet\0nul", Arc::clone(&window), |_| {}, || {});
        assert!(matches!(&started, Err(reason) if reason.contains("NUL")), "{started:?}");
        assert_eq!(Arc::strong_count(&window), 1, "a refused reader keeps no window");
        stop_server.store(true, Ordering::SeqCst);
        let _ = compositor.join();
    }
}
