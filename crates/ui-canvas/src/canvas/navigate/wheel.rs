//! Wheel and pinch navigation as pure rules: a pass's wheel share is classified into a [`WheelAction`] and applied to
//! a [`CanvasView`].
//!
//! The share comes from the wheel service; nothing here reads input. A [`Canvas`](crate::canvas::Canvas) given a view
//! reads its share with these rules and applies it to the view it reports; a wheel zoom follows the wheel at once,
//! with no ease.

use super::{NavigationOptions, WheelScheme};
use craft_behavior::canvas::zoom;
use craft_behavior::kurbo::{Point, Rect as DocRect, Size};
use craft_behavior::{CanvasView, GESTURE_GAP, Wheel, WheelNotch, WheelSource, WheelUnit, ZoomScheme};
use craft_keymap::{Mods, Platform};
use egui::{Pos2, Vec2};

/// What the wheel or a pinch does to the view this pass.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum WheelAction {
    /// Multiply the zoom by this factor about the pointer (1.1 a notch).
    Zoom(f64),
    /// Step this many ladder rungs about the pointer (positive in, negative out).
    SnapZoom(i32),
    /// Move the image by this many screen points: the content follows the delta.
    Pan(Vec2),
    /// Page the view up or down by this many notches, whose wheel line in points is the second value: one page
    /// is the canvas's height less that line, so a page leaves one line of the page before it in sight. A page is a
    /// screen distance, like a pan, so it holds at every zoom.
    Page(f32, f32),
}

impl WheelAction {
    /// The zoom the other way; a pan unchanged.
    fn inverted(self) -> Self {
        match self {
            WheelAction::Zoom(factor) => WheelAction::Zoom(1.0 / factor),
            WheelAction::SnapZoom(steps) => WheelAction::SnapZoom(-steps),
            pan @ WheelAction::Pan(_) => pan,
            WheelAction::Page(notches, line) => WheelAction::Page(notches, line),
        }
    }
}

/// One pass of wheel input over the canvas: the wheel share without the service's bookkeeping.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct WheelInput {
    /// Scroll in points, content direction.
    pub scroll: Vec2,
    /// The pinch factor; 1 for none.
    pub zoom: f32,
    /// The modifiers held.
    pub mods: Mods,
    /// Points per zoom notch.
    pub notch: f32,
    /// The OS, which decides where the Control key is among the modifiers.
    pub os: Platform,
    /// The unit the device reported: `Line` for a wheel with notches, `Point` for a trackpad or a smooth scroll,
    /// `Page` for a device that counts whole pages.
    pub unit: WheelUnit,
    /// The pinch factor of a two-finger touch; 1 for none.
    pub touch_zoom: f32,
    /// The trackpad's rotation, in radians.
    pub rotation: f32,
    /// The twist of a two-finger touch, in radians.
    pub touch_rotation: f32,
    /// The pan of a multi-finger touch, in points.
    pub touch_pan: Vec2,
    /// The wheel motion that arrived as `zoom` under the zoom modifier, in wheel lines ([`Wheel::zoom_lines`]).
    pub zoom_lines: Vec2,
    /// The taker's wheel line, in points.
    pub line: f32,
    /// Fingers on a trackpad or its momentum sent the motion.
    pub fingers: bool,
}

impl WheelInput {
    /// The input of `wheel` for a taker whose wheel line is `line` points, on `os`. A line is one zoom notch; a
    /// device that scrolls in points zooms a notch every default line ([`WheelNotch::DEFAULT`]), whatever the taker's
    /// line.
    pub fn of(wheel: &Wheel, line: f32, os: Platform) -> Self {
        let notch = if wheel.unit == WheelUnit::Line { line } else { WheelNotch::DEFAULT.points(0.0) };
        WheelInput {
            scroll: wheel.scroll,
            zoom: wheel.zoom,
            mods: wheel.mods,
            notch,
            os,
            unit: wheel.unit,
            touch_zoom: wheel.touch_zoom,
            rotation: wheel.rotation,
            touch_rotation: wheel.touch_rotation,
            touch_pan: wheel.touch_pan,
            zoom_lines: wheel.zoom_lines,
            line,
            fingers: wheel.source.fingers(),
        }
    }

    /// The scroll along the wheel's axis whichever one the device reported it on (some systems send a modified wheel
    /// sideways).
    fn along(&self) -> f32 {
        self.scroll.x + self.scroll.y
    }
}

/// Mouse wheel and trackpad navigation, as in Photoshop:
///
/// - The wheel scrolls up and down; Shift + wheel scrolls sideways. Cmd/Ctrl + wheel zooms (the zoom modifier's
///   wheel arrives as a zoom factor), or scrolls sideways by whole notches with
///   [`NavigationOptions::ctrl_wheel_sideways`].
/// - With [`NavigationOptions::alt_wheel_sideways`], Alt + vertical wheel without Ctrl/Cmd or Shift scrolls
///   sideways instead of the zoom below (or the vertical scroll under `Zoom` and `Acrobat`).
/// - Shift + wheel pages the view up or down by its height less one line (production's #12029). macOS keeps Shift + wheel sideways, where the system reports it that
///   way itself, and so does a device that reports its scroll as points rather than notches.
/// - Alt + wheel zooms about the pointer, 1.1 a notch; Shift + Alt + wheel steps the ladder. Alt with the Control
///   key is the same zoom: on macOS Control may join it, elsewhere Ctrl (cmd) without Shift (production's #10488).
/// - A wheel line pans the canvas [`NavigationOptions::wheel_line`] points; a zoom is one notch a line whatever the
///   wheel line.
/// - [`WheelScheme::Zoom`] (Zoom with Scroll Wheel) swaps them: the wheel zooms, Alt + wheel scrolls, Shift + wheel
///   steps the ladder. On Windows and Linux, whole Ctrl mouse-wheel lines follow these zoom gestures too.
/// - [`WheelScheme::Acrobat`]: Cmd/Ctrl + wheel zooms about the pointer, [`WheelScheme::ACROBAT_NOTCH`] a line;
///   Shift + wheel scrolls sideways; there is no ladder step.
/// - A trackpad pinch zooms about the pointer (Zoom with Trackpad Pinch).
/// - A trackpad rotation turns the view about the pointer, and a twist of touch fingers about their middle, once the
///   gesture has turned 5° (Rotate View with Trackpad).
///
/// That is [`WheelScheme::Scroll`]. Under [`WheelScheme::Document`], a document editor's scheme:
///
/// - The wheel scrolls up and down; Shift + wheel scrolls sideways.
/// - Ctrl or Cmd + wheel (without Alt) steps the zoom ladder one rung a notch about the pointer.
/// - A pinch zooms as in the Photoshop scheme; Zoom with Scroll Wheel does not apply.
///
/// The value keeps the part of a ladder-step notch a trackpad has not finished, so slow scrolling still steps.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct WheelNavigation {
    residual: f32,
    /// The running gesture had zoom-modifier motion finer than a whole notch, or from a trackpad.
    fine_zoom: bool,
    /// When the last pass with zoom-modifier wheel motion came, in seconds.
    last_zoom_wheel: Option<f64>,
    /// Separate from the broad sideways option: raw scroll carriers can contain fine motion too.
    fine_page_wheel: bool,
    last_page_wheel: Option<f64>,
    /// The trackpad's latest rotation gesture.
    turn: Option<TurnGesture>,
    /// The running twist of touch fingers, apart from the trackpad's: fingers that rest on a touch screen report small
    /// twists between the trackpad's rotations.
    twist: Option<TurnGesture>,
    /// The frame of the last [`follow_touch_turn`](Self::follow_touch_turn).
    followed_in: u64,
}

/// A rotation of the trackpad or a twist of touch fingers, as [`WheelNavigation::turn`] has read it so far.
#[derive(Clone, Copy, Debug, PartialEq)]
struct TurnGesture {
    /// The degrees it turned in all, clockwise on screen.
    total: f64,
    /// When its last rotation came, in seconds.
    last: f64,
    /// It has left the dead zone.
    turning: bool,
    /// The document's nearest point where the gesture first turned the view from off the document, about which the rest
    /// of it turns: each step moves the point nearest the pointer along the document's edge.
    about: Option<Point>,
}

impl WheelNavigation {
    /// The zoom factor of one wheel notch.
    pub const NOTCH: f64 = 1.1;

    /// The most ladder steps one pass takes.
    const MOST_STEPS: f32 = 10.0;

    /// Whether the running wheel gesture, as [`note_pass`](Self::note_pass) has read it so far, had motion finer than
    /// a whole line: lines that are not whole, a raw event finer than a line, or fingers.
    pub(crate) fn fine_gesture(&self) -> bool {
        self.fine_page_wheel
    }

    /// Notes that `wheel` came at `now`, in seconds: zoom-modifier wheel motion more than [`GESTURE_GAP`] after the
    /// last such motion starts a new gesture, which forgets whether the previous one had motion finer than a notch.
    /// Fine events in this pass count before their lines were summed (`Wheel::zoom_fine`).
    pub fn note_pass(&mut self, wheel: &Wheel, now: f64) {
        let lines = if wheel.zoom_lines != Vec2::ZERO { wheel.zoom_lines } else { wheel.lines };
        if now.is_finite() && (lines != Vec2::ZERO || wheel.zoom_fine || wheel.scroll_fine) {
            if self.last_page_wheel.is_none_or(|last| !(0.0..=GESTURE_GAP).contains(&(now - last))) {
                self.fine_page_wheel = false;
            }
            self.last_page_wheel = Some(now);
            self.fine_page_wheel |= wheel.zoom_fine
                || wheel.scroll_fine
                || wheel.source.fingers()
                || !lines.is_finite()
                || lines.x.fract() != 0.0
                || lines.y.fract() != 0.0;
        }
        if (wheel.zoom_lines == Vec2::ZERO && !wheel.zoom_fine) || !now.is_finite() {
            return;
        }
        if self.last_zoom_wheel.is_none_or(|last| !(0.0..=GESTURE_GAP).contains(&(now - last))) {
            self.fine_zoom = false;
        }
        self.last_zoom_wheel = Some(now);
        self.fine_zoom |= wheel.zoom_fine;
    }

    /// The view change for `wheel`, given to a taker whose wheel line is `line` points, on `os`, under `options`, if
    /// any. For the viewport-sized Ctrl+Shift wheel pan, use [`Self::read_for_view`].
    pub fn read(&mut self, wheel: &Wheel, line: f32, os: Platform, options: &NavigationOptions) -> Option<WheelAction> {
        self.fine_zoom |= wheel.zoom_fine;
        self.classify(WheelInput::of(wheel, line, os), options)
    }

    /// Reads `wheel` for `view`, using its width for a Ctrl+Shift wheel pan. Under Scroll on Windows/Linux,
    /// `ctrl_shift_wheel_pages` independently enables this gesture for a discrete vertical mouse wheel.
    /// `ctrl_wheel_sideways` alone, horizontal wheels, macOS, trackpads, fine gestures and other modifiers keep the
    /// action from [`Self::read`].
    pub fn read_for_view(&mut self, wheel: &Wheel, line: f32, os: Platform, options: &NavigationOptions, view: &CanvasView) -> Option<WheelAction> {
        let action = self.read(wheel, line, os, options);
        let width = view.rect.width();
        // Win/Linux usually cannot identify a physical wheel, so whole vertical Line events with an unknown source
        // count too. Read the actual carrier: the service may route Ctrl+wheel through zoom, or leave it as scroll.
        let lines = if wheel.zoom_lines != Vec2::ZERO { wheel.zoom_lines } else { wheel.lines };
        self.fine_page_wheel |=
            wheel.zoom_fine || wheel.scroll_fine || wheel.source.fingers() || !lines.is_finite() || lines.x.fract() != 0.0 || lines.y.fract() != 0.0;
        let narrow_page = options.ctrl_shift_wheel_pages
            // A modifier wheel contributes to zoom too; only explicit pinch provenance excludes this pass.
            && !wheel.pinch_zoom
            && !self.fine_page_wheel
            && !wheel.zoom_fine
            && matches!(wheel.source, WheelSource::Unknown | WheelSource::Wheel)
            && wheel.unit == WheelUnit::Line
            && wheel.zoom_lines.x == 0.0
            && wheel.lines.x == 0.0
            && lines.y.is_finite()
            && lines.y != 0.0
            && lines.y.fract() == 0.0
            && wheel.touch_zoom == 1.0
            && wheel.touch_pan == Vec2::ZERO
            && wheel.touch_rotation == 0.0
            && wheel.rotation == 0.0;
        if narrow_page
            && options.wheel == WheelScheme::Scroll
            && matches!(os, Platform::Windows | Platform::Linux)
            && (wheel.mods.cmd || wheel.mods.ctrl)
            && wheel.mods.shift
            && !wheel.mods.alt
            && width.is_finite()
        {
            // A viewport narrower than the overlap must not reverse the wheel's direction.
            let page = (width - 16.0).max(0.0);
            return Some(WheelAction::Pan(Vec2::new(lines.y * page, 0.0)));
        }
        action
    }

    /// The degrees a rotation gesture turns before it turns the view: 5, less what rounding takes off a device's `f32`
    /// radians.
    const TURN_DEAD_ZONE: f64 = 5.0 - 1e-6;

    /// The degrees, clockwise on screen, that `input`'s [`rotation`](Self::rotation) turns the view at `now`, in
    /// seconds. A gesture turns nothing until it has turned 5° in all, so a pinch that twists a little only zooms. It
    /// then turns the view by all of it, and by each later rotation as it comes. A trackpad's gesture ends
    /// [`GESTURE_GAP`] after its last rotation. A gesture of `touch` fingers lasts until they lift
    /// ([`follow_touch_turn`](Self::follow_touch_turn)).
    pub(crate) fn turn(&mut self, input: &WheelInput, touch: bool, options: &NavigationOptions, now: f64) -> Option<f64> {
        let degrees = Self::rotation(input, options)?;
        let runs = |turn: &TurnGesture| touch || (0.0..=GESTURE_GAP).contains(&(now - turn.last));
        let gesture = self.turn_of(touch);
        let mut turn = gesture.filter(runs).unwrap_or(TurnGesture { total: 0.0, last: now, turning: false, about: None });
        turn.total += degrees;
        turn.last = now;
        let by = if turn.turning {
            Some(degrees)
        } else {
            turn.turning = turn.total.abs() >= Self::TURN_DEAD_ZONE;
            turn.turning.then_some(turn.total)
        };
        *gesture = Some(turn);
        by
    }

    /// The rotation gesture of `touch` fingers, or the trackpad's.
    const fn turn_of(&mut self, touch: bool) -> &mut Option<TurnGesture> {
        if touch { &mut self.twist } else { &mut self.turn }
    }

    /// The screen point the running gesture turns `view` about, with the middle of its `touch` fingers, or the pointer
    /// for a trackpad, at `at`: `at` where a factor zoom would anchor there, else the document's point nearest it as the
    /// gesture first turned the view.
    pub(crate) fn turn_anchor(&mut self, view: &CanvasView, at: Pos2, touch: bool, document: DocRect, options: &NavigationOptions) -> Pos2 {
        let nearest = Self::factor_anchor(view, at, document, options);
        match self.turn_of(touch) {
            Some(turn) if nearest != at => view.to_screen(*turn.about.get_or_insert_with(|| view.to_doc(nearest))),
            _ => nearest,
        }
    }

    /// Ends the rotation gesture of touch fingers unless they are still `down` in frame `frame_nr`. A canvas that missed
    /// a frame (another tab showed) did not see whether they lifted, so that ends the gesture too. Called once a pass.
    pub(crate) fn follow_touch_turn(&mut self, down: bool, frame_nr: u64) {
        let missed = frame_nr > self.followed_in.saturating_add(1);
        self.followed_in = frame_nr;
        if missed || !down {
            self.twist = None;
        }
    }

    /// The degrees `input` adds to a rotation gesture: the trackpad's with `trackpad_rotate`, the fingers' twist with
    /// `touch_gestures`; `None` for none. A canvas turns its view by them only once the gesture has turned 5°.
    /// The trackpad's rotation wins when the trackpad and the fingers both report one.
    pub fn rotation(input: &WheelInput, options: &NavigationOptions) -> Option<f64> {
        if !options.trackpad_rotate {
            return None;
        }
        let radians = if input.rotation != 0.0 {
            input.rotation
        } else if options.touch_gestures {
            input.touch_rotation
        } else {
            return None;
        };
        (radians.is_finite() && radians != 0.0).then(|| f64::from(radians).to_degrees())
    }

    /// Whether `mods` make the Alt zoom gesture on `os`: Alt, with the Control key allowed, which is `ctrl` on macOS
    /// (⌘ keeps the wheel out of it) and `cmd` elsewhere, where Shift with it keeps the wheel a scroll.
    fn alt_gesture(mods: Mods, os: Platform) -> bool {
        mods.alt && (!mods.cmd || (!os.is_mac() && !mods.shift))
    }

    /// The sideways pan of a Cmd/Ctrl mouse wheel under [`NavigationOptions::ctrl_wheel_sideways`]: whole wheel lines
    /// that arrived as a zoom, without Alt, under the Scroll or Zoom scheme, and not from a trackpad. A trackpad's
    /// motion and lines finer than a whole notch still zoom, and so does the rest of a gesture that had such motion (a
    /// touchpad pinch whose driver rounds some steps to whole notches). Each line pans one wheel line of `input.line`
    /// points.
    fn sideways_zoom_wheel(&mut self, input: &WheelInput, options: &NavigationOptions) -> Option<Vec2> {
        let lines = input.zoom_lines.x + input.zoom_lines.y;
        if lines == 0.0 {
            return None;
        }
        self.fine_zoom |= input.fingers || !(lines.is_finite() && lines.fract() == 0.0);
        let fine_zoom = self.fine_zoom;
        let scheme = matches!(options.wheel, WheelScheme::Scroll | WheelScheme::Zoom);
        if !options.ctrl_wheel_sideways || !scheme || fine_zoom || input.mods.alt || !(input.mods.cmd || input.mods.ctrl) {
            return None;
        }
        let line = if input.line.is_finite() && input.line > 0.0 { input.line } else { return None };
        Some(Vec2::new(lines * line, 0.0))
    }

    /// The view change for one pass of `input` under `options`, if any. Under
    /// [`invert_wheel_zoom`](NavigationOptions::invert_wheel_zoom) every zoom (the pinch, a line's factor and the
    /// ladder steps) runs the other way; a pan never does.
    pub fn classify(&mut self, input: WheelInput, options: &NavigationOptions) -> Option<WheelAction> {
        let action = self.classify_upright(input, options);
        if options.invert_wheel_zoom { action.map(WheelAction::inverted) } else { action }
    }

    /// [`classify`](Self::classify) before `invert_wheel_zoom`.
    fn classify_upright(&mut self, mut input: WheelInput, options: &NavigationOptions) -> Option<WheelAction> {
        let notch = if input.notch.is_finite() && input.notch > 0.0 { input.notch } else { 1.0 };
        let modifier_wheel = input.mods.cmd || input.mods.ctrl;
        let ctrl_zooms = options.wheel == WheelScheme::Zoom
            && matches!(input.os, Platform::Windows | Platform::Linux)
            && modifier_wheel
            && !input.mods.alt
            && !input.fingers
            && input.scroll.x == 0.0
            && input.zoom_lines.x == 0.0;
        let mut sideways = self.sideways_zoom_wheel(&input, options);
        if ctrl_zooms && !self.fine_zoom && input.zoom_lines.y != 0.0 {
            // egui's zoom modifier carries these notches outside `scroll`. Give them to the Zoom scheme's shared
            // factor and ladder rules, so Ctrl+Shift reaches the ladder and a notch uses that scheme's 1.1 factor.
            input.scroll.y += input.zoom_lines.y * notch;
            input.zoom = 1.0;
            sideways = None;
        }
        // The fingers' pinch counts only with Enable Gestures; the trackpad's whatever it says.
        let factor = input.zoom * if options.touch_gestures { input.touch_zoom } else { 1.0 };
        let pinch = factor.is_finite() && factor > 0.0 && factor != 1.0;
        // Zoom-modifier input left as a factor still zooms with Zoom with Trackpad Pinch off.
        if let Some(pan) = sideways {
            self.residual = 0.0;
            return Some(WheelAction::Pan(pan));
        }
        if pinch && (options.pinch_zooms || modifier_wheel) {
            self.residual = 0.0;
            return Some(WheelAction::Zoom(f64::from(factor)));
        }
        // Two fingers moving together pan before any modifier rule reads the pass; the content follows them.
        if options.touch_gestures && input.touch_pan != Vec2::ZERO && input.touch_pan.is_finite() {
            self.residual = 0.0;
            return Some(WheelAction::Pan(input.touch_pan));
        }
        let scroll_finite = input.scroll.x.is_finite() && input.scroll.y.is_finite();
        let plain = !input.mods.cmd && !input.mods.ctrl;
        // Alt with a vertical wheel scrolls sideways when asked, before the scheme's Alt zoom or scroll;
        // Alt with Ctrl/Cmd, Shift, a horizontal wheel and a pinch keep their rules.
        if options.alt_wheel_sideways
            && input.mods.alt
            && plain
            && !input.mods.shift
            && scroll_finite
            && input.scroll.x == 0.0
            && input.scroll.y != 0.0
        {
            self.residual = 0.0;
            return Some(WheelAction::Pan(Vec2::new(input.scroll.y, 0.0)));
        }
        // Whether the modifiers zoom, the zoom factor of one line, and whether Shift turns the zoom into ladder steps.
        let (zooms, line_factor, ladder) = match options.wheel {
            WheelScheme::Scroll => (Self::alt_gesture(input.mods, input.os), Self::NOTCH, true),
            WheelScheme::Zoom => ((plain || ctrl_zooms) && !input.mods.alt, Self::NOTCH, true),
            WheelScheme::Acrobat => (!plain, WheelScheme::ACROBAT_NOTCH, false),
            WheelScheme::Document => return self.classify_document(input, notch, scroll_finite),
        };
        if zooms && ladder && input.mods.shift {
            return scroll_finite.then(|| self.snap(input.along(), notch)).flatten().map(WheelAction::SnapZoom);
        }
        self.residual = 0.0;
        if zooms {
            let factor = line_factor.powf(f64::from(input.along() / notch));
            return (scroll_finite && factor.is_finite() && factor > 0.0 && factor != 1.0).then_some(WheelAction::Zoom(factor));
        }
        if !scroll_finite || input.scroll == Vec2::ZERO {
            return None;
        }
        // Shift alone on a wheel that reports notches pages the view in the Photoshop (Scroll) scheme (production's
        // #12029): the Zoom scheme took its ladder step above, and the Acrobat scheme keeps Shift sideways below, as
        // next pinned it. Cmd/Ctrl keeps the sideways scroll below; so does macOS, where the system already sends
        // Shift + wheel sideways, and so does any scroll the device reports across (a trackpad's points, a
        // pre-folded wheel), which the reference application was not measured with.
        if matches!(options.wheel, WheelScheme::Scroll)
            && input.mods.shift
            && !(input.mods.cmd || input.mods.ctrl || input.mods.alt)
            && input.unit == WheelUnit::Line
            && !input.os.is_mac()
            && input.scroll.x == 0.0
        {
            // The count comes from scroll over the line the taker reads with, so a taker of another line pages by its own notch.
            return Some(WheelAction::Page(input.scroll.y / notch, notch));
        }
        let sideways = (input.mods.shift || input.mods.cmd || input.mods.ctrl) && input.scroll.x == 0.0;
        let scroll = if sideways { Vec2::new(input.scroll.y, 0.0) } else { input.scroll };
        Some(WheelAction::Pan(scroll))
    }

    /// The Document scheme's wheel: Ctrl or Cmd without Alt steps whole ladder rungs (a trackpad's partial notches add
    /// up in the residual); Shift scrolls sideways; anything else scrolls. `plain` is not used for the zoom test because
    /// it excludes the very keys that zoom here. Every pass that does not zoom drops the residual, so a scroll between
    /// two half notches never completes a rung.
    fn classify_document(&mut self, input: WheelInput, notch: f32, scroll_finite: bool) -> Option<WheelAction> {
        let zooms = (input.mods.cmd || input.mods.ctrl) && !input.mods.alt;
        if zooms {
            return scroll_finite.then(|| self.snap(input.along(), notch)).flatten().map(WheelAction::SnapZoom);
        }
        self.residual = 0.0;
        if !scroll_finite || input.scroll == Vec2::ZERO {
            return None;
        }
        let sideways = input.mods.shift && input.scroll.x == 0.0;
        let scroll = if sideways { Vec2::new(input.scroll.y, 0.0) } else { input.scroll };
        Some(WheelAction::Pan(scroll))
    }

    /// The whole ladder steps `dy` points add to what was left over.
    fn snap(&mut self, dy: f32, notch: f32) -> Option<i32> {
        let total = self.residual + dy / notch;
        if !total.is_finite() {
            self.residual = 0.0;
            return None;
        }
        let steps = total.trunc().clamp(-Self::MOST_STEPS, Self::MOST_STEPS);
        self.residual = total - steps;
        (steps != 0.0).then_some(steps as i32)
    }

    /// Applies `action` to `view` with the pointer at `pointer`, for a document of `size` under `options`: a factor
    /// zoom anchors at [`zoom_anchor`](Self::zoom_anchor), a ladder step at the pointer, both clamped to the ladder; a
    /// pan moves the view; a page moves it up or down by the view's height less the action's wheel line
    /// ([`WheelAction::Page`]). At a zoom limit the view stays put. With Overscroll off the canvas clamps the result
    /// to the document. Returns whether the view changed.
    pub fn apply(
        view: &mut CanvasView,
        action: WheelAction,
        pointer: Pos2,
        size: Size,
        pixels_per_point: f32,
        scheme: &ZoomScheme,
        options: &NavigationOptions,
    ) -> bool {
        Self::apply_in(view, action, pointer, DocRect::new(0.0, 0.0, size.width, size.height), pixels_per_point, scheme, options)
    }

    /// [`apply`](Self::apply) for a document that covers `document`, which may start anywhere.
    pub fn apply_in(
        view: &mut CanvasView,
        action: WheelAction,
        pointer: Pos2,
        document: DocRect,
        pixels_per_point: f32,
        scheme: &ZoomScheme,
        options: &NavigationOptions,
    ) -> bool {
        let before = *view;
        let size = document.size();
        match action {
            WheelAction::Zoom(factor) => {
                let current = zoom::device(view, pixels_per_point);
                let next = scheme.clamp(current * factor, size);
                if factor.is_finite() && factor > 0.0 && (next / current - 1.0).abs() > 1e-12 {
                    let at = Self::factor_anchor(view, pointer, document, options);
                    zoom::about(view, at, next, false, pixels_per_point);
                }
            }
            WheelAction::SnapZoom(steps) => {
                let dir = steps.signum();
                let current = zoom::device(view, pixels_per_point);
                let next = (0..steps.unsigned_abs()).fold(current, |z, _| scheme.step(z, dir, size));
                if dir != 0 && (next / current - 1.0).abs() > 1e-12 {
                    zoom::about(view, pointer, next, false, pixels_per_point);
                }
            }
            WheelAction::Pan(delta) => super::pan(view, delta),
            WheelAction::Page(notches, line) => {
                let page = (view.rect.height() - line).max(0.0);
                let step = page * notches;
                if step.is_finite() && step != 0.0 {
                    super::pan(view, Vec2::new(0.0, step));
                }
            }
        }
        *view != before
    }

    /// The screen point [`apply`](Self::apply) keeps still when `action` zooms `view` with the pointer at `pointer`, for
    /// a document of `size` under `options`; `None` for a pan.
    pub fn zoom_anchor(view: &CanvasView, action: WheelAction, pointer: Pos2, size: Size, options: &NavigationOptions) -> Option<Pos2> {
        Self::zoom_anchor_in(view, action, pointer, DocRect::new(0.0, 0.0, size.width, size.height), options)
    }

    /// [`zoom_anchor`](Self::zoom_anchor) for a document that covers `document`, which may start anywhere.
    pub fn zoom_anchor_in(view: &CanvasView, action: WheelAction, pointer: Pos2, document: DocRect, options: &NavigationOptions) -> Option<Pos2> {
        match action {
            WheelAction::Zoom(_) => Some(Self::factor_anchor(view, pointer, document, options)),
            WheelAction::SnapZoom(_) => Some(pointer),
            WheelAction::Pan(_) | WheelAction::Page(_, _) => None,
        }
    }

    /// Where a factor zoom (a wheel notch or a pinch) anchors: the pointer with
    /// [`NavigationOptions::zoom_at_pointer_off_document`], else [`zoom::wheel_anchor_in`].
    fn factor_anchor(view: &CanvasView, pointer: Pos2, document: DocRect, options: &NavigationOptions) -> Pos2 {
        if options.zoom_at_pointer_off_document { pointer } else { zoom::wheel_anchor_in(view, pointer, document) }
    }
}
