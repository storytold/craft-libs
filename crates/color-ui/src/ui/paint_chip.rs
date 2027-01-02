//! [`PaintChip`] (F04.06): a shape's fill or stroke paint as a chip that opens a popover with No
//! Color, Solid and Gradient, as PhotoCraft's shape options bar and Properties panel; and
//! [`PaintList`], named paints in rows with their chips.
//!
//! The gradient editor is craft-draw's, and craft-draw depends on craft-color-ui, so the chip takes
//! the editor's body from the host ([`PaintChip::gradient_editor`]); so do the Pattern and Picture
//! tabs ([`PaintChip::pattern_editor`], [`PaintChip::picture_editor`]: craft-draw's
//! `PatternFillEditor` and `PictureFillEditor`).

use craft_behavior::Mixed;
use craft_behavior::{Axis, EditEvent, EditEvents, Metrics, PartKey};
use craft_cms::convert::CmykConverter;
use craft_i18n::Direction;
use craft_keymap::Mods;
use craft_theme::Srgba;
use craft_ui::buttons::{Button, PopupMark};
use craft_ui::choice::{ChoiceWords, RingWell, Segmented, Swatch, SwatchStyle, paint_mixed_ring, paint_mixed_ring_in, paint_ring, paint_ring_edges};
use craft_ui::contract::{
    Access, Activation, Bind, Common, Component, Cx, DisabledLook, Edit as _, EditResponse, Entry, Meta as _, Outcome, Overlay, OverlayUi,
    Overlays as _, Pages, PaintUi, PartsCx, Pointer as _, PopupKind, Props as _, Remember as _, Role, Show as _, ShowContainer as _, Validity,
    WordSetCx as _,
};
use craft_ui::controls::disclosure::{ArrowForm, DisclosureGlyph, DropdownArrow};
use craft_ui::layout_components::Row;
use craft_ui::patterns::presets::{DefaultOpen, PresetBrowser, PresetEvent, PresetRowMenu, PresetState};
use craft_ui::primitives::paint_own_mark;
use craft_ui::primitives::textures::CachedTexture;
use craft_ui::primitives::{ContentPainterCx, FacePaint, Glyph, IconSpec, MixedMark, PaintShape, StrokeWidth};
use craft_ui::rails::RailDensity;
use craft_ui::runtime::env::{Env, Label};
use craft_ui::runtime::requests::ColorRequest;
use craft_ui::style::{
    ComponentStyle, DataColor, Flags, FocusLook, State, StateMix, StateSet, StyleColor, StyleCx, SurfaceEdge, SurfaceStyle, UiTokens, grown, marks,
};
use egui::{Color32, Painter, Pos2, Rect, Response, Shape, Stroke, Ui, pos2, vec2};

use super::popover::compact_picker;
use super::swatches::library::{swatch_source_with_none, visible_entries};
use super::{PickedColor, ScreenPickGesture, SwatchKey, SwatchPalette};
use crate::palette::{SwatchColor, SwatchGroup, SwatchPaint};

pub(crate) mod paint_list;
#[cfg(feature = "suite")]
pub(crate) mod stories;

pub use paint_list::{PaintLink, PaintLinkKind, PaintList, PaintListEvent, PaintListOptions, PaintListOutput, PaintRow};

/// A regular chip is this many control heights wide.
const CHIP_WIDTH_IN_HEIGHTS: f32 = 1.5;
/// A row of swatch chips holds this many, a tight gap apart: a one-column rail's cell, or the wider row of a rail with
/// more columns.
const SWATCHES_PER_RAIL_BUTTON: f32 = 3.0;
/// The most tiles a pattern chip draws; a tile so small that more would fit is drawn as one stretched image.
const MAX_TILES: f32 = 4096.0;
/// The No Color diagonal stops this many control heights short of the chip's edges.
const DIAGONAL_INSET_IN_HEIGHTS: f32 = 0.15;
/// The chip's face: a mixed paint shows the colour well's mixed look.
const WELL: PartKey = PartKey::new("well");
/// The swatch list takes its content height up to this many small control heights, then scrolls, as the gradient
/// palette in the Gradient tab does.
const SWATCH_ROWS: f32 = 5.0;
/// On the No Color page, which has no picker, the swatch list takes this many more rows: about the picker's height, so
/// the popover stays as tall as with a solid paint.
const PICKER_ROWS: f32 = 12.0;

craft_ui::words! {
    /// The words of [`PaintChip`] and [`PaintList`], English by default.
    #[non_exhaustive]
    pub struct PaintWords {
        no_color: "paint.noColor" = "No Color";
        solid: "paint.solid" = "Solid";
        gradient: "paint.gradient" = "Gradient";
        pattern: "paint.pattern" = "Pattern";
        picture: "paint.picture" = "Picture";
        /// The chip's value for a screen reader: `{name}` the pattern's name.
        pattern_named: template "paint.patternNamed" = "Pattern: {name}";
        /// The chip's value for a screen reader: `{name}` the picture's name.
        picture_named: template "paint.pictureNamed" = "Picture: {name}";
        /// A row's chip: opens the picker.
        edit: "paintList.edit" = "Edit color";
        hex: "paintList.hex" = "Color";
        invalid: "paintList.invalid" = "Invalid color";
        opacity: "paintList.opacity" = "Opacity";
        detach_style: "paintList.detachStyle" = "Detach style";
        detach_variable: "paintList.detachVariable" = "Detach variable";
        styles: "paintList.styles" = "Color styles";
        /// A row's button: `{name}` the paint it selects the layers of.
        select_users: template "paintList.selectUsers" = "Select layers with {name}";
        add: "paintList.add" = "Add";
        /// A row's button: `{name}` the paint it removes.
        remove: template "paintList.remove" = "Remove {name}";
        /// The popover's button that opens the full Color Picker.
        color_picker: "paint.colorPicker" = "Color Picker…";
        recent: "paint.recent" = "Recently Used Colors";
        swatches: "paint.swatches" = "Swatches";
    }
}

/// A gradient as the chip draws it: stops at 0–1 along a start-to-end ramp. The gradient itself
/// (angle, style, midpoints) is the host's; it gives this preview with the paint.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct GradientPreview {
    /// Stops as (position 0–1, colour), ascending by position.
    pub stops: Vec<(f32, Srgba)>,
    /// Whether the host's gradient runs end to start. The ramp keeps the stops as given; the flag is part of the
    /// preview's value so that a Reverse edit, which leaves the stops alone, still changes the paint the chip sets.
    pub reverse: bool,
    /// The host's painter for the preview's face; it paints over the checker, and `stops` still give the accessible
    /// value.
    pub face: Option<FacePaint>,
}

impl GradientPreview {
    /// The preview shows `face` in the paint well.
    #[must_use]
    pub fn face(mut self, face: FacePaint) -> Self {
        self.face = Some(face);
        self
    }

    /// A preview through `stops`, not reversed.
    pub fn new(stops: Vec<(f32, Srgba)>) -> Self {
        GradientPreview { stops, reverse: false, face: None }
    }

    /// The preview with the gradient reversed or not.
    pub fn reversed(mut self, reverse: bool) -> Self {
        self.reverse = reverse;
        self
    }
}

/// A pattern or picture as the chip draws it: the host's texture of the image (a pattern's tile,
/// tiled across the chip at 1:1; a picture, stretched to it) and its name for a screen reader. The
/// pattern or picture itself is the host's.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct ImagePreview {
    /// "Bubbles", "photo.png".
    pub name: String,
    /// The image's texture, `None` while the host has none (the chip shows the field fill).
    pub texture: Option<CachedTexture>,
}

impl ImagePreview {
    /// A preview of `name` drawn from `texture`.
    pub fn new(name: impl Into<String>, texture: Option<CachedTexture>) -> Self {
        ImagePreview { name: name.into(), texture }
    }
}

/// A paint: none, a solid colour, a gradient, a pattern or a picture. More kinds may come: a
/// `match` on it outside craft-color-ui needs a `_` arm.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum Paint {
    /// No paint.
    None,
    /// A flat colour.
    Solid(Srgba),
    /// A gradient, as the chip previews it.
    Gradient(GradientPreview),
    /// A pattern fill (Photoshop's shape Pattern tab, PowerPoint's Pattern fill).
    Pattern(ImagePreview),
    /// A picture fill (PowerPoint's Picture or texture fill).
    Picture(ImagePreview),
}

/// The kinds of paint, as the chip's tabs and an app's fill-type switch name them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum FillKind {
    #[allow(missing_docs)]
    None,
    #[allow(missing_docs)]
    Solid,
    #[allow(missing_docs)]
    Gradient,
    #[allow(missing_docs)]
    Pattern,
    #[allow(missing_docs)]
    Picture,
}

impl FillKind {
    /// The kind of `paint`.
    pub fn of(paint: &Paint) -> FillKind {
        match paint {
            Paint::None => FillKind::None,
            Paint::Solid(_) => FillKind::Solid,
            Paint::Gradient(_) => FillKind::Gradient,
            Paint::Pattern(_) => FillKind::Pattern,
            Paint::Picture(_) => FillKind::Picture,
        }
    }
}

type PaintEditorFn<'a, T> = Box<dyn FnMut(&mut Ui) -> Option<T> + 'a>;

/// The host's editor body for one fill kind, drawn in the popover: it edits the host's fill and returns the new
/// preview when it changed.
pub struct PaintEditor<'a, T>(PaintEditorFn<'a, T>);

impl<'a, T, F: FnMut(&mut Ui) -> Option<T> + 'a> From<F> for PaintEditor<'a, T> {
    fn from(editor: F) -> Self {
        PaintEditor(Box::new(editor))
    }
}

impl<T> PaintEditor<'_, T> {
    fn show(&mut self, ui: &mut Ui) -> Option<T> {
        (self.0)(ui)
    }
}

/// How large a [`PaintChip`] is; every size paints the same well.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum PaintChipSize {
    /// A control high and 1.5 times as wide: a panel's or an options bar's chip.
    #[default]
    Regular,
    /// A square well of `size.icon.md` in a slot a control high and `space.gap.item` wider than the well: a chip among
    /// a bar's buttons, as a contextual task bar's Fill and Stroke.
    Compact,
    /// A square that opens no popover, the most whole points at which three of them a `space.gap.tight` apart fit the
    /// width its row offers: a tool rail's Color, Gradient and None, three to a row. It is never smaller than the side
    /// at which three fit a one-column tool rail's cell ([`RailDensity::button`], at the density of the rail the chip
    /// is in) and never larger than that cell, so a two-column rail's wider row draws larger chips than a one-column
    /// rail's cell. The side follows the room the row offers each chip; a tool rail shows them in a wrapping
    /// [`Row`](craft_ui::layout_components::Row), which offers each the whole row.
    Swatch,
}

/// The style of a paint chip.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct PaintChipStyle {
    /// The least size. The well, or a compact chip's slot, fills it: padding only makes it larger, and there is no gap.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The focus ring.
    #[style(focus)]
    pub focus: FocusLook,
    /// The well's size. A swatch chip's is its least, which a wider row grows up to `swatch_most`.
    pub well: egui::Vec2,
    /// The slot round a compact chip's well: how much wider than the well it is, and its least height. None for the
    /// other sizes.
    pub slot: egui::Vec2,
    /// The gap between swatch chips in a row: `space.gap.tight`.
    #[style(closed = "the row the chips stand in spaces them by the same token; a `TokenAdjust` changes both")]
    swatch_gap: f32,
    /// The largest side a swatch chip takes in a wide row: a rail button at the rail's density.
    pub swatch_most: f32,
    /// The chip's corners.
    pub radius: egui::CornerRadius,
    /// The outline of a well that is not a ring: `line.control_edge`.
    pub edge: StyleColor,
    /// The fill of No Color, and of a pattern or a picture with no texture yet: `surface.sunken`.
    pub none_fill: StyleColor,
    /// The No Color diagonal.
    pub none_mark: StyleColor,
    /// The swatch look the ring is painted with.
    #[style(closed = "it is the swatch's own style; an `Adjust` of `SwatchStyle` changes both")]
    swatch: SwatchStyle,
    /// The side of the dropdown arrow a chip with [`PopupMark::Menu`] shows after its well.
    pub arrow: f32,
    /// The gap on each side of the arrow, in the room after the well: `space.gap.tight`.
    pub arrow_gap: f32,
    /// The arrow's colour.
    pub arrow_color: StyleColor,
}

impl PaintChipStyle {
    /// The look of the chip's well, as a ring or filled.
    pub(crate) fn well_look(&self, ring: bool) -> WellLook {
        WellLook {
            none_fill: self.none_fill,
            none_mark: self.none_mark,
            edge: self.edge,
            height: self.well.y,
            radius: self.radius,
            ring,
            swatch: self.swatch.clone(),
        }
    }

    /// A swatch chip's side in a row `room` wide: a third of the row less the two gaps between the chips, in whole
    /// points so that three fit a row that has room for them at the least side, at least the least side and at most a
    /// rail button. A row narrower than three chips at the least side keeps the least side and wraps. Without a room,
    /// the least side.
    fn swatch_side(&self, room: Option<f32>) -> f32 {
        let least = self.well.x;
        let Some(room) = room else { return least };
        let share = ((room - (SWATCHES_PER_RAIL_BUTTON - 1.0) * self.swatch_gap) / SWATCHES_PER_RAIL_BUTTON).floor();
        share.clamp(least, self.swatch_most.floor().max(least))
    }
}

/// The last solid colour the chip held: a switch back to Solid starts from it.
#[derive(Clone, Copy, Default)]
struct LastSolid(Option<Srgba>);

/// The open picker's last value, including its model coordinates, while the host echoes the same sRGB colour.
#[derive(Clone, Default)]
struct LastPickerColor(Option<PickedColor>);

/// What the popover's body reported this pass.
#[derive(Default)]
struct Shown {
    kind: Option<FillKind>,
    edit: EditEvents<PickedColor>,
    screen_pick: Option<ScreenPickGesture>,
    gradient: Option<GradientPreview>,
    pattern: Option<ImagePreview>,
    picture: Option<ImagePreview>,
    /// A recent colour or a swatch was picked: its colour, before the paint's alpha is applied.
    picked: Option<Srgba>,
    swatch_color: Option<SwatchColor>,
    /// A None swatch was picked: the paint switches to No Color.
    none: bool,
    /// The Color Picker… button was pressed.
    full_picker: bool,
}

/// The recent colours and the swatches the popover lists, for a solid paint and for No Color.
struct ColorLibrary<'b, 'a> {
    words: &'b PaintWords,
    recent: &'a [Srgba],
    swatches: &'b mut Option<(&'a [SwatchGroup], Bind<'a, PresetState<SwatchKey>>)>,
    cmyk: &'b CmykConverter,
    none_allowed: bool,
}

impl ColorLibrary<'_, '_> {
    /// Shows the lists under a paint of `color`, `None` for No Color, and reports a pick in `shown`.
    fn show(&mut self, ui: &mut Ui, color: Option<Srgba>, shown: &mut Shown) {
        let words = self.words;
        if !self.recent.is_empty() {
            // A palette of no swatches: the recent row alone, under its caption.
            let mut chosen = color;
            let row = SwatchPalette::optional(words.recent.clone(), Bind::bound(&mut chosen), &[]).recent(words.recent.clone(), self.recent).show(ui);
            shown.picked = row.picked;
        }
        let Some((groups, state)) = self.swatches.as_mut() else { return };
        let source = swatch_source_with_none(groups, self.cmyk, self.none_allowed);
        let rows = if color.is_some() { SWATCH_ROWS } else { SWATCH_ROWS + PICKER_ROWS };
        let out = PresetBrowser::new(words.swatches.clone(), state.reborrowed(), &source)
            .toolbar(false)
            .row_menu(PresetRowMenu::Off)
            .default_open(DefaultOpen::None)
            .room_height(Env::of(ui).tokens.size.control.sm * rows)
            .show(ui);
        for event in out.events {
            let PresetEvent::Select { key: SwatchKey::Swatch(name), .. } = event else { continue };
            // The last listed entry of a name is picked, as its thumbnail draws it.
            if let Some(entry) = groups.iter().flat_map(|g| visible_entries(g, self.none_allowed)).filter(|e| e.name == name).last() {
                if let Some(color) = entry.color() {
                    shown.picked = Some(color.to_srgb(self.cmyk));
                    shown.swatch_color = Some(*color);
                } else if matches!(entry.paint, SwatchPaint::None) {
                    shown.none = true;
                }
            }
        }
    }
}

/// What a paint chip reports.
#[derive(Debug)]
#[non_exhaustive]
pub struct PaintChipOutput {
    /// The edit of the paint: a switch of kind is one `Set`, the picker's gestures report as the picker does.
    pub edit: EditResponse<Paint>,
    /// The screen eyedropper's press: the host runs the screen pick and answers through [`PaintChip::sampled`].
    pub screen_pick: Option<ScreenPickGesture>,
    /// The Color Picker… button was pressed: the popover closed and the host opens the full picker with this request
    /// for that pass.
    pub pick_color: Option<ColorRequest>,
    /// A click, Enter or Space on a chip without a popover: the modifiers held.
    pub clicked: Option<Mods>,
    /// Original palette colour when a library swatch was picked.
    pub swatch_color: Option<SwatchColor>,
}

impl Outcome for PaintChipOutput {
    type Value = Paint;

    fn response(&self) -> &Response {
        &self.edit.response
    }

    #[cfg(feature = "screen-testing")]
    fn story_facts(&self) -> craft_ui::testing::StoryOutput {
        self.edit.story_facts()
    }
}

/// The look of a paint well: the chip's own look fields.
pub(crate) struct WellLook {
    pub(crate) none_fill: StyleColor,
    pub(crate) none_mark: StyleColor,
    pub(crate) edge: StyleColor,
    pub(crate) height: f32,
    /// The well's corners.
    pub(crate) radius: egui::CornerRadius,
    /// Whether the well shows its colour as a ring.
    pub(crate) ring: bool,
    /// The swatch look the ring is painted with.
    pub(crate) swatch: SwatchStyle,
}

/// One paint-well face for `PaintChip` and `SwatchPair`: none, solid, a gradient face or ramp, a pattern or a picture;
/// a face paints over the checker.
///
/// A ring well shows a solid paint through [`paint_ring`]; any other paint fills the well, the hole inside the band
/// is filled with the surface the well sits on, and the band gets a solid ring's outlines. The No Color diagonal runs
/// across the whole well, the ring's hole included.
pub(crate) fn paint_well(ui: &mut PaintUi<'_>, cx: &Cx<'_, impl craft_ui::contract::ContentPainter>, well: Rect, paint: &Paint, style: &WellLook) {
    let rest = still(State::Rest);
    if let (true, Paint::Solid(color)) = (style.ring, paint) {
        paint_ring(&ui.draw(), well, *color, &style.swatch, &rest, style.radius);
        return;
    }
    // The paint under a ring fills the well the outlines are drawn round, on whole pixels.
    let ring = style.ring.then(|| RingWell::new(&ui.draw(), well));
    // `paint_ring_edges` takes the well as given, so its band is the one `ring` holds.
    let given = well;
    let well = ring.map_or(well, |ring| ring.well);
    let shape = PaintShape::Rect(well, style.radius);
    let painter = ui.content_painter(cx);
    match paint {
        Paint::Solid(color) => {
            if color.a < 1.0 {
                painter.checker(well);
            }
            ui.draw().data_fill(&shape, DataColor::new(Color32::from(*color)));
        }
        Paint::None => {
            ui.draw().fill(&shape, style.none_fill);
        }
        Paint::Gradient(preview) => {
            painter.checker(well);
            if let Some(face) = &preview.face {
                face.paint(&painter, well);
            } else if !preview.stops.is_empty() {
                painter.ramp(well, egui::CornerRadius::ZERO, &ramp_stops(preview, cx.flow.is_rtl()), Axis::X);
            }
        }
        Paint::Pattern(image) | Paint::Picture(image) => {
            painter.checker(well);
            match image.texture {
                Some(texture) => paint_image(&painter, well, texture, matches!(paint, Paint::Pattern(_))),
                None => ui.draw().fill(&shape, style.none_fill),
            }
        }
    }
    if let Some(ring) = ring {
        if let Some(hole) = ring.hole {
            let radius = ring.hole_corners(style.radius);
            let ground = ui.with_style(cx.resolved.variant, |scope| SurfaceStyle {
                edge: SurfaceEdge::None,
                shadow: None,
                radius,
                ..scope.surface(cx.env.surface())
            });
            ui.draw().surface_styled(hole, &ground);
        }
        paint_ring_edges(&ui.draw(), given, None, &style.swatch, &rest, style.radius);
    } else {
        ui.draw().stroke(&shape, StrokeWidth::Thin, style.edge);
    }
    // The No Color diagonal is drawn last, over a ring well's hole and outlines, so the whole line shows.
    if matches!(paint, Paint::None) {
        let inner = well.shrink(style.height * DIAGONAL_INSET_IN_HEIGHTS);
        let (from, to) = if cx.flow.is_rtl() { (inner.right_bottom(), inner.left_top()) } else { (inner.left_bottom(), inner.right_top()) };
        ui.draw().stroke(&PaintShape::Path(vec![from, to]), StrokeWidth::Medium, style.none_mark);
    }
}

/// The mixed well of `PaintChip` and `SwatchPair` with `ring(true)`: a neutral ring with `mark` in its open middle
/// ([`paint_mixed_ring`]), or in the part of the middle in `room`, in `state`: `Disabled` for a component that is disabled
/// and not faded as a whole.
pub(crate) fn paint_mixed_ring_well(ui: &PaintUi<'_>, well: Rect, mark: MixedMark, room: Option<Rect>, style: &WellLook, state: State) {
    let (draw, state) = (ui.draw(), still(state));
    match room {
        Some(room) => paint_mixed_ring_in(&draw, well, mark, room, &style.swatch, &state, style.radius),
        None => paint_mixed_ring(&draw, well, mark, &style.swatch, &state, style.radius),
    }
}

/// `state` with nothing animated, for a well's outlines: a well shows its paint the same whatever the pointer does.
fn still(state: State) -> StateSet {
    StateSet::new(state, Flags::empty(), StateMix::new(0.0, 0.0, 0.0))
}

/// A paint chip as large as its [`chip_size`](Self::chip_size) (by default a control high and 1.5 times as wide), with the
/// room of its [`popup_mark`](Self::popup_mark) after it.
///
/// - Look: a solid paint fills the chip over the checkerboard (alpha shows); a gradient is a
///   start-to-end ramp through its stops; No Color is the field fill with a `status.bad` diagonal
///   from bottom start to top end; a pattern tiles its texture at 1:1; a picture is stretched.
/// - Click, Enter or Space opens a popover under the chip: a segmented No Color / Solid / Gradient / Pattern /
///   Picture switch (No Color unless [`none_allowed`](Self::none_allowed) is off; Gradient, Pattern and Picture only
///   when the host gave their editor), then the Compact `ColorPicker` (Solid, with the screen eyedropper) or the
///   host's editor. No Color and Solid both list the [`recent`](Self::recent) colours and the
///   [`swatches`](Self::swatches); picking one from No Color switches to Solid with that colour. Switching to Solid
///   starts from the last solid colour (or the fallback), to Gradient, Pattern or Picture from the host's default.
/// - Edits: a switch is a `Set`; picker gestures report as the picker does. A screen sample keeps alpha.
/// - AccessKit: a colour well named by the label, its value the hex or "No Color", "Gradient", the pattern's or
///   picture's name.
#[derive(craft_ui::contract::Component, craft_ui::contract::Props)]
#[component(overlay, content_painter)]
pub struct PaintChip<'a> {
    #[common]
    common: Common,
    paint: Bind<'a, Paint>,
    fallback: Srgba,
    /// No Color is offered; on by default (a stroke can be none, a text colour cannot).
    #[prop]
    none_allowed: bool,
    gradient: Option<(GradientPreview, PaintEditor<'a, GradientPreview>)>,
    pattern: Option<(ImagePreview, PaintEditor<'a, ImagePreview>)>,
    picture: Option<(ImagePreview, PaintEditor<'a, ImagePreview>)>,
    /// The host's answer to the screen eyedropper: a `Set` of the sampled colour that keeps the alpha.
    #[prop]
    sampled: Option<Srgba>,
    screen_pick: Option<ScreenPickGesture>,
    /// The recent colours the popover shows beside the picker.
    #[prop]
    recent: &'a [Srgba],
    swatches: Option<(&'a [SwatchGroup], Bind<'a, PresetState<SwatchKey>>)>,
    /// The document's CMYK converter, which draws CMYK swatches and gives their colours when picked; without it they
    /// use the built-in coated CMYK, as in the Swatches panel.
    #[prop]
    cmyk: Option<&'a CmykConverter>,
    /// A Color Picker… button at the end of the kind row opens the full picker.
    #[prop]
    full_picker: bool,
    /// A click, Enter or Space opens the popover; on by default. Off, nothing opens and the chip reports the held
    /// modifiers as [`clicked`](PaintChipOutput::clicked) (host-picker mode).
    #[prop]
    popover: bool,
    /// The chip only shows its paint; set with [`display_only`](Self::display_only).
    display_only: bool,
    /// The chip draws as a stroke ring through the one ring painter. A mixed paint is a neutral ring with its mark in the
    /// open middle, so a mixed stroke chip is told apart from a mixed fill chip.
    #[prop]
    ring: bool,
    /// The mark after the well that tells the chip opens more than it shows: [`PopupMark::Menu`] draws the shared
    /// dropdown arrow, inside the chip's hit area. None by default; a chip has no tool group mark, so
    /// [`PopupMark::ToolGroup`] draws none. A display-only chip and a [`PaintChipSize::Swatch`] chip open nothing and
    /// draw no mark.
    #[prop]
    popup_mark: PopupMark,
    /// Whether what the host opens from the chip is open, as the host knows it: AccessKit reports it, and the arrow of the
    /// [`popup_mark`](Self::popup_mark) points up while it is. Without it the arrow points down, also over the chip's own
    /// popover. An app's own icon for the dropdown mark is drawn the same in both states. A
    /// [`display_only`](Self::display_only) chip opens nothing and reports no state.
    #[prop(into)]
    expanded: Option<bool>,
    /// The mark the well shows while the paint is mixed: the dash (the default), or a question mark.
    #[prop]
    mixed_mark: MixedMark,
    /// How large the chip is; [`PaintChipSize::Regular`] by default.
    #[style_key]
    #[prop]
    chip_size: PaintChipSize,
    /// The request of the Color Picker… button, for this pass.
    pick_color: Option<ColorRequest>,
    /// The modifiers of this pass's click on a chip without a popover.
    clicked: Option<Mods>,
    swatch_color: Option<SwatchColor>,
}

impl<'a> PaintChip<'a> {
    /// A chip for `paint` named `label`; `fallback` is the solid colour a switch to Solid starts from when the
    /// paint has none.
    pub fn new(label: impl Into<Label>, paint: Bind<'a, Paint>, fallback: Srgba) -> Self {
        PaintChip {
            common: Common::new(),
            paint,
            fallback,
            none_allowed: true,
            gradient: None,
            pattern: None,
            picture: None,
            sampled: None,
            screen_pick: None,
            recent: &[],
            swatches: None,
            cmyk: None,
            full_picker: false,
            popover: true,
            display_only: false,
            ring: false,
            popup_mark: PopupMark::None,
            expanded: None,
            mixed_mark: MixedMark::default(),
            chip_size: PaintChipSize::Regular,
            pick_color: None,
            clicked: None,
            swatch_color: None,
        }
        .label(label)
    }

    /// The chip only shows its paint: it takes no click or keyboard focus, opens nothing, reports no click, draws no
    /// menu mark and refuses edits as a read-only component does. It draws as an enabled
    /// chip does and keeps its accessible name and value. Off by default.
    pub fn display_only(mut self) -> Self {
        self.display_only = true;
        self.read_only(true)
    }

    /// The [`ColorRequest::key`] of the full picker the Color Picker… button asks for.
    pub const COLOR_KEY: &'static str = "paintChip";

    /// The swatches the popover lists (from `swatch_source`) beside the picker: the groups the Swatches panel takes,
    /// so a host builds no library copy each pass. A None swatch sets No Color; without the No Color tab
    /// ([`none_allowed`](Self::none_allowed) off) the list leaves None swatches out.
    #[must_use]
    pub fn swatches(mut self, groups: &'a [SwatchGroup], state: Bind<'a, PresetState<SwatchKey>>) -> Self {
        self.swatches = Some((groups, state));
        self
    }

    /// The Gradient tab: `default_gradient` is what a switch to Gradient sets, `editor` draws the host's editor.
    /// Without it there is no Gradient tab.
    #[must_use]
    pub fn gradient_editor(mut self, default_gradient: GradientPreview, editor: impl Into<PaintEditor<'a, GradientPreview>>) -> Self {
        self.gradient = Some((default_gradient, editor.into()));
        self
    }

    /// The Pattern tab: `default_pattern` is what a switch to Pattern sets, `editor` draws the host's editor.
    /// Without it there is no Pattern tab.
    #[must_use]
    pub fn pattern_editor(mut self, default_pattern: ImagePreview, editor: impl Into<PaintEditor<'a, ImagePreview>>) -> Self {
        self.pattern = Some((default_pattern, editor.into()));
        self
    }

    /// The Picture tab: `default_picture` is what a switch to Picture sets, `editor` draws the host's editor.
    /// Without it there is no Picture tab.
    #[must_use]
    pub fn picture_editor(mut self, default_picture: ImagePreview, editor: impl Into<PaintEditor<'a, ImagePreview>>) -> Self {
        self.picture = Some((default_picture, editor.into()));
        self
    }

    /// The tabs the popover shows, in order: No Color (when allowed), Solid, then Gradient, Pattern and Picture
    /// when the host gave their editors.
    pub fn kinds(&self) -> Vec<FillKind> {
        let offered = [
            (FillKind::None, self.none_allowed),
            (FillKind::Solid, true),
            (FillKind::Gradient, self.gradient.is_some()),
            (FillKind::Pattern, self.pattern.is_some()),
            (FillKind::Picture, self.picture.is_some()),
        ];
        offered.into_iter().filter_map(|(kind, on)| on.then_some(kind)).collect()
    }

    /// The gradient a switch to Gradient sets, when the host gave an editor.
    pub fn default_gradient(&self) -> Option<&GradientPreview> {
        self.gradient.as_ref().map(|(default, _)| default)
    }

    /// The room after the well the mark takes: the arrow's for [`PopupMark::Menu`], none otherwise.
    fn mark_room(&self, style: &PaintChipStyle) -> f32 {
        if self.shows_menu_mark() { style.arrow + 2.0 * style.arrow_gap } else { 0.0 }
    }

    /// Whether the chip draws the menu mark: a [`display_only`](Self::display_only) chip and a
    /// [`PaintChipSize::Swatch`] chip open nothing, so they draw none, and three swatch chips keep to their row.
    fn shows_menu_mark(&self) -> bool {
        self.popup_mark == PopupMark::Menu && !self.display_only && self.chip_size != PaintChipSize::Swatch
    }

    /// Whether a click opens the popover: on unless [`popover`](Self::popover) is off, the chip is a swatch or it is
    /// [`display_only`](Self::display_only).
    fn opens(&self) -> bool {
        self.popover && !self.display_only && self.chip_size != PaintChipSize::Swatch
    }

    /// The well and the mark's room in the chip's `rect`: a compact chip's well is centred in its slot, every other
    /// fills it.
    fn layout(&self, rect: Rect, style: &PaintChipStyle, rtl: bool) -> (Rect, Rect) {
        let (slot, mark) = split_mark(rect, self.mark_room(style), rtl);
        let well = if self.chip_size == PaintChipSize::Compact { Rect::from_center_size(slot.center(), style.well) } else { slot };
        (well, mark)
    }

    /// The paint a switch to `kind` sets.
    fn switched(&self, kind: FillKind, solid: Srgba) -> Paint {
        match kind {
            FillKind::None => Paint::None,
            FillKind::Solid => Paint::Solid(solid),
            FillKind::Gradient => Paint::Gradient(self.gradient.as_ref().map(|(default, _)| default.clone()).unwrap_or_default()),
            FillKind::Pattern => Paint::Pattern(self.pattern.as_ref().map(|(default, _)| default.clone()).unwrap_or_default()),
            FillKind::Picture => Paint::Picture(self.picture.as_ref().map(|(default, _)| default.clone()).unwrap_or_default()),
        }
    }
}

/// `rect` split into the well and the mark's room, `room` wide at its end edge.
fn split_mark(rect: Rect, room: f32, rtl: bool) -> (Rect, Rect) {
    let at = if rtl { rect.left() + room } else { rect.right() - room };
    let (left, right) = (Rect::from_min_max(rect.min, pos2(at, rect.max.y)), Rect::from_min_max(pos2(at, rect.min.y), rect.max));
    if rtl { (right, left) } else { (left, right) }
}

fn kind_label(words: &PaintWords, kind: FillKind) -> Label {
    match kind {
        FillKind::None => words.no_color.clone(),
        FillKind::Solid => words.solid.clone(),
        FillKind::Gradient => words.gradient.clone(),
        FillKind::Pattern => words.pattern.clone(),
        FillKind::Picture => words.picture.clone(),
    }
}

/// The chip's value for a screen reader: the hex, "No Color", "Gradient", "Pattern: Bubbles" or "Picture:
/// photo.png"; the kind alone for an image without a name.
fn value_text(words: &PaintWords, paint: &Paint) -> String {
    let (named, kind, preview) = match paint {
        Paint::None => return words.no_color.as_str().to_owned(),
        Paint::Solid(color) => return color.to_hex(),
        Paint::Gradient(_) => return words.gradient.as_str().to_owned(),
        Paint::Pattern(preview) => (&words.pattern_named, &words.pattern, preview),
        Paint::Picture(preview) => (&words.picture_named, &words.picture, preview),
    };
    if preview.name.is_empty() { kind.as_str().to_owned() } else { named.fill(&[("name", preview.name.as_str())]) }
}

impl Component for PaintChip<'_> {
    const ROLE: Role = Role::COLOR_WELL;
    const DISABLED: DisabledLook = DisabledLook::Faded;
    type Style = PaintChipStyle;
    type Output = PaintChipOutput;

    fn style(cx: &StyleCx<'_>, key: PaintChipStyleKey) -> PaintChipStyle {
        let colors = &cx.tokens.color;
        let metrics = craft_ui::choice::SwatchMetrics::of(cx);
        let rail_button = cx.env::<RailDensity>().button(cx.tokens);
        let (well, slot) = match key.chip_size {
            PaintChipSize::Regular => (vec2(metrics.side * CHIP_WIDTH_IN_HEIGHTS, metrics.side), egui::Vec2::ZERO),
            PaintChipSize::Compact => (egui::Vec2::splat(cx.tokens.size.icon.md), vec2(cx.tokens.space.gap.item, metrics.side)),
            PaintChipSize::Swatch => {
                // The least side: the cell is a rail button at the density the rail publishes, and the gaps between the
                // chips take the rest of it. Whole points, as a row rounds a fraction up and the last chip would wrap.
                // At least one point, as a theme's tight gap can reach a third of a small rail button.
                let (cell, gap) = (rail_button, cx.tokens.space.gap.tight);
                let side = ((cell - (SWATCHES_PER_RAIL_BUTTON - 1.0) * gap) / SWATCHES_PER_RAIL_BUTTON).floor().max(1.0);
                (egui::Vec2::splat(side), egui::Vec2::ZERO)
            }
        };
        PaintChipStyle {
            metrics: Metrics::new(),
            focus: cx.focus_look(),
            well,
            slot,
            swatch_gap: cx.tokens.space.gap.tight,
            swatch_most: rail_button,
            radius: metrics.radius,
            edge: cx.color(colors.line.control_edge),
            none_fill: cx.color(colors.surface.sunken),
            none_mark: cx.color(colors.status.bad.solid),
            swatch: cx.adjusted_style(Swatch::style(cx, Swatch::new(Label::default(), Srgba::BLACK).style_key())),
            arrow: cx.tokens.size.icon.glyph_sm,
            arrow_gap: cx.tokens.space.gap.tight,
            arrow_color: cx.color(colors.text.muted),
        }
    }

    fn sense(&self) -> craft_behavior::Sense {
        if self.display_only { craft_behavior::Sense::empty() } else { craft_behavior::Sense::CLICK | craft_behavior::Sense::FOCUS }
    }

    fn measure(&mut self, cx: &craft_ui::contract::MeasureCx<'_, Self>) -> egui::Vec2 {
        let style = cx.style;
        let size = match self.chip_size {
            PaintChipSize::Swatch => egui::Vec2::splat(style.swatch_side(cx.room)),
            PaintChipSize::Compact => vec2(style.well.x + style.slot.x, style.slot.y.max(grown(style.well.y, cx.tokens.size.icon.md))),
            PaintChipSize::Regular => vec2(style.well.x + style.slot.x, style.well.y.max(style.slot.y)),
        };
        size + vec2(self.mark_room(cx.style), 0.0)
    }

    fn parts(&mut self, rect: egui::Rect, cx: &mut PartsCx<'_, Self>) {
        let (well, _) = self.layout(rect, cx.style, cx.flow.is_rtl());
        let part = cx.part(WELL, well);
        if self.opens() {
            let _ = part.toggles("picker");
        }
    }

    fn bind(&mut self) -> Option<craft_ui::contract::BindMut<'_, Paint>> {
        Some(self.paint.reborrow())
    }

    fn flips_on_activation(&self, _: &Cx<'_, Self>, part: Option<craft_behavior::PartRef>) -> bool {
        part.is_none() && self.opens()
    }

    /// A click, Enter or Space toggles the popover; the last solid colour is kept for a switch back to Solid.
    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        if let Some(Paint::Solid(color)) = cx.value() {
            let color = *color;
            cx.memory::<LastSolid>().0 = Some(color);
        }
        let activation = cx.activation().filter(|_: &Activation| cx.resolved.enabled && !self.display_only);
        if !self.opens() {
            // A popover left open when the chip stopped opening one is closed, so it does not come back on its own.
            let popup = cx.popup("picker");
            if popup.is_open(cx) {
                cx.cancel(craft_behavior::CancelReason::Dismissed);
                popup.close(cx);
            }
            cx.memory::<LastPickerColor>().0 = None;
            self.clicked = activation.map(|activation| activation.mods);
            return;
        }
        let popup = cx.popup("picker");
        let open = popup.is_open(cx);
        let solid = match cx.value() {
            Some(Paint::Solid(color)) => Some(*color),
            _ => None,
        };
        let last = &mut cx.memory::<LastPickerColor>().0;
        // A paint of another colour ends the saved value, so it does not come back when that colour does.
        if !open || activation.is_some() || last.is_some_and(|last| Some(last.color) != solid) {
            *last = None;
        }
        if activation.is_some() {
            if open {
                popup.close(cx);
            } else {
                popup.open(cx);
            }
        }
    }

    fn overlay(&mut self, ui: &mut OverlayUi<'_>, cx: &mut Cx<'_, Self>) {
        if !self.opens() {
            return;
        }
        let popup = cx.popup("picker");
        let words = cx.words::<PaintWords>();
        let name = cx.label();
        let paint = cx.value().cloned().unwrap_or(Paint::None);
        let solid = cx.memory::<LastSolid>().0.unwrap_or(self.fallback);
        let current = FillKind::of(&paint);
        let sampled = self.sampled;
        let full_picker = self.full_picker;
        let cmyk = self.cmyk.unwrap_or_else(|| CmykConverter::coated());
        let solid_now = if let Paint::Solid(color) = &paint { Some(*color) } else { None };
        let last_picker_color = cx.memory::<LastPickerColor>().0;
        let kinds = self.kinds();
        let none_allowed = kinds.contains(&FillKind::None);
        let entries: Vec<Entry<FillKind>> = kinds.iter().map(|kind| Entry::new(*kind, kind_label(&words, *kind))).collect();
        // Each tab's page shows the paint a switch to it would set, so a hidden page measures as it will show.
        let page_paints: Vec<(FillKind, Paint)> =
            kinds.iter().map(|kind| (*kind, if *kind == current { paint.clone() } else { self.switched(*kind, solid) })).collect();
        let (gradient, pattern, picture) = (&mut self.gradient, &mut self.pattern, &mut self.picture);
        let mut library = ColorLibrary { words: &words, recent: self.recent, swatches: &mut self.swatches, cmyk, none_allowed };
        let shown = ui.show(popup, Overlay::popover(), |ui, _| {
            let mut kind = current;
            let mut full_picker_pressed = false;
            Row::new().show(ui, |ui, _| {
                Segmented::new(name.clone(), Bind::bound(&mut kind), &entries).show(ui);
                if full_picker {
                    let button = Button::new(words.color_picker.clone()).show(ui);
                    full_picker_pressed = craft_ui::contract::clicked(&button);
                }
            });
            let mut shown = Pages::new("paint", &kinds, &current).show(ui, |ui, page| {
                let mut shown = Shown::default();
                let Some((_, paint)) = page_paints.iter().find(|(kind, _)| kind == page) else { return shown };
                match paint {
                    Paint::None => library.show(ui, None, &mut shown),
                    Paint::Solid(color) => {
                        // The host stores the sRGB paint. Keep the picker's model coordinates when the
                        // host echoes that paint so a round trip through sRGB cannot interrupt a drag.
                        let value = last_picker_color.filter(|last| last.color == *color).unwrap_or_else(|| PickedColor::rgb(*color));
                        let picked = compact_picker(name.clone(), Bind::given(value), sampled).alpha(true).eyedropper(true).show(ui);
                        shown.edit = picked.events;
                        shown.screen_pick = picked.screen_pick;
                        library.show(ui, Some(*color), &mut shown);
                    }
                    Paint::Gradient(_) => shown.gradient = gradient.as_mut().and_then(|(_, editor)| editor.show(ui)),
                    Paint::Pattern(_) => shown.pattern = pattern.as_mut().and_then(|(_, editor)| editor.show(ui)),
                    Paint::Picture(_) => shown.picture = picture.as_mut().and_then(|(_, editor)| editor.show(ui)),
                }
                shown
            });
            if shown.none {
                kind = FillKind::None;
            }
            // A None swatch reports its pick from the No Color page too, so the popover closes and a mixed paint is set.
            shown.kind = (kind != current || shown.none).then_some(kind);
            shown.full_picker = full_picker_pressed;
            shown
        });
        let Some(shown) = shown else { return };
        self.screen_pick = shown.screen_pick;
        if shown.full_picker {
            self.pick_color = Some(ColorRequest::new(Self::COLOR_KEY, solid_now).title(name.clone()));
            popup.close(cx);
        }
        if let Some(kind) = shown.kind {
            cx.memory::<LastPickerColor>().0 = None;
            let next = self.switched(kind, solid);
            cx.set(next);
            // A None swatch pick closes the popover and returns focus to the chip whenever No Color lands, even with a
            // warning or error; a refused or substituted pick keeps it open.
            if shown.none
                && matches!(cx.value(), Some(Paint::None))
                && match self.paint.reborrow().validity(&Paint::None) {
                    Validity::Refuse(_) => false,
                    Validity::Fix(paint) => matches!(paint, Paint::None),
                    _ => true,
                }
            {
                popup.close(cx);
            }
        } else if let Some(rgb) = shown.picked {
            cx.memory::<LastPickerColor>().0 = None;
            self.swatch_color = shown.swatch_color;
            // A recent colour or a swatch keeps the paint's alpha; from No Color, that of the colour a switch to Solid
            // starts from.
            cx.set(Paint::Solid(Srgba { a: solid_now.unwrap_or(solid).a, ..rgb }));
        } else {
            for event in &shown.edit {
                match event {
                    EditEvent::Cancel { reason, .. } => {
                        cx.memory::<LastPickerColor>().0 = if reason.document_moved() { None } else { event.landed().copied() };
                    }
                    event => {
                        if let Some(value) = event.value() {
                            cx.memory::<LastPickerColor>().0 = Some(*value);
                        }
                    }
                }
                forward(cx, event);
            }
        }
        if let Some(preview) = shown.gradient {
            cx.set(Paint::Gradient(preview));
        }
        if let Some(preview) = shown.pattern {
            cx.set(Paint::Pattern(preview));
        }
        if let Some(preview) = shown.picture {
            cx.set(Paint::Picture(preview));
        }
    }

    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        let words = cx.words::<PaintWords>();
        match cx.value() {
            Some(paint) => access.value(value_text(&words, paint)),
            None => access.value(cx.words::<ChoiceWords>().swatch_mixed.as_str()),
        };
        if self.opens() {
            access.has_popup(PopupKind::Dialog);
        }
        if let Some(open) = self.expanded.filter(|_| !self.display_only) {
            access.expanded(open);
        }
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let (well, mark) = self.layout(cx.rect, cx.style, cx.flow.is_rtl());
        if self.shows_menu_mark() {
            let arrow = ChipArrow { form: cx.env.get(), side: cx.style.arrow, up: self.expanded == Some(true) };
            let rect = Rect::from_center_size(mark.center(), vec2(cx.style.arrow, cx.style.arrow));
            ui.draw().icon(rect, &IconSpec::glyph(&arrow).color(cx.style.arrow_color));
        }
        let mut look = cx.style.well_look(self.ring);
        let Some(paint) = cx.value().cloned() else {
            if self.ring {
                paint_mixed_ring_well(ui, well, self.mixed_mark, None, &look, State::Rest);
            } else {
                ui.face(WELL, Swatch::new(cx.resolved.label.to_owned(), Mixed::<Srgba>::Mixed).mixed_mark(self.mixed_mark));
            }
            return;
        };
        if self.chip_size == PaintChipSize::Swatch {
            // A swatch chip grows with its row: the None diagonal's inset follows the well it is drawn in.
            look.height = well.height();
        }
        paint_well(ui, cx, well, &paint, &look);
    }

    fn finish(self, cx: Cx<'_, Self>) -> PaintChipOutput {
        PaintChipOutput {
            edit: cx.edit_response(),
            screen_pick: self.screen_pick,
            pick_color: self.pick_color,
            clicked: self.clicked,
            swatch_color: self.swatch_color,
        }
    }
}

/// The dropdown arrow `side` across, pointing down or `up`, in the colour it is given: `DisclosureGlyph` alone takes size
/// and colour from the tokens.
#[derive(Clone, Copy, Debug, PartialEq, craft_ui::contract::MemoProps)]
struct ChipArrow {
    form: DropdownArrow,
    side: f32,
    up: bool,
}

impl Glyph for ChipArrow {
    fn paint(&self, painter: &Painter, tokens: &UiTokens, rect: Rect, color: Color32, _: bool) {
        let mut glyph = DisclosureGlyph::new(1.0);
        if self.form == DropdownArrow::Chevron {
            glyph.form = ArrowForm::Dropdown;
        }
        // The shared arrow is `size.icon.glyph_sm` across, in a square of `size.icon.md`.
        let size = &tokens.size.icon;
        let square = egui::Vec2::splat(size.md * (self.side / size.glyph_sm));
        let square = Rect::from_center_size(rect.center(), square);
        if paint_own_mark(painter, tokens, square, marks::DROPDOWN, color, false) {
            return;
        }
        let mut points = glyph.path(square, Direction::Ltr);
        if self.up {
            for point in &mut points {
                point.y = 2.0 * square.center().y - point.y;
            }
        }
        painter.add(match self.form {
            DropdownArrow::Chevron => Shape::line(points, Stroke::new(tokens.stroke.thin, color)),
            _ => Shape::convex_polygon(points, color, Stroke::NONE),
        });
    }
}

/// Reports one of the picker's `event`s as an edit of the chip's paint.
fn forward(cx: &mut Cx<'_, PaintChip<'_>>, event: &EditEvent<PickedColor>) {
    let value = event.value().map(|picked| Paint::Solid(picked.color));
    match (event, value) {
        (EditEvent::Set { .. }, Some(value)) => cx.set(value),
        (EditEvent::Begin { .. }, value) => {
            cx.begin();
            if let Some(value) = value {
                cx.propose(value);
            }
        }
        (EditEvent::Update { .. }, Some(value)) => cx.propose(value),
        (EditEvent::Commit { .. }, Some(value)) => {
            cx.propose(value);
            cx.commit();
        }
        (EditEvent::Cancel { reason, .. }, _) => cx.cancel(*reason),
        _ => {}
    }
}

/// The gradient's stops for the ramp painter, held flat before the first and after the last, mirrored for right to
/// left.
pub(super) fn ramp_stops(preview: &GradientPreview, rtl: bool) -> Vec<(f32, DataColor)> {
    let mut stops: Vec<(f32, Color32)> = preview.stops.iter().map(|(at, color)| (at.clamp(0.0, 1.0), Color32::from(*color))).collect();
    stops.sort_by(|a, b| a.0.total_cmp(&b.0));
    if rtl {
        stops = stops.into_iter().rev().map(|(at, color)| (1.0 - at, color)).collect();
    }
    stops.into_iter().map(|(at, color)| (at, DataColor::new(color))).collect()
}

/// Paints a pattern tiled across `well` at the tile's pixel size, or a picture stretched to it.
pub(super) fn paint_image(painter: &ContentPainterCx<'_>, well: Rect, texture: CachedTexture, tiled: bool) {
    let whole = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
    let tile = texture.size_vec2() / painter.painter.pixels_per_point();
    let tiled = tiled && tile.x > 0.0 && tile.y > 0.0 && tile.x.is_finite() && tile.y.is_finite();
    let (cols, rows) = if tiled { ((well.width() / tile.x).ceil(), (well.height() / tile.y).ceil()) } else { (1.0, 1.0) };
    if !tiled || cols * rows > MAX_TILES {
        painter.picture(texture.id, well, whole, 0.0);
        return;
    }
    for row in 0..rows as usize {
        for col in 0..cols as usize {
            let cell = Rect::from_min_size(well.min + vec2(col as f32 * tile.x, row as f32 * tile.y), tile).intersect(well);
            let uv_max: Pos2 = pos2(cell.width() / tile.x, cell.height() / tile.y);
            painter.picture(texture.id, cell, Rect::from_min_max(pos2(0.0, 0.0), uv_max), 0.0);
        }
    }
}
