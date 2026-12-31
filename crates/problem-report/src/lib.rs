#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
//! The text of a problem report, for each app's Help menu.
//!
//! An app fills a [`Report`] with the kind of problem, what the person wrote, a summary, [`Section`]s and [`Log`]s, and gives
//! [`Masks`] the names that only it knows. [`Report::finish`] masks everything once. The result makes the text for Copy, the
//! text of the report file and a new GitHub [`Issue`], each within a fixed size.
//!
//! The crate has no interface, and it opens no page and sends nothing. The app shows the finished text to the person, and only
//! the person's own click may copy it, save it or open the issue's address.
//! The report's fixed text stays in English because developers read it.
//!
//! ```
//! use craft_problem_report::{Masks, Report, Section};
//!
//! let report = Report::new("VectorCraft", "2026-12-30 14:03")
//!     .kind("crash", "It crashed")
//!     .description("It closed when I saved /home/ann/Desktop/menu.ai")
//!     .summary("Version", "0.28.0, Flatpak")
//!     .section(Section::new("graphics", "Graphics").fact("Adapter", "Example GPU, Vulkan"));
//! let finished = report.finish(&Masks::new().home("/home/ann").own_name("vectorcraft"));
//! let text = finished.copy_text();
//! assert!(text.as_str().contains("when I saved ~/Desktop/<file>.ai"));
//! assert!(text.as_str().contains("Adapter: Example GPU, Vulkan"));
//! ```

mod file;
mod issue;
mod log;
mod mask;
mod report;
mod text;

pub use file::{file_stem, write_new};
pub use issue::{Issue, LINK_LIMIT, LINK_SUMMARY_CHARS, SIGN_IN_LIMIT, fence};
pub use log::{EARLIER_LOG_END, LOG_END, LOG_START, Log};
pub use mask::{Masks, TextKind};
pub use report::{COPY_ENTRY_CHARS, COPY_LIMIT, FILE_LIMIT, FinishedReport, Report, SUMMARY_CHARS, SUMMARY_LINES, Section};
pub use text::ReportText;
