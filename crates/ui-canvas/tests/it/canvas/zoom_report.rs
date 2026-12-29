//! What the tool host reports of a Zoom tool press (`ToolHostResponse::zoom`), which an app's Zoom All Windows follows:
//! from the selected Zoom tool and from the Zoom that Cmd or Alt lends the selected Hand.

use craft_behavior::CanvasView;
use craft_behavior::kurbo::{Point, Size};
use craft_ui::canvas::{Canvas, HandTool, Momentary, NavigationOptions, ToolHost, ViewZoom, ZoomTool, tool_pass};
use craft_ui::contract::ShowContainer as _;
use craft_ui::runtime::access::Role;
use craft_ui::testing::{Fixture, pointer, trial};
use craft_ui_test_kit::windows::Windows;
use egui::{Event, Key, Modifiers, Vec2, ViewportBuilder, ViewportId};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use super::tools::options;

/// Which tool is selected, and whether the app calls it temporary (held by its letter key).
#[derive(Clone, Copy, Debug, PartialEq)]
enum Selected {
    Zoom,
    TemporaryZoom,
    Hand,
}

/// The reports and views of the passes of one press.
struct Seen {
    before: CanvasView,
    reports: Vec<ViewZoom>,
    after: CanvasView,
}

/// Presses 60 points left of and 40 above the view's centre with `mods` (and Space, with `space`) held, drags by `by` in
/// four moves and lets go.
fn press(selected: Selected, options: NavigationOptions, mods: Modifiers, space: bool, by: Vec2) -> Seen {
    press_on(1.0, selected, options, mods, space, by)
}

/// [`press`] on a view whose document pixels are `aspect` times as wide as they are tall.
fn press_on(aspect: f64, selected: Selected, options: NavigationOptions, mods: Modifiers, space: bool, by: Vec2) -> Seen {
    let view = Rc::new(Cell::new(None));
    let reports = Rc::new(RefCell::new(Vec::new()));
    let (shown, seen) = (Rc::clone(&view), Rc::clone(&reports));
    let (mut hand, mut zoom, mut set) = (HandTool::new(options), ZoomTool::new(options), Momentary::new(options));
    set.hand_selected(selected == Selected::Hand);
    let mut fixture = Fixture::new(move |ui| {
        let room = ui.available_rect_before_wrap();
        let current = shown.get().unwrap_or_else(|| CanvasView::new(room, Point::new(600.0, 450.0), 1.0).aspect(aspect));
        let mut reply = None;
        let canvas = Canvas::new("Document").document(Size::new(1200.0, 900.0)).view(current).show(ui, |ui, body| {
            if let Some(pass) = tool_pass(&body.env) {
                let host = ToolHost::new().momentary(&mut set).temporary_tool(selected == Selected::TemporaryZoom);
                reply = Some(match selected {
                    Selected::Hand => host.run(ui, &pass, &mut hand),
                    _ => host.run(ui, &pass, &mut zoom),
                });
            }
        });
        let reply = reply.unwrap_or_default();
        seen.borrow_mut().extend(reply.zoom);
        shown.set(Some(reply.view.or(canvas.output.view).unwrap_or(current)));
    });
    fixture.settle();
    let at = fixture.by_role(Role::CANVAS)[0].rect.center() - Vec2::new(60.0, 40.0);
    let key = |key, pressed| Event::Key { key, physical_key: Some(key), pressed, repeat: false, modifiers: mods };
    fixture.hold(mods).frame(vec![pointer::moved(at)]);
    if space {
        fixture.frame(vec![key(Key::Space, true)]);
    }
    let before = view.get().expect("the canvas ran");
    fixture.frame(vec![pointer::press(at)]);
    if by != Vec2::ZERO {
        for step in 1..=4 {
            fixture.frame(vec![pointer::moved(at + by * (step as f32 / 4.0))]);
        }
    }
    fixture.frame(vec![pointer::release(at + by)]).idle(3);
    let after = view.get().expect("the canvas ran");
    Seen { before, reports: reports.borrow().clone(), after }
}

fn still(set: impl FnOnce(&mut NavigationOptions)) -> NavigationOptions {
    options(|o| {
        o.animated_zoom = false;
        set(o);
    })
}

#[trial]
fn a_scrub_and_a_click_report_from_the_zoom_tool_and_from_the_hands_modifiers() {
    let scrubby = still(|_| {});
    for (selected, mods, by) in [
        (Selected::Zoom, Modifiers::NONE, Vec2::new(100.0, 0.0)),
        (Selected::Zoom, Modifiers::ALT, Vec2::new(-100.0, 0.0)),
        (Selected::Hand, Modifiers::COMMAND, Vec2::new(100.0, 0.0)),
        (Selected::Hand, Modifiers::ALT, Vec2::new(-100.0, 0.0)),
    ] {
        let scrub = press(selected, scrubby, mods, false, by);
        assert!(scrub.reports.len() > 2 && scrub.reports.iter().all(|zoom| *zoom == ViewZoom::Scrub), "{selected:?} {mods:?}: {:?}", scrub.reports);
        let zoomed = scrub.after.zoom / scrub.before.zoom;
        assert!(if by.x > 0.0 { zoomed > 1.1 } else { zoomed < 0.9 }, "{selected:?} {mods:?}: the drag scrubbed, by {zoomed}");
        let click = press(selected, scrubby, mods, false, Vec2::ZERO);
        let out = mods.alt;
        assert!(
            matches!(click.reports[..], [ViewZoom::Step { out: asked, .. }] if asked == out),
            "{selected:?} {mods:?}: a click: {:?}",
            click.reports
        );
    }
}

#[trial]
fn a_zoom_rectangle_reports_the_part_of_the_document_it_frames() {
    let by = Vec2::new(100.0, 50.0);
    for (fills, mods) in [(false, Modifiers::NONE), (true, Modifiers::NONE), (false, Modifiers::SHIFT)] {
        let rectangle = still(|o| (o.scrubby_zoom, o.zoom_rectangle_fills) = (false, fills));
        let seen = press(Selected::Zoom, rectangle, mods, false, by);
        let [ViewZoom::Rectangle { center, size, fill, .. }] = seen.reports[..] else { panic!("one rectangle: {:?}", seen.reports) };
        assert!((size.width - 100.0).abs() < 1e-3 && (size.height - 50.0).abs() < 1e-3, "at 1 point per unit: {size:?}");
        let middle = seen.before.to_doc(seen.before.rect.center() - Vec2::new(60.0, 40.0) + by * 0.5);
        assert!((center - middle).hypot() < 1e-3, "the middle of the drag: {center:?}, {middle:?}");
        assert!((seen.after.center - middle).hypot() < 1e-3, "the view centres on it: {:?}, {middle:?}", seen.after.center);
        let (across, down) = (f64::from(seen.after.rect.width()) / size.width, f64::from(seen.after.rect.height()) / size.height);
        assert_eq!(fill, fills || mods.shift, "{mods:?}");
        let framed = if fill { across.max(down) } else { across.min(down) };
        assert!((seen.after.zoom / framed - 1.0).abs() < 1e-3, "fill {fill}: {} for {framed}", seen.after.zoom);
    }
    let out = press(Selected::Zoom, still(|o| o.scrubby_zoom = false), Modifiers::ALT, false, by);
    assert!(matches!(out.reports[..], [ViewZoom::Step { out: true, .. }]), "a rectangle that zooms out is a step out: {:?}", out.reports);
    let lent_out = press(Selected::Hand, still(|o| o.scrubby_zoom = false), Modifiers::ALT, false, by);
    assert!(matches!(lent_out.reports[..], [ViewZoom::Step { out: true, .. }]), "and so is the Hand's Alt drag: {:?}", lent_out.reports);
    // A pixel twice as wide as tall: 100 points across frame 50 units of the document.
    let wide = press_on(2.0, Selected::Zoom, still(|o| o.scrubby_zoom = false), Modifiers::NONE, false, by);
    let [ViewZoom::Rectangle { center, size, .. }] = wide.reports[..] else { panic!("one rectangle: {:?}", wide.reports) };
    assert!((size.width - 50.0).abs() < 1e-3 && (size.height - 50.0).abs() < 1e-3, "at 2 points per unit across: {size:?}");
    let middle = wide.before.to_doc(wide.before.rect.center() - Vec2::new(60.0, 40.0) + by * 0.5);
    assert!((center - middle).hypot() < 1e-3, "the middle of the drag: {center:?}, {middle:?}");
}

#[trial]
fn a_held_zoom_reports_nothing() {
    let by = Vec2::new(100.0, 0.0);
    let options = still(|_| {});
    let keys = press(Selected::Hand, options, Modifiers::COMMAND, true, by);
    assert!(keys.after.zoom > keys.before.zoom, "Cmd+Space zooms");
    assert!(keys.reports.is_empty(), "the Zoom of its own keys, over the Hand too: {:?}", keys.reports);
    let letter = press(Selected::TemporaryZoom, options, Modifiers::NONE, false, by);
    assert!(letter.after.zoom > letter.before.zoom, "the temporary tool zooms");
    assert!(letter.reports.is_empty(), "a tool held by its letter: {:?}", letter.reports);
}

/// Two windows share the momentary set. A Hand pressed in one while the other's Cmd drag zooms leaves that drag's
/// reports alone.
#[trial]
fn a_hand_pressed_in_another_window_leaves_the_zoom_drags_reports() {
    let other = ViewportId::from_hash_of("other document");
    let options = still(|_| {});
    let windows = Windows::new();
    let (hand, set) = (RefCell::new(HandTool::new(options)), RefCell::new(Momentary::new(options)));
    set.borrow_mut().hand_selected(true);
    let views = [Cell::new(None::<CanvasView>), Cell::new(None)];
    let reports = RefCell::new(Vec::new());
    let canvas = |ui: &mut egui::Ui, index: usize| {
        let room = ui.available_rect_before_wrap();
        let view = views[index].get().unwrap_or_else(|| CanvasView::new(room, Point::new(600.0, 450.0), 1.0));
        let mut reply = None;
        let output = Canvas::new(["Main", "Other"][index]).document(Size::new(1200.0, 900.0)).view(view).show_at(ui, room, |ui, body| {
            if let Some(pass) = tool_pass(&body.env) {
                // The other canvas only navigates: its press is the set's Hand, whatever is held.
                let host = ToolHost::new().navigates(index == 1);
                reply = Some(host.momentary(&mut set.borrow_mut()).run(ui, &pass, &mut *hand.borrow_mut()));
            }
        });
        let reply = reply.unwrap_or_default();
        if index == 0 {
            reports.borrow_mut().extend(reply.zoom);
        }
        views[index].set(Some(reply.view.or(output.output.view).unwrap_or(view)));
    };
    let step = |main: Vec<Event>, there: Vec<Event>| {
        windows.send(other, there);
        windows.frame(main, vec![], |ui| {
            canvas(ui, 0);
            ui.ctx().show_viewport_immediate(other, ViewportBuilder::default(), |ui, _| canvas(ui, 1));
        });
    };
    let shown = |index: usize| views[index].get().expect("the canvas ran");
    step(vec![], vec![]);
    step(vec![], vec![]);
    let (at, there) = (shown(0).rect.center(), shown(1).rect.center());
    step(vec![Event::ModifiersChanged(Modifiers::COMMAND), pointer::moved(at)], vec![pointer::moved(there)]);
    step(vec![pointer::press(at)], vec![]);
    step(vec![pointer::moved(at + Vec2::new(40.0, 0.0))], vec![]);
    let start = shown(1);
    step(vec![], vec![pointer::press(there)]);
    step(vec![], vec![pointer::moved(there + Vec2::new(30.0, 0.0))]);
    assert_ne!(shown(1).center, start.center, "the Hand pans the other window");
    let before = shown(0).zoom;
    reports.borrow_mut().clear();
    step(vec![pointer::moved(at + Vec2::new(80.0, 0.0))], vec![]);
    assert!(shown(0).zoom > before, "the drag zooms on");
    assert_eq!(*reports.borrow(), [ViewZoom::Scrub], "and still reports it");
}
