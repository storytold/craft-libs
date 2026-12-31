//! Tests of the crash log's files. The days are the tests' own.
#![allow(clippy::expect_used, reason = "tests fail by panicking")]

use super::*;

const TODAY: u64 = 20_000;

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("craft-crash-files-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("make the directory");
    dir
}

fn read(path: PathBuf) -> String {
    std::fs::read_to_string(path).expect("read a crash log")
}

// A day has at most two files of the limit's size, with the latest entries whole.
#[test]
fn a_full_file_makes_room_for_the_latest_entries() {
    let dir = temp_dir("full");
    for entry in ["first ", "second ", "third ", "fourth ", "fifth "] {
        append(&dir, TODAY, entry, 14).expect("append");
    }
    assert_eq!(read(dir.join(earlier_name(TODAY))), "third fourth ".to_owned());
    assert_eq!(read(dir.join(name(TODAY))), "fifth ");
    assert_eq!(all(&dir), [dir.join(name(TODAY)), dir.join(earlier_name(TODAY))], "latest entries first");
    // One that alone is over the limit is written to an empty file.
    append(&dir, TODAY + 1, "longer than the limit", 14).expect("append");
    assert_eq!(read(dir.join(name(TODAY + 1))), "longer than the limit");
    let _ = std::fs::remove_dir_all(dir);
}

// Rotation leaves both paths alone if the day's file is gone or has room again.
#[test]
fn rotation_rechecks_the_days_file() {
    let dir = temp_dir("recheck");
    let (today, earlier) = (dir.join(name(TODAY)), dir.join(earlier_name(TODAY)));
    std::fs::write(&earlier, "earlier").expect("write the earlier file");
    move_aside(&dir, TODAY, "next", 8).expect("the day's file is gone");
    assert!(!today.try_exists().expect("check the day's file"));
    assert_eq!(read(earlier.clone()), "earlier");

    std::fs::write(&today, "new").expect("write the day's file");
    move_aside(&dir, TODAY, "next", 8).expect("the day's file has room");
    assert_eq!(read(today), "new");
    assert_eq!(read(earlier), "earlier");
    let _ = std::fs::remove_dir_all(dir);
}

// A file that was over the limit before keeps to it once it is the day's earlier file.
#[test]
fn moving_an_oversized_file_keeps_its_latest_entry() {
    let dir = temp_dir("oversized");
    let older = entry("=== App 1 (unix 1)", "older", "");
    let latest = entry("=== App 1 (unix 2)", "latest", "");
    let next = entry("=== App 1 (unix 3)", "next", "");
    let max = u64::try_from(latest.len() + 1).expect("a small number");
    std::fs::write(dir.join(name(TODAY)), older + &latest).expect("write an oversized file");
    append(&dir, TODAY, &next, max).expect("append");
    assert_eq!(read(dir.join(earlier_name(TODAY))), latest);
    assert_eq!(read(dir.join(name(TODAY))), next);
    let _ = std::fs::remove_dir_all(dir);
}

// While another process holds the lock, the full file stays where it is and still takes the entry.
#[test]
fn a_held_lock_leaves_a_full_file_in_place() {
    let dir = temp_dir("held");
    append(&dir, TODAY, "first ", 8).expect("append");
    let held = HeldFile(craft_atomic::open_lock_file(&dir.join(ROTATE_LOCK)).expect("open the lock"));
    assert!(try_hold(&held.0).expect("lock"));
    append(&dir, TODAY, "second ", 8).expect("append");
    assert_eq!(read(dir.join(name(TODAY))), "first second ");
    drop(held);
    append(&dir, TODAY, "third ", 8).expect("append");
    assert_eq!(read(dir.join(name(TODAY))), "third ");
    let _ = std::fs::remove_dir_all(dir);
}

// Another process can move the file on between its opening and the write. Once is no loss; the second time replaces it.
#[test]
fn an_entry_written_to_a_replaced_file_is_not_kept() {
    let dir = temp_dir("replaced");
    let open_today = || open_with_room(&dir, TODAY, "entry ", 8).expect("open the day's file");
    let move_on = |next: &str| {
        std::fs::rename(dir.join(name(TODAY)), dir.join(earlier_name(TODAY))).expect("move the file aside");
        std::fs::write(dir.join(name(TODAY)), next).expect("start the next file");
    };
    assert!(write_kept(&dir, TODAY, open_today(), "entry ").expect("write"), "nothing moved");
    let file = open_today();
    move_on("second ");
    assert!(write_kept(&dir, TODAY, file, "entry ").expect("write"), "the file is the earlier one");
    assert_eq!(read(dir.join(earlier_name(TODAY))), "entry ");
    let file = open(&dir.join(name(TODAY))).expect("open the day's file");
    move_on("third ");
    move_on("fourth ");
    assert!(!write_kept(&dir, TODAY, file, "entry ").expect("write"), "no name leads to the file");
    assert_eq!(read(dir.join(earlier_name(TODAY))), "third ");
    assert_eq!(read(dir.join(name(TODAY))), "fourth ");
    let _ = std::fs::remove_dir_all(dir);
}

// A file that cannot be moved takes no more: the entry's error lets a repeat try again.
#[test]
fn a_full_file_that_cannot_move_reports_an_error() {
    let dir = temp_dir("stuck");
    std::fs::create_dir_all(dir.join(earlier_name(TODAY)).join("in the way")).expect("block the name");
    append(&dir, TODAY, "first ", 8).expect("append");
    assert!(append(&dir, TODAY, "second ", 8).is_err());
    assert_eq!(read(dir.join(name(TODAY))), "first ");
    let _ = std::fs::remove_dir_all(dir);
}

// The first entry of a day removes the files of far days in both directions, and no other file.
#[test]
fn a_new_day_removes_old_files() {
    let dir = temp_dir("prune");
    let kept = [name(TODAY - 1), earlier_name(TODAY - 1), name(TODAY - 7), "crash-reported.txt".into(), "crash-1.2.log".into(), "app.log".into()];
    let removed = [name(TODAY - 8), earlier_name(TODAY - 8), earlier_name(TODAY - 9), name(TODAY + 8), name(0)];
    for file in kept.iter().chain(&removed) {
        std::fs::write(dir.join(file), "x").expect("write a file");
    }
    append(&dir, TODAY, "entry", 100).expect("append");
    for file in &kept {
        assert!(dir.join(file).exists(), "{file} stays");
    }
    for file in &removed {
        assert!(!dir.join(file).exists(), "{file} goes");
    }
    let _ = std::fs::remove_dir_all(dir);
}

// A file over the limit, which an earlier version could write, keeps the whole entries at its end. The one that takes
// today's entries stays, since another instance can write to it.
#[test]
fn a_file_over_the_limit_keeps_its_latest_entries() {
    let dir = temp_dir("long");
    let entry = |n: u32| format!("=== App 1 (unix {n})\nfailed\n\n");
    let long: String = (1..=9).map(entry).collect();
    let max = u64::try_from(entry(8).len() * 2 + 3).expect("a small number");
    let (today, before) = (dir.join(name(TODAY)), dir.join(name(TODAY - 1)));
    std::fs::write(&today, &long).expect("write a file");
    std::fs::write(&before, &long).expect("write a file");
    std::fs::write(dir.join(name(TODAY - 2)), entry(1)).expect("write a file");
    let one_entry = dir.join(name(TODAY - 3));
    // The limit cuts through one of the two-byte characters.
    let characters = "é".repeat(usize::try_from(max).expect("a small number"));
    let one_entry_text = if max % 2 == 0 { format!("{characters}.") } else { characters };
    std::fs::write(&one_entry, one_entry_text).expect("write a file");
    let held = HeldFile(craft_atomic::open_lock_file(&dir.join(ROTATE_LOCK)).expect("open the lock"));
    assert!(try_hold(&held.0).expect("lock"));
    tidy(&dir, TODAY, max);
    assert_eq!(read(before.clone()), long, "another process moves files");
    drop(held);
    tidy(&dir, TODAY, max);
    assert_eq!(read(today), long);
    assert_eq!(read(before), entry(8) + &entry(9));
    assert_eq!(read(dir.join(name(TODAY - 2))), entry(1), "one within the limit stays as it is");
    let end = read(one_entry);
    assert_eq!(u64::try_from(end.len()), Ok(max - 1), "one long entry keeps the whole characters at its end");
    let _ = std::fs::remove_dir_all(dir);
}

// The line break before an entry is not needed to keep it.
#[test]
fn shortening_keeps_an_entry_at_the_cutoff() {
    let dir = temp_dir("cutoff");
    let path = dir.join(name(TODAY));
    let older = entry("=== App 1 (unix 1)", "older", "");
    let kept = entry("=== App 1 (unix 2)", "first", "") + &entry("=== App 1 (unix 3)", "second", "");
    let max = u64::try_from(kept.len()).expect("a small number");
    std::fs::write(&path, older + &kept).expect("write the entries");
    shorten(&path, max).expect("shorten the file");
    assert_eq!(read(path), kept);
    let _ = std::fs::remove_dir_all(dir);
}

// A process that opened the file before it was moved aside can write to it while it is shortened.
#[test]
fn shortening_keeps_an_entry_written_meanwhile() {
    let dir = temp_dir("meanwhile");
    let path = dir.join(earlier_name(TODAY));
    let [older, latest, late, later] = ["older", "latest", "late", "later"].map(|message| entry("=== App 1 (unix 1)", message, ""));
    std::fs::write(&path, older + &latest).expect("write the entries");
    let writer = open(&path).expect("open the file");
    let again = open(&path).expect("open the file again");
    let max = u64::try_from(latest.len()).expect("a small number");
    shorten_with(&path, max, || {
        assert!(write_kept(&dir, TODAY, writer, &late).expect("write"), "the file still has its name");
    })
    .expect("shorten the file");
    assert_eq!(read(path.clone()), format!("{latest}{late}"));
    assert!(!write_kept(&dir, TODAY, again, &later).expect("write"), "the longer file has no name now");
    assert_eq!(read(path), latest + &late);
    let _ = std::fs::remove_dir_all(dir);
}

// However old it is, the last crash before today stays; and a clock that jumped leaves no more days than a right one.
#[test]
fn the_nearest_day_stays_and_the_days_are_bounded() {
    let dir = temp_dir("nearest");
    for day in [TODAY - 40, TODAY - 90] {
        std::fs::write(dir.join(name(day)), "x").expect("write a file");
    }
    std::fs::write(dir.join(name(TODAY - 30)), "").expect("write an empty file");
    prune(&dir, TODAY);
    assert_eq!(days(&dir), [TODAY - 40], "an empty file is no crash");
    for day in TODAY - 7..=TODAY + 7 {
        std::fs::write(dir.join(name(day)), "x").expect("write a file");
    }
    prune(&dir, TODAY);
    let left = days(&dir);
    assert_eq!(left.len(), KEEP_DAYS + 1, "{left:?}");
    assert!(left.contains(&TODAY), "{left:?}");
    let _ = std::fs::remove_dir_all(dir);
}

// A huge head and message each take one line and leave room for the backtrace.
#[test]
fn an_entry_is_bounded() {
    let head = format!("=== App 1 (unix 1)\n{}", "x".repeat(MAX_FILE_BYTES as usize));
    let entry = entry(&head, &"é\n".repeat(MAX_FILE_BYTES as usize), &"frame\n".repeat(MAX_FILE_BYTES as usize));
    assert!(entry.len() < MAX_FILE_BYTES as usize, "{}", entry.len());
    let mut lines = entry.lines();
    let head = lines.next().expect("entry head");
    let (kept, _) = head.split_once(" [cut, ").expect("head was cut");
    assert!(kept.starts_with("=== App 1 (unix 1)\\nx"));
    assert_eq!(kept.len(), 1025, "1024 bytes plus one byte for the escaped newline");
    let message = lines.next().expect("entry message");
    assert!(message.starts_with("é\\né") && message.contains(" [cut, "));
    assert!(entry.contains("\nframe\nframe\n") && entry.ends_with(" bytes in all]\n\n"));
}
