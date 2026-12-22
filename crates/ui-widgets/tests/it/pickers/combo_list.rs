//! The keys in a ComboBox's open list put the active option's text in the field at once, and the list's Escape puts
//! back what was typed. The option under the pointer is previewed without changing the field.

use craft_behavior::Preview;
use craft_ui::contract::{Entry, Role, Show as _};
use craft_ui::pickers::ComboBox;
use craft_ui::testing::pointer::moved;
use craft_ui::testing::{Fixture, Story, StoryData, StoryOutput, input, trial};
use egui::{Key, Modifiers, Pos2, Ui};

const FAMILIES: [&str; 3] = ["Garamond", "Georgia", "Arial"];

fn combo(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let options: Vec<Entry<String>> = FAMILIES.iter().map(|family| Entry::new((*family).to_owned(), *family)).collect();
    ComboBox::new("Font", data.bind("font", "Arial".to_owned()), &options).show(ui).edit.into()
}

/// The combo box that stores the last preview change it reported and how many passes reported one; with `twice` set,
/// every frame runs two passes.
fn previewing(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let options: Vec<Entry<String>> = FAMILIES.iter().map(|family| Entry::new((*family).to_owned(), *family)).collect();
    let shown = ComboBox::new("Font", data.bind("font", "Arial".to_owned()), &options).show(ui);
    if shown.preview != Preview::Unchanged {
        *data.value("reports", 0_u32) += 1;
        *data.value("preview", Preview::<String>::Unchanged) = shown.preview.clone();
    }
    if *data.value("twice", false) && ui.ctx().current_pass_index() == 0 {
        ui.ctx().request_discard("the trial runs the frame twice");
    }
    shown.edit.into()
}

fn preview(fixture: &mut Fixture) -> Preview<String> {
    fixture.data().value("preview", Preview::<String>::Unchanged).clone()
}

fn reports(fixture: &mut Fixture) -> u32 {
    *fixture.data().value("reports", 0_u32)
}

#[trial]
fn closed_combo_steps_for_each_arrow_in_one_frame() {
    use craft_ui::testing::{focus, input};

    let mut fixture = Fixture::story(&Story::new("combo_moves", combo));
    fixture.settle().key(Key::Tab, Modifiers::NONE).settle();
    assert!(!list_open(&mut fixture), "the combo's list stays closed");
    let step = || [input::key_press(Key::ArrowUp, Modifiers::NONE), focus::key_release(Key::ArrowUp, Modifiers::NONE)];
    fixture.frame([step(), step()].into_iter().flatten().collect()).settle();
    assert_eq!(font(&mut fixture), "Garamond", "the two ArrowUp presses should advance through Georgia");
}

#[trial]
fn the_hovered_option_is_previewed_until_the_pointer_leaves_the_list() {
    let mut fixture = Fixture::story(&Story::new("combo_preview", previewing));
    fixture.settle();
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.key(Key::ArrowDown, Modifiers::ALT);
    fixture.settle();
    assert!(list_open(&mut fixture), "Alt+Down opens the list");

    let garamond = fixture.by_label("Garamond").expect("the Garamond row").center();
    fixture.frame(vec![moved(garamond)]);
    fixture.settle();
    assert_eq!(preview(&mut fixture), Preview::Shows("Garamond".to_owned()), "the row under the pointer is previewed");
    assert_eq!(font(&mut fixture), "Arial", "and the field's value stays");

    // A frame that runs two passes reports the move once: the second pass has no input of its own.
    *fixture.data().value("twice", false) = true;
    let before = reports(&mut fixture);
    let georgia = fixture.by_label("Georgia").expect("the Georgia row").center();
    fixture.frame(vec![moved(georgia)]);
    assert!(fixture.passes() > 1, "the frame ran twice");
    fixture.settle();
    assert_eq!(preview(&mut fixture), Preview::Shows("Georgia".to_owned()), "another row previews its text");
    assert_eq!(reports(&mut fixture), before + 1, "one report for one move, and none for passes that change nothing");
    *fixture.data().value("twice", false) = false;

    let list = fixture.by_role(Role::LIST_BOX).first().copied().expect("the open list").rect;
    fixture.frame(vec![moved(Pos2::new(list.center().x, list.max.y + 40.0))]);
    fixture.settle();
    assert!(list_open(&mut fixture), "leaving the rows keeps the list open");
    assert_eq!(preview(&mut fixture), Preview::Ended, "and ends the preview");
    assert_eq!(font(&mut fixture), "Arial", "the field's value never followed the preview");

    let georgia = fixture.by_label("Georgia").expect("the Georgia row");
    fixture.click(&georgia);
    fixture.settle();
    assert_eq!(font(&mut fixture), "Georgia", "a click picks the row");
    assert_eq!(preview(&mut fixture), Preview::Ended, "and the pick ends the preview the hover started");
}

fn font(fixture: &mut Fixture) -> String {
    fixture.data().value("font", String::new()).clone()
}

fn list_open(fixture: &mut Fixture) -> bool {
    !fixture.by_role(Role::LIST_BOX).is_empty()
}

#[trial]
fn keys_in_the_open_list_put_the_option_in_and_escape_puts_the_typed_text_back() {
    let mut fixture = Fixture::story(&Story::new("combo_list", combo));
    fixture.settle();
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.key(Key::A, Modifiers::COMMAND);
    fixture.type_text("G");
    fixture.settle();
    assert!(list_open(&mut fixture), "typing opens the list on the matches");
    assert_eq!(font(&mut fixture), "G", "the typed text is the value");
    fixture.key(Key::ArrowDown, Modifiers::NONE);
    fixture.settle();
    let keyed = font(&mut fixture);
    assert!(FAMILIES.contains(&keyed.as_str()) && keyed.starts_with('G'), "Down puts a matching option's text in at once: {keyed:?}");
    assert!(list_open(&mut fixture), "and the list stays open on the typed text's matches");
    fixture.key(Key::Escape, Modifiers::NONE);
    fixture.settle();
    assert!(!list_open(&mut fixture), "Escape closes the list");
    assert_eq!(font(&mut fixture), "G", "and puts back the typed text");
}

type OnCommitCombo = (Fixture, std::rc::Rc<std::cell::RefCell<String>>, std::rc::Rc<std::cell::Cell<u32>>, std::rc::Rc<std::cell::Cell<u32>>);

fn on_commit_combo(label: &'static str, initial: &str, items: &[&'static str]) -> OnCommitCombo {
    use craft_behavior::{EditEvent, EditPolicy};
    use craft_ui::contract::Bind;
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    let committed = Rc::new(RefCell::new(initial.to_owned()));
    let commits = Rc::new(Cell::new(0_u32));
    let submits = Rc::new(Cell::new(0_u32));
    let (shown_committed, shown_commits, shown_submits) = (committed.clone(), commits.clone(), submits.clone());
    let options: Vec<Entry<String>> = items.iter().map(|s| Entry::new((*s).to_owned(), *s)).collect();
    let mut fixture = Fixture::new(move |ui| {
        let mut text = shown_committed.borrow().clone();
        let out = ComboBox::new(label, Bind::bound(&mut text).policy(EditPolicy::OnCommit), &options).show(ui);
        if out.edit.submitted {
            shown_submits.set(shown_submits.get() + 1);
        }
        let set_count = out.edit.events.iter().filter(|e| matches!(e, EditEvent::Set { .. })).count() as u32;
        let commit_count = set_count + u32::from(out.edit.submitted);
        if commit_count > 0 {
            shown_commits.set(shown_commits.get() + commit_count);
            *shown_committed.borrow_mut() = text;
        }
    });
    fixture.settle();
    (fixture, committed, commits, submits)
}

/// Typing a prefix that matches a listed option and pressing Enter commits the typed text rather than the first
/// filtered row; moving with Down selects a row for Enter to pick, and clicking a filtered row picks it too.
#[trial]
fn enter_commits_typed_text_even_when_filtered_list_matches() {
    let items = ["48", "12", "10.5", "10"];
    let (mut fixture, committed, commits, submits) = on_commit_combo("Font Size", "12", &items);
    let field = fixture.by_label("Font Size").expect("the combo field");
    fixture.click(&field);
    fixture.key(Key::A, Modifiers::COMMAND).type_text("4").settle();
    assert!(list_open(&mut fixture), "typing '4' opens the filtered list");
    assert_eq!(commits.get(), 0, "typing alone does not commit");
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert!(!list_open(&mut fixture), "Enter closes the list");
    assert_eq!(submits.get(), 1, "Enter performs one submit");
    assert_eq!(commits.get(), 1, "Enter performs one commit");
    assert_eq!(&*committed.borrow(), "4", "Enter commits the typed '4', not '48'");

    fixture.key(Key::A, Modifiers::COMMAND).type_text("1").settle();
    assert!(list_open(&mut fixture), "typing '1' opens the filtered list");
    fixture.key(Key::ArrowDown, Modifiers::NONE).key(Key::Enter, Modifiers::NONE).settle();
    assert!(!list_open(&mut fixture), "Down + Enter closes the list");
    assert_eq!(commits.get(), 2, "Down + Enter performs one new commit");
    assert_eq!(&*committed.borrow(), "12", "Down + Enter picks the first matching row");

    fixture.key(Key::A, Modifiers::COMMAND).type_text("4").settle();
    let row = fixture.by_label("48").expect("the filtered 48 row");
    fixture.click(&row);
    fixture.settle();
    assert!(!list_open(&mut fixture), "clicking a filtered row closes the list");
    assert_eq!(commits.get(), 3, "clicking a filtered row performs one new commit");
    assert_eq!(&*committed.borrow(), "48", "clicking a filtered row picks it");

    let released = |key| egui::Event::Key { key, physical_key: None, pressed: false, repeat: false, modifiers: Modifiers::NONE };
    // Down and Enter in one input batch pick the row Down moved to, as they do in separate passes.
    let (mut fixture, committed, commits, _) = on_commit_combo("Font Size", "48", &items);
    let field = fixture.by_label("Font Size").expect("the combo field");
    fixture.click(&field);
    fixture.key(Key::A, Modifiers::COMMAND).type_text("1").settle();
    assert!(list_open(&mut fixture), "typing '1' opens the filtered list again");
    assert_eq!(commits.get(), 0, "typing alone does not commit");
    assert_ne!(&*committed.borrow(), "12", "batched case starts from a different committed value");
    fixture
        .frame(vec![input::key_press(Key::ArrowDown, Modifiers::NONE), released(Key::ArrowDown), input::key_press(Key::Enter, Modifiers::NONE)])
        .frame(vec![released(Key::Enter)])
        .settle();
    assert!(!list_open(&mut fixture), "Down + Enter in one batch closes the list");
    assert_eq!(commits.get(), 1, "Down + Enter in one batch performs one new commit");
    assert_eq!(&*committed.borrow(), "12", "Down + Enter in one batch picks the first matching row");
}

/// Tab in a filtered list completes the first match while no row is active, and the row Down moved to otherwise, also
/// when the moves and Tab arrive in one input batch.
#[trial]
fn tab_completes_the_first_match_of_a_filtered_list() {
    let typed = |text: &str| {
        let mut fixture = Fixture::story(&Story::new("combo_list", combo));
        fixture.settle();
        fixture.key(Key::Tab, Modifiers::NONE);
        fixture.key(Key::A, Modifiers::COMMAND);
        fixture.type_text(text);
        fixture.settle();
        assert!(list_open(&mut fixture), "typing {text:?} opens the filtered list");
        fixture
    };

    let mut fixture = typed("Ga");
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    assert!(!list_open(&mut fixture), "Tab closes the list");
    assert_eq!(font(&mut fixture), "Garamond", "Tab completes the first match");

    let mut fixture = typed("G");
    fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
    let first = font(&mut fixture);
    fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
    let second = font(&mut fixture);
    assert_ne!(first, second, "Down twice reaches the second match");

    let mut fixture = typed("G");
    let down = || [input::key_press(Key::ArrowDown, Modifiers::NONE), craft_ui::testing::focus::key_release(Key::ArrowDown, Modifiers::NONE)];
    let tab = [input::key_press(Key::Tab, Modifiers::NONE), craft_ui::testing::focus::key_release(Key::Tab, Modifiers::NONE)];
    fixture.frame([down(), down(), tab].into_iter().flatten().collect()).settle();
    assert!(!list_open(&mut fixture), "Tab after the moves closes the list");
    assert_eq!(font(&mut fixture), second, "and completes the row the moves reached, not the first match");

    // An Enter in the same input batch comes after the completion, so it submits the completed text.
    let typed_on_commit = |text: &str| {
        let (mut fixture, committed, commits, submits) = on_commit_combo("Font", "Arial", &FAMILIES);
        let field = fixture.by_label("Font").expect("the combo field");
        fixture.click(&field);
        fixture.key(Key::A, Modifiers::COMMAND).type_text(text).settle();
        assert!(list_open(&mut fixture), "typing {text:?} opens the filtered list");
        assert_eq!(commits.get(), 0, "typing {text:?} alone does not commit");
        assert_eq!(submits.get(), 0, "typing {text:?} alone does not submit");
        assert_eq!(&*committed.borrow(), "Arial", "typing {text:?} alone keeps the initial committed value");
        (fixture, committed, submits)
    };
    let press = |key| [input::key_press(key, Modifiers::NONE), craft_ui::testing::focus::key_release(key, Modifiers::NONE)];
    let (mut fixture, committed, submits) = typed_on_commit("Ga");
    fixture.frame([press(Key::Tab), press(Key::Enter)].into_iter().flatten().collect()).settle();
    assert!(!list_open(&mut fixture), "Tab + Enter in one batch closes the list");
    assert_eq!(submits.get(), 1, "Tab + Enter in one batch performs one submit");
    assert_eq!(&*committed.borrow(), "Garamond", "Tab + Enter in one batch submits the first match");
    let (mut fixture, committed, submits) = typed_on_commit("G");
    fixture.frame([press(Key::ArrowDown), press(Key::ArrowDown), press(Key::Tab), press(Key::Enter)].into_iter().flatten().collect()).settle();
    assert!(!list_open(&mut fixture), "Down, Down, Tab + Enter in one batch closes the list");
    assert_eq!(submits.get(), 1, "Down, Down, Tab + Enter in one batch performs one submit");
    assert_eq!(&*committed.borrow(), &second, "Down, Down, Tab + Enter in one batch submits the row the moves reached");
    let (mut fixture, committed, submits) = typed_on_commit("Ga");
    fixture.frame(press(Key::Enter).into_iter().collect()).settle();
    assert!(!list_open(&mut fixture), "Enter alone closes the list");
    assert_eq!(submits.get(), 1, "Enter alone performs one submit");
    assert_eq!(&*committed.borrow(), "Ga", "Enter alone submits the typed text");
}

/// A combo reused for a second object with the same text drops the first object's typed draft, or the option its
/// keys put in, when its edit target changes: the list closes and Enter commits nothing. Without an edit target the
/// draft and its list stay.
#[trial]
fn changing_a_combo_edit_target_retires_its_open_draft_without_moving_focus() {
    use craft_ui::contract::Bind;
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    for (configured, navigated) in [(true, false), (true, true), (false, false)] {
        let target = Rc::new(Cell::new(0usize));
        let values = Rc::new(RefCell::new(["Arial".to_owned(), "Arial".to_owned()]));
        let id = Rc::new(Cell::new(egui::Id::NULL));
        let (shown_target, shown_values, shown_id) = (target.clone(), values.clone(), id.clone());
        let options: Vec<_> = FAMILIES.iter().map(|&family| Entry::new(family.to_owned(), family)).collect();
        let mut fixture = Fixture::new(move |ui| {
            let current = shown_target.get();
            let mut values = shown_values.borrow_mut();
            let field = ComboBox::new("Font", Bind::given(values[current].clone()), &options);
            let field = if configured { field.edit_target(current) } else { field };
            let out = field.show(ui);
            shown_id.set(out.edit.response.id);
            if let Some(value) = out.edit.events.committed() {
                values[current] = value.clone();
            }
        });
        fixture.settle();
        let field = fixture.by_label("Font").expect("the combo field");
        fixture.click(&field);
        let draft = if navigated {
            fixture.key(Key::ArrowDown, Modifiers::ALT).key(Key::ArrowUp, Modifiers::NONE).settle();
            "Georgia"
        } else {
            fixture.key(Key::A, Modifiers::COMMAND).type_text("Geo").settle();
            "Geo"
        };
        let focus = fixture.focused_stop().expect("the combo has focus");
        assert!(list_open(&mut fixture), "the draft is shown with its suggestions open");
        let shows_draft = |fixture: &Fixture| fixture.texts().iter().any(|text| text.text == draft && field.rect.contains(text.rect.center()));
        assert!(shows_draft(&fixture), "the field shows {draft:?}");
        assert_eq!(&*values.borrow(), &["Arial", "Arial"]);

        target.set(1);
        fixture.settle();
        assert_eq!(fixture.focused_stop(), Some(focus), "switching edit targets keeps keyboard focus");
        let retained = shows_draft(&fixture);
        if configured {
            assert!(!retained, "the previous ComboBox target's draft still shows");
            assert_eq!(fixture.tree().value(id.get()), Some("Arial"), "the field's node reads the new target's text");
            let suggestions_open = list_open(&mut fixture);
            fixture.key(Key::Enter, Modifiers::NONE).settle();
            assert_eq!(&*values.borrow(), &["Arial", "Arial"], "Enter accepted the previous target's option");
            assert!(!suggestions_open, "the previous draft's suggestions close");
            fixture.key(Key::A, Modifiers::COMMAND).type_text("Verdana").key(Key::Enter, Modifiers::NONE).settle();
            assert_eq!(&*values.borrow(), &["Arial", "Verdana"]);
        } else {
            assert!(retained && list_open(&mut fixture), "an unconfigured combo keeps its open draft");
        }
    }
}
