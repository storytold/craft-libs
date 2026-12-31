//! Escape in an idle text part that leaves on Escape, while the component's wheel run is in progress: the run ends as
//! `Component::ESCAPE` says, and the component still gets the share that ends a blocked wheel gesture.

use craft_behavior::{CancelReason, EditEvent, GESTURE_GAP, PartKey, PlainText, Sense, WheelPhase};
use craft_ui::contract::{
    Bind, BindMut, Common, Component, Cx, Edit as _, EditResponse, EscapeEdit, Input, MeasureCx, PartsCx, Pointer as _, Props as _, Role, Show as _,
};
use craft_ui::primitives::{TextKey, TextOptions};
use craft_ui::runtime::env::RootEnv;
use craft_ui::style::StyleCx;
use craft_ui::testing::pointer::{moved, wheel_lines};
use craft_ui::testing::{Fixture, trial};
use craft_ui_test_kit::contract::PlainStyle;
use egui::{Key, Modifiers, Pos2, Rect, Vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const SIZE: Vec2 = Vec2::new(240.0, 40.0);

/// A text field each wheel notch adds an `x` to; `phases` collects the phases of the shares it took. Escape commits a
/// running gesture with `COMMITS`, else cancels it.
#[derive(Component)]
#[component(unregistered)]
struct Notched<'a, const COMMITS: bool> {
    #[common]
    common: Common,
    value: Bind<'a, String>,
    phases: &'a RefCell<Vec<WheelPhase>>,
    at: &'a Cell<Pos2>,
    /// Whether a pass had a press's gesture (`Cx::in_press_gesture`).
    pressing: &'a Cell<bool>,
}

impl<const COMMITS: bool> Component for Notched<'_, COMMITS> {
    const ROLE: Role = Role::TEXT_INPUT;
    const INPUT: Input = Input::Text;
    const ESCAPE: EscapeEdit = if COMMITS { EscapeEdit::Commit } else { EscapeEdit::Cancel };
    const OVERLAYS: bool = false;
    type Style = PlainStyle;
    type Output = EditResponse<String>;

    fn style(_: &StyleCx<'_>, _: NotchedStyleKey<COMMITS>) -> PlainStyle {
        PlainStyle::default()
    }

    fn sense(&self) -> Sense {
        Sense::CLICK | Sense::FOCUS | Sense::TAKE_FOCUS | Sense::WHEEL_Y
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        SIZE
    }

    fn parts(&mut self, _: Rect, cx: &mut PartsCx<'_, Self>) {
        let (shown, rect) = (cx.value().cloned().unwrap_or_default(), cx.content_rect);
        cx.text(TextKey::<String>::new(PartKey::new("text")), rect, &PlainText, &shown, &TextOptions::default());
    }

    fn bind(&mut self) -> Option<BindMut<'_, String>> {
        Some(self.value.reborrow())
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        self.at.set(cx.rect.center());
        if let Some(wheel) = cx.take_wheel() {
            self.phases.borrow_mut().push(wheel.phase);
            let next = (wheel.lines != Vec2::ZERO).then(|| format!("{}x", cx.value().cloned().unwrap_or_default()));
            cx.wheel_run(wheel.phase, next);
        }
        self.pressing.set(self.pressing.get() || cx.in_press_gesture());
    }

    fn finish(self, cx: Cx<'_, Self>) -> EditResponse<String> {
        cx.edit_response()
    }
}

/// A wheel run is no press's gesture, also in the pass that ends it: by the end of the wheel gesture, by an Escape and by
/// a host that changed the value.
#[trial]
fn a_wheel_run_that_ends_in_a_pass_is_no_press_gesture() {
    #[derive(Debug)]
    enum End {
        Wheel,
        Escape,
        Host,
    }
    for end in [End::Wheel, End::Escape, End::Host] {
        let value = Rc::new(RefCell::new(String::from("a")));
        let events = Rc::new(RefCell::new(Vec::new()));
        let (at, pressing) = (Rc::new(Cell::new(Pos2::ZERO)), Rc::new(Cell::new(false)));
        let (shown, reported, place, pressed) = (value.clone(), events.clone(), at.clone(), pressing.clone());
        let phases = RefCell::new(Vec::new());
        let mut fixture = Fixture::new(move |ui| {
            let mut held = shown.borrow_mut();
            let field = Notched::<false> { common: Common::new(), value: Bind::bound(&mut *held), phases: &phases, at: &place, pressing: &pressed };
            reported.borrow_mut().extend(field.id_salt("notched").show(ui).events);
        });
        let mut root = RootEnv::new();
        root.escape_leaves_fields = true;
        fixture.root(root).settle();
        fixture.key(Key::Tab, Modifiers::NONE).settle();
        fixture.frame(vec![moved(at.get())]);
        fixture.frame(vec![wheel_lines(1.0)]);
        assert_eq!(*value.borrow(), "ax", "premise: the focused field takes the notch");
        events.borrow_mut().clear();
        match end {
            End::Wheel => {
                fixture.advance(GESTURE_GAP * 2.0).idle(3);
            }
            End::Escape => {
                fixture.key(Key::Escape, Modifiers::NONE);
            }
            End::Host => {
                *value.borrow_mut() = String::from("b");
                fixture.idle(1);
            }
        }
        let ended = events.borrow().clone();
        let [event] = &ended[..] else { panic!("{end:?} ends the run once: {ended:?}") };
        let expected = match end {
            End::Wheel => matches!(event, EditEvent::Commit { after, .. } if after == "ax"),
            End::Escape => matches!(event, EditEvent::Cancel { reason: CancelReason::Escape, .. }),
            End::Host => matches!(event, EditEvent::Cancel { reason: CancelReason::HostChanged, .. }),
        };
        assert!(expected, "{end:?}: {event:?}");
        assert!(!pressing.get(), "{end:?} ends a wheel run, not a press");
    }
}

/// The value right after a notch and an Escape, then after one more notch of the same gesture and its end, with the
/// phases of the shares taken from the Escape on and the edit events reported by the Escape pass.
fn notch_then_escape<const COMMITS: bool>() -> (String, String, Vec<WheelPhase>, Vec<EditEvent<String>>) {
    let value = Rc::new(RefCell::new(String::from("a")));
    let phases = Rc::new(RefCell::new(Vec::new()));
    let events = Rc::new(RefCell::new(Vec::new()));
    let at = Rc::new(Cell::new(Pos2::ZERO));
    let (shown, seen, reported, place) = (value.clone(), phases.clone(), events.clone(), at.clone());
    let mut fixture = Fixture::new(move |ui| {
        let mut held = shown.borrow_mut();
        let pressing = Cell::new(false);
        let field = Notched::<COMMITS> { common: Common::new(), value: Bind::bound(&mut *held), phases: &seen, at: &place, pressing: &pressing };
        reported.borrow_mut().extend(field.id_salt("notched").show(ui).events);
    });
    let mut root = RootEnv::new();
    root.escape_leaves_fields = true;
    fixture.root(root).settle();
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    fixture.frame(vec![moved(at.get())]);
    fixture.frame(vec![wheel_lines(1.0)]);
    assert_eq!(*value.borrow(), "ax", "premise: the focused field takes the notch");
    phases.borrow_mut().clear();
    events.borrow_mut().clear();
    fixture.key(Key::Escape, Modifiers::NONE);
    let escape_events = events.borrow().clone();
    let escaped = value.borrow().clone();
    fixture.frame(vec![wheel_lines(1.0)]);
    fixture.advance(GESTURE_GAP * 2.0).idle(3);
    let (ended, phases) = (value.borrow().clone(), phases.borrow().clone());
    (escaped, ended, phases, escape_events)
}

/// An Escape that comes in the pass a fresh wheel gesture opens, after the gap that ends the run's gesture, cancels the
/// run and blocks only the run's gesture: the fresh gesture's notch begins the next run.
#[trial]
fn an_escape_in_the_pass_a_new_wheel_gesture_opens_leaves_that_gesture_its_run() {
    let value = Rc::new(RefCell::new(String::from("a")));
    let phases = Rc::new(RefCell::new(Vec::new()));
    let events = Rc::new(RefCell::new(Vec::new()));
    let at = Rc::new(Cell::new(Pos2::ZERO));
    let (shown, seen, reported, place) = (value.clone(), phases.clone(), events.clone(), at.clone());
    let mut fixture = Fixture::new(move |ui| {
        let mut held = shown.borrow_mut();
        let pressing = Cell::new(false);
        let field = Notched::<false> { common: Common::new(), value: Bind::bound(&mut *held), phases: &seen, at: &place, pressing: &pressing };
        reported.borrow_mut().extend(field.id_salt("notched").show(ui).events);
    });
    let mut root = RootEnv::new();
    root.escape_leaves_fields = true;
    fixture.root(root).settle();
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    fixture.frame(vec![moved(at.get())]);
    fixture.frame(vec![wheel_lines(1.0)]);
    assert_eq!(*value.borrow(), "ax", "premise: the focused field takes the notch");
    phases.borrow_mut().clear();
    events.borrow_mut().clear();
    fixture.advance(GESTURE_GAP * 2.0);
    let escape = |pressed| egui::Event::Key { key: Key::Escape, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE };
    fixture.frame(vec![escape(true), wheel_lines(1.0)]);
    fixture.frame(vec![escape(false)]);
    fixture.advance(GESTURE_GAP * 2.0).idle(3);
    assert!(
        events.borrow().iter().any(|event| matches!(event, EditEvent::Cancel { reason: CancelReason::Escape, .. })),
        "Escape cancels the run: {:?}",
        events.borrow()
    );
    assert_eq!(*value.borrow(), "ax", "the fresh gesture's notch steps the value put back: {:?}", phases.borrow());
    assert!(
        events.borrow().iter().any(|event| matches!(event, EditEvent::Commit { after, .. } if after == "ax")),
        "the fresh gesture's end commits its run: {:?}",
        events.borrow()
    );
}

#[trial]
fn an_idle_parts_escape_ends_the_wheel_run_as_the_component_says() {
    let (escaped, ended, phases, events) = notch_then_escape::<false>();
    assert_eq!((escaped.as_str(), ended.as_str()), ("a", "a"), "a canceled run puts the value back and stays ended");
    assert_eq!(phases, [WheelPhase::End], "of the blocked gesture only its end reaches the component");
    assert!(
        events.iter().any(|event| matches!(event, EditEvent::Cancel { reason: CancelReason::Escape, .. })),
        "Escape reports the cancellation immediately"
    );
    assert!(!events.iter().any(|event| matches!(event, EditEvent::Commit { .. })), "Escape does not commit a canceled run");

    let (escaped, _, _, events) = notch_then_escape::<true>();
    assert_eq!(escaped, "ax", "a component that commits on Escape keeps the notch");
    assert!(
        events.iter().any(|event| matches!(event, EditEvent::Commit { after, .. } if after == "ax")),
        "Escape reports the commit before the later notch and the wheel gesture's end"
    );
}
