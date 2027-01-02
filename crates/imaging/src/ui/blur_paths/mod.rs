//! The Blur Gallery's blur paths (Filter › Blur Gallery › Path Blur): an overlay on a canvas and the rows of the
//! filter dialog.
//!
//! [`BlurPaths`] is the typed state: the paths a motion blur follows, each a chain of points with a speed and a taper.
//! [`BlurPathsOverlay`] draws and edits the paths over a canvas while the dialog is open, and [`BlurPathsPanel`] adds the
//! selected path's Speed and Taper and the hint to the dialog's body. The app maps the paths to the filter's parameters
//! and scales their speeds for its proxy preview.
//!
//! ```ignore
//! // In the canvas body, after the document:
//! let out = BlurPathsOverlay::new("Blur paths", Bind::bound(&mut app.blur_paths)).show_at(ui, body.rect);
//! // In the dialog body:
//! BlurPathsPanel::new(&mut app.blur_paths).show(body_ui);
//! ```
//!
//! Files: `model`; `overlay` and `panel`; `style` and `words`.

mod model;
pub(crate) mod overlay;
pub(crate) mod panel;
#[cfg(feature = "suite")]
pub(crate) mod stories;
mod style;
mod words;

pub use model::{BlurPath, BlurPaths, DEFAULT_SPEED, MAX_PATHS, MAX_POINTS, MAX_SPEED, MAX_TAPER};
pub use overlay::{BlurPathsCommand, BlurPathsOutput, BlurPathsOverlay};
pub use panel::{BlurPathsPanel, BlurPathsPanelOutput};
pub use style::BlurPathsStyle;
pub use words::BlurPathsWords;
