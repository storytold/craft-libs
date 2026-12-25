#![cfg(not(target_arch = "wasm32"))]

use craft_ui::testing::trial;
use std::{sync::Arc, time::Duration};

use craft_theme::{ContrastChoice, ModeChoice, SuiteChoice, TextSize, ThemeId, ThemePair};

use super::SuiteClient;
use crate::{
    AppearanceDraft, Op, Scope, SelectionChange, StoreError, StoreOptions, SuiteDir, SuiteWatch, Target,
    testing::{SAMPLE_THEME_ID, SAMPLE_THEME_JSON},
    watch::tests::{settle, waker},
};

fn options() -> StoreOptions {
    StoreOptions::new("test 1.0").lock_timeout(Duration::from_millis(100))
}

fn id(s: &str) -> ThemeId {
    ThemeId::parse(s).unwrap()
}

/// `theme` in both slots.
fn theme(s: &str) -> SelectionChange {
    SelectionChange::themes(ThemePair::same(id(s)))
}

/// A suite choice of `theme` in both slots and `mode`, nothing else.
fn choice(theme: &str, mode: ModeChoice) -> SuiteChoice {
    SuiteChoice { theme_light: Some(id(theme)), theme_dark: Some(id(theme)), mode: Some(mode), ..SuiteChoice::default() }
}

#[trial]
fn inline_picks_settle_without_a_worker_wake() {
    let mut client = SuiteClient::memory();
    client.sync();
    client.change(Scope::Suite, theme("craft.graphite"));
    client.change(Scope::Suite, SelectionChange::mode(ModeChoice::Dark));
    let (woken, wake) = waker();
    drop(wake);

    settle(&mut client, Some(&woken));

    assert_eq!(client.accepted().suite, choice("craft.graphite", ModeChoice::Dark));
    assert!(!client.is_pending());
}

#[trial]
fn quick_picks_never_conflict_with_each_other() {
    // Theme, then mode: both land.
    let mut client = SuiteClient::memory();
    client.sync();
    client.change(Scope::Suite, theme("craft.graphite"));
    client.change(Scope::Suite, SelectionChange::mode(ModeChoice::Dark));
    assert_eq!(client.shown(&Scope::Suite), choice("craft.graphite", ModeChoice::Dark));
    settle(&mut client, None);
    assert_eq!(client.accepted().suite, choice("craft.graphite", ModeChoice::Dark));
    assert!(client.conflict().is_none() && client.failure().is_none());

    // Theme, then theme, then theme: the last one wins, in two writes.
    client.change(Scope::Suite, theme("craft.studio"));
    client.change(Scope::Suite, theme("craft.artcraft"));
    client.change(Scope::Suite, theme("craft.graphite"));
    settle(&mut client, None);
    assert_eq!(client.accepted().suite, choice("craft.graphite", ModeChoice::Dark));
    assert_eq!(client.accepted().revision, 4);
    assert!(client.conflict().is_none() && client.failure().is_none());

    // The same with a worker thread.
    let tmp = tempfile::tempdir().unwrap();
    let (woken, wake) = waker();
    let mut threaded = SuiteClient::new(SuiteWatch::open(&SuiteDir::at(tmp.path()), options(), wake));
    threaded.sync();
    threaded.change(Scope::Suite, theme("craft.graphite"));
    threaded.change(Scope::Suite, SelectionChange::mode(ModeChoice::Light));
    settle(&mut threaded, Some(&woken));
    assert_eq!(threaded.accepted().suite, choice("craft.graphite", ModeChoice::Light));
    assert!(threaded.conflict().is_none() && threaded.failure().is_none());

    // Picks of different fields while one is on its way merge into one queued change.
    client.change(Scope::Suite, SelectionChange::theme_light(id("craft.soft")));
    client.change(Scope::Suite, SelectionChange::contrast(ContrastChoice::High));
    client.change(Scope::Suite, SelectionChange::text_size(TextSize::Medium));
    let expected = SuiteChoice {
        theme_light: Some(id("craft.soft")),
        contrast: Some(ContrastChoice::High),
        text_size: Some(TextSize::Medium),
        ..choice("craft.graphite", ModeChoice::Dark)
    };
    assert_eq!(client.shown(&Scope::Suite), expected);
    settle(&mut client, None);
    assert_eq!((&client.accepted().suite, client.accepted().revision), (&expected, 6));
    assert!(client.conflict().is_none() && client.failure().is_none());
}

#[trial]
fn a_library_theme_on_its_way_never_shows_the_app_default() {
    let mut client = SuiteClient::memory();
    client.sync();
    client.watch().request(Op::Import { bytes: Arc::from(SAMPLE_THEME_JSON.as_bytes()), as_copy: false, show_in_apps: false });
    client.change(Scope::Suite, theme("craft.graphite"));
    settle(&mut client, None);
    let sample = id(SAMPLE_THEME_ID);
    // In the library, but nothing picked it, so the suite hasn't loaded it.
    assert!(client.in_library(&sample) && !client.has_theme(&sample) && !client.is_loading(&sample));

    // Picked for the dark slot: the previous theme stays there until the record is there, and
    // the light slot is untouched.
    client.change(Scope::Suite, SelectionChange::theme_dark(sample.clone()));
    assert!(client.theme(&sample).is_none());
    assert!(client.is_loading(&sample));
    assert_eq!(
        (client.shown(&Scope::Suite).theme_light, client.shown(&Scope::Suite).theme_dark),
        (Some(id("craft.graphite")), Some(id("craft.graphite")))
    );
    settle(&mut client, None);
    assert_eq!((client.shown(&Scope::Suite).theme_light, client.shown(&Scope::Suite).theme_dark), (Some(id("craft.graphite")), Some(sample.clone())));
    assert!(client.theme(&sample).is_some() && client.has_theme(&sample));
    assert!(!client.is_loading(&sample));

    // Picked for the app alone: loading until the snapshot has it.
    let mut own = SuiteClient::memory();
    own.sync();
    own.watch().request(Op::Import { bytes: Arc::from(SAMPLE_THEME_JSON.as_bytes()), as_copy: false, show_in_apps: false });
    let app = Scope::App(craft_theme::AppId::parse("photocraft").unwrap());
    own.change(app.clone(), SelectionChange::themes(ThemePair::same(sample.clone())));
    assert!(own.is_loading(&sample));
    own.sync();
    assert!(own.theme(&sample).is_some());
    assert!(!own.is_loading(&sample));
    assert_eq!(own.shown(&app).theme_dark, Some(sample.clone()));
    // A theme that can't load is not "loading" forever.
    own.change(app, SelectionChange::themes(ThemePair::same(id("gone"))));
    own.sync();
    assert!(!own.is_loading(&id("gone")));
}

/// An app with no choice of its own shows the suite's; once it chooses a field, only that field is its own, and
/// another app and the suite keep theirs.
#[trial]
fn an_app_with_no_entry_follows_the_suite_and_its_own_change_reaches_no_other() {
    let mut client = SuiteClient::memory();
    client.sync();
    let (a, b) = (Scope::App(craft_theme::AppId::parse("photocraft").unwrap()), Scope::App(craft_theme::AppId::parse("wordcraft").unwrap()));
    client.change(Scope::Suite, theme("craft.graphite"));
    settle(&mut client, None);
    assert_eq!(client.shown(&a), client.shown(&Scope::Suite), "no entry: the suite's choice");
    client.change(a.clone(), SelectionChange::theme_dark(id("craft.studio")).then(SelectionChange::mode(ModeChoice::Dark)));
    // Shown at once, before the write returns.
    assert_eq!((client.shown(&a).theme_dark, client.shown(&a).mode), (Some(id("craft.studio")), Some(ModeChoice::Dark)));
    settle(&mut client, None);
    let shown = client.shown(&a);
    assert_eq!((shown.theme_light, shown.theme_dark, shown.mode), (Some(id("craft.graphite")), Some(id("craft.studio")), Some(ModeChoice::Dark)));
    assert_eq!(client.shown(&b), client.shown(&Scope::Suite), "the other app still follows the suite");
    assert_eq!(client.shown(&Scope::Suite).theme_dark, Some(id("craft.graphite")), "the suite is unchanged");
    // All apps: the suite's dark theme replaces the app's own, which keeps only its mode.
    client.change(Scope::Suite, SelectionChange::theme_dark(id("craft.artcraft")));
    settle(&mut client, None);
    assert_eq!((client.shown(&a).theme_dark, client.shown(&a).mode), (Some(id("craft.artcraft")), Some(ModeChoice::Dark)));
}

/// The apps list the built-ins and the library themes shown in apps; a new library theme starts hidden, and using it
/// in an app shows it.
#[trial]
fn app_themes_list_the_builtins_and_the_shown_library_themes() {
    let mut client = SuiteClient::memory();
    client.sync();
    client.watch().request(Op::Import { bytes: Arc::from(SAMPLE_THEME_JSON.as_bytes()), as_copy: false, show_in_apps: false });
    client.watch().request(Op::Rescan);
    client.sync();
    let sample = id(SAMPLE_THEME_ID);
    let listed = |client: &SuiteClient| client.snapshot().app_themes().iter().map(|t| t.id.clone()).collect::<Vec<_>>();
    let builtins: Vec<ThemeId> = craft_theme::builtins().iter().map(|t| t.id.clone()).collect();
    assert_eq!(listed(&client), builtins, "a new library theme starts hidden");
    client.show_in_apps(sample.clone(), true);
    client.sync();
    assert_eq!(listed(&client).last(), Some(&sample));
    client.show_in_apps(sample.clone(), false);
    client.sync();
    assert!(!listed(&client).contains(&sample));
    client.change(Scope::App(craft_theme::AppId::parse("photocraft").unwrap()), SelectionChange::theme_dark(sample.clone()));
    settle(&mut client, None);
    assert_eq!(listed(&client).last(), Some(&sample), "using it in an app shows it");
    let refused = client.show_in_apps(sample.clone(), false);
    client.sync();
    assert!(matches!(client.snapshot().result(refused), Some(Err(StoreError::InUse(_)))), "a theme in use can't be hidden");
}

#[trial]
fn a_save_through_the_client_reports_the_new_stamp() {
    let mut client = SuiteClient::memory();
    client.sync();
    client.watch().request(Op::Import { bytes: Arc::from(SAMPLE_THEME_JSON.as_bytes()), as_copy: false, show_in_apps: false });
    client.sync();
    let sample = id(SAMPLE_THEME_ID);
    let entry = |client: &SuiteClient| client.snapshot().index.iter().find(|e| e.id == sample).cloned().unwrap();
    let loaded = entry(&client).stamp;
    let edited: Arc<[u8]> = Arc::from(SAMPLE_THEME_JSON.replace("\"version\": 3", "\"version\": 4").as_bytes());

    assert!(client.save_theme(sample.clone(), Arc::clone(&edited), loaded));
    // One save at a time.
    assert!(!client.save_theme(sample.clone(), Arc::clone(&edited), loaded));
    assert!(client.is_saving());
    client.sync();
    assert!(!client.is_saving());
    let (saved, stamp) = client.take_saved().unwrap();
    let stamp = stamp.unwrap();
    assert_eq!(saved, sample);
    assert_eq!((entry(&client).stamp, entry(&client).version), (stamp, 4));

    // The stamp from before the save is stale now.
    assert!(client.save_theme(sample.clone(), edited, loaded));
    client.sync();
    assert!(matches!(client.take_saved(), Some((_, Err(StoreError::Changed(_))))));
}

fn photocraft() -> craft_theme::AppId {
    craft_theme::AppId::parse("photocraft").unwrap()
}

/// Following the suite empties the app's entry, and the order of queued changes holds in what the client shows.
#[trial]
fn following_the_suite_empties_the_app_entry_in_order() {
    let app = Scope::App(photocraft());
    let mut client = SuiteClient::memory();
    client.sync();
    client.change(Scope::Suite, SelectionChange::mode(ModeChoice::Light));
    client.change(app.clone(), SelectionChange::mode(ModeChoice::Dark));
    settle(&mut client, None);
    assert_eq!(client.shown(&app).mode, Some(ModeChoice::Dark));

    // Everything queued behind the first change: the order Update, FollowSuite, Update holds.
    client.change(app.clone(), SelectionChange::contrast(ContrastChoice::High));
    client.follow_suite(photocraft());
    assert_eq!(client.app_view(&photocraft()).own, SuiteChoice::default(), "shown at once");
    client.change(app.clone(), SelectionChange::mode(ModeChoice::Dark));
    assert_eq!(client.shown(&app).mode, Some(ModeChoice::Dark));
    assert_eq!(client.shown(&app).contrast, None, "the entry was emptied between the two");
    settle(&mut client, None);
    assert_eq!(client.accepted().apps[&photocraft()], SuiteChoice { mode: Some(ModeChoice::Dark), ..SuiteChoice::default() });

    client.follow_suite(photocraft());
    settle(&mut client, None);
    assert!(client.accepted().apps.is_empty());
    assert_eq!(client.shown(&app), client.shown(&Scope::Suite));
    assert!(client.failure().is_none());
}

/// A commit writes to its target only, All Apps clears what it sets from the apps, and Same as All Apps clears the
/// entry first.
#[trial]
fn commit_writes_to_its_target() {
    let app = photocraft();
    let scope = Scope::App(app.clone());
    let mut client = SuiteClient::memory();
    client.sync();
    let draft = |target, same_as_all_apps, change| AppearanceDraft { target, same_as_all_apps, change };

    client.commit(&app, draft(Target::ThisApp, false, SelectionChange::mode(ModeChoice::Dark)));
    settle(&mut client, None);
    assert!(client.accepted().suite.is_empty());
    assert_eq!(client.accepted().entry(&scope).mode, Some(ModeChoice::Dark));

    // This app keeps a text size; All Apps sets the mode and takes it from the app's entry.
    client.commit(&app, draft(Target::ThisApp, false, SelectionChange::text_size(TextSize::Large)));
    let all_apps = draft(Target::AllApps, false, SelectionChange::mode(ModeChoice::Light));
    // What the draft shows before the commit is what the app shows after it, and nothing is written meanwhile.
    let previewed = client.shown_with(&app, &all_apps);
    assert_eq!(previewed.mode, Some(ModeChoice::Light));
    assert_eq!(previewed.text_size, Some(TextSize::Large));
    assert_eq!(client.app_view(&app).suite.mode, None);
    client.commit(&app, all_apps);
    settle(&mut client, None);
    assert_eq!(client.shown(&scope), previewed);
    assert_eq!(client.accepted().suite.mode, Some(ModeChoice::Light));
    assert_eq!(client.accepted().entry(&scope), SuiteChoice { text_size: Some(TextSize::Large), ..SuiteChoice::default() });

    // Same as All Apps: the entry goes first, then the change is written.
    let same = draft(Target::ThisApp, true, SelectionChange::contrast(ContrastChoice::High));
    assert_eq!(client.shown_with(&app, &same).text_size, None, "the entry's text size goes with Same as All Apps");
    client.commit(&app, same);
    assert_eq!(client.app_view(&app).own, SuiteChoice { contrast: Some(ContrastChoice::High), ..SuiteChoice::default() });
    settle(&mut client, None);
    assert_eq!(client.accepted().entry(&scope), SuiteChoice { contrast: Some(ContrastChoice::High), ..SuiteChoice::default() });
    assert_eq!(client.app_view(&app).suite.mode, Some(ModeChoice::Light));

    client.commit(&app, draft(Target::ThisApp, true, SelectionChange::default()));
    settle(&mut client, None);
    assert!(client.accepted().apps.is_empty());
}

/// A memory suite answers each change inside its request and wakes no one: one `sync` after a Same as All Apps commit
/// sends the queued change as well and takes its answer, so nothing waits for a frame that nothing asks for.
#[trial]
fn a_commit_settles_in_one_sync_in_memory() {
    let app = photocraft();
    let scope = Scope::App(app.clone());
    let mut client = SuiteClient::memory();
    client.sync();
    client.change(scope.clone(), SelectionChange::contrast(ContrastChoice::High));
    client.sync();
    let draft = AppearanceDraft { target: Target::ThisApp, same_as_all_apps: true, change: SelectionChange::mode(ModeChoice::Dark) };
    client.commit(&app, draft);
    assert!(client.sync());
    assert!(!client.is_pending(), "the change queued behind the entry's clearing went out and was answered");
    assert_eq!(client.accepted().entry(&scope), SuiteChoice { mode: Some(ModeChoice::Dark), ..SuiteChoice::default() });
}
