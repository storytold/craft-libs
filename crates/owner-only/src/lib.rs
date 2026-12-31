//! Owner-only files: a token file that only its user can read, as mode 0600 makes it on Unix.
//!
//! On Windows a file created in a folder inherits the folder's access list, and folders such as
//! a new folder at a drive root, `C:\Users\Public` or `C:\ProgramData` let every signed-in user
//! read what is created in them. `restrict_to_owner` replaces the whole list with the current
//! user and SYSTEM only, makes that user the owner, and checks the result. `create_private_dir`
//! creates a folder with that owner and list from the start, which the files created in it
//! inherit, so a file can be private from the moment it exists. `read_with_sddl` reads a file and its security descriptor
//! through one handle. [`foreign_access`] reads the descriptor in SDDL form, which names accounts
//! by SID and so reads the same in every Windows language, and says why another user could have
//! written or could read the file. They call the Windows security functions in this process, through
//! `craft_win32::security`, and start no other program. `runs_at_high_integrity` reads the
//! integrity level from the process's access token the same way.
//!
//! FAT32 and exFAT keep no access lists. On Windows, only the `_where_kept` functions that create a file or folder give you an
//! ordinary one there. When creating a file or folder, they ask the volume whether it keeps access lists only if the
//! new file or folder did not get its list. `restrict_to_owner_where_kept` leaves an existing file or folder there as it
//! is. Use the strict creation functions for credentials.
//!
//! On macOS a folder's access control list can hold entries that a new file or folder in it gets, whatever its mode is.
//! `has_access_list` tells whether a file or folder has entries, and `remove_access_list` takes the whole list away.
//! `remove_access_list_of` and `remove_access_list_opened_at` do that for an open file, and `remove_access_list_if_private`
//! for an open file whose mode lets only its owner use it. `remove_access_list_that_allows` leaves a list whose entries only
//! refuse.
//! `restrict_to_owner_where_kept` also takes the group's and others' mode bits of an existing file or folder away.
//! `open_new_file_without_list` creates a file with mode 0600 and no list, `replace_if_listed` replaces a new, empty file
//! that got one, and `create_private_dir_where_kept` and `create_private_dir_all_where_kept` create folders with mode 0700
//! and no list. On FAT32 and exFAT these succeed, and the volume keeps no permissions for the file or folder.
//!
//! On Linux and the other Unix systems `create_private_dir_where_kept`, `create_private_dir_all_where_kept` and
//! `restrict_to_owner_where_kept` set the mode, so a program can call these three on every desktop system. They edit no
//! access list themselves: on a volume with NFSv4 access lists, such as ZFS on FreeBSD, an entry for a named user can
//! still let that user in.
#![warn(missing_docs)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

#[cfg(windows)]
use craft_win32::security::{self, SecurityDescriptor};
#[cfg(windows)]
use std::sync::atomic::{AtomicU64, Ordering};

#[cfg(any(test, windows))]
mod descriptor;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(all(unix, not(target_os = "macos")))]
mod unix;

#[cfg(all(unix, not(target_os = "macos")))]
pub use unix::{create_private_dir_all_where_kept, create_private_dir_where_kept, restrict_to_owner_where_kept};

#[cfg(target_os = "macos")]
pub use macos::{
    create_private_dir_all_where_kept, create_private_dir_where_kept, has_access_list, open_new_file_without_list, remove_access_list,
    remove_access_list_if_private, remove_access_list_of, remove_access_list_opened_at, remove_access_list_that_allows, replace_if_listed,
    restrict_to_owner_where_kept,
};

/// Why the file whose security descriptor is `sddl` (`O:` owner and `D:` access list, in SDDL or
/// as `read_with_sddl` writes it) can't be trusted as user `me`'s own: it is owned by someone else, it has no
/// access list (everyone may use it), or it lets an account other than `me` or SYSTEM use it.
/// Accounts are compared by SID; `None` means it is `me`'s alone.
///
/// Stricter than OpenSSH's rule for private keys, which also lets Administrators in: an entry for
/// the Administrators group would let another administrator read the token without taking the
/// file over. `restrict_to_owner` never grants it, so the app's own file always passes; a file
/// that inherited it from a user's folder is refused.
pub fn foreign_access(sddl: &str, me: &str) -> Option<String> {
    foreign(sddl, me, false)
}

/// [`foreign_access`] for a folder's descriptor: an inherit-only entry (`IO`) counts too, since
/// every file and folder created in the folder gets it.
#[cfg(any(test, windows))]
fn foreign_folder_access(sddl: &str, me: &str) -> Option<String> {
    foreign(sddl, me, true)
}

/// [`foreign_access`], counting inherit-only entries when `inherit_only` is set.
fn foreign(sddl: &str, me: &str, inherit_only: bool) -> Option<String> {
    let me = me.trim();
    let owner = section(sddl, "O:");
    match owner {
        Some(o) if same_account(o, me) => {}
        Some(o) => return Some(format!("it is owned by {}", another_account(o, ""))),
        None => return Some("its owner can't be read".into()),
    }
    let Some(dacl) = section(sddl, "D:") else {
        return Some("it has no access list, so every user may read it".into());
    };
    if dacl.starts_with("NO_ACCESS_CONTROL") {
        return Some("it has no access control, so every user may read it".into());
    }
    for ace in dacl.split('(').skip(1) {
        let ace = ace.split(')').next().unwrap_or_default();
        let parts: Vec<&str> = ace.split(';').collect();
        // `type;flags;rights;object guid;inherited object guid;account SID[;(condition)]`.
        let (Some(kind), Some(flags)) = (parts.first(), parts.get(1)) else { continue };
        // Deny entries take access away, and inherit-only entries apply to children, not the file.
        let allows = matches!(*kind, "A" | "OA" | "XA" | "ZA");
        if !allows || (flags.contains("IO") && !inherit_only) {
            continue;
        }
        // An entry that grants access but names no account can't be shown to be the user's.
        let Some(sid) = parts.get(5).filter(|s| !s.is_empty()) else {
            return Some(format!("its access list has an entry that can't be read ({ace})"));
        };
        if !(same_account(sid, me) || matches!(*sid, "SY" | "S-1-5-18" | "OW" | "S-1-3-4")) {
            return Some(another_account(sid, "has access to it"));
        }
    }
    None
}

/// `another account (<sid>) <rest>`, with the account's name before its SID when it is one of the
/// well-known accounts a token file can carry, such as `another account, Administrators
/// (S-1-5-32-544), has access to it`. The SID stays, so the message reads the same in every
/// Windows language and can still be looked up.
fn another_account(sid: &str, rest: &str) -> String {
    match (well_known_name(sid), rest.is_empty()) {
        (Some(name), true) => format!("another account, {name} ({sid})"),
        (Some(name), false) => format!("another account, {name} ({sid}), {rest}"),
        (None, true) => format!("another account ({sid})"),
        (None, false) => format!("another account ({sid}) {rest}"),
    }
}

/// The English name Windows gives a well-known SID that can be on a file's access list or own it:
/// those a folder hands down at a drive root, in `C:\Users\Public` and in a user's profile, and
/// Everyone. The SIDs and names are Microsoft's public list of well-known SIDs
/// (<https://learn.microsoft.com/en-us/windows/win32/secauthz/well-known-sids>); the names are
/// the ones `icacls` shows, without the `BUILTIN\` or `NT AUTHORITY\` prefix. Any other SID,
/// a user's or a domain group's, has no fixed name and gets `None`.
fn well_known_name(sid: &str) -> Option<&'static str> {
    const NAMES: [(&str, &str); 8] = [
        ("S-1-1-0", "Everyone"),
        ("S-1-5-3", "BATCH"),
        ("S-1-5-4", "INTERACTIVE"),
        ("S-1-5-6", "SERVICE"),
        ("S-1-5-11", "Authenticated Users"),
        ("S-1-5-18", "SYSTEM"),
        ("S-1-5-32-544", "Administrators"),
        ("S-1-5-32-545", "Users"),
    ];
    NAMES.iter().find(|(known, _)| known.eq_ignore_ascii_case(sid)).map(|&(_, name)| name)
}

/// `section(sddl, "O:")` is the owner, `"D:"` the access list: the text after the tag up to the
/// next top-level tag.
fn section<'a>(sddl: &'a str, tag: &str) -> Option<&'a str> {
    let start = sddl.find(tag)?.checked_add(tag.len())?;
    let rest = sddl.get(start..)?;
    // The owner and group are bare SIDs; the access lists run until the next `X:` tag outside
    // parentheses.
    let mut depth = 0usize;
    let mut end = rest.len();
    for (i, c) in rest.char_indices() {
        match c {
            '(' => depth = depth.saturating_add(1),
            ')' => depth = depth.saturating_sub(1),
            ':' if depth == 0 && i > 0 => {
                // The tag is the one letter before this colon.
                end = rest.get(..i).and_then(|s| s.char_indices().last()).map_or(i, |(j, _)| j);
                break;
            }
            _ => {}
        }
    }
    rest.get(..end).map(str::trim)
}

/// Whether account `a` names user SID `me`. `OW` (owner rights) and `CO` are not users. An alias
/// is never taken for the user: [`read_with_sddl`] gives every account as a full SID, because
/// Windows' own SDDL writes some users by alias (the built-in Administrator as `LA`, whose SID
/// depends on the machine).
fn same_account(a: &str, me: &str) -> bool {
    a.eq_ignore_ascii_case(me)
}

/// The tools Windows ships that the tests run, by their paths under `%SystemRoot%\System32`.
#[cfg(all(test, windows))]
const WHOAMI: &str = "whoami.exe";
#[cfg(all(test, windows))]
const POWERSHELL: &str = r"WindowsPowerShell\v1.0\powershell.exe";
#[cfg(all(test, windows))]
const ICACLS: &str = "icacls.exe";
#[cfg(all(test, windows))]
const DISKPART: &str = "diskpart.exe";

#[cfg(all(test, windows))]
thread_local! {
    static TOOL_STARTS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// A tool Windows ships, started by its full path. Started by bare name, a `whoami.exe`,
/// `powershell.exe` or `icacls.exe` found first (next to the app, or earlier on the search path)
/// would answer instead.
///
/// Each tool is a console program and the app is not, so without `CREATE_NO_WINDOW` Windows gives
/// every one of them a console window of its own, which flashes up. The flag doesn't touch the pipes `output()` reads the answer through.
#[cfg(all(test, windows))]
fn system_tool(relative: &str) -> std::process::Command {
    use std::os::windows::process::CommandExt as _;
    TOOL_STARTS.set(TOOL_STARTS.get() + 1);
    /// `CREATE_NO_WINDOW`, from the Windows process creation flags.
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let root = std::env::var_os("SystemRoot").map_or_else(|| std::path::PathBuf::from(r"C:\Windows"), std::path::PathBuf::from);
    let mut command = std::process::Command::new(root.join("System32").join(relative));
    command.creation_flags(CREATE_NO_WINDOW);
    command
}

/// The SID of the user this process runs as, from the process's access token.
#[cfg(windows)]
pub fn current_user_sid() -> std::io::Result<String> {
    security::current_user_sid()
}

/// Whether `text` is a SID written in full, `S-1-5-21-…`, and nothing else.
#[cfg(any(test, windows))]
fn is_sid(text: &str) -> bool {
    // Every part after `S-1-` is a number; an empty remainder is one empty part, so it fails too.
    text.strip_prefix("S-1-").is_some_and(|numbers| numbers.split('-').all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit())))
}

/// The descriptor of a file, or with `inherit` of a folder whose files and folders inherit its
/// list, that belongs to user `me` and that only `me` and SYSTEM are on, with Full control. `P`
/// keeps the entries of the folder it is in out. `me` goes into the SDDL text, so anything but a
/// SID is refused.
#[cfg(windows)]
fn owner_descriptor(me: &str, inherit: bool) -> std::io::Result<SecurityDescriptor> {
    let me = me.trim();
    if !is_sid(me) {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "the owner is not given as a SID"));
    }
    let flags = if inherit { "OICI" } else { "" };
    SecurityDescriptor::from_sddl(&format!("O:{me}D:P(A;{flags};FA;;;{me})(A;{flags};FA;;;SY)"))
}

/// Whether this process runs at high or system integrity: its access token has the high
/// (`S-1-16-12288`) or system (`S-1-16-16384`) mandatory label, as it does for an app started with
/// "Run as administrator". Windows then blocks drag and drop and other window messages from apps
/// at a lower integrity level, such as File Explorer. This is the integrity level only, not a
/// check for administrator rights: a service account can run at system integrity without them. The
/// label is read in this process and no other program is started. When it can't be read, the
/// answer is `false`.
#[cfg(windows)]
pub fn runs_at_high_integrity() -> bool {
    security::current_integrity_sid().is_ok_and(|label| is_high_label(&label))
}

/// Whether the SID `label` is a mandatory label, `S-1-16-<level>`, at the high level (12288) or
/// above. Anything else gives `false`.
#[cfg(any(test, windows))]
fn is_high_label(label: &str) -> bool {
    label
        .strip_prefix("S-1-16-")
        .filter(|level| !level.is_empty() && level.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|level| level.parse::<u32>().ok())
        .is_some_and(|level| level >= 12288)
}

/// Replace `path`'s access list with one that only user `me` (the current user's SID, from
/// [`current_user_sid`]) and SYSTEM are on, then make that user its owner, then read the file's
/// descriptor back and check it with [`foreign_access`]. The whole list is replaced, not just what
/// was inherited: on the windows-latest runner a new file in the temp folder carries an
/// Administrators entry of its own. The owner is set because a file an elevated administrator creates
/// is owned by the Administrators group, not by the user. The list comes first: its owner may always
/// replace it, while setting the owner needs the Full control it grants (a folder may give Modify).
#[cfg(windows)]
pub fn restrict_to_owner(path: &std::path::Path, me: &str) -> std::io::Result<()> {
    let own = owner_descriptor(me, false)?;
    security::set_access_list(path, &own)?;
    security::set_owner(path, &own)?;
    still_foreign(&sddl_of(path)?, me)
}

/// Make the existing file or folder `path` private to the current user, as [`restrict_to_owner`] does, for one that has
/// to work on every volume: on one that keeps no access lists (FAT32, exFAT) it stays as it is, and the call succeeds.
/// One that is private already is not changed. A folder gets the list that [`create_private_dir`] gives a new one, which
/// files created in it inherit; Windows also takes the entries that files in it inherited from the old list away. A
/// file with an entry of its own keeps that entry until it is restricted itself. A link is an error of kind
/// [`std::io::ErrorKind::InvalidInput`]. The user must be able to read the file or list the folder: where an entry
/// refuses that, the call fails and nothing is changed. The same happens while another program has the file open and
/// shares it with no one, except that Windows may let an elevated process in; the file is then made private, and the
/// other program keeps the access it has. The call looks at the name once more at its end and fails when it leads to
/// another file by then, also for a file that is private already and on a volume without access lists. That other file is
/// not changed.
#[cfg(windows)]
pub fn restrict_to_owner_where_kept(path: &std::path::Path) -> std::io::Result<()> {
    let me = current_user_sid()?;
    restrict_where_kept(path, &me, &me, keeps_lists)
}

/// [`restrict_to_owner_where_kept`] that gives `path` to the user with SID `owner` and checks that it is private to the
/// one with SID `me`, with `keeps_lists` to say whether the volume keeps access lists. The two differ only in tests, for
/// a check that fails.
#[cfg(windows)]
fn restrict_where_kept(
    path: &std::path::Path,
    owner: &str,
    me: &str,
    keeps_lists: impl FnOnce(&std::fs::File) -> std::io::Result<bool>,
) -> std::io::Result<()> {
    use std::os::windows::fs::OpenOptionsExt as _;
    /// `FILE_READ_DATA`, without which the share mode has no effect.
    const READ_DATA: u32 = 0x1;
    /// `FILE_SHARE_READ` and `FILE_SHARE_WRITE`: no `FILE_SHARE_DELETE`, so the name stays with this file or folder
    /// until the call is done.
    const SHARE_READ_WRITE: u32 = 0x1 | 0x2;
    restrict_opened(&folder_options(READ_DATA).share_mode(SHARE_READ_WRITE).open(path)?, path, owner, me, keeps_lists)
}

/// [`restrict_where_kept`] for the file or folder `entry` that was opened at `path`. When `path` leads to another one by
/// now, the call fails and that one is not changed. The share mode of `entry` alone does not rule this out: a link above
/// the file can be set to another folder, and an elevated process can open a file that another program may rename.
#[cfg(windows)]
fn restrict_opened(
    entry: &std::fs::File,
    path: &std::path::Path,
    owner: &str,
    me: &str,
    keeps_lists: impl FnOnce(&std::fs::File) -> std::io::Result<bool>,
) -> std::io::Result<()> {
    let metadata = entry.metadata()?;
    if metadata.file_type().is_symlink() {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "the name holds a link"));
    }
    let is_dir = metadata.is_dir();
    let private = || {
        let sddl = sddl_of_file(entry)?;
        match if is_dir { foreign_folder_access(&sddl, me) } else { foreign_access(&sddl, me) } {
            None => Ok(()),
            Some(problem) => Err(std::io::Error::other(format!("access could not be restricted to the owner: {problem}"))),
        }
    };
    if private().is_err() {
        let own = owner_descriptor(owner, is_dir)?;
        let restricted = security::set_access_list_and_owner_of(entry, path, &own).and_then(|()| private());
        private_or_unkept(restricted, || keeps_lists(entry))?;
    }
    // Also for one that was private already or can't be: the answer is about what `path` leads to.
    security::check_name_of(entry, path)
}

/// Create the folder `dir`, which must not exist yet and whose parent must, with user `me` (as for
/// [`restrict_to_owner`]) as its owner and an access list of that user and SYSTEM only, which every
/// file created in it inherits, given to Windows in the call that creates the folder. The folder
/// never has its parent's access list, and a file created in it is private from the moment it
/// exists. Then check its descriptor, inherit-only entries included. An existing `dir` is an error of kind
/// [`std::io::ErrorKind::AlreadyExists`] and a missing parent one of kind
/// [`std::io::ErrorKind::NotFound`]; the folder is removed again when the check fails.
#[cfg(windows)]
pub fn create_private_dir(dir: &std::path::Path, me: &str) -> std::io::Result<()> {
    create_dir_checked(dir, me, &owner_descriptor(me, true)?, |_, checked| checked)
}

/// Create a folder with `descriptor`, check that it is private to the user with SID `me`, and remove it again when
/// `accept` turns the outcome of the check into an error.
#[cfg(windows)]
fn create_dir_checked(
    dir: &std::path::Path,
    me: &str,
    descriptor: &SecurityDescriptor,
    accept: impl FnOnce(&std::fs::File, std::io::Result<()>) -> std::io::Result<()>,
) -> std::io::Result<()> {
    security::create_dir(dir, descriptor)?;
    let checked = open_folder(dir).and_then(|folder| {
        if !folder.metadata()?.is_dir() {
            return Err(std::io::Error::new(std::io::ErrorKind::NotADirectory, "the new folder's name no longer holds a folder"));
        }
        let checked = sddl_of_file(&folder).and_then(|sddl| match foreign_folder_access(&sddl, me) {
            None => Ok(()),
            Some(problem) => Err(std::io::Error::other(format!("the folder could not be restricted to its owner: {problem}"))),
        });
        accept(&folder, checked)
    });
    if checked.is_err() {
        let _ = std::fs::remove_dir(dir);
    }
    checked
}

/// [`create_private_dir`] with the current user as owner, for a folder that has to work on every volume: on one that
/// keeps no access lists (FAT32, exFAT) the folder is an ordinary one. Any other folder that did not get its list is
/// removed again, and the call fails. A folder for a credential is created with [`create_private_dir`].
#[cfg(windows)]
pub fn create_private_dir_where_kept(dir: &std::path::Path) -> std::io::Result<()> {
    let me = current_user_sid()?;
    create_dir_where_kept(dir, &me, &owner_descriptor(&me, true)?, keeps_lists)
}

/// Create a folder with `descriptor`, and remove it again when it is not private to the user with SID `me`, unless
/// `keeps_lists` says that its volume keeps no access lists.
#[cfg(windows)]
fn create_dir_where_kept(
    dir: &std::path::Path,
    me: &str,
    descriptor: &SecurityDescriptor,
    keeps_lists: impl FnOnce(&std::fs::File) -> std::io::Result<bool>,
) -> std::io::Result<()> {
    create_dir_checked(dir, me, descriptor, |folder, checked| private_or_unkept(checked, || keeps_lists(folder)))
}

/// [`create_private_dir_where_kept`] for `dir` and each folder above it that does not exist yet, as
/// [`std::fs::create_dir_all`] creates them. A folder that exists keeps the access list it has.
#[cfg(windows)]
pub fn create_private_dir_all_where_kept(dir: &std::path::Path) -> std::io::Result<()> {
    create_dir_all_with(dir, create_private_dir_where_kept)
}

/// [`std::fs::create_dir_all`] with `create` for each folder that does not exist yet.
#[cfg(any(test, windows, unix))]
fn create_dir_all_with(dir: &std::path::Path, mut create: impl FnMut(&std::path::Path) -> std::io::Result<()>) -> std::io::Result<()> {
    // A relative path ends in an empty one, the current folder.
    let missing: Vec<_> = dir.ancestors().take_while(|dir| !dir.as_os_str().is_empty() && !dir.is_dir()).collect();
    for dir in missing.into_iter().rev() {
        match create(dir) {
            // Another program was faster.
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && dir.is_dir() => {}
            created => created?,
        }
    }
    Ok(())
}

/// Whether the volume that holds the open file or folder `file` keeps access lists.
#[cfg(windows)]
fn keeps_lists(file: &std::fs::File) -> std::io::Result<bool> {
    use std::os::windows::io::AsHandle as _;
    security::volume_keeps_access_lists(file.as_handle())
}

/// Opens a folder for descriptor and volume checks without following a link at its name.
#[cfg(windows)]
fn open_folder(dir: &std::path::Path) -> std::io::Result<std::fs::File> {
    folder_options(0).open(dir)
}

/// The options that open a folder or a file to read its descriptor and attributes, with the access rights `more`
/// besides, and that open a link itself.
#[cfg(windows)]
fn folder_options(more: u32) -> std::fs::OpenOptions {
    use std::os::windows::fs::OpenOptionsExt as _;
    /// `FILE_READ_ATTRIBUTES`.
    const READ_ATTRIBUTES: u32 = 0x80;
    const READ_CONTROL: u32 = 0x0002_0000;
    /// `FILE_FLAG_BACKUP_SEMANTICS`, without which a folder can't be opened.
    const BACKUP_SEMANTICS: u32 = 0x0200_0000;
    const OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    let mut options = std::fs::OpenOptions::new();
    options.access_mode(READ_ATTRIBUTES | READ_CONTROL | more).custom_flags(BACKUP_SEMANTICS | OPEN_REPARSE_POINT);
    options
}

/// `checked`, the outcome of the check that a new file or folder is private, or `Ok` when the check failed on a volume
/// that says it keeps no access lists (`keeps_lists`, asked only then). When the volume gives no answer, the failed
/// check stands.
#[cfg(any(test, windows))]
fn private_or_unkept(checked: std::io::Result<()>, keeps_lists: impl FnOnce() -> std::io::Result<bool>) -> std::io::Result<()> {
    checked.or_else(|e| if matches!(keeps_lists(), Ok(false)) { Ok(()) } else { Err(e) })
}

/// Create the file `path`, which must not exist yet, with user `me` (as for [`restrict_to_owner`])
/// as its owner and an access list of that user and SYSTEM only, given to Windows in the call that
/// creates the file, so the file never has its folder's access list, and write `contents` through
/// that handle, opened unshared. The descriptor the file got is checked as [`restrict_to_owner`]
/// does before anything is written, so nothing is written on a volume that keeps no access lists.
/// The file is created beside `path` as `.craft-private.<process id>.<count>.tmp`
/// and takes the name `path` only once `contents` are written, so `path` never holds a partly
/// written file; then the descriptor is checked again. An existing `path` is an error of kind
/// [`std::io::ErrorKind::AlreadyExists`] and is left as it is, and a missing folder one of kind
/// [`std::io::ErrorKind::NotFound`]. A file that was created but could not be written or checked is
/// removed again. All of this goes through the handle that created the file, so no other file is
/// checked or removed in its place. Until that handle is closed, right after the last check, other
/// programs are refused when they open the file.
#[cfg(windows)]
pub fn create_private_file(path: &std::path::Path, me: &str, contents: &[u8]) -> std::io::Result<()> {
    use std::io::Write as _;
    create_private_file_with(path, me, &STAGED_FILE_COUNT, |file| file.write_all(contents).and_then(|()| file.sync_all()))
}

/// [`create_private_file_for_current_user`] without waiting until the disk has the contents: a
/// power loss just after the call can leave the file without them. For a file written on the thread
/// that draws the window, or one that only has to last as long as this process.
#[cfg(windows)]
pub fn create_private_file_unsynced(path: &std::path::Path, contents: &[u8]) -> std::io::Result<()> {
    use std::io::Write as _;
    create_private_file_with(path, &current_user_sid()?, &STAGED_FILE_COUNT, |file| file.write_all(contents))
}

/// [`create_private_file`] with the current user as owner.
#[cfg(windows)]
pub fn create_private_file_for_current_user(path: &std::path::Path, contents: &[u8]) -> std::io::Result<()> {
    create_private_file(path, &current_user_sid()?, contents)
}

/// Create the empty file `path`, which must not exist yet, with the current user as its owner and
/// an access list of that user and SYSTEM only, given to Windows in the call that creates the file,
/// and open it for writing. For a caller that writes under a temporary name and renames the file
/// itself, or for a lock file. The user's other programs can open the file meanwhile, as they can
/// one that [`std::fs::File::create_new`] opens. The access list is checked through the returned
/// handle before the call returns, and the file is removed again when the check fails, as it does
/// on a volume that keeps no access lists. A program that opened the file meanwhile without sharing
/// deletion, or holds its lock ([`std::fs::File::lock`]), keeps it from being removed; the file then
/// stays and the error says so. An existing `path`, a link included, is an error of kind
/// [`std::io::ErrorKind::AlreadyExists`] and is left as it is.
#[cfg(windows)]
pub fn open_new_private_file(path: &std::path::Path) -> std::io::Result<std::fs::File> {
    let me = current_user_sid()?;
    open_new_private_file_with(path, &me, &owner_descriptor(&me, false)?)
}

/// [`open_new_private_file`] for a file that has to work on every volume: on one that keeps no access lists (FAT32,
/// exFAT) the file is an ordinary one. Any other file that did not get its list is removed again, and the call fails.
/// The file starts with the requested hidden (`0x2`) or system (`0x4`) attributes, or both. Zero requests neither.
/// Any other bit returns [`std::io::ErrorKind::InvalidInput`].
/// A file for a credential is created with [`open_new_private_file`].
#[cfg(windows)]
pub fn open_new_private_file_where_kept(path: &std::path::Path, attributes: u32) -> std::io::Result<std::fs::File> {
    let me = current_user_sid()?;
    open_file_where_kept(path, &me, &owner_descriptor(&me, false)?, attributes, keeps_lists)
}

/// Create a file with `descriptor` and `attributes`, and delete it again when it is not private to the user with SID
/// `me`, unless `keeps_lists` says that its volume keeps no access lists.
#[cfg(windows)]
fn open_file_where_kept(
    path: &std::path::Path,
    me: &str,
    descriptor: &SecurityDescriptor,
    attributes: u32,
    keeps_lists: impl FnOnce(&std::fs::File) -> std::io::Result<bool>,
) -> std::io::Result<std::fs::File> {
    open_new_file_checked(path, descriptor, attributes, |file| private_where_kept(file, me, keeps_lists))
}

/// An error unless the open `file` is private to the user with SID `me`, or `keeps_lists` says that its volume keeps no
/// access lists.
#[cfg(windows)]
fn private_where_kept(file: &std::fs::File, me: &str, keeps_lists: impl FnOnce(&std::fs::File) -> std::io::Result<bool>) -> std::io::Result<()> {
    let checked = sddl_of_file(file).and_then(|sddl| still_foreign(&sddl, me));
    private_or_unkept(checked, || keeps_lists(file))
}

/// An error unless the open `file` is as [`open_new_private_file_where_kept`] creates one: for the current user and
/// SYSTEM only, or on a volume that keeps no access lists. For a file that was closed and opened again by its name,
/// which another program can have given to a file of its own. The handle needs `READ_CONTROL`, which a file opened for
/// reading has.
#[cfg(windows)]
pub fn check_private_where_kept(file: &std::fs::File) -> std::io::Result<()> {
    private_where_kept(file, &current_user_sid()?, keeps_lists)
}

/// Create a file with `descriptor`, then check that it is private to the user with SID `me`.
#[cfg(windows)]
fn open_new_private_file_with(path: &std::path::Path, me: &str, descriptor: &SecurityDescriptor) -> std::io::Result<std::fs::File> {
    open_new_file_checked(path, descriptor, 0, |file| sddl_of_file(file).and_then(|sddl| still_foreign(&sddl, me)))
}

/// Create a file with `descriptor` and `attributes`, and delete it again when `check` fails. It is deleted through its
/// handle, because another process can rename it and put a file of its own at `path` meanwhile. It is deleted only under
/// its lock: another process can have opened a lock file and taken its lock before `check` ran, and it relies on the file
/// from then on. One that asks for the lock later finds the file deleted. When the file can't be deleted, the error of
/// `check` says that too.
#[cfg(windows)]
fn open_new_file_checked(
    path: &std::path::Path,
    descriptor: &SecurityDescriptor,
    attributes: u32,
    check: impl FnOnce(&std::fs::File) -> std::io::Result<()>,
) -> std::io::Result<std::fs::File> {
    let file = security::create_shared_file_with_attributes(path, descriptor, attributes)?;
    if let Err(err) = check(&file) {
        /// `ERROR_INVALID_FUNCTION` and `ERROR_NOT_SUPPORTED`, from a volume without file locks, where nobody holds one.
        const NO_LOCKS: [i32; 2] = [1, 50];
        // The lock ends when `file` is closed.
        let deleted = match file.try_lock() {
            Err(std::fs::TryLockError::WouldBlock) => Err(std::io::Error::new(std::io::ErrorKind::WouldBlock, "another program holds its lock")),
            Err(std::fs::TryLockError::Error(e)) if !e.raw_os_error().is_some_and(|code| NO_LOCKS.contains(&code)) => Err(e),
            Ok(()) | Err(std::fs::TryLockError::Error(_)) => security::delete_shared_file(&file),
        };
        return Err(match deleted {
            Ok(()) => err,
            Err(kept) => std::io::Error::new(err.kind(), format!("{err}; the new file could not be removed: {kept}")),
        });
    }
    Ok(file)
}

/// Numbers the staged files of this process.
#[cfg(windows)]
static STAGED_FILE_COUNT: AtomicU64 = AtomicU64::new(0);
/// How many staged names are tried when files left by an ended process have them.
#[cfg(windows)]
const STAGED_FILE_TRIES: u64 = 16;

/// [`create_private_file`], with `write` writing the contents to the new file and `count` numbering
/// the staged file.
#[cfg(windows)]
fn create_private_file_with(
    path: &std::path::Path,
    me: &str,
    count: &AtomicU64,
    write: impl FnOnce(&mut std::fs::File) -> std::io::Result<()>,
) -> std::io::Result<()> {
    create_private_file_checked(path, me, count, write, |file| sddl_of_file(file).and_then(|sddl| still_foreign(&sddl, me)))
}

/// [`create_private_file_with`], where `check` says whether the open file is private: before it is written, and again
/// once it has the name `path`.
#[cfg(windows)]
fn create_private_file_checked(
    path: &std::path::Path,
    me: &str,
    count: &AtomicU64,
    write: impl FnOnce(&mut std::fs::File) -> std::io::Result<()>,
    mut check: impl FnMut(&std::fs::File) -> std::io::Result<()>,
) -> std::io::Result<()> {
    if std::fs::symlink_metadata(path).is_ok() {
        return Err(std::io::Error::new(std::io::ErrorKind::AlreadyExists, "the file already exists"));
    }
    let own = owner_descriptor(me, false)?;
    for _ in 0..STAGED_FILE_TRIES {
        let staged = path.with_file_name(format!(".craft-private.{}.{}.tmp", std::process::id(), count.fetch_add(1, Ordering::Relaxed)));
        let mut file = match security::create_file(&staged, &own) {
            Ok(file) => file,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        };
        let made = check(&file).and_then(|()| write(&mut file)).and_then(|()| security::rename_open_file(&file, path)).and_then(|()| check(&file));
        if made.is_err() {
            // Whichever of the two names the file has by now.
            let _ = security::delete_open_file(&file);
        }
        return made;
    }
    Err(std::io::Error::other("an earlier temporary file is in the way"))
}

/// `Err` naming the problem when the descriptor read back after restricting still isn't `me`'s
/// alone, so a file that only looks restricted is never used as one.
#[cfg(any(test, windows))]
fn still_foreign(sddl: &str, me: &str) -> std::io::Result<()> {
    match foreign_access(sddl, me) {
        None => Ok(()),
        Some(problem) => Err(std::io::Error::other(format!("the file could not be restricted to its owner: {problem}"))),
    }
}

/// The text [`read_with_sddl`] gives for `descriptor`.
#[cfg(windows)]
fn described(descriptor: &SecurityDescriptor) -> std::io::Result<String> {
    descriptor::describe(&descriptor.to_bytes()).ok_or_else(|| std::io::Error::other("the file's owner and access list can't be read"))
}

/// Open `path` shared for reading only, so that while it is open it can't be replaced, renamed or
/// written, and read through that one handle both its security descriptor (owner and access list)
/// and its first `max + 1` bytes. The descriptor checked is the one of the handle the bytes come
/// from, so there is no moment at which the path could name a different file (a time-of-check to
/// time-of-use race). `max` is taken as at most 1 MiB.
///
/// The descriptor is written in SDDL's shape but with every account as a full SID, read from the
/// binary descriptor: `O:<owner>D:(<type>;<flags>;<rights>;;;<sid>)…`,
/// where the type is `D` for a deny entry and `A` for any other, and the flags are `IO` for an
/// inherit-only entry. Windows' own SDDL writes some accounts by alias, and the built-in
/// Administrator's alias `LA` stands for a SID that depends on the machine.
#[cfg(windows)]
pub fn read_with_sddl(path: &std::path::Path, max: u64) -> std::io::Result<(String, Vec<u8>)> {
    use std::io::Read as _;
    use std::os::windows::fs::OpenOptionsExt as _;
    /// `FILE_SHARE_READ`: no `FILE_SHARE_WRITE` and no `FILE_SHARE_DELETE`.
    const SHARE_READ: u32 = 0x1;
    let file = std::fs::OpenOptions::new().read(true).share_mode(SHARE_READ).open(path)?;
    let sddl = sddl_of_file(&file)?;
    let mut bytes = Vec::new();
    // Bounded so the bytes held stay few; a token file is far below this.
    file.take(max.min(1 << 20) + 1).read_to_end(&mut bytes)?;
    Ok((sddl, bytes))
}

/// The security descriptor of `path` as [`read_with_sddl`] writes it, read by name without opening
/// the file's contents, so it works on a file that is open for writing (an app restricts its
/// token file before writing the token through the handle it created). A folder can be read too.
#[cfg(windows)]
pub fn sddl_of(path: &std::path::Path) -> std::io::Result<String> {
    described(&SecurityDescriptor::of_path(path)?)
}

/// The security descriptor of the open `file` as [`read_with_sddl`] writes it, for a file whose
/// contents are read through the same handle and may be larger than [`read_with_sddl`] reads.
/// The handle needs `READ_CONTROL`, which a file opened for reading has.
#[cfg(windows)]
pub fn sddl_of_file(file: &std::fs::File) -> std::io::Result<String> {
    use std::os::windows::io::AsHandle as _;
    described(&SecurityDescriptor::of_file(file.as_handle())?)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ME: &str = "S-1-5-21-1-2-3-1001";

    /// The SID of the user running the tests, as a caller reads it once and passes on.
    #[cfg(windows)]
    fn user() -> String {
        current_user_sid().unwrap()
    }

    /// A temporary folder, private on Windows and removed when dropped.
    struct TempDir(std::path::PathBuf);

    impl TempDir {
        fn new(name: &str) -> std::io::Result<Self> {
            let dir = std::env::temp_dir().join(format!("{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            #[cfg(windows)]
            create_private_dir(&dir, &user())?;
            #[cfg(not(windows))]
            std::fs::create_dir(&dir)?;
            Ok(Self(dir))
        }

        fn path(&self) -> &std::path::Path {
            &self.0
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// A [`TempDir`] whose files and folders let the Users group read them.
    #[cfg(windows)]
    fn shared_dir(name: &str) -> TempDir {
        let dir = TempDir::new(name).unwrap();
        let ok = system_tool(ICACLS).arg(dir.path()).args(["/grant", "*S-1-5-32-545:(OI)(CI)R"]).output().unwrap();
        assert!(ok.status.success(), "{}", String::from_utf8_lossy(&ok.stderr));
        dir
    }

    /// The volume is asked only when the check failed, and only its answer that it keeps no lists lets the file stay.
    #[test]
    fn a_failed_check_is_accepted_only_where_the_volume_keeps_no_lists() {
        let failed = || Err(std::io::Error::other("not private"));
        assert!(private_or_unkept(Ok(()), || panic!("asked about a private file")).is_ok());
        assert!(private_or_unkept(failed(), || Ok(false)).is_ok());
        for answer in [Ok(true), Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied))] {
            assert_eq!(private_or_unkept(failed(), || answer).unwrap_err().to_string(), "not private");
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_file_for_every_volume_is_private_and_has_its_attributes_from_the_start() {
        use std::io::Write as _;
        use std::os::windows::fs::MetadataExt as _;

        const HIDDEN: u32 = 0x2;
        let dir = shared_dir("craft-owner-only-kept-file");
        for attributes in [0, HIDDEN] {
            let path = dir.path().join(format!("stage-{attributes}"));
            let mut file = open_new_private_file_where_kept(&path, attributes).unwrap();
            assert!(keeps_lists(&file).unwrap(), "the temporary folder is on a volume with access lists");
            let sddl = sddl_of_file(&file).unwrap();
            assert_eq!(foreign_access(&sddl, &user()), None, "{sddl}");
            assert_eq!(file.metadata().unwrap().file_attributes() & HIDDEN, attributes);
            file.write_all(b"settings").unwrap();
            drop(file);
            assert_eq!(open_new_private_file_where_kept(&path, 0).unwrap_err().kind(), std::io::ErrorKind::AlreadyExists);
            assert_eq!(std::fs::read(&path).unwrap(), b"settings");
        }
    }

    #[cfg(windows)]
    #[test]
    fn file_attributes_reject_other_bits_before_creating_a_file() {
        let dir = TempDir::new("craft-owner-only-invalid-attributes").unwrap();
        let path = dir.path().join("settings.tmp");
        for attributes in [0x1, 0x10, 0x80, 0x2 | 0x4000_0000] {
            let err = open_new_private_file_where_kept(&path, attributes).unwrap_err();
            assert_eq!(err.kind(), std::io::ErrorKind::InvalidInput);
            assert_eq!(std::fs::symlink_metadata(&path).unwrap_err().kind(), std::io::ErrorKind::NotFound);
        }
    }

    /// `ME` is not the user, so the check fails, as it does on FAT32 and exFAT.
    #[cfg(windows)]
    #[test]
    fn a_file_or_folder_that_is_not_private_stays_only_where_the_volume_keeps_no_lists() {
        use std::io::Write as _;

        let dir = TempDir::new("craft-owner-only-unkept").unwrap();
        let (path, folder) = (dir.path().join("settings.tmp"), dir.path().join("recovery"));
        let (file_list, folder_list) = (owner_descriptor(&user(), false).unwrap(), owner_descriptor(&user(), true).unwrap());
        for refused in [|| Ok(true), || Err(std::io::Error::other("no answer"))] {
            let err = open_file_where_kept(&path, ME, &file_list, 0, |_| refused()).unwrap_err();
            assert!(err.to_string().contains("owned by another account"), "{err}");
            let err = create_dir_where_kept(&folder, ME, &folder_list, |_| refused()).unwrap_err();
            assert!(err.to_string().contains("owned by another account"), "{err}");
            assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0, "nothing is left behind");
        }
        let mut file = open_file_where_kept(&path, ME, &file_list, 0, |_| Ok(false)).unwrap();
        file.write_all(b"settings").unwrap();
        drop(file);
        assert_eq!(std::fs::read(&path).unwrap(), b"settings");
        create_dir_where_kept(&folder, ME, &folder_list, |_| Ok(false)).unwrap();
        assert!(folder.is_dir());
    }

    #[cfg(windows)]
    #[test]
    fn an_existing_file_or_folder_that_users_can_read_is_made_private() {
        use std::os::windows::fs::OpenOptionsExt as _;
        /// `ERROR_SHARING_VIOLATION`.
        const SHARING_VIOLATION: i32 = 32;
        /// `FILE_SHARE_READ | FILE_SHARE_WRITE`, without `FILE_SHARE_DELETE`.
        const SHARE_READ_AND_WRITE: u32 = 0x3;
        /// `FILE_FLAG_BACKUP_SEMANTICS`, which an open for a file or a folder has.
        const BACKUP_SEMANTICS: u32 = 0x0200_0000;

        let dir = shared_dir("craft-owner-only-restrict-kept");
        let me = user();
        let (folder, link) = (dir.path().join("recovery"), dir.path().join("link"));
        let file = folder.join("a.pcraft");
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(&file, b"work").unwrap();
        assert!(sddl_of(&folder).unwrap().contains(";S-1-5-32-545)") && sddl_of(&file).unwrap().contains(";S-1-5-32-545)"));

        // The files go to the user and `ME` is not the user, so the check fails, as it does on FAT32 and exFAT. They can't go
        // to `ME`: a process with `SeRestorePrivilege` on, as an administrator's can have, may give a file to any account.
        for name in ["kept", "silent"] {
            let other = dir.path().join(name);
            std::fs::write(&other, b"work").unwrap();
            let probe = |_: &std::fs::File| if name == "kept" { Ok(true) } else { Err(std::io::Error::other("no answer")) };
            let restricted = restrict_where_kept(&other, &me, ME, probe);
            let sddl = sddl_of(&other).unwrap();
            assert!(restricted.as_ref().is_err_and(|e| e.to_string().contains("owned by another account")), "{name}: {restricted:?}, {sddl}");
        }
        let unkept = dir.path().join("unkept");
        std::fs::write(&unkept, b"work").unwrap();
        let probed = std::cell::Cell::new(false);
        restrict_where_kept(&unkept, &me, ME, |_| {
            // The name stays with the file until the call is done.
            let moved = std::fs::rename(&unkept, dir.path().join("moved"));
            assert_eq!(moved.unwrap_err().raw_os_error(), Some(SHARING_VIOLATION));
            probed.set(true);
            Ok(false)
        })
        .unwrap();
        assert!(probed.get(), "the check of {} did not fail", sddl_of(&unkept).unwrap());
        assert_eq!(std::fs::symlink_metadata(&unkept).unwrap().len(), 4);

        restrict_to_owner_where_kept(&folder).unwrap();
        let (sddl, file_sddl) = (sddl_of(&folder).unwrap(), sddl_of(&file).unwrap());
        assert!(!file_sddl.contains(";S-1-5-32-545)"), "{file_sddl}");
        assert_eq!(foreign_folder_access(&sddl, &me), None, "{sddl}");
        let granted = std::process::Command::new("icacls").arg(&file).args(["/grant", "*S-1-5-32-545:R"]).output().unwrap();
        assert!(granted.status.success(), "{}", String::from_utf8_lossy(&granted.stderr));
        let before = sddl_of(&file).unwrap();
        assert!(before.contains(";S-1-5-32-545)"), "{before}");
        // Another program has the file to itself. A process with the user's ordinary rights is refused and changes nothing.
        // Windows may let an elevated one in (the windows-latest runner). An open of the test's own finds out which it
        // is, and the call must do the same: be refused, or make the file really private.
        let mut exclusive = std::fs::OpenOptions::new().read(true).share_mode(0).open(&file).unwrap();
        let probe = std::fs::OpenOptions::new().read(true).share_mode(SHARE_READ_AND_WRITE).custom_flags(BACKUP_SEMANTICS).open(&file);
        let refused = probe.err().map(|e| e.raw_os_error());
        assert!(refused == Some(Some(SHARING_VIOLATION)) || refused.is_none() && elevated(), "{refused:?}");
        let restricted = restrict_to_owner_where_kept(&file);
        assert_eq!(restricted.err().map(|e| e.raw_os_error()), refused);
        let after = sddl_of(&file).unwrap();
        if refused.is_some() {
            assert_eq!(after, before);
        } else {
            assert_eq!(foreign_access(&after, &me), None, "{after}");
        }
        // The other program goes on reading either way: Windows checks an access list only when a file is opened.
        let mut read = String::new();
        std::io::Read::read_to_string(&mut exclusive, &mut read).unwrap();
        assert_eq!(read, "work");
        drop(exclusive);
        restrict_to_owner_where_kept(&file).unwrap();
        let sddl = sddl_of(&file).unwrap();
        assert_eq!(foreign_access(&sddl, &me), None, "{sddl}");
        restrict_where_kept(&file, &me, &me, |_| panic!("a private file does not need a volume probe")).unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), b"work");
        let later = folder.join("later.pcraft");
        std::fs::write(&later, b"more").unwrap();
        assert!(!sddl_of(&later).unwrap().contains(";S-1-5-32-545)"), "a new file inherits the folder's new list");

        assert_eq!(restrict_to_owner_where_kept(&dir.path().join("missing")).unwrap_err().kind(), std::io::ErrorKind::NotFound);
        // A junction needs no privilege, unlike a symbolic link.
        let made = std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(&link).arg(&folder).output().unwrap();
        assert!(made.status.success(), "{}", String::from_utf8_lossy(&made.stderr));
        assert_eq!(restrict_to_owner_where_kept(&link).unwrap_err().kind(), std::io::ErrorKind::InvalidInput);
    }

    #[cfg(windows)]
    #[test]
    fn each_missing_folder_is_private_and_an_existing_one_keeps_its_list() {
        let dir = shared_dir("craft-owner-only-kept-folders");
        let (app, recovery) = (dir.path().join("app"), dir.path().join("app").join("recovery"));
        let before = sddl_of(dir.path()).unwrap();
        create_private_dir_all_where_kept(&recovery).unwrap();
        create_private_dir_all_where_kept(&recovery).unwrap();
        assert!(keeps_lists(&open_folder(&recovery).unwrap()).unwrap());
        for made in [&app, &recovery] {
            let sddl = sddl_of(made).unwrap();
            assert_eq!(foreign_folder_access(&sddl, &user()), None, "{}: {sddl}", made.display());
        }
        assert_eq!(sddl_of(dir.path()).unwrap(), before);
        assert_eq!(create_private_dir_where_kept(&app).unwrap_err().kind(), std::io::ErrorKind::AlreadyExists);
        let file = dir.path().join("file");
        std::fs::write(&file, b"").unwrap();
        assert!(create_private_dir_all_where_kept(&file).is_err(), "a file has the name");
        assert!(create_private_dir_all_where_kept(&file.join("recovery")).is_err(), "a file is in the way");
    }

    #[test]
    fn a_folder_created_during_creation_is_accepted_but_a_file_is_refused() {
        let dir = TempDir::new("craft-owner-only-folder-race").unwrap();
        let other_folder = dir.path().join("folder");
        let child = other_folder.join("child");
        create_dir_all_with(&child, |path| {
            if path == other_folder {
                std::fs::create_dir(path)?;
            }
            std::fs::create_dir(path)
        })
        .unwrap();
        assert!(child.is_dir());

        let other_file = dir.path().join("file");
        let err = create_dir_all_with(&other_file, |path| {
            std::fs::write(path, b"another's")?;
            std::fs::create_dir(path)
        })
        .unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::AlreadyExists);
        assert_eq!(std::fs::read(&other_file).unwrap(), b"another's");
    }

    /// A virtual disk in `dir`, detached when dropped.
    #[cfg(windows)]
    struct TestVhd {
        dir: TempDir,
        disk: std::path::PathBuf,
    }

    #[cfg(windows)]
    impl TestVhd {
        fn run_script(&self, script: &str) -> std::io::Result<()> {
            let path = self.dir.path().join("diskpart.txt");
            std::fs::write(&path, script)?;
            let output = system_tool(DISKPART).arg("/s").arg(&path).output()?;
            if output.status.success() {
                Ok(())
            } else {
                Err(std::io::Error::other(format!(
                    "{}\n{}\n{}",
                    output.status,
                    String::from_utf8_lossy(&output.stdout).trim(),
                    String::from_utf8_lossy(&output.stderr).trim()
                )))
            }
        }
    }

    #[cfg(windows)]
    impl Drop for TestVhd {
        fn drop(&mut self) {
            if !self.disk.exists() {
                return;
            }
            if let Err(e) = self.run_script(&format!("select vdisk file=\"{}\"\r\ndetach vdisk\r\n", self.disk.display())) {
                eprintln!("could not detach the test VHD: {e}");
            }
        }
    }

    #[cfg(windows)]
    #[test]
    fn only_the_functions_for_every_volume_work_on_fat32() {
        use std::io::Write as _;

        if !runs_at_high_integrity() {
            eprintln!("skipping FAT32 test: diskpart requires high integrity");
            return;
        }

        let dir = TempDir::new("craft-owner-only-fat32").unwrap();
        let disk = dir.path().join("test.vhd");
        let mount = dir.path().join("mount");
        std::fs::create_dir(&mount).unwrap();
        let vhd = TestVhd { dir, disk };
        let script = format!(
            "create vdisk file=\"{}\" maximum=64 type=expandable\r\nattach vdisk\r\ncreate partition primary\r\nformat fs=fat32 quick\r\nassign mount=\"{}\"\r\n",
            vhd.disk.display(),
            mount.display()
        );
        vhd.run_script(&script).unwrap_or_else(|e| panic!("diskpart failed: {e}"));

        let work = mount.join("work");
        std::fs::create_dir(&work).unwrap();
        assert!(!keeps_lists(&open_folder(&work).unwrap()).unwrap());
        assert!(open_new_private_file(&work.join("private.tmp")).is_err());
        assert!(create_private_dir(&work.join("private"), &user()).is_err());
        assert!(create_private_file_for_current_user(&work.join("token"), b"secret").is_err());
        assert_eq!(std::fs::read_dir(&work).unwrap().count(), 0);

        let copies = work.join("copies");
        create_private_dir_where_kept(&copies).unwrap();
        let nested = copies.join("app").join("recovery");
        create_private_dir_all_where_kept(&nested).unwrap();
        let path = nested.join("copy");
        let mut file = open_new_private_file_where_kept(&path, 0).unwrap();
        file.write_all(b"copy").unwrap();
        drop(file);
        for existing in [&nested, &path] {
            restrict_to_owner_where_kept(existing).unwrap();
        }
        assert_eq!(std::fs::read(&path).unwrap(), b"copy");
    }

    /// The SID in `whoami /user /fo csv /nh` output, `"DOMAIN\user","S-1-5-21-…"`: the last quoted
    /// field, when it is one. Anything else (an error message, nothing) gives `None`.
    fn sid_from_whoami(text: &str) -> Option<String> {
        let last = text.trim().rsplit(',').next()?.trim().trim_matches('"');
        is_sid(last).then(|| last.to_string())
    }

    /// The output of a script that prints a descriptor, a newline, then a file's bytes as
    /// `[BitConverter]::ToString` prints them (`7B-22-…`, empty for none). Anything else gives `None`.
    fn sddl_and_bytes(text: &str) -> Option<(String, Vec<u8>)> {
        let (sddl, hex) = text.split_once('\n')?;
        let sddl = sddl.trim();
        if !sddl.contains("O:") {
            return None;
        }
        let hex = hex.trim();
        if hex.is_empty() {
            return Some((sddl.to_string(), Vec::new()));
        }
        // Two hex digits each; `from_str_radix` alone would also take a sign, as in `+7`.
        let byte = |pair: &str| (pair.len() == 2 && pair.bytes().all(|b| b.is_ascii_hexdigit())).then(|| u8::from_str_radix(pair, 16).ok()).flatten();
        let bytes = hex.split('-').map(byte).collect::<Option<Vec<u8>>>()?;
        Some((sddl.to_string(), bytes))
    }

    /// The app calls these on its UI thread, where a program that is slow to start would stop it.
    #[cfg(windows)]
    #[test]
    fn private_files_and_the_integrity_level_start_no_tool() {
        let dir = TempDir::new("craft-owner-only-start").unwrap();
        let before = TOOL_STARTS.get();
        let me = user();
        let data = b"connection data";
        for (name, owner) in [("explicit-owner.json", Some(me.as_str())), ("current-user.json", None)] {
            let path = dir.path().join(name);
            match owner {
                Some(sid) => create_private_file(&path, sid, data).unwrap(),
                None => create_private_file_for_current_user(&path, data).unwrap(),
            }
            assert_eq!(std::fs::read(&path).unwrap(), data);
            assert_eq!(foreign_access(&sddl_of(&path).unwrap(), &me), None);
            assert_eq!(read_with_sddl(&path, 64).unwrap().1, data);
            restrict_to_owner(&path, &me).unwrap();
        }
        create_private_dir(&dir.path().join("private"), &me).unwrap();
        runs_at_high_integrity();
        assert_eq!(TOOL_STARTS.get() - before, 0);
    }

    /// The user's SID and a file's owner and entries are the ones two programs Windows ships read, so
    /// neither side of this file's own writing and reading is checked only by the other.
    #[cfg(windows)]
    #[test]
    fn the_sid_and_descriptor_are_the_ones_windows_tools_read() {
        /// Prints the owner and entries as `read_with_sddl` writes them, then the file's bytes.
        const SCRIPT: &str = "$ErrorActionPreference = 'Stop'; $p = $env:CRAFT_ACL_PATH; \
            $raw = New-Object Security.AccessControl.RawSecurityDescriptor -ArgumentList @([IO.File]::GetAccessControl($p).GetSecurityDescriptorBinaryForm(), 0); \
            $sddl = 'O:' + $raw.Owner.Value + 'D:'; foreach ($a in $raw.DiscretionaryAcl) { \
            $t = 'A'; if ([string]$a.AceType -like 'AccessDenied*') { $t = 'D' }; \
            $sddl += '(' + $t + ';;' + $a.AccessMask + ';;;' + $a.SecurityIdentifier.Value + ')' }; \
            [Console]::Out.Write($sddl + [char]10 + [BitConverter]::ToString([IO.File]::ReadAllBytes($p)))";
        let whoami = system_tool(WHOAMI).args(["/user", "/fo", "csv", "/nh"]).output().unwrap();
        let me = user();
        assert_eq!(sid_from_whoami(&String::from_utf8_lossy(&whoami.stdout)).as_deref(), Some(me.as_str()));

        let dir = TempDir::new("craft-owner-only-tools").unwrap();
        let file = dir.path().join("ctl.json");
        create_private_file(&file, &me, b"{}\n").unwrap();
        // The tool sorts the entries by account.
        let sorted = |sddl: &str| {
            let mut entries: Vec<String> = section(sddl, "D:").unwrap().split_inclusive(')').map(str::to_owned).collect();
            entries.sort();
            (section(sddl, "O:").unwrap().to_owned(), entries)
        };
        for grant in [None, Some(["/grant", "*S-1-5-32-545:(R)", "/deny", "*S-1-5-32-546:(R)"])] {
            if let Some(grant) = grant {
                let changed = system_tool(ICACLS).arg(&file).args(grant).output().unwrap();
                assert!(changed.status.success(), "{}", String::from_utf8_lossy(&changed.stderr));
            }
            let out =
                system_tool(POWERSHELL).args(["-NoProfile", "-NonInteractive", "-Command", SCRIPT]).env("CRAFT_ACL_PATH", &file).output().unwrap();
            assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
            let (sddl, bytes) = sddl_and_bytes(&String::from_utf8_lossy(&out.stdout)).unwrap();
            let read = read_with_sddl(&file, 64).unwrap();
            assert_eq!((sorted(&read.0), &read.1), (sorted(&sddl), &bytes));
            assert_eq!(foreign_access(&read.0, &me).is_some(), grant.is_some(), "{}", read.0);
        }
    }

    /// A private file's folder has a name outside ASCII and hands its files an entry for Users: the
    /// file doesn't get it, nor one the folder is given later, even after an edit of the file's own
    /// list (an edit makes a file that inherits take its folder's entries). A file created there
    /// without a list of its own does, and is refused. In a folder that doesn't exist nothing is
    /// created.
    #[cfg(windows)]
    #[test]
    fn a_private_file_takes_no_entry_from_its_folder() {
        let temp = TempDir::new("craft-owner-only-inherited").unwrap();
        let dir = temp.path().join("Zażółć 設定 \u{1f3a8}");
        std::fs::create_dir(&dir).unwrap();
        let edit = |path: &std::path::Path, entry: [&str; 2]| {
            let ok = system_tool(ICACLS).arg(path).args(entry).output().unwrap();
            assert!(ok.status.success(), "{}", String::from_utf8_lossy(&ok.stderr));
        };
        edit(&dir, ["/grant", "*S-1-5-32-545:(OI)(CI)R"]);
        let me = user();
        // The two calls that create a file and a folder give the list themselves: no later step has run here.
        let created = security::create_file(&dir.join("created"), &owner_descriptor(&me, false).unwrap()).unwrap();
        security::create_dir(&dir.join("folder"), &owner_descriptor(&me, true).unwrap()).unwrap();
        drop(created);
        for name in ["created", "folder"] {
            let sddl = sddl_of(&dir.join(name)).unwrap();
            assert_eq!(foreign_folder_access(&sddl, &me), None, "{name}: {sddl}");
        }
        let (private, plain) = (dir.join("żeton.token"), dir.join("plain.token"));
        create_private_file(&private, &me, b"secret\n").unwrap();
        std::fs::write(&plain, b"secret\n").unwrap();
        // Owner Rights, which is the user, so the entry itself is not another account's.
        edit(&private, ["/grant", "*S-1-3-4:F"]);
        // Everyone: Windows hands the entry on to the files already in the folder that inherit.
        edit(&dir, ["/grant", "*S-1-1-0:(OI)(CI)R"]);
        let (sddl, bytes) = read_with_sddl(&private, 64).unwrap();
        assert_eq!((foreign_access(&sddl, &me), bytes.as_slice()), (None, &b"secret\n"[..]), "{sddl}");
        let (sddl, _) = read_with_sddl(&plain, 64).unwrap();
        assert!(sddl.contains(";S-1-5-32-545)") && sddl.contains(";S-1-1-0)"), "{sddl}");
        assert!(foreign_access(&sddl, &me).is_some(), "{sddl}");

        let missing = dir.join("missing");
        let error = create_private_file(&missing.join("ctl.token"), &me, b"secret\n").unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::NotFound, "{error}");
        assert!(!missing.exists());
    }

    /// The owner goes into the text the access list is made from: only a SID is taken, so no text
    /// can add an entry to the list.
    #[cfg(windows)]
    #[test]
    fn an_owner_that_is_not_a_sid_creates_nothing() {
        let dir = TempDir::new("craft-owner-only-sid").unwrap();
        let me = user();
        for owner in ["", "LA", "S-1-", &format!("{me})(A;;FA;;;WD")] {
            let file = create_private_file(&dir.path().join("ctl.token"), owner, b"secret\n").unwrap_err();
            let folder = create_private_dir(&dir.path().join("private"), owner).unwrap_err();
            assert_eq!((file.kind(), folder.kind()), (std::io::ErrorKind::InvalidInput, std::io::ErrorKind::InvalidInput), "{owner}");
            assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0, "{owner}");
        }
    }

    #[test]
    fn the_users_own_file_with_system_is_trusted_and_administrators_are_not() {
        assert_eq!(foreign_access(&format!("O:{ME}G:{ME}D:P(A;;FA;;;{ME})(A;;FA;;;SY)"), ME), None);
        assert_eq!(foreign_access(&format!("O:{ME}D:(A;;2032127;;;S-1-5-18)(A;;2032127;;;{ME})"), ME), None);
        // Another administrator could read it through the Administrators group, by alias or by SID.
        for admins in ["BA", "S-1-5-32-544"] {
            let sddl = format!("O:{ME}D:PAI(A;;FA;;;SY)(A;;FR;;;{admins})(A;;FA;;;{ME})");
            assert!(foreign_access(&sddl, ME).is_some_and(|p| p.contains(admins)), "{sddl}");
        }
        // Inherit-only entries and deny entries don't grant access to the file itself.
        assert_eq!(foreign_access(&format!("O:{ME}D:(A;OICIIO;GA;;;CO)(D;;FA;;;BU)(A;;FA;;;{ME})"), ME), None);
    }

    /// Each tool is started by its full path in System32, never looked up by name.
    #[cfg(windows)]
    #[test]
    fn the_tools_are_started_from_system32() {
        for tool in [WHOAMI, POWERSHELL, ICACLS] {
            let command = system_tool(tool);
            let path = std::path::Path::new(command.get_program());
            assert!(path.is_absolute() && path.is_file(), "{path:?}");
            assert!(path.to_string_lossy().to_ascii_lowercase().contains(r"\system32\"), "{path:?}");
        }
    }

    /// The tools start without a console window: the app has no console, so a tool that isn't
    /// told otherwise gets a window of its own, which flashes up. The started PowerShell reports
    /// its console's window and the processes attached to that console. Both are checked, because
    /// a tool started without the flag by a process that has a console shares it instead, and that
    /// console may itself have no window (a test run started by a service or an IDE).
    #[cfg(windows)]
    #[test]
    fn the_tools_start_without_a_console_window() {
        const PROBE: &str = r#"Add-Type -Namespace CraftProbe -Name Console -MemberDefinition '[DllImport("kernel32.dll")] public static extern System.IntPtr GetConsoleWindow(); [DllImport("kernel32.dll")] public static extern uint GetConsoleProcessList(uint[] ids, uint count);'
$ids = New-Object uint32[] 256
$n = [CraftProbe.Console]::GetConsoleProcessList($ids, 256)
"$([CraftProbe.Console]::GetConsoleWindow()) $($ids[0..($n-1)] -join ',')""#;
        let out = system_tool(POWERSHELL).args(["-NoProfile", "-NonInteractive", "-Command", PROBE]).output().unwrap();
        // The answer still comes back through the pipe.
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success(), "{text} {}", String::from_utf8_lossy(&out.stderr));
        let (window, attached) = text.trim().split_once(' ').unwrap();
        assert_eq!(window, "0", "the tool has a console window: {text}");
        let attached: Vec<u32> = attached.split(',').map(|id| id.parse().unwrap()).collect();
        assert!(!attached.is_empty() && !attached.contains(&std::process::id()), "the tool shares this process's console: {text}");
    }

    #[test]
    fn other_owners_readers_and_missing_lists_are_refused() {
        let other = "S-1-5-21-1-2-3-1002";
        assert!(foreign_access(&format!("O:{other}D:(A;;FA;;;{ME})"), ME).unwrap().contains("owned by another account"));
        // Users (BU) and Authenticated Users (AU), as a folder at a drive root passes on.
        assert!(foreign_access(&format!("O:{ME}D:AI(A;ID;FA;;;{ME})(A;ID;0x1301bf;;;AU)"), ME).unwrap().contains("AU"));
        assert!(foreign_access(&format!("O:{ME}D:(A;;FR;;;BU)(A;;FA;;;{ME})"), ME).unwrap().contains("BU"));
        assert!(foreign_access(&format!("O:{ME}D:(A;;FA;;;{other})"), ME).is_some());
        assert!(foreign_access(&format!("O:{ME}G:SY"), ME).unwrap().contains("no access list"));
        assert!(foreign_access(&format!("O:{ME}D:NO_ACCESS_CONTROL"), ME).is_some());
        assert!(foreign_access("D:(A;;FA;;;SY)", ME).unwrap().contains("owner"));
    }

    /// An inherit-only entry doesn't apply to a file, but does to what's created in a folder.
    #[test]
    fn an_inherit_only_entry_counts_for_a_folder_only() {
        let sddl = format!("O:{ME}D:(A;;FA;;;{ME})(A;IO;FR;;;BU)");
        assert_eq!(foreign_access(&sddl, ME), None, "{sddl}");
        assert!(foreign_folder_access(&sddl, ME).is_some_and(|p| p.contains("BU")), "{sddl}");
        assert_eq!(foreign_folder_access(&format!("O:{ME}D:(A;;FA;;;{ME})(A;IO;FA;;;SY)"), ME), None);
    }

    /// A conditional entry can hold a `:` in a string; the access list doesn't end there, so the
    /// entry after it is still checked.
    #[test]
    fn a_colon_inside_an_entry_does_not_end_the_access_list() {
        let sddl = format!(r#"O:{ME}D:(XA;;FA;;;{ME};(@User.dept == "a:b"))(A;;FR;;;BU)"#);
        assert!(foreign_access(&sddl, ME).is_some_and(|p| p.contains("BU")), "{sddl}");
    }

    /// A conditional entry for the user is the user's; one that grants access but whose account
    /// can't be read is refused rather than skipped.
    #[test]
    fn conditional_and_malformed_entries() {
        assert_eq!(foreign_access(&format!(r#"O:{ME}D:(XA;;FA;;;{ME};(@User.dept == "x"))"#), ME), None);
        assert!(foreign_access(&format!("O:{ME}D:(A;;FA;;;{ME})(A;;FR)"), ME).is_some_and(|p| p.contains("can't be read")));
        assert!(foreign_access(&format!("O:{ME}D:(A;;FA;;;)"), ME).is_some_and(|p| p.contains("can't be read")));
        // A conditional entry grants access like a plain one: another account on it is refused.
        let other = format!(r#"O:{ME}D:(A;;FA;;;{ME})(XA;;FR;;;BU;(@User.dept == "x"))"#);
        assert!(foreign_access(&other, ME).is_some_and(|p| p.contains("BU")), "{other}");
    }

    #[test]
    fn the_sid_is_read_from_whoamis_output_and_nothing_else() {
        assert_eq!(sid_from_whoami("\"desk\\ada\",\"S-1-5-21-1-2-3-1001\"\r\n").as_deref(), Some("S-1-5-21-1-2-3-1001"));
        for bad in [
            "",
            "ERROR: Access is denied.",
            "\"desk\\ada\",\"\"",
            "\"desk\\ada\",\"S-1-\"",
            "\"S-1-5-x\"",
            "\"desk\\ada\"",
            "\"desk\\ada\",\"1-5-21-7\"",
        ] {
            assert_eq!(sid_from_whoami(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn only_a_mandatory_label_at_the_high_level_or_above_is_high() {
        for high in ["S-1-16-12288", "S-1-16-12544", "S-1-16-16384", "S-1-16-20480"] {
            assert!(is_high_label(high), "{high}");
        }
        // Untrusted, low, medium, medium plus, and the last level below high.
        for lower in ["S-1-16-0", "S-1-16-4096", "S-1-16-8192", "S-1-16-8448", "S-1-16-12287"] {
            assert!(!is_high_label(lower), "{lower}");
        }
        for bad in ["", "S-1-16-", "S-1-16-12x88", "S-1-16-+12288", "S-1-16-12288-1", "S-1-16-4294967296", "S-1-5-32-544", "S-1-5-12288", "12288"] {
            assert!(!is_high_label(bad), "{bad:?}");
        }
    }

    /// The label is the one `whoami` lists for the process it starts, which gets this process's token.
    #[cfg(windows)]
    #[test]
    fn the_integrity_label_is_the_one_whoami_reads() {
        let label = security::current_integrity_sid().unwrap();
        assert!(label.starts_with("S-1-16-"), "{label}");
        let groups = whoami_groups();
        assert!(groups.contains(&format!("\"{label}\"")), "{label} is not in {groups}");
        assert_eq!(runs_at_high_integrity(), is_high_label(&label), "{label}");
    }

    /// The real tools: a file created in a folder that lets Users read what's in it inherits that
    /// access; after `restrict_to_owner` only the current user and SYSTEM are left.
    #[cfg(windows)]
    #[test]
    fn a_file_in_a_shared_folder_is_restricted_to_its_owner() {
        let dir = std::env::temp_dir().join(format!("craft-owner-only-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let ok = std::process::Command::new("icacls").arg(&dir).arg("/grant").arg("*S-1-5-32-545:(OI)(CI)R").output().unwrap();
        assert!(ok.status.success(), "{}", String::from_utf8_lossy(&ok.stderr));
        let file = dir.join("ctl.json");
        std::fs::write(&file, b"{}").unwrap();
        let me = current_user_sid().unwrap();
        // Users inherit read access, so the file is refused. (Run elevated, the file is also owned
        // by Administrators, which is the reason given first.)
        let before = sddl_of(&file).unwrap();
        assert!(before.contains(";BU)") || before.contains(";S-1-5-32-545)"), "Users inherit read access: {before}");
        assert!(foreign_access(&before, &me).is_some(), "{before}");
        restrict_to_owner(&file, &user()).unwrap();
        let sddl = sddl_of(&file).unwrap();
        assert_eq!(section(&sddl, "O:"), Some(me.as_str()), "{sddl}");
        assert_eq!(foreign_access(&sddl, &me), None, "{sddl}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A file created in a private folder inside a folder that lets Users read what's in it is the
    /// user's alone from the moment it exists, before anything restricts it.
    #[cfg(windows)]
    #[test]
    fn a_file_created_in_a_private_folder_is_private_from_the_start() {
        let dir = std::env::temp_dir().join(format!("craft-owner-only-private-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let ok = std::process::Command::new("icacls").arg(&dir).arg("/grant").arg("*S-1-5-32-545:(OI)(CI)R").output().unwrap();
        assert!(ok.status.success(), "{}", String::from_utf8_lossy(&ok.stderr));
        let private = dir.join("staging");
        create_private_dir(&private, &user()).unwrap();
        let me = current_user_sid().unwrap();
        let folder = sddl_of(&private).unwrap();
        assert_eq!((section(&folder, "O:"), foreign_access(&folder, &me)), (Some(me.as_str()), None), "{folder}");
        let file = private.join("ctl.json");
        std::fs::OpenOptions::new().write(true).create_new(true).open(&file).unwrap();
        let sddl = sddl_of(&file).unwrap();
        assert!(!sddl.contains(";BU)") && !sddl.contains(";S-1-5-32-545)"), "Users must not inherit read access: {sddl}");
        assert_eq!(foreign_access(&sddl, &me), None, "{sddl}");
        // The name is taken: the folder isn't reused.
        assert!(create_private_dir(&private, &user()).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A folder's inherit-only entries are read, and the folder check counts them: every file
    /// created in the folder would get them.
    #[cfg(windows)]
    #[test]
    fn a_folders_inherit_only_entries_are_read_and_refused() {
        let dir = std::env::temp_dir().join(format!("craft-owner-only-inherit-only-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let ok = std::process::Command::new("icacls").arg(&dir).arg("/grant").arg("*S-1-5-32-545:(OI)(CI)(IO)R").output().unwrap();
        assert!(ok.status.success(), "{}", String::from_utf8_lossy(&ok.stderr));
        let sddl = sddl_of(&dir).unwrap();
        let users = sddl
            .split('(')
            .filter_map(|ace| ace.split(')').next())
            .find(|ace| ace.split(';').nth(1).is_some_and(|flags| flags.contains("IO")) && ace.ends_with(";S-1-5-32-545"));
        let users = users.unwrap_or_else(|| panic!("the inherit-only entry for Users is read: {sddl}"));
        // The folder also inherits the temp folder's entries (Administrators on a CI runner), which the check reports
        // first, so it is asked about the Users entry alone.
        let me = current_user_sid().unwrap();
        let only_users = format!("O:{}D:({users})", section(&sddl, "O:").unwrap());
        assert!(foreign_folder_access(&only_users, &me).is_some_and(|p| p.contains("S-1-5-32-545")), "{sddl}");
        assert_eq!(foreign_access(&only_users, &me), None, "a file's check skips the inherit-only entry: {sddl}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `create_private_dir` gives the folder its owner and list in the call that creates it, so in
    /// a folder that lets Users read what's created in it, the new folder doesn't get that entry.
    /// An existing name and a missing parent are refused.
    #[cfg(windows)]
    #[test]
    fn a_private_folder_has_its_list_from_the_start() {
        let dir = std::env::temp_dir().join(format!("craft-owner-only-private-dir-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let ok = std::process::Command::new("icacls").arg(&dir).arg("/grant").arg("*S-1-5-32-545:(OI)(CI)R").output().unwrap();
        assert!(ok.status.success(), "{}", String::from_utf8_lossy(&ok.stderr));
        let me = current_user_sid().unwrap();
        let private = dir.join("staging");
        let made = create_private_dir(&private, &user());
        assert!(made.is_ok(), "{made:?}");
        let folder = sddl_of(&private).unwrap();
        assert_eq!((section(&folder, "O:"), foreign_folder_access(&folder, &me)), (Some(me.as_str()), None), "{folder}");
        assert!(!folder.contains(";S-1-5-32-545)") && !folder.contains(";BU)"), "Users must not inherit read access: {folder}");
        let names: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(names, ["staging"], "no folder is left under its own name");
        let again = create_private_dir(&private, &user()).unwrap_err();
        assert_eq!(again.kind(), std::io::ErrorKind::AlreadyExists, "{again}");
        let orphan = create_private_dir(&dir.join("missing").join("staging"), &user()).unwrap_err();
        assert_eq!(orphan.kind(), std::io::ErrorKind::NotFound, "{orphan}");
        assert!(!dir.join("missing").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A file created by `create_private_file` in a folder that lets Users read what's in it is the
    /// user's alone as soon as it exists, with nothing written to it yet; one created with contents
    /// holds them, and an existing file is refused and left as it is.
    #[cfg(windows)]
    #[test]
    fn a_private_file_is_private_from_the_start() {
        let dir = std::env::temp_dir().join(format!("craft-owner-only-private-file-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let ok = std::process::Command::new("icacls").arg(&dir).arg("/grant").arg("*S-1-5-32-545:(OI)(CI)R").output().unwrap();
        assert!(ok.status.success(), "{}", String::from_utf8_lossy(&ok.stderr));
        let me = current_user_sid().unwrap();
        let empty = dir.join("empty.token");
        create_private_file(&empty, &user(), b"").unwrap();
        let sddl = sddl_of(&empty).unwrap();
        assert!(!sddl.contains(";BU)") && !sddl.contains(";S-1-5-32-545)"), "Users must not inherit read access: {sddl}");
        assert_eq!((section(&sddl, "O:"), foreign_access(&sddl, &me)), (Some(me.as_str()), None), "{sddl}");
        assert_eq!(std::fs::read(&empty).unwrap(), b"");
        let file = dir.join("ctl.token");
        create_private_file(&file, &user(), b"secret\n").unwrap();
        let sddl = sddl_of(&file).unwrap();
        assert_eq!((section(&sddl, "O:"), foreign_access(&sddl, &me)), (Some(me.as_str()), None), "{sddl}");
        assert_eq!(std::fs::read(&file).unwrap(), b"secret\n");
        let again = create_private_file(&file, &user(), b"other\n").unwrap_err();
        assert_eq!(again.kind(), std::io::ErrorKind::AlreadyExists, "{again}");
        assert_eq!(std::fs::read(&file).unwrap(), b"secret\n");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A file opened by `open_new_private_file` in a folder that lets Users read what's in it is the
    /// user's alone while it is written and after a rename, and an existing file is left as it is.
    #[cfg(windows)]
    #[test]
    fn a_new_private_file_keeps_its_list_when_the_caller_renames_it() {
        use std::io::Write as _;
        use std::os::windows::fs::OpenOptionsExt as _;
        /// `FILE_SHARE_READ | FILE_SHARE_WRITE`, without `FILE_SHARE_DELETE`.
        const SHARE_READ_AND_WRITE: u32 = 0x3;

        let dir = std::env::temp_dir().join(format!("craft-owner-only-open-new-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let ok = std::process::Command::new("icacls").arg(&dir).arg("/grant").arg("*S-1-5-32-545:(OI)(CI)R").output().unwrap();
        assert!(ok.status.success(), "{}", String::from_utf8_lossy(&ok.stderr));
        let me = user();
        let (tmp, file) = (dir.join("record.tmp"), dir.join("record.json"));
        std::fs::write(&file, b"earlier").unwrap();
        assert!(foreign_access(&sddl_of(&file).unwrap(), &me).is_some(), "the folder hands its access list down");
        let mut open = open_new_private_file(&tmp).unwrap();
        assert_eq!(foreign_access(&sddl_of_file(&open).unwrap(), &me), None);
        // Also a program that doesn't share deletion, which a handle with DELETE access would keep out.
        let other = std::fs::OpenOptions::new().read(true).share_mode(SHARE_READ_AND_WRITE).open(&tmp);
        drop(other.expect("the user's other programs can open it meanwhile"));
        open.write_all(b"secret").unwrap();
        drop(open);
        let again = open_new_private_file(&tmp).unwrap_err();
        assert_eq!(again.kind(), std::io::ErrorKind::AlreadyExists, "{again}");
        std::fs::rename(&tmp, &file).unwrap();
        let read = std::fs::File::open(&file).unwrap();
        assert_eq!(foreign_access(&sddl_of_file(&read).unwrap(), &me), None);
        assert_eq!(std::fs::read(&file).unwrap(), b"secret");
        drop(read);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(windows)]
    #[test]
    fn a_new_file_that_fails_the_access_check_is_removed() {
        let dir = std::env::temp_dir().join(format!("craft-owner-only-open-refused-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("record.tmp");
        let descriptor = owner_descriptor(&user(), false).unwrap();
        let err = open_new_private_file_with(&path, ME, &descriptor).unwrap_err();
        assert!(err.to_string().contains("owned by another account"), "{err}");
        assert_eq!(std::fs::symlink_metadata(&path).unwrap_err().kind(), std::io::ErrorKind::NotFound);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Another process renames the new file and puts its own at the name before the check fails.
    #[cfg(windows)]
    #[test]
    fn a_new_file_that_fails_the_check_is_removed_under_its_new_name() {
        let dir = TempDir::new("craft-owner-only-open-swapped").unwrap();
        let (path, moved) = (dir.path().join("record.tmp"), dir.path().join("moved.tmp"));
        let descriptor = owner_descriptor(&user(), false).unwrap();
        let err = open_new_file_checked(&path, &descriptor, 0, |_| {
            std::fs::rename(&path, &moved).unwrap();
            std::fs::write(&path, b"another's").unwrap();
            Err(std::io::Error::other("refused"))
        })
        .unwrap_err();
        assert_eq!(err.to_string(), "refused");
        assert_eq!(std::fs::read(&path).unwrap(), b"another's");
        assert_eq!(std::fs::symlink_metadata(&moved).unwrap_err().kind(), std::io::ErrorKind::NotFound);
    }

    /// Another program opens the new file without sharing deletion before the check fails.
    #[cfg(windows)]
    #[test]
    fn a_refused_file_that_another_program_keeps_is_named_in_the_error() {
        use std::os::windows::fs::OpenOptionsExt as _;
        /// `FILE_SHARE_READ | FILE_SHARE_WRITE`, without `FILE_SHARE_DELETE`.
        const SHARE_READ_AND_WRITE: u32 = 0x3;
        /// `ERROR_SHARING_VIOLATION`.
        const SHARING_VIOLATION: i32 = 32;
        let dir = TempDir::new("craft-owner-only-open-kept").unwrap();
        let path = dir.path().join("record.tmp");
        let descriptor = owner_descriptor(&user(), false).unwrap();
        let mut other = None;
        let err = open_new_file_checked(&path, &descriptor, 0, |_| {
            other = Some(std::fs::OpenOptions::new().read(true).share_mode(SHARE_READ_AND_WRITE).open(&path).unwrap());
            Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied, "refused"))
        })
        .unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::PermissionDenied);
        let kept = std::io::Error::from_raw_os_error(SHARING_VIOLATION);
        assert_eq!(err.to_string(), format!("refused; the new file could not be removed: {kept}"));
        assert_eq!(std::fs::read(&path).unwrap(), b"");
        drop(other);
    }

    /// Another process opens a new lock file and takes its lock before the check fails.
    #[cfg(windows)]
    #[test]
    fn a_refused_lock_file_stays_while_another_program_holds_its_lock() {
        let dir = TempDir::new("craft-owner-only-open-locked").unwrap();
        let path = dir.path().join("app.lock");
        let descriptor = owner_descriptor(&user(), false).unwrap();
        let mut holder = None;
        let refuse = |holder: &mut Option<std::fs::File>, locks: bool| {
            open_new_file_checked(&path, &descriptor, 0, |_| {
                let other = std::fs::OpenOptions::new().read(true).write(true).open(&path)?;
                if locks {
                    other.try_lock()?;
                }
                *holder = Some(other);
                Err(std::io::Error::other("refused"))
            })
            .unwrap_err()
            .to_string()
        };
        assert_eq!(refuse(&mut holder, true), "refused; the new file could not be removed: another program holds its lock");
        assert!(path.exists(), "the holder's lock file was deleted");
        drop(holder.take());
        std::fs::remove_file(&path).unwrap();
        // One that has only opened the file gets its lock after the file is deleted. Without POSIX deletion the name goes
        // when that handle is closed.
        assert_eq!(refuse(&mut holder, false), "refused");
        let late = holder.unwrap();
        late.try_lock().unwrap();
        drop(late);
        assert_eq!(std::fs::symlink_metadata(&path).unwrap_err().kind(), std::io::ErrorKind::NotFound);
    }

    #[cfg(windows)]
    #[test]
    fn a_private_file_skips_occupied_staged_names() {
        use std::io::Write as _;

        let dir = std::env::temp_dir().join(format!("craft-owner-only-staged-collisions-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("ctl.token");
        let me = user();
        let planted: Vec<_> = (0..STAGED_FILE_TRIES).map(|n| dir.join(format!(".craft-private.{}.{n}.tmp", std::process::id()))).collect();
        for path in &planted {
            std::fs::write(path, b"earlier contents").unwrap();
        }

        let count = AtomicU64::new(0);
        let err = create_private_file_with(&file, &me, &count, |_| panic!("a file was created")).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::Other);
        assert_eq!(err.to_string(), "an earlier temporary file is in the way");
        assert!(!file.exists());

        let count = AtomicU64::new(STAGED_FILE_TRIES - 3);
        create_private_file_with(&file, &me, &count, |file| file.write_all(b"new contents")).unwrap();
        assert_eq!(foreign_access(&sddl_of(&file).unwrap(), &me), None);
        assert_eq!(std::fs::read(&file).unwrap(), b"new contents");
        for path in &planted {
            assert_eq!(std::fs::read(path).unwrap(), b"earlier contents");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A write that fails after the file was created (a network drive that ran out of time) fails the
    /// call with its error, and the file it created is removed; nothing took the name. A file that is
    /// at the name, before the call or since, is another's, and it is left as it is.
    #[cfg(windows)]
    #[test]
    fn a_private_file_whose_create_does_not_finish_in_time_is_removed() {
        let dir = std::env::temp_dir().join(format!("craft-owner-only-limit-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("ctl.token");
        let entries = || std::fs::read_dir(&dir).unwrap().count();
        let late = create_private_file_with(&file, &user(), &STAGED_FILE_COUNT, |_| {
            assert_eq!(entries(), 1, "the file exists under its own name before it is written");
            assert!(!file.exists());
            Err(std::io::ErrorKind::TimedOut.into())
        });
        let late = late.unwrap_err();
        assert_eq!(late.kind(), std::io::ErrorKind::TimedOut, "{late}");
        assert_eq!(entries(), 0, "the file the call created is removed");
        // Another process puts its file at the name while this one is being written.
        let beaten = create_private_file_with(&file, &user(), &STAGED_FILE_COUNT, |_| std::fs::write(&file, b"other\n")).unwrap_err();
        assert_eq!(beaten.kind(), std::io::ErrorKind::AlreadyExists, "{beaten}");
        let refused = create_private_file_with(&file, &user(), &STAGED_FILE_COUNT, |_| panic!("a file was created")).unwrap_err();
        assert!(matches!(refused.kind(), std::io::ErrorKind::TimedOut | std::io::ErrorKind::AlreadyExists), "{refused}");
        assert_eq!(std::fs::read(&file).unwrap(), b"other\n");
        assert_eq!(entries(), 1, "the file the call created is removed");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The last check fails once the file has its name. The file is still open unshared then, so it is checked and
    /// removed before another program can use it or put another file at the name.
    #[cfg(windows)]
    #[test]
    fn a_private_file_that_fails_the_last_check_is_removed_through_its_handle() {
        use std::io::Write as _;
        /// `ERROR_SHARING_VIOLATION`.
        const SHARING_VIOLATION: i32 = 32;

        let dir = TempDir::new("craft-owner-only-last-check").unwrap();
        let (path, moved) = (dir.path().join("ctl.token"), dir.path().join("moved.token"));
        let mut named = Vec::new();
        let check = |_: &std::fs::File| {
            named.push(path.exists());
            if named.len() == 1 {
                return Ok(());
            }
            for refused in [std::fs::read(&path).map(drop), std::fs::rename(&path, &moved)] {
                assert_eq!(refused.unwrap_err().raw_os_error(), Some(SHARING_VIOLATION));
            }
            Err(std::io::Error::other("refused"))
        };
        let write = |file: &mut std::fs::File| file.write_all(b"secret");
        let err = create_private_file_checked(&path, &user(), &STAGED_FILE_COUNT, write, check).unwrap_err();
        assert_eq!(err.to_string(), "refused");
        assert_eq!(named, [false, true]);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0, "nothing is left behind");
    }

    /// The name leads to another file between the open and the change, as after a link above it was set to another folder.
    #[cfg(windows)]
    #[test]
    fn a_name_that_leads_to_another_file_by_now_gets_no_new_list() {
        let dir = shared_dir("craft-owner-only-restrict-opened");
        let me = user();
        let (name, moved) = (dir.path().join("a.pcraft"), dir.path().join("moved.pcraft"));
        std::fs::write(&name, b"ours").unwrap();
        let entry = folder_options(0).open(&name).unwrap();
        std::fs::rename(&name, &moved).unwrap();
        std::fs::write(&name, b"another's").unwrap();
        let before = [&name, &moved].map(|path| sddl_of(path).unwrap());
        assert!(before[0].contains(";S-1-5-32-545)"), "{before:?}");
        let err = restrict_opened(&entry, &name, &me, &me, |_| Ok(true)).unwrap_err();
        assert_eq!(err.to_string(), "another file has the name now");
        assert_eq!([&name, &moved].map(|path| sddl_of(path).unwrap()), before);
        // The file is made private under the name it has.
        restrict_opened(&entry, &moved, &me, &me, |_| Ok(true)).unwrap();
        let sddl = sddl_of(&moved).unwrap();
        assert_eq!((section(&sddl, "O:"), foreign_access(&sddl, &me)), (Some(me.as_str()), None), "{sddl}");
        assert_eq!(sddl_of(&name).unwrap(), before[0]);
        // Now it is private already, and the earlier name still leads to the other file.
        let err = restrict_opened(&entry, &name, &me, &me, |_| Ok(true)).unwrap_err();
        assert_eq!(err.to_string(), "another file has the name now");
        restrict_opened(&entry, &moved, &me, &me, |_| Ok(true)).unwrap();
        assert_eq!([&name, &moved].map(|path| sddl_of(path).unwrap()), [before[0].clone(), sddl]);
    }

    /// On a volume without access lists a file stays as it is, and the name must lead to it all the same.
    #[cfg(windows)]
    #[test]
    fn a_name_that_leads_to_another_file_is_an_error_without_access_lists_too() {
        let dir = shared_dir("craft-owner-only-restrict-unkept");
        let me = user();
        let (name, moved) = (dir.path().join("a.pcraft"), dir.path().join("moved.pcraft"));
        std::fs::write(&name, b"ours").unwrap();
        let entry = folder_options(0).open(&name).unwrap();
        std::fs::rename(&name, &moved).unwrap();
        std::fs::write(&name, b"another's").unwrap();
        let before = [&name, &moved].map(|path| sddl_of(path).unwrap());
        let err = restrict_opened(&entry, &name, &me, &me, |_| Ok(false)).unwrap_err();
        assert_eq!(err.to_string(), "another file has the name now");
        assert_eq!([&name, &moved].map(|path| sddl_of(path).unwrap()), before);
    }

    /// A folder and files whose paths are longer than the 260 characters the Windows functions take
    /// without the `\\?\` prefix are created, restricted and read like any others.
    #[cfg(windows)]
    #[test]
    fn a_private_folder_and_its_files_may_have_long_paths() {
        let top = std::env::temp_dir().join(format!("craft-owner-only-long-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&top);
        let parent = (0..6).fold(top.clone(), |dir, n| dir.join(format!("{n}{}", "x".repeat(49))));
        std::fs::create_dir_all(&parent).unwrap();
        assert!(parent.as_os_str().len() > 260);
        let me = user();
        let dir = parent.join("runs");
        create_private_dir(&dir, &me).unwrap();
        assert_eq!(foreign_access(&sddl_of(&dir).unwrap(), &me), None);
        let (synced, unsynced, opened) = (dir.join("x".repeat(255)), dir.join("unsynced.json"), dir.join("opened.token"));
        create_private_file_for_current_user(&synced, b"synced").unwrap();
        create_private_file_unsynced(&unsynced, b"unsynced").unwrap();
        std::fs::write(&opened, b"opened").unwrap();
        restrict_to_owner(&opened, &me).unwrap();
        for (file, contents) in [(&synced, "synced"), (&unsynced, "unsynced"), (&opened, "opened")] {
            let (sddl, bytes) = read_with_sddl(file, 64).unwrap();
            assert_eq!(foreign_access(&sddl, &me), None, "{sddl}");
            assert_eq!(bytes, contents.as_bytes());
        }
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 3, "no staged file is left");
        let _ = std::fs::remove_dir_all(&top);
    }

    /// A folder may give its user Modify but not Full control, so a file created there doesn't let
    /// its owner change the owner (no `WRITE_OWNER`). An owner can always replace the access list,
    /// though, and the user's Full control on it then allows setting the owner.
    #[cfg(windows)]
    #[test]
    fn a_file_in_a_folder_granting_only_modify_is_still_restricted() {
        let dir = std::env::temp_dir().join(format!("craft-owner-only-modify-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let me = current_user_sid().unwrap();
        let modify = std::process::Command::new("icacls")
            .arg(&dir)
            .args(["/inheritance:r", "/grant:r"])
            .arg(format!("*{me}:(OI)(CI)M"))
            .arg("*S-1-5-18:(OI)(CI)F")
            .output()
            .unwrap();
        assert!(modify.status.success(), "{}", String::from_utf8_lossy(&modify.stderr));
        let file = dir.join("ctl.json");
        std::fs::write(&file, b"{}").unwrap();
        restrict_to_owner(&file, &user()).unwrap();
        let sddl = sddl_of(&file).unwrap();
        assert_eq!((section(&sddl, "O:"), foreign_access(&sddl, &me)), (Some(me.as_str()), None), "{sddl}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A null access list (`NO_ACCESS_CONTROL`) lets every account use the file, so it is refused.
    #[cfg(windows)]
    #[test]
    fn a_file_with_no_access_list_is_refused() {
        let dir = std::env::temp_dir().join(format!("craft-owner-only-null-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("ctl.json");
        std::fs::write(&file, b"{}").unwrap();
        restrict_to_owner(&file, &user()).unwrap();
        // A null access list lets everyone in; the user, as owner, may set one.
        let null = std::process::Command::new("powershell")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "$s = New-Object Security.AccessControl.FileSecurity; $s.SetSecurityDescriptorSddlForm('D:NO_ACCESS_CONTROL', 'Access'); [IO.File]::SetAccessControl($env:CRAFT_NULL_PATH, $s)",
            ])
            .env("CRAFT_NULL_PATH", &file)
            .output()
            .unwrap();
        assert!(null.status.success(), "{}", String::from_utf8_lossy(&null.stderr));
        let (sddl, _) = read_with_sddl(&file, 64).unwrap();
        let me = current_user_sid().unwrap();
        assert!(foreign_access(&sddl, &me).is_some_and(|p| p.contains("no access list")), "{sddl}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// An `OWNER RIGHTS` entry replaces what an owner may do implicitly. Granting only *write
    /// owner* that way, the access list can't be replaced although the owner can still be set: the
    /// file isn't taken as restricted. Run elevated, it can be replaced, and then must be restricted.
    #[cfg(windows)]
    #[test]
    fn a_file_whose_access_list_cant_be_replaced_is_not_restricted() {
        let dir = std::env::temp_dir().join(format!("craft-owner-only-ow-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let me = current_user_sid().unwrap();
        let file = dir.join("ctl.json");
        std::fs::write(&file, b"{}").unwrap();
        // The whole list is written, as `restrict_to_owner` does: `icacls /inheritance:r` leaves
        // the Administrators entry the windows-latest runner gives a new file, and with it an
        // elevated administrator could replace the list after all.
        let rights = std::process::Command::new("powershell")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "$s = New-Object Security.AccessControl.FileSecurity; $s.SetSecurityDescriptorSddlForm('D:P(A;;FR;;;' + $env:CRAFT_OW_USER + ')(A;;WO;;;OW)', 'Access'); [IO.File]::SetAccessControl($env:CRAFT_OW_PATH, $s)",
            ])
            .env("CRAFT_OW_PATH", &file)
            .env("CRAFT_OW_USER", &me)
            .output()
            .unwrap();
        assert!(rights.status.success(), "{}", String::from_utf8_lossy(&rights.stderr));
        // Nothing but the two entries: no Administrators entry for the elevated runner to use.
        let sddl = sddl_of(&file).unwrap();
        assert_eq!(section(&sddl, "D:"), Some(format!("(A;;524288;;;S-1-3-4)(A;;1179785;;;{me})").as_str()), "{sddl}");
        // An elevated administrator (the windows-latest runner) may replace the list anyway; then the
        // file must really be the user's alone, since the result is checked before it is trusted.
        if restrict_to_owner(&file, &user()).is_ok() {
            let after = sddl_of(&file).unwrap();
            assert!(elevated(), "the access list could not be replaced: {after}");
            assert_eq!(foreign_access(&after, &me), None, "{after}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Whether the tests run elevated: `whoami /groups` lists the high (or system) mandatory label.
    #[cfg(windows)]
    fn elevated() -> bool {
        let groups = whoami_groups();
        groups.contains("\"S-1-16-12288\"") || groups.contains("\"S-1-16-16384\"")
    }

    /// `whoami /groups` output, one group per line with its SID in quotes.
    #[cfg(windows)]
    fn whoami_groups() -> String {
        let out = system_tool(WHOAMI).args(["/groups", "/fo", "csv", "/nh"]).output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    /// When the tools fail, the functions say so: nothing is taken as restricted or as checked.
    #[cfg(windows)]
    #[test]
    fn tool_failures_are_errors() {
        let missing = std::env::temp_dir().join(format!("craft-owner-only-missing-{}", std::process::id())).join("none.json");
        assert!(restrict_to_owner(&missing, &user()).is_err(), "icacls on a missing file");
        assert!(sddl_of(&missing).is_err(), "Get-Acl on a missing file");
        let me = current_user_sid().unwrap();
        assert!(me.starts_with("S-1-5-") && me.split('-').count() >= 4, "{me}");
        assert!(!me.contains('"') && !me.contains('\\'), "the SID alone, not the account name: {me}");
    }

    #[test]
    fn the_descriptor_and_bytes_are_read_from_the_scripts_output_and_nothing_else() {
        let sddl = format!("O:{ME}D:P(A;;FA;;;{ME})");
        assert_eq!(sddl_and_bytes(&format!("{sddl}\n7B-0A-ff\r\n")), Some((sddl.clone(), vec![0x7B, 0x0A, 0xFF])));
        assert_eq!(sddl_and_bytes(&format!("{sddl}\n")), Some((sddl.clone(), Vec::new())));
        for bad in [
            String::new(),
            sddl.clone(),
            "D:P(A;;FA;;;SY)\n7B".into(),
            format!("{sddl}\n7B-2"),
            format!("{sddl}\n7B--22"),
            format!("{sddl}\n7G"),
            format!("{sddl}\n+7-22"),
        ] {
            assert_eq!(sddl_and_bytes(&bad), None, "{bad:?}");
        }
    }

    /// The bytes come with the descriptor of the same handle, capped at `max + 1` so an oversized
    /// file shows, and the restricted file is owned by the user.
    #[cfg(windows)]
    #[test]
    fn the_file_is_read_with_its_descriptor_through_one_handle() {
        let dir = std::env::temp_dir().join(format!("craft-owner-only-read-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("ctl.json");
        std::fs::write(&file, br#"{"port":1}"#).unwrap();
        restrict_to_owner(&file, &user()).unwrap();
        let me = current_user_sid().unwrap();
        let (sddl, bytes) = read_with_sddl(&file, 64).unwrap();
        assert_eq!(section(&sddl, "O:"), Some(me.as_str()), "{sddl}");
        assert_eq!((foreign_access(&sddl, &me), bytes.as_slice()), (None, &br#"{"port":1}"#[..]));
        assert_eq!(read_with_sddl(&file, 3).unwrap().1, br#"{"po"#);
        // A limit past what the script's `[int]` holds is capped, not handed to it.
        assert_eq!(read_with_sddl(&file, u64::MAX).unwrap().1, br#"{"port":1}"#);
        assert!(read_with_sddl(&dir.join("none.json"), 64).is_err());
        // A deny entry is read as one: denying Guests takes nothing from the user.
        let guests = std::process::Command::new("icacls").arg(&file).arg("/deny").arg("*S-1-5-32-546:(R)").output().unwrap();
        assert!(guests.status.success(), "{}", String::from_utf8_lossy(&guests.stderr));
        let (sddl, _) = read_with_sddl(&file, 64).unwrap();
        assert!(sddl.contains(";;;S-1-5-32-546)") && sddl.contains("(D;"), "{sddl}");
        assert_eq!(foreign_access(&sddl, &me), None, "{sddl}");
        // The handle shares the file for reading only: a file someone has open for writing (or
        // could rename or delete) isn't read, and so can't change between the check and the read.
        let writer = std::fs::OpenOptions::new().write(true).open(&file).unwrap();
        assert!(read_with_sddl(&file, 64).is_err(), "a file open for writing is not read");
        // Restricting reads the descriptor alone, so it works on the file an app holds open to
        // write the token through.
        restrict_to_owner(&file, &user()).unwrap();
        assert_eq!(foreign_access(&sddl_of(&file).unwrap(), &me), None);
        drop(writer);
        assert!(read_with_sddl(&file, 64).is_ok());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Entries of the file's own, not inherited, are replaced too: an Administrators or Users
    /// entry (as the windows-latest runner's temp folder leaves on a new file) and a deny that
    /// would keep the user from setting the owner.
    #[cfg(windows)]
    #[test]
    fn entries_of_the_files_own_are_replaced() {
        let dir = std::env::temp_dir().join(format!("craft-owner-only-own-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let me = current_user_sid().unwrap();
        let mine = format!("*{me}:(R)");
        for (name, entries) in [
            ("others.json", ["/grant", "*S-1-5-32-544:(F)", "/grant", "*S-1-5-32-545:(R)"]),
            ("deny.json", ["/deny", "*S-1-1-0:(WO)", "/grant", "*S-1-5-32-544:(F)"]),
        ] {
            let file = dir.join(name);
            std::fs::write(&file, b"{}").unwrap();
            // The user keeps read access, so the descriptor can be read before restricting.
            let own = std::process::Command::new("icacls").arg(&file).arg("/inheritance:r").args(entries).args(["/grant", &mine]).output().unwrap();
            assert!(own.status.success(), "{}", String::from_utf8_lossy(&own.stderr));
            assert!(foreign_access(&sddl_of(&file).unwrap(), &me).is_some(), "{name}");
            restrict_to_owner(&file, &user()).unwrap();
            let sddl = sddl_of(&file).unwrap();
            assert_eq!((section(&sddl, "O:"), foreign_access(&sddl, &me)), (Some(me.as_str()), None), "{name}: {sddl}");
            assert!(!sddl.contains("(D;"), "{name}: the deny is gone: {sddl}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_descriptor_still_open_to_others_after_restricting_is_an_error() {
        assert!(still_foreign(&format!("O:{ME}D:P(A;;FA;;;SY)(A;;FA;;;{ME})"), ME).is_ok());
        for bad in [format!("O:{ME}D:P(A;;FA;;;S-1-5-32-544)(A;;FA;;;{ME})"), format!("O:S-1-5-32-544D:P(A;;FA;;;{ME})"), format!("O:{ME}")] {
            assert!(still_foreign(&bad, ME).is_err_and(|e| e.to_string().contains("could not be restricted")), "{bad}");
        }
    }

    /// [`read_with_sddl`] gives accounts as full SIDs (rights as a number, no list flags), the way a
    /// CI runner's built-in Administrator reads its own restricted file. An alias such as `LA`
    /// is never taken for the user, whatever the user's RID: on a domain-joined machine a domain
    /// account can share the local Administrator's RID 500.
    #[test]
    fn descriptors_with_full_sids_and_aliases_that_are_never_the_user() {
        let admin = "S-1-5-21-1-2-3-500";
        let full = format!("O:{admin}D:(A;;2032127;;;S-1-5-18)(A;;2032127;;;{admin})");
        assert_eq!(foreign_access(&full, admin), None);
        // Owner rights by SID, a deny by SID, an inherit-only entry for Creator Owner.
        let more = format!("O:{ME}D:(D;;1179785;;;S-1-5-32-546)(A;IO;268435456;;;S-1-3-0)(A;;2032127;;;S-1-3-4)(A;;2032127;;;{ME})");
        assert_eq!(foreign_access(&more, ME), None);
        assert!(foreign_access(&format!("O:{ME}D:(A;;1179785;;;S-1-5-32-545)(A;;2032127;;;{ME})"), ME).is_some_and(|p| p.contains("S-1-5-32-545")));
        for me in [admin, "S-1-5-21-1-2-3-501"] {
            assert!(foreign_access("O:LAD:PAI(A;;FA;;;SY)(A;;FA;;;LA)", me).is_some_and(|p| p.contains("owned by another account (LA)")), "{me}");
            assert!(foreign_access("O:LGD:P(A;;FA;;;LG)", me).is_some(), "{me}");
        }
        assert!(foreign_access(&format!("O:{admin}D:P(A;;FA;;;{admin})(A;;FR;;;LA)"), admin).is_some_and(|p| p.contains("LA")));
    }

    /// A refusal names a well-known account as well as giving its SID, so `S-1-5-32-544` reads as
    /// Administrators without a lookup; any other SID is given alone.
    #[test]
    fn refusals_name_well_known_accounts_and_keep_their_sid() {
        for (sid, name) in [
            ("S-1-5-32-544", "Administrators"),
            ("S-1-5-32-545", "Users"),
            ("S-1-5-11", "Authenticated Users"),
            ("S-1-5-4", "INTERACTIVE"),
            ("S-1-1-0", "Everyone"),
            ("S-1-5-6", "SERVICE"),
            ("S-1-5-3", "BATCH"),
        ] {
            let sddl = format!("O:{ME}D:PAI(A;;FA;;;{ME})(A;ID;1179817;;;{sid})");
            assert_eq!(foreign_access(&sddl, ME), Some(format!("another account, {name} ({sid}), has access to it")), "{sddl}");
        }
        // SYSTEM may have access, but a file it owns isn't the user's.
        assert_eq!(foreign_access(&format!("O:S-1-5-18D:P(A;;FA;;;{ME})"), ME).as_deref(), Some("it is owned by another account, SYSTEM (S-1-5-18)"));
        assert_eq!(
            foreign_access(&format!("O:S-1-5-32-544D:P(A;;FA;;;{ME})"), ME).as_deref(),
            Some("it is owned by another account, Administrators (S-1-5-32-544)")
        );
        // Another user, a lookalike and an alias have no fixed name: the account is given as it was.
        for sid in ["S-1-5-21-1-2-3-1002", "S-1-5-32-5440", "S-1-5-1", "BA"] {
            let sddl = format!("O:{ME}D:(A;;FA;;;{ME})(A;;FR;;;{sid})");
            assert_eq!(foreign_access(&sddl, ME), Some(format!("another account ({sid}) has access to it")), "{sddl}");
        }
        assert_eq!(
            foreign_access("O:S-1-5-21-1-2-3-1002D:(A;;FA;;;SY)", ME).as_deref(),
            Some("it is owned by another account (S-1-5-21-1-2-3-1002)")
        );
    }

    #[test]
    fn sections_stop_at_the_next_tag() {
        assert_eq!(section("O:S-1-5-18G:S-1-5-32-544D:(A;;FA;;;SY)", "O:"), Some("S-1-5-18"));
        assert_eq!(section("O:BAG:SYD:P(A;;FA;;;SY)S:(AU;SA;FA;;;WD)", "D:"), Some("P(A;;FA;;;SY)"));
        assert_eq!(section("O:BA", "D:"), None);
    }
}
