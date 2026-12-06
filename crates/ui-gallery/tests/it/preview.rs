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

// The trials below edit `surface.panel` through the Detail editor and read the fills the gallery paints.

const EDITED: egui::Color32 = egui::Color32::from_rgb(0x33, 0x66, 0x99);

/// The gallery in the theme workspace over the library theme "mine", the toggle as given.
fn theme_workspace(tmp: &Path, show_edits: bool) -> (Rc<RefCell<Gallery>>, Fixture) {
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
    (gallery, fixture)
}

/// Picks `surface.panel` in Tokens (filtered to it) with the Detail tab open, and opens its pin popover.
fn open_pin(fixture: &mut Fixture) {
    let tab = fixture.by_label("Detail").expect("the Detail tab");
    fixture.click(&tab);
    let filter = fixture.by_label("Filter by path").expect("the Tokens filter");
    fixture.click(&filter).frame(vec![input::text("surface.panel")]).frame(Vec::new());
    // The row is the lowest of the texts that read `surface.panel`: the filter's own text is above it.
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

/// Pins `surface.panel` to `EDITED` in Detail's editor, as one committed edit.
fn edit_surface(fixture: &mut Fixture) {
    open_pin(fixture);
    type_hex(fixture);
    fixture.key(egui::Key::Escape, egui::Modifiers::NONE).settle();
}

fn type_hex(fixture: &mut Fixture) {
    let hex = fixture.by_label("Hex color").expect("the picker's hex field");
    fixture.click(&hex);
    fixture
        .key(egui::Key::A, egui::Modifiers::COMMAND)
        .frame(vec![input::text("336699")])
        .key(egui::Key::Enter, egui::Modifiers::NONE)
        .frame(Vec::new());
}

/// The fill painted last at `at`.
fn fill_at(fixture: &mut Fixture, at: egui::Pos2) -> egui::Color32 {
    fixture
        .frame_clipped_shapes()
        .into_iter()
        .filter_map(|(clip, shape)| match shape {
            egui::Shape::Rect(rect) if rect.rect.contains(at) && clip.contains(at) && rect.fill != egui::Color32::TRANSPARENT => Some(rect.fill),
            _ => None,
        })
        .last()
        .expect("a fill under the point")
}

/// A point of the options bar (beside its toggle) and one of the Preview body.
fn chrome_point(fixture: &Fixture) -> egui::Pos2 {
    let toggle = fixture.by_label(TOGGLE).expect("the toggle").rect;
    egui::pos2(toggle.left() - 2.0, toggle.center().y)
}

fn preview_point(fixture: &Fixture) -> egui::Pos2 {
    let toggle = fixture.by_label(TOGGLE).expect("the toggle").rect;
    egui::pos2(toggle.left() - 400.0, toggle.bottom() + 300.0)
}

fn toggle(fixture: &mut Fixture) {
    let toggle = fixture.by_label(TOGGLE).expect("the toggle");
    fixture.click(&toggle).settle();
}

fn saved_fill(fixture: &mut Fixture) -> egui::Color32 {
    let at = chrome_point(fixture);
    fill_at(fixture, at)
}

/// The chrome's `surface.panel` is the saved colour with the toggle off and the draft's with it on; the components
/// workspace brings the saved colour back and the toggle keeps its value.
#[trial]
fn the_root_holds_the_draft_only_while_the_toggle_is_on_in_the_theme_workspace() {
    let tmp = tempfile::tempdir().unwrap();
    let (gallery, mut fixture) = theme_workspace(tmp.path(), false);
    let saved = saved_fill(&mut fixture);
    edit_surface(&mut fixture);
    assert_eq!(saved_fill(&mut fixture), saved, "toggle off: the chrome shows the saved colour");
    toggle(&mut fixture);
    assert_eq!(saved_fill(&mut fixture), EDITED, "toggle on: the chrome shows the draft");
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
    assert_eq!(saved_fill(&mut fixture), saved, "the components workspace shows the saved colour");
}

/// With the toggle off, the Preview body shows the edit and the dock chrome the saved colour.
#[trial]
fn the_preview_shows_a_committed_edit_while_the_dock_keeps_the_saved_colour() {
    let tmp = tempfile::tempdir().unwrap();
    let (_gallery, mut fixture) = theme_workspace(tmp.path(), false);
    let saved = saved_fill(&mut fixture);
    edit_surface(&mut fixture);
    let at = preview_point(&fixture);
    assert_eq!(fill_at(&mut fixture, at), EDITED, "the Preview body");
    assert_eq!(saved_fill(&mut fixture), saved, "the dock chrome");
}

/// Toggling shows and hides the edit in the chrome.
#[trial]
fn the_toggle_puts_the_edit_in_the_chrome_and_takes_it_out() {
    let tmp = tempfile::tempdir().unwrap();
    let (_gallery, mut fixture) = theme_workspace(tmp.path(), false);
    let saved = saved_fill(&mut fixture);
    edit_surface(&mut fixture);
    toggle(&mut fixture);
    assert_eq!(saved_fill(&mut fixture), EDITED);
    toggle(&mut fixture);
    assert_eq!(saved_fill(&mut fixture), saved);
}

/// The views that may run in a commit frame: the preview's and the theme panels keyed on the draft.
const KEYED_ON_THE_DRAFT: [&str; 6] =
    ["::StoryProps<", "craft_ui_gallery::mock::", "::TokensProps<", "::DetailProps<", "::ProblemsProps<", "::BasicsProps<"];

fn ran(fixture: &Fixture) -> Vec<&'static str> {
    last_frame_memo_runs(fixture.ctx()).into_iter().filter(|(_, _, run)| *run == MemoRun::Ran).map(|(ty, _, _)| ty).collect()
}

/// A commit runs the preview and the draft panels and nothing else; the next idle frame runs nothing.
#[trial]
fn a_commit_runs_only_the_views_keyed_on_the_draft_and_the_next_frame_none() {
    let tmp = tempfile::tempdir().unwrap();
    let (_gallery, mut fixture) = theme_workspace(tmp.path(), false);
    open_pin(&mut fixture);
    let hex = fixture.by_label("Hex color").expect("the hex field");
    fixture.click(&hex);
    fixture.key(egui::Key::A, egui::Modifiers::COMMAND).frame(vec![input::text("336699")]);
    fixture.key(egui::Key::Enter, egui::Modifiers::NONE);
    // The frame that applied the commit.
    let commit = ran(&fixture);
    assert!(commit.iter().any(|ty| ty.contains("::StoryProps<") || ty.contains("craft_ui_gallery::mock::")), "the preview ran: {commit:?}");
    for ty in &commit {
        assert!(KEYED_ON_THE_DRAFT.iter().any(|name| ty.contains(name)), "{ty} ran in the commit frame");
    }
    fixture.settle();
    fixture.frame(Vec::new());
    assert!(ran(&fixture).is_empty(), "an idle frame runs no view: {:?}", ran(&fixture));
}

/// Each new draft costs one more root resolve with the toggle on and none while idle; with the toggle off the root
/// resolves nothing.
#[trial]
fn a_new_draft_costs_one_root_resolve_with_the_toggle_on_and_none_with_it_off() {
    let tmp = tempfile::tempdir().unwrap();
    let (_gallery, mut fixture) = theme_workspace(tmp.path(), false);
    let before = root_token_resolves(fixture.ctx());
    edit_surface(&mut fixture);
    assert_eq!(root_token_resolves(fixture.ctx()), before, "toggle off: the root's entry is kept");
    toggle(&mut fixture);
    let on = root_token_resolves(fixture.ctx());
    assert_eq!(on, before + 1, "the draft at the root resolves once");
    fixture.frame(Vec::new());
    assert_eq!(root_token_resolves(fixture.ctx()), on, "an idle frame resolves nothing");
}

/// Three Update frames of a popover drag change the root's chrome token each time and build no explanation.
#[trial]
fn a_drag_with_the_toggle_on_changes_the_chrome_each_frame_and_builds_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let (_gallery, mut fixture) = theme_workspace(tmp.path(), true);
    open_pin(&mut fixture);
    let area = fixture.by_label("Saturation and brightness").expect("the picker's area").rect;
    let mut seen = vec![saved_fill(&mut fixture)];
    let from = area.center();
    fixture.drag_hold_at(from, egui::vec2(4.0, 0.0));
    for step in 1..=3 {
        fixture.frame(vec![egui::Event::PointerMoved(from + egui::vec2(12.0 * step as f32 + 4.0, 0.0))]);
        let at = chrome_point(&fixture);
        let fill = fill_at(&mut fixture, at);
        assert_ne!(seen.last(), Some(&fill), "update {step} changes the chrome token");
        seen.push(fill);
        assert!(last_frame_derived_builds(fixture.ctx()).is_empty(), "update {step} builds nothing");
    }
    fixture.release_at(from);
}
