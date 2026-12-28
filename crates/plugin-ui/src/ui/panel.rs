//! The panel of a plug-in: its items as the framework's components.

use std::collections::BTreeMap;

use craft_theme::variant::Tone;
use craft_ui::buttons::Button;
use craft_ui::choice::Checkbox;
use craft_ui::contract::{Bind, Entry, Politeness, Props as _, Scroll, Show as _, ShowContainer as _, Sizing, clicked};
use craft_ui::display::{Divider, Text};
use craft_ui::form::{Field, SliderField, SliderFieldLayout};
use craft_ui::layout_components::{Row, Stack};
use craft_ui::notices::Notice;
use craft_ui::pickers::Select;
use craft_ui::sections::{HeaderStrength, Section, TitleRow};
use craft_ui::text::{NumberField, TextField};
use egui::{IdSalt, Ui};
use serde_json::{Map, Value, json};

use crate::items::{
    FileRequest, FoldKey, FoldKeys, MAX_DEPTH, MAX_ITEMS, NumberBounds, PanelEvent, PanelState, children, each_item, extensions, number,
    numeric_slider, text,
};

/// How many lines a `multiline` text field shows.
const TEXT_LINES: usize = 4;

/// How many decimals a typed value of a slider keeps, whatever its step.
const TYPED_DECIMALS: usize = 12;

/// What the person did in a panel in one pass.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct PanelOutput {
    /// The events to send to the plug-in, in the order they happened.
    pub events: Vec<PanelEvent>,
    /// The file item that was clicked.
    pub file: Option<FileRequest>,
}

/// The panel of a plug-in: the items of its last answer from top to bottom, and under them why the last event failed. It
/// scrolls when they are taller than the panel.
///
/// The values the person sets go into the [`PanelState`] and come back as [`PanelOutput::events`]; the app sends them to
/// the plug-in and gives the answer to [`PanelState::answer`]. A text or number field reports its value when the edit
/// commits, and a slider when it is released. The plug-in's texts are shown as they are, never translated.
#[must_use = "show the panel with `show`"]
#[derive(craft_ui::contract::Pattern)]
pub struct PluginPanel<'a> {
    key: IdSalt,
    state: &'a mut PanelState,
    target: IdSalt,
    files: bool,
}

impl<'a> PluginPanel<'a> {
    /// The panel that shows `state`. `plugin` identifies the plug-in and its installation: a text typed for one is not
    /// sent to a plug-in installed in its place.
    pub fn new(plugin: impl egui::AsIdSalt, state: &'a mut PanelState) -> Self {
        PluginPanel { key: IdSalt::new(plugin), state, target: IdSalt::new("no target"), files: false }
    }

    /// What the plug-in's commands act on: the document, its selection, its active artboard. When it changes, a value held
    /// in a slider and a text or number that is not committed are dropped, and an open dropdown closes without a pick.
    pub fn edit_target(mut self, target: impl egui::AsIdSalt) -> Self {
        self.target = IdSalt::new(target);
        self
    }

    /// Sets whether the app can show a file dialog. File items are disabled without one, which is the default.
    pub const fn files(mut self, on: bool) -> Self {
        self.files = on;
        self
    }

    /// Shows the panel and reports what the person did.
    pub fn show(self, ui: &mut Ui) -> PanelOutput {
        let PluginPanel { key, state, target, files } = self;
        let PanelState { panel, values, groups, error } = state;
        let mut out = PanelOutput::default();
        Stack::new().id_salt((key, "items")).fill().scroll(Scroll::vertical()).show(ui, |ui, _| {
            let mut items =
                Items { key, target, files, values, groups, seen: FoldKeys::default(), out: &mut out, sizing: Sizing::FillWidth, budget: MAX_ITEMS };
            items.all(ui, children(panel), 0);
            if let Some(error) = error {
                Notice::new(Tone::Bad, error.clone()).announce(Politeness::Assertive).show(ui);
            }
        });
        out
    }
}

/// What the items of one pass share.
struct Items<'a> {
    key: IdSalt,
    target: IdSalt,
    files: bool,
    values: &'a mut Map<String, Value>,
    groups: &'a mut BTreeMap<FoldKey, bool>,
    /// The groups so far, as [`PanelState::answer`] counts them.
    seen: FoldKeys,
    out: &'a mut PanelOutput,
    /// The width of the fields: their content's in a row, so they stand side by side, else the panel's.
    sizing: Sizing,
    /// How many more items the panel takes.
    budget: usize,
}

impl Items<'_> {
    fn all(&mut self, ui: &mut Ui, items: &[Value], depth: usize) {
        for item in items {
            if self.budget == 0 {
                return;
            }
            self.budget -= 1;
            self.one(ui, item, depth);
        }
    }

    /// Item `item`. A control is named by its `label`, or by its `id` without one, and is left out without an id. An item
    /// of a type the panel does not have is left out.
    fn one(&mut self, ui: &mut Ui, item: &Value, depth: usize) {
        let id = text(item, "id");
        let label = if text(item, "label").is_empty() { id } else { text(item, "label") }.to_owned();
        let enabled = item.get("enabled").and_then(Value::as_bool).unwrap_or(true);
        let fold = self.seen.next(item);
        if let Some(fold) = fold.filter(|_| depth < MAX_DEPTH) {
            self.group(ui, item, fold, label, depth);
            return;
        }
        match text(item, "type") {
            "text" => {
                Text::new(text(item, "text").to_owned()).show(ui);
            }
            "heading" => {
                TitleRow::new(text(item, "text").to_owned()).strength(HeaderStrength::Section).show(ui);
            }
            "separator" => {
                Divider::horizontal().show(ui);
            }
            "row" if depth < MAX_DEPTH => {
                let around = std::mem::replace(&mut self.sizing, Sizing::Content);
                Row::new().wrap(true).show(ui, |ui, _| self.all(ui, children(item), depth + 1));
                self.sizing = around;
            }
            _ if id.is_empty() => {}
            "button" => {
                if clicked(&Button::new(label).id_salt((self.key, id)).enabled(enabled).show(ui)) {
                    self.out.events.push(PanelEvent::Click { target: id.to_owned() });
                }
            }
            "file" => {
                if clicked(&Button::new(label).id_salt((self.key, id)).enabled(enabled && self.files).show(ui)) {
                    self.out.file = Some(FileRequest { target: id.to_owned(), extensions: extensions(item) });
                }
            }
            "string" => self.string(ui, item, id, label),
            "number" | "int" => self.number(ui, item, id, label, enabled),
            "bool" => {
                let on = self.values.get(id).and_then(Value::as_bool).unwrap_or(false);
                let shown = Checkbox::new(Bind::given(on)).label(label).id_salt((self.key, id)).show(ui);
                if let Some(now) = shown.value().copied().filter(|now| *now != on) {
                    self.set(id, json!(now));
                }
            }
            "choice" => self.choice(ui, item, id, label),
            _ => {}
        }
    }

    /// The items of a group under a heading that folds. A folded group's items count as taken, so the items after it are
    /// the ones whose values the state has.
    fn group(&mut self, ui: &mut Ui, item: &Value, fold: FoldKey, label: String, depth: usize) {
        let given = item.get("open").and_then(Value::as_bool).unwrap_or(true);
        let mut open = self.groups.get(&fold).copied().unwrap_or(given);
        let mut drawn = false;
        let around = std::mem::replace(&mut self.sizing, Sizing::FillWidth);
        Section::new(label).id_salt((self.key, "group", &fold)).open(Bind::bound(&mut open)).show(ui, |ui, _| {
            drawn = true;
            self.all(ui, children(item), depth + 1);
        });
        self.sizing = around;
        if !drawn {
            let seen = &mut self.seen;
            each_item(children(item), depth + 1, &mut self.budget, &mut |item| {
                seen.next(item);
            });
        }
        self.groups.insert(fold, open);
    }

    fn string(&mut self, ui: &mut Ui, item: &Value, id: &str, label: String) {
        let lines = if item.get("multiline").and_then(Value::as_bool).unwrap_or(false) { TEXT_LINES } else { 1 };
        let now = self.values.get(id).and_then(Value::as_str).unwrap_or_default().to_owned();
        let mut typed = None;
        Field::new(label.clone()).id_salt((self.key, id)).sizing(self.sizing).show(ui, |ui, _| {
            let shown =
                TextField::new(label.clone(), Bind::given(now.clone())).lines(lines).edit_target(self.target).id_salt((self.key, id)).show(ui);
            typed = shown.events.committed().cloned();
        });
        if let Some(text) = typed.filter(|text| *text != now) {
            self.set(id, json!(text));
        }
    }

    /// A number field, with a slider beside it when the item asks for one. One that takes no value is empty and disabled.
    fn number(&mut self, ui: &mut Ui, item: &Value, id: &str, label: String, enabled: bool) {
        let bounds = NumberBounds::of(item);
        let now = self.values.get(id).and_then(Value::as_f64).unwrap_or(0.0);
        let unit = text(item, "unit");
        // The state takes only answers whose sliders can be shown.
        let slider = numeric_slider(item).ok().flatten();
        let mut typed = None;
        Field::new(label.clone()).id_salt((self.key, id)).sizing(self.sizing).show(ui, |ui, _| {
            if let Some(slider) = &slider {
                let mut field = SliderField::new(label.clone(), Bind::given(now), slider.range.clone())
                    .layout(SliderFieldLayout::Inline)
                    .id_salt((self.key, id))
                    .edit_target(self.target)
                    .enabled(enabled)
                    .typed_decimals(if slider.integer { 0 } else { TYPED_DECIMALS })
                    .commit_typed(true);
                if let Some(step) = slider.step {
                    field = field.step(step);
                }
                if !unit.is_empty() {
                    field = field.unit(unit.to_owned());
                }
                typed = field.show(ui).edit.events.committed().copied();
                return;
            }
            let mut field = NumberField::new(label.clone(), Bind::given(bounds.fits.then_some(now)))
                .range(bounds.min..=bounds.max)
                .enabled(enabled && bounds.fits)
                .edit_target(self.target)
                .id_salt((self.key, id));
            if let Some(step) = number(item, "step").filter(|step| *step > 0.0) {
                field = field.step(if bounds.integer { step.round().max(1.0) } else { step });
            }
            if !unit.is_empty() {
                field = field.unit(unit.to_owned());
            }
            if bounds.integer {
                field = field.commit_decimals(0);
            }
            typed = field.show(ui).edit.events.committed().copied().flatten();
        });
        if let Some(value) = typed.and_then(|n| bounds.fit(n)).filter(|value| value.as_f64() != Some(now)) {
            self.set(id, value);
        }
    }

    /// A dropdown of the item's `options`; with none picked it shows no value.
    fn choice(&mut self, ui: &mut Ui, item: &Value, id: &str, label: String) {
        let listed = item.get("options").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
        let options: Vec<&str> = listed.iter().filter_map(Value::as_str).collect();
        let entries: Vec<Entry<usize>> = options.iter().enumerate().map(|(at, option)| Entry::new(at, (*option).to_owned())).collect();
        let now = self.values.get(id).and_then(Value::as_str).and_then(|value| options.iter().position(|option| *option == value));
        let mut picked = None;
        Field::new(label.clone()).id_salt((self.key, id)).sizing(self.sizing).show(ui, |ui, _| {
            // The place past the last names no entry: nothing is picked.
            let value = now.unwrap_or(entries.len());
            let shown = Select::new(label.clone(), Bind::given(value), &entries).edit_target(self.target).id_salt((self.key, id)).show(ui);
            picked = shown.events.committed().copied();
        });
        if let Some(option) = picked.filter(|at| Some(*at) != now).and_then(|at| options.get(at)) {
            self.set(id, json!(option));
        }
    }

    /// Field `id` was set to `value`.
    fn set(&mut self, id: &str, value: Value) {
        self.values.insert(id.to_owned(), value.clone());
        self.out.events.push(PanelEvent::Change { target: id.to_owned(), value });
    }
}
