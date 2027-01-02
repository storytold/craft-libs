//! photocraft#28709: RAW Develop's before and after views, side by side and split.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use craft_behavior::kurbo::Point;
use craft_imaging::ui::raw_develop::{RawDevelopSource, RawDevelopWorkspace, RawTarget};
use craft_ui::canvas::ToolHost;
use craft_ui::dialog::{DialogHost, FullWindowWorkspace as _, HostedWorkspace, StackDialog as _};
use craft_ui::runtime::access::Role;
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Key, Modifiers, Rect, Shape, TextureId, Vec2};
use serde_json::{Value, json};

use super::raw_develop::{Hosted, Source, fixture, focus_canvas, nudge, open};

type Host = Rc<RefCell<DialogHost>>;

fn shown() -> (Host, Fixture, Arc<Source>) {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let mut fixture = fixture(&host, &Rc::new(Cell::new(false)));
    let source = Source::new();
    host.borrow_mut().open(HostedWorkspace::new(RawDevelopWorkspace::new(open(RawTarget::Filter)), source.clone()));
    fixture.idle(10);
    (host, fixture, source)
}

fn field(host: &Host, name: &str) -> Value {
    let fields = host.borrow_mut().get_mut::<Hosted>().and_then(|hosted| hosted.workspace().json_fields(&**hosted.source()));
    fields.and_then(|fields| fields.get(name).cloned()).unwrap_or_default()
}

fn set(host: &Host, fixture: &mut Fixture, source: &Source, view: Value) -> Result<(), String> {
    let source: &dyn RawDevelopSource = source;
    let set = host.borrow_mut().get_mut::<Hosted>().expect("open").workspace_mut().set_json_field(fixture.ctx(), source, "beforeAfter", view);
    fixture.idle(6);
    set
}

fn canvases(fixture: &Fixture) -> Vec<Rect> {
    fixture.by_role(Role::CANVAS).iter().map(|canvas| canvas.rect).collect()
}

/// The picture point in the middle of the preview.
fn center(host: &Host, fixture: &Fixture) -> Point {
    let canvas = host.borrow_mut().get_mut::<Hosted>().and_then(|hosted| hosted.canvas()).expect("the preview has a canvas");
    ToolHost::shown_space(fixture.ctx(), canvas).expect("the canvas has shown").view.center
}

/// The size on screen of the picture painted in each of `panes`.
fn painted(shapes: &[Shape], panes: &[Rect]) -> Vec<Vec2> {
    placed(shapes, panes).iter().map(Rect::size).collect()
}

/// The picture painted in each of `panes`, from the middle of its pane.
fn placed(shapes: &[Shape], panes: &[Rect]) -> Vec<Rect> {
    let picture = |pane: &Rect| {
        let textured = shapes.iter().filter(|shape| matches!(shape, Shape::Mesh(mesh) if mesh.texture_id != TextureId::default()));
        let parts = textured.map(Shape::visual_bounding_rect).filter(|part| pane.contains(part.center()));
        parts.fold(Rect::NOTHING, Rect::union).translate(-pane.center().to_vec2())
    };
    panes.iter().map(picture).collect()
}

/// Where `text` is written over the picture.
fn named(fixture: &Fixture, text: &str) -> Rect {
    fixture.texts().iter().find(|run| run.text == text).unwrap_or_else(|| panic!("{text} is written")).rect
}

#[trial]
fn q_and_the_button_go_through_the_five_views_and_the_menu_picks_one() {
    let (host, mut fixture, source) = shown();
    focus_canvas(&mut fixture);
    let mut seen = vec![field(&host, "beforeAfter")];
    for _ in 0..4 {
        fixture.key(Key::Q, Modifiers::NONE).idle(4);
        seen.push(field(&host, "beforeAfter"));
    }
    assert_eq!(seen, ["single", "leftRight", "leftRightSplit", "topBottom", "topBottomSplit"].map(Value::from));
    let button = fixture.by_label("Before and After Views").expect("the button under the preview");
    fixture.click(&button).idle(4);
    assert_eq!(field(&host, "beforeAfter"), "single");

    let menu = fixture.by_label("Choose a before and after view").expect("the menu beside it");
    fixture.click(&menu).idle(6);
    let row = fixture.by_label("Top and Bottom").expect("a row for each view");
    fixture.click(&row).idle(6);
    assert_eq!(field(&host, "beforeAfter"), "topBottom");

    assert!(set(&host, &mut fixture, &source, json!("diagonal")).is_err());
    assert_eq!(field(&host, "beforeAfter"), "topBottom", "a refused view changes nothing");
}

#[trial]
fn two_pictures_share_the_room_and_one_zoom() {
    let (host, mut fixture, source) = shown();
    for view in ["leftRight", "topBottom"] {
        set(&host, &mut fixture, &source, json!(view)).expect("a view");
        let panes = canvases(&fixture);
        let [before, after] = panes[..] else { panic!("{view}: two pictures, got {panes:?}") };
        assert!((before.size() - after.size()).length() < 1.0 && !before.intersects(after), "{view}: {before:?} {after:?}");
        assert!(before.contains_rect(named(&fixture, "Before")) && after.contains_rect(named(&fixture, "After")), "{view}");
        // The wheel over either picture zooms both, and the view then rests.
        for pane in [before, after] {
            let was = field(&host, "view");
            let notch = pointer::zoom_wheel(120.0);
            fixture.frame(vec![pointer::moved(pane.center())]).frame(vec![notch]).idle(20);
            let zoomed = field(&host, "view");
            assert_ne!(zoomed, was, "{view}: the wheel zooms");
            fixture.idle(6);
            assert_eq!(field(&host, "view"), zoomed, "{view}: and the two pictures agree on it");
        }
        fixture.key(Key::Num0, Modifiers::COMMAND).idle(6);
    }
}

#[trial]
fn a_split_picture_names_its_halves_and_a_slider_leaves_the_before_half_alone() {
    let (host, mut fixture, source) = shown();
    assert_eq!(source.before_reads(), 0);
    set(&host, &mut fixture, &source, json!("leftRightSplit")).expect("a view");
    let [canvas] = canvases(&fixture)[..] else { panic!("one picture") };
    let (before, after) = (named(&fixture, "Before"), named(&fixture, "After"));
    assert!(before.right() <= canvas.center().x && canvas.center().x <= after.left(), "{before:?} {after:?} in {canvas:?}");
    let read = source.before_reads();
    assert!(read > 0, "the before half shows");
    nudge(&mut fixture, "Contrast");
    assert_eq!(source.before_reads(), read, "an edit does not redraw it");

    set(&host, &mut fixture, &source, json!("topBottomSplit")).expect("a view");
    let (before, after) = (named(&fixture, "Before"), named(&fixture, "After"));
    assert!(before.bottom() <= canvas.center().y && canvas.center().y <= after.top());
}

#[trial]
fn show_before_belongs_to_the_single_view() {
    let (host, mut fixture, source) = shown();
    focus_canvas(&mut fixture);
    fixture.key(Key::Backslash, Modifiers::NONE).idle(4);
    assert_eq!(field(&host, "before"), true);
    set(&host, &mut fixture, &source, json!("leftRight")).expect("a view");
    assert_eq!(field(&host, "before"), false, "beside the before picture the readouts follow the developed one");
    set(&host, &mut fixture, &source, json!("single")).expect("a view");
    assert_eq!(field(&host, "before"), true, "Show Before is still on in the single view");
}

#[trial]
fn the_wheel_over_the_after_picture_moves_both_in_the_same_frame() {
    let (host, mut fixture, source) = shown();
    set(&host, &mut fixture, &source, json!("leftRight")).expect("a view");
    let panes = canvases(&fixture);
    fixture.frame(vec![pointer::moved(panes[1].center())]);
    let was = painted(&fixture.frame_shapes(), &panes);
    let shapes = fixture.frame_shapes_with(vec![pointer::zoom_wheel(-240.0)]);
    let now = painted(&shapes, &panes);
    assert!(was[1].x > 0.0 && now[1].x < was[1].x - 1.0, "the wheel zooms the picture under it: {was:?} {now:?}");
    assert!((now[0] - now[1]).length() < 0.5, "and the before picture with it: {now:?}");

    // At rest no frame is painted twice, fitted or not.
    for view in ["leftRight", "topBottom"] {
        set(&host, &mut fixture, &source, json!(view)).expect("a view");
        for _ in 0..2 {
            fixture.idle(40);
            assert_eq!(fixture.passes(), 1, "{view}");
            fixture.key(Key::Num0, Modifiers::COMMAND);
        }
    }
}

#[trial]
fn a_drag_of_the_before_picture_that_is_cut_short_puts_the_picture_back() {
    for (name, cut) in [("the Zoom tool", None), ("another view", Some("single"))] {
        let (host, mut fixture, source) = shown();
        set(&host, &mut fixture, &source, json!("leftRight")).expect("a view");
        focus_canvas(&mut fixture);
        fixture.key(Key::Z, Modifiers::NONE).idle(2).key(Key::H, Modifiers::NONE).idle(2);
        for _ in 0..4 {
            fixture.key(Key::Equals, Modifiers::COMMAND).idle(2);
        }
        let start = center(&host, &fixture);
        let pane = canvases(&fixture)[0];
        fixture.drag_hold_at(pane.center(), Vec2::new(-40.0, -20.0)).idle(2);
        assert!((center(&host, &fixture) - start).hypot() > 1.0, "{name}: the drag moves both pictures");
        match cut {
            Some(view) => set(&host, &mut fixture, &source, json!(view)).expect("a view"),
            None => {
                fixture.key(Key::Z, Modifiers::NONE).idle(4);
            }
        }
        let end = center(&host, &fixture);
        assert!((end - start).hypot() < 1.0, "{name}: from {start:?} to {end:?}");
    }
}

#[trial]
fn the_before_half_lies_on_a_ground_of_its_own_without_a_transparency_grid() {
    let (host, mut fixture, source) = shown();
    set(&host, &mut fixture, &source, json!("leftRightSplit")).expect("a view");
    let [canvas] = canvases(&fixture)[..] else { panic!("one picture") };
    let half = Rect::from_min_max(canvas.min, egui::pos2(canvas.center().x, canvas.bottom()));
    let covered = |shape: &Shape| matches!(shape, Shape::Rect(rect) if rect.fill.is_opaque() && rect.rect.expand(1.0).contains_rect(half) && rect.rect.width() < half.width() + 2.0);
    assert!(fixture.frame_shapes().iter().any(covered), "the picture after the settings does not show through a transparent one before them");
}

/// The view beside the before picture, at a zoom a drag can move, and a drag of the before picture held.
fn dragging(host: &Host, fixture: &mut Fixture, source: &Source) -> (Point, Point) {
    set(host, fixture, source, json!("leftRight")).expect("a view");
    focus_canvas(fixture);
    for _ in 0..4 {
        fixture.key(Key::Equals, Modifiers::COMMAND).idle(2);
    }
    let start = center(host, fixture);
    let pane = canvases(fixture)[0];
    fixture.drag_hold_at(pane.center(), Vec2::new(-40.0, -20.0)).idle(2);
    let dragged = center(host, fixture);
    assert!((dragged - start).hypot() > 1.0, "the drag moves both pictures");
    (start, dragged)
}

fn set_all(host: &Host, fixture: &mut Fixture, source: &Source, fields: &[(&str, Value)]) -> Result<(), String> {
    let fields: Vec<(String, Value)> = fields.iter().map(|(name, value)| ((*name).to_owned(), value.clone())).collect();
    let set = host.borrow_mut().get_mut::<Hosted>().expect("open").workspace_mut().set_json_fields(fixture.ctx(), source, &fields);
    fixture.idle(6);
    set
}

#[trial]
fn a_zoom_click_on_either_picture_moves_both_together_all_the_way() {
    for pane in [0, 1] {
        let (host, mut fixture, source) = shown();
        set(&host, &mut fixture, &source, json!("leftRight")).expect("a view");
        focus_canvas(&mut fixture);
        // A picture smaller than its pane, so its size on screen is its zoom.
        for _ in 0..3 {
            fixture.key(Key::Minus, Modifiers::COMMAND).idle(2);
        }
        fixture.key(Key::Z, Modifiers::NONE).idle(2);
        let panes = canvases(&fixture);
        let at = panes[pane].center() + Vec2::new(30.0, 10.0);
        fixture.frame(vec![pointer::moved(at)]).frame(vec![pointer::press(at)]);
        let was = placed(&fixture.frame_shapes(), &panes);
        let mut sizes = vec![placed(&fixture.frame_shapes_with(vec![pointer::release(at)]), &panes)];
        for _ in 0..40 {
            sizes.push(placed(&fixture.frame_shapes(), &panes));
        }
        let end = sizes.last().expect("frames").clone();
        assert!(end[1].width() > was[1].width() + 1.0, "pane {pane}: the click zooms: {was:?} {end:?}");
        let between = sizes.iter().filter(|now| now[1].width() > was[1].width() + 0.5 && now[1].width() < end[1].width() - 0.5).count();
        assert!(between > 1, "pane {pane}: the zoom eases: {sizes:?}");
        for now in &sizes {
            let apart = (now[0].min - now[1].min).abs().max((now[0].max - now[1].max).abs()).max_elem();
            assert!(apart < 1.5, "pane {pane}: both pictures lie alike in every frame, but {apart} points: {now:?}");
        }
    }
}

#[trial]
fn a_drag_of_the_before_picture_ended_behind_the_grid_does_not_come_back_later() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let mut fixture = fixture(&host, &Rc::new(Cell::new(false)));
    let source = Source::new();
    host.borrow_mut().open(HostedWorkspace::new(RawDevelopWorkspace::new(open(RawTarget::OpenRaw)), source.clone()));
    fixture.idle(10);
    let (start, _) = dragging(&host, &mut fixture, &source);
    set_all(&host, &mut fixture, &source, &[("beforeAfter", json!("single")), ("browse", json!({"grid": true}))]).expect("the fields");
    set_all(&host, &mut fixture, &source, &[("browse", json!({"grid": false}))]).expect("the field");
    assert!((center(&host, &fixture) - start).hypot() < 1.0, "the preview is where the drag found it");
    set_all(&host, &mut fixture, &source, &[("view", json!(400.0))]).expect("the field");
    set(&host, &mut fixture, &source, json!("leftRight")).expect("a view");
    assert_eq!(field(&host, "view"), 400.0, "a later zoom stays");
}

#[trial]
fn a_refused_batch_leaves_a_drag_of_the_before_picture_alone() {
    let (host, mut fixture, source) = shown();
    let (start, dragged) = dragging(&host, &mut fixture, &source);
    let refused = set_all(&host, &mut fixture, &source, &[("beforeAfter", json!("single")), ("exposure", json!("much"))]);
    assert!(refused.is_err());
    assert_eq!(field(&host, "beforeAfter"), "leftRight");
    assert!((center(&host, &fixture) - dragged).hypot() < 1.0, "the view stays where the drag has it");
    let at = canvases(&fixture)[0].center();
    fixture.frame(vec![pointer::moved(at + Vec2::new(-80.0, -40.0))]).idle(2);
    assert!((center(&host, &fixture) - start).hypot() > (dragged - start).hypot() + 1.0, "and the drag goes on");

    set_all(&host, &mut fixture, &source, &[("beforeAfter", json!("single")), ("exposure", json!(1.0))]).expect("the fields");
    assert_eq!(field(&host, "beforeAfter"), "single");
    assert!((center(&host, &fixture) - start).hypot() < 1.0, "a batch that succeeds ends the drag");
}

#[trial]
fn a_drag_of_either_picture_that_the_grid_key_hides_does_not_come_back_later() {
    for two in [true, false] {
        let host = Rc::new(RefCell::new(DialogHost::new()));
        let mut fixture = fixture(&host, &Rc::new(Cell::new(false)));
        let source = Source::new();
        host.borrow_mut().open(HostedWorkspace::new(RawDevelopWorkspace::new(open(RawTarget::OpenRaw)), source.clone()));
        fixture.idle(10);
        let start = if two {
            dragging(&host, &mut fixture, &source).0
        } else {
            focus_canvas(&mut fixture);
            for _ in 0..4 {
                fixture.key(Key::Equals, Modifiers::COMMAND).idle(2);
            }
            let start = center(&host, &fixture);
            let preview = canvases(&fixture)[0];
            fixture.drag_hold_at(preview.center(), Vec2::new(-40.0, -20.0)).idle(2);
            start
        };
        let at = canvases(&fixture)[0].center();
        fixture.key(Key::G, Modifiers::NONE).idle(4);
        assert_eq!(field(&host, "browse")["grid"], true);
        fixture.frame(vec![pointer::release(at)]).idle(4);
        set_all(&host, &mut fixture, &source, &[("browse", json!({"grid": false}))]).expect("the field");
        assert!((center(&host, &fixture) - start).hypot() < 1.0, "two {two}: the preview is where the drag found it");
        set_all(&host, &mut fixture, &source, &[("view", json!(400.0))]).expect("the field");
        fixture.key(Key::Z, Modifiers::NONE).idle(4);
        assert_eq!(field(&host, "view"), 400.0, "two {two}: a later zoom stays");
    }
}

#[trial]
fn a_window_too_narrow_for_two_pictures_shows_the_one_after_the_settings() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let mut fixture = fixture(&host, &Rc::new(Cell::new(false)));
    let source = Source::new();
    host.borrow_mut().open(HostedWorkspace::new(RawDevelopWorkspace::new(open(RawTarget::OpenRaw)), source.clone()));
    fixture.idle(4);
    for view in ["leftRight", "topBottom", "leftRightSplit", "topBottomSplit"] {
        set(&host, &mut fixture, &source, json!(view)).expect("a view");
        let mut counts = Vec::new();
        // Down to the narrowest the window goes, and wide again.
        for width in [1400.0, 900.0, 880.0, 860.0, 760.0, 700.0, 640.0, 1400.0] {
            fixture.room(Vec2::new(width, 480.0)).idle(4);
            for pane in canvases(&fixture) {
                fixture.frame(vec![pointer::moved(pane.center())]).frame(vec![pointer::zoom_wheel(120.0)]).idle(4);
            }
            counts.push(canvases(&fixture).len());
            assert!(field(&host, "view").as_f64().is_some_and(|zoom| zoom > 0.0) || field(&host, "view") == "fit", "{view} at {width}");
        }
        assert!(counts.iter().all(|count| *count > 0), "{view}: a picture shows at every width: {counts:?}");
        if view == "leftRight" {
            assert_eq!((counts[0], counts[1], counts[7]), (2, 1, 2), "two where there is room: {counts:?}");
        }
    }
}

#[trial]
fn the_picture_shown_alone_where_two_have_no_room_is_the_one_after_the_settings() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let mut fixture = fixture(&host, &Rc::new(Cell::new(false)));
    fixture.room(Vec2::new(900.0, 480.0));
    let source = Source::new();
    let mut workspace = RawDevelopWorkspace::new(open(RawTarget::OpenRaw));
    workspace.set_json_field(fixture.ctx(), &*source, "beforeAfter", json!("leftRight")).expect("a view");
    host.borrow_mut().open(HostedWorkspace::new(workspace, source.clone()));
    fixture.idle(10);
    let panes = canvases(&fixture);
    assert_eq!(panes.len(), 1, "no room for two");
    assert!(painted(&fixture.frame_shapes(), &panes)[0].min_elem() > 0.0, "a picture is painted");
    assert!(source.after_reads() > 0, "the one after the settings");
    assert_eq!(source.before_reads(), 0, "and nothing of the one before them");
}

/// A preview zoomed in far enough to move, and a drag of its first picture held.
fn hold_a_drag(host: &Host, fixture: &mut Fixture) -> Point {
    focus_canvas(fixture);
    for _ in 0..4 {
        fixture.key(Key::Equals, Modifiers::COMMAND).idle(2);
    }
    let start = center(host, fixture);
    let pane = canvases(fixture)[0];
    fixture.drag_hold_at(pane.center(), Vec2::new(-40.0, -20.0)).idle(2);
    assert!((center(host, fixture) - start).hypot() > 1.0, "the drag moves the picture");
    start
}

#[trial]
fn a_drag_that_the_next_view_ends_puts_the_picture_back_at_once_and_not_later() {
    let (host, mut fixture, source) = shown();
    let start = hold_a_drag(&host, &mut fixture);
    let at = canvases(&fixture)[0].center();
    fixture.key(Key::Q, Modifiers::NONE).idle(4);
    assert_eq!(field(&host, "beforeAfter"), "leftRight");
    assert!((center(&host, &fixture) - start).hypot() < 1.0, "the picture is where the drag found it");
    fixture.frame(vec![pointer::release(at)]).idle(4);
    set_all(&host, &mut fixture, &source, &[("view", json!(400.0))]).expect("the field");
    set(&host, &mut fixture, &source, json!("single")).expect("a view");
    assert_eq!(field(&host, "view"), 400.0, "the zoom made beside the before picture stays");
}

#[trial]
fn a_drag_that_a_resize_takes_a_picture_from_does_not_come_back_later() {
    let (wide, narrow) = (Vec2::new(1400.0, 480.0), Vec2::new(900.0, 480.0));
    for (from, to) in [(wide, narrow), (narrow, wide)] {
        let host = Rc::new(RefCell::new(DialogHost::new()));
        let mut fixture = fixture(&host, &Rc::new(Cell::new(false)));
        let source = Source::new();
        host.borrow_mut().open(HostedWorkspace::new(RawDevelopWorkspace::new(open(RawTarget::OpenRaw)), source.clone()));
        fixture.room(from).idle(10);
        set(&host, &mut fixture, &source, json!("leftRight")).expect("a view");
        let count = canvases(&fixture).len();
        let start = hold_a_drag(&host, &mut fixture);
        let at = canvases(&fixture)[0].center();
        fixture.room(to).idle(4);
        assert_ne!(canvases(&fixture).len(), count, "from {from:?} to {to:?}: the resize shows one picture more or less");
        assert!((center(&host, &fixture) - start).hypot() < 1.0, "from {from:?} to {to:?}: the picture is where the drag found it");
        fixture.frame(vec![pointer::release(at)]).idle(4);
        set_all(&host, &mut fixture, &source, &[("view", json!(400.0))]).expect("the field");
        fixture.key(Key::Z, Modifiers::NONE).idle(4);
        assert_eq!(field(&host, "view"), 400.0, "from {from:?} to {to:?}: a later zoom stays when another tool is picked");
        fixture.room(from).idle(4);
        assert_eq!(field(&host, "view"), 400.0, "from {from:?} to {to:?}: and when the pictures are back");
    }
}

#[trial]
fn a_zoom_asked_for_with_another_view_stands_when_a_scrub_had_reached_it() {
    let (host, mut fixture, source) = shown();
    set(&host, &mut fixture, &source, json!("leftRight")).expect("a view");
    focus_canvas(&mut fixture);
    fixture.key(Key::Z, Modifiers::NONE).idle(2);
    let was = field(&host, "view");
    let pane = canvases(&fixture)[0];
    let from = pane.center();
    fixture.drag_hold_at(from, Vec2::new(200.0, 0.0)).idle(2);
    // On to the highest zoom, which the next one asked for is too.
    for step in 1..40 {
        fixture.frame(vec![pointer::moved(from + Vec2::new(200.0 + 100.0 * step as f32, 0.0))]);
    }
    fixture.idle(2);
    let reached = field(&host, "view");
    assert_ne!(reached, was, "the scrub zooms");
    set_all(&host, &mut fixture, &source, &[("beforeAfter", json!("single")), ("view", reached.clone())]).expect("the fields");
    assert_eq!(field(&host, "view"), reached);
}
