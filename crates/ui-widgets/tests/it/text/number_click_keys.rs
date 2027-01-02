//! The keys and the wheel after a click on a number field, under every `ScrubDrags`: what drags do in the body changes
//! neither what the click arms nor where the next key goes.

use craft_behavior::GESTURE_GAP;
use craft_ui::contract::{Bind, Show as _};
use craft_ui::form::SliderField;
use craft_ui::runtime::env::{RootEnv, ScrubDrags};
use craft_ui::testing::pointer::{moved, press, release, wheel_lines};
use craft_ui::testing::{Fixture, trial};
use craft_ui::text::{NumberField, TextField};
use egui::{CursorIcon, Event, Key, Modifiers, Vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const POLICIES: [ScrubDrags; 4] = [ScrubDrags::FieldAndLabel, ScrubDrags::LabelOnly, ScrubDrags::Handle, ScrubDrags::Off];

/// The component whose stop holds the focus, by its access name.
fn focused_name(fixture: &Fixture) -> Option<String> {
    let tree = fixture.tree();
    fixture.focused_stop().and_then(|(id, _)| tree.name(id)).map(str::to_owned)
}

/// A click arms the field for the wheel until the pointer leaves it: after Tab moved the focus on, the wheel over the
/// field still steps it where the wheel goes to the control under the pointer, and the run commits once the wheel rests.
#[trial]
fn the_wheel_steps_a_clicked_number_field_after_tab_left_it() {
    for policy in POLICIES {
        let values = Rc::new([Cell::new(Some(5.0)), Cell::new(Some(9.0))]);
        let held = Rc::clone(&values);
        let mut fixture = Fixture::new(move |ui| {
            for (name, value) in ["Width", "Height"].into_iter().zip(held.iter()) {
                let mut now = value.get();
                NumberField::new(name, Bind::bound(&mut now)).show(ui);
                value.set(now);
            }
        });
        fixture.root(RootEnv::default().pointer_scoped_field_wheel(true)).root_value(policy).settle();
        let field = fixture.by_label("Width").expect("the field");
        fixture.click(&field).key(Key::Tab, Modifiers::NONE).settle();
        assert_eq!(focused_name(&fixture).as_deref(), Some("Height"), "{policy:?}: Tab moves the focus on");
        fixture.frame(vec![moved(field.center()), wheel_lines(1.0)]);
        assert_eq!(values[0].get(), Some(6.0), "{policy:?}: the wheel steps the clicked field");
        fixture.advance(GESTURE_GAP * 2.0).idle(3);
        assert_eq!((values[0].get(), values[1].get()), (Some(6.0), Some(9.0)), "{policy:?}: the step stays, on that field alone");
    }
}

/// Escape while the button that pressed the field is still down ends the wheel edit under it and puts the value back.
#[trial]
fn escape_under_a_held_press_puts_back_a_wheel_edit() {
    for policy in POLICIES {
        let value = Rc::new(Cell::new(Some(5.0)));
        let held = Rc::clone(&value);
        let mut fixture = Fixture::new(move |ui| {
            let mut now = held.get();
            NumberField::new("Width", Bind::bound(&mut now)).show(ui);
            held.set(now);
        });
        fixture.root_value(policy).settle();
        let at = fixture.by_label("Width").expect("the field").center();
        fixture.frame(vec![moved(at), press(at)]).frame(vec![wheel_lines(1.0)]);
        assert_eq!(value.get(), Some(6.0), "{policy:?}: the wheel steps the pressed field");
        fixture.key(Key::Escape, Modifiers::NONE);
        assert_eq!(value.get(), Some(5.0), "{policy:?}: Escape puts the value back");
        fixture.frame(vec![release(at)]).advance(GESTURE_GAP * 2.0).idle(3);
        assert_eq!(value.get(), Some(5.0), "{policy:?}: the canceled edit commits nothing");
    }
}

/// Tab and Shift+Tab in the frame of a click's release move the focus, whether the press entered the field or landed in
/// it while it was in edit, for a number field, a slider's number and a text field.
#[trial]
fn tab_in_the_frame_of_a_clicks_release_keeps_the_focus_it_moved() {
    for policy in POLICIES {
        let mut fixture = Fixture::new(|ui| {
            TextField::new("First", Bind::bound(&mut String::from("a"))).show(ui);
            NumberField::new("Number", Bind::bound(&mut Some(5.0))).show(ui);
            TextField::new("Text", Bind::bound(&mut String::from("b"))).show(ui);
            SliderField::new("Slider", Bind::bound(&mut 20.0), 0.0..=100.0).show(ui);
            TextField::new("Last", Bind::bound(&mut String::from("c"))).show(ui);
        });
        fixture.root_value(policy).settle();
        let spin = |fixture: &Fixture, name: &str| {
            let tree = fixture.tree();
            let shown = fixture.by_role(craft_ui::contract::Role::SPIN_BUTTON);
            shown.into_iter().find(|target| tree.name_of(target.node) == Some(name)).expect("the number")
        };
        let targets = [
            ("Number", spin(&fixture, "Number").center()),
            ("Text", fixture.by_label("Text").expect("the text field").center()),
            ("Slider", spin(&fixture, "Slider").center()),
        ];
        for (name, at) in targets {
            for in_edit in [false, true] {
                for modifiers in [Modifiers::NONE, Modifiers::SHIFT] {
                    let case = format!("{policy:?}, {name}, in edit: {in_edit}, {modifiers:?}");
                    let first = fixture.by_label("First").expect("the first field");
                    fixture.click(&first).advance(1.0).settle();
                    // Where the Tab goes when the release is a frame of its own.
                    fixture.click_at(at).key(Key::Tab, modifiers).settle();
                    let expected = fixture.focused();
                    assert!(expected.is_some() && focused_name(&fixture).is_some(), "{case}: Tab finds a stop");
                    fixture.click(&first).advance(1.0).settle();
                    if in_edit {
                        fixture.click_at(at).advance(1.0).settle();
                        assert_eq!(focused_name(&fixture).as_deref(), Some(name), "{case}: the click enters the field");
                    }
                    let tab = |pressed| Event::Key { key: Key::Tab, physical_key: None, pressed, repeat: false, modifiers };
                    fixture.hold(modifiers);
                    fixture.frame(vec![moved(at), press(at)]);
                    fixture.frame(vec![release(at), tab(true)]).frame(vec![tab(false)]);
                    fixture.hold(Modifiers::NONE).settle();
                    assert_eq!(fixture.focused(), expected, "{case}: the focus stays where Tab put it");
                    fixture.advance(1.0).settle();
                }
            }
        }
    }
}

/// A click held over several frames selects the whole text of a `select_on_focus` field on its release, so typing
/// replaces it.
#[trial]
fn a_slow_click_selects_a_select_on_focus_fields_value() {
    for policy in POLICIES {
        let value = Rc::new(Cell::new(Some(12345.0)));
        let held = Rc::clone(&value);
        let mut fixture = Fixture::new(move |ui| {
            let mut now = held.get();
            NumberField::new("Amount", Bind::bound(&mut now)).select_on_focus().show(ui);
            held.set(now);
        });
        fixture.root_value(policy).settle();
        let at = fixture.by_label("Amount").expect("the field").center();
        fixture.frame(vec![moved(at), press(at)]).idle(3).frame(vec![release(at)]).settle();
        fixture.type_text("7").key(Key::Enter, Modifiers::NONE).settle();
        assert_eq!(value.get(), Some(7.0), "{policy:?}: typing replaces the whole value");
    }
}

/// Where a body drag selects text, the pointer over a field not in edit is the text cursor; where it scrubs, the scrub's.
#[trial]
fn the_cursor_over_a_number_field_says_what_a_drag_does() {
    for policy in POLICIES {
        let mut fixture = Fixture::new(|ui| {
            NumberField::new("Width", Bind::bound(&mut Some(5.0))).show(ui);
        });
        fixture.root_value(policy).settle();
        let at = fixture.by_label("Width").expect("the field").center();
        fixture.frame(vec![moved(at)]).settle();
        let expected = if policy == ScrubDrags::FieldAndLabel { CursorIcon::ResizeHorizontal } else { CursorIcon::Text };
        assert_eq!(fixture.cursor_icon(), expected, "{policy:?}");
    }
}

/// Text typed in the frame of a click's release replaces the whole value the click selected.
#[trial]
fn typing_in_the_frame_of_a_clicks_release_replaces_the_value() {
    for policy in POLICIES {
        for select_on_focus in [false, true] {
            let value = Rc::new(Cell::new(Some(12345.0)));
            let held = Rc::clone(&value);
            let mut fixture = Fixture::new(move |ui| {
                let mut now = held.get();
                let field = NumberField::new("Amount", Bind::bound(&mut now));
                if select_on_focus { field.select_on_focus() } else { field }.show(ui);
                held.set(now);
            });
            fixture.root_value(policy).settle();
            let at = fixture.by_label("Amount").expect("the field").center();
            fixture.frame(vec![moved(at), press(at)]).idle(2);
            fixture.frame(vec![release(at), Event::Text("7".to_owned())]).settle();
            fixture.key(Key::Enter, Modifiers::NONE).settle();
            assert_eq!(value.get(), Some(7.0), "{policy:?}, select on focus: {select_on_focus}");
        }
    }
}

/// Text that arrives in one frame with a selecting drag's last move and its release replaces the characters the whole drag
/// passed, whether typed or pasted, and the caret stays after it.
#[trial]
fn text_in_the_frame_a_selecting_drag_ends_replaces_the_whole_drag() {
    let typed: fn(&str) -> Event = |text| Event::Text(text.to_owned());
    let pasted: fn(&str) -> Event = |text| Event::Paste(text.to_owned());
    for policy in [ScrubDrags::LabelOnly, ScrubDrags::Off] {
        for (way, insert) in [("typed", typed), ("pasted", pasted)] {
            for select_on_focus in [false, true] {
                // The digit the press goes down before, the one an earlier frame drags to, and the one the drag ends at.
                for (from, through, to) in [(1, Some(2), 4), (4, Some(3), 1), (1, None, 4), (4, None, 1)] {
                    let case = format!("{policy:?}, {way}, select on focus: {select_on_focus}, {from} through {through:?} to {to}");
                    let value = Rc::new(Cell::new(Some(123456.0)));
                    let held = Rc::clone(&value);
                    let mut fixture = Fixture::new(move |ui| {
                        let mut now = held.get();
                        let field = NumberField::new("Amount", Bind::bound(&mut now));
                        if select_on_focus { field.select_on_focus() } else { field }.show(ui);
                        held.set(now);
                    });
                    fixture.root_value(policy).settle();
                    let run = fixture.texts().iter().find(|run| run.text == "123456").expect("the painted number").rect;
                    let before = |digit: u8| run.left_center() + Vec2::new(run.width() / 6.0 * f32::from(digit), 0.0);
                    fixture.frame(vec![moved(before(from)), press(before(from))]);
                    if let Some(through) = through {
                        fixture.frame(vec![moved(before(through))]);
                    }
                    fixture.frame(vec![moved(before(to)), release(before(to)), insert("7")]).settle();
                    fixture.type_text("8").key(Key::Enter, Modifiers::NONE).settle();
                    assert_eq!(value.get(), Some(17856.0), "{case}");
                }
            }
        }
    }
}

/// Typing while a selecting drag is held still replaces its range once: what is typed next goes in after it, and a
/// further move selects again.
#[trial]
fn typing_under_a_held_selecting_drag_continues_after_the_typed_text() {
    for policy in [ScrubDrags::LabelOnly, ScrubDrags::Off] {
        for moves_on in [false, true] {
            let value = Rc::new(Cell::new(Some(123456.0)));
            let held = Rc::clone(&value);
            let mut fixture = Fixture::new(move |ui| {
                let mut now = held.get();
                NumberField::new("Amount", Bind::bound(&mut now)).show(ui);
                held.set(now);
            });
            fixture.root_value(policy).settle();
            let run = fixture.texts().iter().find(|run| run.text == "123456").expect("the painted number").rect;
            let before = |digit: f32| run.left_center() + Vec2::new(run.width() / 6.0 * digit, 0.0);
            fixture.frame(vec![moved(before(1.0)), press(before(1.0))]).frame(vec![moved(before(4.0))]);
            fixture.type_text("7").type_text("8");
            let end = if moves_on { before(0.0) } else { before(4.0) };
            if moves_on {
                fixture.frame(vec![moved(end)]);
            }
            fixture.frame(vec![release(end)]).settle();
            fixture.type_text("9").key(Key::Enter, Modifiers::NONE).settle();
            let expected = if moves_on { 97856.0 } else { 178956.0 };
            assert_eq!(value.get(), Some(expected), "{policy:?}, moves on: {moves_on}");
        }
    }
}

/// A number wider than its field stays where it is under a press that can select, so the drag selects the characters the
/// pointer passed; a click still selects the whole number.
#[trial]
fn a_selecting_drag_in_a_clipped_number_selects_the_characters_it_passed() {
    const DIGITS: &str = "123456789012345";
    for (policy, select_on_focus) in [(ScrubDrags::LabelOnly, false), (ScrubDrags::LabelOnly, true), (ScrubDrags::Off, false)] {
        for drags in [true, false] {
            let case = format!("{policy:?}, select on focus: {select_on_focus}, drags: {drags}");
            let value = Rc::new(Cell::new(DIGITS.parse::<f64>().ok()));
            let held = Rc::clone(&value);
            let mut fixture = Fixture::new(move |ui| {
                let mut now = held.get();
                let field = NumberField::new("Amount", Bind::bound(&mut now));
                if select_on_focus { field.select_on_focus() } else { field }.show(ui);
                held.set(now);
            });
            fixture.root_value(policy).settle();
            let field = fixture.by_label("Amount").expect("the field").rect;
            let run = fixture.texts().iter().find(|run| run.text == DIGITS).expect("the painted number").rect;
            assert!(run.width() > field.width(), "{case}: the number is wider than its field");
            let before = |digit: f32| run.left_center() + Vec2::new(run.width() / DIGITS.len() as f32 * digit, 0.0);
            let (from, to) = (before(2.0), if drags { before(5.0) } else { before(2.0) });
            fixture.frame(vec![moved(from), press(from)]).idle(3);
            fixture.frame(vec![moved(to)]).idle(1).frame(vec![release(to)]).settle();
            fixture.type_text("0").key(Key::Enter, Modifiers::NONE).settle();
            let expected = if drags { format!("{}0{}", &DIGITS[..2], &DIGITS[5..]) } else { "0".to_owned() };
            assert_eq!(value.get(), expected.parse::<f64>().ok(), "{case}");
        }
    }
}

/// A selecting drag past the field's right edge reaches the digits that do not show.
#[trial]
fn a_selecting_drag_past_the_edge_selects_the_hidden_digits() {
    for policy in [ScrubDrags::LabelOnly, ScrubDrags::Off] {
        let value = Rc::new(Cell::new(Some(123456789012345.0)));
        let held = Rc::clone(&value);
        let mut fixture = Fixture::new(move |ui| {
            let mut now = held.get();
            NumberField::new("Amount", Bind::bound(&mut now)).show(ui);
            held.set(now);
        });
        fixture.root_value(policy).settle();
        let field = fixture.by_label("Amount").expect("the field").rect;
        let run = fixture.texts().iter().find(|run| run.text == "123456789012345").expect("the painted number").rect;
        assert!(run.right() > field.right(), "{policy:?}: the number is wider than its field");
        let from = run.left_center() + Vec2::new(run.width() / 15.0 * 2.0, 0.0);
        let to = run.right_center() + Vec2::new(10.0, field.height() * 2.0);
        fixture.frame(vec![moved(from), press(from)]).idle(1);
        fixture.frame(vec![moved(to)]).frame(vec![release(to)]).settle();
        fixture.type_text("0").key(Key::Enter, Modifiers::NONE).settle();
        assert_eq!(value.get(), Some(120.0), "{policy:?}: typing replaces the digits from the press to the end");
    }
}

/// A selecting drag follows the pointer back over its start and keeps its range on the release, which enters no click:
/// a `select_on_focus` field keeps the dragged characters too.
#[trial]
fn a_selecting_drag_keeps_its_range_on_release() {
    for select_on_focus in [false, true] {
        let value = Rc::new(RefCell::new(Some(12345.0)));
        let held = Rc::clone(&value);
        let mut fixture = Fixture::new(move |ui| {
            let mut now = held.borrow_mut();
            let field = NumberField::new("Amount", Bind::bound(&mut *now));
            if select_on_focus { field.select_on_focus() } else { field }.show(ui);
        });
        fixture.root_value(ScrubDrags::LabelOnly).settle();
        let run = fixture.texts().iter().find(|run| run.text == "12345").expect("the painted number").rect;
        let middle = run.center();
        let across = Vec2::new(run.width(), 0.0);
        let end = middle + across;
        fixture.frame(vec![moved(middle), press(middle)]);
        fixture.frame(vec![moved(end)]).frame(Vec::new());
        fixture.frame(vec![moved(middle - across)]);
        // The move and the release arrive in one frame.
        fixture.frame(vec![moved(end), release(end)]).settle();
        fixture.type_text("9").key(Key::Enter, Modifiers::NONE).settle();
        let kept = value.borrow().expect("a number").to_string();
        assert!(
            kept.ends_with('9') && kept.len() > 1 && "12345".starts_with(&kept[..kept.len() - 1]),
            "typing replaces the characters from the press to the end (select on focus: {select_on_focus}): {kept}"
        );
    }
}
