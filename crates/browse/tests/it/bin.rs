//! `MediaBin` drops from another list and the List view's status marks.

use std::cell::RefCell;
use std::rc::Rc;

use craft_behavior::keyed;
use craft_behavior::{ColumnKey, ColumnWidth, Selection};
use craft_browse::ui::bin::{BinEntry, BinItem, BinModel, BinView, OpenHow};
use craft_browse::ui::{BinEvent, BinState, MediaBin};
use craft_ui::contract::{Bind, ColumnSort, ColumnSpec, ListDrag, ShowCollection as _};
use craft_ui::list::{List, ListRow};
use craft_ui::testing::{Fixture, trial};
use craft_ui::tile_grid::{TileStatus, TileWords};
use egui::{Key, Modifiers, vec2};

/// Bin 1 holds the bin 3 and the item 10; bin 2 holds the item 20.
struct Project;

impl BinModel<u32> for Project {
    fn children(&self, parent: Option<&u32>, out: &mut Vec<BinEntry<u32>>) {
        match parent {
            None => out.extend([BinEntry::Bin(1), BinEntry::Bin(2)]),
            Some(1) => out.extend([BinEntry::Bin(3), BinEntry::Item(10)]),
            Some(2) => out.push(BinEntry::Item(20)),
            _ => {}
        }
    }

    fn item(&self, key: &u32, item: &mut BinItem) {
        item.name = match key {
            1 => "Footage",
            2 => "Archive",
            3 => "Interviews",
            10 => "Beach.mov",
            _ => "Old beach.mov",
        }
        .to_owned();
    }

    fn cell(&self, _: &u32, _: &ColumnKey) -> String {
        String::new()
    }

    fn is_bin(&self, key: &u32) -> bool {
        *key < 10
    }

    fn parent(&self, key: &u32) -> Option<u32> {
        match key {
            3 | 10 => Some(1),
            20 => Some(2),
            _ => None,
        }
    }

    fn count(&self, bin: &u32) -> usize {
        usize::from(*bin != 3)
    }
}

/// The bin `into` the drop of item 20 reported, dropped from another list on the bin showing bin 1 in `view` at
/// `down` points under the Beach.mov row; `None` when it reported no drop.
fn dropped(view: BinView, down: f32) -> Option<Option<u32>> {
    let seen: Rc<RefCell<Vec<BinEvent<u32>>>> = Rc::default();
    let events = seen.clone();
    let mut state = BinState::<u32> { shown: Some(1), ..Default::default() };
    state.settings.view = view;
    let mut fixture = Fixture::new(move |ui| {
        let other = [20u32];
        let _ = List::<u32>::new("Other").natural_height(true).drag_payload(|drag: &ListDrag<u32>| Some(drag.clone())).show_items(
            ui,
            &keyed(&other, |n: &u32| *n),
            &mut |_, _| ListRow::new("Old beach.mov"),
        );
        events.borrow_mut().extend(MediaBin::new("Project", Bind::bound(&mut state), &Project).show(ui).events);
    });
    fixture.room(vec2(600.0, 700.0)).settle();
    let from = fixture.by_label("Old beach.mov").expect("the other list's row").center();
    let to = fixture.by_label("Beach.mov").expect("the bin's item").center() + vec2(0.0, down);
    fixture.drag_at(from, to - from).settle();
    seen.borrow().iter().find_map(|event| match event {
        BinEvent::Drop { items, into } if items == &[20] => Some(*into),
        _ => None,
    })
}

/// The host names a row's whole key tail, so a kind of bin of its own (a search bin) keeps its own key in the List and
/// Icon views, beside a plain bin's.
#[trial]
fn a_rows_key_tail_is_the_hosts() {
    for view in [BinView::List, BinView::Icon] {
        let mut state = BinState::<u32>::default();
        state.settings.view = view;
        let mut fixture = Fixture::new(move |ui| {
            let tail = |key: &u32| if *key == 2 { format!("searchBin.{key}") } else { format!("bin.{key}") };
            let _ = MediaBin::new("Project", Bind::bound(&mut state), &Project).automation_prefix("project").item_key(tail).show(ui);
        });
        fixture.room(vec2(600.0, 700.0)).settle();
        let tree = fixture.tree();
        assert_eq!(tree.find_key("project.searchBin.2").len(), 1, "{view:?}: the host's tail names its search bin");
        assert_eq!(tree.find_key("project.bin.1").len(), 1, "{view:?}: and its plain bin");
        assert!(tree.find_key("project.bin.2").is_empty(), "{view:?}: no tail of the bin's own beside the host's");
    }
}

/// A search in the List view keeps the tree: each match shows under its bin, every bin shows open, and an item that
/// does not match is left out.
#[trial]
fn a_list_search_shows_each_match_under_its_open_bin() {
    let mut state = BinState::<u32> { search: "old".to_owned(), ..Default::default() };
    let mut fixture = Fixture::new(move |ui| {
        let _ = MediaBin::new("Project", Bind::bound(&mut state), &Project).show(ui);
    });
    fixture.room(vec2(600.0, 700.0)).settle();
    let row = |label: &str| fixture.by_label(label).map(|rect| rect.center().y);
    let (archive, matched) = (row("Archive").expect("the match's bin shows"), row("Old beach.mov").expect("the match shows"));
    assert!(matched > archive, "the match sits under its bin");
    assert!(row("Footage").is_some() && row("Interviews").is_some(), "every bin shows, the nested one under its open bin");
    assert!(row("Beach.mov").is_none(), "an item that does not match is left out");
}

/// `Project` with Beach.mov unreadable.
struct Unreadable;

impl BinModel<u32> for Unreadable {
    fn children(&self, parent: Option<&u32>, out: &mut Vec<BinEntry<u32>>) {
        Project.children(parent, out);
    }

    fn item(&self, key: &u32, item: &mut BinItem) {
        Project.item(key, item);
        if *key == 10 {
            item.status = TileStatus::Unreadable;
        }
    }

    fn cell(&self, key: &u32, column: &ColumnKey) -> String {
        Project.cell(key, column)
    }

    fn is_bin(&self, key: &u32) -> bool {
        Project.is_bin(key)
    }

    fn parent(&self, key: &u32) -> Option<u32> {
        Project.parent(key)
    }

    fn count(&self, bin: &u32) -> usize {
        Project.count(bin)
    }
}

/// An unreadable item's sign is keyed `<item>.offline` under the item's key in the List view as in the Icon view, so a
/// script finds it the same way in either.
#[trial]
fn an_items_status_sign_is_keyed_offline_in_both_views() {
    for view in [BinView::List, BinView::Icon] {
        let mut state = BinState::<u32> { shown: Some(1), ..Default::default() };
        state.settings.view = view;
        let mut fixture = Fixture::new(move |ui| {
            let tail = |key: &u32| format!("item.{key}");
            let _ = MediaBin::new("Project", Bind::bound(&mut state), &Unreadable).automation_prefix("project").item_key(tail).show(ui);
        });
        fixture.room(vec2(600.0, 700.0)).settle();
        let tree = fixture.tree();
        assert_eq!(tree.find_key("project.item.10.offline").len(), 1, "{view:?}: the unreadable item's sign is keyed once");
        assert!(tree.find_key("project.item.3.offline").is_empty(), "{view:?}: a readable entry has no sign");
    }
}

/// A drag from another list dropped on an item or on the empty background of the List and Icon views goes into the
/// bin shown.
#[trial]
fn a_foreign_drop_off_the_bins_goes_into_the_shown_bin() {
    for view in [BinView::List, BinView::Icon] {
        for (down, place) in [(0.0, "an item"), (160.0, "the empty background")] {
            let into = dropped(view, down);
            assert!(matches!(into, Some(None | Some(1))), "{view:?}, a drop on {place}: {into:?}");
        }
    }
}

/// The root holds bin 1 and, with `beside`, the items 30 and 31; bin 1 holds the bin 2 and the items 10 and 11; bin 2 holds the item 20.
struct Folder {
    beside: bool,
}

impl BinModel<u32> for Folder {
    fn children(&self, parent: Option<&u32>, out: &mut Vec<BinEntry<u32>>) {
        match parent {
            None if self.beside => out.extend([BinEntry::Bin(1), BinEntry::Item(30), BinEntry::Item(31)]),
            None => out.push(BinEntry::Bin(1)),
            Some(1) => out.extend([BinEntry::Bin(2), BinEntry::Item(10), BinEntry::Item(11)]),
            Some(2) => out.push(BinEntry::Item(20)),
            _ => {}
        }
    }

    fn item(&self, key: &u32, item: &mut BinItem) {
        item.name = match key {
            1 => "Footage",
            2 => "Stills",
            10 => "Beach.mov",
            11 => "Dune.mov",
            20 => "Deep.mov",
            30 => "Title.png",
            _ => "Voice.wav",
        }
        .to_owned();
    }

    fn cell(&self, _: &u32, _: &ColumnKey) -> String {
        String::new()
    }

    fn is_bin(&self, key: &u32) -> bool {
        matches!(key, 1 | 2)
    }

    fn parent(&self, key: &u32) -> Option<u32> {
        match key {
            2 | 10 | 11 => Some(1),
            20 => Some(2),
            _ => None,
        }
    }

    fn count(&self, bin: &u32) -> usize {
        if *bin == 1 { 3 } else { 1 }
    }
}

/// Drags the row `from` of the List view, both bins open and `selected` selected, to the row `to` (`None`: the empty
/// background) and `by` from its centre, under `state`'s sort and search, and gives the drops reported.
fn folder_drag(state: BinState<u32>, selected: &[u32], from: &str, to: Option<&str>, by: egui::Vec2) -> Vec<(Vec<u32>, Option<u32>)> {
    drag_in(Folder { beside: true }, state, selected, from, to, by)
}

/// [`folder_drag`] in `folder`.
fn drag_in(folder: Folder, mut state: BinState<u32>, selected: &[u32], from: &str, to: Option<&str>, by: egui::Vec2) -> Vec<(Vec<u32>, Option<u32>)> {
    let seen: Rc<RefCell<Vec<BinEvent<u32>>>> = Rc::default();
    let events = seen.clone();
    let mut selection = Selection::<u32>::default();
    selection.items = selected.to_vec();
    state.expanded.set(&1, true);
    state.expanded.set(&2, true);
    let mut fixture = Fixture::new(move |ui| {
        let bin = MediaBin::new("Project", Bind::bound(&mut state), &folder).selection(Bind::bound(&mut selection));
        events.borrow_mut().extend(bin.show(ui).events);
    });
    fixture.room(vec2(600.0, 700.0)).settle();
    let start = fixture.by_label(from).expect("the dragged row").center();
    let end = match to {
        Some(to) => fixture.by_label(to).expect("the row dropped on").center(),
        None => start + vec2(0.0, 300.0),
    } + by;
    fixture.drag_at(start, end - start).settle();
    let seen = seen.borrow();
    seen.iter()
        .filter_map(|event| match event {
            BinEvent::Drop { items, into, .. } => Some((items.clone(), *into)),
            _ => None,
        })
        .collect()
}

/// The List view in User Order and sorted by name.
fn orders() -> [BinState<u32>; 2] {
    let mut sorted = BinState::<u32>::default();
    sorted.settings.sort = Some(ColumnSort::new(ColumnKey::new("name"), false));
    [BinState::default(), sorted]
}

/// A file of an open bin let go where it is, or over another file of that bin, stays in the bin, in User Order and
/// sorted; so does a search result let go where it is.
#[trial]
fn a_file_let_go_within_its_bin_stays_in_it() {
    for state in orders() {
        let sorted = state.settings.sort.is_some();
        for (to, by, place) in [("Beach.mov", vec2(20.0, 6.0), "itself"), ("Dune.mov", vec2(0.0, 0.0), "the file under it")] {
            let drops = folder_drag(state.clone(), &[], "Beach.mov", Some(to), by);
            assert!(drops.is_empty(), "sorted {sorted}: let go on {place}: {drops:?}");
        }
    }
    let searching = BinState::<u32> { search: "Beach".to_owned(), ..Default::default() };
    let drops = folder_drag(searching, &[], "Beach.mov", Some("Beach.mov"), vec2(20.0, 6.0));
    assert!(drops.is_empty(), "a search result let go on itself: {drops:?}");
}

/// Dragged out of its bin, onto a file beside it or the empty background, a file leaves; dragged among a bin's files, a
/// file from outside goes into that bin.
#[trial]
fn a_file_moves_where_it_is_let_go() {
    for state in orders() {
        let sorted = state.settings.sort.is_some();
        for (to, place) in [(Some("Voice.wav"), "a file outside"), (None, "the empty background")] {
            let drops = folder_drag(state.clone(), &[], "Beach.mov", to, vec2(0.0, 0.0));
            assert!(matches!(drops.as_slice(), [(items, None)] if items == &[10]), "sorted {sorted}: let go on {place}: {drops:?}");
        }
        let drops = folder_drag(state.clone(), &[], "Voice.wav", Some("Dune.mov"), vec2(0.0, 0.0));
        assert!(matches!(drops.as_slice(), [(items, Some(1))] if items == &[31]), "sorted {sorted}: let go among the bin's files: {drops:?}");
    }
}

/// Sorted, a file let go in the empty space below an open bin that ends the list leaves the bin, at any indent.
#[trial]
fn a_sorted_file_let_go_below_an_open_last_bin_leaves_it() {
    let [_, sorted] = orders();
    let drops = drag_in(Folder { beside: false }, sorted, &[], "Beach.mov", None, vec2(0.0, 0.0));
    assert!(matches!(drops.as_slice(), [(items, None)] if items == &[10]), "{drops:?}");
}

/// In a sorted list, a selection dragged by a file that already is where it is let go still brings the others there.
#[trial]
fn a_sorted_selection_from_two_bins_gathers_where_it_is_let_go() {
    let [_, sorted] = orders();
    let drops = folder_drag(sorted, &[10, 30], "Title.png", Some("Voice.wav"), vec2(0.0, 0.0));
    assert!(matches!(drops.as_slice(), [(items, None)] if items == &[10]), "{drops:?}");
}

/// A file selected together with the bin that holds it travels inside that bin: dragged by the bin, it is not taken out.
#[trial]
fn a_dragged_bin_keeps_its_selected_file() {
    for state in orders() {
        let sorted = state.settings.sort.is_some();
        let drops = folder_drag(state.clone(), &[2, 20], "Stills", Some("Beach.mov"), vec2(0.0, 0.0));
        assert!(drops.is_empty(), "sorted {sorted}: let go beside the bin: {drops:?}");
        for (to, place) in [(Some("Voice.wav"), "a file outside"), (None, "the empty background")] {
            let drops = folder_drag(state.clone(), &[2, 20], "Stills", to, vec2(0.0, 0.0));
            assert!(matches!(drops.as_slice(), [(items, None)] if items == &[2]), "sorted {sorted}: let go on {place}: {drops:?}");
        }
    }
}

/// A nested bin let go on its own row or on a row inside it stays where it is: in User Order, sorted and searching.
#[trial]
fn a_bin_let_go_on_itself_stays_where_it_is() {
    let [user, sorted] = orders();
    let searching = BinState::<u32> { search: "Deep".to_owned(), ..Default::default() };
    for (state, order) in [(user, "User Order"), (sorted, "sorted"), (searching, "searching")] {
        let cases: [(&[u32], &str, &str); 3] = [(&[], "Stills", "Stills"), (&[], "Stills", "Deep.mov"), (&[2, 20], "Deep.mov", "Deep.mov")];
        for (selected, from, to) in cases {
            let drops = folder_drag(state.clone(), selected, from, Some(to), vec2(20.0, 0.0));
            assert!(drops.is_empty(), "{order}: {from} let go on {to}, {selected:?} selected: {drops:?}");
        }
    }
}

/// A drag in the Icon view begun in the space beside the first tile selects the tiles its rectangle sweeps, and only
/// those.
#[trial]
fn a_drag_from_the_space_between_icons_selects_with_a_marquee() {
    let selection: Rc<RefCell<Selection<u32>>> = Rc::default();
    let held = selection.clone();
    let mut state = BinState::<u32>::default();
    state.settings.view = BinView::Icon;
    let mut fixture = Fixture::new(move |ui| {
        let mut selected = held.borrow_mut();
        let _ = MediaBin::new("Project", Bind::bound(&mut state), &Project).selection(Bind::bound(&mut *selected)).show(ui);
    });
    fixture.room(vec2(600.0, 700.0)).settle();
    // A bin's tile is named by the bin and its item count.
    let first = fixture.by_label("Footage, 1 item").expect("the first tile").rect;
    let from = first.left_top() - vec2(2.0, 2.0);
    fixture.drag_at(from, first.center() - from).settle();
    let selected = selection.borrow();
    assert!(selected.items.contains(&1), "the swept tile is selected: {:?}", selected.items);
    assert!(!selected.items.contains(&2), "a tile outside the rectangle is not: {:?}", selected.items);
}

/// The count line counts items, as its total does: a selected bin (a new one, named in place) leaves it at the item
/// count, while a selected item reads as one of them.
#[trial]
fn a_selected_bin_is_not_counted_as_a_selected_item() {
    let count_line = |selected: Selection<u32>| {
        let mut state = BinState::<u32>::default();
        let mut selected = selected;
        let mut fixture = Fixture::new(move |ui| {
            let _ = MediaBin::new("Project", Bind::bound(&mut state), &Project).selection(Bind::bound(&mut selected)).show(ui);
        });
        fixture.room(vec2(600.0, 700.0)).settle();
        (fixture.by_label("2 items").is_some(), fixture.by_label("1 of 2 items selected").is_some())
    };
    assert_eq!(count_line(Selection::single(1)), (true, false), "with a bin selected the line gives the item count alone");
    assert_eq!(count_line(Selection::single(10)), (false, true), "with an item selected it counts that item");
}

/// A host that keeps its own zoom and applies only the Thumbnail Size drag's Commit (it saves the zoom once, on release)
/// keeps the drag: the bin does not take the zoom it is given back each pass as the host changing it under the drag.
#[trial]
fn a_zoom_drag_survives_a_host_that_applies_only_its_commit() {
    let seen: Rc<RefCell<Vec<BinEvent<u32>>>> = Rc::default();
    let events = seen.clone();
    let mut saved = 1.0;
    let mut state = BinState::<u32> { shown: Some(1), ..Default::default() };
    state.settings.view = BinView::Icon;
    let mut fixture = Fixture::new(move |ui| {
        state.settings.zoom = saved;
        let out = MediaBin::new("Project", Bind::bound(&mut state), &Project).show(ui);
        for event in out.events {
            if let BinEvent::Zoom(edit) = &event
                && let (Some(craft_behavior::GesturePhase::Commit), Some(zoom)) = (edit.phase(), edit.value())
            {
                saved = *zoom;
            }
            events.borrow_mut().push(event);
        }
    });
    fixture.room(vec2(600.0, 700.0)).settle();
    let slider = fixture.by_label("Thumbnail Size").expect("the zoom slider").rect;
    let from = egui::pos2(slider.left() + slider.width() * 0.3, slider.center().y);
    fixture.drag_at(from, vec2(slider.width() * 0.6, 0.0)).settle();
    let phases: Vec<_> = seen.borrow().iter().filter_map(|event| if let BinEvent::Zoom(edit) = event { edit.phase() } else { None }).collect();
    assert!(!phases.contains(&craft_behavior::GesturePhase::Cancel), "nothing cancels the drag: {phases:?}");
    assert_eq!(phases.last(), Some(&craft_behavior::GesturePhase::Commit), "the drag commits on release: {phases:?}");
}

/// With hover scrub on, the pointer over an item's tile in the Icon view scrubs it, further along the tile reading
/// further along, while the Icon view also takes marquees, drops and reorders over its tiles.
#[trial]
fn hovering_an_icon_tile_scrubs_its_item() {
    let seen: Rc<RefCell<Vec<BinEvent<u32>>>> = Rc::default();
    let events = seen.clone();
    let mut state = BinState::<u32> { shown: Some(1), ..Default::default() };
    state.settings.view = BinView::Icon;
    let mut fixture = Fixture::new(move |ui| {
        events.borrow_mut().extend(MediaBin::new("Project", Bind::bound(&mut state), &Project).hover_scrub(true).show(ui).events);
    });
    fixture.room(vec2(600.0, 700.0)).settle();
    let tile = fixture.by_label("Beach.mov").expect("the item's tile").rect;
    // At the tile's middle height, in its picture's lower half: the tile's own centre lies nearer than the picture's.
    let mut along = |fraction: f32| {
        seen.borrow_mut().clear();
        fixture.frame(vec![craft_ui::testing::pointer::moved(egui::pos2(tile.left() + tile.width() * fraction, tile.center().y))]).settle();
        seen.borrow().iter().rev().find_map(|event| match event {
            BinEvent::Scrub { key: 10, fraction } => Some(*fraction),
            _ => None,
        })
    };
    let early = along(0.25).expect("hovering the tile a quarter in scrubs it");
    let late = along(0.75).expect("hovering it three quarters in scrubs it");
    assert!(early < late, "further along the tile reads further along: {early} then {late}");
}

/// Three items at the root: one offline, one whose picture failed, one fine.
struct Statuses;

impl BinModel<u32> for Statuses {
    fn children(&self, parent: Option<&u32>, out: &mut Vec<BinEntry<u32>>) {
        if parent.is_none() {
            out.extend([BinEntry::Item(1), BinEntry::Item(2), BinEntry::Item(3)]);
        }
    }

    fn item(&self, key: &u32, item: &mut BinItem) {
        (item.name, item.status) = match key {
            1 => ("Gone.mov".to_owned(), TileStatus::Offline(None)),
            2 => ("Broken.mov".to_owned(), TileStatus::Failed),
            _ => ("Fine.mov".to_owned(), TileStatus::Normal),
        };
        if *key == 1 {
            item.status_tip = Some("Media is unavailable".into());
        }
    }

    fn cell(&self, _: &u32, _: &ColumnKey) -> String {
        String::new()
    }

    fn is_bin(&self, _: &u32) -> bool {
        false
    }

    fn parent(&self, _: &u32) -> Option<u32> {
        None
    }

    fn count(&self, _: &u32) -> usize {
        0
    }
}

/// The List view names an item's status in words beside its colour, so an offline or failed item never reads as
/// colour alone.
#[trial]
fn the_list_view_names_an_items_status() {
    let mut fixture = Fixture::new(|ui| {
        let mut state = BinState::<u32>::default();
        let _ = MediaBin::new("Project", Bind::bound(&mut state), &Statuses).show(ui);
    });
    fixture.room(vec2(600.0, 400.0)).settle();
    let words = TileWords::default();
    let described = |name: &str| {
        let row = fixture.by_label(name).unwrap_or_else(|| panic!("the row {name}"));
        fixture.tree().description_of(row.node).unwrap_or_default().to_owned()
    };
    for (name, status) in [("Gone.mov", "Media is unavailable"), ("Broken.mov", words.failed.as_str())] {
        let text = described(name);
        assert!(text.contains(status), "{name} is described as {text:?}, without {status:?}");
    }
    let fine = described("Fine.mov");
    assert!(!fine.contains(words.offline.as_str()) && !fine.contains(words.failed.as_str()), "Fine.mov is described as {fine:?}");
}

/// The List view marks an item's status with its glyph after the name and paints no status words beside it, so the
/// name keeps the row's room; the words stay the glyph's name.
#[trial]
fn the_list_view_paints_a_status_glyph_without_words() {
    let mut fixture = Fixture::new(|ui| {
        let mut state = BinState::<u32>::default();
        let _ = MediaBin::new("Project", Bind::bound(&mut state), &Statuses).show(ui);
    });
    fixture.room(vec2(600.0, 400.0)).settle();
    let words = TileWords::default();
    for status in ["Media is unavailable", words.offline.as_str(), words.failed.as_str()] {
        let painted: Vec<&str> = fixture.texts().iter().map(|run| run.text.as_str()).filter(|text| text.contains(status)).collect();
        assert!(painted.is_empty(), "the status words {status:?} are painted: {painted:?}");
    }
    assert!(fixture.texts().iter().any(|run| run.text == "Gone.mov"), "the offline item's name is painted");
}

/// Both activation paths use the host's rule, or the platform modifier rule when none is supplied.
#[trial]
fn a_bin_opens_as_the_host_rule_says() {
    for (view, enter, custom, mods, expected) in [
        (BinView::List, true, true, Modifiers::NONE, OpenHow::NewTab),
        (BinView::Icon, false, true, Modifiers::SHIFT, OpenHow::NewWindow),
        (BinView::Freeform, true, true, Modifiers::NONE, OpenHow::NewTab),
        (BinView::Freeform, false, false, Modifiers::NONE, OpenHow::InPlace),
        (BinView::List, true, false, Modifiers::NONE, OpenHow::InPlace),
        (BinView::List, true, false, Modifiers::SHIFT, OpenHow::NewTab),
        (BinView::List, true, false, Modifiers::COMMAND, OpenHow::NewWindow),
    ] {
        let seen: Rc<RefCell<Vec<BinEvent<u32>>>> = Rc::default();
        let events = seen.clone();
        let mut state = BinState::<u32>::default();
        state.settings.view = view;
        let mut fixture = Fixture::new(move |ui| {
            let bin = MediaBin::new("Project", Bind::bound(&mut state), &Project);
            let bin = if custom { bin.open_how(|mods| if mods.shift { OpenHow::NewWindow } else { OpenHow::NewTab }) } else { bin };
            events.borrow_mut().extend(bin.show(ui).events);
        });
        fixture.room(vec2(600.0, 400.0)).settle();
        // The List view's row is named by the bin; a tile by the bin and its item count.
        let at = fixture.by_label("Footage").or_else(|| fixture.by_label("Footage, 1 item")).expect("the bin").center();
        if enter {
            fixture.click_at(at);
            seen.borrow_mut().clear();
            fixture.key(Key::Enter, mods);
        } else {
            fixture.hold(mods).click_at(at).click_at(at);
        }
        assert!(
            seen.borrow().iter().any(|event| matches!(event, BinEvent::OpenBin { key: 1, how, .. } if *how == expected)),
            "{view:?}, enter={enter}, custom={custom}, {mods:?}: {:?}",
            seen.borrow()
        );
    }
}

fn right_click(fixture: &mut Fixture, at: egui::Pos2) {
    use craft_ui::testing::pointer;
    fixture.frame(vec![pointer::moved(at)]);
    fixture.frame(vec![pointer::secondary(at, true)]);
    fixture.frame(vec![pointer::secondary(at, false)]);
    fixture.settle();
}

/// The bin reports the menu it asked for, on an item or on the empty view, in every pass while the host's
/// `Menu::context` hung from its opener stays open, and none once it closes; the host's footer action hands back its
/// response, from which the host opens a menu.
#[trial]
fn a_bin_menu_holds_its_target_while_the_menu_is_open_and_a_footer_action_opens_a_menu() {
    use craft_browse::ui::BinMenuOn;
    use craft_ui::contract::{Show as _, ShowContainer as _, Trigger};
    use craft_ui::menu::{Menu, MenuItem};
    use craft_ui::sections::FooterAction;

    /// What the bin's menu is on, the bin's rect and how many footer actions answered.
    type Seen = (Option<BinMenuOn<u32>>, egui::Rect, usize);
    let seen: Rc<RefCell<Seen>> = Rc::new(RefCell::new((None, egui::Rect::NOTHING, 0)));
    let last = seen.clone();
    let mut state = BinState::<u32> { shown: Some(1), ..Default::default() };
    state.settings.view = BinView::List;
    let mut fixture = Fixture::new(move |ui| {
        let out = MediaBin::new("Project", Bind::bound(&mut state), &Project)
            .footer_actions([FooterAction::new(craft_behavior::IconId::new("plus"), "New Item")])
            .show(ui);
        if let Some(menu) = &out.menu {
            Menu::context("Bin menu", &menu.opener).show(ui, |ui, _| {
                MenuItem::new("Reveal").show(ui);
            });
        }
        if let Some(new_item) = out.footer.first() {
            Menu::new("New Item menu").opened_by(new_item, Trigger::Press).show(ui, |ui, _| {
                MenuItem::new("Sequence").show(ui);
            });
        }
        *last.borrow_mut() = (out.menu.map(|menu| menu.on), out.response.rect, out.footer.len());
    });
    fixture.room(vec2(600.0, 700.0)).settle();
    assert_eq!(seen.borrow().2, 1, "one response per host footer action");

    let item = fixture.by_label("Beach.mov").expect("the bin's item").center();
    right_click(&mut fixture, item);
    fixture.idle(3);
    assert!(fixture.by_label("Reveal").is_some(), "the host's menu opens from the bin's opener");
    assert!(matches!(&seen.borrow().0, Some(BinMenuOn::Item(request)) if request.key == 10), "passes after the request still name the item");
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert!(fixture.by_label("Reveal").is_none(), "Escape closes the menu");
    assert!(seen.borrow().0.is_none(), "a closed menu is on nothing");

    let view = seen.borrow().1;
    right_click(&mut fixture, view.left_bottom() + vec2(40.0, -40.0));
    fixture.idle(3);
    assert!(fixture.by_label("Reveal").is_some(), "a secondary click on the empty view opens the host's menu");
    assert!(matches!(seen.borrow().0, Some(BinMenuOn::Background(_))), "the menu stays on the background while open");
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert!(seen.borrow().0.is_none(), "the background menu closes to nothing");

    let new_item = fixture.by_label("New Item").expect("the host's footer action");
    fixture.click(&new_item).settle();
    assert!(fixture.by_label("Sequence").is_some(), "the footer action's response opens the host's menu");
}

/// The host's end actions stand between New Bin and the end edge, its other actions on New Bin's start side, and each
/// reports by its place among the host's actions, the end actions counted first; New Bin reports itself.
#[trial]
fn end_actions_sit_between_new_bin_and_the_end_edge_and_report_first() {
    use craft_ui::sections::FooterAction;

    let picked: Rc<RefCell<Vec<BinEvent<u32>>>> = Rc::new(RefCell::new(Vec::new()));
    let answered = Rc::new(RefCell::new(0));
    let (seen, count) = (picked.clone(), answered.clone());
    let mut state = BinState::<u32> { shown: Some(1), ..Default::default() };
    state.settings.view = BinView::List;
    let mut fixture = Fixture::new(move |ui| {
        let out = MediaBin::new("Project", Bind::bound(&mut state), &Project)
            .footer_end_actions([FooterAction::new(craft_behavior::IconId::new("trash"), "Clear")])
            .footer_actions([FooterAction::new(craft_behavior::IconId::new("search"), "Find")])
            .show(ui);
        *count.borrow_mut() = out.footer.len();
        seen.borrow_mut().extend(out.events.into_iter().filter(|event| matches!(event, BinEvent::Footer { .. } | BinEvent::NewBin)));
    });
    fixture.room(vec2(600.0, 700.0)).settle();
    assert_eq!(*answered.borrow(), 2, "one response per host action, end actions included");

    let clear = fixture.by_label("Clear").expect("the end action");
    let new_bin = fixture.by_label("New Bin").expect("New Bin");
    let find = fixture.by_label("Find").expect("the host action");
    assert!(clear.rect.left() >= new_bin.rect.right(), "the end action sits past New Bin, at the end edge");
    assert!(find.rect.right() <= new_bin.rect.left(), "the other host action sits on New Bin's start side");

    for (button, want) in [(clear, Some(0)), (find, Some(1)), (new_bin, None)] {
        picked.borrow_mut().clear();
        fixture.click(&button).settle();
        let got = picked.borrow().iter().find_map(|event| match event {
            BinEvent::Footer { action, .. } => Some(Some(*action)),
            BinEvent::NewBin => Some(None),
            _ => None,
        });
        assert_eq!(got, Some(want), "a click reports the button's own place");
    }
}

/// One item at the root, 10, whose source has no picture (a sound); with `glyph` its kind's glyph (the framework's
/// film glyph stands in for an app's own sound glyph).
struct Sound {
    glyph: bool,
}

impl BinModel<u32> for Sound {
    fn children(&self, parent: Option<&u32>, out: &mut Vec<BinEntry<u32>>) {
        if parent.is_none() {
            out.push(BinEntry::Item(10));
        }
    }

    fn item(&self, _: &u32, item: &mut BinItem) {
        item.name = "Narration.wav".to_owned();
        item.icon = self.glyph.then(|| craft_behavior::IconId::new("film"));
    }

    fn cell(&self, _: &u32, _: &ColumnKey) -> String {
        String::new()
    }

    fn is_bin(&self, _: &u32) -> bool {
        false
    }

    fn parent(&self, _: &u32) -> Option<u32> {
        None
    }

    fn count(&self, _: &u32) -> usize {
        0
    }
}

/// The shapes the Icon view paints for an item whose source has no picture, with or without its kind's glyph.
fn no_picture_shapes(glyph: bool) -> usize {
    fn count(shapes: &[egui::Shape]) -> usize {
        shapes.iter().map(|shape| if let egui::Shape::Vec(inner) = shape { count(inner) } else { 1 }).sum()
    }
    let mut state = BinState::<u32>::default();
    state.settings.view = BinView::Icon;
    let source = craft_ui::primitives::textures::FakeThumbSource::new().blank([10u32]);
    let mut fixture = Fixture::new(move |ui| {
        let options = craft_ui::primitives::textures::ThumbnailOptions::default();
        let thumbs = craft_ui::primitives::textures::Thumbnails::<u32>::in_context(ui.ctx(), "bin-no-picture", options);
        let _ = MediaBin::new("Project", Bind::bound(&mut state), &Sound { glyph }).thumbnails(&thumbs, &source).show(ui);
    });
    fixture.room(vec2(600.0, 400.0)).settle();
    count(&fixture.frame_shapes())
}

/// An item whose source has no picture (a sound) shows its kind's glyph on its tile instead of a blank picture.
#[trial]
fn an_item_with_no_picture_shows_its_kinds_glyph_on_its_tile() {
    let blank = no_picture_shapes(false);
    assert!(no_picture_shapes(true) > blank, "the glyph adds to the {blank} shapes of a blank tile");
}

/// Root bins Footage, Audio and Empty, in that order, beside items with a Duration: Clip B and Clip A share one.
struct Durations;

impl BinModel<u32> for Durations {
    fn children(&self, parent: Option<&u32>, out: &mut Vec<BinEntry<u32>>) {
        if parent.is_none() {
            out.extend([BinEntry::Bin(1), BinEntry::Bin(2), BinEntry::Bin(3), BinEntry::Item(10), BinEntry::Item(11), BinEntry::Item(12)]);
        }
    }

    fn item(&self, key: &u32, item: &mut BinItem) {
        item.name = match key {
            1 => "Footage",
            2 => "Audio",
            3 => "Empty",
            10 => "Clip B",
            11 => "Clip A",
            _ => "Clip C",
        }
        .to_owned();
    }

    fn cell(&self, key: &u32, _: &ColumnKey) -> String {
        match key {
            10 | 11 => "00:05".to_owned(),
            12 => "00:09".to_owned(),
            _ => String::new(),
        }
    }

    fn is_bin(&self, key: &u32) -> bool {
        *key < 10
    }

    fn parent(&self, _: &u32) -> Option<u32> {
        None
    }

    fn count(&self, _: &u32) -> usize {
        0
    }
}

/// Drag Clip B onto the empty folder beside it. Keep only the events that change the project.
fn drag_to_folder(view: BinView, by_name: bool, target: impl FnOnce(egui::Rect) -> egui::Pos2) -> Vec<BinEvent<u32>> {
    let seen: Rc<RefCell<Vec<BinEvent<u32>>>> = Rc::default();
    let events = seen.clone();
    let mut state = BinState::<u32>::default();
    state.settings.view = view;
    state.settings.icon_sort = by_name.then(|| ColumnSort::new(ColumnKey::new("name"), false));
    let mut fixture = Fixture::new(move |ui| {
        let out = MediaBin::new("Project", Bind::bound(&mut state), &Durations).show(ui);
        events.borrow_mut().extend(out.events.into_iter().filter(|event| matches!(event, BinEvent::Reorder(_) | BinEvent::Drop { .. })));
    });
    fixture.room(vec2(900.0, 500.0)).settle();
    let from = fixture.by_label("Clip B").expect("the clip").center();
    let folder = fixture.by_label(if view == BinView::Icon { "Empty, 0 items" } else { "Empty" }).expect("the folder").rect;
    fixture.drag_at(from, target(folder) - from).settle();
    seen.take()
}

/// A clip dropped on a folder in the same panel moves into it once, even in User Order.
#[trial]
fn dragging_a_clip_onto_a_folder_in_the_same_bin() {
    for (view, by_name) in [(BinView::List, false), (BinView::Icon, true), (BinView::Icon, false)] {
        let events = drag_to_folder(view, by_name, |folder| folder.center());
        assert!(matches!(events.as_slice(), [BinEvent::Drop { items, into: Some(3), .. }] if items == &[10]), "{view:?}, by name: {by_name}");
    }
}

/// The edge of a folder is still an insertion point in User Order.
#[trial]
fn dragging_to_a_folder_edge_reorders_the_clip() {
    let events = drag_to_folder(BinView::Icon, false, |folder| folder.left_center() + vec2(folder.width() * 0.1, 0.0));
    assert!(
        matches!(events.as_slice(), [BinEvent::Reorder(edit)] if edit.value().is_some_and(|mv| mv.key == 10 && mv.to == 2)),
        "the clip moves before Empty"
    );
}

/// The List view's rows from the top, sorted by `column`.
fn sorted_rows(column: &'static str, descending: bool) -> Vec<&'static str> {
    let mut state = BinState::<u32>::default();
    state.settings.sort = Some(ColumnSort::new(ColumnKey::new(column), descending));
    let columns = vec![
        ColumnSpec::new(ColumnKey::new("name"), "Name", ColumnWidth::fill(1.0)).sortable(),
        ColumnSpec::new(ColumnKey::new("duration"), "Duration", ColumnWidth::Fixed(80.0)).sortable(),
    ];
    let mut fixture = Fixture::new(move |ui| {
        let _ = MediaBin::new("Project", Bind::bound(&mut state), &Durations).columns(columns.clone()).show(ui);
    });
    fixture.room(vec2(600.0, 700.0)).settle();
    let mut rows: Vec<(f32, &'static str)> = ["Footage", "Audio", "Empty", "Clip A", "Clip B", "Clip C"]
        .into_iter()
        .map(|name| (fixture.by_label(name).unwrap_or_else(|| panic!("{name} shows")).center().y, name))
        .collect();
    rows.sort_by(|a, b| a.0.total_cmp(&b.0));
    rows.into_iter().map(|(_, name)| name).collect()
}

/// A bin has no value in an item's column: sorted by one, the bins stand in name order whatever the direction, and
/// only the items follow it, those with the same value by name. Sorted by name, the bins follow the direction.
#[trial]
fn bins_keep_name_order_under_a_column_they_have_no_value_in() {
    let rows = sorted_rows("duration", true);
    assert_eq!(&rows[..3], ["Audio", "Empty", "Footage"], "the bins stand in name order: {rows:?}");
    assert_eq!(&rows[3..], ["Clip C", "Clip B", "Clip A"], "the items follow the direction, ties too: {rows:?}");
    let ascending = sorted_rows("duration", false);
    assert_eq!(&ascending[..3], &rows[..3], "the bins hold their order when the direction turns: {ascending:?}");
    assert_eq!(&ascending[3..], ["Clip A", "Clip B", "Clip C"], "ascending, tied items stand in name order: {ascending:?}");
    let by_name = sorted_rows("name", true);
    assert_eq!(&by_name[..3], ["Footage", "Empty", "Audio"], "sorted by name, the bins follow the direction: {by_name:?}");
}

/// The search field's rect and the List view's first row's rect under `chrome`.
fn chrome_rects(chrome: craft_browse::ui::MediaBinChrome) -> (egui::Rect, egui::Rect) {
    let mut state = BinState::<u32>::default();
    let mut fixture = Fixture::new(move |ui| {
        let _ = MediaBin::new("Project", Bind::bound(&mut state), &Project).show(ui);
    });
    fixture.root_value(chrome).room(vec2(600.0, 700.0)).settle();
    let search = fixture.by_label("Search").expect("the search field").rect;
    let first = fixture.by_label("Footage").expect("the first bin's row").rect;
    (search, first)
}

/// The tight chrome (FilmCraft's) sets the header's rows nearer the panel's top and the view under them, so the view
/// starts higher than under the standard chrome.
#[trial]
fn the_tight_chrome_sets_the_header_and_the_view_higher() {
    use craft_browse::ui::MediaBinChrome;
    let (standard_search, standard_row) = chrome_rects(MediaBinChrome::Standard);
    let (tight_search, tight_row) = chrome_rects(MediaBinChrome::Tight);
    assert!(tight_search.top() < standard_search.top(), "the search row rises: {tight_search:?} against {standard_search:?}");
    assert!(tight_row.top() < standard_row.top(), "the view's first row rises: {tight_row:?} against {standard_row:?}");
    assert!((tight_search.left() - standard_search.left()).abs() < 0.5, "the header keeps its side padding");
}

/// Items whose size text does not sort in size order: `900 bytes`, `12.0 KB`, `1.2 MB`, and one with no size.
struct Sizes;

impl BinModel<u32> for Sizes {
    fn children(&self, parent: Option<&u32>, out: &mut Vec<BinEntry<u32>>) {
        if parent.is_none() {
            out.extend([BinEntry::Item(10), BinEntry::Item(11), BinEntry::Item(12), BinEntry::Item(13)]);
        }
    }

    fn item(&self, key: &u32, item: &mut BinItem) {
        item.name = match key {
            10 => "Large",
            11 => "Small",
            12 => "Huge",
            _ => "Title",
        }
        .to_owned();
    }

    fn cell(&self, key: &u32, _: &ColumnKey) -> String {
        match key {
            10 => "12.0 KB",
            11 => "900 bytes",
            12 => "1.2 MB",
            _ => "",
        }
        .to_owned()
    }

    fn sort_value(&self, key: &u32, _: &ColumnKey) -> Option<f64> {
        match key {
            10 => Some(12_288.0),
            11 => Some(900.0),
            12 => Some(1_258_291.0),
            _ => None,
        }
    }

    fn is_bin(&self, _: &u32) -> bool {
        false
    }

    fn parent(&self, _: &u32) -> Option<u32> {
        None
    }

    fn count(&self, _: &u32) -> usize {
        0
    }
}

/// A column with a sort value sorts by the number, not by its text (whose leading figures would put `1.2 MB` first),
/// in the List view as drawn and in `sorted_entries`, which a host's keyboard stepping follows.
#[trial]
fn a_sort_value_orders_the_column_by_its_number() {
    let mut state = BinState::<u32>::default();
    state.settings.sort = Some(ColumnSort::new(ColumnKey::new("size"), false));
    let columns = vec![
        ColumnSpec::new(ColumnKey::new("name"), "Name", ColumnWidth::fill(1.0)).sortable(),
        ColumnSpec::new(ColumnKey::new("size"), "File Size", ColumnWidth::Fixed(80.0)).sortable(),
    ];
    let mut fixture = Fixture::new(move |ui| {
        let _ = MediaBin::new("Project", Bind::bound(&mut state), &Sizes).columns(columns.clone()).show(ui);
    });
    fixture.room(vec2(600.0, 400.0)).settle();
    let mut rows: Vec<(f32, &'static str)> = ["Small", "Large", "Huge", "Title"]
        .into_iter()
        .map(|name| (fixture.by_label(name).unwrap_or_else(|| panic!("{name} shows")).center().y, name))
        .collect();
    rows.sort_by(|a, b| a.0.total_cmp(&b.0));
    let drawn: Vec<&str> = rows.into_iter().map(|(_, name)| name).collect();
    assert_eq!(drawn, ["Small", "Large", "Huge", "Title"], "smallest first, the item without a size last");

    let collator = craft_i18n::Collator::new("en");
    let entries = vec![BinEntry::Item(10), BinEntry::Item(11), BinEntry::Item(12), BinEntry::Item(13)];
    let sort = ColumnSort::new(ColumnKey::new("size"), true);
    let sorted = craft_browse::ui::bin::sorted_entries(&Sizes, Some(&sort), &collator, entries);
    assert_eq!(sorted, vec![BinEntry::Item(13), BinEntry::Item(12), BinEntry::Item(10), BinEntry::Item(11)], "descending turns the order");
}

/// Drag inside one Freeform canvas. A filing operation must not also change card positions.
fn freeform_drag(source: &str, destination: Option<&str>) -> Vec<BinEvent<u32>> {
    let seen: Rc<RefCell<Vec<BinEvent<u32>>>> = Rc::default();
    let events = seen.clone();
    let mut state = BinState::<u32>::default();
    state.settings.view = BinView::Freeform;
    let mut fixture = Fixture::new(move |ui| {
        let out = MediaBin::new("Project", Bind::bound(&mut state), &Durations).show(ui);
        events.borrow_mut().extend(out.events.into_iter().filter(|event| matches!(event, BinEvent::FreeformMoved { .. } | BinEvent::Drop { .. })));
    });
    fixture.room(vec2(1000.0, 550.0)).settle();
    let from = fixture.by_label(source).expect("source card").center();
    let to = destination.map_or(from + vec2(0.0, 260.0), |label| fixture.by_label(label).expect("target card").center());
    fixture.drag_at(from, to - from).settle();
    seen.take()
}

#[trial]
fn freeform_files_a_clip_or_a_folder_once() {
    for (source, key) in [("Clip B", 10), ("Audio, 0 items", 2)] {
        let events = freeform_drag(source, Some("Empty, 0 items"));
        assert!(matches!(events.as_slice(), [BinEvent::Drop { items, into: Some(3), .. }] if items == &[key]), "{source}: {events:?}");
    }
}

#[trial]
fn freeform_still_positions_clips_on_background_or_other_clips() {
    for destination in [None, Some("Clip A")] {
        let events = freeform_drag("Clip B", destination);
        assert!(matches!(events.as_slice(), [BinEvent::FreeformMoved { keys, .. }] if keys == &[10]), "{events:?}");
    }
}
