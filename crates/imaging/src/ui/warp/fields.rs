//! [`WarpFields`]: the Warp group of a transform's options bar: Split tools, Grid menu, warp style,
//! orientation and Bend, H and V.

use craft_behavior::{EditEvent, IconId};
use craft_ui::buttons::ToggleButton;
use craft_ui::contract::{Bind, Entry, FieldLayout, Gap, LabelKind, Props as _, Show as _, ShowContainer as _, SideLabel, Sizing};
use craft_ui::display::Divider;
use craft_ui::form::Field;
use craft_ui::layout_components::Row;
use craft_ui::pickers::Select;
use craft_ui::runtime::env::{Env, Label, UnitKind};
use craft_ui::text::NumberField;
use egui::Ui;

use super::model::{WarpMesh, WarpSplit};

craft_ui::words! {
    /// The words of [`WarpFields`] (PhotoCraft's Warp options bar).
    pub struct WarpFieldsWords {
        split: "warpFields.split" = "Split";
        split_crosswise: "warpFields.splitCrosswise" = "Split Warp Crosswise";
        split_vertically: "warpFields.splitVertically" = "Split Warp Vertically";
        split_horizontally: "warpFields.splitHorizontally" = "Split Warp Horizontally";
        grid: "warpFields.grid" = "Grid";
        custom: "warpFields.custom" = "Custom…";
        default_grid: "warpFields.defaultGrid" = "Default";
        three: "warpFields.three" = "3 x 3";
        four: "warpFields.four" = "4 x 4";
        five: "warpFields.five" = "5 x 5";
        warp: "warpFields.warp" = "Warp";
        orientation: "warpFields.orientation" = "Change warp orientation";
        bend: "warpFields.bend" = "Bend";
        horizontal: "warpFields.horizontal" = "Horizontal distortion";
        vertical: "warpFields.vertical" = "Vertical distortion";
        /// The caption shown beside the Horizontal distortion field.
        horizontal_caption: "warpFields.horizontalCaption" = "H";
        /// The caption shown beside the Vertical distortion field.
        vertical_caption: "warpFields.verticalCaption" = "V";
    }
}

/// How far a knot may lie from an even one and still read as even (PhotoCraft `warp_grid_id`).
const EVEN_KNOT: f64 = 1e-4;

/// The range of Bend, H and V in percent.
const DISTORTION_RANGE: std::ops::RangeInclusive<f64> = -100.0..=100.0;

/// One warp style of the style select, as the app lists them (Photoshop's 15 styles, None and
/// Custom; the styles are the app's warp model).
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct WarpStyleEntry {
    /// The app's id ("arc", "custom").
    pub key: String,
    /// The translated name ("Arc").
    pub label: String,
    /// A preset style: the orientation and Bend, H and V act on it.
    pub preset: bool,
    /// The style is offered over a type layer (false for None and Cylinder).
    pub over_type: bool,
    /// Over a type layer the style is listed greyed: shown, never picked (Custom).
    pub greyed_over_type: bool,
    /// Split and Grid act on the style (false for Cylinder).
    pub splits: bool,
    /// The icon before the name, in the list and on the closed field.
    pub icon: Option<craft_ui::primitives::IconSpec<'static>>,
    /// The style starts a group: a separator stands before the group's first style that is offered, never at the top
    /// of the list and never twice.
    pub starts_group: bool,
}

impl WarpStyleEntry {
    /// A style `key` shown as `label`, not a preset, offered over a type layer and enabling Split and Grid, with no
    /// icon and no separator before it.
    pub fn new(key: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            key: key.into(),
            label: label.into(),
            preset: false,
            over_type: true,
            greyed_over_type: false,
            splits: true,
            icon: None,
            starts_group: false,
        }
    }

    /// Whether the style is offered over a type layer.
    #[must_use]
    pub fn over_type(mut self, on: bool) -> Self {
        self.over_type = on;
        self
    }

    /// Whether the style is listed greyed over a type layer (when [`over_type`](Self::over_type)).
    #[must_use]
    pub fn greyed_over_type(mut self, on: bool) -> Self {
        self.greyed_over_type = on;
        self
    }

    /// Whether the style enables Split and Grid.
    #[must_use]
    pub fn splits(mut self, on: bool) -> Self {
        self.splits = on;
        self
    }

    /// Whether the orientation and Bend, H and V act on the style.
    #[must_use]
    pub fn preset(mut self, preset: bool) -> Self {
        self.preset = preset;
        self
    }

    /// The icon before the name; `None` shows the name alone.
    #[must_use]
    pub fn icon(mut self, icon: impl Into<Option<craft_ui::primitives::IconSpec<'static>>>) -> Self {
        self.icon = icon.into();
        self
    }

    /// Whether the style starts a group of the list. The separator stands before the group's first style that is
    /// offered, never at the top of the list and never twice.
    #[must_use]
    pub fn starts_group(mut self, on: bool) -> Self {
        self.starts_group = on;
        self
    }
}

/// The Grid menu's reading of a mesh (PhotoCraft `warp_grid_id`): Default is one patch, the
/// numbered entries uniform n × n patches, anything else — split by hand or a grid with its own
/// column and row counts — Custom.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum WarpGridChoice {
    /// The menu's Custom… entry, and the reading of a mesh no listed size covers.
    Custom,
    /// One patch.
    #[default]
    Default,
    /// 3 × 3 even patches.
    Three,
    /// 4 × 4 even patches.
    Four,
    /// 5 × 5 even patches.
    Five,
}

impl WarpGridChoice {
    /// What `mesh` reads as: as many columns as rows with even knots (within 1e-4), 1, 3, 4 or 5
    /// of them; otherwise Custom.
    pub fn of(mesh: &WarpMesh) -> WarpGridChoice {
        // pc: crates/ui-egui/src/tools/transform_tool/options_bar.rs:480 (`warp_grid_id`).
        let columns = mesh.us.len().saturating_sub(1);
        let rows = mesh.vs.len().saturating_sub(1);
        let even = |knots: &[f64]| {
            let n = knots.len().saturating_sub(1);
            n > 0 && knots.iter().enumerate().all(|(i, v)| (v - i as f64 / n as f64).abs() < EVEN_KNOT)
        };
        if columns != rows || !even(&mesh.us) || !even(&mesh.vs) {
            return WarpGridChoice::Custom;
        }
        match columns {
            1 => WarpGridChoice::Default,
            3 => WarpGridChoice::Three,
            4 => WarpGridChoice::Four,
            5 => WarpGridChoice::Five,
            _ => WarpGridChoice::Custom,
        }
    }

    /// The patches per side a pick asks for: Default 1, Three 3, Four 4, Five 5, Custom none.
    pub fn size(self) -> Option<usize> {
        // pc: crates/ui-egui/src/tools/transform_tool/options_bar.rs:443.
        match self {
            WarpGridChoice::Custom => None,
            WarpGridChoice::Default => Some(1),
            WarpGridChoice::Three => Some(3),
            WarpGridChoice::Four => Some(4),
            WarpGridChoice::Five => Some(5),
        }
    }
}

/// What the group shows: the app's warp as the fields read it.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct WarpFieldValues {
    /// The current style's [`WarpStyleEntry::key`].
    pub style: String,
    /// Vertical orientation (the orientation button pressed).
    pub vertical: bool,
    /// Bend in percent, −100 to 100.
    pub bend: f64,
    /// Horizontal distortion in percent, −100 to 100.
    pub horizontal: f64,
    /// Vertical distortion in percent, −100 to 100.
    pub vertical_distortion: f64,
    /// The Grid menu's reading of the mesh.
    pub grid: WarpGridChoice,
}

impl WarpFieldValues {
    /// The values of a warp in style `style`, horizontal, with no bend or distortion and the default grid.
    pub fn new(style: impl Into<String>) -> Self {
        Self { style: style.into(), vertical: false, bend: 0.0, horizontal: 0.0, vertical_distortion: 0.0, grid: WarpGridChoice::Default }
    }
}

/// What the user changed in the group. The app applies it to its warp and reports the result to
/// the session (`TransformEdit::Warp`).
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum WarpFieldsEdit {
    /// A Split tool armed or disarmed; `None` disarms. View state, not a warp change.
    Split(Option<WarpSplit>),
    /// A size pick from the Grid menu: an even n × n mesh over the box.
    Grid(usize),
    /// Custom… picked: the app opens its Custom Grid Size dialog and builds the chosen columns and
    /// rows; the framework only asks for the dialog, the counts never pass through it. Every pick of
    /// Custom… asks, also while the Grid already reads Custom, as the Custom… rows of the form
    /// dialogs ask for the app's picker. A move that only highlights the row — a step over the closed
    /// field, a key move in the open list — is not a pick: Custom… is [not
    /// stepped](Entry::stepped), and a key move in the list only proposes.
    CustomGrid,
    /// A style pick, by [`WarpStyleEntry::key`]. PhotoCraft's rule for the app: Custom keeps the
    /// current surface as a one-patch mesh, None resets to the box, a preset keeps the bend when
    /// coming from a preset and takes 50 otherwise.
    Style(String),
    /// The orientation button.
    #[non_exhaustive]
    Orientation {
        /// The new orientation is vertical.
        vertical: bool,
    },
    /// The Bend field: a scrub or typing run, or a Set.
    Bend(EditEvent<f64>),
    /// The H field.
    Horizontal(EditEvent<f64>),
    /// The V field.
    Vertical(EditEvent<f64>),
}

impl WarpFieldsEdit {
    /// The orientation button's edit: the new orientation is `vertical`.
    pub fn orientation(vertical: bool) -> Self {
        Self::Orientation { vertical }
    }
}

/// What the group reported this pass.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct WarpFieldsOutput {
    /// The edits in the order they happened.
    pub edits: Vec<WarpFieldsEdit>,
}

/// The Warp group of a transform's options bar: the app shows it in the transform's Warp phase and
/// reads the edits from the output.
///
/// - In order: "Split" and three toggle buttons (Crosswise, Vertically, Horizontally; the armed
///   one pressed, a press on it disarms), a divider, "Grid" and a select (Custom…, a separator,
///   then Default, 3 x 3, 4 x 4, 5 x 5), a divider, "Warp" and the style select, the orientation
///   toggle (pressed when vertical), and Bend, H, V number fields (−100 to 100 %, to one decimal). Picking
///   Custom… reports [`CustomGrid`](WarpFieldsEdit::CustomGrid) so the app opens its Custom Grid
///   Size dialog.
/// - [`on_type`](Self::on_type): Split is not drawn, Grid draws disabled, the styles with no
///   [`over_type`](WarpStyleEntry::over_type) are not offered (PhotoCraft #3004) and the ones
///   [`greyed_over_type`](WarpStyleEntry::greyed_over_type) are listed disabled (PhotoCraft #12499). Split and
///   Grid are also disabled while the current style has no [`splits`](WarpStyleEntry::splits).
/// - The orientation and the three fields are always there and enabled only on a preset style.
/// - The group reports and never changes the warp.
#[must_use = "show the group with `show`"]
#[derive(craft_ui::contract::Pattern, craft_ui::contract::Props)]
pub struct WarpFields<'a> {
    styles: &'a [WarpStyleEntry],
    values: WarpFieldValues,
    /// The armed Split tool, shown pressed.
    #[prop]
    split: Option<WarpSplit>,
    /// The warp is on a type layer: no Split, Grid disabled, only the styles offered over a type layer.
    #[prop(flag)]
    on_type: bool,
}

impl<'a> WarpFields<'a> {
    /// The group for the app's `styles` showing `values`.
    pub fn new(styles: &'a [WarpStyleEntry], values: WarpFieldValues) -> Self {
        Self { styles, values, split: None, on_type: false }
    }

    /// Shows the group in the flow of `ui` and reports its edits.
    pub fn show(self, ui: &mut Ui) -> WarpFieldsOutput {
        let Self { styles, values, split, on_type } = self;
        let words = Env::of(ui).words::<WarpFieldsWords>();
        let caption = FieldLayout::Beside;
        let mut edits = Vec::new();
        // Split and Grid act on the current style only when it splits (not the Cylinder).
        let splits = !on_type && styles.iter().find(|entry| entry.key == values.style).is_none_or(|entry| entry.splits);
        // The groups hold the bar's members, spaced as the bar spaces them.
        Row::new().gap(Gap::Item).show(ui, |ui, _| {
            Row::new().gap(Gap::Item).enabled(splits).show(ui, |ui, _| {
                // Over type the Split tools are not shown at all; Grid stays, greyed.
                if !on_type {
                    split_tools(ui, &words, split, &mut edits);
                    Divider::vertical().show(ui);
                }
                Field::new(words.grid.clone()).layout(caption).sizing(Sizing::Content).show(ui, |ui, _| {
                    let entries = [
                        // Custom… is an action, not a size to step onto: it opens the app's dialog.
                        Entry::new(WarpGridChoice::Custom, words.custom.clone()).stepped(false),
                        Entry::separator(),
                        Entry::new(WarpGridChoice::Default, words.default_grid.clone()),
                        Entry::new(WarpGridChoice::Three, words.three.clone()),
                        Entry::new(WarpGridChoice::Four, words.four.clone()),
                        Entry::new(WarpGridChoice::Five, words.five.clone()),
                    ];
                    let pick = Select::new(words.grid.clone(), Bind::given(values.grid), &entries).sizing(Sizing::Content).show(ui);
                    if let Some(&picked) = pick.value()
                        && picked != values.grid
                        && let Some(size) = picked.size()
                    {
                        edits.push(WarpFieldsEdit::Grid(size));
                    }
                    // Every pick of Custom… asks, also while the readout already shows Custom, like the
                    // Custom… rows of the form dialogs ask for the app's picker. Only a committed pick
                    // counts: a key move that only highlights the row, or a step over the closed field,
                    // never commits Custom… — it is [not stepped](Entry::stepped).
                    if pick.events.committed() == Some(&WarpGridChoice::Custom) {
                        edits.push(WarpFieldsEdit::CustomGrid);
                    }
                });
            });
            Divider::vertical().show(ui);
            Field::new(words.warp.clone()).layout(caption).sizing(Sizing::Content).show(ui, |ui, _| {
                let entries = style_rows(styles, on_type);
                let pick = Select::new(words.warp.clone(), Bind::given(values.style.clone()), &entries)
                    .sizing(Sizing::Content)
                    .no_wheel_picking()
                    .lists_every_option()
                    .show(ui);
                if let Some(picked) = pick.value()
                    && *picked != values.style
                {
                    edits.push(WarpFieldsEdit::Style(picked.clone()));
                }
            });
            // The orientation and the fields are always there and act only on a preset style.
            let preset = styles.iter().any(|entry| entry.key == values.style && entry.preset);
            Row::new().gap(Gap::Item).enabled(preset).show(ui, |ui, _| {
                let button = ToggleButton::new(words.orientation.clone(), Bind::given(values.vertical))
                    .icon(IconId::new("swap_horizontal"))
                    .icon_only()
                    .show(ui);
                if button.value().is_some() {
                    edits.push(WarpFieldsEdit::orientation(!values.vertical));
                }
                type FieldEdit = fn(EditEvent<f64>) -> WarpFieldsEdit;
                let fields: [(&Label, Option<&Label>, f64, FieldEdit); 3] = [
                    (&words.bend, None, values.bend, WarpFieldsEdit::Bend),
                    (&words.horizontal, Some(&words.horizontal_caption), values.horizontal, WarpFieldsEdit::Horizontal),
                    (&words.vertical, Some(&words.vertical_caption), values.vertical_distortion, WarpFieldsEdit::Vertical),
                ];
                for (name, short, value, edit) in fields {
                    let mut field = Field::new(name.clone()).layout(caption).sizing(Sizing::Content);
                    if let Some(short) = short {
                        field = field.side(SideLabel::new().kind(LabelKind::Short(short.clone())));
                    }
                    field.show(ui, |ui, _| {
                        let field = NumberField::new(name.clone(), Bind::given(Some(value)))
                            .range(DISTORTION_RANGE)
                            .unit_kind(UnitKind::Percent)
                            .fixed_decimals(1)
                            .commit_decimals(1)
                            .show(ui);
                        for event in field.edit.events.iter().cloned() {
                            edits.push(edit(event.map(|typed| typed.unwrap_or(value))));
                        }
                    });
                }
            });
        });
        WarpFieldsOutput { edits }
    }
}

/// The rows of the style list: the styles offered, with a separator before each group that has a style above it.
fn style_rows(styles: &[WarpStyleEntry], on_type: bool) -> Vec<Entry<String>> {
    let mut rows = Vec::with_capacity(styles.len());
    // A group whose first style is not offered over type still starts at its next one.
    let mut new_group = false;
    for style in styles {
        new_group |= style.starts_group;
        if on_type && !style.over_type {
            continue;
        }
        if new_group && !rows.is_empty() {
            rows.push(Entry::separator());
        }
        new_group = false;
        let row = Entry::new(style.key.clone(), style.label.clone()).enabled(!(on_type && style.greyed_over_type));
        rows.push(match style.icon.clone() {
            Some(icon) => row.icon(icon),
            None => row,
        });
    }
    rows
}

/// "Split" and its three toggle buttons: the armed one pressed, a press on it disarms.
fn split_tools(ui: &mut Ui, words: &WarpFieldsWords, split: Option<WarpSplit>, edits: &mut Vec<WarpFieldsEdit>) {
    Field::new(words.split.clone()).layout(FieldLayout::Beside).sizing(Sizing::Content).show(ui, |ui, _| {
        Row::new().show(ui, |ui, _| {
            let tools = [
                (WarpSplit::Cross, "split_cross", &words.split_crosswise),
                (WarpSplit::Vertical, "split_vertical", &words.split_vertically),
                (WarpSplit::Horizontal, "split_horizontal", &words.split_horizontally),
            ];
            for (tool, icon, name) in tools {
                let armed = split == Some(tool);
                let button = ToggleButton::new(name.clone(), Bind::given(armed)).icon(IconId::new(icon)).icon_only().show(ui);
                if button.value().is_some() {
                    edits.push(WarpFieldsEdit::Split(if armed { None } else { Some(tool) }));
                }
            }
        });
    });
}
