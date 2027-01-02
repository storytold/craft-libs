//! `Guides`: the ruler guides of a canvas, a canvas control (20.6). Each unlocked guide is a part in the canvas's
//! arena, so a press on a guide stays with the guides and one elsewhere reaches the tool.

mod place;
pub mod reading;
#[cfg(feature = "suite")]
pub(crate) mod stories;

pub use reading::GuideReading;

use super::words::CanvasControlWords;
use crate::canvas::{
    CanvasSpace, Guide, GuideDrag, GuideKey, GuideLine, LABEL_STEP_MIN, NUDGE, NUDGE_FAR, Snap, canvas_snap, canvas_space, context_menu, readout,
    ruler_guide,
};
use crate::contract::{
    Access, Bind, BindMut, Common, Component, Cx, Edit as _, EditResponse, Focus as _, MeasureCx, Name, Numeric, Outcome, PaintUi, PartsCx,
    Pointer as _, Props as _, Remember as _, Role, WordSetCx as _,
};
use crate::primitives::{Dashes, FocusKind, FocusRing, PaintShape, Rule, dashed};
use crate::runtime::env::Label;
use crate::runtime::focus::KeyUse;
use crate::runtime::keys;
use crate::style::{ComponentStyle, Flags, FocusLook, RuleLook, RuleWidth, StyleColor, StyleCx};
use craft_behavior::geometry::{coordinate_across, motion_across};
use craft_behavior::kurbo::{Point, Rect as DocRect};
use craft_behavior::{
    Axis, CancelReason, GesturePhase, Granularity, HitLevel, HitPriority, HitShape, Intent, Metrics, Mixed, NavMove, NavShape, PartKey,
    PointerButton, PressPhase, Roving, Sense, resize_cursor,
};
use craft_keymap::{Chord, Key, Mods};
use craft_theme::Rgba;
use egui::{Color32, Mesh, Pos2, Rect, Response, Shape, Vec2};

/// How guide positions are read: from the ruler zero or from the bounds' centre.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum GuideReadout {
    /// Reads from the rulers' zero.
    #[default]
    Ruler,
    /// Reads the distance and side from the bounds' centre, falling back to the ruler without bounds.
    FromCentre,
}

/// The part of one guide: `GUIDE.at(key)` with the guide's `GuideKey::get`.
pub(super) const GUIDE: PartKey = PartKey::new("guide");

/// The commands of the guides (11). They are app commands: the app owns the guide vector and the dialog, and runs
/// them with [`GuideCommands::apply`] and its own "New Guide" dialog.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, craft_ui_macros::CommandSet)]
#[command(prefix = "canvasGuides")]
#[non_exhaustive]
pub enum GuideCommands {
    /// Open the dialog that places a guide by its numbers.
    #[command(label = "New Guide…")]
    New,
    /// Remove every guide.
    #[command(label = "Clear Guides")]
    Clear,
    /// Remove the selected guide.
    #[command(label = "Delete Guide")]
    Delete,
    /// Lock every guide: locked guides draw and take no pointer or key.
    #[command(label = "Lock Guides")]
    Lock,
    /// Unlock every guide.
    #[command(label = "Unlock Guides")]
    Unlock,
}

impl GuideCommands {
    /// Runs the command on `guides` with `selected` selected. Returns the selection the command asks for (`Some(None)`
    /// clears it), or `None` when it leaves the selection alone. `New` changes nothing here: the dialog that places
    /// the guide is the app's.
    pub fn apply(self, guides: &mut Vec<Guide>, selected: Option<GuideKey>) -> Option<Option<GuideKey>> {
        match self {
            GuideCommands::New => None,
            GuideCommands::Clear => {
                guides.clear();
                Some(None)
            }
            GuideCommands::Delete => {
                let key = selected.filter(|key| guides.iter().any(|guide| guide.key == *key && !guide.locked))?;
                *guides = place::removed(guides, key);
                Some(None)
            }
            GuideCommands::Lock | GuideCommands::Unlock => {
                let locked = self == GuideCommands::Lock;
                guides.iter_mut().for_each(|guide| guide.locked = locked);
                None
            }
        }
    }
}

/// The selected guide: pure blue in both modes, whatever colour the guides have, so it stands apart from them
/// (PhotoCraft's, photocraft#19592).
const SELECTED_GUIDE: Rgba = Rgba::rgb(0x00, 0x00, 0xff);
/// The line under the pointer while a guide is dragged, under [`GuideDragLine::Dark`]: dark grey in both modes
/// (PhotoCraft's, photocraft#19591).
const DARK_DRAG_LINE: Rgba = Rgba::rgb(0x33, 0x33, 0x33);
/// The least contrast of the drag line's outline on the line, so the line reads over artwork and the pasteboard.
const DRAG_OUTLINE_MIN: f64 = 4.5;

/// The colour of the line that follows the pointer while a guide is dragged, app-wide. An app sets it once at its root
/// (`RootEnv::values`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, crate::runtime::env::EnvValue, crate::contract::MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum GuideDragLine {
    /// Dark grey in every theme and mode, apart from any guide colour: PhotoCraft's.
    #[default]
    Dark,
    /// The guides' own colour (`overlay.guide`), so the dragged guide looks as it will once dropped: FilmCraft's.
    GuideColor,
}

/// The style of the guides.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct GuideStyle {
    /// Padding, the least size and the gap between parts.
    #[style(metrics)]
    #[style(closed = "it is shown over the whole canvas and draws where the view puts the document")]
    metrics: Metrics,
    /// A guide that has no colour of its own.
    pub line: StyleColor,
    /// The selected guide.
    pub selected: StyleColor,
    /// The line that follows the pointer while a guide is dragged.
    pub drag: StyleColor,
    /// The outline that keeps the drag line visible over artwork and the pasteboard.
    pub drag_outline: StyleColor,
    /// The focus ring.
    pub focus: FocusLook,
    /// The width of a guide line. The line that follows a drag is one pixel wide.
    pub width: f32,
    /// The width of the key guide's line. A dashed one is `width` wide.
    pub key_width: f32,
    /// The length of a dash of a slanted guide drawn dashed: `stroke.dash`.
    pub dash: f32,
    /// The gap between a slanted guide's dashes or dots.
    pub gap: f32,
}

/// What the guides report beyond the edit: selection, clicks and the secondary click.
#[derive(Clone, Debug, Default)]
struct Report {
    select: Option<Option<GuideKey>>,
    clicked: Option<(GuideKey, Mods, Point)>,
    double_clicked: Option<GuideKey>,
    context: Option<(GuideKey, Pos2)>,
}

/// The key of the guide a ruler drag is creating, kept for the length of the drag.
/// The deletes the guides hold on the focused canvas while a guide is selected.
const CANVAS_DELETES: [Chord; 2] = [Chord::plain(Key::Delete), Chord::plain(Key::Backspace)];

#[derive(Clone, Default)]
struct PendingKey(Option<GuideKey>);

/// The press slot of a press on a guide: set at the press, cleared when it ends, so the parts a held key declared stay
/// declared until the press ends, though the key is let go before the drag begins.
#[derive(Clone, Copy, Default)]
struct HeldGuide;

/// The frame of the last assistive technology `SetValue` request: the focus that request brings selects no guide.
#[derive(Clone, Default)]
struct SetValueFrame(Option<u64>);

/// The ruler guides of a canvas: drawn, taken by the pointer and moved with the keyboard.
///
/// - The pointer takes an unlocked guide while the guides are [`interactive`](Guides::interactive), or with the
///   platform command key held at the press when they [`move with command`](Guides::moves_with_command). A drag moves it;
///   the release commits where it is, or removes the guide outside the [`bounds`](Guides::bounds) or the canvas.
///   Escape cancels the drag.
/// - Shift snaps to the ruler's ticks; otherwise the canvas's [`Snap`] places the guide and gets the
///   modifiers (Ctrl turns snapping off).
/// - The guides are one Tab stop. Page Up and Page Down select the previous or next guide (vertical guides left to
///   right, then horizontal ones top to bottom), the arrow keys nudge the selected one across its axis (Shift moves
///   it by the large step) and Delete or Backspace removes it and clears the selection. With the canvas focused, Delete or Backspace removes
///   the selected guide unless it is locked, before the canvas's tool and the app's shortcuts.
/// - A press on a guide selects it, so [`GuidesOutput::select`] reports the key. A press on the canvas background
///   (one that reaches the canvas's tool) clears the selection, reported as `Some(None)`. A guide a ruler drag
///   creates is not selected.
/// - While a drag moves or creates a guide, a hairline with a contrasting outline follows the pointer across the canvas.
///   The guides draw as they were when the drag began: a moved guide stays at its old place until the release.
/// - The units, the zero point and the ruler a guide is placed in come from the canvas
///   ([`Canvas::rulers`](crate::canvas::Canvas::rulers)).
/// - The guide a ruler drag is creating shows and commits through [`ruler_guide`](crate::canvas::ruler_guide): the canvas
///   shows its rulers before its body and publishes the drag they reported in the same pass.
/// - While a drag moves or creates a guide, [`running`](reading::running) reads that guide's axis and position by the canvas id, from
///   the note the drag sets on its gesture.
#[derive(crate::contract::Component, crate::contract::Props)]
#[component(canvas_control, content_painter)]
pub struct Guides<'a> {
    #[common]
    common: Common,
    guides: Bind<'a, Vec<Guide>>,
    /// The selected guides.
    #[prop(name = "selected_guides")]
    selected: &'a [GuideKey],
    /// The key guide, stroked at `stroke.medium`.
    #[prop]
    key_guide: Option<GuideKey>,
    /// Whether the pointer and the keyboard take guides (the Move tool, or the selection tools). Off, the guides only
    /// draw.
    #[prop]
    interactive: bool,
    /// With `interactive` off, a press on an unlocked guide with the platform command key held takes the guide.
    #[prop]
    moves_with_command: bool,
    /// Where guides may live, in document units; a guide released outside is removed. Without bounds, the canvas.
    #[prop]
    bounds: Option<DocRect>,
    /// Draw straight dashed guides in device pixels, with the supplied gap colour outside this document rectangle.
    /// Gaps over the document remain transparent. Slanted guides use the themed dash pattern.
    #[prop]
    pixel_dash_gap: Option<(DocRect, Color32)>,
    /// Reads guide positions from the ruler or the bounds' centre.
    #[prop]
    readout: GuideReadout,
    /// The distance an arrow key moves a guide, in document units.
    #[prop(quantity = "document units")]
    step: f64,
    /// The distance an arrow key moves a guide with Shift held, in document units.
    #[prop(quantity = "document units")]
    big_step: f64,
    report: Report,
}

/// The id of the guides of the canvas `canvas`: [`Guides::new`] shows them under it and [`running`] reads their drag
/// by it.
pub(crate) fn guides_id(canvas: egui::Id) -> egui::Id {
    crate::runtime::memory::sub(canvas, "guides")
}

impl<'a> Guides<'a> {
    /// The guides named `label` over `guides`, in document units, on the canvas `canvas` (the id of the `Canvas` whose
    /// body shows them): they take their id from it, so
    /// [`running`](reading::running) finds their drag by the canvas.
    pub fn new(label: impl Into<Label>, canvas: egui::Id, guides: Bind<'a, Vec<Guide>>) -> Self {
        Guides {
            common: Common::new(),
            guides,
            selected: &[],
            key_guide: None,
            interactive: false,
            moves_with_command: false,
            bounds: None,
            pixel_dash_gap: None,
            readout: GuideReadout::Ruler,
            step: NUDGE,
            big_step: NUDGE_FAR,
            report: Report::default(),
        }
        .label(label)
        .id(guides_id(canvas))
    }

    /// Snap to minor ruler ticks with Shift when the master Snap switch is on.
    fn snapped(space: &CanvasSpace, snap: Option<&Snap>, along: Axis, position: f64, mods: Mods) -> f64 {
        if mods.shift && snap.is_none_or(|snap| snap.options().on) {
            let zoom = place::zoom_across(&space.view, along);
            let (ruler, zero) = space.rulers().across(along);
            ruler.units.snap_to_tick(position, zero, zoom, LABEL_STEP_MIN)
        } else if let Some(snap) = snap {
            snap.apply(along, position, mods)
        } else {
            position
        }
    }

    /// The first selected guide, the one the keys and the pointer act on.
    fn lead_selected(&self) -> Option<GuideKey> {
        self.selected.first().copied()
    }

    /// The positions a guide may be moved to with the keyboard.
    fn nudge_range(&self, space: &CanvasSpace, along: Axis) -> (f64, f64) {
        place::across_range(self.bounds.unwrap_or_else(|| space.view.visible()), along)
    }

    /// The positions a dragged guide follows the pointer to: the bounds, kept inside what the view shows so the
    /// guide stays under the pointer's reach.
    fn drag_range(&self, space: &CanvasSpace, along: Axis) -> (f64, f64) {
        let (view_lo, view_hi) = place::across_range(space.view.visible(), along);
        let Some(bounds) = self.bounds else { return (view_lo, view_hi) };
        let (lo, hi) = place::across_range(bounds, along);
        let (lo, hi) = (lo.max(view_lo.min(view_hi)), hi.min(view_hi.max(view_lo)));
        if lo <= hi { (lo, hi) } else { (view_lo, view_hi) }
    }

    fn inside_bounds(&self, along: Axis, position: f64) -> bool {
        self.bounds.is_none_or(|bounds| {
            let (lo, hi) = place::across_range(bounds, along);
            (lo..=hi).contains(&position)
        })
    }

    /// The position the pointer at `pos` gives a guide running `along`, before it is kept inside the view.
    fn pointer_position(space: &CanvasSpace, snap: Option<&Snap>, along: Axis, pos: Pos2, mods: Mods) -> f64 {
        Self::snapped(space, snap, along, coordinate_across(along, space.view.to_doc(pos)), mods)
    }

    /// Shows the position of a dragged guide beside the pointer.
    fn show_readout(&self, cx: &Cx<'_, Self>, space: &CanvasSpace, at: Pos2, along: Axis, position: f64) {
        let words = cx.words::<CanvasControlWords>();
        let (ruler, zero) = space.rulers().across(along);
        let digits = (*ruler.kind.decimals().end()).max(1);
        if self.readout == GuideReadout::FromCentre
            && let Some(bounds) = self.bounds
        {
            let (lo, hi) = place::across_range(bounds, along);
            let offset = position - (lo + hi) / 2.0;
            let sides = match along {
                Axis::Y => Some((&words.left_of_centre, &words.right_of_centre)),
                Axis::X => Some((&words.above_centre, &words.below_centre)),
                _ => None,
            };
            if let Some((negative, positive)) = sides {
                let units = cx.env.units();
                let distance = ruler.format(&units, offset.abs(), 0.0, 0..=digits);
                let text = if distance == ruler.format(&units, 0.0, 0.0, 0..=digits) {
                    words.at_centre.as_str().to_owned()
                } else {
                    let sentence = if offset < 0.0 { negative } else { positive };
                    sentence.fill(&[("distance", distance.as_str())])
                };
                readout(cx, at, &[(Label::from(""), text)]);
                return;
            }
        }
        let value = ruler.format(&cx.env.units(), position, zero, 0..=digits);
        let label = if along == Axis::Y { &words.x } else { &words.y };
        readout(cx, at, &[(Label::from(label.as_str().to_owned()), value)]);
    }

    /// The guide a drag is creating or moving in this pass, where the pointer has it. PressMachine::step preserves the
    /// held drag on an input-free pass; Rulers::drag_out publishes that state through ruler_guide. Reading it neither
    /// begins nor proposes an edit. A moved guide reads where the edit keeps it, inside the drag range; with
    /// `at_pointer` it reads at the pointer instead, past the range, as a guide dragged out of a ruler does.
    fn live(cx: &Cx<'_, Self>, space: &CanvasSpace, guides: &[Guide], at_pointer: bool) -> Option<GuideReading> {
        let pending = ruler_guide(&cx.env).and_then(|drag| {
            if drag.key.is_some() || !matches!(drag.phase, GesturePhase::Begin | GesturePhase::Update) {
                return None;
            }
            let position = drag.at?;
            let snap = canvas_snap(&cx.env);
            Some(GuideReading::new(drag.along, Self::snapped(space, snap.as_ref(), drag.along, position, drag.mods)))
        });
        pending.or_else(|| {
            guides
                .iter()
                .find_map(|guide| {
                    let press = cx.part_if_declared(guide.key.part(GUIDE))?.press;
                    let held = press.phase.button_down() && press.phase.start().is_some_and(|start| start.button == PointerButton::Primary);
                    held.then_some((guide, press))
                })
                .map(|(guide, press)| {
                    let position = match press.phase {
                        PressPhase::DragStart { pos, .. } | PressPhase::Drag { pos, .. } if at_pointer => {
                            Self::pointer_position(space, canvas_snap(&cx.env).as_ref(), guide.along, pos, press.mods)
                        }
                        _ => guide.position,
                    };
                    GuideReading::new(guide.along, position)
                })
        })
    }

    /// The guide a ruler is dragging out: begins, follows and commits the new guide, or discards it.
    fn run_pending(&mut self, cx: &mut Cx<'_, Self>, space: &CanvasSpace, guides: &[Guide], drag: GuideDrag) {
        if drag.key.is_some() {
            return;
        }
        let snap = canvas_snap(&cx.env);
        let position = drag.at.map(|at| Self::snapped(space, snap.as_ref(), drag.along, at, drag.mods));
        let outside = position.is_none_or(|position| !self.inside_bounds(drag.along, position));
        let stored = cx.keep::<PendingKey>().0;
        let key = stored.unwrap_or_else(|| place::fresh_key(guides));
        cx.keep::<PendingKey>().0 = Some(key);
        let shown = |position: Option<f64>| match position {
            Some(position) => place::with_guide(guides, Guide::new(key, drag.along, position)),
            None => place::removed(guides, key),
        };
        let reading = position.map(|position| GuideReading { along: drag.along, position });
        match drag.phase {
            GesturePhase::Begin => {
                cx.begin();
                cx.propose_with(shown(position), reading);
            }
            GesturePhase::Update => cx.propose_with(shown(position), reading),
            GesturePhase::Commit => {
                if outside {
                    cx.cancel(CancelReason::Dismissed);
                } else {
                    cx.begin();
                    cx.propose_with(shown(position), reading);
                    cx.commit();
                }
                cx.keep::<PendingKey>().0 = None;
            }
            _ => {
                cx.cancel(CancelReason::Escape);
                cx.keep::<PendingKey>().0 = None;
            }
        }
    }

    /// The pointer on the guides: select, drag, click, double click and the context request (a secondary click, the
    /// Menu key or Shift+F10 on the focused guide).
    fn run_pointer(&mut self, cx: &mut Cx<'_, Self>, space: &CanvasSpace, guides: &[Guide]) {
        let snap = canvas_snap(&cx.env);
        let area = cx.rect;
        for guide in guides.iter().filter(|guide| !guide.locked) {
            let Some(result) = cx.part_if_declared(guide.key.part(GUIDE)) else { continue };
            let press = result.press;
            match press.phase {
                PressPhase::Down { .. } => *cx.press_slot::<HeldGuide>() = Some(HeldGuide),
                PressPhase::Release { .. } | PressPhase::Cancel { .. } => *cx.press_slot::<HeldGuide>() = None,
                _ => {}
            }
            match press.phase {
                PressPhase::Down { start, .. } if start.button == PointerButton::Primary => {
                    self.report.select = Some(Some(guide.key));
                    if press.double_pressed() {
                        self.report.double_clicked = Some(guide.key);
                    }
                }
                PressPhase::DragStart { start, pos, .. } | PressPhase::Drag { start, pos, .. } if start.button == PointerButton::Primary => {
                    if matches!(press.phase, PressPhase::DragStart { .. }) {
                        cx.begin();
                    }
                    let (lo, hi) = self.drag_range(space, guide.along);
                    let position = place::clamped(Self::pointer_position(space, snap.as_ref(), guide.along, pos, press.mods), (lo, hi));
                    cx.propose_with(place::moved(guides, guide.key, position), Some(GuideReading { along: guide.along, position }));
                    if self.readout == GuideReadout::Ruler {
                        self.show_readout(cx, space, pos, guide.along, position);
                    }
                }
                PressPhase::Release { start, pos, click, .. } => match (start.button, click) {
                    (PointerButton::Primary, true) => {
                        self.report.clicked = Some((guide.key, press.mods, space.view.to_doc(pos)));
                        self.report.select = Some(Some(guide.key));
                    }
                    (PointerButton::Primary, false) => {
                        let position = Self::pointer_position(space, snap.as_ref(), guide.along, pos, press.mods);
                        if area.contains(pos) && self.inside_bounds(guide.along, position) {
                            let live = place::clamped(position, self.drag_range(space, guide.along));
                            cx.propose_with(place::moved(guides, guide.key, live), Some(GuideReading { along: guide.along, position: live }));
                            self.report.select = Some(Some(guide.key));
                        } else {
                            cx.propose_with(place::removed(guides, guide.key), None::<GuideReading>);
                        }
                        cx.commit();
                    }
                    _ => {}
                },
                _ => {}
            }
        }
        for guide in guides.iter().filter(|guide| !guide.locked) {
            if let Some(at) = context_menu(cx, guide.key.part(GUIDE)) {
                self.report.context = Some((guide.key, at));
            }
        }
    }

    /// Delete and Backspace on the focused canvas remove the selected unlocked guide: the guides hold them from the
    /// canvas's tool and the app's shortcuts (Edit > Clear) while such a guide is selected.
    fn run_canvas_delete(&mut self, cx: &mut Cx<'_, Self>, space: &CanvasSpace, guides: &[Guide]) {
        let Some(canvas) = space.canvas() else { return };
        if !self.lead_selected().is_some_and(|key| guides.iter().any(|guide| guide.key == key && !guide.locked)) {
            return;
        }
        let mut delete = false;
        for chord in CANVAS_DELETES {
            delete |= keys::take_claimed(&cx.ctx, canvas, chord);
            keys::claim(&cx.ctx, canvas, chord);
        }
        let mut next = guides.to_vec();
        if delete
            && self.report.select.is_none()
            && let Some(select) = GuideCommands::Delete.apply(&mut next, self.lead_selected())
        {
            cx.set(next);
            self.report.select = Some(select);
        }
    }

    /// An assistive technology `SetValue` request on a guide moves it, within the range its keys have. One during a drag
    /// is dropped. Returns whether a request was taken.
    fn run_set_value(&self, cx: &mut Cx<'_, Self>, space: &CanvasSpace, guides: &[Guide]) -> bool {
        let unlocked = guides.iter().filter(|guide| !guide.locked);
        let asked =
            unlocked.map(|guide| (guide, guide.key.part(GUIDE))).find_map(|(guide, part)| Some((guide, cx.intents().take_set_value_at(part)?)));
        let Some((guide, value)) = asked.filter(|_| cx.resolved.enabled && !cx.resolved.read_only) else { return false };
        let frame = cx.ctx.cumulative_frame_nr();
        cx.memory::<SetValueFrame>().0 = Some(frame);
        if value != guide.position && cx.gesture().is_none() && cx.press_slot::<HeldGuide>().is_none() {
            let position = place::clamped(value, self.nudge_range(space, guide.along));
            if position != guide.position {
                cx.set(place::moved(guides, guide.key, position));
            }
        }
        true
    }

    /// The keys of the focused guide: selection follows the focus, the arrows nudge, Delete removes.
    fn run_keys(&mut self, cx: &mut Cx<'_, Self>, space: &CanvasSpace, guides: &[Guide]) {
        let focused = cx.active_part().filter(|part| part.key == GUIDE).and_then(|part| part.index);
        // A value request's focus arrival can still be visible if the frame runs again.
        let frame = cx.ctx.cumulative_frame_nr();
        let arrived = cx.memory::<SetValueFrame>().0 != Some(frame) && cx.focus_arrived_by_key().is_some_and(|part| part.key == GUIDE);
        let Some(guide) = focused.and_then(|index| guides.iter().find(|guide| guide.key.get() == index)) else { return };
        if arrived && self.report.select.is_none() {
            self.report.select = Some(Some(guide.key));
        }
        let nudge_range = self.nudge_range(space, guide.along);
        let mut position = guide.position;
        // Each step stops at the range. A key that moves nothing leaves a guide outside the range where it is.
        let mut step_by = |by: f64| {
            if by != 0.0 {
                position = place::clamped(position + by, nudge_range);
            }
        };
        while let Some((direction, mods)) = cx.intents().take_nudge() {
            let step = if mods.shift { self.big_step } else { self.step };
            step_by(place::nudge_sign(&space.view, guide.along, direction) * step);
        }
        // Only the steps along the guide; the page and end moves go on to the canvas, which pages its view.
        while let Some((mv, _)) = cx.intents().take_move_where(|mv, _| matches!(mv, NavMove::Forward | NavMove::Back)) {
            match mv {
                NavMove::Forward => step_by(self.step),
                NavMove::Back => step_by(-self.step),
                _ => {}
            }
        }
        if position != guide.position {
            cx.set(place::moved(guides, guide.key, position));
        }
        let forward = cx.intents().take_exact(&Intent::delete(true, Granularity::Unit));
        let backward = cx.intents().take_exact(&Intent::delete(false, Granularity::Unit));
        if forward || backward {
            cx.set(place::removed(guides, guide.key));
            self.report.select = Some(None);
        }
    }
}

/// What the guides report: the edit of the vector and what the guides ask the app to do.
#[derive(Debug)]
#[non_exhaustive]
pub struct GuidesOutput {
    /// The edit of the guide vector: a drag is one `Begin` to `Commit`; a nudge or a delete is a `Set`.
    pub edit: EditResponse<Vec<Guide>>,
    /// The selection the guides ask for: `Some(None)` deselects.
    pub select: Option<Option<GuideKey>>,
    /// A guide released where it was pressed: its key, the modifiers held (Alt-click turns a guide) and the document
    /// point.
    pub clicked: Option<(GuideKey, Mods, Point)>,
    /// A guide pressed twice, for the guide dialog.
    pub double_clicked: Option<GuideKey>,
    /// A guide clicked with the secondary button, for the app's guide menu, and where it was asked for the menu.
    pub context: Option<(GuideKey, Pos2)>,
}

impl Outcome for GuidesOutput {
    type Value = Vec<Guide>;

    fn response(&self) -> &Response {
        &self.edit.response
    }

    #[cfg(feature = "testing")]
    fn story_facts(&self) -> crate::testing::StoryOutput {
        self.edit.story_facts()
    }
}

/// The shape the focus ring surrounds for the guide line from `a` to `b` drawn `width` wide: a rect when the view is
/// axis aligned, else the quad of the line.
fn footprint(space: &CanvasSpace, a: Pos2, b: Pos2, width: f32) -> PaintShape {
    let along = (b - a).normalized();
    let half = Vec2::new(-along.y, along.x) * (width / 2.0);
    let quad = [a + half, b + half, b - half, a - half];
    if space.view.axis_aligned() { PaintShape::Rect(Rect::from_points(&quad), egui::CornerRadius::ZERO) } else { PaintShape::Polygon(quad.to_vec()) }
}

fn data_color(color: Rgba) -> Color32 {
    let [r, g, b, a] = color.0;
    Color32::from_rgba_unmultiplied(r, g, b, a)
}

impl Component for Guides<'_> {
    const ROLE: Role = Role::GROUP;
    const OVERLAYS: bool = false;
    const KEYS: KeyUse = KeyUse::CANVAS.with_moves().with_deletes().with_chrome_key(false);
    type Style = GuideStyle;
    type Output = GuidesOutput;

    fn style(cx: &StyleCx<'_>, _: GuidesStyleKey) -> GuideStyle {
        let tokens = cx.tokens;
        let focus = cx.focus_look();
        let drag = match cx.env::<GuideDragLine>() {
            GuideDragLine::GuideColor => tokens.color.overlay.guide,
            _ => DARK_DRAG_LINE,
        };
        GuideStyle {
            metrics: Metrics::new(),
            line: cx.color(tokens.color.overlay.guide),
            selected: cx.color(SELECTED_GUIDE),
            drag: cx.color(drag),
            drag_outline: cx.color(craft_theme::ensure_contrast(tokens.color.overlay.handle_fill, drag, DRAG_OUTLINE_MIN)),
            focus,
            width: tokens.stroke.thin,
            key_width: tokens.stroke.medium,
            dash: tokens.stroke.dash,
            gap: tokens.stroke.dash_gap,
        }
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::ZERO
    }

    fn bind(&mut self) -> Option<BindMut<'_, Vec<Guide>>> {
        Some(self.guides.reborrow())
    }

    /// The unlocked guides in view: edge-level drag parts in one roving group, in keyboard order. Page Up and Page
    /// Down move the group's arrival; the arrows are the guide's nudge. With `interactive` off they are declared only
    /// for `moves_with_command`, while the command key is held, a press on a guide is down or the guides' own drag
    /// runs, so a guide press begun with the key keeps its part when the key is let go before or during the drag;
    /// `run_pointer` reads only declared parts, so this is the one gate of the pointer.
    fn parts(&mut self, rect: egui::Rect, cx: &mut PartsCx<'_, Self>) {
        let held = cx.press_slot::<HeldGuide>().is_some() || cx.gesture_running();
        let takes = self.interactive || (self.moves_with_command && (crate::runtime::pointer::mods(cx.ui.ctx()).cmd || held));
        let (Some(space), Some(guides), true) = (canvas_space(&cx.env), cx.value(), takes) else { return };
        let mut any = false;
        for &at in &place::keyboard_order(guides) {
            let guide = &guides[at];
            let Some([a, b]) = place::segment(&space.view, guide.along, guide.position, guide.span, rect) else { continue };
            let part = cx
                .part(guide.key.part(GUIDE), HitShape::segment(a, b))
                .sense(Sense::DRAG | Sense::CLICK | Sense::CONTEXT_CLICK | Sense::TAKE_FOCUS)
                .priority(HitPriority::new(HitLevel::Edge, 0))
                .cursor(resize_cursor(&space.view, motion_across(guide.along)))
                .focusable()
                .deletes();
            if self.selected.contains(&guide.key) {
                part.selected().flags(Flags::SELECTED);
            }
            any = true;
        }
        if any {
            cx.roving(Roving::new(NavShape::Flat).page(Some(1)));
        }
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        let Some(space) = canvas_space(&cx.env) else { return };
        let guides = cx.value().cloned().unwrap_or_default();
        if let Some(drag) = ruler_guide(&cx.env) {
            self.run_pending(cx, &space, &guides, drag);
        }
        // `parts` declares the guides only when the pointer may take them, and `run_pointer` reads declared parts only.
        self.run_pointer(cx, &space, &guides);
        if self.interactive {
            if !self.run_set_value(cx, &space, &guides) {
                self.run_keys(cx, &space, &guides);
                self.run_canvas_delete(cx, &space, &guides);
            }
            if space.background().pressed.is_some() && !self.selected.is_empty() && self.report.select.is_none() {
                self.report.select = Some(None);
            }
        }
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let (Some(space), Some(guides)) = (canvas_space(&cx.env), cx.value()) else { return };
        if self.readout == GuideReadout::FromCentre
            && matches!(cx.gesture(), Some(GesturePhase::Begin | GesturePhase::Update))
            && let Some(at) = crate::runtime::pointer::frame(&cx.ctx).pos
            && let Some(reading) = Self::live(cx, &space, guides, false)
        {
            self.show_readout(cx, &space, at, reading.along, reading.position);
        }
        let painter = ui.content_painter(cx);
        let (style, ppp) = (&cx.style, painter.pixels_per_point());
        let focused = cx.focus_visible().then(|| cx.active_part()).flatten().filter(|part| part.key == GUIDE).and_then(|part| part.index);
        // While a drag runs, the guides draw as the drag found them and the dragged guide's live place is the line.
        let dragging = matches!(cx.gesture(), Some(GesturePhase::Begin | GesturePhase::Update));
        let before = if dragging { cx.gesture_before() } else { None };
        let drawn = match &before {
            Some(Mixed::Same(before)) => before,
            _ => guides,
        };
        for guide in drawn {
            let Some([a, b]) = place::segment(&space.view, guide.along, guide.position, guide.span, cx.rect) else { continue };
            let key = self.key_guide == Some(guide.key);
            let color =
                if key || self.selected.contains(&guide.key) { style.selected.egui() } else { guide.color.map_or(style.line.egui(), data_color) };
            let width = if key { style.key_width } else { style.width };
            let look = RuleLook { color, width: RuleWidth::Points(width) };
            match guide.line {
                GuideLine::Solid => painter.painter.extend(Rule::shapes(&look, a, b, ppp)),
                GuideLine::Dashed => {
                    let pixel_dashes = self.pixel_dash_gap.and_then(|(image, gap)| {
                        let screen = Rect::from_two_pos(
                            space.view.to_screen(Point::new(image.x0, image.y0)),
                            space.view.to_screen(Point::new(image.x1, image.y1)),
                        );
                        pixel_dashes([a, b], screen, color, gap, ppp)
                    });
                    if let Some(mesh) = pixel_dashes {
                        painter.painter.add(Shape::mesh(mesh));
                    } else {
                        let clip = painter.painter.clip_rect();
                        painter.painter.extend(dashed(&[a, b], Dashes::new(style.dash, style.gap), style.width, color, clip));
                    }
                }
                GuideLine::Dots => painter.painter.extend(Rule::dotted(&look, a, b, style.gap, ppp)),
            }
            if focused == Some(guide.key.get()) && (b - a).length() > 0.0 {
                painter.painter.extend(FocusRing::shapes(&style.focus, FocusKind::Halo, &footprint(&space, a, b, width), ppp));
            }
        }
        let live = if dragging { Self::live(cx, &space, guides, true) } else { None };
        if let Some(live) = live
            && let Some([a, b]) = place::segment(&space.view, live.along, live.position, None, cx.rect)
        {
            // One physical pixel of outline on each side of the hairline, at every display scale.
            let outline = RuleLook { color: style.drag_outline.egui(), width: RuleWidth::Points(3.0 / ppp) };
            let line = RuleLook { color: style.drag.egui(), width: RuleWidth::Hairline };
            painter.painter.extend(Rule::shapes(&outline, a, b, ppp));
            painter.painter.extend(Rule::shapes(&line, a, b, ppp));
        }
    }

    /// One node per unlocked guide, named by its axis, valued by its position in the ruler's units and keyed
    /// `<layer key>.guide.<guide key>`.
    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        let (Some(space), Some(guides)) = (canvas_space(&cx.env), cx.value()) else { return };
        let words = cx.words::<CanvasControlWords>();
        let units = cx.env.units();
        for guide in guides.iter().filter(|guide| !guide.locked) {
            let (ruler, zero) = space.rulers().across(guide.along);
            let (lo, hi) = self.nudge_range(&space, guide.along);
            let range = lo.min(hi).min(guide.position)..=hi.max(lo).max(guide.position);
            let text = ruler.format_value(&units, guide.position, zero);
            let mut numeric = Numeric::new(guide.position, range).text(text).settable(self.interactive);
            if self.interactive {
                numeric = numeric.step(self.step);
            }
            let node = access.node(guide.key.part(GUIDE), Role::SLIDER);
            node.name = Name::Text((if guide.along == Axis::Y { &words.vertical } else { &words.horizontal }).as_str().to_owned());
            if cx.resolved.read_only {
                node.flags |= Flags::READ_ONLY;
            }
            node.numeric = Some(numeric);
            node.automation_key(&format!("guide.{}", guide.key.get()));
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> GuidesOutput {
        let Report { select, clicked, double_clicked, context } = self.report;
        GuidesOutput { edit: cx.edit_response(), select, clicked, double_clicked, context }
    }
}

/// One mesh of pixel-aligned quads avoids the faded endpoints of one-pixel antialiased strokes.
/// The segment is already clipped, and anchoring the pairs to screen pixels preserves their phase across clips.
fn pixel_dashes([a, b]: [Pos2; 2], image: Rect, color: Color32, gap: Color32, ppp: f32) -> Option<Mesh> {
    let horizontal = a.y == b.y;
    if !(ppp.is_finite() && ppp > 0.0 && a.is_finite() && b.is_finite() && (horizontal || a.x == b.x)) {
        return None;
    }
    let along = |p: Pos2| if horizontal { p.x } else { p.y };
    let point = |along: f32, across: f32| if horizontal { Pos2::new(along, across) } else { Pos2::new(across, along) };
    let (a, b) = (a * ppp, b * ppp);
    let (lo, hi) = (along(a).min(along(b)).round() as i64, along(a).max(along(b)).round() as i64);
    let across = (if horizontal { a.y } else { a.x }).floor();
    let mut mesh = Mesh::default();
    for pixel in lo..hi {
        let at = pixel as f32;
        let fill = if pixel.rem_euclid(2) == 0 {
            color
        } else if !image.contains(point(at + 0.5, across + 0.5) / ppp) {
            gap
        } else {
            continue;
        };
        mesh.add_colored_rect(Rect::from_min_max(point(at, across) / ppp, point(at + 1.0, across + 1.0) / ppp), fill);
    }
    Some(mesh)
}

#[cfg(feature = "suite")]
pub(crate) mod trials {
    use super::{Color32, Pos2, Rect, pixel_dashes};
    use crate::testing::trial;

    /// Two probe colours the trial tells apart: the dash ink and the pasteboard gap. Any two distinct colours do.
    const INK: Color32 = Color32::from_rgb(0, 255, 0);
    const GAP: Color32 = Color32::from_rgb(0, 0, 0);

    #[trial]
    fn pixel_guides_leave_image_gaps_clear_and_paint_pasteboard_gaps() {
        assert_eq!(check_pixel_guide_dashes(), Ok(()));
    }

    fn check_pixel_guide_dashes() -> Result<(), String> {
        for ppp in [1.0, 2.0] {
            for vertical in [false, true] {
                let point = |along, across| if vertical { Pos2::new(across, along) } else { Pos2::new(along, across) };
                let image = Rect::from_two_pos(point(2.0, 0.0) / ppp, point(6.0, 4.0) / ppp);
                let mesh = pixel_dashes([point(8.0, 2.0) / ppp, point(0.0, 2.0) / ppp], image, INK, GAP, ppp)
                    .ok_or_else(|| format!("No guide mesh at {ppp} pixels per point with vertical={vertical}"))?;
                let (quads, _) = mesh.vertices.as_chunks::<4>();
                let drawn: Vec<_> = quads
                    .iter()
                    .map(|quad| {
                        let rect = quad.iter().fold(Rect::NOTHING, |r, v| r.union(Rect::from_min_max(v.pos, v.pos)));
                        (rect.min, rect.max, quad[0].color)
                    })
                    .collect();
                let (ink, gap) = (INK, GAP);
                let expected = [(0, ink), (1, gap), (2, ink), (4, ink), (6, ink), (7, gap)]
                    .map(|(at, fill)| (point(at as f32, 2.0) / ppp, point((at + 1) as f32, 3.0) / ppp, fill));
                assert_eq!(drawn, expected);
            }
        }
        assert!(pixel_dashes([Pos2::ZERO, Pos2::new(6.0, 4.0)], Rect::NOTHING, INK, GAP, 1.0).is_none());
        Ok(())
    }
}
