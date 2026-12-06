//! The preview under the open draft, the toggle that puts the draft at the root, and the Variants cards by theme,
//! contrast and size.

use craft_settings::{Location, OpenOptions, SettingsStore};
use craft_theme::{ContrastChoice, ThemeId};
use craft_theme_store::{Store, StoreOptions, SuiteClient, SuiteDir, SuiteWatch};
use craft_ui::runtime::access::Role;
use craft_ui::shell::app::ShellApp;
use craft_ui::testing::{Fixture, trial};
use craft_ui_gallery::chrome::{Gallery, Persisted};
use craft_ui_gallery::viewer::{Catalog, GallerySettings};
use egui::Vec2;
use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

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

fn id(text: &str) -> ThemeId {
    ThemeId::parse_user(text).unwrap()
}

/// What the root holds: the library definition, and whether it is `def`.
fn root_holds(gallery: &Rc<RefCell<Gallery>>, def: &Arc<craft_theme::ThemeDef>) -> bool {
    gallery.borrow().viewer().env.theme_definition().is_some_and(|held| Arc::ptr_eq(held, def))
}

fn saved_of(gallery: &Rc<RefCell<Gallery>>, theme: &ThemeId) -> Arc<craft_theme::ThemeDef> {
    Arc::clone(&gallery.borrow().viewer().theme_list.get(theme).expect("the theme is listed").theme)
}

fn draft_of(gallery: &Rc<RefCell<Gallery>>, theme: &ThemeId) -> Arc<craft_theme::ThemeDef> {
    Arc::clone(gallery.borrow().viewer().themes.sessions.get(theme).expect("the theme is open").shown())
}

/// The toggle puts the open draft at the root and takes it back; leaving the theme workspace takes it back too.
#[trial]
fn the_toggle_moves_the_draft_to_the_root_and_back() {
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
    let mine = id("mine");
    let (saved, draft) = (saved_of(&gallery, &mine), draft_of(&gallery, &mine));
    assert!(!Arc::ptr_eq(&saved, &draft), "the session's draft is its own definition");
    assert!(root_holds(&gallery, &saved), "the root holds the saved theme while the toggle is off");

    let toggle = fixture.by_label(TOGGLE).expect("the toggle in the theme workspace");
    fixture.click(&toggle).settle();
    assert!(gallery.borrow().viewer().show_edits);
    assert!(root_holds(&gallery, &draft), "the root holds the draft while the toggle is on");

    let toggle = fixture.by_label(TOGGLE).expect("the toggle");
    fixture.click(&toggle).settle();
    assert!(root_holds(&gallery, &saved), "the root holds the saved theme again");

    // On again, then to the components workspace: the root holds the saved theme there, and the toggle stays on.
    let toggle = fixture.by_label(TOGGLE).expect("the toggle");
    fixture.click(&toggle).settle();
    assert!(root_holds(&gallery, &draft));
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
    assert!(root_holds(&gallery, &saved), "outside the theme workspace the root holds the saved theme");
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
