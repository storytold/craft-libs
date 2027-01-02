//! The tile grid's own keys and gestures: Bridge's rating and zoom keys, and the slow click that renames.

use craft_behavior::{EditEvent, Selection, keyed};
use craft_ui::contract::{Bind, CollectionEvent, Props as _, ShowCollection as _};
use craft_ui::testing::focus::AccessActionKind;
use craft_ui::testing::{Fixture, pointer, trial};
use craft_ui::tile_grid::{CaptionPlace, GridEvent, GridZoom, RatingKeys, Tile, TileGrid, TileGroup, TileZoom};
use egui::{Key, Modifiers, Vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const NAMES: [&str; 4] = ["Tile 1", "Tile 2", "Tile 3", "Tile 4"];

#[trial]
fn keyboard_selects_a_selectable_group_header() {
    let selected = Rc::new(RefCell::new(Selection::single(1_usize)));
    let held = selected.clone();
    let mut fixture = Fixture::new(move |ui| {
        let keys = [1_usize, 2];
        let source = keyed(&keys, |key: &usize| *key);
        let groups = [TileGroup::new(0, 0, 2, "Folder").selectable()];
        let mut selection = held.borrow_mut();
        let _ =
            TileGrid::new("Library")
                .groups(&groups)
                .collapsible()
                .selection(Bind::bound(&mut *selection))
                .show_items(ui, &source, &mut |_, _| Tile::new("Tile"));
    });
    fixture.room(Vec2::new(600.0, 400.0)).settle();
    fixture.key(Key::Tab, Modifiers::NONE).idle(2);
    fixture.key(Key::Home, Modifiers::NONE).idle(2);
    fixture.key(Key::ArrowUp, Modifiers::NONE).idle(2);
    assert_eq!(selected.borrow().items, [0], "the header is selected when the lead reaches it");
    fixture.key(Key::ArrowDown, Modifiers::SHIFT).idle(2);
    assert_eq!(selected.borrow().items, [0, 1], "a range includes the selectable header");
}

/// In one column Up and Down go past a tile that can't take the lead.
#[trial]
fn arrows_in_one_column_skip_a_disabled_tile() {
    struct Tiles;
    impl craft_behavior::DisplayOrder<usize> for Tiles {
        fn len(&self) -> usize {
            3
        }
        fn key(&self, at: usize) -> usize {
            at
        }
        fn enabled(&self, at: usize) -> bool {
            at != 1
        }
    }
    impl craft_behavior::ItemSource<usize> for Tiles {}
    let seen = Rc::new(RefCell::new(Vec::new()));
    let held = seen.clone();
    let mut fixture = Fixture::new(move |ui| {
        let out = TileGrid::new("Library")
            .column_rule(craft_ui::tile_grid::ColumnRule::Exactly(1))
            .show_items(ui, &Tiles, &mut |&at, _| Tile::new(NAMES[at]));
        held.borrow_mut().extend(out.response.events);
    });
    fixture.room(Vec2::new(300.0, 1200.0)).settle();
    fixture.key(Key::Tab, Modifiers::NONE).idle(2);
    for (key, to) in [(Key::Home, 0), (Key::ArrowDown, 2), (Key::ArrowUp, 0)] {
        seen.borrow_mut().clear();
        fixture.key(key, Modifiers::NONE).idle(2);
        let moved = seen.borrow().iter().any(|event| matches!(event, CollectionEvent::LeadMoved { key, .. } if *key == to));
        assert!(moved || key == Key::Home, "{key:?} goes to tile {to}: {:?}", seen.borrow());
    }
}

#[trial]
fn keyboard_lead_on_a_group_header_is_reported() {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let held = seen.clone();
    let mut fixture = Fixture::new(move |ui| {
        let keys = [1_usize, 2];
        let source = keyed(&keys, |key: &usize| *key);
        let groups = [TileGroup::new(0, 0, 2, "Folder")];
        let out = TileGrid::new("Library").groups(&groups).collapsible().show_items(ui, &source, &mut |_, _| Tile::new("Tile"));
        held.borrow_mut().extend(out.response.events);
    });
    fixture.room(Vec2::new(600.0, 400.0)).settle();
    fixture.key(Key::Tab, Modifiers::NONE).idle(2);
    fixture.key(Key::Home, Modifiers::NONE).idle(2);
    fixture.key(Key::ArrowUp, Modifiers::NONE).idle(2);
    assert!(seen.borrow().iter().any(|event| matches!(event, CollectionEvent::LeadMoved { key: 0, .. })));
}

/// What the grid reported, kept across frames, and the zoom value a bound grid writes.
#[derive(Default)]
struct Seen {
    grid: Vec<GridEvent<usize>>,
    collection: Vec<CollectionEvent<usize, craft_ui::tile_grid::TilePartEvent>>,
    zoom: f64,
}

/// A four-tile grid `make` builds over the zoom value the rig keeps, which starts at the ladder's default.
fn rig(make: for<'z> fn(&'z mut f64) -> TileGrid<'z, usize>) -> (Fixture, Rc<RefCell<Seen>>) {
    let seen = Rc::new(RefCell::new(Seen { zoom: TileZoom::Ladder.default_value(), ..Seen::default() }));
    let held = seen.clone();
    let mut fixture = Fixture::new(move |ui| {
        let keys = [0_usize, 1, 2, 3];
        let source = keyed(&keys, |key: &usize| *key);
        let mut zoom = held.borrow().zoom;
        let out = make(&mut zoom).show_items(ui, &source, &mut |key, _| Tile::new(NAMES[*key]));
        let mut seen = held.borrow_mut();
        seen.zoom = zoom;
        seen.grid.extend(out.events);
        seen.collection.extend(out.response.events);
    });
    fixture.room(Vec2::new(600.0, 400.0));
    fixture.settle();
    (fixture, seen)
}

/// The ladder zoom bound to `zoom`.
fn bound(zoom: &mut f64) -> GridZoom<'_> {
    GridZoom::Bound(Bind::bound(zoom), TileZoom::Ladder)
}

/// With Bridge's keys, Cmd/Ctrl with a digit rates the selected tile and with 0 clears it, leaving the zoom alone;
/// Cmd/Ctrl with `=` raises the bound zoom and with `-` lowers it. Without the rating keys, Cmd/Ctrl+0 returns the
/// zoom to its default.
#[trial]
fn command_digits_rate_and_command_equals_and_minus_zoom() {
    let (mut fixture, seen) = rig(|zoom| TileGrid::new("Library").rating_keys(RatingKeys::CommandDigits).zoom(bound(zoom)));
    fixture.key(Key::Tab, Modifiers::NONE).idle(2);
    fixture.key(Key::ArrowRight, Modifiers::NONE).idle(2);
    seen.borrow_mut().grid.clear();
    let start = seen.borrow().zoom;
    for key in [Key::Num3, Key::Num0] {
        fixture.key(key, Modifiers::COMMAND).idle(1);
    }
    let reported: Vec<String> = std::mem::take(&mut seen.borrow_mut().grid)
        .into_iter()
        .map(|event| match event {
            GridEvent::Rate { keys, rating, .. } => format!("rate {keys:?} {rating}"),
            other => format!("{other:?}"),
        })
        .collect();
    assert_eq!(reported, ["rate [0] 3", "rate [0] 0"], "the selected tile is rated, then cleared");
    assert_eq!(seen.borrow().zoom, start, "Cmd/Ctrl+0 is a rating key here and leaves the zoom");
    fixture.key(Key::Equals, Modifiers::COMMAND).idle(1);
    let raised = seen.borrow().zoom;
    assert!(raised > start, "Cmd/Ctrl+= raises the zoom: {start} to {raised}");
    fixture.key(Key::Minus, Modifiers::COMMAND).idle(1);
    let lowered = seen.borrow().zoom;
    assert!(lowered < raised, "Cmd/Ctrl+- lowers it: {raised} to {lowered}");
    assert!(seen.borrow().grid.is_empty(), "a zoom step is no grid event: {:?}", seen.borrow().grid);

    let (mut fixture, seen) = rig(|zoom| TileGrid::new("Library").zoom(bound(zoom)));
    fixture.key(Key::Tab, Modifiers::NONE).idle(2);
    fixture.key(Key::Equals, Modifiers::COMMAND).idle(1);
    fixture.key(Key::Equals, Modifiers::COMMAND).idle(1);
    assert!(seen.borrow().zoom > TileZoom::Ladder.default_value(), "two steps in leave the default");
    fixture.key(Key::Num0, Modifiers::COMMAND).idle(1);
    assert_eq!(seen.borrow().zoom, TileZoom::Ladder.default_value(), "without rating keys Cmd/Ctrl+0 returns the zoom to its default");
    assert!(seen.borrow().grid.is_empty(), "and rates nothing: {:?}", seen.borrow().grid);
}

/// A click on the caption of the only selected tile opens its rename once the double-click interval passes; a double
/// click there activates the tile and opens no rename.
#[trial]
fn a_slow_click_on_the_caption_renames_and_a_double_click_activates() {
    let (mut fixture, seen) = rig(|_| TileGrid::new("Library").rename(true));
    let tile = fixture.by_label("Tile 2").expect("the tile has a node");
    // The caption band runs under the picture, inside the card's bottom inset.
    let caption = tile.rect.center_bottom() - Vec2::new(0.0, 10.0);
    let renames = |seen: &Rc<RefCell<Seen>>| {
        seen.borrow().collection.iter().filter(|event| matches!(event, CollectionEvent::Rename(EditEvent::Begin { .. }))).count()
    };
    fixture.click_at(caption);
    fixture.advance(1.0).idle(1);
    fixture.click_at(caption);
    assert_eq!(renames(&seen), 0, "the rename waits for the double-click interval");
    fixture.advance(1.0).idle(2);
    assert_eq!(renames(&seen), 1, "a slow second click on the caption renames the tile");

    let (mut fixture, seen) = rig(|_| TileGrid::new("Library").rename(true));
    fixture.click_at(caption);
    fixture.advance(1.0).idle(1);
    fixture.click_at(caption).click_at(caption);
    fixture.advance(1.0).idle(2);
    let activated = seen.borrow().collection.iter().any(|event| matches!(event, CollectionEvent::Activate(1)));
    assert!(activated && renames(&seen) == 0, "a double click activates and opens no rename");
}

/// A tile without a caption has no label to click: a slow second click on it opens no rename, a double click activates
/// it, and F2 renames it.
#[trial]
fn a_slow_click_on_a_tile_without_a_caption_opens_no_rename() {
    let (mut fixture, seen) = rig(|_| TileGrid::new("Library").caption(CaptionPlace::None).rename(true));
    let tile = fixture.by_label("Tile 2").expect("the tile has a node").rect.center();
    let renames = |seen: &Rc<RefCell<Seen>>| {
        seen.borrow().collection.iter().filter(|event| matches!(event, CollectionEvent::Rename(EditEvent::Begin { .. }))).count()
    };
    let activated = |seen: &Rc<RefCell<Seen>>| seen.borrow().collection.iter().any(|event| matches!(event, CollectionEvent::Activate(1)));
    fixture.click_at(tile);
    fixture.advance(1.0).idle(1);
    fixture.click_at(tile);
    fixture.advance(1.0).idle(2);
    assert_eq!(renames(&seen), 0, "a slow second click on the picture opens no rename");
    assert!(!activated(&seen), "two slow clicks are no double click");

    fixture.click_at(tile).click_at(tile);
    fixture.advance(1.0).idle(2);
    assert!(activated(&seen) && renames(&seen) == 0, "a double click activates and opens no rename");

    fixture.key(Key::F2, Modifiers::NONE).idle(2);
    assert_eq!(renames(&seen), 1, "F2 renames the selected tile");
}

/// A tile's rename ends when the app closes the group the tile is in, so Enter on a tile still shown activates it.
#[trial]
fn closing_the_group_of_a_renamed_tile_ends_the_rename() {
    let open = Rc::new(std::cell::Cell::new(true));
    let seen = Rc::new(RefCell::new(Vec::new()));
    let (shown, held) = (open.clone(), seen.clone());
    let mut fixture = Fixture::new(move |ui| {
        let keys = [0_usize, 1, 2, 3];
        let source = keyed(&keys, |key: &usize| *key).with_text(|key| NAMES[*key].into());
        let groups = [TileGroup::new(10, 0, 2, "First").open(shown.get()), TileGroup::new(20, 2, 2, "Second")];
        let out = TileGrid::new("Library").groups(&groups).rename(true).show_items(ui, &source, &mut |key, _| Tile::new(NAMES[*key]));
        held.borrow_mut().extend(out.response.events);
    });
    fixture.room(Vec2::new(600.0, 400.0)).settle();
    let first = fixture.by_label("Tile 1").expect("the tile has a node");
    fixture.click(&first).settle();
    fixture.key(Key::F2, Modifiers::NONE).settle();
    assert!(seen.borrow().iter().any(|event| matches!(event, CollectionEvent::Rename(EditEvent::Begin { .. }))), "F2 renames the selected tile");
    fixture.type_text("Draft");
    open.set(false);
    fixture.settle();
    let restored: Vec<String> = seen
        .borrow()
        .iter()
        .filter_map(|event| match event {
            CollectionEvent::Rename(EditEvent::Cancel { before: Some(craft_behavior::Mixed::Same(before)), .. }) => Some(before.name.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(restored, ["Tile 1"], "closing the tile's group ends its rename and restores the tile's name, not the draft");
    seen.borrow_mut().clear();
    let last = fixture.by_label("Tile 4").expect("the tile has a node");
    fixture.click(&last).settle();
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    let activated: Vec<usize> =
        seen.borrow().iter().filter_map(|event| if let CollectionEvent::Activate(key) = event { Some(*key) } else { None }).collect();
    assert_eq!(activated, [3], "Enter activates the shown tile once the hidden tile's rename has ended");
}

/// Tab in a tile's rename continues on the next shown tile, past the tiles of a closed group.
#[trial]
fn tab_in_a_rename_skips_the_tiles_of_a_closed_group() {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let held = seen.clone();
    let mut fixture = Fixture::new(move |ui| {
        let keys = [0_usize, 1, 2, 3];
        let source = keyed(&keys, |key: &usize| *key).with_text(|key| NAMES[*key].into());
        let groups = [TileGroup::new(10, 0, 1, "First"), TileGroup::new(20, 1, 2, "Second").open(false), TileGroup::new(30, 3, 1, "Third")];
        let out = TileGrid::new("Library").groups(&groups).rename(true).show_items(ui, &source, &mut |key, _| Tile::new(NAMES[*key]));
        held.borrow_mut().extend(out.response.events);
    });
    fixture.room(Vec2::new(600.0, 400.0)).settle();
    let first = fixture.by_label("Tile 1").expect("the tile has a node");
    fixture.click(&first).settle();
    fixture.key(Key::F2, Modifiers::NONE).settle();
    seen.borrow_mut().clear();
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    let begun: Vec<usize> = seen
        .borrow()
        .iter()
        .filter_map(|event| match event {
            CollectionEvent::Rename(EditEvent::Begin { before: craft_behavior::Mixed::Same(before), .. }) => Some(before.key),
            _ => None,
        })
        .collect();
    assert_eq!(begun, [3], "Tab renames the next shown tile, and opens no rename on a hidden one");
}

/// Enter does not activate a lead tile whose group the app closed, nor the grid itself.
#[trial]
fn enter_does_not_activate_a_lead_in_a_closed_group() {
    let open = Rc::new(std::cell::Cell::new(true));
    let seen = Rc::new(RefCell::new(Vec::new()));
    let clicks = Rc::new(std::cell::Cell::new(0_usize));
    let (shown, held, counted) = (open.clone(), seen.clone(), clicks.clone());
    let mut fixture = Fixture::new(move |ui| {
        let keys = [0_usize, 1, 2, 3];
        let source = keyed(&keys, |key: &usize| *key);
        let groups = [TileGroup::new(10, 0, 2, "First").open(shown.get()), TileGroup::new(20, 2, 2, "Second")];
        let out = TileGrid::new("Library").groups(&groups).show_items(ui, &source, &mut |key, _| Tile::new(NAMES[*key]));
        if craft_ui::contract::clicked(&out.response.response) {
            counted.set(counted.get() + 1);
        }
        held.borrow_mut().extend(out.response.events);
    });
    fixture.room(Vec2::new(600.0, 400.0)).settle();
    let first = fixture.by_label("Tile 1").expect("the tile has a node");
    fixture.click(&first).settle();
    open.set(false);
    fixture.settle();
    seen.borrow_mut().clear();
    clicks.set(0);
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    let activated: Vec<usize> =
        seen.borrow().iter().filter_map(|event| if let CollectionEvent::Activate(key) = event { Some(*key) } else { None }).collect();
    assert!(activated.is_empty(), "Enter activates no tile hidden in a closed group: {activated:?}");
    assert_eq!(clicks.get(), 0, "and does not activate the grid either");
}

/// F2 on a lead tile whose group the app closed opens no rename, since the tile has no editor.
#[trial]
fn f2_on_a_lead_in_a_closed_group_opens_no_rename() {
    let open = Rc::new(std::cell::Cell::new(true));
    let seen = Rc::new(RefCell::new(Vec::new()));
    let (shown, held) = (open.clone(), seen.clone());
    let mut fixture = Fixture::new(move |ui| {
        let keys = [0_usize, 1, 2, 3];
        let source = keyed(&keys, |key: &usize| *key).with_text(|key| NAMES[*key].into());
        let groups = [TileGroup::new(10, 0, 2, "First").open(shown.get()), TileGroup::new(20, 2, 2, "Second")];
        let out = TileGrid::new("Library").groups(&groups).rename(true).show_items(ui, &source, &mut |key, _| Tile::new(NAMES[*key]));
        held.borrow_mut().extend(out.response.events);
    });
    fixture.room(Vec2::new(600.0, 400.0)).settle();
    let first = fixture.by_label("Tile 1").expect("the tile has a node");
    fixture.click(&first).settle();
    open.set(false);
    fixture.settle();
    seen.borrow_mut().clear();
    fixture.key(Key::F2, Modifiers::NONE).settle();
    let renames = seen.borrow().iter().filter(|event| matches!(event, CollectionEvent::Rename(_))).count();
    assert_eq!(renames, 0, "F2 opens no rename on a tile hidden in a closed group");
}

/// `request_rename` for a tile in a closed group opens no rename and leaves the lead on the shown tile.
#[trial]
fn a_requested_rename_of_a_hidden_tile_does_nothing() {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let grid = Rc::new(std::cell::Cell::new(None));
    let (held, id) = (seen.clone(), grid.clone());
    let mut fixture = Fixture::new(move |ui| {
        let keys = [0_usize, 1, 2, 3];
        let source = keyed(&keys, |key: &usize| *key).with_text(|key| NAMES[*key].into());
        let groups = [TileGroup::new(10, 0, 2, "First").open(false), TileGroup::new(20, 2, 2, "Second")];
        let out = TileGrid::new("Library").groups(&groups).rename(true).show_items(ui, &source, &mut |key, _| Tile::new(NAMES[*key]));
        id.set(Some(out.response.response.id));
        held.borrow_mut().extend(out.response.events);
    });
    fixture.room(Vec2::new(600.0, 400.0)).settle();
    let last = fixture.by_label("Tile 4").expect("the tile has a node");
    fixture.click(&last).settle();
    seen.borrow_mut().clear();
    let grid_id = grid.get().expect("the grid was shown");
    craft_ui::contract::request_rename(fixture.ctx(), grid_id, &0_usize);
    fixture.settle();
    let renames = seen.borrow().iter().filter(|event| matches!(event, CollectionEvent::Rename(_))).count();
    assert_eq!(renames, 0, "a request to rename a hidden tile opens no rename");
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    let activated: Vec<usize> =
        seen.borrow().iter().filter_map(|event| if let CollectionEvent::Activate(key) = event { Some(*key) } else { None }).collect();
    assert_eq!(activated, [3], "the lead stays on the shown tile, so Enter activates it");
}

/// A double click on the grid's background reports `EmptyActivated`; a double click on a tile activates it instead.
#[trial]
fn a_double_click_on_the_background_activates_the_empty_space() {
    let (mut fixture, seen) = rig(|_| TileGrid::new("Library"));
    let tile = fixture.by_label("Tile 2").expect("the tile has a node").rect;
    let empty_space = egui::pos2(tile.center().x, tile.max.y + 80.0);
    let count = |seen: &Rc<RefCell<Seen>>, of: fn(&CollectionEvent<usize, craft_ui::tile_grid::TilePartEvent>) -> bool| {
        seen.borrow().collection.iter().filter(|event| of(event)).count()
    };
    fixture.click_at(empty_space).click_at(empty_space).idle(1);
    assert_eq!(count(&seen, |event| matches!(event, CollectionEvent::EmptyActivated { .. })), 1, "the background's double click is reported once");
    assert_eq!(count(&seen, |event| matches!(event, CollectionEvent::Activate(_))), 0, "no tile activates");
    fixture.advance(1.0).idle(1);
    fixture.click_at(tile.center()).click_at(tile.center()).idle(1);
    assert_eq!(count(&seen, |event| matches!(event, CollectionEvent::Activate(1))), 1, "a double click on a tile activates it");
    assert_eq!(count(&seen, |event| matches!(event, CollectionEvent::EmptyActivated { .. })), 1, "and is no background double click");
}

/// One wheel notch over a grid that overflows scrolls a third of its view.
#[trial]
fn a_wheel_notch_scrolls_a_third_of_the_view() {
    let seen = Rc::new(RefCell::new((0..40usize).map(|_| egui::Rect::NOTHING).collect::<Vec<_>>()));
    let held = seen.clone();
    let view = Rc::new(std::cell::Cell::new(egui::Rect::NOTHING));
    let shown = view.clone();
    let mut fixture = Fixture::new(move |ui| {
        let keys: Vec<usize> = (0..40).collect();
        let source = keyed(&keys, |key: &usize| *key);
        let out = TileGrid::new("Library").show_items(ui, &source, &mut |key, icx| {
            held.borrow_mut()[*key] = icx.rect;
            Tile::new(format!("Tile {key}"))
        });
        shown.set(out.response.response.rect);
    });
    fixture.room(Vec2::new(600.0, 300.0));
    fixture.settle();
    let top = seen.borrow()[0].min.y;
    fixture.frame(vec![pointer::moved(view.get().center())]);
    fixture.frame(vec![pointer::wheel_lines(-1.0)]).idle(2);
    let moved = top - seen.borrow()[0].min.y;
    let share = moved / view.get().height();
    assert!((0.3..0.37).contains(&share), "one notch scrolls a third of the view: {moved} of {}", view.get().height());
}

/// Stars clicked on a selected tile rate every selected tile; on a tile outside the selection they rate that tile
/// alone. A selected tile shows its badge bar, so its stars can be clicked without hovering it first.
#[trial]
fn stars_on_a_selected_tile_rate_the_selection() {
    let seen = Rc::new(RefCell::new(Seen::default()));
    let held = seen.clone();
    let mut fixture = Fixture::new(move |ui| {
        let keys = [0_usize, 1, 2, 3];
        let source = keyed(&keys, |key: &usize| *key);
        let out = TileGrid::new("Library").show_items(ui, &source, &mut |key, _| Tile::new(NAMES[*key]).rating(0));
        held.borrow_mut().grid.extend(out.events);
    });
    fixture.room(Vec2::new(600.0, 400.0));
    fixture.settle();
    for (name, mods) in [("Tile 1", Modifiers::NONE), ("Tile 2", Modifiers::SHIFT)] {
        let tile = fixture.by_label(name).expect("the tile has a node");
        fixture.hold(mods).click(&tile).hold(Modifiers::NONE).settle();
    }
    let stars = fixture.by_label("Rating of Tile 2").expect("a selected tile shows its stars");
    fixture.access(AccessActionKind::SetValue(4.0), &stars).settle();
    let rated: Vec<(Vec<usize>, u8)> = seen
        .borrow()
        .grid
        .iter()
        .filter_map(|event| if let GridEvent::Rate { keys, rating, .. } = event { Some((keys.clone(), *rating)) } else { None })
        .collect();
    assert_eq!(rated, [(vec![0, 1], 4)], "SetValue reports one rating for the selection");

    seen.borrow_mut().grid.clear();
    fixture.click(&stars).settle();
    let tile = fixture.by_label("Tile 4").expect("the tile has a node");
    fixture.frame(vec![pointer::moved(tile.rect.center())]).settle();
    let stars = fixture.by_label("Rating of Tile 4").expect("the hovered tile shows its stars");
    fixture.click(&stars).settle();
    let rated: Vec<Vec<usize>> =
        seen.borrow().grid.iter().filter_map(|event| if let GridEvent::Rate { keys, .. } = event { Some(keys.clone()) } else { None }).collect();
    assert_eq!(rated, [vec![0, 1], vec![3]], "the selection is rated together, an unselected tile alone");
}

/// Assistive technology steps a tile's stars and sets them to a number, which is kept within the stars there are.
#[trial]
fn assistive_technology_rates_a_tile() {
    let seen = Rc::new(RefCell::new(Seen::default()));
    let held = seen.clone();
    let mut fixture = Fixture::new(move |ui| {
        let keys = [0_usize, 1];
        let source = keyed(&keys, |key: &usize| *key);
        let out = TileGrid::new("Library").show_items(ui, &source, &mut |key, _| Tile::new(NAMES[*key]).rating(2));
        held.borrow_mut().grid.extend(out.events);
    });
    fixture.room(Vec2::new(600.0, 400.0));
    fixture.settle();
    let tile = fixture.by_label("Tile 1, 2 stars").expect("the tile has a node");
    fixture.click(&tile).settle();
    let stars = fixture.by_label("Rating of Tile 1").expect("a selected tile shows its stars");
    for (request, expected) in [
        (AccessActionKind::Increment, Some(3)),
        (AccessActionKind::Decrement, Some(1)),
        (AccessActionKind::SetValue(3.6), Some(4)),
        (AccessActionKind::SetValue(-1.0), Some(0)),
        (AccessActionKind::SetValue(9.0), Some(5)),
        (AccessActionKind::SetValue(f64::NAN), None),
    ] {
        seen.borrow_mut().grid.clear();
        fixture.access(request, &stars).settle();
        let rated: Vec<(Vec<usize>, u8)> = seen
            .borrow()
            .grid
            .iter()
            .filter_map(|event| if let GridEvent::Rate { keys, rating, .. } = event { Some((keys.clone(), *rating)) } else { None })
            .collect();
        assert_eq!(rated, expected.map(|rating| (vec![0], rating)).into_iter().collect::<Vec<_>>(), "{expected:?}");
    }
}

#[trial]
fn assistive_technology_cannot_rate_a_tile_whose_rating_became_uneditable() {
    let editable = (true, true, false);
    let state = Rc::new(Cell::new(editable));
    let shown = Rc::clone(&state);
    let seen = Rc::new(RefCell::new(Vec::new()));
    let held = Rc::clone(&seen);
    let mut fixture = Fixture::new(move |ui| {
        let keys = [0_usize];
        let source = keyed(&keys, |key: &usize| *key);
        let (has_rating, enabled, read_only) = shown.get();
        let out = TileGrid::new("Library").show_items(ui, &source, &mut |_, _| {
            let tile = Tile::new(NAMES[0]).enabled(enabled).read_only(read_only);
            if has_rating { tile.rating(2) } else { tile }
        });
        held.borrow_mut().extend(out.events);
    });
    fixture.room(Vec2::new(600.0, 400.0));
    for (reason, uneditable) in [("rating removed", (false, true, false)), ("disabled", (true, false, false)), ("read-only", (true, true, true))] {
        for request in [AccessActionKind::Increment, AccessActionKind::Decrement, AccessActionKind::SetValue(4.0)] {
            state.set(editable);
            fixture.settle();
            let stars = fixture.by_label("Rating of Tile 1").expect("the editable tile shows its stars");
            seen.borrow_mut().clear();
            state.set(uneditable);
            fixture.access(request, &stars);
            assert!(!seen.borrow().iter().any(|event| matches!(event, GridEvent::Rate { .. })), "{reason}: {request:?}");
        }
        if uneditable.0 {
            fixture.settle();
            seen.borrow_mut().clear();
            let stars = fixture.by_label("Rating of Tile 1").expect("the tile still shows its stars");
            fixture.click(&stars).settle();
            assert!(!seen.borrow().iter().any(|event| matches!(event, GridEvent::Rate { .. })), "{reason}: pointer click");
        }
    }
}
