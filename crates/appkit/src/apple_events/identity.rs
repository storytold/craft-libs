//! The decision that accepts or refuses the file a standard macOS bookmark resolves to, as plain Rust. It takes booleans
//! and paths, not Foundation objects, so its tests run wherever this file compiles. `verify_default_bookmark` in the
//! parent module reads the values from Foundation and asks this decision.
//!
//! This is a bounded metadata heuristic, not strict identity. See the module docs of `apple_events`.

use std::path::Path;

/// Whether the file a standard bookmark resolved to is accepted as the file it recorded.
///
/// - `volume`: `None` when the bookmark records no volume UUID; otherwise whether the resolved file's volume UUID equals
///   the recorded one.
/// - `created`: `None` when the bookmark records no creation date; otherwise whether the resolved file's creation date
///   equals the recorded one.
/// - `stale`: Foundation's staleness flag for the bookmark.
/// - `recorded_path`: the path the bookmark recorded, `None` when it records none.
/// - `resolved_path`: the path Foundation resolved the bookmark to.
///
/// A missing or differing volume UUID or creation date is refused. Otherwise a bookmark that is not stale is accepted,
/// whatever path it resolved to: two different files on one volume with equal creation dates cannot be told apart, so a
/// replacement that shares both is accepted here. A stale bookmark is accepted only when it resolved to a path other
/// than the recorded one; that is consistent with Foundation tracking the moved original, but it does not prove it,
/// since a different file elsewhere sharing the volume UUID and creation date would also be accepted. A stale
/// bookmark that resolved to the recorded path may be the fallback to a replacement at the old name, so it is
/// refused, and so is a stale bookmark that recorded no path.
pub(crate) fn default_bookmark_accepted(
    volume: Option<bool>,
    created: Option<bool>,
    stale: bool,
    recorded_path: Option<&Path>,
    resolved_path: &Path,
) -> bool {
    if !matches!(volume, Some(true)) || !matches!(created, Some(true)) {
        return false;
    }
    if !stale {
        return true;
    }
    match recorded_path {
        Some(recorded) => !same_path(recorded, resolved_path),
        None => false,
    }
}

fn same_path(recorded: &Path, resolved: &Path) -> bool {
    if recorded == resolved {
        return true;
    }
    match (std::fs::canonicalize(recorded), std::fs::canonicalize(resolved)) {
        (Ok(left), Ok(right)) => left == right,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::default_bookmark_accepted;
    use std::path::Path;

    /// The path the bookmark recorded. It does not exist, so canonical comparison never matches it to another path.
    const RECORDED: &str = "/craft-appkit-identity-test/recorded/doc.pdf";
    /// Where the file moved to, or where a different file sits.
    const OTHER: &str = "/craft-appkit-identity-test/elsewhere/doc.pdf";

    /// Not stale, metadata matching, resolved at a different path: a different file that shares the volume UUID and
    /// the creation date is accepted. The check reads no path when the bookmark is not stale, so it cannot tell that
    /// file from the recorded one. This is the accepted limit of the heuristic, not strict identity.
    #[test]
    fn a_different_file_sharing_volume_and_creation_is_accepted_when_not_stale() {
        assert!(default_bookmark_accepted(Some(true), Some(true), false, Some(Path::new(RECORDED)), Path::new(OTHER)));
    }

    /// The same collision, but Foundation marked the bookmark stale and resolved it to the recorded path: that is the
    /// fallback to a replacement at the old name, so it is refused.
    #[test]
    fn a_stale_collision_resolved_at_the_recorded_path_is_refused() {
        assert!(!default_bookmark_accepted(Some(true), Some(true), true, Some(Path::new(RECORDED)), Path::new(RECORDED)));
    }

    /// Stale, resolved at a different path, metadata matching: Foundation tracked the moved original, so it is accepted.
    #[test]
    fn a_stale_bookmark_resolved_elsewhere_with_matching_metadata_is_accepted() {
        assert!(default_bookmark_accepted(Some(true), Some(true), true, Some(Path::new(RECORDED)), Path::new(OTHER)));
    }

    /// A volume UUID that differs from the recorded one is refused, whether or not the bookmark is stale.
    #[test]
    fn a_volume_mismatch_is_refused() {
        for stale in [false, true] {
            assert!(!default_bookmark_accepted(Some(false), Some(true), stale, Some(Path::new(RECORDED)), Path::new(OTHER)));
        }
    }

    /// A creation date that differs from the recorded one is refused, whether or not the bookmark is stale.
    #[test]
    fn a_creation_mismatch_is_refused() {
        for stale in [false, true] {
            assert!(!default_bookmark_accepted(Some(true), Some(false), stale, Some(Path::new(RECORDED)), Path::new(OTHER)));
        }
    }

    /// A bookmark that records no volume UUID is refused, whether or not it is stale, even when the creation date matches.
    #[test]
    fn a_missing_volume_is_refused() {
        for stale in [false, true] {
            assert!(!default_bookmark_accepted(None, Some(true), stale, Some(Path::new(RECORDED)), Path::new(OTHER)));
        }
    }

    /// A bookmark that records no creation date is refused, whether or not it is stale, even when the volume matches.
    #[test]
    fn a_missing_creation_date_is_refused() {
        for stale in [false, true] {
            assert!(!default_bookmark_accepted(Some(true), None, stale, Some(Path::new(RECORDED)), Path::new(OTHER)));
        }
    }

    /// A stale bookmark that records no path has nothing to compare the resolved path with, so it is refused.
    #[test]
    fn a_stale_bookmark_without_a_recorded_path_is_refused() {
        assert!(!default_bookmark_accepted(Some(true), Some(true), true, None, Path::new(OTHER)));
    }
}
