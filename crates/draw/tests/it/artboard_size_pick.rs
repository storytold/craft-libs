//! The Size presets of the Artboard bar and the Properties section over an app that resizes on every event, previews
//! included: a cancelled pick gives the old size back, but never over a size or a board the app changed meanwhile, and
//! every event tells the size before it.

use craft_behavior::kurbo::{Rect, Size};
use craft_behavior::{CancelReason, EditEvent, GESTURE_GAP, Mixed};
use craft_draw::ui::{ArtboardBar, ArtboardBarTarget, ArtboardItem, ArtboardPreset, ArtboardProperties};
use craft_ui::bars::{Bar, BarKind};
use craft_ui::contract::{Role, ShowContainer as _};
use craft_ui::runtime::env::{WheelScope, with_env};
use craft_ui::testing::pointer::{moved, wheel_lines};
use craft_ui::testing::{Fixture, trial};
use egui::{Event, Key, Modifiers, vec2};
use std::cell::RefCell;
use std::rc::Rc;

const PHONE: Size = Size::new(300.0, 500.0);
const SQUARE: Size = Size::new(100.0, 100.0);
/// A preset the app stores as `A4_STORED`, in whole pixels.
const A4: Size = Size::new(595.276, 841.89);
const A4_STORED: Size = Size::new(595.0, 842.0);
/// A size no preset has: Size shows Custom.
const ODD: Size = Size::new(70.0, 90.0);

fn presets() -> [ArtboardPreset; 4] {
    [("Phone", PHONE), ("Square", SQUARE), ("Phone Pro", PHONE), ("A4", A4)].map(|(name, size)| ArtboardPreset::new(name, size))
}

#[derive(Clone, Copy, Debug)]
enum Widget {
    Bar,
    Section,
}

/// The app: it gives the shown board every size the widget reports, in whole pixels, and keeps the events.
struct App {
    board: &'static str,
    /// The key it gives the board, for boards that share a name.
    key: Option<u32>,
    size: Size,
    events: Vec<EditEvent<Size>>,
}

/// `widget` over a board of `size` whose corner is not at the origin.
fn shown(widget: Widget, size: Size) -> (Fixture, Rc<RefCell<App>>) {
    let app = Rc::new(RefCell::new(App { board: "Board", key: None, size, events: Vec::new() }));
    let held = Rc::clone(&app);
    let presets = presets();
    let mut fixture = Fixture::new(move |ui| {
        let mut app = held.borrow_mut();
        let mut events = Vec::new();
        let corner = (1000.1, 60.0);
        let board = ArtboardItem::new(app.board, Rect::from_origin_size(corner, app.size));
        // A free wheel scope, so a notch over the closed Size field steps it.
        with_env(
            ui,
            |set| set.wheel = Some(WheelScope::Free),
            |ui| match widget {
                Widget::Bar => {
                    Bar::new("Options", BarKind::Options).show(ui, |ui, _| {
                        let bar = ArtboardBar::new(ArtboardBarTarget::Board(&board), &presets);
                        let bar = if let Some(key) = app.key { bar.edit_target(key) } else { bar };
                        events.extend(bar.show(ui).size);
                    });
                }
                Widget::Section => {
                    let section = ArtboardProperties::new(&board, &presets);
                    let section = if let Some(key) = app.key { section.edit_target(key) } else { section };
                    let rects = section.show(ui).rect;
                    events.extend(rects.map(|rect| {
                        assert_eq!(rect.origin(), corner.into(), "a preset leaves the corner where it is");
                        rect.size()
                    }));
                }
            },
        );
        for event in events {
            if let Some(size) = event.landed() {
                app.size = size.round();
            }
            app.events.push(event.map(Size::round));
        }
    });
    fixture.room(vec2(1600.0, 700.0)).settle();
    (fixture, app)
}

/// Opens Size and presses `key`, which previews another row.
fn preview(fixture: &mut Fixture, key: Key) {
    let size = fixture.by_role(Role::COMBO_BOX).first().expect("the Size select").rect.center();
    fixture.click_at(size).settle();
    fixture.key(key, Modifiers::NONE).settle();
}

/// The one gesture of `events`: the size its `Begin` tells and its last event.
fn gesture(events: &[EditEvent<Size>]) -> (Size, EditEvent<Size>) {
    let Some(EditEvent::Begin { before: Mixed::Same(before), .. }) = events.first() else { panic!("a gesture begins: {events:?}") };
    assert_eq!(events.iter().filter(|event| matches!(event, EditEvent::Begin { .. })).count(), 1, "one gesture: {events:?}");
    (*before, events.last().expect("an event").clone())
}

const WIDGETS: [Widget; 2] = [Widget::Bar, Widget::Section];

#[trial]
fn escape_on_a_previewed_preset_gives_the_old_size_back() {
    for widget in WIDGETS {
        for (start, key, previewed) in [(ODD, Key::ArrowDown, PHONE), (PHONE, Key::ArrowDown, SQUARE), (SQUARE, Key::ArrowUp, PHONE)] {
            let (mut fixture, app) = shown(widget, start);
            preview(&mut fixture, key);
            assert_eq!(app.borrow().size, previewed, "{widget:?} from {start:?}: the app shows the preview");
            fixture.key(Key::Escape, Modifiers::NONE).settle();
            let app = app.borrow();
            assert_eq!(app.size, start, "{widget:?} from {start:?}");
            let (before, last) = gesture(&app.events);
            assert_eq!(before, start);
            assert!(matches!(last, EditEvent::Cancel { reason: CancelReason::Escape, .. }), "{last:?}");
        }
    }
}

#[trial]
fn a_committed_preset_tells_the_size_the_pick_began_with() {
    for widget in WIDGETS {
        // Enter on the second row the keys reached.
        let (mut fixture, app) = shown(widget, ODD);
        preview(&mut fixture, Key::ArrowDown);
        fixture.key(Key::ArrowDown, Modifiers::NONE).key(Key::Enter, Modifiers::NONE).settle();
        let (before, last) = gesture(&app.borrow().events);
        assert_eq!((app.borrow().size, before), (SQUARE, ODD), "{widget:?}");
        assert!(matches!(last, EditEvent::Commit { before: Mixed::Same(ODD), after: SQUARE, .. }), "{widget:?}: {last:?}");

        // A click on a row is one step.
        let (mut fixture, app) = shown(widget, ODD);
        let size = fixture.by_role(Role::COMBO_BOX).first().expect("the Size select").rect.center();
        fixture.click_at(size).settle();
        let row = fixture.by_label("Square").expect("the open list's row");
        fixture.click(&row).settle();
        let events = &app.borrow().events;
        assert!(matches!(events[..], [EditEvent::Set { before: Mixed::Same(ODD), after: SQUARE, .. }]), "{widget:?}: {events:?}");
    }
}

#[trial]
fn a_wheel_run_over_the_closed_field_tells_the_size_it_began_with() {
    for widget in WIDGETS {
        let (mut fixture, app) = shown(widget, PHONE);
        let face = fixture.by_role(Role::COMBO_BOX).first().expect("the Size select").rect.center();
        fixture.frame(vec![moved(face)]).frame(vec![wheel_lines(-1.0)]);
        fixture.advance(GESTURE_GAP * 2.0).idle(3);
        let app = app.borrow();
        let (before, last) = gesture(&app.events);
        assert_eq!((app.size, before), (SQUARE, PHONE), "{widget:?}");
        assert!(matches!(last, EditEvent::Commit { before: Mixed::Same(PHONE), after: SQUARE, .. }), "{widget:?}: {last:?}");
    }
}

/// Custom has no size of its own: a pick that ends on it gives the old size back.
#[trial]
fn a_pick_that_ends_on_custom_leaves_the_old_size() {
    for widget in WIDGETS {
        for (start, there, back) in [(ODD, Key::ArrowDown, Key::ArrowUp), (SQUARE, Key::ArrowUp, Key::ArrowUp)] {
            let (mut fixture, app) = shown(widget, start);
            preview(&mut fixture, there);
            assert_eq!(app.borrow().size, PHONE);
            fixture.key(back, Modifiers::NONE).settle();
            fixture.key(Key::Enter, Modifiers::NONE).settle();
            let app = app.borrow();
            let (_, last) = gesture(&app.events);
            assert_eq!(app.size, start, "{widget:?}");
            assert!(matches!(last, EditEvent::Cancel { reason: CancelReason::Unchanged, .. }), "{widget:?} from {start:?}: {last:?}");
        }
    }
}

/// The app resizes the board while a pick previews, as an undo does: the pick ends and the app's size stays.
#[trial]
fn a_size_the_app_sets_during_a_preview_stays() {
    for widget in WIDGETS {
        // Phone over another preset; Phone, then Custom, over a size without a preset; Custom over a preset.
        for (start, keys) in [
            (PHONE, &[Key::ArrowDown][..]),
            (ODD, &[Key::ArrowDown]),
            (ODD, &[Key::ArrowDown, Key::ArrowUp]),
            (SQUARE, &[Key::ArrowUp, Key::ArrowUp]),
        ] {
            for set in [Size::new(71.0, 91.0), SQUARE] {
                let (mut fixture, app) = shown(widget, start);
                preview(&mut fixture, keys[0]);
                for &key in &keys[1..] {
                    fixture.key(key, Modifiers::NONE).settle();
                }
                if app.borrow().size == set {
                    continue;
                }
                app.borrow_mut().size = set;
                fixture.settle();
                fixture.key(Key::Escape, Modifiers::NONE).settle();
                assert_eq!(app.borrow().size, set, "{widget:?} from {start:?}, {keys:?}: {:?}", app.borrow().events);
            }
        }
    }
}

/// The same after a second preset of the size the app already shows, when the app goes back to the size before the pick.
#[trial]
fn an_undo_after_a_second_preset_of_the_same_size_stays() {
    for widget in WIDGETS {
        for end in [Key::Enter, Key::Escape] {
            let (mut fixture, app) = shown(widget, ODD);
            preview(&mut fixture, Key::ArrowDown);
            // From Phone to Phone Pro, over Square in one frame.
            fixture.frame([tap(Key::ArrowDown), tap(Key::ArrowDown)].concat()).settle();
            let previews = app.borrow().events.iter().filter(|event| matches!(event, EditEvent::Update { .. })).count();
            assert_eq!((app.borrow().size, previews), (PHONE, 2), "{widget:?}: {:?}", app.borrow().events);
            app.borrow_mut().size = ODD;
            fixture.settle();
            fixture.key(end, Modifiers::NONE).settle();
            assert_eq!(app.borrow().size, ODD, "{widget:?}, {end:?}: {:?}", app.borrow().events);
        }
    }
}

/// Two boards of one name, told apart by the app's key: a pick and a typed width stay with the board they began on.
#[trial]
fn edits_begun_on_one_board_do_not_reach_the_next_of_the_same_name() {
    for widget in WIDGETS {
        let (mut fixture, app) = shown(widget, ODD);
        app.borrow_mut().key = Some(1);
        fixture.settle();
        preview(&mut fixture, Key::ArrowDown);
        assert_eq!(app.borrow().size, PHONE);
        // The next board already has the previewed size.
        app.borrow_mut().key = Some(2);
        fixture.settle();
        fixture.key(Key::Escape, Modifiers::NONE).settle();
        assert_eq!(app.borrow().size, PHONE, "{widget:?}: {:?}", app.borrow().events);

        // And the size the typed width gave the board before it.
        let width = fixture.by_role(Role::SPIN_BUTTON).first().expect("the W field").rect.center();
        fixture.click_at(width).settle();
        fixture.key(Key::A, Modifiers::COMMAND).type_text("42").settle();
        let typed = Size::new(42.0, PHONE.height);
        assert_eq!(app.borrow().size, typed, "{widget:?}");
        app.borrow_mut().key = Some(3);
        fixture.settle();
        fixture.key(Key::Escape, Modifiers::NONE).settle();
        assert_eq!(app.borrow().size, typed, "{widget:?}: a typed width: {:?}", app.borrow().events);
    }
}

/// Two presets of one size: the app shows the size, and the list keeps the row the keys reached.
#[trial]
fn escape_after_a_second_preset_of_the_same_size_gives_the_old_size_back() {
    for widget in WIDGETS {
        let (mut fixture, app) = shown(widget, ODD);
        preview(&mut fixture, Key::ArrowDown);
        fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
        fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
        assert_eq!(app.borrow().size, PHONE, "{widget:?}: Phone Pro previews");
        fixture.key(Key::Escape, Modifiers::NONE).settle();
        let app = app.borrow();
        assert_eq!(app.size, ODD, "{widget:?}");
        assert_eq!(gesture(&app.events).0, ODD, "{widget:?}");
    }
}

/// The app selects another board during a preview, also one of the previewed size: the new board keeps its size.
#[trial]
fn a_pick_begun_on_one_board_does_not_resize_the_next() {
    for widget in WIDGETS {
        for size in [SQUARE, PHONE] {
            let (mut fixture, app) = shown(widget, ODD);
            preview(&mut fixture, Key::ArrowDown);
            (app.borrow_mut().board, app.borrow_mut().size) = ("Other board", size);
            fixture.settle();
            fixture.key(Key::Escape, Modifiers::NONE).settle();
            assert_eq!(app.borrow().size, size, "{widget:?}: {:?}", app.borrow().events);
        }
    }
}

/// The app rounds the previewed preset: that is still the preview, and a size of its own after it still ends the pick.
#[trial]
fn a_preview_the_app_rounds_keeps_the_pick() {
    for widget in WIDGETS {
        // From Custom, and from Square.
        let previewing = |start: Size| {
            let (mut fixture, app) = shown(widget, start);
            preview(&mut fixture, Key::ArrowDown);
            for _ in 0..if start == ODD { 3 } else { 1 } {
                fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
            }
            assert_eq!(app.borrow().size, A4_STORED, "{widget:?} from {start:?}: A4 previews");
            (fixture, app)
        };

        for start in [ODD, SQUARE] {
            let (mut fixture, app) = previewing(start);
            fixture.key(Key::Escape, Modifiers::NONE).settle();
            assert_eq!((app.borrow().size, gesture(&app.borrow().events).0), (start, start), "{widget:?}");

            let (mut fixture, app) = previewing(start);
            fixture.key(Key::Enter, Modifiers::NONE).settle();
            let (before, last) = gesture(&app.borrow().events);
            assert_eq!((app.borrow().size, before), (A4_STORED, start), "{widget:?}");
            assert!(matches!(last, EditEvent::Commit { after: A4_STORED, .. }), "{widget:?} from {start:?}: {last:?}");
        }

        // Also a size the app could have rounded A4 to.
        for set in [Size::new(594.0, 842.0), Size::new(596.0, 842.0), Size::new(595.5, 842.0), A4] {
            let (mut fixture, app) = previewing(ODD);
            app.borrow_mut().size = set;
            fixture.settle();
            fixture.key(Key::Escape, Modifiers::NONE).settle();
            assert_eq!(app.borrow().size, set, "{widget:?}: {:?}", app.borrow().events);
        }
    }
}

/// Gives the closed Size field the keyboard focus.
fn focus_size(fixture: &mut Fixture, widget: Widget) {
    // The section's header is the first Tab stop, before its Size field.
    for _ in 0..if matches!(widget, Widget::Section) { 2 } else { 1 } {
        fixture.key(Key::Tab, Modifiers::NONE).settle();
    }
}

/// `key` pressed and released, for several keys in one frame.
fn tap(key: Key) -> [Event; 2] {
    [true, false].map(|pressed| Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE })
}

/// Escape gives the old size back, so the arrow key after it steps from that size and not from the preview.
#[trial]
fn a_step_in_the_frame_of_an_escape_tells_the_size_escape_gave_back() {
    for widget in WIDGETS {
        let (mut fixture, app) = shown(widget, ODD);
        focus_size(&mut fixture, widget);
        let face = fixture.by_role(Role::COMBO_BOX).first().expect("the Size select").rect.center();
        fixture.frame(vec![moved(face)]).frame(vec![wheel_lines(-1.0)]).idle(1);
        assert_eq!(app.borrow().size, PHONE, "{widget:?}: the wheel previews");
        fixture.frame([tap(Key::Escape), tap(Key::ArrowDown)].concat()).settle();
        let app = app.borrow();
        assert_eq!(app.size, PHONE, "{widget:?}");
        let [.., cancel, step] = &app.events[..] else { panic!("{widget:?}: a cancel and a step: {:?}", app.events) };
        assert!(matches!(cancel, EditEvent::Cancel { before: Some(Mixed::Same(ODD)), .. }), "{widget:?}: {cancel:?}");
        assert!(matches!(step, EditEvent::Set { before: Mixed::Same(ODD), after: PHONE, .. }), "{widget:?}: {step:?}");
    }
}

#[trial]
fn two_steps_in_one_frame_each_tell_the_size_before_them() {
    for widget in WIDGETS {
        let (mut fixture, app) = shown(widget, ODD);
        focus_size(&mut fixture, widget);
        fixture.frame([tap(Key::ArrowDown), tap(Key::ArrowDown)].concat()).settle();
        let events = &app.borrow().events;
        let steps = [(ODD, PHONE), (PHONE, SQUARE)];
        let told = events.iter().map(|event| match event {
            EditEvent::Set { before: Mixed::Same(before), after, .. } => (*before, *after),
            _ => panic!("{widget:?}: a step is one edit: {event:?}"),
        });
        assert_eq!(told.collect::<Vec<_>>(), steps, "{widget:?}");
    }
}
