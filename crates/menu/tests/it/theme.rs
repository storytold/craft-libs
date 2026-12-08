//! The Appearance menu of an app that follows the suite: its rows are the built-ins and the library themes shown in
//! apps, and a pick changes only that app.

use craft_menu::{Node, ThemeChoice, ThemeLabels, ThemeMenu};
use craft_theme::{AppDefaults, AppId, ComponentSet, ModeChoice, Size, ThemeId, ThemePair};
use craft_theme_store::testing::SAMPLE_THEME_JSON;
use craft_theme_store::{Op, Store, StoreOptions, SuiteClient, SuiteDir, SuiteWatch};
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

/// The theme rows: (theme, dark, checked).
fn rows(follow: &SuiteFollow) -> Vec<(ThemeChoice, Option<bool>)> {
    ThemeMenu::of(&follow.themes(), follow.selection())
        .items(&ThemeLabels::default())
        .into_iter()
        .filter_map(|node| match node {
            Node::Item(item) => Some((ThemeChoice::from_command(&item.command)?, item.kind.checked())),
            _ => None,
        })
        .filter(|(choice, _)| matches!(choice, ThemeChoice::Theme { .. }))
        .collect()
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

    let change = dark_row.change(photocraft.selection());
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
