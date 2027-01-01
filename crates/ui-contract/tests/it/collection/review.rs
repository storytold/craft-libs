//! The item step under the layers around it: a multiple selection dragged as one, a row outside it dragged alone, and
//! a press that shares its frame with a wheel scroll, and the host's lead requests.

use super::kit::{Count, Dismissed, List, ROW_H, Row};
use craft_behavior::{DisplayOrder, ItemSource, Selection, SpanLayout};
use craft_ui::contract::{
    Bind, BindMut, Collection, CollectionEvent, CollectionProps, CollectionResponse, Common, Component, ContainerProps, Cx, DragScope, DragSelection,
    PendingDrop, Props as _, ReorderRule, Role, SelectMode, ShowCollection as _,
};
use craft_ui::style::StyleCx;
use craft_ui::testing::layout::in_region;
use craft_ui::testing::{Frames, input, pointer, trial};
use craft_ui_test_kit::contract::PlainStyle;
use egui::{Key, Modifiers, Pos2, Rect, Ui, Vec2};
use std::cell::{Cell, RefCell};

const VIEW: Vec2 = Vec2::new(300.0, 200.0);
const ORIGIN: Pos2 = Pos2::new(10.0, 10.0);

/// A tree collection with caller-owned policies and selection, driven through the shared item step.
#[derive(craft_ui::contract::Component)]
#[component(collection, unregistered)]
pub(super) struct PolicyList<'a> {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
    items: CollectionProps,
    selection: Bind<'a, Selection<usize>>,
}

impl<'a> PolicyList<'a> {
    /// A collection whose policy and selection belong to the trial.
    pub(super) fn new(items: CollectionProps, selection: Bind<'a, Selection<usize>>) -> Self {
        Self { common: Common::new(), props: ContainerProps::new().sizing(craft_ui::contract::Sizing::Fill), items, selection }
    }
}

impl Component for PolicyList<'_> {
    const ROLE: Role = Role::LIST;
    type Style = PlainStyle;
    type Output = CollectionResponse<usize, Dismissed>;

    fn style(_: &StyleCx<'_>, _: PolicyListStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn finish(self, mut cx: Cx<'_, Self>) -> Self::Output {
        cx.collection_response()
    }
}

impl Collection for PolicyList<'_> {
    type Key = usize;
    type ItemLayout = SpanLayout;
    type Selection = Selection<usize>;
    type Item<'r> = Row;
    type ItemEvent = Dismissed;

    fn items(&self) -> &CollectionProps {
        &self.items
    }

    fn selection(&mut self) -> Option<BindMut<'_, Selection<usize>>> {
        Some(self.selection.reborrow())
    }

    fn item_layout(&self, source: &dyn ItemSource<usize>, width: f32, _: &StyleCx<'_>) -> SpanLayout {
        SpanLayout::new(source, width, ROW_H).tree()
    }
}

/// A collection that asks its lead to move to `lead`, driven through the shared item step.
#[derive(craft_ui::contract::Component)]
#[component(collection, unregistered)]
struct LeadToList<'a> {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
    items: CollectionProps,
    selection: Bind<'a, Selection<usize>>,
    lead: Option<usize>,
}

impl<'a> LeadToList<'a> {
    /// A collection whose policy, selection and lead request belong to the trial.
    fn new(items: CollectionProps, selection: Bind<'a, Selection<usize>>, lead: Option<usize>) -> Self {
        Self { common: Common::new(), props: ContainerProps::new().sizing(craft_ui::contract::Sizing::Fill), items, selection, lead }
    }
}

impl Component for LeadToList<'_> {
    const ROLE: Role = Role::LIST;
    type Style = PlainStyle;
    type Output = CollectionResponse<usize, Dismissed>;

    fn style(_: &StyleCx<'_>, _: LeadToListStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn finish(self, mut cx: Cx<'_, Self>) -> Self::Output {
        cx.collection_response()
    }
}

impl Collection for LeadToList<'_> {
    type Key = usize;
    type ItemLayout = SpanLayout;
    type Selection = Selection<usize>;
    type Item<'r> = Row;
    type ItemEvent = Dismissed;

    fn items(&self) -> &CollectionProps {
        &self.items
    }

    fn selection(&mut self) -> Option<BindMut<'_, Selection<usize>>> {
        Some(self.selection.reborrow())
    }

    fn lead_to(&self) -> Option<&usize> {
        self.lead.as_ref()
    }

    fn item_layout(&self, source: &dyn ItemSource<usize>, width: f32, _: &StyleCx<'_>) -> SpanLayout {
        SpanLayout::new(source, width, ROW_H)
    }
}

/// `len` rows, some of them disabled and some section headers.
struct Marked {
    len: usize,
    disabled: Vec<usize>,
    headers: Vec<usize>,
}

impl DisplayOrder<usize> for Marked {
    fn len(&self) -> usize {
        self.len
    }

    fn key(&self, at: usize) -> usize {
        at
    }

    fn index_of(&self, key: &usize) -> Option<usize> {
        (*key < self.len).then_some(*key)
    }

    fn is_section(&self, at: usize) -> bool {
        self.headers.contains(&at)
    }

    fn enabled(&self, at: usize) -> bool {
        !self.disabled.contains(&at)
    }
}

impl ItemSource<usize> for Marked {}

/// What a list reported and where its rows were.
#[derive(Default)]
struct Run {
    events: RefCell<Vec<CollectionEvent<usize, Dismissed>>>,
    rows: RefCell<Vec<(usize, Rect)>>,
}

impl Run {
    fn take(&self, out: CollectionResponse<usize, Dismissed>) {
        self.events.borrow_mut().extend(out.events);
    }

    fn note(&self, key: usize, rect: Rect) {
        let mut rows = self.rows.borrow_mut();
        rows.retain(|(held, _)| *held != key);
        rows.push((key, rect));
    }

    fn row(&self, key: usize) -> Rect {
        self.rows.borrow().iter().find(|(held, _)| *held == key).map(|(_, rect)| *rect).expect("the row was shown")
    }

    fn leads(&self) -> Vec<usize> {
        self.events.borrow().iter().filter_map(|event| if let CollectionEvent::LeadMoved { key, .. } = event { Some(*key) } else { None }).collect()
    }

    fn activated(&self) -> Vec<usize> {
        self.events.borrow().iter().filter_map(|event| if let CollectionEvent::Activate(key) = event { Some(*key) } else { None }).collect()
    }
}

/// Dragging one row of a selected range moves the whole range, and the event names every moved row.
#[trial]
fn dragging_a_selected_range_reorders_every_row_of_it() {
    let words = Count(8);
    let (run, selection) = (Run::default(), RefCell::new(Selection::new(vec![1, 2], Some(2), Some(1))));
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
            let mut held = selection.borrow().clone();
            let out =
                List::new(SelectMode::Multi).reorder().selection(Bind::bound(&mut held)).id_salt("list").show_items(ui, &words, &mut |key, cx| {
                    run.note(*key, cx.rect);
                    Row::new()
                });
            *selection.borrow_mut() = held;
            run.take(out);
        });
    };
    frames.idle(3, &mut show);
    let (from, below) = (run.row(1).center(), run.row(4));
    let target = Pos2::new(from.x, below.max.y - 1.0);
    frames.frame(vec![pointer::moved(from)], &mut show);
    frames.frame(vec![pointer::press(from)], &mut show);
    for step in 1..=4 {
        frames.frame(vec![pointer::moved(from + (target - from) * (step as f32 / 4.0))], &mut show);
    }
    frames.frame(vec![pointer::release(target)], &mut show);
    frames.idle(2, &mut show);
    let moves: Vec<(Vec<usize>, usize)> = run
        .events
        .borrow()
        .iter()
        .filter_map(|event| if let CollectionEvent::Reorder(edit) = event { edit.value().map(|moved| (moved.keys.clone(), moved.to)) } else { None })
        .collect();
    assert_eq!(moves, [(vec![1, 2], 3)], "rows 1 and 2 land together before the row that followed row 4");
    assert_eq!(selection.borrow().items, [1, 2], "the press on a selected row kept the range for the drag");
}

/// The second click of a double click on a row of a multiple selection leaves the selection as the first click left it. A
/// click that follows one on another list, which stood in the same place, is a first click and narrows the selection to
/// its row.
#[trial]
fn a_click_that_follows_one_on_another_list_narrows_the_selection() {
    let (run, selection) = (Run::default(), RefCell::new(Selection::new(vec![1, 2], Some(2), Some(1))));
    let other = Cell::new(true);
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
            if other.get() {
                let _ = List::new(SelectMode::None).id_salt("other").show_items(ui, &Count(8), &mut |key, cx| {
                    run.note(*key, cx.rect);
                    Row::new()
                });
                return;
            }
            let mut held = selection.borrow().clone();
            let _ = List::new(SelectMode::Multi).selection(Bind::bound(&mut held)).id_salt("list").show_items(ui, &Count(8), &mut |_, _| Row::new());
            *selection.borrow_mut() = held;
        });
    };
    frames.idle(3, &mut show);
    let at = run.row(1).center();
    pointer::click(&mut frames, at, &mut show);
    other.set(false);
    frames.idle(1, &mut show);
    assert_eq!(selection.borrow().items, [1, 2], "premise: both rows are selected");
    pointer::click(&mut frames, at, &mut show);
    assert_eq!(selection.borrow().items, [1], "the first click on the list narrows the selection to its row");
}

/// A double click on a disabled row is no double click on the empty space, and a click on that row right before one on the
/// empty space below it is not the first click of one there.
#[trial]
fn a_click_on_a_disabled_row_is_none_on_the_empty_space() {
    let rows = Marked { len: 2, disabled: vec![1], headers: Vec::new() };
    let run = Run::default();
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
            run.take(List::new(SelectMode::Multi).id_salt("list").show_items(ui, &rows, &mut |key, cx| {
                run.note(*key, cx.rect);
                Row::new()
            }));
        });
    };
    frames.idle(3, &mut show);
    let edge = run.row(1).center_bottom();
    let (row, empty) = (edge - Vec2::Y, edge + Vec2::Y);
    for (at, expected) in [(row, 0), (row, 0), (empty, 0), (empty, 1)] {
        pointer::click(&mut frames, at, &mut show);
        let activated = run.events.borrow().iter().filter(|event| matches!(event, CollectionEvent::EmptyActivated { .. })).count();
        assert_eq!(activated, expected, "after the click at {at:?}, with the row's end at {edge:?}");
    }
}

/// A plain press on a row outside the selection picks it only when it ends as a click: a drag of the row carries it
/// alone and leaves the selection as it was, as the old apps picked a row on the click's release.
#[trial]
fn dragging_an_unselected_row_moves_it_alone_and_a_click_on_it_picks_it_at_the_release() {
    let words = Count(8);
    let (run, selection) = (Run::default(), RefCell::new(Selection::new(vec![1, 2], Some(2), Some(1))));
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
            let mut held = selection.borrow().clone();
            let out =
                List::new(SelectMode::Multi).reorder().selection(Bind::bound(&mut held)).id_salt("list").show_items(ui, &words, &mut |key, cx| {
                    run.note(*key, cx.rect);
                    Row::new()
                });
            *selection.borrow_mut() = held;
            run.take(out);
        });
    };
    frames.idle(3, &mut show);
    let (from, below) = (run.row(5).center(), run.row(6));
    let target = Pos2::new(from.x, below.max.y - 1.0);
    frames.frame(vec![pointer::moved(from)], &mut show);
    frames.frame(vec![pointer::press(from)], &mut show);
    assert_eq!(selection.borrow().items, [1, 2], "the press leaves the selection");
    for step in 1..=4 {
        frames.frame(vec![pointer::moved(from + (target - from) * (step as f32 / 4.0))], &mut show);
    }
    frames.frame(vec![pointer::release(target)], &mut show);
    frames.idle(2, &mut show);
    let moves: Vec<Vec<usize>> = run
        .events
        .borrow()
        .iter()
        .filter_map(|event| if let CollectionEvent::Reorder(edit) = event { edit.value().map(|moved| moved.keys.clone()) } else { None })
        .collect();
    assert_eq!(moves, [vec![5]], "the drag moves the pressed row alone");
    assert_eq!(selection.borrow().items, [1, 2], "the drag leaves the selection");

    let at = run.row(0).center();
    frames.frame(vec![pointer::moved(at)], &mut show);
    frames.frame(vec![pointer::press(at)], &mut show);
    assert_eq!(selection.borrow().items, [1, 2], "the press of a click leaves the selection");
    frames.frame(vec![pointer::release(at)], &mut show);
    frames.idle(1, &mut show);
    assert_eq!(selection.borrow().items, [0], "the click's release picks the row");
}

/// A press in the frame of a wheel scroll lands on the row the user saw under the pointer.
#[trial]
fn a_press_in_the_frame_of_a_wheel_scroll_hits_the_row_the_user_saw() {
    let words = Count(40);
    let run = Run::default();
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
            run.take(List::new(SelectMode::Single).id_salt("list").show_items(ui, &words, &mut |_, _| Row::new()));
        });
    };
    frames.idle(3, &mut show);
    let at = ORIGIN + Vec2::new(30.0, ROW_H * 2.5);
    frames.frame(vec![pointer::moved(at)], &mut show);
    frames.frame(vec![pointer::wheel(-60.0), pointer::press(at)], &mut show);
    assert_eq!(run.leads().last(), Some(&2), "the press hit row 2 as it stood before the scroll");
}

/// Selection on drag starts at the real DragStart, once even when that frame reruns; a selected row keeps its
/// selection while Grabbed restricts both the pending move and the committed payload to the pressed row.
#[trial]
fn drag_policies_select_once_at_start_and_carry_only_the_grabbed_row() {
    let (run, words) = (Run::default(), Count(8));
    let selection = RefCell::new(Selection::new(vec![1, 2], Some(2), Some(1)));
    let pending = RefCell::new(None);
    let discard = Cell::new(false);
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
            let mut selected = selection.borrow_mut();
            let props = CollectionProps::new()
                .select(SelectMode::Multi)
                .reorder(ReorderRule::new())
                .drag_selection(DragSelection::SelectUnselected)
                .drag_scope(DragScope::Grabbed);
            let out = PolicyList::new(props, Bind::bound(&mut selected)).id_salt("policies").show_items(ui, &words, &mut |key, cx| {
                run.note(*key, cx.rect);
                Row::new()
            });
            *pending.borrow_mut() = out.pending_drop.clone();
            run.take(out);
        });
        if discard.take() {
            ui.ctx().request_discard("rerun the drag-start pass");
        }
    };
    frames.idle(3, &mut show);
    let initial = selection.borrow().clone();
    let grabbed = 5;
    let from = run.row(grabbed).center();
    let to = run.row(7).center();
    frames.frame(vec![pointer::moved(from)], &mut show);
    frames.frame(vec![pointer::press(from)], &mut show);
    assert_eq!(*selection.borrow(), initial, "press alone does not select the row");
    frames.frame(vec![pointer::window_blurred()], &mut show);
    assert_eq!(*selection.borrow(), initial, "a cancelled press leaves the selection");
    frames.frame(vec![egui::Event::WindowFocused(true), pointer::release(from)], &mut show);
    frames.idle(40, &mut show);
    frames.frame(vec![pointer::moved(from), pointer::press(from)], &mut show);
    discard.set(true);
    frames.frame(vec![pointer::moved(to)], &mut show);
    assert_eq!(selection.borrow().items, vec![grabbed]);
    let picks = run.events.borrow().iter().filter(|event| matches!(event, CollectionEvent::Selection { .. })).count();
    assert_eq!(picks, 1, "one drag start emits one selection change across both passes");
    let preview = match pending.borrow().as_ref() {
        Some(PendingDrop::Reorder(moved)) => moved.clone(),
        _ => panic!("a held drag previews its move"),
    };
    frames.frame(vec![pointer::release(to)], &mut show);
    assert!(
        !run.events.borrow().iter().any(|event| matches!(event, CollectionEvent::Reorder(_))),
        "release resolves the current targets before committing"
    );
    frames.idle(1, &mut show);
    let committed = run
        .events
        .borrow()
        .iter()
        .find_map(|event| match event {
            CollectionEvent::Reorder(edit) => edit.value().cloned(),
            _ => None,
        })
        .unwrap();
    assert_eq!(preview, committed);
    assert_eq!(committed.keys, selection.borrow().items);

    *selection.borrow_mut() = initial.clone();
    let grabbed = 1;
    let from = run.row(grabbed).center();
    let landing = 6;
    let to = Pos2::new(from.x, run.row(landing).bottom() - 1.0);
    pointer::drag(&mut frames, from, to - from, &mut show);
    assert_eq!(*selection.borrow(), initial, "a selected grabbed row keeps the multiple selection");
    let events = run.events.borrow();
    let moved = events
        .iter()
        .rev()
        .find_map(|event| match event {
            CollectionEvent::Reorder(edit) => edit.value(),
            _ => None,
        })
        .unwrap();
    assert_eq!(moved.keys, vec![grabbed], "the payload carries the grabbed row rather than its selection");
    assert_eq!(moved.to, (0..=landing).filter(|key| !moved.keys.contains(key)).count(), "the destination excludes only the payload rows");
}

/// Shift+Cmd range selection carries the actual pointer modifiers so hosts can filter the range and retain addition.
#[trial]
fn adding_a_range_reports_the_press_modifiers() {
    let (run, words) = (Run::default(), Count(6));
    let selection = RefCell::new(Selection::single(1));
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
            let mut held = selection.borrow_mut();
            run.take(PolicyList::new(CollectionProps::new().select(SelectMode::Multi), Bind::bound(&mut held)).id_salt("range").show_items(
                ui,
                &words,
                &mut |key, cx| {
                    run.note(*key, cx.rect);
                    Row::new()
                },
            ));
        });
    };
    frames.idle(3, &mut show);
    frames.hold(Modifiers { shift: true, command: true, ..Modifiers::NONE });
    pointer::click(&mut frames, run.row(4).center(), &mut show);
    let events = run.events.borrow();
    let mods = events
        .iter()
        .rev()
        .find_map(|event| match event {
            CollectionEvent::Selection { mods, .. } => Some(*mods),
            _ => None,
        })
        .unwrap();
    assert!(mods.shift && mods.cmd);
    assert!(selection.borrow().items.contains(&1) && selection.borrow().items.contains(&4));
}

/// A host lead change with unchanged rows controls Enter and the next arrow, overriding the retained lead.
#[trial]
fn a_bound_keyboard_lead_follows_the_host_without_resetting_the_rows() {
    let (run, words) = (Run::default(), Count(6));
    let selected = RefCell::new(Selection::single(0));
    let host = Cell::new(Some(0));
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
            let props = CollectionProps::new().select(SelectMode::Single).keyboard_lead(host.get());
            let mut selection = selected.borrow_mut();
            let out = PolicyList::new(props, Bind::bound(&mut selection)).id_salt("lead").show_items(ui, &words, &mut |key, cx| {
                run.note(*key, cx.rect);
                Row::new()
            });
            for event in &out.events {
                if let CollectionEvent::LeadMoved { key, .. } = event {
                    host.set(Some(*key));
                }
            }
            run.take(out);
        });
    };
    frames.idle(3, &mut show);
    pointer::click(&mut frames, run.row(0).center(), &mut show);
    host.set(Some(3));
    frames.frame(vec![input::key_press(Key::Enter, Modifiers::NONE)], &mut show);
    assert!(run.events.borrow().iter().any(|event| matches!(event, CollectionEvent::Activate(key) if Some(*key) == host.get())));
    let before = host.get();
    frames.frame(vec![input::key_press(Key::ArrowDown, Modifiers::NONE)], &mut show);
    assert!(host.get() > before, "the arrow continues from the host's lead");
    assert_eq!(selected.borrow().lead, host.get());
}

/// A lead request moves Enter to the item it names, with no lead move reported, and leaves the lead where it is when
/// it names a disabled item or a section header.
#[trial]
fn a_lead_request_skips_disabled_items_and_section_headers() {
    let run = Run::default();
    let rows = Marked { len: 6, disabled: vec![1], headers: vec![2] };
    let selected = RefCell::new(Selection::single(0));
    let request = Cell::new(None);
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
            let mut selection = selected.borrow_mut();
            let props = CollectionProps::new().select(SelectMode::Single);
            let out = LeadToList::new(props, Bind::bound(&mut selection), request.get()).id_salt("lead-to").show_items(ui, &rows, &mut |key, cx| {
                run.note(*key, cx.rect);
                Row::new()
            });
            run.take(out);
        });
    };
    frames.idle(3, &mut show);
    pointer::click(&mut frames, run.row(0).center(), &mut show);
    for (asked, lead) in [(1, 0), (2, 0), (4, 4)] {
        run.events.borrow_mut().clear();
        request.set(Some(asked));
        frames.frame(vec![input::key_press(Key::Enter, Modifiers::NONE)], &mut show);
        request.set(None);
        assert_eq!(run.activated(), [lead], "a request for row {asked} leaves Enter on row {lead}");
        assert!(run.leads().is_empty(), "a lead request reports no lead move: {:?}", run.leads());
    }
}

/// A collection that binds its keyboard lead keeps Enter on the bound lead when it also asks for another lead.
#[trial]
fn a_bound_keyboard_lead_takes_precedence_over_a_lead_request() {
    let (run, rows) = (Run::default(), Count(6));
    let selected = RefCell::new(Selection::single(3));
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
            let mut selection = selected.borrow_mut();
            let props = CollectionProps::new().select(SelectMode::Single).keyboard_lead(Some(3_usize));
            let out = LeadToList::new(props, Bind::bound(&mut selection), Some(1)).id_salt("bound").show_items(ui, &rows, &mut |key, cx| {
                run.note(*key, cx.rect);
                Row::new()
            });
            run.take(out);
        });
    };
    frames.idle(3, &mut show);
    pointer::click(&mut frames, run.row(3).center(), &mut show);
    run.events.borrow_mut().clear();
    frames.frame(vec![input::key_press(Key::Enter, Modifiers::NONE)], &mut show);
    assert_eq!(run.activated(), [3], "Enter acts on the bound lead, not the requested one");
}

/// A cleared keyboard lead ignores a lead request and keeps the previous lead position as the Shift-click anchor.
#[trial]
fn a_cleared_keyboard_lead_ignores_a_lead_request_when_selecting_a_range() {
    let (run, rows) = (Run::default(), Count(6));
    let selected = RefCell::new(Selection::default());
    let host = Cell::new(Some(1_usize));
    let request = Cell::new(None);
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
            let mut selection = selected.borrow_mut();
            let props = CollectionProps::new().select(SelectMode::Multi).keyboard_lead(host.get());
            let out = LeadToList::new(props, Bind::bound(&mut selection), request.get()).id_salt("cleared").show_items(ui, &rows, &mut |key, cx| {
                run.note(*key, cx.rect);
                Row::new()
            });
            run.take(out);
        });
    };
    frames.idle(3, &mut show);
    host.set(None::<usize>);
    request.set(Some(3));
    frames.hold(Modifiers { shift: true, ..Modifiers::NONE });
    pointer::click(&mut frames, run.row(5).center(), &mut show);
    assert_eq!(
        selected.borrow().items,
        [1, 2, 3, 4, 5],
        "Shift-click selects from the previous lead at row 1 through row 5 when the bound lead is cleared"
    );
}
