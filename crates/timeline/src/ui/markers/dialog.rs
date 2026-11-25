//! The Marker dialog: the draft it edits, its result and the dialog itself.

use craft_ui::choice::{RadioGroup, Swatch};
use craft_ui::contract::{Bind, Show as _, ShowContainer as _};
use craft_ui::dialog::{ButtonPlace, DialogId, DialogResult, DialogStack, StackDialog, dialog_id};
use craft_ui::form::{Field, FieldGroup};
use craft_ui::layout_components::Row;
use craft_ui::patterns::form_dialogs::FormDialog;
use craft_ui::runtime::env::Env;
use craft_ui::sections::{DialogRole, FooterButton};
use craft_ui::text::TextField;
use egui::{Color32, Ui};

use std::sync::Arc;

use craft_ui::runtime::env::Label;

use super::MarkerWords;
use crate::interchange::MarkerKind;
use crate::markers::{Marker, MarkerColor, MarkerId, Srgb8};
use crate::time::Tick;
use crate::timecode::TimeFormat;
use crate::ui::{TimecodeField, TimelineWords, label_palette};

/// The Comments field's height in lines (EffectCraft `markers_ui.rs:151`).
const COMMENT_ROWS: usize = 3;
/// The sixteen label colours.
const LABELS: u8 = 16;

/// The marker as the dialog edits it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct MarkerDraft {
    /// The marker's name.
    pub name: String,
    /// The marker's comment.
    pub comment: String,
    /// The marker's start time.
    pub start: Tick,
    /// The marker's duration; zero for a point marker.
    pub duration: Tick,
    /// The marker's colour label.
    pub color: MarkerColor,
    /// The marker's author.
    pub author: String,
    /// The marker's type.
    pub kind: MarkerKind,
    /// The marker's web address.
    pub url: String,
    /// Whether the marker is a range; off saves a duration of zero.
    pub range: bool,
    /// A colour of the marker's own, in place of its label's.
    pub custom: Option<Srgb8>,
}

/// Which fields the Marker dialog shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum MarkerFields {
    /// Name, time, duration, comments and the label colours.
    #[default]
    Basic,
    /// Basic plus Author, Range, Type, URL with Open Link, custom swatches, the owner line and the start time in the
    /// title: one arrangement.
    Review,
}

/// What the Marker dialog answers with.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct MarkerDialogResult {
    /// The marker the dialog edited.
    pub marker: MarkerId,
    /// What the user chose.
    pub action: MarkerDialogAction,
}

/// OK with the edited values, Delete, or Previous / Next (Premiere's: the edits are kept and the app opens the
/// dialog again on the neighbouring marker).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum MarkerDialogAction {
    /// OK: keep the edited values.
    Save(MarkerDraft),
    /// Remove the marker.
    Delete,
    /// Keep the edits and open the dialog on the previous marker.
    SaveAndPrevious(MarkerDraft),
    /// Keep the edits and open the dialog on the next marker.
    SaveAndNext(MarkerDraft),
}

/// Premiere's Marker dialog on the dialog host: Name, Time and Duration (timecode fields), Comments (multi-line),
/// Marker Color (the label swatches, one radio group), Delete, Previous and Next, and OK / Cancel. Enter in a
/// single-line field is OK; Escape is Cancel; Tab walks the fields in the order they show. Result: a
/// [`MarkerDialogResult`].
#[derive(Clone, PartialEq, craft_ui::contract::Pattern)]
pub struct MarkerDialog {
    id: MarkerId,
    draft: MarkerDraft,
    format: TimeFormat,
}

impl MarkerDialog {
    /// A dialog editing `marker`, with times shown in `format`.
    pub fn new(marker: &Marker, format: TimeFormat) -> Self {
        let draft = MarkerDraft {
            name: marker.name.clone(),
            comment: marker.comment.clone(),
            start: marker.start,
            duration: marker.duration,
            color: marker.color,
            ..MarkerDraft::default() // P3(timeline-w7): tl.T47
        };
        MarkerDialog { id: marker.id, draft, format }
    }

    /// Which fields the dialog shows.
    pub fn fields(self, fields: MarkerFields) -> Self {
        let _ = (self, fields);
        todo!("tl.T46")
    }

    /// The draft the dialog starts from.
    pub fn draft(self, draft: MarkerDraft) -> Self {
        let _ = (self, draft);
        todo!("tl.T47")
    }

    /// The custom swatches the Review fields offer, each named.
    pub fn custom_colors(self, colors: Vec<(Label, Srgb8)>) -> Self {
        let _ = (self, colors);
        todo!("tl.T47")
    }

    /// The owner line of the Review fields.
    pub fn owner(self, owner: Label) -> Self {
        let _ = (self, owner);
        todo!("tl.T47")
    }

    /// Whether Previous and Next have a marker to go to.
    pub fn neighbours(self, previous: bool, next: bool) -> Self {
        let _ = (self, previous, next);
        todo!("tl.T47")
    }

    /// The rule that turns the URL field's text into the address Open Link opens; `None` is an invalid address.
    pub fn link_rule(self, rule: impl Fn(&str) -> Option<String> + Send + Sync + 'static) -> Self {
        let _ = (self, rule);
        todo!("tl.T47")
    }

    /// An error shown on the first pass.
    pub fn error(self, error: Label) -> Self {
        let _ = (self, error);
        todo!("tl.T47")
    }

    /// The key of the dialog's form and the prefix of its fields' keys.
    pub fn automation_key(self, key: impl Into<Arc<str>>) -> Self {
        let _ = (self, key);
        todo!("tl.T47")
    }

    /// Sets or clears the error line on the dialog held on the stack, as a link failure does.
    pub fn set_error(&mut self, error: Option<Label>) {
        let _ = error;
        todo!("tl.T47")
    }

    /// Whether Add Color was pressed since the last call.
    pub fn take_add_color(&mut self) -> bool {
        todo!("tl.T47")
    }

    /// Chooses `color` as the marker's custom colour.
    pub fn choose_custom(&mut self, color: Srgb8) {
        let _ = color;
        todo!("tl.T47")
    }

    /// The draft as the dialog holds it now.
    pub fn draft_value(&self) -> &MarkerDraft {
        todo!("tl.T47")
    }
}

/// The footer buttons beyond OK and Cancel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Extra {
    Delete,
    Previous,
    Next,
}

impl StackDialog for MarkerDialog {
    type Result = MarkerDialogResult;

    fn id(&self) -> DialogId {
        dialog_id("timeline-marker")
    }

    // effectcraft: crates/ui-egui/src/panels/markers_ui.rs:124 `dialog`, `:47` `MarkerDraft`; layout as Premiere's
    // Marker dialog.
    fn show(&mut self, ui: &mut Ui, _: &DialogStack) -> Option<DialogResult<Self::Result>> {
        let env = Env::of(ui);
        let words = env.words::<MarkerWords>();
        let format = self.format;
        let extras = [(Extra::Delete, &words.delete), (Extra::Previous, &words.previous), (Extra::Next, &words.next)];
        let shown = FormDialog::new(words.title.clone(), Bind::bound(&mut self.draft))
            .outer_gesture(true)
            .extra_buttons(extras.iter().map(|(_, label)| FooterButton::new((*label).clone(), DialogRole::Other)))
            .shaped(|dialog| dialog.button_place(ButtonPlace::Side))
            .show(ui, |ui, form, draft| {
                let timeline_words = Env::of(ui).words::<TimelineWords>();
                let palette = label_palette(&form.env);
                FieldGroup::new(words.title.clone()).show(ui, |ui, _| {
                    Field::new(words.name.clone()).show(ui, |ui, _| {
                        TextField::new(words.name.clone(), Bind::bound(&mut draft.name)).show(ui);
                    });
                    Field::new(words.time.clone()).show(ui, |ui, _| {
                        let _ = TimecodeField::new(words.time.clone(), Bind::bound(&mut draft.start), format).show(ui);
                    });
                    Field::new(words.duration.clone()).show(ui, |ui, _| {
                        let _ = TimecodeField::new(words.duration.clone(), Bind::bound(&mut draft.duration), format).show(ui);
                    });
                    Field::new(words.comment.clone()).show(ui, |ui, _| {
                        TextField::new(words.comment.clone(), Bind::bound(&mut draft.comment)).lines(COMMENT_ROWS).show(ui);
                    });
                    Field::new(words.color.clone()).show(ui, |ui, _| {
                        let mut chosen = draft.color.0;
                        RadioGroup::new(words.color.clone(), Bind::bound(&mut chosen)).show(ui, |ui, _| {
                            Row::new().show(ui, |ui, _| {
                                for n in 0..LABELS {
                                    let label = MarkerColor(n);
                                    Swatch::new(timeline_words.label_name(label).to_owned(), srgba(palette.0[usize::from(n)])).member(n).show(ui);
                                }
                            });
                        });
                        draft.color = MarkerColor(chosen);
                    });
                });
                true
            });
        let answer = |action| Some(DialogResult::Ok(MarkerDialogResult { marker: self.id, action }));
        if let Some((extra, _)) = shown.picked.and_then(|at| extras.get(at.checked_sub(2)?)) {
            return match extra {
                Extra::Delete => answer(MarkerDialogAction::Delete),
                Extra::Previous => answer(MarkerDialogAction::SaveAndPrevious(self.draft.clone())),
                Extra::Next => answer(MarkerDialogAction::SaveAndNext(self.draft.clone())),
            };
        }
        match (shown.accepted, shown.closed) {
            (Some(draft), _) => answer(MarkerDialogAction::Save(draft)),
            (None, Some(_)) => Some(DialogResult::Cancel),
            (None, None) => None,
        }
    }
}

/// `color` as the theme's colour type.
fn srgba(color: Color32) -> craft_theme::Srgba {
    let channel = |value: u8| f32::from(value) / 255.0;
    craft_theme::Srgba { r: channel(color.r()), g: channel(color.g()), b: channel(color.b()), a: channel(color.a()) }
}
