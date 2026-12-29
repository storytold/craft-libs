//! RAW Develop's undo across photos: one history for the filmstrip, which showing another photo leaves as it is
//! (storytold/photocraft#28690).

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use craft_behavior::PixelSize;
use craft_imaging::raw::{Demosaic, RawDevelopSettings};
use craft_imaging::ui::raw_develop::{RawDevelopEvent, RawDevelopOpen, RawDevelopWorkspace, RawFilmItem, RawTarget};
use craft_ui::dialog::{DialogHost, FullWindowWorkspace as _, HostedWorkspace, StackDialog as _, dialog_id};
use craft_ui::testing::{Fixture, trial};
use serde_json::{Value, json};

use super::raw_develop::{Hosted, Source, fixture};

/// Three raws being opened, the first shown, and the app's side: each raw asked for is shown.
struct App {
    host: Rc<RefCell<DialogHost>>,
    fixture: Fixture,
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
        App { host, fixture }
    }

    fn set(&mut self, field: &str, value: Value) -> &mut Self {
        let ctx = self.fixture.ctx().clone();
        assert_eq!(self.host.borrow_mut().set_json_field(&ctx, dialog_id(RawDevelopWorkspace::KEY), field, value), Ok(()), "{field}");
        self.fixture.idle(2);
        let events = self.host.borrow_mut().get_mut::<Hosted>().map(Hosted::take_events).unwrap_or_default();
        for event in events {
            if let RawDevelopEvent::Show(index) = event {
                self.show(index, None);
            }
        }
        self
    }

    /// Shows raw `index` with `settings`, else with the ones the workspace holds for it.
    fn show(&mut self, index: usize, settings: Option<RawDevelopSettings>) {
        if let Some(hosted) = self.host.borrow_mut().get_mut::<Hosted>() {
            let settings = settings.or_else(|| hosted.workspace().item_settings(index).cloned()).unwrap_or_default();
            hosted.workspace_mut().show_item(index, settings.clone(), settings, Some(Demosaic::Ahd));
        }
    }

    /// The raw shown and each raw's Contrast.
    fn now(&self) -> (Value, [f32; 3]) {
        let host = self.host.borrow();
        let hosted = host.get::<Hosted>().expect("the workspace is open");
        let shown = hosted.json_fields().map_or(Value::Null, |fields| fields["filmstrip"]["current"].clone());
        (shown, [0, 1, 2].map(|index| hosted.workspace().item_settings(index).map_or(0.0, |settings| settings.contrast)))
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
