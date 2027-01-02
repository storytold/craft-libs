//! The parameter model of the form dialogs: [`Param`] and [`ParamKind`] describe one row of a parameter form,
//! [`Param::parse_list`] builds a list from a spec string, and the requests a row can make of its host
//! (`runtime::requests`) are plain values.

mod parse;

use super::fields::{DialogFields, FieldValue};
use crate::contract::Tooltip;
use crate::dialog::DrawnColors;
use crate::list::ThumbAspect;
use crate::patterns::blend_keys::BlendKeyEntry;
use crate::primitives::{ContentPainterCx, IconSpec};
use crate::runtime::env::{Label, LengthUnits, UnitKind};
use crate::runtime::requests::{ColorRequest, EyedropperRequest, ListingRequest, PathKind};
use crate::text::StepArrows;
use crate::value_drag::SliderScale;
use craft_behavior::{CancelReason, EditEvent, EditEvents, GestureId, GesturePhase, IconId, NumberCodec};
use craft_host::PickRequest;
use craft_theme::Srgba;
use egui::{Rect, Response, Ui};
use std::fmt;
use std::ops::RangeInclusive;
use std::path::PathBuf;
use std::sync::Arc;

/// What a parameter is and which control edits it. Defaults are the values a form opens with when nothing is
/// remembered and the host gave no values. Build a kind with its constructor (`ParamKind::range`, ...).
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum ParamKind {
    /// A slider with a number field. [`SliderScale::Log`] for ranges over three decades.
    #[non_exhaustive]
    Range {
        /// Lowest value.
        min: f64,
        /// Highest value.
        max: f64,
        /// The value shown when nothing is remembered.
        default: f64,
        /// How the slider maps position to value.
        scale: SliderScale,
    },
    /// A whole-number field; `None` bounds are unbounded.
    #[non_exhaustive]
    Int {
        /// Lowest value, or `None` for no lower bound.
        min: Option<i64>,
        /// Highest value, or `None` for no upper bound.
        max: Option<i64>,
        /// The value shown when nothing is remembered.
        default: i64,
    },
    /// A number field without a slider. A `None` bound is open on that side. Arrow keys and scrubs move by `step`;
    /// `decimals` is the most digits shown after the decimal mark, so an integer is `decimals: 0`. The field holds a
    /// [`FieldValue::Number`].
    #[non_exhaustive]
    Number {
        /// Lowest value, or `None` for no lower bound.
        min: Option<f64>,
        /// Highest value, or `None` for no upper bound.
        max: Option<f64>,
        /// The value shown when nothing is remembered.
        default: f64,
        /// How far a scrub step or an arrow key moves the value.
        step: f64,
        /// The most digits shown after the decimal mark; 0 for an integer.
        decimals: u32,
    },
    /// A check box.
    #[non_exhaustive]
    Bool {
        /// Whether the box starts checked.
        default: bool,
    },
    /// A select of `(id, label)` options; the field holds the id.
    #[non_exhaustive]
    Choice {
        /// The `(id, label)` pairs in list order.
        options: Vec<(String, Label)>,
        /// The id selected when nothing is remembered; `None` selects the first option.
        default: Option<String>,
    },
    /// A group of radio buttons over `(id, label)` options; the field holds the id. The row is its own section, titled
    /// by the parameter's label, so it needs no `Param::section` before it.
    #[non_exhaustive]
    Radio {
        /// The `(id, label)` pairs in list order.
        options: Vec<(String, Label)>,
        /// The id selected when nothing is remembered; `None` selects the first option.
        default: Option<String>,
        /// The detail line under each option, in option order; empty for a group without details.
        details: Vec<Label>,
    },
    /// An angle dial with its field, in degrees.
    #[non_exhaustive]
    Angle {
        /// The angle in degrees shown when nothing is remembered.
        default: f64,
        /// The least angle; the field clamps below it and says so.
        min: f64,
        /// The greatest angle; the field clamps above it and says so.
        max: f64,
        /// The digits after the decimal point the field keeps; 0 takes whole degrees.
        decimals: u32,
    },
    /// A color the host's picker chooses; `None`: unset until picked. Without `alpha` the field holds a
    /// [`FieldValue::Color`]. With it the row adds an opacity field in percent beside the swatch and the field holds a
    /// [`FieldValue::Rgba`]; the picker and the eyedropper set the color and keep the opacity.
    #[non_exhaustive]
    Color {
        /// The colour as RGB in 0 to 1; `None` leaves it unset.
        default: Option<[f32; 3]>,
        /// The opacity in 0 to 1 that the default opens with and that a color picked into an unset row takes; `None`
        /// for a row without opacity.
        alpha: Option<f32>,
    },
    /// A grid of `cells` integer fields, [`grid_side`](ParamKind::grid_side) per row (`int[25]` is 5×5). A `cells`
    /// that is not square wraps every `round(sqrt(cells))` fields and the last row is short.
    #[non_exhaustive]
    Grid {
        /// The number of fields.
        cells: usize,
        /// The value every cell starts with.
        default: i64,
    },
    /// A point picked over the preview image plus X and Y fields, in percent of the image.
    #[non_exhaustive]
    Point {
        /// `[x, y]` in percent of the image.
        default: [f64; 2],
    },
    /// One of the document's channels by index, shown by name.
    #[non_exhaustive]
    Channel {
        /// The channel names in index order.
        names: Vec<String>,
        /// The index selected when nothing is remembered.
        default: usize,
    },
    /// A text field.
    #[non_exhaustive]
    Text {
        /// The text shown when nothing is remembered.
        default: String,
    },
    /// A number that may be unset: a "Custom" check box switches the field on. Unset the key is absent from the
    /// [`DialogFields`]. `initial` is what the field shows the first time the box is checked; `decimals` is the most
    /// digits shown after the decimal mark (`0` for an integer, as in [`ParamKind::Number`]).
    #[non_exhaustive]
    OptionalNumber {
        /// Lowest value.
        min: f64,
        /// Highest value.
        max: f64,
        /// The value when nothing is remembered; `None` leaves the number unset.
        default: Option<f64>,
        /// The value the field shows the first time the box is checked.
        initial: f64,
        /// The most digits shown after the decimal mark; 0 for an integer.
        decimals: u32,
    },
    /// Read-only text the user can select and copy: see [`Param::read_only_text`]. It has no value.
    #[non_exhaustive]
    ReadOnlyText {
        /// The text shown; line breaks start new lines.
        text: Label,
    },
    /// A row the host draws: see [`Param::custom`]. Its value and its companions' are what `draw` keeps.
    Custom(CustomRow),
    /// A select of blend modes, each with the Shift+Alt key that picks it.
    #[non_exhaustive]
    Blend {
        /// The modes: their key entries (id and shortcut) and labels.
        modes: Vec<(BlendKeyEntry<String>, Label)>,
        /// The id of the mode shown when nothing is remembered; the first mode when `None`.
        default: Option<String>,
        /// A readable closed-face label for an unlisted stored mode; no option is added.
        unlisted_label: Option<Label>,
    },
    /// A pattern chosen from the dialog's pattern list (`ParamDialog::patterns`); its value is the pattern's id.
    #[non_exhaustive]
    Pattern {
        /// The id of the pattern shown when nothing is remembered.
        default: Option<String>,
    },
    /// A list of files or one folder (a `FileListPicker`); its value is a `{files, folder, useFolder}` object.
    #[non_exhaustive]
    Files {
        /// Whether the list picks a folder.
        folder_mode: bool,
        /// The file dialog request Browse makes.
        request: PickRequest,
        /// The paths of the documents already open, which the list offers to add.
        open_files: Vec<PathBuf>,
    },
    /// A section heading over the rows that follow it: see [`Param::section`]. It has no value.
    Section,
}

impl ParamKind {
    /// A slider and field over `min..=max`.
    pub fn range(min: f64, max: f64, default: f64, scale: SliderScale) -> Self {
        ParamKind::Range { min, max, default, scale }
    }

    /// A whole-number field.
    pub fn int(min: Option<i64>, max: Option<i64>, default: i64) -> Self {
        ParamKind::Int { min, max, default }
    }

    /// A number field.
    pub fn number(min: Option<f64>, max: Option<f64>, default: f64, step: f64, decimals: u32) -> Self {
        ParamKind::Number { min, max, default, step, decimals }
    }

    /// A check box.
    pub fn bool(default: bool) -> Self {
        ParamKind::Bool { default }
    }

    /// A select of `(id, label)` options.
    pub fn choice(options: Vec<(String, Label)>, default: Option<String>) -> Self {
        ParamKind::Choice { options, default }
    }

    /// A group of radio buttons over `(id, label)` options, in a section of its own titled by the parameter's label.
    pub fn radio(options: Vec<(String, Label)>, default: Option<String>) -> Self {
        ParamKind::Radio { options, default, details: Vec::new() }
    }

    /// A group of radio buttons whose options each carry a detail line: `(id, label, detail)`.
    pub fn radio_with_details(options: Vec<(String, Label, Label)>, default: Option<String>) -> Self {
        let (options, details) = options.into_iter().map(|(id, label, detail)| ((id, label), detail)).unzip();
        ParamKind::Radio { options, default, details }
    }

    /// An angle dial with its field: one turn, -180 to 180, to a tenth of a degree.
    pub fn angle(default: f64) -> Self {
        ParamKind::Angle { default, min: -180.0, max: 180.0, decimals: 1 }
    }

    /// An angle dial with its field over `min` to `max` degrees at `decimals` digits: Global Light's -360 to 360 in
    /// whole degrees. A range wider than a turn does not wrap, so 180 stays 180.
    pub fn angle_in(min: f64, max: f64, default: f64, decimals: u32) -> Self {
        ParamKind::Angle { default, min, max, decimals }
    }

    /// A colour the host's picker chooses.
    pub fn color(default: Option<[f32; 3]>) -> Self {
        ParamKind::Color { default, alpha: None }
    }

    /// A color the host's picker chooses, with an opacity field beside it: a `#rrggbbaa` value. `default` is RGBA in
    /// 0 to 1; `None` leaves the color unset, and a color picked into it starts opaque.
    pub fn color_with_alpha(default: Option<[f32; 4]>) -> Self {
        let alpha = default.map_or(1.0, |[_, _, _, a]| a.clamp(0.0, 1.0));
        ParamKind::Color { default: default.map(|[r, g, b, _]| [r, g, b]), alpha: Some(alpha) }
    }

    /// A grid of `cells` integer fields.
    pub fn grid(cells: usize, default: i64) -> Self {
        ParamKind::Grid { cells, default }
    }

    /// A point in percent of the image.
    pub fn point(default: [f64; 2]) -> Self {
        ParamKind::Point { default }
    }

    /// A channel by index, shown by name.
    pub fn channel(names: Vec<String>, default: usize) -> Self {
        ParamKind::Channel { names, default }
    }

    /// A text field.
    pub fn text(default: impl Into<String>) -> Self {
        ParamKind::Text { default: default.into() }
    }

    /// A number that a check box switches on.
    pub fn optional_number(min: f64, max: f64, default: Option<f64>, initial: f64, decimals: u32) -> Self {
        ParamKind::OptionalNumber { min, max, default, initial, decimals }
    }

    /// A select of blend `modes` with their keys; `default` is the id of the mode shown at first.
    pub fn blend(modes: Vec<(BlendKeyEntry<String>, Label)>, default: Option<String>) -> Self {
        ParamKind::Blend { modes, default, unlisted_label: None }
    }

    /// A blend row that preserves an unlisted stored mode and labels it with the rendered
    /// fallback's name. Choosing a listed mode replaces the stored value, including the mode
    /// whose label was already shown. The popup still offers only `modes`.
    pub fn blend_with_unlisted_label(modes: Vec<(BlendKeyEntry<String>, Label)>, default: Option<String>, label: impl Into<Label>) -> Self {
        ParamKind::Blend { modes, default, unlisted_label: Some(label.into()) }
    }

    /// A pattern chosen from the dialog's pattern list; `default` is the id shown at first.
    pub fn pattern(default: Option<String>) -> Self {
        ParamKind::Pattern { default }
    }

    /// Fields per row of a [`ParamKind::Grid`] of `cells`: `round(sqrt(cells))`, at least 1.
    pub fn grid_side(cells: usize) -> usize {
        ((cells as f32).sqrt().round() as usize).max(1)
    }

    /// The value a field of this kind starts with.
    pub fn default_value(&self) -> Option<FieldValue> {
        Some(match self {
            ParamKind::Range { default, .. } | ParamKind::Angle { default, .. } => FieldValue::Number(*default),
            ParamKind::Int { default, .. } => FieldValue::Int(*default),
            ParamKind::Number { default, .. } => FieldValue::Number(*default),
            ParamKind::Bool { default } => FieldValue::Bool(*default),
            ParamKind::Choice { options, default } | ParamKind::Radio { options, default, .. } => {
                let initial = default.as_deref().or_else(|| options.first().map(|(id, _)| id.as_str()));
                FieldValue::Text(initial.unwrap_or_default().to_owned())
            }
            ParamKind::Color { default, alpha: None } => FieldValue::Color((*default)?),
            ParamKind::Color { default, alpha: Some(alpha) } => {
                let [r, g, b] = (*default)?;
                FieldValue::Rgba([r, g, b, *alpha])
            }
            ParamKind::Grid { cells: count, default } => {
                let mut cells = vec![*default; *count];
                // A grid that starts at 0 is a kernel: the identity, 1 in the centre.
                if *default == 0
                    && let Some(centre) = cells.get_mut(count / 2)
                {
                    *centre = 1;
                }
                FieldValue::Grid(cells)
            }
            ParamKind::Point { default } => FieldValue::Point(*default),
            ParamKind::Channel { default, .. } => FieldValue::Int(i64::try_from(*default).unwrap_or(0)),
            ParamKind::Text { default } => FieldValue::Text(default.clone()),
            ParamKind::OptionalNumber { default, .. } => FieldValue::Number((*default)?),
            ParamKind::Blend { modes, default, .. } => {
                let initial = default.as_deref().or_else(|| modes.first().map(|(entry, _)| entry.key.as_str()));
                FieldValue::Text(initial.unwrap_or_default().to_owned())
            }
            ParamKind::Pattern { default } => FieldValue::Text(default.clone()?),
            ParamKind::Files { open_files, .. } => path_list(open_files),
            ParamKind::Custom(row) => row.opens_with.clone()?,
            ParamKind::ReadOnlyText { .. } | ParamKind::Section => return None,
        })
    }

    /// Whether `value` fits this kind's own bounds. Use [`Param::accepts`] for a row's full acceptance policy,
    /// including its optional independent numeric range.
    pub fn fits(&self, value: &FieldValue) -> bool {
        let number = |value: &FieldValue| match value {
            FieldValue::Number(n) => Some(*n),
            FieldValue::Int(i) => Some(*i as f64),
            _ => None,
        };
        match (self, value) {
            (ParamKind::Range { min, max, .. }, v) => number(v).is_some_and(|n| n.is_finite() && n >= *min && n <= *max),
            (ParamKind::Angle { min, max, .. }, v) => number(v).is_some_and(|n| n.is_finite() && n >= *min && n <= *max),
            (ParamKind::Int { min, max, .. }, FieldValue::Int(i)) => min.is_none_or(|m| *i >= m) && max.is_none_or(|m| *i <= m),
            (ParamKind::Number { min, max, .. }, v) => {
                number(v).is_some_and(|n| n.is_finite() && min.is_none_or(|m| n >= m) && max.is_none_or(|m| n <= m))
            }
            (ParamKind::Bool { .. }, FieldValue::Bool(_)) => true,
            // A host's current value that the list lacks still shows, marked missing (the rows add it), but a saved or
            // set value fits only where the row offers it.
            (ParamKind::Choice { options, .. } | ParamKind::Radio { options, .. }, FieldValue::Text(id)) => {
                options.iter().any(|(option, _)| option == id)
            }
            (ParamKind::Color { alpha: None, .. }, FieldValue::Color(c)) => c.iter().all(|v| v.is_finite()),
            (ParamKind::Color { alpha: Some(_), .. }, FieldValue::Rgba([r, g, b, a])) => {
                [r, g, b].iter().all(|v| v.is_finite()) && (0.0..=1.0).contains(a)
            }
            (ParamKind::Grid { cells: count, .. }, FieldValue::Grid(cells)) => cells.len() == *count,
            (ParamKind::Point { .. }, FieldValue::Point(p)) => p.iter().all(|v| v.is_finite()),
            (ParamKind::Channel { names, .. }, FieldValue::Int(i)) => usize::try_from(*i).is_ok_and(|i| i < names.len()),
            (ParamKind::Text { .. }, FieldValue::Text(_)) => true,
            (ParamKind::OptionalNumber { min, max, .. }, v) => number(v).is_some_and(|n| n.is_finite() && n >= *min && n <= *max),
            // A custom row keeps whatever its `draw` writes.
            (ParamKind::Custom(_), _) => true,
            (ParamKind::Blend { modes, unlisted_label, .. }, FieldValue::Text(id)) => {
                unlisted_label.is_some() || modes.iter().any(|(entry, _)| entry.key == *id)
            }
            (ParamKind::Pattern { .. }, FieldValue::Text(_)) => true,
            (ParamKind::Files { .. }, v) => is_path_list(v),
            _ => false,
        }
    }
}

type CustomDraw = dyn Fn(&mut Ui, &mut DialogFields, &mut CustomContext) -> Response + Send + Sync;

/// A [`Param::custom`] row's set-time rule ([`Param::on_set`]).
pub(crate) type SetRule = fn(&mut DialogFields, &str, serde_json::Value) -> Result<(), String>;

/// What draws a [`ParamKind::Custom`] row: it gets the row's control cell, the form's values and the row's
/// [`CustomContext`], and returns the response the row label names. Besides the row's own key, `draw` may keep values
/// under its companion keys ([`Param::companions`]). Equal only to a clone of itself with the same value and companions.
#[derive(Clone)]
pub struct CustomRow {
    draw: Arc<CustomDraw>,
    /// The value the row's key opens with ([`Param::opens_with`]).
    opens_with: Option<FieldValue>,
    /// The other keys `draw` keeps values under.
    companions: Vec<String>,
    /// The rule a value set from outside the row goes through ([`Param::on_set`]).
    on_set: Option<SetRule>,
}

impl CustomRow {
    /// Wraps `draw`, which draws the row and edits the values it owns through the [`DialogFields`].
    pub fn new(draw: impl Fn(&mut Ui, &mut DialogFields, &mut CustomContext) -> Response + Send + Sync + 'static) -> Self {
        Self { draw: Arc::new(draw), opens_with: None, companions: Vec::new(), on_set: None }
    }

    /// Draws the row.
    pub(crate) fn draw(&self, ui: &mut Ui, fields: &mut DialogFields, context: &mut CustomContext) -> Response {
        (self.draw)(ui, fields, context)
    }

    /// Whether `key` is one of the row's companion keys.
    pub(crate) fn has_companion(&self, key: &str) -> bool {
        self.companions.iter().any(|companion| companion == key)
    }

    /// The rule a value set from outside the row goes through, if the row has one.
    pub(crate) fn on_set(&self) -> Option<SetRule> {
        self.on_set
    }
}

impl fmt::Debug for CustomRow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CustomRow").field("opens_with", &self.opens_with).field("companions", &self.companions).finish_non_exhaustive()
    }
}

impl PartialEq for CustomRow {
    fn eq(&self, other: &Self) -> bool {
        let same_rule = match (self.on_set, other.on_set) {
            (Some(a), Some(b)) => std::ptr::fn_addr_eq(a, b),
            (a, b) => a.is_none() && b.is_none(),
        };
        Arc::ptr_eq(&self.draw, &other.draw) && self.opens_with == other.opens_with && self.companions == other.companions && same_rule
    }
}

/// What a [`Param::custom`] row can ask of the host besides editing the values.
/// Unparsed text holds OK and Enter until the row can accept it.
#[non_exhaustive]
pub struct CustomContext {
    title: Label,
    prefix: Option<Arc<str>>,
    drawn: Option<DrawnColors>,
    request: Option<ColorRequest>,
    canvas: Option<egui::Id>,
    eyedropper: Option<EyedropperRequest>,
    sampling: bool,
    /// Whether an Escape ended sampling in the previous pass.
    sampling_ended: bool,
    /// The gesture steps the row's controls reported ([`CustomContext::gesture`]).
    gestures: Vec<Lifted>,
    /// The ids of the actions the row asked the host to run ([`CustomContext::request_action`]).
    actions: Vec<String>,
    action: Option<String>,
    unparsed: bool,
}

impl fmt::Debug for CustomContext {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CustomContext")
            .field("title", &self.title)
            .field("prefix", &self.prefix)
            .field("drawn", &self.drawn.is_some())
            .field("request", &self.request)
            .field("canvas", &self.canvas)
            .field("eyedropper", &self.eyedropper)
            .field("sampling", &self.sampling)
            .field("sampling_ended", &self.sampling_ended)
            .field("gestures", &self.gestures)
            .field("actions", &self.actions)
            .field("action", &self.action)
            .field("unparsed", &self.unparsed)
            .finish_non_exhaustive()
    }
}

/// One edit event of a custom row's control with its value erased.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Lifted {
    /// The gesture, `None` for a one-step set.
    pub(crate) id: Option<GestureId>,
    /// Where the gesture stands, `None` for a set.
    pub(crate) phase: Option<GesturePhase>,
    /// Why a cancel ended it.
    pub(crate) reason: Option<CancelReason>,
}

impl CustomContext {
    /// The color to draw in place of `color`, keeping its opacity. Draws `color` itself when the rows
    /// have no drawn color. Display only. Values and color requests keep their own colors. A custom
    /// row that paints a color of its own, a previewed one included, passes that color through here;
    /// a color it paints without this method is drawn as it is.
    pub fn drawn_color(&self, color: Srgba) -> Srgba {
        self.drawn_colors().map_or(color, |drawn| drawn(color).with_alpha(color.a))
    }

    /// The rows' display-only color mapping to pass to nested [`ParamRows::drawn_colors`](super::ParamRows::drawn_colors);
    /// `None` when the rows have none. The mapping may return another opacity than it is given:
    /// [`drawn_color`](Self::drawn_color) and nested color rows keep the color's own.
    pub fn drawn_colors(&self) -> Option<&DrawnColors> {
        self.drawn.as_ref()
    }

    /// The automation key `<prefix>.<field>` for a custom row's own control `field`; `None` when the dialog has no prefix.
    pub fn part_key(&self, field: &str) -> Option<Arc<str>> {
        self.prefix.as_deref().map(|prefix| crate::runtime::access::part_key(prefix, field))
    }

    /// The context of a row labelled `title`; `sampling_ended` says an Escape ended sampling in the previous pass.
    pub(crate) fn new(title: Label, canvas: Option<egui::Id>, sampling_ended: bool, prefix: Option<Arc<str>>, drawn: Option<DrawnColors>) -> Self {
        CustomContext {
            title,
            prefix,
            drawn,
            request: None,
            canvas,
            eyedropper: None,
            sampling: false,
            sampling_ended,
            gestures: Vec::new(),
            actions: Vec::new(),
            action: None,
            unparsed: false,
        }
    }

    /// Makes OK and Enter wait while a custom row holds text that does not parse.
    pub fn unparsed(&mut self, unparsed: bool) {
        self.unparsed |= unparsed;
    }

    /// Whether a custom row holds text that does not parse.
    pub(crate) fn is_unparsed(&self) -> bool {
        self.unparsed
    }

    /// The gesture steps the row reported, once.
    pub(crate) fn take_gestures(&mut self) -> Vec<Lifted> {
        std::mem::take(&mut self.gestures)
    }

    /// Asks the host to run the action `id`; the host takes this pass's requests once with
    /// `HostedParamDialog::take_actions` or `HostedParamDialog::take_action`.
    pub fn request_action(&mut self, id: impl Into<String>) {
        let id = id.into();
        self.actions.push(id.clone());
        self.action = Some(id);
    }

    /// The ids of the actions the row asked for, once.
    pub(crate) fn take_actions(&mut self) -> Vec<String> {
        std::mem::take(&mut self.actions)
    }

    /// Arms the host's eyedropper for the colour under `request.key`, as a colour row's dropper toggle does.
    pub fn arm_eyedropper(&mut self, request: EyedropperRequest) {
        self.eyedropper = Some(request);
    }

    /// Whether an Escape ended the row's sampling in the previous pass (the dialog claims Escape while a row samples).
    pub fn sampling_ended(&self) -> bool {
        self.sampling_ended
    }

    /// Whether the row's dropper samples now: `true` while the row wants canvas presses to pick colours.
    pub fn sampling(&mut self, on: bool) {
        self.sampling = on;
    }

    /// Hands a custom row's control events to the rows, which lift them as a value row's: each event's gesture id,
    /// phase and cancel reason, type-erased.
    pub fn gesture<T>(&mut self, events: &EditEvents<T>) {
        self.gestures.extend(events.iter().map(|event| Lifted {
            id: event.id(),
            phase: event.phase(),
            reason: match event {
                EditEvent::Cancel { reason, .. } => Some(*reason),
                _ => None,
            },
        }));
    }

    /// The canvas the dialog's rows work on (`ParamDialog::canvas`), when it has one.
    pub fn canvas(&self) -> Option<egui::Id> {
        self.canvas
    }

    /// Asks the host for its colour picker, open at `color` (the colour the row shows) and titled with the row's label;
    /// the host answers by writing the picked colour under `key`, which needs no row of its own. The request is
    /// reported once, as a colour row's press is (`ParamRowsOutput::pick_color`).
    pub fn pick_color(&mut self, key: &str, color: Srgba) {
        self.request = Some(ColorRequest::new(key, color).title(self.title.clone()));
    }

    /// The action the row asked for, once.
    pub(crate) fn take_action(&mut self) -> Option<String> {
        self.action.take()
    }

    /// The dropper the row armed, once.
    pub(crate) fn take_eyedropper(&mut self) -> Option<EyedropperRequest> {
        self.eyedropper.take()
    }

    /// Whether the row asked for canvas presses to pick colours.
    pub(crate) fn is_sampling(&self) -> bool {
        self.sampling
    }

    /// The colour request the row made, once.
    pub(crate) fn take_request(&mut self) -> Option<ColorRequest> {
        self.request.take()
    }
}

/// One unit of a number row with units ([`Param::number_with_units`]).
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct NumberUnit {
    /// What the form result carries as the chosen unit (`"ppi"`).
    pub id: String,
    /// The kind of unit the number is read and shown in. The units of one row have different kinds.
    pub kind: UnitKind,
    /// The name in the unit menu (`"pixels/inch"`).
    pub label: Label,
    /// How many base units one of this unit is: the base value is the shown value times `factor` (pixels/cm is `2.54`
    /// over a base of pixels/inch). Must be positive and finite.
    pub factor: f64,
}

impl NumberUnit {
    /// A unit `id` of `kind` named `label` that is `factor` base units.
    pub fn new(id: impl Into<String>, kind: UnitKind, label: impl Into<Label>, factor: f64) -> Self {
        Self { id: id.into(), kind, label: label.into(), factor }
    }
}

/// The option of a choice row that picks a colour, the key the colour is kept under and the picker's title
/// ([`Param::option_picks_color`]).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PicksColor {
    pub(crate) option: String,
    pub(crate) key: String,
    pub(crate) title: Label,
}

/// Options a row may carry beyond its kind.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct RowOptions {
    /// The button after a read-only row's text, as its action id and label ([`Param::action`]).
    action: Option<(String, Label)>,
    range_decimals: Option<u32>,
    /// Independent precision for typed range values, without adding a track step.
    pub(crate) range_typed_decimals: Option<usize>,
    /// Optional number-field bounds independent of a range row's physical slider track.
    pub(crate) numeric_range: Option<RangeInclusive<f64>>,
    pub(crate) truncated_range_display: Option<usize>,
    /// The step of a range row's slider and field ([`Param::step`]).
    range_step: Option<f64>,
    /// Typed values keep the range row's decimals instead of snapping to its step ([`Param::arrow_step`]).
    pub(crate) arrow_step: bool,
    pub(crate) popup_slider: bool,
    pub(crate) popup_slider_under_thumb: bool,
    pub(crate) popup_slider_close_on_enter: bool,
    pub(crate) popup_slider_escape_undoes_step: bool,
    /// A popup-slider row's Up and Down keys step from the typed text ([`Param::step_from_typed`]).
    pub(crate) step_from_typed: bool,
    pub(crate) dialog_step_keys: bool,
    randomize: bool,
    /// The value an int row takes when its text is emptied ([`Param::empty_value`]).
    empty_value: Option<i64>,
    eyedropper: bool,
    eyedropper_armed: bool,
    full_width: bool,
    hide_caption: bool,
    pub(crate) caption_icon: Option<IconId>,
    /// The caption is hidden only while each of these fields holds one of its values ([`Param::hide_caption_when`]).
    hide_caption_when: Vec<(String, Vec<FieldValue>)>,
    /// A radio row's options past this many scroll in a view this many options high ([`Param::options_scroll_after`]).
    options_scroll_after: Option<u32>,
    /// The row or section stands beside the one before it ([`Param::beside`]).
    beside: bool,
    /// The field pairs with the next one in its section ([`Param::beside_next`]).
    beside_next: bool,
    /// A range row's slider is short and its number field content-wide ([`Param::short_slider`]).
    short_slider: bool,
    /// A radio row's options stand in one row with no caption ([`Param::options_in_row`]).
    options_in_row: bool,
    /// A radio row's options stand in one row after its caption ([`Param::options_after_caption`]).
    options_after_caption: bool,
    /// A radio row's options stand in one row under its title ([`Param::options_under_caption`]).
    options_under_caption: bool,
    /// A check row's caption, before the box that keeps its own text ([`Param::check_caption`]).
    check_caption: Option<Label>,
    /// A radio row's options stand in a column with no caption, in a document dialog too ([`Param::stacked_options`]).
    stacked_options: bool,
    /// A radio row's options are keyed under the dialog's key, not the row's ([`Param::options_keyed_by_dialog`]).
    options_keyed_by_dialog: bool,
    /// The radio option or Bool row this row stands under ([`Param::under_option`], [`Param::under_row`]).
    under_option: Option<String>,
    not_remembered: bool,
    /// A free-text row's text is remembered ([`Param::remember_text`]).
    remember_text: bool,
    /// Whether a Browse button takes input ([`Param::browse_enabled`]); `None` takes it.
    browse_enabled: Option<bool>,
    /// The lines a multi-line text row shows.
    lines: Option<usize>,
    /// The most characters a text row takes ([`Param::max_chars`]).
    max_chars: Option<usize>,
    /// An optional UTF-16 insertion budget for a text row.
    max_utf16_units: Option<usize>,
    /// Whether a text row shows its text in the monospace face ([`Param::mono`]).
    mono: bool,
    /// Whether a text row selects its text when it takes the focus ([`Param::select_on_focus`]).
    select_on_focus: bool,
    /// The width a text row's field asks for, in characters ([`Param::field_chars`]).
    field_chars: Option<u16>,
    units: Option<UnitChoices>,
    /// The ids of the options a choice row shows disabled.
    disabled_options: Vec<String>,
    /// Why an option of `disabled_options` is disabled, by option id ([`Param::disabled_option`]).
    disabled_reasons: Vec<(String, Label)>,
    /// The description of an option of a choice or radio row, by option id ([`Param::option_description`]).
    option_descriptions: Vec<(String, Label)>,
    /// The icon of a choice row's option, by option id ([`Param::option_icon`]).
    option_icons: Vec<(String, IconSpec<'static>)>,
    /// The painter of a choice row's option pictures and their shape ([`Param::option_pictures`]).
    option_pictures: Option<OptionPictures>,
    /// The row's select has a search field.
    searchable: bool,
    /// The row's open list shows every option down to the screen's edge (`Select::lists_every_option`).
    lists_every_option: bool,
    /// A choice row leaves closed-field Enter to the enclosing form.
    choice_submits_on_enter: bool,
    /// The indexes of the options a choice row draws a separator before ([`Param::separated_at`]).
    separated_at: Vec<usize>,
    /// The option of a choice row that picks a colour ([`Param::option_picks_color`]).
    picks_color: Option<PicksColor>,
    /// The keys a change of the row's value removes ([`Param::resets`]).
    resets: Vec<String>,
    on_change: Option<ChangeHook>,
    /// A Range row's semantic edit target ([`Param::range_edit_target`]).
    range_edit_target: Option<egui::Id>,
    /// All text controls in a hosted row share its draft owner, including custom controls.
    draft_owner: Option<egui::Id>,
    /// The row takes input only while the number under the key is above the bound ([`Param::enabled_above`]).
    enabled_above: Option<(String, f64)>,
    /// The row takes input only while the values under the two keys differ ([`Param::enabled_when_differs`]).
    enabled_when_differs: Option<(String, String)>,
    /// The value the row shows while it is disabled ([`Param::disabled_value`]).
    disabled_value: Option<FieldValue>,
    /// A range row shows no value while it is disabled ([`Param::blank_when_disabled`]).
    pub(crate) blank_when_disabled: bool,
    /// How a section head draws ([`Param::group`], [`Param::section_check`]).
    head: Head,
    /// The row's label shows a reset dot ([`Param::resettable`]).
    resettable: bool,
    /// The label a footer row shows while on ([`Param::in_footer`]).
    footer_on: Option<Label>,
    /// The lengths a number or range row keeps and shows ([`Param::length`]).
    length: Option<LengthUnits>,
    /// The most decimals a length number row shows ([`Param::length_decimals`]).
    length_decimals: Option<usize>,
    /// The field key a length number row keeps its typed unit under ([`Param::keep_typed_unit`]).
    typed_unit_key: Option<String>,
    /// The codec a number row reads and writes with ([`Param::codec`]).
    codec: Option<NumberCodec>,
    /// The step arrows of a number row's field.
    step_arrows: Option<StepArrows>,
    /// A plain number row, a shared-unit number row or a popup slider row takes whole numbers only
    /// ([`Param::whole_only`]).
    whole_only: bool,
    /// A plain number row reports a typed fraction and text that is no number as invalid entries
    /// ([`Param::strict_whole`]).
    strict_whole: bool,
    /// An inline range row takes whole numbers only too ([`Param::whole_only_inline_range`]).
    whole_only_inline_range: bool,
    /// A range row writes a positive value with its plus sign ([`Param::explicit_plus`]).
    explicit_plus: bool,
    /// A number or range row takes no typed decimal separator ([`Param::refuse_typed_decimal`]).
    refuse_typed_decimal: bool,
    numeric_only: bool,
    refuse_letters: bool,
    unreadable_as: Option<f64>,
    clamp_quietly: bool,
    /// A drag on a plain number row's label scrubs its value ([`Param::scrub_by_label`]).
    scrub_by_label: bool,
    clamp_display: bool,
    alert_decimals: Option<usize>,
    /// A plain number row's range alert names its bounds without the unit ([`Param::alert_without_unit`]).
    alert_without_unit: bool,
    /// OK over the row's emptied text raises the invalid-entry alert ([`Param::alert_when_empty`]).
    alert_when_empty: bool,
    /// A number row writes every decimal of its step, zeros included ([`Param::keep_decimals`]).
    keep_decimals: bool,
    /// An uncaptioned read-only row is the dialog's content, not a note ([`Param::content_line`]).
    content_line: bool,
    /// The labelled marks of a range row's slider.
    marks: Vec<(f64, Label)>,
    /// A plain number row's arrow steps go from the value as it is ([`Param::step_keeps_decimals`]).
    step_keeps_decimals: bool,
    /// An inline range row's field steps from the value as it is too ([`Param::step_keeps_decimals_inline_range`]).
    step_keeps_decimals_inline_range: bool,
    /// The link the row's help button reports ([`Param::help_link`]).
    help_link: Option<String>,
    /// The row's access key and the character of its label it sits on ([`Param::access_key`]).
    access_key: Option<(char, Option<usize>)>,
}

/// How a section head draws: a fixed title, a disclosure over its rows, or a check box that switches its rows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Head {
    /// A title over a rule.
    #[default]
    Fixed,
    /// A title that opens and closes the rows.
    Group {
        /// Whether the disclosure starts open.
        open: bool,
    },
    /// A check box over the rows, which take input only while it is checked.
    Check,
    /// A divider line over the rows, with no title.
    Rule,
    /// The rows in a frame (the frame surface's border and corners), the title at the frame's top inside it.
    Frame,
    /// Nothing: the rows stand as the form's own, after the section before them ends.
    End,
}

impl RowOptions {
    /// Whether the field's label names it without drawing a caption, with `fields` as they are.
    pub(crate) fn hides_caption(&self, fields: &DialogFields) -> bool {
        self.hide_caption
            || (!self.hide_caption_when.is_empty()
                && self.hide_caption_when.iter().all(|(key, values)| fields.get(key).is_some_and(|held| values.contains(held))))
    }

    /// How many of a radio row's options show before the rest scroll ([`Param::options_scroll_after`]).
    pub(crate) fn options_scroll_after(&self) -> Option<u32> {
        self.options_scroll_after
    }

    /// Whether the row or section stands beside the one before it.
    pub(crate) fn beside(&self) -> bool {
        self.beside
    }

    /// How a section head draws.
    pub(crate) fn head(&self) -> Head {
        self.head
    }

    /// Whether the row's label shows a reset dot.
    pub(crate) fn resettable(&self) -> bool {
        self.resettable
    }

    /// The lengths a number row keeps and shows.
    pub(crate) fn length(&self) -> Option<LengthUnits> {
        self.length
    }

    /// The lengths a number row keeps and shows with `fields` as they are: a kept typed unit takes the place of the
    /// row's shown unit, and a bare number is then in it.
    pub(crate) fn length_in(&self, row_key: &str, fields: &DialogFields) -> Option<LengthUnits> {
        let mut lengths = self.length?;
        if let Some(kind) = self.typed_unit_key(row_key).and_then(|key| fields.text(key)).and_then(length_unit) {
            lengths.shown = kind;
            lengths.bare = None;
        }
        Some(lengths)
    }

    /// Whether the row's lengths convert to `kind`: the stored unit itself, or a pixel or length unit with a positive,
    /// finite size per inch on both sides (as `Units::length_scale` needs). A kept typed unit the row cannot convert
    /// would be recorded but never shown or read.
    fn converts_to(&self, kind: UnitKind) -> bool {
        let Some(lengths) = self.length else { return false };
        if kind == lengths.stored {
            return true;
        }
        let per_inch = |kind: UnitKind, points: f64| match kind {
            UnitKind::Pixels => Some(lengths.pixels_per_inch),
            kind => kind.per_inch(points),
        };
        let usable = |per: Option<f64>| per.is_some_and(|per| per.is_finite() && per > 0.0);
        let shown = per_inch(kind, UnitKind::POINTS_PER_INCH);
        let stored = per_inch(lengths.stored, lengths.stored_points_per_inch.unwrap_or(UnitKind::POINTS_PER_INCH));
        usable(shown) && usable(stored) && shown.zip(stored).is_some_and(|(shown, stored)| (shown / stored).is_finite() && shown / stored > 0.0)
    }

    /// The most decimals a length number row shows.
    pub(crate) fn length_decimals(&self) -> Option<usize> {
        self.length_decimals
    }

    /// The key a length number row keeps its typed unit under. A row without a [`length`](Param::length) has no unit to
    /// keep, a row with a [`codec`](Param::codec) reads a bare number with the codec, not in a kept unit, and a row with
    /// units of its own ([`Param::number_with_units`], [`Param::number_in_units`]) shows those: none of them has the
    /// key, so ownership, writes, automation and the shown unit all agree. The key was made from the row's key when
    /// the row opted in: a row whose `row_key` has changed since has no typed unit key, so the number and its unit
    /// never go by different names.
    pub(crate) fn typed_unit_key(&self, row_key: &str) -> Option<&str> {
        self.typed_unit_key
            .as_deref()
            .filter(|key| key.strip_suffix(".unit") == Some(row_key))
            .filter(|_| self.length.is_some() && self.codec.is_none() && self.units.is_none())
    }

    /// The codec a number row reads and writes with.
    pub(crate) fn codec(&self) -> Option<&NumberCodec> {
        self.codec.as_ref()
    }

    /// The step arrows of a number row's field.
    pub(crate) fn step_arrows(&self) -> Option<StepArrows> {
        self.step_arrows
    }

    /// Whether a plain number row, a shared-unit number row or a popup slider row takes whole numbers only.
    pub(crate) fn whole_only(&self) -> bool {
        self.whole_only
    }

    /// Whether a plain number row reports a typed fraction and text that is no number as invalid entries.
    pub(crate) fn strict_whole(&self) -> bool {
        self.strict_whole
    }

    /// Whether an inline range row takes whole numbers only.
    pub(crate) fn whole_only_inline_range(&self) -> bool {
        self.whole_only_inline_range
    }

    /// Whether a range row writes a positive value with its plus sign.
    pub(crate) fn explicit_plus(&self) -> bool {
        self.explicit_plus
    }

    /// Whether a number or range row ignores a typed decimal separator.
    pub(crate) fn refuses_typed_decimal(&self) -> bool {
        self.refuse_typed_decimal
    }

    /// Whether a number row writes every decimal of its step, zeros included.
    pub(crate) fn keeps_decimals(&self) -> bool {
        self.keep_decimals
    }

    /// Whether an uncaptioned read-only row is the dialog's content rather than a note.
    pub(crate) fn is_content_line(&self) -> bool {
        self.content_line
    }

    /// The labelled marks of a range row's slider.
    pub(crate) fn marks(&self) -> &[(f64, Label)] {
        &self.marks
    }

    /// The link the row's help button reports.
    pub(crate) fn help_link(&self) -> Option<&str> {
        self.help_link.as_deref()
    }
}

/// The units of a number row ([`Param::number_with_units`]).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct UnitChoices {
    units: Vec<NumberUnit>,
    /// The field key the chosen unit's id is stored under.
    key: String,
    initial: usize,
    /// The unit id is the value of another row (a choice row), not of a menu of this row.
    shared: bool,
}

/// The pixel or length unit whose serialized name is `id`, the form a [`Param::keep_typed_unit`] row keeps it in.
fn length_unit(id: &str) -> Option<UnitKind> {
    serde_json::from_value(id.into()).ok().filter(|kind| is_length(*kind))
}

fn is_length(kind: UnitKind) -> bool {
    kind == UnitKind::Pixels || kind.per_inch(UnitKind::POINTS_PER_INCH).is_some()
}

/// `kind` as [`length_unit`] reads it back; `None` for a kind that is no length, which a host's codec can report.
pub(crate) fn unit_value(kind: UnitKind) -> Option<FieldValue> {
    if !is_length(kind) {
        return None;
    }
    serde_json::to_value(kind).ok()?.as_str().map(|id| FieldValue::Text(id.to_owned()))
}

/// The value that holds `paths`: a list of text, the shape a [`Param::files`] row keeps its files in.
pub(crate) fn path_list(paths: &[PathBuf]) -> FieldValue {
    FieldValue::List(paths.iter().map(|path| FieldValue::Text(path.to_string_lossy().into_owned())).collect())
}

/// Whether `value` is a list of paths. An empty list stored and read back is a `Grid` of no cells.
fn is_path_list(value: &FieldValue) -> bool {
    match value {
        FieldValue::List(items) => items.iter().all(|item| matches!(item, FieldValue::Text(_))),
        FieldValue::Grid(cells) => cells.is_empty(),
        _ => false,
    }
}

/// Texts a row may carry beyond its label.
#[derive(Clone, Debug, Default, PartialEq)]
struct RowTexts {
    hint: Option<Label>,
    tooltip: Option<Tooltip>,
    /// The text after the number ([`Param::unit_label`]).
    unit: Option<Label>,
}

/// When a row takes input.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub enum Enable {
    /// Always.
    #[default]
    Always,
    /// Never.
    Off,
}

/// One row of a parameter form.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Param {
    /// The key in [`DialogFields`] and in the command the app runs (`"radius"`).
    pub key: String,
    /// The label without its colon (`"Radius"`).
    pub label: Label,
    /// Which control edits the value, and its default.
    pub kind: ParamKind,
    /// Shown after the number (`px`, `%`, `°`); formats through the locale.
    pub unit: Option<UnitKind>,
    /// Whether the row may take input, subject to its conditions.
    pub enable: Enable,
    /// The row is shown only while every condition holds: `fields[key]` equals the value, or one of the values
    /// ([`Param::visible_when`]). A hidden row takes no space; its value stays in the fields and in the result.
    pub visible_when: Vec<(String, Vec<FieldValue>)>,
    /// The row takes input only while every condition holds.
    pub enabled_when: Vec<(String, Vec<FieldValue>)>,
    /// Whether the row is shown at all, whatever the values ([`Param::shown`]): what decides it lies outside the
    /// values, such as what a host's job found. A hidden row takes no space; its value stays in the fields and in the
    /// result.
    pub shown: bool,
    /// A Browse button after a [`ParamKind::Text`] field.
    pub browse: Option<PathKind>,
    /// The hint and tooltip, boxed so rows without them stay small.
    texts: Option<Box<RowTexts>>,
    /// The named options, boxed for the same reason.
    options: Option<Box<RowOptions>>,
}

/// A rule run after a changed value drops its dependent keys.
pub(crate) type ChangeRule = fn(&mut DialogFields);

#[derive(Clone, Copy, Debug)]
struct ChangeHook(ChangeRule);

impl PartialEq for ChangeHook {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::fn_addr_eq(self.0, other.0)
    }
}

type PaintOption = dyn Fn(&str, &ContentPainterCx, Rect) + Send + Sync;

/// The pictures of a choice row's options ([`Param::option_pictures`]). Equal only to a clone of itself.
#[derive(Clone)]
pub(crate) struct OptionPictures {
    /// The width of each picture as a multiple of its height.
    pub(crate) aspect: ThumbAspect,
    /// Paints the picture of the option with the id into the rect.
    pub(crate) paint: Arc<PaintOption>,
}

impl fmt::Debug for OptionPictures {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OptionPictures").field("aspect", &self.aspect).finish_non_exhaustive()
    }
}

impl PartialEq for OptionPictures {
    fn eq(&self, other: &Self) -> bool {
        self.aspect == other.aspect && Arc::ptr_eq(&self.paint, &other.paint)
    }
}

impl Param {
    /// Identifies the semantic target of a Range row's edits. A changed key retires pending text and held
    /// slider input even when the bound number stays equal; the row keeps its control identity and focus.
    /// Combines with the dialog's Undo/Redo revision. Other row kinds ignore this Range-only option.
    #[must_use]
    pub fn range_edit_target(mut self, key: impl egui::AsIdSalt) -> Self {
        self.options.get_or_insert_default().range_edit_target = Some(crate::runtime::memory::unique(key));
        self
    }

    /// The stable draft owner of a hosted parameter row.
    pub(crate) fn draft_owner(dialog: egui::Id, key: &str) -> egui::Id {
        dialog.with(("param", key))
    }

    /// Attributes every text control drawn by this row to its hosted identity.
    pub(crate) fn own_drafts(&mut self, dialog: egui::Id) {
        self.options.get_or_insert_default().draft_owner = Some(Self::draft_owner(dialog, &self.key));
    }

    /// The draft owner attributed to this row's text controls, when hosted.
    pub(crate) fn owned_drafts(&self) -> Option<egui::Id> {
        self.options.as_deref().and_then(|options| options.draft_owner)
    }

    /// Runs a row under its draft owner without changing the component ids of its controls.
    pub(crate) fn with_draft_owner<R>(&self, ui: &mut Ui, draw: impl FnOnce(&mut Ui) -> R) -> R {
        match self.owned_drafts() {
            Some(owner) => {
                let ctx = ui.ctx().clone();
                crate::contract::with_draft_owner(&ctx, owner, || draw(ui))
            }
            None => draw(ui),
        }
    }

    /// Whether an external field names this row or one of its editable companions.
    pub(crate) fn owns_field(&self, key: &str) -> bool {
        self.key == key
            || self.unit_key() == Some(key)
            || self.picked_color_key() == Some(key)
            || matches!(&self.kind, ParamKind::Custom(row) if row.has_companion(key))
    }

    /// A row with the field `key`, the `label` and the control `kind`.
    pub fn new(key: impl Into<String>, label: impl Into<Label>, kind: ParamKind) -> Self {
        Self {
            key: key.into(),
            label: label.into(),
            kind,
            unit: None,
            enable: Enable::Always,
            visible_when: Vec::new(),
            enabled_when: Vec::new(),
            shown: true,
            browse: None,
            texts: None,
            options: None,
        }
    }

    /// Runs the rule after a changed value drops its reset keys for user, automation and host edits.
    #[must_use]
    pub fn on_change(mut self, rule: fn(&mut DialogFields)) -> Self {
        self.options.get_or_insert_default().on_change = Some(ChangeHook(rule));
        self
    }

    /// Drops reset keys and runs the rule when the row's value changed; a whole number held as an int or a number is the same.
    pub(crate) fn changed(&self, before: Option<&FieldValue>, fields: &mut DialogFields) {
        let unchanged = match (fields.get(&self.key), before) {
            (Some(now), Some(before)) => now.same_as(before),
            (now, before) => now == before,
        };
        if unchanged {
            return;
        }
        if let Some(options) = self.options.as_deref() {
            for key in &options.resets {
                fields.remove(key);
            }
            if let Some(ChangeHook(rule)) = options.on_change {
                rule(fields);
            }
        }
    }

    /// Indents the row under the preceding Bool row `key`, keeping its own enable conditions.
    #[must_use]
    pub fn under_row(self, key: impl Into<String>) -> Self {
        self.under_option(key)
    }

    /// A row of files or one folder: a [`ParamKind::Files`] list the user fills with Browse.
    pub fn files(key: impl Into<String>, label: impl Into<Label>) -> Param {
        let key = key.into();
        let kind = ParamKind::Files { folder_mode: false, request: PickRequest::open_many(key.clone()), open_files: Vec::new() };
        Self::new(key, label, kind)
    }

    /// Whether a [`Param::files`] row picks one folder instead of files.
    #[must_use]
    pub fn folder_mode(mut self, on: bool) -> Self {
        if let ParamKind::Files { folder_mode, .. } = &mut self.kind {
            *folder_mode = on;
        }
        self
    }

    /// The paths of the documents already open, which a [`Param::files`] row offers to add.
    #[must_use]
    pub fn open_files(mut self, paths: Vec<PathBuf>) -> Self {
        if let ParamKind::Files { open_files, .. } = &mut self.kind {
            *open_files = paths;
        }
        self
    }

    /// Shows the options `ids` of a choice row disabled.
    #[must_use]
    pub fn disabled_options(mut self, ids: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.options.get_or_insert_default().disabled_options = ids.into_iter().map(Into::into).collect();
        self
    }

    /// Whether the option `id` of a choice row takes a pick.
    pub fn option_enabled(&self, id: &str) -> bool {
        self.options.as_deref().is_none_or(|options| !options.disabled_options.iter().any(|disabled| disabled == id))
    }

    /// Shows `text` as the description of the option `id` of a choice or radio row.
    #[must_use]
    pub fn option_description(mut self, id: impl Into<String>, text: impl Into<Label>) -> Self {
        keyed_value(&mut self.options.get_or_insert_default().option_descriptions, id.into(), text.into());
        self
    }

    /// Shows `icon` before the label of the choice option `id`. The icon does not change the option's stored value. A row
    /// with [pictures](Param::option_pictures) shows them instead.
    #[must_use]
    pub fn option_icon(mut self, id: impl Into<String>, icon: impl Into<IconSpec<'static>>) -> Self {
        keyed_value(&mut self.options.get_or_insert_default().option_icons, id.into(), icon.into());
        self
    }

    /// Draws a picture before the label of every option of a choice row, in the open list and on the closed field, as
    /// wide as `aspect` makes it. `paint` gets the option's id and the rect to paint into, and leaves the rect empty for
    /// an id it has no picture for (the row also asks for a current value the list lacks). It runs in every pass that
    /// shows the picture, so a costly one is kept in a texture store. The pictures change neither the options' names nor
    /// the stored value. They take the place of the row's [option icons](Param::option_icon). A second call replaces the
    /// first.
    #[must_use]
    pub fn option_pictures(mut self, aspect: ThumbAspect, paint: impl Fn(&str, &ContentPainterCx, Rect) + Send + Sync + 'static) -> Self {
        self.options.get_or_insert_default().option_pictures = Some(OptionPictures { aspect, paint: Arc::new(paint) });
        self
    }

    /// Shows the option `id` disabled, with `reason` as its tooltip. It joins the options
    /// [`disabled_options`](Param::disabled_options) lists, so automation refuses it as it refuses those.
    #[must_use]
    pub fn disabled_option(mut self, id: impl Into<String>, reason: impl Into<Label>) -> Self {
        let options = self.options.get_or_insert_default();
        let id = id.into();
        if !options.disabled_options.contains(&id) {
            options.disabled_options.push(id.clone());
        }
        keyed_value(&mut options.disabled_reasons, id, reason.into());
        self
    }

    /// Makes the option `id` of a choice row pick a colour, as a "Color…" entry does: every committed pick of it, also
    /// while it is the chosen option, chooses it and asks the host for its colour picker titled `title`, open at the
    /// colour held under `key` (black while none is). The host answers by writing the picked colour under `key`, which
    /// needs no row of its own: the dialog shows no swatch for it, automation sets it as `[r, g, b]` while this row
    /// takes input, and a remembering dialog keeps it with the choice. Choosing the option through automation asks for
    /// no picker. A row has one such option; a second call replaces the first.
    #[must_use]
    pub fn option_picks_color(mut self, id: impl Into<String>, key: impl Into<String>, title: impl Into<Label>) -> Self {
        self.options.get_or_insert_default().picks_color = Some(PicksColor { option: id.into(), key: key.into(), title: title.into() });
        self
    }

    /// The colour option of a choice row, while it has one ([`option_picks_color`](Param::option_picks_color)).
    pub(crate) fn picks_color(&self) -> Option<&PicksColor> {
        self.options.as_deref()?.picks_color.as_ref()
    }

    /// The key the row's colour option keeps its colour under, while it has one.
    pub(crate) fn picked_color_key(&self) -> Option<&str> {
        self.picks_color().map(|picks| picks.key.as_str())
    }

    /// The description of the option `id` of a choice or radio row ([`option_description`](Param::option_description)).
    pub(crate) fn option_description_text(&self, id: &str) -> Option<&Label> {
        self.options.as_deref()?.option_descriptions.iter().find(|(held, _)| held == id).map(|(_, text)| text)
    }

    /// The icon of the option `id` of a choice row ([`option_icon`](Param::option_icon)); a row with
    /// [pictures](Param::option_pictures) shows them instead.
    pub(crate) fn icon_of_option(&self, id: &str) -> Option<&IconSpec<'static>> {
        let options = self.options.as_deref().filter(|options| options.option_pictures.is_none())?;
        options.option_icons.iter().find(|(held, _)| held == id).map(|(_, icon)| icon)
    }

    /// Why the option `id` is disabled, while it is ([`disabled_option`](Param::disabled_option)).
    pub(crate) fn disabled_reason(&self, id: &str) -> Option<&Label> {
        if self.option_enabled(id) {
            return None;
        }
        self.options.as_deref()?.disabled_reasons.iter().find(|(held, _)| held == id).map(|(_, reason)| reason)
    }

    /// The row never takes input: it is shown disabled.
    #[must_use]
    pub fn disabled(mut self) -> Self {
        self.enable = Enable::Off;
        self
    }

    /// Gives a choice row's select a search field.
    #[must_use]
    pub fn searchable(mut self) -> Self {
        self.options.get_or_insert_default().searchable = true;
        self
    }

    /// A choice row's open list shows every option down to the screen's edge, past the dropdown's share of the window
    /// (`Select::lists_every_option`): a short list of standard values that reads as a whole (FilmCraft's Timebase).
    #[must_use]
    pub fn lists_every_option(mut self) -> Self {
        self.options.get_or_insert_default().lists_every_option = true;
        self
    }

    /// Leaves Enter on a closed `Choice` or `Blend` row to the enclosing form's default action. Off by
    /// default: Enter opens the list. Space and Alt+Down still open it; Enter in the open popup
    /// chooses its highlighted entry without submitting the form. Other row kinds are unchanged.
    #[must_use]
    pub fn choice_submits_on_enter(mut self, on: bool) -> Self {
        self.options.get_or_insert_default().choice_submits_on_enter = on;
        self
    }

    /// Draws a separator line before the option at `index` in a choice row's open list, between two groups of options
    /// (standard and custom paper sizes). Repeat the call for each group start. An `index` of 0, or past the last
    /// option, draws nothing: a separator sits between options.
    #[must_use]
    pub fn separated_at(mut self, index: usize) -> Self {
        let separated = &mut self.options.get_or_insert_default().separated_at;
        if !separated.contains(&index) {
            separated.push(index);
        }
        self
    }

    /// The keys of the rows that depend on this one (Match Color's source layer on its source document): changing this
    /// row's value to a different one, through the row, automation (`set_param_field`) or a host answer, removes them,
    /// so those rows start over from their default. Setting the value it holds keeps them.
    #[must_use]
    pub fn resets(mut self, keys: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.options.get_or_insert_default().resets.extend(keys.into_iter().map(Into::into));
        self
    }

    /// Adds a condition: the row takes input only while `fields[key]` equals one of `values` and every other enable
    /// condition holds; otherwise it is shown disabled.
    #[must_use]
    pub fn enabled_when_in(mut self, key: impl Into<String>, values: impl IntoIterator<Item = impl Into<FieldValue>>) -> Self {
        self.enabled_when.push((key.into(), values.into_iter().map(Into::into).collect()));
        self
    }

    /// [`enabled_when_in`](Param::enabled_when_in), named for a condition added to others. A missing field does not
    /// satisfy it.
    #[must_use]
    pub fn and_enabled_when_in(self, key: impl Into<String>, values: impl IntoIterator<Item = impl Into<FieldValue>>) -> Self {
        self.enabled_when_in(key, values)
    }

    /// The row takes input only while the number `fields[key]` is above `bound` (an int reads as a number); otherwise
    /// it is shown disabled.
    #[must_use]
    pub fn enabled_above(mut self, key: impl Into<String>, bound: f64) -> Self {
        self.options.get_or_insert_default().enabled_above = Some((key.into(), bound));
        self
    }

    /// The row takes input only while `fields[a]` and `fields[b]` differ (for two switches: exactly one is on);
    /// otherwise it is shown disabled.
    #[must_use]
    pub fn enabled_when_differs(mut self, a: impl Into<String>, b: impl Into<String>) -> Self {
        self.options.get_or_insert_default().enabled_when_differs = Some((a.into(), b.into()));
        self
    }

    /// The value the row shows while it is disabled, in place of its own.
    #[must_use]
    pub fn disabled_value(mut self, value: impl Into<FieldValue>) -> Self {
        self.options.get_or_insert_default().disabled_value = Some(value.into());
        self
    }

    /// A [`ParamKind::Range`] row with its slider in the form shows an empty number field and no slider thumb while it
    /// is disabled. It keeps its value, which it shows once enabled. Other rows are unchanged.
    #[must_use]
    pub fn blank_when_disabled(mut self) -> Self {
        self.options.get_or_insert_default().blank_when_disabled = true;
        self
    }

    /// A [`Param::custom`] row's set-time rule: `set` runs for the row's key and its companions when a value is set
    /// from outside the row (automation), and may change other fields or refuse the value. Other rows ignore it.
    ///
    /// `set` gets the fields, the key being set and the incoming value, and writes in place of the row's default
    /// write; an `Err` refuses the value and is the refusal's message.
    #[must_use]
    pub fn on_set(mut self, set: fn(&mut DialogFields, &str, serde_json::Value) -> Result<(), String>) -> Param {
        if let ParamKind::Custom(row) = &mut self.kind {
            row.on_set = Some(set);
        }
        self
    }

    /// A bare number row: a [`ParamKind::Number`] open on both sides. Bound it with [`Param::bounds`].
    pub fn number(key: impl Into<String>, label: impl Into<Label>, default: f64, step: f64, decimals: u32) -> Self {
        Self::new(key, label, ParamKind::number(None, None, default, step, decimals))
    }

    /// Bounds a [`ParamKind::Number`] row (`None`: open on that side); other kinds are unchanged.
    #[must_use]
    pub fn bounds(mut self, lo: Option<f64>, hi: Option<f64>) -> Self {
        if let ParamKind::Number { min, max, .. } = &mut self.kind {
            (*min, *max) = (lo, hi);
        }
        self
    }

    /// A row the host draws. `draw` gets the control cell, the form's values and the row's [`CustomContext`] (to ask
    /// for the host's colour picker); the row label names the response it returns. Nothing of the row is remembered;
    /// it opens with no value unless [`opens_with`](Param::opens_with) gives one. `draw` reads and writes the
    /// [`DialogFields`] under its key and the keys [`companions`](Param::companions) declares; automation
    /// (`set_json_field`) sets any of those keys to a JSON value, kept as [`FieldValue::Json`] (`null` removes it).
    /// A row with text that does not parse calls [`CustomContext::unparsed`] to hold OK and Enter.
    pub fn custom(
        key: impl Into<String>,
        label: impl Into<Label>,
        draw: impl Fn(&mut Ui, &mut DialogFields, &mut CustomContext) -> Response + Send + Sync + 'static,
    ) -> Self {
        Self::new(key, label, ParamKind::Custom(CustomRow::new(draw)))
    }

    /// The value a [`Param::custom`] row's key opens with, as another row opens with its default. Other rows ignore it.
    #[must_use]
    pub fn opens_with(mut self, value: impl Into<FieldValue>) -> Self {
        if let ParamKind::Custom(row) = &mut self.kind {
            row.opens_with = Some(value.into());
        }
        self
    }

    /// The other keys a [`Param::custom`] row keeps values under (Color Lookup's `file` beside its `lut`), so automation
    /// sets them as it sets the row's own key. Other rows ignore it.
    #[must_use]
    pub fn companions(mut self, keys: impl IntoIterator<Item = impl Into<String>>) -> Self {
        if let ParamKind::Custom(row) = &mut self.kind {
            row.companions.extend(keys.into_iter().map(Into::into));
        }
        self
    }

    /// A row of read-only `text` beside the label, wrapped to the form's width: the user can select and copy it, and
    /// Tab passes over it. It has no value, so nothing is remembered or in the result. With
    /// [`full_width`](Param::full_width) it has no label and spans the form (a note over the rows).
    pub fn read_only_text(key: impl Into<String>, label: impl Into<Label>, text: impl Into<Label>) -> Self {
        Self::new(key, label, ParamKind::ReadOnlyText { text: text.into() })
    }

    /// An uncaptioned line of read-only `text` that is the dialog's content (a question, a report's line, a detected
    /// value): body text across the form from the row's start, where an uncaptioned [`read_only_text`](Param::read_only_text)
    /// under `FormLook::Plain` is a note, muted and in the caption role.
    pub fn content_line(key: impl Into<String>, text: impl Into<Label>) -> Self {
        let mut param = Self::read_only_text(key, "", text);
        param.options.get_or_insert_default().content_line = true;
        param
    }

    /// A section heading: the label as the title of a section whose body is the rows that follow, up to the next
    /// section. It has no value and no control.
    pub fn section(label: impl Into<Label>) -> Self {
        let label = label.into();
        Self::new(format!("section:{}", label.as_str()), label, ParamKind::Section)
    }

    /// A section head that is a check box: it holds a `Bool` under `key`, and its rows take input only while it is
    /// checked.
    pub fn section_check(key: impl Into<String>, label: impl Into<Label>, default: bool) -> Self {
        let mut head = Self::new(key, label, ParamKind::Bool { default });
        head.options.get_or_insert_default().head = Head::Check;
        head
    }

    /// A section head that is a divider line with no title: it sets the rows that follow, up to the next section, apart
    /// from those before it (production's line over Paste Attributes' Scale Attribute Times). `key` tells two of them
    /// in one form apart.
    pub fn separator(key: impl Into<String>) -> Self {
        let mut head = Self::new(key, "", ParamKind::Section);
        head.options.get_or_insert_default().head = Head::Rule;
        head
    }

    /// A framed group: the rows that follow, up to the next section, stand in a frame drawn from the frame surface's
    /// border and corner tokens, with `label` as the frame's title inside its top (production's group boxes in
    /// FilmCraft's multi-camera dialogs). An empty `label` draws the frame with no title.
    pub fn framed(label: impl Into<Label>) -> Self {
        let mut head = Self::section(label);
        head.options.get_or_insert_default().head = Head::Frame;
        head
    }

    /// Ends the section before it: the rows that follow, up to the next section, stand as the form's own rows, with
    /// no title, line or frame (the rows after a [`Param::framed`] group). `key` tells two of them in one form apart.
    pub fn section_end(key: impl Into<String>) -> Self {
        let mut head = Self::new(key, "", ParamKind::Section);
        head.options.get_or_insert_default().head = Head::End;
        head
    }

    /// A section head whose title is a disclosure, open by default: its rows hide while it is closed and keep their
    /// values.
    pub fn group(label: impl Into<Label>) -> Self {
        let mut head = Self::section(label);
        head.options.get_or_insert_default().head = Head::Group { open: true };
        head
    }

    /// Binds the row's control to the value's reset (`Bind::given(value).reset(default)`) and shows the label's reset
    /// dot while the value differs from the default.
    #[must_use]
    pub fn resettable(mut self) -> Self {
        self.options.get_or_insert_default().resettable = true;
        self
    }

    /// On a [`Param::group`]: whether its disclosure starts open (the default is open).
    #[must_use]
    pub fn initially_open(mut self, on: bool) -> Self {
        if let Some(Head::Group { open }) = self.options.as_deref_mut().map(|options| &mut options.head) {
            *open = on;
        }
        self
    }

    /// Draws a `Bool` row as a footer button that shows the row's label while off and `on_label` while on; a press
    /// flips the value and the dialog stays open.
    #[must_use]
    pub fn in_footer(mut self, on_label: impl Into<Label>) -> Self {
        self.options.get_or_insert_default().footer_on = Some(on_label.into());
        self
    }

    /// The row or section stands beside the one before it; the pair falls under when the form lacks room. A custom
    /// row beside its section's rows spans its width, as [`full_width`](Param::full_width) does.
    #[must_use]
    pub fn beside(mut self) -> Self {
        let custom = matches!(self.kind, ParamKind::Custom(_));
        let options = self.options.get_or_insert_default();
        options.beside = true;
        options.full_width |= custom;
        self
    }

    /// Draws a `Number` or `Range` row as a length: the stored unit in the binding, the range and a range row's
    /// slider, the shown unit in the field. If the conversion is unavailable, the field uses the stored unit.
    #[must_use]
    pub fn length(mut self, lengths: LengthUnits) -> Self {
        self.options.get_or_insert_default().length = Some(lengths);
        self
    }

    /// The most decimals a `Number` row with a [`length`](Param::length) shows, without trailing zeros, in place of its
    /// shown unit's own. The value keeps what was typed. A row with a [`codec`](Param::codec) shows the codec's decimals.
    /// Other rows are unchanged, as is a row with units of its own ([`Param::number_with_units`],
    /// [`Param::number_in_units`]).
    #[must_use]
    pub fn length_decimals(mut self, places: usize) -> Self {
        self.options.get_or_insert_default().length_decimals = Some(places);
        self
    }

    /// A unit typed into a `Number` row with a [`length`](Param::length) stays in the field once the entry is
    /// committed: the row shows its value in that unit from then on and reads a bare number in it. The value stays in
    /// the stored unit. The unit is kept under [`Param::unit_key`] (`"{key}.unit"`) as the [`UnitKind`]'s serialized
    /// name (`"inches"`); until one is typed or set there, the row shows its lengths' own unit. The row's step and
    /// [`unit_label`](Param::unit_label) go with that own unit: while the field shows another, the arrows step by that
    /// unit's [`UnitKind::step`] (by one on a [`whole_only`](Param::whole_only) row) after its symbol. A row without a
    /// [`length`](Param::length), or with a [`codec`](Param::codec) (which reads a bare number its own way), keeps no
    /// unit and has no unit key, and neither has a row whose key is changed after this call (call it last). Automation
    /// sets only a unit the row's lengths convert to. Units of the row's own come first: a [`Param::number_with_units`] or
    /// [`Param::number_in_units`] row keeps no typed unit, and its unit key is as without this call. Other rows are
    /// unchanged.
    #[must_use]
    pub fn keep_typed_unit(mut self) -> Self {
        if matches!(self.kind, ParamKind::Number { .. }) {
            self.options.get_or_insert_default().typed_unit_key = Some(format!("{}.unit", self.key));
        }
        self
    }

    /// Sets the codec of a `Number` row, or of a `Range` row with a popup slider.
    #[must_use]
    pub fn codec(mut self, codec: NumberCodec) -> Self {
        self.options.get_or_insert_default().codec = Some(codec);
        self
    }

    /// Passes `arrows` to the `Number` row's field.
    #[must_use]
    pub fn step_arrows(mut self, arrows: StepArrows) -> Self {
        self.options.get_or_insert_default().step_arrows = Some(arrows);
        self
    }

    /// Limits plain number-row insertions to decimal digits, the locale decimal mark and minus. The parser is unchanged.
    #[must_use]
    pub fn numeric_only(mut self) -> Self {
        self.options.get_or_insert_default().numeric_only = true;
        self
    }

    /// Limits plain number-row insertions to decimal digits, the locale decimal mark and `+ - * /`: letters are refused,
    /// typed arithmetic such as `100/2` still reads. The parser is unchanged.
    #[must_use]
    pub fn refuse_letters(mut self) -> Self {
        self.options.get_or_insert_default().refuse_letters = true;
        self
    }

    /// Text a plain number row cannot read as a number, empty text included, shows the field invalid while it is typed
    /// and is `value` once the field is left or OK or Enter answers the dialog, which it does not hold back
    /// (`NumberField::unreadable_as`). With [`refuse_letters`](Self::refuse_letters) both `.` and `,` still type;
    /// a number with the one the locale does not write is unreadable, also before three digits. `value` is committed
    /// as it is, also when it lies outside the row's bounds or is not whole: no range hold or alert applies to it.
    #[must_use]
    pub fn unreadable_as(mut self, value: f64) -> Self {
        self.options.get_or_insert_default().unreadable_as = Some(value);
        self
    }

    /// A number typed past a plain number row's bounds is held to them without the range alert, so the Enter that
    /// commits it also answers the dialog, also in a [`whole_only`](Self::whole_only) row. A fraction that such a row
    /// rounds is still reported, and the Enter that commits it still waits for the alert.
    #[must_use]
    pub fn clamp_quietly(mut self) -> Self {
        self.options.get_or_insert_default().clamp_quietly = true;
        self
    }

    /// A drag on a plain number row's label scrubs its value by the row's step, as a range row with a popup slider does.
    #[must_use]
    pub fn scrub_by_label(mut self) -> Self {
        self.options.get_or_insert_default().scrub_by_label = true;
        self
    }

    /// Shows a plain number row held to its bounds, retaining an untouched stored value in the result.
    #[must_use]
    pub fn clamp_display(mut self) -> Self {
        self.options.get_or_insert_default().clamp_display = true;
        self
    }

    /// Writes a plain number row's range-alert bounds with exactly these decimal places (at most twelve).
    #[must_use]
    pub fn alert_decimals(mut self, places: usize) -> Self {
        self.options.get_or_insert_default().alert_decimals = Some(places.min(12));
        self
    }

    /// Writes a plain number row's range-alert bounds as bare numbers ("between 1 and 100"), without the row's unit,
    /// which stays beside the field.
    #[must_use]
    pub fn alert_without_unit(mut self) -> Self {
        self.options.get_or_insert_default().alert_without_unit = true;
        self
    }

    /// OK over this row's emptied text keeps the dialog open: the row has its value from before the edit back, and the
    /// host gets the "Invalid numeric entry" alert
    /// ([`HostedParamDialog::take_range_alert`](super::HostedParamDialog::take_range_alert)). It applies to OK clicked
    /// or pressed with Enter, and to an extra button that accepts the values (one that closes the dialog without being
    /// a Cancel), which gets no answer then either; a field left in another way (Tab, a press elsewhere, Cancel) puts
    /// its value back silently, as every row does without this. Range rows take it, with or without a popup slider. A
    /// close guard set through [`ParamDialog::shaped`](super::ParamDialog::shaped) replaces the one this uses: when it
    /// lets the pick close the dialog, the dialog answers with the restored values and raises no alert.
    #[must_use]
    pub fn alert_when_empty(mut self) -> Self {
        self.options.get_or_insert_default().alert_when_empty = true;
        self
    }

    /// The row takes whole numbers only (`NumberField::whole_only`): a typed number with a fraction commits rounded to
    /// the nearest whole number with the range alert
    /// ([`HostedParamDialog::take_range_alert`](super::HostedParamDialog::take_range_alert)), and the Enter that
    /// commits it leaves the dialog open, as one past the range does in such a row.
    ///
    /// It applies to a plain number row, to a number row shown in a shared unit ([`Param::number_in_units`]) and to a
    /// range row with a popup slider. A popup slider row also steps and snaps by whole shown units: a step of its own
    /// is kept only when it is whole in the shown unit, otherwise the row steps by one. A range row without a popup
    /// slider (an inline `SliderField`) and a row with a unit menu of its own ([`Param::number_with_units`]) do not
    /// take it; [`Param::whole_only_inline_range`] is the option an inline range row takes.
    #[must_use]
    pub fn whole_only(mut self) -> Self {
        self.options.get_or_insert_default().whole_only = true;
        self
    }

    /// A plain number row takes whole numbers only and answers what is not one with the invalid-entry alert, where
    /// [`Param::whole_only`] rounds a fraction with the range alert. Other rows do not take it.
    ///
    /// - A typed number with a fraction commits cut to its whole number (12.5 keeps 12,
    ///   `NumberField::invalid_fractions`).
    /// - Text that is no number puts the value from before the edit back (`NumberField::invalid_entries`), also when a
    ///   number in that text was applied while it was typed.
    ///
    /// Either is reported in [`ParamRowsOutput::invalid_entry`](super::ParamRowsOutput::invalid_entry), and a hosted
    /// dialog words it as the invalid-entry alert over the row's whole-number range
    /// ([`HostedParamDialog::take_range_alert`](super::HostedParamDialog::take_range_alert)), however the field was
    /// left; the Enter that commits such an entry leaves the dialog open. A number past the range is clamped with
    /// the range alert, as in every row. [`Param::alert_decimals`] and [`Param::alert_without_unit`] word both alerts.
    ///
    /// On a row with a [`length`](Param::length), a number typed with a unit the row converts ("1 cm" in a row of
    /// pixels) commits as the nearest whole number of the shown unit with no alert, unless that lies past the range.
    #[must_use]
    pub fn strict_whole(mut self) -> Self {
        self.options.get_or_insert_default().strict_whole = true;
        self
    }

    /// [`Param::whole_only`] for an inline range row (a `SliderField`) as well, which `whole_only` alone leaves as it
    /// is: a typed number with a fraction commits rounded to the nearest whole number with the range alert, and the
    /// Enter that commits it leaves the dialog open. The slider and the steps are unchanged
    /// (`SliderField::whole_only`). Other rows take it as `whole_only`. The whole numbers are the shown unit's, and the
    /// row still stores at its step and decimals: on a length row shown in another unit than it stores, give the row
    /// decimals that hold a whole shown value, or use a popup slider row, which keeps one by itself.
    #[must_use]
    pub fn whole_only_inline_range(mut self) -> Self {
        let options = self.options.get_or_insert_default();
        options.whole_only = true;
        options.whole_only_inline_range = true;
        self
    }

    /// A range row writes a positive value with its plus sign ("+12"), and zero and negative values as usual: a signed
    /// shift such as a hue, saturation or lightness change. An inline range row's field and its popup slider row's
    /// field show it alike (`SliderField::explicit_plus`, `NumberField::explicit_plus`); other rows do not take it.
    #[must_use]
    pub fn explicit_plus(mut self) -> Self {
        self.options.get_or_insert_default().explicit_plus = true;
        self
    }

    /// A number or range row ignores a typed ".", "," or the Arabic decimal separator
    /// (`NumberField::refuse_typed_decimal`), so typing 1.5 leaves 15.
    /// A pasted fraction keeps its separator, so with [`Param::whole_only`] it still rounds on commit with the range
    /// alert. Not implied by `whole_only`: a whole-only row without this takes the typed separator and rounds it. It
    /// applies to a plain number row, one shown in a shared unit ([`Param::number_in_units`]), a row with a unit
    /// menu of its own ([`Param::number_with_units`], through `UnitSelect::refuse_typed_decimal`) and a range row, with
    /// or without a popup slider. A unit-menu row refuses the typed separator but still ignores [`Param::whole_only`],
    /// so a pasted fraction there is not rounded.
    #[must_use]
    pub fn refuse_typed_decimal(mut self) -> Self {
        self.options.get_or_insert_default().refuse_typed_decimal = true;
        self
    }

    /// For a [`ParamKind::Number`] row: in an app whose fields write their step's decimals
    /// ([`NumberPrecision::Stepped`](crate::text::NumberPrecision::Stepped)), the row writes each of them, zeros
    /// included ("0.0 dB" by tenths), where a form's number rows otherwise trim their trailing zeros ("0 dB").
    #[must_use]
    pub fn keep_decimals(mut self) -> Self {
        self.options.get_or_insert_default().keep_decimals = true;
        self
    }

    /// Passes labelled `marks` to the `Range` row's slider.
    #[must_use]
    pub fn marks_labelled<L: Into<Label>>(mut self, marks: impl IntoIterator<Item = (f64, L)>) -> Self {
        self.options.get_or_insert_default().marks = marks.into_iter().map(|(at, label)| (at, label.into())).collect();
        self
    }

    /// Draws a decorative icon before the visible field caption. The caption still names the control.
    #[must_use]
    pub fn caption_icon(mut self, icon: IconId) -> Self {
        self.options.get_or_insert_default().caption_icon = Some(icon);
        self
    }

    /// Adds an icon button after the row's control that reports `link` as the help link; a press opens nothing.
    #[must_use]
    pub fn help_link(mut self, link: impl Into<String>) -> Self {
        self.options.get_or_insert_default().help_link = Some(link.into());
        self
    }

    /// Whether the row starts a section: a section head, or a check head ([`Param::section_check`]).
    pub(crate) fn is_head(&self) -> bool {
        // A section head and a check head are the two rows that open a section.
        matches!(self.kind, ParamKind::Section) || matches!(self.options.as_deref(), Some(options) if options.head == Head::Check)
    }

    /// A number row with a unit menu after the field. `base` is the value in base units; the field shows
    /// `base / factor` of the chosen unit, and an edit stores `shown * factor`. The first of `units` is chosen at
    /// first (see [`Param::default_unit`]).
    ///
    /// The result holds the base-unit value under the row's key and the chosen unit's [`id`](NumberUnit::id) as text
    /// under [`Param::unit_key`] (`"{key}.unit"`). [`Param::bounds`] are in base units. Both keys are remembered with
    /// the form.
    pub fn number_with_units(key: impl Into<String>, label: impl Into<Label>, base: f64, step: f64, decimals: u32, units: Vec<NumberUnit>) -> Self {
        let key = key.into();
        let mut param = Self::number(key.clone(), label, base, step, decimals);
        param.options.get_or_insert_default().units = Some(UnitChoices { units, key: format!("{key}.unit"), initial: 0, shared: false });
        param
    }

    /// A number row shown in the unit another row chooses: `units_key` is the key of a choice row whose options are the
    /// ids of `units`, so several number rows follow one menu. The value and its conversion are those of
    /// [`Param::number_with_units`]; the row draws no unit menu of its own and stores no unit key.
    pub fn number_in_units(
        key: impl Into<String>,
        label: impl Into<Label>,
        base: f64,
        step: f64,
        decimals: u32,
        units_key: impl Into<String>,
        units: Vec<NumberUnit>,
    ) -> Self {
        let mut param = Self::number(key, label, base, step, decimals);
        param.options.get_or_insert_default().units = Some(UnitChoices { units, key: units_key.into(), initial: 0, shared: true });
        param
    }

    /// The unit of a [`Param::number_with_units`] row that is chosen when the form opens; an id the row does not have
    /// leaves the first.
    #[must_use]
    pub fn default_unit(mut self, id: &str) -> Self {
        if let Some(choices) = self.options.get_or_insert_default().units.as_mut()
            && let Some(at) = choices.units.iter().position(|unit| unit.id == id)
        {
            choices.initial = at;
        }
        self
    }

    /// The key a [`Param::number_with_units`] row stores its chosen unit's id under, and a
    /// [`Param::keep_typed_unit`] row with a length, no codec and no units of its own its typed unit: `"{key}.unit"`.
    pub fn unit_key(&self) -> Option<&str> {
        let options = self.options.as_deref()?;
        options.units.as_ref().filter(|units| !units.shared).map(|units| units.key.as_str()).or_else(|| options.typed_unit_key(&self.key))
    }

    /// The row is shown only while `fields[key]` equals `value`, as [`enabled_when`](Param::enabled_when) enables it;
    /// otherwise it takes no space. Its value stays in the fields and in the result.
    #[must_use]
    pub fn visible_when(self, key: impl Into<String>, value: impl Into<FieldValue>) -> Self {
        self.visible_when_in(key, [value])
    }

    /// The row is shown only while `fields[key]` is one of `values`, besides the conditions it already has; the
    /// one-value case is [`visible_when`](Param::visible_when).
    #[must_use]
    pub fn visible_when_in(mut self, key: impl Into<String>, values: impl IntoIterator<Item = impl Into<FieldValue>>) -> Self {
        self.visible_when.push((key.into(), values.into_iter().map(Into::into).collect()));
        self
    }

    /// Whether the row is shown at all; a hidden row takes no space, as one whose
    /// [`visible_when`](Param::visible_when) fails. For what the values do not decide; a
    /// [`HostedParamDialog`](super::HostedParamDialog) host sets it between passes with
    /// [`set_param_shown`](super::HostedParamDialog::set_param_shown).
    #[must_use]
    pub fn shown(mut self, shown: bool) -> Self {
        self.shown = shown;
        self
    }

    /// The row takes input only while `fields[key]` equals `value`; otherwise it is shown disabled. The one-value case
    /// of [`enabled_when_in`](Param::enabled_when_in).
    #[must_use]
    pub fn enabled_when(self, key: impl Into<String>, value: impl Into<FieldValue>) -> Self {
        self.enabled_when_in(key, [value])
    }

    /// A Browse button after the field of a [`ParamKind::Text`] row. The press comes back as
    /// `ParamRowsOutput::path`.
    #[must_use]
    pub fn browse(mut self, kind: PathKind) -> Self {
        self.browse = Some(kind);
        self
    }

    /// A button labelled `label` after the text of a [`ParamKind::ReadOnlyText`] row, which asks the host to run the
    /// action `id` (`ParamRowsOutput::action`, `HostedParamDialog::take_action`), as a custom row's
    /// `request_action` does: the button that computes the text the row shows (a Calculate beside a size). Other
    /// kinds are unchanged.
    #[must_use]
    pub fn action(mut self, id: impl Into<String>, label: impl Into<Label>) -> Self {
        self.options.get_or_insert_default().action = Some((id.into(), label.into()));
        self
    }

    /// The action button after a read-only row's text ([`Param::action`]).
    pub(crate) fn row_action(&self) -> Option<&(String, Label)> {
        self.options.as_deref().and_then(|options| options.action.as_ref())
    }

    /// The text shown while a [`ParamKind::Text`] field is empty; other kinds are unchanged.
    #[must_use]
    pub fn hint(mut self, text: impl Into<Label>) -> Self {
        self.texts.get_or_insert_default().hint = Some(text.into());
        self
    }

    /// The most characters a [`ParamKind::Text`] row takes: the field limits its input and `accepts` refuses longer text.
    #[must_use]
    pub fn max_chars(mut self, chars: usize) -> Self {
        self.options.get_or_insert_default().max_chars = Some(chars);
        self
    }

    /// The UTF-16 code-unit budget of a text row, including its editable field when it has Browse.
    /// The field limits insertions and `accepts` refuses longer text; host picker answers are never truncated into another path.
    #[must_use]
    pub fn max_utf16_units(mut self, units: usize) -> Self {
        self.options.get_or_insert_default().max_utf16_units = Some(units);
        self
    }

    /// Shows a [`ParamKind::Text`] row's text in the monospace face.
    #[must_use]
    pub fn mono(mut self) -> Self {
        self.options.get_or_insert_default().mono = true;
        self
    }

    /// A [`ParamKind::Text`] row selects its whole text when it takes the focus, so typing replaces it (a Rename
    /// dialog opening on the name); by default the caret goes to the end. Other kinds are unchanged.
    #[must_use]
    pub fn select_on_focus(mut self) -> Self {
        self.options.get_or_insert_default().select_on_focus = true;
        self
    }

    /// The width of a [`ParamKind::Text`] row's field, in characters (`TextField::width_chars`): the field asks for
    /// `chars` times the width of a `0` in its face instead of the field length, so one row of a form can be wider or
    /// narrower than the others (a watermark's text against a short name). A row that lacks room still narrows it.
    /// `0` keeps the field length; other kinds, and a text row with a Browse button, are unchanged.
    #[must_use]
    pub fn field_chars(mut self, chars: u16) -> Self {
        self.options.get_or_insert_default().field_chars = (chars > 0).then_some(chars);
        self
    }

    /// The row's access key, on Windows and Linux: while the form is in the top modal dialog, Alt with `letter` moves
    /// the focus to the row's control (a radio group's selected option, as Tab arrives), and a Bool row's check box
    /// also toggles (a mixed one becomes checked). The key is an ASCII letter or digit; any other character gives the
    /// row no key and no underline. The row's caption, or a check box's text, underlines the first character that
    /// types the letter while Alt is held, in a radio row's heading too (the default, inline and under-caption
    /// layouts), except a caption hidden with [`hide_caption`](Param::hide_caption) or a radio row with no name:
    /// those show no underline, and the key still works. A stacked slider row underlines its own caption. Rows that share a letter
    /// take the press in turn: it reaches the first row with the letter after the focused row, else the first with
    /// it. In a tabbed dialog the shared rows and the shown tab's rows take the turns together, in the order shown; the
    /// rows of separate [`ParamRows`](super::ParamRows) groups an app shows itself do not, so it keeps their letters
    /// apart. A hidden, disabled, read-only or locked row (under an unticked section head), a row of a read-only form or
    /// of a form outside the top modal dialog, and a row with no control to focus take none, and show and report no
    /// key. On macOS, where Option types characters, the row has none.
    #[must_use]
    pub fn access_key(mut self, letter: char) -> Self {
        self.options.get_or_insert_default().access_key = Some((letter, None));
        self
    }

    /// [`access_key`](Param::access_key), underlined on the character `at` of the label, counted in characters from
    /// 0: the letter where it is not the first that types it ("clipping" in "Use previous layer to create clipping
    /// mask"). A translated label whose character there does not type the letter underlines its first that does.
    #[must_use]
    pub fn access_key_at(mut self, letter: char, at: usize) -> Self {
        self.options.get_or_insert_default().access_key = Some((letter, Some(at)));
        self
    }

    /// The row's access key and the character of its label it sits on ([`Param::access_key`]).
    pub(crate) fn access(&self) -> Option<(char, Option<usize>)> {
        self.options.as_deref().and_then(|options| options.access_key)
    }

    /// Hover text for the whole row, label and control, of any kind.
    #[must_use]
    pub fn tooltip(mut self, text: impl Into<Tooltip>) -> Self {
        self.texts.get_or_insert_default().tooltip = Some(text.into());
        self
    }

    /// The most digits shown after the decimal mark on a [`ParamKind::OptionalNumber`] or [`ParamKind::Range`] row
    /// (`0` for an integer); other kinds are unchanged. A Range row with more [`typed_decimals`](Self::typed_decimals)
    /// shows up to those, so an exact endpoint reads whole. A Range row stores its value rounded to these digits, and `0`
    /// stores a [`FieldValue::Int`], or a [`FieldValue::Number`] where an `i64` cannot hold the value. A row with an
    /// [`arrow_step`](Self::arrow_step) keeps exact endpoints, including fractional endpoints when `places` is zero. A
    /// whole-only length popup with different stored and shown units retains the precision needed to represent a whole
    /// value in the shown unit.
    #[must_use]
    pub fn decimals(mut self, places: u32) -> Self {
        match &mut self.kind {
            ParamKind::OptionalNumber { decimals, .. } => *decimals = places,
            ParamKind::Range { .. } => self.options.get_or_insert_default().range_decimals = Some(places),
            _ => {}
        }
        self
    }

    /// Keeps a range row's typed values at `places` decimal places without changing its slider's stops or its
    /// arrow, wheel and scrub steps. The field commits the value when editing ends. Other row kinds are unchanged.
    /// Displayed precision is capped at twelve places, as on the native number field. A row's [`decimals`](Self::decimals)
    /// still sets the precision it stores; use this option alone to keep fractional values independently of the step.
    /// A length row applies these places in its shown unit, keeping its unit parser and step.
    #[must_use]
    pub fn typed_decimals(mut self, places: usize) -> Self {
        if matches!(self.kind, ParamKind::Range { .. }) {
            self.options.get_or_insert_default().range_typed_decimals = Some(places);
        }
        self
    }

    /// Cuts a range row's displayed decimals toward zero, leaving stored defaults, steps and typed-value rules unchanged.
    #[must_use]
    pub fn truncated_range_display(mut self, places: usize) -> Self {
        if matches!(self.kind, ParamKind::Range { .. }) {
            self.options.get_or_insert_default().truncated_range_display = Some(places.min(12));
        }
        self
    }

    /// The step of a [`ParamKind::Range`] row, as `SliderField::step`: the slider and the field move by `step` on arrow
    /// keys, the wheel and a scrub, and drags, clicks on the track and typed values snap to it. It takes the place of
    /// the step [`decimals`](Param::decimals) implies; the stored value is still rounded to those decimals. A step that
    /// is not finite and positive leaves the row's step as it was; other kinds are unchanged.
    #[must_use]
    pub fn step(mut self, step: f64) -> Self {
        if matches!(self.kind, ParamKind::Range { .. }) && step.is_finite() && step > 0.0 {
            let options = self.options.get_or_insert_default();
            options.range_step = Some(step);
            options.arrow_step = false;
        }
        self
    }

    /// The step of a [`ParamKind::Range`] row's arrow keys, wheel and scrub, as [`step`](Param::step), without snapping
    /// typed values to it: a typed value keeps the row's [`decimals`](Param::decimals), or the step's when the row sets
    /// none, and the field shows them; on a [`length`](Param::length) row a typed value is converted to the stored unit
    /// and rounded to the row's decimals when it sets them. A row that keeps three decimals with an arrow step of 0.1
    /// takes a typed 35.264 as it is, and Up moves it to the next tenth, 35.3, then on by 0.1. The field's wheel and
    /// scrub add to the current value, keeping exact endpoints and rounding interior values when the row sets decimals.
    /// On a slider row Alt with an arrow key moves by a tenth of the step where the field shows it.
    /// On a [`popup_slider`](Param::popup_slider) row Alt with an arrow key opens
    /// or closes the slider. Alt with the wheel uses a tenth of the step, rounded to any decimals the row sets, or the
    /// whole step when that tenth is less than the row's last decimal place.
    /// The slider's track still uses the step grid. Typed values commit when the field does, as they do on a row with
    /// a step. An arrow step replaces a step that [`step`](Param::step) set,
    /// and a later `step` replaces it. A step that is not finite and positive leaves the row as it was; other kinds are
    /// unchanged. An arrow step that needs more decimals than the row sets is rounded to them, and is at least the
    /// row's last decimal place: 0.15 on a row that keeps one decimal moves by 0.2. On a `length` row it is not
    /// rounded, only held to at least that place.
    #[must_use]
    pub fn arrow_step(mut self, step: f64) -> Self {
        if matches!(self.kind, ParamKind::Range { .. }) && step.is_finite() && step > 0.0 {
            let options = self.options.get_or_insert_default();
            options.range_step = Some(step);
            options.arrow_step = true;
        }
        self
    }

    /// Bounds of a Range row's number field, independent of its slider's track bounds. These bounds also apply to
    /// automation and remembered values. Without this opt-in the field keeps the track's bounds.
    ///
    /// Both bounds must be finite and contain the full slider track; otherwise the row is unchanged. Other kinds
    /// are unchanged. Values beyond the track remain editable in the number field, while the slider's thumb rests
    /// at its nearer end until the slider is edited. On a row with an [`arrow_step`](Self::arrow_step), a slider edit
    /// whose rounding to the row's decimals passes the track's end stores that end. A row without a step of its own
    /// keeps the step its track implies: a hundredth on a track 10 wide or less, else 1.
    #[must_use]
    pub fn numeric_range(mut self, range: RangeInclusive<f64>) -> Self {
        if let ParamKind::Range { min, max, .. } = &self.kind
            && range.start().is_finite()
            && range.end().is_finite()
            && range.contains(min)
            && range.contains(max)
        {
            self.options.get_or_insert_default().numeric_range = Some(range);
        }
        self
    }

    /// Shows a Range row's slider in a linear popup opened from the number field.
    #[must_use]
    pub fn popup_slider(mut self) -> Self {
        self.options.get_or_insert_default().popup_slider = true;
        self
    }

    /// Shows the popup slider as an unframed strip, with its opening thumb under the field's chevron.
    #[must_use]
    pub fn popup_slider_under_thumb(mut self) -> Self {
        let options = self.options.get_or_insert_default();
        options.popup_slider = true;
        options.popup_slider_under_thumb = true;
        self
    }

    /// Makes Enter close this row's open slider popup and return to its number field.
    /// Use with [`Self::popup_slider`]. Enter still reaches the form while the popup is closed.
    #[must_use]
    pub fn popup_slider_close_on_enter(mut self) -> Self {
        self.options.get_or_insert_default().popup_slider_close_on_enter = true;
        self
    }

    /// Makes Escape in this row's open slider popup close it and put back only the value from before the slider's
    /// last drag or arrow step; with no step since it opened the value stays. Use with [`Self::popup_slider`].
    #[must_use]
    pub fn popup_slider_escape_undoes_step(mut self) -> Self {
        self.options.get_or_insert_default().popup_slider_escape_undoes_step = true;
        self
    }

    /// On a [`popup_slider`](Param::popup_slider) row, Up and Down pressed over typed, uncommitted text step from the
    /// typed number (from blank for an empty field, from the applied value for text that is no number), and the whole
    /// text is selected after each step, as `NumberField::step_from_typed`; other rows are unchanged.
    #[must_use]
    pub fn step_from_typed(mut self) -> Self {
        self.options.get_or_insert_default().step_from_typed = true;
        self
    }

    /// Popup-range number rows use additive arrow steps (Shift ten, Alt/Ctrl one), no Page stepping, and
    /// Alt+Down steps instead of opening the popup. Other row kinds and existing callers are unchanged.
    pub fn dialog_step_keys(mut self) -> Self {
        self.options.get_or_insert_default().dialog_step_keys = true;
        self
    }

    /// An arrow key on a plain [`number`](Param::number) row adds or takes away its step from the value as it is
    /// (`NumberField::step_keeps_decimals`): with a step of 100, 101 goes up to 201 and 12.5 to 112.5, where the row
    /// otherwise goes to the next multiple of the step first. A Page key, or Shift with an arrow, does so by ten steps. The
    /// row's bounds still hold. The sum is rounded as the field's is, to nine decimals or to the step's own where it has
    /// more. Other row kinds are unchanged; [`Param::step_keeps_decimals_inline_range`] is the option an inline range
    /// row takes.
    #[must_use]
    pub fn step_keeps_decimals(mut self) -> Self {
        self.options.get_or_insert_default().step_keeps_decimals = true;
        self
    }

    /// [`Param::step_keeps_decimals`] for an inline range row (a `SliderField`, beside its label or stacked) as well,
    /// which `step_keeps_decimals` alone leaves as it is: an arrow key in the row's number field adds or takes away
    /// the row's step from the value as it is, and a Page key, or Shift with an arrow, ten steps
    /// (`SliderField::step_keeps_decimals`). On a row with two [`decimals`](Param::decimals), Shift+Up takes 0.01 to
    /// 0.11, where the row otherwise goes to the next multiple of ten steps first, 0.1. The row's range still holds,
    /// and the row stores the sum at its decimals, as it stores every value. The slider's own keys, a drag on it and
    /// typed values are unchanged. Other rows take it as `step_keeps_decimals`, so a range row with a
    /// [`popup_slider`](Param::popup_slider) is unchanged.
    #[must_use]
    pub fn step_keeps_decimals_inline_range(mut self) -> Self {
        let options = self.options.get_or_insert_default();
        options.step_keeps_decimals = true;
        options.step_keeps_decimals_inline_range = true;
        self
    }

    /// A Random button after the field of a [`ParamKind::Int`] row (a seed): it sets a random value within the row's
    /// bounds (an open side is `0` or `i32::MAX`); other kinds are unchanged.
    #[must_use]
    pub fn randomize(mut self) -> Self {
        self.options.get_or_insert_default().randomize = true;
        self
    }

    /// The value a [`ParamKind::Int`] row takes when its text is emptied and the field is left, as a field whose empty
    /// text counts as a number does (a starting serial number whose empty field is 0). A value past the row's range
    /// is held to it, as a typed value is. Without it an emptied field keeps the row's value. Other kinds are
    /// unchanged.
    #[must_use]
    pub fn empty_value(mut self, value: i64) -> Self {
        self.options.get_or_insert_default().empty_value = Some(value);
        self
    }

    /// A pipette toggle after the colour control of a [`ParamKind::Color`] row. A press comes back as
    /// `ParamRowsOutput::eyedropper`, and the host arms or disarms its own dropper from it; other kinds are
    /// unchanged.
    #[must_use]
    pub fn eyedropper(mut self) -> Self {
        self.options.get_or_insert_default().eyedropper = true;
        self
    }

    /// Arms the [`eyedropper`](Param::eyedropper) toggle of a colour row when `armed` becomes true (it opens armed if
    /// it starts true) and disarms it when it becomes false. Only one row is armed at a time. Rows without an
    /// eyedropper are unchanged.
    #[must_use]
    pub fn armed(mut self, armed: bool) -> Self {
        self.options.get_or_insert_default().eyedropper_armed = armed;
        self
    }

    /// For a [`Param::custom`] or [`Param::read_only_text`] row: no label, and the body spans the width of the form;
    /// other kinds are unchanged.
    #[must_use]
    pub fn full_width(mut self) -> Self {
        self.options.get_or_insert_default().full_width = true;
        self
    }

    /// For a field with a side caption, hides the caption while keeping the row label as its accessible name.
    /// Resettable fields keep their caption and reset dot. Separate headings, radio groups and stacked sliders
    /// keep their own captions.
    #[must_use]
    pub fn hide_caption(mut self) -> Self {
        self.options.get_or_insert_default().hide_caption = true;
        self
    }

    /// For a [`ParamKind::Radio`] row of options in a column: the options stand in a view `rows` options high and the
    /// rest scroll in it, so a long list (production's Interpret Footage colour spaces) keeps the dialog its size
    /// instead of growing it down the window. Other kinds and options in a row are unchanged.
    #[must_use]
    pub fn options_scroll_after(mut self, rows: u32) -> Self {
        self.options.get_or_insert_default().options_scroll_after = Some(rows);
        self
    }

    /// [`hide_caption`](Param::hide_caption) only while `fields[key]` equals `value`, as
    /// [`visible_when`](Param::visible_when) shows a row: one field that is a bare criterion in one mode of a form and a
    /// captioned field in another (production's Find, whose text has no caption beside the project's criteria and
    /// "Find:" in the timeline's).
    #[must_use]
    pub fn hide_caption_when(mut self, key: impl Into<String>, value: impl Into<FieldValue>) -> Self {
        self.options.get_or_insert_default().hide_caption_when.push((key.into(), vec![value.into()]));
        self
    }

    /// For a [`ParamKind::Range`] row: the slider asks for a short field's length and the number field is as wide as
    /// its widest value, so the row takes its content's width rather than the form's (production's Opacity). Other
    /// kinds and a popup slider are unchanged.
    #[must_use]
    pub fn short_slider(mut self) -> Self {
        self.options.get_or_insert_default().short_slider = true;
        self
    }

    /// For a [`ParamKind::Radio`] row: the options stand side by side in one row, with no caption over them; the label
    /// still names the group for assistive technology, and stands beside the options where the form's captions share a
    /// column (`ParamDialog::caption_column`). Other kinds are unchanged.
    #[must_use]
    pub fn options_in_row(mut self) -> Self {
        self.options.get_or_insert_default().options_in_row = true;
        self
    }

    /// For a [`ParamKind::Radio`] row: the options stand side by side in one row after the row's caption, as a field's
    /// control does; where the rows share a label column, the caption stands in it and the options in the control
    /// column (production's AAF export Audio: and Sample Rate:). Other kinds are unchanged.
    #[must_use]
    pub fn options_after_caption(mut self) -> Self {
        self.options.get_or_insert_default().options_after_caption = true;
        self
    }

    /// For a [`ParamKind::Radio`] row: the options stand side by side in one row under the row's title, as a group
    /// title stands over its options (production's Create Multi-Camera Source Sequence: Audio and Camera Names). Other
    /// kinds are unchanged.
    #[must_use]
    pub fn options_under_caption(mut self) -> Self {
        self.options.get_or_insert_default().options_under_caption = true;
        self
    }

    /// For a [`ParamKind::Bool`] row: `caption` names the row as a field's caption does, and the check box after it
    /// keeps the row's label as its own text; where the rows share a label column, the caption stands in it
    /// (production's AAF export Rendering: before Trim audio files). Other kinds are unchanged.
    #[must_use]
    pub fn check_caption(mut self, caption: impl Into<Label>) -> Self {
        self.options.get_or_insert_default().check_caption = Some(caption.into());
        self
    }

    /// For a [`ParamKind::Radio`] row: the options stand in a column with no caption over or beside them, in a document
    /// dialog too (production's Split); the label still names the group for assistive technology. Other kinds are
    /// unchanged.
    #[must_use]
    pub fn stacked_options(mut self) -> Self {
        self.options.get_or_insert_default().stacked_options = true;
        self
    }

    /// For a [`ParamKind::Radio`] row: each option is keyed `<dialog key>.<option id>` instead of
    /// `<dialog key>.<row id>.<option id>`, for a dialog whose options name the rows under them (production's Audio
    /// Gain: `audioGain.normalizeMax` beside its field `audioGain.normalizeMax.value`). Other kinds are unchanged.
    #[must_use]
    pub fn options_keyed_by_dialog(mut self) -> Self {
        self.options.get_or_insert_default().options_keyed_by_dialog = true;
        self
    }

    /// The row belongs to the option `id` of the radio row it follows: it stands under that option, one indent step in
    /// (production's Pages per file under Number of pages), or right after the option, with no caption of its own,
    /// when the radio row's options stand in a row ([`options_in_row`](Param::options_in_row); production's colour
    /// well after From colour). With [`beside_previous`](Param::beside_previous) it stands right after its option's
    /// label in stacked options too (production's Audio Gain amounts). Only the rows that directly follow a radio row
    /// nest; elsewhere the mark is ignored.
    #[must_use]
    pub fn under_option(mut self, id: impl Into<String>) -> Self {
        self.options.get_or_insert_default().under_option = Some(id.into());
        self
    }

    /// The option of the radio row before this one that the row stands under ([`under_option`](Param::under_option)).
    pub(crate) fn nested_under(&self) -> Option<&str> {
        self.options.as_deref()?.under_option.as_deref()
    }

    /// The row stands on the same line as the row before it (production's Font, Size, Underline and Colour on one
    /// line), wrapping to the next line when the form is too narrow. The first row of a form or group ignores it.
    #[must_use]
    pub fn beside_previous(mut self) -> Self {
        self.options.get_or_insert_default().beside = true;
        self
    }

    /// A [`ParamKind::Text`] row without a Browse button edits multi-line text in a field `lines` lines tall: Enter
    /// inserts a line break and the dialog's default button leaves it to the field. `lines` below 2 keeps a
    /// single-line field, whose Enter answers the default button. Other kinds are unchanged.
    #[must_use]
    pub fn multiline(mut self, lines: usize) -> Self {
        self.options.get_or_insert_default().lines = Some(lines);
        self
    }

    /// Includes a text row in this form's remembered values. Text is otherwise excluded, so document-specific
    /// names and paths do not leak into unrelated openings. `not_remembered` still takes precedence.
    #[must_use]
    pub fn remember_text(mut self) -> Self {
        self.options.get_or_insert_default().remember_text = true;
        self
    }

    pub(crate) fn remembers_text(&self) -> bool {
        self.option().remember_text && matches!(self.kind, ParamKind::Text { .. })
    }

    /// Leaves the row out of the remembered values: a choice that refers to something in the document (a depth
    /// channel, a menu of open documents) opens from its default every time.
    #[must_use]
    pub fn not_remembered(mut self) -> Self {
        self.options.get_or_insert_default().not_remembered = true;
        self
    }

    /// [`Param::remember_text`] under the name the port's callers use: a name the user types again each time (a file
    /// name pattern) opens with the last one.
    #[must_use]
    pub fn remembered_text(self) -> Self {
        self.remember_text()
    }

    /// Whether the row's Browse button ([`Param::browse`]) takes input: off, it shows disabled, as when the host has no
    /// file picker to open.
    #[must_use]
    pub fn browse_enabled(mut self, enabled: bool) -> Self {
        self.options.get_or_insert_default().browse_enabled = Some(enabled);
        self
    }

    pub(super) fn browse_takes_input(&self) -> bool {
        self.options.as_deref().and_then(|options| options.browse_enabled).unwrap_or(true)
    }

    /// Pairs this field with the next one in its section, wrapping when they cannot fit together.
    /// If only one is visible, it keeps the content width it takes in a pair.
    /// In a form whose captions share a column, a check box that leads the pair starts in the control column, and one
    /// after another row stands right after it.
    #[must_use]
    pub fn beside_next(mut self) -> Self {
        self.options.get_or_insert_default().beside_next = true;
        self
    }

    pub(super) fn pairs_with_next(&self) -> bool {
        self.option().beside_next
    }

    /// Sets the unit shown after the number.
    #[must_use]
    pub fn unit(mut self, unit: UnitKind) -> Self {
        self.unit = Some(unit);
        self
    }

    /// Text shown after the number of a number, int, optional-number or range row in place of the symbol of its
    /// [`unit`](Self::unit), for a quantity no [`UnitKind`] names (`kbps`, `MB`). The host passes it in the user's
    /// language. Typed text is still read by the row's `unit`, or as a plain number without one.
    #[must_use]
    pub fn unit_label(mut self, text: impl Into<Label>) -> Self {
        self.texts.get_or_insert_default().unit = Some(text.into());
        self
    }

    /// Parses the registry notation into a list, labels from the keys in Title Case with two fixed names (`cellSize`
    /// is `Cell Size`, `bpc` is `Black Point Compensation`;
    /// `{"radius":0.1..1000=1,"method":"spin|zoom","monochromatic":bool,"seed":u32=0}`). Apps with their own command
    /// registry build [`Param`]s directly.
    pub fn parse_list(spec: &str) -> Vec<Param> {
        parse::list(spec)
    }

    /// The value the row opens with: its kind's default, stored by the same rule as an edit (a Range row's
    /// [`decimals`](Param::decimals)).
    pub(crate) fn default_value(&self) -> Option<FieldValue> {
        match self.kind {
            ParamKind::Range { default, .. } => Some(self.range_value(default)),
            _ => self.kind.default_value(),
        }
    }

    /// Store a Range value at the row's decimals, keeping arrow-step rows within their exact stored bounds.
    pub(crate) fn range_value(&self, value: f64) -> FieldValue {
        self.range_value_at(value, self.options.as_deref().and_then(RowOptions::range_places))
    }

    /// `value` stored at the decimals an edit of the row stores, so it opens and is sent as its field shows it. Only a
    /// number with more digits changes; a value the row refuses, or whose rounding it refuses, stays as it is, and so
    /// does any value of a truncated readout.
    pub(crate) fn stored_as_edited(&self, value: FieldValue) -> FieldValue {
        let FieldValue::Number(number) = value else { return value };
        let Some(places) = self.places_to_store(&value) else { return value };
        if decimals_of(number) <= places {
            return value;
        }
        let rounded = self.range_value_at(number, Some(places));
        let has_more_digits = super::rows::number_of(rounded.clone()) != Some(number);
        if has_more_digits && self.accepts(&self.key, &rounded) { rounded } else { value }
    }

    /// The decimals [`stored_as_edited`](Self::stored_as_edited) rounds an accepted range value to. Without the
    /// interface's units it takes a length row as converting, which keeps more digits rather than fewer.
    fn places_to_store(&self, value: &FieldValue) -> Option<u32> {
        let options = self.options.as_deref()?;
        let is_range = matches!(self.kind, ParamKind::Range { .. });
        // A truncated readout shows fewer digits than the row keeps, so its exact values are deliberate (HDR Toning).
        let keeps_exact_values = options.truncated_range_display.is_some();
        if !is_range || keeps_exact_values || !self.accepts(&self.key, value) {
            return None;
        }
        options.edit_places(true)
    }

    /// [`range_value`](Self::range_value) at `places` instead of the row's decimals (`None` keeps every digit).
    pub(crate) fn range_value_at(&self, value: f64, places: Option<u32>) -> FieldValue {
        let track_bounds = match self.kind {
            ParamKind::Range { min, max, .. } if self.options.as_deref().is_some_and(|option| option.arrow_step) => {
                let (low, high) = (min.min(max), min.max(max));
                (low <= high).then_some((low, high))
            }
            _ => None,
        };
        let bounds =
            self.options.as_deref().and_then(|option| option.numeric_range.as_ref()).map(|range| (*range.start(), *range.end())).or(track_bounds);
        let bound = |value: f64| bounds.map_or(value, |(low, high)| value.clamp(low, high));
        let value = bound(value);
        // Widening the editor must not round a fractional physical-track endpoint on a slider edit.
        let at_endpoint = [bounds, track_bounds].into_iter().flatten().any(|(low, high)| value == low || value == high);
        let value = places.filter(|_| !at_endpoint).map_or(value, |places| {
            let scale = 10f64.powi(i32::try_from(places).unwrap_or(i32::MAX));
            let rounded = (value * scale).round() / scale;
            // A number too large to scale keeps its digits.
            if rounded.is_finite() { bound(rounded) } else { value }
        });
        // The cast saturates, so a whole value no `i64` holds stays a number. `-(i64::MIN as f64)` is the first one past them.
        let held = i64::MIN as f64..-(i64::MIN as f64);
        if places == Some(0) && value.fract() == 0.0 && held.contains(&value) {
            return FieldValue::Int(value as i64);
        }
        FieldValue::Number(value)
    }

    /// [`range_value_at`](Self::range_value_at) for a value the row's slider gave: rounding a value on the track of an
    /// arrow-step row stops at the track's end, also where the number field takes a wider range.
    pub(crate) fn slid_value_at(&self, value: f64, places: Option<u32>) -> FieldValue {
        let stored = self.range_value_at(value, places);
        let ParamKind::Range { min, max, .. } = self.kind else { return stored };
        let track = min.min(max)..=min.max(max);
        if !self.options.as_deref().is_some_and(|option| option.arrow_step) || !track.contains(&value) {
            return stored;
        }
        let rounded = match stored {
            FieldValue::Number(number) => number,
            FieldValue::Int(int) => int as f64,
            _ => return stored,
        };
        if track.contains(&rounded) { stored } else { FieldValue::Number(rounded.clamp(*track.start(), *track.end())) }
    }

    /// The row's options, or the defaults.
    pub(crate) fn option(&self) -> RowOptions {
        self.options.as_deref().cloned().unwrap_or_default()
    }

    /// The value the row shows while it is disabled ([`Param::disabled_value`]).
    pub(crate) fn shown_disabled(&self) -> Option<&FieldValue> {
        self.options.as_deref()?.disabled_value.as_ref()
    }

    /// The hint text.
    pub(crate) fn hint_text(&self) -> Option<&Label> {
        self.texts.as_deref()?.hint.as_ref()
    }

    /// The row's tooltip text.
    pub(crate) fn tooltip_text(&self) -> Option<&Tooltip> {
        self.texts.as_deref()?.tooltip.as_ref()
    }

    /// The text after the row's number ([`Param::unit_label`]).
    pub(crate) fn unit_label_text(&self) -> Option<&Label> {
        self.texts.as_deref()?.unit.as_ref()
    }

    /// The label a [`Param::in_footer`] row shows while on; `None` for a row in the body.
    pub(crate) fn footer_on(&self) -> Option<Label> {
        self.options.as_deref()?.footer_on.clone()
    }

    /// Whether the row's value is saved with the form.
    pub fn is_remembered(&self) -> bool {
        !self.option().not_remembered
    }

    /// The numbers a number row takes, in words for a refusal ("a whole number from 1 to 9"), within the bounds
    /// [`accepts`](Self::accepts) checks; `None` for a row that holds no single number.
    pub(crate) fn numbers_taken(&self) -> Option<String> {
        fn within<T: std::fmt::Display>(what: &str, min: Option<T>, max: Option<T>) -> String {
            match (min, max) {
                (Some(min), Some(max)) => format!("{what} from {min} to {max}"),
                (Some(min), None) => format!("{what} of at least {min}"),
                (None, Some(max)) => format!("{what} of at most {max}"),
                (None, None) => what.to_owned(),
            }
        }
        Some(match &self.kind {
            ParamKind::Range { min, max, .. } => {
                let typed = self.options.as_deref().and_then(|options| options.numeric_range.as_ref());
                let (min, max) = typed.map_or((*min, *max), |range| (*range.start(), *range.end()));
                within("a number", Some(min), Some(max))
            }
            ParamKind::Angle { min, max, .. } | ParamKind::OptionalNumber { min, max, .. } => within("a number", Some(*min), Some(*max)),
            ParamKind::Number { min, max, .. } => within("a number", *min, *max),
            ParamKind::Int { min, max, .. } => within("a whole number", *min, *max),
            ParamKind::Channel { names, .. } => within("a whole number", Some(0), Some(names.len().checked_sub(1)?)),
            _ => return None,
        })
    }

    /// Whether `value` is one the field `key` of this row can hold: the row's own value, the unit id of a row with
    /// units, a Files row's companions, or a custom row's companion.
    pub fn accepts(&self, key: &str, value: &FieldValue) -> bool {
        if self.key == key {
            let fits = if matches!(self.kind, ParamKind::Range { .. })
                && let Some(range) = self.options.as_deref().and_then(|options| options.numeric_range.as_ref())
            {
                let number = match value {
                    FieldValue::Number(number) => Some(*number),
                    FieldValue::Int(number) => Some(*number as f64),
                    _ => None,
                };
                number.is_some_and(|number| number.is_finite() && range.contains(&number))
            } else {
                self.kind.fits(value)
            };
            return fits && self.option_allowed(value);
        }
        if self.picked_color_key() == Some(key) {
            return matches!(value, FieldValue::Color(_));
        }
        if let ParamKind::Custom(row) = &self.kind {
            return row.has_companion(key);
        }
        if matches!(self.kind, ParamKind::Files { .. }) {
            return match value {
                FieldValue::Text(_) => key == self.folder_key(),
                FieldValue::Bool(_) => key == self.use_folder_key(),
                other => key == self.folder_files_key() && is_path_list(other),
            };
        }
        match (self.options.as_deref().and_then(|o| o.units.as_ref()), value) {
            (Some(units), FieldValue::Text(id)) => !units.shared && units.key == key && units.units.iter().any(|u| &u.id == id),
            (None, FieldValue::Text(id)) => self.unit_key() == Some(key) && length_unit(id).is_some_and(|kind| self.option().converts_to(kind)),
            _ => false,
        }
    }

    /// With a UTF-16 budget, a Browse answer may exceed typing budgets without changing its filename. Remember
    /// the whole accepted path, but keep the type checks and automation's [`Param::accepts`] budget checks intact.
    /// Rows without that opt-in retain their existing scalar-limit validation when remembering text. A number row
    /// with [`Param::unreadable_as`] also remembers that value when it lies outside the row's bounds.
    pub(crate) fn accepts_remembered(&self, key: &str, value: &FieldValue) -> bool {
        if self.key == key
            && self.browse.is_some()
            && self.options.as_deref().and_then(|options| options.max_utf16_units).is_some()
            && matches!(self.kind, ParamKind::Text { .. })
        {
            return self.kind.fits(value);
        }
        // The value an unreadable entry commits as is the row's own, outside its bounds too: it is remembered as it is.
        if self.key == key
            && matches!(self.kind, ParamKind::Number { .. })
            && matches!((self.option().unreadable_value(), value), (Some(fallback), FieldValue::Number(number)) if *number == fallback)
        {
            return self.option_allowed(value);
        }
        self.accepts(key, value)
    }

    /// The key a [`Param::files`] row stores its folder under: `"{key}.folder"`.
    pub(crate) fn folder_key(&self) -> String {
        format!("{}.folder", self.key)
    }

    /// The key a [`Param::files`] row stores whether the folder is used under: `"{key}.useFolder"`.
    pub(crate) fn use_folder_key(&self) -> String {
        format!("{}.useFolder", self.key)
    }

    /// The listing a [`Param::files`] row asks for when `before` becomes `after`: one of the folder in `after` when
    /// that folder is in use and the folder or the use of it differs from `before`.
    pub(crate) fn listing_after(&self, before: &DialogFields, after: &DialogFields) -> Option<ListingRequest> {
        let (folder_key, use_key) = (self.folder_key(), self.use_folder_key());
        let uses = |fields: &DialogFields| fields.bool(&use_key).unwrap_or(false);
        let folder = after.text(&folder_key).filter(|_| uses(after))?;
        let changed = before.text(&folder_key) != Some(folder) || !uses(before);
        changed.then(|| ListingRequest::new(&self.key, PathBuf::from(folder)))
    }

    /// The key the host's listing of a [`Param::files`] row's folder is written under: `"{key}.folderFiles"`.
    pub(crate) fn folder_files_key(&self) -> String {
        format!("{}.folderFiles", self.key)
    }

    /// Whether `value` names no disabled option of a Radio, Choice or Blend row and is no longer than a text row's
    /// [`max_chars`](Param::max_chars), counted in characters.
    fn option_allowed(&self, value: &FieldValue) -> bool {
        match (&self.kind, value) {
            (ParamKind::Text { .. }, FieldValue::Text(text)) => {
                self.options.as_deref().and_then(|options| options.max_chars).is_none_or(|max| text.chars().count() <= max)
                    && self.options.as_deref().and_then(|options| options.max_utf16_units).is_none_or(|max| text.encode_utf16().count() <= max)
            }
            (ParamKind::Radio { .. } | ParamKind::Choice { .. } | ParamKind::Blend { .. }, FieldValue::Text(id)) => self.option_enabled(id),
            _ => true,
        }
    }

    /// Whether the row is shown with `fields`.
    pub fn visible(&self, fields: &DialogFields) -> bool {
        self.shown && self.visible_when.iter().all(|(key, values)| fields.get(key).is_some_and(|held| values.contains(held)))
    }

    /// Whether the row takes input with `fields`: every enable condition must hold.
    pub fn enabled(&self, fields: &DialogFields) -> bool {
        let options = self.options.as_deref();
        let enabled = match &self.enable {
            Enable::Always => true,
            Enable::Off => false,
        };
        enabled
            && self.enabled_when.iter().all(|(key, values)| fields.get(key).is_some_and(|held| values.contains(held)))
            && options.and_then(|options| options.enabled_above.as_ref()).is_none_or(|(key, bound)| fields.number(key).is_some_and(|n| n > *bound))
            && options.and_then(|options| options.enabled_when_differs.as_ref()).is_none_or(|(a, b)| fields.get(a) != fields.get(b))
    }
}

impl RowOptions {
    /// The explicit semantic target of a Range row's text and slider edits.
    pub(crate) fn range_edit_target(&self) -> Option<egui::Id> {
        self.range_edit_target
    }

    /// The decimals a range row stores, or `None` for as typed.
    pub(crate) fn range_places(&self) -> Option<u32> {
        self.range_decimals
    }

    /// The decimals an edit of a range row stores. A whole-only popup length row that converts to another shown unit
    /// keeps every digit instead, so a whole shown value survives (one point is 1/72 inch).
    pub(crate) fn edit_places(&self, converts_length: bool) -> Option<u32> {
        let shows_another_unit = self.length.is_some_and(|lengths| lengths.stored != lengths.shown);
        let keeps_shown_whole = self.popup_slider && self.whole_only && converts_length && shows_another_unit;
        if keeps_shown_whole { None } else { self.range_places() }
    }

    /// The step a range row's slider and field use: the one [`Param::step`] or [`Param::arrow_step`] set (an arrow step
    /// as [`stored_step`] gives it, or no finer than the last decimal on a length row), else the one its decimals
    /// imply, or `None` for the controls' own.
    pub(crate) fn range_step(&self) -> Option<f64> {
        match (self.arrow_step, self.range_step, self.range_decimals) {
            // A length row steps in its shown unit, where a whole step can need more decimals than the row stores.
            (true, Some(step), Some(places)) if self.length().is_some() => Some(step.max(10f64.powf(-f64::from(places)))),
            (true, Some(step), Some(places)) => Some(stored_step(step, places)),
            _ => self.range_step.or_else(|| {
                let step = 10f64.powi(-i32::try_from(self.range_decimals?).unwrap_or(i32::MAX));
                // Too many decimals leave no step to move by.
                (step > 0.0).then_some(step)
            }),
        }
    }

    pub(crate) fn numeric_only(&self) -> bool {
        self.numeric_only
    }

    pub(crate) fn refuse_letters(&self) -> bool {
        self.refuse_letters
    }

    pub(crate) fn unreadable_value(&self) -> Option<f64> {
        self.unreadable_as
    }

    pub(crate) fn clamps_quietly(&self) -> bool {
        self.clamp_quietly
    }

    pub(crate) fn scrub_by_label(&self) -> bool {
        self.scrub_by_label
    }

    pub(crate) fn clamp_display(&self) -> bool {
        self.clamp_display
    }

    pub(crate) fn alert_decimals(&self) -> Option<usize> {
        self.alert_decimals
    }

    pub(crate) fn alert_without_unit(&self) -> bool {
        self.alert_without_unit
    }

    pub(crate) fn alert_when_empty(&self) -> bool {
        self.alert_when_empty
    }

    /// Whether an int row has a Random button.
    pub(crate) fn randomize(&self) -> bool {
        self.randomize
    }

    pub(crate) fn step_keeps_decimals(&self) -> bool {
        self.step_keeps_decimals
    }

    /// Whether an inline range row's field steps from the value as it is.
    pub(crate) fn step_keeps_decimals_inline_range(&self) -> bool {
        self.step_keeps_decimals_inline_range
    }

    /// The value an int row takes when its text is emptied ([`Param::empty_value`]).
    pub(crate) fn empty_value(&self) -> Option<i64> {
        self.empty_value
    }

    /// Whether a colour row has an eyedropper toggle.
    pub(crate) fn eyedropper(&self) -> bool {
        self.eyedropper
    }

    /// Whether the eyedropper toggle opens armed.
    pub(crate) fn armed(&self) -> bool {
        self.eyedropper_armed
    }

    /// Whether a custom row spans the width of the form.
    pub(crate) fn full_width(&self) -> bool {
        self.full_width
    }

    /// Whether a range row's slider is short.
    pub(crate) fn short_slider(&self) -> bool {
        self.short_slider
    }

    /// Whether a radio row's options stand in one row with no caption.
    pub(crate) fn options_in_row(&self) -> bool {
        self.options_in_row
    }

    /// Whether a radio row's options stand in one row under its title.
    pub(crate) fn options_under_caption(&self) -> bool {
        self.options_under_caption
    }

    /// Whether a radio row's options stand in one row after its caption.
    pub(crate) fn options_after_caption(&self) -> bool {
        self.options_after_caption
    }

    /// A check row's caption before its box.
    pub(crate) fn check_caption(&self) -> Option<&Label> {
        self.check_caption.as_ref()
    }

    /// Whether a radio row's options stand in a column with no caption.
    pub(crate) fn stacked_options(&self) -> bool {
        self.stacked_options
    }

    /// Whether a radio row's options are keyed under the dialog's key.
    pub(crate) fn options_keyed_by_dialog(&self) -> bool {
        self.options_keyed_by_dialog
    }

    /// The lines of a multi-line text row; `None` for a single line.
    pub(crate) fn lines(&self) -> Option<usize> {
        self.lines
    }

    /// The most characters a text row takes; `None` for the field's own limit.
    pub(crate) fn max_chars(&self) -> Option<usize> {
        self.max_chars
    }

    pub(crate) fn max_utf16_units(&self) -> Option<usize> {
        self.max_utf16_units
    }

    /// Whether a text row shows its text in the monospace face.
    pub(crate) fn mono(&self) -> bool {
        self.mono
    }

    /// Whether a text row selects its text when it takes the focus.
    pub(crate) fn select_on_focus(&self) -> bool {
        self.select_on_focus
    }

    /// The width a text row's field asks for, in characters; `None` for the field length.
    pub(crate) fn field_chars(&self) -> Option<u16> {
        self.field_chars
    }

    /// Whether a choice row's select has a search field.
    pub(crate) fn searchable(&self) -> bool {
        self.searchable
    }

    /// The pictures of a choice row's options, if it has them.
    pub(crate) fn option_pictures(&self) -> Option<&OptionPictures> {
        self.option_pictures.as_ref()
    }

    /// Whether a choice row's open list shows every option.
    pub(crate) fn lists_every_option(&self) -> bool {
        self.lists_every_option
    }

    /// Whether closed-field Enter belongs to the enclosing form.
    pub(crate) fn choice_submits_on_enter(&self) -> bool {
        self.choice_submits_on_enter
    }

    /// Whether a choice row's list has a separator before the option at `index`.
    pub(crate) fn separated_before(&self, index: usize) -> bool {
        self.separated_at.contains(&index)
    }

    /// The units of a number row.
    pub(crate) fn units(&self) -> Option<&UnitChoices> {
        self.units.as_ref()
    }
}

impl UnitChoices {
    /// The units in menu order.
    pub(crate) fn list(&self) -> &[NumberUnit] {
        &self.units
    }

    /// Whether another row chooses the unit.
    pub(crate) fn is_shared(&self) -> bool {
        self.shared
    }

    /// The key the chosen unit's id is stored under.
    pub(crate) fn key(&self) -> &str {
        &self.key
    }

    /// The index of the unit chosen when nothing is stored.
    pub(crate) fn initial(&self) -> usize {
        self.initial
    }
}

/// An sRGB component in 0..=1 as a byte.
pub fn encode(component: f32) -> u8 {
    (component.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// Writes `color` into the colour parameter `key` of `params`, or into a key no parameter has when a
/// [`Param::custom`] row or a choice row's colour option ([`Param::option_picks_color`]) can have asked for it; other
/// keys are ignored. A row with opacity takes the color's RGB and
/// keeps its opacity, or takes the row's starting opacity when it had no color; `color`'s alpha is not read.
pub fn set_color_field(params: &[Param], fields: &mut DialogFields, key: &str, color: Srgba) {
    let row = params.iter().find(|param| param.key == key);
    if let Some(ParamKind::Color { alpha: Some(start), .. }) = row.map(|param| &param.kind) {
        let alpha = fields.rgba(key).map_or(*start, |[_, _, _, a]| a);
        let [r, g, b] = color.to_rgb_array();
        fields.set(key, FieldValue::Rgba([r, g, b, alpha]));
        return;
    }
    let colour_row = row.is_some_and(|param| matches!(param.kind, ParamKind::Color { .. }));
    let custom_request = params.iter().any(|param| matches!(param.kind, ParamKind::Custom(_))) && row.is_none();
    let option_request = params.iter().any(|param| param.picked_color_key() == Some(key));
    if colour_row || custom_request || option_request {
        fields.set(key, FieldValue::Color(color.to_rgb_array()));
    }
}

/// The keys of the rows of `params` whose values differ between `before` and `after`: a row's own key, its unit key, a
/// custom row's companions or a Files row's folder and mode. Every record of the rows an edit changed reads this rule.
pub(crate) fn edited_rows(params: &[Param], before: &DialogFields, after: &DialogFields) -> Vec<String> {
    let differs = |key: &str| match (before.get(key), after.get(key)) {
        (Some(before), Some(after)) => !before.same_as(after),
        (before, after) => before != after,
    };
    params
        .iter()
        .filter(|param| {
            differs(&param.key)
                || param.unit_key().is_some_and(differs)
                || matches!(&param.kind, ParamKind::Custom(row) if row.companions.iter().any(|key| differs(key)))
                || (matches!(param.kind, ParamKind::Files { .. }) && (differs(&param.folder_key()) || differs(&param.use_folder_key())))
        })
        .map(|param| param.key.clone())
        .collect()
}

/// How many decimals `number` has as written, so a number that already fits a row's decimals is never rescaled.
fn decimals_of(number: f64) -> u32 {
    let written = number.to_string();
    written.split_once('.').map_or(0, |(_, decimals)| decimals.len() as u32)
}

/// An arrow step of `step` on a row that stores `places` decimals: the nearest whole number of its last decimal, at
/// least one. The multiples of any other step round to the row's decimals, and a move between two that round alike goes
/// nowhere (a step of 0.15 at one decimal from 0.5 to 0.45).
fn stored_step(step: f64, places: u32) -> f64 {
    let scale = 10f64.powi(i32::try_from(places).unwrap_or(i32::MAX));
    let steps = step * scale;
    if steps.is_finite() { steps.round().max(1.0) / scale } else { step }
}

/// Replaces the decoration stored for the option `id`.
fn keyed_value<T>(values: &mut Vec<(String, T)>, id: String, value: T) {
    values.retain(|(held, _)| *held != id);
    values.push((id, value));
}

/// Fills the keys `params` have defaults for and `fields` lack, and takes the opening snapshot.
pub fn open_fields(params: &[Param], fields: &mut DialogFields) {
    fill_defaults(params, fields);
    fields.snapshot();
}

/// Fills the keys `params` have defaults for and `fields` lack, including the unit key of a row with units. A key
/// marked mixed stays absent: its row shows it blank.
pub(crate) fn fill_defaults(params: &[Param], fields: &mut DialogFields) {
    for param in params {
        if !fields.contains(&param.key)
            && !fields.is_mixed(&param.key)
            && let Some(value) = param.default_value()
        {
            fields.set(param.key.as_str(), value);
        }
        if let Some(units) = param.options.as_deref().and_then(|o| o.units()).filter(|units| !units.is_shared())
            && !fields.contains(units.key())
            && let Some(unit) = units.list().get(units.initial())
        {
            fields.set(units.key(), FieldValue::Text(unit.id.clone()));
        }
    }
}
