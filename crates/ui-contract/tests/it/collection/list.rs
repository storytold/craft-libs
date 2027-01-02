//! The list trials: wheel chaining, keys and selection, and large sources.

use super::kit::{Count, Dismissed, List, ROW_H, Row, Words};
use craft_behavior::{DisplayOrder, ItemSource, Selection, SelectionChange, SizeHint};
use craft_keymap::{Chord, Mods};
use craft_ui::contract::{Bind, CollectionEvent, CollectionResponse, Props as _, SelectMode, Show as _, ShowCollection as _};
use craft_ui::runtime::env::{Direction, with_env};
use craft_ui::runtime::focus::{FocusTarget, request};
use craft_ui::runtime::keys;
use craft_ui::testing::layout::in_region;
use craft_ui::testing::{Frames, input, pointer, trial};
use egui::{Event, Id, Key, Modifiers, Pos2, Rect, Sense, Ui, Vec2};
use std::cell::{Cell, RefCell};

const VIEW: Vec2 = Vec2::new(300.0, 200.0);
const ORIGIN: Pos2 = Pos2::new(10.0, 10.0);
const ROWS: usize = 40;
const SAME: f32 = 0.5;
const WHEEL: f32 = 60.0;

type Out = CollectionResponse<usize, Dismissed>;

/// What a frame of a list reported.
struct Seen {
    id: Cell<Option<Id>>,
    rect: Cell<Rect>,
    visible: Cell<(usize, usize)>,
    events: RefCell<Vec<CollectionEvent<usize, Dismissed>>>,
}

impl Default for Seen {
    fn default() -> Self {
        Seen { id: Cell::new(None), rect: Cell::new(Rect::NOTHING), visible: Cell::new((0, 0)), events: RefCell::new(Vec::new()) }
    }
}

impl Seen {
    fn range(&self) -> std::ops::Range<usize> {
        self.visible.get().0..self.visible.get().1
    }

    fn take(&self, out: Out) {
        self.id.set(Some(out.response.id));
        self.rect.set(out.response.rect);
        self.visible.set((out.visible.start, out.visible.end));
        self.events.borrow_mut().extend(out.events);
    }

    fn id(&self) -> Id {
        self.id.get().expect("the list ran")
    }

    fn leads(&self) -> Vec<usize> {
        self.events.borrow().iter().filter_map(|event| if let CollectionEvent::LeadMoved { key, .. } = event { Some(*key) } else { None }).collect()
    }

    /// The reorders reported since the last call, as the moved keys and where they go.
    fn moves(&self) -> Vec<(Vec<usize>, usize)> {
        let events: Vec<_> = self.events.borrow_mut().drain(..).collect();
        events
            .iter()
            .filter_map(|event| match event {
                CollectionEvent::Reorder(edit) => edit.value().map(|mv| (mv.keys.clone(), mv.to)),
                _ => None,
            })
            .collect()
    }

    fn selections(&self) -> Vec<SelectionChange<usize>> {
        self.events
            .borrow()
            .iter()
            .filter_map(|event| if let CollectionEvent::Selection { change, .. } = event { Some(change.clone()) } else { None })
            .collect()
    }
}

fn labels() -> Vec<&'static str> {
    vec!["apple", "apricot", "banana", "blueberry", "cherry", "date"]
}

fn show_words(ui: &mut Ui, list: List<'_>, words: &Words, seen: &Seen) {
    in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
        seen.take(list.id_salt("list").show_items(ui, words, &mut |_, _| Row::new()));
    });
}

fn press(frames: &mut Frames, key: Key, mods: Modifiers, show: &mut impl FnMut(&mut Ui)) {
    frames.frame(vec![input::key_press(key, mods)], &mut *show);
    frames.frame(vec![craft_ui::testing::focus::key_release(key, mods)], &mut *show);
}

fn focus_list(frames: &mut Frames, seen: &Seen, show: &mut impl FnMut(&mut Ui)) {
    request(&frames.ctx, FocusTarget::Id(seen.id()));
    frames.idle(2, &mut *show);
}

/// The number of rows of a list whose rows are together taller than a component may be.
const LONG: usize = (craft_ui::contract::MAX_EXTENT / ROW_H) as usize + 1;

/// `lists` lists of [`LONG`] rows, one above another.
fn long_lists(ui: &mut Ui, lists: usize) {
    for at in 0..lists {
        let _ = List::new(SelectMode::None).id_salt(("list", at)).show_items(ui, &Count(LONG), &mut |_, _| Row::new());
    }
}

/// A panel measured at a width and shown in a rect of the measured height, at most the window's, as a dock shows a
/// flyout: with a long list it is as tall as the window of an 8K screen, also after the window grows to it.
#[trial]
fn a_long_list_measured_with_no_bound_fills_a_tall_window() {
    use craft_behavior::Proposal;
    use craft_ui::contract::ShowContainer as _;
    use craft_ui_test_kit::contract::Panel;
    let measured = |frames: &mut Frames, window: f32| {
        let height = Cell::new(0.0f32);
        frames.screen(Vec2::new(800.0, window));
        frames.idle(6, |ui| {
            let panel = || Panel::new().id_salt("panel");
            height.set(panel().measure_in(ui, Proposal::Width(VIEW.x), |ui, _| long_lists(ui, 1)).y);
            let rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(VIEW.x, height.get().min(window)));
            let _ = panel().show_at(ui, rect, |ui, _| long_lists(ui, 1));
        });
        height.get()
    };
    let mut frames = Frames::new();
    for window in [600.0, 4320.0] {
        let grown = measured(&mut frames, window);
        assert!(grown >= window, "a window {window} tall: {grown}");
        let fresh = measured(&mut Frames::new(), window);
        assert!((grown - fresh).abs() < SAME, "a window that grew to {window} measures as a new one: {grown}, {fresh}");
    }
}

/// In a window taller than any screen, seven long lists one above another stay inside the size a component may have, so
/// the panel around them shows.
#[trial]
fn stacked_long_lists_with_no_bound_show_in_a_window_of_any_height() {
    use craft_ui::contract::{MAX_EXTENT, ShowContainer as _};
    use craft_ui_test_kit::contract::{Panel, Seen as PanelSeen};
    let shown = |lists: usize| {
        let seen = RefCell::new(PanelSeen::default());
        let mut frames = Frames::new();
        frames.screen(Vec2::new(800.0, 20_000.0));
        frames.idle(3, |ui| {
            let room = Rect::from_min_size(ui.cursor().min, Vec2::new(VIEW.x, f32::INFINITY));
            ui.scope_builder(egui::UiBuilder::new().max_rect(room), |ui| {
                Panel::new().id_salt("panel").seen(&seen).show(ui, |ui, _| long_lists(ui, lists));
            });
        });
        seen.borrow().rect.height()
    };
    let (one, seven) = (shown(1), shown(7));
    assert!(one > 4320.0, "one list: {one}");
    assert!(seven >= 7.0 * one - SAME && seven <= MAX_EXTENT, "seven lists: {seven}, one: {one}");
}

/// A host testing the exposed row can hand off a press on the bar without guessing
/// whether the content overflowed or how wide the theme draws the bar.
#[trial]
fn a_shown_row_excludes_the_docked_bar_only_while_it_scrolls() {
    for count in [6, ROWS] {
        let mut frames = Frames::new();
        let words = Count(count);
        let area = Cell::new(None);
        let mut show = |ui: &mut Ui| {
            in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
                let list = List::new(SelectMode::None).docked();
                let out = list.show_items(ui, &words, &mut |_, _| Row::new());
                area.set(out.shown.first().map(|row| (row.rect, row.visible_rect)));
            });
        };
        frames.idle(3, &mut show);
        let (row, visible) = area.get().expect("a visible row");
        assert!(visible.contains(row.center()));
        assert_eq!(visible.right() < row.right(), count == ROWS);
    }
}

/// The end of each row remains clickable until the list actually needs its vertical scroll bar.
#[trial]
fn the_end_of_a_row_picks_it_only_while_the_scroll_bar_is_absent() {
    for count in [6, ROWS] {
        let words = Count(count);
        let seen = Seen::default();
        let selection = RefCell::new(Selection::<usize>::single(0));
        let mut frames = Frames::new();
        let mut show = |ui: &mut Ui| {
            in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
                let mut held = selection.borrow().clone();
                let list = List::new(SelectMode::Single).id_salt("list").selection(Bind::bound(&mut held));
                seen.take(list.show_items(ui, &words, &mut |_, _| Row::new()));
                *selection.borrow_mut() = held;
            });
        };
        frames.idle(3, &mut show);
        let first = seen.range().start;
        let view = seen.rect.get();
        // On the long list this is on the scroll bar track below the thumb.
        let at = view.right_top() + Vec2::new(-3.0, ROW_H * 4.5);
        pointer::click(&mut frames, at, &mut show);
        frames.idle(3, &mut show);
        if count == ROWS {
            assert!(seen.range().start > first, "the visible track pages the list");
            assert_eq!(selection.borrow().items, vec![0], "paging leaves the selection alone");
        } else {
            assert_eq!(selection.borrow().items, vec![4], "the click reaches the row under the pointer");
        }
    }
}

/// A list inside a scrolling panel takes the wheel while it can scroll and hands a gesture that starts at its end to the
/// panel.
#[trial]
fn a_list_at_its_end_hands_the_wheel_to_the_enclosing_panel() {
    use craft_ui::contract::{ContainerProps, Scroll, ShowContainer as _};
    use craft_ui::testing::layout::Block;
    use craft_ui_test_kit::body::Slab;
    let words = Count(ROWS);
    let seen = Seen::default();
    let first_top = Cell::new(0.0f32);
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
            Slab::new(ContainerProps::new().scroll(Scroll::vertical())).id_salt("panel").show(ui, |ui, _| {
                for line in 0..ROWS {
                    if line == 0 {
                        first_top.set(ui.next_widget_position().y);
                    }
                    Block::new(Vec2::new(VIEW.x, ROW_H)).show(ui);
                }
            });
        });
        in_region(ui, Rect::from_min_size(ORIGIN + Vec2::new(120.0, 10.0), Vec2::new(150.0, 100.0)), |ui| {
            seen.take(List::new(SelectMode::None).id_salt("list").show_items(ui, &words, &mut |_, _| Row::new()));
        });
    };
    frames.idle(3, &mut show);
    let (list, top0) = (seen.rect.get(), first_top.get());
    frames.frame(vec![pointer::moved(list.center())], &mut show);
    frames.frame(vec![pointer::wheel(-WHEEL)], &mut show);
    assert!((first_top.get() - top0).abs() < SAME, "the list takes the wheel while it has room");
    for _ in 0..3 {
        frames.frame(vec![pointer::wheel(-100_000.0)], &mut show);
    }
    assert_eq!(seen.range().end, ROWS, "the list reached its last row");
    // A running gesture keeps the list; the next one starts at the list's end.
    frames.advance(craft_behavior::GESTURE_GAP);
    frames.frame(vec![pointer::wheel(-WHEEL)], &mut show);
    assert!(top0 - first_top.get() > SAME, "at its end the list hands the wheel to the panel: {top0} -> {}", first_top.get());
}

/// A list with a row range is as tall as its rows between the least and the most it shows; past the most it scrolls
/// them, inside a scrolling panel too.
#[trial]
fn a_row_range_bounds_the_list_and_it_scrolls_past_the_cap() {
    use craft_ui::contract::{ContainerProps, Scroll, ShowContainer as _};
    use craft_ui_test_kit::body::Slab;
    let cases: [(usize, u16, Option<u16>); 5] = [(ROWS, 0, Some(3)), (3, 0, Some(3)), (2, 0, Some(3)), (0, 0, None), (0, 2, None)];
    let seen: Vec<Seen> = cases.iter().map(|_| Seen::default()).collect();
    let empty: Vec<Cell<Rect>> = cases.iter().map(|_| Cell::new(Rect::NOTHING)).collect();
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        in_region(ui, Rect::from_min_size(ORIGIN, Vec2::new(VIEW.x, 1000.0)), |ui| {
            Slab::new(ContainerProps::new().scroll(Scroll::vertical())).id_salt("panel").show(ui, |ui, _| {
                for (at, (rows, min, max)) in cases.iter().enumerate() {
                    let list = List::new(SelectMode::None).rows(*min, *max).on_empty(&empty[at]).id_salt(("list", at));
                    seen[at].take(list.show_items(ui, &Count(*rows), &mut |_, _| Row::new()));
                }
            });
        });
    };
    frames.idle(3, &mut show);
    let height = |at: usize| seen[at].rect.get().height();
    assert!((height(0) - height(1)).abs() < SAME, "past the cap the list is as tall as its first rows: {} vs {}", height(0), height(1));
    assert!(height(2) < height(1) - SAME, "under the cap the list is as tall as its rows");
    let (least, plain) = (empty[4].get().height(), empty[3].get().height());
    assert!(least > plain + SAME, "the least rows keep an empty list taller than its empty state: {least} vs {plain}");
    let first = seen[0].range().start;
    frames.frame(vec![pointer::moved(seen[0].rect.get().center())], &mut show);
    frames.frame(vec![pointer::wheel(-WHEEL)], &mut show);
    assert!(seen[0].range().start > first, "the capped list scrolls its rows under the wheel");
}

/// An uncapped list without the natural height, shown inside a panel that scrolls along its rows, has no room of its
/// own to scroll: it takes its natural height there, every row shown, and the app goes on.
#[trial]
fn an_uncapped_list_in_a_scrolling_panel_takes_its_natural_height() {
    use craft_ui::contract::{ContainerProps, Scroll, ShowContainer as _};
    use craft_ui_test_kit::body::Slab;
    let seen = Seen::default();
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
            Slab::new(ContainerProps::new().scroll(Scroll::vertical())).id_salt("panel").show(ui, |ui, _| {
                seen.take(List::new(SelectMode::None).id_salt("list").show_items(ui, &Count(ROWS), &mut |_, _| Row::new()));
            });
        });
    };
    frames.idle(3, &mut show);
    assert_eq!(seen.range(), 0..ROWS, "the list shows every row");
    assert!(seen.rect.get().height() > VIEW.y, "the list is as tall as its rows, past the panel: {:?}", seen.rect.get());
}

/// An end anchor alone follows the end but leaves rows shorter than the view at its start; aligned to the end, they sit
/// against the view's end. A long end-anchored list starts at its end, and with lead room, scrolled to its start, shows
/// a row's room before its first row, inside the scroll range.
#[trial]
fn an_end_anchored_list_sits_at_its_end_and_scrolls_to_room_before_its_first_row() {
    use craft_ui::contract::{ContentAlign, ScrollAnchor};
    let (short, long) = (Count(3), Count(ROWS));
    let lists = [(&short, ContentAlign::Start, false), (&short, ContentAlign::End, true), (&long, ContentAlign::End, true)];
    let shown: [RefCell<Vec<(usize, Rect)>>; 3] = Default::default();
    let views = [Cell::new(Rect::NOTHING), Cell::new(Rect::NOTHING), Cell::new(Rect::NOTHING)];
    let third = Vec2::new(VIEW.x / 3.0, VIEW.y);
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        for (at, (source, align, lead)) in lists.into_iter().enumerate() {
            in_region(ui, Rect::from_min_size(ORIGIN + Vec2::new(at as f32 * third.x, 0.0), third), |ui| {
                let list = List::new(SelectMode::None).placed(ScrollAnchor::End, align, lead).id_salt(("list", at));
                let out = list.show_items(ui, source, &mut |_, _| Row::new());
                views[at].set(out.response.rect);
                *shown[at].borrow_mut() = out.shown.iter().map(|row| (row.key, row.rect)).collect();
            });
        }
    };
    frames.idle(3, &mut show);
    let row = |at: usize, key: usize| shown[at].borrow().iter().find(|(shown, _)| *shown == key).map(|(_, rect)| *rect);

    let (view, first) = (views[0].get(), row(0, 0).expect("the short list shows its first row"));
    assert!((first.top() - view.top()).abs() < SAME, "an end anchor alone leaves short rows at the view's start: {first:?} in {view:?}");

    let (view, first, last) = (views[1].get(), row(1, 0).expect("the short list shows its first row"), row(1, 2).expect("and its last"));
    assert!((view.bottom() - last.bottom()).abs() < SAME, "aligned to the end, short rows sit against it: {last:?} in {view:?}");
    assert!(first.top() > view.top() + SAME, "with room above them: {first:?} in {view:?}");

    let view = views[2].get();
    let end = row(2, ROWS - 1).expect("a long list starts at its end");
    assert!((view.bottom() - end.bottom()).abs() < SAME, "its last row at the view's end: {end:?} in {view:?}");
    frames.frame(vec![pointer::moved(view.center())], &mut show);
    for _ in 0..3 {
        frames.frame(vec![pointer::wheel(100_000.0)], &mut show);
    }
    let first = row(2, 0).expect("scrolled to its start, the list shows its first row");
    assert!(first.top() - view.top() > first.height() - SAME, "the scroll range holds a row's room before the first row: {first:?} in {view:?}");
}

/// The bound scroll of a list aligned to its end is its distance from the end: 0 shows the end, a row's height shows
/// the row before the last at the view's end, and a wheel turn away from the end writes a greater distance.
#[trial]
fn an_end_aligned_list_binds_its_scroll_as_the_distance_from_its_end() {
    use craft_behavior::ScrollPos;
    use craft_ui::contract::{ContentAlign, ScrollAnchor};
    let held = Cell::new(ScrollPos::default());
    let shown: RefCell<Vec<(usize, Rect)>> = RefCell::new(Vec::new());
    let view = Cell::new(Rect::NOTHING);
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        let mut scroll = held.get();
        in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
            let list = List::new(SelectMode::None).placed(ScrollAnchor::End, ContentAlign::End, true).scrolled(Bind::bound(&mut scroll));
            let out = list.id_salt("list").show_items(ui, &Count(ROWS), &mut |_, _| Row::new());
            view.set(out.response.rect);
            *shown.borrow_mut() = out.shown.iter().map(|row| (row.key, row.rect)).collect();
        });
        held.set(scroll);
    };
    let row = |key: usize| shown.borrow().iter().find(|(shown, _)| *shown == key).map(|(_, rect)| *rect);
    frames.idle(3, &mut show);
    let last = row(ROWS - 1).expect("at a distance of 0 the list shows its last row");
    assert!((view.get().bottom() - last.bottom()).abs() < SAME, "its last row at the view's end: {last:?} in {:?}", view.get());

    held.set(ScrollPos { x: 0.0, y: f64::from(ROW_H) });
    frames.idle(3, &mut show);
    let before = row(ROWS - 2).expect("a row's height from the end shows the row before the last");
    assert!(
        (view.get().bottom() - before.bottom()).abs() < SAME,
        "a row's height from the end puts the row before the last at the view's end: {before:?} in {:?}",
        view.get()
    );

    let from_end = held.get().y;
    frames.frame(vec![pointer::moved(view.get().center())], &mut show);
    frames.frame(vec![pointer::wheel(WHEEL)], &mut show);
    frames.idle(3, &mut show);
    assert!(held.get().y > from_end, "a wheel turn toward the start writes a greater distance from the end: {from_end} to {}", held.get().y);
}

/// Rows of the given heights.
struct Heights(Vec<f32>);

impl DisplayOrder<usize> for Heights {
    fn len(&self) -> usize {
        self.0.len()
    }

    fn key(&self, at: usize) -> usize {
        at
    }

    fn index_of(&self, key: &usize) -> Option<usize> {
        (*key < self.0.len()).then_some(*key)
    }
}

impl ItemSource<usize> for Heights {
    fn size_hint(&self, at: usize) -> SizeHint {
        SizeHint::Height(self.0[at])
    }
}

/// Under the slight scroll fades, a list with a row's room before its first row shows no line at an end of its scroll
/// range, however the room's fractional height rounds; a point short of the end, it still shows one.
#[trial]
fn slight_scroll_fades_show_no_line_at_the_end_a_list_is_scrolled_to() {
    use craft_behavior::ScrollPos;
    use craft_ui::contract::{ContentAlign, ScrollAnchor};
    use craft_ui::runtime::env::with_env;
    use craft_ui::style::ScrollFades;
    // Whether a line lies along the top and the bottom edge of a list whose first row is `first` points high, 404 points
    // of rows in all, scrolled to `from_end` points from its end.
    let lines = |first: f32, from_end: f64| {
        let source = Heights(vec![first, 404.0 - first]);
        let view = Rect::from_min_size(ORIGIN, Vec2::new(VIEW.x, 300.0));
        let held = Cell::new(ScrollPos::default());
        let mut frames = Frames::new();
        let mut show = |ui: &mut Ui| {
            let mut scroll = held.get();
            with_env(
                ui,
                |scope| {
                    scope.values.set(ScrollFades::Slight);
                },
                |ui| {
                    in_region(ui, view, |ui| {
                        let list = List::new(SelectMode::None).sized().placed(ScrollAnchor::End, ContentAlign::End, true);
                        list.scrolled(Bind::bound(&mut scroll)).id_salt("list").show_items(ui, &source, &mut |_, _| Row::new());
                    });
                },
            );
            held.set(scroll);
        };
        frames.idle(3, &mut show);
        held.set(ScrollPos { x: 0.0, y: from_end });
        frames.idle(3, &mut show);
        let shapes = frames.frame_shapes(&mut show);
        let thin = shapes.iter().filter(|shape| matches!(shape, egui::Shape::Rect(_))).map(egui::Shape::visual_bounding_rect);
        let thin: Vec<Rect> = thin.filter(|rect| rect.height() <= 2.0 && rect.width() > view.width() / 2.0).collect();
        let at = |y: f32| thin.iter().any(|rect| (rect.center().y - y).abs() <= 2.0);
        (at(view.top()), at(view.bottom()))
    };
    for first in (0..10).map(|tenths| 20.0 + tenths as f32 / 10.0) {
        assert_eq!(lines(first, 0.0), (true, false), "scrolled to its end, with {first} pt of room before the first row");
        assert_eq!(lines(first, 1.0), (true, true), "a point short of its end ({first} pt)");
        assert_eq!(lines(first, 100_000.0), (false, true), "scrolled to its start ({first} pt)");
    }
}

/// One tab stop; the lead moves by arrows, Home and End, Page and type-ahead; selection by Space, Shift and Ctrl.
#[trial]
fn a_list_with_one_tab_stop_moves_its_lead_and_selects() {
    let words = Words::flat(&labels());
    let seen = Seen::default();
    let selection = RefCell::new(Selection::<usize>::default());
    let mut frames = Frames::new();
    // The PC keys: on a Mac, Command with an arrow goes to the first or last row.
    craft_ui::testing::windows::set_os(&frames.ctx, craft_host::target::Os::Linux);
    let mut show = |ui: &mut Ui| {
        let mut held = selection.borrow().clone();
        let list = List::new(SelectMode::Multi).type_ahead().selection(Bind::bound(&mut held));
        show_words(ui, list, &words, &seen);
        *selection.borrow_mut() = held;
    };
    frames.idle(2, &mut show);
    focus_list(&mut frames, &seen, &mut show);
    let last = |seen: &Seen| *seen.leads().last().expect("the lead moved");

    press(&mut frames, Key::ArrowDown, Modifiers::NONE, &mut show);
    press(&mut frames, Key::ArrowDown, Modifiers::NONE, &mut show);
    assert_eq!(last(&seen), 1);
    assert_eq!(craft_ui::testing::focus::egui_focused(&frames.ctx), Some(seen.id()), "the rows take no focus: the list is the one stop");
    press(&mut frames, Key::End, Modifiers::NONE, &mut show);
    assert_eq!(last(&seen), 5);
    press(&mut frames, Key::Home, Modifiers::NONE, &mut show);
    assert_eq!(last(&seen), 0);
    press(&mut frames, Key::PageDown, Modifiers::NONE, &mut show);
    assert!(last(&seen) > 1, "a page moves several rows: {:?}", seen.leads());
    assert!(keys::focus_holds(&frames.ctx, Chord::plain(craft_keymap::Key::C)), "a letter the type-ahead takes is the list's own");
    frames.frame(vec![Event::Text("c".into())], &mut show);
    assert_eq!(last(&seen), 4, "type-ahead picks the word starting with the letter");

    assert_eq!(selection.borrow().items, vec![4], "arrows, Home, End, Page and type-ahead move the selection with the lead");
    press(&mut frames, Key::ArrowUp, Modifiers::COMMAND, &mut show);
    assert_eq!((selection.borrow().items.clone(), last(&seen)), (vec![4], 3), "Ctrl moves only the lead");
    press(&mut frames, Key::Space, Modifiers::NONE, &mut show);
    let mut items = selection.borrow().items.clone();
    items.sort_unstable();
    assert_eq!(items, vec![3, 4], "Space toggles the lead");
    press(&mut frames, Key::ArrowUp, Modifiers::SHIFT, &mut show);
    press(&mut frames, Key::ArrowUp, Modifiers::SHIFT, &mut show);
    let mut items = selection.borrow().items.clone();
    items.sort_unstable();
    assert_eq!(items, vec![1, 2, 3], "Shift extends from the anchor");
    press(&mut frames, Key::ArrowDown, Modifiers::NONE, &mut show);
    assert_eq!((selection.borrow().items.clone(), last(&seen)), (vec![2], 2), "a plain arrow replaces the range");
    assert!(seen.selections().len() >= 3);
}

/// A list whose arrows move a cursor of its own (`ItemKeys::Cursor`) gets each arrow, with a modifier too, as a move
/// in its `update` and moves no lead with it; End and Home still move the lead.
#[trial]
fn a_list_whose_arrows_move_its_own_cursor_takes_them_and_keeps_its_lead() {
    use craft_behavior::NavMove;
    let words = Words::flat(&labels());
    let seen = Seen::default();
    let moves = RefCell::new(Vec::<NavMove>::new());
    let mut frames = Frames::new();
    craft_ui::testing::windows::set_os(&frames.ctx, craft_host::target::Os::Linux);
    let mut show = |ui: &mut Ui| show_words(ui, List::new(SelectMode::Single).cursor(&moves), &words, &seen);
    frames.idle(2, &mut show);
    focus_list(&mut frames, &seen, &mut show);
    press(&mut frames, Key::End, Modifiers::NONE, &mut show);
    let end = *seen.leads().last().expect("End moves the lead");
    let before = seen.leads().len();
    for (key, mods) in [(Key::ArrowUp, Modifiers::NONE), (Key::ArrowUp, Modifiers::COMMAND), (Key::ArrowDown, Modifiers::SHIFT)] {
        press(&mut frames, key, mods, &mut show);
    }
    assert_eq!(seen.leads().len(), before, "the arrows move no lead: {:?}", seen.leads());
    assert_eq!(moves.borrow().as_slice(), &[NavMove::Up, NavMove::Up, NavMove::Down], "each arrow reaches the list's update once");
    press(&mut frames, Key::Home, Modifiers::NONE, &mut show);
    assert!(seen.leads().last().is_some_and(|lead| *lead < end), "Home still moves the lead: {:?}", seen.leads());
}

/// Where the arrows move the lead only, an arrow leaves the selection and Enter selects the lead and activates it.
#[trial]
fn enter_picks_the_lead_where_arrows_leave_the_selection() {
    let words = Words::flat(&labels());
    let seen = Seen::default();
    let selection = RefCell::new(Selection::<usize>::single(0));
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        let mut held = selection.borrow().clone();
        show_words(ui, List::new(SelectMode::Single).arrows_move_only().selection(Bind::bound(&mut held)), &words, &seen);
        *selection.borrow_mut() = held;
    };
    frames.idle(2, &mut show);
    focus_list(&mut frames, &seen, &mut show);
    press(&mut frames, Key::ArrowDown, Modifiers::NONE, &mut show);
    press(&mut frames, Key::ArrowDown, Modifiers::NONE, &mut show);
    assert_eq!(selection.borrow().items, vec![0], "the arrows leave the selection");
    let lead = *seen.leads().last().expect("the lead moved");
    seen.events.borrow_mut().clear();
    press(&mut frames, Key::Enter, Modifiers::NONE, &mut show);
    assert_eq!(selection.borrow().items, vec![lead], "Enter selects the lead");
    let activated = seen.events.borrow().iter().any(|event| matches!(event, CollectionEvent::Activate(key) if *key == lead));
    assert!(activated, "Enter activates the lead");
}

/// Where Space previews, Space reports the lead's preview and leaves the selection; Ctrl+Space toggles the lead's pick.
#[trial]
fn space_previews_and_ctrl_space_toggles_the_lead() {
    let words = Words::flat(&labels());
    let seen = Seen::default();
    let selection = RefCell::new(Selection::<usize>::single(0));
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        let mut held = selection.borrow().clone();
        let list = List::new(SelectMode::Multi).space(craft_ui::contract::SpaceAction::Preview).selection(Bind::bound(&mut held));
        show_words(ui, list, &words, &seen);
        *selection.borrow_mut() = held;
    };
    frames.idle(2, &mut show);
    focus_list(&mut frames, &seen, &mut show);
    press(&mut frames, Key::ArrowDown, Modifiers::COMMAND, &mut show);
    let lead = *seen.leads().last().expect("the lead moved");
    seen.events.borrow_mut().clear();
    press(&mut frames, Key::Space, Modifiers::NONE, &mut show);
    let previewed = seen.events.borrow().iter().any(|event| matches!(event, CollectionEvent::Preview(key) if *key == lead));
    assert!(previewed, "Space previews the lead");
    assert_eq!(selection.borrow().items, vec![0], "Space leaves the selection");
    let platform = craft_keymap::egui::platform(&frames.ctx);
    let (key, mods) = craft_behavior::keys::COLLECTION_TOGGLE_CHORD.to_egui_input(platform);
    press(&mut frames, key, mods, &mut show);
    let mut items = selection.borrow().items.clone();
    items.sort_unstable();
    assert_eq!(items, vec![0, lead], "Ctrl+Space adds the lead");
    press(&mut frames, key, mods, &mut show);
    assert_eq!(selection.borrow().items, vec![0], "Ctrl+Space again takes it out");
}

/// Where Space picks the lead (`SpaceAction::PickLead`), a multiple selection takes the lead alone, as a click does,
/// where the default Space toggles it.
#[trial]
fn space_picks_the_lead_alone_in_a_multiple_selection() {
    for (action, alone) in [(craft_ui::contract::SpaceAction::PickLead, true), (craft_ui::contract::SpaceAction::Activate, false)] {
        let words = Words::flat(&labels());
        let seen = Seen::default();
        let selection = RefCell::new(Selection::<usize>::single(0));
        let mut frames = Frames::new();
        let mut show = |ui: &mut Ui| {
            let mut held = selection.borrow().clone();
            let list = List::new(SelectMode::Multi).space(action).selection(Bind::bound(&mut held));
            show_words(ui, list, &words, &seen);
            *selection.borrow_mut() = held;
        };
        frames.idle(2, &mut show);
        focus_list(&mut frames, &seen, &mut show);
        press(&mut frames, Key::ArrowDown, Modifiers::COMMAND, &mut show);
        let lead = *seen.leads().last().expect("the lead moved");
        press(&mut frames, Key::Space, Modifiers::NONE, &mut show);
        let mut items = selection.borrow().items.clone();
        items.sort_unstable();
        if alone {
            assert_eq!(items, vec![lead], "{action:?}: Space picks the lead alone");
        } else {
            assert_eq!(items, vec![0, lead], "{action:?}: Space adds the lead");
        }
    }
}

/// Space and Ctrl+Space toggle the lead's pick once however long they are held, and a Space that previews reports one
/// preview. A desktop window sends the repeats as presses with no release between them and no repeat mark.
#[trial]
fn a_held_space_toggles_or_previews_the_lead_once() {
    use craft_ui::contract::SpaceAction;
    let ctrl_space = craft_behavior::keys::COLLECTION_TOGGLE_CHORD.to_egui_input(craft_keymap::egui::platform(&Frames::new().ctx));
    let space = (Key::Space, Modifiers::NONE);
    for (action, (key, mods)) in [(SpaceAction::Activate, space), (SpaceAction::Activate, ctrl_space), (SpaceAction::Preview, space)] {
        for (how, repeat) in [("marked", input::key_repeat(key, mods)), ("unmarked", input::key_press(key, mods))] {
            let words = Words::flat(&labels());
            let seen = Seen::default();
            let selection = RefCell::new(Selection::<usize>::single(0));
            let mut frames = Frames::new();
            let mut show = |ui: &mut Ui| {
                let mut held = selection.borrow().clone();
                show_words(ui, List::new(SelectMode::Multi).space(action).selection(Bind::bound(&mut held)), &words, &seen);
                *selection.borrow_mut() = held;
            };
            frames.idle(2, &mut show);
            focus_list(&mut frames, &seen, &mut show);
            press(&mut frames, Key::ArrowDown, Modifiers::COMMAND, &mut show);
            seen.events.borrow_mut().clear();
            let count = || {
                let events = seen.events.borrow();
                let previews = events.iter().filter(|event| matches!(event, CollectionEvent::Preview(_))).count();
                if action == SpaceAction::Preview { previews } else { seen.selections().len() }
            };
            frames.frame(vec![input::key_press(key, mods)], &mut show);
            let picked = selection.borrow().items.clone();
            assert_eq!(count(), 1, "the press of {key:?} with {mods:?} acts ({action:?})");
            frames.frame(vec![repeat.clone()], &mut show);
            frames.frame(vec![repeat.clone(), repeat], &mut show);
            assert_eq!(count(), 1, "the {how} repeats of {key:?} with {mods:?} do nothing ({action:?})");
            assert_eq!(selection.borrow().items, picked, "the {how} repeats leave the pick of the press");
            frames.frame(vec![craft_ui::testing::focus::key_release(key, mods)], &mut show);
            press(&mut frames, key, mods, &mut show);
            assert_eq!(count(), 2, "the next press of {key:?} with {mods:?} acts again ({action:?})");
        }
    }
}

/// In a list that wraps, Down on the last row goes to the first and Up on the first to the last.
#[trial]
fn arrows_wrap_at_the_ends_of_a_wrapping_list() {
    let words = Words::flat(&labels());
    let seen = Seen::default();
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| show_words(ui, List::new(SelectMode::Single).wrap(), &words, &seen);
    frames.idle(2, &mut show);
    focus_list(&mut frames, &seen, &mut show);
    press(&mut frames, Key::ArrowDown, Modifiers::NONE, &mut show);
    press(&mut frames, Key::End, Modifiers::NONE, &mut show);
    let last = *seen.leads().last().expect("the lead moved");
    press(&mut frames, Key::ArrowDown, Modifiers::NONE, &mut show);
    assert_eq!(seen.leads().last(), Some(&0), "Down on the last row wraps to the first");
    press(&mut frames, Key::ArrowUp, Modifiers::NONE, &mut show);
    assert_eq!(seen.leads().last(), Some(&last), "Up on the first row wraps to the last");
}

/// The keys whose presses reached egui's input in a pass, where the app reads its own keys.
fn app_read(ui: &Ui, saw: &RefCell<Vec<Key>>) {
    ui.input(|input| {
        saw.borrow_mut().extend(input.events.iter().filter_map(|event| match event {
            Event::Key { key, pressed: true, .. } => Some(*key),
            _ => None,
        }));
    });
}

/// A text that comes after a press's release was typed by no press: the type-ahead takes it, and the released press,
/// which typed nothing, still reaches the app.
#[trial]
fn a_text_after_a_release_takes_no_press_with_it() {
    let words = Words::flat(&labels());
    let seen = Seen::default();
    let saw = RefCell::new(Vec::new());
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        app_read(ui, &saw);
        show_words(ui, List::new(SelectMode::Single).type_ahead(), &words, &seen);
    };
    frames.idle(2, &mut show);
    focus_list(&mut frames, &seen, &mut show);
    let release = craft_ui::testing::focus::key_release(Key::F5, Modifiers::NONE);
    frames.frame(vec![input::key_press(Key::F5, Modifiers::NONE), release, Event::Text("c".into())], &mut show);
    assert_eq!(seen.leads().last(), Some(&4), "the type-ahead takes the text");
    assert!(saw.borrow().contains(&Key::F5), "and the app reads the press that typed nothing");
}

/// A press the list takes from egui's input is still key input of its pass (`keys::keyed`); a pass with only a
/// release has none.
#[trial]
fn a_press_the_list_takes_is_key_input_of_its_pass() {
    let words = Words::flat(&labels());
    let seen = Seen::default();
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| show_words(ui, List::new(SelectMode::Single), &words, &seen);
    frames.idle(2, &mut show);
    focus_list(&mut frames, &seen, &mut show);
    frames.frame(vec![input::key_press(Key::ArrowDown, Modifiers::NONE)], &mut show);
    assert!(keys::keyed(&frames.ctx), "the pass of the press had key input");
    frames.frame(vec![craft_ui::testing::focus::key_release(Key::ArrowDown, Modifiers::NONE)], &mut show);
    assert!(!keys::keyed(&frames.ctx), "the pass of the release had none");
}

/// A list without type-ahead leaves typed letters to the app's tool keys: the lead stays where it is, and the letter's
/// press reaches the app.
#[trial]
fn a_list_without_type_ahead_leaves_typed_letters_alone() {
    let words = Words::flat(&labels());
    let seen = Seen::default();
    let saw = RefCell::new(Vec::new());
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        app_read(ui, &saw);
        show_words(ui, List::new(SelectMode::Single), &words, &seen);
    };
    frames.idle(2, &mut show);
    focus_list(&mut frames, &seen, &mut show);
    press(&mut frames, Key::ArrowDown, Modifiers::NONE, &mut show);
    let before = seen.leads();
    assert!(!keys::focus_holds(&frames.ctx, Chord::plain(craft_keymap::Key::C)), "the list names no letter as its own");
    frames.frame(vec![input::key_press(Key::C, Modifiers::NONE), Event::Text("c".into())], &mut show);
    frames.idle(1, &mut show);
    assert_eq!(seen.leads(), before, "a typed letter moves no lead");
    assert!(saw.borrow().contains(&Key::C), "and its press reaches the app");
}

/// The stacking keys move the selected rows as a block: Cmd+] one place toward the top, Shift+Cmd+[ to the bottom.
/// Alt+Down is no reorder key.
#[trial]
fn stacking_keys_move_the_selected_rows() {
    let words = Words::flat(&labels());
    let seen = Seen::default();
    let selection = RefCell::new(Selection::<usize>::default());
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        let mut held = selection.borrow().clone();
        let list = List::new(SelectMode::Multi).reorder().selection(Bind::bound(&mut held));
        show_words(ui, list, &words, &seen);
        *selection.borrow_mut() = held;
    };
    frames.idle(2, &mut show);
    focus_list(&mut frames, &seen, &mut show);
    press(&mut frames, Key::ArrowDown, Modifiers::NONE, &mut show);
    press(&mut frames, Key::ArrowDown, Modifiers::NONE, &mut show);
    press(&mut frames, Key::ArrowDown, Modifiers::NONE, &mut show);
    press(&mut frames, Key::ArrowDown, Modifiers::SHIFT, &mut show);
    seen.moves();
    press(&mut frames, Key::ArrowDown, Modifiers::ALT, &mut show);
    assert_eq!(seen.moves(), Vec::new(), "Alt+Down moves nothing");
    press(&mut frames, Key::CloseBracket, Modifiers::COMMAND, &mut show);
    assert_eq!(seen.moves(), vec![(vec![2, 3], 1)], "Cmd+] moves both selected rows one place up");
    press(&mut frames, Key::OpenBracket, Modifiers::COMMAND | Modifiers::SHIFT, &mut show);
    assert_eq!(seen.moves(), vec![(vec![2, 3], 4)], "Shift+Cmd+[ moves them to the bottom");
}

/// A row drag of a collection set to `RowPreview::Item` shows the picture its `drag_picture` maps from the grabbed row,
/// and none for a row the map gives no picture: that drag shows a name chip.
#[trial]
fn a_row_drag_with_an_item_preview_shows_the_picture_mapped_from_the_grabbed_row() {
    use super::table::Table;
    use craft_ui::contract::{CollectionProps, DragPicture, ListDrag, ReorderRule, RowPreview};
    const PICTURE: egui::TextureId = egui::TextureId::User(11);
    let source = Count(labels().len());
    let seen = Seen::default();
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        let picture = DragPicture::new(|drag: &ListDrag<usize>| (drag.grabbed == 1).then_some(PICTURE));
        let items =
            CollectionProps::new().select(SelectMode::Single).reorder(ReorderRule::new()).drag_preview(RowPreview::Item).drag_picture(picture);
        in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
            seen.take(Table::new(items).id_salt("list").show_items(ui, &source, &mut |_, _| Row::new()));
        });
    };
    frames.idle(3, &mut show);
    for (row, shown) in [(1usize, true), (2, false)] {
        let from = Pos2::new(ORIGIN.x + 20.0, ORIGIN.y + ROW_H * (row as f32 + 0.5));
        frames.frame(vec![pointer::moved(from)], &mut show);
        frames.frame(vec![pointer::press(from)], &mut show);
        for step in 1..=4 {
            frames.frame(vec![pointer::moved(from + Vec2::new(0.0, ROW_H * 2.0 * step as f32 / 4.0))], &mut show);
        }
        frames.idle(1, &mut show);
        let count = frames.frame_shapes(&mut show).iter().filter(|shape| shape.texture_id() == PICTURE).count();
        assert_eq!(count > 0, shown, "row {row}: the ghost shows the mapped picture only for the row the map gives one for");
        frames.frame(vec![pointer::release(from + Vec2::new(0.0, ROW_H * 2.0))], &mut show);
        frames.idle(2, &mut show);
    }
}

/// Under the Alt+arrow scheme Alt+Down moves the selected row one place later and Alt+Up one place earlier, and the
/// stacking keys move nothing. Guards the scheme reaching the key table from the collection's reorder rule: read at
/// the wrong place, Alt+Down opens or closes instead and Cmd+] still reorders.
#[trial]
fn alt_arrows_reorder_under_the_alt_arrow_scheme() {
    use super::table::Table;
    use craft_ui::contract::{CollectionProps, ReorderKeys, ReorderRule};
    // The kit's `List` builds its rule itself; the trial's `Table` takes the collection props whole.
    let source = Count(labels().len());
    let seen = Seen::default();
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        let items = CollectionProps::new().select(SelectMode::Single).reorder(ReorderRule::new().keys(ReorderKeys::AltArrows));
        in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
            seen.take(Table::new(items).id_salt("list").show_items(ui, &source, &mut |_, _| Row::new()));
        });
    };
    frames.idle(2, &mut show);
    focus_list(&mut frames, &seen, &mut show);
    for _ in 0..3 {
        press(&mut frames, Key::ArrowDown, Modifiers::NONE, &mut show);
    }
    seen.moves();
    press(&mut frames, Key::ArrowDown, Modifiers::ALT, &mut show);
    assert_eq!(seen.moves(), vec![(vec![2], 3)], "Alt+Down moves the selected row one place down");
    press(&mut frames, Key::ArrowUp, Modifiers::ALT, &mut show);
    assert_eq!(seen.moves(), vec![(vec![2], 1)], "Alt+Up moves it one place up");
    press(&mut frames, Key::CloseBracket, Modifiers::COMMAND, &mut show);
    assert_eq!(seen.moves(), Vec::new(), "Cmd+] is no key of this scheme");
}

/// A million rows: the last row places and hits exactly through the runtime.
#[trial]
fn a_million_row_layout_places_and_hits_the_last_row_exactly() {
    const COUNT: usize = 1_048_576;
    let words = Count(COUNT);
    let (seen, last) = (Seen::default(), Cell::new(Rect::NOTHING));
    let last = &*Box::leak(Box::new(last));
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
            let list = List::new(SelectMode::Single).id_salt("list").show_items(ui, &words, &mut |key, cx| {
                if *key == COUNT - 1 {
                    last.set(cx.rect);
                }
                Row::new()
            });
            seen.take(list);
        });
    };
    frames.idle(2, &mut show);
    focus_list(&mut frames, &seen, &mut show);
    press(&mut frames, Key::ArrowDown, Modifiers::NONE, &mut show);
    press(&mut frames, Key::End, Modifiers::NONE, &mut show);
    frames.idle(2, &mut show);
    assert_eq!(seen.range().end, COUNT);
    let view = seen.rect.get();
    assert_eq!(last.get().bottom(), view.bottom(), "the last row's edge is exact: {:?} in {view:?}", last.get());
    let click = last.get().center();
    pointer::click(&mut frames, click, &mut show);
    assert!(seen.leads().contains(&(COUNT - 1)), "a press at the last row's centre hits it");
}

/// `n` rows whose height comes from their content, so a row can take a detail body under it.
struct Detailed(usize);

impl DisplayOrder<usize> for Detailed {
    fn len(&self) -> usize {
        self.0
    }

    fn key(&self, at: usize) -> usize {
        at
    }

    fn index_of(&self, key: &usize) -> Option<usize> {
        (*key < self.0).then_some(*key)
    }
}

impl ItemSource<usize> for Detailed {
    fn size_hint(&self, _: usize) -> SizeHint {
        SizeHint::Auto
    }
}

/// A row's detail body takes room under it: the rows after it move down by its height, a press in it is its own and
/// selects nothing, and the slot is as tall again once the row scrolls back into view.
#[trial]
fn a_detail_body_takes_room_under_its_row_and_keeps_its_presses() {
    const DETAIL: f32 = 40.0;
    const WITH: usize = 1;
    let source = Detailed(ROWS);
    let seen = Seen::default();
    let rects = RefCell::new(vec![Rect::NOTHING; ROWS]);
    let body = Cell::new(Rect::NOTHING);
    let pressed = Cell::new(false);
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
            let list = List::new(SelectMode::Single).sized().id_salt("list");
            seen.take(list.show_items(ui, &source, &mut |key, cx| {
                rects.borrow_mut()[*key] = cx.rect;
                if *key == WITH {
                    let (body, pressed) = (&body, &pressed);
                    cx.detail(move |ui| {
                        let (rect, response) = ui.allocate_exact_size(Vec2::new(ui.available_width(), DETAIL), Sense::click());
                        body.set(rect);
                        if response.clicked() {
                            pressed.set(true);
                        }
                    });
                }
                Row::new()
            }));
        });
    };
    let gap = |at: usize| rects.borrow()[at + 1].min.y - rects.borrow()[at].min.y;
    frames.idle(3, &mut show);
    let leaf = gap(0);
    assert!((gap(WITH) - leaf - DETAIL).abs() < SAME, "the row with a body is as tall as its leaf and the body: {} vs {leaf} + {DETAIL}", gap(WITH));
    assert!((gap(WITH + 1) - leaf).abs() < SAME, "the rows after it keep their height");

    pointer::click(&mut frames, body.get().center(), &mut show);
    assert!(pressed.get(), "a press in the body reaches the body");
    assert!(seen.selections().is_empty(), "and leaves the selection alone");

    frames.frame(vec![pointer::moved(seen.rect.get().center())], &mut show);
    for _ in 0..3 {
        frames.frame(vec![pointer::wheel(-100_000.0)], &mut show);
    }
    assert!(seen.range().start > WITH, "the row scrolled out of view");
    for _ in 0..3 {
        frames.advance(craft_behavior::GESTURE_GAP);
        frames.frame(vec![pointer::wheel(100_000.0)], &mut show);
    }
    frames.idle(2, &mut show);
    assert_eq!(seen.range().start, 0, "the list is back at its first row");
    assert!((gap(WITH) - leaf - DETAIL).abs() < SAME, "the slot keeps its height after it was out of view: {}", gap(WITH));
}

/// A click with the modifiers held.
fn click_with(frames: &mut Frames, at: Pos2, mods: Modifiers, show: &mut impl FnMut(&mut Ui)) {
    frames.hold(mods);
    pointer::click(frames, at, &mut *show);
    frames.hold(Modifiers::NONE);
}

/// Shift+Cmd on a click adds the range from the anchor to the selection and keeps the anchor, so a later plain Shift
/// click still ranges from the first click.
#[trial]
fn shift_cmd_adds_the_range_and_keeps_the_anchor() {
    let words = Words::flat(&labels());
    let seen = Seen::default();
    let selection = RefCell::new(Selection::<usize>::default());
    let rects = RefCell::new(vec![Rect::NOTHING; 6]);
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        let mut held = selection.borrow().clone();
        in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
            let list = List::new(SelectMode::Multi).id_salt("list").selection(Bind::bound(&mut held));
            seen.take(list.show_items(ui, &words, &mut |key, cx| {
                rects.borrow_mut()[*key] = cx.rect;
                Row::new()
            }));
        });
        *selection.borrow_mut() = held;
    };
    let sorted = || {
        let mut items = selection.borrow().items.clone();
        items.sort_unstable();
        items
    };
    frames.idle(3, &mut show);
    let at = |row: usize| rects.borrow()[row].center();
    click_with(&mut frames, at(1), Modifiers::NONE, &mut show);
    assert_eq!(sorted(), vec![1], "a plain click selects the row");
    click_with(&mut frames, at(4), Modifiers::COMMAND | Modifiers::SHIFT, &mut show);
    assert_eq!(sorted(), vec![1, 2, 3, 4], "Shift+Cmd adds the range from the anchor");
    click_with(&mut frames, at(0), Modifiers::SHIFT, &mut show);
    assert_eq!(sorted(), vec![0, 1], "the anchor stayed on the first click");
}

/// The rows selected after each of `clicks`, in order, on a list with the current item `current` whose rows in `sections`
/// cannot be selected, and the number of selection changes the list reported at the last click.
fn selected_by(start: Selection<usize>, current: Option<usize>, sections: &[usize], clicks: &[(usize, Modifiers)]) -> (Vec<Vec<usize>>, usize) {
    let words = Words { sections: sections.to_vec(), ..Words::flat(&labels()) };
    let seen = Seen::default();
    let selection = RefCell::new(start);
    let rects = RefCell::new(vec![Rect::NOTHING; labels().len()]);
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        let mut held = selection.borrow().clone();
        in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
            let mut list = List::new(SelectMode::Multi).id_salt("list").selection(Bind::bound(&mut held));
            if let Some(current) = current {
                list = list.current(current);
            }
            seen.take(list.show_items(ui, &words, &mut |key, cx| {
                rects.borrow_mut()[*key] = cx.rect;
                Row::new()
            }));
        });
        *selection.borrow_mut() = held;
    };
    frames.idle(3, &mut show);
    let mut selected = Vec::new();
    for &(row, mods) in clicks {
        seen.events.borrow_mut().clear();
        // Past the double-click time, so each click is one of its own.
        frames.advance(1.0);
        let at = rects.borrow()[row].center();
        click_with(&mut frames, at, mods, &mut show);
        let mut items = selection.borrow().items.clone();
        items.sort_unstable();
        selected.push(items);
    }
    (selected, seen.selections().len())
}

/// A range that Shift+Cmd adds keeps the anchor also where the clicked row is the anchor, where a Cmd click took the
/// anchor out of the selection, and where the anchor cannot be selected. A Shift click after it selects from the anchor.
#[trial]
fn shift_cmd_keeps_an_anchor_that_is_clicked_or_not_selected() {
    const PLAIN: Modifiers = Modifiers::NONE;
    const SHIFT: Modifiers = Modifiers::SHIFT;
    const CMD: Modifiers = Modifiers::COMMAND;
    let both = CMD | SHIFT;
    // (case, clicks of which the last is the Shift+Cmd click, the rows it leaves selected, the row of the Shift click
    // after it, the rows that one selects)
    type Case<'a> = (&'a str, &'a [(usize, Modifiers)], &'a [usize], usize, &'a [usize]);
    let cases: [Case<'_>; 5] = [
        ("the anchor, the only selected row", &[(1, PLAIN), (1, both)], &[1], 3, &[1, 2, 3]),
        ("the anchor of three rows", &[(1, PLAIN), (3, both), (1, both)], &[1, 2, 3], 0, &[0, 1]),
        ("an anchor that was taken out", &[(1, PLAIN), (4, CMD), (4, CMD), (4, both)], &[1, 4], 5, &[4, 5]),
        ("a row above an anchor that was taken out", &[(1, PLAIN), (4, CMD), (4, CMD), (2, both)], &[1, 2, 3, 4], 5, &[4, 5]),
        ("a row below an anchor that was taken out", &[(5, PLAIN), (1, CMD), (1, CMD), (3, both)], &[1, 2, 3, 5], 0, &[0, 1]),
    ];
    for (case, clicks, added, next, ranged) in cases {
        let mut clicks = clicks.to_vec();
        clicks.push((next, SHIFT));
        let (selected, _) = selected_by(Selection::default(), None, &[], &clicks);
        assert_eq!(selected[clicks.len() - 2], added, "Shift+Cmd on {case}");
        assert_eq!(selected[clicks.len() - 1], ranged, "a Shift click after Shift+Cmd on {case}");
    }

    let (_, changes) = selected_by(Selection::default(), None, &[], &[(1, PLAIN), (3, both), (1, both)]);
    assert_eq!(changes, 0, "a click that leaves the selection as it was reports no change");

    // The first row is the anchor and cannot be selected: the range starts at the row after it.
    let start = Selection::new(vec![5], Some(0), Some(0));
    let (selected, _) = selected_by(start, None, &[0], &[(2, both), (3, SHIFT)]);
    assert_eq!(selected, vec![vec![1, 2, 5], vec![1, 2, 3]], "the selectable row nearest to the anchor takes its place");

    // The second row is the anchor and cannot be selected, and the clicked row is the only other one of the range.
    let start = Selection::new(vec![2, 5], Some(5), Some(1));
    let (selected, _) = selected_by(start, None, &[1], &[(2, both), (0, SHIFT)]);
    assert_eq!(selected, vec![vec![2, 5], vec![0, 2]], "a clicked row that is selected already takes the anchor's place");
}

/// With nothing picked and no anchor, a range that Shift+Cmd adds starts at the current item, which becomes the anchor.
#[trial]
fn shift_cmd_with_nothing_picked_starts_at_the_current_item() {
    // The third row is the current item. (the row of the Shift+Cmd click, the rows it selects, the row of the Shift click
    // after it, the rows that one selects)
    let cases: [(usize, &[usize], usize, &[usize]); 3] = [(4, &[2, 3, 4], 0, &[0, 1, 2]), (0, &[0, 1, 2], 4, &[2, 3, 4]), (2, &[2], 4, &[2, 3, 4])];
    for (row, added, next, ranged) in cases {
        let clicks = [(row, Modifiers::COMMAND | Modifiers::SHIFT), (next, Modifiers::SHIFT)];
        let (selected, _) = selected_by(Selection::default(), Some(2), &[], &clicks);
        assert_eq!(selected, [added, ranged], "Shift+Cmd on row {row}, then Shift on row {next}");
    }
}

/// Cmd/Ctrl on a click toggles that one row: it joins a multi-selection and leaves it again, and the other rows stay.
#[trial]
fn cmd_click_toggles_one_row_in_and_out_of_a_multi_selection() {
    let words = Words::flat(&labels());
    let seen = Seen::default();
    let selection = RefCell::new(Selection::<usize>::default());
    let rects = RefCell::new(vec![Rect::NOTHING; labels().len()]);
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        let mut held = selection.borrow().clone();
        in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
            let list = List::new(SelectMode::Multi).id_salt("list").selection(Bind::bound(&mut held));
            seen.take(list.show_items(ui, &words, &mut |key, cx| {
                rects.borrow_mut()[*key] = cx.rect;
                Row::new()
            }));
        });
        *selection.borrow_mut() = held;
    };
    let sorted = || {
        let mut items = selection.borrow().items.clone();
        items.sort_unstable();
        items
    };
    frames.idle(3, &mut show);
    let at = |row: usize| rects.borrow()[row].center();
    click_with(&mut frames, at(1), Modifiers::NONE, &mut show);
    assert_eq!(sorted(), vec![1], "a plain click selects the row");
    click_with(&mut frames, at(3), Modifiers::COMMAND, &mut show);
    assert_eq!(sorted(), vec![1, 3], "Cmd adds the row and keeps the other");
    // Past the double-click time, so the next press on row 1 is a click of its own.
    frames.advance(1.0);
    click_with(&mut frames, at(1), Modifiers::COMMAND, &mut show);
    assert_eq!(sorted(), vec![3], "Cmd on a selected row takes only that row out");
}

/// The context-menu key and Shift+F10 ask for the menu of the lead row, which need not be selected, and leave the
/// selection as it is.
#[trial]
fn the_menu_key_asks_for_the_lead_rows_menu_and_keeps_the_selection() {
    let words = Words::flat(&labels());
    let seen = Seen::default();
    let selection = RefCell::new(Selection::<usize>::single(0));
    let mut frames = Frames::new();
    // The Menu key is a PC key: macOS keyboards have none, and Shift+F10 stands in there.
    craft_ui::testing::windows::set_os(&frames.ctx, craft_host::target::Os::Linux);
    let mut show = |ui: &mut Ui| {
        let mut held = selection.borrow().clone();
        show_words(ui, List::new(SelectMode::Multi).selection(Bind::bound(&mut held)), &words, &seen);
        *selection.borrow_mut() = held;
    };
    frames.idle(2, &mut show);
    focus_list(&mut frames, &seen, &mut show);
    press(&mut frames, Key::ArrowDown, Modifiers::COMMAND, &mut show);
    let lead = *seen.leads().last().expect("the lead moved");
    assert!(!selection.borrow().contains(&lead), "the lead stands on an unselected row");
    for (key, mods) in [(Key::Menu, Modifiers::NONE), (Key::F10, Modifiers::SHIFT)] {
        seen.events.borrow_mut().clear();
        press(&mut frames, key, mods, &mut show);
        let menus: Vec<usize> = seen
            .events
            .borrow()
            .iter()
            .filter_map(|event| if let CollectionEvent::ContextMenu(request) = event { Some(request.key) } else { None })
            .collect();
        assert_eq!(menus, vec![lead], "{key:?} asks for the lead row's menu once");
        assert!(seen.selections().is_empty(), "{key:?} reports no selection change");
        assert_eq!(selection.borrow().items, vec![0], "{key:?} leaves the selection");
    }
}

/// Copy on a collection that copies its rows puts the selected rows' text on the clipboard, one row per line in display
/// order whatever order they were picked in. With nothing selected Copy is inactive: it resolves disabled and copies
/// nothing.
#[trial]
fn a_copy_puts_the_selected_rows_text_on_the_clipboard_in_display_order_and_is_inactive_without_a_selection() {
    use super::table::Table;
    use craft_ui::contract::CollectionProps;
    use craft_ui::runtime::commands::{EditCommands, resolve};
    let words = Words::flat(&labels());
    let seen = Seen::default();
    let rects = RefCell::new(vec![Rect::NOTHING; labels().len()]);
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
            let items = CollectionProps::new().select(SelectMode::Multi).copy_rows(true);
            seen.take(Table::new(items).id_salt("list").show_items(ui, &words, &mut |key, cx| {
                rects.borrow_mut()[*key] = cx.rect;
                Row::new()
            }));
        });
    };
    frames.idle(3, &mut show);
    focus_list(&mut frames, &seen, &mut show);
    assert!(!resolve(&frames.ctx, EditCommands::Copy).enabled, "with nothing selected Copy resolves disabled");
    frames.frame(vec![Event::Copy], &mut show);
    assert!(frames.copied().is_empty(), "a Copy with nothing selected writes nothing: {:?}", frames.copied());

    let at = |row: usize| rects.borrow()[row].center();
    click_with(&mut frames, at(3), Modifiers::NONE, &mut show);
    click_with(&mut frames, at(1), Modifiers::COMMAND, &mut show);
    frames.idle(1, &mut show);
    assert!(resolve(&frames.ctx, EditCommands::Copy).enabled, "with rows selected Copy resolves enabled");
    frames.frame(vec![Event::Copy], &mut show);
    let lines = labels();
    assert_eq!(frames.copied(), [format!("{}\n{}", lines[1], lines[3])], "the picked rows, one per line, in display order");
}

/// Command-click toggles one row while a plain click replaces the selection.
#[trial]
fn a_command_click_toggles_and_a_plain_click_replaces() {
    let words = Words::flat(&labels());
    let selection = RefCell::new(Selection::<usize>::default());
    let rects = RefCell::new(vec![Rect::NOTHING; 6]);
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        let mut held = selection.borrow().clone();
        in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
            List::new(SelectMode::Multi).id_salt("list").selection(Bind::bound(&mut held)).show_items(ui, &words, &mut |key, cx| {
                rects.borrow_mut()[*key] = cx.rect;
                Row::new()
            });
        });
        *selection.borrow_mut() = held;
    };
    frames.idle(3, &mut show);
    let at = |row: usize| rects.borrow()[row].center();
    click_with(&mut frames, at(0), Modifiers::NONE, &mut show);
    click_with(&mut frames, at(2), Modifiers::COMMAND, &mut show);
    assert!(selection.borrow().items.contains(&0) && selection.borrow().items.contains(&2));
    frames.idle(60, &mut show);
    click_with(&mut frames, at(2), Modifiers::COMMAND, &mut show);
    assert_eq!(selection.borrow().items, vec![0]);
    click_with(&mut frames, at(1), Modifiers::NONE, &mut show);
    assert_eq!(selection.borrow().items, vec![1]);
}

/// The selection after a click on row 1 of a list of `source` shown in `direction`, two points inside the list's end
/// edge (its left edge under right-to-left): where the scroll bar's track lies while it shows.
fn click_at_row_end(source: &dyn ItemSource<usize>, direction: Direction) -> Vec<usize> {
    let selection = RefCell::new(Selection::<usize>::default());
    let (list, row) = (Cell::new(Rect::NOTHING), Cell::new(Rect::NOTHING));
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        let mut held = selection.borrow().clone();
        with_env(
            ui,
            |o| o.direction = Some(direction),
            |ui| {
                in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
                    let list_out =
                        List::new(SelectMode::Single).id_salt("list").selection(Bind::bound(&mut held)).show_items(ui, source, &mut |key, cx| {
                            if *key == 1 {
                                row.set(cx.rect);
                            }
                            Row::new()
                        });
                    list.set(list_out.response.rect);
                });
            },
        );
        *selection.borrow_mut() = held;
    };
    frames.idle(3, &mut show);
    let edge = list.get();
    let x = if matches!(direction, Direction::Rtl) { edge.min.x + 2.0 } else { edge.max.x - 2.0 };
    pointer::click(&mut frames, Pos2::new(x, row.get().center().y), &mut show);
    selection.into_inner().items
}

/// Rows that all fit show no scroll bar, so a click at the list's end edge picks the row there; once the rows run past
/// the view the bar's track along that edge takes the click.
#[trial]
fn a_click_at_the_end_edge_of_a_row_picks_it_while_the_rows_fit() {
    let words = Words::flat(&labels());
    for direction in [Direction::Ltr, Direction::Rtl] {
        assert_eq!(click_at_row_end(&words, direction), vec![1], "{direction:?}: no bar shows, so the row takes the click");
    }
    assert!(click_at_row_end(&Count(ROWS), Direction::Ltr).is_empty(), "the bar shows, so its track takes the click");
}

/// A context request retains a selected group, but selects an unselected row before asking for its menu.
#[trial]
fn a_menu_on_a_selected_row_keeps_the_selection() {
    let words = Words::flat(&labels());
    let selection = RefCell::new(Selection::<usize>::default());
    let rects = RefCell::new(vec![Rect::NOTHING; 6]);
    let seen = Seen::default();
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        let mut held = selection.borrow().clone();
        in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
            seen.take(List::new(SelectMode::Multi).id_salt("list").selection(Bind::bound(&mut held)).show_items(ui, &words, &mut |key, cx| {
                rects.borrow_mut()[*key] = cx.rect;
                Row::new()
            }));
        });
        *selection.borrow_mut() = held;
    };
    frames.idle(3, &mut show);
    let at = |row: usize| rects.borrow()[row].center();
    click_with(&mut frames, at(0), Modifiers::NONE, &mut show);
    click_with(&mut frames, at(2), Modifiers::COMMAND, &mut show);
    for (row, expected) in [(0, vec![0, 2]), (1, vec![1])] {
        seen.events.borrow_mut().clear();
        let point = at(row);
        frames.frame(vec![pointer::moved(point)], &mut show);
        frames.frame(vec![pointer::secondary(point, true)], &mut show);
        frames.frame(vec![pointer::secondary(point, false)], &mut show);
        assert!(seen.events.borrow().iter().any(|event| matches!(event, CollectionEvent::ContextMenu(request) if request.key == row)));
        let mut selected = selection.borrow().items.clone();
        selected.sort_unstable();
        assert_eq!(selected, expected);
    }
}

/// A secondary click asks for the menu of the row under its release, and opens it there, also when the pointer goes on to
/// another row or out of the list, or the primary button goes up elsewhere, in the pass of the release. It is a click on
/// that row only where the press went down on the same one.
#[trial]
fn a_secondary_click_names_the_row_under_its_release() {
    let words = Words::flat(&labels());
    let rects = RefCell::new(vec![Rect::NOTHING; 6]);
    let seen = Seen::default();
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
            seen.take(List::new(SelectMode::Multi).id_salt("list").show_items(ui, &words, &mut |key, cx| {
                rects.borrow_mut()[*key] = cx.rect;
                Row::new()
            }));
        });
    };
    frames.idle(3, &mut show);
    let row = |at: usize| rects.borrow()[at];
    let (end_of_1, start_of_2) = (row(1).center_bottom() - Vec2::Y, row(2).center_top() + Vec2::Y);
    let far = row(4).center();
    let outside = ORIGIN + Vec2::new(20.0, VIEW.y + 60.0);
    for (pressed, released, then, key, click) in [
        (end_of_1, end_of_1, pointer::moved(start_of_2), 1, true),
        (end_of_1, end_of_1, pointer::moved(far), 1, true),
        (end_of_1, end_of_1, pointer::moved(outside), 1, true),
        (end_of_1, end_of_1, pointer::release(far), 1, true),
        (end_of_1, start_of_2, pointer::moved(start_of_2), 2, false),
        (end_of_1, start_of_2, pointer::moved(far), 2, false),
    ] {
        frames.advance(1.0);
        frames.frame(vec![pointer::moved(pressed)], &mut show);
        frames.frame(vec![pointer::secondary(pressed, true)], &mut show);
        seen.events.borrow_mut().clear();
        frames.frame(vec![pointer::secondary(released, false), then.clone()], &mut show);
        let menus: Vec<_> =
            seen.events
                .borrow()
                .iter()
                .filter_map(|event| {
                    if let CollectionEvent::ContextMenu(request) = event { Some((request.key, request.click, request.pointer)) } else { None }
                })
                .collect();
        assert_eq!(menus, [(key, click, Some(released))], "pressed {pressed:?}, released {released:?}, then {then:?}");
    }
}

/// A list that names Delete, the rename key and Enter as its hover keys takes them over its rows while another list
/// has the focus; one that names Delete only leaves the rename key and Enter to the focused list.
#[trial]
fn a_hovered_list_takes_the_item_keys_it_names_while_another_list_has_focus() {
    use craft_ui::contract::HoverKeys;
    for named in [HoverKeys::ALL, HoverKeys::DELETE] {
        let words = Words::flat(&labels());
        let (hovered, focused) = (Seen::default(), Seen::default());
        let selection = RefCell::new(Selection::<usize>::default());
        let mut frames = Frames::new();
        let mut show = |ui: &mut Ui| {
            let mut held = selection.borrow().clone();
            in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
                let list = List::new(SelectMode::Single).hover_keys(named).selection(Bind::bound(&mut held));
                hovered.take(list.id_salt("hovered").show_items(ui, &words, &mut |_, _| Row::new()));
            });
            *selection.borrow_mut() = held;
            in_region(ui, Rect::from_min_size(ORIGIN + Vec2::new(VIEW.x + 20.0, 0.0), VIEW), |ui| {
                focused.take(List::new(SelectMode::Single).id_salt("focused").show_items(ui, &words, &mut |_, _| Row::new()));
            });
        };
        frames.idle(2, &mut show);
        let row = hovered.rect.get().left_top() + Vec2::new(20.0, ROW_H * 1.5);
        pointer::click(&mut frames, row, &mut show);
        assert_eq!(selection.borrow().items, vec![1], "the press picks the row");
        // A press on the other list's row gives it the focus and a lead of its own.
        pointer::click(&mut frames, focused.rect.get().left_top() + Vec2::new(20.0, ROW_H * 0.5), &mut show);
        frames.frame(vec![pointer::moved(row)], &mut show);
        frames.idle(1, &mut show);
        hovered.events.borrow_mut().clear();
        focused.events.borrow_mut().clear();
        for key in [Key::Delete, Key::Enter, Key::F2] {
            press(&mut frames, key, Modifiers::NONE, &mut show);
        }
        let events = hovered.events.borrow();
        let deleted = events.iter().any(|event| matches!(event, CollectionEvent::Delete(keys) if *keys == [1]));
        let activated = events.iter().any(|event| matches!(event, CollectionEvent::Activate(1)));
        let renamed = events.iter().any(|event| matches!(event, CollectionEvent::Rename(_)));
        assert!(deleted, "{named:?}: Delete over the list deletes its pick");
        assert_eq!((activated, renamed), (named.activate, named.rename), "{named:?}: Enter and F2 over the list act on its lead only where named");
        let focused_activated = focused.events.borrow().iter().any(|event| matches!(event, CollectionEvent::Activate(_)));
        assert_eq!(focused_activated, !named.activate, "{named:?}: an Enter the hovered list does not name stays the focused list's");
    }
}

/// A press the focused list takes as a move or a stacking move is gone from egui's input, where the app reads its
/// own shortcuts: one press, one action. A chord the list does not take still reaches the app.
#[trial]
fn keys_the_list_takes_do_not_reach_the_app() {
    let words = Words::flat(&labels());
    let seen = Seen::default();
    let selection = RefCell::new(Selection::<usize>::default());
    // Every key the app could read in a frame, before the list runs: a press event or a key held down.
    let app_saw = RefCell::new(Vec::<Key>::new());
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        ui.input(|input| {
            let mut saw = app_saw.borrow_mut();
            saw.extend(input.events.iter().filter_map(|event| match event {
                Event::Key { key, pressed: true, .. } => Some(*key),
                _ => None,
            }));
            saw.extend(input.keys_down.iter().copied());
        });
        let mut held = selection.borrow().clone();
        let list = List::new(SelectMode::Multi).reorder().selection(Bind::bound(&mut held));
        show_words(ui, list, &words, &seen);
        *selection.borrow_mut() = held;
    };
    frames.idle(2, &mut show);
    focus_list(&mut frames, &seen, &mut show);
    let holds = |key| keys::focus_holds(&frames.ctx, Chord::new(Mods::CMD, key));
    assert!(holds(craft_keymap::Key::CloseBracket), "the focused list names Cmd+] as its own");
    assert!(!holds(craft_keymap::Key::E), "and leaves Cmd+E to the app");
    press(&mut frames, Key::ArrowDown, Modifiers::NONE, &mut show);
    press(&mut frames, Key::ArrowDown, Modifiers::NONE, &mut show);
    let reorders = |seen: &Seen| seen.events.borrow_mut().drain(..).filter(|event| matches!(event, CollectionEvent::Reorder(_))).count();
    reorders(&seen);
    assert!(selection.borrow().contains(&1), "the arrows moved the selection");
    assert!(!app_saw.borrow().contains(&Key::ArrowDown), "the app reads no arrow the list took");
    press(&mut frames, Key::CloseBracket, Modifiers::COMMAND, &mut show);
    assert_eq!(reorders(&seen), 1, "Cmd+] moves the row once");
    assert!(!app_saw.borrow().contains(&Key::CloseBracket), "the app reads no Cmd+] the list took");
    press(&mut frames, Key::E, Modifiers::COMMAND, &mut show);
    assert!(app_saw.borrow().contains(&Key::E), "a chord the list leaves reaches the app");
}

const LIST_DELETE_CHORDS: &[Chord] = &[Chord::new(Mods::NONE, craft_keymap::Key::Delete)];
const LIST_BACKSPACE_CHORDS: &[Chord] = &[Chord::new(Mods::NONE, craft_keymap::Key::Backspace)];

#[trial]
fn a_hovered_list_takes_delete_before_an_unfocused_canvas_claim() {
    hovered_list_takes_delete_key_before_unfocused_canvas_claim(Key::Delete, LIST_DELETE_CHORDS[0]);
}

#[trial]
fn a_hovered_list_takes_backspace_before_an_unfocused_canvas_claim() {
    hovered_list_takes_delete_key_before_unfocused_canvas_claim(Key::Backspace, LIST_BACKSPACE_CHORDS[0]);
}

fn hovered_list_takes_delete_key_before_unfocused_canvas_claim(key: Key, chord: Chord) {
    use craft_ui::contract::HoverKeys;
    use craft_ui::runtime::focus::KeyUse;
    use craft_ui::testing::focus::{Stop, claim, register_stop, take_claimed};
    let words = Words::flat(&labels());
    let seen = Seen::default();
    let selection = RefCell::new(Selection::<usize>::single(1));
    let canvas = Id::unique("document canvas");
    let canvas_rect = Rect::from_min_size(ORIGIN + Vec2::new(VIEW.x + 20.0, 0.0), VIEW);
    let canvas_took_delete = Cell::new(false);
    let mut show = |ui: &mut Ui| {
        ui.interact(canvas_rect, canvas, Sense::click());
        register_stop(ui.ctx(), Stop::new(canvas, KeyUse::CANVAS));
        claim(ui.ctx(), canvas, chord);
        if take_claimed(ui.ctx(), canvas, chord) {
            canvas_took_delete.set(true);
        }
        let mut held = selection.borrow().clone();
        let list = List::new(SelectMode::Single).hover_keys(HoverKeys::DELETE).selection(Bind::bound(&mut held));
        show_words(ui, list, &words, &seen);
        *selection.borrow_mut() = held;
    };
    let mut frames = Frames::new();
    frames.idle(2, &mut show);
    let row = seen.rect.get().left_top() + Vec2::new(20.0, ROW_H * 1.5);
    frames.frame(vec![pointer::moved(row)], &mut show);
    frames.idle(2, &mut show);
    assert!(craft_ui::runtime::focus::focused_rec(&frames.ctx).is_none());
    seen.events.borrow_mut().clear();
    press(&mut frames, key, Modifiers::NONE, &mut show);
    assert!(seen.events.borrow().iter().any(|event| matches!(event, CollectionEvent::Delete(keys) if *keys == [1])));

    assert!(!canvas_took_delete.get(), "the fallback canvas does not also delete");

    request(&frames.ctx, FocusTarget::Id(canvas));
    frames.idle(2, &mut show);
    assert_eq!(craft_ui::runtime::focus::focused_rec(&frames.ctx).map(|rec| rec.stop.id), Some(canvas));
    seen.events.borrow_mut().clear();
    press(&mut frames, key, Modifiers::NONE, &mut show);
    assert!(!seen.events.borrow().iter().any(|event| matches!(event, CollectionEvent::Delete(_))), "explicit canvas focus keeps its claimed key");
    assert!(canvas_took_delete.get(), "the focused canvas receives its claim");
}

#[trial]
fn a_hovered_list_takes_delete_before_a_declared_canvas_claim() {
    hovered_list_takes_delete_key_before_declared_canvas_claim(Key::Delete, LIST_DELETE_CHORDS);
}

#[trial]
fn a_hovered_list_takes_backspace_before_a_declared_canvas_claim() {
    hovered_list_takes_delete_key_before_declared_canvas_claim(Key::Backspace, LIST_BACKSPACE_CHORDS);
}

fn hovered_list_takes_delete_key_before_declared_canvas_claim(key: Key, claims: &'static [Chord]) {
    use craft_ui::contract::HoverKeys;
    use craft_ui::runtime::focus::KeyUse;
    use craft_ui::testing::focus::{Stop, register_stop, take_claimed};
    let chord = claims[0];
    let words = Words::flat(&labels());
    let seen = Seen::default();
    let selection = RefCell::new(Selection::<usize>::single(1));
    let canvas = Id::unique("declaring canvas");
    let canvas_rect = Rect::from_min_size(ORIGIN + Vec2::new(VIEW.x + 20.0, 0.0), VIEW);
    let canvas_took_delete = Cell::new(false);
    let mut show = |ui: &mut Ui| {
        ui.interact(canvas_rect, canvas, Sense::click());
        register_stop(ui.ctx(), Stop::new(canvas, KeyUse::CANVAS.with_claims(claims)));
        if take_claimed(ui.ctx(), canvas, chord) {
            canvas_took_delete.set(true);
        }
        let mut held = selection.borrow().clone();
        let list = List::new(SelectMode::Single).hover_keys(HoverKeys::DELETE).selection(Bind::bound(&mut held));
        show_words(ui, list, &words, &seen);
        *selection.borrow_mut() = held;
    };
    let mut frames = Frames::new();
    frames.idle(2, &mut show);
    let row = seen.rect.get().left_top() + Vec2::new(20.0, ROW_H * 1.5);
    frames.frame(vec![pointer::moved(row)], &mut show);
    frames.idle(2, &mut show);
    assert!(craft_ui::runtime::focus::focused_rec(&frames.ctx).is_none());
    seen.events.borrow_mut().clear();
    press(&mut frames, key, Modifiers::NONE, &mut show);
    assert!(seen.events.borrow().iter().any(|event| matches!(event, CollectionEvent::Delete(keys) if *keys == [1])));
    assert!(!canvas_took_delete.get(), "a canvas that only declares the key does not also delete");
}

#[trial]
fn a_host_canvas_declaring_delete_keeps_it_under_a_hovered_list() {
    host_canvas_declaring_delete_key_keeps_it_under_hovered_list(Key::Delete, LIST_DELETE_CHORDS);
}

#[trial]
fn a_host_canvas_declaring_backspace_keeps_it_under_a_hovered_list() {
    host_canvas_declaring_delete_key_keeps_it_under_hovered_list(Key::Backspace, LIST_BACKSPACE_CHORDS);
}

fn host_canvas_declaring_delete_key_keeps_it_under_hovered_list(key: Key, claims: &'static [Chord]) {
    use craft_ui::contract::HoverKeys;
    use craft_ui::runtime::focus::{KeyUse, host_canvas};
    let words = Words::flat(&labels());
    let seen = Seen::default();
    let selection = RefCell::new(Selection::<usize>::single(1));
    let canvas = Id::unique("host canvas");
    let canvas_rect = Rect::from_min_size(ORIGIN + Vec2::new(VIEW.x + 20.0, 0.0), VIEW);
    let host_saw_delete = Cell::new(false);
    let mut show = |ui: &mut Ui| {
        ui.interact(canvas_rect, canvas, Sense::click());
        host_canvas(ui.ctx(), canvas, KeyUse::CANVAS.with_claims(claims));
        if ui.input(|input| input.key_pressed(key)) {
            host_saw_delete.set(true);
        }
        let mut held = selection.borrow().clone();
        let list = List::new(SelectMode::Single).hover_keys(HoverKeys::DELETE).selection(Bind::bound(&mut held));
        show_words(ui, list, &words, &seen);
        *selection.borrow_mut() = held;
    };
    let mut frames = Frames::new();
    frames.idle(2, &mut show);
    let row = seen.rect.get().left_top() + Vec2::new(20.0, ROW_H * 1.5);
    frames.frame(vec![pointer::moved(row)], &mut show);
    frames.idle(2, &mut show);
    seen.events.borrow_mut().clear();
    press(&mut frames, key, Modifiers::NONE, &mut show);
    assert!(!seen.events.borrow().iter().any(|event| matches!(event, CollectionEvent::Delete(_))), "the list leaves the host's key");
    assert!(host_saw_delete.get(), "the host canvas reads its declared key from egui");
}
