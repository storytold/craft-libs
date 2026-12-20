# Craft Confine

`craft-confine` is the shared check for confined file access that RFC-0015 describes. An agent entry
point (`<app>-cli mcp`, and any other headless automation entry point) is built from its read and
write roots, and every file it touches goes through one of three calls:

- `Confinement::open_read(path)`: read an existing file. A write root can be read too.
- `Confinement::open_write(path)`: write an existing file, without truncating it. Write roots only.
- `Confinement::create(path)`: create a new file. Write roots only; the name must not exist.

Each returns an `OpenFile` handle, or a `Refusal` that names the path, the access, the roots and the
reason. The caller uses the handle. It never receives a path to open later.

## Rules

- `Confinement::for_agent` refuses to build unless both a read root and a write root are given.
  `Confinement::new` builds either list, and does not require both.
- A root that doesn't exist, or isn't a directory, is an error at startup.
- A relative path is resolved against the first write root, or the first read root when there is none.
- `..` is collapsed. Links are resolved, and the resolved path is compared component by component
  with the roots. Names are compared exactly.
- Network paths (`\\server\share`, `//server/share`, `\\host@SSL\share`, `\\?\UNC\`, `\\.\`, `\??\`) and
  device names in any component (`NUL`, `COM1`, `CONIN$`, `NUL.`, `NUL .txt`) are refused from their
  text, before any file system call.
- A regular file with more than one link is refused: another name may reach it outside the root.

## Platforms

Linux opens beneath the root's descriptor with `openat2` and `RESOLVE_BENEATH`. Other Unix systems open
each directory component with `O_NOFOLLOW`, so a link on the path is refused there instead of followed.

Windows is not implemented yet. On Windows, a path that passes the text checks is refused with
`Reason::Unsupported`, so nothing is opened. An app should not offer agent access on Windows until
this crate's Windows open lands.

## Not in this crate

The RFC's application-level policy stays with each app: which commands are refused, which features are
off while confined (scripts, plug-ins, URL fetches, control ports), and paths named inside documents.
Rename and delete are not provided, because RFC-0015 section 4 names only the three calls above.
