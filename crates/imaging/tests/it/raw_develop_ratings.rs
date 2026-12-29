//! RAW Develop's ratings, colour labels, reject and delete marks: the keys (on every selected photo), the star bar, the
//! filmstrip's right-click menu, what the tiles tell a screen reader and the automation fields.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use craft_imaging::ui::raw_develop::{RawDevelopEvent, RawDevelopWorkspace, RawFilmItem, RawLabel, RawTarget};
use craft_ui::dialog::{DialogHost, FullWindowWorkspace as _, HostedWorkspace, StackDialog as _, dialog_id};
use craft_ui::runtime::access::Role;
use craft_ui::testing::{Fixture, Target, pointer, trial};
use egui::{Key, Modifiers, Vec2};
use serde_json::json;

use super::raw_develop::{Hosted, Source, fixture, focus_canvas, open};

/// A host with RAW Develop open on two raws, the first shown, settled.
fn opened(target: RawTarget) -> (Rc<RefCell<DialogHost>>, Fixture) {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let mut fixture = fixture(&host, &Rc::new(Cell::new(false)));
    host.borrow_mut().open(HostedWorkspace::new(RawDevelopWorkspace::new(open(target)), Source::new()));
    fixture.idle(10);
    (host, fixture)
}

fn photos(host: &Rc<RefCell<DialogHost>>) -> Vec<RawFilmItem> {
    host.borrow_mut().get_mut::<Hosted>().map(|hosted| hosted.workspace().items().to_vec()).unwrap_or_default()
}

/// The accessible name of the filmstrip tile of `name`: the name, then what the tile shows.
fn tile_name(fixture: &Fixture, name: &str) -> String {
    let tree = fixture.tree();
    tree.keys()
        .into_iter()
        .filter_map(|key| tree.name_of(key).map(str::to_owned))
        .find(|text| text.starts_with(name) && text != name)
        .unwrap_or_default()
}

/// The open menu's row `name`: the bar under the preview has buttons of the same names.
fn menu_row(fixture: &Fixture, name: &str) -> Target {
    let tree = fixture.tree();
    [Role::MENU_ITEM, Role::MENU_ITEM_CHECK_BOX, Role::MENU_ITEM_RADIO]
        .into_iter()
        .flat_map(|role| fixture.by_role(role))
        .find(|target| tree.name_of(target.node) == Some(name))
        .expect("the menu's row")
}

#[trial]
fn keys_rate_label_reject_and_mark_the_shown_photo_only() {
    let (host, mut fixture) = opened(RawTarget::OpenRaw);
    focus_canvas(&mut fixture);

    fixture.key(Key::Num3, Modifiers::NONE).idle(2);
    assert_eq!(photos(&host)[0].rating, 3, "3 rates three stars");
    fixture.key(Key::Num0, Modifiers::NONE).idle(2);
    assert_eq!(photos(&host)[0].rating, 0, "0 clears the stars");

    fixture.key(Key::Num6, Modifiers::NONE).idle(2);
    assert_eq!(photos(&host)[0].label, Some(RawLabel::Select), "6 is Select");
    fixture.key(Key::Num6, Modifiers::NONE).idle(2);
    assert_eq!(photos(&host)[0].label, None, "the label the photo has takes it off");
    fixture.key(Key::Num9, Modifiers::NONE).idle(2);
    assert_eq!(photos(&host)[0].label, Some(RawLabel::Review), "9 is Review");
    fixture.key(Key::Num0, Modifiers::COMMAND | Modifiers::SHIFT).idle(2);
    assert_eq!(photos(&host)[0].label, Some(RawLabel::ToDo), "Ctrl+Shift+0 is To Do, not a rating");

    fixture.key(Key::Delete, Modifiers::ALT).idle(2);
    assert!(photos(&host)[0].rejected, "Alt+Delete rejects");
    fixture.key(Key::Delete, Modifiers::ALT).idle(2);
    assert!(!photos(&host)[0].rejected, "a second Alt+Delete takes it back");

    let other = &photos(&host)[1];
    assert_eq!((other.rating, other.label, other.rejected, other.delete), (0, None, false, false), "the photo not shown keeps its marks");
}

#[trial]
fn with_several_photos_selected_a_key_marks_each_of_them() {
    let (host, mut fixture) = opened(RawTarget::OpenRaw);
    host.borrow_mut().get_mut::<Hosted>().expect("open").workspace_mut().select(&[1]).expect("two raws");
    fixture.idle(2);
    focus_canvas(&mut fixture);
    fixture.key(Key::Num5, Modifiers::NONE).idle(2);
    fixture.key(Key::Num7, Modifiers::NONE).idle(2);
    let marked = photos(&host);
    assert_eq!(marked.len(), 2, "the workspace is still open with both photos");
    for photo in marked {
        assert_eq!((photo.rating, photo.label), (5, Some(RawLabel::Second)), "{} took the marks", photo.name);
    }
    fixture.key(Key::Num7, Modifiers::NONE).idle(2);
    let cleared = photos(&host);
    assert_eq!(cleared.len(), 2, "the workspace is still open with both photos");
    assert!(cleared.iter().all(|photo| photo.label.is_none()), "the shown photo's label taken off takes it off every selected one");

    // A right-click on the other selected photo keeps both selected, so the menu's row marks both.
    let tile = fixture
        .by_role(Role::LIST_ITEM)
        .into_iter()
        .find(|target| fixture.tree().name_of(target.node).is_some_and(|name| name.starts_with("IMG_0002.CR3")))
        .expect("the second photo's tile");
    // Near its top start corner, clear of the badge bar's parts, where the test window's narrower measuring passes also
    // place the strip.
    let at = tile.rect.left_top() + Vec2::new(16.0, 6.0);
    fixture.frame(vec![pointer::secondary(at, true)]);
    fixture.frame(vec![pointer::secondary(at, false)]);
    fixture.idle(4);
    let events = host.borrow_mut().get_mut::<Hosted>().map(Hosted::take_events).unwrap_or_default();
    assert!(!events.iter().any(|event| matches!(event, RawDevelopEvent::Show(_))), "the right-click shows no other photo: {events:?}");
    let reject = menu_row(&fixture, "Set as Reject");
    fixture.click(&reject).idle(4);
    let rejected = photos(&host);
    assert!(rejected.len() == 2 && rejected.iter().all(|photo| photo.rejected), "both selected photos are rejected: {rejected:?}");
}

#[trial]
fn the_star_bar_rates_and_its_trash_button_marks_for_deletion() {
    let (host, mut fixture) = opened(RawTarget::OpenRaw);
    let stars = fixture.by_label("Star Rating").expect("the star bar under the preview");
    let canvas = fixture.by_role(Role::CANVAS).into_iter().next().expect("the preview");
    assert!(stars.rect.min.y >= canvas.rect.max.y - 1.0, "the star bar sits under the preview");
    fixture.click_at(stars.rect.right_center() - Vec2::new(4.0, 0.0)).idle(2);
    assert!(photos(&host)[0].rating > 0, "a click on the stars rates the shown photo");

    let trash = fixture.by_label("Mark for Deletion").expect("the trash button beside the stars");
    fixture.click(&trash).idle(2);
    assert!(photos(&host)[0].delete, "the trash button marks the photo for deletion");
    fixture.click(&trash).idle(2);
    assert!(!photos(&host)[0].delete, "and a second click takes the mark back");
}

#[trial]
fn a_tile_tells_its_label_and_marks_in_words_not_colour_alone() {
    let (host, mut fixture) = opened(RawTarget::OpenRaw);
    focus_canvas(&mut fixture);
    fixture.key(Key::Num8, Modifiers::NONE).idle(2);
    fixture.key(Key::Num4, Modifiers::NONE).idle(2);
    fixture.key(Key::Delete, Modifiers::ALT).idle(4);
    assert_eq!(photos(&host)[0].label, Some(RawLabel::Approved));
    let name = tile_name(&fixture, "IMG_0001.CR3");
    for word in ["approved", "4", "rejected"] {
        assert!(name.to_lowercase().contains(word), "the tile's name tells {word}: {name:?}");
    }
    let set = host.borrow_mut().set_json_field(&fixture.ctx().clone(), dialog_id(RawDevelopWorkspace::KEY), "markedForDeletion", json!(true));
    assert_eq!(set, Ok(()));
    fixture.idle(4);
    assert!(tile_name(&fixture, "IMG_0001.CR3").to_lowercase().contains("marked for deletion"), "the deletion mark is named too");
}

#[trial]
fn the_filmstrip_menu_sets_a_rating_and_a_label() {
    let (host, mut fixture) = opened(RawTarget::OpenRaw);
    let tile = fixture.by_label("IMG_0001.CR3").expect("the shown photo's tile");
    fixture.frame(vec![pointer::secondary(tile.center(), true)]);
    fixture.frame(vec![pointer::secondary(tile.center(), false)]);
    fixture.idle(4);
    let rating = fixture.by_label("Set Rating").expect("the menu's Set Rating");
    fixture.click(&rating).idle(4);
    let two = fixture.by_label("2 Stars").expect("Set Rating's rows");
    fixture.click(&two).idle(4);
    assert_eq!(photos(&host)[0].rating, 2, "the row rates the photo");

    fixture.frame(vec![pointer::secondary(tile.center(), true)]);
    fixture.frame(vec![pointer::secondary(tile.center(), false)]);
    fixture.idle(4);
    let label = fixture.by_label("Set Label").expect("the menu's Set Label");
    fixture.click(&label).idle(4);
    let second = menu_row(&fixture, "Second");
    fixture.click(&second).idle(4);
    assert_eq!(photos(&host)[0].label, Some(RawLabel::Second), "the row labels the photo");
}

#[trial]
fn the_automation_fields_set_and_read_the_marks_and_a_filter_has_none() {
    let (host, fixture) = opened(RawTarget::OpenRaw);
    let ctx = fixture.ctx().clone();
    let id = dialog_id(RawDevelopWorkspace::KEY);
    for (field, value) in [("rating", json!(5)), ("label", json!("toDo")), ("rejected", json!(true)), ("markedForDeletion", json!(true))] {
        assert_eq!(host.borrow_mut().set_json_field(&ctx, id, field, value), Ok(()), "{field}");
    }
    assert!(host.borrow_mut().set_json_field(&ctx, id, "rating", json!(6)).is_err(), "six stars are refused");
    assert!(host.borrow_mut().set_json_field(&ctx, id, "label", json!("red")).is_err(), "an unknown label is refused");
    let fields = host.borrow().get::<Hosted>().and_then(|dialog| dialog.json_fields()).expect("fields");
    let shown = &fields["photos"][0];
    assert_eq!((shown["rating"].clone(), shown["label"].clone()), (json!(5), json!("toDo")));
    assert_eq!((shown["rejected"].clone(), shown["markedForDeletion"].clone()), (json!(true), json!(true)));
    assert_eq!(fields["photos"][1]["rating"], json!(0), "the other photo keeps its own");
    // A batch that fails on a later field leaves the marks as they were.
    let batch = [("markedForDeletion".to_owned(), json!(false)), ("rating".to_owned(), json!(6))];
    assert!(host.borrow_mut().set_json_fields(&ctx, id, &batch).is_err(), "six stars are refused");
    assert!(photos(&host)[0].delete && photos(&host)[0].rating == 5, "the refused batch put the marks back");
    assert_eq!(host.borrow_mut().set_json_field(&ctx, id, "label", json!(null)), Ok(()));
    assert_eq!(photos(&host)[0].label, None, "null takes the label off");

    // Stars written with a zero fraction, for the shown photo and for every photo at once.
    assert_eq!(host.borrow_mut().set_json_field(&ctx, id, "rating", json!(4.0)), Ok(()));
    assert_eq!(photos(&host)[0].rating, 4);
    let mut marks = fields["photos"].clone();
    marks[1]["rating"] = json!(2.0);
    assert_eq!(host.borrow_mut().set_json_field(&ctx, id, "photos", marks), Ok(()));
    assert_eq!((photos(&host)[0].rating, photos(&host)[1].rating), (5, 2));
    assert!(host.borrow_mut().set_json_field(&ctx, id, "rating", json!(4.5)).is_err(), "half a star is refused");

    let (filter, fixture) = opened(RawTarget::Filter);
    let refused = filter.borrow_mut().set_json_field(&fixture.ctx().clone(), id, "rating", json!(3));
    assert!(refused.is_err(), "a filter has no photos to rate");
}

#[trial]
fn a_label_reads_from_its_name_or_its_colour() {
    assert_eq!(RawLabel::from_xmp("To Do"), Some(RawLabel::ToDo));
    assert_eq!(RawLabel::from_xmp(" select "), Some(RawLabel::Select));
    assert_eq!(RawLabel::from_xmp("Green"), Some(RawLabel::Approved), "other applications name the colour");
    assert_eq!(RawLabel::from_xmp("Purple"), Some(RawLabel::ToDo));
    assert_eq!(RawLabel::from_xmp("Orange"), None, "a colour without a label of ours");
    for label in RawLabel::ALL {
        assert_eq!(RawLabel::from_xmp(label.xmp_name()), Some(label), "{label:?} reads back what it writes");
    }
}

#[trial]
fn the_bar_under_the_preview_sets_and_clears_the_shown_photos_colour_label() {
    let (host, mut fixture) = opened(RawTarget::OpenRaw);
    let review = fixture.by_label("Review").expect("the blue label's toggle");
    let canvas = fixture.by_role(Role::CANVAS).into_iter().next().expect("the preview");
    assert!(review.rect.min.y >= canvas.rect.max.y - 1.0, "the labels sit under the preview");
    fixture.click(&review).idle(4);
    assert_eq!(photos(&host)[0].label, Some(RawLabel::Review));
    assert_eq!(photos(&host)[1].label, None, "the photo not selected keeps its label");
    let review = fixture.by_label("Review").expect("the toggle");
    fixture.click(&review).idle(4);
    assert_eq!(photos(&host)[0].label, None, "the label the photo has takes it off");

    let (_, fixture) = opened(RawTarget::Filter);
    assert!(fixture.by_label("Review").is_none(), "a filter has no labels");
}

#[trial]
fn the_bar_under_the_preview_rejects_and_restores_the_shown_photo() {
    let (host, mut fixture) = opened(RawTarget::OpenRaw);
    let reject = fixture.by_label("Set as Reject").expect("the reject button beside the stars");
    let canvas = fixture.by_role(Role::CANVAS).into_iter().next().expect("the preview");
    assert!(reject.rect.min.y >= canvas.rect.max.y - 1.0, "the button sits under the preview");
    fixture.click(&reject).idle(4);
    let marked = photos(&host);
    assert!(marked[0].rejected && !marked[0].delete, "rejected, not marked for deletion");
    assert!(!marked[1].rejected);
    let reject = fixture.by_label("Set as Reject").expect("the button");
    fixture.click(&reject).idle(4);
    assert!(!photos(&host)[0].rejected, "a second press takes it back");

    let (_, fixture) = opened(RawTarget::Filter);
    assert!(fixture.by_label("Set as Reject").is_none(), "a filter has nothing to reject");
}
