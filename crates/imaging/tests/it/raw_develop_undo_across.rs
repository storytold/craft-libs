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

impl App {
    /// Presses the Contrast slider and drags it a little way down.
    fn hold(&mut self) -> &mut Self {
        let at = slider(&self.fixture, "Contrast").rect.center();
        self.fixture.frame(vec![pointer::moved(at + Vec2::new(20.0, 0.0))]).frame(vec![pointer::press(at + Vec2::new(20.0, 0.0))]);
        self.fixture.frame(vec![pointer::moved(at)]).frame(vec![pointer::moved(at - Vec2::new(20.0, 0.0))]).idle(2);
        self.take();
        self
    }

    /// Drags on to its low end.
    fn end(&mut self) -> egui::Pos2 {
        let contrast = slider(&self.fixture, "Contrast").rect;
        let left = pos2(contrast.left() - 50.0, contrast.center().y);
        self.fixture.frame(vec![pointer::moved(left)]).idle(2);
        self.take();
        left
    }

    fn release(&mut self, at: egui::Pos2) {
        self.fixture.frame(vec![pointer::release(at)]).idle(4);
        self.take();
    }

    fn temperatures(&self) -> [f32; 3] {
        self.kept.each_ref().map(|kept| kept.temperature)
    }
}

/// A settings command that leaves the dragged value alone ends no drag. What the drag changes after it still reaches the
/// photos selected beside its own, and every state can be undone, whether the drag ends by its release or by another photo.
#[trial]
fn a_drag_goes_on_after_a_settings_command_to_the_photos_beside_it_and_undo_takes_back_each_part() {
    for (way, moves_on) in [("showNext", true), ("show", true), ("app", true), ("release", true), ("showNext", false), ("release", false)] {
        let case = format!("{way}, moved on: {moves_on}");
        let mut app = App::new();
        app.set("temperature", json!(30)).set("contrast", json!(20)).set("select", json!([1])).hold();
        let held = app.now().1[0];
        assert!((-100.0..20.0).contains(&held), "{case}: the drag has moved the slider: {held}");
        app.set("syncSettings", json!(["whiteBalance"]));
        assert_eq!((app.now().1, app.temperatures()), ([held, 0.0, 0.0], [30.0, 30.0, 0.0]), "{case}: the sync leaves the drag alone");
        let at = if moves_on { app.end() } else { slider(&app.fixture, "Contrast").rect.center() - Vec2::new(20.0, 0.0) };
        let dragged = if moves_on { -100.0 } else { held };
        assert_eq!(app.now().1, [dragged, 0.0, 0.0], "{case}: the drag goes on");
        match way {
            "showNext" => {
                app.set("showNext", json!(true));
            }
            "show" => {
                app.set("show", json!(2));
            }
            "app" => app.show(2, None),
            _ => {}
        }
        app.release(at);
        assert_eq!((app.now().1, app.temperatures()), ([dragged, dragged, 0.0], [30.0, 30.0, 0.0]), "{case}");
        assert_eq!(app.set("undo", json!(true)).now(), (json!(0), [dragged, 0.0, 0.0]), "{case}: the change of the other photo");
        assert_eq!(app.set("undo", json!(true)).now().1, [held, 0.0, 0.0], "{case}: the sync");
        assert_eq!(app.temperatures(), [30.0, 0.0, 0.0], "{case}");
        assert_eq!(app.set("undo", json!(true)).now().1, [20.0, 0.0, 0.0], "{case}: the drag until the sync");
        assert_eq!(app.set("undo", json!(true)).now().1, [0.0; 3], "{case}: the edit before it");
        for _ in 0..4 {
            app.set("redo", json!(true));
        }
        assert_eq!((app.now().1, app.temperatures()), ([dragged, dragged, 0.0], [30.0, 30.0, 0.0]), "{case}: and forward again");
    }
}

/// Undo during a drag takes back what it takes back: another photo shown after it brings nothing of the drag to the photos
/// selected beside its own.
#[trial]
fn an_undo_during_a_drag_leaves_nothing_of_it_for_another_photo_to_settle() {
    let mut app = App::new();
    app.set("contrast", json!(20)).set("select", json!([1])).hold();
    let undone = app.set("undo", json!(true)).now();
    app.set("show", json!(2));
    assert_eq!(app.now().1, undone.1);
    app.release(egui::Pos2::ZERO);
    assert_eq!(app.now(), (json!(2), undone.1));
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

/// The selection can change before the pointer goes up. Neither a late pick nor Select All
/// gives a photo a drag it was not part of; the photos selected at the press keep their edit.
#[trial]
fn a_drag_keeps_the_photos_it_started_on() {
    for (select_all, navigate) in [(false, false), (false, true), (true, false), (true, true)] {
        let mut app = App::new();
        app.set("contrast", json!(20)).set("select", json!([1])).hold();
        let at = app.end();
        if select_all {
            app.fixture.key(egui::Key::A, egui::Modifiers::COMMAND).idle(2);
            app.take();
        } else {
            app.set("select", json!([2]));
        }
        let picked = app.host.borrow().get::<Hosted>().expect("open").workspace().selected();
        assert_eq!(picked, if select_all { vec![0, 1, 2] } else { vec![0, 2] });
        if navigate {
            app.set("show", json!(2));
        }
        app.release(at);
        assert_eq!(app.now().1, [-100.0, -100.0, 0.0], "select all: {select_all}, navigate: {navigate}");
        assert_eq!(app.set("undo", json!(true)).now(), (json!(0), [20.0, 0.0, 0.0]));
        assert_eq!(app.set("redo", json!(true)).now().1, [-100.0, -100.0, 0.0]);
    }
}

/// The release must not reapply an undone drag, or skip the value that was on screen at the press.
#[trial]
fn undo_during_a_drag_keeps_the_preceding_step() {
    let mut app = App::new();
    app.set("contrast", json!(10)).set("contrast", json!(20)).set("select", json!([1])).hold();
    let at = app.end();
    assert_eq!(app.now().1, [-100.0, 0.0, 0.0]);
    app.set("undo", json!(true));
    app.release(at);
    assert_eq!(app.now().1, [20.0, 0.0, 0.0]);
    assert_eq!(app.set("redo", json!(true)).now().1, [-100.0, -100.0, 0.0]);
    assert_eq!(app.set("undo", json!(true)).set("undo", json!(true)).now().1, [10.0, 0.0, 0.0]);
}

/// Synchronize writes the dragged field to the other raw. Returning the slider to its
/// starting value is still a change for that raw, whether a release or a switch ends it.
#[trial]
fn a_drag_returning_to_the_start_after_sync_restores_both_photos() {
    for navigate in [false, true] {
        let mut app = App::new();
        app.set("contrast", json!(100)).set("select", json!([1, 2])).hold();
        let held = app.now().1[0];
        assert_ne!(held, 100.0);
        app.set("select", json!([1])).set("syncSettings", json!(["light"]));
        assert_eq!(app.now().1, [held, held, 0.0]);
        let contrast = slider(&app.fixture, "Contrast").rect;
        let at = pos2(contrast.right() + 50.0, contrast.center().y);
        app.fixture.frame(vec![pointer::moved(at)]).idle(2);
        app.take();
        assert_eq!(app.now().1, [100.0, held, 0.0]);
        if navigate {
            app.set("show", json!(2));
        }
        app.release(at);
        assert_eq!(app.now().1, [100.0, 100.0, 0.0]);
        assert_eq!(app.set("undo", json!(true)).now().1, [100.0, held, 0.0]);
        assert_eq!(app.set("undo", json!(true)).now().1, [held, 0.0, 0.0]);
        assert_eq!(app.set("undo", json!(true)).now().1, [100.0, 0.0, 0.0]);
        for _ in 0..3 {
            app.set("redo", json!(true));
        }
        assert_eq!(app.now().1, [100.0, 100.0, 0.0]);
    }
}

#[trial]
fn undo_of_a_step_before_the_shown_photo_joined_keeps_its_own_exposure() {
    let mut app = App::new();
    app.set("exposure", json!(1.0));
    let late = RawDevelopSettings { exposure: 0.75, ..Default::default() };
    {
        let mut host = app.host.borrow_mut();
        let workspace = host.get_mut::<Hosted>().expect("open workspace").workspace_mut();
        workspace.push_item(RawFilmItem::new("late.CR3").settings(late.clone()), craft_imaging::save_images::NameInput::new("late.CR3"));
        workspace.show_item(3, late.clone(), late, Some(Demosaic::Ahd));
    }
    // Inspect the settings before the host answers the request to show the first photo.
    let ctx = app.fixture.ctx().clone();
    let undo = [("undo".to_string(), json!(true))];
    assert_eq!(app.host.borrow_mut().set_json_fields(&ctx, dialog_id(RawDevelopWorkspace::KEY), &undo), Ok(()));
    let host = app.host.borrow();
    let workspace = host.get::<Hosted>().expect("open workspace").workspace();
    assert_eq!(workspace.session().exposure, 0.75);
    assert_eq!(workspace.item_settings(0).map(|item| item.exposure).unwrap_or_default(), 0.0);
}

#[trial]
fn edits_queued_after_navigation_still_belong_to_the_photo_on_screen() {
    for (field, value, destination) in [("showNext", json!(true), 1), ("show", json!(2), 2)] {
        let mut app = App::new();
        app.set_all(&[(field, value), ("contrast", json!(20))]);
        assert_eq!(app.now(), (json!(destination), [20.0, 0.0, 0.0]));
    }
}

#[trial]
fn an_edit_queued_after_cross_photo_undo_targets_the_still_shown_photo() {
    let mut app = App::new();
    app.set("contrast", json!(30)).set("show", json!(1));
    app.set_all(&[("undo", json!(true)), ("contrast", json!(15))]);
    assert_eq!(app.now(), (json!(0), [0.0, 15.0, 0.0]));
}

#[trial]
fn only_the_last_queued_photo_is_requested_after_reporting_the_edit() {
    let mut app = App::new();
    let ctx = app.fixture.ctx().clone();
    let fields = [("show".to_owned(), json!(2)), ("contrast".to_owned(), json!(12)), ("show".to_owned(), json!(1))];
    assert_eq!(app.host.borrow_mut().set_json_fields(&ctx, dialog_id(RawDevelopWorkspace::KEY), &fields), Ok(()));
    app.fixture.idle(2);
    let events = app.host.borrow_mut().get_mut::<Hosted>().expect("open").take_events();
    assert!(matches!(events.last(), Some(RawDevelopEvent::Show(1))));
    assert_eq!(events.iter().filter(|event| matches!(event, RawDevelopEvent::Show(_))).count(), 1);
}

#[trial]
fn a_later_explicit_pick_supersedes_a_step_within_a_selection() {
    let mut app = App::new();
    app.set("select", json!([1]));
    app.set_all(&[("showNext", json!(true)), ("show", json!(2)), ("contrast", json!(9))]);
    assert_eq!(app.now(), (json!(2), [9.0, 9.0, 0.0]));
    app.set("contrast", json!(17));
    assert_eq!(app.now(), (json!(2), [9.0, 9.0, 17.0]));
}
