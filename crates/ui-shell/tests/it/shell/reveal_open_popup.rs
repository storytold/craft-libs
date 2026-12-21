//! A list opened in a revealed dock (photocraft#19878): it no longer holds the dock. With the pointer back on the
//! canvas the dock hides, after the hide delay where there is one, and the list closes with it, choosing nothing. A
//! button held during a drag that started in the dock still keeps it until release.

use craft_behavior::MotionMode;
use craft_ui::contract::{Bind, Entry, Show as _};
use craft_ui::pickers::Select;
use craft_ui::runtime::env::{RevealEdge, RootEnv, WindowKey};
use craft_ui::runtime::focus::{KeyUse, host_canvas};
use craft_ui::runtime::frame::{ChromeToggle, request_chrome_toggle};
use craft_ui::runtime::overlay::{OpenFilter, any_open};
use craft_ui::shell::{AppShell, ScreenMode, Slot, chrome_state};
use craft_ui::testing::pointer::{moved, press, release};
use craft_ui::testing::{Frames, trial};
use egui::{Event, Pos2, Rect, Sense, ViewportId, pos2, vec2};
use std::cell::Cell;
use std::rc::Rc;

/// On the canvas, away from every strip and from the dock a reveal shows.
const CANVAS: Pos2 = pos2(300.0, 200.0);

/// A window in Full Screen whose end edge reveals a dock with a blend-mode list in it.
struct Window {
    frames: Frames,
    mode: ScreenMode,
    delay: bool,
    /// The pointer at an edge reveals its panels (the host's Auto-Show Hidden Panels).
    edge_reveal: bool,
    /// The rect of the list's button in the dock, from the last pass that showed it.
    button: Rc<Cell<Rect>>,
    /// The list's value.
    value: Rc<Cell<u8>>,
    /// The body's rect in the last pass: the whole window while nothing shows.
    body: Rect,
}

impl Window {
    fn new(delay: bool) -> Self {
        let mut frames = Frames::new();
        let mut root = RootEnv::default().motion(MotionMode::Off);
        root.tab_toggles_chrome = true;
        frames.root(root);
        frames.still_clock();
        let mut window = Window {
            frames,
            mode: ScreenMode::FullScreen,
            delay,
            edge_reveal: true,
            button: Rc::new(Cell::new(Rect::NOTHING)),
            value: Rc::new(Cell::new(0)),
            body: Rect::NOTHING,
        };
        assert!(window.after(0.0).is_empty(), "Full Screen shows the body only");
        window
    }

    /// One pass; returns the slots it laid out.
    fn frame(&mut self, events: Vec<Event>) -> Vec<&'static str> {
        let (button, value, delay, edge_reveal) = (Rc::clone(&self.button), Rc::clone(&self.value), self.delay, self.edge_reveal);
        let mut slots = Vec::new();
        let mut body = Rect::NOTHING;
        let mode = &mut self.mode;
        self.frames.frame(events, |ui| {
            let out = AppShell::new(WindowKey::main())
                .screen_mode(Bind::bound(&mut *mode))
                .delay_side_reveal(delay)
                .edge_reveal(edge_reveal)
                .end(
                    Slot::new("panels").reveal(),
                    |_| None,
                    |ui, _, _: &mut ()| {
                        let entries: Vec<Entry<u8>> = (0..4u8).map(|mode| Entry::new(mode, format!("Mode {mode}"))).collect();
                        let mut chosen = value.get();
                        Select::new("Blend", Bind::bound(&mut chosen), &entries).show(ui);
                        value.set(chosen);
                        // The list's button is the slot's only content.
                        button.set(ui.min_rect());
                    },
                )
                .body(|ui, _, _| {
                    let canvas = ui.scope_id().with("document");
                    ui.interact(ui.max_rect(), canvas, Sense::click());
                    host_canvas(ui.ctx(), canvas, KeyUse::CANVAS);
                });
            let shown = out.show(ui, &mut ());
            slots = shown.regions.slots.iter().map(|(key, _)| *key).collect();
            body = shown.regions.body;
        });
        if slots.is_empty() {
            self.body = body;
        }
        slots
    }

    /// The slots after `seconds` and three passes.
    fn after(&mut self, seconds: f64) -> Vec<&'static str> {
        self.frames.advance(seconds);
        (0..3).map(|_| self.frame(vec![])).last().expect("three passes")
    }

    fn list_open(&self) -> bool {
        any_open(&self.frames.ctx, OpenFilter::Keys)
    }

    /// Reveals the dock at the end edge and opens its list.
    fn open_list(&mut self) {
        let edge = self.end_strip();
        self.frame(vec![moved(edge)]);
        assert_eq!(self.after(1.0), ["panels"], "the end edge reveals the dock");
        let at = self.button.get().center();
        self.frame(vec![moved(at)]);
        self.frame(vec![press(at)]);
        self.frame(vec![release(at)]);
        self.after(0.0);
        assert!(self.list_open(), "a click on the button opens the list");
    }

    /// A point in the end edge's strip.
    fn end_strip(&self) -> Pos2 {
        pos2(self.body.right() - 2.0, CANVAS.y)
    }
}

#[trial]
fn an_open_list_closes_with_the_dock_when_the_pointer_goes_back_to_the_canvas() {
    let mut window = Window::new(false);
    window.open_list();
    window.frame(vec![moved(CANVAS)]);
    assert!(window.after(0.0).is_empty(), "with no hide delay the dock hides at once");
    assert!(!window.list_open(), "the list closed with the dock");
    assert_eq!(window.value.get(), 0, "nothing was chosen");
    let edge = window.end_strip();
    window.frame(vec![moved(edge)]);
    assert_eq!(window.after(1.0), ["panels"], "the end edge reveals the dock again");
    assert!(!window.list_open(), "the list stays closed when the dock shows again");
}

#[trial]
fn an_open_list_closes_with_the_dock_after_the_hide_delay() {
    let mut window = Window::new(true);
    window.open_list();
    window.frame(vec![moved(CANVAS)]);
    assert_eq!(window.after(0.5), ["panels"], "the dock stays within the hide delay");
    assert!(window.list_open(), "and so does its list");
    assert!(window.after(0.5).is_empty(), "past the hide delay the dock hides");
    assert!(!window.list_open(), "the list closed with the dock");
    assert_eq!(window.value.get(), 0, "nothing was chosen");
}

/// The host turning the edge reveal off hides the dock under the pointer, and the list opened in it closes too.
#[trial]
fn an_open_list_closes_when_the_edge_reveal_is_turned_off() {
    let mut window = Window::new(false);
    window.open_list();
    window.edge_reveal = false;
    assert!(window.after(0.0).is_empty(), "with the edge reveal off the dock hides, the pointer still on its list");
    assert!(!window.list_open(), "the list closed with the dock");
    assert_eq!(window.value.get(), 0, "nothing was chosen");
    window.edge_reveal = true;
    let edge = window.end_strip();
    window.frame(vec![moved(edge)]);
    assert_eq!(window.after(1.0), ["panels"], "turned on again, the end edge reveals the dock");
    assert!(!window.list_open(), "the list stays closed when the dock shows again");
}

/// A reveal request for the start edge moves the reveal away from the end dock before the pass tracks it; the list
/// opened in the end dock closes all the same.
#[trial]
fn an_open_list_closes_when_a_request_reveals_the_other_edge() {
    let mut window = Window::new(false);
    window.open_list();
    request_chrome_toggle(&window.frames.ctx, ViewportId::ROOT, ChromeToggle::Reveal(Some(RevealEdge::Start)));
    assert!(window.after(0.0).is_empty(), "the end dock hides; the window has nothing at the start edge");
    assert!(!window.list_open(), "the list closed with the dock");
    let edge = window.end_strip();
    window.frame(vec![moved(edge)]);
    assert_eq!(window.after(1.0), ["panels"], "the end edge reveals the dock again");
    assert!(!window.list_open(), "the list stays closed when the dock shows again");
    assert_eq!(window.value.get(), 0, "nothing was chosen");
}

#[trial]
fn a_drag_that_started_in_the_dock_keeps_it_until_release() {
    let mut window = Window::new(false);
    let edge = window.end_strip();
    window.frame(vec![moved(edge)]);
    assert_eq!(window.after(0.0), ["panels"], "the end edge reveals the dock");
    let inside = window.button.get().left_bottom() + vec2(2.0, 12.0);
    window.frame(vec![moved(inside)]);
    window.frame(vec![press(inside)]);
    window.frame(vec![moved(CANVAS)]);
    assert_eq!(window.after(0.0), ["panels"], "the held button keeps the dock");
    window.frame(vec![release(CANVAS)]);
    assert!(window.after(0.0).is_empty(), "after release the dock hides");
}

/// With the panels hidden and the tools kept (Shift+Tab), a slot stays on screen whatever the edge reveal does, so a
/// list opened in it stays open when the pointer that revealed its edge goes to the canvas.
#[trial]
fn an_open_list_of_a_slot_that_stays_outlives_the_reveal_of_its_edge() {
    let mut window = Window::new(false);
    window.mode = ScreenMode::Standard;
    assert_eq!(window.after(0.0), ["panels"], "Standard shows the slot");
    request_chrome_toggle(&window.frames.ctx, ViewportId::ROOT, ChromeToggle::PanelsKeepTools);
    assert_eq!(window.after(0.0), ["panels"], "hiding the panels keeps the slot");
    let edge = window.end_strip();
    window.frame(vec![moved(edge)]);
    assert_eq!(chrome_state(&window.frames.ctx, ViewportId::ROOT).revealed, Some(RevealEdge::End), "the pointer reveals the edge");
    window.open_list();
    window.frame(vec![moved(CANVAS)]);
    assert_eq!(window.after(1.0), ["panels"], "the slot stays");
    assert!(window.list_open(), "and so does its list");
}
