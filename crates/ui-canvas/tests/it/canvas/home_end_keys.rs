//! Home and End corner jumps, including the explicit Ctrl/Cmd overscroll endpoints.

use craft_behavior::kurbo::{Point, Size};
use craft_behavior::{CancelReason, CanvasView, Granularity, MoveMods, NavMove};
use craft_host::target::Os;
use craft_ui::canvas::{
    Canvas, CanvasTool, HandTool, NavigationOptions, PageKey, ToolAction, ToolContext, ToolHost, ToolPath, ToolPointer, tool_pass,
};
use craft_ui::contract::ShowContainer as _;
use craft_ui::primitives::Draw;
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Key, Modifiers, Rect, pos2, vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const DOCUMENT: Size = Size::new(3000.0, 2000.0);
/// Ctrl leads off macOS and Cmd on it: each test sets the platform whose keys it presses, so the host does not matter.
const PC: Os = Os::Windows;
/// The keys that lead Home and End to the overscroll endpoints, per platform.
const LEADS: [(Os, Modifiers); 2] = [(PC, craft_keymap::Mods::CMD.to_egui(PC)), (Os::Mac, craft_keymap::Mods::CMD.to_egui(Os::Mac))];

#[trial]
fn ctrl_home_and_end_keep_one_hundred_screen_points_of_the_corner_at_every_zoom() {
    let rect = Rect::from_min_size(pos2(10.0, 20.0), vec2(1456.0, 800.0));
    let mods = MoveMods::new(false, true, Granularity::Document);
    for zoom in [0.39, 1.0, 4.0] {
        for (step, expected) in
            [(NavMove::Start, Point::new(-628.0 / zoom, -300.0 / zoom)), (NavMove::End, Point::new(3000.0 + 628.0 / zoom, 2000.0 + 300.0 / zoom))]
        {
            let mut view = CanvasView::new(rect, Point::new(1500.0, 1000.0), zoom);
            let key = PageKey::of(step, mods, rect.size(), egui::Vec2::splat(PageKey::SMALL_STEP)).expect("Ctrl/Cmd corner keys navigate");
            assert!(key.apply(&mut view, DOCUMENT));
            assert!((view.center.x - expected.x).abs() < 1e-4 && (view.center.y - expected.y).abs() < 1e-4, "{step:?} at {zoom}: {view:?}");
            assert_eq!(view.zoom, zoom);
            assert!(!key.apply(&mut view, DOCUMENT), "the endpoint is stable");
        }
    }
}

#[trial]
fn end_keeps_a_visible_corner_and_home_keeps_its_existing_fit_behavior() {
    let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(1456.0, 800.0));
    let fitted = CanvasView::new(rect, Point::new(1500.0, 1000.0), 0.39);
    let mut view = fitted;
    assert!(!PageKey::End.apply(&mut view, DOCUMENT));
    assert_eq!(view, fitted);
    assert!(PageKey::Start.apply(&mut view, DOCUMENT));
    assert!(view.to_screen(Point::ORIGIN).distance(rect.min) < 1e-3);

    for (key, corner, at) in [(PageKey::Start, Point::ORIGIN, rect.min), (PageKey::End, Point::new(3000.0, 2000.0), rect.max)] {
        let mut view = CanvasView::new(rect, Point::new(1500.0, 1000.0), 1.0);
        assert!(key.apply(&mut view, DOCUMENT));
        assert!(view.to_screen(corner).distance(at) < 1e-3);
    }
}

#[trial]
fn shifted_and_alt_home_end_keys_keep_their_existing_behavior() {
    for step in [NavMove::Start, NavMove::End] {
        for lead in [false, true] {
            let shifted = MoveMods::new(true, lead, Granularity::Document);
            let alt = MoveMods::new(false, lead, Granularity::Document).fine(true);
            assert!(PageKey::of(step, shifted, vec2(1456.0, 800.0), egui::Vec2::splat(PageKey::SMALL_STEP)).is_none());
            assert!(PageKey::of(step, alt, vec2(1456.0, 800.0), egui::Vec2::splat(PageKey::SMALL_STEP)).is_none());
        }
    }
}

#[trial]
fn ctrl_corner_jumps_keep_a_fitting_rotated_image_fully_visible() {
    let document = Size::new(40.0, 40.0);
    let corners = [Point::ORIGIN, Point::new(40.0, 0.0), Point::new(40.0, 40.0), Point::new(0.0, 40.0)];
    for overscroll in [false, true] {
        for mirrored in [false, true] {
            let view = Rc::new(Cell::new(CanvasView::new(Rect::ZERO, Point::new(20.0, 20.0), 1.0).rotation(45.0).flip_x(mirrored)));
            let shown = Rc::clone(&view);
            let mut options = NavigationOptions::default();
            options.overscroll = overscroll;
            let mut fixture = Fixture::new(move |ui| {
                let mut given = shown.get();
                given.rect = ui.available_rect_before_wrap();
                let canvas = Canvas::new("Document").document(document).navigation(options).view(given).show(ui, |_, _| {});
                shown.set(canvas.output.view.unwrap_or(given));
            });
            fixture.os(PC);
            fixture.room(vec2(60.0, 60.0)).settle();
            let initial = view.get();
            assert!(corners.iter().all(|corner| initial.rect.contains(initial.to_screen(*corner))), "the whole projected image initially fits");
            fixture.key(Key::Tab, Modifiers::NONE);
            for key in [Key::Home, Key::End] {
                let before = view.get();
                fixture.key(key, Modifiers::CTRL | Modifiers::COMMAND).idle(3);
                let next = view.get();
                assert_ne!(next.center, before.center, "{key:?} changes the rotated corner placement");
                for corner in corners {
                    let at = next.to_screen(corner);
                    assert!(
                        next.rect.expand(0.001).contains(at),
                        "{key:?} overscroll={overscroll} mirrored={mirrored}: {corner:?} is clipped at {at:?}"
                    );
                }
                assert_eq!(next.zoom, initial.zoom);
                assert_eq!(next.rotation, initial.rotation);
            }
        }
    }
}

#[trial]
fn canvas_keeps_ctrl_corner_jumps_across_idle_passes_with_overscroll_on_and_off() {
    for ((os, lead), overscroll) in LEADS.into_iter().flat_map(|keys| [(keys, false), (keys, true)]) {
        for zoom in [0.39, 1.0, 4.0] {
            let view = Rc::new(Cell::new(CanvasView::new(Rect::ZERO, Point::new(1500.0, 1000.0), zoom)));
            let shown = Rc::clone(&view);
            let mut options = NavigationOptions::default();
            options.overscroll = overscroll;
            let mut fixture = Fixture::new(move |ui| {
                let mut given = shown.get();
                given.rect = ui.available_rect_before_wrap();
                let canvas = Canvas::new("Document").document(DOCUMENT).navigation(options).view(given).show(ui, |_, _| {});
                shown.set(canvas.output.view.unwrap_or(given));
            });
            fixture.os(os);
            fixture.room(vec2(1456.0, 800.0)).settle();
            fixture.key(Key::Tab, Modifiers::NONE);
            for (key, corner) in [(Key::Home, Point::ORIGIN), (Key::End, Point::new(3000.0, 2000.0))] {
                fixture.key(key, lead).idle(3);
                let next = view.get();
                let expected = if key == Key::Home { next.rect.max - vec2(100.0, 100.0) } else { next.rect.min + vec2(100.0, 100.0) };
                assert!(next.to_screen(corner).distance(expected) < 1.5, "{os:?} overscroll={overscroll} {key:?} at {zoom}: {next:?}");
                assert_eq!(next.zoom, zoom);
            }
            fixture.key(Key::Home, Modifiers::NONE).idle(3);
            let home = view.get();
            if overscroll || zoom >= 1.0 {
                assert!(home.to_screen(Point::ORIGIN).distance(home.rect.min) < 1.5, "ordinary Home still leaves the far endpoint");
            } else {
                assert_eq!(home.center, Point::new(1500.0, 1000.0), "ordinary navigation resumes the fitting-document clamp");
            }

            let wheel = |modifiers| egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Line,
                delta: vec2(0.0, 1.0),
                phase: egui::TouchPhase::Move,
                modifiers,
                source: egui::MouseWheelSource::Wheel,
            };
            fixture.key(Key::End, lead);
            let before_pan = view.get();
            fixture.frame(vec![pointer::moved(before_pan.rect.center()), wheel(Modifiers::NONE)]).idle(3);
            let panned = view.get();
            assert_ne!(panned.center, before_pan.center, "the ordinary wheel can leave the corner jump");
            if !overscroll {
                if zoom < 1.0 {
                    assert_eq!(panned.center, Point::new(1500.0, 1000.0), "ordinary panning restores a fitting image's normal centred bounds");
                } else {
                    let start = panned.to_screen(Point::ORIGIN);
                    let end = panned.to_screen(Point::new(DOCUMENT.width, DOCUMENT.height));
                    assert!(
                        start.x <= panned.rect.left() + 0.01 && start.y <= panned.rect.top() + 0.01,
                        "ordinary panning clamps the image's start edges"
                    );
                    assert!(
                        end.x >= panned.rect.right() - 0.01 && end.y >= panned.rect.bottom() - 0.01,
                        "ordinary panning clamps the image's end edges"
                    );
                }
            }
            fixture.idle(3);
            assert_eq!(view.get(), panned, "the pan stays settled after leaving the corner jump");

            fixture.key(Key::End, lead);
            let before_zoom = view.get();
            fixture.frame(vec![pointer::moved(before_zoom.rect.center()), wheel(Modifiers::ALT)]).idle(3);
            let zoomed = view.get();
            assert!(zoomed.zoom > before_zoom.zoom, "Alt-wheel can zoom after the corner jump");
            fixture.idle(3);
            assert_eq!(view.get(), zoomed, "the zoom stays settled after the corner jump");
        }
    }
}

#[trial]
fn ordinary_home_restores_a_fit_and_end_keeps_a_visible_corner_after_ctrl_jumps() {
    let document = Size::new(40.0, 40.0);
    for limit in [Key::Home, Key::End] {
        for ordinary in [Key::Home, Key::End] {
            let view = Rc::new(Cell::new(CanvasView::new(Rect::ZERO, Point::new(20.0, 20.0), 1.0)));
            let shown = Rc::clone(&view);
            let mut options = NavigationOptions::default();
            options.overscroll = false;
            let mut fixture = Fixture::new(move |ui| {
                let mut given = shown.get();
                given.rect = ui.available_rect_before_wrap();
                let canvas = Canvas::new("Document").document(document).navigation(options).view(given).show(ui, |_, _| {});
                shown.set(canvas.output.view.unwrap_or(given));
            });
            fixture.os(PC);
            fixture.room(vec2(400.0, 300.0)).settle();
            assert_eq!(view.get().center, Point::new(20.0, 20.0));
            fixture.key(Key::Tab, Modifiers::NONE);
            fixture.key(limit, Modifiers::CTRL | Modifiers::COMMAND).idle(3);
            let jumped = view.get();
            assert_ne!(jumped.center, Point::new(20.0, 20.0), "the explicit {limit:?} jump reaches its retained corner");
            fixture.idle(3);
            assert_eq!(view.get(), jumped, "idle passes preserve the explicit corner jump");
            fixture.key(ordinary, Modifiers::NONE).idle(3);
            let next = view.get();
            if ordinary == Key::End && jumped.rect.contains(jumped.to_screen(Point::new(document.width, document.height))) {
                assert_eq!(next, jumped, "ordinary End preserves the already-visible bottom-right corner");
            } else {
                assert_eq!(next.center, Point::new(20.0, 20.0), "ordinary {ordinary:?} after Ctrl/Cmd {limit:?} restores the fitting-image clamp");
            }
            assert_eq!(next.zoom, 1.0);
            fixture.idle(3);
            assert_eq!(view.get(), next, "the ordinary result remains settled");
        }
    }
}

fn retained_corner_fixture(document: Size) -> (Fixture, Rc<Cell<CanvasView>>) {
    let view = Rc::new(Cell::new(CanvasView::new(Rect::ZERO, Point::new(document.width / 2.0, document.height / 2.0), 1.0)));
    let shown = Rc::clone(&view);
    let mut options = NavigationOptions::default();
    options.overscroll = false;
    let mut fixture = Fixture::new(move |ui| {
        let mut given = shown.get();
        given.rect = ui.available_rect_before_wrap();
        let canvas = Canvas::new("Document").document(document).navigation(options).view(given).show(ui, |_, _| {});
        shown.set(canvas.output.view.unwrap_or(given));
    });
    fixture.os(PC);
    fixture.room(vec2(500.0, 500.0)).settle();
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.key(Key::End, Modifiers::CTRL | Modifiers::COMMAND).idle(3);
    (fixture, view)
}

#[trial]
fn ordinary_end_preserves_a_visible_retained_corner_on_fitting_and_single_axis_images() {
    for document in [Size::new(40.0, 40.0), Size::new(1000.0, 40.0), Size::new(40.0, 1000.0), Size::new(1000.0, 1000.0)] {
        let (mut fixture, view) = retained_corner_fixture(document);
        let jumped = view.get();
        assert!(jumped.rect.contains(jumped.to_screen(Point::new(document.width, document.height))));
        fixture.key(Key::End, Modifiers::NONE).idle(3);
        assert_eq!(view.get(), jumped, "End leaves the visible corner in place for {document:?}");
    }
}

#[trial]
fn a_one_point_pan_leaves_the_retained_corner_tolerance_and_uses_normal_bounds() {
    let document = Size::new(1000.0, 1000.0);
    let (mut fixture, view) = retained_corner_fixture(document);
    let jumped = view.get();
    fixture.idle(3);
    assert_eq!(view.get(), jumped, "idle passes retain the deliberate jump");
    fixture
        .frame(vec![
            pointer::moved(jumped.rect.center()),
            egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: vec2(-1.0, 0.0),
                phase: egui::TouchPhase::Move,
                modifiers: Modifiers::NONE,
                source: egui::MouseWheelSource::Wheel,
            },
        ])
        .idle(3);
    let panned = view.get();
    let expected = Point::new(document.width - f64::from(panned.rect.width()) / 2.0, document.height - f64::from(panned.rect.height()) / 2.0);
    assert_eq!(panned.center, expected, "a real pan restores ordinary document-edge bounds even inside the endpoint tolerance");
    fixture.idle(3);
    assert_eq!(view.get(), panned, "the ordinary clamped result stays settled");
}

struct RequestedPan(Rc<Cell<Option<CanvasView>>>);

#[trial]
fn a_stationary_hand_click_keeps_the_fractional_corner_placement() {
    let document = Size::new(1000.25, 1000.25);
    let view = Rc::new(Cell::new(CanvasView::new(Rect::ZERO, Point::new(document.width / 2.0, document.height / 2.0), 1.0)));
    let shown = Rc::clone(&view);
    let mut navigation = NavigationOptions::default();
    navigation.overscroll = false;
    navigation.flick_panning = false;
    let mut hand = HandTool::new(navigation);
    let mut fixture = Fixture::new(move |ui| {
        let mut given = shown.get();
        given.rect = ui.available_rect_before_wrap();
        let mut reply = None;
        let canvas = Canvas::new("Document").document(document).navigation(navigation).view(given).show(ui, |ui, body| {
            if let Some(pass) = tool_pass(&body.env) {
                reply = ToolHost::new().run(ui, &pass, &mut hand).view;
            }
        });
        shown.set(reply.or(canvas.output.view).unwrap_or(given));
    });
    fixture.os(PC);
    fixture.pixels_per_point(1.0).room(vec2(500.0, 500.0)).settle();
    fixture.key(Key::Tab, Modifiers::NONE).key(Key::End, Modifiers::CTRL | Modifiers::COMMAND).idle(3);
    let jumped = view.get();
    assert_ne!(jumped.center.x.fract(), 0.0, "the saved view differs from the pixel-aligned display");
    fixture.click_at(jumped.rect.center()).idle(3);
    assert_eq!(view.get(), jumped, "a stationary Hand click keeps the retained corner");
    fixture.drag_at(jumped.rect.center(), vec2(8.0, 0.0)).idle(3);
    assert!(view.get().center.x < jumped.center.x, "an actual Hand drag leaves the retained corner");
}

impl CanvasTool for RequestedPan {
    fn each_pass(&mut self, cx: &mut ToolContext<'_>) {
        if let Some(view) = self.0.take() {
            cx.pan_view(view, false);
        }
    }

    fn press(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) -> ToolAction {
        ToolAction::Ignored
    }

    fn drag(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) {}
    fn release(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) {}
    fn cancel(&mut self, _: CancelReason, _: &mut ToolContext<'_>) {}
    fn paint(&self, _: &Draw<'_>, _: &ToolContext<'_>) {}

    fn command_form(&self) -> ToolPath {
        ToolPath::Command("the requested pan")
    }
}

#[trial]
fn a_tool_pan_leaves_the_retained_corner_but_a_zero_pan_and_idle_do_not() {
    let document = Size::new(1000.0, 1000.0);
    let view = Rc::new(Cell::new(CanvasView::new(Rect::ZERO, Point::new(500.0, 500.0), 1.0)));
    let requested = Rc::new(Cell::new(None));
    let tool = RefCell::new(RequestedPan(Rc::clone(&requested)));
    let shown = Rc::clone(&view);
    let mut options = NavigationOptions::default();
    options.overscroll = false;
    let mut fixture = Fixture::new(move |ui| {
        let mut given = shown.get();
        given.rect = ui.available_rect_before_wrap();
        let mut reply = None;
        let canvas = Canvas::new("Document").document(document).navigation(options).view(given).show(ui, |ui, body| {
            if let Some(pass) = tool_pass(&body.env) {
                reply = Some(ToolHost::new().run(ui, &pass, &mut *tool.borrow_mut()));
            }
        });
        shown.set(reply.unwrap_or_default().view.or(canvas.output.view).unwrap_or(given));
    });
    fixture.os(PC);
    fixture.room(vec2(500.0, 500.0)).settle();
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.key(Key::End, Modifiers::CTRL | Modifiers::COMMAND).idle(3);
    let jumped = view.get();
    requested.set(Some(jumped));
    fixture.idle(3);
    assert_eq!(view.get(), jumped, "a zero-distance tool pan keeps the explicit placement");
    let mut panned = jumped;
    panned.center.x += 1.0;
    requested.set(Some(panned));
    fixture.idle(3);
    let next = view.get();
    let expected = Point::new(document.width - f64::from(next.rect.width()) / 2.0, document.height - f64::from(next.rect.height()) / 2.0);
    assert_eq!(next.center, expected, "a real tool pan uses ordinary bounds within the endpoint tolerance");
    fixture.idle(3);
    assert_eq!(view.get(), next, "idle keeps the clamped result");
}
