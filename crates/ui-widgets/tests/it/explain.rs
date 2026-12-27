//! An app's explanation of a component (`contract::explain`) joins its tooltip box after a longer rest.

use craft_behavior::{DisplayOrder, ItemSource};
use craft_ui::buttons::{Button, SplitButton};
use craft_ui::choice::Segmented;
use craft_ui::contract::explain::{Explained, Explainer, explainer, set_explainer};
use craft_ui::contract::{Bind, Entry, MemoView, Props as _, Show as _, ShowCollection as _, ShowContainer as _};
use craft_ui::display::Text;
use craft_ui::layout_components::Stack;
use craft_ui::list::{List, ListRow};
use craft_ui::menu::MenuItem;
use craft_ui::pickers::Select;
use craft_ui::tabs::{Tab, TabStrip};
use craft_ui::testing::{Fixture, pointer, trial};
use craft_ui::text::TextField;
use egui::{Event, Key, Modifiers, Pos2, Rect};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

const SPLIT: &str = "Cuts every clip under the playhead in two.";
const JOIN: &str = "Joins the two halves again.";
const OFF: &str = "Select a clip to use this.";

/// Three buttons in a row: "split" and "join" with a tooltip, "plain" with none and greyed out.
fn fixture() -> (Fixture, [Rc<Cell<Rect>>; 3], Arc<AtomicUsize>) {
    let rects: [Rc<Cell<Rect>>; 3] = std::array::from_fn(|_| Rc::new(Cell::new(Rect::NOTHING)));
    let seen = rects.clone();
    let mut fixture = Fixture::new(move |ui| {
        ui.horizontal(|ui| {
            seen[0].set(Button::new("Cut").tooltip("Razor (R)").automation_key("split").show(ui).rect);
            seen[1].set(Button::new("Glue").tooltip("Join (J)").automation_key("join").show(ui).rect);
            seen[2].set(Button::new("Lift").enabled(false).automation_key("plain").show(ui).rect);
        });
    });
    let lookups = Arc::new(AtomicUsize::new(0));
    let count = lookups.clone();
    let explainer = Explainer::new(5.0, move |control| {
        count.fetch_add(1, Ordering::Relaxed);
        match (control.key?, control.enabled) {
            ("split", _) => Some(SPLIT.to_owned()),
            ("join", _) => Some(JOIN.to_owned()),
            ("plain", false) => Some(OFF.to_owned()),
            _ => None,
        }
    });
    set_explainer(fixture.ctx(), Some(explainer));
    fixture.settle();
    (fixture, rects, lookups)
}

fn hover(fixture: &mut Fixture, at: Pos2) {
    fixture.frame(vec![pointer::moved(at)]);
    fixture.idle(1);
}

/// Lets `seconds` pass on the manual clock.
fn wait(fixture: &mut Fixture, seconds: f64) {
    fixture.advance(seconds);
    fixture.idle(3);
}

/// The painted text that holds `needle`.
fn shown(fixture: &Fixture, needle: &str) -> Option<(String, Rect)> {
    fixture.texts().iter().find(|run| run.text.contains(needle)).map(|run| (run.text.clone(), run.rect))
}

#[trial]
fn the_name_box_grows_into_one_box_with_the_explanation_in_place() {
    let (mut fixture, rects, _) = fixture();
    hover(&mut fixture, rects[0].get().center());
    wait(&mut fixture, 1.0);
    let (name, small) = shown(&fixture, "Razor").expect("the name shows after its short wait");
    assert_eq!(name, "Razor (R)", "with no explanation yet");
    wait(&mut fixture, 3.0);
    assert!(shown(&fixture, SPLIT).is_none(), "not before the wait is over");
    wait(&mut fixture, 1.5);
    let (grown, big) = shown(&fixture, SPLIT).expect("the explanation shows after its wait");
    assert_eq!(grown, format!("Razor (R)\n{SPLIT}"), "one box: the name, the explanation under it");
    assert_eq!(fixture.texts().iter().filter(|run| run.text.contains("Razor")).count(), 1, "never two boxes");
    // (a one-line card centres its line, so the first line of a taller one stands a little higher in the same card)
    assert!((big.min.x - small.min.x).abs() < 1.5, "the same start: {small:?} then {big:?}");
    assert!(big.min.y > rects[0].get().max.y && (big.min.y - small.min.y).abs() < small.height(), "still under it: {small:?} then {big:?}");
}

#[trial]
fn a_neighbour_shows_its_name_at_once_and_its_explanation_only_after_the_whole_wait() {
    let (mut fixture, rects, _) = fixture();
    hover(&mut fixture, rects[0].get().center());
    wait(&mut fixture, 6.0);
    hover(&mut fixture, rects[1].get().center());
    assert!(shown(&fixture, "Join (J)").is_some(), "the premise: the neighbour's name shows at once");
    assert!(shown(&fixture, JOIN).is_none(), "its explanation does not come with it");
    wait(&mut fixture, 4.0);
    assert!(shown(&fixture, JOIN).is_none(), "nor early");
    wait(&mut fixture, 1.5);
    assert!(shown(&fixture, JOIN).is_some(), "it comes after its own wait");
}

#[trial]
fn a_press_hides_the_box_until_the_pointer_leaves() {
    let (mut fixture, rects, _) = fixture();
    let at = rects[0].get().center();
    hover(&mut fixture, at);
    wait(&mut fixture, 6.0);
    assert!(shown(&fixture, SPLIT).is_some(), "the premise");
    fixture.click_at(at);
    wait(&mut fixture, 6.0);
    assert!(shown(&fixture, SPLIT).is_none() && shown(&fixture, "Razor").is_none(), "a press hides it");
    hover(&mut fixture, at + egui::vec2(0.0, 300.0));
    hover(&mut fixture, at);
    wait(&mut fixture, 6.0);
    assert!(shown(&fixture, SPLIT).is_some(), "the pointer left and came back");
}

#[trial]
fn a_greyed_out_button_with_no_name_box_explains_what_it_needs() {
    let (mut fixture, rects, _) = fixture();
    hover(&mut fixture, rects[2].get().center());
    wait(&mut fixture, 4.0);
    assert!(shown(&fixture, OFF).is_none(), "nothing before the wait");
    wait(&mut fixture, 1.5);
    assert_eq!(shown(&fixture, OFF).map(|(text, _)| text).as_deref(), Some(OFF));
}

#[trial]
fn a_focused_button_explains_itself_to_the_eyes_and_the_screen_reader() {
    let (mut fixture, _, _) = fixture();
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.idle(2);
    wait(&mut fixture, 4.0);
    assert!(shown(&fixture, SPLIT).is_none(), "the keyboard waits as long as the pointer");
    wait(&mut fixture, 1.5);
    assert!(shown(&fixture, SPLIT).is_some(), "the keyboard gets the box");
    let tree = fixture.tree();
    let button = tree.keys().into_iter().find(|key| tree.key_of(*key) == Some("split")).expect("the focused button's node");
    let description = tree.description_of(button).expect("the node has a description");
    assert!(description.contains(SPLIT), "the screen reader hears the explanation: {description}");
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.idle(2);
    wait(&mut fixture, 4.0);
    assert!(shown(&fixture, JOIN).is_none(), "the next button starts the wait again");
    wait(&mut fixture, 1.5);
    assert!(shown(&fixture, JOIN).is_some());
}

#[trial]
fn the_waiting_box_asks_for_one_repaint_and_nothing_is_looked_up_without_a_hover() {
    let (mut fixture, rects, lookups) = fixture();
    fixture.idle(3);
    assert_eq!(lookups.load(Ordering::Relaxed), 0, "nothing hovered: nothing looked up");
    hover(&mut fixture, rects[0].get().center());
    wait(&mut fixture, 1.0);
    fixture.settle();
    let delay = fixture.repaint_delay().expect("a repaint is due").as_secs_f64();
    assert!(delay > 2.0 && delay < 5.0, "one repaint when the explanation is due, not a running one: {delay}");
    wait(&mut fixture, 5.0);
    fixture.settle();
    assert!(shown(&fixture, SPLIT).is_some(), "the premise: the box has grown");
    assert!(!fixture.next_frame_asked(), "the grown box at rest asks for no frame: {:?}", fixture.repaint_delay());
}

#[trial]
fn a_button_that_greys_out_on_its_click_stays_silent_until_the_pointer_leaves() {
    for (on_arrival, always) in [(true, true), (false, true), (false, false)] {
        let usable = Rc::new(Cell::new(true));
        let rect = Rc::new(Cell::new(Rect::NOTHING));
        let (state, seen) = (usable.clone(), rect.clone());
        let mut fixture = Fixture::new(move |ui| {
            let button = Button::new("Lift").enabled(state.get()).automation_key("lift").show(ui);
            seen.set(button.rect);
            if craft_ui::contract::clicked(&button) {
                state.set(false);
            }
        });
        let text = move |control: &Explained<'_>| (always || !control.enabled).then(|| OFF.to_owned());
        set_explainer(fixture.ctx(), Some(Explainer::new(5.0, text)));
        fixture.settle();
        let at = rect.get().center();
        if on_arrival {
            fixture.frame(vec![pointer::moved(at), pointer::press(at)]).idle(2);
            fixture.frame(vec![pointer::release(at)]).idle(1);
        } else {
            hover(&mut fixture, at);
            wait(&mut fixture, 1.0);
            fixture.click_at(at);
        }
        wait(&mut fixture, 6.0);
        assert!(!usable.get(), "the premise: the click greyed the button out");
        assert!(shown(&fixture, OFF).is_none(), "on arrival {on_arrival}, always a text {always}: the pointer never left");
        hover(&mut fixture, Pos2::new(at.x, at.y + 300.0));
        hover(&mut fixture, at);
        wait(&mut fixture, 5.5);
        assert!(shown(&fixture, OFF).is_some(), "the pointer came back");
    }
}

/// A box of one button, with no explainer, with one that has nothing to say, and as rich content.
#[trial]
fn without_a_text_and_with_rich_content_the_box_is_what_it_was() {
    let boxes = |explainer: Option<Explainer>, rich: bool| {
        let rect = Rc::new(Cell::new(Rect::NOTHING));
        let seen = rect.clone();
        let mut fixture = Fixture::new(move |ui| {
            let button = Button::new("Cut").tooltip("Razor (R)").automation_key("split");
            if rich {
                seen.set(button.show_with_tip(ui, |ui| drop(ui.label("A card of its own"))).rect);
            } else {
                seen.set(button.show(ui).rect);
            }
        });
        set_explainer(fixture.ctx(), explainer);
        fixture.settle();
        hover(&mut fixture, rect.get().center());
        wait(&mut fixture, 6.0);
        let texts: Vec<(String, Rect)> = fixture.texts().iter().map(|run| (run.text.clone(), run.rect)).collect();
        texts
    };
    assert_eq!(boxes(Some(Explainer::new(5.0, |_| None)), false), boxes(None, false), "nothing to say: nothing changes");
    let says = || Some(Explainer::new(5.0, |_| Some(SPLIT.to_owned())));
    let rich = boxes(says(), true);
    assert_eq!(rich, boxes(None, true), "rich content takes no explanation");
    assert!(rich.iter().any(|(text, _)| text == "A card of its own"), "the premise: the card shows");

    // An explanation that is due at once neither brings the card early nor is asked for.
    let asked = Arc::new(AtomicUsize::new(0));
    let count = asked.clone();
    let at_once = Explainer::new(0.0, move |_| {
        count.fetch_add(1, Ordering::Relaxed);
        Some(SPLIT.to_owned())
    });
    let rect = Rc::new(Cell::new(Rect::NOTHING));
    let seen = rect.clone();
    let mut fixture = Fixture::new(move |ui| {
        let button = Button::new("Cut").tooltip("Razor (R)").automation_key("split");
        seen.set(button.show_with_tip(ui, |ui| drop(ui.label("A card of its own"))).rect);
    });
    set_explainer(fixture.ctx(), Some(at_once));
    fixture.settle();
    hover(&mut fixture, rect.get().center());
    assert!(shown(&fixture, "A card of its own").is_none(), "the card keeps its delay");
    wait(&mut fixture, 1.0);
    assert!(shown(&fixture, "A card of its own").is_some(), "the premise");
    assert_eq!(asked.load(Ordering::Relaxed), 0);
}

#[trial]
fn a_wait_shorter_than_the_names_delay_does_not_bring_the_name_early() {
    for keyboard in [false, true] {
        let (mut fixture, rects, _) = fixture();
        set_explainer(fixture.ctx(), Some(Explainer::new(0.0, |_| Some(SPLIT.to_owned()))));
        fixture.settle();
        if keyboard {
            fixture.key(Key::Tab, Modifiers::NONE);
            fixture.idle(2);
        } else {
            hover(&mut fixture, rects[0].get().center());
        }
        assert!(shown(&fixture, "Razor").is_none() && shown(&fixture, SPLIT).is_none(), "keyboard {keyboard}: the name keeps its delay");
        wait(&mut fixture, 1.0);
        let text = shown(&fixture, SPLIT).map(|(text, _)| text);
        assert_eq!(text, Some(format!("Razor (R)\n{SPLIT}")), "keyboard {keyboard}: one box with both");
    }
}

/// A control can get its name while its explanation shows alone. The box stays, and the name joins it when it is due.
#[trial]
fn a_name_given_while_the_explanation_shows_alone_keeps_its_delay() {
    let named = Rc::new(Cell::new(false));
    let give = named.clone();
    let mut fixture = Fixture::new(move |ui| {
        let button = Button::new("Cut").automation_key("split");
        let _ = if give.get() { button.tooltip("Razor (R)").show(ui) } else { button.show(ui) };
    });
    set_explainer(fixture.ctx(), Some(Explainer::new(0.0, |_| Some(SPLIT.to_owned()))));
    fixture.settle();
    let at = fixture.by_label("Cut").expect("the button").center();
    hover(&mut fixture, at);
    let text = |fixture: &Fixture| shown(fixture, SPLIT).map(|(text, _)| text);
    assert_eq!(text(&fixture).as_deref(), Some(SPLIT), "the premise: the explanation alone");
    named.set(true);
    fixture.idle(2);
    assert_eq!(text(&fixture).as_deref(), Some(SPLIT), "the name is not due yet");
    wait(&mut fixture, 1.0);
    assert_eq!(text(&fixture), Some(format!("Razor (R)\n{SPLIT}")), "one box with both");
}

/// So does a name given right after another button's box hid, when a neighbour's name would show at once: also where the
/// explanation goes as the name comes.
#[trial]
fn a_name_given_under_an_explanation_alone_keeps_its_delay_beside_a_box_that_just_hid() {
    for goes in [false, true] {
        let named = Rc::new(Cell::new(false));
        let give = named.clone();
        let mut fixture = Fixture::new(move |ui| {
            ui.horizontal(|ui| {
                Button::new("Glue").tooltip("Join (J)").automation_key("join").show(ui);
                let button = Button::new("Cut").automation_key("split");
                let _ = if give.get() { button.tooltip("Razor (R)").show(ui) } else { button.enabled(!goes).show(ui) };
            });
        });
        let explain = move |control: &Explained<'_>| (control.key? == "split" && !(goes && control.enabled)).then(|| SPLIT.to_owned());
        set_explainer(fixture.ctx(), Some(Explainer::new(0.0, explain)));
        fixture.settle();
        let [join, split] = ["Glue", "Cut"].map(|label| fixture.by_label(label).expect("the button").center());
        hover(&mut fixture, join);
        wait(&mut fixture, 1.0);
        assert!(shown(&fixture, "Join (J)").is_some(), "goes {goes}: the premise, the neighbour's name shows");
        hover(&mut fixture, split);
        let text = shown(&fixture, SPLIT).map(|(text, _)| text);
        assert_eq!(text.as_deref(), Some(SPLIT), "goes {goes}: the premise, the explanation alone");
        named.set(true);
        for _ in 0..3 {
            wait(&mut fixture, 0.1);
            assert!(shown(&fixture, "Razor").is_none(), "goes {goes}: the name is not due yet");
        }
        wait(&mut fixture, 1.0);
        assert!(shown(&fixture, "Razor").is_some(), "goes {goes}: it comes after its delay");
    }
}

/// A greyed-out button is explained; while the pointer rests there the app enables it and gives it a tooltip. The app is
/// asked again, so the box goes, and the name comes after its own delay, not at once as beside a box that just hid.
#[trial]
fn a_button_enabled_and_named_under_its_explanation_shows_its_name_after_the_delay() {
    let named = Rc::new(Cell::new(false));
    let give = named.clone();
    let mut fixture = Fixture::new(move |ui| {
        let button = Button::new("Cut").automation_key("split");
        let _ = if give.get() { button.tooltip("Razor (R)").show(ui) } else { button.enabled(false).show(ui) };
    });
    set_explainer(fixture.ctx(), Some(Explainer::new(5.0, |control| (!control.enabled).then(|| OFF.to_owned()))));
    fixture.settle();
    let at = fixture.by_label("Cut").expect("the button").center();
    hover(&mut fixture, at);
    wait(&mut fixture, 6.0);
    assert!(shown(&fixture, OFF).is_some(), "the premise: the explanation alone");
    named.set(true);
    for _ in 0..4 {
        fixture.idle(1);
        assert!(shown(&fixture, "Razor").is_none(), "the name is not due yet");
    }
    wait(&mut fixture, 1.0);
    assert!(shown(&fixture, "Razor").is_some(), "it comes after its delay");
}

#[trial]
fn a_neighbour_of_a_box_with_an_explanation_alone_shows_its_name_at_once() {
    let (mut fixture, rects, _) = fixture();
    hover(&mut fixture, rects[2].get().center());
    wait(&mut fixture, 6.0);
    assert!(shown(&fixture, OFF).is_some(), "the premise: the explanation alone");
    hover(&mut fixture, rects[1].get().center());
    assert!(shown(&fixture, "Join (J)").is_some());
}

/// A control with rich content is not explained to a screen reader either: nobody can see the text.
#[trial]
fn a_focused_control_with_rich_content_is_not_described_by_the_explanation() {
    let mut fixture = Fixture::new(|ui| {
        let _ = Button::new("Cut").tooltip("Razor (R)").automation_key("split").show_with_tip(ui, |ui| drop(ui.label("A card of its own")));
    });
    explain_all(&mut fixture);
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.idle(2);
    wait(&mut fixture, 8.0);
    assert!(shown(&fixture, "A card of its own").is_some(), "the premise: the keyboard is on the button");
    let tree = fixture.tree();
    let read: Vec<&str> = tree.keys().into_iter().filter_map(|key| tree.description_of(key)).collect();
    assert!(read.iter().all(|description| !description.contains(SPLIT)), "{read:?}");
}

/// An app that answers every lookup with one text.
fn explain_all(fixture: &mut Fixture) {
    set_explainer(fixture.ctx(), Some(Explainer::new(5.0, |_: &Explained<'_>| Some(SPLIT.to_owned()))));
    fixture.settle();
}

#[trial]
fn a_box_that_fades_out_keeps_its_text() {
    let (mut fixture, rects, _) = fixture();
    for at in [0, 2] {
        hover(&mut fixture, rects[at].get().center());
        wait(&mut fixture, 6.0);
        let text = if at == 0 { SPLIT } else { OFF };
        let (before, _) = shown(&fixture, text).expect("the premise: the box has grown");
        fixture.frame(vec![pointer::moved(Pos2::new(rects[at].get().center().x, 250.0))]);
        assert_eq!(shown(&fixture, text).map(|(now, _)| now), Some(before), "fading with its whole text");
        wait(&mut fixture, 1.0);
        assert!(shown(&fixture, text).is_none(), "and gone");
    }
}

/// The split button's arrow has an action of its own: the button's text says nothing true of it. The rest on the button
/// goes on, so the text is there when the pointer comes back from the arrow.
#[trial]
fn a_part_with_its_own_action_is_not_explained_as_its_component() {
    for usable in [true, false] {
        let rect = Rc::new(Cell::new(Rect::NOTHING));
        let seen = rect.clone();
        let mut fixture = Fixture::new(move |ui| {
            let entries = [Entry::new(0_u8, "Paste in place")];
            seen.set(SplitButton::new("Paste", &entries).automation_key("paste").enabled(usable).show(ui).response.rect);
        });
        explain_all(&mut fixture);
        let arrow = Pos2::new(rect.get().right() - 4.0, rect.get().center().y);
        let main = Pos2::new(rect.get().left() + 6.0, rect.get().center().y);
        hover(&mut fixture, arrow);
        wait(&mut fixture, 8.0);
        assert!(shown(&fixture, SPLIT).is_none(), "nothing on the arrow (usable {usable})");
        hover(&mut fixture, main);
        wait(&mut fixture, 1.0);
        assert!(shown(&fixture, SPLIT).is_some(), "the button, on which the pointer has rested long enough (usable {usable})");
    }
}

#[trial]
fn a_segment_is_not_explained_and_a_selects_face_is() {
    let entries = [Entry::new(1_u8, "Add").key("add"), Entry::new(2_u8, "Cut").key("cut"), Entry::new(3_u8, "Trim").key("trim").enabled(false)];
    let shown_at = Rc::new(Cell::new(Rect::NOTHING));
    let seen = shown_at.clone();
    let mut fixture = Fixture::new(move |ui| {
        let _ = Segmented::new("Combine", Bind::given(1_u8), &entries).automation_key("combine").show(ui);
        seen.set(Select::new("Mode", Bind::given(1_u8), &entries).automation_key("mode").show(ui).response.rect);
        let off = [Entry::new(1_u8, "Union"), Entry::new(2_u8, "Exclude")];
        let _ = Segmented::new("Shapes", Bind::given(1_u8), &off).automation_key("shapes").enabled(false).show(ui);
    });
    explain_all(&mut fixture);
    let segment = fixture.by_label("Cut").expect("the second segment").center();
    hover(&mut fixture, segment);
    wait(&mut fixture, 8.0);
    assert!(shown(&fixture, SPLIT).is_none(), "nothing on a segment");
    let greyed = fixture.by_label("Trim").expect("the greyed-out segment").center();
    hover(&mut fixture, greyed);
    wait(&mut fixture, 8.0);
    assert!(shown(&fixture, SPLIT).is_none(), "nor on a greyed-out one");
    let of_greyed = fixture.by_label("Exclude").expect("a segment of the greyed-out control").center();
    hover(&mut fixture, of_greyed);
    wait(&mut fixture, 8.0);
    assert!(shown(&fixture, SPLIT).is_none(), "nor on one of a greyed-out control");
    hover(&mut fixture, shown_at.get().center());
    wait(&mut fixture, 5.5);
    assert!(shown(&fixture, SPLIT).is_some(), "the face is the whole select");
}

struct TwoTabs;

impl DisplayOrder<usize> for TwoTabs {
    fn len(&self) -> usize {
        2
    }
    fn key(&self, at: usize) -> usize {
        at
    }
}

impl ItemSource<usize> for TwoTabs {}

/// A tab under the pointer or the keyboard is not explained as its strip, also in the strip's accessibility tree.
#[trial]
fn a_tab_is_not_explained_as_its_strip() {
    let mut fixture = Fixture::new(|ui| {
        let _ = TabStrip::new("Files").shown(0).automation_key("files").show_items(ui, &TwoTabs, &mut |at, _| {
            if *at == 0 { Tab::new("Intro").tooltip("Intro.mov") } else { Tab::new("Outro") }
        });
    });
    explain_all(&mut fixture);
    for name in ["Intro", "Outro"] {
        let tab = fixture.by_label(name).expect("the tab").center();
        hover(&mut fixture, tab);
        wait(&mut fixture, 8.0);
        assert!(shown(&fixture, SPLIT).is_none(), "nothing on the tab {name}");
    }
    hover(&mut fixture, Pos2::new(200.0, 250.0));
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.idle(2);
    fixture.key(Key::ArrowRight, Modifiers::NONE);
    fixture.idle(2);
    wait(&mut fixture, 8.0);
    assert!(shown(&fixture, SPLIT).is_none(), "nothing on the tab the keyboard is on");
    let tree = fixture.tree();
    let read: Vec<&str> = tree.keys().into_iter().filter_map(|key| tree.description_of(key)).collect();
    assert!(read.iter().all(|description| !description.contains(SPLIT)), "nor read as a description: {read:?}");
}

#[trial]
fn a_menu_row_is_not_explained() {
    let mut fixture = Fixture::new(|ui| {
        let _ = MenuItem::new("Paste").automation_key("paste").show(ui);
    });
    explain_all(&mut fixture);
    let row = fixture.by_label("Paste").expect("the row").center();
    hover(&mut fixture, row);
    wait(&mut fixture, 8.0);
    assert!(shown(&fixture, SPLIT).is_none());
}

/// A list's row under the pointer is explained neither as its list nor as a control of its own, greyed out or not; a
/// list that has the keyboard is explained.
#[trial]
fn a_row_is_not_explained_as_its_list() {
    let mut fixture = Fixture::new(|ui| {
        let _ =
            List::new("Tracks").automation_key("tracks").show_items(ui, &TwoTabs, &mut |at, _| ListRow::new(format!("Track {at}")).enabled(*at == 1));
    });
    explain_all(&mut fixture);
    let row = fixture.by_label("Track 1").expect("the row").center();
    hover(&mut fixture, row);
    wait(&mut fixture, 8.0);
    assert!(shown(&fixture, SPLIT).is_none(), "nothing on a row");
    let greyed = fixture.by_label("Track 0").expect("the greyed-out row").center();
    hover(&mut fixture, greyed);
    wait(&mut fixture, 8.0);
    assert!(shown(&fixture, SPLIT).is_none(), "nor on a greyed-out one");
    hover(&mut fixture, Pos2::new(row.x, 280.0));
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.idle(2);
    fixture.key(Key::ArrowDown, Modifiers::NONE);
    fixture.idle(2);
    wait(&mut fixture, 8.0);
    assert!(shown(&fixture, SPLIT).is_some(), "the keyboard is on the list, also after an arrow moved it to a row");
}

/// Typing is no rest: the box of a field the keyboard is on waits from the last key.
#[trial]
fn typing_in_a_field_keeps_its_explanation_away() {
    let mut fixture = Fixture::new(|ui| {
        let _ = TextField::new("Name", Bind::given(String::new())).automation_key("name").show(ui);
    });
    explain_all(&mut fixture);
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.idle(2);
    for _ in 0..3 {
        wait(&mut fixture, 3.0);
        fixture.frame(vec![Event::Text("a".to_owned())]).idle(1);
        assert!(shown(&fixture, SPLIT).is_none(), "not while typing");
    }
    wait(&mut fixture, 5.5);
    assert!(shown(&fixture, SPLIT).is_some(), "after a rest");
}

/// A memoized view (a panel) replays its last run while nothing it read changed: a new or removed explainer is a change.
#[trial]
fn a_new_or_removed_explainer_reaches_a_control_in_a_memoized_view() {
    for keyboard in [false, true] {
        let mut fixture = Fixture::new(|ui| {
            let _ = MemoView::new("tools", (), |_: &mut (), ui: &mut egui::Ui| {
                let _ = Button::new("Cut").tooltip("Razor (R)").automation_key("split").show(ui);
            })
            .show(ui);
        });
        fixture.settle();
        if keyboard {
            fixture.key(Key::Tab, Modifiers::NONE);
            fixture.idle(2);
        } else {
            let at = fixture.by_label("Cut").expect("the button").center();
            hover(&mut fixture, at);
        }
        for text in [Some(SPLIT), Some(JOIN), None, Some(SPLIT)] {
            let explainer = text.map(|text| Explainer::new(5.0, move |_: &Explained<'_>| Some(text.to_owned())));
            set_explainer(fixture.ctx(), explainer);
            fixture.idle(2);
            wait(&mut fixture, 6.0);
            let expected = text.map_or_else(|| "Razor (R)".to_owned(), |text| format!("Razor (R)\n{text}"));
            assert_eq!(shown(&fixture, "Razor").map(|(now, _)| now), Some(expected), "the box, keyboard {keyboard}");
            if keyboard {
                let tree = fixture.tree();
                let button = tree.keys().into_iter().find(|key| tree.key_of(*key) == Some("split")).expect("the focused button's node");
                let description = tree.description_of(button).unwrap_or_default();
                for other in [SPLIT, JOIN] {
                    assert_eq!(description.contains(other), text == Some(other), "{text:?} is what is read: {description}");
                }
            }
        }
    }
}

/// A container measures its content again after a sibling changed size, and decides there whether the view replays: the
/// explainer is one of the inputs it compares.
#[trial]
fn a_control_in_a_view_that_is_measured_again_keeps_its_explanation() {
    for keyboard in [false, true] {
        let label = Rc::new(Cell::new("Short"));
        let text = label.clone();
        let mut fixture = Fixture::new(move |ui| {
            Stack::new().fill().show(ui, |ui, _| {
                let _ = MemoView::new("tools", (), |_: &mut (), ui: &mut egui::Ui| {
                    let _ = Button::new("Cut").tooltip("Razor (R)").automation_key("split").show(ui);
                })
                .show(ui);
                Text::new(text.get()).show(ui);
            });
        });
        explain_all(&mut fixture);
        if keyboard {
            fixture.key(Key::Tab, Modifiers::NONE);
            fixture.idle(2);
        } else {
            let at = fixture.by_label("Cut").expect("the button").center();
            hover(&mut fixture, at);
        }
        wait(&mut fixture, 6.0);
        let grown = shown(&fixture, "Razor").map(|(now, _)| now);
        assert!(grown.as_ref().is_some_and(|now| now.contains(SPLIT)), "{grown:?}, keyboard {keyboard}");
        label.set("A much longer label than before");
        fixture.idle(3);
        assert_eq!(shown(&fixture, "Razor").map(|(now, _)| now), grown, "keyboard {keyboard}");
    }
}

/// An app can read the explainer in content that its container measures.
#[trial]
fn measured_content_can_read_the_explainer() {
    for given in [false, true] {
        let read = Rc::new(Cell::new(None));
        let seen = read.clone();
        let mut fixture = Fixture::new(move |ui| {
            Stack::new().fill().show(ui, |ui, _| {
                seen.set(Some(explainer(ui.ctx()).is_some()));
                Text::new("Short").show(ui);
            });
        });
        if given {
            set_explainer(fixture.ctx(), Some(Explainer::new(1.0, |_| None)));
        }
        fixture.settle();
        assert_eq!(read.get(), Some(given));
    }
}

/// An app can change its explanations while every window rests: each one is drawn again, so none keeps the old text.
#[trial]
fn another_explainer_draws_every_window_again() {
    let (mut fixture, _, _) = fixture();
    let one = Explainer::new(5.0, |_| None);
    for (case, (next, asks)) in [(Some(one.clone()), true), (Some(one), false), (None, true), (None, false)].into_iter().enumerate() {
        // (another window each time: the fixture draws only its own, so a request for another one stays open)
        let other = egui::ViewportId::from_hash_of(("another window", case));
        fixture.settle();
        fixture.ctx().input_mut(|input| input.raw.viewports.insert(other, egui::ViewportInfo::default()));
        assert!(!fixture.repaint_requested() && !fixture.ctx().has_requested_repaint_for(&other), "the premise: at rest");
        set_explainer(fixture.ctx(), next);
        assert_eq!(fixture.repaint_requested(), asks);
        assert_eq!(fixture.ctx().has_requested_repaint_for(&other), asks, "the other window, case {case}");
    }
}

#[trial]
fn a_wait_out_of_range_is_brought_into_it() {
    let wait = |seconds: f64| Explainer::new(seconds, |_| None).wait();
    let longest = wait(f64::INFINITY);
    assert!(longest.is_finite() && longest > wait(10.0), "{longest}");
    assert!((wait(f64::MAX) - longest).abs() < f64::EPSILON && (wait(f64::NAN) - longest).abs() < f64::EPSILON);
    assert!(wait(-1.0).abs() < f64::EPSILON && wait(f64::NEG_INFINITY).abs() < f64::EPSILON);
}
