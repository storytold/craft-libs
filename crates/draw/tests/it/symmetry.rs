//! Painting symmetry: the model's geometry, and the handles and tool of an open Transform Symmetry.

use craft_behavior::kurbo::{Point, Size};
use craft_draw::ui::symmetry::{Symmetry, SymmetryMode};
use craft_ui::testing::trial;

#[trial]
fn selected_path_menu_replaces_path_rows_without_radio_or_check_marks() {
    use craft_draw::ui::symmetry::{SymmetryChoice, SymmetryCommand, SymmetryMenu, SymmetryPathRow};
    use craft_ui::contract::Role;
    use craft_ui::testing::Fixture;
    use std::{cell::RefCell, rc::Rc};

    let picked = Rc::new(RefCell::new(None));
    let seen = Rc::clone(&picked);
    let mut fixture = Fixture::new(move |ui| {
        let current = SymmetryChoice::Mode(SymmetryMode::Vertical);
        let paths = [SymmetryPathRow::new("work", "Work Path"), SymmetryPathRow::new("Saved", "Saved")];
        if let Some(command) =
            SymmetryMenu::new("Symmetry", &current).paths(&paths).selection_marks(false).selected_path(true).can_transform(true).show(ui).command
        {
            *seen.borrow_mut() = Some(command);
        }
    });
    fixture.settle();
    let button = fixture.by_label("Set painting symmetry options").expect("the symmetry button");
    fixture.click(&button).settle();
    assert!(fixture.by_role(Role::MENU_ITEM_RADIO).is_empty());
    assert!(fixture.by_role(Role::MENU_ITEM_CHECK_BOX).is_empty());
    let rows = fixture.by_role(Role::MENU_ITEM);
    let names: Vec<_> = rows.iter().filter_map(|row| fixture.tree().name_of(row.node)).collect();
    assert!(!names.contains(&"Work Path") && !names.contains(&"Saved"), "targeted-path mode does not list individual paths");
    let selected = names.iter().position(|name| *name == "Selected Path").expect("one targeted-path row");
    let transform = names.iter().position(|name| *name == "Transform Symmetry").expect("transform follows it");
    assert!(selected > 0 && selected < transform);
    assert_eq!(names.iter().filter(|name| **name == "Selected Path").count(), 1);
    let selected = fixture.by_label("Selected Path").expect("the targeted-path command");
    fixture.click(&selected).settle();
    assert_eq!(*picked.borrow(), Some(SymmetryCommand::SelectedPath));
}

#[trial]
fn selected_path_requires_active_symmetry_target_and_permission_while_legacy_rows_keep_radio_roles() {
    use craft_draw::ui::symmetry::{SymmetryChoice, SymmetryMenu, SymmetryPathRow};
    use craft_ui::contract::Role;
    use craft_ui::testing::Fixture;
    use std::{cell::Cell, rc::Rc};

    for (current, target, can_set) in [
        (SymmetryChoice::Off, true, true),
        (SymmetryChoice::Mode(SymmetryMode::Vertical), false, true),
        (SymmetryChoice::Mode(SymmetryMode::Vertical), true, false),
    ] {
        let picked = Rc::new(Cell::new(false));
        let seen = Rc::clone(&picked);
        let mut fixture = Fixture::new(move |ui| {
            if SymmetryMenu::new("Symmetry", &current).selection_marks(false).selected_path(target).can_set(can_set).show(ui).command.is_some() {
                seen.set(true);
            }
        });
        fixture.settle();
        let button = fixture.by_label("Set painting symmetry options").expect("the symmetry button");
        fixture.click(&button).settle();
        let selected = fixture.by_label("Selected Path").expect("the unavailable targeted-path row remains discoverable");
        assert!(fixture.tree().is_disabled_key(selected.node));
        fixture.click(&selected).settle();
        assert!(!picked.get(), "a disabled targeted-path command does not fire");
    }

    let mut fixture = Fixture::new(|ui| {
        let current = SymmetryChoice::Off;
        let paths = [SymmetryPathRow::new("work", "Work Path")];
        SymmetryMenu::new("Symmetry", &current).paths(&paths).show(ui);
    });
    fixture.settle();
    let button = fixture.by_label("Set painting symmetry options").expect("the legacy symmetry button");
    fixture.click(&button).settle();
    assert!(!fixture.by_role(Role::MENU_ITEM_RADIO).is_empty(), "callers that omit the new options retain their value menu");
    let off = fixture.by_label("Symmetry Off").expect("the default off row remains discoverable");
    assert!(fixture.tree().is_disabled_key(off.node));
    assert!(fixture.by_label("Work Path").is_some());
    assert!(fixture.by_label("Selected Path").is_none());
}

#[trial]
fn last_used_follows_off_and_hide_ends_the_menu_named_show_while_hidden() {
    use craft_draw::ui::symmetry::{SymmetryChoice, SymmetryCommand, SymmetryMenu};
    use craft_ui::contract::Role;
    use craft_ui::testing::Fixture;
    use std::{cell::RefCell, rc::Rc};

    let open = |current: SymmetryChoice, last_used: bool, hidden: bool| {
        let picked = Rc::new(RefCell::new(Vec::new()));
        let seen = Rc::clone(&picked);
        let mut fixture = Fixture::new(move |ui| {
            let menu = SymmetryMenu::new("Symmetry", &current).selection_marks(false).last_used(last_used).selected_path(false);
            if let Some(command) = menu.can_transform(true).hidden(hidden).show(ui).command {
                seen.borrow_mut().push(command);
            }
        });
        fixture.settle();
        let button = fixture.by_label("Set painting symmetry options").expect("the symmetry button");
        fixture.click(&button).settle();
        (fixture, picked)
    };

    let (mut fixture, picked) = open(SymmetryChoice::Off, true, false);
    let rows = fixture.by_role(Role::MENU_ITEM);
    let names: Vec<_> = rows.iter().filter_map(|row| fixture.tree().name_of(row.node)).collect();
    let off = names.iter().position(|name| *name == "Symmetry Off").expect("Symmetry Off");
    let last = names.iter().position(|name| *name == "Last Used Symmetry").expect("Last Used Symmetry");
    let vertical = names.iter().position(|name| *name == "Vertical").expect("the types");
    let transform = names.iter().position(|name| *name == "Transform Symmetry").expect("Transform Symmetry");
    let hide = names.iter().position(|name| *name == "Hide Symmetry").expect("Hide Symmetry");
    assert!(off < last && last < vertical && transform < hide, "{names:?}");
    assert_eq!(hide, names.len() - 1, "Hide Symmetry is the last row");
    let hide = fixture.by_label("Hide Symmetry").expect("the hide row");
    assert!(fixture.tree().is_disabled_key(hide.node), "nothing to hide while symmetry is off");
    let last = fixture.by_label("Last Used Symmetry").expect("the last used row");
    fixture.click(&last).settle();
    assert_eq!(*picked.borrow(), [SymmetryCommand::LastUsed]);

    let (mut fixture, picked) = open(SymmetryChoice::Mode(SymmetryMode::Vertical), false, true);
    assert!(fixture.by_label("Hide Symmetry").is_none(), "the row reads Show Symmetry while hidden");
    let last = fixture.by_label("Last Used Symmetry").expect("the last used row stays discoverable");
    assert!(fixture.tree().is_disabled_key(last.node));
    let show = fixture.by_label("Show Symmetry").expect("the show row");
    fixture.click(&show).settle();
    assert_eq!(*picked.borrow(), [SymmetryCommand::ToggleHidden]);
}

/// Every mode on 100 x 100 and 101 x 53 gives segments inside the page; a horizontal axis at y -5 gives none.
#[trial]
fn segments_clip_to_the_page_and_vanish_when_the_centre_line_misses_it() {
    for size in [Size::new(100.0, 100.0), Size::new(101.0, 53.0)] {
        for mode in SymmetryMode::ALL {
            let s = Symmetry::new(mode, Point::new(size.width / 2.0, size.height / 2.0), 0.0).expect("a valid symmetry");
            let segments = s.segments(size);
            let expected = match mode {
                SymmetryMode::Dual => 2,
                SymmetryMode::Radial | SymmetryMode::Mandala => usize::from(mode.default_count()),
                _ => 1,
            };
            assert_eq!(segments.len(), expected, "{mode:?}");
            for line in segments {
                for p in [line.p0, line.p1] {
                    assert!(p.x >= -1e-9 && p.x <= size.width + 1e-9 && p.y >= -1e-9 && p.y <= size.height + 1e-9);
                }
            }
        }
    }
    let off = Symmetry::new(SymmetryMode::Horizontal, Point::new(50.0, -5.0), 0.0).expect("a valid symmetry");
    assert!(off.segments(Size::new(100.0, 100.0)).is_empty());
}

/// Transform Symmetry open on a canvas at 100 % with the page's centre in the middle: Escape with nothing focused
/// reaches the handles, and a press away from them is spent by the session's tool, so it never paints.
#[trial]
fn the_open_transform_symmetry_takes_escape_and_every_press_on_the_canvas() {
    use craft_draw::ui::symmetry::{SymmetryHandles, SymmetryTool, SymmetryTransform};
    use craft_ui::canvas::{Canvas, ToolHost, tool_pass};
    use craft_ui::contract::{Bind, Show as _, ShowContainer as _};
    use craft_ui::testing::Fixture;
    use std::cell::RefCell;
    use std::rc::Rc;

    #[derive(Default)]
    struct Seen {
        discarded: bool,
        ignored_presses: usize,
    }
    let page = Size::new(400.0, 300.0);
    let symmetry = Symmetry::new(SymmetryMode::Vertical, Point::new(200.0, 150.0), 0.0).expect("a valid symmetry");
    let session = Rc::new(RefCell::new(SymmetryTransform::begin(symmetry)));
    let seen = Rc::new(RefCell::new(Seen::default()));
    let (shown, sn) = (Rc::clone(&session), Rc::clone(&seen));
    let mut fixture = Fixture::new(move |ui| {
        let view = craft_behavior::CanvasView::new(ui.available_rect_before_wrap(), Point::new(200.0, 150.0), 1.0);
        let mut preview = shown.borrow().preview();
        let mut reply = None;
        let canvas = Canvas::new("Document").view(view).show(ui, |ui, body| {
            let out = SymmetryHandles::new("Symmetry", Bind::bound(&mut preview), page).session().show_at(ui, body.rect);
            if let Some(pass) = tool_pass(&body.env) {
                let held = shown.borrow();
                reply = Some(ToolHost::new().run(ui, &pass, &mut SymmetryTool::new(&held, true)));
            }
            out
        });
        if let Some(out) = canvas.inner {
            out.edit.events.iter().for_each(|event| shown.borrow_mut().apply(event));
            sn.borrow_mut().discarded |= out.discard;
        }
        sn.borrow_mut().ignored_presses += usize::from(reply.is_some_and(|reply| reply.ignored_press.is_some()));
    });
    fixture.settle().key(egui::Key::Escape, egui::Modifiers::NONE).settle();
    assert!(seen.borrow().discarded, "Escape with nothing focused discards the session");
    fixture.click_at(egui::pos2(40.0, 40.0)).settle();
    assert_eq!(seen.borrow().ignored_presses, 0, "the press away from the handles is the session tool's");
}

/// The handles' gestures on a canvas at 100 %: a drag of the centre moves it by the drag in document units, and a drag
/// of the rotation handle turns the axes about the centre; with Shift the rotation is a multiple of
/// `TURN_STEP_DEGREES` counted from 0, not from the angle the drag started at.
#[trial]
fn the_handles_move_the_centre_and_turn_in_steps_with_shift() {
    use craft_draw::ui::symmetry::{SymmetryHandles, SymmetryTransform, TURN_STEP_DEGREES};
    use craft_ui::canvas::Canvas;
    use craft_ui::contract::{Bind, Role, Show as _, ShowContainer as _};
    use craft_ui::testing::Fixture;
    use std::cell::RefCell;
    use std::rc::Rc;

    let page = Size::new(400.0, 300.0);
    // A start rotation that is no multiple of the step, so a snap relative to the start differs from an absolute one.
    let start = Symmetry::new(SymmetryMode::Vertical, Point::new(200.0, 150.0), 10.0).expect("a valid symmetry");
    let session = Rc::new(RefCell::new(SymmetryTransform::begin(start)));
    let shown = Rc::clone(&session);
    let mut fixture = Fixture::new(move |ui| {
        let view = craft_behavior::CanvasView::new(ui.available_rect_before_wrap(), Point::new(200.0, 150.0), 1.0);
        let mut preview = shown.borrow().preview();
        let canvas = Canvas::new("Document")
            .view(view)
            .show(ui, |ui, body| SymmetryHandles::new("Symmetry", Bind::bound(&mut preview), page).session().show_at(ui, body.rect));
        if let Some(out) = canvas.inner {
            out.edit.events.iter().for_each(|event| shown.borrow_mut().apply(event));
        }
    });
    fixture.settle();

    // The centre follows the drag by the drag's length in document units; the rotation stays.
    let centre = fixture.by_role(Role::BUTTON)[0];
    fixture.drag_at(centre.center(), egui::vec2(30.0, -20.0));
    let moved = session.borrow().preview();
    assert!((moved.center.x - 230.0).abs() < 1e-3 && (moved.center.y - 130.0).abs() < 1e-3, "the centre moved by the drag: {:?}", moved.center);
    assert_eq!(moved.rotation, 10.0, "moving the centre keeps the rotation");

    // A handle drag that turns the axes by 30 degrees from 10 lands on 45 with Shift, not on 40.
    fixture.settle();
    let centre = fixture.by_role(Role::BUTTON)[0].center();
    let handle = fixture.by_role(Role::SLIDER)[0].center();
    let (arm, from) = (handle - centre, f64::from((handle - centre).y).atan2(f64::from((handle - centre).x)));
    let target = centre + arm.length() * egui::vec2((from + 30f64.to_radians()).cos() as f32, (from + 30f64.to_radians()).sin() as f32);
    fixture.hold(egui::Modifiers::SHIFT);
    fixture.drag_at(handle, target - handle);
    fixture.hold(egui::Modifiers::NONE);
    let turned = session.borrow().preview();
    assert!((turned.rotation - 45.0).abs() < 1e-6, "Shift rounds the rotation to a multiple of the step from 0: {}", turned.rotation);
    assert_eq!(turned.rotation % TURN_STEP_DEGREES, 0.0);
    assert_eq!(turned.center, moved.center, "turning keeps the centre");
}

/// Assistive technology sets and steps the rotation handle's angle about the same centre, past 360 degrees too; a
/// request during a drag is dropped, and a read-only control offers no value to set.
#[trial]
fn a_set_value_request_turns_the_axes() {
    use craft_draw::ui::symmetry::SymmetryHandles;
    use craft_ui::canvas::Canvas;
    use craft_ui::contract::{Bind, Props as _, Role, Show as _, ShowContainer as _};
    use craft_ui::testing::Fixture;
    use craft_ui::testing::access::Declared;
    use craft_ui::testing::focus::AccessActionKind;
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    let start = Symmetry::new(SymmetryMode::Vertical, Point::new(200.0, 150.0), 10.0).expect("a valid symmetry");
    let (symmetry, read_only) = (Rc::new(RefCell::new(start)), Rc::new(Cell::new(false)));
    let (shown, frozen) = (Rc::clone(&symmetry), Rc::clone(&read_only));
    let mut fixture = Fixture::new(move |ui| {
        let view = craft_behavior::CanvasView::new(ui.available_rect_before_wrap(), Point::new(200.0, 150.0), 1.0);
        let mut symmetry = shown.borrow_mut();
        let _ = Canvas::new("Document").view(view).show(ui, |ui, body| {
            SymmetryHandles::new("Symmetry", Bind::bound(&mut *symmetry), Size::new(400.0, 300.0)).read_only(frozen.get()).show_at(ui, body.rect)
        });
    });
    fixture.settle();
    let handle = fixture.by_role(Role::SLIDER)[0];
    for (asked, expected) in [(-10.0, 0.0), (75.0, 75.0)] {
        fixture.access(AccessActionKind::SetValue(asked), &handle).settle();
        assert_eq!((symmetry.borrow().rotation, symmetry.borrow().center), (expected, start.center), "{asked}");
    }
    // The centre has the focus: the request names the handle, and only the axes turn.
    let centre = fixture.by_role(Role::BUTTON)[0];
    fixture.access(AccessActionKind::Focus, &centre).settle();
    for (before, action, expected) in [
        (75.0, AccessActionKind::Increment, 76.0),
        (75.0, AccessActionKind::Decrement, 74.0),
        (0.0, AccessActionKind::Decrement, 359.0),
        (359.5, AccessActionKind::Increment, 0.5),
    ] {
        symmetry.borrow_mut().rotation = before;
        fixture.settle();
        fixture.access(action, &handle).settle();
        assert_eq!((symmetry.borrow().rotation, symmetry.borrow().center), (expected, start.center), "{action:?} at {before}");
    }

    let from = fixture.by_role(Role::SLIDER)[0].center();
    fixture.drag_hold_at(from, egui::vec2(20.0, 20.0));
    let dragged = symmetry.borrow().rotation;
    for action in [AccessActionKind::SetValue(200.0), AccessActionKind::Increment] {
        fixture.access(action, &handle).settle();
        assert_eq!(symmetry.borrow().rotation, dragged, "{action:?} during a drag");
    }
    fixture.release_at(from + egui::vec2(20.0, 20.0));

    symmetry.borrow_mut().rotation = 360.0;
    fixture.settle();
    let shown = fixture.tree().numeric_of(handle.node).and_then(|number| number.value).expect("the handle has an angle");
    fixture.access(AccessActionKind::SetValue(shown), &handle).settle();
    assert_eq!(symmetry.borrow().rotation, 360.0);

    for action in [Declared::SetValue, Declared::Increment, Declared::Decrement] {
        assert!(fixture.tree().declares_key(handle.node, action), "{action:?}");
    }
    read_only.set(true);
    fixture.settle();
    for action in [Declared::SetValue, Declared::Increment, Declared::Decrement] {
        assert!(!fixture.tree().declares_key(handle.node, action), "{action:?}");
    }
}

/// Radial and Mandala on 800 x 600 draw one spoke per segment from the centre (400, 300), 225 long, the first straight
/// up and the rest clockwise 360°/count apart, as measured in the reference application: Radial 6 ends at (400, 75),
/// (594.9, 187.5), (594.9, 412.5), (400, 525), (205.1, 412.5), (205.1, 187.5); Mandala 4 up, right, down, left.
#[trial]
fn radial_and_mandala_spokes_run_from_the_centre_one_per_segment() {
    let page = Size::new(800.0, 600.0);
    let near = |a: Point, b: (f64, f64)| (a.x - b.0).abs() < 0.1 && (a.y - b.1).abs() < 0.1;
    let radial = Symmetry::new(SymmetryMode::Radial, Point::new(400.0, 300.0), 0.0).and_then(|s| s.with_count(6)).expect("Radial 6");
    let ends = [(400.0, 75.0), (594.9, 187.5), (594.9, 412.5), (400.0, 525.0), (205.1, 412.5), (205.1, 187.5)];
    let spokes = radial.segments(page);
    assert_eq!(spokes.len(), ends.len());
    for (spoke, end) in spokes.iter().zip(ends) {
        assert!(near(spoke.p0, (400.0, 300.0)) && near(spoke.p1, end), "{spoke:?} ends at {end:?}");
    }
    let mandala = Symmetry::new(SymmetryMode::Mandala, Point::new(400.0, 300.0), 0.0).and_then(|s| s.with_count(4)).expect("Mandala 4");
    let ends = [(400.0, 75.0), (625.0, 300.0), (400.0, 525.0), (175.0, 300.0)];
    let spokes = mandala.segments(page);
    assert_eq!(spokes.len(), ends.len());
    for (spoke, end) in spokes.iter().zip(ends) {
        assert!(near(spoke.p1, end), "{spoke:?} ends at {end:?}");
    }
}

/// The counts each mode takes: Radial 2 to 12 (5 to start), Mandala 3 to 10 (3 to start); a count outside is refused,
/// and a straight mode ignores one. A symmetry stored without a count reads as the mode's default.
#[trial]
fn segment_counts_stay_inside_each_modes_range() {
    let at = |mode| Symmetry::new(mode, Point::new(10.0, 10.0), 0.0).expect("a valid symmetry");
    for (mode, low, high, start) in [(SymmetryMode::Radial, 2, 12, 5), (SymmetryMode::Mandala, 3, 10, 3)] {
        assert_eq!(at(mode).count, start, "{mode:?}");
        assert!(at(mode).with_count(low - 1).is_none() && at(mode).with_count(high + 1).is_none(), "{mode:?}");
        assert_eq!(at(mode).with_count(high).map(|s| s.axes().len()), Some(usize::from(high)), "{mode:?}");
    }
    assert_eq!(at(SymmetryMode::Dual).with_count(7).map(|s| s.axes().len()), Some(2));
    let stored: Symmetry = serde_json::from_str(r#"{"mode":"radial","center":{"x":10.0,"y":10.0},"rotation":0.0}"#).expect("an old stored symmetry");
    assert_eq!((stored.count, stored.axes().len()), (5, 5), "the default is stored, not 0");
    let wild: Symmetry =
        serde_json::from_str(r#"{"mode":"mandala","center":{"x":10.0,"y":10.0},"rotation":0.0,"count":40}"#).expect("a stored symmetry");
    assert_eq!(wild.count, 3, "a count outside the range reads as the default");
    for count in ["256", "-1", "4.5", "1e9"] {
        let json = format!(r#"{{"mode":"radial","center":{{"x":10.0,"y":10.0}},"rotation":0.0,"count":{count}}}"#);
        let read: Symmetry = serde_json::from_str(&json).unwrap_or_else(|e| panic!("count {count} still loads: {e}"));
        assert_eq!(read.count, 5, "count {count} reads as Radial's default");
    }
}

/// A drag of the centre in Transform Symmetry keeps the segment count: Radial 7 stays Radial 7.
#[trial]
fn moving_a_radial_centre_keeps_its_segment_count() {
    use craft_draw::ui::symmetry::{SymmetryHandles, SymmetryTransform};
    use craft_ui::canvas::Canvas;
    use craft_ui::contract::{Bind, Role, Show as _, ShowContainer as _};
    use craft_ui::testing::Fixture;
    use std::cell::RefCell;
    use std::rc::Rc;

    let page = Size::new(400.0, 300.0);
    let start = Symmetry::new(SymmetryMode::Radial, Point::new(200.0, 150.0), 0.0).and_then(|s| s.with_count(7)).expect("Radial 7");
    let session = Rc::new(RefCell::new(SymmetryTransform::begin(start)));
    let shown = Rc::clone(&session);
    let mut fixture = Fixture::new(move |ui| {
        let view = craft_behavior::CanvasView::new(ui.available_rect_before_wrap(), Point::new(200.0, 150.0), 1.0);
        let mut preview = shown.borrow().preview();
        let canvas = Canvas::new("Document")
            .view(view)
            .show(ui, |ui, body| SymmetryHandles::new("Symmetry", Bind::bound(&mut preview), page).session().show_at(ui, body.rect));
        if let Some(out) = canvas.inner {
            out.edit.events.iter().for_each(|event| shown.borrow_mut().apply(event));
        }
    });
    fixture.settle();
    let centre = fixture.by_role(Role::BUTTON)[0];
    fixture.drag_at(centre.center(), egui::vec2(30.0, -20.0));
    let moved = session.borrow().preview();
    assert_ne!(moved.center, start.center, "the drag moved the centre");
    assert_eq!(moved.count, 7);
}

/// The menu lists Radial... and Mandala... after the straight modes, and picking one reports its mode.
#[trial]
fn the_menu_offers_radial_and_mandala_after_the_straight_modes() {
    use craft_draw::ui::symmetry::{SymmetryChoice, SymmetryCommand, SymmetryMenu};
    use craft_ui::testing::Fixture;
    use std::{cell::RefCell, rc::Rc};

    let picked = Rc::new(RefCell::new(None));
    let seen = Rc::clone(&picked);
    let mut fixture = Fixture::new(move |ui| {
        let current = SymmetryChoice::Off;
        if let Some(command) = SymmetryMenu::new("Symmetry", &current).show(ui).command {
            *seen.borrow_mut() = Some(command);
        }
    });
    fixture.settle();
    let button = fixture.by_label("Set painting symmetry options").expect("the symmetry button");
    fixture.click(&button).settle();
    let rows = fixture.by_role(craft_ui::contract::Role::MENU_ITEM_RADIO);
    let names: Vec<_> = rows.iter().filter_map(|row| fixture.tree().name_of(row.node)).collect();
    let at = |name: &str| names.iter().position(|n| *n == name).unwrap_or_else(|| panic!("{name} in {names:?}"));
    assert!(at("Diagonal") < at("Radial...") && at("Radial...") < at("Mandala..."), "{names:?}");
    let mandala = fixture.by_label("Mandala...").expect("the Mandala row");
    fixture.click(&mandala).settle();
    assert_eq!(*picked.borrow(), Some(SymmetryCommand::Mode(SymmetryMode::Mandala)));
}
