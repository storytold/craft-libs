//! Dialogs that `contract/dialog-id` accepts.

/// Each one is shown in every pass, and a closed one keeps its place.
fn always_shown(ui: &mut Ui, state: &mut State) {
    Dialog::new("Settings").opened(Bind::bound(&mut state.settings)).show(ui, body);
    Dialog::new("Export").opened(Bind::bound(&mut state.export)).show(ui, body);
    if state.help {
        Dialog::new("Help").show(ui, body);
    }
}

fn with_ids(ui: &mut Ui, state: &State) {
    if state.settings {
        Dialog::new("Settings").id_salt("settings").show(ui, body);
    }
    if state.export {
        let mut dialog = Dialog::new("Export").buttons(buttons);
        dialog = dialog.id(state.export_id);
        dialog.show(ui, body);
    }
    if state.sign_in {
        Dialog::prompt("Sign in").id_source(self.common.id).show(ui, body);
    }
    if state.whats_new {
        Dialog::new("What's New").id_source(IdSource::AutoFor(TypeId::of::<WhatsNew>())).show(ui, body);
    }
    Dialog::new("Preferences").id_source(IdSource::AutoFor(TypeId::of::<Preferences>())).show(ui, body);
}

/// Only the second one takes an automatic id.
fn one_automatic(ui: &mut Ui, first: bool) {
    if first {
        Dialog::new("One").id_salt("one").show(ui, body);
    }
    Dialog::new("Two").show(ui, body);
}

fn one_of_them(ui: &mut Ui, state: &mut State) {
    if state.renames {
        Dialog::new("Rename").show(ui, body);
    } else if state.deletes {
        Dialog::prompt("Delete?").show(ui, body);
    }
    match &state.modal {
        Some(Modal::Export) => Dialog::new("Export").show(elsewhere, body),
        Some(Modal::Import) => Dialog::new("Import").show(elsewhere, body),
        None => return,
    };
}

/// Every way shows one.
fn even_arms(ui: &mut Ui, page: Page) {
    match page {
        Page::One => Dialog::new("One").show(ui, body),
        Page::Two => Dialog::new("Two").show(ui, body),
        _ => unreachable!(),
    };
    Dialog::new("Help").show(ui, body);
}

/// Two conditions that do not hold together, and one that is asked twice.
fn told_by_conditions(ui: &mut Ui, state: &mut State) {
    if state.tab == Tab::One {
        Dialog::new("One").show(ui, body);
    }
    if Tab::Two == state.other && state.tab == Tab::Two {
        Dialog::new("Two").show(ui, body);
    }
    if let Some(Modal::Export) = state.modal.as_mut() {
        Dialog::new("Export").show(second, body);
    }
    if matches!(state.modal, Some(Modal::Import)) {
        Dialog::new("Import").show(second, body);
    }
    if state.open {
        Dialog::new("Three").show(third, body);
    }
    if state.open {
        Dialog::new("Four").show(third, body);
    }
    if state.job.is_none() {
        Dialog::new("Five").show(fourth, body);
    }
    if !state.job.is_none() {
        Dialog::new("Six").show(fourth, body);
    }
    Dialog::new("Seven").show(fourth, body);
}

fn returns_first(ui: &mut Ui, first: bool) {
    if first {
        Dialog::new("One").show(ui, body);
        return;
    }
    let Some(page) = page() else {
        Dialog::prompt("No page").show(ui, body);
        return;
    };
    Dialog::new("Two").show(ui, body);
}

/// Each dialog stands in a scope of its own.
fn apart(ui: &mut Ui, sidebar: &mut Ui, first: bool) {
    if first {
        Dialog::new("One").show(ui, |ui, _| {
            Dialog::prompt("Inner").show(ui, body);
        });
    }
    Stack::new().show(ui, |ui, _| Dialog::new("Two").show(ui, body));
    Dialog::new("Three").show(sidebar, body);
}

fn written_rounds(ui: &mut Ui) {
    for name in ["One", "Two"] {
        Dialog::new(name).show(ui, body);
    }
    Dialog::new("Three").show(ui, body);
}

/// The build decides which of these there are.
fn by_build(ui: &mut Ui) {
    if cfg!(debug_assertions) {
        Dialog::new("One").show(ui, body);
    }
    Dialog::new("Two").show(ui, body);
}

fn other_components(ui: &mut Ui, first: bool) {
    if first {
        Card::new("One").show(ui, body);
        FileDialog::new("Open").show(ui, body);
    }
    Dialog::new("Two").show(ui, body);
}
