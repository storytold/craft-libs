//! Box geometry of transform boxes: where the box goes when a part of it is dragged, and the
//! options bar's reading of it. Pure functions in document units; the overlays map them to the
//! screen.
//!
//! The rules are PhotoCraft's (Photoshop CC): a corner scales proportionally about the opposite
//! corner in the box's own frame, ⇧ frees the proportions, ⌥ scales about the reference point,
//! ⌘ distorts a corner or skews an edge, ⌘⌥⇧ on a corner adds perspective, a drag outside the box
//! rotates about the reference point. [`BoxRules`] picks Edit › Transform's mode, the legacy (or
//! DesignCraft and VectorCraft) scaling rule and what the box's content refuses.

use craft_keymap::Mods;
use kurbo::{Affine, Point, Rect, Vec2};

use super::lock::{Directions, lock_direction};
use crate::anchor::Anchor9;

/// The skew fields' reach in degrees: a skew of ±90° would flatten the box (PhotoCraft's).
pub const SKEW_LIMIT: f64 = 89.0;

/// A transform box: its four corners clockwise from the top left (as the box was before any
/// transform) and its reference point, in document space.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct BoxState {
    /// The four corners, clockwise from the top left.
    pub quad: [Point; 4],
    /// The reference point.
    pub pivot: Point,
}

/// A part of a box under the pointer or picked from the keyboard. Edge `k` joins corners `k` and
/// `k + 1`: 0 top, 1 right, 2 bottom, 3 left.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum BoxPart {
    /// Corner `k`, clockwise from the top left.
    Corner(u8),
    /// Edge `k`, joining corners `k` and `k + 1`.
    Edge(u8),
    /// The reference point.
    Pivot,
    /// Inside the box.
    Inside,
    /// Outside the box.
    Outside,
}

impl BoxPart {
    /// The number a part is keyed by in a canvas control's part keys: 0 inside or outside, 1 to 4 the corners, 5 to
    /// 8 the edges, 9 the pivot.
    pub const fn index(self) -> u64 {
        match self {
            BoxPart::Inside | BoxPart::Outside => 0,
            BoxPart::Corner(i) => 1 + (i % 4) as u64,
            BoxPart::Edge(i) => 5 + (i % 4) as u64,
            BoxPart::Pivot => 9,
        }
    }

    /// The part keyed by `index`: the inverse of [`index`](Self::index), with 0 the inside.
    pub const fn from_index(index: u64) -> Option<BoxPart> {
        match index {
            0 => Some(BoxPart::Inside),
            1..=4 => Some(BoxPart::Corner((index - 1) as u8)),
            5..=8 => Some(BoxPart::Edge((index - 5) as u8)),
            9 => Some(BoxPart::Pivot),
            _ => None,
        }
    }
}

/// Edit › Transform's modes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum TransformMode {
    /// Free Transform: every gesture by its keys.
    #[default]
    Free,
    /// Corners and edges only scale (⌘ adds no distort or skew) and the outside does nothing: no
    /// rotating.
    Scale,
    /// Corners and edges turn the box about the reference point.
    Rotate,
    /// A corner moves alone along one of its edges; an edge slides along itself. No rotating.
    Skew,
    /// A corner moves alone; an edge moves with its two corners, where the content skews and the box is not distorted
    /// yet; the outside does nothing.
    Distort,
    /// A corner moves along one axis and its partner on that side the opposite way; an edge slides
    /// along itself, where the content skews and the box is not distorted yet.
    Perspective,
}

/// What a plain corner or edge drag does.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ScaleRule {
    /// PhotoCraft (Photoshop CC 2019 and later): corners and edges keep the proportions, ⇧ frees
    /// them.
    #[default]
    Proportional,
    /// PhotoCraft's Use Legacy Free Transform, DesignCraft and VectorCraft: corners stretch freely
    /// and ⇧ keeps the proportions; edges stretch their one axis.
    Free,
    /// Corners keep their proportions using the larger relative axis change; ⇧ frees them.
    LargerAxis,
    /// A shape or path bounds box: a corner scales by the projection of the drag on the anchor-corner diagonal,
    /// keeping the proportions; an edge stretches its one axis.
    Shape,
    /// A corner keeps the proportions and ⇧ frees them, as [`ScaleRule::Proportional`]; an edge stretches its one
    /// axis, as [`ScaleRule::Shape`]. The aspect link plays no part.
    Corners,
}

/// What the box's content allows. PhotoCraft: editable type refuses distort and perspective
/// (those drags scale, and Skew mode keeps it a parallelogram); Content-Aware Scale only scales
/// and moves.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct BoxAllow {
    /// Rotating is allowed.
    pub rotate: bool,
    /// Skewing is allowed.
    pub skew: bool,
    /// Distorting and perspective are allowed.
    pub distort: bool,
    /// Warping is allowed.
    pub warp: bool,
    /// Where distorting is refused, ⌘ on a corner in Free Transform shears: the whole side the drag mostly follows moves
    /// with the corner. Off, that drag scales, as a box shown only while ⌘ is held needs.
    pub corner_shear: bool,
}

impl BoxAllow {
    /// What the content allows: turning, skewing and distorting.
    pub const fn new(rotate: bool, skew: bool, distort: bool) -> Self {
        BoxAllow { rotate, skew, distort, warp: true, corner_shear: false }
    }

    /// Whether the content allows warping.
    pub const fn with_warp(mut self, warp: bool) -> Self {
        self.warp = warp;
        self
    }

    /// Whether ⌘ on a corner shears a box that refuses distorting ([`corner_shear`](Self::corner_shear)).
    #[must_use]
    pub const fn with_corner_shear(mut self, shear: bool) -> Self {
        self.corner_shear = shear;
        self
    }
}

impl Default for BoxAllow {
    fn default() -> Self {
        BoxAllow { rotate: true, skew: true, distort: true, warp: true, corner_shear: false }
    }
}

/// What a drag of a box part does ([`BoxRules::drag_kind`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum BoxDrag {
    /// Moves the box (a ⇧ move keeps to eight directions).
    Move,
    /// Moves the reference point.
    Pivot,
    /// Turns the box about its reference point (⇧ snaps the turn to the rotate step).
    Rotate,
    /// Scales the box from a corner or an edge.
    Scale,
    /// Moves one corner freely; its neighbour goes along where the content [shears](BoxAllow::corner_shear) instead.
    Distort,
    /// Moves a corner along its dominant axis and its neighbour the opposite way.
    Perspective,
    /// Slides an edge along itself (Skew mode) or with its two corners (⌘ on an edge).
    Skew,
    /// Skew mode on a corner: the corner slides along one of its two edges.
    SlideCorner,
}

/// What a drag of `part` does in `mode` with `mods` already through [`BoxRules::drag_modifiers`].
fn resolve_kind(mode: TransformMode, part: BoxPart, mods: Mods) -> BoxDrag {
    match (mode, part) {
        (TransformMode::Skew, BoxPart::Corner(i)) if i < 4 => BoxDrag::SlideCorner,
        (TransformMode::Rotate, BoxPart::Corner(_) | BoxPart::Edge(_)) => BoxDrag::Rotate,
        (TransformMode::Skew, BoxPart::Edge(_)) => BoxDrag::Skew,
        _ => {
            let mods = mode_mods(mode, part, mods);
            match part {
                BoxPart::Inside => BoxDrag::Move,
                BoxPart::Pivot => BoxDrag::Pivot,
                BoxPart::Outside => BoxDrag::Rotate,
                BoxPart::Corner(_) if mods.cmd && mods.alt && mods.shift => BoxDrag::Perspective,
                BoxPart::Corner(_) if mods.cmd => BoxDrag::Distort,
                BoxPart::Edge(_) if mods.cmd => BoxDrag::Skew,
                BoxPart::Corner(_) | BoxPart::Edge(_) => BoxDrag::Scale,
            }
        }
    }
}

/// What a scale drag keeps still.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum ScaleOrigin {
    /// The corner or edge opposite the handle; ⌥ scales about the reference point.
    #[default]
    Opposite,
    /// The reference point; ⌥ scales about the opposite corner or edge.
    Reference,
}

/// How drags change a box.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct BoxRules {
    /// The transform mode the options bar selects.
    pub mode: TransformMode,
    /// How corner and edge drags scale.
    pub scale: ScaleRule,
    /// The options bar's aspect link. Off, plain corner and edge drags stretch and ⇧ keeps the
    /// proportions, as [`ScaleRule::Free`] does.
    pub aspect_linked: bool,
    /// What the content allows.
    pub allow: BoxAllow,
    /// The angle ⇧ snaps a rotation to, in degrees (PhotoCraft 15; DesignCraft and VectorCraft
    /// 45).
    pub rotate_step: f64,
    /// The smallest side a scale drag leaves, in document units; 0 sets no minimum. A positive
    /// minimum keeps a scale drag from flipping the box, and a side already shorter than it at
    /// the press keeps its length as its floor, so a click changes nothing.
    pub min_side: f64,
    /// Which handles the box shows and takes keys and drags for.
    pub handles: BoxHandles,
    /// How far either side of a side's line a press grabs that side, in screen points, along the whole side and as
    /// far past its ends: a paragraph frame whose edges rewrap it. Inside the box the band reaches at most a quarter of
    /// the way across, so a narrow box keeps its middle. 0, the default, leaves each side its band outside the box.
    pub edge_band: f32,
    /// What a scale drag keeps still.
    pub scale_origin: ScaleOrigin,
}

/// Which handles of a box are shown.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum BoxHandles {
    /// The four corners and the four sides.
    #[default]
    All,
    /// The four corners.
    Corners,
    /// The right and left sides.
    Sides,
}

impl Default for BoxRules {
    fn default() -> Self {
        BoxRules {
            mode: TransformMode::Free,
            scale: ScaleRule::Proportional,
            aspect_linked: true,
            allow: BoxAllow::default(),
            rotate_step: 15.0,
            min_side: 0.0,
            handles: BoxHandles::default(),
            edge_band: 0.0,
            scale_origin: ScaleOrigin::Opposite,
        }
    }
}

impl BoxRules {
    /// The rules of `mode` with the default scale rule, a linked aspect, everything allowed and
    /// a 15 degree rotation step.
    pub fn in_mode(mode: TransformMode) -> BoxRules {
        BoxRules { mode, ..BoxRules::default() }
    }

    /// The rules with `scale` as the plain corner and edge drag rule.
    pub fn with_scale(mut self, scale: ScaleRule) -> BoxRules {
        self.scale = scale;
        self
    }

    /// The rules with `origin` as what a scale drag keeps still.
    #[must_use]
    pub fn with_scale_origin(mut self, origin: ScaleOrigin) -> BoxRules {
        self.scale_origin = origin;
        self
    }

    /// The rules with the options bar's aspect link on or off.
    pub fn with_aspect_linked(mut self, linked: bool) -> BoxRules {
        self.aspect_linked = linked;
        self
    }

    /// The rules with `allow` as what the content permits.
    pub fn with_allow(mut self, allow: BoxAllow) -> BoxRules {
        self.allow = allow;
        self
    }

    /// The rules with `side` as the minimum side of a scaled box, in document units.
    pub fn with_min_side(mut self, side: f64) -> BoxRules {
        self.min_side = side;
        self
    }

    /// The rules with `handles` as the handles the box shows.
    pub fn with_handles(mut self, handles: BoxHandles) -> BoxRules {
        self.handles = handles;
        self
    }

    /// The rules with each side grabbed within `points` of its line ([`edge_band`](Self::edge_band)).
    pub fn with_edge_band(mut self, points: f32) -> BoxRules {
        self.edge_band = points;
        self
    }

    /// Whether the box shows `part`: `Corners` shows the four corners and no side, `Sides` the right and left sides
    /// and no corner. The inside, the outside and the reference point always show.
    pub fn shows(&self, part: BoxPart) -> bool {
        match (self.handles, part) {
            (BoxHandles::Corners, BoxPart::Edge(_)) | (BoxHandles::Sides, BoxPart::Corner(_)) => false,
            (BoxHandles::Sides, BoxPart::Edge(k)) => k % 2 == 1,
            _ => true,
        }
    }

    /// The mode drags follow: a mode the content refuses scales as Free Transform does.
    pub fn effective_mode(&self) -> TransformMode {
        let refused = match self.mode {
            TransformMode::Free | TransformMode::Scale => false,
            TransformMode::Rotate => !self.allow.rotate,
            TransformMode::Skew => !self.allow.skew,
            TransformMode::Distort | TransformMode::Perspective => !self.allow.distort,
        };
        if refused { TransformMode::Free } else { self.mode }
    }

    /// The mode a drag of `part` follows: a Perspective side over content that refuses skewing scales as Free Transform
    /// does.
    fn part_mode(&self, part: BoxPart) -> TransformMode {
        match (self.effective_mode(), part) {
            (TransformMode::Perspective, BoxPart::Edge(_)) if !self.allow.skew => TransformMode::Free,
            (mode, _) => mode,
        }
    }

    /// Whether a drag of `part` changes the box: in Distort, Scale and Skew everything but the outside, a Distort side
    /// only where skewing is allowed; the outside only where rotating is allowed; and never a handle the box does not
    /// [show](Self::shows). A click outside a refused zone still applies the box (the transform box declares the
    /// outside for clicks).
    pub fn allows(&self, part: BoxPart) -> bool {
        let by_mode = match self.effective_mode() {
            TransformMode::Distort if matches!(part, BoxPart::Edge(_)) => self.allow.skew,
            TransformMode::Distort | TransformMode::Scale | TransformMode::Skew => part != BoxPart::Outside,
            _ => true,
        };
        by_mode && (self.allow.rotate || part != BoxPart::Outside) && self.shows(part)
    }

    /// Whether a ⌘ corner drag shears the box instead of distorting it: in Free Transform, with neither ⇧ nor ⌥, over
    /// content that refuses distorting, allows skewing and asks for it ([`BoxAllow::corner_shear`]).
    fn shears_corner(&self, mods: Mods) -> bool {
        let BoxAllow { skew, distort, corner_shear, .. } = self.allow;
        corner_shear && skew && !distort && self.effective_mode() == TransformMode::Free && mods.cmd && !mods.shift && !mods.alt
    }

    /// The modifiers a drag of `part` acts on, from the keys held: ⌘ is dropped on a corner or
    /// edge the content refuses to distort or skew (a corner that [shears](Self::shears_corner) keeps it), the legacy scale rule ([`ScaleRule::Free`])
    /// or an unlinked aspect ratio turns ⇧ over on corners and edges, the shape rule
    /// ([`ScaleRule::Shape`]) sets ⇧ by the part alone, and the corners rule ([`ScaleRule::Corners`]) sets ⇧ on
    /// edges only. Mode keys ([`TransformMode::Distort`],
    /// [`TransformMode::Perspective`]) are not added here: they are part of
    /// [`drag_kind`](Self::drag_kind). [`drag`] acts on these modifiers.
    fn drag_modifiers(&self, part: BoxPart, mods: Mods) -> Mods {
        let mut mods = mods;
        // ⌘-drags the content or Scale mode refuses scale like plain drags, ⌥ and ⇧ keeping their meaning.
        let scale_mode = self.effective_mode() == TransformMode::Scale;
        match part {
            BoxPart::Corner(_) if scale_mode || !(self.allow.distort || self.shears_corner(mods)) => mods.cmd = false,
            BoxPart::Edge(_) if scale_mode || !self.allow.skew => mods.cmd = false,
            _ => {}
        }
        match self.scale {
            ScaleRule::Shape => shape_mods(part, mods),
            ScaleRule::Corners => corners_mods(part, mods),
            scale => {
                let legacy = scale == ScaleRule::Free;
                legacy_mods(legacy, part, unlinked_mods(!self.aspect_linked, legacy, part, mods))
            }
        }
    }

    /// The fixed point of a linked corner scale, if this gesture scales both axes together.
    pub fn proportional_corner_anchor(&self, state: &BoxState, part: BoxPart, mods: Mods) -> Option<Point> {
        let BoxPart::Corner(i) = part else { return None };
        let mods = self.drag_modifiers(part, mods);
        if !self.allows(part) || mods.shift || resolve_kind(self.effective_mode(), part, mods) != BoxDrag::Scale {
            return None;
        }
        Some(if self.scales_about_pivot(mods) { state.pivot } else { state.quad[(usize::from(i) + 2) % 4] })
    }

    fn scales_about_pivot(&self, mods: Mods) -> bool {
        (self.scale_origin == ScaleOrigin::Reference) != mods.alt
    }

    /// What a drag of `part` with `mods` held (as the host has them, before
    /// `drag_modifiers`) does to the box, or `None` where the rules
    /// refuse the part ([`allows`](Self::allows)). [`drag`] acts on this kind.
    pub fn drag_kind(&self, part: BoxPart, mods: Mods) -> Option<BoxDrag> {
        self.allows(part).then(|| resolve_kind(self.part_mode(part), part, self.drag_modifiers(part, mods)))
    }
}

/// The box after dragging `part` from `from` to `to` (document points) with `mods` held, from the
/// box at the press, `start`. `last` is the box this drag gave last (`start` on its first move):
/// a ⇧ move inside keeps its locked direction until the pointer is clearly nearer another one.
/// ⌘ is `Mods::cmd` (Ctrl off macOS). A part `rules` refuse leaves `last` as it is.
pub fn drag(start: &BoxState, last: &BoxState, part: BoxPart, from: Point, to: Point, mods: Mods, rules: &BoxRules) -> BoxState {
    if !rules.allows(part) {
        return *last;
    }
    let mods = rules.drag_modifiers(part, mods);
    let g = Gesture { part, start: from, quad0: start.quad, pivot0: start.pivot, last: last.quad[0] - start.quad[0] };
    apply_mode_drag(&g, to, rules, mods)
}

/// The [`ScaleRule::Corners`] rule: a corner keeps the keys as given, so it keeps the proportions and ⇧ frees them;
/// an edge stretches its one axis whatever ⇧ and the aspect link say. ⌘ gestures are left alone.
fn corners_mods(part: BoxPart, mut mods: Mods) -> Mods {
    if !mods.cmd && matches!(part, BoxPart::Edge(_)) {
        mods.shift = true;
    }
    mods
}

/// The shape bounds box's rule: a corner keeps the proportions along the diagonal and an edge
/// stretches its one axis, whatever ⇧ and the aspect link say. ⌘ gestures are left alone.
fn shape_mods(part: BoxPart, mut mods: Mods) -> Mods {
    if !mods.cmd {
        match part {
            BoxPart::Corner(_) => mods.shift = false,
            BoxPart::Edge(_) => mods.shift = true,
            _ => {}
        }
    }
    mods
}

/// The legacy rule: corner drags stretch freely and ⇧ keeps the proportions, edge drags stretch
/// their one axis whatever the keys. ⌘ gestures are left alone.
fn legacy_mods(legacy: bool, part: BoxPart, mut mods: Mods) -> Mods {
    if legacy && !mods.cmd {
        match part {
            BoxPart::Corner(_) => mods.shift = !mods.shift,
            BoxPart::Edge(_) => mods.shift = true,
            _ => {}
        }
    }
    mods
}

/// The aspect link turned off: corner and edge drags stretch and ⇧ keeps the proportions. The
/// legacy rule already works that way, so it is left alone there.
fn unlinked_mods(unlinked: bool, legacy: bool, part: BoxPart, mut mods: Mods) -> Mods {
    if unlinked && !legacy && !mods.cmd && matches!(part, BoxPart::Corner(_) | BoxPart::Edge(_)) {
        mods.shift = !mods.shift;
    }
    mods
}

/// Distort and Perspective: a corner or edge drag acts as if that gesture's keys were held.
fn mode_mods(mode: TransformMode, part: BoxPart, mut mods: Mods) -> Mods {
    match (mode, part) {
        (TransformMode::Distort, BoxPart::Corner(_)) => mods.cmd = true,
        (TransformMode::Perspective, BoxPart::Corner(_)) => {
            mods.cmd = true;
            mods.alt = true;
            mods.shift = true;
        }
        // A side moves with its two corners: freely in Distort, along itself in Perspective.
        (TransformMode::Distort, BoxPart::Edge(_)) => {
            mods.cmd = true;
            mods.shift = false;
        }
        (TransformMode::Perspective, BoxPart::Edge(_)) => {
            mods.cmd = true;
            mods.shift = true;
        }
        _ => {}
    }
    mods
}

/// One drag: the part, the press and the box there, and the inside move the drag gave last.
#[derive(Clone, Copy)]
struct Gesture {
    part: BoxPart,
    start: Point,
    quad0: [Point; 4],
    pivot0: Point,
    last: Vec2,
}

/// A drag in the rules' effective mode. Content that refuses distorting stays a parallelogram
/// (editable type), so a Skew corner slides its whole edge.
fn apply_mode_drag(g: &Gesture, p: Point, rules: &BoxRules, mut mods: Mods) -> BoxState {
    let (mode, parallel) = (rules.part_mode(g.part), !rules.allow.distort);
    // Distort and Perspective move a side as a skew only on a box not distorted yet.
    let plain_side = matches!(g.part, BoxPart::Edge(_)) && !BoxState::new(g.quad0, g.pivot0).is_parallelogram();
    match (resolve_kind(mode, g.part, mods), g.part) {
        // A corner moves alone along one of its two edges, whichever the drag mostly follows; ⌥
        // moves the opposite corner the other way.
        (BoxDrag::SlideCorner, BoxPart::Corner(i)) => {
            let (i, q0) = (usize::from(i), g.quad0);
            let (partner, m) = followed_side(&q0, i, p - g.start);
            let moved: &[usize] = if parallel { &[i, partner] } else { &[i] };
            let mut q = q0;
            for (k, corner) in q.iter_mut().enumerate() {
                let sign = if moved.contains(&k) {
                    1.0
                } else if mods.alt && (parallel || k == (i + 2) % 4) {
                    -1.0
                } else {
                    continue;
                };
                *corner = q0[k] + m * sign;
            }
            let quad = keep_convex(q0, q);
            BoxState { quad, pivot: carry_pivot(q0, quad, g.pivot0) }
        }
        // Corners and edges turn the box as the outside does.
        (BoxDrag::Rotate, BoxPart::Corner(_) | BoxPart::Edge(_)) => {
            let g = Gesture { part: BoxPart::Outside, ..*g };
            apply_drag(&g, p, mods, rules)
        }
        // An edge slides only along itself.
        (BoxDrag::Skew, BoxPart::Edge(_)) if mode == TransformMode::Skew => {
            mods.cmd = true;
            mods.shift = true;
            apply_drag(g, p, mods, rules)
        }
        // Otherwise a Distort side does nothing and a Perspective side acts on the keys held alone.
        (_, BoxPart::Edge(_)) if plain_side && mode == TransformMode::Distort => BoxState { quad: g.quad0, pivot: g.pivot0 },
        _ if plain_side => apply_drag(g, p, mods, rules),
        _ => apply_drag(g, p, mode_mods(mode, g.part, mods), rules),
    }
}

/// Which of corner `i`'s two sides the drag `d` mostly follows: the corner at that side's other end, and the drag's run
/// along the side. A tie follows the top or bottom side.
fn followed_side(quad: &[Point; 4], i: usize, d: Vec2) -> (usize, Vec2) {
    let along = |j: usize| {
        let e = quad[i] - quad[j];
        let l = e.hypot();
        let u = if l > 0.0 { e / l } else { Vec2::ZERO };
        u * d.dot(u)
    };
    // The neighbour along the top or bottom side, and along the left or right one.
    let (hn, vn) = ([1, 0, 3, 2][i], [3, 2, 1, 0][i]);
    let (h, v) = (along(hn), along(vn));
    if h.hypot() >= v.hypot() { (hn, h) } else { (vn, v) }
}

fn apply_drag(g: &Gesture, p: Point, mods: Mods, rules: &BoxRules) -> BoxState {
    let d = p - g.start;
    let (q0, c) = (g.quad0, g.pivot0);
    match g.part {
        BoxPart::Inside => {
            let d = if mods.shift { lock_direction(d, Some(g.last), Directions::Eight) } else { d };
            BoxState { quad: q0.map(|q| q + d), pivot: c + d }
        }
        BoxPart::Pivot => BoxState { quad: q0, pivot: p },
        BoxPart::Outside => {
            let a0 = (g.start - c).atan2();
            let a1 = (p - c).atan2();
            let mut da = a1 - a0;
            if mods.shift && rules.rotate_step > 0.0 {
                // Snap the turn of this drag; the angle the box started at is kept.
                let step = rules.rotate_step.to_radians();
                da = (da / step).round() * step;
            }
            let turn = Affine::rotate_about(da, c);
            BoxState { quad: q0.map(|q| turn * q), pivot: c }
        }
        BoxPart::Corner(i) if mods.cmd && mods.alt && mods.shift => {
            // Perspective: the corner moves along the dominant axis and the corner sharing that
            // side moves the opposite way.
            let i = usize::from(i) % 4;
            let horizontal = d.x.abs() >= d.y.abs();
            let j = match (i, horizontal) {
                (0, true) => 1,
                (1, true) => 0,
                (2, true) => 3,
                (3, true) => 2,
                (0, false) => 3,
                (3, false) => 0,
                (1, false) => 2,
                _ => 1,
            };
            let m = if horizontal { Vec2::new(d.x, 0.0) } else { Vec2::new(0.0, d.y) };
            let mut q = q0;
            q[i] = q0[i] + m;
            q[j] = q0[j] - m;
            let quad = keep_convex(q0, q);
            BoxState { quad, pivot: carry_pivot(q0, quad, c) }
        }
        BoxPart::Corner(i) if rules.shears_corner(mods) => {
            // The corner follows the pointer and the side the drag mostly follows goes along whole, so the box stays a
            // parallelogram: a skew and a scale about the opposite side.
            let i = usize::from(i) % 4;
            let (partner, _) = followed_side(&q0, i, d);
            let mut quad = q0;
            quad[i] += d;
            quad[partner] += d;
            BoxState { quad, pivot: carry_pivot(q0, quad, c) }
        }
        BoxPart::Corner(i) if mods.cmd => {
            // Distort: the corner moves freely, up to where the box would fold over.
            let mut q = q0;
            q[usize::from(i) % 4] += d;
            let quad = keep_convex(q0, q);
            BoxState { quad, pivot: carry_pivot(q0, quad, c) }
        }
        BoxPart::Edge(i) if mods.cmd => {
            // Skew: the edge's two corners move together (⇧: only along the edge); ⌥: the
            // opposite edge the other way.
            let (a, b) = (usize::from(i) % 4, (usize::from(i) + 1) % 4);
            let mut m = d;
            if mods.shift {
                let e = q0[b] - q0[a];
                let l2 = e.hypot2();
                m = if l2 > 0.0 { e * (d.dot(e) / l2) } else { Vec2::ZERO };
            }
            let mut quad = q0;
            quad[a] += m;
            quad[b] += m;
            if mods.alt {
                quad[(a + 2) % 4] -= m;
                quad[(a + 3) % 4] -= m;
            }
            if matches!(rules.effective_mode(), TransformMode::Distort | TransformMode::Perspective) {
                quad = keep_convex(q0, quad);
            }
            BoxState { quad, pivot: carry_pivot(q0, quad, c) }
        }
        BoxPart::Corner(_) | BoxPart::Edge(_) => {
            let about_pivot = rules.scales_about_pivot(mods);
            scale_drag(g, p, mods, about_pivot, rules.min_side, rules.scale == ScaleRule::LargerAxis).unwrap_or(BoxState { quad: q0, pivot: c })
        }
    }
}

/// A plain corner or edge drag: scaling in the box's own frame (the unit square through the
/// homography), so rotated and skewed boxes scale along their axes. A distorted box scaled about its reference point is
/// the exception: it scales in the document along the mean directions of its sides ([`scale_distorted`]). The grabbed
/// corner or edge moves by the drag, so a press beside it keeps its distance. A proportional corner follows
/// the pointer's projection on the diagonal, or the larger relative axis change when selected. Past the anchor
/// the factor turns negative and the box flips. Each scaled side keeps at least `min_side`
/// ([`scale_floor`]). `about_pivot` selects the reference point as anchor. A click without a drag leaves the box
/// unchanged. `None` for a collapsed box.
fn scale_drag(g: &Gesture, p: Point, mods: Mods, about_pivot: bool, min_side: f64, larger_axis: bool) -> Option<BoxState> {
    if about_pivot && !BoxState::new(g.quad0, g.pivot0).is_parallelogram() {
        return scale_distorted(g, p, mods, min_side, larger_axis);
    }
    let p = match g.part {
        BoxPart::Corner(i) => g.quad0[usize::from(i) % 4] + (p - g.start),
        BoxPart::Edge(i) => point_on_edge(&g.quad0, i, g.start) + (p - g.start),
        _ => p,
    };
    let h = Homography::unit_to_quad(g.quad0)?;
    let inv = h.inverse()?;
    let Point { x: u, y: v } = inv.apply(p);
    let Point { x: pu, y: pv } = inv.apply(g.pivot0);
    // Which sides of the unit box move: (u = 0, u = 1) and (v = 0, v = 1).
    let (mu, mv) = match g.part {
        BoxPart::Corner(0) => ((true, false), (true, false)),
        BoxPart::Corner(1) => ((false, true), (true, false)),
        BoxPart::Corner(2) => ((false, true), (false, true)),
        BoxPart::Corner(3) => ((true, false), (false, true)),
        BoxPart::Edge(0) => ((false, false), (true, false)),
        BoxPart::Edge(1) => ((false, true), (false, false)),
        BoxPart::Edge(2) => ((false, false), (false, true)),
        _ => ((true, false), (false, false)),
    };
    // Each axis scales by `k` about the opposite side or the reference point.
    // The dragged side moves by the drag from the point it was grabbed at.
    let axis = |moving: (bool, bool), at: f64, pivot: f64| -> (f64, f64) {
        if !moving.0 && !moving.1 {
            return (0.5, 1.0);
        }
        let handle = if moving.0 { 0.0 } else { 1.0 };
        let anchor = if about_pivot { pivot } else { 1.0 - handle };
        let d = handle - anchor;
        // A reference point on the dragged side leaves nothing to scale against.
        let k = if d.abs() > 1e-9 { (at - anchor) / d } else { 1.0 };
        (anchor, if k.is_finite() { k } else { 1.0 })
    };
    let (mut au, mut ku) = axis(mu, u, pu);
    let (mut av, mut kv) = axis(mv, v, pv);
    let (lo_u, lo_v) = (scale_floor(&g.quad0, 0, min_side), scale_floor(&g.quad0, 1, min_side));
    let corner = matches!(g.part, BoxPart::Corner(_));
    let moves_u = mu.0 || mu.1;
    if mods.shift {
        // The axes move independently, so each moved one keeps the minimum on its own.
        if moves_u {
            ku = ku.max(lo_u);
        }
        if mv.0 || mv.1 {
            kv = kv.max(lo_v);
        }
    } else if corner {
        // One factor holds both axes to the stricter floor, including on inward drags.
        let (hu, hv) = (if mu.0 { 0.0 } else { 1.0 }, if mv.0 { 0.0 } else { 1.0 });
        let a = h.apply(Point::new(au, av));
        let d = h.apply(Point::new(hu, hv)) - a;
        let len2 = d.hypot2();
        let k = if larger_axis {
            if (ku - 1.0).abs() > (kv - 1.0).abs() { ku } else { kv }
        } else if len2 > 1e-12 {
            let q = inv.apply(a + d * ((p - a).dot(d) / len2));
            if (hu - au).abs() >= (hv - av).abs() { (q.x - au) / (hu - au) } else { (q.y - av) / (hv - av) }
        } else {
            1.0
        };
        let k = if k.is_finite() { k } else { 1.0 };
        let k = k.max(lo_u.max(lo_v));
        (ku, kv) = (k, k);
    } else if moves_u {
        // An edge sets its own axis' scale and the other axis follows by the same factor about
        // the middle of the box or the reference point. Past the opposite edge only the dragged
        // axis flips. The follower takes the factor too, so both floors bound it.
        ku = ku.max(lo_u.max(lo_v));
        (av, kv) = (if about_pivot { pv } else { 0.5 }, ku.abs());
    } else {
        kv = kv.max(lo_u.max(lo_v));
        (au, ku) = (if about_pivot { pu } else { 0.5 }, kv.abs());
    }
    let r = [au - au * ku, av - av * kv, au + (1.0 - au) * ku, av + (1.0 - av) * kv];
    let at = |a: f64, b: f64| h.apply(Point::new(a, b));
    let quad = [at(r[0], r[1]), at(r[2], r[1]), at(r[2], r[3]), at(r[0], r[3])];
    // The reference point stays put when it is the anchor; otherwise it rides along.
    let pivot = if about_pivot { g.pivot0 } else { carry_pivot(g.quad0, quad, g.pivot0) };
    Some(BoxState { quad, pivot })
}

/// A [`scale_drag`] of a distorted box about its reference point: the box scales in the document
/// ([`scaled_along_sides`]), so the point keeps its place among the corners, and a proportional corner stays on the line
/// from it.
fn scale_distorted(g: &Gesture, p: Point, mods: Mods, min_side: f64, larger_axis: bool) -> Option<BoxState> {
    let q = &g.quad0;
    // Seen from the reference point, along the box's sides.
    let inverse = sides_frame(q, g.pivot0).map(|frame| frame.inverse());
    let local = |at: Point| inverse.map(|inverse| (inverse * at).to_vec2());
    // Opposite sides need not be parallel, so a side can lean against its axis. A reference point on its line leaves
    // nothing to scale against, though the side's middle or far corner is off the axis.
    let on_line = |side: usize| {
        let reach = rounding(q) + 1e-9 * q[side].distance(q[(side + 1) % 4]);
        point_on_edge(q, side as u8, g.pivot0).distance(g.pivot0) <= reach
    };
    let ratio = |to: f64, from: f64| if from.abs() > 1e-9 && (to / from).is_finite() { to / from } else { 1.0 };
    let (lo_u, lo_v) = (scale_floor(q, 0, min_side), scale_floor(q, 1, min_side));
    let lo = lo_u.max(lo_v);
    let (ku, kv) = match g.part {
        BoxPart::Corner(i) => {
            let i = usize::from(i) % 4;
            let corner = q[i];
            let to = corner + (p - g.start);
            if !mods.shift && !larger_axis {
                let arm = corner - g.pivot0;
                let k = ratio((to - g.pivot0).dot(arm), arm.hypot2()).max(lo);
                (k, k)
            } else {
                let (from, to) = (local(corner)?, local(to)?);
                // The corner's sides that run along each axis: 0 or 2, and 3 or 1.
                let (along_u, along_v) = (if i < 2 { 0 } else { 2 }, if i == 0 || i == 3 { 3 } else { 1 });
                let ku = if on_line(along_v) { 1.0 } else { ratio(to.x, from.x) };
                let kv = if on_line(along_u) { 1.0 } else { ratio(to.y, from.y) };
                if mods.shift {
                    (ku.max(lo_u), kv.max(lo_v))
                } else {
                    let k = if (ku - 1.0).abs() > (kv - 1.0).abs() { ku } else { kv }.max(lo);
                    (k, k)
                }
            }
        }
        BoxPart::Edge(i) => {
            let i = usize::from(i) % 4;
            if on_line(i) {
                return Some(BoxState { quad: *q, pivot: g.pivot0 });
            }
            // The middle of a side follows the pointer along its axis. Past the reference point only that axis flips.
            let middle = q[i].midpoint(q[(i + 1) % 4]);
            let (from, to) = (local(middle)?, local(middle + (p - g.start))?);
            if i % 2 == 0 {
                let k = ratio(to.y, from.y);
                if mods.shift { (1.0, k.max(lo_v)) } else { (k.max(lo).abs(), k.max(lo)) }
            } else {
                let k = ratio(to.x, from.x);
                if mods.shift { (k.max(lo_u), 1.0) } else { (k.max(lo), k.max(lo).abs()) }
            }
        }
        _ => return None,
    };
    let at = |t: f64| scaled_along_sides(q, g.pivot0, 1.0 + (ku - 1.0) * t, 1.0 + (kv - 1.0) * t);
    let mut quad = at(1.0)?;
    // Two factors shorten a side that lies along neither axis by more than the floor of one allows. Then the scale stops
    // where the first side reaches the minimum; a side already shorter keeps its length.
    let sides = |q: &[Point; 4]| -> [f64; 4] { std::array::from_fn(|k| q[k].distance(q[(k + 1) % 4])) };
    let least = sides(q).map(|side| side.min(min_side) * (1.0 - 1e-9));
    let long_enough = |quad: &[Point; 4]| sides(quad).iter().zip(least).all(|(side, least)| *side >= least);
    if min_side > 0.0 && !long_enough(&quad) {
        let (mut lo, mut hi) = (0.0, 1.0);
        for _ in 0..40 {
            let mid = (lo + hi) / 2.0;
            if long_enough(&at(mid)?) {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        quad = at(lo)?;
    }
    Some(BoxState { quad, pivot: g.pivot0 })
}

/// The frame of `quad` with its origin at `at`: one axis is the mean of its top and bottom, the other of its left and
/// right, so seen from the centre the middles of the sides lie on the axes. `None` for a collapsed box.
fn sides_frame(q: &[Point; 4], at: Point) -> Option<Affine> {
    let x = ((q[1] - q[0]) + (q[2] - q[3])) / 2.0;
    let y = ((q[3] - q[0]) + (q[2] - q[1])) / 2.0;
    (x.cross(y).abs() >= 1e-12).then(|| Affine::new([x.x, x.y, y.x, y.y, at.x, at.y]))
}

/// `quad` scaled about `at` by `ku` and `kv` along the mean directions of its sides: with two equal factors
/// the same shape at another size, whatever its sides. `None` for a box whose sides have no two mean directions.
fn scaled_along_sides(quad: &[Point; 4], at: Point, ku: f64, kv: f64) -> Option<[Point; 4]> {
    let scaled = if ku == kv {
        quad.map(|q| at + (q - at) * ku)
    } else {
        let frame = sides_frame(quad, at)?;
        let map = frame * Affine::scale_non_uniform(ku, kv) * frame.inverse();
        quad.map(|q| map * q)
    };
    scaled.iter().all(|q| q.is_finite()).then_some(scaled)
}

/// The point of `quad`'s edge `i` (its line, past the corners too) nearest to `p`: what a press beside the edge took
/// hold of. A press on the edge is its own point.
fn point_on_edge(quad: &[Point; 4], i: u8, p: Point) -> Point {
    let a = quad[usize::from(i) % 4];
    let along = quad[(usize::from(i) + 1) % 4] - a;
    let len2 = along.hypot2();
    if len2 > 1e-12 { a + along * ((p - a).dot(along) / len2) } else { a }
}

/// The smallest factor a scale drag may give `quad`'s `axis` (0: u, 1: v) so its sides along that
/// axis keep `min_side`: `min_side` over the shorter of the two (for u the edges 0–1 and 3–2, for
/// v 1–2 and 0–3), since the shorter one reaches the minimum first. At most 1, so a side already
/// shorter than the minimum keeps its length and a click changes nothing; −∞ with no minimum.
fn scale_floor(quad: &[Point; 4], axis: usize, min_side: f64) -> f64 {
    if min_side > 0.0 {
        let ((a0, a1), (b0, b1)) = if axis == 0 { ((0, 1), (3, 2)) } else { ((1, 2), (0, 3)) };
        let (a, b) = ((quad[a1] - quad[a0]).hypot(), (quad[b1] - quad[b0]).hypot());
        // A side collapsed to a point can never reach the minimum: the other side stands in.
        let side = if a.min(b) > 1e-12 { a.min(b) } else { a.max(b) };
        if side > 1e-12 {
            return (min_side / side).min(1.0);
        }
    }
    f64::NEG_INFINITY
}

/// The turn at each corner of a quad: all of one sign for a convex quad, mixed for a concave or
/// self-intersecting one.
fn turns(q: &[Point; 4]) -> [f64; 4] {
    std::array::from_fn(|k| (q[(k + 1) % 4] - q[k]).cross(q[(k + 2) % 4] - q[(k + 1) % 4]))
}

/// Whether `q` is convex with the orientation `sign`, every corner turning by more than `min_turn`.
fn convex(q: &[Point; 4], sign: f64, min_turn: f64) -> bool {
    turns(q).iter().all(|t| t * sign > min_turn)
}

/// Distort and Perspective stop a corner where the box would turn concave or fold over itself:
/// the result goes from `from` towards `to` as far as the quad stays convex. A box that is not
/// convex to begin with is left free.
fn keep_convex(from: [Point; 4], to: [Point; 4]) -> [Point; 4] {
    let t0 = turns(&from);
    let sign = t0[0].signum();
    // A thousandth of the starting box's smallest turn, so the stop is short of flat.
    let min_turn = t0.iter().map(|t| t.abs()).fold(f64::INFINITY, f64::min) * 1e-3;
    if !(min_turn.is_finite() && min_turn > 0.0 && convex(&from, sign, 0.0)) || convex(&to, sign, min_turn) {
        return to;
    }
    let lerp = |t: f64| -> [Point; 4] { std::array::from_fn(|k| from[k].lerp(to[k], t)) };
    let (mut lo, mut hi) = (0.0f64, 1.0f64);
    for _ in 0..40 {
        let mid = (lo + hi) / 2.0;
        if convex(&lerp(mid), sign, min_turn) {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    lerp(lo)
}

/// The centre of a box: the mean of its four corners. On a distorted box that is not where the diagonals cross.
fn centre(quad: &[Point; 4]) -> Point {
    quad[0].midpoint(quad[2]).midpoint(quad[1].midpoint(quad[3]))
}

/// How far rounding can put a difference of two corners of `quad` off, where the box lies.
fn rounding(quad: &[Point; 4]) -> f64 {
    quad.iter().flat_map(|p| [p.x, p.y]).fold(0.0f64, |m, v| m.max(v.abs())) * 16.0 * f64::EPSILON
}

/// Whether `p` is the box's [`centre`], within rounding. The reach is measured by the nearest of the box's other eight
/// points, so that on a thin box the reference point on a long edge is not taken for it.
fn is_centre(quad: &[Point; 4], p: Point) -> bool {
    let c = centre(quad);
    let state = BoxState::new(*quad, p);
    let others = Anchor9::ALL.into_iter().filter(|&at| at != Anchor9::Centre);
    let nearest = others.map(|at| state.point_at(at).distance(c)).fold(f64::INFINITY, f64::min);
    // Rounding may not reach half way to the nearest point, or a far-off thin box takes its edge point for the centre.
    let slack = if nearest > 0.0 { rounding(quad).min(nearest / 2.0) } else { rounding(quad) };
    p.distance(c) <= nearest * 1e-6 + slack
}

/// Where the reference point lands when a drag takes the box from `quad0` to `quad`: one on a corner, in the middle of an
/// edge or in the [`centre`] goes with that place, one anywhere else stays where it is in the document.
fn carry_pivot(quad0: [Point; 4], quad: [Point; 4], pivot0: Point) -> Point {
    // On a box without height or width several places are one point; the centre is where it starts.
    if is_centre(&quad0, pivot0) {
        return centre(&quad);
    }
    let start = BoxState::new(quad0, pivot0);
    let Some(place) = start.anchor_of_pivot() else { return pivot0 };
    // A point a little beside its place stays as far beside it.
    pivot0 + (BoxState::new(quad, pivot0).point_at(place) - start.point_at(place))
}

/// The factor that takes a side reading `now` to `to`: 1 for a side that keeps its reading or reads no length.
fn ratio(to: f64, now: f64) -> f64 {
    if to == now || lacks_length(now) { 1.0 } else { to / now }
}

/// Whether `v`, a side of the box before the transform or a side's scale factor, is too small to scale.
fn lacks_length(v: f64) -> bool {
    v.abs() < 1e-9
}

/// `v`, kept off zero with its sign: a divisor for a W or H scale that may be negative.
fn nonzero(v: f64) -> f64 {
    if v.abs() < 1e-9 { 1e-9f64.copysign(v) } else { v }
}

/// A box read as the options bar shows it: the starting rect scaled by `w` and `h`, skewed by
/// `skew_h` and `skew_v` and turned by `angle`, about the reference point. Scales are factors (1
/// is 100 %; negative for a flipped side); angles are degrees, positive clockwise on screen.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct Parts {
    /// Horizontal scale factor.
    pub w: f64,
    /// Vertical scale factor.
    pub h: f64,
    /// Rotation in degrees, clockwise on screen.
    pub angle: f64,
    /// The sides' lean, read in the turned box: negative where the top edge leans to the right.
    pub skew_h: f64,
    /// The top and bottom's lean. Any parallelogram can be read with any V skew short of ±90°:
    /// the host keeps the one typed into the V field.
    pub skew_v: f64,
}

impl Parts {
    /// The readings: scale factors `w` and `h`, the `angle` in degrees and the two skews in degrees.
    pub const fn new(w: f64, h: f64, angle: f64, skew_h: f64, skew_v: f64) -> Self {
        Parts { w, h, angle, skew_h, skew_v }
    }
}

/// How the options bar reads a box beyond its corners: the same box can be read with any V skew, and as itself or as its
/// half turn with both sides negative. The host keeps one beside the box: a typed field sets it
/// ([`BoxState::with_parts`]), a drag takes it from the corners ([`BoxState::reading_after`]).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct Reading {
    /// The V skew, in degrees.
    pub skew_v: f64,
    /// Whether W and H are read with the opposite signs and the angle half a turn on.
    pub half_turn: bool,
    /// Whether a typed angle or skew set it: the box keeps the V skew while it is only moved, scaled or turned, and
    /// the half turn while it is only moved.
    pub typed: bool,
}

impl Reading {
    /// Read with the V skew `skew_v` in degrees, and as the half turn with both sides negative when `half_turn`.
    pub const fn new(skew_v: f64, half_turn: bool) -> Self {
        Reading { skew_v, half_turn, typed: false }
    }

    /// The reading with [`typed`](Self::typed) as given.
    #[must_use]
    pub const fn as_typed(self, typed: bool) -> Self {
        Reading { typed, ..self }
    }
}

/// [`Parts`] in radians with the raw signs: `sy` is negative for a box flipped relative to its
/// rotation, whatever the bar shows.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Frame {
    sx: f64,
    sy: f64,
    angle: f64,
    skew_h: f64,
    skew_v: f64,
}

impl Frame {
    fn from_columns([c0, c1]: [Vec2; 2], skew_v: f64) -> Frame {
        if lacks_length(c0.hypot()) {
            // With no X edge to give the angle, the Y edge does, read without a lean. Pointing more up than down it
            // reads as flipped, which keeps the angle nearer 0.
            let up = c1.y < -1e-9 * c1.hypot();
            let (sy, down) = if up { (-c1.hypot(), -c1) } else { (c1.hypot(), c1) };
            return Frame { sx: 0.0, sy, angle: Vec2::new(down.y, -down.x).atan2(), skew_h: 0.0, skew_v };
        }
        // X edge = sx · R(angle) · (1, tan v): its direction is the angle plus v.
        let angle = c0.atan2() - skew_v;
        let sx = c0.hypot() * skew_v.cos();
        // Y edge = sy · R(angle) · (tan h, 1).
        let g = unturn(c1, angle);
        let skew_h = if g.y.abs() < 1e-12 { 0.0 } else { (g.x / g.y).atan() };
        Frame { sx, sy: g.y, angle, skew_h, skew_v }
    }

    fn columns(self) -> [Vec2; 2] {
        let turn = |v: Vec2| Vec2::from_angle(self.angle) * v.x + Vec2::from_angle(self.angle + std::f64::consts::FRAC_PI_2) * v.y;
        [turn(Vec2::new(self.sx, self.sx * self.skew_v.tan())), turn(Vec2::new(self.sy * self.skew_h.tan(), self.sy))]
    }
}

/// `c` turned back by `angle` (radians).
fn unturn(c: Vec2, angle: f64) -> Vec2 {
    let (sn, cs) = angle.sin_cos();
    Vec2::new(c.x * cs + c.y * sn, -c.x * sn + c.y * cs)
}

impl BoxState {
    /// The reference point's place within the box, carried to `rect` (the relative X and Y fields' origin): one on a
    /// corner, in the middle of an edge or in the centre is at that place of `rect`. Any other is read through the affine
    /// map from the unit square to the box, on a distorted or flattened box the one that fits its four corners best. An
    /// empty `rect` gives its origin.
    pub fn origin_of_pivot(&self, rect: Rect) -> Point {
        if rect.is_zero_area() {
            return rect.origin();
        }
        if is_centre(&self.quad, self.pivot) {
            return rect.center();
        }
        // On a distorted box a point on a place is read from that place: the best fit meets no corner, and on a box all
        // but flat not the middles of its edges either.
        let place = || self.anchor_of_pivot().filter(|&at| at != Anchor9::Centre).map(Anchor9::uv).map(|(u, v)| Point::new(u, v));
        let unit = if self.is_parallelogram() { self.frame_maps().map(|(_, inv)| inv.apply(self.pivot)).filter(|u| u.is_finite()) } else { place() };
        let unit = unit.unwrap_or_else(|| self.unit_by_least_squares());
        Point::new(rect.x0 + unit.x * rect.width(), rect.y0 + unit.y * rect.height())
    }

    /// The pivot in the unit square through the least-squares affine fit of the unit square's
    /// corners to the box's, solved with the pseudo-inverse where the fit is singular.
    fn unit_by_least_squares(&self) -> Point {
        let q = self.quad.map(|c| c.to_vec2());
        let centre = (q[0] + q[1] + q[2] + q[3]) / 4.0;
        // The unit corners centred on (0.5, 0.5) are (±0.5, ±0.5), whose scatter is the identity,
        // so the fit's columns are these corner sums.
        let cu = ((q[1] + q[2]) - (q[0] + q[3])) / 2.0;
        let cv = ((q[2] + q[3]) - (q[0] + q[1])) / 2.0;
        let r = self.pivot.to_vec2() - centre;
        let det = cu.cross(cv);
        let norm2 = cu.hypot2() + cv.hypot2();
        let (du, dv) = if det.abs() > 1e-12 * norm2 {
            (r.cross(cv) / det, cu.cross(r) / det)
        } else if norm2 > 1e-24 {
            // Rank one: the pseudo-inverse is the transpose over the squared norm.
            (cu.dot(r) / norm2, cv.dot(r) / norm2)
        } else {
            (0.0, 0.0)
        };
        let unit = Point::new(0.5 + du, 0.5 + dv);
        if unit.is_finite() { unit } else { Point::new(0.5, 0.5) }
    }

    /// A box with the corners `quad`, clockwise from the top left, and the reference point `pivot`.
    pub const fn new(quad: [Point; 4], pivot: Point) -> Self {
        BoxState { quad, pivot }
    }

    /// The box of `r`, the reference point at its centre.
    pub fn from_rect(r: Rect) -> Self {
        BoxState { quad: [Point::new(r.x0, r.y0), Point::new(r.x1, r.y0), Point::new(r.x1, r.y1), Point::new(r.x0, r.y1)], pivot: r.center() }
    }

    /// The box and its reference point moved by `by`.
    pub fn moved(&self, by: Vec2) -> Self {
        BoxState { quad: self.quad.map(|q| q + by), pivot: self.pivot + by }
    }

    /// How far rounding can put a difference of two corners off, where the box lies.
    fn rounding(&self) -> f64 {
        rounding(&self.quad)
    }

    /// Whether the box is still an affine image of its rect (opposite sides parallel), so W and H
    /// describe it; a distorted or perspective box is not. Where the box lies makes no difference beyond the
    /// rounding of its coordinates.
    pub fn is_parallelogram(&self) -> bool {
        let q = &self.quad;
        let size = q.iter().map(|p| (*p - q[0]).hypot()).fold(1.0f64, f64::max);
        let tolerance = size * 1e-9 + self.rounding();
        let d = (q[1] - q[0]) - (q[2] - q[3]);
        d.x.abs() <= tolerance && d.y.abs() <= tolerance
    }

    /// The box read as the options bar shows it, `rect` being the box before the transform and
    /// `skew_v` the V skew the host keeps (degrees). A mirrored box reads as a negative W or H,
    /// whichever keeps the angle nearer 0 (Flip Horizontal is W −100 % at 0°); flipped both ways
    /// is a half turn.
    /// A distorted box reads the parallelogram of its longer sides. A straight line, whose `rect` has
    /// no width or no height, reads 1 for the side it lacks, and mirrored it reads as a half turn.
    pub fn parts(&self, rect: Rect, skew_v: f64) -> Parts {
        let f = self.frame(rect, skew_v.to_radians());
        let wrap = |a: f64| {
            let a = a.rem_euclid(std::f64::consts::TAU);
            if a > std::f64::consts::PI { a - std::f64::consts::TAU } else { a }
        };
        let turned = wrap(f.angle + std::f64::consts::PI);
        let (w, h, angle) = if f.sy < 0.0 && turned.abs() < wrap(f.angle).abs() { (-f.sx, -f.sy, turned) } else { (f.sx, f.sy, f.angle) };
        Parts { w, h, angle: angle.to_degrees(), skew_h: f.skew_h.to_degrees(), skew_v }
    }

    /// [`parts`](Self::parts) as `reading` has it: with its V skew, and for a half turn with W and H negated and the
    /// angle half a turn on, from -180 up to 180.
    pub fn parts_read(&self, rect: Rect, reading: Reading) -> Parts {
        let mut parts = self.parts(rect, reading.skew_v);
        if reading.half_turn {
            (parts.w, parts.h) = (-parts.w, -parts.h);
            parts.angle = (parts.angle + 360.0).rem_euclid(360.0) - 180.0;
        }
        parts
    }

    /// The reading of a leaned or distorted box that its corners alone give, as measured in the reference application
    /// (storytold/photocraft#28330). It reads the longer of the top and bottom and the longer of the left and right:
    ///
    /// - The first exactly level: angle 0, W and H signed, the lean of the other is the H skew.
    /// - Otherwise the other exactly upright: angle 0, W and H signed, the slope of the first is the V skew.
    /// - Otherwise the angle is the first one's direction, W is positive and there is no V skew.
    pub fn corner_reading(&self, rect: Rect) -> Reading {
        let Some([u, s]) = self.sides() else { return Reading::default() };
        // Level or upright but for the rounding a turn leaves.
        let along = |across: f64, along: f64| across.abs() <= along.abs() * 1e-9 + self.rounding();
        let slope = (u.y / u.x).atan().to_degrees();
        let (skew_v, positive) = if along(u.y, u.x) {
            (0.0, u.x > 0.0)
        } else if along(s.x, s.y) && slope.abs() <= SKEW_LIMIT {
            (slope, u.x > 0.0)
        } else {
            (0.0, true)
        };
        Reading::new(skew_v, (self.parts(rect, skew_v).w > 0.0) != positive)
    }

    /// How to read this box after a drag took it from `before`, which was read as `held`.
    ///
    /// A leaned or distorted box is read from its [corners](Self::corner_reading), whatever led to it. Two things keep
    /// what the host had: a box with square corners, whose angle shows as it was turned, and a box leaned by typed
    /// fields that the drag only moved, scaled or turned. Of the last, a box only moved keeps the whole reading; one
    /// turned or scaled keeps the V skew and the typed mark but not the half turn.
    pub fn reading_after(&self, before: &BoxState, held: Reading, rect: Rect) -> Reading {
        let by = self.quad[0] - before.quad[0];
        let rounding = self.rounding() + before.rounding();
        // Asked of the corners, since a box with a side of no length has no lean to compare: moved or just collapsed, it
        // keeps its skew.
        let only_moved = self.quad.iter().zip(before.quad).all(|(now, was)| (*now - was - by).hypot() <= rounding);
        let leaned_as_before = only_moved || self.sides().is_none() || self.leans_like(before) || self.is_scaled_from(before);
        if self.is_square_cornered() {
            return if leaned_as_before { Reading { half_turn: false, ..held } } else { Reading::default() };
        }
        if only_moved {
            return held;
        }
        if leaned_as_before && held.typed {
            // Turned or scaled, a flip included: the corners say whether the sides are mirrored, so no half turn is kept.
            return Reading { half_turn: false, ..held };
        }
        self.corner_reading(rect)
    }

    /// Whether the box is a rectangle, turned or not: a box that is neither leaned nor distorted. One with a side of no
    /// length counts as one.
    pub fn is_square_cornered(&self) -> bool {
        let Some([u, s]) = self.sides() else { return true };
        self.is_parallelogram() && u.dot(s).abs() <= u.hypot() * s.hypot() * 1e-9 + self.rounding() * (u.hypot() + s.hypot())
    }

    /// Whether the sides both boxes are read from meet at the same angle and both are distorted alike, so that moving,
    /// turning and scaling along those sides takes one to the other.
    fn leans_like(&self, other: &BoxState) -> bool {
        let lean = |b: &BoxState| {
            let [u, s] = b.sides()?;
            Some(Vec2::new(u.dot(s), u.cross(s)) / (u.hypot() * s.hypot()))
        };
        let (Some(now), Some(was)) = (self.distortion(), other.distortion()) else { return false };
        if (now - was).hypot() > 1e-9 {
            return false;
        }
        let (Some(a), Some(b)) = (lean(self), lean(other)) else { return false };
        // A side scaled past nothing points the other way.
        (a - b).hypot().min((a + b).hypot()) <= 1e-9
    }

    /// Whether scaling `before` along its own axes gives this box: its corners are an upright rectangle in the unit square
    /// of `before`. A distorted box scaled from an opposite side keeps its perspective, so its
    /// [`distortion`](Self::distortion) changes. About its reference point it scales along the mean directions of its sides
    /// instead, which [`is_scaled_along_sides_from`](Self::is_scaled_along_sides_from) tells.
    fn is_scaled_from(&self, before: &BoxState) -> bool {
        if self.is_scaled_along_sides_from(before) {
            return true;
        }
        let Some(inverse) = Homography::unit_to_quad(before.quad).and_then(|h| h.inverse()) else { return false };
        let [a, b, c, d] = self.quad.map(|corner| inverse.apply(corner));
        [a.y - b.y, d.y - c.y, a.x - d.x, b.x - c.x].iter().all(|off| off.abs() <= 1e-7)
    }

    /// Whether [`scaled_along_sides`] about the reference point of `before` takes it to this box, also with its corners
    /// swapped by a flip about its centre.
    fn is_scaled_along_sides_from(&self, before: &BoxState) -> bool {
        let Some(inverse) = sides_frame(&before.quad, before.pivot).map(|frame| frame.inverse()) else { return false };
        let local = |quad: [Point; 4]| quad.map(|corner| (inverse * corner).to_vec2());
        let (now, [a, b, c, d]) = (local(self.quad), local(before.quad));
        [[a, b, c, d], [b, a, d, c], [d, c, b, a], [c, d, a, b]].iter().any(|was| {
            let factor = |axis: fn(&Vec2) -> f64| {
                let (dot, square) = now.iter().zip(was).fold((0.0, 0.0), |(d, s), (n, w)| (d + axis(n) * axis(w), s + axis(w) * axis(w)));
                dot / square
            };
            let (ku, kv) = (factor(|v| v.x), factor(|v| v.y));
            now.iter().zip(was).all(|(n, w)| (n.x - w.x * ku).abs() <= 1e-7 && (n.y - w.y * kv).abs() <= 1e-7)
        })
    }

    /// Where the bottom right corner is, counted in the top and the left side from the top left corner: (1, 1) in a
    /// parallelogram, and unchanged when the box is moved, scaled or turned. `None` when those sides give no measure.
    fn distortion(&self) -> Option<Vec2> {
        if self.is_parallelogram() {
            return Some(Vec2::new(1.0, 1.0));
        }
        let [across, to, down] = [1, 2, 3].map(|corner| self.quad[corner] - self.quad[0]);
        let area = across.cross(down);
        (area.abs() > 1e-9 * across.hypot() * down.hypot()).then(|| Vec2::new(to.cross(down), across.cross(to)) / area)
    }

    /// The two sides the box is read from, along its width and along its height; `None` when either has no length.
    fn sides(&self) -> Option<[Vec2; 2]> {
        let (bottom, right) = self.sides_read();
        let sides = self.columns_of(Rect::new(0.0, 0.0, 1.0, 1.0), bottom, right)?;
        sides.iter().all(|side| side.hypot() > 1e-9).then_some(sides)
    }

    /// The box with the options bar's fields set to `to`: W and H scale it along its own axes (a distorted box along the
    /// mean directions of its sides, see [`scaled_about_pivot`](Self::scaled_about_pivot)), the
    /// angle turns it and the skews lean it, each about the reference point, which stays put. A W or H of the
    /// other sign mirrors the box in place, whatever its angle.
    /// `skew_v` is the V skew the box reads with now ([`parts`](Self::parts)); fields equal to the
    /// current reading change nothing. Skews stop at ±[`SKEW_LIMIT`].
    pub fn with_parts(&self, rect: Rect, skew_v: f64, mut to: Parts) -> Self {
        let mut s = *self;
        let now = s.parts(rect, skew_v);
        // A distorted box scales and mirrors in the document along the mean directions of its sides, so its affine
        // reading moves with the corners. When only W and H were asked to change, that drift is not an angle or skew
        // edit and must not be undone.
        let distorted = !self.is_parallelogram();
        if distorted && to.angle == now.angle && to.skew_h == now.skew_h && to.skew_v == skew_v {
            return s.scaled_about_pivot(ratio(to.w, now.w), ratio(to.h, now.h));
        }
        // Mirrored along both axes is a half turn, which is how `parts` reads it.
        if to.w < 0.0 && to.h < 0.0 {
            let turned = to.angle + 180.0;
            (to.w, to.h, to.angle) = (-to.w, -to.h, if turned > 180.0 { turned - 360.0 } else { turned });
        }
        if to.w != now.w || to.h != now.h {
            s = s.scaled_about_pivot(ratio(to.w, now.w), ratio(to.h, now.h));
            // The same where taking the half turn out left the angle the box reads with, a flip included.
            if distorted && to.angle == now.angle && to.skew_h == now.skew_h && to.skew_v == skew_v {
                return s;
            }
        }
        // A straight line reads a flip as a half turn, and a box that loses its width reads its lean
        // as an angle, so their turn is measured from the reading before the scale.
        let scaled = s.parts(rect, skew_v);
        let flat = lacks_length(rect.width()) || lacks_length(rect.height()) || scaled.w == 0.0 || s.frame_maps().is_none();
        // Beyond a quarter turn a mirrored side reads as the other one mirrored, half a turn on: the same box.
        let other_mirrored = to.w * scaled.w < 0.0 && to.h * scaled.h < 0.0;
        let angle = match (flat, other_mirrored) {
            (true, _) => now.angle,
            (false, true) if scaled.angle > 0.0 => scaled.angle - 180.0,
            (false, true) => scaled.angle + 180.0,
            (false, false) => scaled.angle,
        };
        if to.angle != angle {
            s = s.turned_about_pivot((to.angle - angle).to_radians());
        }
        // The lean such a box had is in the direction of its side already.
        let now = if flat { now } else { s.parts(rect, skew_v) };
        if to.skew_h != now.skew_h || to.skew_v != skew_v {
            s = s.skewed_about_pivot(rect, skew_v, to.skew_h, to.skew_v);
        }
        s
    }

    /// The signed factors `(w, h)` after the side on `axis` (0: W, 1: H) is set to `typed` with W
    /// and H linked, from the factors `now`. The typed side takes `typed` with its sign; the other
    /// scales by the same ratio's magnitude and keeps its sign, so a negative `typed` mirrors the
    /// typed side where scaling both by it would turn the box a half turn.
    pub fn linked_scale(now: (f64, f64), axis: usize, typed: f64) -> (f64, f64) {
        let (side, other) = if axis == 0 { (now.0, now.1) } else { (now.1, now.0) };
        let k = typed / nonzero(side);
        let other = other * k.abs();
        if axis == 0 { (typed, other) } else { (other, typed) }
    }

    /// One of the box's nine points: a corner, the middle between an edge's two corners, or the mean of all four, which on
    /// a distorted box is not where its diagonals cross.
    pub fn point_at(&self, at: Anchor9) -> Point {
        let q = &self.quad;
        if at == Anchor9::Centre {
            return centre(q);
        }
        let (u, v) = at.uv();
        let top = q[0].lerp(q[1], u);
        let bottom = q[3].lerp(q[2], u);
        top.lerp(bottom, v)
    }

    /// The point of the nine the reference point is on, within 0.05 document units: the nearest on a box so small that
    /// several are. `None` for a reference point placed elsewhere.
    pub fn anchor_of_pivot(&self) -> Option<Anchor9> {
        let places = Anchor9::ALL.into_iter().map(|a| (a, self.point_at(a)));
        places
            .filter(|(_, p)| (p.x - self.pivot.x).abs() <= 0.05 && (p.y - self.pivot.y).abs() <= 0.05)
            .min_by(|(_, a), (_, b)| a.distance(self.pivot).total_cmp(&b.distance(self.pivot)))
            .map(|(a, _)| a)
    }

    /// The part at `p`: the nearest of the corners, edge midpoints and reference point within
    /// `tol` (on a small box their reaches overlap), else inside or outside the box. In whatever
    /// space the box is in: overlays test a box mapped to the screen.
    pub fn part_at(&self, p: Point, tol: f64) -> BoxPart {
        let q = &self.quad;
        let corners = (0..4u8).map(|i| (q[usize::from(i)], BoxPart::Corner(i)));
        let edges = (0..4u8).map(|i| (q[usize::from(i)].midpoint(q[(usize::from(i) + 1) % 4]), BoxPart::Edge(i)));
        let nearest = corners
            .chain(edges)
            .chain([(self.pivot, BoxPart::Pivot)])
            .map(|(at, part)| (at.distance(p), part))
            .filter(|(d, _)| *d < tol)
            .min_by(|a, b| a.0.total_cmp(&b.0));
        match nearest {
            Some((_, part)) => part,
            None if self.contains(p) => BoxPart::Inside,
            None => BoxPart::Outside,
        }
    }

    /// Whether `p` is inside the box (even-odd, so a folded box has holes).
    pub fn contains(&self, p: Point) -> bool {
        let q = &self.quad;
        let mut inside = false;
        for i in 0..4 {
            let (a, b) = (q[i], q[(i + 3) % 4]);
            if (a.y > p.y) != (b.y > p.y) && p.x < (b.x - a.x) * (p.y - a.y) / (b.y - a.y) + a.x {
                inside = !inside;
            }
        }
        inside
    }

    /// The direction of the top edge in degrees, clockwise in document space (y down): the rotate
    /// readout. 0 for a collapsed top edge.
    pub fn angle(&self) -> f64 {
        let d = self.quad[1] - self.quad[0];
        if d.is_finite() && d.hypot() > 1e-9 { d.atan2().to_degrees() } else { 0.0 }
    }

    /// Whether the box is read from its bottom instead of its top, and from its right instead of its left. A box that is
    /// no longer a parallelogram reads the longer of its top and bottom (the top when equal) and the longer of its left
    /// and right (the right when equal).
    fn sides_read(&self) -> (bool, bool) {
        if self.is_parallelogram() {
            return (false, false);
        }
        let q = &self.quad;
        // Longer by more than rounding, so that turning or moving a box with two equal sides does not change the side
        // read.
        let rounding = self.rounding();
        let longer = |a: Vec2, b: Vec2| a.hypot() > b.hypot() * (1.0 + 1e-9) + rounding;
        (longer(q[2] - q[3], q[1] - q[0]), !longer(q[3] - q[0], q[2] - q[1]))
    }

    /// Where `rect`'s unit X and Y edges went, read from the bottom or the top and from the right or the left.
    fn columns_of(&self, rect: Rect, bottom: bool, right: bool) -> Option<[Vec2; 2]> {
        let (w, h) = (rect.width(), rect.height());
        if lacks_length(w) || lacks_length(h) {
            return None;
        }
        let [x, y] = self.sides_of(bottom, right);
        let m = [x / w, y / h];
        m.iter().all(|c| c.is_finite()).then_some(m)
    }

    /// The bottom or the top, left to right, and the right or the left, top to bottom.
    fn sides_of(&self, bottom: bool, right: bool) -> [Vec2; 2] {
        let q = &self.quad;
        [if bottom { q[2] - q[3] } else { q[1] - q[0] }, if right { q[2] - q[1] } else { q[3] - q[0] }]
    }

    /// The box as [`parts`](Self::parts) reads it. Where `rect` has one side only, that side gives its factor and the
    /// angle, and the side `rect` lacks reads 1. The skews do not lean such a line, so they take no part in its reading.
    fn frame(&self, rect: Rect, skew_v: f64) -> Frame {
        let (bottom, right) = self.sides_read();
        if let Some(m) = self.columns_of(rect, bottom, right) {
            return Frame::from_columns(m, skew_v);
        }
        let none = Frame { sx: 1.0, sy: 1.0, angle: 0.0, skew_h: 0.0, skew_v };
        let [x, y] = self.sides_of(bottom, right);
        // The left or right side a quarter turn back has the direction of the top.
        let (across, down) = (x / rect.width(), Vec2::new(y.y, -y.x) / rect.height());
        match (lacks_length(rect.width()), lacks_length(rect.height())) {
            (false, true) if across.is_finite() => Frame { sx: across.hypot(), angle: across.atan2(), ..none },
            (true, false) if down.is_finite() => Frame { sy: down.hypot(), angle: down.atan2(), ..none },
            _ => none,
        }
    }

    /// Scaled by `kx` and `ky` along the box's own axes about the reference point. A negative
    /// factor mirrors that axis; both negative is a half turn. A distorted box scales in the document
    /// along the mean directions of its sides, so two factors of one size keep its shape, and a flip of it about its
    /// centre only swaps its corners;
    /// about any other point it goes to the other side of that point.
    ///
    /// A box flat along one axis (a straight line, turned or not) takes the factor of the side that has length along
    /// the line, and that of its flat side across it: a line through the reference point stays on itself.
    pub fn scaled_about_pivot(&self, kx: f64, ky: f64) -> Self {
        let Some((h, inv)) = self.frame_maps() else { return self.scaled_flat(kx, ky) };
        if !self.is_parallelogram() {
            let (mut quad, mut kx, mut ky) = (self.quad, kx, ky);
            if is_centre(&quad, self.pivot) {
                if kx < 0.0 {
                    quad = [quad[1], quad[0], quad[3], quad[2]];
                }
                if ky < 0.0 {
                    quad = [quad[3], quad[2], quad[1], quad[0]];
                }
                (kx, ky) = (kx.abs(), ky.abs());
            }
            if kx != 1.0 || ky != 1.0 {
                let Some(scaled) = scaled_along_sides(&quad, self.pivot, kx, ky) else { return *self };
                quad = scaled;
            }
            return BoxState { quad, pivot: self.pivot };
        }
        let p = inv.apply(self.pivot);
        let at = |u: f64, v: f64| h.apply(Point::new(p.x + (u - p.x) * kx, p.y + (v - p.y) * ky));
        BoxState { quad: [at(0.0, 0.0), at(1.0, 0.0), at(1.0, 1.0), at(0.0, 1.0)], pivot: self.pivot }
    }

    /// [`scaled_about_pivot`](Self::scaled_about_pivot) for a box with no inverse: along the longer of its sides, and
    /// square to it for the other. A box that is one point has the page's axes. A box with corners off one line has an
    /// area no one line describes, and stays as it is.
    fn scaled_flat(&self, kx: f64, ky: f64) -> Self {
        let q = &self.quad;
        let x = (q[1] - q[0]) + (q[2] - q[3]);
        let y = (q[3] - q[0]) + (q[2] - q[1]);
        let rounding = self.rounding();
        // Folded so that both pairs of opposite corners meet, opposite sides run against each other and their sums are
        // zero or rounding. The top is then the whole line, and `parts` reads its length as W.
        let top = q[1] - q[0];
        let folded = x.hypot().max(y.hypot()) <= rounding && top.hypot() > rounding;
        let (side, k_along, k_across) = if folded {
            (top, kx, ky)
        } else if y.hypot() > x.hypot() {
            (y, ky, kx)
        } else {
            (x, kx, ky)
        };
        let length = side.hypot();
        let along = if length > 0.0 { side / length } else { Vec2::new(1.0, 0.0) };
        let on_line = |c: &Point| along.cross(*c - q[0]).abs() <= length.max(1.0) * 1e-9 + self.rounding();
        if !q.iter().all(on_line) {
            return *self;
        }
        let scaled = |c: Point| {
            let from_pivot = c - self.pivot;
            let run = along * along.dot(from_pivot);
            // The rounding of a point on the line is no distance across it: a flip across the line leaves it as it is.
            let across = Some(from_pivot - run).filter(|v| v.hypot() > rounding).unwrap_or(Vec2::ZERO);
            c + run * (k_along - 1.0) + across * (k_across - 1.0)
        };
        BoxState { quad: self.quad.map(scaled), pivot: self.pivot }
    }

    /// Whether the corners lie on one line, or on one point, up to the rounding of their coordinates.
    fn is_rounded_line(&self) -> bool {
        let q = &self.quad;
        let run = q.iter().map(|c| *c - q[0]).fold(Vec2::ZERO, |a, b| if b.hypot2() > a.hypot2() { b } else { a });
        let across = run.hypot() * self.rounding();
        q.iter().all(|c| run.cross(*c - q[0]).abs() <= across)
    }

    /// The map from the unit square to the box and its inverse; `None` for a box that has collapsed. Rounding can leave
    /// the map of a collapsed box an inverse, which places points nowhere near where they are.
    fn frame_maps(&self) -> Option<(Homography, Homography)> {
        if self.is_rounded_line() {
            return None;
        }
        let h = Homography::unit_to_quad(self.quad)?;
        Some((h, h.inverse()?))
    }

    /// Turned by `radians` about the reference point.
    pub fn turned_about_pivot(&self, radians: f64) -> Self {
        let turn = Affine::rotate_about(radians, self.pivot);
        BoxState { quad: self.quad.map(|q| turn * q), pivot: self.pivot }
    }

    /// With H and V skews set (degrees), keeping the scale, angle and reference point. `skew_v`
    /// is the V skew the box reads with now.
    ///
    /// Leaning a distorted box leans the sides it is read from, so W, H and the angle stay and the skews read as typed.
    /// The lean also moves the corner on neither of those sides, and where that makes another side the longer one, the
    /// box would be read from that side instead. Then the corner is eased back towards where it makes the box a
    /// parallelogram, as far as it takes for the box to be read from the same sides again: part of the distortion goes
    /// where the typed skew cannot be read otherwise.
    fn skewed_about_pivot(&self, rect: Rect, skew_v: f64, to_h: f64, to_v: f64) -> Self {
        let (to_h, to_v) = (to_h.clamp(-SKEW_LIMIT, SKEW_LIMIT), to_v.clamp(-SKEW_LIMIT, SKEW_LIMIT));
        let sides = self.sides_read();
        let Some(m) = self.columns_of(rect, sides.0, sides.1) else { return *self };
        let leaned = self.skewed_from(m, skew_v, to_h, to_v);
        if self.is_parallelogram() {
            return leaned;
        }
        let read_as_before = |s: &Self| s.is_parallelogram() || s.sides_read() == sides;
        if read_as_before(&leaned) {
            return leaned;
        }
        // Eased all the way it is a parallelogram, which reads as before; leaned all the way it does not.
        let (mut eased, mut beyond) = (0.0, 1.0);
        for _ in 0..48 {
            let mid = (eased + beyond) / 2.0;
            if read_as_before(&leaned.eased(sides, mid)) {
                eased = mid;
            } else {
                beyond = mid;
            }
        }
        // Where only a box within rounding of a parallelogram is read as before, it is made one, so that its sides read
        // exactly.
        let eased = leaned.eased(sides, eased);
        if eased.is_parallelogram() { leaned.eased(sides, 0.0) } else { eased }
    }

    /// The box with the corner on neither of the read `sides` (bottom, right) moved to `at` of the way from where it
    /// makes a parallelogram (0) to where it is (1).
    fn eased(&self, (bottom, right): (bool, bool), at: f64) -> Self {
        let free = match (bottom, right) {
            (false, false) => 2,
            (true, false) => 1,
            (false, true) => 3,
            (true, true) => 0,
        };
        let q = &self.quad;
        let flat = q[(free + 1) % 4] + (q[(free + 3) % 4] - q[(free + 2) % 4]);
        let mut quad = self.quad;
        quad[free] = flat + (q[free] - flat) * at;
        BoxState { quad, pivot: self.pivot }
    }

    /// The box mapped so that the side pair with the columns `m` gets the H and V skews (degrees).
    fn skewed_from(&self, m: [Vec2; 2], skew_v: f64, to_h: f64, to_v: f64) -> Self {
        let from = Frame::from_columns(m, skew_v.to_radians());
        let to = Frame { skew_h: to_h.to_radians(), skew_v: to_v.to_radians(), ..from }.columns();
        // The map from the old box to the new one: to · m⁻¹.
        let det = m[0].cross(m[1]);
        if det.abs() < 1e-12 {
            return *self;
        }
        let map = |d: Vec2| {
            let (u, v) = (d.cross(m[1]) / det, m[0].cross(d) / det);
            to[0] * u + to[1] * v
        };
        let c = self.pivot;
        let quad = self.quad.map(|q| c + map(q - c));
        if quad.iter().all(|q| q.is_finite()) { BoxState { quad, pivot: c } } else { *self }
    }
}

/// A projective map of the plane: the unit square onto a box, so a box scales along its own axes
/// whatever its shape. Hosts that draw pixels through a box keep their own.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Homography([f64; 9]);

impl Homography {
    /// [`Homography::apply`] for a point on the front side of the horizon, the side most of
    /// `within`'s corners lie on (its centre's side on a two–two split); `None` for a point on
    /// the horizon or behind it. The side is read from `within` rather than from `w > 0` because
    /// [`unit_to_quad`](Self::unit_to_quad) fixes `w = 1` at corner 0, which a dart whose reflex
    /// corner is corner 0 puts behind the horizon.
    pub fn apply_in_front(&self, p: Point, within: Rect) -> Option<Point> {
        let [g, k, i] = self.row(2);
        let w = |q: Point| g * q.x + k * q.y + i;
        let corners =
            [Point::new(within.x0, within.y0), Point::new(within.x1, within.y0), Point::new(within.x1, within.y1), Point::new(within.x0, within.y1)];
        let front = match corners.iter().filter(|&&c| w(c) > 0.0).count() {
            3 | 4 => 1.0,
            0 | 1 => -1.0,
            _ if w(within.center()) >= 0.0 => 1.0,
            _ => -1.0,
        };
        if front * w(p) <= 1e-9 {
            return None;
        }
        let out = self.apply(p);
        out.is_finite().then_some(out)
    }

    /// The map with these rows of (x, y, w) coefficients, applied to (x, y, 1).
    pub fn from_rows(rows: [[f64; 3]; 3]) -> Homography {
        let [[a, b, c], [d, e, f], [g, h, i]] = rows;
        Homography([a, b, c, d, e, f, g, h, i])
    }

    /// Row `i` (0 to 2) of the matrix: the coefficients of x, y and the constant.
    pub fn row(&self, i: usize) -> [f64; 3] {
        [self.0[i * 3], self.0[i * 3 + 1], self.0[i * 3 + 2]]
    }

    /// The map taking (0, 0), (1, 0), (1, 1), (0, 1) to `q`'s corners; `None` for a degenerate
    /// box.
    pub fn unit_to_quad(q: [Point; 4]) -> Option<Homography> {
        let [p0, p1, p2, p3] = q;
        let (sx, sy) = (p0.x - p1.x + p2.x - p3.x, p0.y - p1.y + p2.y - p3.y);
        if sx.abs() < 1e-12 && sy.abs() < 1e-12 {
            return Some(Homography([p1.x - p0.x, p3.x - p0.x, p0.x, p1.y - p0.y, p3.y - p0.y, p0.y, 0.0, 0.0, 1.0]));
        }
        let (dx1, dx2, dy1, dy2) = (p1.x - p2.x, p3.x - p2.x, p1.y - p2.y, p3.y - p2.y);
        let den = dx1 * dy2 - dx2 * dy1;
        if den.abs() < 1e-12 {
            return None;
        }
        let g = (sx * dy2 - dx2 * sy) / den;
        let h = (dx1 * sy - sx * dy1) / den;
        Some(Homography([p1.x - p0.x + g * p1.x, p3.x - p0.x + h * p3.x, p0.x, p1.y - p0.y + g * p1.y, p3.y - p0.y + h * p3.y, p0.y, g, h, 1.0]))
    }

    /// `p` of the unit square, carried to the box.
    pub fn apply(&self, p: Point) -> Point {
        let m = &self.0;
        let w = m[6] * p.x + m[7] * p.y + m[8];
        Point::new((m[0] * p.x + m[1] * p.y + m[2]) / w, (m[3] * p.x + m[4] * p.y + m[5]) / w)
    }

    /// The map back from the box to the unit square; `None` when the map is singular.
    pub fn inverse(&self) -> Option<Homography> {
        let m = &self.0;
        let c = [
            m[4] * m[8] - m[5] * m[7],
            m[2] * m[7] - m[1] * m[8],
            m[1] * m[5] - m[2] * m[4],
            m[5] * m[6] - m[3] * m[8],
            m[0] * m[8] - m[2] * m[6],
            m[2] * m[3] - m[0] * m[5],
            m[3] * m[7] - m[4] * m[6],
            m[1] * m[6] - m[0] * m[7],
            m[0] * m[4] - m[1] * m[3],
        ];
        let det = m[0] * c[0] + m[1] * c[3] + m[2] * c[6];
        if det.abs() < 1e-12 {
            return None;
        }
        Some(Homography(c.map(|v| v / det)))
    }
}

/// Corner `i` of `screen`'s unit bisector, pointing into the box; zero for a collapsed corner. The
/// box is in screen points, so an overlay can set a handle off its corner along it.
pub fn bisector(screen: &BoxState, i: usize) -> emath::Vec2 {
    let q = &screen.quad;
    let unit = |to: Point| {
        let d = to - q[i];
        let l = d.hypot();
        if l.is_finite() && l > 1e-9 { d / l } else { Vec2::ZERO }
    };
    let s = unit(q[(i + 1) % 4]) + unit(q[(i + 3) % 4]);
    let l = s.hypot();
    if l.is_finite() && l > 1e-6 { emath::vec2((s.x / l) as f32, (s.y / l) as f32) } else { emath::Vec2::ZERO }
}

/// The closed polygon `corners` moved `by` points outward, each corner along its mitre (kept
/// within four times `by` at a sharp corner). Either winding works.
pub fn outset(corners: &[emath::Pos2; 4], by: f32) -> [emath::Pos2; 4] {
    // Twice the area, from the diagonals.
    let (a, b) = (corners[2] - corners[0], corners[3] - corners[1]);
    let area = a.x * b.y - b.x * a.y;
    let side = if area >= 0.0 { 1.0 } else { -1.0 };
    let normal = |a: emath::Pos2, b: emath::Pos2| {
        let d = (b - a).normalized();
        emath::vec2(d.y, -d.x) * side
    };
    std::array::from_fn(|i| {
        let (prev, here, next) = (corners[(i + 3) % 4], corners[i], corners[(i + 1) % 4]);
        let (n1, n2) = (normal(prev, here), normal(here, next));
        let sum = n1 + n2;
        let k = 1.0 + n1.dot(n2);
        let mitre = if k > 1e-3 && sum.is_finite() { sum * (by / k) } else { n1 * by };
        let mitre = if mitre.length() > 4.0 * by { mitre.normalized() * 4.0 * by } else { mitre };
        here + mitre
    })
}
