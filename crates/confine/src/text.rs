//! Refusals made from the text of a path, before any file system call. A network path is refused
//! because resolving it would contact a host the caller chose, and a device name because opening it
//! would reach a device rather than a file.

use std::path::{Component, Path};

use crate::Reason;

/// The refusal for a network or device-namespace path, or one with a device
/// name in any component, or on Windows a name ending in a period or space.
/// `None` when the text is ordinary.
pub(crate) fn refused_by_name(path: &Path) -> Option<Reason> {
    if is_network_text(&path.to_string_lossy()) {
        return Some(Reason::NetworkPath);
    }
    #[cfg(windows)]
    if let Some(reason) = windows_path_shape(path) {
        return Some(reason);
    }
    let device = path.components().any(|component| match component {
        Component::Normal(name) => is_device_name(&name.to_string_lossy()),
        _ => false,
    });
    if device {
        return Some(Reason::DeviceName);
    }
    // Windows drops a trailing period or space from a name, so another program cannot open or delete the file.
    let trimmed = cfg!(windows)
        && path.components().any(|component| match component {
            Component::Normal(name) => name.to_string_lossy().ends_with(['.', ' ']),
            _ => false,
        });
    trimmed.then_some(Reason::TrimmedName)
}

/// `\\server\share`, `//server/share`, `\\host@SSL\share`, `\\.\`, `\??\`, and `\\?\` forms other
/// than a disk such as `\\?\C:\`.
fn is_network_text(text: &str) -> bool {
    if let Some(rest) = text.strip_prefix(r"\\?\") {
        return !is_drive_form(rest);
    }
    if text.starts_with(r"\\.\") || text.starts_with(r"\??\") {
        return true;
    }
    let mut bytes = text.bytes();
    matches!((bytes.next(), bytes.next()), (Some(b'\\' | b'/'), Some(b'\\' | b'/')))
}

/// Accepts only an absolute DOS drive behind the verbatim namespace prefix.
fn is_drive_form(rest: &str) -> bool {
    matches!(rest.as_bytes(), [drive, b':', b'\\', ..] if drive.is_ascii_alphabetic())
}

/// Windows reserves these names in every directory, with or without an extension, a colon, or
/// trailing dots and spaces. `NUL:x`, `NUL.`, `NUL .txt` and `CON ` are all device names.
fn is_device_name(name: &str) -> bool {
    let stem = name.split(['.', ':']).next().unwrap_or("").trim_end_matches(' ');
    let upper = stem.to_ascii_uppercase();
    if ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$", "CLOCK$"].contains(&upper.as_str()) {
        return true;
    }
    ["COM", "LPT"].iter().any(|prefix| upper.strip_prefix(prefix).is_some_and(is_port_number))
}

/// `1` to `9`, or the superscript digits `¹`, `²`, `³`, which Windows also reserves.
fn is_port_number(rest: &str) -> bool {
    let mut chars = rest.chars();
    match (chars.next(), chars.next()) {
        (Some(c), None) => matches!(c, '1'..='9' | '¹' | '²' | '³'),
        _ => false,
    }
}

/// Rejects drive-relative and current-drive forms, alternate streams, and nul characters.
#[cfg(windows)]
fn windows_path_shape(path: &Path) -> Option<Reason> {
    use std::os::windows::ffi::OsStrExt as _;
    use std::path::Prefix;

    match path.components().next() {
        Some(Component::Prefix(prefix)) => match prefix.kind() {
            Prefix::Disk(_) | Prefix::VerbatimDisk(_) if !path.is_absolute() => return Some(Reason::DriveRelative),
            Prefix::Disk(_) | Prefix::VerbatimDisk(_) => {}
            _ => return Some(Reason::NetworkPath),
        },
        Some(Component::RootDir) => return Some(Reason::DriveRelative),
        _ => {}
    }
    let alternate_stream = path.components().any(|component| match component {
        Component::Normal(name) => name.encode_wide().any(|code| matches!(code, 0 | 58)),
        _ => false,
    });
    alternate_stream.then_some(Reason::DeviceName)
}

#[cfg(all(test, windows))]
mod tests {
    use super::{Path, Reason, refused_by_name};

    /// Windows drive-relative paths never go through an ambient working directory.
    #[test]
    fn drive_relative_and_current_drive_paths_are_refused_from_text() {
        for path in [r"C:remote", r"C:", r"\remote", "/remote"] {
            assert!(matches!(refused_by_name(Path::new(path)), Some(Reason::DriveRelative)), "{path}");
        }
        assert!(refused_by_name(Path::new(r"C:\remote")).is_none());
    }
}
