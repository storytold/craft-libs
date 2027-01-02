//! Which paths an open-documents Apple event opens, from the items the macOS handler read out of it. Plain Rust, so its
//! rules are tested on every platform; `apple_events` feeds it.

use std::path::PathBuf;

/// One item of an open-documents event, as the macOS handler read it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DocumentItem {
    /// The path of the item's file, as Foundation gives it; `None` when Foundation gives none.
    pub(crate) path: Option<PathBuf>,
    /// Whether the item is a bookmark rather than a file URL.
    pub(crate) bookmark: bool,
}

/// The paths to open, in the order the event sent them.
///
/// A file URL opens at the path it names. A bookmark opens only at the path Foundation resolved it to, and only when
/// that names an existing file: a bookmark Foundation could not resolve is refused, and so is one that resolved to no
/// file now. `craft_appkit` has already refused a bookmark whose resolved file fails its identity check (for a standard
/// bookmark, a metadata heuristic rather than strict identity), so its path arrives here as `None`. Nothing is opened
/// at a path the bookmark did not resolve to. That is the only guarantee here: for a standard bookmark, a replacement
/// at the recorded path can still be opened when it shares the recorded volume UUID and creation date and Foundation
/// does not mark the bookmark stale, because the metadata heuristic cannot tell it from the recorded file.
pub(crate) fn open_paths(items: &[DocumentItem]) -> Vec<PathBuf> {
    items
        .iter()
        .filter_map(|item| {
            let path = item.path.as_ref()?;
            (!item.bookmark || path.is_file()).then(|| path.clone())
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{DocumentItem, open_paths};
    use std::path::{Path, PathBuf};

    fn file_url(path: &Path) -> DocumentItem {
        DocumentItem { path: Some(path.to_path_buf()), bookmark: false }
    }

    fn bookmark(path: Option<&Path>) -> DocumentItem {
        DocumentItem { path: path.map(Path::to_path_buf), bookmark: true }
    }

    /// A scratch directory holding one file, returned with the file's path.
    fn scratch(tag: &str) -> (PathBuf, PathBuf) {
        let directory = std::env::temp_dir().join(format!("craft-platform-documents-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&directory).expect("create the directory");
        let file = directory.join("doc.pdf");
        std::fs::write(&file, b"%PDF-1.4\n").expect("create the file");
        (directory, file)
    }

    #[test]
    fn a_file_url_opens_at_the_path_it_names_even_when_missing() {
        let missing = Path::new("/definitely/missing/nowhere.pdf");
        assert_eq!(open_paths(&[file_url(missing)]), [missing.to_path_buf()]);
    }

    #[test]
    fn an_unresolved_bookmark_is_refused() {
        assert!(open_paths(&[bookmark(None)]).is_empty());
    }

    #[test]
    fn a_bookmark_resolved_to_a_missing_file_is_refused() {
        let missing = Path::new("/definitely/missing/nowhere.pdf");
        assert!(open_paths(&[bookmark(Some(missing))]).is_empty());
    }

    #[test]
    fn a_bookmark_resolved_to_a_directory_is_refused() {
        let (directory, _) = scratch("directory");
        assert!(open_paths(&[bookmark(Some(&directory))]).is_empty());
        std::fs::remove_dir_all(&directory).expect("clean up");
    }

    #[test]
    fn a_bookmark_resolved_to_an_existing_file_opens_that_file() {
        let (directory, file) = scratch("resolved");
        assert_eq!(open_paths(&[bookmark(Some(&file))]), std::slice::from_ref(&file));
        std::fs::remove_dir_all(&directory).expect("clean up");
    }

    /// A batch keeps the items that open, in the order sent, and drops the refused ones. Items are not merged: a file
    /// sent twice is opened for each item, as sent.
    #[test]
    fn a_batch_drops_only_the_refused_items_and_keeps_the_order() {
        let (directory, file) = scratch("batch");
        let missing = Path::new("/definitely/missing/nowhere.pdf");
        let items = [
            bookmark(None),
            file_url(&file),
            bookmark(Some(missing)),
            file_url(missing),
            bookmark(Some(&file)),
            DocumentItem { path: None, bookmark: false },
        ];
        assert_eq!(open_paths(&items), [file.clone(), missing.to_path_buf(), file.clone()]);
        std::fs::remove_dir_all(&directory).expect("clean up");
    }

    /// A batch of refused items opens nothing, so the caller queues no empty open.
    #[test]
    fn a_batch_of_refused_items_opens_nothing() {
        let items = [bookmark(None), bookmark(Some(Path::new("/definitely/missing/nowhere.pdf")))];
        assert!(open_paths(&items).is_empty());
        assert!(open_paths(&[]).is_empty());
    }
}
