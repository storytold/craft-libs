//! [`PatternFillDialog`].

use super::editor::ANGLE_RANGE;
use std::sync::Arc;

use super::{PatternColors, PatternFillEditor, PatternFillOptions, PatternPickerFn, PatternSwatch, PatternWords};
use craft_theme::Srgba;
use craft_ui::contract::{Bind, CanvasGesture, Sampler as _, ShowContainer as _};
use craft_ui::dialog::{DialogId, DialogResult, DialogStack, FieldRefusal, StackDialog, dialog_id};
use craft_ui::layout_components::Stack;
use craft_ui::patterns::form_dialogs::FormDialog;
use craft_ui::patterns::presets::{PresetPicker, PresetSource};
use craft_ui::runtime::env::Env;
use egui::Ui;
use serde_json::{Value, json};

/// Photoshop's Pattern Fill dialog (Layer, New Fill Layer, Pattern...; a Pattern Fill layer's thumbnail; Layer Content
/// Options): [`PatternFillEditor`] in bitmap mode with OK and Cancel. No Preview check box: the app previews live
/// from [`current`](Self::current) while [`changed`](Self::changed) says the values moved this pass (PhotoCraft's
/// proxy preview).
///
/// OK answers the options; OK with the values it opened with answers them too. When the dialog edits an existing fill
/// the app makes no step for an unchanged edit ([`unchanged`](Self::unchanged)); a new fill layer is made whatever
/// the values (PhotoCraft). Cancel answers nothing. Enter is OK, Esc Cancel.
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
    changed: bool,
    canvas: Option<egui::Id>,
    /// Whether the dialog is open: bound to the form's open state, so the host's dialog closes with it.
    open: bool,
    /// The editor shows the "Create a new preset from this pattern" button.
    new_preset: bool,
    /// The pattern of each press of that button the app has not taken yet, oldest first.
    new_presets: Vec<String>,
}

impl PatternFillDialog {
    /// The dialog editing `options`, offering `swatches`.
    pub fn new(options: PatternFillOptions, swatches: Vec<PatternSwatch>) -> Self {
        PatternFillDialog {
            id: dialog_id("patternFill"),
            initial: options.clone(),
            current: options,
            swatches,
            patterns: None,
            pattern_picker: None,
            changed: false,
            canvas: None,
            open: true,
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

    /// The canvas whose primary drag moves the pattern while Link with Layer is on: the body passes
    /// that gesture to it each pass.
    #[must_use]
    pub fn canvas(mut self, canvas: egui::Id) -> Self {
        self.canvas = Some(canvas);
        self
    }

    /// Sets the pattern's phase, as the app's canvas drag does (M-12); [`changed`](Self::changed) reports it so the
    /// app refreshes its preview.
    pub fn set_phase(&mut self, phase: [f64; 2]) {
        self.current.phase = phase;
        self.changed = true;
    }

    /// The values the fields show now, for the app's live preview.
    pub fn current(&self) -> &PatternFillOptions {
        &self.current
    }

    /// Whether the values changed in the last pass the dialog drew (the app refreshes its preview).
    pub fn changed(&self) -> bool {
        self.changed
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
        self.changed = true;
        Ok(())
    }

    /// Sets every field of `fields` or none: a refusal puts the values back as they were, a stored fractional
    /// scale included (setting it back through [`set_json_field`](Self::set_json_field) would round it).
    fn set_json_fields(&mut self, ctx: &egui::Context, fields: &[(String, Value)]) -> Result<(), String> {
        let (before, changed) = (self.current.clone(), self.changed);
        for (field, value) in fields {
            if let Err(refusal) = self.set_json_field(ctx, field, value.clone()) {
                (self.current, self.changed) = (before, changed);
                return Err(refusal);
            }
        }
        Ok(())
    }

    /// Answers the current values, as OK does.
    fn confirm(&mut self, _ctx: &egui::Context) -> Option<Self::Result> {
        Some(self.current.clone())
    }

    fn id(&self) -> DialogId {
        self.id
    }

    fn show(&mut self, ui: &mut Ui, _: &DialogStack) -> Option<DialogResult<PatternFillOptions>> {
        let words = Env::of(ui).words::<PatternWords>();
        let PatternFillDialog { current, swatches, patterns, pattern_picker, changed, canvas, open, new_preset, new_presets, .. } = self;
        let before = current.clone();
        // The body may run twice in a pass (a measuring run, then the real one): the last run's press counts, once.
        let mut copied = false;
        let form = FormDialog::new(words.title.clone(), Bind::bound(&mut *current)).opened(Bind::bound(open));
        let shown = form.show(ui, |ui, _, value| {
            // While Link with Layer is on, a drag on the document moves the pattern: the modal layer lets that press
            // through to the canvas, and the app's drag sets the phase.
            let link = value.link && value.colors.is_none();
            Stack::new().show(ui, |ui, cx| {
                if let (Some(canvas), true) = (*canvas, link) {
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
                copied = editor.show(ui).new_preset;
            });
            true
        });
        if copied {
            new_presets.push(current.pattern.clone());
        }
        *changed = *current != before;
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
