//! Screen colour picking (F04.05): one pick at a time, owned by the key that asked, with its state in an app-owned
//! [`ScreenPick`]. The press-and-drag from the picker's button inside the app's windows samples the app's last frame
//! through the runtime's screenshot slot; a click, or a release outside the app's windows, captures the screen
//! ([`craft_platform::screen`]). A release outside takes the colour under it; after a click the capture shows over
//! each monitor ([`ScreenColorPicker`]) and a click there takes the colour under it.
//!
//! ```ignore
//! let mut pick = ScreenPick::new();
//! // In the pass that got the picker's `ScreenPickGesture`:
//! if let Some(color) = pick.hold(ctx, "fill", gesture) { /* live sample while the button is held */ }
//! // Once per pass, after the app's UI:
//! pick.tick(ctx, window_generation);
//! ScreenColorPicker::new(&mut pick, "PhotoCraft").show(ui);
//! if let Some(color) = pick.take("fill") { /* the picked colour */ }
//! if let Some(message) = pick.take_status(&words) { /* a capture failure, for the status bar */ }
//! ```

use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex};

use craft_behavior::CursorPriority;
use craft_cms::{Builtin, Intent, Profile, Transform};
use craft_host::Wake;
use craft_host::target::{Caps, Os};
use craft_platform::screen::{self, Capture, CaptureHandle, ScreenError, ScreenImage};
use craft_theme::Srgba;
use craft_theme::variant::Tone;
use craft_ui::bars::StatusMessage;
use craft_ui::contract::{Pattern, Props as _, Show as _, ShowContainer as _};
use craft_ui::runtime::env::{Env, Label};
use craft_ui::runtime::windows::{ScreenshotSlot, WindowHost};
use craft_ui::runtime::{cursor, pointer};
use egui::{Color32, Context, Pos2, Rect, Ui, pos2, vec2};

use super::ScreenPickGesture;
use super::eyedropper::eyedropper_cursor;

pub(crate) mod capture;
#[cfg(feature = "suite")]
pub(crate) mod stories;

pub use capture::CaptureStyle;
use capture::{CaptureView, CaptureWindow};

craft_ui::words! {
    /// The screen picker's words, English by default.
    #[non_exhaustive]
    pub struct ScreenPickerWords {
        window_title: template "screenPicker.windowTitle" = "{app} — Screen Color Picker";
        click_to_pick: "screenPicker.clickToPick" = "Click to pick · Esc to cancel";
        scroll_to_zoom: "screenPicker.scrollToZoom" = "Scroll to zoom";
        denied: "screenPicker.denied" = "Screen capture was not allowed. Allow screen recording for this app in the system settings.";
        unsupported: "screenPicker.unsupported" = "Screen capture is not available here.";
        invalid_capture: "screenPicker.invalidCapture" = "The screen capture is not valid.";
        texture_limit: "screenPicker.textureLimit" = "This display is larger than the graphics card can show.";
        not_rgb_profile: "screenPicker.notRgbProfile" = "The screen profile must describe RGB pixels.";
        nothing_captured: "screenPicker.nothingCaptured" = "No screen was captured.";
        failed: template "screenPicker.failed" = "Screen capture failed: {reason}";
    }
}

/// The loupe shows this many pixels on each side (odd, so one is in the middle).
pub const LOUPE_PIXELS: usize = 11;

/// The loupe's zoom in screen pixels per pixel: the least, the first and the most; the wheel steps between them.
pub const LOUPE_ZOOM: (usize, usize, usize) = (4, 12, 24);

/// How far one wheel notch steps the loupe's zoom.
const ZOOM_STEP: usize = 2;

/// The most bytes one frame of the app's own windows may take when sampled during a held drag.
const FRAME_BYTES: usize = 256 * 1024 * 1024;

/// What a capture ends in.
pub type CaptureResult = Result<Capture, ScreenError>;

/// Where a capture's result comes from; the platform capture in the app, a fixed one in stories and tests.
pub trait CaptureSource: Send {
    /// The result, once, when it is ready.
    fn poll(&self) -> Option<CaptureResult>;
}

impl CaptureSource for CaptureHandle {
    fn poll(&self) -> Option<CaptureResult> {
        self.try_take()
    }
}

/// A capture that is ready at once: a result given in advance.
pub struct StillCapture(Mutex<Option<CaptureResult>>);

impl StillCapture {
    /// A capture that ends in `result`.
    pub fn new(result: CaptureResult) -> StillCapture {
        StillCapture(Mutex::new(Some(result)))
    }

    /// A capture that picks `color` at once, with no capture windows (a platform that picks natively).
    pub fn color(color: Srgba) -> StillCapture {
        StillCapture::new(Ok(Capture::Color([color.r, color.g, color.b])))
    }
}

impl CaptureSource for StillCapture {
    fn poll(&self) -> Option<CaptureResult> {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).take()
    }
}

/// Why a pick ended without a colour; worded when the app takes the status message.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Failure {
    NothingCaptured,
    InvalidCapture,
    NotRgb,
    Denied,
    Unsupported,
    Failed(String),
}

/// Why a captured image cannot be shown.
enum SnapshotError {
    Invalid,
    NotRgb,
    Profile(String),
}

/// One monitor's capture with the conversion from its profile to sRGB.
#[derive(Clone)]
pub(super) struct Snapshot {
    image: ScreenImage,
    conversion: Option<Arc<Transform>>,
}

impl Snapshot {
    fn new(image: ScreenImage) -> Result<Snapshot, SnapshotError> {
        let [w, h] = image.size.map(|n| n as usize);
        let pixels = w.checked_mul(h).filter(|&n| n > 0 && n <= screen::MAX_PIXELS);
        if pixels.and_then(|n| n.checked_mul(4)) != Some(image.rgba.len()) || !image.scale.is_finite() || image.scale <= 0.0 {
            return Err(SnapshotError::Invalid);
        }
        let conversion = match &image.icc_profile {
            None => None,
            Some(bytes) => {
                let source = Profile::parse(bytes).map_err(|e| SnapshotError::Profile(e.to_string()))?;
                if source.color_space != craft_cms::ColorSpace::Rgb {
                    return Err(SnapshotError::NotRgb);
                }
                Some(Arc::new(
                    Transform::new(&source, Builtin::Srgb.profile(), Intent::RelativeColorimetric, true)
                        .map_err(|e| SnapshotError::Profile(e.to_string()))?,
                ))
            }
        };
        Ok(Snapshot { image, conversion })
    }

    /// The pixel `x`, `y` in 8-bit RGB.
    pub(super) fn pixel(&self, x: usize, y: usize) -> Option<Color32> {
        let [w, h] = self.image.size.map(|n| n as usize);
        if x >= w || y >= h {
            return None;
        }
        let at = (y * w + x) * 4;
        let p = self.image.rgba.get(at..at + 3)?;
        Some(Color32::from_rgb(p[0], p[1], p[2]))
    }

    /// The pixel `x`, `y` converted from the monitor's profile to sRGB.
    pub(super) fn sample(&self, x: usize, y: usize) -> Result<Srgba, String> {
        let p = self.pixel(x, y).ok_or("The pixel is outside the capture")?;
        let mut rgb = [p.r(), p.g(), p.b()].map(|v| f32::from(v) / 255.0);
        if let Some(t) = &self.conversion {
            t.apply(&mut rgb, 3).map_err(|e| e.to_string())?;
        }
        Ok(Srgba::from_rgb_array(rgb.map(|v| v.clamp(0.0, 1.0))))
    }
}

/// Where a drag from the picker's button released outside the app's windows.
#[derive(Clone, Copy, Debug)]
struct Release {
    /// The pointer in desktop pixels as the window the drag began in reports them: its position in points times the
    /// window's own scale.
    at: Pos2,
    /// That window's physical pixels per point.
    scale: f32,
}

/// The app's own frame, grabbed through the screenshot slot while the button is held.
struct Hold {
    owner: u64,
    slot: Option<ScreenshotSlot>,
    frame: Option<Arc<egui::ColorImage>>,
}

/// The state of the screen picker. The app keeps one, and ticks and `show`s it once per pass after its UI.
///
/// - One pick runs at a time, owned by the key that asked: only the owner [`take`](Self::take)s its colour, even
///   after the popover that asked has closed.
/// - [`tick`](Self::tick) starts a requested capture and settles a finished one; [`cancel`](Self::cancel) ends a
///   running pick.
/// - After a click on the picker's button the capture of each monitor shows in a window over that monitor until the
///   pick ends.
/// - An [`arm`](Self::arm)ed pick waits over the app's windows: the host answers a click on its own content
///   ([`answer`](Self::answer)), and the pointer leaving every app window starts the capture.
#[derive(Default)]
pub struct ScreenPick {
    request: Option<u64>,
    owner: Option<u64>,
    source: Option<Box<dyn CaptureSource>>,
    images: Vec<Snapshot>,
    answer: Option<Result<Option<Srgba>, Failure>>,
    completed: Option<(u64, Srgba)>,
    notice: Option<Failure>,
    unsupported: bool,
    target: Option<u64>,
    hold: Option<Hold>,
    monitor: Option<(u64, Option<Arc<Transform>>)>,
    /// Where a drag released outside the app's windows: the captured monitor under it gives the colour.
    release: Option<Release>,
    /// The loupe's zoom in the capture windows, in screen pixels per captured pixel.
    zoom: usize,
    /// Counts the picks, so each pick's capture windows are new windows.
    generation: u64,
    /// The owner of a pick that waits over the app's windows ([`arm`](Self::arm)) and has no capture yet.
    armed: Option<u64>,
    /// A pick that ended outside a pass left captured images in the store; the next settle drops them.
    drop_captures: bool,
}

/// The capture windows of a running pick, one over each captured monitor. Show it once per pass, after the app's UI.
#[must_use = "show the windows with `show`"]
#[derive(Pattern)]
pub struct ScreenColorPicker<'a> {
    pick: &'a mut ScreenPick,
    app: &'a str,
}

impl<'a> ScreenColorPicker<'a> {
    /// The windows of `pick`; `app` is the app's name, for the windows' title.
    pub fn new(pick: &'a mut ScreenPick, app: &'a str) -> Self {
        ScreenColorPicker { pick, app }
    }

    /// Shows the capture windows of `pick`'s running pick, one over each captured monitor, borderless and above every other
    /// window; `app` is the app's name, for the windows' title. A click picks the pixel under it, as a release outside
    /// the app's windows does; Escape, a right-click or closing a window cancels. The wheel steps the loupe's zoom
    /// ([`LOUPE_ZOOM`]). Every window closes when the pick ends. While a pick is armed or runs, the pointer over the
    /// window `show` runs in is the eyedropper, above what any component under it asks for.
    pub fn show(self, ui: &mut Ui) {
        let ScreenColorPicker { pick, app } = self;
        if pick.armed().is_some() {
            cursor::request(ui.ctx(), eyedropper_cursor().into(), CursorPriority::Drag);
        }
        if pick.images.is_empty() || pick.answer.is_some() {
            return;
        }
        let words = Env::of(ui).words::<ScreenPickerWords>();
        let title = Label::from(words.window_title.fill(&[("app", app)]));
        let hints = [words.click_to_pick.clone(), words.scroll_to_zoom.clone()];
        let (mut picked, mut cancelled, mut notches) = (None, false, 0);
        for (n, snapshot) in pick.images.iter().enumerate() {
            let [x, y, w, h] = capture::area(snapshot).cover();
            let key = ScreenPick::key((pick.generation, n));
            let window = CaptureWindow::new(title.clone(), Rect::from_min_size(pos2(x, y), vec2(w, h))).id_salt((
                "craft-color-ui screen pick",
                pick.generation,
                n,
            ));
            let mut shown = window.show(ui, |ui, _| {
                let rect = ui.max_rect();
                CaptureView::new(snapshot.image.name.clone(), snapshot, key, pick.zoom, hints.clone()).show_at(ui, rect)
            });
            cancelled |= shown.output.closed.is_some();
            if let Some((at, right_click, wheel)) = shown.settle(|_, view| (view.picked, view.cancelled, view.notches)) {
                // The pixel of the capture that was clicked: with monitors at different scales the pixel rects of their
                // origins can overlap, so the desktop position alone would not tell which capture holds it.
                picked = picked.or(at.map(|at| (n, at)));
                cancelled |= right_click;
                notches += wheel;
            }
        }
        let step = notches.unsigned_abs() as usize * ZOOM_STEP;
        pick.zoom = if notches > 0 { pick.zoom + step } else { pick.zoom.saturating_sub(step) }.clamp(LOUPE_ZOOM.0, LOUPE_ZOOM.2);
        if let Some((n, (x, y))) = picked {
            pick.answer = Some(pick.images.get(n).map_or(Ok(None), |snapshot| snapshot.sample(x, y).map(Some)).map_err(Failure::Failed));
        } else if cancelled {
            pick.answer = Some(Ok(None));
        }
        pick.settle(ui.ctx());
    }
}

impl ScreenPick {
    /// No pick.
    pub fn new() -> Self {
        Self::default()
    }

    /// Waits over the app's windows with the painted eyedropper and captures when the pointer leaves; Escape (the
    /// host's [`cancel`](Self::cancel)), focus loss or a second arm ends it. While it waits the host may sample its own
    /// content under a click and [`answer`](Self::answer) it. Nothing happens while a pick runs or waits for its
    /// capture.
    pub fn arm(&mut self, owner: impl Hash) {
        if self.owner.is_some() || self.request.is_some() {
            return;
        }
        self.armed = match self.armed {
            Some(_) => None,
            None => {
                // The new pick belongs to the target of the next tick.
                self.target = None;
                Some(Self::key(owner))
            }
        };
    }

    /// Completes a pick of `owner` with a host sample `color`, as a capture would: [`take`](Self::take) gives it to
    /// the owner and the capture windows close. A pick of another owner is left alone.
    pub fn answer(&mut self, owner: impl Hash, color: Srgba) {
        if self.armed().is_some_and(|key| key == Self::key(owner)) {
            self.answer_armed(color);
        }
    }

    /// The key of the pick that is armed or runs, if one does: the host routes its own clicks to it.
    pub fn armed(&self) -> Option<u64> {
        self.armed.or(self.owner)
    }

    /// Completes whatever pick is armed or runs with `color` and returns true when one was, for a host that holds
    /// only the [`armed`](Self::armed) key.
    pub fn answer_armed(&mut self, color: Srgba) -> bool {
        if let Some(armed) = self.armed.take() {
            // An armed pick has no capture yet: it completes as a capture that answered at once.
            self.owner = Some(armed);
        } else if self.owner.is_none() {
            return false;
        }
        self.answer = Some(Ok(Some(color)));
        // The capture windows' images leave the store in the next tick, which has the context.
        self.conclude();
        true
    }

    /// The key `owner` is known by, as [`armed`](Self::armed) reports it.
    pub fn key(owner: impl Hash) -> u64 {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        owner.hash(&mut hasher);
        hasher.finish()
    }

    /// Asks for a pick for `owner`; nothing happens while another pick runs, waits for its capture or is armed.
    pub fn start(&mut self, owner: impl Hash) {
        if self.owner.is_none() && self.request.is_none() && self.armed.is_none() {
            self.request = Some(Self::key(owner));
        }
    }

    /// Runs the pick for one pass: starts the requested capture through the platform, waking the app when it
    /// finishes, and settles the answer. `target` identifies the window the pick belongs to: a pick whose target
    /// changed is cancelled.
    pub fn tick(&mut self, ctx: &Context, target: u64) {
        let scale = ctx.native_pixels_per_point().unwrap_or(1.0);
        let repaint = ctx.clone();
        self.tick_with(ctx, target, &|| {
            let repaint = repaint.clone();
            Box::new(screen::capture(scale, Wake::new(move || repaint.request_repaint())))
        });
    }

    /// [`tick`](Self::tick) with the capture `start` makes, for stories and tests.
    pub fn tick_with(&mut self, ctx: &Context, target: u64, start: &dyn Fn() -> Box<dyn CaptureSource>) {
        // A pick answered before its first tick (an armed pick the host answered at once) has no target yet and keeps
        // its colour.
        if self.completed.is_some() && self.target.is_some_and(|completed_for| completed_for != target) {
            self.completed = None;
        }
        if std::mem::take(&mut self.drop_captures) {
            capture::store(ctx).clear(ctx);
        }
        // An armed pick takes the target of its first tick and is cancelled when the target changes, as a running pick
        // is below.
        if self.armed.is_some() && self.target.is_some_and(|armed_for| armed_for != target) {
            self.armed = None;
        }
        if let Some(armed) = self.armed {
            // Both facts are per-window records the OS fills (enter, leave and focus events), not this pass's
            // events, so a second pass of the frame reads them as the first did; the first pass that starts the
            // capture also clears `armed`, so the second starts nothing.
            self.target = Some(target);
            if !WindowHost::of(ctx).any_focused() {
                self.armed = None;
            } else if !pointer::over_any_window(ctx) && pointer::held_in_any_window(ctx).is_empty() {
                // The pointer on a window's edge pixel is still over it; one pixel out the OS reports it gone.
                self.armed = None;
                self.request = Some(armed);
            }
        }
        if let Some(owner) = self.request.take() {
            self.completed = None;
            self.notice = None;
            self.source = Some(start());
            self.owner = Some(owner);
            self.target = Some(target);
            self.zoom = LOUPE_ZOOM.1;
            self.generation = self.generation.wrapping_add(1);
        }
        if self.owner.is_none() {
            return;
        }
        if self.target != Some(target) {
            self.answer = Some(Ok(None));
        }
        if self.answer.is_none()
            && let Some(result) = self.source.as_ref().and_then(|source| source.poll())
        {
            self.source = None;
            self.answer = Some(match result {
                Ok(Capture::Color([r, g, b])) => Ok(Some(Srgba::rgb(r, g, b))),
                Ok(Capture::Images(images)) => match images.into_iter().map(Snapshot::new).collect::<Result<Vec<_>, _>>() {
                    Ok(images) if !images.is_empty() => match self.release.take() {
                        Some(release) => sample_release(&images, release, Os::current()).map_err(Failure::Failed),
                        None => {
                            self.images = images;
                            return;
                        }
                    },
                    Ok(_) => Err(Failure::NothingCaptured),
                    Err(SnapshotError::Invalid) => Err(Failure::InvalidCapture),
                    Err(SnapshotError::NotRgb) => Err(Failure::NotRgb),
                    Err(SnapshotError::Profile(reason)) => Err(Failure::Failed(reason)),
                },
                Err(ScreenError::Cancelled) => Ok(None),
                Err(ScreenError::Denied) => Err(Failure::Denied),
                Err(ScreenError::Unsupported) => {
                    self.unsupported = true;
                    Err(Failure::Unsupported)
                }
                Err(ScreenError::Failed(reason)) => Err(Failure::Failed(reason)),
            });
        }
        self.settle(ctx);
    }

    /// Ends the pick with the answer it has, and drops the images of capture windows that closed.
    fn settle(&mut self, ctx: &Context) {
        if self.conclude() {
            craft_ui::runtime::frame::request_repaint(ctx);
        }
        if std::mem::take(&mut self.drop_captures) {
            capture::store(ctx).clear(ctx);
        }
    }

    /// Ends the pick with the answer it has; true when it had one. The captured images are dropped from the store by
    /// the next [`settle`](Self::settle).
    fn conclude(&mut self) -> bool {
        let Some(answer) = self.answer.take() else { return false };
        let owner = self.owner.take();
        self.source = None;
        self.release = None;
        self.drop_captures |= !self.images.is_empty();
        self.images.clear();
        match answer {
            Ok(Some(color)) => self.completed = owner.map(|owner| (owner, color)),
            Ok(None) => {}
            Err(notice) => self.notice = Some(notice),
        }
        true
    }

    /// Whether a pick is armed, runs or waits for its capture; the picker's button is disabled meanwhile.
    pub fn busy(&self) -> bool {
        self.armed.is_some() || self.owner.is_some() || self.request.is_some()
    }

    /// Whether the platform can capture the screen (`caps` are the shell's) and has not said it cannot.
    pub fn available(&self, caps: Caps) -> bool {
        caps.contains(Caps::SCREEN_CAPTURE) && !self.unsupported
    }

    /// Cancels an armed, running or requested pick: Esc, a closed capture window and a right-click all end here.
    pub fn cancel(&mut self) {
        self.armed = None;
        if self.owner.is_some() {
            self.answer = Some(Ok(None));
        } else {
            self.request = None;
            self.release = None;
        }
    }

    /// The colour `owner` picked, once. Only the owner takes it.
    pub fn take(&mut self, owner: impl Hash) -> Option<Srgba> {
        let key = Self::key(owner);
        if self.completed.as_ref().is_some_and(|(id, _)| *id == key) { self.completed.take().map(|(_, color)| color) } else { None }
    }

    /// A capture failure, once, as a status message worded with `words`.
    pub fn take_status(&mut self, words: &ScreenPickerWords) -> Option<StatusMessage> {
        let text = match self.notice.take()? {
            Failure::NothingCaptured => words.nothing_captured.clone(),
            Failure::InvalidCapture => words.invalid_capture.clone(),
            Failure::NotRgb => words.not_rgb_profile.clone(),
            Failure::Denied => words.denied.clone(),
            Failure::Unsupported => words.unsupported.clone(),
            Failure::Failed(reason) => Label::from(words.failed.fill(&[("reason", reason.as_str())])),
        };
        Some(StatusMessage::new(text).tone(Tone::Bad))
    }

    /// The profile of the monitor the app's own windows show on: a frame sampled during a held drag converts from it
    /// to sRGB.
    pub fn set_monitor(&mut self, monitor: &Profile) {
        let hash = monitor.content_hash();
        if self.monitor.as_ref().is_some_and(|(known, _)| *known == hash) {
            return;
        }
        let back = if monitor.same_colors(Builtin::Srgb.profile()) {
            None
        } else {
            Transform::new(monitor, Builtin::Srgb.profile(), Intent::RelativeColorimetric, true).ok().map(Arc::new)
        };
        self.monitor = Some((hash, back));
    }

    /// Follows the picker button's press for `owner`: a click starts the capture; a held drag inside the app's windows
    /// samples the app's last frame each pass (the colour returned); a release inside takes the colour under it, and
    /// a release outside the app's windows starts the capture.
    pub fn hold(&mut self, ctx: &Context, owner: impl Hash, gesture: ScreenPickGesture) -> Option<Srgba> {
        let key = Self::key(&owner);
        if self.busy() {
            self.hold = None;
            return None;
        }
        let (at, released) = match gesture {
            ScreenPickGesture::Held { at } => (at, false),
            ScreenPickGesture::Released { at } => (at, true),
            _ => {
                self.hold = None;
                self.start(owner);
                return None;
            }
        };
        let windows = WindowHost::of(ctx);
        // The frame is measured and shot in the same viewport, so a pick inside a child window samples that window.
        let viewport = windows.current();
        let Some(size) = windows.screenshot_facts(viewport) else {
            self.hold = None;
            return None;
        };
        let inside = at.x >= 0.0 && at.y >= 0.0 && at.x < size.size_points.x && at.y < size.size_points.y;
        let back = self.monitor.as_ref().and_then(|(_, back)| back.clone());
        let hold = self.hold.get_or_insert_with(|| Hold { owner: key, slot: None, frame: None });
        if hold.owner != key {
            *hold = Hold { owner: key, slot: None, frame: None };
        }
        if let Some(Ok(frame)) = hold.slot.as_ref().and_then(ScreenshotSlot::take) {
            hold.frame = Some(frame);
            hold.slot = None;
        }
        let sampled = hold.frame.as_ref().filter(|_| inside).and_then(|frame| sample_frame(frame, size.pixels_per_point, at, back.as_deref()));
        if !released {
            if hold.slot.is_none() {
                hold.slot = Some(windows.screenshot(viewport, FRAME_BYTES));
            }
            craft_ui::runtime::frame::request_repaint(ctx);
            return sampled;
        }
        self.hold = None;
        if !inside {
            // A window with no reported position (a host with no desktop) sits at the desktop's origin.
            let window = ctx.input(|input| input.viewport().inner_rect).map_or(Pos2::ZERO, |inner| inner.min);
            self.start(owner);
            if self.request.is_some() {
                // The window's rect and the pointer are both in the viewport's points, the window's pixels over its
                // native scale times the interface zoom. The pointer sits on a whole pixel of the window's grid, and the
                // product of its points and the scale can land just under it, so round before a capture truncates it.
                let at = ((window.to_vec2() + at.to_vec2()) * size.pixels_per_point).to_pos2();
                let at = Pos2::new(at.x.round(), at.y.round());
                self.release = Some(Release { at, scale: size.pixels_per_point / size.zoom });
            }
        }
        sampled
    }
}

/// The colour under `release` on `os`: the pixel of the captured monitor that holds it, converted from the monitor's
/// profile to sRGB. `Ok(None)` when no captured monitor holds it.
///
/// The monitor is found in the space its window system lays the monitors out in, where they do not overlap. macOS lays
/// them out in points, and a capture's origin there is its position in points times its own scale, so with monitors at
/// different scales the pixel rects overlap: the release, taken to points and then to each monitor's own scale, falls
/// inside a monitor's rect only where it falls inside that monitor's points rect. Elsewhere the monitors tile the
/// desktop in physical pixels, which a release is in already.
fn sample_release(images: &[Snapshot], release: Release, os: Os) -> Result<Option<Srgba>, String> {
    let scale = if release.scale.is_finite() && release.scale > 0.0 { release.scale } else { 1.0 };
    let pixel = |snapshot: &Snapshot| {
        let image = &snapshot.image;
        let at = match os {
            Os::Mac => release.at * (image.scale / scale),
            _ => release.at,
        };
        let (x, y) = (at.x - image.origin[0] as f32, at.y - image.origin[1] as f32);
        let [w, h] = image.size.map(|n| n as f32);
        ((0.0..w).contains(&x) && (0.0..h).contains(&y)).then_some((x as usize, y as usize))
    };
    images.iter().find_map(|snapshot| pixel(snapshot).map(|(x, y)| snapshot.sample(x, y))).transpose()
}

/// The colour of `image` under `at` (points of the viewport), converted with `back` when the monitor is not sRGB.
fn sample_frame(image: &egui::ColorImage, pixels_per_point: f32, at: Pos2, back: Option<&Transform>) -> Option<Srgba> {
    let [w, h] = image.size;
    // A point left of or above the frame, or not a number, would cast to pixel 0; it is outside.
    if !(at.x >= 0.0 && at.y >= 0.0) {
        return None;
    }
    let (x, y) = ((at.x * pixels_per_point) as usize, (at.y * pixels_per_point) as usize);
    if x >= w || y >= h {
        return None;
    }
    let c = image.pixels.get(y * w + x)?;
    let mut rgb = [c.r(), c.g(), c.b()].map(|v| f32::from(v) / 255.0);
    if let Some(back) = back {
        back.apply(&mut rgb, 3).ok()?;
    }
    Some(Srgba::from_rgb_array(rgb.map(|v| v.clamp(0.0, 1.0))))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use craft_ui::testing::trial;

    /// The app's frame is in physical pixels: a point at a display scale of 2 reads the pixel at twice its
    /// coordinates, not the one at its point coordinates, and a point off the frame or not a number reads nothing.
    #[trial]
    fn the_pixel_under_a_point_is_sampled_at_the_display_scale() {
        let marked = Color32::from_rgb(10, 20, 30);
        let mut image = egui::ColorImage::filled([4, 2], Color32::BLACK);
        image.pixels[4 + 3] = marked;
        let at = Pos2::new(1.6, 0.6);
        let scaled = sample_frame(&image, 2.0, at, None).expect("a point inside the frame");
        assert_eq!(scaled, Srgba::from_rgb_array([10.0, 20.0, 30.0].map(|v: f32| v / 255.0)), "pixel (3, 1) at scale 2");
        assert_ne!(sample_frame(&image, 1.0, at, None), Some(scaled), "at scale 1 the same point reads another pixel");
        for outside in [Pos2::new(-0.1, 0.0), Pos2::new(2.0, 0.0), Pos2::new(0.0, 1.0), Pos2::new(f32::NAN, 0.0)] {
            assert_eq!(sample_frame(&image, 2.0, outside, None), None, "{outside:?}");
        }
    }

    /// A capture of `size` pixels at `origin`, `scale` pixels per point, whose pixel (x, y) is (x, y, `tag`) in the
    /// low bits, so a sample tells the monitor and the pixel apart.
    fn monitor(origin: [i32; 2], size: [u32; 2], scale: f32, tag: u8) -> Snapshot {
        let rgba = (0..size[1]).flat_map(|y| (0..size[0]).flat_map(move |x| [(x % 251) as u8, (y % 251) as u8, tag, 255])).collect();
        let image = ScreenImage { origin, size, scale, rgba: Arc::new(rgba), icc_profile: None, name: format!("monitor {tag}") };
        Snapshot::new(image).unwrap_or_else(|_| panic!("a valid capture"))
    }

    fn color(snapshot: &Snapshot, x: usize, y: usize) -> Option<craft_theme::Srgba> {
        snapshot.sample(x, y).ok()
    }

    /// A 4K display at scale 2 at the desktop's origin, and a portrait display at scale 1 to its right and 548 points
    /// above its top, as macOS reports them: origins in points times each one's own scale. The portrait display's
    /// pixel rect overlaps the 4K one's below its top 548 rows. A release on either display, from a window on either,
    /// picks the pixel under it on that display. Guards a lookup in desktop pixels, which read the 4K display there.
    #[trial]
    fn on_macos_a_release_picks_its_own_display_where_pixel_rects_of_mixed_scales_overlap() {
        let images = [monitor([0, 0], [3840, 2160], 2.0, 1), monitor([1920, -548], [1200, 1920], 1.0, 2)];
        let (side, main) = (&images[1], &images[0]);
        // The point (2400, 100) is on the portrait display, 480 across and 648 down from its corner.
        for scale in [2.0, 1.0] {
            let release = Release { at: pos2(2400.0, 100.0) * scale, scale };
            let picked = sample_release(&images, release, Os::Mac);
            assert_eq!(picked, Ok(color(side, 480, 648)), "from a window at scale {scale}");
            assert_ne!(picked, Ok(color(main, 2400, 100)), "not the 4K display's pixel at those coordinates");
        }
        // The point (1000, 500) is on the 4K display, pixel (2000, 1000).
        for scale in [2.0, 1.0] {
            let release = Release { at: pos2(1000.0, 500.0) * scale, scale };
            assert_eq!(sample_release(&images, release, Os::Mac), Ok(color(main, 2000, 1000)), "from a window at scale {scale}");
        }
        // Above the 4K display and left of the portrait one: on no display.
        let release = Release { at: pos2(1000.0, -100.0), scale: 1.0 };
        assert_eq!(sample_release(&images, release, Os::Mac), Ok(None));
    }

    /// A display at scale 1 and one at scale 2 to its right, tiling the desktop in pixels as Windows and X11 report
    /// them; in their own points they would overlap. A release, from a window on either, picks the pixel under it.
    /// Guards a lookup in points on every system, which reads the scale 1 display under part of the scale 2 one.
    #[trial]
    fn elsewhere_a_release_picks_the_display_whose_pixels_hold_it() {
        let images = [monitor([0, 0], [1920, 1080], 1.0, 1), monitor([1920, 0], [3840, 2160], 2.0, 2)];
        for os in [Os::Windows, Os::Linux] {
            for scale in [1.0, 2.0] {
                let release = Release { at: pos2(2000.0, 100.0), scale };
                assert_eq!(sample_release(&images, release, os), Ok(color(&images[1], 80, 100)), "{os:?}, from a window at scale {scale}");
            }
        }
    }
}
