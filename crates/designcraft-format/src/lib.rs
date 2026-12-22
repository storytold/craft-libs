//! Versioned JSON and bundle codec for DesignCraft's native document format.
//!
//! The application owns its document model. This crate owns the on-disk schema version,
//! serialization, legacy JSON upgrades, version inference and the shared ZIP envelope.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

use std::collections::{HashMap, HashSet};
use std::io::{Cursor, Read, Seek, Write};

pub use craft_document_bundle::Asset;
use craft_document_bundle::Spec;
use serde::{Serialize, de::DeserializeOwned};
use serde_json::Value;

pub const MIME: &str = "application/vnd.designcraft+zip";
pub const VERSION: u32 = 6;
pub const EXTENSION: &str = "designcraft";
pub const PREVIEW: &str = "preview.png";
pub const PROXIES_DIRECTORY: &str = "proxies";
pub const MAX_PREVIEW_BYTES: u64 = 4 << 20;

const BUNDLE: Spec<'static> = Spec {
    mimetype_entry: "mimetype",
    mimetype: MIME,
    metadata_entry: "meta.json",
    document_entry: "document.json",
    preview_entry: PREVIEW,
    assets_directory: "assets",
    proxies_directory: PROXIES_DIRECTORY,
    format_name: "designcraft",
    legacy_assets_field: Some("assetData"),
};

/// The top-level document key that lists the [`Feature`]s a version 6 file needs.
const REQUIRED_FEATURES: &str = "requiredFeatures";

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("not a DesignCraft document: {0}")]
    NotOurs(String),
    #[error("document is from a newer DesignCraft (format {0}); please update")]
    TooNew(u64),
    #[error("{0}")]
    Io(String),
    #[error("document cannot be saved: {0}")]
    Unsaveable(String),
}

impl From<craft_document_bundle::Error> for Error {
    fn from(error: craft_document_bundle::Error) -> Self {
        match error {
            craft_document_bundle::Error::TooNew(version) => Error::TooNew(version),
            craft_document_bundle::Error::NotBundle(message) => Error::NotOurs(message),
            craft_document_bundle::Error::Read(message) | craft_document_bundle::Error::Write(message) => Error::Io(message),
        }
    }
}

/// A decoded native document and the separately stored embedded assets.
#[derive(Clone, Debug, PartialEq)]
pub struct Loaded<T> {
    pub document: T,
    pub assets: Vec<(String, Vec<u8>)>,
    /// Proxy previews (JPEG or PNG bytes) of linked assets, keyed by asset id.
    pub proxies: Vec<(String, Vec<u8>)>,
}

/// A document feature that a reader without it would refuse as damaged, or drop or print wrongly
/// without saying so.
///
/// A document that uses any of them is written as version 6 with the list of those it uses, and
/// [`load_supporting`] opens it only for a caller that supports every one. An application can
/// therefore take a new version of this crate before it reads the features the crate knows, and
/// adds each feature to its list in the change that makes it readable.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Feature {
    /// A colour stored as Lab: `{"model": "lab", "l", "a", "b"}`.
    LabColor,
    /// A swatch with a `mixed` ink recipe, or a mixed ink group.
    MixedInk,
    /// An above-line anchored object aligned to the spine or as the text.
    AnchoredAlignment,
    /// An anchored object whose position is locked.
    AnchoredPositionLock,
    /// A radio button form field.
    RadioButton,
    /// A structure element that holds text of its own.
    StructureText,
    /// A data merge placeholder on an object anchored in text.
    AnchoredPlaceholder,
    /// An endnote with a number of its own.
    FixedEndnoteNumber,
    /// Endnote numbering that is not continuous, or endnote frames per story.
    EndnotesByStory,
    /// Endnotes numbered and collected by a book.
    BookEndnotes,
    /// A cross-reference format with a character style.
    CrossReferenceStyle,
    /// A nested or line style list that repeats.
    RepeatedNestedStyle,
    /// First baselines placed by the metrics of early versions, for the whole document.
    LegacyFirstBaseline,
}

impl Feature {
    pub const ALL: &'static [Feature] = &[
        Feature::LabColor,
        Feature::MixedInk,
        Feature::AnchoredAlignment,
        Feature::AnchoredPositionLock,
        Feature::RadioButton,
        Feature::StructureText,
        Feature::AnchoredPlaceholder,
        Feature::FixedEndnoteNumber,
        Feature::EndnotesByStory,
        Feature::BookEndnotes,
        Feature::CrossReferenceStyle,
        Feature::RepeatedNestedStyle,
        Feature::LegacyFirstBaseline,
    ];

    /// The name stored in the file.
    pub fn name(self) -> &'static str {
        match self {
            Feature::LabColor => "labColor",
            Feature::MixedInk => "mixedInk",
            Feature::AnchoredAlignment => "anchoredAlignment",
            Feature::AnchoredPositionLock => "anchoredPositionLock",
            Feature::RadioButton => "radioButton",
            Feature::StructureText => "structureText",
            Feature::AnchoredPlaceholder => "anchoredPlaceholder",
            Feature::FixedEndnoteNumber => "fixedEndnoteNumber",
            Feature::EndnotesByStory => "endnotesByStory",
            Feature::BookEndnotes => "bookEndnotes",
            Feature::CrossReferenceStyle => "crossReferenceStyle",
            Feature::RepeatedNestedStyle => "repeatedNestedStyle",
            Feature::LegacyFirstBaseline => "legacyFirstBaseline",
        }
    }
}

/// The reader capability required by `document`, inferred from its neutral JSON schema and
/// embedded assets. Traversal beyond 64 levels conservatively requires version 4. A linked
/// asset (`/assets/<id>/storage == "linked"`) requires version 5, and any [`Feature`] version 6.
pub fn required_version(document: &Value, assets: &[Asset<'_>]) -> u32 {
    version_with(&required_features(document), document, assets)
}

fn version_with(features: &[Feature], document: &Value, assets: &[Asset<'_>]) -> u32 {
    if !features.is_empty() {
        return 6;
    }
    if has_linked_asset(document) {
        return 5;
    }
    if has_version_four_feature(document) {
        return 4;
    }
    if assets.iter().any(|asset| craft_eps::is_eps(asset.data)) { 3 } else { 2 }
}

/// Serialize a document, its embedded assets and the proxy previews of its linked assets as a
/// `.designcraft` ZIP bundle. Linked assets have a record in the document and no `assets` entry.
/// Read the result with [`load_supporting`] when the document may use a [`Feature`].
pub fn save<T: Serialize>(
    document: &T,
    generator: &str,
    preview: Option<&[u8]>,
    assets: &[Asset<'_>],
    proxies: &[Asset<'_>],
) -> Result<Vec<u8>, Error> {
    let mut out = Cursor::new(Vec::new());
    write_to(&mut out, document, generator, preview, assets, proxies)?;
    Ok(out.into_inner())
}

/// Like [`save`], streaming the ZIP into `out`. A writer that returns an error (to cancel a
/// long save, say) stops the write and the error is returned as [`Error::Io`].
pub fn write_to<T: Serialize, W: Write + Seek>(
    out: W,
    document: &T,
    generator: &str,
    preview: Option<&[u8]>,
    assets: &[Asset<'_>],
    proxies: &[Asset<'_>],
) -> Result<(), Error> {
    let mut value = serde_json::to_value(document).map_err(|error| Error::Io(error.to_string()))?;
    let embedded: Vec<Asset<'_>> = assets.iter().filter(|asset| !is_linked(&value, asset.id)).copied().collect();
    let assets = embedded.as_slice();
    let features = required_features(&value);
    let version = version_with(&features, &value, assets);
    if !features.is_empty() {
        let Some(object) = value.as_object_mut() else {
            return Err(Error::Unsaveable("the document is not an object".into()));
        };
        object.insert(REQUIRED_FEATURES.into(), features.iter().map(|feature| feature.name()).collect());
    }
    let json = serde_json::to_vec_pretty(&value).map_err(|error| Error::Io(error.to_string()))?;
    craft_document_bundle::write_to(out, &json, version, generator, preview, assets, proxies, BUNDLE).map_err(Into::into)
}

/// Read a `.designcraft` ZIP or legacy single-file JSON, applying all versioned schema migrations
/// before deserializing the caller's model. For a caller that reads no [`Feature`]: a document
/// that needs one is refused as [`Error::TooNew`].
pub fn load<T: DeserializeOwned>(bytes: &[u8]) -> Result<Loaded<T>, Error> {
    load_supporting(bytes, &[])
}

/// [`load`] for a caller whose model reads the `supported` features. A document that needs any
/// other, one this crate doesn't know included, is refused as [`Error::TooNew`].
pub fn load_supporting<T: DeserializeOwned>(bytes: &[u8], supported: &[Feature]) -> Result<Loaded<T>, Error> {
    let mut package = craft_document_bundle::read(bytes, VERSION, BUNDLE)?;
    let listed = package.document.as_object_mut().and_then(|document| document.remove(REQUIRED_FEATURES));
    if !supports(listed.as_ref(), package.version, supported) {
        return Err(Error::TooNew(package.version.max(6)));
    }
    upgrade_legacy_json(&mut package.document, package.version);
    let document = serde_json::from_value(package.document).map_err(|error| Error::NotOurs(error.to_string()))?;
    Ok(Loaded { document, assets: package.assets, proxies: package.proxies })
}

/// Whether `bytes` are a native DesignCraft ZIP package.
pub fn is_designcraft(bytes: &[u8]) -> bool {
    craft_document_bundle::has_document(bytes, BUNDLE)
}

/// Whether `prefix` begins with this format's stored mimetype entry.
pub fn starts_designcraft(prefix: &[u8]) -> bool {
    craft_document_bundle::starts_with_mimetype(prefix, BUNDLE)
}

/// Read the first-page PNG preview from an unprefixed native ZIP package, with a fixed 4 MiB cap.
/// Nonmatching signatures are rejected after at most four bytes read.
pub fn read_preview<R: Read + Seek>(reader: R) -> Option<Vec<u8>> {
    craft_document_bundle::read_unprefixed_preview_from(reader, PREVIEW)
}

/// Whether a reader of `supported` can open a file of `version` that lists `listed`. A version 6
/// file always has the list, so one without it needs something unknown.
fn supports(listed: Option<&Value>, version: u64, supported: &[Feature]) -> bool {
    let Some(listed) = listed else { return version < 6 };
    listed.as_array().is_some_and(|names| names.iter().all(|name| supported.iter().any(|feature| name.as_str() == Some(feature.name()))))
}

/// The features `document` uses, in the order of [`Feature::ALL`]. Reads the whole document: a
/// feature is never missed for being deep or late in it.
pub fn required_features(document: &Value) -> Vec<Feature> {
    let mut found = HashSet::new();
    let filled = |key: &str| document.get(key).is_some_and(is_filled);
    if filled("mixedInkGroups") {
        found.insert(Feature::MixedInk);
    }
    if filled("bookEndnotes") {
        found.insert(Feature::BookEndnotes);
    }
    let numbering = document.pointer("/endnoteOptions/numbering").and_then(Value::as_str);
    if filled("endnoteFramesByStory") || numbering.is_some_and(|mode| mode != "continuous") {
        found.insert(Feature::EndnotesByStory);
    }
    if document.pointer("/settings/legacyFirstBaseline").and_then(Value::as_bool) == Some(true) {
        found.insert(Feature::LegacyFirstBaseline);
    }
    let formats = document.get("xrefFormats").and_then(Value::as_array).into_iter().flatten();
    for format in formats {
        let tagged = format.get("definition").and_then(Value::as_str).is_some_and(|definition| definition.contains("<cs"));
        if tagged || format.get("characterStyle").is_some_and(is_filled) {
            found.insert(Feature::CrossReferenceStyle);
        }
    }
    let placeholders: HashSet<u64> = document
        .pointer("/dataMerge/placeholders")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|placeholder| placeholder.get("anchor"))
        .filter(|anchor| has_str(anchor, "kind", &["item"]))
        .filter_map(|anchor| anchor.get("id").and_then(Value::as_u64))
        .collect();

    // The flag is true inside an anchored object, where an item with a placeholder counts.
    let mut stack = vec![(document, false)];
    while let Some((value, anchored)) = stack.pop() {
        match value {
            Value::Object(object) => {
                scan_object(value, &mut found);
                if anchored && object.contains_key("content") && object.get("id").and_then(Value::as_u64).is_some_and(|id| placeholders.contains(&id))
                {
                    found.insert(Feature::AnchoredPlaceholder);
                }
                stack.extend(object.iter().map(|(key, child)| (child, anchored || (key == "objects" && child.is_array()))));
            }
            Value::Array(children) => stack.extend(children.iter().map(|child| (child, anchored))),
            _ => {}
        }
    }
    Feature::ALL.iter().copied().filter(|feature| found.contains(feature)).collect()
}

/// The features a single object of the document shows by itself.
fn scan_object(object: &Value, found: &mut HashSet<Feature>) {
    if has_str(object, "model", &["lab"]) && ["l", "a", "b"].iter().all(|channel| object.get(channel).is_some_and(Value::is_number)) {
        found.insert(Feature::LabColor);
    }
    if object.get("mixed").is_some_and(Value::is_object) {
        found.insert(Feature::MixedInk);
    }
    if has_str(object, "kind", &["aboveLine"]) && has_str(object, "align", &["towardsSpine", "awayFromSpine", "textAlign"]) {
        found.insert(Feature::AnchoredAlignment);
    }
    if object.get("preventManualPositioning").and_then(Value::as_bool) == Some(true) {
        found.insert(Feature::AnchoredPositionLock);
    }
    if object.get("formField").is_some_and(|field| has_str(field, "kind", &["radioButton"])) {
        found.insert(Feature::RadioButton);
    }
    if object.get("tag").is_some_and(Value::is_string) && object.get("content").is_some_and(|content| has_str(content, "kind", &["text"])) {
        found.insert(Feature::StructureText);
    }
    let notes = object.get("endnotes").and_then(Value::as_array);
    if notes.is_some_and(|notes| notes.iter().any(|note| note.get("fixedNumber").is_some_and(Value::is_number))) {
        found.insert(Feature::FixedEndnoteNumber);
    }
    let repeats = |list: &str| {
        let entries = object.get(list).and_then(Value::as_array);
        entries.is_some_and(|entries| entries.iter().any(|entry| entry.get("repeat").and_then(Value::as_bool) == Some(true)))
    };
    if repeats("nestedStyles") || repeats("nestedLineStyles") {
        found.insert(Feature::RepeatedNestedStyle);
    }
}

fn has_str(value: &Value, key: &str, any: &[&str]) -> bool {
    value.get(key).and_then(Value::as_str).is_some_and(|text| any.contains(&text))
}

/// Neither null nor an empty string, list or map.
fn is_filled(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::String(text) => !text.is_empty(),
        Value::Array(items) => !items.is_empty(),
        Value::Object(map) => !map.is_empty(),
        _ => true,
    }
}

fn is_linked(document: &Value, id: &str) -> bool {
    document.get("assets").and_then(|assets| assets.get(id)).and_then(|asset| asset.get("storage")).and_then(Value::as_str) == Some("linked")
}

fn has_linked_asset(document: &Value) -> bool {
    document
        .get("assets")
        .and_then(Value::as_object)
        .is_some_and(|assets| assets.values().any(|asset| asset.get("storage").and_then(Value::as_str) == Some("linked")))
}

fn has_version_four_feature(document: &Value) -> bool {
    let mut stack = vec![(document, 0usize)];
    let mut visited = 0usize;
    while let Some((value, depth)) = stack.pop() {
        if depth > 64 || visited >= 1_000_000 {
            return true;
        }
        visited += 1;
        match value {
            Value::Object(object) => {
                if object.get("layerOptions").is_some_and(|options| !options.is_null())
                    || (object.get("pdfLayerOverride").and_then(Value::as_bool) == Some(true)
                        && object.get("pdfHiddenLayers").and_then(Value::as_array).is_none_or(Vec::is_empty))
                {
                    return true;
                }
                stack.extend(object.values().map(|child| (child, depth + 1)));
            }
            Value::Array(children) => stack.extend(children.iter().map(|child| (child, depth + 1))),
            _ => {}
        }
    }
    false
}

fn upgrade_legacy_json(document: &mut Value, from: u64) {
    let mut vertical = HashSet::new();
    vertical_frames(document, &mut vertical, 0);
    if let Some(stories) = document.get_mut("stories").and_then(Value::as_object_mut) {
        for story in stories.values_mut() {
            let first = story.get("frames").and_then(|frames| frames.get(0)).and_then(Value::as_u64);
            if let (Some(frame), Some(story)) = (first, story.as_object_mut())
                && vertical.contains(&frame)
                && !story.contains_key("vertical")
            {
                story.insert("vertical".into(), Value::Bool(true));
            }
        }
    }
    if from < 2 {
        pin_paragraph_defaults(document);
    }
}

fn vertical_frames(value: &Value, out: &mut HashSet<u64>, depth: usize) {
    if depth > 256 {
        return;
    }
    match value {
        Value::Object(object) => {
            if let (Some(id), Some(content)) = (object.get("id").and_then(Value::as_u64), object.get("content"))
                && content.get("type").and_then(Value::as_str) == Some("text")
                && content.get("options").and_then(|options| options.get("vertical")).and_then(Value::as_bool) == Some(true)
            {
                out.insert(id);
            }
            for child in object.values() {
                vertical_frames(child, out, depth + 1);
            }
        }
        Value::Array(children) => {
            for child in children {
                vertical_frames(child, out, depth + 1);
            }
        }
        _ => {}
    }
}

fn pin_paragraph_defaults(document: &mut Value) {
    const MAX_STYLE_DEPTH: usize = 64;
    let styles = document.pointer("/styles/paragraph").and_then(Value::as_array).cloned().unwrap_or_default();
    let mut by_name: HashMap<String, (Option<String>, bool, bool)> = HashMap::new();
    for style in &styles {
        let Some(name) = style.get("name").and_then(Value::as_str) else { continue };
        let based_on = style.get("basedOn").and_then(Value::as_str).map(str::to_string);
        let attrs = style.get("para");
        let missing_keep = attrs.and_then(|attrs| attrs.get("keepAllLines")).is_none();
        let missing_drop_cap = attrs.and_then(|attrs| attrs.get("dropCapAlignLeft")).is_none();
        by_name.entry(name.to_string()).or_insert((based_on, missing_keep, missing_drop_cap));
    }

    let mut roots = HashSet::new();
    for name in by_name.keys() {
        let mut chain = Vec::new();
        let mut seen = HashSet::new();
        let mut current = Some(name.as_str());
        while let Some(style_name) = current {
            let Some((based_on, missing_keep, missing_drop_cap)) = by_name.get(style_name) else { break };
            if chain.len() >= MAX_STYLE_DEPTH || !seen.insert(style_name.to_string()) {
                break;
            }
            chain.push((style_name, *missing_keep, *missing_drop_cap));
            current = based_on.as_deref();
        }
        if !chain.is_empty()
            && chain.iter().all(|(_, keep, drop_cap)| *keep && *drop_cap)
            && let Some((root, _, _)) = chain.last()
        {
            roots.insert((*root).to_string());
        }
    }
    if let Some(styles) = document.pointer_mut("/styles/paragraph").and_then(Value::as_array_mut) {
        for style in styles {
            if let Some(style) = style.as_object_mut()
                && style.get("name").and_then(Value::as_str).is_some_and(|name| roots.contains(name))
            {
                let attrs = style.entry("para").or_insert_with(|| Value::Object(Default::default()));
                if let Some(attrs) = attrs.as_object_mut() {
                    attrs.entry("keepAllLines").or_insert(Value::Bool(true));
                    attrs.entry("dropCapAlignLeft").or_insert(Value::Bool(false));
                }
            }
        }
    }
    let known_styles: HashSet<String> = by_name.into_keys().collect();
    pin_unstyled_paragraphs(document, &known_styles, 0);
}

fn pin_unstyled_paragraphs(value: &mut Value, known_styles: &HashSet<String>, depth: usize) {
    if depth > 256 {
        return;
    }
    match value {
        Value::Object(object) => {
            if let Some(style) = object.get("style").and_then(Value::as_str)
                && !known_styles.contains(style)
            {
                let attrs = object.entry("para").or_insert_with(|| Value::Object(Default::default()));
                if let Some(attrs) = attrs.as_object_mut() {
                    attrs.entry("keepAllLines").or_insert(Value::Bool(true));
                    attrs.entry("dropCapAlignLeft").or_insert(Value::Bool(false));
                }
            }
            for child in object.values_mut() {
                pin_unstyled_paragraphs(child, known_styles, depth + 1);
            }
        }
        Value::Array(children) => {
            for child in children {
                pin_unstyled_paragraphs(child, known_styles, depth + 1);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests;
