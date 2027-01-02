//! The pointer snapshot, press targets, the shape record and press cancels (8.1, 8.3).
//!
//! The begin hook converts the pass's pointer input once. The sensing core in `primitives` runs the press
//! lifecycle over it and writes the shapes it registers into the record the focus service reads.

use crate::runtime::drag;
use crate::runtime::egui::areas::{self, Layer};
use crate::runtime::egui::memory::FastMap;
use crate::runtime::egui::{input, pass};
use crate::runtime::frame::{PerViewport, Stamped};
use crate::runtime::inputs::{self, Input};
use crate::runtime::sampler;
use craft_behavior::press::{MULTI_TAP_SLOP, MULTI_TAP_TIME};
use craft_behavior::{
    Buttons, MultiTap, MultiTouch, PartKey, PartRef, PassInput, PointerButton, PointerEvent, PointerKind, PointerSample, PressCancel, PressMachine,
    PressPhase, PressPick, PressStart, ResolveFor, Sense, Shape, Winner, count_clicks, resolve,
};
use craft_keymap::Mods;
use craft_theme::HitSizes;
use egui::{Context, Id, IdMap, IdSet, Pos2, Rect, TouchId, TouchPhase, Vec2, ViewportId};
use smallvec::SmallVec;
use std::sync::Arc;

pub use crate::runtime::egui::input_filter::{RecordedClick, record_clicks, take_recorded_clicks};

/// The key of a container's move band, the part a press-drag moves its layer or window by (the body step declares
/// it). The press winners give it no drag from under a control over it ([`PressWinners`]).
pub(crate) const MOVE_BAND: PartKey = PartKey::new("move_band");

/// Points one wheel line adds to `PointerFrame.scroll`; scroll owners apply their own notch (the wheel service).
pub(crate) const WHEEL_LINE_POINTS: f32 = 40.0;

/// Points one wheel page adds to `PointerFrame.scroll`.
pub(crate) const WHEEL_PAGE_POINTS: f32 = 400.0;

/// The pointer input of one pass of one viewport, egui-converted. Input enters a frame's first pass only (egui hands
/// the frame's events to it, and injected steps and held-back presses follow the frame): a rerun pass of the
/// frame carries no events, so its `delta`, `press`, `release` and `scroll` are empty while the held facts (`pos`,
/// `buttons`) persist. A consumer applies what its pass hands it and never turns a held fact into an event.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct PointerFrame {
    /// The latest pointer position, `None` while the pointer is not in the window.
    pub pos: Option<Pos2>,
    /// The pointer movement of the pass.
    pub delta: Vec2,
    /// The buttons held.
    pub buttons: Buttons,
    /// The primary press of the pass.
    pub press: Option<PressStart>,
    /// Modifiers carried by `press`, including the app's latched modifiers. A pass has at most one press.
    pub press_mods: Option<Mods>,
    /// The button released in the pass.
    pub release: Option<PointerButton>,
    /// Every button release of the pass, in order, with the latched modifiers added.
    pub(crate) releases: Vec<input::PointerRelease>,
    /// Where the secondary press that ended in the pass went down and came up, unless the pointer moved past slop
    /// between them.
    pub(crate) secondary_click: Option<(Pos2, Pos2)>,
    /// The modifiers of each button's latest release, in this pass or an earlier one: a press reports its release a
    /// pass late when the button came up in the pass that started its drag.
    pub(crate) release_mods: ReleaseMods,
    /// The modifiers held, with the ones the app latches for the user (a Modifier Keys panel) added: the app holds
    /// them down for every press and drag. Key chords read the keyboard's own modifiers instead.
    pub mods: Mods,
    /// The modifiers of the pass's last button release, with the latched ones added; the held `mods` in a pass with no
    /// release and in a rerun pass. A deferred drop uses the release retained by the drag service.
    pub pick_mods: Mods,
    /// The modifiers of the release that ended the primary press, with the latched ones added; the held `mods` in a
    /// pass whose click completes without one (a release held for the pass after it). A click's activation reads these:
    /// a release of another button later in the same pass overwrites `pick_mods`, never this.
    pub click_mods: Mods,
    /// Where the pass's last button release went up; the latest `pos` in a pass with no release and in a rerun pass. The
    /// one source of a drop's position: a pointer that moves on or leaves the window after the release in the same
    /// frame does not move the drop.
    pub pick_pos: Option<Pos2>,
    /// The tap a per-viewport recognizer reports when the last finger lifts, in the frame's first pass only.
    pub multi_tap: Option<craft_behavior::MultiTap>,
    /// The pass's time in seconds.
    pub time: f64,
    /// The device.
    pub kind: PointerKind,
    /// The device identified by the platform. `None` is unknown: in particular, the legacy
    /// mouse fallback in `kind` does not prove a mouse when a tablet hook is unavailable.
    pub verified_kind: Option<PointerKind>,
    /// Pressure and tilt of the current contact.
    pub sample: Option<PointerSample>,
    /// The two-finger gesture.
    pub multi_touch: Option<MultiTouch>,
    /// Wheel and trackpad scroll, in points.
    pub scroll: Vec2,
    /// Pinch and Ctrl or Cmd with the wheel, folded into one factor.
    pub zoom: f32,
    /// The pass's summed `Event::Rotate` radians.
    pub rotation: f32,
    /// The movement that turns a press into a drag.
    pub slop: f32,
    /// The least hit size across for this pointer kind.
    pub target: f32,
}

/// Each button's latest release: the modifiers it carried, with the latched ones added, and whether the host added it.
#[derive(Clone, Debug, Default)]
pub(crate) struct ReleaseMods(SmallVec<[input::PointerRelease; 3]>);

impl ReleaseMods {
    /// Keeps `released` in place of the earlier release of its button.
    fn keep(&mut self, released: input::PointerRelease) {
        match self.0.iter_mut().find(|kept| kept.button == released.button) {
            Some(kept) => *kept = released,
            None => self.0.push(released),
        }
    }

    /// The modifiers of the latest release of `button`, `None` when it never came up in the viewport.
    pub(crate) fn of(&self, button: PointerButton) -> Option<Mods> {
        self.0.iter().find(|kept| kept.button == button).map(|kept| kept.mods)
    }

    /// Whether the host added the latest release of `button`, because the window never got one.
    fn lost(&self, button: PointerButton) -> bool {
        self.0.iter().any(|kept| kept.button == button && kept.synthesized)
    }
}

/// egui's click and drag widgets for the latest press.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[doc(hidden)]
pub struct PressTargets {
    pub click: Option<Id>,
    pub drag: Option<Id>,
}

/// What the begin hook read of the pass, for the sensing core and the services. Built from the pass's own events,
/// so a rerun pass of a frame (see [`PointerFrame`]) reads none.
#[derive(Clone, Debug, Default)]
#[doc(hidden)]
pub struct PassPointer {
    pub frame: Option<PointerFrame>,
    /// The primary events, presses carrying their click counts.
    pub events: Vec<PointerEvent>,
    pub hover: Option<Pos2>,
    pub primary_down: bool,
    pub press_targets: PressTargets,
    pub focus_lost: bool,
    /// Whether the real pointer moved to a new position or entered, a pen or touch reading arrived with a move, or a
    /// held modifier or key changed, in the pass.
    pub stirred: bool,
    /// A pointer move or entry in this pass's events; false on a rerun even while a position is held.
    pub moved: bool,
    /// A finger landed in the pass while another was down: a press open now is a gesture's.
    pub gesture: bool,
}

/// The presses of any button the windows of one context took, those an open layer absorbed included.
#[derive(Default)]
pub(crate) struct PressCount {
    count: u64,
    /// The last presses, the newest first: a press can reach its target a pass or two after the pointer read it, with
    /// later presses read since. Each belongs to the viewport that read it: two windows can take presses at the same
    /// place, time and click count.
    recent: std::collections::VecDeque<(ViewportId, PressStart, TakenPress)>,
}

/// How many presses [`taken_press`] knows.
const TAKEN_PRESSES: usize = 8;

/// A press as the pointer read it: a component hears of a press in a later pass than the pointer when the release of
/// the one before came in the same pass, and the pass's own facts are another's by then.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct TakenPress {
    /// The press's number among the presses of any button the windows of the egui context took. Two presses came one
    /// right after the other when their numbers differ by one.
    pub number: u64,
    /// The modifiers held at the press, latched ones included.
    pub mods: Mods,
}

/// What the pointer read with the press `press` in the viewport whose pass runs; `None` for one several presses ago,
/// or one another viewport took.
pub fn taken_press(ctx: &Context, press: &PressStart) -> Option<TakenPress> {
    let viewport = pass::current_viewport(ctx);
    let is = |held: &PressStart| (held.origin, held.button, held.time, held.clicks) == (press.origin, press.button, press.time, press.clicks);
    crate::runtime::pass_state::with::<PressCount, _>(ctx, |presses| {
        presses.recent.iter().find(|(own, held, _)| *own == viewport && is(held)).map(|(_, _, taken)| *taken)
    })
}

/// Ends the open press an owner holds in a viewport with a reason, and returns whether the owner holds one there.
type PressCanceller = fn(&Context, ViewportId, Id, PressCancel) -> bool;

#[derive(Default)]
pub(crate) struct Memory {
    /// The latest press of any button, until it moves past slop: where, when, its place in the click run and the
    /// modifiers held with it.
    last_press: Option<(Pos2, f64, u32, Mods)>,
    /// The number of the running click run, which the next press of any button that starts a run raises by one.
    click_run: u64,
    /// The primary presses of the running pass and the two before them, kept also once they move past slop. A press can
    /// report its `Down` a pass late, when another button may have started a new run elsewhere: a press keeps the run it
    /// went down in, and egui's widgets there.
    primary_presses: SmallVec<[PrimaryPress; 4]>,
    /// The latest press on each target that acts on double clicks ([`presses_on`]), for the runs of `primary_presses`.
    /// One press can count for several targets: a container's surface and that of one inside it.
    target_presses: SmallVec<[TargetPress; 4]>,
    /// Where the secondary press that is down went down, until the pointer moves past slop.
    secondary_origin: Option<Pos2>,
    /// The pass in which a secondary press was ended before its release ([`end_secondary_press`]).
    secondary_ended: Option<u64>,
    /// The primary down modifiers, kept past slop and deferred release phases for recorded hit qualifiers.
    primary_press_mods: Option<Mods>,
    /// The modifiers of each button's latest release, kept for a press that reports its release in a later pass.
    release_mods: ReleaseMods,
    /// A button is down since `last_press`.
    held: bool,
    /// Where the press of the held button went down, kept past slop until its release: the start `held_press_in`
    /// reports.
    press_origin: Option<Pos2>,
    /// Where egui's held button press began and the top layer there when it went down (`egui_held_press`).
    egui_held_press: Option<(Pos2, Option<Layer>)>,
    /// The component the press of the held button went down on and the components it ran inside in the pass the press
    /// resolved over, innermost first, recorded where the press was captured and kept until its release: what
    /// `held_press_in` tells a descendant by.
    press_chain: SmallVec<[Id; 8]>,
    press_targets: PressTargets,
    /// A cancel a service requested for the running pass.
    requested: Option<(u64, PressCancel)>,
    /// Whether any arena of the viewport holds an open press; sensing registers it, as the layer above.
    press_probe: Option<fn(&Context, ViewportId) -> bool>,
    /// Marks the open press an owner holds in the viewport for an end at its arena's next lifecycle run, and returns
    /// whether the owner holds one; sensing registers it with the probe.
    press_cancel: Option<PressCanceller>,
    /// The pass in which a container last held a press on its own surface (`hold_surface_press`); the end sweep
    /// drops it after a pass with none.
    surface_held: Option<u64>,
    /// The arena roots whose members the next pass resolves without (`withhold_members`), with the pass that asked.
    withheld: IdMap<u64>,
    /// The touch under way, for the multi-finger tap.
    taps: Taps,
    /// Where the pointer's last move went, until the pointer leaves the window.
    last_move: Option<Pos2>,
    /// The pass whose move changed position or entered the viewport.
    position_changed: Option<u64>,
}

/// What one pass's finger events made of the touch.
struct Touched {
    /// A finger landed while another was down.
    landed: bool,
    /// The tap whose last finger lifted in the pass.
    tap: Option<MultiTap>,
    /// The centre of the fingers' landing points while a finger is still down.
    tracked: Option<Pos2>,
}

/// The recognizer of the multi-finger tap: the fingers of one touch, where each landed, the most down at once, when
/// the first landed and whether the touch is spoiled (a finger moved past [`MULTI_TAP_SLOP`], stayed past [`MULTI_TAP_TIME`] or
/// was cancelled).
#[derive(Default)]
struct Taps {
    down: Vec<TouchId>,
    landed: Vec<(TouchId, Pos2)>,
    most: usize,
    start: f64,
    spoiled: bool,
}

impl Taps {
    /// Follows the pass's finger events at time `now`.
    fn feed(&mut self, fingers: &[input::Finger], now: f64) -> Touched {
        let mut touched = Touched { landed: false, tap: None, tracked: None };
        for finger in fingers {
            match finger.phase {
                TouchPhase::Start => {
                    if self.down.is_empty() {
                        *self = Taps { start: now, ..Taps::default() };
                    }
                    if !self.down.contains(&finger.id) {
                        touched.landed |= !self.down.is_empty();
                        self.down.push(finger.id);
                        self.landed.push((finger.id, finger.pos));
                    }
                    self.most = self.most.max(self.down.len());
                }
                TouchPhase::Move => {
                    let moved =
                        self.landed.iter().rev().find(|(id, _)| *id == finger.id).is_some_and(|(_, at)| at.distance(finger.pos) > MULTI_TAP_SLOP);
                    self.spoiled |= moved && self.down.contains(&finger.id);
                }
                TouchPhase::End | TouchPhase::Cancel => {
                    let known = self.down.len();
                    self.down.retain(|id| *id != finger.id);
                    if self.down.len() == known {
                        continue;
                    }
                    self.spoiled |= finger.phase == TouchPhase::Cancel || now - self.start > MULTI_TAP_TIME;
                    if self.down.is_empty() && !self.spoiled && self.most >= 2 {
                        let fingers = u8::try_from(self.most).unwrap_or(u8::MAX);
                        touched.tap = Some(MultiTap::new(fingers, self.centre()));
                    }
                }
            }
        }
        touched.tracked = (!self.down.is_empty()).then(|| self.centre());
        touched
    }

    /// The centre of the landing points.
    fn centre(&self) -> Pos2 {
        let sum = self.landed.iter().fold(Vec2::ZERO, |sum, (_, at)| sum + at.to_vec2());
        (sum / self.landed.len().max(1) as f32).to_pos2()
    }
}

/// What one root registered on one layer: its shapes and its egui widgets.
#[derive(Clone, Default)]
struct RootRecord {
    shapes: Vec<Shape<Id>>,
    /// Where each shape of `shapes` stands, at the same index.
    placed: Vec<Placed>,
    /// The root's egui widgets: the click and drag targets that stand for it.
    widgets: Vec<Id>,
    /// The root's widgets sense a click.
    click: bool,
    /// The root registered on the layer in the pass that holds the record. A record kept from an older pass for its
    /// buffers holds nothing until the root registers again.
    live: bool,
}

impl RootRecord {
    /// Empties the record for a later pass and keeps its buffers. A root that becomes small does not keep an old large
    /// allocation forever.
    fn reset(&mut self) {
        fn clear<T>(items: &mut Vec<T>) {
            let keep = items.len().max(8).saturating_mul(2);
            if items.capacity() > keep {
                items.shrink_to(keep);
            }
            items.clear();
        }
        clear(&mut self.shapes);
        clear(&mut self.placed);
        clear(&mut self.widgets);
        self.click = false;
        self.live = false;
    }
}

/// Where a recorded shape stands: its place in the pass's paint order (the registration that recorded it; later is on
/// top) and the clip it shows through, in its layer's space.
#[derive(Clone, Copy)]
struct Placed {
    order: u32,
    clip: Rect,
}

type LayerRecord = FastMap<Layer, IdMap<RootRecord>>;

/// The transformed body layers of a pass: each layer's root and the layer the root itself is shown on.
type BodyRecord = FastMap<Layer, (Id, Layer)>;

#[derive(Default)]
pub(crate) struct Shapes {
    /// The running pass's record. It starts as the record of the pass before last with every root emptied in place
    /// (`RootRecord::reset`), so a root shown again reuses its entry and buffers. Only its `live` roots registered in
    /// the running pass.
    this: LayerRecord,
    /// The last finished pass's record: its live roots only.
    last: LayerRecord,
    /// The layers whose descendants register no pointer targets in the running pass (`passive_layer`).
    passive_layers: std::collections::HashSet<Layer>,
    this_bodies: BodyRecord,
    last_bodies: BodyRecord,
    /// The egui widgets components made for their own text (a field's text, a selection part) in the running pass and
    /// the last, each with its component: such a widget takes its press itself.
    this_texts: IdMap<Id>,
    last_texts: IdMap<Id>,
    /// Every id components registered or made in the running pass: the roots, their egui widgets and the widgets made
    /// for their text and editor parts (`made_by_component`).
    this_made: IdSet,
    /// The components a context request opens a menu on in the running pass ([`takes_context_clicks`]): their own
    /// shapes sense `Sense::CONTEXT_CLICK` once the pass's record turns into `last`.
    this_context: IdSet,
    /// The layers' own egui widgets (an overlay `Area`'s, which senses a click where nothing on the layer does) in the
    /// running pass and the last: such a widget lies under every widget and shape on its layer and stands for none.
    this_grounds: IdSet,
    last_grounds: IdSet,
    /// The components of the running pass and the last that are controls but take no press now (disabled, loading).
    this_idle_controls: IdSet,
    last_idle_controls: IdSet,
    /// The screen rects the running pass's components follow the pointer in ([`follows_pointer`]): a move there runs a
    /// pass whatever lies under it.
    this_follows: Vec<Rect>,
    /// The layers the running pass lets the pointer through ([`pass_through`]), made click-through at its end.
    this_through: SmallVec<[Layer; 2]>,
    /// The viewport's shown, interactable layers as its last finished pass left them, bottom first, each with its
    /// screen rect and whether egui's modal gate lets it take input, and the top modal layer ([`end_pass`]): where the
    /// pointer-move gate finds the layer under a point of a window other than the one egui's memory reads.
    layers: (Vec<(Layer, Rect, bool)>, Option<Layer>),
    /// The paint order the running pass's next registration takes.
    next: u32,
    /// The components running in the pass, outermost first: the run stack `enter_run` and `leave_run` keep.
    running: Vec<Id>,
    /// The component each component ran inside, in the running pass and the last.
    this_parents: IdMap<Id>,
    last_parents: IdMap<Id>,
    /// What lies under the pass's hover point, found over `last` at the begin hook with the pass's egui targets:
    /// every root's hover reads it, and a press at the same point and targets reuses it.
    hover: Option<(Pos2, PressTargets, Under)>,
    /// The egui widgets under the pass's hover point in the last finished pass, with the click and drag targets there
    /// (`Context::widgets_at`), found once at the begin hook for every view's `sensed`.
    hover_widgets: Option<(Vec<Id>, Option<Id>, Option<Id>)>,
    /// A press was open when the pass began: only its target hovers.
    captured: bool,
    /// The pass's tap went to a component.
    tap_taken: bool,
    /// Parts holding a press at the start of this pass, before enclosing arenas process its release.
    pressed_parts: Vec<(Id, PartRef)>,
    /// The component whose primary press is captured at the start of this pass.
    primary_press_owner: Option<Id>,
    /// What lies under another point a press asked for in the pass, with its targets: every root asks for the same
    /// press.
    winner: Option<(Pos2, PressTargets, PointerButton, Mods, Under)>,
    /// Whether the running/finished record contains modifier-qualified shapes. Unqualified scenes keep the hover reuse.
    this_qualified: bool,
    last_qualified: bool,
    /// The resolutions the running pass made (`find_under`), for the count trials.
    #[cfg(feature = "testing")]
    resolutions: u32,
    /// The root records the running pass added to `this` (`root`), for the count trials.
    #[cfg(feature = "testing")]
    created: u32,
    /// The `made_by_component` lookups the running pass made, for the count trials.
    #[cfg(feature = "suite")]
    made_lookups: u32,
}

impl Shapes {
    /// The running pass's record of `root` on `layer`, marked live. A record kept from the pass before last was emptied
    /// at the begin hook, so a disappeared shape or widget stays out of hit testing.
    fn root(&mut self, layer: Layer, root: Id) -> &mut RootRecord {
        #[cfg(feature = "testing")]
        let created = &mut self.created;
        let entry = self.this.entry(layer).or_default().entry(root).or_insert_with(|| {
            #[cfg(feature = "testing")]
            {
                *created += 1;
            }
            RootRecord::default()
        });
        entry.live = true;
        entry
    }

    /// The begin hook's turn of the records: the finished pass becomes `last` with only the roots it registered, and
    /// the record `last` held becomes the running pass's, each root emptied in place.
    fn turn(&mut self) {
        let mut finished = std::mem::take(&mut self.this);
        let context = &self.this_context;
        finished.retain(|_, roots| {
            roots.retain(|_, entry| entry.live);
            if !context.is_empty() {
                for shape in roots.values_mut().flat_map(|entry| &mut entry.shapes) {
                    if shape.part.is_none() && context.contains(&shape.owner) {
                        shape.sense.insert(craft_behavior::Sense::CONTEXT_CLICK);
                    }
                }
            }
            // A layer that now shows few roots does not keep a large table forever.
            let keep = roots.len().max(8).saturating_mul(4);
            if roots.capacity() > keep {
                roots.shrink_to(keep / 2);
            }
            !roots.is_empty()
        });
        self.this_context.clear();
        let mut next = std::mem::replace(&mut self.last, finished);
        for roots in next.values_mut() {
            roots.values_mut().for_each(RootRecord::reset);
        }
        self.this = next;
        self.last_qualified = std::mem::take(&mut self.this_qualified);
    }
}

/// The begin hook (H5): converts the pass's pointer input.
pub(crate) fn begin(ctx: &Context, hit: HitSizes, latched: craft_keymap::Mods) {
    let viewport = pass::current_viewport(ctx);
    let pass_nr = pass::pass_nr(ctx, viewport);
    let mut read = input::pointer_read(ctx);
    // Every pass reads its own input and the frame's latches, so a second pass of a frame builds the same
    // modifiers from its own (event-free) input and counts no press twice.
    let mods = with_latched(read.mods, latched);
    let press_mods = read.press_mods.map(|mods| with_latched(mods, latched));
    for released in &mut read.releases {
        released.mods = with_latched(released.mods, latched);
    }
    // A drag that started in another window reaches this one through the desktop pointer (8.4), never at the place
    // this window saw the pointer last: the source window holds the pointer, and the window may have had no exit.
    if drag::runs_elsewhere(ctx, viewport) {
        read.pos = drag::cross_window_pointer(ctx, viewport);
    }
    // Where a popup window opened from this one lies over it, the pointer is the popup's, also when the window system
    // reports its moves here. A press stays with the window it began in until its button is up.
    if read.buttons.is_empty() && read.releases.is_empty() && read.hover.is_some_and(|at| crate::runtime::windows::under_popup(ctx, viewport, at)) {
        read.hover = None;
    }
    let wheel = input::wheel_read(ctx, WHEEL_LINE_POINTS, WHEEL_PAGE_POINTS);
    let hits = input::hit_targets(ctx);
    let (any_pressed, egui_origin) = input::held_press_read(ctx);
    let egui_press_layer = egui_origin.and_then(|origin| ctx.layer_id_at(origin));
    let other_pressed =
        read.events.iter().any(|event| matches!(event, PointerEvent::Pressed { button: PointerButton::Middle | PointerButton::Secondary, .. }));
    let (events, targets, touched, moved, release_mods, secondary_click) = PerViewport::<Memory>::with(ctx, viewport, |memory| {
        match egui_origin {
            Some(origin) => {
                if any_pressed || memory.egui_held_press.map(|(at, _)| at) != Some(origin) {
                    memory.egui_held_press = Some((origin, egui_press_layer));
                }
            }
            None => memory.egui_held_press = None,
        }
        // A move stirs the pass when it goes somewhere other than the last move, or carries a pen or touch reading. A
        // move that repeats the pointer's position without a new reading does not.
        let mut moved = false;
        let mut position_changed = false;
        for event in &read.events {
            match event {
                PointerEvent::Moved { at, sample, .. } => {
                    position_changed |= memory.last_move != Some(*at);
                    moved |= memory.last_move != Some(*at) || sample.is_some();
                    memory.last_move = Some(*at);
                }
                PointerEvent::Gone => memory.last_move = None,
                _ => {}
            }
        }
        memory.position_changed = position_changed.then_some(pass_nr);
        if read.primary_pressed || other_pressed {
            memory.press_targets = PressTargets { click: hits.0, drag: hits.1 };
        }
        let mut events = read.events.clone();
        // Every button's press runs on the click run, as a click of any button did in the old apps: a middle-button pan
        // click between two clicks makes the second a triple click. Only a primary press carries its count.
        memory.drop_ended_runs();
        let mut secondary_click = None;
        for event in &mut events {
            match event {
                PointerEvent::Pressed { button, pos, time, clicks, .. } => {
                    let press_mods = press_mods.unwrap_or(mods);
                    let counted = count_clicks(memory.last_press, *pos, *time, press_mods, hit.slop);
                    memory.click_run += u64::from(counted == 1);
                    memory.last_press = Some((*pos, *time, counted, press_mods));
                    memory.held = true;
                    memory.press_origin = Some(*pos);
                    if *button == PointerButton::Secondary {
                        memory.secondary_origin = Some(*pos);
                    }
                    if *button == PointerButton::Primary {
                        let (run, targets) = (memory.click_run, memory.press_targets);
                        memory.primary_presses.push(PrimaryPress { at: *pos, time: *time, clicks: counted, run, targets });
                        // H0 ends this pass's input at its first press, so no later button can replace this down's modifiers.
                        memory.primary_press_mods = Some(press_mods);
                        *clicks = counted;
                    }
                }
                // A press moved past slop is a drag, not a click: the next press starts a new run, as only clicks
                // counted toward a double click in the old apps.
                PointerEvent::Moved { at, .. } => {
                    if memory.held && memory.last_press.is_some_and(|(from, ..)| from.distance(*at) > hit.slop) {
                        memory.last_press = None;
                    }
                    memory.secondary_origin = memory.secondary_origin.filter(|from| from.distance(*at) <= hit.slop);
                }
                PointerEvent::Released { button, pos, .. } => {
                    if *button == PointerButton::Secondary {
                        let origin = memory.secondary_origin.take().filter(|from| from.distance(*pos) <= hit.slop);
                        secondary_click = origin.map(|origin| (origin, *pos));
                    }
                    memory.held = false;
                    memory.press_origin = None;
                    memory.press_chain.clear();
                }
                _ => {}
            }
        }
        for released in &read.releases {
            memory.release_mods.keep(*released);
        }
        let touched = memory.taps.feed(&read.touches, read.time);
        // What ends every captured press in this pass (`cancel_of_pass`) ends the secondary one too.
        if read.focus_lost || touched.landed {
            memory.secondary_origin = None;
        }
        (events, memory.press_targets, touched, moved, memory.release_mods.clone(), secondary_click)
    });
    // Where a modal holds the wheel off the canvas, a tap is not reported and a touch under way is dropped, by the
    // wheel's own rule.
    let tap = touched.tap.filter(|tap| sampler::wheel_allowed(ctx, tap.at));
    if touched.tracked.is_some_and(|at| !sampler::wheel_allowed(ctx, at)) {
        PerViewport::<Memory>::with(ctx, viewport, |memory| memory.taps = Taps::default());
    }
    let press = events.iter().rev().find_map(|event| match event {
        PointerEvent::Pressed { button, pos, time, clicks, .. } => Some(PressStart::new(*pos, *button, *time, *clicks)),
        _ => None,
    });
    let press = press.or_else(|| read.other_press.map(|(button, at)| PressStart::new(at, button, read.time, 1)));
    let (scroll, wheel_zoom) = (wheel.map_or(Vec2::ZERO, |read| read.scroll), read.zoom);
    let frame = PointerFrame {
        pos: read.pos,
        delta: read.delta,
        buttons: read.buttons,
        press,
        press_mods,
        release: read.release,
        releases: read.releases,
        secondary_click,
        release_mods,
        mods,
        pick_mods: read.released_at.map_or(mods, |(_, released)| with_latched(released, latched)),
        click_mods: read.click_mods.map_or(mods, |released| with_latched(released, latched)),
        pick_pos: read.released_at.map_or(read.pos, |(at, _)| Some(at)),
        multi_tap: tap,
        time: read.time,
        kind: read.kind,
        verified_kind: read.verified_kind,
        sample: read.sample,
        multi_touch: read
            .multi_touch
            .map(|(translation, zoom, rotation, center, fingers)| MultiTouch::new(translation, zoom, rotation, center).fingers(fingers)),
        scroll,
        zoom: wheel_zoom,
        rotation: read.rotation,
        slop: hit.slop,
        target: hit.target,
    };
    // input::pointer_read emits Moved for Event::PointerMoved, including entry into the window. Its event
    // list is empty on a rerun; a button or modifier at a held position cannot become movement.
    let move_event = read.events.iter().any(|event| matches!(event, PointerEvent::Moved { .. }));
    // A second pass of a frame brings no press event, so no press counts twice.
    let absorbed = crate::runtime::overlay::absorbed_press_raw(ctx).is_some();
    if press.is_some() || absorbed {
        crate::runtime::pass_state::with::<PressCount, _>(ctx, |presses| {
            presses.count += 1;
            if let Some(press) = press {
                presses.recent.truncate(TAKEN_PRESSES - 1);
                presses.recent.push_front((viewport, press, TakenPress { number: presses.count, mods: press_mods.unwrap_or(mods) }));
            }
        });
    }
    let pass_pointer = PassPointer {
        frame: Some(frame),
        events,
        hover: read.hover,
        primary_down: read.primary_down,
        press_targets: targets,
        focus_lost: read.focus_lost,
        stirred: read.stirred || moved,
        moved: move_event,
        gesture: touched.landed,
    };
    let hover_at = pass_pointer.hover;
    // The pointer and the modifiers are tracked inputs: their generations move when the held facts change or the pass
    // brings pointer events.
    if let Some(frame) = &pass_pointer.frame {
        inputs::observe(ctx, Input::Modifiers, frame.mods);
        inputs::observe(ctx, Input::Pointer, (frame.pos, frame.buttons, pass_pointer.hover, pass_pointer.primary_down, frame.verified_kind));
        let events = frame.delta != Vec2::ZERO
            || frame.press.is_some()
            || frame.release.is_some()
            || frame.scroll != Vec2::ZERO
            || frame.zoom != 1.0
            || frame.rotation != 0.0
            || frame.multi_touch.is_some()
            || frame.multi_tap.is_some()
            || pass_pointer.gesture
            || pass_pointer.stirred
            || pass_pointer.focus_lost
            || !pass_pointer.events.is_empty();
        if events {
            inputs::bump(ctx, Input::Pointer);
        }
        // Track held buttons as part of the press state. A press, release or recorded outside press bumps it;
        // of the outside presses the layer stack records, only a primary press is taken before egui sees it.
        inputs::observe(ctx, Input::Press, frame.buttons);
        if frame.press.is_some() || frame.release.is_some() || absorbed {
            inputs::bump(ctx, Input::Press);
        }
    }
    PerViewport::<Stamped<Arc<PassPointer>>>::with_pass(ctx, viewport, pass_nr, |_, _| {}, |record| *record = Arc::new(pass_pointer));
    PerViewport::<Shapes>::with(ctx, viewport, |shapes| {
        shapes.turn();
        shapes.passive_layers.clear();
        // The finished pass's maps become last pass's, and the running pass fills the older ones in place.
        std::mem::swap(&mut shapes.last_bodies, &mut shapes.this_bodies);
        shapes.this_bodies.clear();
        std::mem::swap(&mut shapes.last_texts, &mut shapes.this_texts);
        shapes.this_texts.clear();
        shapes.this_made.clear();
        std::mem::swap(&mut shapes.last_grounds, &mut shapes.this_grounds);
        shapes.this_grounds.clear();
        std::mem::swap(&mut shapes.last_parents, &mut shapes.this_parents);
        shapes.this_parents.clear();
        shapes.running.clear();
        shapes.this_follows.clear();
        shapes.this_through.clear();
        std::mem::swap(&mut shapes.last_idle_controls, &mut shapes.this_idle_controls);
        shapes.this_idle_controls.clear();
        shapes.next = 0;
        shapes.hover = None;
        shapes.winner = None;
        shapes.tap_taken = false;
        #[cfg(feature = "testing")]
        {
            shapes.resolutions = 0;
            shapes.created = 0;
        }
        #[cfg(feature = "suite")]
        {
            shapes.made_lookups = 0;
        }
    });
    // The pointer's hover is resolved once for the pass, over last pass's complete record, with the targets egui's hit
    // test gives at the pointer now.
    let hover_targets = PressTargets { click: hits.0, drag: hits.1 };
    let hover = hover_at.map(|at| (at, hover_targets, find_under(ctx, viewport, at, hover_targets, None)));
    let captured = press_captured(ctx);
    let hover_widgets = hover_at.and_then(|at| ctx.widgets_at(viewport, at));
    PerViewport::<Shapes>::with(ctx, viewport, |shapes| {
        shapes.hover = hover;
        shapes.hover_widgets = hover_widgets;
        shapes.captured = captured;
        shapes.pressed_parts.clear();
        shapes.primary_press_owner = None;
    });
    // A press of the pass that is still held records the component it went down on and the ones that component ran
    // inside, over the same record the press resolves over, so later passes need not resolve it again.
    if let Some(press) = press {
        let winners = press_winners(ctx, press.origin, targets, press.button);
        let chain = winners.click.or(winners.drag).map(|(winner, _)| owner_chain(ctx, viewport, winner.owner)).unwrap_or_default();
        PerViewport::<Memory>::with(ctx, viewport, |memory| {
            if memory.held {
                memory.press_chain = chain;
            }
        });
    }
}

/// `owner` and the components it ran inside in the pass the running one resolves over, innermost first.
fn owner_chain(ctx: &Context, viewport: ViewportId, owner: Id) -> SmallVec<[Id; 8]> {
    PerViewport::<Shapes>::with(ctx, viewport, |shapes| {
        let mut chain = SmallVec::new();
        let mut at = Some(owner);
        while let Some(id) = at.filter(|id| !chain.contains(id)) {
            chain.push(id);
            at = shapes.last_parents.get(&id).copied();
        }
        chain
    })
}

/// Puts the component `id`, whose run begins, on the running pass's run stack, inside the component on top of it, until
/// its [`leave_run`]: the chain a press records where it is captured.
pub(crate) fn enter_run(ctx: &Context, id: Id) {
    let parent = PerViewport::<Shapes>::with(ctx, pass::current_viewport(ctx), |shapes| {
        let parent = shapes.running.last().copied();
        shapes.running.push(id);
        if let Some(parent) = parent {
            shapes.this_parents.insert(id, parent);
        }
        parent
    });
    // A live run already has the stack and parent map together. Only replay needs to
    // open the map separately, and the enclosing record inherits the replayed journal.
    if let Some(parent) = parent {
        crate::runtime::replay::journal_distinct(
            ctx,
            || (id, parent),
            |ctx, &(child, parent)| {
                PerViewport::<Shapes>::with(ctx, pass::current_viewport(ctx), |shapes| {
                    shapes.this_parents.insert(child, parent);
                });
            },
        );
    }
}

/// Takes the component whose run ends off the running pass's run stack.
pub(crate) fn leave_run(ctx: &Context) {
    PerViewport::<Shapes>::with(ctx, pass::current_viewport(ctx), |shapes| {
        shapes.running.pop();
    });
}

/// The parts holding a press at the start of the running pass, and the component that holds the primary one: the press
/// arenas set them from the begin hook (`frame::register_begin_hook`), before an enclosing arena processes a release.
pub(crate) fn set_pressed_parts(ctx: &Context, parts: Vec<(Id, PartRef)>, primary_owner: Option<Id>) {
    PerViewport::<Shapes>::with(ctx, pass::current_viewport(ctx), |shapes| {
        shapes.pressed_parts = parts;
        shapes.primary_press_owner = primary_owner;
    });
}

/// The component whose primary press is captured as the running pass starts.
pub(crate) fn primary_press_owner(ctx: &Context) -> Option<Id> {
    PerViewport::<Shapes>::with(ctx, pass::current_viewport(ctx), |shapes| shapes.primary_press_owner)
}

/// The modifiers `held` with the app's `latched` ones added, field by field: `Mods` has no operator for it.
fn with_latched(held: Mods, latched: Mods) -> Mods {
    Mods { cmd: held.cmd || latched.cmd, ctrl: held.ctrl || latched.ctrl, alt: held.alt || latched.alt, shift: held.shift || latched.shift }
}

/// The running viewport's pass number.
pub(crate) fn pass_of(ctx: &Context) -> u64 {
    pass::pass_nr(ctx, pass::current_viewport(ctx))
}

/// The primary press of this pass when it went down in `rect` on `layer` (`areas::lies_in`), whatever takes it. Read
/// as the press step reads it, without noting a pointer input: the press engages the sensing of what it lands on.
pub(crate) fn primary_press_in(ctx: &Context, layer: Layer, rect: egui::Rect) -> Option<PressStart> {
    with_pass_raw(ctx, |pass| pass.frame.as_ref().and_then(|frame| frame.press))
        .filter(|press| press.button == PointerButton::Primary && areas::lies_in(ctx, layer, rect, press.origin))
}

/// A primary press that went down on a target that acts on double clicks, and how many presses in a row it makes there.
#[derive(Clone, Copy)]
struct TargetPress {
    target: Id,
    start: PressStart,
    count: u32,
    /// The click run the press belongs to ([`PrimaryPress::run`]): only a press of the same run can follow it.
    run: u64,
}

/// A primary press as the pointer read it: where it went down in the viewport, when, its place in its click run, the
/// run's number ([`Memory::click_run`]), and egui's widgets there.
#[derive(Clone, Copy)]
struct PrimaryPress {
    at: Pos2,
    time: f64,
    clicks: u32,
    run: u64,
    targets: PressTargets,
}

impl Memory {
    /// Keeps the last two primary presses before the running pass, and the counts of their runs: the release of the
    /// earlier one can come in the same pass as the later one, and the later one can report its `Down` a pass late.
    fn drop_ended_runs(&mut self) {
        let Memory { primary_presses, target_presses, .. } = self;
        let older = primary_presses.len().saturating_sub(2);
        primary_presses.drain(..older);
        target_presses.retain(|before| primary_presses.iter().any(|press| press.run == before.run));
    }

    /// The primary press `start` as the pointer read it, while `primary_presses` holds it. A press that another target
    /// handed over counts as one click, so only its time tells it.
    fn primary_press(&self, start: &PressStart) -> Option<&PrimaryPress> {
        let is = |press: &&PrimaryPress| press.time == start.time && (start.handed || press.clicks == start.clicks);
        self.primary_presses.iter().rfind(is).filter(|_| start.button == PointerButton::Primary)
    }

    /// The click run the primary press `start` went down in.
    fn run_of(&self, start: &PressStart) -> u64 {
        self.primary_press(start).map_or(self.click_run, |press| press.run)
    }
}

/// How many presses in a row of the running click run went down on `target`, the primary press `start` included: 1 for a
/// press whose run began on something else, 2 for the second press of a double click on `target`. 0 for another button.
/// `target` is the id of what the click acts on. It asks with every `Down` it gets, also with the first of a run; asking
/// again about the same press, up to its release, gives the same answer.
pub(crate) fn presses_on(ctx: &Context, target: Id, start: PressStart) -> u32 {
    if start.button != PointerButton::Primary {
        return 0;
    }
    PerViewport::<Memory>::with(ctx, pass::current_viewport(ctx), |memory| {
        let run = memory.run_of(&start);
        let count = match memory.target_presses.iter().find(|before| before.target == target) {
            // A measuring run and the real run, or a later phase of the same press, get the same answer. Only the origin can
            // differ, in a body with a transform.
            Some(read) if read.start.time == start.time && read.start.clicks == start.clicks => return read.count,
            Some(before) if before.run == run && start.clicks == before.start.clicks.saturating_add(1) => before.count.saturating_add(1),
            _ => 1,
        };
        // Only the press right before this one in the run can still be followed by one on its target.
        memory
            .target_presses
            .retain(|before| before.target != target && (before.run != run || before.start.clicks.saturating_add(1) >= start.clicks));
        memory.target_presses.push(TargetPress { target, start, count, run });
        count
    })
}

/// Whether the latest secondary release is one the host added because it lost the button, which ends a press and is no
/// click. A press that reports its release in a later pass than the button came up in gets the same answer.
#[doc(hidden)]
pub fn secondary_lost(ctx: &Context) -> bool {
    with_pass_raw(ctx, |pass| pass.frame.as_ref().is_some_and(|frame| frame.release_mods.lost(PointerButton::Secondary)))
}

/// Where the secondary press that comes up on `part` of `root` in this pass went down and came up, in the viewport's
/// coordinates, whatever the press went down on. `None` where the pointer moved past slop in between, where something
/// ended the press before (Escape, the window losing focus), or where something else lies on top of the part.
#[doc(hidden)]
pub fn secondary_click_on(ctx: &Context, root: Id, part: PartRef) -> Option<(Pos2, Pos2)> {
    // The tracked read that the release steps: a memoized view runs again on it.
    crate::runtime::replay::note_input(ctx, Input::Press);
    let viewport = pass::current_viewport(ctx);
    let ended = PerViewport::<Memory>::with(ctx, viewport, |memory| memory.secondary_ended) == Some(pass::pass_nr(ctx, viewport));
    if ended || cancel_of_pass(ctx).is_some() {
        return None;
    }
    let (origin, up) = with_pass_raw(ctx, |pass| pass.frame.as_ref().and_then(|frame| frame.secondary_click))?;
    hovers_part(ctx, root, part, up).then_some((origin, up))
}

/// Where the secondary press that goes down in this pass does so, in the viewport's coordinates, as
/// [`secondary_click_on`] reports it with the release, and whether that is on `part` of `root` with nothing else on top
/// of it. A press that goes down while another button is down counts too.
#[doc(hidden)]
pub fn secondary_press_on(ctx: &Context, root: Id, part: PartRef) -> Option<(Pos2, bool)> {
    // The tracked read that the press steps: a memoized view runs again on it.
    crate::runtime::replay::note_input(ctx, Input::Press);
    let origin = secondary_press_of_pass(ctx)?;
    Some((origin, hovers_part(ctx, root, part, origin)))
}

/// Where the secondary press that goes down in the running pass does so.
fn secondary_press_of_pass(ctx: &Context) -> Option<Pos2> {
    let press = with_pass_raw(ctx, |pass| pass.frame.as_ref().and_then(|frame| frame.press))?;
    (press.button == PointerButton::Secondary).then_some(press.origin)
}

/// Whether `part` of `root` hovers at `at`, a screen point, with nothing else on top of it there ([`hover_at`]).
#[doc(hidden)]
pub fn hovers_part(ctx: &Context, root: Id, part: PartRef, at: Pos2) -> bool {
    hover_at(ctx, root, at).is_some_and(|hit| hit.owner == root && hit.part == Some(part))
}

/// [`Memory::primary_press`] in the running viewport. A press that comes in one frame with the release before it reports
/// its `Down` a frame later, when a press of another button can have followed.
fn primary_press_of(ctx: &Context, start: PressStart) -> Option<PrimaryPress> {
    PerViewport::<Memory>::with(ctx, pass::current_viewport(ctx), |memory| memory.primary_press(&start).copied())
}

/// Where `start` went down in the running viewport's coordinates. A member of a transformed body reads its press in the
/// body's own coordinates. A press that is not one of the viewport's latest primary ones gives its `origin` as it is.
pub(crate) fn press_viewport_origin(ctx: &Context, start: PressStart) -> Pos2 {
    primary_press_of(ctx, start).map_or(start.origin, |press| press.at)
}

/// egui's click and drag widgets where `start` went down. A press that is not one of the viewport's latest primary ones
/// gives those of the latest press of any button.
pub(crate) fn targets_of(ctx: &Context, start: PressStart) -> PressTargets {
    primary_press_of(ctx, start).map_or_else(|| pass_pointer(ctx).press_targets, |press| press.targets)
}

/// Whether `press` is the second press of a double click on `target`: it goes down there, and so did the press before it
/// in the run of clicks. [`double_pressed`](craft_behavior::PressState::double_pressed) goes by the click count, which
/// does not tell what each press went down on: its first press may have been a click on a control beside the target, or
/// on one that the click took away. `target` is the id of what the double click acts on, the same for each of its
/// handles (the band of a dock group's header and the empty room of its tab strip). A handle asks with every `Down` it
/// gets, also with the first of a double click; any other phase and any other button reads false and changes nothing.
/// So does a press where a control that takes none (disabled, loading) or an egui widget of the app's own that only
/// drags lies on top: the press reaches the handle beneath it, yet it is aimed at what lies on top.
#[doc(hidden)]
pub fn double_pressed_on(ctx: &Context, target: Id, press: &craft_behavior::PressState) -> bool {
    let PressPhase::Down { start, .. } = press.phase else { return false };
    second_press_on(ctx, target, start)
}

/// [`double_pressed_on`] for a press that goes down in this pass and that no press machine reports.
pub(crate) fn second_press_on(ctx: &Context, target: Id, start: PressStart) -> bool {
    if start.button != PointerButton::Primary {
        return false;
    }
    let targets = targets_of(ctx, start);
    if foreign_drag_only(ctx, targets) {
        return false;
    }
    let top = under_at(ctx, press_viewport_origin(ctx, start), targets).hover_top;
    if top.is_some_and(|(winner, _)| idle_control(ctx, &winner)) {
        return false;
    }
    presses_on(ctx, target, start) >= 2
}

/// What the begin hook read of the running pass.
pub(crate) fn pass_pointer(ctx: &Context) -> Arc<PassPointer> {
    let viewport = pass::current_viewport(ctx);
    PerViewport::<Stamped<Arc<PassPointer>>>::with_pass(ctx, viewport, pass::pass_nr(ctx, viewport), |_, _| {}, |record| Arc::clone(record))
}

/// Reads what the begin hook read of the running pass in place, without cloning its events. A tracked input
/// (`runtime::inputs`): a memoized view that reads it runs when the pointer changes.
#[doc(hidden)]
pub fn with_pass_pointer<R>(ctx: &Context, f: impl FnOnce(&PassPointer) -> R) -> R {
    crate::runtime::replay::note_input(ctx, Input::Pointer);
    with_pass_raw(ctx, f)
}

/// `with_pass_pointer` without noting the read: for the hit sensing, press and drag steps of the component under the
/// pointer, which the pointer engages, and for the pass machinery.
pub(crate) fn with_pass_raw<R>(ctx: &Context, f: impl FnOnce(&PassPointer) -> R) -> R {
    let viewport = pass::current_viewport(ctx);
    let pass_nr = pass::pass_nr(ctx, viewport);
    PerViewport::<Stamped<Arc<PassPointer>>>::with_pass(ctx, viewport, pass_nr, |_, _| {}, |record| f(record))
}

/// The buttons held in the latest pass of `viewport`, which may be a child window whose pass ran inside this one.
pub(crate) fn buttons_of(ctx: &Context, viewport: ViewportId) -> Buttons {
    PerViewport::<Stamped<Arc<PassPointer>>>::with_pass(
        ctx,
        viewport,
        pass::pass_nr(ctx, viewport),
        |_, _| {},
        |record| record.frame.as_ref().map_or(Buttons::empty(), |frame| frame.buttons),
    )
}

/// Reads the running pass's pointer frame, `None` before the begin hook, and its hover position in place.
pub(crate) fn with_frame<R>(ctx: &Context, f: impl FnOnce(Option<&PointerFrame>, Option<Pos2>) -> R) -> R {
    with_pass_raw(ctx, |pointer| f(pointer.frame.as_ref(), pointer.hover))
}

/// The running pass's pointer input. A tracked input (`runtime::inputs`): a memoized view that reads it runs when the
/// pointer changes. A view that reads only the modifiers reads [`mods`], one that reads only the buttons, presses and
/// releases [`press_state`].
pub fn frame(ctx: &Context) -> PointerFrame {
    crate::runtime::replay::note_input(ctx, Input::Pointer);
    frame_raw(ctx)
}

/// Whether a move changed position or entered the viewport in this pass. Repeated positions, key and button
/// events without movement, and reruns are false. A tracked pointer input, like [`frame`].
/// A memoized view that reads true runs again next pass to observe the cleared flag; idle false reads may replay.
pub fn position_changed(ctx: &Context) -> bool {
    crate::runtime::replay::note_input(ctx, Input::Pointer);
    let viewport = pass::current_viewport(ctx);
    let pass_nr = pass::pass_nr(ctx, viewport);
    let changed = PerViewport::<Memory>::with(ctx, viewport, |memory| memory.position_changed == Some(pass_nr));
    if changed {
        crate::runtime::replay::note_unsettled(ctx);
    }
    changed
}

/// The modifiers held in the running pass, with the latched ones (`PointerFrame::mods`). A tracked input: a memoized
/// view that reads them runs when they change, and only then.
pub fn mods(ctx: &Context) -> Mods {
    crate::runtime::replay::note_input(ctx, Input::Modifiers);
    with_pass_raw(ctx, |pointer| pointer.frame.as_ref().map_or(Mods::NONE, |frame| frame.mods))
}

/// The modifiers held in `viewport` in its latest pass, as [`mods`] gives those of the running one; none once the viewport
/// is closed. A canvas asks it for a momentary hold that began in another window.
#[doc(hidden)]
pub fn mods_in(ctx: &Context, viewport: ViewportId) -> Mods {
    crate::runtime::replay::note_input(ctx, Input::Modifiers);
    PerViewport::<Stamped<Arc<PassPointer>>>::with_existing(ctx, viewport, |record| record.value().frame.as_ref().map(|frame| frame.mods))
        .flatten()
        .unwrap_or(Mods::NONE)
}

/// The press state of a pass: the buttons held, and the primary press and the release the pass brought.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct PressState {
    /// The buttons held (`PointerFrame::buttons`).
    pub buttons: Buttons,
    /// The primary press of the pass (`PointerFrame::press`).
    pub press: Option<PressStart>,
    /// The button released in the pass (`PointerFrame::release`).
    pub release: Option<PointerButton>,
}

/// The buttons held in any open window: the OR of every live viewport's pass record. For app waits; components read
/// [`press_state`]. A tracked input (`Input::Press`).
pub fn held_in_any_window(ctx: &Context) -> Buttons {
    crate::runtime::replay::note_input(ctx, Input::Press);
    let mut held = Buttons::empty();
    PerViewport::<Stamped<Arc<PassPointer>>>::each(ctx, |record| {
        held |= record.value().frame.as_ref().map_or(Buttons::empty(), |frame| frame.buttons);
    });
    held
}

/// True while any live viewport's pass record holds a pointer position: the OR of the per-viewport records
/// [`held_in_any_window`] reads. Filled from the OS enter and leave events on every platform.
pub fn over_any_window(ctx: &Context) -> bool {
    crate::runtime::replay::note_input(ctx, Input::Pointer);
    let mut over = false;
    PerViewport::<Stamped<Arc<PassPointer>>>::each(ctx, |record| {
        over |= record.value().frame.as_ref().is_some_and(|frame| frame.pos.is_some());
    });
    over
}

/// The press state of the running pass. A tracked input (`Input::Press`): a memoized view that reads it runs on a
/// press or a release, and a pointer move leaves it alone. A view that needs the pointer's position reads [`frame`].
pub fn press_state(ctx: &Context) -> PressState {
    crate::runtime::replay::note_input(ctx, Input::Press);
    with_pass_raw(ctx, |pointer| {
        let frame = pointer.frame.as_ref();
        PressState {
            buttons: frame.map_or(Buttons::empty(), |frame| frame.buttons),
            press: frame.and_then(|frame| frame.press),
            release: frame.and_then(|frame| frame.release),
        }
    })
}

/// Whether a press starts, is open or ends in the running pass. A tracked input (`Input::Press`). The part that takes a
/// press belongs to the component around it, so a component that would show its content from another place waits until
/// this is false: moved before, the content loses its press.
pub fn press_running(ctx: &Context) -> bool {
    let state = press_state(ctx);
    state.press.is_some() || state.release.is_some() || !state.buttons.is_empty() || press_captured(ctx)
}

/// Where the primary press of the running pass started. A tracked input (`Input::Press`): a layer's dismissal decides by
/// it, so a memoized view that shows a layer runs on a press anywhere, and a pointer move leaves it alone.
pub(crate) fn primary_press(ctx: &Context) -> Option<Pos2> {
    crate::runtime::replay::note_input(ctx, Input::Press);
    frame_raw(ctx).press.filter(|press| press.button == craft_behavior::PointerButton::Primary).map(|press| press.origin)
}

/// `frame` without noting the read: for the steps of the component under the pointer and the pass machinery.
pub(crate) fn frame_raw(ctx: &Context) -> PointerFrame {
    with_pass_raw(ctx, |pointer| pointer.frame.clone()).unwrap_or_else(|| PointerFrame {
        pos: None,
        delta: Vec2::ZERO,
        buttons: Buttons::empty(),
        press: None,
        press_mods: None,
        release: None,
        releases: Vec::new(),
        secondary_click: None,
        release_mods: ReleaseMods::default(),
        mods: Mods::NONE,
        pick_mods: Mods::NONE,
        click_mods: Mods::NONE,
        pick_pos: None,
        multi_tap: None,
        time: 0.0,
        kind: PointerKind::Mouse,
        verified_kind: None,
        sample: None,
        multi_touch: None,
        scroll: Vec2::ZERO,
        zoom: 1.0,
        rotation: 0.0,
        slop: 0.0,
        target: 0.0,
    })
}

/// Ends every captured press of the running viewport at its next lifecycle run in this pass (Escape, a part
/// turning disabled). The next begin hook ends egui's own drag so hover reaches other widgets again.
pub(crate) fn cancel_press(ctx: &Context, reason: PressCancel) {
    cancel_press_in(ctx, pass::current_viewport(ctx), reason);
}

/// Ends every captured press of `viewport` at its next lifecycle run: in this pass when the running pass is that
/// viewport's, else in that viewport's next pass.
pub(crate) fn cancel_press_in(ctx: &Context, viewport: ViewportId, reason: PressCancel) {
    let pass_nr = pass::pass_nr(ctx, viewport);
    PerViewport::<Memory>::with(ctx, viewport, |memory| {
        memory.requested = Some((pass_nr, reason));
        // The release that is still to come is no click on what it comes up on.
        memory.secondary_origin = None;
    });
}

/// Ends the secondary press that is down, one that nothing captured or one whose arena ended it: its release, also one
/// that comes in this pass, is no click on what it comes up on ([`secondary_click_on`]). A press that goes down in this
/// pass stays, as a press is the last input of its pass.
pub(crate) fn end_secondary_press(ctx: &Context) {
    let next = secondary_press_of_pass(ctx).is_some();
    let viewport = pass::current_viewport(ctx);
    let pass_nr = pass::pass_nr(ctx, viewport);
    PerViewport::<Memory>::with(ctx, viewport, |memory| {
        memory.secondary_ended = Some(pass_nr);
        memory.secondary_origin = memory.secondary_origin.filter(|_| next);
    });
}

/// Whether the arena of `root` resolves the presses and hover of the next pass without its members' shapes. A canvas
/// host sets it each pass from the tool it runs: while a momentary tool (the Hand of a held Space, the Zoom of a held
/// Command) is in effect, a press anywhere on the canvas lands on the canvas itself, over the session members on its
/// body (a transform box, a crop frame), and the host gives it to that tool. A press already open keeps its target.
pub fn withhold_members(ctx: &Context, root: Id, withheld: bool) {
    if !crate::runtime::measure::effect(ctx, "pointer::withhold_members") {
        return;
    }
    let viewport = pass::current_viewport(ctx);
    let pass_nr = pass::pass_nr(ctx, viewport);
    PerViewport::<Memory>::with(ctx, viewport, |memory| {
        if withheld {
            memory.withheld.insert(root, pass_nr);
        } else {
            memory.withheld.remove(&root);
        }
    });
}

/// The arena roots of `viewport` whose presses and hover the running pass resolves without their members: their host
/// asked so in this pass or the one before, the pass whose shapes this one resolves over.
fn withheld_roots(ctx: &Context, viewport: ViewportId) -> SmallVec<[Id; 2]> {
    let pass_nr = pass::pass_nr(ctx, viewport);
    PerViewport::<Memory>::with(ctx, viewport, |memory| {
        memory.withheld.iter().filter(|(_, asked)| **asked + 1 >= pass_nr).map(|(root, _)| *root).collect()
    })
}

/// Registers how the viewport tells that a press is captured. Sensing owns the arenas' machines.
pub(crate) fn register_press_probe(ctx: &Context, probe: fn(&Context, ViewportId) -> bool) {
    PerViewport::<Memory>::with(ctx, pass::current_viewport(ctx), |memory| memory.press_probe = Some(probe));
}

/// Registers how the viewport ends the open press one owner holds. Sensing owns the arenas' machines.
pub(crate) fn register_press_cancel(ctx: &Context, cancel: PressCanceller) {
    PerViewport::<Memory>::with(ctx, pass::current_viewport(ctx), |memory| memory.press_cancel = Some(cancel));
}

/// Marks the press `owner` holds open in `viewport` for an end with `reason` at its arena's next lifecycle run.
/// Returns whether `owner` holds one there; `false` when no arena of `viewport` has run.
pub(crate) fn cancel_open_press_of(ctx: &Context, viewport: ViewportId, owner: Id, reason: PressCancel) -> bool {
    let cancel = PerViewport::<Memory>::with(ctx, viewport, |memory| memory.press_cancel);
    cancel.is_some_and(|cancel| cancel(ctx, viewport, owner, reason))
}

/// Whether a press of the running viewport is open, in an arena, on a container's own surface, or on a selection
/// part: Escape cancels it before anything else. A released selection press awaiting delivery is already complete.
pub(crate) fn press_captured(ctx: &Context) -> bool {
    press_captured_in(ctx, pass::current_viewport(ctx))
}

/// Whether a press of `viewport` is open, as [`press_captured`] tells for the running one; the key stage reads it
/// before the viewport's pass runs.
pub(crate) fn press_captured_in(ctx: &Context, viewport: ViewportId) -> bool {
    let (probe, surface) = PerViewport::<Memory>::with(ctx, viewport, |memory| (memory.press_probe, memory.surface_held));
    surface.is_some()
        || probe.is_some_and(|probe| probe(ctx, viewport))
        || PerViewport::<TextClicks>::with(ctx, viewport, |clicks| clicks.by_widget.values().any(TextClick::captured))
}

/// Records that a container holds a press on its own surface in the running pass, so the press counts as captured
/// until the end of the next pass that holds none.
pub(crate) fn hold_surface_press(ctx: &Context) {
    let viewport = pass::current_viewport(ctx);
    let pass_nr = pass::pass_nr(ctx, viewport);
    PerViewport::<Memory>::with(ctx, viewport, |memory| memory.surface_held = Some(pass_nr));
    crate::runtime::frame::register_end_sweep(ctx, std::any::TypeId::of::<Memory>(), sweep_surface_press);
}

/// Drops the surface press of a pass in which no container held one: it ended, or its container was not shown.
fn sweep_surface_press(ctx: &Context) {
    let viewport = pass::current_viewport(ctx);
    let pass_nr = pass::pass_nr(ctx, viewport);
    PerViewport::<Memory>::with(ctx, viewport, |memory| memory.surface_held = memory.surface_held.filter(|held| *held == pass_nr));
}

/// Why captured presses end in the running pass: a cancel a service requested, else the window losing focus, else a
/// second finger landing.
pub(crate) fn cancel_of_pass(ctx: &Context) -> Option<PressCancel> {
    let viewport = pass::current_viewport(ctx);
    let pass_nr = pass::pass_nr(ctx, viewport);
    let requested = PerViewport::<Memory>::with(ctx, viewport, |memory| memory.requested.filter(|(nr, _)| *nr == pass_nr).map(|(_, reason)| reason));
    requested
        .or_else(|| with_pass_raw(ctx, |pointer| pointer.focus_lost).then_some(PressCancel::FocusLost))
        .or_else(|| with_pass_raw(ctx, |pointer| pointer.gesture).then_some(PressCancel::Gesture))
}

/// The running pass's tap, once, for the component `id` when `accepts` takes its centre (the component's rect check, in
/// its own space) and `id` or one of its members wins a press there.
pub(crate) fn take_multi_tap(ctx: &Context, id: Id, accepts: impl FnOnce(Pos2) -> bool) -> Option<MultiTap> {
    let tap = with_frame(ctx, |frame, _| frame.and_then(|frame| frame.multi_tap))?;
    let viewport = pass::current_viewport(ctx);
    if PerViewport::<Shapes>::with(ctx, viewport, |shapes| shapes.tap_taken) || !accepts(tap.at) {
        return None;
    }
    let targets = with_pass_raw(ctx, |pointer| pointer.press_targets);
    let winners = press_winners_with(ctx, tap.at, targets, PointerButton::Primary, frame_raw(ctx).mods);
    winners.click.or(winners.drag).filter(|(winner, root)| *root == id || winner.owner == id)?;
    PerViewport::<Shapes>::with(ctx, viewport, |shapes| shapes.tap_taken = true);
    Some(tap)
}

/// Marks a layer whose descendants do not register pointer targets in this pass.
pub(crate) fn passive_layer(ctx: &Context, layer: Layer) {
    PerViewport::<Shapes>::with(ctx, pass::current_viewport(ctx), |shapes| {
        shapes.passive_layers.insert(layer);
    });
}

/// Writes `shapes` of the arena rooted at `root`, shown through `clip` (layer space), into the running pass's shape
/// record under `layer`, above every shape recorded before them in the pass. Stack positions are per arena, so each
/// root's shapes stay apart.
#[cfg(feature = "testing")]
pub(crate) fn record_shapes(ctx: &Context, layer: Layer, root: Id, clip: Rect, shapes: impl IntoIterator<Item = Shape<Id>>) {
    record_shapes_in(ctx, pass::current_viewport(ctx), layer, root, clip, shapes);
}

/// `record_shapes` for a caller that already read the running viewport.
pub(crate) fn record_shapes_in(ctx: &Context, viewport: ViewportId, layer: Layer, root: Id, clip: Rect, shapes: impl IntoIterator<Item = Shape<Id>>) {
    let shapes: Vec<Shape<Id>> = shapes.into_iter().collect();
    crate::runtime::replay::journal(
        ctx,
        || (layer, root, crate::runtime::Clip::new(clip), shapes.clone()),
        |ctx, (layer, root, clip, shapes)| replay_shapes(ctx, *layer, *root, clip.rect(), shapes),
    );
    add_shapes_in(ctx, viewport, layer, root, clip, shapes);
}

/// `record_shapes_in` with no note in the run records, for a caller whose own note makes the shapes again: shapes at
/// stack positions a replay takes from the arena it joins (`sensing`), not from the recorded run.
pub(crate) fn add_shapes_in(ctx: &Context, viewport: ViewportId, layer: Layer, root: Id, clip: Rect, shapes: Vec<Shape<Id>>) {
    crate::runtime::replay::note_sensors(ctx, shapes.iter().map(|shape| shape.owner));
    extend_shapes_in(ctx, viewport, layer, root, clip, shapes);
}

/// Records that a context request on the component `id` opens a menu in the running pass: its own shapes then take a
/// secondary press as a part that senses `Sense::CONTEXT_CLICK` does, so a right press on it is its own and not that of
/// a container under it (a list row asking for the row's menu). Applied when the pass's record turns, so the opener may
/// run before or after the component registers its shapes.
pub(crate) fn takes_context_clicks(ctx: &Context, id: Id) {
    PerViewport::<Shapes>::with(ctx, pass::current_viewport(ctx), |record| {
        record.this_context.insert(id);
    });
}

/// Replay already holds an immutable journal: copy directly into this pass's root
/// instead of collecting another temporary vector or journaling the replay again.
fn replay_shapes(ctx: &Context, layer: Layer, root: Id, clip: Rect, shapes: &[Shape<Id>]) {
    crate::runtime::replay::note_sensors(ctx, shapes.iter().map(|shape| shape.owner));
    extend_shapes_in(ctx, pass::current_viewport(ctx), layer, root, clip, shapes.iter().cloned());
}

fn extend_shapes_in(ctx: &Context, viewport: ViewportId, layer: Layer, root: Id, clip: Rect, shapes: impl IntoIterator<Item = Shape<Id>>) {
    PerViewport::<Shapes>::with(ctx, viewport, |record| {
        if record.passive_layers.contains(&layer) {
            return;
        }
        let order = record.next;
        record.next += 1;
        record.this_made.insert(root);
        let entry = record.root(layer, root);
        let mut qualified = false;
        entry.shapes.extend(shapes.into_iter().inspect(|shape| qualified |= shape.primary_modifiers.is_some()));
        entry.placed.resize(entry.shapes.len(), Placed { order, clip });
        record.this_qualified |= qualified;
    });
}

/// Records the egui widget `widget` that the component `owner` made for its own text (a field's text, a selection
/// part, an editor part's focus widget): a press egui gives it is the widget's own and goes to no root, and the hover
/// goes to `owner`.
pub(crate) fn record_text_widget(ctx: &Context, widget: Id, owner: Id) {
    crate::runtime::replay::journal(ctx, || (widget, owner), |ctx, &(widget, owner)| record_text_widget(ctx, widget, owner));
    PerViewport::<Shapes>::with(ctx, pass::current_viewport(ctx), |record| {
        record.this_texts.insert(widget, owner);
        record.this_made.insert(widget);
    });
}

/// Records the egui widget `widget` that a layer shows beneath everything on it (an overlay `Area`'s own): egui gives
/// it the press where no widget on the layer is, and the press and hover there go to the layer's shapes as if egui
/// had named no target.
pub(crate) fn record_layer_widget(ctx: &Context, widget: Id) {
    crate::runtime::replay::journal(ctx, || widget, |ctx, &widget| record_layer_widget(ctx, widget));
    PerViewport::<Shapes>::with(ctx, pass::current_viewport(ctx), |record| {
        record.this_grounds.insert(widget);
    });
}

/// Records that `id`, a component or the node of one of its parts (`access::sub_node_id`), is a control that takes no
/// press now (disabled, loading): its shapes only hover, yet they cover what lies beneath them.
pub(crate) fn record_idle_control(ctx: &Context, id: Id) {
    crate::runtime::replay::journal(ctx, || id, |ctx, &id| record_idle_control(ctx, id));
    PerViewport::<Shapes>::with(ctx, pass::current_viewport(ctx), |record| {
        record.this_idle_controls.insert(id);
    });
}

/// Whether last pass showed the component that owns the shape `top`, or the part the shape belongs to, as a control that
/// takes no press ([`record_idle_control`]).
fn idle_control(ctx: &Context, top: &Winner<Id>) -> bool {
    let part = top.part.map(|part| crate::runtime::access::sub_node_id(top.owner, part));
    PerViewport::<Shapes>::with(ctx, pass::current_viewport(ctx), |record| {
        [Some(top.owner), part].into_iter().flatten().any(|id| record.last_idle_controls.contains(&id))
    })
}

/// Holds `rect` on `ui`'s layer for the root `id`: a shape there takes a click and a drag, so the roots registered on
/// the layer before it (a canvas drawn underneath, one that takes only drags too) lose the press and the hover there,
/// and the roots registered after it (what the caller shows over it) keep theirs, their drags included. Nothing handles
/// the root's press: a press on none of the later roots ends there. A dock drawn over a host's canvas holds its rect
/// so, and a press on its empty body never reaches the canvas. The wheel there does not reach what registered before
/// it either; a scroll body over it scrolls as elsewhere.
pub fn hold_ground(ui: &egui::Ui, id: Id, rect: Rect) {
    let shape = Shape::new(craft_behavior::HitShape::Rect(rect), craft_behavior::Sense::PRESS, id, None, craft_behavior::HitPriority::BODY, 0);
    record_shapes_in(ui.ctx(), pass::current_viewport(ui.ctx()), ui.layer_id(), id, ui.clip_rect(), [shape]);
    // Only the part of the held rect the clip shows covers the wheel; what the clip cuts off is not on screen.
    let shown = rect.intersect(ui.clip_rect());
    crate::runtime::wheel::register(ui.ctx(), craft_behavior::WheelTaker::new(id, shown).covers(true), Some(ui.clip_rect()));
}

/// Records that what the running pass shows in `rect` (screen points) follows the pointer: a cursor drawn at the
/// pointer, a readout of the point under it. A pointer move into, out of or within `rect` runs a pass even when
/// nothing under the pointer changes ([`gate_pointer_moves`]).
///
/// A memoized view whose run marked a rect runs on each pointer move into, out of or within it (`runtime::lazy`).
pub fn follows_pointer(ctx: &Context, rect: Rect) {
    crate::runtime::replay::journal(ctx, || rect, |ctx, &rect| follows_pointer(ctx, rect));
    crate::runtime::replay::note_follows(ctx, rect);
    PerViewport::<Shapes>::with(ctx, pass::current_viewport(ctx), |record| record.this_follows.push(rect));
}

/// The running pass's hover point (screen points) when it lies in `rect` (screen points), for code that shows what
/// it reads there (a readout, a cursor drawn at the point, a band at the line nearest it): `rect` then follows the
/// pointer ([`follows_pointer`]). The one way component code reads where the pointer hovers.
pub fn hover_point_in(ctx: &Context, rect: Rect) -> Option<Pos2> {
    let at = with_frame(ctx, |_, hover| hover).filter(|at| rect.contains(*at))?;
    follows_pointer(ctx, rect);
    Some(at)
}

/// [`hover_point_in`], or where the running pass's primary release went up when the pointer left in the same pass: a
/// pen or finger that lifts is gone in the pass of its release (egui reports it gone so it leaves no hover behind), and
/// a part declared at the hover point must still be there for the release to click it. Another button's release later
/// in the pass goes up elsewhere and clicks nothing, so it does not move the point.
pub(crate) fn hover_or_release_point_in(ctx: &Context, rect: Rect) -> Option<Pos2> {
    hover_point_in(ctx, rect).or_else(|| {
        with_frame(ctx, |frame, hover| {
            let frame = frame.filter(|_| hover.is_none())?;
            let release = frame.releases.iter().rev().find(|release| release.button == PointerButton::Primary)?;
            rect.contains(release.pos).then_some(release.pos)
        })
    })
}

/// Marks the hit area of a part with the bounds `rect` on `layer` (layer space) as following the pointer: its owner
/// read the hover position there (`Cx::hover_pos`). The area is the bounds grown to the least hit size across, as
/// sensing grows them.
pub(crate) fn follows_part(ctx: &Context, layer: Layer, rect: Rect) {
    let target = with_frame(ctx, |frame, _| frame.map_or(0.0, |frame| frame.target));
    let grow = (Vec2::splat(target) - rect.size()).max(Vec2::ZERO) / 2.0;
    follows_pointer(ctx, areas::layer_to_screen(ctx, layer) * rect.expand2(grow));
}

/// Lets the pointer through `layers` from the next hit test on, while the running code asks it in every pass: egui's
/// hit test and the runtime's resolution of what lies under a point skip those layers, so a press there lands on what
/// lies beneath them, and none of their components or egui widgets takes it. A pick tool over a picture of an
/// interface asks it for the picture's floating windows and popups, so a click on them reaches the tool on the
/// picture's own layer. It holds per layer, not per rect: where one of `layers` reaches past the picture, the pointer
/// passes there too. A replay of the run asks it again; a measure pass asks nothing.
///
/// The hit facts of a pass are those of the pass before: the layers are made click-through at the end of the pass
/// that asks, after every layer has shown, and each layer's host writes its own input state again when it shows, so a
/// layer no pass asks for takes the pointer again from the next hit test.
pub fn pass_through(ctx: &Context, layers: &[areas::LayerKey]) {
    if layers.is_empty() || !crate::runtime::measure::effect(ctx, "pointer::pass_through") {
        return;
    }
    let layers: SmallVec<[Layer; 2]> = SmallVec::from_slice(layers);
    crate::runtime::replay::journal(ctx, || layers.clone(), |ctx, layers| pass_through(ctx, layers));
    PerViewport::<Shapes>::with(ctx, pass::current_viewport(ctx), |record| record.this_through.extend(layers));
}

/// Lets a pointer move run no pass when nothing it would change differs: egui's gate
/// ([`egui::Context::set_pointer_move_gate`]) answers [`move_needs_pass`]. An app opts in once; without it every move
/// runs a pass.
pub fn gate_pointer_moves(ctx: &Context) {
    ctx.set_pointer_move_gate(Some(Arc::new(|ctx: &Context, viewport: ViewportId, from: Option<Pos2>, to: Pos2| {
        move_needs_pass(ctx, viewport, from, to)
    })));
}

/// The end hook: keeps the running viewport's layers for [`move_needs_pass`], which egui asks between passes, when its
/// memory reads only the main window's areas.
pub(crate) fn end_pass(ctx: &Context) {
    let through = PerViewport::<Shapes>::with(ctx, pass::current_viewport(ctx), |record| std::mem::take(&mut record.this_through));
    areas::pass_pointer_through(ctx, &through);
    let layers = areas::interactive_layers(ctx, None).into_iter().map(|(layer, rect)| (layer, rect, areas::above_modal_layer(ctx, layer))).collect();
    let modal = areas::top_modal_layer(ctx);
    PerViewport::<Shapes>::with(ctx, pass::current_viewport(ctx), |record| record.layers = (layers, modal));
}

/// The topmost layer under `at` in `viewport`, as egui's `layer_id_at` answers it in that viewport's pass: from egui's
/// memory where it reads `viewport`'s areas (the window whose pass runs, else the main window), else from the layers
/// the viewport's last finished pass left ([`end_pass`]).
fn layer_at_in(ctx: &Context, viewport: ViewportId, at: Pos2) -> Option<Layer> {
    if viewport == ctx.viewport_id() {
        return areas::layer_at(ctx, at);
    }
    PerViewport::<Shapes>::with(ctx, viewport, |record| {
        let (layers, modal) = &record.layers;
        let (layer, _, above) = layers.iter().rev().find(|(_, rect, _)| rect.contains(at))?;
        if *above { Some(*layer) } else { *modal }
    })
}

/// Whether a pointer move from `from` to `to` in `viewport`, with no button held, needs a pass, judged on the last
/// finished pass: when the pointer comes in, a drag runs, either point lies in a rect that follows the pointer, a popup
/// window opened from this one lies over one of the points only, or the layer, egui's widgets or the component shapes
/// under the two points differ. Equal answers mean no hover, cursor or part under the pointer changes, so the frame would
/// look the same; the move stays in egui's input for the next pass.
pub fn move_needs_pass(ctx: &Context, viewport: ViewportId, from: Option<Pos2>, to: Pos2) -> bool {
    let Some(from) = from else { return true };

    // Borrow the parked state once for all checks between passes
    crate::runtime::pass_state::in_tree(ctx, || {
        if drag::running(ctx) {
            return true;
        }

        let follows =
            PerViewport::<Shapes>::with(ctx, viewport, |record| record.this_follows.iter().any(|rect| rect.contains(from) || rect.contains(to)));
        if follows || from == to {
            return follows;
        }

        let covered = |at: Pos2| crate::runtime::windows::under_popup(ctx, viewport, at);
        covered(from) != covered(to) || ctx.widgets_at(viewport, from) != ctx.widgets_at(viewport, to) || shapes_changed(ctx, viewport, from, to)
    })
}

/// Check both points against each root together. A single changed hit is enough, even if that shape
/// wins neither hover nor press: a component can read all the parts under the pointer.
fn shapes_changed(ctx: &Context, viewport: ViewportId, from: Pos2, to: Pos2) -> bool {
    let layer = layer_at_in(ctx, viewport, from);
    if layer != layer_at_in(ctx, viewport, to) {
        return true;
    }

    let Some(layer) = layer else { return false };
    let (from, to) = areas::layer_map(ctx, layer).map_or((from, to), |map| (map.to_layer(from), map.to_layer(to)));
    PerViewport::<Shapes>::with(ctx, viewport, |record| {
        let Some(roots) = record.this.get(&layer) else { return false };
        let mut hits = SmallVec::<[Shape<Id>; 3]>::new();
        for entry in roots.values() {
            hits.clear();
            for (shape, placed) in entry.shapes.iter().zip(&entry.placed) {
                let hit = |point| placed.clip.contains(point) && shape.hits(point);
                let before = hit(from);
                if before != hit(to) {
                    return true;
                }

                if before {
                    hits.push(shape.clone());
                }
            }

            // A nearer centre can change the winner among the same overlapping shapes
            if hits.len() > 1 {
                for kind in [ResolveFor::Hover, ResolveFor::Press] {
                    if resolve(&hits, from, kind) != resolve(&hits, to, kind) {
                        return true;
                    }
                }
            }
        }
        false
    })
}

/// Records that `layer` shows the transformed body of the root `root`, which is itself shown on `parent`: a press on
/// the body layer reaches the root's own shapes beneath the body's.
pub(crate) fn record_body_layer(ctx: &Context, layer: Layer, parent: Layer, root: Id) {
    crate::runtime::replay::journal(ctx, || (layer, parent, root), |ctx, &(layer, parent, root)| record_body_layer(ctx, layer, parent, root));
    PerViewport::<Shapes>::with(ctx, pass::current_viewport(ctx), |record| {
        record.this_bodies.insert(layer, (root, parent));
    });
}

/// Whether `layer` showed the transformed body of the root `root` on `parent` in the last pass.
pub(crate) fn is_body_of(ctx: &Context, layer: Layer, root: Id, parent: Layer) -> bool {
    PerViewport::<Shapes>::with(ctx, pass::current_viewport(ctx), |record| record.last_bodies.get(&layer) == Some(&(root, parent)))
}

/// Whether `layer` showed a transformed body on `parent` in the last pass, directly or in other transformed bodies.
pub(crate) fn in_body_on(ctx: &Context, layer: Layer, parent: Layer) -> bool {
    PerViewport::<Shapes>::with(ctx, pass::current_viewport(ctx), |record| {
        std::iter::successors(Some(layer), |at| record.last_bodies.get(at).map(|(_, on)| *on))
            .skip(1)
            .take(areas::MAX_SUBLAYER_DEPTH)
            .any(|on| on == parent)
    })
}

/// Records the egui widgets that stand for the root at `root` (`click` when they sense a click): the root's own at
/// step 8, and the `over` widgets of its members after their bodies.
pub(crate) fn record_widgets(ctx: &Context, layer: Layer, root: Id, widgets: &[Id], click: bool) {
    record_widgets_in(ctx, pass::current_viewport(ctx), layer, root, widgets, click);
}

/// `record_widgets` for a caller that already read the running viewport.
pub(crate) fn record_widgets_in(ctx: &Context, viewport: ViewportId, layer: Layer, root: Id, widgets: &[Id], click: bool) {
    crate::runtime::replay::journal(
        ctx,
        || (layer, root, widgets.to_vec(), click),
        |ctx, (layer, root, widgets, click)| record_widgets(ctx, *layer, *root, widgets, *click),
    );
    PerViewport::<Shapes>::with(ctx, viewport, |record| {
        record.this_made.insert(root);
        record.this_made.extend(widgets.iter().copied());
        let entry = record.root(layer, root);
        entry.widgets.extend_from_slice(widgets);
        entry.click |= click;
    });
}

/// What the root `root` registered in the running pass of `viewport`, read for its part `part`: the egui widgets
/// that stand for the root, and the screen bounds of the root's shapes that take a press and outrank the part.
pub(crate) struct OverPart {
    /// The root's egui widgets: a press on them resolves among the root's shapes, not as a widget over the part.
    pub widgets: Vec<Id>,
    /// The shapes a press on the part goes to instead: a higher stack position (a member, an `over` part), level or
    /// sub-level (8.3). A shape of the same rank wins only by its distance to the point, so it is not one of them.
    pub above: Vec<Rect>,
}

/// What lies over the part `part` of the root `root` in the running pass of `viewport`, among the root's widgets and
/// shapes. Read at the end of the pass, when the record is complete.
pub(crate) fn over_part(ctx: &Context, viewport: ViewportId, root: Id, part: PartRef) -> OverPart {
    let (widgets, layers) = PerViewport::<Shapes>::with(ctx, viewport, |record| {
        let entries = || record.this.iter().filter_map(|(layer, roots)| roots.get(&root).map(|entry| (*layer, entry)));
        let rank = |shape: &Shape<Id>| (shape.position, shape.priority.level, shape.priority.sub);
        let own =
            entries().flat_map(|(_, entry)| entry.shapes.iter()).filter(|shape| shape.owner == root && shape.part == Some(part)).map(rank).max();
        let widgets: Vec<Id> = entries().flat_map(|(_, entry)| entry.widgets.iter().copied()).collect();
        let layers: Vec<(Layer, Vec<Rect>)> = entries()
            .map(|(layer, entry)| {
                let above = entry.shapes.iter().filter(|shape| shape.sense.takes_press() && own.is_some_and(|own| rank(shape) > own));
                (layer, above.map(|shape| shape.shape.bounds()).collect())
            })
            .collect();
        (widgets, layers)
    });
    let above = layers
        .into_iter()
        .flat_map(|(layer, bounds)| {
            let to_screen = areas::layer_to_screen(ctx, layer);
            bounds.into_iter().map(move |rect| to_screen * rect)
        })
        .collect();
    OverPart { widgets, above }
}

/// The hit areas, in screen points and clipped to where each shows, of the press-taking shapes of the root whose egui widgets include `widget` in the
/// running pass: where a press over that widget goes to the root's parts (8.3). `None` when no root recorded it, so it
/// is a plain egui widget that takes a press anywhere in its rect.
pub(crate) fn press_shapes_of_widget(ctx: &Context, viewport: ViewportId, widget: Id) -> Option<Vec<egui::Rect>> {
    let layers: Vec<(Layer, Vec<egui::Rect>)> = PerViewport::<Shapes>::with(ctx, viewport, |record| {
        let mut found = None::<Vec<(Layer, Vec<egui::Rect>)>>;
        for (layer, roots) in &record.this {
            for entry in roots.values().filter(|entry| entry.widgets.contains(&widget)) {
                // A press reaches a shape across its hit area, grown to its least size across (`Shape::hits`), and only
                // where it shows through its clip (`find_under`).
                let bounds = entry
                    .shapes
                    .iter()
                    .zip(&entry.placed)
                    .filter(|(shape, _)| shape.sense.takes_press())
                    .map(|(shape, placed)| {
                        let bounds = shape.shape.bounds();
                        let grow = (egui::Vec2::splat(shape.min_across) - bounds.size()).max(egui::Vec2::ZERO) / 2.0;
                        bounds.expand2(grow).intersect(placed.clip)
                    })
                    .filter(|rect| rect.is_positive())
                    .collect();
                found.get_or_insert_with(Vec::new).push((*layer, bounds));
            }
        }
        found
    })?;
    Some(
        layers
            .into_iter()
            .flat_map(|(layer, bounds)| {
                let to_screen = areas::layer_to_screen(ctx, layer);
                bounds.into_iter().map(move |rect| to_screen * rect)
            })
            .collect(),
    )
}

/// The hit areas the running pass has registered so far for the components `of` takes, in screen points: each shape's
/// bounds before and after growing to its least size across, and the clip it is registered under,
/// with its component and part.
pub(crate) fn hit_areas(ctx: &Context, of: impl Fn(Id) -> bool) -> Vec<(Id, Option<PartRef>, egui::Rect, egui::Rect, egui::Rect)> {
    let viewport = pass::current_viewport(ctx);
    let found: Vec<(Layer, Id, Option<PartRef>, egui::Rect, egui::Rect, egui::Rect)> = PerViewport::<Shapes>::with(ctx, viewport, |record| {
        let mut found = Vec::new();
        for (layer, roots) in &record.this {
            for (shape, placed) in roots.values().flat_map(|root| root.shapes.iter().zip(&root.placed)).filter(|(shape, _)| of(shape.owner)) {
                let bounds = shape.shape.bounds();
                let grow = (egui::Vec2::splat(shape.min_across) - bounds.size()).max(egui::Vec2::ZERO) / 2.0;
                found.push((*layer, shape.owner, shape.part, bounds, bounds.expand2(grow), placed.clip));
            }
        }
        found
    });
    found
        .into_iter()
        .map(|(layer, owner, part, bounds, rect, clip)| {
            let to_screen = areas::layer_to_screen(ctx, layer);
            (owner, part, to_screen * bounds, to_screen * rect, to_screen * clip)
        })
        .collect()
}

/// The parts of the root `root` that sense `sense` in last pass's shape record, in registration order.
#[cfg(feature = "testing")]
pub(crate) fn sensing_parts(ctx: &Context, root: Id, sense: craft_behavior::Sense) -> Vec<craft_behavior::PartRef> {
    let viewport = pass::current_viewport(ctx);
    PerViewport::<Shapes>::with(ctx, viewport, |record| {
        let mut parts = Vec::new();
        for layer in record.last.values() {
            if let Some(entry) = layer.get(&root) {
                parts.extend(entry.shapes.iter().filter(|shape| shape.sense.contains(sense)).filter_map(|shape| shape.part));
            }
        }
        parts
    })
}

/// The last bounds and clip of the shape of `part` of `member`, an arena root or a member of it (`None` for its own
/// shape), in its layer.
pub(crate) fn last_member_bounds(ctx: &Context, root: Id, member: Id, part: Option<PartRef>) -> Option<(Layer, Rect, Rect)> {
    PerViewport::<Shapes>::with(ctx, pass::current_viewport(ctx), |record| {
        record.last.iter().find_map(|(&layer, roots)| {
            let entry = roots.get(&root)?;
            let (shape, placed) = entry.shapes.iter().zip(&entry.placed).find(|(shape, _)| shape.owner == member && shape.part == part)?;
            Some((layer, shape.shape.bounds(), placed.clip))
        })
    })
}

/// The bounds of every component and part in last pass's shape record, keyed as focus stops are, by owner and part
/// (`None` for the component's own shapes). A move along a declared column or in a group of placed rows uses the full
/// shape of each member (`whole`). Other spatial moves measure the union of the shapes clipped to the viewport.
pub(crate) fn stop_bounds(ctx: &Context, whole: bool) -> std::collections::HashMap<(Id, Option<PartRef>), Rect> {
    let viewport = pass::current_viewport(ctx);
    PerViewport::<Shapes>::with(ctx, viewport, |record| {
        let mut bounds = std::collections::HashMap::new();
        for root in record.last.values().flat_map(|roots| roots.values()) {
            for (shape, placed) in root.shapes.iter().zip(&root.placed) {
                let full = shape.shape.bounds();
                let rect = if whole { full } else { full.intersect(placed.clip) };
                bounds.entry((shape.owner, shape.part)).and_modify(|all: &mut Rect| *all = all.union(rect)).or_insert(rect);
            }
        }
        bounds
    })
}

/// The bounds of the part `part` of `owner` (the arena root or a member) as the running pass registered it so far, or,
/// between passes, as the last pass did: pointer-only parts have no access node, so this record is where their place
/// is read. A run that reads a part it registered gets this pass's place, so what it shows never depends on an earlier
/// pass.
pub(crate) fn part_bounds(ctx: &Context, owner: Id, part: craft_behavior::PartRef) -> Option<egui::Rect> {
    owned_part_bounds(ctx, |shape_owner| shape_owner == owner, part)
}

/// Whether the part `part` of `owner` (the arena root or a member) senses all of `sense` in last pass's shape record.
pub(crate) fn part_senses(ctx: &Context, owner: Id, part: craft_behavior::PartRef, sense: craft_behavior::Sense) -> bool {
    let viewport = pass::current_viewport(ctx);
    PerViewport::<Shapes>::with(ctx, viewport, |record| {
        record
            .last
            .values()
            .flat_map(|roots| roots.values())
            .flat_map(|root| root.shapes.iter())
            .any(|shape| shape.owner == owner && shape.part == Some(part) && shape.sense.contains(sense))
    })
}

/// [`part_bounds`] of the owner whose AccessKit node is `node`, for a test that holds the node it found, not the id.
#[cfg(feature = "testing")]
pub(crate) fn node_part_bounds(ctx: &Context, node: crate::runtime::egui::access::NodeId, part: craft_behavior::PartRef) -> Option<egui::Rect> {
    owned_part_bounds(ctx, |shape_owner| crate::runtime::egui::access::node_id(shape_owner) == node, part)
}

fn owned_part_bounds(ctx: &Context, owner: impl Fn(Id) -> bool, part: craft_behavior::PartRef) -> Option<egui::Rect> {
    let viewport = pass::current_viewport(ctx);
    PerViewport::<Shapes>::with(ctx, viewport, |record| {
        record
            .this
            .values()
            .flat_map(|roots| roots.values())
            .flat_map(|root| root.shapes.iter().zip(&root.placed))
            .find(|(shape, _)| owner(shape.owner) && shape.part == Some(part))
            .map(|(shape, placed)| shape.shape.bounds().intersect(placed.clip))
    })
}

/// The bounds of the part `part` that senses `sense`, on a component other than `subject` and lying inside the
/// subject's own shapes in last pass's shape record: where a component's child keeps the part a drive acts on. When
/// several children match, the first by top edge, then start edge, then root id.
#[cfg(feature = "suite")]
pub(crate) fn child_part_bounds(ctx: &Context, subject: Id, part: craft_behavior::PartRef, sense: craft_behavior::Sense) -> Option<egui::Rect> {
    let viewport = pass::current_viewport(ctx);
    PerViewport::<Shapes>::with(ctx, viewport, |record| {
        let shapes = || record.last.values().flat_map(|roots| roots.values()).flat_map(|root| root.shapes.iter());
        let room = shapes().filter(|shape| shape.owner == subject).map(|shape| shape.shape.bounds()).reduce(|all, next| all.union(next))?;
        shapes()
            .filter(|shape| {
                shape.owner != subject && shape.part == Some(part) && shape.sense.contains(sense) && room.contains_rect(shape.shape.bounds())
            })
            .min_by(|a, b| {
                let (a_bounds, b_bounds) = (a.shape.bounds(), b.shape.bounds());
                a_bounds.min.y.total_cmp(&b_bounds.min.y).then(a_bounds.min.x.total_cmp(&b_bounds.min.x)).then(a.owner.value().cmp(&b.owner.value()))
            })
            .map(|shape| shape.shape.bounds())
    })
}

/// The parts in last pass's shape record that take a press (a click or a drag), each with its owner and bounds: with
/// the access tree, where the pointer-only ones lie, which have no node to read a place from.
#[cfg(feature = "suite")]
pub(crate) fn press_parts(ctx: &Context) -> Vec<(Id, craft_behavior::PartRef, egui::Rect)> {
    let viewport = pass::current_viewport(ctx);
    PerViewport::<Shapes>::with(ctx, viewport, |record| {
        record
            .last
            .values()
            .flat_map(|roots| roots.values())
            .flat_map(|root| root.shapes.iter())
            .filter(|shape| shape.sense.intersects(craft_behavior::Sense::CLICK | craft_behavior::Sense::DRAG))
            .filter_map(|shape| Some((shape.owner, shape.part?, shape.shape.bounds())))
            .collect()
    })
}

/// The roots and egui widgets the root viewport's latest pass registered: what bypass detection counts as made by
/// components.
#[cfg(feature = "testing")]
pub(crate) fn registered_widgets(ctx: &Context) -> std::collections::HashSet<Id> {
    PerViewport::<Shapes>::with(ctx, egui::ViewportId::ROOT, |record| {
        record
            .this
            .values()
            .flat_map(|roots| roots.iter())
            .filter(|(_, rec)| rec.live)
            .flat_map(|(root, rec)| std::iter::once(*root).chain(rec.widgets.iter().copied()))
            .collect()
    })
}

/// Whether `id` is a root, an egui widget that a component registered, or a widget a component made for its text or
/// editor part, in the running pass of `viewport`.
pub(crate) fn made_by_component(ctx: &Context, viewport: ViewportId, id: Id) -> bool {
    PerViewport::<Shapes>::with(ctx, viewport, |record| {
        #[cfg(feature = "suite")]
        {
            record.made_lookups += 1;
        }
        record.this_made.contains(&id)
    })
}

/// How many `made_by_component` lookups the running pass of `viewport` made so far, for the count trials.
#[cfg(feature = "suite")]
pub(crate) fn made_lookups(ctx: &Context, viewport: ViewportId) -> u32 {
    PerViewport::<Shapes>::with(ctx, viewport, |record| record.made_lookups)
}

/// The roots a press at a point goes to, each with the shape of it that wins it: its click's and its drag's (8.3, H7).
/// Among the roots under the point ([`Under`]), each resolves its own shapes by the arena rule, and the roots rank by
/// their winning shapes' place in the pass's paint order, top first. The top one takes every kind of press its shape
/// senses. Under a top shape that only drags (a window's resize grip), the click goes to the first root below whose
/// shape clicks; under one that only clicks (a button), the drag goes to the first root below whose shape drags, when
/// that root takes no click anywhere and that shape is no move band (`MOVE_BAND`). Under a top shape that clicks and
/// passes its drag (`Sense::PASSES_DRAG`), the drag goes to the next shape under it that drags: its own root's, else the
/// first root's below.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct PressWinners {
    pub click: Option<(Winner<Id>, Id)>,
    pub drag: Option<(Winner<Id>, Id)>,
    /// The topmost of the two: the one the top shape under the point won.
    top: Option<(Winner<Id>, Id)>,
}

impl PressWinners {
    /// The root that starts the press for its kinds of press, with the kinds it takes.
    pub(crate) fn senses_of(&self, root: Id) -> craft_behavior::Sense {
        let mut sense = craft_behavior::Sense::empty();
        if self.click.is_some_and(|(_, owner)| owner == root) {
            sense |= craft_behavior::Sense::CLICK;
        }
        if self.drag.is_some_and(|(_, owner)| owner == root) {
            sense |= craft_behavior::Sense::DRAG;
        }
        sense
    }

    /// The shape of `root` a press goes to: its click's, else its drag's.
    pub(crate) fn hit_of(&self, root: Id) -> Option<Winner<Id>> {
        [self.click, self.drag].into_iter().flatten().find(|(_, owner)| *owner == root).map(|(winner, _)| winner)
    }

    /// The shape of `root` that hovers: its topmost winner, so a member's drag-only shape over its root's own click
    /// shape (a node over its graph) hovers though the click is the root's; else `hit_of`.
    pub(crate) fn hover_of(&self, root: Id) -> Option<Winner<Id>> {
        self.top.filter(|(_, owner)| *owner == root).map(|(winner, _)| winner).or_else(|| self.hit_of(root))
    }
}

/// What lies under one point of a viewport, from last pass's shape record: the one answer a press and the hover read
/// (8.3). On the topmost layer under the point, the roots recorded there in the last pass stack in paint order; a
/// transformed body's layer shows its root's own shapes beneath everything on it. A shape counts only where its clip
/// shows it; at a point no clip on the layer holds (one automation names past the window), a shape counts when some of
/// it shows inside its clip. The members of an arena whose host withholds them (`withhold_members`) do not count.
/// Where egui's hit test gives the point to a widget no component made (a raw egui widget on top), no press or hover
/// goes to a root; where it gives it to a widget a component made for its own text, the press is that widget's and the
/// hover goes to that component's topmost shape under the point. A layer's own widget, beneath everything on the layer
/// ([`record_layer_widget`]), is no widget there. The roots that contain the point are those with a shape under it
/// either way.
///
/// Hover shows where a press goes: the press winners' shapes hover, and so does the topmost shape under the point when
/// it takes no press (a label with a tooltip over a clickable row). A shape that takes a press and loses it does not.
#[derive(Clone, Debug, Default)]
pub(crate) struct Under {
    /// The roots a press at the point starts on.
    pub press: PressWinners,
    /// The shape that hovers beside the press winners, with its root: the topmost shape under the point when it takes
    /// no press, or the topmost one of the component whose text widget takes the press.
    pub hover_top: Option<(Winner<Id>, Id)>,
    /// Every root with a shape under the point, on top or not: the roots that contain the pointer.
    pub over: SmallVec<[Id; 4]>,
    /// Every component (root or member) that owns a shape under the point, on top or not.
    pub owners: SmallVec<[Id; 4]>,
    /// The roots' own parts with a shape under the point, on top or not, each with its root: a collection's row that
    /// contains the pointer under the row's own shapes.
    pub parts: SmallVec<[(Id, PartRef); 4]>,
}

impl Under {
    /// The shape of `root` that hovers beside the press winners ([`Under::hover_top`]).
    pub(crate) fn hover_top_of(&self, root: Id) -> Option<Winner<Id>> {
        self.hover_top.filter(|(_, owner)| *owner == root).map(|(winner, _)| winner)
    }

    /// Whether a shape of the component `id` hovers: a press winner, or the shape that hovers beside them.
    fn hovers(&self, id: Id) -> bool {
        [self.press.click, self.press.drag, self.hover_top].into_iter().flatten().any(|(winner, _)| winner.owner == id)
    }

    /// Whether a shape of `root` lies under the point.
    pub(crate) fn contains(&self, root: Id) -> bool {
        self.over.contains(&root)
    }
}

/// The press winners at `at` for egui's press targets `targets` ([`Under::press`]): the pass's hover answer when the
/// press is at the hover point, else found once per point and targets. A secondary press (`button`) is resolved among
/// the shapes that sense `Sense::CONTEXT_CLICK` alone: a shape on top that takes no context click passes it to the next
/// one under it, so a box that only drags leaves a right-click to the page beneath. A middle press likewise passes the
/// shapes that sense `Sense::PASSES_MIDDLE`.
pub(crate) fn press_winners(ctx: &Context, at: Pos2, targets: PressTargets, button: PointerButton) -> PressWinners {
    let held = frame_raw(ctx).mods;
    let mods = if button == PointerButton::Primary {
        PerViewport::<Memory>::with(ctx, pass::current_viewport(ctx), |memory| memory.primary_press_mods.unwrap_or(held))
    } else {
        held
    };
    press_winners_with(ctx, at, targets, button, mods)
}

fn press_winners_with(ctx: &Context, at: Pos2, targets: PressTargets, button: PointerButton, mods: Mods) -> PressWinners {
    let viewport = pass::current_viewport(ctx);
    if button == PointerButton::Secondary {
        return find_under(ctx, viewport, at, targets, Some((button, mods))).press;
    }
    let held = frame_raw(ctx).mods;
    let found = PerViewport::<Shapes>::with(ctx, viewport, |record| {
        // Hover is qualified by held modifiers, not the modifiers saved with a button down. Reusing it after
        // Alt was released in the same input batch would give the press back to the control under the region.
        // The hover answer is a primary press's: a middle press can pass over the shapes that won it.
        let hover = (button != PointerButton::Middle && (!record.last_qualified || (button == PointerButton::Primary && mods == held)))
            .then_some(&record.hover)
            .and_then(|hover| hover.as_ref())
            .filter(|(point, asked, _)| *point == at && *asked == targets)
            .map(|(_, _, under)| under.press);
        hover.or_else(|| {
            record
                .winner
                .as_ref()
                .filter(|(point, asked, which, held, _)| *point == at && *asked == targets && *which == button && *held == mods)
                .map(|(_, _, _, _, under)| under.press)
        })
    });
    if let Some(found) = found {
        return found;
    }
    let under = find_under(ctx, viewport, at, targets, Some((button, mods)));
    let found = under.press;
    PerViewport::<Shapes>::with(ctx, viewport, |record| record.winner = Some((at, targets, button, mods, under)));
    found
}

/// What lies under `at` in the running pass's viewport for a primary press there with egui's press targets `targets`:
/// the press winners, under the press's captured modifiers, the shape that hovers beside them and the roots there.
pub(crate) fn under_at(ctx: &Context, at: Pos2, targets: PressTargets) -> Under {
    let viewport = pass::current_viewport(ctx);
    let held = frame_raw(ctx).mods;
    let mods = PerViewport::<Memory>::with(ctx, viewport, |memory| memory.primary_press_mods.unwrap_or(held));
    find_under(ctx, viewport, at, targets, Some((PointerButton::Primary, mods)))
}

/// Whether `part` of `owner` would hover at the pass's last secondary release without pointer capture.
pub(crate) fn secondary_release_on(ctx: &Context, owner: Id, part: PartRef) -> bool {
    let pointer = pass_pointer(ctx);
    let Some(up) = pointer.frame.as_ref().and_then(|frame| frame.releases.iter().rfind(|up| up.button == PointerButton::Secondary)) else {
        return false;
    };
    let under = under_at(ctx, up.pos, pointer.press_targets);
    [under.press.click, under.press.drag, under.hover_top].into_iter().flatten().any(|(winner, _)| winner.owner == owner && winner.part == Some(part))
}

/// The shape of `root` that hovers at `at`, a screen point that the pointer may have left later in this pass, by the rule of
/// the pass's own hover ([`Under`]); `None` where something else lies on top or the root has no shape there.
pub(crate) fn hover_at(ctx: &Context, root: Id, at: Pos2) -> Option<Winner<Id>> {
    let under = under_at(ctx, at, pass_pointer(ctx).press_targets);
    under.press.hover_of(root).or_else(|| under.hover_top_of(root))
}

/// The primary press's owner, or the predicted owner when queried without a primary press in this pass.
/// Focus, body presses and wheel ownership share the captured down modifiers; a hover query uses held modifiers.
pub(crate) fn press_winner(ctx: &Context, at: Pos2, targets: PressTargets) -> Option<(Winner<Id>, Id)> {
    let frame = frame_raw(ctx);
    // H0 admits at most one button press per pass: a primary down cannot be hidden by a later secondary down.
    let winners = if frame.press.is_some_and(|press| press.button == PointerButton::Primary) {
        press_winners(ctx, at, targets, PointerButton::Primary)
    } else {
        press_winners_with(ctx, at, targets, PointerButton::Primary, frame.mods)
    };
    winners.click.or(winners.drag)
}

/// Reads what lies under the running pass's hover point in `viewport` (`None` while the pointer is not in the window),
/// and whether a press was open when the pass began: then only that press's target hovers. `f` runs inside the shape
/// record's borrow.
pub(crate) fn with_hover<R>(ctx: &Context, viewport: ViewportId, f: impl FnOnce(Option<&Under>, bool) -> R) -> R {
    PerViewport::<Shapes>::with(ctx, viewport, |record| f(record.hover.as_ref().map(|(_, _, under)| under), record.captured))
}

/// A shape a memoized view's run sensed ([`Sensed::hover`]): its kind, root, owner and part.
type SensedShape = (u8, Id, Id, Option<PartRef>);

/// What pointer sensing gives a memoized view's run in the running pass (`runtime::lazy`): of the components that own
/// shapes the run registered (arena roots and members) and of its egui widgets, the ones under the pass's hover point
/// and what they win there. A component's facts are its own: a member's view sees a move over a sibling member or its
/// root as nothing. Equal answers in two passes mean every hover, part and pointer-over fact the run's components read
/// is the same; a hover position is not part of it, as the code that reads one marks itself ([`follows_pointer`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Sensed {
    /// The press winners and the shape that hovers beside them (`Under`), each as its kind, root, owner and part, of
    /// the run's components. None while a press is open: only the press's target hovers, and the press runs it.
    hover: SmallVec<[SensedShape; 3]>,
    /// The run's components with a shape under the point.
    over: SmallVec<[Id; 4]>,
    /// The own parts of the run's roots with a shape under the point (`Under::parts`).
    parts: SmallVec<[(Id, PartRef); 4]>,
    /// The run's egui widgets that contain the point, then its click and drag targets there.
    widgets: SmallVec<[Id; 4]>,
}

impl Sensed {
    /// Nothing of the run lies under the pointer.
    pub(crate) fn is_empty(&self) -> bool {
        self.hover.is_empty() && self.over.is_empty() && self.parts.is_empty() && self.widgets.is_empty()
    }
}

/// What pointer sensing gives the components `sensors` and egui widgets `widgets` of a run in the running pass
/// ([`Sensed`]): read from the pass's one resolution at the hover point.
pub(crate) fn sensed(ctx: &Context, sensors: &IdSet, widgets: &IdSet) -> Sensed {
    PerViewport::<Shapes>::with(ctx, pass::current_viewport(ctx), |record| {
        let mut sensed = Sensed::default();
        if let Some((_, _, under)) = &record.hover
            && !sensors.is_empty()
        {
            if !record.captured {
                let found = [under.press.click, under.press.drag, under.hover_top];
                for (kind, (winner, root)) in (0u8..).zip(found).filter_map(|(kind, found)| Some((kind, found?))) {
                    if sensors.contains(&winner.owner) {
                        sensed.hover.push((kind, root, winner.owner, winner.part));
                    }
                }
            }
            sensed.over.extend(under.owners.iter().copied().filter(|owner| sensors.contains(owner)));
            sensed.parts.extend(under.parts.iter().copied().filter(|(root, _)| sensors.contains(root)));
        }
        if let Some((contains, click, drag)) = &record.hover_widgets
            && !widgets.is_empty()
        {
            sensed.widgets.extend(contains.iter().chain(click).chain(drag).copied().filter(|widget| widgets.contains(widget)));
        }
        sensed
    })
}

/// The running pass's hover point, screen points; `None` while the pointer is not in the window.
pub(crate) fn hover_point(ctx: &Context) -> Option<Pos2> {
    with_frame(ctx, |_, hover| hover)
}

/// The own parts of the root `root` with a shape under the running pass's hover point, on top or not
/// (`Under::parts`), by the pass's one resolution: the parts that contain the pointer.
pub(crate) fn parts_under(ctx: &Context, root: Id) -> SmallVec<[PartRef; 4]> {
    PerViewport::<Shapes>::with(ctx, pass::current_viewport(ctx), |record| {
        record
            .hover
            .as_ref()
            .map_or_else(SmallVec::new, |(_, _, under)| under.parts.iter().filter(|(owner, _)| *owner == root).map(|(_, part)| *part).collect())
    })
}

/// Whether a shape the component `id` registered shows hover in the running pass, by the pass's one resolution of
/// what lies under the pointer: it takes the press there, or it is the topmost shape and takes none. A
/// container reads it for the components in its body before they run. While a press is open it holds for none: only
/// the press's target hovers, and that target reads it from its press.
pub fn hovers(ctx: &Context, id: Id) -> bool {
    with_hover(ctx, pass::current_viewport(ctx), |under, captured| !captured && under.is_some_and(|under| under.hovers(id)))
}

/// Whether a shape of the component `id` would show hover ([`hovers`]) if no press were open: a row of a menu reads it
/// under the held press that opened the menu, whose target is the menu's opener.
pub(crate) fn hovers_under_press(ctx: &Context, id: Id) -> bool {
    with_hover(ctx, pass::current_viewport(ctx), |under, _| under.is_some_and(|under| under.hovers(id)))
}

/// Whether the topmost shape under the running pass's hover point is another component's than `id`, neither its own nor
/// one of its arena's. `id` can still hover there ([`hovers`]): it takes the press a shape over it does not. False
/// while a press is open, which keeps the pointer on its target.
pub(crate) fn covered(ctx: &Context, id: Id) -> bool {
    with_hover(ctx, pass::current_viewport(ctx), |under, captured| {
        let top = under.filter(|_| !captured).and_then(|under| under.hover_top.or(under.press.top));
        top.is_some_and(|(winner, root)| winner.owner != id && root != id)
    })
}

/// Whether a shape of the root or member `id` lies under the running pass's hover point, on top or not.
pub(crate) fn over(ctx: &Context, id: Id) -> bool {
    with_hover(ctx, pass::current_viewport(ctx), |under, _| under.is_some_and(|under| under.contains(id) || under.owners.contains(&id)))
}

/// The resolutions of what lies under a point the running viewport's latest pass made.
#[cfg(feature = "testing")]
pub(crate) fn resolutions(ctx: &Context) -> u32 {
    PerViewport::<Shapes>::with(ctx, pass::current_viewport(ctx), |record| record.resolutions)
}

/// The root records the running viewport's latest pass added to its shape record.
#[cfg(feature = "testing")]
pub(crate) fn records_created(ctx: &Context) -> u32 {
    PerViewport::<Shapes>::with(ctx, pass::current_viewport(ctx), |record| record.created)
}

/// What lies under `at` ([`Under`]); with `context`, for a secondary press: its press winners only among the shapes
/// that sense `Sense::CONTEXT_CLICK`.
fn find_under(ctx: &Context, viewport: ViewportId, at: Pos2, targets: PressTargets, press: Option<(PointerButton, Mods)>) -> Under {
    let held = frame_raw(ctx).mods;
    let (button, pressed_mods) = press.unwrap_or((PointerButton::Primary, held));
    let context = button == PointerButton::Secondary;
    #[cfg(feature = "testing")]
    PerViewport::<Shapes>::with(ctx, viewport, |record| record.resolutions += 1);
    let Some(layer) = areas::layer_at(ctx, at).or_else(|| layer_past_window(ctx, viewport, at)) else {
        return Under::default();
    };
    let to_layer = |layer: Layer| areas::layer_map(ctx, layer).map_or(at, |map| map.to_layer(at));
    let body = PerViewport::<Shapes>::with(ctx, viewport, |record| record.last_bodies.get(&layer).copied());
    let beneath = body.map(|(root, parent)| (root, parent, to_layer(parent)));
    let on_layer = to_layer(layer);
    let withheld = withheld_roots(ctx, viewport);
    PerViewport::<Shapes>::with(ctx, viewport, |record| {
        // Bottom to top: the body layer's root on its own layer, then the roots on the layer in paint order.
        let mut stack: Vec<(u8, Id, &RootRecord, Pos2)> = Vec::new();
        if let Some((root, parent, point)) = beneath
            && let Some(entry) = record.last.get(&parent).and_then(|roots| roots.get(&root))
        {
            stack.push((0, root, entry, point));
        }
        if let Some(roots) = record.last.get(&layer) {
            stack.extend(roots.iter().map(|(root, entry)| (1, *root, entry, on_layer)));
        }
        let shown = stack.iter().any(|(_, _, entry, point)| entry.placed.iter().any(|placed| placed.clip.contains(*point)));
        let click = targets.click.filter(|widget| !record.last_grounds.contains(widget));
        let text_of = click.and_then(|widget| record.last_texts.get(&widget).copied());
        let foreign = text_of.is_none() && click.is_some_and(|widget| !registered_in(&record.last, widget));
        let mut under = Under::default();
        // The topmost shape under the point (of the text widget's component, when one takes the press), and each root's
        // topmost shape that takes a press, ranked by tier and then by the place in paint order of the registration
        // that recorded it.
        let mut top: Option<((u8, u32), Winner<Id>, Id)> = None;
        let mut ranked = Vec::new();
        for (tier, root, entry, point) in stack {
            let members = !withheld.contains(&root);
            let shows = |index: usize| {
                let (shape, placed) = (&entry.shapes[index], entry.placed[index]);
                if shown { placed.clip.contains(point) } else { shape.shape.bounds().intersects(placed.clip) }
            };
            let kept: Vec<usize> = (0..entry.shapes.len())
                .filter(|&index| (members || entry.shapes[index].owner == root) && entry.shapes[index].hits(point) && shows(index))
                .collect();
            if kept.is_empty() {
                continue;
            }
            if !under.over.contains(&root) {
                under.over.push(root);
            }
            for &index in &kept {
                let shape = &entry.shapes[index];
                if shape.primary_modifiers.is_some_and(|required| required != held) {
                    continue;
                }
                if !under.owners.contains(&shape.owner) {
                    under.owners.push(shape.owner);
                }
                if let Some(part) = shape.part.filter(|_| shape.owner == root)
                    && !under.parts.contains(&(root, part))
                {
                    under.parts.push((root, part));
                }
            }
            // The winner among the shapes at `indices` by `kind`, with its rank.
            let pick = |indices: &[usize], kind: ResolveFor| {
                let qualified: Vec<usize>;
                let indices = if record.last_qualified {
                    qualified = indices
                        .iter()
                        .copied()
                        .filter(|&index| {
                            entry.shapes[index].primary_modifiers.is_none_or(|required| match kind {
                                ResolveFor::Hover => required == held,
                                ResolveFor::Press => button == PointerButton::Primary && required == pressed_mods,
                                _ => false,
                            })
                        })
                        .collect();
                    &qualified
                } else {
                    indices
                };
                let mut shapes: Vec<Shape<Id>> = indices.iter().map(|&index| entry.shapes[index].clone()).collect();
                if context && kind == ResolveFor::Press {
                    // A context-only part is a click candidate for this secondary press, while
                    // its unmodified sense must still let primary presses reach what is below.
                    for shape in &mut shapes {
                        if shape.sense.contains(craft_behavior::Sense::CONTEXT_CLICK) {
                            shape.sense.insert(craft_behavior::Sense::CLICK);
                        }
                    }
                }
                resolve(&shapes, point, kind).map(|mut winner| {
                    winner.index = indices[winner.index];
                    ((tier, entry.placed[winner.index].order), winner)
                })
            };
            let owned: Vec<usize>;
            let hovering: &[usize] = match text_of {
                Some(owner) => {
                    owned = kept.iter().copied().filter(|&index| entry.shapes[index].owner == owner).collect();
                    &owned
                }
                None => &kept,
            };
            if let Some((rank, winner)) = pick(hovering, ResolveFor::Hover)
                && top.as_ref().is_none_or(|(best, ..)| rank > *best)
            {
                top = Some((rank, winner, root));
            }
            let takes_button = |index: &usize| {
                let sense = entry.shapes[*index].sense;
                match button {
                    PointerButton::Secondary => !sense.takes_press() || sense.contains(craft_behavior::Sense::CONTEXT_CLICK),
                    PointerButton::Middle => !sense.contains(craft_behavior::Sense::PASSES_MIDDLE),
                    _ => true,
                }
            };
            let button_kept: Vec<usize>;
            let pressable: &[usize] = if matches!(button, PointerButton::Secondary | PointerButton::Middle) {
                button_kept = kept.iter().copied().filter(takes_button).collect();
                &button_kept
            } else {
                &kept
            };
            if let Some((rank, winner)) = pick(pressable, ResolveFor::Press) {
                // A shape that passes its drag keeps the click; the root's next shape under it that drags follows it
                // in the ranking, at its rank: the stable sort in `winners_of` keeps it right after the winner.
                let passes = winner.sense.contains(craft_behavior::Sense::CLICK | craft_behavior::Sense::PASSES_DRAG)
                    && !winner.sense.contains(craft_behavior::Sense::DRAG);
                let below = passes
                    .then(|| {
                        let dragging: Vec<usize> = pressable
                            .iter()
                            .copied()
                            .filter(|&index| {
                                let shape = &entry.shapes[index];
                                index != winner.index
                                    && shape.sense.contains(craft_behavior::Sense::DRAG)
                                    && (!winner.drag_to_root || shape.owner == root)
                            })
                            .collect();
                        pick(&dragging, ResolveFor::Press)
                    })
                    .flatten();
                ranked.push((rank, winner, root, entry.click));
                if let Some((_, under)) = below {
                    ranked.push((rank, under, root, entry.click));
                }
            }
        }
        if foreign {
            return under;
        }
        if text_of.is_none() {
            under.press = winners_of(ranked);
        }
        under.hover_top = top.filter(|(_, winner, _)| text_of.is_some() || !winner.sense.takes_press()).map(|(_, winner, root)| (winner, root));
        under
    })
}

/// A candidate shape under a point: its rank, the winner it makes, its root and whether the root takes clicks
/// anywhere.
type Ranked = ((u8, u32), Winner<Id>, Id, bool);

/// The press winners among `ranked`, each root's topmost shape under a point that takes a press with its rank and
/// whether the root takes clicks anywhere, and under a top shape that passes its drag the root's next shape that drags:
/// by the per-kind rule of [`PressWinners`].
fn winners_of(mut ranked: Vec<Ranked>) -> PressWinners {
    ranked.sort_by_key(|entry| std::cmp::Reverse(entry.0));
    let mut winners = PressWinners::default();
    for (_, winner, root, root_clicks) in ranked {
        let (clicks, drags) = (winner.sense.contains(craft_behavior::Sense::CLICK), winner.sense.contains(craft_behavior::Sense::DRAG));
        match (winners.click.is_some(), winners.drag.is_some()) {
            // The top root takes what its shape senses; one that takes both kinds takes the whole press.
            (false, false) => {
                winners.top = (clicks || drags).then_some((winner, root));
                winners.click = clicks.then_some((winner, root));
                winners.drag = drags.then_some((winner, root));
                if clicks && drags {
                    break;
                }
            }
            // Under a top shape that only drags, the first one below that clicks takes the click.
            (false, true) => {
                if clicks {
                    winners.click = Some((winner, root));
                    break;
                }
            }
            // Under a top shape that only clicks, the first root below whose shape drags takes the drag, unless the
            // root takes clicks anywhere: a drag-only root (a scroll view) is dragged from a button in it. A move band
            // is not: a press on a control over the band (a title bar's Home, a menu title, a caption button) never
            // moves the window, and its double click never zooms it. Under a top shape that passes its drag, the next
            // shape that drags takes it, in the same root or one below, a move band too.
            (true, false) => {
                let passes = winners.click.is_some_and(|(top, _)| top.sense.contains(craft_behavior::Sense::PASSES_DRAG));
                let root_target = winners.click.is_some_and(|(top, owner)| top.drag_to_root && root != owner);
                let band = winner.part.is_some_and(|part| part.key == MOVE_BAND);
                if drags && !root_target && (passes || !(clicks || root_clicks || band)) {
                    winners.drag = Some((winner, root));
                }
                break;
            }
            (true, true) => break,
        }
    }
    winners
}

/// The layer a press past the window goes to, where egui has none (only automation names such a point: a document
/// point off the window): the topmost layer of last pass's shape record with a shape there that takes a press and
/// shows some of itself inside its clip.
fn layer_past_window(ctx: &Context, viewport: ViewportId, at: Pos2) -> Option<Layer> {
    let mut layers: Vec<Layer> = PerViewport::<Shapes>::with(ctx, viewport, |record| record.last.keys().copied().collect());
    layers.sort_by_key(|layer| std::cmp::Reverse(areas::layer_position(ctx, *layer)));
    layers.into_iter().find(|layer| {
        let point = areas::layer_map(ctx, *layer).map_or(at, |map| map.to_layer(at));
        PerViewport::<Shapes>::with(ctx, viewport, |record| {
            record.last.get(layer).is_some_and(|roots| {
                roots.values().any(|entry| {
                    entry
                        .shapes
                        .iter()
                        .zip(&entry.placed)
                        .any(|(shape, placed)| shape.sense.takes_press() && shape.hits(point) && shape.shape.bounds().intersects(placed.clip))
                })
            })
        })
    })
}

/// Whether some root registered the egui widget `widget` in `layers`.
fn registered_in(layers: &LayerRecord, widget: Id) -> bool {
    layers.values().any(|roots| roots.values().any(|root| root.widgets.contains(&widget)))
}

/// A primary click on a component's selection part.
#[derive(Clone, Copy, Debug)]
#[non_exhaustive]
pub struct SelectionClick {
    /// The release position in the component's layer space.
    pub pos: Pos2,
    /// The modifiers at release, including latched modifiers.
    pub mods: Mods,
}

/// The press machines of the component text widgets whose clicks are read ([`text_click`]), by widget.
#[derive(Default)]
struct TextClicks {
    /// The machines for widgets shown in the current or previous pass.
    by_widget: IdMap<TextClick>,
}

impl crate::runtime::frame::Stored for TextClicks {}

/// Discards the old viewport's text presses before new input can read them.
pub(crate) fn clear_text_presses(ctx: &Context, viewport: ViewportId) {
    let _ = PerViewport::<TextClicks>::with_existing(ctx, viewport, |clicks| clicks.by_widget.clear());
}

/// One text widget's press machine and what it reported in the pass it last ran in.
#[derive(Default)]
struct TextClick {
    /// The last pass in which the widget was shown.
    pass: Option<u64>,
    /// The widget's primary press.
    machine: PressMachine<Id>,
    /// The selection set on press, usually a collapsed caret.
    initial_selection: Option<(usize, usize)>,
    /// Whether the press changed a Shift selection, extended it on press, or extended it while held.
    selected: bool,
    /// The click position and modifiers as they were in the release pass.
    held_click: Option<SelectionClick>,
    /// The click reported in `pass`.
    click: Option<SelectionClick>,
}

impl TextClick {
    fn captured(&self) -> bool {
        self.machine.start().is_some() && !self.machine.release_held()
    }
}

/// Steps the widget's primary press once per pass. A release within slop can click at any duration. Changing the
/// selection on a Shift press, or extending it on a single press or during any held press, cancels the click.
/// The press also ends if activation becomes unavailable, Escape cancels it, the window loses focus, or the widget
/// is absent for a pass.
/// The selections contain the caret and anchor character indices, in that order, before and after the widget runs.
pub(crate) fn text_click(
    ctx: &Context,
    widget: Id,
    layer: Layer,
    can_activate: bool,
    selection_before: Option<(usize, usize)>,
    selection: Option<(usize, usize)>,
) -> Option<SelectionClick> {
    let viewport = pass::current_viewport(ctx);
    let pass_nr = pass::pass_nr(ctx, viewport);
    if !can_activate {
        PerViewport::<TextClicks>::with(ctx, viewport, |clicks| clicks.by_widget.remove(&widget));
        return None;
    }
    let pointer = pass_pointer(ctx);
    let frame = pointer.frame.as_ref()?;
    let primary = frame.press.filter(|press| press.button == PointerButton::Primary);
    let takes =
        pointer.press_targets.click == Some(widget) && primary.is_some_and(|press| sampler::root_takes_press(ctx, None, layer, press.origin, false));
    // egui's text widget selects by drag once a press moves past egui's click distance: past the lesser of the two, a
    // press selects and does not click.
    let slop = frame.slop.min(crate::runtime::egui::input::max_click_dist(ctx));
    let extends_on_press = crate::runtime::egui::input::extends_selection_on_press(ctx);
    let layer_map = areas::layer_map(ctx, layer);
    let to_layer = |pos| layer_map.map_or(pos, |map| map.to_layer(pos));
    let primary_release = frame.releases.iter().rfind(|up| up.button == PointerButton::Primary);
    let release = primary_release.zip(frame.release_mods.of(PointerButton::Primary)).map(|(up, mods)| SelectionClick { pos: to_layer(up.pos), mods });
    let cancel = cancel_of_pass(ctx);
    crate::runtime::frame::register_end_sweep(ctx, std::any::TypeId::of::<TextClicks>(), sweep_text_clicks);
    let input = PassInput::new(&pointer.events, slop, frame.pos.unwrap_or(Pos2::ZERO), pointer.primary_down).delta(frame.delta);
    let (click, release_held) = PerViewport::<TextClicks>::with(ctx, viewport, |clicks| {
        let state = clicks.by_widget.entry(widget).or_default();
        if state.pass == Some(pass_nr) {
            return (state.click, false);
        }
        // A cancelled capture can still owe delivery of a release that already completed.
        if cancel.is_some() && !state.machine.release_held() {
            *state = TextClick { pass: Some(pass_nr), ..TextClick::default() };
            return (None, false);
        }
        state.pass = Some(pass_nr);
        let start = state.machine.start();
        let was_held = state.machine.release_held();
        // The selection belongs to the pass's new primary press, if any, even if the
        // previous press released in this pass.
        if !was_held && primary.is_none() && start.is_some() {
            state.selected |= selection != state.initial_selection && selection.is_some_and(|(caret, anchor)| caret != anchor);
        }
        let held_click = state.held_click;
        let reported_release = release.filter(|_| !state.selected);
        let step = state.machine.step(input, |_, button| {
            (cancel.is_none() && takes && button == PointerButton::Primary).then(|| PressPick::new(widget, Sense::CLICK | Sense::DRAG))
        });
        let new_press = state.machine.start() != start;
        if new_press {
            state.initial_selection = selection;
            // A single press can extend an existing selection immediately. A changed Shift selection also cancels
            // the click when it collapses to a caret. Other multiple presses establish their word or line selection
            // as the baseline; extending it later still cancels the click.
            state.selected = primary.is_some_and(|press| press.clicks == 1 || extends_on_press)
                && selection != selection_before
                && selection.is_some_and(|(caret, anchor)| extends_on_press || caret != anchor);
        }
        let release_held = state.machine.release_held();
        if !release_held || !was_held || new_press {
            state.held_click = release.filter(|_| release_held && !state.selected);
        }
        state.click = match step.phase {
            Some(PressPhase::Release { pos, click: true, .. }) if step.activated == Some(widget) => {
                if was_held {
                    held_click
                } else {
                    reported_release.map(|release| SelectionClick { pos: to_layer(pos), mods: release.mods })
                }
            }
            _ => None,
        };
        (state.click, release_held)
    });
    // A release in the pass that still owed the press's first report is reported in the next pass.
    if release_held {
        crate::runtime::egui::repaint::request(ctx);
    }
    click
}

/// Drops presses for text widgets that were absent or still held when a cancel reached the pass.
fn sweep_text_clicks(ctx: &Context) {
    let viewport = pass::current_viewport(ctx);
    let pass_nr = pass::pass_nr(ctx, viewport);
    let cancelled = cancel_of_pass(ctx).is_some();
    PerViewport::<TextClicks>::with(ctx, viewport, |clicks| {
        clicks.by_widget.retain(|_, state| state.pass == Some(pass_nr) && !(cancelled && state.captured()));
    });
}

/// Reads the click of a text widget in the running pass.
pub(crate) fn reported_text_click(ctx: &Context, widget: Id) -> Option<SelectionClick> {
    let viewport = pass::current_viewport(ctx);
    let pass_nr = pass::pass_nr(ctx, viewport);
    PerViewport::<TextClicks>::with(ctx, viewport, |clicks| {
        clicks.by_widget.get(&widget).filter(|state| state.pass == Some(pass_nr)).and_then(|state| state.click)
    })
}

/// Whether egui gives the latest press to a component's text widget (a focused field's), as `targets` name its
/// widgets: the press is that text's, though it goes to no root and has no winner (`find_under`).
pub(crate) fn text_takes_press(ctx: &Context, targets: PressTargets) -> bool {
    PerViewport::<Shapes>::with(ctx, pass::current_viewport(ctx), |record| {
        targets.click.is_some_and(|widget| !record.last_grounds.contains(&widget) && record.last_texts.contains_key(&widget))
    })
}

/// Whether the egui widget `widget`, one of the latest press's targets, is one no component registered or made for its
/// text, and no layer shows beneath everything on it, in the pass the press was hit-tested against: a raw egui widget.
pub(crate) fn foreign_target(ctx: &Context, widget: Id) -> bool {
    PerViewport::<Shapes>::with(ctx, pass::current_viewport(ctx), |record| {
        !registered_in(&record.last, widget) && !record.last_texts.contains_key(&widget) && !record.last_grounds.contains(&widget)
    })
}

/// Whether the press that egui gives `targets` went down on a raw egui widget that only drags. egui gives no click target
/// where a drag-only widget is on top (a resize grip over a layer's or a window's edge): a root under a raw egui one
/// ([`foreign_target`]) keeps its click there, but a drag is that widget's.
pub(crate) fn foreign_drag_only(ctx: &Context, targets: PressTargets) -> bool {
    targets.click.is_none() && targets.drag.is_some_and(|widget| foreign_target(ctx, widget))
}

/// The ids of the layers under `parent` that have a transform (a node graph's transformed body), and of those under
/// them in turn: a press on one of them is a press on content of `parent`'s window region even though no part of
/// `parent` lies under the pointer there. An untransformed child, such as a popup, is left out with everything under it.
pub fn transformed_sublayers(ctx: &egui::Context, parent: crate::runtime::egui::LayerId) -> Vec<egui::Id> {
    crate::runtime::egui::areas::transformed_descendants(ctx, parent).into_iter().map(|layer| layer.id).collect()
}

/// Every shape of the last pass on the topmost layer at `at` (screen points) whose area contains it, as
/// `(owner, part)`, sensing or not, in no particular order; empty where no layer is. The hit record a press is
/// classified on, for rules that ask what lies under a point rather than who wins it.
pub fn shapes_at(ctx: &Context, at: Pos2) -> Vec<(Id, Option<PartRef>)> {
    let Some(layer) = areas::layer_at(ctx, at) else { return Vec::new() };
    // Every shape recorded on a layer lies in that layer's space.
    let at = areas::layer_map(ctx, layer).map_or(at, |map| map.to_layer(at));
    PerViewport::<Shapes>::with(ctx, pass::current_viewport(ctx), |record| {
        record
            .last
            .get(&layer)
            .into_iter()
            .flat_map(|roots| roots.values())
            .flat_map(|root| root.shapes.iter())
            .filter(|shape| shape.hits(at))
            .map(|shape| (shape.owner, shape.part))
            .collect()
    })
}

/// The owner and part a press at `at` would grab in the last pass, ranked by the runtime's own hit priorities (the
/// sibling of [`shapes_at`], which lists every shape unranked): the click's winner, else the drag's. At the pass's hover
/// point it reads the pass's one resolution; elsewhere egui's own widgets are not consulted, so a raw egui widget does
/// not hide the components under it.
pub fn press_winner_at(ctx: &Context, at: Pos2) -> Option<(Id, Option<PartRef>)> {
    let viewport = pass::current_viewport(ctx);
    let hovered = PerViewport::<Shapes>::with(ctx, viewport, |record| {
        record.hover.as_ref().filter(|(point, ..)| *point == at).map(|(_, _, under)| under.press)
    });
    let winners = hovered.unwrap_or_else(|| find_under(ctx, viewport, at, PressTargets::default(), None).press);
    winners.click.or(winners.drag).map(|(winner, _)| (winner.owner, winner.part))
}

/// The open press a descendant of an owner holds: its part and where it started.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct HeldPress {
    /// The part the press holds.
    pub part: Option<PartRef>,
    /// Where the press started, in screen points.
    pub origin: Pos2,
}

/// The open press held by a descendant of `owner`, with its part and start, beside [`active_part`]; `None` when no
/// press is held there.
///
/// A press is `owner`'s when the component it went down on is `owner` or ran inside it, by the run stack of the pass the
/// press resolved over (the chain recorded where the press was captured), so an overlapping sibling's press is not.
/// `part` is the part the pressed component or one it ran inside holds, `None` for a press on a surface. Every pass of a
/// frame reads the same answer: the start and the chain are kept from the press's own event until its release.
pub fn held_press_in(ctx: &Context, owner: Id) -> Option<HeldPress> {
    if !press_captured(ctx) {
        return None;
    }
    let viewport = pass::current_viewport(ctx);
    let (origin, chain) = PerViewport::<Memory>::with(ctx, viewport, |memory| {
        let origin = memory.press_origin.filter(|_| memory.held && memory.press_chain.contains(&owner))?;
        Some((origin, memory.press_chain.clone()))
    })?;
    let part = PerViewport::<Shapes>::with(ctx, viewport, |record| {
        record.pressed_parts.iter().find(|(holder, _)| chain.contains(holder)).map(|(_, part)| *part)
    });
    Some(HeldPress { part, origin })
}

/// Where the press of the held button went down, whatever it went down on; `None` while no button is held.
pub(crate) fn held_press_origin(ctx: &Context) -> Option<Pos2> {
    PerViewport::<Memory>::with(ctx, pass::current_viewport(ctx), |memory| memory.press_origin.filter(|_| memory.held))
}

/// Where egui's held button press began and the top layer there when it went down; `None` while no button is down.
pub(crate) fn egui_held_press(ctx: &Context) -> Option<(Pos2, Option<Layer>)> {
    PerViewport::<Memory>::with(ctx, pass::current_viewport(ctx), |memory| memory.egui_held_press)
}

/// The part of `owner` holding a press in this viewport, in the pass that ends the press and in none after it.
///
/// The press is one that was open when the pass began, so a child still declares its part after an enclosing arena
/// processed the release.
pub fn pressed_part(ctx: &Context, owner: Id) -> Option<PartRef> {
    PerViewport::<Shapes>::with(ctx, pass::current_viewport(ctx), |record| {
        record.pressed_parts.iter().find_map(|(id, part)| (*id == owner).then_some(*part))
    })
}

/// The part of `owner` holding the pointer's hover or an open press in this viewport.
///
/// An open press keeps its part while the pointer moves away. A press open at the start of the pass keeps its part
/// for that whole pass, so a child can still declare it after an enclosing arena has processed the release.
pub fn active_part(ctx: &Context, owner: Id) -> Option<PartRef> {
    let pressed = pressed_part(ctx, owner);
    if pressed.is_some() {
        return pressed;
    }
    with_hover(ctx, pass::current_viewport(ctx), |under, captured| {
        if captured {
            return None;
        }
        let under = under?;
        [under.press.click, under.press.drag, under.hover_top]
            .into_iter()
            .flatten()
            .find_map(|(winner, _)| (winner.owner == owner).then_some(winner.part).flatten())
    })
}

/// The clip the root of the arena `component` is in (its own, or that of the root it is a member of) was shown
/// through, from its latest record in the running viewport: where its parts and members can be seen. `None` for a
/// component no root recorded.
#[cfg(feature = "testing")]
pub(crate) fn arena_clip(ctx: &Context, component: Id) -> Option<Rect> {
    PerViewport::<Shapes>::with(ctx, pass::current_viewport(ctx), |record| {
        [&record.this, &record.last].into_iter().find_map(|layers| {
            let holds = |root: Id, entry: &RootRecord| entry.live && (root == component || entry.shapes.iter().any(|shape| shape.owner == component));
            let root = layers.values().find_map(|roots| roots.iter().find(|(root, entry)| holds(**root, entry)).map(|(root, _)| *root))?;
            let background =
                |shape: &Shape<Id>| shape.owner == root && shape.part.is_none() && shape.priority.level == craft_behavior::HitLevel::Background;
            layers
                .values()
                .filter_map(|roots| roots.get(&root))
                .find_map(|entry| entry.shapes.iter().zip(&entry.placed).find(|(shape, _)| background(shape)).map(|(_, placed)| placed.clip))
        })
    })
}

/// The screen bounds of the root `root` from its shape record, with the viewport and layer they were recorded in: the
/// running pass's shapes when the root has registered in it, else the previous pass's. Searched over the live
/// viewports, so the input hook reads it before the pass begins.
pub(crate) fn root_bounds(ctx: &Context, root: Id) -> Option<(ViewportId, Layer, egui::Rect)> {
    pass::live_viewports(ctx).into_iter().find_map(|viewport| {
        let (layer, bounds) = PerViewport::<Shapes>::with(ctx, viewport, |record| {
            [&record.this, &record.last].into_iter().find_map(|layers| {
                layers.iter().find_map(|(layer, roots)| {
                    let shapes = &roots.get(&root)?.shapes;
                    let bounds = shapes.iter().fold(egui::Rect::NOTHING, |bounds, shape| bounds.union(shape.shape.bounds()));
                    bounds.is_positive().then_some((*layer, bounds))
                })
            })
        })?;
        let screen =
            areas::layer_map(ctx, layer).map_or(bounds, |map| egui::Rect::from_two_pos(map.to_screen(bounds.min), map.to_screen(bounds.max)));
        Some((viewport, layer, screen))
    })
}
