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
    assert!(!rated(&fixture), "`showMarks` off: the tile shows neither");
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
fn star_ratings_and_colour_labels_show_and_hide_apart_and_the_older_switch_still_sets_both() {
    let (host, mut fixture) = opened();
    // The second photo has three stars and the Review label; the bar under the preview is the shown photo's.
    let named = |fixture: &Fixture, part: &str| {
        let tree = fixture.tree();
        tree.keys().into_iter().filter_map(|key| tree.name_of(key)).any(|name| name.starts_with("a.NEF") && name.contains(part))
    };
    let shows = |host: &Rc<RefCell<DialogHost>>| {
        let browse = fields(host)["browse"].clone();
        (browse["showRatings"].clone(), browse["showLabels"].clone())
    };
    assert!(named(&fixture, "3 stars") && named(&fixture, "Review"), "both show at first");
    assert!(fixture.by_label("Star Rating").is_some() && fixture.by_label("Review").is_some(), "and the bar has both");

    set(&host, &mut fixture, "browse", json!({"showLabels": false}));
    assert!(named(&fixture, "3 stars") && !named(&fixture, "Review"), "labels off: the stars stay on the tile");
    assert!(fixture.by_label("Star Rating").is_some() && fixture.by_label("Review").is_none(), "and in the bar");
    set(&host, &mut fixture, "browse", json!({"showRatings": false, "showLabels": true}));
    assert!(!named(&fixture, "3 stars") && named(&fixture, "Review"), "stars off: the label stays on the tile");
    assert!(fixture.by_label("Star Rating").is_none() && fixture.by_label("Review").is_some(), "and in the bar");

    // The filmstrip's menu has a row for each.
    for (row, after) in [("Show Star Ratings", (json!(true), json!(true))), ("Show Color Labels", (json!(true), json!(false)))] {
        let tile = fixture.by_label("b.CR3").expect("a tile");
        fixture.frame(vec![pointer::secondary(tile.center(), true)]);
        fixture.frame(vec![pointer::secondary(tile.center(), false)]);
        fixture.idle(4);
        let row = fixture.by_label(row).expect("the menu row");
        fixture.click(&row).idle(6);
        assert_eq!(shows(&host), after);
    }
    set(&host, &mut fixture, "browse", json!({"grid": true}));
    assert!(named(&fixture, "3 stars") && !named(&fixture, "Review"), "the grid view follows the same two");

    // The switch that stood for both still sets both, and does not go with either of their own.
    set(&host, &mut fixture, "browse", json!({"showMarks": true}));
    assert_eq!(shows(&host), (json!(true), json!(true)));
    let ctx = fixture.ctx().clone();
    let mixed = json!({"showMarks": false, "showLabels": true});
    assert!(host.borrow_mut().set_json_field(&ctx, dialog_id(RawDevelopWorkspace::KEY), "browse", mixed).is_err());
    assert_eq!(shows(&host), (json!(true), json!(true)), "a refused update changes nothing");

    // A value saved before the two were apart hides both; one saved since reads each by its own name.
    let read = |value: Value| serde_json::from_value::<RawBrowse>(value).expect("a browse value");
    let older = read(json!({"showMarks": false}));
    assert!(!older.show_marks && !older.show_labels);
    let newer = read(json!({"showRatings": false}));
    assert!(!newer.show_marks && newer.show_labels);
    assert_eq!(read(json!({})), RawBrowse::default());
    for name in ["showMarks", "showRatings"] {
        assert!(serde_json::from_value::<RawBrowse>(json!({ name: null })).is_err(), "`{name}` is on or off");
    }
}
