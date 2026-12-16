//! The sensing core over probe roots: the press lifecycle, arenas, press targets, parts and the shape record.

use craft_behavior::{CanvasTransform, HitLevel, PartKey, PointerButton, PressPhase, Sense};
use craft_host::target::ShellInfo;
use craft_ui::contract::{MemoProps, MemoView};
use craft_ui::runtime::InstallSpec;
use craft_ui::testing::pointer::{self, drag};
use craft_ui::testing::sensing::{ProbeMember, ProbePart, ProbeRoot, RootReport, SenseReport, egui_click_target, show};
use craft_ui::testing::windows::{FakeSystem, HeldButtons};
use craft_ui::testing::{Frames, MemoRun, known_part_lookups, last_frame_memo_runs, trial};
use egui::{Pos2, Rect, Ui, Vec2};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

const BACKGROUND: PartKey = PartKey::new("background");

/// A transient true result must run again before idle passes can replay false.
#[trial]
fn memoized_pointer_position_changes_clear_before_idle_replay() {
    fn changed(_: &mut (), ui: &mut Ui) -> bool {
        ui.allocate_space(Vec2::splat(20.0));
        craft_ui::runtime::pointer::position_changed(ui.ctx())
    }

    for rerun in [false, true] {
        let mut frames = Frames::new();
        let mut show = |events, discard| {
            let mut seen = Vec::new();
            frames.frame(events, |ui| {
                seen.push(MemoView::new("position changed", (), changed).show(ui).expect("the view is visible"));
                if discard && seen.len() == 1 {
                    ui.ctx().request_discard("check memoized position change rerun");
                }
            });
            seen
        };
        for at in [Pos2::new(100.0, 100.0), Pos2::new(110.0, 100.0)] {
            assert_eq!(show(vec![pointer::moved(at)], rerun), if rerun { vec![true, false] } else { vec![true] });
            assert_eq!(show(vec![], false), [false], "an idle pass cannot replay true");
            assert_eq!(show(vec![], false), [false]);
        }
        // The false result may settle instead of keeping every idle pass live.
        let runs = last_frame_memo_runs(&frames.ctx);
        assert!(!runs.is_empty() && runs.iter().all(|(_, _, run)| *run == MemoRun::Replayed), "idle false readers replay: {runs:?}");
    }
}

/// Position changes distinguish entry from repeated events and never replay on a rerun.
#[trial]
fn pointer_position_changes_ignore_repeated_events_and_reruns() {
    let mut frames = Frames::new();
    let at = Pos2::new(100.0, 100.0);
    let other = at + Vec2::splat(10.0);
    for (events, changed) in [
        (vec![pointer::moved(at)], true),
        (vec![pointer::moved(at)], false),
        (vec![pointer::moved(at), craft_ui::testing::input::key_press(egui::Key::ArrowDown, egui::Modifiers::NONE)], false),
        (vec![egui::Event::ModifiersChanged(egui::Modifiers::SHIFT), pointer::moved(at)], false),
        (vec![pointer::press(at)], false),
        (Vec::new(), false),
        (vec![pointer::moved(other)], true),
        (vec![pointer::moved(at), pointer::moved(other)], true),
        (vec![pointer::gone()], false),
        (vec![pointer::moved(other)], true),
        (vec![pointer::gone(), pointer::moved(other)], true),
    ] {
        let mut seen = Vec::new();
        frames.frame(events, |ui| {
            seen.push(craft_ui::runtime::pointer::position_changed(ui.ctx()));
            if seen.len() == 1 {
                ui.ctx().request_discard("check position change rerun");
            }
        });
        assert_eq!(seen, [changed, false], "only a first pass with entry or changed position follows the pointer");
    }
}

#[trial]
fn a_context_only_part_receives_a_secondary_click_in_one_frame() {
    let page = rect(100.0, 100.0, 400.0, 300.0);
    let field = rect(150.0, 150.0, 60.0, 50.0);
    let root = ProbeRoot::new("page", page, Sense::CLICK | Sense::DRAG)
        .part(ProbePart::new(BACKGROUND, field, Sense::CONTEXT_CLICK).level(HitLevel::Body, 0));
    let (mut show, log) = scene(vec![root]);
    let mut frames = Frames::new();
    frames.idle(2, &mut show);
    let at = field.center();
    frames.frame(vec![pointer::moved(at)], &mut show);
    log.borrow_mut().clear();
    frames.frame(vec![pointer::secondary(at, true), pointer::secondary(at, false)], &mut show);
    frames.idle(2, &mut show);
    let phases = log.borrow().root_phases(0, Some(BACKGROUND));
    assert!(
        phases.iter().any(|phase| matches!(phase, PressPhase::Release { start, click: true, .. } if start.button == PointerButton::Secondary)),
        "the context part receives the click: {phases:?}"
    );
    log.borrow_mut().clear();
    pointer::click(&mut frames, at, &mut show);
    let log = log.borrow();
    assert!(log.root_phases(0, Some(BACKGROUND)).is_empty(), "a primary click passes the context-only part");
    assert!(
        log.root_phases(0, None).iter().any(|phase| matches!(phase, PressPhase::Release { click: true, .. })),
        "the surface receives the primary click"
    );
}

#[trial]
fn quick_presses_count_clicks_with_their_own_modifiers() {
    let mut frames = Frames::new();
    let at = Pos2::new(100.0, 100.0);
    let mut counts = Vec::new();
    let mut show = |ui: &mut Ui| {
        craft_ui::runtime::pointer::with_pass_pointer(ui.ctx(), |pass| {
            for event in &pass.events {
                if let craft_behavior::PointerEvent::Pressed { clicks, .. } = event {
                    counts.push(*clicks);
                }
            }
        });
    };
    let button = |pressed, modifiers| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers };
    frames.frame(
        vec![pointer::moved(at), button(true, egui::Modifiers::SHIFT), button(false, egui::Modifiers::SHIFT), button(true, egui::Modifiers::NONE)],
        &mut show,
    );
    frames.idle(1, &mut show);
    assert_eq!(counts, vec![1, 1], "a change in modifiers starts a new click sequence");
}

#[trial]
fn a_press_uses_its_event_modifiers_when_the_frame_has_released_them() {
    let area = rect(100.0, 100.0, 80.0, 80.0);
    let (mut show, log) = scene(vec![ProbeRoot::new("modified-press", area, Sense::CLICK)]);
    let mut frames = Frames::new();
    frames.idle(2, &mut show);
    let at = area.center();
    frames.frame(vec![pointer::moved(at)], &mut show);
    frames.frame(
        vec![egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::SHIFT }],
        &mut show,
    );
    assert!(log.borrow().last().root.press.mods.shift, "the press reads Shift even after the frame has released it");
}

/// Whether each release phase the first root of `log` reported read Shift.
fn shifts_at_release(log: &RefCell<Log>) -> Vec<bool> {
    let presses = log.borrow().frames.iter().map(|reports| reports[0].root.press).collect::<Vec<_>>();
    presses.iter().filter(|press| matches!(press.phase, PressPhase::Release { .. })).map(|press| press.mods.shift).collect()
}

/// A release reads the modifiers of its own button's event: not the ones held after it, not those of another button's
/// release, and also when the press reports it a pass after the event, as a drag that starts and ends in one frame does.
#[trial]
fn a_release_uses_its_event_modifiers_when_the_frame_has_released_them() {
    let area = rect(100.0, 100.0, 80.0, 80.0);
    let (at, away) = (area.center(), area.center() + Vec2::splat(60.0));
    let up = |button, modifiers| egui::Event::PointerButton { pos: at, button, pressed: false, modifiers };
    let (primary, middle) = (egui::PointerButton::Primary, egui::PointerButton::Middle);
    let (shift, none) = (egui::Modifiers::SHIFT, egui::Modifiers::NONE);
    for (case, sense, events, expected) in [
        ("a click", Sense::CLICK, vec![up(primary, shift)], true),
        ("another button's release after it", Sense::CLICK, vec![up(primary, shift), up(middle, none)], true),
        ("another button's release with Shift", Sense::CLICK, vec![up(primary, none), up(middle, shift)], false),
        ("a drag in one frame", Sense::DRAG, vec![pointer::moved(away), up(primary, shift)], true),
    ] {
        let (mut show, log) = scene(vec![ProbeRoot::new("modified-release", area, sense)]);
        let mut frames = Frames::new();
        frames.idle(2, &mut show);
        frames.frame(vec![pointer::moved(at), pointer::press(at)], &mut show);
        log.borrow_mut().clear();
        frames.frame(events, &mut show);
        frames.idle(2, &mut show);
        assert_eq!(shifts_at_release(&log), [expected], "{case}");
    }
}

/// A release the platform never sent carries no modifiers of its own, so it reads the held ones.
#[trial]
fn a_release_the_platform_lost_uses_the_held_modifiers() {
    let area = rect(100.0, 100.0, 80.0, 80.0);
    let (mut show, log) = scene(vec![ProbeRoot::new("lost-release", area, Sense::CLICK)]);
    let system = Arc::new(FakeSystem::new());
    system.set_buttons_held(Some(HeldButtons::PRIMARY));
    let mut frames = Frames::uninstalled();
    craft_ui::install(&frames.ctx, InstallSpec::new(ShellInfo::default(), system.clone())).expect("the runtime installs once");
    frames.hold(egui::Modifiers::SHIFT);
    frames.idle(2, &mut show);
    frames.frame(vec![pointer::moved(area.center()), pointer::press(area.center())], &mut show);
    log.borrow_mut().clear();
    system.set_buttons_held(Some(HeldButtons::NONE));
    frames.idle(3, &mut show);
    assert_eq!(shifts_at_release(&log), [true]);
}

/// A view that shows whether a button is held, from the press state.
#[derive(MemoProps)]
struct Held {}

fn held(_: &mut Held, ui: &mut Ui) {
    let state = craft_ui::runtime::pointer::press_state(ui.ctx());
    ui.label(if state.buttons.is_empty() { "Up" } else { "Down" });
}

/// Whether the press-state reader ran in any pass of the last frame.
fn held_ran(frames: &Frames) -> bool {
    last_frame_memo_runs(&frames.ctx).iter().any(|(name, _, run)| name.ends_with("Held") && *run == MemoRun::Ran)
}

/// A view that reads the press state runs on a press and on a release, wherever they land, and replays while the
/// pointer only moves, with a button held or not.
#[trial]
fn a_press_state_reader_runs_on_a_press_or_release_and_replays_on_a_move() {
    let mut show = |ui: &mut Ui| {
        MemoView::new("held", Held {}, held).show(ui);
    };
    let away = Pos2::new(300.0, 300.0);
    let mut frames = Frames::new();
    frames.frame(vec![pointer::moved(away)], &mut show);
    frames.idle(30, &mut show);
    frames.frame(vec![pointer::moved(away + Vec2::new(20.0, 0.0))], &mut show);
    assert!(!held_ran(&frames), "a pointer move replays the reader: {:?}", last_frame_memo_runs(&frames.ctx));
    frames.frame(vec![pointer::press(away)], &mut show);
    assert!(held_ran(&frames), "a press runs the reader");
    frames.idle(2, &mut show);
    frames.frame(vec![pointer::moved(away + Vec2::new(0.0, 20.0))], &mut show);
    assert!(!held_ran(&frames), "a move with the button held replays the reader: {:?}", last_frame_memo_runs(&frames.ctx));
    frames.frame(vec![pointer::release(away + Vec2::new(0.0, 20.0))], &mut show);
    assert!(held_ran(&frames), "a release runs the reader");
}

/// A hover-revealed part must remain identifiable when a drag leaves its shape.
#[trial]
fn active_part_survives_a_drag_outside_its_shape() {
    let area = rect(100.0, 100.0, 80.0, 80.0);
    let root = ProbeRoot::new("active-part", area, Sense::empty()).part(ProbePart::new(BACKGROUND, area, Sense::DRAG));
    let (mut show_frame, log) = scene(vec![root]);
    let mut frames = Frames::new();
    frames.idle(2, &mut show_frame);
    let point = area.center();
    frames.frame(vec![pointer::moved(point)], &mut show_frame);
    assert_eq!(craft_ui::runtime::pointer::active_part(&frames.ctx, ProbeRoot::id("active-part")), Some(BACKGROUND.into()));
    frames.frame(vec![pointer::press(point)], &mut show_frame);
    frames.frame(vec![pointer::moved(point + Vec2::new(150.0, 0.0))], &mut show_frame);
    assert_eq!(craft_ui::runtime::pointer::active_part(&frames.ctx, ProbeRoot::id("active-part")), Some(BACKGROUND.into()));
    let further = point + Vec2::new(180.0, 0.0);
    frames.frame(vec![pointer::moved(further)], &mut show_frame);
    assert!(
        matches!(log.borrow().last().root.phase(BACKGROUND), PressPhase::Drag { pos, .. } if pos == further),
        "the captured part receives movement beyond its rect"
    );
    frames.frame(vec![pointer::release(further)], &mut show_frame);
    assert!(
        matches!(log.borrow().last().root.phase(BACKGROUND), PressPhase::Release { pos, .. } if pos == further),
        "the captured part receives release beyond its rect"
    );
    frames.idle(1, &mut show_frame);
    assert_eq!(craft_ui::runtime::pointer::active_part(&frames.ctx, ProbeRoot::id("active-part")), None);
}

/// The press phases and activations a root reports after a press on it, a pass in which it is not shown, and a release
/// that comes while it is shown again (`back`) or while it is still away, followed by a pass that shows it.
fn removed_press(back: bool) -> (Vec<PressPhase>, usize, bool) {
    let area = rect(100.0, 100.0, 80.0, 80.0);
    let (mut show_root, log) = scene(vec![ProbeRoot::new("removed", area, Sense::CLICK | Sense::DRAG)]);
    let hidden = Rc::new(std::cell::Cell::new(false));
    let away = hidden.clone();
    let mut show_frame = move |ui: &mut Ui| {
        if !away.get() {
            show_root(ui);
        }
    };
    let mut frames = Frames::new();
    frames.idle(2, &mut show_frame);
    let at = area.center();
    frames.frame(vec![pointer::moved(at), pointer::press(at)], &mut show_frame);
    log.borrow_mut().clear();
    hidden.set(true);
    frames.idle(1, &mut show_frame);
    let captured = pointer::press_captured(&frames.ctx);
    hidden.set(!back);
    frames.idle(1, &mut show_frame);
    frames.frame(vec![pointer::release(at)], &mut show_frame);
    hidden.set(false);
    frames.idle(2, &mut show_frame);
    let log = log.borrow();
    (log.root_phases(0, None), log.root_activations(0), captured)
}

/// q136: a press whose root was not shown for a pass holds the pointer no more, and its root reads one `Cancel` with
/// `PressCancel::Removed` when it is shown again before the release; a root that comes back only after the release
/// reads nothing of the press. Neither release clicks.
#[trial]
fn a_press_whose_root_was_not_shown_ends_with_one_removed_cancel() {
    let (phases, activations, captured) = removed_press(true);
    assert!(!captured, "the removed press holds the pointer no more");
    assert!(
        matches!(phases.as_slice(), [PressPhase::Cancel { reason: craft_behavior::PressCancel::Removed, .. }]),
        "the root shown again reads one removed cancel and no release: {phases:?}"
    );
    assert_eq!(activations, 0, "the release after the cancel does not click");
    let (phases, activations, captured) = removed_press(false);
    assert!(!captured);
    assert!(phases.is_empty(), "the root back after the release reads nothing of the press: {phases:?}");
    assert_eq!(activations, 0);
}

/// A root with many parts reads them without searching its last-pass parts for each one: only a part that a hit of
/// the pass names is looked up, and the hovered part still reads hover.
#[trial]
fn many_parts_read_their_press_without_a_search_for_each_part() {
    const PARTS: u64 = 400;
    let area = rect(0.0, 0.0, 400.0, 100.0);
    let mut root = ProbeRoot::new("many-parts", area, Sense::empty());
    for i in 0..PARTS {
        root = root.part(ProbePart::new(BACKGROUND, rect(i as f32, 0.0, 1.0, 100.0), Sense::CLICK).at(i));
    }
    let (mut show_frame, log) = scene(vec![root]);
    let mut frames = Frames::new();
    frames.idle(2, &mut show_frame);
    frames.frame(vec![pointer::moved(Pos2::new(10.5, 50.0))], &mut show_frame);
    let before = known_part_lookups(&frames.ctx);
    frames.idle(3, &mut show_frame);
    let lookups = known_part_lookups(&frames.ctx) - before;
    assert!(lookups <= 9, "{lookups} lookups of last-pass parts in 3 frames of {PARTS} parts");
    let hovered: Vec<u64> = log.borrow().last().root.parts.iter().filter(|part| part.hovered).filter_map(|part| part.index).collect();
    assert_eq!(hovered, vec![10]);
}

fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect::from_min_size(Pos2::new(x, y), Vec2::new(w, h))
}

/// The reports of every frame of a scenario.
#[derive(Default)]
struct Log {
    frames: Vec<Vec<RootReport>>,
}

fn press_phases(report: &SenseReport, key: Option<PartKey>) -> Vec<PressPhase> {
    let phase = match key {
        None => report.press.phase,
        Some(key) => report.phase(key),
    };
    phase.is_press().then_some(phase).into_iter().collect()
}

impl Log {
    fn last(&self) -> &RootReport {
        self.last_root(0)
    }

    fn last_root(&self, root: usize) -> &RootReport {
        &self.frames[self.frames.len() - 1][root]
    }

    fn root_phases(&self, root: usize, key: Option<PartKey>) -> Vec<PressPhase> {
        self.frames.iter().flat_map(|reports| press_phases(&reports[root].root, key)).collect()
    }

    fn member_phases(&self, root: usize, member: &'static str, key: Option<PartKey>) -> Vec<PressPhase> {
        self.frames.iter().filter_map(|reports| reports[root].member(member)).flat_map(|report| press_phases(report, key)).collect()
    }

    fn member_clicks(&self, root: usize, member: &'static str) -> usize {
        self.frames.iter().filter_map(|reports| reports[root].member(member)).filter(|report| report.clicked).count()
    }

    fn activated_members(&self, root: usize) -> usize {
        self.frames.iter().filter(|reports| reports[root].activated_member.is_some()).count()
    }

    fn root_activations(&self, root: usize) -> usize {
        self.frames.iter().filter(|reports| reports[root].root.activated).count()
    }

    fn clear(&mut self) {
        self.frames.clear();
    }
}

fn drags(phases: &[PressPhase]) -> usize {
    phases.iter().filter(|phase| matches!(phase, PressPhase::DragStart { .. })).count()
}

/// A frame closure that shows `roots` and logs what they read.
fn scene(roots: Vec<ProbeRoot>) -> (impl FnMut(&mut Ui), Rc<RefCell<Log>>) {
    let log = Rc::new(RefCell::new(Log::default()));
    let shared = log.clone();
    let frame = move |ui: &mut Ui| {
        let reports = show(ui, &roots);
        shared.borrow_mut().frames.push(reports);
    };
    (frame, log)
}

fn canvas(transform: Option<CanvasTransform>) -> ProbeRoot {
    let root = ProbeRoot::new("canvas", rect(100.0, 100.0, 500.0, 300.0), Sense::empty())
        .arena()
        .part(ProbePart::new(BACKGROUND, rect(100.0, 100.0, 500.0, 300.0), Sense::DRAG).level(HitLevel::Background, 0))
        .member(ProbeMember::new("tool", rect(160.0, 160.0, 90.0, 30.0), Sense::CLICK | Sense::FOCUS));
    match transform {
        Some(transform) => root.transformed(transform).blocker(Vec2::new(500.0, 300.0)),
        None => root,
    }
}

const ZOOM: CanvasTransform = CanvasTransform::new(2.0, Vec2::new(10.0, 5.0));

/// A root's egui widget, and its transformed body's forwarding widget, sense what the members that joined it in the
/// same pass sense: a member that clicks makes them click from the first frame, and one gone or added changes them in
/// that frame.
#[trial]
fn a_root_widget_senses_what_its_members_sense_in_the_same_pass() {
    let with_member = Rc::new(std::cell::Cell::new(true));
    let shown = with_member.clone();
    let mut show_frame = move |ui: &mut Ui| {
        let root = ProbeRoot::new("canvas", rect(100.0, 100.0, 500.0, 300.0), Sense::empty())
            .arena()
            .part(ProbePart::new(BACKGROUND, rect(100.0, 100.0, 500.0, 300.0), Sense::DRAG).level(HitLevel::Background, 0))
            .transformed(ZOOM)
            .blocker(Vec2::new(500.0, 300.0));
        let root = if shown.get() { root.member(ProbeMember::new("tool", rect(160.0, 160.0, 90.0, 30.0), Sense::CLICK)) } else { root };
        show(ui, &[root]);
    };
    let clicks = |frames: &Frames| {
        [ProbeRoot::id("canvas"), ProbeRoot::transform_widget("canvas")]
            .map(|id| frames.ctx.widget_rect_last_pass(id).map(|widget| widget.sense.senses_click()))
    };
    let mut frames = Frames::new();
    frames.idle(1, &mut show_frame);
    assert_eq!(clicks(&frames), [Some(true); 2], "the first frame's widgets click with their member");
    with_member.set(false);
    frames.idle(1, &mut show_frame);
    assert_eq!(clicks(&frames), [Some(false); 2], "the widgets stop clicking in the frame the member goes");
    with_member.set(true);
    frames.idle(1, &mut show_frame);
    assert_eq!(clicks(&frames), [Some(true); 2], "the widgets click again in the frame the member comes back");
}

/// A root its clip cuts registers its whole rect as its egui widget's rect, and the part inside the clip as the rect
/// egui's hit test uses, as egui's own widgets do: its response reports and reveals where the root is.
#[trial]
fn a_root_cut_by_its_clip_keeps_its_whole_rect_and_senses_inside_the_clip() {
    let (whole, clip) = (rect(100.0, 100.0, 200.0, 100.0), rect(0.0, 0.0, 400.0, 150.0));
    let mut show_frame = move |ui: &mut Ui| {
        ui.set_clip_rect(clip);
        show(ui, &[ProbeRoot::new("cut", whole, Sense::CLICK)]);
    };
    let mut frames = Frames::new();
    frames.idle(1, &mut show_frame);
    let widget = frames.ctx.widget_rect_last_pass(ProbeRoot::id("cut")).expect("the root's widget");
    assert_eq!((widget.rect, widget.interact_rect), (whole, whole.intersect(clip)), "the whole rect, sensed inside the clip");
}

/// Skeleton: `frames_pointer::button_on_canvas_click_and_slop_drag` and `..._on_zoomed_canvas_...`.
fn member_on_canvas(transform: Option<CanvasTransform>) {
    let (mut show_frame, log) = scene(vec![canvas(transform)]);
    let mut frames = Frames::new();
    frames.idle(2, &mut show_frame);
    let button = log.borrow().last().to_screen(Pos2::new(205.0, 175.0));
    let root_rect = rect(100.0, 100.0, 500.0, 300.0);
    assert!(root_rect.contains(button), "the button lies on the canvas: {button:?}");
    log.borrow_mut().clear();

    // A click on the member activates the member, not the canvas tool.
    pointer::click(&mut frames, button, &mut show_frame);
    {
        let log = log.borrow();
        assert_eq!(log.member_clicks(0, "tool"), 1, "the member was clicked once");
        assert!(log.root_phases(0, Some(BACKGROUND)).is_empty(), "the tool saw nothing: {:?}", log.root_phases(0, Some(BACKGROUND)));
        assert_eq!(log.root_activations(0), 0, "the root's own activation stays empty");
        assert_eq!(log.activated_members(0), 1, "the root's activated member named the member once");
    }
    if transform.is_some() {
        assert_eq!(
            egui_click_target(&frames.ctx),
            Some(ProbeRoot::transform_widget("canvas")),
            "egui's click target is the forwarding widget on the body layer"
        );
    }

    // A click has no duration limit: a press held for two seconds still activates once.
    frames.frame(vec![pointer::press(button)], &mut show_frame);
    frames.advance(2.0);
    frames.frame(vec![pointer::release(button)], &mut show_frame);
    frames.idle(1, &mut show_frame);
    assert_eq!(log.borrow().member_clicks(0, "tool"), 2, "a long press released within slop is a click");
    log.borrow_mut().clear();

    // A press on the member that moves past the slop starts no canvas drag and no click.
    drag(&mut frames, button, Vec2::new(40.0, 30.0), &mut show_frame);
    assert_eq!(log.borrow().member_clicks(0, "tool"), 0, "a dragged press is no click");
    assert!(log.borrow().root_phases(0, Some(BACKGROUND)).is_empty(), "the canvas tool saw nothing");
    assert_eq!(log.borrow().activated_members(0), 0);

    // Control: a drag that starts on the canvas background starts the tool's drag.
    let free = Pos2::new(160.0, 360.0);
    log.borrow_mut().clear();
    drag(&mut frames, free, Vec2::new(40.0, 30.0), &mut show_frame);
    let phases = log.borrow().root_phases(0, Some(BACKGROUND));
    assert_eq!(drags(&phases), 1, "a drag from the background starts one tool drag: {phases:?}");
    // The root's own parts live in the root's space (the parent layer), so the release lands where the pointer is.
    match phases.last() {
        Some(PressPhase::Release { pos, .. }) => assert!((*pos - (free + Vec2::new(40.0, 30.0))).length() < 0.5, "release at {pos:?}"),
        other => panic!("the drag ended with {other:?}"),
    }
}

#[trial]
fn member_on_zoomed_canvas_click_and_slop_drag() {
    member_on_canvas(Some(ZOOM));
}

/// Skeleton: `frames_pointer::touchpad_tap_activates_one_component`.
fn tap_on_canvas(transform: Option<CanvasTransform>, gone: bool) {
    let (mut show_frame, log) = scene(vec![canvas(transform)]);
    let mut frames = Frames::new();
    frames.idle(2, &mut show_frame);
    let button = log.borrow().last().to_screen(Pos2::new(205.0, 175.0));
    log.borrow_mut().clear();

    // A tap on the member activates it once and nothing else.
    pointer::tap(&mut frames, button, gone, &mut show_frame);
    frames.idle(1, &mut show_frame);
    assert_eq!(log.borrow().member_clicks(0, "tool"), 1, "one tap, one member activation");
    assert_eq!(log.borrow().activated_members(0), 1, "the root names the member once");
    assert!(log.borrow().root_phases(0, Some(BACKGROUND)).is_empty(), "the tool starts no press lifecycle");

    // A tap on the background starts exactly one press lifecycle, on the tool, and activates no member.
    let free = Pos2::new(160.0, 360.0);
    pointer::tap(&mut frames, free, gone, &mut show_frame);
    frames.idle(1, &mut show_frame);
    let phases = log.borrow().root_phases(0, Some(BACKGROUND));
    // The input hook splits a one-frame tap over two passes, so the one lifecycle shows Down then Release.
    assert_eq!(
        phases.iter().filter(|phase| matches!(phase, PressPhase::Down { .. })).count(),
        1,
        "one tap, one press lifecycle on the tool: {phases:?}"
    );
    assert!(matches!(phases.last(), Some(PressPhase::Release { .. })), "{phases:?}");
    assert_eq!(log.borrow().member_clicks(0, "tool"), 1, "the member saw nothing more");
    assert_eq!(log.borrow().activated_members(0), 1);
}

#[trial]
fn touchpad_tap_activates_one_component() {
    tap_on_canvas(None, false);
    tap_on_canvas(Some(ZOOM), false);
    // A touch screen reports the pointer gone in the frame of the lift.
    tap_on_canvas(None, true);
    tap_on_canvas(Some(ZOOM), true);
}

/// A click on any part of a root's own reports on the root's response, whichever egui widget took it: a part inside
/// the root rect and an edge part reaching past its end alike; the part result says which part.
#[trial]
fn a_click_on_an_own_part_reports_on_the_root_wherever_the_part_lies() {
    const INSIDE: PartKey = PartKey::new("inside");
    const PAST: PartKey = PartKey::new("past");
    let lane = ProbeRoot::new("lane", rect(100.0, 100.0, 200.0, 40.0), Sense::CLICK)
        .part(ProbePart::new(INSIDE, rect(120.0, 110.0, 20.0, 20.0), Sense::CLICK | Sense::DRAG).level(HitLevel::Edge, 0))
        .part(ProbePart::new(PAST, rect(290.0, 110.0, 20.0, 20.0), Sense::CLICK | Sense::DRAG).level(HitLevel::Edge, 0));
    let (mut show_frame, log) = scene(vec![lane]);
    let mut frames = Frames::new();
    frames.idle(2, &mut show_frame);
    for (key, at) in [(INSIDE, Pos2::new(130.0, 120.0)), (PAST, Pos2::new(305.0, 120.0))] {
        log.borrow_mut().clear();
        pointer::click(&mut frames, at, &mut show_frame);
        let log = log.borrow();
        let clicks: Vec<_> = log.frames.iter().filter(|reports| reports[0].root.clicked).collect();
        assert_eq!(clicks.len(), 1, "{key:?}: the root's response reports the click once");
        assert!(
            matches!(clicks[0][0].root.phase(key), PressPhase::Release { click: true, .. }),
            "{key:?}: the part result names the part: {:?}",
            clicks[0][0].root.phase(key)
        );
        let other = if key == INSIDE { PAST } else { INSIDE };
        assert!(log.root_phases(0, Some(other)).is_empty(), "{key:?}: the other part saw no press");
    }
}

/// A press reads `Down` in one pass only, the pass it went down, though its frame runs a discard pass and the
/// button stays down for later frames: an owner that acts on `Down` acts once per press.
#[trial]
fn a_held_press_reads_down_once_through_a_discard_pass_and_later_frames() {
    let (mut show_frame, log) = scene(vec![canvas(None)]);
    let mut frames = Frames::new();
    frames.idle(2, &mut show_frame);
    log.borrow_mut().clear();

    let at = Pos2::new(160.0, 360.0);
    let mut first = true;
    let passes = frames.frame(vec![pointer::moved(at), pointer::press(at)], |ui| {
        if std::mem::take(&mut first) {
            ui.ctx().request_discard("test");
        }
        show_frame(ui);
    });
    assert_eq!(passes, 2, "the press frame runs a discard pass");
    frames.idle(3, &mut show_frame);
    frames.frame(vec![pointer::release(at)], &mut show_frame);
    frames.idle(1, &mut show_frame);

    let phases = log.borrow().root_phases(0, Some(BACKGROUND));
    assert!(matches!(phases.first(), Some(PressPhase::Down { .. })), "{phases:?}");
    assert_eq!(phases.iter().filter(|phase| matches!(phase, PressPhase::Down { .. })).count(), 1, "{phases:?}");
    let held = phases.iter().filter(|phase| matches!(phase, PressPhase::Held { .. })).count();
    assert!(held > 3, "the discard pass and the held frames read Held: {phases:?}");
    assert!(phases.iter().all(|phase| phase.button_down() || matches!(phase, PressPhase::Release { .. })), "{phases:?}");
    assert!(matches!(phases.last(), Some(PressPhase::Release { .. })), "{phases:?}");
}

/// Input enters the first pass of a frame only: a frame with a pointer move, a wheel notch, a key press and an
/// injected step, forced to rerun, hands each to its consumer once. The rerun pass is not stirred, its wheel taker
/// has no share, its focused component has no intent and it carries no injected step.
#[trial]
fn a_rerun_pass_delivers_none_of_the_frames_input_again() {
    use craft_behavior::{Input, WheelTaker};
    use craft_ui::runtime::focus::{FocusTarget, KeyUse};
    use craft_ui::testing::focus::{Stop, intents_of, named_id, register_stop, widget};
    use craft_ui::testing::input::key_press;
    use craft_ui::testing::wheel::{register, take};

    #[derive(Default)]
    struct Pass {
        stirred: bool,
        wheel: bool,
        moves: usize,
        injected: bool,
    }
    let field = named_id("rerun_field");
    let log: Rc<RefCell<Vec<Pass>>> = Rc::default();
    let sink = log.clone();
    let mut show = move |ui: &mut Ui| {
        let ctx = ui.ctx().clone();
        widget(ui, field);
        register_stop(&ctx, Stop::new(field, KeyUse::of(Input::Text)));
        register(&ctx, WheelTaker::new(field, Rect::from_min_size(Pos2::ZERO, Vec2::splat(400.0))).vertical(true));
        let mut intents = intents_of(&ctx, Some(field), false);
        let mut moves = 0;
        while intents.take_move().is_some() {
            moves += 1;
        }
        sink.borrow_mut().push(Pass {
            stirred: craft_ui::runtime::pointer::with_pass_pointer(&ctx, |pass| pass.stirred),
            wheel: take(&ctx, field).is_some(),
            moves,
            injected: craft_ui::runtime::windows::WindowHost::of(&ctx).injected_pass(),
        });
    };
    let mut frames = Frames::new();
    frames.idle(2, &mut show);
    craft_ui::runtime::focus::request(&frames.ctx, FocusTarget::Id(field));
    frames.idle(2, &mut show);
    craft_ui::runtime::windows::WindowHost::of(&frames.ctx).inject_text(egui::ViewportId::ROOT, "x");
    log.borrow_mut().clear();
    let mut first = true;
    let events = vec![pointer::moved(Pos2::new(20.0, 20.0)), pointer::wheel(-30.0), key_press(egui::Key::ArrowRight, egui::Modifiers::NONE)];
    let passes = frames.frame(events, |ui| {
        if std::mem::take(&mut first) {
            craft_ui::runtime::frame::discard_pass(ui.ctx(), "test");
        }
        show(ui);
    });
    assert_eq!(passes, 2, "the frame reruns");
    let log = log.borrow();
    assert_eq!(log.len(), 2);
    assert_eq!(log.iter().filter(|pass| pass.stirred).count(), 1, "one pass saw the pointer move");
    assert_eq!(log.iter().filter(|pass| pass.wheel).count(), 1, "one pass took the wheel notch");
    assert_eq!(log.iter().map(|pass| pass.moves).sum::<usize>(), 1, "the key's intent arrived once");
    assert_eq!(log.iter().filter(|pass| pass.injected).count(), 1, "the injected step entered once");
    assert!(log[0].stirred && log[0].injected && !log[1].stirred && !log[1].injected, "the first pass carries the input");
}

/// An injected step that enters a frame behind a real pointer press waits for the next frame (one press per pass), and
/// the pass that carries it acts for the automation client. Guards against a step whose flight ended with the frame it
/// entered, so the pass its text arrived in read as the user's (`injected_pass` false).
#[trial]
fn an_injected_step_held_behind_a_press_arrives_in_an_injected_pass() {
    let log: Rc<RefCell<Vec<(bool, bool)>>> = Rc::default();
    let sink = log.clone();
    let mut show = move |ui: &mut Ui| {
        let ctx = ui.ctx().clone();
        let typed = ctx.input(|input| input.events.iter().any(|event| matches!(event, egui::Event::Text(text) if text == "x")));
        sink.borrow_mut().push((typed, craft_ui::runtime::windows::WindowHost::of(&ctx).injected_pass()));
    };
    let mut frames = Frames::new();
    frames.idle(2, &mut show);
    craft_ui::runtime::windows::WindowHost::of(&frames.ctx).inject_text(egui::ViewportId::ROOT, "x");
    log.borrow_mut().clear();
    let at = Pos2::new(20.0, 20.0);
    frames.frame(vec![pointer::moved(at), pointer::press(at)], &mut show);
    frames.frame(vec![pointer::release(at)], &mut show);
    frames.idle(2, &mut show);
    let log = log.borrow();
    let carrying: Vec<bool> = log.iter().filter(|(typed, _)| *typed).map(|(_, injected)| *injected).collect();
    assert_eq!(carrying, [true], "one pass carries the text, and it is the client's: {log:?}");
}

/// What one pass saw while queued injected moves ran into a press of the user's.
#[derive(Debug)]
struct QueuePass {
    /// The pass's input has a primary press.
    pressed: bool,
    /// How many of the injected moves (y = 250) its input has.
    injected_moves: usize,
    /// `injected_pass` read in the pass.
    injected: bool,
}

/// The y of the injected moves; the user presses elsewhere.
const QUEUED_Y: f32 = 250.0;

/// Queues `count` injected moves along y = [`QUEUED_Y`] and runs one idle frame, so the first runs and the rest wait.
fn queue_moves(frames: &mut Frames, count: u16, show: &mut impl FnMut(&mut Ui)) {
    use craft_ui::runtime::windows::{InjectedPointer, WindowHost};
    let host = WindowHost::of(&frames.ctx);
    for i in 0..count {
        let at = Pos2::new(20.0 + f32::from(i) * 12.0, QUEUED_Y);
        host.inject_pointer(egui::ViewportId::ROOT, InjectedPointer::move_to(at, craft_keymap::Mods::NONE, None));
    }
    frames.idle(1, show);
}

/// What `ctx`'s running pass sees of the queue, as [`QueuePass`].
fn queue_pass(ctx: &egui::Context) -> QueuePass {
    let (pressed, injected_moves) = ctx.input(|input| {
        let pressed = input.events.iter().any(|event| matches!(event, egui::Event::PointerButton { pressed: true, .. }));
        let moves = input.events.iter().filter(|event| matches!(event, egui::Event::PointerMoved(at) if (at.y - QUEUED_Y).abs() < 0.5)).count();
        (pressed, moves)
    });
    QueuePass { pressed, injected_moves, injected: craft_ui::runtime::windows::WindowHost::of(ctx).injected_pass() }
}

/// The user presses in a frame whose input also takes the next of a queue of injected moves. The one-press rule holds
/// the injected move back behind the press, so the pass that runs the press runs only the user's input: it does not
/// act for the automation client (`injected_pass` false). The held move arrives in the next frame, whose pass does.
/// The app asks whether the input is idle at each pass end, as a control channel does; that does not end the held
/// step's flight before it ran.
#[trial]
fn a_user_press_in_a_frame_with_a_held_back_injected_step_is_the_users() {
    let log: Rc<RefCell<Vec<QueuePass>>> = Rc::default();
    let sink = log.clone();
    let mut show = move |ui: &mut Ui| {
        let ctx = ui.ctx().clone();
        sink.borrow_mut().push(queue_pass(&ctx));
        craft_ui::runtime::windows::WindowHost::of(&ctx).injected_idle_at_pass_end();
    };
    let mut frames = Frames::new();
    frames.idle(2, &mut show);
    queue_moves(&mut frames, 6, &mut show);
    log.borrow_mut().clear();
    let at = Pos2::new(300.0, 150.0);
    frames.frame(vec![pointer::moved(at), pointer::press(at)], &mut show);
    frames.frame(vec![pointer::moved(at + Vec2::new(4.0, 0.0))], &mut show);
    let log = log.borrow();
    let press = log.iter().position(|pass| pass.pressed).expect("a pass ran the press");
    assert!(!log[press].injected, "the pass of the user's press acts for no client: {log:?}");
    assert_eq!(log[press].injected_moves, 0, "the injected move waits behind the press: {log:?}");
    let next = log.get(press + 1).expect("a pass follows the press");
    assert!(next.injected && next.injected_moves == 1, "the held move arrives in the next pass, which is the client's: {log:?}");
}

/// The application cancels injected input when the user's press starts a gesture. The injected move the one-press rule
/// held back behind that press goes with the queue: it never arrives, and no later pass acts for the client.
#[trial]
fn a_cancel_drops_the_injected_step_held_back_behind_a_press() {
    let log: Rc<RefCell<Vec<QueuePass>>> = Rc::default();
    let sink = log.clone();
    let mut show = move |ui: &mut Ui| {
        let ctx = ui.ctx().clone();
        let pass = queue_pass(&ctx);
        let host = craft_ui::runtime::windows::WindowHost::of(&ctx);
        if pass.pressed {
            host.cancel_injected();
        }
        sink.borrow_mut().push(pass);
        host.injected_idle_at_pass_end();
    };
    let mut frames = Frames::new();
    frames.idle(2, &mut show);
    queue_moves(&mut frames, 6, &mut show);
    log.borrow_mut().clear();
    let at = Pos2::new(300.0, 150.0);
    frames.frame(vec![pointer::moved(at), pointer::press(at)], &mut show);
    frames.frame(vec![pointer::moved(at + Vec2::new(4.0, 0.0))], &mut show);
    frames.frame(vec![pointer::release(at + Vec2::new(4.0, 0.0))], &mut show);
    frames.idle(3, &mut show);
    let log = log.borrow();
    let press = log.iter().position(|pass| pass.pressed).expect("a pass ran the press");
    let after = log.get(press..).unwrap_or_default();
    assert!(after.iter().all(|pass| pass.injected_moves == 0 && !pass.injected), "no injected move arrives after the cancel: {log:?}");
    assert!(craft_ui::runtime::windows::WindowHost::of(&frames.ctx).injected_idle(), "nothing stays queued or in flight");
}

/// The press frame runs twice (the app discards its first pass), and the application cancels injected input in the
/// rerun. The injected move the one-press rule held back behind the press still waits then, so the cancel drops it: it
/// never arrives, and nothing stays in flight.
#[trial]
fn a_cancel_in_a_rerun_of_the_press_frame_drops_the_held_back_step() {
    let log: Rc<RefCell<Vec<QueuePass>>> = Rc::default();
    let rerun = Rc::new(std::cell::Cell::new(false));
    let (sink, discard) = (log.clone(), rerun.clone());
    let mut show = move |ui: &mut Ui| {
        let ctx = ui.ctx().clone();
        let pass = queue_pass(&ctx);
        let host = craft_ui::runtime::windows::WindowHost::of(&ctx);
        if discard.get() {
            if ctx.current_pass_index() == 0 {
                ctx.request_discard("the press frame runs twice");
            } else {
                host.cancel_injected();
            }
        }
        sink.borrow_mut().push(pass);
        host.injected_idle_at_pass_end();
    };
    let mut frames = Frames::new();
    frames.idle(2, &mut show);
    queue_moves(&mut frames, 6, &mut show);
    log.borrow_mut().clear();
    let at = Pos2::new(300.0, 150.0);
    rerun.set(true);
    let passes = frames.frame(vec![pointer::moved(at), pointer::press(at)], &mut show);
    rerun.set(false);
    assert_eq!(passes, 2, "the press frame ran twice");
    frames.frame(vec![pointer::moved(at + Vec2::new(4.0, 0.0))], &mut show);
    frames.frame(vec![pointer::release(at + Vec2::new(4.0, 0.0))], &mut show);
    frames.idle(3, &mut show);
    let log = log.borrow();
    let press = log.iter().position(|pass| pass.pressed).expect("a pass ran the press");
    let after = log.get(press..).unwrap_or_default();
    assert!(after.iter().all(|pass| pass.injected_moves == 0 && !pass.injected), "no injected move arrives after the cancel: {log:?}");
    assert!(craft_ui::runtime::windows::WindowHost::of(&frames.ctx).injected_idle(), "nothing stays queued or in flight");
}

/// An injected move that rests, held back behind the user's press, arrives in the next frame and rests from there: the
/// pass it arrives in asks for the pass that ends its rest, so a client waiting for the move's reply gets it without
/// other input.
#[trial]
fn a_resting_step_held_back_behind_a_press_asks_for_the_pass_that_ends_its_rest() {
    use craft_ui::runtime::windows::{InjectedPointer, WindowHost};
    use std::sync::{Arc, Mutex, PoisonError};
    const REST: f64 = 0.5;
    let mut show = |ui: &mut Ui| {
        WindowHost::of(ui.ctx()).injected_idle_at_pass_end();
    };
    let mut frames = Frames::new();
    // Every repaint request with its delay, as the native event loop gets it.
    let wakes: Arc<Mutex<Vec<f64>>> = Arc::default();
    let sink = Arc::clone(&wakes);
    frames.ctx.set_repaint_observer(move |info| sink.lock().unwrap_or_else(PoisonError::into_inner).push(info.delay.as_secs_f64()));
    frames.idle(2, &mut show);
    let host = WindowHost::of(&frames.ctx);
    host.inject_pointer(egui::ViewportId::ROOT, InjectedPointer::move_resting(Pos2::new(20.0, QUEUED_Y), craft_keymap::Mods::NONE, None, REST));
    let at = Pos2::new(300.0, 150.0);
    frames.frame(vec![pointer::moved(at), pointer::press(at)], &mut show);
    wakes.lock().unwrap_or_else(PoisonError::into_inner).clear();
    frames.frame(vec![], &mut show);
    let asked = std::mem::take(&mut *wakes.lock().unwrap_or_else(PoisonError::into_inner));
    assert!(!host.injected_idle(), "the move rests after it arrived");
    assert!(asked.iter().any(|delay| (delay - REST).abs() < 1e-6), "the pass the move arrives in asks for the pass that ends its rest: {asked:?}");
    frames.advance(REST);
    frames.idle(2, &mut show);
    assert!(host.injected_idle(), "the rest has ended");
}

/// A cancel takes out the injected step's own events, not a user's equal ones held with it: the user presses the
/// pointer, then A, in the frame whose input also takes an injected press of A. The one-press rule holds both A presses
/// behind the pointer press; after the cancel the next frame gets the user's A press and release, and no other.
#[trial]
fn a_cancel_leaves_the_users_equal_events_held_with_the_injected_step() {
    use craft_ui::testing::input::key_press;
    let a_events: Rc<RefCell<Vec<Vec<bool>>>> = Rc::default();
    let sink = a_events.clone();
    let mut show = move |ui: &mut Ui| {
        let ctx = ui.ctx().clone();
        let (pressed, keys) = ctx.input(|input| {
            let pressed = input.events.iter().any(|event| matches!(event, egui::Event::PointerButton { pressed: true, .. }));
            let keys: Vec<bool> = input
                .events
                .iter()
                .filter_map(|event| match event {
                    egui::Event::Key { key: egui::Key::A, pressed, .. } => Some(*pressed),
                    _ => None,
                })
                .collect();
            (pressed, keys)
        });
        if pressed {
            craft_ui::runtime::windows::WindowHost::of(&ctx).cancel_injected();
        }
        sink.borrow_mut().push(keys);
    };
    let mut frames = Frames::new();
    frames.idle(2, &mut show);
    let host = craft_ui::runtime::windows::WindowHost::of(&frames.ctx);
    host.inject_key(egui::ViewportId::ROOT, craft_keymap::Key::A, craft_keymap::Mods::NONE, true);
    a_events.borrow_mut().clear();
    let at = Pos2::new(300.0, 150.0);
    let none = egui::Modifiers::NONE;
    frames.frame(
        vec![
            pointer::moved(at),
            pointer::press(at),
            key_press(egui::Key::A, none),
            egui::Event::Key { key: egui::Key::A, physical_key: Some(egui::Key::A), pressed: false, repeat: false, modifiers: none },
        ],
        &mut show,
    );
    frames.frame(vec![pointer::release(at)], &mut show);
    frames.idle(2, &mut show);
    let seen: Vec<bool> = a_events.borrow().iter().flatten().copied().collect();
    assert_eq!(seen, [true, false], "the user's A press and release arrive, the injected press does not");
}

/// The frame after the press gets the injected move the one-press rule held back, and runs twice (the app discards
/// its first pass). The rerun takes no next move: input enters a frame's first pass only, so the frame carries one
/// injected move.
#[trial]
fn a_rerun_of_the_frame_a_held_back_step_arrives_in_takes_no_next_step() {
    let log: Rc<RefCell<Vec<QueuePass>>> = Rc::default();
    let rerun = Rc::new(std::cell::Cell::new(false));
    let (sink, discard) = (log.clone(), rerun.clone());
    let mut show = move |ui: &mut Ui| {
        let ctx = ui.ctx().clone();
        if discard.get() && ctx.current_pass_index() == 0 {
            ctx.request_discard("the frame after the press runs twice");
        }
        sink.borrow_mut().push(queue_pass(&ctx));
        craft_ui::runtime::windows::WindowHost::of(&ctx).injected_idle_at_pass_end();
    };
    let mut frames = Frames::new();
    frames.idle(2, &mut show);
    queue_moves(&mut frames, 6, &mut show);
    let at = Pos2::new(300.0, 150.0);
    frames.frame(vec![pointer::moved(at), pointer::press(at)], &mut show);
    log.borrow_mut().clear();
    rerun.set(true);
    let passes = frames.frame(vec![], &mut show);
    rerun.set(false);
    assert_eq!(passes, 2, "the frame ran twice");
    let log = log.borrow();
    let moves: usize = log.iter().map(|pass| pass.injected_moves).sum();
    assert_eq!(moves, 1, "the frame carries the held move and no other: {log:?}");
    assert!(log.first().is_some_and(|pass| pass.injected_moves == 1), "the held move arrives in the first pass: {log:?}");
}

/// An injected move that rests has run; during its rest the user presses and then moves to the move's point, so the
/// one-press rule holds the user's move for the next frame. That move is the user's: the pass it arrives in acts for no
/// client.
#[trial]
fn a_users_held_event_equal_to_a_resting_step_that_ran_is_the_users() {
    use craft_ui::runtime::windows::{InjectedPointer, WindowHost};
    const REST: f64 = 0.5;
    let log: Rc<RefCell<Vec<QueuePass>>> = Rc::default();
    let sink = log.clone();
    let mut show = move |ui: &mut Ui| {
        let ctx = ui.ctx().clone();
        sink.borrow_mut().push(queue_pass(&ctx));
        WindowHost::of(&ctx).injected_idle_at_pass_end();
    };
    let mut frames = Frames::new();
    frames.still_clock();
    frames.idle(2, &mut show);
    let host = WindowHost::of(&frames.ctx);
    let target = Pos2::new(20.0, QUEUED_Y);
    host.inject_pointer(egui::ViewportId::ROOT, InjectedPointer::move_resting(target, craft_keymap::Mods::NONE, None, REST));
    frames.idle(1, &mut show);
    assert!(log.borrow().iter().any(|pass| pass.injected && pass.injected_moves == 1), "the move ran: {:?}", log.borrow());
    log.borrow_mut().clear();
    let at = Pos2::new(300.0, 150.0);
    frames.frame(vec![pointer::moved(at), pointer::press(at), pointer::moved(target)], &mut show);
    frames.frame(vec![], &mut show);
    assert!(log.borrow().iter().all(|pass| !pass.injected), "no pass after the move ran acts for the client: {:?}", log.borrow());
    frames.frame(vec![pointer::release(target)], &mut show);
    frames.advance(REST);
    frames.idle(2, &mut show);
    assert!(host.injected_idle(), "the rest has ended");
}

/// Off macOS a fractional Ctrl+wheel turn is a pinch step: the input hook makes it `Event::Zoom` before the one-press
/// rule. An injected Ctrl+wheel turn held back behind the user's press is that step, so the cancel the press starts
/// drops it: no zoom arrives, and nothing stays in flight.
#[trial]
fn a_cancel_drops_an_injected_ctrl_wheel_held_back_as_a_pinch() {
    use craft_ui::runtime::windows::WindowHost;
    let log: Rc<RefCell<Vec<(bool, usize, bool)>>> = Rc::default();
    let sink = log.clone();
    let mut show = move |ui: &mut Ui| {
        let ctx = ui.ctx().clone();
        let (pressed, wheels) = ctx.input(|input| {
            let pressed = input.events.iter().any(|event| matches!(event, egui::Event::PointerButton { pressed: true, .. }));
            let wheels = input.events.iter().filter(|event| matches!(event, egui::Event::Zoom(_) | egui::Event::MouseWheel { .. })).count();
            (pressed, wheels)
        });
        let host = WindowHost::of(&ctx);
        if pressed {
            host.cancel_injected();
        }
        sink.borrow_mut().push((pressed, wheels, host.injected_pass()));
        host.injected_idle_at_pass_end();
    };
    let mut frames = Frames::new();
    craft_ui::testing::windows::set_os(&frames.ctx, craft_host::target::Os::Windows);
    frames.idle(2, &mut show);
    let host = WindowHost::of(&frames.ctx);
    let turn = Vec2::new(0.0, 0.4);
    host.inject_wheel(egui::ViewportId::ROOT, Pos2::new(20.0, QUEUED_Y), turn, egui::MouseWheelUnit::Line, craft_keymap::Mods::CMD);
    // The move to the wheel's point runs; the turn waits.
    frames.idle(1, &mut show);
    log.borrow_mut().clear();
    let at = Pos2::new(300.0, 150.0);
    frames.frame(vec![pointer::moved(at), pointer::press(at)], &mut show);
    frames.frame(vec![pointer::release(at)], &mut show);
    frames.idle(3, &mut show);
    let log = log.borrow();
    let press = log.iter().position(|(pressed, ..)| *pressed).expect("a pass ran the press");
    let after = log.get(press..).unwrap_or_default();
    assert!(after.iter().all(|(_, wheels, injected)| *wheels == 0 && !injected), "no zoom arrives after the cancel: {log:?}");
    assert!(host.injected_idle(), "nothing stays queued or in flight");
}

/// What one pass saw while an injected step the key stage split ran.
#[derive(Debug)]
struct SplitPass {
    /// The frame the pass belongs to.
    frame: u64,
    /// How many injected moves (y = [`QUEUED_Y`]) its input has.
    moves: usize,
    /// `injected_pass` read in the pass.
    injected: bool,
    /// The focus egui has in the pass.
    focused: Option<egui::Id>,
}

/// What `ctx`'s running pass sees, as [`SplitPass`].
fn split_pass(ctx: &egui::Context) -> SplitPass {
    let moves = ctx
        .input(|input| input.events.iter().filter(|event| matches!(event, egui::Event::PointerMoved(at) if (at.y - QUEUED_Y).abs() < 0.5)).count());
    SplitPass {
        frame: ctx.cumulative_frame_nr(),
        moves,
        injected: craft_ui::runtime::windows::WindowHost::of(ctx).injected_pass(),
        focused: craft_ui::testing::focus::egui_focused(ctx),
    }
}

/// Two focus stops, so Tab moves the focus between them rather than going to egui.
fn two_stops(ui: &mut Ui) {
    use craft_ui::runtime::focus::KeyUse;
    use craft_ui::testing::focus::{Stop, named_id, register_stop, widget};
    for name in ["first", "second"] {
        widget(ui, named_id(name));
        register_stop(ui.ctx(), Stop::new(named_id(name), KeyUse::of(craft_behavior::Input::Pointer)));
    }
}

/// Queues an injected Shift+Tab held down and an injected move after it, then runs a frame in which the user types
/// "a": the Shift+Tab step joins that frame as a Shift and a Tab press, and the key stage holds a Tab after key input
/// for the next frame, so the step's Shift arrives and its Tab waits.
fn split_shift_tab(frames: &mut Frames, show: &mut impl FnMut(&mut Ui)) -> usize {
    use craft_ui::runtime::windows::{InjectedPointer, WindowHost};
    use craft_ui::testing::input::{key_press, text};
    let host = WindowHost::of(&frames.ctx);
    host.inject_key(egui::ViewportId::ROOT, craft_keymap::Key::Tab, craft_keymap::Mods::SHIFT, true);
    host.inject_pointer(egui::ViewportId::ROOT, InjectedPointer::move_to(Pos2::new(20.0, QUEUED_Y), craft_keymap::Mods::SHIFT, None));
    frames.frame(vec![key_press(egui::Key::A, egui::Modifiers::NONE), text("a")], show)
}

/// Checks that the frame after the split one got the held Tab as the client's step and took no next step: the Tab
/// moves the focus there, and the injected move comes one frame later still.
fn assert_rest_carried_alone(log: &[SplitPass]) {
    let split = log.first().expect("the split frame ran");
    let (f, before) = (split.frame, split.focused);
    assert!(log.iter().filter(|pass| pass.frame == f).all(|pass| pass.focused == before), "the Tab waits for the next frame: {log:?}");
    let next: Vec<&SplitPass> = log.iter().filter(|pass| pass.frame == f + 1).collect();
    assert!(!next.is_empty() && next.iter().all(|pass| pass.injected), "the frame that gets the Tab is the client's: {log:?}");
    assert!(log.iter().any(|pass| pass.frame > f && pass.focused != before), "the held Tab arrives and moves the focus: {log:?}");
    let moved = log.iter().find(|pass| pass.moves > 0).map(|pass| pass.frame);
    assert_eq!(moved, Some(f + 2), "the frame that gets the Tab takes no next step, so the move comes a frame later: {log:?}");
}

/// An injected step the key stage split (its Shift arrived, its Tab waits) stays in flight past the pass end, where the
/// app asks whether the input is idle as a control channel does: the frame that gets the Tab is the client's and takes
/// no next step.
#[trial]
fn a_partly_held_injected_step_stays_in_flight_until_the_rest_arrives() {
    let log: Rc<RefCell<Vec<SplitPass>>> = Rc::default();
    let sink = log.clone();
    let mut show = move |ui: &mut Ui| {
        two_stops(ui);
        let ctx = ui.ctx().clone();
        sink.borrow_mut().push(split_pass(&ctx));
        craft_ui::runtime::windows::WindowHost::of(&ctx).injected_idle_at_pass_end();
    };
    let mut frames = Frames::new();
    frames.idle(2, &mut show);
    log.borrow_mut().clear();
    split_shift_tab(&mut frames, &mut show);
    frames.idle(4, &mut show);
    assert_rest_carried_alone(&log.borrow());
}

/// The frame an injected step the key stage split entered runs twice (the app discards its first pass): the rerun gets
/// none of what waits, and the step stays in flight, so the frame that gets the Tab is the client's and takes no next
/// step.
#[trial]
fn a_rerun_of_the_frame_that_split_an_injected_step_keeps_it_in_flight() {
    let log: Rc<RefCell<Vec<SplitPass>>> = Rc::default();
    let rerun = Rc::new(std::cell::Cell::new(false));
    let (sink, discard) = (log.clone(), rerun.clone());
    let mut show = move |ui: &mut Ui| {
        two_stops(ui);
        let ctx = ui.ctx().clone();
        if discard.get() && ctx.current_pass_index() == 0 {
            ctx.request_discard("the frame that split the step runs twice");
        }
        sink.borrow_mut().push(split_pass(&ctx));
        craft_ui::runtime::windows::WindowHost::of(&ctx).injected_idle_at_pass_end();
    };
    let mut frames = Frames::new();
    frames.idle(2, &mut show);
    log.borrow_mut().clear();
    rerun.set(true);
    let passes = split_shift_tab(&mut frames, &mut show);
    rerun.set(false);
    assert_eq!(passes, 2, "the frame ran twice");
    frames.idle(4, &mut show);
    assert_rest_carried_alone(&log.borrow());
}

/// A cancel in the pass of the frame that split an injected step (its Shift arrived, its Tab waits) drops the waiting
/// Tab: it never arrives, so the focus stays, and nothing stays in flight. What injected input holds is what was
/// delivered: the Tab never went down, so a release of Tab has nothing to release.
#[trial]
fn a_cancel_drops_the_waiting_rest_of_a_partly_held_step_and_keeps_what_it_delivered() {
    let log: Rc<RefCell<Vec<SplitPass>>> = Rc::default();
    let cancel = Rc::new(std::cell::Cell::new(false));
    let (sink, cancelling) = (log.clone(), cancel.clone());
    let mut show = move |ui: &mut Ui| {
        two_stops(ui);
        let ctx = ui.ctx().clone();
        let host = craft_ui::runtime::windows::WindowHost::of(&ctx);
        if cancelling.get() {
            host.cancel_injected();
        }
        sink.borrow_mut().push(split_pass(&ctx));
        host.injected_idle_at_pass_end();
    };
    let mut frames = Frames::new();
    frames.idle(2, &mut show);
    log.borrow_mut().clear();
    cancel.set(true);
    split_shift_tab(&mut frames, &mut show);
    cancel.set(false);
    frames.idle(3, &mut show);
    {
        let log = log.borrow();
        let before = log.first().expect("the split frame ran").focused;
        assert!(log.iter().all(|pass| pass.focused == before && pass.moves == 0), "neither the Tab nor the move arrives: {log:?}");
    }
    let host = craft_ui::runtime::windows::WindowHost::of(&frames.ctx);
    assert!(host.injected_idle(), "nothing stays queued or in flight");
    host.inject_release(egui::ViewportId::ROOT, None, craft_ui::runtime::windows::Released::Key(craft_keymap::Key::Tab));
    assert!(host.injected_idle(), "the Tab never went down, so its release queues nothing");
}

/// A step an app injects while a frame's first pass runs (eframe runs `App::logic`, where an app drains its control
/// channel, inside the pass) waits for the next frame's first pass, though that frame reruns. Guards the step entering
/// the rerun: that pass is the frame's last, so nothing the step changes could show in the frame, as for an automation
/// click that acted a pass late.
#[trial]
fn a_step_injected_during_a_rerun_frame_enters_the_next_frames_first_pass() {
    use craft_ui::runtime::windows::WindowHost;
    let log: Rc<RefCell<Vec<(usize, bool)>>> = Rc::default();
    let sink = log.clone();
    let mut show = move |ui: &mut Ui| {
        let ctx = ui.ctx().clone();
        sink.borrow_mut().push((ctx.current_pass_index(), WindowHost::of(&ctx).injected_pass()));
    };
    let mut frames = Frames::new();
    frames.idle(2, &mut show);
    log.borrow_mut().clear();
    let mut first = true;
    let passes = frames.frame(Vec::new(), |ui| {
        if std::mem::take(&mut first) {
            WindowHost::of(ui.ctx()).inject_text(egui::ViewportId::ROOT, "x");
            craft_ui::runtime::frame::discard_pass(ui.ctx(), "test");
        }
        show(ui);
    });
    assert_eq!(passes, 2, "the frame reruns");
    frames.idle(2, &mut show);
    let log = log.borrow();
    let carrying: Vec<usize> = log.iter().filter(|(_, injected)| *injected).map(|(pass, _)| *pass).collect();
    assert_eq!(carrying, [0], "one pass carries the step, a frame's first: {log:?}");
}

fn downs(phases: &[PressPhase]) -> usize {
    phases.iter().filter(|phase| matches!(phase, PressPhase::Down { .. })).count()
}

/// The pointer moving to `at`, then one idle frame: the frames after it read the hover at `at`.
fn move_to(frames: &mut Frames, at: Pos2, show: &mut impl FnMut(&mut Ui)) {
    frames.frame(vec![pointer::moved(at)], &mut *show);
    frames.idle(1, show);
}

/// A press that enters and goes down in one frame, as an automation click does, then its release.
fn enter_and_click(frames: &mut Frames, at: Pos2, show: &mut impl FnMut(&mut Ui)) {
    frames.frame(vec![pointer::moved(at), pointer::press(at)], &mut *show);
    frames.frame(vec![pointer::release(at)], &mut *show);
    frames.idle(1, show);
}

/// A control in a panel body takes its press though egui's click target there is a later widget over the whole body
/// (a container whose own click part lies in its header) with no shape that takes a press at that point: the press
/// goes to the shape on top under it, whatever egui's widget order says.
#[trial]
fn a_control_takes_its_press_under_a_later_body_sized_widget() {
    const TAB: PartKey = PartKey::new("tab");
    let panel = ProbeRoot::new("panel", rect(100.0, 100.0, 300.0, 300.0), Sense::empty())
        .member(ProbeMember::new("well", rect(150.0, 200.0, 40.0, 20.0), Sense::CLICK))
        .member(ProbeMember::new("body", rect(100.0, 100.0, 300.0, 300.0), Sense::HOVER).part(ProbePart::new(
            TAB,
            rect(100.0, 100.0, 80.0, 24.0),
            Sense::CLICK,
        )));
    let (mut show_frame, log) = scene(vec![panel]);
    let mut frames = Frames::new();
    frames.idle(2, &mut show_frame);
    log.borrow_mut().clear();

    let well = Pos2::new(170.0, 210.0);
    enter_and_click(&mut frames, well, &mut show_frame);
    assert_eq!(egui_click_target(&frames.ctx), Some(ProbeRoot::id("body")), "egui's click target over the well is the body's widget");
    let log = log.borrow();
    assert_eq!(log.member_clicks(0, "well"), 1, "the well takes the click");
    assert_eq!(log.member_clicks(0, "body"), 0, "the body is not clicked");
    assert!(log.member_phases(0, "body", Some(TAB)).is_empty(), "the body's part saw no press");
    assert!(log.member_phases(0, "body", None).is_empty(), "the body's own shape saw no press");
}

const CORNER: PartKey = PartKey::new("corner");
const OVER_CORNER: Pos2 = Pos2::new(202.0, 152.0);
const OVER_EDITOR: Pos2 = Pos2::new(300.0, 200.0);
const OVER_CANVAS: Pos2 = Pos2::new(150.0, 350.0);

/// A canvas with a background part, a root nested in its body (a text editor) and a member shown after it (a text
/// frame with a corner handle at the editor's corner).
fn overlapping_canvas() -> ProbeRoot {
    ProbeRoot::new("canvas", rect(100.0, 100.0, 500.0, 300.0), Sense::empty())
        .arena()
        .part(ProbePart::new(BACKGROUND, rect(100.0, 100.0, 500.0, 300.0), Sense::CLICK | Sense::DRAG).level(HitLevel::Background, 0))
        .member(ProbeMember::new("editor", rect(200.0, 150.0, 200.0, 100.0), Sense::CLICK | Sense::DRAG).nested())
        .member(
            ProbeMember::new("frame", rect(100.0, 100.0, 500.0, 300.0), Sense::empty())
                .part(ProbePart::new(CORNER, rect(194.0, 144.0, 12.0, 12.0), Sense::CLICK | Sense::DRAG).level(HitLevel::Handle, 1)),
        )
}

/// Over the overlapping canvas: exactly one of the canvas background, the editor and the frame's corner starts each
/// press, the one whose shape is on top under it and takes both its click and its drag.
#[trial]
fn one_root_starts_a_press_where_roots_overlap_on_a_layer() {
    let (mut show_frame, log) = scene(vec![overlapping_canvas()]);
    let mut frames = Frames::new();
    frames.idle(2, &mut show_frame);

    for (at, expected) in [(OVER_CORNER, [0, 0, 1]), (OVER_EDITOR, [0, 1, 0]), (OVER_CANVAS, [1, 0, 0])] {
        log.borrow_mut().clear();
        enter_and_click(&mut frames, at, &mut show_frame);
        let log = log.borrow();
        let started = [
            downs(&log.root_phases(0, Some(BACKGROUND))),
            downs(&log.member_phases(0, "editor", None)),
            downs(&log.member_phases(0, "frame", Some(CORNER))),
        ];
        assert_eq!(started, expected, "at {at:?}: presses started on [canvas background, editor, frame corner]");
    }
}

/// Hover shows where a press goes: over the overlapping canvas, the shapes that read the pointer over them before a
/// press are the ones the press then starts on, and nothing a press would not reach hovers.
#[trial]
fn hover_shows_where_a_press_goes_where_roots_overlap() {
    let (mut show_frame, log) = scene(vec![overlapping_canvas()]);
    let mut frames = Frames::new();
    frames.idle(2, &mut show_frame);

    for at in [OVER_CORNER, OVER_EDITOR, OVER_CANVAS] {
        move_to(&mut frames, at, &mut show_frame);
        let hovered = {
            let log = log.borrow();
            let report = log.last_root(0);
            let editor = report.member("editor").expect("the editor shows");
            let frame = report.member("frame").expect("the frame shows");
            [report.root.part_hovered(BACKGROUND), editor.hovered, frame.part_hovered(CORNER)]
        };
        log.borrow_mut().clear();
        enter_and_click(&mut frames, at, &mut show_frame);
        let log = log.borrow();
        let started = [
            downs(&log.root_phases(0, Some(BACKGROUND))) > 0,
            downs(&log.member_phases(0, "editor", None)) > 0,
            downs(&log.member_phases(0, "frame", Some(CORNER))) > 0,
        ];
        assert_eq!(hovered, started, "at {at:?}: [canvas background, editor, frame corner] hovered as a press there starts");
        assert_eq!(hovered.iter().filter(|hovered| **hovered).count(), 1, "at {at:?}: one shape hovers");
    }
}

/// A clickable row with a nested button and a nested label that only shows a tooltip: over the button only the button
/// hovers, though the row contains the pointer; over the label both the label and the row hover, and the click goes to
/// the row.
#[trial]
fn a_root_under_a_nested_control_hovers_only_where_its_press_lands() {
    let row = ProbeRoot::new("row", rect(100.0, 100.0, 300.0, 40.0), Sense::CLICK)
        .member(ProbeMember::new("button", rect(320.0, 108.0, 60.0, 24.0), Sense::CLICK))
        .member(ProbeMember::new("label", rect(110.0, 108.0, 120.0, 24.0), Sense::HOVER));
    let (mut show_frame, log) = scene(vec![row]);
    let mut frames = Frames::new();
    frames.idle(2, &mut show_frame);

    let hovered = |log: &Log| {
        let report = log.last_root(0);
        let (button, label) = (report.member("button").expect("the button shows"), report.member("label").expect("the label shows"));
        [report.root.hovered, button.hovered, label.hovered]
    };
    move_to(&mut frames, Pos2::new(350.0, 120.0), &mut show_frame);
    assert_eq!(hovered(&log.borrow()), [false, true, false], "over the button: [row, button, label] hovered");
    assert!(log.borrow().last_root(0).root.contains_pointer, "the row contains the pointer over its button");
    move_to(&mut frames, Pos2::new(150.0, 120.0), &mut show_frame);
    assert_eq!(hovered(&log.borrow()), [true, false, true], "over the label: [row, button, label] hovered");
    move_to(&mut frames, Pos2::new(260.0, 120.0), &mut show_frame);
    assert_eq!(hovered(&log.borrow()), [true, false, false], "over the row alone: [row, button, label] hovered");

    log.borrow_mut().clear();
    enter_and_click(&mut frames, Pos2::new(150.0, 120.0), &mut show_frame);
    let log = log.borrow();
    assert_eq!(downs(&log.root_phases(0, None)), 1, "a press on the label starts on the row");
    assert!(log.member_phases(0, "label", None).is_empty(), "the label takes no press");
}

/// Hover and presses read one resolution of what lies under the pointer per pass, however many roots stack there.
#[trial]
fn one_pointer_resolution_per_pass_whatever_the_number_of_roots() {
    const NAMES: [&str; 8] = ["r0", "r1", "r2", "r3", "r4", "r5", "r6", "r7"];
    let counts = |roots: usize| {
        let stack = NAMES[..roots].iter().map(|name| ProbeRoot::new(name, rect(100.0, 100.0, 200.0, 100.0), Sense::CLICK)).collect();
        let (mut show_frame, _log) = scene(stack);
        let mut frames = Frames::new();
        frames.idle(2, &mut show_frame);
        let at = Pos2::new(200.0, 150.0);
        let mut counts = Vec::new();
        for events in [vec![pointer::moved(at)], vec![pointer::press(at)], vec![pointer::release(at)], Vec::new()] {
            frames.frame(events, &mut show_frame);
            counts.push(pointer::resolutions(&frames.ctx));
        }
        counts
    };
    let (one, eight) = (counts(1), counts(8));
    assert_eq!(one, eight, "resolutions per pass with one root and with eight stacked roots");
    assert!(one.iter().all(|count| *count <= 1), "at most one resolution per pass: {one:?}");
    assert!(one.contains(&1), "the pointer in the window is resolved: {one:?}");
}

/// A settled pass adds no root record to the shape record: each root shown in the pass before reuses its record. A
/// root that stops showing takes no press at its old place, a root that moves takes none at its old place, and each
/// takes presses where it shows.
#[trial]
fn settled_passes_reuse_root_records_and_a_hidden_or_moved_root_takes_no_press_at_its_old_place() {
    let base = ProbeRoot::new("base", rect(100.0, 100.0, 300.0, 200.0), Sense::CLICK);
    let top = ProbeRoot::new("top", rect(150.0, 150.0, 80.0, 40.0), Sense::CLICK);
    let moved = ProbeRoot::new("top", rect(300.0, 230.0, 80.0, 40.0), Sense::CLICK);
    // 0: the top root at its first place; 1: hidden; 2: moved.
    let state = Rc::new(std::cell::Cell::new(0));
    let log = Rc::new(RefCell::new(Log::default()));
    let mut show_frame = {
        let (state, log) = (state.clone(), log.clone());
        move |ui: &mut Ui| {
            let roots = match state.get() {
                0 => vec![base.clone(), top.clone()],
                1 => vec![base.clone()],
                _ => vec![base.clone(), moved.clone()],
            };
            let reports = show(ui, &roots);
            log.borrow_mut().frames.push(reports);
        }
    };
    let mut frames = Frames::new();
    frames.idle(1, &mut show_frame);
    assert!(pointer::records_created(&frames.ctx) >= 2, "the first pass records both roots");
    frames.idle(2, &mut show_frame);
    let mut created = Vec::new();
    for _ in 0..3 {
        frames.idle(1, &mut show_frame);
        created.push(pointer::records_created(&frames.ctx));
    }
    assert_eq!(created, [0, 0, 0], "settled passes add no root record");

    let (first, second) = (Pos2::new(190.0, 170.0), Pos2::new(340.0, 250.0));
    let presses = |frames: &mut Frames, mut show_frame: &mut dyn FnMut(&mut Ui), at: Pos2| {
        log.borrow_mut().clear();
        enter_and_click(frames, at, &mut show_frame);
        let log = log.borrow();
        let top = if log.frames.last().is_some_and(|reports| reports.len() > 1) { downs(&log.root_phases(1, None)) } else { 0 };
        (downs(&log.root_phases(0, None)), top)
    };
    assert_eq!(presses(&mut frames, &mut show_frame, first), (0, 1), "[base, top] presses: the top root takes a press at its place");

    state.set(1);
    frames.idle(1, &mut show_frame);
    assert_eq!(presses(&mut frames, &mut show_frame, first), (1, 0), "[base, top] presses with the top root hidden");

    state.set(0);
    frames.idle(3, &mut show_frame);
    state.set(2);
    frames.idle(1, &mut show_frame);
    assert_eq!(presses(&mut frames, &mut show_frame, second), (0, 1), "[base, top] presses at the moved root's place");
    frames.idle(2, &mut show_frame);
    assert_eq!(presses(&mut frames, &mut show_frame, first), (1, 0), "[base, top] presses at the moved root's old place");
}

const LINK: PartKey = PartKey::new("link");
const SURFACE: PartKey = PartKey::new("surface");

#[trial]
fn passed_drag_reaches_an_arena_roots_background_part() {
    let page = rect(100.0, 100.0, 400.0, 300.0);
    let area = rect(150.0, 150.0, 60.0, 40.0);
    let background = ProbePart::new(BACKGROUND, page, Sense::CLICK | Sense::DRAG).level(HitLevel::Background, 0);
    let field = ProbePart::new(SURFACE, area, Sense::CLICK | Sense::DRAG);
    let overlay = ProbePart::new(LINK, area, Sense::CLICK | Sense::PASSES_DRAG).level(HitLevel::Edge, 0).drag_to_root();
    let root = ProbeRoot::new("canvas", page, Sense::FOCUS | Sense::WHEEL)
        .arena()
        .part(background)
        .member(ProbeMember::new("parts", page, Sense::empty()).part(field).part(overlay));
    let (mut show_frame, log) = scene(vec![root]);
    let mut frames = Frames::new();
    frames.idle(2, &mut show_frame);
    drag(&mut frames, area.center(), Vec2::new(40.0, 30.0), &mut show_frame);
    assert_eq!(drags(&log.borrow().root_phases(0, Some(BACKGROUND))), 1, "background part takes the drag");
    assert_eq!(drags(&log.borrow().member_phases(0, "parts", Some(SURFACE))), 0, "field does not drag");
    log.borrow_mut().clear();
    pointer::click(&mut frames, area.center(), &mut show_frame);
    assert!(log.borrow().member_phases(0, "parts", Some(LINK)).iter().any(|phase| matches!(phase, PressPhase::Release { click: true, .. })));
}

/// A clickable overlay can send its drag to the canvas root past a draggable field.
#[trial]
fn passed_drag_can_target_the_arena_root_past_a_field() {
    let page = rect(100.0, 100.0, 400.0, 300.0);
    let area = rect(150.0, 150.0, 60.0, 40.0);
    let field = ProbePart::new(SURFACE, area, Sense::CLICK | Sense::DRAG);
    let comment = ProbePart::new(LINK, area, Sense::CLICK | Sense::PASSES_DRAG).level(HitLevel::Edge, 0).drag_to_root();
    let root = ProbeRoot::new("canvas", page, Sense::DRAG).arena().member(ProbeMember::new("parts", page, Sense::empty()).part(field).part(comment));
    let (mut show_frame, log) = scene(vec![root]);
    let mut frames = Frames::new();
    frames.idle(2, &mut show_frame);
    drag(&mut frames, area.center(), Vec2::new(40.0, 30.0), &mut show_frame);
    assert_eq!(drags(&log.borrow().root_phases(0, None)), 1, "canvas takes the drag");
    assert_eq!(drags(&log.borrow().member_phases(0, "parts", Some(SURFACE))), 0, "field does not drag");
    log.borrow_mut().clear();
    pointer::click(&mut frames, area.center(), &mut show_frame);
    assert!(log.borrow().member_phases(0, "parts", Some(LINK)).iter().any(|phase| matches!(phase, PressPhase::Release { click: true, .. })));
}

/// L-19: a link on a page clicks, but a drag that starts on it belongs to the page under it (production's
/// `Hit::declines_drag`). A press past slop on a click part that passes its drag gives the `DragStart` to the next
/// shape below that drags, whether that shape is the same root's own part or a root shown below; the link sees no
/// press of its own then, and a release within slop is the link's click with nothing below pressed.
#[trial]
fn a_press_over_a_passing_click_part_hands_its_drag_to_the_shape_below_in_its_root_and_in_the_root_below() {
    let page = rect(100.0, 100.0, 400.0, 300.0);
    let link_rect = rect(150.0, 150.0, 60.0, 20.0);
    let link = || ProbePart::new(LINK, link_rect, Sense::CLICK | Sense::PASSES_DRAG).level(HitLevel::Edge, 0);
    let surface = || ProbePart::new(SURFACE, page, Sense::DRAG).level(HitLevel::Background, 0);
    let own = vec![ProbeRoot::new("page", page, Sense::empty()).part(surface()).part(link())];
    let stacked = vec![ProbeRoot::new("page", page, Sense::empty()).part(surface()), ProbeRoot::new("link", link_rect, Sense::empty()).part(link())];
    // Each case: its roots, the root of the link and the root of the dragging shape below it.
    for (case, roots, link_root, below_root) in [("in its own root", own, 0, 0), ("in the root below", stacked, 1, 0)] {
        let (mut show_frame, log) = scene(roots);
        let mut frames = Frames::new();
        frames.idle(2, &mut show_frame);
        let on_link = link_rect.center();
        log.borrow_mut().clear();

        drag(&mut frames, on_link, Vec2::new(40.0, 30.0), &mut show_frame);
        {
            let log = log.borrow();
            let below = log.root_phases(below_root, Some(SURFACE));
            assert_eq!(drags(&below), 1, "{case}: the shape below takes the drag: {below:?}");
            assert!(matches!(below.last(), Some(PressPhase::Release { .. })), "{case}: and its release: {below:?}");
            let on = log.root_phases(link_root, Some(LINK));
            assert!(
                !on.iter().any(|phase| matches!(phase, PressPhase::DragStart { .. } | PressPhase::Release { click: true, .. })),
                "{case}: the link neither drags nor clicks: {on:?}"
            );
        }

        log.borrow_mut().clear();
        pointer::click(&mut frames, on_link, &mut show_frame);
        let log = log.borrow();
        let on = log.root_phases(link_root, Some(LINK));
        assert!(
            on.iter().any(|phase| matches!(phase, PressPhase::Release { click: true, .. })),
            "{case}: a release within slop clicks the link: {on:?}"
        );
        let below = log.root_phases(below_root, Some(SURFACE));
        assert!(below.is_empty(), "{case}: the shape below sees no press of a click: {below:?}");
    }
}

/// A secondary press over a part that drags and clicks but takes no context click (a transform box's) goes to the
/// context target under it, in its own root or in the root below, and the box sees none of it; a primary press there
/// is still the box's.
#[trial]
fn a_right_click_over_a_drag_only_part_reaches_the_context_target_under_it() {
    let page = rect(100.0, 100.0, 400.0, 300.0);
    let box_rect = rect(150.0, 150.0, 120.0, 80.0);
    let handle = || ProbePart::new(CORNER, box_rect, Sense::DRAG | Sense::CLICK).level(HitLevel::Handle, 0);
    let surface = || ProbePart::new(SURFACE, page, Sense::DRAG | Sense::CLICK | Sense::CONTEXT_CLICK).level(HitLevel::Background, 0);
    let own = vec![ProbeRoot::new("page", page, Sense::empty()).part(surface()).part(handle())];
    let stacked = vec![ProbeRoot::new("page", page, Sense::empty()).part(surface()), ProbeRoot::new("box", box_rect, Sense::empty()).part(handle())];
    for (case, roots, box_root) in [("in its own root", own, 0), ("in the root below", stacked, 1)] {
        let (mut show_frame, log) = scene(roots);
        let mut frames = Frames::new();
        frames.idle(2, &mut show_frame);
        let on_box = box_rect.center();
        move_to(&mut frames, on_box, &mut show_frame);
        log.borrow_mut().clear();
        frames.frame(vec![pointer::secondary(on_box, true)], &mut show_frame);
        frames.frame(vec![pointer::secondary(on_box, false)], &mut show_frame);
        frames.idle(1, &mut show_frame);
        {
            let log = log.borrow();
            let below = log.root_phases(0, Some(SURFACE));
            let released = below.iter().any(|phase| matches!(phase, PressPhase::Release { start, .. } if start.button == PointerButton::Secondary));
            assert!(released, "{case}: the context target under the box takes the right-click: {below:?}");
            let on = log.root_phases(box_root, Some(CORNER));
            assert!(on.is_empty(), "{case}: the box sees none of it: {on:?}");
        }
        log.borrow_mut().clear();
        enter_and_click(&mut frames, on_box, &mut show_frame);
        let log = log.borrow();
        assert_eq!(downs(&log.root_phases(box_root, Some(CORNER))), 1, "{case}: a primary press is still the box's");
    }
}

/// While a press on one root is held, another root the pointer moves over does not hover; it hovers once the press
/// ends.
#[trial]
fn a_held_press_keeps_hover_off_other_roots() {
    let a = ProbeRoot::new("a", rect(100.0, 100.0, 100.0, 40.0), Sense::CLICK);
    let b = ProbeRoot::new("b", rect(250.0, 100.0, 100.0, 40.0), Sense::CLICK);
    let (mut show_frame, log) = scene(vec![a, b]);
    let mut frames = Frames::new();
    frames.idle(2, &mut show_frame);
    let (on_a, on_b) = (Pos2::new(150.0, 120.0), Pos2::new(300.0, 120.0));

    frames.frame(vec![pointer::moved(on_a), pointer::press(on_a)], &mut show_frame);
    log.borrow_mut().clear();
    frames.frame(vec![pointer::moved(on_b)], &mut show_frame);
    frames.idle(1, &mut show_frame);
    assert!(log.borrow().frames.iter().all(|reports| !reports[1].root.hovered), "b does not hover while a's press is held");
    assert!(log.borrow().last_root(1).root.contains_pointer, "b contains the pointer");

    frames.frame(vec![pointer::release(on_b)], &mut show_frame);
    frames.idle(1, &mut show_frame);
    assert!(log.borrow().last_root(1).root.hovered, "b hovers once the press ends");
}

/// A pick's modifiers are the ones its release carried: Shift that came after the button went down and is let go in
/// the release's pass belongs to the pick in that pass only; every other pass reads the held modifiers.
#[trial]
fn a_click_carries_the_modifiers_its_release_carried() {
    let seen: Rc<RefCell<Vec<(bool, bool, bool)>>> = Rc::default();
    let sink = seen.clone();
    let mut show = move |ui: &mut Ui| {
        let frame = craft_ui::runtime::pointer::frame(ui.ctx());
        sink.borrow_mut().push((frame.release.is_some(), frame.pick_mods.shift, frame.mods.shift));
    };
    let mut frames = Frames::new();
    frames.idle(2, &mut show);
    let at = Pos2::new(150.0, 120.0);
    frames.frame(vec![pointer::moved(at), pointer::press(at)], &mut show);
    seen.borrow_mut().clear();
    let release = egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::SHIFT };
    frames.frame(vec![release], &mut show);
    frames.idle(1, &mut show);
    let seen = seen.borrow();
    assert!(seen.iter().any(|(released, ..)| *released), "the release pass ran: {seen:?}");
    for (released, pick, held) in seen.iter() {
        assert!(!held, "no Shift is held: {seen:?}");
        assert_eq!(pick, released, "Shift is the pick's in the release pass only: {seen:?}");
    }
}

/// A press of another button counts in the click run as a primary one does: a primary click, a middle click (a pan the
/// view tools take) and a primary click make the last a triple click, as the old apps counted them. Only primary
/// presses carry the count.
#[trial]
fn a_middle_click_between_primary_clicks_counts_in_the_click_run() {
    let at = Pos2::new(50.0, 50.0);
    let counts: Rc<RefCell<Vec<u32>>> = Rc::default();
    let sink = counts.clone();
    let mut show = move |ui: &mut Ui| {
        if let Some(press) = craft_ui::runtime::pointer::frame(ui.ctx()).press.filter(|press| press.button == craft_behavior::PointerButton::Primary)
        {
            sink.borrow_mut().push(press.clicks);
        }
    };
    let mut frames = Frames::new();
    frames.idle(2, &mut show);
    frames.frame(vec![pointer::moved(at)], &mut show);
    for button in ["primary", "middle", "primary"] {
        let (down, up) =
            if button == "middle" { (pointer::middle(at, true), pointer::middle(at, false)) } else { (pointer::press(at), pointer::release(at)) };
        frames.frame(vec![down], &mut show);
        frames.frame(vec![up], &mut show);
    }
    let counts = counts.borrow();
    assert!(counts.len() == 2 && counts[1] == counts[0] + 2, "the middle press counts in the run: {counts:?}");
}

/// A press that became a drag leaves the click run: a press at the same place right after the drag's release is a
/// single press, as only clicks counted toward a double click in the old apps.
#[trial]
fn a_press_after_a_drag_starts_a_new_click_run() {
    let at = Pos2::new(50.0, 50.0);
    let counts: Rc<RefCell<Vec<u32>>> = Rc::default();
    let sink = counts.clone();
    let mut show = move |ui: &mut Ui| {
        if let Some(press) = craft_ui::runtime::pointer::frame(ui.ctx()).press {
            sink.borrow_mut().push(press.clicks);
        }
    };
    let mut frames = Frames::new();
    frames.idle(2, &mut show);
    frames.frame(vec![pointer::moved(at), pointer::press(at)], &mut show);
    frames.frame(vec![pointer::moved(at + Vec2::new(60.0, 0.0))], &mut show);
    frames.frame(vec![pointer::moved(at), pointer::release(at)], &mut show);
    for _ in 0..2 {
        frames.frame(vec![pointer::press(at)], &mut show);
        frames.frame(vec![pointer::release(at)], &mut show);
    }
    let counts = counts.borrow();
    assert!(counts.len() == 3 && counts[1] == 1 && counts[2] == 2, "the drag's press is out of the run, the clicks after it count: {counts:?}");
}

/// The pointer-move gate (photocraft#17148): a move over the same shapes and widgets of the last pass runs no pass; a move
/// onto another root's shape, into a rect that follows the pointer, or into the window from outside runs one.
#[trial]
fn a_move_that_changes_nothing_under_the_pointer_needs_no_pass() {
    use craft_ui::runtime::pointer::{follows_pointer, move_needs_pass};
    use egui::ViewportId;
    let left = rect(100.0, 100.0, 120.0, 40.0);
    let right = rect(300.0, 100.0, 120.0, 40.0);
    let follow = rect(100.0, 300.0, 200.0, 100.0);
    let roots = vec![ProbeRoot::new("left", left, Sense::CLICK), ProbeRoot::new("right", right, Sense::CLICK)];
    let (mut scene, _) = scene(roots);
    let mut show = move |ui: &mut Ui| {
        scene(ui);
        follows_pointer(ui.ctx(), follow);
    };
    let mut frames = Frames::new();
    frames.idle(2, &mut show);
    let needs = |from: Option<Pos2>, to: Pos2| move_needs_pass(&frames.ctx, ViewportId::ROOT, from, to);
    let inside = left.center();
    assert!(!needs(Some(inside), inside + Vec2::new(10.0, 3.0)), "a move within one root's shape changes nothing");
    assert!(needs(Some(inside), right.center()), "a move onto another root runs a pass");
    assert!(needs(Some(inside), Pos2::new(250.0, 120.0)), "a move off the root runs a pass");
    assert!(!needs(Some(Pos2::new(250.0, 30.0)), Pos2::new(260.0, 40.0)), "a move over empty room changes nothing");
    assert!(needs(Some(follow.center()), follow.center() + Vec2::new(5.0, 0.0)), "a move in a rect that follows the pointer runs a pass");
    assert!(needs(None, inside), "the pointer coming in runs a pass");
}

/// The part of `Knob` over its start half.
const KNOB: PartKey = PartKey::new("knob");

/// A leaf whose knob part covers its start half, and which logs where the pointer hovers on the knob each pass
/// (`Cx::hover_pos`).
#[derive(craft_ui::contract::Component)]
struct Knob<'a> {
    #[common]
    common: craft_ui::contract::Common,
    seen: &'a RefCell<Vec<Option<Pos2>>>,
}

impl craft_ui::contract::Component for Knob<'_> {
    const ROLE: craft_ui::contract::Role = craft_ui::contract::Role::GROUP;
    type Style = craft_ui_test_kit::contract::PlainStyle;
    type Output = egui::Response;

    fn style(_: &craft_ui::style::StyleCx<'_>, _: KnobStyleKey) -> Self::Style {
        craft_ui_test_kit::contract::PlainStyle::min(Vec2::new(200.0, 40.0))
    }

    fn parts(&mut self, rect: Rect, cx: &mut craft_ui::contract::PartsCx<'_, Self>) {
        cx.part(KNOB, Rect::from_min_max(rect.min, rect.center_bottom()));
    }

    fn update(&mut self, cx: &mut craft_ui::contract::Cx<'_, Self>) {
        use craft_ui::contract::Pointer as _;
        self.seen.borrow_mut().push(cx.hover_pos(KNOB));
    }

    fn finish(self, cx: craft_ui::contract::Cx<'_, Self>) -> egui::Response {
        cx.response.clone()
    }
}

/// The knob at `KNOB_AT`, logging into `seen`.
fn show_knob(seen: &RefCell<Vec<Option<Pos2>>>) -> impl FnMut(&mut Ui) + '_ {
    use craft_ui::contract::Show as _;
    move |ui: &mut Ui| {
        Knob { common: craft_ui::contract::Common::new(), seen }.show_at(ui, KNOB_AT);
    }
}

const KNOB_AT: Rect = Rect { min: Pos2::new(100.0, 100.0), max: Pos2::new(300.0, 140.0) };

/// `Cx::hover_pos` gives the hover point while the part is hovered, and nothing over the rest of the component.
#[trial]
fn hover_pos_reads_the_point_over_its_part_only() {
    let seen = RefCell::new(Vec::new());
    let mut show = show_knob(&seen);
    let mut frames = Frames::new();
    frames.idle(2, &mut show);
    let on_knob = Pos2::new(130.0, 120.0);
    frames.frame(vec![pointer::moved(on_knob)], &mut show);
    assert_eq!(seen.borrow().last(), Some(&Some(on_knob)), "the point over the knob, in the component's layer space");
    frames.frame(vec![pointer::moved(Pos2::new(260.0, 120.0))], &mut show);
    assert_eq!(seen.borrow().last(), Some(&None), "no point over the rest of the component");
}

/// A component that read the hover position on its part follows the pointer there: a move within the part needs a
/// pass (`move_needs_pass`); over the rest of the component, which it read nothing on, a move needs none.
#[trial]
fn a_hover_position_read_follows_the_pointer() {
    use craft_ui::runtime::pointer::move_needs_pass;
    let seen = RefCell::new(Vec::new());
    let mut show = show_knob(&seen);
    let mut frames = Frames::new();
    frames.idle(2, &mut show);
    let (on_knob, off_knob) = (Pos2::new(130.0, 120.0), Pos2::new(260.0, 120.0));
    let step = Vec2::new(5.0, 0.0);
    frames.frame(vec![pointer::moved(on_knob)], &mut show);
    assert!(move_needs_pass(&frames.ctx, egui::ViewportId::ROOT, Some(on_knob), on_knob + step), "a move within the read part runs a pass");
    frames.frame(vec![pointer::moved(off_knob)], &mut show);
    assert!(
        !move_needs_pass(&frames.ctx, egui::ViewportId::ROOT, Some(off_knob), off_knob + step),
        "a move over the rest of the component, which read no position, runs none"
    );
}

/// Two overlapping parts of one root that hit both points of a move, where the nearest centre picks another part at
/// the end: the hover changes, so the move runs a pass.
#[trial]
fn a_move_that_changes_the_nearest_part_needs_a_pass() {
    use craft_ui::runtime::pointer::move_needs_pass;
    use egui::ViewportId;
    const LEFT: PartKey = PartKey::new("left");
    const RIGHT: PartKey = PartKey::new("right");
    let root = ProbeRoot::new("parts", rect(0.0, 0.0, 140.0, 100.0), Sense::empty())
        .part(ProbePart::new(LEFT, rect(0.0, 0.0, 100.0, 100.0), Sense::CLICK))
        .part(ProbePart::new(RIGHT, rect(40.0, 0.0, 100.0, 100.0), Sense::CLICK));
    let (mut show, _) = scene(vec![root]);
    let mut frames = Frames::new();
    frames.idle(2, &mut show);
    let needs = |from: Pos2, to: Pos2| move_needs_pass(&frames.ctx, ViewportId::ROOT, Some(from), to);
    assert!(!needs(Pos2::new(60.0, 50.0), Pos2::new(65.0, 50.0)), "both points nearer the left part's centre");
    assert!(needs(Pos2::new(60.0, 50.0), Pos2::new(80.0, 50.0)), "the right part's centre is nearer at the end");
}

#[trial]
fn a_passed_drag_keeps_the_qualified_targets_original_primary_modifiers() {
    let page = rect(100.0, 100.0, 400.0, 300.0);
    let link_rect = rect(150.0, 150.0, 60.0, 20.0);
    let surface = ProbePart::new(SURFACE, page, Sense::DRAG).level(HitLevel::Background, 0).primary_modifiers(craft_keymap::Mods::ALT);
    let link = ProbePart::new(LINK, link_rect, Sense::CLICK | Sense::PASSES_DRAG).level(HitLevel::Edge, 0);
    let (mut show, log) = scene(vec![ProbeRoot::new("qualified page", page, Sense::empty()).part(surface).part(link)]);
    let mut frames = Frames::new();
    frames.idle(2, &mut show);
    let at = link_rect.center();
    let down = egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::ALT };
    frames.frame(vec![egui::Event::ModifiersChanged(egui::Modifiers::ALT), pointer::moved(at), down], &mut show);
    frames.frame(vec![egui::Event::ModifiersChanged(egui::Modifiers::NONE), pointer::moved(at + Vec2::new(40.0, 30.0))], &mut show);
    frames.frame(vec![pointer::release(at + Vec2::new(40.0, 30.0))], &mut show);
    frames.idle(2, &mut show);
    let phases = log.borrow().root_phases(0, Some(SURFACE));
    assert_eq!(drags(&phases), 1, "the initial Alt still qualifies the target when a drag passes after Alt is up: {phases:?}");
    assert!(matches!(phases.last(), Some(PressPhase::Release { .. })));
}

#[trial]
fn a_primary_modifier_qualified_part_leaves_secondary_clicks_to_the_context_part() {
    let page = rect(100.0, 100.0, 400.0, 300.0);
    let area = rect(150.0, 150.0, 60.0, 40.0);
    for mods in [egui::Modifiers::NONE, egui::Modifiers::ALT] {
        let surface = ProbePart::new(SURFACE, page, Sense::CONTEXT_CLICK).level(HitLevel::Background, 0);
        let top = ProbePart::new(CORNER, area, Sense::CLICK | Sense::DRAG).level(HitLevel::Handle, 0).primary_modifiers(craft_keymap::Mods::ALT);
        let (mut show, log) = scene(vec![ProbeRoot::new("qualified context", page, Sense::empty()).part(surface).part(top)]);
        let mut frames = Frames::new();
        frames.idle(2, &mut show);
        let at = area.center();
        let button = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Secondary, pressed, modifiers: mods };
        frames.frame(vec![egui::Event::ModifiersChanged(mods), pointer::moved(at), button(true), button(false)], &mut show);
        frames.idle(2, &mut show);
        let log = log.borrow();
        assert!(
            log.root_phases(0, Some(SURFACE))
                .iter()
                .any(|phase| matches!(phase, PressPhase::Release { start, click: true, .. } if start.button == PointerButton::Secondary))
        );
        assert!(log.root_phases(0, Some(CORNER)).is_empty(), "a primary qualifier never takes another button");
    }
}

#[trial]
fn a_qualified_press_focus_uses_its_down_modifiers_but_later_predictions_use_held_modifiers() {
    use craft_behavior::focus::PressFocus;
    let area = rect(100.0, 100.0, 250.0, 180.0);
    let bottom = ProbePart::new(SURFACE, area, Sense::CLICK | Sense::KEEP_FOCUS).level(HitLevel::Background, 0);
    let top = ProbePart::new(CORNER, area, Sense::CLICK | Sense::TAKE_FOCUS).level(HitLevel::Handle, 0).primary_modifiers(craft_keymap::Mods::ALT);
    let (mut body, _) = scene(vec![ProbeRoot::new("qualified focus", area, Sense::empty()).part(bottom).part(top)]);
    let at = area.center();
    let observed = Rc::new(RefCell::new(Vec::new()));
    let seen = Rc::clone(&observed);
    let mut show = move |ui: &mut Ui| {
        body(ui);
        if craft_ui::runtime::pointer::frame(ui.ctx()).press.is_some_and(|press| press.button == PointerButton::Primary) {
            seen.borrow_mut().push(craft_ui::testing::sensing::press_focus(ui.ctx(), at));
        }
    };
    let mut frames = Frames::new();
    frames.idle(2, &mut show);
    frames.frame(vec![pointer::moved(at)], &mut show);
    assert_eq!(craft_ui::testing::sensing::press_focus(&frames.ctx, at), Some(PressFocus::Keep));
    let button = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::ALT };
    frames.frame(
        vec![egui::Event::ModifiersChanged(egui::Modifiers::ALT), button(true), button(false), egui::Event::ModifiersChanged(egui::Modifiers::NONE)],
        &mut show,
    );
    frames.idle(3, &mut show);
    assert!(!observed.borrow().is_empty(), "the actual down was observed");
    assert!(observed.borrow().iter().all(|focus| *focus == Some(PressFocus::Take)));
    assert_eq!(
        craft_ui::testing::sensing::press_focus(&frames.ctx, at),
        Some(PressFocus::Keep),
        "the old Alt press cannot affect a later plain hover query"
    );
}

type DeliveredPress = (u64, PointerButton, Option<craft_keymap::Mods>);

fn delivered_presses(ui: &Ui) -> Vec<DeliveredPress> {
    let frame = ui.ctx().cumulative_frame_nr();
    craft_ui::runtime::pointer::with_pass_pointer(ui.ctx(), |pass| {
        let mods = pass.frame.as_ref().and_then(|frame| frame.press_mods);
        pass.events
            .iter()
            .filter_map(|event| match event {
                craft_behavior::PointerEvent::Pressed { button, .. } => Some((frame, *button, mods)),
                _ => None,
            })
            .collect()
    })
}

#[trial]
fn mixed_button_arrivals_deliver_the_primary_before_the_secondary_with_its_modifiers() {
    let area = rect(100.0, 100.0, 250.0, 180.0);
    let bottom = ProbePart::new(SURFACE, area, Sense::CLICK | Sense::DRAG).level(HitLevel::Background, 0);
    let top = ProbePart::new(CORNER, area, Sense::CLICK | Sense::DRAG).level(HitLevel::Handle, 0).primary_modifiers(craft_keymap::Mods::ALT);
    let (mut body, log) = scene(vec![ProbeRoot::new("mixed button qualifiers", area, Sense::empty()).part(bottom).part(top)]);
    let deliveries = Rc::new(RefCell::new(Vec::new()));
    let seen = Rc::clone(&deliveries);
    let mut show = move |ui: &mut Ui| {
        body(ui);
        seen.borrow_mut().extend(delivered_presses(ui));
    };
    let mut frames = Frames::new();
    frames.idle(2, &mut show);
    let at = area.center();
    frames.frame(vec![pointer::moved(at)], &mut show);
    log.borrow_mut().clear();
    let button = |button, pressed, modifiers| egui::Event::PointerButton { pos: at, button, pressed, modifiers };
    frames.frame(
        vec![
            egui::Event::ModifiersChanged(egui::Modifiers::ALT),
            button(egui::PointerButton::Primary, true, egui::Modifiers::ALT),
            egui::Event::ModifiersChanged(egui::Modifiers::NONE),
            button(egui::PointerButton::Secondary, true, egui::Modifiers::NONE),
        ],
        &mut show,
    );
    assert_eq!(deliveries.borrow().len(), 1, "H0 delivers only the primary press from the arrival batch in this frame");
    frames.idle(1, &mut show);
    let delivered = deliveries.borrow().clone();
    assert_eq!(delivered.len(), 2, "the next frame receives the held-back secondary press");
    assert_ne!(delivered[0].0, delivered[1].0, "primary and secondary presses are delivered in separate frames");
    assert_eq!((delivered[0].1, delivered[0].2), (PointerButton::Primary, Some(craft_keymap::Mods::ALT)), "the primary snapshot is Alt");
    assert_eq!((delivered[1].1, delivered[1].2), (PointerButton::Secondary, Some(craft_keymap::Mods::NONE)), "the secondary snapshot is plain");
    let phases = log.borrow().root_phases(0, Some(CORNER));
    assert!(
        phases.iter().any(|phase| matches!(phase, PressPhase::Down { start, .. } if start.button == PointerButton::Primary)),
        "the Alt-qualified part owns the primary down: {phases:?}"
    );
    assert!(
        !log.borrow()
            .root_phases(0, Some(SURFACE))
            .iter()
            .any(|phase| matches!(phase, PressPhase::Down { start, .. } if start.button == PointerButton::Primary)),
        "the later plain secondary press must not redirect the primary down"
    );
    frames.frame(
        vec![
            button(egui::PointerButton::Primary, false, egui::Modifiers::NONE),
            button(egui::PointerButton::Secondary, false, egui::Modifiers::NONE),
        ],
        &mut show,
    );
    frames.idle(3, &mut show);
}

#[trial]
fn mixed_button_arrivals_keep_primary_focus_and_later_held_modifiers_separate() {
    use craft_behavior::focus::PressFocus;
    let area = rect(100.0, 100.0, 250.0, 180.0);
    let bottom = ProbePart::new(SURFACE, area, Sense::CLICK | Sense::KEEP_FOCUS).level(HitLevel::Background, 0);
    let top = ProbePart::new(CORNER, area, Sense::CLICK | Sense::TAKE_FOCUS).level(HitLevel::Handle, 0).primary_modifiers(craft_keymap::Mods::ALT);
    let (mut body, _) = scene(vec![ProbeRoot::new("mixed button focus", area, Sense::empty()).part(bottom).part(top)]);
    let deliveries = Rc::new(RefCell::new(Vec::new()));
    let delivered = Rc::clone(&deliveries);
    let at = area.center();
    let observed = Rc::new(RefCell::new(Vec::new()));
    let seen = Rc::clone(&observed);
    let mut show = move |ui: &mut Ui| {
        body(ui);
        delivered.borrow_mut().extend(delivered_presses(ui));
        if ui.input(|input| input.pointer.primary_pressed()) {
            seen.borrow_mut().push(craft_ui::testing::sensing::press_focus(ui.ctx(), at));
        }
    };
    let mut frames = Frames::new();
    frames.idle(2, &mut show);
    frames.frame(vec![pointer::moved(at)], &mut show);
    let button = |button, pressed, modifiers| egui::Event::PointerButton { pos: at, button, pressed, modifiers };
    frames.frame(
        vec![
            egui::Event::ModifiersChanged(egui::Modifiers::ALT),
            button(egui::PointerButton::Primary, true, egui::Modifiers::ALT),
            button(egui::PointerButton::Secondary, true, egui::Modifiers::ALT),
            egui::Event::ModifiersChanged(egui::Modifiers::NONE),
        ],
        &mut show,
    );
    assert_eq!(deliveries.borrow().len(), 1, "the last-arriving secondary press is held for another frame");
    frames.idle(1, &mut show);
    let delivered = deliveries.borrow().clone();
    assert_eq!(delivered.len(), 2, "both button presses are eventually delivered");
    assert_ne!(delivered[0].0, delivered[1].0, "focus never sees both primary and secondary presses in one pass");
    assert_eq!(delivered[0].1, PointerButton::Primary, "the first pass classifies the primary press");
    assert_eq!(delivered[1].1, PointerButton::Secondary, "the later pass does not reclassify the primary press");
    assert_eq!(
        (delivered[0].2, delivered[1].2),
        (Some(craft_keymap::Mods::ALT), Some(craft_keymap::Mods::ALT)),
        "each delivered press keeps its own down modifiers"
    );
    assert!(!observed.borrow().is_empty(), "the pass contains an actual primary down");
    assert!(
        observed.borrow().iter().all(|focus| *focus == Some(PressFocus::Take)),
        "the primary down keeps its qualified focus classification: {:?}",
        observed.borrow()
    );
    frames.frame(
        vec![
            button(egui::PointerButton::Primary, false, egui::Modifiers::NONE),
            button(egui::PointerButton::Secondary, false, egui::Modifiers::NONE),
        ],
        &mut show,
    );
    frames.idle(3, &mut show);
    assert_eq!(
        craft_ui::testing::sensing::press_focus(&frames.ctx, at),
        Some(PressFocus::Keep),
        "a later event-free prediction uses held modifiers instead of the retained Alt snapshot"
    );
}
