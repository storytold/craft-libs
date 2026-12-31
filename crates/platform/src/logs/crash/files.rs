//! The crash log's files: `crash-<days since 1970>.log`, and `crash-<days since 1970>.1.log` with the entries before them
//! when the day has more than fit in one file.

use std::fs::{File, OpenOptions};
use std::io::{ErrorKind, Read, Result, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use super::lock;
use crate::logs::{HeldFile, ROTATE_LOCK, try_hold};

/// A file takes no entry of a panic that would make it longer. The entries then go on in an empty one.
pub(super) const MAX_FILE_BYTES: u64 = 512 * 1024;
/// The most bytes of an entry's message.
const MAX_MESSAGE_BYTES: usize = 16 * 1024;
/// The most bytes of an entry's backtrace.
const MAX_BACKTRACE_BYTES: usize = 96 * 1024;
/// How often [`append`] writes an entry that ended up in no file of the day.
const WRITE_TRIES: usize = 2;
/// The files of this many days before today stay.
pub(super) const KEEP_DAYS: usize = 7;

/// The name of the file that takes the entries of `day`.
pub(super) fn name(day: u64) -> String {
    format!("crash-{day}.log")
}

/// The name of the file with the earlier entries of `day`.
pub(super) fn earlier_name(day: u64) -> String {
    format!("crash-{day}.1.log")
}

/// The day in the name of a crash log file.
fn day_of(name: &str) -> Option<u64> {
    let day = name.strip_prefix("crash-")?.strip_suffix(".log")?;
    let day = day.strip_suffix(".1").unwrap_or(day);
    if day.is_empty() || !day.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    day.parse().ok()
}

/// The days that have a file in `dir`, each once, latest first.
fn days(dir: &Path) -> Vec<u64> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut days: Vec<u64> = entries.flatten().filter_map(|entry| day_of(entry.file_name().to_str()?)).collect();
    days.sort_unstable_by(|a, b| b.cmp(a));
    days.dedup();
    days
}

/// The files in `dir`, latest entries first.
pub(super) fn all(dir: &Path) -> Vec<PathBuf> {
    days(dir).into_iter().flat_map(|day| [dir.join(name(day)), dir.join(earlier_name(day))]).filter(|path| path.is_file()).collect()
}

/// Removes the files in `dir` that are too old on the day `today` and shortens those over `max` bytes to their latest
/// entries. A file can be longer when an earlier version of the app wrote it, or many native crashes did. The file that
/// takes the entries of `today` stays as it is, since another instance can write to it at the same time. Failures are
/// ignored.
pub(super) fn tidy(dir: &Path, today: u64, max: u64) {
    prune(dir, today);
    let written = dir.join(name(today));
    let long = |path: &PathBuf| *path != written && std::fs::metadata(path).is_ok_and(|file| file.len() > max);
    let files: Vec<PathBuf> = all(dir).into_iter().filter(long).collect();
    if files.is_empty() {
        return;
    }
    let Some(_guard) = hold_rotation(dir) else { return };
    for path in files {
        let _ = shorten(&path, max);
    }
}

/// Leaves the entries of the file at `path` that start in its last `max` bytes, or those bytes when no entry does. What
/// another process writes to the file meanwhile stays too, also when it takes the file over `max` again.
fn shorten(path: &Path, max: u64) -> Result<()> {
    shorten_with(path, max, || ())
}

/// [`shorten`] with `between` called after the read of the file and before the shorter one takes its place.
fn shorten_with(path: &Path, max: u64, between: impl FnOnce()) -> Result<()> {
    let mut file = File::open(path)?;
    let start = file.metadata()?.len().saturating_sub(max);
    if start == 0 {
        return Ok(());
    }
    // The byte before the cutoff can mark an entry that starts at the cutoff.
    file.seek(SeekFrom::Start(start - 1))?;
    let mut end = Vec::new();
    Read::by_ref(&mut file).take(max.saturating_add(1)).read_to_end(&mut end)?;
    let entry = b"\n=== ";
    let Some((_, tail)) = end.split_first() else { return Ok(()) };
    let first = end.windows(entry.len()).position(|bytes| bytes == entry);
    // Without one, from the first whole character: a continuation byte of UTF-8 starts with the bits 10.
    let first = first.or_else(|| tail.iter().position(|byte| byte & 0xc0 != 0x80));
    between();
    match craft_atomic::atomic_write(path, first.and_then(|at| tail.get(at..)).unwrap_or(tail)) {
        // The shorter file is in place.
        Err(e) if craft_atomic::written_but_not_flushed(&e) => {}
        written => written?,
    }
    // An entry written before the replacement counts as kept (see `write_kept`), so what the longer file got after the
    // read goes to the shorter one. One written later finds that no name leads to its file and is written again.
    let mut late = Vec::new();
    file.read_to_end(&mut late)?;
    if late.is_empty() {
        return Ok(());
    }
    OpenOptions::new().append(true).open(path)?.write_all(&late)
}

/// Removes the files of days more than [`KEEP_DAYS`] from `today`. The nearest day to it with an entry stays at any
/// distance: an app that was not started for weeks can still show its last crash. A clock that was wrong can have made
/// files of later days, so the distance counts in both directions.
fn prune(dir: &Path, today: u64) {
    let mut others = days(dir);
    others.retain(|day| *day != today);
    others.sort_by_key(|day| day.abs_diff(today));
    // A full disk can have left an empty file.
    let has_entry = |file: String| std::fs::metadata(dir.join(file)).is_ok_and(|file| file.len() > 0);
    let last = others.iter().copied().find(|day| has_entry(name(*day)) || has_entry(earlier_name(*day)));
    for (at, day) in others.into_iter().enumerate() {
        let near = usize::try_from(day.abs_diff(today)).is_ok_and(|distance| distance <= KEEP_DAYS);
        if Some(day) != last && (at >= KEEP_DAYS || !near) {
            let _ = std::fs::remove_file(dir.join(name(day)));
            let _ = std::fs::remove_file(dir.join(earlier_name(day)));
        }
    }
}

/// Writes `head` and `message` on one line each, followed by `backtrace`. Cuts long fields.
pub(super) fn entry(head: &str, message: &str, backtrace: &str) -> String {
    let head = cut(head, 1024);
    let head = crate::logs::one_line(&head);
    let message = cut(message, MAX_MESSAGE_BYTES);
    let backtrace = cut(backtrace, MAX_BACKTRACE_BYTES);
    format!("{head}\n{}\n{backtrace}\n\n", crate::logs::one_line(&message))
}

/// `text`, or its first `max` bytes and a note.
fn cut(text: &str, max: usize) -> std::borrow::Cow<'_, str> {
    if text.len() <= max {
        return text.into();
    }
    let kept = text.get(..text.floor_char_boundary(max)).unwrap_or_default();
    format!("{kept} [cut, {} bytes in all]", text.len()).into()
}

/// Appends `entry` to the file of `day` in `dir`, which is created when it is missing. A file that `entry` would make
/// longer than `max` bytes becomes the day's earlier file first. The first entry of a day removes old files. An error
/// when other processes moved the file on twice during each try, so that no file of the day has the entry.
pub(super) fn append(dir: &Path, day: u64, entry: &str, max: u64) -> Result<()> {
    // Two threads that panic at once move a full file aside once.
    static WRITING: Mutex<()> = Mutex::new(());
    let _writing = lock(&WRITING);
    std::fs::create_dir_all(dir)?;
    for _ in 0..WRITE_TRIES {
        if write_kept(dir, day, open_with_room(dir, day, entry, max)?, entry)? {
            return Ok(());
        }
    }
    Err(std::io::Error::other("the crash log was replaced during the write"))
}

/// Writes `entry` to `file`, the file of `day` when it was opened. Whether the day still has that file: another process
/// can have moved it aside, and then the one after it over it. No lock keeps that process out, since a crash must not
/// wait for one. `false` also when that process shortened the moved file meanwhile, with or without `entry` in the part it
/// kept: an entry can be there twice, but is not lost.
fn write_kept(dir: &Path, day: u64, mut file: File, entry: &str) -> Result<bool> {
    // One write: a log that takes no more bytes gets no start of an entry for each try.
    file.write_all(entry.as_bytes())?;
    // The day's name first: a file that moves between the two looks goes to the earlier name.
    Ok([name(day), earlier_name(day)].iter().any(|name| craft_atomic::is_named_by(&dir.join(name), &file)))
}

/// Opens the file of `day` in `dir` for `entry`, after a full one was moved aside.
fn open_with_room(dir: &Path, day: u64, entry: &str, max: u64) -> Result<File> {
    let path = dir.join(name(day));
    let mut file = open(&path)?;
    let len = file.metadata()?.len();
    if len == 0 {
        tidy(dir, day, max);
    } else if is_full(len, entry, max) {
        drop(file);
        move_aside(dir, day, entry, max)?;
        file = open(&path)?;
    }
    Ok(file)
}

fn open(path: &Path) -> Result<File> {
    OpenOptions::new().create(true).append(true).open(path)
}

fn is_full(len: u64, entry: &str, max: u64) -> bool {
    len.saturating_add(u64::try_from(entry.len()).unwrap_or(u64::MAX)) > max
}

/// Takes [`ROTATE_LOCK`] in `dir` without waiting; `None` while another process has it. A file system without locks gives
/// `Some(None)`.
fn hold_rotation(dir: &Path) -> Option<Option<HeldFile>> {
    let Ok(file) = craft_atomic::open_lock_file(&dir.join(ROTATE_LOCK)).map(HeldFile) else { return Some(None) };
    match try_hold(&file.0) {
        Ok(true) => Some(Some(file)),
        Ok(false) => None,
        Err(_) => Some(None),
    }
}

/// Makes the full file of `day` its earlier file, in place of the one before it. While another process holds
/// [`ROTATE_LOCK`], which can be to do the same, the file stays and takes one entry more: no crash goes unrecorded for a
/// file that is a little over the limit.
fn move_aside(dir: &Path, day: u64, entry: &str, max: u64) -> Result<()> {
    let Some(_guard) = hold_rotation(dir) else { return Ok(()) };
    let path = dir.join(name(day));
    // Another process can have moved the file since this one read its length.
    let moved = std::fs::metadata(&path).and_then(|file| {
        let len = file.len();
        if is_full(len, entry, max) {
            let earlier = dir.join(earlier_name(day));
            std::fs::rename(&path, &earlier)?;
            if len > max {
                let _ = shorten(&earlier, max);
            }
        }
        Ok(())
    });
    match moved {
        Err(e) if e.kind() != ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

#[cfg(test)]
#[path = "files_tests.rs"]
mod files_tests;
