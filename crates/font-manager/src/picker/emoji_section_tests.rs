//! PhotoCraft #17350: with nothing typed and no filter on, the emoji families have their own section after the recents
//! and before all the other families; a search or a filter lists them like any other family.
use std::sync::Arc;

use craft_font_catalog::{Catalog, FontEnv, Os};
use craft_i18n::{Collator, Folder};
use craft_ui::testing::trial;

use super::rank::{Language, Listing, list};
use super::{FamilyInfos, FamilyRow, FamilySet, FontFilters, FontPickerSettings};

/// Families served by name, so the list holds exactly these, alphabetical without a section.
const SERVED: [&str; 5] = ["Arial", "Noto Color Emoji", "Segoe UI Emoji", "Times", "Zapfino"];

fn rows(query: &str, filters: &FontFilters, settings: Option<&FontPickerSettings>, emoji: bool) -> Vec<FamilyRow> {
    let catalog = Arc::new(Catalog::new(FontEnv { os: Os::None, ..FontEnv::default() }).with_font_service(false));
    catalog.rescan();
    let infos = FamilyInfos::of(&catalog);
    let served: Vec<String> = SERVED.iter().map(|name| (*name).to_owned()).collect();
    // A set holding every family: turned on through the filters, it narrows the list without hiding any of them.
    let sets = [FamilySet::new("all", "All", &served)];
    let listing = Listing { query, search_styles: false, settings, filters, language: "en", served: &served, sets: &sets, emoji };
    let (folder, collator) = (Folder::new("en"), Collator::new("en"));
    list(&catalog, &infos, &listing, &Language { folder: &folder, collator: &collator }, true).0
}

fn names(rows: &[FamilyRow]) -> Vec<&str> {
    rows.iter().map(|row| row.family.as_str()).collect()
}

fn is_emoji(family: &str) -> bool {
    family.contains("Emoji")
}

#[trial]
fn the_emoji_families_come_after_the_recents_and_before_the_others() {
    let settings = FontPickerSettings { recent: vec!["Times".into()], ..FontPickerSettings::default() };
    let listed = rows("", &FontFilters::default(), Some(&settings), true);
    let order = names(&listed);
    let recents = listed.iter().take_while(|row| row.recent).count();
    assert!(recents > 0, "the recent family leads the list: {order:?}");
    let section: Vec<&FamilyRow> = listed.iter().skip(recents).take_while(|row| row.emoji).collect();
    assert!(!section.is_empty() && section.iter().all(|row| is_emoji(&row.family)), "the emoji section follows the recents: {order:?}");
    let after = &listed[recents + section.len()..];
    assert!(after.iter().all(|row| !row.emoji && !is_emoji(&row.family)), "no emoji family is listed again below the section: {order:?}");
    let emoji_families = SERVED.iter().filter(|name| is_emoji(name)).count();
    assert_eq!(section.len(), emoji_families, "every emoji family is in the section: {order:?}");
    assert!(after.iter().any(|row| row.family == "Times"), "a recent family is still listed among all families: {order:?}");
}

#[trial]
fn a_search_or_a_filter_lists_the_emoji_families_like_any_other() {
    let plain = names(&rows("", &FontFilters::default(), None, false)).into_iter().map(str::to_owned).collect::<Vec<_>>();
    assert!(!is_emoji(&plain[0]), "without the section the emoji families keep their alphabetical place: {plain:?}");

    let searched = rows("e", &FontFilters::default(), None, true);
    assert!(searched.iter().all(|row| !row.emoji), "a search shows no emoji section: {:?}", names(&searched));
    assert!(searched.iter().any(|row| is_emoji(&row.family)), "the emoji families still match a search: {:?}", names(&searched));

    let filtered = rows("", &FontFilters { sets: vec!["all".into()], ..FontFilters::default() }, None, true);
    assert_eq!(filtered.len(), SERVED.len(), "the filter keeps every family: {:?}", names(&filtered));
    assert!(filtered.iter().all(|row| !row.emoji), "a filter shows no emoji section: {:?}", names(&filtered));
    assert!(!is_emoji(&filtered[0].family), "a filter keeps the emoji families in their alphabetical place: {:?}", names(&filtered));
}
