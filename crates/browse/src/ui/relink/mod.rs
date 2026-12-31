//! `LinkList` (the Links panel), `StatusBadge` and `RelinkDialog` (Link Media).
//!
//! ```ignore
//! let out = LinkList::new("Links", &links, monitor.statuses(), Bind::bound(&mut state.links)).show(ui);
//! if out.settings_changed { settings.links = state.links.settings.clone() }
//! for event in out.events {
//!     match event {
//!         LinkListEvent::Relink(keys) => relink_with_file_pick(keys),        // one file: Files::pick, no dialog
//!         LinkListEvent::RelinkToFolder(keys) => relink_to_folder(keys),      // docpath::links::folder_matches in a job
//!         LinkListEvent::FindMissing => dialogs.open(RelinkDialog::new(missing_rows(), files.clone(), RelinkOptions::default())),
//!         LinkListEvent::GoTo(key) => go_to(key),
//!         _ => {}
//!     }
//! }
//! if let Some(DialogResult::Ok(outcome)) = dialogs.take::<RelinkDialog<LinkId>>() { doc.relink(outcome.linked) }   // one undo step
//! ```

mod badge;
pub(crate) mod dialog;
pub(crate) mod list;
#[cfg(feature = "suite")]
pub(crate) mod stories;

pub use badge::StatusBadge;
/// The link types the dialog's rows, candidates and file access are made of, for a host that names them here.
pub use craft_docpath::links::{Candidate, CandidateProblem, FileInfo, FolderEntry, Link, LinkFiles, LinkIdentity};
pub use dialog::{
    CandidateChecker, RelinkCriterion, RelinkDialog, RelinkFlow, RelinkLayout, RelinkOptions, RelinkOutcome, RelinkRequest, RelinkRow,
    RelinkSearchLine, RelinkWords,
};
pub use list::{LinkFilter, LinkList, LinkListEvent, LinkListOutput, LinkListSettings, LinkListState, LinkListWords, LinkSort};
