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

fn other_default(ui: &mut Ui, first: bool) {
    if first {
        Dialog::new("One").id_source(OtherSource::default()).show(ui, body);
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

/// One dialog is shown on each way through the first two conditions.
fn told_by_an_option(first: &mut Ui, second: &mut Ui, state: &State) {
    if let Some(job) = &state.job {
        Dialog::new(job.name()).show(first, body);
    }
    if state.job.is_none() {
        Dialog::new("No job").show(first, body);
    }
    Dialog::new("Help").show(first, body);

    if state.job.is_none() {
        Dialog::new("No job").show(second, body);
    }
    if let Some(job) = &state.job {
        Dialog::new(job.name()).show(second, body);
    }
    Dialog::new("Help").show(second, body);
}

fn told_by_a_result(first: &mut Ui, second: &mut Ui, state: &State) {
    match &state.saved {
        Ok(path) => drop(Dialog::new(path).show(first, body)),
        _ => {}
    }
    if state.saved.is_err() {
        Dialog::new("Not saved").show(first, body);
    }
    Dialog::new("Help").show(first, body);

    if state.saved.as_ref().is_ok_and(Path::is_new) {
        Dialog::new("New").show(second, body);
    }
    if let Err(error) = &state.saved {
        Dialog::new(error).show(second, body);
    }
}

fn after_a_let_else(ui: &mut Ui, state: &State) {
    let Some(job) = &state.job else { return };
    if state.job.is_none() {
        Dialog::new("No job").show(ui, body);
    }
    Dialog::new(job.name()).show(ui, body);
}

/// The first pattern has a guard, and the last condition is the opposite of the one before it.
fn told_by_two_conditions(first: &mut Ui, second: &mut Ui, state: &State) {
    if matches!(state.page, Page::One | Page::Two if state.open) {
        Dialog::new("One or two").show(first, body);
    }
    if state.page == Page::Three {
        Dialog::new("Three").show(first, body);
    }

    if state.open && state.asks {
        Dialog::new("Asks").show(second, body);
    }
    if !(state.open && state.asks) {
        Dialog::new("Does not ask").show(second, body);
    }
    Dialog::new("Help").show(second, body);
}

/// A way that shows a dialog in a loop shows one, or does not come to the next dialog.
fn loops_that_are_left(first: &mut Ui, second: &mut Ui, state: &State) {
    loop {
        if state.answered() {
            Dialog::new("Answer").show(first, body);
            break;
        }
    }
    Dialog::new("Help").show(first, body);

    for note in &state.notes {
        if note.asks {
            Dialog::new(note.name()).show(second, body);
            return;
        }
    }
    Dialog::new("Help").show(second, body);
}

/// The build decides which of these there are.
fn by_build(first: &mut Ui, second: &mut Ui) {
    if cfg!(debug_assertions) {
        Dialog::new("One").show(first, body);
    }
    Dialog::new("Two").show(first, body);

    if cfg!(windows) && !cfg!(debug_assertions) {
        Dialog::new("One").show(second, body);
    }
    Dialog::new("Two").show(second, body);

    match cfg!(windows) {
        true => drop(Dialog::new("One").show(third, body)),
        false => {}
    }
    Dialog::new("Two").show(third, body);
}

/// Where the second dialog is shown, the build decides whether the first one is.
fn by_build_and_state(ui: &mut Ui, state: &State) {
    if cfg!(windows) && state.open {
        Dialog::new("One").show(ui, body);
    }
    if state.open {
        Dialog::new("Two").show(ui, body);
    }
}

/// The build decides whether the first dialog is shown.
fn guarded_by_build(ui: &mut Ui) {
    match () {
        _ if cfg!(windows) => drop(Dialog::new("One").show(ui, body)),
        _ => {}
    }
    Dialog::new("Two").show(ui, body);
}

/// One dialog is shown before Help whether or not the state is open.
fn told_by_a_guard(second: &mut Ui, state: &State) {
    match &state.modal {
        _ if state.open => drop(Dialog::new("Open").show(second, body)),
        _ => {}
    }
    if !state.open {
        Dialog::new("Closed").show(second, body);
    }
    Dialog::new("Help").show(second, body);
}

fn told_by_a_round_value(ui: &mut Ui, selected: Option<u32>) {
    for number in [1, 2] {
        if selected == Some(number) {
            Dialog::new("One").show(ui, body);
        }
    }
    if selected.is_none() {
        Dialog::new("None").show(ui, body);
    }
}

fn told_by_a_shadowing_guard(ui: &mut Ui, job: Option<&Job>) {
    match () {
        _ if let Some(job) = job => drop(Dialog::new(job.name()).show(ui, body)),
        _ => {}
    }
    if job.is_none() {
        Dialog::new("No job").show(ui, body);
    }
    Dialog::new("Help").show(ui, body);
}

/// The second dialog of each pair is shown only where the first one is not.
fn told_by_either_condition(first: &mut Ui, second: &mut Ui, third: &mut Ui, state: &State) {
    if state.open || state.asks {
        Dialog::new("One").show(first, body);
    }
    if !state.open && !state.asks {
        Dialog::new("Two").show(first, body);
    }
    Dialog::new("Help").show(first, body);

    if state.open || state.asks {
        Dialog::new("One").show(second, body);
        return;
    }
    if state.open {
        Dialog::new("Never").show(second, body);
    }
    if state.asks {
        Dialog::new("Never").show(second, body);
    }
    Dialog::new("Help").show(second, body);

    match &state.job {
        Some(job) if job.asks => drop(Dialog::new("One").show(third, body)),
        Some(_) => drop(Dialog::new("Two").show(third, body)),
        None => drop(Dialog::new("Three").show(third, body)),
    }
    Dialog::new("Help").show(third, body);
}

/// Both conditions ask for the same value.
fn told_by_a_whole_condition(first: &mut Ui, second: &mut Ui, third: &mut Ui, state: &State) {
    if state.open && state.asks {
        Dialog::new("One").show(first, body);
    }
    if matches!(state.open && state.asks, true) {
        Dialog::new("Two").show(first, body);
    }

    if state.open || state.asks {
        Dialog::new("One").show(third, body);
    }
    if (state.open || state.asks) == false {
        Dialog::new("Two").show(third, body);
    }

    if let Some(job) = &state.job
        && job.asks
    {
        if job.asks {
            Dialog::new("One").show(second, body);
        }
        Dialog::new("Two").show(second, body);
    }
}

/// The source gives each round's value, so every pass shows as many dialogs.
fn uneven_written_rounds(first: &mut Ui, second: &mut Ui, third: &mut Ui, state: &State) {
    for number in [1, 2, 3] {
        let last = number == LAST;
        if number == 2 || last {
            Dialog::new("Two").show(first, body);
        }
    }
    Dialog::new("Help").show(first, body);

    for (name, asks) in [("One", true), ("Two", false)] {
        if !asks {
            continue;
        }
        Dialog::new(name).show(second, body);
    }
    Dialog::new("Help").show(second, body);

    for name in ["One", "Two", "Three"] {
        Dialog::new(name).show(third, body);
        if name == "Two" {
            break;
        }
    }
    Dialog::new("Help").show(third, body);
}

/// Each round shows one dialog, whichever way it goes.
fn even_written_rounds(ui: &mut Ui, state: &State) {
    for name in [&state.first, &state.second] {
        if state.asks(name) {
            Dialog::prompt(name).show(ui, body);
        } else {
            Dialog::new(name).show(ui, body);
        }
    }
    Dialog::new("Help").show(ui, body);
}

/// The second arm runs where the first pattern does not match.
fn told_by_the_arms_before(ui: &mut Ui, state: &State) {
    if let Some(Modal::Export) = &state.modal {
        Dialog::new("Export").show(ui, body);
    }
    match &state.modal {
        Some(Modal::Export) => {}
        Some(_) => drop(Dialog::new("Another").show(ui, body)),
        None => {}
    }
}

/// No way goes on after a `loop` without a `break`.
fn before_an_endless_loop(ui: &mut Ui, other: &mut Ui, first: bool) {
    if first {
        Dialog::new("One").show(ui, body);
        loop {}
    }
    Dialog::new("Two").show(ui, body);
    if first {
        loop {
            Dialog::new("One").show(other, body);
            loop {
                break;
            }
        }
    }
    Dialog::new("Two").show(other, body);
}

/// The `break` leaves the loop in the macro.
fn before_a_loop_that_a_macro_does_not_leave(ui: &mut Ui, first: bool) {
    if first {
        loop {
            Dialog::new("One").show(ui, body);
            assert!({
                loop {
                    break true;
                }
            });
        }
    }
    Dialog::new("Two").show(ui, body);
}

/// The braces in the pattern are not the body of the loop.
fn before_a_loop_with_a_struct_pattern_in_a_macro(ui: &mut Ui, first: bool) {
    if first {
        loop {
            Dialog::new("One").show(ui, body);
            assert!({
                for Part { id } in parts {
                    break;
                }
                while let Some(Part { id }) = next() {
                    break;
                }
                while let Part { id: 0..=9 } = next() {
                    break;
                }
                done()
            });
        }
    }
    Dialog::new("Two").show(ui, body);
}

/// The macro inside gives the tokens as a value.
fn before_a_loop_with_a_quoted_break(ui: &mut Ui, first: bool) {
    if first {
        loop {
            Dialog::new("One").show(ui, body);
            assert!(known(quote!(break)));
        }
    }
    Dialog::new("Two").show(ui, body);
}

/// The first dialog is on `left` alone, since the branch that gives `right` shows none.
fn on_a_ui_that_the_branch_does_not_show(left: &mut Ui, right: &mut Ui, moves: bool) {
    let mut current = &mut *left;
    if moves {
        current = &mut *right;
    }
    if !moves {
        Dialog::new("One").show(current, body);
    }
    current = &mut *right;
    Dialog::new("Two").show(current, body);
}

/// One branch gives `shared` to the first local and the other one to the second, so the dialogs never have one `Ui`.
fn on_a_ui_that_only_one_of_two_gets(left: &mut Ui, right: &mut Ui, shared: &mut Ui, moves: bool, first: bool) {
    let mut one = &mut *left;
    let mut other = &mut *right;
    if moves {
        one = &mut *shared;
    } else {
        other = &mut *shared;
    }
    if first {
        Dialog::new("One").show(one, body);
    }
    Dialog::new("Two").show(other, body);
}

/// The condition of a `while` runs once in every pass.
fn asked_before_the_first_round(ui: &mut Ui, again: bool) {
    while {
        Dialog::prompt("Continue?").show(ui, body);
        again
    } {
        break;
    }
    Dialog::new("Help").show(ui, body);
}

fn over_a_repeated_array(ui: &mut Ui) {
    for _ in [(); 3] {
        Dialog::new("One").show(ui, body);
    }
    Dialog::new("Help").show(ui, body);
}

/// The local stands for another `Ui` after the assignment.
fn on_a_reassigned_ui(left: &mut Ui, right: &mut Ui, state: &mut State, first: bool) {
    let mut current = &mut *left;
    if first {
        Dialog::new("One").show(current, body);
    }
    current = &mut *right;
    Dialog::new("Two").show(current, body);
    current = &mut state.panel.ui;
    Dialog::new("Three").show(current, body);
}

/// No pass shows both on one `Ui`.
fn on_a_ui_that_the_other_way_gives(left: &mut Ui, right: &mut Ui, open: bool) {
    if open {
        Dialog::new("One").show(right, body);
    }
    let mut current = &mut *left;
    if !open {
        current = &mut *right;
    }
    Dialog::new("Two").show(current, body);
}

/// Both names stand for one value, however the pattern takes it.
fn told_by_the_same_part(ui: &mut Ui, other: &mut Ui, state: &State) {
    if matches!(state.page, Some(ref page) if page.asks) {
        Dialog::new("One").show(other, body);
    }
    if let Some(page) = &state.page
        && page.asks
    {
        Dialog::new("Two").show(other, body);
    }
    let Some(job) = &state.job else { return };
    if job.asks {
        Dialog::new("One").show(ui, body);
    }
    if let Some(mut job) = &state.job
        && job.asks
    {
        Dialog::new("Two").show(ui, body);
    }
}

/// The new value is true only where the one before it is.
fn under_a_narrower_condition(ui: &mut Ui, mut open: bool, state: &State) {
    if open {
        Dialog::new("One").show(ui, body);
    }
    open = open && state.asks;
    if open {
        Dialog::new("Two").show(ui, body);
    }
    let open = open && state.warns;
    if open {
        Dialog::new("Three").show(ui, body);
    }
}

/// The second assignment gives the same value again.
fn under_a_value_assigned_twice(ui: &mut Ui, asks: bool, mut open: bool) {
    open = asks;
    if open {
        Dialog::new("One").show(ui, body);
    }
    open = asks;
    if open {
        Dialog::new("Two").show(ui, body);
    }
}

/// Both comparisons ask the same, and the second one the other way around.
fn under_one_equality(ui: &mut Ui, left: Id, right: Id) {
    if left == right {
        Dialog::new("One").show(ui, body);
    }
    if right != left {
        Dialog::new("Another").show(ui, body);
    }
    Dialog::new("Two").show(ui, body);
}

/// `Some(3)` is a value on either side of the comparison.
fn compared_with_a_built_value(ui: &mut Ui, state: &State) {
    if Some(3) == state.row {
        Dialog::new("One").show(ui, body);
    }
    if state.row != Some(3) {
        Dialog::new("Another").show(ui, body);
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
