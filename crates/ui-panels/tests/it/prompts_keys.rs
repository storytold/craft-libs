//! `StandardPrompt::answer_key`: an app keeps the key its scripts give one footer button.

use craft_ui::dialog::{DialogHost, PromptChoice, PromptKind, StandardPrompt};
use craft_ui::testing::{Fixture, trial};
use std::cell::RefCell;
use std::rc::Rc;

/// The key scripts press a prompt's answer by: a renamed Proceed must carry the new key alone, and Cancel its own.
#[trial]
fn an_answer_key_renames_only_that_footer_button() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    host.borrow_mut().open(StandardPrompt::new(PromptKind::TrashVectorMask).automation_key("p").answer_key(PromptChoice::Proceed, "confirm"));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.idle(6);
    let tree = fixture.tree();
    assert_eq!(tree.find_key("p.confirm").len(), 1, "the renamed answer carries its new key");
    assert_eq!(tree.find_key("p.cancel").len(), 1, "the other answer keeps its key");
    assert!(tree.find_key("p.ok").is_empty(), "the renamed answer no longer carries the default key");
}

/// The prompt's title rect and the dialog's rect under `look`, in an app that centres its dialogs' titles.
fn prompt_title_and_dialog(look: craft_ui::dialog::PromptLook) -> (egui::Rect, egui::Rect) {
    use craft_ui::contract::Role;
    let host = Rc::new(RefCell::new(DialogHost::new()));
    host.borrow_mut().open(StandardPrompt::new(PromptKind::TrashVectorMask).automation_key("p"));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.root_value(craft_ui::dialog::DialogTitleAlign::Centre).root_value(look);
    fixture.idle(6);
    let row = fixture.by_role(Role::HEADING).first().expect("the prompt has a title").rect;
    // The heading's node spans its row; the title is the text painted in it.
    let title = fixture.texts().iter().find(|run| row.contains(run.rect.center())).expect("the title is painted in its row").rect;
    let dialog = fixture.by_role(Role::DIALOG).into_iter().chain(fixture.by_role(Role::ALERT_DIALOG)).next().expect("the prompt is a dialog").rect;
    (title, dialog)
}

/// A message-box prompt (`PromptLook::Message`) stands apart from an app's centred form dialogs: its title starts at
/// the dialog's start edge, nearer it than a centred one, and the box is wider than the dialog-look prompt.
#[trial]
fn a_message_prompt_starts_its_title_and_is_wider_than_a_dialog_prompt() {
    use craft_ui::dialog::PromptLook;
    let ((dialog_title, dialog_box), (message_title, message_box)) =
        (prompt_title_and_dialog(PromptLook::Dialog), prompt_title_and_dialog(PromptLook::Message));
    let (inset_dialog, inset_message) = (dialog_title.left() - dialog_box.left(), message_title.left() - message_box.left());
    assert!(inset_message < inset_dialog, "the message title ({inset_message}) starts nearer the edge than the centred one ({inset_dialog})");
    assert!(message_box.width() > dialog_box.width(), "the message box ({message_box:?}) is wider than the dialog prompt ({dialog_box:?})");
}

/// The title of the unsaved-changes question, as the share of the free room left of it in its row (0 at the start
/// edge, about 0.5 centred), in an app whose prompts are message boxes and whose dialogs centre their titles.
fn save_question_title_share(look: craft_ui::dialog::SaveQuestionLook) -> f32 {
    use craft_ui::contract::Role;
    use craft_ui::dialog::{HostedUnsavedChangesDialog, PromptLook, UnsavedChangesDialog};
    let host = Rc::new(RefCell::new(DialogHost::new()));
    host.borrow_mut().open(HostedUnsavedChangesDialog::new(UnsavedChangesDialog::new(craft_quit::CloseScope::Close, "saved")));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.root_value(craft_ui::dialog::DialogTitleAlign::Centre).root_value(PromptLook::Message).root_value(look);
    fixture.idle(6);
    let row = fixture.by_role(Role::HEADING).first().expect("the question has a title").rect;
    let title = fixture.texts().iter().find(|run| row.contains(run.rect.center())).expect("the title is painted in its row").rect;
    let free = (row.width() - title.width()).max(1.0);
    (title.left() - row.left()) / free
}

/// An app whose save question is one of its form dialogs (`SaveQuestionLook::Dialog`) centres its title as those
/// dialogs do, though its other prompts are message boxes with the title at the start.
#[trial]
fn a_dialog_look_save_question_centres_its_title_where_message_prompts_start_theirs() {
    use craft_ui::dialog::SaveQuestionLook;
    let (prompt, dialog) = (save_question_title_share(SaveQuestionLook::Prompt), save_question_title_share(SaveQuestionLook::Dialog));
    assert!(prompt < 0.25, "under the prompt look the title starts its row: {prompt}");
    assert!(dialog > 0.25 && dialog < 0.75, "under the dialog look the title stands about the centre: {dialog}");
}

/// The answers' button variants of a prompt under `look`, in an app whose other dialogs have filled buttons at the
/// start edge under a title bar (FilmCraft's).
fn answer_variants(look: craft_ui::dialog::PromptLook) -> Vec<craft_theme::Variant> {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    host.borrow_mut().open(StandardPrompt::new(PromptKind::TrashVectorMask).automation_key("p"));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture
        .root_value(craft_ui::sections::DialogButtonLook::Filled)
        .root_value(craft_ui::sections::DialogFooterLook::Start)
        .root_value(craft_ui::dialog::DialogHeaderLook::Band)
        .root_value(look);
    fixture.idle(6);
    fixture.styles_of(std::any::type_name::<craft_ui::buttons::Button<'static>>()).iter().map(|style| style.variant).collect()
}

/// A message-box prompt (`PromptLook::Message`) gives its answers round ends (`DialogButtonLook::Pill`): the accent
/// answer solid and the other outlined, whatever footer look the app's dialogs take; a dialog-look prompt keeps the
/// app's buttons.
#[trial]
fn a_message_prompt_rounds_its_answers_and_a_dialog_prompt_keeps_the_apps_buttons() {
    use craft_ui::buttons::{FILLED, PILL_ACCEPT, PILL_OUTLINE};
    use craft_ui::dialog::PromptLook;
    let dialog = answer_variants(PromptLook::Dialog);
    assert!(dialog.contains(&FILLED), "the dialog-look prompt keeps the app's filled buttons: {dialog:?}");
    assert!(!dialog.contains(&PILL_ACCEPT) && !dialog.contains(&PILL_OUTLINE), "and no round ends: {dialog:?}");
    let message = answer_variants(PromptLook::Message);
    assert!(message.contains(&PILL_ACCEPT), "the accent answer is a solid pill: {message:?}");
    assert!(message.contains(&PILL_OUTLINE), "the other answer is an outlined pill: {message:?}");
    assert!(!message.contains(&FILLED), "no filled tile is left: {message:?}");
}

/// The OK answer's rect and the title's text rect of a prompt under `look`.
fn answer_and_title(look: craft_ui::dialog::PromptLook) -> (egui::Rect, egui::Rect) {
    use craft_ui::contract::Role;
    let host = Rc::new(RefCell::new(DialogHost::new()));
    host.borrow_mut().open(StandardPrompt::new(PromptKind::TrashVectorMask).automation_key("p"));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.root_value(look);
    fixture.idle(6);
    let ok = fixture.by_label("OK").expect("the prompt has its OK answer").rect;
    let row = fixture.by_role(Role::HEADING).first().expect("the prompt has a title").rect;
    let title = fixture.texts().iter().find(|run| row.contains(run.rect.center())).expect("the title is painted in its row").rect;
    (ok, title)
}

/// A message-box prompt reads at the comfortable density whatever the app's: taller answers and a larger title than
/// a dialog-look prompt at the compact density.
#[trial]
fn a_message_prompt_has_taller_answers_and_a_larger_title() {
    use craft_ui::dialog::PromptLook;
    let ((dialog_ok, dialog_title), (message_ok, message_title)) = (answer_and_title(PromptLook::Dialog), answer_and_title(PromptLook::Message));
    assert!(message_ok.height() > dialog_ok.height() + 2.0, "taller answers: {message_ok:?} against {dialog_ok:?}");
    assert!(message_title.height() > dialog_title.height(), "a larger title: {message_title:?} against {dialog_title:?}");
}
