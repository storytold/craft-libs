//! One pen for an egui app on every desktop platform (feature `egui`): starts the reader that fits the window and
//! hands its samples to the app each frame from `eframe::App::raw_input_hook`.
//!
//! - **X11 and Xwayland:** the XInput2 reader ([`crate::spawn_pen`]).
//! - **Native Wayland** (feature `wayland` as well): the tablet v2 pointer reader ([`crate::spawn_wayland_pointer`]).
//!   The compositor then stops moving the pointer with the pen, so its moves and presses become the window's pointer
//!   input here, and the pen shows the cursor the UI last asked for: at a display scale of 1 its cursor image when the
//!   UI set one (`egui::Context::set_cursor_image`), else its cursor icon. The compositor stops moving the pointer
//!   with the pen for every surface of the reader's connection, but only the main window's surface gets those
//!   actions: over the app's other viewports and the window's client-side decorations (the title bar the windowing
//!   library draws) the pen gives no pointer input at all.
//! - **macOS:** the AppKit event monitor (`crate::macos::Monitor`).
//! - **Browsers** (wasm32): the page's pointer events ([`crate::web`]), started with `Tablet::start_web`. eframe's
//!   egui events carry no pressure there.
//! - **Windows:** the pointer hooks (`crate::windows_ink::Monitor`) read each Windows Ink pen message's samples
//!   (pressure, tilt, rotation, eraser end, every coalesced frame) and add the barrel button and the eraser end, read
//!   through [`crate::windows_ink::take_barrel`] and [`crate::windows_ink::take_pen_end`]. While
//!   [`Options::frame_force`] is on, the touches winit makes from the pen are dropped from the frame's input
//!   (egui-winit has already made them pointer events): their force gives every coalesced frame the newest pressure
//!   and none to a pen in contact that reports no pressure, so the force apps read is this crate's [`pen_force`], as
//!   on the other platforms, and egui does not take the pen for a touch screen. With [`Options::wintab`] (feature `wintab`), a WinTab context reads tablets
//!   whose driver has Windows Ink off; the samples then come from it, and the pen's position from the cursor the
//!   driver moves, with the context's own packets in place of the moves Windows merged during a stroke (in the main
//!   window only).
//!
//! Each sample goes to [`Options::sink`] when the app has its own pen state, and, unless [`Options::frame_force`] is
//! off, the main window's frame gets the pen's pressure, read with [`pen_force`]. A press and release between two
//! frames (a light tap) still gives the next frame its pressure. It is not an `egui::Event::Touch`, as a Windows Ink
//! pen's pressure is: egui counts every touch device it sees as a touch screen for the rest of the session, which
//! turns on drag-to-scroll and turns off drag-to-select text. A canvas reads both: the frame's touch force, then
//! [`pen_force`].
//!
//! Adapted from PhotoCraft's `apps/photocraft/src/tablet.rs` (storytold/photocraft#21806 at `13cf97f`, MIT OR
//! Apache-2.0); handing the pressure to the frame follows TextureCraft's (storytold/texturecraft#1015 by Alexander
//! Kirilov).

use std::sync::{Arc, Mutex, PoisonError};

use raw_window_handle::{HasDisplayHandle, HasWindowHandle};

use crate::{Reading, Sample};

/// Where samples go besides the frame's input: `None` when another pointer is in use or the pen left.
pub type Sink = Arc<dyn Fn(Option<Sample>) + Send + Sync>;

/// Receives numeric input and its producer evidence atomically, including pen departure.
pub type ReadingSink = Arc<dyn Fn(Option<Reading>) + Send + Sync>;

/// How [`Tablet::start`] reads the pen.
#[non_exhaustive]
#[derive(Clone)]
pub struct Options {
    /// Names the reader threads (`<name>-tablet-…`) and the WinTab context.
    pub name: String,
    /// Give each frame of the main window the pen's pressure, for [`pen_force`]. On by default.
    pub frame_force: bool,
    /// Read the pen through WinTab instead of Windows Ink (Windows only, feature `wintab`; without the feature the
    /// request is logged and Windows Ink reads the pen). Off by default.
    pub wintab: bool,
    /// Called with every sample the pen reader reports, so it should return quickly. On X11 it runs on the reader's
    /// own thread and on the UI thread (a lift from `raw_input_hook`), possibly at the same time; on the other
    /// platforms, on the UI thread. It hears nothing under Windows Ink without WinTab: that reader reports no
    /// sample (winit gives the pen's pressure as a touch force), so [`Tablet::sample`] stays `None` there as well.
    pub sink: Option<Sink>,
    /// Optional provenance-aware counterpart to [`Options::sink`]. Legacy producers remain unknown.
    pub reading_sink: Option<ReadingSink>,
}

impl Options {
    pub fn new(name: impl Into<String>) -> Self {
        Self { name: name.into(), frame_force: true, wintab: false, sink: None, reading_sink: None }
    }

    #[must_use]
    pub fn frame_force(mut self, on: bool) -> Self {
        self.frame_force = on;
        self
    }

    #[must_use]
    pub fn wintab(mut self, on: bool) -> Self {
        self.wintab = on;
        self
    }

    /// Receive the sample and its rotation evidence from the same producer update.
    #[must_use]
    pub fn reading_sink(mut self, sink: impl Fn(Option<Reading>) + Send + Sync + 'static) -> Self {
        self.reading_sink = Some(Arc::new(sink));
        self
    }

    #[must_use]
    pub fn sink(mut self, sink: impl Fn(Option<Sample>) + Send + Sync + 'static) -> Self {
        self.sink = Some(Arc::new(sink));
        self
    }
}

/// The pen as the readers last reported it.
#[derive(Default)]
struct Pen {
    now: Option<Sample>,
    rotation_available: Option<bool>,
    /// The last pressure above 0 since a frame last took one, so a tap between two frames is not lost.
    contact: Option<f32>,
}

#[derive(Default)]
struct Feed {
    pen: Mutex<Pen>,
    sink: Option<Sink>,
    reading_sink: Option<ReadingSink>,
}

impl Feed {
    #[cfg(any(all(target_os = "linux", feature = "wayland"), test))]
    fn set(&self, sample: Option<Sample>) {
        self.set_reading(sample.map(Reading::from));
    }

    // No reader calls it in a browser or on another platform.
    #[cfg(any(target_os = "linux", target_os = "macos", windows, test))]
    fn set_reading(&self, reading: Option<Reading>) {
        {
            let mut pen = self.pen.lock().unwrap_or_else(PoisonError::into_inner);
            Self::store_reading(&mut pen, reading);
        }
        self.hear_reading(reading);
    }

    fn store_reading(pen: &mut Pen, reading: Option<Reading>) {
        pen.now = reading.map(|reading| reading.sample);
        pen.rotation_available = reading.and_then(|reading| reading.rotation_available);
        if let Some(p) = pen.now.map(|s| s.pressure).filter(|p| p.is_finite() && *p > 0.0) {
            pen.contact = Some(p);
        }
    }

    fn hear_reading(&self, reading: Option<Reading>) {
        if let Some(sink) = &self.sink {
            sink(reading.map(|reading| reading.sample));
        }
        if let Some(sink) = &self.reading_sink {
            sink(reading);
        }
    }

    fn reading(&self) -> Option<Reading> {
        let pen = self.pen.lock().unwrap_or_else(PoisonError::into_inner);
        pen.now.map(|sample| Reading::new(sample, pen.rotation_available))
    }

    /// The frame's pen pressure: the pen's while it touches, else that of a contact since the last frame, once.
    fn take_force(&self) -> Option<f32> {
        let mut pen = self.pen.lock().unwrap_or_else(PoisonError::into_inner);
        let contact = pen.contact.take();
        match pen.now {
            Some(s) if s.pressure.is_finite() && s.pressure > 0.0 => Some(s.pressure),
            _ => contact,
        }
        .map(|p| p.clamp(0.0, 1.0))
    }

    /// The tip left the surface: the pen hovers from now on, and the sink hears it. Readers that report no
    /// zero-pressure sample at a lift (an AppKit mouse-up, a pressureless tool's button) would otherwise leave the
    /// last contact's pressure in place.
    fn lift(&self) {
        // One lock section for the read and the write, so a newer sample stored meanwhile is not replaced.
        let lifted = {
            let mut pen = self.pen.lock().unwrap_or_else(PoisonError::into_inner);
            let lifted = pen.now.filter(|s| s.pressure != 0.0).map(|s| Reading::new(Sample { pressure: 0.0, ..s }, pen.rotation_available));
            if lifted.is_some() {
                Self::store_reading(&mut pen, lifted);
            }
            lifted
        };
        if lifted.is_some() {
            self.hear_reading(lifted);
        }
    }

    /// Another pointer took over: the pen's sample ends, and so does a contact no frame has taken yet, so the mouse's
    /// frame gets no pen pressure.
    #[cfg(any(all(target_os = "linux", feature = "wayland"), test))]
    fn mouse(&self) {
        self.pen.lock().unwrap_or_else(PoisonError::into_inner).contact = None;
        self.set(None);
    }

    fn now(&self) -> Option<Sample> {
        self.pen.lock().unwrap_or_else(PoisonError::into_inner).now
    }
}

/// The pressure [`pen_force`] reads, kept in the context's temporary data (keyed by this private type).
#[derive(Clone, Copy, Default)]
struct PenForce(Option<f32>);

/// The pen's pressure (0..=1) for this frame of the main window: while the pen touches, or once for a tap between two
/// frames. `None` for a mouse, a hovering pen, another viewport, or an app without a [`Tablet`]. A Windows Ink pen's
/// pressure comes as the frame's touch force instead, so a canvas reads that first.
pub fn pen_force(ctx: &egui::Context) -> Option<f32> {
    if ctx.viewport_id() != egui::ViewportId::ROOT {
        return None;
    }
    ctx.data(|d| d.get_temp::<PenForce>(egui::Id::NULL)).and_then(|f| f.0)
}

/// Sets what [`pen_force`] reads until the next call: [`Tablet::raw_input_hook`] calls it each frame of the main
/// window. For an app's own pen source, and for tests. A value that is not finite reads as `None`; others are
/// clamped to 0..=1.
pub fn set_pen_force(ctx: &egui::Context, force: Option<f32>) {
    let force = force.filter(|f| f.is_finite()).map(|f| f.clamp(0.0, 1.0));
    ctx.data_mut(|d| d.insert_temp(egui::Id::NULL, PenForce(force)));
}

/// The pen of an egui app's main window. Keep it until the event loop returns; dropping it stops the readers that
/// can be stopped (the X11 reader thread runs until its connection closes, but stops calling the sink and waking
/// the UI). Start one per app: on Windows the pointer hooks are one per thread, so a second `Tablet` there reads no pen; drop the old one before starting another.
///
/// On macOS, Windows and wasm32 it stays on the thread that made it: the readers it holds are not `Send` or `Sync`
/// (on wasm32, the page's listeners).
pub struct Tablet {
    feed: Arc<Feed>,
    ctx: egui::Context,
    frame_force: bool,
    #[cfg(target_os = "macos")]
    _monitor: Option<crate::macos::Monitor>,
    #[cfg(windows)]
    _ink: Option<crate::windows_ink::Monitor>,
    /// The Windows Ink pen's pointer id at the last frame.
    #[cfg(windows)]
    pen_id: Option<u32>,
    #[cfg(all(windows, feature = "wintab"))]
    wintab: bool,
    /// A button went down with the WinTab pen here and is still down.
    #[cfg(all(windows, feature = "wintab"))]
    wintab_stroke: bool,
    /// Where the WinTab stroke under way is in the pen's places.
    #[cfg(all(windows, feature = "wintab"))]
    wintab_progress: PenStroke,
    #[cfg(all(target_os = "linux", feature = "wayland"))]
    wayland: Option<wayland::Input>,
    #[cfg(target_arch = "wasm32")]
    page: Option<crate::web::CanvasReader>,
}

impl Tablet {
    /// Starts the pen reader for `window`, the app's main window (`cc.winit_window().cloned()`), on the main thread
    /// once the window exists (from eframe's app creation). Without a window (headless) nothing starts. A reader that
    /// cannot start logs why; the pen then works as a mouse.
    pub fn start<W>(ctx: &egui::Context, window: Option<Arc<W>>, options: Options) -> Self
    where
        W: HasWindowHandle + HasDisplayHandle + Send + Sync + 'static,
    {
        let mut tablet = Self::idle(ctx, &options);
        let Some(window) = window else { return tablet };
        tablet.start_platform(ctx, window, &options);
        tablet
    }

    /// Starts the browser pen reader on `canvas`, the page's egui canvas (the one handed to eframe's
    /// `WebRunner::start`). With [`Options::frame_force`] on (the default), each frame then gets the pressure of a pen
    /// pressed on the canvas: the latest of its pointer events, for every frame until it lifts, and the frame of its
    /// release gets it once more. A frame that belongs to another pointer's event on the canvas, and a pen in the
    /// air, get `None`. With `frame_force` off no frame gets a pressure, and the sink hears nothing in either case, so
    /// the reader then has no output. Only a press that starts on the canvas counts; its moves, release and cancel are
    /// read on the canvas's document. If the page refuses the listeners it logs why; the pen then works as a mouse.
    /// The listeners last as long as this tablet.
    #[cfg(target_arch = "wasm32")]
    pub fn start_web(ctx: &egui::Context, canvas: &web_sys::HtmlCanvasElement, options: Options) -> Self {
        let mut tablet = Self::idle(ctx, &options);
        match crate::web::CanvasReader::install(canvas) {
            Ok(reader) => tablet.page = Some(reader),
            Err(e) => log::error!("couldn't listen for pen pressure: {e:?}"),
        }
        tablet
    }

    fn idle(ctx: &egui::Context, options: &Options) -> Self {
        Self {
            feed: Arc::new(Feed { pen: Mutex::default(), sink: options.sink.clone(), reading_sink: options.reading_sink.clone() }),
            ctx: ctx.clone(),
            frame_force: options.frame_force,
            #[cfg(target_os = "macos")]
            _monitor: None,
            #[cfg(windows)]
            _ink: None,
            #[cfg(windows)]
            pen_id: None,
            #[cfg(all(windows, feature = "wintab"))]
            wintab: false,
            #[cfg(all(windows, feature = "wintab"))]
            wintab_stroke: false,
            #[cfg(all(windows, feature = "wintab"))]
            wintab_progress: PenStroke::default(),
            #[cfg(all(target_os = "linux", feature = "wayland"))]
            wayland: None,
            #[cfg(target_arch = "wasm32")]
            page: None,
        }
    }

    #[cfg(target_os = "linux")]
    fn start_platform<W>(&mut self, ctx: &egui::Context, window: Arc<W>, options: &Options)
    where
        W: HasWindowHandle + HasDisplayHandle + Send + Sync + 'static,
    {
        use raw_window_handle::RawDisplayHandle;
        let display = window.display_handle().map(|d| d.as_raw());
        match display {
            Ok(RawDisplayHandle::Xlib(_) | RawDisplayHandle::Xcb(_)) => {
                // The closure holds the feed weakly, so it stops hearing the pen once the `Tablet` is dropped.
                let feed = Arc::downgrade(&self.feed);
                let ctx = ctx.clone();
                let started = crate::spawn_readings(
                    &format!("{}-tablet-x11", options.name),
                    move |sample| {
                        // The reader hears every pointer on the desktop: a mouse again after a mouse changes nothing.
                        let Some(feed) = feed.upgrade() else { return };
                        if sample.is_none() && feed.now().is_none() {
                            return;
                        }
                        feed.set_reading(sample);
                        // The reader hears the pen over every window on the desktop. The main window needs a frame only
                        // while the pointer is over it (winit wakes it for the pen's motion there; this is for a
                        // pressure change). Whichever viewport's pass is running on the UI thread, the main window's
                        // input is the one asked.
                        if ctx.input_for(egui::ViewportId::ROOT, |i| i.pointer.has_pointer()) {
                            ctx.request_repaint_of(egui::ViewportId::ROOT);
                        }
                    },
                    || log::info!("tablet: the XInput2 reader's X connection closed"),
                );
                match started {
                    Ok(()) => log::info!("tablet: XInput2 reader started"),
                    Err(e) => log::warn!("tablet: {e}"),
                }
            }
            #[cfg(feature = "wayland")]
            Ok(RawDisplayHandle::Wayland(_)) => self.wayland = wayland::Input::start(ctx, window, &options.name),
            // A native Wayland window without the `wayland` feature, or no window system: the pen works as a mouse.
            other => log::info!("tablet: no pen reader for this window ({other:?})"),
        }
    }

    #[cfg(target_os = "macos")]
    fn start_platform<W>(&mut self, ctx: &egui::Context, _window: Arc<W>, _options: &Options)
    where
        W: HasWindowHandle + HasDisplayHandle + Send + Sync + 'static,
    {
        let feed = self.feed.clone();
        let ctx = ctx.clone();
        self._monitor = crate::macos::Monitor::install_readings(move |sample| {
            feed.set_reading(sample);
            ctx.request_repaint();
        })
        .map_err(|e| log::warn!("tablet: {e}"))
        .ok();
    }

    #[cfg(windows)]
    fn start_platform<W>(&mut self, ctx: &egui::Context, window: Arc<W>, options: &Options)
    where
        W: HasWindowHandle + HasDisplayHandle + Send + Sync + 'static,
    {
        // WinTab's messages reach it only through the Ink hooks (`windows_ink::posted`), so it needs them. While it
        // reads the pen, the Ink samples stay out of the feed: the driver's mouse messages would end each of its own.
        let wintab_on = std::rc::Rc::new(std::cell::Cell::new(false));
        let feed = self.feed.clone();
        let wake = ctx.clone();
        let skip = wintab_on.clone();
        let installed = crate::windows_ink::Monitor::install_readings(move |sample| {
            if !skip.get() {
                feed.set_reading(sample);
                wake.request_repaint();
            }
        });
        match installed {
            Ok(monitor) => {
                if !monitor.tracks_leave() {
                    log::warn!(
                        "tablet: the WH_CALLWNDPROC hook did not install, so the pen leaving the window, and WinTab's driver closing its context, may be missed"
                    );
                }
                self._ink = Some(monitor);
            }
            Err(e) => log::warn!("tablet: {e}"),
        }
        #[cfg(feature = "wintab")]
        if options.wintab && self._ink.is_none() {
            log::warn!("tablet: WinTab needs the Windows Ink hooks, which did not install; the pen works as a mouse");
        } else if options.wintab {
            use raw_window_handle::RawWindowHandle;
            let Ok(RawWindowHandle::Win32(handle)) = window.window_handle().map(|w| w.as_raw()) else {
                log::warn!("tablet: WinTab needs a Win32 window");
                return;
            };
            let ctx = ctx.clone();
            let wintab_options = crate::wintab::Options::new(options.name.clone(), Box::new(move || ctx.request_repaint()));
            match crate::wintab::install(handle.hwnd.get(), wintab_options) {
                Ok(()) if crate::wintab::is_open() => {
                    log::info!("tablet: WinTab reader active (system context)");
                    self.wintab = true;
                    wintab_on.set(true);
                }
                Ok(()) => {
                    log::info!("tablet: WinTab reader started; its context opens once the driver allows it");
                    self.wintab = true;
                }
                Err(e) => log::warn!("tablet: WinTab: {e}"),
            }
        }
        #[cfg(not(feature = "wintab"))]
        {
            if options.wintab {
                log::warn!("tablet: WinTab was asked for, but craft-tablet was built without its `wintab` feature; Windows Ink reads the pen");
            }
            let _ = (window, wintab_on);
        }
    }

    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    fn start_platform<W>(&mut self, _ctx: &egui::Context, _window: Arc<W>, _options: &Options) {}

    /// Adds the pen to the main window's input; call it first thing from `eframe::App::raw_input_hook`.
    pub fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        // The pen goes to the main window's frames only. The macOS monitor and the Windows hooks see the whole app,
        // so a pen over another viewport still sets the sample, which the main window's next frame then reads.
        if raw.viewport_id != egui::ViewportId::ROOT {
            return;
        }
        #[cfg(all(target_os = "linux", feature = "wayland"))]
        if let Some(wayland) = &mut self.wayland {
            wayland.add_to(ctx, raw, &self.feed);
        }
        #[cfg(all(windows, feature = "wintab"))]
        if self.wintab {
            let feed = self.feed.clone();
            // The pen is this frame's when it is here now, was at some time since the last frame (a quick stroke's pen
            // can be gone by now), or made the stroke under way.
            let pen = std::cell::Cell::new(self.wintab_stroke || feed.now().is_some());
            crate::wintab::poll_readings(raw.focused, &|reading| {
                pen.set(pen.get() || reading.is_some());
                feed.set_reading(reading);
            });
            // Always taken, so a mouse's moves do not wait for the pen's next frame.
            let mut path = crate::wintab::take_path();
            if !pen.get() {
                path.places.clear();
            }
            let ppp = ctx.zoom_factor() * raw.viewport().native_pixels_per_point.unwrap_or(1.0);
            let mut held = ctx.input(|i| BUTTONS.map(|b| i.pointer.button_down(b)));
            let rest = add_places(path, &mut raw.events, ppp, &mut held, &mut self.wintab_progress);
            self.wintab_stroke = held.contains(&true) && pen.get();
            if !self.wintab_stroke {
                self.wintab_progress = PenStroke::default();
            }
            // Places after the frame's last move belong to the stroke's next one; a hover's are not kept, but the touches
            // of a press still to come are.
            if self.wintab_stroke {
                crate::wintab::keep_places(rest);
            } else if pen.get() {
                crate::wintab::keep_places(crate::pen_path::pressing(&rest).to_vec());
            }
            if let Some(retry) = crate::wintab::retry_in() {
                ctx.request_repaint_after(retry);
            }
        }
        // A browser pen's pressure goes to the frame as the page reported it, a real 0 included (a pressure-sensitive
        // pen tapering off while pressed).
        #[cfg(target_arch = "wasm32")]
        if let Some(page) = &mut self.page {
            web_frame(ctx, self.frame_force, || page.frame());
            return;
        }
        if self.frame_force {
            #[cfg(windows)]
            {
                // A pen that left during the frame has no id any more; its touches carry the one it had.
                let pen = crate::windows_ink::pen_pointer_id();
                drop_pen_touches(raw, pen.or(self.pen_id));
                self.pen_id = pen;
            }
            set_pen_force(ctx, self.feed.take_force());
        }
        // After this frame took the contact's pressure: a primary release ends the contact.
        if lifts(raw) {
            self.feed.lift();
        }
    }

    /// The pen's current sample and matching producer evidence, read under one lock.
    pub fn reading(&self) -> Option<Reading> {
        self.feed.reading()
    }

    /// The pen's last sample: `None` for a mouse, or once the pen left. For the frame's pressure, read [`pen_force`].
    pub fn sample(&self) -> Option<Sample> {
        self.feed.now()
    }

    /// Whether [`Tablet::start`] started the native Wayland reader (feature `wayland`) for the window. It stays true
    /// after the reader stops. While the reader runs, the pen gives pointer input over the main window's surface
    /// only, so a host that needs the pen over its other viewports embeds them (`egui::Context::set_embed_viewports`)
    /// when this is true. False on other platforms and window systems, and when the reader did not start.
    pub fn wayland_reader_started(&self) -> bool {
        #[cfg(all(target_os = "linux", feature = "wayland"))]
        {
            self.wayland.is_some()
        }
        #[cfg(not(all(target_os = "linux", feature = "wayland")))]
        {
            false
        }
    }
}

impl Drop for Tablet {
    fn drop(&mut self) {
        // The last frame's pressure must not outlive the readers that set it.
        if self.frame_force {
            set_pen_force(&self.ctx, None);
        }
        #[cfg(all(windows, feature = "wintab"))]
        if self.wintab {
            crate::wintab::uninstall();
        }
    }
}

/// Gives a browser pen's frame its pressure: what `frame` returns, as the page reported it, while `frame_force` is on.
/// With it off, the frame is left as it is and `frame` is not asked.
#[cfg(any(target_arch = "wasm32", test))]
fn web_frame(ctx: &egui::Context, frame_force: bool, frame: impl FnOnce() -> Option<f32>) {
    if frame_force {
        set_pen_force(ctx, frame());
    }
}

/// Whether the frame ends with the primary button released: its last primary event is a release.
fn lifts(raw: &egui::RawInput) -> bool {
    raw.events.iter().rev().find_map(|e| match e {
        egui::Event::PointerButton { button: egui::PointerButton::Primary, pressed, .. } => Some(*pressed),
        _ => None,
    }) == Some(false)
}

/// The pointer buttons, in the order [`add_places`] keeps whether each is held.
#[cfg(any(all(windows, feature = "wintab"), test))]
const BUTTONS: [egui::PointerButton; 5] = [
    egui::PointerButton::Primary,
    egui::PointerButton::Secondary,
    egui::PointerButton::Middle,
    egui::PointerButton::Extra1,
    egui::PointerButton::Extra2,
];

/// Puts the pen's places in place of the merged moves of a stroke in `events`: a move the window got, whose place the
/// pen reported, becomes the pen's places up to that one, each a move of its own, finer than a pixel.
///
/// Only a stroke needs them: a move with no button held stays as it is, so the pen's readings, which an app spreads
/// over the frame's moves, are not spent on a hover. So does a move found in neither (a mouse, or a driver that maps
/// the pen to the screen another way than its context says); the places waiting then go, as a later move would draw
/// them after it, a step back.
///
/// `path.origin` is the client origin of the last move before this frame, for a button with no move before it. `held`
/// is which of [`BUTTONS`] were held before `events`, and after them on return. `stroke` is how far the stroke under
/// way has come, and carries over to the next frame. Returns the places not used yet.
#[cfg(any(all(windows, feature = "wintab"), test))]
fn add_places(
    path: crate::pen_path::Taken,
    events: &mut Vec<egui::Event>,
    ppp: f32,
    held: &mut [bool; BUTTONS.len()],
    stroke: &mut PenStroke,
) -> Vec<crate::pen_path::Place> {
    use crate::pen_path::{Phase, SAME_PLACE, first_touch, nearest, this_stroke};
    let crate::pen_path::Taken { moves, mut places, mut origin, remapped } = path;
    // The pen's last place was in the old mapping.
    if remapped {
        stroke.last = None;
    }
    let mut moves = moves.as_slice();
    let mut out = Vec::with_capacity(events.len());
    let screen = |pos: egui::Pos2, origin: (i32, i32)| (f64::from(pos.x * ppp) + f64::from(origin.0), f64::from(pos.y * ppp) + f64::from(origin.1));
    let client_pos = |at: (f64, f64), origin: (i32, i32)| {
        egui::pos2(((at.0 - f64::from(origin.0)) / f64::from(ppp)) as f32, ((at.1 - f64::from(origin.1)) / f64::from(ppp)) as f32)
    };
    let client = |at: (f64, f64), origin: (i32, i32)| egui::Event::PointerMoved(client_pos(at, origin));
    for event in events.drain(..) {
        let down = held.contains(&true);
        match event {
            egui::Event::PointerButton { pos, button, pressed, modifiers } => {
                let mut pos = pos;
                if let Some(origin) = origin {
                    let at = screen(pos, origin);
                    // A press that starts a stroke is where the pen first touched there, not a later visit or its lift.
                    // A button during a stroke is in that stroke, not a later one that came back to the same place.
                    let found = if pressed && !down {
                        first_touch(&places, at).or_else(|| nearest(&places, at))
                    } else if down {
                        nearest(&places[..this_stroke(&places, stroke.phase)], at)
                    } else {
                        nearest(&places, at)
                    };
                    if let Some(nr) = found {
                        let used: Vec<_> = places.drain(..=nr).collect();
                        // A stroke under way draws the pen's places up to the button; before a stroke's press they are
                        // a hover, passed over.
                        if down {
                            out.extend(used.iter().filter(|p| p.contact).map(|p| client(p.at, origin)));
                            stroke.phase = stroke.phase.after(&used);
                        }
                        // The button is where the pen is, finer than the cursor's pixel, so the stroke does not end or
                        // start with a step back to it.
                        if let Some(place) = used.last() {
                            pos = client_pos(place.at, origin);
                            stroke.last = Some(place.at);
                            // A stroke starts touching or over a hover, whatever the pen did before it.
                            if !down {
                                stroke.phase = Phase::Hover.after(std::slice::from_ref(place));
                            }
                        }
                    } else if let Some(place) = stroke.last.filter(|p| (p.0 - at.0).hypot(p.1 - at.1) <= SAME_PLACE) {
                        // The button comes after the move that drew the pen's place: it stays there.
                        pos = client_pos(place, origin);
                    } else if pressed && !down {
                        // A press found nowhere starts a stroke that the places up to the pen's last lift are not part of.
                        if let Some(lift) = places.iter().rposition(|p| !p.contact) {
                            places.drain(..=lift);
                        }
                    }
                } else if pressed
                    && !down
                    && let Some(lift) = places.iter().rposition(|p| !p.contact)
                {
                    places.drain(..=lift);
                }
                if let Some(nr) = BUTTONS.iter().position(|b| *b == button) {
                    held[nr] = pressed;
                }
                if !held.contains(&true) {
                    *stroke = PenStroke::default();
                }
                out.push(egui::Event::PointerButton { pos, button, pressed, modifiers });
                continue;
            }
            egui::Event::PointerMoved(pos) => {
                let at = |m: &crate::pen_path::Move| (pos.x * ppp - m.to.0 as f32).abs() < 0.5 && (pos.y * ppp - m.to.1 as f32).abs() < 0.5;
                // Moves the window library made no event of are passed over, unless none of them is this one's.
                if let Some(nr) = moves.iter().position(at) {
                    let here = moves[nr].origin;
                    moves = &moves[nr + 1..];
                    origin = Some(here);
                    // With no button held, a move is a hover: it can only pass the hover before a stroke's first touch,
                    // which the stroke's press is to find. A stroke's move is in that stroke.
                    let reach = if down { this_stroke(&places, stroke.phase) } else { places.iter().position(|p| p.contact).unwrap_or(places.len()) };
                    if let Some(nr) = nearest(&places[..reach], screen(pos, here)) {
                        let used: Vec<_> = places.drain(..=nr).collect();
                        if down && let Some((place, before)) = used.split_last() {
                            out.extend(before.iter().filter(|p| p.contact).map(|p| client(p.at, here)));
                            // The pen's own place stands for the move, a lifting pen's too.
                            out.push(client(place.at, here));
                            stroke.phase = stroke.phase.after(&used);
                            stroke.last = Some(place.at);
                            continue;
                        }
                    } else if down {
                        // The pen is not where the window's move is: the stroke's places waiting would be drawn after it.
                        stroke.drop_places(&mut places);
                    }
                } else if down {
                    // A move the window got no message for: the stroke's places waiting would be drawn after it too.
                    stroke.drop_places(&mut places);
                }
            }
            _ => {}
        }
        out.push(event);
    }
    *events = out;
    places
}

/// How far a WinTab stroke has come, from frame to frame, for [`add_places`].
#[cfg(any(all(windows, feature = "wintab"), test))]
#[derive(Clone, Copy, Debug, Default)]
struct PenStroke {
    phase: crate::pen_path::Phase,
    /// The screen place of the pen's last place the stroke drew, for a button after its move.
    last: Option<(f64, f64)>,
}

#[cfg(any(all(windows, feature = "wintab"), test))]
impl PenStroke {
    /// Drops the stroke's places waiting, which a later stroke's are not.
    fn drop_places(&mut self, places: &mut Vec<crate::pen_path::Place>) {
        let dropped: Vec<_> = places.drain(..crate::pen_path::this_stroke(places, self.phase)).collect();
        self.phase = self.phase.after(&dropped);
        self.last = None;
    }
}

/// Removes the touches winit made from the Windows Ink pen `pen` (a touch's id is its pointer id). egui-winit has
/// already turned them into pointer events, which stay; without the touches the frame's only pen force is
/// [`pen_force`], and egui does not count the pen as a touch screen.
#[cfg(any(windows, test))]
fn drop_pen_touches(raw: &mut egui::RawInput, pen: Option<u32>) {
    let Some(pen) = pen else { return };
    raw.events.retain(|e| !matches!(e, egui::Event::Touch { id, .. } if *id == egui::TouchId(u64::from(pen))));
}

#[cfg(any(all(target_os = "linux", feature = "wayland"), test))]
mod wayland {
    //! Native Wayland: the pen's pointer actions as the window's egui input, and the UI's cursor for the pen.

    use std::sync::{Arc, Mutex, PoisonError};

    use super::Feed;
    use crate::Reading;
    #[cfg(test)]
    use crate::Sample;
    use crate::wayland::pointer::{Action, Button};

    #[cfg(all(target_os = "linux", feature = "wayland"))]
    pub(super) struct Input {
        reader: crate::WaylandPointer,
        last: Option<egui::Pos2>,
        /// The tool that holds the pointer, see [`one_tool`].
        active: Option<u32>,
        cursor: RootCursor,
        /// The UI's last cursor image and the pen's cursor made from it, see [`pen_cursor`].
        image: ImageCache,
        /// The buttons the pen's actions pressed and did not release yet.
        held: Vec<egui::PointerButton>,
        /// Set by the reader thread when it stops; the next frame then ends what the pen left pressed.
        closed: Arc<std::sync::atomic::AtomicBool>,
        ended: bool,
    }

    #[cfg(all(target_os = "linux", feature = "wayland"))]
    impl Input {
        pub(super) fn start<W>(ctx: &egui::Context, window: Arc<W>, name: &str) -> Option<Self>
        where
            W: raw_window_handle::HasWindowHandle + raw_window_handle::HasDisplayHandle + Send + Sync + 'static,
        {
            let wake = ctx.clone();
            let closed = Arc::new(std::sync::atomic::AtomicBool::new(false));
            let (on_close, close_ctx) = (closed.clone(), ctx.clone());
            let started = crate::spawn_wayland_pointer(
                &format!("{name}-tablet-wayland"),
                window,
                move || wake.request_repaint_of(egui::ViewportId::ROOT),
                move || {
                    log::info!("tablet: the Wayland tablet-v2 reader stopped");
                    on_close.store(true, std::sync::atomic::Ordering::Release);
                    close_ctx.request_repaint_of(egui::ViewportId::ROOT);
                },
            );
            let reader = started.map_err(|e| log::warn!("tablet: {e}")).ok()?;
            log::info!("tablet: Wayland tablet-v2 reader started");
            // Added after the app's own plugins, so it sees the cursor they settle on. egui keeps one plugin of a type,
            // so a second reader on the context shares the first one's.
            let cursor = ctx.with_plugin(|cursor: &mut RootCursor| cursor.clone()).unwrap_or_else(|| {
                let cursor = RootCursor::default();
                ctx.add_plugin(cursor.clone());
                cursor
            });
            Some(Self { reader, last: None, active: None, cursor, image: None, held: Vec::new(), closed, ended: false })
        }

        pub(super) fn add_to(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput, feed: &Feed) {
            let (icon, image) = self.cursor.get();
            let native = raw.viewport().native_pixels_per_point.unwrap_or(1.0);
            self.reader.set_cursor(pen_cursor(&mut self.image, icon, image, native));
            if self.ended {
                return;
            }
            // Read before the drain: the reader queues its last actions before it stops, so they are in this drain.
            let closed = self.closed.load(std::sync::atomic::Ordering::Acquire);
            let actions = one_tool_readings(self.reader.drain_readings(), &mut self.active);
            let start = raw.events.len();
            let modifiers = ctx.input(|i| i.modifiers);
            // The scale egui gives this frame (as its `begin_pass` computes it), not the last pass's.
            let ppp = ctx.zoom_factor() * raw.viewport().native_pixels_per_point.unwrap_or(1.0);
            add_readings(actions, raw, &mut self.last, ppp, modifiers, feed);
            track_held(&mut self.held, &raw.events[start..]);
            // The reader stopped: it sends no more releases, so end what its pen left pressed, after its last actions.
            if closed {
                self.ended = true;
                raw.events.extend(end_events(std::mem::take(&mut self.held), self.last.take(), modifiers));
                feed.set(None);
            }
        }
    }

    /// One pen at a time, as the window has one pointer: the tool that acts first holds it until it leaves, and other
    /// tools' actions meanwhile are dropped, so another tool's leave cannot take the position a held press releases at.
    #[cfg(test)]
    pub(super) fn one_tool(actions: Vec<(u32, Action)>, active: &mut Option<u32>) -> Vec<Action> {
        one_tool_readings(actions.into_iter().map(|(id, action)| (id, action.into())).collect(), active)
            .into_iter()
            .map(|reading| reading.action)
            .collect()
    }

    fn one_tool_readings(
        actions: Vec<(u32, crate::wayland::pointer::ReadingAction)>,
        active: &mut Option<u32>,
    ) -> Vec<crate::wayland::pointer::ReadingAction> {
        actions
            .into_iter()
            .filter_map(|(tool, action)| {
                if active.is_some_and(|a| a != tool) {
                    return None;
                }
                *active = (action.action != Action::Leave).then_some(tool);
                Some(action)
            })
            .collect()
    }

    /// Follows which buttons `events` leave pressed.
    pub(super) fn track_held(held: &mut Vec<egui::PointerButton>, events: &[egui::Event]) {
        for event in events {
            match *event {
                egui::Event::PointerButton { button, pressed: true, .. } if !held.contains(&button) => held.push(button),
                egui::Event::PointerButton { button, pressed: false, .. } => held.retain(|b| *b != button),
                egui::Event::PointerGone => held.clear(),
                _ => {}
            }
        }
    }

    /// The releases of `held` where the pen last was, then the pointer leaving.
    pub(super) fn end_events(held: Vec<egui::PointerButton>, last: Option<egui::Pos2>, modifiers: egui::Modifiers) -> Vec<egui::Event> {
        let releases =
            last.into_iter().flat_map(|pos| held.iter().map(move |&button| egui::Event::PointerButton { pos, button, pressed: false, modifiers }));
        releases.chain(std::iter::once(egui::Event::PointerGone)).collect()
    }

    /// The main window's cursor icon and cursor image at the end of its last pass. The input hook runs between frames,
    /// where egui has already reset its output, so it reads them from here.
    #[derive(Clone, Default)]
    pub(super) struct RootCursor(Arc<Mutex<(egui::CursorIcon, Option<egui::CustomCursorImage>)>>);

    impl RootCursor {
        pub(super) fn get(&self) -> (egui::CursorIcon, Option<egui::CustomCursorImage>) {
            self.0.lock().unwrap_or_else(PoisonError::into_inner).clone()
        }
    }

    impl egui::Plugin for RootCursor {
        fn debug_name(&self) -> &'static str {
            "craft_tablet.cursor"
        }

        fn on_end_pass(&mut self, ui: &mut egui::Ui) {
            if ui.ctx().viewport_id() == egui::ViewportId::ROOT {
                let cursor = ui.ctx().output(|o| (o.cursor_icon, o.cursor_image.clone()));
                *self.0.lock().unwrap_or_else(PoisonError::into_inner) = cursor;
            }
        }
    }

    /// The UI's last cursor image with the pen's image made from it, `None` where it could not be made.
    #[cfg(all(target_os = "linux", feature = "wayland"))]
    type ImageCache = Option<(egui::CustomCursorImage, Option<crate::WaylandCursorImage>)>;

    /// The pen's cursor for the UI's cursor: its image where it set one, as the window's own cursor shows it, else its
    /// icon. The pen's cursor surface takes one image pixel per logical pixel, so the image shows only at a native
    /// scale (`native_ppp`) of 1, the one scale at which the craft runtime hands a Wayland window an image; at other
    /// scales the pen shows the icon. The image is converted once for each new image (`cache`); one that cannot be shown
    /// (an invalid size or hotspot) is logged once and the pen shows the icon.
    #[cfg(all(target_os = "linux", feature = "wayland"))]
    pub(super) fn pen_cursor(
        cache: &mut ImageCache,
        icon: egui::CursorIcon,
        image: Option<egui::CustomCursorImage>,
        native_ppp: f32,
    ) -> crate::WaylandCursor {
        let Some(image) = image.filter(|_| native_ppp == 1.0) else { return cursor_for(icon) };
        if cache.as_ref().is_none_or(|(source, _)| *source != image) {
            let made = crate::WaylandCursorImage::from_rgba(&image.rgba, image.size, image.hotspot)
                .map_err(|e| log::warn!("tablet: the pen shows the cursor icon in place of the cursor image: {e}"))
                .ok();
            *cache = Some((image, made));
        }
        match cache {
            Some((_, Some(made))) => crate::WaylandCursor::Image(made.clone()),
            _ => cursor_for(icon),
        }
    }

    /// Adds the pen's actions to one frame's input. `before` is the modifiers of the last pass; the input's own events
    /// say what they are now.
    #[cfg(test)]
    pub(super) fn add_actions(
        actions: Vec<Action>,
        raw: &mut egui::RawInput,
        last: &mut Option<egui::Pos2>,
        ppp: f32,
        before: egui::Modifiers,
        feed: &Feed,
    ) {
        add_readings(actions.into_iter().map(Into::into).collect(), raw, last, ppp, before, feed);
    }

    fn add_readings(
        actions: Vec<crate::wayland::pointer::ReadingAction>,
        raw: &mut egui::RawInput,
        last: &mut Option<egui::Pos2>,
        ppp: f32,
        before: egui::Modifiers,
        feed: &Feed,
    ) {
        // The compositor moves no pointer for the pen, so pointer events already here are a mouse's: it must not paint
        // with the pen's reading or a contact no frame took yet.
        if raw.events.iter().any(|e| matches!(e, egui::Event::PointerMoved(_) | egui::Event::PointerButton { .. })) {
            feed.mouse();
        }
        let modifiers = raw
            .events
            .iter()
            .rev()
            .find_map(|e| match e {
                egui::Event::ModifiersChanged(modifiers) => Some(*modifiers),
                egui::Event::WindowFocused(false) => Some(egui::Modifiers::NONE),
                _ => None,
            })
            .unwrap_or(before);
        let native = raw.viewport().native_pixels_per_point.unwrap_or(1.0);
        for action in actions {
            if let Some(event) = event_reading(action, last, native, ppp, modifiers, &|reading| feed.set_reading(reading)) {
                raw.events.push(event);
            }
        }
    }

    /// One action as egui input, in points (surface-local logical pixels × the display scale ÷ egui's points scale).
    /// `last` is the pen's last position, where its presses happen; each move's sample goes to `sink` before the move.
    #[cfg(test)]
    pub(super) fn event(
        action: Action,
        last: &mut Option<egui::Pos2>,
        native_ppp: f32,
        ppp: f32,
        modifiers: egui::Modifiers,
        sink: &dyn Fn(Option<Sample>),
    ) -> Option<egui::Event> {
        event_reading(action.into(), last, native_ppp, ppp, modifiers, &|reading| sink(reading.map(|reading| reading.sample)))
    }

    fn event_reading(
        reading: crate::wayland::pointer::ReadingAction,
        last: &mut Option<egui::Pos2>,
        native_ppp: f32,
        ppp: f32,
        modifiers: egui::Modifiers,
        sink: &dyn Fn(Option<Reading>),
    ) -> Option<egui::Event> {
        let scale = if native_ppp.is_finite() && ppp.is_finite() && native_ppp > 0.0 && ppp > 0.0 { native_ppp / ppp } else { 1.0 };
        match reading.action {
            Action::Move { x, y, sample } => {
                let pos = egui::pos2(x as f32 * scale, y as f32 * scale);
                if !pos.x.is_finite() || !pos.y.is_finite() {
                    return None;
                }
                sink(Some(Reading::new(sample, reading.rotation_available)));
                *last = Some(pos);
                Some(egui::Event::PointerMoved(pos))
            }
            Action::Button { button, pressed } => {
                let button = match button {
                    Button::Primary => egui::PointerButton::Primary,
                    Button::Secondary => egui::PointerButton::Secondary,
                    Button::Middle => egui::PointerButton::Middle,
                };
                Some(egui::Event::PointerButton { pos: (*last)?, button, pressed, modifiers })
            }
            Action::Leave => {
                sink(None);
                *last = None;
                Some(egui::Event::PointerGone)
            }
        }
    }

    /// The pen's cursor for the UI's cursor icon (the compositor shows no window cursor for a pen).
    #[cfg(all(target_os = "linux", feature = "wayland"))]
    fn cursor_for(icon: egui::CursorIcon) -> crate::WaylandCursor {
        use crate::{CursorShape as S, WaylandCursor as Cursor};
        use egui::CursorIcon as I;
        Cursor::Shape(match icon {
            I::None => return Cursor::Hidden,
            I::Default => S::Default,
            I::ContextMenu => S::ContextMenu,
            I::Help => S::Help,
            I::PointingHand => S::Pointer,
            I::Progress => S::Progress,
            I::Wait => S::Wait,
            I::Cell => S::Cell,
            I::Crosshair => S::Crosshair,
            I::Text => S::Text,
            I::VerticalText => S::VerticalText,
            I::Alias => S::Alias,
            I::Copy => S::Copy,
            I::Move => S::Move,
            I::NoDrop => S::NoDrop,
            I::NotAllowed => S::NotAllowed,
            I::Grab => S::Grab,
            I::Grabbing => S::Grabbing,
            I::AllScroll => S::AllScroll,
            I::ResizeHorizontal => S::EwResize,
            I::ResizeNeSw => S::NeswResize,
            I::ResizeNwSe => S::NwseResize,
            I::ResizeVertical => S::NsResize,
            I::ResizeEast => S::EResize,
            I::ResizeSouthEast => S::SeResize,
            I::ResizeSouth => S::SResize,
            I::ResizeSouthWest => S::SwResize,
            I::ResizeWest => S::WResize,
            I::ResizeNorthWest => S::NwResize,
            I::ResizeNorth => S::NResize,
            I::ResizeNorthEast => S::NeResize,
            I::ResizeColumn => S::ColResize,
            I::ResizeRow => S::RowResize,
            I::ZoomIn => S::ZoomIn,
            I::ZoomOut => S::ZoomOut,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wayland::pointer::{Action, Button};

    fn pen(pressure: f32) -> Option<Sample> {
        Some(Sample { pressure, ..Default::default() })
    }

    struct NoWindow;

    impl HasWindowHandle for NoWindow {
        fn window_handle(&self) -> Result<raw_window_handle::WindowHandle<'_>, raw_window_handle::HandleError> {
            Err(raw_window_handle::HandleError::NotSupported)
        }
    }

    impl HasDisplayHandle for NoWindow {
        fn display_handle(&self) -> Result<raw_window_handle::DisplayHandle<'_>, raw_window_handle::HandleError> {
            Ok(raw_window_handle::DisplayHandle::web())
        }
    }

    /// The force one frame reads.
    fn frame(feed: &Feed) -> Option<f32> {
        let ctx = egui::Context::default();
        set_pen_force(&ctx, feed.take_force());
        pen_force(&ctx)
    }

    /// A browser pen's frames, as `raw_input_hook` gives them on wasm32 (through `web_frame`).
    #[test]
    fn a_browser_pens_frames_get_its_pressure_a_taper_to_zero_included() {
        use crate::web::{PenPressure, Phase};
        let ctx = egui::Context::default();
        let mut page = PenPressure::default();
        let mut frame = |events: &[(Phase, f32)]| {
            for (phase, p) in events {
                page.event("pen", *phase, *p);
            }
            web_frame(&ctx, true, || page.frame());
            pen_force(&ctx)
        };
        assert_eq!(frame(&[(Phase::Down, 0.6)]), Some(0.6));
        assert_eq!(frame(&[]), Some(0.6), "held still: the frame of a pen at rest is not a mouse's");
        assert_eq!(frame(&[(Phase::Move, 0.0)]), Some(0.0), "pressed as lightly as it senses: a hairline, not a mouse");
        assert_eq!(frame(&[]), Some(0.0), "and held there");
        assert_eq!(frame(&[(Phase::Move, 0.4)]), Some(0.4));
        assert_eq!(frame(&[(Phase::End, 0.0)]), Some(0.4), "a release in a frame of its own still ends the stroke at its pressure");
        assert_eq!(frame(&[]), None, "then the pen is up");
    }

    #[test]
    fn a_browser_frame_reads_the_pen_only_while_frame_force_is_on() {
        let ctx = egui::Context::default();
        set_pen_force(&ctx, Some(0.9));
        let mut asked = false;
        web_frame(&ctx, false, || {
            asked = true;
            Some(0.1)
        });
        assert!(!asked, "the pen is not read with frame_force off");
        assert_eq!(pen_force(&ctx), Some(0.9), "the frame is left as it was");
        web_frame(&ctx, true, || Some(0.2));
        assert_eq!(pen_force(&ctx), Some(0.2));
        web_frame(&ctx, true, || None);
        assert_eq!(pen_force(&ctx), None);
    }

    #[test]
    fn a_frame_gets_the_pens_pressure_while_it_touches_and_a_mouse_gets_none() {
        let feed = Feed::default();
        assert_eq!(frame(&feed), None, "no pen yet");
        feed.set(pen(0.3));
        feed.set(pen(0.6));
        let held = frame(&feed);
        assert!(held.is_some_and(|f| f > 0.3), "the latest pressure, not an earlier one: {held:?}");
        assert_eq!(frame(&feed), held, "and every frame while it is held");
        feed.set(pen(0.0));
        assert_eq!(frame(&feed), None, "a hovering pen has no force");
        feed.set(None);
        assert_eq!(frame(&feed), None, "a mouse has none");
    }

    #[test]
    fn a_tap_between_two_frames_reaches_the_next_one_once() {
        let feed = Feed::default();
        feed.set(pen(0.4));
        feed.set(pen(0.0));
        assert!(frame(&feed).is_some(), "the tap's pressure");
        assert_eq!(frame(&feed), None, "only once");
    }

    /// The pen's pressure reaches the frame without egui taking the pen for a touch screen, which would turn on
    /// drag-to-scroll and turn off drag-to-select text for the rest of the session.
    #[test]
    fn a_pens_contact_reaches_the_frame_and_makes_no_touch_screen() {
        let ctx = egui::Context::default();
        let mut tablet = Tablet::start(&ctx, None::<Arc<NoWindow>>, Options::new("test"));
        tablet.feed.set(pen(0.5));
        let mut raw = egui::RawInput { events: vec![egui::Event::PointerMoved(egui::pos2(30.0, 40.0))], ..Default::default() };
        tablet.raw_input_hook(&ctx, &mut raw);
        let mut seen = None;
        ctx.run_ui(raw, |ui| seen = pen_force(ui.ctx())).textures_delta.clear();
        assert!(seen.is_some_and(|f| f > 0.0), "{seen:?}");
        assert!(!ctx.input(|i| i.has_touch_screen()));
    }

    /// A lift that brings no zero-pressure sample (an AppKit mouse-up, a pressureless tool's button) still ends the
    /// contact: the release frame keeps its pressure, later frames of a still pen get none.
    #[test]
    fn a_release_without_a_zero_sample_ends_the_contact() {
        let feed = Feed::default();
        feed.set(pen(0.7));
        let release = egui::Event::PointerButton {
            pos: egui::pos2(3.0, 4.0),
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        };
        let raw = egui::RawInput { events: vec![release], ..Default::default() };
        assert!(frame(&feed).is_some(), "the release frame still has the contact's pressure");
        assert!(lifts(&raw));
        feed.lift();
        assert_eq!(frame(&feed), None, "a pen held still after the lift does not press");
        assert!(feed.now().is_some(), "it still hovers");
    }

    /// The sink hears a lift, and a frame that releases and presses again is no lift.
    #[test]
    fn a_lift_reaches_the_sink_and_a_press_after_a_release_is_none() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = seen.clone();
        let feed = Feed {
            pen: Mutex::default(),
            sink: Options::new("test").sink(move |s| log.lock().unwrap().push(s.map(|s| s.pressure))).sink,
            reading_sink: None,
        };
        feed.set(pen(0.7));
        feed.lift();
        assert_eq!(seen.lock().unwrap().last(), Some(&Some(0.0)), "the sink no longer holds the contact's pressure");
        let button = |pressed| egui::Event::PointerButton {
            pos: egui::pos2(3.0, 4.0),
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        assert!(!lifts(&egui::RawInput { events: vec![button(false), button(true)], ..Default::default() }));
        assert!(lifts(&egui::RawInput { events: vec![button(true), button(false)], ..Default::default() }));
    }

    /// A Wayland reader that stops ends what its pen left pressed, after its last actions.
    #[test]
    fn a_stopped_wayland_reader_releases_what_the_pen_held() {
        let at = egui::pos2(5.0, 6.0);
        let press = |button, pressed| egui::Event::PointerButton { pos: at, button, pressed, modifiers: egui::Modifiers::NONE };
        let mut held = Vec::new();
        wayland::track_held(
            &mut held,
            &[press(egui::PointerButton::Primary, true), press(egui::PointerButton::Secondary, true), press(egui::PointerButton::Secondary, false)],
        );
        assert_eq!(held, vec![egui::PointerButton::Primary]);
        let end = wayland::end_events(held, Some(at), egui::Modifiers::NONE);
        assert_eq!(end, vec![press(egui::PointerButton::Primary, false), egui::Event::PointerGone]);
        assert_eq!(wayland::end_events(Vec::new(), None, egui::Modifiers::NONE), vec![egui::Event::PointerGone]);
    }

    #[test]
    fn hostile_pressures_stay_in_range_or_are_dropped() {
        let feed = Feed::default();
        for p in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -1.0, 7.0] {
            feed.set(pen(p));
            assert!(frame(&feed).into_iter().all(|f| (0.0..=1.0).contains(&f)), "{p}");
        }
        let ctx = egui::Context::default();
        for f in [f32::NAN, f32::INFINITY, -1.0, 7.0] {
            set_pen_force(&ctx, Some(f));
            assert!(pen_force(&ctx).is_none_or(|f| (0.0..=1.0).contains(&f)), "{f}");
        }
    }

    /// Windows: winit's touches for the pen leave the frame, so its pen force is the reader's alone and egui sees no
    /// touch screen; a finger's touch and the pointer events stay.
    #[test]
    fn the_frames_pen_force_is_the_readers_alone() {
        let touch = |id: u64, force: f32| egui::Event::Touch {
            device_id: egui::TouchDeviceId(1),
            id: egui::TouchId(id),
            phase: egui::TouchPhase::Move,
            pos: egui::pos2(3.0, 4.0),
            force: Some(force),
        };
        let moved = egui::Event::PointerMoved(egui::pos2(3.0, 4.0));
        let mut raw = egui::RawInput { events: vec![touch(7, 0.9), moved.clone(), touch(9, 0.5)], ..Default::default() };
        drop_pen_touches(&mut raw, Some(7));
        assert_eq!(raw.events, [moved.clone(), touch(9, 0.5)], "the finger's touch and the pointer stay");

        let mut raw = egui::RawInput { events: vec![touch(7, 0.9), moved], ..Default::default() };
        drop_pen_touches(&mut raw, Some(7));
        let ctx = egui::Context::default();
        ctx.run_ui(raw, |_| {}).textures_delta.clear();
        assert!(!ctx.input(|i| i.has_touch_screen()), "the pen is not a touch screen");

        let mut raw = egui::RawInput { events: vec![touch(7, 0.9)], ..Default::default() };
        drop_pen_touches(&mut raw, None);
        assert_eq!(raw.events.len(), 1, "no pen in range keeps every touch");
    }

    #[test]
    fn options_call_the_sink_with_every_sample() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = seen.clone();
        let options = Options::new("test").sink(move |s| log.lock().unwrap().push(s.map(|s| s.pressure)));
        let feed = Feed { pen: Mutex::default(), sink: options.sink, reading_sink: None };
        feed.set(pen(0.2));
        feed.set(None);
        assert_eq!(*seen.lock().unwrap(), vec![Some(0.2), None]);
    }

    /// Wayland: the reader's actions become the window's pointer input in points, each move after its sample went to
    /// the sink; presses happen where the pen last was; leaving makes the next pointer a mouse.
    #[test]
    fn wayland_actions_become_pointer_input_with_their_samples() {
        let feed = Feed::default();
        let sink = |s: Option<Sample>| feed.set(s);
        let mut last = None;
        let mods = egui::Modifiers::SHIFT;
        let sample = Sample { pressure: 0.25, ..Default::default() };
        assert_eq!(
            wayland::event(Action::Button { button: Button::Primary, pressed: true }, &mut last, 1.0, 1.0, mods, &sink),
            None,
            "a press before any move"
        );
        // Display scale 1.5, egui zoomed to 2 pixels per point: logical (100, 40) is (75, 30) points.
        let e = wayland::event(Action::Move { x: 100.0, y: 40.0, sample }, &mut last, 1.5, 2.0, mods, &sink);
        assert_eq!(e, Some(egui::Event::PointerMoved(egui::pos2(75.0, 30.0))));
        assert_eq!(feed.now().map(|s| s.pressure), Some(0.25));
        let e = wayland::event(Action::Button { button: Button::Secondary, pressed: true }, &mut last, 1.5, 2.0, mods, &sink);
        assert_eq!(
            e,
            Some(egui::Event::PointerButton { pos: egui::pos2(75.0, 30.0), button: egui::PointerButton::Secondary, pressed: true, modifiers: mods })
        );
        let e = wayland::event(Action::Move { x: 3.0, y: 4.0, sample }, &mut last, f32::NAN, 0.0, mods, &sink);
        assert_eq!(e, Some(egui::Event::PointerMoved(egui::pos2(3.0, 4.0))), "hostile scales fall back to 1");
        assert_eq!(wayland::event(Action::Move { x: f64::INFINITY, y: 4.0, sample }, &mut last, 1.0, 1.0, mods, &sink), None);
        assert_eq!(wayland::event(Action::Leave, &mut last, 1.0, 1.0, mods, &sink), Some(egui::Event::PointerGone));
        assert_eq!(feed.now(), None, "after the pen leaves the pointer is a mouse");
        assert_eq!(last, None);
    }

    /// A frame's mouse input ends a hovering pen's sample, and the pen's presses take the modifiers that changed in
    /// this frame.
    #[test]
    fn wayland_input_follows_the_frames_mouse_and_modifiers() {
        let feed = Feed::default();
        let mut last = Some(egui::pos2(5.0, 5.0));
        feed.set(pen(0.5));
        let mut raw = egui::RawInput { events: vec![egui::Event::PointerMoved(egui::pos2(9.0, 9.0))], ..Default::default() };
        wayland::add_actions(Vec::new(), &mut raw, &mut last, 1.0, egui::Modifiers::NONE, &feed);
        assert_eq!(feed.now(), None, "the mouse is not the pen");
        assert_eq!(frame(&feed), None, "and its frame gets none of the pen's pressure");

        let mut raw = egui::RawInput { events: vec![egui::Event::ModifiersChanged(egui::Modifiers::SHIFT)], ..Default::default() };
        let press = Action::Button { button: Button::Primary, pressed: true };
        wayland::add_actions(vec![press], &mut raw, &mut last, 1.0, egui::Modifiers::NONE, &feed);
        assert!(matches!(raw.events.last(), Some(egui::Event::PointerButton { modifiers, .. }) if modifiers.shift), "{:?}", raw.events);
    }

    /// A second tool moving and leaving while the first holds its tip doesn't strand the first tool's release.
    #[test]
    fn another_tools_leave_does_not_strand_a_held_press() {
        let at = |x: f64| Action::Move { x, y: 1.0, sample: Sample::default() };
        let press = |pressed| Action::Button { button: Button::Primary, pressed };
        let mut active = None;
        let actions = wayland::one_tool(vec![(1, at(1.0)), (1, press(true)), (2, at(9.0)), (2, Action::Leave), (1, press(false))], &mut active);
        let feed = Feed::default();
        let mut raw = egui::RawInput::default();
        wayland::add_actions(actions, &mut raw, &mut None, 1.0, egui::Modifiers::NONE, &feed);
        let release = raw.events.iter().any(|e| matches!(e, egui::Event::PointerButton { pressed: false, .. }));
        assert!(release, "{:?}", raw.events);
        assert_eq!(active, Some(1));
    }

    /// A 2×2 cursor image with its hotspot at (1, 0).
    fn cursor_image(rgba: [u8; 4]) -> egui::CustomCursorImage {
        egui::CustomCursorImage { rgba: rgba.repeat(4).into(), size: [2, 2], hotspot: [1, 0] }
    }

    /// The pen's cursor is the one the UI showed in its last frame, read between frames: its icon, and its image while
    /// it sets one.
    #[test]
    fn the_cursor_outlasts_the_frame() {
        let ctx = egui::Context::default();
        let cursor = wayland::RootCursor::default();
        ctx.add_plugin(cursor.clone());
        let image = cursor_image([9, 9, 9, 255]);
        ctx.run_ui(egui::RawInput::default(), |ui| {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
            ui.ctx().set_cursor_image(Some(image.clone()));
        })
        .textures_delta
        .clear();
        assert_eq!(cursor.get(), (egui::CursorIcon::Crosshair, Some(image)));
        ctx.run_ui(egui::RawInput::default(), |ui| {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Text);
            ui.ctx().set_cursor_image(None);
        })
        .textures_delta
        .clear();
        assert_eq!(cursor.get(), (egui::CursorIcon::Text, None), "a cleared image leaves the icon");
    }

    /// The UI's cursor image becomes the pen's, and a new image replaces it; without one, with one that cannot be
    /// shown, or at a display scale other than 1, the pen shows the icon.
    #[cfg(all(target_os = "linux", feature = "wayland"))]
    #[test]
    fn the_pen_shows_the_uis_cursor_image() {
        use crate::{CursorShape, WaylandCursor};
        let mut cache = None;
        let red = cursor_image([255, 0, 0, 255]);
        let WaylandCursor::Image(first) = wayland::pen_cursor(&mut cache, egui::CursorIcon::Crosshair, Some(red.clone()), 1.0) else {
            panic!("an image cursor")
        };
        assert_eq!((first.size(), first.hotspot()), ([2, 2], [1, 0]));
        // The same image in a new `Arc`, as a new frame's output may hold it, gives the same cursor.
        let again = egui::CustomCursorImage { rgba: red.rgba.to_vec().into(), ..red.clone() };
        assert_eq!(wayland::pen_cursor(&mut cache, egui::CursorIcon::Crosshair, Some(again), 1.0), WaylandCursor::Image(first.clone()));
        let blue = wayland::pen_cursor(&mut cache, egui::CursorIcon::Crosshair, Some(cursor_image([0, 0, 255, 255])), 1.0);
        assert!(matches!(&blue, WaylandCursor::Image(image) if *image != first), "a new image: {blue:?}");
        let text = WaylandCursor::Shape(CursorShape::Text);
        assert_eq!(wayland::pen_cursor(&mut cache, egui::CursorIcon::Text, None, 1.0), text, "no image");
        let bad = egui::CustomCursorImage { hotspot: [2, 0], ..cursor_image([0; 4]) };
        assert_eq!(wayland::pen_cursor(&mut cache, egui::CursorIcon::Text, Some(bad), 1.0), text, "an image that cannot be shown");
        assert_eq!(wayland::pen_cursor(&mut cache, egui::CursorIcon::Text, Some(red), 2.0), text, "an image at display scale 2");
    }

    /// A tablet with no window starts no Wayland reader, so a host leaves its viewports as they are.
    #[test]
    fn a_tablet_without_a_window_has_no_wayland_reader() {
        let tablet = Tablet::start(&egui::Context::default(), None::<Arc<NoWindow>>, Options::new("test"));
        assert!(!tablet.wayland_reader_started());
    }
}

#[cfg(test)]
mod reading_tests {
    use super::*;

    #[test]
    fn feed_keeps_axis_evidence_with_the_sample_through_lift_and_mouse() {
        let heard = Arc::new(Mutex::new(Vec::new()));
        let values = heard.clone();
        let feed = Feed { reading_sink: Some(Arc::new(move |value| values.lock().unwrap().push(value))), ..Default::default() };
        let reading = Reading::new(Sample { pressure: 0.5, rotation: 0.0, ..Default::default() }, Some(true));
        feed.set_reading(Some(reading));
        assert_eq!(feed.reading(), Some(reading));
        feed.lift();
        let lifted = Reading::new(Sample { pressure: 0.0, ..reading.sample }, Some(true));
        assert_eq!(feed.reading(), Some(lifted));
        assert_eq!(feed.take_force(), Some(0.5));
        feed.mouse();
        assert_eq!(feed.reading(), None);
        assert_eq!(feed.take_force(), None);
        assert_eq!(*heard.lock().unwrap(), vec![Some(reading), Some(lifted), None]);
        feed.set(Some(reading.sample));
        assert_eq!(feed.reading(), Some(Reading::from(reading.sample)));
    }

    #[test]
    fn feed_never_pairs_one_updates_angle_with_anothers_evidence() {
        let feed = Arc::new(Feed::default());
        let writer = feed.clone();
        let task = std::thread::spawn(move || {
            for i in 0..10000 {
                let known = i % 2 == 0;
                writer.set_reading(Some(Reading::new(Sample { rotation: if known { 0.0 } else { 90.0 }, ..Default::default() }, Some(known))));
            }
        });
        for _ in 0..10000 {
            if let Some(reading) = feed.reading() {
                assert_eq!(reading.rotation_available, Some(reading.sample.rotation == 0.0));
            }
        }
        task.join().unwrap();
    }

    const PPP: f32 = 1.5;
    /// The window sits left of the primary display, so its screen positions are negative.
    const ORIGIN: (i32, i32) = (-900, 40);

    fn moved(x: f32, y: f32) -> egui::Event {
        egui::Event::PointerMoved(egui::pos2(x / PPP, y / PPP))
    }

    fn button(x: f32, y: f32, pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos: egui::pos2(x / PPP, y / PPP),
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        }
    }

    /// A place the pen reported at the client pixel (`x`, `y`).
    fn place(x: f64, y: f64, contact: bool) -> crate::pen_path::Place {
        crate::pen_path::Place { at: (x + f64::from(ORIGIN.0), y + f64::from(ORIGIN.1)), contact }
    }

    fn window_move(x: i32, y: i32) -> crate::pen_path::Move {
        crate::pen_path::Move { to: (x, y), origin: ORIGIN }
    }

    /// The events as client pixels to a tenth, with the buttons as `None`.
    fn client(events: &[egui::Event]) -> Vec<Option<(i32, i32)>> {
        let tenth = |v: f32| (v * PPP * 10.0).round() as i32;
        events
            .iter()
            .map(|e| match e {
                egui::Event::PointerMoved(p) => Some((tenth(p.x), tenth(p.y))),
                _ => None,
            })
            .collect()
    }

    /// [`add_places`] for one frame with only the primary button held or not before it; returns whether it is after.
    fn places_for(
        moves: &[crate::pen_path::Move],
        places: Vec<crate::pen_path::Place>,
        origin: Option<(i32, i32)>,
        events: &mut Vec<egui::Event>,
        down: bool,
    ) -> (bool, Vec<crate::pen_path::Place>) {
        let mut held = [down, false, false, false, false];
        let path = crate::pen_path::Taken { moves: moves.to_vec(), places, origin, remapped: false };
        let rest = add_places(path, events, PPP, &mut held, &mut PenStroke::default());
        (held.contains(&true), rest)
    }

    /// The buttons' places, as client pixels to a tenth.
    fn button_places(events: &[egui::Event]) -> Vec<(i32, i32)> {
        events
            .iter()
            .filter_map(|e| match e {
                egui::Event::PointerButton { pos, .. } => Some(((pos.x * PPP * 10.0).round() as i32, (pos.y * PPP * 10.0).round() as i32)),
                _ => None,
            })
            .collect()
    }

    /// A quick stroke in one frame: the pen comes in, draws and hovers away, and Windows gives the window three moves.
    #[test]
    fn the_pens_places_replace_a_strokes_merged_moves_and_not_the_hover_around_it() {
        let places = vec![
            place(20.0, 25.0, false),
            place(30.0, 30.0, false),
            place(30.2, 30.1, true),
            place(36.5, 33.0, true),
            place(45.3, 38.2, true),
            place(52.7, 41.4, true),
            place(61.2, 45.1, true),
            place(70.4, 50.3, true),
            place(80.6, 60.2, true),
            place(90.0, 80.0, false),
        ];
        // The window library made no event of the move to (45, 38).
        let moves = [window_move(30, 30), window_move(45, 38), window_move(61, 45), window_move(90, 80)];
        let mut events = vec![moved(30.0, 30.0), button(30.0, 30.0, true), moved(61.0, 45.0), button(81.0, 60.0, false), moved(90.0, 80.0)];
        let (down, rest) = places_for(&moves, places, None, &mut events, false);
        assert!(!down, "the button is up again");
        assert!(rest.is_empty(), "every place was used: {rest:?}");
        let stroke = [(365, 330), (453, 382), (527, 414), (612, 451), (704, 503), (806, 602)].map(Some);
        let expected: Vec<_> = [Some((300, 300)), None].into_iter().chain(stroke).chain([None, Some((900, 800))]).collect();
        assert_eq!(client(&events), expected);
        assert_eq!(button_places(&events), [(302, 301), (806, 602)], "the press and the release are at the pen's places");
    }

    /// A stroke under way: places after the frame's last move wait for the next frame, and a release with no move of
    /// its own still ends on the pen's last places.
    #[test]
    fn a_strokes_later_places_wait_for_its_next_move() {
        let places = vec![place(52.7, 41.4, true), place(61.2, 45.1, true), place(66.0, 48.0, true)];
        let mut events = vec![moved(61.0, 45.0)];
        let (down, rest) = places_for(&[window_move(61, 45)], places, None, &mut events, true);
        assert!(down);
        assert_eq!(client(&events), [Some((527, 414)), Some((612, 451))]);
        assert_eq!(rest, [place(66.0, 48.0, true)]);

        let mut events = vec![button(66.0, 48.0, false)];
        let (down, rest) = places_for(&[], rest, Some(ORIGIN), &mut events, true);
        assert!(!down && rest.is_empty());
        assert_eq!(client(&events), [Some((660, 480)), None]);
    }

    /// A mouse, or a driver that maps the pen to the screen another way than its context says: the window's moves
    /// stay as they are, and the pen's places before them are not drawn after them, a step back.
    #[test]
    fn moves_with_no_pen_place_near_stay_as_they_are() {
        let places = vec![place(40.0, 40.0, true), place(51.0, 45.0, true)];
        let mut events = vec![moved(61.0, 45.0), moved(70.0, 50.0)];
        let (down, rest) = places_for(&[window_move(61, 45)], places.clone(), Some(ORIGIN), &mut events, true);
        assert!(down);
        assert_eq!(client(&events), [Some((610, 450)), Some((700, 500))]);
        assert!(rest.is_empty(), "{rest:?}");

        // A hover's moves pass the places by.
        let mut events = vec![moved(61.0, 45.0)];
        let (down, rest) = places_for(&[window_move(61, 45)], places.clone(), Some(ORIGIN), &mut events, false);
        assert!(!down);
        assert_eq!(client(&events), [Some((610, 450))]);
        assert_eq!(rest, places);
    }

    /// Two strokes in one frame, the second's press found nowhere: the first's last places do not join them.
    #[test]
    fn a_press_found_nowhere_starts_clean() {
        let places =
            vec![place(30.0, 30.0, true), place(40.0, 30.0, true), place(50.0, 30.0, false), place(85.0, 80.0, true), place(89.6, 80.2, true)];
        let mut events = vec![button(30.0, 30.0, false), button(80.0, 80.0, true), moved(90.0, 80.0)];
        let (down, rest) = places_for(&[window_move(90, 80)], places, Some(ORIGIN), &mut events, true);
        assert!(down && rest.is_empty());
        // The release ends on the first stroke's own place; the places after it are not drawn, the second's are.
        assert_eq!(client(&events), [Some((300, 300)), None, None, Some((850, 800)), Some((896, 802))]);
    }

    /// A release after the move that drew the pen's place stays on that place, not the cursor's pixel a step back.
    #[test]
    fn a_release_after_its_move_stays_on_the_pens_place() {
        let places = vec![place(52.7, 41.4, true), place(61.2, 45.1, true)];
        let mut events = vec![moved(61.0, 45.0), button(61.0, 45.0, false)];
        let (down, rest) = places_for(&[window_move(61, 45)], places, None, &mut events, true);
        assert!(!down && rest.is_empty());
        assert_eq!(client(&events), [Some((527, 414)), Some((612, 451)), None]);
        assert_eq!(button_places(&events), [(612, 451)]);
    }

    /// A quick stroke that comes back to where it started and lifts there, within one frame: the press is the first
    /// touch, so the way out and back is drawn.
    #[test]
    fn a_press_starts_at_the_first_touch_not_a_later_lift() {
        let places =
            vec![place(25.0, 25.0, false), place(30.0, 30.0, true), place(36.0, 33.0, true), place(40.0, 35.0, true), place(30.0, 30.0, false)];
        let mut events = vec![button(30.0, 30.0, true), button(30.0, 30.0, false)];
        let (down, rest) = places_for(&[], places, Some(ORIGIN), &mut events, false);
        assert!(!down && rest.is_empty());
        assert_eq!(client(&events), [None, Some((360, 330)), Some((400, 350)), None]);
    }

    /// A hover move to where a quick stroke then starts and ends, in one frame: the hover does not use up the stroke.
    #[test]
    fn a_hover_before_a_quick_stroke_leaves_it_whole() {
        let places =
            vec![place(25.0, 25.0, false), place(30.0, 30.0, true), place(36.0, 33.0, true), place(40.0, 35.0, true), place(30.0, 30.0, false)];
        let mut events = vec![moved(30.0, 30.0), button(30.0, 30.0, true), button(30.0, 30.0, false)];
        let (down, rest) = places_for(&[window_move(30, 30)], places, None, &mut events, false);
        assert!(!down && rest.is_empty());
        assert_eq!(client(&events), [Some((300, 300)), None, Some((360, 330)), Some((400, 350)), None]);
    }

    /// Two quick strokes in one late frame, the second over the first one's start: each keeps its own places.
    #[test]
    fn two_strokes_in_one_frame_keep_their_own_places() {
        let places = vec![
            place(30.0, 30.0, true),
            place(40.0, 35.0, true),
            place(50.0, 40.0, true),
            place(50.0, 40.0, false),
            place(30.0, 30.0, true),
            place(40.0, 35.0, true),
            place(60.0, 45.0, true),
            place(60.0, 45.0, false),
        ];
        let mut events = vec![
            button(30.0, 30.0, true),
            moved(40.0, 35.0),
            button(50.0, 40.0, false),
            button(30.0, 30.0, true),
            moved(40.0, 35.0),
            button(60.0, 45.0, false),
        ];
        let moves = [window_move(40, 35), window_move(40, 35)];
        let (down, rest) = places_for(&moves, places, Some(ORIGIN), &mut events, false);
        assert!(!down && rest.is_empty());
        assert_eq!(client(&events), [None, Some((400, 350)), Some((500, 400)), None, None, Some((400, 350)), Some((600, 450)), None]);
        assert_eq!(button_places(&events), [(300, 300), (500, 400), (300, 300), (600, 450)]);
    }

    /// Two strokes in one late frame where the first one's move reaches its lift before its release: the release
    /// stays in the first stroke.
    #[test]
    fn a_release_after_its_strokes_lift_leaves_the_next_stroke_whole() {
        let places = vec![
            place(30.0, 30.0, true),
            place(40.0, 35.0, true),
            place(40.0, 35.0, false),
            place(40.0, 35.0, true),
            place(60.0, 45.0, true),
            place(40.0, 35.0, false),
        ];
        let mut events =
            vec![button(30.0, 30.0, true), moved(40.0, 35.0), button(40.0, 35.0, false), button(40.0, 35.0, true), button(40.0, 35.0, false)];
        let (down, rest) = places_for(&[window_move(40, 35)], places, Some(ORIGIN), &mut events, false);
        assert!(!down && rest.is_empty());
        assert_eq!(client(&events), [None, Some((400, 350)), Some((400, 350)), None, None, Some((600, 450)), None]);
    }

    /// A barrel button held while the pen hovers, then touches: the hover before the touch does not cut the stroke's
    /// places short.
    #[test]
    fn a_barrel_button_held_over_a_hover_keeps_the_touch_after_it() {
        let places = vec![place(35.0, 30.0, false), place(40.0, 30.0, true), place(50.0, 30.0, true), place(60.0, 30.0, true)];
        let mut events = vec![moved(40.0, 30.0), moved(60.0, 30.0)];
        let mut held = [false, true, false, false, false];
        let path = crate::pen_path::Taken { moves: vec![window_move(40, 30), window_move(60, 30)], places, origin: None, remapped: false };
        let rest = add_places(path, &mut events, PPP, &mut held, &mut Default::default());
        assert!(rest.is_empty());
        assert_eq!(client(&events), [Some((400, 300)), Some((500, 300)), Some((600, 300))]);
    }

    /// A press that found only the pen's hover, with its touches in the next frame: they are the stroke's.
    #[test]
    fn a_press_over_a_hover_keeps_the_touches_that_come_after_it() {
        let (mut held, mut stroke) = ([false; BUTTONS.len()], PenStroke::default());
        let path = crate::pen_path::Taken { places: vec![place(30.0, 30.0, false)], origin: Some(ORIGIN), ..Default::default() };
        add_places(path, &mut vec![button(30.0, 30.0, true)], PPP, &mut held, &mut stroke);
        let places = vec![place(31.0, 30.0, true), place(40.0, 35.0, true), place(50.0, 40.0, true)];
        let path = crate::pen_path::Taken { moves: vec![window_move(50, 40)], places, origin: Some(ORIGIN), remapped: false };
        let mut events = vec![moved(50.0, 40.0)];
        add_places(path, &mut events, PPP, &mut held, &mut stroke);
        assert_eq!(client(&events), [Some((310, 300)), Some((400, 350)), Some((500, 400))]);
    }

    /// A stroke's move with no pen place near drops that stroke's places, not those of the next stroke in the frame.
    #[test]
    fn a_strokes_unmatched_move_leaves_the_next_stroke_its_places() {
        let places = vec![
            place(30.0, 30.0, true),
            place(35.0, 32.0, true),
            place(36.0, 33.0, false),
            place(70.0, 70.0, true),
            place(75.0, 72.0, true),
            place(80.0, 75.0, true),
            place(85.0, 78.0, true),
            place(90.0, 80.0, false),
        ];
        let mut events =
            vec![moved(100.0, 100.0), button(100.0, 100.0, false), button(70.0, 70.0, true), moved(80.0, 75.0), button(90.0, 80.0, false)];
        let (down, rest) = places_for(&[window_move(100, 100), window_move(80, 75)], places, None, &mut events, true);
        assert!(!down && rest.is_empty());
        assert_eq!(client(&events), [Some((1000, 1000)), None, None, Some((750, 720)), Some((800, 750)), Some((850, 780)), None]);
    }

    /// The driver maps the pen another way during a stroke: the release is where the window says, not near the pen's
    /// last place in the old mapping.
    #[test]
    fn a_remap_during_a_stroke_forgets_the_pens_last_place() {
        let (mut held, mut stroke) = ([true, false, false, false, false], PenStroke::default());
        let places = vec![place(52.7, 41.4, true), place(61.2, 45.1, true)];
        let path = crate::pen_path::Taken { moves: vec![window_move(61, 45)], places, origin: None, remapped: false };
        add_places(path, &mut vec![moved(61.0, 45.0)], PPP, &mut held, &mut stroke);
        assert!(stroke.last.is_some(), "the stroke drew the pen's place");
        let mut events = vec![button(61.0, 45.0, false)];
        let path = crate::pen_path::Taken { origin: Some(ORIGIN), remapped: true, ..Default::default() };
        add_places(path, &mut events, PPP, &mut held, &mut stroke);
        assert_eq!(button_places(&events), [(610, 450)]);
    }

    /// A barrel button pressed and let go during a stroke does not end it.
    #[test]
    fn another_button_does_not_end_the_stroke() {
        let places = vec![place(52.7, 41.4, true), place(61.2, 45.1, true)];
        let other = |pressed| egui::Event::PointerButton {
            pos: egui::pos2(10.0 / PPP, 10.0 / PPP),
            button: egui::PointerButton::Secondary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let mut events = vec![other(true), other(false), moved(61.0, 45.0)];
        let (down, rest) = places_for(&[window_move(61, 45)], places, Some(ORIGIN), &mut events, true);
        assert!(down && rest.is_empty());
        assert_eq!(client(&events), [None, None, Some((527, 414)), Some((612, 451))]);
    }

    /// A stroke's move the window got no message for: the places waiting are not drawn after it.
    #[test]
    fn a_stroke_move_with_no_window_move_drops_the_waiting_places() {
        let places = vec![place(40.0, 40.0, true), place(45.0, 42.0, true)];
        let mut events = vec![moved(70.0, 50.0)];
        let (down, rest) = places_for(&[], places, Some(ORIGIN), &mut events, true);
        assert!(down);
        assert_eq!(client(&events), [Some((700, 500))]);
        assert!(rest.is_empty(), "{rest:?}");
    }
}
