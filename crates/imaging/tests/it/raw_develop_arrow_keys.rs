//! RAW Develop's arrow keys: Right and Left show the next and previous photo, within the filter's photos and through the
//! selected ones, and leave the keys to a field or slider that has the focus (storytold/photocraft#28723).

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use craft_behavior::PixelSize;
use craft_host::target::Os;
use craft_imaging::raw::{Demosaic, RawDevelopSettings};
use craft_imaging::ui::raw_develop::{RawDevelopEvent, RawDevelopOpen, RawDevelopWorkspace, RawFilmItem, RawTarget};
use craft_ui::dialog::{DialogHost, FullWindowWorkspace as _, HostedWorkspace, StackDialog as _, dialog_id};
use craft_ui::runtime::access::Role;
use craft_ui::testing::{Fixture, trial, windows::set_os};
use egui::{Event, Key, Modifiers, Vec2};
use serde_json::{Value, json};

use super::raw_develop::{Hosted, Source, fixture, focus_canvas};

const NAMES: [&str; 5] = ["a.CR3", "b.CR3", "c.CR3", "d.CR3", "e.CR3"];

/// Five raws being opened, the first shown, and the app's side: each raw asked for is shown.
struct Harness {
    host: Rc<RefCell<DialogHost>>,
    fixture: Fixture,
}

impl Harness {
    fn new() -> Self {
        let host = Rc::new(RefCell::new(DialogHost::new()));
        let fixture = fixture(&host, &Rc::new(Cell::new(false)));
        let mut items: Vec<RawFilmItem> = NAMES.into_iter().map(RawFilmItem::new).collect();
        items[1].rating = 3;
        items[3].rating = 3;
        let open = RawDevelopOpen::new(NAMES[0], PixelSize::new(400, 200), RawTarget::OpenRaw, RawDevelopSettings::default())
            .demosaic(Demosaic::Ahd)
            .filmstrip(items, 0);
        host.borrow_mut().open(HostedWorkspace::new(RawDevelopWorkspace::new(open), Source::new()));
        let mut harness = Harness { host, fixture };
        harness.fixture.idle(10);
        harness
    }

    /// Presses `key` and answers the raws it asks for, as the app does.
    fn press(&mut self, key: Key) -> &mut Self {
        self.fixture.key(key, Modifiers::NONE).idle(2);
        self.answer()
    }

    fn answer(&mut self) -> &mut Self {
        let events = self.host.borrow_mut().get_mut::<Hosted>().map(Hosted::take_events).unwrap_or_default();
        for event in events {
            if let RawDevelopEvent::Show(index) = event
                && let Some(hosted) = self.host.borrow_mut().get_mut::<Hosted>()
            {
                let settings = hosted.workspace().item_settings(index).cloned().unwrap_or_default();
                hosted.workspace_mut().show_item(index, settings.clone(), settings, Some(Demosaic::Ahd));
            }
        }
        self.fixture.idle(3);
        self
    }

    fn set(&mut self, field: &str, value: Value) -> &mut Self {
        let ctx = self.fixture.ctx().clone();
        assert_eq!(self.host.borrow_mut().set_json_field(&ctx, dialog_id(RawDevelopWorkspace::KEY), field, value), Ok(()), "{field}");
        self.fixture.idle(3);
        self.answer()
    }

    fn fields(&self) -> Value {
        self.host.borrow().get::<Hosted>().and_then(|dialog| dialog.json_fields()).unwrap_or(Value::Null)
    }

    /// The raw shown and the raws selected.
    fn at(&self) -> (Value, Value) {
        let strip = &self.fields()["filmstrip"];
        (strip["current"].clone(), strip["selected"].clone())
    }

    /// Focuses the filmstrip or grid tile of raw `index` by a click.
    fn click_tile(&mut self, index: usize) -> &mut Self {
        let tree = self.fixture.tree();
        let mut tiles = [Role::LIST_BOX_OPTION, Role::LIST_ITEM].into_iter().flat_map(|role| self.fixture.by_role(role));
        // With the grid on, its tile comes after the filmstrip's one of the same photo.
        let tile = tiles.rfind(|target| tree.name_of(target.node).is_some_and(|name| name.contains(NAMES[index]))).expect("a tile");
        self.fixture.click(&tile).idle(3);
        self.answer()
    }

    /// Moves the focus alone to the last tile with the keys of `os`.
    fn focus_last(&mut self, os: Os) -> &mut Self {
        set_os(self.fixture.ctx(), os);
        let key = if os == Os::Mac { Key::ArrowDown } else { Key::End };
        self.fixture.key(key, Modifiers::COMMAND).idle(2);
        self
    }

    fn focused(&self) -> String {
        let tree = self.fixture.tree();
        tree.name_of(tree.focused_key()).unwrap_or_default().to_owned()
    }
}

#[trial]
fn right_and_left_show_the_next_and_previous_photo_the_filter_shows() {
    let mut harness = Harness::new();
    focus_canvas(&mut harness.fixture);
    assert_eq!(harness.press(Key::ArrowRight).at(), (json!(1), json!([1])));
    assert_eq!(harness.press(Key::ArrowLeft).press(Key::ArrowLeft).at().0, json!(0), "Left stops at the first photo");

    harness.set("browse", json!({"filter": {"stars": 3}}));
    assert_eq!(harness.press(Key::ArrowRight).at().0, json!(1), "from a photo the filter hides, the first one it shows");
    assert_eq!(harness.press(Key::ArrowRight).at().0, json!(3), "a photo the filter hides is passed over");
    assert_eq!(harness.press(Key::ArrowRight).at().0, json!(3), "Right stops at the last photo shown");
}

#[trial]
fn with_several_selected_the_keys_go_through_those_and_keep_them_selected() {
    let mut harness = Harness::new();
    focus_canvas(&mut harness.fixture);
    harness.set("select", json!([2, 4]));
    assert_eq!(harness.press(Key::ArrowRight).at(), (json!(2), json!([0, 2, 4])));
    assert_eq!(harness.press(Key::ArrowRight).press(Key::ArrowRight).at(), (json!(4), json!([0, 2, 4])));
    assert_eq!(harness.press(Key::ArrowLeft).at(), (json!(2), json!([0, 2, 4])));
    assert_eq!(harness.click_tile(3).at(), (json!(3), json!([3])), "a click still selects one photo alone");
}

#[trial]
fn a_key_in_the_filmstrip_and_the_grid_shows_the_photo_it_moves_to() {
    for grid in [false, true] {
        let mut harness = Harness::new();
        harness.set("browse", json!({"grid": grid}));
        harness.click_tile(1);
        let (next, previous) = if grid { (Key::ArrowRight, Key::ArrowLeft) } else { (Key::ArrowDown, Key::ArrowUp) };
        assert_eq!(harness.press(next).press(next).at(), (json!(3), json!([3])), "grid {grid}: without Enter");
        assert!(harness.focused().contains(NAMES[3]), "grid {grid}: the focus is on the photo shown: {}", harness.focused());
        assert_eq!(harness.press(Key::End).at().0, json!(4), "grid {grid}");
        assert_eq!(harness.press(Key::Home).at().0, json!(0), "grid {grid}");

        harness.set("select", json!([2, 4]));
        assert_eq!(harness.press(next).press(next).at(), (json!(4), json!([0, 2, 4])), "grid {grid}: through the selected ones");
        assert_eq!(harness.press(previous).at(), (json!(2), json!([0, 2, 4])), "grid {grid}");
    }
}

/// The keys that move the focus alone to the last tile: Ctrl+End, on macOS Cmd+Down. The next arrow goes on from the tile it
/// is on, not from the photo shown.
#[trial]
fn an_arrow_after_a_move_of_the_focus_alone_goes_on_from_the_focus() {
    for os in [Os::Windows, Os::Mac] {
        for grid in [false, true] {
            for (beside, to) in [(json!([4]), 0), (json!([2, 4]), 2)] {
                let mut harness = Harness::new();
                harness.set("browse", json!({"grid": grid}));
                harness.click_tile(1).click_tile(0).set("select", beside.clone()).focus_last(os);
                assert_eq!(harness.answer().at().0, json!(0), "{os:?}, grid {grid}: the photo shown stays");
                assert!(harness.focused().contains(NAMES[4]), "{os:?}, grid {grid}: the focus is on the last: {}", harness.focused());
                let previous = if grid { Key::ArrowLeft } else { Key::ArrowUp };
                let shown = harness.press(previous).at().0;
                assert_eq!(shown, json!(to), "{os:?}, grid {grid}: the selected photo before the last, of {beside} and the first");
            }
        }
    }
}

/// The filter hides the photo the focus is on: the focus goes to the photo shown, and the next arrow goes on from there.
#[trial]
fn an_arrow_after_the_filter_hid_the_focused_photo_goes_on_from_the_photo_shown() {
    for grid in [false, true] {
        let mut harness = Harness::new();
        harness.set("browse", json!({"grid": grid}));
        harness.set("rating", json!(3)).set("show", json!(2)).set("rating", json!(3));
        harness.click_tile(2).set("select", json!([0])).focus_last(Os::Windows);
        assert!(harness.answer().focused().contains(NAMES[4]), "grid {grid}: the focus is on the last: {}", harness.focused());
        harness.set("browse", json!({"filter": {"stars": 3}}));
        assert!(harness.focused().contains(NAMES[2]), "grid {grid}: the focus is on the photo shown: {}", harness.focused());
        let previous = if grid { Key::ArrowLeft } else { Key::ArrowUp };
        assert_eq!(harness.press(previous).at().0, json!(0), "grid {grid}: the selected photo before it");
    }
}

/// Keys that come in one frame go where the same keys go one by one, the selected photos included.
#[trial]
fn keys_in_one_frame_go_where_they_go_one_by_one() {
    for grid in [false, true] {
        let (next, previous) = if grid { (Key::ArrowRight, Key::ArrowLeft) } else { (Key::ArrowDown, Key::ArrowUp) };
        let runs: [&[Key]; 6] =
            [&[next, next], &[next, previous], &[previous, next, next], &[next, next, previous], &[Key::End, previous], &[next, Key::Home]];
        let mut harness = Harness::new();
        harness.set("browse", json!({"grid": grid}));
        for beside in [json!([]), json!([0, 4])] {
            for keys in runs {
                let mut ends = Vec::new();
                for at_once in [false, true] {
                    harness.click_tile(2).set("select", beside.clone());
                    if at_once {
                        let event =
                            |key: &Key, pressed| Event::Key { key: *key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE };
                        harness.fixture.frame(keys.iter().flat_map(|key| [event(key, true), event(key, false)]).collect()).idle(2);
                        harness.answer();
                    } else {
                        for key in keys {
                            harness.press(*key);
                        }
                    }
                    ends.push(harness.at());
                }
                assert_eq!(ends[1], ends[0], "grid {grid}, {beside} selected beside the third: {keys:?}");
            }
        }
    }
}

#[trial]
fn a_slider_with_the_focus_keeps_the_arrow_keys() {
    let mut harness = Harness::new();
    let tree = harness.fixture.tree();
    let slider = harness.fixture.by_role(Role::SLIDER).into_iter().find(|t| tree.name_of(t.node) == Some("Exposure")).expect("a slider");
    harness.fixture.click_at(slider.center() + Vec2::new(40.0, 0.0)).idle(4);
    let before = harness.fields()["exposure"].clone();
    harness.press(Key::ArrowRight);
    assert_eq!(harness.at().0, json!(0));
    assert_ne!(harness.fields()["exposure"], before, "Right moves the slider");
}

#[trial]
fn automation_shows_the_next_and_previous_photo() {
    let mut harness = Harness::new();
    assert_eq!(harness.set("showNext", json!(true)).at().0, json!(1));
    assert_eq!(harness.set("showPrevious", json!(true)).at().0, json!(0));
}

#[trial]
fn a_refused_request_forgets_the_step_it_asked_for() {
    let mut harness = Harness::new();
    harness.set("select", json!([2, 4]));
    let ctx = harness.fixture.ctx().clone();
    let refused = [("showNext".to_owned(), json!(true)), ("exposure".to_owned(), json!("no number"))];
    assert!(harness.host.borrow_mut().set_json_fields(&ctx, dialog_id(RawDevelopWorkspace::KEY), &refused).is_err());
    assert_eq!(harness.answer().at(), (json!(0), json!([0, 2, 4])));
    assert_eq!(harness.set("show", json!(2)).at(), (json!(2), json!([2])), "shown by its place, a photo is selected alone");
}

#[trial]
fn a_step_asked_for_before_the_first_pass_follows_the_saved_order() {
    let mut harness = Harness::new();
    harness.set("browse", json!({"reverse": true}));
    let items: Vec<RawFilmItem> = NAMES.into_iter().map(RawFilmItem::new).collect();
    let open = RawDevelopOpen::new(NAMES[2], PixelSize::new(400, 200), RawTarget::OpenRaw, RawDevelopSettings::default()).filmstrip(items, 2);
    *harness.host.borrow_mut() = DialogHost::new();
    harness.host.borrow_mut().open(HostedWorkspace::new(RawDevelopWorkspace::new(open), Source::new()));
    assert_eq!(harness.set("showNext", json!(true)).at().0, json!(1), "the next photo in the reversed order");
}

#[trial]
fn a_step_to_a_photo_that_could_not_be_shown_is_forgotten() {
    let mut harness = Harness::new();
    harness.set("select", json!([2, 4]));
    harness.fixture.idle(2);
    let ctx = harness.fixture.ctx().clone();
    assert_eq!(harness.host.borrow_mut().set_json_field(&ctx, dialog_id(RawDevelopWorkspace::KEY), "showNext", json!(true)), Ok(()));
    harness.fixture.idle(2);
    // The app could not show it, and answers nothing.
    harness.host.borrow_mut().get_mut::<Hosted>().map(Hosted::take_events);
    assert_eq!(harness.set("show", json!(2)).at(), (json!(2), json!([2])), "shown by its place, a photo is selected alone");
}
