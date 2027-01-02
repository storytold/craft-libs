//! [`ArtboardProperties`]: an artboard's section in the Properties panel.

use super::background::background_cells;
use super::bar::SIDE;
use super::{ArtboardBackground, ArtboardItem, ArtboardPreset, ArtboardWords, PreviewedPreset, preset_entries};
use craft_behavior::EditEvents;
use craft_behavior::kurbo::{Rect, Size};
use craft_ui::contract::{Bind, GlyphLabel, LabelKind, LabelScheme, NoValue, Outcome, Remember as _, Show as _, ShowContainer as _, SideLabel};
use craft_ui::form::{Field, FieldGroup};
use craft_ui::layout_components::Row;
use craft_ui::pickers::Select;
use craft_ui::runtime::env::{Env, Label, UnitKind};
use craft_ui::runtime::requests::ColorRequest;
use craft_ui::sections::Section;
use craft_ui::text::NumberField;
use egui::{Response, Ui};
use std::ops::RangeInclusive;

/// The range of X and Y, in pixels.
const OFFSET: RangeInclusive<f64> = -300_000.0..=300_000.0;

/// What [`ArtboardProperties::show`] reports.
#[derive(Debug)]
#[non_exhaustive]
pub struct ArtboardPropertiesOutput {
    /// The section's response.
    pub response: Response,
    /// The board's new rects, in order, from the preset, W, H, X or Y (a `Set`, or a caption scrub's gesture). A preset
    /// picked by keys or the wheel is a gesture: Escape or a blur is a `Cancel` whose `before` is the rect the pick
    /// began at.
    pub rect: EditEvents<Rect>,
    /// A background picked from the select (White, Black or Transparent).
    pub background: Option<ArtboardBackground>,
    /// Other… was chosen, or the swatch of the custom colour was clicked: the app opens its colour picker with this
    /// request (titled "Artboard Background Color") and sets `Custom(color)` from the answer.
    pub pick_color: Option<ColorRequest>,
    /// The index of the size preset picked from the Size select this pass. Only a committed pick is reported: a
    /// preset the keys or the wheel preview, which Escape may still cancel, is not.
    pub preset: Option<usize>,
}

impl Outcome for ArtboardPropertiesOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// The Artboard section: Size preset (Custom, then the app's presets, a separator before each preset that starts a
/// group), W and H (1 to 300,000 px), X and Y (±300,000 px, all four in pixels) and
/// Background (White, Black, Transparent, Other… with a swatch of the custom colour). Every field is a Tab stop in
/// reading order.
#[must_use = "show the section with `show`"]
#[derive(craft_ui::contract::Pattern)]
pub struct ArtboardProperties<'a> {
    board: &'a ArtboardItem,
    presets: &'a [ArtboardPreset],
    preset: Option<&'a str>,
}

impl<'a> ArtboardProperties<'a> {
    /// The section of `board`, with the app's `presets`.
    pub fn new(board: &'a ArtboardItem, presets: &'a [ArtboardPreset]) -> Self {
        ArtboardProperties { board, presets, preset: None }
    }

    /// The name of the board's stored preset. When that preset has the board's size, Size shows it; otherwise Size
    /// shows the first preset of that size, so two presets of one size stay apart.
    pub fn preset(mut self, name: Option<&'a str>) -> Self {
        self.preset = name;
        self
    }

    /// Shows the section.
    pub fn show(self, ui: &mut Ui) -> ArtboardPropertiesOutput {
        let words = Env::of(ui).words::<ArtboardWords>();
        let rect = self.board.rect.abs();
        let (width, height) = (rect.width(), rect.height());
        let background = self.board.background;
        let mut rect_events = EditEvents::new();
        let mut picked = None;
        let mut pick_color = None;
        let mut preset_picked = None;
        let presets = preset_entries(words.custom.clone(), self.presets);
        let section = Section::new(words.artboard.clone()).show(ui, |ui, _| {
            FieldGroup::new(words.artboard.clone()).labels(LabelScheme::Inspector).show(ui, |ui, _| {
                Field::new(words.size.clone()).show(ui, |ui, cx| {
                    let current = cx.memory::<PreviewedPreset>().shown(self.presets, Size::new(width, height), self.preset);
                    let pick = Select::new(words.size.clone(), Bind::given(current), &presets).show(ui);
                    // Only a committed pick names the board; a preview the user may still cancel does not. The pick's
                    // events reach `rect` whole: a cancel too, with the rect the pick began at.
                    let picked = cx.memory::<PreviewedPreset>().follow(&pick.events, self.presets, Size::new(width, height), self.preset);
                    preset_picked = picked.preset;
                    rect_events.extend(picked.size.map(|size| Rect::new(rect.x0, rect.y0, rect.x0 + size.width, rect.y0 + size.height)));
                });
                // A glyph-labelled number field, which keeps its value when it is left empty; the pairs share a row, as W and H
                // in the shape panel.
                let field = |ui: &mut Ui, glyph: &Label, name: &Label, value: f64, range: &RangeInclusive<f64>| {
                    let side = SideLabel::new().kind(LabelKind::Glyph(GlyphLabel::caption(glyph.clone()))).scrub(true);
                    Field::new(name.clone())
                        .side(side)
                        .show(ui, |ui, _| {
                            NumberField::new(name.clone(), Bind::given(Some(value)))
                                .range(range.clone())
                                .unit_kind(UnitKind::Pixels)
                                .show(ui)
                                .edit
                                .events
                                .filter_map_or_cancel(|number| number)
                        })
                        .inner
                        .unwrap_or_default()
                };
                // Each field edits the rect that the controls before it leave in the same pass.
                let left = |events: &EditEvents<Rect>| events.landed().copied().unwrap_or(rect);
                let resized = |at: Rect, size: (f64, f64)| Rect::new(at.x0, at.y0, at.x0 + size.0, at.y0 + size.1);
                let moved = |at: Rect, to: (f64, f64)| Rect::new(to.0, to.1, to.0 + at.width(), to.1 + at.height());
                Row::new().fill_width().show(ui, |ui, _| {
                    let base = left(&rect_events);
                    rect_events.extend(field(ui, &words.width, &words.width_name, width, &SIDE).map(|v| resized(base, (v, base.height()))));
                    let base = left(&rect_events);
                    rect_events.extend(field(ui, &words.height, &words.height_name, height, &SIDE).map(|v| resized(base, (base.width(), v))));
                });
                Row::new().fill_width().show(ui, |ui, _| {
                    let base = left(&rect_events);
                    rect_events.extend(field(ui, &words.x, &words.x, rect.x0, &OFFSET).map(|v| moved(base, (v, base.y0))));
                    let base = left(&rect_events);
                    rect_events.extend(field(ui, &words.y, &words.y, rect.y0, &OFFSET).map(|v| moved(base, (base.x0, v))));
                });
                Field::new(words.background.clone()).show(ui, |ui, _| {
                    let cells = background_cells(ui, &words, background);
                    picked = cells.picked;
                    pick_color = cells.pick_color;
                });
            });
        });
        ArtboardPropertiesOutput { response: section.response.clone(), rect: rect_events, background: picked, pick_color, preset: preset_picked }
    }
}
