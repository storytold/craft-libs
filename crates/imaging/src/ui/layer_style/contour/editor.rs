//! `ContourEditorDialog`: the Contour Editor, a stack dialog over the curve editor.

use std::cell::Cell;

use craft_ui::buttons::Button;
use craft_ui::contract::{Bind, BodyCx, Entry, Show as _, ShowContainer as _, clicked};
use craft_ui::dialog::{ButtonPlace, DialogId, DialogResult, DialogStack, StackDialog, dialog_id};
use craft_ui::form::{Field, FieldGroup};
use craft_ui::layout_components::Row;
use craft_ui::patterns::form_dialogs::{FormDialog, FormReset};
use craft_ui::pickers::Select;
use craft_ui::runtime::env::Env;
use craft_ui::runtime::focus::{self, FocusTarget};
use craft_ui::runtime::measure;
use craft_ui::sections::{DialogRole, FooterButton};
use craft_ui::text::TextField;
use egui::Ui;

use super::{ContourAction, ContourRequest, ContourSampler, ContourWords, from_curve, to_curve};
use crate::layer_style::Contour;
use crate::ui::curve::CurveEditor;

/// What the dialog edits: the contour, and the name of a New contour while its name row shows.
#[derive(Clone, Debug, PartialEq)]
struct Draft {
    contour: Contour,
    naming: Option<String>,
}

impl Default for Draft {
    fn default() -> Self {
        Draft { contour: Contour::linear(), naming: None }
    }
}

#[derive(Clone, Copy)]
enum Extra {
    Load,
    Save,
    New,
}

/// The Contour Editor: a Preset select, the contour's curve (corner points, at most [`Contour::MAX_POINTS`], 256
/// levels, in percent) with Input, Output and Corner fields, and Load, Save and New buttons. OK answers the contour,
/// Cancel nothing. New asks for a name in a row above the fields; Load, Save and a named New are reported through
/// [`take_action`](ContourEditorDialog::take_action). The values are live: [`current`](ContourEditorDialog::current)
/// holds the contour as edited.
pub struct ContourEditorDialog {
    id: DialogId,
    key: String,
    initial: Contour,
    draft: Draft,
    reset: FormReset<Draft>,
    sampler: Option<ContourSampler>,
    /// The last pass changed the contour, or the host reset it between that pass and the one before.
    changed: bool,
    /// The host's Reset changed the contour since the last pass.
    changed_since: bool,
    action: Option<ContourAction>,
    focus_name: bool,
}

impl ContourEditorDialog {
    /// The editor on the contour of `request`.
    pub fn new(request: ContourRequest) -> Self {
        let draft = Draft { contour: request.contour.clone(), naming: None };
        ContourEditorDialog {
            id: dialog_id("contourEditor"),
            key: request.key,
            initial: request.contour,
            reset: FormReset::new(draft.clone()),
            draft,
            sampler: None,
            changed: false,
            changed_since: false,
            action: None,
            focus_name: false,
        }
    }

    /// The interpolation of the points, as the engine does it. Without it the curve is a monotone cubic.
    #[must_use]
    pub fn sampler(mut self, sampler: ContourSampler) -> Self {
        self.sampler = Some(sampler);
        self
    }

    /// What the request named.
    pub fn key(&self) -> &str {
        &self.key
    }

    /// The contour the dialog opened with.
    pub fn initial(&self) -> &Contour {
        &self.initial
    }

    /// The contour as edited.
    pub fn current(&self) -> &Contour {
        &self.draft.contour
    }

    /// The contour changed in the last pass. A Reset of the host is reported at once and in the next pass.
    pub fn changed(&self) -> bool {
        self.changed || self.changed_since
    }

    /// The contour is the one the dialog opened with.
    pub fn unchanged(&self) -> bool {
        self.draft.contour == self.initial
    }

    /// The library action the last pass asked for, once.
    pub fn take_action(&mut self) -> Option<ContourAction> {
        self.action.take()
    }
}

impl StackDialog for ContourEditorDialog {
    type Result = Contour;

    fn id(&self) -> DialogId {
        self.id
    }

    fn show(&mut self, ui: &mut Ui, _: &DialogStack) -> Option<DialogResult<Contour>> {
        let words = Env::of(ui).words::<ContourWords>();
        let before = self.draft.contour.clone();
        let extras = [(Extra::Load, &words.load), (Extra::Save, &words.save), (Extra::New, &words.new)];
        let named = Cell::new(false);
        // A measuring run leaves the focus of the name field, and a Reset since the last pass, to the real run.
        let measuring = measure::active(ui.ctx());
        let focus_name = !measuring && std::mem::take(&mut self.focus_name);
        let sampler = self.sampler;
        let shown = FormDialog::new(words.editor.clone(), Bind::bound(&mut self.draft))
            .hosted_reset(&mut self.reset)
            .outer_gesture(true)
            .history(true)
            .extra_buttons(extras.iter().map(|(_, label)| FooterButton::new((*label).clone(), DialogRole::Other).stays_open(true)))
            .shaped(|dialog| dialog.button_place(ButtonPlace::Side))
            .show(ui, |ui, _, draft| {
                FieldGroup::new(words.preset.clone()).show(ui, |ui, _| {
                    Field::new(words.preset.clone()).show(ui, |ui, _| {
                        let entries: Vec<Entry<String>> = Contour::presets()
                            .into_iter()
                            .map(|preset| Entry::new(preset.name.clone(), words.contour_name(&preset.name).to_owned()))
                            .collect();
                        let mut name = draft.contour.name.clone();
                        let picked = Select::new(words.preset.clone(), Bind::bound(&mut name), &entries)
                            .placeholder(words.contour_name(&draft.contour.name).to_owned())
                            .show(ui);
                        if let Some(preset) = picked.value().and_then(|name| Contour::preset(name)) {
                            draft.contour = preset;
                        }
                    });
                });
                let mut curve = to_curve(&draft.contour);
                let graph_name = match draft.contour.name.is_empty() {
                    true => words.editor.as_str().to_owned(),
                    false => words.contour_name(&draft.contour.name).to_owned(),
                };
                let naming = &mut draft.naming;
                let between = |ui: &mut Ui, _: &mut BodyCx<'_>| {
                    let Some(text) = naming.as_mut() else { return };
                    Row::new().show(ui, |ui, _| {
                        Field::new(words.name.clone()).show(ui, |ui, _| {
                            let field = TextField::new(words.name.clone(), Bind::bound(text)).show(ui);
                            if focus_name {
                                focus::request(ui.ctx(), FocusTarget::Id(field.response.id));
                            }
                            named.set(named.get() || field.submitted);
                        });
                        if clicked(&Button::new(words.new.clone()).show(ui)) {
                            named.set(true);
                        }
                    });
                };
                let mut editor = CurveEditor::new(graph_name, Bind::bound(&mut curve))
                    .levels(255)
                    .max_points(Contour::MAX_POINTS)
                    .bars(false)
                    .percent()
                    .corners()
                    .between(between);
                if let Some(sampler) = sampler {
                    editor = editor.sampler(sampler);
                }
                let edit = editor.show(ui);
                if let Some(next) = edit.events.value().and_then(|curve| from_curve(curve, &draft.contour.name)) {
                    draft.contour = next.edited();
                }
                true
            });

        if named.get()
            && let Some(typed) = self.draft.naming.take()
        {
            let name = if typed.trim().is_empty() { self.draft.contour.name.clone() } else { typed };
            let new = Contour { name, points: self.draft.contour.points.clone() };
            self.draft.contour.clone_from(&new);
            self.action = Some(ContourAction::New(new));
        }
        let extra = shown.picked.and_then(|at| extras.get(at.checked_sub(2)?)).map(|(which, _)| *which);
        match extra {
            Some(Extra::Load) => self.action = Some(ContourAction::Load),
            Some(Extra::Save) => self.action = Some(ContourAction::Save),
            Some(Extra::New) if self.draft.naming.is_none() => {
                self.draft.naming = Some(words.suggested_name.as_str().to_owned());
                self.focus_name = true;
            }
            _ => {}
        }
        if !measuring {
            self.changed = std::mem::take(&mut self.changed_since) || self.draft.contour != before;
        }
        match (shown.accepted, shown.closed) {
            (Some(draft), _) => Some(DialogResult::Ok(draft.contour)),
            (None, Some(_)) => Some(DialogResult::Cancel),
            (None, None) => None,
        }
    }

    fn can_reset(&self) -> bool {
        self.reset.can_reset(&self.draft)
    }

    fn reset(&mut self, ctx: &egui::Context) -> bool {
        let before = self.draft.contour.clone();
        let reset = self.reset.reset(ctx, &mut self.draft);
        self.changed_since |= self.draft.contour != before;
        reset
    }
}
