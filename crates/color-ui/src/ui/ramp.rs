//! [`ColorRamp`]: the bar under a colour panel's slider rows, with white and black boxes at its end.

use super::channels::primary;
use craft_behavior::{Axis, Metrics, NavMove, PartKey, PressPhase, Sense};
use craft_cms::convert::CmykConverter;
use craft_theme::{Hsb, Srgba, Tokens};
use craft_ui::canvas::context_click;
use craft_ui::contract::{
    Access, Bind, BindMut, Common, Component, Cx, DisabledLook, Edit as _, EditResponse, Focus as _, Input, MeasureCx, Name, Outcome, PaintUi,
    PartsCx, Pointer as _, Props as _, Remember as _, Role, WordSetCx as _,
};
use craft_ui::primitives::{Marker, PaintShape, StrokeWidth};
use craft_ui::runtime::commands::FireSource;
use craft_ui::runtime::env::Label;
use craft_ui::runtime::focus::{KeepKeys, KeyUse};
use craft_ui::style::{ComponentStyle, DataColor, FocusLook, MarkerLook, StyleColor, StyleCx};
use egui::{Color32, CornerRadius, Mesh, Pos2, Rect, Response, Vec2, pos2};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;

#[cfg(feature = "suite")]
pub(crate) mod stories;

#[cfg(test)]
#[path = "color_panel_web_safe_ramp_tests.rs"]
pub(crate) mod color_panel_web_safe_ramp_tests;

/// The bar: a press picks the colour under the pointer.
const BAR: PartKey = PartKey::new("bar");
/// The white box at the end.
const WHITE: PartKey = PartKey::new("white");
/// The black box at the end.
const BLACK: PartKey = PartKey::new("black");

/// Columns of the ramp grid.
const CELLS_X: usize = 48;
/// Rows of the ramp grid.
const CELLS_Y: usize = 8;
/// Cells a Shift arrow moves.
const FAR: i64 = 10;
/// The least height of a ramp with square boxes, in sides of an end box: the two boxes stacked.
const LEAST_SIDES: f32 = 2.0;
/// The most height of a ramp with square boxes that fills, in sides of an end box: a side for each row of its grid.
const MOST_SIDES: f32 = CELLS_Y as f32;

/// The side of an end box.
fn box_side(tokens: &Tokens) -> f32 {
    tokens.size.icon.lg
}

craft_ui::words! {
    /// The words of colour ramps.
    pub struct ColorRampWords {
        white: "colorRamp.white" = "White";
        black: "colorRamp.black" = "Black";
    }
}

/// The style of a colour ramp.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct ColorRampStyle {
    /// The least size. The bar and the boxes fill the rect: padding only makes them larger, and `boxes_gap` spaces them.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The focus ring.
    #[style(focus)]
    pub focus: FocusLook,
    /// The edge round the bar and the boxes.
    pub edge: StyleColor,
    /// The width of an end box, which is half the ramp's height tall, and its least height with
    /// [`square_boxes`](ColorRamp::square_boxes).
    #[style(closed = "the Color panel sizes itself for the boxes from the same token; a `TokenAdjust` changes both")]
    boxes: f32,
    /// The gap between the bar and the boxes.
    pub boxes_gap: f32,
    /// The marker of the cursor's cell and of the picked colour.
    pub marker: MarkerLook,
}

/// Which colours the ramp shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub enum RampKind {
    /// Hue across; white at the top through the full colour in the middle to black at the bottom.
    #[default]
    Spectrum,
    /// The [`Spectrum`](RampKind::Spectrum) in the host's CMYK gamut: each colour goes through
    /// [`gamut`](ColorRamp::gamut) (a CMYK round trip). Without a `gamut` it is the spectrum.
    CmykSpectrum,
    /// White at the left to black at the right.
    Grayscale,
    /// From one colour at the left to another at the right, in encoded sRGB ([`ends`](ColorRamp::ends)).
    Between,
}

/// A colour the ramp picked.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct RampPick {
    /// The picked colour.
    pub color: Srgba,
    /// Alt was held at the press, the click or the key that picked: the host sets the colour it is not editing.
    pub other: bool,
}

impl RampPick {
    /// A pick of `color`, with `other` when Alt was held.
    pub const fn new(color: Srgba, other: bool) -> Self {
        RampPick { color, other }
    }
}

/// Maps a spectrum colour to the host's gamut: `ColorRamp::gamut`. The one gamut mechanism of the picker, the panel,
/// the ramp and `ColorArea`; it is `Send + Sync`, so a stored dialog can hold one.
pub struct Gamut<'a>(Box<dyn Fn(Srgba) -> Srgba + Send + Sync + 'a>);

impl<'a> Gamut<'a> {
    /// The gamut that runs `map`.
    pub fn new(map: impl Fn(Srgba) -> Srgba + Send + Sync + 'a) -> Self {
        Gamut(Box::new(map))
    }

    /// The gamut of a CMYK working space: the nearest in-gamut colour by [`CmykConverter::nearest_in_gamut`] with
    /// [`CmykConverter::PICKER_GAMUT_DE`], the colour itself inside.
    pub fn cmyk(converter: CmykConverter) -> Gamut<'static> {
        Gamut::new(move |c| match converter.nearest_in_gamut([c.r, c.g, c.b], CmykConverter::PICKER_GAMUT_DE) {
            Some([r, g, b]) => Srgba::new(r, g, b, c.a),
            None => c,
        })
    }

    /// The mapped colour when it differs from `color` by more than one 8-bit step, else `None`: the one out-of-gamut
    /// test every warning chip and `ColorArea`'s shading use.
    pub fn nearest(&self, color: Srgba) -> Option<Srgba> {
        let mapped = (self.0)(color);
        let step = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as i32;
        let (a, b) = ([color.r, color.g, color.b, color.a].map(step), [mapped.r, mapped.g, mapped.b, mapped.a].map(step));
        a.iter().zip(&b).any(|(x, y)| (x - y).abs() > 1).then_some(mapped)
    }
}

/// What a click on the ramp with Cmd or Ctrl asks the host to recolour: Shift sets `invert`, Alt sets `other`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct RampRecolor {
    /// Shift was held.
    pub invert: bool,
    /// Alt was held.
    pub other: bool,
}

impl RampRecolor {
    /// A recolour request with `invert` when Shift was held and `other` when Alt was.
    pub const fn new(invert: bool, other: bool) -> Self {
        RampRecolor { invert, other }
    }
}

/// What [`ColorRamp`] returns.
#[derive(Debug)]
#[non_exhaustive]
pub struct ColorRampOutput {
    /// The pick, through the edit lifecycle. The ramp has no value of the host's to compare with, so every pick is a
    /// change.
    pub edit: EditResponse<RampPick>,
    /// A click with Shift: the host moves to its next ramp. Nothing was picked.
    pub cycle: bool,
    /// A secondary click that began and ended on the bar: where the host opens its menu.
    pub menu_at: Option<Pos2>,
    /// A primary click with Cmd or Ctrl on a ramp with `recolor_clicks`: nothing was picked.
    pub recolor: Option<RampRecolor>,
}

impl Outcome for ColorRampOutput {
    type Value = RampPick;

    fn response(&self) -> &Response {
        &self.edit.response
    }

    #[cfg(feature = "screen-testing")]
    fn story_facts(&self) -> craft_ui::testing::StoryOutput {
        self.edit.story_facts()
    }
}

/// What a press began with, kept for its gesture.
#[derive(Clone, Copy, Default)]
struct Held {
    shift: bool,
    alt: bool,
    cmd: bool,
    /// The ends of a Between ramp at the press.
    ends: Option<[Srgba; 2]>,
}

/// The cursor cell: column and row.
#[derive(Clone, Copy, Default)]
struct Cursor(Option<(usize, usize)>);

/// A pick on the bar: where it was (fractions of the bar), what it picked and on which ramp.
#[derive(Clone, Copy)]
struct Spot {
    at: (f32, f32),
    pick: RampPick,
    kind: RampKind,
    web_safe: bool,
}

/// The last pick on the bar, while the last pick was on it (a box's pick clears it).
#[derive(Clone, Copy, Default)]
struct LastPick(Option<Spot>);

/// The spot a drag on the bar last previewed. It becomes the [`LastPick`] once the drag ends with the host still holding
/// its colour; a drag the host cancelled (Escape restores the colour from before it) leaves the last pick as it was.
#[derive(Clone, Copy, Default)]
struct PreviewPick(Option<Spot>);

/// Whether `a` and `b` are the same colour in 8-bit RGB.
fn same_color(a: Srgba, b: Srgba) -> bool {
    let step = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as i32;
    [a.r, a.g, a.b].map(step) == [b.r, b.g, b.b].map(step)
}

/// The colours of the mesh, with what they were computed for.
#[derive(Clone, Default)]
struct Cache {
    signature: u64,
    colors: Arc<Vec<Color32>>,
}

/// The bar under the Color panel's slider rows (Photoshop's colour ramp): a spectrum, a grey ramp or a ramp between
/// two colours, with a white and a black box at its end.
///
/// The smooth bar shades a 49 by 9 vertex grid. A [`web_safe`](ColorRamp::web_safe) ramp instead rounds each
/// screen pixel separately. Its colours are cached until the kind, ends, gamut, web flag or pixel size changes.
///
/// - Pointer: a press picks the colour under the pointer; a drag picks while it
///   moves, also outside the bar, where the pick stays at the edge, and commits at the release. A
///   [`Between`](RampKind::Between) ramp keeps the ends it had at the press for the whole gesture. Alt at the press
///   sets [`other`](RampPick::other) on every event. A click with Shift starts no gesture and sets
///   [`cycle`](ColorRampOutput::cycle). With [`recolor_clicks`](ColorRamp::recolor_clicks), a click with Cmd or Ctrl
///   starts no gesture, picks nothing and sets [`recolor`](ColorRampOutput::recolor). A secondary click on the bar is reported as
///   [`menu_at`](ColorRampOutput::menu_at).
/// - Boxes: a click on the white or the black box (also by keyboard) is a `Set` of that colour, with
///   [`other`](RampPick::other) when Alt is held; they are Tab stops of their own.
/// - Keys, with the bar focused: it has a cursor cell, starting at the left end of the middle row. Arrows move it one
///   cell (Shift ten), Home and End to the row's ends, Page Up and Page Down to the top and bottom rows. Enter or Space picks the cursor cell, with [`other`](RampPick::other) when Alt is held. A press moves the cursor
///   to its cell.
/// - AccessKit: the bar is a `Group` named `label` whose value is [`kind_name`](ColorRamp::kind_name); the boxes are
///   `Button`s.
/// - Mark: with [`marked`](ColorRamp::marked), the last pick on the bar stays marked after its gesture while the
///   colour it set is still its target's, on the same kind and web flag, where the bar still shows that colour; on a
///   [`Between`](RampKind::Between) ramp whose ends moved, at the end that now holds it. A pick of a box clears it.
/// - Nothing mirrors right to left; the boxes stay at the right.
#[derive(craft_ui::contract::Component, craft_ui::contract::Props)]
#[component(content_painter)]
pub struct ColorRamp<'a> {
    #[common]
    common: Common,
    kind: RampKind,
    pick: Bind<'a, RampPick>,
    /// The colours at the left and the right of a [`Between`](RampKind::Between) ramp; black and white without them.
    #[prop]
    ends: Option<[Srgba; 2]>,
    /// Maps each colour of a spectrum ramp to the host's gamut (a CMYK round trip). It runs for the cached colours
    /// only, and again for a pick.
    #[prop]
    gamut: Option<Gamut<'a>>,
    /// The host's counter for the working space `gamut` maps into; a change recomputes the colours.
    #[prop]
    gamut_revision: u64,
    /// Whether every channel is rounded to the nearest of 0, 0.2, ... 1 and the ramp is flat cells.
    #[prop]
    web_safe: bool,
    /// Whether a primary click with Cmd or Ctrl picks nothing and reports a [`RampRecolor`] (Shift sets `invert`, Alt
    /// sets `other`); off by default, where Cmd clicks pick as they do.
    #[prop]
    recolor_clicks: bool,
    /// Whether the white and black boxes follow the bar; on by default.
    #[prop]
    boxes: bool,
    /// Whether the ramp is at least as tall as its two end boxes stacked, each as tall as it is wide, in place of a
    /// color band; off by default. A ramp that takes the room under other rows keeps this height in a host sized by
    /// its content and in a short one, and in a taller host it grows up to eight box sides and leaves the rest of the
    /// room empty after the rows under it.
    #[prop]
    square_boxes: bool,
    /// The ramp's kind as the host names it ("RGB Spectrum"), the bar's accessible value.
    #[prop(into)]
    kind_name: Option<Label>,
    /// The colours a plain pick and an Alt pick set now (the edited one, then the other): the last pick stays marked
    /// while the colour it set is still there. Without them only the focused bar's cursor cell is marked.
    #[prop]
    marked: Option<[Srgba; 2]>,
    colors: Arc<Vec<Color32>>,
    /// Where the last pick is marked, as fractions of the bar.
    mark: Option<(f32, f32)>,
    shown_ends: [Srgba; 2],
    cursor: (usize, usize),
    cycle: bool,
    menu_at: Option<Pos2>,
    recolor: Option<RampRecolor>,
}

impl<'a> ColorRamp<'a> {
    /// A ramp named `label` ("Color ramp") of `kind`, reporting its picks through `pick`.
    pub fn new(label: impl Into<Label>, kind: RampKind, pick: Bind<'a, RampPick>) -> Self {
        let ends = Self::default_ends();
        ColorRamp {
            common: Common::new(),
            kind,
            pick,
            ends: None,
            gamut: None,
            gamut_revision: 0,
            web_safe: false,
            recolor_clicks: false,
            boxes: true,
            square_boxes: false,
            kind_name: None,
            marked: None,
            colors: Arc::default(),
            mark: None,
            shown_ends: ends,
            cursor: (0, CELLS_Y / 2),
            cycle: false,
            menu_at: None,
            recolor: None,
        }
        .label(label)
        .ltr_axis()
    }

    /// How much taller a ramp with [`square_boxes`](ColorRamp::square_boxes) grows in a taller host than in one sized by
    /// its content, under `tokens`.
    pub(crate) fn growth(tokens: &Tokens) -> f32 {
        (MOST_SIDES - LEAST_SIDES) * box_side(tokens)
    }

    fn default_ends() -> [Srgba; 2] {
        [Srgba::rgb(0.0, 0.0, 0.0), Srgba::rgb(1.0, 1.0, 1.0)]
    }

    /// The colour at (`x`, `y`) as fractions of the bar, `y` down. A non-finite or outside fraction is clamped into
    /// the bar. Spectrum: hue `x` (below 360), white at the top through the full colour at the middle to black at the
    /// bottom, through `gamut` when given; grayscale: white to black; between: `ends` from the left to the right.
    /// `web_safe` rounds each channel.
    pub fn color_at(kind: RampKind, web_safe: bool, gamut: Option<&dyn Fn(Srgba) -> Srgba>, ends: [Srgba; 2], x: f32, y: f32) -> Srgba {
        let unit = |v: f32| if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 };
        let (x, y) = (unit(x), unit(y));
        let color = match kind {
            RampKind::Spectrum | RampKind::CmykSpectrum => {
                let (s, b) = if y < 0.5 { (y * 2.0, 1.0) } else { (1.0, 1.0 - (y - 0.5) * 2.0) };
                let color = Srgba::from_hsb(Hsb { h: x.min(0.9999) * 360.0, s, b });
                gamut.map_or(color, |g| g(color))
            }
            RampKind::Grayscale => Srgba::new(1.0 - x, 1.0 - x, 1.0 - x, 1.0),
            RampKind::Between => {
                let [a, b] = ends;
                let mix = |from: f32, to: f32| from + (to - from) * x;
                Srgba::new(mix(a.r, b.r), mix(a.g, b.g), mix(a.b, b.b), mix(a.a, b.a))
            }
        };
        let web = |v: f32| if web_safe { (unit(v) * 5.0).round() / 5.0 } else { unit(v) };
        Srgba::new(web(color.r), web(color.g), web(color.b), unit(color.a))
    }

    fn gamut_fn(&self) -> Option<&dyn Fn(Srgba) -> Srgba> {
        self.gamut.as_ref().map(|gamut| &*gamut.0 as &dyn Fn(Srgba) -> Srgba)
    }

    /// The pick at the fractions (`fx`, `fy`) of the bar, with where it is (a web-safe ramp's pixel centre).
    fn spot_at(&self, ends: [Srgba; 2], fx: f32, fy: f32, other: bool, size: (usize, usize)) -> Spot {
        let at = if self.web_safe { pixel_centre(fx, fy, size) } else { (fx, fy) };
        let pick = RampPick::new(Self::color_at(self.kind, self.web_safe, self.gamut_fn(), ends, at.0, at.1), other);
        Spot { at, pick, kind: self.kind, web_safe: self.web_safe }
    }

    /// Where `spot` is marked on the bar showing `ends`: while the colour it set is still its target's in `marked`, on
    /// the same kind and web flag, where the bar still shows it, or on a `Between` ramp at the end that holds it now.
    fn mark_of(&self, spot: Spot, ends: [Srgba; 2]) -> Option<(f32, f32)> {
        let current = self.marked?[usize::from(spot.pick.other)];
        if spot.kind != self.kind || spot.web_safe != self.web_safe || !same_color(current, spot.pick.color) {
            return None;
        }
        let (x, y) = spot.at;
        if same_color(Self::color_at(self.kind, self.web_safe, self.gamut_fn(), ends, x, y), spot.pick.color) {
            return Some(spot.at);
        }
        // A Between ramp of the host's colours: the pick moved an end to the picked colour.
        if self.kind != RampKind::Between {
            return None;
        }
        let end = ends.iter().position(|end| same_color(*end, spot.pick.color))?;
        Some((end as f32, y))
    }

    /// The bar's rect and the boxes' in the room `rect`.
    fn layout(&self, rect: Rect, style: &ColorRampStyle) -> (Rect, Rect) {
        let boxes_width = if self.boxes { style.boxes.min(rect.width() / 2.0) } else { 0.0 };
        let gap = if self.boxes { style.boxes_gap } else { 0.0 };
        let bar = Rect::from_min_max(rect.min, pos2((rect.right() - boxes_width - gap).max(rect.left()), rect.bottom()));
        (bar, Rect::from_min_max(pos2(rect.right() - boxes_width, rect.top()), rect.max))
    }

    /// The colours of the mesh for `ends`: 49 by 9 vertices, or one sample per pixel for a web-safe ramp.
    fn colors(&self, cache: &mut Cache, ends: [Srgba; 2], size: (usize, usize)) -> Arc<Vec<Color32>> {
        let mut hasher = DefaultHasher::new();
        (self.kind, self.web_safe).hash(&mut hasher);
        if self.web_safe {
            size.hash(&mut hasher);
        }
        if self.kind == RampKind::Between {
            ends.iter().for_each(|c| [c.r, c.g, c.b, c.a].map(f32::to_bits).hash(&mut hasher));
        }
        if matches!(self.kind, RampKind::Spectrum | RampKind::CmykSpectrum) {
            (self.gamut.is_some(), self.gamut_revision).hash(&mut hasher);
        }
        let signature = hasher.finish();
        if cache.signature == signature && !cache.colors.is_empty() {
            return cache.colors.clone();
        }
        let (cols, rows, half) = if self.web_safe { (size.0, size.1, 0.5) } else { (CELLS_X + 1, CELLS_Y + 1, 0.0) };
        let mut colors = Vec::with_capacity(cols * rows);
        for row in 0..rows {
            for col in 0..cols {
                let (x, y) = ((col as f32 + half) / size.0 as f32, (row as f32 + half) / size.1 as f32);
                colors.push(Color32::from(Self::color_at(self.kind, self.web_safe, self.gamut_fn(), ends, x, y)));
            }
        }
        *cache = Cache { signature, colors: Arc::new(colors) };
        cache.colors.clone()
    }
}

/// `pos` as fractions of `bar`, kept inside it.
fn fractions(bar: Rect, pos: Pos2) -> (f32, f32) {
    let along = |p: f32, from: f32, length: f32| if length > 0.0 && p.is_finite() { ((p - from) / length).clamp(0.0, 1.0) } else { 0.0 };
    (along(pos.x, bar.left(), bar.width()), along(pos.y, bar.top(), bar.height()))
}

/// The cell of the grid under the fractions (`fx`, `fy`).
fn cell_of(fx: f32, fy: f32) -> (usize, usize) {
    (((fx * CELLS_X as f32) as usize).min(CELLS_X - 1), ((fy * CELLS_Y as f32) as usize).min(CELLS_Y - 1))
}

/// The smooth ramp keeps its fixed grid. For flat bands the grid follows the physical display.
fn grid_size(bar: Rect, web_safe: bool, pixels_per_point: f32) -> (usize, usize) {
    if !web_safe {
        return (CELLS_X, CELLS_Y);
    }
    let pixels = |length: f32| (length * pixels_per_point).round().max(1.0) as usize;
    (pixels(bar.width()), pixels(bar.height()))
}

fn pixel_centre(fx: f32, fy: f32, size: (usize, usize)) -> (f32, f32) {
    let centre = |at: f32, count: usize| {
        let index = ((at * count as f32) as usize).min(count - 1);
        (index as f32 + 0.5) / count as f32
    };
    (centre(fx, size.0), centre(fy, size.1))
}

/// The centre of `cell` as fractions of the bar.
fn centre_of(cell: (usize, usize)) -> (f32, f32) {
    ((cell.0 as f32 + 0.5) / CELLS_X as f32, (cell.1 as f32 + 0.5) / CELLS_Y as f32)
}

/// The cursor after the key `mv`: arrows one cell (ten with `far`), Home and End the row's ends, Page Up and Page Down
/// the top and bottom rows.
fn moved(cursor: (usize, usize), mv: NavMove, far: bool) -> (usize, usize) {
    let by = if far { FAR } else { 1 };
    let along = |at: usize, delta: i64, n: usize| (at as i64 + delta).clamp(0, n as i64 - 1) as usize;
    match mv {
        NavMove::Forward => (along(cursor.0, by, CELLS_X), cursor.1),
        NavMove::Back => (along(cursor.0, -by, CELLS_X), cursor.1),
        NavMove::Down => (cursor.0, along(cursor.1, by, CELLS_Y)),
        NavMove::Up => (cursor.0, along(cursor.1, -by, CELLS_Y)),
        NavMove::Start => (0, cursor.1),
        NavMove::End => (CELLS_X - 1, cursor.1),
        NavMove::PageUp => (cursor.0, 0),
        NavMove::PageDown => (cursor.0, CELLS_Y - 1),
        _ => cursor,
    }
}

impl Component for ColorRamp<'_> {
    const DISABLED: DisabledLook = DisabledLook::Faded;
    const SINGLE_VALUE: bool = true;
    const ROLE: Role = Role::GROUP;
    const OVERLAYS: bool = false;
    const KEYS: KeyUse = KeyUse::of(Input::Pointer).with_keep(KeepKeys::BlockArrows);
    type Style = ColorRampStyle;
    type Output = ColorRampOutput;

    fn style(cx: &StyleCx<'_>, _: ColorRampStyleKey) -> ColorRampStyle {
        let tokens = cx.tokens;
        ColorRampStyle {
            // At least a colour band thick: under the Color panel's channel rows it takes the room they leave.
            metrics: Metrics::new().min_size(Vec2::new(tokens.size.length.track, tokens.size.ramp.bar)),
            focus: cx.focus_look(),
            edge: cx.color(tokens.color.line.control_edge),
            boxes: box_side(tokens),
            boxes_gap: tokens.space.gap.tight,
            marker: cx.marker(),
        }
    }

    fn fills(&self) -> Option<Axis> {
        Some(Axis::X)
    }

    /// With [`square_boxes`](ColorRamp::square_boxes), as tall as its two end boxes stacked, each as tall as it is wide;
    /// else the style's least, a color band.
    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        if self.square_boxes { Vec2::new(0.0, cx.style.boxes * LEAST_SIDES) } else { Vec2::ZERO }
    }

    fn fill_most(&self, style: &ColorRampStyle) -> Option<f32> {
        self.square_boxes.then_some(style.boxes * MOST_SIDES)
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn parts(&mut self, rect: Rect, cx: &mut PartsCx<'_, Self>) {
        let (bar, boxes) = self.layout(rect, cx.style);
        cx.part(BAR, bar).sense(Sense::DRAG | Sense::SETS_ON_PRESS | Sense::CLICK).focusable().value_part();
        if self.boxes {
            let half = boxes.center().y;
            cx.part(WHITE, Rect::from_min_max(boxes.min, pos2(boxes.right(), half))).sense(Sense::CLICK).focusable();
            cx.part(BLACK, Rect::from_min_max(pos2(boxes.left(), half), boxes.max)).sense(Sense::CLICK).focusable();
        }
    }

    fn bind(&mut self) -> Option<BindMut<'_, RampPick>> {
        Some(self.pick.reborrow())
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        let (bar, _) = self.layout(cx.rect, cx.style);
        let size = grid_size(bar, self.web_safe, cx.ctx.pixels_per_point());
        let configured = self.ends.unwrap_or_else(Self::default_ends);
        let press = cx.part(BAR).press;
        if primary(&press) && matches!(press.phase, PressPhase::Down { .. }) {
            *cx.memory::<Held>() = Held { shift: press.mods.shift, alt: press.mods.alt, cmd: press.mods.cmd, ends: Some(configured) };
        }
        let held = *cx.memory::<Held>();
        let running = cx.gesture().is_some();
        let ends = if running || press.phase.is_press() { held.ends.unwrap_or(configured) } else { configured };
        self.shown_ends = ends;
        let mut cursor = cx.memory::<Cursor>().0.unwrap_or((0, CELLS_Y / 2));
        if primary(&press) && self.recolor_clicks && held.cmd {
            if matches!(press.phase, PressPhase::Release { click: true, .. }) {
                self.recolor = Some(RampRecolor::new(held.shift, held.alt));
            }
        } else if primary(&press) && !held.shift {
            let mut picked = None;
            let mut spot = None;
            cx.follow_press(BAR, |pos| {
                let (fx, fy) = fractions(bar, pos);
                picked = Some(cell_of(fx, fy));
                let at = self.spot_at(ends, fx, fy, held.alt, size);
                spot = Some(at);
                Some(at.pick)
            });
            cursor = picked.unwrap_or(cursor);
            if spot.is_some() {
                cx.memory::<PreviewPick>().0 = spot;
            }
        } else if let PressPhase::Release { pos, click: true, .. } = press.phase
            && primary(&press)
        {
            // Shift+click cycles the ends instead of picking.
            let (fx, fy) = fractions(bar, pos);
            cursor = cell_of(fx, fy);
            self.cycle = true;
        }
        self.menu_at = context_click(&press);
        let bar_active = cx.active_part() == Some(BAR.into());
        while let Some((mv, mods)) = cx.intents().take_move() {
            if bar_active && !running {
                cursor = moved(cursor, mv, mods.extend);
            }
        }
        // Alt at a key or AccessKit activation is in the pass's modifiers, at a click in the press's.
        let activation_alt = cx.activation().is_some_and(|activation| activation.mods.alt);
        if !running && matches!(cx.part_activated(BAR), Some(FireSource::Key | FireSource::Access)) {
            let (fx, fy) = centre_of(cursor);
            let spot = self.spot_at(ends, fx, fy, activation_alt, size);
            cx.memory::<LastPick>().0 = Some(spot);
            cx.set(spot.pick);
        }
        for (key, color) in [(WHITE, Srgba::rgb(1.0, 1.0, 1.0)), (BLACK, Srgba::rgb(0.0, 0.0, 0.0))] {
            let other = match cx.part_activated(key) {
                None => continue,
                Some(FireSource::Pointer) => cx.part(key).press.mods.alt,
                Some(_) => activation_alt,
            };
            cx.memory::<LastPick>().0 = None;
            cx.set(RampPick::new(color, other));
        }
        cx.memory::<Cursor>().0 = Some(cursor);
        let preview = cx.memory::<PreviewPick>().0;
        if !running && let Some(spot) = preview {
            // The drag is over: its last preview is the pick when the host still holds that colour, and nothing when the
            // host cancelled the drag and restored the colour from before it.
            cx.memory::<PreviewPick>().0 = None;
            if self.mark_of(spot, ends).is_some() {
                cx.memory::<LastPick>().0 = Some(spot);
            }
        }
        let preview = cx.memory::<PreviewPick>().0;
        let last = cx.memory::<LastPick>().0;
        self.mark = preview.or(last).and_then(|spot| self.mark_of(spot, ends));
        self.cursor = cursor;
        let mut cache = std::mem::take(cx.memory::<Cache>());
        self.colors = self.colors(&mut cache, ends, size);
        *cx.memory::<Cache>() = cache;
    }

    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        let words = cx.words::<ColorRampWords>();
        let bar = access.node(BAR, Role::GROUP);
        bar.name = Name::Text(cx.env.resolve(&cx.label()).as_str().to_owned());
        if let Some(kind) = &self.kind_name {
            bar.value(cx.env.resolve(kind).as_str().to_owned());
        }
        if self.boxes {
            access.node(WHITE, Role::BUTTON).name = Name::Text(words.white.as_str().to_owned());
            access.node(BLACK, Role::BUTTON).name = Name::Text(words.black.as_str().to_owned());
        }
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let (bar, boxes) = self.layout(cx.rect, cx.style);
        let painter = ui.content_painter(cx);
        let size = grid_size(bar, self.web_safe, cx.ctx.pixels_per_point());
        painter.painter.add(ramp_mesh(bar, &self.colors, self.web_safe, size));
        let draw = ui.draw();
        draw.stroke(&PaintShape::Rect(bar, CornerRadius::ZERO), StrokeWidth::Thin, cx.style.edge);
        if cx.focus_visible() && cx.active_part() == Some(BAR.into()) {
            let (fx, fy) = centre_of(self.cursor);
            let at = pos2(bar.left() + bar.width() * fx, bar.top() + bar.height() * fy);
            draw.marker(&cx.style.marker, &Marker::hollow(at));
        }
        if let Some((fx, fy)) = self.mark {
            draw.marker(&cx.style.marker, &Marker::hollow(pos2(bar.left() + bar.width() * fx, bar.top() + bar.height() * fy)));
        }
        if self.boxes {
            let half = boxes.center().y;
            let white = Rect::from_min_max(boxes.min, pos2(boxes.right(), half));
            let black = Rect::from_min_max(pos2(boxes.left(), half), boxes.max);
            draw.data_fill(&PaintShape::Rect(white, CornerRadius::ZERO), DataColor::new(Color32::from(Srgba::WHITE)));
            draw.data_fill(&PaintShape::Rect(black, CornerRadius::ZERO), DataColor::new(Color32::from(Srgba::BLACK)));
            draw.stroke(&PaintShape::Rect(boxes, CornerRadius::ZERO), StrokeWidth::Thin, cx.style.edge);
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> ColorRampOutput {
        let (cycle, menu_at, recolor) = (self.cycle, self.menu_at, self.recolor);
        ColorRampOutput { edit: cx.edit_response(), cycle, menu_at, recolor }
    }
}

/// The ramp mesh over `bar`: shaded vertices or flat runs of equal web colours.
fn ramp_mesh(bar: Rect, colors: &[Color32], flat: bool, size: (usize, usize)) -> Mesh {
    let mut mesh = Mesh::default();
    let at = |i: usize, j: usize| pos2(bar.left() + bar.width() * i as f32 / size.0 as f32, bar.top() + bar.height() * j as f32 / size.1 as f32);
    if flat {
        for (j, row) in colors.chunks_exact(size.0).enumerate() {
            let mut start = 0;
            for run in row.chunk_by(|a, b| a == b) {
                let end = start + run.len();
                mesh.add_colored_rect(Rect::from_min_max(at(start, j), at(end, j + 1)), run[0]);
                start = end;
            }
        }
        return mesh;
    }
    for j in 0..=CELLS_Y {
        for i in 0..=CELLS_X {
            mesh.colored_vertex(at(i, j), colors.get(j * (CELLS_X + 1) + i).copied().unwrap_or(Color32::from(Srgba::BLACK)));
        }
    }
    let row = (CELLS_X + 1) as u32;
    for j in 0..CELLS_Y as u32 {
        for i in 0..CELLS_X as u32 {
            let a = j * row + i;
            mesh.add_triangle(a, a + 1, a + row + 1);
            mesh.add_triangle(a, a + row + 1, a + row);
        }
    }
    mesh
}
