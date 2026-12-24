//! A popover placed at `Anchor::Panel`: it stands beside the panel its opener is in, takes the room there, and leaves
//! the panel's other controls outside it.

use craft_behavior::overlay::{Align, Side};
use craft_ui::buttons::Button;
use craft_ui::contract::overlay::{Anchor, Dismiss, Place};
use craft_ui::contract::{Bind, Pad, Show as _, ShowContainer as _};
use craft_ui::display::Text;
use craft_ui::layout_components::Stack;
use craft_ui::popover::Popover;
use craft_ui::runtime::overlay::CloseReason;
use craft_ui::style::SurfaceKind;
use craft_ui::testing::{Fixture, trial};
use egui::{Pos2, Rect, Vec2, vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const SNAP: f32 = 1.0;
const WINDOW: Vec2 = vec2(900.0, 600.0);

/// The container that holds the opener. The room at its end is wider than the one at its start.
const PANEL: Rect = Rect { min: Pos2::new(200.0, 40.0), max: Pos2::new(500.0, 440.0) };

const SHORT: &str = "Snap to grid";
/// Wider on one line than the window.
const LONG: &str = "The grid shows behind the artwork while it is on, and every object that is moved, scaled or drawn snaps to the nearest \
                    line of the grid, or to a subdivision of it when the grid is shown close enough for the subdivisions to be told apart.";

/// A popover at the end side of its opener's panel, opened by the second button of the container at [`PANEL`].
struct Scene {
    /// The surface of the container.
    surface: Option<SurfaceKind>,
    /// The opener names the panel as its own anchor too.
    named: bool,
    text: &'static str,
}

/// The rects of the opener and of the popover.
fn shown(scene: &Scene) -> (Rect, Rect) {
    let Scene { surface, named, text } = *scene;
    let rects = Rc::new(Cell::new((Rect::NOTHING, Rect::NOTHING)));
    let seen = rects.clone();
    let mut fixture = Fixture::new(move |ui| {
        let container = Stack::new().fill().pad(Pad::Regular);
        let container = if let Some(surface) = surface { container.surface(surface) } else { container };
        container.show_at(ui, PANEL, |ui, _| {
            Button::new("Guides").show(ui);
            let opener = Button::new("Grid").show(ui);
            let popover = Popover::new("Grid options", Bind::given(true))
                .opened_by(&opener)
                .overlay(|overlay| overlay.place(Place::anchored(Anchor::Panel, Side::End, Align::Start)));
            let popover = if named { popover.overlay(|overlay| overlay.opener_anchor(Anchor::Panel)) } else { popover };
            let out = popover.show(ui, |ui, _| {
                Text::new(text).show(ui);
            });
            if !ui.is_sizing_pass() {
                seen.set((opener.rect, out.output.response.rect));
            }
        });
    });
    fixture.room(WINDOW);
    fixture.settle();
    let (opener, popover) = rects.get();
    assert!(opener.is_positive() && popover.is_positive(), "the popover shows: {popover:?} from {opener:?}");
    (opener, popover)
}

/// The popover's start edge is on the panel's end edge and their tops are level, whether only its place names the panel
/// or its opener does too.
#[trial]
fn a_popover_placed_at_its_panel_stands_beside_the_panel() {
    for named in [false, true] {
        let (opener, popover) = shown(&Scene { surface: Some(SurfaceKind::Panel), named, text: SHORT });
        assert!(opener.top() > PANEL.top() + SNAP && opener.right() < PANEL.right() - SNAP, "premise: the opener is inside: {opener:?}");
        assert!((popover.left() - PANEL.right()).abs() <= SNAP, "it stands at the panel's end, not the opener's: {popover:?} for {opener:?}");
        assert!((popover.top() - PANEL.top()).abs() <= SNAP, "level with the panel's top: {popover:?} for {opener:?}");
    }
}

/// In a container that is no panel the popover hangs from its opener.
#[trial]
fn a_popover_placed_at_a_panel_hangs_from_its_opener_where_no_panel_is() {
    let (opener, popover) = shown(&Scene { surface: None, named: false, text: SHORT });
    assert!((popover.left() - opener.right()).abs() <= SNAP, "it stands at the opener's end: {popover:?} for {opener:?}");
    assert!((popover.top() - opener.top()).abs() <= SNAP, "level with the opener's top: {popover:?} for {opener:?}");
}

/// A long text wraps in the room beside the panel, which is narrower than the room beside the opener.
#[trial]
fn a_popover_beside_its_panel_is_measured_in_the_room_there() {
    let (_, popover) = shown(&Scene { surface: Some(SurfaceKind::Panel), named: false, text: LONG });
    assert!(popover.left() >= PANEL.right() - SNAP, "it does not cover the panel: {popover:?}");
    assert!(popover.right() <= WINDOW.x + SNAP, "it stays inside the window: {popover:?}");
}

/// An open popover beside the panel whose opener is in a 100-point view inside the panel, and what closed it.
struct Host {
    open: Cell<bool>,
    closes: RefCell<Vec<CloseReason>>,
    offset: Cell<f32>,
    opener: Cell<Rect>,
    /// The opener shows inside the view.
    in_view: Cell<bool>,
}

fn hosted() -> (Fixture, Rc<Host>) {
    let host = Host {
        open: Cell::new(true),
        closes: RefCell::new(Vec::new()),
        offset: Cell::new(0.0),
        opener: Cell::new(Rect::NOTHING),
        in_view: Cell::new(false),
    };
    let host = Rc::new(host);
    let seen = host.clone();
    let mut fixture = Fixture::new(move |ui| {
        Stack::new().fill().surface(SurfaceKind::Panel).pad(Pad::Regular).show_at(ui, PANEL, |ui, _| {
            for name in ["Rulers", "Guides", "Margins"] {
                Button::new(name).show(ui);
            }
            let view = egui::ScrollArea::vertical().max_height(100.0).vertical_scroll_offset(seen.offset.get()).show(ui, |ui| {
                let opener = Button::new("Grid").show(ui).response;
                ui.add_space(1000.0);
                opener
            });
            let opener = view.inner;
            let mut open = seen.open.get();
            let out = Popover::new("Grid options", Bind::bound(&mut open))
                .opened_by(&opener)
                .overlay(|overlay| overlay.place(Place::anchored(Anchor::Panel, Side::End, Align::Start)))
                .dismiss(Dismiss::new())
                .show(ui, |ui, _| {
                    Text::new(SHORT).show(ui);
                });
            seen.open.set(open);
            seen.closes.borrow_mut().extend(out.output.closed);
            if !ui.is_sizing_pass() {
                seen.opener.set(opener.rect);
                seen.in_view.set(opener.interact_rect.is_positive());
            }
        });
    });
    fixture.room(WINDOW);
    fixture.settle();
    assert!(host.open.get() && host.in_view.get() && host.closes.borrow().is_empty(), "premise: the popover is open");
    (fixture, host)
}

/// A press on the opener is the opener's to answer; one elsewhere in the panel is outside the popover and closes it.
#[trial]
fn a_press_elsewhere_in_the_panel_closes_the_popover_beside_it() {
    let (mut fixture, host) = hosted();
    fixture.click_at(host.opener.get().center()).idle(2);
    assert!(host.open.get() && host.closes.borrow().is_empty(), "the opener's press leaves it open: {:?}", host.closes.borrow());
    let empty = PANEL.max - vec2(40.0, 40.0);
    assert!(!host.opener.get().contains(empty), "premise: the second press is beside the opener");
    fixture.click_at(empty).idle(2);
    assert_eq!(host.closes.borrow().as_slice(), [CloseReason::Outside], "a press in the panel beside the opener closes it");
    assert!(!host.open.get(), "its open binding is off");
}

/// A panel as wide as the window has no room beside it, so the popover hangs from its opener there.
#[trial]
fn a_popover_of_a_panel_with_no_room_beside_it_hangs_from_its_opener() {
    let rects = Rc::new(Cell::new((Rect::NOTHING, Rect::NOTHING)));
    let seen = rects.clone();
    let mut fixture = Fixture::new(move |ui| {
        let panel = Rect::from_min_size(Pos2::ZERO, WINDOW);
        Stack::new().fill().surface(SurfaceKind::Panel).pad(Pad::Regular).show_at(ui, panel, |ui, _| {
            let opener = Button::new("Grid").show(ui);
            let out = Popover::new("Grid options", Bind::given(true))
                .opened_by(&opener)
                .overlay(|overlay| overlay.place(Place::anchored(Anchor::Panel, Side::End, Align::Start)))
                .show(ui, |ui, _| {
                    Text::new(SHORT).show(ui);
                });
            if !ui.is_sizing_pass() {
                seen.set((opener.rect, out.output.response.rect));
            }
        });
    });
    fixture.room(WINDOW);
    fixture.settle();
    let (opener, popover) = rects.get();
    assert!(popover.is_positive(), "the popover shows: {popover:?}");
    assert!((popover.left() - opener.right()).abs() <= SNAP, "it stands at the opener's end: {popover:?} for {opener:?}");
}

/// The panel the popover stands beside still shows when a scroll hides the opener in it, so the popover stays open. The
/// hidden opener's rect lies over the button above its view, whose press is outside the popover.
#[trial]
fn a_popover_beside_its_panel_stays_open_when_a_scroll_hides_the_opener() {
    let (mut fixture, host) = hosted();
    host.offset.set(host.opener.get().height() + 4.0);
    fixture.idle(3);
    assert!(!host.in_view.get(), "premise: the scroll moved the opener out of its view");
    assert!(PANEL.contains_rect(host.opener.get()), "premise: the hidden opener's rect is still inside the panel's");
    assert!(host.open.get() && host.closes.borrow().is_empty(), "the popover stays open: {:?}", host.closes.borrow());
    fixture.click_at(host.opener.get().center()).idle(2);
    assert_eq!(host.closes.borrow().as_slice(), [CloseReason::Outside], "a press where the hidden opener's rect is closes it");
}

/// A panel in a scrolled view that leaves the view takes the popover beside it along: it closes.
#[trial]
fn a_popover_closes_when_a_scroll_hides_its_whole_panel() {
    let offset = Rc::new(Cell::new(0.0));
    let closes = Rc::new(RefCell::new(Vec::new()));
    let (scrolled, closed) = (offset.clone(), closes.clone());
    let mut open = true;
    let mut fixture = Fixture::new(move |ui| {
        egui::ScrollArea::vertical().max_height(300.0).vertical_scroll_offset(scrolled.get()).show(ui, |ui| {
            let card = Rect::from_min_size(ui.max_rect().min, vec2(300.0, 200.0));
            Stack::new().fill().surface(SurfaceKind::Panel).pad(Pad::Regular).show_at(ui, card, |ui, _| {
                let opener = Button::new("Grid").show(ui);
                let out = Popover::new("Grid options", Bind::bound(&mut open))
                    .opened_by(&opener)
                    .overlay(|overlay| overlay.place(Place::anchored(Anchor::Panel, Side::End, Align::Start)))
                    .show(ui, |ui, _| {
                        Text::new(SHORT).show(ui);
                    });
                closed.borrow_mut().extend(out.output.closed);
            });
            ui.add_space(2000.0);
        });
    });
    fixture.room(WINDOW);
    fixture.settle();
    assert!(closes.borrow().is_empty() && fixture.by_label(SHORT).is_some(), "premise: the popover is open");
    offset.set(400.0);
    fixture.idle(3);
    assert_eq!(closes.borrow().first(), Some(&CloseReason::AnchorGone), "the panel is out of view, so the popover closes");
}
