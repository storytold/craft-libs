//! [`EffectParameters`]: the selected effect layer's filter select and parameters.

use craft_ui::contract::{Bind, NoValue, Outcome, Remember as _, Show as _, ShowContainer as _};
use craft_ui::dialog::DrawnColors;
use craft_ui::display::{Shade, Text};
use craft_ui::layout_components::Stack;
use craft_ui::patterns::form_dialogs::{DialogFields, ParamRows};
use craft_ui::pickers::Select;
use craft_ui::runtime::env::Env;
use craft_ui::runtime::requests::{ColorRequest, PathRequest};
use craft_ui::style::TypeRole;
use egui::{Response, Ui};

use super::catalog::{FilterIndex, GalleryFilter};
use super::session::{EffectChange, EffectLayer, LayerId};
use super::words::FilterGalleryWords;

/// What [`EffectParameters::show`] reports.
#[derive(Debug)]
#[non_exhaustive]
pub struct EffectParametersOutput {
    /// The column's response.
    pub response: Response,
    /// A filter picked in the select, or the fields changed.
    pub change: Option<EffectChange>,
    /// A colour row's swatch pressed: the host opens its picker for the request and answers into the
    /// selected effect's fields.
    pub pick_color: Option<ColorRequest>,
    /// A filter's Browse row pressed: the host opens its file picker for the request and answers into the selected
    /// effect's fields.
    pub path: Option<PathRequest>,
    /// The Filter select opened its list in this pass.
    pub(super) opened: bool,
}

/// The effect layer from before the Filter select opened its list, for Escape: another filter replaces the settings.
#[derive(Clone)]
struct HeldEffect {
    layer: LayerId,
    filter: String,
    fields: DialogFields,
    /// Whether the list has applied a filter.
    applied: bool,
    /// The settings that the layer had last, when the list applied the held filter again: its defaults and the changes of
    /// something else to them.
    left: Option<DialogFields>,
}

impl HeldEffect {
    fn new(effect: &EffectLayer) -> Self {
        Self { layer: effect.id, filter: effect.filter.clone(), fields: effect.fields.clone(), applied: false, left: None }
    }

    /// Takes in each setting that something else gave the layer while it has the held filter, so Escape keeps it. A setting
    /// that only the list changed stays the one from before.
    fn take_in(&mut self, effect: &EffectLayer) {
        if effect.filter != self.filter || *self.left.as_ref().unwrap_or(&self.fields) == effect.fields {
            return;
        }
        let left = self.left.take().unwrap_or_else(|| self.fields.clone());
        for (key, _) in left.iter().chain(effect.fields.iter()) {
            match effect.fields.get(key) {
                now if now == left.get(key) => {}
                Some(now) => self.fields.set(key, now.clone()),
                None => {
                    self.fields.remove(key);
                }
            }
        }
        self.applied = self.fields != effect.fields;
        self.left = self.applied.then(|| effect.fields.clone());
    }

    /// Notes that the list applied `filter`, whose settings start at `defaults`.
    fn apply(&mut self, filter: &str, defaults: Option<DialogFields>) {
        self.applied = true;
        self.left = defaults.filter(|_| filter == self.filter);
    }
}

impl Outcome for EffectParametersOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// The settings column's parameters: the Filter select (every filter, grouped by category) and the selected
/// effect layer's parameters through `ParamRows`. A colour row asks the app through
/// `EffectParametersOutput::pick_color`. A filter that uses the foreground and background colours says so under
/// its rows.
///
/// AccessKit: the select is a combo box named "Filter"; the rows are the form's.
#[derive(craft_ui::contract::Pattern)]
#[must_use = "show the parameters with `show`"]
pub struct EffectParameters<'a> {
    at: usize,
    effect: &'a EffectLayer,
    index: &'a FilterIndex,
    drawn_colors: Option<&'a DrawnColors>,
}

impl<'a> EffectParameters<'a> {
    /// The settings of `effect` (at index `at` in the stack); `index` holds the filters.
    pub fn new(at: usize, effect: &'a EffectLayer, index: &'a FilterIndex) -> Self {
        Self { at, effect, index, drawn_colors: None }
    }

    /// The color each color row draws in place of its own, for a host that previews how a color prints.
    /// The row keeps its opacity, and the values, color requests, and accessible values keep the rows' own colors.
    pub fn drawn_colors(mut self, drawn: &'a DrawnColors) -> Self {
        self.drawn_colors = Some(drawn);
        self
    }

    /// Draws the filter select and the parameter rows, and reports any change.
    pub fn show(self, ui: &mut Ui) -> EffectParametersOutput {
        let Self { at, effect, index, drawn_colors } = self;
        let words = Env::of(ui).words::<FilterGalleryWords>();
        let entries = index.entries();
        let filter = index.filter(&effect.filter);
        let mut change = None;
        let mut pick_color = None;
        let mut path = None;
        let mut opened = false;
        let stack = Stack::new().show(ui, |ui, cx| {
            // An edit ends without a change when the gallery shows another layer.
            let list = Select::new(words.filter.clone(), Bind::given(effect.filter.clone()), &entries).edit_target(effect.id);
            let picked = list.show(ui);
            opened = picked.events.began();
            let held = cx.memory::<Option<HeldEffect>>();
            if opened {
                *held = Some(HeldEffect::new(effect));
            }
            *held = held.take().filter(|held| held.layer == effect.id);
            if let Some(held) = held {
                held.take_in(effect);
            }
            if let Some(key) = picked.value() {
                if *key != effect.filter {
                    change = Some(EffectChange::set_filter(at, key.clone()));
                    if let Some(held) = held {
                        held.apply(key, index.filter(key).map(GalleryFilter::defaults));
                    }
                }
            } else if let Some(key) = picked.landed() {
                change = match held.take() {
                    Some(held) if held.filter == *key => {
                        (held.applied || effect.filter != *key).then(|| EffectChange::put_back(at, held.filter, held.fields))
                    }
                    _ => (*key != effect.filter).then(|| EffectChange::set_filter(at, key.clone())),
                };
            }
            if picked.events.ended().is_some() {
                *held = None;
            }
            let Some(filter) = filter else { return };
            let rows = ParamRows::new(words.settings.clone(), &filter.params, Bind::given(effect.fields.clone()));
            let rows = match drawn_colors {
                Some(drawn) => rows.drawn_colors(drawn),
                None => rows,
            }
            .show(ui);
            if rows.changed
                && change.is_none()
                && let Some(fields) = rows.values
            {
                change = Some(EffectChange::with_fields(at, fields));
            }
            pick_color = rows.pick_color;
            path = rows.path;
            if filter.uses_colors {
                Text::new(words.uses_colors.clone()).role(TypeRole::Caption).shade(Shade::Faint).show(ui);
            }
        });
        EffectParametersOutput { response: stack.output, change, pick_color, path, opened }
    }
}
