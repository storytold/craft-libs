//! PhotoCraft `.pcraft` bundles: a ZIP archive holding `manifest.json` (the document tree, with
//! `format_version`), tiles and blobs, and optionally the previews the manifest names
//! (`thumbnail`, `composite`, `full_composite`). Only the ZIP form is read; a bundle saved as a folder is not. The
//! manifest's envelope is [`craft_pcraft_format::Manifest`]'s.

use std::fmt;
use std::marker::PhantomData;

use craft_pcraft_format::{self as format, COMPOSITE, FORMAT_VERSION, FULL_COMPOSITE, MANIFEST, MAX_GROUP_DEPTH, THUMB, manifest_depth};
use serde::Deserialize;
use serde::de::value::MapAccessDeserializer;
use serde::de::{DeserializeOwned, Deserializer, IgnoredAny, MapAccess, Visitor};

use crate::source::Src;
use crate::zip::{Zip, local_names_include};
use crate::{Budget, Canvas, Error, Kind, Layer, Outline, Rendition, RenditionKind, counted, lenient, malformed, parse, too_new};

/// The reader recognizes a ZIP archive with a `manifest.json` entry. When the archive opens,
/// [`Zip::find`] checks its central-directory names. Otherwise the reader checks the local headers
/// that `head` holds.
pub(crate) fn sniff(head: &[u8]) -> bool {
    !matches!(open(head, None), Ok(None))
}

/// The archive of the bundle `bytes`, or `None` when they are not a bundle, as [`sniff`] tells. A
/// bundle recognized only by its local headers gives the error that opening its archive gave.
pub(crate) fn open<'a>(bytes: &'a [u8], control: Option<&crate::cancel::Control<'_>>) -> Result<Option<Zip<'a>>, Error> {
    Ok(open_src(Src::Bytes(bytes), control)?.map(|(zip, _)| zip))
}

/// [`open`] of the file `src`, with the size of its `manifest.json`. Only the file's signature, the
/// archive's list of entries and the end of the file, where the list is looked for, are read, and
/// the local headers when the list is missing or damaged.
pub(crate) fn open_src<'a>(src: Src<'a>, control: Option<&crate::cancel::Control<'_>>) -> Result<Option<(Zip<'a>, u64)>, Error> {
    let signature = usize::try_from(src.len()).unwrap_or(usize::MAX).min(4);
    if src.range(0, signature, control)?.as_ref() != b"PK\x03\x04" {
        return Ok(None);
    }
    match Zip::open(src, control) {
        Ok(zip) => {
            let manifest = zip.find(MANIFEST, control)?.map(Zip::size);
            Ok(manifest.map(|size| (zip, size)))
        }
        // Only damage leaves open what the file is. A canceled, failed or refused read is not damage.
        Err(e @ (Error::Malformed(_) | Error::Unsupported(_))) => {
            if local_names_include(src, MANIFEST, control)? {
                Err(e)
            } else {
                Ok(None)
            }
        }
        Err(e) => Err(e),
    }
}

/// The bytes of the archive's `manifest.json`.
fn manifest(zip: &Zip, budget: &mut Budget) -> Result<Vec<u8>, Error> {
    let entry = zip.find(MANIFEST, budget.control)?.ok_or_else(|| malformed("the bundle has no manifest.json"))?;
    let max = budget.limits.max_json.min(budget.limits.max_entry);
    zip.read(entry, max, budget, MANIFEST)
}

/// A `T` read only from a JSON object, as [`craft_pcraft_format::read_manifest`] reads the
/// manifest. serde's derived `Deserialize` also reads a struct from a JSON array.
struct Object<T>(T);

impl<'de, T: Deserialize<'de>> Deserialize<'de> for Object<T> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct ObjectVisitor<T>(PhantomData<T>);
        impl<'de, T: Deserialize<'de>> Visitor<'de> for ObjectVisitor<T> {
            type Value = Object<T>;

            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("the manifest's JSON object")
            }

            fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<Object<T>, A::Error> {
                T::deserialize(MapAccessDeserializer::new(map)).map(Object)
            }
        }
        d.deserialize_map(ObjectVisitor(PhantomData))
    }
}

/// The version and the writer, read without the rest of the manifest, so that a manifest of a
/// newer format still reports them. A `generator` that is not a string reads as `None`, as
/// [`craft_pcraft_format::migrate`] reads it.
#[derive(Deserialize)]
struct Stamp {
    /// `None` only when the member is missing; a `null` is not a version.
    #[serde(default, deserialize_with = "present")]
    format_version: Option<u32>,
    #[serde(default, deserialize_with = "lenient")]
    generator: Option<String>,
}

/// A member that is present, read as `T`.
fn present<'de, D: Deserializer<'de>, T: Deserialize<'de>>(d: D) -> Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
}

/// The manifest's version and writer. A manifest without `format_version` is not PhotoCraft's:
/// [`Error::Unrecognized`]. A version of 0 is refused.
fn stamp(json: &[u8], budget: &Budget) -> Result<(u32, Option<String>), Error> {
    let Object(stamp) = parse::<Object<Stamp>>(json, budget)?;
    let version = stamp.format_version.ok_or(Error::Unrecognized)?;
    if version == 0 {
        return Err(malformed("format_version 0 is invalid"));
    }
    Ok((version, stamp.generator))
}

/// The members of [`craft_pcraft_format::Manifest`] after `format_version`, with the document as
/// `D`, read without building the manifest as a `serde_json::Value` first.
#[derive(Deserialize)]
struct Envelope<D> {
    /// Required, and a string, as in the manifest; [`info`] reports it.
    #[serde(rename = "generator")]
    _generator: String,
    document: D,
    #[serde(default)]
    thumbnail: Option<String>,
    #[serde(default)]
    composite: Option<String>,
    #[serde(default)]
    full_composite: Option<String>,
}

/// The manifest's envelope, checked as [`craft_pcraft_format::read_manifest`] checks it: the
/// size, nesting and item count with [`craft_pcraft_format::check_manifest`] and PhotoCraft's
/// own nesting limit, a manifest that is not a JSON object refused, the version read first (0 or
/// newer than [`FORMAT_VERSION`] refused), and a preview that names an entry other than [`THUMB`]
/// or [`COMPOSITE`] refused. `full_composite` may name only [`FULL_COMPOSITE`]. A member that
/// appears twice is refused.
fn read<D: DeserializeOwned>(json: &[u8], budget: &Budget) -> Result<Envelope<D>, Error> {
    read_with_items(json, budget, format::MAX_MANIFEST_ITEMS, false)
}

/// Check the envelope with a caller-supplied structural item cap before deserializing `D`. When
/// `newer` is true, a manifest whose version is newer than [`FORMAT_VERSION`] is read too, and
/// gives [`Error::TooNew`] only when its envelope does not read as [`read`] describes.
fn read_with_items<D: DeserializeOwned>(json: &[u8], budget: &Budget, max_items: usize, newer: bool) -> Result<Envelope<D>, Error> {
    let mut limits = format::Limits::default();
    limits.max_manifest_bytes = json.len();
    limits.max_depth = (budget.limits.max_depth as usize).min(manifest_depth(MAX_GROUP_DEPTH));
    limits.max_items = max_items.min(format::MAX_MANIFEST_ITEMS);
    let checked = match budget.control {
        Some(control) => format::check_manifest_with_cancel(json, &limits, &|| control.check().is_err()),
        None => format::check_manifest(json, &limits),
    };
    checked.map_err(|e| match e {
        format::Error::Cancelled => Error::Cancelled,
        format::Error::LimitExceeded(m) => Error::LimitExceeded(m),
        e => malformed(e),
    })?;
    let (version, _) = stamp(json, budget)?;
    let is_newer = version > FORMAT_VERSION;
    if is_newer && !newer {
        return Err(too_new(Kind::PhotoCraft, version));
    }
    // A newer format may change the envelope, so a newer manifest that does not read is too new
    // rather than damaged.
    let refused = |e: Error| match e {
        Error::Malformed(_) if is_newer => too_new(Kind::PhotoCraft, version),
        e => e,
    };
    budget.check_cancelled()?;
    let Object(m) = parse::<Object<Envelope<D>>>(json, budget).map_err(refused)?;
    for (member, entry, expected) in
        [("thumbnail", &m.thumbnail, THUMB), ("composite", &m.composite, COMPOSITE), ("full_composite", &m.full_composite, FULL_COMPOSITE)]
    {
        if let Some(entry) = entry
            && entry != expected
        {
            return Err(refused(malformed(format!("`{member}` names {entry:?}, not {expected:?}"))));
        }
    }
    Ok(m)
}

pub(crate) fn info(zip: &Zip, budget: &mut Budget) -> Result<(u32, Option<String>), Error> {
    let json = manifest(zip, budget)?;
    stamp(&json, budget)
}

/// Extract declared previews, retaining whether the selected composite names the full member. A
/// bundle of a newer version is read when its envelope still reads.
pub(crate) fn renditions(zip: &Zip, wanted: Option<RenditionKind>, budget: &mut Budget) -> Result<Vec<Rendition>, Error> {
    let json = manifest(zip, budget)?;
    let m: Envelope<IgnoredAny> = read_with_items(&json, budget, format::MAX_MANIFEST_ITEMS, true)?;
    let composite_is_full = m.full_composite.is_some();
    let mut out = vec![];
    for (kind, path) in [(RenditionKind::Thumbnail, m.thumbnail), (RenditionKind::Composite, m.full_composite.or(m.composite))] {
        if wanted.is_some_and(|wanted| wanted != kind) {
            continue;
        }
        let Some(path) = path else { continue };
        let entry =
            zip.find(&path, budget.control)?.ok_or_else(|| malformed(format!("the manifest names `{path}`, which the bundle does not have")))?;
        let max = budget.limits.max_entry;
        let bytes = zip.read(entry, max, budget, &path)?;
        out.push(Rendition { kind, mime: "image/png".into(), bytes, is_full_composite: kind == RenditionKind::Composite && composite_is_full });
    }
    Ok(out)
}

#[derive(Deserialize)]
struct DocM {
    size: SizeM,
    resolution_dpi: f32,
    mode: String,
    depth: String,
    /// Bottom to top.
    #[serde(deserialize_with = "counted")]
    layers: Vec<LayerM>,
}

#[derive(Deserialize)]
struct SizeM {
    width: u32,
    height: u32,
}

#[derive(Deserialize)]
struct LayerM {
    name: String,
    visible: bool,
    blend: String,
    opacity: f32,
    content: ContentM,
}

#[derive(Deserialize)]
struct ContentM {
    kind: String,
    #[serde(default, deserialize_with = "counted")]
    children: Vec<LayerM>,
}

fn layer(l: LayerM, budget: &Budget) -> Result<Layer, Error> {
    budget.check_cancelled()?;
    Ok(Layer {
        name: l.name,
        kind: l.content.kind,
        visible: l.visible,
        opacity: Some(l.opacity),
        blend: Some(l.blend),
        children: l.content.children.into_iter().map(|l| layer(l, budget)).collect::<Result<_, _>>()?,
    })
}

pub(crate) fn outline(zip: &Zip, budget: &mut Budget) -> Result<Outline, Error> {
    let json = manifest(zip, budget)?;
    let d = read::<DocM>(&json, budget)?.document;
    document_outline(d, budget)
}

fn document_outline(d: DocM, budget: &Budget) -> Result<Outline, Error> {
    Ok(Outline {
        canvas: Some(Canvas { width: d.size.width, height: d.size.height, resolution_dpi: d.resolution_dpi, mode: d.mode, depth: d.depth }),
        pages: vec![],
        layers: d.layers.into_iter().map(|l| layer(l, budget)).collect::<Result<_, _>>()?,
    })
}

/// The manifest's document read as `D`, checked as [`outline`] reads it.
#[cfg(feature = "pcraft-pixels")]
pub(crate) fn document<D: DeserializeOwned>(zip: &Zip, budget: &mut Budget) -> Result<D, Error> {
    let json = manifest(zip, budget)?;
    Ok(read::<D>(&json, budget)?.document)
}

/// The manifest's document read as `D`, with structural items checked before deserialization.
pub(crate) fn document_with_items<D: DeserializeOwned>(zip: &Zip, budget: &mut Budget) -> Result<D, Error> {
    let json = manifest(zip, budget)?;
    let max_items = usize::try_from(budget.limits.max_items).unwrap_or(usize::MAX);
    Ok(read_with_items::<D>(&json, budget, max_items, false)?.document)
}
