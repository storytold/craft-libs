//! The fan of a folder in a radial menu: where its items lie outside the ring, and when it opens and closes.

use super::{RadialItem, RadialRing, Ring, RingMemory, Target, angle_of, arrow_direction, mirrored, nearest, slot_angle, slot_direction, step_to};
use crate::contract::Cx;
use crate::menu::item::AIM_REST;
use crate::primitives::PaintShape;
use crate::runtime::frame;
use craft_behavior::NavMove;
use egui::{Pos2, Rect, Vec2, pos2, vec2};
use std::f32::consts::{FRAC_PI_2, PI, TAU};

/// Most items the fan of one folder shows. Items past this are not drawn.
pub const MAX_FOLDER_ITEMS: usize = 8;
/// The clear space between two items of a fan, and between the ring's disc and the fan's band, in control heights.
const GAP_IN_CONTROLS: f32 = 1.0 / 6.0;
/// The seconds the pointer is on a folder before its fan opens.
const OPEN_REST: f64 = 0.3;
/// How far an arrow may point away from an item's direction and still point outward: the cosine of a little less than
/// 45 degrees, so an arrow never points outward for an item exactly between two arrows.
const OUTWARD: f32 = 0.71;
/// An arrow whose direction has this much or more toward the middle closes the fan: the cosine of a little more than
/// 45 degrees, so for an item exactly between two arrows both arrows that point inward do.
const INWARD: f32 = -0.70;
/// The least share of an arrow's direction that counts: along the fan for a step through its items, and outward for an
/// arrow that leads to no other item.
const LEAST_SHARE: f32 = 0.4;
/// The steps that find the largest item size that fits a small window.
const FIT_STEPS: usize = 16;

/// A folder in the ring: its index, the number of items in the ring, and the number of items in its fan.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Folder {
    pub(super) index: usize,
    pub(super) count: usize,
    pub(super) of: usize,
}

/// The unit vector at `angle`, in radians clockwise from straight up.
fn direction(angle: f32) -> Vec2 {
    vec2(angle.sin(), -angle.cos())
}

impl RadialRing {
    fn gap(self) -> f32 {
        self.control * GAP_IN_CONTROLS
    }

    /// The distance from the ring's center to the center of each item of an open fan.
    pub fn fan_radius(self) -> f32 {
        self.outer_radius() + self.gap() + self.margin() + self.button / 2.0
    }

    /// The radius past which the pointer is outside an open fan. The fan's band is drawn to here.
    pub fn fan_outer_radius(self) -> f32 {
        self.fan_radius() + self.band()
    }

    /// Half the width of the fan's band.
    fn band(self) -> f32 {
        self.button / 2.0 + self.margin()
    }

    /// The angle between two neighbors of a fan.
    fn fan_step(self) -> f32 {
        2.0 * ((self.button + self.gap()) / (2.0 * self.fan_radius())).clamp(0.0, 1.0).asin()
    }

    /// The angles of the first and the last item of the fan of `folder`, in radians clockwise from straight up.
    fn fan_span(self, folder: Folder) -> (f32, f32) {
        let half = self.fan_step() * folder.of.saturating_sub(1) as f32 / 2.0;
        let middle = slot_angle(folder.index, folder.count);
        (middle - half, middle + half)
    }

    /// Item `at` of the fan of `folder`, from the ring's center in a left-to-right layout.
    pub(super) fn fan_offset(self, folder: Folder, at: usize) -> Vec2 {
        direction(self.fan_span(folder).0 + self.fan_step() * at as f32) * self.fan_radius()
    }

    /// The center of item `item.0` of the `item.1` items in the fan of a folder, in a ring drawn at `center`, mirrored
    /// in a right-to-left layout. The folder is item `folder.0` of the `folder.1` items in the ring. The fan is centered
    /// on the folder's direction, and its items go clockwise as the ring's do.
    pub fn fan_item_center(self, center: Pos2, folder: (usize, usize), item: (usize, usize), rtl: bool) -> Pos2 {
        let folder = Folder { index: folder.0, count: folder.1, of: item.1 };
        center + mirrored(self.fan_offset(folder, item.0), rtl)
    }

    /// Whether `offset` from the center, in a left-to-right layout, is on the band of the fan of `folder` or between the
    /// band and the ring's disc.
    pub(super) fn in_fan(self, folder: Folder, offset: Vec2) -> bool {
        let distance = offset.length();
        if folder.of == 0 || distance <= self.outer_radius() || distance > self.fan_outer_radius() {
            return false;
        }
        let (first, last) = self.fan_span(folder);
        let cap = (self.band() / self.fan_radius()).clamp(0.0, 1.0).asin();
        let apart = (angle_of(offset) - (first + last) / 2.0).rem_euclid(TAU);
        apart.min(TAU - apart) <= (last - first) / 2.0 + cap
    }

    /// The space the band of the fan of `folder` takes, from the ring's center.
    fn fan_bounds(self, folder: Folder, rtl: bool) -> Rect {
        let mut bounds = Rect::NOTHING;
        if folder.of == 0 {
            return bounds;
        }
        for at in 0..folder.of {
            bounds = bounds.union(self.fan_item_bounds(folder, at, rtl));
        }
        // Between two items the band reaches farthest straight up, down, left or right.
        let (first, last) = self.fan_span(folder);
        for quarter in -2..=6 {
            let angle = quarter as f32 * FRAC_PI_2;
            if (first..=last).contains(&angle) {
                bounds.extend_with(Pos2::ZERO + mirrored(direction(angle), rtl) * self.fan_outer_radius());
            }
        }
        bounds
    }

    /// The square round the band at item `at` of the fan of `folder`, from the ring's center.
    fn fan_item_bounds(self, folder: Folder, at: usize, rtl: bool) -> Rect {
        Rect::from_center_size(Pos2::ZERO + mirrored(self.fan_offset(folder, at), rtl), Vec2::splat(2.0 * self.band()))
    }

    /// The space the ring, its caption and the fan of each of `folders` take, from the ring's center.
    pub(super) fn extent(self, folders: &[Folder], rtl: bool) -> Rect {
        let ring = Rect::from_center_size(Pos2::ZERO, Vec2::splat(2.0 * self.reach()));
        folders.iter().fold(ring, |extent, folder| extent.union(self.fan_bounds(*folder, rtl)))
    }

    /// [`fitted`](Self::fitted) for a ring with `folders`: the ring and each fan fit the screen. The items and the radius
    /// are scaled down first, to an item size of two thirds of a control height, and then every size together.
    pub(super) fn fitted_with(self, screen: Rect, folders: &[Folder], rtl: bool) -> Self {
        let ring = self.fitted(screen);
        let share = |ring: Self| {
            let size = ring.extent(folders, rtl).size();
            (screen.width() / size.x).min(screen.height() / size.y)
        };
        // A screen with no finite size limits nothing.
        let fits = |ring: Self| {
            let share = share(ring);
            share >= 1.0 || share.is_nan()
        };
        if folders.is_empty() || fits(ring) {
            return ring;
        }
        let sized = |scale: f32| RadialRing { radius: ring.radius * scale, button: ring.button * scale, ..ring };
        let mut low = (ring.min_button() / ring.button).min(1.0);
        let smallest = sized(low);
        if !fits(smallest) {
            // Every size is linear in the radius, the item size and the control height, so the extent is too.
            let scale = (share(smallest) * (1.0 - f32::EPSILON * 8.0)).max(0.0);
            return RadialRing { radius: smallest.radius * scale, button: smallest.button * scale, control: smallest.control * scale, ..smallest };
        }
        let mut high = 1.0;
        for _ in 0..FIT_STEPS {
            let middle = (low + high) / 2.0;
            if fits(sized(middle)) {
                low = middle;
            } else {
                high = middle;
            }
        }
        sized(low)
    }

    /// The outline of the band behind the fan of `folder`, in a ring drawn at `center`.
    pub(super) fn fan_shape(self, center: Pos2, folder: Folder, rtl: bool) -> PaintShape {
        let (radius, band) = (self.fan_radius(), self.band());
        if folder.of <= 1 {
            return PaintShape::Circle(center + mirrored(self.fan_offset(folder, 0), rtl), band);
        }
        let (first, last) = self.fan_span(folder);
        let steps = ((last - first) / (PI / 45.0)).ceil().max(1.0) as usize;
        let along = |at: usize| first + (last - first) * at as f32 / steps as f32;
        let mut outline: Vec<Vec2> = (1..steps).map(|at| direction(along(at)) * (radius + band)).collect();
        outline.extend(cap(last, 0.0, radius, band));
        outline.extend((1..steps).rev().map(|at| direction(along(at)) * (radius - band)));
        outline.extend(cap(first, PI, radius, band));
        PaintShape::Polygon(outline.into_iter().map(|offset| center + mirrored(offset, rtl)).collect())
    }

    /// The caption's box in a ring drawn at `center`: below the disc, and with an open fan below or above it, where the
    /// fan leaves more room.
    pub(super) fn caption_box(self, center: Pos2, fan: Option<Folder>, rtl: bool) -> Rect {
        let (outer, caption) = (self.outer_radius(), self.caption_height());
        let line = |side: f32| Rect::from_center_size(center + vec2(0.0, side * (outer + caption / 2.0)), vec2(outer * 2.0, caption));
        let Some(folder) = fan else { return line(1.0) };
        let clear = |side: f32| {
            let mut room = line(side);
            for at in 0..folder.of {
                let item = self.fan_item_bounds(folder, at, rtl).translate(center.to_vec2());
                if !item.intersects(room) {
                    continue;
                }
                if item.center().x >= room.center().x {
                    room.max.x = item.min.x.max(room.min.x);
                } else {
                    room.min.x = item.max.x.min(room.max.x);
                }
            }
            room
        };
        let (below, above) = (clear(1.0), clear(-1.0));
        if above.width() > below.width() { above } else { below }
    }

    /// Whether a pointer that left the folder or its fan at `from` and moved from `before` to `now` is on the way to an
    /// item of the fan of `folder`: the last move brought it nearer to an item that the line from `from` through `now`
    /// meets. All are offsets from the center in a left-to-right layout.
    fn heads_for_fan(self, folder: Folder, from: Vec2, before: Vec2, now: Vec2) -> bool {
        let way = now - from;
        let length = way.length();
        if length <= 0.0 {
            return false;
        }
        let way = way / length;
        (0..folder.of).any(|at| {
            let item = self.fan_offset(folder, at);
            let to = item - from;
            let beside = (to.x * way.y - to.y * way.x).abs();
            to.dot(way) > 0.0 && beside <= self.band() && (item - now).length() < (item - before).length()
        })
    }
}

/// The half circle that ends a band at `angle`, clockwise from `turn`: 0 starts at the band's outer edge and PI at its
/// inner edge.
fn cap(angle: f32, turn: f32, radius: f32, band: f32) -> impl Iterator<Item = Vec2> {
    const STEPS: usize = 12;
    let (out, along) = (direction(angle), direction(angle + FRAC_PI_2));
    (0..=STEPS).map(move |step| {
        let turned = turn + PI * step as f32 / STEPS as f32;
        out * (radius + band * turned.cos()) + along * (band * turned.sin())
    })
}

/// The center that keeps `extent`, the space a ring takes from its center, inside `screen`, as near `at` as it can be. On
/// a screen too small for it, the extent is centered on the screen along that axis.
pub(super) fn fit_extent(at: Pos2, extent: Rect, screen: Rect) -> Pos2 {
    let axis = |value: f32, from: f32, to: f32| if from > to { (from + to) / 2.0 } else { value.clamp(from, to) };
    pos2(axis(at.x, screen.min.x - extent.min.x, screen.max.x - extent.max.x), axis(at.y, screen.min.y - extent.min.y, screen.max.y - extent.max.y))
}

/// The folders among `items` that have a fan to open.
pub(super) fn folders(items: &[RadialItem]) -> Vec<Folder> {
    items
        .iter()
        .enumerate()
        .filter(|(_, item)| !item.fan().is_empty())
        .map(|(index, item)| Folder { index, count: items.len(), of: item.fan().len() })
        .collect()
}

impl RingMemory {
    /// Closes the open fan. The folder keeps the highlight, and its fan stays closed until the pointer comes back to it.
    pub(super) fn close_fan(&mut self) {
        self.fan = None;
        self.inner = None;
        self.fan_ids.clear();
        self.aim_from = None;
        self.crossed = None;
        self.pressed = self.pressed.take().filter(|(target, _)| matches!(target, Target::Ring(_)));
        self.spend_rest();
    }

    /// The pointer resting where it is opens no fan any more.
    pub(super) fn spend_rest(&mut self) {
        if let Some((_, since)) = &mut self.rest {
            *since = f64::INFINITY;
        }
    }

    /// Makes `target` the one Enter picks. An item of the ring other than the open folder leaves the fan to its caller.
    pub(super) fn light(&mut self, target: Target) {
        match target {
            Target::Ring(at) => {
                self.highlight = Some(at);
                self.inner = None;
            }
            Target::Fan(at) => {
                self.highlight = self.fan;
                self.inner = Some(at);
            }
        }
    }
}

impl Ring<'_> {
    /// The items in the fan of item `index`; none for an item that is no folder.
    pub(super) fn fan_items(&self, index: usize) -> &[RadialItem] {
        self.items.get(index).map_or(&[], RadialItem::fan)
    }

    pub(super) fn folder(&self, index: usize) -> Folder {
        Folder { index, count: self.items.len(), of: self.fan_items(index).len() }
    }

    /// Whether item `index` is an enabled folder with a fan to open.
    pub(super) fn opens(&self, index: usize) -> bool {
        self.items.get(index).is_some_and(|item| item.enabled) && !self.fan_items(index).is_empty()
    }

    /// Whether the ring has a folder that opens.
    pub(super) fn has_folder(&self) -> bool {
        (0..self.items.len()).any(|at| self.opens(at))
    }

    /// Opens the fan of item `index`. With `enter` its first enabled item is the one the next Enter picks, unless one is
    /// already.
    pub(super) fn open_fan(&self, memory: &mut RingMemory, index: usize, enter: bool) {
        if !self.opens(index) {
            return;
        }
        if memory.fan != Some(index) {
            memory.close_fan();
            memory.fan = Some(index);
            memory.fan_ids = self.fan_items(index).iter().map(|item| item.id.clone()).collect();
            memory.aim_from = memory.pointer.filter(|_| memory.hovered == Some(Target::Ring(index)));
        }
        memory.highlight = Some(index);
        memory.spend_rest();
        if enter && memory.inner.is_none() {
            memory.inner = step_to(self.fan_items(index), None, true);
        }
    }

    /// Whether item `at` of the open fan is enabled and holds the command it was drawn with.
    pub(super) fn fan_live(&self, memory: &RingMemory, at: usize) -> bool {
        let item = memory.fan.and_then(|folder| self.fan_items(folder).get(at));
        item.is_some_and(|item| item.enabled && memory.fan_ids.get(at) == Some(&item.id))
    }

    /// Closes a fan whose folder the app disabled, emptied or replaced (`same` says the slot still holds the command it
    /// was drawn with), and hands the highlight on from an item in it that the app disabled. Returns whether it did.
    pub(super) fn keep_fan(&self, memory: &mut RingMemory, same: impl Fn(usize) -> bool) -> bool {
        let Some(folder) = memory.fan else { return false };
        if !self.opens(folder) || !same(folder) {
            let inside = memory.inner.is_some();
            memory.close_fan();
            return inside;
        }
        let items = self.fan_items(folder);
        let Some(at) = memory.inner.filter(|at| items.get(*at).is_none_or(|item| !item.enabled)) else { return false };
        memory.inner = step_to(items, Some(at.min(items.len() - 1)), true);
        true
    }

    /// The screen position `at` from the drawn center, as in a left-to-right layout.
    pub(super) fn offset(&self, cx: &Cx<'_, Self>, at: Pos2) -> Vec2 {
        let to_layer = cx.core.ctx.layer_transform_to_global(cx.response.layer_id).unwrap_or_default().inverse();
        mirrored(to_layer * at - self.middle(cx.rect), cx.flow.is_rtl())
    }

    /// The item of the open fan at the screen position `at`, enabled or not.
    pub(super) fn fan_at(&self, cx: &Cx<'_, Self>, memory: &RingMemory, at: Pos2) -> Option<(usize, f32)> {
        let folder = self.folder(memory.fan?);
        nearest(self.offset(cx, at), self.target_radius(cx), (0..folder.of).map(|item| (item, self.size.fan_offset(folder, item))))
    }

    /// The item of the ring at the screen position `at`, enabled or not.
    fn ring_at(&self, cx: &Cx<'_, Self>, at: Pos2) -> Option<usize> {
        let count = self.items.len();
        let places = (0..count).map(|item| (item, slot_direction(item, count) * self.size.ring_radius()));
        nearest(self.offset(cx, at), self.target_radius(cx), places).map(|(item, _)| item)
    }

    /// Follows the pointer to `at` while a fan is open: the fan closes when the pointer goes to the middle or to another
    /// item of the ring, unless the pointer only crosses that item on its way to the fan.
    pub(super) fn follow_fan(&self, cx: &Cx<'_, Self>, memory: &mut RingMemory, at: Pos2) {
        let Some(index) = memory.fan.filter(|_| memory.pointer != Some(at)) else { return };
        let folder = self.folder(index);
        let offset = self.offset(cx, at);
        let item = self.ring_at(cx, at);
        memory.crossed = None;
        if self.size.in_fan(folder, offset) || self.fan_at(cx, memory, at).is_some() || item == Some(index) {
            memory.aim_from = Some(at);
        } else if offset.length() <= self.size.inner_radius() {
            memory.close_fan();
        } else if let Some(item) = item {
            let before = memory.pointer.unwrap_or(at);
            let heads = memory.aim_from.is_some_and(|from| self.size.heads_for_fan(folder, self.offset(cx, from), self.offset(cx, before), offset));
            if heads {
                memory.crossed = Some((item, frame::clock(&cx.core.ctx)));
            } else {
                memory.close_fan();
            }
        }
    }

    /// Starts the rest of a pointer that came onto `hovered`, when that is a folder, and ends it when the pointer left.
    pub(super) fn follow_rest(&self, cx: &Cx<'_, Self>, memory: &mut RingMemory, hovered: Option<Target>) {
        match hovered {
            Some(Target::Ring(at)) if memory.crossed.is_none() && self.opens(at) => {
                if memory.rest.is_none_or(|(resting, _)| resting != at) {
                    memory.rest = Some((at, frame::clock(&cx.core.ctx)));
                }
            }
            _ => memory.rest = None,
        }
    }

    /// Opens the fan of the folder the pointer has been on for a moment, and lets an item the pointer crossed on its way
    /// to the fan take over when the pointer stays on it.
    pub(super) fn apply_rests(&self, cx: &Cx<'_, Self>, memory: &mut RingMemory) {
        if memory.capture.is_some() {
            return;
        }
        let ctx = &cx.core.ctx;
        let now = frame::clock(ctx);
        if let Some((at, since)) = memory.crossed {
            if now - since >= AIM_REST {
                memory.close_fan();
                if self.items.get(at).is_some_and(|item| item.enabled) {
                    memory.light(Target::Ring(at));
                    memory.keyed = false;
                }
                memory.rest = None;
                self.follow_rest(cx, memory, Some(Target::Ring(at)));
            } else {
                frame::request_repaint_after(ctx, AIM_REST - (now - since));
            }
        }
        if let Some((at, since)) = memory.rest.filter(|(_, since)| since.is_finite()) {
            if now - since >= OPEN_REST {
                self.open_fan(memory, at, false);
            } else {
                frame::request_repaint_after(ctx, OPEN_REST - (now - since));
            }
        }
    }

    /// Whether an arrow that points toward `toward` points outward from the highlighted folder: then it opens the fan.
    /// `next` is the item the arrow would move the highlight to.
    pub(super) fn points_out(&self, memory: &RingMemory, toward: Vec2, next: Option<usize>) -> Option<usize> {
        let at = memory.highlight.filter(|at| self.opens(*at))?;
        let outward = toward.normalized().dot(slot_direction(at, self.items.len()));
        (outward > OUTWARD || (next == Some(at) && outward > LEAST_SHARE)).then_some(at)
    }

    /// Applies an arrow to the open fan of item `index`: the arrow toward the middle closes the fan, and the others step
    /// through its items the way they point.
    pub(super) fn move_in_fan(&self, memory: &mut RingMemory, index: usize, mv: NavMove) {
        let Some(arrow) = arrow_direction(mv) else { return };
        let out = slot_direction(index, self.items.len());
        let clockwise = arrow.dot(vec2(-out.y, out.x));
        if arrow.dot(out) < INWARD {
            memory.close_fan();
        } else if clockwise.abs() > LEAST_SHARE || memory.inner.is_none() {
            memory.inner = step_to(self.fan_items(index), memory.inner, clockwise > -0.01);
        }
    }
}
