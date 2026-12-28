//! WinTab 1.4 backend for Windows.
//!
//! The app opens a WinTab context on its real top-level window and polls queued packets once per
//! frame. This module only translates Wintab packets into [`Sample`]s; it does not synthesise
//! pointer events. With Windows Ink disabled for the tablet, the vendor driver provides the
//! mouse cursor while this module provides pressure, tilt, rotation, an airbrush's finger wheel,
//! the eraser flag and the pen's buttons ([`buttons`]).
//!
//! Devices without orientation axes (pressure-only tablets) are opened with a packet that asks
//! only for the fields the driver reports; their tilt is neutral rather than a made-up value. The
//! tangential pressure (the airbrush wheel) is asked for only when the device has that axis, and
//! read only for a cursor the driver reports as an airbrush. A cursor the driver reports as a tablet
//! mouse or a puck is no pen: it takes over from a pen that is not pressing the tablet.
//!
//! The context is a system context (`CXO_SYSTEM`): with Windows Ink off, a context on top of the
//! driver's overlap order that is not one would stop the system cursor following the pen, and the
//! app takes the pen's position from that cursor. It is therefore kept open while the app is in the
//! background and only moved to the bottom of the overlap order ([`poll`]'s `focused`), where it
//! does not take other apps' packets.
//!
//! The context follows the driver: when the driver closes it (`WT_CTXCLOSE`) the handle is dropped
//! without a call on it, and when the driver's information changes (`WT_INFOCHANGE`, a tablet
//! plugged in or out) it is closed; both open a new context at the next [`poll`]. An open that
//! fails is tried again every two seconds. The driver sends those two messages, which a queue hook
//! does not see, so `crate::windows_ink::Monitor`'s `WH_CALLWNDPROC` hook hands them here.
//!
//! The context is thread-local because Wintab contexts belong to the thread and window that
//! opened them. [`install`] and [`poll`] must therefore run on the UI thread, which must also run
//! `crate::windows_ink::Monitor`: its message hooks hand the driver's messages here.
//!
//! Moved from PhotoCraft (storytold/photocraft `crates/tablet/src/wintab.rs`). The airbrush wheel
//! and the handling of the driver's notices follow VectorCraft's `windows_wintab.rs` (see
//! `wintab_feed`).
//!
//! Only one tablet is read: the axes come from the driver's first device (`WTI_DEVICES` 0), so a
//! second tablet with other ranges reads through them. Mapping a cursor to its own device needs
//! `DVC_FIRSTCSR` and `DVC_NCSRTYPES`, which the `wintab` crate does not expose.

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::rc::Rc;
use std::time::Instant;

use windows::Win32::Foundation::HWND;

#[cfg(feature = "egui")]
use crate::pen_path::{Move, PenPath, Place};
use crate::w3c::Degrees;
use crate::wintab_feed::{Feed, Notices, due, is_airbrush, is_puck, is_wintab, notice, wheel};
use crate::{Error, Sample};

wintab::packet! {
    struct PenPacket { status, cursor, buttons, x, y, normal_pressure, orientation }
}

wintab::packet! {
    struct PenWheelPacket { status, cursor, buttons, x, y, normal_pressure, tangent_pressure, orientation }
}

wintab::packet! {
    struct PressurePacket { status, cursor, buttons, x, y, normal_pressure }
}

wintab::packet! {
    struct PressureWheelPacket { status, cursor, buttons, x, y, normal_pressure, tangent_pressure }
}

/// The fields of a packet this module reads, whichever packet type the context was opened with.
#[derive(Clone, Copy, Debug, Default)]
struct Raw {
    status: wintab::Status,
    /// Where the pen is, in the context's output units.
    #[cfg(feature = "egui")]
    at: (i32, i32),
    cursor: u32,
    buttons: wintab::Buttons,
    pressure: u32,
    tangent: Option<u32>,
    orientation: Option<wintab::Orientation>,
}

impl From<PenPacket> for Raw {
    fn from(p: PenPacket) -> Self {
        let orientation = Some(p.orientation);
        Self {
            status: p.status,
            #[cfg(feature = "egui")]
            at: (p.x, p.y),
            cursor: p.cursor,
            buttons: p.buttons,
            pressure: p.normal_pressure,
            tangent: None,
            orientation,
        }
    }
}

impl From<PenWheelPacket> for Raw {
    fn from(p: PenWheelPacket) -> Self {
        let (tangent, orientation) = (Some(p.tangent_pressure), Some(p.orientation));
        Self {
            status: p.status,
            #[cfg(feature = "egui")]
            at: (p.x, p.y),
            cursor: p.cursor,
            buttons: p.buttons,
            pressure: p.normal_pressure,
            tangent,
            orientation,
        }
    }
}

impl From<PressurePacket> for Raw {
    fn from(p: PressurePacket) -> Self {
        Self {
            status: p.status,
            #[cfg(feature = "egui")]
            at: (p.x, p.y),
            cursor: p.cursor,
            buttons: p.buttons,
            pressure: p.normal_pressure,
            tangent: None,
            orientation: None,
        }
    }
}

impl From<PressureWheelPacket> for Raw {
    fn from(p: PressureWheelPacket) -> Self {
        let tangent = Some(p.tangent_pressure);
        Self {
            status: p.status,
            #[cfg(feature = "egui")]
            at: (p.x, p.y),
            cursor: p.cursor,
            buttons: p.buttons,
            pressure: p.normal_pressure,
            tangent,
            orientation: None,
        }
    }
}

/// An open context, whatever its packet type.
trait Context {
    fn overlap(&self, top: bool) -> wintab::Result<()>;
    fn drain(&self, packets: &mut Vec<Raw>);
    /// The context's handle value and message base, as its window's messages name them.
    fn id(&self) -> (usize, u32);
    /// The packet position on the screen, by the area the driver gave the context.
    #[cfg(feature = "egui")]
    fn to_screen(&self, at: (i32, i32)) -> (f64, f64);
    /// Reads the context's settings again, after the driver changed them.
    #[cfg(feature = "egui")]
    fn refresh(&self);
    /// Lets go of a context the driver already closed: its handle is no longer valid, so it is not closed again.
    fn abandon(self: Box<Self>);
}

impl<P: wintab::Packet> Context for wintab::Context<P>
where
    Raw: From<P>,
{
    fn overlap(&self, top: bool) -> wintab::Result<()> {
        wintab::Context::overlap(self, top)
    }

    fn drain(&self, packets: &mut Vec<Raw>) {
        let mut raw = Vec::new();
        wintab::Context::drain(self, &mut raw);
        packets.extend(raw.into_iter().map(Raw::from));
    }

    fn id(&self) -> (usize, u32) {
        (self.handle().0 as usize, self.logical().lcMsgBase)
    }

    #[cfg(feature = "egui")]
    fn to_screen(&self, at: (i32, i32)) -> (f64, f64) {
        wintab::Context::to_screen(self, at.0, at.1)
    }

    #[cfg(feature = "egui")]
    fn refresh(&self) {
        wintab::Context::refresh(self);
    }

    fn abandon(self: Box<Self>) {
        // Its destructor would close the handle; the rest it owns is kept with it.
        let _ = std::mem::ManuallyDrop::new(*self);
    }
}

/// The open context with the device's axes.
struct Open {
    wintab: wintab::Wintab,
    context: Box<dyn Context>,
    pressure: wintab::Axis,
    /// Present when the context's packets carry orientation.
    orientation: Option<[wintab::Axis; 3]>,
    /// Present when the context's packets carry tangential pressure.
    tangent: Option<wintab::Axis>,
    /// What each cursor seen is, as the driver reported it.
    cursors: Vec<(u32, Cursor)>,
}

/// What the reader needs to know of a cursor.
#[derive(Clone, Copy, Debug)]
struct Cursor {
    /// A tablet mouse or puck, whose packets are no pen's.
    puck: bool,
    /// An airbrush whose packets carry the wheel.
    airbrush: bool,
}

/// A packet must carry an orientation whose twist axis can actually be converted; a fallback numeric zero is not evidence.
fn rotation_available(packet: &Raw, axes: Option<&[wintab::Axis; 3]>) -> bool {
    match (packet.orientation, axes) {
        (Some(raw), Some(axes)) => axes[2].degrees(raw.twist).is_some(),
        _ => false,
    }
}

/// At most this many cursors' types are kept.
const MAX_CURSORS: usize = 16;

impl Open {
    fn reading(&mut self, packet: &Raw) -> crate::Reading {
        let available = rotation_available(packet, self.orientation.as_ref());
        crate::Reading::new(self.sample(packet), Some(available))
    }

    fn sample(&mut self, packet: &Raw) -> Sample {
        let degrees = match (packet.orientation, &self.orientation) {
            (Some(orientation), Some(axes)) => sample(packet.pressure, packet.status, orientation, &self.pressure, axes),
            _ => sample_pressure(packet.pressure, packet.status, &self.pressure),
        };
        let mut sample = degrees.sample();
        sample.wheel = self.wheel(packet);
        sample
    }

    fn wheel(&mut self, packet: &Raw) -> Option<f32> {
        let (axis, raw) = (self.tangent?, packet.tangent?);
        self.cursor(packet.cursor).airbrush.then(|| wheel(axis.min, axis.max, raw)).flatten()
    }

    /// What `cursor` is, asked of the driver the first time it is seen since a tool left the tablet. A cursor the driver does not describe is a pen
    /// without a wheel.
    fn cursor(&mut self, cursor: u32) -> Cursor {
        if let Some(&(_, known)) = self.cursors.iter().find(|(seen, _)| *seen == cursor) {
            return known;
        }
        let reported = self
            .wintab
            .cursor(cursor)
            .map(|c| Cursor { puck: is_puck(c.kind), airbrush: is_airbrush(c.kind) && c.packet_data & wintab::sys::PK_TANGENT_PRESSURE != 0 });
        let known = reported.unwrap_or(Cursor { puck: false, airbrush: false });
        if self.cursors.len() >= MAX_CURSORS {
            self.cursors.remove(0);
        }
        self.cursors.push((cursor, known));
        known
    }
}

/// Opens the context, or says why not.
fn open(hwnd: HWND, name: &str) -> Result<Open, String> {
    let wintab = wintab::Wintab::load().map_err(|e| e.to_string())?;
    let device = wintab.device(0).ok_or("no Wintab digitizer")?;
    let pressure = device.pressure.ok_or("Wintab device has no pressure axis")?;
    let options = wintab::ContextOptions::new().system(true).name(name);
    // Ask only for the fields the device reports: a pressure-only tablet never fills
    // orientation, and reading a zeroed orientation would invent a maximum tilt.
    let tangent = device.tangent_pressure.filter(|axis| axis.min < axis.max);
    let context: Box<dyn Context> = match (device.orientation.is_some(), tangent.is_some()) {
        (true, false) => Box::new(wintab.open::<PenPacket>(hwnd, &options).map_err(|e| e.to_string())?),
        (true, true) => Box::new(wintab.open::<PenWheelPacket>(hwnd, &options).map_err(|e| e.to_string())?),
        (false, false) => Box::new(wintab.open::<PressurePacket>(hwnd, &options).map_err(|e| e.to_string())?),
        (false, true) => Box::new(wintab.open::<PressureWheelPacket>(hwnd, &options).map_err(|e| e.to_string())?),
    };
    Ok(Open { wintab, context, pressure, orientation: device.orientation, tangent, cursors: Vec::new() })
}

struct State {
    hwnd: HWND,
    name: String,
    open: Option<Open>,
    /// When the last open failed.
    open_failed: Option<Instant>,
    /// Whether the context is at the top of the overlap order, as the driver last accepted; `None` until asked.
    on_top: Option<bool>,
    /// When the last overlap call failed.
    overlap_failed: Option<Instant>,
    feed: Feed,
    /// The logical buttons of the last packet in the context.
    buttons: u32,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
    /// Kept apart from [`STATE`] so the message hooks can call it while [`STATE`] is borrowed.
    static WAKE: RefCell<Option<Rc<dyn Fn()>>> = const { RefCell::new(None) };
    /// The open context's handle value and message base, for the driver's notices about it.
    static CONTEXT: Cell<Option<(usize, u32)>> = const { Cell::new(None) };
    /// The window the context was opened on, whose moves [`PATH`] keeps.
    #[cfg(feature = "egui")]
    static WINDOW: Cell<isize> = const { Cell::new(0) };
    /// The driver's notices since the last poll: the context was closed, the driver's information changed, the pen
    /// came or went. The driver can send them during a driver call of [`poll`], while [`STATE`] is borrowed, so they
    /// wait here.
    static NOTICES: Cell<Notices> = const { Cell::new(Notices::NONE) };
    /// The window's moves and the pen's places since the last [`take_path`], kept apart from [`STATE`] as [`WAKE`] is.
    #[cfg(feature = "egui")]
    static PATH: RefCell<PenPath> = const { RefCell::new(PenPath::new()) };
}

/// `WM_MOUSEMOVE` (winuser.h).
#[cfg(feature = "egui")]
const WM_MOUSEMOVE: u32 = 0x0200;

/// What [`install`] needs besides the window: the context's name and the wake-up callback. Built with [`Options::new`];
/// it can grow (more WinTab options) without breaking callers.
#[non_exhaustive]
pub struct Options {
    /// The WinTab context's name, which the driver shows (e.g. "MyApp WinTab").
    pub context_name: String,
    /// Called from the thread's message hook for every WinTab message; see [`install`].
    pub wake: Box<dyn Fn()>,
}

impl Options {
    /// Options for a context named `context_name`, with `wake` called as [`install`] describes.
    pub fn new(context_name: impl Into<String>, wake: Box<dyn Fn()>) -> Self {
        Self { context_name: context_name.into(), wake }
    }
}

/// Opens a WinTab system context named `options.context_name` (the driver shows it, e.g. "MyApp WinTab") on `hwnd`.
///
/// Call on the UI thread. A previous context on this thread is replaced, so the caller keeps the
/// app's normal single-window lifetime. The context is polled with [`poll`]. `options.wake` is called from
/// the thread's message hooks for every WinTab message: a frame is then requested even when the
/// pen only changes pressure (no cursor movement, no other input event). A panic in `wake` is
/// caught, since it runs inside a Win32 hook. It can run during a driver call of [`poll`], so it must not call
/// [`install`], [`poll`] or [`uninstall`]; requesting a frame is what it is for.
///
/// Fails when there is no window or no WinTab driver (`wintab32.dll` is missing or incomplete).
/// When the driver is there but the context cannot be opened yet (no tablet, the driver's service
/// not ready), this logs why and returns `Ok`: [`poll`] tries again every two seconds.
pub fn install(hwnd: isize, options: Options) -> Result<(), Error> {
    let Options { context_name, wake } = options;
    if hwnd == 0 {
        return Err(Error::Unavailable("no window handle".into()));
    }
    if let Err(e @ (wintab::Error::NotInstalled(_) | wintab::Error::MissingFunction(_))) = wintab::Wintab::load() {
        return Err(Error::Unavailable(e.to_string()));
    }
    uninstall();
    #[cfg(feature = "egui")]
    WINDOW.set(hwnd);
    WAKE.with_borrow_mut(|w| *w = Some(Rc::from(wake)));
    let mut state = State {
        hwnd: HWND(hwnd as *mut c_void),
        name: context_name,
        open: None,
        open_failed: None,
        on_top: None,
        overlap_failed: None,
        feed: Feed::default(),
        buttons: 0,
    };
    state.reopen(Instant::now());
    STATE.with_borrow_mut(|slot| *slot = Some(state));
    Ok(())
}

/// Drains queued packets and reports each one of a pen, oldest first.
///
/// Reports `Some` while a pen is in use, `None` once the pen has left the tablet. Leaving is the
/// packet's proximity status or the driver's `WT_PROXIMITY` message, not a quiet period: a pen
/// held still may send no packets for a while, and treating that as left painted a held airbrush
/// build-up at mouse pressure. A long timeout remains only for drivers that have never reported a
/// leave. A closed context also reports `None`. So does a tablet mouse or puck, unless the
/// pen is pressing the tablet.
///
/// With Windows Ink off, the vendor driver moves the normal cursor, and the app's pointer path
/// supplies the position. Windows merges the cursor's moves while the app is busy, about one a
/// frame, so each packet's place on the screen is kept too, and `take_path` gives them with the
/// window's moves; a frame matches the two by place, as the driver maps the pen to the displays by
/// settings a packet does not carry.
///
/// `focused` is whether the app's window has focus. Another tablet application can take the top
/// WinTab overlap priority; when the app is activated again it has to ask for it back, and it gives
/// it up while in the background. The window procedure belongs to winit, so focus from the app's
/// input is the activation signal. A refused overlap call is tried again every two seconds.
///
/// `callback` runs after the context's state is released, so it may call [`install`] or [`uninstall`].
/// It should not call [`poll`]: the nested poll's packets would reach the app before the rest of this one's.
pub fn poll(focused: bool, callback: &dyn Fn(Option<Sample>)) {
    let reports = STATE.with_borrow_mut(|slot| slot.as_mut().map(|state| state.poll(focused, Instant::now()))).unwrap_or_default();
    for report in reports {
        callback(report);
    }
}

/// [`poll`] with each context/packet's rotation evidence in the same update.
pub fn poll_readings(focused: bool, callback: &dyn Fn(Option<crate::Reading>)) {
    let reports = STATE.with_borrow_mut(|slot| slot.as_mut().map(|state| state.poll_readings(focused, Instant::now()))).unwrap_or_default();
    for report in reports {
        callback(report);
    }
}

/// Whether this thread's context is open now; after [`install`] it may still be waiting for the driver.
#[cfg(feature = "egui")]
pub(crate) fn is_open() -> bool {
    STATE.with(|cell| cell.try_borrow().is_ok_and(|slot| slot.as_ref().is_some_and(|s| s.open.is_some())))
}

/// How soon [`poll`] should run again to retry a failed open or overlap call, when one is waiting. An idle window
/// draws no frames, so the caller asks for one then.
#[cfg(feature = "egui")]
pub(crate) fn retry_in() -> Option<std::time::Duration> {
    let waiting =
        STATE.with(|cell| cell.try_borrow().is_ok_and(|slot| slot.as_ref().is_some_and(|s| s.open.is_none() || s.overlap_failed.is_some())));
    waiting.then_some(crate::wintab_feed::RETRY)
}

/// The mouse moves the thread took from its queue and the pen's places since the last call, oldest first, the client
/// origin of the last move before them, and whether the pen was mapped another way since.
#[cfg(feature = "egui")]
pub(crate) fn take_path() -> crate::pen_path::Taken {
    PATH.with_borrow_mut(PenPath::take)
}

/// Forgets the window's moves and the pen's places, for a context that maps the pen another way.
#[cfg(feature = "egui")]
fn clear_path() {
    let _ = PATH.try_with(|path| path.try_borrow_mut().map(|mut path| path.remap()));
}

/// Puts back the pen's places a frame did not use, for the next one.
#[cfg(feature = "egui")]
pub(crate) fn keep_places(places: Vec<Place>) {
    PATH.with_borrow_mut(|path| path.keep(places));
}

/// The logical buttons held on the pen's last packet in the context, as bits (`1 << button`), or 0 once
/// the pen has left. With Wacom's default button map, bit 0 is the tip and bits 1 and 2 the lower and
/// upper barrel buttons; the driver's own cursor button map (`CSR_BUTTONMAP`) says which physical button
/// each is. Read it on the UI thread after [`poll`]; 0 on other threads.
pub fn buttons() -> u32 {
    STATE.with(|cell| cell.try_borrow().ok().and_then(|slot| slot.as_ref().filter(|s| s.feed.has_pen()).map(|s| s.buttons)).unwrap_or(0))
}

impl State {
    fn poll(&mut self, focused: bool, now: Instant) -> Vec<Option<Sample>> {
        self.poll_readings(focused, now).into_iter().map(|reading| reading.map(|reading| reading.sample)).collect()
    }

    fn poll_readings(&mut self, focused: bool, now: Instant) -> Vec<Option<crate::Reading>> {
        let mut reports = Vec::new();
        let notices = NOTICES.take();
        self.feed.notices(notices);
        if notices.closed
            && let Some(open) = self.open.take()
        {
            CONTEXT.set(None);
            open.context.abandon();
            reports.extend(self.feed.closed().map(|sample| sample.map(crate::Reading::from)));
        }
        if notices.info_changed {
            reports.extend(self.close().map(|sample| sample.map(crate::Reading::from)));
        }
        // The driver can map the pen to the screen another way now: the places from the old mapping are dropped.
        #[cfg(feature = "egui")]
        if notices.updated
            && let Some(open) = &self.open
        {
            open.context.refresh();
            clear_path();
        }
        if self.open.is_none() && due(self.open_failed, now) {
            self.reopen(now);
        }
        let Some(open) = &mut self.open else { return reports };
        if self.on_top != Some(focused) && due(self.overlap_failed, now) {
            match open.context.overlap(focused) {
                Ok(()) => {
                    self.on_top = Some(focused);
                    self.overlap_failed = None;
                }
                Err(error) => {
                    if self.overlap_failed.is_none() {
                        log::warn!("WinTab: could not move the context in the overlap order: {error}");
                    }
                    self.overlap_failed = Some(now);
                }
            }
        }
        let mut packets = Vec::new();
        open.context.drain(&mut packets);
        #[cfg(feature = "egui")]
        let _ = PATH.try_with(|path| {
            if let Ok(mut path) = path.try_borrow_mut() {
                for p in &packets {
                    let contact = !p.status.out_of_context() && (p.pressure > 0 || p.buttons.0 & 1 != 0);
                    path.reported(Place { at: open.context.to_screen(p.at), contact });
                }
            }
        });
        for packet in packets {
            if open.cursor(packet.cursor).puck {
                reports.extend(self.feed.puck().map(|sample| sample.map(crate::Reading::from)));
                continue;
            }
            let sample = (!packet.status.out_of_context()).then(|| open.reading(&packet));
            self.buttons = if sample.is_some() { packet.buttons.0 } else { 0 };
            reports.extend(self.feed.packet(sample.map(|reading| reading.sample), now).map(|reported| reported.and(sample)));
        }
        if notices.left {
            // The next tool on the tablet can be another one under the same cursor number. The packets above were
            // queued by the tool that left.
            open.cursors.clear();
        }
        reports.extend(self.feed.settle(now).map(|sample| sample.map(crate::Reading::from)));
        reports
    }

    /// Opens the context, logging why not the first time it fails in a row.
    fn reopen(&mut self, now: Instant) {
        match open(self.hwnd, &self.name) {
            Ok(open) => {
                CONTEXT.set(Some(open.context.id()));
                // The new context can map the pen to the screen another way: the old one's places are not its stroke's.
                #[cfg(feature = "egui")]
                clear_path();
                self.open = Some(open);
                self.open_failed = None;
                self.on_top = None;
                self.overlap_failed = None;
            }
            Err(error) => {
                if self.open_failed.is_none() {
                    log::warn!("WinTab: the context did not open, trying again every two seconds: {error}");
                }
                self.open_failed = Some(now);
            }
        }
    }

    /// Closes the context: the pen leaves, and a new context opens at the next poll.
    fn close(&mut self) -> Option<Option<Sample>> {
        // Our own close sends `WT_CTXCLOSE` too; it is not the driver's.
        CONTEXT.set(None);
        self.open = None;
        self.open_failed = None;
        self.feed.closed()
    }
}

/// Handles a message the UI thread takes from its queue ([`crate::windows_ink`]'s `WH_GETMESSAGE` hook).
///
/// A hardware proximity leave is a `WT_PROXIMITY` message, not a packet status: the context's
/// `TPS_PROXIMITY` status only says the cursor left the context. Noting it here covers drivers
/// that send the hardware leave without a following out-of-context packet.
///
/// A mouse move to the context's window is noted with where its client area is on the screen, while a context is
/// open; other windows of the thread can have moves at the same client position.
pub(crate) fn on_message(message: u32, wparam: usize, lparam: isize) {
    note(message, wparam, lparam);
    #[cfg(feature = "egui")]
    if message == WM_MOUSEMOVE && CONTEXT.try_with(Cell::get).ok().flatten().is_some() {
        // The client position is two signed 16-bit halves (`GET_X_LPARAM`, `GET_Y_LPARAM`).
        let to = (i32::from(lparam as u16 as i16), i32::from((lparam >> 16) as u16 as i16));
        // The message's screen point and its client point are the same place.
        if let Some(at) = craft_win32::pointer_hooks::taken_point().filter(|at| at.window == WINDOW.get()) {
            let origin = (at.x - to.0, at.y - to.1);
            let _ = PATH.try_with(|path| {
                if let Ok(mut path) = path.try_borrow_mut() {
                    path.moved(Move { to, origin });
                }
            });
        }
    }
    // Packets can arrive with no cursor movement; the frame then polls them.
    if CONTEXT.try_with(Cell::get).ok().flatten().is_some_and(|(_, base)| is_wintab(message, base)) {
        wake();
    }
}

/// Handles a message sent to one of the UI thread's windows ([`crate::windows_ink`]'s `WH_CALLWNDPROC` hook),
/// where the driver's `WT_CTXCLOSE` and `WT_INFOCHANGE` arrive.
pub(crate) fn on_sent(message: u32, wparam: usize) {
    // Neither notice reads `lParam`; the hook does not pass it.
    if note(message, wparam, 0) {
        wake();
    }
}

/// Notes the driver's notice about the open context in `message`, for the next [`poll`], without touching [`STATE`],
/// which a driver call of [`poll`] may hold. Returns whether it was one.
fn note(message: u32, wparam: usize, lparam: isize) -> bool {
    let Some((handle, base)) = CONTEXT.try_with(Cell::get).ok().flatten() else { return false };
    let Some(notice) = notice(message, wparam, lparam, base, handle) else { return false };
    let _ = NOTICES.try_with(|n| {
        let mut notices = n.get();
        notices.add(notice);
        n.set(notices);
    });
    true
}

/// Calls the app's `wake` from a hook, with a panic caught rather than unwound through Win32. It can run during a
/// driver call of [`poll`], with this thread's WinTab state borrowed.
fn wake() {
    let wake = WAKE.try_with(|w| w.try_borrow().ok().and_then(|w| w.clone())).ok().flatten();
    if let Some(wake) = wake {
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| wake()));
    }
}

/// Closes the context on this thread.
pub fn uninstall() {
    CONTEXT.set(None);
    #[cfg(feature = "egui")]
    {
        PATH.take();
        WINDOW.set(0);
    }
    // Taken out first: closing the context sends this thread's windows a message, and the hooks look at the state.
    let mut state = STATE.with_borrow_mut(Option::take);
    // A close the driver sent since the last poll left the handle invalid: it is not closed again.
    if NOTICES.take().closed
        && let Some(open) = state.as_mut().and_then(|s| s.open.take())
    {
        open.context.abandon();
    }
    drop(state);
    WAKE.with_borrow_mut(|w| *w = None);
}

/// One packet from a device with orientation axes as the UI's pen sample.
///
/// Angles come from the device's own axes (`TU_CIRCLE`), falling back to Wintab's usual tenths
/// of a degree when an axis does not measure angles.
fn sample(
    normal_pressure: u32,
    status: wintab::Status,
    raw: wintab::Orientation,
    pressure: &wintab::Axis,
    orientation: &[wintab::Axis; 3],
) -> Degrees {
    let degrees = |index: usize, value: i32| orientation[index].degrees(value).map_or(value as f32 / 10.0, |degrees| degrees as f32);
    let azimuth = degrees(0, raw.azimuth).to_radians();
    // Wintab altitude is the angle from the tablet plane (0 = flat, 90 = upright); W3C tilt is
    // the angle from the perpendicular, per axis: atan2 of the in-plane projection over height.
    // Wintab azimuth 0 points at the tablet's top and grows clockwise, while W3C +x is right and
    // +y towards the user, so the in-plane components are (sin(azimuth), -cos(azimuth)).
    let elevation = degrees(1, raw.altitude).abs().to_radians();
    // Rounding leaves cos(90°) slightly off zero; with a flat pen (height 0) atan2 would turn that into 90° of tilt.
    let exact = |v: f32| if v.abs() < 1e-6 { 0.0 } else { v };
    let in_plane_x = exact(elevation.cos() * azimuth.sin());
    let in_plane_y = exact(-(elevation.cos() * azimuth.cos()));
    let height = exact(elevation.sin());
    Degrees {
        pressure: pressure.normalize(normal_pressure as i32),
        tilt_x: in_plane_x.atan2(height).to_degrees(),
        tilt_y: in_plane_y.atan2(height).to_degrees(),
        rotation: degrees(2, raw.twist),
        eraser: status.inverted(),
    }
    .sanitized()
}

/// One packet from a device without orientation axes: pressure and the eraser end, neutral tilt.
fn sample_pressure(normal_pressure: u32, status: wintab::Status, pressure: &wintab::Axis) -> Degrees {
    Degrees { pressure: pressure.normalize(normal_pressure as i32), tilt_x: 0.0, tilt_y: 0.0, rotation: 0.0, eraser: status.inverted() }.sanitized()
}

#[cfg(test)]
mod tests {
    use super::*;
    use wintab::Units;

    fn pressure_axis() -> wintab::Axis {
        wintab::Axis { min: 0, max: 32767, units: Units::None, resolution: 0.0 }
    }

    fn angle_axis() -> wintab::Axis {
        wintab::Axis { min: 0, max: 3599, units: Units::Circle, resolution: 3600.0 }
    }

    fn axes() -> [wintab::Axis; 3] {
        [angle_axis(), angle_axis(), angle_axis()]
    }

    fn pen(p: &PenPacket, pressure: &wintab::Axis, axes: &[wintab::Axis; 3]) -> Degrees {
        sample(p.normal_pressure, p.status, p.orientation, pressure, axes)
    }

    fn pressure_only(p: &PressurePacket, pressure: &wintab::Axis) -> Degrees {
        sample_pressure(p.normal_pressure, p.status, pressure)
    }

    fn packet(normal_pressure: u32) -> PenPacket {
        PenPacket {
            status: wintab::Status(0),
            cursor: 0,
            buttons: wintab::Buttons(0),
            x: 0,
            y: 0,
            normal_pressure,
            orientation: wintab::Orientation::default(),
        }
    }

    fn pressure_packet(normal_pressure: u32) -> PressurePacket {
        PressurePacket { status: wintab::Status(0), cursor: 0, buttons: wintab::Buttons(0), x: 0, y: 0, normal_pressure }
    }

    #[test]
    fn rotation_evidence_uses_the_current_packets_context_axes() {
        let valid = Raw::from(packet(0));
        assert!(rotation_available(&valid, Some(&axes())));
        assert!(!rotation_available(&valid, None));
        let pressure = Raw::from(pressure_packet(0));
        assert!(!rotation_available(&pressure, Some(&axes())));
        let mut missing_twist = axes();
        missing_twist[2].units = Units::None;
        assert!(!rotation_available(&valid, Some(&missing_twist)));
        // Returning to the original context must not inherit the intervening context's absence.
        assert!(rotation_available(&valid, Some(&axes())));
    }

    /// Pressure is normalized through the device's own axis.
    #[test]
    fn pressure_maps_through_the_device_axis() {
        let axes = axes();
        let s = pen(&packet(16384), &pressure_axis(), &axes);
        assert!((s.pressure - 0.5).abs() < 0.01, "{}", s.pressure);
        let s = pen(&packet(0), &pressure_axis(), &axes);
        assert_eq!(s.pressure, 0.0);
    }

    /// The inverted status bit is the eraser end.
    #[test]
    fn eraser_comes_from_the_inverted_status() {
        let axes = axes();
        let inverted = PenPacket { status: wintab::Status(wintab::sys::TPS_INVERT), ..packet(0) };
        assert!(pen(&inverted, &pressure_axis(), &axes).eraser);
        assert!(!pen(&packet(0), &pressure_axis(), &axes).eraser);
    }

    /// Orientation axes are converted to degrees for the W3C tilt projection.
    #[test]
    fn orientation_axes_report_degrees() {
        let axes = axes();
        let tilted = PenPacket { orientation: wintab::Orientation { azimuth: 450, altitude: 300, twist: 900 }, ..packet(0) };
        let sample = pen(&tilted, &pressure_axis(), &axes);
        assert!((sample.tilt_x - 50.8).abs() < 0.1, "{}", sample.tilt_x);
        assert!((sample.tilt_y + 50.8).abs() < 0.1, "{}", sample.tilt_y);
        assert!((sample.rotation - 90.0).abs() < 0.1, "{}", sample.rotation);
    }

    /// A pressure-only device keeps pressure and the eraser end, with neutral tilt.
    #[test]
    fn pressure_only_devices_get_pressure_and_neutral_tilt() {
        let s = pressure_only(&pressure_packet(16384), &pressure_axis());
        assert!((s.pressure - 0.5).abs() < 0.01, "{}", s.pressure);
        assert_eq!((s.tilt_x, s.tilt_y, s.rotation), (0.0, 0.0, 0.0));
        let inverted = PressurePacket { status: wintab::Status(wintab::sys::TPS_INVERT), ..pressure_packet(0) };
        assert!(pressure_only(&inverted, &pressure_axis()).eraser);
    }

    /// Wintab azimuth 0 is the tablet top; W3C axes are right and toward the user.
    #[test]
    fn cardinal_azimuths_match_w3c_tilt() {
        let axes = axes();
        let tilt = |azimuth: i32| {
            let p = PenPacket { orientation: wintab::Orientation { azimuth, altitude: 450, twist: 0 }, ..packet(0) };
            pen(&p, &pressure_axis(), &axes)
        };
        let top = tilt(0);
        assert!(top.tilt_x.abs() < 0.1 && (top.tilt_y + 45.0).abs() < 0.1, "{top:?}");
        let right = tilt(900);
        assert!((right.tilt_x - 45.0).abs() < 0.1 && right.tilt_y.abs() < 0.1, "{right:?}");
        let bottom = tilt(1800);
        assert!(bottom.tilt_x.abs() < 0.1 && (bottom.tilt_y - 45.0).abs() < 0.1, "{bottom:?}");
        let left = tilt(2700);
        assert!((left.tilt_x + 45.0).abs() < 0.1 && left.tilt_y.abs() < 0.1, "{left:?}");
    }

    /// An upright pen has no tilt; a flat one has the most.
    #[test]
    fn an_upright_pen_has_no_tilt_and_a_flat_one_has_the_most() {
        let axes = axes();
        let upright = PenPacket { orientation: wintab::Orientation { azimuth: 0, altitude: 900, twist: 0 }, ..packet(0) };
        let s = pen(&upright, &pressure_axis(), &axes);
        assert!(s.tilt_x.abs() < 0.1 && s.tilt_y.abs() < 0.1, "{s:?}");
        let flat = |azimuth: i32| {
            let p = PenPacket { orientation: wintab::Orientation { azimuth, altitude: 0, twist: 0 }, ..packet(0) };
            pen(&p, &pressure_axis(), &axes)
        };
        let s = flat(0);
        assert!(s.tilt_x.abs() < 0.1 && (s.tilt_y + 90.0).abs() < 0.1, "{s:?}");
        // Flat along one axis leans nowhere along the other.
        for (azimuth, x, y) in [(900, 90.0, 0.0), (1800, 0.0, 90.0), (2700, -90.0, 0.0)] {
            let s = flat(azimuth);
            assert!((s.tilt_x - x).abs() < 0.1 && (s.tilt_y - y).abs() < 0.1, "{azimuth}: {s:?}");
        }
    }
}
