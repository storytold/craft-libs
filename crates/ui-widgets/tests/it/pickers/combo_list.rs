//! The keys in a ComboBox's open list put the active option's text in the field at once, and the list's Escape puts
//! back what was typed. The option under the pointer is previewed without changing the field.

use craft_behavior::Preview;
use craft_ui::contract::{Entry, Role, Show as _};
use craft_ui::pickers::ComboBox;
use craft_ui::testing::pointer::moved;
use craft_ui::testing::{Fixture, Story, StoryData, StoryOutput, trial};
use egui::{Event, Key, Modifiers, Pos2, Ui};

const FAMILIES: [&str; 3] = ["Garamond", "Georgia", "Arial"];

fn combo(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let options: Vec<Entry<String>> = FAMILIES.iter().map(|family| Entry::new((*family).to_owned(), *family)).collect();
    ComboBox::new("Font", data.bind("font", "Arial".to_owned()), &options).show(ui).edit.into()
}

/// The combo box that stores the last preview change it reported and how many passes reported one; with `twice` set,
/// every frame runs two passes. The option Garamond has the text `label` as its label.
fn previewing(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let garamond = data.value("label", "Garamond".to_owned()).clone();
    let label = |family: &str| if family == "Garamond" { garamond.clone() } else { family.to_owned() };
    let options: Vec<Entry<String>> = FAMILIES.iter().map(|family| Entry::new((*family).to_owned(), label(family))).collect();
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

/// The wheel over a closed combo steps one option a whole notch: part notches of lines or points add up across a
/// gesture's shares, and a share of two lines steps two options.
#[trial]
fn the_wheel_steps_a_closed_combo_once_per_whole_notch() {
    use craft_ui::testing::pointer::{trackpad, wheel_lines};

    let focused = || {
        let mut fixture = Fixture::story(&Story::new("combo_wheel", combo));
        fixture.settle().key(Key::Tab, Modifiers::NONE).settle();
        let field = fixture.by_label("Font").expect("the combo field");
        fixture.frame(vec![moved(field.center())]);
        fixture
    };
    // A quarter of a line, and a quarter of the 40 points of a notch.
    for quarter in [wheel_lines(0.25), trackpad(10.0)] {
        let mut fixture = focused();
        for _ in 0..3 {
            fixture.frame(vec![quarter.clone()]);
        }
        assert_eq!(font(&mut fixture), "Arial", "part of a notch steps nothing: {quarter:?}");
        fixture.frame(vec![quarter.clone()]);
        assert_eq!(font(&mut fixture), "Georgia", "four quarters step one option: {quarter:?}");
    }

    let mut fixture = focused();
    fixture.frame(vec![wheel_lines(2.0)]);
    assert_eq!(font(&mut fixture), "Garamond", "two lines step two options");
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

pub(super) fn list_open(fixture: &mut Fixture) -> bool {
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

/// An option the pointer went to leaves the field's text alone when the app takes it out of the open list. The option now
/// under the pointer previews, and its preview ends when the pointer leaves the rows. An option the keys put in the field
/// gives way there to the one in its place.
#[trial]
fn an_option_that_leaves_the_open_list_puts_no_other_in_the_field() {
    fn shrinking(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
        let gone = data.value("gone", String::new()).clone();
        let options = FAMILIES.iter().filter(|family| **family != gone).map(|family| Entry::new((*family).to_owned(), *family));
        let options: Vec<Entry<String>> = options.collect();
        let shown = ComboBox::new("Font", data.bind("font", "Garamond".to_owned()), &options).show(ui);
        if shown.preview != Preview::Unchanged {
            *data.value("preview", Preview::<String>::Unchanged) = shown.preview.clone();
        }
        shown.edit.into()
    }

    let mut fixture = Fixture::story(&Story::new("combo_shrinking", shrinking));
    fixture.settle();
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.key(Key::ArrowDown, Modifiers::ALT);
    fixture.settle();
    let point_at = |fixture: &mut Fixture, family: &str| {
        let row = fixture.by_label(family).expect("the option's row").center();
        fixture.frame(vec![moved(row)]);
        fixture.settle();
        assert_eq!(preview(fixture), Preview::Shows(family.to_owned()), "the pointer is on {family}");
    };
    let leaves = |fixture: &mut Fixture, family: &str| {
        *fixture.data().value("gone", String::new()) = family.to_owned();
        fixture.settle();
        assert!(list_open(fixture) && fixture.by_label(family).is_none(), "{family} left the open list");
    };
    let comes_back = |fixture: &mut Fixture| {
        fixture.data().value("gone", String::new()).clear();
        fixture.settle();
    };
    let pointer_leaves = |fixture: &mut Fixture| {
        fixture.frame(vec![Event::PointerGone]);
        fixture.settle();
        assert_eq!(preview(fixture), Preview::Ended, "a preview of the pointer's ends with it");
    };
    point_at(&mut fixture, "Georgia");
    leaves(&mut fixture, "Georgia");
    assert_eq!(preview(&mut fixture), Preview::Shows("Arial".to_owned()), "the pointer is on Arial now");
    pointer_leaves(&mut fixture);
    comes_back(&mut fixture);

    point_at(&mut fixture, "Arial");
    pointer_leaves(&mut fixture);
    leaves(&mut fixture, "Arial");
    assert_eq!(font(&mut fixture), "Garamond", "the last option leaves, and the field keeps its text");
    assert_eq!(preview(&mut fixture), Preview::Ended, "no pointer and no key is on an option");
    comes_back(&mut fixture);

    fixture.key(Key::ArrowDown, Modifiers::NONE);
    fixture.settle();
    assert_eq!(font(&mut fixture), "Arial", "the key puts the option it reaches in the field");
    leaves(&mut fixture, "Arial");
    assert_eq!(font(&mut fixture), "Georgia", "the keys' option gives way to the one in its place");
}

/// The combo box of `previewing` with "G" typed, whose open list shows Garamond and Georgia.
fn with_g_typed() -> Fixture {
    let mut fixture = Fixture::story(&Story::new("combo_left_out", previewing));
    fixture.settle().key(Key::Tab, Modifiers::NONE).key(Key::A, Modifiers::COMMAND).type_text("G").settle();
    fixture
}

/// The preview of an option that an arrow key reached ends when the text typed over it leaves the option out of the list.
#[trial]
fn text_typed_over_an_option_the_keys_reached_ends_its_preview() {
    let mut fixture = with_g_typed();
    fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
    assert_eq!(preview(&mut fixture), Preview::Shows("Georgia".to_owned()), "the key reaches Georgia");
    fixture.key(Key::A, Modifiers::COMMAND).type_text("Ga").settle();
    assert!(list_open(&mut fixture) && fixture.by_label("Georgia").is_none(), "Georgia left the open list");
    assert_eq!((preview(&mut fixture), font(&mut fixture)), (Preview::Ended, "Ga".to_owned()), "the typed text stays");
}

/// The option under the pointer leaves the list with a new label that the typed text does not match. The option that takes
/// its place there is previewed, and the field keeps the typed text.
#[trial]
fn an_option_that_leaves_with_a_new_label_gives_its_preview_to_the_one_in_its_place() {
    let mut fixture = with_g_typed();
    let garamond = fixture.by_label("Garamond").expect("the Garamond row").center();
    fixture.frame(vec![moved(garamond)]).settle();
    assert_eq!(preview(&mut fixture), Preview::Shows("Garamond".to_owned()), "the pointer is on Garamond");
    *fixture.data().value("label", String::new()) = "Arno".to_owned();
    fixture.settle();
    assert!(list_open(&mut fixture) && fixture.by_label("Arno").is_none(), "the option left the open list");
    assert_eq!((preview(&mut fixture), font(&mut fixture)), (Preview::Shows("Georgia".to_owned()), "G".to_owned()), "Georgia is there now");
}

/// One Enter picks the option the keys put in the field and closes the list, whether the text before it was typed or not.
#[trial]
fn enter_on_an_option_the_keys_reached_closes_the_list() {
    for typed in [false, true] {
        let mut fixture = Fixture::story(&Story::new("combo_enter", combo));
        fixture.settle().key(Key::Tab, Modifiers::NONE);
        if typed {
            fixture.key(Key::A, Modifiers::COMMAND).type_text("G").settle();
            fixture.key(Key::ArrowDown, Modifiers::NONE);
        } else {
            fixture.key(Key::ArrowDown, Modifiers::ALT).settle();
            fixture.key(Key::ArrowUp, Modifiers::NONE);
        }
        fixture.settle();
        let keyed = font(&mut fixture);
        assert!(["Garamond", "Georgia"].contains(&keyed.as_str()) && list_open(&mut fixture), "typed {typed}: the keys reach an option: {keyed}");
        fixture.key(Key::Enter, Modifiers::NONE).settle();
        assert_eq!((font(&mut fixture), list_open(&mut fixture)), (keyed, false), "typed {typed}: Enter picks it and closes the list");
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
