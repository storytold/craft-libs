//! The Linux mount table (`/proc/self/mountinfo`): [`parse_mountinfo`] reads it into [`Mount`]s,
//! and [`memory_backed_in`] tells whether the mount holding a path keeps its files in memory
//! (`tmpfs`, `ramfs`), so an app can choose a disk-backed folder to spill to. Which folder to
//! choose is the app's policy.
//!
//! The functions take the table's text, so a caller reads `/proc/self/mountinfo` itself (or passes
//! a sample in a test).

use std::path::Path;

/// One line of `/proc/self/mountinfo`: the fields used to find what a path is mounted on.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Mount {
    /// The root of the mount within its filesystem (field 4), octal escapes decoded.
    pub root: String,
    /// Where it is mounted (field 5), octal escapes decoded.
    pub mount_point: String,
    /// The filesystem type after the `-` separator (`tmpfs`, `ext4`, `cgroup2`).
    pub fstype: String,
    /// The per-mount options (field 6), `""` when the line has none.
    pub options: String,
    /// The per-superblock options, the last field after the separator.
    pub super_options: String,
}

/// Parses `/proc/self/mountinfo` into the mount fields used to locate a cgroup hierarchy or the
/// mount holding a path.
///
/// Malformed lines are skipped; callers fail closed when no matching mount is found.
// photocraft: crates/raster/src/memory/system.rs parse_mountinfo (storytold/photocraft#17144)
pub fn parse_mountinfo(text: &str) -> Vec<Mount> {
    let mut mounts = Vec::new();
    for line in text.lines() {
        let fields: Vec<&str> = line.split_whitespace().collect();
        let Some(separator) = fields.iter().position(|f| *f == "-") else { continue };
        let super_options = fields.get(separator + 3).copied().or_else(|| {
            // `show_mountinfo` writes `<fstype> <source> <super_options>`; an empty source
            // (e.g. a bubblewrap tmpfs mount) leaves two spaces between `fstype` and options.
            let after = line.split_once(" - ")?.1.trim_start();
            let fstype = fields.get(separator + 1).copied()?;
            after.strip_prefix(fstype)?.starts_with("  ").then(|| fields.get(separator + 2).copied()).flatten()
        });
        let (Some(root), Some(point), Some(fstype), Some(super_options)) =
            (fields.get(3).copied(), fields.get(4).copied(), fields.get(separator + 1).copied(), super_options)
        else {
            continue;
        };
        let options = fields.get(5).copied().unwrap_or("");
        mounts.push(Mount {
            root: unescape(root),
            mount_point: unescape(point),
            fstype: fstype.to_string(),
            options: options.to_string(),
            super_options: super_options.to_string(),
        });
    }
    mounts
}

/// Whether the mount holding the absolute `path` in `mountinfo` is memory-backed (`tmpfs`,
/// `ramfs`): the deepest mount point containing it and, of several at that point, the last
/// listed, which covers the others. A table with no mount for the path reads as disk-backed.
// photocraft: crates/raster/src/memory/system.rs memory_backed_in (storytold/photocraft#17144)
pub fn memory_backed_in(mountinfo: &str, path: &Path) -> bool {
    let depth = |mount: &Mount| Path::new(&mount.mount_point).components().count();
    let holder = parse_mountinfo(mountinfo)
        .into_iter()
        .filter(|mount| path.starts_with(&mount.mount_point))
        .reduce(|deepest, mount| if depth(&mount) >= depth(&deepest) { mount } else { deepest });
    holder.is_some_and(|mount| matches!(mount.fstype.as_str(), "tmpfs" | "ramfs"))
}

/// Decodes mountinfo/mount-path octal escapes (`\040` space, `\011` tab, `\134` backslash).
fn unescape(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while let Some(&byte) = bytes.get(index) {
        if byte == b'\\'
            && let Some(digits) = bytes.get(index + 1..index + 4)
        {
            let code = digits.iter().try_fold(0u32, |acc, digit| {
                let value = digit.checked_sub(b'0')?;
                (value < 8).then_some(acc * 8 + u32::from(value))
            });
            if let Some(byte) = code.and_then(|code| u8::try_from(code).ok()) {
                out.push(byte);
                index += 4;
                continue;
            }
        }
        out.push(byte);
        index += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}
