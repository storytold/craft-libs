#![cfg(not(target_arch = "wasm32"))]

use std::{
    io,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use craft_settings::{Items, testing::MemoryItems};
use craft_theme::{AppId, ModeChoice, ThemeId, ThemePair};
use craft_ui::testing::trial;

use crate::{Accepted, BROWSER_BUDGET, Scope, SelectionChange, Store, StoreError, StoreOptions, SuiteWatch};

const SELECTION: &str = "ArtCraft/themes/selection.json";

/// A store over `items`, as a page opens it on load.
fn open(items: &MemoryItems) -> Store {
    let mut store = Store::in_browser(Arc::new(items.clone()), StoreOptions::new("test 1.0").lock_timeout(Duration::from_millis(100)));
    let _ = store.load_selection();
    store
}

fn id(s: &str) -> ThemeId {
    ThemeId::parse(s).unwrap()
}

/// A dark-only theme file with `extra` members after the name.
fn theme_json(id: &str, extra: &str) -> String {
    format!(
        r##"{{"schema":"craft-design-theme","schema_version":1,"id":"{id}","name":"{id}"{extra},"variants":"dark",
        "seeds":{{"accent":"#4b8bf5","neutral":"#26262a","status":{{"good":"#3fd6b8","warn":"#ffc14d","bad":"#ff6259","info":"#4b8bf5"}}}}}}"##
    )
}

/// An icon pack file with `count` drawings of `len` bytes each.
fn pack_json(id: &str, count: usize, len: usize) -> String {
    let svg = format!("<svg>{}</svg>", "x".repeat(len.saturating_sub(11)));
    let icons: Vec<String> = (0..count).map(|n| format!(r#""icon-{n}":"{svg}""#)).collect();
    format!(r#"{{"schema":"craft-icon-pack","schema_version":1,"id":"{id}","icons":{{{}}}}}"#, icons.join(","))
}

/// Every item's key.
fn keys(items: &MemoryItems) -> Vec<String> {
    items.all().into_keys().collect()
}

// A web app keeps the user's choices and installed themes between visits: the next page load reads what the last
// one wrote, under the keys the docs name.
#[trial]
fn a_web_suite_survives_a_reload() {
    let items = MemoryItems::new();
    let mut tab = open(&items);
    tab.import_icon_pack(pack_json("rounded", 1, 64).as_bytes(), false).unwrap();
    tab.import(theme_json("navy", r#","icon_pack":"rounded""#).as_bytes(), false).unwrap();
    let base = tab.accepted().clone();
    let base = tab.update(&base, Scope::Suite, SelectionChange::themes(ThemePair::same(id("navy")))).unwrap();
    let photocraft = Scope::App(AppId::parse("photocraft").unwrap());
    let accepted = tab.update(&base, photocraft, SelectionChange::mode(ModeChoice::Light)).unwrap();

    let mut reloaded = open(&items);
    assert_eq!(reloaded.accepted(), &accepted);
    assert_eq!(reloaded.library().entries.iter().map(|e| e.id.to_string()).collect::<Vec<_>>(), ["navy"]);
    assert_eq!(reloaded.icon_packs().entries.iter().map(|e| e.id.to_string()).collect::<Vec<_>>(), ["rounded"]);
    reloaded.load_theme(&id("navy")).unwrap();
    assert_eq!(keys(&items), ["ArtCraft/themes/icons/rounded.json", "ArtCraft/themes/library/navy.json", SELECTION]);
}

// Another tab's newer save or choice is never replaced, and a damaged selection is kept in its own item.
#[trial]
fn another_tabs_newer_write_is_not_replaced() {
    let items = MemoryItems::new();
    let mut first = open(&items);
    first.import(theme_json("navy", "").as_bytes(), false).unwrap();
    let stamp = first.theme_stamp(&id("navy")).unwrap().unwrap();
    let base = first.accepted().clone();

    let mut second = open(&items);
    second.save_theme(&id("navy"), theme_json("navy", r#","version":2"#).as_bytes(), stamp).unwrap();
    second.update(&base, Scope::Suite, SelectionChange::mode(ModeChoice::Dark)).unwrap();

    let refused = first.save_theme(&id("navy"), theme_json("navy", r#","version":3"#).as_bytes(), stamp);
    assert!(matches!(refused, Err(StoreError::Changed(_))), "{refused:?}");
    let refused = first.update(&base, Scope::Suite, SelectionChange::mode(ModeChoice::Light));
    assert!(matches!(refused, Err(StoreError::Conflict { .. })), "{refused:?}");
    assert!(items.all()["ArtCraft/themes/library/navy.json"].contains(r#""version":2"#));

    items.set(SELECTION, "{").unwrap();
    let _ = first.load_selection();
    let base = first.accepted().clone();
    first.update(&base, Scope::Suite, SelectionChange::mode(ModeChoice::Light)).unwrap();
    assert_eq!(items.all()["ArtCraft/themes/selection.broken-1.json"], "{");
}

// A library write past the suite's budget, or past the browser's own quota, fails with a message the import prompt
// can show and leaves the storage as it was, so app settings and drafts keep their room.
#[trial]
fn a_write_past_the_budget_or_the_quota_changes_nothing() {
    let items = MemoryItems::new();
    let mut tab = open(&items);
    let base = tab.update(&Accepted::default(), Scope::Suite, SelectionChange::mode(ModeChoice::Dark)).unwrap();
    let before = items.all();
    let big = pack_json("big", BROWSER_BUDGET / 60_000 + 1, 60_000);
    let Err(StoreError::Io(error)) = tab.import_icon_pack(big.as_bytes(), false) else { panic!("a pack over the budget was stored") };
    assert_eq!(error.kind(), io::ErrorKind::QuotaExceeded);
    assert!(error.to_string().starts_with("not enough browser storage"), "{error}");
    assert_eq!(items.all(), before);
    assert_eq!(tab.accepted(), &base);

    // The theme fits the browser's quota, the selection write after it doesn't: the theme is taken out again.
    let theme = theme_json("navy", "");
    let full = MemoryItems::with_quota("ArtCraft/themes/library/navy.json".len() + theme.len() + 10);
    let mut tab = open(&full);
    let Err(StoreError::Io(error)) = tab.import(theme.as_bytes(), false) else { panic!("the import went through") };
    assert_eq!(error.kind(), io::ErrorKind::QuotaExceeded);
    assert!(full.all().is_empty(), "{:?}", keys(&full));
}

// A change in another tab reaches a running app through the page's `storage` listener, which runs this poll.
#[trial]
fn a_storage_change_reaches_the_watch() {
    let items = MemoryItems::new();
    let wakes = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&wakes);
    let store = Store::in_browser(Arc::new(items.clone()), StoreOptions::new("test 1.0"));
    let watch = SuiteWatch::inline(store, move || _ = counted.fetch_add(1, Ordering::SeqCst));
    let generation = watch.generation();

    open(&items).update(&Accepted::default(), Scope::Suite, SelectionChange::mode(ModeChoice::Dark)).unwrap();
    watch.poll_once(false);
    assert_eq!(watch.generation(), generation + 1);
    assert_eq!(watch.snapshot().accepted.suite.mode, Some(ModeChoice::Dark));
    assert_eq!(wakes.load(Ordering::SeqCst), 1);
}
