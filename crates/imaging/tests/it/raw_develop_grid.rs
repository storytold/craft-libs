//! RAW Develop's grid view, sort, filter bar, filmstrip orientation and its show toggles.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use craft_behavior::PixelSize;
use craft_imaging::raw::{Demosaic, RawDevelopSettings};
use craft_imaging::ui::raw_develop::{
    RatingCompare, RawBrowse, RawDevelopCommands, RawDevelopOpen, RawDevelopWorkspace, RawFilmItem, RawFilmMeta, RawFilter, RawLabel, RawSortBy,
    RawTarget,
};
use craft_ui::dialog::{DialogHost, DialogResult, FullWindowWorkspace as _, HostedWorkspace, StackDialog as _, dialog_id};
use craft_ui::runtime::access::Role;
use craft_ui::runtime::commands::{self, FireSource};
use craft_ui::testing::{Fixture, Target, pointer, trial};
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

/// The tile of the photo `name`: the grid's when `in_grid`, else the one of the filmstrip beside it.
fn tile_beside(fixture: &Fixture, name: &str, in_grid: bool) -> Target {
    let tree = fixture.tree();
    let grid = fixture.by_role(Role::LIST_BOX).into_iter().find(|target| tree.name_of(target.node) == Some("Grid View")).expect("the grid");
    let named = |target: &Target| tree.name_of(target.node).is_some_and(|text| text.starts_with(name));
    fixture.by_role(Role::LIST_ITEM).into_iter().find(|target| named(target) && grid.rect.contains_rect(target.rect) == in_grid).expect("a tile")
}

/// Where the grid's tile of the photo `name` is.
fn tile_rect(fixture: &Fixture, name: &str) -> egui::Rect {
    tile_beside(fixture, name, true).rect
}

/// The name the grid's tile of the photo `name` reports.
fn tile_name(fixture: &Fixture, name: &str) -> String {
    fixture.tree().name_of(tile_beside(fixture, name, true).node).unwrap_or_default().to_owned()
}

/// Each photo's value of the field `mark`.
fn marks_of(host: &Rc<RefCell<DialogHost>>, mark: &str) -> Vec<Value> {
    let photos = fields(host)["photos"].clone();
    (0..3).map(|index| photos[index][mark].clone()).collect()
}

/// In Grid View, drags across the second and third tiles alone, from the space past the last one: the shown raw, the
/// first, is not swept.
fn sweep_past_the_shown_raw(fixture: &mut Fixture) {
    let (second, third) = (tile_rect(fixture, "a.NEF"), tile_rect(fixture, "c.CR3"));
    let from = third.right_top() + egui::Vec2::new(2.0, -2.0);
    fixture.drag_at(from, second.center() - from).idle(4);
}

#[trial]
fn a_drag_from_empty_space_in_the_grid_selects_the_tiles_it_sweeps() {
    let (host, mut fixture) = opened();
    set(&host, &mut fixture, "browse", json!({"grid": true}));
    let (first, second, third) = (tile_rect(&fixture, "b.CR3"), tile_rect(&fixture, "a.NEF"), tile_rect(&fixture, "c.CR3"));
    assert_eq!(fields(&host)["photos"][1]["selected"], json!(false));
    assert_eq!(fields(&host)["photos"][2]["selected"], json!(false));
    // From the empty space just outside the first tile's corner to far enough to reach the other two.
    let from = first.left_top() - egui::Vec2::splat(2.0);
    let to = second.center().max(third.center());
    fixture.drag_at(from, to - from).idle(4);
    let photos = fields(&host)["photos"].clone();
    assert_eq!(photos[1]["selected"], json!(true));
    assert_eq!(photos[2]["selected"], json!(true));
    assert_eq!(photos[0]["shown"], json!(true), "the shown raw does not change");

    // A drag across the other two tiles alone: the shown raw is not swept, so it is out of the selection and a mark
    // leaves it alone.
    sweep_past_the_shown_raw(&mut fixture);
    let photos = fields(&host)["photos"].clone();
    assert_eq!([&photos[0]["selected"], &photos[1]["selected"], &photos[2]["selected"]], [&json!(false), &json!(true), &json!(true)]);
    assert_eq!(photos[0]["shown"], json!(true), "it is still the raw shown");
    fixture.key(Key::Delete, Modifiers::ALT).idle(4);
    let photos = fields(&host)["photos"].clone();
    assert_eq!([&photos[0]["rejected"], &photos[1]["rejected"], &photos[2]["rejected"]], [&json!(false), &json!(true), &json!(true)]);
}

#[trial]
fn leaving_grid_view_after_a_drag_left_the_shown_raw_out_selects_it_with_the_tiles_swept() {
    let (host, mut fixture) = opened();
    set(&host, &mut fixture, "browse", json!({"grid": true}));
    let selected = |host: &Rc<RefCell<DialogHost>>| marks_of(host, "selected");
    // The badge's words are part of its tile's name.
    let badged = |fixture: &Fixture| {
        let tree = fixture.tree();
        let tiles = fixture.by_role(Role::LIST_ITEM);
        tiles.iter().filter(|tile| tree.name_of(tile.node).is_some_and(|name| name.contains("Shown in the preview, not selected"))).count()
    };
    assert_eq!(badged(&fixture), 0, "no badge while the shown raw is selected");
    sweep_past_the_shown_raw(&mut fixture);
    assert_eq!(selected(&host), [json!(false), json!(true), json!(true)]);
    assert_eq!(badged(&fixture), 1, "the shown raw's grid tile says it is not selected");
    assert!(tile_name(&fixture, "b.CR3").contains("not selected"), "and no other tile does");

    // G brings the preview back. It shows the first raw, so that raw is selected again: a mark made now reaches no
    // photo but the one in the preview and the ones the strip shows selected beside it.
    fixture.key(Key::G, Modifiers::NONE).idle(4);
    assert_eq!(fields(&host)["browse"]["grid"], json!(false));
    assert!(!fixture.by_role(Role::CANVAS).is_empty(), "the preview is back");
    assert_eq!(fields(&host)["photos"][0]["shown"], json!(true), "with the raw it showed before");
    assert_eq!(selected(&host), [json!(true), json!(true), json!(true)], "the raw in the preview is among the photos selected");
    fixture.key(Key::Delete, Modifiers::ALT).idle(4);
    assert_eq!(marks_of(&host, "rejected"), selected(&host), "the mark is on the photos selected, the one in the preview among them");

    // Grid View again: the raw stays selected, and its tile has no badge.
    fixture.key(Key::G, Modifiers::NONE).idle(4);
    assert_eq!(selected(&host), [json!(true), json!(true), json!(true)]);
    assert_eq!(badged(&fixture), 0);
}

#[trial]
fn a_grid_view_turned_off_from_outside_after_a_drag_selects_the_shown_raw_at_once() {
    let (host, mut fixture) = opened();
    set(&host, &mut fixture, "browse", json!({"grid": true}));
    sweep_past_the_shown_raw(&mut fixture);
    assert_eq!(marks_of(&host, "selected"), [json!(false), json!(true), json!(true)]);
    // Before the next pass draws the preview, the photos selected already hold the raw it will show.
    let ctx = fixture.ctx().clone();
    assert_eq!(host.borrow_mut().set_json_field(&ctx, dialog_id(RawDevelopWorkspace::KEY), "browse", json!({"grid": false})), Ok(()));
    assert_eq!(marks_of(&host, "selected"), [json!(true), json!(true), json!(true)]);

    // A pick is another matter: the raw picked is alone selected until the app shows it, in Grid View or not.
    set(&host, &mut fixture, "browse", json!({"grid": true}));
    let third = tile_rect(&fixture, "c.CR3").center();
    fixture.click_at(third).idle(4);
    set(&host, &mut fixture, "browse", json!({"grid": false}));
    assert_eq!(marks_of(&host, "selected"), [json!(false), json!(false), json!(true)]);
    assert_eq!(marks_of(&host, "shown"), [json!(true), json!(false), json!(false)]);
}

#[trial]
fn a_pick_after_a_drag_left_the_shown_raw_out_does_not_put_it_back() {
    for orientation in ["vertical", "horizontal"] {
        for in_grid in [false, true] {
            let case = format!("{orientation} strip, picked in the grid: {in_grid}");
            let (host, mut fixture) = opened();
            set(&host, &mut fixture, "browse", json!({"grid": true, "orientation": orientation}));
            sweep_past_the_shown_raw(&mut fixture);
            assert_eq!(marks_of(&host, "selected"), [json!(false), json!(true), json!(true)], "{case}");
            let third = tile_beside(&fixture, "c.CR3", in_grid);
            fixture.click(&third).idle(4);
            // The app has not shown the raw picked yet.
            assert_eq!(marks_of(&host, "shown"), [json!(true), json!(false), json!(false)], "{case}");
            assert_eq!(marks_of(&host, "selected"), [json!(false), json!(false), json!(true)], "the raw picked alone: {case}");
            fixture.key(Key::Delete, Modifiers::ALT).idle(4);
            assert_eq!(marks_of(&host, "rejected"), [json!(false), json!(false), json!(true)], "{case}");
        }
    }
}

/// Escape leaves the selection as the drag found it: a raw picked that the app has not shown yet is still selected alone,
/// in Grid View and out of it, so a delete mark reaches no other photo.
#[trial]
fn a_drag_cancelled_with_escape_keeps_an_unanswered_pick_alone() {
    let (host, mut fixture) = opened();
    set(&host, &mut fixture, "browse", json!({"grid": true}));
    let third = tile_rect(&fixture, "c.CR3");
    fixture.click_at(third.center()).idle(4);
    assert_eq!(marks_of(&host, "selected"), [json!(false), json!(false), json!(true)]);
    let from = third.right_top() + egui::Vec2::new(2.0, -2.0);
    let second = tile_rect(&fixture, "a.NEF").center();
    fixture.drag_hold_at(from, second - from);
    assert_eq!(marks_of(&host, "selected"), [json!(false), json!(true), json!(true)], "the drag sweeps two tiles");
    fixture.key(Key::Escape, Modifiers::NONE).release_at(second).idle(4);
    assert_eq!(marks_of(&host, "selected"), [json!(false), json!(false), json!(true)]);
    set(&host, &mut fixture, "browse", json!({"grid": false}));
    assert_eq!(marks_of(&host, "shown"), [json!(true), json!(false), json!(false)], "the app has not answered");
    assert_eq!(marks_of(&host, "selected"), [json!(false), json!(false), json!(true)], "the pick is still alone");
}

/// Only a plain drag selects the tiles it sweeps and no other: one that takes the shown raw out leaves it in, as a
/// Cmd/Ctrl-click on it does.
#[trial]
fn a_modified_drag_does_not_leave_the_shown_raw_out() {
    let (host, mut fixture) = opened();
    set(&host, &mut fixture, "browse", json!({"grid": true}));
    let second = tile_rect(&fixture, "a.NEF").center();
    fixture.hold(Modifiers::COMMAND).click_at(second).idle(2);
    assert_eq!(marks_of(&host, "selected"), [json!(true), json!(true), json!(false)]);
    let first = tile_rect(&fixture, "b.CR3");
    let from = first.left_top() - egui::Vec2::splat(2.0);
    fixture.drag_at(from, first.center() - from).hold(Modifiers::NONE).idle(4);
    assert_eq!(marks_of(&host, "selected"), [json!(true), json!(true), json!(false)]);
}

/// A Cmd/Ctrl-drag that sweeps the shown raw's tile and leaves it again changes nothing: an unanswered pick stays alone.
#[trial]
fn a_modified_drag_that_goes_back_keeps_an_unanswered_pick_alone() {
    let (host, mut fixture) = opened();
    set(&host, &mut fixture, "browse", json!({"grid": true}));
    let third = tile_rect(&fixture, "c.CR3").center();
    fixture.click_at(third).idle(4);
    let first = tile_rect(&fixture, "b.CR3");
    let from = first.left_top() - egui::Vec2::splat(2.0);
    fixture.hold(Modifiers::COMMAND).drag_hold_at(from, first.center() - from);
    assert_eq!(marks_of(&host, "selected"), [json!(true), json!(false), json!(true)], "the drag adds the shown raw");
    fixture.frame(vec![egui::Event::PointerMoved(from)]);
    fixture.release_at(from).hold(Modifiers::NONE).idle(4);
    assert_eq!(marks_of(&host, "selected"), [json!(false), json!(false), json!(true)]);
}

/// What a Cmd/Ctrl-drag leaves selected follows from the tiles it ends on: the shown raw, outside the selection at its
/// start, is not added because the drag swept its tile on the way.
#[trial]
fn a_modified_drag_that_passed_over_the_shown_raw_ends_as_one_that_did_not() {
    for over_shown in [false, true] {
        let (host, mut fixture) = opened();
        set(&host, &mut fixture, "browse", json!({"grid": true}));
        sweep_past_the_shown_raw(&mut fixture);
        assert_eq!(marks_of(&host, "selected"), [json!(false), json!(true), json!(true)]);
        let (first, second) = (tile_rect(&fixture, "b.CR3"), tile_rect(&fixture, "a.NEF"));
        // From the gap between the two tiles.
        let from = second.left_top() - egui::Vec2::splat(2.0);
        assert!(first.right() < from.x, "the second tile stands beside the first: {first:?}, {second:?}");
        fixture.hold(Modifiers::COMMAND);
        if over_shown {
            fixture.drag_hold_at(from, first.center() - from);
            assert_eq!(marks_of(&host, "selected"), [json!(true), json!(true), json!(true)], "the drag adds the shown raw");
            fixture.frame(vec![egui::Event::PointerMoved(second.center())]);
        } else {
            fixture.drag_hold_at(from, second.center() - from);
        }
        fixture.release_at(second.center()).hold(Modifiers::NONE).idle(4);
        assert_eq!(marks_of(&host, "selected"), [json!(false), json!(false), json!(true)], "over the shown raw: {over_shown}");
        fixture.key(Key::Delete, Modifiers::ALT).idle(4);
        assert_eq!(marks_of(&host, "rejected"), [json!(false), json!(false), json!(true)], "over the shown raw: {over_shown}");
    }
}

/// A Cmd/Ctrl-drag ends as one that began after the app had answered the pick, or after the shown raw was selected again
/// in another way, also when that happened while it was under way: the raw shown stays selected.
#[trial]
fn a_modified_drag_under_way_when_the_shown_raw_is_selected_again_does_not_leave_it_out() {
    for case in ["pick answered", "grid off and on", "selected"] {
        for cancelled in [false, true] {
            let mut ends = Vec::new();
            for before in [true, false] {
                let (host, mut fixture) = opened();
                set(&host, &mut fixture, "browse", json!({"grid": true}));
                // The raw shown is out of the selection: by a pick that waits for its answer, or by a drag.
                if case == "pick answered" {
                    let third = tile_rect(&fixture, "c.CR3").center();
                    fixture.click_at(third).idle(4);
                } else {
                    sweep_past_the_shown_raw(&mut fixture);
                }
                let shown = if case == "pick answered" { "c.CR3" } else { "b.CR3" };
                assert_eq!(marks_of(&host, "selected")[0], json!(false), "{case}");
                let join = |fixture: &mut Fixture| {
                    let ctx = fixture.ctx().clone();
                    let set = |field: &str, value| host.borrow_mut().set_json_field(&ctx, dialog_id(RawDevelopWorkspace::KEY), field, value);
                    match case {
                        "pick answered" => {
                            let settings = RawDevelopSettings::default;
                            let mut host = host.borrow_mut();
                            host.get_mut::<Hosted>().expect("open").workspace_mut().show_item(2, settings(), settings(), None);
                        }
                        "selected" => assert_eq!(set("select", json!([1, 2])), Ok(())),
                        _ => {
                            assert_eq!(set("browse", json!({"grid": false})), Ok(()));
                            assert_eq!(set("browse", json!({"grid": true})), Ok(()));
                        }
                    }
                    fixture.idle(4);
                };
                if before {
                    join(&mut fixture);
                }
                // Over the shown raw's own tile, which the drag takes out, and over the second one with it after a pick.
                let tile = tile_rect(&fixture, shown);
                let (from, to) = if case == "pick answered" {
                    (tile.right_top() + egui::Vec2::new(2.0, -2.0), tile_rect(&fixture, "a.NEF").center())
                } else {
                    (tile.left_top() - egui::Vec2::splat(2.0), tile.center())
                };
                fixture.hold(Modifiers::COMMAND).drag_hold_at(from, (to - from) * 0.4);
                if !before {
                    join(&mut fixture);
                }
                fixture.frame(vec![egui::Event::PointerMoved(to)]).idle(1);
                if cancelled {
                    fixture.key(Key::Escape, Modifiers::NONE);
                }
                fixture.release_at(to).hold(Modifiers::NONE).idle(4);
                let selected = marks_of(&host, "selected");
                let place = if case == "pick answered" { 2 } else { 0 };
                assert_eq!(selected[place], json!(true), "{case}, cancelled: {cancelled}, before: {before}: {selected:?}");
                ends.push(selected);
            }
            assert_eq!(ends[0], ends[1], "{case}, cancelled: {cancelled}");
        }
    }
}

/// Grid View left and entered again during a drag answers no pick: cancelled, the drag gives the pick back alone.
#[trial]
fn grid_view_left_during_a_drag_keeps_an_unanswered_pick_alone() {
    let (host, mut fixture) = opened();
    set(&host, &mut fixture, "browse", json!({"grid": true}));
    let third = tile_rect(&fixture, "c.CR3").center();
    fixture.click_at(third).idle(4);
    let first = tile_rect(&fixture, "b.CR3");
    let from = first.left_top() + egui::Vec2::new(4.0, -2.0);
    fixture.hold(Modifiers::COMMAND).drag_hold_at(from, first.center() - from);
    assert_eq!(marks_of(&host, "selected"), [json!(true), json!(false), json!(true)], "the drag adds the shown raw");
    let ctx = fixture.ctx().clone();
    for grid in [false, true] {
        assert_eq!(host.borrow_mut().set_json_field(&ctx, dialog_id(RawDevelopWorkspace::KEY), "browse", json!({"grid": grid})), Ok(()));
    }
    fixture.idle(2).key(Key::Escape, Modifiers::NONE).release_at(first.center()).hold(Modifiers::NONE).idle(4);
    assert_eq!(marks_of(&host, "selected"), [json!(false), json!(false), json!(true)]);
}

/// Grid View turned off and on again before a pass draws the preview: the raw a drag left out is selected again, as it is
/// when the preview was drawn between.
#[trial]
fn grid_view_turned_off_and_on_at_once_selects_the_shown_raw() {
    let (host, mut fixture) = opened();
    set(&host, &mut fixture, "browse", json!({"grid": true}));
    sweep_past_the_shown_raw(&mut fixture);
    assert_eq!(marks_of(&host, "selected"), [json!(false), json!(true), json!(true)]);
    let ctx = fixture.ctx().clone();
    for grid in [false, true] {
        assert_eq!(host.borrow_mut().set_json_field(&ctx, dialog_id(RawDevelopWorkspace::KEY), "browse", json!({"grid": grid})), Ok(()));
    }
    assert_eq!(marks_of(&host, "selected"), [json!(true), json!(true), json!(true)]);
}

/// A photo selected and then hidden by the filter stays selected when a Shift-drag adds others, and when a drag is
/// cancelled.
#[trial]
fn a_drag_that_adds_or_is_cancelled_keeps_the_selected_photos_the_filter_hides() {
    let (host, mut fixture) = opened();
    set(&host, &mut fixture, "browse", json!({"grid": true}));
    let second = tile_rect(&fixture, "a.NEF").center();
    fixture.hold(Modifiers::COMMAND).click_at(second).hold(Modifiers::NONE).idle(4);
    set(&host, &mut fixture, "browse", json!({"filter": {"fileType": "cr3"}}));
    assert_eq!(order(&host), json!([0, 2]));
    let hidden = [json!(true), json!(true), json!(false)];
    assert_eq!(marks_of(&host, "selected"), hidden);
    let third = tile_rect(&fixture, "c.CR3");
    let from = third.right_top() + egui::Vec2::new(2.0, -2.0);
    fixture.hold(Modifiers::SHIFT).drag_hold_at(from, third.center() - from);
    assert_eq!(marks_of(&host, "selected"), [json!(true), json!(true), json!(true)], "the drag adds a tile");
    fixture.key(Key::Escape, Modifiers::NONE).release_at(third.center()).idle(4);
    assert_eq!(marks_of(&host, "selected"), hidden, "cancelled");
    fixture.drag_at(from, third.center() - from).hold(Modifiers::NONE).idle(4);
    assert_eq!(marks_of(&host, "selected"), [json!(true), json!(true), json!(true)], "dropped");
}

/// A plain drag cancelled gives back the selected photos the filter hides, also when it hides them all: the drag then
/// found no selected tile. The raw a pick left out stays out.
#[trial]
fn a_plain_drag_cancelled_gives_back_a_selection_the_filter_hides_whole() {
    for (picked, swept) in [(false, true), (false, false), (true, true), (true, false)] {
        let case = format!("picked: {picked}, swept: {swept}");
        let (host, mut fixture) = opened();
        set(&host, &mut fixture, "browse", json!({"grid": true}));
        let third = tile_rect(&fixture, "c.CR3").center();
        // A pick the app has not answered is selected alone; a Cmd/Ctrl-click adds to the shown raw.
        fixture.hold(if picked { Modifiers::NONE } else { Modifiers::COMMAND }).click_at(third).hold(Modifiers::NONE).idle(4);
        set(&host, &mut fixture, "browse", json!({"filter": {"fileType": "nef"}}));
        assert_eq!(order(&host), json!([1]), "{case}");
        let before = marks_of(&host, "selected");
        assert_eq!(before, [json!(!picked), json!(false), json!(true)], "{case}");
        let tile = tile_rect(&fixture, "a.NEF");
        let from = tile.right_top() + egui::Vec2::new(2.0, -2.0);
        let by = if swept { tile.center() - from } else { egui::Vec2::new(40.0, 0.0) };
        fixture.drag_hold_at(from, by);
        fixture.key(Key::Escape, Modifiers::NONE).release_at(from + by).idle(4);
        assert_eq!(marks_of(&host, "selected"), before, "{case}: cancelled");
        set(&host, &mut fixture, "browse", json!({"grid": false}));
        assert_eq!(marks_of(&host, "selected"), before, "{case}: out of Grid View");
    }
}

/// A plain drag selects the tiles it sweeps and no other photo, also when it ends on the tiles that were selected at its
/// start: a selected photo the filter hides is then out of the selection, so a later mark does not reach it.
#[trial]
fn a_plain_drag_over_the_tiles_already_selected_drops_the_photos_the_filter_hides() {
    // The first tile is swept once, or left out again and swept a second time.
    for back in [false, true] {
        let (host, mut fixture) = opened();
        set(&host, &mut fixture, "browse", json!({"grid": true}));
        set(&host, &mut fixture, "selectAll", json!(true));
        set(&host, &mut fixture, "browse", json!({"filter": {"fileType": "cr3"}}));
        assert_eq!(order(&host), json!([0, 2]));
        assert_eq!(marks_of(&host, "selected"), [json!(true), json!(true), json!(true)]);
        let third = tile_rect(&fixture, "c.CR3");
        let from = third.right_top() + egui::Vec2::new(2.0, -2.0);
        let to = tile_rect(&fixture, "b.CR3").center();
        fixture.drag_hold_at(from, to - from);
        if back {
            for at in [third.center(), to] {
                fixture.frame(vec![egui::Event::PointerMoved(at)]);
            }
        }
        fixture.release_at(to).idle(4);
        assert_eq!(marks_of(&host, "selected"), [json!(true), json!(false), json!(true)], "back: {back}");
        set(&host, &mut fixture, "browse", json!({"filter": {}}));
        fixture.key(Key::Delete, Modifiers::ALT).idle(4);
        assert_eq!(marks_of(&host, "rejected"), [json!(true), json!(false), json!(true)], "back: {back}");
    }
}

/// A plain drag that sweeps no tile, with none of the tiles selected, leaves no hidden photo selected but the raw shown.
#[trial]
fn a_plain_drag_over_no_tile_drops_the_photos_the_filter_hides() {
    let (host, mut fixture) = opened();
    set(&host, &mut fixture, "browse", json!({"grid": true}));
    let third = tile_rect(&fixture, "c.CR3").center();
    fixture.hold(Modifiers::COMMAND).click_at(third).hold(Modifiers::NONE).idle(4);
    set(&host, &mut fixture, "browse", json!({"filter": {"fileType": "nef"}}));
    assert_eq!(marks_of(&host, "selected"), [json!(true), json!(false), json!(true)]);
    let from = tile_rect(&fixture, "a.NEF").right_top() + egui::Vec2::new(2.0, -2.0);
    fixture.drag_at(from, egui::Vec2::new(40.0, 0.0)).idle(4);
    assert_eq!(marks_of(&host, "selected"), [json!(true), json!(false), json!(false)]);
}

/// Grid View's key pressed twice before a pass draws the preview turns it off and on again: the raw a drag left out is
/// selected again, as when the `browse` field does it.
#[trial]
fn grid_view_pressed_twice_in_one_update_selects_the_shown_raw() {
    let (host, mut fixture) = opened();
    set(&host, &mut fixture, "browse", json!({"grid": true}));
    sweep_past_the_shown_raw(&mut fixture);
    assert_eq!(marks_of(&host, "selected"), [json!(false), json!(true), json!(true)]);
    let key = |pressed| egui::Event::Key { key: Key::G, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE };
    fixture.frame(vec![key(true), key(false), key(true), key(false)]).idle(4);
    assert_eq!(fields(&host)["browse"]["grid"], json!(true), "off and on again");
    assert_eq!(marks_of(&host, "selected"), [json!(true), json!(true), json!(true)]);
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

/// The middle of the grid's tile of the photo `name`.
fn grid_tile(fixture: &Fixture, name: &str) -> egui::Pos2 {
    // The strip shows the name too: the grid's tile is the one inside the grid's list.
    let tree = fixture.tree();
    let bounds = |role: Role, name: &str| -> Vec<egui::Rect> {
        let named = |key: &_| tree.role_of(*key) == Some(role) && tree.name_of(*key).is_some_and(|text| text.starts_with(name));
        tree.keys().into_iter().filter(named).filter_map(|key| tree.bounds_of(key)).collect()
    };
    let grid = bounds(Role::LIST_BOX, "Grid View").into_iter().next().expect("the grid");
    bounds(Role::LIST_ITEM, name).into_iter().find(|tile| grid.contains_rect(*tile)).expect("a grid tile").center()
}

/// The middle of the grid's c.CR3 tile.
fn third_tile(fixture: &Fixture) -> egui::Pos2 {
    grid_tile(fixture, "c.CR3")
}

/// A right-click at `at`.
fn right_click(fixture: &mut Fixture, at: egui::Pos2) {
    fixture.frame(vec![egui::Event::PointerMoved(at)]).frame(vec![pointer::secondary(at, true)]).frame(vec![pointer::secondary(at, false)]).idle(4);
}

/// Clicks the photo menu's row `name`: the bar under the grid can have a button of the same name, so the row is found
/// by its role.
fn click_menu_row(fixture: &mut Fixture, name: &str) {
    let tree = fixture.tree();
    let rows = [Role::MENU_ITEM, Role::MENU_ITEM_CHECK_BOX].into_iter().flat_map(|role| fixture.by_role(role));
    let row = rows.into_iter().find(|target| tree.name_of(target.node) == Some(name)).unwrap_or_else(|| panic!("no menu row {name}"));
    fixture.click(&row).idle(4);
}

#[trial]
fn a_right_click_on_a_grid_tile_opens_the_photo_menu_and_keeps_the_selection() {
    let (host, mut fixture) = opened();
    set(&host, &mut fixture, "browse", json!({"grid": true}));
    // b.CR3 is shown; a.NEF is selected beside it, c.CR3 is not.
    set(&host, &mut fixture, "select", json!([1]));
    let at = grid_tile(&fixture, "a.NEF");
    right_click(&mut fixture, at);
    assert_eq!(marks_of(&host, "selected"), [json!(true), json!(true), json!(false)], "the right-click leaves the selection as it was");
    click_menu_row(&mut fixture, "Set as Reject");
    assert_eq!(marks_of(&host, "rejected"), [json!(true), json!(true), json!(false)], "the row marks both selected photos");
}

#[trial]
fn the_grid_menu_of_an_unselected_tile_marks_that_photo_alone() {
    let (host, mut fixture) = opened();
    set(&host, &mut fixture, "browse", json!({"grid": true}));
    // b.CR3 is shown and alone selected.
    let at = third_tile(&fixture);
    right_click(&mut fixture, at);
    assert_eq!(marks_of(&host, "selected"), [json!(true), json!(false), json!(false)], "the right-click selects nothing");
    assert_eq!(marks_of(&host, "shown"), [json!(true), json!(false), json!(false)], "and shows no other photo");
    click_menu_row(&mut fixture, "Mark for Deletion");
    assert_eq!(
        marks_of(&host, "markedForDeletion"),
        [json!(false), json!(false), json!(true)],
        "the row marks the photo under the pointer, not the shown one"
    );
    // With the menu closed, a key's mark is the selection's again.
    fixture.key(Key::Delete, Modifiers::ALT).idle(4);
    assert_eq!(marks_of(&host, "rejected"), [json!(true), json!(false), json!(false)]);
}

/// Whether the open menu's row `name` is greyed.
fn menu_row_greyed(fixture: &Fixture, name: &str) -> bool {
    let tree = fixture.tree();
    let rows = [Role::MENU_ITEM, Role::MENU_ITEM_CHECK_BOX].into_iter().flat_map(|role| fixture.by_role(role));
    let row = rows.into_iter().find(|target| tree.name_of(target.node) == Some(name)).unwrap_or_else(|| panic!("no menu row {name}"));
    tree.is_disabled_key(row.node)
}

#[trial]
fn the_grid_menu_of_an_unselected_tile_greys_the_rows_that_act_on_the_selection() {
    let (host, mut fixture) = opened();
    set(&host, &mut fixture, "browse", json!({"grid": true}));
    // b.CR3 is shown and alone selected. The menu of c.CR3 is that photo's: the rows that copy the shown raw's settings
    // would reach another photo than the one under the pointer, so they are greyed and do not run.
    let at = third_tile(&fixture);
    right_click(&mut fixture, at);
    for row in ["Copy Edit Settings", "Copy Selected Edit Settings…", "Paste Edit Settings", "Sync Settings…"] {
        assert!(menu_row_greyed(&fixture, row), "{row} is greyed on a tile outside the selection");
    }
    for row in ["Set as Reject", "Mark for Deletion"] {
        assert!(!menu_row_greyed(&fixture, row), "{row} marks the tile");
    }
    assert!(!commands::fire(fixture.ctx(), RawDevelopCommands::CopySettings, FireSource::Menu), "a greyed row sends no command");
    fixture.idle(2);
    assert_eq!(fields(&host)["copiedGroups"], Value::Null, "nothing was copied");
    fixture.key(Key::Escape, Modifiers::NONE).idle(4);

    // The menu of a tile inside the selection acts on the selection, so its copy rows are live.
    let at = grid_tile(&fixture, "b.CR3");
    right_click(&mut fixture, at);
    for row in ["Copy Edit Settings", "Copy Selected Edit Settings…", "Set as Reject"] {
        assert!(!menu_row_greyed(&fixture, row), "{row} is live on a selected tile");
    }
    click_menu_row(&mut fixture, "Copy Edit Settings");
    assert_ne!(fields(&host)["copiedGroups"], Value::Null, "the shown raw's settings were copied");
}

#[trial]
fn a_photo_menu_closed_without_a_choice_leaves_no_tile_for_a_later_menu_command() {
    let (host, mut fixture) = opened();
    set(&host, &mut fixture, "browse", json!({"grid": true}));
    // The menu of c.CR3, a tile outside the selection, closed with Escape: no press and no command follows it.
    let at = third_tile(&fixture);
    right_click(&mut fixture, at);
    assert!(!menu_row_greyed(&fixture, "Set as Reject"));
    fixture.key(Key::Escape, Modifiers::NONE).idle(4);
    assert!(fixture.by_role(Role::MENU_ITEM).is_empty(), "the menu is closed");
    // A mark another menu sends now, an app's menu bar say, is the selection's: the tile of the closed menu is forgotten.
    assert!(commands::fire(fixture.ctx(), RawDevelopCommands::Reject, FireSource::Menu));
    fixture.idle(4);
    assert_eq!(marks_of(&host, "rejected"), [json!(true), json!(false), json!(false)], "the shown raw, not the tile right-clicked before");
}

/// An app that refuses the pending pick during a modified drag replaces the drag's starting selection.
#[trial]
fn a_refused_pick_stays_out_when_a_modified_drag_is_cancelled_or_finished() {
    for modifier in [Modifiers::COMMAND, Modifiers::SHIFT, Modifiers::ALT] {
        for cancelled in [true, false] {
            let (host, mut fixture) = opened();
            set(&host, &mut fixture, "browse", json!({"grid": true}));
            let third = tile_rect(&fixture, "c.CR3").center();
            fixture.click_at(third).idle(4);
            assert_eq!(marks_of(&host, "selected"), [json!(false), json!(false), json!(true)]);
            let tile = tile_rect(&fixture, "a.NEF");
            let from = tile.left_top() - egui::Vec2::splat(2.0);
            let to = tile.center();
            fixture.hold(modifier).drag_hold_at(from, (to - from) * 0.4);
            let ctx = fixture.ctx().clone();
            assert_eq!(host.borrow_mut().set_json_field(&ctx, dialog_id(RawDevelopWorkspace::KEY), "select", json!([])), Ok(()));
            fixture.idle(4).frame(vec![egui::Event::PointerMoved(to)]).idle(1);
            if cancelled {
                fixture.key(Key::Escape, Modifiers::NONE);
            }
            fixture.release_at(to).hold(Modifiers::NONE).idle(4);
            let selected = marks_of(&host, "selected");
            fixture.key(Key::Delete, Modifiers::ALT).idle(4);
            assert_eq!(marks_of(&host, "rejected"), selected, "Reject follows only the final selection");
            assert_eq!(selected, [json!(true), json!(!cancelled && !modifier.alt), json!(false)], "{modifier:?}, cancelled: {cancelled}");
            let shown = tile_rect(&fixture, "b.CR3").center();
            right_click(&mut fixture, shown);
            click_menu_row(&mut fixture, "Mark for Deletion");
            assert_eq!(marks_of(&host, "markedForDeletion"), selected);
        }
    }
}
