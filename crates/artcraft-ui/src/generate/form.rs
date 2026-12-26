//! The form: the description of the picture, and its model, shape and size.

use craft_behavior::EditPolicy;
use craft_theme::variant::Tone;
use craft_ui::buttons::Button;
use craft_ui::contract::{Bind, Entry, Gap, Props as _, Show as _, ShowContainer as _, Sizing, clicked};
use craft_ui::display::Text;
use craft_ui::form::{Field, FieldGroup, Help};
use craft_ui::layout_components::{Row, Stack};
use craft_ui::pickers::Select;
use craft_ui::runtime::env::{Env, Label};
use craft_ui::runtime::focus::FocusRequest;
use craft_ui::style::TypeRole;
use craft_ui::text::TextField;
use egui::Ui;

use super::ask::{chosen, too_long};
use super::view::{Draft, GenerateAction, GenerateView, ModelChoice, Models};
use crate::look::busy;
use crate::words::ArtCraftWords;

/// Shows the form over `draft`. The description takes the focus with `take_focus`.
pub(crate) fn form(ui: &mut Ui, words: &ArtCraftWords, view: &GenerateView, draft: &mut Draft, take_focus: bool) -> Option<GenerateAction> {
    let mut action = None;
    Stack::new().fill_width().gap(Gap::Stack).id_salt("form").show(ui, |ui, _| {
        Text::new(words.describe.clone()).role(TypeRole::BodyStrong).show(ui);
        let over = too_long(view, draft).map(|over| words.too_long.text(over, &Env::of(ui).format().integer(over)));
        let mut field = TextField::new(words.describe.clone(), Bind::bound(&mut draft.description))
            .lines(4)
            .max_lines(8)
            .sizing(Sizing::FillWidth)
            .id_salt("description");
        if let Some(over) = &over {
            field = field.description(over.clone());
        }
        if take_focus {
            field = field.request_focus(FocusRequest::Take);
        }
        field.show(ui);
        if let Some(over) = over {
            Text::new(over).role(TypeRole::Label).tone(Tone::Warn).show(ui);
        }
        match &view.models {
            Models::Loading => busy(ui, words.models_loading.clone()),
            Models::Failed => {
                Stack::new().fill_width().gap(Gap::Row).id_salt("models").show(ui, |ui, _| {
                    Text::new(words.models_failed.clone()).show(ui);
                    Row::new().show(ui, |ui, _| {
                        if clicked(&Button::new(words.try_again.clone()).id_salt("retry models").show(ui)) {
                            action = Some(GenerateAction::RetryModels);
                        }
                    });
                });
            }
            Models::Ready(models) => {
                if settings(ui, words, view, models, draft) {
                    action = Some(GenerateAction::Changed);
                }
            }
        }
    });
    action
}

/// The model, the shape and the size, and whether the person changed one.
fn settings(ui: &mut Ui, words: &ArtCraftWords, view: &GenerateView, models: &[ModelChoice], draft: &mut Draft) -> bool {
    let mut changed = false;
    FieldGroup::new(Label::Empty).gap(Gap::Row).id_salt("settings").show(ui, |ui, _| {
        let names: Vec<_> = models.iter().map(|model| (model.key.clone(), Label::from(model.name.clone()))).collect();
        let gone = draft.model.is_some() && chosen(view, draft).is_none();
        let help = gone.then(|| Help::Status(Tone::Warn, words.model_gone.clone()));
        let picked = choice(ui, words, &words.model, &mut draft.model, names, help);
        let model = chosen(view, draft);
        if let Some(model) = model.filter(|_| picked) {
            draft.shape = draft.shape.take().filter(|shape| model.shapes.contains(shape));
            draft.size = draft.size.take().filter(|size| model.sizes.contains(size));
        }
        let shapes = model.map_or(&[][..], |model| &model.shapes);
        let shapes = shapes.iter().filter_map(|shape| Some((shape.clone(), shape.name(words)?))).collect();
        let sizes = model.map_or(&[][..], |model| &model.sizes);
        let sizes = sizes.iter().filter_map(|size| Some((size.clone(), size.name()?))).collect();
        changed |= picked;
        changed |= choice(ui, words, &words.shape, &mut draft.shape, shapes, None);
        changed |= choice(ui, words, &words.size, &mut draft.size, sizes, None);
    });
    changed
}

/// A list named `label` over `value`, and whether the person chose another entry. A value that `named` does not have
/// shows as nothing chosen.
fn choice<T: Clone + PartialEq + Send + Sync + 'static>(
    ui: &mut Ui,
    words: &ArtCraftWords,
    label: &Label,
    value: &mut Option<T>,
    named: Vec<(T, Label)>,
    help: Option<Help>,
) -> bool {
    let entries: Vec<Entry<Option<T>>> = named.into_iter().map(|(value, name)| Entry::new(Some(value), name)).collect();
    let before = value.clone();
    let mut field = Field::new(label.clone()).id_salt(label.as_str());
    if let Some(help) = help {
        field = field.help(help);
    }
    field.show(ui, |ui, _| {
        // Looking through the list changes nothing: each change can clear the shape and the size, and asks for a price.
        Select::new(label.clone(), Bind::bound(&mut *value).policy(EditPolicy::OnCommit), &entries)
            .placeholder(words.choose.clone())
            .unlisted_label(words.choose.clone())
            .enabled(!entries.is_empty())
            .sizing(Sizing::FillWidth)
            .show(ui);
    });
    *value != before
}
