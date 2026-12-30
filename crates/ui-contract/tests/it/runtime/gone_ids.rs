//! What the runtime keeps by component id, in an app that shows its panel under a new id for each document: it stays level
//! while documents open and close, and a tab switched away keeps what it had.

use super::popup_registry::Holder;
use crate::collection::kit::{List, Row, Words};
use craft_ui::contract::{
    Collapse, Common, ContainerProps, ContentAlign, Lazy, MemoProps, MemoView, Mount, Overlay, Props as _, Scroll, ScrollAnchor, SelectMode,
    Show as _, ShowCollection as _, ShowContainer as _, Trigger, reset_scroll,
};
use craft_ui::runtime::{RecordShift, Shift, measure};
use craft_ui::testing::memory::{KeptById, kept_by_id};
use craft_ui::testing::{Fixture, Frames, MemoRun, last_frame_memo_runs, pointer, trial};
use craft_ui_test_kit::body::Slab;
use egui::Ui;
use std::cell::Cell;
use std::rc::Rc;

/// What the app shows in a frame.
#[derive(Clone, Copy)]
enum Shown {
    /// No document is open.
    Nothing,
    /// The scrolling panel of a document.
    Panel(usize),
    /// The scrolling panel of a document, with memoized views outside it that show for every document.
    PanelBesideViews(usize),
    /// A container that does not scroll, under the document's id.
    Plain(usize),
    /// Two lists of rows under the document's id, the second one anchored to its end.
    List(usize),
    /// Many controls outside every scroll area, all under ids of the batch.
    Batch(usize),
}

const BATCH: usize = 100;
const BATCHES: usize = 25;
const PANEL_CHILDREN: usize = 4;
const VIEWS: usize = 40;

/// A section of the panel that shows one control.
#[derive(MemoProps)]
struct Section {
    index: usize,
}

fn holder(salt: impl std::hash::Hash + std::fmt::Debug, ui: &mut Ui) {
    let _ = Holder { common: Common::new() }.id_salt(salt).show(ui);
}

fn section(props: &mut Section, ui: &mut Ui) {
    holder(props.index, ui);
}

fn views(count: usize, ui: &mut Ui) {
    for index in 0..count {
        let _ = MemoView::new(index, Section { index }, section).show(ui);
    }
}

/// The scrolling panel of `document`, with `PANEL_CHILDREN` children.
fn panel(document: usize, ui: &mut Ui) {
    Slab::new(ContainerProps::new().scroll(Scroll::vertical())).id_salt(("panel", document)).show(ui, |ui, _| {
        views(PANEL_CHILDREN - 1, ui);
        Lazy::new("row", 10.0).show(ui, |ui| holder("row", ui));
    });
}

fn app(shown: &Rc<Cell<Shown>>) -> Fixture {
    let shown = Rc::clone(shown);
    let mut fixture = Fixture::new(move |ui| match shown.get() {
        Shown::Nothing => {}
        Shown::Panel(document) => panel(document, ui),
        Shown::PanelBesideViews(document) => {
            panel(document, ui);
            views(VIEWS, ui);
        }
        Shown::Plain(document) => {
            Slab::new(ContainerProps::new()).id_salt(("plain", document)).show(ui, |ui, _| holder("control", ui));
        }
        Shown::List(document) => {
            let rows = Words::flat(&["one", "two", "three"]);
            let _ = List::new(SelectMode::Single).id_salt(("list", document)).show_items(ui, &rows, &mut |_, _| Row::new());
            let log = List::new(SelectMode::Single).placed(ScrollAnchor::End, ContentAlign::Start, false);
            let _ = log.id_salt(("log", document)).show_items(ui, &rows, &mut |_, _| Row::new());
        }
        Shown::Batch(batch) => (0..BATCH).for_each(|index| holder((batch, index), ui)),
    });
    fixture.room(egui::vec2(200.0, 400.0));
    fixture
}

/// Opens and closes the documents `rounds`, and gives the most of each count after a close.
fn most_kept(fixture: &mut Fixture, shown: &Cell<Shown>, open: fn(usize) -> Shown, rounds: std::ops::Range<usize>) -> KeptById {
    let mut most = KeptById::default();
    for document in rounds {
        shown.set(open(document));
        fixture.idle(2);
        shown.set(Shown::Nothing);
        fixture.idle(2);
        let kept = kept_by_id(fixture.ctx());
        most.children = most.children.max(kept.children);
        most.scroll_areas = most.scroll_areas.max(kept.scroll_areas);
        most.ended = most.ended.max(kept.ended);
        most.popup_owners = most.popup_owners.max(kept.popup_owners);
        most.slots = most.slots.max(kept.slots);
    }
    most
}

/// Shows each batch of controls for one frame, then waits until the shown life of every one has ended.
fn end_batches(fixture: &mut Fixture, shown: &Cell<Shown>) {
    for batch in 0..BATCHES {
        shown.set(Shown::Batch(batch));
        fixture.idle(1);
    }
    shown.set(Shown::Nothing);
    fixture.idle(40);
}

/// After 500 documents the runtime keeps no more than it did after 250.
#[trial]
fn closed_documents_leave_a_level_number_of_entries() {
    let shown = Rc::new(Cell::new(Shown::Nothing));
    let mut fixture = app(&shown);
    let early = most_kept(&mut fixture, &shown, Shown::Panel, 0..250);
    let late = most_kept(&mut fixture, &shown, Shown::Panel, 250..500);
    assert!(early.children > 0 && early.scroll_areas > 0 && early.popup_owners > 0, "the documents leave entries for a while: {early:?}");
    assert!(late.children <= early.children, "the children of closed panels go: {late:?} after {early:?}");
    assert!(late.scroll_areas <= early.scroll_areas, "their scroll areas go: {late:?} after {early:?}");
    assert!(late.popup_owners <= early.popup_owners, "the popup records of their controls go: {late:?} after {early:?}");
}

#[trial]
fn closed_documents_leave_a_level_number_of_layer_opener_records() {
    let mut frames = Frames::new();
    frames.root(craft_ui::runtime::env::RootEnv::default().motion(craft_behavior::MotionMode::Off));
    for document in 0..60 {
        let at = Cell::new(egui::Pos2::ZERO);
        let open = Cell::new(false);
        let mut show = |ui: &mut Ui| {
            let anchor = Holder { common: Common::new() }.id_salt(("opener", document)).show(ui);
            at.set(anchor.rect.center());
            let overlay = Overlay::popover().opened_by(&anchor, Trigger::Context);
            let layer = Slab::new(ContainerProps::new().mount(Mount::Layer(overlay))).id_salt(("layer", document));
            open.set(layer.show(ui, |_, _| ()).inner.is_some());
        };
        frames.idle(2, &mut show);
        let at = at.get();
        frames.frame(vec![pointer::moved(at), pointer::secondary(at, true)], &mut show);
        frames.frame(vec![pointer::secondary(at, false)], &mut show);
        assert!(open.get(), "the document's layer opened");
        assert_eq!(kept_by_id(&frames.ctx).popup_owners, 2, "the holder and layer each have a record");
        frames.advance(1.0);
        frames.idle(4, |_| {});
        assert_eq!(kept_by_id(&frames.ctx).popup_owners, 0, "the document's records expired");
    }
}

/// The records of ended controls are dropped once there are many more of them than of shown controls.
#[trial]
fn the_records_of_ended_controls_are_bounded() {
    let shown = Rc::new(Cell::new(Shown::Nothing));
    let mut fixture = app(&shown);
    end_batches(&mut fixture, &shown);
    let kept = kept_by_id(fixture.ctx());
    assert_eq!(kept.popup_owners, 0, "every control ended, and its popup record went: {kept:?}");
    assert!(kept.ended > 0, "the controls that ended last have a record: {kept:?}");
    assert!(kept.ended < BATCH * BATCHES / 2, "the first of the {BATCHES} batches of {BATCH} have none: {kept:?}");
}

/// A container that never changed its window mode, scrolled or toggled leaves no memory slot when it goes.
#[trial]
fn a_container_leaves_no_slot_of_defaults() {
    let shown = Rc::new(Cell::new(Shown::Nothing));
    let mut fixture = app(&shown);
    let early = most_kept(&mut fixture, &shown, Shown::Plain, 0..60);
    let late = most_kept(&mut fixture, &shown, Shown::Plain, 60..240);
    assert!(late.slots <= early.slots, "the slots of closed containers go: {late:?} after {early:?}");
}

/// A list that was only shown, with nothing selected, renamed or dragged and no column moved, leaves one memory slot when
/// it goes: its scroll position.
#[trial]
fn a_list_leaves_no_slot_of_defaults() {
    let shown = Rc::new(Cell::new(Shown::Nothing));
    let mut fixture = app(&shown);
    let early = most_kept(&mut fixture, &shown, Shown::List, 0..60);
    let late = most_kept(&mut fixture, &shown, Shown::List, 60..240);
    assert!(late.slots <= early.slots + 2 * 180, "each closed list leaves its scroll position alone: {late:?} after {early:?}");
}

/// A tab switched away keeps its children while others show, and loses them all once many have been left after it, also
/// its memoized views while many others show beside the tabs.
#[trial]
fn a_tab_switched_away_keeps_its_children_through_many_others() {
    let shown = Rc::new(Cell::new(Shown::Nothing));
    let mut fixture = app(&shown);
    let mut after = |tabs: std::ops::Range<usize>| {
        for tab in tabs {
            shown.set(Shown::PanelBesideViews(tab));
            fixture.idle(2);
        }
        kept_by_id(fixture.ctx())
    };
    let few = after(0..20);
    assert_eq!(few.scroll_areas, 20, "every tab left so far keeps its area");
    assert_eq!(few.children, 20 * PANEL_CHILDREN + VIEWS, "and its children");
    let many = after(20..120);
    assert!((20..60).contains(&many.scroll_areas), "the first tabs left have lost their areas: {many:?} of 120 tabs");
    assert_eq!(many.children, many.scroll_areas * PANEL_CHILDREN + VIEWS, "and all of their children");
}

/// Switching between two tabs drops no other tab: the limit is on the tabs that are kept, not on how often they change.
#[trial]
fn two_tabs_shown_in_turn_drop_no_other_tab() {
    let shown = Rc::new(Cell::new(Shown::Nothing));
    let mut fixture = app(&shown);
    for tab in std::iter::once(0).chain((0..80).map(|turn| 1 + turn % 2)) {
        shown.set(Shown::Panel(tab));
        fixture.idle(2);
    }
    assert_eq!(kept_by_id(fixture.ctx()).scroll_areas, 3, "the three tabs are among the last ones that left");
}

#[trial]
fn scroll_areas_hidden_together_count_as_one_place() {
    use craft_ui::testing::layout::in_region;
    let mut frames = Frames::new();
    for tab in 0..31 {
        frames.idle(2, |ui| {
            let size = egui::vec2(200.0, 200.0);
            in_region(ui, egui::Rect::from_min_size(egui::pos2(10.0, 10.0), size), |ui| panel(2 * tab, ui));
            in_region(ui, egui::Rect::from_min_size(egui::pos2(220.0, 10.0), size), |ui| panel(2 * tab + 1, ui));
        });
    }
    frames.idle(3, |ui| {
        MemoView::new("probe", 0u32, |_, _| ()).show(ui);
    });
    assert_eq!(kept_by_id(&frames.ctx).scroll_areas, 62, "both areas of every tab are kept");
}

/// What a view returns that asks the runtime for something when it is dropped.
#[derive(Clone)]
struct ResetsScroll(egui::Context);

impl PartialEq for ResetsScroll {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl Shift for ResetsScroll {
    fn shifted(&self, _: &RecordShift) -> Self {
        self.clone()
    }

    fn snapped(&self, _: &Self, _: f32) -> Self {
        self.clone()
    }
}

impl Drop for ResetsScroll {
    fn drop(&mut self) {
        // Not while the trial's thread takes down its state.
        if matches!(RESET_ON_DROP.try_with(Cell::get), Ok(Some(_))) {
            reset_scroll(&self.0, egui::Id::unique("a scroll owner"));
            RESET_ON_DROP.set(Some(true));
        }
    }
}

thread_local! {
    static RESET_ON_DROP: Cell<Option<bool>> = const { Cell::new(None) };
}

/// The kept output of a view in a tab left long ago is dropped outside the store, so its destructor can use the
/// runtime.
#[trial]
fn a_dropped_output_can_reach_the_runtime() {
    let shown = Rc::new(Cell::new(0_usize));
    let tab = Rc::clone(&shown);
    let mut fixture = Fixture::new(move |ui| {
        Slab::new(ContainerProps::new().scroll(Scroll::vertical())).id_salt(("tab", tab.get())).show(ui, |ui, _| {
            let _ = MemoView::new("view", Section { index: 0 }, |_: &mut Section, ui: &mut Ui| ResetsScroll(ui.ctx().clone())).show(ui);
        });
    });
    RESET_ON_DROP.set(Some(false));
    for tab in 0..80 {
        shown.set(tab);
        fixture.idle(2);
    }
    assert_eq!(RESET_ON_DROP.replace(None), Some(true), "the destructor ran while the app showed");
    let kept = kept_by_id(fixture.ctx());
    assert!((20..60).contains(&kept.scroll_areas), "the outputs of the first tabs left are dropped: {kept:?}");
}

#[trial]
fn a_replaced_output_can_reset_scroll_on_drop() {
    let mut frames = Frames::new();
    let show = |ui: &mut Ui, key| {
        MemoView::new("changing view", key, |key: &mut bool, ui| key.then(|| ResetsScroll(ui.ctx().clone()))).show(ui);
    };
    frames.idle(3, |ui| show(ui, true));
    assert!(last_frame_memo_runs(&frames.ctx).iter().any(|(_, _, run)| *run == MemoRun::Replayed), "the old output is kept");
    RESET_ON_DROP.set(Some(false));
    frames.frame(Vec::new(), |ui| show(ui, false));
    assert_eq!(RESET_ON_DROP.replace(None), Some(true), "the replaced output reset scroll");
}

#[trial]
fn a_measuring_run_leaves_pruning_to_the_real_run() {
    let mut frames = Frames::new();
    frames.frame(Vec::new(), |ui| {
        let _ = MemoView::new("absent", 0u32, |_, ui| ResetsScroll(ui.ctx().clone())).show(ui);
    });
    frames.idle(2, |_| {});

    let probe = |ui: &mut Ui| {
        let _ = MemoView::new("probe", 0u32, |_, _| 0u32).show(ui);
    };
    let mut measured = false;
    RESET_ON_DROP.set(Some(false));
    frames.frame(Vec::new(), |ui| {
        let ctx = ui.ctx().clone();
        if !measured {
            measure::run(&ctx, || probe(ui));
            assert_eq!(kept_by_id(&ctx).children, 2, "measuring keeps the absent view beside the probe");
            measured = true;
        }
        probe(ui);
        assert_eq!(kept_by_id(&ctx).children, 1, "the real run drops the absent view in the same frame");
    });
    RESET_ON_DROP.set(None);
}

/// A container that did not collapse is open, and stays open when it starts to collapse while it shows, whatever that
/// gives as the first state. One that shows for the first time takes the first state.
#[trial]
fn a_shown_container_stays_open_when_it_starts_to_collapse() {
    let collapses = Rc::new(Cell::new(false));
    let bodies = Rc::new(Cell::new((false, false)));
    let (collapse, ran) = (Rc::clone(&collapses), Rc::clone(&bodies));
    let mut fixture = Fixture::new(move |ui| {
        let closed = Collapse::new().initially_open(false).animated(false);
        let (mut first, mut second) = (false, false);
        let props = if collapse.get() { ContainerProps::new().collapse(closed) } else { ContainerProps::new() };
        Slab::new(props).id_salt("first").show(ui, |_, _| first = true);
        if collapse.get() {
            Slab::new(ContainerProps::new().collapse(closed)).id_salt("second").show(ui, |_, _| second = true);
        }
        ran.set((first, second));
    });
    fixture.idle(2);
    collapses.set(true);
    fixture.idle(3);
    assert_eq!(bodies.get(), (true, false), "the container that showed stays open, the new one starts closed");
}

#[trial]
fn a_closed_container_stays_closed_after_it_is_hidden() {
    let mut frames = Frames::new();
    frames.root(craft_ui::runtime::env::RootEnv::default().motion(craft_behavior::MotionMode::Off));
    let open = Cell::new(false);
    let show = |ui: &mut Ui, close| {
        let props = ContainerProps::new().mount(Mount::Layer(Overlay::popover()));
        let layer = Slab::new(props).id_salt("closable").show(ui, |_, cx| {
            if close {
                cx.request_close();
            }
        });
        open.set(layer.inner.is_some());
    };
    frames.idle(2, |ui| show(ui, false));
    assert!(open.get(), "the container starts open");
    frames.frame(Vec::new(), |ui| show(ui, true));
    frames.advance(1.0);
    frames.idle(4, |_| {});
    frames.idle(2, |ui| show(ui, false));
    assert!(!open.get(), "the container remembers being closed");
}

/// A view kept while its tab was away runs again when its controls ended meanwhile, also once the records of those ends
/// were dropped for the many that ended after them.
#[trial]
fn a_view_whose_controls_ended_long_ago_runs_again() {
    let shown = Rc::new(Cell::new(Shown::Panel(0)));
    let mut fixture = app(&shown);
    fixture.settle();
    fixture.idle(2);
    let runs = |fixture: &Fixture| -> Vec<MemoRun> { last_frame_memo_runs(fixture.ctx()).into_iter().map(|(_, _, run)| run).collect() };
    assert!(runs(&fixture).iter().all(|run| *run == MemoRun::Replayed), "the settled views replay");
    end_batches(&mut fixture, &shown);
    shown.set(Shown::Panel(0));
    fixture.frame(Vec::new());
    let runs = runs(&fixture);
    assert!(!runs.is_empty() && runs.iter().all(|run| *run == MemoRun::Ran), "the views run, as their controls' memory is gone: {runs:?}");
}
