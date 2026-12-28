//! photocraft#28709: RAW Develop's before and after views, side by side and split.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use craft_imaging::ui::raw_develop::{RawDevelopSource, RawDevelopWorkspace, RawTarget};
use craft_ui::dialog::{DialogHost, FullWindowWorkspace as _, HostedWorkspace};
use craft_ui::runtime::access::Role;
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Key, Modifiers, Rect};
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
