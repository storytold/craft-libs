//! Animated values: state easing at step 12, the motion table, and the one repaint request.

use craft_behavior::{MotionMode, Sense};
use craft_ui::contract::{Animate as _, Common, Component, Cx, PaintUi, Props as _, Role, Show as _, Styled as _, spec};
use craft_ui::runtime::env::RootEnv;
use craft_ui::style::{Flags, StyleCx};
use craft_ui::testing::pointer::moved;
use craft_ui::testing::{Frames, trial};
use craft_ui_test_kit::contract::PlainStyle;
use egui::{Pos2, Response};
use std::cell::Cell;

/// A component that reports the hover value its paint saw.
#[derive(Component)]
struct Hovered<'a> {
    #[common]
    common: Common,
    seen: &'a Cell<f32>,
    history: Option<&'a Cell<(bool, bool, bool)>>,
}

impl Component for Hovered<'_> {
    const ROLE: Role = Role::BUTTON;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: HoveredStyleKey) -> PlainStyle {
        PlainStyle::min(egui::vec2(40.0, 20.0))
    }

    fn sense(&self) -> Sense {
        Sense::CLICK
    }

    fn parts(&mut self, _: egui::Rect, cx: &mut craft_ui::contract::PartsCx<'_, Self>) {
        if let Some(history) = self.history {
            history.set((cx.hovered(), false, false));
        }
    }

    fn paint(&mut self, _: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        use craft_ui::contract::Pointer as _;
        self.seen.set(cx.state().t.hover);
        if let Some(history) = self.history {
            let hover = cx.hover();
            history.set((history.get().0, hover.entered, hover.left));
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

/// State easing reaches its end value in steps, then asks for no further pass.
#[trial]
fn state_easing_reaches_its_end_value_and_stops_requesting_repaints() {
    let seen = Cell::new(0.0);
    let mut frames = Frames::new();
    let mut show = |ui: &mut egui::Ui| {
        Hovered { common: Common::new(), seen: &seen, history: None }.show(ui);
    };
    frames.idle(3, &mut show);
    assert_eq!(frames.repaint_delay(), None, "a resting component asks for nothing");
    let rest = seen.get();
    frames.frame(vec![moved(Pos2::new(10.0, 10.0))], &mut show);
    let mut values = vec![seen.get()];
    while frames.next_frame_asked() && values.len() < 60 {
        frames.frame(Vec::new(), &mut show);
        values.push(seen.get());
    }
    let end = seen.get();
    assert!(end > rest, "the hover value rose from {rest} to its end: {values:?}");
    assert!(values.iter().any(|v| *v > rest && *v < end), "it passed through values between: {values:?}");
    assert!(values.windows(2).all(|pair| pair[0] <= pair[1]), "it rose without stepping back: {values:?}");
    assert_eq!(frames.repaint_delay(), None, "once at its end it requests no repaint");
}

/// The animated value of a boolean that is on.
const ON: f32 = 1.0;
/// The animated value of a boolean that is off.
const OFF: f32 = 0.0;

/// A two-state control that reports the on value its paint saw.
#[derive(Component)]
struct Toggled<'a> {
    #[common]
    common: Common,
    on: bool,
    seen: &'a Cell<f32>,
}

impl Component for Toggled<'_> {
    const ROLE: Role = Role::BUTTON;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: ToggledStyleKey) -> PlainStyle {
        PlainStyle::min(egui::vec2(40.0, 20.0))
    }

    fn sense(&self) -> Sense {
        Sense::CLICK
    }

    fn flags(&self) -> Flags {
        if self.on { Flags::CHECKED } else { Flags::empty() }
    }

    fn paint(&mut self, _: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        self.seen.set(cx.state().t.on);
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

/// Shows a control at `(enabled, on)` until it rests, then one frame at each of `then`, `STEP` apart. Returns the on
/// value each of those frames painted, and whether the last one asked for another.
fn on_values(from: (bool, bool), then: &[(bool, bool)]) -> (Vec<f32>, bool) {
    /// Shorter than the check's fade.
    const STEP: f64 = 0.02;
    let (at, seen) = (Cell::new(from), Cell::new(OFF));
    let mut frames = Frames::new();
    frames.still_clock();
    let mut show = |ui: &mut egui::Ui| {
        let (enabled, on) = at.get();
        Toggled { common: Common::new(), on, seen: &seen }.enabled(enabled).show(ui);
    };
    frames.idle(3, &mut show);
    let mut values = Vec::new();
    for next in then {
        at.set(*next);
        frames.advance(STEP);
        frames.frame(Vec::new(), &mut show);
        values.push(seen.get());
    }
    (values, frames.next_frame_asked())
}

/// A control whose value changes in the pass that enables or disables it paints the new value at once: easing it would
/// paint the old value in the new look.
#[trial]
fn a_value_that_changes_with_the_enabled_state_does_not_ease() {
    assert_eq!(on_values((false, true), &[(true, false)]), (vec![OFF], false), "on and disabled, then off and enabled");
    assert_eq!(on_values((true, true), &[(false, false)]), (vec![OFF], false), "on and enabled, then off and disabled");
    assert_eq!(on_values((false, false), &[(true, true)]), (vec![ON], false), "off and disabled, then on and enabled");
}

/// A value under way when the control is enabled is at its end in that pass.
#[trial]
fn enabling_a_control_ends_the_ease_of_its_value() {
    let (values, asked) = on_values((false, true), &[(false, false), (false, false), (true, false)]);
    assert!(values[1] > OFF && values[1] < ON, "the value eases while the control stays disabled: {values:?}");
    assert_eq!((values[2], asked), (OFF, false), "and is at its end once the control is enabled: {values:?}");
}

/// A value that changes while the control stays enabled eases, also right after the pass that enabled it.
#[trial]
fn a_value_that_changes_on_its_own_eases() {
    let (values, asked) = on_values((false, true), &[(true, true), (true, false), (true, false)]);
    assert_eq!(values[0], ON, "enabling a control does not change its value");
    assert!(values[2] > OFF && values[2] < values[1], "the value moves toward off in steps: {values:?}");
    assert!(asked, "and asks for the next frame");
}

/// What a component's own animations returned in the last pass.
#[derive(Default)]
struct Seen {
    own_on: Cell<f32>,
    travel: Cell<f32>,
    presence: Cell<Option<(f32, bool, bool)>>,
    phase: Cell<Option<Option<f32>>>,
}

/// Animates `on` itself (a name the pipeline's state mix also uses), a travel toward `arrived`, a presence and a loop
/// phase.
#[derive(Component)]
struct Animator<'a> {
    #[common]
    common: Common,
    open: bool,
    arrived: bool,
    seen: &'a Seen,
}

impl Component for Animator<'_> {
    const ROLE: Role = Role::None;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: AnimatorStyleKey) -> PlainStyle {
        PlainStyle::min(egui::vec2(40.0, 20.0))
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        self.seen.own_on.set(cx.anim_bool("on", true, spec::HOVER));
        self.seen.travel.set(cx.anim_bool("travel", self.arrived, spec::MOVE));
        let presence = cx.presence("panel", self.open, spec::OPEN_FADE);
        self.seen.presence.set(Some((presence.t, presence.visible, presence.exiting)));
        self.seen.phase.set(Some(cx.phase(1.0, None)));
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

/// A component's own `on` animation and the pipeline's `on` state are different tweens: neither retargets the other,
/// so both settle.
#[trial]
fn a_component_animating_on_does_not_fight_the_state_mix() {
    let seen = Seen::default();
    let mut frames = Frames::new();
    let mut show = |ui: &mut egui::Ui| {
        Animator { common: Common::new(), open: true, arrived: false, seen: &seen }.show(ui);
    };
    frames.idle(60, &mut show);
    assert_eq!(seen.own_on.get(), ON, "the component's own value stays at its target");
    let loop_only = frames.repaint_delay();
    assert!(loop_only.is_some(), "the loop phase keeps asking for passes");
    let mut frames = Frames::new();
    frames.root(RootEnv::default().motion(MotionMode::Reduced));
    frames.idle(60, &mut show);
    assert_eq!(frames.repaint_delay(), None, "with no loop under reduced motion, nothing is left to animate");
}

/// Under reduced motion the motion table's rows hold: a travel is at its end in the frame its target changes and a
/// loop paints its still frame, while the fades (the hover state mix, a presence that opens) still ease, then settle
/// and ask for no further pass.
#[trial]
fn reduced_motion_snaps_travel_and_loops_and_runs_fades() {
    let hover = Cell::new(0.0);
    let seen = Seen::default();
    let (open, arrived) = (Cell::new(false), Cell::new(false));
    let mut frames = Frames::new();
    frames.root(RootEnv::default().motion(MotionMode::Reduced));
    let mut show = |ui: &mut egui::Ui| {
        Hovered { common: Common::new(), seen: &hover, history: None }.show(ui);
        Animator { common: Common::new(), open: open.get(), arrived: arrived.get(), seen: &seen }.show(ui);
    };
    frames.idle(3, &mut show);
    assert_eq!(seen.phase.get(), Some(None), "a loop paints its still frame");
    let rest = hover.get();

    // The travel's target, the pointer over the hovered component and the panel change in one frame; the hover reads
    // a pass later.
    open.set(true);
    arrived.set(true);
    frames.frame(vec![moved(Pos2::new(10.0, 10.0))], &mut show);
    assert_eq!(seen.travel.get(), ON, "the travel is at its end in the frame its target changed");
    frames.frame(Vec::new(), &mut show);
    let presence = seen.presence.get();
    assert!(matches!(presence, Some((t, true, false)) if t < ON), "the panel fades in, shown and not leaving: {presence:?}");
    assert!(frames.repaint_delay().is_some(), "the fades are still easing and ask for the next pass");

    let mut passes = 0;
    while frames.repaint_delay().is_some() && passes < 120 {
        frames.frame(Vec::new(), &mut show);
        passes += 1;
    }
    assert_eq!(frames.repaint_delay(), None, "the fades settle and stop asking for passes");
    assert!(hover.get() > rest, "the hover rose from {rest}");
    let shown = seen.presence.get();
    assert!(matches!(shown, Some((t, true, false)) if t >= ON), "the panel is fully shown: {shown:?}");
    assert_eq!(seen.travel.get(), ON, "the travel stayed at its end");
}

/// A component that follows a target it is given.
#[derive(Component)]
struct Follower<'a> {
    #[common]
    common: Common,
    target: f32,
    seen: &'a Cell<f32>,
}

impl Component for Follower<'_> {
    const ROLE: Role = Role::None;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: FollowerStyleKey) -> PlainStyle {
        PlainStyle::min(egui::vec2(40.0, 20.0))
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        self.seen.set(cx.anim("at", self.target, spec::FOLLOW));
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

/// A follow at rest starts in the frame its target moves, however long it rested; one under way keeps moving in every
/// frame its target moves on.
#[trial]
fn a_follow_starts_when_its_target_moves_and_keeps_up_while_it_moves_on() {
    let seen = Cell::new(0.0);
    let target = Cell::new(0.0);
    let mut frames = Frames::new();
    let mut show = |ui: &mut egui::Ui| {
        Follower { common: Common::new(), target: target.get(), seen: &seen }.show(ui);
    };
    frames.idle(3, &mut show);
    frames.advance(5.0);
    let mut last = 0.0;
    for frame in 0..10 {
        target.set(target.get() + 100.0);
        frames.frame(Vec::new(), &mut show);
        let now = seen.get();
        if frame == 0 {
            assert_eq!(now, 0.0, "the five seconds at rest are no part of the way");
        } else {
            assert!(now > last && now < target.get(), "frame {frame}: from {last} to {now} on the way to {}", target.get());
        }
        last = now;
    }
    frames.advance(2.0);
    frames.frame(Vec::new(), &mut show);
    assert_eq!(seen.get(), target.get(), "it arrives");
}

/// A component that moves toward `target` and reports where its paint drew it.
#[derive(Component)]
struct Mover<'a> {
    #[common]
    common: Common,
    target: f32,
    seen: &'a Cell<f32>,
}

impl Component for Mover<'_> {
    const ROLE: Role = Role::GROUP;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: MoverStyleKey) -> PlainStyle {
        PlainStyle::min(egui::vec2(40.0, 20.0))
    }

    fn paint(&mut self, _: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        self.seen.set(cx.anim("at", self.target, spec::MOVE));
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

/// The same component in two windows under one id (a tab strip in each document window) keeps each window's value:
/// neither window chases the other's target.
#[trial]
fn a_component_in_two_windows_animates_in_each_on_its_own() {
    use craft_ui::contract::Props as _;
    let windows = craft_ui_test_kit::windows::Windows::new();
    let (root, child) = (Cell::new(f32::NAN), Cell::new(f32::NAN));
    let mut intermediate = false;
    for i in 0..60 {
        windows.frame(vec![], vec![], |ui| {
            Mover { common: Common::new(), target: 0.0, seen: &root }.id(egui::Id::unique("strip")).show(ui);
            ui.ctx().show_viewport_immediate(egui::ViewportId::from_hash_of("child"), egui::ViewportBuilder::default(), |cui, _| {
                Mover { common: Common::new(), target: if i < 30 { 100.0 } else { 200.0 }, seen: &child }.id(egui::Id::unique("strip")).show(cui);
            });
        });
        assert_eq!(root.get(), 0.0);
        if i < 30 {
            assert_eq!(child.get(), 100.0);
        } else {
            intermediate |= child.get() > 100.0 && child.get() < 200.0;
        }
    }
    assert!(intermediate, "the child eased toward the new target");
    assert_eq!(child.get(), 200.0);
}

/// The same component in two windows under one id, hovered in one of them only: the hover fade runs to its end there
/// and the other window's copy stays at rest, rather than both retargeting one shared tween each pass.
#[trial]
fn a_component_hovered_in_one_of_two_windows_eases_there_only() {
    use craft_ui::contract::Props as _;
    let windows = craft_ui_test_kit::windows::Windows::new();
    let (root, child) = (Cell::new(f32::NAN), Cell::new(f32::NAN));
    let (root_history, child_history) = (Cell::default(), Cell::default());
    let mut show = |ui: &mut egui::Ui| {
        Hovered { common: Common::new(), seen: &root, history: Some(&root_history) }.id(egui::Id::unique("strip")).show(ui);
        ui.ctx().show_viewport_immediate(egui::ViewportId::from_hash_of("child"), egui::ViewportBuilder::default(), |cui, _| {
            Hovered { common: Common::new(), seen: &child, history: Some(&child_history) }.id(egui::Id::unique("strip")).show(cui);
        });
    };
    windows.frame(vec![], vec![], &mut show);
    windows.frame(vec![moved(Pos2::new(10.0, 10.0))], vec![], &mut show);
    for _ in 0..60 {
        windows.frame(vec![], vec![], &mut show);
    }
    assert_eq!((root.get(), child.get()), (ON, 0.0), "the hovered window reached full hover, the other stayed at rest");
    assert_eq!(root_history.get(), (true, false, false), "a steady hover enters only once");
    assert_eq!(child_history.get(), (false, false, false), "the pointer never left a control it never entered");
}

/// Show the child before the parent's staged value is committed. Both runs use the same component id.
#[derive(Component)]
struct NestedStrip<'a> {
    #[common]
    common: Common,
    child: Option<&'a Cell<[f32; 3]>>,
    open: bool,
    seen: &'a Cell<[f32; 3]>,
}

impl Component for NestedStrip<'_> {
    const ROLE: Role = Role::BUTTON;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: NestedStripStyleKey) -> PlainStyle {
        PlainStyle::min(egui::vec2(40.0, 20.0))
    }

    fn sense(&self) -> Sense {
        Sense::CLICK
    }

    fn paint(&mut self, _: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        use craft_ui::contract::Props as _;
        let named = cx.anim_bool("named", self.open, spec::MOVE);
        let presence = cx.presence_keyed("tabs", 1, self.open, (), spec::OPEN_FADE);
        self.seen.set([cx.state().t.hover, named, presence.t]);
        if let Some(child) = self.child {
            cx.response.ctx.show_viewport_immediate(egui::ViewportId::from_hash_of("child"), egui::ViewportBuilder::default(), |ui, _| {
                NestedStrip { common: Common::new(), child: None, open: self.open, seen: child }.id(egui::Id::unique("strip")).show(ui);
            });
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

#[trial]
fn nested_window_keeps_its_hover_and_starts_fresh_after_close() {
    use craft_ui::contract::Props as _;
    let windows = craft_ui_test_kit::windows::Windows::new();
    let (parent, child) = (Cell::new([0.0; 3]), Cell::new([0.0; 3]));
    let draw = |show, open, events| {
        windows.frame(vec![], events, |ui| {
            NestedStrip { common: Common::new(), child: if show { Some(&child) } else { None }, open, seen: &parent }
                .id(egui::Id::unique("strip"))
                .show(ui);
        });
    };
    draw(true, true, vec![]);
    draw(true, true, vec![moved(Pos2::new(10.0, 10.0))]);
    let mut eased = false;
    for _ in 0..30 {
        draw(true, true, vec![]);
        eased |= child.get()[0] > 0.0 && child.get()[0] < ON;
    }
    assert!(eased, "the parent's write-back must preserve the child's hover history");
    assert_eq!(child.get(), [ON, ON, ON]);
    assert_eq!(parent.get(), [0.0, ON, ON]);
    draw(false, false, vec![]);
    draw(false, false, vec![]);
    draw(true, false, vec![]);
    assert_eq!(child.get(), [0.0; 3], "a closed viewport keeps no state, named or keyed animation");
    assert!(parent.get()[1] > 0.0 && parent.get()[1] < ON, "the original window keeps easing");
}

#[trial]
fn a_capture_of_a_child_window_keeps_its_named_and_keyed_motion() {
    use craft_ui::contract::Props as _;
    use craft_ui::runtime::memory::fork_into;
    let windows = craft_ui_test_kit::windows::Windows::new();
    let mut capture = Frames::new();
    let shown = Cell::new([0.0; 3]);
    let show = |ui: &mut egui::Ui, open| {
        NestedStrip { common: Common::new(), child: None, open, seen: &shown }.id(egui::Id::unique("strip")).show(ui);
    };
    windows.frame(vec![], vec![], |ui| {
        show(ui, false);
        ui.ctx().show_viewport_immediate(egui::ViewportId::from_hash_of("child"), egui::ViewportBuilder::default(), |child, _| {
            show(child, true);
            fork_into(child.ctx(), &capture.ctx).unwrap();
        });
    });
    capture.frame(vec![], |ui| show(ui, false));
    let [_, named, keyed] = shown.get();
    assert!(named > 0.0 && keyed > 0.0, "the capture fades from the child's values: {named}, {keyed}");
}

#[trial]
fn a_capture_starts_its_own_frame_of_keys_even_at_the_same_frame_number() {
    use craft_ui::contract::{ContainerProps, Props as _, ShowContainer as _};
    use craft_ui::runtime::memory::fork_into;
    use craft_ui_test_kit::body::Slab;
    let (mut original, mut capture) = (Frames::new(), Frames::new());
    let seen = Cell::new((0.0, None));
    let draw = |ui: &mut egui::Ui, key: u8| {
        Slab::new(ContainerProps::new()).id(egui::Id::unique("strip")).show(ui, |_, cx| {
            let item = cx.presence_keyed("tabs", key, true, key, spec::OPEN_FADE);
            let mut exiting = cx.exiting::<u8>("tabs", spec::OPEN_FADE);
            seen.set((item.t, exiting.pop().map(|(_, key)| key)));
        });
    };
    original.frame(vec![], |ui| draw(ui, 1));
    fork_into(&original.ctx, &capture.ctx).unwrap();
    capture.frame(vec![], |ui| draw(ui, 2));
    let (progress, leaving) = seen.get();
    assert_eq!(leaving, Some(1), "the old tab starts leaving on the first frame");
    assert!(progress.abs() < f32::EPSILON, "the replacement starts closed: {progress}");
}

#[trial]
fn a_capture_keeps_a_childs_progress_on_an_earlier_clock() {
    use craft_ui::contract::Props as _;
    use craft_ui::runtime::memory::fork_into;
    let windows = craft_ui_test_kit::windows::Windows::new();
    let seen = Cell::new(0.0);
    let show = |ui: &mut egui::Ui, target| {
        Mover { common: Common::new(), target, seen: &seen }.id(egui::Id::unique("strip")).show(ui);
    };
    for step in 0..30 {
        windows.frame(vec![], vec![], |ui| {
            ui.ctx().show_viewport_immediate(egui::ViewportId::from_hash_of("child"), egui::ViewportBuilder::default(), |child, _| {
                show(child, if step == 0 { 0.0 } else { 100.0 });
                if step == 4 || step == 29 {
                    let before = seen.get();
                    let mut capture = Frames::new();
                    fork_into(child.ctx(), &capture.ctx).unwrap();
                    capture.frame(vec![], |ui| show(ui, 100.0));
                    assert_eq!(seen.get(), before, "the capture shows the current child value at step {step}");
                    capture.advance(0.25);
                    capture.frame(vec![], |ui| show(ui, 100.0));
                    assert_eq!(seen.get(), 100.0, "the capture advances on its own clock");
                }
            });
        });
    }
    assert_eq!(seen.get(), 100.0);
}

#[trial]
fn a_fork_keeps_its_snapshot_when_dropping_an_old_slot_replaces_the_source() {
    use craft_ui::contract::{Props as _, Remember as _};
    use craft_ui::runtime::memory::fork_into;
    use craft_ui::testing::memory::Stage;
    use std::sync::Arc;
    struct Replace(egui::Context, egui::Context);
    impl Drop for Replace {
        fn drop(&mut self) {
            fork_into(&self.0, &self.1).unwrap();
        }
    }

    let windows = craft_ui_test_kit::windows::Windows::new();
    let (mut original, mut capture) = (Frames::new(), Frames::new());
    let shown = Cell::new(0.0);
    let show = |ui: &mut egui::Ui, target| {
        Mover { common: Common::new(), target, seen: &shown }.id(egui::Id::unique("strip")).show(ui);
    };
    original.frame(vec![], |ui| show(ui, 100.0));
    capture.frame(vec![], |ui| {
        let mut stage = Stage::open(ui.ctx(), egui::Id::unique("old"));
        stage.keep::<Option<Arc<Replace>>>().get_or_insert_with(|| Arc::new(Replace(windows.ctx.clone(), original.ctx.clone())));
        stage.finish();
    });
    let copied = Cell::new(false);
    windows.frame(vec![], vec![], |ui| {
        ui.ctx().show_viewport_immediate(egui::ViewportId::from_hash_of("child"), egui::ViewportBuilder::default(), |_, _| {
            if !copied.replace(true) {
                fork_into(&original.ctx, &capture.ctx).unwrap();
            }
        });
    });
    capture.frame(vec![], |ui| show(ui, 0.0));
    assert_eq!(shown.get(), 100.0, "the registry and values belong to the same snapshot");
}
