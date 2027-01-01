//! The frame loop: installed options, the one-press rule, the per-frame output, the command states a settled memoized
//! view shows, and the ids of what follows a view that did not run.

use craft_ui::contract::{
    CommandSet, Common, Component, Container, ContainerProps, Cx, Lazy, MemoProps, MemoView, Mount, Overlay, Props as _, Role, Scroll, Show as _,
    ShowContainer as _,
};
use craft_ui::runtime::commands::{CommandGate, CommandInput, CommandRef};
use craft_ui::style::StyleCx;
use craft_ui::testing::layout::{Block, in_region};
use craft_ui::testing::{Frames, MemoRun, is_measuring, last_frame_memo_runs, trial};
use craft_ui_test_kit::body::Slab;
use craft_ui_test_kit::contract::{PlainStyle, Probe, Seen};
use egui::{Event, Id, Modifiers, PointerButton, Pos2, Rect, Response, Ui, Vec2};
use std::cell::{Cell, RefCell};

const AT: Pos2 = Pos2::new(20.0, 12.0);

fn press(pressed: bool) -> Event {
    Event::PointerButton { pos: AT, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE }
}

fn kinds(events: &[Event]) -> Vec<&'static str> {
    events
        .iter()
        .map(|event| match event {
            Event::PointerButton { pressed: true, .. } => "press",
            Event::PointerButton { pressed: false, .. } => "release",
            Event::PointerMoved(_) => "move",
            _ => "other",
        })
        .collect()
}

/// What a body shows after a memoized view has the same ids in a pass that runs the view and in one that replays it.
#[trial]
fn what_follows_a_memoized_view_keeps_its_ids_as_the_view_replays() {
    let mut frames = Frames::new();
    let version = Cell::new(0_u32);
    let after = RefCell::new(Vec::new());
    let mut show = |ui: &mut Ui| {
        in_region(ui, Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(200.0, 100.0)), |ui| {
            let _ = MemoView::new("view", version.get(), |_: &mut u32, ui: &mut Ui| {
                Block::new(Vec2::new(40.0, 20.0)).show(ui);
            })
            .show(ui);
            if !ui.is_sizing_pass() && !is_measuring(ui.ctx()) {
                after.borrow_mut().push(ui.next_auto_id());
            }
        });
    };
    let runs = |frames: &Frames| -> Vec<MemoRun> { last_frame_memo_runs(&frames.ctx).into_iter().map(|(_, _, run)| run).collect() };
    frames.idle(10, &mut show);
    assert_eq!(runs(&frames), [MemoRun::Replayed], "the settled view replays");
    let replayed = after.take().pop().expect("the body showed");
    version.set(1);
    frames.frame(vec![], &mut show);
    assert!(runs(&frames).contains(&MemoRun::Ran), "the changed view runs");
    assert_eq!(after.borrow().first(), Some(&replayed), "the id after the view that ran");
}

/// What a scrolled body shows after a child out of view has the same ids once the child is in view and runs.
#[trial]
fn what_follows_a_child_out_of_view_keeps_its_ids_as_the_child_runs() {
    let mut frames = Frames::new();
    let reveal = Cell::new(false);
    let after = Cell::new(None);
    let mut show = |ui: &mut Ui| {
        in_region(ui, Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(200.0, 100.0)), |ui| {
            Slab::new(ContainerProps::new().scroll(Scroll::vertical())).id_salt("body").show(ui, |ui, _| {
                Block::new(Vec2::new(40.0, 600.0)).show(ui);
                let ran = Cell::new(false);
                Lazy::new("child", 20.0).reveal(reveal.get()).show(ui, |ui| {
                    ran.set(true);
                    Block::new(Vec2::new(40.0, 20.0)).show(ui);
                });
                if !ui.is_sizing_pass() && !is_measuring(ui.ctx()) {
                    after.set(Some((ran.get(), ui.next_auto_id())));
                }
            });
        });
    };
    frames.idle(10, &mut show);
    let (ran, skipped) = after.get().expect("the body showed");
    assert!(!ran, "the child starts out of view");
    reveal.set(true);
    frames.idle(1, &mut show);
    reveal.set(false);
    frames.idle(60, &mut show);
    assert_eq!(after.get(), Some((true, skipped)), "the child in view ran, and the id after it is the one it had");
}

/// H0: a pass carries at most one press, as its last pointer event; later events lead the next frame, and a
/// discard pass receives none of the held events.
#[trial]
fn one_press_per_pass_and_a_discard_pass_gets_no_held_events() {
    let mut frames = Frames::new();
    let seen = std::cell::RefCell::new(Vec::<Vec<&'static str>>::new());
    let run = |frames: &mut Frames, events: Vec<Event>, discard_first: bool| {
        seen.borrow_mut().clear();
        let mut first = true;
        frames.frame(events, |ui| {
            seen.borrow_mut().push(kinds(&ui.input(|i| i.events.clone())));
            if discard_first && std::mem::take(&mut first) {
                ui.ctx().request_discard("test");
            }
        });
        seen.borrow().clone()
    };
    assert_eq!(run(&mut frames, vec![Event::PointerMoved(AT), press(true), press(false)], false), vec![vec!["move", "press"]]);
    assert_eq!(run(&mut frames, vec![], false), vec![vec!["release"]], "the release comes one pass after its press");
    assert_eq!(
        run(&mut frames, vec![press(true), press(false), press(true)], true),
        vec![vec!["press"], vec![]],
        "the discard pass receives no held events"
    );
    assert_eq!(run(&mut frames, vec![], false), vec![vec!["release", "press"]], "the held events lead the next frame, and its own press is the last");
    assert_eq!(run(&mut frames, vec![], false), vec![Vec::<&str>::new()]);
}

/// The system's modal takes new input and any interaction a previous frame deferred. Key and pointer releases
/// still reach the app, and closing the modal never replays the buttons that were pressed while it was open.
#[trial]
fn an_external_modal_discards_new_and_deferred_input() {
    use craft_ui::runtime::env::RootEnv;
    use craft_ui::runtime::frame::{FrameInput, set_input};

    let mut frames = Frames::new();
    let mut run = |open, events| {
        set_input(&frames.ctx, FrameInput::new(RootEnv::default()).external_modal(open));
        let mut seen = Vec::new();
        frames.frame_without_input(events, |ui| {
            seen = kinds(&ui.input(|i| i.events.clone()));
        });
        seen
    };
    assert_eq!(run(false, vec![press(true), press(false), press(true)]), ["press"]);
    assert_eq!(
        run(true, vec![Event::PointerMoved(AT), Event::Text("held by the dialog".to_owned()), Event::Zoom(1.1), press(true)]),
        ["release", "move"],
        "only release and position updates reach the app"
    );
    assert!(run(false, vec![]).is_empty(), "the modal's presses and text are never delivered later");
    assert_eq!(run(false, vec![press(true)]), ["press"], "normal input resumes when the dialog closes");
}

#[trial]
fn an_external_modal_keeps_touch_teardown() {
    use craft_host::target::ShellInfo;
    use craft_ui::runtime::InstallSpec;
    use craft_ui::runtime::env::RootEnv;
    use craft_ui::runtime::frame::{FrameInput, set_input};
    use craft_ui::runtime::keys::{claim_alt_tap, take_alt_tap};
    use craft_ui::testing::focus::named_id;
    use craft_ui::testing::windows::FakeSystem;
    use egui::{TouchDeviceId, TouchId, TouchPhase};
    use std::sync::Arc;

    for phase in [TouchPhase::End, TouchPhase::Cancel] {
        let mut frames = Frames::uninstalled();
        let system = Arc::new(FakeSystem::new());
        system.set_buttons_held(None);
        craft_ui::install(&frames.ctx, InstallSpec::new(ShellInfo::default(), system)).unwrap();
        let touch = |id, phase| Event::Touch { device_id: TouchDeviceId(1), id: TouchId(id), phase, pos: AT, force: None };
        let tool = named_id("external modal touch Alt tool");
        let taps = Cell::new(0);
        let mut step = |external, events| {
            set_input(&frames.ctx, FrameInput::new(RootEnv::default()).external_modal(external));
            frames.frame_without_input(events, |ui| {
                taps.set(taps.get() + usize::from(take_alt_tap(ui.ctx(), tool)));
                claim_alt_tap(ui.ctx(), tool);
            });
        };
        let alt_down = || vec![Event::ModifiersChanged(Modifiers::ALT)];
        let alt_up = || vec![Event::ModifiersChanged(Modifiers::NONE)];
        step(false, vec![]);
        step(false, vec![touch(1, TouchPhase::Start), Event::PointerMoved(AT), press(true)]);
        step(false, alt_down());
        step(false, alt_up());
        step(false, vec![]);
        assert_eq!(taps.get(), 0, "Alt is a drag modifier while the touch holds the primary button");
        step(true, vec![touch(2, TouchPhase::Start), touch(1, phase), Event::PointerGone]);
        step(false, alt_down());
        step(false, alt_up());
        step(false, vec![]);
        assert_eq!(taps.get(), 1, "Alt is a standalone tap after a touch ends under the dialog");
    }
}

/// A control keeps its enabled appearance while the system dialog ends a press that began in the app.
#[trial]
fn an_external_modal_cancels_a_press_that_has_already_started() {
    use craft_behavior::{PressCancel, PressPhase};
    use craft_ui::runtime::env::RootEnv;
    use craft_ui::runtime::frame::{FrameInput, set_input};

    let mut frames = Frames::new();
    let seen = RefCell::new(Seen::default());
    let mut run = |open, events| {
        set_input(&frames.ctx, FrameInput::new(RootEnv::default()).external_modal(open));
        frames.frame_without_input(events, |ui| {
            Probe::new(&seen).show(ui);
        });
    };
    run(false, vec![]);
    run(false, vec![]);
    let pos = seen.borrow().rect.center();
    let button = |pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    run(false, vec![Event::PointerMoved(pos), button(true)]);
    assert!(seen.borrow().press.iter().any(|phase| matches!(phase, PressPhase::Down { .. })), "the probe held the first press");

    run(true, vec![button(false)]);
    assert!(seen.borrow().press.iter().any(|phase| matches!(phase, PressPhase::Cancel { reason: PressCancel::Host, .. })));
    assert!(seen.borrow().enabled, "the control retains the enabled appearance");
    assert_eq!(seen.borrow().activations, 0, "the old press cannot become a click behind the dialog");

    run(false, vec![button(true)]);
    run(false, vec![button(false)]);
    assert_eq!(seen.borrow().activations, 1, "the control takes a new click when the dialog closes");
}

/// Pass-local state: inside a pass the pipeline looks up no service in context data per run, and each run reaches the
/// pass state and the pass's facts through its component tree's binding, so a settled pass of forty command-bound
/// leaves (each registers the command it shows, a per-viewport record) makes as many lookups and unbound reads as one
/// of ten.
#[trial]
fn a_settled_pass_looks_up_as_many_services_for_forty_leaves_as_for_ten() {
    use craft_ui::runtime::egui::memory::service_lookups;
    use craft_ui::testing::unbound_pass_state_reads;
    use craft_ui_test_kit::contract::Panel;
    let settled_lookups = |leaves: usize| {
        let mut frames = Frames::new();
        let mut show = |ui: &mut egui::Ui| {
            Panel::new().id_salt("leaves").show(ui, |ui, _| {
                for at in 0..leaves {
                    let seen = std::cell::RefCell::new(Seen::default());
                    Probe::new(&seen).label(format!("Leaf {at}")).command(Shown::Apply).show(ui);
                }
            });
        };
        for _ in 0..3 {
            frames.frame(vec![], &mut show);
        }
        let (lookups, unbound) = (service_lookups(), unbound_pass_state_reads());
        frames.frame(vec![], &mut show);
        (service_lookups() - lookups, unbound_pass_state_reads() - unbound)
    };
    let ((ten, ten_unbound), (forty, forty_unbound)) = (settled_lookups(10), settled_lookups(40));
    assert_eq!(ten, forty, "context-data lookups grow with the runs: {ten} for ten leaves, {forty} for forty");
    assert_eq!(ten_unbound, forty_unbound, "unbound pass-state reads grow with the runs: {ten_unbound} for ten leaves, {forty_unbound} for forty");
}

/// Two leaves under one memoized view.
#[derive(MemoProps)]
struct Pair {}

fn pair(_: &mut Pair, ui: &mut Ui) {
    for at in 0..2 {
        let seen = RefCell::new(Seen::default());
        Probe::new(&seen).label(format!("Leaf {at}")).show(ui);
    }
}

/// The cost of a settled frame does not grow with what it replays: memoized views shown outside every component reach
/// the pass state through a binding, as a component's run does, so a settled frame of sixteen replayed views makes as
/// many unbound pass-state reads as one of four, and neither records a memory slot again.
#[trial]
fn a_settled_frame_of_sixteen_memo_views_costs_as_many_unbound_reads_as_four() {
    use craft_ui::testing::memory::records_written;
    use craft_ui::testing::unbound_pass_state_reads;
    let settled = |views: usize| {
        let mut frames = Frames::new();
        let mut show = |ui: &mut egui::Ui| {
            for at in 0..views {
                MemoView::new(("pair", at), Pair {}, pair).show(ui);
            }
        };
        frames.idle(30, &mut show);
        let (unbound, records) = (unbound_pass_state_reads(), records_written(&frames.ctx));
        frames.frame(vec![], &mut show);
        let replayed = last_frame_memo_runs(&frames.ctx).iter().filter(|(_, _, run)| *run == MemoRun::Replayed).count();
        (unbound_pass_state_reads() - unbound, records_written(&frames.ctx) - records, replayed)
    };
    let ((four, four_records, four_replayed), (sixteen, sixteen_records, sixteen_replayed)) = (settled(4), settled(16));
    assert!(four_replayed >= 4 && sixteen_replayed >= 16, "the views replay: {four_replayed} of four, {sixteen_replayed} of sixteen");
    assert_eq!(four, sixteen, "unbound pass-state reads grow with the replays: {four} for four views, {sixteen} for sixteen");
    assert_eq!((four_records, sixteen_records), (0, 0), "a settled frame records memory slots again");
}

/// The place env: a run takes the env its parent installed for its `Ui` from its caller, or walks the `Ui` stack for it
/// once where app code shows it, and every step and layout helper of the run reads it from there. A pass of forty
/// leaves in a panel walks no more often per run than one of ten: at most once.
#[trial]
fn a_run_walks_its_ui_stack_for_its_env_at_most_once() {
    use craft_ui::testing::{env_walks, last_pass_runs};
    use craft_ui_test_kit::contract::Panel;
    let walks_and_runs = |leaves: usize| {
        let mut frames = Frames::new();
        let mut show = |ui: &mut egui::Ui| {
            Panel::new().id_salt("leaves").show(ui, |ui, _| {
                for at in 0..leaves {
                    let seen = std::cell::RefCell::new(Seen::default());
                    Probe::new(&seen).label(format!("Leaf {at}")).show(ui);
                }
            });
        };
        for _ in 0..3 {
            frames.frame(vec![], &mut show);
        }
        let walks = env_walks();
        assert_eq!(frames.frame(vec![], &mut show), 1, "the settled frame is one pass");
        let runs: u32 = last_pass_runs(&frames.ctx).iter().map(|(_, runs)| runs).sum();
        (env_walks() - walks, u64::from(runs))
    };
    let ((ten, ten_runs), (forty, forty_runs)) = (walks_and_runs(10), walks_and_runs(40));
    assert!(forty_runs > ten_runs, "the leaves run in the pass: {ten_runs} runs for ten leaves, {forty_runs} for forty");
    assert!(
        forty - ten <= forty_runs - ten_runs,
        "env walks grow faster than the runs: {ten} walks in {ten_runs} runs for ten leaves, {forty} in {forty_runs} for forty"
    );
}

/// An egui UI the runtime plugin does not hook (an app that shows craft components in its own egui code): each
/// component's run, and each `Env::of` walk outside a component, holds the pass state once and reads it through the
/// binding, so a frame of eight leaves makes as many unbound pass-state reads as a frame of one.
#[trial]
fn components_in_an_unhooked_egui_ui_read_the_pass_state_through_a_binding() {
    use craft_ui::testing::unbound_pass_state_reads;
    let ctx = egui::Context::default();
    let mut frames = Vec::new();
    for leaves in [1, 8, 1, 8] {
        let before = unbound_pass_state_reads();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            for at in 0..leaves {
                let seen = RefCell::new(Seen::default());
                Probe::new(&seen).label(format!("Leaf {at}")).show(ui);
            }
        });
        output.textures_delta.clear();
        frames.push((leaves, unbound_pass_state_reads() - before));
    }
    let (one, eight) = (frames[2].1, frames[3].1);
    assert_eq!(one, eight, "unbound pass-state reads grow with the leaves (leaves, reads per frame): {frames:?}");
}

/// In an egui UI the runtime plugin does not hook, each top-level show (a leaf's or a container's, at its flow or at a
/// rect, with a tip or without, a popup layer's included) takes the pass state out of the context once for its
/// environment lookup, setup, run and teardown together.
#[trial]
fn each_top_level_show_in_an_unhooked_egui_ui_acquires_the_pass_state_once() {
    use craft_ui::testing::pass_state_acquisitions;
    let acquisitions = |ui: &mut Ui, show: &dyn Fn(&mut Ui)| {
        let before = pass_state_acquisitions();
        show(ui);
        pass_state_acquisitions() - before
    };
    let rect = Rect::from_min_size(AT, Vec2::new(80.0, 30.0));
    let popup = || Modal { common: Common::new(), props: ContainerProps::new().mount(Mount::Layer(Overlay::menu())) };
    let modal = || Modal { common: Common::new(), props: ContainerProps::new().mount(Mount::Layer(Overlay::modal())) };
    let ctx = egui::Context::default();
    let mut counts = Vec::new();
    let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
        let seen = RefCell::new(Seen::default());
        let leaf = || Probe::new(&seen).label("Leaf");
        counts.push(("leaf show", acquisitions(ui, &|ui| drop(leaf().show(ui)))));
        counts.push(("leaf show_at", acquisitions(ui, &|ui| drop(leaf().show_at(ui, rect)))));
        counts.push(("leaf show_with_tip", acquisitions(ui, &|ui| drop(leaf().show_with_tip(ui, |_| {})))));
        counts.push(("leaf show_at_with_tip", acquisitions(ui, &|ui| drop(leaf().show_at_with_tip(ui, rect, |_| {})))));
        counts.push(("modal show", acquisitions(ui, &|ui| drop(modal().id_salt("a").show(ui, |_, _| {})))));
        counts.push(("modal show_at", acquisitions(ui, &|ui| drop(modal().id_salt("b").show_at(ui, rect, |_, _| {})))));
        counts.push(("modal show_at_taking_room", acquisitions(ui, &|ui| drop(modal().id_salt("c").show_at_taking_room(ui, rect, |_, _| {})))));
        counts.push(("modal show_with_tip", acquisitions(ui, &|ui| drop(modal().id_salt("d").show_with_tip(ui, |_, _| {}, |_| {})))));
        counts.push(("modal show_at_with_tip", acquisitions(ui, &|ui| drop(modal().id_salt("e").show_at_with_tip(ui, rect, |_, _| {}, |_| {})))));
        counts.push(("popup show", acquisitions(ui, &|ui| drop(popup().id_salt("f").show(ui, |_, _| {})))));
    });
    output.textures_delta.clear();
    assert!(counts.iter().all(|(_, taken)| *taken == 1), "pass-state acquisitions of one top-level show (name, count): {counts:?}");
}

/// The app command the settled view's probe is bound to; its modal rule is the default one, `Blocked`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, CommandSet)]
#[command(prefix = "frameTrial")]
#[non_exhaustive]
enum Shown {
    #[command(label = "Apply")]
    Apply,
}

/// A gate that refuses `Shown::Apply` when `refuses`, else lets every command through. Each call makes a new gate.
fn gate(refuses: bool) -> CommandInput {
    CommandInput::new().gate(CommandGate::new(refuses, |refuses: &bool, command: &CommandRef| !*refuses || Shown::from_ref(command).is_none()))
}

/// A modal layer with an empty body.
#[derive(craft_ui::contract::Component)]
#[component(container, overlay, unregistered)]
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

thread_local! {
    /// What the probe in the command view recorded when it last ran.
    static COMMAND_SEEN: RefCell<Seen> = RefCell::new(Seen::default());
    /// What the probe in the routed view recorded when it last ran.
    static INSIDE_SEEN: RefCell<Seen> = RefCell::new(Seen::default());
}

/// The calls of every pass of the last frame in which a memoized view ran, measuring runs included.
fn view_runs(frames: &Frames) -> usize {
    last_frame_memo_runs(&frames.ctx).iter().filter(|(_, _, run)| *run == MemoRun::Ran).count()
}

/// The command view: a probe bound to `Shown::Apply`.
#[derive(MemoProps)]
struct CommandView {}

fn command_view(_: &mut CommandView, ui: &mut Ui) {
    COMMAND_SEEN.with(|seen| Probe::new(seen).command(Shown::Apply).show(ui));
}

/// The command view in a region of room `room`, and a modal layer beside it while `open` holds.
struct CommandScene {
    open: Cell<bool>,
    room: Cell<Vec2>,
}

impl CommandScene {
    fn new() -> CommandScene {
        CommandScene { open: Cell::new(false), room: Cell::new(Vec2::new(200.0, 80.0)) }
    }

    fn show(&self, ui: &mut Ui) {
        in_region(ui, Rect::from_min_size(Pos2::new(10.0, 10.0), self.room.get()), |ui| {
            MemoView::new("commands", CommandView {}, command_view).show(ui);
        });
        if self.open.get() {
            let props = ContainerProps::new().mount(Mount::Layer(Overlay::modal()));
            Modal { common: Common::new(), props }.id_salt("modal").show(ui, |_, _| {});
        }
    }

    /// The view's runs in one frame with no input.
    fn frame(&self, frames: &mut Frames) -> usize {
        frames.frame(vec![], |ui| self.show(ui));
        view_runs(frames)
    }

    fn settle(&self, frames: &mut Frames) {
        frames.idle(30, |ui| self.show(ui));
    }

    /// Whether the probe's node is disabled in the last frame's tree.
    fn disabled(&self, frames: &mut Frames) -> bool {
        let id: Id = COMMAND_SEEN.with(|seen| seen.borrow().id.expect("the probe ran"));
        frames.tree().is_disabled(id)
    }
}

/// fx.F23: a settled view shows a command's new enabled state after a frame whose only change is the app's gate, and
/// after a modal layer beside it closes with no input. Each pass resolves again, before any component runs, what every
/// reader was shown, and the settled view whose resolution changed runs. The access tree hides what sits behind an
/// open modal layer, so the region's run under the modal (its room changed) is read only through what it shows once
/// the layer closed.
#[trial]
fn a_command_state_change_with_no_input_repaints_the_settled_region() {
    let scene = CommandScene::new();
    let mut frames = Frames::new();
    scene.settle(&mut frames);
    assert_eq!(scene.frame(&mut frames), 0, "the region settles");
    assert!(!scene.disabled(&mut frames), "Apply starts enabled");

    frames.commands(gate(true));
    assert!(scene.frame(&mut frames) > 0, "the gate refusing Apply runs the settled view");
    assert!(scene.disabled(&mut frames), "the region shows Apply disabled in the frame the gate refuses it");
    scene.settle(&mut frames);
    assert_eq!(scene.frame(&mut frames), 0, "it settles again");
    assert!(scene.disabled(&mut frames), "a settled frame keeps Apply disabled");
    frames.commands(gate(false));
    scene.frame(&mut frames);
    assert!(!scene.disabled(&mut frames), "the gate letting Apply through shows it enabled");

    scene.settle(&mut frames);
    scene.open.set(true);
    scene.settle(&mut frames);
    scene.room.set(Vec2::new(220.0, 80.0));
    assert!(scene.frame(&mut frames) > 0, "the region runs at its new room, under the modal layer that blocks Apply");
    scene.settle(&mut frames);
    scene.open.set(false);
    scene.frame(&mut frames);
    scene.frame(&mut frames);
    assert!(!scene.disabled(&mut frames), "once the modal layer closed, the region shows Apply enabled");
    scene.settle(&mut frames);
    assert_eq!(scene.frame(&mut frames), 0, "it settles again");
    assert!(!scene.disabled(&mut frames), "a settled frame keeps Apply enabled");
}

/// A control bound to a command the modal rule blocks, in the window behind a modal layer: under the default dim
/// backdrop it shows disabled; under `ModalBackdrop::Clear` (the window behind stays as it is, FilmCraft's) it keeps
/// its enabled look, as production's tools and buttons stay lit behind its dialogs. The access tree hides what sits
/// behind the layer, so the probe's own resolved state is read.
#[trial]
fn a_control_behind_a_modal_keeps_its_look_under_a_clear_backdrop() {
    use craft_ui::runtime::env::with_env;
    use craft_ui::style::ModalBackdrop;
    let enabled = |backdrop: ModalBackdrop| {
        let seen = RefCell::new(Seen::default());
        let open = Cell::new(false);
        let show = |ui: &mut Ui| {
            with_env(
                ui,
                |overrides| {
                    overrides.values.set(backdrop);
                },
                |ui| {
                    in_region(ui, Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(200.0, 80.0)), |ui| {
                        Probe::new(&seen).command(Shown::Apply).show(ui);
                    });
                    if open.get() {
                        let props = ContainerProps::new().mount(Mount::Layer(Overlay::modal()));
                        Modal { common: Common::new(), props }.id_salt("modal").show(ui, |_, _| {});
                    }
                },
            );
        };
        let mut frames = Frames::new();
        frames.idle(30, show);
        let before = seen.borrow().enabled;
        open.set(true);
        frames.idle(30, show);
        let under = seen.borrow().enabled;
        (before, under)
    };
    assert_eq!(enabled(ModalBackdrop::Dim), (true, false), "under the dim backdrop the blocked control shows disabled behind the modal");
    assert_eq!(enabled(ModalBackdrop::Clear), (true, true), "under the clear backdrop the blocked control keeps its enabled look behind the modal");
}

/// An external modal surface can own input without changing the look of commands that were available beforehand.
#[trial]
fn a_modal_gate_blocks_commands_and_keeps_their_look_under_a_clear_backdrop() {
    use craft_ui::contract::Tracked;
    use craft_ui::runtime::commands::{self, CommandState, CommandStates, FireSource, GateDecision};
    use craft_ui::runtime::env::{RootEnv, with_env};
    use craft_ui::runtime::frame::{FrameInput, set_input};
    use craft_ui::style::ModalBackdrop;

    let mut frames = Frames::new();
    let seen = RefCell::new(Seen::default());
    let show = |ui: &mut Ui| {
        with_env(
            ui,
            |overrides| {
                overrides.values.set(ModalBackdrop::Clear);
            },
            |ui| {
                Probe::new(&seen).command(Shown::Apply).show(ui);
            },
        );
    };
    let mut states = Tracked::new(CommandStates::new());
    for (external, modal, available) in [(false, false, true), (false, true, true), (true, true, true), (true, true, false), (false, false, true)] {
        states.edit(|states| states.set(Shown::Apply, CommandState::new().enabled(available)));
        let gate = CommandGate::with_decision(modal, |modal, _| if *modal { GateDecision::Modal } else { GateDecision::Allow });
        let input = FrameInput::new(RootEnv::default()).external_modal(external).commands(CommandInput::new().states(&states).gate(gate));
        set_input(&frames.ctx, input);
        frames.frame_without_input(vec![], show);
        let command = commands::resolve(&frames.ctx, Shown::Apply);
        assert_eq!(seen.borrow().enabled, available, "the control keeps its look with modal={modal}");
        assert_eq!(command.shows_enabled(ModalBackdrop::Clear), available, "a menu command keeps its look with external={external}");
        assert_eq!(command.shows_enabled(ModalBackdrop::Dim), available && !modal);
        assert_eq!(command.enabled, available && !modal);
        if modal {
            assert!(!commands::fire(&frames.ctx, Shown::Apply, FireSource::Pointer), "the control cannot run while a modal has input");
        }
    }
}

#[trial]
fn the_system_dialog_gates_commands_on_the_current_pass() {
    use craft_ui::runtime::commands::{self, FireSource};
    use craft_ui::runtime::env::RootEnv;
    use craft_ui::runtime::frame::{FrameInput, set_input};
    use craft_ui::style::ModalBackdrop;

    let mut frames = Frames::new();
    let ready = RefCell::new(Seen::default());
    frames.idle(5, |ui| {
        Probe::new(&ready).command(Shown::Apply).show(ui);
    });
    for external in [false, true, false] {
        set_input(&frames.ctx, FrameInput::new(RootEnv::default()).external_modal(external));
        frames.frame_without_input(vec![], |ui| {
            let command = commands::resolve(ui.ctx(), Shown::Apply);
            assert!(command.shows_enabled(ModalBackdrop::Clear), "the command keeps its appearance under a clear backdrop");
            assert_eq!(command.shows_enabled(ModalBackdrop::Dim), !external);
            assert_eq!(command.enabled, !external);
            if external {
                assert!(!commands::fire(ui.ctx(), Shown::Apply, FireSource::Pointer), "the first modal pass blocks commands");
            }
        });
    }
}

#[trial]
fn a_system_dialog_preserves_the_focused_fields_copy_availability() {
    use craft_behavior::{EditCommand, Input};
    use craft_ui::runtime::commands::{self, EditCommands};
    use craft_ui::runtime::env::RootEnv;
    use craft_ui::runtime::focus::{EditSet, FocusTarget, KeyUse, request};
    use craft_ui::runtime::frame::{FrameInput, set_input};
    use craft_ui::style::ModalBackdrop;
    use craft_ui::testing::focus::{Stop, named_id, register_stop, widget};

    for selected in [false, true] {
        let field = named_id("focused copy field");
        let mut focus = true;
        let inactive = if selected { EditSet::NONE } else { EditSet::NONE.with(EditCommand::Copy) };
        let mut show = |ui: &mut Ui| {
            widget(ui, field);
            register_stop(ui.ctx(), Stop::new(field, KeyUse::of(Input::Text).with_inactive(inactive)));
            if std::mem::take(&mut focus) {
                request(ui.ctx(), FocusTarget::Id(field));
            }
        };
        let mut frames = Frames::new();
        frames.idle(4, &mut show);
        assert_eq!(commands::resolve(&frames.ctx, EditCommands::Copy).enabled, selected, "the field decides whether Copy is available");
        for _ in 0..2 {
            set_input(&frames.ctx, FrameInput::new(RootEnv::default()).external_modal(true));
            frames.frame_without_input(vec![], &mut show);
        }
        let copy = commands::resolve(&frames.ctx, EditCommands::Copy);
        assert_eq!(copy.shows_enabled(ModalBackdrop::Clear), selected, "Copy retains the field's appearance behind the dialog");
        assert!(!copy.enabled);
    }
}

/// The fills of the rects a modal layer's cover paints under `backdrop`, set around the modal as a dialog sets it: a
/// shaded backdrop paints black at its own alpha whatever the theme's scrim, a clear one nothing.
#[trial]
fn a_shaded_backdrop_dims_the_window_in_black_at_its_alpha() {
    use craft_ui::runtime::env::with_env;
    use craft_ui::style::ModalBackdrop;
    let covers = |backdrop: ModalBackdrop| {
        let show = |ui: &mut Ui| {
            with_env(
                ui,
                |overrides| {
                    overrides.values.set(backdrop);
                },
                |ui| {
                    let props = ContainerProps::new().mount(Mount::Layer(Overlay::dialog()));
                    Modal { common: Common::new(), props }.id_salt("modal").show(ui, |_, _| {});
                },
            );
        };
        let mut frames = Frames::new();
        frames.idle(30, show);
        let mut fills = Vec::new();
        let mut stack = frames.frame_shapes(show);
        while let Some(shape) = stack.pop() {
            match shape {
                egui::Shape::Vec(nested) => stack.extend(nested),
                egui::Shape::Rect(rect) if rect.rect.width() > 300.0 && rect.fill.r() == 0 && rect.fill.a() > 0 => fills.push(rect.fill),
                _ => {}
            }
        }
        fills
    };
    assert!(covers(ModalBackdrop::Shade(100)).contains(&egui::Color32::from_black_alpha(100)), "the shade dims the window in black at 100");
    assert!(covers(ModalBackdrop::Clear).is_empty(), "a clear backdrop paints no cover");
}

/// fx.F23's count relation: a frame given a new gate closure that answers as the last one did resolves every reader to
/// what it was shown, so no settled view runs, in a frame's first pass or in a discard pass the frame reruns. A gate
/// that answers otherwise runs the region.
#[trial]
fn an_unchanged_gate_reruns_no_settled_region() {
    let scene = CommandScene::new();
    let mut frames = Frames::new();
    frames.commands(gate(false));
    scene.settle(&mut frames);
    for frame in 0..4 {
        frames.commands(gate(false));
        assert_eq!(scene.frame(&mut frames), 0, "frame {frame} with a fresh, equal gate ran the settled view");
    }
    frames.commands(gate(false));
    let mut first = true;
    let passes = frames.frame(vec![], |ui| {
        scene.show(ui);
        if std::mem::take(&mut first) {
            ui.ctx().request_discard("command trial");
        }
    });
    assert_eq!(passes, 2, "the frame reruns its pass");
    assert_eq!(view_runs(&frames), 0, "neither pass of the frame ran the settled view");
    frames.commands(gate(true));
    assert!(scene.frame(&mut frames) > 0, "a gate that refuses the region's command runs it");
}

/// Frames over a given context run on it: its passes are the frames', the runtime is installed on it once, and a
/// second driver over the same context runs on it without installing again.
#[trial]
fn frames_over_a_given_context_run_on_it() {
    let ctx = egui::Context::default();
    let mut frames = Frames::over(ctx.clone());
    let mut ran_on = Vec::new();
    frames.frame(vec![], |ui| ran_on.push(ui.ctx() == &ctx));
    assert!(!ran_on.is_empty() && ran_on.iter().all(|on| *on), "every pass ran on the given context");
    assert!(
        matches!(craft_ui::install(&ctx, craft_ui::testing::install_spec()), Err(craft_ui::runtime::InstallError::AlreadyInstalled)),
        "the driver installed the runtime on the given context"
    );
    let mut again = Frames::over(ctx.clone());
    let mut second = false;
    again.frame(vec![], |ui| second |= ui.ctx() == &ctx);
    assert!(second, "a second driver over the installed context runs on it");
}

/// The routed view: a probe labelled Inside that senses clicks.
#[derive(MemoProps)]
struct Routed {}

fn routed(_: &mut Routed, ui: &mut Ui) {
    INSIDE_SEEN.with(|seen| Probe::new(seen).label("Inside").sense(craft_behavior::Sense::CLICK).show(ui));
}

/// An AccessKit request routed to a component inside a settled memoized view reaches it: the view runs once in the
/// pass that routes a Focus to its probe's node, and not at all in the same frame whose Focus goes to a probe outside
/// it. The probes take no focus, so no focus request runs the view in their place.
#[trial]
fn a_routed_access_request_runs_its_settled_view_once() {
    use craft_ui::testing::focus::{AccessActionKind, access_request};
    let outside = RefCell::new(Seen::default());
    let show = |ui: &mut Ui| {
        in_region(ui, Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(200.0, 80.0)), |ui| {
            MemoView::new("routed", Routed {}, routed).show(ui);
            Probe::new(&outside).label("Outside").sense(craft_behavior::Sense::CLICK).show(ui);
        });
    };
    let mut frames = Frames::new();
    frames.idle(30, show);
    let inside_id = INSIDE_SEEN.with(|seen| seen.borrow().id.expect("the inside probe ran"));
    let outside_id = outside.borrow().id.expect("the outside probe ran");
    assert_ne!(inside_id, outside_id, "two probes");
    let count = |frames: &mut Frames, target: Id| {
        let passes = frames.frame(vec![access_request(AccessActionKind::Focus, target)], show);
        (view_runs(frames), passes)
    };
    let (elsewhere, _) = count(&mut frames, outside_id);
    assert_eq!(elsewhere, 0, "a Focus routed outside the settled view runs it in no pass");
    frames.idle(30, show);
    let (routed, passes) = count(&mut frames, inside_id);
    assert_eq!(routed, 1, "a Focus routed into the settled view runs it once ({passes} passes in the frame)");
}

/// A frame that runs before `install` still gives the trial the AccessKit tree it produced, in both of the frames'
/// trees: without the runtime the platform gets the bounds as laid out.
#[trial]
fn a_frame_before_install_keeps_its_tree() {
    let mut frames = Frames::uninstalled();
    let button = Cell::new(None);
    frames.frame(Vec::new(), |ui| button.set(Some(ui.button("Go").id)));
    let id = button.get().unwrap_or_else(|| panic!("the frame showed the button"));
    assert!(frames.platform_tree().has(id), "the platform gets the button's node");
    assert!(frames.tree().has(id), "the frames' tree has the button's node");
}

/// An egui `Ui` with no root env installed above it (an app that shows craft components in its own egui UI) reads the
/// default root, built once per pass however often `Env::of` asks; a disabled `Ui` still reads disabled and its
/// enabled parent enabled, and a new scale reaches the next pass.
#[trial]
fn an_egui_ui_with_no_root_env_builds_the_default_root_once_per_pass() {
    use craft_ui::runtime::env::{Env, Scale};
    use craft_ui::testing::fallback_root_builds;
    let ctx = egui::Context::default();
    let mut seen = Vec::new();
    for zoom in [1.0, 1.0, 2.0] {
        ctx.set_zoom_factor(zoom);
        let before = fallback_root_builds();
        let mut facts = None;
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            for _ in 0..20 {
                assert!(Env::of(ui).enabled);
            }
            let disabled = ui.add_enabled_ui(false, |ui| Env::of(ui).enabled).inner;
            facts = Some((Env::of(ui).view().scale(), Env::of(ui).enabled, disabled));
        });
        output.textures_delta.clear();
        seen.push((fallback_root_builds() - before, facts.expect("the pass ran")));
    }
    assert!(seen.iter().all(|(builds, _)| *builds == 1), "one default root per pass: {seen:?}");
    assert!(seen.iter().all(|(_, (_, enabled, disabled))| *enabled && !*disabled), "enabled and disabled Uis read their own state: {seen:?}");
    assert_eq!((seen[2].1).0, Scale::new(2.0), "a new scale reaches the next pass: {seen:?}");
}

/// The next pass has the number a query between passes sees. That query must not furnish the next pass's metrics.
#[trial]
fn a_default_root_read_between_passes_does_not_hide_a_new_font_stack() {
    use craft_ui::runtime::env::Env;
    let ctx = egui::Context::default();
    let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
        let _ = Env::of(ui);
    });
    output.textures_delta.clear();
    let before = Env::of_root(&ctx);
    craft_ui::fonts::load(&ctx, craft_ui::fonts::deflated_default_definitions());
    let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
        let after = Env::of(ui);
        assert!(after.line_ratio > before.line_ratio, "the next pass measures the installed fonts");
        assert_ne!(after.key, before.key, "the new line metrics change the environment key");
        assert_eq!(Env::of_root(ui.ctx()).key, after.key);
    });
    output.textures_delta.clear();
}

/// egui counts the passes of a child viewport that closed and opened again from zero, so its first pass has the number
/// of the one it showed before. Without the runtime, it still measures the fonts loaded while it was closed.
#[trial]
fn a_reopened_child_viewport_measures_a_font_stack_loaded_while_it_was_closed() {
    use craft_ui::runtime::env::Env;
    let child = egui::ViewportId::from_hash_of("child");
    let mut frames = Frames::uninstalled();
    let show = |frames: &mut Frames| {
        let mut seen = None;
        frames.frame_in_viewport(child, Vec::new(), |ui| seen = Some((ui.ctx().cumulative_pass_nr(), Env::of(ui))));
        seen.expect("the child's pass ran")
    };
    let (first_pass, before) = show(&mut frames);
    frames.close_viewport(child);
    frames.idle(1, |_| {});
    craft_ui::fonts::load(&frames.ctx, craft_ui::fonts::deflated_default_definitions());
    let (reopened_pass, after) = show(&mut frames);
    assert_eq!(reopened_pass, first_pass, "egui counts the reopened child's passes from the start");
    assert!(after.line_ratio > before.line_ratio, "the reopened child measures the installed fonts");
    assert_ne!(after.key, before.key, "the new line metrics change the environment key");
}
