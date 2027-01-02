//! `Swatch`: a colour well. It shows a colour from data, a mixed look for several colours, a before and after pair, the
//! hue wheel, a picture or an empty well, and reports the activation. It edits nothing: the host opens its picker on a
//! click, or on the `ColorRequest` of a `picker` swatch.

use super::radio::RadioKind;
use super::words::ChoiceWords;
use crate::contract::{
    Access, Activation, Bind, BindMut, Common, Component, Cx, DisabledLook, DragPreview, Edit as _, GroupHandle, MeasureCx, Meta as _, Name, Outcome,
    PaintUi, Pointer as _, Props as _, Role, Styled as _, WordSetCx as _,
};
use crate::primitives::textures::UNTINTED;
use crate::primitives::{
    Checker, ContentPainterCx, DataWidth, Draw, FacePaint, HAlign, IconSpec, MixedMark, PaintShape, StrokeColor, StrokeWidth, TextRun, TextureCache,
    WellFill, glyph,
};
use crate::runtime::focus::FocusShape;
use crate::runtime::requests::ColorRequest;
use crate::style::{
    ComponentStyle, Corners, DataColor, Flags, FocusLook, Ink, RuleWidth, State, StateMix, StateSet, StyleColor, StyleCx, SurfaceKind, TypeRole,
    UiTokens, marks, resolve_style,
};
use craft_behavior::{EditEvents, IconId, Metrics, Mixed, PointerButton, PressPhase, Sense, Value};
use craft_theme::{Hsb, Opacity, Rgba, Srgba, Stateful, States, over};
use egui::emath::GuiRounding as _;
use egui::{Color32, ColorImage, CornerRadius, Mesh, Pos2, Rect, Response, Shape, Vec2, pos2};
use std::any::Any;
use std::sync::Arc;

#[cfg(feature = "suite")]
pub(crate) mod stories;

/// Opacity of the black or white ring that stands out from a well's colour.
const INNER_EDGE_ALPHA: u8 = 0x80;

/// The share of a caption's contrast on the surface behind a ring that it keeps on a band drawn in the same ink.
const KEPT_CONTRAST: f64 = 0.8;

/// The points a hue wheel takes along each edge of its well's outline: enough that the colours between them blend
/// into a smooth wheel at any well size.
const SPECTRUM_STEPS: usize = 18;

/// The clear colour: an empty well shows only the checkerboard behind it.
const CLEAR: Srgba = Srgba { r: 0.0, g: 0.0, b: 0.0, a: 0.0 };

craft_ui::words! {
    struct SwatchKindWords {
        global: "choice.swatchGlobal" = "Global";
        spot: "choice.swatchSpot" = "Spot";
    }
}

/// How square colour wells meet their background. Round and hexagonal swatches retain their own shape.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, crate::runtime::env::EnvValue, crate::contract::MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum SwatchCorners {
    /// Use the theme's small control radius.
    #[default]
    Themed,
    /// Keep the entire square colour sample visible at small sizes.
    Square,
}

/// How wide a lone square colour well stands beside its height. Cells of a table, palette wells and round or hexagon
/// wells keep their own shape.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, crate::runtime::env::EnvValue, crate::contract::MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum SwatchWidth {
    /// As wide as it is high: a square a control high.
    #[default]
    Square,
    /// Wider than it is high, [`WIDE_WELL`] times its height: a desktop colour button, whose colour reads as a bar beside
    /// a row's fields rather than a dot.
    Wide,
}

/// The width of a [`SwatchWidth::Wide`] well over its height.
pub const WIDE_WELL: f32 = 5.0 / 3.0;

/// The sizes of a swatch at a control size: what a composition that lays out wells reads.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct SwatchMetrics {
    /// The side of a square well: the control height.
    pub side: f32,
    /// The width of a lone square well: `side`, or wider under [`SwatchWidth::Wide`].
    pub width: f32,
    /// The side of a cell of a table of touching swatches.
    pub cell: f32,
    /// The corners of a well: `shape.radius.sm`.
    pub radius: CornerRadius,
}

impl SwatchMetrics {
    /// The corners of a well under the theme: `shape.radius.sm`.
    pub fn themed_radius(tokens: &UiTokens) -> CornerRadius {
        UiTokens::corner(tokens.shape.radius.sm)
    }

    /// The metrics at the control size of `cx`.
    pub fn of(cx: &StyleCx<'_>) -> SwatchMetrics {
        let tokens = cx.tokens;
        let radius = match cx.env::<SwatchCorners>() {
            SwatchCorners::Themed => SwatchMetrics::themed_radius(tokens),
            SwatchCorners::Square => CornerRadius::ZERO,
        };
        let side = cx.control().height;
        let width = match cx.env::<SwatchWidth>() {
            SwatchWidth::Square => side,
            SwatchWidth::Wide => (side * WIDE_WELL).round(),
        };
        SwatchMetrics { side, width, cell: tokens.size.icon.md, radius }
    }
}

/// The style of a swatch.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct SwatchStyle {
    /// The least size. Padding makes the well larger.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The focus ring.
    #[style(focus)]
    pub focus: FocusLook,
    /// The height of the well or cell, and the width of every one but a lone square well.
    pub side: f32,
    /// The width of a lone square well (`SwatchWidth`).
    pub width: f32,
    /// The well's corners; square in a cell.
    pub radius: CornerRadius,
    /// The ring on the well's outline, which separates the well from the panel.
    pub edge: Stateful<StyleColor>,
    /// The ring on the well's outline: the accent for a selected or checked well, the focus colour on the lead cell of
    /// a table (a member runs no focus step of its own, so its outline carries the ring); clear while it is off.
    pub ring: Stateful<StyleColor>,
    /// The thin edge just inside the outline of a marked well, the ink of the cell marks, and the glyph of an icon cell.
    pub mark: StyleColor,
    /// The extent of a corner or centre cell mark: `size.icon.sm`.
    pub mark_size: f32,
    /// The side of an icon cell's glyph: `size.icon.sm`, cut to the well.
    pub glyph: f32,
    /// The checkerboard behind a translucent colour: the colours of its corners and its other cells.
    #[style(
        closed = "the well draws its checkerboard from the same tokens, and this only picks the inks that read on it; a `TokenAdjust` changes both"
    )]
    checker: [StyleColor; 2],
    /// The mixed well's colour, which `inner_edge` contrasts with.
    #[style(closed = "the mixed well is drawn from the same token, and this only picks the inks that read on it; a `TokenAdjust` changes both")]
    mixed: StyleColor,
    /// The ink of a mixed ring's mark and of a ring's caption, which stand on the surface behind the well: the ink that
    /// reads on it. The part over the ring's color or the checkerboard is black or white where this ink does not read there.
    pub ring_mark: StyleColor,
    /// The least contrast a caption needs against what it lies on.
    #[style(closed = "it is the contrast the theme asks of text, which only picks between `ring_mark` and black or white")]
    text_contrast: f64,
    /// The size of a [`SwatchShape::Bar`] well: `size.stroke.heavy` wide, `size.icon.md` high.
    pub bar: Vec2,
    /// The colour of the channel bar along the well's bottom ([`Swatch::bar`]): the channel's `tokens.color.data`
    /// colour; `None` without a bar.
    pub channel_bar_color: Option<DataColor>,
    /// The height of the channel bar: `stroke.heavy`.
    pub channel_bar_height: f32,
    /// How far the channel bar keeps from the well's sides and bottom, and the caption from its top: `space.pad.chip`.
    pub channel_bar_inset: f32,
    /// The least a square well leaves at each side of its caption, the width of its outline: `stroke.thin`.
    pub caption_clear: f32,
    /// The side of a dot's round well (`size.icon.sm`), centred in its cell. The cell grows with a larger one.
    pub dot: f32,
    /// The side of a dot's round well by the tokens, and the room its cell keeps around it for the selection ring.
    #[style(closed = "they are what `dot` and `side` start from, which tells a dot an adjustment enlarged")]
    own_dot: (f32, f32),
}

impl SwatchStyle {
    /// A ring of black or white at partial alpha that stands out from `color`, or from the mixed well for `None`: for
    /// a composition that paints a well apart from its colours.
    pub fn inner_edge(&self, color: Option<Srgba>) -> DataColor {
        let [r, g, b, a] = self.contrast_base(&[color], INNER_EDGE_ALPHA).with_alpha(INNER_EDGE_ALPHA).0;
        DataColor::new(Color32::from_rgba_unmultiplied(r, g, b, a))
    }

    /// The opaque black or white that stands out most from every one of `colors` (the mixed well for `None`), over
    /// either checker colour: the ink of a caption and of the inverted mark.
    fn contrast_ink(&self, colors: &[Option<Srgba>]) -> DataColor {
        let [r, g, b, _] = self.contrast_base(colors, u8::MAX).0;
        DataColor::new(Color32::from_rgb(r, g, b))
    }

    /// Whether `ring_mark` reads on `color` (the mixed well for `None`), over either checker color, as well as on the
    /// `ground` that shows in a ring's open middle: at the contrast text needs, or at [`KEPT_CONTRAST`] of its contrast
    /// on a `ground` where that is less, such as a scrim over a light surface.
    fn mark_reads_on(&self, color: Option<Srgba>, ground: Rgba) -> bool {
        let contrast = |on: Rgba| craft_theme::contrast_ratio(rgba(self.ring_mark), on);
        let least = self.over_checker(color).map(contrast).into_iter().fold(f64::INFINITY, f64::min);
        least >= self.text_contrast.min(contrast(ground) * KEPT_CONTRAST)
    }

    /// `run` in `ink`, or in `ring_mark` for `None`.
    fn inked<'a>(&self, run: TextRun<'a>, ink: Option<DataColor>) -> TextRun<'a> {
        match ink {
            Some(ink) => run.data_color(ink),
            None => run.color(self.ring_mark),
        }
    }

    /// `color` (the mixed well for `None`) over each of the checker's two colors.
    fn over_checker(&self, color: Option<Srgba>) -> [Rgba; 2] {
        let color = color.map_or(rgba(self.mixed), Srgba::to_rgba);
        self.checker.map(|behind| over(color, rgba(behind)))
    }

    /// Black or white, whichever at `alpha` has the greater least contrast against `colors` shown over the checker.
    fn contrast_base(&self, colors: &[Option<Srgba>], alpha: u8) -> Rgba {
        let shown: Vec<Rgba> = colors.iter().flat_map(|color| self.over_checker(*color)).collect();
        let ink = |base: Rgba| base.with_alpha(alpha);
        let least = |base: Rgba| shown.iter().map(|&s| craft_theme::contrast_ratio(over(ink(base), s), s)).fold(f64::INFINITY, f64::min);
        let (black, white) = (Srgba::BLACK.to_rgba(), Srgba::WHITE.to_rgba());
        if least(black) >= least(white) { black } else { white }
    }
}

/// The channels of a style's colour, to measure its contrast.
fn rgba(color: StyleColor) -> Rgba {
    Rgba(color.egui().to_srgba_unmultiplied())
}

/// The shape of a swatch's well.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum SwatchShape {
    /// A square well.
    #[default]
    Square,
    /// A hexagon well, for a honeycomb of touching cells.
    Hexagon,
    /// A round well: a circle in the square, a pill when the swatch fills its width. The ranges of Hue/Saturation.
    Round,
    /// A colour mark `size.stroke.heavy` wide and `size.icon.md` high, with the well's corners: a read-only swatch
    /// before a name, as a Properties panel shows a node's colour.
    Bar,
}

/// What fills a swatch's well.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum SwatchFill {
    /// A colour over a checkerboard where it is translucent; `Mixed` shows the mixed well with its mark.
    Color(Mixed<Srgba>),
    /// A colour before and after a change: the first fills the half at the start edge, the second the half at the end
    /// edge.
    Split(Srgba, Srgba),
    /// The hue wheel, red at the top and the hues going clockwise: every colour, as a Master range.
    Spectrum,
    /// A picture filling the well over the checkerboard, cut to its middle where its aspect differs.
    Image(SwatchImage),
    /// Nothing: the checkerboard alone, as a clean brush.
    Empty,
    /// No colour: the sunken well with the "no colour" diagonal, read as "None" (an annotation with no fill).
    None,
    /// No colour of its own: the plain raised surface, with no checkerboard, as a constant channel that holds no
    /// picture shows. A hexagon shows the plain sunken well.
    Neutral,
}

impl SwatchFill {
    /// The fill of a colour that may be "no colour": `None` is [`SwatchFill::None`].
    pub fn optional(color: Mixed<Option<Srgba>>) -> SwatchFill {
        match color {
            Mixed::Same(Some(color)) => SwatchFill::Color(Mixed::Same(color)),
            Mixed::Same(None) => SwatchFill::None,
            Mixed::Mixed => SwatchFill::Color(Mixed::Mixed),
        }
    }
}

impl From<Srgba> for SwatchFill {
    fn from(color: Srgba) -> Self {
        SwatchFill::Color(Mixed::Same(color))
    }
}

impl From<Mixed<Srgba>> for SwatchFill {
    fn from(color: Mixed<Srgba>) -> Self {
        SwatchFill::Color(color)
    }
}

/// A picture for a swatch's well. [`new`](Self::new) hashes the pixels once into the key the texture cache keeps the
/// picture's texture under, so a well showing the same picture uploads it once and a new picture uploads again.
#[derive(Clone, crate::contract::MemoProps)]
pub struct SwatchImage {
    key: u64,
    #[memo_props(covered_by = "key", reason = "the key is the hash of the pixels")]
    pixels: Arc<ColorImage>,
}

impl SwatchImage {
    /// The picture of `pixels`.
    pub fn new(pixels: ColorImage) -> Self {
        use std::hash::{Hash as _, Hasher as _};
        let mut hasher = std::hash::DefaultHasher::new();
        pixels.size.hash(&mut hasher);
        pixels.pixels.hash(&mut hasher);
        SwatchImage { key: hasher.finish(), pixels: Arc::new(pixels) }
    }

    /// The pixels.
    pub fn pixels(&self) -> &ColorImage {
        &self.pixels
    }
}

impl PartialEq for SwatchImage {
    fn eq(&self, other: &Self) -> bool {
        self.key == other.key
    }
}

impl std::fmt::Debug for SwatchImage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SwatchImage").field("key", &self.key).field("size", &self.pixels.size).finish()
    }
}

/// The texture cache's key of a swatch picture.
#[derive(Hash)]
struct SwatchImageKey(u64);

/// What a swatch reports.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct SwatchOutput {
    /// The swatch's response.
    pub response: Response,
    /// A primary click, Space, Enter or an AccessKit click reached the enabled swatch.
    pub clicked: bool,
    /// How the enabled swatch was activated: by key or click, with the modifiers held (Cmd or Ctrl-click and
    /// Alt-click reach the palette that owns the swatch).
    pub activation: Option<Activation>,
    /// The request for the host's colour picker, set on a click of a `picker` swatch; it has no colour while the swatch is `Mixed`.
    pub pick_color: Option<ColorRequest>,
    /// The state a toggle chip asks for on a click, Space or Enter: `Some(!on)`; `None` for a swatch that is not a
    /// toggle chip, was not activated, or is read-only or disabled.
    pub toggled: Option<bool>,
    /// The toggle chip's edit of its shown `bool` this pass: one `Set` to the state in `toggled`; empty otherwise.
    pub events: EditEvents<bool>,
    /// The enabled swatch was asked for its context menu this pass: a secondary click on it, Shift+F10 (or the Menu key off
    /// macOS) while it has focus, or an AccessKit `ShowContextMenu`. The swatch's access node offers `ShowContextMenu`
    /// only when a `Trigger::Context` opener is registered on it or the host calls `offer_context_menu` for its id in
    /// that pass.
    /// The host opens its menu for the swatch; the request is not an activation and does not set `clicked`.
    pub context: bool,
}

impl Outcome for SwatchOutput {
    type Value = bool;

    fn response(&self) -> &Response {
        &self.response
    }

    #[cfg(feature = "testing")]
    fn story_facts(&self) -> crate::testing::StoryOutput {
        crate::testing::StoryOutput::of_edit(&self.response, &self.events)
    }
}

/// A swatch in a collection, such as a cell of a colour table, reports no item event.
impl<E> crate::contract::ItemOutput<E> for SwatchOutput {
    fn into_event(self) -> Option<E> {
        None
    }
}

/// A colour well that shows a colour from data and reports its activation; it edits nothing.
///
/// The colour fills the well over a checkerboard where it has alpha, inside a thin ring that separates it from the
/// panel. A `Mixed` colour shows a neutral well with a dash, or with [`mixed_mark`](Swatch::mixed_mark) a question
/// mark, muted on the neutral well or black on white, and has no colour value. `with_fill` shows any
/// [`SwatchFill`]: a before and after pair, the hue wheel, a picture or an empty well. An [`optional`](Swatch::optional)
/// swatch of no colour shows the sunken well with a diagonal and reads "None". An [`icon`](Swatch::icon) swatch shows
/// its glyph on the empty well, as a palette's Other… cell does. A click reports `clicked` and the
/// `activation`; a secondary click, or Shift+F10 (or the Menu key off macOS) on the focused swatch, reports `context`,
/// for the host's context menu. A swatch with a `picker` key also files a `ColorRequest` for that key, opened at the swatch's colour
/// and titled with its label, as `pick_color`; the host opens its colour picker and answers with the picked colour. A
/// `Mixed` swatch files a request with no colour: the host's picker opens empty and the first pick sets the colour.
/// The host writes the pick to every target. A swatch given a payload with [`drag`](Swatch::drag) drags it to the
/// drop targets that take its type.
///
/// AccessKit reports a colour well named by the label, whose value is the colour as `#rrggbb` (`#rrggbbaa` when
/// translucent) and whose colour value is the colour; a mixed well has the value "Mixed" and no colour value. A split
/// well's value is both colours, "#before / #after", and its colour value the after colour; an empty well's value is
/// "Empty"; the hue wheel and a picture have no value, their label names them.
/// `member` makes the swatch a member of the enclosing `RadioGroup`: a radio button, checked when the group holds its
/// value, whose keys and focus are the group's. `cell` makes it a cell of a table of touching swatches, a list box
/// option. `toggled` makes it a toggle chip, a toggle button: the filled well with the accent ring when on, the
/// colour as a ring when off. The accent ring is `selected`, a checked radio or an on chip. `marks` draws the cell
/// marks (`CellMarks`): a thin edge in the text colour just inside the outline for a cell that stands out from its row,
/// such as the harmony colour among its variations, and the locked, web-safe, transparent, source, global, spot and
/// inverted marks. Global, spot and inverted wells have accessible descriptions. `stroke` shows the colour as a ring
/// and `face` replaces the fill with a host painter; both are drawn on a square or round well. `drawn` draws a well of
/// one color in another color without changing what it reports. `shape` makes the well round, or a hexagon, a cell of a
/// honeycomb. `caption` writes a short text at the top of the well and `bar` draws a channel's colour along its
/// bottom: an export's channel wells. A lone square well widens to hold a caption wider than it, as at the large text
/// size, and a ring to hold it in its open middle.
#[derive(crate::contract::Component, crate::contract::Props)]
#[component(
    content_painter,
    probe(Swatch<u8>),
    exempt(case = "state:Invalid", reason = "A host refuses a chip by not applying `toggled`; production's filter chip has no refused look.")
)]
pub struct Swatch<T: Value + 'static = ()> {
    #[common]
    common: Common,
    fill: SwatchFill,
    /// The value this swatch stands for in its `RadioGroup`.
    member: Option<T>,
    /// A cell of a table of touching swatches: `size.icon.md` square with square corners.
    #[style_key]
    #[prop(flag)]
    cell: bool,
    /// A cell shown as a well, at the control height with the well's corners: a palette's swatches.
    #[style_key]
    #[prop(flag)]
    well: bool,
    /// A radio dot: a round `size.icon.sm` well centred in a `size.control.sm` square cell, the selection ring round
    /// the cell's edge, clear of the dot: a row of channel dots.
    #[style_key]
    #[prop(flag)]
    dot: bool,
    /// Paints these marks on the well: the edge mark, a locked corner square, a web-safe centre diamond, the
    /// transparent checker half, the source-colour corner triangle and the inverted corner triangle, each from tokens.
    #[prop]
    marks: CellMarks,
    /// The well shows its colour as a ring: a band of the colour round the edge, open in the middle. A `Mixed` colour is
    /// a ring of the neutral mixed well with its mark in the middle.
    #[style_key]
    #[prop(flag)]
    stroke: bool,
    /// The face the well shows over its checker instead of the colour; ring, mark and mixed look unchanged.
    #[prop]
    face: Option<FacePaint>,
    /// A short caption centred over the well (above its channel [`bar`](Swatch::bar)) in the caption text role, inked
    /// by the swatch's contrast pick (a channel's letter, an option's name), or in the open middle of a ring in the ink
    /// of the surface behind it; the accessible name starts with it. A `Mixed` well shows it in place of its mark.
    /// A well too narrow for any of its characters, as a [`SwatchShape::Bar`] is, leaves it out.
    #[prop(into)]
    caption: Option<crate::runtime::env::Label>,
    /// The color a well of one color draws in place of its own, for a host that previews how the color comes out (its
    /// nearest printable one). A custom [`FacePaint`] takes precedence. The accessible value, color request, and host
    /// data keep the well's own color.
    #[prop]
    drawn: Option<Srgba>,
    /// The shape of the well.
    #[prop]
    shape: SwatchShape,
    /// The mark a `Mixed` well shows: the dash, or a question mark (muted, or black on white).
    #[prop]
    mixed_mark: MixedMark,
    /// What a `Mixed` well reads to assistive technology in place of "Mixed": "Not set" for a colour nobody chose.
    #[prop(into)]
    mixed_label: Option<crate::runtime::env::Label>,
    /// The key of the `ColorRequest` a click files.
    #[prop(into)]
    picker: Option<String>,
    /// The glyph an icon cell paints over its empty well, in place of a colour.
    icon: Option<IconId>,
    /// A bar along the well's bottom in the theme's colour of this channel, so a well of one channel names it apart
    /// from its colour. It is not the [`SwatchShape::Bar`] well.
    #[style_key]
    #[prop]
    bar: Option<crate::style::DataChannel>,
    /// A toggle chip's shown state, a given `bool` as a `ToggleButton`'s is: on is the filled well with the checked
    /// look, off the stroke ring.
    toggle: Option<Bind<'static, bool>>,
    /// The payload a drag from the well carries, set by [`drag`](Swatch::drag).
    drag: Option<Arc<dyn Any + Send + Sync>>,
    checked: bool,
    activation: Option<Activation>,
}

impl Swatch<()> {
    /// A swatch of `color` named `label`.
    pub fn new(label: impl Into<crate::runtime::env::Label>, color: impl Into<Mixed<Srgba>>) -> Self {
        Swatch::with_fill(label, SwatchFill::Color(color.into()))
    }

    /// A swatch whose well shows `fill`, named `label`.
    pub fn with_fill(label: impl Into<crate::runtime::env::Label>, fill: SwatchFill) -> Self {
        Swatch {
            common: Common::new(),
            fill,
            member: None,
            cell: false,
            well: false,
            dot: false,
            marks: CellMarks::default(),
            stroke: false,
            face: None,
            caption: None,
            drawn: None,
            shape: SwatchShape::default(),
            mixed_mark: MixedMark::default(),
            mixed_label: None,
            picker: None,
            icon: None,
            bar: None,
            toggle: None,
            drag: None,
            checked: false,
            activation: None,
        }
        .label(label)
    }

    /// A swatch that can be "no colour": `None` paints the sunken well with the diagonal and reads as "None".
    pub fn optional(label: impl Into<crate::runtime::env::Label>, color: impl Into<Mixed<Option<Srgba>>>) -> Swatch<()> {
        Swatch::with_fill(label, SwatchFill::optional(color.into()))
    }

    /// A well with the catalogue glyph `icon` on top; its access node is an option named `label` with no colour value.
    pub fn icon(label: impl Into<crate::runtime::env::Label>, icon: IconId) -> Swatch<()> {
        Swatch { icon: Some(icon), ..Swatch::with_fill(label, SwatchFill::Color(Mixed::Mixed)) }
    }
}

impl<T: Value + 'static> Swatch<T> {
    /// A toggle chip: `Some(on)` shows the filled well with the accent ring when on and the stroke ring when off, is
    /// a toggle button whose shown `bool` is `on`, and a click, Space or Enter sets it to `!on`, reported in
    /// `SwatchOutput::toggled` and as a `Set` in `SwatchOutput::events`. Not combined with `member`.
    #[must_use]
    pub fn toggled(self, on: Option<bool>) -> Self {
        debug_assert!(on.is_none() || self.member.is_none(), "a toggle chip is not a radio member");
        Swatch { toggle: on.map(Bind::given), ..self }
    }

    /// Makes the swatch the member standing for `value` of the enclosing `RadioGroup<U>`.
    pub fn member<U: Value + 'static>(self, value: U) -> Swatch<U> {
        debug_assert!(self.toggle.is_none(), "a radio member is not a toggle chip");
        Swatch {
            common: self.common,
            fill: self.fill,
            member: Some(value),
            cell: self.cell,
            well: self.well,
            dot: self.dot,
            marks: self.marks,
            stroke: self.stroke,
            face: self.face,
            caption: self.caption,
            drawn: self.drawn,
            shape: self.shape,
            mixed_mark: self.mixed_mark,
            mixed_label: self.mixed_label,
            picker: self.picker,
            icon: self.icon,
            bar: self.bar,
            toggle: self.toggle,
            drag: self.drag,
            checked: false,
            activation: None,
        }
    }

    /// A primary drag that starts on the well carries `payload` through the drag session, with a ghost as large as the
    /// well, for the drop targets of type `P` (a gradient thumbnail dropped on art or on a swatch list); `None` drags
    /// nothing, as a `SwatchPair` well without a payload does. The swatch keeps its click.
    #[must_use]
    pub fn drag<P: Clone + Send + Sync + 'static>(mut self, payload: Option<P>) -> Self {
        self.drag = payload.map(|payload| Arc::new(payload) as Arc<dyn Any + Send + Sync>);
        self
    }
}

/// The marks of a swatch cell: each is painted from tokens. Other crates build them with the builders, as
/// `#[non_exhaustive]` forbids a struct literal outside this crate.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct CellMarks {
    /// A thin edge in the text colour just inside the outline.
    pub edge: bool,
    /// A locked corner square.
    pub locked: bool,
    /// A web-safe centre diamond.
    pub web_safe: bool,
    /// The transparent checker half.
    pub transparent: bool,
    /// The source-colour corner triangle.
    pub source: Option<Srgba>,
    /// A corner triangle at the top end corner in the contrasting ink.
    pub inverted: bool,
    /// A contrasting triangle for a global colour, at the bottom end corner, or at the bottom start corner beside a
    /// source-colour mark.
    pub global: bool,
    /// A global corner with a contrasting dot inside for a spot colour.
    pub spot: bool,
}

impl CellMarks {
    /// Sets the global colour mark.
    #[must_use]
    pub fn global(self, on: bool) -> Self {
        Self { global: on, ..self }
    }

    /// Sets the spot colour mark, including its corner triangle.
    #[must_use]
    pub fn spot(self, on: bool) -> Self {
        Self { spot: on, ..self }
    }

    /// Sets the inverted mark.
    #[must_use]
    pub fn inverted(self, on: bool) -> Self {
        Self { inverted: on, ..self }
    }

    /// Sets the edge mark.
    #[must_use]
    pub fn edge(self, on: bool) -> Self {
        Self { edge: on, ..self }
    }

    /// Sets the locked mark.
    #[must_use]
    pub fn locked(self, on: bool) -> Self {
        Self { locked: on, ..self }
    }

    /// Sets the web-safe mark.
    #[must_use]
    pub fn web_safe(self, on: bool) -> Self {
        Self { web_safe: on, ..self }
    }

    /// Sets the transparent mark.
    #[must_use]
    pub fn transparent(self, on: bool) -> Self {
        Self { transparent: on, ..self }
    }

    /// Sets the source-colour mark.
    #[must_use]
    pub fn source(self, color: Srgba) -> Self {
        Self { source: Some(color), ..self }
    }
}

/// The share of a ring well's shorter side its band of colour takes.
pub const RING_SHARE: f32 = 0.3;

/// [`RING_SHARE`] of the well's shorter side, before it is rounded to the whole pixels a ring's band is drawn with.
#[deprecated(note = "use `RingWell::new(draw, well).band`, the band as it is drawn")]
#[must_use]
pub fn ring_band(well: Rect) -> f32 {
    well.width().min(well.height()) * RING_SHARE
}

/// A ring well on the pixel grid: the well, the band of colour and the outlines lie on whole physical pixels, so the
/// band is equally thick on every side and ends where the outline round the open middle does.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct RingWell {
    /// The well, its edges on whole pixels.
    pub well: Rect,
    /// The thickness of the band on every side, in points: [`RING_SHARE`] of the shorter side of the well as given to
    /// [`RingWell::new`], rounded to whole pixels, at least one. Moving the well does not change it.
    pub band: f32,
    /// The open middle: the well less its band. `None` in a well so small that the band covers it.
    pub hole: Option<Rect>,
    /// The width of each outline, in points: the whole pixels `stroke.thin` covers, at least one. Rounded down, so at a
    /// fractional scale the outlines take no more of the band than `stroke.thin` does.
    line: f32,
}

impl RingWell {
    /// The ring of `well` on the display `draw` paints to: `well` snapped to whole pixels, with a band taken from the
    /// size of `well` alone, and an open middle when the snapped well has room inside the band.
    #[must_use]
    pub fn new(draw: &Draw<'_>, well: Rect) -> Self {
        let pixel = draw.width(StrokeWidth::Hairline);
        // To a thousandth of a pixel: the same size at another position can differ by a rounding error, which would
        // tip a band of exactly half a pixel over (15 pixels at 0.3 is 4.5).
        let side_pixels = (well.width().min(well.height()) / pixel * 1e3).round() / 1e3;
        let well = well.round_to_pixels(1.0 / pixel);
        let band = (side_pixels * RING_SHARE).round().max(1.0) * pixel;
        let hole = well.shrink(band);
        // Half a pixel: a hole of no pixels can come out a rounding error wide.
        let open = hole.width() > 0.5 * pixel && hole.height() > 0.5 * pixel;
        // A hair over, so a whole number of pixels does not round down by a rounding error.
        let line = (draw.width(StrokeWidth::Thin) / pixel + 1e-3).floor().max(1.0) * pixel;
        RingWell { well, band, hole: open.then_some(hole), line }
    }

    /// Returns the corners of the open middle, concentric with a well whose corners are `radius`.
    pub fn hole_corners(&self, radius: CornerRadius) -> CornerRadius {
        offset_corners(radius, -self.band)
    }

    /// The ring whose outer outline, which lies outside its well, ends at the edges of `cell`.
    fn inside(draw: &Draw<'_>, cell: Rect) -> Self {
        let outer = RingWell::new(draw, cell);
        RingWell::new(draw, outer.well.shrink(outer.line))
    }
}

/// Adds `amount` points to each corner, rounding and clamping each radius as [`UiTokens::corner`] does.
fn offset_corners(radius: CornerRadius, amount: f32) -> CornerRadius {
    let corner = |value: u8| UiTokens::corner(f32::from(value) + amount).nw;
    CornerRadius { nw: corner(radius.nw), ne: corner(radius.ne), sw: corner(radius.sw), se: corner(radius.se) }
}

/// Paints `color` as a ring in `well` ([`RingWell`]): a band of the colour round the edge, open in the middle, each side
/// with the edge and the inner edge (`SwatchStyle::inner_edge`) that stand out from the colour, in `state`.
pub fn paint_ring(draw: &Draw<'_>, well: Rect, color: Srgba, style: &SwatchStyle, state: &StateSet, radius: CornerRadius) {
    paint_band(draw, &RingWell::new(draw, well), DataColor::new(Color32::from(color)), radius);
    paint_ring_edges(draw, well, Some(color), style, state, radius);
}

/// Paints a mixed value as a ring in `well` ([`RingWell`]), so a mixed stroke well is told apart from a mixed filled
/// one: a band of the mixed well's neutral fill with a ring's outlines in `state`, open in the middle, and `mark` centered
/// in the opening at the well's size of it, or smaller where the opening has less room. The mark is in the ink of the
/// surface the well sits on, which shows through the opening; [`MixedMark::QuestionOnWhite`] shows its white in the band.
/// A well so small that its band covers the middle shows the mark over the whole well.
pub fn paint_mixed_ring(draw: &Draw<'_>, well: Rect, mark: MixedMark, style: &SwatchStyle, state: &StateSet, radius: CornerRadius) {
    paint_mixed_ring_with(draw, well, &RingMark { mark, room: None, parts: &[(Rect::EVERYTHING, None)] }, style, state, radius);
}

/// [`paint_mixed_ring`] with `mark` centered in `room`, the part of `well` that nothing painted later covers, and still
/// inside the open middle. A `room` that meets no part of the opening leaves the mark out.
pub fn paint_mixed_ring_in(draw: &Draw<'_>, well: Rect, mark: MixedMark, room: Rect, style: &SwatchStyle, state: &StateSet, radius: CornerRadius) {
    paint_mixed_ring_with(draw, well, &RingMark { mark, room: Some(room), parts: &[(Rect::EVERYTHING, None)] }, style, state, radius);
}

/// The mark of a mixed ring and how it is painted.
struct RingMark<'a> {
    mark: MixedMark,
    /// The part of the well that holds the mark: the whole of it for `None`.
    room: Option<Rect>,
    /// The part of the mark in each rect is in the ink beside it, `ring_mark` for `None`. No parts leave the mark out of
    /// the open middle, where a caption goes.
    parts: &'a [(Rect, Option<DataColor>)],
}

/// The well of a mixed value whose caption is drawn in place of `mark`: the fill the mark has behind it.
fn unmarked_fill(mark: MixedMark) -> WellFill {
    if mark == MixedMark::QuestionOnWhite { WellFill::Color(Srgba::WHITE) } else { WellFill::Empty }
}

/// Paints [`paint_mixed_ring`] with its mark as `marked` gives it.
fn paint_mixed_ring_with(draw: &Draw<'_>, well: Rect, marked: &RingMark<'_>, style: &SwatchStyle, state: &StateSet, radius: CornerRadius) {
    let RingMark { mark, room, parts } = *marked;
    let ring = RingWell::new(draw, well);
    let white = (mark == MixedMark::QuestionOnWhite).then_some(Srgba::WHITE);
    if let Some(hole) = ring.hole {
        let band = white.map_or(StrokeColor::from(style.mixed), |white| DataColor::new(Color32::from(white)).into());
        paint_band(draw, &ring, band, radius);
        // In a component that paints its own disabled look, the mark dims as its data does.
        let share = if state.is_disabled() { Opacity::DISABLED } else { 1.0 };
        let room = room.map_or(hole, |room| hole.intersect(room));
        for (part, ink) in parts {
            draw.clipped(*part, |draw| {
                draw.faded(share, |draw| paint_mark_in(draw, &ring, room, mark, *ink, style));
            });
        }
    } else if let Some(room) = room {
        draw.mixed_well_in(ring.well, radius, mark, room);
    } else {
        draw.swatch_well(ring.well, radius, mark.fill());
    }
    paint_ring_edges(draw, well, white, style, state, radius);
}

/// The open middle `hole` of a ring as rects from its top to its bottom, each as wide as the opening is there: a `pixel`
/// high along its corners, rounded by `corner` points or by half its shorter side when that is less, and one for its
/// straight sides.
fn opening_rows(hole: Rect, corner: f32, pixel: f32) -> Vec<Rect> {
    let radius = corner.min(hole.width().min(hole.height()) / 2.0);
    if radius <= 0.0 {
        return vec![hole];
    }
    let straight = hole.height() / 2.0 - radius;
    let mut rows: Vec<Rect> = Vec::new();
    let mut top = hole.min.y;
    #[expect(clippy::while_float, reason = "one turn for each hairline of a swatch's height")]
    while top < hole.max.y - 0.5 * pixel {
        let off = ((top + pixel / 2.0 - hole.center().y).abs() - straight).clamp(0.0, radius);
        let inset = radius - (radius * radius - off * off).max(0.0).sqrt();
        let row = Rect::from_min_max(pos2(hole.min.x + inset, top), pos2(hole.max.x - inset, top + pixel));
        match rows.last_mut() {
            Some(last) if last.x_range() == row.x_range() => last.max.y = row.max.y,
            _ => rows.push(row),
        }
        top += pixel;
    }
    rows
}

/// Paints the mark of a mixed value in `ink`, `ring_mark` for `None`, centered in `room`, the open middle of `ring` or a
/// part of it, and inside it. A `room` with no area shows no mark.
fn paint_mark_in(draw: &Draw<'_>, ring: &RingWell, room: Rect, mark: MixedMark, ink: Option<DataColor>, style: &SwatchStyle) {
    if !room.is_positive() {
        return;
    }
    if mark == MixedMark::Dash {
        let color = ink.map_or(StrokeColor::from(style.ring_mark), StrokeColor::from);
        if draw.own_mark(marks::MIXED, Rect::from_center_size(room.center(), ring.well.size().min(room.size())), color) {
            return;
        }
        // `glyph::dash` is half as long as its rect is wide: the length it has in the whole well, or the room's width
        // less an outline's width at each end where there is room for it.
        let length = (room.width() - 2.0 * ring.line).max(ring.line).min(room.width());
        let bounds = Rect::from_center_size(room.center(), Vec2::new(ring.well.width().min(2.0 * length), room.height()));
        let width = draw.width(StrokeWidth::Medium).min(room.height());
        draw.stroke(&glyph::dash(bounds), DataWidth::points(width), color);
        return;
    }
    draw.mark_within(&style.inked(TextRun::new("?").role(TypeRole::Caption), ink), room);
}

/// Paints the band of `ring`, whose well has corners `radius`, in `fill`, and nothing in the open middle.
fn paint_band(draw: &Draw<'_>, ring: &RingWell, fill: impl Into<StrokeColor>, radius: CornerRadius) {
    let fill = fill.into();
    let pixel = draw.width(StrokeWidth::Hairline);
    let (mut rect, mut corners, mut remaining) = (ring.well, radius, ring.band);
    // Inside strokes widen nonzero corners smaller than their width. Each stroke ends at the tightest remaining
    // corner or the band's inner edge, and the next starts there without overlapping it. Rounded corners may stay
    // nonzero below one pixel per point, but each stroke consumes at least one pixel until the band is complete.
    loop {
        let smallest = [corners.nw, corners.ne, corners.sw, corners.se].into_iter().filter(|&corner| corner > 0).min();
        let width = smallest.map_or(remaining, |corner| RuleWidth::Points(f32::from(corner)).points(1.0 / pixel).min(remaining));
        draw.stroke(&PaintShape::Rect(rect, corners), DataWidth::points(width), fill);
        remaining -= width;
        // Half a pixel: the widths are whole pixels, so what is left is none or a pixel at least.
        if remaining < 0.5 * pixel {
            break;
        }
        rect = rect.shrink(width);
        corners = offset_corners(corners, -width);
    }
}

/// Paints the outlines of a ring well: on each side of the band (round the well and round its open middle), the edge
/// and the inner edge (`SwatchStyle::inner_edge`) that stand out from `color`, or from the mixed well for `None`, in
/// `state`. [`paint_ring`] draws them over a solid band; a host that fills the band with another paint (a gradient,
/// a pattern, No Color) draws them over its own band, as [`RingWell`] places it. A band too thin for both lines round the
/// middle gets only the edge there, or neither.
pub fn paint_ring_edges(draw: &Draw<'_>, well: Rect, color: Option<Srgba>, style: &SwatchStyle, state: &StateSet, radius: CornerRadius) {
    let RingWell { well, band, hole, line } = RingWell::new(draw, well);
    let width = DataWidth::points(line);
    let contrast = style.inner_edge(color);
    let edge = state.resolve(&style.edge);
    draw.stroke(&PaintShape::Rect(well, radius), width, contrast);
    draw.stroke(&PaintShape::Rect(well.expand(line), offset_corners(radius, line)), width, edge);
    let Some(hole) = hole else { return };
    // Beside the line inside the well's edge, a thin band has room for fewer lines round the hole, or for none.
    let room = (band / line + 1e-3).floor();
    if room >= 3.0 {
        draw.stroke(&PaintShape::Rect(hole.expand(2.0 * line), offset_corners(radius, -band + 2.0 * line)), width, contrast);
    }
    if room >= 2.0 {
        draw.stroke(&PaintShape::Rect(hole.expand(line), offset_corners(radius, -band + line)), width, edge);
    }
}

impl<T: Value + 'static> Component for Swatch<T> {
    const ROLE: Role = Role::COLOR_WELL;

    fn feedback_role(&self) -> Role {
        if self.member.is_some() {
            Role::RADIO_BUTTON
        } else if self.toggle.is_some() {
            Role::BUTTON
        } else if self.cell || self.icon.is_some() {
            Role::LIST_BOX_OPTION
        } else {
            Self::ROLE
        }
    }

    const PARTS: bool = false;
    const OVERLAYS: bool = false;
    const ALT_ROLES: &'static [Role] = &[Role::RADIO_BUTTON, Role::BUTTON, Role::LIST_BOX_OPTION];
    const DISABLED: DisabledLook = DisabledLook::Faded;
    /// A toggle chip's state is one given `bool`, which has no mixed state.
    const SINGLE_VALUE: bool = true;
    type Style = SwatchStyle;
    type Output = SwatchOutput;

    fn style(cx: &StyleCx<'_>, key: SwatchStyleKey<T>) -> SwatchStyle {
        let colors = &cx.tokens.color;
        let metrics = SwatchMetrics::of(cx);
        let clear = cx.color(Rgba::TRANSPARENT);
        let rest = cx.color(colors.line.control_edge);
        let accent = cx.color(colors.accent.indicator);
        SwatchStyle {
            metrics: Metrics::new(),
            focus: cx.focus_look(),
            side: if key.dot {
                cx.tokens.size.control.sm
            } else if key.cell && !key.well {
                metrics.cell
            } else {
                metrics.side
            },
            width: if key.dot {
                cx.tokens.size.control.sm
            } else if key.cell {
                if key.well { metrics.side } else { metrics.cell }
            } else {
                metrics.width
            },
            radius: if key.cell && !key.well { CornerRadius::ZERO } else { metrics.radius },
            edge: Stateful::new(rest),
            ring: Stateful::new(clear).on(States::new(accent, accent, accent, accent)).when(Flags::LEAD, cx.color(colors.line.focus)),
            mark: cx.color(colors.text.normal),
            mark_size: cx.tokens.size.icon.sm,
            glyph: cx.tokens.size.icon.sm,
            checker: [cx.color(colors.overlay.checker_light), cx.color(colors.overlay.checker_dark)],
            mixed: cx.color(colors.surface.sunken),
            ring_mark: cx.ink(cx.surface_ink),
            text_contrast: craft_theme::text_contrast_min(cx.contrast()),
            bar: Vec2::new(cx.tokens.stroke.heavy, cx.tokens.size.icon.md),
            channel_bar_color: key.bar.map(|channel| DataColor::new(crate::style::rgba_color(channel.token(&colors.data)))),
            channel_bar_height: cx.tokens.stroke.heavy,
            channel_bar_inset: cx.tokens.space.pad.chip,
            caption_clear: cx.tokens.stroke.thin,
            dot: cx.tokens.size.icon.sm,
            own_dot: (cx.tokens.size.icon.sm, (cx.tokens.size.control.sm - cx.tokens.size.icon.sm).max(0.0)),
        }
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        if self.shape == SwatchShape::Bar {
            return cx.style.bar;
        }
        let side = cx.style.side;
        if self.dot {
            let ((own, room), dot) = (cx.style.own_dot, cx.style.dot);
            return Vec2::splat(if dot > own { side.max(dot + room) } else { side });
        }
        // Only a lone square well widens; a round or hexagon well and a table's cell keep their shape. A
        // well that fills its width (`Sizing::FillWidth`) measures this size too: the size step widens it where the
        // body around gives it the width, and a body sizing from its content (a popover's) keeps it at this size.
        if self.shape != SwatchShape::Square || self.cell {
            return Vec2::splat(side);
        }
        // Text grows with the text size and a control height does not, so a long caption widens its well. In a ring it
        // keeps clear of the band as well, and a toggle chip, a ring when off, keeps one size on and off.
        let ring = self.stroke || self.toggle.is_some();
        let clear = cx.style.caption_clear + if ring { RING_SHARE * side } else { 0.0 };
        let caption = self
            .caption
            .as_ref()
            .filter(|caption| !caption.as_str().is_empty())
            .map_or(0.0, |caption| cx.layout(&TextRun::new(caption.as_str()).role(TypeRole::SectionCaption)).size().x + 2.0 * clear);
        Vec2::new(cx.style.width.max(caption), side)
    }

    fn sense(&self) -> Sense {
        if self.drag.is_some() { Sense::CLICK | Sense::FOCUS | Sense::DRAG } else { Sense::CLICK | Sense::FOCUS }
    }

    /// Registers with the enclosing group when it is a member; reports the click; starts the drag of its payload.
    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        if let (PressPhase::DragStart { start, .. }, Some(payload)) = (cx.press().phase, &self.drag)
            && start.button == PointerButton::Primary
            && cx.resolved.enabled
        {
            crate::runtime::drag::start(&cx.ctx, cx.id, &cx.env, payload.clone(), Vec::new(), DragPreview::frame(cx.rect.size(), None));
        }
        if let Some(value) = &self.member {
            let group = cx.env.get::<GroupHandle<RadioKind<T>>>();
            group.register(value.clone(), cx.id, cx.resolved.enabled);
            cx.join_roving();
            self.checked = group.is(value);
        }
        match self.shape {
            _ if self.dot => cx.focus_shape(FocusShape::Circle),
            SwatchShape::Square | SwatchShape::Bar => {}
            SwatchShape::Round => cx.focus_shape(FocusShape::Circle),
            SwatchShape::Hexagon => cx.focus_shape(FocusShape::Polygon(hexagon(cx.rect))),
        }
        self.activation = cx.activation().filter(|_| cx.resolved.enabled);
        // A toggle chip's activation flips its shown bool, as a `ToggleButton`'s does; a read-only chip refuses it.
        if self.activation.is_some() && self.toggle.is_some() {
            let on = cx.value().copied().unwrap_or(false);
            cx.set(!on);
        }
    }

    fn bind(&mut self) -> Option<BindMut<'_, bool>> {
        self.toggle.as_mut().map(Bind::reborrow)
    }

    fn flags(&self) -> Flags {
        let mut flags = Flags::empty();
        flags.set(Flags::CHECKED, self.checked);
        flags
    }

    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        let role = self.feedback_role();
        if role != Self::ROLE {
            access.role(role);
        }
        // The name starts with the caption the well shows; the label follows when it says more.
        if let Some(caption) = &self.caption {
            let caption = cx.env.resolve(caption).as_str().to_owned();
            // A caption that is the label already names the well through it.
            if !caption.is_empty() && caption != cx.resolved.label {
                let label = cx.resolved.label;
                access.name(if label.is_empty() { Name::Text(caption) } else { Name::Joined(vec![caption, label.to_owned()]) });
            }
        }
        if self.marks.global || self.marks.spot || self.marks.inverted {
            let kinds = cx.words::<SwatchKindWords>();
            let words = cx.words::<ChoiceWords>();
            let mut described = Vec::new();
            if self.marks.spot {
                described.push(kinds.spot.as_str());
            } else if self.marks.global {
                described.push(kinds.global.as_str());
            }
            if self.marks.inverted {
                described.push(words.inverted.as_str());
            }
            let marks = described.join(", ");
            // This description replaces the host's own on the node, so it starts with the host's words.
            let host = cx.resolved.description.map(str::trim_end).filter(|host| !host.is_empty());
            access.description(match host {
                Some(host) => format!("{}. {marks}", host.strip_suffix('.').unwrap_or(host)),
                None => marks,
            });
        }
        if self.icon.is_some() {
            return;
        }
        match &self.fill {
            SwatchFill::Color(Mixed::Same(color)) => {
                access.value(color.to_hex());
                access.color(*color);
            }
            SwatchFill::Color(Mixed::Mixed) => {
                match &self.mixed_label {
                    Some(label) => access.value(cx.env.resolve(label).as_str()),
                    None => access.value(cx.words::<ChoiceWords>().swatch_mixed.as_str()),
                };
            }
            SwatchFill::Split(before, after) => {
                let (from, to) = (before.to_hex(), after.to_hex());
                access.value(cx.words::<ChoiceWords>().swatch_split.fill(&[("before", &from), ("after", &to)]));
                access.color(*after);
            }
            SwatchFill::Empty => {
                access.value(cx.words::<ChoiceWords>().swatch_empty.as_str());
            }
            SwatchFill::None => {
                access.value(cx.words::<ChoiceWords>().swatch_none.as_str());
            }
            SwatchFill::Spectrum | SwatchFill::Image(_) | SwatchFill::Neutral => {}
        }
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        // A well with room for none of the caption's characters, as a bar has, would show its ellipsis alone.
        let shows = |caption: &str| {
            let width = if self.dot { cx.style.dot } else { cx.rect.width() };
            let layout = ui.draw().layout(&TextRun::new(caption).role(TypeRole::SectionCaption).elide(), width);
            !layout.elided || layout.galley.text().chars().any(|c| !c.is_whitespace() && !matches!(c, '\u{2026}' | '\u{200f}'))
        };
        let caption = self.caption.as_ref().map(|caption| cx.env.resolve(caption));
        let caption = caption.filter(|caption| !caption.as_str().trim().is_empty() && shows(caption.as_str()));
        let drawn = match self.fill {
            SwatchFill::Color(Mixed::Same(_)) if self.face.is_none() => self.drawn.map(|color| SwatchFill::Color(Mixed::Same(color))),
            _ => None,
        };
        // An off toggle chip shows its colour as the ring.
        let stroke = self.stroke || cx.value() == Some(&false);
        let ground = |scx: &StyleCx<'_>| {
            let fill = Rgba::from(scx.surface(cx.env.surface()).fill);
            // What a scrim holds sits on the surface below it, which the scrim darkens.
            if scx.surface_ink == Ink::OnDark { over(scx.tokens.color.surface.scrim, fill) } else { fill }
        };
        let face = Face {
            caption: caption.as_ref().map(|caption| caption.as_str()),
            style: cx.style,
            state: cx.state(),
            fill: drawn.as_ref().unwrap_or(&self.fill),
            face: self.face.as_ref(),
            stroke: stroke.then(|| ui.with_style(cx.resolved.variant, ground)),
            marks: self.marks,
            glyph: self.icon.as_ref(),
            shape: if self.dot { SwatchShape::Round } else { self.shape },
            dot: self.dot,
            mixed_mark: self.mixed_mark,
            rtl: cx.flow.is_rtl(),
        };
        face.paint(&ui.content_painter(cx), cx.rect);
    }

    fn finish(self, cx: Cx<'_, Self>) -> SwatchOutput {
        let color = match &self.fill {
            SwatchFill::Color(color) => color.same().copied(),
            _ => None,
        };
        let events = cx.edit_response().events;
        let toggled = events.value().copied();
        let pick_color = self.picker.filter(|_| self.activation.is_some()).map(|key| ColorRequest::new(key, color).title(cx.label()));
        SwatchOutput {
            response: cx.response.clone(),
            clicked: self.activation.is_some(),
            activation: self.activation,
            pick_color,
            toggled,
            events,
            context: cx.resolved.enabled && cx.context_requested(),
        }
    }
}

/// What the one swatch face painter paints: the well in `shape` (the empty sunken well under the `glyph` of an icon
/// cell, the host's face over a checkerboard, a ring of the colour, or `fill`), the channel bar and the `caption`, then
/// the outline, the cell marks and the selection ring, in `state`. A split well's before half is at the start edge, the
/// transparent mark's checker half and the corner marks follow the flow, mirrored when `rtl`. The `caption` is centred
/// in the well above the channel bar, in the caption role set in capitals.
struct Face<'a> {
    style: &'a SwatchStyle,
    state: &'a StateSet,
    fill: &'a SwatchFill,
    face: Option<&'a FacePaint>,
    /// The caption the well shows, never blank. A mixed well shows it in place of its mark.
    caption: Option<&'a str>,
    /// For a stroke's well, the colour behind it, which a ring's open middle and translucent band show.
    stroke: Option<Rgba>,
    marks: CellMarks,
    glyph: Option<&'a IconId>,
    shape: SwatchShape,
    /// The well is a radio dot's, small in the middle of its cell.
    dot: bool,
    mixed_mark: MixedMark,
    rtl: bool,
}

impl Face<'_> {
    fn paint(&self, painter: &ContentPainterCx<'_>, cell: Rect) {
        let style = self.style;
        // A dot's well is its small round centre; its selection ring goes round the cell, clear of the dot.
        let well = if self.dot { Rect::from_center_size(cell.center(), Vec2::splat(style.dot)) } else { cell };
        let edge = self.outline(well);
        let ring = self.ring();
        if let Some(glyph) = self.glyph {
            self.well(painter, well, WellFill::Empty);
            painter.with_draw(|draw| {
                let side = style.glyph.min(well.width()).min(well.height());
                draw.icon(Rect::from_center_size(well.center(), Vec2::splat(side)), &IconSpec::svg(glyph.clone()).color(style.mark));
            });
        } else {
            match (self.face, ring) {
                (Some(face), _) => {
                    painter.checker_with(&Checker::new(), well, self.radius(well));
                    face.paint(painter, well);
                }
                (None, Some(_)) => {}
                (None, None) => self.paint_fill(painter, well),
            }
        }
        if self.marks.transparent {
            let half = self.halves(well)[1].intersect(well);
            match self.shape {
                SwatchShape::Square | SwatchShape::Bar => painter.checker_with(&Checker::new(), half, CornerRadius::ZERO),
                SwatchShape::Round | SwatchShape::Hexagon => painter.clipped(half, |painter| self.color_well(painter, well, Some(CLEAR))),
            }
        }
        painter.with_draw(|draw| {
            match ring {
                // The ring's outline sits outside its well, so the well is taken in by one line to keep the outline in the rect.
                Some(color) => {
                    let inner = RingWell::inside(draw, well).well;
                    match color {
                        Mixed::Same(color) => paint_ring(draw, inner, *color, style, self.state, self.radius(inner)),
                        Mixed::Mixed => {
                            let parts = match self.stroke {
                                Some(ground) if self.caption.is_none() => self.parts(well, self.middle_inks(ground)),
                                _ => Vec::new(),
                            };
                            let marked = RingMark { mark: self.mixed_mark, room: None, parts: &parts };
                            paint_mixed_ring_with(draw, inner, &marked, style, self.state, self.radius(inner));
                        }
                    }
                }
                None => draw.stroke(&edge, StrokeWidth::Thin, self.state.resolve(&style.edge)),
            }
            // After the ring, whose band and mark would cover the channel bar and the caption.
            self.paint_channel(draw, well, ring.map(|_| RingWell::inside(draw, well)));
            self.paint_marks(draw, well);
            let ring = if self.dot { self.outline(cell.shrink(draw.width(StrokeWidth::Thick) / 2.0)) } else { edge };
            draw.stroke(&ring, StrokeWidth::Thick, self.state.resolve(&style.ring));
        });
    }

    /// The value the face shows as a ring; `None` for a well drawn another way.
    fn ring(&self) -> Option<&Mixed<Srgba>> {
        match self.fill {
            // A ring is drawn on a square or round well: a mixed hexagon stays the filled mixed well.
            SwatchFill::Color(Mixed::Mixed) if self.shape == SwatchShape::Hexagon => None,
            SwatchFill::Color(color) if self.stroke.is_some() && self.face.is_none() && self.glyph.is_none() => Some(color),
            _ => None,
        }
    }

    /// Everything on the start side of the middle of `well` and everything on its end side, where the transparent mark
    /// shows the checker.
    fn halves(&self, well: Rect) -> [Rect; 2] {
        let middle = well.center().x;
        let (left, right) = (Rect::EVERYTHING.with_max_x(middle), Rect::EVERYTHING.with_min_x(middle));
        if self.rtl { [right, left] } else { [left, right] }
    }

    /// The [`halves`](Self::halves) of `well`, each with its ink of `inks`; one part where both inks are the same.
    fn parts<I: Copy + PartialEq>(&self, well: Rect, inks: [I; 2]) -> Vec<(Rect, I)> {
        if inks[0] == inks[1] { vec![(Rect::EVERYTHING, inks[0])] } else { self.halves(well).into_iter().zip(inks).collect() }
    }

    /// The inks that stand out from `colors`, those of the start and the end half of the well: one for both, or with the
    /// transparent mark, whose checker can be far from the color beside it, one for each half.
    fn inks_on(&self, colors: [Option<Srgba>; 2]) -> [DataColor; 2] {
        if self.marks.transparent { colors.map(|color| self.style.contrast_ink(&[color])) } else { [self.style.contrast_ink(&colors); 2] }
    }

    /// The inks of what lies in the start and the end half of a ring's open middle, `ring_mark` for `None`. `ground`
    /// shows there, and the checker in the transparent mark's half.
    fn middle_inks(&self, ground: Rgba) -> [Option<DataColor>; 2] {
        let style = self.style;
        let checker = self.marks.transparent && !style.mark_reads_on(Some(CLEAR), ground);
        [None, checker.then(|| style.contrast_ink(&[Some(CLEAR)]))]
    }

    /// The colours a caption stands on: those the well shows ([`shown_colors`](Self::shown_colors)), and the clear
    /// well's checker for an empty one.
    fn caption_colors(&self) -> [Option<Srgba>; 2] {
        match self.fill {
            SwatchFill::Empty => [Some(CLEAR); 2],
            _ => self.shown_colors(),
        }
    }

    /// The rect in `well` whose corners the corner marks sit at: the well itself, or for a round or hexagon well the
    /// rect inscribed in its outline, as the corners of the well's own rect lie outside the shape.
    fn mark_room(&self, well: Rect) -> Rect {
        match self.shape {
            SwatchShape::Square | SwatchShape::Bar => well,
            SwatchShape::Round => well.shrink(well.width().min(well.height()) / 2.0 * (1.0 - std::f32::consts::FRAC_1_SQRT_2)),
            // Two thirds of the hexagon's rect: its corners lie on the slanted edges.
            SwatchShape::Hexagon => Rect::from_center_size(well.center(), well.size() * (2.0 / 3.0)),
        }
    }

    /// The cell marks that `Draw` paints, with the corner marks at the start-top, end-top and end-bottom corners of the
    /// flow. A global or spot mark moves to the start-bottom corner where the source triangle has the end-bottom one.
    fn paint_marks(&self, draw: &Draw<'_>, well: Rect) {
        let (marks, rtl, style) = (&self.marks, self.rtl, self.style);
        let room = self.mark_room(well);
        let short = room.width().min(room.height());
        let kind = marks.global || marks.spot;
        let inks = self.inks_on(self.shown_colors());
        let every_corner = kind && marks.source.is_some();
        // A mark of at most half the room leaves the marks at the other corners clear.
        let side = match self.shape {
            SwatchShape::Square | SwatchShape::Bar if !every_corner => style.mark_size.min(short),
            _ => style.mark_size.min(short / 2.0),
        };
        if marks.edge {
            let inside = self.outline(well.shrink(draw.width(StrokeWidth::Thin)));
            draw.stroke(&inside, StrokeWidth::Thin, style.mark);
        }
        if marks.locked {
            let x = if rtl { room.max.x - side } else { room.min.x };
            let square = Rect::from_min_size(pos2(x, room.min.y), Vec2::splat(side));
            draw.fill(&PaintShape::Rect(square, CornerRadius::ZERO), style.mark);
        }
        if marks.web_safe {
            let (c, h) = (well.center(), style.mark_size.min(well.width()).min(well.height()) / 2.0);
            let diamond = vec![pos2(c.x, c.y - h), pos2(c.x + h, c.y), pos2(c.x, c.y + h), pos2(c.x - h, c.y)];
            draw.stroke(&PaintShape::Polygon(diamond), StrokeWidth::Thin, style.mark);
        }
        if let Some(color) = marks.source {
            let (x, step) = if rtl { (room.min.x, side) } else { (room.max.x, -side) };
            let triangle = vec![pos2(x, room.max.y), pos2(x + step, room.max.y), pos2(x, room.max.y - side)];
            draw.data_fill(&PaintShape::Polygon(triangle), DataColor::new(Color32::from(color)));
        }
        if kind {
            // Keep the mark inside the outline and scale it to small cells as well as palette wells.
            let inner = well.shrink(draw.width(StrokeWidth::Thin));
            let side = side.min(inner.width().min(inner.height()) * 0.3);
            let inner = self.mark_room(inner);
            if side > 0.0 {
                let at_left = rtl != marks.source.is_some();
                let (x, step) = if at_left { (inner.min.x, side) } else { (inner.max.x, -side) };
                let y = inner.max.y;
                let triangle = vec![pos2(x, y), pos2(x + step, y), pos2(x, y - side)];
                // It lies in the end half, or beside a source triangle in the start half.
                let ink = inks[usize::from(marks.source.is_none())];
                draw.data_fill(&PaintShape::Polygon(triangle), ink);
                if marks.spot {
                    let center = pos2(x + step * 0.3, y - side * 0.3);
                    let dot = style.contrast_ink(&[Some(Srgba::from(ink.0))]);
                    draw.data_fill(&PaintShape::Circle(center, side * 0.2), dot);
                }
            }
        }
        if marks.inverted {
            // The end-top corner: the one the locked square (start-top) and the source triangle (end-bottom) leave free.
            let (x, step) = if rtl { (room.min.x, side) } else { (room.max.x, -side) };
            let triangle = vec![pos2(x, room.min.y), pos2(x + step, room.min.y), pos2(x, room.min.y + side)];
            let triangle = PaintShape::Polygon(triangle);
            // In a small square well it reaches past the middle.
            for (part, ink) in self.parts(well, inks) {
                draw.clipped(part, |draw| draw.data_fill(&triangle, ink));
            }
        }
    }

    /// The colors the start and the end half of the well show under its caption and marks: both halves of a split well,
    /// the color of a color well, and the mixed well for any other fill, with the transparent mark's checker over the
    /// end half. A ring's band lies on the surface behind the well, or on that checker. A mixed well, or the band of a
    /// mixed ring, is white with [`MixedMark::QuestionOnWhite`].
    fn shown_colors(&self) -> [Option<Srgba>; 2] {
        let ground = self.stroke.filter(|_| self.ring().is_some());
        // A host's face and an icon's empty well take the place of the white one.
        let white = self.mixed_mark == MixedMark::QuestionOnWhite && self.face.is_none() && self.glyph.is_none();
        let [start, end] = match (self.fill, ground) {
            (SwatchFill::Color(Mixed::Same(color)), Some(ground)) => {
                let band = Some(over(color.to_rgba(), ground).into());
                [band, if self.marks.transparent { Some(*color) } else { band }]
            }
            (SwatchFill::Color(Mixed::Mixed), _) if white => [Some(Srgba::WHITE); 2],
            (SwatchFill::Color(color), _) => [color.same().copied(); 2],
            (SwatchFill::Split(before, after), _) => [Some(*before), Some(*after)],
            _ => [None; 2],
        };
        [start, if self.marks.transparent && ground.is_none() { Some(CLEAR) } else { end }]
    }

    /// The channel bar along the well's bottom, in the channel's data colour, and the caption centred in the well
    /// above it, in the ink that stands out from the well. In a `ring` the caption is centred in the open middle, in the
    /// ink that reads on the surface behind the well, and what crosses a band that ink does not read on is in the ink that
    /// stands out from the band. What lies in the transparent mark's half takes the ink that reads on its checker.
    fn paint_channel(&self, draw: &Draw<'_>, well: Rect, ring: Option<RingWell>) {
        let style = self.style;
        let inset = style.channel_bar_inset;
        let mut room = well;
        if let Some(color) = style.channel_bar_color {
            let bottom = well.max.y - inset;
            let bar = Rect::from_min_max(pos2(well.min.x + inset, bottom - style.channel_bar_height), pos2(well.max.x - inset, bottom));
            if bar.is_positive() {
                draw.data_fill(&PaintShape::Rect(bar, CornerRadius::ZERO), color);
                room.max.y = bar.min.y;
            }
        }
        if let Some(caption) = self.caption {
            let run = TextRun::new(caption).role(TypeRole::SectionCaption).align(HAlign::Center).elide();
            // The channel bar lies on the band, and in a small well over the foot of the open middle as well.
            let open = ring.and_then(|ring| {
                let (hole, ground) = (ring.hole?, self.stroke?);
                let middle = hole.with_max_y(hole.max.y.min(room.max.y));
                middle.is_positive().then_some((ring, hole, middle, ground))
            });
            let Some((ring, hole, middle, ground)) = open else {
                for (part, ink) in self.parts(well, self.inks_on(self.caption_colors())) {
                    draw.clipped(part, |draw| {
                        draw.text(room, &run.clone().data_color(ink));
                    });
                }
                return;
            };
            room = Rect::from_center_size(middle.center(), well.size());
            let layout = draw.layout(&run, room.width());
            // Where `Draw::text` puts it: a line higher than its room starts at the room's top.
            let spare = (room.size() - layout.size()).max(Vec2::ZERO);
            let letters = layout.galley.mesh_bounds.translate((room.min + spare / 2.0).to_vec2());
            let corner = f32::from(ring.hole_corners(self.radius(ring.well)).nw);
            let rows = opening_rows(hole, corner, draw.width(StrokeWidth::Hairline));
            // Text starts on a whole pixel, which can take it half a point off `letters` to any side.
            let inner = letters.shrink(0.5);
            let across = |row: &Rect| !row.y_range().intersects(inner.y_range()) || (row.min.x <= inner.min.x && inner.max.x <= row.max.x);
            let fits = hole.min.y <= inner.min.y && inner.max.y <= hole.max.y && rows.iter().all(across);
            let part = |rect: Rect, ink: Option<DataColor>| {
                // The left half holds nothing of what lies right of a row, nor the right half of what lies left of it.
                if rect.is_positive() {
                    draw.clipped(rect, |draw| {
                        draw.text(room, &style.inked(run.clone(), ink));
                    });
                }
            };
            // On a band the surface shows through, or one near the surface's color, the ink of the middle reads as well.
            let on_middle = self.middle_inks(ground);
            let on_band = self.shown_colors().map(|band| (!style.mark_reads_on(band, ground)).then(|| style.contrast_ink(&[band])));
            if fits || on_middle == on_band {
                for (half, ink) in self.parts(well, on_middle) {
                    part(half, ink);
                }
                return;
            }
            let inks = [(on_middle[0], on_band[0]), (on_middle[1], on_band[1])];
            for (half, (on_middle, on_band)) in self.parts(well, inks) {
                part(half.with_max_y(hole.min.y), on_band);
                part(half.with_min_y(hole.max.y), on_band);
                for row in rows.iter().filter(|row| row.y_range().intersects(letters.y_range().expand(0.5))) {
                    let line = Rect::from_x_y_ranges(half.x_range(), row.y_range());
                    part(line.with_max_x(row.min.x), on_band);
                    part(row.intersect(half), on_middle);
                    part(line.with_min_x(row.max.x), on_band);
                }
            }
        }
    }

    /// The corners of a well in `rect`: the style's for a square, half the shorter side for a round one (a circle,
    /// or a pill when wider than tall).
    fn radius(&self, rect: Rect) -> CornerRadius {
        match self.shape {
            SwatchShape::Round => UiTokens::corner(rect.width().min(rect.height()) / 2.0),
            SwatchShape::Square | SwatchShape::Hexagon | SwatchShape::Bar => self.style.radius,
        }
    }

    /// The outline of a well in `rect`.
    fn outline(&self, rect: Rect) -> PaintShape {
        match self.shape {
            SwatchShape::Square | SwatchShape::Round | SwatchShape::Bar => PaintShape::Rect(rect, self.radius(rect)),
            SwatchShape::Hexagon => PaintShape::Polygon(hexagon(rect)),
        }
    }

    fn paint_fill(&self, painter: &ContentPainterCx<'_>, well: Rect) {
        match self.fill {
            // The caption, drawn later at the same spot, takes the place of the mark.
            SwatchFill::Color(Mixed::Mixed) if self.caption.is_some() => self.well(painter, well, unmarked_fill(self.mixed_mark)),
            SwatchFill::Color(color) => self.color_well(painter, well, color.same().copied()),
            SwatchFill::Empty => self.color_well(painter, well, Some(CLEAR)),
            SwatchFill::None => self.well(painter, well, WellFill::None),
            SwatchFill::Neutral => match self.shape {
                SwatchShape::Hexagon => self.well(painter, well, WellFill::Empty),
                SwatchShape::Square | SwatchShape::Round | SwatchShape::Bar => {
                    painter.with_draw(|draw| draw.surface(well, SurfaceKind::Raised, Corners::All));
                }
            },
            SwatchFill::Split(before, after) => {
                self.color_well(painter, well, Some(*before));
                let middle = well.center().x;
                let end = if self.rtl {
                    Rect::from_x_y_ranges(well.left()..=middle, well.y_range())
                } else {
                    Rect::from_x_y_ranges(middle..=well.right(), well.y_range())
                };
                painter.clipped(end, |painter| self.color_well(painter, well, Some(*after)));
            }
            SwatchFill::Spectrum => {
                let mesh = spectrum_mesh(well.center(), &self.corners(well));
                match self.shape {
                    SwatchShape::Hexagon => painter.data_shapes([Shape::mesh(mesh)]),
                    SwatchShape::Square | SwatchShape::Round | SwatchShape::Bar => painter.mesh_in(well, self.radius(well), mesh),
                }
            }
            SwatchFill::Image(image) => {
                self.color_well(painter, well, Some(CLEAR));
                let texture = TextureCache::texture(painter.painter.ctx(), SwatchImageKey(image.key), || image.pixels().clone());
                let uv = cover_uv(image.pixels().size, well.size());
                match self.shape {
                    SwatchShape::Hexagon => {
                        let corners = hexagon(well);
                        let mut mesh = Mesh::with_texture(texture);
                        for &pos in &corners {
                            let at = (pos - well.min) / well.size();
                            mesh.vertices.push(egui::epaint::Vertex { pos, uv: uv.lerp_inside(at), color: UNTINTED });
                        }
                        for k in 1..corners.len() as u32 - 1 {
                            mesh.add_triangle(0, k, k + 1);
                        }
                        painter.data_shapes([Shape::mesh(mesh)]);
                    }
                    SwatchShape::Square | SwatchShape::Round | SwatchShape::Bar => {
                        painter.picture(texture, well, uv, f32::from(self.radius(well).nw))
                    }
                }
            }
        }
    }

    /// The well of `color` (the checkerboard behind a translucent one, the mixed mark of `None`) over `well`.
    fn color_well(&self, painter: &ContentPainterCx<'_>, well: Rect, color: Option<Srgba>) {
        self.well(painter, well, self.mixed_mark.well(color));
    }

    /// The well `fill` over `well`, in the swatch's shape.
    fn well(&self, painter: &ContentPainterCx<'_>, well: Rect, fill: WellFill) {
        painter.with_draw(|draw| match self.shape {
            SwatchShape::Hexagon => draw.swatch_polygon_well(&hexagon(well), fill),
            SwatchShape::Square | SwatchShape::Round | SwatchShape::Bar => draw.swatch_well(well, self.radius(well), fill),
        });
    }

    /// The corners of the polygon a hue wheel is laid over: the hexagon, or the rect, whose rounded corners
    /// `mesh_in` pulls the wheel inside.
    fn corners(&self, well: Rect) -> Vec<Pos2> {
        match self.shape {
            SwatchShape::Hexagon => hexagon(well),
            SwatchShape::Square | SwatchShape::Round | SwatchShape::Bar => {
                vec![well.left_top(), well.right_top(), well.right_bottom(), well.left_bottom()]
            }
        }
    }
}

/// The hue wheel over the convex polygon `corners` round `centre`: full colours, each point along an edge the hue of
/// its direction from the centre, red straight up and the hues going clockwise. Each slice has its own centre vertex
/// in the slice's middle hue, so the hues meet at the centre without a blend towards one colour.
fn spectrum_mesh(centre: Pos2, corners: &[Pos2]) -> Mesh {
    let hue = |pos: Pos2| {
        let d = pos - centre;
        let degrees = d.x.atan2(-d.y).to_degrees().rem_euclid(360.0);
        Color32::from(Srgba::from_hsb(Hsb { h: degrees, s: 1.0, b: 1.0 }))
    };
    let rim: Vec<Pos2> = corners
        .iter()
        .enumerate()
        .flat_map(|(k, &from)| {
            let to = corners[(k + 1) % corners.len()];
            (0..SPECTRUM_STEPS).map(move |step| from.lerp(to, step as f32 / SPECTRUM_STEPS as f32))
        })
        .collect();
    let mut mesh = Mesh::default();
    for (k, &from) in rim.iter().enumerate() {
        let to = rim[(k + 1) % rim.len()];
        let at = mesh.vertices.len() as u32;
        mesh.colored_vertex(centre, hue(from.lerp(to, 0.5)));
        mesh.colored_vertex(from, hue(from));
        mesh.colored_vertex(to, hue(to));
        mesh.add_triangle(at, at + 1, at + 2);
    }
    mesh
}

/// The part of a picture of `size` pixels that covers a well of `well` points at the picture's aspect: all of it
/// along the side that fits, the middle along the other.
fn cover_uv(size: [usize; 2], well: Vec2) -> Rect {
    let (width, height) = (size[0].max(1) as f32, size[1].max(1) as f32);
    let picture = width / height;
    let room = if well.y > 0.0 { well.x / well.y } else { 1.0 };
    if picture > room {
        let share = room / picture;
        Rect::from_x_y_ranges((0.5 - share / 2.0)..=(0.5 + share / 2.0), 0.0..=1.0)
    } else {
        let share = picture / room;
        Rect::from_x_y_ranges(0.0..=1.0, (0.5 - share / 2.0)..=(0.5 + share / 2.0))
    }
}

/// The corners of the pointy-top hexagon inscribed in `rect`: the vertices at the middle of the top and bottom edges,
/// the vertical sides spanning the middle half of the height. The honeycomb layout hit-tests against the same points.
pub(super) fn hexagon(rect: Rect) -> Vec<Pos2> {
    let quarter = rect.height() / 4.0;
    let middle = rect.center().x;
    vec![
        pos2(middle, rect.top()),
        pos2(rect.right(), rect.top() + quarter),
        pos2(rect.right(), rect.bottom() - quarter),
        pos2(middle, rect.bottom()),
        pos2(rect.left(), rect.bottom() - quarter),
        pos2(rect.left(), rect.top() + quarter),
    ]
}

/// The face of a swatch outside a `Swatch`: a preset thumbnail of a colour (`PresetFns::thumb`). It paints
/// what a non-cell `Swatch` of the same colour paints, from the style that `Swatch` resolves, with the selected
/// ring when `selected`.
#[derive(Clone, Copy, Debug)]
pub struct SwatchFace {
    color: Mixed<Option<Srgba>>,
    selected: bool,
}

impl SwatchFace {
    /// The face of `color`, not selected.
    pub fn new(color: impl Into<Mixed<Srgba>>) -> Self {
        let color = match color.into() {
            Mixed::Same(color) => Mixed::Same(Some(color)),
            Mixed::Mixed => Mixed::Mixed,
        };
        SwatchFace { color, selected: false }
    }

    /// The face of a colour that can be "no colour": `None` paints the sunken well with the diagonal.
    pub fn optional(color: impl Into<Mixed<Option<Srgba>>>) -> SwatchFace {
        SwatchFace { color: color.into(), selected: false }
    }

    /// Whether the selected ring shows.
    #[must_use]
    pub const fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    /// Paints the face filling `rect`.
    pub fn paint(&self, cx: &ContentPainterCx<'_>, rect: Rect) {
        let key = Swatch::optional("", self.color).style_key();
        let scope = cx.style_cx();
        let style = resolve_style(&scope, key, cx.painter.ctx(), Swatch::<()>::style);
        let (flags, on) = if self.selected { (Flags::SELECTED, 1.0) } else { (Flags::empty(), 0.0) };
        let state = StateSet::new(State::Rest, flags, StateMix::new(0.0, 0.0, on));
        let fill = SwatchFill::optional(self.color);
        let face = Face {
            style: &style,
            state: &state,
            fill: &fill,
            face: None,
            caption: None,
            stroke: None,
            marks: CellMarks::default(),
            glyph: None,
            shape: SwatchShape::Square,
            dot: false,
            mixed_mark: MixedMark::Dash,
            rtl: false,
        };
        face.paint(cx, rect);
    }
}
