#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

//! Prepress for the Craft apps: an ink model and ink manager shared by the writers,
//! plates rendered from a PDF, coverage and a color preview read from the plates, and process
//! color conversion through craft-cms. See the README.

pub mod cms;
pub mod composite;
pub mod coverage;
pub mod density;
#[cfg(feature = "flatten")]
pub mod flatten;
pub mod ink;
pub mod marks;
pub mod output;
#[cfg(feature = "flatten")]
pub mod pdfx1a;
pub mod plates;
pub mod trap;

pub use cms::{CmsConversion, ProfileError};
pub use coverage::{Above, Coverage, InkStats, MAX_REGIONS, Region, Stats};
pub use density::{MAX_NEUTRAL_DENSITY, MIN_NEUTRAL_DENSITY, checked_neutral_density, neutral_density_from_l};
pub use ink::{Alternate, Ink, InkColor, InkId, InkSet, Overprint, Process, Spot, normalize_name, to_pdf_color};
pub use marks::{MarkOptions, Marks, MarksError};
pub use output::{Output, OutputError};
pub use plates::{
    Band, Conversion, Error, Fallback, MAX_BANDED_PIXELS, MAX_PLATE_PIXELS, MAX_SPOT_INKS, Options, Plates, plates, plates_in_bands, press_profile,
};
pub use trap::{TrapArea, TrapError, TrapInk, TrapInkType, TrapJob, TrapSettings, Trapper, trap_width};

#[cfg(test)]
extern crate self as craft_prepress;

#[cfg(test)]
#[path = "../tests/main.rs"]
mod integration;
