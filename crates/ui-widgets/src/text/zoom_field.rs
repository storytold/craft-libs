//! `ZoomField`: the one zoom field, a number field over a canvas view's zoom in percent.

use super::words::TextWords;
use super::{NumberField, NumberPick};
use crate::contract::{Bind, Entry, NoValue, Outcome, Props as _, Show as _};
use crate::runtime::env::{Env, Label, UnitKind};
use craft_behavior::codec::zoom_display_decimals;
use craft_behavior::kurbo::Size;
use craft_behavior::{CanvasView, EditEvents, ZoomScheme};
use egui::{Rect, Response, Ui};

#[cfg(feature = "suite")]
pub(crate) mod stories;

/// The normal decimals the zoom range's ends are written with in the message.
const MESSAGE_DECIMALS: usize = 2;

/// A zoom field: a `NumberField` over the view's zoom in percent on its [`ZoomScale`] (device pixels unless set),
/// with the zoom codec and the zoom scheme's range. With no view it shows a disabled empty field. An edit writes the zoom about the view's centre; an empty
/// commit keeps the view.
///
/// - Typing takes digits, `-`, `/` and the decimal separator: `a/b` is the zoom `a ÷ b × 100` %. Non-positive
///   entries are rejected; a second separator applies the number before it and reports [`InvalidZoom`].
/// - Tab writes the typed number in the field's own form and selects it; focus stays and nothing applies. With nothing
///   typed, Tab and Shift+Tab move focus as in any field.
/// - A press on a part declared `holds_drafts` (the pasteboard, the title bar) keeps the typed zoom unapplied; the
///   next Enter applies it.
/// - With [`ZoomField::colon_ratio`] on, typing also takes `:`, and the ratio `a:b` is read as `a/b` is.
/// - With [`ZoomField::clamp_out_of_range`] on, an entry outside the zoom range, zero and negative ones included,
///   applies the nearest end when it is committed and reports [`InvalidZoom`] with the "A number between" message.
///   While it is typed it stays a draft, so the `0` of `0.25` keeps the view.
/// - With [`ZoomField::presets`] set, a chevron after the field (and Alt+Down) opens a dropdown of zoom percentages
///   formatted in the env's zoom format; picking one sets the view's zoom within the zoom scheme's range.
#[derive(crate::contract::Pattern)]
pub struct ZoomField {
    label: Label,
    /// The zoom shown, in view points per document unit (`CanvasView::zoom`).
    zoom: Option<f64>,
    view: Option<CanvasView>,
    document: Size,
    stepper: bool,
    scrub: bool,
    enabled: bool,
    status_bar: bool,
    scale: ZoomScale,
    clamp_out_of_range: bool,
    colon_ratio: bool,
    edit_target: Option<egui::IdSalt>,
    presets: Vec<f64>,
}

/// What a zoom field's 100 % means.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum ZoomScale {
    /// One view unit is one device pixel (the default).
    #[default]
    Device,
    /// One view unit is one document point: 100 % is the document's actual size.
    Points,
}

impl ZoomScale {
    /// The pixels one view point counts as at `pixels_per_point`: the screen's for device pixels, one for document
    /// points, so `zoom::device` and `zoom::with_device` read and write the zoom on this scale.
    fn pixels_per_unit(self, pixels_per_point: f32) -> f32 {
        match self {
            ZoomScale::Device => pixels_per_point,
            ZoomScale::Points => 1.0,
        }
    }
}

impl ZoomField {
    /// A zoom field named `label` over `view` (`None` when no view is known) of a document of `document` units.
    pub fn new(label: impl Into<Label>, view: Option<CanvasView>, document: Size) -> Self {
        ZoomField {
            label: label.into(),
            zoom: view.map(|view| view.zoom),
            view,
            document,
            stepper: false,
            scrub: false,
            enabled: true,
            status_bar: false,
            scale: ZoomScale::Device,
            clamp_out_of_range: false,
            colon_ratio: false,
            edit_target: None,
            presets: Vec::new(),
        }
    }

    /// A zoom field over `zoom` alone (view points per document unit, as `CanvasView::zoom`; `None` when none is known),
    /// for a host that keeps the rest of the view itself: [`show_zoom`](Self::show_zoom) reports the zoom the field set.
    pub(crate) fn of_zoom(label: impl Into<Label>, zoom: Option<f64>, document: Size) -> Self {
        ZoomField {
            label: label.into(),
            zoom,
            view: None,
            document,
            stepper: false,
            scrub: false,
            enabled: true,
            status_bar: false,
            scale: ZoomScale::Device,
            clamp_out_of_range: false,
            colon_ratio: false,
            edit_target: None,
            presets: Vec::new(),
        }
    }

    /// What 100 % means: device pixels (the default) or document points.
    #[must_use]
    pub fn scale(mut self, scale: ZoomScale) -> Self {
        self.scale = scale;
        self
    }

    /// An entry outside the zoom range applies the nearest end and reports [`InvalidZoom`], whose message then says "A
    /// number between {low} and {high} is required": a typed zoom past the top, below the bottom, zero or negative.
    /// Off (the default), zero and negative entries are rejected and keep the view, and only a cut entry is reported.
    #[must_use]
    pub fn clamp_out_of_range(mut self, on: bool) -> Self {
        self.clamp_out_of_range = on;
        self
    }

    /// Typing also takes `:`, and the ratio `a:b` is the zoom `a ÷ b × 100` %, as `a/b` is. Off (the default), a typed
    /// colon is dropped.
    #[must_use]
    pub fn colon_ratio(mut self, on: bool) -> Self {
        self.colon_ratio = on;
        self
    }

    /// The arrow keys and the wheel step along the zoom scheme's rungs.
    #[must_use]
    pub fn stepper(mut self, on: bool) -> Self {
        self.stepper = on;
        self
    }

    /// The caller's side label scrubs the zoom.
    #[must_use]
    pub fn scrub(mut self, on: bool) -> Self {
        self.scrub = on;
        self
    }

    /// Whether the field takes input; it is disabled anyway while there is no view.
    #[must_use]
    pub fn enabled(mut self, on: bool) -> Self {
        self.enabled = on;
        self
    }

    /// Uses the status bar's space and field appearance: the whole percentage in an unframed recessed well. An app that
    /// shows its own zoom field in a status bar sets it.
    #[must_use]
    pub fn status_bar(mut self) -> Self {
        self.status_bar = true;
        self
    }

    /// Zoom percentages listed in a dropdown opened by a chevron after the field (and Alt+Down). Non-finite and
    /// non-positive entries are ignored; an empty list shows no chevron.
    #[must_use]
    pub fn presets(mut self, presets: &[f64]) -> Self {
        self.presets = presets.iter().copied().filter(|p| p.is_finite() && *p > 0.0).collect();
        self
    }

    /// Identifies the target of this field's edit, for a control reused across documents or views
    /// ([`NumberField::edit_target`]). Changing the key discards any uncommitted draft, editor Undo/Redo and
    /// input-method composition even when the two zoom levels are equal, while keeping identity and focus.
    #[must_use]
    pub fn edit_target(mut self, key: impl egui::AsIdSalt) -> Self {
        self.edit_target = Some(egui::IdSalt::new(key));
        self
    }

    /// Shows the field and reports the view changes it made.
    pub fn show(self, ui: &mut Ui) -> ZoomFieldOutput {
        self.show_in(ui, None)
    }

    /// Shows the field in a caller-allocated rectangle, including narrow slots such as a rail.
    pub fn show_at(self, ui: &mut Ui, rect: Rect) -> ZoomFieldOutput {
        self.show_in(ui, Some(rect))
    }

    fn show_in(self, ui: &mut Ui, rect: Option<Rect>) -> ZoomFieldOutput {
        let view = self.view;
        let shown = self.show_zoom_in(ui, rect);
        let view = match view {
            Some(current) => shown.zoom.map(|zoom| {
                let mut next = current;
                next.zoom = zoom;
                next
            }),
            None => EditEvents::new(),
        };
        ZoomFieldOutput { response: shown.response, view, invalid_zoom: shown.invalid_zoom }
    }

    /// Shows the field and reports the zoom it set, clamped to the document's zoom range.
    pub(crate) fn show_zoom(self, ui: &mut Ui) -> ZoomEdit {
        self.show_zoom_in(ui, None)
    }

    fn show_zoom_in(self, ui: &mut Ui, rect: Option<Rect>) -> ZoomEdit {
        let env = Env::of(ui);
        let pixels_per_point = self.scale.pixels_per_unit(env.scale.0);
        let scheme = env.view().get::<ZoomScheme>();
        let document = self.document;
        let device = self.zoom.map(|zoom| zoom * f64::from(pixels_per_point));
        // The document's zoom range widened to the current zoom, so the field never pulls the zoom back. With
        // `clamp_out_of_range` the field takes the range an entry is applied in (the `scheme.clamp` below) instead, so a
        // typed entry outside it is held, reported and named with that range however it commits.
        let range = device.map(|device| {
            if self.clamp_out_of_range {
                scheme.percent(scheme.min(document))..=scheme.percent(scheme.max_device())
            } else {
                scheme.percent_range(device, document)
            }
        });
        let units = env.units();
        let mut codec = units.zoom_codec().signed_zoom();
        if self.colon_ratio {
            codec = codec.colon_ratio();
        }
        let presets: Vec<Entry<NumberPick>> =
            self.presets.iter().map(|&percent| Entry::new(NumberPick::Number(percent), units.zoom_percent(percent))).collect();
        let mut field = NumberField::new(self.label, Bind::given(device.map(|device| scheme.percent(device))))
            .codec(codec)
            .unit_kind(UnitKind::Percent)
            .zoom_typing()
            .enabled(self.enabled && self.zoom.is_some());
        if let Some(range) = range.clone() {
            field = field.range(range);
        }
        if self.stepper {
            field = field.stepper(move |percent: f64, dir: i32, _scale: f64| scheme.percent(scheme.step(scheme.device(percent), dir, document)));
        }
        if self.scrub {
            field = field.scrub_by_label();
        }
        if self.status_bar {
            field = field.status_zoom();
        }
        if self.clamp_out_of_range {
            field = field.zero_and_negative_clamp();
        }
        if !presets.is_empty() {
            field = field.presets(&presets);
        }
        if let Some(target) = self.edit_target {
            field = field.edit_target(target);
        }
        let shown = match rect {
            Some(rect) => field.show_at(ui, rect),
            None => field.show(ui),
        };
        let clamped = self.clamp_out_of_range && shown.out_of_range.is_some();
        let invalid_zoom = range.filter(|_| shown.cut || clamped).map(|range| InvalidZoom {
            low: *range.start(),
            high: *range.end(),
            number: self.clamp_out_of_range,
        });
        let zoom = match self.zoom {
            Some(current) => shown.edit.events.clone().map(|percent| {
                percent.map_or(current, |percent| CanvasView::points_per_unit(scheme.clamp(scheme.device(percent), document), pixels_per_point))
            }),
            None => EditEvents::new(),
        };
        ZoomEdit { response: shown.edit.response.clone(), zoom, invalid_zoom }
    }
}

/// What a zoom field over a zoom alone reports.
pub(crate) struct ZoomEdit {
    pub(crate) response: Response,
    /// The zoom changes of this pass, in view points per document unit.
    pub(crate) zoom: EditEvents<f64>,
    pub(crate) invalid_zoom: Option<InvalidZoom>,
}

/// What a zoom field reports.
#[derive(Debug)]
#[non_exhaustive]
pub struct ZoomFieldOutput {
    /// The field's response.
    pub response: Response,
    /// The view changes of this pass.
    pub view: EditEvents<CanvasView>,
    /// The committed text held a second decimal separator, so the number before it applied, or (with
    /// [`ZoomField::clamp_out_of_range`]) the entry lay outside the range and its nearest end applied, in the pass it
    /// committed; the host shows [`InvalidZoom::message`].
    pub invalid_zoom: Option<InvalidZoom>,
}

impl Outcome for ZoomFieldOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }

    #[cfg(feature = "testing")]
    fn story_facts(&self) -> crate::testing::StoryOutput {
        crate::testing::StoryOutput::of_edit(&self.response, &self.view)
    }
}

/// The zoom range the field takes, in percent, for the message a cut zoom shows.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct InvalidZoom {
    /// The least zoom the field takes.
    pub low: f64,
    /// The greatest zoom the field takes.
    pub high: f64,
    /// The message says "A number between" rather than "An integer between" ([`ZoomField::clamp_out_of_range`]).
    pub number: bool,
}

impl InvalidZoom {
    /// The message that says which zoom range the field takes, in the env's number format ("An integer between
    /// 0.25% and 12,800.00% is required. Closest value inserted.", or "A number between ..." when [`InvalidZoom::number`]).
    pub fn message(&self, env: &Env) -> String {
        let format = env.format();
        let endpoint = |value: f64| {
            let range = self.low..=self.high;
            let accepted = |places: usize| format!("{value:.places$}").parse::<f64>().is_ok_and(|n| range.contains(&n));
            let mut places = zoom_display_decimals(value, MESSAGE_DECIMALS);
            // Start with the shortest round-trip spelling when the normal precision is outside the
            // range. Fixed formatting at that precision can still round to an adjacent float.
            if !accepted(places) && range.contains(&value) {
                places = value.to_string().split_once('.').map_or(places, |(_, fraction)| places.max(fraction.len()));
                // Even the smallest positive f64 has an exact decimal expansion within 1074 places.
                while places < 1074 && !accepted(places) {
                    places += 1;
                }
            }
            format.percent_value(value, places)
        };
        let low = endpoint(self.low);
        let high = endpoint(self.high);
        let words = env.words::<TextWords>();
        let template = if self.number { &words.range_number } else { &words.range_integer };
        template.fill(&[("low", low.as_str()), ("high", high.as_str())])
    }
}
