//! The wheel over a canvas a modal covers.

use craft_behavior::CanvasView;
use craft_behavior::kurbo::{Point, Size};
use craft_ui::canvas::{Canvas, CanvasSpace, NavigationOptions, WheelScheme, canvas_space};
use craft_ui::contract::{Common, Component, Container, ContainerProps, Cx, Mount, Overlay, Props as _, Role, ShowContainer as _};
use craft_ui::style::StyleCx;
use craft_ui::testing::{Fixture, Frames, pointer, trial};
use craft_ui_test_kit::contract::PlainStyle;
use egui::{Response, TouchPhase, Vec2};
use std::cell::Cell;
use std::rc::Rc;

/// A modal layer with an empty body.
#[derive(craft_ui::contract::Component)]
#[component(container, unregistered)]
struct Modal {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
}

impl Component for Modal {
    const ROLE: Role = Role::GROUP;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: ModalStyleKey) -> PlainStyle {
        PlainStyle::min(Vec2::new(120.0, 60.0))
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

impl Container for Modal {}

/// A modal opened over a canvas holds the wheel: neither a wheel line nor a press the canvas held from before the
/// modal opened moves the view, plain or eased.
#[trial]
fn the_wheel_over_a_canvas_under_a_modal_moves_nothing() {
    for eased in [false, true] {
        for held in [false, true] {
            let mut options = NavigationOptions::default();
            options.eased_wheel = eased;
            let view = Rc::new(Cell::new(CanvasView::new(egui::Rect::ZERO, Point::new(2000.0, 2000.0), 1.0)));
            let open = Rc::new(Cell::new(false));
            let (shown, modal) = (Rc::clone(&view), Rc::clone(&open));
            let mut fixture = Fixture::new(move |ui| {
                let mut given = shown.get();
                given.rect = ui.available_rect_before_wrap();
                let canvas = Canvas::new("Document").document(Size::new(4000.0, 4000.0)).navigation(options).view(given).show(ui, |_, _| {});
                shown.set(canvas.output.view.unwrap_or(given));
                if modal.get() {
                    let props = ContainerProps::new().mount(Mount::Layer(Overlay::modal()));
                    Modal { common: Common::new(), props }.id_salt("modal").show(ui, |_, _| {});
                }
            });
            fixture.settle();
            let at = view.get().rect.center() + Vec2::new(0.0, 150.0);
            fixture.frame(vec![pointer::moved(at)]);
            let start = view.get();
            fixture.frame(vec![pointer::wheel(-30.0)]);
            fixture.idle(40);
            assert!(view.get().center.y > start.center.y + 1.0, "precondition: the wheel scrolls the bare canvas");
            if held {
                fixture.frame(vec![pointer::press(at)]);
            }
            open.set(true);
            fixture.idle(3);
            let before = view.get();
            fixture.frame(vec![pointer::wheel(-30.0)]);
            fixture.idle(40);
            let after = view.get();
            assert!(
                (after.center.y - before.center.y).abs() < 1e-3 && after.zoom == before.zoom,
                "eased {eased}, held {held}: the view moved under the modal: {before:?} -> {after:?}"
            );
        }
    }
}

/// A body that claims a wheel gesture (`CanvasSpace::claim_wheel`) reads the rest of it alone: the later shares reach
/// the body, and the view does not move by them.
#[trial]
fn the_rest_of_a_wheel_gesture_the_body_claimed_does_not_move_the_view() {
    for eased in [false, true] {
        claimed_gesture_keeps_the_view(eased);
    }
}

/// The claimed rest of a gesture of point scroll, or with `eased` of eased wheel lines whose first notch still owes
/// motion when the body claims the gesture.
fn claimed_gesture_keeps_the_view(eased: bool) {
    let mut options = NavigationOptions::default();
    options.eased_wheel = eased;
    let event = move || if eased { pointer::wheel_lines(-1.0) } else { pointer::wheel(-30.0) };
    let view = Rc::new(Cell::new(CanvasView::new(egui::Rect::ZERO, Point::new(2000.0, 2000.0), 1.0)));
    let claims = Rc::new(Cell::new(false));
    let read = Rc::new(Cell::new(0_u32));
    let (shown, claiming, reads) = (Rc::clone(&view), Rc::clone(&claims), Rc::clone(&read));
    let mut fixture = Fixture::new(move |ui| {
        let mut given = shown.get();
        given.rect = ui.available_rect_before_wrap();
        let canvas = Canvas::new("Document").document(Size::new(4000.0, 4000.0)).navigation(options).view(given).show(ui, |ui, body| {
            if let Some(space) = canvas_space(&body.env)
                && space.wheel().is_some()
            {
                reads.set(reads.get() + 1);
                if claiming.get() {
                    assert!(space.claim_wheel(ui.ctx(), Vec2::ZERO), "the canvas owns this gesture");
                }
            }
        });
        shown.set(canvas.output.view.unwrap_or(given));
    });
    fixture.settle();
    let at = view.get().rect.center() + Vec2::new(0.0, 150.0);
    fixture.frame(vec![pointer::moved(at)]);
    let start = view.get();
    fixture.frame(vec![event()]);
    fixture.idle(40);
    assert!(view.get().center.y > start.center.y + 1.0, "eased {eased}: precondition: an unclaimed share scrolls the canvas");

    // The first share of the gesture moves the view before the body claims it; an eased notch still owes motion.
    claims.set(true);
    fixture.frame(vec![event()]);
    let claimed = view.get();
    // The motion the claimed notch still owed is dropped, with no more wheel input too.
    fixture.idle(5);
    let still = view.get();
    assert!((still.center.y - claimed.center.y).abs() < 1e-3, "eased {eased}: owed motion moved the view: {claimed:?} -> {still:?}");
    read.set(0);
    for _ in 0..3 {
        fixture.frame(vec![event()]);
    }
    assert_eq!(read.get(), 3, "eased {eased}: the body reads every share of the claimed gesture");
    claims.set(false);
    fixture.idle(40);
    let after = view.get();
    assert!(
        (after.center.y - claimed.center.y).abs() < 1e-3 && after.zoom == claimed.zoom,
        "eased {eased}: the view moved: {claimed:?} -> {after:?}"
    );
}

#[trial]
fn a_canvas_space_with_a_supplied_wheel_share_has_no_claim_token() {
    let read = Rc::new(Cell::new(0_u32));
    let reads = Rc::clone(&read);
    let mut fixture = Fixture::new(move |ui| {
        let view = CanvasView::new(ui.available_rect_before_wrap(), Point::new(2000.0, 2000.0), 1.0);
        Canvas::new("Document").document(Size::new(4000.0, 4000.0)).view(view).show(ui, |ui, body| {
            if let Some(space) = canvas_space(&body.env)
                && let Some(wheel) = space.wheel()
            {
                let supplied = space.with_wheel(Some(wheel));
                assert_eq!(supplied.wheel(), Some(wheel));
                assert!(!supplied.claim_wheel(ui.ctx(), Vec2::ZERO), "a supplied share has no claim token");
                assert!(supplied.with_wheel(None).wheel().is_none());
                assert!(space.claim_wheel(ui.ctx(), Vec2::ZERO), "the canvas's original share keeps its token");
                reads.set(reads.get() + 1);
            }
        });
    });
    fixture.settle();
    fixture.frame(vec![pointer::moved(egui::Pos2::new(200.0, 200.0))]);
    fixture.frame(vec![pointer::wheel(-30.0)]);
    assert_eq!(read.get(), 1);
}

/// A canvas reports a rejected claim when a nested scroller owns the diagonal gesture.
#[trial]
fn a_canvas_cannot_claim_the_horizontal_share_of_a_nested_scrollers_gesture() {
    let view = Rc::new(Cell::new(CanvasView::new(egui::Rect::ZERO, Point::new(2000.0, 2000.0), 1.0)));
    let read = Rc::new(Cell::new(0_u32));
    let (shown, reads) = (Rc::clone(&view), Rc::clone(&read));
    let mut fixture = Fixture::new(move |ui| {
        let mut given = shown.get();
        given.rect = ui.available_rect_before_wrap();
        let canvas = Canvas::new("Document").document(Size::new(4000.0, 4000.0)).view(given).show(ui, |ui, body| {
            let scroller = egui::Id::unique("nested_wheel_scroller");
            let rect = egui::Rect::from_center_size(given.rect.center(), Vec2::splat(200.0));
            craft_ui::testing::wheel::register(ui.ctx(), craft_behavior::WheelTaker::new(scroller, rect).vertical(true).scrolls(true));
            if let Some(space) = canvas_space(&body.env)
                && let Some(wheel) = space.wheel()
            {
                assert!(wheel.scroll.x != 0.0 && wheel.scroll.y == 0.0, "the canvas receives only horizontal motion");
                let vertical = craft_ui::testing::wheel::take_share(ui.ctx(), scroller).expect("the nested scroller receives vertical motion");
                assert!(vertical.scroll.y != 0.0 && vertical.scroll.x == 0.0);
                assert!(!space.claim_wheel(ui.ctx(), Vec2::ZERO), "the nested scroller owns the gesture");
                reads.set(reads.get() + 1);
            }
        });
        shown.set(canvas.output.view.unwrap_or(given));
    });
    fixture.settle();
    fixture.frame(vec![pointer::moved(view.get().rect.center())]);
    let diagonal = || egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: Vec2::new(-20.0, -30.0),
        phase: TouchPhase::Move,
        modifiers: egui::Modifiers::NONE,
        source: egui::MouseWheelSource::Wheel,
    };
    fixture.frame(vec![diagonal()]);
    let first = view.get();
    fixture.frame(vec![diagonal()]);
    assert_eq!(read.get(), 2, "the canvas receives both horizontal shares");
    assert!(view.get().center.x > first.center.x, "a rejected claim leaves later horizontal panning enabled");
}

#[trial]
fn a_canvas_can_mark_the_horizontal_share_of_a_nested_scrollers_gesture_modal() {
    let view = Rc::new(Cell::new(CanvasView::new(egui::Rect::ZERO, Point::new(2000.0, 2000.0), 1.0)));
    let read = Rc::new(Cell::new(0_u32));
    let (shown, reads) = (Rc::clone(&view), Rc::clone(&read));
    let mut fixture = Fixture::new(move |ui| {
        let mut given = shown.get();
        given.rect = ui.available_rect_before_wrap();
        let canvas = Canvas::new("Document").document(Size::new(4000.0, 4000.0)).view(given).show(ui, |ui, body| {
            let scroller = egui::Id::unique("modal_nested_wheel_scroller");
            let rect = egui::Rect::from_center_size(given.rect.center(), Vec2::splat(200.0));
            craft_ui::testing::wheel::register(ui.ctx(), craft_behavior::WheelTaker::new(scroller, rect).vertical(true).scrolls(true));
            if let Some(space) = canvas_space(&body.env)
                && let Some(wheel) = space.wheel()
            {
                let vertical = craft_ui::testing::wheel::take_share(ui.ctx(), scroller).expect("the nested scroller receives vertical motion");
                assert!(wheel.scroll.x != 0.0 && wheel.scroll.y == 0.0);
                assert!(vertical.scroll.y != 0.0 && vertical.scroll.x == 0.0);
                assert_eq!(wheel.modal, reads.get() == 1, "only the rest of the marked gesture is modal");
                assert_eq!(vertical.modal, wheel.modal, "both shares carry the gesture's modal mark");
                assert!(!space.claim_wheel(ui.ctx(), Vec2::ZERO), "marking does not let the canvas claim the gesture");
                assert!(craft_ui::runtime::wheel::claim_token(ui.ctx(), scroller).is_some(), "the nested scroller owns the gesture");
                if reads.get() == 0 {
                    space.mark_wheel_modal(ui.ctx());
                }
                reads.set(reads.get() + 1);
            }
        });
        shown.set(canvas.output.view.unwrap_or(given));
    });
    fixture.settle();
    fixture.frame(vec![pointer::moved(view.get().rect.center())]);
    let diagonal = || egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: Vec2::new(-20.0, -30.0),
        phase: TouchPhase::Move,
        modifiers: egui::Modifiers::NONE,
        source: egui::MouseWheelSource::Wheel,
    };
    fixture.frame(vec![diagonal()]);
    fixture.frame(vec![diagonal()]);
    assert_eq!(read.get(), 2, "the canvas receives both horizontal shares");
    fixture.advance(craft_behavior::GESTURE_GAP);
    fixture.frame(vec![diagonal()]);
    assert_eq!(read.get(), 3, "a new gesture starts without the modal mark");
}

#[trial]
fn marking_an_old_value_controls_end_does_not_mark_the_new_gesture_modal() {
    for timed_out in [false, true] {
        let value = egui::Id::unique("ending value control");
        let scroller = egui::Id::unique("new wheel scroller");
        let value_rect = egui::Rect::from_min_size(egui::pos2(20.0, 20.0), Vec2::splat(100.0));
        let scroll_rect = egui::Rect::from_min_size(egui::pos2(200.0, 20.0), Vec2::splat(100.0));
        let ended = Cell::new(false);
        let last = Cell::new(None);
        let mut show = |ui: &mut egui::Ui| {
            craft_ui::testing::wheel::register(ui.ctx(), craft_behavior::WheelTaker::new(value, value_rect).vertical(true).value(true));
            craft_ui::testing::wheel::register(ui.ctx(), craft_behavior::WheelTaker::new(scroller, scroll_rect).vertical(true).scrolls(true));
            if let Some(share) = craft_ui::testing::wheel::take_share(ui.ctx(), value)
                && share.phase == craft_behavior::WheelPhase::End
            {
                assert_eq!(share.scroll, Vec2::ZERO);
                craft_ui::runtime::wheel::mark_modal(ui.ctx(), value);
                ended.set(true);
            }
            if let Some(share) = craft_ui::testing::wheel::take_share(ui.ctx(), scroller) {
                last.set(Some(share));
            }
        };
        let mut frames = Frames::new();
        frames.still_clock();
        frames.frame(Vec::new(), &mut show);
        frames.frame(vec![pointer::moved(value_rect.center()), pointer::wheel(-30.0)], &mut show);
        assert!(!ended.get());
        assert!(last.get().is_none());
        if timed_out {
            frames.advance(craft_behavior::GESTURE_GAP);
        }
        frames.frame(vec![pointer::moved(scroll_rect.center()), pointer::wheel(-30.0)], &mut show);
        assert!(ended.get(), "the old value control receives its synthetic End");
        assert!(!last.take().expect("the new scroller receives the same pass's input").modal);
        frames.frame(vec![pointer::wheel(-30.0)], &mut show);
        assert!(!last.get().expect("the new scroller receives the next share").modal, "the old End does not mark the new gesture");
    }
}

#[trial]
fn a_non_owner_can_mark_a_gesture_modal_only_during_the_pass_that_shared_it() {
    for device_end in [false, true] {
        for during_pass in [false, true] {
            for mark_owner in [false, true] {
                let horizontal = egui::Id::unique("horizontal modal recipient");
                let scroller = egui::Id::unique("vertical modal owner");
                let mark = if mark_owner { scroller } else { horizontal };
                let rect = egui::Rect::from_min_size(egui::pos2(20.0, 20.0), Vec2::splat(200.0));
                let marking = Cell::new(false);
                let last = Cell::new(None);
                let mut show = |ui: &mut egui::Ui| {
                    craft_ui::testing::wheel::register(ui.ctx(), craft_behavior::WheelTaker::new(horizontal, rect).horizontal(true));
                    craft_ui::testing::wheel::register(ui.ctx(), craft_behavior::WheelTaker::new(scroller, rect).vertical(true).scrolls(true));
                    if let Some(share) = craft_ui::testing::wheel::take_share(ui.ctx(), horizontal) {
                        let vertical = craft_ui::testing::wheel::take_share(ui.ctx(), scroller).expect("the scroller receives vertical motion");
                        assert!(share.scroll.x != 0.0 && share.scroll.y == 0.0);
                        assert!(vertical.scroll.y != 0.0 && vertical.scroll.x == 0.0);
                        assert_eq!(share.modal, vertical.modal);
                        assert!(craft_ui::runtime::wheel::claim_token(ui.ctx(), scroller).is_some(), "the scroller owns the gesture");
                        last.set(Some(share));
                        if marking.get() {
                            craft_ui::runtime::wheel::mark_modal(ui.ctx(), mark);
                        }
                    }
                };
                let event = |phase, source| egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: Vec2::new(-20.0, -30.0),
                    phase,
                    modifiers: egui::Modifiers::NONE,
                    source,
                };
                let mut frames = Frames::new();
                frames.still_clock();
                frames.frame(Vec::new(), &mut show);
                frames.frame(vec![pointer::moved(rect.center()), event(TouchPhase::Move, egui::MouseWheelSource::Trackpad)], &mut show);
                assert!(!last.take().expect("the initial diagonal share").modal);
                marking.set(during_pass);
                let phase = if device_end { TouchPhase::End } else { TouchPhase::Move };
                frames.frame(vec![event(phase, egui::MouseWheelSource::Trackpad)], &mut show);
                let shared = last.take().expect("the share in the marked pass");
                assert!(!shared.modal);
                if device_end {
                    assert_eq!(shared.phase, craft_behavior::WheelPhase::End);
                }
                assert!(craft_ui::runtime::frame::running(&frames.ctx).is_none(), "the UI pass has returned");
                if !during_pass {
                    craft_ui::runtime::wheel::mark_modal(&frames.ctx, mark);
                }
                marking.set(false);
                let source = if device_end { egui::MouseWheelSource::Momentum } else { egui::MouseWheelSource::Trackpad };
                frames.frame(vec![event(TouchPhase::Move, source)], &mut show);
                assert_eq!(
                    last.get().expect("the next share of the gesture").modal,
                    during_pass || mark_owner,
                    "device End {device_end}, during pass {during_pass}, owner {mark_owner}"
                );
            }
        }
    }
}

/// A body that first claims the device End stops the canvas glide after the gesture closes.
#[trial]
fn claiming_the_device_end_stops_the_canvas_glide() {
    for claim_end in [false, true] {
        let mut options = NavigationOptions::default();
        options.touchpad_glide = true;
        let view = Rc::new(Cell::new(CanvasView::new(egui::Rect::ZERO, Point::new(2000.0, 2000.0), 1.0)));
        let claimed = Rc::new(Cell::new(false));
        let (shown, claims) = (Rc::clone(&view), Rc::clone(&claimed));
        let mut fixture = Fixture::new(move |ui| {
            let mut given = shown.get();
            given.rect = ui.available_rect_before_wrap();
            let canvas = Canvas::new("Document").document(Size::new(4000.0, 4000.0)).navigation(options).view(given).show(ui, |ui, body| {
                if claim_end
                    && let Some(space) = canvas_space(&body.env)
                    && space.wheel().is_some_and(|wheel| wheel.phase == craft_behavior::WheelPhase::End)
                {
                    space.claim_wheel(ui.ctx(), Vec2::ZERO);
                    claims.set(true);
                }
            });
            shown.set(canvas.output.view.unwrap_or(given));
        });
        fixture.settle();
        fixture.frame(vec![pointer::moved(view.get().rect.center())]);
        let event = |phase, dy| egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: Vec2::new(0.0, dy),
            phase,
            modifiers: egui::Modifiers::NONE,
            source: egui::MouseWheelSource::Trackpad,
        };
        fixture.frame(vec![event(TouchPhase::Start, -30.0)]);
        for _ in 0..4 {
            fixture.frame(vec![event(TouchPhase::Move, -30.0)]);
        }
        fixture.frame(vec![event(TouchPhase::End, 0.0)]);
        assert_eq!(claimed.get(), claim_end, "the body claims only the device End");
        let lifted = view.get();
        fixture.idle(5);
        let after = view.get();
        if claim_end {
            assert!((after.center.y - lifted.center.y).abs() < 1e-3, "the claimed End left a glide: {lifted:?} -> {after:?}");
        } else {
            assert!(after.center.y > lifted.center.y + 1.0, "precondition: the unclaimed End starts a glide");
        }
    }
}

/// A fresh notch and its eased tail move the view after the body claims the previous device End.
#[trial]
fn a_fresh_notch_eases_after_a_claimed_device_end() {
    for zoom in [false, true] {
        let mut options = NavigationOptions::default();
        options.eased_wheel = true;
        options.eased_wheel_zoom = true;
        options.touchpad_glide = true;
        options.wheel = WheelScheme::Acrobat;
        let view = Rc::new(Cell::new(CanvasView::new(egui::Rect::ZERO, Point::new(2000.0, 2000.0), 1.0)));
        let shown = Rc::clone(&view);
        let mut fixture = Fixture::new(move |ui| {
            let mut given = shown.get();
            given.rect = ui.available_rect_before_wrap();
            let canvas = Canvas::new("Document").document(Size::new(4000.0, 4000.0)).navigation(options).view(given).show(ui, |ui, body| {
                if let Some(space) = canvas_space(&body.env)
                    && space.wheel().is_some_and(|wheel| wheel.phase == craft_behavior::WheelPhase::End)
                {
                    space.claim_wheel(ui.ctx(), Vec2::ZERO);
                }
            });
            shown.set(canvas.output.view.unwrap_or(given));
        });
        fixture.settle();
        fixture.frame(vec![pointer::moved(view.get().rect.center())]);
        let swipe = |phase, dy| egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: Vec2::new(0.0, dy),
            phase,
            modifiers: egui::Modifiers::NONE,
            source: egui::MouseWheelSource::Trackpad,
        };
        fixture.frame(vec![swipe(TouchPhase::Start, -30.0)]);
        fixture.frame(vec![swipe(TouchPhase::End, 0.0)]);
        let before = view.get();
        fixture.frame(vec![egui::Event::MouseWheel {
            unit: if zoom { egui::MouseWheelUnit::Point } else { egui::MouseWheelUnit::Line },
            delta: Vec2::new(0.0, if zoom { -60.0 } else { -1.0 }),
            phase: TouchPhase::Move,
            modifiers: if zoom { egui::Modifiers::COMMAND } else { egui::Modifiers::NONE },
            source: egui::MouseWheelSource::Wheel,
        }]);
        let first = view.get();
        fixture.idle(5);
        let after = view.get();
        if zoom {
            assert!(
                first.zoom < before.zoom && after.zoom < first.zoom,
                "the fresh zoom notch and its tail move the view: {before:?} -> {first:?} -> {after:?}"
            );
        } else {
            assert!(
                first.center.y > before.center.y && after.center.y > first.center.y,
                "the fresh scroll notch and its tail move the view: {before:?} -> {first:?} -> {after:?}"
            );
        }
    }
}

/// A partial zoom notch from a claimed gesture does not combine with the next gesture's first half notch.
#[trial]
fn claiming_a_gesture_clears_its_partial_zoom_notch() {
    let mut options = NavigationOptions::default();
    options.wheel = WheelScheme::Zoom;
    let view = Rc::new(Cell::new(CanvasView::new(egui::Rect::ZERO, Point::new(2000.0, 2000.0), 1.0)));
    let claim = Rc::new(Cell::new(true));
    let (shown, claiming) = (Rc::clone(&view), Rc::clone(&claim));
    let mut fixture = Fixture::new(move |ui| {
        let mut given = shown.get();
        given.rect = ui.available_rect_before_wrap();
        let canvas = Canvas::new("Document").document(Size::new(4000.0, 4000.0)).navigation(options).view(given).show(ui, |ui, body| {
            if let Some(space) = canvas_space(&body.env)
                && space.wheel().is_some()
                && claiming.replace(false)
            {
                space.claim_wheel(ui.ctx(), Vec2::ZERO);
            }
        });
        shown.set(canvas.output.view.unwrap_or(given));
    });
    fixture.settle();
    fixture.frame(vec![pointer::moved(view.get().rect.center())]);
    let half = || egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Line,
        delta: Vec2::new(0.0, 0.5),
        phase: TouchPhase::Move,
        modifiers: egui::Modifiers::SHIFT,
        source: egui::MouseWheelSource::Wheel,
    };
    let before = view.get().zoom;
    fixture.frame(vec![half()]);
    assert!(!claim.get(), "the body claimed the first half notch");
    assert_eq!(view.get().zoom, before, "a half notch does not zoom");
    fixture.frame(vec![egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: Vec2::ZERO,
        phase: TouchPhase::End,
        modifiers: egui::Modifiers::NONE,
        source: egui::MouseWheelSource::Trackpad,
    }]);
    fixture.frame(vec![half()]);
    assert_eq!(view.get().zoom, before, "the new gesture has only half a notch");
    fixture.frame(vec![half()]);
    assert!(view.get().zoom > before, "the new gesture's two half notches complete a rung");
}

#[trial]
fn a_claimed_swipes_samples_do_not_glide_after_a_coalesced_start() {
    let mut options = NavigationOptions::default();
    options.touchpad_glide = true;
    let view = Rc::new(Cell::new(CanvasView::new(egui::Rect::ZERO, Point::new(2000.0, 2000.0), 1.0)));
    let claim = Rc::new(Cell::new(false));
    let last = Rc::new(Cell::new(None));
    let (shown, claiming, shares) = (Rc::clone(&view), Rc::clone(&claim), Rc::clone(&last));
    let mut fixture = Fixture::new(move |ui| {
        let mut given = shown.get();
        given.rect = ui.available_rect_before_wrap();
        let canvas = Canvas::new("Document").document(Size::new(4000.0, 4000.0)).navigation(options).view(given).show(ui, |ui, body| {
            if let Some(space) = canvas_space(&body.env)
                && let Some(wheel) = space.wheel()
            {
                shares.set(Some(wheel));
                if claiming.get() {
                    assert!(space.claim_wheel(ui.ctx(), Vec2::ZERO));
                }
            }
        });
        shown.set(canvas.output.view.unwrap_or(given));
    });
    fixture.settle();
    fixture.frame(vec![pointer::moved(view.get().rect.center())]);
    let event = |phase, dy| egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: Vec2::new(0.0, dy),
        phase,
        modifiers: egui::Modifiers::NONE,
        source: egui::MouseWheelSource::Trackpad,
    };
    fixture.frame(vec![event(TouchPhase::Start, -30.0)]);
    claim.set(true);
    fixture.frame(vec![event(TouchPhase::Move, -30.0)]);
    fixture.frame(vec![event(TouchPhase::End, 0.0)]);
    assert!(last.get().expect("the claimed End").claimed);

    claim.set(false);
    fixture.frame(vec![event(TouchPhase::Move, -1.0)]);
    let fresh = last.get().expect("the next swipe's Move");
    assert_eq!(fresh.phase, craft_behavior::WheelPhase::Move);
    assert!(!fresh.claimed);
    fixture.frame(vec![event(TouchPhase::End, 0.0)]);
    let lifted = view.get();
    fixture.idle(5);
    assert_eq!(view.get().center, lifted.center, "one small sample cannot start a glide");
}

#[trial]
fn a_stale_canvas_space_cannot_claim_a_wheel_share_in_a_later_pass() {
    claim_from_retained_space(false);
}

#[trial]
fn a_fresh_canvas_space_can_claim_after_a_stale_claim_is_refused() {
    claim_from_retained_space(true);
}

#[trial]
fn a_retained_canvas_space_cannot_claim_a_recreated_viewports_share_with_the_same_pass_number() {
    for claim_fresh in [false, true] {
        let viewport = egui::ViewportId::from_hash_of("canvas window");
        let retained: Cell<Option<CanvasSpace>> = Cell::new(None);
        let issued = Cell::new(None);
        let owner = egui::Id::unique("moving canvas");
        let recreated = Cell::new(false);
        let attempts = Cell::new(0);
        let last = Cell::new(None);
        let view = Cell::new(CanvasView::new(egui::Rect::ZERO, Point::new(2000.0, 2000.0), 1.0));
        let mut show = |ui: &mut egui::Ui| {
            let mut given = view.get();
            given.rect = ui.available_rect_before_wrap();
            let canvas = Canvas::new("Document").id(owner).document(Size::new(4000.0, 4000.0)).view(given).show(ui, |ui, body| {
                if let Some(space) = canvas_space(&body.env)
                    && let Some(wheel) = space.wheel()
                {
                    last.set(Some(wheel));
                    let pass = craft_ui::runtime::frame::running(ui.ctx()).expect("a running pass");
                    if !recreated.get() {
                        retained.set(Some(space));
                        issued.set(Some(pass.pass_nr));
                    } else if attempts.get() == 0 {
                        assert_eq!(pass.viewport, viewport, "the recreated viewport has the same ID");
                        assert_eq!(Some(pass.pass_nr), issued.get(), "the recreated viewport has the same pass counter");
                        assert!(!retained.get().expect("the earlier snapshot").claim_wheel(ui.ctx(), Vec2::new(0.0, -30.0)));
                        assert!(!craft_ui::runtime::wheel::claimed(ui.ctx(), owner), "the rejected claim leaves the new share unclaimed");
                        if claim_fresh {
                            assert!(space.claim_wheel(ui.ctx(), Vec2::ZERO));
                        }
                        attempts.set(attempts.get() + 1);
                    }
                }
            });
            view.set(canvas.output.view.unwrap_or(given));
        };
        let mut frames = Frames::new();
        for reopen in [false, true] {
            if reopen {
                frames.close_viewport(viewport);
                frames.frame(Vec::new(), |_| {});
                recreated.set(true);
            }
            frames.frame_in_viewport(viewport, Vec::new(), &mut show);
            frames.frame_in_viewport(viewport, Vec::new(), &mut show);
            frames.frame_in_viewport(viewport, vec![pointer::moved(view.get().rect.center())], &mut show);
            frames.frame_in_viewport(viewport, vec![pointer::wheel_lines(-1.0)], &mut show);
        }
        assert_eq!(attempts.get(), 1);
        last.set(None);
        frames.frame_in_viewport(viewport, vec![pointer::wheel(-30.0)], &mut show);
        let next = last.get().expect("the share after the claim attempt");
        assert_eq!(next.claimed, claim_fresh);
        if !claim_fresh {
            assert_eq!(next.claimed_gathered, Vec2::ZERO, "the rejected claim records no claimed motion");
        }
        assert_eq!(next.claimed_spent, Vec2::ZERO, "the rejected claim records no spent motion");
    }
}

fn claim_from_retained_space(claim_fresh: bool) {
    let view = Rc::new(Cell::new(CanvasView::new(egui::Rect::ZERO, Point::new(2000.0, 2000.0), 1.0)));
    let retained: Rc<Cell<Option<CanvasSpace>>> = Rc::new(Cell::new(None));
    let later = Rc::new(Cell::new(false));
    let read = Rc::new(Cell::new(None));
    let attempts = Rc::new(Cell::new(0));
    let (shown, saved, claiming, shares, claims) =
        (Rc::clone(&view), Rc::clone(&retained), Rc::clone(&later), Rc::clone(&read), Rc::clone(&attempts));
    let mut fixture = Fixture::new(move |ui| {
        let mut given = shown.get();
        given.rect = ui.available_rect_before_wrap();
        let canvas = Canvas::new("Document").document(Size::new(4000.0, 4000.0)).view(given).show(ui, |ui, body| {
            if let Some(space) = canvas_space(&body.env)
                && let Some(wheel) = space.wheel()
            {
                shares.set(Some(wheel));
                if claiming.get() {
                    assert!(!saved.get().expect("the earlier snapshot").claim_wheel(ui.ctx(), Vec2::ZERO));
                    if claim_fresh {
                        assert!(space.claim_wheel(ui.ctx(), Vec2::ZERO));
                    }
                    claims.set(claims.get() + 1);
                }
            }
        });
        shown.set(canvas.output.view.unwrap_or(given));
        if !claiming.get() && canvas.output.space.is_some_and(|space| space.wheel().is_some()) {
            saved.set(canvas.output.space);
        }
    });
    fixture.settle();
    fixture.frame(vec![pointer::moved(view.get().rect.center())]);
    fixture.frame(vec![pointer::wheel(-30.0)]);
    assert!(retained.get().is_some());
    later.set(true);
    fixture.frame(vec![pointer::wheel(-30.0)]);
    assert_eq!(attempts.get(), 1);
    later.set(false);
    fixture.frame(vec![pointer::wheel(-30.0)]);
    let next = read.get().expect("the share after the claim attempt");
    assert_eq!(next.claimed, claim_fresh);
    if claim_fresh {
        assert_eq!(next.claimed_gathered, next.scroll, "only the fresh snapshot's share was claimed");
    } else {
        assert_eq!(next.claimed_gathered, Vec2::ZERO, "the stale snapshot left the new share unclaimed");
    }
}

#[trial]
fn a_small_reversal_of_a_claimed_gesture_keeps_the_step_count() {
    let steps = Rc::new(Cell::new(0.0));
    let count = Rc::clone(&steps);
    let mut fixture = Fixture::new(move |ui| {
        let view = CanvasView::new(ui.available_rect_before_wrap(), Point::new(2000.0, 2000.0), 1.0);
        Canvas::new("Document").document(Size::new(4000.0, 4000.0)).view(view).show(ui, |ui, body| {
            if let Some(space) = canvas_space(&body.env)
                && let Some(wheel) = space.wheel()
            {
                let remaining = wheel.claimed_gathered.y + wheel.scroll.y - wheel.claimed_spent.y;
                let steps = (remaining / 30.0).trunc();
                if space.claim_wheel(ui.ctx(), Vec2::new(0.0, steps * 30.0)) {
                    count.set(count.get() + steps);
                }
            }
        });
    });
    fixture.settle();
    fixture.frame(vec![pointer::moved(egui::Pos2::new(200.0, 200.0))]);
    fixture.frame(vec![pointer::wheel(-30.0)]);
    assert_eq!(steps.get(), -1.0, "the first share takes one step");
    fixture.frame(vec![pointer::wheel(5.0)]);
    assert_eq!(steps.get(), -1.0, "a reversal smaller than one step leaves the count unchanged");
}
