#![cfg(not(target_arch = "wasm32"))]

use craft_ui::testing::trial;
use std::{
    fs,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
        mpsc::Receiver,
    },
    time::Duration,
};

use craft_theme::{ComponentSet, ContrastChoice, ModeChoice, MotionChoice, Selection, Size, TextSize, ThemeId, ThemePair};

use super::SuiteWatch;
use crate::{Accepted, Scope, SelectionChange, Store, StoreOptions, SuiteClient, SuiteDir};

fn options() -> StoreOptions {
    StoreOptions::new("test 1.0").lock_timeout(Duration::from_millis(100))
}

fn id(s: &str) -> ThemeId {
    ThemeId::parse(s).unwrap()
}

/// `theme` in both slots, with the defaults for every field but the mode.
fn sel(theme: &str, mode: ModeChoice) -> Selection {
    Selection {
        theme: ThemePair::same(id(theme)),
        mode,
        contrast: ContrastChoice::System,
        motion: MotionChoice::System,
        size: Size::Compact,
        text_size: TextSize::Small,
        set: ComponentSet::Creative,
    }
}

fn write_selection(dir: &Path, base: &Accepted, change: SelectionChange) -> Accepted {
    let mut store = Store::open(&SuiteDir::at(dir), options());
    store.load_selection().unwrap();
    store.update(base, Scope::Suite, change).unwrap()
}

/// A wake callback and how often it ran.
fn counter() -> (Arc<AtomicUsize>, Box<dyn Fn() + Send + Sync>) {
    let wakes = Arc::new(AtomicUsize::new(0));
    let w = Arc::clone(&wakes);
    (wakes, Box::new(move || _ = w.fetch_add(1, Ordering::SeqCst)))
}

/// A wake callback for a watch with a worker, and the receiver it sends to once per snapshot the
/// worker publishes.
pub(crate) fn waker() -> (Receiver<()>, impl Fn() + Send + Sync + 'static) {
    let (woke, woken) = std::sync::mpsc::channel();
    (woken, move || _ = woke.send(()))
}

/// Syncs `client` until its change has settled. `woken` is the receiver from [`waker`] when the
/// watch has a worker, and `None` when it has none. Without a worker every request runs inside
/// the call that makes it, so a sync that finds no new snapshot while a change is pending means
/// the change never settles.
pub(crate) fn settle(client: &mut SuiteClient, woken: Option<&Receiver<()>>) {
    loop {
        let synced = client.sync();
        if !client.is_pending() {
            return;
        }
        if synced {
            continue;
        }
        match woken {
            // The worker wakes once per snapshot, so each round waits for the next one. The limit
            // only keeps a worker that never publishes from hanging the test run.
            Some(woken) => woken.recv_timeout(Duration::from_secs(60)).expect("the worker published nothing while a change was pending"),
            None => assert!(synced, "the change never settled"),
        }
    }
}

#[trial]
fn a_same_metadata_replacement_is_found_by_the_byte_comparison() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("selection.json");
    write_selection(tmp.path(), &Accepted::default(), SelectionChange::whole(sel("craft.graphite", ModeChoice::Dark)));
    let (_, wake) = counter();
    let watch = SuiteWatch::inline(Store::open(&SuiteDir::at(tmp.path()), options()), wake);
    // The first poll publishes once, so the library's listing is reported.
    let opened = watch.generation();

    // Same length, same file, modification time put back: only the bytes differ.
    let modified = fs::metadata(&path).unwrap().modified().unwrap();
    let text = fs::read_to_string(&path).unwrap();
    let replaced = text.replace("craft.graphite", "craft.artcraft");
    assert_eq!(replaced.len(), text.len());
    fs::write(&path, replaced).unwrap();
    fs::File::options().write(true).open(&path).unwrap().set_modified(modified).unwrap();

    watch.poll_once(false);
    assert_eq!(watch.generation(), opened, "the stamp check can't see this change");
    watch.poll_once(true);
    assert_eq!(watch.generation(), opened + 1);
    assert_eq!(watch.snapshot().accepted.suite, sel("craft.artcraft", ModeChoice::Dark).into());
}

/// selection.json with a chosen theme and mode, written three times: revision 3.
fn chosen_on_disk(dir: &Path) -> Accepted {
    let mut store = Store::open(&SuiteDir::at(dir), options());
    store.update(&Accepted::default(), Scope::Suite, SelectionChange::whole(sel("craft.artcraft", ModeChoice::System))).unwrap();
    let base = store.accepted().clone();
    store.update(&base, Scope::Suite, SelectionChange::themes(ThemePair::same(id("craft.studio")))).unwrap();
    let base = store.accepted().clone();
    store.update(&base, Scope::Suite, SelectionChange::whole(sel("craft.graphite", ModeChoice::Dark))).unwrap()
}

#[trial]
fn a_pick_in_the_first_frame_merges_against_the_disk_state() {
    for change in [SelectionChange::mode(ModeChoice::Light), SelectionChange::themes(ThemePair::same(id("craft.artcraft")))] {
        let tmp = tempfile::tempdir().unwrap();
        let disk = chosen_on_disk(tmp.path());
        assert_eq!(disk.revision, 3);
        // No worker, no poll: generation 0 is all the client has.
        let (_, watch) = SuiteWatch::build(Store::open(&SuiteDir::at(tmp.path()), options()), Box::new(|| {}));
        let mut client = SuiteClient::new(watch);
        assert_eq!((client.snapshot().generation, client.accepted()), (0, &disk));
        client.change(Scope::Suite, change.clone());
        settle(&mut client, None);
        assert!(client.conflict().is_none() && client.failure().is_none(), "{:?}", client.conflict());
        assert_eq!(client.accepted().revision, 4);
        assert_eq!(client.accepted().suite, change.applied_to(&disk.suite));
    }

    // The same with the worker running.
    let tmp = tempfile::tempdir().unwrap();
    chosen_on_disk(tmp.path());
    let (woken, wake) = waker();
    let mut client = SuiteClient::new(SuiteWatch::open(&SuiteDir::at(tmp.path()), options(), wake));
    client.change(Scope::Suite, SelectionChange::mode(ModeChoice::Light));
    settle(&mut client, Some(&woken));
    assert!(client.conflict().is_none());
    assert_eq!(client.accepted().suite, sel("craft.graphite", ModeChoice::Light).into());
}

#[trial]
fn an_empty_library_publishes_a_listed_snapshot() {
    let tmp = tempfile::tempdir().unwrap();
    let (_, watch) = SuiteWatch::build(Store::open(&SuiteDir::at(tmp.path()), options()), Box::new(|| {}));
    assert!(!watch.snapshot().listed);
    let inline = SuiteWatch::inline(Store::open(&SuiteDir::at(tmp.path()), options()), || {});
    let snapshot = inline.snapshot();
    assert!(snapshot.listed && snapshot.index.is_empty());
    assert!(inline.generation() > 0);
}

#[trial]
fn an_unreadable_library_publishes_a_snapshot_that_is_not_listed() {
    let tmp = tempfile::tempdir().unwrap();
    // A file where the library folder belongs: listing it fails with an error other than "not found".
    fs::write(tmp.path().join("library"), b"").unwrap();
    let inline = SuiteWatch::inline(Store::open(&SuiteDir::at(tmp.path()), options()), || {});
    let snapshot = inline.snapshot();
    assert!(!snapshot.listed);
    assert!(inline.generation() > 0);
}
