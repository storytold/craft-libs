//! The room for the names and paths of an imported document.
//!
//! Every clip and source of the model has a name of its own, and a file can store one long name for
//! many of them.

use crate::Report;

/// Bytes of names one document may keep beyond what its file stores. Names that do not share bytes
/// fit in the length of the file.
const EXTRA_NAME_BYTES: usize = 16 << 20;

/// Reported when a document needs more than it may keep, or one name is too long.
pub(crate) const NAME_WARNING: &str = "the names and file paths are too long to import completely (some of them are left out)";

/// Bytes of names and paths left for one document.
pub(crate) struct Names {
    left: usize,
}

impl Names {
    /// For a file that stores `stored` bytes.
    pub fn new(stored: usize) -> Names {
        Names { left: stored.saturating_add(EXTRA_NAME_BYTES) }
    }

    pub fn left(&self) -> usize {
        self.left
    }

    /// Whether a name of `bytes` still fits. The first one that does not ends them all, with a
    /// warning, so a file cannot have a long name read again and again only to leave it out.
    pub fn take(&mut self, bytes: usize, report: &mut Report) -> bool {
        match self.left.checked_sub(bytes) {
            Some(left) => {
                self.left = left;
                true
            }
            None => {
                self.left = 0;
                report.warn(NAME_WARNING);
                false
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_name_that_does_not_fit_ends_them_all() {
        let mut report = Report::default();
        let mut names = Names::new(4);
        assert!(names.take(EXTRA_NAME_BYTES, &mut report));
        assert!(names.take(3, &mut report));
        assert_eq!(names.left(), 1);
        assert!(!report.has_warnings(), "{report}");
        assert!(!names.take(2, &mut report));
        assert!(!names.take(1, &mut report));
        assert_eq!(names.left(), 0);
        assert!(report.mentions(NAME_WARNING), "{report}");
    }
}
