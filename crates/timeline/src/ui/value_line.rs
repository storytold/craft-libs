//! [`ValueLine`]: a 0 to 1 position line over a clip or a track, with keys, run by the [`ClipLane`](super::ClipLane)
//! that hosts it. A host-driven helper with the `parts`, `update` and `paint` shape of the lane's, not a component.

use std::borrow::Cow;
use std::sync::Arc;

use craft_behavior::{
    CursorIcon, EditEvent, GestureId, Granularity, HitLevel, HitPriority, HitShape, Intent, Mixed, PartKey, PartRef, PointerButton, PressCancel,
    PressPhase, PressStart, PressState, SelectionChange, Sense,
};
use craft_keymap::Mods;
use craft_theme::{Opacity, Rgba, ensure_contrast, non_text_contrast_min, over};
use craft_ui::contract::{
    Access, Component, ContentPainter, Cx, Focus as _, Name, PaintUi, PartBuilder, PartsCx, Pointer as _, Remember as _, Role, Styled as _,
};
use craft_ui::primitives::{Draw, PaintShape, StrokeWidth, TextRun};
use craft_ui::runtime::access::{Numeric, part_key};
use craft_ui::runtime::edit::next_gesture_id;
use craft_ui::runtime::env::Label;
use craft_ui::style::{DataColor, Flags, ScrollBarKind, Stateful, States, StyleColor, StyleCx, TypeRole};
use egui::{CornerRadius, Pos2, Rect, Vec2, pos2, vec2};

use super::clips::{LineOwner, context_menu};
use super::keyframes::{KeyframeInterpolation, keyframe_icon};
use super::view::TimeAxis;
use crate::model::{ClipId, TrackId, ValueBend, ValueKey, ValueLineInfo};
use crate::time::Tick;
use crate::timecode::append_time;

/// What a drag of a value line or its keys reports.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum ValueLineEdit {
    /// The line's level moved, between two keys or over the whole line.
    #[non_exhaustive]
    Level {
        /// The keys the level moved between; `None` moves the whole line.
        between: Option<(Tick, Tick)>,
        /// The new position, 0 to 1.
        position: f32,
    },
    /// A key moved in time and position.
    #[non_exhaustive]
    MoveKey {
        /// Where the key was.
        from: Tick,
        /// Where it is now.
        to: Tick,
        /// Its new position.
        position: f32,
        /// The moving key by the framework's own index: on a single move the held key's current index in time order;
        /// under [`ValueTool::Select`], a drag of a selected key gives the held key's place in the host's `selected`
        /// list, and the host moves the whole selection with it. A drag of a key the list lacks picks it first
        /// ([`ValueLineEvents::select`] at the drag's start) and gives its place in the selection that pick makes.
        index: usize,
    },
    /// A key was added.
    #[non_exhaustive]
    AddKey {
        /// The key's time.
        at: Tick,
        /// The key's position.
        position: f32,
    },
    /// A key was deleted.
    #[non_exhaustive]
    DeleteKey {
        /// The key's time.
        at: Tick,
    },
    /// A bend handle moved: the host reshapes the curve of its segment through the new position. It moves no key.
    #[non_exhaustive]
    Bend {
        /// The segment, counted from the first point.
        segment: usize,
        /// The bend handle's new position, 0 to 1.
        position: f32,
        /// Pointer travel since the press in points, positive down and not limited to the lane.
        /// A host can use this for a segment whose endpoints are at the same level.
        travel: f32,
    },
    /// A stroke of the [`Draw`](ValueTool::Draw) or [`Line`](ValueTool::Line) tool: each `Update` carries the whole
    /// stroke so far, and a click with no drag is a one-point stroke.
    #[non_exhaustive]
    Stroke {
        /// The points in the order the pointer passed them, as frame-snapped time and position; the Line tool's are
        /// the press point and the pointer.
        points: Vec<(Tick, f32)>,
    },
}

/// What a press on a [`ValueLine`] does off its keys and bend handles; on them a press drags them in every tool.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum ValueTool {
    /// A drag moves the line's level; with the host's adding flag a click adds a key.
    #[default]
    Edit,
    /// A drag draws a freehand stroke.
    Draw,
    /// A drag draws a straight stroke from the press point to the pointer.
    Line,
    /// A click picks a key (Shift adds or removes it), and a drag off the keys sweeps a box that picks the keys in it
    /// (Shift adds them).
    Select,
}

/// What a [`ValueLine`] reports in a pass.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct ValueLineEvents {
    /// The drag, as one gesture.
    pub edit: Option<EditEvent<ValueLineEdit>>,
    /// A key asked for its menu: its time, a rect at the place to open it and the pointer's position.
    pub context: Option<(Tick, Rect, Option<Pos2>)>,
    /// A primary click on the line that added no key: its modifiers and its press origin. The
    /// host applies it as a click on what lies under the line at that origin, so the line's rank does not swallow a
    /// click on the clip body. A level drag short enough to count as a click passes too, unless Shift or Cmd/Ctrl is
    /// held.
    pub passed: Option<(craft_keymap::Mods, Pos2)>,
    /// A bend handle asked for its menu: its segment, the handle's rect to open it at and the pointer's position.
    pub bend_context: Option<(usize, Rect, Option<Pos2>)>,
    /// A change of the selected keys under [`ValueTool::Select`], each key by its place in time order: a click's
    /// pick or a box's sweep, reported once at its release, or the pick of an unselected key whose drag starts.
    pub select: Option<SelectionChange<usize>>,
    /// A primary double press on the line (a key, the line, its band or its surface), at its press origin: the host
    /// opens what the line belongs to, as a double click on a clip's body opens the clip. The double press's own click
    /// adds no key and no stroke; a key the first click added is the host's to take back.
    pub opened: Option<Pos2>,
}

/// Notes a primary double press of the pass in `events.opened`.
fn note_opened(press: PressState, events: &mut ValueLineEvents) {
    if let PressPhase::Down { start, .. } = press.phase
        && start.button == PointerButton::Primary
        && press.double_pressed()
    {
        events.opened = events.opened.or(Some(start.origin));
    }
}

/// A band under this share of the control height is too short to edit a level on: the line is not drawn and takes no
/// press.
const MIN_BAND_SHARE: f32 = 0.25;

/// The line: `LINE.at(owner_index(owner))`.
const LINE: PartKey = PartKey::new("valueLine");
/// A track's band while keys are being added: `BAND.at(owner_index(owner))`. A click anywhere in it adds a key at the
/// click's time and height.
const BAND: PartKey = PartKey::new("valueLineBand");
/// Where a stroke or a select box starts under the Draw, Line and Select tools: `SURFACE.at(owner_index(owner))`. It
/// stands in place of the line's part.
const SURFACE: PartKey = PartKey::new("valueLineSurface");
/// A key: `KEY.at(key_index(owner, n))`, `n` its place in time order.
const KEY: PartKey = PartKey::new("valueLineKey");
/// A bend handle: `BEND.at(key_index(owner, segment))`, packed as the keys are under a key of its own, so a key and a
/// bend of one place differ.
const BEND: PartKey = PartKey::new("valueLineBend");
/// Keys per line that get a part of their own: the key index packs the owner above this many places. Bends of
/// segments past it get no part either.
const KEYS_PER_LINE: u64 = 1 << 16;
/// The points a level press moves up or down before it is a drag: less than the click distance, more than a resting hand.
const LEVEL_SLOP: f32 = 2.0;

/// The line ranks over the clip body (`Body, 2`) and under clip edges and keys, so an edge or a key at the same point
/// wins the press.
const LINE_PRIORITY: HitPriority = HitPriority::new(HitLevel::Body, 3);
/// A bend handle ranks over the line and the clip edges and under the keys, so a press on a bend never moves a key or
/// the level, and a key at the same point wins.
const BEND_PRIORITY: HitPriority = HitPriority::new(HitLevel::Edge, 1);
/// A key ranks over the line and the clip edges.
const KEY_PRIORITY: HitPriority = HitPriority::new(HitLevel::Handle, 0);

/// The colours of a value line, built in the style hook of the row that hosts the lane.
#[derive(Clone, Debug, PartialEq)]
pub struct ValueLineLook {
    /// The line.
    line: StyleColor,
    /// The shadow under the line, so it reads over any clip colour.
    shadow: StyleColor,
    /// A key; hovered or pressed in the accent.
    key: Stateful<StyleColor>,
    /// A track's line, its keys at rest and its name over the lane's end: apart from the clips' white lines, as
    /// production drew a track's automation lane in gold.
    track: StyleColor,
    /// A track's line under [`LineInk::Accent`](crate::LineInk::Accent).
    track_accent: StyleColor,
    /// A track line's key; hovered or pressed in the accent.
    track_key: Stateful<StyleColor>,
    /// A track's line and its keys at rest under [`LineInk::Text`](crate::LineInk::Text).
    track_text: StyleColor,
    /// A key of a line under [`LineInk::Text`](crate::LineInk::Text); hovered or pressed in the accent.
    track_text_key: Stateful<StyleColor>,
    /// A selected key's glyph and ring, and a select box's edge.
    selection: StyleColor,
    /// Between a track line's name and the lane's edges.
    pad: f32,
    /// The thickness of the floating bar a scroll area lays over its content's end edge: a track line's name that
    /// stands at the end of the view keeps clear of it.
    bar: f32,
    /// The side of a key's glyph and of its hit area, and of a bend handle's hit area.
    glyph: f32,
    /// The radius of a bend handle's dot, a small handle's: it reads smaller than a key.
    bend_dot: f32,
    /// The least width of a segment that shows its bend handle: a narrower one leaves no room to grip the bend apart
    /// from the keys at its ends.
    grab: f32,
    /// The least band height the line is drawn and edited on.
    min_band: f32,
}

impl ValueLineLook {
    /// The look the tokens give: a clip's line and its keys in `text.on_picture` (they lie on the clip's strong fill, as
    /// its name does) over a `surface.canvas` shadow, a hovered or selected key in `accent.indicator`; a track's line, a
    /// data mark over the whole lane, in `data.yellow` (`accent.indicator` or `text.normal` as its ink asks). A bend shows on a segment at least `size.hit.grab` wide, as a
    /// dot of `size.handle.sm` across.
    pub fn of(cx: &StyleCx<'_>) -> Self {
        let tokens = cx.tokens;
        let rest = cx.color(tokens.color.text.on_picture);
        let hot = cx.color(tokens.color.accent.indicator);
        let track = cx.color(tokens.color.data.yellow);
        let text = cx.color(tokens.color.text.normal);
        ValueLineLook {
            line: rest,
            shadow: cx.color(tokens.color.surface.canvas),
            key: Stateful::new(rest).off(States::new(rest, hot, hot, rest)),
            track,
            track_accent: hot,
            track_key: Stateful::new(track).off(States::new(track, hot, hot, track)),
            track_text: text,
            track_text_key: Stateful::new(text).off(States::new(text, hot, hot, text)),
            selection: hot,
            pad: tokens.space.gap.tight,
            bar: cx.scroll_bar_of(ScrollBarKind::Floating).thickness,
            glyph: tokens.size.icon.sm,
            bend_dot: tokens.size.handle.sm / 2.0,
            grab: tokens.size.hit.grab,
            min_band: cx.control().height * MIN_BAND_SHARE,
        }
    }

    /// A music clip shows its curve on a tinted canvas below the solid title band.
    /// Keep the keys and bends legible against that clip's tint, including while selected.
    pub(super) fn on_tint(&self, cx: &StyleCx<'_>, fill: Option<DataColor>) -> Self {
        let colors = &cx.tokens.color;
        // An inactive clip's data fill is the disabled colour in place of its label.
        let tint = fill.map_or(colors.state.disabled_fill, |fill| Rgba::from(fill.0));
        let (base, opacity) = super::clips::ClipLook::music_preview(cx);
        let body = over(tint.faded(opacity), base);
        let ink = |color| cx.color(ensure_contrast(color, body, non_text_contrast_min(cx.contrast())));
        let line = ink(colors.text.normal);
        let hot = ink(colors.accent.indicator);
        Self { line, key: Stateful::new(line).off(States::new(line, hot, hot, line)), selection: hot, ..self.clone() }
    }

    /// The side of a key's glyph, for a lane that draws handles of its own at a key's size.
    pub(super) fn glyph(&self) -> f32 {
        self.glyph
    }

    /// A clip line's key colours, for a lane that draws handles of its own in a key's colours.
    pub(super) fn key_color(&self) -> &Stateful<StyleColor> {
        &self.key
    }
}

/// What a press on the line grabbed, worked out when its drag started.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Grab {
    /// The line's level, pressed at `y` where the line stood at `position`.
    Level { between: Option<(Tick, Tick)>, position: f32, y: f32 },
    /// A key, `n` in time order, grabbed `offset` from its centre and kept within `lo..=hi` (a frame short of its
    /// neighbours); `index` is the index its moves report.
    Key { n: usize, index: usize, from: Tick, offset: Vec2, lo: Option<Tick>, hi: Option<Tick> },
    /// The bend handle of `segment`, pressed at `y` where it stood at `position`.
    Bend { segment: usize, position: f32, y: f32 },
    /// A stroke, straight under the Line tool: its points so far are the drag's reached edit ([`LineDrag::now`]).
    Stroke { straight: bool },
    /// A select box from the press origin to the pointer the drag last reached; with `add` (Shift at the start) its
    /// keys join the selection. It reports no edit, so its drag's gesture and edits stay at rest.
    Sweep { add: bool, origin: Pos2, to: Pos2 },
}

/// A drag under way, kept in the host's press slot from its start to its release or cancel. The slot is the host's
/// one press slot of this type, shared by every line of the lane, so it names the line that owns it.
#[derive(Clone, Debug)]
struct LineDrag {
    owner: LineOwner,
    grab: Grab,
    id: GestureId,
    /// The edit the drag began from: a cancel restores it.
    rest: ValueLineEdit,
    /// The edit the drag has reached.
    now: ValueLineEdit,
    /// The press that drags.
    press: PressStart,
    /// The drag was cancelled while its press is still down: the rest of that press does nothing.
    over: bool,
    /// Its line read the drag's start or a move of it in this pass, so its release may still come.
    read: bool,
}

/// The owner of the line whose drag runs in the lane; `None` with no drag, or one already cancelled.
pub(super) fn dragged_line<C: Component>(cx: &mut Cx<'_, C>) -> Option<LineOwner> {
    cx.press_slot::<LineDrag>().as_ref().filter(|drag| !drag.over && !matches!(drag.grab, Grab::Sweep { .. })).map(|drag| drag.owner)
}

/// Ends the drag that runs in the lane when its line is none of `lines`, the ones the lane works in this pass: the
/// release of its press would not reach it. Gives its owner and the `Cancel` that puts back the edit it began from. The
/// press may still be down and come back to the line, so the slot keeps it as over. A select box reports no edit and
/// stays.
///
/// `document_moved` says why the line is not worked: true when the document changed under the drag (its lane locked,
/// the host gives no such line any more), false when the lane's tool no longer works lines. The first ends as the
/// host having changed what the press acts on, so a host that reverts a cancelled gesture does not also take back the
/// change that ended it ([`craft_behavior::CancelReason::document_moved`]); the second as a cancel the host reverts.
pub(super) fn cancel_lost_drag<C: Component>(
    cx: &mut Cx<'_, C>,
    mut lines: impl Iterator<Item = LineOwner>,
    document_moved: bool,
) -> Option<(LineOwner, EditEvent<ValueLineEdit>)> {
    let owner = dragged_line(cx).filter(|owner| lines.all(|line| line != *owner))?;
    let drag = cx.press_slot::<LineDrag>().as_mut()?;
    drag.over = true;
    let why = if document_moved { PressCancel::Host } else { PressCancel::Disabled };
    Some((owner, EditEvent::cancel(drag.id, why.into(), Some(Mixed::Same(drag.rest.clone())))))
}

/// Drops an edit drag whose release no line read (the host changed the line's tool, or a key or bend went away), so
/// nothing ends it later, when the host would revert the edits made since. Call it once the lines have read the pass.
/// A drag its line read in this pass stays although the button is up: a press that starts its drag and ends in one
/// frame reports the start in one pass and the release in the next ([`craft_behavior::PressPhase`]).
pub(super) fn drop_ended_drag<C: Component>(cx: &mut Cx<'_, C>) {
    let down = cx.response.ctx.input(|input| input.pointer.primary_down());
    let slot = cx.press_slot::<LineDrag>();
    let read = slot.as_mut().is_some_and(|drag| std::mem::take(&mut drag.read));
    if !down && !read {
        slot.take_if(|drag| !matches!(drag.grab, Grab::Sweep { .. }));
    }
}

impl LineDrag {
    /// Whether `press` is the one that began this drag. A drag whose release no line read can stay in the slot, and no
    /// later press is to go on with it. A press is known by its button and time: its origin is in its part's space,
    /// which the host may zoom or move during the press.
    fn begun_by(&self, press: PressPhase) -> bool {
        press.start().is_some_and(|start| (start.button, start.time.to_bits()) == (self.press.button, self.press.time.to_bits()))
    }
}

/// Whether `press` is the one whose line drag [`cancel_lost_drag`] ended.
fn press_is_over<C: Component>(cx: &mut Cx<'_, C>, press: PressPhase) -> bool {
    cx.press_slot::<LineDrag>().as_ref().is_some_and(|drag| drag.over && drag.begun_by(press))
}

impl Default for LineDrag {
    /// A resting slot: a drag writes the whole slot when it starts, except a select box, which reports no edit and
    /// keeps this gesture and these edits.
    fn default() -> Self {
        let rest = ValueLineEdit::Level { between: None, position: 0.0 };
        LineDrag {
            owner: LineOwner::Track(crate::model::TrackId(0)),
            grab: Grab::Level { between: None, position: 0.0, y: 0.0 },
            id: GestureId::default(),
            rest: rest.clone(),
            now: rest,
            press: PressStart::new(Pos2::ZERO, PointerButton::Primary, 0.0, 1),
            over: false,
            read: false,
        }
    }
}

/// The index of `owner`'s line part: clips `3n`, tracks `3n + 1` and the strip 2, so no two owners share one.
fn owner_index(owner: LineOwner) -> u64 {
    match owner {
        LineOwner::Clip(clip) => clip.0.wrapping_mul(3),
        LineOwner::Track(track) => track.0.wrapping_mul(3).wrapping_add(1),
        LineOwner::Strip => 2,
    }
}

/// The owner of the value line that the part `key` at `index` belongs to, the line itself, its stroke surface, one of
/// its keys or one of its bend handles; `None` for a part of no value line. A host's probe names with it what a press
/// there edits.
pub fn line_part_owner(key: PartKey, index: u64) -> Option<LineOwner> {
    let line = if key == LINE || key == SURFACE {
        index
    } else if key == KEY || key == BEND {
        index / KEYS_PER_LINE
    } else {
        return None;
    };
    // The inverse of `owner_index`: the remainder names the kind, and 2 is the strip's alone.
    match line % 3 {
        0 => Some(LineOwner::Clip(ClipId(line / 3))),
        1 => Some(LineOwner::Track(TrackId(line / 3))),
        _ => (line == 2).then_some(LineOwner::Strip),
    }
}

/// The index of key `n` (time order) of `owner`'s line: the owner's index times [`KEYS_PER_LINE`] plus `n`. Clip 7's
/// line is 21, its keys 1376256 (`21 << 16`), 1376257 and on; track 2's line is 7, its key 1 is 458753; the strip's
/// line is 2, its key 0 is 131072. A bend packs its segment the same way.
fn key_index(owner: LineOwner, n: usize) -> u64 {
    owner_index(owner).wrapping_mul(KEYS_PER_LINE).wrapping_add(n as u64)
}

/// `points` with `point` added at the end: a point at the last one's time takes its place, so each time holds one
/// position and a still pointer adds nothing.
fn extend_stroke(mut points: Vec<(Tick, f32)>, point: (Tick, f32)) -> Vec<(Tick, f32)> {
    match points.last_mut() {
        Some(last) if last.0 == point.0 => *last = point,
        _ => points.push(point),
    }
    points
}

/// Strokes `points` with the line's shadow under it, when it has a segment.
fn stroke_path(draw: &Draw<'_>, points: Vec<Pos2>, color: StyleColor, shadow: StyleColor) {
    if points.len() >= 2 {
        let path = PaintShape::Path(points);
        draw.stroke(&path, StrokeWidth::Medium, shadow);
        draw.stroke(&path, StrokeWidth::Thin, color);
    }
}

/// Thin only the painted curve of a tiny clip. The hit test, edits and key glyphs
/// keep every sample. The band spans the lane, so measure the path itself.
/// A monotone run within a quarter physical pixel can become a straight segment:
/// each height still occurs within that same horizontal interval. Keep reversals.
fn thin_clip_path(points: &mut Vec<Pos2>, pixels_per_point: f32) {
    if points.len() < 16 || (points[points.len() - 1].x - points[0].x) * pixels_per_point > 8.0 {
        return;
    }
    let mut kept = 2;
    for read in 2..points.len() {
        let (a, b, c) = (points[kept - 2], points[kept - 1], points[read]);
        let monotone = (a.y <= b.y && b.y <= c.y) || (a.y >= b.y && b.y >= c.y);
        if monotone && a.x <= b.x && b.x <= c.x && (c.x - a.x) * pixels_per_point <= 0.25 {
            kept -= 1;
        }
        points[kept] = c;
        kept += 1;
    }
    points.truncate(kept);
}

#[cfg(test)]
#[craft_ui::testing::trial]
fn tiny_volume_paths_keep_endpoints_and_turns() {
    let curve: Vec<_> = (0..=96)
        .map(|n| {
            let y = if n <= 32 {
                n
            } else if n <= 64 {
                64 - n
            } else {
                n - 64
            };
            pos2(n as f32 / 32.0, y as f32)
        })
        .collect();
    let mut tiny = curve.clone();
    thin_clip_path(&mut tiny, 1.0);
    assert_eq!(tiny.len(), 13);
    for n in [0, 32, 64, 96] {
        assert!(tiny.contains(&curve[n]));
    }
    let mut zoomed = curve.clone();
    thin_clip_path(&mut zoomed, 3.0);
    assert_eq!(zoomed, curve);
    let mut alternating: Vec<_> = (0..32).map(|n| pos2(1.0, (n % 2) as f32)).collect();
    let original = alternating.clone();
    thin_clip_path(&mut alternating, 1.0);
    assert_eq!(alternating, original);
}

/// One value line: what a press does depends on its [`ValueTool`].
///
/// - Under `Edit`, a click with `adding`, or with just Cmd/Ctrl or Alt/Option on a clip's line, adds a frame-snapped
///   key where none is, a line drag moves the level from its first points up or down, and a primary click that adds
///   nothing passes to what lies under the line ([`ValueLineEvents::passed`]).
/// - Under `Draw` and `Line`, a drag off the keys and bends is a stroke and a click with no drag a one-point stroke;
///   under `Select`, a click off the keys clears the selection (not with Shift) and a drag sweeps a box. Their
///   surface takes the line's place: a clip's line spans its points' time, a track's or the strip's its whole band.
/// - In every tool a key drag moves the key in time and value, a bend drag moves its bend, a secondary click on a key
///   or a bend reports its menu, Delete removes the focused key and Escape cancels a drag. Every time the line
///   reports is frame-snapped; the host rounds to a grid of its own.
/// - The line ranks `Body, 3`: over the clip body, under the clip edges (`Edge, 0`), the bends (`Edge, 1`) and the keys
///   (`Handle, 0`). A secondary click on the line is not the line's: it reaches the clip under it.
/// - A drag is one gesture (`Begin`, `Update`, `Commit`, or `Cancel` with the edit it began from); an added or a
///   deleted key and a one-point stroke are one `Set` whose `before` is the inverse edit.
/// - A click with no drag changes nothing, except as said above: an adding click, a stroke tool's click and a Select
///   click.
/// - The phases come from the host's press, one per pass; a second pass in a frame gets no new input, so it reports no
///   new press or release, and a drag reports an `Update` only when its edit changes: a resting drag reports nothing.
pub struct ValueLine<'a> {
    owner: LineOwner,
    info: ValueLineInfo<'a>,
    band: Rect,
    tool: ValueTool,
    hint: Option<Label>,
    read_only: bool,
}

/// `part` with `hint` as its tooltip, when there is one.
fn hinted<'p>(part: PartBuilder<'p>, hint: Option<&Label>) -> PartBuilder<'p> {
    match hint {
        Some(hint) => part.tooltip(hint.clone()),
        None => part,
    }
}

impl<'a> ValueLine<'a> {
    /// The line `info` of `owner`, in `band`, under [`ValueTool::Edit`]. The band spans the lane's width (its left is
    /// the time area's left edge, which [`TimeAxis::x_of`] measures from) and the height the line's 0 to 1 positions
    /// span; the line itself runs from its first point's time to its last's.
    // The signature carries no lane rect, so `band` must be lane-wide for the times to land; a clip's band is the
    // lane's width over the clip's line height.
    pub fn new(owner: LineOwner, info: ValueLineInfo<'a>, band: Rect) -> Self {
        ValueLine { owner, info, band, tool: ValueTool::Edit, hint: None, read_only: false }
    }

    /// A read-only line offers no numeric actions and drops `SetValue` requests.
    #[must_use]
    pub fn read_only(mut self, read_only: bool) -> Self {
        self.read_only = read_only;
        self
    }

    /// What a press off the keys and bend handles does.
    #[must_use]
    pub fn tool(mut self, tool: ValueTool) -> Self {
        self.tool = tool;
        self
    }

    /// The tooltip every part of the line shows: the hint of what the line lies over (a clip's), so the pointer over
    /// the line reads what it reads over the rest of the clip.
    #[must_use]
    pub fn hint(mut self, hint: Option<Label>) -> Self {
        self.hint = hint;
        self
    }

    /// The keys in time order.
    fn sorted(&self) -> Cow<'a, [ValueKey]> {
        // Hosts usually supply keys in order. Parts, update, accessibility and
        // paint can all borrow them. The fallback keeps equal times stable.
        if self.info.keys.is_sorted_by_key(|key| key.at) {
            return Cow::Borrowed(self.info.keys);
        }
        let mut keys = self.info.keys.to_vec();
        keys.sort_by_key(|key| key.at);
        Cow::Owned(keys)
    }

    /// Whether the band is tall enough to show and edit the line.
    fn shown(&self, look: &ValueLineLook) -> bool {
        self.band.height() >= look.min_band && self.band.height() > 0.0 && self.band.width() > 0.0
    }

    /// Whether the line spans its whole band and takes the track look: a track's line and the strip's.
    fn spans_band(&self) -> bool {
        matches!(self.owner, LineOwner::Track(_) | LineOwner::Strip)
    }

    fn y_of(&self, position: f32) -> f32 {
        self.band.bottom() - position.clamp(0.0, 1.0) * self.band.height()
    }

    fn position_of(&self, y: f32) -> f32 {
        ((self.band.bottom() - y) / self.band.height()).clamp(0.0, 1.0)
    }

    /// The key a click at `origin` adds: at its frame-snapped time and its height, at the top for a click above the
    /// band (a clip's name band, where production's click on an automation clip added its point at the top).
    pub(super) fn add_at(&self, axis: &TimeAxis, origin: Pos2) -> EditEvent<ValueLineEdit> {
        let (at, position) = self.point_at(axis, origin);
        EditEvent::set(Mixed::Same(ValueLineEdit::DeleteKey { at }), ValueLineEdit::AddKey { at, position }, Arc::from(self.name()), None)
    }

    /// The frame-snapped time and the position of the screen point `pos`: a stroke's point.
    fn point_at(&self, axis: &TimeAxis, pos: Pos2) -> (Tick, f32) {
        (axis.format.rate.snap_nearest(axis.tick_at(pos.x, self.band.left())), self.position_of(pos.y))
    }

    /// The line's position at `t`: interpolated between its points, held at its ends; `None` without points.
    fn position_at(&self, t: Tick) -> Option<f32> {
        let points = self.info.points;
        let (first, last) = (points.first()?, points.last()?);
        if t <= first.0 {
            return Some(first.1);
        }
        if t >= last.0 {
            return Some(last.1);
        }
        let after = points.iter().position(|point| point.0 > t)?;
        let (a, b) = (points[after - 1], points[after]);
        let span = (b.0 - a.0).0 as f64;
        let share = if span > 0.0 { ((t - a.0).0 as f64 / span) as f32 } else { 0.0 };
        Some(a.1 + (b.1 - a.1) * share)
    }

    /// Access needs only the presence of the same single point or clipped
    /// segment that screen_points would emit, not its sampled geometry.
    fn has_screen_points(&self, axis: &TimeAxis) -> bool {
        let (left, right) = (self.band.left(), self.band.right());
        match self.info.trace.unwrap_or(self.info.points) {
            [] => false,
            [(t, _)] => (left..=right).contains(&axis.x_of(*t, left)),
            points => points.windows(2).any(|pair| !(axis.x_of(pair[1].0, left) < left || axis.x_of(pair[0].0, left) > right)),
        }
    }

    /// The line as drawn on screen, cut to the band's width: the host's trace where it gives one, else the straight
    /// segments between the points.
    fn screen_points(&self, axis: &TimeAxis) -> Vec<Pos2> {
        self.placed(axis, self.info.trace.unwrap_or(self.info.points))
    }

    /// `points` on screen, cut to the band's width.
    fn placed(&self, axis: &TimeAxis, points: &[(Tick, f32)]) -> Vec<Pos2> {
        let (left, right) = (self.band.left(), self.band.right());
        let mut placed = points.iter().map(|&(t, position)| pos2(axis.x_of(t, left), self.y_of(position)));
        let mut out = Vec::with_capacity(placed.len());
        let Some(mut previous) = placed.next() else { return out };
        if placed.len() == 0 && (left..=right).contains(&previous.x) {
            out.push(previous);
        }
        let cut = |a: Pos2, b: Pos2, x: f32| {
            let across = b.x - a.x;
            let share = if across.abs() > f32::EPSILON { (x - a.x) / across } else { 0.0 };
            pos2(x, a.y + (b.y - a.y) * share)
        };
        for b in placed {
            let a = previous;
            previous = b;
            if b.x < left || a.x > right {
                continue;
            }
            let from = if a.x < left { cut(a, b, left) } else { a };
            let to = if b.x > right { cut(a, b, right) } else { b };
            if out.last() != Some(&from) {
                out.push(from);
            }
            out.push(to);
        }
        out
    }

    fn key_center(&self, axis: &TimeAxis, key: &ValueKey) -> Pos2 {
        pos2(axis.x_of(key.at, self.band.left()), self.y_of(key.position))
    }

    fn key_rect(&self, axis: &TimeAxis, look: &ValueLineLook, key: &ValueKey) -> Rect {
        Rect::from_center_size(self.key_center(axis, key), vec2(look.glyph, look.glyph))
    }

    /// Whether a key's glyph (or a bend's handle) shows in the band.
    fn key_shown(&self, rect: Rect) -> bool {
        rect.center().x >= self.band.left() - rect.width() / 2.0 && rect.center().x <= self.band.right() + rect.width() / 2.0
    }

    /// The bends whose handles show, each with its handle's rect, a key glyph's size: none on a segment narrower than
    /// the look's `grab` on screen, which leaves no room to grip it apart from its keys, and none past the band's ends.
    fn shown_bends(&self, axis: &TimeAxis, look: &ValueLineLook) -> Vec<(ValueBend, Rect)> {
        let (points, left) = (self.info.points, self.band.left());
        self.info
            .bends
            .iter()
            .filter(|bend| (bend.segment as u64) < KEYS_PER_LINE)
            .filter_map(|bend| {
                let (a, b) = (points.get(bend.segment)?, points.get(bend.segment + 1)?);
                let wide = (axis.x_of(b.0, left) - axis.x_of(a.0, left)).abs();
                let center = pos2(axis.x_of(bend.at, left), self.y_of(bend.position));
                let rect = Rect::from_center_size(center, vec2(look.glyph, look.glyph));
                (wide >= look.grab && self.key_shown(rect)).then_some((*bend, rect))
            })
            .collect()
    }

    /// Where a stroke or a select box starts: a clip's line over its points' time, a track's or the strip's over its
    /// whole band. `None` under [`ValueTool::Edit`], which has none, and for a clip's line with no points in view.
    fn surface(&self, axis: &TimeAxis) -> Option<Rect> {
        if self.tool == ValueTool::Edit {
            return None;
        }
        if self.spans_band() {
            return Some(self.band);
        }
        let left = self.band.left();
        let (first, last) = (self.info.points.first()?, self.info.points.last()?);
        let span = Rect::from_x_y_ranges(axis.x_of(first.0, left)..=axis.x_of(last.0, left), self.band.y_range()).intersect(self.band);
        span.is_positive().then_some(span)
    }

    fn line_part(&self) -> PartRef {
        LINE.at(owner_index(self.owner))
    }

    fn surface_part(&self) -> PartRef {
        SURFACE.at(owner_index(self.owner))
    }

    /// The band part a click adds a key in: a track's or the strip's line while keys are being added under `Edit`, as
    /// its lane is its own band.
    fn band_part(&self, adding: bool) -> Option<PartRef> {
        (adding && self.tool == ValueTool::Edit && self.spans_band()).then(|| BAND.at(owner_index(self.owner)))
    }

    fn key_part(&self, n: usize) -> PartRef {
        KEY.at(key_index(self.owner, n))
    }

    fn bend_part(&self, segment: usize) -> PartRef {
        BEND.at(key_index(self.owner, segment))
    }

    /// The index a drag of key `n` reports, and the pick it makes first. Under `Select` the index is the key's place in
    /// the host's `selected` list, so the host moves the selection with it: a selected key's place there, and a key the
    /// list lacks is picked first, alone (index 0) or with `shift` added at the list's end (index the list's length).
    /// Else `n`, its place in time order, with no pick.
    fn held_index(&self, n: usize, shift: bool) -> (usize, Option<SelectionChange<usize>>) {
        if self.tool != ValueTool::Select {
            return (n, None);
        }
        let selected = self.info.selected;
        match selected.iter().position(|&picked| picked == n) {
            Some(place) => (place, None),
            None if shift => (selected.len(), Some(SelectionChange::Toggle(n))),
            None => (0, Some(SelectionChange::Set(vec![n]))),
        }
    }

    /// The keys a line press at `t` moves the level between: the neighbours around `t`, the line's end where a side
    /// has none; `None` for a line without keys, whose level is one value.
    fn between(&self, keys: &[ValueKey], t: Tick) -> Option<(Tick, Tick)> {
        if keys.is_empty() {
            return None;
        }
        let ends = (self.info.points.first().map_or(t, |point| point.0), self.info.points.last().map_or(t, |point| point.0));
        let before = keys.iter().rev().find(|key| key.at <= t).map_or(ends.0.min(t), |key| key.at);
        let after = keys.iter().find(|key| key.at > t).map_or(ends.1.max(t), |key| key.at);
        Some((before, after))
    }

    /// The name of the line's undo steps and access node.
    fn name(&self) -> &'a str {
        self.info.name.unwrap_or(self.info.key)
    }

    /// Registers the line's parts: the line (or, under the stroke and select tools, its surface), each bend handle and
    /// each key.
    pub fn parts<C: Component>(&self, axis: &TimeAxis, look: &ValueLineLook, adding: bool, cx: &mut PartsCx<'_, C>) {
        if !self.shown(look) {
            return;
        }
        let hint = self.hint.as_ref();
        if let Some(band) = self.band_part(adding) {
            hinted(cx.part(band, self.band), hint)
                .sense(Sense::CLICK)
                .priority(LINE_PRIORITY)
                .cursor(CursorIcon::Crosshair)
                .pointer_only("the host's keyframe commands add a key without the pointer");
        }
        if let Some(surface) = self.surface(axis) {
            let cursor = if self.tool == ValueTool::Select { CursorIcon::Default } else { CursorIcon::Crosshair };
            hinted(cx.part(self.surface_part(), surface), hint)
                .sense(Sense::CLICK | Sense::DRAG)
                .priority(LINE_PRIORITY)
                .cursor(cursor)
                .pointer_only("the host's keyframe and selection commands change the line without the pointer");
        } else if self.tool == ValueTool::Edit {
            let points = self.screen_points(axis);
            if !points.is_empty() {
                let cursor = if adding { CursorIcon::Crosshair } else { CursorIcon::ResizeVertical };
                // No context click: a secondary click on the line reaches the clip body under it. The line stacks over
                // its own band, which shares its rank: a press on the line drags the level, one off it adds a key.
                hinted(cx.part(self.line_part(), HitShape::polyline(points, false)), hint)
                    .sense(Sense::CLICK | Sense::DRAG)
                    .priority(LINE_PRIORITY)
                    .stacking(1)
                    .cursor(cursor)
                    .pointer_only("the host's level and keyframe commands change the line without the pointer");
            }
        }
        for (bend, rect) in self.shown_bends(axis, look) {
            hinted(cx.part(self.bend_part(bend.segment), rect), hint)
                .sense(Sense::CLICK | Sense::DRAG | Sense::CONTEXT_CLICK)
                .priority(BEND_PRIORITY)
                .cursor(CursorIcon::ResizeVertical)
                .pointer_only("the host's bend commands change a bend without the pointer");
        }
        for (n, key) in self.sorted().iter().enumerate().take(KEYS_PER_LINE as usize) {
            let rect = self.key_rect(axis, look, key);
            if !self.key_shown(rect) {
                continue;
            }
            hinted(cx.part(self.key_part(n), rect), hint)
                .sense(Sense::CLICK | Sense::DRAG | Sense::CONTEXT_CLICK | Sense::TAKE_FOCUS)
                .priority(KEY_PRIORITY)
                .cursor(CursorIcon::Move)
                .focusable()
                .deletes();
        }
    }

    /// Declares the line's access node, keyed `<key>`, each key's, keyed `<key>.kf.<n>` and selected when the key is,
    /// and each shown bend's, a
    /// slider over its position keyed `<key>.bend.<segment>`. A line without bends declares no bend node.
    pub fn access(&self, access: &mut Access, axis: &TimeAxis, look: &ValueLineLook) {
        if !self.shown(look) {
            return;
        }
        if let Some(part) = self.level_part(axis) {
            let node = access.node(part, Role::SLIDER);
            node.name = Name::Text(self.name().to_owned());
            if self.read_only {
                node.flags |= Flags::READ_ONLY;
            }
            // A line at several levels has no one value to set.
            node.numeric = Some(match self.level() {
                Some(level) => Numeric::new(f64::from(level), 0.0..=1.0),
                None => Numeric::empty(0.0..=1.0).settable(false),
            });
            node.full_key(self.info.key);
        }
        for (n, key) in self.sorted().iter().enumerate().take(KEYS_PER_LINE as usize) {
            if !self.key_shown(self.key_rect(axis, look, key)) {
                continue;
            }
            let node = access.node(self.key_part(n), Role::BUTTON);
            let mut name = String::with_capacity(self.name().len() + 13);
            name.push_str(self.name());
            name.push(' ');
            append_time(&mut name, key.at, &axis.format);
            node.name = Name::Text(name);
            if self.info.selected.contains(&n) {
                node.selected = Some(true);
            }
            node.full_key(part_key(self.info.key, &format!("kf.{n}")));
        }
        for (bend, _) in self.shown_bends(axis, look) {
            let node = access.node(self.bend_part(bend.segment), Role::SLIDER);
            node.name = Name::Text(format!("{} bend {}", self.name(), bend.segment + 1));
            if self.read_only {
                node.flags |= Flags::READ_ONLY;
            }
            node.numeric = Some(Numeric::new(f64::from(bend.position.clamp(0.0, 1.0)), 0.0..=1.0));
            node.full_key(part_key(self.info.key, &format!("bend.{}", bend.segment)));
        }
    }

    /// The part whose node is the line's: the line itself, or under the stroke and select tools the surface that stands
    /// in its place.
    fn level_part(&self, axis: &TimeAxis) -> Option<PartRef> {
        match self.surface(axis) {
            Some(_) => Some(self.surface_part()),
            None => (self.tool == ValueTool::Edit && self.has_screen_points(axis)).then(|| self.line_part()),
        }
    }

    /// The one level the whole line is at, 0 to 1; `None` for a line without points and one at several levels.
    fn level(&self) -> Option<f32> {
        let mut values = self.info.points.iter().map(|(_, value)| *value);
        let first = values.next().filter(|value| value.is_finite())?;
        values.all(|value| value == first).then(|| first.clamp(0.0, 1.0))
    }

    /// The edit an assistive technology `SetValue` request on the line's node or a bend's asks for. A request during a
    /// drag, on a read-only line, or on a read-only or disabled component is dropped.
    fn set_value<C: Component>(&self, axis: &TimeAxis, look: &ValueLineLook, cx: &mut Cx<'_, C>) -> Option<EditEvent<ValueLineEdit>> {
        let position = |value: f64| value.clamp(0.0, 1.0) as f32;
        let level = self.level_part(axis).zip(self.level()).and_then(|(part, from)| {
            let to = position(cx.intents().take_set_value_at(part)?);
            let at = |position| ValueLineEdit::Level { between: None, position };
            (to != from).then(|| (at(from), at(to)))
        });
        let (before, after) = level.or_else(|| {
            self.shown_bends(axis, look).into_iter().find_map(|(bend, _)| {
                let to = position(cx.intents().take_set_value_at(self.bend_part(bend.segment))?);
                let at = |position, travel| ValueLineEdit::Bend { segment: bend.segment, position, travel };
                // The travel a drag to that position has.
                let travel = (bend.position - to) * self.band.height();
                (to != bend.position.clamp(0.0, 1.0)).then(|| (at(bend.position, 0.0), at(to, travel)))
            })
        })?;
        let takes = cx.resolved.enabled && !cx.resolved.read_only && !self.read_only && cx.press_slot::<LineDrag>().is_none();
        takes.then(|| EditEvent::set(Mixed::Same(before), after, Arc::from(self.name()), None))
    }

    /// Turns the pass's presses on the line into the edit, the menus asked for and the selection change.
    pub fn update<C: Component>(&mut self, axis: &TimeAxis, look: &ValueLineLook, adding: bool, cx: &mut Cx<'_, C>) -> ValueLineEvents {
        let mut events = ValueLineEvents::default();
        if !self.shown(look) {
            return events;
        }
        events.edit = self.set_value(axis, look, cx);
        let keys = self.sorted();
        let label = || Arc::<str>::from(self.name());
        for (n, key) in keys.iter().enumerate().take(KEYS_PER_LINE as usize) {
            let part = self.key_part(n);
            if let Some((at, by_pointer)) = context_menu(cx, part) {
                events.context = Some((key.at, self.key_rect(axis, look, key), by_pointer.then_some(at)));
            }
            if cx.active_part() == Some(part) {
                let forward = cx.intents().take_exact(&Intent::delete(true, Granularity::Unit));
                let backward = cx.intents().take_exact(&Intent::delete(false, Granularity::Unit));
                if forward || backward {
                    let before = ValueLineEdit::AddKey { at: key.at, position: key.position };
                    events.edit = Some(EditEvent::set(Mixed::Same(before), ValueLineEdit::DeleteKey { at: key.at }, label(), None));
                }
            }
            let Some(press) = cx.part_if_declared(part).map(|result| result.press) else { continue };
            if press.phase.start().is_none_or(|start| start.button != PointerButton::Primary) || press_is_over(cx, press.phase) {
                continue;
            }
            note_opened(press, &mut events);
            match press.phase {
                PressPhase::DragStart { start, .. } => {
                    let (lo, hi) = self.key_limits(&keys, n, axis.frame());
                    let (index, pick) = self.held_index(n, press.mods.shift);
                    if pick.is_some() {
                        events.select = pick;
                    }
                    let grab = Grab::Key { n, index, from: key.at, offset: start.origin - self.key_center(axis, key), lo, hi };
                    let rest = ValueLineEdit::MoveKey { from: key.at, to: key.at, position: key.position, index };
                    events.edit = Some(self.begin(cx, start, grab, rest.clone(), rest, label()));
                }
                PressPhase::Release { click: true, .. } if self.tool == ValueTool::Select => {
                    events.select = Some(if press.mods.shift { SelectionChange::Toggle(n) } else { SelectionChange::Set(vec![n]) });
                }
                phase => {
                    if let Some(edit) = self.follow(cx, phase, axis, |grab| matches!(grab, Grab::Key { n: held, .. } if held == n)) {
                        events.edit = Some(edit);
                    }
                }
            }
        }
        // Every bend, as with the keys: a held handle that left the view is still followed to its release.
        let shown = self.shown_bends(axis, look);
        for bend in self.info.bends.iter().filter(|bend| (bend.segment as u64) < KEYS_PER_LINE) {
            let part = self.bend_part(bend.segment);
            if let Some(&(_, rect)) = shown.iter().find(|(shown, _)| shown.segment == bend.segment)
                && let Some((at, by_pointer)) = context_menu(cx, part)
            {
                events.bend_context = Some((bend.segment, rect, by_pointer.then_some(at)));
            }
            let Some(press) = cx.part_if_declared(part).map(|result| result.press) else { continue };
            if press.phase.start().is_none_or(|start| start.button != PointerButton::Primary) {
                continue;
            }
            if let PressPhase::DragStart { start, .. } = press.phase {
                let grab = Grab::Bend { segment: bend.segment, position: bend.position, y: start.origin.y };
                let rest = ValueLineEdit::Bend { segment: bend.segment, position: bend.position, travel: 0.0 };
                events.edit = Some(self.begin(cx, start, grab, rest.clone(), rest, label()));
            } else if let Some(edit) =
                self.follow(cx, press.phase, axis, |grab| matches!(grab, Grab::Bend { segment, .. } if segment == bend.segment))
            {
                events.edit = Some(edit);
            }
        }
        if let Some(press) = cx.part_if_declared(self.surface_part()).map(|result| result.press) {
            note_opened(press, &mut events);
            match self.tool {
                ValueTool::Select => self.sweep(cx, axis, &keys, press, &mut events),
                ValueTool::Draw | ValueTool::Line => {
                    if let Some(edit) = self.stroke(cx, axis, press, label()) {
                        events.edit = Some(edit);
                    }
                }
                ValueTool::Edit => {}
            }
        }
        let band = self.band_part(adding).and_then(|band| cx.part_if_declared(band)).map(|result| result.press);
        if let Some(press) = band {
            note_opened(press, &mut events);
        }
        if let Some(press) = band
            && let PressPhase::Release { start, click: true, .. } = press.phase
            && start.button == PointerButton::Primary
            && start.clicks < 2
        {
            let at = axis.format.rate.snap_nearest(axis.tick_at(start.origin.x, self.band.left()));
            // A click near a key can snap to its frame. DeleteKey is only a valid inverse if this edit creates a new key.
            if keys.binary_search_by_key(&at, |key| key.at).is_err() {
                let position = self.position_of(start.origin.y);
                events.edit =
                    Some(EditEvent::set(Mixed::Same(ValueLineEdit::DeleteKey { at }), ValueLineEdit::AddKey { at, position }, label(), None));
            }
        }
        if let Some(press) = cx.part_if_declared(self.line_part()).map(|result| result.press)
            && press.phase.start().is_some_and(|start| start.button == PointerButton::Primary)
            && !press_is_over(cx, press.phase)
        {
            self.level_press(cx, axis, &keys, press, adding, &mut events);
        }
        events
    }

    /// A press on the line's own part: a drag moves the level, a click passes to what lies under the line or, where the
    /// press adds keys, adds one.
    fn level_press<C: Component>(
        &self,
        cx: &mut Cx<'_, C>,
        axis: &TimeAxis,
        keys: &[ValueKey],
        press: PressState,
        adding: bool,
        events: &mut ValueLineEvents,
    ) {
        let label = || Arc::<str>::from(self.name());
        note_opened(press, events);
        // A modified click on a clip uses the Pen's frame and interpolated level. A drag still moves the line.
        let add_key = adding || (matches!(self.owner, LineOwner::Clip(_)) && matches!(press.mods, Mods::CMD | Mods::ALT));
        // A level drag starts as soon as the pointer moves up or down, not only once it has left the distance that
        // still counts as a click: the line stays under the pointer from the start. A press that adds a key is a click.
        let level_held = cx
            .press_slot::<LineDrag>()
            .as_ref()
            .is_some_and(|drag| !drag.over && drag.owner == self.owner && matches!(drag.grab, Grab::Level { .. }) && drag.begun_by(press.phase));
        let starts = match press.phase {
            PressPhase::Held { start, pos, .. } if !add_key && (pos.y - start.origin.y).abs() >= LEVEL_SLOP => Some(start),
            PressPhase::DragStart { start, .. } => Some(start),
            _ => None,
        };
        if let Some(start) = starts.filter(|_| !level_held) {
            let t = axis.tick_at(start.origin.x, self.band.left());
            let position = self.position_at(t).unwrap_or_else(|| self.position_of(start.origin.y));
            let between = self.between(keys, t);
            let grab = Grab::Level { between, position, y: start.origin.y };
            let rest = ValueLineEdit::Level { between, position };
            events.edit = Some(self.begin(cx, start, grab, rest.clone(), rest, label()));
            // The pointer may rest right here: one more pass reports the level it is at.
            cx.response.ctx.request_repaint();
        } else {
            match press.phase {
                // A release within the click distance is still a click for the clip under the line, but one that moved
                // the level with Shift or Cmd/Ctrl held does not toggle the clip in the selection.
                PressPhase::Release { start, click: true, .. } if !add_key || level_held => {
                    events.passed = (!add_key && !(level_held && (press.mods.shift || press.mods.cmd))).then_some((press.mods, start.origin));
                    events.edit = self.follow(cx, press.phase, axis, |grab| matches!(grab, Grab::Level { .. }));
                }
                PressPhase::Release { start, click: true, .. } if start.clicks < 2 => {
                    let at = axis.format.rate.snap_nearest(axis.tick_at(start.origin.x, self.band.left()));
                    // At high zoom a click outside the handle can still snap to its frame.
                    // DeleteKey is only a valid inverse if this edit creates a new key.
                    if keys.binary_search_by_key(&at, |key| key.at).is_ok() {
                        return;
                    }
                    let position = self.position_at(at).unwrap_or_else(|| self.position_of(start.origin.y));
                    let before = ValueLineEdit::DeleteKey { at };
                    events.edit = Some(EditEvent::set(Mixed::Same(before), ValueLineEdit::AddKey { at, position }, label(), None));
                }
                phase => {
                    if let Some(edit) = self.follow(cx, phase, axis, |grab| matches!(grab, Grab::Level { .. })) {
                        events.edit = Some(edit);
                    }
                }
            }
        }
    }

    /// A press on the surface under `Draw` or `Line`: a drag is one stroke gesture whose `Begin` restores to no stroke
    /// and whose `Update`s carry the whole stroke so far; a click with no drag is a one-point stroke, one `Set`. A second
    /// pass in a frame sees no new release, and its still pointer changes no stroke, so it reports nothing new.
    fn stroke<C: Component>(&self, cx: &mut Cx<'_, C>, axis: &TimeAxis, press: PressState, label: Arc<str>) -> Option<EditEvent<ValueLineEdit>> {
        if press.phase.start().is_none_or(|start| start.button != PointerButton::Primary) {
            return None;
        }
        let none = ValueLineEdit::Stroke { points: Vec::new() };
        match press.phase {
            PressPhase::DragStart { start, pos, .. } => {
                let straight = self.tool == ValueTool::Line;
                let (from, to) = (self.point_at(axis, start.origin), self.point_at(axis, pos));
                let points = if straight { vec![from, to] } else { extend_stroke(vec![from], to) };
                Some(self.begin(cx, start, Grab::Stroke { straight }, none, ValueLineEdit::Stroke { points }, label))
            }
            PressPhase::Release { start, click: true, .. } if start.clicks < 2 => {
                let point = self.point_at(axis, start.origin);
                Some(EditEvent::set(Mixed::Same(none), ValueLineEdit::Stroke { points: vec![point] }, label, None))
            }
            phase => self.follow(cx, phase, axis, |grab| matches!(grab, Grab::Stroke { .. })),
        }
    }

    /// A press on the surface under `Select`: a drag sweeps a box from its press origin, and its release reports the
    /// keys whose centres lie in the box as one change (Shift at the start adds them to the selection); a click with no
    /// drag clears the selection, and Shift keeps it. Escape ends the box with no change. The box is the drag's grab
    /// in the press slot, so it ends with the press. A second pass in a frame gets no new release.
    fn sweep<C: Component>(&self, cx: &mut Cx<'_, C>, axis: &TimeAxis, keys: &[ValueKey], press: PressState, events: &mut ValueLineEvents) {
        let mine = |drag: &mut LineDrag| drag.owner == self.owner && matches!(drag.grab, Grab::Sweep { .. });
        if press.phase.start().is_none_or(|start| start.button != PointerButton::Primary) {
            return;
        }
        match press.phase {
            PressPhase::DragStart { start, pos, .. } => {
                let grab = Grab::Sweep { add: press.mods.shift, origin: start.origin, to: pos };
                *cx.press_slot::<LineDrag>() = Some(LineDrag { owner: self.owner, grab, ..LineDrag::default() });
            }
            PressPhase::Drag { pos, .. } => {
                if let Some(LineDrag { grab: Grab::Sweep { to, .. }, .. }) =
                    cx.press_slot::<LineDrag>().as_mut().filter(|drag| drag.owner == self.owner)
                {
                    *to = pos;
                }
            }
            PressPhase::Release { click: true, .. } => {
                if !press.mods.shift && !self.info.selected.is_empty() {
                    events.select = Some(SelectionChange::Clear);
                }
            }
            PressPhase::Release { pos, click: false, .. } => {
                let Some(LineDrag { grab: Grab::Sweep { add, origin, .. }, .. }) = cx.press_slot::<LineDrag>().take_if(mine) else { return };
                let area = Rect::from_two_pos(origin, pos);
                let mut picked: Vec<usize> = keys
                    .iter()
                    .enumerate()
                    .take(KEYS_PER_LINE as usize)
                    .filter(|(_, key)| area.contains(self.key_center(axis, key)))
                    .map(|(n, _)| n)
                    .collect();
                if add {
                    picked.extend(self.info.selected.iter().copied());
                    picked.sort_unstable();
                    picked.dedup();
                }
                events.select = Some(if picked.is_empty() { SelectionChange::Clear } else { SelectionChange::Set(picked) });
            }
            PressPhase::Cancel { .. } => {
                cx.press_slot::<LineDrag>().take_if(mine);
            }
            _ => {}
        }
    }

    /// The times key `n` may move to: a frame after the key before it and a frame before the key after it, so it never
    /// reaches or passes a neighbour; the line's ends where a side has no key.
    fn key_limits(&self, keys: &[ValueKey], n: usize, frame: Tick) -> (Option<Tick>, Option<Tick>) {
        let lo = match n.checked_sub(1).and_then(|before| keys.get(before)) {
            Some(before) => Some(before.at + frame),
            None => self.info.points.first().map(|point| point.0),
        };
        let hi = match keys.get(n + 1) {
            Some(after) => Some(after.at - frame),
            None => self.info.points.last().map(|point| point.0),
        };
        (lo, hi)
    }

    /// Starts a drag of `grab` by `press` from `rest`, having reached `now` at its start: the gesture's `Begin`.
    fn begin<C: Component>(
        &self,
        cx: &mut Cx<'_, C>,
        press: PressStart,
        grab: Grab,
        rest: ValueLineEdit,
        now: ValueLineEdit,
        label: Arc<str>,
    ) -> EditEvent<ValueLineEdit> {
        let id = next_gesture_id(&cx.response.ctx);
        *cx.press_slot::<LineDrag>() = Some(LineDrag { owner: self.owner, grab, id, rest: rest.clone(), now, press, over: false, read: true });
        EditEvent::begin(id, Mixed::Same(rest), label, None)
    }

    /// Lets go of the edit drag the host's press slot holds and returns its cancel, for a host that takes no edits. A
    /// select box reports no edit and stays.
    pub(super) fn end_edit<C: Component>(cx: &mut Cx<'_, C>) -> Option<EditEvent<ValueLineEdit>> {
        let drag = cx.press_slot::<LineDrag>().take_if(|drag| !matches!(drag.grab, Grab::Sweep { .. }))?;
        Some(EditEvent::cancel(drag.id, PressCancel::Disabled.into(), Some(Mixed::Same(drag.rest))))
    }

    /// The drag this line holds, when `mine` says its grab is the pressed part's and `phase` is of the press that
    /// began it, through `phase`: the update of a move, the commit of a release, the cancel of a cancel (Escape
    /// restores the edit the drag began from).
    fn follow<C: Component>(
        &self,
        cx: &mut Cx<'_, C>,
        phase: PressPhase,
        axis: &TimeAxis,
        mine: impl Fn(Grab) -> bool,
    ) -> Option<EditEvent<ValueLineEdit>> {
        let drag =
            cx.press_slot::<LineDrag>().clone().filter(|drag| !drag.over && drag.owner == self.owner && mine(drag.grab) && drag.begun_by(phase))?;
        match phase {
            PressPhase::Drag { pos, .. } | PressPhase::Held { pos, .. } | PressPhase::DragStart { pos, .. } => {
                if let Some(held) = cx.press_slot::<LineDrag>().as_mut() {
                    held.read = true;
                }
                let now = self.edit_at(drag.grab, &drag.now, pos, axis);
                // A drag at rest proposes the edit it already reached: the host is told an edit only when it changes,
                // so a still drag doesn't redraw the host (or ask for another pass) every frame.
                if now == drag.now {
                    return None;
                }
                if let Some(held) = cx.press_slot::<LineDrag>().as_mut() {
                    held.now = now.clone();
                }
                Some(EditEvent::update(drag.id, now))
            }
            PressPhase::Release { pos, click, .. } => {
                *cx.press_slot::<LineDrag>() = None;
                // A level drag short enough to count as a click may have had no pass since it last moved.
                let now = if click { self.edit_at(drag.grab, &drag.now, pos, axis) } else { drag.now };
                Some(EditEvent::commit(drag.id, Mixed::Same(drag.rest), now))
            }
            PressPhase::Cancel { reason, .. } => {
                *cx.press_slot::<LineDrag>() = None;
                Some(EditEvent::cancel(drag.id, reason.into(), Some(Mixed::Same(drag.rest))))
            }
            _ => None,
        }
    }

    /// The edit of a drag of `grab` with the pointer at `pos`, having reached `reached`: a stroke goes on from the
    /// points it holds.
    fn edit_at(&self, grab: Grab, reached: &ValueLineEdit, pos: Pos2, axis: &TimeAxis) -> ValueLineEdit {
        match grab {
            Grab::Level { between, position, y } => {
                let moved = (y - pos.y) / self.band.height();
                ValueLineEdit::Level { between, position: (position + moved).clamp(0.0, 1.0) }
            }
            Grab::Key { index, from, offset, lo, hi, .. } => {
                let at = pos - offset;
                let wanted = axis.format.rate.snap_nearest(axis.tick_at(at.x, self.band.left()));
                let to = match (lo, hi) {
                    (Some(lo), Some(hi)) if lo > hi => from,
                    (lo, hi) => wanted.max(lo.unwrap_or(wanted)).min(hi.unwrap_or(wanted)),
                };
                ValueLineEdit::MoveKey { from, to, position: self.position_of(at.y), index }
            }
            Grab::Bend { segment, position, y } => {
                let moved = (y - pos.y) / self.band.height();
                ValueLineEdit::Bend { segment, position: (position + moved).clamp(0.0, 1.0), travel: pos.y - y }
            }
            Grab::Stroke { straight } => {
                let point = self.point_at(axis, pos);
                let so_far = match reached {
                    ValueLineEdit::Stroke { points } => points.clone(),
                    _ => Vec::new(),
                };
                let points = if straight { so_far.first().copied().into_iter().chain([point]).collect() } else { extend_stroke(so_far, point) };
                ValueLineEdit::Stroke { points }
            }
            // A select box edits nothing: `sweep` follows it, never `follow`.
            Grab::Sweep { .. } => reached.clone(),
        }
    }

    /// Paints the line (the host's trace where it gives one, the heard part over it), its bend handles, its keys with
    /// the selected ones ringed, and a select box under way.
    pub fn paint<C: ContentPainter>(&self, ui: &PaintUi<'_>, axis: &TimeAxis, look: &ValueLineLook, cx: &Cx<'_, C>) {
        if !self.shown(look) {
            return;
        }
        let draw = ui.draw();
        let track = self.spans_band();
        let (line, key_look) = match (track, self.info.ink) {
            (true, crate::LineInk::Accent) => (look.track_accent, &look.track_key),
            (true, crate::LineInk::Text) => (look.track_text, &look.track_text_key),
            (true, _) => (look.track, &look.track_key),
            (false, _) => (look.line, &look.key),
        };
        let pixels_per_point = cx.response.ctx.pixels_per_point();
        let painted = |mut points: Vec<Pos2>| {
            if !track && points.len() >= 16 {
                thin_clip_path(&mut points, pixels_per_point);
            }
            points
        };
        match (self.info.trace, self.info.heard) {
            (Some(trace), Some(heard)) => {
                // The whole trace in the muted line ink, the part the signal reached over it in the line ink.
                let muted = painted(self.placed(axis, trace));
                draw.faded(Opacity::DERIVED, |draw| stroke_path(draw, muted, line, look.shadow));
                stroke_path(&draw, painted(self.placed(axis, heard)), line, look.shadow);
            }
            _ => stroke_path(&draw, painted(self.screen_points(axis)), line, look.shadow),
        }
        // A track's line is named at the end of the lane in view, as its header names the track.
        if track && let Some(name) = self.info.name {
            let layout = draw.layout(&TextRun::new(name).role(TypeRole::Caption).color(line), self.band.width());
            // At the view's end it keeps clear of the floating bar over that edge, as production's name stood inside
            // the lanes beside their bar.
            let view = draw.clip_rect().right();
            let end = if self.band.right() < view { self.band.right() } else { view - look.bar };
            let at = pos2(end - look.pad - layout.size().x, self.band.top() + look.pad);
            // In a shallow lane even a flat trace would strike through the caption. Leave the
            // name on the accessibility node and show it on the track once it fits above centre.
            if at.y + layout.size().y < self.band.center().y && at.x >= self.band.left() {
                draw.galley(at, &layout);
            }
        }
        for (bend, rect) in self.shown_bends(axis, look) {
            let color = cx.resolve_part(self.bend_part(bend.segment), key_look);
            let dot = PaintShape::Circle(rect.center(), look.bend_dot);
            draw.fill(&dot, look.shadow);
            draw.stroke(&dot, StrokeWidth::Medium, color);
        }
        for (n, key) in self.sorted().iter().enumerate().take(KEYS_PER_LINE as usize) {
            let rect = self.key_rect(axis, look, key);
            if !self.key_shown(rect) {
                continue;
            }
            let selected = self.info.selected.contains(&n);
            let color = if selected { look.selection } else { cx.resolve_part(self.key_part(n), key_look) };
            draw.icon(rect, &keyframe_icon(KeyframeInterpolation::Linear).color(color));
            // A ring as well as the colour, so the selection does not rest on colour alone.
            if selected {
                draw.stroke(&PaintShape::Rect(rect, CornerRadius::ZERO), StrokeWidth::Thin, look.selection);
            }
        }
        if let Some(LineDrag { owner, grab: Grab::Sweep { origin, to, .. }, .. }) = cx.recall_press::<LineDrag>()
            && owner == self.owner
        {
            draw.stroke(&PaintShape::Rect(Rect::from_two_pos(origin, to), CornerRadius::ZERO), StrokeWidth::Thin, look.selection);
        }
    }
}

#[cfg(test)]
#[craft_ui::testing::trial]
fn time_ordered_keys_are_borrowed_and_ties_keep_their_order() {
    let a = ValueKey::new(Tick(0), 0.1);
    let b = ValueKey::new(Tick(2), 0.2);
    let c = ValueKey::new(Tick(2), 0.3);
    let ordered = [a, b, c];
    let mixed = [b, a, c];
    let owner = LineOwner::Clip(ClipId(1));
    let line = ValueLine::new(owner, ValueLineInfo::new(&[], &ordered, "line"), Rect::NOTHING);
    assert!(matches!(line.sorted(), Cow::Borrowed(_)));
    let line = ValueLine::new(owner, ValueLineInfo::new(&[], &mixed, "line"), Rect::NOTHING);
    assert_eq!(&*line.sorted(), &ordered);
}

#[cfg(test)]
#[craft_ui::testing::trial]
fn line_access_matches_the_clipped_hit_path() {
    use crate::time::{FrameRate, TICKS_PER_SECOND, TimeView};
    use crate::timecode::TimeFormat;
    let axis = TimeAxis::new(TimeView::new(Tick::ZERO, 10.0), TimeFormat::timecode(FrameRate::FPS_24), Tick(10 * TICKS_PER_SECOND));
    let band = Rect::from_min_max(pos2(20.0, 0.0), pos2(40.0, 20.0));
    let point = |second: i64, value| (Tick(second * TICKS_PER_SECOND), value);
    let samples = [point(-1, 0.0), point(1, 0.5), point(3, 1.0)];
    for start in 0..=samples.len() {
        for end in start..=samples.len() {
            let info = ValueLineInfo::new(&samples[start..end], &[], "line");
            let line = ValueLine::new(LineOwner::Clip(ClipId(1)), info, band);
            let path = line.screen_points(&axis);
            assert_eq!(line.has_screen_points(&axis), !path.is_empty());
            if end - start == 3 {
                assert_eq!(path, [pos2(20.0, 15.0), pos2(30.0, 10.0), pos2(40.0, 5.0)]);
            }
        }
    }
}
