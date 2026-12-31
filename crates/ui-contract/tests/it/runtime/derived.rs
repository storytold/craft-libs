//! Derived values: built once per key, kept while the key is unchanged, and dropped by the memo rule once absent.

use craft_ui::runtime::derived::{derived, derived_kept};
use craft_ui::runtime::measure;
use craft_ui::testing::{Fixture, Frames, MemoRun, last_frame_memo_runs, last_pass_derived_builds, trial};
use egui::Id;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

/// A fixture whose pass derives a value under each id `ids` holds, keyed by `key`; `seen` collects the values.
fn deriving(ids: Rc<RefCell<Vec<u32>>>, key: Rc<Cell<u32>>, seen: Rc<RefCell<Vec<Arc<String>>>>) -> Fixture {
    Fixture::new(move |ui| {
        seen.borrow_mut().clear();
        for id in ids.borrow().iter() {
            let value = derived(ui.ctx(), Id::NULL.with(("derived", *id)), &key.get(), || format!("{id} at {}", key.get()));
            seen.borrow_mut().push(value);
        }
    })
}

/// The number of builds in the last pass.
fn builds(fixture: &Fixture) -> u32 {
    last_pass_derived_builds(fixture.ctx()).iter().map(|(_, builds)| builds).sum()
}

/// An unchanged key returns the kept value without a build; a changed key builds once, then keeps that.
#[trial]
fn a_derived_value_builds_once_per_key() {
    let (ids, key, seen) = (Rc::new(RefCell::new(vec![1])), Rc::new(Cell::new(7)), Rc::default());
    let mut fixture = deriving(Rc::clone(&ids), Rc::clone(&key), Rc::clone(&seen));
    fixture.frame(Vec::new());
    let first = Arc::clone(&seen.borrow()[0]);
    for _ in 0..3 {
        fixture.frame(Vec::new());
        assert_eq!(builds(&fixture), 0, "an unchanged key builds nothing");
        assert!(Arc::ptr_eq(&seen.borrow()[0], &first), "and returns the kept value");
    }
    key.set(8);
    fixture.frame(Vec::new());
    assert_eq!(builds(&fixture), 1, "a changed key builds once");
    assert_eq!(*seen.borrow()[0], "1 at 8");
    fixture.frame(Vec::new());
    assert_eq!(builds(&fixture), 0, "then keeps the new value");
}

/// A peek shown before the deriving call finds nothing until a pass derived the value, then the very value the call
/// kept; after the key changes it finds nothing again until the call derives the new value, and it never builds.
#[trial]
fn a_peek_reads_what_a_derived_call_kept_without_building() {
    let key = Rc::new(Cell::new(7u32));
    let peeked: Rc<RefCell<Vec<Option<Arc<String>>>>> = Rc::default();
    let kept: Rc<RefCell<Vec<Arc<String>>>> = Rc::default();
    let (shown_key, shown_peeks, shown_kept) = (Rc::clone(&key), Rc::clone(&peeked), Rc::clone(&kept));
    let mut fixture = Fixture::new(move |ui| {
        let id = Id::NULL.with("peeked");
        shown_peeks.borrow_mut().push(derived_kept::<u32, String>(ui.ctx(), id, &shown_key.get()));
        shown_kept.borrow_mut().push(derived(ui.ctx(), id, &shown_key.get(), || shown_key.get().to_string()));
    });
    let last = |peeked: &Rc<RefCell<Vec<Option<Arc<String>>>>>| peeked.borrow().last().cloned().flatten();
    fixture.frame(Vec::new());
    assert!(peeked.borrow().first().is_some_and(Option::is_none), "the first peek comes before anything was kept");
    fixture.frame(Vec::new());
    let value = last(&peeked);
    assert!(
        value.as_ref().is_some_and(|value| kept.borrow().iter().any(|kept| Arc::ptr_eq(kept, value))),
        "a later peek finds the kept value itself: {value:?}"
    );
    key.set(8);
    peeked.borrow_mut().clear();
    fixture.frame(Vec::new());
    assert!(peeked.borrow().first().is_some_and(Option::is_none), "a changed key peeks nothing before the call: {:?}", peeked.borrow());
    assert_eq!(builds(&fixture), 1, "the peek builds nothing; the call builds the new value once");
    fixture.frame(Vec::new());
    assert_eq!(last(&peeked).as_deref().map(String::as_str), Some("8"), "then the peek finds the new value");
}

/// A value no pass asks for is kept while the absent ones are at most twice the shown ones, and dropped past that.
#[trial]
fn an_absent_derived_value_is_dropped_by_the_memo_rule() {
    let (ids, key, seen) = (Rc::new(RefCell::new(vec![1, 2, 3])), Rc::new(Cell::new(0)), Rc::default());
    let mut fixture = deriving(Rc::clone(&ids), Rc::clone(&key), Rc::clone(&seen));
    fixture.frame(Vec::new()).frame(Vec::new());
    *ids.borrow_mut() = vec![1];
    fixture.frame(Vec::new()).frame(Vec::new()).frame(Vec::new());
    *ids.borrow_mut() = vec![1, 2, 3];
    fixture.frame(Vec::new());
    assert_eq!(builds(&fixture), 0, "two absent values beside one shown are kept");
    *ids.borrow_mut() = Vec::new();
    fixture.frame(Vec::new()).frame(Vec::new()).frame(Vec::new());
    *ids.borrow_mut() = vec![1];
    fixture.frame(Vec::new());
    assert_eq!(builds(&fixture), 1, "with none shown, every absent value was dropped");
}

thread_local! {
    static DROPPED: Cell<Option<bool>> = const { Cell::new(None) };
}

struct DerivesOnDrop(egui::Context);

impl Drop for DerivesOnDrop {
    fn drop(&mut self) {
        if matches!(DROPPED.try_with(Cell::get), Ok(Some(_))) {
            let _ = derived(&self.0, Id::unique("from drop"), &0u32, || 1u32);
            DROPPED.set(Some(true));
        }
    }
}

#[trial]
fn only_a_real_lookup_prunes_derived_values_and_their_drops_can_derive() {
    let mut frames = Frames::new();
    // One value shows below, which leaves room for two absent ones.
    frames.frame(Vec::new(), |ui| {
        for index in 0..3 {
            let _ = derived(ui.ctx(), Id::unique(("absent caller", index)), &0u32, || DerivesOnDrop(ui.ctx().clone()));
        }
    });
    DROPPED.set(Some(false));
    frames.idle(2, |_| {});
    let mut measured = false;
    frames.frame(Vec::new(), |ui| {
        let ctx = ui.ctx();
        let probe = || derived(ctx, Id::unique("current caller"), &0u32, || 0u32);
        if !measured {
            let _ = measure::run(ctx, probe);
            assert_eq!(DROPPED.get(), Some(false), "the measuring lookup keeps the absent values");
            measured = true;
        }
        let _ = probe();
        assert_eq!(DROPPED.get(), Some(true), "the real lookup drops one in the same frame");
    });
    DROPPED.set(None);
}

#[trial]
fn a_replaced_derived_value_can_derive_on_drop() {
    let mut frames = Frames::new();
    let id = Id::unique("changing key");
    let lookup = |ui: &mut egui::Ui, key| {
        let _ = derived(ui.ctx(), id, &key, || DerivesOnDrop(ui.ctx().clone()));
    };
    frames.frame(Vec::new(), |ui| lookup(ui, 0u32));
    DROPPED.set(Some(false));
    frames.frame(Vec::new(), |ui| lookup(ui, 1u32));
    let dropped = DROPPED.replace(None);
    assert_eq!(dropped, Some(true), "replacing the value ran its destructor");
}

/// A memoized view that replays asks for no derived value, and its values stay kept: when the pointer then runs the
/// view, it finds them.
#[trial]
fn a_replayed_view_keeps_the_values_it_derived() {
    use craft_ui::contract::MemoView;
    use craft_ui::testing::pointer;
    let at: Rc<Cell<egui::Pos2>> = Rc::default();
    let shown = Rc::clone(&at);
    let mut fixture = Fixture::new(move |ui| {
        let out = MemoView::new("deriving", 1u32, |key: &mut u32, ui: &mut egui::Ui| {
            let value = derived(ui.ctx(), Id::NULL.with("derived"), key, || key.to_string());
            ui.label(value.as_str()).rect.center()
        })
        .show(ui);
        if let Some(out) = out {
            shown.set(out);
        }
    });
    fixture.room(egui::Vec2::new(200.0, 100.0));
    fixture.settle().idle(3);
    for _ in 0..3 {
        fixture.frame(Vec::new());
        assert_eq!(builds(&fixture), 0, "an idle frame builds nothing");
    }
    fixture.frame(vec![pointer::moved(at.get())]);
    assert_eq!(last_frame_memo_runs(fixture.ctx()).iter().filter(|(_, _, run)| *run == MemoRun::Ran).count(), 1, "the pointer runs the view");
    assert_eq!(builds(&fixture), 0, "the view runs for the pointer and finds its value kept");
}
