//! The brush Size row ([`BrushSizeField`]): a number field over a log slider.

use craft_behavior::{NumberCodec, Reader};
use craft_ui::contract::{Bind, EditResponse, Outcome, Props as _, Show as _, Tooltip};
use craft_ui::form::SliderField;
use craft_ui::runtime::env::{Env, Label, UnitKind};
use craft_ui::text::RangeAlert;
use craft_ui::value_drag::SliderScale;
use egui::{Response, Ui};

/// What [`BrushSizeField::show`] reports.
#[derive(Debug)]
#[non_exhaustive]
#[must_use = "the host applies the size edit"]
pub struct BrushSizeOutput {
    /// The row.
    pub response: Response,
    /// The slider field's edit.
    pub edit: EditResponse<f64>,
    /// A value typed into the field outside 1 to the maximum and clamped, in the pass it committed; never for a slider
    /// drag or a step. The host shows the range alert.
    pub out_of_range: Option<RangeAlert>,
    /// Enter committed text that is not a number, in that pass; the size stays. The host may say so.
    pub rejected: bool,
}

impl Outcome for BrushSizeOutput {
    type Value = f64;

    fn response(&self) -> &Response {
        &self.response
    }

    #[cfg(feature = "screen-testing")]
    fn story_facts(&self) -> craft_ui::testing::StoryOutput {
        self.edit.story_facts()
    }
}

/// The brush Size row of Brush Tip Shape and of the Brush Preset picker's head: the label and a number field (px,
/// whole pixels, 1 to the maximum; a typed fraction is cut off, 2.5 is 2) on one line, a log slider below.
///
/// The field and the slider show one value: a slider drag rounds to whole pixels and stays one gesture while the
/// binding takes the rounded value; a typed value is a `Set`. Escape during a drag cancels. With
/// [`restore`](Self::restore) (a sampled tip's original size) the reset gesture of the label, the field and the
/// slider sets the original size.
#[must_use = "show the field with `show`"]
#[derive(craft_ui::contract::Pattern, craft_ui::contract::Props)]
pub struct BrushSizeField<'a> {
    label: Label,
    diameter: Bind<'a, f64>,
    max: f64,
    /// Whether the current target has a brush size. An unavailable row is disabled and empty,
    /// without changing the stored diameter or the behavior of other disabled hosts.
    #[prop]
    available: bool,
    /// The size a reset sets, clamped to 1 to the maximum; read each pass, so it follows the tip the host shows.
    #[prop(quantity = "pixels")]
    restore: Option<f64>,
    /// How the slider's track spreads 1 to the maximum; a log track without it. Field, typing and steps stay in pixels.
    #[prop]
    scale: Option<SliderScale>,
    /// The tooltip of the field and the slider, when the host has one.
    #[prop(into)]
    controls_tooltip: Option<Tooltip>,
}

impl<'a> BrushSizeField<'a> {
    /// A Size row named `label` over `diameter` pixels, 1 to `max` (the app's engine limit).
    pub fn new(label: impl Into<Label>, diameter: Bind<'a, f64>, max: f64) -> Self {
        Self { label: label.into(), diameter, max, restore: None, available: true, scale: None, controls_tooltip: None }
    }

    /// Shows the row and reports the new diameter.
    pub fn show(self, ui: &mut Ui) -> BrushSizeOutput {
        let BrushSizeField { label, diameter, max, restore, available, scale, controls_tooltip } = self;
        let max = if max.is_finite() { max.max(1.0) } else { 1.0 };
        let diameter = match restore.filter(|original| original.is_finite()) {
            Some(original) => diameter.reset(original.clamp(1.0, max)),
            None => diameter,
        };
        // A single-size brush has no logarithmic span, even though the row is disabled.
        let scale = if max > 1.0 { scale.unwrap_or(SliderScale::Log) } else { SliderScale::Linear };
        // The field's own pixel reader, which also takes the number a typed entry starts with ("12abc" is 12). A
        // length in a unit the field does not take ("3 mm") is refused, not read as that many pixels.
        let units = Env::of(ui).units();
        let reader = units.reader(Some(UnitKind::Pixels));
        let prefixes = reader.clone();
        let codec = NumberCodec::new(reader, 0).or_parse(move |text| {
            let other_unit = units.document_reader(UnitKind::Pixels, 1.0, 72.0, 72.0).read(text, None).is_ok();
            if other_unit { None } else { leading_number(text, &prefixes) }
        });
        let field =
            SliderField::new(label, diameter, 1.0..=max).scale(scale).step(1.0).truncate_typed().unit_kind(UnitKind::Pixels).number_codec(codec);
        let field = match controls_tooltip {
            Some(tooltip) => field.controls_tooltip(tooltip),
            None => field,
        };
        // A size-limited but available brush still shows its value while disabled.
        let field = if available { field } else { field.blank_when_disabled() };
        let shown = field.enabled(available && max > 1.0).show(ui);
        BrushSizeOutput { response: shown.edit.response.clone(), edit: shown.edit, out_of_range: shown.out_of_range, rejected: shown.rejected }
    }
}

/// The most characters of a typed entry's start that [`leading_number`] tries to read.
const LEADING_NUMBER_CHARS: usize = 24;

/// The number `text` starts with: the longest start ending in a digit that `reader` reads, so the locale's digit
/// groups and decimal separator count ("1,234abc" is 1234 in English); `None` when no start reads. Only the start
/// before the first letter counts; one longer than [`LEADING_NUMBER_CHARS`] is refused whole, never cut, so a long
/// entry costs one scan and cannot commit part of its number.
fn leading_number(text: &str, reader: &Reader) -> Option<f64> {
    let text = text.trim_start();
    let end = text.char_indices().find(|(_, c)| c.is_alphabetic()).map_or(text.len(), |(at, _)| at);
    let text = &text[..end];
    if text.chars().count() > LEADING_NUMBER_CHARS {
        return None;
    }
    text.char_indices()
        .filter(|(_, c)| c.is_ascii_digit())
        .map(|(at, c)| &text[..at + c.len_utf8()])
        .rev()
        .find_map(|lead| reader.read(lead, None).ok())
}
