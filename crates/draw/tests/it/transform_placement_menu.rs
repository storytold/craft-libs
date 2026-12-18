//! The placement menu of Free Transform (storytold/photocraft#16732): its rows and greyed states, opening upward from
//! the pointer, and Place and Cancel reported to the host.

use craft_behavior::CanvasView;
use craft_behavior::kurbo::Rect;
use craft_draw::ui::transform::{
    ApplyBy, TransformEdit, TransformMenuWords, TransformOverlay, TransformPreset, TransformSession, TransformSettings, TransformTool, TransformWarp,
};
use craft_i18n::WordSet as _;
use craft_ui::canvas::{Canvas, ToolHost, canvas_space, tool_pass};
use craft_ui::contract::ShowContainer as _;
use craft_ui::runtime::env::Env;
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Pos2, Vec2};
use std::cell::RefCell;
use std::rc::Rc;

const FRAME: Rect = Rect::new(400.0, 300.0, 600.0, 450.0);

/// A warp that only marks the Warp phase.
#[derive(Clone, Debug, PartialEq)]
struct Warp;

impl TransformWarp for Warp {
    fn is_identity(&self) -> bool {
        false
    }
}

/// The menu as `(label, enabled)` rows, a separator as `("---", false)`.
fn rows<W: TransformWarp>(session: &TransformSession<W>) -> Vec<(String, bool)> {
    session
        .menu(&TransformMenuWords::english())
        .iter()
        .map(|entry| if entry.is_separator() { ("---".to_owned(), false) } else { (entry.label().as_str().to_owned(), entry.is_enabled()) })
        .collect()
}

/// The issue's measured rows, in order, with whether each is enabled in the Box phase.
const BOX_PHASE: [(&str, bool); 27] = [
    ("Place", true),
    ("Cancel", true),
    ("---", false),
    ("Scale", true),
    ("Rotate", true),
    ("Skew", true),
    ("Perspective", true),
    ("Distort", true),
    ("---", false),
    ("Rotate Object", false),
    ("---", false),
    ("Rotate 180°", true),
    ("Rotate 90° Clockwise", true),
    ("Rotate 90° Counter Clockwise", true),
    ("---", false),
    ("Warp", true),
    ("Split Warp Horizontally", false),
    ("Split Warp Vertically", false),
    ("Split Warp Crosswise", false),
    ("Remove Warp Split", false),
    ("---", false),
    ("Convert Warp Anchor Point", false),
    ("---", false),
    ("Toggle Guides", false),
    ("---", false),
    ("Flip Horizontal", true),
    ("Flip Vertical", true),
];

#[trial]
fn the_placement_menu_lists_the_measured_rows_and_greys_them_by_phase() {
    // Without the flag the session keeps its mode menu.
    let mode_menu = rows(&TransformSession::<Warp>::new(FRAME));
    assert_eq!(mode_menu.first().map(|(label, _)| label.as_str()), Some("Free Transform"));
    assert!(mode_menu.iter().all(|(label, _)| label != "Place" && label != "Cancel"), "{mode_menu:?}");

    let mut session = TransformSession::<Warp>::new(FRAME).placement_menu(true);
    assert!(session.has_placement_menu());
    let expected: Vec<(String, bool)> = BOX_PHASE.iter().map(|(label, enabled)| ((*label).to_owned(), *enabled)).collect();
    assert_eq!(rows(&session), expected, "the measured rows, order, separators and Box phase greying");

    // In the Warp phase the three Split Warp rows and Toggle Guides turn on; Rotate Object, Remove Warp Split and
    // Convert Warp Anchor Point stay greyed; Place and Cancel stay enabled.
    session.apply(TransformEdit::Warp(Warp), 0.0);
    let warp = rows(&session);
    assert_eq!(warp.iter().map(|(label, _)| label.as_str()).collect::<Vec<_>>(), BOX_PHASE.iter().map(|(label, _)| *label).collect::<Vec<_>>());
    let enabled = |label: &str| warp.iter().find(|(row, _)| row == label).is_some_and(|(_, on)| *on);
    for on in ["Place", "Cancel", "Warp", "Split Warp Horizontally", "Split Warp Vertically", "Split Warp Crosswise", "Toggle Guides"] {
        assert!(enabled(on), "{on} is enabled in the Warp phase: {warp:?}");
    }
    for off in ["Rotate Object", "Remove Warp Split", "Convert Warp Anchor Point"] {
        assert!(!enabled(off), "{off} stays greyed in the Warp phase: {warp:?}");
    }
}

#[derive(Default)]
struct Seen {
    view: Option<CanvasView>,
    applied: Vec<ApplyBy>,
    discards: usize,
    edits: Vec<TransformEdit<()>>,
}

struct Harness {
    fixture: Fixture,
    seen: Rc<RefCell<Seen>>,
}

/// A canvas with an open session on `FRAME`, its placement menu on or off.
fn harness(placement: bool) -> Harness {
    let session = TransformSession::<()>::new(FRAME).placement_menu(placement);
    let settings = TransformSettings::default();
    let seen = Rc::new(RefCell::new(Seen::default()));
    let output = Rc::clone(&seen);
    let mut fixture = Fixture::new(move |ui| {
        let room = ui.available_rect_before_wrap();
        let view = CanvasView::new(room, FRAME.center(), 1.0);
        Canvas::new("Document").view(view).show(ui, |ui, body| {
            let env = Env::of(ui);
            // The canvas publishes no space during its measuring run.
            let Some(space) = canvas_space(&env.view()) else { return };
            let shown = TransformOverlay::new("Box under test", &session, &settings).show_at(ui, body.rect);
            let mut seen = output.borrow_mut();
            seen.view = Some(space.view);
            seen.applied.extend(shown.apply);
            seen.discards += usize::from(shown.discard);
            seen.edits.extend(shown.edits.iter().filter(|edit| !matches!(edit, TransformEdit::Box(_))).cloned());
            if let Some(pass) = tool_pass(&env.view()) {
                let mut tool = TransformTool::new(&session, shown.snapped);
                let _ = ToolHost::new().run(ui, &pass, &mut tool);
            }
        });
    });
    // Tall enough that either menu fits on its own side of a press at the box's centre.
    fixture.window(Vec2::new(1800.0, 1400.0)).settle();
    Harness { fixture, seen }
}

impl Harness {
    /// The box's centre on screen.
    fn centre(&self) -> Pos2 {
        let view = self.seen.borrow().view;
        let at = view.map(|view| view.to_screen(FRAME.center()));
        assert!(at.is_some(), "the canvas published its view");
        at.unwrap_or_default()
    }

    /// A right click at `at`.
    fn secondary(&mut self, at: Pos2) {
        assert!(self.fixture.shown().contains(at), "the click must be in the window: {at:?}");
        self.fixture.frame(vec![pointer::moved(at)]);
        self.fixture.frame(vec![pointer::secondary(at, true)]);
        self.fixture.frame(vec![pointer::secondary(at, false)]);
        self.fixture.settle();
    }

    /// Opens the menu at the box's centre and clicks its row `label`.
    fn pick(&mut self, label: &str) {
        let at = self.centre();
        self.secondary(at);
        let row = self.fixture.by_label(label);
        assert!(row.is_some(), "the menu shows {label}");
        if let Some(row) = row {
            self.fixture.click(&row).settle();
        }
    }
}

#[trial]
fn the_placement_menu_opens_upward_and_the_mode_menu_downward() {
    let mut placing = harness(true);
    let at = placing.centre();
    placing.secondary(at);
    let (top, bottom) = (placing.fixture.by_label("Place"), placing.fixture.by_label("Flip Vertical"));
    assert!(top.is_some() && bottom.is_some(), "the placement menu is open");
    let (Some(top), Some(bottom)) = (top, bottom) else { return };
    assert!(bottom.rect.max.y <= at.y + 1.0, "the placement menu's last row ends above the pointer: {bottom:?}, pointer {at:?}");
    assert!(top.rect.min.y < bottom.rect.min.y, "Place is the top row");
    assert!(top.rect.min.x >= at.x - 1.0, "the menu starts at the pointer's x: {top:?}, pointer {at:?}");

    let mut moding = harness(false);
    assert!((moding.centre() - at).length() < 0.5, "both boxes sit at the same place");
    moding.secondary(at);
    let first = moding.fixture.by_label("Free Transform");
    assert!(first.is_some(), "the mode menu is open");
    let Some(first) = first else { return };
    assert!(first.rect.min.y >= at.y - 1.0, "the mode menu's first row starts below the pointer: {first:?}, pointer {at:?}");
    assert!((first.rect.min.x - top.rect.min.x).abs() < 0.5, "both menus hang from the pointer's x");
    // No gap between pointer and menu on either side: the upward menu's last row ends as far above the pointer as
    // the downward menu's first row starts below it, both by the menu's own padding.
    let (above, below) = (at.y - bottom.rect.max.y, first.rect.min.y - at.y);
    assert!((above - below).abs() < 1.0, "both menus sit flush at the pointer: {above} above against {below} below");
    assert!(moding.fixture.by_label("Place").is_none(), "the mode menu has no Place row");
}

#[trial]
fn place_applies_and_cancel_discards() {
    let mut h = harness(true);
    h.pick("Place");
    assert_eq!(h.seen.borrow().applied, vec![ApplyBy::Menu], "Place applies the session once");
    assert_eq!(h.seen.borrow().discards, 0);
    assert!(h.fixture.by_label("Place").is_none(), "the menu closes after Place");

    h.pick("Cancel");
    assert_eq!(h.seen.borrow().discards, 1, "Cancel discards the session once");
    assert_eq!(h.seen.borrow().applied, vec![ApplyBy::Menu], "Cancel applies nothing");
    assert!(h.fixture.by_label("Cancel").is_none(), "the menu closes after Cancel");

    // The other rows keep reporting the edit they stand for.
    h.pick("Rotate 180°");
    assert_eq!(h.seen.borrow().edits, vec![TransformEdit::Preset(TransformPreset::Rotate180)]);
    assert_eq!((h.seen.borrow().applied.len(), h.seen.borrow().discards), (1, 1));
}
