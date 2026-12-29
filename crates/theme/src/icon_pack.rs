//! Icon pack files: schema `craft-icon-pack`, version 1. A pack is a set of SVG drawings keyed by icon id, which a
//! theme names with `icon_pack`. [`parse`] reads and validates one, [`fn@write`] produces the stable text form, and
//! [`to_file`] wraps an [`IconPackDef`] that has no file.
//!
//! The drawings are kept as text: they are checked as SVG when the run-time pack is built, where a drawing that fails
//! falls back to the default icon. Like [`format`](crate::format), this module does no I/O.

use std::{collections::BTreeMap, sync::Arc};

use serde_json::{Map, Value};

use crate::IconPackId;
use crate::format::{ErrorKind, FormatError, FormatErrors, Parser, check_header, emit, number, read_object};

/// The `schema` value of an icon pack file.
pub const SCHEMA: &str = "craft-icon-pack";
/// The pack file format this crate reads and writes.
pub const SCHEMA_VERSION: u64 = 1;
/// Larger pack files are refused without being parsed.
pub const MAX_PACK_BYTES: usize = 4 * 1024 * 1024;
/// The most bytes one drawing may have.
pub const MAX_DRAWING_BYTES: usize = 64 * 1024;
/// The longest icon id.
const MAX_ICON_KEY: usize = 64;

/// What a key of `icons` must be.
const ICON_KEY: &str = "an icon id: 1 to 64 of a-z, 0-9, '_' or '-', starting with a-z or 0-9";
/// What a drawing must be.
const DRAWING: &str = "SVG text of at most 65536 bytes";
const STROKE_WIDTH: &str = "a number above 0";
const BASE: &str = "a built-in icon set id (craft.<set>)";

/// Top-level keys in the order a file lists them; other keys follow, sorted.
const TOP_ORDER: [&str; 8] = ["schema", "schema_version", "id", "name", "version", "base", "stroke_width", "icons"];

/// A pack: its identity and its drawings.
#[derive(Clone, Debug, PartialEq, craft_ui_macros::PlainData)]
pub struct IconPackDef {
    /// The pack's id, which is also its library file name. Never a built-in `craft.` id.
    pub id: IconPackId,
    /// The display name.
    pub name: String,
    /// The author's revision of the pack.
    pub version: u32,
    /// The built-in set (a `craft.` id) the icons the pack does not draw fall back to; none, or an id no build has,
    /// falls back to the default set. Never a library pack: packs do not chain.
    pub base: Option<IconPackId>,
    /// The drawings' own stroke width in view-box units. Set, every `stroke-width` is scaled to the theme's icon
    /// stroke, as the stroke sets are; `None` draws them as drawn.
    pub stroke_width: Option<f32>,
    /// SVG text by icon id: catalog names (`chevron_right`) and app icon names (`arrow-left-right`). Ids no catalog or
    /// running app has are kept.
    pub icons: BTreeMap<String, Arc<str>>,
}

/// A parsed pack file: the pack and the JSON it came from, so that [`fn@write`] keeps unknown keys.
#[derive(Clone, Debug, PartialEq, craft_ui_macros::PlainData)]
pub struct IconPackFile {
    /// The pack. [`fn@write`] refuses one that [`IconPackDef::validate`] rejects.
    pub pack: IconPackDef,
    #[plain_data(assume = "serde_json values: plain data with no interior mutability")]
    raw: Map<String, Value>,
}

/// Whether `key` has the form of an icon id: `[a-z0-9][a-z0-9_-]{0,63}`.
pub fn is_icon_key(key: &str) -> bool {
    let mut bytes = key.bytes();
    let first = bytes.next().is_some_and(|b| b.is_ascii_lowercase() || b.is_ascii_digit());
    first && key.len() <= MAX_ICON_KEY && bytes.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
}

/// A pack file for `pack`, as if it had been parsed from the file [`fn@write`] produces. Fails when
/// [`IconPackDef::validate`] does.
pub fn to_file(pack: &IconPackDef) -> Result<IconPackFile, FormatErrors> {
    pack.validate()?;
    Ok(IconPackFile { pack: pack.clone(), raw: Map::new() })
}

/// Parses and validates a pack file. Unknown top-level keys are kept for [`fn@write`]. Every field error is
/// reported, not only the first.
pub fn parse(bytes: &[u8]) -> Result<IconPackFile, FormatErrors> {
    from_object(read_object(bytes, SCHEMA, SCHEMA_VERSION, MAX_PACK_BYTES)?)
}

/// A pack file nested inside another file (a theme file's `embedded`): the same checks as [`parse`], the size limit
/// applied to the text [`fn@write`] gives.
pub(crate) fn parse_value(raw: Map<String, Value>) -> Result<IconPackFile, FormatErrors> {
    check_header(&raw, SCHEMA, SCHEMA_VERSION)?;
    let file = from_object(raw)?;
    write(&file)?;
    Ok(file)
}

fn from_object(raw: Map<String, Value>) -> Result<IconPackFile, FormatErrors> {
    let mut p = Parser::new();
    let id = p.id(&raw, IconPackId::parse_user);
    let name = p.name(&raw);
    let version = p.version(&raw);
    let base = p.at("base", |p| match raw.get("base") {
        None | Some(Value::Null) => None,
        Some(v) => match v.as_str().and_then(|text| IconPackId::parse(text).ok()).filter(IconPackId::is_builtin) {
            Some(base) => Some(base),
            None => {
                p.fail(ErrorKind::BadValue { expected: BASE });
                None
            }
        },
    });
    let stroke_width = p.at("stroke_width", |p| match raw.get("stroke_width") {
        None | Some(Value::Null) => None,
        Some(v) => match v.as_f64().map(|w| w as f32).filter(|w| w.is_finite() && *w > 0.0) {
            Some(w) => Some(w),
            None => {
                p.fail(ErrorKind::BadValue { expected: STROKE_WIDTH });
                None
            }
        },
    });
    let icons = p.at("icons", |p| match raw.get("icons") {
        None | Some(Value::Null) => {
            p.fail(ErrorKind::Missing);
            None
        }
        Some(Value::Object(icons)) => Some(drawings(p, icons)),
        Some(_) => {
            p.fail(ErrorKind::WrongType { expected: "an object" });
            None
        }
    });
    match (id, icons) {
        (Some(id), Some(icons)) if p.errors.is_empty() => {
            let name = name.unwrap_or_else(|| id.as_str().to_owned());
            Ok(IconPackFile { pack: IconPackDef { id, name, version, base, stroke_width, icons }, raw })
        }
        _ => Err(FormatErrors(p.errors)),
    }
}

fn drawings(p: &mut Parser, icons: &Map<String, Value>) -> BTreeMap<String, Arc<str>> {
    let mut out = BTreeMap::new();
    for (key, value) in icons {
        p.at(key, |p| {
            if !is_icon_key(key) {
                p.fail(ErrorKind::BadValue { expected: ICON_KEY });
                return;
            }
            match value {
                Value::String(svg) if svg.len() <= MAX_DRAWING_BYTES => {
                    out.insert(key.clone(), Arc::from(svg.as_str()));
                }
                Value::String(_) => p.fail(ErrorKind::BadValue { expected: DRAWING }),
                _ => p.fail(ErrorKind::WrongType { expected: "SVG text" }),
            }
        });
    }
    out
}

impl IconPackDef {
    /// Checks the pack against what [`parse`] accepts: a user id, a stroke width above 0, icon ids as keys and
    /// drawings within [`MAX_DRAWING_BYTES`]. The file size is checked by [`fn@write`].
    pub fn validate(&self) -> Result<(), FormatErrors> {
        let mut errors = Vec::new();
        let at = |path: &[&str], kind| FormatError { path: path.iter().map(|s| (*s).to_owned()).collect(), kind };
        if let Err(e) = IconPackId::parse_user(self.id.as_str()) {
            errors.push(at(&["id"], ErrorKind::BadId(e)));
        }
        if self.base.as_ref().is_some_and(|base| !base.is_builtin()) {
            errors.push(at(&["base"], ErrorKind::BadValue { expected: BASE }));
        }
        if self.stroke_width.is_some_and(|w| !(w.is_finite() && w > 0.0)) {
            errors.push(at(&["stroke_width"], ErrorKind::BadValue { expected: STROKE_WIDTH }));
        }
        for (key, svg) in &self.icons {
            if !is_icon_key(key) {
                errors.push(at(&["icons", key], ErrorKind::BadValue { expected: ICON_KEY }));
            } else if svg.len() > MAX_DRAWING_BYTES {
                errors.push(at(&["icons", key], ErrorKind::BadValue { expected: DRAWING }));
            }
        }
        if errors.is_empty() { Ok(()) } else { Err(FormatErrors(errors)) }
    }
}

/// One edit of a pack's drawings or stroke width: the edits a theme editor makes, each one undo step.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum PackEdit {
    /// Draws icon `name` with `svg`, replacing any drawing it had.
    SetIcon {
        /// The icon id.
        name: String,
        /// The SVG text.
        svg: Arc<str>,
    },
    /// Removes the drawing of icon `name`, so the icon falls back.
    RemoveIcon {
        /// The icon id.
        name: String,
    },
    /// Sets the drawings' own stroke width; `None` draws them as drawn.
    StrokeWidth(Option<f32>),
    /// Sets the built-in set that draws the icons the pack has no drawing of; `None` takes the suite's default set.
    Base(Option<IconPackId>),
}

/// `pack` with `edit` made. Fails with [`IconPackDef::validate`]'s errors when the result is not a valid pack: a bad
/// icon id, a drawing over [`MAX_DRAWING_BYTES`], a stroke width that is not above 0.
pub fn apply(pack: &IconPackDef, edit: &PackEdit) -> Result<IconPackDef, FormatErrors> {
    let mut after = pack.clone();
    match edit {
        PackEdit::SetIcon { name, svg } => {
            after.icons.insert(name.clone(), Arc::clone(svg));
        }
        PackEdit::RemoveIcon { name } => {
            after.icons.remove(name);
        }
        PackEdit::StrokeWidth(width) => after.stroke_width = *width,
        PackEdit::Base(base) => after.base.clone_from(base),
    }
    after.validate()?;
    Ok(after)
}

/// One difference between two versions of a pack.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum PackChange {
    /// The built-in set behind the pack differs.
    Base {
        /// The set before.
        saved: Option<IconPackId>,
        /// The set after.
        draft: Option<IconPackId>,
    },
    /// The stroke width differs.
    StrokeWidth {
        /// The value before.
        saved: Option<f32>,
        /// The value after.
        draft: Option<f32>,
    },
    /// The drawing of an icon differs: added, replaced or removed.
    Icon {
        /// The icon id.
        name: String,
        /// The drawing before; none when the icon fell back.
        saved: Option<Arc<str>>,
        /// The drawing after; none when the icon falls back.
        draft: Option<Arc<str>>,
    },
}

impl PackChange {
    /// The edit that sets this difference back to the saved value.
    pub fn revert(&self) -> PackEdit {
        match self {
            PackChange::Base { saved, .. } => PackEdit::Base(saved.clone()),
            PackChange::StrokeWidth { saved, .. } => PackEdit::StrokeWidth(*saved),
            PackChange::Icon { name, saved: Some(svg), .. } => PackEdit::SetIcon { name: name.clone(), svg: Arc::clone(svg) },
            PackChange::Icon { name, saved: None, .. } => PackEdit::RemoveIcon { name: name.clone() },
        }
    }
}

/// The differences from `saved` to `draft`: the base set and the stroke width first, then the icons by id.
pub fn diff(saved: &IconPackDef, draft: &IconPackDef) -> Vec<PackChange> {
    let mut out = Vec::new();
    if saved.base != draft.base {
        out.push(PackChange::Base { saved: saved.base.clone(), draft: draft.base.clone() });
    }
    if saved.stroke_width != draft.stroke_width {
        out.push(PackChange::StrokeWidth { saved: saved.stroke_width, draft: draft.stroke_width });
    }
    let names: std::collections::BTreeSet<&String> = saved.icons.keys().chain(draft.icons.keys()).collect();
    for name in names {
        let (before, after) = (saved.icons.get(name), draft.icons.get(name));
        if before != after {
            out.push(PackChange::Icon { name: name.clone(), saved: before.cloned(), draft: after.cloned() });
        }
    }
    out
}

/// The file's JSON: known values from `file.pack`, unknown top-level keys from the file that was parsed.
pub(crate) fn to_value(file: &IconPackFile) -> Result<Value, FormatErrors> {
    let pack = &file.pack;
    pack.validate()?;
    let mut raw = file.raw.clone();
    raw.insert("schema".to_owned(), SCHEMA.into());
    raw.insert("schema_version".to_owned(), SCHEMA_VERSION.into());
    raw.insert("id".to_owned(), pack.id.as_str().into());
    raw.insert("name".to_owned(), pack.name.as_str().into());
    raw.insert("version".to_owned(), pack.version.into());
    match &pack.base {
        Some(base) => raw.insert("base".to_owned(), base.as_str().into()),
        None => raw.remove("base"),
    };
    match pack.stroke_width {
        Some(w) => raw.insert("stroke_width".to_owned(), number(w)),
        None => raw.remove("stroke_width"),
    };
    let icons = pack.icons.iter().map(|(key, svg)| (key.clone(), Value::String(svg.to_string()))).collect();
    raw.insert("icons".to_owned(), Value::Object(icons));
    Ok(Value::Object(raw))
}

/// The file as pretty-printed JSON ending in a newline. Known values come from `file.pack`; unknown top-level keys
/// come from the file that was parsed. Fails with [`IconPackDef::validate`]'s errors, or when the text would be over
/// [`MAX_PACK_BYTES`], so the text always parses.
pub fn write(file: &IconPackFile) -> Result<String, FormatErrors> {
    let value = to_value(file)?;
    let mut out = String::new();
    emit(&value, 0, Some(&TOP_ORDER), &mut out);
    out.push('\n');
    if out.len() > MAX_PACK_BYTES {
        return Err(FormatErrors(vec![FormatError { path: Vec::new(), kind: ErrorKind::TooLarge { len: out.len(), limit: MAX_PACK_BYTES } }]));
    }
    Ok(out)
}
