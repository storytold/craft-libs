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

const SHOW: fn(&mut Ui, bool) = |ui, first| {
    if first {
        Dialog::new("One").show(ui, body);
    }
    Dialog::new("Two").show(ui, body); // reported
};
