# craft-cloud-local

A reference `CloudBackend` over one folder on disk, proving that `craft-cloud`'s contract needs
no specific provider behind it.

## No-escape policy

Every path this crate is handed, a `Job::List`/`Read`/`Write` path or a `Job::Create` name, is
confined to the configured root before anything touches a filesystem, in two layers.

A path's segments are accepted only when each one parses as a single `Component::Normal`: no
`..`, no `.`, no empty segment, and no absolute form. A `Create` name goes through a stricter
check of its own, since it is one chosen name and not a path: it additionally refuses a
backslash, a colon, or a Windows reserved device name (`CON`, `COM1`, `CONIN$`, and so on), on
every platform this crate builds for, not only on Windows, because a chosen name reaches this
backend from whatever platform the UI runs on. An existing name that already has one of those
characters, discovered through `list`, stays reachable: `:` and `\` are not path separators on
any platform's filesystem, so refusing to read a real file back because of a byte in its name
(macOS stores a `/` typed in Finder as `:` on disk) would be a usability bug with no matching
security benefit.

The second layer is the one that actually keeps resolution inside the root: every already
segment-checked relative path is handed to a [`cap-std`](https://docs.rs/cap-std) `Dir`
capability opened on the root, never joined onto the root as an absolute OS path this crate
builds itself. `cap-std` resolves one path component at a time against real, already-open
directory handles, so a symlink or (on Windows) a directory junction anywhere under the root,
dangling or already pointing outside, cannot walk resolution above the root. There is no separate
"does this still look like it is inside the root" check with a window for the directory tree to
change underneath it between the check and the actual read or write; the one resolution is the
open.

On Windows a listing and the calls that create, rename, link or remove a name take a path. They get
the path of the folder `cap-std` opened, read back from its handle, and keep the `\\?\` it starts
with. `cap-std` drops it, which breaks the path of a folder on a network share and a name that ends
with a dot or a space, so this crate does these calls itself. On a network share a link to a folder
inside the root can't be opened.

## Hard links

A hard link is not a symlink, and this backend does not refuse one: from inside the sandbox the
inode it names is an ordinary file. What it protects instead is the shared inode's content: a
write never truncates its target in place. It writes a new sibling file and renames that sibling
over the target, so the target's directory entry is replaced rather than its bytes being
overwritten. A rename only ever changes one name; it does not reach through to any other name,
inside the root or out, that happens to point at the same inode.

The name of that sibling file starts with a dot. A network share can mark such a file hidden, and
keep the mark when the file is renamed. The save then uses a sibling whose name starts with `~`
instead, so a visible document does not become hidden. A document that is hidden already stays
hidden.

## New files

A `Job::Create` writes and syncs a sibling temporary file, then gives that file its name in one
step that fails when the name is taken. A file another program created in the meantime is never
replaced; the save is refused with "already exists". When a save fails, its temporary file is
removed.

- The step is a hard link, where the volume has them. On Windows it is not used on a share that marks
  the temporary file hidden, as below.
- On a volume without hard links it is a rename that refuses to replace a file, on Linux, macOS, iOS
  and Windows. On Windows it is tried again for a moment while another program, such as a virus
  scanner, holds the file. An SMB share mounted on Linux is left out, because the rename could
  replace a file that another computer creates at the same moment. So is a share that marks the
  temporary file hidden for the dot its name starts with, because the document could stay hidden.
- On a volume with neither, the file is written under its own name. Another program can then read it
  before it is whole. When a volume has the rename and it fails, for example because another program
  still holds the file or the user may not rename files there, the save fails and nothing is written
  under that name.

## Concurrent saves

A `Job::Write` checks the file's etag again just before the rename, and holds one lock for this
process from that check until the rename is done. Within one process, when two saves are made
from the same etag, the second gets `Fault::Conflict`, unless the first save left the file with an
unchanged etag (see the next paragraph). A second process writing the same folder does not take
that lock, so its save can still land between the check and the rename. A deployment that needs
the guarantee across processes needs a backend whose provider offers a conditional write.

The etag is the file's length and modification time. On a filesystem whose timestamps are coarser
than the time between two saves, two saves of the same length can leave the same etag, and the
second save is then not refused.
