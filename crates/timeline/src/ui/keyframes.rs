//! Keyframe lanes, the keyframe navigator and the animation toggle (N1.04).

#[cfg(feature = "suite")]
pub(crate) mod stories;

use std::sync::Arc;

use craft_behavior::{
    EditEvent, GestureId, Granularity, HitLevel, HitPriority, IconId, Intent, MarqueeSelect, Metrics, Mixed, PartKey, PointerButton, PressPhase,
    Selection, SelectionChange, Sense,
};
use craft_ui::buttons::{IconButton, ToggleButton};
use craft_ui::contract::{
    Access, Bind, Common, Component, Cx, EditResponse, Focus as _, Gap, MeasureCx, Name, NoValue, Outcome, PaintUi, PartsCx, Pattern, Pointer as _,
    Props as _, Remember as _, Role, SetPosition, Show as _, ShowContainer as _, clicked,
};
use craft_ui::layout_components::Row;
use craft_ui::primitives::{IconSpec, Mirror, PaintShape, StrokeWidth};
use craft_ui::runtime::edit::next_gesture_id;
use craft_ui::runtime::env::Label;
use craft_ui::runtime::focus::KeyUse;
use craft_ui::style::{ComponentStyle, Ink, StyleColor, StyleCx, grown, held};
use egui::{CornerRadius, Pos2, Rect, Response, Vec2, pos2, vec2};

use super::clips::context_menu;
use super::{TimeAxis, time_axis};
use crate::time::{TICKS_PER_SECOND, Tick, TimeRange};
use crate::timecode::format_time;

/// A keyframe's id, the app's.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct KeyframeId(u64);

impl KeyframeId {
    /// The id `value`.
    pub const fn new(value: u64) -> Self {
        KeyframeId(value)
    }

    /// The id's number.
    pub const fn get(self) -> u64 {
        self.0
    }
}

/// How the segment leaving a keyframe interpolates (Premiere's temporal set; After Effects' Linear, Bezier and Hold
/// are a subset). Also picks the glyph.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum KeyframeInterpolation {
    #[default]
    /// Straight line to the next key.
    Linear,
    /// The value stays until the next key.
    Hold,
    /// A curve shaped by the key's two handles.
    Bezier,
    /// A Bezier whose handles the app sets for a smooth curve through the key.
    AutoBezier,
    /// A Bezier whose handles stay continuous across the key.
    ContinuousBezier,
    /// Eases into the key.
    EaseIn,
    /// Eases out of the key.
    EaseOut,
}

/// How the keyframe controls draw, app-wide. An app sets it once at its root (`RootEnv::values`); the lanes, the
/// navigators and the animation toggles read it from the env.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, craft_ui::runtime::env::EnvValue, craft_ui::contract::MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum KeyframeLook {
    /// A lane's keys as large as their hit area, the navigator's chevrons and its filled diamond in the key ink, and
    /// the animation toggle a clock.
    #[default]
    Standard,
    /// FilmCraft's: small key marks inside their hit area, the navigator's filled triangles and its filled diamond in
    /// the accent, and the animation toggle a stopwatch.
    Video,
}

/// A keyframe on a lane.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct KeyframeMark {
    /// The keyframe's identity.
    pub id: KeyframeId,
    /// The keyframe's time.
    pub time: Tick,
    /// How the segment after the keyframe interpolates.
    pub interpolation: KeyframeInterpolation,
    /// The tail of the key's automation key after `keyframe.`, which the host names (FilmCraft: the key's media
    /// ticks); without one, the key's id.
    pub key: Option<Arc<str>>,
}

impl KeyframeMark {
    /// A keyframe `id` at `time` that interpolates as `interpolation`.
    pub const fn new(id: KeyframeId, time: Tick, interpolation: KeyframeInterpolation) -> Self {
        KeyframeMark { id, time, interpolation, key: None }
    }

    /// Keys the key's part `<lane parts key>.keyframe.<tail>`.
    #[must_use]
    pub fn key(mut self, tail: impl Into<Arc<str>>) -> Self {
        self.key = Some(tail.into());
        self
    }
}

/// The icon that marks a key of `interpolation` on a lane: a diamond for Linear, a square for Hold, a circle for the
/// Bezier kinds, with After Effects' own marks for Auto, Continuous and the eases.
pub(crate) fn keyframe_icon(interpolation: KeyframeInterpolation) -> IconSpec<'static> {
    let name = match interpolation {
        KeyframeInterpolation::Linear => "key_linear_filled",
        KeyframeInterpolation::Hold => "key_hold",
        KeyframeInterpolation::Bezier => "key_bezier",
        KeyframeInterpolation::ContinuousBezier => "key_continuous_bezier",
        KeyframeInterpolation::AutoBezier => "key_auto_bezier",
        KeyframeInterpolation::EaseIn => "key_ease_in",
        KeyframeInterpolation::EaseOut => "key_ease_out",
    };
    IconSpec::svg(IconId::new(name))
}

craft_ui::words! {
    /// The keyframe controls' words, English by default (FilmCraft's).
    #[non_exhaustive]
    pub struct KeyframeWords {
        previous: "keyframes.previous" = "Go to previous keyframe";
        next: "keyframes.next" = "Go to next keyframe";
        add_remove: "keyframes.addRemove" = "Add/Remove Keyframe";
        toggle_animation: "keyframes.toggleAnimation" = "Toggle animation";
        previous_of: template "keyframes.previousOf" = "Go to previous keyframe of {name}";
        next_of: template "keyframes.nextOf" = "Go to next keyframe of {name}";
        add_remove_of: template "keyframes.addRemoveOf" = "Add/Remove Keyframe of {name}";
    }
}

/// The key of one keyframe's part: `KEY.at(id)`.
const KEY: PartKey = PartKey::new("keyframe");

/// The style of a keyframe lane.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct KeyframeLaneStyle {
    /// The least size. The keys stand across the lane's whole rect: padding only makes it larger, and it has no gap.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The focus ring.
    #[style(focus)]
    pub focus: craft_ui::style::FocusLook,
    /// A key.
    pub key: StyleColor,
    /// A selected key.
    pub selected: StyleColor,
    /// A key on a disabled lane.
    pub disabled: StyleColor,
    /// The side of a key's hit area, and the lane's height. Both hold a `mark` an app enlarged.
    pub glyph: f32,
    /// The side of a key's drawn mark, inside its hit area: the hit area's own, or FilmCraft's small grey diamonds
    /// (`KeyframeLook::Video`). In a lane shown in a row, at most as large as the row is high.
    pub mark: f32,
    /// `mark` by the tokens.
    #[style(closed = "it is what `mark` starts from, which tells a mark an adjustment enlarged")]
    own_mark: f32,
    /// How near the playhead or another key a Shift-dragged key snaps, in points.
    pub snap_reach: f32,
    /// The marquee's fill, on a lane shown on its own.
    pub marquee_fill: StyleColor,
    /// The marquee's outline, on a lane shown on its own.
    pub marquee_edge: StyleColor,
}

impl KeyframeLaneStyle {
    /// The side of a key's mark in a lane `room` high.
    fn mark_in(&self, room: f32) -> f32 {
        held(self.mark, self.own_mark, room)
    }

    /// The side of a key's hit area in a lane `room` high.
    fn side_in(&self, room: f32) -> f32 {
        self.glyph.max(grown(self.mark_in(room), self.own_mark))
    }
}

/// A key drag under way: the keys it moves and the press it measures from.
#[derive(Clone, Debug, Default)]
struct Drag {
    group: Vec<KeyframeId>,
    press_x: f32,
    /// The time of the key that was grabbed.
    anchor: Tick,
    id: GestureId,
    /// The delta the drag has reached, as drawn.
    now: Tick,
}

/// A marquee under way.
#[derive(Clone)]
struct Sweep(MarqueeSelect<KeyframeId>);

impl Default for Sweep {
    fn default() -> Self {
        Sweep(MarqueeSelect::begin(Pos2::ZERO, craft_keymap::Mods::NONE, Vec::new()))
    }
}

/// What the lane's paint reads of the pass's presses.
#[derive(Clone, Debug, Default)]
struct Seen {
    group: Vec<KeyframeId>,
    /// The delta the dragged keys are drawn moved by.
    shown: Tick,
    /// The marquee a lane shown on its own draws, clipped to the lane.
    marquee: Option<Rect>,
}

/// The keyframes of one property row on its lane.
///
/// - The selection is the app's [`Selection`] of keys; clicks, the marquee and keys change it and the lane reports each
///   change as a [`SelectionChange`]: a click replaces, Shift+click and Cmd/Ctrl+click toggle the key; a drag on empty
///   lane sweeps a marquee ([`MarqueeSelect`]: Shift adds, Cmd/Ctrl toggles, Alt subtracts). A lane on its own draws
///   the marquee and reports the selection it covers; a lane in a [`KeyGroup`] only reports the marquee
///   ([`KeyframeLaneOutput::marquee`]), which the group's owner resolves over all its lanes and draws.
/// - Dragging a selected key moves every selected key by the same delta, snapped to frames and kept inside
///   the group's bounds; with Shift it snaps to the group's playhead and the other keys within the
///   snap reach. The delta is the lane's value: one gesture from press to release, Esc cancels. The lane draws the
///   selected keys moved by the delta, so the app applies the delta at the commit and keeps passing the keys as they
///   were.
/// - A double-click and a secondary click on a key are reported (After Effects opens the keyframe's dialog and menu,
///   `timeline.rs:4083`, `:4101`).
/// - Keyboard: one Tab stop when it has keys; Left and Right select the previous and next key, Shift+Left/Right nudge
///   the selected keys one frame (a `Set` of the delta), Delete and Backspace report
///   [`KeyframeLaneOutput::delete`].
/// - AccessKit: a list box named by the lane's label, one option per key named by its time as timecode.
#[derive(craft_ui::contract::Component, craft_ui::contract::Props)]
pub struct KeyframeLane<'a> {
    #[common]
    common: Common,
    keys: &'a [KeyframeMark],
    selection: &'a Selection<KeyframeId>,
    /// The playhead time; Shift-dragged keys snap to it. A lane in a [`group`](Self::group) snaps to the group's.
    #[prop]
    playhead: Tick,
    /// Keys stay inside this range while dragged (the clip). A lane in a [`group`](Self::group) keeps to the group's.
    #[prop]
    bounds: Option<TimeRange>,
    /// The group whose selected keys move and snap together.
    #[prop]
    group: Option<&'a KeyGroup<'a>>,
    /// The key the keys' parts compose from, when it is not the lane's own: a property row's keys are
    /// `<row key>.keyframe.<tail>` beside the lane's `<row key>.lane`.
    #[prop(into)]
    parts_key: Option<Arc<str>>,
    report: Report,
}

/// The target whose context menu is open, kept while the menu hung from the component is ([`held_menu`]).
#[derive(Clone, Debug)]
struct HeldMenu<T>(Option<T>);

impl<T> Default for HeldMenu<T> {
    fn default() -> Self {
        HeldMenu(None)
    }
}

/// What the lane reports besides the delta.
#[derive(Clone, Debug, Default)]
struct Report {
    delta: Option<EditEvent<Tick>>,
    select: Option<SelectionChange<KeyframeId>>,
    double_clicked: Option<KeyframeId>,
    context: Option<KeyframeId>,
    delete: bool,
    clicked: Option<KeyframeId>,
    marquee: Option<MarqueeSelect<KeyframeId>>,
    marquee_ended: bool,
    snapped_at: Option<Tick>,
    places: Vec<(KeyframeId, Rect)>,
}

impl<'a> KeyframeLane<'a> {
    /// A lane named `label` for `keys`, with the app's key `selection`.
    pub fn new(label: impl Into<Label>, keys: &'a [KeyframeMark], selection: &'a Selection<KeyframeId>) -> Self {
        KeyframeLane {
            common: Common::new(),
            keys,
            selection,
            playhead: Tick::ZERO,
            bounds: None,
            group: None,
            parts_key: None,
            report: Report::default(),
        }
        .label(label)
        .ltr_axis()
    }

    fn sorted(&self) -> Vec<&'a KeyframeMark> {
        let mut sorted: Vec<&KeyframeMark> = self.keys.iter().collect();
        sorted.sort_by_key(|key| key.time);
        sorted
    }

    /// The delta of a drag that has reached screen `x`: on the frame grid and inside the bounds; with `snapping` on
    /// the playhead or an unmoved key when one is near enough.
    fn delta_at(group: &KeyGroup<'_>, drag: &Drag, x: f32, snapping: bool, axis: &TimeAxis, reach: f32) -> (Tick, Option<Tick>) {
        let (low, high) = group.limits_of(&drag.group);
        let raw = Tick((f64::from(x - drag.press_x) * TICKS_PER_SECOND as f64 / axis.view.points_per_second).round() as i64);
        let requested = axis.format.rate.snap_nearest(drag.anchor + raw) - drag.anchor;
        let mut delta = Tick(requested.0.clamp(low.0, high.0));
        let mut snapped_at = None;
        if snapping {
            let points_per_tick = axis.view.points_per_second / TICKS_PER_SECOND as f64;
            let mut closest = f64::from(reach);
            let keys = group.lanes.iter().flat_map(|(keys, _)| keys.iter());
            let targets: Vec<Tick> = group.playhead.into_iter().chain(keys.clone().filter(|k| !drag.group.contains(&k.id)).map(|k| k.time)).collect();
            for moved in keys.filter(|k| drag.group.contains(&k.id)) {
                for target in &targets {
                    let snap = (*target - moved.time).0;
                    let distance = ((snap - requested.0) as f64 * points_per_tick).abs();
                    if distance <= closest && (low.0..=high.0).contains(&snap) {
                        closest = distance;
                        delta = Tick(snap);
                        snapped_at = Some(*target);
                    }
                }
            }
        }
        (delta, snapped_at)
    }

    fn glyph_rect(time: Tick, axis: &TimeAxis, lane: Rect, glyph: f32) -> Rect {
        Rect::from_center_size(pos2(axis.x_of(time, lane.left()), lane.center().y), vec2(glyph, glyph))
    }
}

impl Component for KeyframeLane<'_> {
    const ROLE: Role = Role::LIST_BOX;
    const OVERLAYS: bool = false;
    const KEYS: KeyUse = KeyUse::CANVAS.with_deletes().with_chrome_key(false);
    const SINGLE_VALUE: bool = true;
    type Style = KeyframeLaneStyle;
    type Output = KeyframeLaneOutput;

    fn style(cx: &StyleCx<'_>, _: KeyframeLaneStyleKey) -> KeyframeLaneStyle {
        let tokens = cx.tokens;
        let mark = if cx.env::<KeyframeLook>() == KeyframeLook::Video { tokens.size.icon.sm } else { tokens.size.icon.md };
        KeyframeLaneStyle {
            metrics: Metrics::new(),
            focus: cx.focus_look(),
            key: cx.color(tokens.color.text.muted),
            selected: cx.color(tokens.color.accent.text),
            disabled: cx.color(tokens.color.text.disabled),
            glyph: tokens.size.icon.md,
            mark,
            own_mark: mark,
            snap_reach: tokens.size.hit.target,
            marquee_fill: cx.color(tokens.color.accent.soft),
            marquee_edge: cx.color(tokens.color.accent.border),
        }
    }

    fn sense(&self) -> Sense {
        let press = Sense::CLICK | Sense::DRAG | Sense::CONTEXT_CLICK;
        if self.keys.is_empty() { press } else { press | Sense::FOCUS | Sense::TAKE_FOCUS }
    }

    fn fills(&self) -> Option<craft_behavior::Axis> {
        Some(craft_behavior::Axis::X)
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::new(0.0, cx.style.side_in(f32::INFINITY))
    }

    /// The keys, above the lane's own press: a drag that starts on a key moves it.
    fn parts(&mut self, rect: Rect, cx: &mut PartsCx<'_, Self>) {
        let Some(axis) = time_axis(&cx.env) else { return };
        let glyph = cx.style.side_in(rect.height());
        let keys = self.sorted();
        for key in keys {
            let at = Self::glyph_rect(key.time, &axis, rect, glyph);
            if !rect.expand(glyph / 2.0).intersects(at) {
                continue;
            }
            let part = cx
                .part(KEY.at(key.id.get()), at)
                .sense(Sense::CLICK | Sense::DRAG | Sense::CONTEXT_CLICK | Sense::TAKE_FOCUS)
                .priority(HitPriority::new(HitLevel::Handle, 0))
                .pointer_only("the lane's arrow keys select and move the keys");
            if self.selection.contains(&key.id) {
                part.selected();
            }
        }
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        let Some(axis) = time_axis(&cx.env) else { return };
        let lane = cx.rect;
        let (glyph, reach) = (cx.style.side_in(lane.height()), cx.style.snap_reach);
        let sorted = self.sorted();
        let mut out = Report::default();
        let mut seen = Seen::default();
        let selection = self.selection;
        let mut own_group = KeyGroup::new(selection, self.playhead);
        own_group.lane(self.keys, self.bounds);
        let group = self.group.unwrap_or(&own_group);

        for key in &sorted {
            let part = KEY.at(key.id.get());
            let Some(result) = cx.part_if_declared(part) else { continue };
            let press = result.press;
            if cx.part_double_pressed(part) {
                out.double_clicked = Some(key.id);
            }
            if context_menu(cx, part).is_some() {
                out.context = Some(key.id);
            }
            let Some(start) = press.phase.start().filter(|start| start.button == PointerButton::Primary) else { continue };
            let additive = press.mods.shift || press.mods.cmd;
            match press.phase {
                PressPhase::DragStart { .. } => {
                    let mut group = selection.items.clone();
                    if !selection.contains(&key.id) {
                        if additive {
                            group.push(key.id);
                            out.select = Some(SelectionChange::Toggle(key.id));
                        } else {
                            group = vec![key.id];
                            out.select = Some(SelectionChange::Set(vec![key.id]));
                        }
                    }
                    let id = next_gesture_id(&cx.response.ctx);
                    *cx.press_slot::<Drag>() = Some(Drag { group, press_x: start.origin.x, anchor: key.time, id, now: Tick::ZERO });
                    out.delta = Some(EditEvent::begin(id, Mixed::Same(Tick::ZERO), Arc::from(cx.resolved.label.to_owned()), None));
                }
                PressPhase::Drag { pos, .. } => {
                    if let Some(drag) = cx.press_slot::<Drag>().clone() {
                        let (now, snapped_at) = Self::delta_at(group, &drag, pos.x, press.mods.shift, &axis, reach);
                        out.snapped_at = snapped_at;
                        if let Some(held) = cx.press_slot::<Drag>().as_mut() {
                            held.now = now;
                        }
                        out.delta = Some(EditEvent::update(drag.id, now));
                    }
                }
                PressPhase::Release { click: false, .. } => {
                    if let Some(drag) = cx.press_slot::<Drag>().take() {
                        out.delta = Some(EditEvent::commit(drag.id, Mixed::Same(Tick::ZERO), drag.now));
                    }
                }
                PressPhase::Cancel { reason, .. } => {
                    if let Some(drag) = cx.press_slot::<Drag>().take() {
                        out.delta = Some(EditEvent::cancel(drag.id, reason.into(), Some(Mixed::Same(Tick::ZERO))));
                    }
                }
                PressPhase::Release { click: true, .. } => {
                    out.clicked = Some(key.id);
                    out.select = Some(if additive { SelectionChange::Toggle(key.id) } else { SelectionChange::Set(vec![key.id]) });
                }
                _ => {}
            }
        }
        if let Some(drag) = cx.press_slot::<Drag>().clone() {
            seen.group = drag.group;
            seen.shown = drag.now;
        }

        // The marquee and clicks on the empty lane.
        let press = cx.press();
        let mods = press.mods;
        match press.phase {
            PressPhase::DragStart { start, pos, .. } if start.button == PointerButton::Primary => {
                let mut marquee = MarqueeSelect::begin(start.origin, mods, selection.items.clone());
                marquee.update(pos);
                *cx.press_slot::<Sweep>() = Some(Sweep(marquee));
            }
            PressPhase::Drag { start, pos, .. } if start.button == PointerButton::Primary => {
                if let Some(sweep) = cx.press_slot::<Sweep>().as_mut() {
                    sweep.0.update(pos);
                }
            }
            PressPhase::Cancel { .. } => {
                if let Some(Sweep(marquee)) = cx.press_slot::<Sweep>().take() {
                    out.select = restore(marquee.cancel(), selection);
                }
            }
            PressPhase::Release { click: false, .. } => {
                if let Some(Sweep(marquee)) = cx.press_slot::<Sweep>().take() {
                    out.marquee = Some(marquee);
                    out.marquee_ended = true;
                }
            }
            // A sweep the lane holds with no press of its own ended while the lane was not shown, its release or cancel
            // heard by nothing: it ends here unseen, and the selection keeps what the sweep last gave it.
            PressPhase::Idle | PressPhase::Hover => {
                cx.press_slot::<Sweep>().take();
            }
            PressPhase::Release { click: true, start, .. }
                if start.button == PointerButton::Primary && out.select.is_none() && !(mods.shift || mods.cmd) && !selection.items.is_empty() =>
            {
                out.select = Some(SelectionChange::Clear);
            }
            _ => {}
        }
        if let Some(Sweep(marquee)) = cx.press_slot::<Sweep>().clone() {
            out.marquee = Some(marquee);
        }
        for key in &sorted {
            let delta = if seen.group.contains(&key.id) {
                seen.shown
            } else if selection.contains(&key.id) {
                group.shown
            } else {
                Tick::ZERO
            };
            let rect = Self::glyph_rect(key.time + delta, &axis, lane, glyph);
            if lane.expand(glyph / 2.0).intersects(rect) {
                out.places.push((key.id, rect));
            }
        }
        // A lane on its own resolves and draws its marquee itself; a group's owner does both over all its lanes.
        if self.group.is_none()
            && let Some(marquee) = &out.marquee
        {
            let items = sorted.iter().map(|key| (key.id, Self::glyph_rect(key.time, &axis, lane, glyph)));
            if out.select.is_none() {
                out.select = restore(marquee.selection(items), selection);
            }
            if !out.marquee_ended {
                seen.marquee = Some(marquee.rect().intersect(lane));
            }
        }
        *cx.memory::<Seen>() = seen;

        // The keyboard.
        if cx.is_focused() && !sorted.is_empty() {
            self.run_keys(cx, &axis, &sorted, group, &mut out);
        }
        self.report = out;
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let Some(axis) = time_axis(&cx.env) else { return };
        let (style, lane) = (cx.style, cx.rect);
        let (glyph, mark) = (style.side_in(lane.height()), style.mark_in(lane.height()));
        let seen = cx.recall::<Seen>();
        let enabled = cx.resolved.enabled;
        let draw = ui.draw();
        for key in self.sorted() {
            let on = self.selection.contains(&key.id);
            let delta = if seen.group.contains(&key.id) {
                seen.shown
            } else if on {
                self.group.map_or(Tick::ZERO, |group| group.shown)
            } else {
                Tick::ZERO
            };
            let at = Self::glyph_rect(key.time + delta, &axis, lane, glyph);
            if !lane.expand(glyph / 2.0).intersects(at) {
                continue;
            }
            let color = match (enabled, on) {
                (false, _) => style.disabled,
                (true, true) => style.selected,
                (true, false) => style.key,
            };
            draw.icon(Rect::from_center_size(at.center(), vec2(mark, mark)), &keyframe_icon(key.interpolation).color(color));
        }
        if let Some(area) = seen.marquee {
            let shape = PaintShape::Rect(area, CornerRadius::ZERO);
            draw.fill(&shape, style.marquee_fill);
            draw.stroke(&shape, StrokeWidth::Hairline, style.marquee_edge);
        }
    }

    /// A list box, one option per key named by its time.
    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        let Some(axis) = time_axis(&cx.env) else { return };
        let sorted = self.sorted();
        for (at, key) in sorted.iter().enumerate() {
            let node = access.node(KEY.at(key.id.get()), Role::LIST_BOX_OPTION);
            node.name = Name::Text(format_time(key.time, &axis.format));
            node.position = Some(SetPosition::new(at).of(sorted.len()));
            let tail = key.key.as_deref().map_or_else(|| format!("keyframe.{}", key.id.get()), |tail| format!("keyframe.{tail}"));
            match &self.parts_key {
                Some(owner) => node.full_key(craft_ui::runtime::access::part_key(owner, &tail)),
                None => node.automation_key(&tail),
            };
        }
    }

    fn finish(mut self, mut cx: Cx<'_, Self>) -> KeyframeLaneOutput {
        let context = self.report.context;
        let context_held = held_menu(&mut cx, context);
        let Report { delta, select, double_clicked, delete, clicked, marquee, marquee_ended, snapped_at, places, .. } =
            std::mem::take(&mut self.report);
        KeyframeLaneOutput {
            response: cx.response.clone(),
            delta,
            select,
            double_clicked,
            context,
            context_held,
            delete,
            clicked,
            marquee,
            marquee_ended,
            snapped_at,
            places,
        }
    }
}

/// The target whose menu is open (a key, a marker, a lane's context target): this pass's request `context`, else the
/// last one while a menu hung from the component's response stays open. The menu a request asks for opens after the
/// component shows, so the request's own pass counts as open. One held target per component and target type.
pub(super) fn held_menu<C: Component, T: Clone + Send + Sync + 'static>(cx: &mut Cx<'_, C>, context: Option<T>) -> Option<T> {
    let open = craft_ui::contract::overlay::opened_from(&cx.response.ctx, cx.response.id);
    let menu = &mut cx.memory::<HeldMenu<T>>().0;
    if context.is_some() {
        *menu = context;
    } else if !open {
        *menu = None;
    }
    menu.clone()
}

/// The selection change `base` makes against `current`: the selection a cancelled marquee restores.
fn restore(base: Vec<KeyframeId>, current: &Selection<KeyframeId>) -> Option<SelectionChange<KeyframeId>> {
    if base == current.items {
        None
    } else if base.is_empty() {
        Some(SelectionChange::Clear)
    } else {
        Some(SelectionChange::Set(base))
    }
}

impl KeyframeLane<'_> {
    /// Left and Right select the previous and next key, Shift+Left and Right nudge the selected keys a frame, Delete
    /// asks to delete them.
    fn run_keys(&self, cx: &mut Cx<'_, Self>, axis: &TimeAxis, sorted: &[&KeyframeMark], group: &KeyGroup<'_>, out: &mut Report) {
        if let Some((direction, mods)) = cx.intents().take_nudge()
            && direction.x != 0.0
        {
            let toward = if direction.x < 0.0 { -1 } else { 1 };
            if mods.shift {
                let selected: Vec<KeyframeId> = sorted.iter().filter(|key| self.selection.contains(&key.id)).map(|key| key.id).collect();
                let (low, high) = group.limits();
                let step = Tick(axis.frame().0 * toward);
                if !selected.is_empty() && (low.0..=high.0).contains(&step.0) {
                    out.delta = Some(EditEvent::set(Mixed::Same(Tick::ZERO), step, Arc::from(cx.resolved.label.to_owned()), None));
                }
            } else {
                let last = sorted.len() - 1;
                let lead = self.selection.lead.and_then(|lead| sorted.iter().position(|key| key.id == lead));
                let at = if toward > 0 { lead.map_or(0, |at| (at + 1).min(last)) } else { lead.map_or(last, |at| at.saturating_sub(1)) };
                out.select = Some(SelectionChange::Set(vec![sorted[at].id]));
            }
        }
        let forward = cx.intents().take_exact(&Intent::delete(true, Granularity::Unit));
        let backward = cx.intents().take_exact(&Intent::delete(false, Granularity::Unit));
        out.delete = (forward || backward) && !self.selection.items.is_empty();
    }
}

/// What a keyframe lane did this pass.
#[derive(Debug)]
#[non_exhaustive]
pub struct KeyframeLaneOutput {
    /// The lane's response.
    pub response: Response,
    /// The delta the dragged keys move by (the selected keys, all by the same delta): one gesture from the drag's
    /// start to its release, or a `Set` of one frame from the keyboard.
    pub delta: Option<EditEvent<Tick>>,
    /// A click, marquee or key changed the selection.
    pub select: Option<SelectionChange<KeyframeId>>,
    /// The key that was double-clicked.
    pub double_clicked: Option<KeyframeId>,
    /// The key that asked for its menu; the app opens it.
    pub context: Option<KeyframeId>,
    /// The key whose menu is open: [`context`](Self::context) in the pass it asks, then every pass while a menu hung
    /// from [`response`](Self::response) (`Menu::context`) stays open; `None` once it closes.
    pub context_held: Option<KeyframeId>,
    /// Delete or Backspace was pressed with keys selected.
    pub delete: bool,
    /// A press and release on a key without a drag sets it; a drag never does.
    pub clicked: Option<KeyframeId>,
    /// The marquee a drag on the lane sweeps, for a [`KeyGroup`]'s owner to resolve and draw; a lane on its own has
    /// already drawn it and reported its selection in `select`.
    pub marquee: Option<MarqueeSelect<KeyframeId>>,
    /// The marquee ended in this pass.
    pub marquee_ended: bool,
    /// Where a key drag snapped this pass.
    pub snapped_at: Option<Tick>,
    /// The key positions the lane drew this pass, for the owner to pass to `KeyGroup::resolve`.
    pub places: Vec<(KeyframeId, Rect)>,
}

/// The keys of every lane in one view: one drag group, one clamp, one set of snap targets and one delta.
#[non_exhaustive]
pub struct KeyGroup<'a> {
    selection: &'a Selection<KeyframeId>,
    playhead: Option<Tick>,
    lanes: Vec<(&'a [KeyframeMark], Option<TimeRange>)>,
    shown: Tick,
}

impl<'a> KeyGroup<'a> {
    /// A group over the keys selected in `selection`; Shift-drags snap to `playhead`.
    pub fn new(selection: &'a Selection<KeyframeId>, playhead: Tick) -> Self {
        Self { selection, playhead: Some(playhead), lanes: Vec::new(), shown: Tick::ZERO }
    }

    /// Adds one lane's keys and the range they may be dragged in; a disabled row is not added.
    pub fn lane(&mut self, keys: &'a [KeyframeMark], bounds: Option<TimeRange>) {
        self.lanes.push((keys, bounds));
    }

    /// The delta every lane draws its selected keys moved by; the pressed lane draws its own press-slot delta.
    #[must_use]
    pub fn shown(mut self, delta: Tick) -> Self {
        self.shown = delta;
        self
    }

    /// The range of deltas that keeps every selected key inside its lane's bounds.
    pub fn limits(&self) -> (Tick, Tick) {
        self.limits_of(&self.selection.items)
    }

    fn limits_of(&self, ids: &[KeyframeId]) -> (Tick, Tick) {
        let (mut low, mut high) = (i64::MIN, i64::MAX);
        for (keys, bounds) in &self.lanes {
            if let Some(bounds) = bounds {
                for key in keys.iter().filter(|key| ids.contains(&key.id)) {
                    low = low.max((bounds.start - key.time).0);
                    high = high.min((bounds.end() - key.time).0);
                }
            }
        }
        if low > high { (Tick::ZERO, Tick::ZERO) } else { (Tick(low), Tick(high)) }
    }

    /// The selection `marquee` gives over every lane's key glyphs `places`.
    pub fn resolve(
        &self,
        marquee: &MarqueeSelect<KeyframeId>,
        places: impl IntoIterator<Item = (KeyframeId, Rect)>,
    ) -> Option<SelectionChange<KeyframeId>> {
        restore(marquee.selection(places), self.selection)
    }
}

impl Outcome for KeyframeLaneOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }

    #[cfg(feature = "screen-testing")]
    fn story_facts(&self) -> craft_ui::testing::StoryOutput {
        craft_ui::testing::StoryOutput {
            id: Some(self.response.id),
            clicked: clicked(&self.response),
            edits: self.delta.iter().filter_map(craft_ui::testing::EditKind::of).collect(),
            ..craft_ui::testing::StoryOutput::default()
        }
    }
}

/// Premiere's keyframe navigator at a property row: a previous-key button, a diamond that adds a key at the playhead
/// or removes the one there, and a next-key button (chevrons, or filled triangles under `KeyframeLook::Video`). A button without a key that way is
/// disabled; the diamond is filled when a key is at the playhead, else an outline. Three Tab stops, Space or Enter presses.
#[derive(Pattern)]
pub struct KeyframeNavigator {
    label: Label,
    animated: bool,
    has_previous: bool,
    has_next: bool,
    at_key: bool,
    key: Option<Arc<str>>,
}

impl KeyframeNavigator {
    /// A navigator named `label`. `has_previous` / `has_next`: a key before / after the playhead; `at_key`: one at it.
    pub fn new(label: impl Into<Label>, has_previous: bool, has_next: bool, at_key: bool) -> Self {
        KeyframeNavigator { label: label.into(), animated: true, has_previous, has_next, at_key, key: None }
    }

    /// Without animation only the diamond shows (it turns animation on).
    pub fn animated(mut self, on: bool) -> Self {
        self.animated = on;
        self
    }

    /// Names the navigator's previous, toggle and next controls for automation.
    pub fn automation_key(mut self, key: impl Into<Arc<str>>) -> Self {
        self.key = Some(key.into());
        self
    }

    /// Shows the navigator and reports the button pressed.
    // filmcraft: crates/ui-egui/src/panels/effect_controls.rs:487 `keyframe_nav`.
    pub fn show(self, ui: &mut egui::Ui) -> KeyframeNavigatorOutput {
        let KeyframeNavigator { label, animated, has_previous, has_next, at_key, key } = self;
        let env = craft_ui::runtime::env::Env::of(ui);
        let words = env.words::<KeyframeWords>();
        let video = env.get::<KeyframeLook>() == KeyframeLook::Video;
        // Each button names the property it steps, so the navigators of a panel's rows are told apart; the tooltip
        // keeps the plain word.
        let context = env.view().resolve(&label).as_str().to_owned();
        let named = |template: &craft_ui::runtime::env::WordTemplate, plain: &Label| {
            if context.is_empty() { plain.as_str().to_owned() } else { template.fill(&[("name", &context)]) }
        };
        let mut out = KeyframeNavigatorOutput::default();
        let shown = Row::new().label(label.clone()).gap(Gap::Tight).show(ui, |ui, _| {
            if animated {
                // The time axis is never mirrored, so the arrows keep their directions.
                let previous = IconSpec::svg(IconId::new(if video { "key_previous" } else { "chevron_left" })).mirror(Mirror::Never);
                let mut button =
                    IconButton::new(previous).label(named(&words.previous_of, &words.previous)).tooltip(words.previous.clone()).enabled(has_previous);
                if let Some(key) = &key {
                    button = button.automation_key(craft_ui::runtime::access::part_key(key, "prevKeyframe"));
                }
                let step = button.show(ui);
                out.previous = clicked(&step);
            }
            // A key at the playhead reads as the accent readout the values read in; else the outline.
            // In the video look; the standard look keeps it in the key ink.
            let diamond = match (at_key, video) {
                (true, true) => IconSpec::svg(IconId::new("key_linear_filled")).ink(Ink::Accent),
                (true, false) => IconSpec::svg(IconId::new("key_linear_filled")),
                (false, _) => IconSpec::svg(IconId::new("diamond")),
            };
            let mut button = IconButton::new(diamond).label(named(&words.add_remove_of, &words.add_remove)).tooltip(words.add_remove.clone());
            if let Some(key) = &key {
                button = button.automation_key(craft_ui::runtime::access::part_key(key, "addKeyframe"));
            }
            out.toggle = clicked(&button.show(ui));
            if animated {
                let next = IconSpec::svg(IconId::new(if video { "key_next" } else { "chevron_right" })).mirror(Mirror::Never);
                let mut button = IconButton::new(next).label(named(&words.next_of, &words.next)).tooltip(words.next.clone()).enabled(has_next);
                if let Some(key) = &key {
                    button = button.automation_key(craft_ui::runtime::access::part_key(key, "nextKeyframe"));
                }
                out.next = clicked(&button.show(ui));
            }
        });
        out.response = Some(shown.output);
        out
    }
}

/// Which navigator button was pressed.
#[derive(Debug, Default)]
#[must_use]
#[non_exhaustive]
pub struct KeyframeNavigatorOutput {
    /// The previous-key button was pressed.
    pub previous: bool,
    /// The next-key button was pressed.
    pub next: bool,
    /// The diamond: add a key at the playhead, or remove the one there.
    pub toggle: bool,
    /// The navigator's response.
    pub response: Option<Response>,
}

/// The stopwatch that turns a property's animation on and off (Premiere's Toggle animation, After Effects' Time-Vary
/// Stopwatch). A toggle button: one Tab stop, Space toggles; reports the new state as a `Set`.
#[derive(Pattern)]
pub struct AnimationToggle<'a> {
    label: Option<Label>,
    on: Bind<'a, bool>,
    key: Option<std::sync::Arc<str>>,
}

impl<'a> AnimationToggle<'a> {
    /// A toggle for `on`, the property's animation state, named by the keyframe words unless `label` names it.
    pub fn new(on: Bind<'a, bool>) -> Self {
        AnimationToggle { label: None, on, key: None }
    }

    /// The toggle's accessible name.
    pub fn label(mut self, label: impl Into<Label>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// Names the toggle for automation.
    pub fn automation_key(mut self, key: impl Into<std::sync::Arc<str>>) -> Self {
        self.key = Some(key.into());
        self
    }

    /// Shows the toggle; the response carries the new state when it changed.
    // effectcraft: crates/ui-egui/src/panels/timeline.rs:3922 `prop_stopwatch`.
    pub fn show(self, ui: &mut egui::Ui) -> EditResponse<bool> {
        let AnimationToggle { label, on, key } = self;
        let label = label.unwrap_or_else(|| craft_ui::runtime::env::Env::of(ui).words::<KeyframeWords>().toggle_animation.clone());
        let video = craft_ui::runtime::env::Env::of(ui).get::<KeyframeLook>() == KeyframeLook::Video;
        let icon = if video { "stopwatch" } else { "clock" };
        let mut toggle = ToggleButton::new(label, on).icon(IconSpec::svg(IconId::new(icon))).icon_only();
        if let Some(key) = key {
            toggle = toggle.automation_key(key);
        }
        toggle.show(ui).edit
    }
}
