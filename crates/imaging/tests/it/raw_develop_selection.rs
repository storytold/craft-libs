//! The RAW Develop filmstrip's selection: several raws selected beside the one shown, an edit that changes each of them
//! in one history step, Open naming the selected raws, and the same through the automation fields.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use craft_behavior::{PixelSize, Selection};
use craft_imaging::raw::{Demosaic, RawDevelopSettings};
use craft_imaging::save_images::NameInput;
use craft_imaging::scopes::ClippingMask;
use craft_imaging::ui::raw_develop::{
    RawDevelopEvent, RawDevelopOpen, RawDevelopSource, RawDevelopWorkspace, RawFilmItem, RawFilmstrip, RawPreviewRequest, RawTarget,
};
use craft_imaging::ui::scopes::{ScopeFrame, ScopeReadout};
use craft_imaging::ui::wide_angle::PreviewDone;
use craft_ui::canvas::{PixelRect, RasterSource};
use craft_ui::contract::Bind;
use craft_ui::dialog::{DialogHost, DialogResult, FullWindowWorkspace as _, HostedWorkspace};
use craft_ui::primitives::Revision;
use craft_ui::runtime::access::Role;
use craft_ui::runtime::pending::Job;
use craft_ui::testing::{Fixture, Target, trial};
use egui::{Color32, ColorImage, Key, Modifiers, Vec2};
use serde_json::json;

const IMAGE: [u32; 2] = [400, 200];
const NAMES: [&str; 4] = ["IMG_0001.CR3", "IMG_0002.CR3", "IMG_0003.CR3", "IMG_0004.CR3"];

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

/// Settings with `exposure` and `contrast`.
fn settings(exposure: f32, contrast: f32) -> RawDevelopSettings {
    RawDevelopSettings { exposure, contrast, ..Default::default() }
}

/// Four raws being opened, the first shown; the second and third start with their own settings.
fn open() -> RawDevelopOpen {
    let mut items: Vec<RawFilmItem> = NAMES.into_iter().map(RawFilmItem::new).collect();
    items[1] = RawFilmItem::new(NAMES[1]).settings(settings(0.3, 20.0)).demosaic(Demosaic::Ahd);
    items[2] = RawFilmItem::new(NAMES[2]).settings(settings(-0.5, 0.0)).demosaic(Demosaic::Ahd);
    RawDevelopOpen::new(NAMES[0], PixelSize::new(IMAGE[0], IMAGE[1]), RawTarget::OpenRaw, RawDevelopSettings::default())
        .demosaic(Demosaic::Ahd)
        .filmstrip(items, 0)
}

struct Harness {
    host: Rc<RefCell<DialogHost>>,
    fixture: Fixture,
}

impl Harness {
    fn new(open: RawDevelopOpen) -> Self {
        let host = Rc::new(RefCell::new(DialogHost::new()));
        let shown = Rc::clone(&host);
        let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
        fixture.room(Vec2::new(1400.0, 1000.0));
        host.borrow_mut().open(HostedWorkspace::new(RawDevelopWorkspace::new(open), Arc::new(Source(Grey))));
        fixture.idle(10);
        Harness { host, fixture }
    }

    fn with<R>(&self, f: impl FnOnce(&mut Hosted) -> R) -> R {
        f(self.host.borrow_mut().get_mut::<Hosted>().expect("the workspace is open"))
    }

    fn selected(&self) -> Vec<usize> {
        self.with(|hosted| hosted.workspace().selected())
    }

    fn events(&self) -> Vec<RawDevelopEvent> {
        self.with(Hosted::take_events)
    }

    fn tile(&self, index: usize) -> Target {
        let tree = self.fixture.tree();
        let tiles = [Role::LIST_BOX_OPTION, Role::LIST_ITEM].into_iter().flat_map(|role| self.fixture.by_role(role));
        let found = tiles.into_iter().find(|target| tree.name_of(target.node).is_some_and(|name| name.contains(NAMES[index])));
        found.unwrap_or_else(|| panic!("no filmstrip tile {index}"))
    }

    fn click_tile(&mut self, index: usize, modifiers: Modifiers) {
        let tile = self.tile(index);
        self.fixture.hold(modifiers).click(&tile).hold(Modifiers::NONE).idle(4);
    }

    /// The tiles of raw `index`: with Grid View on, the filmstrip and the grid each have one. The first is the grid's
    /// when `in_grid`, else the filmstrip's.
    fn tile_beside(&self, index: usize, in_grid: bool) -> Target {
        let tree = self.fixture.tree();
        let grid = self.fixture.by_role(Role::LIST_BOX).into_iter().find(|target| tree.name_of(target.node) == Some("Grid View")).expect("the grid");
        let tiles = [Role::LIST_BOX_OPTION, Role::LIST_ITEM].into_iter().flat_map(|role| self.fixture.by_role(role));
        let named = |target: &Target| tree.name_of(target.node).is_some_and(|name| name.contains(NAMES[index]));
        let found = tiles.into_iter().find(|target| named(target) && grid.rect.contains_rect(target.rect) == in_grid);
        found.unwrap_or_else(|| panic!("no tile {index}, in the grid: {in_grid}"))
    }

    /// Each raw's reject mark.
    fn rejected(&self) -> Vec<bool> {
        self.with(|hosted| hosted.workspace().items().iter().map(|item| item.rejected).collect())
    }

    /// The raws the events since the last look asked the app to show.
    fn asked(&self) -> Vec<usize> {
        self.events().iter().filter_map(|event| if let RawDevelopEvent::Show(index) = event { Some(*index) } else { None }).collect()
    }

    /// Whether a node of the accessibility tree is named with `text` in it: the title row, an announcement.
    fn shows(&self, text: &str) -> bool {
        let tree = self.fixture.tree();
        tree.keys().into_iter().any(|key| tree.name_of(key).is_some_and(|name| name.contains(text)))
    }

    /// Answers a filmstrip pick as the app does: shows the raw with the settings the workspace reported for it.
    fn show(&mut self, index: usize, settings: RawDevelopSettings) {
        self.with(|hosted| hosted.workspace_mut().show_item(index, settings.clone(), settings, Some(Demosaic::Ahd)));
        self.fixture.idle(4);
    }

    fn set(&mut self, field: &str, value: serde_json::Value) -> Result<(), String> {
        let ctx = self.fixture.ctx().clone();
        let result = self.with(|hosted| {
            let source = hosted.source().clone();
            hosted.workspace_mut().set_json_field(&ctx, &*source, field, value)
        });
        self.fixture.idle(2);
        result
    }

    fn focus_canvas(&mut self) {
        let canvas = self.fixture.by_role(Role::CANVAS).into_iter().next().expect("the workspace shows a canvas");
        self.fixture.click(&canvas).idle(2);
    }
}

/// The settings the events last reported for filmstrip raw `index`.
fn reported(events: &[RawDevelopEvent], index: usize) -> Option<RawDevelopSettings> {
    events.iter().rev().find_map(|event| match event {
        RawDevelopEvent::Item { index: at, settings, .. } if *at == index => Some((**settings).clone()),
        _ => None,
    })
}

#[trial]
fn modified_clicks_select_beside_the_shown_raw_and_a_plain_click_shows_one() {
    let mut harness = Harness::new(open());
    assert!(harness.shows("IMG_0001.CR3 (1 of 4)"), "one raw selected: the title names its place");

    harness.click_tile(2, Modifiers::COMMAND);
    assert_eq!(harness.selected(), vec![0, 2], "Cmd/Ctrl-click adds a raw beside the shown one");
    assert!(harness.shows("(2/4 Selected)"), "the title counts the selection");
    let tree = harness.fixture.tree();
    for (index, selected) in [(0, true), (1, false), (2, true), (3, false)] {
        assert_eq!(tree.selected_of(harness.tile(index).node), Some(selected), "tile {index} reports its selected state");
    }
    assert!(!harness.events().iter().any(|event| matches!(event, RawDevelopEvent::Show(_))), "a modified click shows no other raw");
    let focused = tree.name_of(tree.focused_key()).unwrap_or_default().to_owned();
    assert!(focused.contains(NAMES[0]), "the keyboard focus stays on the shown raw: {focused}");

    let _ = craft_ui::runtime::frame::take_output(harness.fixture.ctx());
    harness.click_tile(3, Modifiers::SHIFT);
    assert_eq!(harness.selected(), vec![0, 1, 2, 3], "Shift-click selects the range from the shown raw");
    let announced = craft_ui::runtime::frame::take_output(harness.fixture.ctx()).announcements;
    assert!(announced.iter().any(|text| text.contains("4 of 4 selected")), "a change of the count is announced: {announced:?}");

    harness.click_tile(0, Modifiers::COMMAND);
    assert!(harness.selected().contains(&0), "the shown raw stays selected");
    harness.click_tile(2, Modifiers::COMMAND);
    assert_eq!(harness.selected(), vec![0, 1, 3], "Cmd/Ctrl-click takes a selected raw out");

    harness.click_tile(1, Modifiers::NONE);
    assert!(harness.events().contains(&RawDevelopEvent::Show(1)), "a plain click shows the raw");
    harness.show(1, settings(0.3, 20.0));
    assert_eq!(harness.selected(), vec![1], "the raw shown is selected alone");
    assert!(harness.shows("IMG_0002.CR3 (2 of 4)"), "the title follows the raw shown");
}

#[trial]
fn cmd_a_selects_every_raw() {
    let mut harness = Harness::new(open());
    harness.focus_canvas();
    harness.fixture.key(Key::A, Modifiers::COMMAND).idle(4);
    assert_eq!(harness.selected(), vec![0, 1, 2, 3]);
    assert!(harness.shows("(4/4 Selected)"));
}

#[trial]
fn an_edit_with_several_selected_changes_each_and_one_undo_restores_each() {
    let mut harness = Harness::new(open());
    harness.click_tile(1, Modifiers::COMMAND);
    harness.click_tile(2, Modifiers::COMMAND);
    let _ = harness.events();

    let slider = {
        let tree = harness.fixture.tree();
        harness.fixture.by_role(Role::SLIDER).into_iter().find(|target| tree.name_of(target.node) == Some("Exposure")).expect("an Exposure slider")
    };
    harness.fixture.click_at(slider.center() + Vec2::new(40.0, 0.0)).idle(4);
    let shown = harness.with(|hosted| hosted.workspace().session().exposure);
    assert!(shown > 0.0, "the click sets Exposure");
    let events = harness.events();
    let second = reported(&events, 1).expect("the second raw is reported");
    let third = reported(&events, 2).expect("the third raw is reported");
    assert_eq!((second.exposure, third.exposure), (shown, shown), "each selected raw takes the new Exposure");
    assert_eq!(second.contrast, 20.0, "and keeps its other settings");
    assert!(reported(&events, 3).is_none(), "a raw not selected is left alone");

    harness.focus_canvas();
    harness.fixture.key(Key::Z, Modifiers::COMMAND).idle(4);
    let events = harness.events();
    assert_eq!(harness.with(|hosted| hosted.workspace().session().exposure), 0.0, "undo steps the shown raw back");
    assert_eq!(reported(&events, 1).map(|s| s.exposure), Some(0.3), "and each other raw to its own Exposure");
    assert_eq!(reported(&events, 2).map(|s| s.exposure), Some(-0.5));

    harness.fixture.key(Key::Z, Modifiers::COMMAND | Modifiers::SHIFT).idle(4);
    assert_eq!(reported(&harness.events(), 1).map(|s| s.exposure), Some(shown), "redo applies it to them again");
}

#[trial]
fn a_raw_that_joins_later_steps_through_undo_with_the_others() {
    let mut harness = Harness::new(open());
    harness.set("exposure", json!(1.0)).expect("exposure");
    let late = RawFilmItem::new("IMG_0005.CR3").settings(settings(0.7, 5.0)).demosaic(Demosaic::Ahd);
    harness.with(|hosted| hosted.workspace_mut().push_item(late, NameInput::new("IMG_0005.CR3")));
    harness.fixture.idle(4);
    let announced = craft_ui::runtime::frame::take_output(harness.fixture.ctx()).announcements;
    assert!(announced.iter().any(|text| text.contains("1 of 5 selected")), "the new count is announced: {announced:?}");
    assert!(harness.shows("IMG_0001.CR3 (1 of 5)"), "the title counts it, the raw shown stays");
    assert_eq!(harness.selected(), vec![0], "it is not selected");

    let held = |harness: &Harness| harness.with(|hosted| hosted.workspace().item_settings(4).cloned());
    harness.focus_canvas();
    for (modifiers, exposure) in [(Modifiers::COMMAND, 0.0), (Modifiers::COMMAND | Modifiers::SHIFT, 1.0)] {
        harness.fixture.key(Key::Z, modifiers).idle(4);
        assert_eq!(harness.with(|hosted| hosted.workspace().session().exposure), exposure, "the step from before it joined runs");
        assert_eq!(held(&harness), Some(settings(0.7, 5.0)), "and leaves its settings alone");
        assert!(reported(&harness.events(), 4).is_none());
    }

    harness.fixture.key(Key::A, Modifiers::COMMAND).idle(4);
    harness.set("exposure", json!(2.0)).expect("exposure");
    assert_eq!(held(&harness).map(|s| s.exposure), Some(2.0), "selected, it takes the edit");
    harness.focus_canvas();
    harness.fixture.key(Key::Z, Modifiers::COMMAND).idle(4);
    assert_eq!(held(&harness), Some(settings(0.7, 5.0)), "and undo gives it back what it came with");
}

#[trial]
fn the_first_append_gives_the_shown_raw_its_own_tile() {
    let opened = settings(0.5, 0.0);
    let defaults = settings(-0.5, 0.0);
    let late = settings(0.7, 5.0);
    let open = RawDevelopOpen::new(NAMES[0], PixelSize::new(IMAGE[0], IMAGE[1]), RawTarget::OpenRaw, opened.clone())
        .defaults(defaults.clone())
        .demosaic(Demosaic::Ahd);
    let mut harness = Harness::new(open);
    harness.set("exposure", json!(1.0)).expect("edit before the filmstrip exists");
    harness.with(|hosted| {
        let workspace = hosted.workspace_mut();
        workspace.push_item(RawFilmItem::new(NAMES[1]).settings(late.clone()), NameInput::new(NAMES[1]));
        assert_eq!(workspace.selected(), vec![0]);
        assert_eq!(workspace.item_settings(0).map(|s| s.exposure), Some(1.0));
        assert_eq!(workspace.item_settings(1), Some(&late));
        workspace.push_item(RawFilmItem::new(NAMES[2]), NameInput::new(NAMES[2]));
    });
    harness.fixture.idle(4);
    assert!(harness.shows("IMG_0001.CR3 (1 of 3)"));

    harness.focus_canvas();
    harness.fixture.key(Key::Z, Modifiers::COMMAND).idle(4);
    assert_eq!(harness.with(|hosted| hosted.workspace().session().clone()), opened);
    assert_eq!(harness.with(|hosted| hosted.workspace().item_settings(1).cloned()), Some(late));
    harness.fixture.key(Key::Z, Modifiers::COMMAND | Modifiers::SHIFT).idle(4);
    assert_eq!(harness.with(|hosted| hosted.workspace().session().exposure), 1.0);

    harness.set("resetToDefault", json!(true)).expect("reset to the shown raw's defaults");
    assert_eq!(harness.with(|hosted| hosted.workspace().session().clone()), defaults);
    harness.set("resetToOpen", json!(true)).expect("reset to the shown raw's opening settings");
    let button = harness.fixture.by_label("Open").expect("Open");
    harness.fixture.click(&button).idle(4);
    let result = harness.host.borrow_mut().take::<Hosted>().and_then(DialogResult::ok).expect("Open finishes");
    assert_eq!(result.selected, vec![0]);
    assert_eq!(result.settings, opened);
    assert_eq!(result.demosaic, Some(Demosaic::Ahd));
}

#[trial]
fn open_names_the_selected_raws() {
    let mut harness = Harness::new(open());
    harness.click_tile(2, Modifiers::COMMAND);
    let button = harness.fixture.by_label("Open").expect("Open");
    harness.fixture.click(&button).idle(4);
    let result = harness.host.borrow_mut().take::<Hosted>().and_then(DialogResult::ok).expect("Open finishes");
    assert_eq!(result.selected, vec![0, 2]);
}

#[trial]
fn automation_selects_shows_and_edits_the_selection() {
    let mut harness = Harness::new(open());
    harness.set("select", json!([3])).expect("select");
    let fields = harness.with(|hosted| hosted.workspace().json_fields(&**hosted.source())).expect("fields");
    assert_eq!(fields["filmstrip"]["selected"], json!([0, 3]), "the shown raw stays selected: {fields}");
    assert_eq!(fields["filmstrip"]["items"][3]["selected"], json!(true));

    harness.set("exposure", json!(1.0)).expect("exposure");
    let held = harness.with(|hosted| hosted.workspace().item_settings(3).map(|s| s.exposure));
    assert_eq!(held, Some(1.0), "the workspace hands out the changed settings at once");
    let events = harness.events();
    assert_eq!(reported(&events, 3).map(|s| s.exposure), Some(1.0), "a field set with several selected changes each");
    assert!(reported(&events, 1).is_none());

    assert!(harness.set("select", json!([9])).is_err(), "a place past the filmstrip is refused");
    assert_eq!(harness.selected(), vec![0, 3], "and changes nothing");
    harness.set("selectAll", json!(true)).expect("selectAll");
    assert_eq!(harness.selected(), vec![0, 1, 2, 3]);
    harness.set("show", json!(2)).expect("show");
    assert!(harness.events().contains(&RawDevelopEvent::Show(2)));
    harness.set("select", json!([1.0])).expect("a place written with a zero fraction");
    assert_eq!(harness.selected(), vec![0, 1]);
    harness.set("show", json!(3.0)).expect("a place written with a zero fraction");
    assert!(harness.events().contains(&RawDevelopEvent::Show(3)));

    let filter = RawDevelopOpen::new("Layer 1", PixelSize::new(IMAGE[0], IMAGE[1]), RawTarget::Filter, RawDevelopSettings::default());
    let mut harness = Harness::new(filter);
    assert!(harness.set("select", json!([0])).is_err(), "a filter has no filmstrip to select in");
}

#[trial]
fn a_plain_click_selects_the_incoming_raw_alone_in_a_standalone_filmstrip() {
    let items: Vec<RawFilmItem> = NAMES.into_iter().map(RawFilmItem::new).collect();
    let state = Rc::new(RefCell::new((0_usize, Selection::new(vec![0, 2], Some(0), Some(0)))));
    let shown = Rc::clone(&state);
    let mut fixture = Fixture::new(move |ui| {
        let mut held = shown.borrow_mut();
        let (current, selected) = &mut *held;
        let _ = RawFilmstrip::new(&items, Bind::bound(current)).selected(selected).show(ui);
    });
    fixture.room(Vec2::new(400.0, 1000.0));
    fixture.idle(4);
    let tree = fixture.tree();
    let tiles = [Role::LIST_BOX_OPTION, Role::LIST_ITEM].into_iter().flat_map(|role| fixture.by_role(role));
    let second = tiles.into_iter().find(|target| tree.name_of(target.node).is_some_and(|name| name.contains(NAMES[1]))).expect("tile 1");
    fixture.click(&second).idle(4);
    let (current, selected) = state.borrow().clone();
    assert_eq!(current, 1, "the plain click shows the raw");
    assert_eq!(selected.items, vec![1], "and selects it alone");
}

#[trial]
fn the_shown_tile_follows_a_demosaic_change() {
    let mut harness = Harness::new(open());
    harness.set("select", json!([1])).expect("select");
    harness.set("demosaic", json!("mhc")).expect("demosaic");
    let tiles: Vec<Option<Demosaic>> = harness.with(|hosted| hosted.workspace().filmstrip().iter().map(|tile| tile.demosaic).collect());
    assert_eq!(tiles[0], Some(Demosaic::Mhc), "the shown raw's tile");
    assert_eq!(tiles[1], Some(Demosaic::Mhc), "the other selected raw's tile");
    assert_eq!(tiles[2], Some(Demosaic::Ahd), "a raw not selected keeps its own");
}

#[trial]
fn a_mark_made_before_the_app_shows_a_picked_raw_reaches_the_raw_picked_alone() {
    let mut harness = Harness::new(open());
    harness.click_tile(2, Modifiers::NONE);
    assert!(harness.events().contains(&RawDevelopEvent::Show(2)), "a plain click asks for the raw");
    // The app has not shown it yet: the first raw is still on screen.
    assert_eq!(harness.selected(), vec![2], "the raw picked is selected alone");
    harness.fixture.key(Key::Delete, Modifiers::ALT).idle(4);
    let rejected = |harness: &Harness| harness.with(|hosted| hosted.workspace().items().iter().map(|item| item.rejected).collect::<Vec<bool>>());
    assert_eq!(rejected(&harness), [false, false, true, false], "Set as Reject reaches the raw picked, not the one still shown");

    harness.click_tile(3, Modifiers::COMMAND);
    assert_eq!(harness.selected(), vec![2, 3], "a modified click adds to the raw picked");
    harness.show(2, RawDevelopSettings::default());
    assert_eq!(harness.selected(), vec![2], "the raw shown is selected alone");
    harness.fixture.key(Key::Delete, Modifiers::ALT).idle(4);
    assert_eq!(rejected(&harness), [false; 4], "and the next mark is its own");
}

#[trial]
fn open_before_the_app_shows_a_picked_raw_names_the_raw_shown_too() {
    let mut harness = Harness::new(open());
    harness.click_tile(2, Modifiers::NONE);
    let button = harness.fixture.by_label("Open").expect("Open");
    harness.fixture.click(&button).idle(4);
    let result = harness.host.borrow_mut().take::<Hosted>().and_then(DialogResult::ok).expect("Open finishes");
    assert_eq!(result.selected, vec![0, 2], "the result's settings are the shown raw's, so it is named");
}

/// With Grid View on and the strip in `orientation`, the raw picked takes a mark alone until the app shows it, and a
/// modified click then adds to it.
fn a_pick_beside_the_grid_is_alone_marked(orientation: &str, in_grid: bool) {
    let case = format!("{orientation} strip, picked in the grid: {in_grid}");
    let mut harness = Harness::new(open());
    harness.set("browse", json!({"grid": true, "orientation": orientation})).expect("browse");
    let tile = harness.tile_beside(2, in_grid);
    harness.fixture.click(&tile).idle(4);
    assert_eq!(harness.asked(), vec![2], "the click asks for the raw once: {case}");
    assert_eq!(harness.selected(), vec![2], "and selects it alone: {case}");
    harness.fixture.key(Key::Delete, Modifiers::ALT).idle(4);
    assert_eq!(harness.rejected(), [false, false, true, false], "the mark is not the shown raw's: {case}");

    let tile = harness.tile_beside(3, in_grid);
    harness.fixture.hold(Modifiers::COMMAND).click(&tile).hold(Modifiers::NONE).idle(4);
    assert_eq!(harness.selected(), vec![2, 3], "a modified click adds to the raw picked: {case}");
    harness.show(2, RawDevelopSettings::default());
    assert_eq!(harness.selected(), vec![2], "the raw shown is selected alone: {case}");
}

#[trial]
fn beside_the_grid_a_pick_in_a_column_filmstrip_is_alone_marked_before_the_app_shows_it() {
    a_pick_beside_the_grid_is_alone_marked("vertical", false);
}

#[trial]
fn beside_the_grid_a_pick_in_a_row_filmstrip_is_alone_marked_before_the_app_shows_it() {
    a_pick_beside_the_grid_is_alone_marked("horizontal", false);
}

#[trial]
fn a_pick_in_the_grid_beside_either_filmstrip_is_alone_marked_before_the_app_shows_it() {
    a_pick_beside_the_grid_is_alone_marked("vertical", true);
    a_pick_beside_the_grid_is_alone_marked("horizontal", true);
}

#[trial]
fn beside_the_grid_a_pick_with_the_keys_in_the_filmstrip_is_alone_marked_before_the_app_shows_it() {
    for (orientation, next) in [("vertical", Key::ArrowDown), ("horizontal", Key::ArrowRight)] {
        let mut harness = Harness::new(open());
        harness.set("browse", json!({"grid": true, "orientation": orientation})).expect("browse");
        let first = harness.tile_beside(0, false);
        harness.fixture.click(&first).idle(30);
        let _ = harness.events();
        // The arrow moves the focus to the next tile, Enter picks it.
        harness.fixture.key(next, Modifiers::NONE).key(Key::Enter, Modifiers::NONE).idle(4);
        assert_eq!(harness.asked(), vec![1], "{orientation}");
        assert_eq!(harness.selected(), vec![1], "{orientation}");
        harness.fixture.key(Key::Delete, Modifiers::ALT).idle(4);
        assert_eq!(harness.rejected(), [false, true, false, false], "{orientation}");
    }
}

/// The raw picked is not beside the raw still shown: an edit made before the app answers, whose slider shows the settings
/// of the raw on screen, changes that raw alone.
#[trial]
fn an_edit_made_before_the_app_shows_a_picked_raw_changes_the_raw_shown_alone() {
    let mut harness = Harness::new(open());
    harness.click_tile(2, Modifiers::NONE);
    let _ = harness.events();
    harness.set("exposure", json!(1.5)).expect("exposure");
    harness.set("demosaic", json!("bilinear")).expect("demosaic");
    harness.fixture.idle(4);
    let held = harness.with(|hosted| {
        let workspace = hosted.workspace();
        (workspace.session().exposure, workspace.item_settings(2).map(|settings| settings.exposure), workspace.items()[2].demosaic)
    });
    assert_eq!(held, (1.5, Some(-0.5), Some(Demosaic::Ahd)), "the raw picked keeps its settings and demosaic");
    assert!(!harness.events().iter().any(|event| matches!(event, RawDevelopEvent::Item { .. })), "and none are reported for it");
}

/// An app that could not open the raw picked selects none beside the raw it still shows: the next mark is that raw's.
#[trial]
fn a_pick_the_app_cannot_show_is_given_back_to_the_raw_shown() {
    let mut harness = Harness::new(open());
    harness.click_tile(2, Modifiers::NONE);
    harness.with(|hosted| hosted.workspace_mut().select(&[])).expect("select");
    harness.fixture.idle(4);
    assert_eq!(harness.selected(), vec![0]);
    harness.fixture.key(Key::Delete, Modifiers::ALT).idle(4);
    assert_eq!(harness.rejected(), [true, false, false, false]);
}
