//! Stories of the notes editor.

use craft_theme::variant::Tone;
use craft_ui::contract::{Props as _, Show as _};
use craft_ui::primitives::FlagMark;
use craft_ui::runtime::env::with_env;
use craft_ui::testing::{Drive, StoryData, StoryOutput, story};
use egui::Ui;

use super::{NotesEditor, NotesEditorForm, NotesFlag, NotesFlagPolicy, NotesParagraph, NotesRun, NotesText};
use crate::lists::ListMarker;

/// Speaker notes: an opening paragraph, a key message with a bold lead, two bullets one level in, and a closing line.
fn speaker_notes() -> NotesText {
    let plain = |text: &str| NotesRun::new(text);
    let item = |text: &str| NotesParagraph::new(vec![plain(text)]).list(1, Some(ListMarker::Bullet("•".into())));
    NotesText::new(vec![
        NotesParagraph::new(vec![plain("Welcome everyone and introduce the agenda for the next thirty minutes before taking questions.")]),
        NotesParagraph::new(vec![plain("Key message:").bold(true), plain(" revenue grew in every region, led by the new subscription tier.")]),
        item("Show the regional chart"),
        item("Pause for questions on pricing"),
        NotesParagraph::new(vec![plain("Thank the team and hand over to the next speaker.")]),
    ])
}

fn bullets() -> NotesText {
    let run = |text: &str, bold: bool| NotesRun::new(text).bold(bold);
    let bullet = || Some(ListMarker::Bullet("•".into()));
    NotesText::new(vec![
        NotesParagraph::new(vec![run("Open with ", false), run("the demo", true)]).list(0, bullet()),
        NotesParagraph::new(vec![run("Then the numbers", false)]).list(1, bullet()),
    ])
}

#[story(NotesEditor<'static>, covers = [Default], drive = Drive::Never)]
fn editing_speaker_notes(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let notes = data.value("notes", speaker_notes());
    NotesEditor::new("Notes", notes).show(ui).response.into()
}

#[story(NotesEditor<'static>, covers = [], drive = Drive::Never)]
fn editing_bullets(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let notes = data.value("notes", bullets());
    NotesEditor::new("Notes", notes).show(ui).response.into()
}

#[story(NotesEditor<'static>, covers = [LongText], drive = Drive::Never)]
fn long_text(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let notes = data.value("notes", NotesText::from_plain(&"Speaker notes that wrap across the pane. ".repeat(12)));
    NotesEditor::new("Notes", notes).show(ui).response.into()
}

#[story(NotesEditor<'static>, covers = [], drive = Drive::Never)]
fn read_only(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let notes = data.value("notes", speaker_notes());
    NotesEditor::new("Notes", notes).read_only(true).show(ui).response.into()
}

/// Flagged notes painted with the shared flag mark.
#[story(NotesEditor<'static>, covers = [], drive = Drive::Never)]
fn notes_flagged(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    flagged(ui, data, NotesFlagPolicy::All)
}

/// Empty read-only notes show the empty message.
#[story(NotesEditor<'static>, covers = [], drive = Drive::Never)]
fn notes_read_only_empty(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let notes = data.value("notes", NotesText::from_plain(""));
    NotesEditor::new("Notes", notes).read_only(true).show(ui).response.into()
}

fn flagged(ui: &mut Ui, data: &mut StoryData, policy: NotesFlagPolicy) -> StoryOutput {
    let text = format!("Mispelt {}", "wrappingword".repeat(20));
    let flags = [NotesFlag::new(0..7, Tone::Bad), NotesFlag::new(8..text.chars().count(), Tone::Warn)];
    let notes = data.value("notes", NotesText::from_plain(&text));
    with_env(
        ui,
        |scope| {
            scope.values.set(FlagMark::Wave);
        },
        |ui| NotesEditor::new("Notes", notes).flags(&flags).flag_policy(policy).show(ui).response.into(),
    )
}

/// Focusing and moving the caret hides only its containing flag.
#[story(NotesEditor<'static>, covers = [], drive = Drive::Never)]
fn notes_flags_outside_caret(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    flagged(ui, data, NotesFlagPolicy::OutsideCaret)
}

/// A notes pane measures a two-line minimum while retaining the document editor's arrangement.
#[story(NotesEditor<'static>, covers = [], drive = Drive::Never)]
fn notes_pane(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let notes = data.value("notes", NotesText::from_plain("Introduce the agenda."));
    NotesEditor::new("Notes", notes).form(NotesEditorForm::Pane).show(ui).response.into()
}
