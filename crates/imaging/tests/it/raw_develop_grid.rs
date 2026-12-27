//! RAW Develop's grid view, sort, filter bar, filmstrip orientation and its show toggles.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use craft_behavior::PixelSize;
use craft_imaging::raw::{Demosaic, RawDevelopSettings};
use craft_imaging::ui::raw_develop::{
    RatingCompare, RawBrowse, RawDevelopOpen, RawDevelopWorkspace, RawFilmItem, RawFilmMeta, RawFilter, RawLabel, RawSortBy, RawTarget,
};
use craft_ui::dialog::{DialogHost, DialogResult, FullWindowWorkspace as _, HostedWorkspace, StackDialog as _, dialog_id};
use craft_ui::runtime::access::Role;
use craft_ui::testing::focus::AccessActionKind;
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Key, Modifiers};
use serde_json::{Value, json};

use super::raw_develop::{Hosted, Source, fixture, focus_canvas};

/// Three raws, the second rated and labelled, the third with capture data.
fn three() -> Vec<RawFilmItem> {
    let mut items: Vec<RawFilmItem> = ["b.CR3", "a.NEF", "c.CR3"].into_iter().map(RawFilmItem::new).collect();
    items[1].rating = 3;
    items[1].label = Some(RawLabel::Review);
    items[2].meta = RawFilmMeta { captured: Some("2026-05-01T10:00:00".into()), iso: Some(400.0), ..RawFilmMeta::default() };
    items
}

fn open_three(host: &Rc<RefCell<DialogHost>>) {
    let open = RawDevelopOpen::new("b.CR3", PixelSize::new(400, 200), RawTarget::OpenRaw, RawDevelopSettings::default())
        .demosaic(Demosaic::Ahd)
        .filmstrip(three(), 0);
    host.borrow_mut().open(HostedWorkspace::new(RawDevelopWorkspace::new(open), Source::new()));
}

fn opened() -> (Rc<RefCell<DialogHost>>, Fixture) {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let mut fixture = fixture(&host, &Rc::new(Cell::new(false)));
    open_three(&host);
    fixture.idle(10);
    (host, fixture)
}

fn fields(host: &Rc<RefCell<DialogHost>>) -> Value {
    host.borrow().get::<Hosted>().and_then(|dialog| dialog.json_fields()).unwrap_or(Value::Null)
}

fn set(host: &Rc<RefCell<DialogHost>>, fixture: &mut Fixture, field: &str, value: Value) {
    let ctx = fixture.ctx().clone();
    assert_eq!(host.borrow_mut().set_json_field(&ctx, dialog_id(RawDevelopWorkspace::KEY), field, value), Ok(()), "{field}");
    fixture.idle(4);
}

#[trial]
fn switching_to_horizontal_keeps_the_last_active_tile_inside_the_preview_column() {
    horizontal_visibility(false);
}

#[trial]
fn horizontal_wheel_reaches_the_last_tile_without_changing_the_active_photo() {
    horizontal_visibility(true);
}

fn horizontal_visibility(manual: bool) {
    use craft_ui::testing::pointer;
    for density in [1.0, 1.5, 2.0] {
        let host = Rc::new(RefCell::new(DialogHost::new()));
        let mut f = fixture(&host, &Rc::new(Cell::new(false)));
        f.pixels_per_point(density).room(egui::Vec2::new(1100.0, 600.0));
        let items = (0..12).map(|i| RawFilmItem::new(format!("IMG_{i:04}.CR3"))).collect();
        let open =
            RawDevelopOpen::new("IMG_0000.CR3", PixelSize::new(400, 200), RawTarget::OpenRaw, RawDevelopSettings::default()).filmstrip(items, 0);
        host.borrow_mut().open(HostedWorkspace::new(RawDevelopWorkspace::new(open), Source::new()));
        f.idle(12);
        if !manual {
            let edit = RawDevelopSettings { exposure: 1.25, ..Default::default() };
            host.borrow_mut().get_mut::<Hosted>().unwrap().workspace_mut().show_item(11, edit, RawDevelopSettings::default(), None);
            f.idle(12);
        }
        set(&host, &mut f, "browse", json!({"orientation":"horizontal"}));
        f.idle(12);
        let canvas = f.by_role(Role::CANVAS).into_iter().next().unwrap().rect;
        let list = f.by_role(Role::LIST_BOX).into_iter().find(|node| node.rect.top() >= canvas.bottom() - 1.0).unwrap().rect;
        let mut visible = list;
        visible.min.x = visible.left().max(canvas.left());
        visible.max.x = visible.right().min(canvas.right());
        assert!(visible.is_positive());
        if manual {
            f.frame(vec![pointer::moved(visible.center())]);
            for _ in 0..4 {
                let mut wheel = pointer::wheel(-200.0);
                if let egui::Event::MouseWheel { delta, .. } = &mut wheel {
                    *delta = egui::vec2(-200.0, 0.0);
                }
                f.frame(vec![wheel]).idle(8);
            }
        }
        let last = f.by_label("IMG_0011.CR3").expect("last tile").rect;
        assert!(visible.expand(0.5).contains_rect(last), "{density}x manual={manual} last {last:?} outside visible {visible:?}");
        let mut h = host.borrow_mut();
        let d = h.get_mut::<Hosted>().unwrap();
        assert!(d.take_events().iter().all(|e| !matches!(e, craft_imaging::ui::raw_develop::RawDevelopEvent::Show(_))));
        assert_eq!(d.workspace().selected(), vec![if manual { 0 } else { 11 }]);
        assert_eq!(d.workspace().session().exposure, if manual { 0.0 } else { 1.25 });
    }
}

fn order(host: &Rc<RefCell<DialogHost>>) -> Value {
    fields(host)["shownOrder"].clone()
}

#[trial]
fn g_turns_the_grid_view_on_in_place_of_the_preview_and_it_stays_on_for_the_next_opening() {
    let (host, mut fixture) = opened();
    focus_canvas(&mut fixture);
    fixture.key(Key::G, Modifiers::NONE).idle(4);
    assert!(fixture.by_role(Role::CANVAS).is_empty(), "the grid view replaces the preview");
    assert!(fixture.by_label("Thumbnail Size").is_some(), "with its size slider");
    assert_eq!(fields(&host)["browse"]["grid"], json!(true));

    // Close and open again on the same app memory: the grid view is still on, and its tile size is kept.
    set(&host, &mut fixture, "browse", json!({"gridSize": 2.0}));
    let cancel = fixture.by_label("Cancel").expect("Cancel");
    fixture.click(&cancel).idle(4);
    assert!(matches!(host.borrow_mut().take::<Hosted>(), Some(DialogResult::Cancel)));
    open_three(&host);
    // An update before the first pass changes only what it names.
    let ctx = fixture.ctx().clone();
    assert_eq!(host.borrow_mut().set_json_field(&ctx, dialog_id(RawDevelopWorkspace::KEY), "browse", json!({"reverse": true})), Ok(()));
    fixture.idle(10);
    assert!(fixture.by_role(Role::CANVAS).is_empty(), "the grid view is kept across openings");
    assert_eq!(fields(&host)["browse"]["gridSize"], json!(2.0), "and so is its size");
    assert_eq!(fields(&host)["browse"]["reverse"], json!(true));

    // The grid shows the selection the marks act on.
    set(&host, &mut fixture, "selectAll", json!(true));
    let tree = fixture.tree();
    let selected = tree.keys().into_iter().filter(|key| tree.role_of(*key) == Some(Role::LIST_ITEM) && tree.selected_of(*key) == Some(true)).count();
    assert!(selected >= 3, "every photo shows selected in the grid: {selected}");

    fixture.key(Key::G, Modifiers::NONE).idle(4);
    assert!(!fixture.by_role(Role::CANVAS).is_empty(), "G again brings the preview back");
}

#[trial]
fn sort_by_offers_only_what_there_is_data_for_and_orders_the_strip() {
    let (host, mut fixture) = opened();
    let sorts = fields(&host)["browse"]["sorts"].clone();
    for offered in ["added", "fileName", "fileType", "rating", "label", "captureDate", "iso"] {
        assert!(sorts.as_array().is_some_and(|all| all.contains(&json!(offered))), "{offered} is offered: {sorts}");
    }
    for missing in ["aperture", "focalLength", "shutterSpeed", "pixelDimensions"] {
        assert!(!sorts.as_array().is_some_and(|all| all.contains(&json!(missing))), "{missing} has no data, so it is left out");
    }
    assert_eq!(order(&host), json!([0, 1, 2]), "added order first");
    set(&host, &mut fixture, "browse", json!({"sort": "fileName"}));
    assert_eq!(order(&host), json!([1, 0, 2]));
    set(&host, &mut fixture, "browse", json!({"reverse": true}));
    assert_eq!(order(&host), json!([2, 0, 1]), "Reverse Order turns the sort around and keeps it");
    let above = |fixture: &Fixture, a: &str, b: &str| {
        let tree = fixture.tree();
        let top = |name: &str| {
            let key = tree.keys().into_iter().find(|key| tree.name_of(*key).is_some_and(|text| text.starts_with(name)))?;
            tree.bounds_of(key).map(|rect| rect.min.y)
        };
        top(a).zip(top(b)).is_some_and(|(a, b)| a < b)
    };
    assert!(above(&fixture, "c.CR3", "b.CR3") && above(&fixture, "b.CR3", "a.NEF"), "the strip shows its tiles in that order");
}

#[trial]
fn the_filter_shows_only_the_photos_that_pass_and_the_bar_reaches_it() {
    let (host, mut fixture) = opened();
    let filter = fixture.by_label("Filter").expect("the bar's Filter button");
    fixture.click(&filter).idle(4);
    let canvas = fixture.by_role(Role::CANVAS).into_iter().next().expect("the preview");
    let tile = fixture.by_label("b.CR3").expect("a tile");
    assert!(canvas.rect.width() > 3.0 * tile.rect.width(), "the filter row leaves the preview its width: {canvas:?} {tile:?}");
    assert!(fixture.by_label("At Least").is_some() || fixture.by_label("Rating").is_some(), "Filter shows the filter row");
    set(&host, &mut fixture, "browse", json!({"filter": {"stars": 3, "compare": "atLeast"}}));
    assert_eq!(order(&host), json!([1]), "only the three-star photo passes");
    assert!(fixture.by_label("b.CR3").is_none(), "a photo the filter hides leaves the strip");
    set(&host, &mut fixture, "browse", json!({"filter": {"labels": [null]}}));
    assert_eq!(order(&host), json!([0, 2]), "No Label shows the unlabelled photos");
    set(&host, &mut fixture, "browse", json!({"filter": {"fileType": "nef"}}));
    assert_eq!(order(&host), json!([1]), "the Type filter");
    set(&host, &mut fixture, "browse", json!({"filter": {}}));
    assert_eq!(order(&host), json!([0, 1, 2]), "an empty filter shows every photo");
}

#[trial]
fn the_strip_turns_horizontal_and_its_tiles_hide_names_and_marks() {
    let (host, mut fixture) = opened();
    focus_canvas(&mut fixture);
    let canvas = fixture.by_role(Role::CANVAS).into_iter().next().expect("the preview");
    let tile = fixture.by_label("b.CR3").expect("a tile");
    assert!(tile.rect.max.x <= canvas.rect.min.x + 1.0, "vertical: the strip is at the start edge");
    fixture.key(Key::F, Modifiers::COMMAND | Modifiers::SHIFT).idle(6);
    assert_eq!(fields(&host)["browse"]["orientation"], json!("horizontal"));
    let canvas = fixture.by_role(Role::CANVAS).into_iter().next().expect("the preview");
    let tile = fixture.by_label("b.CR3").expect("a tile");
    assert!(tile.rect.min.y >= canvas.rect.max.y - 1.0, "horizontal: the strip runs under the preview");

    let rated = |fixture: &Fixture| {
        let tree = fixture.tree();
        tree.keys().into_iter().filter_map(|key| tree.name_of(key)).any(|name| name.starts_with("a.NEF") && name.contains("Review"))
    };
    assert!(rated(&fixture), "the tile names its label");
    set(&host, &mut fixture, "browse", json!({"showMarks": false, "showNames": false}));
    assert!(!rated(&fixture), "Show Ratings & Color Labels off: the tile shows neither");
    assert!(fixture.by_label("a.NEF").is_some(), "the hidden name is still the tile's accessible name");
}

#[trial]
fn the_filmstrip_button_hides_the_strip_gives_the_preview_its_room_and_is_remembered() {
    let (host, mut fixture) = opened();
    let canvas = |fixture: &Fixture| fixture.by_role(Role::CANVAS).into_iter().next().expect("the preview").rect.width();
    let before = canvas(&fixture);
    assert!(fixture.by_label("b.CR3").is_some(), "the strip shows at first");
    let button = fixture.by_label("Filmstrip").expect("the toggle");
    fixture.click(&button).idle(6);
    assert!(fixture.by_label("b.CR3").is_none(), "no tiles");
    assert!(canvas(&fixture) > before, "the preview takes the room");
    assert!(fixture.by_label("Filter").is_some(), "the bar stays");
    assert_eq!(fields(&host)["browse"]["showStrip"], json!(false));
    let cancel = fixture.by_label("Cancel").expect("Cancel");
    fixture.click(&cancel).idle(4);
    assert!(host.borrow_mut().take::<Hosted>().is_some());
    open_three(&host);
    fixture.idle(10);
    assert!(!fixture.by_role(Role::CANVAS).is_empty(), "the workspace is open again");
    assert!(fixture.by_label("b.CR3").is_none(), "still hidden at the next opening");
}

/// With every photo filtered out no tile shows the selection, though the strip or Grid View is on: the bar says how many
/// photos are selected, since an edit still reaches each of them.
#[trial]
fn the_bar_counts_the_selection_when_the_filter_leaves_no_tile() {
    for grid in [false, true] {
        let (host, mut fixture) = opened();
        set(&host, &mut fixture, "browse", json!({"grid": grid}));
        set(&host, &mut fixture, "selectAll", json!(true));
        assert!(fixture.by_label("3 of 3 selected").is_none(), "the tiles show the selection themselves (grid: {grid})");
        set(&host, &mut fixture, "browse", json!({"filter": {"stars": 5}}));
        assert_eq!(order(&host), json!([]));
        assert!(fixture.by_label("3 of 3 selected").is_some(), "no tile is left to show it (grid: {grid})");
        set(&host, &mut fixture, "browse", json!({"filter": {"stars": 3}}));
        assert!(fixture.by_label("3 of 3 selected").is_none(), "a tile shows again (grid: {grid})");
    }
}

#[trial]
fn the_photo_menu_hides_the_filmstrip_and_the_bar_then_counts_a_selection_no_tile_shows() {
    let (host, mut fixture) = opened();
    set(&host, &mut fixture, "selectAll", json!(true));
    assert!(fixture.by_label("3 of 3 selected").is_none(), "the tiles show the selection themselves");
    let tile = fixture.by_label("b.CR3").expect("the shown photo's tile");
    let at = tile.rect.left_top() + egui::Vec2::new(16.0, 6.0);
    fixture.frame(vec![pointer::secondary(at, true)]).frame(vec![pointer::secondary(at, false)]).idle(4);
    // The bar's button has the same name: the menu's row is the one meant.
    let tree = fixture.tree();
    let row =
        fixture.by_role(Role::MENU_ITEM_CHECK_BOX).into_iter().find(|target| tree.name_of(target.node) == Some("Filmstrip")).expect("the menu's row");
    fixture.click(&row).idle(6);
    assert_eq!(fields(&host)["browse"]["showStrip"], json!(false), "the row runs the command");
    assert!(fixture.by_label("b.CR3").is_none(), "no tiles");
    assert!(fixture.by_label("3 of 3 selected").is_some(), "the bar says that three photos are selected");
    // A mark still reaches each of them, as the count says.
    focus_canvas(&mut fixture);
    fixture.key(Key::Delete, Modifiers::ALT).idle(4);
    let photos = fields(&host)["photos"].clone();
    for index in 0..3 {
        assert_eq!(photos[index]["rejected"], json!(true), "photo {index}");
    }
    set(&host, &mut fixture, "select", json!([]));
    assert!(fixture.by_label("3 of 3 selected").is_none(), "one photo selected needs no count");
}

#[trial]
fn dragging_the_filmstrip_divider_widens_the_tiles_and_the_width_is_remembered() {
    let (host, mut fixture) = opened();
    set(&host, &mut fixture, "browse", json!({"orientation": "vertical"}));
    let tile_width = |fixture: &Fixture| fixture.by_label("b.CR3").expect("a tile").rect.width();
    let width = |host: &Rc<RefCell<DialogHost>>| fields(host)["browse"]["stripWidth"].as_f64().expect("a width");
    let (tile_before, width_before) = (tile_width(&fixture), width(&host));
    let divider = fixture.by_label("Resize Filmstrip").expect("the divider");
    fixture.drag_at(divider.rect.center(), egui::Vec2::new(80.0, 0.0)).idle(6);
    assert!(width(&host) > width_before, "the drag widens the strip");
    assert!(tile_width(&fixture) > tile_before, "and its tiles");
    let (tile_after, width_after) = (tile_width(&fixture), width(&host));

    let cancel = fixture.by_label("Cancel").expect("Cancel");
    fixture.click(&cancel).idle(4);
    assert!(host.borrow_mut().take::<Hosted>().is_some());
    open_three(&host);
    fixture.idle(10);
    assert_eq!(width(&host), width_after, "kept for the next opening");
    assert_eq!(tile_width(&fixture), tile_after);

    let divider = fixture.by_label("Resize Filmstrip").expect("the divider");
    fixture.drag_at(divider.rect.center(), egui::Vec2::new(900.0, 0.0)).idle(6);
    assert!(width(&host) > width_after, "a long drag stops at the widest");
    let at_most = width(&host);
    assert_eq!(at_most, 360.0);
    let divider = fixture.by_label("Resize Filmstrip").expect("the divider");
    fixture.drag_at(divider.rect.center(), egui::Vec2::new(200.0, 0.0)).idle(6);
    assert_eq!(width(&host), at_most, "a further drag asks for no more");

    let divider = fixture.by_label("Resize Filmstrip").expect("the divider");
    fixture.click(&divider).idle(2);
    fixture.click(&divider).idle(6);
    assert_eq!(width(&host), width_before, "a double click sets the starting width back");

    let divider = fixture.by_label("Resize Filmstrip").expect("the divider");
    fixture.access(AccessActionKind::Focus, &divider).idle(4);
    fixture.key(Key::ArrowRight, Modifiers::NONE).idle(6);
    assert!(width(&host) > width_before, "an arrow key on the focused divider widens the strip");

    set(&host, &mut fixture, "browse", json!({"stripWidth": 300.0}));
    let wide_tile = tile_width(&fixture);
    fixture.room(egui::Vec2::new(720.0, 1000.0)).idle(8);
    assert!(fixture.by_label("b.CR3").is_none(), "a window without room for both hides the strip");
    assert_eq!(width(&host), 300.0, "and keeps the width asked for");
    fixture.room(egui::Vec2::new(1400.0, 1000.0)).idle(8);
    assert_eq!(tile_width(&fixture), wide_tile, "the strip returns with the room");
    fixture.room(egui::Vec2::new(1024.0, 1000.0)).idle(8);
    assert!(fixture.by_label("b.CR3").is_some(), "a 1024-point window still has the strip");

    // A group selected while the window hides the strip is counted in the bar, as with the strip turned off.
    set(&host, &mut fixture, "selectAll", json!(true));
    assert!(fixture.by_label("3 of 3 selected").is_none());
    fixture.room(egui::Vec2::new(720.0, 1000.0)).idle(8);
    assert!(fixture.by_label("3 of 3 selected").is_some(), "the bar counts the selection no tile shows");
    fixture.room(egui::Vec2::new(1400.0, 1000.0)).idle(8);
}

#[trial]
fn the_browse_field_keeps_the_strip_width_in_the_dividers_range_and_refuses_what_is_no_number() {
    let (host, mut fixture) = opened();
    let ctx = fixture.ctx().clone();
    let put = |value: Value| host.borrow_mut().set_json_field(&ctx, dialog_id(RawDevelopWorkspace::KEY), "browse", value);
    assert!(put(json!({"stripWidth": 1e39})).is_err(), "a number past the size's range is refused");
    assert_eq!(put(json!({"stripWidth": 9000.0})), Ok(()));
    assert_eq!(fields(&host)["browse"]["stripWidth"], json!(360.0), "a width past the widest is the widest");
    assert_eq!(put(json!({"stripWidth": 1.0})), Ok(()));
    assert_eq!(fields(&host)["browse"]["stripWidth"], json!(128.0), "a width under the narrowest is the narrowest");
    assert_eq!(put(json!({"grid": true})), Ok(()), "and the field still takes its next update");
    fixture.idle(4);
}

#[trial]
fn in_the_grid_a_photo_the_filter_hides_takes_no_marks() {
    let (host, mut fixture) = opened();
    focus_canvas(&mut fixture);
    set(&host, &mut fixture, "browse", json!({"grid": true, "filter": {"stars": 3}}));
    assert_eq!(order(&host), json!([1]), "only the three-star photo shows; the shown one is hidden");
    fixture.key(Key::Num5, Modifiers::NONE).idle(4);
    assert_eq!(fields(&host)["photos"][0]["rating"], json!(0), "the hidden shown photo keeps its stars");
    assert!(fixture.by_label("Star Rating").is_none(), "no star bar for a photo the grid hides");
    let ctx = fixture.ctx().clone();
    let refused = host.borrow_mut().set_json_field(&ctx, dialog_id(RawDevelopWorkspace::KEY), "rating", json!(4));
    assert!(refused.is_err(), "the automation field is refused too");
}

#[trial]
fn order_and_filter_rules() {
    let items = three();
    let mut browse = RawBrowse { sort: RawSortBy::Rating, reverse: true, ..RawBrowse::default() };
    assert_eq!(browse.order(&items), vec![1, 2, 0], "ties keep the order opened in, reversed with the rest");
    browse.sort = RawSortBy::Aperture;
    browse.reverse = false;
    assert_eq!(browse.order(&items), vec![0, 1, 2], "a sort without data falls back to added order");
    browse.sort = RawSortBy::CaptureDate;
    assert_eq!(browse.order(&items), vec![2, 0, 1], "a photo without the data comes after those with it");

    let mut filter = RawFilter::default();
    assert!(!filter.is_set());
    filter.stars = 3;
    filter.compare = RatingCompare::AtMost;
    assert!(filter.shows(&items[0]) && filter.shows(&items[1]), "at most three stars");
    filter.compare = RatingCompare::Exactly;
    assert!(!filter.shows(&items[0]) && filter.shows(&items[1]));
    let dated = RawFilter { date: Some("2026-05-01".into()), ..RawFilter::default() };
    assert!(dated.shows(&items[2]) && !dated.shows(&items[0]), "the Date filter matches the day");
}

#[trial]
fn scroll_leaves_preview_and_completion_controls_clear() {
    use craft_ui::testing::pointer;
    use egui::{Rect, Vec2};
    for horizontal in [false, true] {
        let host = Rc::new(RefCell::new(DialogHost::new()));
        let mut f = fixture(&host, &Rc::new(Cell::new(false)));
        let room = Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1100.0, 600.0));
        f.room(room.size());
        let items = (0..12).map(|n| RawFilmItem::new(format!("frame-{n}.NEF"))).collect();
        let open =
            RawDevelopOpen::new("frame-0.NEF", PixelSize::new(400, 200), RawTarget::OpenRaw, RawDevelopSettings::default()).filmstrip(items, 0);
        host.borrow_mut().open(HostedWorkspace::new(RawDevelopWorkspace::new(open), Source::new()));
        f.idle(12);
        if horizontal {
            focus_canvas(&mut f);
            f.key(Key::F, Modifiers::COMMAND | Modifiers::SHIFT).idle(8);
        }
        let measure = |f: &Fixture| {
            let canvas = f.by_role(Role::CANVAS).into_iter().next().expect("preview").rect;
            let buttons = ["Done", "Open", "Cancel"].map(|s| f.by_label(s).expect("completion control").rect);
            let mut list = f
                .by_role(Role::LIST_BOX)
                .into_iter()
                .find(|node| (0..12).any(|n| f.by_label(&format!("frame-{n}.NEF")).is_some_and(|tile| node.rect.contains(tile.center()))))
                .expect("filmstrip viewport")
                .rect;
            if horizontal {
                // The row's tiles run on under the settings, clipped to the preview's column.
                list.max.x = list.max.x.min(canvas.max.x);
            }
            for rect in [canvas, buttons[0], buttons[1], buttons[2]] {
                assert!(rect.is_positive() && room.expand(0.5).contains_rect(rect), "{rect:?}");
                assert!(!list.shrink(0.5).intersects(rect), "filmstrip {list:?} obscures {rect:?}");
            }
            if horizontal {
                assert!(list.min.y >= canvas.max.y - 1.0);
            } else {
                assert!(list.max.x <= canvas.min.x + 1.0);
            }
            (canvas, buttons, list)
        };
        let before = measure(&f);
        if !horizontal {
            let initial = f.by_label("frame-0.NEF").unwrap().rect;
            let wheel = initial.center();
            f.frame(vec![pointer::moved(wheel), pointer::wheel(-250.0)]).idle(8);
            assert!(f.by_label("frame-0.NEF").is_none_or(|first| first.rect.top() < initial.top()));
            assert_eq!(measure(&f), before);
        }
        let events = host.borrow_mut().get_mut::<Hosted>().unwrap().take_events();
        assert!(events.iter().all(|e| !matches!(e, craft_imaging::ui::raw_develop::RawDevelopEvent::Show(_))));
        // Nor does the strip take a click meant for a completion button.
        let cancel = f.by_label("Cancel").expect("Cancel");
        f.click(&cancel).idle(4);
        assert!(host.borrow_mut().take::<Hosted>().is_some(), "the click on Cancel closes the workspace");
    }
}

/// The browse bar (the filmstrip toggle, Grid View, Sort By, Filter) stays in the window however many raws a vertical
/// strip holds: the strip scrolls in the room beside it. Its toggle hides a long strip, and brings it back with the raw
/// shown in view.
#[trial]
fn the_bar_under_a_long_vertical_filmstrip_stays_in_the_window() {
    use egui::{Rect, Vec2};
    for count in [2, 64, 1000, 3000] {
        let host = Rc::new(RefCell::new(DialogHost::new()));
        let mut f = fixture(&host, &Rc::new(Cell::new(false)));
        let room = Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1100.0, 600.0));
        f.room(room.size());
        let items = (0..count).map(|n| RawFilmItem::new(format!("frame-{n}.NEF"))).collect();
        let shown = count / 2;
        let open = RawDevelopOpen::new(format!("frame-{shown}.NEF"), PixelSize::new(400, 200), RawTarget::OpenRaw, RawDevelopSettings::default())
            .filmstrip(items, shown);
        host.borrow_mut().open(HostedWorkspace::new(RawDevelopWorkspace::new(open), Source::new()));
        f.idle(12);
        let bar_in_window = |f: &Fixture| {
            let bar = ["Filmstrip", "Grid View", "Filter"].map(|label| f.by_label(label).unwrap_or_else(|| panic!("{label} at {count} raws")).rect);
            for rect in bar {
                assert!(rect.is_positive() && room.expand(0.5).contains_rect(rect), "the bar leaves the window at {count} raws: {rect:?}");
            }
        };
        let tile_in_window = |f: &Fixture| f.by_label(&format!("frame-{shown}.NEF")).is_some_and(|tile| room.expand(0.5).contains_rect(tile.rect));
        bar_in_window(&f);
        assert!(tile_in_window(&f), "the strip opens with the raw shown in view at {count} raws");
        for strip in [false, true] {
            let toggle = f.by_label("Filmstrip").expect("the toggle");
            f.click(&toggle).idle(8);
            bar_in_window(&f);
            assert_eq!(tile_in_window(&f), strip, "the strip shows, with the raw shown in view, only while it is on, at {count} raws");
        }
    }
}

#[trial]
fn showing_a_filtered_out_photo_does_not_select_a_visible_substitute() {
    // a.NEF is rated and labelled, so with Show Ratings & Color Labels on (the default) its tile's accessible name is
    // "a.NEF, <stars>, <label>", never the bare file name `by_label` matches exactly: look for the tile by its name.
    let tile_shown = |f: &Fixture, name: &str| {
        let tree = f.tree();
        let named = format!("{name}, ");
        tree.keys().into_iter().filter_map(|key| tree.name_of(key)).any(|text| text == name || text.starts_with(&named))
    };
    let (host, mut f) = opened();
    assert!(tile_shown(&f, "a.NEF"), "the lookup finds the rated, labelled tile before the filter hides it");
    set(&host, &mut f, "browse", json!({"filter": {"fileType": "cr3"}}));
    assert_eq!(order(&host), json!([0, 2]));
    let settings = RawDevelopSettings { exposure: 1.25, ..Default::default() };
    host.borrow_mut().get_mut::<Hosted>().unwrap().workspace_mut().show_item(1, settings, RawDevelopSettings::default(), None);
    f.idle(6);
    assert_eq!(order(&host), json!([0, 2]));
    assert!(!tile_shown(&f, "a.NEF"), "the filter still hides the photo shown");
    {
        let mut h = host.borrow_mut();
        let dialog = h.get_mut::<Hosted>().unwrap();
        assert!(dialog.take_events().iter().all(|e| !matches!(e, craft_imaging::ui::raw_develop::RawDevelopEvent::Show(_))));
        let w = dialog.workspace_mut();
        assert_eq!(w.session().exposure, 1.25);
        assert_eq!(w.items()[1].rating, 3);
        assert_eq!(w.items()[1].label, Some(RawLabel::Review));
    }
    set(&host, &mut f, "browse", json!({"filter": {}}));
    assert_eq!(order(&host), json!([0, 1, 2]));
    assert!(tile_shown(&f, "a.NEF"), "clearing the filter brings the shown photo's tile back");
}

#[trial]
fn filtered_active_reveals_once_when_its_tile_returns() {
    use craft_ui::testing::pointer;
    use egui::{Rect, Vec2};
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let mut f = fixture(&host, &Rc::new(Cell::new(false)));
    let room = Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1100.0, 600.0));
    f.room(room.size());
    let mut items: Vec<_> = (0..63).map(|i| RawFilmItem::new(format!("keep-{i}.CR3"))).collect();
    items.push(RawFilmItem::new("far.NEF"));
    let open = RawDevelopOpen::new("keep-0.CR3", PixelSize::new(400, 200), RawTarget::OpenRaw, RawDevelopSettings::default()).filmstrip(items, 0);
    host.borrow_mut().open(HostedWorkspace::new(RawDevelopWorkspace::new(open), Source::new()));
    f.idle(12);
    let first = f.by_label("keep-0.CR3").expect("initial first tile");
    let viewport = f.by_role(Role::LIST_BOX).into_iter().find(|t| t.rect.contains(first.center())).expect("strip").rect.intersect(room);
    let visible = |f: &Fixture| f.by_label("far.NEF").is_some_and(|t| viewport.expand(0.5).contains_rect(t.rect));
    assert!(!visible(&f), "fixture must start with the last photo offscreen");
    set(&host, &mut f, "browse", json!({"filter": {"fileType": "cr3"}}));
    let edit = RawDevelopSettings { exposure: 1.25, ..Default::default() };
    host.borrow_mut().get_mut::<Hosted>().unwrap().workspace_mut().show_item(63, edit, RawDevelopSettings::default(), None);
    f.idle(6);
    assert_eq!(order(&host), json!((0..63).collect::<Vec<_>>()));
    assert!(f.by_label("far.NEF").is_none());
    set(&host, &mut f, "browse", json!({"filter": {}}));
    f.idle(6);
    assert_eq!(order(&host), json!((0..64).collect::<Vec<_>>()));
    assert!(visible(&f), "clearing the filter must reveal the previously hidden active photo");
    for _ in 0..4 {
        f.frame(vec![pointer::moved(viewport.center()), pointer::wheel(250.0)]).idle(8);
    }
    assert!(!visible(&f), "manual scrolling must move away from the active photo");
    f.idle(8);
    assert!(!visible(&f), "an idle pass must not request the reveal again");
    let mut h = host.borrow_mut();
    let dialog = h.get_mut::<Hosted>().unwrap();
    assert!(dialog.take_events().iter().all(|e| !matches!(e, craft_imaging::ui::raw_develop::RawDevelopEvent::Show(_))));
    let w = dialog.workspace_mut();
    assert_eq!(w.selected(), vec![63]);
    assert_eq!(w.session().exposure, 1.25);
}

#[trial]
fn dragging_the_horizontal_filmstrip_divider_raises_the_strip_and_scales_its_pictures() {
    let (host, mut fixture) = opened();
    fixture.room(egui::Vec2::new(1400.0, 1000.0)).idle(8);
    set(&host, &mut fixture, "browse", json!({"orientation": "horizontal"}));
    let tile = |fixture: &Fixture| fixture.by_label("b.CR3").expect("a tile").rect;
    let canvas = |fixture: &Fixture| fixture.by_role(Role::CANVAS).into_iter().next().expect("the preview").rect;
    let height = |host: &Rc<RefCell<DialogHost>>| fields(host)["browse"]["stripHeight"].as_f64().expect("a height");
    let (tile_before, canvas_before, height_before) = (tile(&fixture), canvas(&fixture), height(&host));
    let width_before = fields(&host)["browse"]["stripWidth"].clone();
    let divider = fixture.by_label("Resize Filmstrip").expect("the divider").rect;
    assert!(
        canvas_before.max.y <= divider.center().y && divider.center().y <= tile_before.min.y,
        "the divider lies between the preview and the strip"
    );
    assert!(tile_before.max.y <= divider.center().y + height_before as f32 + 1.0, "a tile fits the strip's height: {tile_before:?}");
    let row = |fixture: &Fixture| fixture.by_role(Role::LIST_BOX).into_iter().next().expect("the strip").rect;
    assert_eq!(row(&fixture).height(), height_before as f32, "the strip is as high as the height kept");

    fixture.drag_at(divider.center(), egui::Vec2::new(0.0, -60.0)).idle(6);
    let (tile_after, height_after) = (tile(&fixture), height(&host));
    assert!(height_after > height_before, "a drag up raises the strip");
    assert!(tile_after.height() > tile_before.height() && tile_after.width() > tile_before.width(), "and its pictures grow with it");
    assert!(canvas(&fixture).height() < canvas_before.height(), "the preview gives the room");
    let divider = fixture.by_label("Resize Filmstrip").expect("the divider").rect;
    assert!(tile_after.max.y <= divider.center().y + height_after as f32 + 1.0, "a tile still fits the strip's height: {tile_after:?}");
    assert_eq!(fields(&host)["browse"]["stripWidth"], width_before, "the vertical strip's width is kept apart");

    let cancel = fixture.by_label("Cancel").expect("Cancel");
    fixture.click(&cancel).idle(4);
    assert!(host.borrow_mut().take::<Hosted>().is_some());
    open_three(&host);
    fixture.idle(10);
    assert_eq!(height(&host), height_after, "kept for the next opening");
    assert_eq!(tile(&fixture).height(), tile_after.height());

    let divider = fixture.by_label("Resize Filmstrip").expect("the divider");
    fixture.drag_at(divider.rect.center(), egui::Vec2::new(0.0, -700.0)).idle(6);
    let at_most = height(&host);
    assert!(at_most > height_after, "a long drag stops at the highest");
    let divider = fixture.by_label("Resize Filmstrip").expect("the divider");
    fixture.drag_at(divider.rect.center(), egui::Vec2::new(0.0, -100.0)).idle(6);
    assert_eq!(height(&host), at_most, "a further drag asks for no more");
    let divider = fixture.by_label("Resize Filmstrip").expect("the divider");
    fixture.drag_at(divider.rect.center(), egui::Vec2::new(0.0, 900.0)).idle(6);
    assert!(height(&host) < height_before, "a long drag down stops at the lowest");
    // The lowest is a height the strip does take: the row of its smallest tiles fills it.
    let lowest = height(&host) as f32;
    let row = row(&fixture);
    assert_eq!(lowest, 104.0);
    assert_eq!(row.height(), lowest, "the strip is as high as the height kept");
    assert!(tile(&fixture).max.y <= row.max.y && tile(&fixture).min.y >= row.min.y, "and holds its tiles");
    let divider = fixture.by_label("Resize Filmstrip").expect("the divider");
    fixture.drag_at(divider.rect.center(), egui::Vec2::new(0.0, 100.0)).idle(6);
    assert_eq!(height(&host) as f32, lowest, "a further drag down asks for no less");
    assert!(tile(&fixture).height() < tile_before.height(), "with smaller pictures");

    let divider = fixture.by_label("Resize Filmstrip").expect("the divider");
    fixture.click(&divider).idle(2);
    fixture.click(&divider).idle(6);
    assert_eq!(height(&host), height_before, "a double click sets the starting height back");
    let divider = fixture.by_label("Resize Filmstrip").expect("the divider");
    fixture.access(AccessActionKind::Focus, &divider).idle(4);
    fixture.key(Key::ArrowUp, Modifiers::NONE).idle(6);
    assert!(height(&host) > height_before, "an arrow key on the focused divider raises the strip");

    // The field keeps the height in the divider's range and refuses what is no number.
    set(&host, &mut fixture, "browse", json!({"stripHeight": 20.0}));
    assert_eq!(height(&host) as f32, lowest, "a height under the lowest is the lowest");
    set(&host, &mut fixture, "browse", json!({"stripHeight": 5000.0}));
    assert_eq!(height(&host), at_most, "a height over the highest is the highest");
    let ctx = fixture.ctx().clone();
    for bad in [json!({"stripHeight": 1e39}), json!({"stripHeight": -1e39})] {
        let refused = host.borrow_mut().set_json_field(&ctx, dialog_id(RawDevelopWorkspace::KEY), "browse", bad.clone());
        assert!(refused.is_err(), "{bad} is no height");
    }
    assert_eq!(height(&host), at_most, "a refused height changes nothing");

    // Without the names the pictures take their room.
    set(&host, &mut fixture, "browse", json!({"stripHeight": 200.0}));
    let named = tile(&fixture);
    set(&host, &mut fixture, "browse", json!({"showNames": false}));
    assert!(tile(&fixture).width() > named.width(), "a tile without its name has a larger picture in the same strip");
}
