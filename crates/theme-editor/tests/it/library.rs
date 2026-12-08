//! The Library panel over a library folder read by an inline watch: the tiles and the drill-in, a theme's base and
//! the suite's marks, Open, the delete question with unsaved changes, the store's refusal under the row, and a store
//! change reaching the list without a refresh on idle frames.

use craft_theme::{Appearance, Contrast, Mode, Size, TextSize, ThemeId};
use craft_theme_editor::{Held, LibraryHost, SessionKey, Sessions, ThemeLibrary, ThemeList, ThemePanel, ThemePanels, ThemeWorkspace, Unsaved};
use craft_theme_store::{Op, Scope, SelectionChange, Store, StoreOptions, SuiteClient, SuiteDir, SuiteWatch};
use craft_ui::contract::Tracked;
use craft_ui::dialog::DialogHost;
use craft_ui::runtime::frame::take_output;
use craft_ui::testing::{Fixture, trial};
use egui::Vec2;
use std::cell::{Cell, RefCell};
use std::path::Path;
use std::rc::Rc;

fn theme_json(id: &str, base: Option<&str>) -> String {
    let based = base.map_or(String::new(), |base| format!(r#""based_on":{{"id":"{base}","version":1}},"#));
    format!(
        r##"{{"schema":"craft-design-theme","schema_version":1,"id":"{id}","name":"{id}",{based}"variants":"both",
        "seeds":{{"accent":"#4b8bf5","neutral":"#26262a","status":{{"good":"#3fd6b8","warn":"#ffc14d","bad":"#ff6259","info":"#4b8bf5"}}}}}}"##
    )
}

fn store(dir: &Path) -> Store {
    Store::open(&SuiteDir::at(dir), StoreOptions::new("test 1.0"))
}

fn id(text: &str) -> ThemeId {
    ThemeId::parse_user(text).unwrap()
}

/// What the window keeps for the Library panel: the client, the listing, the host and the workspace the panel reads.
struct Window {
    suite: SuiteClient,
    library: ThemeLibrary,
    list: Tracked<ThemeList>,
    sessions: Sessions,
    host: LibraryHost,
    dialogs: DialogHost,
    wanted: Option<ThemeId>,
    shown: SessionKey,
    /// What every delete question is told about unsaved changes.
    unsaved: Unsaved,
    refreshes: usize,
    opened: Vec<ThemeId>,
    save_as: usize,
}

struct Panel {
    fixture: Fixture,
    window: Rc<RefCell<Window>>,
    workspace: Rc<RefCell<ThemeWorkspace>>,
}

impl Window {
    /// One host pass: read the store, and refresh the panel's state only when something signalled it.
    fn pass(&mut self, workspace: &mut ThemeWorkspace, mut signalled: bool) {
        let held = Held::new(&mut self.list, &mut self.sessions, &mut self.wanted, &self.shown);
        let synced = self.library.sync(&mut self.suite, held);
        signalled |= !self.host.poll(&self.suite).is_empty();
        let unsaved = self.unsaved;
        for action in std::mem::take(&mut workspace.library_actions) {
            signalled = true;
            if let Some(id) = self.host.run(action, &mut self.suite, &|_| unsaved) {
                self.opened.push(id);
            }
        }
        let outcome = self.host.on_dialog_host(&mut self.dialogs, &self.suite);
        signalled |= outcome.sent;
        self.save_as += usize::from(outcome.save_as);
        if synced.synced || signalled {
            self.host.refresh(&mut workspace.library, &self.suite, &self.list);
            self.refreshes += 1;
        }
    }
}

impl Panel {
    fn over(dir: &Path) -> Panel {
        let window = Rc::new(RefCell::new(Window {
            suite: SuiteClient::new(SuiteWatch::inline(store(dir), || {})),
            library: ThemeLibrary::new(),
            list: Tracked::default(),
            sessions: Sessions::default(),
            host: LibraryHost::new(),
            dialogs: DialogHost::new(),
            wanted: None,
            shown: SessionKey::from(ThemeId::suite_default()),
            unsaved: Unsaved::No,
            refreshes: 0,
            opened: Vec::new(),
            save_as: 0,
        }));
        let workspace = Rc::new(RefCell::new(ThemeWorkspace::new()));
        let shown_workspace = Rc::clone(&workspace);
        let shown_window = Rc::clone(&window);
        let appearance =
            Appearance { mode: Mode::Dark, contrast: Contrast::Standard, size: Size::Compact, text_size: TextSize::Small, reduced_motion: false };
        let first = Cell::new(true);
        let mut fixture = Fixture::new(move |ui| {
            let mut window = shown_window.borrow_mut();
            let mut workspace = shown_workspace.borrow_mut();
            window.pass(&mut workspace, first.replace(false));
            let mut panels = ThemePanels::new(&mut workspace, &ThemeId::suite_default(), appearance);
            panels.show(ui, ThemePanel::Library);
            let out = panels.into_output();
            workspace.library_actions.extend(out.library);
            window.dialogs.run(ui);
        });
        fixture.room(Vec2::new(420.0, 560.0)).settle();
        Panel { fixture, window, workspace }
    }

    /// Reads the folder again, as the store's watch does after a change.
    fn rescan(&mut self) {
        self.window.borrow().suite.watch().request(Op::Rescan);
        self.fixture.settle();
    }

    fn click(&mut self, label: &str) {
        let target = self.fixture.by_label(label).unwrap_or_else(|| panic!("{label} is shown"));
        self.fixture.click(&target);
        // What the window does with a command a row fires: the workspace runs it.
        let key = SessionKey::from(ThemeId::suite_default());
        for fired in take_output(self.fixture.ctx()).fired {
            self.workspace.borrow_mut().run(&fired.command, &key, Contrast::Standard);
        }
        self.fixture.settle();
    }

    fn says(&self, words: &str) -> bool {
        self.fixture.texts().iter().any(|painted| painted.text.contains(words))
    }
}

/// A panel over a library holding the theme `mine`, drilled into Themes.
fn themes_panel(base: Option<&str>) -> (Panel, tempfile::TempDir) {
    let tmp = tempfile::tempdir().unwrap();
    store(tmp.path()).import(theme_json("mine", base).as_bytes(), false).unwrap();
    let mut panel = Panel::over(tmp.path());
    panel.rescan();
    panel.click("Themes");
    (panel, tmp)
}

/// The tiles show first; Themes drills into the library's themes, each with its base code and the mark of the mode
/// the suite takes it for; Back returns to the tiles.
#[trial]
fn the_themes_level_lists_each_theme_with_its_base_and_the_suite_marks_and_back_returns() {
    let tmp = tempfile::tempdir().unwrap();
    store(tmp.path()).import(theme_json("mine", Some("craft.artcraft")).as_bytes(), false).unwrap();
    let mut panel = Panel::over(tmp.path());
    panel.rescan();
    assert!(panel.says("Themes") && panel.says("Icon sets") && panel.says("App-icon sets"), "the three tiles");
    assert!(!panel.says("mine"), "no theme before drilling in");

    panel.click("Themes");
    assert!(panel.says("mine") && panel.says("artcraft") && panel.fixture.by_label("based on").is_some(), "the theme with its base code");
    assert!(panel.fixture.by_label("light").is_none(), "the suite takes no library theme yet");

    panel.window.borrow_mut().suite.change(Scope::Suite, SelectionChange::theme_light(id("mine")));
    panel.rescan();
    assert!(panel.fixture.by_label("light").is_some() && panel.fixture.by_label("dark").is_none(), "the suite's light theme is marked");

    panel.click("Back");
    assert!(!panel.says("artcraft") && panel.says("Icon sets"), "back to the tiles");
}

/// The Open part of a theme row asks the host to show the theme.
#[trial]
fn a_theme_row_asks_to_open_the_theme() {
    let (mut panel, _tmp) = themes_panel(None);
    panel.click("Open mine");
    assert_eq!(panel.window.borrow().opened, vec![id("mine")]);
}

/// Delete asks first; Delete removes the file from the list. With unsaved changes in the shown document the question
/// offers Save As… first, and Save As… keeps the file.
#[trial]
fn delete_asks_and_unsaved_changes_offer_save_as_first() {
    let (mut panel, _tmp) = themes_panel(None);
    panel.window.borrow_mut().unsaved = Unsaved::Shown;
    panel.click("Delete mine");
    assert!(panel.says("has unsaved changes"), "the question names the changes");
    panel.click("Save As…");
    assert_eq!(panel.window.borrow().save_as, 1, "Save As… is passed to the window");
    assert!(panel.says("mine"), "the file stays");

    panel.window.borrow_mut().unsaved = Unsaved::No;
    panel.click("Delete mine");
    assert!(!panel.says("has unsaved changes") && panel.says("Delete “mine” from the library?"), "a clean theme gets the plain question");
    panel.click("Delete");
    panel.rescan();
    assert!(!panel.says("Delete mine"), "the file is gone from the list");
}

/// The store refuses to delete a theme the suite uses; the reason shows under the row.
#[trial]
fn the_stores_in_use_refusal_shows_under_the_row() {
    let (mut panel, _tmp) = themes_panel(None);
    panel.window.borrow_mut().suite.change(Scope::Suite, SelectionChange::theme_light(id("mine")));
    panel.rescan();
    panel.click("Delete mine");
    panel.click("Delete");
    panel.rescan();
    assert!(panel.says("is in use in the apps"), "the refusal is shown");
    assert!(panel.says("mine"), "the theme stays listed");
}

/// A store change reaches the list; frames in which nothing changed do not refresh the panel's state.
#[trial]
fn a_store_change_refreshes_the_list_and_idle_frames_do_not() {
    let tmp = tempfile::tempdir().unwrap();
    let mut owner = store(tmp.path());
    let mut panel = Panel::over(tmp.path());
    panel.rescan();
    panel.click("Themes");
    assert!(!panel.says("late"));
    let before = panel.window.borrow().refreshes;
    panel.fixture.idle(5);
    assert_eq!(panel.window.borrow().refreshes, before, "idle frames refresh nothing");

    owner.import(theme_json("late", None).as_bytes(), false).unwrap();
    panel.rescan();
    assert!(panel.says("late"), "the new theme is listed");
    assert!(panel.window.borrow().refreshes > before);
}
