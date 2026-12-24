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

/// While a typed query filters the list, Enter submits the typed text unless a key made a row active, Tab completes
/// the first match or the active row, and a click picks. Each step of a case is one frame's input.
#[trial]
fn a_filtered_list_commits_typed_text_until_a_row_is_active() {
    use Key::{ArrowDown as Down, Enter, Tab};
    use craft_behavior::{EditEvent, EditPolicy};
    use craft_ui::contract::Bind;
    use craft_ui::testing::focus::key_release;
    use std::{cell::RefCell, rc::Rc};

    // Initial value, typed text, keys of each frame, value, commits, submits.
    type Case = (&'static str, &'static str, &'static [&'static [Key]], &'static str, u32, u32);
    let cases: &[Case] = &[
        ("12", "4", &[&[Enter]], "4", 1, 1),
        ("48", "1", &[&[Down], &[Enter]], "12", 1, 0),
        ("48", "1", &[&[Down, Enter]], "12", 1, 0),
        ("12", "4", &[&[Tab]], "48", 1, 0),
        ("12", "4", &[&[Tab, Enter]], "48", 2, 1),
        ("48", "1", &[&[Down, Down, Tab]], "10.5", 1, 0),
        ("48", "1", &[&[Down, Down, Tab, Enter]], "10.5", 2, 1),
        // Only a disabled option matches: no row can become active, so Enter stays with the field.
        ("12", "9", &[&[Down], &[Enter]], "9", 1, 1),
        ("12", "9", &[&[Down, Enter]], "9", 1, 1),
        // A click (no keys) picks the row, also when its text is the bound value.
        ("12", "4", &[], "48", 1, 0),
        ("48", "4", &[], "48", 1, 0),
    ];
    for &(initial, typed, frames, value, commits, submits) in cases {
        // The value, the commits and the submits the app saw.
        let seen = Rc::new(RefCell::new((initial.to_owned(), 0, 0)));
        let shown = seen.clone();
        let options = ["48", "12", "10.5", "10", "96"].map(|size| Entry::new(size.to_owned(), size).enabled(size != "96"));
        let mut fixture = Fixture::new(move |ui| {
            let mut text = shown.borrow().0.clone();
            let out = ComboBox::new("Font Size", Bind::bound(&mut text).policy(EditPolicy::OnCommit), &options).show(ui);
            let mut seen = shown.borrow_mut();
            let sets = out.edit.events.iter().filter(|event| matches!(event, EditEvent::Set { .. })).count();
            seen.1 += sets as u32 + u32::from(out.edit.submitted);
            seen.2 += u32::from(out.edit.submitted);
            if sets > 0 || out.edit.submitted {
                seen.0 = text;
            }
        });
        fixture.settle();
        let field = fixture.by_label("Font Size").expect("the combo field");
        fixture.click(&field);
        fixture.key(Key::A, Modifiers::COMMAND).type_text(typed).settle();
        let case = format!("{typed:?} then {frames:?}");
        assert!(list_open(&mut fixture), "{case}: typing opens the filtered list");
        assert_eq!(seen.borrow().1, 0, "{case}: typing alone commits nothing");
        for keys in frames {
            let events = keys.iter().flat_map(|key| [input::key_press(*key, Modifiers::NONE), key_release(*key, Modifiers::NONE)]);
            fixture.frame(events.collect()).settle();
        }
        if frames.is_empty() {
            let row = fixture.by_label("48").expect("the filtered row");
            fixture.click(&row);
            fixture.settle();
        }
        assert!(!list_open(&mut fixture), "{case}: the list closes");
        assert_eq!(*seen.borrow(), (value.to_owned(), commits, submits), "{case}: value, commits, submits");
        let field = fixture.by_label("Font Size").expect("the combo field");
        assert_eq!(fixture.tree().value_of(field.node), Some(value), "{case}: the field shows the value");
    }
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
