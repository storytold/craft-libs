//! [`SliceOverlay`]: the slices of a canvas, a canvas control (20.6). Every slice is painted; with
//! [`pick`](SliceOverlay::pick) each pickable slice is a focusable part in the canvas's arena and each selected user
//! slice has eight handle parts, so a press on a slice stays with the overlay and one elsewhere reaches the tool.

use super::{EdgeSnap, Run, SliceEvent, SliceItem, SliceOrigin, SliceRules, SliceToolWords, handle_point, snapped_handle, snapped_move, whole};
use crate::geometry::slice::{HANDLES, resized_rect, resized_rect_keep_ratio};
use craft_behavior::geometry::SnapKinds;
use craft_behavior::geometry::geom::clip_segment;
use craft_behavior::kurbo::{Point, Rect as DocRect, Vec2 as DocVec};
use craft_behavior::{
    Axis, CancelReason, CursorIcon, GestureId, Granularity, HitLevel, HitPriority, HitShape, Intent, Metrics, NavShape, PartKey, PartRef,
    PointerButton, PressPhase, Roving, Sense, resize_cursor,
};
use craft_keymap::Mods;
use craft_theme::{Opacity, Srgba, TypeRole};
use craft_ui::canvas::{CanvasSpace, NUDGE, NUDGE_FAR, Snap, canvas_snap, canvas_space};
use craft_ui::contract::{
    Access, Common, Component, Cx, Focus as _, MeasureCx, Name, NoValue, Outcome, PaintUi, PartsCx, Pointer as _, Props as _, Remember as _, Role,
    Styled as _, WordSetCx as _,
};
use craft_ui::primitives::{Dashes, Draw, HandleShape, PaintShape, StrokeWidth, TextRun, dashed};
use craft_ui::runtime::env::Label;
use craft_ui::runtime::focus::KeyUse;
use craft_ui::style::{ComponentStyle, DataColor, Flags, HandleLook, StyleColor, StyleCx};
use egui::{Color32, CornerRadius, Pos2, Rect, Response, Vec2};

/// The part of one slice: `SLICE.at(number)`.
const SLICE: PartKey = PartKey::new("slice");

/// The parts of the handles of a selected user slice, one key per handle of [`HANDLES`] in its order: handle `i` of
/// slice `number` is `HANDLE_PARTS[i].at(number)`. The slice's number is in the part, so a handle held while the app
/// changes which selected slice is the `selected_slice` stays the same part and its drag still ends; and the number
/// is the part's whole index, so no slice number shares a part with another.
const HANDLE_PARTS: [PartKey; 8] = [
    PartKey::new("handle.0"),
    PartKey::new("handle.1"),
    PartKey::new("handle.2"),
    PartKey::new("handle.3"),
    PartKey::new("handle.4"),
    PartKey::new("handle.5"),
    PartKey::new("handle.6"),
    PartKey::new("handle.7"),
];

/// A layer slice's mark after its number, as a share of the number's height.
const LAYER_MARK: f32 = 0.45;

/// A badge icon's side, as a share of the number's height.
const ICON_SIDE: f32 = 0.7;

/// The space before a badge icon, as a share of the number's height.
const ICON_GAP: f32 = 0.3;

/// The image icon in `room`: a frame around a hill and a dot above its slope.
fn image_icon(draw: &Draw<'_>, room: Rect, color: StyleColor) {
    let frame = Rect::from_center_size(room.center(), Vec2::new(room.width(), room.height() * 0.8));
    draw.stroke(&PaintShape::Rect(frame, CornerRadius::ZERO), StrokeWidth::Hairline, color);
    let at = |x: f32, y: f32| frame.min + Vec2::new(frame.width() * x, frame.height() * y);
    draw.fill(&PaintShape::Polygon(vec![at(0.15, 0.85), at(0.45, 0.35), at(0.85, 0.85)]), color);
    draw.fill(&PaintShape::Circle(at(0.72, 0.3), room.width() * 0.09), color);
}

/// The link icon in `room`: two rounded links, one caught in the other.
fn link_icon(draw: &Draw<'_>, room: Rect, color: StyleColor) {
    let size = Vec2::new(room.width() * 0.62, room.height() * 0.44);
    let radius = CornerRadius::same((size.y / 2.0) as u8);
    for x in [room.left(), room.right() - size.x] {
        let link = Rect::from_min_size(Pos2::new(x, room.center().y - size.y / 2.0), size);
        draw.stroke(&PaintShape::Rect(link, radius), StrokeWidth::Hairline, color);
    }
}

/// Dash only the visible part of each edge. Keep axis-aligned dots on fixed screen pixels,
/// and preserve the perimeter phase on rotated outlines when they are partly clipped.
fn dotted_outline(draw: &Draw<'_>, quad: &[Pos2], clip: Rect, pixels_per_point: f32, color: DataColor) {
    if !clip.is_positive() {
        return;
    }
    let pixels_per_point = if pixels_per_point.is_finite() && pixels_per_point > 0.0 { pixels_per_point } else { 1.0 };
    let pixel = pixels_per_point.recip();
    let clip = clip.expand(pixel);
    let point = |p: Pos2| Point::new(f64::from(p.x), f64::from(p.y));
    let clip = DocRect::from_points(point(clip.min), point(clip.max));
    let screen = |p: Point| Pos2::new(p.x as f32, p.y as f32);
    let period = f64::from(pixel) * 2.0;
    let ppp = f64::from(pixels_per_point);
    let edges = || quad.iter().copied().zip(quad.iter().copied().cycle().skip(1));
    let axis_aligned = edges().all(|(a, b)| a.x == b.x || a.y == b.y);
    let mut traversed = 0.0;
    for (a, b) in edges() {
        let (a, b) = (point(a), point(b));
        let level = a.y == b.y;
        let along = |p: Point| if level { p.x } else { p.y };
        let at = |p| (along(p) * ppp).round() as i64;
        if let Some((start, end)) = clip_segment(a, b, clip) {
            if a.x == b.x || level {
                // An antialiased one-pixel line segment can vanish at its ends. Solid quads
                // placed on device-pixel boundaries keep both the color and the gap exact.
                let across = if level { a.y } else { a.x };
                let across = (across * ppp).floor() as f32 * pixel;
                let (start, end) = (at(start), at(end));
                let (lo, hi) = (start.min(end), start.max(end));
                let reversed = if along(a) > along(b) { 1 } else { 0 };
                let phase = if axis_aligned {
                    // A corner can snap to the next pixel while the adjacent edge stays put.
                    // Anchor each edge along its own screen axis so its dots do not shift.
                    i64::from(!level)
                } else {
                    at(a) - reversed - (traversed * ppp).round() as i64
                };
                let first = lo + (phase - lo).rem_euclid(2);
                let dots = (first..hi)
                    .step_by(2)
                    .map(|i| {
                        let along = i as f32 * pixel;
                        let min = if level { Pos2::new(along, across) } else { Pos2::new(across, along) };
                        let rect = Rect::from_min_size(min, Vec2::splat(pixel));
                        vec![rect.left_top(), rect.right_top(), rect.right_bottom(), rect.left_bottom()]
                    })
                    .collect::<Vec<_>>();
                draw.data_fill_tiled(&dots, color);
            } else {
                let phase = (traversed + a.distance(start)).rem_euclid(period);
                let dash = f64::from(pixel);
                if phase > 0.0 && phase < dash && start != end {
                    // The clip starts inside a dash. Paint its visible remainder up to the next gap.
                    let fraction = ((dash - phase) / start.distance(end)).min(1.0);
                    let fragment = start.lerp(end, fraction);
                    draw.dashed(&[screen(start), screen(fragment)], Dashes::even(pixel), StrokeWidth::Hairline, color);
                }
                // The dash API takes the distance to the next start, measured from the clipped point.
                let offset = (-phase).rem_euclid(period) as f32;
                draw.dashed(&[screen(start), screen(end)], Dashes::even(pixel).phase(offset), StrokeWidth::Hairline, color);
            }
        }
        if !axis_aligned {
            traversed += a.distance(b);
        }
    }
}

/// The style of the slice overlay.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct SliceOverlayStyle {
    /// The control takes its canvas's rect.
    #[style(metrics, closed = "it is shown over the whole canvas and draws where the view puts the document")]
    metrics: Metrics,
    /// The eight resize handles of the selected user slice.
    pub handle: HandleLook,
    /// The slice colour, unless the app's preference overrides it.
    pub line: StyleColor,
    /// The frame and the badge of the selected slice.
    pub selected: StyleColor,
    /// An auto slice's badge.
    pub auto_fill: StyleColor,
    /// The badge text.
    pub text: StyleColor,
    /// A badge's padding around the number. It is also the badge's offset from the top and left edges of the slice on
    /// screen, and in a view turned by anything but quarter turns the room the slice must have on every side of the
    /// badge.
    pub gap: f32,
    /// A badge's corner radius.
    pub radius: f32,
    /// The length of a dash of an auto slice's line and of a slice being drawn: `stroke.dash`.
    pub dash: f32,
    /// The gap between those dashes: `stroke.dash_gap`.
    pub dash_gap: f32,
}

impl SliceOverlayStyle {
    /// The style in the theme of `cx`: the overlay's, and the line the tool draws a new slice in.
    pub(super) fn of(cx: &StyleCx<'_>) -> Self {
        let colors = &cx.tokens.color;
        SliceOverlayStyle {
            metrics: Metrics::new(),
            handle: cx.handle(),
            line: cx.color(colors.overlay.line),
            selected: cx.color(colors.status.warn.solid),
            auto_fill: cx.color(colors.text.muted),
            text: cx.color(colors.text.on_status),
            gap: cx.tokens.space.gap.tight,
            radius: cx.tokens.shape.radius.sm,
            dash: cx.tokens.stroke.dash,
            dash_gap: cx.tokens.stroke.dash_gap,
        }
    }
}

/// What the control reports: the events of the pass in order.
#[derive(Debug)]
#[non_exhaustive]
pub struct SliceOverlayOutput {
    /// The overlay's response.
    pub response: Response,
    /// What the pointer and the keys did: selections, moves, resizes, commands and refusals.
    pub events: Vec<SliceEvent>,
}

impl Outcome for SliceOverlayOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// What a press took, kept from its press to its release.
#[derive(Clone, Debug, Default)]
enum Held {
    /// A press on a slice that does not move (an auto or layer slice, or a click on a handle).
    #[default]
    Hold,
    Move {
        number: usize,
        rect: DocRect,
        run: Run<DocRect>,
        start: Point,
        /// Alt was held at the press under [`SliceRules::move_modifiers`]: the move is a copy once the pointer drags.
        copy: bool,
        /// The press became a drag. A click that only snaps the slice onto a guide stays a plain move.
        dragged: bool,
    },
    Resize {
        number: usize,
        rect: DocRect,
        handle: [i8; 2],
        /// Shift has stayed held since the press: a corner keeps the slice's proportions. Cleared on the first pass
        /// that sees Shift up, before the drag starts or during it, so pressing it again later does not bring the
        /// ratio back.
        shift_held: bool,
        run: Run<DocRect>,
    },
}

/// Where a badge of `size` lies in the slice that `view` draws with the screen corners `quad`, in order round it;
/// `None` when the slice does not hold it. An upright or quarter-turned view has it at the top left corner, `inset`
/// from both edges. Any other view has it in the middle, with room for `inset` on every side of the badge. A badge
/// that fits exactly is held.
fn slice_badge(view: &craft_behavior::CanvasView, quad: &[Pos2], size: Vec2, inset: f32) -> Option<Rect> {
    let bounds = Rect::from_points(quad);
    if view.axis_aligned() {
        let badge = Rect::from_min_size(bounds.left_top() + Vec2::splat(inset), size);
        return bounds.contains_rect(badge).then_some(badge);
    }
    let &[a, b, c, d] = quad else { return None };
    let point = |p: Pos2| Point::new(f64::from(p.x), f64::from(p.y));
    let [a, b, c, d] = [a, b, c, d].map(point);
    // Twice the signed area: its sign tells which side of every edge is the inside, also in a mirrored view.
    let area = (c - a).cross(d - b);
    if area == 0.0 || !area.is_finite() {
        return None;
    }
    let badge = Rect::from_center_size(bounds.center(), size);
    let inset = f64::from(inset);
    let padding = DocVec::new(inset, inset);
    let min = point(badge.min) - padding;
    let max = point(badge.max) + padding;
    let corners = [min, Point::new(min.x, max.y), max, Point::new(max.x, min.y)];
    let winding = area.signum();
    let fits = [(a, b), (b, c), (c, d), (d, a)].into_iter().all(|(start, end)| {
        let edge = end - start;
        corners.iter().all(|&corner| winding * edge.cross(corner - start) >= 0.0)
    });
    fits.then_some(badge)
}

/// The slices drawn over the document, and in Select mode taken by the pointer and the keyboard.
///
/// - Every slice is painted: a line inside the edge in the slice colour, each selected slice in the selected colour,
///   auto slices dashed at a share of the slice colour (under [`hide_auto`](Self::hide_auto) only the selected one).
///   A badge with the slice's two-digit number sits at the top left corner of every slice that holds it on screen, and
///   in the middle of the slice when the view is turned by anything but quarter turns; a layer slice's badge carries a
///   small square after the number, and a slice that asks for them ([`SliceItem::image_icon`],
///   [`SliceItem::link_icon`]) an image icon and a link icon, which count in the room the badge needs; a slice too
///   small for them leaves out the link icon, then the image icon, before the badge.
/// - With [`pick`](Self::pick) each pickable slice is a part: stored slices over auto slices, the latest on top,
///   hidden auto slices none. The slices are one Tab stop. A click selects the slice (Shift adds or removes it under
///   [`SliceRules::multi_select`]); a drag on a user slice moves the whole slice, also when the press hit a covered
///   piece of it, snapped by the canvas's snapping (under [`SliceRules::move_modifiers`] Shift keeps the move
///   horizontal or vertical and Alt held at the press makes it a copy); auto and layer slices only select. A double
///   click opens the slice's options. Each selected slice ([`selected_slice`](Self::selected_slice) and
///   [`also_selected`](Self::also_selected)) is framed in the selected colour, and each selected user slice has eight
///   handles that resize it; Shift on a corner, held from the press, keeps the slice's proportions; a click on a
///   handle resizes nothing.
/// - Keys on the focused slice: the arrows move a user slice one pixel (Shift ten), Delete and Backspace delete a
///   stored slice (the key is taken, so the app's Delete Layer never sees it; on an auto slice nothing), Enter opens
///   its options. Escape cancels a drag.
/// - [`locked`](Self::locked) slices take no part: the press reaches the tool, which clears the selection and refuses.
///   A move or resize already begun when the overlay stops taking the pointer (locked, or `pick` off) ends in a
///   `Cancel`.
/// - Document geometry never mirrors right to left.
#[derive(craft_ui::contract::Component, craft_ui::contract::Props)]
#[component(canvas_control)]
pub struct SliceOverlay<'a> {
    #[common]
    common: Common,
    items: &'a [SliceItem],
    /// The selected slice's number.
    #[prop(name = "selected_slice")]
    selected: Option<usize>,
    /// Select mode: the slices are parts.
    #[prop]
    pick: bool,
    /// The slice colour preference (Guides, Grid & Slices); the theme's when not set.
    #[prop]
    color: Option<Srgba>,
    /// Stored user outlines alternate one device pixel on and off.
    #[prop]
    dotted_user_lines: bool,
    /// Each selected user slice's frame colour. Its badge still uses the theme.
    #[prop]
    selected_user_color: Option<Srgba>,
    /// Show Slice Numbers.
    #[prop]
    numbers: bool,
    /// Hide Auto Slices.
    #[prop]
    hide_auto: bool,
    /// View › Lock Slices.
    #[prop]
    locked: bool,
    /// Which product's rules the control follows.
    #[prop]
    rules: SliceRules,
    /// The other selected slices' numbers, framed in the selected colour beside the `selected_slice`. Each selected
    /// user slice, this list's and the `selected_slice` alike, has its handles.
    #[prop]
    also_selected: &'a [usize],
    events: Vec<SliceEvent>,
}

impl<'a> SliceOverlay<'a> {
    /// The overlay named `label` over `items`, with numbers shown and auto slices shown.
    pub fn new(label: impl Into<Label>, items: &'a [SliceItem]) -> Self {
        SliceOverlay {
            common: Common::new(),
            items,
            selected: None,
            pick: false,
            color: None,
            dotted_user_lines: false,
            selected_user_color: None,
            numbers: true,
            hide_auto: false,
            locked: false,
            rules: SliceRules::PHOTOSHOP,
            also_selected: &[],
            events: Vec::new(),
        }
        .label(label)
    }

    /// The slices drawn: every slice, less the auto slices under [`hide_auto`](Self::hide_auto) other than the
    /// selected one, which keeps its frame.
    fn shown(&self) -> impl Iterator<Item = &SliceItem> {
        self.items.iter().filter(|item| !(self.hide_auto && item.origin == SliceOrigin::Auto && self.selected != Some(item.number)))
    }

    fn selected_user(&self) -> Option<&SliceItem> {
        let number = self.selected?;
        self.items.iter().find(|item| item.number == number && item.origin == SliceOrigin::User)
    }

    /// Whether slice `number` is selected: the `selected_slice` or one of `also_selected`.
    fn is_selected(&self, number: usize) -> bool {
        self.selected == Some(number) || self.also_selected.contains(&number)
    }

    /// The selected user slices, the `selected_slice` first, then the others in the items' order.
    fn selected_users(&self) -> Vec<SliceItem> {
        let others = self
            .items
            .iter()
            .filter(|item| item.origin == SliceOrigin::User && self.selected != Some(item.number) && self.also_selected.contains(&item.number));
        self.selected_user().into_iter().chain(others).cloned().collect()
    }

    /// The handles of the user slice `number`: each with its part.
    fn handles(number: usize) -> impl Iterator<Item = ([i8; 2], PartRef)> {
        HANDLES.into_iter().zip(HANDLE_PARTS).map(move |(handle, key)| (handle, key.at(number as u64)))
    }

    fn item(&self, number: usize) -> Option<&SliceItem> {
        self.items.iter().find(|item| item.number == number)
    }

    /// The offset `by` a move dragged by `raw` takes: with Shift held under [`SliceRules::move_modifiers`], only its
    /// part along the axis the pointer travelled further along, so the move stays horizontal or vertical.
    fn axis_locked(&self, raw: DocVec, by: DocVec, mods: Mods) -> DocVec {
        if !(self.rules.move_modifiers && mods.shift) {
            return by;
        }
        if raw.x.abs() >= raw.y.abs() { DocVec::new(by.x, 0.0) } else { DocVec::new(0.0, by.y) }
    }

    /// The pointer on the slices and the handles.
    fn run_pointer(&mut self, cx: &mut Cx<'_, Self>, space: &CanvasSpace, snap: Option<&Snap>) {
        let words = cx.words::<SliceToolWords>();
        let mut held: Option<Held> = cx.press_slot::<Held>().clone();
        let snapping = |mods: Mods| {
            EdgeSnap::new(
                move |along: Axis, position: f64, across: (f64, f64)| {
                    snap.map_or(position, |snap| snap.apply_at(along, position, across, mods, SnapKinds::ALL))
                },
                move |along: Axis, position: f64, across: (f64, f64), moved: (f64, f64)| {
                    snap.is_none_or(|snap| snap.holds_over(along, position, across, moved, mods, SnapKinds::ALL))
                },
            )
        };
        let numbers: Vec<usize> = self.shown().map(|item| item.number).collect();
        for number in numbers {
            let Some(result) = cx.part_if_declared(SLICE.at(number as u64)) else { continue };
            let press = result.press;
            let Some(item) = self.item(number).cloned() else { continue };
            match press.phase {
                PressPhase::Down { start, .. } if start.button == PointerButton::Primary => {
                    let add = self.rules.multi_select && press.mods.shift;
                    self.events.push(SliceEvent::Select { number: Some(number), add, mods: press.mods });
                    if press.double_pressed() {
                        self.events.push(SliceEvent::Command(super::SliceCommand::Options));
                    }
                    let at = space.view.to_doc(start.origin);
                    held = Some(match item.origin {
                        SliceOrigin::User => Held::Move {
                            number,
                            rect: item.rect,
                            run: Run::new(next_id(cx), words.move_slice.as_str().into(), item.rect),
                            start: at,
                            copy: self.rules.move_modifiers && press.mods.alt,
                            dragged: false,
                        },
                        _ => Held::Hold,
                    });
                }
                PressPhase::DragStart { pos, .. } | PressPhase::Drag { pos, .. } => {
                    if let Some(Held::Move { number, rect, run, start, copy, dragged }) = held.as_mut() {
                        *dragged = true;
                        let raw = space.view.to_doc(pos) - *start;
                        let by = self.axis_locked(raw, whole(snapped_move(*rect, raw, &snapping(press.mods))), press.mods);
                        if by != DocVec::ZERO || run.began() {
                            let events = run.follow(*rect + by);
                            self.events.extend(events.into_iter().map(|event| SliceEvent::Move { number: *number, event, copy: *copy }));
                        }
                    }
                }
                PressPhase::Release { pos, .. } => match held.take() {
                    Some(Held::Move { number, rect, run, start, copy, dragged }) => {
                        let copy = copy && dragged;
                        let raw = space.view.to_doc(pos) - start;
                        let by = self.axis_locked(raw, whole(snapped_move(rect, raw, &snapping(press.mods))), press.mods);
                        if by != DocVec::ZERO || run.began() {
                            self.events.extend(run.commit(rect + by).into_iter().map(|event| SliceEvent::Move { number, event, copy }));
                        }
                    }
                    Some(Held::Hold) | None => {}
                    other => held = other,
                },
                PressPhase::Cancel { reason, .. } => match held.take() {
                    Some(Held::Move { number, run, copy, .. }) => {
                        if let Some(event) = run.cancel(reason.into()) {
                            self.events.push(SliceEvent::Move { number, event, copy });
                        }
                    }
                    other => held = other,
                },
                _ => {}
            }
        }
        // The slice of a held handle keeps its handles' results after it leaves the selection, so the resize it began
        // still gets its commit or cancel.
        let mut handled: Vec<(usize, DocRect)> = self.selected_users().iter().map(|user| (user.number, user.rect)).collect();
        if let Some(Held::Resize { number, rect, .. }) = &held
            && !handled.iter().any(|(selected, _)| selected == number)
        {
            handled.push((*number, *rect));
        }
        for (user_number, user_rect) in handled {
            for (handle, part) in Self::handles(user_number) {
                let Some(result) = cx.part_if_declared(part) else { continue };
                let press = result.press;
                match press.phase {
                    PressPhase::Down { start, .. } if start.button == PointerButton::Primary => {
                        held = Some(Held::Resize {
                            number: user_number,
                            rect: user_rect,
                            handle,
                            shift_held: press.mods.shift,
                            run: Run::new(next_id(cx), words.resize_slice.as_str().into(), user_rect),
                        });
                    }
                    PressPhase::Held { .. } => {
                        if let Some(Held::Resize { shift_held, .. }) = held.as_mut() {
                            *shift_held &= press.mods.shift;
                        }
                    }
                    PressPhase::DragStart { pos, .. } | PressPhase::Drag { pos, .. } => {
                        if let Some(Held::Resize { number, rect, handle, shift_held, run }) = held.as_mut() {
                            *shift_held &= press.mods.shift;
                            let keep_ratio = *shift_held;
                            let now = resized_to(&space.view, *rect, *handle, pos, keep_ratio, &snapping(press.mods));
                            if now != *rect || run.began() {
                                let events = run.follow(now);
                                self.events.extend(events.into_iter().map(|event| SliceEvent::Resize { number: *number, event }));
                            }
                        }
                    }
                    PressPhase::Release { pos, .. } => match held.take() {
                        Some(Held::Resize { number, rect, handle, shift_held, run }) => {
                            let keep_ratio = shift_held && press.mods.shift;
                            let now = resized_to(&space.view, rect, handle, pos, keep_ratio, &snapping(press.mods));
                            if now != rect || run.began() {
                                self.events.extend(run.commit(now).into_iter().map(|event| SliceEvent::Resize { number, event }));
                            }
                        }
                        Some(Held::Hold) | None => {}
                        other => held = other,
                    },
                    PressPhase::Cancel { reason, .. } => match held.take() {
                        Some(Held::Resize { number, run, .. }) => {
                            if let Some(event) = run.cancel(reason.into()) {
                                self.events.push(SliceEvent::Resize { number, event });
                            }
                        }
                        other => held = other,
                    },
                    _ => {}
                }
            }
        }
        *cx.press_slot::<Held>() = held;
    }

    /// The overlay takes no pointer now (not picking, locked, or no canvas): a move or resize a press had begun ends in
    /// a `Cancel`, so the app's preview or undo step for its `Begin` is closed. The press's own release finds nothing held.
    fn end_held(&mut self, cx: &mut Cx<'_, Self>) {
        match cx.press_slot::<Held>().take() {
            Some(Held::Move { number, run, copy, .. }) => {
                self.events.extend(run.cancel(CancelReason::Dismissed).map(|event| SliceEvent::Move { number, event, copy }));
            }
            Some(Held::Resize { number, run, .. }) => {
                self.events.extend(run.cancel(CancelReason::Dismissed).map(|event| SliceEvent::Resize { number, event }));
            }
            Some(Held::Hold) | None => {}
        }
    }

    /// The keys of the focused slice: selection follows the focus, the arrows move a user slice, Delete removes a
    /// stored one (the key is taken on every slice) and Enter opens the options.
    fn run_keys(&mut self, cx: &mut Cx<'_, Self>, space: &CanvasSpace) {
        let words = cx.words::<SliceToolWords>();
        let focused = cx.active_part().filter(|part| part.key == SLICE).and_then(|part| part.index);
        // Focus arriving on a slice by a key or a request selects it; a press selects by its own rule.
        let arrived = cx.focus_arrived_by_key().is_some_and(|part| part.key == SLICE && part.index.is_some());
        let Some(item) = focused.and_then(|number| self.item(number as usize)).cloned() else { return };
        if arrived && self.events.is_empty() {
            self.events.push(SliceEvent::Select { number: Some(item.number), add: false, mods: Mods::NONE });
        }
        if let Some((direction, mods)) = cx.intents().take_nudge()
            && item.origin == SliceOrigin::User
        {
            let step = if mods.shift { NUDGE_FAR } else { NUDGE };
            let doc = space.view.unmap_vec(direction);
            let rect = item.rect + whole(doc * (step / doc.hypot().max(f64::EPSILON)));
            let event = Run::set(words.move_slice.as_str().into(), item.rect, rect);
            self.events.push(SliceEvent::moved(item.number, event));
        }
        // Both intents are taken on every slice so the app's Delete Layer never sees the key; only a stored slice goes.
        let forward = cx.intents().take_exact(&Intent::delete(true, Granularity::Unit));
        let backward = cx.intents().take_exact(&Intent::delete(false, Granularity::Unit));
        if (forward || backward) && item.origin.stored() {
            self.events.push(SliceEvent::Command(super::SliceCommand::Delete));
        }
        if cx.intents().take(Intent::Submit) {
            self.events.push(SliceEvent::Command(super::SliceCommand::Options));
        }
    }
}

/// A gesture id no gesture of this context has had.
fn next_id<C: Component>(cx: &Cx<'_, C>) -> GestureId {
    craft_ui::runtime::edit::next_gesture_id(&cx.response.ctx)
}

/// `rect` with `handle` dragged to the pointer at screen position `pos`: the travel is measured from the handle's own
/// point, so a snapped pointer is where the edge ends up. With `keep_ratio` (Shift) a corner keeps the slice's
/// proportions at the press ([`resized_rect_keep_ratio`]).
fn resized_to(view: &craft_behavior::CanvasView, rect: DocRect, handle: [i8; 2], pos: Pos2, keep_ratio: bool, snap: &EdgeSnap<'_>) -> DocRect {
    let doc = view.to_doc(pos);
    let to = snapped_handle(rect, handle, doc, snap);
    let by = to - handle_point(rect, handle);
    if keep_ratio { resized_rect_keep_ratio(rect, handle, by) } else { resized_rect(rect, handle, by) }
}

impl Component for SliceOverlay<'_> {
    const ROLE: Role = Role::GROUP;
    const OVERLAYS: bool = false;
    const KEYS: KeyUse = KeyUse::CANVAS.with_moves().with_deletes().with_chrome_key(false);
    type Style = SliceOverlayStyle;
    type Output = SliceOverlayOutput;

    fn style(cx: &StyleCx<'_>, _: SliceOverlayStyleKey) -> SliceOverlayStyle {
        SliceOverlayStyle::of(cx)
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::ZERO
    }

    /// The pickable slices (auto below stored, in the app's order, the latest on top) and each selected user slice's
    /// handles. Every selected slice is flagged selected; Tab into the slices lands on the `selected_slice` alone.
    /// Where handles of two selected slices share a point, the `selected_slice`'s takes the press.
    fn parts(&mut self, _rect: Rect, cx: &mut PartsCx<'_, Self>) {
        let Some(space) = canvas_space(&cx.env) else { return };
        if !self.pick || self.locked {
            return;
        }
        let view = space.view;
        let mut any = false;
        for auto in [true, false] {
            for item in self.shown().filter(|item| (item.origin == SliceOrigin::Auto) == auto) {
                let level = HitPriority::new(HitLevel::Body, u8::from(!auto));
                let part = cx
                    .part(SLICE.at(item.number as u64), HitShape::Polygon(view.quad(item.rect).to_vec()))
                    .sense(Sense::DRAG | Sense::CLICK | Sense::TAKE_FOCUS)
                    .priority(level)
                    .cursor(if item.origin == SliceOrigin::User { CursorIcon::Move } else { CursorIcon::Default })
                    .focusable()
                    .deletes();
                if self.selected == Some(item.number) {
                    part.selected().flags(Flags::SELECTED);
                } else if self.is_selected(item.number) {
                    part.flags(Flags::SELECTED);
                }
                any = true;
            }
        }
        if any {
            cx.roving(Roving::new(NavShape::Flat).page(Some(1)));
        }
        let radius = cx.style.handle.side / 2.0;
        for user in self.selected_users() {
            for (handle, part) in Self::handles(user.number) {
                let at = view.to_screen(handle_point(user.rect, handle));
                cx.part(part, HitShape::circle(at, radius))
                    .sense(Sense::DRAG | Sense::CLICK)
                    .priority(HitPriority::new(HitLevel::Handle, u8::from(self.selected == Some(user.number))))
                    .cursor(resize_cursor(&view, DocVec::new(f64::from(handle[0]), f64::from(handle[1]))))
                    .pointer_only("the arrow keys on the focused slice move it and Slice Options names it");
            }
        }
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        let space = canvas_space(&cx.env).filter(|_| self.pick && !self.locked);
        let Some(space) = space else {
            self.end_held(cx);
            return;
        };
        let snap = canvas_snap(&cx.env);
        self.run_pointer(cx, &space, snap.as_ref());
        self.run_keys(cx, &space);
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let Some(space) = canvas_space(&cx.env) else { return };
        let view = space.view;
        let style = cx.style;
        let draw = ui.draw();
        let slice_color = self.color.map_or(style.line.egui(), Color32::from);
        let line = DataColor::new(slice_color);
        let format = cx.format();
        // Auto slices first, dashed and underneath, then the stored ones.
        for auto in [true, false] {
            for item in self.shown().filter(|item| (item.origin == SliceOrigin::Auto) == auto) {
                let selected = self.is_selected(item.number);
                let quad: Vec<Pos2> = view.quad(item.rect).to_vec();
                if auto {
                    let mut path = quad.clone();
                    path.push(quad[0]);
                    // The dash geometry is the kit's; the colour is the slice's data colour, faded as a derived mark.
                    let dashes = dashed(&path, Dashes::new(style.dash, style.dash_gap), 1.0, slice_color, space.view.rect);
                    draw.faded(Opacity::DERIVED, |faded| {
                        for dash in dashes {
                            match dash {
                                egui::Shape::LineSegment { points, .. } => faded.stroke(&PaintShape::Path(points.to_vec()), StrokeWidth::Thin, line),
                                egui::Shape::Path(path) => faded.stroke(&PaintShape::Path(path.points), StrokeWidth::Thin, line),
                                _ => {}
                            }
                        }
                    });
                } else if item.origin == SliceOrigin::User && self.dotted_user_lines {
                    dotted_outline(&draw, &quad, cx.rect.intersect(view.rect), space.pixels_per_point, line);
                } else {
                    draw.stroke(&PaintShape::Polygon(quad.clone()), StrokeWidth::Thin, line);
                }
                if selected {
                    let frame = PaintShape::Polygon(quad.clone());
                    if item.origin == SliceOrigin::User
                        && let Some(color) = self.selected_user_color
                    {
                        draw.stroke(&frame, StrokeWidth::Medium, DataColor::new(Color32::from(color)));
                    } else {
                        draw.stroke(&frame, StrokeWidth::Medium, style.selected);
                    }
                }
                if !self.numbers {
                    continue;
                }
                let text = number_text(format, item.number);
                let run = TextRun::new(text).role(TypeRole::Caption).color(style.text);
                let layout = draw.layout(&run, f32::INFINITY);
                let height = layout.size().y;
                let layer = item.origin == SliceOrigin::Layer;
                // What follows the number, each as (the space before it, its width): the layer mark, then the icons.
                let mark = height * LAYER_MARK;
                let icon = (height * ICON_GAP, height * ICON_SIDE);
                let mut marks = [(layer, (mark, mark)), (item.image_icon, icon), (item.link_icon, icon)];
                // The badge with what its slice holds: an icon is left out, the last one first, before the number is.
                let fit = loop {
                    let after: f32 = marks.iter().filter(|(shown, _)| *shown).map(|(_, (gap, width))| gap + width).sum();
                    let size = Vec2::new(layout.size().x + after, height) + Vec2::splat(style.gap) * 2.0;
                    if let Some(badge) = slice_badge(&view, &quad, size, style.gap) {
                        break Some(badge);
                    }
                    let [_, (image, _), (link, _)] = &mut marks;
                    if !std::mem::take(link) && !std::mem::take(image) {
                        break None;
                    }
                };
                let Some(badge) = fit else {
                    continue;
                };
                let [(_, layer_mark), (image, _), (link, _)] = marks;
                let fill = if auto {
                    style.auto_fill.egui()
                } else if selected {
                    style.selected.egui()
                } else {
                    slice_color
                };
                draw.data_fill(&PaintShape::Rect(badge, CornerRadius::same(style.radius as u8)), DataColor::new(fill));
                let origin = badge.min + Vec2::splat(style.gap);
                draw.galley(origin, &layout);
                let mut x = origin.x + layout.size().x;
                let mut room = |(gap, width): (f32, f32)| {
                    x += gap + width;
                    Rect::from_center_size(Pos2::new(x - width / 2.0, origin.y + height / 2.0), Vec2::splat(width))
                };
                if layer {
                    draw.fill(&PaintShape::Rect(room(layer_mark), CornerRadius::ZERO), style.text);
                }
                if image {
                    image_icon(&draw, room(icon), style.text);
                }
                if link {
                    link_icon(&draw, room(icon), style.text);
                }
            }
        }
        let mut users = if self.pick && !self.locked { self.selected_users() } else { Vec::new() };
        // The `selected_slice` takes the press where two handles share a point, so its handles are painted last, on top.
        // The others stay in registration order: among equal handles the last registered wins the hit, so it is painted last too.
        if users.first().is_some_and(|user| self.selected == Some(user.number)) {
            users.rotate_left(1);
        }
        for user in users {
            let look = &style.handle;
            for (handle, part) in Self::handles(user.number) {
                let square = look.outline(HandleShape::Square, view.to_screen(handle_point(user.rect, handle)), look.side);
                draw.fill(&square, cx.resolve_part(part, &look.fill));
                draw.stroke(&square, look.rim(), look.stroke);
            }
        }
    }

    /// One node per pickable slice, named by its number, origin and place.
    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        if !self.pick || self.locked {
            return;
        }
        let words = cx.words::<SliceToolWords>();
        let format = cx.format();
        let count = |value: f64| format.number_ungrouped(value, 0);
        for item in self.shown() {
            let origin = match item.origin {
                SliceOrigin::User => &words.user,
                SliceOrigin::Auto => &words.auto,
                SliceOrigin::Layer => &words.layer,
            };
            let template = match (item.image_icon, item.link_icon) {
                (false, false) => &words.slice,
                (true, false) => &words.image_slice,
                (false, true) => &words.linked_slice,
                (true, true) => &words.linked_image_slice,
            };
            let name = template.fill(&[
                ("number", &number_text(format, item.number)),
                ("origin", origin.as_str()),
                ("width", &count(item.rect.width())),
                ("height", &count(item.rect.height())),
                ("x", &count(item.rect.x0)),
                ("y", &count(item.rect.y0)),
            ]);
            access.node(SLICE.at(item.number as u64), Role::BUTTON).name = Name::Text(name);
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> SliceOverlayOutput {
        SliceOverlayOutput { response: cx.response.clone(), events: self.events }
    }
}

/// A slice's number as two digits in the locale's digits ("03").
fn number_text(format: &craft_i18n::Format, number: usize) -> String {
    let text = format.number_ungrouped(number as f64, 0);
    if number < 10 { format!("{}{text}", format.number_ungrouped(0.0, 0)) } else { text }
}

#[cfg(all(test, feature = "screen-testing"))]
pub(crate) mod tests {
    use super::*;
    use craft_behavior::CanvasView;
    use craft_theme::{Contrast, Mode};
    use craft_ui::canvas::with_canvas_space;
    use craft_ui::contract::Show as _;
    use craft_ui::runtime::env::Direction;
    use craft_ui::style::Ink;
    use craft_ui::testing::style::{paint_frame, tokens};
    use craft_ui::testing::{Frames, trial};
    use egui::{RawInput, Shape};

    fn colored_dots<'a>(shapes: impl IntoIterator<Item = &'a Shape>, color: Color32) -> Vec<Rect> {
        let mut pending: Vec<_> = shapes.into_iter().collect();
        let mut dots = Vec::new();
        while let Some(shape) = pending.pop() {
            match shape {
                Shape::Vec(children) => pending.extend(children),
                Shape::PaintChunk(children) => pending.extend(children.iter().map(|entry| &entry.shape)),
                Shape::Mesh(mesh) => {
                    let quads = mesh.vertices.as_chunks::<4>().0.iter().filter(|quad| quad.iter().all(|v| v.color == color));
                    dots.extend(quads.map(|quad| Rect::from_points(&quad.iter().map(|v| v.pos).collect::<Vec<_>>())));
                }
                _ => {}
            }
        }
        dots
    }

    #[trial]
    fn slice_badge_includes_its_inset_on_both_axes() {
        let size = Vec2::new(24.0, 16.0);
        let gap = 2.0;
        let fit = size + Vec2::splat(gap);
        let screen = |extent| Rect::from_min_size(Pos2::new(20.0, 30.0), extent);
        let quad = |rect: Rect| [rect.left_top(), rect.right_top(), rect.right_bottom(), rect.left_bottom()];
        let view = CanvasView::new(screen(Vec2::new(400.0, 300.0)), Point::ZERO, 1.0);
        for short in [Vec2::X, Vec2::Y] {
            assert!(slice_badge(&view, &quad(screen(fit - short)), size, gap).is_none());
        }
        let exact = screen(fit);
        let badge = slice_badge(&view, &quad(exact), size, gap).expect("badge fits up to the edge");
        assert_eq!(badge.max, exact.max);
        assert_eq!(slice_badge(&view, &quad(screen(fit + Vec2::splat(gap))), size, gap), Some(badge));
    }

    #[trial]
    fn a_slice_badge_stays_in_the_middle_while_a_slightly_turned_view_pans() {
        let size = Vec2::new(24.0, 16.0);
        let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(400.0, 400.0));
        let slice = DocRect::new(160.0, 175.0, 240.0, 225.0);
        for pan in [0.0, 0.1, 0.25] {
            let view = CanvasView::new(screen, Point::new(200.0, 200.0 + pan), 1.0).rotation(0.00001);
            let badge = slice_badge(&view, &view.quad(slice), size, 2.0).expect("the slice has room for the badge");
            let middle = view.to_screen(slice.center());
            assert!(badge.center().distance(middle) < 0.01, "pan {pan}: {badge:?} around {middle:?}");
        }
    }

    #[trial]
    fn a_badge_that_fits_a_long_rotated_slice_stays_visible_when_panning() {
        let size = Vec2::new(24.0, 16.0);
        let slice = DocRect::new(-900_000.0, -17.175, 900_000.0, 17.175);
        for pan in [0.0, 0.1] {
            let center = Pos2::new(200.15, 150.05 + pan);
            let screen = Rect::from_center_size(center, Vec2::new(400.0, 300.0));
            let view = CanvasView::new(screen, Point::ZERO, 1.0).rotation(51.0);
            assert!(slice_badge(&view, &view.quad(slice), size, 2.0).is_some(), "pan {pan}");
        }
    }

    #[trial]
    fn a_slice_badge_stays_at_the_top_left_on_screen_in_quarter_turned_views() {
        let size = Vec2::new(24.0, 16.0);
        let gap = 2.0;
        let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(401.0, 299.0));
        let slice = DocRect::new(10.0, 20.0, 90.0, 70.0);
        for degrees in [0.0, 90.0, 180.0, 270.0, 360.0, -90.0] {
            for flip in [false, true] {
                let view = CanvasView::new(screen, Point::new(33.3, 21.7), 1.37).rotation(degrees).flip_x(flip);
                let quad = view.quad(slice);
                let corner = Rect::from_points(&quad).left_top() + Vec2::splat(gap);
                let expected = Rect::from_min_size(corner, size);
                assert_eq!(slice_badge(&view, &quad, size, gap), Some(expected), "{degrees} degrees, flip {flip}");
            }
        }
    }

    #[trial]
    fn a_turned_slice_too_small_for_its_badge_and_inset_has_none() {
        let size = Vec2::new(24.0, 16.0);
        let gap = 2.0;
        let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(400.0, 300.0));
        let view = CanvasView::new(screen, Point::ZERO, 1.0).rotation(45.0);
        let badge = |width: f64, height: f64| slice_badge(&view, &view.quad(DocRect::new(0.0, 0.0, width, height)), size, gap);
        // A square turned by 45 degrees holds a centered box whose width and height add up to the square's diagonal.
        let limit = f64::from(size.x + size.y + 4.0 * gap) / std::f64::consts::SQRT_2;
        assert!(badge(limit + 0.5, limit + 0.5).is_some());
        assert!(badge(limit - 0.5, limit - 0.5).is_none());
        // The bounding rectangles of these have room for the badge, and the slices do not.
        assert!(badge(200.0, 10.0).is_none());
        assert!(badge(200.0, 0.0).is_none());
        assert!(badge(0.0, 0.0).is_none());
        // With whole-number corners the same square holds the badge up to its edges.
        let middle = Pos2::new(100.0, 100.0);
        let diamond = |reach: f32| [-Vec2::Y, Vec2::X, Vec2::Y, -Vec2::X].map(|to| middle + to * reach);
        assert_eq!(slice_badge(&view, &diamond(24.0), size, gap), Some(Rect::from_center_size(middle, size)));
        assert_eq!(slice_badge(&view, &diamond(23.0), size, gap), None);
        // Bracket the 34.4-point fit threshold for a 3-4-5 rotation with widths that
        // stay on either side of it after the drawn corners are rounded.
        let fitting = DocRect::new(0.0, 0.0, 34.401, 36.0);
        let short = DocRect::new(0.0, 0.0, 34.399, 36.0);
        for pan in [0.0, 0.03, 0.1, 0.37] {
            let view = CanvasView::new(screen, fitting.center() - DocVec::new(pan, pan), 1.0).rotation(3.0_f64.atan2(4.0).to_degrees());
            assert!(slice_badge(&view, &view.quad(fitting), size, gap).is_some(), "pan {pan}");
            assert!(slice_badge(&view, &view.quad(short), size, gap).is_none(), "pan {pan}");
        }
    }

    #[trial]
    fn the_number_of_a_slice_in_a_turned_view_is_painted_inside_the_slice() {
        let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(400.0, 300.0));
        let slice = DocRect::new(10.0, 10.0, 210.0, 130.0);
        let color = Srgba::rgb(0.2, 0.4, 0.6);
        let views = [(30.0, false), (45.0, false), (-60.0, false), (30.0, true)];
        for ((degrees, flip), origin) in views.into_iter().flat_map(|view| [(view, SliceOrigin::User), (view, SliceOrigin::Layer)]) {
            let case = format!("{degrees} degrees, flip {flip}, {origin:?}");
            let view = CanvasView::new(screen, Point::new(100.0, 60.0), 1.0).rotation(degrees).flip_x(flip);
            let items = [SliceItem::new(1, Some(1), slice, origin)];
            let ctx = egui::Context::default();
            let mut output = ctx.run_ui(RawInput { screen_rect: Some(screen), ..Default::default() }, |ui| {
                with_canvas_space(ui, CanvasSpace::new(view, 1.0), |ui| {
                    SliceOverlay::new("Slices", &items).color(color).show_at(ui, screen);
                });
            });
            output.textures_delta.clear();
            let mut pending: Vec<_> = output.shapes.iter().map(|entry| &entry.shape).collect();
            let (mut badges, mut marks, mut numbers) = (Vec::new(), Vec::new(), Vec::new());
            while let Some(shape) = pending.pop() {
                match shape {
                    Shape::Vec(children) => pending.extend(children),
                    Shape::PaintChunk(children) => pending.extend(children.iter().map(|entry| &entry.shape)),
                    Shape::Rect(rect) if rect.fill == Color32::from(color) => badges.push(rect.rect),
                    Shape::Rect(rect) if rect.fill != Color32::TRANSPARENT => marks.push(rect.rect),
                    Shape::Text(_) => numbers.push(shape.visual_bounding_rect()),
                    _ => {}
                }
            }
            let [badge] = badges[..] else { panic!("{case}: one badge, got {badges:?}") };
            for corner in [badge.left_top(), badge.right_top(), badge.right_bottom(), badge.left_bottom()] {
                assert!(slice.contains(view.to_doc(corner)), "{case}: {corner:?} of the badge lies in the slice");
            }
            let [number] = numbers[..] else { panic!("{case}: one number, got {numbers:?}") };
            assert!(badge.contains_rect(number), "{case}: {number:?} lies in {badge:?}");
            // A background behind the whole badge is no mark on it.
            marks.retain(|mark| !mark.contains_rect(badge));
            assert_eq!(marks.len(), usize::from(origin == SliceOrigin::Layer), "{case}: {marks:?}");
            assert!(marks.iter().all(|mark| badge.contains_rect(*mark) && mark.left() > number.right()), "{case}: {marks:?} in {badge:?}");
        }
    }

    // An original fixture: a single user slice on an unrotated synthetic 2× canvas.
    #[trial]
    fn the_opted_in_slice_border_alternates_device_pixels_at_2x() {
        let rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(64.0, 48.0));
        let view = CanvasView::new(rect, Point::new(32.0, 24.0), 1.0);
        let items = [SliceItem::new(1, Some(1), DocRect::new(10.0, 10.0, 30.0, 20.0), SliceOrigin::User)];
        let color = Srgba::rgb(0.2, 0.4, 0.6);
        let color32 = Color32::from(color);
        let top = view.to_screen(Point::new(10.0, 10.0));

        for dotted in [false, true] {
            let ctx = egui::Context::default();
            ctx.set_pixels_per_point(2.0);
            let mut output = ctx.run_ui(RawInput { screen_rect: Some(rect), ..Default::default() }, |ui| {
                with_canvas_space(ui, CanvasSpace::new(view, 2.0), |ui| {
                    SliceOverlay::new("Slices", &items).color(color).numbers(false).dotted_user_lines(dotted).show_at(ui, rect);
                });
            });
            output.textures_delta.clear();
            let mut dots = colored_dots(output.shapes.iter().map(|entry| &entry.shape), color32);
            dots.retain(|dot| dot.top() == top.y && dot.left() >= top.x && dot.left() < top.x + 20.0);
            dots.sort_by(|a, b| a.left().total_cmp(&b.left()));
            assert_eq!(dots.len(), if dotted { 20 } else { 0 });
            for (index, dot) in dots.into_iter().enumerate() {
                assert_eq!(dot.left(), top.x + index as f32);
                assert_eq!(dot.size(), Vec2::splat(0.5));
            }
        }
    }

    #[trial]
    fn a_subpixel_pan_preserves_axis_aligned_slice_dot_phase_at_2x() {
        let mut frames = Frames::new();
        let pixels_per_point = 2.0;
        frames.pixels_per_point(pixels_per_point);
        let tokens = tokens(Mode::Light, Contrast::Standard);
        let color = Color32::from(Srgba::rgb(0.2, 0.4, 0.6));
        let dot_color = DataColor::new(color);
        for clip_top in [0.0, 10.0] {
            // With the second clip the top edge is entirely offscreen.
            let clip = Rect::from_min_max(Pos2::new(0.0, clip_top), Pos2::new(24.0, 24.0));
            let expected: Vec<_> = (0..10).map(|i| 8.5 + i as f32).filter(|&y| y >= clip_top).collect();
            for (left, right) in [(0.1, 20.35), (0.13, 20.38), (0.24, 20.35), (0.26, 20.37)] {
                // The last pair snaps the left edge's endpoint by one pixel while the right edge stays put.
                let quad = [Pos2::new(left, 8.0), Pos2::new(right, 8.0), Pos2::new(right, 18.0), Pos2::new(left, 18.0)];
                let paint = |draw: &Draw<'_>| dotted_outline(draw, &quad, clip, pixels_per_point, dot_color);
                let (shapes, _) = paint_frame(&mut frames, &tokens, Direction::Ltr, Ink::OnPanel, paint);
                let mut right_dots: Vec<_> = colored_dots(&shapes, color)
                    .into_iter()
                    .filter(|dot| dot.left() == 20.0 && dot.top() > 8.0 && dot.top() >= clip_top && dot.top() < 18.0)
                    .map(|dot| {
                        assert_eq!(dot.size(), Vec2::splat(pixels_per_point.recip()));
                        dot.top()
                    })
                    .collect();
                right_dots.sort_by(f32::total_cmp);
                assert_eq!(right_dots, expected, "left={left}, right={right}, clip top={clip_top}");
            }
        }
    }

    #[trial]
    fn clipping_a_diagonal_slice_preserves_its_first_fragment_and_dash_phase() {
        // An original 6–8–10 edge, offset by half a device pixel from the grid at 2×.
        let (a, b) = (Pos2::new(-1.25, 8.0), Pos2::new(4.75, 16.0));
        let down = Vec2::new(0.0, 10.0);
        let quad = [a, b, b + down, a + down];
        let axis = (b - a) / 10.0;
        let on_edge = |p: Pos2| ((p.x - a.x) * axis.y - (p.y - a.y) * axis.x).abs() < 1e-4;
        let along = |p: Pos2| (p - a).dot(axis);
        let mut frames = Frames::new();
        frames.pixels_per_point(2.0);
        let tokens = tokens(Mode::Light, Contrast::Standard);
        let color = DataColor::new(Color32::from(Srgba::rgb(0.2, 0.4, 0.6)));
        let cases = [(0.0, &[(1.25, 1.5), (2.0, 2.5), (3.0, 3.5)][..]), (0.375, &[(2.0, 2.5), (3.0, 3.5)][..])];
        for (left, expected) in cases {
            let clip = Rect::from_min_max(Pos2::new(left, 0.0), Pos2::new(8.0, 32.0));
            let (shapes, _) = paint_frame(&mut frames, &tokens, Direction::Ltr, Ink::OnPanel, |draw| dotted_outline(draw, &quad, clip, 2.0, color));
            let mut pending: Vec<_> = shapes.iter().collect();
            let mut segments = Vec::new();
            while let Some(shape) = pending.pop() {
                match shape {
                    Shape::Vec(children) => pending.extend(children),
                    Shape::PaintChunk(children) => pending.extend(children.iter().map(|entry| &entry.shape)),
                    Shape::LineSegment { points: [start, end], .. } if on_edge(*start) && on_edge(*end) => {
                        segments.push((along(*start), along(*end)));
                    }
                    _ => {}
                }
            }
            segments.sort_by(|a, b| a.0.total_cmp(&b.0));
            assert!(segments.len() >= expected.len());
            for (&(start, end), &(expected_start, expected_end)) in segments.iter().zip(expected) {
                assert!((start - expected_start).abs() < 1e-4 && (end - expected_end).abs() < 1e-4, "{segments:?}");
            }
        }
    }
}
