#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
//! A versioned style guide shared by document and presentation editors.
//!
//! The manifest defines named style roles. Its companion theme supplies the color and font
//! schemes from ECMA-376 Part 1, chapter 20, in an OPC package (Part 2).
//! The caller opens files relative to its authorized guide directory.

mod manifest;
mod theme;

use std::collections::BTreeMap;
use std::io::{self, Read};

use craft_drawingml::color::ColorScheme;
use craft_drawingml::style::ColorRef;
use craft_drawingml::theme::{FontScheme, SysColor};
use serde::Deserialize;

const MAX_MANIFEST_BYTES: u64 = 1 << 20;
const MAX_THEME_BYTES: u64 = 16 << 20;

/// A validated guide. Color references remain linked to the theme.
#[derive(Debug)]
#[non_exhaustive]
pub struct Guide {
    /// The guide's display name.
    pub name: String,
    /// The declared companion filename.
    pub theme_file: String,
    /// Color and font schemes from the companion.
    pub theme: GuideTheme,
    /// Named roles such as `title`, `body`, and project-specific roles.
    pub styles: BTreeMap<String, Style>,
    /// Informational font acquisition metadata.
    pub font_sources: BTreeMap<ThemeFont, FontSource>,
}

/// The parts of an OOXML theme that a style guide applies.
#[derive(Debug)]
#[non_exhaustive]
pub struct GuideTheme {
    pub name: String,
    pub colors: ColorScheme,
    pub fonts: FontScheme,
    pub sys_colors: Vec<SysColor>,
}

/// A named role, with shared type and color and optional sizes per medium.
#[derive(Debug)]
#[non_exhaustive]
pub struct Style {
    pub font: Option<StyleFont>,
    pub color: Option<ColorRef>,
    pub page: Option<Medium>,
    pub slide: Option<Medium>,
}

/// Size in points for a particular medium.
#[derive(Debug, Deserialize)]
#[non_exhaustive]
#[serde(rename_all = "camelCase")]
pub struct Medium {
    pub size_pt: f64,
}

/// The two native OOXML theme font roles.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ThemeFont {
    Major,
    Minor,
}

/// Typeface choice within a style role.
#[derive(Debug, Deserialize)]
#[non_exhaustive]
#[serde(rename_all = "camelCase")]
pub struct StyleFont {
    #[serde(deserialize_with = "manifest::named")]
    pub theme_role: ThemeFont,
    #[serde(default = "regular_weight")]
    pub weight: u16,
    /// An exact typeface for a page style using a weight other than regular or bold.
    #[serde(default, deserialize_with = "manifest::present")]
    pub face_name: Option<String>,
}

fn regular_weight() -> u16 {
    400
}

/// Optional metadata for reporting how to obtain or substitute a theme font.
#[derive(Debug, Deserialize)]
#[non_exhaustive]
#[serde(rename_all = "camelCase")]
pub struct FontSource {
    #[serde(default, deserialize_with = "manifest::present")]
    pub publisher_url: Option<String>,
    #[serde(default, deserialize_with = "manifest::present")]
    pub install_notes: Option<String>,
    #[serde(default, deserialize_with = "manifest::present")]
    pub fallback: Option<String>,
}

/// Why a style guide could not be loaded.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    #[error("cannot read {file}: {source}")]
    Read { file: String, source: io::Error },
    #[error("{file} exceeds the {limit}-byte limit")]
    TooLarge { file: String, limit: u64 },
    #[error("invalid style-guide.json: {0}")]
    Manifest(#[from] serde_json::Error),
    #[error("unsupported style guide schemaVersion {0}; expected 1")]
    Version(u32),
    #[error("{field}: {reason}")]
    Field { field: String, reason: &'static str },
    #[error("invalid theme {file}: {reason}")]
    Theme { file: String, reason: String },
}

/// Load the JSON manifest and the theme it names. The opener receives a validated single filename.
/// It must open that name relative to the guide's authorized directory and enforce that boundary
/// when following links. This function reads only the two supplied streams and makes no network
/// requests. The manifest is validated before the theme opener is called.
pub fn load<T: Read>(manifest: impl Read, open_theme: impl FnOnce(&str) -> io::Result<T>) -> Result<Guide, Error> {
    let bytes = read_bounded(manifest, "style-guide.json", MAX_MANIFEST_BYTES)?;
    let (manifest, styles) = manifest::parse(&bytes)?;
    let reader = open_theme(&manifest.theme).map_err(|source| Error::Read { file: manifest.theme.clone(), source })?;
    let bytes = read_bounded(reader, &manifest.theme, MAX_THEME_BYTES)?;
    let theme = theme::parse(&bytes).map_err(|reason| Error::Theme { file: manifest.theme.clone(), reason })?;
    Ok(Guide { name: manifest.name, theme_file: manifest.theme, theme, styles, font_sources: manifest.font_sources })
}

fn read_bounded(reader: impl Read, file: &str, limit: u64) -> Result<Vec<u8>, Error> {
    let mut bytes = Vec::new();
    reader.take(limit + 1).read_to_end(&mut bytes).map_err(|source| Error::Read { file: file.into(), source })?;
    if bytes.len() as u64 > limit {
        return Err(Error::TooLarge { file: file.into(), limit });
    }
    Ok(bytes)
}
