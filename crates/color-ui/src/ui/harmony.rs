//! Harmony controls: `HarmonyWheel`, the colours of a harmony as markers on a hue and saturation wheel, and
//! `HarmonyPanel`, Color Guide (rule, harmony strip, variation grid). The maths is [`crate::harmony`].

use craft_behavior::{EditEvent, Mixed, Proposal, Selection};
use craft_theme::{Hsb, Srgba};
use craft_ui::contract::{
    Bind, CommandSet, Entry, Gap, Held, NoValue, Outcome, Pattern, Props as _, Remember as _, Show as _, ShowContainer as _, Sizing,
};
use craft_ui::display::Text;
use craft_ui::layout::RowAlign;
use craft_ui::layout_components::{Row, Stack};
use craft_ui::menu::PanelRow;
use craft_ui::pickers::Select;
use craft_ui::runtime::commands::{CommandRef, CommandState};
use craft_ui::runtime::env::{Env, Label};
use craft_ui::runtime::memory::sub;
use egui::{Response, Ui};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::marker::PhantomData;
use std::sync::Arc;

use super::picker::{ChannelRow, ChannelRule};
use super::{ColorDisc, DiscHit, DiscLook, DiscRadius};
use crate::harmony::{Guide, GuideOptions, Harmony, Variation};
use craft_ui::choice::{CellMarks, Swatch, SwatchSpacing, SwatchTable, SwatchTableOutput};

#[cfg(feature = "suite")]
pub(crate) mod stories;

craft_ui::words! {
    /// The words of the harmony controls and of the Color Guide panel menu.
    #[non_exhaustive]
    pub struct HarmonyWords {
        rule: "harmony.rule" = "Rule";
        brightness: "harmony.brightness" = "Brightness";
        saturation: "harmony.saturation" = "Saturation";
        set_base: "harmony.setBase" = "Set base color to the current color";
        harmony: "harmony.harmony" = "Harmony colors";
        variations: "harmony.variations" = "Variations";
        shades: "harmony.shades" = "Shades";
        tints: "harmony.tints" = "Tints";
        cool: "harmony.cool" = "Cool";
        warm: "harmony.warm" = "Warm";
        muted: "harmony.muted" = "Muted";
        vivid: "harmony.vivid" = "Vivid";
        complementary: "harmony.ruleComplementary" = "Complementary";
        complementary2: "harmony.ruleComplementary2" = "Complementary 2";
        split_complementary: "harmony.ruleSplitComplementary" = "Split Complementary";
        left_complement: "harmony.ruleLeftComplement" = "Left Complement";
        right_complement: "harmony.ruleRightComplement" = "Right Complement";
        analogous: "harmony.ruleAnalogous" = "Analogous";
        analogous2: "harmony.ruleAnalogous2" = "Analogous 2";
        monochromatic: "harmony.ruleMonochromatic" = "Monochromatic";
        shades_rule: "harmony.ruleShades" = "Shades";
        triad: "harmony.ruleTriad" = "Triad";
        triad2: "harmony.ruleTriad2" = "Triad 2";
        triad3: "harmony.ruleTriad3" = "Triad 3";
        tetrad: "harmony.ruleTetrad" = "Tetrad";
        tetrad2: "harmony.ruleTetrad2" = "Tetrad 2";
        tetrad3: "harmony.ruleTetrad3" = "Tetrad 3";
        compound: "harmony.ruleCompound" = "Compound";
        compound2: "harmony.ruleCompound2" = "Compound 2";
        high_contrast: "harmony.ruleHighContrast" = "High Contrast";
        high_contrast2: "harmony.ruleHighContrast2" = "High Contrast 2";
        high_contrast3: "harmony.ruleHighContrast3" = "High Contrast 3";
        pentagram: "harmony.rulePentagram" = "Pentagram";
        none: "harmony.none" = "None";
        black: "harmony.black" = "Black";
        white: "harmony.white" = "White";
    }
}

impl HarmonyWords {
    /// The name of `rule`.
    pub fn rule_name(&self, rule: Harmony) -> &Label {
        match rule {
            Harmony::Complementary => &self.complementary,
            Harmony::Complementary2 => &self.complementary2,
            Harmony::SplitComplementary => &self.split_complementary,
            Harmony::LeftComplement => &self.left_complement,
            Harmony::RightComplement => &self.right_complement,
            Harmony::Analogous => &self.analogous,
            Harmony::Analogous2 => &self.analogous2,
            Harmony::Monochromatic => &self.monochromatic,
            Harmony::Shades => &self.shades_rule,
            Harmony::Triad => &self.triad,
            Harmony::Triad2 => &self.triad2,
            Harmony::Triad3 => &self.triad3,
            Harmony::Tetrad => &self.tetrad,
            Harmony::Tetrad2 => &self.tetrad2,
            Harmony::Tetrad3 => &self.tetrad3,
            Harmony::Compound => &self.compound,
            Harmony::Compound2 => &self.compound2,
            Harmony::HighContrast => &self.high_contrast,
            Harmony::HighContrast2 => &self.high_contrast2,
            Harmony::HighContrast3 => &self.high_contrast3,
            Harmony::Pentagram => &self.pentagram,
        }
    }

    /// The name of `plain`.
    pub fn plain_name(&self, plain: PlainColor) -> &Label {
        match plain {
            PlainColor::None => &self.none,
            PlainColor::Black => &self.black,
            PlainColor::White => &self.white,
        }
    }
}

/// What a [`HarmonyWheel`] reports.
#[derive(Debug)]
#[non_exhaustive]
#[must_use = "the host applies the edits"]
pub struct HarmonyWheelOutput {
    /// The wheel's response.
    pub response: Response,
    /// The colour whose marker was pressed; it becomes the selected one.
    pub pressed: Option<usize>,
    /// A primary click on the wheel (no drag): the marker it grabbed and the point under the release.
    pub clicked: Option<DiscHit>,
    /// A secondary click inside the wheel: the marker in grab reach, else the marker whose spoke is near, with the
    /// point.
    pub context: Option<DiscHit>,
    /// The edits of the colours this pass, each with the colour's index: a marker dragged (new hue and saturation) or,
    /// for the selected colour, the Brightness slider (new brightness); the value is `[h degrees, s, b]` with `None`
    /// where the edit kept the value. The host applies each value with [`move_on_wheel`](crate::harmony::move_on_wheel),
    /// linked while a rule is chosen. A pass reports the marker's edit and the slider's, in that order, when both
    /// happened. An edit with no value (a cancel) is for the selected colour.
    pub edits: Vec<(usize, EditEvent<[Option<f32>; 3]>)>,
}

impl Outcome for HarmonyWheelOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// A hue and saturation wheel at the selected colour's brightness (hue around, saturation outwards), a marker per
/// colour joined to the centre by a line (the selected one larger), and a Brightness slider for the selected colour
/// under it.
///
/// - Press a marker to select it; drag it to move that colour. The keys are the disc's.
/// - AccessKit: a group named by the label; each marker named by its hex.
#[must_use = "show the wheel with `show`"]
#[derive(Pattern)]
pub struct HarmonyWheel<'a> {
    label: Label,
    colors: &'a [Srgba],
    selected: Option<usize>,
    /// `None` until [`base`](Self::base) sets it: the selected colour is the base.
    base: Option<Option<usize>>,
    look: DiscLook,
    radius: DiscRadius,
    stored: Option<&'a dyn Fn(usize, Srgba) -> Srgba>,
}

impl<'a> HarmonyWheel<'a> {
    /// A wheel named `label` over `colors`.
    pub fn new(label: impl Into<Label>, colors: &'a [Srgba]) -> Self {
        HarmonyWheel { label: label.into(), colors, selected: None, base: None, look: DiscLook::Smooth, radius: DiscRadius::Saturation, stored: None }
    }

    /// Marks the colour at this index as selected; none by default.
    pub fn selected_marker(mut self, selected: Option<usize>) -> Self {
        self.selected = selected;
        self
    }

    /// The colour drawn large, the set's base (`None`: none); the selected colour by default, as the Color Guide shows
    /// it. The selected colour, when it is not the base, gets the selection ring.
    pub fn base(mut self, base: Option<usize>) -> Self {
        self.base = Some(base);
        self
    }

    /// How the wheel draws its colours; smooth by default.
    pub fn look(mut self, look: DiscLook) -> Self {
        self.look = look;
        self
    }

    /// The channel the wheel's radius shows; its slider shows the other. Saturation by default.
    pub fn radius(mut self, radius: DiscRadius) -> Self {
        self.radius = radius;
        self
    }

    /// How the host stores colour `index`: `color` written in its own model and read back, so a drag survives that
    /// round trip ([`ColorDisc::stored_as`]).
    pub fn stored_as(mut self, stored: &'a dyn Fn(usize, Srgba) -> Srgba) -> Self {
        self.stored = Some(stored);
        self
    }

    /// Shows the wheel and the Brightness row.
    pub fn show(self, ui: &mut Ui) -> HarmonyWheelOutput {
        let HarmonyWheel { label, colors, selected, base, look, radius, stored } = self;
        let words = Env::of(ui).words::<HarmonyWords>();
        let selected = selected.filter(|&i| i < colors.len());
        let base = base.unwrap_or(selected).filter(|&i| i < colors.len());
        let hsb = selected.map(|i| colors[i].to_hsb());
        // The disc shows one channel outwards; the selected colour's other channel is the disc's level and the slider's value.
        let (level, slider_name) = match radius {
            DiscRadius::Saturation => (hsb.map_or(1.0, |c| c.b), words.brightness.clone()),
            DiscRadius::Brightness => (hsb.map_or(1.0, |c| c.s), words.saturation.clone()),
        };
        let names: Vec<Label> = colors.iter().map(|c| Label::from(c.to_hex())).collect();
        let (mut pressed, mut clicked, mut context) = (None, None, None);
        let mut edits = Vec::new();
        let shown = Stack::new().show(ui, |ui, _| {
            edits.clear();
            let mut disc = ColorDisc::new(label.clone(), colors, Bind::kept());
            if let Some(base) = base {
                disc = disc.base(base);
            }
            if let Some(selected) = selected {
                disc = disc.chosen(selected);
            }
            if let Some(stored) = stored {
                disc = disc.stored_as(stored);
            }
            let disc = disc.look(look).radius(radius).level(level).names(names.clone()).show(ui);
            (pressed, clicked, context) = (disc.pressed, disc.clicked, disc.context);
            let grabbed = disc.grabbed;
            for event in disc.edit.events {
                let marker = event.value().map(|m| m.marker).or(grabbed).or(selected);
                if let Some(marker) = marker {
                    edits.push((
                        marker,
                        event.map(|m| match radius {
                            DiscRadius::Saturation => [Some(m.hue), Some(m.radial), None],
                            DiscRadius::Brightness => [Some(m.hue), None, Some(m.radial)],
                        }),
                    ));
                }
            }
            let track = hsb
                .map(|c| match radius {
                    DiscRadius::Saturation => vec![Srgba::from_hsb(Hsb { b: 0.0, ..c }), Srgba::from_hsb(Hsb { b: 1.0, ..c })],
                    DiscRadius::Brightness => vec![Srgba::from_hsb(Hsb { s: 0.0, ..c }), Srgba::from_hsb(Hsb { s: 1.0, ..c })],
                })
                .unwrap_or_default();
            let value = (f64::from(level) * 100.0).round();
            let rule = ChannelRule::ALPHA;
            Stack::new().enabled(selected.is_some()).show(ui, |ui, _| {
                let row = ChannelRow::new(slider_name.clone(), Bind::given(value), rule.clone()).track(track.clone()).show(ui);
                if let (Some(i), Some(row)) = (selected, row) {
                    for event in row.events {
                        edits.push((
                            i,
                            event.map(|v| {
                                let level = Some((v / 100.0) as f32);
                                match radius {
                                    DiscRadius::Saturation => [None, None, level],
                                    DiscRadius::Brightness => [None, level, None],
                                }
                            }),
                        ));
                    }
                }
            });
        });
        HarmonyWheelOutput { response: shown.output, pressed, clicked, context, edits }
    }
}

/// The Color Guide panel's settings, kept across runs.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default, rename_all = "camelCase")]
#[non_exhaustive]
pub struct HarmonyPanelState {
    /// The chosen harmony rule.
    pub rule: Harmony,
    /// The variation grid's options.
    pub options: GuideOptions,
    /// Shows the None, Black and White swatches at the end of the rule's row or under it in a narrow panel.
    /// Applies to panels with [`HarmonyPanel::plain_colors`]. On by default.
    pub plain_colors: bool,
}

impl Default for HarmonyPanelState {
    fn default() -> Self {
        HarmonyPanelState { rule: Harmony::default(), options: GuideOptions::default(), plain_colors: true }
    }
}

/// A fixed swatch in the Color Guide.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum PlainColor {
    /// No color.
    None,
    /// Black.
    Black,
    /// White.
    White,
}

impl PlainColor {
    /// The swatches in the order they show.
    const ALL: [PlainColor; 3] = [PlainColor::None, PlainColor::Black, PlainColor::White];

    /// The color in RGB, `None` for no color. A host whose document has another color model applies its own black and
    /// white.
    pub fn color(self) -> Option<Srgba> {
        match self {
            PlainColor::None => None,
            PlainColor::Black => Some(Srgba::rgb(0.0, 0.0, 0.0)),
            PlainColor::White => Some(Srgba::rgb(1.0, 1.0, 1.0)),
        }
    }
}

/// A Color Guide panel menu entry the app carries out.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum HarmonyMenuAction {
    /// Save Colors as Swatches: the selected cells' colours, in grid order.
    SaveAsSwatches(Vec<Srgba>),
    /// Color Guide Options…: the app opens its options dialog (steps 1 to 20 and the Less to More amount of
    /// [`GuideOptions`]).
    Options,
}

/// Where a Color Guide cell lies.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum GuideCellAt {
    /// The harmony strip's cell at this index.
    Strip(usize),
    /// The variation grid's cell at this row and column.
    #[non_exhaustive]
    Grid {
        /// The grid row.
        row: usize,
        /// The grid column.
        column: usize,
    },
}

/// A Color Guide cell: where it lies and the colour it shows.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct GuideCell {
    /// Where the cell lies.
    pub at: GuideCellAt,
    /// The colour the cell shows: the host's, when it gave one.
    pub color: Srgba,
}

/// The cells of the variation grid chosen for Save Colors as Swatches. The host owns it and hands it to the panel and
/// to the panel menu; the cells belong to the guide they were picked from.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HarmonyPicked {
    selection: Selection<usize>,
    guide: u64,
    cells: Vec<GuideCell>,
}

impl HarmonyPicked {
    /// The chosen cells, in grid order.
    pub fn cells(&self) -> &[GuideCell] {
        &self.cells
    }
}

/// What a [`HarmonyPanel`] reports.
#[derive(Debug)]
#[non_exhaustive]
#[must_use = "the host applies the chosen colour"]
pub struct HarmonyPanelOutput {
    /// The panel's response.
    pub response: Response,
    /// A cell of the strip or the grid was clicked, with the colour the host gave it: the app applies it to the
    /// selection or the current colour. One output per click.
    pub chosen: Option<GuideCell>,
    /// The cell whose context menu is requested or open, and the table response to attach it to.
    pub context: Option<(GuideCell, Response)>,
    /// The base swatch was clicked: the app sets the base to its current colour.
    pub set_base: bool,
    /// The None, Black or White swatch was clicked: the app applies it as it applies [`chosen`](Self::chosen). The
    /// base, the rule and the picked cells stay.
    pub plain: Option<PlainColor>,
}

impl Outcome for HarmonyPanelOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// Gives a swatch table the host's drag payload for the cells it shows.
trait CellDrag: Send + Sync {
    /// `table` dragging the payload of the cell it grabbed, `cells` indexed as the table's items.
    fn attach<'t>(&self, table: SwatchTable<'t>, cells: Arc<[GuideCell]>) -> SwatchTable<'t>;
}

/// The host's map from a cell to its payload.
type CellMap<P> = dyn Fn(&GuideCell) -> Option<P> + Send + Sync;

/// The host's payload map for cells, with the payload type it erases.
struct CellPayload<P>(Arc<CellMap<P>>, PhantomData<fn() -> P>);

impl<P: Send + Sync + 'static> CellDrag for CellPayload<P> {
    fn attach<'t>(&self, table: SwatchTable<'t>, cells: Arc<[GuideCell]>) -> SwatchTable<'t> {
        let map = Arc::clone(&self.0);
        table.drag_payload(move |drag| cells.get(drag.grabbed).and_then(|cell| map(cell)))
    }
}

/// `table` with the host's drag payload, when it gave one.
fn dragging<'t>(table: SwatchTable<'t>, payload: Option<&Arc<dyn CellDrag>>, cells: &[GuideCell]) -> SwatchTable<'t> {
    match payload {
        Some(payload) => payload.attach(table, Arc::from(cells)),
        None => table,
    }
}

/// The table items of `cells`: the colour each shows, named by its hex.
fn entries(cells: &[GuideCell]) -> Vec<(Label, Srgba)> {
    cells.iter().map(|cell| (Label::from(cell.color.to_hex()), cell.color)).collect()
}

/// Where flat index `index` of the variation grid, `columns` wide, lies.
fn grid_at(index: usize, columns: usize) -> GuideCellAt {
    GuideCellAt::Grid { row: index / columns, column: index % columns }
}

/// What the guide is made from.
#[derive(Clone, PartialEq)]
struct GuideKey {
    base: Srgba,
    rule: Harmony,
    options: GuideOptions,
    limit: Option<Vec<Srgba>>,
}

impl GuideKey {
    fn stamp(&self) -> u64 {
        let mut hasher = DefaultHasher::new();
        format!("{:?}", (self.base, self.rule, self.options, &self.limit)).hash(&mut hasher);
        hasher.finish()
    }
}

/// The guide kept until what it is made from changes: snapping every cell to a library is slow to redo each pass.
#[derive(Clone, Default)]
struct GuideCache(Option<(GuideKey, Guide)>);

impl GuideCache {
    fn of(&mut self, key: &GuideKey) -> Guide {
        if let Some((kept, guide)) = &self.0
            && kept == key
        {
            return guide.clone();
        }
        let guide = Guide::new(key.base, key.rule, &key.options);
        let guide = match &key.limit {
            Some(palette) => guide.limited(palette),
            None => guide,
        };
        self.0 = Some((key.clone(), guide.clone()));
        guide
    }
}

/// `table` drawing `cells` in the host's colors, when it gave them.
fn drawing<'t>(table: SwatchTable<'t>, drawn: Option<&'t CellColorFn<'_>>, cells: &'t [GuideCell]) -> SwatchTable<'t> {
    match drawn {
        Some(drawn) => table.drawn(move |&at| cells.get(at).map(drawn)),
        None => table,
    }
}

/// The host's colour of a guide cell (`HarmonyPanel::cell_color`, `HarmonyPanel::cell_drawn`).
type CellColorFn<'a> = Box<dyn Fn(&GuideCell) -> Srgba + 'a>;

/// The color the host draws a plain swatch in, `None` for its own (`HarmonyPanel::plain_drawn`).
type PlainColorFn<'a> = Box<dyn Fn(PlainColor) -> Option<Srgba> + 'a>;

/// Gives a plain swatch the host's drag payload (`HarmonyPanel::plain_payload`).
type PlainDragFn<'a> = Box<dyn Fn(Swatch, PlainColor) -> Swatch + 'a>;

/// Color Guide: the base swatch (a click sets the base to the current color) and the rule `Select`, with optional
/// None, Black and White swatches at the end of the rule's row or under it ([`plain_colors`](Self::plain_colors));
/// the harmony strip (one cell per color, tooltip the hex); the variation grid, one row per harmony color from shades
/// to tints (or cool to warm, muted to vivid), the harmony color itself in the marked center column; the grid's end
/// labels. The strip's and the grid's cells share the panel's width. A click on any cell chooses its color. Shift or
/// Cmd selects several for Save Colors as Swatches.
#[must_use = "show the panel with `show`"]
#[derive(Pattern)]
pub struct HarmonyPanel<'a> {
    state: Bind<'a, HarmonyPanelState>,
    picked: Bind<'a, HarmonyPicked>,
    base: Srgba,
    base_drawn: Option<Srgba>,
    limit: Option<&'a [Srgba]>,
    cell_color: Option<CellColorFn<'a>>,
    cell_drawn: Option<CellColorFn<'a>>,
    cell_menu: bool,
    payload: Option<Arc<dyn CellDrag>>,
    plain_colors: bool,
    plain_drawn: Option<PlainColorFn<'a>>,
    plain_payload: Option<PlainDragFn<'a>>,
}

impl<'a> HarmonyPanel<'a> {
    /// The guide for `base`.
    pub fn new(state: Bind<'a, HarmonyPanelState>, picked: Bind<'a, HarmonyPicked>, base: Srgba) -> Self {
        HarmonyPanel {
            state,
            picked,
            base,
            base_drawn: None,
            limit: None,
            cell_color: None,
            cell_drawn: None,
            cell_menu: false,
            payload: None,
            plain_colors: false,
            plain_drawn: None,
            plain_payload: None,
        }
    }

    /// Adds the None, Black and White swatches at the end of the rule's row or under it in a narrow panel. The host
    /// applies [`HarmonyPanelOutput::plain`]. The swatches show while
    /// [`HarmonyPanelState::plain_colors`] is on, which [`HarmonyCommand::PlainColors`] turns on and off
    /// ([`HarmonyMenu::rows_with_plain_colors`], [`HarmonyMenu::states_with_plain_colors`]). A library limit does not
    /// change them.
    pub fn plain_colors(mut self) -> Self {
        self.plain_colors = true;
        self
    }

    /// The color the Black and White swatches draw in place of their own, `None` for their own, as
    /// [`cell_drawn`](Self::cell_drawn) does for the cells. The None swatch is not asked for one.
    pub fn plain_drawn(mut self, drawn: impl Fn(PlainColor) -> Option<Srgba> + 'a) -> Self {
        self.plain_drawn = Some(Box::new(drawn));
        self
    }

    /// The payload each of the None, Black and White swatches drags, `None` for no drag.
    pub fn plain_payload<P: Clone + Send + Sync + 'static>(mut self, map: impl Fn(PlainColor) -> Option<P> + 'a) -> Self {
        self.plain_payload = Some(Box::new(move |swatch, plain| swatch.drag(map(plain))));
        self
    }

    /// The color the base swatch draws in place of the base. Display only: the guide is made from the base.
    pub fn base_drawn(mut self, color: Srgba) -> Self {
        self.base_drawn = Some(color);
        self
    }

    /// The color each cell draws in place of its own, for a host that previews how a color comes out (its nearest
    /// printable one). Display only: the cell `drawn` is asked for, the chosen and picked cells, the drag payload and
    /// the names have the color of the guide or of [`cell_color`](Self::cell_color).
    pub fn cell_drawn(mut self, drawn: impl Fn(&GuideCell) -> Srgba + 'a) -> Self {
        self.cell_drawn = Some(Box::new(drawn));
        self
    }

    /// The colour the host shows in each cell (spot tints), drawn instead of the guide's.
    pub fn cell_color(mut self, color: impl Fn(&GuideCell) -> Srgba + 'a) -> Self {
        self.cell_color = Some(Box::new(color));
        self
    }

    /// The payload a cell drags, through the swatch table's `drag_payload`.
    pub fn drag_payload<P: Send + Sync + 'static>(mut self, map: impl Fn(&GuideCell) -> Option<P> + Send + Sync + 'static) -> Self {
        self.payload = Some(Arc::new(CellPayload(Arc::new(map), PhantomData)));
        self
    }

    /// Report cell context menus for the host, keeping the current selection on secondary click.
    pub fn cell_menu(mut self) -> Self {
        self.cell_menu = true;
        self
    }

    /// Limit to Library: every colour snaps to the nearest of `palette`.
    pub fn limit(mut self, palette: &'a [Srgba]) -> Self {
        self.limit = Some(palette);
        self
    }

    /// Shows the panel.
    pub fn show(self, ui: &mut Ui) -> HarmonyPanelOutput {
        let HarmonyPanel {
            state,
            picked,
            base,
            base_drawn,
            limit,
            cell_color,
            cell_drawn,
            cell_menu,
            payload,
            plain_colors,
            plain_drawn,
            plain_payload,
        } = self;
        let words = Env::of(ui).words::<HarmonyWords>();
        let mut held_state = Held::new(state);
        let mut held_picked = Held::new(picked);
        let (mut chosen, mut set_base, mut plain) = (None, false, None);
        let mut context = None;
        let mut shown = Stack::new().show(ui, |ui, cx| {
            let before = held_state.read(cx)?;
            let before_picked = held_picked.read(cx).unwrap_or_default();
            let key = GuideKey { base, rule: before.rule, options: before.options, limit: limit.map(<[Srgba]>::to_vec) };
            let stamp = key.stamp();
            let guide = cx.memory::<GuideCache>().of(&key);
            let mut now = before;

            let rules: Vec<Entry<Harmony>> = Harmony::ALL.iter().map(|rule| Entry::new(*rule, words.rule_name(*rule).clone())).collect();
            // IDs from the panel keep keyboard focus on the controls when they move between rows.
            let scope = ui.scope_id();
            let mut rule_select = |ui: &mut Ui, one_line| {
                let select = Select::new(words.rule.clone(), Bind::given(before.rule), &rules).id(sub(scope, "rule"));
                let select = if one_line { select.sizing(Sizing::FillWidth) } else { select };
                if let Some(rule) = select.show(ui).events.committed().copied() {
                    now.rule = rule;
                }
            };
            let mut plain_swatches = |ui: &mut Ui| {
                for each in PlainColor::ALL {
                    let name = words.plain_name(each);
                    let mut swatch = Swatch::optional(name.clone(), Mixed::Same(each.color())).tooltip(name.clone()).id(sub(scope, ("plain", each)));
                    if each != PlainColor::None
                        && let Some(color) = plain_drawn.as_ref().and_then(|drawn| drawn(each))
                    {
                        swatch = swatch.drawn(color);
                    }
                    if let Some(payload) = &plain_payload {
                        swatch = payload(swatch, each);
                    }
                    if swatch.show(ui).clicked {
                        plain = Some(each);
                    }
                }
            };
            let shows_plain = plain_colors && before.plain_colors;
            // The rule fills the room the swatches leave. When there is too little room for a short field, the
            // plain swatches go below the rule and wrap as needed.
            let one_line = shows_plain && {
                let well = Swatch::new(words.set_base.clone(), base).with_changes(ui).measure_in(ui, Proposal::Ideal).x;
                let wells = (1 + PlainColor::ALL.len()) as f32 * (well + Gap::Row.points(ui));
                ui.available_width() >= wells + Env::of(ui).tokens.size.length.short
            };
            let row = if one_line { Row::new().fill_width() } else { Row::new() };
            row.show(ui, |ui, _| {
                let swatch = Swatch::new(words.set_base.clone(), base).drawn(base_drawn.unwrap_or(base));
                set_base |= swatch.tooltip(words.set_base.clone()).show(ui).clicked;
                rule_select(ui, one_line);
                if one_line {
                    plain_swatches(ui);
                }
            });
            if shows_plain && !one_line {
                Row::new().wrap(true).show(ui, |ui, _| plain_swatches(ui));
            }

            // The cell as the host colours it: its colour in place of the guide's.
            let colored = |at: GuideCellAt, color: Srgba| {
                let cell = GuideCell { at, color };
                cell_color.as_ref().map_or(cell, |color_of| GuideCell { color: color_of(&cell), ..cell })
            };
            let strip_cells: Vec<GuideCell> = guide.colors.iter().enumerate().map(|(i, c)| colored(GuideCellAt::Strip(i), *c)).collect();
            let strip = entries(&strip_cells);
            let mut strip_selection = Selection::default();
            let table = SwatchTable::new(words.harmony.clone(), &strip)
                .per_row(strip.len().max(1))
                .span(true)
                .primary_picks(cell_menu)
                .selection(Bind::bound(&mut strip_selection));
            let table = drawing(table, cell_drawn.as_ref(), &strip_cells);
            let out = dragging(table, payload.as_ref(), &strip_cells).show_all(ui);
            if let Some(i) = out.selected {
                chosen = strip_cells.get(i).copied();
            }

            context = out.context.filter(|_| cell_menu).and_then(|i| strip_cells.get(i).map(|cell| (*cell, out.response)));

            let columns = guide.grid.first().map_or(1, Vec::len).max(1);
            let centre = guide.centre();
            let grid_cells: Vec<GuideCell> = guide.grid.iter().flatten().enumerate().map(|(i, c)| colored(grid_at(i, columns), *c)).collect();
            let flat = entries(&grid_cells);
            let mut selection = if before_picked.guide == stamp { before_picked.selection.clone() } else { Selection::default() };
            let table = SwatchTable::new(words.variations.clone(), &flat)
                .multiple(true)
                .primary_picks(cell_menu)
                .per_row(columns)
                .span(true)
                .spacing(SwatchSpacing::Spaced)
                .marks(move |&at| CellMarks::default().edge(at % columns == centre))
                .selection(Bind::bound(&mut selection));
            let table = drawing(table, cell_drawn.as_ref(), &grid_cells);
            let SwatchTableOutput { selected, chosen: clicked, context: grid_context, response, .. } =
                dragging(table, payload.as_ref(), &grid_cells).show_all(ui);
            if let Some(cell) = grid_context.filter(|_| cell_menu).and_then(|i| grid_cells.get(i)) {
                context = Some((*cell, response));
            }
            if let Some(i) = selected
                && clicked.len() == 1
            {
                chosen = grid_cells.get(i).copied();
            }
            let mut indexes = selection.items.clone();
            indexes.sort_unstable();
            indexes.dedup();
            let cells: Vec<GuideCell> = indexes.iter().filter_map(|&i| grid_cells.get(i).copied()).collect();
            let after_picked = HarmonyPicked { selection, guide: stamp, cells };

            let (left, right) = match before.options.variation {
                Variation::TintsShades => (&words.shades, &words.tints),
                Variation::WarmCool => (&words.cool, &words.warm),
                Variation::VividMuted => (&words.muted, &words.vivid),
            };
            Row::new().fill_width().align(RowAlign::SpaceBetween).show(ui, |ui, _| {
                Text::new(left.clone()).show(ui);
                Text::new(right.clone()).show(ui);
            });

            Some((before, now, before_picked, after_picked))
        });
        // Once per pass, after the real run: the edited rule and the picked cells are stored.
        shown.settle(|cx, edited| {
            let Some((before, now, before_picked, after_picked)) = edited.take() else { return };
            if after_picked != before_picked {
                held_picked.write(cx, &before_picked, after_picked, words.variations.as_str());
            }
            if now != before {
                held_state.write(cx, &before, now, words.rule.as_str());
            }
        });
        HarmonyPanelOutput { response: shown.output, chosen, context, set_base, plain }
    }
}

/// The Color Guide panel menu's commands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, CommandSet)]
#[command(prefix = "colorGuide")]
#[non_exhaustive]
pub enum HarmonyCommand {
    /// Show the variation grid from shades to tints.
    #[command(label = "Show Tints/Shades", kind = "radio", group = "colorGuide.variation")]
    TintsShades,
    /// Show the variation grid from cool to warm.
    #[command(label = "Show Warm/Cool", kind = "radio", group = "colorGuide.variation")]
    WarmCool,
    /// Show the variation grid from muted to vivid.
    #[command(label = "Show Vivid/Muted", kind = "radio", group = "colorGuide.variation")]
    VividMuted,
    /// Show or hide the None, Black and White swatches.
    #[command(label = "Show None, Black and White", kind = "toggle")]
    PlainColors,
    /// Save the chosen cells' colours as swatches.
    #[command(label = "Save Colors as Swatches")]
    SaveAsSwatches,
    /// Open the Color Guide options.
    #[command(label = "Color Guide Options…")]
    Options,
}

/// The Color Guide panel menu: the rows for the dock's panel menu, the states the host publishes, and the carrying out
/// of a fired command.
pub struct HarmonyMenu;

impl HarmonyMenu {
    /// The rows: Show Tints/Shades, Show Warm/Cool, Show Vivid/Muted, a separator, Save Colors as Swatches and Color
    /// Guide Options….
    pub fn rows() -> Vec<PanelRow> {
        Self::rows_of(false)
    }

    /// [`rows`](Self::rows) with Show None, Black and White between separators after the variations, for a panel with
    /// [`HarmonyPanel::plain_colors`].
    pub fn rows_with_plain_colors() -> Vec<PanelRow> {
        Self::rows_of(true)
    }

    fn rows_of(plain_colors: bool) -> Vec<PanelRow> {
        let row = |command: HarmonyCommand| PanelRow::Command(CommandRef::from(command));
        let mut rows = vec![row(HarmonyCommand::TintsShades), row(HarmonyCommand::WarmCool), row(HarmonyCommand::VividMuted), PanelRow::Separator];
        if plain_colors {
            rows.extend([row(HarmonyCommand::PlainColors), PanelRow::Separator]);
        }
        rows.extend([row(HarmonyCommand::SaveAsSwatches), row(HarmonyCommand::Options)]);
        rows
    }

    /// Publishes the menu command states for a panel with [`HarmonyPanel::plain_colors`].
    /// Enables Show None, Black and White and checks it when the swatches are visible.
    pub fn states_with_plain_colors(state: &HarmonyPanelState, picked: &HarmonyPicked) -> Vec<(HarmonyCommand, CommandState)> {
        Self::states_of(state, picked, CommandState::new().checked(state.plain_colors))
    }

    /// Publishes the menu command states with Show None, Black and White disabled.
    /// The current variation is checked. Save Colors as Swatches is enabled when cells are selected.
    pub fn states(state: &HarmonyPanelState, picked: &HarmonyPicked) -> Vec<(HarmonyCommand, CommandState)> {
        Self::states_of(state, picked, CommandState::new().enabled(false))
    }

    fn states_of(state: &HarmonyPanelState, picked: &HarmonyPicked, plain_colors: CommandState) -> Vec<(HarmonyCommand, CommandState)> {
        let variation = |command, mine| (command, CommandState::new().checked(state.options.variation == mine));
        vec![
            variation(HarmonyCommand::TintsShades, Variation::TintsShades),
            variation(HarmonyCommand::WarmCool, Variation::WarmCool),
            variation(HarmonyCommand::VividMuted, Variation::VividMuted),
            (HarmonyCommand::SaveAsSwatches, CommandState::new().enabled(!picked.cells().is_empty())),
            (HarmonyCommand::Options, CommandState::new()),
            (HarmonyCommand::PlainColors, plain_colors),
        ]
    }

    /// Carries out `command`: a variation is set, and Show None, Black and White is flipped, in `state`; the others
    /// come back for the app.
    pub fn run_command(state: &mut HarmonyPanelState, picked: &HarmonyPicked, command: HarmonyCommand) -> Option<HarmonyMenuAction> {
        match command {
            HarmonyCommand::TintsShades => state.options.variation = Variation::TintsShades,
            HarmonyCommand::WarmCool => state.options.variation = Variation::WarmCool,
            HarmonyCommand::VividMuted => state.options.variation = Variation::VividMuted,
            HarmonyCommand::PlainColors => state.plain_colors = !state.plain_colors,
            HarmonyCommand::SaveAsSwatches => {
                return (!picked.cells().is_empty())
                    .then(|| HarmonyMenuAction::SaveAsSwatches(picked.cells().iter().map(|cell| cell.color).collect()));
            }
            HarmonyCommand::Options => return Some(HarmonyMenuAction::Options),
        }
        None
    }
}
