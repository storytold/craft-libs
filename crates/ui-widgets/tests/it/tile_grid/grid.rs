//! The tile grid's layout: justified rows fill the width with whole cards (picture and what the tile adds around it);
//! a bound zoom that keeps the tile under the pointer in place; a drag whose tiles leave; insert gaps by display
//! position.

use craft_behavior::keyed;
use craft_ui::buttons::Button;
use craft_ui::contract::{Bind, CollectionEvent, ReorderRule, Show as _, ShowCollection as _, ShowContainer as _};
use craft_ui::display::Text;
use craft_ui::layout_components::{Row, Stack};
use craft_ui::list::{ThumbAspect, ToggleState};
use craft_ui::runtime::env::Label;
use craft_ui::testing::{Fixture, Target, pointer};
use craft_ui::tile_grid::{
    Around, ArrangeSpacing, GridEvent, GridZoom, GroupHeads, TailRow, Tile, TileGrid, TileGroup, TileZoom, Tiling, ZoomStep, arrange,
};
use egui::{Key, Modifiers, Pos2, Rect, Vec2};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

#[craft_ui::testing::trial]
fn a_marquee_selects_the_tiles_it_sweeps() {
    let selection = Rc::new(RefCell::new(craft_behavior::Selection::<usize>::default()));
    let held = selection.clone();
    let mut fixture = Fixture::new(move |ui| {
        let keys = [0_usize, 1, 2];
        let source = keyed(&keys, |key: &usize| *key);
        let mut selected = held.borrow_mut();
        let _ = TileGrid::new("Library")
            .marquee(true)
            .selection(Bind::bound(&mut *selected))
            .show_items(ui, &source, &mut |key, _| Tile::new(format!("Tile {key}")));
    });
    fixture.room(Vec2::new(600.0, 400.0)).settle();
    let first = fixture.by_label("Tile 0").expect("first tile").rect;
    let second = fixture.by_label("Tile 1").expect("second tile").rect;
    let from = first.left_top() - Vec2::splat(2.0);
    fixture.drag_at(from, second.center() - from).settle();
    let selected = selection.borrow();
    assert!(selected.items.contains(&0) && selected.items.contains(&1));
    assert!(!selected.items.contains(&2));
}

#[craft_ui::testing::trial]
fn escape_mid_drag_puts_the_thumbnail_slider_back() {
    let value = Rc::new(Cell::new(1.0));
    let cancelled = Rc::new(Cell::new(false));
    let held = value.clone();
    let seen = cancelled.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut current = held.get();
        let out = craft_ui::tile_grid::ThumbnailSlider::new("Size", Bind::bound(&mut current), TileZoom::Ladder).show(ui);
        seen.set(seen.get() || out.events.iter().any(|event| matches!(event, craft_behavior::EditEvent::Cancel { .. })));
        held.set(current);
    });
    fixture.settle();
    let slider = fixture.by_role(craft_ui::contract::Role::SLIDER).first().expect("slider").rect;
    let from = slider.center();
    let to = egui::pos2(slider.right() - slider.width() * 0.1, from.y);
    fixture.frame(vec![pointer::moved(from)]);
    fixture.frame(vec![pointer::press(from)]);
    fixture.frame(vec![pointer::moved(to)]);
    assert_ne!(value.get(), 1.0, "the drag changes the value before cancellation");
    fixture.key(Key::Escape, Modifiers::NONE);
    fixture.frame(vec![pointer::release(to)]).settle();
    assert_eq!(value.get(), 1.0, "Escape restores the starting value");
    assert!(cancelled.get(), "the edit reports cancellation");
}

/// With a given value the host writes only at the commit, the slider shows the drag's latest value while the press is
/// held: the in-flight value is the gesture's, not the host's.
#[craft_ui::testing::trial]
fn a_given_thumbnail_slider_shows_its_drag_value_while_held() {
    let committed = Rc::new(Cell::new(1.0));
    let held = committed.clone();
    let mut fixture = Fixture::new(move |ui| {
        let out = craft_ui::tile_grid::ThumbnailSlider::new("Size", Bind::given(held.get()), TileZoom::Ladder).show(ui);
        for event in &out.events {
            if let craft_behavior::EditEvent::Commit { after, .. } = event {
                held.set(*after);
            }
        }
    });
    fixture.settle();
    let slider = *fixture.by_role(craft_ui::contract::Role::SLIDER).first().expect("slider");
    let before = fixture.tree().value_of(slider.node).map(str::to_owned);
    let from = slider.rect.center();
    let to = egui::pos2(slider.rect.right() - slider.rect.width() * 0.1, from.y);
    fixture.frame(vec![pointer::moved(from)]);
    fixture.frame(vec![pointer::press(from)]);
    fixture.frame(vec![pointer::moved(to)]);
    fixture.idle(2);
    let during = fixture.tree().value_of(slider.node).map(str::to_owned);
    assert_eq!(committed.get(), 1.0, "nothing is committed while the press is held");
    assert_ne!(during, before, "the held slider shows the drag's value");
    fixture.frame(vec![pointer::release(to)]).settle();
    assert_ne!(committed.get(), 1.0, "the release commits the dragged value");
    assert_eq!(fixture.tree().value_of(slider.node).map(str::to_owned), during, "the committed value is the one shown");
}

const WIDTH: f32 = 400.0;
const ROW: f32 = 100.0;
const GAP: f32 = 8.0;
const INSET: f32 = 4.0;
const HEADER: f32 = 30.0;
const EPS: f32 = 0.01;

fn spacing() -> ArrangeSpacing {
    ArrangeSpacing::new(GAP, INSET, HEADER)
}

#[craft_ui::testing::trial]
fn a_justified_row_but_the_last_fills_the_width_exactly() {
    let aspects = [1.5; 9];
    let around = Around::new(6.0, 2.0, 3.0, 20.0);
    let laid = arrange::<usize>(&aspects, &[], WIDTH, Tiling::justified(ROW), spacing(), around);
    assert!(laid.rows.len() > 1, "nine wide tiles do not fit one row");
    let content = WIDTH - 2.0 * INSET;
    for row in &laid.rows[..laid.rows.len() - 1] {
        let (first, last) = (laid.tiles[row.tiles.start], laid.tiles[row.tiles.end - 1]);
        let span = (last.right() + around.end) - (first.left() - around.start);
        assert!((span - content).abs() < EPS, "a full row of cards spans the content width");
        assert!(row.height >= ROW + around.height() - EPS, "scaling a full row up never shrinks it below the row height");
    }
    let last = laid.rows.last().expect("rows");
    assert!((last.height - ROW - around.height()).abs() < EPS, "the last row keeps the row height");
}

#[craft_ui::testing::trial]
fn a_leading_group_header_sits_at_the_top_edge_and_ungrouped_tiles_keep_the_inset() {
    let aspects = [1.0; 4];
    let groups = [TileGroup::new(0usize, 0, 4, "Folder")];
    let laid = arrange(&aspects, &groups, WIDTH, Tiling::justified(ROW), spacing(), Around::default());
    let header = laid.headers[0];
    assert!(header.top().abs() < EPS, "no inset above the first header");
    assert!((header.left() - INSET).abs() < EPS && (WIDTH - header.right() - INSET).abs() < EPS, "the header keeps the side insets");
    let loose = arrange::<usize>(&aspects, &[], WIDTH, Tiling::justified(ROW), spacing(), Around::default());
    assert!((loose.rows[0].top - INSET).abs() < EPS, "tiles that open the grid keep the inset above them");
}

/// A divider header that opens the grid takes no height: the first tiles sit the inset below the top edge. A divider
/// between two groups keeps the header height.
#[craft_ui::testing::trial]
fn a_leading_divider_header_takes_no_height() {
    let aspects = [1.0; 6];
    let groups = [TileGroup::new(0usize, 0, 3, "Alpha"), TileGroup::new(1usize, 3, 3, "Beta")];
    let laid = arrange(&aspects, &groups, WIDTH, Tiling::justified(ROW), spacing().ruled(true), Around::default());
    assert!(laid.headers[0].height().abs() < EPS, "the leading divider takes no height: {:?}", laid.headers[0]);
    assert!((laid.rows[0].top - INSET).abs() < EPS, "the first tiles keep the inset above them: {:?}", laid.rows[0]);
    assert!((laid.headers[1].height() - HEADER).abs() < EPS, "a divider between groups keeps its height: {:?}", laid.headers[1]);
}

/// In a grid with `GroupHeads::Rule`, the first tile sits as close to the grid's top as in a grid with no groups.
#[craft_ui::testing::trial]
fn a_rule_grid_starts_its_tiles_at_the_top() {
    let top = |ruled: bool| {
        let mut fixture = Fixture::new(move |ui| {
            let keys: Vec<usize> = (0..6).collect();
            let source = keyed(&keys, |key: &usize| *key);
            let groups = [TileGroup::new(100usize, 0, 3, "Alpha"), TileGroup::new(101usize, 3, 3, "Beta")];
            let grid = TileGrid::new("Library");
            let grid = if ruled { grid.groups(&groups).group_heads(GroupHeads::Rule) } else { grid };
            let _ = grid.show_items(ui, &source, &mut |key, _| Tile::new(format!("Tile {}", key + 1)));
        });
        fixture.room(Vec2::new(600.0, 600.0));
        fixture.settle();
        fixture.by_label("Tile 1").expect("the first tile").rect.top()
    };
    let (ruled, plain) = (top(true), top(false));
    assert!((ruled - plain).abs() < 0.5, "the first tile of a rule grid sits at {ruled}, of a plain grid at {plain}");
}

/// A divider between two groups has the gap below it as well as above it.
#[craft_ui::testing::trial]
fn a_divider_between_groups_has_the_gap_on_both_sides() {
    let aspects = [1.0; 6];
    let groups = [TileGroup::new(0usize, 0, 3, "Alpha"), TileGroup::new(1usize, 3, 3, "Beta")];
    let laid = arrange(&aspects, &groups, WIDTH, Tiling::justified(ROW), spacing().ruled(true), Around::default());
    let (above, divider, below) = (&laid.rows[0], laid.headers[1], &laid.rows[1]);
    let over = divider.top() - (above.top + above.height);
    let under = below.top - divider.bottom();
    assert!((over - GAP).abs() < EPS, "the gap above the divider: {over}");
    assert!((under - GAP).abs() < EPS, "the gap below the divider: {under}");
}

/// In a grid with `GroupHeads::Rule`, each divider is drawn midway between the last tiles of one group and the first
/// tiles of the next, for bare tiles and for framed cards.
#[craft_ui::testing::trial]
fn a_rule_divider_sits_midway_between_the_groups() {
    for card in [false, true] {
        let mut fixture = Fixture::new(move |ui| {
            let keys: Vec<usize> = (0..6).collect();
            let source = keyed(&keys, |key: &usize| *key);
            let groups = [TileGroup::new(100usize, 0, 3, "Alpha"), TileGroup::new(101usize, 3, 3, "Beta")];
            let grid = TileGrid::new("Library").groups(&groups).group_heads(GroupHeads::Rule);
            let grid = if card { grid.card() } else { grid };
            let _ = grid.show_items(ui, &source, &mut |key, _| Tile::new(format!("Tile {}", key + 1)));
        });
        fixture.room(Vec2::new(600.0, 600.0));
        fixture.settle();
        let last = fixture.by_label("Tile 3").expect("the last tile of the first group").rect;
        let next = fixture.by_label("Tile 4").expect("the first tile of the second group").rect;
        let rules: Vec<f32> = fixture
            .frame_shapes()
            .iter()
            .filter_map(|shape| match shape {
                egui::Shape::LineSegment { points: [from, to], .. }
                    if (from.y - to.y).abs() < EPS && (to.x - from.x).abs() > last.width() && from.y > last.bottom() && from.y < next.top() =>
                {
                    Some(from.y)
                }
                _ => None,
            })
            .collect();
        let [y] = rules[..] else { panic!("one divider between the groups (card {card}): {rules:?}") };
        let (over, under) = (y - last.bottom(), next.top() - y);
        // The line is snapped to whole physical pixels, which can put it up to one pixel off the middle.
        assert!((over - under).abs() <= 1.0 + EPS, "the divider sits {over} under the first group and {under} over the second (card {card})");
    }
}

/// Under `GroupHeads::Rule` a head is a divider: it paints no title, a click on it reports no group event, and a group
/// declared closed still shows its tiles; the group's title stays the heading's name.
#[craft_ui::testing::trial]
fn rule_group_heads_take_no_title_no_tab_stop_and_never_close() {
    let events = Rc::new(RefCell::new(Vec::new()));
    let held = events.clone();
    let mut fixture = Fixture::new(move |ui| {
        let keys: Vec<usize> = (0..9).collect();
        let source = keyed(&keys, |key: &usize| *key);
        let groups =
            [TileGroup::new(100usize, 0, 3, "Alpha"), TileGroup::new(101usize, 3, 3, "Beta").open(false), TileGroup::new(102usize, 6, 3, "Gamma")];
        let out = TileGrid::new("Library")
            .groups(&groups)
            .collapsible()
            .group_heads(GroupHeads::Rule)
            .show_items(ui, &source, &mut |key, _| Tile::new(format!("Tile {}", key + 1)));
        held.borrow_mut().extend(out.events);
    });
    fixture.room(Vec2::new(600.0, 600.0));
    fixture.settle();
    assert!(!fixture.texts().iter().any(|text| text.text == "Beta"), "a rule head paints no title");
    assert!(fixture.by_label("Tile 4").is_some(), "a group declared closed is open under Rule");
    let head = fixture.by_label("Beta").expect("the heading keeps its name").rect;
    fixture.click_at(head.center()).settle();
    let grouped = events
        .borrow()
        .iter()
        .any(|event| matches!(event, GridEvent::GroupOpen { .. } | GridEvent::GroupPicked { .. } | GridEvent::GroupMenu { .. }));
    assert!(!grouped, "a click on a rule reports no group event: {:?}", events.borrow());
}

const DETAIL: &str = "128 tiles";
const MORE: &str = "More tiles";

/// A grid of `tiles` tiles in the group "Alpha", followed by the tail row "More tiles", in a room `width` points wide
/// and 400 points high.
fn headed_grid(tiles: usize, width: f32) -> Fixture {
    let mut fixture = Fixture::new(move |ui| {
        let keys: Vec<usize> = (0..tiles).collect();
        let source = keyed(&keys, |key: &usize| *key);
        let groups = [TileGroup::new(1000usize, 0, tiles, "Alpha").detail(DETAIL)];
        let tail = [TailRow::new(2000usize, MORE)];
        let _ = TileGrid::new("Library").groups(&groups).tail(&tail).show_items(ui, &source, &mut |key, _| Tile::new(format!("Tile {key}")));
    });
    fixture.room(Vec2::new(width, 400.0));
    fixture.settle();
    fixture
}

/// Where a group header's detail is painted and the header's heading node lies, in a grid of `tiles` tiles in a room
/// 300 points wide and 400 points high.
fn header_detail(tiles: usize) -> (Rect, Rect) {
    let fixture = headed_grid(tiles, 300.0);
    let detail = fixture.texts().iter().find(|run| run.text == DETAIL).map(|run| run.rect).expect("the header's detail is painted");
    let head = fixture.by_label("Alpha, 128 tiles").expect("the header's heading node").rect;
    (detail, head)
}

/// While the grid scrolls, a group header ends at its scroll bar, so the detail at the header's end stays clear of it.
#[craft_ui::testing::trial]
fn a_group_header_ends_at_the_scroll_bar() {
    let (still, still_head) = header_detail(3);
    let (scrolled, scrolled_head) = header_detail(TILES);
    assert!(scrolled_head.right() < still_head.right() - 1.0, "the header ends before the bar: {scrolled_head:?} against {still_head:?}");
    assert!(scrolled.right() < still.right() - 1.0, "the detail moves clear of the bar: {scrolled:?} against {still:?}");
    assert!(scrolled.right() <= scrolled_head.right() + 0.5, "and stays inside its header: {scrolled:?} in {scrolled_head:?}");
}

/// While the grid scrolls, a header's face and a tail row's face are cut at the scroll bar, so text laid out past the
/// row's end is not painted under the bar.
#[craft_ui::testing::trial]
fn header_and_tail_faces_are_cut_at_the_scroll_bar() {
    let mut fixture = headed_grid(TILES, 300.0);
    let head = fixture.by_label("Alpha, 128 tiles").expect("the header's heading node").rect;
    let detail = fixture.texts().iter().find(|run| run.text == DETAIL).map(|run| run.clip).expect("the header's detail is painted");
    assert!(detail.right() <= head.right() + 0.5, "the detail's clip ends at the header's end: {detail:?} in {head:?}");
    let center = fixture.shown().center();
    fixture.frame(vec![pointer::moved(center), pointer::wheel(-100_000.0)]);
    fixture.settle();
    let row = fixture.by_label(MORE).expect("the tail row is in view at the end").rect;
    let label = fixture.texts().iter().find(|run| run.text == MORE).map(|run| run.clip).expect("the tail row's label is painted");
    assert!(label.right() <= row.right() + 0.5, "the tail row's clip ends at the row's end: {label:?} in {row:?}");
}

/// In a grid too narrow to hold a header beside its scroll bar, the header and the tail row take no part, so no
/// press lands on an empty row.
#[craft_ui::testing::trial]
fn a_grid_too_narrow_for_its_rows_places_no_empty_rows() {
    let mut fixture = headed_grid(TILES, 8.0);
    let empty = |target: Option<Target>| target.is_some_and(|target| target.rect.width() <= 0.0);
    assert!(!empty(fixture.by_label("Alpha, 128 tiles")), "the header is not placed with no width");
    fixture.frame(vec![pointer::moved(fixture.shown().center()), pointer::wheel(-100_000.0)]);
    fixture.settle();
    assert!(!empty(fixture.by_label(MORE)), "the tail row is not placed with no width");
}

/// A grid in a stack beside another takes its rows' height in the row's measuring run, so the stack holds the whole
/// grid and what follows it: a button under the grid takes clicks.
#[craft_ui::testing::trial]
fn a_grid_in_a_measured_stack_keeps_its_rows_and_what_follows_them() {
    let clicked = Rc::new(Cell::new(false));
    let held = clicked.clone();
    let mut fixture = Fixture::new(move |ui| {
        let keys: Vec<u64> = (0..3).collect();
        let source = keyed(&keys, |key: &u64| *key);
        Row::new().show(ui, |ui, _| {
            Stack::new().show(ui, |ui, _| {
                let _ = TileGrid::new("Boards").checks(true).max_rows(3).show_items(ui, &source, &mut |key, _| {
                    Tile::new(format!("Board {key}")).check(ToggleState::Off).thumb(ThumbAspect::SQUARE, |_, _| {})
                });
                if Button::new("Clear").show(ui).clicked() {
                    held.set(true);
                }
            });
            Stack::new().show(ui, |ui, _| {
                Text::new("Options").show(ui);
            });
        });
    });
    fixture.room(Vec2::new(800.0, 600.0));
    fixture.settle();
    let (tile, clear) = (fixture.by_label("Board 2").expect("tile").rect, fixture.by_label("Clear").expect("button"));
    assert!(clear.rect.top() >= tile.bottom(), "the button follows the grid's rows: {tile:?} {:?}", clear.rect);
    fixture.click(&clear).settle();
    assert!(clicked.get(), "the button under the grid takes a click");
}

/// Tiles of the shown grids: enough rows to scroll several views.
const TILES: usize = 120;

/// What a grid showed in its latest pass: each tile's rect, the grid's rect, and what it reported in every pass.
struct Shown {
    tiles: HashMap<usize, Rect>,
    view: Rect,
    grid: Vec<GridEvent<usize>>,
}

impl Shown {
    /// Nothing shown yet, shared between a fixture's frames and the trial.
    fn shared() -> Rc<RefCell<Self>> {
        Rc::new(RefCell::new(Shown { tiles: HashMap::new(), view: Rect::NOTHING, grid: Vec::new() }))
    }

    /// The tile whose centre is nearest `at`, and its rect.
    fn nearest(&self, at: Pos2) -> (usize, Rect) {
        let nearest = self.tiles.iter().min_by(|a, b| a.1.center().distance(at).total_cmp(&b.1.center().distance(at)));
        nearest.map(|(key, rect)| (*key, *rect)).expect("the grid shows tiles")
    }

    /// The rect tile `key` has now.
    fn tile(&self, key: usize) -> Rect {
        self.tiles.get(&key).copied().expect("the tile stays in view")
    }
}

/// A Ctrl/Cmd+wheel zoom and a Cmd/Ctrl+= step reflow the grid into another column count, and the tile under the
/// pointer keeps its top through both.
#[craft_ui::testing::trial]
fn a_wheel_zoom_keeps_the_tile_under_the_pointer_in_place() {
    let zoom = Rc::new(Cell::new(TileZoom::Ladder.default_value()));
    let shown = Shown::shared();
    let (held_zoom, held) = (zoom.clone(), shown.clone());
    let mut fixture = Fixture::new(move |ui| {
        let keys: Vec<usize> = (0..TILES).collect();
        let source = keyed(&keys, |key: &usize| *key);
        let mut value = held_zoom.get();
        held.borrow_mut().tiles.clear();
        let grid = TileGrid::new("Library").zoom(GridZoom::Bound(Bind::bound(&mut value), TileZoom::Ladder));
        let out = grid.show_items(ui, &source, &mut |key, icx| {
            held.borrow_mut().tiles.insert(*key, icx.rect);
            Tile::new(format!("Tile {key}"))
        });
        held_zoom.set(value);
        held.borrow_mut().view = out.response.response.rect;
    });
    fixture.room(Vec2::new(600.0, 400.0));
    fixture.settle();
    let view = shown.borrow().view;
    // A scrolled grid, so the kept tile has room to move either way.
    fixture.frame(vec![pointer::moved(view.center())]);
    fixture.frame(vec![pointer::wheel_lines(-2.0)]).settle();

    let (key, before) = shown.borrow().nearest(view.center());
    fixture.frame(vec![pointer::moved(before.center())]);
    let start = zoom.get();
    fixture.frame(vec![pointer::zoom_wheel(120.0)]).settle();
    assert!(zoom.get() != start, "the wheel zoom moved the bound value from {start}");
    let after = shown.borrow().tile(key);
    assert!((after.top() - before.top()).abs() <= 1.0, "the tile under the pointer keeps its top: {before:?} to {after:?}");

    let (key, _) = shown.borrow().nearest(view.center());
    let lead = shown.borrow().tile(key);
    fixture.click_at(lead.center()).settle();
    let before = shown.borrow().tile(key);
    let start = zoom.get();
    fixture.key(Key::Equals, Modifiers::COMMAND).settle();
    // Keeping the tile in place reruns the key's pass inside its frame; the rerun takes no input, so one step.
    assert_eq!(zoom.get(), TileZoom::Ladder.step(start, ZoomStep::In), "Cmd/Ctrl+= raised the bound value one step from {start}");
    let after = shown.borrow().tile(key);
    assert!((after.top() - before.top()).abs() <= 1.0, "the lead tile under the pointer keeps its top: {before:?} to {after:?}");
}

/// A drag whose tiles leave the grid's source while it is held ends with no reorder; the same drag with its tiles
/// still there reorders.
#[craft_ui::testing::trial]
fn a_drag_whose_tiles_leave_ends_without_a_reorder() {
    let keys = Rc::new(RefCell::new((0..6_usize).collect::<Vec<_>>()));
    let reorders = Rc::new(Cell::new(0_usize));
    let (held_keys, held_reorders) = (keys.clone(), reorders.clone());
    let mut fixture = Fixture::new(move |ui| {
        let keys = held_keys.borrow().clone();
        let source = keyed(&keys, |key: &usize| *key);
        let grid = TileGrid::new("Library").reorder(ReorderRule::new());
        let out = grid.show_items(ui, &source, &mut |key, _| Tile::new(format!("Tile {key}")));
        let moved = out.response.events.iter().filter(|event| matches!(event, CollectionEvent::Reorder(_))).count();
        held_reorders.set(held_reorders.get() + moved);
    });
    fixture.room(Vec2::new(600.0, 400.0));
    fixture.settle();
    let rect = |fixture: &Fixture, key: usize| fixture.by_label(&format!("Tile {key}")).expect("the tile has a node").rect;
    let (from, onto) = (rect(&fixture, 1), rect(&fixture, 3));
    let by = onto.center() + Vec2::new(onto.width() / 4.0, 0.0) - from.center();
    fixture.drag_at(from.center(), by).settle();
    assert!(reorders.get() > 0, "a drag of a tile onto a later place reorders");

    fixture.drag_at_pausing(from.center(), by, |fixture| {
        keys.borrow_mut().retain(|key| *key != 1);
        fixture.idle(2);
        reorders.set(0);
    });
    fixture.settle();
    assert_eq!(reorders.get(), 0, "a drag whose tile left the source ends without a reorder");
}

/// With rows scrolled out of view, an insert gap is named by and reports the display position of the tile it
/// precedes, sits on that tile's start edge, and no gap shows for a position out of view or past the tiles in view.
#[craft_ui::testing::trial]
fn insert_gaps_keep_document_positions_when_rows_are_virtualised() {
    let shown = Shown::shared();
    let held = shown.clone();
    let mut fixture = Fixture::new(move |ui| {
        let keys: Vec<usize> = (0..TILES).collect();
        let source = keyed(&keys, |key: &usize| *key);
        let name = |at: usize| Label::from(format!("Insert before {}", at + 1));
        held.borrow_mut().tiles.clear();
        let grid = TileGrid::new("Library").insert_gaps(&name);
        let out = grid.show_items(ui, &source, &mut |key, icx| {
            held.borrow_mut().tiles.insert(*key, icx.rect);
            Tile::new(format!("Tile {key}"))
        });
        let mut seen = held.borrow_mut();
        seen.view = out.response.response.rect;
        seen.grid.extend(out.events);
    });
    fixture.room(Vec2::new(600.0, 300.0));
    fixture.settle();
    let first_gap = fixture.by_label("Insert before 1").expect("the first gap").rect;
    let first_tile = shown.borrow().tile(0);
    assert!(first_gap.width() >= first_tile.width() / 8.0, "the insert control must be discoverable: {first_gap:?} beside {first_tile:?}");
    let view = shown.borrow().view;
    fixture.frame(vec![pointer::moved(view.center())]);
    for _ in 0..4 {
        fixture.frame(vec![pointer::wheel_lines(-3.0)]).idle(1);
    }
    fixture.settle();

    let first = {
        let shown = shown.borrow();
        let inside = shown.tiles.iter().filter(|(_, rect)| rect.top() >= view.top() && rect.bottom() <= view.bottom());
        inside.map(|(key, _)| *key).min().expect("whole tiles show in the view")
    };
    assert!(first > 0, "the first rows scrolled out of view");
    assert!(fixture.by_label("Insert before 1").is_none(), "no gap shows before a tile out of view");
    assert!(fixture.by_label(&format!("Insert before {}", TILES + 1)).is_none(), "no end gap shows while the last tile is out of view");
    let gap = fixture.by_label(&format!("Insert before {}", first + 1)).expect("the first whole tile in view has a gap before it");
    let tile = shown.borrow().tile(first);
    let edge = gap.rect.center();
    assert!(
        (edge.x - tile.left()).abs() < tile.width() / 2.0 && tile.y_range().contains(edge.y),
        "the gap sits on the tile's start edge: {:?} beside {tile:?}",
        gap.rect
    );

    shown.borrow_mut().grid.clear();
    fixture.click(&gap).settle();
    let inserts: Vec<usize> =
        shown.borrow().grid.iter().filter_map(|event| if let GridEvent::Insert { at, .. } = event { Some(*at) } else { None }).collect();
    assert_eq!(inserts, [first], "the gap reports the display position it inserts before, not a row index");
}

/// An insert gap at rest is drawn muted: its circle's stroke differs from the one the pointer's gap takes.
#[craft_ui::testing::trial]
fn an_insert_gap_at_rest_is_muted() {
    let mut fixture = Fixture::new(move |ui| {
        let keys: Vec<usize> = (0..4).collect();
        let source = keyed(&keys, |key: &usize| *key);
        let name = |at: usize| Label::from(format!("Insert before {}", at + 1));
        let _ = TileGrid::new("Library").insert_gaps(&name).show_items(ui, &source, &mut |key, _| Tile::new(format!("Tile {key}")));
    });
    fixture.room(Vec2::new(600.0, 300.0));
    fixture.frame(vec![pointer::moved(egui::Pos2::new(590.0, 290.0))]).settle();
    fn strokes(shapes: &[egui::Shape]) -> Vec<egui::Color32> {
        shapes
            .iter()
            .filter_map(|shape| match shape {
                egui::Shape::Circle(circle) if circle.stroke.width > 0.0 => Some(circle.stroke.color),
                _ => None,
            })
            .collect()
    }
    let rest = strokes(&fixture.frame_shapes());
    assert!(!rest.is_empty(), "the gaps draw their circles");
    let gap = fixture.by_label("Insert before 1").expect("the first gap").rect;
    fixture.frame(vec![pointer::moved(gap.center())]).settle();
    let hovered = strokes(&fixture.frame_shapes());
    assert!(hovered.iter().any(|color| !rest.contains(color)), "the gap under the pointer is drawn in another colour: {rest:?} / {hovered:?}");
}
