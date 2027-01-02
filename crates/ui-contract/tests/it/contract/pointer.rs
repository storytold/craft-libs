//! Pointer and focus rules the pipeline keeps between the services: one press cancel path, parts and their focus.

use craft_behavior::{PressPhase, Sense};
use craft_ui::contract::{Props as _, Show as _, ShowContainer as _};
use craft_ui::runtime::commands::FireSource;
use craft_ui::testing::pointer::{middle, moved, press, release, secondary};
use craft_ui::testing::{Frames, trial};
use craft_ui_test_kit::contract::{Panel, Probe, Seen};
use egui::{Pos2, Rect, Ui, Vec2};
use std::cell::{Cell, RefCell};

fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect::from_min_size(Pos2::new(x, y), Vec2::new(w, h))
}

fn releases(seen: &Seen) -> usize {
    seen.press.iter().filter(|phase| matches!(phase, PressPhase::Release { .. })).count()
}

/// What a grip read of one press: its start, twice whether it is the second press of a double click, whether the grip
/// alone takes it, and whether a shape that only hovers lies on top there.
struct GripPressRead {
    start: craft_behavior::PressStart,
    double: [bool; 2],
    own: bool,
    under_hover: bool,
}

/// A grip that records the ownership and two double-click readings of each press it receives.
#[derive(craft_ui::contract::Component)]
#[component(unregistered)]
struct DoublePressGrip<'a> {
    #[common]
    common: craft_ui::contract::Common,
    reads: &'a RefCell<Vec<GripPressRead>>,
}

impl craft_ui::contract::Component for DoublePressGrip<'_> {
    const ROLE: craft_ui::contract::Role = craft_ui::contract::Role::GROUP;
    type Style = craft_ui_test_kit::contract::PlainStyle;
    type Output = egui::Response;

    fn style(_: &craft_ui::style::StyleCx<'_>, _: DoublePressGripStyleKey) -> Self::Style {
        Self::Style::default()
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn parts(&mut self, rect: Rect, cx: &mut craft_ui::contract::PartsCx<'_, Self>) {
        cx.part(GRIP_PART, rect).sense(Sense::DRAG).exact_hit().pointer_only("a test grip");
    }

    fn finish(self, cx: craft_ui::contract::Cx<'_, Self>) -> egui::Response {
        use craft_ui::contract::Pointer as _;
        let press = &cx.part(GRIP_PART).press;
        if let PressPhase::Down { start, .. } = press.phase {
            let read = || craft_ui::runtime::pointer::double_pressed_on(&cx.core.ctx, cx.id, press);
            self.reads.borrow_mut().push(GripPressRead {
                start,
                double: [read(), read()],
                own: cx.press_is_own(press),
                under_hover: cx.press_under_hover(press),
            });
        }
        cx.response.clone()
    }
}

/// A handle that asks twice in a pass whether its press is the second one of a double click, as a measuring run and the
/// real run do, gets the same answer both times.
#[trial]
fn rereading_a_down_in_one_pass_keeps_its_double_press_result() {
    let mut frames = Frames::new();
    let reads = RefCell::new(Vec::new());
    let grip = rect(20.0, 20.0, 80.0, 30.0);
    let mut show = |ui: &mut Ui| {
        DoublePressGrip { common: craft_ui::contract::Common::new(), reads: &reads }.show_at(ui, grip);
    };
    frames.idle(2, &mut show);
    for _ in 0..2 {
        craft_ui::testing::pointer::click(&mut frames, grip.center(), &mut show);
    }
    let answers: Vec<_> = reads.borrow().iter().map(|read| read.double).collect();
    assert_eq!(answers, [[false, false], [true, true]], "both reads report the result of the same press");
}

/// A press that comes in one frame with the release before it reports its `Down` in the next frame. It keeps the run of
/// clicks it went down in when the secondary button starts a new run in that next frame: the second press of a double
/// click stays one, and a press after the secondary one does not follow the press before it.
#[trial]
fn a_press_reported_late_keeps_its_click_run_after_a_secondary_press() {
    let grip = rect(20.0, 20.0, 80.0, 30.0);
    let at = grip.center();
    // The pause between the first and the second primary press, and whether each of the three primary presses is the second
    // one of a double click. The pause before the secondary press always ends the run.
    for (pause, expected) in [(0.0, [false, true, false]), (0.5, [false, false, false])] {
        let mut frames = Frames::new();
        let reads = RefCell::new(Vec::new());
        let mut show = |ui: &mut Ui| {
            DoublePressGrip { common: craft_ui::contract::Common::new(), reads: &reads }.show_at(ui, grip);
        };
        frames.idle(2, &mut show);
        frames.frame(vec![moved(at)], &mut show);
        frames.frame(vec![press(at)], &mut show);
        frames.advance(pause);
        frames.frame(vec![release(at), press(at)], &mut show);
        assert_eq!(reads.borrow().len(), 1, "the first release defers the second Down");
        frames.advance(0.5);
        frames.frame(vec![secondary(at, true)], &mut show);
        assert_eq!(reads.borrow().len(), 2, "the frame of the secondary press reports the second Down");
        frames.frame(vec![secondary(at, false)], &mut show);
        frames.frame(vec![release(at)], &mut show);
        frames.frame(vec![press(at)], &mut show);
        let reads = reads.borrow();
        assert_eq!(reads.last().map(|read| read.start.clicks), Some(2), "the last press follows the secondary one in its run");
        let doubles: Vec<_> = reads.iter().map(|read| read.double).collect();
        assert_eq!(doubles, expected.map(|double| [double; 2]), "after a pause of {pause} s");
    }
}

/// Two handles side by side. Of each press it records the handle, and whether the press is the second of a double click
/// on that handle alone and on the two as one object.
#[derive(craft_ui::contract::Component)]
#[component(unregistered)]
struct TwoHandles<'a> {
    #[common]
    common: craft_ui::contract::Common,
    reads: &'a RefCell<Vec<(u64, bool, bool)>>,
}

const HANDLE: craft_behavior::PartKey = craft_behavior::PartKey::new("handle");

impl craft_ui::contract::Component for TwoHandles<'_> {
    const ROLE: craft_ui::contract::Role = craft_ui::contract::Role::GROUP;
    type Style = craft_ui_test_kit::contract::PlainStyle;
    type Output = egui::Response;

    fn style(_: &craft_ui::style::StyleCx<'_>, _: TwoHandlesStyleKey) -> Self::Style {
        Self::Style::default()
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn parts(&mut self, rect: Rect, cx: &mut craft_ui::contract::PartsCx<'_, Self>) {
        let (first, second) = rect.split_left_right_at_fraction(0.5);
        for (at, half) in [(0, first), (1, second)] {
            cx.part(HANDLE.at(at), half).sense(Sense::DRAG).exact_hit().pointer_only("a test handle");
        }
    }

    fn update(&mut self, cx: &mut craft_ui::contract::Cx<'_, Self>) {
        use craft_ui::contract::Pointer as _;
        for at in [0, 1] {
            let (alone, as_one) = (cx.part_double_pressed(HANDLE.at(at)), cx.part_double_pressed_as(HANDLE.at(at), HANDLE.at(0)));
            if matches!(cx.part(HANDLE.at(at)).press.phase, PressPhase::Down { .. }) {
                self.reads.borrow_mut().push((at, alone, as_one));
            }
        }
    }

    fn finish(self, cx: craft_ui::contract::Cx<'_, Self>) -> egui::Response {
        cx.response.clone()
    }
}

/// Presses on two handles that lie within the reach of one double click: a press on the second handle right after one on
/// the first is no double click on the second, and is one on an object that both handles belong to. The next press on
/// the second handle is a double click on it. A secondary press between two primary ones ends the run of both.
#[trial]
fn a_double_click_on_a_part_has_both_presses_on_that_part() {
    use craft_ui::testing::pointer::click;
    let mut frames = Frames::new();
    let reads = RefCell::new(Vec::new());
    let area = rect(20.0, 20.0, 80.0, 30.0);
    let mut show = |ui: &mut Ui| {
        TwoHandles { common: craft_ui::contract::Common::new(), reads: &reads }.show_at(ui, area);
    };
    frames.idle(2, &mut show);
    let (first, second) = (area.center() - Vec2::X, area.center() + Vec2::X);
    for at in [first, second, second] {
        click(&mut frames, at, &mut show);
    }
    assert_eq!(reads.take(), [(0, false, false), (1, false, true), (1, true, true)], "first, second and second handle");

    frames.advance(1.0);
    click(&mut frames, first, &mut show);
    frames.frame(vec![secondary(first, true)], &mut show);
    frames.frame(vec![secondary(first, false)], &mut show);
    click(&mut frames, first, &mut show);
    // The handle gets the two primary presses, and the secondary one as a press of its own where it takes one.
    let doubles: Vec<_> = reads.take().into_iter().filter(|(_, alone, _)| *alone).collect();
    assert_eq!(doubles, [], "a secondary press between them leaves no double click");
}

/// In a zoomed and shifted body a grip reads its presses in the body's own coordinates. Whether a press is the grip's
/// alone and whether a control covers the grip there go by the press's place in the window: a click on a disabled
/// control over the grip and one on the grip beside it are no double click, and an enabled control over the grip takes
/// the click of a press.
#[trial]
fn a_grip_checks_press_ownership_and_hover_in_a_transformed_body() {
    use craft_behavior::CanvasTransform;
    use craft_ui::contract::{ContainerProps, Sizing, TooltipSpec};
    use craft_ui::testing::layout::in_region;
    use craft_ui::testing::pointer::click;
    use craft_ui_test_kit::body::Slab;

    let mut frames = Frames::new();
    let reads = RefCell::new(Vec::new());
    let seen = RefCell::new(Seen::default());
    let points = Cell::new(None);
    let mut show = |ui: &mut Ui| {
        in_region(ui, rect(20.0, 20.0, 450.0, 240.0), |ui| {
            let transform = CanvasTransform::new(1.5, Vec2::new(90.0, 25.0));
            let props = ContainerProps::new().sizing(Sizing::Fill).arena(true).transform(transform);
            Slab::new(props).show(ui, |ui, _| {
                let grip = Rect::from_min_size(ui.cursor().min + Vec2::new(20.0, 12.0), Vec2::new(80.0, 30.0));
                DoublePressGrip { common: craft_ui::contract::Common::new(), reads: &reads }.show_at(ui, grip);
                let (cover, _) = grip.split_left_right_at_fraction(0.5);
                let (_, button) = grip.split_left_right_at_fraction(0.75);
                Probe::new(&seen).enabled(false).tooltip(TooltipSpec::new("Collapse").disabled_text("Pick a panel first")).show_at(ui, cover);
                // Members of one arena share its presses, so the control that takes the click is in an arena of its own.
                Panel::new().arena(true).id_salt("click cover").show_at(ui, button, |ui, _| {
                    Probe::new(&seen).show_at(ui, button);
                });
                if let Some(to_viewport) = ui.ctx().layer_transform_to_global(ui.layer_id()) {
                    let edge = to_viewport * cover.right_center();
                    points.set(Some((edge - Vec2::X, edge + Vec2::X, to_viewport.inverse() * (edge - Vec2::X), to_viewport * button.center())));
                }
            });
        });
    };
    frames.idle(2, &mut show);
    let (covered, beside, local, on_button) = points.get().expect("the body has a viewport transform");
    click(&mut frames, covered, &mut show);
    click(&mut frames, beside, &mut show);
    {
        let reads = reads.borrow();
        assert_eq!(reads.len(), 2, "the grip receives both presses");
        assert!(reads[0].start.origin.distance(local) < 0.5, "the grip reads its press in body coordinates");
        assert_eq!(reads[1].start.clicks, 2, "the presses are in the same click run");
        assert_eq!(reads[1].double, [false; 2], "the press under the control does not start a double click");
        assert!(reads[0].own && reads[0].under_hover, "the press under the disabled control belongs to the grip");
        assert!(reads[1].own && !reads[1].under_hover, "the uncovered grip owns its press with no hover above it");
    }
    reads.borrow_mut().clear();
    frames.advance(1.0);
    click(&mut frames, beside, &mut show);
    click(&mut frames, beside, &mut show);
    assert_eq!(reads.borrow().last().map(|read| read.double), Some([true; 2]), "the uncovered grip takes a double press");

    reads.borrow_mut().clear();
    click(&mut frames, on_button, &mut show);
    let reads = reads.borrow();
    assert_eq!(reads.len(), 1, "the grip receives the press under the enabled control");
    assert!(!reads[0].own, "the enabled control shares the press with the grip");
}

/// A press that comes in one frame with the release before it reports its `Down` in the next frame. It still goes by its
/// own place in the window there, also when the secondary button goes down in that next frame.
#[trial]
fn a_deferred_primary_press_keeps_its_viewport_position_after_a_secondary_press() {
    use craft_behavior::CanvasTransform;
    use craft_ui::contract::{ContainerProps, Sizing, TooltipSpec};
    use craft_ui::testing::layout::in_region;
    use craft_ui_test_kit::body::Slab;

    let mut frames = Frames::new();
    let reads = RefCell::new(Vec::new());
    let seen = RefCell::new(Seen::default());
    let edge = Cell::new(None);
    let mut show = |ui: &mut Ui| {
        in_region(ui, rect(20.0, 20.0, 450.0, 240.0), |ui| {
            let transform = CanvasTransform::new(1.5, Vec2::new(90.0, 25.0));
            let props = ContainerProps::new().sizing(Sizing::Fill).arena(true).transform(transform);
            Slab::new(props).show(ui, |ui, _| {
                let grip = Rect::from_min_size(ui.cursor().min + Vec2::new(20.0, 12.0), Vec2::new(80.0, 30.0));
                DoublePressGrip { common: craft_ui::contract::Common::new(), reads: &reads }.show_at(ui, grip);
                let (cover, _) = grip.split_left_right_at_fraction(0.5);
                Probe::new(&seen).enabled(false).tooltip(TooltipSpec::new("Collapse").disabled_text("Pick a panel first")).show_at(ui, cover);
                if let Some(to_viewport) = ui.ctx().layer_transform_to_global(ui.layer_id()) {
                    edge.set(Some(to_viewport * cover.right_center()));
                }
            });
        });
    };
    frames.idle(2, &mut show);
    let edge = edge.get().expect("the body has a viewport transform");
    let (covered, beside) = (edge - Vec2::X, edge + Vec2::X);
    frames.ctx.options_mut(|options| options.max_passes = std::num::NonZeroUsize::MIN);
    frames.frame(vec![moved(beside)], &mut show);
    frames.frame(vec![press(beside)], &mut show);
    frames.frame(vec![release(beside), moved(covered), press(covered)], &mut show);
    assert_eq!(reads.borrow().len(), 1, "the first release defers the second Down");
    frames.frame(vec![secondary(covered, true)], &mut show);

    let reads = reads.borrow();
    let [_, second] = reads.as_slice() else { panic!("the grip receives both primary presses") };
    assert_eq!(second.start.clicks, 2, "the primary presses are in the same click run");
    assert!(second.under_hover, "the second primary press went down under the disabled control");
    assert_eq!(second.double, [false; 2], "the disabled control blocks the grip's double press");
}

/// A second press that comes in one frame with the release before it is a double click also when the secondary button goes
/// down far away in the next frame, which reports the `Down`. The far press starts a run of clicks of its own, and what
/// lies under it takes nothing from the press on the grip. A primary press in a later run is no second press of the first.
#[trial]
fn a_deferred_double_press_outlasts_a_secondary_press_far_away() {
    let grip = rect(20.0, 20.0, 80.0, 30.0);
    let far = rect(240.0, 120.0, 40.0, 40.0);
    for on_a_widget_that_drags in [false, true] {
        let mut frames = Frames::new();
        let reads = RefCell::new(Vec::new());
        let mut show = |ui: &mut Ui| {
            DoublePressGrip { common: craft_ui::contract::Common::new(), reads: &reads }.show_at(ui, grip);
            if on_a_widget_that_drags {
                ui.interact(far, ui.scope_id().with("far"), egui::Sense::drag());
            }
        };
        frames.idle(2, &mut show);
        frames.ctx.options_mut(|options| options.max_passes = std::num::NonZeroUsize::MIN);
        let at = grip.center();
        frames.frame(vec![moved(at)], &mut show);
        frames.frame(vec![press(at)], &mut show);
        frames.frame(vec![release(at), press(at)], &mut show);
        assert_eq!(reads.borrow().len(), 1, "the first release defers the second Down");
        frames.frame(vec![secondary(far.center(), true)], &mut show);
        {
            let reads = reads.borrow();
            let [_, second] = reads.as_slice() else { panic!("the grip receives both primary presses") };
            assert_eq!(second.start.clicks, 2, "the primary presses are in the same click run");
            assert_eq!(second.double, [true; 2], "the grip takes the double press, a widget far away: {on_a_widget_that_drags}");
            assert!(second.own, "the press is the grip's alone, a widget far away: {on_a_widget_that_drags}");
        }
        frames.frame(vec![secondary(far.center(), false), release(at)], &mut show);

        // One press of the grip, and a run that a secondary press on it starts after that.
        frames.advance(1.0);
        reads.borrow_mut().clear();
        frames.frame(vec![press(at)], &mut show);
        frames.frame(vec![release(at)], &mut show);
        for pos in [far.center(), at] {
            frames.frame(vec![secondary(pos, true)], &mut show);
            frames.frame(vec![secondary(pos, false)], &mut show);
        }
        frames.frame(vec![press(at)], &mut show);
        let reads = reads.borrow();
        let last = reads.last().expect("the grip receives the press");
        assert_eq!((reads.len(), last.start.clicks), (2, 2), "the press is the second one of the later run");
        assert_eq!(last.double, [false; 2], "the press before it in that run was no press of the grip");
    }
}

/// A tool on a canvas: press, drag, then release in a frame egui discards and repeats.
#[trial]
fn canvas_tool_release_in_a_discarded_pass_reaches_the_tool_once() {
    let mut frames = Frames::new();
    let canvas = RefCell::new(Seen::default());
    let discard = Cell::new(false);
    let mut show = |ui: &mut Ui| {
        let tool = RefCell::new(Seen::default());
        Panel::new().arena(true).sense(Sense::HOVER | Sense::DRAG).seen(&canvas).id_salt("canvas").show_at(
            ui,
            rect(10.0, 10.0, 300.0, 200.0),
            |ui, _| {
                Probe::new(&tool).size(Vec2::new(40.0, 20.0)).id_salt("control").show_at(ui, rect(20.0, 20.0, 40.0, 20.0));
            },
        );
        if discard.get() && ui.ctx().current_pass_index() == 0 {
            ui.ctx().request_discard("the release frame runs twice");
        }
    };
    let from = Pos2::new(200.0, 150.0);
    frames.frame(vec![], &mut show);
    frames.frame(vec![moved(from)], &mut show);
    frames.frame(vec![press(from)], &mut show);
    frames.frame(vec![moved(from + Vec2::new(30.0, 0.0))], &mut show);
    discard.set(true);
    let passes = frames.frame(vec![release(from + Vec2::new(30.0, 0.0))], &mut show);
    discard.set(false);
    frames.frame(vec![], &mut show);
    assert_eq!(passes, 2, "the release frame ran twice");
    assert_eq!(releases(&canvas.borrow()), 1, "the tool saw its release once: {:?}", canvas.borrow().press);
}

/// A leaf with one part across its rect that reads the part's press in `finish`, as a canvas reads its background.
#[derive(craft_ui::contract::Component)]
struct ReadsPart<'a> {
    #[common]
    common: craft_ui::contract::Common,
    read: &'a Cell<Option<PressPhase>>,
}

const READ_PART: craft_behavior::PartKey = craft_behavior::PartKey::new("background");

impl craft_ui::contract::Component for ReadsPart<'_> {
    const ROLE: craft_ui::contract::Role = craft_ui::contract::Role::GROUP;
    type Style = craft_ui_test_kit::contract::PlainStyle;
    type Output = egui::Response;

    fn style(_: &craft_ui::style::StyleCx<'_>, _: ReadsPartStyleKey) -> Self::Style {
        craft_ui_test_kit::contract::PlainStyle::default()
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn parts(&mut self, rect: Rect, cx: &mut craft_ui::contract::PartsCx<'_, Self>) {
        cx.part(READ_PART, rect).sense(Sense::CLICK).pointer_only("a test surface");
    }

    fn finish(self, cx: craft_ui::contract::Cx<'_, Self>) -> egui::Response {
        use craft_ui::contract::Pointer as _;
        self.read.set(Some(cx.part(READ_PART).press.phase));
        cx.response.clone()
    }
}

/// A component shown at a size past the extent limit shows nothing and declares no parts, so its parts read idle,
/// as in a run that stopped before the parts step (a canvas on a window wider than the limit reads its background).
/// Guards against such a run counting as parted and its part read failing.
#[trial]
fn a_part_read_in_a_run_too_large_to_show_is_idle() {
    let mut frames = Frames::new();
    let read = Cell::new(None);
    let wide = rect(0.0, 0.0, craft_ui::contract::MAX_EXTENT * 2.0, 32.0);
    frames.idle(2, &mut |ui: &mut Ui| {
        ReadsPart { common: craft_ui::contract::Common::new(), read: &read }.id_salt("wide").show_at(ui, wide);
    });
    assert!(matches!(read.get(), Some(PressPhase::Idle)), "the part reads idle: {:?}", read.get());
}

/// A leaf whose grip part is declared only while `declared` holds, and which records the grip's phases in `update`
/// through `part_if_declared`, as a timeline handle that scrolls out of view mid-drag reads its press.
#[derive(craft_ui::contract::Component)]
struct VanishingGrip<'a> {
    #[common]
    common: craft_ui::contract::Common,
    declared: &'a Cell<bool>,
    seen: &'a RefCell<Vec<PressPhase>>,
}

const GRIP_PART: craft_behavior::PartKey = craft_behavior::PartKey::new("grip");
const REST_PART: craft_behavior::PartKey = craft_behavior::PartKey::new("rest");

impl craft_ui::contract::Component for VanishingGrip<'_> {
    const ROLE: craft_ui::contract::Role = craft_ui::contract::Role::GROUP;
    type Style = craft_ui_test_kit::contract::PlainStyle;
    type Output = egui::Response;

    fn style(_: &craft_ui::style::StyleCx<'_>, _: VanishingGripStyleKey) -> Self::Style {
        craft_ui_test_kit::contract::PlainStyle::default()
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn parts(&mut self, rect: Rect, cx: &mut craft_ui::contract::PartsCx<'_, Self>) {
        // The rest of the surface keeps its own part, as a lane keeps its other clips while one handle goes.
        let (grip, rest) = rect.split_left_right_at_fraction(0.5);
        cx.part(REST_PART, rest).sense(Sense::CLICK).pointer_only("a test surface");
        if self.declared.get() {
            cx.part(GRIP_PART, grip).sense(Sense::DRAG).pointer_only("a test handle");
        }
    }

    fn update(&mut self, cx: &mut craft_ui::contract::Cx<'_, Self>) {
        use craft_ui::contract::Pointer as _;
        if let Some(result) = cx.part_if_declared(GRIP_PART)
            && result.press.phase.start().is_some()
        {
            self.seen.borrow_mut().push(result.press.phase);
        }
    }

    fn finish(self, cx: craft_ui::contract::Cx<'_, Self>) -> egui::Response {
        cx.response.clone()
    }
}

/// A drag whose part stops being declared mid-drag (scrolled out of view, shrunk to nothing) still reads the rest of
/// its press, so whatever the drag began gets its release. Before, the part read nothing once it was gone and the
/// release never came.
#[trial]
fn a_dragged_part_no_longer_declared_still_reads_its_release() {
    let mut frames = Frames::new();
    let declared = Cell::new(true);
    let seen = RefCell::new(Vec::new());
    let mut show = |ui: &mut Ui| {
        VanishingGrip { common: craft_ui::contract::Common::new(), declared: &declared, seen: &seen }
            .id_salt("grip")
            .show_at(ui, rect(10.0, 10.0, 40.0, 20.0));
    };
    let from = Pos2::new(20.0, 20.0);
    frames.frame(vec![], &mut show);
    frames.frame(vec![moved(from)], &mut show);
    frames.frame(vec![press(from)], &mut show);
    frames.frame(vec![moved(from + Vec2::new(30.0, 0.0))], &mut show);
    assert!(seen.borrow().iter().any(|phase| matches!(phase, PressPhase::DragStart { .. })), "the drag started: {:?}", seen.borrow());
    declared.set(false);
    frames.frame(vec![moved(from + Vec2::new(60.0, 0.0))], &mut show);
    frames.frame(vec![moved(from + Vec2::new(90.0, 0.0))], &mut show);
    frames.frame(vec![release(from + Vec2::new(90.0, 0.0))], &mut show);
    frames.frame(vec![], &mut show);
    let seen = seen.borrow();
    assert!(seen.iter().any(|phase| matches!(phase, PressPhase::Release { .. })), "the release reached the part: {seen:?}");
    assert!(!matches!(seen.last(), Some(PressPhase::Drag { .. })), "the press ended: {seen:?}");
}

/// What a click did to a part: where the part's activation came from, and where the part was asked for its menu and
/// whether by the pointer.
type ClickResult = (Option<FireSource>, Option<(Pos2, bool)>);

/// A leaf whose one part takes the clicks of every button, and which records what each click did to the part.
#[derive(craft_ui::contract::Component)]
struct ClickedPart<'a> {
    #[common]
    common: craft_ui::contract::Common,
    part_rect: Option<Rect>,
    /// Whether the leaf declares its part in this pass.
    declared: bool,
    seen: &'a RefCell<Vec<ClickResult>>,
    /// For each pass that recorded a context request of the component: whether it was made at the part.
    requests: &'a RefCell<Vec<bool>>,
}

const CLICKED_PART: craft_behavior::PartKey = craft_behavior::PartKey::new("clicked");

impl craft_ui::contract::Component for ClickedPart<'_> {
    const ROLE: craft_ui::contract::Role = craft_ui::contract::Role::GROUP;
    type Style = craft_ui_test_kit::contract::PlainStyle;
    type Output = egui::Response;

    fn style(_: &craft_ui::style::StyleCx<'_>, _: ClickedPartStyleKey) -> Self::Style {
        craft_ui_test_kit::contract::PlainStyle::default()
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn parts(&mut self, rect: Rect, cx: &mut craft_ui::contract::PartsCx<'_, Self>) {
        if !self.declared {
            return;
        }
        cx.part(CLICKED_PART, self.part_rect.unwrap_or(rect))
            .sense(Sense::CLICK | Sense::CONTEXT_CLICK | Sense::MIDDLE_CLICK)
            .pointer_only("a test button");
    }

    fn update(&mut self, cx: &mut craft_ui::contract::Cx<'_, Self>) {
        if !self.declared {
            return;
        }
        let did = (cx.part_activated(CLICKED_PART), cx.part_context_menu(CLICKED_PART));
        if did != (None, None) {
            self.seen.borrow_mut().push(did);
        }
    }

    fn finish(self, cx: craft_ui::contract::Cx<'_, Self>) -> egui::Response {
        if cx.context_requested() {
            self.requests.borrow_mut().push(cx.context_part() == Some(CLICKED_PART.into()));
        }
        cx.response.clone()
    }
}

/// Of a part that takes the clicks of every button, a primary or a middle click is an activation by the pointer, and a
/// secondary click asks for the part's menu and activates nothing.
#[trial]
fn a_secondary_click_on_a_part_asks_for_its_menu_and_activates_nothing() {
    type Button = fn(Pos2, bool) -> egui::Event;
    let mut frames = Frames::new();
    let (seen, requests) = (RefCell::new(Vec::new()), RefCell::new(Vec::new()));
    let mut show = |ui: &mut Ui| {
        ClickedPart { common: craft_ui::contract::Common::new(), part_rect: None, declared: true, seen: &seen, requests: &requests }
            .id_salt("clicked")
            .show_at(ui, rect(10.0, 10.0, 40.0, 20.0));
    };
    let at = Pos2::new(20.0, 20.0);
    let buttons: [(&str, Button, ClickResult); 3] = [
        ("primary", |at, down| if down { press(at) } else { release(at) }, (Some(FireSource::Pointer), None)),
        ("secondary", secondary, (None, Some((at, true)))),
        ("middle", middle, (Some(FireSource::Pointer), None)),
    ];
    frames.frame(vec![], &mut show);
    for (name, button, expected) in buttons {
        frames.frame(vec![moved(at)], &mut show);
        frames.frame(vec![button(at, true)], &mut show);
        frames.frame(vec![button(at, false)], &mut show);
        frames.frame(vec![], &mut show);
        assert_eq!(seen.take(), [expected], "what a click of the {name} button did");
        assert_eq!(requests.take(), if name == "secondary" { vec![true] } else { vec![] }, "the context requests of a click of the {name} button");
    }
}

/// A secondary click on a part while the primary button is down, on another part of the same body or on the part itself,
/// asks once for the menu of the part under the click, at the pointer, and for no other part's. A component that is
/// disabled by the release is not asked.
#[trial]
fn a_secondary_click_during_a_primary_press_asks_for_the_menu_of_the_part_under_it() {
    let (other, clicked) = (rect(10.0, 10.0, 40.0, 20.0), rect(60.0, 10.0, 40.0, 20.0));
    let at = clicked.center();
    let beside = Pos2::new(150.0, 40.0);
    // Where the primary press goes down, the events of the frame in which the secondary button comes up, the clicked
    // component's rect and whether it is enabled then, and where it is asked for its menu. It has a context request
    // only for one on the part.
    let cases = [
        ("on another part", other.center(), vec![secondary(at, false)], clicked, true, Some(at)),
        ("on the same part", at, vec![secondary(at, false)], clicked, true, Some(at)),
        ("on a part beyond its component", other.center(), vec![secondary(at, false)], rect(60.0, 10.0, 10.0, 20.0), true, Some(at)),
        ("and the primary button comes up in the same frame", other.center(), vec![secondary(at, false), release(at)], clicked, true, Some(at)),
        (
            "and the secondary button comes up beside the part",
            other.center(),
            vec![moved(beside), secondary(beside, false)],
            clicked,
            true,
            Some(beside),
        ),
        ("and the component is disabled by the release", other.center(), vec![secondary(at, false)], clicked, false, None),
    ];
    for (name, held, up, component_rect, enabled_at_release, asked_at) in cases {
        let mut frames = Frames::new();
        let enabled = Cell::new(true);
        let (on_other, on_clicked) = (RefCell::new(Vec::new()), RefCell::new(Vec::new()));
        let (of_other, of_clicked) = (RefCell::new(Vec::new()), RefCell::new(Vec::new()));
        let mut show = |ui: &mut Ui| {
            Panel::new().arena(true).id_salt("body").show_at(ui, rect(0.0, 0.0, 200.0, 60.0), |ui, _| {
                ClickedPart { common: craft_ui::contract::Common::new(), part_rect: None, declared: true, seen: &on_other, requests: &of_other }
                    .id_salt("other")
                    .show_at(ui, other);
                ClickedPart {
                    common: craft_ui::contract::Common::new(),
                    part_rect: Some(clicked),
                    declared: true,
                    seen: &on_clicked,
                    requests: &of_clicked,
                }
                .id_salt("clicked")
                .enabled(enabled.get())
                .show_at(ui, component_rect);
            });
        };
        frames.idle(2, &mut show);
        frames.frame(vec![moved(held)], &mut show);
        frames.frame(vec![press(held)], &mut show);
        frames.frame(vec![moved(at)], &mut show);
        frames.frame(vec![secondary(at, true)], &mut show);
        assert!(on_clicked.borrow().is_empty(), "{name}: the press alone asks for no menu");
        enabled.set(enabled_at_release);
        frames.frame(up, &mut show);
        frames.frame(vec![release(at)], &mut show);
        frames.idle(1, &mut show);
        let menus = |seen: &RefCell<Vec<ClickResult>>| seen.borrow().iter().filter_map(|(_, menu)| *menu).collect::<Vec<_>>();
        assert_eq!(menus(&on_clicked), asked_at.map(|at| (at, true)).into_iter().collect::<Vec<_>>(), "{name}: the part under the click");
        assert_eq!(menus(&on_other), [], "{name}: the other part");
        let requested = if asked_at == Some(at) { vec![true] } else { vec![] };
        assert_eq!(of_clicked.take(), requested, "{name}: the component's request, made at the part");
        assert!(of_other.borrow().is_empty(), "{name}: the other component has no request");
    }
}

/// What the app does for one frame while a primary press is on one part and a secondary press on another.
#[derive(Clone, Copy, PartialEq)]
enum AppChange {
    Nothing,
    HidesPrimary,
    HidesSecondary,
    DropsSecondaryPart,
    DisablesSecondary,
    DisablesBody,
    EndsPrimary,
    EndsSecondary,
}

/// A primary press on one part and a secondary press on another end independently: what ends one of them for its owner
/// leaves the other, and what ends every press ends both. A secondary press that ended asks for no menu at its release,
/// also where its part is back by then.
#[trial]
fn a_primary_and_a_secondary_press_on_two_parts_end_independently() {
    let (other, clicked) = (rect(10.0, 10.0, 40.0, 20.0), rect(60.0, 10.0, 40.0, 20.0));
    let (held, at) = (other.center(), clicked.center());
    let escape = craft_ui::testing::input::key_press(egui::Key::Escape, egui::Modifiers::NONE);
    // What the app does, the events of the frames in which it does, whether a primary press goes on, and whether the
    // secondary release asks for the menu.
    let rows = [
        ("nothing", AppChange::Nothing, vec![vec![]], true, true),
        ("the primary release", AppChange::Nothing, vec![vec![release(at)]], false, true),
        ("a new primary press", AppChange::Nothing, vec![vec![release(at)], vec![moved(held), press(held)], vec![moved(at)]], true, true),
        ("Escape", AppChange::Nothing, vec![vec![escape]], false, false),
        ("a lost focus", AppChange::Nothing, vec![vec![egui::Event::WindowFocused(false)]], false, false),
        ("the primary part is not shown", AppChange::HidesPrimary, vec![vec![]], false, true),
        ("the secondary component is not shown", AppChange::HidesSecondary, vec![vec![]], true, false),
        ("the secondary component drops its part", AppChange::DropsSecondaryPart, vec![vec![]], true, false),
        ("the secondary part is disabled", AppChange::DisablesSecondary, vec![vec![]], true, false),
        ("the body is disabled", AppChange::DisablesBody, vec![vec![]], false, false),
        ("the host ends the primary press", AppChange::EndsPrimary, vec![vec![]], false, true),
        ("the host ends the secondary press", AppChange::EndsSecondary, vec![vec![]], true, false),
    ];
    for (name, change, events, primary, asks) in rows {
        let mut frames = Frames::new();
        let now = Cell::new(AppChange::Nothing);
        let (on_other, on_clicked, requests) = (RefCell::new(Vec::new()), RefCell::new(Vec::new()), RefCell::new(Vec::new()));
        let ids = Cell::new((egui::Id::NULL, egui::Id::NULL));
        let mut show = |ui: &mut Ui| {
            let now = now.get();
            Panel::new().arena(true).id_salt("body").enabled(now != AppChange::DisablesBody).show_at(ui, rect(0.0, 0.0, 200.0, 60.0), |ui, _| {
                if now != AppChange::HidesPrimary {
                    let shown = ClickedPart {
                        common: craft_ui::contract::Common::new(),
                        part_rect: None,
                        declared: true,
                        seen: &on_other,
                        requests: &requests,
                    }
                    .id_salt("other")
                    .show_at(ui, other);
                    ids.set((shown.id, ids.get().1));
                }
                if now != AppChange::HidesSecondary {
                    let declared = now != AppChange::DropsSecondaryPart;
                    let shown =
                        ClickedPart { common: craft_ui::contract::Common::new(), part_rect: None, declared, seen: &on_clicked, requests: &requests }
                            .id_salt("clicked")
                            .enabled(now != AppChange::DisablesSecondary)
                            .show_at(ui, clicked);
                    ids.set((ids.get().0, shown.id));
                }
            });
        };
        frames.idle(2, &mut show);
        frames.frame(vec![moved(held)], &mut show);
        frames.frame(vec![press(held)], &mut show);
        frames.frame(vec![moved(at)], &mut show);
        frames.frame(vec![secondary(at, true)], &mut show);
        assert!(craft_ui::testing::pointer::press_captured(&frames.ctx), "{name}: the presses are held");
        match change {
            AppChange::EndsPrimary => craft_ui::primitives::cancel_press_of(&frames.ctx, ids.get().0),
            AppChange::EndsSecondary => craft_ui::primitives::cancel_press_of(&frames.ctx, ids.get().1),
            _ => now.set(change),
        }
        for events in events {
            frames.frame(events, &mut show);
        }
        now.set(AppChange::Nothing);
        frames.idle(2, &mut show);
        assert_eq!(craft_ui::testing::pointer::press_captured(&frames.ctx), primary || asks, "{name}: a press is still held");
        assert!(on_clicked.borrow().is_empty(), "{name}: nothing asks before the secondary release");
        frames.frame(vec![secondary(at, false)], &mut show);
        frames.idle(1, &mut show);
        assert_eq!(on_clicked.take(), if asks { vec![(None, Some((at, true)))] } else { vec![] }, "{name}: the secondary part");
        assert_eq!(craft_ui::testing::pointer::press_captured(&frames.ctx), primary, "{name}: the primary press");
        assert!(on_other.borrow().iter().all(|(_, menu)| menu.is_none()), "{name}: the primary part is asked for no menu");
    }
}
