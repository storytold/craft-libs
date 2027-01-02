# Craft Confine

`craft-confine` is the shared check for confined file access that RFC-0015 describes. An agent entry
point (`<app>-cli mcp`, and any other headless automation entry point) is built from its read and
write roots, and every file it touches goes through one of three calls:

- `Confinement::open_read(path)`: read an existing file. A write root can be read too.
- `Confinement::open_write(path)`: write an existing file, without truncating it. Write roots only.
- `Confinement::create(path)`: create a new file. Write roots only; the name must not exist.

Each returns an `OpenFile` handle, or a `Refusal` that names the path, the access, the roots and the
reason. The caller uses the handle. It never receives a path to open later.
A refusal during verification of a newly created handle can leave an empty file at the requested name.

## Rules

- `Confinement::for_agent` refuses to build unless both a read root and a write root are given.
  `Confinement::new` builds either list, and does not require both.
- A root that doesn't exist, or isn't a directory, is an error at startup.
- A relative path is resolved against the first write root, or the first read root when there is none.
- `..` is collapsed before following links. The resolved path is compared component by component
  with the roots. Names are compared exactly.
- Network paths (`\\server\share`, `//server/share`, `\\host@SSL\share`, `\\?\UNC\`, `\\.\`, `\??\`) and
  device names in any component (`NUL`, `COM1`, `CONIN$`, `NUL.`, `NUL .txt`) are refused from their text, before any
  file system call, on every platform (RFC-0053). On Windows, names ending in a period or space are refused too, because
  other programs could not open or delete such a file.
- A regular file with more than one link is refused: another name may reach it outside the root.

## Platforms

Linux requires kernel 5.6 or later and uses `openat2` beneath an open root descriptor. macOS and FreeBSD check that the running kernel honors the
flag that keeps an open beneath the root (macOS: the one that refuses every link) before accepting a root. Other Unix platforms refuse every confined open with `Reason::Unsupported`,
so a root can be configured there but no file can be opened through it.
Windows opens each component relative to a held directory and compares the normalized names
reported by the handles. It refuses mapped network drives, drive-relative paths and alternate
data streams. A root on a network share is refused, although RFC-0015 allows one when the root is on that share.
While a file or folder is open through this crate, other programs cannot delete or rename it: the handles are
opened without delete sharing, and reads and writes are shared.
Local Windows volumes must be NTFS with hard-link support, so the file's link count and the file index that identifies each folder are reliable. Other filesystems, including ReFS, are refused.

Configured roots must be trusted. File checks apply to the returned handle at the time of the open.
Configure the operating system to keep untrusted users from modifying the root directories and their
contents, including adding hard links to a file after it has been opened.

## Not in this crate

The RFC's application-level policy stays with each app: which commands are refused, which features are
off while confined (scripts, plug-ins, URL fetches, control ports), and paths named inside documents.
Rename and delete are not provided, because RFC-0015 section 4 names only the three calls above.
Rename, delete, folder creation and listing are later work. RFC-0015 section 5 expects rename and delete to be tested
through the same roots, so that test is not yet in this crate.
