//! Tests of memoized views that hold with the replay audit and without it. Written for this rule.

thread_local! {
    static RUNS: Cell<usize> = const { Cell::new(0) };
    static AUDITED: Cell<usize> = const { Cell::new(0) };
    static WIDTH: Cell<f32> = const { Cell::new(0.0) };
    static HIDDEN: Cell<usize> = const { Cell::new(0) };
}

fn panel(_: &mut Panel, ui: &mut Ui) {
    RUNS.set(RUNS.get() + 1);
    WIDTH.set(ui.available_width());
    if ui.available_width() < 10.0 {
        HIDDEN.set(HIDDEN.get() + 1);
    }
}

fn mount() -> Fixture {
    Fixture::new(|ui| {
        MemoView::new("panel", Panel {}, panel).show(ui);
    })
}

/// The test turns the audit off.
#[trial]
fn a_panel_replays() {
    let mut fixture = mount();
    craft_ui::testing::audit_replays(fixture.ctx(), false);
    fixture.settle();
    let runs = RUNS.get();
    fixture.frame(Vec::new());
    assert_eq!(RUNS.get(), runs);
}

fn audited_panel(_: &mut Panel, ui: &mut Ui) {
    if !in_audit_run(ui.ctx()) {
        AUDITED.with(|runs| runs.set(runs.get() + 1));
    }
}

/// The view counts no run of the audit.
#[trial]
fn a_panel_that_knows_the_audit_replays() {
    let mut fixture = Fixture::new(|ui| {
        MemoView::new("panel", Panel {}, audited_panel).show(ui);
    });
    fixture.settle();
    let runs = AUDITED.get();
    fixture.frame(Vec::new());
    assert_eq!(AUDITED.get(), runs);
}

/// More runs than before, a width that stays, and a run that only a narrow panel counts.
#[trial]
fn a_wider_panel_runs_again() {
    let mut fixture = mount();
    fixture.settle();
    let (runs, width, hidden) = (RUNS.get(), WIDTH.get(), HIDDEN.get());
    fixture.room(vec2(400.0, 300.0)).settle();
    assert!(RUNS.get() > runs);
    assert_ne!(RUNS.get(), runs);
    assert_eq!(WIDTH.get(), width);
    assert_eq!(HIDDEN.get(), hidden);
}

/// The counter is outside the memoized view, so the audit does not reach it.
#[trial]
fn a_settled_window_draws_no_frame() {
    let frames = Rc::new(Cell::new(0));
    let counted = Rc::clone(&frames);
    let mut fixture = Fixture::new(move |ui| {
        counted.set(counted.get() + 1);
        MemoView::new("panel", Panel {}, panel).show(ui);
    });
    fixture.settle();
    let before = frames.get();
    fixture.idle();
    assert_eq!(frames.get(), before);
}

/// The view runs once more with other props, in either mode.
#[trial]
fn a_changed_panel_runs_once() {
    let mut fixture = mount();
    fixture.settle();
    let expected = RUNS.get() + 1;
    let next = RUNS.with(|runs| runs.get() + 1);
    change(&mut fixture);
    fixture.frame(Vec::new());
    assert_eq!(RUNS.get(), expected);
    assert_eq!(RUNS.get(), next);
}

fn texts(fixture: &Fixture) -> usize {
    fixture.texts().len()
}

/// Nothing between the two counts runs a frame, so the audit has no view to run.
#[trial]
fn a_look_at_a_settled_panel_runs_nothing() {
    let mut fixture = mount();
    fixture.settle();
    let runs = RUNS.get();
    let id = fixture.ctx().viewport_id();
    fixture.room(vec2(400.0, 300.0)).hold(Modifiers::NONE);
    fixture.idle(0);
    let mut later = || fixture.settle();
    let (mut video, mut state) = (Video::new(), fixture.data());
    video.frame(3);
    state.release(id);
    assert!(texts(&fixture) > 0);
    assert_eq!(RUNS.get(), runs);
    later();
}

/// A count taken anew before the assertion.
#[trial]
fn two_reads_of_one_count_agree() {
    let mut fixture = mount();
    let runs = RUNS.get();
    fixture.settle();
    assert!(RUNS.get() > runs);
    let runs = expected(&fixture);
    assert_eq!(RUNS.get(), runs);
}
