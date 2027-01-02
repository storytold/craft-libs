#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

//! The installed fonts, for every Craft app: discovery on every platform, lookup by family and
//! style or by any other name, and loading shared between threads.
//!
//! A [`Catalog`] scans the platform's font folders ([`font_dirs`]), the suite's font store
//! ([`font_store_dir`]), the app's own folders ([`Catalog::set_app_dirs`]) and, with the `system`
//! feature, the files the platform's font service knows ([`system`]): CoreText on macOS,
//! DirectWrite on Windows, fontconfig on Linux and FreeBSD. On Windows it also reads the
//! registry's font list. The scan reads each file's table directory and its `name`, `OS/2` and
//! `fvar` tables, never whole files, and a rescan reads only files that changed. With a saved font list
//! ([`Catalog::set_saved_list_dir`]), so does the first scan of a later launch.
//!
//! ```no_run
//! use craft_font_catalog::{Catalog, Match};
//!
//! let catalog = Catalog::global();
//! catalog.scan_in_background();
//! if let Some((face, Match::Exact)) = catalog.resolve("Source Serif 4", "Bold Italic") {
//!     let data = catalog.load(&face);
//! }
//! // Before `main` returns.
//! catalog.stop(std::time::Duration::from_secs(2));
//! ```

pub mod app;
mod catalog;
mod composition;
mod confined;
mod embedding;
mod env;
mod face_data;
mod fallback;
mod fontconfig;
mod generic;
mod ligature;
mod line_break;
mod metric;
mod outline;
mod plan_cache;
mod registry;
mod saved;
mod scan;
mod segments;
/// Bounded SFNT face metadata discovery over caller-provided random-access readers.
pub mod sfnt;
mod shape;
mod shaper_rules;
mod single_face;
mod suitcase;
pub mod system;
mod visual_order;
mod watch;
mod work;

pub use catalog::{
    Catalog, Changes, FontData, FontFileError, Limits, Lister, LoadedFace, Match, is_private_family, open_font_file, read_faces, read_single_face,
    read_suitcase_fonts,
};
pub use embedding::{SubsetEmbedding, subset_embedding};
pub use env::{FontEnv, Os, font_dirs, font_store_dir, office_font_dirs};
pub use face_data::FaceData;
pub use fallback::{cluster_characters, cluster_face, cluster_face_with_rules, composition_characters, drawable_characters, is_hidden};
pub use fontconfig::fontconfig_dirs;
pub use generic::Generic;
pub use ligature::ligature_caret_stops;
pub use line_break::settle_line_break;
pub use metric::metric_family_candidates;
pub use outline::{FontOutline, GlyphPen, OutlineError};
pub use scan::{FaceInfo, LocalizedName, Outlines, Source, is_font_file, style_italic, style_weight, style_width};
pub use segments::SegmentBoundary;
pub use shape::{RunDirection, RunFeature, RunGlyph, RunInput, RunLanguage, RunLanguageError, ShapeRunError, ShapingFace};
pub use shaper_rules::ShaperRules;
pub use visual_order::{VisualGlyph, visual_order};
pub use watch::Watch;

/// The font files the platform lists outside its font folders ([`font_dirs`]): the font service's
/// and the font store's (with the `system` feature) and, on Windows, the full paths the registry
/// lists. On Windows a file of the store with a font file's extension is listed without being
/// opened, so it can be one that is no font. The store is walked to a limited depth. Sorted, without
/// repeats. For an app that scans the folders with its own catalog; a [`Catalog`] reads these
/// itself. `refresh` asks the font service again instead of reusing its last list.
pub fn listed_font_files(refresh: bool) -> Vec<std::path::PathBuf> {
    let mut files = system::list_fonts(refresh, &|| true).files;
    files.extend(registry::registered_font_files());
    files.sort();
    files.dedup();
    files
}

#[cfg(test)]
mod tests;
