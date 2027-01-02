//! The stroke button's popover: it closes when the value changes from outside, and stays open for its own edits and a
//! change of width. Its number fields over two strokes: an empty field gives each stroke its own style back.

use craft_behavior::{EditEvent, Mixed};
use craft_draw::ui::stroke::{LineCap, LineStyle, StrokeButton, StrokeSections, StrokeStyle};
use craft_ui::contract::{Bind, Show as _};
use craft_ui::testing::focus::{AccessActionKind, access_request_on};
use craft_ui::testing::input::key_press;
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers, vec2};
use std::cell::RefCell;
use std::rc::Rc;

struct Host {
    style: StrokeStyle,
    open: bool,
}

/// The button of an open path, which takes caps, over the host's style and open flag, its popover open with `sections`.
fn opened(sections: StrokeSections) -> (Fixture, Rc<RefCell<Host>>) {
    let host = Rc::new(RefCell::new(Host { style: StrokeStyle::default(), open: false }));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| {
        let mut host = shown.borrow_mut();
        let Host { style, open } = &mut *host;
        let _ = StrokeButton::new("Stroke Options", Bind::bound(style), Bind::bound(open)).closed(false).sections(sections).show(ui);
    });
    fixture.settle();
    host.borrow_mut().open = true;
    fixture.idle(3);
    assert!(host.borrow().open, "the bound flag opens the popover");
    assert!(fixture.by_label("Dashed").is_some(), "the editor shows");
    (fixture, host)
}

#[trial]
fn popover_closes_on_a_change_from_outside_only() {
    let (mut fixture, host) = opened(StrokeSections::POPOVER);

    let dashed = fixture.by_label("Dashed").expect("the editor shows the presets");
    fixture.click(&dashed);
    fixture.idle(3);
    assert!(matches!(host.borrow().style.line_style(), LineStyle::Dashed), "the pick reaches the host");
    assert!(host.borrow().open, "the editor's own edit leaves the popover open");

    host.borrow_mut().style.width += 2.0;
    fixture.idle(3);
    assert!(host.borrow().open, "a width change from outside leaves it open");

    {
        let mut host = host.borrow_mut();
        host.style = host.style.with_line_style(LineStyle::Dotted);
    }
    fixture.idle(3);
    assert!(!host.borrow().open, "another line style from outside (Undo, another control) closes it");
}

/// Escape in a number field takes back the typed number alone: a cap that is picked in the same pass stays.
#[trial]
fn escape_in_a_number_field_keeps_what_another_control_set() {
    // With icons each cap is a button of its own. Without them the caps are in a closed list.
    let (mut fixture, host) = opened(StrokeSections::POPOVER | StrokeSections::ICONS);
    let miter = fixture.by_label("Miter limit").expect("the editor shows the miter limit");
    fixture.click(&miter).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text("7").settle();
    assert_eq!(host.borrow().style, StrokeStyle { miter_limit: 7.0, ..StrokeStyle::default() }, "the typed number applies");
    let square = fixture.by_label("Square").expect("the Square cap");
    // The click moves the focus to the cap. The focus returns in the same frame, so Escape still ends the typing.
    let pick = access_request_on(AccessActionKind::Click, &square);
    let focus = access_request_on(AccessActionKind::Focus, &miter);
    fixture.frame(vec![pick, focus, key_press(Key::Escape, Modifiers::NONE)]).settle();
    assert_eq!(host.borrow().style, StrokeStyle { cap: LineCap::Square, ..StrokeStyle::default() });
}

/// Two strokes under one button.
struct Pair {
    styles: [StrokeStyle; 2],
    /// The styles that the strokes had when the running edit began.
    starts: [StrokeStyle; 2],
    /// The styles that were set in one step.
    sets: Vec<StrokeStyle>,
    open: bool,
}

/// A button over two strokes, its popover open. The value is mixed while the strokes differ. The host writes each value
/// of an edit to both strokes, and gives each stroke its own style back when the edit is canceled.
fn opened_pair(styles: [StrokeStyle; 2]) -> (Fixture, Rc<RefCell<Pair>>) {
    let pair = Rc::new(RefCell::new(Pair { starts: styles.clone(), styles, sets: Vec::new(), open: false }));
    let shown = Rc::clone(&pair);
    let mut fixture = Fixture::new(move |ui| {
        let mut pair = shown.borrow_mut();
        let Pair { styles, starts, sets, open } = &mut *pair;
        let value = if styles[0] == styles[1] { Mixed::Same(styles[0].clone()) } else { Mixed::Mixed };
        let out = StrokeButton::new("Stroke Options", Bind::given(value), Bind::bound(open)).show(ui);
        for event in &out.events {
            if let EditEvent::Set { after, .. } = event {
                sets.push(after.clone());
            }
            match event {
                EditEvent::Begin { .. } => starts.clone_from(styles),
                EditEvent::Cancel { .. } => styles.clone_from(starts),
                event => {
                    if let Some(style) = event.value() {
                        styles.fill(style.clone());
                    }
                }
            }
        }
    });
    fixture.room(vec2(600.0, 900.0)).settle();
    pair.borrow_mut().open = true;
    fixture.idle(3);
    (fixture, pair)
}

/// Over strokes that differ, a line style that is set in the pass in which a number is canceled or deleted stays. It sets
/// the whole style of both strokes, without the number, in one step.
#[trial]
fn a_line_style_set_while_a_number_over_mixed_strokes_is_canceled_stays() {
    let style = |miter_limit: f32| StrokeStyle { miter_limit, ..StrokeStyle::default() };
    for end in [Key::Escape, Key::Backspace] {
        let (mut fixture, pair) = opened_pair([style(3.0), style(8.0)]);
        let miter = fixture.by_label("Miter limit").expect("the editor shows the miter limit");
        fixture.click(&miter);
        fixture.key(Key::A, Modifiers::COMMAND).type_text("7").settle();
        assert_eq!(pair.borrow().styles, [style(7.0), style(7.0)], "{end:?}: both strokes take the typed number");
        let preset = fixture.by_label("Dashed").expect("the editor shows the presets");
        fixture.frame(vec![access_request_on(AccessActionKind::Click, &preset), key_press(end, Modifiers::NONE)]).settle();
        let dashed = StrokeStyle::default().with_line_style(LineStyle::Dashed);
        assert_eq!(pair.borrow().styles, [dashed.clone(), dashed.clone()], "{end:?}");
        assert_eq!(pair.borrow().sets, [dashed], "{end:?}: the pick is one step");
    }
}

/// A number typed over two strokes goes to both. While the field is empty each stroke has its own style again, with a
/// mixed style too. Enter or Escape in the empty field changes neither stroke and leaves the popover open.
#[trial]
fn an_empty_number_field_gives_each_stroke_its_own_style_back() {
    let style = |miter_limit: f32| StrokeStyle { miter_limit, ..StrokeStyle::default() };
    for limits in [[3.0, 8.0], [3.0, 3.0]] {
        let starts = limits.map(style);
        for end in [Key::Enter, Key::Escape] {
            let (mut fixture, pair) = opened_pair(starts.clone());
            let miter = fixture.by_label("Miter limit").expect("the editor shows the miter limit");
            fixture.click(&miter);
            for round in 1..=2 {
                fixture.key(Key::A, Modifiers::COMMAND).type_text("7").settle();
                assert_eq!(pair.borrow().styles, [style(7.0), style(7.0)], "{limits:?}, round {round}: both strokes take the typed number");
                fixture.key(Key::A, Modifiers::COMMAND).key(Key::Backspace, Modifiers::NONE).settle();
                assert_eq!(pair.borrow().styles, starts, "{limits:?}, round {round}: each stroke has its own style while the field is empty");
            }
            fixture.key(end, Modifiers::NONE).settle();
            assert_eq!(pair.borrow().styles, starts, "{limits:?}: {end:?} in the empty field");
            assert!(pair.borrow().open, "{limits:?}: {end:?} leaves the popover open");
        }
    }
}
