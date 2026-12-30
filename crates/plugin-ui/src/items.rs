//! The items of a plug-in's panel: what a panel takes of them, the values of their fields, and the events they send.

use std::collections::BTreeMap;
use std::fmt;
use std::ops::RangeInclusive;

use serde_json::{Map, Value, json};

/// The most items a panel takes, including the items in rows and in open and folded groups.
pub const MAX_ITEMS: usize = 500;

/// How deep rows and groups nest.
pub const MAX_DEPTH: usize = 6;

/// The largest whole number of an `int`: an `f64` holds every whole number up to it.
const EXACT_INT: f64 = (1_u64 << 53) as f64;

/// The longest id of a slider, in bytes.
pub const MAX_ID: usize = 64;

/// The longest label of a slider, in characters.
pub const MAX_SLIDER_LABEL: usize = 256;

/// The most file extensions a file item offers.
pub const MAX_EXTENSIONS: usize = 16;

/// The longest file extension, in letters and digits.
pub const MAX_EXTENSION: usize = 16;

/// The bound a number field has when its item gives none, below and above zero.
const DEFAULT_BOUND: f64 = 1e9;

/// Why a panel's items are refused.
///
/// The messages are in English. Apps that translate them match on the variant.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ItemError {
    /// An item that is no `number` or `int` asks for a slider.
    SliderType,
    /// A slider's `id` is empty, longer than [`MAX_ID`] or has a control character.
    SliderId,
    /// A slider's `label` is not text, exceeds [`MAX_SLIDER_LABEL`], has a control character, or is nonempty whitespace.
    /// An empty label is accepted and the id names the slider.
    SliderLabel,
    /// A slider has no finite `min` or no finite `max`.
    SliderBounds,
    /// A bound of an `int` slider is past the whole numbers a JSON number holds exactly.
    SliderWholeBounds,
    /// A slider's bounds hold no increasing range, or an `int` slider's hold fewer than two whole numbers.
    SliderRange,
    /// A slider's `step` is not a finite number above zero.
    SliderStep,
    /// A slider's `step` is too small to move the value away from one of its bounds.
    SliderStepTooSmall,
}

impl fmt::Display for ItemError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("panel slider: ")?;
        match self {
            ItemError::SliderType => f.write_str("only a number or int item can request a slider"),
            ItemError::SliderId => write!(f, "id must be 1-{MAX_ID} printable bytes"),
            ItemError::SliderLabel => write!(f, "label must be at most {MAX_SLIDER_LABEL} printable characters, or empty to use the id"),
            ItemError::SliderBounds => f.write_str("min and max must be finite numbers"),
            ItemError::SliderWholeBounds => {
                f.write_str("an int slider's bounds must be within the exactly representable whole numbers, -2^53 to 2^53")
            }
            ItemError::SliderRange => f.write_str("min and max must hold a finite increasing range; an int slider needs at least two whole numbers"),
            ItemError::SliderStep => f.write_str("step must be a finite positive number"),
            ItemError::SliderStepTooSmall => f.write_str("step is too small for the range"),
        }
    }
}

impl std::error::Error for ItemError {}

/// The range and step of an item that asks for a slider (`"widget": "slider"`).
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct NumericSlider {
    /// A finite range that is not empty. The bounds of an `int` slider are whole numbers.
    pub range: RangeInclusive<f64>,
    /// The step of a drag and of the arrow keys; `None` for a slider without steps.
    pub step: Option<f64>,
    /// Whether the slider takes whole numbers only.
    pub integer: bool,
}

/// The slider `item` asks for, or `None` when it asks for none.
///
/// # Errors
///
/// [`ItemError`] when the item asks for a slider that cannot be shown.
pub fn numeric_slider(item: &Value) -> Result<Option<NumericSlider>, ItemError> {
    if text(item, "widget") != "slider" {
        return Ok(None);
    }
    let integer = match text(item, "type") {
        "number" => false,
        "int" => true,
        _ => return Err(ItemError::SliderType),
    };
    let id = text(item, "id");
    if id.trim().is_empty() || id.len() > MAX_ID || id.chars().any(char::is_control) {
        return Err(ItemError::SliderId);
    }
    if let Some(label) = item.get("label") {
        let label = label.as_str().ok_or(ItemError::SliderLabel)?;
        if !label.is_empty() && (label.trim().is_empty() || label.chars().count() > MAX_SLIDER_LABEL || label.chars().any(char::is_control)) {
            return Err(ItemError::SliderLabel);
        }
    }
    let (mut min, mut max) = (number(item, "min").ok_or(ItemError::SliderBounds)?, number(item, "max").ok_or(ItemError::SliderBounds)?);
    if integer {
        if min < -EXACT_INT || max > EXACT_INT {
            return Err(ItemError::SliderWholeBounds);
        }
        min = min.ceil();
        max = max.floor();
    }
    if min >= max || !(max - min).is_finite() {
        return Err(ItemError::SliderRange);
    }
    let step = match item.get("step") {
        None => integer.then_some(1.0),
        Some(step) => {
            let step = step.as_f64().filter(|step| step.is_finite() && *step > 0.0).ok_or(ItemError::SliderStep)?;
            Some(if integer { step.round().max(1.0) } else { step })
        }
    };
    if step.is_some_and(|step| min + step == min || max - step == max) {
        return Err(ItemError::SliderStepTooSmall);
    }
    Ok(Some(NumericSlider { range: min..=max, step, integer }))
}

/// Checks the sliders among the items a panel takes of `panel` ([`MAX_ITEMS`], [`MAX_DEPTH`]). Check a plug-in's answer
/// before you run its commands or keep its state; [`PanelState::answer`] checks it too.
///
/// # Errors
///
/// The [`ItemError`] of the first slider that cannot be shown.
pub fn check(panel: &Value) -> Result<(), ItemError> {
    let mut first = Ok(());
    each_item(children(panel), 0, &mut { MAX_ITEMS }, &mut |item| {
        if first.is_ok() {
            first = numeric_slider(item).map(|_| ());
        }
    });
    first
}

/// What the person did in a panel. The app sends it to the plug-in with [`PanelState::values`].
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum PanelEvent {
    /// Button `target` was clicked.
    #[non_exhaustive]
    Click {
        /// The button's id.
        target: String,
    },
    /// Field `target` was set to `value`.
    #[non_exhaustive]
    Change {
        /// The field's id.
        target: String,
        /// A boolean, a text or a number within the field's bounds.
        value: Value,
    },
}

impl PanelEvent {
    /// The event as a plug-in is given it: `{"type": "click", "target"}` or `{"type": "change", "target", "value"}`.
    pub fn to_json(&self) -> Value {
        match self {
            PanelEvent::Click { target } => json!({ "type": "click", "target": target }),
            PanelEvent::Change { target, value } => json!({ "type": "change", "target": target, "value": value }),
        }
    }
}

/// The file item the person clicked. The app opens its file dialog and sends the plug-in what was picked.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct FileRequest {
    /// The file item's id.
    pub target: String,
    /// The extensions to offer, in lower case and without the dot; empty for any file.
    pub extensions: Vec<String>,
}

/// What a plug-in's panel shows: its last answer, the values of its fields, the groups the person folded and why the last
/// event failed.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PanelState {
    pub(crate) panel: Value,
    pub(crate) values: Map<String, Value>,
    pub(crate) groups: BTreeMap<FoldKey, bool>,
    pub(crate) error: Option<String>,
}

impl PanelState {
    /// Shows `panel`, the object whose `items` the plug-in answered with, and clears the error.
    ///
    /// A field takes the value the answer gives it, else the one it had, else the value it shows without one: unchecked,
    /// empty, or 0 within its bounds. A value the field cannot show (another type, a choice it does not offer) counts as
    /// none. A `number` or `int` value is brought within the field's bounds, and an `int` value is rounded first. A
    /// field or group the answer no longer has is forgotten.
    ///
    /// For plain `number` and `int` fields, a nonnumeric `min`, `max` or `step` counts as omitted.
    /// A `max` below `min` counts as `min` for the field's range. An `int` field is disabled when its bounds hold no whole number.
    /// File extensions containing anything other than lowercase ASCII letters and digits are left out.
    /// When no extension is left, the file item offers any file.
    ///
    /// # Errors
    ///
    /// [`ItemError`] when a slider cannot be shown ([`check`]). The panel then stays as it was.
    pub fn answer(&mut self, panel: Value) -> Result<(), ItemError> {
        check(&panel)?;
        let before = std::mem::take(&mut self.values);
        let mut groups = BTreeMap::new();
        let mut seen = FoldKeys::default();
        each_item(children(&panel), 0, &mut { MAX_ITEMS }, &mut |item| {
            if let Some((id, value)) = field_value(item, &before) {
                self.values.insert(id.to_owned(), value);
            }
            if let Some(key) = seen.next(item)
                && let Some((key, open)) = self.groups.remove_entry(&key)
            {
                groups.insert(key, open);
            }
        });
        self.groups = groups;
        self.panel = panel;
        self.error = None;
        Ok(())
    }

    /// Shows `error` under the items: why the last event failed. The items and values stay as they are.
    pub fn fail(&mut self, error: impl Into<String>) {
        self.error = Some(error.into());
    }

    /// The panel the plug-in answered last; `null` before the first answer.
    pub fn panel(&self) -> &Value {
        &self.panel
    }

    /// The values of the panel's fields, by id.
    pub fn values(&self) -> &Map<String, Value> {
        &self.values
    }

    /// Why the last event failed.
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }
}

/// Calls `visit` with the items a panel takes of `items`, `depth` rows and groups deep, in the order it draws them, those of
/// folded groups included. Each takes one from `budget`.
pub(crate) fn each_item(items: &[Value], depth: usize, budget: &mut usize, visit: &mut impl FnMut(&Value)) {
    for item in items {
        if *budget == 0 {
            return;
        }
        *budget -= 1;
        visit(item);
        if depth < MAX_DEPTH && matches!(text(item, "type"), "row" | "group") {
            each_item(children(item), depth + 1, budget, visit);
        }
    }
}

/// The `items` of a panel, row or group.
pub(crate) fn children(parent: &Value) -> &[Value] {
    parent.get("items").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default()
}

/// The text `item` has under `key`, or an empty one.
pub(crate) fn text<'a>(item: &'a Value, key: &str) -> &'a str {
    item.get(key).and_then(Value::as_str).unwrap_or_default()
}

/// The finite number `item` has under `key`.
pub(crate) fn number(item: &Value, key: &str) -> Option<f64> {
    item.get(key).and_then(Value::as_f64).filter(|n| n.is_finite())
}

/// What a group's fold is kept under: its id, or its label when it has none, and how many groups before it have the same.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct FoldKey {
    /// Whether `name` is an id.
    id: bool,
    name: String,
    /// The groups before it with the same name.
    before: usize,
}

/// The groups of a panel that were visited, in the order of [`each_item`].
#[derive(Default)]
pub(crate) struct FoldKeys(BTreeMap<(bool, String), usize>);

impl FoldKeys {
    /// The key of `item`, or `None` for one that is no group.
    pub(crate) fn next(&mut self, item: &Value) -> Option<FoldKey> {
        if text(item, "type") != "group" {
            return None;
        }
        let id = !text(item, "id").is_empty();
        let name = text(item, if id { "id" } else { "label" }).to_owned();
        let count = self.0.entry((id, name.clone())).or_default();
        let before = *count;
        *count += 1;
        Some(FoldKey { id, name, before })
    }
}

/// The range a `number` or `int` field takes.
pub(crate) struct NumberBounds {
    pub(crate) min: f64,
    /// At least `min`.
    pub(crate) max: f64,
    /// Whether the field takes any value: false for an `int` whose bounds hold no whole number.
    pub(crate) fits: bool,
    pub(crate) integer: bool,
}

impl NumberBounds {
    /// The bounds of `item`. An `int` takes the whole numbers within them, and within [`EXACT_INT`].
    pub(crate) fn of(item: &Value) -> Self {
        let (min, max) = (number(item, "min").unwrap_or(-DEFAULT_BOUND), number(item, "max").unwrap_or(DEFAULT_BOUND));
        let integer = text(item, "type") == "int";
        let (min, max) = if integer { (min.ceil().max(-EXACT_INT), max.floor().min(EXACT_INT)) } else { (min, max.max(min)) };
        NumberBounds { min, max: max.max(min), fits: min <= max, integer }
    }

    /// `n` as the field holds it: rounded for an `int`, and within the bounds. `None` when the field takes no value.
    pub(crate) fn fit(&self, n: f64) -> Option<Value> {
        if !self.fits || !n.is_finite() {
            return None;
        }
        let fitted = (if self.integer { n.round() } else { n }).clamp(self.min, self.max);
        Some(if self.integer { json!(fitted as i64) } else { json!(fitted) })
    }
}

/// The id and value of field `item`: the item's own `value`, else the one in `before`, else the one the field shows without
/// a value. `None` for an item that is no field or has no id, for a `choice` with none picked, and for an `int` whose bounds
/// hold no whole number.
fn field_value<'a>(item: &'a Value, before: &Map<String, Value>) -> Option<(&'a str, Value)> {
    let id = Some(text(item, "id")).filter(|id| !id.is_empty())?;
    let given = item.get("value").and_then(|value| shown(item, value));
    let value = given.or_else(|| before.get(id).and_then(|value| shown(item, value))).or_else(|| match text(item, "type") {
        "bool" => Some(json!(false)),
        "string" => Some(json!("")),
        "number" | "int" => NumberBounds::of(item).fit(0.0),
        _ => None,
    })?;
    Some((id, value))
}

/// `value` as field `item` shows it, or `None` when it cannot.
fn shown(item: &Value, value: &Value) -> Option<Value> {
    match text(item, "type") {
        "bool" => value.is_boolean().then(|| value.clone()),
        "string" => value.is_string().then(|| value.clone()),
        "number" | "int" => {
            let bounds = NumberBounds::of(item);
            let fitted = bounds.fit(value.as_f64()?)?;
            // A `number` that fits stays as it was written, `5` and not `5.0`, unless the field shows a neighbor of it.
            let whole = value.as_i64().map(i128::from).or_else(|| value.as_u64().map(i128::from));
            let exact = whole.is_none_or(|whole| value.as_f64().is_some_and(|shown| shown as i128 == whole));
            Some(if !bounds.integer && exact && fitted.as_f64() == value.as_f64() { value.clone() } else { fitted })
        }
        "choice" => {
            let options = item.get("options").and_then(Value::as_array)?;
            (value.is_string() && options.contains(value)).then(|| value.clone())
        }
        _ => None,
    }
}

/// The extensions file item `item` offers: lower-case letters and digits. Others are left out.
#[cfg(feature = "ui")]
pub(crate) fn extensions(item: &Value) -> Vec<String> {
    let valid = |e: &&str| (1..=MAX_EXTENSION).contains(&e.len()) && e.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit());
    let listed = item.get("extensions").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
    listed.iter().filter_map(Value::as_str).filter(valid).take(MAX_EXTENSIONS).map(str::to_owned).collect()
}
