//! A Select with [`reasons_in_rows`](craft_ui::pickers::Select::reasons_in_rows): the reason of a grey entry is read
//! in the open list, and the keys stand on the entry without picking it.

use craft_theme::{Contrast, Mode};
use craft_ui::contract::{Entry, Props as _, Role, Show as _};
use craft_ui::list::ChosenOption;
use craft_ui::pickers::Select;
use craft_ui::testing::{Fixture, Story, StoryData, StoryOutput, trial};
use egui::{Color32, Key, Modifiers, Shape, Ui};

const WHY: &str = "Not with Encoder on Hardware.";
const ONCE: &str = "Not with Encoder on Hardware:";

/// One, then Two and Three under `WHY`, then Four.
fn select(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let entries = [
        Entry::new(1u8, "One").key("1"),
        Entry::new(2u8, "Two").key("2").disabled_reason("Alone."),
        Entry::new(3u8, "Three").key("3"),
        Entry::new(4u8, "Four").key("4").disabled_reason(WHY),
        Entry::new(5u8, "Five").key("5").disabled_reason(WHY),
        Entry::new(6u8, "Six").key("6"),
    ];
    Select::new("Pick", data.bind("value", 1u8), &entries).reasons_in_rows().automation_key("pick").show(ui).into()
}

fn value(fixture: &mut Fixture) -> u8 {
    *fixture.data().value("value", 1u8)
}

fn list_open(fixture: &mut Fixture) -> bool {
    !fixture.by_role(Role::LIST_BOX).is_empty()
}

fn press(fixture: &mut Fixture, key: Key) {
    fixture.key(key, Modifiers::NONE);
    fixture.settle();
}

/// The select, focused and open.
fn open() -> Fixture {
    let mut fixture = Fixture::story(&Story::new("select_reasons", select));
    fixture.settle();
    press(&mut fixture, Key::Tab);
    fixture.key(Key::ArrowDown, Modifiers::ALT);
    fixture.settle();
    assert!(list_open(&mut fixture), "Alt+Down opens the list");
    fixture
}

fn times_painted(fixture: &Fixture, text: &str) -> usize {
    fixture.texts().iter().filter(|run| run.text == text && !run.elided).count()
}

fn description(fixture: &Fixture, key: &str) -> (Option<String>, bool) {
    let tree = fixture.tree();
    let node = *tree.find_key(key).first().expect("the row is in the tree");
    (tree.description_of(node).map(str::to_owned), tree.is_disabled_key(node))
}

#[trial]
fn a_disabled_entry_shows_its_reason_in_the_row() {
    let fixture = open();
    assert_eq!(times_painted(&fixture, "Alone."), 1, "{:?}", fixture.texts());
}

#[trial]
fn arrows_land_on_a_grey_row_and_enter_does_nothing() {
    let mut fixture = open();
    press(&mut fixture, Key::ArrowDown);
    assert_eq!(value(&mut fixture), 1, "the keys stand on the grey row and pick nothing");
    press(&mut fixture, Key::Enter);
    assert!(list_open(&mut fixture), "Enter on a grey row leaves the list open");
    assert_eq!(value(&mut fixture), 1);
    press(&mut fixture, Key::ArrowDown);
    assert_eq!(value(&mut fixture), 3, "the next row is one step on");
    let two = fixture.tree().find_key("pick.2")[0];
    let row = fixture.target(two).expect("the grey row has bounds");
    fixture.click(&row);
    fixture.settle();
    assert!(list_open(&mut fixture), "a press on a grey row leaves the list open");
    assert_eq!(value(&mut fixture), 3);
    assert_eq!(description(&fixture, "pick.2"), (Some("Alone.".to_owned()), true));
}

#[trial]
fn neighbours_with_one_reason_show_it_once() {
    let mut fixture = open();
    assert_eq!(times_painted(&fixture, ONCE), 1, "{:?}", fixture.texts());
    assert_eq!(times_painted(&fixture, WHY), 0, "no row under the caption says it again");
    for key in ["pick.4", "pick.5"] {
        assert_eq!(description(&fixture, key), (Some(WHY.to_owned()), true), "{key}");
    }
    for _ in 0..3 {
        press(&mut fixture, Key::ArrowDown);
    }
    assert_eq!(value(&mut fixture), 3, "the caption is no stop of its own");
    press(&mut fixture, Key::ArrowDown);
    press(&mut fixture, Key::ArrowDown);
    assert_eq!(value(&mut fixture), 6, "both grey rows of the group were stops");
}

fn luminance(color: Color32) -> f32 {
    let linear = |c: u8| {
        let c = f32::from(c) / 255.0;
        if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * linear(color.r()) + 0.7152 * linear(color.g()) + 0.0722 * linear(color.b())
}

/// The contrast of the painted `text` on the fill under it (the last painted over it, in the list).
fn contrast_in(fixture: &mut Fixture, text: &str) -> f32 {
    let shapes = fixture.frame_shapes();
    let (ink, at) = shapes
        .iter()
        .rev()
        .find_map(|shape| match shape {
            Shape::Text(run) if run.galley.text() == text => {
                let ink = run.override_text_color.or_else(|| run.galley.job.sections.first().map(|s| s.format.color));
                let ink = ink.filter(|c| *c != Color32::PLACEHOLDER).unwrap_or(run.fallback_color);
                Some((ink, run.visual_bounding_rect().center()))
            }
            _ => None,
        })
        .expect("the text is painted");
    let ground = shapes
        .iter()
        .rev()
        .find_map(|shape| match shape {
            Shape::Rect(rect) if rect.fill.a() == 255 && rect.rect.contains(at) => Some(rect.fill),
            _ => None,
        })
        .expect("the list has a ground");
    let (a, b) = (luminance(ink), luminance(ground));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

#[trial]
fn the_reason_ink_passes_contrast() {
    for mode in [Mode::Dark, Mode::Light] {
        let mut fixture = open();
        fixture.theme(mode, Contrast::Standard);
        fixture.settle();
        for reason in ["Alone.", ONCE] {
            let ratio = contrast_in(&mut fixture, reason);
            assert!(ratio >= 4.5, "{mode:?} {reason}: {ratio:.2}");
        }
    }
}

/// A stored value that conflicts is grey in the list, and the keys start on it.
#[trial]
fn the_keys_start_on_a_grey_value_the_field_holds() {
    let mut fixture = Fixture::story(&Story::new("select_reasons", select));
    *fixture.data().value("value", 1u8) = 2;
    fixture.settle();
    press(&mut fixture, Key::Tab);
    fixture.key(Key::ArrowDown, Modifiers::ALT);
    fixture.settle();
    press(&mut fixture, Key::ArrowDown);
    assert_eq!(value(&mut fixture), 3);
}

/// A run of rows under one caption stands apart from what comes after it, so the caption is not read as belonging to
/// the row above.
#[trial]
fn a_captioned_run_is_parted_from_its_neighbours() {
    let fixture = open();
    let rect = |key: &str| {
        let node = fixture.tree().find_key(key)[0];
        fixture.target(node).expect("the row has bounds").rect
    };
    let within = rect("pick.2").top() - rect("pick.1").bottom();
    let after = rect("pick.6").top() - rect("pick.5").bottom();
    assert!(after > within + 1.0, "after the run {after}, between rows {within}");
}

/// The chosen value stays readable when it is grey, on either fill of a chosen row.
#[trial]
fn a_chosen_grey_row_is_readable() {
    for chosen in [ChosenOption::Selected, ChosenOption::Accent] {
        for mode in [Mode::Dark, Mode::Light] {
            let mut fixture = Fixture::story(&Story::new("select_reasons", select));
            fixture.root_value(chosen);
            *fixture.data().value("value", 1u8) = 2;
            fixture.theme(mode, Contrast::Standard);
            fixture.settle();
            press(&mut fixture, Key::Tab);
            fixture.key(Key::ArrowDown, Modifiers::ALT);
            fixture.settle();
            assert!(list_open(&mut fixture));
            for text in ["Two", "Alone."] {
                let ratio = contrast_in(&mut fixture, text);
                assert!(ratio >= 4.5, "{chosen:?} {mode:?} {text}: {ratio:.2}");
            }
        }
    }
}
