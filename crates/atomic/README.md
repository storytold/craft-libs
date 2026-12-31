# Craft Atomic

`craft-atomic` provides crash-safe atomic file writing and replacement for the Craft suite.

Extracted from the storage engine in **PhotoCraft** (refs #2, #14), it guarantees that a failed save or abnormal termination never leaves user documents truncated, corrupted, or missing.

## Core Guarantees: Atomicity vs. Durability
 
1. **Atomicity (All-or-Nothing Replacement)**: This item describes strict staged replacement, the default. With the opt-in copy of item 7, a reader can see a partial write and a failed copy can leave the destination incomplete; item 7 describes what is kept for recovery then. `atomic_write` never truncates or overwrites the destination in place. It stages content in a hidden temporary file beside the destination (`.{stem}.{pid}-{n}.craft_tmp`), guaranteeing same-volume rename semantics (`EXDEV`-free). An external reader never sees a partial write. If an error occurs during staging or rename, the destination retains its prior bytes and the staging file is unlinked in user space. An abnormal process exit (e.g. `SIGKILL`, crash, or power loss) bypasses user-space cleanup and leaves the staging file on disk; the application removes orphaned staging files by calling `sweep_temp_files` for the folder (see "Removing Orphaned Staging Files" below). The destination file itself is never corrupted.
2. **Durability & Ordering Boundaries**:
   - **Content Flush**: Before rename, staging file bytes are flushed to physical storage media (`sync_file`, issuing `F_FULLFSYNC` on macOS/APFS with SMB `fsync` fallback).
   - **Directory Flush (Unix)**: After rename, syncing the parent directory table (`sync_dir`) follows. If directory sync fails, the call returns an error that says the file was saved but may not survive a power loss; the destination has already been replaced. A file system that can't sync directories (`Unsupported` or `InvalidInput`) counts as success, and so does a folder that can't be opened because it lacks read permission.
   - **Hardware Durability Limits**: The sequence `sync_file < rename < sync_dir` proves ordering and kernel dispatch. Software tests do not prove survival across physical power interruption or unbuffered drive controller write caches.
3. **Transient Lock Backoff (Windows)**: Antivirus scanners and search indexers hold newly written files momentarily. `RenameRetry` automatically retries renames encountering `PermissionDenied`, sharing violations (32), or lock violations (33) with exponential backoff capped at 200ms.
4. **Permission & Symlink Invariants**: On Unix, new documents and exports use normal creation permissions (`0666`, subject to umask/default ACL), including their staging files. Private data must explicitly select `NewFilePermissions::Private` to create staging files with mode `0600`. Replacements always stage privately and restore the existing destination mode after the streaming callback. New files keep callback-selected modes with both hard links and the exclusive-copy fallback. Symlink chains are resolved with a hop limit, writing through the symlink to the ultimate target without replacing the link itself. A chain of up to forty links is followed. A caller that stages a file itself gets the same target from `follow_links`, which also refuses a link to nothing.
5. **Safe Exclusive Creation (`write_new`)**: Gives the finished staging file its name with a hard link, so an existing file is never replaced under race conditions. On a volume without hard links (exFAT, FAT, some network shares), it creates an empty file under the name with exclusive create (`O_EXCL`), then renames the staging file over it, so a reader sees the empty file or the whole content. A file another program has there first is never replaced, and neither are bytes it has put in the empty file by the last check, right before the rename. Bytes it puts there between that check and the rename are replaced. A crash between the two steps leaves the empty file. Only where the volume refuses the rename too is the content copied into the empty file.
6. **Fault-Injection Testability**: The `AtomicFs` trait enables unit and integration test suites to simulate disk-full, locked files, and permission failures without physical disk I/O.
7. **Folders That Refuse the Stage or the Rename (opt-in)**: Some network shares refuse a new hidden file or the rename, and another program can hold the destination open. With `WriteOptions::default().with_copy_when_refused(true)`, a staging file the destination's folder refuses is created in the system's temporary folder instead (owner-only), and when the folder refuses the staging file or the rename, the content is copied into the destination itself. That copy is not atomic, so a non-empty destination is first copied and flushed beside the staging file, with the extension `old` (on Windows, in the system's temporary folder, for the user and SYSTEM only). If that copy cannot be made, the destination is left as it was, the new content stays, and the error names it. Before creating or truncating the destination, the new content gets the extension `new` through a hard link or a flushed copy into a newly created file, and on Unix its folder is flushed (Windows has no folder flush). A volume that does not support folder flushes (`Unsupported` or `InvalidInput`) is not an error, but then the name of the recovery file may not survive a power loss. For an existing destination on Unix, a copy of the new content made because the hard link failed uses owner-only mode. On macOS, a recovery copy can keep its folder's access list if removing it fails during an ordinary save. A staging file in the system's temporary folder is made owner-only again if the write callback widened its mode. Neither replaces a file that already has that name. If neither succeeds, the destination is left unchanged and the error names the stage. A stage beside the destination keeps its `.craft_tmp` name, which `sweep_temp_files` removes once it is old enough: copy it to a name the sweep does not match before the sweep runs, or the new content is lost. On a volume that cannot lock files, the copy is not made and an existing destination is left unchanged; a missing destination is still created, stays at its name (empty, or as another writer left it), and the error says so. A destination that was missing when the save started and has a file when the copy starts is left as it is, and so (on Unix) is a destination that is a different file from the one there when the save started; the new content stays with the extension `new` and the error names it. If another file has the destination's name once the copy is flushed (on Windows, only a name that no longer holds a regular file is detected), the save fails and the recovery files stay, and a failed copy into a newly created destination is removed only while that file still has the name. A destination that is no longer the file at its name when the copy starts is left unchanged (on Windows only a name that no longer holds a regular file is detected, not another regular file), and a newly created destination is locked before the copy, as an existing one is. When another file takes the name of a missing destination first, or another writer writes into the newly created one first, that file is left as it is and the error names the kept new content, which also stays until the destination's folder is flushed. If the copy into the destination fails, the recovery files stay and the error names them; `sweep_temp_files` does not remove them. On Windows, a missing destination gets the access list selected by the save's permissions. Copying private content into an existing destination fails. An ordinary in-place copy keeps the existing file's access list. On Unix, a missing destination is created privately when the stage is in the system's temporary folder. A stage beside the destination keeps the requested creation permissions. On Unix, files with more than one hard link are left unchanged. A missing folder or a full volume is still an error. `read_only_location(&error)` reports whether a failed save means the location cannot be written; it is false for an error that names kept copies, for an error the write callback returned and for a Linux document portal refusal of the file name (or a failed lookup of it).

A replaced file is a new file (a new inode). On Linux, a replacement keeps the replaced file's POSIX access ACL, except when the replacement cannot be given the replaced file's group: then the ACL's owning-group and mask entries are cleared, so the owning group and the named users and groups lose their access. If the replaced file's mode differs, when its ACL is read after the write, from the mode it had when the save started, or if that ACL cannot be read or set, the save fails and leaves the old file in place. Other ACLs, owner and group, extended attributes, Finder tags, alternate data streams and hard links are not kept. A crash between the write and the rename can leave a `.<name>.<pid>-<n>.craft_tmp` file beside the destination.

## Usage

### One-Shot Atomic Write

```rust
use std::path::Path;
use craft_atomic::atomic_write;

let path = Path::new("project.craft");
let data = b"precious document state";

// Atomically replaces project.craft. If writing fails, project.craft retains
// its prior bytes and temporary staging files are unlinked in user space.
atomic_write(path, data).expect("safe atomic write");
```

### Streaming Atomic Writer

```rust
use std::io::Write;
use std::path::Path;
use craft_atomic::atomic_write_with;

let path = Path::new("large_project.craft");

atomic_write_with(path, |file| {
    file.write_all(b"header...")?;
    file.write_all(b"payload...")?;
    Ok(())
}).expect("streaming atomic write");
```

### Exclusive Creation (`write_new`)

```rust
use std::path::Path;
use craft_atomic::write_new;

let path = Path::new("export.png");

// Writes only if the destination does not already exist; fails with AlreadyExists
// without modifying existing content.
write_new(path, b"png bytes...").expect("exclusive write");
```

### Checking Before the File Is Put in Place

`atomic_write_checked` and `write_new_checked` call the check before creating the temporary
file. After writing and flushing it, `atomic_write_checked` checks right before each rename
attempt, and `write_new_checked` checks right before creating the hard link. On volumes without
hard links, `write_new_checked` checks again right before creating the destination; the check
does not stop the rename or the copy that follows. The check is given the destination a symbolic
link names, in its folder with the folder's links resolved once, before the first call. The
temporary file, the rename or link, the cleanup and the folder flush all use that resolved path,
so a folder link pointed elsewhere while the file is written does not move the write. For
`write_new_checked`, and for `atomic_write_checked` outside the platforms named in the next
paragraph, a resolved folder that no longer resolves to itself at a later check (a part of it was
moved, removed or replaced by a link) makes the write fail with "the folder moved". A folder that
can no longer be searched returns that error with its kind (for example `PermissionDenied`). On
Unix, each check also compares the folder's device and inode with those recorded when it was
resolved, so replacing the folder at the same path fails with the same error. On Windows the
write holds the folder open without delete sharing until it returns, so the folder cannot be
renamed, moved or removed meanwhile. On Unix, a folder moved after the file was put in place is
flushed through a handle opened when the folder was resolved. A folder that
cannot be resolved, a path written as a folder (`name/` or `name/.`) and, on Windows, a file name
that ends with a dot or a space, contains `:`, or is a reserved device name such as `NUL`, `CON`,
`COM1` or `LPT9` are returned as errors. Device names are matched without regard to letter case,
also with an extension or with spaces before the extension. A check error leaves the destination unchanged and
is returned unchanged. The temporary file is removed on a best-effort basis: if the removal
fails, the file stays in the staging folder until `sweep_temp_files` removes it.

On Linux, Android, FreeBSD and Apple platforms, `atomic_write_checked` opens the destination's
folder once and creates, renames and flushes through that open folder. A folder replaced after it
is opened does not receive the file. When the folder moved while the file was written, the check
is called with its new path and its result decides the write: when it accepts the new path, the
file is written in the moved folder, and a check error is returned as a "the folder moved" error
instead of unchanged. Where the system does not report a moved folder's new path (FreeBSD, or
Linux without `/proc`), the check is not called again and the save fails with that error.

`WriteOptions::atomic_write_checked` is the same write with the options' permissions for a new
file. `copy_when_refused` does not apply to it.

### Removing Orphaned Staging Files

```rust
use std::path::Path;
use std::time::Duration;
use craft_atomic::sweep_temp_files;

// Removes staging files in scenes/ that were last modified an hour or more ago.
// Returns how many were removed.
let removed = sweep_temp_files(Path::new("scenes"), Duration::from_secs(3600)).unwrap_or(0);
```

`sweep_temp_files` removes only regular files whose names have the staging form, never follows
a symbolic link, and does not search subfolders. A save updates its staging file's modification
time only while it writes bytes, not while it flushes or renames, and removing the staging file
makes that save fail. Choose a minimum age longer than the longest time any save into the folder,
by any process including the calling one, may go without writing, counting the final flush and
rename. On Windows, a write may not update the modification time until the staging file's handle
closes, so choose a minimum age longer than the longest whole save, from the staging file's
creation through the rename. Entries that cannot be removed are left in place.

### Document Permissions and Private Data

The free functions and `WriteOptions::default()` use `NewFilePermissions::PlatformDefault`.
On Unix, a new document/export stage is created directly with mode `0666`; the OS applies the
process umask, setgid directory group and default ACL. This matches ordinary file creation
(for example, `0644` under umask `022`, or `0664` under `002`). No process-global umask changes,
empty permission probe, or `chmod` is needed for an unchanged new-file mode. The same policy
applies when exclusive creation falls back to copying on volumes that refuse hard links and the
rename.

This is a deliberate change from the earlier untagged revision's private default. Settings
and recovery data must opt into private creation **before writing any bytes**:

```rust
use std::path::Path;
use craft_atomic::{NewFilePermissions, WriteOptions};

fn save_private_data() -> std::io::Result<()> {
    let private = WriteOptions::default().with_new_file_permissions(NewFilePermissions::Private);
    private.atomic_write(Path::new("settings.toml"), b"theme = 'dark'")?;
    private.write_new(Path::new("recovery.bin"), b"recovery bytes")
}
```

`WriteOptions` and `NewFilePermissions` are non-exhaustive: start with `default()` and select
the policy with the builder, so future options do not break callers. Downstream matches on the
enum must include a fallback arm. Byte and streaming methods support both policies.
`write_new_no_follow` is `write_new` for a name where a symbolic link counts as an existing file:
it fails with `AlreadyExists` and creates nothing, also when the link leads to no file.
`craft-settings` explicitly chooses `Private` for its config and backup writes.

Normal stages can be readable (or writable) by others allowed by the directory, umask and ACL
while the callback is running, and can remain after a crash. Choose `Private` up front for
sensitive payloads; changing permissions inside a callback is too late to guarantee that no
other process opened the stage. Private stages request `0600`; actual enforcement depends on
the filesystem's permission support.

On Windows, `Private` creates the stage with an access list of the user and SYSTEM only, and the
finished file has that list, also when it replaces a file that others could use. A volume that keeps
no access lists (FAT32, exFAT) gets an ordinary file. On any other volume, a stage that does not get
the list is removed and the write fails. With `PlatformDefault`, new files and replacements get the
access list of their folder. When a save falls back to copying into a missing destination, the new
file gets the access list selected by the save's permissions. A private save fails if it would copy
into an existing file. An ordinary in-place copy keeps the existing file's access list. A credential
is written with `craft-owner-only`, whose functions for a credential fail on a volume that can't
protect it.

On macOS, a folder's access control list can give every file created in it entries for other accounts, whatever the
file's mode is. A `Private` file, a replacement included, gets no such list, and neither does one written with
`private_replacement`. If its stage gets the list of the folder, an empty file without a list replaces the stage before
anything is written. If that fails, so does the write. With `PlatformDefault`, new files and replacements keep the
entries. `copy_when_refused` does not copy a `Private` save into an existing file that has a list: the save fails.

On Unix, replacements with `Private` or `PlatformDefault` stage privately and restore the existing mode after writing.
New files with `Private` request mode `0600`. When a replacement stage already has the existing file's mode,
no `chmod` is attempted. This lets replacements work on fixed-mode
GVfs/SMB mounts and document portals that reject permission changes even when the reported mode
already matches. The comparison happens after the callback, so its mode changes are still
restored. A new file keeps any mode selected by its callback. In the normal exclusive-copy fallback, a changed
mode is applied before copying bytes; explicit private copies stay private during copying and
apply callback-selected modes afterward. A required mode change that fails is reported, not
silently ignored. Existing-file replacements and deliberate callback changes can therefore
still require `chmod`; this is not a claim that every save works on every external filesystem.

With `WriteOptions::with_private_replacement(true)`, a file that replaces an existing one is private on
Unix too. It requests mode `0600`. The new file does not get the mode, group or access ACL of the old one,
and no `chmod` is attempted to restore the old mode. A mode selected by the callback is kept. `copy_when_refused` does
not copy into an existing file with this option: the save fails and the file stays as it was.
Autosave recovery copies use it.

These policies do not promise preservation of existing ACLs, ownership or other metadata
across replacements. The copy fallback never overwrites an existing target, but a reader may
see the newly created target while it is being copied. A failed copy is removed.

### Fault Injection & Testing

`AtomicFs` lets callers simulate disk-full, locked files and permission failures. Its
`create_new(path, permissions)` operation receives the selected policy; there is no separate
probe operation or unsupported-probe fallback. Custom implementations migrating from an earlier
untagged revision must accept the policy argument and implement both creation modes.

The options API supports the same injection for byte and streaming writes:

```rust
use std::path::Path;
use craft_atomic::{AtomicFs, NewFilePermissions, RenameRetry, WriteOptions};

fn save_with_faults(fs: &dyn AtomicFs, path: &Path) -> std::io::Result<()> {
    let options = WriteOptions::default().with_new_file_permissions(NewFilePermissions::Private);
    let retry = RenameRetry { attempts: 0, first_delay_ms: 0 };
    options.atomic_write_custom(fs, retry, path, b"private payload")
}
```

Use `atomic_write_with_custom` for streaming replacements, or `write_new_custom` and
`write_new_with_custom` for exclusive creation. `rename_new_custom` is `rename_new`, which renames a
file and fails when the new name exists, with the same injection. The free `atomic_write_custom` and
`write_new_custom` functions select the default document policy.

## Guarantees & Doctrines

- **Zero App Code**: Zero dependencies on application crates.
- **Never Crash**: `#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]`.
- **No Unsafe**: the workspace lints forbid `unsafe` code.
