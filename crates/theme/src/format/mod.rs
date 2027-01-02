//! Theme files: schema `craft-design-theme`, version 1. [`parse`] reads and validates one,
//! [`fn@write`] produces the stable text form, [`to_file`] wraps a [`ThemeDef`] that has no file,
//! and [`ThemeDef::validate`] checks a theme against what [`parse`] accepts.
//!
//! The library does no I/O: callers hand over bytes and take back text.
//!
//! The names a file uses (colour token paths and format keys) are fixed for each [`SCHEMA_VERSION`]: renaming or
//! removing one raises it, and the `format_names` test holds every version to its list. A file of another version is
//! refused with both versions named ([`ErrorKind::TooNew`], [`ErrorKind::TooOld`]). When a version change can carry
//! old files forward, that is a one-step migration from vN to vN+1 that rewrites the file's keys, run on the raw
//! object between the header check and the parser and kept apart from the parser; there is none yet.

use std::fmt;

use serde_json::{Map, Value};

use super::theme::ThemeDef;
use crate::IdError;

mod app_sizes;
pub mod keys;
mod parse;
mod save;
mod schema;
mod sizes;
mod validate;
mod write;

#[cfg(test)]
pub(crate) use parse::CYCLE_SEARCHES;
pub(crate) use parse::{Parser, parse_builtin};
pub use parse::{parse, parse_shared};
pub use write::shape_json;
pub(crate) use write::{emit, number};

/// Reads an app's size overrides: [`AppSizes::parse`](crate::AppSizes::parse).
pub fn parse_app_sizes(bytes: &[u8]) -> Result<crate::AppSizes, FormatErrors> {
    app_sizes::parse(bytes)
}
pub use app_sizes::write_app_sizes;
pub use schema::schema;

/// One `shape` field's value as a theme file spells it (`"tab"` for `knob`, `{"bevel": {"width": 2}}` for `edge`), read
/// by the parser's own path; null takes the Size preset's value. Errors carry the field's key as their path.
pub fn shape_value(field: crate::edit::ShapeField, value: &Value) -> Result<crate::edit::ShapeValue, FormatErrors> {
    let key = keys::Spelled::spelling(field);
    let mut p = Parser::new();
    p.at(key, |p| p.shape_value(field, Some(value))).ok_or(FormatErrors(p.errors))
}
pub use sizes::{SIZES_SCHEMA, SIZES_SCHEMA_VERSION, SizeSetFile, parse_sizes, sizes_to_file, write_sizes};
pub use write::write;

/// The extension of a theme file written for sharing; Open and import also take `.json`.
pub const THEME_EXTENSION: &str = "crafttheme";

/// An exported built-in carries a reserved id, so it joins a library as a copy under a new id, named as New Theme
/// names one. `None` for any other file, which a library takes as it is; `Some(None)` when no copy name is left.
pub fn builtin_copy(bytes: &[u8]) -> Option<Option<ThemeDef>> {
    let file = parse_shared(bytes).ok().filter(|file| file.theme.id.is_builtin())?;
    Some(crate::edit::copy_of(&file.theme, &file.theme.name))
}

/// The `schema` value of a theme file.
pub const SCHEMA: &str = "craft-design-theme";
/// The theme file format this crate reads and writes.
pub const SCHEMA_VERSION: u64 = 1;
/// Larger theme files are refused without being parsed. A theme file with embedded sets keeps its theme part (the
/// text without `embedded`) within this limit.
pub const MAX_THEME_BYTES: usize = 256 * 1024;
/// The limit for a theme file outside the library, which may carry the icon pack and the app-icon set its theme
/// names ([`Embedded`]): the theme plus the two files at their own limits.
pub const MAX_SHARED_THEME_BYTES: usize = MAX_THEME_BYTES + crate::icon_pack::MAX_PACK_BYTES + crate::app_icons::MAX_APP_ICONS_BYTES;

/// The expected form of a length, in [`ErrorKind::BadValue`].
const LENGTH: &str = "a length: a number of 0 or more, or \"full\"";
/// The expected form of an edge, in [`ErrorKind::BadValue`].
const OFFSET: &str = "a number";
const KNOB_EXPECTED: &str = "\"round\" or \"tab\"";
/// What `shape.wells` takes.
const WELLS_EXPECTED: &str = "\"square\" or \"round\"";
/// What `shape.field_line` takes.
const FIELD_LINE_EXPECTED: &str = "true or false";
/// What `icon_pack` takes.
const ICON_PACK: &str = "an icon pack id: 2 to 64 of a-z, 0-9, '.', '_' or '-', starting with a-z or 0-9";
/// What `app_icons` takes.
const APP_ICONS: &str = "an app-icon set id: 2 to 64 of a-z, 0-9, '.', '_' or '-', starting with a-z or 0-9";
const EDGE: &str = "\"flat\" or {\"bevel\": {\"width\": n}} with n above 0";

/// A file's top-level object: refused without parsing when over `max_bytes`, a leading BOM skipped. Errors here
/// come alone and are [`FormatErrors::file_level`].
pub(crate) fn read_json(bytes: &[u8], max_bytes: usize) -> Result<Map<String, Value>, FormatErrors> {
    let stop = |kind| Err(FormatErrors(vec![FormatError { path: Vec::new(), kind }]));
    if bytes.len() > max_bytes {
        return stop(ErrorKind::TooLarge { len: bytes.len(), limit: max_bytes });
    }
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    match serde_json::from_slice(bytes) {
        Ok(Value::Object(raw)) => Ok(raw),
        Ok(_) => stop(ErrorKind::NotObject),
        Err(e) => stop(ErrorKind::Json(e.to_string())),
    }
}

/// [`read_json`] for a file that names its format: `schema` must be `schema`, and `schema_version` at most `version`.
pub(crate) fn read_object(bytes: &[u8], schema: &'static str, version: u64, max_bytes: usize) -> Result<Map<String, Value>, FormatErrors> {
    let raw = read_json(bytes, max_bytes)?;
    check_header(&raw, schema, version)?;
    Ok(raw)
}

/// Checks a file object's `schema` and `schema_version`, as [`read_object`] does.
pub(crate) fn check_header(raw: &Map<String, Value>, schema: &'static str, version: u64) -> Result<(), FormatErrors> {
    let stop = |key: &str, kind| Err(FormatErrors(vec![FormatError { path: vec![key.to_owned()], kind }]));
    match raw.get("schema") {
        Some(Value::String(s)) if s == schema => {}
        Some(Value::String(s)) => return stop("schema", ErrorKind::OtherSchema { schema: s.clone(), expected: schema }),
        Some(_) => return stop("schema", ErrorKind::WrongType { expected: "a string" }),
        None => return stop("schema", ErrorKind::Missing),
    }
    match raw.get("schema_version").and_then(Value::as_u64) {
        Some(v) if v == version => Ok(()),
        Some(v) if v > version => stop("schema_version", ErrorKind::TooNew { schema_version: v, supported: version }),
        Some(v) if v >= 1 => stop("schema_version", ErrorKind::TooOld { schema_version: v, supported: version }),
        _ => stop("schema_version", ErrorKind::BadSchemaVersion),
    }
}

/// A parsed theme file: the theme and the JSON it came from, so that [`fn@write`] keeps unknown keys.
#[derive(Clone, Debug, PartialEq, craft_ui_macros::PlainData)]
pub struct ThemeFile {
    /// The theme. [`fn@write`] refuses one that [`ThemeDef::validate`] rejects.
    pub theme: ThemeDef,
    /// The sets carried with the theme, in a file outside the library. Library files never embed.
    pub embedded: Embedded,
    /// The keys outside colour maps that the format does not read, in the file as parsed: the theme ignores them and
    /// [`fn@write`] keeps them. A key whose name changed in a later format shows up here.
    pub unknown_keys: Vec<UnknownKey>,
    #[plain_data(assume = "serde_json values: plain data with no interior mutability")]
    raw: Map<String, Value>,
}

/// A theme file for `theme`, as if it had been parsed from the file [`fn@write`] produces. Fails
/// when [`ThemeDef::validate`] does.
pub fn to_file(theme: &ThemeDef) -> Result<ThemeFile, FormatErrors> {
    theme.validate()?;
    Ok(ThemeFile { theme: theme.clone(), embedded: Embedded::default(), unknown_keys: Vec::new(), raw: Map::new() })
}

/// The sets a theme file outside the library carries under `embedded`, so the theme travels as one file: the icon pack
/// its `icon_pack` names and the app-icon set its `app_icons` names, each a whole file of its kind. Adding the file
/// to the library installs them.
#[derive(Clone, Debug, Default, PartialEq, craft_ui_macros::PlainData)]
pub struct Embedded {
    /// The pack the theme's `icon_pack` names.
    pub icon_pack: Option<crate::icon_pack::IconPackFile>,
    /// The set the theme's `app_icons` names.
    pub app_icons: Option<crate::app_icons::AppIconSetFile>,
}

impl Embedded {
    /// Whether no set is embedded.
    pub fn is_empty(&self) -> bool {
        self.icon_pack.is_none() && self.app_icons.is_none()
    }
}

/// What is wrong at one place in a file.
#[derive(Clone, Debug, PartialEq, craft_ui_macros::PlainData)]
pub enum ErrorKind {
    /// The file, or a value with its own limit, is over that limit.
    TooLarge {
        /// Its size in bytes.
        len: usize,
        /// The most bytes it may have.
        limit: usize,
    },
    /// Not JSON; the parser's message.
    Json(String),
    /// The top level is not an object.
    NotObject,
    /// A `schema` other than the one the reader takes, such as the pilot format's `craft-theme` where [`SCHEMA`] is read.
    OtherSchema {
        /// The file's `schema`.
        schema: String,
        /// The `schema` the reader takes.
        expected: &'static str,
    },
    /// Written by a newer format than this build reads.
    TooNew {
        /// The file's `schema_version`.
        schema_version: u64,
        /// The `schema_version` this build reads.
        supported: u64,
    },
    /// Written by an older format than this build reads, with no migration to it.
    TooOld {
        /// The file's `schema_version`.
        schema_version: u64,
        /// The `schema_version` this build reads.
        supported: u64,
    },
    /// `schema_version` is missing or not a positive integer.
    BadSchemaVersion,
    /// A required key is missing.
    Missing,
    /// The value has the wrong JSON type.
    WrongType {
        /// What was expected.
        expected: &'static str,
    },
    /// A value outside what the key accepts.
    BadValue {
        /// What was expected.
        expected: &'static str,
    },
    /// Not `#RRGGBB` or `#RRGGBBAA`.
    BadColour,
    /// The theme `id` is malformed.
    BadId(IdError),
    /// An app id is malformed.
    BadAppId,
    /// A path that names no colour token.
    UnknownToken,
    /// A colour map for a mode the theme's `variants` leaves out.
    NoSuchMode,
    /// `seeds` in a map that does not take them (high-contrast and app maps).
    SeedsNotAllowed,
    /// A reference such as `"{accent.indicator}"` naming no token.
    UnknownReference {
        /// The name between the braces.
        name: String,
    },
    /// References that lead back to the token that starts them.
    ReferenceCycle {
        /// The token paths along the cycle, the first repeated at the end.
        chain: Vec<String>,
    },
    /// References whose values keep changing because each reads a token derived from another:
    /// a reference to a token that is derived from the token the reference pins.
    ReferenceNeverSettles {
        /// The token paths of the references that still change after the last round.
        tokens: Vec<String>,
    },
    /// A number outside the range its path allows.
    OutOfRange {
        /// The least value.
        min: f32,
        /// The greatest value.
        max: f32,
    },
    /// A value that breaks a relation to another value.
    CrossRule {
        /// What the value must be, such as "at most base.size.control.md".
        rule: &'static str,
    },
    /// An `embedded` key in a file the library reads: only theme files outside the library carry sets.
    EmbeddedInLibrary,
    /// A translucent colour on a surface (`surface.*` except `surface.scrim` and `surface.shadow`).
    NotOpaque,
}

/// One problem in a file, with its JSON path.
#[derive(Clone, Debug, PartialEq, craft_ui_macros::PlainData)]
pub struct FormatError {
    /// The JSON path: object keys from the top. Empty for the whole file.
    pub path: Vec<String>,
    /// What is wrong.
    pub kind: ErrorKind,
}

/// A JSON path as displayed: dot-separated, a segment containing a dot quoted (`dark."surface.panel"`).
fn path_string(path: &[String]) -> String {
    let segments: Vec<String> = path.iter().map(|s| if s.contains('.') || s.is_empty() { format!("\"{s}\"") } else { s.clone() }).collect();
    segments.join(".")
}

/// A key outside the colour maps that the format does not read ([`ThemeFile::unknown_keys`]).
#[derive(Clone, Debug, PartialEq, craft_ui_macros::PlainData)]
pub struct UnknownKey {
    /// The JSON path: object keys from the top, the unknown key last.
    pub path: Vec<String>,
}

impl UnknownKey {
    /// The path as displayed, as [`FormatError::path_string`].
    pub fn path_string(&self) -> String {
        path_string(&self.path)
    }

    /// What the reader does with it, as a sentence fragment.
    pub fn message(&self) -> &'static str {
        "unknown key, ignored"
    }
}

impl fmt::Display for UnknownKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.path_string(), self.message())
    }
}

impl FormatError {
    /// The path as displayed: dot-separated, a segment containing a dot quoted
    /// (`dark."surface.panel"`).
    pub fn path_string(&self) -> String {
        path_string(&self.path)
    }

    /// What is wrong, as a sentence fragment.
    pub fn message(&self) -> String {
        match &self.kind {
            ErrorKind::TooLarge { len, limit } => {
                let what = if self.path.is_empty() { "the file is " } else { "" };
                format!("{what}{len} bytes; the limit is {limit}")
            }
            ErrorKind::Json(e) => format!("not JSON: {e}"),
            ErrorKind::NotObject => "not a JSON object".to_owned(),
            ErrorKind::OtherSchema { schema, expected } => format!("schema is {schema:?}, not {expected:?}"),
            ErrorKind::TooNew { schema_version, supported } => {
                format!("schema_version {schema_version} is newer than this build reads ({supported})")
            }
            ErrorKind::TooOld { schema_version, supported } => {
                format!("schema_version {schema_version} is older than this build reads ({supported}), and no migration reads it")
            }
            ErrorKind::BadSchemaVersion => "not a positive integer".to_owned(),
            ErrorKind::Missing => "missing".to_owned(),
            ErrorKind::WrongType { expected } => format!("expected {expected}"),
            ErrorKind::BadValue { expected } => format!("expected {expected}"),
            ErrorKind::BadColour => "not a colour".to_owned(),
            ErrorKind::BadId(e) => e.to_string(),
            ErrorKind::BadAppId => "not an app id: use 2 to 64 of a-z, 0-9, '.', '_' or '-', starting with a-z or 0-9".to_owned(),
            ErrorKind::UnknownToken => "unknown token".to_owned(),
            ErrorKind::NoSuchMode => "the theme's variants leave this mode out".to_owned(),
            ErrorKind::SeedsNotAllowed => "seeds are set in the theme's own light and dark maps only".to_owned(),
            ErrorKind::UnknownReference { name } => format!("reference {{{name}}} names no token"),
            ErrorKind::ReferenceNeverSettles { tokens } => {
                format!("references depend on themselves through derivation and never settle: {}", tokens.join(", "))
            }
            ErrorKind::ReferenceCycle { chain } => format!("references form a cycle: {}", chain.join(" -> ")),
            ErrorKind::OutOfRange { min, max } => format!("outside {min} to {max}"),
            ErrorKind::CrossRule { rule } => format!("must be {rule}"),
            ErrorKind::NotOpaque => "surfaces must be opaque".to_owned(),
            ErrorKind::EmbeddedInLibrary => "only theme files outside the library carry embedded sets".to_owned(),
        }
    }
}

impl fmt::Display for FormatError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.path.is_empty() { f.write_str(&self.message()) } else { write!(f, "{}: {}", self.path_string(), self.message()) }
    }
}

impl std::error::Error for FormatError {}

/// Every problem found in a file. File-level errors (too large, not JSON, wrong schema) come
/// alone; field errors are all reported together.
#[derive(Clone, Debug, PartialEq, craft_ui_macros::PlainData)]
pub struct FormatErrors(pub Vec<FormatError>);

impl FormatErrors {
    /// The error that stopped parsing before any field was read, if any: the reason the file was not read at all.
    pub fn file_level(&self) -> Option<&ErrorKind> {
        let stops = |k: &ErrorKind| {
            matches!(
                k,
                ErrorKind::TooLarge { .. }
                    | ErrorKind::Json(_)
                    | ErrorKind::NotObject
                    | ErrorKind::OtherSchema { .. }
                    | ErrorKind::TooNew { .. }
                    | ErrorKind::TooOld { .. }
                    | ErrorKind::BadSchemaVersion
            )
        };
        self.0.iter().map(|e| &e.kind).find(|k| stops(k))
    }
}

impl fmt::Display for FormatErrors {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (i, e) in self.0.iter().enumerate() {
            if i > 0 {
                f.write_str("\n")?;
            }
            write!(f, "{e}")?;
        }
        Ok(())
    }
}

impl std::error::Error for FormatErrors {}

#[cfg(test)]
mod shape_json_tests {
    use super::{shape_json, shape_value};
    use crate::edit::{ShapeField, ShapeValue};
    use crate::theme::{EdgeSeed, RadiusOffset, RadiusSeed};
    use crate::tokens::{KnobShape, WellShape};

    #[test]
    fn shape_json_inverts_shape_value() {
        let radius = |pill| RadiusSeed { control: Some(2.0), surface: Some(4.0), window: Some(6.0), panel: Some(5.0), button: Some(3.0), pill };
        let values = [
            ShapeValue::Radius(None),
            ShapeValue::Radius(Some(radius(None))),
            ShapeValue::Radius(Some(radius(Some(7.0)))),
            ShapeValue::Radius(Some(RadiusSeed { button: Some(crate::scale::Radius::Full.px()), ..RadiusSeed::default() })),
            ShapeValue::Radius(Some(RadiusSeed::default())),
            ShapeValue::RadiusOffset(None),
            ShapeValue::RadiusOffset(Some(RadiusOffset::default())),
            ShapeValue::RadiusOffset(Some(RadiusOffset { control: Some(1.5), surface: None, window: Some(-2.0), panel: None })),
            ShapeValue::Edge(None),
            ShapeValue::Edge(Some(EdgeSeed::Flat)),
            ShapeValue::Edge(Some(EdgeSeed::Bevel { width: 2.0 })),
            ShapeValue::Knob(None),
            ShapeValue::Knob(Some(KnobShape::Round)),
            ShapeValue::Knob(Some(KnobShape::Tab)),
            ShapeValue::Wells(None),
            ShapeValue::Wells(Some(WellShape::Square)),
            ShapeValue::Wells(Some(WellShape::Round)),
            ShapeValue::FieldLine(None),
            ShapeValue::FieldLine(Some(false)),
            ShapeValue::FieldLine(Some(true)),
        ];
        for v in values {
            let field: ShapeField = v.field();
            assert_eq!(shape_value(field, &shape_json(field, &v)).unwrap(), v, "{v:?}");
        }
    }
}
