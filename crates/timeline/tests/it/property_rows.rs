//! The property rows: gestures that cross rows, a row's label, a disabled row and a detail row.

use std::cell::RefCell;
use std::rc::Rc;

use craft_behavior::{ColumnKey, EditEvent, Selection, SelectionModel};
use craft_timeline::ui::property_rows::{LANE, LIST};
use craft_timeline::ui::{Cell, KeyframeId, KeyframeInterpolation, KeyframeMark, PropertyRowInfo, PropertyRows, RowEvent, RowKey, RowKind};
use craft_timeline::{FrameRate, Tick, TimeFormat, TimeRange, TimeView};
use craft_ui::contract::{Bind, CollectionEvent, Props as _, Role, Show as _, ShowContainer as _};
use craft_ui::menu::{Menu, MenuItem};
use craft_ui::testing::{Fixture, Target, pointer, trial};
use craft_ui::text::NumberField;
use egui::{Key, Modifiers, Pos2, Rect, pos2, vec2};

const POINTS_PER_SECOND: f64 = 50.0;
const LIST_WIDTH: f32 = 220.0;
const ROOM: egui::Vec2 = vec2(900.0, 420.0);

fn seconds(at: f64) -> Tick {
    Tick::from_seconds_f64(at)
}

fn format() -> TimeFormat {
    TimeFormat::timecode(FrameRate::FPS_24)
}

/// One row of a fixture: its key, name, keys as (id, seconds), the range its keys may move in and whether it is on.
struct Spec {
    key: u64,
    label: &'static str,
    keys: Vec<(u64, f64)>,
    bounds: Option<(f64, f64)>,
    enabled: bool,
    detail: bool,
}

fn spec(key: u64, label: &'static str, keys: &[(u64, f64)]) -> Spec {
    Spec { key, label, keys: keys.to_vec(), bounds: None, enabled: true, detail: false }
}

/// What a fixture's rows reported.
type SeenRow = (RowKey, Rect, Vec<(ColumnKey, Rect)>);

struct Seen {
    selection: Selection<KeyframeId>,
    key_drag: Tick,
    deltas: Vec<Tick>,
    gesture: Vec<EditEvent<Tick>>,
    events: Vec<(RowKey, RowEvent)>,
    rows: Vec<SeenRow>,
    /// Each output's open context menu key; a key's menu hangs from its opener while it is reported.
    opener: Vec<Option<u64>>,
}

impl Seen {
    fn new(selected: &[u64]) -> Self {
        let items: Vec<KeyframeId> = selected.iter().map(|id| KeyframeId::new(*id)).collect();
        Seen {
            selection: Selection::new(items.clone(), items.last().copied(), items.last().copied()),
            key_drag: Tick::ZERO,
            deltas: Vec::new(),
            gesture: Vec::new(),
            events: Vec::new(),
            rows: Vec::new(),
            opener: Vec::new(),
        }
    }

    fn cell(&self, row: u64, column: &ColumnKey) -> Rect {
        let (_, _, cells) = self.rows.iter().find(|(key, _, _)| *key == RowKey::new(row)).unwrap_or_else(|| panic!("row {row} is not shown"));
        cells.iter().find(|(key, _)| key == column).map(|(_, rect)| *rect).unwrap_or_else(|| panic!("row {row} has no {column:?} cell"))
    }

    /// Where the key at `at` seconds of `row` sits.
    fn key_at(&self, row: u64, at: f64) -> Pos2 {
        let lane = self.cell(row, &LANE);
        pos2(lane.left() + (at * POINTS_PER_SECOND) as f32, lane.center().y)
    }

    fn selected(&self) -> Vec<u64> {
        let mut ids: Vec<u64> = self.selection.items.iter().map(|id| id.get()).collect();
        ids.sort_unstable();
        ids
    }
}

/// Property rows (or a detail row) over `specs`, with `selected` keys selected; a detail row's list cell is
/// `detail_height` tall.
fn rows_in(specs: Vec<Spec>, selected: &[u64], detail_height: f32) -> (Fixture, Rc<RefCell<Seen>>) {
    rows_with(specs, selected, detail_height, Rc::new(std::cell::Cell::new(None)), Rc::new(std::cell::Cell::new(true)))
}

/// `rows_in`, with the row keyed by `off` turned off while it holds one, and the lanes shown while `lanes` holds.
fn rows_with(
    specs: Vec<Spec>,
    selected: &[u64],
    detail_height: f32,
    off: Rc<std::cell::Cell<Option<u64>>>,
    lanes: Rc<std::cell::Cell<bool>>,
) -> (Fixture, Rc<RefCell<Seen>>) {
    let seen = Rc::new(RefCell::new(Seen::new(selected)));
    let shown = seen.clone();
    let view = Rc::new(RefCell::new(TimeView::new(Tick::ZERO, POINTS_PER_SECOND)));
    let mut fixture = Fixture::new(move |ui| {
        let (mut seen, mut view) = (shown.borrow_mut(), view.borrow_mut());
        let marks: Vec<Vec<KeyframeMark>> = specs
            .iter()
            .map(|spec| {
                spec.keys.iter().map(|(id, at)| KeyframeMark::new(KeyframeId::new(*id), seconds(*at), KeyframeInterpolation::Linear)).collect()
            })
            .collect();
        let rows: Vec<PropertyRowInfo<'_>> = specs
            .iter()
            .zip(&marks)
            .map(|(spec, keys)| {
                let kind = if spec.detail { RowKind::Detail } else { RowKind::property(Some(true), None, None, false) };
                let row = PropertyRowInfo::new(RowKey::new(spec.key), kind, spec.label.to_owned())
                    .keys(keys)
                    .enabled(spec.enabled && off.get() != Some(spec.key));
                match spec.bounds {
                    Some((start, end)) => row.bounds(TimeRange::from_bounds(seconds(start), seconds(end))),
                    None => row,
                }
            })
            .collect();
        let selection = seen.selection.clone();
        let out = PropertyRows::new("Rows", &rows, &selection, Bind::bound(&mut seen.key_drag), Bind::bound(&mut *view), format(), seconds(10.0))
            .list_width(LIST_WIDTH)
            .lanes(lanes.get())
            .show(ui, |ui, _, cell| {
                if matches!(cell, Cell::DetailList) {
                    ui.allocate_space(vec2(10.0, detail_height));
                }
            });
        if let Some(change) = out.keys.select.clone() {
            seen.selection.apply(change);
        }
        seen.gesture.extend(out.keys.delta.clone());
        if let Some(&delta) = out.keys.delta.as_ref().and_then(EditEvent::value) {
            seen.deltas.push(delta);
        }
        for event in &out.items.events {
            if let CollectionEvent::Item(key, row) = event {
                seen.events.push((*key, row.clone()));
            }
        }
        seen.rows = out.items.shown.iter().map(|row| (row.key, row.rect, row.cells.clone())).collect();
        seen.opener.push(out.context_opener.as_ref().map(|(key, _)| key.get()));
        if let Some((_, opener)) = &out.context_opener {
            Menu::context("Keyframe", opener).show(ui, |ui, _| {
                MenuItem::new("Delete").show(ui);
            });
        }
    });
    fixture.room(ROOM);
    fixture.settle();
    (fixture, seen)
}

/// A drag that starts in the empty part of one lane and sweeps down over two more selects the keys it covers in all
/// three rows, and no key outside it.
#[trial]
fn a_marquee_over_three_rows_selects_keys_of_all_three() {
    let specs = vec![
        spec(1, "Position", &[(11, 2.0), (12, 4.0)]),
        spec(2, "Scale", &[(21, 2.0), (22, 4.0)]),
        spec(3, "Rotation", &[(31, 2.0), (32, 4.0), (33, 8.0)]),
    ];
    let (mut fixture, seen) = rows_in(specs, &[], 0.0);
    let (from, to) = {
        let seen = seen.borrow();
        (seen.key_at(1, 1.0), seen.key_at(3, 4.5))
    };
    fixture.drag_at(from, to - from);
    assert_eq!(seen.borrow().selected(), vec![11, 12, 21, 22, 31, 32], "every key inside the sweep, in every row; 33 lies outside it");
}

/// A secondary click on a key reports it with the response its menu hangs from, and every later frame reports it again
/// while that menu stays open, input or none; once Escape closes the menu nothing is reported.
#[trial]
fn a_keys_menu_opener_is_reported_each_pass_until_its_menu_closes() {
    let (mut fixture, seen) = rows_in(vec![spec(1, "Position", &[(11, 2.0)]), spec(2, "Scale", &[(21, 4.0)])], &[], 0.0);
    let at = seen.borrow().key_at(2, 4.0);
    fixture.frame(vec![pointer::moved(at)]);
    fixture.frame_held(vec![pointer::secondary(at, true)]);
    fixture.frame(vec![pointer::secondary(at, false)]);
    assert!(fixture.by_label("Delete").is_some(), "the key's menu opened");
    seen.borrow_mut().opener.clear();
    fixture.frame(Vec::new());
    fixture.frame(vec![pointer::moved(at + vec2(5.0, 0.0))]);
    let held = std::mem::take(&mut seen.borrow_mut().opener);
    assert!(!held.is_empty() && held.iter().all(|key| *key == Some(21)), "each output while the menu is open names the key: {held:?}");
    fixture.key(Key::Escape, Modifiers::NONE);
    fixture.frame(Vec::new());
    assert!(fixture.by_label("Delete").is_none(), "Escape closed the menu");
    seen.borrow_mut().opener.clear();
    fixture.frame(Vec::new());
    assert!(seen.borrow().opener.iter().all(Option::is_none), "a closed menu has no opener");
}

/// Two rows with a selected key each, and a third row's key as a snap target.
fn grouped(bounds_of_second: Option<(f64, f64)>) -> Vec<Spec> {
    let mut second = spec(2, "Scale", &[(21, 3.0)]);
    second.bounds = bounds_of_second;
    vec![spec(1, "Position", &[(11, 2.0)]), second, spec(3, "Rotation", &[(31, 5.0)])]
}

/// The delta the last drag committed.
fn committed(seen: &Rc<RefCell<Seen>>) -> Tick {
    match seen.borrow().gesture.last() {
        Some(EditEvent::Commit { after, .. }) => *after,
        other => panic!("the drag did not commit: {other:?}"),
    }
}

/// One selection across rows moves by one delta that the tightest lane's range limits; Shift snaps to a key of another
/// row within the reach and not farther, and a snap never takes the delta past the range.
#[trial]
fn a_group_drag_moves_every_row_snaps_to_another_rows_key_and_not_beyond_the_clamp() {
    let frame = FrameRate::FPS_24.tick_of(1);

    // The second row's keys stay inside 0..4 s: its key at 3 s allows one second, for every selected key.
    let (mut fixture, seen) = rows_in(grouped(Some((0.0, 4.0))), &[11, 21], 0.0);
    let from = seen.borrow().key_at(1, 2.0);
    fixture.drag_at(from, vec2(100.0, 0.0));
    let delta = committed(&seen);
    assert!(delta > Tick::ZERO && delta <= seconds(1.0), "two seconds asked, the other row's range allows one: {delta:?}");
    assert_eq!(seen.borrow().selected(), vec![11, 21], "the drag moves the selection and leaves it as it was");

    // Shift near the third row's key at 5 s snaps the first row's key to it: a delta of 3 s.
    let (mut fixture_snap, seen_snap) = rows_in(grouped(None), &[11], 0.0);
    let from = seen_snap.borrow().key_at(1, 2.0);
    fixture_snap.hold(Modifiers::SHIFT);
    fixture_snap.drag_at(from, vec2(146.0, 0.0));
    assert_eq!(committed(&seen_snap), seconds(3.0), "4 points from the other row's key: snapped to it");

    // Far from every key only the frame grid applies.
    let (mut fixture_far, seen_far) = rows_in(grouped(None), &[11], 0.0);
    let from = seen_far.borrow().key_at(1, 2.0);
    fixture_far.hold(Modifiers::SHIFT);
    fixture_far.drag_at(from, vec2(100.0, 0.0));
    let far = committed(&seen_far);
    assert!((far.0 - seconds(2.0).0).abs() <= frame.0, "a second from the nearest key: the nearest frame to 2 s, got {far:?}");

    // The snap that the range forbids does not happen: with the range of one second the delta stays inside it.
    let (mut fixture_clamped, seen_clamped) = rows_in(grouped(Some((0.0, 4.0))), &[11, 21], 0.0);
    let from = seen_clamped.borrow().key_at(1, 2.0);
    fixture_clamped.hold(Modifiers::SHIFT);
    fixture_clamped.drag_at(from, vec2(146.0, 0.0));
    let clamped = committed(&seen_clamped);
    assert!(clamped <= seconds(1.0), "a snap to 5 s would need 3 s: the range holds the delta to one: {clamped:?}");
    drop((fixture, fixture_snap, fixture_far, fixture_clamped));
}

/// Escape in the middle of a drag cancels it: the proposed delta goes back to zero and the next drag runs.
#[trial]
fn a_cancelled_group_drag_leaves_no_preview_and_the_next_drag_runs() {
    let (mut fixture, seen) = rows_in(vec![spec(1, "Position", &[(11, 2.0)]), spec(2, "Scale", &[(21, 6.0)])], &[11, 21], 0.0);
    let from = seen.borrow().key_at(1, 2.0);
    fixture.drag_hold_at(from, vec2(80.0, 0.0));
    assert_ne!(seen.borrow().key_drag, Tick::ZERO, "the drag shows its delta while it runs");
    fixture.key(Key::Escape, Modifiers::NONE);
    {
        let seen = seen.borrow();
        assert_eq!(seen.key_drag, Tick::ZERO, "no row previews a dead drag");
        assert!(matches!(seen.gesture.last(), Some(EditEvent::Cancel { .. })), "the gesture ended as a cancel: {:?}", seen.gesture.last());
    }
    fixture.release_at(from + vec2(80.0, 0.0));
    let from = seen.borrow().key_at(1, 2.0);
    fixture.drag_at(from, vec2(60.0, 0.0));
    assert!(committed(&seen) > Tick::ZERO, "the next drag moved the keys");
    assert_eq!(seen.borrow().key_drag, Tick::ZERO, "and left no preview behind");
}

/// The name of the only row of a fixture: its label node.
fn name_of(fixture: &Fixture) -> Target {
    fixture.by_role(Role::LABEL).into_iter().next().expect("the row's name")
}

/// A double click on a row's name reports it; a single click reports a press only, so a host's reset does not run on a
/// click.
#[trial]
fn a_double_click_on_a_label_is_reported_and_a_single_click_is_not() {
    let (mut fixture, seen) = rows_in(vec![spec(1, "Position", &[])], &[], 0.0);
    let name = name_of(&fixture);
    fixture.click(&name);
    {
        let seen = seen.borrow();
        assert!(seen.events.iter().any(|(_, event)| *event == RowEvent::Pressed), "a click presses the row: {:?}", seen.events);
        assert!(!seen.events.iter().any(|(_, event)| *event == RowEvent::LabelDoubleClicked), "one click is no double click: {:?}", seen.events);
    }
    fixture.click(&name);
    let seen = seen.borrow();
    assert!(seen.events.iter().any(|(_, event)| *event == RowEvent::LabelDoubleClicked), "the second click is a double click: {:?}", seen.events);
}

/// An AccessKit click on a row's node, which its collection owns, presses the row as a pointer click on its name does:
/// the collection hands that click to the row as the row's own activation.
#[trial]
fn an_access_click_on_a_rows_node_presses_the_row() {
    let (mut fixture, seen) = rows_in(vec![spec(1, "Position", &[])], &[], 0.0);
    let row = fixture.by_role(Role::ROW).into_iter().next().expect("the row's node");
    fixture.access(craft_ui::testing::focus::AccessActionKind::Click, &row).settle();
    let seen = seen.borrow();
    assert!(seen.events.iter().any(|(_, event)| *event == RowEvent::Pressed), "an access click presses the row: {:?}", seen.events);
}

/// A row that is off leaves its keys out of the marquee and the snap, and its lane takes no drag.
#[trial]
fn a_disabled_row_refuses_its_cells_and_lane_and_leaves_the_group() {
    let rows = |second_on: bool| {
        let mut second = spec(2, "Scale", &[(21, 2.0), (22, 5.0)]);
        second.enabled = second_on;
        vec![spec(1, "Position", &[(11, 2.0), (12, 4.0)]), second]
    };

    // A sweep over both rows takes the keys of the row that is on.
    let (mut fixture, seen) = rows_in(rows(false), &[], 0.0);
    let (from, to) = {
        let seen = seen.borrow();
        (seen.key_at(1, 1.0), seen.key_at(2, 4.5))
    };
    fixture.drag_at(from, to - from);
    assert_eq!(seen.borrow().selected(), vec![11, 12], "the off row's keys stay out of the marquee");

    // The same drag with Shift snaps to the other row's key at 5 s only while that row is on.
    let snapped = |second_on: bool| {
        let (mut fixture, seen) = rows_in(rows(second_on), &[11], 0.0);
        let from = seen.borrow().key_at(1, 2.0);
        fixture.hold(Modifiers::SHIFT);
        fixture.drag_at(from, vec2(146.0, 0.0));
        committed(&seen)
    };
    assert_eq!(snapped(true), seconds(3.0), "a row that is on is a snap target");
    assert_ne!(snapped(false), seconds(3.0), "a row that is off is not");

    // Its own keys take no drag.
    let (mut fixture, seen) = rows_in(rows(false), &[], 0.0);
    let from = seen.borrow().key_at(2, 2.0);
    fixture.drag_at(from, vec2(50.0, 0.0));
    assert!(seen.borrow().gesture.is_empty(), "the off row's lane starts no gesture: {:?}", seen.borrow().gesture);
}

/// A detail row crosses both columns, is as tall as its content, and the rows under it follow it down.
#[trial]
fn a_detail_row_spans_both_columns_and_rows_below_follow_it() {
    const CONTENT: f32 = 90.0;
    let mut detail = spec(2, "Graph", &[]);
    detail.detail = true;
    let (_fixture, seen) = rows_in(vec![spec(1, "Position", &[(11, 2.0)]), detail, spec(3, "Scale", &[(31, 2.0)])], &[], CONTENT);
    let seen = seen.borrow();
    let rect_of = |key: u64| seen.rows.iter().find(|(row, _, _)| *row == RowKey::new(key)).map(|(_, rect, _)| *rect).expect("the row is shown");
    let (above, detail, below) = (rect_of(1), rect_of(2), rect_of(3));
    assert!(detail.height() >= CONTENT, "the detail row holds its content: {detail:?}");
    assert!(detail.height() > above.height(), "and is taller than a plain row: {detail:?} against {above:?}");
    let (list, lane) = (seen.cell(2, &LIST), seen.cell(2, &LANE));
    assert!(list.height() >= CONTENT, "the detail list cell holds its content: {list:?}");
    assert!(lane.height() >= CONTENT, "the detail lane cell spans the content height: {lane:?}");
    assert!(below.top() >= detail.bottom() - 0.5 && detail.top() >= above.bottom() - 0.5, "the rows stack: {above:?} {detail:?} {below:?}");
    assert!(below.top() - above.top() >= above.height() + CONTENT - 0.5, "the row below moved down by the detail row's height");
}

/// Under a time strip in a panel whose body is the rows' collection, the rows take the room the strip leaves, so rows
/// show below the strip.
#[trial]
fn rows_under_a_strip_in_a_collection_panel_fill_the_rest_of_the_body() {
    let shown = Rc::new(RefCell::new((Rect::NOTHING, Vec::new())));
    let seen = shown.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut drag = Tick::ZERO;
        let view = TimeView::new(Tick::ZERO, POINTS_PER_SECOND);
        let rows: Vec<PropertyRowInfo<'_>> = (1..=4)
            .map(|key| PropertyRowInfo::new(RowKey::new(key), RowKind::property(Some(false), None, None, false), format!("Row {key}")))
            .collect();
        let selection = Selection::default();
        let rect = ui.max_rect();
        craft_ui::sections::Panel::new("Effects")
            .collection_body()
            .footer(|ui, _| {
                ui.label("Footer");
            })
            .show_at(ui, rect, |ui, _| {
                let strip = craft_timeline::ui::TimelineView::new("Strip", Bind::given(view), format(), seconds(10.0))
                    .strip()
                    .header_extent(LIST_WIDTH)
                    .show(ui, |ui, _| {
                        ui.label("Ruler");
                    });
                let out = PropertyRows::new("Rows", &rows, &selection, Bind::bound(&mut drag), Bind::given(view), format(), seconds(10.0))
                    .list_width(LIST_WIDTH)
                    .show(ui, |_, _, _| {});
                *seen.borrow_mut() = (strip.response.rect, out.items.shown.iter().map(|row| row.rect).collect());
            });
    });
    fixture.room(ROOM).settle();
    let (strip, rows) = shown.borrow().clone();
    assert!(!rows.is_empty(), "rows show under the strip");
    assert!(rows.iter().all(|row| row.top() >= strip.bottom() - 0.5 && row.height() > 0.0), "each row is below the strip: {strip:?} {rows:?}");
}

/// A keyed row reports its own node by its key, and the controls keyed under it (`<row key>.twirl`) sit inside it;
/// a click on the keyed twirl reaches the host as the group's open event.
#[trial]
fn a_keyed_row_names_its_own_node_and_holds_its_keyed_parts() {
    let events = Rc::new(RefCell::new(Vec::new()));
    let seen = events.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut drag = Tick::ZERO;
        let mut view = TimeView::new(Tick::ZERO, POINTS_PER_SECOND);
        let rows = vec![
            PropertyRowInfo::new(RowKey::new(1), RowKind::group(false, Some(true), None, true), "Motion".to_owned())
                .automation_key("fx.effect.motion"),
            PropertyRowInfo::new(RowKey::new(2), RowKind::property(Some(false), None, None, true), "Scale".to_owned())
                .automation_key("fx.motion.scale"),
        ];
        let selection = Selection::default();
        let out = PropertyRows::new("Rows", &rows, &selection, Bind::bound(&mut drag), Bind::bound(&mut view), format(), seconds(10.0))
            .list_width(LIST_WIDTH)
            .show(ui, |_, _, _| {});
        for event in &out.items.events {
            if let CollectionEvent::Item(key, row) = event {
                seen.borrow_mut().push((*key, row.clone()));
            }
        }
    });
    fixture.room(ROOM).settle();
    let one = |fixture: &Fixture, key: &str| {
        let keyed = fixture.tree().find_key(key);
        let [node] = keyed.as_slice() else { panic!("{key} names one node, not {}", keyed.len()) };
        fixture.target(*node).unwrap_or_else(|| panic!("{key} is on screen"))
    };
    let row = one(&fixture, "fx.effect.motion");
    let twirl = one(&fixture, "fx.effect.motion.twirl");
    let reset = one(&fixture, "fx.motion.scale.reset");
    assert!(row.rect.contains_rect(twirl.rect), "the twirl sits inside its row: {:?} in {:?}", twirl.rect, row.rect);
    assert!(!row.rect.contains_rect(reset.rect), "another row's part is outside it");
    fixture.click(&twirl).settle();
    assert!(events.borrow().contains(&(RowKey::new(1), RowEvent::Open(true))), "the keyed twirl opens its group: {:?}", events.borrow());
}

/// The divider between the list and the lanes: the host's key names it, it stands at the list's end over the rows,
/// and a drag on it reports the list's new width, wider by the drag.
#[trial]
fn the_list_lane_divider_takes_the_hosts_key_and_resizes_the_list() {
    let widths: Rc<RefCell<Vec<f32>>> = Rc::default();
    let seen = widths.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut drag = Tick::ZERO;
        let mut view = TimeView::new(Tick::ZERO, POINTS_PER_SECOND);
        let rows = vec![
            PropertyRowInfo::new(RowKey::new(1), RowKind::property(Some(false), None, None, true), "Scale".to_owned()),
            PropertyRowInfo::new(RowKey::new(2), RowKind::property(Some(false), None, None, true), "Rotation".to_owned()),
        ];
        let selection = Selection::default();
        let out = PropertyRows::new("Rows", &rows, &selection, Bind::bound(&mut drag), Bind::bound(&mut view), format(), seconds(10.0))
            .list_width(LIST_WIDTH)
            .divider_key("fx.divider")
            .show(ui, |_, _, _| {});
        if let Some(&width) = out.list_width.as_ref().and_then(EditEvent::value) {
            seen.borrow_mut().push(width);
        }
    });
    fixture.room(ROOM).settle();
    let keyed = fixture.tree().find_key("fx.divider");
    let [node] = keyed.as_slice() else { panic!("fx.divider names one node, not {}", keyed.len()) };
    let divider = fixture.target(*node).expect("the divider is on screen");
    assert!(divider.rect.height() > 30.0, "the divider stands over the rows, not in a header strip: {:?}", divider.rect);
    fixture.drag(&divider, vec2(60.0, 0.0)).settle();
    let last = widths.borrow().last().copied().expect("the drag reports the list's width");
    assert!(last > LIST_WIDTH + 40.0, "the list widened by the drag: {last}");
}

/// Without its lanes the list fills the rows' width, with no divider and no lane cell, and neither the rows nor a
/// detail row's list move sideways; with them again the list has the host's width.
#[trial]
fn rows_without_lanes_give_their_width_to_the_list() {
    let lanes = Rc::new(std::cell::Cell::new(true));
    let (show, seen) = (lanes.clone(), Rc::new(RefCell::new((Vec::<SeenRow>::new(), Vec::<Cell>::new()))));
    let shown = seen.clone();
    let mut fixture = Fixture::new(move |ui| {
        let (mut drag, mut view) = (Tick::ZERO, TimeView::new(Tick::ZERO, POINTS_PER_SECOND));
        let rows = vec![
            PropertyRowInfo::new(RowKey::new(1), RowKind::property(Some(true), None, None, true), "Scale".to_owned()),
            PropertyRowInfo::new(RowKey::new(2), RowKind::Detail, "Scale graph".to_owned()),
        ];
        let selection = Selection::default();
        let mut cells = Vec::new();
        let out = PropertyRows::new("Rows", &rows, &selection, Bind::bound(&mut drag), Bind::bound(&mut view), format(), seconds(10.0))
            .list_width(LIST_WIDTH)
            .divider_key("fx.divider")
            .lanes(show.get())
            .show(ui, |_, _, cell| cells.push(cell));
        *shown.borrow_mut() = (out.items.shown.iter().map(|row| (row.key, row.rect, row.cells.clone())).collect(), cells);
    });
    fixture.room(ROOM).settle();
    let list_of = |row: &SeenRow| row.2.iter().find(|(key, _)| *key == LIST).map(|(_, rect)| *rect).expect("a list cell");
    let before = seen.borrow().0.iter().map(list_of).collect::<Vec<_>>();
    assert!(seen.borrow().1.contains(&Cell::DetailLane));

    lanes.set(false);
    fixture.settle();
    assert!(fixture.tree().find_key("fx.divider").is_empty(), "no divider without lanes");
    assert!(!seen.borrow().1.contains(&Cell::DetailLane), "the host fills no lane");
    assert_eq!(seen.borrow().0.len(), before.len());
    for (row, narrow) in seen.borrow().0.iter().zip(&before) {
        assert!(row.2.iter().all(|(key, _)| *key != LANE), "no lane cell: {row:?}");
        let list = list_of(row);
        assert!(list.width() > narrow.width() && (list.right() - row.1.right()).abs() < 1.0, "the list fills the row: {row:?}");
        assert!(list.right() <= ROOM.x, "and the row fits the room, so nothing scrolls sideways: {row:?}");
    }

    lanes.set(true);
    fixture.settle();
    assert_eq!(seen.borrow().0.iter().map(list_of).collect::<Vec<_>>(), before);
}

/// A property row whose value widget the host keys with the row's key gives the key to it: the key names the value
/// widget alone, inside its row, and the row's parts still compose from it. A group row keeps the key on its own node.
#[trial]
fn a_property_rows_key_names_its_keyed_value_widget() {
    let mut fixture = Fixture::new(move |ui| {
        let mut drag = Tick::ZERO;
        let mut view = TimeView::new(Tick::ZERO, POINTS_PER_SECOND);
        let rows = vec![
            PropertyRowInfo::new(RowKey::new(1), RowKind::group(true, Some(true), None, true), "Motion".to_owned())
                .automation_key("fx.effect.motion"),
            PropertyRowInfo::new(RowKey::new(2), RowKind::property(Some(false), None, None, true), "Scale".to_owned())
                .automation_key("fx.motion.scale"),
        ];
        let selection = Selection::default();
        let _ = PropertyRows::new("Rows", &rows, &selection, Bind::bound(&mut drag), Bind::bound(&mut view), format(), seconds(10.0))
            .list_width(LIST_WIDTH)
            .show(ui, |ui, key, cell| {
                if key == RowKey::new(2) && cell == Cell::Value {
                    NumberField::new("Scale", Bind::given(Some(100.0))).automation_key("fx.motion.scale").show(ui);
                }
            });
    });
    fixture.room(ROOM).settle();
    let one = |fixture: &Fixture, key: &str| {
        let keyed = fixture.tree().find_key(key);
        let [node] = keyed.as_slice() else { panic!("{key} names one node, not {}", keyed.len()) };
        fixture.target(*node).unwrap_or_else(|| panic!("{key} is on screen"))
    };
    let value = one(&fixture, "fx.motion.scale");
    assert_ne!(fixture.tree().role_of(value.node), Some(Role::ROW), "the key names the value widget, not its row");
    let name = one(&fixture, "fx.motion.scale.name");
    let reset = one(&fixture, "fx.motion.scale.reset");
    assert!((name.rect.center().y - value.rect.center().y).abs() < name.rect.height(), "the value widget stands in its row");
    assert!(reset.rect.is_positive(), "the row's controls still compose from the key");
    let _ = one(&fixture, "fx.effect.motion");
}

/// A property row whose value is a field that fills its cell (a text field) keeps its name beside it: the field takes
/// the value column, where the number of the row above starts, not the name's room.
#[trial]
fn a_text_field_value_leaves_its_rows_name_showing() {
    let mut fixture = Fixture::new(move |ui| {
        let mut drag = Tick::ZERO;
        let mut view = TimeView::new(Tick::ZERO, POINTS_PER_SECOND);
        let rows = vec![
            PropertyRowInfo::new(RowKey::new(1), RowKind::property(Some(false), None, None, true), "Scale".to_owned())
                .automation_key("fx.text.scale"),
            PropertyRowInfo::new(RowKey::new(2), RowKind::property(Some(false), None, None, true), "Source Text".to_owned())
                .automation_key("fx.text.source"),
        ];
        let selection = Selection::default();
        let _ = PropertyRows::new("Rows", &rows, &selection, Bind::bound(&mut drag), Bind::bound(&mut view), format(), seconds(10.0))
            .list_width(LIST_WIDTH)
            .show(ui, |ui, key, cell| match (key, cell) {
                (key, Cell::Value) if key == RowKey::new(1) => {
                    NumberField::new("Scale", Bind::given(Some(100.0))).automation_key("fx.text.scale").show(ui);
                }
                (key, Cell::Value) if key == RowKey::new(2) => {
                    craft_ui::text::TextField::new("Source Text", Bind::given(String::from("Lower Third"))).automation_key("fx.text.source").show(ui);
                }
                _ => {}
            });
    });
    fixture.room(ROOM).settle();
    let one = |fixture: &Fixture, key: &str| {
        let keyed = fixture.tree().find_key(key);
        let [node] = keyed.as_slice() else { panic!("{key} names one node, not {}", keyed.len()) };
        fixture.target(*node).unwrap_or_else(|| panic!("{key} is on screen"))
    };
    let number = one(&fixture, "fx.text.scale");
    let field = one(&fixture, "fx.text.source");
    let name = one(&fixture, "fx.text.source.name");
    assert!(
        name.rect.width() > 0.0 && name.rect.right() <= field.rect.left(),
        "the name shows before the field: {:?} then {:?}",
        name.rect,
        field.rect
    );
    assert!(field.rect.left() >= number.rect.left() - 0.5, "the field starts at the value column: {:?} against {:?}", field.rect, number.rect);
    assert!(
        field.rect.width() >= number.rect.width() - 0.5,
        "the field fills its value cell as the number does: {:?} against {:?}",
        field.rect,
        number.rect
    );
}

/// Where the value and the name of a "Scale" row start, in a list `list_width` wide that also shows a row named
/// `other`.
fn scale_value_left(other: &'static str, list_width: f32) -> (f32, f32) {
    let mut fixture = Fixture::new(move |ui| {
        let mut drag = Tick::ZERO;
        let mut view = TimeView::new(Tick::ZERO, POINTS_PER_SECOND);
        let rows = vec![
            PropertyRowInfo::new(RowKey::new(1), RowKind::property(Some(false), None, None, true), "Scale".to_owned())
                .automation_key("fx.motion.scale"),
            PropertyRowInfo::new(RowKey::new(2), RowKind::property(Some(false), None, None, true), other.to_owned()),
        ];
        let selection = Selection::default();
        let _ = PropertyRows::new("Rows", &rows, &selection, Bind::bound(&mut drag), Bind::bound(&mut view), format(), seconds(10.0))
            .list_width(list_width)
            .show(ui, |ui, key, cell| {
                if key == RowKey::new(1) && matches!(cell, Cell::Value) {
                    NumberField::new("Scale", Bind::given(Some(100.0))).automation_key("fx.motion.scale").show(ui);
                }
            });
    });
    fixture.room(ROOM).settle();
    let rect = |key: &str| {
        let keyed = fixture.tree().find_key(key);
        let [node] = keyed.as_slice() else { panic!("{key} names one node, not {}", keyed.len()) };
        fixture.target(*node).unwrap_or_else(|| panic!("{key} is on screen")).rect
    };
    (rect("fx.motion.scale").left(), rect("fx.motion.scale.name").left())
}

/// The values stand in one column that the list's width sets, not the names of the rows open: opening a row with a
/// longer name (or closing it) leaves every value where it was, and a wider list moves the column with it.
#[trial]
fn the_value_column_stays_put_when_a_longer_named_row_opens() {
    let (short, short_name) = scale_value_left("Blend", LIST_WIDTH);
    let (long, long_name) = scale_value_left("Anti-flicker Filter and a much longer name", LIST_WIDTH);
    assert!((short - long).abs() < 0.5, "the value column did not move: {short} then {long}");
    assert!((short_name - long_name).abs() < 0.5, "the names did not move");
    let (wide, _) = scale_value_left("Blend", LIST_WIDTH * 2.0);
    assert!(wide > short, "a wider list moves its value column away from the names: {short} then {wide}");
}

/// A keyed property row's keys sit under the row, each keyed by the tail its host names (`<row>.keyframe.<tail>`),
/// inside the lane keyed `<row>.lane`, left to right in time order; a key without a tail is keyed by its id.
#[trial]
fn a_keyed_rows_keys_are_keyed_under_the_row_by_their_hosts_tail() {
    let mut fixture = Fixture::new(move |ui| {
        let mut drag = Tick::ZERO;
        let mut view = TimeView::new(Tick::ZERO, POINTS_PER_SECOND);
        let keys = [
            KeyframeMark::new(KeyframeId::new(7), seconds(4.0), KeyframeInterpolation::Linear).key("96000"),
            KeyframeMark::new(KeyframeId::new(8), seconds(1.0), KeyframeInterpolation::Linear).key("24000"),
            KeyframeMark::new(KeyframeId::new(9), seconds(6.0), KeyframeInterpolation::Linear),
        ];
        let rows = vec![
            PropertyRowInfo::new(RowKey::new(2), RowKind::property(Some(true), None, None, true), "Scale".to_owned())
                .keys(&keys)
                .automation_key("fx.motion.scale"),
        ];
        let selection = Selection::default();
        let _ = PropertyRows::new("Rows", &rows, &selection, Bind::bound(&mut drag), Bind::bound(&mut view), format(), seconds(10.0))
            .list_width(LIST_WIDTH)
            .show(ui, |_, _, _| {});
    });
    fixture.room(ROOM).settle();
    let one = |fixture: &Fixture, key: &str| {
        let keyed = fixture.tree().find_key(key);
        let [node] = keyed.as_slice() else { panic!("{key} names one node, not {}", keyed.len()) };
        fixture.target(*node).unwrap_or_else(|| panic!("{key} is on screen"))
    };
    let lane = one(&fixture, "fx.motion.scale.lane");
    let early = one(&fixture, "fx.motion.scale.keyframe.24000");
    let late = one(&fixture, "fx.motion.scale.keyframe.96000");
    let untailed = one(&fixture, "fx.motion.scale.keyframe.9");
    for key in [&early, &late, &untailed] {
        assert!(lane.rect.intersects(key.rect), "a key sits on its lane: {:?} on {:?}", key.rect, lane.rect);
    }
    assert!(early.rect.center().x < late.rect.center().x && late.rect.center().x < untailed.rect.center().x, "keys in time order");
    assert!(fixture.tree().find_key("fx.motion.scale.lane.keyframe.96000").is_empty(), "no key composes from the lane's own key");
}

/// A key drag whose row turns off mid-drag still ends: the gesture closes as cancelled and no preview stays behind.
#[trial]
fn a_drag_on_a_row_turned_off_mid_drag_ends_cancelled() {
    let off = Rc::new(std::cell::Cell::new(None));
    let (mut fixture, seen) = rows_with(
        vec![spec(1, "Position", &[(11, 2.0)]), spec(2, "Scale", &[(21, 6.0)])],
        &[11],
        0.0,
        off.clone(),
        Rc::new(std::cell::Cell::new(true)),
    );
    let from = seen.borrow().key_at(1, 2.0);
    fixture.drag_hold_at(from, vec2(80.0, 0.0));
    assert_ne!(seen.borrow().key_drag, Tick::ZERO, "premise: the drag shows its delta while it runs");
    off.set(Some(1));
    fixture.frame(vec![pointer::moved(from + vec2(90.0, 0.0))]);
    fixture.release_at(from + vec2(90.0, 0.0));
    fixture.settle();
    let seen = seen.borrow();
    assert_eq!(seen.key_drag, Tick::ZERO, "no preview stays behind");
    let ends: Vec<_> = seen.gesture.iter().filter(|event| matches!(event, EditEvent::Commit { .. } | EditEvent::Cancel { .. })).collect();
    assert!(matches!(ends.as_slice(), [EditEvent::Cancel { .. }]), "the drag ends once, cancelled: {:?}", seen.gesture);
}

/// A key drag whose lanes are hidden mid-drag still ends, as a row turned off does: cancelled, once, with no preview
/// left behind, though its lane is gone.
#[trial]
fn a_drag_whose_lanes_hide_mid_drag_ends_cancelled() {
    // hidden for one frame or for 5 frames over a second, then until the release or back again for a few frames
    // while the pointer is still held
    for (hidden, back) in [(1, None), (1, Some(1)), (1, Some(5)), (5, None), (5, Some(1))] {
        let lanes = Rc::new(std::cell::Cell::new(true));
        let none = Rc::new(std::cell::Cell::new(None));
        let (mut fixture, seen) = rows_with(vec![spec(1, "Position", &[(11, 2.0)]), spec(2, "Scale", &[(21, 6.0)])], &[11], 0.0, none, lanes.clone());
        let from = seen.borrow().key_at(1, 2.0);
        fixture.drag_hold_at(from, vec2(80.0, 0.0));
        assert_ne!(seen.borrow().key_drag, Tick::ZERO, "premise: the drag shows its delta while it runs");
        lanes.set(false);
        for _ in 0..hidden {
            fixture.frame(vec![pointer::moved(from + vec2(90.0, 0.0))]);
            if hidden > 1 {
                fixture.advance(0.25);
            }
        }
        if let Some(frames) = back {
            lanes.set(true);
            for _ in 0..frames {
                fixture.frame(vec![pointer::moved(from + vec2(95.0, 0.0))]);
            }
        }
        fixture.release_at(from + vec2(95.0, 0.0));
        fixture.settle();
        let seen = seen.borrow();
        assert_eq!(seen.key_drag, Tick::ZERO, "no preview stays behind ({hidden} hidden, {back:?})");
        let ends: Vec<_> = seen.gesture.iter().filter(|event| matches!(event, EditEvent::Commit { .. } | EditEvent::Cancel { .. })).collect();
        assert!(
            matches!(ends.as_slice(), [EditEvent::Cancel { .. }]),
            "the drag ends once, cancelled ({hidden} hidden, {back:?}): {:?}",
            seen.gesture
        );
    }
}

/// A group row's effect switch shows the suite's `fx` unless the app asks for the large one.
#[trial]
fn the_effect_switch_shows_the_suites_fx_unless_the_app_asks_for_the_large_one() {
    use craft_behavior::IconId;
    use craft_timeline::ui::GateGlyph;
    assert_eq!(GateGlyph::default(), GateGlyph::Standard, "the standard glyph is the default");
    assert_eq!(GateGlyph::Standard.on_icon(), IconId::new("fx"));
    assert_eq!(GateGlyph::Large.on_icon(), IconId::new("fx_large"));
}
