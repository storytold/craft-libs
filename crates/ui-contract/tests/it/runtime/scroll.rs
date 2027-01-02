//! Resetting a retained body offset clears pending moves too and leaves other bodies alone.

use craft_behavior::{CanvasTransform, HitLevel, HitPriority, PartKey, Proposal, ScrollPos, Sense};
use craft_ui::contract::{
    Bind, BindMut, Common, Component, Container, ContainerProps, Cx, Lazy, MeasureCx, MemoProps, MemoView, Mount, Overlay, PartsCx, Props as _, Role,
    Scroll, Show as _, ShowContainer as _, Sizing, THUMB, reset_scroll, scroll_position, scroll_step,
};
use craft_ui::runtime::focus::{FocusTarget, request};
use craft_ui::style::StyleCx;
use craft_ui::testing::contract::take_reveal;
use craft_ui::testing::focus::{AccessActionKind, access_request, is_focused, key_release};
use craft_ui::testing::layout::{Block, in_region};
use craft_ui::testing::{Fixture, Frames, MemoRun, input, is_measuring, last_frame_memo_runs, last_pass_memo_runs, pointer, trial};
use craft_ui_test_kit::body::Slab;
use craft_ui_test_kit::contract::{PlainStyle, Probe, Seen};
use craft_ui_test_kit::windows::Windows;
use egui::{Id, Key, Modifiers, Pos2, Rect, Response, Ui, Vec2, ViewportId, vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

fn body(ui: &mut Ui, id: Id) {
    in_region(ui, Rect::from_min_size(Pos2::new(10.0, 10.0), vec2(300.0, 200.0)), |ui| {
        Slab::new(ContainerProps::new().scroll(Scroll::vertical())).id(id).show(ui, |ui, _| {
            for _ in 0..40 {
                Block::new(vec2(100.0, 20.0)).show(ui);
            }
        });
    });
}

#[trial]
fn resetting_from_inside_the_owning_body_survives_write_back() {
    let mut frames = Frames::new();
    let id = Id::unique("reset inside owner");
    let armed = Cell::new(false);
    let mut show = |ui: &mut Ui| {
        in_region(ui, Rect::from_min_size(Pos2::new(10.0, 10.0), vec2(300.0, 200.0)), |ui| {
            Slab::new(ContainerProps::new().scroll(Scroll::vertical())).id(id).show(ui, |ui, _| {
                for _ in 0..40 {
                    Block::new(vec2(100.0, 20.0)).show(ui);
                }
                if !ui.is_sizing_pass() && armed.replace(false) {
                    reset_scroll(ui.ctx(), id);
                }
            });
        });
    };
    frames.idle(3, &mut show);
    frames.frame(vec![pointer::moved(Pos2::new(100.0, 100.0))], &mut show);
    frames.frame(vec![pointer::wheel(-80.0)], &mut show);
    assert!(scroll_position(&frames.ctx, id).y > 0.0, "the body starts scrolled");
    armed.set(true);
    frames.idle(1, &mut show);
    assert!(!armed.get(), "the real body invoked the reset");
    assert_eq!(scroll_position(&frames.ctx, id), ScrollPos::default(), "the owning stage cannot restore the old offset");
    frames.idle(3, &mut show);
    assert_eq!(scroll_position(&frames.ctx, id), ScrollPos::default(), "the reset survives later layouts");
    frames.frame(vec![pointer::wheel(-80.0)], &mut show);
    assert!(scroll_position(&frames.ctx, id).y > 0.0, "later input can scroll the body again");
}

#[trial]
fn a_measuring_body_cannot_reset_saved_scrolling() {
    let mut frames = Frames::new();
    let owner = Id::unique("saved body offset");
    let probe = Id::unique("body measurement");
    let measure = Cell::new(false);
    let measured = Cell::new(false);
    let mut show = |ui: &mut Ui| {
        if measure.get() {
            Slab::new(ContainerProps::new()).id(probe).measure_in(ui, Proposal::Ideal, |ui, _| {
                measured.set(true);
                reset_scroll(ui.ctx(), owner);
            });
        }
        body(ui, owner);
    };
    frames.idle(3, &mut show);
    frames.frame(vec![pointer::moved(Pos2::new(100.0, 100.0)), pointer::wheel(-80.0)], &mut show);
    let offset = scroll_position(&frames.ctx, owner);
    assert!(offset.y > 0.0, "the body starts scrolled");
    measure.set(true);
    frames.idle(1, &mut show);
    assert!(measured.get(), "the sizing run invoked the reset");
    assert_eq!(scroll_position(&frames.ctx, owner), offset, "the sizing run leaves the saved position intact");
}

#[trial]
fn resetting_before_body_layout_cancels_its_pending_wheel_share() {
    let mut frames = Frames::new();
    let owner = Id::unique("reset before wheel scroll");
    let other = Id::unique("another scroll owner");
    let reset = Cell::new(None);
    let mut show = |ui: &mut Ui| {
        if let Some(id) = reset.take() {
            reset_scroll(ui.ctx(), id);
        }
        body(ui, owner);
    };
    frames.idle(3, &mut show);
    frames.frame(vec![pointer::moved(Pos2::new(100.0, 100.0))], &mut show);
    frames.frame(vec![pointer::wheel(-80.0)], &mut show);
    assert!(scroll_position(&frames.ctx, owner).y > 0.0, "the wheel scrolls the body before the reset");

    reset.set(Some(owner));
    frames.frame(vec![pointer::wheel(-80.0)], &mut show);
    assert!(reset.get().is_none(), "the frame invoked the reset");
    assert_eq!(scroll_position(&frames.ctx, owner), ScrollPos::default(), "the pending wheel share cannot scroll past the reset");

    frames.frame(vec![pointer::moved(Pos2::new(400.0, 100.0)), pointer::wheel(-80.0)], &mut show);
    assert_eq!(scroll_position(&frames.ctx, owner), ScrollPos::default(), "the old gesture cannot scroll the reset body from outside");

    reset.set(Some(other));
    frames.frame(vec![pointer::moved(Pos2::new(100.0, 100.0)), pointer::wheel(-80.0)], &mut show);
    assert!(scroll_position(&frames.ctx, owner).y > 0.0, "resetting another owner preserves the later wheel event");
}

#[trial]
fn resetting_from_the_end_allows_the_next_wheel_event() {
    let mut frames = Frames::new();
    let owner = Id::unique("reset body at its scroll end");
    let mut show = |ui: &mut Ui| body(ui, owner);
    frames.idle(3, &mut show);
    frames.frame(vec![pointer::moved(Pos2::new(100.0, 100.0))], &mut show);
    frames.frame(vec![pointer::wheel(-10_000.0)], &mut show);
    frames.idle(2, &mut show);
    assert!(scroll_position(&frames.ctx, owner).y > 80.0, "the body starts at the end");

    reset_scroll(&frames.ctx, owner);
    frames.frame(vec![pointer::wheel(-80.0)], &mut show);
    assert_eq!(scroll_position(&frames.ctx, owner).y, 80.0, "the first wheel event uses room at the reset offset");
}

#[trial]
fn resetting_before_body_layout_cancels_its_pending_access_scroll() {
    let mut frames = Frames::new();
    let owner = Id::unique("reset before access scroll");
    let other = Id::unique("another access scroll owner");
    let reset = Cell::new(None);
    let mut show = |ui: &mut Ui| {
        if let Some(id) = reset.take() {
            reset_scroll(ui.ctx(), id);
        }
        body(ui, owner);
    };
    frames.idle(3, &mut show);
    frames.frame(vec![access_request(AccessActionKind::ScrollDown, owner)], &mut show);
    assert!(scroll_position(&frames.ctx, owner).y > 0.0, "the access action scrolls before reset");

    reset.set(Some(owner));
    frames.frame(vec![access_request(AccessActionKind::ScrollDown, owner)], &mut show);
    assert_eq!(scroll_position(&frames.ctx, owner), ScrollPos::default(), "the routed access action cannot scroll past the reset");

    reset.set(Some(other));
    frames.frame(vec![access_request(AccessActionKind::ScrollDown, owner)], &mut show);
    assert!(scroll_position(&frames.ctx, owner).y > 0.0, "resetting another owner preserves a later access action");
}

#[trial]
fn resetting_inside_a_body_cancels_an_access_scroll_from_its_old_offset() {
    let mut frames = Frames::new();
    let owner = Id::unique("reset inside access scroll");
    let armed = Cell::new(false);
    let width = Cell::new(300.0);
    let mut show = |ui: &mut Ui| {
        in_region(ui, Rect::from_min_size(Pos2::new(10.0, 10.0), vec2(width.get(), 200.0)), |ui| {
            let props = ContainerProps::new().scroll(Scroll::vertical());
            ResettableBody { common: Common::default(), props, armed: &armed }.id(owner).show(ui, |ui, _| {
                for _ in 0..40 {
                    Block::new(vec2(100.0, 20.0)).show(ui);
                }
            });
        });
    };
    frames.idle(3, &mut show);
    frames.frame(vec![access_request(AccessActionKind::ScrollDown, owner)], &mut show);
    assert!(scroll_position(&frames.ctx, owner).y > 0.0, "the access action scrolls before reset");
    width.set(320.0);
    armed.set(true);
    frames.frame(vec![access_request(AccessActionKind::ScrollDown, owner)], &mut show);
    assert!(!armed.get(), "the body invoked the reset during the access action");
    assert_eq!(scroll_position(&frames.ctx, owner), ScrollPos::default(), "the action cannot restore the superseded offset");
    frames.idle(3, &mut show);
    assert_eq!(scroll_position(&frames.ctx, owner), ScrollPos::default(), "the reset survives later layouts");
    frames.frame(vec![access_request(AccessActionKind::ScrollDown, owner)], &mut show);
    assert!(scroll_position(&frames.ctx, owner).y > 0.0, "later access actions can scroll again");
}

#[derive(Component)]
#[component(container)]
struct ResettableBody<'a> {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
    armed: &'a Cell<bool>,
}

impl Component for ResettableBody<'_> {
    const ROLE: Role = Role::GROUP;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: ResettableBodyStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        if !is_measuring(&cx.ctx) && self.armed.replace(false) {
            reset_scroll(&cx.ctx, cx.id);
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

impl Container for ResettableBody<'_> {}

#[trial]
fn resetting_an_end_anchored_body_stops_following_content() {
    for inside in [false, true] {
        let mut frames = Frames::new();
        let id = Id::unique("reset end anchor");
        let armed = Cell::new(false);
        let rows = Cell::new(40);
        let mut show = |ui: &mut Ui| {
            in_region(ui, Rect::from_min_size(Pos2::new(10.0, 10.0), vec2(300.0, 200.0)), |ui| {
                Slab::new(ContainerProps::new().scroll(Scroll::vertical().anchored_end())).id(id).show(ui, |ui, _| {
                    for _ in 0..rows.get() {
                        Block::new(vec2(100.0, 20.0)).show(ui);
                    }
                    if !ui.is_sizing_pass() && armed.replace(false) {
                        reset_scroll(ui.ctx(), id);
                    }
                });
            });
        };
        frames.idle(3, &mut show);
        let old_end = scroll_position(&frames.ctx, id).y;
        assert!(old_end > 0.0, "overflow initially follows the end");
        rows.set(60);
        frames.idle(3, &mut show);
        assert!(scroll_position(&frames.ctx, id).y > old_end, "growing content follows the end before reset");
        if inside {
            armed.set(true);
        } else {
            reset_scroll(&frames.ctx, id);
        }
        frames.idle(3, &mut show);
        assert_eq!(scroll_position(&frames.ctx, id), ScrollPos::default(), "reset stays at the top despite the end anchor");
        rows.set(80);
        frames.idle(3, &mut show);
        assert_eq!(scroll_position(&frames.ctx, id), ScrollPos::default(), "later growth cannot re-enable following");
    }
}

#[trial]
fn resetting_before_opening_an_end_anchored_layer_starts_it_at_the_top() {
    for reset in [false, true] {
        let mut frames = Frames::new();
        let id = Id::unique(("end-anchored layer", reset));
        if reset {
            reset_scroll(&frames.ctx, id);
        }
        let bounds = Rect::from_min_size(Pos2::new(10.0, 10.0), vec2(300.0, 200.0));
        frames.idle(3, |ui| {
            let props = ContainerProps::new()
                .mount(Mount::Layer(Overlay::floating().bounds(bounds)))
                .sizing(Sizing::Content)
                .scroll(Scroll::vertical().anchored_end());
            Slab::new(props).id(id).show(ui, |ui, _| {
                Block::new(vec2(100.0, 800.0)).show(ui);
            });
        });
        let offset = scroll_position(&frames.ctx, id);
        if reset {
            assert_eq!(offset, ScrollPos::default(), "the explicit reset starts the layer at the top");
        } else {
            assert!(offset.y > 0.0, "the layer follows the end when there is no reset");
        }
    }
}

#[derive(Component)]
#[component(container)]
struct ScrollLayer<'a> {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
    open: Bind<'a, bool>,
}

impl Component for ScrollLayer<'_> {
    const ROLE: Role = Role::GROUP;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: ScrollLayerStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

impl Container for ScrollLayer<'_> {
    fn open(&mut self) -> Option<BindMut<'_, bool>> {
        Some(self.open.reborrow())
    }
}

#[trial]
fn resetting_an_exiting_end_anchored_layer_starts_it_at_the_top_when_reopened() {
    let mut frames = Frames::new();
    let id = Id::unique("reset exiting end-anchored layer");
    let bounds = Rect::from_min_size(Pos2::new(10.0, 10.0), vec2(300.0, 200.0));
    let open = Cell::new(true);
    let exiting = Cell::new(false);
    let mut show = |ui: &mut Ui| {
        let props = ContainerProps::new()
            .mount(Mount::Layer(Overlay::floating().bounds(bounds)))
            .sizing(Sizing::Content)
            .scroll(Scroll::vertical().anchored_end());
        ScrollLayer { common: Common::new(), props, open: Bind::given(open.get()) }.id(id).show(ui, |ui, _| {
            if !ui.is_sizing_pass() {
                exiting.set(!open.get());
            }
            Block::new(vec2(100.0, 800.0)).show(ui);
        });
    };
    frames.idle(3, &mut show);
    frames.advance(1.0);
    frames.idle(1, &mut show);
    assert!(scroll_position(&frames.ctx, id).y > 0.0, "the layer starts by following the end");
    frames.still_clock();
    open.set(false);
    frames.idle(1, &mut show);
    assert!(exiting.get(), "the layer body runs during its exit animation");
    reset_scroll(&frames.ctx, id);
    exiting.set(false);
    frames.idle(1, &mut show);
    assert!(exiting.get(), "the exiting body runs after the reset");

    open.set(true);
    frames.idle(3, &mut show);
    assert!(!exiting.get(), "the layer reopened");
    assert_eq!(scroll_position(&frames.ctx, id), ScrollPos::default(), "the reopened layer starts at the reset offset");
}

/// A layer that closes scrolled keeps its place in every frame of its fade, and opens at the top again.
#[trial]
fn a_layer_that_fades_out_keeps_its_scroll_position() {
    let mut frames = Frames::new();
    let id = Id::unique("scrolled layer that fades out");
    let bounds = Rect::from_min_size(Pos2::new(10.0, 10.0), vec2(300.0, 200.0));
    let open = Cell::new(true);
    let content = Cell::new(Rect::NOTHING);
    let mut show = |ui: &mut Ui| {
        let props = ContainerProps::new().mount(Mount::Layer(Overlay::floating().bounds(bounds))).sizing(Sizing::Content).scroll(Scroll::vertical());
        ScrollLayer { common: Common::new(), props, open: Bind::given(open.get()) }.id(id).show(ui, |ui, _| {
            let block = Block::new(vec2(100.0, 800.0)).show(ui);
            if !ui.is_sizing_pass() {
                content.set(block.rect);
            }
        });
    };
    frames.idle(3, &mut show);
    frames.advance(1.0);
    frames.idle(1, &mut show);
    assert_eq!(scroll_position(&frames.ctx, id), ScrollPos::default(), "the layer opens at the top");
    frames.frame(vec![pointer::moved(Pos2::new(content.get().center().x, bounds.center().y))], &mut show);
    frames.frame(vec![pointer::wheel(-80.0)], &mut show);
    frames.idle(3, &mut show);
    let scrolled = scroll_position(&frames.ctx, id);
    assert!(scrolled.y > 0.0, "the wheel scrolls the open layer");

    frames.still_clock();
    open.set(false);
    for frame in 1..=3 {
        content.set(Rect::NOTHING);
        frames.idle(1, &mut show);
        assert_ne!(content.get(), Rect::NOTHING, "frame {frame} of the fade still draws the body");
        assert_eq!(scroll_position(&frames.ctx, id), scrolled, "frame {frame} of the fade: the body keeps its place");
    }

    open.set(true);
    frames.idle(3, &mut show);
    assert_eq!(scroll_position(&frames.ctx, id), ScrollPos::default(), "the layer opened again starts at the top");
}

#[trial]
fn resetting_a_scroll_body_preserves_other_bodies_and_handles_an_unshown_body() {
    let mut frames = Frames::new();
    let first = Id::unique("first body");
    let second = Id::unique("second body");
    for id in [first, second] {
        frames.idle(3, |ui| body(ui, id));
        frames.frame(vec![pointer::moved(Pos2::new(100.0, 100.0))], |ui| body(ui, id));
        frames.frame(vec![pointer::wheel(-80.0)], |ui| body(ui, id));
        assert!(scroll_position(&frames.ctx, id).y > 0.0, "each body starts scrolled");
    }
    let kept = scroll_position(&frames.ctx, second);
    reset_scroll(&frames.ctx, Id::unique("unshown body"));
    assert_eq!(scroll_position(&frames.ctx, second), kept, "resetting an unshown body changes no existing offset");
    reset_scroll(&frames.ctx, first);
    frames.idle(3, |ui| body(ui, first));
    assert_eq!(scroll_position(&frames.ctx, first), ScrollPos::default(), "the reset body stays at the top");
    assert_eq!(scroll_position(&frames.ctx, second), kept, "the other body's reading position survives");
}

#[trial]
fn resetting_a_scroll_body_cancels_a_pending_access_move() {
    let mut frames = Frames::new();
    let id = Id::unique("reset pending body");
    let other = Id::unique("keep pending body");
    let mut bodies = |ui: &mut Ui| {
        body(ui, id);
        body(ui, other);
    };
    frames.idle(3, &mut bodies);
    let moved = Cell::new(false);
    frames.frame(vec![access_request(AccessActionKind::ScrollDown, id), access_request(AccessActionKind::ScrollDown, other)], |ui| {
        bodies(ui);
        if scroll_position(ui.ctx(), id).y > 0.0 {
            moved.set(true);
            let kept = scroll_position(ui.ctx(), other);
            assert!(kept.y > 0.0, "the other body also has a pending move");
            reset_scroll(ui.ctx(), id);
            assert_eq!(scroll_position(ui.ctx(), id), ScrollPos::default(), "the queued move is discarded");
            assert_eq!(scroll_position(ui.ctx(), other), kept, "the other body's pending move survives");
        }
    });
    assert!(moved.get(), "the access action queued a scroll move");
    frames.idle(3, &mut bodies);
    assert_eq!(scroll_position(&frames.ctx, id), ScrollPos::default(), "the discarded move never reappears");
    assert!(scroll_position(&frames.ctx, other).y > 0.0, "the other body's move still applies");
}

#[trial]
fn resetting_a_scroll_body_cancels_all_pending_rect_reveals_for_only_that_owner() {
    let mut frames = Frames::new();
    let id = Id::unique("reset rect reveals");
    let other = Id::unique("keep rect reveals");
    let view = Rect::from_min_size(Pos2::new(10.0, 10.0), vec2(300.0, 200.0));
    let unit = Rect::from_min_size(Pos2::new(400.0, 600.0), vec2(100.0, 20.0));
    let mut bodies = |ui: &mut Ui| {
        body(ui, id);
        body(ui, other);
    };
    frames.idle(3, &mut bodies);
    for owner in [id, other] {
        for _ in 0..2 {
            assert!(scroll_step(&frames.ctx, owner, view, &[unit], true), "an offscreen unit queues a reveal");
        }
    }
    reset_scroll(&frames.ctx, Id::unique("unshown rect owner"));
    reset_scroll(&frames.ctx, id);
    assert_eq!(take_reveal(&frames.ctx, id), None, "no rect reveal survives the reset");
    frames.idle(3, &mut bodies);
    assert_eq!(scroll_position(&frames.ctx, id), ScrollPos::default(), "the reset body stays at the top");
    assert!(scroll_position(&frames.ctx, other).y > 0.0, "the other body's queued reveal still scrolls it");
    assert!(scroll_step(&frames.ctx, id, view, &[unit], true), "a new request can follow the reset");
    frames.idle(3, &mut bodies);
    assert!(scroll_position(&frames.ctx, id).y > 0.0, "resetting cancels existing requests without blocking later ones");
}

#[trial]
fn resetting_a_scroll_body_cancels_the_pending_focus_reveal() {
    let mut frames = Frames::new();
    let owner = Id::unique("reset focused child's owner");
    let near = Id::unique("visible control");
    let far = Id::unique("offscreen control");
    let armed = Cell::new(false);
    let seen = RefCell::new(Seen::default());
    let mut show = |ui: &mut Ui| {
        if armed.replace(false) {
            reset_scroll(ui.ctx(), owner);
        }
        in_region(ui, Rect::from_min_size(Pos2::new(10.0, 10.0), vec2(300.0, 200.0)), |ui| {
            Slab::new(ContainerProps::new().scroll(Scroll::vertical())).id(owner).show(ui, |ui, _| {
                Probe::new(&seen).id(near).show(ui);
                Block::new(vec2(100.0, 600.0)).show(ui);
                Probe::new(&seen).id(far).show(ui);
            });
        });
    };
    frames.idle(3, &mut show);
    request(&frames.ctx, FocusTarget::Id(far));
    armed.set(true);
    frames.idle(3, &mut show);
    assert!(is_focused(&frames.ctx, far), "the reset preserves the focus change");
    assert_eq!(scroll_position(&frames.ctx, owner), ScrollPos::default(), "the pending focus reveal cannot undo the reset");

    request(&frames.ctx, FocusTarget::Id(near));
    frames.idle(2, &mut show);
    request(&frames.ctx, FocusTarget::Id(far));
    frames.idle(3, &mut show);
    assert!(scroll_position(&frames.ctx, owner).y > 0.0, "a later focus change can reveal the offscreen control");
}

/// A view that gets shorter scrolls the focused control back in when it was in view before. One the user scrolled out
/// of view stays there, and a view that does not change its size leaves the user's scrolling alone.
#[trial]
fn a_shorter_view_keeps_the_focused_control_in_view() {
    const TOP: Pos2 = Pos2::new(10.0, 10.0);
    enum Input {
        None,
        EarlierWheel,
        Wheel,
        Key,
        Access,
    }
    for action in [Input::None, Input::EarlierWheel, Input::Wheel, Input::Key, Input::Access] {
        let mut frames = Frames::new();
        let owner = Id::unique("resized owner");
        let control = Id::unique("focused control");
        let height = Cell::new(400.0);
        let at = Cell::new(Rect::NOTHING);
        let seen = RefCell::new(Seen::default());
        let mut show = |ui: &mut Ui| {
            in_region(ui, Rect::from_min_size(TOP, vec2(300.0, height.get())), |ui| {
                Slab::new(ContainerProps::new().sizing(Sizing::Fill).scroll(Scroll::vertical())).id(owner).show(ui, |ui, _| {
                    Block::new(vec2(100.0, 300.0)).show(ui);
                    at.set(Probe::new(&seen).id(control).show(ui).rect);
                    Block::new(vec2(100.0, 800.0)).show(ui);
                });
            });
        };
        frames.idle(3, &mut show);
        request(&frames.ctx, FocusTarget::Id(control));
        frames.idle(3, &mut show);
        assert!(is_focused(&frames.ctx, control));
        assert_eq!(scroll_position(&frames.ctx, owner), ScrollPos::default(), "the control is in view");
        if matches!(action, Input::EarlierWheel | Input::Wheel) {
            frames.frame(vec![pointer::moved(TOP + vec2(50.0, 50.0))], &mut show);
        }
        if matches!(action, Input::EarlierWheel) {
            frames.frame(vec![pointer::wheel(-500.0)], &mut show);
            frames.idle(30, &mut show);
            assert!(at.get().bottom() < TOP.y, "the wheel scrolls the focused control away: {:?}", at.get());
        }
        let before = scroll_position(&frames.ctx, owner);
        height.set(if matches!(action, Input::Access) { 120.0 } else { 200.0 });
        match action {
            Input::Wheel => {
                frames.frame(vec![pointer::wheel(-60.0)], &mut show);
            }
            Input::Key => {
                frames.frame(vec![input::key_press(Key::PageDown, Modifiers::NONE)], &mut show);
            }
            Input::Access => {
                frames.frame(vec![access_request(AccessActionKind::ScrollDown, owner)], &mut show);
            }
            _ => {}
        }
        frames.idle(30, &mut show);
        let view = Rect::from_min_size(TOP, vec2(300.0, height.get()));
        let after = scroll_position(&frames.ctx, owner);
        match action {
            Input::None => {
                assert!(view.expand(0.5).contains_rect(at.get()), "the shorter view shows the focused control: {:?}", at.get());
            }
            Input::EarlierWheel => assert_eq!(after, before, "the control the user left stays out of view"),
            Input::Wheel => assert!(after.y > before.y && at.get().top() >= view.bottom(), "the wheel wins during resize: {:?}", at.get()),
            Input::Key => {
                // The reveal alone moves the control's end to the view's end, which is less than a page.
                let reveal = f64::from(at.get().bottom() - view.bottom()) + after.y;
                let page = before.y + f64::from(view.height());
                assert!(reveal < page - 1.0, "a page moves farther than the reveal: {page} against {reveal}");
                assert!((after.y - page).abs() <= 0.5, "one page move wins during resize: {after:?}, not {page}");
            }
            Input::Access => {
                assert!((after.y - before.y - f64::from(view.height())).abs() <= 0.5, "the access action moves one page: {after:?}");
                assert!(at.get().top() >= view.bottom(), "the access action wins during resize: {:?}", at.get());
            }
        }
        assert!(is_focused(&frames.ctx, control), "the control keeps the focus");
    }
}

#[trial]
fn resizing_the_outer_view_leaves_the_inner_scroll_in_place() {
    let top = Pos2::new(10.0, 10.0);
    for event in [pointer::wheel(-150.0), input::key_press(Key::PageDown, Modifiers::NONE)] {
        let mut frames = Frames::new();
        let outer = Id::unique("resized outer body");
        let inner = Id::unique("scrolled inner body");
        let control = Id::unique("focused inner control");
        let height = Cell::new(400.0);
        let at = Cell::new(Rect::NOTHING);
        let seen = RefCell::new(Seen::default());
        let mut show = |ui: &mut Ui| {
            in_region(ui, Rect::from_min_size(top, vec2(300.0, height.get())), |ui| {
                let props = || ContainerProps::new().sizing(Sizing::Fill).scroll(Scroll::vertical());
                Slab::new(props()).id(outer).show(ui, |ui, _| {
                    let view = Rect::from_min_size(ui.available_rect_before_wrap().min, vec2(200.0, 180.0));
                    Slab::new(props()).id(inner).show_at_taking_room(ui, view, |ui, _| {
                        at.set(Probe::new(&seen).id(control).show(ui).rect);
                        Block::new(vec2(100.0, 800.0)).show(ui);
                    });
                    Block::new(vec2(100.0, 800.0)).show(ui);
                });
            });
        };
        frames.idle(3, &mut show);
        request(&frames.ctx, FocusTarget::Id(control));
        frames.idle(3, &mut show);
        assert!(is_focused(&frames.ctx, control));
        assert_eq!(scroll_position(&frames.ctx, inner), ScrollPos::default());
        frames.frame(vec![pointer::moved(top + vec2(50.0, 50.0))], &mut show);
        height.set(280.0);
        frames.frame(vec![event], &mut show);
        frames.idle(30, &mut show);
        assert!(at.get().bottom() < top.y, "the inner scroll moves the focused control out of view: {:?}", at.get());
        assert_eq!(scroll_position(&frames.ctx, outer), ScrollPos::default());
        assert!(is_focused(&frames.ctx, control));
    }
}

/// The outer view keeps the offset the wheel gives it when the inner view with the focused control gets shorter in the
/// same pass, as when the inner view keeps its height.
#[trial]
fn resizing_the_inner_view_leaves_the_outer_scroll_in_place() {
    let top = Pos2::new(10.0, 10.0);
    let offset_with = |inner_height: f32| {
        let mut frames = Frames::new();
        let outer = Id::unique("scrolled outer body");
        let inner = Id::unique("resized inner body");
        let control = Id::unique("focused inner control");
        let height = Cell::new(180.0);
        let seen = RefCell::new(Seen::default());
        let mut show = |ui: &mut Ui| {
            in_region(ui, Rect::from_min_size(top, vec2(300.0, 400.0)), |ui| {
                let props = || ContainerProps::new().sizing(Sizing::Fill).scroll(Scroll::vertical());
                Slab::new(props()).id(outer).show(ui, |ui, _| {
                    let view = Rect::from_min_size(ui.available_rect_before_wrap().min, vec2(200.0, height.get()));
                    Slab::new(props()).id(inner).show_at_taking_room(ui, view, |ui, _| {
                        Block::new(vec2(100.0, 120.0)).show(ui);
                        Probe::new(&seen).id(control).show(ui);
                        Block::new(vec2(100.0, 800.0)).show(ui);
                    });
                    Block::new(vec2(100.0, 1200.0)).show(ui);
                });
            });
        };
        frames.idle(3, &mut show);
        request(&frames.ctx, FocusTarget::Id(control));
        frames.idle(3, &mut show);
        assert!(is_focused(&frames.ctx, control));
        assert_eq!(scroll_position(&frames.ctx, outer), ScrollPos::default());
        // Beside the inner view, so the outer one takes the wheel.
        frames.frame(vec![pointer::moved(top + vec2(250.0, 50.0))], &mut show);
        height.set(inner_height);
        frames.frame(vec![pointer::wheel(-300.0)], &mut show);
        frames.idle(30, &mut show);
        assert!(is_focused(&frames.ctx, control));
        scroll_position(&frames.ctx, outer).y
    };
    let kept = offset_with(180.0);
    assert!(kept > 180.0, "the wheel scrolls the inner view out of the outer one: {kept}");
    let resized = offset_with(100.0);
    assert!((resized - kept).abs() <= 0.5, "the outer view keeps its offset: {resized} against {kept}");
}

#[trial]
fn a_shorter_transformed_view_keeps_the_focused_control_in_view() {
    let mut frames = Frames::new();
    let top = Pos2::new(10.0, 10.0);
    let owner = Id::unique("resized transformed body");
    let control = Id::unique("focused transformed control");
    let height = Cell::new(400.0);
    let at = Cell::new(Rect::NOTHING);
    let seen = RefCell::new(Seen::default());
    let mut show = |ui: &mut Ui| {
        in_region(ui, Rect::from_min_size(top, vec2(300.0, height.get())), |ui| {
            let props = ContainerProps::new().sizing(Sizing::Fill).scroll(Scroll::vertical()).transform(CanvasTransform::new(1.0, vec2(0.0, 80.0)));
            Slab::new(props).id(owner).show(ui, |ui, _| {
                Block::new(vec2(100.0, 140.0)).show(ui);
                let response = Probe::new(&seen).id(control).show(ui);
                at.set(ui.ctx().layer_transform_to_global(response.layer_id).map_or(response.rect, |transform| transform * response.rect));
                Block::new(vec2(100.0, 800.0)).show(ui);
            });
        });
    };
    frames.idle(3, &mut show);
    request(&frames.ctx, FocusTarget::Id(control));
    frames.idle(3, &mut show);
    assert!(is_focused(&frames.ctx, control));
    assert_eq!(scroll_position(&frames.ctx, owner), ScrollPos::default());
    assert!(Rect::from_min_size(top, vec2(300.0, height.get())).contains_rect(at.get()), "the taller view shows the control");
    let shorter = Rect::from_min_size(top, vec2(300.0, 200.0));
    assert!(at.get().top() > shorter.bottom(), "the transformed control starts below the shorter view");
    height.set(shorter.height());
    frames.idle(30, &mut show);
    assert!(shorter.expand(0.5).contains_rect(at.get()), "the shorter view shows the transformed control: {:?}", at.get());
    assert!(is_focused(&frames.ctx, control));
}

/// A control with a focusable edge handle below its own rect.
#[derive(craft_ui::contract::Component)]
struct EdgeHandle {
    #[common]
    common: Common,
}

const HANDLE: PartKey = PartKey::new("handle");

impl Component for EdgeHandle {
    const ROLE: Role = Role::GROUP;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: EdgeHandleStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        vec2(100.0, 20.0)
    }

    fn parts(&mut self, rect: Rect, cx: &mut PartsCx<'_, Self>) {
        let below = rect.translate(vec2(0.0, rect.height() + 4.0));
        cx.part(HANDLE, below).sense(Sense::CLICK).priority(HitPriority::new(HitLevel::Edge, 0)).focusable();
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

/// A shorter view scrolls to a focused handle beside its control as to any other focused part.
#[trial]
fn a_shorter_view_keeps_a_focused_handle_outside_its_control_in_view() {
    const TOP: Pos2 = Pos2::new(10.0, 10.0);
    const SHORT: f32 = 200.0;
    let mut frames = Frames::new();
    let (owner, control) = (Id::unique("resized body of a handle"), Id::unique("control with a handle"));
    let height = Cell::new(400.0);
    let at = Cell::new(Rect::NOTHING);
    let mut show = |ui: &mut Ui| {
        in_region(ui, Rect::from_min_size(TOP, vec2(300.0, height.get())), |ui| {
            Slab::new(ContainerProps::new().sizing(Sizing::Fill).scroll(Scroll::vertical())).id(owner).show(ui, |ui, _| {
                Block::new(vec2(100.0, 300.0)).show(ui);
                at.set(EdgeHandle { common: Common::new() }.id(control).show(ui).rect);
                Block::new(vec2(100.0, 800.0)).show(ui);
            });
        });
    };
    frames.idle(3, &mut show);
    request(&frames.ctx, FocusTarget::Part(control, HANDLE.into()));
    frames.idle(3, &mut show);
    assert!(is_focused(&frames.ctx, control), "the handle has the focus");
    assert_eq!(scroll_position(&frames.ctx, owner), ScrollPos::default(), "the handle is in view");
    height.set(SHORT);
    frames.idle(30, &mut show);
    let handle = at.get().translate(vec2(0.0, at.get().height() + 4.0));
    let view = Rect::from_min_size(TOP, vec2(300.0, SHORT));
    assert!(view.expand(0.5).contains_rect(handle), "the shorter view shows the handle: {handle:?}");
}

/// The control may sit in a transformed container inside the scroll body, at any depth, whether or not the transform
/// moves anything.
#[trial]
fn a_shorter_view_keeps_a_focused_control_of_a_transformed_child_in_view() {
    let top = Pos2::new(10.0, 10.0);
    let still = CanvasTransform::new(1.0, vec2(0.0, 0.0));
    for (outer, inner) in [(still, still), (CanvasTransform::new(1.0, vec2(0.0, 10.0)), CanvasTransform::new(0.5, vec2(0.0, 4.0)))] {
        let what = format!("{outer:?} around {inner:?}");
        let mut frames = Frames::new();
        let owner = Id::unique("resized body around a transformed one");
        let control = Id::unique("control of a transformed child");
        let height = Cell::new(400.0);
        let at = Cell::new(Rect::NOTHING);
        let seen = RefCell::new(Seen::default());
        let mut show = |ui: &mut Ui| {
            in_region(ui, Rect::from_min_size(top, vec2(300.0, height.get())), |ui| {
                Slab::new(ContainerProps::new().sizing(Sizing::Fill).scroll(Scroll::vertical())).id(owner).show(ui, |ui, _| {
                    Block::new(vec2(100.0, 250.0)).show(ui);
                    Slab::new(ContainerProps::new().transform(outer)).show(ui, |ui, _| {
                        Slab::new(ContainerProps::new().transform(inner)).show(ui, |ui, _| {
                            let response = Probe::new(&seen).id(control).show(ui);
                            let to_screen = ui.ctx().layer_transform_to_global(response.layer_id);
                            at.set(to_screen.map_or(response.rect, |transform| transform * response.rect));
                            Block::new(vec2(100.0, 40.0)).show(ui);
                        });
                    });
                    Block::new(vec2(100.0, 800.0)).show(ui);
                });
            });
        };
        frames.idle(3, &mut show);
        request(&frames.ctx, FocusTarget::Id(control));
        frames.idle(3, &mut show);
        assert!(is_focused(&frames.ctx, control), "{what}");
        assert_eq!(scroll_position(&frames.ctx, owner), ScrollPos::default(), "{what}: the control is in view");
        let shorter = Rect::from_min_size(top, vec2(300.0, 150.0));
        assert!(at.get().top() > shorter.bottom(), "{what}: the control starts below the shorter view: {:?}", at.get());
        height.set(shorter.height());
        frames.idle(30, &mut show);
        assert!(shorter.expand(0.5).contains_rect(at.get()), "{what}: the shorter view shows the control: {:?}", at.get());
        assert!(is_focused(&frames.ctx, control), "{what}");
    }
}

#[derive(Clone, Copy, MemoProps)]
struct HeldControl {
    control: Id,
}

fn held_control(props: &mut HeldControl, ui: &mut Ui) -> Rect {
    Probe::new(&RefCell::new(Seen::default())).id(props.control).show(ui).rect
}

/// A focused control in a memoized view that nothing else reruns is scrolled back in too.
#[trial]
fn a_shorter_view_keeps_a_memoized_focused_control_in_view() {
    let top = Pos2::new(10.0, 10.0);
    let mut frames = Frames::new();
    let owner = Id::unique("resized owner of a memoized view");
    let control = Id::unique("memoized focused control");
    let height = Cell::new(400.0);
    let mut show = |ui: &mut Ui| {
        in_region(ui, Rect::from_min_size(top, vec2(300.0, height.get())), |ui| {
            Slab::new(ContainerProps::new().sizing(Sizing::Fill).scroll(Scroll::vertical())).id(owner).show(ui, |ui, _| {
                Block::new(vec2(100.0, 300.0)).show(ui);
                MemoView::new("held", HeldControl { control }, held_control).show(ui);
                Block::new(vec2(100.0, 800.0)).show(ui);
            });
        });
    };
    frames.idle(3, &mut show);
    request(&frames.ctx, FocusTarget::Id(control));
    frames.idle(10, &mut show);
    assert_eq!(scroll_position(&frames.ctx, owner), ScrollPos::default(), "the control is in view");
    height.set(200.0);
    frames.idle(30, &mut show);
    assert!(scroll_position(&frames.ctx, owner).y > 0.0, "the shorter view scrolls to the control");
    assert!(is_focused(&frames.ctx, control));
}

/// The place of the bodies the tests below show.
const VIEW: Rect = Rect::from_min_max(Pos2::new(10.0, 10.0), Pos2::new(310.0, 210.0));

/// A scrolling body with a scrolling body below its view, whose last control is below its own view.
struct Nested {
    frames: Frames,
    outer: Id,
    inner: Id,
    near: Id,
    far: Id,
    seen: RefCell<Seen>,
}

impl Nested {
    fn new() -> Self {
        let ids = ["nested outer body", "nested inner body", "nested near control", "nested far control"];
        let [outer, inner, near, far] = ids.map(Id::unique);
        let mut nested = Nested { frames: Frames::new(), outer, inner, near, far, seen: RefCell::default() };
        nested.frame(vec![], |_, _| {});
        nested.settle();
        nested
    }

    /// One frame, which calls `then` with whether the bodies are still to come: before and after them.
    fn frame(&mut self, events: Vec<egui::Event>, then: impl Fn(&mut Ui, bool)) {
        let Nested { frames, outer, inner, near, far, seen } = self;
        frames.frame(events, |ui| {
            then(ui, true);
            in_region(ui, VIEW, |ui| {
                Slab::new(ContainerProps::new().scroll(Scroll::vertical())).id(*outer).show(ui, |ui, _| {
                    Probe::new(seen).id(*near).show(ui);
                    Block::new(vec2(100.0, 400.0)).show(ui);
                    Slab::new(ContainerProps::new().scroll(Scroll::vertical()).room_height(120.0)).id(*inner).show(ui, |ui, _| {
                        Block::new(vec2(100.0, 400.0)).show(ui);
                        Probe::new(seen).id(*far).show(ui);
                    });
                    Block::new(vec2(100.0, 400.0)).show(ui);
                });
            });
            then(ui, false);
        });
    }

    fn settle(&mut self) {
        for _ in 0..4 {
            self.frame(vec![], |_, _| {});
        }
    }

    /// The offsets of the outer and the inner body.
    fn offsets(&self) -> (f64, f64) {
        (scroll_position(&self.frames.ctx, self.outer).y, scroll_position(&self.frames.ctx, self.inner).y)
    }
}

/// A request to show a control two scroll bodies deep reaches the outer body a pass after the inner one, and a reset of
/// the outer body in the pass of the request drops it there: the inner body shows the control and the outer one stays
/// at the top, with the reset before the bodies or after them.
#[trial]
fn resetting_an_outer_body_drops_a_reveal_on_its_way_through_the_body_inside() {
    for by_focus in [false, true] {
        for before in [None, Some(true), Some(false)] {
            let mut nested = Nested::new();
            let (outer, far) = (nested.outer, nested.far);
            let events = if by_focus {
                request(&nested.frames.ctx, FocusTarget::Id(far));
                vec![]
            } else {
                vec![access_request(AccessActionKind::ScrollIntoView, far)]
            };
            // The reset is made in the pass of the request alone, not in the frame's passes after it.
            let reset = Cell::new(before);
            nested.frame(events, |ui, now| {
                if reset.get() == Some(now) {
                    reset.set(None);
                    reset_scroll(ui.ctx(), outer);
                }
            });
            nested.settle();
            let (outer_y, inner_y) = nested.offsets();
            assert!(inner_y > 0.0, "by focus {by_focus}, reset {before:?}: the inner body shows the control");
            assert_eq!(outer_y > 0.0, before.is_none(), "by focus {by_focus}, reset {before:?}: the outer body is at {outer_y}");
            assert_eq!(is_focused(&nested.frames.ctx, far), by_focus, "the reset keeps the focus change");

            nested.frame(vec![access_request(AccessActionKind::ScrollIntoView, far)], |_, _| {});
            nested.settle();
            assert!(nested.offsets().0 > 0.0, "by focus {by_focus}, reset {before:?}: a later request moves the outer body");
        }
    }
}

/// A focus change and a reset asked for after the bodies were shown apply in the next pass, in the order they were
/// asked: focus asked before the reset leaves the body at the top, and focus asked after it scrolls to the control.
#[trial]
fn the_newer_of_a_focus_request_and_a_reset_places_the_body() {
    for (between_frames, reset_last) in [(false, true), (false, false), (true, true), (true, false)] {
        let mut nested = Nested::new();
        let (inner, far) = (nested.inner, nested.far);
        let ask = |ctx: &egui::Context| {
            if !reset_last {
                reset_scroll(ctx, inner);
            }
            request(ctx, FocusTarget::Id(far));
            if reset_last {
                reset_scroll(ctx, inner);
            }
        };
        if between_frames {
            ask(&nested.frames.ctx);
        } else {
            let asked = Cell::new(false);
            nested.frame(vec![], |ui, before| {
                if !before && !asked.replace(true) {
                    ask(ui.ctx());
                }
            });
        }
        nested.settle();
        assert!(is_focused(&nested.frames.ctx, far), "the control takes the focus");
        let (_, inner_y) = nested.offsets();
        assert_eq!(inner_y > 0.0, !reset_last, "between frames {between_frames}, reset last {reset_last}: the body is at {inner_y}");
    }
}

/// A control that asks to be shown and resets the body around it in one step, in the order `reset_last` says.
#[derive(Component)]
#[component(unregistered)]
struct AsksAndResets<'a> {
    #[common]
    common: Common,
    owner: Id,
    armed: &'a Cell<bool>,
    reset_last: bool,
}

impl Component for AsksAndResets<'_> {
    const ROLE: Role = Role::GROUP;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: AsksAndResetsStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        use craft_ui::contract::Focus as _;
        if is_measuring(&cx.ctx) || !self.armed.replace(false) {
            return;
        }
        if !self.reset_last {
            reset_scroll(&cx.ctx, self.owner);
        }
        let rect = cx.rect;
        cx.reveal(rect);
        if self.reset_last {
            reset_scroll(&cx.ctx, self.owner);
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

/// The body goes to the top when the reset came last, and shows the control when the request did, also when the control
/// was in view before the reset took it out.
#[trial]
fn the_newer_of_a_components_reveal_and_a_reset_places_the_body() {
    for (reset_last, scrolled) in [(true, false), (true, true), (false, false), (false, true)] {
        let mut frames = Frames::new();
        let owner = Id::unique("revealing component's body");
        let armed = Cell::new(false);
        let control = Cell::new(Rect::NOTHING);
        let mut show = |ui: &mut Ui| {
            in_region(ui, VIEW, |ui| {
                Slab::new(ContainerProps::new().scroll(Scroll::vertical())).id(owner).show(ui, |ui, _| {
                    Block::new(vec2(100.0, 600.0)).show(ui);
                    let asks = AsksAndResets { common: Common::new(), owner, armed: &armed, reset_last };
                    let at = asks.id_salt("asks").show_at(ui, Rect::from_min_size(ui.cursor().min, vec2(100.0, 20.0))).rect;
                    if !is_measuring(ui.ctx()) && !ui.is_sizing_pass() {
                        control.set(at);
                    }
                    // The room the control stands in.
                    Block::new(vec2(100.0, 40.0)).show(ui);
                });
            });
        };
        frames.idle(3, &mut show);
        if scrolled {
            frames.frame(vec![pointer::moved(VIEW.min + vec2(50.0, 100.0))], &mut show);
            frames.frame(vec![pointer::wheel(-10_000.0)], &mut show);
            frames.idle(2, &mut show);
        }
        let y = scroll_position(&frames.ctx, owner).y;
        assert_eq!(VIEW.contains_rect(control.get()), scrolled, "reset last {reset_last}, body at {y}: the control starts at {:?}", control.get());
        armed.set(true);
        frames.idle(4, &mut show);
        assert!(!armed.get(), "the component asked");
        let case = format!("reset last {reset_last}, scrolled {scrolled}");
        assert_eq!(VIEW.contains_rect(control.get()), !reset_last, "{case}: the control is at {:?}", control.get());
        assert_eq!(scroll_position(&frames.ctx, owner).y == 0.0, reset_last, "{case}: the body's position");
    }
}

/// A control in a scrolling body asks to be shown right after it resets the body around that one: the reset moves the
/// inner body away before it takes the request, and both bodies still scroll to the control.
#[trial]
fn a_reveal_asked_after_a_reset_of_the_outer_body_shows_the_control_in_both() {
    let mut frames = Frames::new();
    let [outer, inner] = ["outer body to reset", "inner body to scroll"].map(Id::unique);
    let armed = Cell::new(false);
    let control = Cell::new(Rect::NOTHING);
    let mut show = |ui: &mut Ui| {
        in_region(ui, VIEW, |ui| {
            Slab::new(ContainerProps::new().scroll(Scroll::vertical())).id(outer).show(ui, |ui, _| {
                Block::new(vec2(100.0, 400.0)).show(ui);
                Slab::new(ContainerProps::new().scroll(Scroll::vertical()).room_height(120.0)).id(inner).show(ui, |ui, _| {
                    Block::new(vec2(100.0, 400.0)).show(ui);
                    let asks = AsksAndResets { common: Common::new(), owner: outer, armed: &armed, reset_last: false };
                    let at = asks.id_salt("asks").show_at(ui, Rect::from_min_size(ui.cursor().min, vec2(100.0, 20.0))).rect;
                    if !is_measuring(ui.ctx()) && !ui.is_sizing_pass() {
                        control.set(at);
                    }
                    // The room the control stands in.
                    Block::new(vec2(100.0, 40.0)).show(ui);
                });
            });
        });
    };
    frames.idle(3, &mut show);
    frames.frame(vec![pointer::moved(VIEW.min + vec2(50.0, 20.0))], &mut show);
    frames.frame(vec![pointer::wheel(-10_000.0)], &mut show);
    frames.idle(2, &mut show);
    assert!(scroll_position(&frames.ctx, outer).y > 0.0, "the outer body starts at its end");
    assert_eq!(scroll_position(&frames.ctx, inner), ScrollPos::default(), "the inner body starts at its top");
    armed.set(true);
    frames.idle(5, &mut show);
    assert!(!armed.get(), "the control asked");
    assert!(scroll_position(&frames.ctx, inner).y > 0.0, "the inner body scrolls to the control");
    assert!(VIEW.contains_rect(control.get()), "the outer body shows the control, which is at {:?}", control.get());
}

/// Focus asked for a control that the app shows only in a later pass is as old as the request: a reset made in between
/// keeps the body at the top, and the control takes the focus.
#[trial]
fn a_reset_after_a_focus_request_for_a_control_still_to_come_keeps_the_body_at_the_top() {
    for reset_last in [true, false] {
        let mut frames = Frames::new();
        let owner = Id::unique("body of a later control");
        let late = Id::unique("later control");
        let shown = Cell::new(false);
        let seen = RefCell::new(Seen::default());
        let mut show = |ui: &mut Ui| {
            in_region(ui, VIEW, |ui| {
                Slab::new(ContainerProps::new().scroll(Scroll::vertical())).id(owner).show(ui, |ui, _| {
                    Block::new(vec2(100.0, 600.0)).show(ui);
                    if shown.get() {
                        Probe::new(&seen).id(late).show(ui);
                    }
                });
            });
        };
        frames.idle(3, &mut show);
        if !reset_last {
            reset_scroll(&frames.ctx, owner);
        }
        request(&frames.ctx, FocusTarget::Id(late));
        if reset_last {
            reset_scroll(&frames.ctx, owner);
        }
        shown.set(true);
        frames.idle(4, &mut show);
        assert!(is_focused(&frames.ctx, late), "the control takes the focus as it shows");
        let y = scroll_position(&frames.ctx, owner).y;
        assert_eq!(y > 0.0, !reset_last, "reset last {reset_last}: the body is at {y}");
    }
}

/// The scroll bar stays with the pointer through a reset: a thumb held during it scrolls again with its next move, and
/// a press on the track in the pass of the reset scrolls the body.
#[trial]
fn a_scroll_bar_follows_the_pointer_through_a_reset() {
    let owner = Id::unique("body reset under its scroll bar");
    let armed = Rc::new(Cell::new(false));
    let reset = armed.clone();
    let mut fixture = Fixture::new(move |ui| {
        if !ui.is_sizing_pass() && reset.replace(false) {
            reset_scroll(ui.ctx(), owner);
        }
        body(ui, owner);
    });
    fixture.settle();
    let bar = PartKey::new("body_scroll_y");
    let track = fixture.part_rect(owner, bar).expect("the bar's track");
    let thumb = fixture.part_rect(owner, bar.at(THUMB)).expect("the bar's thumb").center();
    fixture.drag_hold_at(thumb, vec2(0.0, 40.0));
    assert!(scroll_position(fixture.ctx(), owner).y > 0.0, "the held thumb scrolls the body");
    armed.set(true);
    fixture.frame(vec![]);
    assert_eq!(scroll_position(fixture.ctx(), owner), ScrollPos::default(), "the reset returns the body to the top under a still pointer");
    fixture.frame(vec![pointer::moved(thumb + vec2(0.0, 60.0))]);
    assert!(scroll_position(fixture.ctx(), owner).y > 0.0, "the next move of the held thumb scrolls the body again");
    fixture.release_at(thumb + vec2(0.0, 60.0));

    reset_scroll(fixture.ctx(), owner);
    fixture.settle();
    let low = Pos2::new(track.center().x, track.bottom() - 4.0);
    fixture.frame(vec![pointer::moved(low)]);
    armed.set(true);
    fixture.frame(vec![pointer::press(low)]);
    assert!(!armed.get(), "the pass of the press reset the body");
    fixture.release_at(low);
    assert!(scroll_position(fixture.ctx(), owner).y > 0.0, "the press on the track scrolls the body");
}

/// A thumb dragged past either end of its track stays there until the pointer is back at the end, and shows at each
/// place what it showed there before.
#[trial]
fn a_thumb_dragged_past_an_end_of_its_track_waits_for_the_pointer_to_come_back() {
    let owner = Id::unique("body dragged past the ends");
    let mut fixture = Fixture::new(move |ui| body(ui, owner));
    fixture.settle();
    let bar = PartKey::new("body_scroll_y");
    let track = fixture.part_rect(owner, bar).expect("the bar's track");
    let thumb = fixture.part_rect(owner, bar.at(THUMB)).expect("the bar's thumb").center();
    let at = |fixture: &mut Fixture, y: f32| {
        fixture.frame(vec![pointer::moved(Pos2::new(thumb.x, y))]);
        fixture.frame(vec![]);
        scroll_position(fixture.ctx(), owner).y
    };
    fixture.drag_hold_at(thumb, vec2(0.0, 20.0));
    let inside = at(&mut fixture, thumb.y + 20.0);
    assert!(inside > 0.0, "the held thumb scrolls the body");

    let end = at(&mut fixture, track.bottom() + 60.0);
    assert!(end > inside, "past the end the body shows its end: {inside} to {end}");
    assert_eq!(at(&mut fixture, track.bottom() + 30.0), end, "the pointer is still past the end");
    let back = at(&mut fixture, thumb.y + 20.0);
    assert!((back - inside).abs() < 0.5, "back at the same place the body is at {back}, not {inside}");

    assert_eq!(at(&mut fixture, track.top() - 60.0), 0.0, "past the start the body shows its start");
    assert_eq!(at(&mut fixture, track.top() - 30.0), 0.0, "the pointer is still past the start");
    let back = at(&mut fixture, thumb.y + 20.0);
    assert!((back - inside).abs() < 0.5, "back at the same place the body is at {back}, not {inside}");
    fixture.release_at(thumb + vec2(0.0, 20.0));
}

#[trial]
fn resetting_a_scroll_body_cancels_a_pending_child_reveal() {
    let mut frames = Frames::new();
    let id = Id::unique("reset child reveal");
    let other = Id::unique("keep child reveal");
    let reveal = Cell::new(false);
    let mut bodies = |ui: &mut Ui| {
        for owner in [id, other] {
            in_region(ui, Rect::from_min_size(Pos2::new(10.0, 10.0), vec2(300.0, 200.0)), |ui| {
                Slab::new(ContainerProps::new().scroll(Scroll::vertical())).id(owner).show(ui, |ui, _| {
                    Block::new(vec2(100.0, 600.0)).show(ui);
                    Lazy::new("target", 20.0).reveal(reveal.get()).show(ui, |ui| {
                        Block::new(vec2(100.0, 20.0)).show(ui);
                    });
                });
            });
        }
        if !ui.is_sizing_pass() && reveal.replace(false) {
            reset_scroll(ui.ctx(), id);
        }
    };
    frames.idle(3, &mut bodies);
    reveal.set(true);
    frames.idle(20, &mut bodies);
    assert_eq!(scroll_position(&frames.ctx, id), ScrollPos::default(), "the reset body never starts the child glide");
    assert!(scroll_position(&frames.ctx, other).y > 0.0, "the other body's child reveal still scrolls it");
}

#[trial]
fn resetting_a_scroll_body_cancels_pending_keyboard_moves() {
    for (reset, before_child, before_layout) in [(false, false, false), (true, false, false), (true, true, false), (true, false, true)] {
        let mut frames = Frames::new();
        let id = Id::unique("keyboard body");
        let child = Id::unique("focused child");
        let seen = RefCell::new(Seen::default());
        let armed = Cell::new(false);
        let mut show = |ui: &mut Ui| {
            if before_layout && !ui.is_sizing_pass() && armed.replace(false) {
                reset_scroll(ui.ctx(), id);
            }
            in_region(ui, Rect::from_min_size(Pos2::new(10.0, 10.0), vec2(300.0, 200.0)), |ui| {
                Slab::new(ContainerProps::new().scroll(Scroll::vertical())).id(id).show(ui, |ui, _| {
                    if before_child && !ui.is_sizing_pass() && armed.replace(false) {
                        reset_scroll(ui.ctx(), id);
                    }
                    Probe::new(&seen).id(child).show(ui);
                    Block::new(vec2(100.0, 800.0)).show(ui);
                });
            });
            if !ui.is_sizing_pass() && armed.replace(false) {
                reset_scroll(ui.ctx(), if reset { id } else { Id::unique("unshown keyboard owner") });
            }
        };
        frames.idle(3, &mut show);
        request(&frames.ctx, FocusTarget::Id(child));
        frames.idle(2, &mut show);
        armed.set(true);
        frames.frame(vec![input::key_press(Key::PageDown, Modifiers::NONE)], &mut show);
        frames.idle(3, &mut show);
        let offset = scroll_position(&frames.ctx, id);
        if reset {
            assert_eq!(offset, ScrollPos::default(), "the queued keyboard move never scrolls the reset body");
            frames.frame(vec![key_release(Key::PageDown, Modifiers::NONE)], &mut show);
            frames.frame(vec![input::key_press(Key::PageDown, Modifiers::NONE)], &mut show);
            frames.idle(3, &mut show);
            assert!(scroll_position(&frames.ctx, id).y > 0.0, "Page Down in a later frame scrolls the body");
        } else {
            assert!(offset.y > 0.0, "without a reset the focused child's page move scrolls its owner");
        }
    }
}

#[trial]
fn resetting_from_a_nested_viewport_cancels_the_parents_page_move() {
    let windows = Windows::new();
    let owner = Id::unique("parent scroll body");
    let focused = Id::unique("parent focused child");
    let viewport = ViewportId::from_hash_of("viewport that resets its parent body");
    let seen = RefCell::new(Seen::default());
    let armed = Cell::new(false);
    let frame = |events| {
        windows.frame(events, vec![], |ui| {
            if !ui.is_sizing_pass() && armed.replace(false) {
                ui.ctx().show_viewport_immediate(viewport, egui::ViewportBuilder::default(), |child, _| {
                    assert_eq!(child.ctx().viewport_id(), viewport, "the reset runs in the nested viewport");
                    reset_scroll(child.ctx(), owner);
                });
            }
            in_region(ui, Rect::from_min_size(Pos2::new(10.0, 10.0), vec2(300.0, 200.0)), |ui| {
                Slab::new(ContainerProps::new().scroll(Scroll::vertical())).id(owner).show(ui, |ui, _| {
                    Probe::new(&seen).id(focused).show(ui);
                    Block::new(vec2(100.0, 800.0)).show(ui);
                });
            });
        });
    };
    for _ in 0..3 {
        frame(vec![]);
    }
    request(&windows.ctx, FocusTarget::Id(focused));
    frame(vec![]);
    frame(vec![input::key_press(Key::PageDown, Modifiers::NONE)]);
    frame(vec![]);
    assert!(scroll_position(&windows.ctx, owner).y > 0.0, "Page Down normally scrolls the parent body");

    frame(vec![key_release(Key::PageDown, Modifiers::NONE)]);
    armed.set(true);
    frame(vec![input::key_press(Key::PageDown, Modifiers::NONE)]);
    frame(vec![]);
    assert!(!armed.get(), "the nested viewport reset the body");
    assert_eq!(scroll_position(&windows.ctx, owner), ScrollPos::default(), "the resumed parent discards the routed Page Down");
}

#[derive(Clone, Copy, MemoProps)]
struct ResetView {
    owner: Id,
}

fn reset_view(props: &mut ResetView, ui: &mut Ui) -> Rect {
    let mut first = Rect::NOTHING;
    Slab::new(ContainerProps::new().scroll(Scroll::vertical())).id(props.owner).show(ui, |ui, _| {
        first = Block::new(vec2(100.0, 20.0)).show(ui).rect;
        for _ in 0..40 {
            Block::new(vec2(100.0, 20.0)).show(ui);
        }
    });
    first
}

fn nested_reset_view(props: &mut ResetView, ui: &mut Ui) -> Rect {
    MemoView::new("inner", *props, reset_view).show(ui).unwrap_or(Rect::NOTHING)
}

fn reset_after_view(props: &mut ResetView, ui: &mut Ui) -> Rect {
    let first = reset_view(props, ui);
    if ui.input(|input| input.key_pressed(Key::Home))
        && !ui.is_sizing_pass()
        && !is_measuring(ui.ctx())
        && scroll_position(ui.ctx(), props.owner).y > 0.0
    {
        reset_scroll(ui.ctx(), props.owner);
    }
    first
}

#[trial]
fn resetting_after_a_body_show_does_not_settle_its_scrolled_memoized_layout() {
    let mut frames = Frames::new();
    let owner = Id::unique("reset after memoized body");
    let first = Cell::new(Rect::NOTHING);
    let mut show = |ui: &mut Ui| {
        in_region(ui, Rect::from_min_size(Pos2::new(10.0, 10.0), vec2(300.0, 200.0)), |ui| {
            first.set(MemoView::new(owner, ResetView { owner }, reset_after_view).show(ui).unwrap_or(Rect::NOTHING));
        });
    };
    frames.idle(30, &mut show);
    let top = first.get();
    frames.frame(vec![pointer::moved(Pos2::new(100.0, 100.0))], &mut show);
    frames.frame(vec![pointer::wheel(-80.0)], &mut show);
    frames.frame(vec![pointer::moved(Pos2::new(700.0, 400.0))], &mut show);
    frames.idle(30, &mut show);
    assert!(scroll_position(&frames.ctx, owner).y > 0.0, "the memoized body starts scrolled");
    assert!(first.get().top() < top.top(), "the recorded content moved up");
    frames.frame(vec![pointer::moved(Pos2::new(100.0, 100.0)), input::key_press(Key::Home, Modifiers::NONE)], &mut show);
    assert_eq!(scroll_position(&frames.ctx, owner), ScrollPos::default(), "the view reset after showing its body");
    assert_eq!(first.get(), top, "the reset frame reruns the pre-reset layout");
    frames.idle(30, &mut show);
    assert_eq!(first.get(), top, "the view cannot replay the pre-reset layout");
    assert!(last_frame_memo_runs(&frames.ctx).iter().all(|(_, _, run)| *run == MemoRun::Replayed), "the corrected view settles again");
}

#[trial]
fn resetting_a_memoized_body_on_the_last_allowed_pass_reruns_next_frame() {
    for nested in [false, true] {
        let mut frames = Frames::new();
        let owner = Id::unique("reset memoized body on last pass");
        let first = Cell::new(Rect::NOTHING);
        let reset = Cell::new(false);
        let view = if nested {
            |props: &mut LastPassResetView, ui: &mut Ui| MemoView::new("inner", *props, last_pass_reset_view).show(ui).unwrap_or(Rect::NOTHING)
        } else {
            last_pass_reset_view
        };
        let mut show = |ui: &mut Ui| {
            in_region(ui, Rect::from_min_size(Pos2::new(10.0, 10.0), vec2(300.0, 200.0)), |ui| {
                first.set(MemoView::new(owner, LastPassResetView { owner, reset: reset.get() }, view).show(ui).unwrap_or(Rect::NOTHING));
            });
        };
        frames.idle(30, &mut show);
        let top = first.get();
        frames.frame(vec![pointer::moved(Pos2::new(100.0, 100.0))], &mut show);
        frames.frame(vec![pointer::wheel(-80.0)], &mut show);
        frames.frame(vec![pointer::moved(Pos2::new(700.0, 400.0))], &mut show);
        frames.idle(30, &mut show);
        assert!(scroll_position(&frames.ctx, owner).y > 0.0, "the memoized body starts scrolled");
        assert!(first.get().top() < top.top(), "the recorded content moved up");
        frames.ctx.options_mut(|options| options.max_passes = std::num::NonZeroUsize::MIN);
        reset.set(true);
        frames.idle(1, &mut show);
        assert_eq!(scroll_position(&frames.ctx, owner), ScrollPos::default(), "the last pass reset the retained offset");
        assert!(first.get().top() < top.top(), "the exhausted pass still contains the pre-reset geometry");
        frames.idle(1, &mut show);
        assert_eq!(first.get(), top, "the next frame cannot replay the pre-reset layout");
        frames.idle(30, &mut show);
        assert_eq!(first.get(), top, "the corrected layout survives later replays");
        assert!(last_frame_memo_runs(&frames.ctx).iter().all(|(_, _, run)| *run == MemoRun::Replayed), "the corrected views settle again");
    }
}

#[derive(Clone, Copy, MemoProps)]
struct LastPassResetView {
    owner: Id,
    reset: bool,
}

fn last_pass_reset_view(props: &mut LastPassResetView, ui: &mut Ui) -> Rect {
    let first = reset_view(&mut ResetView { owner: props.owner }, ui);
    if props.reset && !ui.is_sizing_pass() && !is_measuring(ui.ctx()) && scroll_position(ui.ctx(), props.owner).y > 0.0 {
        reset_scroll(ui.ctx(), props.owner);
    }
    first
}

#[trial]
fn resetting_a_body_invalidates_only_memoized_views_containing_it() {
    for nested in [false, true] {
        let mut frames = Frames::new();
        let owner = Id::unique("memoized reset body");
        let other = Id::unique("unrelated memoized body");
        let first = Cell::new(Rect::NOTHING);
        let view = if nested { nested_reset_view } else { reset_view };
        let mut show = |ui: &mut Ui| {
            for (id, x) in [(owner, 10.0), (other, 350.0)] {
                in_region(ui, Rect::from_min_size(Pos2::new(x, 10.0), vec2(300.0, 200.0)), |ui| {
                    let rect = MemoView::new(id, ResetView { owner: id }, view).show(ui).unwrap_or(Rect::NOTHING);
                    if id == owner {
                        first.set(rect);
                    }
                });
            }
        };
        frames.idle(30, &mut show);
        let top = first.get();
        frames.frame(vec![pointer::moved(Pos2::new(100.0, 100.0))], &mut show);
        frames.frame(vec![pointer::wheel(-80.0)], &mut show);
        frames.frame(vec![pointer::moved(Pos2::new(700.0, 400.0))], &mut show);
        frames.idle(30, &mut show);
        assert!(scroll_position(&frames.ctx, owner).y > 0.0, "the memoized body starts scrolled");
        assert!(first.get().top() < top.top(), "its recorded content moved up");
        let baseline = last_pass_memo_runs(&frames.ctx);
        let [(_, reset_view_id, MemoRun::Replayed), (_, other_view_id, MemoRun::Replayed)] = baseline.as_slice() else {
            panic!("both outer views replay in draw order: {baseline:?}");
        };
        reset_scroll(&frames.ctx, Id::unique("absent memoized owner"));
        frames.idle(1, &mut show);
        assert!(last_frame_memo_runs(&frames.ctx).iter().all(|(_, _, run)| *run == MemoRun::Replayed), "an absent owner invalidates nothing");
        reset_scroll(&frames.ctx, owner);
        assert_eq!(scroll_position(&frames.ctx, owner), ScrollPos::default());
        frames.idle(1, &mut show);
        assert_eq!(first.get(), top, "the next frame lays out the content at the top instead of replaying its old position");
        let runs = last_pass_memo_runs(&frames.ctx);
        assert!(runs.iter().any(|(_, id, run)| id == reset_view_id && *run == MemoRun::Ran), "the reset outer view ran: {runs:?}");
        assert!(runs.iter().any(|(_, id, run)| id == other_view_id && *run == MemoRun::Replayed), "the unrelated outer view replayed: {runs:?}");
        frames.idle(30, &mut show);
        assert_eq!(first.get(), top, "the rebuilt run keeps the reset position");
        assert!(last_frame_memo_runs(&frames.ctx).iter().all(|(_, _, run)| *run == MemoRun::Replayed), "the reset views settle again");
    }
}

#[trial]
fn resetting_a_scroll_body_from_another_viewport_repaints_without_a_memoized_view() {
    let mut frames = Frames::new();
    let viewport = ViewportId::from_hash_of("plain scroll window");
    let owner = Id::unique("plain cross-viewport reset body");
    let first = Cell::new(Rect::NOTHING);
    let mut show = |ui: &mut Ui| {
        in_region(ui, Rect::from_min_size(Pos2::new(10.0, 10.0), vec2(300.0, 200.0)), |ui| {
            first.set(reset_view(&mut ResetView { owner }, ui));
        });
    };
    for _ in 0..30 {
        frames.frame_in_viewport(viewport, Vec::new(), &mut show);
    }
    let top = first.get();
    frames.frame_in_viewport(viewport, vec![pointer::moved(Pos2::new(100.0, 100.0))], &mut show);
    frames.frame_in_viewport(viewport, vec![pointer::wheel(-80.0)], &mut show);
    frames.frame_in_viewport(viewport, vec![pointer::moved(Pos2::new(700.0, 400.0))], &mut show);
    for _ in 0..30 {
        frames.frame_in_viewport(viewport, Vec::new(), &mut show);
    }
    assert!(scroll_position(&frames.ctx, owner).y > 0.0, "the child viewport starts scrolled");
    assert!(first.get().top() < top.top(), "the content moved up");
    assert!(!frames.ctx.has_requested_repaint_for(&viewport), "the child viewport is idle");
    frames.frame(Vec::new(), |ui| reset_scroll(ui.ctx(), owner));
    assert!(frames.ctx.has_requested_repaint_for(&viewport), "reset wakes the child viewport without a cached run");
    frames.frame_in_viewport(viewport, Vec::new(), &mut show);
    assert_eq!(first.get(), top, "the awakened viewport shows the reset position");
}

#[trial]
fn resetting_a_scroll_body_from_another_viewport_invalidates_its_memoized_content() {
    let mut frames = Frames::new();
    let viewport = ViewportId::from_hash_of("memoized scroll window");
    let owner = Id::unique("cross-viewport reset body");
    let first = Cell::new(Rect::NOTHING);
    let mut show = |ui: &mut Ui| {
        in_region(ui, Rect::from_min_size(Pos2::new(10.0, 10.0), vec2(300.0, 200.0)), |ui| {
            first.set(MemoView::new(owner, ResetView { owner }, reset_view).show(ui).unwrap_or(Rect::NOTHING));
        });
    };
    let assert_child_replayed = |frames: &mut Frames, show: &mut dyn FnMut(&mut Ui)| {
        let mut last_runs = None;
        frames.frame_in_viewport(viewport, Vec::new(), |ui| {
            last_runs.get_or_insert_with(|| last_frame_memo_runs(ui.ctx()));
            show(ui);
        });
        let child_runs: Vec<_> = last_runs
            .expect("the child viewport ran")
            .into_iter()
            .filter_map(|(name, _, run)| (name == std::any::type_name::<ResetView>()).then_some(run))
            .collect();
        assert!(!child_runs.is_empty(), "the child viewport recorded the expected view");
        assert!(child_runs.iter().all(|run| *run == MemoRun::Replayed), "the settled child view replays: {child_runs:?}");
    };
    for _ in 0..30 {
        frames.frame_in_viewport(viewport, Vec::new(), &mut show);
    }
    let top = first.get();
    frames.frame_in_viewport(viewport, vec![pointer::moved(Pos2::new(100.0, 100.0))], &mut show);
    frames.frame_in_viewport(viewport, vec![pointer::wheel(-80.0)], &mut show);
    frames.frame_in_viewport(viewport, vec![pointer::moved(Pos2::new(700.0, 400.0))], &mut show);
    for _ in 0..30 {
        frames.frame_in_viewport(viewport, Vec::new(), &mut show);
    }
    assert!(scroll_position(&frames.ctx, owner).y > 0.0, "the child viewport starts scrolled");
    assert!(first.get().top() < top.top(), "the recorded content moved up");
    assert_child_replayed(&mut frames, &mut show);
    frames.frame(Vec::new(), |ui| {
        assert_eq!(ui.ctx().viewport_id(), ViewportId::ROOT);
        reset_scroll(ui.ctx(), owner);
    });
    assert_eq!(scroll_position(&frames.ctx, owner), ScrollPos::default());
    frames.frame_in_viewport(viewport, Vec::new(), &mut show);
    assert_eq!(first.get(), top, "the child viewport shows the top instead of replaying its scrolled content");
    for _ in 0..30 {
        frames.frame_in_viewport(viewport, Vec::new(), &mut show);
    }
    assert_eq!(first.get(), top, "the rebuilt view keeps the top position");
    assert_child_replayed(&mut frames, &mut show);
}

#[trial]
fn profile_exit_keeps_popup_and_disclosure_bodies_live_until_the_transition_finishes() {
    use craft_behavior::MotionMode;
    use craft_ui::contract::Collapse;
    use craft_ui::runtime::motion::{ControlMotion, Transition};
    static PROFILE: ControlMotion = ControlMotion::new(Transition::new(100, [20, 0, 80, 100]), Transition::new(800, [20, 0, 80, 100]));
    for layer in [false, true] {
        for mode in [MotionMode::Full, MotionMode::Reduced] {
            let mut root = craft_ui::runtime::env::RootEnv::default().motion(mode);
            root.control_motion = Some(&PROFILE);
            let mut frames = Frames::new();
            frames.root(root);
            frames.still_clock();
            let mut runs = |open, elapsed| {
                frames.advance(elapsed);
                let mut ran = false;
                frames.idle(1, |ui| {
                    let props = if layer {
                        ContainerProps::new().mount(Mount::Layer(Overlay::floating())).sizing(Sizing::Content)
                    } else {
                        ContainerProps::new().collapse(Collapse::new())
                    };
                    ScrollLayer { common: Common::new(), props, open: Bind::given(open) }.id_salt("body").show(ui, |ui, _| {
                        ran |= !ui.is_sizing_pass();
                        Block::new(vec2(100.0, 50.0)).show(ui);
                    });
                });
                ran
            };
            runs(true, 0.0);
            assert!(runs(true, 0.3));
            runs(false, 0.0);
            assert_eq!(runs(false, 0.4), mode == MotionMode::Full, "layer={layer}, mode={mode:?}");
            assert!(!runs(false, 0.6), "the closed body stopped running, layer={layer}");
        }
    }
}
