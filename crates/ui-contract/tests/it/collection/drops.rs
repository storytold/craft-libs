//! Drop kinds: a list takes a drag that started elsewhere, of its declared payload type, onto a row or into a gap.

use super::kit::{Dismissed, List, ROW_H, Row, Words};
use craft_behavior::{DisplayOrder, ItemSource, SizeHint};
use craft_ui::contract::{
    CollectionEvent, CollectionResponse, ContainerProps, DropAt, DropKind, DropMark, DropPlace, ListDrag, PendingDrop, Props as _, Scroll,
    SelectMode, Show as _, ShowCollection as _, ShowContainer as _,
};
use craft_ui::runtime::drag;
use craft_ui::testing::layout::{Block, in_region};
use craft_ui::testing::pointer::{moved, press, release};
use craft_ui::testing::{Frames, trial};
use craft_ui_test_kit::body::Slab;
use egui::{Pos2, Rect, Ui, Vec2};
use std::cell::{Cell, RefCell};

const SIZE: Vec2 = Vec2::new(150.0, 100.0);

/// A payload of another type than the rows' own drag: what the source list's row drag also carries.
#[derive(Clone, Debug, PartialEq)]
struct Photo(usize);

#[derive(Default)]
struct Run {
    events: RefCell<Vec<CollectionEvent<usize, Dismissed>>>,
    rows: RefCell<Vec<(usize, Rect)>>,
    pending: RefCell<Option<PendingDrop<usize>>>,
}

impl Run {
    fn row(&self, key: usize) -> Rect {
        self.rows.borrow().iter().find(|(held, _)| *held == key).map(|(_, rect)| *rect).expect("the row was shown")
    }

    fn take(&self, out: CollectionResponse<usize, Dismissed>) {
        self.events.borrow_mut().extend(out.events);
        *self.pending.borrow_mut() = out.pending_drop;
    }

    /// Every drop reported: the place and the payload's `P`.
    fn drops<P: Clone + 'static>(&self) -> Vec<(DropAt<usize>, Option<P>)> {
        self.events
            .borrow()
            .iter()
            .filter_map(|event| match event {
                CollectionEvent::Dropped { at, payload, .. } => Some((at.clone(), payload.get::<P>().cloned())),
                _ => None,
            })
            .collect()
    }
}

fn show(ui: &mut Ui, list: List<'_>, salt: &str, at: Pos2, words: &Words, run: &Run) {
    in_region(ui, Rect::from_min_size(at, SIZE), |ui| {
        let out = list.id_salt(salt).show_items(ui, words, &mut |key, cx| {
            let mut rows = run.rows.borrow_mut();
            rows.retain(|(held, _)| held != key);
            rows.push((*key, cx.rect));
            Row::new()
        });
        run.take(out);
    });
}

/// Presses at `from`, drags to `to` in steps and holds there.
fn drag_to(frames: &mut Frames, from: Pos2, to: Pos2, show: &mut impl FnMut(&mut Ui)) {
    frames.frame(vec![moved(from)], &mut *show);
    frames.frame(vec![press(from)], &mut *show);
    for step in 1..=4 {
        frames.frame(vec![moved(from + (to - from) * (step as f32 / 4.0))], &mut *show);
    }
    frames.idle(1, &mut *show);
}

fn hold_at(frames: &mut Frames, at: Pos2, show: &mut impl FnMut(&mut Ui)) {
    frames.frame(vec![moved(at)], &mut *show);
    frames.idle(1, &mut *show);
}

fn release_at(frames: &mut Frames, at: Pos2, show: &mut impl FnMut(&mut Ui)) {
    frames.frame(vec![release(at)], &mut *show);
    frames.idle(2, &mut *show);
}

/// A row drag that also carries a `Photo` drops onto a row of another list whose kind takes photos there: the row
/// shows the `Into` mark and is the pending drop, a row the kind refuses shows nothing, and the release reports the
/// row and the photo.
#[trial]
fn a_payload_of_another_type_drops_onto_a_row_the_kind_takes() {
    let words = Words::flat(&["a", "b", "c", "d"]);
    let (source, target) = (Run::default(), Run::default());
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        let from = List::new(SelectMode::Single).drag_payload(|drag: &ListDrag<usize>| Some(Photo(drag.grabbed)));
        show(ui, from, "source", Pos2::new(10.0, 10.0), &words, &source);
        let onto = DropKind::new(DropPlace::Onto, |_: &Photo, at: &DropAt<usize>| *at != DropAt::Onto(1));
        show(ui, List::new(SelectMode::Single).takes_drop(onto), "target", Pos2::new(200.0, 10.0), &words, &target);
    };
    frames.idle(3, &mut show);
    let row = target.row(2);
    drag_to(&mut frames, source.row(0).center(), row.center(), &mut show);
    assert!(matches!(drag::mark(&frames.ctx), Some(DropMark::Into(rect)) if rect.contains(row.center())), "the row under the pointer is outlined");
    assert_eq!(*target.pending.borrow(), Some(PendingDrop::Drop(DropAt::Onto(2))));
    hold_at(&mut frames, target.row(1).center(), &mut show);
    assert!(drag::mark(&frames.ctx).is_none(), "a row the kind refuses shows no mark");
    assert_eq!(*target.pending.borrow(), None);
    hold_at(&mut frames, row.center(), &mut show);
    release_at(&mut frames, row.center(), &mut show);
    assert_eq!(target.drops::<Photo>(), vec![(DropAt::Onto(2), Some(Photo(0)))]);
    assert!(source.drops::<Photo>().is_empty(), "the source takes no drop of its own drag");
}

/// Rows dragged from one list drop into a gap of a list whose kind takes them between rows; a list without a kind
/// takes nothing.
#[trial]
fn rows_from_another_list_drop_into_a_gap_only_where_a_kind_takes_them() {
    let words = Words::flat(&["a", "b", "c", "d"]);
    let (source, target, other) = (Run::default(), Run::default(), Run::default());
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        show(ui, List::new(SelectMode::Single).reorder(), "source", Pos2::new(10.0, 10.0), &words, &source);
        let between = DropKind::new(DropPlace::Between, |_: &ListDrag<usize>, _: &DropAt<usize>| true);
        show(ui, List::new(SelectMode::Single).takes_drop(between), "target", Pos2::new(200.0, 10.0), &words, &target);
        show(ui, List::new(SelectMode::Single), "other", Pos2::new(390.0, 10.0), &words, &other);
    };
    frames.idle(3, &mut show);
    let elsewhere = other.row(2).center();
    drag_to(&mut frames, source.row(0).center(), elsewhere, &mut show);
    assert!(drag::mark(&frames.ctx).is_none(), "a list without a kind shows no mark");
    release_at(&mut frames, elsewhere, &mut show);
    assert!(other.events.borrow().iter().all(|event| !matches!(event, CollectionEvent::Dropped { .. })));

    let gap = target.row(2).min + Vec2::new(10.0, 2.0);
    drag_to(&mut frames, source.row(0).center(), gap, &mut show);
    assert!(matches!(drag::mark(&frames.ctx), Some(DropMark::Line { .. })), "a gap shows the line mark");
    release_at(&mut frames, gap, &mut show);
    let keys: Vec<(DropAt<usize>, Option<Vec<usize>>)> =
        target.drops::<ListDrag<usize>>().into_iter().map(|(at, drag)| (at, drag.map(|drag| drag.keys))).collect();
    assert_eq!(keys, vec![(DropAt::gap(Some(2), 2), Some(vec![0]))]);
}

/// A list's copy keys decide which held key makes its own row drag a copy, and the pointer over it shows the copy
/// while they are held: the platform's keys copy with Ctrl off macOS and Option on it, Alt copies with Alt; the other
/// key moves.
#[trial]
fn a_lists_copy_keys_pick_the_key_that_copies_its_rows() {
    use craft_behavior::{CopyKeys, Cursor, CursorIcon};
    use egui::Modifiers;
    let ctrl = Modifiers::CTRL | Modifiers::COMMAND;
    let platform = if cfg!(target_os = "macos") { (Modifiers::ALT, ctrl) } else { (ctrl, Modifiers::ALT) };
    for (keys, copies, moves) in [(CopyKeys::Platform, platform.0, platform.1), (CopyKeys::Alt, Modifiers::ALT, ctrl)] {
        for (held, copy) in [(copies, true), (moves, false)] {
            let words = Words::flat(&["a", "b", "c", "d"]);
            let run = Run::default();
            let mut frames = Frames::new();
            let mut show = |ui: &mut Ui| show(ui, List::new(SelectMode::Multi).reorder_copying(keys), "list", Pos2::new(10.0, 10.0), &words, &run);
            frames.idle(3, &mut show);
            let gap = run.row(2).min + Vec2::new(10.0, 2.0);
            frames.hold(held);
            drag_to(&mut frames, run.row(0).center(), gap, &mut show);
            let pointer = craft_ui::runtime::cursor::current(&frames.ctx);
            assert_eq!(pointer == Some(Cursor::System(CursorIcon::Copy)), copy, "{keys:?} with {held:?}: the pointer {pointer:?}");
            release_at(&mut frames, gap, &mut show);
            let moved: Vec<bool> = run
                .events
                .borrow()
                .iter()
                .filter_map(|event| match event {
                    CollectionEvent::Reorder(edit) => edit.value().map(|mv| mv.copy),
                    _ => None,
                })
                .collect();
            assert_eq!(moved, vec![copy], "{keys:?} with {held:?}");
        }
    }
}

/// Rows dropped in the empty room below the last row land after it, as at the last row's lower half.
#[trial]
fn a_drop_below_the_last_row_lands_at_the_end() {
    let words = Words::flat(&["a", "b"]);
    let (source, target) = (Run::default(), Run::default());
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        show(ui, List::new(SelectMode::Single).reorder(), "source", Pos2::new(10.0, 10.0), &words, &source);
        let between = DropKind::new(DropPlace::Between, |_: &ListDrag<usize>, _: &DropAt<usize>| true);
        show(ui, List::new(SelectMode::Single).takes_drop(between), "target", Pos2::new(200.0, 10.0), &words, &target);
    };
    frames.idle(3, &mut show);
    let room = Pos2::new(target.row(1).center().x, target.row(1).max.y + 20.0);
    drag_to(&mut frames, source.row(0).center(), room, &mut show);
    release_at(&mut frames, room, &mut show);
    let places: Vec<DropAt<usize>> = target.drops::<ListDrag<usize>>().into_iter().map(|(at, _)| at).collect();
    assert_eq!(places, vec![DropAt::gap(Some(1), 2)]);
}

#[trial]
fn native_file_drop_keeps_the_gap_last_shown_during_edge_scroll() {
    use craft_ui::contract::OsFiles;
    let words = Words::flat(&["page"; 40]);
    let origin = Pos2::new(10.0, 10.0);
    let edge = origin + Vec2::new(SIZE.x / 2.0, SIZE.y - 5.0);
    for ticks in 3..24 {
        let target = Run::default();
        let mut frames = Frames::new();
        let mut draw = |ui: &mut Ui| {
            let between = DropKind::new(DropPlace::Between, |_: &OsFiles, _: &DropAt<usize>| true);
            show(ui, List::new(SelectMode::Single).takes_drop(between), "native-drop", origin, &words, &target);
        };
        frames.idle(3, &mut draw);
        frames.hover_files(&["page.pdf"]);
        frames.frame(vec![moved(edge)], &mut draw);
        frames.idle(ticks, &mut draw);
        let preview = match &*target.pending.borrow() {
            Some(PendingDrop::Drop(at)) => at.clone(),
            other => panic!("the hovering file has a pending gap at tick {ticks}: {other:?}"),
        };
        assert!(drag::mark(&frames.ctx).is_some(), "the pending gap has a visible marker");
        assert!(target.drops::<OsFiles>().is_empty(), "hover does not deliver a drop");
        frames.drop_files(&["page.pdf"]);
        frames.frame(vec![], &mut draw);
        frames.idle(2, &mut draw);
        let landed = target.drops::<OsFiles>();
        assert_eq!(landed.len(), 1, "one drop at tick {ticks}");
        assert_eq!(landed[0].0, preview, "same pointer delivers the gap seen before release at tick {ticks}");
    }
}

/// Rows dragged from another list and released while the target scrolls at its edge land at the gap the marker last
/// showed, not at the one the rows scrolled to since.
#[trial]
fn rows_from_another_list_keep_the_gap_last_shown_during_edge_scroll() {
    let words = Words::flat(&["page"; 40]);
    let source_words = Words::flat(&["a", "b"]);
    let origin = Pos2::new(200.0, 10.0);
    let edge = origin + Vec2::new(SIZE.x / 2.0, SIZE.y - 5.0);
    for ticks in 3..24 {
        let (source, target) = (Run::default(), Run::default());
        let mut frames = Frames::new();
        let mut draw = |ui: &mut Ui| {
            show(ui, List::new(SelectMode::Single).reorder(), "source", Pos2::new(10.0, 10.0), &source_words, &source);
            let between = DropKind::new(DropPlace::Between, |_: &ListDrag<usize>, _: &DropAt<usize>| true);
            show(ui, List::new(SelectMode::Single).takes_drop(between), "target", origin, &words, &target);
        };
        frames.idle(3, &mut draw);
        drag_to(&mut frames, source.row(0).center(), edge, &mut draw);
        frames.idle(ticks, &mut draw);
        let preview = match &*target.pending.borrow() {
            Some(PendingDrop::Drop(at)) => at.clone(),
            other => panic!("the hovering rows have a pending gap at tick {ticks}: {other:?}"),
        };
        assert!(target.drops::<ListDrag<usize>>().is_empty(), "hover does not deliver a drop");
        release_at(&mut frames, edge, &mut draw);
        let landed = target.drops::<ListDrag<usize>>();
        assert_eq!(landed.len(), 1, "one drop at tick {ticks}");
        assert_eq!(landed[0].0, preview, "the gap seen before release is the one delivered at tick {ticks}");
    }
}

/// Rows of which the first has no height.
struct HiddenFirst;

impl DisplayOrder<usize> for HiddenFirst {
    fn len(&self) -> usize {
        40
    }

    fn key(&self, at: usize) -> usize {
        at
    }

    fn index_of(&self, key: &usize) -> Option<usize> {
        (*key < self.len()).then_some(*key)
    }
}

impl ItemSource<usize> for HiddenFirst {
    fn size_hint(&self, at: usize) -> SizeHint {
        SizeHint::Height(if at == 0 { 0.0 } else { ROW_H })
    }
}

/// A list whose first row is hidden takes the edge step of a drop held at its end and of the release there: the scroll
/// body around it stays, and the rows land at the gap last shown.
#[trial]
fn a_drop_at_the_edge_of_a_list_with_a_hidden_first_row_leaves_the_body_around_it() {
    let source_words = Words::flat(&["a", "b"]);
    // Four shown rows fill the body's view, so the pointer is in the edge band of the list and of the body.
    let (origin, view) = (Pos2::new(200.0, 10.0), Vec2::new(SIZE.x, 4.0 * ROW_H));
    let edge = origin + Vec2::new(SIZE.x / 2.0, view.y - 5.0);
    let (source, target, body_top) = (Run::default(), Run::default(), Cell::new(0.0f32));
    let mut frames = Frames::new();
    let mut draw = |ui: &mut Ui| {
        show(ui, List::new(SelectMode::Single).reorder(), "source", Pos2::new(10.0, 10.0), &source_words, &source);
        in_region(ui, Rect::from_min_size(origin, view), |ui| {
            Slab::new(ContainerProps::new().scroll(Scroll::vertical())).id_salt("body").show(ui, |ui, _| {
                body_top.set(ui.next_widget_position().y);
                let between = DropKind::new(DropPlace::Between, |_: &ListDrag<usize>, _: &DropAt<usize>| true);
                let list = List::new(SelectMode::Single).sized().rows(1, Some(5)).takes_drop(between).id_salt("target");
                target.take(list.show_items(ui, &HiddenFirst, &mut |_, _| Row::new()));
                for _ in 0..20 {
                    Block::new(Vec2::new(SIZE.x, ROW_H)).show(ui);
                }
            });
        });
    };
    frames.idle(3, &mut draw);
    let rest = body_top.get();
    drag_to(&mut frames, source.row(0).center(), edge, &mut draw);
    let gap = |run: &Run| match &*run.pending.borrow() {
        Some(PendingDrop::Drop(DropAt::Gap { insert, .. })) => *insert,
        other => panic!("the held rows have a pending gap: {other:?}"),
    };
    let first = gap(&target);
    frames.idle(60, &mut draw);
    let preview = target.pending.borrow().clone();
    assert_ne!(gap(&target), first, "a drop held at the end scrolls the list");
    assert!((body_top.get() - rest).abs() < 0.5, "the body stays while the list scrolls: {rest} -> {}", body_top.get());
    release_at(&mut frames, edge, &mut draw);
    assert!((body_top.get() - rest).abs() < 0.5, "the body stays at the release: {rest} -> {}", body_top.get());
    let landed = target.drops::<ListDrag<usize>>();
    assert_eq!(landed.len(), 1, "the release delivers one drop");
    assert_eq!(Some(PendingDrop::Drop(landed[0].0.clone())), preview, "the rows land at the gap last shown");
}
