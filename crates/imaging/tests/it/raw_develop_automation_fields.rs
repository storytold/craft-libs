//! RAW Develop's automation fields `scope`, `browse`, `samplers` and `viewCenter`: what a request may name, what it
//! changes and what the reply lists (photocraft#28727).

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use craft_behavior::PixelSize;
use craft_imaging::raw::{Demosaic, RawDevelopSettings};
use craft_imaging::ui::raw_develop::{RawDevelopOpen, RawDevelopWorkspace, RawFilmItem, RawTarget};
use craft_ui::canvas::NavigationOptions;
use craft_ui::dialog::{DialogHost, DialogResult, FieldRefusal, FullWindowWorkspace as _, HostedWorkspace, StackDialog as _, dialog_id};
use craft_ui::runtime::access::Role;
use craft_ui::testing::{Fixture, Target, pointer, trial};
use egui::{Event, Key, Modifiers, Vec2};
use serde_json::{Value, json};

use super::raw_develop::{Hosted, Source, fixture, focus_canvas};

/// The size of the picture: the one `Source` shows.
const SIZE: [u32; 2] = [400, 200];

/// Two raws being opened, the first shown, in a window opened for a picture of `size`.
fn two_raws(size: [u32; 2]) -> RawDevelopOpen {
    let items = ["a.CR3", "b.CR3"].into_iter().map(RawFilmItem::new).collect();
    RawDevelopOpen::new("a.CR3", PixelSize::new(size[0], size[1]), RawTarget::OpenRaw, RawDevelopSettings::default())
        .demosaic(Demosaic::Ahd)
        .filmstrip(items, 0)
}

fn show(host: &Rc<RefCell<DialogHost>>, open: RawDevelopOpen) {
    host.borrow_mut().open(HostedWorkspace::new(RawDevelopWorkspace::new(open), Source::new()));
}

/// A host with `open` on it, before the window's first pass.
fn hosting(open: RawDevelopOpen) -> (Rc<RefCell<DialogHost>>, Fixture) {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let fixture = fixture(&host, &Rc::new(Cell::new(false)));
    show(&host, open);
    (host, fixture)
}

fn opened() -> (Rc<RefCell<DialogHost>>, Fixture) {
    let (host, mut fixture) = hosting(two_raws(SIZE));
    fixture.idle(10);
    (host, fixture)
}

fn fields(host: &Rc<RefCell<DialogHost>>) -> Value {
    host.borrow().get::<Hosted>().and_then(|dialog| dialog.json_fields()).unwrap_or(Value::Null)
}

/// Sends one field, as a script does, and lets the window show the result.
fn set(host: &Rc<RefCell<DialogHost>>, fixture: &mut Fixture, field: &str, value: Value) -> Result<(), String> {
    let ctx = fixture.ctx().clone();
    let answer = host.borrow_mut().set_json_field(&ctx, dialog_id(RawDevelopWorkspace::KEY), field, value);
    fixture.idle(4);
    answer
}

/// The pixels the reply's samplers are on, in the order of their numbers.
fn sampled(host: &Rc<RefCell<DialogHost>>) -> Vec<[i64; 2]> {
    let points: Vec<[f64; 2]> = serde_json::from_value(fields(host)["samplers"].clone()).expect("the reply lists the samplers as points");
    points.iter().map(|point| point.map(|v| v.floor() as i64)).collect()
}

/// Whether the point `listed` of a reply is within a pixel of `at`.
fn at_point(listed: &Value, at: [f64; 2]) -> bool {
    (0..2).all(|axis| listed[axis].as_f64().is_some_and(|v| (v - at[axis]).abs() < 1.0))
}

fn preview(fixture: &Fixture) -> Target {
    fixture.by_role(Role::CANVAS).into_iter().next().expect("the workspace shows the preview")
}

/// Space going down or up, as a keyboard reports it.
fn space(pressed: bool) -> Event {
    Event::Key { key: Key::Space, physical_key: Some(Key::Space), pressed, repeat: false, modifiers: Modifiers::NONE }
}

#[trial]
fn a_key_that_scope_browse_or_the_filter_does_not_have_is_refused_by_name_and_changes_nothing() {
    let (host, mut fixture) = opened();
    let before = fields(&host);
    // Beside the key it does not have, each request names one that would apply on its own. `sorts` is a key the reply
    // lists, which nothing sets.
    for (field, value, refusal) in [
        ("scope", json!({"labReadouts": true, "tone": {"zone": "blacks", "delta": 5}}), FieldRefusal::Unknown.message("scope.tone")),
        ("browse", json!({"grid": true, "hand": true}), FieldRefusal::Unknown.message("browse.hand")),
        ("browse", json!({"reverse": true, "filter": {"stars": 1, "star": 1}}), FieldRefusal::Unknown.message("browse.filter.star")),
        ("browse", json!({"reverse": true, "sorts": ["added"]}), FieldRefusal::ReadOnly.message("browse.sorts")),
    ] {
        assert_eq!(set(&host, &mut fixture, field, value), Err(refusal.clone()), "the refusal names the key");
        assert_eq!(fields(&host), before, "{refusal}: the refused request changed nothing");
    }
}

#[trial]
fn a_scope_request_changes_only_the_settings_it_names() {
    let (host, mut fixture) = opened();
    set(&host, &mut fixture, "scope", json!({"shadowWarning": true, "highlightWarning": true})).expect("both warnings");
    set(&host, &mut fixture, "scope", json!({"labReadouts": true})).expect("the Lab readouts");
    let scope = fields(&host)["scope"].clone();
    assert_eq!(scope["labReadouts"], true, "the setting named is set");
    assert_eq!((&scope["shadowWarning"], &scope["highlightWarning"]), (&json!(true), &json!(true)), "the warnings it did not name stay on");
}

#[trial]
fn a_scope_request_before_the_first_pass_keeps_what_the_last_opening_saved() {
    let (host, mut fixture) = opened();
    set(&host, &mut fixture, "scope", json!({"shadowWarning": true, "view": "expanded"})).expect("the settings to keep");
    let cancel = fixture.by_label("Cancel").expect("Cancel");
    fixture.click(&cancel).idle(4);
    assert!(matches!(host.borrow_mut().take::<Hosted>(), Some(DialogResult::Cancel)));

    show(&host, two_raws(SIZE));
    let ctx = fixture.ctx().clone();
    let asked = host.borrow_mut().set_json_field(&ctx, dialog_id(RawDevelopWorkspace::KEY), "scope", json!({"labReadouts": true}));
    assert_eq!(asked, Ok(()), "a request before the window's first pass");
    fixture.idle(10);
    let scope = fields(&host)["scope"].clone();
    assert_eq!(scope["labReadouts"], true, "the setting named is set");
    assert_eq!((&scope["shadowWarning"], &scope["view"]), (&json!(true), &json!("expanded")), "the saved settings it did not name stay");
}

#[trial]
fn a_script_sets_the_color_samplers_and_a_list_the_tool_would_refuse_changes_nothing() {
    let (host, mut fixture) = opened();
    let readout = |fixture: &Fixture, number: &str| fixture.texts().iter().any(|run| run.text.starts_with(number));
    set(&host, &mut fixture, "samplers", json!([[10.2, 20.7], [300, 150]])).expect("two points on the picture");
    assert_eq!(sampled(&host), [[10, 20], [300, 150]], "the samplers are on the pixels the list names, in its order");
    assert!(readout(&fixture, "#1 ") && readout(&fixture, "#2 "), "and each shows its readout, as one the tool placed does");
    let reply = fields(&host);
    let read: Vec<Value> = reply["samplerReadouts"].as_array().into_iter().flatten().map(|readout| readout["position"].clone()).collect();
    assert_eq!(Value::from(read), reply["samplers"], "the readouts are read where the samplers are listed");

    // The tool refuses an eleventh sampler and one off the picture: a list with either is refused whole, as is a
    // value that is no list of points.
    let eleven: Vec<[u32; 2]> = (0..11).map(|n| [n * 10, 5]).collect();
    for refused in [json!(eleven), json!([[5, 5], [SIZE[0], 5]]), json!("none")] {
        assert!(set(&host, &mut fixture, "samplers", refused.clone()).is_err(), "{refused} is refused");
        assert_eq!(fields(&host)["samplers"], reply["samplers"], "{refused}: the samplers stay");
    }

    set(&host, &mut fixture, "samplers", json!([])).expect("an empty list");
    assert!(sampled(&host).is_empty() && !readout(&fixture, "#1 "), "an empty list removes every sampler");
}

#[trial]
fn a_script_moves_the_preview_to_a_point_of_the_picture() {
    let (host, mut fixture) = hosting(two_raws(SIZE));
    let middle = [f64::from(SIZE[0]) / 2.0, f64::from(SIZE[1]) / 2.0];
    assert!(at_point(&fields(&host)["viewCenter"], middle), "a fitted view is centred on the picture, before the first pass too");
    fixture.idle(10);

    // Zoomed in, the picture is larger than the preview, so the canvas has no need to move it back into view.
    set(&host, &mut fixture, "view", json!(1600)).expect("a zoom");
    set(&host, &mut fixture, "viewCenter", json!([120, 80])).expect("a point of the picture");
    assert!(at_point(&fields(&host)["viewCenter"], [120.0, 80.0]), "the reply lists the place set: {}", fields(&host)["viewCenter"]);
    let canvas = preview(&fixture);
    fixture.frame(vec![pointer::moved(canvas.center())]).idle(2);
    let under = fields(&host)["pointerReadout"]["position"].clone();
    assert!(at_point(&under, [120.0, 80.0]), "the middle of the preview shows that point of the picture: {under}");

    for refused in [json!([f64::from(SIZE[0]) + 1.0, 80]), json!([120, -1]), json!([120])] {
        assert!(set(&host, &mut fixture, "viewCenter", refused.clone()).is_err(), "{refused} is refused");
        assert!(at_point(&fields(&host)["viewCenter"], [120.0, 80.0]), "{refused}: the view stays");
    }
}

#[trial]
fn a_view_takes_a_place_only_where_a_pan_could_move_it() {
    let refused = Err(FieldRefusal::Inactive.message("viewCenter"));
    // Overscroll off, as the options come: the canvas keeps a picture that shows whole in the middle, fitted or not.
    let (host, mut fixture) = opened();
    let before = fields(&host);
    assert_eq!(set(&host, &mut fixture, "viewCenter", json!([120, 80])), refused, "no pan moves a fitted view there");
    assert_eq!(fields(&host), before, "the view stays fitted, where it was");
    set(&host, &mut fixture, "view", json!(50)).expect("a zoom at which the picture is smaller than the preview");
    assert_eq!(set(&host, &mut fixture, "viewCenter", json!([120, 80])), refused, "nor a view that shows the whole picture");

    // A script that opens the window, zooms and places the view at once: there is no fitted view to keep.
    let (host, mut fixture) = hosting(two_raws(SIZE));
    let ctx = fixture.ctx().clone();
    for (field, value) in [("view", json!(1600)), ("viewCenter", json!([120, 80]))] {
        let asked = host.borrow_mut().set_json_field(&ctx, dialog_id(RawDevelopWorkspace::KEY), field, value);
        assert_eq!(asked, Ok(()), "{field} before the first pass");
    }
    fixture.idle(10);
    assert!(at_point(&fields(&host)["viewCenter"], [120.0, 80.0]), "the window opens on that place: {}", fields(&host)["viewCenter"]);

    // Overscroll on: a pan moves a fitted view, once the window has laid it out.
    let mut navigation = NavigationOptions::default();
    navigation.overscroll = true;
    let (host, mut fixture) = hosting(two_raws(SIZE).navigation(navigation));
    let ctx = fixture.ctx().clone();
    let early = host.borrow_mut().set_json_field(&ctx, dialog_id(RawDevelopWorkspace::KEY), "viewCenter", json!([120, 80]));
    assert_eq!(early, refused, "before the first pass there is no view to pan");
    fixture.idle(10);
    assert_eq!(fields(&host)["view"], "fit", "so the window opens fitted");
    set(&host, &mut fixture, "viewCenter", json!([120, 80])).expect("Overscroll lets a pan move a fitted view");
    let (view, center) = (fields(&host)["view"].clone(), fields(&host)["viewCenter"].clone());
    assert!(view != "fit" && at_point(&center, [120.0, 80.0]), "the view is there and no longer fitted: {view} at {center}");
}

/// An app shows another raw in the open window (`show_item`), which need not have the size the window opened with.
#[trial]
fn a_place_is_checked_against_the_picture_the_view_shows() {
    let (host, mut fixture) = hosting(two_raws([SIZE[0] / 2, SIZE[1] / 2]));
    fixture.idle(10);
    set(&host, &mut fixture, "view", json!(1600)).expect("a zoom");
    set(&host, &mut fixture, "viewCenter", json!([300, 150])).expect("a point of the picture shown, past the size the window opened with");
    assert!(at_point(&fields(&host)["viewCenter"], [300.0, 150.0]), "the view is there: {}", fields(&host)["viewCenter"]);
}

#[trial]
fn a_refused_batch_of_fields_leaves_the_samplers_and_the_view_as_they_were() {
    let (host, mut fixture) = opened();
    set(&host, &mut fixture, "samplers", json!([[10, 20]])).expect("a sampler");
    set(&host, &mut fixture, "view", json!(1600)).expect("a zoom");
    set(&host, &mut fixture, "viewCenter", json!([120, 80])).expect("a place");
    let before = fields(&host);

    let batch = [
        ("samplers".to_owned(), json!([[300, 150], [5, 5]])),
        ("viewCenter".to_owned(), json!([200, 100])),
        ("view".to_owned(), json!("fit")),
        ("select".to_owned(), json!([99])),
    ];
    let ctx = fixture.ctx().clone();
    let refused = host.borrow_mut().set_json_fields(&ctx, dialog_id(RawDevelopWorkspace::KEY), &batch);
    assert!(refused.is_err(), "a place past the filmstrip refuses the batch");
    fixture.idle(4);
    let after = fields(&host);
    assert_eq!(after["samplers"], before["samplers"], "the samplers are as they were");
    assert_eq!((&after["view"], &after["viewCenter"]), (&before["view"], &before["viewCenter"]), "and so is the view");
}

#[trial]
fn a_pan_held_with_the_color_sampler_tool_goes_on_when_a_script_sets_the_samplers() {
    let (host, mut fixture) = opened();
    focus_canvas(&mut fixture);
    fixture.key(Key::S, Modifiers::NONE).idle(2);
    set(&host, &mut fixture, "view", json!(1600)).expect("a zoom at which a pan has room");
    let before = fields(&host)["viewCenter"][0].as_f64().expect("the place of the view");

    // Space held, the Hand pans while the Color Sampler tool stays selected: the picture is dragged to the left.
    let from = preview(&fixture).center();
    let by = Vec2::new(-80.0, 0.0);
    fixture.frame(vec![pointer::moved(from), space(true)]);
    fixture.frame(vec![pointer::press(from)]);
    fixture.frame(vec![pointer::moved(from + by * 0.5)]);
    set(&host, &mut fixture, "samplers", json!([[10, 20]])).expect("a list while the view is being panned");
    fixture.frame(vec![pointer::moved(from + by)]);
    fixture.frame(vec![pointer::release(from + by)]);
    fixture.frame(vec![space(false)]).idle(4);
    let after = fields(&host)["viewCenter"][0].as_f64().expect("the place of the view");
    assert!(after > before + 1.0, "the pan went on and the view shows a place further right: {before} then {after}");
}

#[trial]
fn a_sampler_being_dragged_is_let_go_when_a_script_sets_the_samplers() {
    let (host, mut fixture) = opened();
    let canvas = focus_canvas(&mut fixture);
    fixture.key(Key::S, Modifiers::NONE).idle(2);
    fixture.click(&canvas).idle(4);
    assert_eq!(sampled(&host).len(), 1, "a click of the Color Sampler tool places a sampler");

    // The sampler's readout took a row over the preview, so the preview is asked for again: its middle shows the sampler.
    let by = Vec2::new(60.0, 0.0);
    let held = preview(&fixture).center();
    fixture.drag_hold_at(held, by);
    set(&host, &mut fixture, "samplers", json!([[10, 20], [30, 40]])).expect("a list while the sampler is carried");
    fixture.release_at(held + by).idle(4);
    assert_eq!(sampled(&host), [[10, 20], [30, 40]], "the release moves no sampler of the list the script set");
}
