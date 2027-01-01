//! Moving a legacy recovery folder into the new one, without ever replacing anything.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{BufRead as _, BufReader};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant, SystemTime};

/// The lock file, beside the recovery folder, that keeps two launches from moving the same copies.
const LOCK: &str = "recovery-migration.lock";

/// How long a launch waits for another one's move.
pub(super) const WAIT: Duration = Duration::from_secs(5);

/// Suffix of a copy staged for publishing: disposable, the original still exists.
const STAGED: &str = ".moving";

/// Suffix of an original set aside before linking or copying it. If left behind, it is put back
/// because it may be the only copy.
const HELD: &str = ".held";

/// Suffix of an empty file set aside to be looked at once more before it is removed. If left behind, it is put back
/// unless it is still an old empty file: another program can have given the name a copy just before.
const CHECKED: &str = ".checked";

/// How long an empty file at the name of a held original stays: a running program can have just made it to write to it.
const NEW_FILE: Duration = Duration::from_secs(60);

/// How deep [`copy_tree`] follows folders.
const MAX_COPY_DEPTH: u32 = 16;

/// Migration locks of the old folders this process uses, kept until it ends.
static KEPT_LOCKS: std::sync::Mutex<Vec<std::fs::File>> = std::sync::Mutex::new(Vec::new());

pub(super) fn adopt_waiting(legacy: &Path, dir: &Path, wait: Duration) -> PathBuf {
    // A copy set aside in the new folder has nothing in the old one that would bring a later launch back to it.
    let held_aside = || {
        legacy.parent().is_some_and(|p| !side_entries(p, legacy, HELD).is_empty()) || side_parts(dir, CHECKED).is_ok_and(|parts| !parts.is_empty())
    };
    if legacy == dir || (!legacy.is_dir() && !held_aside()) {
        return dir.to_path_buf();
    }
    // An empty old folder has nothing to move (`remove_dir` only removes an empty one).
    if !held_aside() && std::fs::remove_dir(legacy).is_ok() {
        return dir.to_path_buf();
    }
    let unmoved = || if dir.exists() || !legacy.is_dir() { dir.to_path_buf() } else { legacy.to_path_buf() };
    let Some(parent) = dir.parent() else { return unmoved() };
    let lock_path = parent.join(LOCK);
    let lock = match super::recovery::create_private_dir(parent).and_then(|()| craft_atomic::open_lock_file(&lock_path)) {
        Ok(lock) => lock,
        // An earlier version locks the file that a link here names, so it can be moving: never write to the old folder.
        Err(_) if std::fs::symlink_metadata(&lock_path).is_ok_and(|m| m.file_type().is_symlink()) => return dir.to_path_buf(),
        // No lock file means no other process can be moving: the old folder is safe to use.
        Err(_) => return unmoved(),
    };
    let deadline = Instant::now() + wait;
    loop {
        match lock.try_lock() {
            Ok(()) => break,
            Err(std::fs::TryLockError::WouldBlock) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(50)),
            // Another process is moving and may yet remove the old folder: never write there.
            Err(std::fs::TryLockError::WouldBlock) => return dir.to_path_buf(),
            // Locking fails for every process here alike, so none can be moving.
            Err(std::fs::TryLockError::Error(_)) => return unmoved(),
        }
    }
    // The lock file stays (removing it would race a process about to lock it); the OS
    // releases the lock when `lock` is dropped or the process ends.
    let used = adopt_locked(legacy, dir);
    if used == legacy {
        // This process writes to the old folder: it keeps the lock for as long as it runs, so
        // no other launch moves (and removes) the folder under it.
        KEPT_LOCKS.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push(lock);
    }
    used
}

/// The move itself, under the lock. First what a process that ended mid-move left is tidied:
/// originals it set aside are put back, copies it staged are removed. An empty `legacy` is
/// then just removed. Otherwise the whole folder moves if `dir` doesn't exist yet and no part in
/// `legacy` is still held; when both exist, or a new `dir` was made because of a held part, each
/// copy moves as a whole (copy first, sidecar last) unless `dir` already has either part, and one
/// that stays is left in `legacy` untouched.
fn adopt_locked(legacy: &Path, dir: &Path) -> PathBuf {
    adopt_locked_with(legacy, dir, |path| remove_if_old(path, SystemTime::now()))
}

/// Removes the empty file `path` unless it changed less than [`NEW_FILE`] before `now`. The file is set aside and looked
/// at again first, so a copy that another program gives the name meanwhile is put back.
fn remove_if_old(path: &Path, now: SystemTime) -> std::io::Result<()> {
    remove_if_old_with(path, now, |path, aside| std::fs::rename(path, aside))
}

/// [`remove_if_old`] with `set_aside` to rename the file.
fn remove_if_old_with(path: &Path, now: SystemTime, set_aside: impl FnOnce(&Path, &Path) -> std::io::Result<()>) -> std::io::Result<()> {
    is_old_and_empty(path, now)?;
    let aside = side_path(path, CHECKED)?;
    set_aside(path, &aside)?;
    remove_checked(&aside, path, now)
}

/// Removes `aside`, the file set aside from `path`, or puts it back when it is no old empty file. When `path` is taken
/// again, `aside` stays.
fn remove_checked(aside: &Path, path: &Path, now: SystemTime) -> std::io::Result<()> {
    let removed = is_old_and_empty(aside, now).and_then(|()| std::fs::remove_file(aside));
    if removed.is_err() {
        put_back(aside, path);
    }
    removed
}

/// An error unless `path` is an empty file that changed at least [`NEW_FILE`] before `now`. A time after `now` counts by
/// its distance too, or a wrong clock would keep the file for good.
fn is_old_and_empty(path: &Path, now: SystemTime) -> std::io::Result<()> {
    let changed = std::fs::symlink_metadata(path)?.modified()?;
    let age = now.duration_since(changed).unwrap_or_else(|ahead| ahead.duration());
    if age < NEW_FILE {
        return Err(std::io::Error::other(format!("{} was just made", path.display())));
    }
    if !is_empty_file(path) {
        return Err(std::io::Error::other(format!("{} is not an empty file", path.display())));
    }
    Ok(())
}

/// [`adopt_locked`] with `remove` to remove an empty file that an unfinished move left.
fn adopt_locked_with(legacy: &Path, dir: &Path, remove: impl Fn(&Path) -> std::io::Result<()>) -> PathBuf {
    if let Some(parent) = legacy.parent() {
        for held in side_entries(parent, legacy, HELD) {
            put_back(&held, legacy);
        }
    }
    let still_held = put_back_parts(legacy, dir, remove);
    for folder in [dir.parent(), Some(dir)].into_iter().flatten() {
        remove_stale_staging(folder);
    }
    // Another process may have finished the move while this one waited.
    if !legacy.is_dir() {
        return dir.to_path_buf();
    }
    if std::fs::remove_dir(legacy).is_ok() {
        return dir.to_path_buf();
    }
    let mut made_for_held = false;
    if !dir.exists() {
        // The common case: the whole folder moves at once. A held part would be lost from sight in `dir`, because only
        // those in the old folder are put back, and an empty file at the name of a copy set aside would be offered there.
        // So then the other copies move one by one.
        let made = if still_held { super::recovery::create_new_private_dir(dir) } else { move_path(legacy, dir) };
        match made {
            Ok(()) if still_held => made_for_held = true,
            Ok(()) => return dir.to_path_buf(),
            // Another program made `dir` meanwhile: the copies move into it, but not through a link.
            Err(_) if std::fs::symlink_metadata(dir).is_ok_and(|meta| meta.is_dir()) => {}
            Err(_) if legacy.is_dir() => return legacy.to_path_buf(),
            Err(_) => return dir.to_path_buf(),
        }
    }
    let all_moved = move_entries(legacy, dir);
    // Only an emptied folder goes; anything that couldn't move stays for a later launch.
    let _ = std::fs::remove_dir(legacy);
    // When the other copies can't move one by one either, they are offered from the old folder (`remove_dir` only removes
    // an empty one).
    if made_for_held && !all_moved && std::fs::remove_dir(dir).is_ok() { legacy.to_path_buf() } else { dir.to_path_buf() }
}

/// Puts back the parts that a per-copy move to `dir` set aside inside `legacy`. On a volume without hard links, that
/// move can have left an empty file at the new name, and a return that was cut short one at the old name. `remove` removes
/// it: a copy is written under another name first, so an empty file at its name is no copy. While the empty file is
/// there the part stays held, or a later launch would take the file for a copy. A copy with a newer one at its old name
/// gets a free key. The sidecars go first, because they say which copy a key belongs to. Returns whether a part is still
/// held or set aside in `legacy`, or can be because the names there can't be read.
fn put_back_parts(legacy: &Path, dir: &Path, remove: impl Fn(&Path) -> std::io::Result<()>) -> bool {
    let listed = side_parts(legacy, HELD);
    let mut still_held = listed.is_err();
    let held_parts = listed.unwrap_or_default();
    let names_of = |original: &str| [dir.join(original), legacy.join(original)];
    for (held, original) in &held_parts {
        for reserved in names_of(original).iter().filter(|name| is_reserved(held, name)) {
            let _ = remove(reserved);
        }
    }
    for sidecars in [true, false] {
        // A launch that ended while it looked at such an empty file left it aside. When it is a copy, it is newer than the
        // held part, so it gets the name first.
        still_held |= put_back_checked(legacy, sidecars, [legacy, dir], &remove);
        put_back_checked(dir, sidecars, [legacy, dir], &remove);
        for (held, original) in held_parts.iter().filter(|(_, original)| is_sidecar(original) == sidecars) {
            if !names_of(original).iter().any(|name| is_reserved(held, name)) {
                put_back_or_rename(held, &legacy.join(original), [legacy, dir]);
            }
            still_held |= std::fs::symlink_metadata(held).is_ok();
        }
    }
    still_held
}

/// Puts back the files set aside with [`CHECKED`] in `folder`, one of the two `folders`, or removes an old empty one: the
/// sidecars when `sidecars` says so, else the copies. Returns whether one is still set aside.
fn put_back_checked(folder: &Path, sidecars: bool, folders: [&Path; 2], remove: impl Fn(&Path) -> std::io::Result<()>) -> bool {
    let mut still_aside = false;
    for (aside, original) in side_parts(folder, CHECKED).unwrap_or_default().into_iter().filter(|(_, original)| is_sidecar(original) == sidecars) {
        let original = folder.join(original);
        // A return that was cut short can have left an empty file here too.
        if is_reserved(&aside, &original) {
            let _ = remove(&original);
        }
        if is_old_and_empty(&aside, SystemTime::now()).and_then(|()| std::fs::remove_file(&aside)).is_err() {
            put_back_or_rename(&aside, &original, folders);
        }
        still_aside |= std::fs::symlink_metadata(&aside).is_ok();
    }
    still_aside
}

/// Whether the file name `name` is that of a sidecar.
fn is_sidecar(name: &str) -> bool {
    name.ends_with(".json")
}

/// Puts `kept`, a file set aside from `original`, back. When its key belongs to another copy by now, it gets one that no
/// file in `folders` has instead. Both then move and are offered. A copy that can't get one stays set aside, and so does
/// one beside another copy while their sidecar is set aside too. One that has another name in `folders` already, with which
/// it is offered, only loses the name `kept`. When it is offered only with its sidecar, the sidecar moves there first, so
/// an end between the two leaves `kept` for the next launch. The sidecar stays when it describes a newer copy.
fn put_back_or_rename(kept: &Path, original: &Path, folders: [&Path; 2]) {
    // The other names under which the store would offer another copy.
    let mut hidden = Vec::new();
    let is_offered = other_names(kept, original, folders).into_iter().flatten().any(|other| {
        let is_hidden = has_key_of_another(&other);
        if is_hidden {
            hidden.push(other);
        }
        !is_hidden
    });
    if is_offered || !is_outdone(kept, original) && hidden.iter().any(|other| move_sidecar(original, other)) {
        let _ = std::fs::remove_file(kept);
        return;
    }
    let is_beside = is_beside_another(kept, original);
    if (is_beside || !hidden.is_empty()) && is_sidecar_aside(original) {
        return;
    }
    if !is_beside {
        put_back(kept, original);
    }
    if (is_beside || is_outdone(kept, original))
        && let Ok(name) = free_name(original, folders)
    {
        let _ = craft_atomic::rename_new(kept, &original.with_file_name(name));
    }
}

/// Whether the sidecar of the copy `original` is set aside in its folder, and no other one with contents has its name yet.
fn is_sidecar_aside(original: &Path) -> bool {
    let (Some(folder), Some(name)) = (original.parent(), original.file_name().and_then(|name| name.to_str())) else { return false };
    let sidecar = format!("{}.json", name.split_once('.').map_or(name, |(key, _)| key));
    let is_its = |name: &String| [HELD, CHECKED].iter().any(|suffix| side_of(name, suffix) == Some(&*sidecar)) && has_contents(&folder.join(name));
    !has_contents(&folder.join(&sidecar)) && names_in(folder).is_ok_and(|names| names.iter().any(is_its))
}

/// The other names in `folders`, the old one and the new one, that a move of `original` gives and that the copy `kept` has:
/// its own, or for a copy, one of [`free_name`]. A move that could not remove the name `kept` leaves the same file at both.
/// One that had to copy the file and was cut short before it removed `kept` leaves the same contents. A symbolic link is no
/// such name, and neither is an empty file. Nothing moves out of the new folder, so a file set aside there has other names
/// only there. The contents of a file are read when the iterator comes to it. `None` when `kept` is empty or can't be read.
fn other_names(kept: &Path, original: &Path, folders: [&Path; 2]) -> Option<impl Iterator<Item = PathBuf>> {
    let (stem, kind) = original.file_name()?.to_str()?.split_once('.')?;
    // Before the open: that of a FIFO waits until something writes to it.
    if !has_contents(kept) {
        return None;
    }
    let file = std::fs::File::open(kept).ok()?;
    // A sidecar gets no free key. The store lists no key with other characters.
    let is_from_move = move |name: &str| {
        name.split_once('.').is_some_and(|(key, extension)| {
            let is_free_name = || key.strip_prefix(stem).is_some_and(|rest| rest.starts_with('-')) && super::recovery::sanitize_key(key) == key;
            extension == kind && (key == stem || kind != "json" && is_free_name())
        })
    };
    let is_same = move |path: &PathBuf| {
        path != original && has_contents(path) && (craft_atomic::is_named_by(path, &file) || has_same_contents(kept, path).unwrap_or(false))
    };
    let paths_in = move |folder: &Path| -> Vec<PathBuf> {
        names_in(folder).unwrap_or_default().iter().filter(|name| is_from_move(name)).map(|name| folder.join(name)).collect()
    };
    Some(folders.into_iter().skip_while(move |folder| original.parent() != Some(*folder)).flat_map(paths_in).filter(is_same))
}

/// Moves the sidecar of `original` to its moved copy `moved`, which has the same name in the new folder. False, with the
/// sidecar where it was or set aside, when it does not name the copy's extension or can't move, as when another sidecar is
/// there.
fn move_sidecar(original: &Path, moved: &Path) -> bool {
    let sidecar_of = |copy: &Path| {
        let (key, _) = copy.file_name()?.to_str()?.split_once('.')?;
        Some(copy.with_file_name(format!("{key}.json")))
    };
    let (Some(from), Some(to)) = (sidecar_of(original), sidecar_of(moved)) else { return false };
    original.file_name() == moved.file_name() && is_named_by_sidecar(original) && move_path(&from, &to).is_ok()
}

/// Whether two files have the same contents. Files of another length are not read.
fn has_same_contents(one: &Path, other: &Path) -> std::io::Result<bool> {
    let (one, other) = (std::fs::File::open(one)?, std::fs::File::open(other)?);
    if one.metadata()?.len() != other.metadata()?.len() {
        return Ok(false);
    }
    let (mut one, mut other) = (BufReader::new(one), BufReader::new(other));
    loop {
        let (left, right) = (one.fill_buf()?, other.fill_buf()?);
        let length = left.len().min(right.len());
        if length == 0 {
            return Ok(left.len() == right.len());
        }
        if left[..length] != right[..length] {
            return Ok(false);
        }
        one.consume(length);
        other.consume(length);
    }
}

/// Whether the copy `kept` has contents and at its free name `original` would share its key with a copy that has another
/// extension.
fn is_beside_another(kept: &Path, original: &Path) -> bool {
    has_contents(kept) && std::fs::symlink_metadata(original).is_err() && has_key_of_another(original)
}

/// Whether the folder of the copy `path` has one with the same key and another extension. Only one of the two would be
/// offered, and both are removed with it. The key belongs to `path` when the sidecar names its extension.
fn has_key_of_another(path: &Path) -> bool {
    let (Some(folder), Some(name)) = (path.parent(), path.file_name().and_then(|name| name.to_str())) else { return false };
    let Some((key, _)) = name.split_once('.').filter(|(_, extension)| *extension != "json") else { return false };
    let is_another = copies_in(folder).is_ok_and(|copies| copies.get(key).is_some_and(|copies| copies.iter().any(|copy| copy != name)));
    is_another && !is_named_by_sidecar(path)
}

/// Whether the sidecar beside the copy `path` can be read and names its extension.
fn is_named_by_sidecar(path: &Path) -> bool {
    let Some((key, extension)) = path.file_name().and_then(|name| name.to_str()?.split_once('.')) else { return false };
    super::recovery::read_sidecar(&path.with_file_name(format!("{key}.json"))).is_some_and(|(side, _)| side.meta.extension == extension)
}

fn has_contents(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|meta| meta.is_file() && meta.len() > 0)
}

/// Whether the copy `kept` has contents and something else than an empty file has its name `original`. A return that
/// could not remove the name `kept` leaves the same file at both, which is no other copy.
fn is_outdone(kept: &Path, original: &Path) -> bool {
    has_contents(kept)
        && std::fs::symlink_metadata(original).is_ok()
        && !is_empty_file(original)
        && std::fs::File::open(kept).is_ok_and(|file| !craft_atomic::is_named_by(original, &file))
}

/// The name of the copy `original` with the first of the keys `<key>-1`, `<key>-2` and so on that no file in `folders`
/// has, one set aside included. An error for a sidecar, which describes nothing without its copy, for a temporary file,
/// and when the names in a folder can't be read.
fn free_name(original: &Path, folders: [&Path; 2]) -> std::io::Result<String> {
    let name = original.file_name().and_then(|name| name.to_str()).unwrap_or_default();
    let Some((key, extension)) = name.split_once('.').filter(|(key, extension)| !key.is_empty() && *extension != "json") else {
        return Err(std::io::Error::other(format!("{} is not the name of a recovery copy", original.display())));
    };
    let mut taken = BTreeSet::new();
    for folder in folders {
        taken.extend(keys_in(folder)?);
    }
    let free = (1_u32..).map(|n| format!("{key}-{n}")).find(|key| !taken.contains(&key.to_lowercase()));
    free.map(|key| format!("{key}.{extension}")).ok_or_else(|| already_exists(original))
}

/// The keys of the files in `folder`, those set aside included.
fn keys_in(folder: &Path) -> std::io::Result<BTreeSet<String>> {
    Ok(names_in(folder)?.iter().map(|name| key_of([HELD, CHECKED].iter().find_map(|suffix| side_of(name, suffix)).unwrap_or(name))).collect())
}

/// The key of the file name `name`, without a difference of upper and lower case, as on most volumes of Windows and macOS.
fn key_of(name: &str) -> String {
    name.split_once('.').map_or(name, |(key, _)| key).to_lowercase()
}

/// Whether `to` is an empty file, as a move of the original `held` leaves when it is cut short on a volume without hard
/// links. An original that is empty too needs no such check.
fn is_reserved(held: &Path, to: &Path) -> bool {
    is_empty_file(to) && !is_empty_file(held)
}

pub(super) fn is_empty_file(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|meta| meta.is_file() && meta.len() == 0)
}

/// Whether `path`, or what a link there leads to, is a folder, a FIFO or another thing that is no file. It is no recovery
/// copy, whatever its name is, and reading a FIFO could wait for good.
pub(super) fn is_no_file(path: &Path) -> bool {
    std::fs::metadata(path).is_ok_and(|meta| !meta.is_file())
}

/// Moves each copy of `from` into `to` (both folders): the copy first, then its sidecar,
/// skipped if `to` has any part. What is no file ([`is_no_file`]) stays, and hides a copy in `from` only when it has the
/// copy's own name in `to`. The parts of a key stay together while one of them is held or set aside and its name is
/// free or an empty file, also when the key has a copy with another extension. [`parts_beside`] says what moves beside a
/// copy with another extension in `to`. Temp files of an interrupted write go along too. Nothing moves when the names in
/// one of the folders can't be read. Returns whether no move of a copy or sidecar failed; a skipped one is no failure.
fn move_entries(from: &Path, to: &Path) -> bool {
    let (Ok(names), Ok(there)) = (names_in(from), copies_in(to)) else { return false };
    let mut all_moved = true;
    let mut keys: BTreeMap<String, Vec<String>> = BTreeMap::new();
    // The keys with a part held or set aside that has no other file with contents at its name, and those with a sidecar in
    // `to` where `from` has no file at that name.
    let mut held = BTreeSet::new();
    let mut temps = Vec::new();
    for name in names {
        if name.starts_with('.') {
            let original = [HELD, CHECKED].iter().find_map(|suffix| side_of(&name, suffix));
            if let Some((original, (stem, _))) = original.and_then(|original| Some((original, original.split_once('.')?))) {
                let original = from.join(original);
                if std::fs::symlink_metadata(&original).is_err() || is_empty_file(&original) {
                    held.insert(stem.to_owned());
                }
            } else if name.ends_with(".craft_tmp") {
                temps.push(name);
            }
        } else if let Some((stem, _)) = name.split_once('.') {
            if !is_no_file(&from.join(&name)) {
                keys.entry(stem.to_owned()).or_default().push(name);
            } else if is_sidecar(&name) && std::fs::symlink_metadata(to.join(&name)).is_ok() {
                // The sidecar in `to` would describe a copy that moves beside it.
                held.insert(stem.to_owned());
            }
        }
    }
    for (key, mut parts) in keys {
        if held.contains(&key) || parts.iter().any(|p| std::fs::symlink_metadata(to.join(p)).is_ok()) {
            continue;
        }
        parts = parts_beside(from, to, &key, parts, there.get(&key).map_or(&[], Vec::as_slice));
        // A sidecar must never move without its copy.
        parts.sort_by_key(|p| is_sidecar(p));
        for part in &parts {
            if move_path(&from.join(part), &to.join(part)).is_err() {
                all_moved = false;
                break;
            }
        }
    }
    for name in temps {
        let _ = move_path(&from.join(&name), &to.join(&name));
    }
    all_moved
}

/// The names of the recovery copies in `folder` by key, without sidecars, locks, empty files and what is no file. One set aside with
/// [`CHECKED`] counts under its own name, which it gets back.
fn copies_in(folder: &Path) -> std::io::Result<BTreeMap<String, Vec<String>>> {
    let mut copies: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for name in names_in(folder)? {
        let original = side_of(&name, CHECKED).unwrap_or(&name);
        if let Some((key, extension)) = original.split_once('.')
            && !key.is_empty()
            && !["json", "lock"].contains(&extension)
            && !is_empty_file(&folder.join(&name))
            && !is_no_file(&folder.join(&name))
        {
            copies.entry(key.to_owned()).or_default().push(original.to_owned());
        }
    }
    Ok(copies)
}

/// Those of `parts`, the files of `key` in `from`, that move beside the copies `there` of that key in `to`. Of two copies
/// with one key only one is offered, and both are removed with it, so a copy waits in `from` while `to` has one with
/// another extension. A sidecar whose copy moved before a move was cut short follows it, also when only that copy is there
/// and is still set aside. It waits while its copy is neither among `parts` nor in `to` and `to` has an empty file of the
/// key: the store would offer that one with it. A sidecar that can't be read hides no copy, so it moves when it is alone.
fn parts_beside(from: &Path, to: &Path, key: &str, mut parts: Vec<String>, there: &[String]) -> Vec<String> {
    let sidecar = format!("{key}.json");
    let described = super::recovery::read_sidecar(&from.join(&sidecar)).map(|(side, _)| format!("{key}.{}", side.meta.extension));
    // What stays in `from` keeps the sidecar that describes it.
    if described.as_ref().is_some_and(|copy| is_no_file(&from.join(copy))) {
        parts.retain(|part| *part != sidecar);
    }
    let is_of_key = |name: &String| name.split_once('.').is_some_and(|(of, _)| of == key);
    let has_empty = || names_in(to).is_ok_and(|names| names.iter().any(|name| is_of_key(name) && is_empty_file(&to.join(name))));
    if described.as_ref().is_some_and(|copy| !parts.contains(copy) && !has_contents(&to.join(copy))) && has_empty() {
        parts.retain(|part| *part != sidecar);
    }
    if there.iter().all(|copy| parts.contains(copy)) {
        return parts;
    }
    let follows = match described {
        Some(copy) => there.contains(&copy) && (there.len() == 1 || std::fs::symlink_metadata(to.join(copy)).is_ok()),
        None => parts == [sidecar.as_str()],
    };
    if follows && parts.contains(&sidecar) { vec![sidecar] } else { Vec::new() }
}

fn already_exists(path: &Path) -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::AlreadyExists, format!("{} already exists", path.display()))
}

/// A path beside `of`, named `.<name>.<pid>-<n><suffix>`, that no other call uses and that holds nothing: an ended
/// process with the same id can have left an original there.
fn side_path(of: &Path, suffix: &str) -> std::io::Result<PathBuf> {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let parent = of.parent().ok_or_else(|| std::io::Error::other(format!("{} has no parent folder", of.display())))?;
    let name = of.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    loop {
        let path = parent.join(format!(".{name}.{}-{}{suffix}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        if std::fs::symlink_metadata(&path).is_err() {
            return Ok(path);
        }
    }
}

/// The name `side` was made from, if it is a [`side_path`] name with `suffix`.
fn side_of<'a>(side: &'a str, suffix: &str) -> Option<&'a str> {
    let rest = side.strip_prefix('.')?.strip_suffix(suffix)?;
    let (name, ids) = rest.rsplit_once('.')?;
    let (pid, n) = ids.split_once('-')?;
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    (!name.is_empty() && digits(pid) && digits(n)).then_some(name)
}

/// The names in `folder`, without those that are not Unicode. A folder that is not there has none.
fn names_in(folder: &Path) -> std::io::Result<Vec<String>> {
    #[cfg(test)]
    tests::LISTED.set(tests::LISTED.get() + 1);
    let entries = match std::fs::read_dir(folder) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        entries => entries?,
    };
    let names: Vec<_> = entries.map(|entry| Ok(entry?.file_name())).collect::<std::io::Result<_>>()?;
    Ok(names.into_iter().filter_map(|name| name.into_string().ok()).collect())
}

/// The side paths with `suffix` in `folder`, each with the name it was made from.
fn side_parts(folder: &Path, suffix: &str) -> std::io::Result<Vec<(PathBuf, String)>> {
    let names = names_in(folder)?;
    Ok(names.iter().filter_map(|name| Some((folder.join(name), side_of(name, suffix)?.to_owned()))).collect())
}

/// The side paths with `suffix` in `folder` made from `of`.
fn side_entries(folder: &Path, of: &Path, suffix: &str) -> Vec<PathBuf> {
    let Some(name) = of.file_name().and_then(|n| n.to_str()) else { return Vec::new() };
    std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_name().to_str().and_then(|n| side_of(n, suffix)) == Some(name))
        .map(|e| e.path())
        .collect()
}

/// Moves `from` to `to` without replacing anything at `to`. On one volume a folder and its entries
/// are made private before and after the rename. A file is renamed aside, made private, and given the
/// name `to` with [`craft_atomic::rename_new`]. A symbolic link moves as a link and its target keeps its access.
/// When the direct move fails, a private copy moves instead: of the file set aside, never of a newer one at `from`.
fn move_path(from: &Path, to: &Path) -> std::io::Result<()> {
    move_path_with(from, to, make_private, craft_atomic::rename_new)
}

/// [`move_path`] with `make_private` for each file and folder that moves without a copy, and `rename_new` to give a file
/// its new name.
fn move_path_with(
    from: &Path,
    to: &Path,
    make_private: impl Fn(&Path) -> std::io::Result<()>,
    rename_new: impl Fn(&Path, &Path) -> std::io::Result<()>,
) -> std::io::Result<()> {
    if std::fs::symlink_metadata(to).is_ok() {
        return Err(already_exists(to));
    }
    let is_taken = |e: &std::io::Error| matches!(e.kind(), std::io::ErrorKind::AlreadyExists | std::io::ErrorKind::DirectoryNotEmpty);
    if std::fs::symlink_metadata(from)?.is_dir() {
        let moved = make_all_private(from, &make_private).and_then(|()| rename_new_folder(&craft_atomic::RealFs, from, to));
        return match moved {
            Ok(()) => {
                // The folder is already private, so other users cannot reach entries an earlier version replaced.
                let _ = make_all_private(to, &make_private);
                Ok(())
            }
            Err(e) if is_taken(&e) => Err(e),
            Err(_) => {
                let held = side_path(from, HELD)?;
                std::fs::rename(from, &held)?;
                move_across(&held, from, to, rename_new)
            }
        };
    }
    let held = side_path(from, HELD)?;
    std::fs::rename(from, &held)?;
    if std::fs::symlink_metadata(&held).and_then(|meta| if meta.is_file() { make_private(&held) } else { Ok(()) }).is_err() {
        return move_across(&held, from, to, rename_new);
    }
    match rename_new(&held, to) {
        // If the held name can't be removed, the next launch finds the same file at `to` and removes it.
        Ok(()) => Ok(()),
        Err(e) if is_taken(&e) || is_reserved(&held, to) => {
            put_back_after(&e, &held, from, to, rename_new);
            Err(e)
        }
        Err(_) => move_across(&held, from, to, rename_new),
    }
}

/// Gives the folder `from` the name `to` on the same volume. An existing `to` is not replaced: Unix renames a folder over
/// an empty one otherwise.
///
/// Where `fs` has no rename that fails for an existing name, a new private folder takes the name first and `from` is
/// renamed over it. When that is refused, or the process ends between the two, the new folder stays: the caller or the
/// next launch moves the entries into it one by one, as with an error of kind [`std::io::ErrorKind::AlreadyExists`] for
/// any other folder at `to`.
fn rename_new_folder(fs: &dyn craft_atomic::AtomicFs, from: &Path, to: &Path) -> std::io::Result<()> {
    match fs.rename_exclusive(from, to) {
        Err(e) if e.kind() == std::io::ErrorKind::Unsupported => {
            super::recovery::create_new_private_dir(to)?;
            fs.rename(from, to).map_err(|_| already_exists(to))
        }
        renamed => renamed,
    }
}

/// Calls `make_private` for the file or folder `path` and everything in it, a folder before its entries. Links are left
/// out, along with missing descendants. A missing root is an error.
fn make_all_private(path: &Path, make_private: impl Fn(&Path) -> std::io::Result<()>) -> std::io::Result<()> {
    let mut waiting = vec![path.to_path_buf()];
    while let Some(next) = waiting.pop() {
        let done = std::fs::symlink_metadata(&next).and_then(|meta| {
            if meta.is_file() || meta.is_dir() {
                make_private(&next)?;
            }
            if meta.is_dir() {
                for entry in std::fs::read_dir(&next)? {
                    waiting.push(entry?.path());
                }
            }
            Ok(())
        });
        match done {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && next != path => {}
            done => done?,
        }
    }
    Ok(())
}

/// Takes the access of other users to the plain file or folder `path` away: on Unix the mode bits of the group and
/// others, on Windows every entry of the access list but the user's and SYSTEM's, where the volume keeps access lists.
/// On macOS the access control list goes too, and the user can read and write it afterwards. It is the same file under
/// every name it has, so a hard link to it elsewhere gets the same access.
fn make_private(path: &Path) -> std::io::Result<()> {
    #[cfg(any(windows, target_os = "macos"))]
    {
        crate::owner_only::restrict_to_owner_where_kept(path)
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};
        let named = std::fs::symlink_metadata(path)?;
        if named.permissions().mode() & 0o077 == 0 {
            return Ok(());
        }
        // The mode is changed through the open file, so a link put at the name meanwhile changes no other file.
        let file = std::fs::File::open(path)?;
        let opened = file.metadata()?;
        if (named.dev(), named.ino()) != (opened.dev(), opened.ino()) {
            return Err(std::io::Error::other(format!("{} was replaced while its access was changed", path.display())));
        }
        file.set_permissions(std::fs::Permissions::from_mode(opened.permissions().mode() & 0o700))
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = path;
        Ok(())
    }
}

/// Moves `held`, the original renamed aside from `from`, to `to` by copying. It is held on its own volume, so a
/// process still writing to the old path starts a new `from` there instead of adding to what
/// is copied. The held original is copied to a staged path, published without replacing
/// anything (a file with `rename_new`), and only then removed. If the copy or publish fails, the original goes back as
/// [`put_back_or_publish`] says.
fn move_across(held: &Path, from: &Path, to: &Path, rename_new: impl Fn(&Path, &Path) -> std::io::Result<()>) -> std::io::Result<()> {
    // An empty file at `to` before the publish is another program's.
    let staged = stage_copy(held, to).inspect_err(|_| put_back_or_publish(held, from, to, &rename_new))?;
    match publish(&staged, to, &rename_new) {
        Ok(()) => {
            if std::fs::symlink_metadata(held)?.is_dir() {
                std::fs::remove_dir_all(held)
            } else {
                std::fs::remove_file(held)
            }
        }
        Err(e) => {
            put_back_after(&e, held, from, to, rename_new);
            Err(e)
        }
    }
}

/// Puts `held` back at `from` after its move to `to` failed with `error`, as [`put_back_or_publish`] does. When that move
/// left its own empty file at `to`, the original stays held, and the next launch removes the file and tries again.
fn put_back_after(error: &std::io::Error, held: &Path, from: &Path, to: &Path, rename_new: impl Fn(&Path, &Path) -> std::io::Result<()>) {
    // With `AlreadyExists` the file at `to` is another program's.
    if error.kind() == std::io::ErrorKind::AlreadyExists || !is_reserved(held, to) {
        put_back_or_publish(held, from, to, rename_new);
    }
}

/// Puts `held` back at `from`. When another program wrote a newer copy there meanwhile, a private copy of `held` gets a
/// free key beside `to` instead, so that both are offered. It has no sidecar, because the one in the old folder describes
/// the newer copy. When that fails too, `held` stays, and the next launch gives it a free key in the old folder.
fn put_back_or_publish(held: &Path, from: &Path, to: &Path, rename_new: impl Fn(&Path, &Path) -> std::io::Result<()>) {
    put_back(held, from);
    let (Some(old), Some(new)) = (from.parent(), to.parent()) else { return };
    if !is_outdone(held, from) {
        return;
    }
    let published = free_name(from, [old, new]).and_then(|name| {
        let free = to.with_file_name(name);
        let staged = stage_copy(held, &free)?;
        // Without a sidecar, this is the time that the copy is offered with.
        if let (Ok(file), Ok(written)) =
            (std::fs::File::options().write(true).open(&staged), std::fs::metadata(held).and_then(|meta| meta.modified()))
        {
            let _ = file.set_modified(written);
        }
        publish(&staged, &free, rename_new)
    });
    if published.is_ok() {
        let _ = std::fs::remove_file(held);
    }
}

/// Returns the held original `held` to `original` without replacing anything. If a held folder's `original` has been
/// made again meanwhile, the entries move into it, also without replacing anything; whatever
/// can't move stays held and is tried again under the next move's lock. Nothing held is ever
/// removed with data in it. A symbolic link is put back or stays held as a link and is never followed.
///
/// The files that an earlier launch set aside in a held folder move first and keep their names, so that
/// [`put_back_parts`] finds them in `original`. One whose key a file in `original` has waits, because its sidecar could move
/// beside another copy. The held folder gets its name back as a whole once no folder has it.
fn put_back(held: &Path, original: &Path) {
    let is_folder = |path: &Path| std::fs::symlink_metadata(path).is_ok_and(|meta| meta.is_dir());
    if !is_folder(held) {
        let _ = craft_atomic::rename_new(held, original);
    } else if rename_new_folder(&craft_atomic::RealFs, held, original).is_err() && is_folder(original) {
        if let Ok(taken) = keys_in(original) {
            for (aside, name) in [HELD, CHECKED].iter().flat_map(|suffix| side_parts(held, suffix).unwrap_or_default()) {
                if !taken.contains(&key_of(&name))
                    && let Some(file) = aside.file_name()
                {
                    let _ = craft_atomic::rename_new(&aside, &original.join(file));
                }
            }
        }
        move_entries(held, original);
        let _ = std::fs::remove_dir(held);
    }
}

/// Copies `from` to a staging path beside `to` that this call creates exclusively. On failure
/// the staged copy is removed.
fn stage_copy(from: &Path, to: &Path) -> std::io::Result<PathBuf> {
    let staged = side_path(to, STAGED)?;
    let is_dir = std::fs::symlink_metadata(from)?.is_dir();
    let copied = if is_dir { copy_tree(from, &staged, 0) } else { copy_file(from, &staged) };
    if let Err(e) = copied {
        // `AlreadyExists` means `staged` was someone else's to keep.
        if e.kind() != std::io::ErrorKind::AlreadyExists {
            let _ = if is_dir { std::fs::remove_dir_all(&staged) } else { std::fs::remove_file(&staged) };
        }
        return Err(e);
    }
    Ok(staged)
}

/// Removes copies a process left staged in `folder` when it ended mid-move: disposable, since
/// the original is still in place or held aside. Links are never followed.
fn remove_stale_staging(folder: &Path) {
    let Ok(entries) = std::fs::read_dir(folder) else { return };
    for entry in entries.flatten() {
        if entry.file_name().to_str().is_none_or(|n| side_of(n, STAGED).is_none()) {
            continue;
        }
        let _ = match entry.file_type() {
            Ok(t) if t.is_dir() => std::fs::remove_dir_all(entry.path()),
            Ok(t) if t.is_file() => std::fs::remove_file(entry.path()),
            _ => continue,
        };
    }
}

/// Gives the staged copy its final name `to` without replacing anything there. On failure the
/// staged copy is removed and `to` is untouched.
fn publish(staged: &Path, to: &Path, rename_new: impl Fn(&Path, &Path) -> std::io::Result<()>) -> std::io::Result<()> {
    let is_dir = std::fs::symlink_metadata(staged)?.is_dir();
    let published = if std::fs::symlink_metadata(to).is_ok() {
        Err(already_exists(to))
    } else if is_dir {
        rename_new_folder(&craft_atomic::RealFs, staged, to)
    } else {
        rename_new(staged, to)
    };
    if published.is_err() {
        let _ = if is_dir { std::fs::remove_dir_all(staged) } else { std::fs::remove_file(staged) };
    }
    published
}

/// Copies the folder `from` to the new folder `to`: plain files and folders only, at most
/// [`MAX_COPY_DEPTH`] levels. The copies are readable by their owner only.
fn copy_tree(from: &Path, to: &Path, depth: u32) -> std::io::Result<()> {
    if depth > MAX_COPY_DEPTH {
        return Err(std::io::Error::other(format!("{} is nested too deep", from.display())));
    }
    super::recovery::create_new_private_dir(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_tree(&entry.path(), &target, depth.saturating_add(1))?;
        } else {
            copy_file(&entry.path(), &target)?;
        }
    }
    Ok(())
}

/// Copies one plain file to the new file `to`, flushed to disk.
fn copy_file(from: &Path, to: &Path) -> std::io::Result<()> {
    if !std::fs::symlink_metadata(from)?.file_type().is_file() {
        return Err(std::io::Error::other(format!("{} is not a plain file", from.display())));
    }
    let mut src = std::fs::File::open(from)?;
    #[cfg(windows)]
    let mut dst = crate::owner_only::open_new_private_file_where_kept(to, 0)?;
    #[cfg(target_os = "macos")]
    let mut dst = crate::owner_only::open_new_file_without_list(to)?;
    #[cfg(not(any(windows, target_os = "macos")))]
    let mut dst = {
        let mut options = std::fs::OpenOptions::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            options.mode(0o600);
        }
        options.write(true).create_new(true).open(to)?
    };
    std::io::copy(&mut src, &mut dst)?;
    dst.sync_all()
}

#[cfg(test)]
mod tests {
    use super::{
        HELD, adopt_locked, adopt_locked_with, copy_tree, move_entries, move_path_with, put_back, put_back_or_rename, put_back_parts, remove_if_old,
        remove_if_old_with, rename_new_folder, side_of, side_path,
    };

    /// [`adopt_locked`] in a later launch, when the empty file of an unfinished move is old.
    fn adopt_later(from: &std::path::Path, to: &std::path::Path) -> std::path::PathBuf {
        adopt_locked_with(from, to, |path| std::fs::remove_file(path))
    }

    /// The writer has the file open and has written nothing yet, so a removal would lose what it writes.
    #[test]
    fn an_empty_file_that_another_program_just_made_is_not_removed() {
        use std::io::Write as _;
        for in_old_folder in [true, false] {
            let scratch = craft_testkit::temp::TempDir::new("recovery-new-empty-file").unwrap();
            let (from, to) = (scratch.path().join("from"), scratch.path().join("to"));
            for dir in [&from, &to] {
                std::fs::create_dir(dir).unwrap();
            }
            std::fs::write(from.join(".a.pcraft.1-0.held"), b"work").unwrap();
            let taken = if in_old_folder { &from } else { &to }.join("a.pcraft");
            let mut theirs = std::fs::File::create(&taken).unwrap();
            let made = theirs.metadata().unwrap().modified().unwrap();
            let (just_under, minute) = (std::time::Duration::from_secs(59), std::time::Duration::from_secs(60));
            for now in [made, made + just_under, made - just_under] {
                assert_eq!(adopt_locked_with(&from, &to, |path| remove_if_old(path, now)), to);
                assert_eq!(std::fs::read(from.join(".a.pcraft.1-0.held")).unwrap(), b"work");
            }
            theirs.write_all(b"theirs").unwrap();
            assert_eq!(std::fs::read(&taken).unwrap(), b"theirs", "in the old folder: {in_old_folder}");
            drop(theirs);
            // A minute later an empty file counts as what an unfinished move left. The clock can also have gone back.
            std::fs::File::create(&taken).unwrap().set_modified(made).unwrap();
            let now = if in_old_folder { made + minute } else { made - minute };
            assert_eq!(adopt_locked_with(&from, &to, |path| remove_if_old(path, now)), to);
            assert_eq!(names(&to), ["a.pcraft"]);
            assert_eq!(std::fs::read(to.join("a.pcraft")).unwrap(), b"work");
            assert!(!from.exists());
        }
    }

    /// Another program finishes a copy at the name between the look at the empty file and its removal.
    #[test]
    fn a_copy_published_during_the_removal_of_an_empty_file_stays() {
        let scratch = craft_testkit::temp::TempDir::new("recovery-published-meanwhile").unwrap();
        let (path, finished) = (scratch.path().join("a.pcraft"), scratch.path().join("finished"));
        let made = std::fs::File::create(&path).unwrap().metadata().unwrap().modified().unwrap();
        let later = made + 2 * super::NEW_FILE;
        let publish_first = |path: &std::path::Path, aside: &std::path::Path| {
            std::fs::write(&finished, b"copy")?;
            std::fs::rename(&finished, path)?;
            std::fs::rename(path, aside)
        };
        assert!(remove_if_old_with(&path, later, publish_first).is_err(), "nothing was removed");
        assert_eq!(names(scratch.path()), ["a.pcraft"]);
        assert_eq!(std::fs::read(&path).unwrap(), b"copy");

        // The name is taken once more before the copy is back: both files stay.
        std::fs::File::create(&path).unwrap().set_modified(made).unwrap();
        let publish_twice = |path: &std::path::Path, aside: &std::path::Path| {
            publish_first(path, aside)?;
            std::fs::write(path, b"newer")
        };
        assert!(remove_if_old_with(&path, later, publish_twice).is_err(), "nothing was removed");
        assert_eq!(std::fs::read(&path).unwrap(), b"newer");
        let aside: Vec<_> = names(scratch.path()).into_iter().filter(|name| name != "a.pcraft").collect();
        assert_eq!(aside.iter().map(|name| side_of(name, super::CHECKED)).collect::<Vec<_>>(), [Some("a.pcraft")]);
        assert_eq!(std::fs::read(scratch.path().join(&aside[0])).unwrap(), b"copy");
    }

    /// The process ended while an empty file was set aside. A copy goes back to its name before the held original does,
    /// also when an old empty file has the name, and an old empty file goes.
    #[test]
    fn a_file_set_aside_by_an_ended_launch_is_settled_by_the_next_one() {
        for in_old_folder in [true, false] {
            let scratch = craft_testkit::temp::TempDir::new("recovery-set-aside").unwrap();
            let (from, to) = (scratch.path().join("from"), scratch.path().join("to"));
            for dir in [&from, &to] {
                std::fs::create_dir(dir).unwrap();
            }
            for name in [".a.pcraft.1-0.held", ".b.pcraft.1-1.held", ".c.pcraft.1-2.held"] {
                std::fs::write(from.join(name), b"work").unwrap();
            }
            let taken = if in_old_folder { &from } else { &to };
            for name in [".a.pcraft.1-3.checked", ".c.pcraft.1-4.checked"] {
                std::fs::write(taken.join(name), b"copy").unwrap();
            }
            for name in [".b.pcraft.1-5.checked", "c.pcraft"] {
                let old = std::fs::File::create(taken.join(name)).unwrap();
                old.set_modified(old.metadata().unwrap().modified().unwrap() - 2 * super::NEW_FILE).unwrap();
            }
            assert_eq!(adopt_locked(&from, &to), to);
            let copies = ["a.pcraft", "b.pcraft", "c.pcraft"];
            assert_eq!(copies.map(|name| std::fs::read(to.join(name)).unwrap()), [b"copy", b"work", b"copy"]);
            // The held originals are older. In the old folder they get a key of their own beside the copy.
            let (moved, stay) = if in_old_folder {
                (vec!["a-1.pcraft", "a.pcraft", "b.pcraft", "c-1.pcraft", "c.pcraft"], None)
            } else {
                (copies.to_vec(), Some(vec!["a.pcraft".to_owned(), "c.pcraft".to_owned()]))
            };
            assert_eq!(names(&to), moved, "in the old folder: {in_old_folder}");
            assert_eq!(from.exists().then(|| names(&from)), stay, "in the old folder: {in_old_folder}");
            for name in moved.iter().filter(|name| name.contains('-')) {
                assert_eq!(std::fs::read(to.join(name)).unwrap(), b"work", "{name}");
            }
        }
    }

    /// Only `a` was held when the move ended. An empty copy that was there before stays.
    #[test]
    fn a_copy_moves_over_the_empty_file_of_an_interrupted_move_only() {
        let scratch = craft_testkit::temp::TempDir::new("recovery-interrupted-move").unwrap();
        let (from, to) = (scratch.path().join("from"), scratch.path().join("to"));
        for dir in [&from, &to] {
            std::fs::create_dir(dir).unwrap();
        }
        for name in ["a.pcraft", "a.json", "b.pcraft", "b.json"] {
            std::fs::write(from.join(name), name).unwrap();
        }
        std::fs::rename(from.join("a.pcraft"), from.join(".a.pcraft.1-0.held")).unwrap();
        std::fs::write(to.join("a.pcraft"), b"").unwrap();
        std::fs::write(to.join("b.pcraft"), b"").unwrap();
        adopt_later(&from, &to);
        let read = |path: std::path::PathBuf| std::fs::read_to_string(path).unwrap();
        assert_eq!(["a.pcraft", "a.json", "b.pcraft"].map(|name| read(to.join(name))), ["a.pcraft", "a.json", ""]);
        assert_eq!(["b.pcraft", "b.json"].map(|name| read(from.join(name))), ["b.pcraft", "b.json"]);
        assert_eq!(std::fs::read_dir(&from).unwrap().count(), 2);
    }

    /// The newer file is not moved in place of the original, which stays held for the next launch.
    #[test]
    fn a_copy_that_cannot_be_put_back_does_not_move_a_newer_one() {
        let scratch = craft_testkit::temp::TempDir::new("recovery-not-put-back").unwrap();
        let (old, new) = (scratch.path().join("a.pcraft"), scratch.path().join("moved.pcraft"));
        std::fs::write(&old, b"work").unwrap();
        let refusing = |_: &std::path::Path| {
            std::fs::write(&old, b"more")?;
            Err(std::io::ErrorKind::PermissionDenied.into())
        };
        let no_name = |_: &std::path::Path, _: &std::path::Path| Err(std::io::ErrorKind::PermissionDenied.into());
        let refused = move_path_with(&old, &new, refusing, no_name);
        assert_eq!(refused.unwrap_err().kind(), std::io::ErrorKind::PermissionDenied);
        assert_eq!(std::fs::symlink_metadata(&new).unwrap_err().kind(), std::io::ErrorKind::NotFound);
        assert_eq!(std::fs::read(&old).unwrap(), b"more");
        let held: Vec<_> = std::fs::read_dir(scratch.path()).unwrap().map(|entry| entry.unwrap().path()).filter(|path| *path != old).collect();
        assert_eq!(held.len(), 1, "{held:?}");
        assert_eq!(std::fs::read(&held[0]).unwrap(), b"work");
    }

    fn names(dir: &std::path::Path) -> Vec<String> {
        let mut names: Vec<_> = std::fs::read_dir(dir).unwrap().map(|entry| entry.unwrap().file_name().into_string().unwrap()).collect();
        names.sort();
        names
    }

    /// The copy that moves is the one set aside, not the newer file that another program made at its name.
    #[test]
    fn a_private_copy_is_made_of_the_original_and_not_of_a_newer_file() {
        let scratch = craft_testkit::temp::TempDir::new("recovery-copied-original").unwrap();
        let (old, new) = (scratch.path().join("a.pcraft"), scratch.path().join("moved.pcraft"));
        std::fs::write(&old, b"work").unwrap();
        let refusing = |_: &std::path::Path| {
            std::fs::write(&old, b"more")?;
            Err(std::io::ErrorKind::PermissionDenied.into())
        };
        move_path_with(&old, &new, refusing, craft_atomic::rename_new).unwrap();
        assert_eq!((std::fs::read(&new).unwrap(), std::fs::read(&old).unwrap()), (b"work".to_vec(), b"more".to_vec()));
        assert_eq!(names(scratch.path()), ["a.pcraft", "moved.pcraft"]);
    }

    /// Put back, the copy would be skipped at every launch because of the empty file at its new name.
    #[test]
    fn a_copy_stays_held_while_the_empty_file_of_its_move_is_there() {
        let scratch = craft_testkit::temp::TempDir::new("recovery-empty-file-stays").unwrap();
        let (from, to) = (scratch.path().join("from"), scratch.path().join("to"));
        for dir in [&from, &to] {
            std::fs::create_dir(dir).unwrap();
        }
        for name in ["a.pcraft", "a.json"] {
            std::fs::write(from.join(name), name).unwrap();
        }
        let leaves_empty = |_: &std::path::Path, to: &std::path::Path| {
            std::fs::write(to, b"")?;
            Err(std::io::ErrorKind::PermissionDenied.into())
        };
        let error = move_path_with(&from.join("a.pcraft"), &to.join("a.pcraft"), |_| Ok(()), leaves_empty).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::PermissionDenied);
        let held = names(&from);
        assert_eq!(held.len(), 2, "{held:?}");
        assert_eq!(held.iter().map(|name| side_of(name, HELD)).collect::<Vec<_>>(), [Some("a.pcraft"), None]);
        put_back_parts(&from, &to, |_| Err(std::io::ErrorKind::PermissionDenied.into()));
        assert_eq!(names(&from), held);
        // The sidecar alone would describe the empty file.
        move_entries(&from, &to);
        assert_eq!((names(&from), names(&to)), (held, vec!["a.pcraft".to_owned()]));
        assert_eq!(adopt_later(&from, &to), to);
        assert_eq!(names(&to), ["a.json", "a.pcraft"]);
        assert_eq!(std::fs::read_to_string(to.join("a.pcraft")).unwrap(), "a.pcraft");
        assert!(!from.exists());
    }

    /// Putting a copy back on a volume without hard links can end between the empty file and the rename over it.
    #[test]
    fn an_empty_file_at_the_old_name_does_not_move_for_the_held_copy() {
        let scratch = craft_testkit::temp::TempDir::new("recovery-empty-old-name").unwrap();
        let (from, to) = (scratch.path().join("from"), scratch.path().join("to"));
        for dir in [&from, &to] {
            std::fs::create_dir(dir).unwrap();
        }
        for (name, contents) in [(".a.pcraft.1-0.held", "work"), ("a.pcraft", ""), ("a.json", "side")] {
            std::fs::write(from.join(name), contents).unwrap();
        }
        put_back_parts(&from, &to, |_| Err(std::io::ErrorKind::PermissionDenied.into()));
        move_entries(&from, &to);
        assert_eq!((names(&from).len(), names(&to).len()), (3, 0));
        assert_eq!(adopt_later(&from, &to), to);
        assert_eq!(names(&to), ["a.json", "a.pcraft"]);
        assert_eq!(std::fs::read_to_string(to.join("a.pcraft")).unwrap(), "work");
        assert!(!from.exists());
    }

    /// In the new folder nothing would put the held part back, and the empty file would be offered as the copy.
    #[test]
    fn a_held_copy_stays_in_the_old_folder_when_the_new_one_does_not_exist() {
        let scratch = craft_testkit::temp::TempDir::new("recovery-held-no-new-folder").unwrap();
        let (from, to) = (scratch.path().join("from"), scratch.path().join("to"));
        std::fs::create_dir(&from).unwrap();
        for (name, contents) in [(".a.pcraft.1-0.held", "work"), ("a.pcraft", ""), ("a.json", "side"), ("b.pcraft", "other")] {
            std::fs::write(from.join(name), contents).unwrap();
        }
        let refusing = |_: &std::path::Path| Err(std::io::ErrorKind::PermissionDenied.into());
        assert_eq!(adopt_locked_with(&from, &to, refusing), to);
        assert_eq!(names(&to), ["b.pcraft"]);
        assert_eq!(names(&from), [".a.pcraft.1-0.held", "a.json", "a.pcraft"]);
        assert_eq!(adopt_later(&from, &to), to);
        assert_eq!(names(&to), ["a.json", "a.pcraft", "b.pcraft"]);
        assert_eq!(std::fs::read_to_string(to.join("a.pcraft")).unwrap(), "work");
        assert!(!from.exists());
    }

    /// The other copy can't be set aside, because its name leaves no room for the rest of a held one's. In an empty new
    /// folder it would not be offered.
    #[cfg(unix)]
    #[test]
    fn the_old_folder_is_used_when_no_copy_beside_a_held_one_can_move() {
        let scratch = craft_testkit::temp::TempDir::new("recovery-held-none-moves").unwrap();
        let (from, to) = (scratch.path().join("from"), scratch.path().join("to"));
        std::fs::create_dir(&from).unwrap();
        let long = format!("{}.pcraft", "b".repeat(240));
        for (name, contents) in [(".a.pcraft.1-0.held", "work"), ("a.pcraft", ""), ("a.json", "side"), (&long, "other")] {
            std::fs::write(from.join(name), contents).unwrap();
        }
        let refusing = |_: &std::path::Path| Err(std::io::ErrorKind::PermissionDenied.into());
        assert_eq!(adopt_locked_with(&from, &to, refusing), from);
        assert_eq!(names(&from), [".a.pcraft.1-0.held", "a.json", "a.pcraft", &long]);
        assert_eq!(names(scratch.path()), ["from"]);
        // Once the held part is back, the whole folder moves.
        assert_eq!(adopt_later(&from, &to), to);
        assert_eq!(names(&to), ["a.json", "a.pcraft", &long]);
        assert_eq!(std::fs::read_to_string(to.join("a.pcraft")).unwrap(), "work");
        assert_eq!(names(scratch.path()), ["to"]);
    }

    /// Both move, the held one under a key that no other file has. A held sidecar has no copy of its own and stays.
    #[test]
    fn a_held_copy_with_a_newer_one_at_its_name_is_not_hidden_in_the_new_folder() {
        for new_folder_exists in [false, true] {
            let scratch = craft_testkit::temp::TempDir::new("recovery-held-newer").unwrap();
            let (from, to) = (scratch.path().join("from"), scratch.path().join("to"));
            std::fs::create_dir(&from).unwrap();
            let old =
                [(".a.pcraft.1-0.held", "work"), ("a.pcraft", "more"), ("a.json", "side"), (".a.json.1-1.held", "old side"), ("A-1.json", "other")];
            for (name, contents) in old {
                std::fs::write(from.join(name), contents).unwrap();
            }
            if new_folder_exists {
                std::fs::create_dir(&to).unwrap();
                std::fs::write(to.join("a-2.pcraft"), "third").unwrap();
            }
            assert_eq!(adopt_locked(&from, &to), to);
            let mut moved = vec!["A-1.json", "a-2.pcraft", "a.json", "a.pcraft"];
            if new_folder_exists {
                moved.insert(2, "a-3.pcraft");
            }
            assert_eq!((names(&from), names(&to)), (vec![".a.json.1-1.held".to_owned()], moved.iter().map(|name| (*name).to_owned()).collect()));
            let read = |name: &str| std::fs::read_to_string(to.join(name)).unwrap();
            assert_eq!([read("a.pcraft"), read("a.json"), read("A-1.json")], ["more", "side", "other"]);
            assert_eq!(read(if new_folder_exists { "a-3.pcraft" } else { "a-2.pcraft" }), "work");
        }
    }

    /// Another program writes a file at the new name and a newer copy at the old one during the move. The store of the
    /// next start then offers the original too, with the time it was written, also when it had to be copied.
    #[test]
    fn an_original_whose_two_names_are_taken_is_offered_under_another_key() {
        for direct in [true, false] {
            let scratch = craft_testkit::temp::TempDir::new("recovery-both-names").unwrap();
            let (from, to) = (scratch.path().join("from"), scratch.path().join("to"));
            for dir in [&from, &to] {
                std::fs::create_dir(dir).unwrap();
            }
            let (old, new) = (from.join("a.pcraft"), to.join("a.pcraft"));
            std::fs::write(&old, b"work").unwrap();
            let written = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
            std::fs::File::options().write(true).open(&old).unwrap().set_modified(written).unwrap();
            let taking = |_: &std::path::Path| {
                std::fs::write(&old, b"more")?;
                std::fs::write(&new, b"theirs")?;
                if direct { Ok(()) } else { Err(std::io::ErrorKind::PermissionDenied.into()) }
            };
            let error = move_path_with(&old, &new, taking, craft_atomic::rename_new).unwrap_err();
            assert_eq!(error.kind(), std::io::ErrorKind::AlreadyExists);
            assert_eq!((names(&from), names(&to)), (vec!["a.pcraft".to_owned()], vec!["a-1.pcraft".to_owned(), "a.pcraft".to_owned()]));
            assert_eq!((std::fs::read(&old).unwrap(), std::fs::read(&new).unwrap()), (b"more".to_vec(), b"theirs".to_vec()));
            let offered = crate::autosave::RecoveryStore::open(&to).unwrap().leftovers();
            let original = offered.iter().find(|entry| entry.key == "a-1").unwrap();
            assert_eq!((offered.len(), original.saved), (2, written), "direct: {direct}");
            assert_eq!(std::fs::read(&original.path).unwrap(), b"work");
        }
    }

    /// The copy went back to its name, but the held name could not be removed.
    #[test]
    fn a_held_name_of_the_same_file_makes_no_second_copy() {
        let scratch = craft_testkit::temp::TempDir::new("recovery-same-file").unwrap();
        let (from, to) = (scratch.path().join("from"), scratch.path().join("to"));
        std::fs::create_dir(&from).unwrap();
        std::fs::write(from.join("a.pcraft"), b"work").unwrap();
        std::fs::hard_link(from.join("a.pcraft"), from.join(".a.pcraft.1-0.held")).unwrap();
        assert_eq!(adopt_locked(&from, &to), to);
        assert_eq!((names(&from), names(&to)), (vec![".a.pcraft.1-0.held".to_owned()], vec!["a.pcraft".to_owned()]));
        assert_eq!(std::fs::read(to.join("a.pcraft")).unwrap(), b"work");
    }

    /// The copy got its new name, but the held name could not be removed. It is the same work, so it is not offered again
    /// under a key of its own, whether a newer copy has the old name or not.
    #[test]
    fn a_held_name_of_a_copy_that_has_moved_makes_no_second_copy() {
        for (new_name, newer, expected) in [
            ("a.pcraft", true, [vec!["a.pcraft"], vec!["a.pcraft"]]),
            ("a.pcraft", false, [vec![], vec!["a.pcraft"]]),
            ("a-1.pcraft", true, [vec![], vec!["a-1.pcraft", "a.pcraft"]]),
        ] {
            for suffix in [".held", ".checked"] {
                let scratch = craft_testkit::temp::TempDir::new("recovery-moved-file").unwrap();
                let (from, to) = (scratch.path().join("from"), scratch.path().join("to"));
                for dir in [&from, &to] {
                    std::fs::create_dir(dir).unwrap();
                }
                std::fs::write(to.join(new_name), b"work").unwrap();
                std::fs::hard_link(to.join(new_name), from.join(format!(".a.pcraft.1-0{suffix}"))).unwrap();
                if newer {
                    std::fs::write(from.join("a.pcraft"), b"more").unwrap();
                }
                assert_eq!(adopt_locked(&from, &to), to);
                let left = if from.exists() { names(&from) } else { Vec::new() };
                assert_eq!([left, names(&to)], expected, "{new_name}, newer: {newer}, {suffix}");
                assert_eq!(std::fs::read(to.join(new_name)).unwrap(), b"work", "{new_name}, newer: {newer}, {suffix}");
            }
        }
    }

    /// The first move could publish nothing, so the original is still held at the next launch.
    #[test]
    fn an_original_that_could_not_be_published_moves_at_the_next_launch() {
        let scratch = craft_testkit::temp::TempDir::new("recovery-next-launch").unwrap();
        let (from, to) = (scratch.path().join("from"), scratch.path().join("to"));
        for dir in [&from, &to] {
            std::fs::create_dir(dir).unwrap();
        }
        let old = from.join("a.pcraft");
        std::fs::write(&old, b"work").unwrap();
        let writing = |_: &std::path::Path| std::fs::write(&old, b"more");
        let no_name = |_: &std::path::Path, _: &std::path::Path| Err(std::io::ErrorKind::PermissionDenied.into());
        let refused = move_path_with(&old, &to.join("a.pcraft"), writing, no_name);
        assert_eq!(refused.unwrap_err().kind(), std::io::ErrorKind::PermissionDenied);
        assert_eq!((names(&from).len(), names(&to).len()), (2, 0));
        assert_eq!(adopt_locked(&from, &to), to);
        assert_eq!(names(&to), ["a-1.pcraft", "a.pcraft"]);
        assert_eq!(["a-1.pcraft", "a.pcraft"].map(|name| std::fs::read(to.join(name)).unwrap()), [b"work", b"more"]);
        assert!(!from.exists());
    }

    /// The copy with another extension has contents, but the sidecar names the held one.
    #[test]
    fn a_copy_with_another_extension_does_not_release_the_parts_of_a_held_one() {
        let scratch = craft_testkit::temp::TempDir::new("recovery-held-extension").unwrap();
        let (from, to) = (scratch.path().join("from"), scratch.path().join("to"));
        for dir in [&from, &to] {
            std::fs::create_dir(dir).unwrap();
        }
        let sidecar = r#"{"name":"a","original":null,"extension":"pcraft","revision":1}"#;
        let parts = [(".a.pcraft.1-0.held", "work"), ("a.json", sidecar), ("a.pcraft", ""), ("a.png", "image")];
        for (name, contents) in parts {
            std::fs::write(from.join(name), contents).unwrap();
        }
        let refusing = |_: &std::path::Path| Err(std::io::ErrorKind::PermissionDenied.into());
        assert_eq!(adopt_locked_with(&from, &to, refusing), to);
        assert_eq!((names(&from), names(&to).len()), (parts.map(|(name, _)| name.to_owned()).to_vec(), 0));
        assert_eq!(adopt_later(&from, &to), to);
        assert_eq!(names(&to), ["a.json", "a.pcraft", "a.png"]);
        assert_eq!(std::fs::read_to_string(to.join("a.pcraft")).unwrap(), "work");
        assert!(!from.exists());
    }

    /// Every order of a copy at the old and the new name, one with another extension and an unfinished move. Only one copy
    /// of a key is offered, and all of them are removed with it.
    #[test]
    fn a_copy_never_moves_beside_one_with_another_extension() {
        // What is in the old and the new folder before the launch, and after it. What follows `=` is the extension that
        // the sidecar names, and `!` stands for an empty file that another program just made.
        let rows: &[[&str; 4]] = &[
            ["a.pcraft", "a.png", "a.pcraft", "a.png"],
            ["a.pcraft", "a.json=png a.png", "a.pcraft", "a.json a.png"],
            ["a.json=pcraft a.pcraft", "a.png", "a.json a.pcraft", "a.png"],
            ["a.pcraft", "a.png!", "", "a.pcraft a.png"],
            ["a.pcraft a.png", "", "", "a.pcraft a.png"],
            // The move was cut short after the copy, or after one of two.
            ["a.json=pcraft", "a.pcraft", "", "a.json a.pcraft"],
            ["a.json=pcraft a.png", "a.pcraft", "a.png", "a.json a.pcraft"],
            ["a.json=png a.png", "a.pcraft", "a.json a.png", "a.pcraft"],
            ["a.json", "a.pcraft", "", "a.json a.pcraft"],
            // The sidecar alone, while its copy is not in the new folder or only an empty file has its name there.
            ["a.json=pcraft", "", "", "a.json"],
            ["a.json=pcraft", "a.png", "a.json", "a.png"],
            ["a.json=pcraft", "a.pcraft!", "a.json", "a.pcraft"],
            ["a.json=pcraft", "a.png!", "a.json", "a.png"],
            ["a.json=pcraft a.png", "a.pcraft!", "a.json", "a.pcraft a.png"],
            ["a.json=pcraft a.pcraft", "a.png!", "", "a.json a.pcraft a.png"],
            ["a.json=pcraft", ".a.pcraft.1-0.checked", "", "a.json a.pcraft"],
            ["a.json=pcraft", ".a.pcraft.1-0.checked a.pcraft!", "a.json", ".a.pcraft.1-0.checked a.pcraft"],
            // The sidecar is set aside too, and it names the copy that is.
            [".a.pcraft.1-0.checked .a.json.1-1.held=pcraft a.png", "", "", "a.json a.pcraft a.png"],
            [".a.pcraft.1-0.checked .a.json.1-1.checked=pcraft a.png", "", "", "a.json a.pcraft a.png"],
            [".a.pcraft.1-0.held .a.json.1-1.held=pcraft a.json! a.png", "", ".a.json.1-1.held .a.pcraft.1-0.held a.json a.png", ""],
            [".a.json.1-1.held=pcraft", "a.pcraft", "", "a.json a.pcraft"],
            [".a.json.1-1.held=pcraft a.png", "a.pcraft", "a.png", "a.json a.pcraft"],
            // The original is still held.
            [".a.pcraft.1-0.held", "a.png", "a.pcraft", "a.png"],
            [".a.pcraft.1-0.held a.png", "a.json=png a.png", "a.png", "a-1.pcraft a.json a.png"],
            [".a.pcraft.1-0.held a.json=pcraft a.png", "", "", "a.json a.pcraft a.png"],
            [".a.pcraft.1-0.held a.json=png a.png", "", "", "a-1.pcraft a.json a.png"],
            [".a.pcraft.1-0.held a.pcraft", "a.png", "a.pcraft", "a-1.pcraft a.png"],
            [".a.pcraft.1-0.held a.png", "a.pcraft!", ".a.pcraft.1-0.held a.png", "a.pcraft"],
            // Another program's copy is still set aside.
            [".a.pcraft.1-0.checked a.png", "", "", "a-1.pcraft a.png"],
            ["", ".a.pcraft.1-0.checked a.png", "", "a-1.pcraft a.png"],
            ["", ".a.pcraft.1-0.checked a.json=pcraft a.png", "", "a.json a.pcraft a.png"],
            [".a.pcraft.1-0.checked a.json=pcraft a.pcraft! b.png", "", ".a.pcraft.1-0.checked a.json a.pcraft", "b.png"],
            ["a.png", ".a.pcraft.1-0.checked", "a.png", "a.pcraft"],
            ["a.png", ".a.pcraft.1-0.checked a.pcraft!", "a.png", ".a.pcraft.1-0.checked a.pcraft"],
            ["a.pcraft", ".a.pcraft.1-0.checked a.pcraft!", "a.pcraft", ".a.pcraft.1-0.checked a.pcraft"],
        ];
        for [old, new, old_after, new_after] in rows {
            let scratch = craft_testkit::temp::TempDir::new("recovery-orders").unwrap();
            let (from, to) = (scratch.path().join("from"), scratch.path().join("to"));
            for (dir, files) in [(&from, old), (&to, new)] {
                std::fs::create_dir(dir).unwrap();
                for file in files.split_whitespace() {
                    if let Some((name, extension)) = file.split_once('=') {
                        let sidecar = format!(r#"{{"name":"a","original":null,"extension":"{extension}","revision":1}}"#);
                        std::fs::write(dir.join(name), sidecar).unwrap();
                    } else {
                        std::fs::write(dir.join(file.trim_end_matches('!')), if file.ends_with('!') { "" } else { file }).unwrap();
                    }
                }
            }
            assert_eq!(adopt_locked(&from, &to), to);
            let after = [&from, &to].map(|dir| if dir.exists() { names(dir).join(" ") } else { String::new() });
            assert_eq!(after, [*old_after, *new_after], "{old} | {new}");
        }
    }

    /// The folder lists its files in any order, so there are many keys, and half of them have the sidecar first.
    #[test]
    fn a_held_copy_gets_its_name_after_its_sidecar_in_any_order() {
        let scratch = craft_testkit::temp::TempDir::new("recovery-sidecar-first").unwrap();
        let (from, to) = (scratch.path().join("from"), scratch.path().join("to"));
        std::fs::create_dir(&from).unwrap();
        let keys: Vec<String> = (0..16).map(|n| format!("k{n:02}")).collect();
        let sidecar = r#"{"name":"a","original":null,"extension":"pcraft","revision":1}"#;
        for (at, key) in keys.iter().enumerate() {
            let mut parts =
                [(format!(".{key}.json.1-1.held"), sidecar), (format!(".{key}.pcraft.1-0.held"), "work"), (format!("{key}.png"), "image")];
            if at % 2 == 1 {
                parts.reverse();
            }
            for (name, contents) in parts {
                std::fs::write(from.join(name), contents).unwrap();
            }
        }
        assert_eq!(adopt_locked(&from, &to), to);
        let expected: Vec<String> = keys.iter().flat_map(|key| ["json", "pcraft", "png"].map(|extension| format!("{key}.{extension}"))).collect();
        assert_eq!((from.exists(), names(&to)), (false, expected));
        let mut offered = crate::autosave::RecoveryStore::open(&to).unwrap().leftovers();
        offered.sort_by(|a, b| a.key.cmp(&b.key));
        let offered: Vec<_> = offered.into_iter().map(|entry| (entry.key, std::fs::read_to_string(entry.path).unwrap())).collect();
        assert_eq!(offered, keys.into_iter().map(|key| (key, "work".to_owned())).collect::<Vec<_>>());
    }

    /// Where a move has to copy the file, it can end after the copy has its new name and before the held one is removed.
    /// The sidecar then follows, and the same work is not offered a second time.
    #[test]
    fn a_held_file_that_was_copied_to_its_new_name_makes_no_second_copy() {
        let sidecar = r#"{"name":"a","original":null,"extension":"pcraft","revision":1}"#;
        let of_image = r#"{"name":"a","original":null,"extension":"png","revision":1}"#;
        for (old, new, expected) in [
            (vec![(".a.pcraft.1-0.held", "work"), ("a.json", sidecar)], vec![("a.pcraft", "work")], [vec![], vec!["a.json", "a.pcraft"]]),
            (vec![(".a.json.1-1.held", sidecar)], vec![("a.pcraft", "work"), ("a.json", sidecar)], [vec![], vec!["a.json", "a.pcraft"]]),
            // The original got a free key, because a newer copy has its name.
            (vec![(".a.pcraft.1-0.held", "work"), ("a.pcraft", "more")], vec![("a-1.pcraft", "work")], [vec![], vec!["a-1.pcraft", "a.pcraft"]]),
            // The new folder also has a copy with another extension. The held one stays unless its own sidecar follows.
            (
                vec![(".a.pcraft.1-0.held", "work")],
                vec![("a.pcraft", "work"), ("a.png", "image"), ("a.json", of_image)],
                [vec!["a.pcraft"], vec!["a.json", "a.pcraft", "a.png"]],
            ),
            (
                vec![(".a.pcraft.1-0.held", "work"), ("a.json", sidecar)],
                vec![("a.pcraft", "work"), ("a.png", "image")],
                [vec![], vec!["a.json", "a.pcraft", "a.png"]],
            ),
            // Other work of the same length stays, and waits for the name.
            (vec![(".a.pcraft.1-0.held", "work")], vec![("a.pcraft", "more")], [vec!["a.pcraft"], vec!["a.pcraft"]]),
        ] {
            let scratch = craft_testkit::temp::TempDir::new("recovery-copied-file").unwrap();
            let (from, to) = (scratch.path().join("from"), scratch.path().join("to"));
            for (dir, files) in [(&from, &old), (&to, &new)] {
                std::fs::create_dir(dir).unwrap();
                for (name, contents) in files {
                    std::fs::write(dir.join(name), contents).unwrap();
                }
            }
            assert_eq!(adopt_locked(&from, &to), to);
            let left = if from.exists() { names(&from) } else { Vec::new() };
            assert_eq!([left, names(&to)], expected, "{old:?} | {new:?}");
        }
    }

    /// The held copy is in the new folder too, beside one with another extension, so the sidecar has to follow before the
    /// held name goes. Each state is one in which that can end, with an empty file that is still new, then an old one. When
    /// the new folder has a sidecar of the other copy, the held copy stays in the old one with its own.
    #[test]
    fn a_held_copy_goes_only_after_its_sidecar_is_beside_the_moved_one() {
        let sidecar = r#"{"name":"mine","original":null,"extension":"pcraft","revision":1}"#;
        let of_image = r#"{"name":"image","original":null,"extension":"png","revision":1}"#;
        // What is in the old and in the new folder, and what the store then offers. `!` stands for an empty file and `?` for
        // the sidecar of the image.
        let (mine, image) = (("mine", "work"), ("image", "image"));
        type State = ([&'static str; 2], (&'static str, &'static str), &'static [&'static str]);
        let states: &[State] = &[
            ([".a.pcraft.1-0.held a.json", "a.pcraft a.png a.json?"], image, &["a.json", "a.pcraft"]),
            ([".a.pcraft.1-0.held .a.json.1-1.held", "a.pcraft a.png a.json?"], image, &["a.json", "a.pcraft"]),
            ([".a.pcraft.1-0.held a.json", "a.pcraft a.png"], mine, &[]),
            ([".a.pcraft.1-0.held .a.json.1-1.held", "a.pcraft a.png"], mine, &[]),
            ([".a.pcraft.1-0.held .a.json.1-1.held", "a.pcraft a.png a.json!"], mine, &[]),
            ([".a.pcraft.1-0.held .a.json.1-1.held", "a.pcraft a.png .a.json.1-2.moving"], mine, &[]),
            ([".a.pcraft.1-0.held .a.json.1-1.held", "a.pcraft a.png a.json"], mine, &[]),
            ([".a.pcraft.1-0.held", "a.pcraft a.png a.json"], mine, &[]),
        ];
        for ([old, new], expected, kept) in states {
            let scratch = craft_testkit::temp::TempDir::new("recovery-sidecar-first").unwrap();
            let (from, to) = (scratch.path().join("from"), scratch.path().join("to"));
            fill(&from, old, sidecar, of_image);
            fill(&to, new, sidecar, of_image);
            assert_eq!(adopt_locked(&from, &to), to);
            assert_eq!(adopt_later(&from, &to), to);
            assert_eq!(offered_in(&to), [("a".to_owned(), expected.0.to_owned(), expected.1.to_owned())], "{old} | {new}");
            let left = if from.exists() { names(&from) } else { Vec::new() };
            assert_eq!(left, *kept, "{old} | {new}");
        }
    }

    /// Another program wrote a newer copy with its sidecar at the old name, so the held copy gets a free key and no sidecar.
    #[test]
    fn a_sidecar_stays_with_a_newer_copy_at_the_old_name() {
        let sidecar = r#"{"name":"mine","original":null,"extension":"pcraft","revision":1}"#;
        let scratch = craft_testkit::temp::TempDir::new("recovery-newer-sidecar").unwrap();
        let (from, to) = (scratch.path().join("from"), scratch.path().join("to"));
        fill(&from, ".a.pcraft.1-0.held a.json", sidecar, "");
        fill(&to, "a.pcraft a.png", sidecar, "");
        std::fs::write(from.join("a.pcraft"), "more").unwrap();
        assert_eq!(adopt_later(&from, &to), to);
        assert_eq!(names(&from), ["a.json", "a.pcraft"]);
        assert_eq!(std::fs::read(from.join("a.pcraft")).unwrap(), b"more");
        assert_eq!(names(&to), ["a-1.pcraft", "a.pcraft", "a.png"]);
        assert_eq!(std::fs::read(to.join("a-1.pcraft")).unwrap(), b"work");
    }

    /// A copy in the old folder can be unable to move, so it does not stand for the one set aside in the new folder.
    #[test]
    fn a_copy_left_aside_in_the_new_folder_stays_when_the_old_one_has_the_same() {
        let sidecar = r#"{"name":"mine","original":null,"extension":"pcraft","revision":1}"#;
        let of_image = r#"{"name":"image","original":null,"extension":"png","revision":1}"#;
        for old in ["a.pcraft", "a.pcraft a.json", "a.pcraft a.png a.json?"] {
            let scratch = craft_testkit::temp::TempDir::new("recovery-same-aside").unwrap();
            let (from, to) = (scratch.path().join("from"), scratch.path().join("to"));
            fill(&from, old, sidecar, of_image);
            fill(&to, ".a.pcraft.1-0.checked a.json", sidecar, of_image);
            let before = names(&from);
            assert_eq!(adopt_later(&from, &to), to);
            assert_eq!(offered_in(&to), [("a".to_owned(), "mine".to_owned(), "work".to_owned())], "{old}");
            assert_eq!(names(&from), before, "{old}");
        }
    }

    /// A move never gives a sidecar a free key, so one with the same contents there is of another copy.
    #[test]
    fn a_held_sidecar_stays_when_only_another_key_has_the_same_one() {
        let sidecar = r#"{"name":"mine","original":null,"extension":"pcraft","revision":1}"#;
        for suffix in [".held", ".checked"] {
            let scratch = craft_testkit::temp::TempDir::new("recovery-other-sidecar").unwrap();
            let (from, to) = (scratch.path().join("from"), scratch.path().join("to"));
            fill(&from, &format!("a.pcraft .a.json.1-0{suffix}"), sidecar, "");
            fill(&to, "a-1.json", sidecar, "");
            assert_eq!(adopt_later(&from, &to), to);
            assert_eq!(names(&to), ["a-1.json", "a.json", "a.pcraft"], "{suffix}");
            assert_eq!(offered_in(&to), [("a".to_owned(), "mine".to_owned(), "work".to_owned())], "{suffix}");
        }
    }

    /// With many copies in the folder, a read of it for each one would make the start slow.
    #[test]
    fn copies_of_other_keys_and_contents_do_not_have_the_folder_read_again() {
        let reads = |others: usize| {
            let scratch = craft_testkit::temp::TempDir::new("recovery-many-copies").unwrap();
            let (from, to) = (scratch.path().join("from"), scratch.path().join("to"));
            fill(&from, ".a.pcraft.1-0.held", "", "");
            fill(&to, "", "", "");
            for n in 0..others {
                std::fs::write(to.join(format!("b{n}.pcraft")), "work").unwrap();
                std::fs::write(to.join(format!("a-{}.pcraft", n + 1)), "other").unwrap();
            }
            let before = LISTED.get();
            put_back_or_rename(&from.join(".a.pcraft.1-0.held"), &from.join("a.pcraft"), [&from, &to]);
            assert_eq!(names(&from), ["a.pcraft"], "{others} others");
            LISTED.get() - before
        };
        assert_eq!(reads(30), reads(1));
    }

    thread_local! {
        /// How often this thread has read the names in a folder.
        pub(super) static LISTED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }

    /// Makes `dir` with `files`: `!` after a name stands for an empty file and `?` for the sidecar `of_image`; a copy has
    /// `work` in it and an image `image`.
    fn fill(dir: &std::path::Path, files: &str, sidecar: &str, of_image: &str) {
        std::fs::create_dir(dir).unwrap();
        for file in files.split_whitespace() {
            let contents = match file {
                _ if file.ends_with('!') => "",
                _ if file.ends_with('?') => of_image,
                _ if file.contains(".json") => sidecar,
                _ if file.contains(".png") => "image",
                _ => "work",
            };
            std::fs::write(dir.join(file.trim_end_matches(['!', '?'])), contents).unwrap();
        }
    }

    /// The key, the name and the contents of each copy that the store in `dir` offers.
    fn offered_in(dir: &std::path::Path) -> Vec<(String, String, String)> {
        let offered = crate::autosave::RecoveryStore::open(dir).unwrap().leftovers();
        offered.into_iter().map(|entry| (entry.key, entry.meta.name, std::fs::read_to_string(&entry.path).unwrap())).collect()
    }

    /// Its copy could not be put back, as while another program has it open on Windows. With the sidecar there, the empty
    /// file would be offered.
    #[test]
    fn a_sidecar_waits_while_its_copy_is_set_aside_beside_an_empty_file() {
        let sidecar = r#"{"name":"a","original":null,"extension":"pcraft","revision":1}"#;
        for (empty, left) in [(None, vec![]), (Some("a.png"), vec!["a.json"])] {
            let scratch = craft_testkit::temp::TempDir::new("recovery-aside-empty").unwrap();
            let (from, to) = (scratch.path().join("from"), scratch.path().join("to"));
            for dir in [&from, &to] {
                std::fs::create_dir(dir).unwrap();
            }
            std::fs::write(from.join("a.json"), sidecar).unwrap();
            std::fs::write(to.join(".a.pcraft.1-0.checked"), "work").unwrap();
            if let Some(name) = empty {
                std::fs::write(to.join(name), "").unwrap();
            }
            assert!(move_entries(&from, &to));
            assert_eq!(names(&from), left, "{empty:?}");
        }
    }

    /// Every state in which the move of a copy and its sidecar can end, with hard links, without them and as a copy, and
    /// those of a return. The next launch offers the copy with what its sidecar says, whatever other copy has its key.
    #[test]
    fn a_move_that_ends_between_any_two_steps_loses_neither_the_copy_nor_its_sidecar() {
        let sidecar = r#"{"name":"mine","original":null,"extension":"pcraft","revision":1}"#;
        // What is in the old and in the new folder. `!` stands for an empty file.
        let states: &[[&str; 2]] = &[
            ["a.pcraft a.json", ""],
            [".a.pcraft.1-0.held a.json", ""],
            [".a.pcraft.1-0.held a.json", "a.pcraft!"],
            [".a.pcraft.1-0.held a.json", ".a.pcraft.1-2.moving"],
            [".a.pcraft.1-0.held a.json", "a.pcraft"],
            ["a.json", "a.pcraft"],
            [".a.json.1-1.held", "a.pcraft"],
            [".a.json.1-1.held", "a.pcraft a.json!"],
            [".a.json.1-1.held", "a.pcraft .a.json.1-2.moving"],
            [".a.json.1-1.held", "a.pcraft a.json"],
            ["", "a.pcraft a.json"],
            // A return to the old name.
            [".a.pcraft.1-0.held a.pcraft! a.json", ""],
            [".a.json.1-1.held a.json!", "a.pcraft"],
            [".a.pcraft.1-0.held .a.json.1-1.held", ""],
            [".a.pcraft.1-0.held a.pcraft! .a.json.1-1.held a.json!", ""],
        ];
        for [old, new] in states {
            for beside in [false, true] {
                let scratch = craft_testkit::temp::TempDir::new("recovery-any-step").unwrap();
                let (from, to) = (scratch.path().join("from"), scratch.path().join("to"));
                for (dir, files) in [(&from, old), (&to, new)] {
                    std::fs::create_dir(dir).unwrap();
                    for file in files.split_whitespace() {
                        let contents = if file.contains(".json") { sidecar } else { "work" };
                        std::fs::write(dir.join(file.trim_end_matches('!')), if file.ends_with('!') { "" } else { contents }).unwrap();
                    }
                }
                if beside {
                    std::fs::write(from.join("a.png"), "image").unwrap();
                }
                assert_eq!(adopt_later(&from, &to), to);
                let offered = crate::autosave::RecoveryStore::open(&to).unwrap().leftovers();
                let offered: Vec<_> =
                    offered.iter().map(|entry| (&*entry.key, &*entry.meta.name, std::fs::read_to_string(&entry.path).unwrap())).collect();
                assert_eq!(offered, [("a", "mine", "work".to_owned())], "{old} | {new}, beside another: {beside}");
                let left = if from.exists() { names(&from) } else { Vec::new() };
                let other = |name: &String| !["a.json", "a.pcraft", "a.png"].contains(&&**name) && !name.starts_with("instance-");
                assert_eq!(left.into_iter().chain(names(&to)).filter(other).collect::<Vec<_>>(), [""; 0], "{old} | {new}, beside another: {beside}");
            }
        }
    }

    /// Longer than one read, with the only difference in the last byte.
    #[test]
    fn files_of_one_length_are_compared_to_their_end() {
        let scratch = craft_testkit::temp::TempDir::new("recovery-same-contents").unwrap();
        let [one, same, other, short] = ["one", "same", "other", "short"].map(|name| scratch.path().join(name));
        let mut contents = vec![7_u8; 100_000];
        for path in [&one, &same] {
            std::fs::write(path, &contents).unwrap();
        }
        std::fs::write(&short, &contents[1..]).unwrap();
        contents[99_999] = 8;
        std::fs::write(&other, &contents).unwrap();
        assert_eq!([&same, &other, &short].map(|path| super::has_same_contents(&one, path).unwrap()), [true, false, false]);
    }

    /// The older copy or another one moved and the old folder is gone. A later launch still offers what stayed aside in
    /// the new folder.
    #[test]
    fn a_copy_left_aside_in_the_new_folder_is_offered_after_the_old_folder_is_gone() {
        for older_moved in [true, false] {
            let scratch = craft_testkit::temp::TempDir::new("recovery-aside-later").unwrap();
            let (from, to) = (scratch.path().join("from"), scratch.path().join("to"));
            for dir in [&from, &to] {
                std::fs::create_dir(dir).unwrap();
            }
            let adopt = || super::adopt_waiting(&from, &to, std::time::Duration::ZERO);
            std::fs::write(to.join(".a.pcraft.1-0.checked"), "newer").unwrap();
            let expected = if older_moved {
                std::fs::remove_dir(&from).unwrap();
                std::fs::write(to.join("a.pcraft"), "older").unwrap();
                [("a", "older"), ("a-1", "newer")]
            } else {
                // Its name is taken for now, and the other copy moves.
                let theirs = std::fs::File::create(to.join("a.pcraft")).unwrap();
                std::fs::write(from.join("b.pcraft"), "other").unwrap();
                assert_eq!(adopt(), to);
                assert_eq!((from.exists(), names(&to)), (false, [".a.pcraft.1-0.checked", "a.pcraft", "b.pcraft"].map(str::to_owned).to_vec()));
                theirs.set_modified(std::time::SystemTime::now() - 2 * super::NEW_FILE).unwrap();
                [("a", "newer"), ("b", "other")]
            };
            assert_eq!(adopt(), to);
            let offered = crate::autosave::RecoveryStore::open(&to).unwrap().leftovers();
            let mut offered: Vec<_> = offered.iter().map(|entry| (entry.key.as_str(), std::fs::read_to_string(&entry.path).unwrap())).collect();
            offered.sort();
            assert_eq!(offered, expected.map(|(key, contents)| (key, contents.to_owned())), "the older copy moved: {older_moved}");
        }
    }

    /// The name of the copy is taken by a new empty file for now. With the whole folder, that one and the sidecar would move
    /// and be offered.
    #[test]
    fn the_parts_of_a_copy_left_aside_wait_for_it_also_without_a_new_folder() {
        let scratch = craft_testkit::temp::TempDir::new("recovery-aside-parts").unwrap();
        let (from, to) = (scratch.path().join("from"), scratch.path().join("to"));
        std::fs::create_dir(&from).unwrap();
        let sidecar = r#"{"name":"a","original":null,"extension":"pcraft","revision":1}"#;
        for (name, contents) in [(".a.pcraft.1-0.checked", "work"), ("a.json", sidecar), ("b.png", "other")] {
            std::fs::write(from.join(name), contents).unwrap();
        }
        let theirs = std::fs::File::create(from.join("a.pcraft")).unwrap();
        let adopt = || super::adopt_waiting(&from, &to, std::time::Duration::ZERO);
        assert_eq!(adopt(), to);
        assert_eq!((names(&from).join(" "), names(&to).join(" ")), (".a.pcraft.1-0.checked a.json a.pcraft".into(), "b.png".into()));

        theirs.set_modified(std::time::SystemTime::now() - 2 * super::NEW_FILE).unwrap();
        assert_eq!(adopt(), to);
        assert_eq!((from.exists(), names(&to).join(" ")), (false, "a.json a.pcraft b.png".into()));
        assert_eq!(std::fs::read_to_string(to.join("a.pcraft")).unwrap(), "work");
    }

    /// A sidecar that can't be read does not say which of the two copies it describes, so only one would be offered.
    #[test]
    fn a_copy_left_aside_beside_another_with_a_broken_sidecar_is_offered_too() {
        let scratch = craft_testkit::temp::TempDir::new("recovery-broken-sidecar").unwrap();
        let (from, to) = (scratch.path().join("from"), scratch.path().join("to"));
        std::fs::create_dir(&to).unwrap();
        for (name, contents) in [(".a.pcraft.1-0.checked", "aside"), ("a.png", "other"), ("a.json", "{")] {
            std::fs::write(to.join(name), contents).unwrap();
        }
        assert_eq!(super::adopt_waiting(&from, &to, std::time::Duration::ZERO), to);
        let offered = crate::autosave::RecoveryStore::open(&to).unwrap().leftovers();
        let mut offered: Vec<_> = offered.iter().map(|entry| (entry.key.as_str(), std::fs::read_to_string(&entry.path).unwrap())).collect();
        offered.sort();
        assert_eq!(offered, [("a", "other".to_owned()), ("a-1", "aside".to_owned())]);
    }

    /// A key that such a folder already has would hide the copy, and a held part in it would be lost from sight. A file
    /// stands for a folder whose names can't be read, which would not stop an administrator.
    #[test]
    fn a_folder_that_cannot_be_listed_gives_no_free_key() {
        let scratch = craft_testkit::temp::TempDir::new("recovery-not-listed").unwrap();
        let (from, unlisted) = (scratch.path().join("from"), scratch.path().join("unlisted"));
        std::fs::create_dir(&from).unwrap();
        std::fs::write(&unlisted, b"").unwrap();
        let original = from.join("a.pcraft");
        assert_eq!(super::free_name(&original, [&from, &scratch.path().join("missing")]).unwrap(), "a-1.pcraft");
        let refused = super::free_name(&original, [&from, &unlisted]).unwrap_err();
        assert_eq!(refused.kind(), std::fs::read_dir(&unlisted).unwrap_err().kind());
        assert!(put_back_parts(&unlisted, &from, |_| Ok(())), "a part can be held there");
        assert!(!put_back_parts(&from, &unlisted, |_| Ok(())));
    }

    /// The folder that took the name stays, and the entries can move into it.
    #[test]
    fn a_refused_rename_over_the_new_folder_leaves_both_folders() {
        let scratch = craft_testkit::temp::TempDir::new("recovery-folder-refused").unwrap();
        let (from, to) = (scratch.path().join("from"), scratch.path().join("to"));
        std::fs::create_dir(&from).unwrap();
        std::fs::write(from.join("a.pcraft"), b"work").unwrap();
        let error = rename_new_folder(&NoHardLinks { replaces_folders: false }, &from, &to).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::AlreadyExists);
        assert_eq!((names(&from), names(&to).len()), (vec!["a.pcraft".to_owned()], 0));
        assert_eq!(adopt_locked(&from, &to), to);
        assert_eq!(names(&to), ["a.pcraft"]);
        assert!(!from.exists());
    }

    #[test]
    fn a_folder_is_not_moved_over_one_that_exists() {
        let scratch = craft_testkit::temp::TempDir::new("recovery-folder-exists").unwrap();
        let (from, to, free) = (scratch.path().join("from"), scratch.path().join("to"), scratch.path().join("free"));
        for dir in [&from, &to] {
            std::fs::create_dir(dir).unwrap();
        }
        std::fs::write(from.join("a.pcraft"), b"work").unwrap();
        let mut systems: Vec<&dyn craft_atomic::AtomicFs> = vec![&craft_atomic::RealFs];
        // Windows can refuse a rename over a folder.
        if cfg!(unix) {
            systems.push(&NoHardLinks { replaces_folders: true });
        }
        for fs in systems {
            assert_eq!(rename_new_folder(fs, &from, &to).unwrap_err().kind(), std::io::ErrorKind::AlreadyExists);
            assert_eq!((names(&from), names(&to).len()), (vec!["a.pcraft".to_owned()], 0));
            rename_new_folder(fs, &from, &free).unwrap();
            assert_eq!(std::fs::read(free.join("a.pcraft")).unwrap(), b"work");
            assert_eq!(names(scratch.path()), ["free", "to"]);
            std::fs::rename(&free, &from).unwrap();
        }
    }

    /// The empty folder appears after the first look at the new name.
    #[test]
    fn a_folder_that_appears_during_the_move_is_not_replaced() {
        let scratch = craft_testkit::temp::TempDir::new("recovery-folder-appears").unwrap();
        let (from, to) = (scratch.path().join("from"), scratch.path().join("to"));
        std::fs::create_dir(&from).unwrap();
        std::fs::write(from.join("a.pcraft"), b"work").unwrap();
        let making = |path: &std::path::Path| if path == from { std::fs::create_dir(&to) } else { Ok(()) };
        let error = move_path_with(&from, &to, making, craft_atomic::rename_new).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::AlreadyExists);
        assert_eq!((names(&from), names(&to).len()), (vec!["a.pcraft".to_owned()], 0));
    }

    /// The copy goes back to its name, since the next launch removes an empty file only for a held one.
    #[test]
    fn an_empty_file_of_another_program_keeps_no_copy_held() {
        let scratch = craft_testkit::temp::TempDir::new("recovery-other-empty-file").unwrap();
        let (old, new) = (scratch.path().join("a.pcraft"), scratch.path().join("moved.pcraft"));
        std::fs::write(&old, b"work").unwrap();
        let making = |_: &std::path::Path| {
            std::fs::write(&new, b"")?;
            Err(std::io::ErrorKind::PermissionDenied.into())
        };
        let error = move_path_with(&old, &new, making, craft_atomic::rename_new).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::AlreadyExists);
        assert_eq!((std::fs::read(&old).unwrap(), std::fs::read(&new).unwrap()), (b"work".to_vec(), Vec::new()));
        assert_eq!(names(scratch.path()), ["a.pcraft", "moved.pcraft"]);
    }

    /// The entries of a held folder move into a folder made again at its name, and a file there stays.
    #[test]
    fn a_held_folder_merges_into_the_folder_made_again() {
        let scratch = craft_testkit::temp::TempDir::new("recovery-held-folder").unwrap();
        let (held, original) = (scratch.path().join("held"), scratch.path().join("original"));
        for dir in [&held, &original] {
            std::fs::create_dir(dir).unwrap();
        }
        for name in ["a.pcraft", "b.pcraft"] {
            std::fs::write(held.join(name), b"work").unwrap();
        }
        std::fs::write(original.join("b.pcraft"), b"more").unwrap();
        put_back(&held, &original);
        assert_eq!((names(&held), names(&original)), (vec!["b.pcraft".to_owned()], vec!["a.pcraft".to_owned(), "b.pcraft".to_owned()]));
        assert_eq!(std::fs::read(original.join("b.pcraft")).unwrap(), b"more");
    }

    /// An earlier launch left a copy aside in the folder, and then the whole folder was held. A file set aside whose name
    /// is taken stays there.
    #[test]
    fn a_copy_left_aside_in_a_held_folder_is_offered() {
        for (suffix, taken) in [(".checked", false), (".held", false), (".checked", true)] {
            let scratch = craft_testkit::temp::TempDir::new("recovery-held-aside").unwrap();
            let (from, to) = (scratch.path().join("from"), scratch.path().join("to"));
            let held = scratch.path().join(".from.1-0.held");
            for dir in [&held, &from] {
                std::fs::create_dir(dir).unwrap();
            }
            let aside = format!(".a.pcraft.1-0{suffix}");
            std::fs::write(held.join(&aside), b"work").unwrap();
            std::fs::write(from.join("b.pcraft"), b"other").unwrap();
            if taken {
                std::fs::write(from.join(&aside), b"theirs").unwrap();
            }
            assert_eq!(adopt_locked(&from, &to), to);
            assert_eq!((from.exists(), names(&to)), (false, vec!["a.pcraft".to_owned(), "b.pcraft".to_owned()]), "{suffix}, taken: {taken}");
            let offered = std::fs::read(to.join("a.pcraft")).unwrap();
            if taken {
                assert_eq!((offered, names(&held)), (b"theirs".to_vec(), vec![aside.clone()]));
                assert_eq!(std::fs::read(held.join(&aside)).unwrap(), b"work");
            } else {
                assert_eq!((offered, held.exists()), (b"work".to_vec(), false), "{suffix}");
            }
        }
    }

    /// The copy is still set aside when its sidecar follows it, and has its name back before the next move.
    #[test]
    fn a_sidecar_leaves_a_held_folder_together_with_its_copy() {
        let sidecar = r#"{"name":"a","original":null,"extension":"pcraft","revision":1}"#;
        for suffix in [".checked", ".held"] {
            let scratch = craft_testkit::temp::TempDir::new("recovery-held-both").unwrap();
            let (from, to) = (scratch.path().join("from"), scratch.path().join("to"));
            let held = scratch.path().join(".from.1-0.held");
            for dir in [&held, &from] {
                std::fs::create_dir(dir).unwrap();
            }
            for (path, contents) in
                [(held.join(format!(".a.pcraft.1-0{suffix}")), "work"), (held.join("a.json"), sidecar), (from.join("b.png"), "image")]
            {
                std::fs::write(path, contents).unwrap();
            }
            assert_eq!(adopt_locked(&from, &to), to);
            assert_eq!((held.exists(), names(&to).join(" ")), (false, "a.json a.pcraft b.png".to_owned()), "{suffix}");
            assert_eq!(std::fs::read(to.join("a.pcraft")).unwrap(), b"work", "{suffix}");
        }
    }

    /// In the new folder, the sidecar would name the copy that is set aside, beside a copy with another extension.
    #[test]
    fn a_copy_left_aside_in_a_held_folder_waits_with_its_sidecar_while_its_key_is_taken() {
        let sidecar = r#"{"name":"a","original":null,"extension":"pcraft","revision":1}"#;
        for suffix in [".checked", ".held"] {
            let scratch = craft_testkit::temp::TempDir::new("recovery-held-key").unwrap();
            let (from, to) = (scratch.path().join("from"), scratch.path().join("to"));
            let held = scratch.path().join(".from.1-0.held");
            for dir in [&held, &from] {
                std::fs::create_dir(dir).unwrap();
            }
            let aside = format!(".a.pcraft.1-0{suffix}");
            for (path, contents) in [(held.join(&aside), "work"), (held.join("a.json"), sidecar), (from.join("a.png"), "image")] {
                std::fs::write(path, contents).unwrap();
            }
            assert_eq!(adopt_locked(&from, &to), to);
            assert_eq!((names(&held), names(&to)), (vec![aside, "a.json".to_owned()], vec!["a.png".to_owned()]));
        }
    }

    /// Only a regular file under a name that a move gives is another name of the copy. Without the file set aside, a link
    /// would lead nowhere, and the copy is not offered under a name of another kind, with a key that the store does not
    /// list, or with one that its sidecar gives another copy.
    #[cfg(unix)]
    #[test]
    fn a_link_or_a_foreign_name_of_a_held_copy_does_not_remove_it() {
        for (name, is_link, beside) in [
            ("a-1.pcraft", true, false),
            ("backup.pcraft", false, false),
            ("a-1.json", false, false),
            ("a-!.pcraft", false, false),
            ("a-1.pcraft", false, true),
        ] {
            let scratch = craft_testkit::temp::TempDir::new("recovery-held-alias").unwrap();
            let (from, to) = (scratch.path().join("from"), scratch.path().join("to"));
            for dir in [&from, &to] {
                std::fs::create_dir(dir).unwrap();
            }
            let held = from.join(".a.pcraft.1-0.held");
            std::fs::write(&held, b"work").unwrap();
            if is_link {
                std::os::unix::fs::symlink(&held, to.join(name)).unwrap();
            } else {
                std::fs::hard_link(&held, to.join(name)).unwrap();
            }
            if beside {
                std::fs::write(to.join("a-1.png"), b"image").unwrap();
                std::fs::write(to.join("a-1.json"), r#"{"name":"a","original":null,"extension":"png","revision":1}"#).unwrap();
            }
            assert_eq!(adopt_locked(&from, &to), to);
            assert!(names(&to).contains(&"a.pcraft".to_owned()), "{name}: {:?}", names(&to));
            assert_eq!(std::fs::read(to.join("a.pcraft")).unwrap(), b"work", "{name}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_held_link_is_not_followed_when_its_name_is_a_folder_again() {
        let scratch = craft_testkit::temp::TempDir::new("recovery-held-link").unwrap();
        let (held, original, target) = (scratch.path().join("held"), scratch.path().join("original"), scratch.path().join("target"));
        for dir in [&original, &target] {
            std::fs::create_dir(dir).unwrap();
        }
        std::fs::write(target.join("a.pcraft"), b"work").unwrap();
        std::os::unix::fs::symlink(&target, &held).unwrap();
        put_back(&held, &original);
        assert_eq!((names(&target), names(&original).len()), (vec!["a.pcraft".to_owned()], 0));
        assert_eq!(std::fs::read_link(&held).unwrap(), target);
        std::fs::remove_dir(&original).unwrap();
        put_back(&held, &original);
        assert_eq!(std::fs::read_link(&original).unwrap(), target);
        assert_eq!(names(scratch.path()), ["original", "target"]);
    }

    #[test]
    fn a_side_path_is_never_one_that_an_ended_process_left() {
        let scratch = craft_testkit::temp::TempDir::new("recovery-side-path").unwrap();
        let copy = scratch.path().join("a.pcraft");
        let first = side_path(&copy, ".held").unwrap();
        let name = first.file_name().unwrap().to_str().unwrap();
        let (stem, number) = name.strip_suffix(".held").unwrap().rsplit_once('-').unwrap();
        let number: u32 = number.parse().unwrap();
        for left in number..number + 64 {
            std::fs::write(scratch.path().join(format!("{stem}-{left}.held")), b"work").unwrap();
        }
        assert!(!side_path(&copy, ".held").unwrap().exists());
    }

    #[cfg(unix)]
    use super::{STAGED, make_all_private, make_private, move_path};

    #[cfg(unix)]
    #[test]
    fn the_privacy_walk_skips_a_removed_sibling_but_requires_the_root() {
        let scratch = craft_testkit::temp::TempDir::new("recovery-removed-sibling").unwrap();
        let root = scratch.path();
        let (first, second) = (root.join("first"), root.join("second"));
        for path in [&first, &second] {
            std::fs::write(path, b"work").unwrap();
        }
        let visited = std::cell::Cell::new(0);
        make_all_private(root, |path| {
            if path != root {
                visited.set(visited.get() + 1);
                std::fs::remove_file(if path == first { &second } else { &first })?;
            }
            Ok(())
        })
        .unwrap();
        assert_eq!(visited.get(), 1);
        let error = make_all_private(&root.join("missing"), |_| Ok(())).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::NotFound);
    }

    #[cfg(unix)]
    #[test]
    fn moving_a_copy_keeps_a_newer_copy_at_the_old_name() {
        use std::os::unix::fs::PermissionsExt as _;
        let scratch = craft_testkit::temp::TempDir::new("recovery-replaced").unwrap();
        let (old, new) = (scratch.path().join("a.pcraft"), scratch.path().join("moved.pcraft"));
        std::fs::write(&old, b"work").unwrap();
        std::fs::set_permissions(&old, std::fs::Permissions::from_mode(0o644)).unwrap();
        let replacing = |path: &std::path::Path| {
            make_private(path)?;
            std::fs::write(&old, b"more")
        };
        move_path_with(&old, &new, replacing, craft_atomic::rename_new).unwrap();
        assert_eq!(std::fs::read(&new).unwrap(), b"work");
        assert_eq!(std::fs::metadata(&new).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(std::fs::read(&old).unwrap(), b"more");
    }

    /// A folder stands for whatever has the name of a copy and is no file, such as a FIFO. It is not offered, so a copy that
    /// waited for it would never be seen.
    #[test]
    fn a_copy_does_not_wait_for_what_is_no_file() {
        for (old_folder, new_folder, left, moved) in [
            (None, Some("a.png"), vec![], vec!["a.pcraft", "a.png"]),
            (Some("a.png"), None, vec!["a.png"], vec!["a.pcraft"]),
            (Some("a.png"), Some("a.png"), vec!["a.png"], vec!["a.pcraft", "a.png"]),
            // The copy never replaces what has its own name.
            (None, Some("a.pcraft"), vec!["a.pcraft"], vec!["a.pcraft"]),
        ] {
            let scratch = craft_testkit::temp::TempDir::new("recovery-no-file").unwrap();
            let (from, to) = (scratch.path().join("from"), scratch.path().join("to"));
            for (dir, folder) in [(&from, old_folder), (&to, new_folder)] {
                std::fs::create_dir(dir).unwrap();
                if let Some(folder) = folder {
                    std::fs::create_dir(dir.join(folder)).unwrap();
                }
            }
            std::fs::write(from.join("a.pcraft"), b"work").unwrap();
            assert_eq!(adopt_locked(&from, &to), to);
            assert_eq!(if from.exists() { names(&from) } else { Vec::new() }, left, "{old_folder:?}, {new_folder:?}");
            assert_eq!(names(&to), moved, "{old_folder:?}, {new_folder:?}");
        }
    }

    #[test]
    fn a_copy_does_not_move_beside_a_sidecar_when_its_own_is_no_file() {
        for (sidecar_there, left, moved) in [(true, "a.json a.pcraft", "a.json"), (false, "a.json", "a.pcraft")] {
            let scratch = craft_testkit::temp::TempDir::new("recovery-sidecar-no-file").unwrap();
            let (from, to) = (scratch.path().join("from"), scratch.path().join("to"));
            std::fs::create_dir_all(from.join("a.json")).unwrap();
            std::fs::create_dir(&to).unwrap();
            std::fs::write(from.join("a.pcraft"), b"work").unwrap();
            if sidecar_there {
                std::fs::write(to.join("a.json"), r#"{"name":"b","original":null,"extension":"pcraft","revision":1}"#).unwrap();
            }
            assert_eq!(adopt_locked(&from, &to), to);
            assert_eq!([&from, &to].map(|dir| names(dir).join(" ")), [left, moved], "{sidecar_there}");
        }
    }

    /// The sidecar would name another copy in the new folder, which has the name of what it describes.
    #[test]
    fn a_sidecar_stays_with_what_is_no_file() {
        for (old, new, left, moved) in
            [("", "a.pcraft", "a.json a.pcraft", "a.pcraft"), ("a.png", "", "a.json a.pcraft", "a.png"), ("", "", "a.json a.pcraft", "")]
        {
            let scratch = craft_testkit::temp::TempDir::new("recovery-no-file-sidecar").unwrap();
            let (from, to) = (scratch.path().join("from"), scratch.path().join("to"));
            for (dir, copies) in [(&from, old), (&to, new)] {
                std::fs::create_dir(dir).unwrap();
                for copy in copies.split_whitespace() {
                    std::fs::write(dir.join(copy), b"work").unwrap();
                }
            }
            std::fs::create_dir(from.join("a.pcraft")).unwrap();
            std::fs::write(from.join("a.json"), r#"{"name":"a","original":null,"extension":"pcraft","revision":1}"#).unwrap();
            assert_eq!(adopt_locked(&from, &to), to);
            assert_eq!([&from, &to].map(|dir| names(dir).join(" ")), [left, moved], "{old} | {new}");
        }
    }

    /// To open a FIFO for reading waits until something writes to it. The copies move, also the one at its own name.
    #[cfg(unix)]
    #[test]
    fn a_fifo_that_is_set_aside_is_not_opened() {
        use std::os::unix::fs::OpenOptionsExt as _;
        for (suffix, copy, left, moved) in [
            (".held", "a.pcraft", vec![".a.pcraft.1-0.held"], vec!["a.pcraft"]),
            (".checked", "a.pcraft", vec![".a.pcraft.1-0.checked"], vec!["a.pcraft"]),
            (".held", "b.pcraft", vec![], vec!["a.pcraft", "b.pcraft"]),
            (".checked", "b.pcraft", vec![], vec!["a.pcraft", "b.pcraft"]),
        ] {
            let scratch = craft_testkit::temp::TempDir::new("recovery-fifo").unwrap();
            let (from, to, pipe) = (scratch.path().join("from"), scratch.path().join("to"), scratch.path().join("pipe"));
            std::fs::create_dir(&from).unwrap();
            std::fs::write(from.join(copy), b"work").unwrap();
            assert!(std::process::Command::new("mkfifo").arg(&pipe).status().unwrap().success());
            std::fs::hard_link(&pipe, from.join(format!(".a.pcraft.1-0{suffix}"))).unwrap();
            let mut was_opened = false;
            std::thread::scope(|threads| {
                let adopting = threads.spawn(|| adopt_locked(&from, &to));
                // This open succeeds only while the FIFO is open for reading, and it ends the wait there.
                let mut writer = std::fs::OpenOptions::new();
                writer.write(true).custom_flags(rustix::fs::OFlags::NONBLOCK.bits().cast_signed());
                while !adopting.is_finished() {
                    was_opened |= writer.open(&pipe).is_ok();
                    std::thread::yield_now();
                }
                assert_eq!(adopting.join().unwrap(), to);
            });
            assert!(!was_opened, "{suffix}, {copy}");
            assert_eq!(if from.exists() { names(&from) } else { Vec::new() }, left, "{suffix}, {copy}");
            assert_eq!(names(&to), moved, "{suffix}, {copy}");
            assert_eq!(std::fs::read(to.join(copy)).unwrap(), b"work", "{suffix}, {copy}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_link_moves_as_a_single_entry_and_its_target_keeps_its_mode() {
        use std::os::unix::fs::{PermissionsExt as _, symlink};
        let scratch = craft_testkit::temp::TempDir::new("recovery-link").unwrap();
        let (old, new, target) = (scratch.path().join("old"), scratch.path().join("new"), scratch.path().join("target"));
        std::fs::write(&target, b"work").unwrap();
        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o644)).unwrap();
        symlink(&target, &old).unwrap();
        move_path(&old, &new).unwrap();
        assert_eq!(std::fs::symlink_metadata(&old).unwrap_err().kind(), std::io::ErrorKind::NotFound);
        assert_eq!(std::fs::read_link(&new).unwrap(), target);
        assert_eq!(std::fs::metadata(&target).unwrap().permissions().mode() & 0o777, 0o644);
    }

    /// A volume without hard links, such as one with exFAT.
    struct NoHardLinks {
        /// Whether a rename can replace an empty folder.
        replaces_folders: bool,
    }

    impl craft_atomic::AtomicFs for NoHardLinks {
        fn create_new(&self, path: &std::path::Path, permissions: craft_atomic::NewFilePermissions) -> std::io::Result<std::fs::File> {
            craft_atomic::RealFs.create_new(path, permissions)
        }
        fn sync(&self, file: &std::fs::File) -> std::io::Result<()> {
            craft_atomic::RealFs.sync(file)
        }
        fn rename(&self, from: &std::path::Path, to: &std::path::Path) -> std::io::Result<()> {
            if !self.replaces_folders && to.is_dir() {
                return Err(std::io::ErrorKind::PermissionDenied.into());
            }
            craft_atomic::RealFs.rename(from, to)
        }
        fn hard_link(&self, _: &std::path::Path, _: &std::path::Path) -> std::io::Result<()> {
            Err(std::io::ErrorKind::Unsupported.into())
        }
        fn remove(&self, path: &std::path::Path) -> std::io::Result<()> {
            craft_atomic::RealFs.remove(path)
        }
        fn sync_dir(&self, dir: &std::path::Path) -> std::io::Result<()> {
            craft_atomic::RealFs.sync_dir(dir)
        }
        fn set_permissions(&self, file: &std::fs::File, perms: std::fs::Permissions) -> std::io::Result<()> {
            craft_atomic::RealFs.set_permissions(file, perms)
        }
        #[cfg(unix)]
        fn set_group(&self, file: &std::fs::File, gid: u32) -> std::io::Result<()> {
            craft_atomic::RealFs.set_group(file, gid)
        }
    }

    /// A copy moves directly, and as a private copy when the direct move fails. Neither replaces a file.
    #[test]
    fn a_copy_moves_on_a_volume_without_hard_links() {
        for direct in [true, false] {
            let scratch = craft_testkit::temp::TempDir::new("recovery-no-links").unwrap();
            let (old, new) = (scratch.path().join("old.pcraft"), scratch.path().join("new.pcraft"));
            std::fs::write(&old, b"work").unwrap();
            let access = |_: &std::path::Path| if direct { Ok(()) } else { Err(std::io::ErrorKind::PermissionDenied.into()) };
            let rename_new =
                |from: &std::path::Path, to: &std::path::Path| craft_atomic::rename_new_custom(&NoHardLinks { replaces_folders: true }, from, to);
            move_path_with(&old, &new, access, rename_new).unwrap();
            assert!(!old.exists(), "direct: {direct}");
            assert_eq!(std::fs::read(&new).unwrap(), b"work", "direct: {direct}");
            std::fs::write(&old, b"more").unwrap();
            assert_eq!(move_path_with(&old, &new, access, rename_new).unwrap_err().kind(), std::io::ErrorKind::AlreadyExists);
            assert_eq!((std::fs::read(&old).unwrap(), std::fs::read(&new).unwrap()), (b"more".to_vec(), b"work".to_vec()), "direct: {direct}");
            assert_eq!(std::fs::read_dir(scratch.path()).unwrap().count(), 2, "direct: {direct}, no other file is left");
        }
    }

    #[test]
    fn a_failed_move_puts_the_original_back() {
        let scratch = craft_testkit::temp::TempDir::new("recovery-rename-refused").unwrap();
        let (from, to) = (scratch.path().join("from"), scratch.path().join("to"));
        for dir in [&from, &to] {
            std::fs::create_dir(dir).unwrap();
        }
        let (old, new) = (from.join("old.pcraft"), to.join("new.pcraft"));
        std::fs::write(&old, b"work").unwrap();
        let attempts = std::cell::Cell::new(0);
        let rename_new = |_: &std::path::Path, _: &std::path::Path| {
            attempts.set(attempts.get() + 1);
            Err(std::io::ErrorKind::PermissionDenied.into())
        };
        let error = move_path_with(&old, &new, |_| Ok(()), rename_new).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::PermissionDenied);
        assert_eq!(attempts.get(), 2);
        assert_eq!(std::fs::read(&old).unwrap(), b"work");
        assert_eq!(std::fs::read_dir(&from).unwrap().count(), 1);
        assert_eq!(std::fs::read_dir(&to).unwrap().count(), 0);
    }

    /// The copy is the user's alone, and the original goes.
    #[cfg(unix)]
    #[test]
    fn what_cannot_be_made_private_is_moved_as_a_copy() {
        use std::os::unix::fs::PermissionsExt as _;
        let scratch = craft_testkit::temp::TempDir::new("recovery-refused").unwrap();
        let (file, folder) = (scratch.path().join("a.pcraft"), scratch.path().join("old"));
        std::fs::create_dir(&folder).unwrap();
        for path in [&file, &folder.join("b.pcraft")] {
            std::fs::write(path, b"work").unwrap();
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o644)).unwrap();
        }
        let moved = scratch.path().join("new");
        std::fs::create_dir(&moved).unwrap();
        for (from, to, copy) in [(&file, moved.join("a.pcraft"), "a.pcraft"), (&folder, moved.join("folder"), "folder/b.pcraft")] {
            move_path_with(from, &to, |_| Err(std::io::ErrorKind::PermissionDenied.into()), craft_atomic::rename_new).unwrap();
            assert!(!from.exists());
            assert_eq!(std::fs::read(moved.join(copy)).unwrap(), b"work");
            for path in [&to, &moved.join(copy)] {
                assert_eq!(std::fs::metadata(path).unwrap().permissions().mode() & 0o077, 0, "{}", path.display());
            }
        }
        for dir in [scratch.path(), &moved, &moved.join("folder")] {
            for entry in std::fs::read_dir(dir).unwrap() {
                let name = entry.unwrap().file_name();
                let name = name.to_string_lossy();
                assert!(!name.ends_with(HELD) && !name.ends_with(STAGED), "{name}");
            }
        }
    }

    /// The folder and the file in it are the user's alone, whatever access the originals gave.
    #[test]
    fn a_copied_recovery_folder_is_private() {
        let scratch = craft_testkit::temp::TempDir::new("recovery-copy").unwrap();
        #[cfg(windows)]
        {
            let icacls = std::process::Command::new("icacls").arg(scratch.path()).args(["/grant", "*S-1-5-32-545:(OI)(CI)R"]).output().unwrap();
            assert!(icacls.status.success(), "{}", String::from_utf8_lossy(&icacls.stderr));
        }
        let (old, new) = (scratch.path().join("old"), scratch.path().join("new"));
        std::fs::create_dir(&old).unwrap();
        #[cfg(windows)]
        assert!(crate::owner_only::sddl_of(&old).unwrap().contains(";S-1-5-32-545)"));
        std::fs::write(old.join("a.pcraft"), b"work").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(&old, std::fs::Permissions::from_mode(0o755)).unwrap();
            std::fs::set_permissions(old.join("a.pcraft"), std::fs::Permissions::from_mode(0o644)).unwrap();
        }
        copy_tree(&old, &new, 0).unwrap();
        assert_eq!(std::fs::read(new.join("a.pcraft")).unwrap(), b"work");
        for path in [new.clone(), new.join("a.pcraft")] {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt as _;
                assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o077, 0, "{}", path.display());
            }
            #[cfg(windows)]
            {
                use crate::owner_only::{current_user_sid, foreign_access, sddl_of};
                assert_eq!(foreign_access(&sddl_of(&path).unwrap(), &current_user_sid().unwrap()), None, "{}", path.display());
            }
        }
        assert_eq!(copy_tree(&old, &new, 0).unwrap_err().kind(), std::io::ErrorKind::AlreadyExists);
    }
}
