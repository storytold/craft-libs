//! The Appearance menu of an app that follows the suite: its rows are the built-ins and the library themes shown in
//! apps, and a pick changes only that app.

use craft_menu::{Node, ThemeChoice, ThemeLabels, ThemeMenu};
use craft_theme::{AppDefaults, AppId, ComponentSet, ModeChoice, Size, ThemeId, ThemePair, Variants};
use craft_theme_store::testing::SAMPLE_THEME_JSON;
use craft_theme_store::{Op, SelectionChange, Store, StoreOptions, SuiteClient, SuiteDir, SuiteWatch};
use craft_ui::shell::SuiteFollow;
use craft_ui::testing::trial;
use std::path::Path;

fn follow(dir: &Path, app: &str) -> SuiteFollow {
    let watch = SuiteWatch::inline(Store::open(&SuiteDir::at(dir), StoreOptions::new(app)), || {});
    let defaults = AppDefaults {
        theme: ThemePair::same(ThemeId::parse("craft.artcraft").expect("an id")),
        mode: ModeChoice::Dark,
        size: Size::Compact,
        sizes: Default::default(),
        set: ComponentSet::Creative,
    };
    let mut follow = SuiteFollow::new(SuiteClient::new(watch), AppId::parse(app).expect("an app id"), defaults);
    follow.sync();
    follow
}

/// The theme rows of the menu, favourites and both slot submenus: (choice, checked).
fn rows(follow: &SuiteFollow) -> Vec<(ThemeChoice, Option<bool>)> {
    fn walk(nodes: Vec<Node>, out: &mut Vec<(ThemeChoice, Option<bool>)>) {
        for node in nodes {
            match node {
                Node::Item(item) => out.extend(ThemeChoice::from_command(&item.command).map(|c| (c, item.kind.checked()))),
                Node::Submenu { children, .. } => walk(children, out),
                _ => {}
            }
        }
    }
    let mut out = Vec::new();
    walk(ThemeMenu::of(&follow.themes(), follow.selection()).items(&ThemeLabels::default()), &mut out);
    out.retain(|(choice, _)| matches!(choice, ThemeChoice::Theme { .. }));
    out
}

fn submenu(nodes: &[Node], title: &str) -> Vec<Node> {
    nodes
        .iter()
        .find_map(|node| match node {
            Node::Submenu { label, children, .. } if label == title => Some(children.clone()),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no {title} submenu"))
}

fn follow_in_mode(dir: &Path, mode: ModeChoice) -> SuiteFollow {
    let mut follow = follow(dir, "photocraft");
    follow.choose(SelectionChange::mode(mode));
    follow.sync();
    follow
}

/// Light Theme and Dark Theme list Built-in then Installed, and the ticked row is the slot's theme.
#[trial]
fn the_slot_submenus_list_built_in_then_installed_and_tick_the_slot() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let mut themecraft = Store::open(&SuiteDir::at(dir.path()), StoreOptions::new("themecraft"));
    let shown = themecraft.import(SAMPLE_THEME_JSON.as_bytes(), false).expect("imported").record.theme.id;
    themecraft.show_in_apps(&shown, true).expect("shown in apps");
    let mut follow = follow(dir.path(), "photocraft");
    follow.client().watch().request(Op::Rescan);
    follow.choose(SelectionChange::theme_dark(shown.clone()));
    follow.sync();
    let items = ThemeMenu::of(&follow.themes(), follow.selection()).items(&ThemeLabels::default());
    for (title, slot) in [("Light Theme", &follow.selection().theme.light), ("Dark Theme", &follow.selection().theme.dark)] {
        let children = submenu(&items, title);
        let headings: Vec<_> = children.iter().filter_map(|n| if let Node::Heading(h) = n { Some(h.as_str()) } else { None }).collect();
        assert_eq!(headings, ["Built-in", "Installed"], "{title}");
        let ticked: Vec<_> = children
            .iter()
            .filter_map(|n| if let Node::Item(i) = n { ThemeChoice::from_command(&i.command).zip(i.kind.checked()) } else { None })
            .filter(|(_, on)| *on)
            .collect();
        assert!(matches!(ticked.as_slice(), [(ThemeChoice::Theme { id, .. }, _)] if id == slot), "{title} ticks its slot: {ticked:?}");
    }
    assert_eq!(follow.selection().theme.dark, shown, "the installed theme is the dark slot");
}

/// A dark-only theme picked from Dark Theme switches a fixed Light mode to Dark; under Sync the mode stays.
#[trial]
fn a_dark_pick_switches_a_fixed_light_mode_and_keeps_sync() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let nord = craft_theme::builtins().iter().find(|t| t.variants == Variants::DarkOnly).expect("a dark-only built-in").id.clone();
    let pick = ThemeChoice::theme(nord.clone(), true);
    for (mode, after) in [(ModeChoice::Light, ModeChoice::Dark), (ModeChoice::System, ModeChoice::System)] {
        let mut follow = follow_in_mode(dir.path(), mode);
        let change = pick.change(follow.selection()).expect("a selection change");
        follow.choose(change);
        follow.sync();
        assert_eq!((&follow.selection().theme.dark, follow.selection().mode), (&nord, after), "from {mode:?}");
    }
}

/// The Favorites heading shows only with favourites, and a favourite lists a row per variant it has.
#[trial]
fn the_favorites_heading_shows_only_with_favorites() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let follow = follow(dir.path(), "photocraft");
    let (themes, labels) = (follow.themes(), ThemeLabels::default());
    let has_heading = |menu: &ThemeMenu| menu.items(&labels).iter().any(|n| matches!(n, Node::Heading(h) if h == "Favorites"));
    let menu = ThemeMenu::of(&themes, follow.selection());
    assert!(!has_heading(&menu));
    let both = themes.iter().find(|t| t.variants == Variants::Both).expect("a two-mode built-in");
    let menu = menu.favorites(std::slice::from_ref(&both.id));
    assert!(has_heading(&menu));
    let names: Vec<_> = menu
        .items(&labels)
        .iter()
        .filter_map(|n| if let Node::Item(i) = n { Some(i.label.clone()) } else { None })
        .filter(|l| l.starts_with(both.name.as_str()))
        .collect();
    assert_eq!(names, [format!("{} — Light", both.name), format!("{} — Dark", both.name)]);
}

/// PhotoCraft and WordCraft on one suite folder: PhotoCraft's menu lists the shown library theme and not the hidden
/// copy, and picking its Dark row shows it in PhotoCraft alone; WordCraft and the suite keep theirs.
#[trial]
fn a_menu_pick_in_one_app_changes_only_that_app() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let mut themecraft = Store::open(&SuiteDir::at(dir.path()), StoreOptions::new("themecraft"));
    let shown = themecraft.import(SAMPLE_THEME_JSON.as_bytes(), false).expect("imported").record.theme.id;
    let hidden = themecraft.import(SAMPLE_THEME_JSON.as_bytes(), true).expect("imported as a copy").record.theme.id;
    themecraft.show_in_apps(&shown, true).expect("shown in apps");

    let (mut photocraft, mut wordcraft) = (follow(dir.path(), "photocraft"), follow(dir.path(), "wordcraft"));
    photocraft.client().watch().request(Op::Rescan);
    photocraft.sync();
    let listed = rows(&photocraft);
    let dark_row = ThemeChoice::theme(shown.clone(), true);
    assert!(listed.iter().any(|(choice, _)| *choice == dark_row), "the shown library theme has a Dark row: {listed:?}");
    assert!(!listed.iter().any(|(choice, _)| matches!(choice, ThemeChoice::Theme { id, .. } if *id == hidden)), "the hidden copy has none");

    let change = dark_row.change(photocraft.selection()).expect("a selection change");
    photocraft.choose(change);
    photocraft.sync();
    assert_eq!((&photocraft.selection().theme.dark, photocraft.selection().mode), (&shown, ModeChoice::Dark));
    assert!(rows(&photocraft).contains(&(dark_row, Some(true))), "the picked row is the checked one");

    wordcraft.client().watch().request(Op::Rescan);
    wordcraft.sync();
    assert!(wordcraft.client().accepted().apps.contains_key(&AppId::parse("photocraft").expect("an id")), "WordCraft read the new file");
    assert_eq!(wordcraft.selection().theme.dark.as_str(), "craft.artcraft", "WordCraft keeps its own look");
    themecraft.load_selection().expect("readable");
    assert!(themecraft.accepted().suite.is_empty(), "the suite's choice is unchanged");
}
