//! Unsandboxed Linux XDG Document Portal host-path resolution.
//!
//! When an unsandboxed Linux build (`.deb` / AppImage) opens or saves a file through a portal
//! file chooser, the portal may hand the app a FUSE path under `/run/user/<uid>/doc/<doc-id>/...`
//! instead of the underlying local path. For unsandboxed processes that can already access the
//! host path directly, resolving back to the real host path avoids persisting ephemeral portal
//! paths in Recent Files and writing through the document portal FUSE mount.
//!
//! On non-Linux targets the resolution functions are pass-throughs. Inside Flatpak or Snap
//! sandboxes, or when the lookup fails or the host target is not directly accessible, the
//! original portal path is returned unchanged. Host-path resolution is best-effort/advisory: the
//! filesystem may change between probing and the caller's actual I/O, so callers should still
//! handle I/O errors directly.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

/// Whether the resolved host path is being opened for reading or targeted by Save / Save As.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccessMode {
    /// Existing file opened for reading.
    Open,
    /// Existing or new destination targeted by Save / Save As.
    Save,
}

/// Parsed components of a document portal mount path.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PortalPath<'a> {
    /// The document portal ID (`<doc-id>`).
    pub doc_id: &'a str,
    /// The relative path below `<doc-id>/`.
    pub tail: PathBuf,
}

/// Resolves an opened or recent Linux document portal path to its real host path when running
/// unsandboxed and the host path is directly accessible.
///
/// On unsandboxed Linux, this may block the calling thread for up to 250 ms (the D-Bus timeout)
/// plus filesystem I/O. Call it at Open / Save / Save As boundaries, not per entry in a UI draw
/// loop (such as rendering Recent Files).
///
/// On non-Linux platforms, inside a sandbox, on lookup failure, when the host path is not
/// directly accessible, or when the resolved host path is not valid UTF-8, returns `path`
/// unchanged.
pub fn resolve_open_path(path: &str) -> String {
    resolve_str(path, AccessMode::Open)
}

/// Resolves a Save / Save As Linux document portal path to its real host path when running
/// unsandboxed and the host destination is directly accessible.
///
/// On unsandboxed Linux, this may block the calling thread for up to 250 ms (the D-Bus timeout)
/// plus filesystem I/O. Call it at Open / Save / Save As boundaries, not per entry in a UI draw
/// loop (such as rendering Recent Files).
///
/// On non-Linux platforms, inside a sandbox, on lookup failure, when the host destination is not
/// directly accessible, or when the resolved host path is not valid UTF-8, returns `path`
/// unchanged.
pub fn resolve_save_path(path: &str) -> String {
    resolve_str(path, AccessMode::Save)
}

/// Resolves a Linux document portal path to its real host path when running unsandboxed and the
/// host target is directly accessible for `mode`.
///
/// On unsandboxed Linux, this may block the calling thread for up to 250 ms (the D-Bus timeout)
/// plus filesystem I/O. Call it at Open / Save / Save As boundaries, not per entry in a UI draw
/// loop (such as rendering Recent Files).
///
/// On non-Linux platforms, inside a sandbox, on lookup failure, or when the host target is not
/// directly accessible, returns `path` unchanged.
pub fn resolve_path(path: &Path, mode: AccessMode) -> PathBuf {
    #[cfg(target_os = "linux")]
    {
        resolve_with(
            path,
            mode,
            in_sandbox(),
            lookup_host_path,
            |root| root.is_dir(),
            |host, mode| portal_agrees(path, host) && host_accessible(host, mode),
        )
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = mode;
        path.to_path_buf()
    }
}

fn resolve_str(path: &str, mode: AccessMode) -> String {
    #[cfg(target_os = "linux")]
    {
        let resolved = resolve_path(Path::new(path), mode);
        lossless_or_original(path, &resolved)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = mode;
        path.to_string()
    }
}

/// Returns `resolved` only when it is valid UTF-8; otherwise keeps `original` unchanged so callers
/// never receive a lossy `U+FFFD` path different from what `host_accessible` probed.
#[cfg(any(target_os = "linux", all(unix, test)))]
pub(crate) fn lossless_or_original(original: &str, resolved: &Path) -> String {
    resolved.to_str().unwrap_or(original).to_string()
}

/// Returns the normal path components below `doc/` for a document portal mount path
/// (`/[var/]run/user/<uid>/doc/...` or `/[var/]run/flatpak/doc/...`). Returns `None` for
/// non-portal paths, relative paths, empty components, or paths containing `..` (note:
/// `Path::components()` normalizes away interior `.` segments).
fn portal_below_doc(path: &Path) -> Option<Vec<&OsStr>> {
    use std::path::Component;
    let mut parts = path.components();
    if parts.next() != Some(Component::RootDir) {
        return None;
    }
    let mut names = Vec::new();
    for component in parts {
        match component {
            Component::Normal(name) if !name.is_empty() => names.push(name),
            _ => return None,
        }
    }
    let text = |at: usize| names.get(at).and_then(|n| n.to_str());
    let start = usize::from(text(0) == Some("var"));
    let uid = text(start + 2).is_some_and(|uid| !uid.is_empty() && uid.bytes().all(|b| b.is_ascii_digit()));
    let below_doc = match (text(start), text(start + 1), text(start + 3)) {
        (Some("run"), Some("user"), Some("doc")) if uid => start + 4,
        (Some("run"), Some("flatpak"), _) if text(start + 2) == Some("doc") => start + 3,
        _ => return None,
    };
    names.get(below_doc..).map(<[_]>::to_vec)
}

/// Whether `path` is inside the document portal's mount (`/run/user/<uid>/doc/<id>/<name>`, or
/// `/run/flatpak/doc/<id>/<name>` inside a Flatpak sandbox). Only the mount prefix needs to be
/// UTF-8; components below `doc/` may contain arbitrary bytes.
pub(crate) fn in_document_portal(path: &Path) -> bool {
    portal_below_doc(path).is_some_and(|below| below.len() >= 2)
}

/// Parses `/[var/]run/user/<uid>/doc/<doc-id>/<tail...>` (including the
/// `by-app/<app-id>/<doc-id>/<tail...>` layout) and `/[var/]run/flatpak/doc/<doc-id>/<tail...>`.
/// Returns `None` for non-portal paths, relative paths, missing filenames, non-UTF-8 document IDs,
/// or paths containing `..`.
pub fn parse_portal_path(path: &Path) -> Option<PortalPath<'_>> {
    let below = portal_below_doc(path)?;
    let (doc_id_raw, tail_parts) = if below.first().and_then(|part| part.to_str()) == Some("by-app") {
        let doc_id = *below.get(2)?;
        let tail = below.get(3..)?;
        if tail.is_empty() {
            return None;
        }
        (doc_id, tail)
    } else {
        let (&doc_id, tail) = below.split_first()?;
        if tail.is_empty() {
            return None;
        }
        (doc_id, tail)
    };
    let doc_id = doc_id_raw.to_str().filter(|id| !id.is_empty())?;
    let mut tail = PathBuf::new();
    for part in tail_parts {
        tail.push(part);
    }
    Some(PortalPath { doc_id, tail })
}

/// Whether the process is running inside a Flatpak or Snap sandbox based on the given signals.
pub(crate) fn in_sandbox_with(flatpak_info_exists: bool, snap_env: Option<&OsStr>) -> bool {
    flatpak_info_exists || snap_env.is_some_and(|value| !value.is_empty())
}

/// Whether the app runs in a Flatpak or Snap sandbox, where a native Save panel answers a path in
/// the document portal ([`in_document_portal`]).
pub(crate) fn in_sandbox() -> bool {
    in_sandbox_with(Path::new("/.flatpak-info").exists(), std::env::var_os("SNAP").as_deref())
}

/// Combines the portal's exported `host_root` with the relative `tail` under `<doc-id>/`.
///
/// For directory exports (`root_is_dir == true`), `xdg-document-portal` places the exported
/// directory's basename as the first segment of `tail` (for example,
/// `/run/user/1000/doc/<id>/Work/report.docx` for `host_root = /mnt/Work`). That leading segment
/// is validated against `host_root.file_name()` and stripped before joining the remainder; a
/// mismatched leading segment returns `None`.
#[cfg(any(target_os = "linux", test))]
pub(crate) fn combine_host_path(host_root: &Path, tail: &Path, root_is_dir: bool) -> Option<PathBuf> {
    if root_is_dir {
        let dir_name = host_root.file_name()?;
        let mut parts = tail.components();
        let std::path::Component::Normal(first) = parts.next()? else {
            return None;
        };
        if first != dir_name {
            return None;
        }
        let rest = parts.as_path();
        return Some(if rest.as_os_str().is_empty() { host_root.to_path_buf() } else { host_root.join(rest) });
    }
    let single_name = tail.parent().is_some_and(|parent| parent.as_os_str().is_empty()).then(|| tail.file_name()).flatten();
    if let Some(name) = single_name
        && host_root.file_name() == Some(name)
    {
        return Some(host_root.to_path_buf());
    }
    Some(host_root.join(tail))
}

/// Testable resolution pipeline: keeps `path` when sandboxed, non-portal, unresolvable, or when
/// the resolved host path is not directly accessible by this process.
#[cfg(any(target_os = "linux", test))]
pub(crate) fn resolve_with<L, D, A>(path: &Path, mode: AccessMode, sandboxed: bool, lookup: L, root_is_dir: D, is_accessible: A) -> PathBuf
where
    L: FnOnce(&str) -> Option<PathBuf>,
    D: FnOnce(&Path) -> bool,
    A: FnOnce(&Path, AccessMode) -> bool,
{
    if sandboxed {
        return path.to_path_buf();
    }
    let Some(parsed) = parse_portal_path(path) else {
        return path.to_path_buf();
    };
    let Some(host_root) = lookup(parsed.doc_id) else {
        return path.to_path_buf();
    };
    let Some(candidate) = combine_host_path(&host_root, &parsed.tail, root_is_dir(&host_root)) else {
        return path.to_path_buf();
    };
    if is_accessible(&candidate, mode) { candidate } else { path.to_path_buf() }
}

#[cfg(target_os = "linux")]
fn lookup_host_path(doc_id: &str) -> Option<PathBuf> {
    use std::collections::HashMap;
    use std::os::unix::ffi::OsStrExt;
    use std::time::Duration;

    use futures_lite::future::{block_on, or};

    const DBUS_TIMEOUT: Duration = Duration::from_millis(250);
    // Single deadline covering session connection setup, SASL handshake, and `Documents.Info`.
    // Racing against `async_io::Timer` bounds the caller's wait to `DBUS_TIMEOUT` and drops the
    // future on timeout (an in-flight blocking socket connect inside zbus's blocking pool may
    // finish in the background while the caller falls back immediately).
    block_on(or(
        async {
            let connection = zbus::connection::Builder::session().ok()?.build().await.ok()?;
            let reply = connection
                .call_method(
                    Some("org.freedesktop.portal.Documents"),
                    "/org/freedesktop/portal/documents",
                    Some("org.freedesktop.portal.Documents"),
                    "Info",
                    &(doc_id,),
                )
                .await
                .ok()?;
            let (mut origin, _apps): (Vec<u8>, HashMap<String, Vec<String>>) = reply.body().deserialize().ok()?;
            while origin.last() == Some(&0) {
                origin.pop();
            }
            (!origin.is_empty()).then(|| PathBuf::from(OsStr::from_bytes(&origin)))
        },
        async {
            async_io::Timer::after(DBUS_TIMEOUT).await;
            None
        },
    ))
}

/// Whether `host` can be the file at `portal`: one the portal doesn't show there is another
/// file, as when the folder was replaced by one of the same name.
#[cfg(target_os = "linux")]
fn portal_agrees(portal: &Path, host: &Path) -> bool {
    let missing = |path: &Path| std::fs::symlink_metadata(path).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound);
    missing(host) || !missing(portal)
}

#[cfg(target_os = "linux")]
fn host_accessible(path: &Path, mode: AccessMode) -> bool {
    use rustix::fs::{Access, Mode, OFlags, access, open};
    use rustix::io::Errno;

    let probe_flags = OFlags::NONBLOCK | OFlags::CLOEXEC;
    match mode {
        AccessMode::Open => open(path, OFlags::RDONLY | probe_flags, Mode::empty())
            .ok()
            .is_some_and(|fd| std::fs::File::from(fd).metadata().ok().is_some_and(|meta| meta.is_file())),
        AccessMode::Save => match open(path, OFlags::WRONLY | probe_flags, Mode::empty()) {
            Ok(fd) => std::fs::File::from(fd).metadata().ok().is_some_and(|meta| meta.is_file()),
            Err(Errno::NOENT) => path.parent().is_some_and(|parent| parent.is_dir() && access(parent, Access::WRITE_OK | Access::EXEC_OK).is_ok()),
            Err(_) => false,
        },
    }
}

#[cfg(test)]
pub(crate) mod tests;
