//! What stays on the disk, for one account and one person.
use super::*;
use craft_artcraft_account::ErrorKind;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

fn at(second: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(second)
}

#[test]
fn accounts_share_nothing_even_when_only_the_case_differs() {
    let folder = tempfile::tempdir().unwrap();
    let open = |id: &str| Records::open(&folders(folder.path()), &Account::new(id, "mira")).unwrap();
    let (small, large) = (open("user_a"), open("user_A"));
    small.allow(Permission::Always, at(10), Actor::Person).unwrap();
    small.set_low_told("2026-12-23").unwrap();
    assert_eq!(small.permission(at(10)), Some(Permission::Always));
    assert_eq!((large.permission(at(10)), large.low_told()), (None, None));
    assert_eq!(std::fs::read_dir(folder.path().join("records")).unwrap().count(), 1);

    let studio = Studio::new();
    studio.started();
    assert!(studio.records_of(&Account::new("user_2", "mira")).jobs().unwrap().jobs.is_empty());
}

#[test]
fn a_permission_ends_by_the_clock() {
    let studio = Studio::new();
    let records = &studio.records;
    assert_eq!(records.permission(at(100)), None);
    let until = Permission::Until(at(3700));
    records.allow(until, at(100), Actor::Person).unwrap();
    for (now, expected) in [(99, None), (100, Some(until)), (3699, Some(until)), (3700, None)] {
        assert_eq!(records.permission(at(now)), expected, "{now}");
    }
    assert_eq!(records.allow(Permission::Once, at(100), Actor::Person).unwrap_err().kind, ErrorKind::InvalidRequest);
    assert_eq!(records.allow(Permission::Always, at(100), Actor::Automation).unwrap_err().kind, ErrorKind::InvalidRequest);
    assert_eq!(records.permission(at(100)), Some(until), "neither changed it");

    records.allow(Permission::Always, at(100), Actor::Person).unwrap();
    // A date past the year 10000. Windows has no `SystemTime` much later than the year 30000.
    assert_eq!(records.permission(at(1 << 38)), Some(Permission::Always));
    records.set_low_told("2026-12-23").unwrap();
    records.forbid().unwrap();
    assert_eq!((records.permission(at(100)), records.low_told().as_deref()), (None, Some("2026-12-23")));
}

#[test]
fn a_settings_file_that_cannot_be_read_allows_nothing() {
    let studio = Studio::new();
    let file = studio.dir().join("account.json");
    let later = r#"{"version":2,"permission":{"kind":"always","from":0}}"#;
    for text in ["", "[", later] {
        std::fs::write(&file, text).unwrap();
        assert_eq!(studio.records.permission(at(100)), None, "{text}");
    }
    let error = studio.records.allow(Permission::Always, at(100), Actor::Person).unwrap_err();
    assert_eq!((error.kind, std::fs::read_to_string(&file).unwrap().as_str()), (ErrorKind::Storage, later));
}

#[test]
fn a_record_that_cannot_be_used_is_counted_and_left_as_it_is() {
    let studio = Studio::new();
    let good = studio.write(json!({ "stage": "refused" }));
    let other = "2".repeat(32);
    let mut newer = record();
    newer["id"] = json!(other);
    let mut texts = vec!["".to_owned(), "{".to_owned(), "x".repeat(300_000)];
    for (field, value) in
        [("version", json!(2)), ("stage", json!("a_new_one")), ("account", json!("user_2")), ("id", json!(ID)), ("price", json!(-1))]
    {
        let mut changed = newer.clone();
        changed[field] = value;
        texts.push(changed.to_string());
    }
    let file = studio.dir().join(format!("{other}.json"));
    for text in texts {
        std::fs::write(&file, &text).unwrap();
        let list = studio.records_of(&mira()).jobs().unwrap();
        let shown: Vec<&JobId> = list.jobs.iter().map(|job| &job.id).collect();
        assert_eq!((shown, list.unreadable), (vec![&good], 1), "{text:.60}");
        let id = JobId::parse(&other).unwrap();
        assert_eq!(studio.records.job(&id).unwrap_err().kind, ErrorKind::Damaged);
        assert_eq!(studio.advance(&id).unwrap_err().kind, ErrorKind::Damaged);
        assert!(studio.records.stop_waiting(&id).is_err());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), text);
    }
    studio.started();
    assert_eq!(studio.paid(), 1, "it holds up nothing");
}

#[test]
fn a_row_can_go_when_nothing_is_open() {
    let studio = Studio::new();
    let job = json!({ "job": "needle_job", "media": "needle_media", "file": "/none.png" });
    let cases = [
        ("sending", "not_yet", false),
        ("started", "not_yet", false),
        ("finished", "not_yet", false),
        ("finished", "failed", true),
        ("saved", "not_yet", false),
        ("saved", "failed", true),
        ("saved", "yes", true),
        ("refused", "not_yet", true),
        ("failed", "not_yet", true),
    ];
    for (stage, private, can_go) in cases {
        let mut record = job.clone();
        record["stage"] = json!(stage);
        record["private"] = json!(private);
        let id = studio.write(record);
        assert_eq!(studio.records.remove(&id).is_ok(), can_go, "{stage}, {private}");
        assert_eq!(studio.records.jobs().unwrap().jobs.is_empty(), can_go, "{stage}, {private}");
        assert!(studio.records.job(&id).unwrap().is_some(), "the record is still there");
    }
}

#[test]
fn erasing_leaves_only_what_is_not_done() {
    let studio = Studio::new();
    let made = studio.follow(&studio.started().id);
    let numbered = |number: u32| format!("{number:032}");
    let job = json!({ "job": "needle_job", "media": "needle_media", "file": "/none.png" });
    let write = |number: u32, change: Value| {
        let mut record = job.clone();
        record["id"] = json!(numbered(number));
        record.as_object_mut().unwrap().extend(change.as_object().unwrap().clone());
        studio.write(record)
    };
    let gone = [
        made.id.clone(),
        write(1, json!({ "stage": "refused" })),
        write(2, json!({ "stage": "failed", "removed": true })),
        write(3, json!({ "stage": "new_try" })),
        write(4, json!({ "stage": "saved", "private": "failed" })),
    ];
    let stay = [
        write(5, json!({ "stage": "sending" })),
        write(6, json!({ "stage": "started" })),
        write(7, json!({ "stage": "saved" })),
        write(8, json!({ "stage": "finished" })),
    ];
    // Before the other account gets a folder too.
    let dir = studio.dir();
    let damaged = dir.join(format!("{}.json", numbered(9)));
    std::fs::write(&damaged, "{").unwrap();
    studio.records.allow(Permission::Always, at(100), Actor::Person).unwrap();
    let theirs = studio.records_of(&Account::new("user_2", "mira"));
    theirs.set_low_told("2026-12-24").unwrap();

    assert_eq!(studio.records.erase().unwrap(), stay.len() + 1);
    for id in &gone {
        assert!(!dir.join(format!("{}.json", id.as_str())).exists(), "{id:?}");
    }
    assert!(stay.iter().all(|id| studio.records.job(id).unwrap().is_some()) && damaged.exists());
    assert_eq!(studio.pictures().len(), 1);
    assert_eq!(studio.records.permission(at(100)), Some(Permission::Always));
    assert_eq!(theirs.low_told().as_deref(), Some("2026-12-24"));
}

#[test]
fn erasing_nothing_makes_no_folder() {
    let folder = tempfile::tempdir().unwrap();
    let records = Records::open(&folders(folder.path()), &mira()).unwrap();
    assert_eq!(records.erase().unwrap(), 0);
    assert!(!folder.path().join("records").exists());
}

#[test]
fn the_record_of_a_removed_row_goes_after_a_month() {
    let studio = Studio::new();
    let id = studio.write(json!({ "stage": "refused", "removed": true }));
    let file = studio.dir().join(format!("{ID}.json"));
    let age = |days: u64| {
        let changed = SystemTime::now() - Duration::from_secs(days * 24 * 60 * 60);
        std::fs::File::options().write(true).open(&file).unwrap().set_modified(changed).unwrap();
        studio.records_of(&mira()).job(&id).unwrap().is_some()
    };
    assert!(age(29));
    assert!(!age(31));
    assert!(!file.exists());
    let id = studio.write(json!({ "stage": "refused" }));
    let changed = SystemTime::now() - Duration::from_secs(400 * 24 * 60 * 60);
    std::fs::File::options().write(true).open(&file).unwrap().set_modified(changed).unwrap();
    assert!(studio.records_of(&mira()).job(&id).unwrap().is_some(), "a row that was not removed stays");
}

#[test]
fn the_record_of_a_removed_row_with_work_left_stays_after_a_month() {
    let job = json!({ "job": "needle_job", "media": "needle_media", "file": "/none.png", "removed": true });
    let cases = [
        // The stage, whether it is private, since when ArtCraft has no such job, and whether work is left.
        ("started", "not_yet", None, true),
        ("finished", "yes", None, true),
        ("finished", "failed", None, true),
        ("saved", "failed", None, true),
        ("saved", "yes", None, false),
        ("failed", "not_yet", Some(100), true),
        ("failed", "not_yet", None, false),
    ];
    for (stage, private, missing_since, work) in cases {
        let studio = Studio::new();
        let mut record = job.clone();
        record["stage"] = json!(stage);
        record["private"] = json!(private);
        record["missing_since"] = json!(missing_since);
        let id = studio.write(record);
        let file = studio.dir().join(format!("{ID}.json"));
        let changed = SystemTime::now() - Duration::from_secs(31 * 24 * 60 * 60);
        std::fs::File::options().write(true).open(&file).unwrap().set_modified(changed).unwrap();
        let next_start = studio.records_of(&mira());
        let expected = if work { vec![id] } else { Vec::new() };
        assert_eq!(next_start.unfinished().unwrap(), expected, "{stage}, {private}, {missing_since:?}");
        assert_eq!(file.exists(), work, "{stage}, {private}, {missing_since:?}");
    }
}

#[test]
fn the_newest_press_comes_first() {
    let studio = Studio::new();
    for (n, pressed_at) in [(1, 30), (2, 50), (3, 40)] {
        studio.write(json!({ "id": format!("{n:032}"), "pressed_at": pressed_at }));
    }
    let times: Vec<i64> = studio.records.jobs().unwrap().jobs.iter().map(|job| job.pressed_at).collect();
    assert_eq!(times, [50, 40, 30]);
}

#[test]
fn there_are_no_folders_without_a_suite_folder() {
    use craft_artcraft_account::SuiteStore;
    use craft_suite_account::{Memory, Store};
    let store = SuiteStore::new(Store::at(None, Memory::new()));
    assert_eq!(Folders::in_suite(&store, "vectorcraft", PathBuf::new()), None);
    let dir = tempfile::tempdir().unwrap();
    let store = SuiteStore::new(Store::at(Some(dir.path().to_owned()), Memory::new()));
    let folders = Folders::in_suite(&store, "vectorcraft", "pictures".into()).unwrap();
    assert_eq!((folders.records, folders.pictures), (dir.path().join("generated/vectorcraft"), "pictures".into()));
    for app in ["", "../up", "a b", "a/b"] {
        assert_eq!(Folders::in_suite(&store, app, PathBuf::new()), None, "{app:?}");
    }
}

#[cfg(unix)]
#[test]
fn only_this_person_can_read_the_records() {
    use std::os::unix::fs::PermissionsExt;
    let studio = Studio::new();
    let id = studio.started().id;
    let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o077;
    assert_eq!((mode(&studio.dir()), mode(&studio.dir().join(format!("{}.json", id.as_str())))), (0, 0));
}
