//! Refusals made from the text of a path, before any file system call. A network path is refused
//! because resolving it would contact a host the caller chose, and a device name because opening it
//! would reach a device rather than a file.

use std::path::{Component, Path};

use crate::Reason;

/// The refusal for a path that is a network, verbatim or device-namespace path, or that has a device
/// name in any component. `None` when the text is ordinary.
pub(crate) fn refused_by_name(path: &Path) -> Option<Reason> {
    if is_network_text(&path.to_string_lossy()) {
        return Some(Reason::NetworkPath);
    }
    let device = path.components().any(|component| match component {
        Component::Normal(name) => is_device_name(&name.to_string_lossy()),
        _ => false,
    });
    device.then_some(Reason::DeviceName)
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
    text.starts_with(r"\\") || text.starts_with("//")
}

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
