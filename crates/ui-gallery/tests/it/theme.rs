//! The theme workspace's input: a dropped `sizes.json` becomes the app layer the window resolves with and the one the
//! theme panels explain, in one step; an edit in the Basics panel reaches the open session and undoes from the shell.

use craft_behavior::Mixed;
use craft_host::target::Os;
use craft_settings::{Location, OpenOptions, SettingsStore};
use craft_theme::{AppSizes, ContrastChoice, ContrastIntent, Size, ThemeId};
use craft_theme_editor::SessionKey;
use craft_theme_store::{Store, StoreOptions, SuiteClient, SuiteDir, SuiteWatch};
use craft_ui::runtime::access::Role;
use craft_ui::runtime::pending::finish_jobs;
use craft_ui::runtime::windows::os_of;
use craft_ui::sections::DialogRole;
use craft_ui::shell::app::ShellApp;
use craft_ui::testing::access::NodeKey;
use craft_ui::testing::focus::AccessActionKind;
use craft_ui::testing::internals::footer_order;
use craft_ui::testing::{Fixture, Frames, MemoRun, app_fixture, last_frame_derived_builds, last_frame_memo_runs, pointer, trial};
use craft_ui_gallery::chrome::{Gallery, Persisted};
use craft_ui_gallery::viewer::{Catalog, GallerySettings};
use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

const SIZES: &str = r#"{ "all": { "size.control.md": 40 } }"#;

#[trial]
fn a_dropped_sizes_file_reaches_the_window_and_the_explanation_together() {
    let (mut store, report) = SettingsStore::<GallerySettings>::open_with(OpenOptions::new(Location::Memory));
    let mut settings = store.get().clone();
    settings.workspace = "theme".to_owned();
    store.set(settings);
    let gallery = RefCell::new(Gallery::new(Catalog::linked(), Persisted::new(store, &report), craft_theme_store::SuiteClient::memory()));
    let show = |ui: &mut egui::Ui| gallery.borrow_mut().ui(ui);
    let mut frames = Frames::new();
    frames.screen(egui::vec2(1400.0, 900.0));
    frames.idle(4, show);
    frames.frame(Vec::new(), show);
    assert!(last_frame_derived_builds(&frames.ctx).is_empty(), "an idle theme workspace builds nothing");

    // A drop reaches the veil's body in the frame after it arrives.
    let over = egui::pos2(700.0, 450.0);
    frames.hover_files(&["sizes.json"]);
    frames.frame(vec![pointer::moved(over)], show);
    frames.idle(1, show);
    frames.drop_with_bytes("sizes.json", SIZES.as_bytes());
    frames.frame(vec![pointer::moved(over)], show);
    frames.idle(1, show);
    let layer = AppSizes::parse(SIZES.as_bytes()).expect("the layer parses");
    assert_eq!(*gallery.borrow_mut().frame_input().root.sizes, layer, "the window resolves with the dropped layer");
    frames.frame(Vec::new(), show);
    assert!(!last_frame_derived_builds(&frames.ctx).is_empty(), "the panels explain the theme with it in the next frame");
}

const LIBRARY_THEME: &str = r##"{"schema":"craft-design-theme","schema_version":1,"id":"mine","name":"Mine","variants":"dark",
"seeds":{"accent":"#4b8bf5","neutral":"#26262a","status":{"good":"#3fd6b8","warn":"#ffc14d","bad":"#ff6259","info":"#4b8bf5"}}}"##;

#[trial]
fn an_edit_in_basics_reaches_the_open_session_and_undoes_from_the_shell() {
    let tmp = tempfile::tempdir().unwrap();
    let store = || Store::open(&SuiteDir::at(tmp.path()), StoreOptions::new("test 1.0"));
    store().import(LIBRARY_THEME.as_bytes(), false).unwrap();
    let (mut settings_store, report) = SettingsStore::<GallerySettings>::open_with(OpenOptions::new(Location::Memory));
    let mut settings = settings_store.get().clone();
    settings.workspace = "theme".to_owned();
    settings.theme = "mine".to_owned();
    settings_store.set(settings);
    let suite = SuiteClient::new(SuiteWatch::inline(store(), || {}));
    let gallery = Rc::new(RefCell::new(Gallery::new(Catalog::linked(), Persisted::new(settings_store, &report), suite)));
    let mut fixture = app_fixture(Rc::clone(&gallery));
    fixture.room(egui::vec2(1400.0, 900.0)).settle();
    let id = ThemeId::parse_user("mine").unwrap();
    let intent = |gallery: &Gallery| {
        let session = gallery.viewer().themes.sessions.get(&id).expect("the library theme is open");
        assert!(!session.is_read_only(), "its file arrived");
        session.draft().contrast_intent
    };
    assert_eq!(intent(&gallery.borrow()), ContrastIntent::Standard);

    let low = fixture.by_label("Low").expect("the Basics panel is in front");
    fixture.click(&low).settle();
    assert_eq!(intent(&gallery.borrow()), ContrastIntent::Low, "the edit reached the session");
    let low = fixture.by_label("Low").expect("the Basics panel shows");
    assert_eq!(fixture.tree().toggled_of(low.node), Some(Mixed::Same(true)), "the field shows the new value");

    fixture.key(egui::Key::Z, egui::Modifiers::COMMAND).settle();
    assert_eq!(intent(&gallery.borrow()), ContrastIntent::Standard, "Cmd+Z restores it");
    let low = fixture.by_label("Low").expect("the Basics panel shows");
    assert_eq!(fixture.tree().toggled_of(low.node), Some(Mixed::Same(false)), "and the field shows it");
}

/// The 1400x900 theme workspace with the Problems tab in front and its appearance counts in.
fn problems_in_front() -> (Rc<RefCell<Gallery>>, Fixture) {
    let (mut settings_store, report) = SettingsStore::<GallerySettings>::open_with(OpenOptions::new(Location::Memory));
    let mut settings = settings_store.get().clone();
    settings.workspace = "theme".to_owned();
    settings_store.set(settings);
    let gallery = Rc::new(RefCell::new(Gallery::new(Catalog::linked(), Persisted::new(settings_store, &report), SuiteClient::memory())));
    let mut fixture = app_fixture(Rc::clone(&gallery));
    fixture.room(egui::vec2(1400.0, 900.0)).settle();
    let tab = fixture.by_label("Problems").expect("the Problems tab is in the dock");
    fixture.click(&tab);
    // The table's rows come from the contrast job, which runs on the host's lanes.
    assert!(finish_jobs(fixture.ctx(), Duration::from_secs(10)), "the contrast job finishes");
    fixture.settle();
    (gallery, fixture)
}

/// The node of the collection named `name`, its rect and the rect of the dock group around it.
fn list_in_group(fixture: &Fixture, name: &str) -> (NodeKey, egui::Rect, egui::Rect) {
    let tree = fixture.tree();
    let list = tree.keys().into_iter().find(|key| tree.name_of(*key) == Some(name)).unwrap_or_else(|| panic!("the {name} list shows"));
    let group = std::iter::successors(tree.parent_of_key(list), |key| tree.parent_of_key(*key))
        .find(|key| tree.role_of(*key) == Some(Role::TAB_PANEL))
        .expect("the list sits in a dock group");
    (list, tree.bounds_of(list).expect("the list has bounds"), tree.bounds_of(group).expect("the group has bounds"))
}

/// The rows of `list` in the latest tree: their nodes, names, rects and places in the list (index, row count).
fn rows_of(fixture: &Fixture, list: NodeKey) -> Vec<(NodeKey, String, egui::Rect, Option<(usize, usize)>)> {
    let tree = fixture.tree();
    tree.keys()
        .into_iter()
        .filter(|key| std::iter::successors(tree.parent_of_key(*key), |key| tree.parent_of_key(*key)).any(|key| key == list))
        .filter(|key| tree.role_of(*key) == Some(Role::LIST_ITEM))
        .filter_map(|key| Some((key, tree.name_of(key)?.to_owned(), tree.bounds_of(key)?, tree.position_of(key))))
        .collect()
}

/// Wheels `list` (shown at `list_rect`) down, from the pointer over it, until `found` finds what it looks for in the
/// latest tree, and returns that. Each step scrolls half the list's height, so every row shorter than that lies whole
/// in the list at some step.
fn wheel_until<T>(fixture: &mut Fixture, list_rect: egui::Rect, found: impl Fn(&Fixture) -> Option<T>) -> Option<T> {
    fixture.frame(vec![pointer::moved(list_rect.center())]);
    for _ in 0..60 {
        if let Some(found) = found(fixture) {
            return Some(found);
        }
        fixture.frame(vec![pointer::wheel(-list_rect.height() / 2.0)]).settle();
    }
    found(fixture)
}

#[trial]
fn the_appearances_table_stays_inside_the_problems_panel_and_scrolls_to_its_last_row() {
    let (_gallery, mut fixture) = problems_in_front();
    let (list, list_rect, panel) = list_in_group(&fixture, "Appearances");
    assert!(panel.contains_rect(list_rect), "the table {list_rect:?} lies in the Problems panel {panel:?}");
    let (_, pairs, _) = list_in_group(&fixture, "Contrast problems");
    assert!(pairs.height() > 0.0 && panel.contains_rect(pairs), "the pairs list {pairs:?} lies in the Problems panel {panel:?}");
    assert!(pairs.top() >= list_rect.bottom(), "the pairs list {pairs:?} follows the table {list_rect:?}");
    let rows = rows_of(&fixture, list);
    let names: Vec<&str> = rows.iter().map(|(_, name, ..)| name.as_str()).collect();
    for (clip, shape) in fixture.frame_clipped_shapes() {
        let egui::Shape::Text(text) = shape else { continue };
        let painted = text.visual_bounding_rect().intersect(clip);
        if painted.is_positive() && names.iter().any(|name| *name == text.galley.job.text) {
            assert!(panel.contains_rect(painted), "the row {:?} paints {painted:?} outside the Problems panel {panel:?}", text.galley.job.text);
        }
    }
    let count = rows.iter().find_map(|(.., place)| place.map(|(_, count)| count)).expect("the rows report their place in the table");
    let last_shown = |fixture: &Fixture| {
        rows_of(fixture, list).into_iter().any(|(_, _, rect, place)| place == Some((count - 1, count)) && list_rect.contains_rect(rect)).then_some(())
    };
    assert!(last_shown(&fixture).is_none(), "the table's {count} rows are more than the room the panel gives it shows");
    assert!(wheel_until(&mut fixture, list_rect, last_shown).is_some(), "scrolling the table brings its last row (row {count}) into view");
}

#[trial]
fn a_click_on_an_appearance_row_of_problems_sets_the_windows_contrast_and_density() {
    let (gallery, mut fixture) = problems_in_front();
    // A row's name is whole where its text is cut short to fit the column. The theme's own rows come first; the
    // table's share of the panel shows only the first of them, so the row is wheeled into view.
    let (list, list_rect, _) = list_in_group(&fixture, "Appearances");
    let row = wheel_until(&mut fixture, list_rect, |fixture| {
        let (key, ..) = rows_of(fixture, list).into_iter().find(|(_, name, ..)| name == "Light, High contrast, Comfortable")?;
        fixture.target(key).filter(|target| list_rect.contains_rect(target.rect))
    })
    .expect("wheeling the table brings the theme's High, Comfortable row into view")
    .center();
    fixture.click_at(row).settle();
    let input = gallery.borrow_mut().frame_input();
    assert_eq!(input.root.contrast, ContrastChoice::High, "the window takes the row's contrast");
    assert_eq!(input.root.density, Size::Comfortable, "and its density");
}

#[trial]
fn the_app_axis_follows_the_apps_panel_and_returns_to_all_apps_when_its_section_goes() {
    let tmp = tempfile::tempdir().unwrap();
    let store = || Store::open(&SuiteDir::at(tmp.path()), StoreOptions::new("test 1.0"));
    store().import(LIBRARY_THEME.as_bytes(), false).unwrap();
    let (mut settings_store, report) = SettingsStore::<GallerySettings>::open_with(OpenOptions::new(Location::Memory));
    let mut settings = settings_store.get().clone();
    settings.workspace = "theme".to_owned();
    settings.theme = "mine".to_owned();
    settings_store.set(settings);
    let suite = SuiteClient::new(SuiteWatch::inline(store(), || {}));
    let gallery = Rc::new(RefCell::new(Gallery::new(Catalog::linked(), Persisted::new(settings_store, &report), suite)));
    let mut fixture = app_fixture(Rc::clone(&gallery));
    fixture.room(egui::vec2(1400.0, 900.0)).settle();
    let tab = fixture.by_label("Apps").expect("the Apps tab is in the dock");
    fixture.click(&tab).settle();
    let field = fixture.by_label("App id").expect("the add row has the id field").rect.center();
    fixture.click_at(field);
    fixture.type_text("photocraft").key(egui::Key::Enter, egui::Modifiers::NONE).settle();
    let apps = |gallery: &Gallery| gallery.viewer().theme_apps();
    assert_eq!(apps(&gallery.borrow()).len(), 1, "the id adds its section");
    let select = fixture.by_label("App").expect("the bar has the App select");
    fixture.click(&select).settle();
    let option = fixture.by_label("photocraft").expect("the select offers the app");
    fixture.click(&option).settle();
    assert!(gallery.borrow().viewer().themes.app.is_some(), "the axis names the app");
    let remove = fixture.by_label("Remove photocraft").expect("the Remove button is in the tree");
    fixture.click(&remove).settle();
    assert!(apps(&gallery.borrow()).is_empty(), "the section is gone");
    assert!(gallery.borrow().viewer().themes.app.is_none(), "the axis is back at All apps");
}

/// The theme workspace at 1400x900 over a library in `dir`, showing the saved theme `theme` (empty: the default).
fn theme_workspace(dir: &Path, theme: &str) -> (Rc<RefCell<Gallery>>, Fixture) {
    let (mut settings_store, report) = SettingsStore::<GallerySettings>::open_with(OpenOptions::new(Location::Memory));
    let mut settings = settings_store.get().clone();
    settings.workspace = "theme".to_owned();
    settings.theme = theme.to_owned();
    settings_store.set(settings);
    let suite = SuiteClient::new(SuiteWatch::inline(library_store(dir), || {}));
    let gallery = Rc::new(RefCell::new(Gallery::new(Catalog::linked(), Persisted::new(settings_store, &report), suite)));
    let mut fixture = app_fixture(Rc::clone(&gallery));
    fixture.room(egui::vec2(1400.0, 900.0)).settle();
    (gallery, fixture)
}

fn library_store(dir: &Path) -> Store {
    Store::open(&SuiteDir::at(dir), StoreOptions::new("test 1.0"))
}

/// A built-in in the theme workspace: Duplicate on its read-only notice asks for a name, and OK puts the copy in the
/// library and shows it, editable.
#[trial]
fn duplicate_on_the_read_only_notice_adds_the_named_copy_to_the_library_and_shows_it() {
    let tmp = tempfile::tempdir().unwrap();
    let (gallery, mut fixture) = theme_workspace(tmp.path(), "");
    let duplicate = fixture.by_label("Duplicate…").expect("the built-in's notice offers Duplicate");
    fixture.click(&duplicate).settle();
    let name = fixture.by_label("Name").expect("the name dialog is open");
    fixture.click(&name).key(egui::Key::A, egui::Modifiers::COMMAND).type_text("Night Owl").settle();
    let ok = fixture.by_label("OK").expect("the name dialog has OK");
    fixture.click(&ok).settle();
    let id = ThemeId::parse_user("night-owl").unwrap();
    let gallery = gallery.borrow();
    let viewer = gallery.viewer();
    assert!(viewer.theme_list.get(&id).is_some(), "the library lists the copy");
    assert_eq!(viewer.shown(), &SessionKey::Theme(id.clone()), "the copy is the shown document");
    assert_eq!(viewer.env.theme_id(), &id, "and the root's theme");
    assert!(viewer.themes.sessions.get(&id).is_some_and(|session| !session.is_read_only()), "its session is editable");
    assert!(fixture.by_label("OK").is_none(), "the dialog closed");
}

/// A save over a library file another app rewrote asks Reload, Overwrite, Cancel or Save As…, with the buttons in the
/// order the footer gives their roles on this platform; Cancel leaves the file as the other app wrote it.
#[trial]
fn the_conflict_question_orders_its_buttons_by_role_for_the_platform() {
    let tmp = tempfile::tempdir().unwrap();
    library_store(tmp.path()).import(LIBRARY_THEME.as_bytes(), false).unwrap();
    let (gallery, mut fixture) = theme_workspace(tmp.path(), "mine");
    let id = ThemeId::parse_user("mine").unwrap();
    assert!(gallery.borrow().viewer().themes.sessions.get(&id).is_some_and(|session| !session.is_read_only()), "the theme's file arrived");
    let low = fixture.by_label("Low").expect("the Basics panel is in front");
    fixture.click(&low).settle();

    let mut other = library_store(tmp.path());
    let stamp = other.theme_stamp(&id).unwrap().expect("listed");
    let rewritten = LIBRARY_THEME.replace(r#""name":"Mine""#, r#""name":"Mine, by another app""#);
    other.save_theme(&id, rewritten.as_bytes(), stamp).expect("the other app saves");

    let file = fixture.by_label("File").expect("the theme workspace's bar has the File menu");
    fixture.click(&file).settle();
    let save = fixture.by_label("Save").expect("the File menu offers Save");
    fixture.click(&save).settle();

    let answers = [
        ("Reload", DialogRole::Alternate),
        ("Overwrite", DialogRole::Destructive),
        ("Cancel", DialogRole::Cancel),
        ("Save As…", DialogRole::Alternative),
    ];
    let mut shown: Vec<(f32, &str)> = answers
        .iter()
        .map(|(label, _)| (fixture.by_label(label).unwrap_or_else(|| panic!("the question offers {label}")).rect.center().x, *label))
        .collect();
    shown.sort_by(|a, b| a.0.total_cmp(&b.0));
    let roles = answers.map(|(_, role)| role);
    let windows = os_of(fixture.ctx()) == Os::Windows;
    let expected: Vec<&str> = footer_order(&roles, windows).into_iter().map(|at| answers[at].0).collect();
    assert_eq!(shown.into_iter().map(|(_, label)| label).collect::<Vec<_>>(), expected, "the footer's role order");

    let cancel = fixture.by_label("Cancel").expect("the question offers Cancel");
    fixture.click(&cancel).settle();
    assert!(fixture.by_label("Overwrite").is_none(), "the question closed");
    let on_disk = std::fs::read_to_string(tmp.path().join("library").join("mine.json")).expect("the library file");
    assert!(on_disk.contains("Mine, by another app"), "Cancel wrote nothing");
    assert!(gallery.borrow().viewer().themes.sessions.get(&id).is_some_and(|session| session.is_dirty()), "the draft stays");
}

/// The library theme "mine" open in the theme workspace.
fn mine_workspace() -> (Rc<RefCell<Gallery>>, Fixture, tempfile::TempDir) {
    let tmp = tempfile::tempdir().unwrap();
    library_store(tmp.path()).import(LIBRARY_THEME.as_bytes(), false).unwrap();
    let (gallery, fixture) = theme_workspace(tmp.path(), "mine");
    (gallery, fixture, tmp)
}

fn edited_labels(gallery: &Gallery) -> Vec<String> {
    let viewer = gallery.viewer();
    let entries = viewer.theme_list.select_entries(&viewer.themes.sessions);
    entries.iter().filter(|entry| entry.label().as_str().to_owned().ends_with("(edited)")).map(|entry| entry.label().as_str().to_owned()).collect()
}

#[trial]
fn the_bars_undo_and_redo_step_the_draft_and_the_theme_select_marks_it_edited() {
    let (gallery, mut fixture, _tmp) = mine_workspace();
    let id = ThemeId::parse_user("mine").unwrap();
    let intent = |gallery: &Gallery| gallery.viewer().themes.sessions.get(&id).expect("open").draft().contrast_intent;
    assert!(edited_labels(&gallery.borrow()).is_empty(), "nothing is edited yet");
    let low = fixture.by_label("Low").expect("the Basics panel is in front");
    fixture.click(&low).settle();
    assert_eq!(intent(&gallery.borrow()), ContrastIntent::Low);
    assert_eq!(edited_labels(&gallery.borrow()), ["Mine (edited)"], "the edit marks the theme");
    let undo = fixture.by_label("Undo").expect("the bar has Undo");
    fixture.click(&undo).settle();
    assert_eq!(intent(&gallery.borrow()), ContrastIntent::Standard, "Undo returns the saved value");
    assert!(edited_labels(&gallery.borrow()).is_empty(), "back at the saved state the mark goes");
    let redo = fixture.by_label("Redo").expect("the bar has Redo");
    fixture.click(&redo).settle();
    assert_eq!(intent(&gallery.borrow()), ContrastIntent::Low, "Redo makes the edit again");
    assert_eq!(edited_labels(&gallery.borrow()).len(), 1);
}

#[trial]
fn the_accent_axis_sets_the_preview_accent_and_the_themes_own_restores_it() {
    let (gallery, mut fixture, _tmp) = mine_workspace();
    let scope = |gallery: &Gallery, accent: Option<craft_theme::AccentSeeds>| {
        let viewer = gallery.viewer();
        let session = viewer.themes.sessions.get(viewer.shown()).expect("open");
        let scope = craft_ui::contract::ThemeScope::new().theme(std::sync::Arc::clone(session.shown()));
        match accent {
            Some(seeds) => scope.accent(seeds),
            None => scope.without_accent(),
        }
    };
    assert_eq!(gallery.borrow().viewer().draft_scope(), Some(scope(&gallery.borrow(), None)), "the theme's own accent by default");
    let select = fixture.by_label("Accent").expect("the bar has the Accent axis");
    fixture.click(&select);
    let sample = fixture.by_label("Sample accent").expect("the select offers the sample accent");
    fixture.click(&sample).settle();
    assert_eq!(gallery.borrow().viewer().draft_scope(), Some(scope(&gallery.borrow(), Some(craft_ui_gallery::viewer::SAMPLE_ACCENT))));
    let select = fixture.by_label("Accent").expect("the bar has the Accent axis");
    fixture.click(&select);
    let own = fixture.by_label("Theme's own").expect("the axis offers the theme's own");
    fixture.click(&own).settle();
    assert_eq!(gallery.borrow().viewer().draft_scope(), Some(scope(&gallery.borrow(), None)), "the theme's own restores it");
}

#[trial]
fn a_saved_theme_layout_without_the_newer_panels_loads_with_them() {
    use craft_behavior::dock::{Layout, Node, Workspace as Dock};
    use craft_ui_gallery::viewer::{PanelId, save_layout};
    let old = Dock::new(Layout::new(Some(Node::tabs(vec![PanelId::Preview, PanelId::Basics], 0)), Vec::new()));
    let tmp = tempfile::tempdir().unwrap();
    let (mut settings_store, report) = SettingsStore::<GallerySettings>::open_with(OpenOptions::new(Location::Memory));
    let mut settings = settings_store.get().clone();
    settings.workspace = "theme".to_owned();
    settings.theme_dock = save_layout(&old);
    settings_store.set(settings);
    let suite = SuiteClient::new(SuiteWatch::inline(library_store(tmp.path()), || {}));
    let gallery = Gallery::new(Catalog::linked(), Persisted::new(settings_store, &report), suite);
    let panels = gallery.viewer().theme_dock.layout().panels().into_iter().cloned().collect::<Vec<_>>();
    for panel in [
        PanelId::Preview,
        PanelId::Basics,
        PanelId::Detail,
        PanelId::Changes,
        PanelId::Problems,
        PanelId::Apps,
        PanelId::AppSizes,
        PanelId::Tokens,
        PanelId::Library,
        PanelId::Icons,
        PanelId::AppIcons,
    ] {
        assert!(panels.contains(&panel), "{panel:?} is present");
    }
}

#[trial]
fn the_apps_panel_scrolls_to_the_last_sections_remove_button_and_it_removes_the_section() {
    let apps: String = ["aaa", "bbb"].iter().map(|id| format!(r#""{id}":{{"shape":{{"button_radius":4}}}}"#)).collect::<Vec<_>>().join(",");
    let theme = LIBRARY_THEME.replacen("\"variants\":\"dark\",", &format!("\"variants\":\"dark\",\n\"apps\":{{{apps}}},"), 1);
    let tmp = tempfile::tempdir().unwrap();
    library_store(tmp.path()).import(theme.as_bytes(), false).unwrap();
    let (gallery, mut fixture) = theme_workspace(tmp.path(), "mine");
    let tab = fixture.by_label("Apps").expect("the Apps tab");
    fixture.click(&tab);
    assert_eq!(gallery.borrow().viewer().theme_apps().len(), 2);
    // The dock column is at the end edge; the pointer rests over the Apps panel's body.
    let rect = egui::Rect::from_center_size(egui::pos2(1250.0, 190.0), egui::vec2(200.0, 100.0));
    // The group below the Apps panel starts at its tab strip: a button inside the panel ends above it.
    let below = fixture.by_label("Problems").expect("the next group's tab").rect.min.y;
    let above = fixture.by_label("Apps").expect("the Apps tab").rect.max.y;
    assert!(fixture.by_label("Remove bbb").is_none_or(|node| node.rect.max.y >= below), "the last Remove starts out of reach");
    fixture.frame(vec![pointer::moved(rect.center())]);
    fixture.frame(vec![pointer::wheel(-300.0)]).settle();
    let remove = fixture
        .by_label("Remove bbb")
        .filter(|node| node.rect.min.y > above && node.rect.max.y < below)
        .expect("the wheel brings the last Remove button into view");
    fixture.click(&remove).settle();
    assert_eq!(gallery.borrow().viewer().theme_apps().len(), 1, "the click removed the section");
}

/// At 1280 wide, every member of the options bar shows whole: as wide as in a roomy window, inside the window, above
/// the dock, and apart from its neighbours.
#[trial]
fn every_bar_member_is_shown_whole_at_1280() {
    const LABELS: [&str; 13] = [
        "Theme",
        "Light",
        "Dark",
        "System",
        "More appearance settings",
        "Undo",
        "Redo",
        "File",
        "App",
        "Accent",
        "Shell mode",
        "Show edits in the editor too",
        "Components",
    ];
    let (_gallery, mut fixture, _tmp) = mine_workspace();
    let members = |fixture: &Fixture| -> Vec<egui::Rect> {
        LABELS.iter().map(|label| fixture.by_label(label).unwrap_or_else(|| panic!("{label} is in the tree")).rect).collect()
    };
    fixture.room(egui::vec2(3000.0, 800.0)).settle();
    let natural = members(&fixture);
    fixture.room(egui::vec2(1280.0, 800.0)).settle();
    let shown = members(&fixture);
    let dock_top = fixture.by_label("Basics").expect("the dock's first tab").rect.min.y;
    for ((label, rect), natural) in LABELS.iter().zip(&shown).zip(&natural) {
        assert!(rect.width() >= natural.width() - 0.5, "{label} is narrowed: {rect:?} of {natural:?}");
        assert!(rect.min.x >= 0.0 && rect.max.x <= 1280.0, "{label} is inside the window: {rect:?}");
        assert!(rect.max.y <= dock_top, "{label} sits above the dock: {rect:?}");
    }
    for (i, (a, ra)) in LABELS.iter().zip(&shown).enumerate() {
        for (b, rb) in LABELS.iter().zip(&shown).skip(i + 1) {
            assert!(!ra.intersects(*rb), "{a} and {b} overlap: {ra:?} {rb:?}");
        }
    }
}

const PACK: &str = r#"{"schema":"craft-icon-pack","schema_version":1,"id":"rounded","version":1,"icons":{"close":"<svg/>"}}"#;
const APP_ICONS: &str =
    r#"{"schema":"craft-app-icons","schema_version":1,"id":"aurora","version":1,"apps":{"photocraft":{"master":{"svg":"<svg/>"}}}}"#;

/// A library with the dark-only theme "mine" naming the pack "rounded" and chosen for the suite's dark slot, the theme
/// "spare" for both modes, the pack and an app-icon set; the theme workspace over it with the Library tab in front.
fn library_panel(dir: &Path) -> (Rc<RefCell<Gallery>>, Fixture) {
    let mut store = library_store(dir);
    store.import_icon_pack(PACK.as_bytes(), false).unwrap();
    store.import_app_icons(APP_ICONS.as_bytes(), false).unwrap();
    let mine = LIBRARY_THEME.replacen("\"variants\":\"dark\",", "\"variants\":\"dark\",\"icon_pack\":\"rounded\",", 1);
    store.import(mine.as_bytes(), false).unwrap();
    let spare = LIBRARY_THEME
        .replace("\"id\":\"mine\"", "\"id\":\"spare\"")
        .replace("\"name\":\"Mine\"", "\"name\":\"Spare\"")
        .replace("\"variants\":\"dark\"", "\"variants\":\"both\"");
    store.import(spare.as_bytes(), false).unwrap();
    let base = store.accepted().clone();
    store.update(&base, craft_theme_store::SelectionChange::theme_dark(ThemeId::parse_user("mine").unwrap())).unwrap();
    std::fs::write(dir.join("library").join("broken.json"), "{ not json").unwrap();
    let (gallery, mut fixture) = theme_workspace(dir, "mine");
    let tab = fixture.by_label("Library").expect("the Library tab");
    fixture.click(&tab).settle();
    (gallery, fixture)
}

/// The node `label` names, after the wheel has brought it into the Library panel's body: between the tab strip and the
/// next group's tab strip.
fn reach(fixture: &mut Fixture, label: &str) -> NodeKey {
    let above = fixture.by_label("Library").expect("the Library tab").rect;
    let below = fixture.by_label("Tokens").expect("the next group's tab").rect.min.y;
    fixture.frame(vec![pointer::moved(egui::pos2(above.center().x, above.max.y + 60.0))]);
    for _ in 0..12 {
        if let Some(node) = fixture.by_label(label).filter(|node| node.rect.min.y > above.max.y && node.rect.max.y < below) {
            return node.node;
        }
        fixture.frame(vec![pointer::wheel(-120.0)]).settle();
    }
    panic!("{label} did not come into reach");
}

fn click_label(fixture: &mut Fixture, label: &str) {
    let node = reach(fixture, label);
    let target = fixture.target(node).unwrap();
    fixture.click(&target).settle();
}

/// The Library panel lists a theme, a pack and an app-icon set of the suite folder, and the suite's own as in use.
#[trial]
fn the_library_panel_lists_the_themes_the_pack_and_the_app_icon_set() {
    let tmp = tempfile::tempdir().unwrap();
    let (_gallery, mut fixture) = library_panel(tmp.path());
    for label in ["Open Spare", "Delete Spare", "Delete rounded", "Delete aurora"] {
        reach(&mut fixture, label);
    }
}

/// Delete asks first; Cancel deletes nothing. Confirming the delete of a pack a suite theme names shows the store's
/// reason at its row and keeps the pack; confirming the delete of an unused theme removes it from the list.
#[trial]
fn delete_is_confirmed_and_refused_while_the_suite_uses_the_file() {
    let tmp = tempfile::tempdir().unwrap();
    let (gallery, mut fixture) = library_panel(tmp.path());
    let spare = ThemeId::parse_user("spare").unwrap();
    click_label(&mut fixture, "Delete Spare");
    let cancel = fixture.by_label("Cancel").expect("the delete question has Cancel");
    fixture.click(&cancel).settle();
    assert!(gallery.borrow().viewer().theme_list.get(&spare).is_some(), "Cancel deleted nothing");

    click_label(&mut fixture, "Delete rounded");
    let delete = fixture.by_label("Delete").expect("the delete question has Delete");
    fixture.click(&delete).settle();
    fixture.settle();
    let reason =
        craft_theme_store::StoreError::InUse(craft_theme_store::FileId::IconPack(craft_theme::IconPackId::parse("rounded").unwrap())).to_string();
    reach(&mut fixture, &reason);
    assert!(tmp.path().join("icons").join("rounded.json").exists(), "the pack stays");

    click_label(&mut fixture, "Delete Spare");
    let delete = fixture.by_label("Delete").expect("the delete question has Delete");
    fixture.click(&delete).settle();
    fixture.settle();
    assert!(gallery.borrow().viewer().theme_list.get(&spare).is_none(), "the theme left the list");
    assert!(fixture.by_label("Open Spare").is_none());
}

/// The suite selection's light and dark themes as `selection.json` holds them.
fn suite_slots(dir: &Path) -> [Option<String>; 2] {
    let text = std::fs::read_to_string(dir.join("selection.json")).expect("selection.json");
    let value: serde_json::Value = serde_json::from_str(&text).unwrap();
    ["light", "dark"].map(|mode| value["suite"]["theme"][mode].as_str().map(str::to_owned))
}

/// Use in apps sets the suite's slots the theme has modes for.
#[trial]
fn use_in_apps_changes_the_suite_selection_slots_of_the_themes_modes() {
    let tmp = tempfile::tempdir().unwrap();
    let (_gallery, mut fixture) = library_panel(tmp.path());
    click_label(&mut fixture, "Use Spare in apps");
    fixture.settle();
    let chosen = suite_slots(tmp.path());
    assert_eq!(chosen, [Some("spare".to_owned()), Some("spare".to_owned())], "both modes");
    click_label(&mut fixture, "Use Mine in apps");
    fixture.settle();
    let chosen = suite_slots(tmp.path());
    assert_eq!(chosen, [Some("spare".to_owned()), Some("mine".to_owned())], "a dark-only theme sets the dark slot");
}

/// Open shows the library theme as the document.
#[trial]
fn open_in_the_library_panel_shows_the_theme_s_session() {
    let tmp = tempfile::tempdir().unwrap();
    let (gallery, mut fixture) = library_panel(tmp.path());
    click_label(&mut fixture, "Open Spare");
    fixture.settle();
    let spare = ThemeId::parse_user("spare").unwrap();
    let gallery = gallery.borrow();
    assert_eq!(gallery.viewer().shown(), &SessionKey::Theme(spare.clone()));
    assert!(gallery.viewer().themes.sessions.get(&spare).is_some_and(|session| !session.is_read_only()));
}

/// A damaged library file shows under File problems with its path.
#[trial]
fn a_damaged_library_file_shows_its_path_under_file_problems() {
    let tmp = tempfile::tempdir().unwrap();
    let (_gallery, mut fixture) = library_panel(tmp.path());
    reach(&mut fixture, "Delete aurora");
    let found = (0..40).any(|_| {
        fixture.frame(vec![pointer::wheel(-120.0)]).settle();
        fixture.tree().keys().into_iter().any(|key| fixture.tree().name_of(key).is_some_and(|name| name.contains("broken.json")))
    });
    assert!(found, "the problem names its file");
}

const ROUNDED_PACK: &str = r#"{"schema":"craft-icon-pack","schema_version":1,"id":"rounded","name":"Rounded","icons":{"close":"<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 24 24\"><rect x=\"4\" y=\"4\" width=\"16\" height=\"16\"/></svg>"}}"#;

/// Basics' Icons select offers the library's packs by name; picking one names it in the draft, and the session takes
/// the pack as its pack draft. Then, once the pick's animations end, idle frames over the edited theme run no view and
/// derive nothing (the command states, the draft's packs, the shown packs), the session's status keeps its revision,
/// and the root keeps its packs.
#[trial]
fn the_basics_icons_select_lists_a_library_pack_and_idle_frames_do_no_pack_work() {
    let tmp = tempfile::tempdir().unwrap();
    library_store(tmp.path()).import_icon_pack(ROUNDED_PACK.as_bytes(), false).unwrap();
    library_store(tmp.path()).import(LIBRARY_THEME.as_bytes(), false).unwrap();
    let (gallery, mut fixture) = theme_workspace(tmp.path(), "mine");
    let id = ThemeId::parse_user("mine").unwrap();
    // The Icons panel's tab has the select's name too.
    let icons_select = |fixture: &Fixture| {
        fixture
            .by_role(Role::COMBO_BOX)
            .into_iter()
            .find(|select| fixture.tree().name_of(select.node) == Some("Icons"))
            .expect("Basics has the Icons select")
    };
    // The select is below the fold of the Basics panel's scroll.
    let select = icons_select(&fixture);
    fixture.access(AccessActionKind::ScrollIntoView, &select).settle();
    let select = icons_select(&fixture);
    fixture.click(&select).settle();
    let option = fixture.by_label("Rounded").expect("the select offers the library pack");
    fixture.click(&option).settle();
    let rounded = craft_theme::IconPackId::parse_user("rounded").unwrap();
    {
        let gallery = gallery.borrow();
        let session = gallery.viewer().themes.sessions.get(&id).expect("the theme's session");
        assert_eq!(session.draft().icon_pack.as_ref(), Some(&rounded), "the draft names the pack");
        assert_eq!(session.pack().as_ref().map(|pack| pack.id.clone()), Some(rounded), "the session holds the pack draft");
        assert!(!session.is_pack_dirty(), "the pack draft is the library's pack");
    }

    // The popup's exit fade and the field's press tween end before the frames are idle.
    for _ in 0..30 {
        if !fixture.repaint_requested() {
            break;
        }
        fixture.idle(1);
    }
    let held = Arc::clone(gallery.borrow().viewer().env.loaded_icon_packs());
    let status = |gallery: &Gallery| gallery.viewer().themes.sessions.get(&id).expect("the theme's session").status().revision();
    let before = status(&gallery.borrow());
    assert!(
        gallery.borrow().viewer().themes.sessions.get(&id).is_some_and(|session| session.is_dirty() && session.can_undo()),
        "the pick is an edit"
    );
    for _ in 0..2 {
        fixture.idle(1);
        let ran: Vec<_> = last_frame_memo_runs(fixture.ctx()).into_iter().filter(|(_, _, run)| *run == MemoRun::Ran).map(|(name, ..)| name).collect();
        assert!(ran.is_empty(), "an idle frame runs no view: {ran:?}");
        // The command states, the draft's packs and the shown sets follow what they read; none is derived again.
        let built = last_frame_derived_builds(fixture.ctx());
        assert!(built.is_empty(), "an idle frame derives nothing: {built:?}");
        assert!(Arc::ptr_eq(gallery.borrow().viewer().env.loaded_icon_packs(), &held), "the root keeps its packs");
    }
    assert_eq!(status(&gallery.borrow()), before, "idle frames leave the session's status");
}

const AURORA_SET: &str = r#"{"schema":"craft-app-icons","schema_version":1,"id":"aurora-icons","name":"Aurora app icons","apps":{"photocraft":{"master":{"svg":"<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 64 64\"><rect width=\"64\" height=\"64\"/></svg>"}}}}"#;

/// Basics' App icons select offers the library's app-icon sets by name; picking one names it in the draft, and the
/// session takes the set as its set draft. Once the frames settle, idle frames run no view.
#[trial]
fn the_basics_app_icons_select_lists_a_library_set_and_idle_frames_do_no_work() {
    let tmp = tempfile::tempdir().unwrap();
    library_store(tmp.path()).import_app_icons(AURORA_SET.as_bytes(), false).unwrap();
    library_store(tmp.path()).import(LIBRARY_THEME.as_bytes(), false).unwrap();
    let (gallery, mut fixture) = theme_workspace(tmp.path(), "mine");
    let id = ThemeId::parse_user("mine").unwrap();
    // The panel's tab carries the select's name.
    let app_icons_select =
        |fixture: &Fixture| fixture.by_role(Role::COMBO_BOX).into_iter().find(|select| fixture.tree().name_of(select.node) == Some("App icons"));
    let select = app_icons_select(&fixture).expect("Basics has the App icons select");
    // The select is below the fold of the Basics panel's scroll.
    fixture.access(AccessActionKind::ScrollIntoView, &select).settle();
    let select = app_icons_select(&fixture).expect("Basics has the App icons select");
    fixture.click(&select).settle();
    let option = fixture.by_label("Aurora app icons").expect("the select offers the library set");
    fixture.click(&option).settle();
    let aurora = craft_theme::AppIconSetId::parse_user("aurora-icons").unwrap();
    {
        let gallery = gallery.borrow();
        let session = gallery.viewer().themes.sessions.get(&id).expect("the theme's session");
        assert_eq!(session.draft().app_icons.as_ref(), Some(&aurora), "the draft names the set");
        assert_eq!(session.app_icons().as_ref().map(|set| set.id.clone()), Some(aurora), "the session holds the set draft");
        assert!(!session.is_app_icons_dirty(), "the set draft is the library's set");
    }

    let ran = |fixture: &Fixture| {
        craft_ui::testing::last_frame_memo_runs(fixture.ctx())
            .into_iter()
            .filter(|(_, _, run)| *run == craft_ui::testing::MemoRun::Ran)
            .map(|(ty, _, _)| ty)
            .collect::<Vec<_>>()
    };
    assert!(finish_jobs(fixture.ctx(), Duration::from_secs(10)), "the draft's jobs finish");
    let mut frames = 0;
    while fixture.repaint_requested() {
        assert!(frames < 30, "the frames settle within half a second: the last frame ran {:?}", ran(&fixture));
        fixture.frame(Vec::new());
        frames += 1;
    }
    for _ in 0..2 {
        fixture.idle(1);
        assert!(ran(&fixture).is_empty(), "an idle frame ran {:?}", ran(&fixture));
    }
}
