//! `NavigationOptions::grabbing_hand`: the painted hand is closed while it holds the view and open otherwise.

use craft_behavior::kurbo::{Point, Size};
use craft_behavior::{CanvasView, Cursor, CursorIcon, PaintedCursor};
use craft_ui::canvas::{
    Canvas, CanvasTool, HandTool, MiddleButton, MiddlePress, Momentary, MomentaryCommands, NavigationOptions, NoTool, ToolHost, tool_pass,
};
use craft_ui::contract::ShowContainer as _;
use craft_ui::runtime::commands::FirePhase;
use craft_ui::runtime::cursor;
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Event, Key, Modifiers, Pos2, Vec2};
use std::cell::Cell;
use std::rc::Rc;

const OPEN: Cursor = Cursor::Painted(PaintedCursor::Hand);
const CLOSED: Cursor = Cursor::Painted(PaintedCursor::Grabbing);

fn options(grabbing_hand: bool) -> NavigationOptions {
    let mut options = NavigationOptions::default();
    options.grabbing_hand = grabbing_hand;
    options
}

/// A canvas over a large document, with a tool host or with an app's widget over all of it.
struct Rig {
    fixture: Fixture,
    view: Rc<Cell<CanvasView>>,
    /// The last frame's `CanvasOutput::auto_scrolling`.
    pans: Rc<Cell<bool>>,
}

impl Rig {
    fn new(navigation: NavigationOptions, mut tool: impl CanvasTool + 'static, held_hand: bool, over_content: bool) -> Self {
        let view = Rc::new(Cell::new(CanvasView::new(egui::Rect::ZERO, Point::new(2000.0, 2000.0), 1.0)));
        let pans = Rc::new(Cell::new(false));
        let (shown_view, shown_pans) = (Rc::clone(&view), Rc::clone(&pans));
        let mut momentary = Momentary::new(navigation);
        if held_hand {
            momentary.fired(MomentaryCommands::Hand, FirePhase::Press);
        }
        let mut fixture = Fixture::new(move |ui| {
            let mut current = shown_view.get();
            current.rect = ui.available_rect_before_wrap();
            let mut reply = None;
            let shown = Canvas::new("Document").document(Size::new(4000.0, 4000.0)).navigation(navigation).view(current).show(ui, |ui, body| {
                if over_content {
                    ui.interact(body.rect, egui::Id::unique("app content"), egui::Sense::click_and_drag());
                } else if let Some(pass) = tool_pass(&body.env) {
                    reply = Some(ToolHost::new().momentary(&mut momentary).run(ui, &pass, &mut tool));
                }
            });
            shown_pans.set(shown.output.auto_scrolling);
            shown_view.set(reply.and_then(|reply| reply.view).or(shown.output.view).unwrap_or(current));
        });
        fixture.settle();
        Self { fixture, view, pans }
    }

    /// The Hand, selected or lent for its held key.
    fn hand(navigation: NavigationOptions, held: bool) -> Self {
        if held { Self::new(navigation, NoTool, true, false) } else { Self::new(navigation, HandTool::new(navigation), false, false) }
    }

    fn center(&self) -> Pos2 {
        self.view.get().rect.center()
    }

    /// The cursor the window shows after a frame with `events`.
    fn after(&mut self, events: Vec<Event>) -> Option<Cursor> {
        self.fixture.frame(events);
        cursor::current(self.fixture.ctx())
    }
}

#[trial]
fn the_hand_is_closed_from_the_press_to_the_release_and_open_during_the_glide() {
    for held in [false, true] {
        for (option, pressed) in [(true, CLOSED), (false, OPEN)] {
            let mut rig = Rig::hand(options(option), held);
            let at = rig.center();
            let case = format!("option {option}, held {held}");
            assert_eq!(rig.after(vec![pointer::moved(at)]), Some(OPEN), "at rest: {case}");
            assert_eq!(rig.after(vec![pointer::press(at)]), Some(pressed.clone()), "pressed: {case}");
            let mut to = at;
            for _ in 0..12 {
                to += Vec2::new(12.0, 0.0);
                assert_eq!(rig.after(vec![pointer::moved(to)]), Some(pressed.clone()), "dragging: {case}");
            }
            assert_eq!(rig.after(vec![pointer::release(to)]), Some(OPEN), "released: {case}");
            let released = rig.view.get().center;
            assert_eq!(rig.after(vec![]), Some(OPEN), "gliding: {case}");
            assert_ne!(rig.view.get().center, released, "the flick glides on: {case}");
        }
    }
}

#[trial]
fn a_canceled_drag_opens_the_hand_while_the_button_is_still_down() {
    let mut rig = Rig::hand(options(true), false);
    let at = rig.center();
    rig.after(vec![pointer::moved(at)]);
    rig.after(vec![pointer::press(at)]);
    assert_eq!(rig.after(vec![pointer::moved(at + Vec2::new(40.0, 0.0))]), Some(CLOSED));
    rig.fixture.key(Key::Escape, Modifiers::NONE);
    assert_eq!(rig.after(vec![]), Some(OPEN));
}

#[trial]
fn birds_eye_view_closes_the_hand_until_the_release() {
    let mut rig = Rig::hand(options(true), false);
    let at = rig.center();
    let zoom = rig.view.get().zoom;
    let h = Event::Key { key: Key::H, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE };
    assert_eq!(rig.after(vec![pointer::moved(at)]), Some(OPEN));
    assert_eq!(rig.after(vec![h]), Some(OPEN), "H alone holds nothing");
    assert_eq!(rig.after(vec![pointer::press(at)]), Some(CLOSED));
    assert!(rig.view.get().zoom < zoom, "the press shows the overview");
    assert_eq!(rig.after(vec![pointer::release(at)]), Some(OPEN));
}

#[trial]
fn a_middle_pan_closes_the_painted_hand_with_the_option_and_the_systems_without_it() {
    for over_content in [false, true] {
        for (option, closed) in [(true, CLOSED), (false, Cursor::System(CursorIcon::Grabbing))] {
            let navigation = options(option);
            let mut rig = Rig::new(navigation, HandTool::new(navigation), false, over_content);
            let at = rig.center();
            let to = at + Vec2::new(40.0, 0.0);
            let case = format!("option {option}, content {over_content}");
            let rest = rig.after(vec![pointer::moved(at)]);
            assert_ne!(rest, Some(closed.clone()), "at rest: {case}");
            // Over content a press can still be the content's until it pans.
            let pressed = rig.after(vec![pointer::middle(at, true)]);
            assert_eq!(pressed == Some(closed.clone()), option && !over_content, "pressed: {case}");
            assert_eq!(rig.after(vec![pointer::moved(to)]), Some(closed.clone()), "panning: {case}");
            assert_eq!(rig.after(vec![]), Some(closed.clone()), "held still: {case}");
            assert!(rig.pans.get(), "the canvas reports the held pan: {case}");
            if over_content {
                let center = rig.view.get().center;
                rig.after(vec![Event::PointerGone]);
                assert!(rig.pans.get(), "leaving the window keeps the pan held: {case}");
                assert_eq!(rig.view.get().center, center, "leaving the window adds no motion: {case}");
            }
            let released = rig.after(vec![pointer::middle(to, false)]);
            if option && !over_content {
                assert_eq!(released, Some(CLOSED), "no other cursor shows between the closed and the open hand");
            }
            assert_eq!(rig.after(vec![]), rest, "after the release: {case}");
            assert!(!rig.pans.get(), "the pan ended: {case}");
        }
    }
}

#[trial]
fn a_middle_press_over_content_does_not_start_a_pan_when_the_pointer_leaves_before_the_slop() {
    let navigation = options(true);
    let mut rig = Rig::new(navigation, HandTool::new(navigation), false, true);
    let at = rig.center();
    rig.after(vec![pointer::moved(at)]);
    rig.after(vec![pointer::middle(at, true)]);
    assert_ne!(rig.after(vec![Event::PointerGone]), Some(CLOSED));
    assert!(!rig.pans.get());
}

#[trial]
fn a_middle_press_for_the_tool_or_autoscroll_does_not_close_the_hand() {
    let mut tool = options(true);
    tool.middle_press = MiddlePress::Tool;
    let mut autoscroll = options(true);
    autoscroll.middle_button = MiddleButton::AutoScroll;
    for (case, navigation) in [("tool", tool), ("autoscroll", autoscroll)] {
        let mut rig = Rig::hand(navigation, false);
        let at = rig.center();
        rig.after(vec![pointer::moved(at)]);
        assert_ne!(rig.after(vec![pointer::middle(at, true)]), Some(CLOSED), "{case}");
    }
}

#[trial]
fn a_middle_pan_canceled_by_blur_does_not_show_the_closed_hand() {
    let mut rig = Rig::hand(options(true), false);
    let at = rig.center();
    rig.after(vec![pointer::moved(at)]);
    rig.after(vec![pointer::middle(at, true)]);
    assert_eq!(rig.after(vec![pointer::moved(at + Vec2::new(40.0, 0.0))]), Some(CLOSED));
    assert_ne!(rig.after(vec![pointer::window_blurred()]), Some(CLOSED));
}

#[trial]
fn a_middle_pan_released_off_the_canvas_leaves_the_cursor_to_what_is_there() {
    for release_inside in [false, true] {
        let mut rig = Rig::hand(options(true), false);
        let at = rig.center();
        let outside = rig.view.get().rect.min - Vec2::splat(20.0);
        let to = if release_inside { at + Vec2::new(40.0, 0.0) } else { outside };
        rig.after(vec![pointer::moved(at)]);
        rig.after(vec![pointer::middle(at, true)]);
        assert_eq!(rig.after(vec![pointer::moved(to)]), Some(CLOSED));
        let mut events = vec![pointer::middle(to, false)];
        if release_inside {
            events.push(pointer::moved(outside));
        }
        assert_ne!(rig.after(events), Some(CLOSED), "released inside: {release_inside}");
    }
}
