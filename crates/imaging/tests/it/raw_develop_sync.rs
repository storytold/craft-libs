//! RAW Develop's Synchronize, Copy Edit Settings and Paste Edit Settings: the groups each carries, the window that picks
//! them, the keys, and the same through the automation fields.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use craft_behavior::{Mixed, PixelSize};
use craft_imaging::raw::{Demosaic, RawDevelopSettings};
use craft_imaging::scopes::ClippingMask;
use craft_imaging::ui::raw_develop::{
    RawDevelopCommands, RawDevelopEvent, RawDevelopOpen, RawDevelopSource, RawDevelopWorkspace, RawFilmItem, RawPreviewRequest, RawTarget,
    SettingsGroup, group_fields,
};
use craft_imaging::ui::scopes::{ScopeFrame, ScopeReadout};
use craft_imaging::ui::wide_angle::PreviewDone;
use craft_ui::canvas::{PixelRect, RasterSource};
use craft_ui::dialog::{DialogHost, FullWindowWorkspace as _, HostedWorkspace};
use craft_ui::primitives::Revision;
use craft_ui::runtime::access::Role;
use craft_ui::runtime::commands::{self, FireSource};
use craft_ui::runtime::pending::Job;
use craft_ui::testing::{Fixture, Target, trial};
use egui::{Color32, ColorImage, Key, Modifiers, Vec2};
use serde_json::{Value, json};

const IMAGE: [u32; 2] = [400, 200];
pub(crate) const NAMES: [&str; 4] = ["IMG_0001.CR3", "IMG_0002.CR3", "IMG_0003.CR3", "IMG_0004.CR3"];

/// A flat grey picture.
struct Grey;

impl RasterSource for Grey {
    fn size(&self) -> PixelSize {
        PixelSize::new(IMAGE[0], IMAGE[1])
    }

    fn revision(&self) -> Revision {
        Revision::new(1)
    }

    fn damage(&self, since: Revision) -> Option<PixelRect> {
        (since == self.revision()).then(PixelRect::default)
    }

    fn read(&self, _: PixelRect, _: u32, out: &mut ColorImage) {
        out.pixels.fill(Color32::from_gray(0x80));
    }
}

/// The app's side: one picture for before and after, Auto that changes nothing.
struct Source(Grey);

impl RawDevelopSource for Source {
    fn after(&self) -> &dyn RasterSource {
        &self.0
    }

    fn before(&self) -> &dyn RasterSource {
        &self.0
    }

    fn develop(&self, _: &RawPreviewRequest) -> Job<PreviewDone, String> {
        Job::new(|_, _| Ok(PreviewDone::new(Duration::from_millis(5))))
    }

    fn auto(&self, settings: &RawDevelopSettings) -> RawDevelopSettings {
        settings.clone()
    }

    fn scope(&self, _: bool, _: bool, _: Option<[f64; 2]>, show: &mut dyn FnMut(Option<ScopeFrame<'_>>)) {
        show(None);
    }

    fn clipping(&self) -> Option<(Arc<ClippingMask>, Revision)> {
        None
    }

    fn sample(&self, _: [f64; 2], _: bool, _: bool) -> Option<ScopeReadout> {
        None
    }

    fn has_selection(&self) -> bool {
        false
    }
}

type Hosted = HostedWorkspace<RawDevelopWorkspace>;

/// Settings with `exposure` and `temperature`.
pub(crate) fn settings(exposure: f32, temperature: f32) -> RawDevelopSettings {
    RawDevelopSettings { exposure, temperature, ..Default::default() }
}

/// Four raws being opened, the first shown with `shown`; the others open with their own settings.
pub(crate) fn open_with(shown: RawDevelopSettings, items: [RawFilmItem; 4]) -> RawDevelopOpen {
    RawDevelopOpen::new(NAMES[0], PixelSize::new(IMAGE[0], IMAGE[1]), RawTarget::OpenRaw, shown).demosaic(Demosaic::Ahd).filmstrip(items.to_vec(), 0)
}

/// Four raws: the first shown with Exposure 1 and Temperature 20, the others each with their own Temperature.
fn open() -> RawDevelopOpen {
    let items = [
        RawFilmItem::new(NAMES[0]).settings(settings(1.0, 20.0)),
        RawFilmItem::new(NAMES[1]).settings(settings(0.0, -10.0)),
        RawFilmItem::new(NAMES[2]).settings(settings(0.0, -30.0)),
        RawFilmItem::new(NAMES[3]).settings(settings(0.0, -50.0)),
    ];
    open_with(settings(1.0, 20.0), items)
}

pub(crate) struct Harness {
    host: Rc<RefCell<DialogHost>>,
    pub(crate) fixture: Fixture,
}

impl Harness {
    pub(crate) fn new(open: RawDevelopOpen) -> Self {
        let host = Rc::new(RefCell::new(DialogHost::new()));
        let shown = Rc::clone(&host);
        let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
        fixture.room(Vec2::new(1400.0, 1000.0));
        host.borrow_mut().open(HostedWorkspace::new(RawDevelopWorkspace::new(open), Arc::new(Source(Grey))));
        fixture.idle(10);
        Harness { host, fixture }
    }

    pub(crate) fn with<R>(&self, f: impl FnOnce(&mut Hosted) -> R) -> R {
        f(self.host.borrow_mut().get_mut::<Hosted>().expect("the workspace is open"))
    }

    /// The settings of filmstrip raw `index` now.
    pub(crate) fn item(&self, index: usize) -> RawDevelopSettings {
        self.with(|hosted| hosted.workspace().item_settings(index).cloned().unwrap_or_default())
    }

    pub(crate) fn events(&self) -> Vec<RawDevelopEvent> {
        self.with(Hosted::take_events)
    }

    pub(crate) fn fields(&self) -> Value {
        self.with(|hosted| hosted.workspace().json_fields(&**hosted.source())).expect("fields")
    }

    /// Whether the settings menu's row of the automation field `field` is enabled.
    pub(crate) fn enabled(&self, field: &str) -> bool {
        self.fields()["settingsMenu"][field].as_bool().unwrap_or_else(|| panic!("no settings menu row {field}"))
    }

    pub(crate) fn set(&mut self, field: &str, value: Value) -> Result<(), String> {
        let ctx = self.fixture.ctx().clone();
        let result = self.with(|hosted| {
            let source = hosted.source().clone();
            hosted.workspace_mut().set_json_field(&ctx, &*source, field, value)
        });
        self.fixture.idle(2);
        result
    }

    pub(crate) fn select(&mut self, indices: &[usize]) {
        self.set("select", json!(indices)).expect("select");
    }

    pub(crate) fn focus_canvas(&mut self) {
        let canvas = self.fixture.by_role(Role::CANVAS).into_iter().next().expect("the workspace shows a canvas");
        self.fixture.click(&canvas).idle(2);
    }

    pub(crate) fn key(&mut self, key: Key, modifiers: Modifiers) {
        self.focus_canvas();
        self.fixture.key(key, modifiers).idle(4);
    }

    /// The node of `role` named `name`.
    pub(crate) fn named(&self, role: Role, name: &str) -> Option<Target> {
        let tree = self.fixture.tree();
        self.fixture.by_role(role).into_iter().find(|target| tree.name_of(target.node).is_some_and(|text| text.starts_with(name)))
    }

    pub(crate) fn click(&mut self, role: Role, name: &str) {
        let target = self.named(role, name).unwrap_or_else(|| panic!("no {role:?} named {name}"));
        self.fixture.click(&target).idle(4);
    }

    /// Whether a node of the accessibility tree is named `text`.
    pub(crate) fn shows(&self, text: &str) -> bool {
        let tree = self.fixture.tree();
        tree.keys().into_iter().any(|key| tree.name_of(key) == Some(text))
    }
}

/// The settings the events last reported for filmstrip raw `index`.
pub(crate) fn reported(events: &[RawDevelopEvent], index: usize) -> Option<RawDevelopSettings> {
    events.iter().rev().find_map(|event| match event {
        RawDevelopEvent::Item { index: at, settings, .. } if *at == index => Some((**settings).clone()),
        _ => None,
    })
}

#[trial]
fn every_setting_belongs_to_exactly_one_group() {
    let Value::Object(fields) = serde_json::to_value(RawDevelopSettings::default()).expect("settings serialize") else { panic!("an object") };
    for field in fields.keys() {
        let groups: Vec<SettingsGroup> = SettingsGroup::ALL.into_iter().filter(|group| group_fields(*group).contains(&field.as_str())).collect();
        assert_eq!(groups.len(), 1, "{field} is carried by {groups:?}: Synchronize, Copy and Paste must carry each setting once");
    }
    for group in SettingsGroup::ALL {
        for field in group_fields(group) {
            assert!(fields.contains_key(*field), "{group:?} names {field}, which the settings do not have");
        }
    }
}

#[trial]
fn sync_copies_the_ticked_groups_from_the_shown_raw_to_the_other_selected_raws_in_one_step() {
    let mut harness = Harness::new(open());
    assert!(!harness.enabled("syncSettings"), "Sync Settings needs two or more selected raws");
    harness.key(Key::S, Modifiers::ALT);
    assert!(!harness.shows("Synchronize"), "Alt+S with one raw selected opens nothing");

    harness.select(&[1, 2]);
    assert!(harness.enabled("syncSettings"));
    harness.key(Key::S, Modifiers::ALT);
    assert!(harness.shows("Synchronize"), "Alt+S opens the Synchronize window");
    // Untick Color (White Balance and Color): Temperature stays each raw's own.
    harness.click(Role::CHECK_BOX, "Color");
    let _ = harness.events();
    harness.click(Role::BUTTON, "OK");
    assert!(!harness.shows("Synchronize"), "OK closes the window");

    let events = harness.events();
    for (index, temperature) in [(1, -10.0), (2, -30.0)] {
        let synced = reported(&events, index).unwrap_or_else(|| panic!("raw {index} is reported"));
        assert_eq!(synced.exposure, 1.0, "raw {index} takes the shown raw's Light");
        assert_eq!(synced.temperature, temperature, "and keeps its own Color, which was unticked");
    }
    assert!(reported(&events, 3).is_none(), "a raw not selected is left alone");
    assert_eq!(harness.item(3).exposure, 0.0);

    harness.key(Key::Z, Modifiers::COMMAND);
    let events = harness.events();
    assert_eq!(reported(&events, 1).map(|s| s.exposure), Some(0.0), "one undo takes the sync back on each raw");
    assert_eq!(reported(&events, 2).map(|s| s.exposure), Some(0.0));
}

#[trial]
fn the_synchronize_window_greys_groups_without_settings_and_expands_light() {
    let mut harness = Harness::new(open());
    harness.select(&[1]);
    harness.key(Key::S, Modifiers::ALT);
    let tree = harness.fixture.tree();
    for greyed in ["Profile", "High Dynamic Range", "Optics", "Lens Blur", "Process Version", "Crop & Geometry", "Remove", "Masking"] {
        let row = harness.named(Role::CHECK_BOX, greyed).unwrap_or_else(|| panic!("{greyed} is listed"));
        assert!(tree.is_disabled_key(row.node), "{greyed} has no settings yet and is greyed");
        assert_eq!(tree.toggled_of(row.node), Some(Mixed::Same(false)), "{greyed} is not shown as copied");
    }
    assert!(harness.shows("Not in RAW Develop yet"), "a greyed group says why");
    for ticked in ["Light", "Color", "Effects", "Curve", "Detail", "Color Mixer", "Color Grading", "Calibration"] {
        let row = harness.named(Role::CHECK_BOX, ticked).unwrap_or_else(|| panic!("{ticked} is listed"));
        assert!(!tree.is_disabled_key(row.node), "{ticked} can be picked");
        assert_eq!(tree.toggled_of(row.node), Some(Mixed::Same(true)), "{ticked} starts ticked");
    }
    assert!(harness.named(Role::CHECK_BOX, "Exposure").is_none(), "Light's sliders show once it is expanded");

    harness.click(Role::BUTTON, "Light");
    for slider in ["Exposure", "Contrast", "Highlights", "Shadows", "Whites", "Blacks"] {
        assert!(harness.named(Role::CHECK_BOX, slider).is_some(), "Light expands to {slider}");
    }
    harness.click(Role::CHECK_BOX, "Contrast");
    let light = harness.named(Role::CHECK_BOX, "Light").expect("Light");
    assert_eq!(harness.fixture.tree().toggled_of(light.node), Some(Mixed::Mixed), "Light with a slider unticked reads mixed");

    harness.click(Role::BUTTON, "Check None");
    let ok = harness.named(Role::BUTTON, "OK").expect("OK");
    assert!(harness.fixture.tree().is_disabled_key(ok.node), "with nothing ticked OK has nothing to do");
    harness.click(Role::BUTTON, "Check All");
    let ok = harness.named(Role::BUTTON, "OK").expect("OK");
    assert!(!harness.fixture.tree().is_disabled_key(ok.node));

    harness.click(Role::BUTTON, "Cancel");
    assert!(!harness.shows("Synchronize"));
    assert!(reported(&harness.events(), 1).is_none(), "Cancel changes no raw");
}

#[trial]
fn copy_then_paste_carries_the_shown_raws_settings_onto_the_selection() {
    let mut harness = Harness::new(open());
    assert!(!harness.enabled("pasteSettings"), "Paste is disabled until something is copied");
    harness.key(Key::C, Modifiers::COMMAND);
    assert!(harness.fields()["copiedGroups"].is_array(), "Cmd+C copies the shown raw's settings");

    // The raw shown changes; its settings and another selected raw's take the copy.
    harness.with(|hosted| hosted.workspace_mut().show_item(1, settings(0.0, -10.0), settings(0.0, -10.0), Some(Demosaic::Ahd)));
    harness.fixture.idle(4);
    harness.select(&[2]);
    assert!(harness.enabled("pasteSettings"), "the copy would change the selected raws");
    let _ = harness.events();
    harness.key(Key::V, Modifiers::COMMAND);
    let shown = harness.with(|hosted| hosted.workspace().session().clone());
    assert_eq!((shown.exposure, shown.temperature), (1.0, 20.0), "the shown raw takes the copy");
    assert_eq!(harness.item(2).temperature, 20.0, "so does every other selected raw");
    assert_eq!(harness.item(3).temperature, -50.0, "a raw not selected is left alone");

    harness.key(Key::Z, Modifiers::COMMAND);
    assert_eq!(harness.with(|hosted| hosted.workspace().session().temperature), -10.0, "one undo takes the paste back");
    assert_eq!(harness.item(2).temperature, -30.0);
}

#[trial]
fn copy_selected_copies_only_the_ticked_groups() {
    let mut harness = Harness::new(open());
    harness.key(Key::C, Modifiers::COMMAND | Modifiers::ALT);
    assert!(harness.shows("Copy Edit Settings"), "Cmd+Alt+C opens the Copy Edit Settings window");
    assert!(harness.named(Role::BUTTON, "Check All").is_none(), "it has Copy and Cancel only");
    harness.click(Role::CHECK_BOX, "Light");
    harness.click(Role::BUTTON, "Copy");
    let copied = harness.fields()["copiedGroups"].clone();
    assert!(!copied.as_array().is_some_and(|groups| groups.contains(&json!("light"))), "Light was unticked: {copied}");
    assert!(copied.as_array().is_some_and(|groups| groups.contains(&json!("whiteBalance"))), "the other groups are copied: {copied}");

    harness.select(&[1]);
    harness.key(Key::V, Modifiers::COMMAND);
    assert_eq!(harness.item(1).temperature, 20.0, "a ticked group is pasted");
    assert_eq!(harness.item(1).exposure, 0.0, "an unticked one is not");
}

#[trial]
fn the_more_settings_button_opens_the_settings_menu() {
    let mut harness = Harness::new(open());
    harness.click(Role::BUTTON, "More image settings");
    for row in [
        "Reset to Open",
        "Reset to Default",
        "Apply Previous Settings",
        "Sync Settings…",
        "Copy Edit Settings",
        "Copy Selected Edit Settings…",
        "Paste Edit Settings",
    ] {
        assert!(harness.named(Role::MENU_ITEM, row).is_some(), "the menu has {row}");
    }
    let paste = harness.named(Role::MENU_ITEM, "Paste Edit Settings").expect("Paste");
    assert!(harness.fixture.tree().is_disabled_key(paste.node), "Paste is disabled until something is copied");
    harness.click(Role::MENU_ITEM, "Copy Edit Settings");
    assert!(harness.fields()["copiedGroups"].is_array(), "the menu row runs its command");
}

#[trial]
fn automation_syncs_copies_and_pastes_by_group() {
    let mut harness = Harness::new(open());
    assert!(harness.set("syncSettings", json!(true)).is_err(), "Sync needs two or more selected raws");
    assert!(harness.set("pasteSettings", json!(true)).is_err(), "Paste needs a copy");

    harness.select(&[1, 3]);
    harness.set("syncSettings", json!(["light"])).expect("sync Light");
    assert_eq!((harness.item(1).exposure, harness.item(1).temperature), (1.0, -10.0), "only the named group is synced");
    assert_eq!(harness.item(3).exposure, 1.0);
    assert_eq!(harness.item(2).exposure, 0.0, "a raw not selected is left alone");

    assert!(harness.set("syncSettings", json!(["optics"])).is_err(), "a group without settings is refused, not reported as done");
    assert!(harness.set("syncSettings", json!(["notAGroup"])).is_err());
    assert!(harness.set("syncSettings", json!(false)).is_err());

    harness.set("copySettings", json!(["whiteBalance"])).expect("copy White Balance");
    assert_eq!(harness.fields()["copiedGroups"], json!(["whiteBalance"]));
    harness.set("show", json!(2)).expect("show");
    harness.with(|hosted| hosted.workspace_mut().show_item(2, settings(0.0, -30.0), settings(0.0, -30.0), Some(Demosaic::Ahd)));
    harness.set("pasteSettings", json!(true)).expect("paste");
    let shown = harness.with(|hosted| hosted.workspace().session().clone());
    assert_eq!((shown.exposure, shown.temperature), (0.0, 20.0), "Paste carries the copied group only");
}

/// The filmstrip tile of raw `index`.
fn tile(harness: &Harness, index: usize) -> Target {
    let tree = harness.fixture.tree();
    let tiles = [Role::LIST_BOX_OPTION, Role::LIST_ITEM].into_iter().flat_map(|role| harness.fixture.by_role(role));
    let found = tiles.into_iter().find(|target| tree.name_of(target.node).is_some_and(|name| name.contains(NAMES[index])));
    found.unwrap_or_else(|| panic!("no filmstrip tile {index}"))
}

fn selected(harness: &Harness) -> Vec<usize> {
    harness.with(|hosted| hosted.workspace().selected())
}

#[trial]
fn a_cmd_press_let_go_before_the_button_adds_the_tile_and_shows_no_other_raw() {
    let mut harness = Harness::new(open());
    let third = tile(&harness, 2);
    harness.fixture.hold(Modifiers::COMMAND).press(&third).hold(Modifiers::NONE).release(&third).idle(4);
    assert_eq!(selected(&harness), vec![0, 2], "the press with Cmd held added the tile");
    assert!(!harness.events().iter().any(|event| matches!(event, RawDevelopEvent::Show(_))), "the release without Cmd shows no other raw");
}

#[trial]
fn a_right_click_on_an_unselected_tile_keeps_the_selection_for_the_settings_menu() {
    let mut harness = Harness::new(open());
    harness.select(&[1]);
    let at = tile(&harness, 3).center();
    let button = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Secondary, pressed, modifiers: Modifiers::NONE };
    harness.fixture.frame(vec![egui::Event::PointerMoved(at)]).frame(vec![button(true)]).frame(vec![button(false)]).idle(4);
    assert_eq!(selected(&harness), vec![0, 1], "the menu acts on the selection, so the right-click leaves it as it was");
    assert!(harness.named(Role::MENU_ITEM, "Copy Edit Settings").is_some(), "the right-click menu has the settings rows");
}

#[trial]
fn the_menu_of_an_unselected_tile_marks_that_photo_and_leaves_the_selection_unmarked() {
    let mut harness = Harness::new(open());
    harness.select(&[1]);
    let marks = |harness: &Harness| {
        harness.with(|hosted| hosted.workspace().items().iter().map(|item| (item.delete, item.rejected)).collect::<Vec<(bool, bool)>>())
    };
    let right_click = |harness: &mut Harness, index: usize| {
        let at = tile(harness, index).center();
        let button = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Secondary, pressed, modifiers: Modifiers::NONE };
        harness.fixture.frame(vec![egui::Event::PointerMoved(at)]).frame(vec![button(true)]).frame(vec![button(false)]).idle(4);
    };
    // The menu's Mark for Deletion row, not the bar's button of the same name.
    let row = |harness: &Harness, name: &str| {
        [Role::MENU_ITEM_CHECK_BOX, Role::MENU_ITEM].into_iter().find_map(|role| harness.named(role, name)).unwrap_or_else(|| panic!("no row {name}"))
    };

    right_click(&mut harness, 3);
    assert_eq!(selected(&harness), vec![0, 1], "the selection stays as it was");
    assert!(!harness.events().iter().any(|event| matches!(event, RawDevelopEvent::Show(_))), "and no other raw is shown");
    let copy = row(&harness, "Copy Edit Settings");
    assert!(harness.fixture.tree().is_disabled_key(copy.node), "a row that acts on the selection is greyed on a tile outside it");
    let delete = row(&harness, "Mark for Deletion");
    harness.fixture.click(&delete).idle(4);
    assert_eq!(marks(&harness), [(false, false), (false, false), (false, false), (true, false)], "the row marks the photo under the pointer alone");

    assert!(harness.named(Role::MENU_ITEM, "Copy Edit Settings").is_none(), "the row closed the menu");
    // With the menu closed, a mark is the selection's again, also one another menu sends: the tile went with the menu it
    // belonged to. No key comes before it, which would forget the tile too.
    assert!(commands::fire(harness.fixture.ctx(), RawDevelopCommands::MarkForDeletion, FireSource::Menu));
    harness.fixture.idle(4);
    assert_eq!(marks(&harness), [(true, false), (true, false), (false, false), (true, false)], "it marks the two selected photos");
    harness.fixture.key(Key::Delete, Modifiers::ALT).idle(4);
    assert_eq!(marks(&harness), [(true, true), (true, true), (false, false), (true, false)], "the key rejects the two selected photos");

    // On a tile inside the selection the menu acts on all of it.
    right_click(&mut harness, 1);
    let copy = row(&harness, "Copy Edit Settings");
    assert!(!harness.fixture.tree().is_disabled_key(copy.node), "and its copy rows are live");
    let reject = row(&harness, "Set as Reject");
    harness.fixture.click(&reject).idle(4);
    assert_eq!(marks(&harness), [(true, false), (true, false), (false, false), (true, false)], "the row takes the reject off both");
}

#[trial]
fn a_slider_released_after_a_settings_command_is_its_own_undo_step() {
    let mut harness = Harness::new(open());
    harness.select(&[1]);
    let slider = harness.named(Role::SLIDER, "Exposure").expect("an Exposure slider");
    harness.fixture.drag_hold_at(slider.center(), Vec2::new(40.0, 0.0));
    // A sync leaves the shown raw alone, so the held slider sees no change of its value.
    harness.set("syncSettings", json!(["whiteBalance"])).expect("Sync while the slider is held");
    assert_eq!(harness.item(1).temperature, 20.0, "the sync reached the other raw");
    harness.fixture.release_at(slider.center() + Vec2::new(40.0, 0.0)).idle(4);
    let dragged = harness.with(|hosted| hosted.workspace().session().exposure);
    assert!(dragged != 1.0 && harness.item(1).exposure == dragged, "the release reached the other raw");

    harness.set("undo", json!(true)).expect("undo");
    assert_eq!(harness.item(1).exposure, 0.0, "the first undo takes back the release, which history recorded");
    assert_eq!(harness.with(|hosted| hosted.workspace().session().exposure), dragged, "and leaves the shown raw where the release found it");
    assert_eq!(harness.item(1).temperature, 20.0, "and only the release");
    harness.set("undo", json!(true)).expect("undo");
    assert_eq!(harness.item(1).temperature, -10.0, "the second takes back the sync");
}

#[trial]
fn a_refused_batch_of_fields_leaves_every_raw_and_the_copy_as_they_were() {
    use craft_ui::dialog::StackDialog as _;
    let mut harness = Harness::new(open());
    let ctx = harness.fixture.ctx().clone();
    let fields = [
        ("selectAll".to_owned(), json!(true)),
        ("exposure".to_owned(), json!(2.0)),
        ("copySettings".to_owned(), json!(true)),
        ("scope".to_owned(), json!({"labReadouts": true})),
        ("select".to_owned(), json!([99])),
    ];
    let scope_key = craft_ui::runtime::memory::SaveKey::new("craft_imaging.raw_develop.scope");
    let saved_scope = |ctx: &egui::Context| craft_ui::runtime::memory::saved_value::<craft_imaging::ui::scopes::ScopeSettings>(ctx, &scope_key);
    let scope_before = saved_scope(&ctx);
    let _ = craft_ui::runtime::frame::take_output(&ctx);
    let refused = harness.with(|hosted| hosted.set_json_fields(&ctx, &fields));
    assert!(refused.is_err(), "a place past the filmstrip refuses the batch");
    harness.fixture.idle(2);
    assert_eq!(selected(&harness), vec![0], "the selection is as it was");
    assert_eq!(harness.with(|hosted| hosted.workspace().session().exposure), 1.0, "the shown raw keeps its Exposure");
    for index in 1..4 {
        assert_eq!(harness.item(index).exposure, 0.0, "raw {index} keeps its own Exposure");
    }
    assert!(harness.events().iter().all(|event| !matches!(event, RawDevelopEvent::Item { .. })), "and nothing is reported as changed");
    assert_eq!(harness.fields()["copiedGroups"], Value::Null, "the copy made in the batch is taken back");
    assert_eq!(saved_scope(&ctx), scope_before, "the refused scope is not saved");
    let announced = craft_ui::runtime::frame::take_output(&ctx).announcements;
    assert!(!announced.iter().any(|text| text.contains("copied")), "nor is the copy announced: {announced:?}");
    assert!(harness.set("undo", json!(true)).is_ok());
    assert_eq!(harness.with(|hosted| hosted.workspace().session().exposure), 1.0, "and history holds no step of it");
}

#[trial]
fn a_copied_curve_that_fails_its_checks_is_refused_on_the_other_raw() {
    let legacy = RawDevelopSettings { point_curve: vec![[128.0, 140.0]], ..settings(1.0, 20.0) };
    let items = [
        RawFilmItem::new(NAMES[0]).settings(legacy.clone()),
        RawFilmItem::new(NAMES[1]).settings(settings(0.0, -10.0)),
        RawFilmItem::new(NAMES[2]),
        RawFilmItem::new(NAMES[3]),
    ];
    let mut harness = Harness::new(open_with(legacy.clone(), items));
    harness.set("copySettings", json!(["toneCurve"])).expect("a legacy curve can be copied");
    harness.select(&[1]);
    let refused = harness.set("pasteSettings", json!(true));
    let check = legacy.validate_changes(&RawDevelopSettings::default()).expect_err("a one-point curve fails its check");
    assert!(
        refused.as_ref().is_err_and(|e| e.contains(&check)),
        "pasting it onto a raw with a linear curve is refused with the check's reason: {refused:?}"
    );
    assert!(harness.item(1).point_curve.is_empty(), "and the raw keeps its curve");
    assert!(harness.set("syncSettings", json!(["toneCurve"])).is_err(), "so is synchronizing it");
    assert!(harness.item(1).point_curve.is_empty());

    // A two-point curve whose inputs fall is refused for that, not for its number of points.
    let falling = RawDevelopSettings { point_curve: vec![[200.0, 40.0], [100.0, 220.0]], ..settings(1.0, 20.0) };
    let items =
        [RawFilmItem::new(NAMES[0]).settings(falling.clone()), RawFilmItem::new(NAMES[1]), RawFilmItem::new(NAMES[2]), RawFilmItem::new(NAMES[3])];
    let mut harness = Harness::new(open_with(falling.clone(), items));
    harness.select(&[1]);
    let refused = harness.set("syncSettings", json!(["toneCurve"]));
    let check = falling.validate_changes(&RawDevelopSettings::default()).expect_err("falling inputs fail their check");
    assert!(refused.as_ref().is_err_and(|e| e.contains(&check)), "{refused:?}");
}

#[trial]
fn paste_is_disabled_while_the_copy_would_change_no_selected_raw() {
    let mut harness = Harness::new(open());
    harness.set("copySettings", json!(true)).expect("copy");
    assert!(!harness.enabled("pasteSettings"), "the copy of the only selected raw changes nothing");
    harness.select(&[1]);
    assert!(harness.enabled("pasteSettings"), "a selected raw with other settings can take it");
}

#[trial]
fn modified_compares_with_the_shown_raws_own_defaults() {
    // The shown raw sits at its own Temperature default (20), with Exposure changed.
    let items = [
        RawFilmItem::new(NAMES[0]).settings(settings(1.0, 20.0)).defaults(settings(0.0, 20.0)),
        RawFilmItem::new(NAMES[1]).settings(settings(0.0, -10.0)),
        RawFilmItem::new(NAMES[2]),
        RawFilmItem::new(NAMES[3]),
    ];
    let mut harness = Harness::new(open_with(settings(1.0, 20.0), items));
    harness.select(&[1]);
    harness.key(Key::S, Modifiers::ALT);
    let subset = harness.named(Role::COMBO_BOX, "Subset").expect("the Subset list");
    harness.fixture.click(&subset).idle(4);
    let tree = harness.fixture.tree();
    let modified = harness
        .fixture
        .by_label("Modified")
        .or_else(|| tree.keys().into_iter().find(|key| tree.name_of(*key) == Some("Modified")).and_then(|key| harness.fixture.target(key)));
    harness.fixture.click(&modified.expect("the Modified entry")).idle(4);
    harness.click(Role::BUTTON, "OK");
    assert_eq!(harness.item(1).exposure, 1.0, "Light differs from the defaults and is synced");
    assert_eq!(harness.item(1).temperature, -10.0, "Color is at the shown raw's own default, so it is not");
}
