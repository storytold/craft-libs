//! Dialogs whose automatic id changes with whether another dialog is shown.

fn behind_an_if(ui: &mut Ui, state: &mut State) {
    if state.settings_open {
        Dialog::new("Settings").show(ui, |ui, _| settings(ui));
    }
    if state.export_open {
        Dialog::new("Export").show(ui, |ui, _| export(ui)); // reported
    }
    crate::dialog::Dialog::prompt("Sign in").opened(Bind::bound(&mut state.sign_in)).show(ui, |ui, _| sign_in(ui)); // reported
}

fn behind_a_pattern(ui: &mut Ui, state: &State) {
    if let Some(job) = &state.job {
        Dialog::new(job.name()).show(ui, |ui, _| job.body(ui));
    }
    if let Some(note) = &state.note {
        let dialog = Dialog::new(note.name()); // reported
        dialog.resizable(false).show_at(&mut *ui, rect, |ui, _| note.body(ui));
    }
}

fn in_the_else_branch(ui: &mut Ui, other: Option<&mut Ui>, first: bool) {
    if first {
        Dialog::new("One").show(ui, body);
    }
    if let Some(ui) = other {
        Dialog::new("Other").show(ui, body);
    } else {
        Dialog::new("Two").show(ui, body); // reported
    }
}

fn through_a_field_local(state: &mut State, first: bool) {
    if first {
        Dialog::new("One").show(&mut state.panel.ui, body);
    }
    let panel = &mut state.panel;
    let ui = &mut panel.ui;
    Dialog::new("Two").show(ui, body); // reported
}

fn with_the_default_source(ui: &mut Ui, first: bool) {
    if first {
        Dialog::new("One").show(ui, body);
    }
    Dialog::new("Two").id_source(crate::dialog::IdSource::default()).show(ui, body); // reported
    Dialog::new("Three").id_source(Default::default()).show(ui, body); // reported
}

fn built_after_its_declaration(ui: &mut Ui, first: bool) {
    let dialog;
    dialog = Dialog::new("One");
    if first {
        dialog.show(ui, body);
    }
    Dialog::new("Two").show(ui, body); // reported
}

fn after_uneven_arms(ui: &mut Ui, page: Page) {
    match page {
        Page::One => {
            Dialog::new("One").show(ui, body);
        }
        Page::Two => {
            Dialog::new("Two").show(ui, body);
            Dialog::new("Two and a half").show(ui, body);
        }
        _ => {}
    }
    Dialog::new("Help").show(ui, body); // reported
}

fn after_a_loop(ui: &mut Ui, documents: &[Document]) {
    for document in documents {
        Dialog::new(document.name()).show(ui, body);
    }
    let ui = &mut *ui;
    Dialog::new("Help").show(ui, body); // reported
}

fn after_a_short_circuit(ui: &mut Ui, asks: bool) {
    let closed = asks && Dialog::prompt("Close?").show(ui, body).inner;
    Dialog::new("Help").show(ui, body); // reported
}

fn under_one_pattern(ui: &mut Ui, first: bool) {
    if first {
        Dialog::new("One").id_source(IdSource::AutoFor(TypeId::of::<Windows>())).show(ui, body);
    }
    Dialog::new("Two").id_source(IdSource::AutoFor(TypeId::of::<Windows>())).show(ui, body); // reported
}

fn salt_taken_back(ui: &mut Ui, first: bool) {
    if first {
        Dialog::new("One").id_salt("one").id_source(IdSource::Auto).show(ui, body);
    }
    Dialog::new("Two").show(ui, body); // reported
}

fn salt_taken_back_from_a_local(ui: &mut Ui, first: bool) {
    let dialog = Dialog::new("One").id_salt("one");
    if first {
        dialog.id_source(IdSource::Auto).show(ui, body);
    }
    Dialog::new("Two").show(ui, body); // reported
}

fn after_a_skipped_round(ui: &mut Ui, state: &State) {
    for name in ["One", "Two"] {
        if state.skips(name) {
            continue;
        }
        Dialog::new(name).show(ui, body);
    }
    Dialog::new("Three").show(ui, body); // reported
}

fn after_an_open_loop(ui: &mut Ui, state: &mut State) {
    loop {
        Dialog::prompt("Again?").show(ui, body);
        if state.done() {
            break;
        }
    }
    Dialog::new("Help").show(ui, body); // reported
}

/// The name in the loop is not the one after it.
fn after_a_loop_with_the_same_name(ui: &mut Ui, picked: bool, choices: &[bool]) {
    for &picked in choices {
        if picked {
            Dialog::new("Choice").show(ui, body);
        }
    }
    if !picked {
        Dialog::new("Help").show(ui, body); // reported
    }
}

fn after_a_loop_that_never_runs(ui: &mut Ui, first: bool) {
    if first {
        Dialog::new("One").show(ui, body);
    }
    for () in [] {
        return;
    }
    Dialog::new("Two").show(ui, body); // reported
}

fn after_a_labeled_block(ui: &mut Ui, state: &State) {
    'ask: {
        for note in &state.notes {
            if note.quiet {
                break 'ask;
            }
        }
        Dialog::prompt("Close?").show(ui, body);
    }
    Dialog::new("Help").show(ui, body); // reported
}

/// In a release build the first one is not always shown.
fn in_some_builds(ui: &mut Ui, first: bool) {
    if !cfg!(debug_assertions) && first {
        Dialog::new("One").show(ui, body);
    }
    Dialog::new("Two").show(ui, body); // reported
}

/// The first condition is a part of the second one.
fn under_wider_conditions(ui: &mut Ui, other: &mut Ui, state: &State) {
    if let Some(Modal::Export) = state.modal {
        Dialog::new("Export").show(ui, body);
    }
    if state.modal.is_some() {
        Dialog::new("Any").show(ui, body); // reported
    }
    if state.page == Page::One {
        Dialog::new("One").show(other, body);
    }
    if matches!(state.page, Page::One | Page::Two) {
        Dialog::new("One or two").show(other, body); // reported
    }
}

const SHOW: fn(&mut Ui, bool) = |ui, first| {
    if first {
        Dialog::new("One").show(ui, body);
    }
    Dialog::new("Two").show(ui, body); // reported
};
