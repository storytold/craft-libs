//! One pen for an egui app on every desktop platform (feature `egui`): starts the reader that fits the window and
//! hands its samples to the app each frame from `eframe::App::raw_input_hook`.
//!
//! - **X11 and Xwayland:** the XInput2 reader ([`crate::spawn_pen`]).
//! - **Native Wayland** (feature `wayland` as well): the tablet v2 pointer reader ([`crate::spawn_wayland_pointer`]).
//!   The compositor then stops moving the pointer with the pen, so its moves and presses become the window's pointer
//!   input here, and the pen shows the cursor the UI last asked for.
//! - **macOS:** the AppKit event monitor (`crate::macos::Monitor`).
//! - **Windows:** the pointer hooks (`crate::windows_ink::Monitor`) read each Windows Ink pen message's samples
//!   (pressure, tilt, rotation, eraser end, every coalesced frame) and add the barrel button and the eraser end, read
//!   through [`crate::windows_ink::take_barrel`] and [`crate::windows_ink::take_pen_end`]. winit's own touch force for
//!   the pen is dropped from the frame's input while [`Options::touch_force`] is on: it gives every coalesced frame
//!   the newest pressure and none to a pen in contact that reports no pressure, so the force apps read is this
//!   crate's, as on the other platforms. With [`Options::wintab`] (feature `wintab`), a WinTab context reads tablets
//!   whose driver has Windows Ink off; the samples then come from it.
//!
//! Each sample goes to [`Options::sink`] when the app has its own pen state, and, unless [`Options::touch_force`] is
//! off, into the frame's input as an `egui::Event::Touch` whose `force` is the pen's pressure: the event canvases
//! already read for a Windows Ink pen. The touch is a move of a touch egui never saw start, so egui's own touch and
//! gesture state ignore it. A press and release between two frames (a light tap) still gives that frame its pressure.
//!
//! Adapted from PhotoCraft's `apps/photocraft/src/tablet.rs` (storytold/photocraft#21806 at `13cf97f`, MIT OR
//! Apache-2.0); the touch-force injection follows TextureCraft's (storytold/texturecraft#1015 by Alexander Kirilov).

use std::sync::{Arc, Mutex, PoisonError};

use raw_window_handle::{HasDisplayHandle, HasWindowHandle};

use crate::Sample;

/// Where samples go besides the frame's input: `None` when another pointer is in use or the pen left.
pub type Sink = Arc<dyn Fn(Option<Sample>) + Send + Sync>;

/// How [`Tablet::start`] reads the pen.
#[non_exhaustive]
#[derive(Clone)]
pub struct Options {
    /// Names the reader threads (`<name>-tablet-…`) and the WinTab context.
    pub name: String,
    /// Put each frame's pen pressure into its input as a touch force. On by default.
    pub touch_force: bool,
    /// Read the pen through WinTab instead of Windows Ink (Windows, feature `wintab`). Off by default.
    pub wintab: bool,
    /// Called with every sample, from the reader's thread.
    pub sink: Option<Sink>,
}

impl Options {
    pub fn new(name: impl Into<String>) -> Self {
        Self { name: name.into(), touch_force: true, wintab: false, sink: None }
    }

    #[must_use]
    pub fn touch_force(mut self, on: bool) -> Self {
        self.touch_force = on;
        self
    }

    #[must_use]
    pub fn wintab(mut self, on: bool) -> Self {
        self.wintab = on;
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
    /// The last pressure above 0 since a frame last took one, so a tap between two frames is not lost.
    contact: Option<f32>,
}

#[derive(Default)]
struct Feed {
    pen: Mutex<Pen>,
    sink: Option<Sink>,
}

impl Feed {
    fn set(&self, sample: Option<Sample>) {
        {
            let mut pen = self.pen.lock().unwrap_or_else(PoisonError::into_inner);
            pen.now = sample;
            if let Some(p) = sample.map(|s| s.pressure).filter(|p| p.is_finite() && *p > 0.0) {
                pen.contact = Some(p);
            }
        }
        if let Some(sink) = &self.sink {
            sink(sample);
        }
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

    /// The tip left the surface: the pen hovers from now on. Readers that report no zero-pressure sample at a lift
    /// (an AppKit mouse-up, a pressureless tool's button) would otherwise leave the last contact's pressure in place.
    fn lift(&self) {
        if let Some(s) = &mut self.pen.lock().unwrap_or_else(PoisonError::into_inner).now {
            s.pressure = 0.0;
        }
    }

    fn now(&self) -> Option<Sample> {
        self.pen.lock().unwrap_or_else(PoisonError::into_inner).now
    }
}

/// A touch device id no real touchscreen reports, for the pen's touch.
const PEN_DEVICE: egui::TouchDeviceId = egui::TouchDeviceId(0x7065_6e5f_7461_626c);

/// The pen of an egui app's main window. Keep it until the event loop returns; dropping it stops the readers that
/// can be stopped (the X11 reader runs until its connection closes).
pub struct Tablet {
    feed: Arc<Feed>,
    touch_force: bool,
    #[cfg(target_os = "macos")]
    _monitor: Option<crate::macos::Monitor>,
    #[cfg(windows)]
    _ink: Option<crate::windows_ink::Monitor>,
    #[cfg(all(windows, feature = "wintab"))]
    wintab: bool,
    #[cfg(all(target_os = "linux", feature = "wayland"))]
    wayland: Option<wayland::Input>,
}

impl Tablet {
    /// Starts the pen reader for `window`, the app's main window (`cc.winit_window().cloned()`), on the main thread
    /// once the window exists (from eframe's app creation). Without a window (headless) nothing starts. A reader that
    /// cannot start logs why; the pen then works as a mouse.
    pub fn start<W>(ctx: &egui::Context, window: Option<Arc<W>>, options: Options) -> Self
    where
        W: HasWindowHandle + HasDisplayHandle + Send + Sync + 'static,
    {
        let feed = Arc::new(Feed { pen: Mutex::default(), sink: options.sink.clone() });
        let mut tablet = Self {
            feed,
            touch_force: options.touch_force,
            #[cfg(target_os = "macos")]
            _monitor: None,
            #[cfg(windows)]
            _ink: None,
            #[cfg(all(windows, feature = "wintab"))]
            wintab: false,
            #[cfg(all(target_os = "linux", feature = "wayland"))]
            wayland: None,
        };
        let Some(window) = window else { return tablet };
        tablet.start_platform(ctx, window, &options);
        tablet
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
                let feed = self.feed.clone();
                let ctx = ctx.clone();
                let started = crate::spawn_pen(
                    &format!("{}-tablet-x11", options.name),
                    move |sample| {
                        feed.set(sample);
                        ctx.request_repaint();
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
        self._monitor = crate::macos::Monitor::install(move |sample| {
            feed.set(sample);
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
        let installed = crate::windows_ink::Monitor::install_with(move |sample| {
            if !skip.get() {
                feed.set(sample);
                wake.request_repaint();
            }
        });
        match installed {
            Ok(monitor) => {
                if !monitor.tracks_leave() {
                    log::warn!("tablet: the WH_CALLWNDPROC hook did not install, so the pen leaving the window may be missed");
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
            match crate::wintab::install(handle.hwnd.get(), &options.name, Box::new(move || ctx.request_repaint())) {
                Ok(()) => {
                    log::info!("tablet: WinTab reader active (system context)");
                    self.wintab = true;
                    wintab_on.set(true);
                }
                Err(e) => log::warn!("tablet: WinTab: {e}"),
            }
        }
        #[cfg(not(feature = "wintab"))]
        let _ = (window, options, wintab_on);
    }

    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    fn start_platform<W>(&mut self, _ctx: &egui::Context, _window: Arc<W>, _options: &Options) {}

    /// Adds the pen to the main window's input; call it first thing from `eframe::App::raw_input_hook`.
    pub fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        // The readers follow the main window only.
        if raw.viewport_id != egui::ViewportId::ROOT {
            return;
        }
        #[cfg(all(target_os = "linux", feature = "wayland"))]
        if let Some(wayland) = &mut self.wayland {
            let feed = self.feed.clone();
            wayland.add_to(ctx, raw, &|sample| feed.set(sample));
        }
        #[cfg(all(windows, feature = "wintab"))]
        if self.wintab {
            let feed = self.feed.clone();
            crate::wintab::poll(raw.focused, &|sample| feed.set(sample));
        }
        if self.touch_force {
            #[cfg(windows)]
            drop_pen_force(raw, crate::windows_ink::pen_pointer_id());
            add_force(&self.feed, raw, ctx.input(|i| i.pointer.latest_pos()));
        }
        // After this frame took the contact's pressure: a primary release ends the contact.
        if lifts(raw) {
            self.feed.lift();
        }
    }

    /// The pen's last sample: `None` for a mouse, or once the pen left. For pressure alone, read the frame's touch force.
    pub fn sample(&self) -> Option<Sample> {
        self.feed.now()
    }
}

#[cfg(all(windows, feature = "wintab"))]
impl Drop for Tablet {
    fn drop(&mut self) {
        if self.wintab {
            crate::wintab::uninstall();
        }
    }
}

/// Whether the frame releases the primary button.
fn lifts(raw: &egui::RawInput) -> bool {
    raw.events.iter().any(|e| matches!(e, egui::Event::PointerButton { button: egui::PointerButton::Primary, pressed: false, .. }))
}

/// Puts the frame's pen pressure into `raw` as a touch force, where the pointer last moved.
fn add_force(feed: &Feed, raw: &mut egui::RawInput, last_pos: Option<egui::Pos2>) {
    let Some(force) = feed.take_force() else { return };
    let pos = raw
        .events
        .iter()
        .rev()
        .find_map(|e| if let egui::Event::PointerMoved(p) = e { Some(*p) } else { None })
        .or(last_pos)
        .unwrap_or(egui::Pos2::ZERO);
    raw.events.push(egui::Event::Touch { device_id: PEN_DEVICE, id: egui::TouchId(0), phase: egui::TouchPhase::Move, pos, force: Some(force) });
}

/// Takes the force off the touches winit made from the Windows Ink pen `pen` (a touch's id is its pointer id), so the
/// frame's only pen force is the one [`add_force`] adds.
#[cfg(any(windows, test))]
fn drop_pen_force(raw: &mut egui::RawInput, pen: Option<u32>) {
    let Some(pen) = pen else { return };
    for event in &mut raw.events {
        if let egui::Event::Touch { device_id, id, force, .. } = event
            && *device_id != PEN_DEVICE
            && *id == egui::TouchId(u64::from(pen))
        {
            *force = None;
        }
    }
}

#[cfg(any(all(target_os = "linux", feature = "wayland"), test))]
mod wayland {
    //! Native Wayland: the pen's pointer actions as the window's egui input, and the UI's cursor for the pen.

    use std::sync::{Arc, Mutex, PoisonError};

    use crate::Sample;
    use crate::wayland::pointer::{Action, Button};

    #[cfg(all(target_os = "linux", feature = "wayland"))]
    pub(super) struct Input {
        reader: crate::WaylandPointer,
        last: Option<egui::Pos2>,
        cursor: RootCursor,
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
                move || wake.request_repaint(),
                move || {
                    log::info!("tablet: the Wayland tablet-v2 reader stopped");
                    on_close.store(true, std::sync::atomic::Ordering::Release);
                    close_ctx.request_repaint();
                },
            );
            let reader = started.map_err(|e| log::warn!("tablet: {e}")).ok()?;
            log::info!("tablet: Wayland tablet-v2 reader started");
            // Added after the app's own plugins, so it sees the cursor they settle on.
            let cursor = RootCursor::default();
            ctx.add_plugin(cursor.clone());
            Some(Self { reader, last: None, cursor, held: Vec::new(), closed, ended: false })
        }

        pub(super) fn add_to(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput, sink: &dyn Fn(Option<Sample>)) {
            self.reader.set_cursor(cursor_for(self.cursor.icon()));
            // One pen at a time: the window has one pointer, so every tool's actions go to it in order.
            if self.ended {
                return;
            }
            let actions = self.reader.drain().into_iter().map(|(_, action)| action).collect();
            let start = raw.events.len();
            let modifiers = ctx.input(|i| i.modifiers);
            add_actions(actions, raw, &mut self.last, ctx.pixels_per_point(), modifiers, sink);
            track_held(&mut self.held, &raw.events[start..]);
            // The reader stopped: it sends no more releases, so end what its pen left pressed, after its last actions.
            if self.closed.load(std::sync::atomic::Ordering::Acquire) {
                self.ended = true;
                raw.events.extend(end_events(std::mem::take(&mut self.held), self.last.take(), modifiers));
                sink(None);
            }
        }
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

    /// The main window's cursor icon at the end of its last pass. The input hook runs between frames, where egui has
    /// already reset its output, so it reads the icon from here.
    #[derive(Clone, Default)]
    pub(super) struct RootCursor(Arc<Mutex<egui::CursorIcon>>);

    impl RootCursor {
        pub(super) fn icon(&self) -> egui::CursorIcon {
            *self.0.lock().unwrap_or_else(PoisonError::into_inner)
        }
    }

    impl egui::Plugin for RootCursor {
        fn debug_name(&self) -> &'static str {
            "craft_tablet.cursor"
        }

        fn on_end_pass(&mut self, ui: &mut egui::Ui) {
            if ui.ctx().viewport_id() == egui::ViewportId::ROOT {
                let icon = ui.ctx().output(|o| o.cursor_icon);
                *self.0.lock().unwrap_or_else(PoisonError::into_inner) = icon;
            }
        }
    }

    /// Adds the pen's actions to one frame's input. `before` is the modifiers of the last pass; the input's own events
    /// say what they are now.
    pub(super) fn add_actions(
        actions: Vec<Action>,
        raw: &mut egui::RawInput,
        last: &mut Option<egui::Pos2>,
        ppp: f32,
        before: egui::Modifiers,
        sink: &dyn Fn(Option<Sample>),
    ) {
        // The compositor moves no pointer for the pen, so pointer events already here are a mouse's: it must not paint
        // with a hovering pen's reading.
        if raw.events.iter().any(|e| matches!(e, egui::Event::PointerMoved(_) | egui::Event::PointerButton { .. })) {
            sink(None);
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
            if let Some(event) = event(action, last, native, ppp, modifiers, sink) {
                raw.events.push(event);
            }
        }
    }

    /// One action as egui input, in points (surface-local logical pixels × the display scale ÷ egui's points scale).
    /// `last` is the pen's last position, where its presses happen; each move's sample goes to `sink` before the move.
    pub(super) fn event(
        action: Action,
        last: &mut Option<egui::Pos2>,
        native_ppp: f32,
        ppp: f32,
        modifiers: egui::Modifiers,
        sink: &dyn Fn(Option<Sample>),
    ) -> Option<egui::Event> {
        let scale = if native_ppp.is_finite() && ppp.is_finite() && native_ppp > 0.0 && ppp > 0.0 { native_ppp / ppp } else { 1.0 };
        match action {
            Action::Move { x, y, sample } => {
                let pos = egui::pos2(x as f32 * scale, y as f32 * scale);
                if !pos.x.is_finite() || !pos.y.is_finite() {
                    return None;
                }
                sink(Some(sample));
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

    fn forces(raw: &egui::RawInput) -> Vec<f32> {
        raw.events.iter().filter_map(|e| if let egui::Event::Touch { force, .. } = e { *force } else { None }).collect()
    }

    fn frame(feed: &Feed) -> Vec<f32> {
        let mut raw = egui::RawInput { events: vec![egui::Event::PointerMoved(egui::pos2(3.0, 4.0))], ..Default::default() };
        add_force(feed, &mut raw, None);
        forces(&raw)
    }

    #[test]
    fn a_frame_gets_the_pens_pressure_while_it_touches_and_a_mouse_gets_none() {
        let feed = Feed::default();
        assert!(frame(&feed).is_empty(), "no pen yet");
        feed.set(pen(0.3));
        feed.set(pen(0.6));
        let held = frame(&feed);
        assert_eq!(held.len(), 1);
        assert!(held[0] > 0.3, "the latest pressure, not an earlier one: {held:?}");
        assert_eq!(frame(&feed), held, "and every frame while it is held");
        feed.set(pen(0.0));
        assert!(frame(&feed).is_empty(), "a hovering pen has no force");
        feed.set(None);
        assert!(frame(&feed).is_empty(), "a mouse has none");
    }

    #[test]
    fn a_tap_between_two_frames_reaches_the_next_one_once() {
        let feed = Feed::default();
        feed.set(pen(0.4));
        feed.set(pen(0.0));
        assert_eq!(frame(&feed).len(), 1, "the tap's pressure");
        assert!(frame(&feed).is_empty(), "only once");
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
        let mut raw = egui::RawInput { events: vec![release], ..Default::default() };
        add_force(&feed, &mut raw, None);
        assert_eq!(forces(&raw).len(), 1, "the release frame still has the contact's pressure");
        assert!(lifts(&raw));
        feed.lift();
        assert!(frame(&feed).is_empty(), "a pen held still after the lift does not press");
        assert!(feed.now().is_some(), "it still hovers");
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
            assert!(frame(&feed).iter().all(|f| (0.0..=1.0).contains(f)), "{p}");
        }
    }

    #[test]
    fn the_pens_touch_is_at_the_pointer_and_egui_ignores_it_as_a_touch() {
        let feed = Feed::default();
        feed.set(pen(0.5));
        let ctx = egui::Context::default();
        let mut raw = egui::RawInput { events: vec![egui::Event::PointerMoved(egui::pos2(30.0, 40.0))], ..Default::default() };
        add_force(&feed, &mut raw, None);
        assert!(matches!(raw.events.last(), Some(egui::Event::Touch { pos, .. }) if *pos == egui::pos2(30.0, 40.0)));
        ctx.run_ui(raw, |_| {}).textures_delta.clear();
        assert!(!ctx.input(|i| i.any_touches()), "no touch starts, so no gesture either");
        let mut raw = egui::RawInput::default();
        feed.set(pen(0.5));
        add_force(&feed, &mut raw, Some(egui::pos2(1.0, 2.0)));
        assert!(matches!(raw.events.last(), Some(egui::Event::Touch { pos, .. }) if *pos == egui::pos2(1.0, 2.0)), "where the pointer last was");
    }

    /// Windows: the pen's touches from winit lose their force, so the frame's pen force is the reader's alone; a
    /// finger's keeps its own.
    #[test]
    fn the_frames_pen_force_is_the_readers_alone() {
        let touch = |id: u64, force: f32| egui::Event::Touch {
            device_id: egui::TouchDeviceId(1),
            id: egui::TouchId(id),
            phase: egui::TouchPhase::Move,
            pos: egui::pos2(3.0, 4.0),
            force: Some(force),
        };
        let feed = Feed::default();
        feed.set(pen(0.2));
        let mut raw = egui::RawInput { events: vec![touch(7, 0.9), touch(9, 0.5)], ..Default::default() };
        drop_pen_force(&mut raw, Some(7));
        add_force(&feed, &mut raw, None);
        assert_eq!(forces(&raw), [0.5, 0.2], "the finger's and the reader's");
        let mut raw = egui::RawInput { events: vec![touch(7, 0.9)], ..Default::default() };
        drop_pen_force(&mut raw, None);
        assert_eq!(forces(&raw), [0.9], "no pen in range");
    }

    #[test]
    fn options_call_the_sink_with_every_sample() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = seen.clone();
        let options = Options::new("test").sink(move |s| log.lock().unwrap().push(s.map(|s| s.pressure)));
        let feed = Feed { pen: Mutex::default(), sink: options.sink };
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
        // Display scale 1.5, egui zoomed to 2 points per pixel: logical (100, 40) is (75, 30) points.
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
        let sink = |s: Option<Sample>| feed.set(s);
        let mut last = Some(egui::pos2(5.0, 5.0));
        feed.set(pen(0.0));
        let mut raw = egui::RawInput { events: vec![egui::Event::PointerMoved(egui::pos2(9.0, 9.0))], ..Default::default() };
        wayland::add_actions(Vec::new(), &mut raw, &mut last, 1.0, egui::Modifiers::NONE, &sink);
        assert_eq!(feed.now(), None, "the mouse is not the pen");

        let mut raw = egui::RawInput { events: vec![egui::Event::ModifiersChanged(egui::Modifiers::SHIFT)], ..Default::default() };
        let press = Action::Button { button: Button::Primary, pressed: true };
        wayland::add_actions(vec![press], &mut raw, &mut last, 1.0, egui::Modifiers::NONE, &sink);
        assert!(matches!(raw.events.last(), Some(egui::Event::PointerButton { modifiers, .. }) if modifiers.shift), "{:?}", raw.events);
    }

    /// The pen's cursor is the one the UI showed in its last frame, read between frames.
    #[test]
    fn the_cursor_outlasts_the_frame() {
        let ctx = egui::Context::default();
        let cursor = wayland::RootCursor::default();
        ctx.add_plugin(cursor.clone());
        ctx.run_ui(egui::RawInput::default(), |ui| ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair)).textures_delta.clear();
        assert_eq!(cursor.icon(), egui::CursorIcon::Crosshair);
    }
}
