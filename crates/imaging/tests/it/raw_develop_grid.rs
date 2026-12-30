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
use craft_ui::testing::{Fixture, trial};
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
    set(&host, &mut fixture, "browse", json!({"filter": {"stars": 0}}));
    assert_eq!(order(&host).as_array().map(Vec::len), Some(3), "no filter shows every photo");
    set(&host, &mut fixture, "browse", json!({"filter": {"stars": 3.0}}));
    assert_eq!(order(&host), json!([1]), "stars written with a zero fraction filter as well");
}

#[trial]
fn order_and_filter_rules() {
    let items = three();
    let mut browse = RawBrowse { sort: RawSortBy::Rating, reverse: true, ..RawBrowse::default() };
    assert_eq!(browse.order(&items), vec![1, 0, 2], "Reverse Order keeps ties in the order opened in");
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
fn names_sort_by_number_value_and_rejected_photos_rank_below_unrated() {
    let mut items: Vec<RawFilmItem> = ["IMG_10.NEF", "IMG_2.NEF", "img_1.NEF"].into_iter().map(RawFilmItem::new).collect();
    let mut browse = RawBrowse { sort: RawSortBy::FileName, ..RawBrowse::default() };
    assert_eq!(browse.order(&items), vec![2, 1, 0], "2 comes before 10, whatever the case");
    items[2].rejected = true;
    items[0].rating = 1;
    browse.sort = RawSortBy::Rating;
    assert_eq!(browse.order(&items), vec![2, 1, 0], "rejected, then unrated, then one star");

    let files: Vec<RawFilmItem> = ["IMG_10.NEF", "IMG_2.NEF", "IMG_9.DNG", "img_1.nef"].into_iter().map(RawFilmItem::new).collect();
    browse.sort = RawSortBy::FileType;
    assert_eq!(browse.order(&files), vec![2, 3, 1, 0], "by extension, then 1, 2, 10 among the files of one type");
}

#[trial]
fn names_that_differ_only_in_case_stay_as_opened() {
    for names in [["img_2.NEF", "IMG_2.NEF", "img_2.nef"], ["IMG_2.NEF", "img_2.nef", "img_2.NEF"]] {
        let items: Vec<RawFilmItem> = names.into_iter().map(RawFilmItem::new).collect();
        for sort in [RawSortBy::FileName, RawSortBy::FileType] {
            for reverse in [false, true] {
                let browse = RawBrowse { sort, reverse, ..RawBrowse::default() };
                assert_eq!(browse.order(&items), [0, 1, 2], "{names:?}, {sort:?}, reverse {reverse}");
            }
        }
    }
}

#[trial]
fn reverse_order_keeps_ties_as_opened_and_photos_without_the_data_last() {
    let mut items = three();
    let mut browse = RawBrowse { sort: RawSortBy::CaptureDate, reverse: true, ..RawBrowse::default() };
    assert_eq!(browse.order(&items), vec![2, 0, 1], "the dated photo stays first; the undated ones stay as opened");
    browse.sort = RawSortBy::Label;
    assert_eq!(browse.order(&items), vec![1, 0, 2], "the labelled photo stays ahead of the unlabelled ones");

    items[0].meta.captured = Some("2026-04-01T10:00:00".into());
    browse.sort = RawSortBy::CaptureDate;
    assert_eq!(browse.order(&items), vec![2, 0, 1], "the dated photos run backwards, the undated one stays last");

    browse.sort = RawSortBy::Added;
    assert_eq!(browse.order(&items), vec![2, 1, 0], "with no sort, the order opened in is reversed");
}

/// An aperture, focal length, exposure time or ISO speed of 0/0 is no number: such a photo sorts as one without the value.
#[trial]
fn a_photo_whose_value_is_not_a_number_sorts_last_in_either_direction() {
    let mut items: Vec<RawFilmItem> = (0..200).map(|at| RawFilmItem::new(format!("P{at:03}.NEF"))).collect();
    for (at, item) in items.iter_mut().enumerate() {
        let value = if at % 3 == 0 { f64::NAN } else { ((at * 37) % 200) as f64 };
        (item.meta.aperture, item.meta.focal_length, item.meta.shutter, item.meta.iso) = (Some(value), Some(value), Some(value), Some(value));
    }
    for sort in [RawSortBy::Aperture, RawSortBy::FocalLength, RawSortBy::ShutterSpeed, RawSortBy::Iso] {
        for reverse in [false, true] {
            let order = RawBrowse { sort, reverse, ..RawBrowse::default() }.order(&items);
            let values: Vec<f64> = order.iter().filter_map(|&at| items[at].meta.iso).collect();
            let known = values.iter().take_while(|value| !value.is_nan()).count();
            assert_eq!(known, 133, "{sort:?}, reverse {reverse}: the photos with a value come first");
            assert!(
                values[..known].windows(2).all(|pair| if reverse { pair[0] >= pair[1] } else { pair[0] <= pair[1] }),
                "{sort:?}, reverse {reverse}"
            );
            assert!(order[known..].is_sorted(), "{sort:?}, reverse {reverse}: the rest stay as opened");
        }
    }
}

fn marks_of(host: &Rc<RefCell<DialogHost>>, mark: &str) -> Vec<Value> {
    let photos = fields(host)["photos"].clone();
    (0..3).map(|index| photos[index][mark].clone()).collect()
}

#[trial]
fn the_hidden_count_says_how_many_the_filter_hides_and_show_hidden_photos_brings_them_back() {
    let (host, mut fixture) = opened();
    assert!(fixture.by_label("Show hidden photos").is_none(), "nothing is hidden");
    let left = |fixture: &Fixture| fixture.by_role(Role::CANVAS).into_iter().next().expect("the preview").rect.min.x;
    let before = left(&fixture);
    let _ = craft_ui::runtime::frame::take_output(fixture.ctx());
    set(&host, &mut fixture, "browse", json!({"filter": {"stars": 3}}));
    let announced = craft_ui::runtime::frame::take_output(fixture.ctx()).announcements;
    assert_eq!(announced.iter().filter(|text| text.contains("2 hidden, 1 selected")).count(), 1, "announced once: {announced:?}");
    fixture.idle(6);
    assert_eq!(left(&fixture), before, "the notice does not widen the filmstrip's column");
    assert!(fixture.by_label("2 hidden, 1 selected").is_some(), "the count is told while the filter row is closed, with the shown photo among them");
    let show = fixture.by_label("Show hidden photos").expect("the button");
    fixture.click(&show).idle(4);
    assert_eq!(order(&host), json!([0, 1, 2]), "every photo shows again");
    assert!(fixture.by_label("Show hidden photos").is_none());
}

#[trial]
fn select_all_leaves_a_photo_the_filter_hides_out_of_the_selection() {
    let (host, mut fixture) = opened();
    // Only b (shown) is selected; the filter leaves a alone in the strip.
    set(&host, &mut fixture, "browse", json!({"filter": {"stars": 3}}));
    assert_eq!(order(&host), json!([1]));
    // Focused once the filter bar is up, so its appearing cannot take the key from the canvas.
    focus_canvas(&mut fixture);
    fixture.key(Key::A, Modifiers::COMMAND).idle(4);
    assert_eq!(fields(&host)["filmstrip"]["selected"], json!([0, 1]), "the key: the shown raw and the raws the filter shows");
    set(&host, &mut fixture, "selectAll", json!(true));
    assert_eq!(fields(&host)["filmstrip"]["selected"], json!([0, 1]), "the automation field selects the same");
    set(&host, &mut fixture, "markedForDeletion", json!(true));
    assert_eq!(fields(&host)["photos"][2]["markedForDeletion"], json!(false), "the hidden photo is not marked for deletion");
    // Outside the grid view the shown photo is in the preview, hidden by the filter or not: it is selected and marked.
    assert_eq!(marks_of(&host, "markedForDeletion"), [json!(true), json!(true), json!(false)]);
    assert!(fixture.by_label("2 hidden, 1 selected").is_some(), "the count says a selected photo is among the hidden");

    // A raw selected before the filter hid it stays selected.
    set(&host, &mut fixture, "browse", json!({"filter": {}}));
    set(&host, &mut fixture, "select", json!([2]));
    set(&host, &mut fixture, "browse", json!({"filter": {"stars": 3}}));
    set(&host, &mut fixture, "selectAll", json!(true));
    assert_eq!(fields(&host)["filmstrip"]["selected"], json!([0, 1, 2]));
}

#[trial]
fn select_all_with_a_tile_focused_keeps_a_selected_photo_the_filter_hides() {
    for in_grid in [false, true] {
        let (host, mut fixture) = opened();
        set(&host, &mut fixture, "select", json!([2]));
        set(&host, &mut fixture, "browse", json!({"grid": in_grid, "filter": {"stars": 3}}));
        fixture.idle(4);
        // The one tile the filter leaves, added to the selection by a click that also takes the keyboard focus.
        let tree = fixture.tree();
        let mut tiles = [Role::LIST_BOX_OPTION, Role::LIST_ITEM].into_iter().flat_map(|role| fixture.by_role(role));
        let tile = tiles.find(|target| tree.name_of(target.node).is_some_and(|name| name.starts_with("a.NEF"))).expect("the tile");
        fixture.hold(Modifiers::COMMAND).click(&tile).hold(Modifiers::NONE).idle(4);
        assert_eq!(fields(&host)["filmstrip"]["selected"], json!([0, 1, 2]), "grid {in_grid}");
        fixture.key(Key::A, Modifiers::COMMAND).idle(4);
        assert_eq!(fields(&host)["filmstrip"]["selected"], json!([0, 1, 2]), "grid {in_grid}: the hidden photo stays selected");
    }
}

#[trial]
fn rated_unrated_and_rejected_photos_can_each_be_hidden() {
    let mut items = three();
    items[2].rating = 5;
    items[2].rejected = true;
    let order = |filter: RawFilter| RawBrowse { filter, ..RawBrowse::default() }.order(&items);
    assert_eq!(order(RawFilter { hide_rated: true, ..RawFilter::default() }), vec![0, 2], "a rejected photo is not a rated one");
    assert_eq!(order(RawFilter { hide_unrated: true, ..RawFilter::default() }), vec![1, 2]);
    assert_eq!(order(RawFilter { hide_rejected: true, ..RawFilter::default() }), vec![0, 1]);
    assert!(RawFilter { hide_rejected: true, ..RawFilter::default() }.is_set());
}

#[trial]
fn the_filter_row_hides_unrated_photos() {
    let (host, mut fixture) = opened();
    let filter = fixture.by_label("Filter").expect("the bar's Filter button");
    fixture.click(&filter).idle(4);
    let unrated = fixture.by_label("Show Unrated").expect("the check box");
    fixture.click(&unrated).idle(6);
    assert_eq!(order(&host), json!([1]), "only the rated photo is left");
    assert_eq!(fields(&host)["browse"]["filter"]["hideUnrated"], json!(true));
}
