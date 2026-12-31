//! Tests of memoized views that expect no more runs, and that the replay audit fails. Written for this rule.

thread_local! {
    /// The log of the panel's list, and how many times the panel ran.
    static AUTO_ROWS_PANEL: Cell<(Option<&'static Log>, usize)> = const { Cell::new((None, 0)) };
    static RUNS: Cell<usize> = const { Cell::new(0) };
}

fn auto_rows_panel(props: &mut AutoRowsPanel, ui: &mut Ui) {
    let (Some(log), runs) = AUTO_ROWS_PANEL.with(Cell::get) else { return };
    AUTO_ROWS_PANEL.with(|panel| panel.set((Some(log), runs + 1)));
    log.take(list(props).show(ui));
}

/// craft-ui-contract's list trial, which failed in CI's run with the audit alone.
#[trial]
fn a_list_in_a_settled_view_keeps_its_measured_rows_while_tabs_change() {
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        in_region(ui, VIEW, |ui| {
            MemoView::new("panel", AutoRowsPanel { rows: 6 }, auto_rows_panel).show(ui);
        });
    };
    frames.idle(30, &mut show);
    let (before, runs) = (kept_by_id(&frames.ctx), AUTO_ROWS_PANEL.with(Cell::get).1);
    frames.idle(2, &mut show);
    assert_eq!(AUTO_ROWS_PANEL.with(Cell::get).1, runs, "the panel replays while the tabs change");
    assert_eq!(kept_by_id(&frames.ctx), before);
}

fn whole_canvas(_: &mut WholeCanvas, ui: &mut Ui) {
    RUNS.set(RUNS.get() + 1);
    canvas(ui);
}

fn mount() -> Fixture {
    Fixture::new(|ui| {
        craft_ui::contract::MemoView::new("canvas", WholeCanvas, whole_canvas).show(ui);
    })
}

/// The view is shown by a function of the file.
#[trial]
fn a_canvas_replays() {
    let mut fixture = mount();
    fixture.settle();
    let runs = RUNS.get();
    fixture.frame(Vec::new());
    assert_eq!(runs, RUNS.get());
}

/// The view is a closure, and its counter a static.
#[test]
fn a_status_bar_replays() {
    static SHOWN: AtomicUsize = AtomicUsize::new(0);
    let mut fixture = Fixture::new(|ui| {
        MemoView::new("status", Status {}, |_: &mut Status, ui: &mut Ui| {
            SHOWN.fetch_add(1, Ordering::Relaxed);
            ui.label("Ready");
        })
        .show(ui);
    });
    fixture.settle();
    let shown = SHOWN.load(Ordering::Relaxed);
    fixture.frame(Vec::new());
    assert_eq!(SHOWN.load(Ordering::Relaxed), shown);
}
