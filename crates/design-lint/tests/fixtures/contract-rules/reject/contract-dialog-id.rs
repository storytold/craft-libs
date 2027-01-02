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

fn after_repeated_round_values(ui: &mut Ui, selected: u32, state: &State) {
    for number in [1, 1] {
        if selected != number {
            return;
        }
        if state.open {
            Dialog::new("One").show(ui, body);
        }
    }
    if selected != 1 {
        return;
    }
    Dialog::new("Help").show(ui, body); // reported
}

fn after_rounds_that_change_the_array(ui: &mut Ui, state: &State) {
    for flag in &mut [false] {
        *flag = state.open;
        if *flag {
            Dialog::new("Open").show(ui, body);
        }
    }
    Dialog::new("Help").show(ui, body); // reported
}

fn after_a_mutable_reference(ui: &mut Ui, state: &State) {
    let flag = &mut false;
    *flag = state.open;
    if *flag {
        Dialog::new("Open").show(ui, body);
    }
    Dialog::new("Help").show(ui, body); // reported
}

/// The name in the condition is not the one of the loop.
fn after_a_round_with_a_hidden_name(ui: &mut Ui, state: &State) {
    for number in [1, 2] {
        if let Some(number) = state.number(number) && number == 2 {
            Dialog::new("Two").show(ui, body);
        }
    }
    Dialog::new("Help").show(ui, body); // reported
}

fn after_a_round_that_can_end_the_loop(ui: &mut Ui, state: &State) {
    for name in ["One", "Two"] {
        Dialog::new(name).show(ui, body);
        if state.quiet {
            break;
        }
    }
    Dialog::new("Help").show(ui, body); // reported
}

/// The two names in the guards are parts of different values.
fn after_two_guards_with_one_name(ui: &mut Ui, state: &State) {
    if !matches!(state.first, Some(flag) if flag) {
        if state.first.is_some() && matches!(state.second, Some(flag) if flag) {
            Dialog::new("One").show(ui, body);
        }
        Dialog::new("Help").show(ui, body); // reported
    }
}

/// The local and the literal are one value.
fn behind_a_named_value(ui: &mut Ui, state: &State) {
    let one = 1;
    if state.page == 1 {
        if one == state.page && state.open {
            Dialog::new("One").show(ui, body);
        }
        Dialog::new("Help").show(ui, body); // reported
    }
}

/// One of the two conditions can hold without the other.
fn after_either_condition(ui: &mut Ui, other: &mut Ui, state: &State) {
    if state.open || state.asks {
        Dialog::new("One").show(ui, body);
    }
    if state.open {
        Dialog::new("Two").show(ui, body);
        Dialog::new("Three").show(other, body);
    }
    Dialog::new("Help").show(ui, body); // reported
    if state.open || state.asks {
        Dialog::new("Four").show(other, body); // reported
    }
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

/// The first dialog goes by the value that `asks` had before.
fn after_an_assignment(ui: &mut Ui, mut asks: bool) {
    if asks {
        Dialog::new("One").show(ui, body);
    }
    asks = next();
    if asks {
        return;
    }
    Dialog::new("Two").show(ui, body); // reported
}

fn after_another_local_of_the_name(ui: &mut Ui, asks: bool, other: &mut Ui, state: &State) {
    if asks {
        Dialog::new("One").show(ui, body);
    }
    let asks = next();
    if asks {
        return;
    }
    Dialog::new("Two").show(ui, body); // reported
    let Some(job) = &state.first else { return };
    if job.asks {
        Dialog::new("One").show(other, body);
    }
    let Some(job) = &state.second else { return };
    if job.asks {
        return;
    }
    Dialog::new("Two").show(other, body); // reported
}

/// The local still stands for the first `Ui` where `moves` is false.
fn on_a_ui_that_one_way_assigns(left: &mut Ui, right: &mut Ui, first: bool, moves: bool) {
    let mut current = &mut *left;
    if first {
        Dialog::new("One").show(current, body);
    }
    if moves {
        current = &mut *right;
    }
    Dialog::new("Two").show(current, body); // reported
}

/// The dialog of the branch is on the `Ui` that the branch gives the local.
fn after_a_branch_with_another_ui(left: &mut Ui, right: &mut Ui, first: bool, moves: bool) {
    let mut current = &mut *left;
    if moves {
        current = &mut *right;
        if first {
            Dialog::new("One").show(current, body);
        }
    }
    Dialog::new("Two").show(current, body); // reported
}

/// The value of one name says nothing of whether two are equal.
fn under_an_equality(ui: &mut Ui, left: bool, right: bool) {
    if matches!(left == right, true) {
        Dialog::new("One").show(ui, body);
    }
    if left {
        Dialog::new("Two").show(ui, body); // reported
    }
}

/// `one` and `other` can be equal.
fn under_values_with_runtime_parts(ui: &mut Ui, one: u32, other: u32, row: Option<u32>) {
    if Some(one) == row {
        Dialog::new("One").show(ui, body);
    }
    if Some(other) == row {
        Dialog::new("Two").show(ui, body); // reported
    }
}

/// The build decides `PICK`, but not `row`.
fn under_a_constant_beside_a_runtime_part(ui: &mut Ui, row: u32) {
    if PICK == Some(row) {
        Dialog::new("One").show(ui, body);
    }
    Dialog::new("Two").show(ui, body); // reported
}

/// Both dialogs are on `right` where the first branch gave it to the local.
fn on_a_ui_that_a_branch_gave_before(left: &mut Ui, right: &mut Ui, moves: bool, first: bool) {
    let mut current = &mut *left;
    if moves {
        current = &mut *right;
    }
    if first {
        Dialog::new("One").show(current, body);
    }
    current = &mut *right;
    Dialog::new("Two").show(current, body); // reported
}

/// As above, with the assignment in an arm of a `match` inside a branch.
fn on_a_ui_that_an_arm_gave_before(left: &mut Ui, right: &mut Ui, side: Side, moves: bool, first: bool) {
    let mut current = &mut *left;
    if moves {
        match side {
            Side::Right => current = &mut *right,
            Side::Left => {}
        }
    }
    if first {
        Dialog::new("One").show(current, body);
    }
    current = &mut *right;
    Dialog::new("Two").show(current, body); // reported
}

/// The `break` in the macro leaves the outer loop.
fn after_a_labeled_break_in_a_macro(ui: &mut Ui, first: bool) {
    'all: loop {
        if first {
            Dialog::new("One").show(ui, body);
        }
        loop {
            select! {
                _ = done() => break 'all,
                _ = more() => {}
            }
        }
    }
    Dialog::new("Two").show(ui, body); // reported
}

/// The condition can ask again, and the array has a round for each of an unknown number.
fn in_open_rounds(ui: &mut Ui, other: &mut Ui, third: &mut Ui) {
    while Dialog::prompt("Again?").show(ui, body).agrees() {
        work();
    }
    Dialog::new("Help").show(ui, body); // reported
    for _ in [(); COUNT] {
        Dialog::new("One").show(other, body);
    }
    Dialog::new("Help").show(other, body); // reported
    loop {
        Dialog::new("One").show(third, body);
        select! {
            _ = done() => break,
            _ = more() => {}
        }
    }
    Dialog::new("Help").show(third, body); // reported
}

const SHOW: fn(&mut Ui, bool) = |ui, first| {
    if first {
        Dialog::new("One").show(ui, body);
    }
    Dialog::new("Two").show(ui, body); // reported
};
