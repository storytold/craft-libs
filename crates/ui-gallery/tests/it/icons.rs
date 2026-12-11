//! The Icons panel and the Icons preview in the theme workspace: the sheet marks the icons the theme's library pack
//! draws and the ones it falls back for, follows a replace made in the panel, and idle frames run nothing.

use craft_host::{AppInfo, Host, Picked, ScriptedFiles};
use craft_settings::{Location, OpenOptions, SettingsStore};
use craft_theme_store::{Store, StoreOptions, SuiteClient, SuiteDir, SuiteWatch};
use craft_ui::primitives::icon_names;
use craft_ui::runtime::access::Role;
use craft_ui::testing::focus::AccessActionKind;
use craft_ui::testing::{Fixture, MemoRun, app_fixture, last_frame_derived_builds, last_frame_memo_runs, trial};
use craft_ui_gallery::chrome::{Gallery, Persisted};
use craft_ui_gallery::viewer::{Catalog, GallerySettings};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

const SQUARE: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><rect x="4" y="4" width="16" height="16"/></svg>"#;

const THEME: &str = r##"{"schema":"craft-design-theme","schema_version":1,"id":"mine","name":"Mine","variants":"dark","icon_pack":"rounded",
"seeds":{"accent":"#4b8bf5","neutral":"#26262a","status":{"good":"#3fd6b8","warn":"#ffc14d","bad":"#ff6259","info":"#4b8bf5"}}}"##;

/// The library pack "Rounded", drawing the catalog's first icon.
fn pack() -> String {
    let drawing = SQUARE.replace('"', "\\\"");
    format!(r#"{{"schema":"craft-icon-pack","schema_version":1,"id":"rounded","name":"Rounded","icons":{{"{}":"{drawing}"}}}}"#, icon_names()[0])
}

/// The mark the Icons preview's row of `name` shows: the painted text on the row's line, in the preview between the
/// start column and the end column (`columns`: the start column's right edge and the end column's left edge).
fn mark_of(fixture: &Fixture, name: &str, columns: (f32, f32)) -> Option<String> {
    let in_preview = |rect: egui::Rect| rect.min.x >= columns.0 && rect.max.x <= columns.1;
    let texts = fixture.texts();
    let row = texts.iter().find(|painted| painted.text == name && in_preview(painted.rect))?.rect;
    texts
        .iter()
        .find(|painted| {
            in_preview(painted.rect)
                && (painted.text == "replaced" || painted.text == "fallback")
                && painted.rect.center().y > row.min.y
                && painted.rect.center().y < row.max.y
        })
        .map(|painted| painted.text.clone())
}

/// The theme workspace over a library theme naming the pack, with the Icons preview and the Icons panel in front; a
/// Replace… pick answers with the square.
#[trial]
fn the_icons_preview_marks_replaced_and_fallback_icons_follows_a_replace_and_idles() {
    let tmp = tempfile::tempdir().unwrap();
    let mut store = Store::open(&SuiteDir::at(tmp.path()), StoreOptions::new("test 1.0"));
    store.import_icon_pack(pack().as_bytes(), false).unwrap();
    store.import(THEME.as_bytes(), false).unwrap();
    let (mut settings_store, report) = SettingsStore::<GallerySettings>::open_with(OpenOptions::new(Location::Memory));
    let mut settings = settings_store.get().clone();
    settings.workspace = "theme".to_owned();
    settings.theme = "mine".to_owned();
    settings.preview = "icons".to_owned();
    settings_store.set(settings);
    let suite = SuiteClient::new(SuiteWatch::inline(store, || {}));
    let files = Arc::new(ScriptedFiles::answering([Picked::Contents(vec![("square.svg".to_owned(), SQUARE.as_bytes().to_vec())])]));
    let host = Host::builder(AppInfo { id: "trial", name: "Trial", version: "0" }).files(files.clone()).build();
    let gallery = Rc::new(RefCell::new(Gallery::with_host(Catalog::linked(), Persisted::new(settings_store, &report), suite, Arc::new(host))));
    let mut fixture = app_fixture(Rc::clone(&gallery));
    fixture.room(egui::vec2(1400.0, 900.0)).settle();
    let tab = |fixture: &Fixture, name: &str| {
        fixture.by_role(Role::TAB).into_iter().find(|tab| fixture.tree().name_of(tab.node) == Some(name)).expect("the tab")
    };
    // The start column holds Basics, Roles, Icons and App icons; the end column starts at the Inspector's tab.
    let tree = fixture.tree();
    let group = std::iter::successors(tree.parent_of_key(tab(&fixture, "Basics").node), |key| tree.parent_of_key(*key))
        .find(|key| tree.role_of(*key) == Some(Role::TAB_PANEL))
        .expect("the start column's group");
    let start = tree.bounds_of(group).expect("the group has bounds").max.x;
    let columns = (start, tab(&fixture, "Inspector").rect.min.x);
    let icons = tab(&fixture, "Icons");
    fixture.click(&icons).settle();

    let (first, second) = (icon_names()[0], icon_names()[1]);
    assert_eq!(mark_of(&fixture, first, columns).as_deref(), Some("replaced"), "the pack draws the first icon");
    assert_eq!(mark_of(&fixture, second, columns).as_deref(), Some("fallback"), "the pack does not draw the second");

    let search = fixture.by_label("Search icons").expect("the grid's search field");
    // The grid is below the fold of the panel's scroll.
    fixture.access(AccessActionKind::ScrollIntoView, &search).settle();
    let search = fixture.by_label("Search icons").expect("the grid's search field");
    fixture.click(&search).type_text(second).settle();
    // The sheet has a row of that name too: the cell is the one in the start column.
    let tree = fixture.tree();
    let cell = tree
        .keys()
        .into_iter()
        .filter(|key| tree.name_of(*key) == Some(second))
        .filter_map(|key| fixture.target(key))
        .find(|cell| cell.rect.max.x <= columns.0)
        .expect("the second icon's cell");
    fixture.access(AccessActionKind::ScrollIntoView, &cell).settle();
    let cell = fixture.target(cell.node).expect("the cell, scrolled into view");
    fixture.click(&cell).settle();
    let replace = fixture.by_label("Replace…").expect("Replace… on the picked icon");
    fixture.access(AccessActionKind::ScrollIntoView, &replace).settle();
    let replace = fixture.by_label("Replace…").expect("Replace… on the picked icon");
    fixture.click(&replace).settle();
    assert_eq!(files.requests().len(), 1, "Replace… asked for a file");
    assert_eq!(mark_of(&fixture, second, columns).as_deref(), Some("replaced"), "the sheet follows the replace");

    // Animations of the clicks end before the frames are idle.
    for _ in 0..30 {
        if !fixture.repaint_requested() {
            break;
        }
        fixture.idle(1);
    }
    let held = Arc::clone(gallery.borrow().viewer().env.loaded_icon_packs());
    for _ in 0..2 {
        fixture.idle(1);
        let ran: Vec<_> = last_frame_memo_runs(fixture.ctx()).into_iter().filter(|(_, _, run)| *run == MemoRun::Ran).map(|(name, ..)| name).collect();
        assert!(ran.is_empty(), "an idle frame runs no view: {ran:?}");
        assert!(last_frame_derived_builds(fixture.ctx()).is_empty(), "an idle frame derives nothing");
        assert!(Arc::ptr_eq(gallery.borrow().viewer().env.loaded_icon_packs(), &held), "the root keeps its packs");
    }
}
