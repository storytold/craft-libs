//! [`InfoPanel`]: a read-only readout grid of the colour, position and size under the pointer.

use craft_behavior::{ColumnWidth, IconId};
use craft_cms::convert::CmykConverter;
use craft_theme::Srgba;
use craft_theme::variant::Tone;
use craft_ui::buttons::{IconButton, PopupMark};
use craft_ui::contract::{Entry, Gap, Outcome as _, Pattern, PopupKind, Props as _, Show as _, ShowContainer as _, Trigger};
use craft_ui::display::{Divider, Icon, Shade, Text};
use craft_ui::form::{Field, FieldGroup};
use craft_ui::layout::{CellAlign, GridFit};
use craft_ui::layout_components::{Grid, Row, Stack};
use craft_ui::menu::Menu;
use craft_ui::notices::{Notice, NoticeLayout};
use craft_ui::runtime::env::{Env, Label, UnitKind};
use craft_ui::style::TypeRole;
use egui::{Response, Ui};

use super::SamplerReadout;

#[cfg(feature = "suite")]
pub(crate) mod stories;

/// What a missing value shows.
const DASH: &str = "–";

/// A block's two halves, equal in width.
const HALVES: [ColumnWidth; 2] = [ColumnWidth::fill(1.0), ColumnWidth::fill(1.0)];

craft_ui::words! {
    /// The words of the Info panel, in the installed language unless set.
    pub struct InfoWords {
        r: "info.r" = "R";
        g: "info.g" = "G";
        b: "info.b" = "B";
        /// An Indexed Color document's palette index, under R, G and B.
        idx: "info.idx" = "Idx";
        c: "info.c" = "C";
        m: "info.m" = "M";
        y: "info.y" = "Y";
        k: "info.k" = "K";
        /// The position block's units menu.
        ruler_units: "info.rulerUnits" = "Ruler Units";
        x: "info.x" = "X";
        pos_y: "info.posY" = "Y";
        w: "info.w" = "W";
        h: "info.h" = "H";
        /// The Ruler tool's angle.
        angle: "info.angle" = "A";
        /// A plain ruler's length.
        length: "info.length" = "L";
        /// A protractor's first arm.
        length1: "info.length1" = "L1";
        /// A protractor's second arm.
        length2: "info.length2" = "L2";
        /// A move's horizontal offset.
        delta_x: "info.deltaX" = "ΔX";
        /// A move's vertical offset.
        delta_y: "info.deltaY" = "ΔY";
        /// A transform's horizontal skew.
        skew: "info.skew" = "H";
        /// The document size template.
        document: template "info.document" = "Doc: {width} x {height}";
        /// The document memory sizes template, flattened first and with layers second.
        document_sizes: template "info.documentSizes" = "Doc: {flattened}/{layered}";
        no_document: "info.noDocument" = "No document";
    }
}

/// A colour in 8-bit sRGB and CMYK percent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct InfoColor {
    /// The colour in 8-bit sRGB.
    pub rgb: [u8; 3],
    /// The colour in CMYK percent.
    pub cmyk: [u8; 4],
}

impl InfoColor {
    /// The colour with the given 8-bit sRGB and CMYK percent values, as an app already holds them.
    pub const fn from_parts(rgb: [u8; 3], cmyk: [u8; 4]) -> Self {
        InfoColor { rgb, cmyk }
    }

    /// `color` through the document's CMYK converter: the one sRGB-and-CMYK conversion, which `SamplerReadout::new` builds
    /// its `rgb` and `cmyk` through. A channel that is not finite reads as 0 and the rest is clamped.
    pub fn new(color: Srgba, cmyk: &CmykConverter) -> Self {
        let unit = |v: f32| if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 };
        let rgb = [color.r, color.g, color.b].map(unit);
        InfoColor { rgb: rgb.map(|v| (v * 255.0).round() as u8), cmyk: cmyk.from_srgb(rgb).map(|v| (unit(v) * 100.0).round() as u8) }
    }
}

/// The first colour readout in the document's own channels, in place of R, G and B: each channel's name and its value
/// as the app formats it, such as `C M Y K` in percent, a lone `K`, `L a b`, or 16-bit and 32-bit values. The app
/// picks the channels and formats the values; the panel lays them out as it lays out R, G and B.
#[derive(Clone, Debug, PartialEq)]
pub struct InfoChannels {
    cells: Vec<Cell>,
}

impl InfoChannels {
    /// Channels named `names`, in order, each with a dash for its value until `values` gives it one.
    pub fn new(names: impl IntoIterator<Item = impl Into<Label>>) -> Self {
        InfoChannels { cells: names.into_iter().map(|name| (name.into(), None)).collect() }
    }

    /// Sets the channels' values in the order of their names; a channel past the last value keeps its dash.
    #[must_use]
    pub fn values(mut self, values: impl IntoIterator<Item = impl Into<Label>>) -> Self {
        for (cell, value) in self.cells.iter_mut().zip(values) {
            cell.1 = Some(value.into());
        }
        self
    }
}

/// A tool's measure, with its values formatted by the app.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum InfoMeasure {
    /// A plain ruler: its angle and length.
    #[non_exhaustive]
    Line {
        /// The angle.
        angle: Label,
        /// The length.
        length: Label,
    },
    /// A protractor: the angle between its arms and the arms' lengths.
    #[non_exhaustive]
    Protractor {
        /// The angle between the arms.
        angle: Label,
        /// The first arm's length.
        first: Label,
        /// The second arm's length.
        second: Label,
    },
    /// An active move, shown in place of the CMYK readout.
    #[non_exhaustive]
    Move {
        /// The horizontal and vertical offsets.
        delta: [Label; 2],
        /// The angle of the move.
        angle: Label,
        /// The distance moved.
        length: Label,
    },
    /// An open transform box, shown in place of the CMYK readout.
    #[non_exhaustive]
    Transform {
        /// The horizontal and vertical scale.
        scale: [Label; 2],
        /// The rotation angle.
        angle: Label,
        /// The horizontal skew.
        skew: Label,
    },
}

impl InfoMeasure {
    /// A plain ruler's measure.
    pub fn line(angle: impl Into<Label>, length: impl Into<Label>) -> Self {
        InfoMeasure::Line { angle: angle.into(), length: length.into() }
    }

    /// A protractor's measure.
    pub fn protractor(angle: impl Into<Label>, first: impl Into<Label>, second: impl Into<Label>) -> Self {
        InfoMeasure::Protractor { angle: angle.into(), first: first.into(), second: second.into() }
    }

    /// A move's offsets, angle and distance.
    pub fn move_drag(delta: [impl Into<Label>; 2], angle: impl Into<Label>, length: impl Into<Label>) -> Self {
        InfoMeasure::Move { delta: delta.map(Into::into), angle: angle.into(), length: length.into() }
    }

    /// A transform box's scale, angle and skew.
    pub fn transform(scale: [impl Into<Label>; 2], angle: impl Into<Label>, skew: impl Into<Label>) -> Self {
        InfoMeasure::Transform { scale: scale.map(Into::into), angle: angle.into(), skew: skew.into() }
    }
}

/// What the Info panel shows.
#[non_exhaustive]
#[derive(Clone, Debug, Default)]
pub struct InfoReadings<'a> {
    /// The colour under the pointer.
    pub color: Option<InfoColor>,
    /// The pointer's position.
    pub position: Option<[Label; 2]>,
    /// The selection's extent.
    pub extent: Option<[Label; 2]>,
    /// The current tool's measure.
    pub measure: Option<InfoMeasure>,
    /// The document's dimensions; `None` is the no-document state.
    pub document: Option<[u32; 2]>,
    /// The document's memory sizes to show in place of its dimensions, when a document is present.
    pub document_sizes: Option<InfoDocumentSizes>,
    /// The colour samplers' readouts with their position labels.
    pub samplers: &'a [(SamplerReadout, [Label; 2])],
    /// The palette index under the pointer, for an Indexed Color document: `None` shows no Idx row, `Some(None)` an
    /// Idx row with a dash (off the canvas), `Some(Some(i))` an Idx row with `i`.
    pub index: Option<Option<u8>>,
    /// The first colour readout in the document's channels, in place of R, G and B from `color`; `None` keeps R, G
    /// and B.
    pub channels: Option<InfoChannels>,
    /// The caption under the colour block's two halves, such as the document's bit depth, translated by the app;
    /// `None` shows none.
    pub caption: Option<Label>,
    /// With no document, whether the colour block shows its names and caption without values in place of the
    /// "No document" notice.
    pub names_without_document: bool,
}

impl<'a> InfoReadings<'a> {
    /// Readings with nothing in them.
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets the colour.
    #[must_use]
    pub fn color(mut self, color: Option<InfoColor>) -> Self {
        self.color = color;
        self
    }

    /// Sets the position.
    #[must_use]
    pub fn position(mut self, position: Option<[Label; 2]>) -> Self {
        self.position = position;
        self
    }

    /// Sets the extent.
    #[must_use]
    pub fn extent(mut self, extent: Option<[Label; 2]>) -> Self {
        self.extent = extent;
        self
    }

    /// Sets the current tool's measure.
    #[must_use]
    pub fn measure(mut self, measure: Option<InfoMeasure>) -> Self {
        self.measure = measure;
        self
    }

    /// Sets the document's dimensions and whether a document is present.
    #[must_use]
    pub fn document(mut self, document: Option<[u32; 2]>) -> Self {
        self.document = document;
        self
    }

    /// Sets the optional memory sizes displayed in place of the dimensions.
    #[must_use]
    pub fn document_sizes(mut self, sizes: Option<InfoDocumentSizes>) -> Self {
        self.document_sizes = sizes;
        self
    }

    /// Sets the samplers.
    #[must_use]
    pub fn samplers(mut self, samplers: &'a [(SamplerReadout, [Label; 2])]) -> Self {
        self.samplers = samplers;
        self
    }

    /// Sets the palette index of an Indexed Color document: `Some` adds an Idx row under R, G and B, with a dash for
    /// `Some(None)`; `None`, the default, leaves it out.
    #[must_use]
    pub fn index(mut self, index: Option<Option<u8>>) -> Self {
        self.index = index;
        self
    }

    /// Sets the first colour readout's channels: `Some` shows them in place of R, G and B; `None`, the default, keeps
    /// R, G and B.
    #[must_use]
    pub fn channels(mut self, channels: Option<InfoChannels>) -> Self {
        self.channels = channels;
        self
    }

    /// Sets the caption under the colour block's two halves, such as "8-bit"; `None`, the default, shows none.
    #[must_use]
    pub fn caption(mut self, caption: Option<Label>) -> Self {
        self.caption = caption;
        self
    }

    /// Sets whether, with no document, the colour block shows its names and caption without values in place of the
    /// "No document" notice; `false`, the default, shows the notice.
    #[must_use]
    pub fn names_without_document(mut self, names: bool) -> Self {
        self.names_without_document = names;
        self
    }
}

/// The memory sizes of a flattened document and a document with layers, as formatted by the app.
#[derive(Clone, Debug, PartialEq)]
pub struct InfoDocumentSizes {
    flattened: Label,
    layered: Label,
}

impl InfoDocumentSizes {
    /// The app's formatted sizes, flattened first and with layers second.
    pub fn new(flattened: impl Into<Label>, layered: impl Into<Label>) -> Self {
        InfoDocumentSizes { flattened: flattened.into(), layered: layered.into() }
    }
}

/// A read-only panel of blocks, a rule between them, each block two equal halves of labelled readouts: RGB beside CMYK
/// (in percent), or the document's own channels in place of RGB, with the caption under both halves when the readings
/// carry one, with an Idx row under R/G/B when the readings carry a palette index, the Ruler tool's measure (the
/// angle A beside the length L, or a protractor's arms L1 and L2 stacked beside it), X/Y beside W/H, the document's
/// dimensions or memory sizes, then a position block and a colour block per sampler; a dash for a missing value. A
/// move's offsets or a transform's scale, angle and skew take the CMYK half's place, and the RGB half keeps its names
/// without values; `document: None` shows "No document" as a centred notice in place of the blocks, or the colour
/// block's names and caption without values when the readings ask for them.
#[must_use = "show the panel with `show`"]
#[derive(Pattern)]
pub struct InfoPanel<'a> {
    label: Label,
    readings: &'a InfoReadings<'a>,
}

/// A name and its value, or `None` for a dash.
type Cell = (Label, Option<Label>);

/// One block: the readouts of its left and right halves.
type Block = [Vec<Cell>; 2];

/// The value of a number, or `None` when it is missing.
fn number(value: Option<impl ToString>) -> Option<Label> {
    value.map(|value| Label::from(value.to_string()))
}

/// The value of a CMYK percent, or `None` when it is missing.
fn percent(value: Option<u8>) -> Option<Label> {
    value.map(|value| Label::from(format!("{value}%")))
}

/// A half of a block: its readouts as the fields of one form group, so the names carry their colons and share a
/// column and the values line up.
fn half(ui: &mut Ui, cells: &[Cell]) {
    let _ = FieldGroup::new(Label::from("")).gap(Gap::Tight).show(ui, |ui, _| {
        for (name, value) in cells {
            let value = value.clone().unwrap_or_else(|| Label::from(DASH));
            let _ = Field::new(name.clone()).value(value.as_str()).show(ui, |ui, _| {
                Text::new(value.clone()).show(ui);
            });
        }
    });
}

/// A half of a block with `caption` under it, or the plain half without one.
fn captioned_half(ui: &mut Ui, cells: &[Cell], caption: Option<&Label>) {
    let Some(caption) = caption else {
        return half(ui, cells);
    };
    let _ = Stack::new().gap(Gap::Tight).show(ui, |ui, _| {
        half(ui, cells);
        Text::new(caption.clone()).role(TypeRole::Caption).shade(Shade::Muted).show(ui);
    });
}

/// The colour block: two equal halves, each with `caption` under it when there is one.
fn color_block(ui: &mut Ui, [left, right]: &Block, caption: Option<&Label>) {
    let _ = Grid::new(&HALVES).fit(GridFit::Fixed).cells(CellAlign::Top).show(ui, |ui, _| {
        captioned_half(ui, left, caption);
        captioned_half(ui, right, caption);
    });
}

/// The colour block during a move or a transform: RGB labels alone, with the caption under them when there is one,
/// and two sets of values beside their icons.
fn move_block(ui: &mut Ui, left: &[Cell], caption: Option<&Label>, rows: [(&'static str, &[Cell]); 2]) {
    use craft_behavior::IconId;
    use craft_ui::display::Icon;
    use craft_ui::layout_components::Row;

    let labels: Vec<_> = left.iter().map(|(name, _)| (name.clone(), Some(Label::Empty))).collect();
    let _ = Grid::new(&HALVES).fit(GridFit::Fixed).cells(CellAlign::Top).show(ui, |ui, _| {
        captioned_half(ui, &labels, caption);
        let _ = Stack::new().gap(Gap::Tight).show(ui, |ui, _| {
            for (icon, cells) in rows {
                let _ = Row::new().gap(Gap::Tight).show(ui, |ui, _| {
                    Icon::new(IconId::new(icon).into()).show(ui);
                    half(ui, cells);
                });
            }
        });
    });
}

/// A block: two equal halves, which stay beside each other in a narrow panel.
fn block(ui: &mut Ui, [left, right]: &Block) {
    let _ = Grid::new(&HALVES).fit(GridFit::Fixed).cells(CellAlign::Top).show(ui, |ui, _| {
        half(ui, left);
        half(ui, right);
    });
}

/// The position and extent block with a units menu beside X/Y and a decorative icon beside W/H.
fn position_with_units(ui: &mut Ui, [left, right]: &Block, label: &Label, units: &[UnitKind], current: UnitKind) -> Option<UnitKind> {
    let numbers = Env::of(ui).units();
    let opener = Grid::new(&HALVES)
        .fit(GridFit::Fixed)
        .cells(CellAlign::Top)
        .show(ui, |ui, _| {
            let position = Row::new().gap(Gap::Tight).show(ui, |ui, _| {
                let opener = IconButton::new(IconId::new("sampler"))
                    .label(label.clone())
                    .popup(PopupKind::Menu)
                    .popup_mark(PopupMark::Menu)
                    .choice(numbers.name(current))
                    .show(ui);
                half(ui, left);
                opener.response
            });
            let _ = Row::new().gap(Gap::Tight).show(ui, |ui, _| {
                Icon::new(IconId::new("marquee_rect").into()).show(ui);
                half(ui, right);
            });
            position.inner
        })
        .inner
        .flatten()?;
    // An ampersand in a translated unit name is text, not a menu mnemonic.
    let entries: Vec<_> =
        units.iter().map(|&unit| Entry::new(unit, numbers.name(unit).as_str().replace('&', "&&")).checked(unit == current)).collect();
    Menu::new(label.clone()).values().opened_by(&opener, Trigger::Press).pick(ui, &entries).picked
}

impl<'a> InfoPanel<'a> {
    /// A panel named `label` over `readings`.
    pub fn new(label: impl Into<Label>, readings: &'a InfoReadings<'a>) -> Self {
        InfoPanel { label: label.into(), readings }
    }

    /// Draws the grid.
    pub fn show(self, ui: &mut Ui) -> Response {
        self.show_grid(ui, None).0
    }

    /// Draws the grid with a ruler-unit menu in the caller's order and reports any unit picked on this pass.
    /// The caller owns and applies the choice. With no document or no choices, the menu and both icons are omitted.
    pub fn show_with_ruler_units(self, ui: &mut Ui, units: &[UnitKind], current: UnitKind) -> (Response, Option<UnitKind>) {
        self.show_grid(ui, (!units.is_empty()).then_some((units, current)))
    }

    fn show_grid(self, ui: &mut Ui, ruler_units: Option<(&[UnitKind], UnitKind)>) -> (Response, Option<UnitKind>) {
        let InfoPanel { label, readings } = self;
        let words = Env::of(ui).words::<InfoWords>();
        let name = |label: &Label| -> Label { label.clone() };
        let rgb_names = [name(&words.r), name(&words.g), name(&words.b)];
        let cmyk_names = [name(&words.c), name(&words.m), name(&words.y), name(&words.k)];
        let caption = readings.caption.as_ref();
        let Some([width, height]) = readings.document else {
            if !readings.names_without_document {
                return (Notice::new(Tone::Neutral, words.no_document.clone()).layout(NoticeLayout::Centred).show(ui).response().clone(), None);
            }
            let first: Vec<Label> = match &readings.channels {
                Some(channels) => channels.cells.iter().map(|(name, _)| name.clone()).collect(),
                None => rgb_names.to_vec(),
            };
            let blank = |names: Vec<Label>| -> Vec<Cell> { names.into_iter().map(|name| (name, Some(Label::Empty))).collect() };
            let colors: Block = [blank(first), blank(cmyk_names.to_vec())];
            let response = Stack::new().label(label).show(ui, |ui, _| color_block(ui, &colors, caption)).output;
            return (response, None);
        };
        let mut picked = None;
        let response = Stack::new()
            .label(label)
            .show(ui, |ui, _| {
                let color = readings.color;
                let mut rgb: Vec<Cell> = match &readings.channels {
                    Some(channels) => channels.cells.clone(),
                    None => rgb_names.iter().enumerate().map(|(at, name)| (name.clone(), number(color.map(|color| color.rgb[at])))).collect(),
                };
                if let Some(index) = readings.index {
                    rgb.push((name(&words.idx), number(index)));
                }
                let cmyk = cmyk_names.iter().enumerate().map(|(at, name)| (name.clone(), percent(color.map(|color| color.cmyk[at])))).collect();
                let colors: Block = [rgb, cmyk];
                let mut blocks = if let Some(InfoMeasure::Move { delta, angle, length }) = &readings.measure {
                    let offsets = [(name(&words.delta_x), Some(delta[0].clone())), (name(&words.delta_y), Some(delta[1].clone()))];
                    let measure = [(name(&words.angle), Some(angle.clone())), (name(&words.length), Some(length.clone()))];
                    move_block(ui, &colors[0], caption, [("move", &offsets), ("gradient_angle", &measure)]);
                    Divider::horizontal().show(ui);
                    Vec::new()
                } else if let Some(InfoMeasure::Transform { scale, angle, skew }) = &readings.measure {
                    let scale = [(name(&words.w), Some(scale[0].clone())), (name(&words.h), Some(scale[1].clone()))];
                    let turn = [(name(&words.angle), Some(angle.clone())), (name(&words.skew), Some(skew.clone()))];
                    move_block(ui, &colors[0], caption, [("scale_horizontal", &scale), ("rotate_cw", &turn)]);
                    Divider::horizontal().show(ui);
                    Vec::new()
                } else {
                    vec![colors]
                };
                let colors_first = !blocks.is_empty();
                match &readings.measure {
                    Some(InfoMeasure::Line { angle, length }) => {
                        blocks.push([vec![(name(&words.angle), Some(angle.clone()))], vec![(name(&words.length), Some(length.clone()))]]);
                    }
                    Some(InfoMeasure::Protractor { angle, first, second }) => {
                        blocks.push([
                            vec![(name(&words.angle), Some(angle.clone()))],
                            vec![(name(&words.length1), Some(first.clone())), (name(&words.length2), Some(second.clone()))],
                        ]);
                    }
                    Some(InfoMeasure::Move { .. } | InfoMeasure::Transform { .. }) | None => {}
                }
                let (position, extent) = (readings.position.as_ref(), readings.extent.as_ref());
                let axes = [(name(&words.x), name(&words.w)), (name(&words.pos_y), name(&words.h))];
                let (mut at, mut size) = (Vec::new(), Vec::new());
                for (axis, (position_name, extent_name)) in axes.into_iter().enumerate() {
                    at.push((position_name, position.map(|at| at[axis].clone())));
                    size.push((extent_name, extent.map(|size| size[axis].clone())));
                }
                let position_block = blocks.len();
                blocks.push([at, size]);
                for (at, readings) in blocks.iter().enumerate() {
                    if at > 0 {
                        Divider::horizontal().show(ui);
                    }
                    if at == position_block
                        && let Some((units, current)) = ruler_units
                    {
                        picked = position_with_units(ui, readings, &words.ruler_units, units, current);
                    } else if at == 0 && colors_first {
                        color_block(ui, readings, caption);
                    } else {
                        block(ui, readings);
                    }
                }
                let size = match &readings.document_sizes {
                    Some(sizes) => words.document_sizes.fill(&[("flattened", sizes.flattened.as_str()), ("layered", sizes.layered.as_str())]),
                    None => words.document.fill(&[("width", &width.to_string()), ("height", &height.to_string())]),
                };
                Divider::horizontal().show(ui);
                Text::new(Label::from(size)).show(ui);
                for (readout, position) in readings.samplers {
                    Divider::horizontal().show(ui);
                    Text::new(Label::from(format!("#{}", readout.number))).show(ui);
                    let place = [vec![(name(&words.x), Some(position[0].clone()))], vec![(name(&words.pos_y), Some(position[1].clone()))]];
                    let rgb = rgb_names.iter().zip(readout.rgb).map(|(name, value)| (name.clone(), number(Some(value)))).collect();
                    let cmyk = cmyk_names.iter().zip(readout.cmyk).map(|(name, value)| (name.clone(), percent(Some(value)))).collect();
                    block(ui, &place);
                    block(ui, &[rgb, cmyk]);
                }
            })
            .output;
        (response, picked)
    }
}
