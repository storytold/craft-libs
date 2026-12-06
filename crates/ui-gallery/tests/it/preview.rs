//! The preview under the open draft, the toggle that puts the draft at the root, and the Variants cards by theme,
//! contrast and size.

use craft_settings::{Location, OpenOptions, SettingsStore};
use craft_theme::ContrastChoice;
use craft_theme_store::{Store, StoreOptions, SuiteClient, SuiteDir, SuiteWatch};
use craft_ui::runtime::access::Role;
use craft_ui::shell::app::ShellApp;
use craft_ui::testing::style::root_token_resolves;
use craft_ui::testing::{Fixture, MemoRun, input, last_frame_derived_builds, last_frame_memo_runs, trial};
use craft_ui_gallery::chrome::{Gallery, Persisted};
use craft_ui_gallery::viewer::{Catalog, GallerySettings};
use egui::Vec2;
use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;

const TOGGLE: &str = "Show edits in the editor too";

fn theme_json(id: &str) -> String {
    format!(
        r##"{{"schema":"craft-design-theme","schema_version":1,"id":"{id}","name":"{id}","variants":"dark",
        "seeds":{{"accent":"#4b8bf5","neutral":"#26262a","status":{{"good":"#3fd6b8","warn":"#ffc14d","bad":"#ff6259","info":"#4b8bf5"}}}}}}"##
    )
}

/// The gallery over `settings` with the suite folder `dir` (none: a library of nothing), shown in a fixture of `room`,
/// which runs the library's pass before each frame. The gallery stays readable from the test.
fn shown(dir: Option<&Path>, settings: impl FnOnce(&mut GallerySettings), room: Vec2) -> (Rc<RefCell<Gallery>>, Fixture) {
    let (mut store, report) = SettingsStore::<GallerySettings>::open_with(OpenOptions::new(Location::Memory));
    let mut saved = store.get().clone();
    settings(&mut saved);
    store.set(saved);
    let suite = match dir {
        Some(dir) => SuiteClient::new(SuiteWatch::inline(Store::open(&SuiteDir::at(dir), StoreOptions::new("test 1.0")), || {})),
        None => SuiteClient::memory(),
    };
    let gallery = Rc::new(RefCell::new(Gallery::new(Catalog::linked(), Persisted::new(store, &report), suite)));
    let handle = Rc::clone(&gallery);
    let mut fixture = Fixture::new(move |ui| {
        let mut gallery = handle.borrow_mut();
        gallery.logic(ui.ctx());
        gallery.ui(ui);
    });
    fixture.room(room).settle();
    (gallery, fixture)
}

/// The toggle's value changes with each click and survives a switch to the components workspace.
#[trial]
fn the_toggle_keeps_its_value_across_the_workspace_switch() {
    let tmp = tempfile::tempdir().unwrap();
    Store::open(&SuiteDir::at(tmp.path()), StoreOptions::new("test 1.0")).import(theme_json("mine").as_bytes(), false).unwrap();
    let (gallery, mut fixture) = shown(
        Some(tmp.path()),
        |settings| {
            settings.theme = "mine".to_owned();
            settings.workspace = "theme".to_owned();
        },
        Vec2::new(1400.0, 900.0),
    );
    fixture.idle(4).settle();
    assert!(!gallery.borrow().viewer().show_edits);

    let toggle = fixture.by_label(TOGGLE).expect("the toggle in the theme workspace");
    fixture.click(&toggle).settle();
    assert!(gallery.borrow().viewer().show_edits);

    let toggle = fixture.by_label(TOGGLE).expect("the toggle");
    fixture.click(&toggle).settle();
    assert!(!gallery.borrow().viewer().show_edits);

    // On again, then to the components workspace: the root holds the saved theme there, and the toggle stays on.
    let toggle = fixture.by_label(TOGGLE).expect("the toggle");
    fixture.click(&toggle).settle();
    assert!(gallery.borrow().viewer().show_edits);
    // "Components" is also a Preview choice; the workspace switch is the one at the bar's end.
    let switch = fixture
        .texts()
        .iter()
        .filter(|run| run.text == "Components")
        .max_by(|a, b| a.rect.center().x.total_cmp(&b.rect.center().x))
        .expect("the workspace choice")
        .rect
        .center();
    fixture.click_at(switch).settle();
    assert!(gallery.borrow().viewer().show_edits, "the toggle keeps its value");
}

/// The Variants view of the selected component, opened on `axis`: the number of its cards.
fn variants_cards(fixture: &mut Fixture, axis: &str) -> usize {
    let variants = fixture.by_label("Variants").expect("the Variants toggle");
    fixture.click(&variants).settle();
    let entry = fixture.by_label(axis).expect("the axis in the menu");
    fixture.click(&entry).settle();
    use_buttons(fixture).len()
}

fn use_buttons(fixture: &Fixture) -> Vec<craft_ui::testing::Target> {
    fixture.by_role(Role::BUTTON).into_iter().filter(|button| fixture.tree().name_of(button.node) == Some("Use")).collect()
}

fn with_component_selected(settings: &mut GallerySettings) {
    settings.level = "Controls".to_owned();
    // One component keeps the Overview behind the view small.
    settings.filter = "Divider".to_owned();
    settings.selected = Catalog::linked().components.iter().find(|component| component.name == "Divider").map(|c| c.type_name.to_owned()).unwrap();
}

/// Variants offers a card per listed theme.
#[trial]
fn variants_by_theme_has_a_card_per_listed_theme() {
    let (gallery, mut fixture) = shown(None, with_component_selected, Vec2::new(1400.0, 1400.0));
    let themes = gallery.borrow().viewer().theme_list.iter().count();
    assert_eq!(variants_cards(&mut fixture, "Every theme"), themes);
}

/// Variants offers two cards for size.
#[trial]
fn variants_by_size_has_two_cards() {
    let (_gallery, mut fixture) = shown(None, with_component_selected, Vec2::new(1400.0, 1400.0));
    assert_eq!(variants_cards(&mut fixture, "Every size (compact, comfortable)"), 2);
}

/// Variants offers two cards for contrast; Use on the High card sets the root's contrast.
#[trial]
fn variants_by_contrast_has_two_cards_and_use_sets_the_contrast() {
    let (gallery, mut fixture) = shown(None, with_component_selected, Vec2::new(1400.0, 1400.0));
    assert_eq!(variants_cards(&mut fixture, "Every contrast (standard, high)"), 2);
    // The Use button in the High card's header row.
    let title = fixture.texts().iter().find(|run| run.text == "High").expect("the High card's title").rect;
    let high = use_buttons(&fixture)
        .into_iter()
        .filter(|button| (button.center().y - title.center().y).abs() < 20.0 && button.center().x > title.center().x)
        .min_by(|a, b| a.center().x.total_cmp(&b.center().x))
        .expect("Use in the High card");
    fixture.click(&high).settle();
    assert_eq!(gallery.borrow().viewer().env.contrast, ContrastChoice::High);
}

// The trials below edit `surface.panel` through the Detail editor and read the fills the gallery paints. The fixture
// does not run the shell driver, so each pass gives its root the viewer's environment, as the driver does.

const EDITED: egui::Color32 = egui::Color32::from_rgb(0x33, 0x66, 0x99);

type Shown = (Rc<RefCell<Gallery>>, Fixture);

/// Gives the fixture's root the viewer's environment and runs the frames that take it in.
fn sync_root(gallery: &Rc<RefCell<Gallery>>, fixture: &mut Fixture) {
    for _ in 0..2 {
        let env = gallery.borrow().viewer().env.clone();
        fixture.root(env).frame(Vec::new());
    }
}

/// The gallery in the theme workspace over the library theme "mine" in Dark, the toggle as given.
fn theme_workspace(tmp: &Path, show_edits: bool) -> Shown {
    Store::open(&SuiteDir::at(tmp), StoreOptions::new("test 1.0")).import(theme_json("mine").as_bytes(), false).unwrap();
    let (gallery, mut fixture) = shown(
        Some(tmp),
        |settings| {
            settings.theme = "mine".to_owned();
            settings.workspace = "theme".to_owned();
            settings.mode = "dark".to_owned();
            settings.show_edits = show_edits;
        },
        Vec2::new(1400.0, 900.0),
    );
    fixture.idle(4).settle();
    sync_root(&gallery, &mut fixture);
    (gallery, fixture)
}

/// Opens the Detail tab, picks `surface.panel` in Tokens (filtered to it) and opens its pin popover.
fn open_pin(fixture: &mut Fixture) {
    let tab = fixture.by_label("Detail").expect("the Detail tab");
    fixture.click(&tab);
    let filter = fixture.by_label("Filter by path").expect("the Tokens filter");
    fixture.click(&filter).frame(vec![input::text("surface.panel")]).frame(Vec::new());
    // The row is the lowest text that reads `surface.panel`: the filter's own text is above it.
    let row = fixture
        .texts()
        .iter()
        .filter(|run| run.text == "surface.panel")
        .max_by(|a, b| a.rect.center().y.total_cmp(&b.rect.center().y))
        .expect("the token's row")
        .rect
        .center();
    fixture.click_at(row);
    let well = fixture.by_label("Pin colour").expect("the pin well in Detail");
    fixture.click(&well);
}

/// Focuses the open popover's hex field with its text selected; the edit commits as soon as the typed colour is whole
/// ([`commit_hex`]).
fn focus_hex(fixture: &mut Fixture) {
    let hex = fixture.by_label("Hex color").expect("the picker's hex field");
    fixture.click(&hex);
    fixture.key(egui::Key::A, egui::Modifiers::COMMAND);
}

/// The frame that types the edited colour: the field proposes it as a running gesture's value.
fn type_hex(fixture: &mut Fixture) {
    fixture.frame(vec![input::text("336699")]);
}

/// The frame of the Enter press: the commit.
fn commit_hex(fixture: &mut Fixture) {
    fixture.frame(vec![input::key_press(egui::Key::Enter, egui::Modifiers::NONE)]);
}

/// Pins `surface.panel` to `EDITED` in Detail's editor as one committed edit, and closes the popover.
fn edit_surface((gallery, fixture): &mut Shown) {
    open_pin(fixture);
    focus_hex(fixture);
    type_hex(fixture);
    commit_hex(fixture);
    fixture.key(egui::Key::Escape, egui::Modifiers::NONE);
    sync_root(gallery, fixture);
}

fn toggle((gallery, fixture): &mut Shown) {
    let toggle = fixture.by_label(TOGGLE).expect("the toggle");
    fixture.click(&toggle);
    sync_root(gallery, fixture);
}

const BAR: egui::Rect = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1400.0, 37.0));

/// The fills painted inside `region`: the rect's area and colour, largest first.
fn fills(fixture: &mut Fixture, region: egui::Rect) -> Vec<(f32, egui::Color32)> {
    let mut found: Vec<_> = fixture
        .frame_clipped_shapes()
        .into_iter()
        .filter_map(|(_, shape)| match shape {
            egui::Shape::Rect(rect) if rect.fill.a() == 255 && region.contains_rect(rect.rect) && rect.rect.area() > 2_000.0 => {
                Some((rect.rect.area(), rect.fill))
            }
            _ => None,
        })
        .collect();
    found.sort_by(|a, b| b.0.total_cmp(&a.0));
    found
}

/// The chrome's `surface.panel`: the fill of the options bar, the largest shape in it.
fn chrome(fixture: &mut Fixture) -> egui::Color32 {
    fills(fixture, BAR).first().expect("the options bar paints a fill").1
}

fn components_workspace(fixture: &mut Fixture) {
    let switch = fixture
        .texts()
        .iter()
        .filter(|run| run.text == "Components")
        .max_by(|a, b| a.rect.center().x.total_cmp(&b.rect.center().x))
        .expect("the workspace choice")
        .rect
        .center();
    fixture.click_at(switch);
}

/// The chrome's `surface.panel` is the saved colour with the toggle off and the draft's with it on; the components
/// workspace brings the saved colour back and the toggle keeps its value.
#[trial]
fn the_root_holds_the_draft_only_while_the_toggle_is_on_in_the_theme_workspace() {
    let tmp = tempfile::tempdir().unwrap();
    let mut shown = theme_workspace(tmp.path(), false);
    let saved = chrome(&mut shown.1);
    edit_surface(&mut shown);
    assert_eq!(chrome(&mut shown.1), saved, "toggle off: the chrome shows the saved colour");
    toggle(&mut shown);
    assert_eq!(chrome(&mut shown.1), EDITED, "toggle on: the chrome shows the draft");
    components_workspace(&mut shown.1);
    sync_root(&shown.0, &mut shown.1);
    assert!(shown.0.borrow().viewer().show_edits, "the toggle keeps its value");
    assert_eq!(chrome(&mut shown.1), saved, "the components workspace shows the saved colour");
}

/// Toggling puts the edit in the chrome and takes it out.
#[trial]
fn the_toggle_puts_the_edit_in_the_chrome_and_takes_it_out() {
    let tmp = tempfile::tempdir().unwrap();
    let mut shown = theme_workspace(tmp.path(), false);
    let saved = chrome(&mut shown.1);
    edit_surface(&mut shown);
    toggle(&mut shown);
    assert_eq!(chrome(&mut shown.1), EDITED);
    toggle(&mut shown);
    assert_eq!(chrome(&mut shown.1), saved);
}

/// The views that may run in a commit frame: the preview's (cards and the mock) and the theme panels keyed on the
/// draft.
const KEYED_ON_THE_DRAFT: [&str; 6] =
    ["::StoryProps<", "craft_ui_gallery::mock::", "::TokensProps<", "::DetailProps<", "::ProblemsProps<", "::BasicsProps<"];

fn ran(fixture: &Fixture) -> Vec<&'static str> {
    last_frame_memo_runs(fixture.ctx()).into_iter().filter(|(_, _, run)| *run == MemoRun::Ran).map(|(ty, _, _)| ty).collect()
}

/// The frames of a proposal and its commit run the preview and panels keyed on the draft, and no options-bar or
/// dock-tab view.
#[trial]
fn a_draft_change_runs_only_the_preview_and_the_views_keyed_on_the_draft() {
    let tmp = tempfile::tempdir().unwrap();
    let (_gallery, mut fixture) = theme_workspace(tmp.path(), false);
    open_pin(&mut fixture);
    focus_hex(&mut fixture);
    // The frames from the proposal to the one after the commit: the preview runs in them, and in none of them a view of
    // the options bar or a dock tab.
    let mut seen = Vec::new();
    type_hex(&mut fixture);
    seen.extend(ran(&fixture));
    commit_hex(&mut fixture);
    seen.extend(ran(&fixture));
    fixture.frame(Vec::new());
    seen.extend(ran(&fixture));
    assert!(seen.iter().any(|ty| ty.contains("::StoryProps<") || ty.contains("craft_ui_gallery::mock::")), "the preview ran: {seen:?}");
    for ty in &seen {
        assert!(KEYED_ON_THE_DRAFT.iter().any(|name| ty.contains(name)), "{ty} ran while the draft changed");
    }
}

/// A new draft costs one root resolve when it first shows (the first proposal of a gesture); its commit and idle
/// frames cost none, with the toggle off and on.
#[trial]
fn each_new_draft_costs_one_root_resolve_and_its_commit_and_idle_frames_none() {
    for show_edits in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let mut shown = theme_workspace(tmp.path(), show_edits);
        open_pin(&mut shown.1);
        focus_hex(&mut shown.1);
        shown.1.settle();
        sync_root(&shown.0, &mut shown.1);
        let before = root_token_resolves(shown.1.ctx());
        type_hex(&mut shown.1);
        sync_root(&shown.0, &mut shown.1);
        let proposed = root_token_resolves(shown.1.ctx());
        assert_eq!(proposed, before + 1, "toggle {show_edits}: the new draft resolves once");
        commit_hex(&mut shown.1);
        sync_root(&shown.0, &mut shown.1);
        assert_eq!(root_token_resolves(shown.1.ctx()), proposed, "toggle {show_edits}: its commit resolves nothing");
        shown.1.frame(Vec::new());
        assert_eq!(root_token_resolves(shown.1.ctx()), proposed, "toggle {show_edits}: an idle frame resolves nothing");
    }
}
