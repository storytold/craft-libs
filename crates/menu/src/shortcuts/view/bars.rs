//! The bars under the table: the question being asked, the conflict bar, the message after an action, and the
//! counts and problems of the keymap as a whole.

use craft_keymap::keymap::Problem;
use craft_theme::variant::Tone;
use craft_ui::buttons::Button;
use craft_ui::contract::{BodyCx, Props as _, Show as _, ShowContainer as _, clicked};
use craft_ui::display::{Shade, Text};
use craft_ui::layout_components::{Row, Stack};
use craft_ui::notices::{Notice, NoticeAction, NoticeLayout};
use craft_ui::runtime::access::Politeness;
use craft_ui::sections::Section;
use egui::Ui;

use crate::shortcuts::CellEdit;
use crate::shortcuts::message_undoes;
use crate::shortcuts::rows::Filter;
use crate::shortcuts::state::{Answer, DialogState, Env, Prompt, binding_error};
use crate::shortcuts::words::{ShortcutWords, around_chord};

/// The bars for one pass.
pub(super) fn show(ui: &mut Ui, _cx: &mut BodyCx<'_>, env: &mut Env<'_>, state: &mut DialogState) {
    prompt(ui, env, state);
    pending(ui, env, state);
    conflict_bar(ui, env, state);
    message(ui, env, state);
    instructions(ui, env, state);
    info(ui, env, state);
}

/// [`CellEdit::Pending`]: the warning on the chord waiting in a shortcut cell, with Accept and Go to Conflict when it
/// is taken from another command and Undo Changes, then Accept, which can be pressed while a cell is being edited.
fn pending(ui: &mut Ui, env: &mut Env<'_>, state: &mut DialogState) {
    enum Action {
        TakeAndGo,
        Drop,
    }

    if env.options.cell_edit != CellEdit::Pending || !env.options.editable || state.modal() {
        return;
    }
    let words = env.text.words();
    if let Some(p) = state.pending.clone()
        && let Some(text) = &p.text
    {
        let text = around_chord(env.text.rtl(), text, &p.chord);
        let mut notice =
            Notice::new(Tone::Warn, text).id_salt(("shortcuts.pending", p.chord.as_str())).layout(NoticeLayout::Inline).announce(Politeness::Polite);
        notice = env.keyed(notice, "pending");
        let mut actions = Vec::new();
        if !p.holders.is_empty() {
            notice = notice.action(NoticeAction::new(words.accept_and_go_to_conflict.clone()).part("takeAndGo"));
            actions.push(Action::TakeAndGo);
        }
        notice = notice.action(NoticeAction::new(words.undo_changes.clone()).part("undo"));
        actions.push(Action::Drop);
        match notice.show(ui).action.and_then(|at| actions.get(at)) {
            Some(Action::TakeAndGo) => state.accept_pending_and_go(env),
            Some(Action::Drop) => state.drop_pending(),
            None => {}
        }
    }
    let accept = Button::new(words.accept.clone())
        .id_salt("shortcuts.accept")
        .enabled(state.cell_open())
        .tooltip(words.give_this_command_the_pressed_shortcut.clone());
    if clicked(&env.keyed(accept, "accept").show(ui)) {
        state.accept_pending(env);
    }
}

/// [`Options::instructions`](crate::shortcuts::Options::instructions) while no shortcut cell is being edited.
fn instructions(ui: &mut Ui, env: &Env<'_>, state: &DialogState) {
    if let Some(text) = &env.options.instructions
        && !state.cell_open()
        && !state.modal()
    {
        Text::new(text.clone()).shade(Shade::Muted).show(ui);
    }
}

/// The question being asked, with its answers: Save, Don't Save and Cancel, or the confirmation and Cancel.
fn prompt(ui: &mut Ui, env: &mut Env<'_>, state: &mut DialogState) {
    let Some(p) = state.prompt.clone() else { return };
    let words = env.text.words();
    // Each question's own answer has a key of its own (`<dialog>.prompt.delete`).
    let (text, yes, part, no) = match &p {
        Prompt::ResetAll => (words.restore_every_default_shortcut_in_this.as_str().to_owned(), words.reset_all.clone(), "resetAll", None),
        Prompt::DeleteSet(set) => (words.delete_the_set_set.fill(&[("set", set)]), words.delete.clone(), "delete", None),
        Prompt::SaveChanges { set, .. } => {
            (words.save_changes_to_set.fill(&[("set", &env.shown_set_label(set))]), words.save.clone(), "save", Some(words.dont_save.clone()))
        }
    };
    let notice = Notice::new(Tone::Info, text).id_salt("shortcuts.prompt").layout(NoticeLayout::Inline).announce(Politeness::Polite);
    let mut notice = env.keyed(notice, "prompt").action(NoticeAction::new(yes).default_action().part(part));
    if let Some(no) = no.clone() {
        notice = notice.action(NoticeAction::new(no).part("dontSave"));
    }
    notice = notice.action(NoticeAction::new(words.cancel.clone()).part("cancel"));
    let answer = notice.show(ui).action.map(|at| match (at, no.is_some()) {
        (0, _) => Answer::Yes,
        (1, true) => Answer::No,
        _ => Answer::Cancel,
    });
    if let Some(answer) = answer {
        state.answer(env, answer);
    }
}

fn conflict_bar(ui: &mut Ui, env: &mut Env<'_>, state: &mut DialogState) {
    enum Action {
        Take,
        TakeAndGo,
        Keep,
        Dismiss,
    }

    let Some(conflict) = state.visible_conflict(env).cloned() else { return };
    let words = env.text.words();
    let text = conflict.notice_text(env);
    let keep = conflict.can_keep && env.options.allow_keep;
    let notice = Notice::new(Tone::Warn, text)
        .id_salt(("shortcuts.conflict", conflict.revision, keep))
        .layout(NoticeLayout::Inline)
        .announce(Politeness::Polite);
    let mut notice = env.keyed(notice, "conflict");
    let mut actions = Vec::new();
    for (available, label, part, action) in [
        (conflict.can_steal, &words.take_it, "takeIt", Action::Take),
        (conflict.can_steal, &words.accept_and_go_to_conflict, "takeAndGo", Action::TakeAndGo),
        (keep, &words.keep_both, "keepBoth", Action::Keep),
        (true, &words.undo_changes, "undo", Action::Dismiss),
    ] {
        if available {
            notice = notice.action(NoticeAction::new(label.clone()).part(part));
            actions.push(action);
        }
    }
    let out = notice.show(ui);
    match out.action.and_then(|at| actions.get(at)) {
        Some(Action::Take) => state.take_it(env),
        Some(Action::TakeAndGo) => state.take_it_and_go(env),
        Some(Action::Keep) => state.keep_both(env),
        Some(Action::Dismiss) => state.dismiss_conflict(),
        None => {}
    }
}

fn message(ui: &mut Ui, env: &mut Env<'_>, state: &mut DialogState) {
    let Some(m) = state.message.clone() else { return };
    let words = env.text.words();
    let text = around_chord(env.text.rtl(), &m.text, m.chord.as_deref().unwrap_or_default());
    let tone = if m.refused { Tone::Warn } else { Tone::Info };
    let notice = Notice::new(tone, text).id_salt("shortcuts.message").layout(NoticeLayout::Inline).dismiss().announce(Politeness::Polite);
    let mut notice = env.keyed(notice, "message");
    let goto = m.goto.clone();
    // Under `single_undo`, where the footer has Undo that one takes back the reassignment the message reports: the
    // message offers no second.
    let undo = m.undo && message_undoes(env.options) && state.can_undo() && !state.modal();
    if goto.is_some() {
        notice = notice.action(NoticeAction::new(words.go_to_conflict.clone()).part("goToConflict"));
    }
    if undo {
        notice = notice.action(NoticeAction::new(words.undo.clone()).part("undo"));
    }
    let out = notice.show(ui);
    match (out.action, &goto) {
        (Some(0), Some(command)) => state.go_to(env, command),
        (Some(1), Some(_)) | (Some(0), None) if undo => state.undo(env),
        _ => {}
    }
    if out.dismissed {
        state.message = None;
    }
}

/// Clashes, shadows and problems in the keymap as a whole.
fn info(ui: &mut Ui, env: &mut Env<'_>, state: &mut DialogState) {
    let (clashes, shadows) = {
        let built = state.lines(env);
        (built.clashes, built.shadows)
    };
    let problems = env.keymap.problems();
    if clashes == 0 && shadows == 0 && problems.is_empty() {
        return;
    }
    let words = env.text.words();
    let mut conflicts = false;
    Row::new().show(ui, |ui, _| {
        if clashes > 0 {
            let n = clashes as u64;
            let text = words.count_clashes.text(n, &n.to_string());
            conflicts = super::warn_link(ui, env, text, ("clashes", 0), "clashes");
        }
        if shadows > 0 {
            let n = shadows as u64;
            Text::new(words.count_other_scope.text(n, &n.to_string())).shade(Shade::Muted).show(ui);
        }
    });
    if conflicts {
        state.set_filter(Filter::Conflicts);
    }
    if !problems.is_empty() {
        let n = problems.len() as u64;
        let title = words.count_unusable.text(n, &n.to_string());
        Section::new(title).id_salt("problems").initially_open(false).show(ui, |ui, _| {
            Stack::new().show(ui, |ui, _| {
                for problem in &problems {
                    Text::new(problem_text(env, words, problem)).show(ui);
                }
            });
        });
    }
}

fn problem_text(env: &Env<'_>, words: &ShortcutWords, problem: &Problem) -> String {
    match problem {
        Problem::UnknownCommand { key } => words.key_no_command_has_this_name.fill(&[("key", key)]),
        Problem::BadBinding { key, text, error } => {
            let error = binding_error(env, error);
            words.key_text_is_not_a_shortcut.fill(&[("key", key), ("text", text), ("error", &error)])
        }
        Problem::Reserved { key, text } => words.key_text_is_reserved_by_the.fill(&[("key", key), ("text", text)]),
        Problem::UnknownScope { key, text } => words.key_the_scope_in_text_is.fill(&[("key", key), ("text", text)]),
        Problem::DuplicateKey { key } => words.key_listed_more_than_once.fill(&[("key", key)]),
        Problem::Dropped { key, .. } => words.key_part_of_the_entry_was.fill(&[("key", key)]),
        Problem::TooManyCommands { ignored } => {
            let n = *ignored as u64;
            words.count_ignored.text(n, &n.to_string())
        }
        _ => String::new(),
    }
}
