//! RAW Develop's undo across photos: one history for the filmstrip, which showing another photo leaves as it is
//! (storytold/photocraft#28690).

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use craft_behavior::{EditEvent, PixelSize};
use craft_imaging::raw::{Demosaic, RawDevelopSettings};
use craft_imaging::ui::raw_develop::{RawDevelopEvent, RawDevelopOpen, RawDevelopWorkspace, RawFilmItem, RawTarget};
use craft_ui::dialog::{DialogHost, FullWindowWorkspace as _, HostedWorkspace, StackDialog as _, dialog_id};
use craft_ui::runtime::access::Role;
use craft_ui::testing::focus::AccessActionKind;
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Vec2, pos2};
use serde_json::{Value, json};

use super::raw_develop::{Hosted, Source, fixture, slider};

/// Three raws being opened, the first shown, and the app's side: it keeps each raw's settings as the events report them,
/// in order, and shows each raw asked for with those.
struct App {
    host: Rc<RefCell<DialogHost>>,
    fixture: Fixture,
    current: usize,
    kept: [RawDevelopSettings; 3],
}

impl App {
    fn new() -> Self {
        let host = Rc::new(RefCell::new(DialogHost::new()));
        let mut fixture = fixture(&host, &Rc::new(Cell::new(false)));
        let items: Vec<RawFilmItem> = ["a.CR3", "b.CR3", "c.CR3"].into_iter().map(RawFilmItem::new).collect();
        let open = RawDevelopOpen::new("a.CR3", PixelSize::new(400, 200), RawTarget::OpenRaw, RawDevelopSettings::default())
            .demosaic(Demosaic::Ahd)
            .filmstrip(items, 0);
        host.borrow_mut().open(HostedWorkspace::new(RawDevelopWorkspace::new(open), Source::new()));
        fixture.idle(5);
        App { host, fixture, current: 0, kept: Default::default() }
    }

    fn set(&mut self, field: &str, value: Value) -> &mut Self {
        self.set_all(&[(field, value)])
    }

    /// Sets `fields` in one request.
    fn set_all(&mut self, fields: &[(&str, Value)]) -> &mut Self {
        let ctx = self.fixture.ctx().clone();
        let fields: Vec<(String, Value)> = fields.iter().map(|(field, value)| ((*field).to_owned(), value.clone())).collect();
        assert_eq!(self.host.borrow_mut().set_json_fields(&ctx, dialog_id(RawDevelopWorkspace::KEY), &fields), Ok(()), "{fields:?}");
        self.fixture.idle(2);
        self.take();
        self
    }

    /// Does what the workspace reported.
    fn take(&mut self) {
        let events = self.host.borrow_mut().get_mut::<Hosted>().map(Hosted::take_events).unwrap_or_default();
        for event in events {
            match event {
                RawDevelopEvent::Show(index) => self.show(index, None),
                RawDevelopEvent::Item { index, settings, .. } => self.kept[index] = *settings,
                RawDevelopEvent::Settings(edit) => match *edit {
                    EditEvent::Update { value: now, .. } | EditEvent::Set { after: now, .. } | EditEvent::Commit { after: now, .. } => {
                        self.kept[self.current] = now
                    }
                    _ => {}
                },
                _ => {}
            }
        }
    }

    /// Shows raw `index` with `settings`, else with the ones it has.
    fn show(&mut self, index: usize, settings: Option<RawDevelopSettings>) {
        if let Some(settings) = settings {
            self.kept[index] = settings;
        }
        self.current = index;
        if let Some(hosted) = self.host.borrow_mut().get_mut::<Hosted>() {
            let settings = self.kept[index].clone();
            hosted.workspace_mut().show_item(index, settings.clone(), settings, Some(Demosaic::Ahd));
        }
    }

    /// The raw shown and each raw's Contrast.
    fn now(&self) -> (Value, [f32; 3]) {
        let host = self.host.borrow();
        let hosted = host.get::<Hosted>().expect("the workspace is open");
        let shown = hosted.json_fields().map_or(Value::Null, |fields| fields["filmstrip"]["current"].clone());
        let contrasts = [0, 1, 2].map(|index| hosted.workspace().item_settings(index).map_or(0.0, |settings| settings.contrast));
        assert_eq!(contrasts, [0, 1, 2].map(|index| self.kept[index].contrast), "the app heard of every change");
        (shown, contrasts)
    }
}

#[trial]
fn undo_and_redo_go_through_the_edits_of_every_photo_and_show_the_photo() {
    let mut app = App::new();
    app.set("contrast", json!(20)).set("show", json!(1)).set("contrast", json!(5)).set("show", json!(2));
    assert_eq!(app.set("undo", json!(true)).now(), (json!(1), [20.0, 0.0, 0.0]), "the latest edit first, and its photo is shown");
    assert_eq!(app.set("undo", json!(true)).now(), (json!(0), [0.0; 3]));
    app.set("show", json!(2));
    assert_eq!(app.set("undo", json!(true)).now(), (json!(2), [0.0; 3]), "showing a photo is no step");
    assert_eq!(app.set("redo", json!(true)).now(), (json!(0), [20.0, 0.0, 0.0]));
    assert_eq!(app.set("redo", json!(true)).now(), (json!(1), [20.0, 5.0, 0.0]));
}

#[trial]
fn a_photo_only_looked_at_since_the_edit_is_not_the_one_undo_shows() {
    let mut app = App::new();
    app.set("show", json!(2)).set("contrast", json!(20)).set("show", json!(0)).set("show", json!(1));
    assert_eq!(app.set("undo", json!(true)).now(), (json!(2), [0.0; 3]));
}

#[trial]
fn an_edit_of_several_photos_stays_one_step() {
    let mut app = App::new();
    app.set("select", json!([1, 2])).set("contrast", json!(20)).set("show", json!(2));
    assert_eq!(app.now().1, [20.0; 3]);
    assert_eq!(app.set("undo", json!(true)).now(), (json!(0), [0.0; 3]), "the photo that showed when the edit was made");
    app.set("show", json!(1));
    assert_eq!(app.set("redo", json!(true)).now(), (json!(0), [20.0; 3]));
    app.set("show", json!(1));
    assert_eq!(app.set("undo", json!(true)).now(), (json!(0), [0.0; 3]), "also after a redo from another photo");
}

#[trial]
fn undoing_a_sync_stays_on_the_photo_it_was_made_from_and_keeps_the_selection() {
    let mut app = App::new();
    app.set("contrast", json!(20)).set("select", json!([2])).set("syncSettings", json!(["light"]));
    assert_eq!(app.now(), (json!(0), [20.0, 0.0, 20.0]));
    assert_eq!(app.set("undo", json!(true)).now(), (json!(0), [20.0, 0.0, 0.0]));
    assert_eq!(app.set("redo", json!(true)).now(), (json!(0), [20.0, 0.0, 20.0]));
    let selected = app.host.borrow().get::<Hosted>().map(|hosted| hosted.workspace().selected());
    assert_eq!(selected, Some(vec![0, 2]));
}

#[trial]
fn settings_the_app_replaced_start_the_history_over() {
    let mut app = App::new();
    app.set("select", json!([1])).set("contrast", json!(20));
    app.show(1, Some(RawDevelopSettings { contrast: 7.0, ..RawDevelopSettings::default() }));
    assert_eq!(app.set("undo", json!(true)).now().1, [20.0, 7.0, 0.0], "undo brings back nothing the app has replaced");
}

#[trial]
fn undos_in_one_request_restore_every_photo_and_end_on_the_last_ones() {
    let mut app = App::new();
    app.set("contrast", json!(10)).set("show", json!(1)).set("contrast", json!(5));
    app.set("show", json!(0)).set("select", json!([1])).set("contrast", json!(20)).set("show", json!(1));
    assert_eq!(app.now(), (json!(1), [20.0, 20.0, 0.0]));
    assert_eq!(app.set_all(&[("undo", json!(true)), ("undo", json!(true))]).now().1, [10.0, 0.0, 0.0]);
    assert_eq!(app.now().0, json!(1), "the photo of the second step");
    app.set("show", json!(0));
    assert_eq!(app.set_all(&[("redo", json!(true)), ("redo", json!(true))]).now(), (json!(0), [20.0, 20.0, 0.0]));
}

#[trial]
fn a_refused_request_leaves_the_photo_asked_for_before_it() {
    let mut app = App::new();
    app.set("contrast", json!(10));
    let ctx = app.fixture.ctx().clone();
    let id = dialog_id(RawDevelopWorkspace::KEY);
    assert_eq!(app.host.borrow_mut().set_json_field(&ctx, id, "show", json!(2)), Ok(()));
    let refused = [("undo".to_owned(), json!(true)), ("contrast".to_owned(), json!("no number"))];
    assert!(app.host.borrow_mut().set_json_fields(&ctx, id, &refused).is_err());
    app.fixture.idle(2);
    app.take();
    assert_eq!(app.now(), (json!(2), [10.0, 0.0, 0.0]));
}

#[trial]
fn a_drag_cut_short_by_another_photo_is_a_step_of_the_photo_it_began_on() {
    let mut app = App::new();
    app.set("show", json!(1)).set("contrast", json!(-100)).set("show", json!(0)).set("contrast", json!(20));
    let contrast = slider(&app.fixture, "Contrast").rect;
    let (from, left) = (contrast.center() + Vec2::new(20.0, 0.0), pos2(contrast.left() - 50.0, contrast.center().y));
    app.fixture.frame(vec![pointer::moved(from)]).frame(vec![pointer::press(from)]);
    app.fixture.frame(vec![pointer::moved(from + Vec2::new(-20.0, 0.0))]).frame(vec![pointer::moved(left)]).idle(2);
    app.take();
    assert_eq!(app.now(), (json!(0), [-100.0, -100.0, 0.0]), "the drag is at the slider's end");
    app.set("show", json!(1));
    app.fixture.frame(vec![pointer::release(left)]).idle(4);
    app.take();
    assert_eq!(app.now(), (json!(1), [-100.0, -100.0, 0.0]));
    assert_eq!(app.set("undo", json!(true)).now(), (json!(0), [20.0, -100.0, 0.0]), "the drag is undone on its own photo");
    assert_eq!(app.set("undo", json!(true)).now(), (json!(0), [0.0, -100.0, 0.0]));
    assert_eq!(app.set("undo", json!(true)).now(), (json!(1), [0.0; 3]));
}

#[trial]
fn a_drag_cut_short_by_another_photo_reaches_the_photos_selected_beside_its_own() {
    // The next selected photo, one shown by its place, and one the app shows unasked.
    for (field, shown) in [("showNext", 1), ("show", 1), ("show", 2), ("app", 2)] {
        let case = format!("{field} to {shown}");
        let mut app = App::new();
        app.set("contrast", json!(20)).set("select", json!([1]));
        let contrast = slider(&app.fixture, "Contrast").rect;
        let (from, left) = (contrast.center() + Vec2::new(20.0, 0.0), pos2(contrast.left() - 50.0, contrast.center().y));
        app.fixture.frame(vec![pointer::moved(from)]).frame(vec![pointer::press(from)]);
        app.fixture.frame(vec![pointer::moved(from + Vec2::new(-20.0, 0.0))]).frame(vec![pointer::moved(left)]).idle(2);
        app.take();
        assert_eq!(app.now(), (json!(0), [-100.0, 0.0, 0.0]), "{case}: the drag is at the slider's end");
        match field {
            "showNext" => app.set(field, json!(true)),
            "show" => app.set(field, json!(shown)),
            _ => {
                app.show(shown, None);
                &mut app
            }
        };
        app.fixture.frame(vec![pointer::release(left)]).idle(4);
        app.take();
        assert_eq!(app.now(), (json!(shown), [-100.0, -100.0, 0.0]), "{case}");
        assert_eq!(app.set("undo", json!(true)).now(), (json!(0), [20.0, 0.0, 0.0]), "{case}: one step for both photos");
        assert_eq!(app.set("undo", json!(true)).now(), (json!(0), [0.0; 3]), "{case}");
    }
}

/// An assistive technology's click on a tile while the pointer holds a slider.
#[trial]
fn a_photo_picked_during_a_drag_on_another_does_not_take_its_change() {
    let mut app = App::new();
    app.set("contrast", json!(20));
    let contrast = slider(&app.fixture, "Contrast").rect;
    let (from, left) = (contrast.center() + Vec2::new(20.0, 0.0), pos2(contrast.left() - 50.0, contrast.center().y));
    app.fixture.frame(vec![pointer::moved(from)]).frame(vec![pointer::press(from)]);
    app.fixture.frame(vec![pointer::moved(from + Vec2::new(-20.0, 0.0))]).frame(vec![pointer::moved(left)]).idle(2);
    app.take();
    let tree = app.fixture.tree();
    let mut tiles = [Role::LIST_BOX_OPTION, Role::LIST_ITEM].into_iter().flat_map(|role| app.fixture.by_role(role));
    let tile = tiles.find(|target| tree.name_of(target.node).is_some_and(|name| name.contains("c.CR3"))).expect("the third photo's tile");
    app.fixture.access(AccessActionKind::Click, &tile).idle(2);
    app.take();
    app.fixture.frame(vec![pointer::release(left)]).idle(4);
    app.take();
    assert_eq!(app.now(), (json!(2), [-100.0, 0.0, 0.0]));
    assert_eq!(app.set("undo", json!(true)).now(), (json!(0), [20.0, 0.0, 0.0]));
}

#[trial]
fn a_refused_request_for_another_photo_leaves_a_drag_under_way() {
    let mut app = App::new();
    app.set("contrast", json!(20)).set("select", json!([1]));
    let contrast = slider(&app.fixture, "Contrast").rect;
    let (from, left) = (contrast.center() + Vec2::new(20.0, 0.0), pos2(contrast.left() - 50.0, contrast.center().y));
    app.fixture.frame(vec![pointer::moved(from)]).frame(vec![pointer::press(from)]);
    app.fixture.frame(vec![pointer::moved(from + Vec2::new(-20.0, 0.0))]).idle(2);
    let refused = [("showNext".to_owned(), json!(true)), ("contrast".to_owned(), json!("no number"))];
    let ctx = app.fixture.ctx().clone();
    assert!(app.host.borrow_mut().set_json_fields(&ctx, dialog_id(RawDevelopWorkspace::KEY), &refused).is_err());
    app.fixture.frame(vec![pointer::moved(left)]).frame(vec![pointer::release(left)]).idle(4);
    app.take();
    assert_eq!(app.now(), (json!(0), [-100.0, -100.0, 0.0]), "the drag goes on to its release");
    assert_eq!(app.set("undo", json!(true)).now(), (json!(0), [20.0, 0.0, 0.0]));
}

#[trial]
fn undo_after_an_arrow_key_went_through_the_selected_photos_keeps_them_selected() {
    let mut app = App::new();
    app.set("select", json!([1, 2])).set("contrast", json!(20)).set("showNext", json!(true));
    let selected = |app: &App| app.host.borrow().get::<Hosted>().map(|hosted| hosted.workspace().selected());
    assert_eq!((app.now().0, selected(&app)), (json!(1), Some(vec![0, 1, 2])));
    assert_eq!(app.set("undo", json!(true)).now(), (json!(0), [0.0; 3]));
    assert_eq!(selected(&app), Some(vec![0, 1, 2]), "the next edit changes the same photos");
    app.set("show", json!(1));
    assert_eq!(app.set("redo", json!(true)).now(), (json!(0), [20.0; 3]));
    assert_eq!(selected(&app), Some(vec![0]), "a photo outside the selection is selected alone");
}
