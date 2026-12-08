//! The theme workspace's input: a dropped `sizes.json` becomes the app layer the window resolves with and the one the
//! theme panels explain, in one step; an edit in the Basics panel reaches the open session and undoes from the shell.

use crate::menus::menu_item;
use craft_behavior::Mixed;
use craft_host::target::Os;
use craft_settings::{Location, OpenOptions, SettingsStore};
use craft_theme::{AppSizes, Radius, ThemeId};
use craft_theme_editor::{RoleUses, SessionKey};
use craft_theme_store::{Store, StoreOptions, SuiteClient, SuiteDir, SuiteWatch};
use craft_ui::runtime::access::Role;
use craft_ui::runtime::pending::finish_jobs;
use craft_ui::runtime::windows::os_of;
use craft_ui::sections::DialogRole;
use craft_ui::shell::app::ShellApp;
use craft_ui::testing::access::NodeKey;
use craft_ui::testing::focus::AccessActionKind;
use craft_ui::testing::internals::footer_order;
use craft_ui::testing::{Fixture, Frames, app_fixture, last_frame_derived_builds, pointer, trial};
use craft_ui_gallery::chrome::{Gallery, Persisted};
use craft_ui_gallery::viewer::{Catalog, GallerySettings};
use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;
use std::time::Duration;

const SIZES: &str = r#"{ "all": { "size.control.md": 40 } }"#;

#[trial]
fn a_dropped_sizes_file_reaches_the_window_and_the_explanation_together() {
    let (mut store, report) = SettingsStore::<GallerySettings>::open_with(OpenOptions::new(Location::Memory));
    let mut settings = store.get().clone();
    settings.workspace = "developer".to_owned();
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
    let explained = |frames: &Frames| {
        last_frame_derived_builds(&frames.ctx).into_iter().filter(|(id, _)| format!("{id:?}").contains("craft-theme-editor.explained")).count()
    };
    frames.frame(vec![pointer::moved(over)], show);
    let mut built = explained(&frames);
    frames.idle(1, show);
    built += explained(&frames);
    let layer = AppSizes::parse(SIZES.as_bytes()).expect("the layer parses");
    assert_eq!(*gallery.borrow_mut().frame_input().root.sizes, layer, "the window resolves with the dropped layer");
    assert!(built > 0, "the panels explain the theme with it in the frames the layer arrives in");
    frames.frame(Vec::new(), show);
    assert!(last_frame_derived_builds(&frames.ctx).is_empty(), "and nothing builds again once it has");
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
    let buttons = |gallery: &Gallery| {
        let session = gallery.viewer().themes.sessions.get(&id).expect("the library theme is open");
        assert!(!session.is_read_only(), "its file arrived");
        session.draft().shape.and_then(|shape| shape.button_radius)
    };
    assert_eq!(buttons(&gallery.borrow()), None, "the theme leaves the buttons' radius to the density");

    // The density's buttons are full, so the toggle turns Full off and the draft names a radius.
    let full = fixture.by_label("Full").expect("the Basics panel's Buttons row is in front");
    assert_eq!(fixture.tree().toggled_of(full.node), Some(Mixed::Same(true)));
    fixture.click(&full).settle();
    assert!(buttons(&gallery.borrow()).is_some_and(|radius| radius < Radius::Full.px()), "the edit reached the session");
    let full = fixture.by_label("Full").expect("the Basics panel shows");
    assert_eq!(fixture.tree().toggled_of(full.node), Some(Mixed::Same(false)), "the field shows the new value");

    fixture.key(egui::Key::Z, egui::Modifiers::COMMAND).settle();
    assert_eq!(buttons(&gallery.borrow()), None, "Cmd+Z restores it");
    let full = fixture.by_label("Full").expect("the Basics panel shows");
    assert_eq!(fixture.tree().toggled_of(full.node), Some(Mixed::Same(true)), "and the field shows it");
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
    let tab = fixture.by_label("Issues").expect("the Issues tab is in the dock");
    fixture.click(&tab);
    // The table's rows come from the contrast job, which runs on the host's lanes.
    assert!(finish_jobs(fixture.ctx(), Duration::from_secs(10)), "the contrast job finishes");
    fixture.settle();
    (gallery, fixture)
}

/// No name or label in the theme workspace (the status bar and every panel row) holds a symbol Inter lacks: codes show
/// as catalog icons with words, so no glyph falls back to another face.
#[trial]
fn no_name_in_the_theme_workspace_holds_a_symbol_glyph() {
    let (_gallery, fixture) = problems_in_front();
    let tree = fixture.tree();
    let symbol = |c: char| {
        matches!(c, '\u{2190}'..='\u{21FF}' if c != '\u{2192}')
            || matches!(c, '\u{2200}'..='\u{22FF}' | '\u{2600}'..='\u{27BF}' | '\u{25A0}'..='\u{25FF}')
    };
    let bad: Vec<&str> = tree.keys().into_iter().filter_map(|key| tree.name_of(key)).filter(|name| name.chars().any(symbol)).collect();
    assert!(bad.is_empty(), "names with symbol glyphs: {bad:?}");
    assert!(
        tree.keys().into_iter().filter_map(|key| tree.name_of(key)).all(|name| name != "Appearances"),
        "the Issues panel has no appearances table"
    );
    assert!(fixture.by_label("All apps").is_some(), "the status bar items show");
}

/// The theme workspace at 1400x900 over a library in `dir`, showing the saved theme `theme` (empty: the default).
fn theme_workspace(dir: &Path, theme: &str) -> (Rc<RefCell<Gallery>>, Fixture) {
    workspace_with(dir, theme, "theme", &[])
}

/// The workspace named `workspace` over a library in `dir`, showing the saved theme `theme`, with `extra` panels as
/// tabs of the Basics panel's group in the theme workspace's layout (the panels the default layout does not open).
pub(crate) fn workspace_with(
    dir: &Path,
    theme: &str,
    workspace: &str,
    extra: &[craft_ui_gallery::viewer::PanelId],
) -> (Rc<RefCell<Gallery>>, Fixture) {
    let (gallery, mut fixture) = workspace_unshown(dir, theme, workspace, extra);
    fixture.room(egui::vec2(1400.0, 900.0)).settle();
    (gallery, fixture)
}

/// [`workspace_with`] before its first frame, for callers that set the fixture up (paint recording) first.
pub(crate) fn workspace_unshown(
    dir: &Path,
    theme: &str,
    workspace: &str,
    extra: &[craft_ui_gallery::viewer::PanelId],
) -> (Rc<RefCell<Gallery>>, Fixture) {
    use craft_ui_gallery::viewer::{PanelId, default_theme, save_layout};
    let (mut settings_store, report) = SettingsStore::<GallerySettings>::open_with(OpenOptions::new(Location::Memory));
    let mut settings = settings_store.get().clone();
    settings.workspace = workspace.to_owned();
    settings.theme = theme.to_owned();
    let mut dock = default_theme();
    for panel in extra {
        let _ = dock.set_visible(panel.clone(), true, Some(PanelId::Basics), false, PanelId::permissions);
    }
    settings.theme_dock = save_layout(&dock);
    settings_store.set(settings);
    let suite = SuiteClient::new(SuiteWatch::inline(library_store(dir), || {}));
    let gallery = Rc::new(RefCell::new(Gallery::new(Catalog::linked(), Persisted::new(settings_store, &report), suite)));
    (Rc::clone(&gallery), app_fixture(gallery))
}

pub(crate) fn library_store(dir: &Path) -> Store {
    Store::open(&SuiteDir::at(dir), StoreOptions::new("test 1.0"))
}

/// A built-in in the theme workspace: Save a Copy on its read-only notice asks for a name, and OK puts the copy in the
/// library and shows it, editable; Basics stays open in front.
#[trial]
fn save_a_copy_on_the_read_only_notice_adds_the_named_copy_to_the_library_and_shows_it() {
    let tmp = tempfile::tempdir().unwrap();
    let (gallery, mut fixture) = theme_workspace(tmp.path(), "");
    let duplicate = fixture.by_label("Save a Copy…").expect("the built-in's notice offers Save a Copy");
    fixture.click(&duplicate).settle();
    let name = fixture.by_label("Name").expect("the name dialog is open");
    fixture.click(&name).key(egui::Key::A, egui::Modifiers::COMMAND).type_text("Night Owl").settle();
    let ok = fixture.by_label("OK").expect("the name dialog has OK");
    fixture.click(&ok).settle();
    let id = ThemeId::parse_user("night-owl").unwrap();
    assert!(basics_in_front(&gallery), "Basics stays open in front");
    let gallery = gallery.borrow();
    let viewer = gallery.viewer();
    assert!(viewer.theme_list.get(&id).is_some(), "the library lists the copy");
    assert_eq!(viewer.shown(), &SessionKey::Theme(id.clone()), "the copy is the shown document");
    assert_eq!(viewer.env.theme_id(), &id, "and the root's theme");
    assert!(viewer.themes.sessions.get(&id).is_some_and(|session| !session.is_read_only()), "its session is editable");
    assert!(fixture.by_label("OK").is_none(), "the dialog closed");
}

/// Whether the theme workspace's Basics panel is the front tab of its group.
fn basics_in_front(gallery: &Rc<RefCell<Gallery>>) -> bool {
    use craft_behavior::dock::PanelState;
    use craft_ui_gallery::viewer::PanelId;
    gallery.borrow().viewer().theme_dock.layout().panel_state(&PanelId::Basics) == PanelState::Front
}

/// A save that merges another writer's settings keeps this window's own state (its workspace and dock layout, its
/// preview, its document tabs) and takes the shared recent documents; the window's state goes back to the file.
#[trial]
fn a_merged_settings_save_keeps_the_window_state_and_takes_the_recent_documents() {
    use craft_ui_gallery::viewer::{PanelId, default_theme, save_layout};
    let tmp = tempfile::tempdir().unwrap();
    let both = LIBRARY_THEME.replace("\"variants\":\"dark\"", "\"variants\":\"both\"");
    library_store(tmp.path()).import(both.as_bytes(), false).unwrap();
    let folder = tmp.path().join("settings");
    let open = || SettingsStore::<GallerySettings>::open_with(OpenOptions::new(Location::Dir(folder.clone())).debounce(Duration::ZERO));
    let (mut ours, report) = open();
    let mut settings = ours.get().clone();
    settings.workspace = "theme".to_owned();
    settings.theme = "mine".to_owned();
    settings.preview_modes = "dark".to_owned();
    settings.recent = vec!["mine".to_owned()];
    ours.set(settings);
    ours.flush().unwrap();
    let suite = SuiteClient::new(SuiteWatch::inline(library_store(tmp.path()), || {}));
    let gallery = Rc::new(RefCell::new(Gallery::new(Catalog::linked(), Persisted::new(ours, &report), suite)));
    let mut fixture = app_fixture(Rc::clone(&gallery));
    fixture.room(egui::vec2(1400.0, 900.0)).settle();
    assert!(basics_in_front(&gallery), "Basics starts in front");

    // Another writer closes Basics, switches to the components workspace and opens a theme.
    let (mut theirs, _) = open();
    let mut settings = theirs.get().clone();
    let mut dock = default_theme();
    let _ = dock.set_visible(PanelId::Basics, false, None, false, PanelId::permissions);
    settings.theme_dock = save_layout(&dock);
    settings.workspace = "components".to_owned();
    settings.open = vec!["other".to_owned()];
    settings.recent = vec!["other".to_owned(), "mine".to_owned()];
    theirs.set(settings);
    theirs.flush().unwrap();

    // This window changes its preview to light: its next save merges the other writer's file.
    fixture.key(egui::Key::Num1, egui::Modifiers::COMMAND | egui::Modifiers::ALT).settle();
    fixture.settle();
    let other = SessionKey::Theme(ThemeId::parse("other").unwrap());
    {
        let gallery = gallery.borrow();
        let viewer = gallery.viewer();
        assert!(viewer.recent.contains(&other), "the merge took the other writer's recent documents");
        assert!(viewer.workspace.is_theme(), "the window keeps its workspace");
        assert_eq!(viewer.shown(), &SessionKey::Theme(ThemeId::parse_user("mine").unwrap()), "and its shown document");
        assert_eq!(viewer.open_documents(), [SessionKey::Theme(ThemeId::parse_user("mine").unwrap())], "and its document tabs");
    }
    assert!(basics_in_front(&gallery), "the window keeps its dock layout");

    let _ = gallery.borrow_mut().close_requested();
    let (written, _) = open();
    let written = written.get();
    assert_eq!(written.workspace, "theme", "the window's workspace goes back to the file");
    assert_eq!(written.preview_modes, "light", "with its preview");
    assert_eq!(written.open, ["mine"], "and its document tabs");
    let layout = craft_ui_gallery::viewer::load_layout(&written.theme_dock, craft_ui_gallery::viewer::Workspace::Theme, &Catalog::linked());
    assert_eq!(layout.layout().panel_state(&PanelId::Basics), craft_behavior::dock::PanelState::Front, "and its dock layout");
    assert_eq!(written.recent, ["other", "mine"], "beside the shared recent documents");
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
    let full = fixture.by_label("Full").expect("the Basics panel is in front");
    fixture.click(&full).settle();

    let mut other = library_store(tmp.path());
    let stamp = other.theme_stamp(&id).unwrap().expect("listed");
    let rewritten = LIBRARY_THEME.replace(r#""name":"Mine""#, r#""name":"Mine, by another app""#);
    other.save_theme(&id, rewritten.as_bytes(), stamp).expect("the other app saves");

    for name in ["File", "Save"] {
        let item = menu_item(&fixture, name);
        fixture.click(&item).settle();
    }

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

/// The library theme "mine" open in the workspace named `workspace`.
fn mine_in(workspace: &str) -> (Rc<RefCell<Gallery>>, Fixture, tempfile::TempDir) {
    let tmp = tempfile::tempdir().unwrap();
    library_store(tmp.path()).import(LIBRARY_THEME.as_bytes(), false).unwrap();
    let (gallery, fixture) = workspace_with(tmp.path(), "mine", workspace, &[]);
    (gallery, fixture, tmp)
}

fn edited_labels(gallery: &Gallery) -> Vec<String> {
    let viewer = gallery.viewer();
    let entries = viewer.theme_list.select_entries(&viewer.themes.sessions);
    entries.iter().filter(|entry| entry.label().as_str().to_owned().ends_with("(edited)")).map(|entry| entry.label().as_str().to_owned()).collect()
}

#[trial]
fn edit_menu_undo_and_redo_step_the_draft_and_the_theme_select_marks_it_edited() {
    let (gallery, mut fixture, _tmp) = mine_workspace();
    let id = ThemeId::parse_user("mine").unwrap();
    let buttons_set =
        |gallery: &Gallery| gallery.viewer().themes.sessions.get(&id).expect("open").draft().shape.and_then(|shape| shape.button_radius).is_some();
    assert!(edited_labels(&gallery.borrow()).is_empty(), "nothing is edited yet");
    let full = fixture.by_label("Full").expect("the Basics panel is in front");
    fixture.click(&full).settle();
    assert!(buttons_set(&gallery.borrow()));
    assert_eq!(edited_labels(&gallery.borrow()), ["Mine (edited)"], "the edit marks the theme");
    for name in ["Edit", "Undo"] {
        let item = menu_item(&fixture, name);
        fixture.click(&item).settle();
    }
    assert!(!buttons_set(&gallery.borrow()), "Undo returns the saved value");
    assert!(edited_labels(&gallery.borrow()).is_empty(), "back at the saved state the mark goes");
    for name in ["Edit", "Redo"] {
        let item = menu_item(&fixture, name);
        fixture.click(&item).settle();
    }
    assert!(buttons_set(&gallery.borrow()), "Redo makes the edit again");
    assert_eq!(edited_labels(&gallery.borrow()).len(), 1);
}

/// With Show Uses on, Cmd+Z of an edit, which the shell applies before the dock shows, runs one pass and builds
/// no uses: the panels read the sides' traces before the sides show, and a value edit changes the records' colours and
/// boxes but not their traces.
#[trial]
fn an_undo_in_a_traced_preview_runs_one_pass_and_builds_no_uses() {
    let (_gallery, mut fixture, _tmp) = mine_workspace();
    let uses = fixture.by_label("Show Uses").expect("the context bar's Show Uses");
    fixture.click(&uses).settle();
    let full = fixture.by_label("Full").expect("the Basics panel's Buttons row");
    fixture.click(&full).settle();
    fixture.key(egui::Key::Z, egui::Modifiers::COMMAND);
    let built: Vec<_> = last_frame_derived_builds(fixture.ctx()).into_iter().filter(|(id, _)| *id == RoleUses::derived_id()).collect();
    assert_eq!(fixture.passes(), 1, "the undo frame runs one pass");
    assert!(built.is_empty(), "the undo builds no uses: {built:?}");
}

/// The developer bar's Accent axis reaches the scope of the preview's document row, which every side resolves under.
#[trial]
fn the_accent_axis_sets_the_preview_accent_and_the_themes_own_restores_it() {
    let (gallery, mut fixture, _tmp) = mine_in("developer");
    let scope = |gallery: &Gallery, accent: Option<craft_theme::AccentSeeds>| {
        let viewer = gallery.viewer();
        let session = viewer.themes.sessions.get(viewer.shown()).expect("open");
        let scope = craft_ui::contract::ThemeScope::new().theme(std::sync::Arc::clone(session.shown()));
        match accent {
            Some(seeds) => scope.accent(seeds),
            None => scope.without_accent(),
        }
    };
    assert_eq!(gallery.borrow().viewer().preview_rows().0.scope, scope(&gallery.borrow(), None), "the theme's own accent by default");
    let select = fixture.by_label("Accent").expect("the bar has the Accent axis");
    fixture.click(&select);
    let sample = fixture.by_label("Sample accent").expect("the select offers the sample accent");
    fixture.click(&sample).settle();
    assert_eq!(gallery.borrow().viewer().preview_rows().0.scope, scope(&gallery.borrow(), Some(craft_ui_gallery::viewer::SAMPLE_ACCENT)));
    let select = fixture.by_label("Accent").expect("the bar has the Accent axis");
    fixture.click(&select);
    let own = fixture.by_label("Theme's own").expect("the axis offers the theme's own");
    fixture.click(&own).settle();
    assert_eq!(gallery.borrow().viewer().preview_rows().0.scope, scope(&gallery.borrow(), None), "the theme's own restores it");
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
    for panel in [PanelId::Preview, PanelId::Basics, PanelId::Roles, PanelId::Icons, PanelId::AppIcons, PanelId::Inspector] {
        assert!(panels.contains(&panel), "{panel:?} is present");
    }
    // The bottom group's anchor is not in the old layout, so Issues and Changes wait among the hidden panels, which
    // Window opens.
    let hidden = gallery.viewer().theme_dock.hidden().iter().map(|(panel, _)| panel.clone()).collect::<Vec<_>>();
    for panel in [PanelId::Problems, PanelId::Changes] {
        assert!(panels.contains(&panel) || hidden.contains(&panel), "{panel:?} is present or hidden");
    }
}

/// At 1280 wide, every member of the options bar shows whole: as wide as in a roomy window, inside the window, above
/// the dock, and apart from its neighbours.
#[trial]
fn every_bar_member_is_shown_whole_at_1280() {
    const LABELS: [&str; 10] = [
        "Theme",
        "Light",
        "Dark",
        "System",
        "More appearance settings",
        "App",
        "Accent",
        "Shell mode",
        "Preview Current Theme in ThemeCraft",
        "Components",
    ];
    let (_gallery, mut fixture, _tmp) = mine_in("developer");
    let members = |fixture: &Fixture| -> Vec<egui::Rect> {
        LABELS.iter().map(|label| fixture.by_label(label).unwrap_or_else(|| panic!("{label} is in the tree")).rect).collect()
    };
    fixture.room(egui::vec2(3000.0, 800.0)).settle();
    let natural = members(&fixture);
    fixture.room(egui::vec2(1280.0, 800.0)).settle();
    let shown = members(&fixture);
    let dock_top = fixture.by_label("Roles").expect("the dock's first tab").rect.min.y;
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
    store
        .update(&base, craft_theme_store::Scope::Suite, craft_theme_store::SelectionChange::theme_dark(ThemeId::parse_user("mine").unwrap()))
        .unwrap();
    std::fs::write(dir.join("library").join("broken.json"), "{ not json").unwrap();
    let (gallery, mut fixture) = workspace_with(dir, "mine", "theme", &[craft_ui_gallery::viewer::PanelId::Library]);
    let tab = fixture.by_label("Library").expect("the Library tab");
    fixture.click(&tab).settle();
    (gallery, fixture)
}

/// The node `label` names, after the wheel has brought it into the Library panel's body: between the tab strip and the
/// status bar.
fn reach(fixture: &mut Fixture, label: &str) -> NodeKey {
    let above = fixture.by_label("Library").expect("the Library tab").rect;
    let below = fixture.by_label("All apps").expect("the status bar's scope item").rect.min.y;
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

/// The Library panel drilled into the level `title` ("Themes", "Icon sets" or "App-icon sets"): Back to the tiles
/// first when a level is open, then the tile.
fn drill_into(fixture: &mut Fixture, title: &str) {
    if let Some(back) = fixture.by_label("Back") {
        fixture.click(&back).settle();
    }
    click_label(fixture, title);
}

/// The Library panel lists a theme, a pack and an app-icon set of the suite folder, and the suite's own as in use.
#[trial]
fn the_library_panel_lists_the_themes_the_pack_and_the_app_icon_set() {
    let tmp = tempfile::tempdir().unwrap();
    let (_gallery, mut fixture) = library_panel(tmp.path());
    for (level, labels) in [
        ("Themes", &["Open Spare", "Delete Spare", "Show Spare in apps", "Open Studio"][..]),
        ("Icon sets", &["Delete rounded"]),
        ("App-icon sets", &["Delete aurora"]),
    ] {
        drill_into(&mut fixture, level);
        for label in labels {
            reach(&mut fixture, label);
        }
    }
}

/// Delete asks first; Cancel deletes nothing. Confirming the delete of a pack a suite theme names shows the store's
/// reason at its row and keeps the pack; confirming the delete of an unused theme removes it from the list.
#[trial]
fn delete_is_confirmed_and_refused_while_the_suite_uses_the_file() {
    let tmp = tempfile::tempdir().unwrap();
    let (gallery, mut fixture) = library_panel(tmp.path());
    let spare = ThemeId::parse_user("spare").unwrap();
    drill_into(&mut fixture, "Themes");
    click_label(&mut fixture, "Delete Spare");
    let cancel = fixture.by_label("Cancel").expect("the delete question has Cancel");
    fixture.click(&cancel).settle();
    assert!(gallery.borrow().viewer().theme_list.get(&spare).is_some(), "Cancel deleted nothing");

    drill_into(&mut fixture, "Icon sets");
    click_label(&mut fixture, "Delete rounded");
    let delete = fixture.by_label("Delete").expect("the delete question has Delete");
    fixture.click(&delete).settle();
    fixture.settle();
    let reason =
        craft_theme_store::StoreError::InUse(craft_theme_store::FileId::IconPack(craft_theme::IconPackId::parse("rounded").unwrap())).to_string();
    reach(&mut fixture, &reason);
    assert!(tmp.path().join("icons").join("rounded.json").exists(), "the pack stays");

    drill_into(&mut fixture, "Themes");
    click_label(&mut fixture, "Delete Spare");
    let delete = fixture.by_label("Delete").expect("the delete question has Delete");
    fixture.click(&delete).settle();
    fixture.settle();
    assert!(gallery.borrow().viewer().theme_list.get(&spare).is_none(), "the theme left the list");
    assert!(fixture.by_label("Open Spare").is_none());
}

/// `selection.json` as the store wrote it.
fn selection(dir: &Path) -> serde_json::Value {
    let text = std::fs::read_to_string(dir.join("selection.json")).expect("selection.json");
    serde_json::from_str(&text).unwrap()
}

/// The suite selection's light and dark themes as `selection.json` holds them.
fn suite_slots(dir: &Path) -> [Option<String>; 2] {
    let value = selection(dir);
    ["light", "dark"].map(|mode| value["suite"]["theme"][mode].as_str().map(str::to_owned))
}

/// Picks `app` ("All Apps" or an app's name) from the Use in menu of the row `theme` in the Themes level.
fn use_in(fixture: &mut Fixture, theme: &str, app: &str) {
    // The More button shows once the pointer is over its row.
    let open = reach(fixture, &format!("Open {theme}"));
    let at = fixture.target(open).unwrap().rect.center();
    fixture.frame(vec![pointer::moved(egui::pos2(at.x - 120.0, at.y))]).settle();
    let more = fixture.by_label(&format!("More ({theme})")).unwrap_or_else(|| panic!("the row of {theme} has a More button"));
    let more = fixture.target(more.node).unwrap();
    fixture.click(&more).settle();
    let entry = fixture.by_label(app).unwrap_or_else(|| panic!("the Use in menu lists {app}"));
    fixture.click(&entry).settle();
    fixture.settle();
}

/// Use in All Apps sets the suite's slots the theme has modes for, on a library theme and on a built-in.
#[trial]
fn use_in_all_apps_sets_the_slots_of_the_themes_modes_for_library_and_built_in_themes() {
    let tmp = tempfile::tempdir().unwrap();
    let (_gallery, mut fixture) = library_panel(tmp.path());
    drill_into(&mut fixture, "Themes");
    use_in(&mut fixture, "Spare", "All Apps");
    assert_eq!(suite_slots(tmp.path()), [Some("spare".to_owned()), Some("spare".to_owned())], "both modes");
    use_in(&mut fixture, "Mine", "All Apps");
    assert_eq!(suite_slots(tmp.path()), [Some("spare".to_owned()), Some("mine".to_owned())], "a dark-only theme sets the dark slot");
    use_in(&mut fixture, "Studio", "All Apps");
    assert_eq!(suite_slots(tmp.path())[1].as_deref(), Some("craft.studio"), "a built-in goes back in all apps");
}

/// Use in one app writes only that app's entry, and turns the theme's Show in apps on.
#[trial]
fn use_in_one_app_writes_only_that_apps_entry() {
    let tmp = tempfile::tempdir().unwrap();
    let (_gallery, mut fixture) = library_panel(tmp.path());
    let before = suite_slots(tmp.path());
    drill_into(&mut fixture, "Themes");
    use_in(&mut fixture, "Spare", "PhotoCraft");
    let value = selection(tmp.path());
    assert_eq!(suite_slots(tmp.path()), before, "the suite is unchanged");
    assert_eq!(value["apps"]["photocraft"]["theme"]["light"], "spare");
    assert_eq!(value["apps"]["photocraft"]["theme"]["dark"], "spare");
    assert_eq!(value["apps"].as_object().map(|apps| apps.len()), Some(1), "no other app has an entry");
    assert!(value["shown"].as_array().is_some_and(|shown| shown.iter().any(|id| id == "spare")), "Use shows the theme in apps");
}

/// The Show toggle of a row changes `shown`; hiding a theme an app uses is refused at its row.
#[trial]
fn the_show_toggle_changes_shown_and_hiding_a_theme_in_use_is_refused() {
    let tmp = tempfile::tempdir().unwrap();
    let (_gallery, mut fixture) = library_panel(tmp.path());
    let shown =
        |dir: &Path| selection(dir)["shown"].as_array().map(|ids| ids.iter().filter_map(|id| id.as_str().map(str::to_owned)).collect::<Vec<_>>());
    drill_into(&mut fixture, "Themes");
    click_label(&mut fixture, "Show Spare in apps");
    fixture.settle();
    assert_eq!(shown(tmp.path()).unwrap_or_default().contains(&"spare".to_owned()), true, "shown");
    click_label(&mut fixture, "Hide Spare in apps");
    fixture.settle();
    assert_eq!(shown(tmp.path()).unwrap_or_default().contains(&"spare".to_owned()), false, "hidden again");
    use_in(&mut fixture, "Spare", "PhotoCraft");
    click_label(&mut fixture, "Hide Spare in apps");
    fixture.settle();
    let reason = craft_theme_store::StoreError::InUse(craft_theme_store::FileId::Theme(ThemeId::parse_user("spare").unwrap())).to_string();
    reach(&mut fixture, &reason);
    assert!(shown(tmp.path()).unwrap_or_default().contains(&"spare".to_owned()), "still shown");
}

/// Scope lists every suite app on a theme with no app sections.
#[trial]
fn scope_offers_every_suite_app_on_a_fresh_copy() {
    let tmp = tempfile::tempdir().unwrap();
    let (gallery, _fixture) = library_panel(tmp.path());
    let apps = gallery.borrow().viewer().theme_apps();
    for (id, _) in craft_theme::suite_apps() {
        assert!(apps.contains(&id), "{id} is offered");
    }
}

/// Open shows the library theme as the document.
#[trial]
fn open_in_the_library_panel_shows_the_theme_s_session() {
    let tmp = tempfile::tempdir().unwrap();
    let (gallery, mut fixture) = library_panel(tmp.path());
    drill_into(&mut fixture, "Themes");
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
    drill_into(&mut fixture, "App-icon sets");
    reach(&mut fixture, "Delete aurora");
    let found = (0..40).any(|_| {
        fixture.frame(vec![pointer::wheel(-120.0)]).settle();
        fixture.tree().keys().into_iter().any(|key| fixture.tree().name_of(key).is_some_and(|name| name.contains("broken.json")))
    });
    assert!(found, "the problem names its file");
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
    // Scrolls the Basics panel's body until its App icons select is in the tree: rows below the view are not built.
    let over = fixture.by_label("Seeds").expect("the Basics body").rect.center();
    fixture.frame(vec![pointer::moved(over)]);
    for _ in 0..20 {
        if app_icons_select(&fixture).is_some() {
            break;
        }
        fixture.frame(vec![pointer::wheel(-120.0)]).settle();
    }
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
    // The pointer leaves: a pointer resting on the select waits out its tooltip delay, which is not idle work.
    fixture.frame(vec![pointer::gone()]);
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

/// The text of a theme file the way Export › Theme File writes the built-in `index`.
fn exported_builtin(index: usize) -> String {
    let file = craft_theme::format::to_file(&craft_theme::builtins()[index]).expect("a built-in is a file");
    craft_theme::format::write(&file).expect("writes")
}

fn exported_file(dir: &Path) -> std::path::PathBuf {
    let path = dir.join("exported.crafttheme");
    std::fs::write(&path, exported_builtin(0)).expect("write");
    path
}

/// A theme file dropped on the window opens as a document, in the Theme workspace as Open does.
#[trial]
fn a_dropped_theme_file_opens_as_a_theme_document() {
    let tmp = tempfile::tempdir().unwrap();
    let path = exported_file(tmp.path());
    let (mut store, report) = SettingsStore::<GallerySettings>::open_with(OpenOptions::new(Location::Memory));
    let mut settings = store.get().clone();
    settings.workspace = "theme".to_owned();
    store.set(settings);
    let gallery = RefCell::new(Gallery::new(Catalog::linked(), Persisted::new(store, &report), craft_theme_store::SuiteClient::memory()));
    let show = |ui: &mut egui::Ui| gallery.borrow_mut().ui(ui);
    let mut frames = Frames::new();
    frames.screen(egui::vec2(1400.0, 900.0));
    frames.idle(4, show);
    let over = egui::pos2(700.0, 450.0);
    let name = path.display().to_string();
    frames.hover_files(&[name.as_str()]);
    frames.frame(vec![pointer::moved(over)], show);
    frames.drop_files(&[name.as_str()]);
    frames.frame(vec![pointer::moved(over)], show);
    frames.idle(3, show);
    assert!(matches!(gallery.borrow().viewer().shown(), SessionKey::File(_)), "the dropped theme file is the shown document");
}

/// A file the OS hands over (a launch argument, Finder's Open With) opens as Open does, and an exported built-in
/// added to the library becomes a copy under a new id.
#[trial]
fn an_opened_exported_built_in_is_added_to_the_library_as_a_copy() {
    let tmp = tempfile::tempdir().unwrap();
    let path = exported_file(tmp.path());
    let (gallery, mut fixture) = theme_workspace(tmp.path(), "");
    let before = gallery.borrow().viewer().theme_list.iter().count();
    gallery.borrow_mut().opened(fixture.ctx(), vec![craft_platform::open::Intake::Open(vec![path])]);
    fixture.settle();
    assert!(matches!(gallery.borrow().viewer().shown(), SessionKey::File(_)), "the file the OS opened is the shown document");
    for name in ["File", "Add to Library"] {
        let item = menu_item(&fixture, name);
        fixture.click(&item).settle();
    }
    finish_jobs(fixture.ctx(), Duration::from_secs(2));
    fixture.settle();
    assert_eq!(gallery.borrow().viewer().theme_list.iter().count(), before + 1, "the library gained the copy");
}

/// An app's `sizes.json` dropped outside the Developer workspace is refused, naming where it loads, and changes nothing.
#[trial]
fn a_dropped_sizes_file_outside_the_developer_workspace_is_refused() {
    let tmp = tempfile::tempdir().unwrap();
    let (gallery, mut fixture) = theme_workspace(tmp.path(), "");
    let over = egui::pos2(700.0, 450.0);
    fixture.hover_files(&["sizes.json"]).frame(vec![pointer::moved(over)]).settle();
    fixture.drop_with_bytes("sizes.json", SIZES.as_bytes()).frame(vec![pointer::moved(over)]).settle();
    assert!(
        fixture.texts().iter().any(|painted| painted.text.contains("it loads in the Developer workspace")),
        "the refusal names the Developer workspace"
    );
    assert_eq!(*gallery.borrow_mut().frame_input().root.sizes, AppSizes::default(), "the window's layer is unchanged");
}
