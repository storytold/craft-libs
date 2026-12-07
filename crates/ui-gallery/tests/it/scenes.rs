//! The theme workspace's preview scenes: the Preview select, the Components preview, the shell-mode switch and the
//! parts of scene A.

use craft_behavior::dock::PanelState;
use craft_settings::{Location, OpenOptions, SettingsStore};
use craft_ui::runtime::access::Role;
use craft_ui::shell::ScreenMode;
use craft_ui::testing::{Fixture, MemoRun, app_fixture, last_frame_memo_runs, pointer, trial};
use craft_ui_gallery::chrome::{Gallery, Persisted};
use craft_ui_gallery::mock::Panel;
use craft_ui_gallery::viewer::{Catalog, GallerySettings, PanelId, Preview, Workspace};
use egui::Vec2;
use std::cell::RefCell;
use std::rc::Rc;

/// The gallery in the theme workspace over `settings`, shown in a fixture that runs the library's pass before each frame.
fn shown(settings: impl FnOnce(&mut GallerySettings)) -> (Rc<RefCell<Gallery>>, Fixture) {
    let (mut store, report) = SettingsStore::<GallerySettings>::open_with(OpenOptions::new(Location::Memory));
    let mut saved = store.get().clone();
    saved.workspace = "theme".to_owned();
    settings(&mut saved);
    store.set(saved);
    let gallery = Rc::new(RefCell::new(Gallery::new(Catalog::linked(), Persisted::new(store, &report), craft_theme_store::SuiteClient::memory())));
    let mut fixture = app_fixture(Rc::clone(&gallery));
    fixture.room(Vec2::new(1600.0, 1000.0)).settle().idle(3);
    (gallery, fixture)
}

/// The names of the options the select named `caption` offers, with the select open.
fn open_select(fixture: &mut Fixture, caption: &str) -> Vec<String> {
    let select =
        fixture.by_role(Role::COMBO_BOX).into_iter().find(|select| fixture.tree().name_of(select.node) == Some(caption)).expect("the select");
    fixture.click(&select).settle();
    fixture.by_role(Role::LIST_BOX_OPTION).into_iter().filter_map(|option| fixture.tree().name_of(option.node).map(str::to_owned)).collect()
}

fn pick_option(fixture: &mut Fixture, name: &str) {
    let option = fixture
        .by_role(Role::LIST_BOX_OPTION)
        .into_iter()
        .find(|option| fixture.tree().name_of(option.node) == Some(name))
        .unwrap_or_else(|| panic!("the option {name}"));
    fixture.click(&option).settle();
}

/// The names of the buttons shown.
fn buttons(fixture: &Fixture) -> Vec<String> {
    fixture.by_role(Role::BUTTON).into_iter().filter_map(|button| fixture.tree().name_of(button.node).map(str::to_owned)).collect()
}

/// The memoized views the last frame ran.
fn ran(fixture: &Fixture) -> Vec<String> {
    last_frame_memo_runs(fixture.ctx()).into_iter().filter(|(_, _, run)| *run == MemoRun::Ran).map(|(name, _, _)| name.to_owned()).collect()
}

/// The memoized views an idle frame runs after the first frames have settled.
fn idle_runs(fixture: &mut Fixture) -> Vec<String> {
    for _ in 0..64 {
        fixture.idle(1);
        if ran(fixture).is_empty() && !fixture.repaint_requested() {
            break;
        }
    }
    fixture.idle(3);
    ran(fixture)
}

/// The context bar's Scene select offers the scenes, picking one shows it, and a saved "app" restores as scene A.
#[trial]
fn the_preview_select_lists_the_scenes_and_a_saved_app_restores() {
    let (gallery, mut fixture) = shown(|settings| settings.preview = "components".to_owned());
    assert_eq!(gallery.borrow().viewer().preview, Preview::Components);
    let options = open_select(&mut fixture, "Scene");
    assert!(options.iter().any(|name| name == SCENE_A) && options.iter().any(|name| name == "Components"), "{options:?}");
    pick_option(&mut fixture, SCENE_A);
    assert_eq!(gallery.borrow().viewer().preview, Preview::CanvasApp);
    assert_eq!(GallerySettings::of(gallery.borrow().viewer()).preview, "app");

    let (gallery, _fixture) = shown(|settings| settings.preview = "app".to_owned());
    assert_eq!(gallery.borrow().viewer().preview, Preview::CanvasApp);
}

/// The Components preview shows Controls cards; a card's Open shows that component's tab in the Components workspace
/// and leaves the browser's level alone.
#[trial]
fn a_components_card_opens_its_tab_in_the_components_workspace() {
    let (gallery, mut fixture) = shown(|settings| {
        settings.preview = "components".to_owned();
        settings.level = "Controls".to_owned();
    });
    let level = (*gallery.borrow().viewer().browser.level).clone();
    let opens: Vec<_> = fixture.by_role(Role::BUTTON).into_iter().filter(|button| fixture.tree().name_of(button.node) == Some("Open")).collect();
    assert!(!opens.is_empty(), "the preview shows Controls cards");
    fixture.click(&opens[0]).settle();
    let gallery = gallery.borrow();
    let viewer = gallery.viewer();
    assert_eq!(viewer.workspace, Workspace::Components);
    let type_name = viewer.selected_type().expect("the opened component is selected");
    assert_ne!(viewer.dock.layout().panel_state(&PanelId::component(type_name)), PanelState::Hidden, "its tab is shown");
    assert_eq!(*viewer.browser.level, level, "the preview's level is its own");
}

/// Scene A's name in the Scene select.
const SCENE_A: &str = "Canvas with Docked Panels";

/// The shell-mode switch of the developer workspace's options bar changes the scene's mode, and the mode round-trips
/// through the settings.
#[trial]
fn the_shell_mode_switch_changes_the_scene_and_is_saved() {
    let (gallery, mut fixture) = shown(|settings| settings.workspace = "developer".to_owned());
    let tabs = |fixture: &Fixture| {
        fixture.by_role(Role::TAB).into_iter().any(|tab| fixture.tree().name_of(tab.node).is_some_and(|name| name.starts_with("Landscape.psd")))
    };
    assert!(tabs(&fixture), "Standard shows the document tabs");
    let options = open_select(&mut fixture, "Shell mode");
    assert_eq!(options, ["Standard", "Focus", "Immersive"]);
    pick_option(&mut fixture, "Focus");
    assert_eq!(gallery.borrow().viewer().scene_mode, ScreenMode::Focus);
    assert!(!tabs(&fixture), "Focus hides the document tabs");
    let saved = GallerySettings::of(gallery.borrow().viewer());
    assert_eq!(saved.scene_mode, "focus");
    let (restored, _fixture) = shown(|settings| settings.scene_mode = saved.scene_mode.clone());
    assert_eq!(restored.borrow().viewer().scene_mode, ScreenMode::Focus);
}

/// An idle frame of scene A runs no memoized view.
#[trial]
fn an_idle_frame_of_scene_a_runs_no_memo_view() {
    let (_gallery, mut fixture) = shown(|settings| settings.preview = "app".to_owned());
    let runs = idle_runs(&mut fixture);
    assert!(runs.is_empty(), "an idle frame of scene A ran {runs:?}");
}

/// An idle frame of the Components preview runs no memoized view. Button's stories animate a loading spinner without
/// end, which runs its card in every frame, so the preview is scrolled past the Button cards.
#[trial]
fn an_idle_frame_of_the_components_preview_runs_no_memo_view() {
    let (_gallery, mut fixture) = shown(|settings| settings.preview = "components".to_owned());
    let body = fixture.by_label("Open").expect("the preview shows cards").rect.center();
    fixture.frame(vec![pointer::moved(body)]);
    for _ in 0..4 {
        fixture.frame(vec![pointer::wheel(-2_000.0)]);
    }
    let runs = idle_runs(&mut fixture);
    assert!(runs.is_empty(), "an idle frame of the Components preview ran {runs:?}");
}

/// An idle frame of the Components workspace's Overview runs no memoized view; it shows the Slider cards (Button's
/// spinner runs its card in every frame).
#[trial]
fn an_idle_frame_of_the_overview_runs_no_memo_view() {
    let (_gallery, mut fixture) = shown(|settings| {
        settings.workspace = "components".to_owned();
        settings.level = "Controls".to_owned();
        settings.filter = "Slider".to_owned();
    });
    let runs = idle_runs(&mut fixture);
    assert!(runs.is_empty(), "an idle frame of the Overview ran {runs:?}");
}

/// Scene A shows its parts: the tool rail with a selected tool, the rulers, the document tabs, two dock columns (one
/// collapsed to icons), a floating panel, layers rows (one selected, one hidden), colour wells, sliders and number fields.
#[trial]
fn scene_a_shows_its_parts() {
    let (gallery, fixture) = shown(|_| {});
    let tree = fixture.tree();
    let toggled = |name: &str| {
        let tool = fixture.by_label(name).unwrap_or_else(|| panic!("the {name} tool"));
        tree.toggled_of(tool.node)
    };
    assert_eq!(toggled("Move"), Some(craft_behavior::Mixed::Same(true)), "the current tool is selected");
    assert_eq!(toggled("Brush"), Some(craft_behavior::Mixed::Same(false)));
    let names = buttons(&fixture);
    assert!(names.iter().any(|name| name == "Ruler origin"), "the rulers show");
    assert!(
        fixture.by_role(Role::TAB).into_iter().any(|tab| tree.name_of(tab.node).is_some_and(|name| name.starts_with("Landscape.psd"))),
        "document tabs"
    );
    assert!(
        names.iter().any(|name| name == "Collapse column to icons") && names.iter().any(|name| name == "Expand column"),
        "an expanded and a collapsed column"
    );
    let rows: Vec<_> = fixture
        .by_role(Role::LIST_ITEM)
        .into_iter()
        .filter_map(|row| Some((tree.name_of(row.node)?.to_owned(), tree.selected_of(row.node)?)))
        .collect();
    assert!(rows.contains(&("Mountains".to_owned(), true)) && rows.contains(&("Haze".to_owned(), false)), "layer rows: {rows:?}");
    assert!(!fixture.by_role(Role::COLOR_WELL).is_empty(), "a colour well");
    assert!(!fixture.by_role(Role::SLIDER).is_empty(), "a slider");
    assert!(fixture.by_role(Role::SPIN_BUTTON).len() >= 4, "number fields");
    assert!(fixture.texts().iter().any(|run| run.text == "1200"), "the Width field shows its value");
    let left = |name: &str| {
        let field = fixture
            .by_role(Role::SPIN_BUTTON)
            .into_iter()
            .find(|field| tree.name_of(field.node) == Some(name))
            .unwrap_or_else(|| panic!("the {name} field"));
        field.rect.left()
    };
    let lefts = ["X", "Y", "Width", "Height"].map(left);
    assert!(lefts.iter().all(|left| (left - lefts[0]).abs() < 1.0), "the bounds fields start at one edge: {lefts:?}");

    let gallery = gallery.borrow();
    let mock = &gallery.viewer().mock;
    assert!(mock.document.layers.iter().any(|layer| !layer.visible), "a hidden layer");
    assert!(mock.workspace.layout().floating.iter().any(|window| window.panels().any(|panel| *panel == Panel::Properties)), "a floating panel");
}
