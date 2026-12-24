//! The box's mode menu (photocraft#16728): the measured rows, groups and greyed rows, no checked row in any mode, and the
//! app's rows as their own group before Rotate Object.

use craft_behavior::CanvasView;
use craft_behavior::geometry::quad::{BoxAllow, TransformMode};
use craft_behavior::kurbo::{Point, Rect};
use craft_draw::ui::transform::{
    TransformChoice, TransformEdit, TransformMenuWords, TransformOverlay, TransformPreset, TransformSession, TransformSettings,
};
use craft_ui::canvas::Canvas;
use craft_ui::contract::{Entry, ShowContainer as _};
use craft_ui::runtime::env::WordSet as _;
use craft_ui::testing::{Fixture, pointer, trial};
use egui::Vec2;

const FRAME: Rect = Rect::new(400.0, 300.0, 600.0, 450.0);

/// The menu's labels, `---` for a separator.
fn labels(entries: &[Entry<TransformChoice>]) -> Vec<String> {
    entries.iter().map(|e| if e.is_separator() { "---".to_string() } else { e.label().as_str().to_string() }).collect()
}

fn greyed(entries: &[Entry<TransformChoice>]) -> Vec<String> {
    entries.iter().filter(|e| !e.is_separator() && !e.is_enabled()).map(|e| e.label().as_str().to_string()).collect()
}

fn checked(entries: &[Entry<TransformChoice>]) -> Vec<String> {
    entries.iter().filter(|e| e.is_checked()).map(|e| e.label().as_str().to_string()).collect()
}

const GREYED_IN_BOX: [&str; 7] = [
    "Split Warp Horizontally",
    "Split Warp Vertically",
    "Split Warp Crosswise",
    "Remove Warp Split",
    "Convert Warp Anchor Point",
    "Toggle Guides",
    "Rotate Object",
];

#[trial]
fn the_mode_menu_lists_the_measured_rows_and_checks_none() {
    let words = TransformMenuWords::english();
    let mut session = TransformSession::<()>::new(FRAME);
    let menu = session.menu(&words);
    assert_eq!(
        labels(&menu),
        [
            "Free Transform",
            "---",
            "Scale",
            "Rotate",
            "Skew",
            "Distort",
            "Perspective",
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
            "Rotate Object",
            "---",
            "Rotate 180°",
            "Rotate 90° Clockwise",
            "Rotate 90° Counter Clockwise",
            "---",
            "Flip Horizontal",
            "Flip Vertical",
        ]
    );
    assert_eq!(greyed(&menu), GREYED_IN_BOX, "the box phase greys only the measured rows");
    assert!(checked(&menu).is_empty(), "nothing is checked right after opening: {:?}", checked(&menu));

    session.apply(TransformEdit::Preset(TransformPreset::Rotate90Clockwise), 0.0);
    let turned = session.menu(&words);
    assert_eq!(labels(&turned), labels(&menu), "Rotate 90° Clockwise keeps the rows");
    assert_eq!(greyed(&turned), GREYED_IN_BOX, "Rotate 90° Clockwise keeps the greyed rows");
    assert!(checked(&turned).is_empty(), "nothing is checked after Rotate 90° Clockwise");

    session.apply(TransformEdit::Mode(TransformMode::Skew), 0.0);
    let skewing = session.menu(&words);
    assert_eq!(greyed(&skewing), GREYED_IN_BOX, "Skew keeps the greyed rows");
    assert!(checked(&skewing).is_empty(), "nothing is checked in Skew mode: {:?}", checked(&skewing));

    let no_distort = TransformSession::<()>::new(FRAME).allow(BoxAllow::new(true, true, false)).menu(&words);
    let greyed = greyed(&no_distort);
    assert!(greyed.iter().any(|l| l == "Distort") && greyed.iter().any(|l| l == "Perspective"), "content without distort greys both: {greyed:?}");
}

#[trial]
fn the_placement_menu_checks_no_row_either() {
    let words = TransformMenuWords::english();
    let mut session = TransformSession::<()>::new(FRAME).placement_menu(true);
    session.apply(TransformEdit::Mode(TransformMode::Skew), 0.0);
    assert!(checked(&session.menu(&words)).is_empty(), "nothing is checked in the placement menu");
}

#[trial]
fn the_app_rows_sit_in_their_own_group_before_rotate_object() {
    let session = TransformSession::<()>::new(FRAME);
    let settings = TransformSettings::default();
    let rows = vec![
        Entry::new("cas".to_string(), "Content-Aware Scale".to_string()).enabled(false),
        Entry::new("pw".to_string(), "Puppet Warp".to_string()).enabled(false),
    ];
    let view = std::rc::Rc::new(std::cell::Cell::new(None));
    let seen = std::rc::Rc::clone(&view);
    let mut fixture = Fixture::new(move |ui| {
        let room = ui.available_rect_before_wrap();
        let shown_view = CanvasView::new(room, FRAME.center(), 1.0);
        Canvas::new("Document").view(shown_view).show(ui, |ui, body| {
            let _ = TransformOverlay::new("Free Transform", &session, &settings).menu_rows(&rows).show_at(ui, body.rect);
        });
        seen.set(Some(shown_view));
    });
    fixture.window(Vec2::new(1800.0, 1600.0)).settle();
    let at = view.get().expect("the canvas showed").to_screen(Point::new(500.0, 375.0));
    fixture.frame(vec![pointer::moved(at)]);
    fixture.frame(vec![pointer::secondary(at, true)]);
    fixture.frame(vec![pointer::secondary(at, false)]);
    fixture.settle();
    let top = |label: &str| fixture.by_label(label).unwrap_or_else(|| panic!("the menu lists {label}")).rect.top();
    let (guides, cas, puppet, rotate_object) = (top("Toggle Guides"), top("Content-Aware Scale"), top("Puppet Warp"), top("Rotate Object"));
    assert!(
        guides < cas && cas < puppet && puppet < rotate_object,
        "Toggle Guides, the app's rows, then Rotate Object: {guides} {cas} {puppet} {rotate_object}"
    );
    let row = puppet - cas;
    assert!(
        cas - guides > row && rotate_object - puppet > row,
        "a separator above and below the app's rows: {guides} {cas} {puppet} {rotate_object}"
    );
}
