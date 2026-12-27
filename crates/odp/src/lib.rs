#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
//! OpenDocument presentations (`.odp`, templates `.otp` and flat `.fodp`; OASIS ODF 1.3 Part 3),
//! read into and written from the presentation model of [`craft_pptx`], on [`craft_odf`] for the
//! package.
//!
//! [`import`] gives an [`Import`]: the presentation, what a limit cut, and the slide transitions
//! the model has no name for. [`export`] gives an [`Export`]: the file, and what it could not
//! keep. Neither claims full fidelity; the README lists what is kept, approximated and dropped.
//!
//! Input is hostile: the package, XML, slides, shapes, nesting, table cells, repeats, text,
//! animations and chart data are bounded, and what a bound cuts is named in [`Import::cut`].
//!
//! ```
//! use craft_odp::{Options, export, import};
//! use craft_pptx::{Defaults, Plain, Presentation};
//!
//! let mut deck = Presentation::default();
//! let (master, last_id) = Plain.master(deck.slide_size, 0);
//! deck.masters.push(master.into());
//! deck.next_id = last_id + 1;
//!
//! let file = export(&deck, &Options::default())?;
//! assert!(file.lost.is_empty() && craft_odp::sniff(&file.bytes));
//! let back = import(&file.bytes, &Plain)?;
//! assert!(back.cut.is_empty() && !back.presentation.masters.is_empty());
//! # Ok::<(), craft_odp::Error>(())
//! ```

#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct ReadmeExamples;

use std::collections::HashMap;

use craft_pptx::{Defaults, Presentation, Rgba, Shape, Slide, SlideId};

mod builds;
mod chart;
pub mod fx;
mod read;
mod resolve;
mod write;

/// Why a file could not be read or written.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// Not an OpenDocument presentation, or a damaged package.
    #[error("not an OpenDocument presentation: {0}")]
    NotOdp(String),
    /// Decrypt it with [`craft_odf::crypt::decrypt`] first.
    #[error("the presentation is password-protected")]
    Encrypted,
    #[error("malformed XML: {0}")]
    Xml(String),
    /// The caller's [`Defaults::master`] has no layout.
    #[error("the default master has no layout")]
    NoLayout,
    #[error("write failed: {0}")]
    Write(String),
}

/// What [`import`] read.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct Import {
    pub presentation: Presentation,
    /// What was cut to fit a limit, one English phrase each.
    pub cut: Vec<String>,
    /// The transitions the model has no name for, by slide. Their slides hold the nearest one it
    /// has; pass them back in [`Options::transitions`] to write them as they were.
    pub transitions: HashMap<SlideId, OdfTransition>,
}

/// A slide transition in ODF's own terms.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OdfTransition {
    /// `smil:type`.
    pub kind: String,
    /// `smil:subtype`.
    pub subtype: String,
    /// `smil:direction="reverse"`.
    pub reverse: bool,
    /// `smil:fadeColor`.
    pub fade_color: Option<String>,
}

/// What [`export`] wrote.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct Export {
    pub bytes: Vec<u8>,
    /// What the file could not keep, one English phrase each.
    pub lost: Vec<String>,
}

/// How a presentation is packaged.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum Kind {
    /// `.odp`
    #[default]
    Presentation,
    /// `.otp`
    Template,
    /// One XML file, `.fodp`.
    Flat,
}

/// How a table cell looks under its table style.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CellLook {
    pub fill: Option<Rgba>,
    pub text: Option<Rgba>,
    pub bold: bool,
    /// Left, right, top, bottom: colour and width in points.
    pub borders: [Option<(Rgba, f64)>; 4],
}

/// Supplies [`CellLook`]s: `(presentation, slide, shape holding the table, row, column)`.
pub type CellLookFn<'a> = &'a dyn Fn(&Presentation, &Slide, &Shape, usize, usize) -> Option<CellLook>;

/// Draws a shape ODF has no form for as PNG bytes: `(presentation, slide, shape)`.
pub type PictureFn<'a> = &'a dyn Fn(&Presentation, &Slide, &Shape) -> Option<Vec<u8>>;

/// How to write, and what only the caller can supply.
#[derive(Clone, Copy)]
#[non_exhaustive]
pub struct Options<'a> {
    pub kind: Kind,
    /// The look a table style gives a cell. Without it only the cells' own formatting is written.
    pub cell_look: Option<CellLookFn<'a>>,
    /// Pictures of the charts, 3-D models and kept objects ODF has no form for. Without one, a
    /// model or kept object is saved as the preview picture stored with it, and left out only when
    /// it has none.
    pub picture: Option<PictureFn<'a>>,
    /// Transitions to write as they were read ([`Import::transitions`]). Leave out those the
    /// user has changed.
    pub transitions: Option<&'a HashMap<SlideId, OdfTransition>>,
    /// The program writing the file (`meta:generator`).
    pub application: &'a str,
}

impl Default for Options<'_> {
    fn default() -> Self {
        Options { kind: Kind::Presentation, cell_look: None, picture: None, transitions: None, application: "craft-odp" }
    }
}

/// Is this an OpenDocument presentation or template, packaged or flat?
pub fn sniff(bytes: &[u8]) -> bool {
    read::sniff(bytes)
}

/// Reads a presentation. `defaults` gives the master for a file without master pages, the theme
/// and the default text style.
pub fn import(bytes: &[u8], defaults: &dyn Defaults) -> Result<Import, Error> {
    read::import(bytes, defaults, read::Caps::default())
}

/// The bytes of repeated content, and of font names and links, [`import_with_low_limits`] keeps.
#[doc(hidden)]
pub const LOW_LIMIT: usize = 1 << 20;

/// [`import`] with low limits on repeated content, so tests reach them with a small file.
#[doc(hidden)]
pub fn import_with_low_limits(bytes: &[u8], defaults: &dyn Defaults) -> Result<Import, Error> {
    read::import(bytes, defaults, read::Caps { repeated_text: LOW_LIMIT, run_strings: LOW_LIMIT, cells: 10_000, xml: LOW_LIMIT as u64 * 8 })
}

/// Writes a presentation.
pub fn export(p: &Presentation, options: &Options) -> Result<Export, Error> {
    write::export(p, options)
}
