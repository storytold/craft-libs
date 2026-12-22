//! [`ValueLine`]: a 0 to 1 position line over a clip or a track, with keys, run by the [`ClipLane`](super::ClipLane)
//! that hosts it. A host-driven helper with the `parts`, `update` and `paint` shape of the lane's, not a component.

use std::borrow::Cow;
use std::sync::Arc;

use craft_behavior::{
    CursorIcon, EditEvent, GestureId, Granularity, HitLevel, HitPriority, HitShape, Intent, Mixed, PartKey, PartRef, PointerButton, PressPhase, Sense,
};
use craft_keymap::Mods;
use craft_ui::contract::{Access, Component, ContentPainter, Cx, Focus as _, Name, PaintUi, PartsCx, Pointer as _, Remember as _, Role, Styled as _};
use craft_ui::primitives::{PaintShape, StrokeWidth, TextRun};
use craft_ui::runtime::access::{Numeric, part_key};
use craft_ui::runtime::edit::next_gesture_id;
use craft_ui::style::{ScrollBarKind, Stateful, States, StyleColor, StyleCx, TypeRole};
use egui::{Pos2, Rect, Vec2, pos2, vec2};

use super::clips::{LineOwner, context_menu};
use super::keyframes::{KeyframeInterpolation, keyframe_icon};
use super::view::TimeAxis;
use crate::model::{ClipId, TrackId, ValueKey, ValueLineInfo};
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
}

/// What a [`ValueLine`] reports in a pass.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct ValueLineEvents {
    /// The drag, as one gesture.
    pub edit: Option<EditEvent<ValueLineEdit>>,
    /// A key asked for its menu: its time, a rect at the place to open it and the pointer's position.
    pub context: Option<(Tick, Rect, Option<Pos2>)>,
    /// A primary click on the line that the line did not use: its modifiers and its press origin. The
    /// host applies it as a click on what lies under the line at that origin, so the line's rank does not swallow a
    /// click on the clip body.
    pub passed: Option<(craft_keymap::Mods, Pos2)>,
}

/// A band under this share of the control height is too short to edit a level on: the line is not drawn and takes no
/// press.
const MIN_BAND_SHARE: f32 = 0.25;

/// The line: `LINE.at(owner_index(owner))`.
const LINE: PartKey = PartKey::new("valueLine");
/// A track's band while keys are being added: `BAND.at(owner_index(owner))`. A click anywhere in it adds a key at the
/// click's time and height.
const BAND: PartKey = PartKey::new("valueLineBand");
/// A key: `KEY.at(key_index(owner, n))`, `n` its place in time order.
const KEY: PartKey = PartKey::new("valueLineKey");
/// Keys per line that get a part of their own: the key index packs the owner above this many places.
const KEYS_PER_LINE: u64 = 1 << 16;
/// The points a key drag with Shift held goes from its press before Shift picks the one axis the key moves on; until
/// then the key stays where it was.
const AXIS_SLOP: f32 = 4.0;
/// How far a Shift drag must swipe across its axis, further than it went along it, to take the other axis: enough that
/// the wobble of a hand does not turn it.
const TURN_SLOP: f32 = 14.0;

/// The line ranks over the clip body (`Body, 2`) and under clip edges and keys, so an edge or a key at the same point
/// wins the press.
const LINE_PRIORITY: HitPriority = HitPriority::new(HitLevel::Body, 3);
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
    /// A track line's key; hovered or pressed in the accent.
    track_key: Stateful<StyleColor>,
    /// Between a track line's name and the lane's edges.
    pad: f32,
    /// The thickness of the floating bar a scroll area lays over its content's end edge: a track line's name that
    /// stands at the end of the view keeps clear of it.
    bar: f32,
    /// The side of a key's glyph and of its hit area.
    glyph: f32,
    /// The least band height the line is drawn and edited on.
    min_band: f32,
}

impl ValueLineLook {
    /// The look the tokens give: a clip's line and its keys in `text.on_picture` (they lie on the clip's coloured body, as
    /// its name does) over a `surface.canvas` shadow, a hovered key in `accent.indicator`; a track's line, a data mark over
    /// the whole lane, in `data.yellow`.
    pub fn of(cx: &StyleCx<'_>) -> Self {
        let tokens = cx.tokens;
        let rest = cx.color(tokens.color.text.on_picture);
        let hot = cx.color(tokens.color.accent.indicator);
        let track = cx.color(tokens.color.data.yellow);
        ValueLineLook {
            line: rest,
            shadow: cx.color(tokens.color.surface.canvas),
            key: Stateful::new(rest).off(States::new(rest, hot, hot, rest)),
            track,
            track_key: Stateful::new(track).off(States::new(track, hot, hot, track)),
            pad: tokens.space.gap.tight,
            bar: cx.scroll_bar_of(ScrollBarKind::Floating).thickness,
            glyph: tokens.size.icon.sm,
            min_band: cx.control().height * MIN_BAND_SHARE,
        }
    }
}

/// What a press on the line grabbed, worked out when its drag started.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Grab {
    /// The line's level, pressed at `y` where the line stood at `position`.
    Level { between: Option<(Tick, Tick)>, position: f32, y: f32 },
    /// A key, `n` in time order, grabbed `offset` from its centre and kept within `lo..=hi` (a frame short of its
    /// neighbours).
    Key { n: usize, from: Tick, offset: Vec2, lo: Option<Tick>, hi: Option<Tick> },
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
    /// Where the press began.
    origin: Pos2,
    /// The one axis a key drag with Shift held moves its key on, once the pointer has shown which; `None` while Shift
    /// is up, which frees the key again.
    axis: Option<Axis>,
    /// Where the pointer last went on along that axis: a swipe the other way is measured from here.
    turn: Pos2,
}

/// The one axis a key dragged with Shift held moves on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Axis {
    /// In time: the key keeps its value.
    Time,
    /// In value: the key keeps its time.
    Value,
}

impl Axis {
    /// The axis the pointer went further along by `moved` since the press, once it has gone [`AXIS_SLOP`].
    fn of(moved: Vec2) -> Option<Axis> {
        (moved.x.abs().max(moved.y.abs()) >= AXIS_SLOP).then_some(if moved.x.abs() >= moved.y.abs() { Axis::Time } else { Axis::Value })
    }

    /// How far `moved` goes along this axis, and how far across it.
    fn split(self, moved: Vec2) -> (f32, f32) {
        match self {
            Axis::Time => (moved.x.abs(), moved.y.abs()),
            Axis::Value => (moved.y.abs(), moved.x.abs()),
        }
    }

    fn other(self) -> Axis {
        match self {
            Axis::Time => Axis::Value,
            Axis::Value => Axis::Time,
        }
    }
}

impl Default for LineDrag {
    fn default() -> Self {
        let rest = ValueLineEdit::Level { between: None, position: 0.0 };
        LineDrag {
            owner: LineOwner::Track(crate::model::TrackId(0)),
            grab: Grab::Level { between: None, position: 0.0, y: 0.0 },
            id: GestureId::default(),
            rest: rest.clone(),
            now: rest,
            origin: Pos2::ZERO,
            axis: None,
            turn: Pos2::ZERO,
        }
    }
}

/// Key move `now` held as [`ValueLine::shift_axis`] says (`held`): to its time or its value, or to where it was (`rest`).
fn on_axis(now: ValueLineEdit, rest: &ValueLineEdit, held: Option<Option<Axis>>) -> ValueLineEdit {
    match (now, rest, held) {
        (ValueLineEdit::MoveKey { from, to, .. }, ValueLineEdit::MoveKey { position, .. }, Some(Some(Axis::Time))) => {
            ValueLineEdit::MoveKey { from, to, position: *position }
        }
        (ValueLineEdit::MoveKey { from, position, .. }, _, Some(Some(Axis::Value))) => ValueLineEdit::MoveKey { from, to: from, position },
        (ValueLineEdit::MoveKey { .. }, rest, Some(None)) => rest.clone(),
        (now, _, _) => now,
    }
}

/// The index of `owner`'s line part: clips even, tracks odd, so a clip and a track of one number differ.
fn owner_index(owner: LineOwner) -> u64 {
    match owner {
        LineOwner::Clip(clip) => clip.0.wrapping_mul(2),
        LineOwner::Track(track) => track.0.wrapping_mul(2).wrapping_add(1),
    }
}

/// The owner of the value line that the part `key` at `index` belongs to, the line itself or one of its keys; `None` for
/// a part of no value line. A host's probe names with it what a press there edits.
pub fn line_part_owner(key: PartKey, index: u64) -> Option<LineOwner> {
    let line = if key == LINE {
        index
    } else if key == KEY {
        index / KEYS_PER_LINE
    } else {
        return None;
    };
    Some(if line % 2 == 0 { LineOwner::Clip(ClipId(line / 2)) } else { LineOwner::Track(TrackId(line / 2)) })
}

/// The index of key `n` (time order) of `owner`'s line: the owner's index times [`KEYS_PER_LINE`] plus `n`. Clip 7's
/// line is 14, its keys 917504 (`14 << 16`), 917505 and on; track 2's line is 5, its key 1 is 327681.
fn key_index(owner: LineOwner, n: usize) -> u64 {
    owner_index(owner).wrapping_mul(KEYS_PER_LINE).wrapping_add(n as u64)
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

/// One value line: a click with `adding` adds a frame-snapped key, a line drag moves the level, a key drag moves it in
/// time and value, Delete removes the focused key and Escape cancels.
///
/// - The line ranks `Body, 3`: over the clip body, under the clip edges (`Edge`) and the keys (`Handle, 0`).
/// - A secondary click on the line is not the line's: the line takes no context click, so it reaches the clip under
///   it. A secondary click on a key reports [`ValueLineEvents::context`].
/// - A drag is one gesture (`Begin`, `Update`, `Commit`, or `Cancel` with the edit it began from); an added or a
///   deleted key is one `Set` whose `before` is the inverse edit.
/// - A primary click adds a key while `adding` or with just Cmd/Ctrl or Alt/Option on a clip line. Other clicks pass through.
/// - The phases come from the host's press, one per pass; a second pass in a frame gets no new input, so it reports no
///   new press or release, and a drag reports an `Update` only when its edit changes: a resting drag reports nothing.
/// - With Shift held a key drag moves the key in time only or in value only: the axis the pointer goes along from the
///   press, and the other one as soon as it swipes across, the first coordinate going back to where the key was
///   ([`ValueLineInfo::shift_locks_axis`] turns this off for a line).
pub struct ValueLine<'a> {
    owner: LineOwner,
    info: ValueLineInfo<'a>,
    band: Rect,
}

impl<'a> ValueLine<'a> {
    /// The line `info` of `owner`, in `band`. The band spans the lane's width (its left is the time area's left edge,
    /// which [`TimeAxis::x_of`] measures from) and the height the line's 0 to 1 positions span; the line itself runs
    /// from its first point's time to its last's.
    // The signature carries no lane rect, so `band` must be lane-wide for the times to land; a clip's band is the
    // lane's width over the clip's line height.
    pub fn new(owner: LineOwner, info: ValueLineInfo<'a>, band: Rect) -> Self {
        ValueLine { owner, info, band }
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

    fn y_of(&self, position: f32) -> f32 {
        self.band.bottom() - position.clamp(0.0, 1.0) * self.band.height()
    }

    fn position_of(&self, y: f32) -> f32 {
        ((self.band.bottom() - y) / self.band.height()).clamp(0.0, 1.0)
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
        match self.info.points {
            [] => false,
            [(t, _)] => (left..=right).contains(&axis.x_of(*t, left)),
            points => points.windows(2).any(|pair| !(axis.x_of(pair[1].0, left) < left || axis.x_of(pair[0].0, left) > right)),
        }
    }

    /// The line's points on screen, cut to the band's width.
    fn screen_points(&self, axis: &TimeAxis) -> Vec<Pos2> {
        let (left, right) = (self.band.left(), self.band.right());
        let mut placed = self.info.points.iter().map(|&(t, position)| pos2(axis.x_of(t, left), self.y_of(position)));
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

    /// Whether a key's glyph shows in the band.
    fn key_shown(&self, rect: Rect) -> bool {
        rect.center().x >= self.band.left() - rect.width() / 2.0 && rect.center().x <= self.band.right() + rect.width() / 2.0
    }

    fn line_part(&self) -> PartRef {
        LINE.at(owner_index(self.owner))
    }

    /// The band part a click adds a key in: a track's line while keys are being added, as its lane is its own band.
    fn band_part(&self, adding: bool) -> Option<PartRef> {
        (adding && matches!(self.owner, LineOwner::Track(_))).then(|| BAND.at(owner_index(self.owner)))
    }

    fn key_part(&self, n: usize) -> PartRef {
        KEY.at(key_index(self.owner, n))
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

    /// Registers the line's parts: the line and each key.
    pub fn parts<C: Component>(&self, axis: &TimeAxis, look: &ValueLineLook, adding: bool, cx: &mut PartsCx<'_, C>) {
        if !self.shown(look) {
            return;
        }
        if let Some(band) = self.band_part(adding) {
            cx.part(band, self.band)
                .sense(Sense::CLICK)
                .priority(LINE_PRIORITY)
                .cursor(CursorIcon::Crosshair)
                .pointer_only("the host's keyframe commands add a key without the pointer");
        }
        let points = self.screen_points(axis);
        if !points.is_empty() {
            let cursor = if adding { CursorIcon::Crosshair } else { CursorIcon::ResizeVertical };
            // No context click: a secondary click on the line reaches the clip body under it.
            cx.part(self.line_part(), HitShape::polyline(points, false))
                .sense(Sense::CLICK | Sense::DRAG)
                .priority(LINE_PRIORITY)
                .cursor(cursor)
                .pointer_only("the host's level and keyframe commands change the line without the pointer");
        }
        for (n, key) in self.sorted().iter().enumerate().take(KEYS_PER_LINE as usize) {
            let rect = self.key_rect(axis, look, key);
            if !self.key_shown(rect) {
                continue;
            }
            cx.part(self.key_part(n), rect)
                .sense(Sense::CLICK | Sense::DRAG | Sense::CONTEXT_CLICK | Sense::TAKE_FOCUS)
                .priority(KEY_PRIORITY)
                .cursor(CursorIcon::Move)
                .focusable()
                .deletes();
        }
    }

    /// Declares the line's access node, keyed `<key>`, and each key's, keyed `<key>.kf.<n>`.
    pub fn access(&self, access: &mut Access, axis: &TimeAxis, look: &ValueLineLook) {
        if !self.shown(look) {
            return;
        }
        if self.has_screen_points(axis) {
            let node = access.node(self.line_part(), Role::SLIDER);
            node.name = Name::Text(self.name().to_owned());
            let mut values = self.info.points.iter().map(|(_, value)| *value);
            let first = values.next().filter(|value| value.is_finite());
            let level = first.filter(|first| values.all(|value| value == *first));
            node.numeric = Some(level.map_or_else(|| Numeric::empty(0.0..=1.0), |value| Numeric::new(f64::from(value.clamp(0.0, 1.0)), 0.0..=1.0)));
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
            node.full_key(part_key(self.info.key, &format!("kf.{n}")));
        }
    }

    /// Turns the pass's presses on the line into the edit.
    pub fn update<C: Component>(&mut self, axis: &TimeAxis, look: &ValueLineLook, adding: bool, cx: &mut Cx<'_, C>) -> ValueLineEvents {
        let mut events = ValueLineEvents::default();
        if !self.shown(look) {
            return events;
        }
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
            if press.phase.start().is_none_or(|start| start.button != PointerButton::Primary) {
                continue;
            }
            if let PressPhase::DragStart { start, pos, .. } = press.phase {
                let (lo, hi) = self.key_limits(&keys, n, axis.frame());
                let grab = Grab::Key { n, from: key.at, offset: start.origin - self.key_center(axis, key), lo, hi };
                let rest = ValueLineEdit::MoveKey { from: key.at, to: key.at, position: key.position };
                events.edit = Some(self.begin(cx, start.origin, grab, rest, label()));
                // the press's first move past the click distance may already show the axis Shift keeps the key to
                if press.mods.shift
                    && self.info.shift_locks_axis
                    && let Some(slot) = cx.press_slot::<LineDrag>().as_mut()
                {
                    slot.axis = Axis::of(pos - start.origin);
                    slot.turn = pos;
                }
            } else if let Some(edit) =
                self.follow(cx, press.phase, press.mods.shift, axis, |grab| matches!(grab, Grab::Key { n: held, .. } if held == n))
            {
                events.edit = Some(edit);
            }
        }
        if let Some(press) = self.band_part(adding).and_then(|band| cx.part_if_declared(band)).map(|result| result.press)
            && let PressPhase::Release { start, click: true, .. } = press.phase
            && start.button == PointerButton::Primary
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
        {
            // A modified click on a clip uses the Pen's frame and interpolated level. A drag still moves the line.
            let add_key = adding || (matches!(self.owner, LineOwner::Clip(_)) && matches!(press.mods, Mods::CMD | Mods::ALT));
            match press.phase {
                PressPhase::DragStart { start, .. } => {
                    let t = axis.tick_at(start.origin.x, self.band.left());
                    let position = self.position_at(t).unwrap_or_else(|| self.position_of(start.origin.y));
                    let between = self.between(&keys, t);
                    let grab = Grab::Level { between, position, y: start.origin.y };
                    events.edit = Some(self.begin(cx, start.origin, grab, ValueLineEdit::Level { between, position }, label()));
                }
                PressPhase::Release { start, click: true, .. } if !add_key => events.passed = Some((press.mods, start.origin)),
                PressPhase::Release { start, click: true, .. } => {
                    let at = axis.format.rate.snap_nearest(axis.tick_at(start.origin.x, self.band.left()));
                    // At high zoom a click outside the handle can still snap to its frame.
                    // DeleteKey is only a valid inverse if this edit creates a new key.
                    if keys.binary_search_by_key(&at, |key| key.at).is_ok() {
                        return events;
                    }
                    let position = self.position_at(at).unwrap_or_else(|| self.position_of(start.origin.y));
                    let before = ValueLineEdit::DeleteKey { at };
                    events.edit = Some(EditEvent::set(Mixed::Same(before), ValueLineEdit::AddKey { at, position }, label(), None));
                }
                phase => {
                    if let Some(edit) = self.follow(cx, phase, press.mods.shift, axis, |grab| matches!(grab, Grab::Level { .. })) {
                        events.edit = Some(edit);
                    }
                }
            }
        }
        events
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

    /// Starts a drag of `grab` from `rest`, pressed at `origin`: the gesture's `Begin`.
    fn begin<C: Component>(&self, cx: &mut Cx<'_, C>, origin: Pos2, grab: Grab, rest: ValueLineEdit, label: Arc<str>) -> EditEvent<ValueLineEdit> {
        let id = next_gesture_id(&cx.response.ctx);
        *cx.press_slot::<LineDrag>() =
            Some(LineDrag { owner: self.owner, grab, id, rest: rest.clone(), now: rest.clone(), origin, axis: None, turn: origin });
        EditEvent::begin(id, Mixed::Same(rest), label, None)
    }

    /// The drag this line holds, when `mine` says its grab is the pressed part's, through `phase` with Shift held or not
    /// (`shift`): the update of a move, the commit of a release, the cancel of a cancel (Escape restores the edit the drag
    /// began from).
    fn follow<C: Component>(
        &self,
        cx: &mut Cx<'_, C>,
        phase: PressPhase,
        shift: bool,
        axis: &TimeAxis,
        mine: impl Fn(Grab) -> bool,
    ) -> Option<EditEvent<ValueLineEdit>> {
        let drag = cx.press_slot::<LineDrag>().clone().filter(|drag| drag.owner == self.owner && mine(drag.grab))?;
        match phase {
            PressPhase::Drag { pos, .. } => {
                let held = self.shift_axis(&drag, shift, pos);
                if let Some(slot) = cx.press_slot::<LineDrag>().as_mut() {
                    let axis = held.flatten();
                    // the turn is measured from where the drag took the axis, or last went on along it
                    let on = axis.is_some_and(|a| {
                        let (along, across) = a.split(pos - slot.turn);
                        slot.axis != axis || (along >= AXIS_SLOP && along >= across)
                    });
                    if on {
                        slot.turn = pos;
                    }
                    slot.axis = axis;
                }
                let now = on_axis(self.edit_at(drag.grab, pos, axis), &drag.rest, held);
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
            PressPhase::Release { click: false, .. } => {
                *cx.press_slot::<LineDrag>() = None;
                Some(EditEvent::commit(drag.id, Mixed::Same(drag.rest), drag.now))
            }
            PressPhase::Cancel { reason, .. } => {
                *cx.press_slot::<LineDrag>() = None;
                Some(EditEvent::cancel(drag.id, reason.into(), Some(Mixed::Same(drag.rest))))
            }
            _ => None,
        }
    }

    /// What Shift (`shift`) holds a drag to with the pointer at `pos`: `None` frees it (Shift up, a level drag, or a line
    /// whose host keeps Shift for itself); `Some(None)` keeps its key where it was until the pointer shows an axis;
    /// `Some(Some(axis))` that axis: the one the drag is on, or the other once the pointer swipes across it.
    fn shift_axis(&self, drag: &LineDrag, shift: bool, pos: Pos2) -> Option<Option<Axis>> {
        (shift && self.info.shift_locks_axis && matches!(drag.grab, Grab::Key { .. })).then(|| match drag.axis {
            None => Axis::of(pos - drag.origin),
            Some(axis) => {
                let (along, across) = axis.split(pos - drag.turn);
                Some(if across >= TURN_SLOP && across > along { axis.other() } else { axis })
            }
        })
    }

    /// The edit of a drag of `grab` with the pointer at `pos`.
    fn edit_at(&self, grab: Grab, pos: Pos2, axis: &TimeAxis) -> ValueLineEdit {
        match grab {
            Grab::Level { between, position, y } => {
                let moved = (y - pos.y) / self.band.height();
                ValueLineEdit::Level { between, position: (position + moved).clamp(0.0, 1.0) }
            }
            Grab::Key { from, offset, lo, hi, .. } => {
                let at = pos - offset;
                let wanted = axis.format.rate.snap_nearest(axis.tick_at(at.x, self.band.left()));
                let to = match (lo, hi) {
                    (Some(lo), Some(hi)) if lo > hi => from,
                    (lo, hi) => wanted.max(lo.unwrap_or(wanted)).min(hi.unwrap_or(wanted)),
                };
                ValueLineEdit::MoveKey { from, to, position: self.position_of(at.y) }
            }
        }
    }

    /// Paints the line and its keys.
    pub fn paint<C: ContentPainter>(&self, ui: &PaintUi<'_>, axis: &TimeAxis, look: &ValueLineLook, cx: &Cx<'_, C>) {
        if !self.shown(look) {
            return;
        }
        let draw = ui.draw();
        let track = matches!(self.owner, LineOwner::Track(_));
        let (line, key_look) = if track { (look.track, &look.track_key) } else { (look.line, &look.key) };
        let mut points = self.screen_points(axis);
        if !track && points.len() >= 16 {
            thin_clip_path(&mut points, cx.response.ctx.pixels_per_point());
        }
        if points.len() >= 2 {
            let path = PaintShape::Path(points);
            draw.stroke(&path, StrokeWidth::Medium, look.shadow);
            draw.stroke(&path, StrokeWidth::Thin, line);
        }
        // A track's line is named at the end of the lane in view, as its header names the track.
        if track && let Some(name) = self.info.name {
            let layout = draw.layout(&TextRun::new(name).role(TypeRole::Caption).color(line), self.band.width());
            // At the view's end it keeps clear of the floating bar over that edge, as production's name stood inside
            // the lanes beside their bar.
            let view = draw.clip_rect().right();
            let end = if self.band.right() < view { self.band.right() } else { view - look.bar };
            let at = pos2(end - look.pad - layout.size().x, self.band.top() + look.pad);
            draw.galley(at, &layout);
        }
        for (n, key) in self.sorted().iter().enumerate().take(KEYS_PER_LINE as usize) {
            let rect = self.key_rect(axis, look, key);
            if !self.key_shown(rect) {
                continue;
            }
            let color = cx.resolve_part(self.key_part(n), key_look);
            draw.icon(rect, &keyframe_icon(KeyframeInterpolation::Linear).color(color));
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
