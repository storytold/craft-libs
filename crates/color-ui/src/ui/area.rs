//! [`ColorArea`]: two components of a colour across and down a field, the others fixed.

use super::channels::{QUANTIZE_CELLS, channel_range, channel_step, quantized, settled, snapped, spoken, unset_values};
use super::ramp::Gamut;
use crate::AreaMode;
use craft_behavior::{EditEvent, Flow, Insets, Metrics, Mixed, Proposal, Sense};
use craft_theme::{ModelValues, Srgba};
use craft_ui::contract::{
    Access, Bind, BindMut, Common, Component, Cx, DisabledLook, Edit as _, EditResponse, MeasureCx, PaintUi, Props as _, Role, Sizing,
    WordSetCx as _, style_of,
};
use craft_ui::primitives::ContentPainterCx;
use craft_ui::runtime::env::Label;
use craft_ui::runtime::memory::Remember as _;
use craft_ui::style::{ComponentStyle, MarkerLook, StyleColor, StyleCx};
use craft_ui::value_drag::{PointMark, PointPicker};
use egui::{Color32, Mesh, Painter, Pos2, Rect, Stroke, Vec2, pos2};

#[cfg(feature = "suite")]
pub(crate) mod stories;

#[cfg(all(test, feature = "screen-testing"))]
#[path = "area_wheel_tests.rs"]
pub(crate) mod area_wheel_tests;

/// Vertices along each side of the area's colour mesh (PhotoCraft's 32).
const MESH: usize = 32;

/// Cells along each side of the gamut shading grid.
const GRID: usize = 16;

/// The style of a colour area: the field is a point picker, which brings its own look.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct ColorAreaStyle {
    /// The least size. The field fills its rect: padding only makes it larger, and it has no gap.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The fill of a cell the gamut moves (`surface.scrim`).
    pub scrim: StyleColor,
    /// The lines round the cells the gamut moves: the halo is the dark one and the ring the light one.
    #[style(closed = "it only colours the lines round the gamut's cells; the point picker draws the field's marker from its own style")]
    marker: MarkerLook,
}

/// The 2D field of a colour picker: two components of the colour across and down, the others fixed, as an
/// [`AreaMode`] lays them out (PhotoCraft's Color Picker field). It shows a `PointPicker` over the mode's two
/// channels, with the colours of the field as the picker's backdrop, so pointer, keys and AccessKit are the
/// picker's: a press jumps the point there, a drag follows the pointer (also outside the area, where the value stays
/// at the edge), the arrow keys step the across and down components (Up raises the down one, Shift steps ten) and a
/// step is the channel's (1 degree, 1 percent, 1 of 255, 0.001 of chroma). Wheel input does not edit the field.
///
/// The host gives the colour as the mode's model values and gets them back with only the area's two components
/// changed, so a host that keeps the values it was sent keeps the hue of a grey and the hue and saturation of black.
/// The area keeps its axes right to left: across still grows to the right. Its value text names both components
/// ("Saturation 40 %, Brightness 70 %", from [`names`](ColorArea::names)).
///
/// Its size comes from its [`shape`](ColorArea::shape), never from the room: the compact pickers' field at plot
/// proportions, or the Color Picker dialog's square. With `Props::sizing(Sizing::Fill)` it takes the room on both axes
/// instead, however small (the Color panel's field, as tall as its dock group leaves it).
#[derive(craft_ui::contract::Component, craft_ui::contract::Props)]
pub struct ColorArea<'a> {
    #[common]
    common: Common,
    mode: AreaMode,
    values: Bind<'a, ModelValues>,
    /// Keeps the field's primary edit through bare Escape until its release.
    #[prop]
    keep_primary_drag_on_escape: bool,
    /// Whether the mouse wheel steps the point over the field: on by default, off for the Full Color Picker's field.
    #[prop]
    wheel_steps: bool,
    /// Puts the colour the area reports on this many levels (at least two) per red, green and blue channel, whatever
    /// the mode: a web-safe field has 6. The pointer takes the nearest such colour to the point on the channels'
    /// steps, and a key step goes on by the channel's step until the colour is a different one. The field
    /// shows flat cells of the snapped colours.
    #[prop]
    quantize: Option<usize>,
    /// The names of the across and down components in the value text; the model's channel names without them.
    #[prop]
    names: Option<[Label; 2]>,
    /// The size of an area that does not fill its room; plot proportions by default.
    #[prop]
    shape: AreaShape,
    /// The host's gamut: a cell of the 16 × 16 grid whose centre colour it moves is shaded with `surface.scrim`, with
    /// a dark line under a light one along the edges between shaded and unshaded cells; drawn under the marker.
    #[prop]
    gamut: Option<Gamut<'a>>,
    /// Hide the point marker while this color area owns a held primary press.
    #[prop]
    hide_marker_while_pressed: bool,
    /// With [`quantize`](ColorArea::quantize), marks the click or release point rather than the snapped colour's cell,
    /// until the colour changes otherwise (the Color Picker dialog's Only Web Colors field).
    #[prop]
    mark_at_pointer: bool,
    pending_snap: Option<FieldSnap>,
}

/// The color reported for the last pointer proposal, before snapping can move the strip as well as the field.
#[derive(Clone, Copy)]
struct FieldSnap {
    mode: AreaMode,
    levels: usize,
    point: [f64; 2],
    color: Srgba,
}

/// The size of a [`ColorArea`] that does not fill its room.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum AreaShape {
    /// `size.plot.width` wide and `size.plot.height` tall: the field of the Color panel's popover and the compact
    /// pickers, wider than tall.
    #[default]
    Plot,
    /// A square `size.plot.width` on a side: the Color Picker dialog's field, as Photoshop's.
    Square,
}

#[cfg(all(test, feature = "screen-testing"))]
#[path = "area_escape_drag_tests.rs"]
pub(crate) mod area_escape_drag_tests;

impl<'a> ColorArea<'a> {
    /// An area named `label` ("Saturation and brightness") showing `values`, values of `mode`'s model. While they are
    /// mixed, the field shows and sets the colours around pure red (black in the RGB modes).
    pub fn new(label: impl Into<Label>, mode: AreaMode, values: Bind<'a, ModelValues>) -> Self {
        ColorArea {
            common: Common::new(),
            mode,
            values,
            keep_primary_drag_on_escape: false,
            wheel_steps: true,
            quantize: None,
            names: None,
            shape: AreaShape::Plot,
            gamut: None,
            hide_marker_while_pressed: false,
            mark_at_pointer: false,
            pending_snap: None,
        }
        .label(label)
        .ltr_axis()
    }

    /// The across and down channels of the mode's model.
    fn channels(&self) -> [usize; 2] {
        self.mode.area()
    }

    fn levels(&self) -> Option<usize> {
        self.quantize.map(|levels| levels.max(2))
    }

    /// The padding round the field of this area where `cx` is: its picker's.
    pub(crate) fn field_padding(&self, cx: &StyleCx<'_>) -> Insets {
        style_of(cx, &self.picker(None, false, None)).metrics.padding
    }

    /// The field of an area shown at `rect`, less its [`padding`](ColorArea::field_padding): where the colours lie and the
    /// pointer picks. An area flows left to right.
    pub(crate) fn field_in(rect: Rect, padding: Insets) -> Rect {
        Flow::new(rect, false).inset(padding)
    }

    /// The values the pointer at `at` picks in `field`: the picker's own point-to-value mapping, then the settle and
    /// quantise steps. `ColorHud` drives it with the host's pointer.
    pub(crate) fn value_at(&self, field: Rect, values: &ModelValues, at: Pos2) -> ModelValues {
        let mut mine = *values;
        if let Some(point) = self.picker(Some(values), false, None).value_at(field, at) {
            self.settle_into(&mut mine, point.map(Some));
        }
        mine
    }

    /// Where `values` stands in `field`: the picker's own value-to-point mapping.
    pub(crate) fn point_in(&self, field: Rect, values: &ModelValues) -> Pos2 {
        let [across, down] = self.channels();
        let picker = self.picker(Some(values), false, None);
        picker.position([values.values[across], values.values[down]].map(f64::from), picker.plot(field))
    }

    /// Writes the area's two components from `point` (an axis that is `None` stays) onto `mine`, settled on the
    /// channel's step and then on the quantised colour: the one rule for what the area reports.
    fn settle_into(&self, mine: &mut ModelValues, point: [Option<f64>; 2]) {
        let model = self.mode.model();
        for (channel, value) in self.channels().into_iter().zip(point) {
            if let Some(value) = value {
                mine.values[channel] = settled(model, channel, value as f32);
            }
        }
        if let Some(levels) = self.levels() {
            *mine = quantized(model, mine, levels);
        }
    }

    /// The values the field is painted around and edited from: `shown`, or the ones it starts from without any.
    fn base(&self, shown: Option<&ModelValues>) -> ModelValues {
        shown.copied().unwrap_or_else(|| unset_values(self.mode.model()))
    }

    /// The shading of the cells the gamut moves, `None` without a gamut. The flags are computed here, in the pass, so the
    /// backdrop closure owns plain data: `Gamut` is not `Clone`.
    fn shading(&self, base: &ModelValues, style: &ColorAreaStyle) -> Option<Shading> {
        let gamut = self.gamut.as_ref()?;
        let at = field_at(self.mode, *base);
        let mut flags = [false; GRID * GRID];
        for (index, flag) in flags.iter_mut().enumerate() {
            let (col, row) = (index % GRID, index / GRID);
            let centre = |at: usize| (at as f32 + 0.5) / GRID as f32;
            *flag = gamut.nearest(at(centre(col), centre(row))).is_some();
        }
        let (dark, light) = (style.marker.halo, style.marker.ring);
        Some(Shading {
            flags,
            scrim: style.scrim.egui(),
            dark: Stroke::new(style.marker.ring_width, dark.egui()),
            light: Stroke::new(style.marker.halo_width, light.egui()),
        })
    }

    /// The picker over `shown`; with `field` its backdrop paints the colours of the field (`shading` over them).
    fn picker<'c>(&self, shown: Option<&ModelValues>, field: bool, shading: Option<Shading>) -> PointPicker<'c> {
        let model = self.mode.model();
        let [across, down] = self.channels();
        let base = self.base(shown);
        let point = match shown {
            Some(values) => Mixed::each([values.values[across], values.values[down]].map(f64::from)),
            None => [Mixed::Mixed; 2],
        };
        let (x, y) = (channel_range(model, across), channel_range(model, down));
        let y = *y.end()..=*y.start();
        let steps = [across, down].map(|channel| channel_step(model, channel));
        let (mode, levels) = (self.mode, self.levels());
        let mut picker = PointPicker::new(Bind::given(point), x, y).steps(steps).mark(PointMark::Ring).wheel_steps(self.wheel_steps);
        if let Some(levels) = levels {
            let color = move |point: [f64; 2]| {
                let mut values = base;
                values.values[across] = settled(model, across, point[0] as f32);
                values.values[down] = settled(model, down, point[1] as f32);
                quantized(model, &values, levels)
            };
            let pending = self.pending_snap.filter(|pending| pending.mode == mode && pending.levels == levels);
            let shown_color = model.to_srgb(&base.values).to_rgba();
            picker = picker
                .same(move |from, to| color(from) == color(to))
                .host_same(move |from, to| {
                    if let Some(last) = pending.filter(|last| last.point == from) {
                        return last.color.to_rgba() == shown_color;
                    }
                    color(from) == color(to)
                })
                .mark_at_pointer(self.mark_at_pointer)
                .mark_context(context(mode, &base));
        }
        if field {
            picker
                .keep_primary_drag_on_escape(self.keep_primary_drag_on_escape)
                .backdrop(move |painter: &ContentPainterCx, plot: Rect| paint_field(painter, plot, mode, &base, levels, shading))
        } else {
            picker
        }
    }
}

impl Component for ColorArea<'_> {
    const SINGLE_VALUE: bool = true;
    const ROLE: Role = Role::GROUP;
    const DISABLED: DisabledLook = DisabledLook::Faded;
    const PARTS: bool = false;
    const STOPS: bool = false;
    const OVERLAYS: bool = false;
    type Style = ColorAreaStyle;
    type Output = EditResponse<ModelValues>;

    fn style(cx: &StyleCx<'_>, _: ColorAreaStyleKey) -> ColorAreaStyle {
        ColorAreaStyle { metrics: Metrics::new(), scrim: cx.color(cx.tokens.color.surface.scrim), marker: cx.marker() }
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        // An area that fills its room (the Color panel's, as tall as its group leaves it) is at least a hit target and
        // square on the width it is offered.
        if cx.resolved.sizing() == Some(Sizing::Fill) {
            return match cx.proposal {
                Proposal::Min => Vec2::splat(cx.tokens.size.hit.target),
                Proposal::Width(width) | Proposal::Size(Vec2 { x: width, .. }) => Vec2::splat(width),
                _ => Vec2::splat(cx.tokens.size.plot.width),
            };
        }
        let plot = &cx.tokens.size.plot;
        match self.shape {
            AreaShape::Plot => Vec2::new(plot.width, plot.height),
            AreaShape::Square => Vec2::splat(plot.width),
        }
    }

    fn bind(&mut self) -> Option<BindMut<'_, ModelValues>> {
        Some(self.values.reborrow())
    }

    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        let Some(values) = cx.value() else { return };
        let model = self.mode.model();
        let channels = self.channels();
        let names = match &self.names {
            Some(names) => names.clone().map(|name| cx.env.resolve(&name).as_str().to_owned()),
            None => channels.map(|channel| model.channels()[channel].name.to_owned()),
        };
        let text = |at: usize| spoken(&names[at], model, channels[at], values.values[channels[at]]);
        access.value(format!("{}, {}", text(0), text(1)));
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        if self.levels().is_some() {
            self.pending_snap = *cx.memory::<Option<FieldSnap>>();
        }
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let shading = self.shading(&self.base(cx.value()), cx.style);
        let picker = self.picker(cx.value(), true, shading).label(cx.label()).hide_marker_while_pressed(self.hide_marker_while_pressed);
        let edit = ui.inner("picker", cx.rect, picker);
        let model = self.mode.model();
        let start = self.base(None);
        let held = self.pending_snap.filter(|held| held.mode == self.mode && Some(held.levels) == self.levels());
        cx.adopt(&edit, &start, |point, mine| {
            let point = point.each_ref().map(|axis| axis.same().copied());
            // A release at the last proposed point keeps the already settled preview, even if its strip changed.
            if !held.is_some_and(|held| held.point.map(Some) == point && held.color.to_rgba() == model.to_srgb(&mine.values).to_rgba()) {
                self.settle_into(mine, point);
            }
        });
        if let (Some(levels), Some(event)) = (self.levels(), edit.events.last()) {
            self.pending_snap = match event {
                EditEvent::Update { value, .. } => match value.each_ref().map(Mixed::same) {
                    [Some(&x), Some(&y)] => {
                        let mut settled = self.base(cx.value());
                        self.settle_into(&mut settled, [Some(x), Some(y)]);
                        Some(FieldSnap { mode: self.mode, levels, point: [x, y], color: model.to_srgb(&settled.values) })
                    }
                    _ => None,
                },
                _ => None,
            };
        }
    }

    fn finish(self, mut cx: Cx<'_, Self>) -> EditResponse<ModelValues> {
        if self.levels().is_some() || cx.recall::<Option<FieldSnap>>().is_some() {
            *cx.memory::<Option<FieldSnap>>() = self.pending_snap;
        }
        cx.edit_response()
    }
}

/// The cells of the gamut shading and how they are drawn. `flags[row * GRID + col]` is whether the cell is shaded, row 0
/// at the top and col 0 at the left.
#[derive(Clone, Copy)]
struct Shading {
    flags: [bool; GRID * GRID],
    scrim: Color32,
    dark: Stroke,
    light: Stroke,
}

/// A hash of `mode` and all of `values`, the area's channels and the others: the context its pointer mark is kept in.
/// The mode is in it because two modes of one model can show the same point over the same values (a grey in Red and
/// Green mode) while the point means other channels.
fn context(mode: AreaMode, values: &ModelValues) -> u64 {
    use std::hash::{Hash as _, Hasher as _};
    let mut hasher = std::hash::DefaultHasher::new();
    mode.hash(&mut hasher);
    values.values.iter().for_each(|value| value.to_bits().hash(&mut hasher));
    hasher.finish()
}

/// The colour at (`fx`, `fy`) of the field around `base`: across grows right and down grows from the top.
fn field_at(mode: AreaMode, base: ModelValues) -> impl Fn(f32, f32) -> Srgba {
    let model = mode.model();
    let [across, down] = mode.area();
    let (x, y) = (channel_range(model, across), channel_range(model, down));
    move |fx, fy| {
        let mut values = base;
        values.values[across] = egui::lerp(*x.start() as f32..=*x.end() as f32, fx);
        values.values[down] = egui::lerp(*y.end() as f32..=*y.start() as f32, fy);
        mode.model().to_srgb(&values.values)
    }
}

/// Paints the colours of the field in `plot`: a mesh blending between 32 by 32 vertices, or with `levels` flat cells
/// of the snapped colours; then the gamut `shading`.
fn paint_field(painter: &ContentPainterCx, plot: Rect, mode: AreaMode, base: &ModelValues, levels: Option<usize>, shading: Option<Shading>) {
    let at = field_at(mode, *base);
    let mut mesh = Mesh::default();
    match levels {
        Some(levels) => flat_cells(&mut mesh, plot, &at, levels),
        None => smooth_mesh(&mut mesh, plot, MESH, &at),
    }
    painter.painter.add(mesh);
    if let Some(shading) = shading {
        paint_shading(&painter.painter, plot, &shading);
    }
}

/// Fills the shaded cells and draws the lines between shaded and unshaded neighbours, the dark one first so the light
/// one lies over it.
fn paint_shading(painter: &Painter, plot: Rect, shading: &Shading) {
    let cell = plot.size() / GRID as f32;
    let point = |col: usize, row: usize| pos2(plot.left() + col as f32 * cell.x, plot.top() + row as f32 * cell.y);
    let shaded = |col: usize, row: usize| shading.flags[row * GRID + col];
    let mut edges = Vec::new();
    for row in 0..GRID {
        for col in 0..GRID {
            let here = shaded(col, row);
            if here {
                painter.rect_filled(Rect::from_min_size(point(col, row), cell), 0.0, shading.scrim);
            }
            if col + 1 < GRID && here != shaded(col + 1, row) {
                edges.push([point(col + 1, row), point(col + 1, row + 1)]);
            }
            if row + 1 < GRID && here != shaded(col, row + 1) {
                edges.push([point(col, row + 1), point(col + 1, row + 1)]);
            }
        }
    }
    for stroke in [shading.dark, shading.light] {
        for edge in &edges {
            painter.line_segment(*edge, stroke);
        }
    }
}

/// The colours as a mesh of `steps` by `steps` vertices over `plot`, blending between them; `at` gives the colour at a
/// fraction across and down.
pub fn smooth_mesh(mesh: &mut Mesh, plot: Rect, steps: usize, at: &dyn Fn(f32, f32) -> Srgba) {
    let last = (steps - 1) as f32;
    for row in 0..steps {
        for col in 0..steps {
            let (fx, fy) = (col as f32 / last, row as f32 / last);
            mesh.colored_vertex(pos2(egui::lerp(plot.x_range(), fx), egui::lerp(plot.y_range(), fy)), at(fx, fy).into());
        }
    }
    for row in 0..steps - 1 {
        for col in 0..steps - 1 {
            let a = (row * steps + col) as u32;
            let b = a + steps as u32;
            mesh.add_triangle(a, a + 1, b + 1);
            mesh.add_triangle(a, b + 1, b);
        }
    }
}

/// The colours as `QUANTIZE_CELLS` by `QUANTIZE_CELLS` flat cells, each the snapped colour at its centre.
fn flat_cells(mesh: &mut Mesh, plot: Rect, at: &dyn Fn(f32, f32) -> Srgba, levels: usize) {
    let n = QUANTIZE_CELLS;
    let (w, h) = (plot.width() / n as f32, plot.height() / n as f32);
    for row in 0..n {
        for col in 0..n {
            let (fx, fy) = ((col as f32 + 0.5) / n as f32, (row as f32 + 0.5) / n as f32);
            let min = pos2(plot.left() + col as f32 * w, plot.top() + row as f32 * h);
            mesh.add_colored_rect(Rect::from_min_size(min, Vec2::new(w, h)), snapped(at(fx, fy), levels).into());
        }
    }
}

#[cfg(all(test, feature = "screen-testing"))]
#[path = "area_marker_drag_tests.rs"]
pub(crate) mod area_marker_drag_tests;

#[cfg(all(test, feature = "screen-testing"))]
#[path = "area_web_marker_tests.rs"]
pub(crate) mod area_web_marker_tests;
