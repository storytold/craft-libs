//! The session's placement menu (photocraft#16732): Place and Cancel first, the warp rows, no Free Transform; greyed rows
//! by phase; Place applies and Cancel discards; it opens upward from the pointer while the mode menu opens downward.

use craft_behavior::CanvasView;
use craft_behavior::kurbo::{Point, Rect};
use craft_draw::ui::transform::{
    ApplyBy, TransformChoice, TransformEdit, TransformMenuWords, TransformOverlay, TransformSession, TransformSettings, TransformWarp,
};
use craft_ui::canvas::Canvas;
use craft_ui::contract::{Entry, Role, ShowContainer as _};
use craft_ui::runtime::env::WordSet as _;
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Pos2, Vec2};
use std::cell::RefCell;
use std::rc::Rc;

const FRAME: Rect = Rect::new(400.0, 300.0, 600.0, 450.0);

#[derive(Clone, Debug, PartialEq)]
struct Warp;

impl TransformWarp for Warp {
    fn is_identity(&self) -> bool {
        false
    }
}

/// The menu as `label` rows, `---` for a separator, each with whether it is enabled.
fn rows(entries: &[Entry<TransformChoice>]) -> Vec<(String, bool)> {
    entries.iter().map(|e| if e.is_separator() { ("---".to_string(), false) } else { (e.label().as_str().to_string(), e.is_enabled()) }).collect()
}

fn labels(rows: &[(String, bool)]) -> Vec<&str> {
    rows.iter().map(|(label, _)| label.as_str()).collect()
}

fn enabled(rows: &[(String, bool)], label: &str) -> bool {
    rows.iter().find(|(l, _)| l == label).unwrap_or_else(|| panic!("the menu lists {label}")).1
}

#[trial]
fn the_placement_menu_lists_the_measured_rows_and_greys_them_by_phase() {
    let words = TransformMenuWords::english();
    let plain = rows(&TransformSession::<Warp>::new(FRAME).menu(&words));
    assert_eq!(plain.first().map(|(l, _)| l.as_str()), Some("Free Transform"), "without the flag the mode menu is unchanged");
    assert!(!labels(&plain).contains(&"Place"), "without the flag there is no Place row");

    let mut session = TransformSession::<Warp>::new(FRAME).placement_menu(true);
    let boxed = rows(&session.menu(&words));
    assert_eq!(
        labels(&boxed),
        [
            "Place",
            "Cancel",
            "---",
            "Scale",
            "Rotate",
            "Skew",
            "Perspective",
            "Distort",
            "---",
            "Rotate Object",
            "---",
            "Rotate 180°",
            "Rotate 90° Clockwise",
            "Rotate 90° Counter Clockwise",
            "---",
            "Warp",
            "Split Warp Horizontally",
            "Split Warp Vertically",
            "Split Warp Crosswise",
            "Remove Warp Split",
            "---",
            "Convert Warp Anchor Point",
            "---",
            "Toggle Guides",
            "---",
            "Flip Horizontal",
            "Flip Vertical",
        ]
    );
    let greyed_in_box = [
        "Rotate Object",
        "Split Warp Horizontally",
        "Split Warp Vertically",
        "Split Warp Crosswise",
        "Remove Warp Split",
        "Convert Warp Anchor Point",
        "Toggle Guides",
    ];
    for (label, on) in boxed.iter().filter(|(l, _)| l != "---") {
        assert_eq!(*on, !greyed_in_box.contains(&label.as_str()), "box phase: {label}");
    }

    session.apply(TransformEdit::Warp(Warp), 0.0);
    let warped = rows(&session.menu(&words));
    assert_eq!(labels(&warped), labels(&boxed), "the Warp phase lists the same rows");
    for label in ["Split Warp Horizontally", "Split Warp Vertically", "Split Warp Crosswise", "Toggle Guides", "Place", "Cancel"] {
        assert!(enabled(&warped, label), "warp phase: {label} is enabled");
    }
    for label in ["Remove Warp Split", "Convert Warp Anchor Point", "Rotate Object"] {
        assert!(!enabled(&warped, label), "warp phase: {label} stays greyed");
    }
}

#[derive(Default)]
struct Seen {
    view: Option<CanvasView>,
    apply: Option<ApplyBy>,
    discard: bool,
}

fn overlay(placement: bool) -> (Fixture, Rc<RefCell<Seen>>) {
    let session = TransformSession::<()>::new(FRAME).placement_menu(placement);
    let settings = TransformSettings::default();
    let seen = Rc::new(RefCell::new(Seen::default()));
    let output = Rc::clone(&seen);
    let mut fixture = Fixture::new(move |ui| {
        let room = ui.available_rect_before_wrap();
        let view = CanvasView::new(room, FRAME.center(), 1.0);
        Canvas::new("Document").view(view).show(ui, |ui, body| {
            let shown = TransformOverlay::new("Free Transform", &session, &settings).show_at(ui, body.rect);
            let mut seen = output.borrow_mut();
            seen.view = Some(view);
            seen.apply = seen.apply.or(shown.apply);
            seen.discard |= shown.discard;
        });
    });
    fixture.window(Vec2::new(1800.0, 1600.0)).settle();
    (fixture, seen)
}

/// Right-clicks the box's centre and returns where.
fn right_click(fixture: &mut Fixture, seen: &Rc<RefCell<Seen>>) -> Pos2 {
    let at = seen.borrow().view.expect("the canvas showed").to_screen(Point::new(500.0, 375.0));
    fixture.frame(vec![pointer::moved(at)]);
    fixture.frame(vec![pointer::secondary(at, true)]);
    fixture.frame(vec![pointer::secondary(at, false)]);
    fixture.settle();
    at
}

#[trial]
fn the_placement_menu_opens_upward_and_the_mode_menu_downward() {
    for placement in [false, true] {
        let (mut fixture, seen) = overlay(placement);
        let at = right_click(&mut fixture, &seen);
        let menu = fixture.by_role(Role::MENU).first().expect("a right click on the box opens a menu").rect;
        assert!(fixture.by_label(if placement { "Place" } else { "Free Transform" }).is_some(), "placement={placement}: its own rows");
        assert!((menu.left() - at.x).abs() <= 2.0, "placement={placement}: the menu's left edge is at the pointer: {menu:?} {at:?}");
        if placement {
            assert!((menu.bottom() - at.y).abs() <= 2.0, "the placement menu's bottom is at the pointer: {menu:?} {at:?}");
            assert!(menu.top() < at.y, "the placement menu is above the pointer");
        } else {
            assert!((menu.top() - at.y).abs() <= 2.0, "the mode menu's top is at the pointer: {menu:?} {at:?}");
            assert!(menu.bottom() > at.y, "the mode menu is below the pointer");
        }
    }
}

#[trial]
fn place_applies_and_cancel_discards() {
    for (row, applies) in [("Place", true), ("Cancel", false)] {
        let (mut fixture, seen) = overlay(true);
        right_click(&mut fixture, &seen);
        let target = fixture.by_label(row).unwrap_or_else(|| panic!("the menu lists {row}"));
        fixture.click(&target).settle();
        let seen = seen.borrow();
        assert_eq!(seen.apply == Some(ApplyBy::Menu), applies, "{row}: applies by the menu");
        assert_eq!(seen.discard, !applies, "{row}: discards");
        assert!(fixture.by_role(Role::MENU).is_empty(), "{row}: the menu closes");
    }
}
