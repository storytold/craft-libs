//! What `before_input` does with each event of a frame.

use super::hooks::{Log, focused, press, shown_text, typed};
use craft_behavior::{Granularity, Intent, MoveMods, NavMove};
use craft_ui::choice::Rating;
use craft_ui::contract::{Bind, EditCause, EditReply, HookProps as _, InputReply, Props as _, Role, Show as _, input_for_app};
use craft_ui::form::SliderField;
use craft_ui::testing::focus::AccessActionKind;
use craft_ui::testing::{Fixture, trial};
use craft_ui::text::TextField;
use craft_ui::value_drag::{ScalarKeyPolicy, ScalarKeyTrigger, Slider};
use egui::{Event, Key, Modifiers};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

/// A text field over `start`, focused, with the caret at the end; `reply` is its `before_input` hook. Gives the text, what
/// the hook was asked and what the app took.
struct Typing {
    fixture: Fixture,
    text: Rc<RefCell<String>>,
    asked: Log<Intent>,
    taken: Rc<RefCell<Vec<Intent>>>,
}

fn typing(start: &str, reply: impl Fn(&Intent, usize) -> InputReply + Send + Sync + 'static) -> Typing {
    let text = Rc::new(RefCell::new(start.to_owned()));
    let (asked, taken) = (Log::new(), Rc::<RefCell<Vec<Intent>>>::default());
    let (reply, ready, count) = (Arc::new(reply), Arc::new(AtomicBool::new(false)), Arc::new(AtomicUsize::new(0)));
    let (held, heard, app) = (text.clone(), asked.clone(), taken.clone());
    let asks = ready.clone();
    let mut fixture = Fixture::new(move |ui| {
        let (reply, heard, asks, count) = (reply.clone(), heard.clone(), asks.clone(), count.clone());
        let mut now = held.borrow_mut();
        let out = TextField::new("Name", Bind::bound(&mut *now))
            .id_salt("name")
            .before_input(move |input| {
                if !asks.load(Ordering::Relaxed) || matches!(input.intent, Intent::Release { .. } | Intent::Activate) {
                    return InputReply::Control;
                }
                heard.push(input.intent.clone());
                reply(input.intent, count.fetch_add(1, Ordering::Relaxed) + 1)
            })
            .show(ui);
        app.borrow_mut().extend(input_for_app(&out.response));
    });
    fixture.settle();
    let at = fixture.by_label("Name").expect("the field");
    fixture.click(&at).settle();
    fixture.key(Key::End, Modifiers::NONE).settle();
    ready.store(true, Ordering::Relaxed);
    Typing { fixture, text, asked, taken }
}

fn down(key: Key) -> Event {
    press(key).remove(0)
}

fn moved(mv: NavMove) -> Intent {
    Intent::Move(mv, MoveMods::PLAIN)
}

/// Each typed text and each key is asked about once, and one the app takes is reported once.
#[trial]
fn one_input_is_asked_about_and_reported_once() {
    let mut typing =
        typing("ab", |intent, _| if matches!(intent, Intent::Text(text) if &**text == "x") { InputReply::App } else { InputReply::Control });
    typing.fixture.frame([typed("x"), typed("c"), vec![down(Key::Backspace)]].concat()).settle();
    assert_eq!(*typing.text.borrow(), "ab", "the c is typed and deleted");
    let asked = typing.asked.take();
    assert_eq!(asked.len(), 3, "{asked:?}");
    assert_eq!(*typing.taken.borrow(), [Intent::Text("x".into())]);
}

/// Taking one key leaves every other event of the frame to the text, an equal press too.
#[trial]
fn taking_a_key_leaves_the_others_of_its_frame() {
    // The first Backspace goes to the app, the second deletes.
    let mut first = typing("123", |_, nth| if nth == 1 { InputReply::App } else { InputReply::Control });
    first.fixture.frame(vec![down(Key::Backspace), down(Key::Backspace)]).settle();
    assert_eq!(*first.text.borrow(), "12");
    // Left goes to the app; the Right beside it, another key of the same kind of move, still moves the caret.
    let mut arrows = typing("123", |intent, _| if *intent == moved(NavMove::Back) { InputReply::App } else { InputReply::Control });
    arrows.fixture.key(Key::Home, Modifiers::NONE).settle();
    arrows.fixture.frame([vec![down(Key::ArrowRight), down(Key::ArrowLeft)], typed("x")].concat()).settle();
    assert_eq!(*arrows.text.borrow(), "1x23");
    // Delete goes to the app; Backspace gives the same intent with another direction.
    let mut deletes =
        typing("123", |intent, _| if matches!(intent, Intent::Delete { forward: true, .. }) { InputReply::Around } else { InputReply::Control });
    deletes.fixture.frame(vec![down(Key::Delete), down(Key::Backspace)]).settle();
    assert_eq!(*deletes.text.borrow(), "12");
}

/// An input a hook gives in place of another does in a text what its own key or typing does.
#[trial]
fn a_replacement_reaches_the_text() {
    let cases: [(&str, Vec<Event>, Intent, &str); 9] = [
        ("a key types", vec![down(Key::ArrowUp)], Intent::Text("9".into()), "1239|"),
        ("a letter deletes back", typed("x"), Intent::delete(false, Granularity::Unit), "12|"),
        ("a letter deletes a word", typed("x"), Intent::delete(false, Granularity::Word), "|"),
        ("a letter moves the caret", typed("x"), moved(NavMove::Back), "12|3"),
        ("a letter moves to the start", typed("x"), Intent::Move(NavMove::Start, MoveMods::new(false, false, Granularity::Line)), "|123"),
        ("a key turns round", vec![down(Key::Backspace)], moved(NavMove::Back), "12|3"),
        ("a letter moves a word back", typed("x"), Intent::Move(NavMove::Back, MoveMods::new(false, false, Granularity::Word)), "|123"),
        ("a plain move to the start", typed("x"), Intent::Move(NavMove::Start, MoveMods::PLAIN), "|123"),
        ("a move to the document's start", typed("x"), Intent::Move(NavMove::Start, MoveMods::new(false, false, Granularity::Document)), "|123"),
    ];
    for (case, events, instead, expected) in cases {
        let mut typing = typing("123", move |intent, nth| {
            if nth == 1 && !matches!(intent, Intent::Text(text) if &**text == "|") {
                InputReply::Instead(instead.clone())
            } else {
                InputReply::Control
            }
        });
        typing.fixture.frame(events).settle();
        // The bar shows where the caret is.
        typing.fixture.frame(typed("|")).settle();
        assert_eq!(*typing.text.borrow(), expected, "{case}");
    }
}

/// A letter that steps a number field: the field takes the move once, and `before_edit` hears that a key made it.
#[trial]
fn a_letter_steps_a_number_as_its_key_does() {
    let (asked, causes) = (Log::new(), Log::new());
    let (letters, heard) = (asked.clone(), causes.clone());
    let (mut fixture, value) = focused(10.0, move |field| {
        let (letters, heard) = (letters.clone(), heard.clone());
        field
            .before_input(move |input| match input.intent {
                Intent::Text(text) if &**text == "k" => {
                    letters.push(());
                    InputReply::Instead(moved(NavMove::Up))
                }
                _ => InputReply::Control,
            })
            .before_edit(move |edit| {
                heard.push(edit.cause);
                EditReply::Accept
            })
    });
    fixture.frame(typed("k")).settle();
    assert_eq!((value.get(), shown_text(&mut fixture).as_str()), (Some(11.0), "11"));
    assert_eq!((causes.take(), asked.take().len()), (vec![EditCause::Key], 1));
}

/// A letter that stands for Enter ends the edit as Enter does.
#[trial]
fn a_letter_ends_the_edit_as_enter_does() {
    let (mut fixture, value) = focused(10.0, |field| {
        field
            .before_input(|input| match input.intent {
                Intent::Text(text) if &**text == "=" => InputReply::Instead(Intent::Submit),
                _ => InputReply::Control,
            })
            .before_edit(|edit| EditReply::Use(edit.new.map(|new| (new / 5.0).round() * 5.0)))
    });
    fixture.frame(typed("4")).frame(typed("2")).settle();
    assert_eq!(shown_text(&mut fixture), "42");
    fixture.frame(typed("=")).settle();
    assert_eq!((value.get(), shown_text(&mut fixture).as_str()), (Some(40.0), "40"));
}

/// A key a hook turns into a sideways move on a slider is a key's edit, not a screen reader's.
#[trial]
fn a_replaced_key_keeps_its_cause() {
    let (value, causes) = (Rc::new(Cell::new(50.0)), Log::new());
    let (held, heard) = (value.clone(), causes.clone());
    let mut fixture = Fixture::new(move |ui| {
        let (mut now, heard) = (held.get(), heard.clone());
        Slider::new(Bind::bound(&mut now), 0.0..=100.0)
            .label("Level")
            .before_input(|input| if *input.intent == moved(NavMove::Up) { InputReply::Instead(moved(NavMove::Back)) } else { InputReply::Control })
            .before_edit(move |edit| {
                heard.push(edit.cause);
                EditReply::Accept
            })
            .show(ui);
        held.set(now);
    });
    fixture.settle();
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
    assert_eq!((value.get(), causes.take()), (49.0, vec![EditCause::Key]));
}

/// The arrows a hovered slider row takes pass its hook too.
#[trial]
fn the_keys_of_a_slider_row_pass_the_hook() {
    for reply in [InputReply::Control, InputReply::App, InputReply::Instead(moved(NavMove::Down))] {
        let (value, taken) = (Rc::new(Cell::new(50.0)), Rc::new(Cell::new(0)));
        let (held, heard, given) = (value.clone(), taken.clone(), reply.clone());
        let mut fixture = Fixture::new(move |ui| {
            let (mut now, given) = (held.get(), given.clone());
            let out = SliderField::new("Level", Bind::bound(&mut now), 0.0..=100.0)
                .key_policy(ScalarKeyPolicy::new(4.0).trigger(ScalarKeyTrigger::HoveredOrFocused))
                .before_input(move |input| if *input.intent == moved(NavMove::Up) { given.clone() } else { InputReply::Control })
                .show(ui);
            heard.set(heard.get() + input_for_app(&out.edit.response).len());
            held.set(now);
        });
        fixture.settle();
        let slider = fixture.by_role(Role::SLIDER).first().expect("the slider").center();
        fixture.frame(vec![craft_ui::testing::pointer::moved(slider)]).settle();
        fixture.frame(press(Key::ArrowUp)).settle();
        let expected = match reply {
            InputReply::Control => (true, 0),
            InputReply::App => (false, 1),
            _ => (false, 0),
        };
        assert_eq!((value.get() > 50.0, taken.get()), expected, "{reply:?}: {}", value.get());
        assert_eq!(value.get() < 50.0, matches!(reply, InputReply::Instead(_)), "{reply:?}: {}", value.get());
    }
}

/// A text and a key of one frame are asked about in the order they came.
#[trial]
fn inputs_are_asked_about_in_the_order_they_came() {
    let mut typing = typing("ab", |_, nth| if nth == 1 { InputReply::App } else { InputReply::Control });
    typing.fixture.frame([typed("x"), vec![down(Key::Backspace)]].concat()).settle();
    assert_eq!(typing.asked.take(), [Intent::Text("x".into()), Intent::delete(false, Granularity::Unit)]);
    assert_eq!((typing.text.borrow().as_str(), typing.taken.borrow().as_slice()), ("a", [Intent::Text("x".into())].as_slice()));
}

/// A screen reader's click on a text field that the app takes is reported once.
#[trial]
fn a_screen_readers_click_on_a_text_is_reported_once() {
    let taken = Rc::new(RefCell::new(Vec::new()));
    let heard = taken.clone();
    let mut text = "ab".to_owned();
    let mut fixture = Fixture::new(move |ui| {
        let field = TextField::new("Name", Bind::bound(&mut text)).id_salt("name");
        let out = field.before_input(|input| if *input.intent == Intent::Activate { InputReply::App } else { InputReply::Control }).show(ui);
        heard.borrow_mut().extend(input_for_app(&out.response));
    });
    fixture.settle();
    let node = fixture.by_label("Name").expect("the field");
    fixture.access(AccessActionKind::Click, &node).settle();
    assert_eq!(*taken.borrow(), [Intent::Activate]);
}

/// A click the app takes does nothing in the control, also where the control reads it from the part under the pointer.
#[trial]
fn a_taken_click_on_a_star_does_not_rate() {
    for taken in [false, true] {
        let (value, reported) = (Rc::new(Cell::new(1u8)), Log::new());
        let (held, heard) = (value.clone(), reported.clone());
        let mut fixture = Fixture::new(move |ui| {
            let mut now = held.get();
            let rating = Rating::new(Bind::bound(&mut now), 5).label("Rating");
            let out = rating.before_input(move |_| if taken { InputReply::App } else { InputReply::Control }).show(ui);
            for input in input_for_app(&out.response) {
                heard.push(input);
            }
            held.set(now);
        });
        fixture.settle();
        let rect = fixture.by_label("Rating").expect("the rating").rect;
        fixture.click_at(rect.lerp_inside(egui::vec2(0.7, 0.5))).settle();
        assert_eq!(value.get() == 1, taken);
        assert_eq!(reported.take(), if taken { vec![Intent::Activate] } else { vec![] });
    }
}
