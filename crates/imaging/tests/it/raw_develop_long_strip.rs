//! RAW Develop's filmstrip with hundreds and thousands of photos, under the preview and down the side.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use craft_behavior::PixelSize;
use craft_imaging::raw::{Demosaic, RawDevelopSettings};
use craft_imaging::ui::raw_develop::{RawDevelopEvent, RawDevelopOpen, RawDevelopWorkspace, RawFilmItem, RawTarget};
use craft_ui::dialog::{DialogHost, FullWindowWorkspace as _, HostedWorkspace, StackDialog as _, dialog_id};
use craft_ui::runtime::access::Role;
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Key, Modifiers, Rect, Vec2};
use serde_json::{Value, json};

use super::raw_develop::{Hosted, Source, fixture};

/// The counts of photos every test of the strip under the preview runs over.
const COUNTS: [usize; 2] = [500, 1000];

/// RAW Develop open on photo `at` of `count` photos named by their place, in a small window, the filmstrip under the
/// preview when `horizontal`.
fn photos(count: usize, at: usize, horizontal: bool) -> (Rc<RefCell<DialogHost>>, Fixture) {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let mut fixture = fixture(&host, &Rc::new(Cell::new(false)));
    fixture.room(Vec2::new(1100.0, 760.0));
    let items: Vec<RawFilmItem> = (0..count).map(|at| RawFilmItem::new(format!("P{at:04}.NEF"))).collect();
    let open = RawDevelopOpen::new(format!("P{at:04}.NEF"), PixelSize::new(400, 200), RawTarget::OpenRaw, RawDevelopSettings::default())
        .filmstrip(items, at);
    host.borrow_mut().open(HostedWorkspace::new(RawDevelopWorkspace::new(open), Source::new()));
    if horizontal {
        // Before the first pass, as an app that kept the orientation opens it.
        set(&host, &mut fixture, json!({"orientation": "horizontal"}));
    }
    fixture.idle(10);
    (host, fixture)
}

/// Sets fields of the workspace's `browse` value.
fn set(host: &Rc<RefCell<DialogHost>>, fixture: &mut Fixture, browse: Value) {
    let ctx = fixture.ctx().clone();
    assert_eq!(host.borrow_mut().set_json_field(&ctx, dialog_id(RawDevelopWorkspace::KEY), "browse", browse), Ok(()));
    fixture.idle(4);
}

/// The view of the list named `name`: the filmstrip's ("Raw files") or Grid View's.
fn list(fixture: &Fixture, name: &str) -> Rect {
    let tree = fixture.tree();
    let lists = fixture.by_role(Role::LIST_BOX).into_iter();
    lists.filter(|list| tree.name_of(list.node).is_some_and(|text| text == name)).map(|list| list.rect).next().unwrap_or_else(|| panic!("{name}"))
}

/// The tiles built in the list named `name`, in the photos' order: each photo's place among the photos and its rect.
fn tiles(fixture: &Fixture, name: &str) -> Vec<(usize, Rect)> {
    let (tree, view) = (fixture.tree(), list(fixture, name));
    let mut all: Vec<(usize, Rect)> = tree
        .keys()
        .into_iter()
        .filter(|key| tree.role_of(*key).is_some_and(|role| role == Role::LIST_ITEM || role == Role::LIST_BOX_OPTION))
        .filter_map(|key| Some((tree.name_of(key)?.get(1..5)?.parse().ok()?, tree.bounds_of(key)?)))
        .filter(|(_, rect)| view.intersects(*rect))
        .collect();
    all.sort_by_key(|(at, _)| *at);
    all
}

/// How many photos' tiles the workspace built, in view or not. With Grid View on, those of the grid count too.
fn built_count(fixture: &Fixture) -> usize {
    let tree = fixture.tree();
    let tile = |role| role == Role::LIST_ITEM || role == Role::LIST_BOX_OPTION;
    let tiles = tree.keys().into_iter().filter(|key| tree.role_of(*key).is_some_and(tile));
    let places = tiles.filter_map(|key| tree.name_of(key)?.get(1..5)?.parse::<usize>().ok());
    places.collect::<std::collections::HashSet<_>>().len()
}

/// The tiles whole inside the view of the list named `name`.
fn in_view(fixture: &Fixture, name: &str) -> Vec<(usize, Rect)> {
    let view = list(fixture, name);
    tiles(fixture, name).into_iter().filter(|(_, rect)| view.expand(1.0).contains_rect(*rect)).collect()
}

/// The places of the photos whose tiles are whole inside the filmstrip's view.
fn strip_shows(fixture: &Fixture) -> Vec<usize> {
    in_view(fixture, STRIP).into_iter().map(|(at, _)| at).collect()
}

/// The filmstrip's name and Grid View's.
const STRIP: &str = "Raw files";
const GRID: &str = "Grid View";

/// Shows the photos the workspace asked for, as the host does, and returns the place of the photo shown.
fn shown(host: &Rc<RefCell<DialogHost>>, fixture: &mut Fixture) -> Option<usize> {
    let events = host.borrow_mut().get_mut::<Hosted>().map(Hosted::take_events).unwrap_or_default();
    for event in events {
        if let RawDevelopEvent::Show(index) = event {
            show(host, index);
        }
    }
    fixture.idle(10);
    let fields: Value = host.borrow().get::<Hosted>().and_then(|dialog| dialog.json_fields()).unwrap_or(Value::Null);
    fields["photos"].as_array().and_then(|photos| photos.iter().position(|photo| photo["shown"] == json!(true)))
}

/// The host shows photo `index`.
fn show(host: &Rc<RefCell<DialogHost>>, index: usize) {
    let settings = RawDevelopSettings::default();
    if let Some(hosted) = host.borrow_mut().get_mut::<Hosted>() {
        hosted.workspace_mut().show_item(index, settings.clone(), settings, Some(Demosaic::Ahd));
    }
}

/// The track and the thumb of the row's scroll bar, from what the pass painted: a track as wide as the strip along its
/// bottom edge with the thumb in it.
fn scroll_bar(fixture: &mut Fixture) -> Option<(Rect, Rect)> {
    let view = list(fixture, STRIP);
    let shapes = fixture.frame_shapes();
    let rects = || shapes.iter().filter_map(|shape| if let egui::Shape::Rect(rect) = shape { Some(rect.rect) } else { None });
    // The lowest such rect: a focus ring round the whole strip has the same width and bottom edge.
    let across = rects().filter(|rect| (rect.width() - view.width()).abs() < 1.0 && (rect.bottom() - view.bottom()).abs() < 1.0);
    let track = across.min_by(|a, b| a.height().total_cmp(&b.height()))?;
    let thumb = rects().find(|rect| track.expand(0.5).contains_rect(*rect) && rect.width() < track.width() / 2.0)?;
    Some((track, thumb))
}

/// The strip under the preview keeps one row of tiles, and builds few of them.
fn assert_one_row(fixture: &Fixture, case: &str) {
    let built = tiles(fixture, STRIP);
    let first = built.first().unwrap_or_else(|| panic!("the strip has tiles ({case})")).1;
    for (at, rect) in &built {
        assert!((rect.top() - first.top()).abs() < 0.5, "photo {at} is on the row of the others, not under it ({case}): {rect:?}");
    }
    let built = built_count(fixture);
    assert!(built * 10 < 500, "few of the tiles are built, in view or not ({case}): {built}");
}

#[trial]
fn a_filmstrip_of_500_and_of_1000_photos_under_the_preview_is_one_row_with_a_scroll_bar_and_builds_the_tiles_in_view() {
    for count in COUNTS {
        let case = format!("{count} photos");
        let (_host, mut fixture) = photos(count, 0, true);
        let first = in_view(&fixture, STRIP);
        assert_eq!(first.first().map(|(at, _)| *at), Some(0), "the strip starts at the first photo ({case})");
        assert!(first.len() >= 3, "several tiles show ({case}): {}", first.len());
        assert_one_row(&fixture, &case);
        // The preview keeps its room over the row.
        let canvas = fixture.by_role(Role::CANVAS).into_iter().next().unwrap_or_else(|| panic!("the preview ({case})")).rect;
        assert!(canvas.height() > 200.0 && canvas.bottom() <= first[0].1.top(), "the preview stands over the row ({case}): {canvas:?}");
        // The row's scroll bar, with its thumb at the row's start; the tiles stand over it.
        let (track, thumb) = scroll_bar(&mut fixture).unwrap_or_else(|| panic!("the strip has a scroll bar ({case})"));
        assert!(thumb.left() - track.left() < 4.0, "the thumb is at the row's start ({case}): {thumb:?} in {track:?}");
        assert!(first.iter().all(|(_, tile)| tile.bottom() <= track.top() + 0.5), "the tiles stand over the bar ({case})");
    }
}

#[trial]
fn a_filmstrip_under_the_preview_opened_on_or_turned_at_photo_300_of_500_and_of_1000_has_its_tile_in_view() {
    for count in COUNTS {
        let case = format!("{count} photos");
        let (_host, fixture) = photos(count, 300, true);
        assert!(strip_shows(&fixture).contains(&300), "the photo opened on is in the row's view ({case}): {:?}", strip_shows(&fixture));
        assert_one_row(&fixture, &case);
        // A strip opened down the side and then turned has it in view too.
        let (host, mut fixture) = photos(count, 300, false);
        set(&host, &mut fixture, json!({"orientation": "horizontal"}));
        fixture.idle(10);
        assert!(strip_shows(&fixture).contains(&300), "and in the row a column was turned into ({case}): {:?}", strip_shows(&fixture));
        assert_one_row(&fixture, &case);
    }
}

/// Sets the workspace's field `field` to `value`.
fn set_field(host: &Rc<RefCell<DialogHost>>, fixture: &mut Fixture, field: &str, value: Value) {
    let ctx = fixture.ctx().clone();
    assert_eq!(host.borrow_mut().set_json_field(&ctx, dialog_id(RawDevelopWorkspace::KEY), field, value), Ok(()), "{field}");
    fixture.idle(4);
}

/// Turns the wheel over the strip until its tiles have moved far along it.
fn wheel_away(fixture: &mut Fixture) {
    let over = list(fixture, STRIP).center();
    for _ in 0..8 {
        fixture.frame(vec![pointer::moved(over)]).frame(vec![pointer::wheel(-600.0)]).idle(4);
    }
}

#[trial]
fn a_filmstrip_turned_to_the_side_and_back_at_once_scrolls_to_the_photo_shown() {
    let (host, mut fixture) = photos(500, 0, true);
    wheel_away(&mut fixture);
    assert!(!strip_shows(&fixture).contains(&0), "the wheel scrolled away from the photo shown: {:?}", strip_shows(&fixture));
    // Both turns inside a fraction of a second.
    let ctx = fixture.ctx().clone();
    for orientation in ["vertical", "horizontal"] {
        let browse = json!({"orientation": orientation});
        assert_eq!(host.borrow_mut().set_json_field(&ctx, dialog_id(RawDevelopWorkspace::KEY), "browse", browse), Ok(()));
        fixture.idle(2);
    }
    fixture.idle(4);
    assert!(strip_shows(&fixture).contains(&0), "the photo shown is in view again: {:?}", strip_shows(&fixture));
}

#[trial]
fn a_photo_shown_again_after_one_the_filter_hides_scrolls_into_view() {
    let (host, mut fixture) = photos(500, 120, true);
    // Photo 120 gets a label, and a filter for photos without one hides it.
    set_field(&host, &mut fixture, "label", json!("select"));
    show(&host, 300);
    fixture.idle(10);
    assert!(strip_shows(&fixture).contains(&300), "photo 300 is in view: {:?}", strip_shows(&fixture));
    set(&host, &mut fixture, json!({"filter": {"labels": [null]}}));
    show(&host, 120);
    fixture.idle(10);
    assert!(!tiles(&fixture, STRIP).iter().any(|(at, _)| *at == 120), "the filter hides photo 120, which the preview shows");
    wheel_away(&mut fixture);
    assert!(!strip_shows(&fixture).contains(&300), "the wheel scrolled away from photo 300: {:?}", strip_shows(&fixture));
    show(&host, 300);
    fixture.idle(10);
    assert!(strip_shows(&fixture).contains(&300), "photo 300, shown again, is in view: {:?}", strip_shows(&fixture));
}

#[trial]
fn a_photo_the_host_shows_or_grid_view_picks_scrolls_into_the_view_of_the_filmstrip_under_the_preview() {
    for count in COUNTS {
        let case = format!("{count} photos");
        let (host, mut fixture) = photos(count, 0, true);
        assert!(!strip_shows(&fixture).contains(&300), "photo 300 is out of view at first ({case})");
        // The host shows another photo, far along the strip, and then one before it.
        show(&host, 300);
        fixture.idle(10);
        assert!(strip_shows(&fixture).contains(&300), "the photo the host shows comes into view ({case}): {:?}", strip_shows(&fixture));
        show(&host, count - 2);
        fixture.idle(10);
        assert!(strip_shows(&fixture).contains(&(count - 2)), "and so does the next one it shows ({case}): {:?}", strip_shows(&fixture));
        show(&host, 120);
        fixture.idle(10);
        assert!(strip_shows(&fixture).contains(&120), "and one back along the strip ({case}): {:?}", strip_shows(&fixture));
        assert_one_row(&fixture, &case);

        // A pick in Grid View: the strip, under the grid, scrolls to the photo picked.
        show(&host, 0);
        set(&host, &mut fixture, json!({"grid": true}));
        fixture.idle(10);
        let grid = list(&fixture, GRID).center();
        for _ in 0..3 {
            fixture.frame(vec![pointer::moved(grid)]).frame(vec![pointer::wheel(-400.0)]).idle(6);
        }
        let (at, tile) = *in_view(&fixture, GRID).last().unwrap_or_else(|| panic!("Grid View shows tiles ({case})"));
        assert!(!strip_shows(&fixture).contains(&at), "Grid View shows photo {at}, which the strip does not ({case}): {:?}", strip_shows(&fixture));
        fixture.click_at(tile.center()).idle(4);
        assert_eq!(shown(&host, &mut fixture), Some(at), "the click in Grid View shows the photo ({case})");
        assert!(strip_shows(&fixture).contains(&at), "and the strip scrolls to it ({case}): {:?}", strip_shows(&fixture));
    }
}

#[trial]
fn the_wheel_the_scroll_bar_and_the_end_and_home_keys_move_along_a_filmstrip_of_500_and_of_1000_photos_under_the_preview() {
    for count in COUNTS {
        let case = format!("{count} photos");
        let (host, mut fixture) = photos(count, 0, true);
        let first = in_view(&fixture, STRIP);
        // The wheel over the strip brings later photos in, sideways along the row.
        let over = first[0].1.center();
        for _ in 0..4 {
            fixture.frame(vec![pointer::moved(over)]).frame(vec![pointer::wheel(-400.0)]).idle(6);
        }
        let later = in_view(&fixture, STRIP);
        let (from, _) = *later.first().unwrap_or_else(|| panic!("tiles show after the wheel ({case})"));
        assert!(from > first.len(), "the wheel scrolled past the first tiles ({case}): from {from}");
        assert_one_row(&fixture, &case);
        assert!((first[0].1.top() - later[0].1.top()).abs() < 0.5, "the wheel moved the tiles along the row only ({case})");
        // The photo shown is the first still: the wheel scrolls away from it and the strip stays there.
        assert_eq!(shown(&host, &mut fixture), Some(0), "the wheel shows no other photo ({case})");
        assert_eq!(strip_shows(&fixture).first(), Some(&from), "and the strip stays where the wheel left it ({case})");

        // A click on a tile there shows its photo; End and Home then bring the tiles at the row's ends into view.
        fixture.click_at(later[0].1.center()).idle(4);
        assert_eq!(shown(&host, &mut fixture), Some(from), "the click shows the photo under it ({case})");
        fixture.key(Key::End, Modifiers::NONE).idle(6);
        assert_eq!(strip_shows(&fixture).last(), Some(&(count - 1)), "End brings the last tile into view ({case})");
        assert_one_row(&fixture, &case);
        fixture.key(Key::Home, Modifiers::NONE).idle(6);
        assert_eq!(strip_shows(&fixture).first(), Some(&0), "Home brings the first tile into view ({case})");

        // A drag of the scroll bar's thumb moves along the row too, and shows no other photo.
        let was = shown(&host, &mut fixture);
        let (track, thumb) = scroll_bar(&mut fixture).unwrap_or_else(|| panic!("the strip has a scroll bar ({case})"));
        fixture.frame(vec![pointer::moved(thumb.center())]).idle(2);
        fixture.drag_at(thumb.center(), Vec2::new(track.width() / 2.0, 0.0)).idle(6);
        let dragged = strip_shows(&fixture);
        assert!(dragged.first().is_some_and(|at| *at > count / 4), "the bar's thumb scrolled far along the row ({case}): {dragged:?}");
        assert_eq!(shown(&host, &mut fixture), was, "and showed no other photo ({case})");
    }
}

/// The strip down the side shows tiles, each as wide as the others, inside the window and the strip's own height, and
/// builds few of them.
fn assert_column(fixture: &Fixture, case: &str) {
    let (view, built) = (list(fixture, STRIP), tiles(fixture, STRIP));
    let window = Rect::from_min_size(egui::Pos2::ZERO, WIDE_ROOM);
    assert!(view.is_positive() && window.expand(0.5).contains_rect(view), "the strip stands inside the window ({case}): {view:?}");
    assert!(!in_view(fixture, STRIP).is_empty(), "the strip shows whole tiles ({case}): {built:?}");
    let count = built_count(fixture);
    assert!(count < 30, "few of the tiles are built, in view or not ({case}): {count}");
    for pair in built.windows(2) {
        assert!(pair[1].1.top() >= pair[0].1.bottom(), "the tiles stand one under the other ({case}): {pair:?}");
    }
    let canvas = fixture.by_role(Role::CANVAS).into_iter().next().unwrap_or_else(|| panic!("the preview ({case})")).rect;
    assert!(view.right() <= canvas.left() && canvas.width() > 200.0, "the preview keeps its room beside the strip ({case}): {canvas:?}");
    for label in ["Filmstrip", "Grid View", "Filter"] {
        let button = fixture.by_label(label).unwrap_or_else(|| panic!("{label} ({case})")).rect;
        assert!(window.expand(0.5).contains_rect(button), "the bar under the preview stays in the window ({case}): {label} {button:?}");
    }
}

/// A window with room for the widest strip beside the settings and the preview.
const WIDE_ROOM: Vec2 = Vec2::new(1500.0, 900.0);

#[trial]
fn a_filmstrip_of_1000_and_of_3000_photos_down_the_side_shows_and_scrolls_at_every_width() {
    for count in [1000, 3000] {
        let mut narrower = 0.0;
        for width in [128.0, 176.0, 250.0, 360.0] {
            let case = format!("{count} photos, {width} wide");
            let (host, mut fixture) = photos(count, 0, false);
            fixture.room(WIDE_ROOM);
            set(&host, &mut fixture, json!({"stripWidth": width}));
            fixture.idle(10);
            assert_column(&fixture, &case);
            let first = in_view(&fixture, STRIP);
            assert_eq!(first[0].0, 0, "the strip starts at the first photo ({case})");
            assert!(first[0].1.width() > narrower, "a wider strip has wider tiles ({case}): {:?}", first[0].1);
            narrower = first[0].1.width();

            // The wheel brings later photos in and shows none of them in the preview.
            for _ in 0..4 {
                fixture.frame(vec![pointer::moved(first[0].1.center())]).frame(vec![pointer::wheel(-600.0)]).idle(6);
            }
            let from = strip_shows(&fixture)[0];
            assert!(from > first.len(), "the wheel scrolled past the first tiles ({case}): from {from}");
            assert_column(&fixture, &case);
            assert_eq!(shown(&host, &mut fixture), Some(0), "the wheel shows no other photo ({case})");
            assert_eq!(strip_shows(&fixture)[0], from, "and the strip stays where the wheel left it ({case})");

            // A click shows the photo under it; End and Home reach the column's ends.
            let tile = in_view(&fixture, STRIP)[0].1;
            fixture.click_at(tile.center()).idle(4);
            assert_eq!(shown(&host, &mut fixture), Some(from), "the click shows the photo under it ({case})");
            fixture.key(Key::End, Modifiers::NONE).idle(6);
            assert_eq!(strip_shows(&fixture).last(), Some(&(count - 1)), "End brings the last tile into view ({case})");
            assert_column(&fixture, &case);
            fixture.key(Key::Home, Modifiers::NONE).idle(6);
            assert_eq!(strip_shows(&fixture).first(), Some(&0), "Home brings the first tile into view ({case})");

            // A photo the host shows, far down the column, scrolls into view.
            show(&host, count - 300);
            fixture.idle(10);
            assert!(strip_shows(&fixture).contains(&(count - 300)), "the photo shown is in view ({case}): {:?}", strip_shows(&fixture));
            assert_column(&fixture, &case);
        }
    }
}

#[trial]
fn a_long_filmstrip_down_the_side_keeps_the_photo_shown_in_view_as_its_width_changes_and_as_it_comes_back() {
    let at = 700;
    let (host, mut fixture) = photos(1000, at, false);
    fixture.room(WIDE_ROOM).idle(10);
    assert!(strip_shows(&fixture).contains(&at), "the photo opened on is in view: {:?}", strip_shows(&fixture));
    for width in [360.0, 128.0, 250.0, 176.0] {
        set(&host, &mut fixture, json!({"stripWidth": width}));
        fixture.idle(6);
        assert!(strip_shows(&fixture).contains(&at), "at {width} wide: {:?}", strip_shows(&fixture));
    }
    // The divider, a step at a time as a drag moves it.
    let divider = fixture.by_label("Resize Filmstrip").expect("the divider").rect.center();
    fixture.drag_at(divider, Vec2::new(150.0, 0.0)).idle(6);
    assert!(list(&fixture, STRIP).width() > 300.0, "the drag widens the strip");
    assert!(strip_shows(&fixture).contains(&at), "after a drag of the divider: {:?}", strip_shows(&fixture));
    // A window too narrow for the strip hides it, and the room gives it back at the photo shown.
    fixture.room(Vec2::new(700.0, 900.0)).idle(8);
    assert!(strips(&fixture).is_empty(), "no strip in a narrow window");
    fixture.room(WIDE_ROOM).idle(10);
    assert!(strip_shows(&fixture).contains(&at), "back with the room: {:?}", strip_shows(&fixture));
    // Another photo shown while the strip has no room is in view once it has.
    fixture.room(Vec2::new(700.0, 900.0)).idle(8);
    show(&host, 200);
    fixture.idle(8);
    fixture.room(WIDE_ROOM).idle(10);
    assert!(strip_shows(&fixture).contains(&200), "shown meanwhile: {:?}", strip_shows(&fixture));
}

/// The least size of the window, along the axis `room` takes it for, in which the strip shows.
fn least_room(fixture: &mut Fixture, room: impl Fn(f32) -> Vec2, (mut hidden, mut shows): (f32, f32)) -> f32 {
    while shows - hidden > 1.0 {
        let at = ((hidden + shows) / 2.0).round();
        fixture.room(room(at)).idle(8);
        *(if strips(fixture).is_empty() { &mut hidden } else { &mut shows }) = at;
    }
    shows
}

/// In the narrowest window that shows the strip, and just wider ones, the strip and the preview both have their least
/// width: the divider between them takes its own room.
#[trial]
fn a_filmstrip_down_the_side_has_its_least_width_in_the_narrowest_window_that_shows_it() {
    let (host, mut fixture) = photos(20, 0, false);
    set(&host, &mut fixture, json!({"stripWidth": 128.0}));
    fixture.room(WIDE_ROOM).idle(10);
    let least = list(&fixture, STRIP).width();
    let room = |width| Vec2::new(width, WIDE_ROOM.y);
    let narrowest = least_room(&mut fixture, room, (700.0, WIDE_ROOM.x));
    for wider in [0.0, 1.0, 2.0, 4.0, 8.0, 40.0] {
        fixture.room(room(narrowest + wider)).idle(8);
        let strip = list(&fixture, STRIP);
        assert!(strip.width() >= least - 0.25, "{wider} over the narrowest window, {narrowest}: {} wide, not {least}", strip.width());
    }
}

/// The lists named as the strip is.
fn strips(fixture: &Fixture) -> Vec<Rect> {
    let tree = fixture.tree();
    fixture
        .by_role(Role::LIST_BOX)
        .into_iter()
        .filter(|list| tree.name_of(list.node).is_some_and(|text| text == STRIP))
        .map(|list| list.rect)
        .collect()
}

/// In a low window, where the preview still has its least height, the strip is as high as asked for: the panes draw no
/// header, so none takes any of the room.
#[trial]
fn a_filmstrip_under_the_preview_is_as_high_as_asked_for_in_a_low_window() {
    let (host, mut fixture) = photos(20, 0, true);
    for height in [104.0, 200.0, 260.0] {
        set(&host, &mut fixture, json!({"stripHeight": height}));
        fixture.room(WIDE_ROOM).idle(10);
        let high = list(&fixture, STRIP).height();
        fixture.room(Vec2::new(WIDE_ROOM.x, 600.0)).idle(10);
        let low = list(&fixture, STRIP).height();
        assert!((low - high).abs() < 0.5, "{height} asked for: {low} high in a low window, {high} in a high one");
    }
}

#[trial]
fn a_filmstrip_of_1000_and_of_3000_photos_under_the_preview_shows_and_scrolls_at_every_height() {
    let at = 700;
    for count in [1000, 3000] {
        let (host, mut fixture) = photos(count, at, true);
        fixture.room(WIDE_ROOM).idle(10);
        assert!(strip_shows(&fixture).contains(&at), "the photo opened on is in view ({count} photos): {:?}", strip_shows(&fixture));
        let mut lower = 0.0;
        for height in [104.0, 136.0, 200.0, 260.0] {
            let case = format!("{count} photos, {height} high");
            show(&host, at);
            set(&host, &mut fixture, json!({"stripHeight": height}));
            fixture.idle(6);
            assert!(strip_shows(&fixture).contains(&at), "the photo shown stays in view ({case}): {:?}", strip_shows(&fixture));
            assert_one_row(&fixture, &case);
            let tile = in_view(&fixture, STRIP)[0].1;
            assert!(tile.height() > lower, "a higher strip has higher tiles ({case}): {tile:?}");
            lower = tile.height();
            let window = Rect::from_min_size(egui::Pos2::ZERO, WIDE_ROOM);
            assert!(window.expand(0.5).contains_rect(list(&fixture, STRIP)), "the strip stands inside the window ({case})");
            let (track, _) = scroll_bar(&mut fixture).unwrap_or_else(|| panic!("the strip has a scroll bar ({case})"));
            assert!(tile.bottom() <= track.top() + 0.5, "the tiles stand over the bar ({case}): {tile:?}, {track:?}");

            // The wheel, a click, End and Home reach every part of the row.
            let from = strip_shows(&fixture)[0];
            for _ in 0..4 {
                fixture.frame(vec![pointer::moved(tile.center())]).frame(vec![pointer::wheel(-600.0)]).idle(6);
            }
            let (later, under) = in_view(&fixture, STRIP)[0];
            assert!(later > from, "the wheel moves along the row ({case}): from {from} to {later}");
            fixture.click_at(under.center()).idle(4);
            assert_eq!(shown(&host, &mut fixture), Some(later), "the click shows the photo under it ({case})");
            fixture.key(Key::End, Modifiers::NONE).idle(6);
            assert_eq!(strip_shows(&fixture).last(), Some(&(count - 1)), "End brings the last tile into view ({case})");
            fixture.key(Key::Home, Modifiers::NONE).idle(6);
            assert_eq!(strip_shows(&fixture).first(), Some(&0), "Home brings the first tile into view ({case})");
            assert_one_row(&fixture, &case);
        }
    }
}
