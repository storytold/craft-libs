use std::cell::Cell;
use std::path::Path;
use std::sync::Mutex;

use super::*;
use crate::tests::{RemoveOnDrop, font, linux_env, spec, temp, write};
use crate::{FontEnv, Lister, Os};

/// Longer than any test runs, so a look comes from a notice.
const HOUR: Duration = Duration::from_secs(60 * 60);

/// A font service's list that a test changes.
#[derive(Clone, Default)]
struct Service(Arc<Mutex<Vec<PathBuf>>>);

impl Service {
    fn names(&self, files: &[&Path]) {
        *self.0.lock().unwrap() = files.iter().map(|file| file.to_path_buf()).collect();
    }

    fn lister(&self) -> Lister {
        let files = Arc::clone(&self.0);
        Arc::new(move || files.lock().unwrap().clone())
    }
}

/// A catalog of the fonts under `root` and those `service` names, without the platform's own font service.
fn catalog(root: &Path, service: &Service) -> Arc<Catalog> {
    Arc::new(Catalog::new(linux_env(root)).with_font_service(false).with_lister(service.lister()))
}

/// A watch that looks only when it hears something, and what it calls at each change.
fn watch(catalog: &Arc<Catalog>) -> (Watch, Receiver<()>) {
    let (tx, changes) = mpsc::channel();
    let watch = catalog.watch(HOUR, move |_| {
        let _ = tx.send(());
    });
    (watch, changes)
}

/// Waits for changes until `done`.
fn wait_until(changes: &Receiver<()>, what: &str, done: impl Fn() -> bool) {
    while !done() {
        changes.recv_timeout(Duration::from_secs(60)).unwrap_or_else(|error| panic!("{what}: {error}"));
    }
}

#[test]
fn a_font_turned_on_or_off_is_a_change_of_the_font_services() {
    let root = temp("services");
    // One in a folder the scan lists anyway, under a name it passes over, and one in a folder of the font manager's.
    let known = root.join("usr/share/fonts/test/Known.txt");
    let unknown = root.join("manager/On.ttf");
    write(&known, font(&spec("Known Folder", "Regular", 400)));
    write(&unknown, font(&spec("Unknown Folder", "Regular", 400)));
    let service = Service::default();
    let cat = catalog(&root, &service);
    service.names(&[&unknown]);
    assert!(!cat.font_services_changed(), "there is no scan to compare with yet");
    service.names(&[]);
    cat.rescan();
    assert!(!cat.font_services_changed());

    for (file, family) in [(&known, "Known Folder"), (&unknown, "Unknown Folder")] {
        assert_eq!(cat.family(family), None);
        service.names(&[file]);
        assert!(!cat.installed_fonts_changed(), "no font folder changed");
        assert!(cat.font_services_changed(), "{family} was turned on");
        cat.rescan();
        assert_eq!(cat.family(family).as_deref(), Some(family));
        assert!(!cat.font_services_changed());

        service.names(&[]);
        assert!(!cat.installed_fonts_changed(), "no font folder changed");
        assert!(cat.font_services_changed(), "{family} was turned off");
        cat.rescan();
        assert_eq!(cat.family(family), None);
    }

    service.names(&[&known, &unknown]);
    cat.rescan();
    service.names(&[&unknown, &known, &unknown]);
    assert!(!cat.font_services_changed(), "the same files in another order");
}

#[test]
fn a_complete_lister_that_leaves_a_font_out_is_a_change() {
    let root = temp("complete");
    let (kept, off) = (root.join("usr/share/fonts/Kept.ttf"), root.join("usr/share/fonts/Off.ttf"));
    write(&kept, font(&spec("Kept", "Regular", 400)));
    write(&off, font(&spec("Turned Off", "Regular", 400)));
    let service = Service::default();
    service.names(&[&kept, &off]);
    let cat = Catalog::new(linux_env(&root)).with_font_service(false).with_complete_lister(service.lister());
    cat.rescan();
    assert_eq!(*cat.listed_families(), ["Kept", "Turned Off"]);
    service.names(&[&kept]);
    assert!(cat.font_services_changed());
    cat.rescan();
    assert_eq!(*cat.listed_families(), ["Kept"]);
}

/// Its last file going shows the fonts it hid, also when another lister names that file.
#[test]
fn a_complete_lister_that_names_nothing_any_more_is_a_change() {
    let root = temp("complete-empty");
    let (kept, hidden) = (root.join("usr/share/fonts/Kept.ttf"), root.join("usr/share/fonts/Hidden.ttf"));
    write(&kept, font(&spec("Kept", "Regular", 400)));
    write(&hidden, font(&spec("Hidden", "Regular", 400)));
    let (service, complete) = (Service::default(), Service::default());
    service.names(&[&kept]);
    complete.names(&[&kept]);
    let env = linux_env(&root);
    let cat = Catalog::new(env).with_font_service(false).with_lister(service.lister()).with_complete_lister(complete.lister());
    cat.rescan();
    assert_eq!(*cat.listed_families(), ["Kept"]);
    complete.names(&[]);
    assert!(cat.font_services_changed());
    cat.rescan();
    assert_eq!(*cat.listed_families(), ["Hidden", "Kept"]);
}

#[test]
fn a_watch_follows_fonts_that_are_turned_on_and_off() {
    let root = temp("watch-service");
    let file = root.join("manager/On.ttf");
    write(&file, font(&spec("Turned On", "Regular", 400)));
    let service = Service::default();
    let cat = catalog(&root, &service);
    cat.rescan();
    let (_watch, changes) = watch(&cat);
    for on in [true, false, true] {
        let named = [file.as_path()];
        service.names(if on { &named } else { &[] });
        cat.tell_watches(|| Notice::Fonts);
        wait_until(&changes, "the font service's notice", || cat.family("Turned On").is_some() == on);
    }
}

/// An app without a watch sees such a font when its window is activated.
#[test]
fn an_activation_finds_a_font_that_was_turned_on() {
    let root = temp("activation-service");
    let file = root.join("manager/On.ttf");
    write(&file, font(&spec("Turned On", "Regular", 400)));
    let service = Service::default();
    let cat = catalog(&root, &service);
    cat.rescan();
    let (tx, changes) = mpsc::channel();
    let on_change: crate::app::OnChange = Arc::new(move |_| {
        let _ = tx.send(());
    });
    let refresh = Arc::new(crate::app::Refresh::new(Arc::clone(&cat), Duration::MAX, Some(on_change)));
    service.names(&[&file]);
    assert!(refresh.activated_at(Instant::now()));
    wait_until(&changes, "the activation", || cat.family("Turned On").is_some());
}

/// A watch started before the first scan looks once that scan is done.
#[test]
fn a_watch_started_before_the_first_scan_follows_its_fonts() {
    let root = temp("watch-first");
    let file = root.join("manager/On.ttf");
    write(&file, font(&spec("Turned On", "Regular", 400)));
    let service = Service::default();
    let cat = catalog(&root, &service);
    let (_watch, changes) = watch(&cat);
    cat.rescan();
    service.names(&[&file]);
    cat.tell_watches(|| Notice::Fonts);
    wait_until(&changes, "the font service's notice", || cat.family("Turned On").is_some());
}

/// A worker of [`start`] without a thread, whose folders report nothing to its inbox.
fn worker<F: Fn(&Catalog)>(catalog: &Arc<Catalog>, alive: Weak<()>, timing: Timing, on_change: F) -> Worker<impl Fn(&Catalog) + use<F>> {
    let reload = rescan_then(alive.clone(), on_change);
    scoped_worker(Scope::Fonts, catalog, alive, timing, reload)
}

fn scoped_worker<F: Fn(&Catalog)>(scope: Scope, catalog: &Arc<Catalog>, alive: Weak<()>, timing: Timing, reload: F) -> Worker<F> {
    let (nowhere, _) = mpsc::channel();
    let now = Instant::now();
    let folders = Folders::new(nowhere, scope);
    Worker { scope, catalog: Arc::downgrade(catalog), alive, folders, timing, looked: now, asked: now, probed: now, reload }
}

/// The font store of [`linux_env`] under `root`.
fn store_in(root: &Path) -> PathBuf {
    crate::font_store_dir(&linux_env(root)).unwrap()
}

/// What an app starts for its font store, and what it calls at each change.
fn store_refresh(catalog: &Arc<Catalog>) -> (Arc<crate::app::Refresh>, Receiver<()>) {
    let (tx, changes) = mpsc::channel();
    let on_change: crate::app::OnChange = Arc::new(move |_| {
        let _ = tx.send(());
    });
    (Arc::new(crate::app::Refresh::new(Arc::clone(catalog), Duration::MAX, Some(on_change))), changes)
}

#[test]
fn a_store_watch_reloads_for_the_store_alone() {
    let root = temp("store-scope");
    let _remove = RemoveOnDrop(root.clone());
    let service = Service::default();
    let cat = catalog(&root, &service);
    cat.rescan();
    let calls = Cell::new(0);
    let alive = Arc::new(());
    let mut worker = scoped_worker(Scope::Store, &cat, Arc::downgrade(&alive), TIMING, |cat: &Catalog| {
        calls.set(calls.get() + 1);
        cat.rescan();
    });
    let everything = Look { folders: true, service: true };

    let beside = root.join("usr/share/fonts/Beside.ttf");
    write(&beside, font(&spec("Beside", "Regular", 400)));
    service.names(&[&beside]);
    assert!(cat.installed_fonts_changed() && cat.font_services_changed());
    worker.look(&cat, everything);
    assert_eq!(calls.get(), 0, "the store is as it was");

    write(&store_in(&root).join("ofl/new/New.ttf"), font(&spec("New", "Regular", 400)));
    worker.look(&cat, everything);
    assert_eq!(calls.get(), 1);
    assert_eq!(cat.family("New").as_deref(), Some("New"));
    worker.look(&cat, everything);
    assert_eq!(calls.get(), 1, "the store is as the last scan found it");
}

/// Returns once a change gets another modification time than `folder` has: file systems keep times in steps.
#[cfg(feature = "system")]
fn until_time_moves_from(folder: &Path, probe: &Path) {
    let modified = |path: &Path| std::fs::metadata(path).unwrap().modified().unwrap();
    let was = modified(folder);
    loop {
        write(probe, b"probe");
        if modified(probe) != was {
            return;
        }
        std::thread::yield_now();
    }
}

#[cfg(feature = "system")]
#[test]
fn an_app_hears_installs_and_removals_in_its_font_store() {
    let root = temp("store-notices");
    let _remove = RemoveOnDrop(root.clone());
    let store = store_in(&root);
    write(&store.join("ofl/kept/Kept.ttf"), font(&spec("Kept", "Regular", 400)));
    let cat = catalog(&root, &Service::default());
    cat.rescan();
    let (refresh, changes) = store_refresh(&cat);
    refresh.watch_store(HOUR);
    for _ in 0..2 {
        until_time_moves_from(&store.join("ofl"), &root.join("probe"));
        write(&store.join("ofl/new/New.ttf"), font(&spec("New", "Regular", 400)));
        wait_until(&changes, "an install", || cat.family("New").is_some());
        std::fs::remove_dir_all(store.join("ofl/new")).unwrap();
        wait_until(&changes, "a removal", || cat.family("New").is_none());
    }
}

/// The launcher makes the store with the first font it installs. On macOS the watch checks for it instead.
#[cfg(all(feature = "system", not(target_os = "macos")))]
#[test]
fn a_store_watch_hears_its_font_store_being_made() {
    let root = temp("store-made");
    let _remove = RemoveOnDrop(root.clone());
    let store = store_in(&root);
    std::fs::create_dir_all(root.join("home")).unwrap();
    let cat = catalog(&root, &Service::default());
    cat.rescan();
    let minute = Duration::from_secs(60);
    let timing = Timing { interval: minute, backstop: minute, ..TIMING };
    let alive = Arc::new(());
    let mut worker = scoped_worker(Scope::Store, &cat, Arc::downgrade(&alive), timing, |cat: &Catalog| {
        cat.rescan();
    });
    let (tx, inbox) = mpsc::channel();
    worker.folders = Folders::new(tx, Scope::Store);
    // The folder above the missing store is watched once this returns.
    worker.look(&cat, Look { folders: true, service: false });
    write(&store.join("ofl/new/New.ttf"), font(&spec("New", "Regular", 400)));
    wait_for_store_notice(&cat, &mut worker, &inbox);
}

#[cfg(all(feature = "system", not(target_os = "macos"), not(target_arch = "wasm32")))]
#[test]
fn a_store_watch_follows_a_parent_made_before_the_first_watch() {
    let root = temp("store-parent-made");
    let _remove = RemoveOnDrop(root.clone());
    let home = root.join("home");
    std::fs::create_dir_all(&home).unwrap();
    let cat = catalog(&root, &Service::default());
    cat.rescan();
    let minute = Duration::from_secs(60);
    let timing = Timing { interval: minute, backstop: minute, ..TIMING };
    let alive = Arc::new(());
    let mut worker = scoped_worker(Scope::Store, &cat, Arc::downgrade(&alive), timing, |cat: &Catalog| {
        cat.rescan();
    });
    let (tx, inbox) = mpsc::channel();
    worker.folders = Folders::new(tx, Scope::Store);
    let local = home.join(".local");
    let parent = local.clone();
    worker.folders.before_watch = Some(Box::new(move || std::fs::create_dir(parent).unwrap()));
    worker.look(&cat, Look { folders: true, service: false });
    let unrelated = std::fs::canonicalize(local).unwrap().join("unrelated");
    assert!(!worker.folders.hear(&[unrelated]), "The watch did not follow the new parent folder.");
    write(&store_in(&root).join("ofl/new/New.ttf"), font(&spec("New", "Regular", 400)));
    wait_for_store_notice(&cat, &mut worker, &inbox);
}

#[cfg(all(feature = "system", not(target_os = "macos")))]
fn wait_for_store_notice(cat: &Catalog, worker: &mut Worker<impl Fn(&Catalog)>, inbox: &Receiver<Notice>) {
    let looked = worker.looked;
    while cat.family("New").is_none() {
        let look = worker.wait(inbox).unwrap();
        assert_eq!(worker.looked, looked, "The font store did not send a notice before the poll.");
        worker.look(cat, look);
    }
}

/// The rescan that runs can have listed the store before the install, whose notice comes only once.
#[test]
fn an_install_during_an_activations_rescan_is_read_after_it() {
    let root = temp("store-while-running");
    let _remove = RemoveOnDrop(root.clone());
    let cat = catalog(&root, &Service::default());
    cat.rescan();
    let (reached, callbacks) = mpsc::channel();
    let (release, held) = mpsc::channel::<()>();
    let held = Mutex::new(Some(held));
    // Called while the rescan still counts as running. Only the first call waits.
    let on_change: crate::app::OnChange = Arc::new(move |_| {
        let first = held.lock().unwrap().take();
        reached.send(()).unwrap();
        if let Some(held) = first {
            let _ = held.recv();
        }
    });
    let refresh = Arc::new(crate::app::Refresh::new(Arc::clone(&cat), Duration::MAX, Some(on_change)));
    // Folders that were missing, so the change doesn't depend on how fine the file system's times are.
    write(&root.join("usr/share/fonts/Beside.ttf"), font(&spec("Beside", "Regular", 400)));
    assert!(refresh.activated_at(Instant::now()));
    let timeout = Duration::from_secs(60);
    callbacks.recv_timeout(timeout).expect("The activation rescan callback did not run.");

    write(&store_in(&root).join("ofl/new/New.ttf"), font(&spec("New", "Regular", 400)));
    let (waits, waiting) = mpsc::channel();
    refresh.tell_store_wait(waits);
    refresh.watch_store(HOUR);
    waiting.recv_timeout(timeout).expect("The store watch did not wait for the activation rescan.");
    assert_eq!(cat.family("New"), None);
    release.send(()).unwrap();
    callbacks.recv_timeout(timeout).expect("The store rescan callback did not run.");
    assert_eq!(cat.family("New").as_deref(), Some("New"));
}

#[test]
fn a_store_watch_ends_with_what_started_it() {
    let root = temp("store-dropped");
    let _remove = RemoveOnDrop(root.clone());
    let cat = catalog(&root, &Service::default());
    cat.rescan();
    let (refresh, _changes) = store_refresh(&cat);
    refresh.watch_store(HOUR);
    assert_eq!(cat.watch_count(), 1);
    drop(refresh);
    cat.tell_watches(|| Notice::Scanned);
    assert_eq!(cat.watch_count(), 0);
}

#[test]
fn the_thread_of_a_dropped_store_watch_ends() {
    let root = temp("store-thread");
    let _remove = RemoveOnDrop(root.clone());
    let cat = catalog(&root, &Service::default());
    cat.rescan();
    // The thread holds the sender until it ends. The store does not change, so nothing is sent.
    let (held, ended) = mpsc::channel::<()>();
    let watch = start_store(&cat, HOUR, move |_| {
        let _ = held.send(());
    });
    assert_eq!(ended.try_recv(), Err(mpsc::TryRecvError::Empty));
    drop(watch);
    assert_eq!(ended.recv_timeout(Duration::from_secs(60)), Err(RecvTimeoutError::Disconnected));
}

/// The threads have ended when the stop returns, although the watches are still held. A later watch gets no thread.
#[test]
fn a_stopped_catalog_ends_its_watches() {
    let root = temp("watch-stopped");
    let _remove = RemoveOnDrop(root.clone());
    let cat = catalog(&root, &Service::default());
    cat.rescan();
    // Each watch holds its sender until its thread ends. Nothing changes, so nothing is sent.
    let (store, store_ended) = mpsc::channel::<()>();
    let _store = start_store(&cat, HOUR, move |_| {
        let _ = store.send(());
    });
    let (_fonts, fonts_ended) = watch(&cat);
    assert_eq!([&store_ended, &fonts_ended].map(Receiver::try_recv), [Err(mpsc::TryRecvError::Empty); 2]);

    assert!(cat.stop(Duration::from_secs(60)), "the watches end");
    let (_late, late_ended) = watch(&cat);
    assert_eq!([&store_ended, &fonts_ended, &late_ended].map(Receiver::try_recv), [Err(mpsc::TryRecvError::Disconnected); 3]);
}

/// The rescan of an activation runs on a thread of its own, which a stop waits for. The app hears of no change then.
#[test]
fn a_stop_waits_for_the_rescan_of_an_activation() {
    let root = temp("activation-stopped");
    let _remove = RemoveOnDrop(root.clone());
    let (lister, asked, release) = crate::tests::held_lister();
    let cat = Arc::new(Catalog::new(linux_env(&root)).with_font_service(false).with_lister(lister));
    let timeout = Duration::from_secs(60);
    release.send(()).unwrap();
    cat.rescan();
    asked.recv_timeout(timeout).unwrap();
    // A folder that was missing, so the change doesn't depend on how fine the file system's times are.
    write(&root.join("usr/share/fonts/New.ttf"), font(&spec("New", "Regular", 400)));
    let (refresh, changes) = store_refresh(&cat);
    assert!(refresh.activated_at(Instant::now()));
    asked.recv_timeout(timeout).expect("The activation did not rescan.");
    assert!(!cat.stop(Duration::ZERO), "the lister still holds the rescan");

    drop(release);
    assert!(cat.stop(timeout), "the rescan ends");
    assert_eq!((changes.try_recv(), cat.family("New")), (Err(mpsc::TryRecvError::Empty), None));
    assert!(!refresh.activated_at(Instant::now()));
}

/// The rescan of an activation has finished, and the app's own function runs after it on the same thread.
#[test]
fn a_stop_waits_for_what_the_app_does_after_an_activation() {
    let root = temp("activation-change");
    let _remove = RemoveOnDrop(root.clone());
    let cat = catalog(&root, &Service::default());
    cat.rescan();
    write(&root.join("usr/share/fonts/New.ttf"), font(&spec("New", "Regular", 400)));
    let (entered, called) = mpsc::channel();
    let (release, released) = mpsc::channel::<()>();
    let released = Mutex::new(released);
    let on_change: crate::app::OnChange = Arc::new(move |_| {
        let _ = entered.send(());
        let _ = released.lock().unwrap().recv();
    });
    let refresh = Arc::new(crate::app::Refresh::new(Arc::clone(&cat), Duration::MAX, Some(on_change)));
    let timeout = Duration::from_secs(60);
    assert!(refresh.activated_at(Instant::now()));
    called.recv_timeout(timeout).expect("The app did not hear of the font.");
    assert!(!cat.stop(Duration::ZERO), "the app's function still runs");

    drop(release);
    assert!(cat.stop(timeout), "the activation ends");
    assert_eq!(cat.family("New").as_deref(), Some("New"));
}

/// The first scan can have asked the font service before the change.
#[test]
fn a_font_turned_on_during_the_first_scan_is_found_after_it() {
    let root = temp("watch-during");
    let file = root.join("manager/On.ttf");
    write(&file, font(&spec("Turned On", "Regular", 400)));
    let service = Service::default();
    let cat = catalog(&root, &service);
    let timing = Timing { interval: HOUR, backstop: HOUR, quiet: Duration::ZERO, burst: HOUR };
    let alive = Arc::new(());
    let mut worker = worker(&cat, Arc::downgrade(&alive), timing, |_| {});
    // Kept: the watch ends when nothing can tell it anything any more.
    let (tx, inbox) = mpsc::channel();
    look_when_ready(&cat, tx.clone());
    worker.look(&cat, Look { folders: true, service: true });
    cat.rescan();
    service.names(&[&file]);
    let look = worker.wait(&inbox).unwrap();
    worker.look(&cat, look);
    assert_eq!(cat.family("Turned On").as_deref(), Some("Turned On"));
}

#[test]
fn a_burst_of_notices_is_one_rescan_and_an_unchanged_list_none() {
    let root = temp("watch-burst");
    let file = root.join("manager/On.ttf");
    write(&file, font(&spec("Turned On", "Regular", 400)));
    let service = Service::default();
    let cat = catalog(&root, &service);
    cat.rescan();
    let calls = Cell::new(0);
    let timing = Timing { interval: HOUR, backstop: HOUR, quiet: Duration::ZERO, burst: HOUR };
    let alive = Arc::new(());
    let mut worker = worker(&cat, Arc::downgrade(&alive), timing, |_| calls.set(calls.get() + 1));
    let (tx, inbox) = mpsc::channel();
    let mut burst = || {
        for _ in 0..50 {
            tx.send(Notice::Fonts).unwrap();
        }
        let look = worker.wait(&inbox).unwrap();
        assert_eq!(look, Look { folders: true, service: true });
        assert!(inbox.try_recv().is_err(), "one look answers every notice of the burst");
        worker.look(&cat, look);
    };

    let scans = cat.completed_scans();
    burst();
    assert_eq!((cat.completed_scans() - scans, calls.get()), (0, 0), "the list is the same");
    service.names(&[&file]);
    burst();
    assert_eq!((cat.completed_scans() - scans, calls.get()), (1, 1));
    assert_eq!(cat.family("Turned On").as_deref(), Some("Turned On"));
    burst();
    assert_eq!((cat.completed_scans() - scans, calls.get()), (1, 1), "the list is the same again");
}

/// Without a notice the folders are looked at each time, and the font service is asked only after the longer wait.
#[test]
fn a_look_without_a_notice_asks_the_font_service_only_when_it_is_due() {
    let root = temp("watch-backstop");
    let cat = catalog(&root, &Service::default());
    let (_tx, inbox) = mpsc::channel();
    let timing = Timing { interval: Duration::ZERO, backstop: HOUR, quiet: Duration::ZERO, burst: Duration::ZERO };
    // Its folders are not watched, so it waits for `interval`.
    let alive = Arc::new(());
    let mut early = worker(&cat, Arc::downgrade(&alive), timing, |_| {});
    assert_eq!(early.wait(&inbox), Some(Look { folders: true, service: false }));
    let mut due = worker(&cat, Arc::downgrade(&alive), Timing { backstop: Duration::ZERO, ..timing }, |_| {});
    assert_eq!(due.wait(&inbox), Some(Look { folders: true, service: true }));
}

#[test]
fn a_folder_notice_keeps_the_deadline_for_a_look_without_a_notice() {
    let root = temp("watch-notice-deadline");
    let cat = catalog(&root, &Service::default());
    let timing = Timing { interval: HOUR, backstop: HOUR, quiet: Duration::ZERO, burst: HOUR };
    let alive = Arc::new(());
    let mut worker = worker(&cat, Arc::downgrade(&alive), timing, |_| {});
    let looked = worker.looked;
    let (tx, inbox) = mpsc::channel();
    tx.send(Notice::Folders { paths: Vec::new(), lost: false }).unwrap();
    tx.send(Notice::Scanned).unwrap();
    assert_eq!(worker.wait(&inbox), Some(Look { folders: true, service: false }));
    assert_eq!(worker.looked, looked);
    assert!(inbox.try_recv().is_err());
}

#[test]
fn notices_that_keep_coming_do_not_put_off_the_look_at_the_font_service() {
    let root = temp("watch-steady");
    let cat = catalog(&root, &Service::default());
    let (tx, inbox) = mpsc::channel();
    let timing = Timing { interval: Duration::ZERO, backstop: Duration::ZERO, quiet: Duration::ZERO, burst: Duration::ZERO };
    let alive = Arc::new(());
    let mut worker = worker(&cat, Arc::downgrade(&alive), timing, |_| {});
    tx.send(Notice::Scanned).unwrap();
    tx.send(Notice::Scanned).unwrap();
    assert_eq!(worker.wait(&inbox), Some(Look { folders: true, service: true }));
    assert!(inbox.try_recv().is_ok(), "another notice was waiting");
}

#[test]
fn a_dropped_watch_ends_its_wait() {
    let root = temp("watch-dropped");
    let cat = catalog(&root, &Service::default());
    let (tx, inbox) = mpsc::channel();
    let timing = Timing { interval: HOUR, backstop: HOUR, quiet: HOUR, burst: HOUR };
    let alive = Arc::new(());
    let mut worker = worker(&cat, Arc::downgrade(&alive), timing, |_| {});
    tx.send(Notice::Fonts).unwrap();
    drop(Watch { inbox: tx, alive: Some(alive) });
    assert_eq!(worker.wait(&inbox), None);
}

#[test]
fn a_watch_dropped_before_its_thread_starts_looks_at_nothing() {
    let root = temp("watch-dropped-early");
    let cat = catalog(&root, &Service::default());
    cat.rescan();
    write(&root.join("usr/share/fonts/New.ttf"), font(&spec("New", "Regular", 400)));
    let (tx, inbox) = mpsc::channel();
    let calls = Cell::new(0);
    let alive = Arc::new(());
    let worker = worker(&cat, Arc::downgrade(&alive), TIMING, |_| calls.set(calls.get() + 1));
    tx.send(Notice::Scanned).unwrap();
    drop(Watch { inbox: tx, alive: Some(alive) });
    let scans = cat.completed_scans();
    worker.run(&inbox);
    assert_eq!((cat.completed_scans() - scans, calls.get()), (0, 0));
}

#[test]
fn a_dropped_watch_skips_a_look_due_before_stop() {
    let root = temp("watch-dropped-at-deadline");
    let file = root.join("manager/On.ttf");
    write(&file, font(&spec("Turned On", "Regular", 400)));
    let service = Service::default();
    let cat = catalog(&root, &service);
    cat.rescan();
    service.names(&[&file]);
    let (tx, inbox) = mpsc::channel();
    let calls = Cell::new(0);
    let alive = Arc::new(());
    let timing = Timing { interval: Duration::ZERO, backstop: Duration::ZERO, quiet: Duration::ZERO, burst: Duration::ZERO };
    let mut worker = worker(&cat, Arc::downgrade(&alive), timing, |_| calls.set(calls.get() + 1));
    tx.send(Notice::Fonts).unwrap();
    tx.send(Notice::Scanned).unwrap();
    drop(Watch { inbox: tx, alive: Some(alive) });

    let scans = cat.completed_scans();
    let look = worker.wait(&inbox).unwrap();
    assert_eq!(look, Look { folders: true, service: true });
    worker.look(&cat, look);
    assert!(matches!(inbox.try_recv(), Ok(Notice::Scanned)));
    assert!(matches!(inbox.try_recv(), Ok(Notice::Stop)));
    assert_eq!((cat.completed_scans() - scans, calls.get()), (0, 0));
}

#[test]
fn a_watch_dropped_during_a_rescan_makes_no_call() {
    let root = temp("watch-dropped-in-rescan");
    let watch = Arc::new(Mutex::new(None::<Watch>));
    let held = Arc::clone(&watch);
    let cat = Arc::new(Catalog::new(linux_env(&root)).with_font_service(false).with_lister(Arc::new(move || {
        drop(held.lock().unwrap().take());
        Vec::new()
    })));
    cat.rescan();
    let fonts = root.join("app/Fonts");
    write(&fonts.join("New.ttf"), font(&spec("New", "Regular", 400)));
    cat.set_app_dirs(vec![fonts]);
    let (tx, _inbox) = mpsc::channel();
    let calls = Cell::new(0);
    let alive = Arc::new(());
    let mut worker = worker(&cat, Arc::downgrade(&alive), TIMING, |_| calls.set(calls.get() + 1));
    *watch.lock().unwrap() = Some(Watch { inbox: tx, alive: Some(alive) });

    let scans = cat.completed_scans();
    worker.look(&cat, Look { folders: true, service: false });
    assert!(watch.lock().unwrap().is_none());
    assert_eq!((cat.completed_scans() - scans, calls.get()), (1, 0));
}

#[test]
fn adding_a_watch_drops_the_entries_for_closed_watches() {
    let root = temp("watch-entries");
    let cat = catalog(&root, &Service::default());
    cat.rescan();
    let (_kept, _) = watch(&cat);
    assert_eq!(cat.watch_count(), 1);
    for _ in 0..4 {
        let (opened, _) = watch(&cat);
        drop(opened);
        assert_eq!(cat.watch_count(), 2);
    }
}

/// The folder still exists, so nothing else says that its watch has ended.
#[cfg(feature = "system")]
#[test]
fn a_folder_the_system_stopped_watching_is_watched_again_at_the_next_look() {
    let root = std::fs::canonicalize(temp("watch-lost")).unwrap();
    let (lost, kept) = (root.join("a"), root.join("b"));
    std::fs::create_dir_all(&lost).unwrap();
    std::fs::create_dir_all(&kept).unwrap();
    let all = vec![lost.clone(), kept];
    let list = WatchedFolders { roots: all.clone(), all };
    let (nowhere, _) = mpsc::channel();
    for paths in [vec![lost], Vec::new()] {
        let mut folders = Folders::new(nowhere.clone(), Scope::Fonts);
        assert!(folders.follow(&list));
        let covered = folders.cover_all();
        folders.lose(&paths);
        assert!(!folders.cover_all(), "the folders are looked at every interval meanwhile");
        assert!(!folders.follow(&list), "a folder that keeps failing is not tried at once");
        folders.look_again();
        assert!(folders.follow(&list));
        assert_eq!(folders.cover_all(), covered);
    }
}

/// The app's folders are read by the next look, which setting them asks for.
#[test]
fn a_watch_reads_new_app_folders() {
    let root = temp("watch-app");
    write(&root.join("app/Fonts/App.ttf"), font(&spec("App Font", "Regular", 400)));
    let cat = catalog(&root, &Service::default());
    cat.rescan();
    let (_watch, changes) = watch(&cat);
    cat.set_app_dirs(vec![root.join("app/Fonts")]);
    wait_until(&changes, "the app's folder", || cat.family("App Font").is_some());
    cat.set_app_dirs(Vec::new());
    wait_until(&changes, "no app folder", || cat.family("App Font").is_none());
}

/// Each change is made after the change before it was reported, so the watch is waiting for a notice by then.
#[cfg(feature = "system")]
#[test]
fn a_watch_hears_changes_in_the_font_folders() {
    let root = temp("watch-folders");
    let fonts = root.join("usr/share/fonts/test");
    write(&fonts.join("First.ttf"), font(&spec("First", "Regular", 400)));
    let cat = catalog(&root, &Service::default());
    cat.rescan();
    let (_watch, changes) = watch(&cat);

    let deep = fonts.join("new/deeper/Deep.ttf");
    write(&deep, font(&spec("Deep", "Regular", 400)));
    wait_until(&changes, "a font in new subfolders", || cat.family("Deep").is_some());
    // kqueue doesn't report what is written to a file.
    if !cfg!(target_os = "freebsd") {
        write(&deep, font(&spec("Deep Saved Again", "Regular", 400)));
        wait_until(&changes, "a font saved again in place", || cat.family("Deep Saved Again").is_some());
    }
    std::fs::remove_dir_all(fonts.join("new")).unwrap();
    wait_until(&changes, "removed subfolders", || cat.family("Deep").or(cat.family("Deep Saved Again")).is_none());
    write(&deep, font(&spec("Deep", "Regular", 400)));
    wait_until(&changes, "the subfolders made again", || cat.family("Deep").is_some());
}

/// How a font manager turns fonts on and off on Linux: links in a folder of its own in the user's font folder.
#[cfg(all(feature = "system", unix))]
#[test]
fn a_watch_hears_links_made_and_removed_in_a_new_folder() {
    let root = temp("watch-links");
    let user = root.join("home/.local/share/fonts");
    std::fs::create_dir_all(&user).unwrap();
    let file = root.join("library/Linked.ttf");
    write(&file, font(&spec("Linked", "Regular", 400)));
    let cat = catalog(&root, &Service::default());
    cat.rescan();
    let (_watch, changes) = watch(&cat);
    let link = user.join("manager/Linked.ttf");
    std::fs::create_dir(user.join("manager")).unwrap();
    for _ in 0..2 {
        std::os::unix::fs::symlink(&file, &link).unwrap();
        wait_until(&changes, "a new link", || cat.family("Linked").is_some());
        std::fs::remove_file(&link).unwrap();
        wait_until(&changes, "a removed link", || cat.family("Linked").is_none());
    }
}

/// On macOS, or when no folder above it exists, the watch checks for it instead.
#[cfg(all(feature = "system", not(target_os = "macos")))]
#[test]
fn a_watch_hears_a_missing_font_folder_being_made() {
    let root = temp("watch-missing");
    std::fs::create_dir_all(root.join("home")).unwrap();
    let cat = catalog(&root, &Service::default());
    cat.rescan();
    let (_watch, changes) = watch(&cat);
    write(&root.join("home/.local/share/fonts/New.ttf"), font(&spec("New Folder", "Regular", 400)));
    wait_until(&changes, "a font in a folder that was missing", || cat.family("New Folder").is_some());
}

#[cfg(all(feature = "system", target_os = "macos"))]
#[test]
fn a_watch_checks_for_a_missing_font_folder() {
    let root = temp("watch-missing-macos");
    let env = FontEnv { os: Os::MacOs, home: Some(root.join("home")), root, ..FontEnv::default() };
    let missing = crate::font_store_dir(&env).unwrap();
    std::fs::create_dir_all(missing.parent().unwrap()).unwrap();
    let cat = Arc::new(Catalog::new(env).with_font_service(false));
    cat.rescan();
    let (tx, changes) = mpsc::channel();
    let timing = Timing { interval: Duration::ZERO, backstop: HOUR, quiet: Duration::ZERO, burst: HOUR };
    let alive = Arc::new(());
    let mut worker = worker(&cat, Arc::downgrade(&alive), timing, move |_| tx.send(()).unwrap());
    worker.look(&cat, Look { folders: true, service: false });
    assert!(worker.folders.cover_all());
    assert!(worker.folders.missing_roots().contains(&missing));
    let (notices, inbox) = mpsc::channel();
    notices.send(Notice::Scanned).unwrap();
    assert_eq!(worker.wait(&inbox), Some(Look::default()));
    write(&missing.join("New.ttf"), font(&spec("New Folder", "Regular", 400)));

    std::thread::scope(|scope| {
        let catalog = &cat;
        scope.spawn(move || {
            let looked = worker.looked;
            let look = worker.wait(&inbox).unwrap();
            assert_eq!(look, Look { folders: true, service: false });
            assert_eq!(worker.looked, looked);
            worker.look(catalog, look);
        });
        changes.recv().unwrap();
        assert!(cat.family("New Folder").is_some());
    });
}

#[cfg(all(feature = "system", windows))]
#[test]
fn a_watch_checks_for_a_font_folder_on_a_missing_drive() {
    let mut drives = (b'A'..=b'Z').map(|letter| PathBuf::from(format!("{}:\\", char::from(letter))));
    let Some(drive) = drives.find(|drive| std::fs::canonicalize(drive).is_err()) else {
        eprintln!("SKIPPED: every drive letter is in use");
        return;
    };
    let missing = drive.join("Fonts");
    let list = WatchedFolders { roots: vec![missing.clone()], all: vec![missing.clone()] };
    let (notices, _inbox) = mpsc::channel();
    let mut folders = Folders::new(notices, Scope::Fonts);
    folders.follow(&list);
    assert!(folders.missing_roots().contains(&missing));
}

#[cfg(all(feature = "system", not(target_os = "macos")))]
#[test]
fn the_folder_above_a_missing_font_folder_is_heard_only_for_that_folder() {
    let root = std::fs::canonicalize(temp("watch-awaited")).unwrap();
    let missing = root.join("share/fonts");
    let list = WatchedFolders { roots: vec![missing.clone()], all: vec![missing.clone()] };
    let (nowhere, _) = mpsc::channel();
    let mut folders = Folders::new(nowhere, Scope::Fonts);
    assert!(folders.follow(&list), "the folder above it is watched");
    assert!(!folders.follow(&list), "it is watched already");
    assert!(!folders.hear(&[root.join("documents")]));
    assert!(folders.hear(&[root.join("documents"), root.join("share")]));
    std::fs::create_dir_all(&missing).unwrap();
    assert!(folders.follow(&list), "the font folder itself is watched");
    assert!(folders.hear(&[missing.join("Any.ttf")]));
    assert!(folders.hear(&[]), "a notice that doesn't say where");
}

/// A catalog of named files only has no folder to scan and still follows its lister.
#[test]
fn a_catalog_without_font_folders_follows_its_lister() {
    let root = temp("watch-files");
    let file = root.join("On.ttf");
    write(&file, font(&spec("Turned On", "Regular", 400)));
    let service = Service::default();
    let env = FontEnv { os: Os::None, ..FontEnv::default() };
    let cat = Arc::new(Catalog::new(env).with_font_service(false).with_lister(service.lister()));
    cat.rescan();
    let (_watch, changes) = watch(&cat);
    service.names(&[&file]);
    cat.tell_watches(|| Notice::Fonts);
    wait_until(&changes, "the font service's notice", || cat.family("Turned On").is_some());
}
