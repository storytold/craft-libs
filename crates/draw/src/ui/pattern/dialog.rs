//! [`PatternFillDialog`].

use super::editor::ANGLE_RANGE;
use std::sync::Arc;

use super::{PatternColors, PatternFillEditor, PatternFillOptions, PatternPickerFn, PatternSwatch, PatternWords};
use craft_theme::Srgba;
use craft_ui::contract::{Bind, CanvasGesture, Sampler as _, ShowContainer as _};
use craft_ui::dialog::{Alert, DialogId, DialogResult, DialogStack, FieldRefusal, StackDialog, dialog_id};
use craft_ui::layout_components::Stack;
use craft_ui::patterns::form_dialogs::{FormDialog, FormReset};
use craft_ui::patterns::presets::{PresetPicker, PresetSource};
use craft_ui::runtime::env::{Env, Label};
use craft_ui::runtime::measure;
use craft_ui::sections::DialogRole;
use craft_ui::text::{RangeAlert, TextWords};
use egui::Ui;
use serde_json::{Value, json};
use std::cell::Cell;

/// Photoshop's Pattern Fill dialog (Layer, New Fill Layer, Pattern...; a Pattern Fill layer's thumbnail; Layer Content
/// Options): [`PatternFillEditor`] in bitmap mode with OK and Cancel. No Preview check box: the app previews live
/// from [`current`](Self::current) while [`changed`](Self::changed) says the values moved this pass (PhotoCraft's
/// proxy preview).
///
/// OK answers the options; OK with the values it opened with answers them too. When the dialog edits an existing fill
/// the app makes no step for an unchanged edit ([`unchanged`](Self::unchanged)); a new fill layer is made whatever
/// the values (PhotoCraft). Cancel answers nothing. Enter is OK, Esc Cancel.
///
/// A value typed into the Scale or the Angle field outside its range, or a Scale with a fraction, inserts the closest
/// value and holds the reference's "Closest value inserted" alert, titled like the dialog, for
/// [`take_range_alert`](Self::take_range_alert); the host opens it over the dialog. The Enter or OK that commits such
/// a value does not confirm: the dialog stays open on the closest value, and the next Enter or OK confirms. Automation
/// ([`set_json_field`](StackDialog::set_json_field)) holds values to their ranges silently.
///
/// With [`new_preset`](Self::new_preset) the editor shows "Create a new preset from this pattern"; each press leaves
/// the values as they are and raises one action for the app, `{"newPreset": <pattern id>}`, which the app takes with
/// [`DialogHost::take_actions`](craft_ui::dialog::DialogHost::take_actions) and answers by adding a copy to its
/// library. The copies are the app's, so Cancel does not undo them: the host keeps a press the app has not taken when
/// the dialog closes, however it closes.
pub struct PatternFillDialog {
    id: DialogId,
    initial: PatternFillOptions,
    current: PatternFillOptions,
    swatches: Vec<PatternSwatch>,
    patterns: Option<PresetSource<'static, String>>,
    pattern_picker: Option<Arc<PatternPickerFn<'static>>>,
    /// The last pass changed the values, or the values changed between it and the pass before.
    changed: bool,
    /// The values changed since the last pass: the host reset them, or the app or its automation set one.
    changed_since: bool,
    canvas: Option<egui::Id>,
    /// Whether the dialog is open: bound to the form's open state, so the host's dialog closes with it.
    open: bool,
    /// A typed value the editor held to its range, with the scope that words its alert, until the host takes it or the
    /// dialog closes.
    range_alert: Option<(RangeAlert, Env)>,
    /// Whether the pointer press that committed a held value is still down: its release does not confirm either.
    held_press: bool,
    /// The editor shows the "Create a new preset from this pattern" button.
    new_preset: bool,
    /// The pattern of each press of that button the app has not taken yet, oldest first.
    new_presets: Vec<String>,
    reset: FormReset<PatternFillOptions>,
}

impl PatternFillDialog {
    /// The dialog editing `options`, offering `swatches`.
    pub fn new(options: PatternFillOptions, swatches: Vec<PatternSwatch>) -> Self {
        PatternFillDialog {
            id: dialog_id("patternFill"),
            reset: FormReset::new(options.clone()),
            initial: options.clone(),
            current: options,
            swatches,
            patterns: None,
            pattern_picker: None,
            changed: false,
            changed_since: false,
            canvas: None,
            open: true,
            range_alert: None,
            held_press: false,
            new_preset: false,
            new_presets: Vec::new(),
        }
    }

    /// [`PatternFillEditor::patterns`]: the host's library rows, folders and patterns, in place of the flat swatches.
    /// The `pattern` field still takes only one of the swatches.
    #[must_use]
    pub fn patterns(mut self, patterns: PresetSource<'static, String>) -> Self {
        self.patterns = Some(patterns);
        self
    }

    /// [`PatternFillEditor::pattern_picker`]: the host's settings for the pattern picker, kept while the dialog is
    /// open.
    #[must_use]
    pub fn pattern_picker(mut self, adjust: impl for<'p> Fn(PresetPicker<'p, String>) -> PresetPicker<'p, String> + Send + Sync + 'static) -> Self {
        self.pattern_picker = Some(Arc::new(adjust));
        self
    }

    /// Shows the "Create a new preset from this pattern" button right of the pattern picker; the app takes its presses
    /// with [`DialogHost::take_actions`](craft_ui::dialog::DialogHost::take_actions), also after the dialog closed. Off
    /// by default.
    #[must_use]
    pub fn new_preset(mut self) -> Self {
        self.new_preset = true;
        self
    }

    /// The canvas whose primary drag moves a bitmap pattern, with Link with Layer on or off: the body passes that
    /// gesture to it each pass, and the app runs the drag.
    #[must_use]
    pub fn canvas(mut self, canvas: egui::Id) -> Self {
        self.canvas = Some(canvas);
        self
    }

    /// Sets the pattern's phase, as the app's canvas drag does (M-12); [`changed`](Self::changed) reports it so the
    /// app refreshes its preview.
    pub fn set_phase(&mut self, phase: [f64; 2]) {
        self.current.phase = phase;
        self.changed_since = true;
    }

    /// The values the fields show now, for the app's live preview.
    pub fn current(&self) -> &PatternFillOptions {
        &self.current
    }

    /// Whether the values changed in the last pass the dialog drew (the app refreshes its preview). A change between two
    /// passes, such as a Reset of the host or a set field, is reported at once and in the next pass.
    pub fn changed(&self) -> bool {
        self.changed || self.changed_since
    }

    /// The typed value the editor held to its range, while its alert waits for
    /// [`take_range_alert`](Self::take_range_alert): its range, and whether it is worded as a whole number.
    pub fn range_alert(&self) -> Option<&RangeAlert> {
        self.range_alert.as_ref().map(|(alert, _)| alert)
    }

    /// The alert for a typed value the editor held to its range, once, titled like the dialog ("Pattern Fill"): "An
    /// integer between 1 and 1000 is required. Closest value inserted." for Scale, "A number between -360.00 and 360.00
    /// is required. Closest value inserted." for Angle, the numbers in the scope's language with no digit groups. The
    /// host opens it over the dialog.
    pub fn take_range_alert(&mut self) -> Option<Alert<'static>> {
        let (alert, env) = self.range_alert.take()?;
        let (texts, units) = (env.words::<TextWords>(), env.units());
        let low = units.number_ungrouped(*alert.range.start(), alert.decimals.clone());
        let high = units.number_ungrouped(*alert.range.end(), alert.decimals.clone());
        let sentence = if alert.whole { &texts.range_integer } else { &texts.range_number };
        let message = Label::from(sentence.fill(&[("low", low.as_str()), ("high", high.as_str())]));
        Some(Alert::new(env.words::<PatternWords>().title.clone(), message))
    }

    /// Whether the current values equal the ones it opened with. Only the edit of an existing fill skips its history
    /// step on this; creating a new fill layer ignores it.
    pub fn unchanged(&self) -> bool {
        self.current == self.initial
    }
}

impl StackDialog for PatternFillDialog {
    type Result = PatternFillOptions;

    /// `pattern`, `scale`, `angle`, `link`, `phase` (`[x, y]`) and `colors` (`{foreground, background}` in the
    /// `Srgba` form, `null` in bitmap mode).
    fn json_fields(&self) -> Option<Value> {
        let options = &self.current;
        let colors = options.colors.map(|colors| json!({ "foreground": colors.foreground, "background": colors.background }));
        Some(json!({
            "pattern": options.pattern,
            "scale": options.scale,
            "angle": options.angle,
            "link": options.link,
            "phase": options.phase,
            "colors": colors,
        }))
    }

    /// Sets a field as the editor's row does: `pattern` takes one of the swatches, `scale` is rounded to a whole
    /// percent, and `scale` and `angle` are held to their ranges. The bitmap rows (`scale`, `angle`, `link`, `phase`)
    /// refuse as inactive in preset mode, and `colors` in bitmap mode.
    fn set_json_field(&mut self, _ctx: &egui::Context, field: &str, value: Value) -> Result<(), String> {
        let rejects = || FieldRefusal::Rejects(&value).message(field);
        let preset = self.current.colors.is_some();
        let bitmap_row = matches!(field, "scale" | "angle" | "link" | "phase");
        if (bitmap_row && preset) || (field == "colors" && !preset) {
            return Err(FieldRefusal::Inactive.message(field));
        }
        let options = &mut self.current;
        match field {
            "pattern" => {
                let pattern = value.as_str().filter(|id| self.swatches.iter().any(|swatch| swatch.id == *id)).ok_or_else(rejects)?;
                options.pattern = pattern.to_owned();
            }
            "scale" => {
                let scale = value.as_f64().ok_or_else(rejects)?.round();
                options.scale = scale.clamp(*PatternFillOptions::SCALE.start(), *PatternFillOptions::SCALE.end());
            }
            "angle" => options.angle = value.as_f64().ok_or_else(rejects)?.clamp(*ANGLE_RANGE.start(), *ANGLE_RANGE.end()),
            "link" => options.link = value.as_bool().ok_or_else(rejects)?,
            "phase" => options.phase = serde_json::from_value::<[f64; 2]>(value.clone()).map_err(|_| rejects())?,
            "colors" => {
                let color = |key: &str| value.get(key).and_then(|color| serde_json::from_value::<Srgba>(color.clone()).ok());
                let (Some(foreground), Some(background)) = (color("foreground"), color("background")) else { return Err(rejects()) };
                options.colors = Some(PatternColors::new(foreground, background));
            }
            _ => return Err(FieldRefusal::Unknown.message(field)),
        }
        self.changed_since = true;
        Ok(())
    }

    /// Sets every field of `fields` or none: a refusal puts the values back as they were, a stored fractional
    /// scale included (setting it back through [`set_json_field`](Self::set_json_field) would round it).
    fn set_json_fields(&mut self, ctx: &egui::Context, fields: &[(String, Value)]) -> Result<(), String> {
        let (before, changed) = (self.current.clone(), self.changed_since);
        for (field, value) in fields {
            if let Err(refusal) = self.set_json_field(ctx, field, value.clone()) {
                (self.current, self.changed_since) = (before, changed);
                return Err(refusal);
            }
        }
        Ok(())
    }

    /// Answers the current values, as OK does.
    fn confirm(&mut self, _ctx: &egui::Context) -> Option<Self::Result> {
        Some(self.current.clone())
    }

    fn can_reset(&self) -> bool {
        self.reset.can_reset(&self.current)
    }

    fn reset(&mut self, ctx: &egui::Context) -> bool {
        self.changed_since |= self.can_reset();
        self.reset.reset(ctx, &mut self.current)
    }

    fn id(&self) -> DialogId {
        self.id
    }

    fn show(&mut self, ui: &mut Ui, _: &DialogStack) -> Option<DialogResult<PatternFillOptions>> {
        let env = Env::of(ui);
        let words = env.words::<PatternWords>();
        let PatternFillDialog {
            current,
            swatches,
            patterns,
            pattern_picker,
            changed,
            changed_since,
            canvas,
            open,
            range_alert,
            held_press,
            new_preset,
            new_presets,
            reset,
            ..
        } = self;
        let before = current.clone();
        // A typed value held to its range in this pass: the Enter or OK that committed it does not confirm. A click on
        // OK commits the value with its press and would confirm with its release, a later pass, so the guard stays up
        // until that press is released.
        let (down, released) = ui.input(|i| (i.pointer.any_down(), i.pointer.any_released()));
        let held_now = Cell::new(*held_press && (down || released));
        let mut held = None;
        // The body may run twice in a pass (a measuring run, then the real one): the last run's press counts, once.
        let mut copied = false;
        let form = FormDialog::new(words.title.clone(), Bind::bound(&mut *current))
            .opened(Bind::bound(open))
            .hosted_reset(reset)
            .shaped(|dialog| dialog.close_guard(|button, _| button.role() != DialogRole::Accept || !held_now.get()));
        let shown = form.show(ui, |ui, _, value| {
            // A drag on the document moves the pattern, linked with the layer or not: the modal layer lets that press
            // through to the canvas, and the app's drag sets the phase. A preset pattern has no phase to drag.
            let bitmap = value.colors.is_none();
            Stack::new().show(ui, |ui, cx| {
                if let (Some(canvas), true) = (*canvas, bitmap) {
                    cx.pass_canvas_gesture(canvas, CanvasGesture::PRIMARY);
                }
                let mut editor = PatternFillEditor::new(words.pattern.clone(), Bind::bound(&mut *value), swatches);
                if let Some(patterns) = patterns.as_ref() {
                    editor = editor.patterns(patterns);
                }
                if let Some(adjust) = pattern_picker.as_deref() {
                    editor = editor.pattern_picker(adjust);
                }
                if *new_preset {
                    editor = editor.new_preset();
                }
                let shown = editor.show(ui);
                copied = shown.new_preset;
                if let Some(alert) = shown.out_of_range {
                    held_now.set(true);
                    held = Some(alert);
                }
            });
            true
        });
        if copied {
            new_presets.push(current.pattern.clone());
        }
        // A measuring run leaves a change since the last pass to the real run.
        if !measure::active(ui.ctx()) {
            *changed = std::mem::take(changed_since) || *current != before;
        }
        *held_press = held_now.get() && down;
        if shown.accepted.is_some() || shown.closed.is_some() {
            // The dialog closes in this pass: an alert the host has not taken has nothing left to open over.
            *range_alert = None;
        } else if let Some(alert) = held {
            *range_alert = Some((alert, env));
        }
        match (shown.accepted, shown.closed) {
            (Some(options), _) => Some(DialogResult::Ok(options)),
            (None, Some(_)) => Some(DialogResult::Cancel),
            (None, None) => None,
        }
    }

    fn key(&self) -> Option<&str> {
        Some("patternFill")
    }

    /// One `{"newPreset": <pattern id>}` per press of the "Create a new preset from this pattern" button since the
    /// last call, oldest first, so two presses ask for two copies.
    fn take_actions(&mut self) -> Vec<Value> {
        std::mem::take(&mut self.new_presets).into_iter().map(|pattern| json!({ "newPreset": pattern })).collect()
    }
}
