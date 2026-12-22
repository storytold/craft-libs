#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

//! Read the editable default layer of a [UFO 3](https://unifiedfontobject.org/versions/ufo3/) font source.
//! The caller supplies package files or a UFOZ archive. The reader never extracts files, installs
//! fonts, or compiles OpenType features. Coordinates and component transforms remain in font units.

#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct ReadmeExamples;

use craft_plist::Value;
use std::collections::{BTreeMap, BTreeSet, VecDeque};

mod glif;
pub use glif::{Anchor, Component, Contour, Glyph, OutlineElement, Point, PointKind};

#[cfg(test)]
mod tests;

/// Input and retained-data limits. All limits apply to both storage formats where relevant.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// Compressed UFOZ input bytes.
    pub max_archive_bytes: usize,
    /// Entries declared in a ZIP directory.
    pub max_archive_entries: u64,
    /// Bytes of one source file after decompression. The text of a UTF-16 file can take up to half
    /// as many bytes again once it is converted to UTF-8.
    pub max_file_bytes: usize,
    /// Total bytes of source files read by one import.
    pub max_total_bytes: usize,
    /// Glyph names in the default layer.
    pub max_glyphs: usize,
    /// Points retained across all glyph contours before component expansion.
    pub max_points: usize,
    /// Component references retained across all glyphs before expansion.
    pub max_components: usize,
    /// Maximum component-reference chain length.
    pub max_component_depth: usize,
    /// Total contour points that would be produced by expanding every glyph.
    pub max_expanded_points: usize,
    /// Total component references encountered by expanding every glyph, even empty ones.
    pub max_expanded_components: usize,
    /// Stored kerning records, before applying groups and exceptions.
    pub max_kerning_pairs: usize,
    /// UTF-8 bytes of a source name or individual path component.
    pub max_name_bytes: usize,
    /// UTF-8 bytes of a complete archive entry path.
    pub max_path_bytes: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_archive_bytes: 128 << 20,
            max_archive_entries: 16_384,
            max_file_bytes: 8 << 20,
            max_total_bytes: 128 << 20,
            max_glyphs: 8_192,
            max_points: 1_000_000,
            max_components: 100_000,
            max_component_depth: 64,
            max_expanded_points: 2_000_000,
            max_expanded_components: 1_000_000,
            max_kerning_pairs: 65_536,
            max_name_bytes: 1_024,
            max_path_bytes: 4_096,
        }
    }
}

/// The data retained from a UFO's default layer. Glyph and group references keep their source
/// names. Additional layer names are reported so callers can disclose their omission.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct FontSource {
    pub font_info: BTreeMap<String, Value>,
    pub glyphs: BTreeMap<String, Glyph>,
    pub groups: BTreeMap<String, Vec<String>>,
    pub kerning: BTreeMap<String, BTreeMap<String, f64>>,
    pub features: Option<String>,
    pub lib: BTreeMap<String, Value>,
    pub default_layer: String,
    pub other_layers: Vec<String>,
}

/// Why a source cannot be read. No partial source is returned on an error.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    #[error("missing UFO file: {0}")]
    Missing(String),
    #[error("malformed UFO: {0}")]
    Malformed(String),
    #[error("unsupported UFO: {0}")]
    Unsupported(String),
    #[error("UFO resource limit: {0}")]
    Limit(&'static str),
    #[error("UFO file read failed: {0}")]
    Read(String),
    #[error(transparent)]
    Zip(#[from] craft_zip::Error),
    #[error(transparent)]
    Plist(#[from] craft_plist::FormatError),
    #[error(transparent)]
    Xml(#[from] craft_xml::Error),
}

/// Read a UFOZ held in memory, without extraction. The enclosing directory's name is arbitrary.
pub fn read_ufoz(bytes: &[u8], limits: Limits) -> Result<FontSource, Error> {
    if bytes.len() > limits.max_archive_bytes {
        return Err(Error::Limit("archive bytes"));
    }
    let mut archive = craft_zip::Archive::open(
        bytes,
        craft_zip::Limits { max_entries: limits.max_archive_entries, max_total_bytes: limits.max_total_bytes as u64 },
    )?;
    if archive.has_duplicate_names() || archive.has_traversal_component() || archive.has_overlapping_files()? {
        return Err(Error::Malformed("ambiguous archive entries".into()));
    }
    // Reject names that the shared ZIP reader cannot decode or validate before examining the root.
    if archive.names().count() != archive.len() {
        return Err(Error::Malformed("invalid archive entry name".into()));
    }
    let mut root = None;
    // One case-folded index detects ambiguous on-disk spellings and lets reads use the original
    // filename and entry index, including names decoded from a legacy ZIP encoding.
    let mut entries = BTreeMap::new();
    for index in 0..archive.len() {
        let name = archive.entry_name(index)?.ok_or_else(|| Error::Malformed("invalid archive entry name".into()))?;
        if archive.entry_is_symlink(index)? != Some(false) {
            return Err(Error::Malformed("symbolic link in UFO archive".into()));
        }
        if name.len() > limits.max_path_bytes {
            return Err(Error::Limit("archive path bytes"));
        }
        let name = name.strip_suffix('/').unwrap_or(&name);
        for part in name.split('/') {
            component(part, limits)?;
        }
        let (top, relative) = name.split_once('/').unwrap_or((name, ""));
        let is_dir = archive.entry_is_dir(index)? == Some(true);
        if root.as_ref().is_some_and(|root: &String| root != top) || (relative.is_empty() && !is_dir) {
            return Err(Error::Malformed("UFO files must share one enclosing directory".into()));
        }
        root.get_or_insert_with(|| top.to_owned());
        let file = (!is_dir).then_some(index);
        if entries.insert(archive_key(name), (name.to_owned(), file)).is_some() {
            return Err(Error::Malformed("ambiguous archive entry spelling".into()));
        }
    }
    // The key order puts everything inside a directory next to each other, after the directory's own
    // entry, so comparing neighbors finds every conflict in time linear in the length of the names.
    for ((before_key, (before, file)), (key, (name, _))) in entries.iter().zip(entries.iter().skip(1)) {
        if file.is_some() && key.strip_prefix(before_key.as_str()).is_some_and(|rest| rest.starts_with('\0')) {
            return Err(Error::Malformed("archive file is also a directory".into()));
        }
        let shared = before_key.split('\0').zip(key.split('\0')).take_while(|(before, part)| before == part).count();
        if before.split('/').zip(name.split('/')).take(shared).any(|(before, part)| before != part) {
            return Err(Error::Malformed("ambiguous archive directory spelling".into()));
        }
    }
    let root = root.ok_or_else(|| Error::Malformed("empty UFO archive".into()))?;
    read_package(
        |name, max| {
            let name = format!("{root}/{name}");
            let Some((_, Some(index))) = entries.get(&archive_key(&name)).filter(|(stored, _)| stored == &name) else {
                return Ok(None);
            };
            archive.read_index(*index, max as u64).map_err(Error::from)
        },
        limits,
    )
}

/// Read package-relative files supplied by the caller. Each requested name consists of validated
/// components, and `max` is the remaining per-file and total byte allowance. A file-system caller
/// must confine reads to regular files inside the selected package. UFO 3 allows glyph filenames
/// that an operating system reserves, such as `CON.glif` on Windows, so they reach the callback too.
/// The same callback works for a browser directory upload or an in-memory collection of files.
pub fn read_package(read: impl FnMut(&str, usize) -> Result<Option<Vec<u8>>, Error>, limits: Limits) -> Result<FontSource, Error> {
    let mut files = Files { read, limits, remaining: limits.max_total_bytes };
    let meta = files.required_dict("metainfo.plist")?;
    if meta.get("formatVersion").and_then(Value::as_int) != Some(3) {
        return Err(Error::Unsupported("only UFO 3 sources are supported".into()));
    }
    if meta.get("formatVersionMinor").is_some_and(|minor| minor.as_int().is_none_or(|minor| minor < 0)) {
        return Err(Error::Malformed("formatVersionMinor must be a non-negative integer".into()));
    }
    let layers = files.required("layercontents.plist")?;
    let (default_layer, other_layers) = default_layer(&parse_plist(&layers, limits)?, limits)?;
    let contents = files.required_dict("glyphs/contents.plist")?;
    if contents.len() > limits.max_glyphs {
        return Err(Error::Limit("glyph count"));
    }
    let mut filenames = BTreeSet::new();
    for (name, file) in &contents {
        text_name(name, limits)?;
        let file = file.as_str().ok_or_else(|| Error::Malformed("glyph filename must be a string".into()))?;
        component(file, limits)?;
        if file.rsplit_once('.').is_none_or(|(_, ext)| !ext.eq_ignore_ascii_case("glif")) || !filenames.insert(fold_name(file)) {
            return Err(Error::Malformed("invalid or repeated glyph filename".into()));
        }
    }
    let mut glyphs = BTreeMap::new();
    let mut budget = glif::Budget { points: limits.max_points, components: limits.max_components };
    for (name, value) in contents {
        let filename = value.as_str().ok_or_else(|| Error::Malformed("glyph filename must be a string".into()))?;
        let glyph = glif::read(&files.required(&format!("glyphs/{filename}"))?, limits, &mut budget)?;
        glyphs.insert(name, glyph);
    }
    validate_components(&glyphs, limits)?;
    let font_info = files.optional_dict("fontinfo.plist")?;
    if let Some(upem) = font_info.get("unitsPerEm")
        && number(upem).is_none_or(|n| n <= 0.0)
    {
        return Err(Error::Malformed("unitsPerEm must be positive".into()));
    }
    let groups = read_groups(files.optional_dict("groups.plist")?, limits)?;
    let kerning = read_kerning(files.optional_dict("kerning.plist")?, limits)?;
    let features = files
        .optional("features.fea")?
        .map(|bytes| String::from_utf8(bytes).map_err(|_| Error::Malformed("features.fea is not UTF-8".into())))
        .transpose()?;
    let lib = files.optional_dict("lib.plist")?;
    Ok(FontSource { font_info, glyphs, groups, kerning, features, lib, default_layer, other_layers })
}

struct Files<F> {
    read: F,
    limits: Limits,
    remaining: usize,
}

impl<F: FnMut(&str, usize) -> Result<Option<Vec<u8>>, Error>> Files<F> {
    fn optional(&mut self, name: &str) -> Result<Option<Vec<u8>>, Error> {
        let max = self.remaining.min(self.limits.max_file_bytes);
        let bytes = (self.read)(name, max)?;
        if let Some(bytes) = &bytes {
            if bytes.len() > max {
                return Err(Error::Limit("file or total bytes"));
            }
            self.remaining -= bytes.len();
        }
        Ok(bytes)
    }

    fn required(&mut self, name: &str) -> Result<Vec<u8>, Error> {
        self.optional(name)?.ok_or_else(|| Error::Missing(name.into()))
    }

    fn required_dict(&mut self, name: &str) -> Result<BTreeMap<String, Value>, Error> {
        let bytes = self.required(name)?;
        dictionary(parse_plist(&bytes, self.limits)?)
    }

    fn optional_dict(&mut self, name: &str) -> Result<BTreeMap<String, Value>, Error> {
        self.optional(name)?.map(|bytes| dictionary(parse_plist(&bytes, self.limits)?)).transpose().map(Option::unwrap_or_default)
    }
}

/// Parse a property list from a file that was already checked against `max_file_bytes`. UTF-16 text
/// grows by at most half when it is converted to UTF-8, so the converted text has its own allowance.
fn parse_plist(bytes: &[u8], limits: Limits) -> Result<Value, Error> {
    let max = limits.max_file_bytes.saturating_add(limits.max_file_bytes / 2);
    let plist = craft_plist::Limits { max_input_bytes: max, max_expanded_bytes: max, ..Default::default() };
    Ok(craft_plist::parse_xml_with_limits(bytes, plist)?)
}

fn dictionary(value: Value) -> Result<BTreeMap<String, Value>, Error> {
    let Value::Dict(entries) = value else { return Err(Error::Malformed("expected a property-list dictionary".into())) };
    let mut map = BTreeMap::new();
    for (key, value) in entries {
        if map.insert(key, value).is_some() {
            return Err(Error::Malformed("duplicate property-list key".into()));
        }
    }
    Ok(map)
}

fn text_name(name: &str, limits: Limits) -> Result<(), Error> {
    if name.len() > limits.max_name_bytes {
        return Err(Error::Limit("name bytes"));
    }
    if name.is_empty() || name.chars().any(char::is_control) {
        return Err(Error::Malformed("empty or invalid name".into()));
    }
    Ok(())
}

/// UFO filenames are case insensitive, without changing the spelling used to read source files.
fn fold_name(name: &str) -> String {
    if name.is_ascii() { name.to_ascii_lowercase() } else { caseless::default_case_fold_str(name) }
}

/// The case-folded form of an archive path. A NUL, which no path component contains, separates the
/// components, so the contents of `a` sort before `a-b` and directly after `a` itself.
fn archive_key(name: &str) -> String {
    fold_name(name).replace('/', "\0")
}

fn component(name: &str, limits: Limits) -> Result<(), Error> {
    text_name(name, limits)?;
    if matches!(name, "." | "..") || name.contains(['/', '\\', ':']) || name.ends_with(['.', ' ']) {
        return Err(Error::Malformed("invalid package path component".into()));
    }
    Ok(())
}

fn number(value: &Value) -> Option<f64> {
    let value = match value {
        Value::Integer(value) => *value as f64,
        Value::Real(value) => *value,
        _ => return None,
    };
    value.is_finite().then_some(value)
}

fn default_layer(value: &Value, limits: Limits) -> Result<(String, Vec<String>), Error> {
    let entries = value.as_array().ok_or_else(|| Error::Malformed("layercontents.plist must be an array".into()))?;
    let mut names = BTreeSet::new();
    let mut directories = BTreeSet::new();
    let mut default = None;
    let mut others = Vec::new();
    for layer in entries {
        let Some([name, directory]) = layer.as_array() else { return Err(Error::Malformed("invalid layer entry".into())) };
        let name = name.as_str().ok_or_else(|| Error::Malformed("layer name must be a string".into()))?;
        let directory = directory.as_str().ok_or_else(|| Error::Malformed("layer directory must be a string".into()))?;
        text_name(name, limits)?;
        component(directory, limits)?;
        if !names.insert(name) || !directories.insert(fold_name(directory)) {
            return Err(Error::Malformed("duplicate layer name or directory".into()));
        }
        if directory == "glyphs" {
            default = Some(name.to_owned());
        } else {
            if name == "public.default" || directory.strip_prefix("glyphs.").is_none_or(str::is_empty) {
                return Err(Error::Malformed("invalid non-default glyph layer".into()));
            }
            others.push(name.to_owned());
        }
    }
    Ok((default.ok_or_else(|| Error::Malformed("missing default glyph layer".into()))?, others))
}

fn read_groups(groups: BTreeMap<String, Value>, limits: Limits) -> Result<BTreeMap<String, Vec<String>>, Error> {
    groups
        .into_iter()
        .map(|(name, value)| {
            text_name(&name, limits)?;
            let Value::Array(members) = value else { return Err(Error::Malformed("group members must be an array".into())) };
            let members = members
                .into_iter()
                .map(|value| {
                    let Value::String(member) = value else { return Err(Error::Malformed("group member must be a string".into())) };
                    text_name(&member, limits)?;
                    Ok(member)
                })
                .collect::<Result<_, Error>>()?;
            Ok((name, members))
        })
        .collect()
}

fn read_kerning(kerning: BTreeMap<String, Value>, limits: Limits) -> Result<BTreeMap<String, BTreeMap<String, f64>>, Error> {
    let mut remaining = limits.max_kerning_pairs;
    kerning
        .into_iter()
        .map(|(first, value)| {
            text_name(&first, limits)?;
            let pairs = dictionary(value)?;
            remaining = remaining.checked_sub(pairs.len()).ok_or(Error::Limit("kerning pairs"))?;
            let pairs = pairs
                .into_iter()
                .map(|(second, value)| {
                    text_name(&second, limits)?;
                    Ok((second, number(&value).ok_or_else(|| Error::Malformed("kerning value must be finite".into()))?))
                })
                .collect::<Result<_, Error>>()?;
            Ok((first, pairs))
        })
        .collect()
}

/// Check the component graph in dependency order without recursion or materializing expanded
/// outlines. Repeated components each count toward the expansion budget.
fn validate_components(glyphs: &BTreeMap<String, Glyph>, limits: Limits) -> Result<(), Error> {
    struct Count {
        pending: usize,
        points: usize,
        components: usize,
        depth: usize,
    }
    let mut counts = BTreeMap::new();
    let mut parents: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    let mut ready = VecDeque::new();
    for (name, glyph) in glyphs {
        let mut points = 0usize;
        let mut pending = 0usize;
        for part in &glyph.outline {
            match part {
                OutlineElement::Contour(contour) => points = points.saturating_add(contour.points.len()),
                OutlineElement::Component(component) => {
                    if !glyphs.contains_key(&component.base) {
                        return Err(Error::Malformed(format!("missing component base in glyph {name}")));
                    }
                    parents.entry(&component.base).or_default().push(name);
                    pending += 1;
                }
            }
        }
        if pending == 0 {
            ready.push_back(name.as_str());
        }
        counts.insert(name.as_str(), Count { pending, points, components: pending, depth: 0 });
    }
    let mut visited = 0;
    let mut total = 0usize;
    let mut total_components = 0usize;
    while let Some(name) = ready.pop_front() {
        let Some(count) = counts.get(name) else { return Err(Error::Malformed("invalid component graph".into())) };
        let (points, components, depth) = (count.points, count.components, count.depth);
        total = total.checked_add(points).ok_or(Error::Limit("expanded component points"))?;
        total_components = total_components.checked_add(components).ok_or(Error::Limit("expanded components"))?;
        if total > limits.max_expanded_points || total_components > limits.max_expanded_components || depth > limits.max_component_depth {
            return Err(Error::Limit("expanded component points, count or depth"));
        }
        visited += 1;
        for parent in parents.get(name).into_iter().flatten() {
            let Some(count) = counts.get_mut(parent) else { return Err(Error::Malformed("invalid component graph".into())) };
            count.pending -= 1;
            count.points = count.points.checked_add(points).ok_or(Error::Limit("expanded component points"))?;
            count.components = count.components.checked_add(components).ok_or(Error::Limit("expanded components"))?;
            count.depth = count.depth.max(depth + 1);
            if count.points > limits.max_expanded_points
                || count.components > limits.max_expanded_components
                || count.depth > limits.max_component_depth
            {
                return Err(Error::Limit("expanded component points, count or depth"));
            }
            if count.pending == 0 {
                ready.push_back(parent);
            }
        }
    }
    if visited != glyphs.len() {
        return Err(Error::Malformed("cyclic glyph components".into()));
    }
    Ok(())
}
