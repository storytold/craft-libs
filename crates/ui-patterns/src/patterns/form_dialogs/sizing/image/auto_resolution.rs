//! The Auto Resolution child dialog. A screen ruling specifies halftone lines per inch. The selected sampling
//! ratio turns it into image pixels per inch; no printer DPI or device calibration enters the calculation.

use std::ops::RangeInclusive;
use std::sync::mpsc::Sender;

use craft_behavior::NumberCodec;
use egui::{Context, Id, Ui};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::choice::{Radio, RadioGroup};
use crate::contract::{Bind, Entry, Props as _, Show as _, ShowContainer as _, Sizing};
use crate::dialog::{Alert, ChildDialog, DialogId, DialogResult, DialogStack, FieldRefusal, HostedAlert, StackDialog, dialog_id};
use crate::form::{Field, FieldGroup};
use crate::layout_components::Row;
use crate::patterns::form_dialogs::FormDialog;
use crate::pickers::Select;
use crate::runtime::env::{Env, UnitKind};
use crate::runtime::focus::{self, FocusTarget};
use crate::runtime::memory::{SaveKey, run_value, set_run_value};
use crate::text::NumberField;

use super::super::SizingWords;

const KEY: &str = "sizing.autoResolution";
const QUALITY: SaveKey = SaveKey::new("craft_ui_patterns.auto_resolution_quality");
const SCREEN_RANGE: RangeInclusive<f64> = 1.0..=29_999.999;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
enum ScreenUnit {
    LinesPerInch,
    #[default]
    LinesPerCentimeter,
}

impl ScreenUnit {
    fn per_inch(self) -> f64 {
        match self {
            Self::LinesPerInch => 1.0,
            Self::LinesPerCentimeter => UnitKind::Centimetres.per_inch(UnitKind::POINTS_PER_INCH).unwrap_or(1.0),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
enum Quality {
    Draft,
    #[default]
    Good,
    Best,
}

impl Quality {
    fn sampling_ratio(self) -> f64 {
        match self {
            Self::Draft => 1.0,
            Self::Good => 1.5,
            Self::Best => 2.0,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
struct ScreenRuling {
    lines_per_inch: f64,
    unit: ScreenUnit,
    quality: Quality,
}

impl Default for ScreenRuling {
    fn default() -> Self {
        let unit = ScreenUnit::default();
        Self { lines_per_inch: 52.362 * unit.per_inch(), unit, quality: Quality::default() }
    }
}

impl ScreenRuling {
    fn screen(&self) -> f64 {
        self.lines_per_inch / self.unit.per_inch()
    }

    fn set_screen(&mut self, screen: f64) {
        self.lines_per_inch = screen.clamp(*SCREEN_RANGE.start(), *SCREEN_RANGE.end()) * self.unit.per_inch();
    }

    fn pixels_per_inch(&self) -> f64 {
        // The usual 1.5–2 samples per line cover Good and Best; Draft uses one sample per line.
        // https://helpx.adobe.com/uk/photoshop/desktop/crop-resize-transform/resize-adjust-resolution/printer-resolution.html
        (self.lines_per_inch * self.quality.sampling_ratio()).round()
    }
}

pub(super) struct HostedAutoResolution {
    ruling: ScreenRuling,
    open: bool,
    answer: Sender<f64>,
    alert: Option<HostedAlert>,
    alert_return: Option<Id>,
}

impl HostedAutoResolution {
    pub(super) fn new(ctx: &Context, answer: Sender<f64>) -> Self {
        let ruling = ScreenRuling { quality: run_value(ctx, &QUALITY), ..Default::default() };
        Self { ruling, open: true, answer, alert: None, alert_return: None }
    }

    fn accept(&self, ctx: &Context, ruling: &ScreenRuling) {
        set_run_value(ctx, &QUALITY, ruling.quality);
        let _ = self.answer.send(ruling.pixels_per_inch());
    }
}

impl StackDialog for HostedAutoResolution {
    type Result = ();

    fn id(&self) -> DialogId {
        dialog_id(KEY)
    }

    fn key(&self) -> Option<&str> {
        Some(KEY)
    }

    fn look_key(&self) -> Option<&str> {
        Some(super::HostedImageSize::KEY)
    }

    fn confirm(&mut self, ctx: &Context) -> Option<()> {
        if self.alert.is_some() || self.alert_return.is_some() {
            return None;
        }
        self.accept(ctx, &self.ruling);
        Some(())
    }

    fn take_child(&mut self) -> Option<ChildDialog> {
        self.alert.take().map(ChildDialog::new)
    }

    fn json_fields(&self) -> Option<Value> {
        Some(json!({ "screen": self.ruling.screen(), "screenUnit": self.ruling.unit, "quality": self.ruling.quality }))
    }

    fn set_json_field(&mut self, _: &Context, field: &str, value: Value) -> Result<(), String> {
        let rejects = || FieldRefusal::Rejects(&value).message(field);
        match field {
            "screen" => self.ruling.set_screen(value.as_f64().filter(|value| value.is_finite()).ok_or_else(rejects)?),
            "screenUnit" => self.ruling.unit = serde_json::from_value(value.clone()).map_err(|_| rejects())?,
            "quality" => self.ruling.quality = serde_json::from_value(value.clone()).map_err(|_| rejects())?,
            _ => return Err(FieldRefusal::Unknown.message(field)),
        }
        Ok(())
    }

    fn show(&mut self, ui: &mut Ui, stack: &DialogStack) -> Option<DialogResult<()>> {
        let top = stack.is_top(self.id());
        let env = Env::of(ui);
        let words = env.words::<SizingWords>();
        let title = words.auto_resolution_title.clone();
        let shown = FormDialog::new(title.clone(), Bind::bound(&mut self.ruling))
            .opened(Bind::bound(&mut self.open))
            .alt_resets(false)
            .automation_key(KEY)
            .show(ui, |ui, _, ruling| {
                FieldGroup::new(title.clone()).show(ui, |ui, _| {
                    if let Some((alert, field)) = screen_row(ui, &words, ruling) {
                        self.alert = Some(alert);
                        self.alert_return = Some(field);
                    }
                    quality_row(ui, &words, ruling);
                });
                self.alert.is_none()
            });
        if top
            && self.alert.is_none()
            && let Some(field) = self.alert_return
            && focus::request(ui.ctx(), FocusTarget::Id(field))
        {
            self.alert_return = None;
        }
        if let Some(ruling) = shown.accepted {
            self.accept(ui.ctx(), &ruling);
            return Some(DialogResult::Ok(()));
        }
        shown.closed.map(|_| DialogResult::Cancel)
    }
}

fn screen_row(ui: &mut Ui, words: &SizingWords, ruling: &mut ScreenRuling) -> Option<(HostedAlert, Id)> {
    let entries = [
        Entry::new(ScreenUnit::LinesPerInch, words.lines_per_inch.clone()),
        Entry::new(ScreenUnit::LinesPerCentimeter, words.lines_per_centimetre.clone()),
    ];
    let codec = NumberCodec::new(Env::of(ui).units().reader(None), 3).fixed();
    Field::new(words.screen_ruling.clone())
        .show(ui, |ui, _| {
            Row::new()
                .show(ui, |ui, _| {
                    let shown = NumberField::new(words.screen_ruling.clone(), Bind::given(Some(ruling.screen())))
                        .automation_key("sizing.autoResolution.screen")
                        .codec(codec.clone())
                        .range(SCREEN_RANGE)
                        .commit_decimals(3)
                        .commit_typed(true)
                        .step(0.001)
                        .sizing(Sizing::Content)
                        .show(ui);
                    if let Some(screen) = shown.edit.value().copied().flatten() {
                        ruling.set_screen(screen);
                    }
                    let units = Select::new(words.screen_ruling_unit.clone(), Bind::given(ruling.unit), &entries)
                        .automation_key("sizing.autoResolution.screenUnit")
                        .show(ui);
                    if let Some(unit) = units.events.ended().and_then(|event| event.value()).copied() {
                        ruling.unit = unit;
                    }
                    let (mut notice, emptied) =
                        shown.out_of_range.map(|alert| (alert, false)).or_else(|| shown.emptied.map(|alert| (alert, true)))?;
                    // Both notices use the field's full precision, including whole-number endpoints.
                    notice.decimals = 3..=3;
                    let env = Env::of(ui);
                    let title = words.auto_resolution_title.clone();
                    let alert = if emptied { Alert::invalid_entry(title, &notice, &env) } else { Alert::range(title, &notice, &env) };
                    Some((HostedAlert::new(alert), shown.edit.response.id))
                })
                .inner
                .flatten()
        })
        .inner
        .flatten()
}

fn quality_row(ui: &mut Ui, words: &SizingWords, ruling: &mut ScreenRuling) {
    Field::new(words.screen_quality.clone()).show(ui, |ui, _| {
        let shown = RadioGroup::new(words.screen_quality.clone(), Bind::given(ruling.quality)).show(ui, |ui, _| {
            Row::new().show(ui, |ui, _| {
                for (quality, name) in [
                    (Quality::Draft, &words.screen_quality_draft),
                    (Quality::Good, &words.screen_quality_good),
                    (Quality::Best, &words.screen_quality_best),
                ] {
                    Radio::new(quality).label(name.clone()).show(ui);
                }
            });
        });
        if let Some(quality) = shown.output.value().copied() {
            ruling.quality = quality;
        }
    });
}
