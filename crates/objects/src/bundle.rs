//! Encoding a [`Payload`] as a craft-objects bundle and decoding one.
//!
//! The bundle is a ZIP archive written through `craft-document-bundle`: a stored `mimetype` entry
//! ([`crate::MIME`]), the bundle's `meta.json`, `objects.json`, and one `assets/<id>.<ext>` entry
//! per embedded file, stored as given.
//!
//! `objects.json` keeps its nesting shallow: `nodes` is a flat list of every node, groups and
//! fallbacks list their members by id, `roots` lists the top-level nodes, and paragraphs name the
//! tables they hold in their text flow. Its JSON nesting
//! stays the same however deeply groups nest, so nesting depth is a property of the node graph,
//! which [`decode`] checks against [`Limits::depth`] without recursion.
//!
//! [`decode`] applies the fallback rule, so a decoded payload holds no unknown value, node kind or
//! requirement; [`Decoded::report`] lists what it replaced or read as a default.

use std::collections::{BTreeMap, HashMap, HashSet};

use craft_document_bundle::Spec;
use kurbo::{Affine, Rect, Size};
use serde::de::{self, Deserializer, IgnoredAny, MapAccess};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::budget::{self, Budget, Counted};
use crate::error::Error;
use crate::limits::{Limit, Limits};
use crate::model::{
    Asset, AssetId, Assets, BlendMode, CellBorders, CharAttrs, CharStyle, CharStyleId, ClipMode, Colour, Fallback, Feature, FirstBaseline, Font,
    FontId, Frame, Generator, Group, Image, Insets, KNOWN_REQUIREMENTS, Leading, Node, NodeId, NodeKind, Paint, ParaAttrs, ParaStyle, ParaStyleId,
    Paragraph, Path, Payload, Profile, Report, Source, Story, StoryId, Stroke, SubPath, Swatch, SwatchId, Table, Text, VERSION, Version,
};
use crate::wire::{Tagged, is_default, is_false, is_one, is_true, one, rest, skip, tagged, yes};

const SPEC: Spec<'static> = Spec {
    mimetype_entry: "mimetype",
    mimetype: crate::MIME,
    metadata_entry: "meta.json",
    document_entry: "objects.json",
    preview_entry: "preview.png",
    assets_directory: "assets",
    proxies_directory: "proxies",
    format_name: "craft-objects",
    legacy_assets_field: None,
};

/// Encode `payload` as a bundle that [`decode`] reads within `limits`. The same payload always
/// gives the same bytes.
///
/// The payload is checked as [`decode`] checks it (references, node ids, colour components and
/// gradient colour spaces, fallbacks, stories and their frames, table cells, inline tables), and
/// every number must be finite, so what encodes also decodes. Each node of
/// [`Payload::inline_tables`] must be named by a paragraph. On top of that, a node with
/// requirements must have a fallback, and the header may list only [`KNOWN_REQUIREMENTS`].
///
/// A payload that [`decode`] would refuse within `limits` is refused too, so a copy can leave this
/// flavour out and keep its others: [`Error::Limit`] for a count or [`Limits::decoded_bytes`], and
/// [`Error::Bundle`] for [`Limits::bundle`]. Pass the limits the payload's readers decode with:
/// [`Limits::DEFAULT`] for the clipboard. The counts are taken from `payload` before it is
/// serialised, the decoded bytes by reading the serialised `objects.json` back as [`decode`] reads
/// it (which builds the document's lists a second time while it runs), and the bundle limits as
/// the archive is written.
pub fn encode(payload: &Payload, limits: &Limits) -> Result<Vec<u8>, Error> {
    validate(payload, &HashSet::new())?;
    finite(payload)?;
    if let Some(name) = unknown_requirement(&payload.requires) {
        return Err(Error::UnknownRequirement(name.to_owned()));
    }
    walk_all(payload, |node, _, _| match node.fallback {
        None if !node.requires.is_empty() => Err(Error::RequiresWithoutFallback(node.id)),
        _ => Ok(()),
    })?;
    if let Some((id, _)) = payload.assets.iter().find(|(_, asset)| asset.bytes.is_empty()) {
        return Err(Error::EmptyAsset(id));
    }
    let mut nodes = Vec::new();
    walk_all(payload, |node, _, depth| {
        within(Limit::Depth, depth, limits.depth)?;
        nodes.push(node);
        Ok(())
    })?;
    payload_limits(nodes.len(), payload.assets.len(), &payload.stories, nodes.iter().map(|node| Contents::from(&node.kind)), limits)?;
    let document = DocumentOut {
        version: VERSION,
        requires: &payload.requires,
        generator: &payload.generator,
        source: payload.source.as_ref(),
        page: payload.page,
        bounds: payload.bounds,
        profiles: &payload.profiles,
        swatches: &payload.swatches,
        fonts: &payload.fonts,
        char_styles: &payload.char_styles,
        para_styles: &payload.para_styles,
        stories: &payload.stories,
        assets: payload.assets.iter().map(|(id, asset)| (id, AssetOut { mime: &asset.mime })).collect(),
        roots: payload.nodes.iter().map(|node| node.id).collect(),
        nodes: nodes.into_iter().map(NodeOut::new).collect(),
    };
    let json = serde_json::to_vec(&document)?;
    read_objects(&json, limits)?;
    let ids: Vec<String> = payload.assets.iter().map(|(id, _)| id.to_string()).collect();
    let assets: Vec<craft_document_bundle::Asset<'_>> =
        payload.assets.iter().zip(&ids).map(|((_, asset), id)| craft_document_bundle::Asset { id, mime: &asset.mime, data: &asset.bytes }).collect();
    let generator = format!("{} {}", payload.generator.app, payload.generator.version);
    craft_document_bundle::write_within(&json, VERSION.major, generator.trim(), None, &assets, &[], SPEC, limits.bundle).map_err(Error::Bundle)
}

/// A decoded payload and what decoding replaced or read as a default.
#[derive(Clone, Debug, PartialEq)]
pub struct Decoded {
    /// The payload, with no unknown value, node kind or requirement left in it.
    pub payload: Payload,
    /// The features decoding replaced by fallbacks or read as defaults, each once. An app adds
    /// what its own conversion drops and shows the whole list.
    pub report: Report,
}

/// Decode a bundle within `limits`.
///
/// A payload of a later minor version decodes: unknown fields are skipped, and the fallback rule
/// applies. A node that lists a requirement this crate does not know, holds an unknown value in its
/// own fields (for a text node, in its story too) or is an image of a format other than PNG and
/// JPEG is replaced by its fallback: the node keeps its id, name, transform, opacity, blend,
/// visibility and lock, and its kind becomes a group of the fallback nodes, or an image of the
/// rendered PNG whose transform is the node's times the fallback's. Without a fallback, unknown
/// values take their documented defaults, and a node of an unknown kind, requirement or image
/// format is left out. A story's frames go together, so its text never starts over in a later
/// frame: when any of them is replaced by its fallback or left out (for its own values, or with a
/// group or a node of an unknown kind that holds it), each frame with a usable fallback becomes its
/// fallback, each other frame is left out, and the story is dropped. An
/// inline table's unknown values and requirements count as its story's too; when its story keeps
/// its text and the table is replaced by its fallback or left out, the table goes, with its cells'
/// stories, and so does the paragraph that held it ([`Feature::InlineTable`](crate::model::Feature::InlineTable)). A
/// fallback of a form this crate does not know counts as none. Each replaced or defaulted feature
/// goes in [`Decoded::report`].
///
/// Refused: another major version, a header requirement this crate does not know, bytes that are
/// not a craft-objects bundle, a payload over a limit, a payload whose references do not resolve,
/// a story whose runs, paragraphs or frames do not match its text and nodes, a table whose cells do
/// not fill its grid once each (spans inside the grid, no overlaps, each cell's story frameless and
/// held by that cell only), an inline table that breaks its rules (named once by a paragraph whose
/// text is U+FFFC, a table, placed nowhere else, no transform, not in a cell's story), a gradient
/// whose stops mix colour spaces, and a number too large for its type.
///
/// The lists and maps of `objects.json` count against [`Limits::decoded_bytes`] as they are read, so
/// a payload over it is refused before the list that goes over is built; the other limits are
/// checked once the document is read. Peak memory stays within about twice the JSON's size and
/// twice [`Limits::decoded_bytes`] together.
pub fn decode(bytes: &[u8], limits: &Limits) -> Result<Decoded, Error> {
    if !craft_document_bundle::starts_with_mimetype(bytes, SPEC) {
        return Err(Error::NotObjects);
    }
    let package = craft_document_bundle::read_raw_with_limits(bytes, VERSION.major, SPEC, limits.bundle).map_err(|e| match e {
        craft_document_bundle::Error::TooNew(major) => Error::Major(major),
        e => Error::Bundle(e),
    })?;
    if package.document.iter().find(|b| !b.is_ascii_whitespace()) != Some(&b'{') {
        return Err(Error::Json("the document is not an object".into()));
    }
    let (head, document) = read_objects(&package.document, limits)?;
    drop(package.document);
    let contents = document.nodes.iter().map(|node| Contents::from(&node.kind));
    payload_limits(document.nodes.len(), document.assets.len(), &document.stories, contents, limits)?;
    let DocumentIn { generator, source, page, bounds, profiles, swatches, fonts, char_styles, para_styles, stories, assets, roots, nodes } = document;
    let assets = collect_assets(assets, package.assets)?;
    let Tree { nodes, inline_tables, unreached } = build_tree(nodes, &roots, &stories, limits.depth)?;
    let mut payload = Payload {
        version: head.version,
        requires: head.requires,
        generator,
        source,
        page,
        bounds,
        profiles,
        swatches,
        fonts,
        char_styles,
        para_styles,
        stories,
        nodes,
        inline_tables,
        assets,
    };
    validate(&payload, &unreached)?;
    finite(&payload)?;
    let report = crate::resolve::resolve(&mut payload);
    Ok(Decoded { payload, report })
}

/// `name` cut to [`Feature::MAX_NAME_LEN`].
fn feature_name(name: &str) -> String {
    name[..name.floor_char_boundary(Feature::MAX_NAME_LEN)].to_owned()
}

/// Requirement names, each cut to [`Feature::MAX_NAME_LEN`].
fn feature_names<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<String>, D::Error> {
    Ok(Vec::<String>::deserialize(deserializer)?.iter().map(|name| feature_name(name)).collect())
}

fn unknown_requirement(names: &[String]) -> Option<&str> {
    names.iter().map(String::as_str).find(|name| !KNOWN_REQUIREMENTS.contains(name))
}

/// Read `objects.json` as [`decode`] does, counting what it builds against
/// [`Limits::decoded_bytes`]. The version and requirements are read on their own first, so a
/// document of another major version or with an unknown requirement is refused as such whatever
/// else it holds.
fn read_objects(json: &[u8], limits: &Limits) -> Result<(HeadIn, DocumentIn), Error> {
    let mut budget = Budget::new(limits.decoded_bytes);
    let head: HeadIn = budget.read(json)?;
    if head.version.major != VERSION.major {
        return Err(Error::Major(head.version.major.into()));
    }
    if let Some(name) = unknown_requirement(&head.requires) {
        return Err(Error::UnknownRequirement(name.to_owned()));
    }
    Ok((head, budget.read(json)?))
}

fn within(limit: Limit, count: usize, max: usize) -> Result<(), Error> {
    if count > max { Err(Error::Limit { limit, max }) } else { Ok(()) }
}

fn no_name(name: &&str) -> bool {
    name.is_empty()
}

fn none_in<T>(list: &&[T]) -> bool {
    list.is_empty()
}

#[derive(Serialize)]
struct DocumentOut<'a> {
    version: Version,
    #[serde(skip_serializing_if = "none_in")]
    requires: &'a [String],
    generator: &'a Generator,
    #[serde(skip_serializing_if = "Option::is_none")]
    source: Option<&'a Source>,
    #[serde(skip_serializing_if = "Option::is_none")]
    page: Option<Size>,
    #[serde(skip_serializing_if = "Option::is_none")]
    bounds: Option<Rect>,
    #[serde(skip_serializing_if = "none_in")]
    profiles: &'a [Profile],
    #[serde(skip_serializing_if = "none_in")]
    swatches: &'a [Swatch],
    #[serde(skip_serializing_if = "none_in")]
    fonts: &'a [Font],
    #[serde(skip_serializing_if = "none_in")]
    char_styles: &'a [CharStyle],
    #[serde(skip_serializing_if = "none_in")]
    para_styles: &'a [ParaStyle],
    #[serde(skip_serializing_if = "none_in")]
    stories: &'a [Story],
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    assets: BTreeMap<AssetId, AssetOut<'a>>,
    roots: Vec<NodeId>,
    nodes: Vec<NodeOut<'a>>,
}

#[derive(Serialize)]
struct AssetOut<'a> {
    mime: &'a str,
}

#[derive(Serialize)]
struct NodeOut<'a> {
    id: NodeId,
    #[serde(skip_serializing_if = "no_name")]
    name: &'a str,
    #[serde(skip_serializing_if = "is_true")]
    visible: bool,
    #[serde(skip_serializing_if = "is_false")]
    locked: bool,
    #[serde(skip_serializing_if = "is_one")]
    opacity: f64,
    #[serde(skip_serializing_if = "is_default")]
    blend: BlendMode,
    #[serde(skip_serializing_if = "Option::is_none")]
    transform: Option<Affine>,
    #[serde(skip_serializing_if = "none_in")]
    requires: &'a [String],
    #[serde(skip_serializing_if = "Option::is_none")]
    fallback: Option<FallbackOut>,
    kind: KindOut<'a>,
}

impl<'a> NodeOut<'a> {
    fn new(node: &'a Node) -> Self {
        let ids = |nodes: &[Node]| nodes.iter().map(|n| n.id).collect::<Vec<_>>();
        let fallback = node.fallback.as_ref().map(|fallback| match fallback {
            Fallback::Nodes(nodes) => FallbackOut { nodes: Some(ids(nodes)), asset: None, transform: None },
            Fallback::Image { asset, transform } => FallbackOut { nodes: None, asset: Some(*asset), transform: Some(*transform) },
        });
        let kind = match &node.kind {
            NodeKind::Group(g) => KindOut::Group { children: ids(&g.children), clip: g.clip, isolate: g.isolate, knockout: g.knockout },
            NodeKind::Path(path) => KindOut::Path(path),
            NodeKind::Image(image) => KindOut::Image(image),
            NodeKind::Text(text) => KindOut::Text(text),
            NodeKind::Table(table) => KindOut::Table(table),
            NodeKind::Unknown { kind } => KindOut::Unknown { kind },
        };
        Self {
            id: node.id,
            name: &node.name,
            visible: node.visible,
            locked: node.locked,
            opacity: node.opacity,
            blend: node.blend,
            transform: node.transform,
            requires: &node.requires,
            fallback,
            kind,
        }
    }
}

#[derive(Serialize)]
struct FallbackOut {
    #[serde(skip_serializing_if = "Option::is_none")]
    nodes: Option<Vec<NodeId>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    asset: Option<AssetId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    transform: Option<Affine>,
}

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum KindOut<'a> {
    Group {
        #[serde(skip_serializing_if = "Vec::is_empty")]
        children: Vec<NodeId>,
        #[serde(skip_serializing_if = "is_default")]
        clip: ClipMode,
        #[serde(skip_serializing_if = "is_false")]
        isolate: bool,
        #[serde(skip_serializing_if = "is_false")]
        knockout: bool,
    },
    Path(&'a Path),
    Image(&'a Image),
    Text(&'a Text),
    Table(&'a Table),
    Unknown {
        kind: &'a str,
    },
}

#[derive(Deserialize)]
struct HeadIn {
    version: Version,
    #[serde(default, deserialize_with = "feature_names")]
    requires: Vec<String>,
}

/// The document past its [`HeadIn`], whose fields it skips.
#[derive(Deserialize)]
struct DocumentIn {
    generator: Generator,
    #[serde(default)]
    source: Option<Source>,
    #[serde(default)]
    page: Option<Size>,
    #[serde(default)]
    bounds: Option<Rect>,
    #[serde(default)]
    profiles: Vec<Profile>,
    #[serde(default)]
    swatches: Vec<Swatch>,
    #[serde(default)]
    fonts: Vec<Font>,
    #[serde(default)]
    char_styles: Vec<CharStyle>,
    #[serde(default)]
    para_styles: Vec<ParaStyle>,
    #[serde(default)]
    assets: BTreeMap<AssetId, AssetIn>,
    #[serde(default)]
    roots: Vec<NodeId>,
    #[serde(default)]
    stories: Vec<Story>,
    #[serde(default)]
    nodes: Vec<NodeIn>,
}

#[derive(Deserialize)]
struct AssetIn {
    mime: String,
}

/// One entry of the flat node list, with its members still as ids.
#[derive(Deserialize)]
struct NodeIn {
    id: NodeId,
    #[serde(default)]
    name: String,
    #[serde(default = "yes")]
    visible: bool,
    #[serde(default)]
    locked: bool,
    #[serde(default = "one")]
    opacity: f64,
    #[serde(default)]
    blend: BlendMode,
    #[serde(default)]
    transform: Option<Affine>,
    #[serde(default, deserialize_with = "feature_names")]
    requires: Vec<String>,
    #[serde(default)]
    fallback: Option<FallbackIn>,
    kind: KindIn,
}

#[derive(Deserialize)]
struct NodesFallbackIn {
    nodes: Vec<NodeId>,
}

#[derive(Deserialize)]
struct ImageFallbackIn {
    asset: AssetId,
    #[serde(default)]
    transform: Option<Affine>,
}

#[derive(Deserialize)]
struct GroupIn {
    #[serde(default)]
    children: Vec<NodeId>,
    #[serde(default)]
    clip: ClipMode,
    #[serde(default)]
    isolate: bool,
    #[serde(default)]
    knockout: bool,
}

enum KindIn {
    Group(GroupIn),
    Path(Path),
    Image(Image),
    Text(Text),
    Table(Table),
    Unknown(String),
}

/// A name this crate does not know is kept for the report; `unknown` names its kind in its `kind`
/// field.
impl Tagged for KindIn {
    const EXPECTING: &'static str = "a node kind object";

    fn read<'de, A: MapAccess<'de>>(name: &str, mut map: A) -> Result<Self, A::Error> {
        Ok(match name {
            "group" => Self::Group(rest(map)?),
            "path" => Self::Path(rest(map)?),
            "image" => Self::Image(rest(map)?),
            "text" => Self::Text(rest(map)?),
            "table" => Self::Table(rest(map)?),
            "unknown" => {
                let mut kind = None;
                while let Some(key) = map.next_key::<String>()? {
                    if key == "kind" {
                        kind = Some(map.next_value::<Value>()?);
                    } else {
                        map.next_value::<IgnoredAny>()?;
                    }
                }
                Self::Unknown(feature_name(kind.as_ref().and_then(Value::as_str).unwrap_or("unknown")))
            }
            _ => {
                skip(map)?;
                Self::Unknown(feature_name(name))
            }
        })
    }
}

impl<'de> Deserialize<'de> for KindIn {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        tagged(deserializer)
    }
}

/// A node's fallback. A fallback is known by its key; any other form is one this crate does not
/// know, and counts as none.
enum FallbackIn {
    Nodes(Vec<NodeId>),
    Image { asset: AssetId, transform: Affine },
    Unknown,
}

impl<'de> Deserialize<'de> for FallbackIn {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        budget::buffered(
            || Value::deserialize(deserializer),
            |value| {
                Ok(if value.get("nodes").is_some() {
                    Self::Nodes(NodesFallbackIn::deserialize(Counted(value)).map_err(de::Error::custom)?.nodes)
                } else if value.get("asset").is_some() {
                    let image = ImageFallbackIn::deserialize(Counted(value)).map_err(de::Error::custom)?;
                    Self::Image { asset: image.asset, transform: image.transform.unwrap_or(Affine::IDENTITY) }
                } else {
                    Self::Unknown
                })
            },
        )
    }
}

/// The parts of a node's kind that [`Limits::anchors`] and [`Limits::cells`] count, borrowed from a
/// [`NodeKind`] when encoding or a [`KindIn`] when decoding, so both count them the same way.
enum Contents<'a> {
    Path(&'a Path),
    Image(&'a Image),
    Text(&'a Text),
    Table(&'a Table),
    Other,
}

impl<'a> From<&'a NodeKind> for Contents<'a> {
    fn from(kind: &'a NodeKind) -> Self {
        match kind {
            NodeKind::Path(path) => Self::Path(path),
            NodeKind::Image(image) => Self::Image(image),
            NodeKind::Text(text) => Self::Text(text),
            NodeKind::Table(table) => Self::Table(table),
            NodeKind::Group(_) | NodeKind::Unknown { .. } => Self::Other,
        }
    }
}

impl<'a> From<&'a KindIn> for Contents<'a> {
    fn from(kind: &'a KindIn) -> Self {
        match kind {
            KindIn::Path(path) => Self::Path(path),
            KindIn::Image(image) => Self::Image(image),
            KindIn::Text(text) => Self::Text(text),
            KindIn::Table(table) => Self::Table(table),
            KindIn::Group(_) | KindIn::Unknown(_) => Self::Other,
        }
    }
}

impl Contents<'_> {
    fn anchors(&self) -> usize {
        let subpaths = match self {
            Self::Path(path) => path.subpaths.as_slice(),
            Self::Image(Image { clip: Some(clip), .. }) => clip.subpaths.as_slice(),
            Self::Text(Text { frame: Frame::Area { path }, .. }) => path.as_slice(),
            Self::Text(Text { frame: Frame::OnPath { path, .. }, .. }) => std::slice::from_ref(path),
            _ => &[],
        };
        subpaths.iter().map(|s| s.anchors.len()).sum()
    }

    fn cells(&self) -> usize {
        match self {
            Self::Table(table) => table.cells.len(),
            _ => 0,
        }
    }
}

impl NodeIn {
    /// The ids this entry lists: group children, then fallback nodes.
    fn members(&self) -> impl Iterator<Item = NodeId> + '_ {
        let children = match &self.kind {
            KindIn::Group(g) => g.children.as_slice(),
            _ => &[],
        };
        let fallback = match &self.fallback {
            Some(FallbackIn::Nodes(nodes)) => nodes.as_slice(),
            _ => &[],
        };
        children.iter().chain(fallback).copied()
    }

    fn into_node(self, take: &mut impl FnMut(NodeId) -> Result<Node, Error>) -> Result<Node, Error> {
        let kind = match self.kind {
            KindIn::Group(g) => NodeKind::Group(Group {
                children: g.children.into_iter().map(&mut *take).collect::<Result<_, _>>()?,
                clip: g.clip,
                isolate: g.isolate,
                knockout: g.knockout,
            }),
            KindIn::Path(path) => NodeKind::Path(path),
            KindIn::Image(image) => NodeKind::Image(image),
            KindIn::Text(text) => NodeKind::Text(text),
            KindIn::Table(table) => NodeKind::Table(table),
            KindIn::Unknown(kind) => NodeKind::Unknown { kind },
        };
        let fallback = match self.fallback {
            None | Some(FallbackIn::Unknown) => None,
            Some(FallbackIn::Nodes(nodes)) => Some(Fallback::Nodes(nodes.into_iter().map(&mut *take).collect::<Result<_, _>>()?)),
            Some(FallbackIn::Image { asset, transform }) => Some(Fallback::Image { asset, transform }),
        };
        Ok(Node {
            id: self.id,
            name: self.name,
            visible: self.visible,
            locked: self.locked,
            opacity: self.opacity,
            blend: self.blend,
            transform: self.transform,
            requires: self.requires,
            fallback,
            kind,
        })
    }
}

/// Refuse a payload of `nodes` nodes (fallback nodes and inline tables included) and `assets`
/// assets over [`Limits::nodes`] or [`Limits::assets`], and one whose stories or node `contents` go
/// over the other count limits. [`encode`] counts from the model and [`decode`] from the document
/// it read, both through this.
fn payload_limits<'a>(
    nodes: usize,
    assets: usize,
    stories: &[Story],
    contents: impl IntoIterator<Item = Contents<'a>>,
    limits: &Limits,
) -> Result<(), Error> {
    within(Limit::Nodes, nodes, limits.nodes)?;
    within(Limit::Assets, assets, limits.assets)?;
    story_limits(stories, limits)?;
    node_limits(contents, limits)
}

/// Refuse the nodes once their anchors pass [`Limits::anchors`] or their table cells pass
/// [`Limits::cells`].
fn node_limits<'a>(contents: impl IntoIterator<Item = Contents<'a>>, limits: &Limits) -> Result<(), Error> {
    let (mut anchors, mut cells) = (0usize, 0usize);
    for node in contents {
        anchors = anchors.saturating_add(node.anchors());
        cells = cells.saturating_add(node.cells());
        within(Limit::Anchors, anchors, limits.anchors)?;
        within(Limit::Cells, cells, limits.cells)?;
    }
    Ok(())
}

/// Refuse the stories once their text bytes pass [`Limits::text_bytes`] or their runs and
/// paragraphs pass [`Limits::runs`].
fn story_limits(stories: &[Story], limits: &Limits) -> Result<(), Error> {
    let (mut text_bytes, mut runs) = (0usize, 0usize);
    for story in stories {
        text_bytes = text_bytes.saturating_add(story.text.len());
        runs = runs.saturating_add(story.runs.len()).saturating_add(story.paragraphs.len());
        within(Limit::TextBytes, text_bytes, limits.text_bytes)?;
        within(Limit::Runs, runs, limits.runs)?;
    }
    Ok(())
}

fn collect_assets(declared: BTreeMap<AssetId, AssetIn>, read: Vec<(String, Vec<u8>)>) -> Result<Assets, Error> {
    let mut read: HashMap<String, Vec<u8>> = read.into_iter().collect();
    let mut assets = Assets::default();
    for (id, entry) in declared {
        let bytes = read.remove(&id.to_string()).ok_or(Error::MissingAsset(id))?;
        assets.insert(id, Asset { mime: entry.mime, bytes });
    }
    Ok(assets)
}

/// The node tree [`build_tree`] makes.
struct Tree {
    /// The top-level nodes.
    nodes: Vec<Node>,
    /// The tables paragraphs name, in story and paragraph order.
    inline_tables: Vec<Node>,
    /// The ids of the nodes nothing lists.
    unreached: HashSet<NodeId>,
}

/// Which entries of the flat list have been listed, and the order they were reached in.
struct Listing<'a> {
    table: &'a [NodeIn],
    index: HashMap<NodeId, usize>,
    listed: Vec<bool>,
    order: Vec<usize>,
}

impl Listing<'_> {
    /// The entry `id` names, marked as listed; refused if no entry has it or it was listed before.
    fn claim(&mut self, id: NodeId) -> Result<usize, Error> {
        let i = *self.index.get(&id).ok_or(Error::MissingNode(id))?;
        match self.listed.get_mut(i) {
            Some(seen) if !*seen => {
                *seen = true;
                Ok(i)
            }
            _ => Err(Error::NodeListedTwice(id)),
        }
    }

    /// Reach the entries on `stack` and their members, checking depth before any node is built.
    fn reach(&mut self, mut stack: Vec<(usize, usize)>, max_depth: usize) -> Result<(), Error> {
        while let Some((i, depth)) = stack.pop() {
            within(Limit::Depth, depth, max_depth)?;
            self.order.push(i);
            let entry = self.table.get(i).ok_or_else(|| Error::Json("node index out of range".into()))?;
            for id in entry.members() {
                stack.push((self.claim(id)?, depth + 1));
            }
        }
        Ok(())
    }
}

/// Turn the flat list into the tree under `roots` and the inline tables the stories' paragraphs
/// name. Every listed id must name a node and be listed once, so the nodes reached form a tree;
/// nodes nothing lists (members of an unknown kind or of a fallback of an unknown form) are left
/// out, and their ids returned. Depth is checked while walking, before any node is built.
fn build_tree(table: Vec<NodeIn>, roots: &[NodeId], stories: &[Story], max_depth: usize) -> Result<Tree, Error> {
    let mut index = HashMap::with_capacity(table.len());
    for (i, entry) in table.iter().enumerate() {
        if index.insert(entry.id, i).is_some() {
            return Err(Error::DuplicateNode(entry.id));
        }
    }
    let mut listing = Listing { table: &table, index, listed: vec![false; table.len()], order: Vec::new() };
    let stack = roots.iter().rev().map(|id| Ok((listing.claim(*id)?, 0))).collect::<Result<Vec<(usize, usize)>, Error>>()?;
    listing.reach(stack, max_depth)?;
    let mut inline = Vec::new();
    let mut stack = Vec::new();
    for (s, story) in stories.iter().enumerate() {
        for (_, id) in story.tables() {
            let i = listing.claim(id).map_err(|e| match e {
                Error::MissingNode(_) => Error::InlineTableMissing { story: StoryId(table_id(s)), node: id },
                _ if inline.contains(&id) => Error::InlineTableNamedTwice(id),
                _ => Error::InlineTablePlaced(id),
            })?;
            inline.push(id);
            stack.push((i, 0));
        }
    }
    listing.reach(stack, max_depth)?;
    let Listing { index, listed, order, .. } = listing;
    let unreached = table.iter().zip(&listed).filter(|(_, seen)| !**seen).map(|(entry, _)| entry.id).collect();
    // Members come after their owner in `order`, so building it backwards builds them first.
    let mut entries: Vec<Option<NodeIn>> = table.into_iter().map(Some).collect();
    let mut built: Vec<Option<Node>> = std::iter::repeat_with(|| None).take(entries.len()).collect();
    let take = |built: &mut Vec<Option<Node>>, id: NodeId| {
        index.get(&id).and_then(|i| built.get_mut(*i)).and_then(Option::take).ok_or(Error::MissingNode(id))
    };
    for i in order.into_iter().rev() {
        let entry = entries.get_mut(i).and_then(Option::take).ok_or_else(|| Error::Json("node built twice".into()))?;
        let node = entry.into_node(&mut |id| take(&mut built, id))?;
        if let Some(slot) = built.get_mut(i) {
            *slot = Some(node);
        }
    }
    let nodes = roots.iter().map(|id| take(&mut built, *id)).collect::<Result<_, _>>()?;
    let inline_tables = inline.iter().map(|id| take(&mut built, *id)).collect::<Result<_, _>>()?;
    Ok(Tree { nodes, inline_tables, unreached })
}

/// Visit every node under `roots` before its members: group children, then fallback nodes. The
/// flag is whether the node sits inside a fallback, and the depth how many groups and fallbacks it
/// sits inside, as [`Limits::depth`] counts it.
fn walk<'a>(roots: &'a [Node], mut visit: impl FnMut(&'a Node, bool, usize) -> Result<(), Error>) -> Result<(), Error> {
    let mut stack: Vec<(&Node, bool, usize)> = roots.iter().rev().map(|n| (n, false, 0)).collect();
    while let Some((node, in_fallback, depth)) = stack.pop() {
        visit(node, in_fallback, depth)?;
        if let Some(Fallback::Nodes(nodes)) = &node.fallback {
            stack.extend(nodes.iter().rev().map(|n| (n, true, depth + 1)));
        }
        if let NodeKind::Group(g) = &node.kind {
            stack.extend(g.children.iter().rev().map(|n| (n, in_fallback, depth + 1)));
        }
    }
    Ok(())
}

/// [`walk`] the top-level nodes, then the inline tables.
fn walk_all<'a>(payload: &'a Payload, mut visit: impl FnMut(&'a Node, bool, usize) -> Result<(), Error>) -> Result<(), Error> {
    walk(&payload.nodes, &mut visit)?;
    walk(&payload.inline_tables, visit)
}

/// Check the references and rules that serde cannot: ids resolve, node ids are unique, colours
/// have their space's component count, a gradient's stops share one colour space, fallback nodes
/// have no fallback, requirements, text or tables, stories' runs and paragraphs match their text,
/// stories and text nodes list each other, tables' cells fill their grids, and inline tables keep
/// their rules. A story may also
/// list nodes of unknown kinds and the ids in `unreached`, which decoding takes out of its frames.
fn validate(payload: &Payload, unreached: &HashSet<NodeId>) -> Result<(), Error> {
    let refs = Refs(payload);
    for profile in &payload.profiles {
        if let Some(asset) = profile.bytes {
            refs.asset(asset)?;
        }
    }
    for swatch in &payload.swatches {
        refs.paint(&swatch.paint)?;
    }
    for style in &payload.char_styles {
        refs.char_attrs(&style.attrs)?;
    }
    for attrs in payload.para_styles.iter().filter_map(|style| style.char.as_ref()) {
        refs.char_attrs(attrs)?;
    }
    for (i, story) in payload.stories.iter().enumerate() {
        check_story(table_id(i), story, &refs)?;
    }
    let mut ids = HashSet::new();
    let mut texts = Vec::new();
    let mut unknown = unreached.clone();
    let mut cell_stories = HashSet::new();
    walk_all(payload, |node, in_fallback, _| {
        if !ids.insert(node.id) {
            return Err(Error::DuplicateNode(node.id));
        }
        if in_fallback {
            fallback_node(node)?;
        }
        if let Some(Fallback::Image { asset, .. }) = &node.fallback {
            refs.asset(*asset)?;
        }
        match &node.kind {
            NodeKind::Path(path) => {
                path.fills.iter().try_for_each(|paint| refs.paint(paint))?;
                path.strokes.iter().try_for_each(|stroke| refs.paint(&stroke.paint))?;
            }
            NodeKind::Image(image) => refs.asset(image.asset)?,
            NodeKind::Text(text) => {
                refs.story(text.story)?;
                texts.push((node.id, text.story));
            }
            NodeKind::Table(table) => check_table(node.id, table, &refs, &mut cell_stories)?,
            NodeKind::Unknown { .. } => {
                unknown.insert(node.id);
            }
            NodeKind::Group(_) => {}
        }
        Ok(())
    })?;
    check_frames(&payload.stories, &texts, &unknown)?;
    check_inline_tables(payload, &ids, &cell_stories)
}

/// Each paragraph that names a table names a node of [`Payload::inline_tables`] that no other
/// paragraph names, and its text is exactly [`Paragraph::TABLE_TEXT`]; no story a cell holds
/// (`cell_stories`) names a table; and each inline table is a table without a transform that a
/// paragraph names. `ids` holds every node's id.
fn check_inline_tables(payload: &Payload, ids: &HashSet<NodeId>, cell_stories: &HashSet<StoryId>) -> Result<(), Error> {
    let inline: HashSet<NodeId> = payload.inline_tables.iter().map(|node| node.id).collect();
    let mut named = HashSet::new();
    for (s, story) in payload.stories.iter().enumerate() {
        let id = StoryId(table_id(s));
        let ranges = story.paragraph_ranges();
        for (paragraph, node) in story.tables() {
            if cell_stories.contains(&id) {
                return Err(Error::InlineTableInCell(id));
            }
            if !inline.contains(&node) {
                return Err(if ids.contains(&node) { Error::InlineTablePlaced(node) } else { Error::InlineTableMissing { story: id, node } });
            }
            if !named.insert(node) {
                return Err(Error::InlineTableNamedTwice(node));
            }
            if ranges.get(paragraph).and_then(|range| story.text.get(range.clone())) != Some(Paragraph::TABLE_TEXT) {
                return Err(Error::InlineTableText { story: id, paragraph });
            }
        }
    }
    for node in &payload.inline_tables {
        if !matches!(node.kind, NodeKind::Table(_)) {
            return Err(Error::InlineTableNotTable(node.id));
        }
        if node.transform.is_some() {
            return Err(Error::InlineTableTransform(node.id));
        }
        if !named.contains(&node.id) {
            return Err(Error::InlineTableUnnamed(node.id));
        }
    }
    Ok(())
}

/// A node inside a fallback has no fallback, requirements, text or table.
fn fallback_node(node: &Node) -> Result<(), Error> {
    if node.fallback.is_some() {
        Err(Error::NestedFallback(node.id))
    } else if !node.requires.is_empty() {
        Err(Error::FallbackRequires(node.id))
    } else if matches!(node.kind, NodeKind::Text(_)) {
        Err(Error::FallbackText(node.id))
    } else if matches!(node.kind, NodeKind::Table(_)) {
        Err(Error::FallbackTable(node.id))
    } else {
        Ok(())
    }
}

fn table_id(index: usize) -> u32 {
    u32::try_from(index).unwrap_or(u32::MAX)
}

/// Runs cover the text and end on character boundaries, there is one paragraph per line, and
/// every attribute's references resolve.
fn check_story(id: u32, story: &Story, refs: &Refs<'_>) -> Result<(), Error> {
    let id = StoryId(id);
    let mut end = 0usize;
    for run in &story.runs {
        end = end.saturating_add(run.len);
        if end > story.text.len() {
            return Err(Error::RunLengths(id));
        }
        if !story.text.is_char_boundary(end) {
            return Err(Error::RunBoundary(id));
        }
        refs.char_style(run.style)?;
        refs.char_attrs(&run.attrs)?;
    }
    if end != story.text.len() {
        return Err(Error::RunLengths(id));
    }
    let expected = story.text.bytes().filter(|b| *b == b'\n').count() + 1;
    if story.paragraphs.len() != expected {
        return Err(Error::Paragraphs { story: id, expected, found: story.paragraphs.len() });
    }
    story.paragraphs.iter().try_for_each(|p| refs.para_style(p.style))
}

/// A table has one cell per grid position; each cell's format exists; each cell that is not covered
/// spans only positions inside the grid that no other cell spans, and those positions hold covered
/// cells; a covered cell sits inside a span and has no story or span of its own; each cell's story
/// exists, has no frames and is held by no other cell (`stories` collects them over the payload);
/// and the formats' paints resolve.
fn check_table(node: NodeId, table: &Table, refs: &Refs<'_>, stories: &mut HashSet<StoryId>) -> Result<(), Error> {
    let (rows, columns) = (table.rows.len(), table.columns.len());
    let expected = rows.saturating_mul(columns);
    if table.cells.len() != expected {
        return Err(Error::TableCells { node, expected, found: table.cells.len() });
    }
    for format in &table.formats {
        format.fills.iter().try_for_each(|paint| refs.paint(paint))?;
        borders(&format.borders).try_for_each(|stroke| refs.paint(&stroke.paint))?;
    }
    let mut spanned = vec![false; expected];
    for (i, cell) in table.cells.iter().enumerate() {
        let (row, column) = (i / columns, i % columns);
        let overlap = |row: usize, column: usize| Error::CellsOverlap { node, row, column };
        if let Some(format) = cell.format
            && !in_table(format.0, table.formats.len())
        {
            return Err(Error::MissingCellFormat { node, format });
        }
        // A span reaches right and down, so in row-major order every covered cell comes after the
        // cell whose span covers it.
        if cell.covered {
            let single = cell.row_span.get() == 1 && cell.col_span.get() == 1;
            if cell.story.is_some() || !single || !spanned.get(i).is_some_and(|s| *s) {
                return Err(overlap(row, column));
            }
            continue;
        }
        if let Some(story) = cell.story {
            refs.story(story)?;
            if !stories.insert(story) {
                return Err(Error::CellStoryUsedTwice(story));
            }
            if usize::try_from(story.0).ok().and_then(|s| refs.0.stories.get(s)).is_some_and(|s| !s.frames.is_empty()) {
                return Err(Error::CellStoryHasFrames(story));
            }
        }
        let end = |start: usize, span: std::num::NonZeroU32, max: usize| {
            usize::try_from(span.get()).ok().and_then(|span| start.checked_add(span)).filter(|end| *end <= max)
        };
        let (Some(row_end), Some(column_end)) = (end(row, cell.row_span, rows), end(column, cell.col_span, columns)) else {
            return Err(Error::SpanOutsideGrid { node, row, column });
        };
        for r in row..row_end {
            for c in column..column_end {
                let at = r * columns + c;
                let own = (r, c) == (row, column);
                match spanned.get_mut(at) {
                    Some(seen) if !*seen && (own || table.cells.get(at).is_some_and(|cell| cell.covered)) => *seen = true,
                    _ => return Err(overlap(r, c)),
                }
            }
        }
    }
    Ok(())
}

fn borders(borders: &CellBorders) -> impl Iterator<Item = &Stroke> {
    [&borders.top, &borders.right, &borders.bottom, &borders.left].into_iter().flatten()
}

/// Every frame a story lists is a text node naming that story, listed once, or one of `unknown`
/// (nodes of unknown kinds, and nodes the tree does not reach), and every text node (`texts`, in
/// walk order) is listed.
fn check_frames(stories: &[Story], texts: &[(NodeId, StoryId)], unknown: &HashSet<NodeId>) -> Result<(), Error> {
    let mut listed: HashMap<NodeId, (StoryId, bool)> = texts.iter().map(|(node, story)| (*node, (*story, false))).collect();
    for (i, story) in stories.iter().enumerate() {
        let id = StoryId(table_id(i));
        for node in &story.frames {
            match listed.get_mut(node) {
                Some((named, seen)) if *named == id => {
                    if std::mem::replace(seen, true) {
                        return Err(Error::FrameListedTwice { story: id, node: *node });
                    }
                }
                None if unknown.contains(node) => {}
                _ => return Err(Error::StoryFrame { story: id, node: *node }),
            }
        }
    }
    match texts.iter().find(|(node, _)| listed.get(node).is_some_and(|(_, seen)| !seen)) {
        Some((node, _)) => Err(Error::UnlistedFrame(*node)),
        None => Ok(()),
    }
}

/// Refuse infinite and NaN numbers, which serde_json would write as `null`.
fn finite(payload: &Payload) -> Result<(), Error> {
    let header = payload.page.is_none_or(Size::is_finite)
        && payload.bounds.is_none_or(|b| b.is_finite())
        && payload.swatches.iter().all(|s| paint_finite(&s.paint))
        && payload.fonts.iter().all(|f| f.weight.is_finite() && f.width.is_finite())
        && payload.char_styles.iter().all(|s| char_attrs_finite(&s.attrs))
        && payload.para_styles.iter().all(|s| para_attrs_finite(&s.attrs) && s.char.as_ref().is_none_or(char_attrs_finite))
        && payload
            .stories
            .iter()
            .all(|s| s.runs.iter().all(|r| char_attrs_finite(&r.attrs)) && s.paragraphs.iter().all(|p| para_attrs_finite(&p.attrs)));
    if !header {
        return Err(Error::NonFinite { node: None });
    }
    walk_all(payload, |node, _, _| if node_finite(node) { Ok(()) } else { Err(Error::NonFinite { node: Some(node.id) }) })
}

fn node_finite(node: &Node) -> bool {
    let own = match &node.kind {
        NodeKind::Path(path) => subpaths_finite(&path.subpaths) && path.fills.iter().all(paint_finite) && path.strokes.iter().all(stroke_finite),
        NodeKind::Image(image) => image.clip.as_ref().is_none_or(|clip| subpaths_finite(&clip.subpaths)),
        NodeKind::Text(text) => text_finite(text),
        NodeKind::Table(table) => table_finite(table),
        NodeKind::Group(_) | NodeKind::Unknown { .. } => true,
    };
    // Decoding draws a rendered fallback with the node's transform times the fallback's, so the
    // product must be finite too: a decoded payload always encodes again.
    let fallback = match &node.fallback {
        Some(Fallback::Image { transform, .. }) => (node.transform.unwrap_or(Affine::IDENTITY) * *transform).is_finite(),
        _ => true,
    };
    own && fallback && node.opacity.is_finite() && node.transform.is_none_or(|t| t.is_finite())
}

fn stroke_finite(s: &Stroke) -> bool {
    let heads = [s.arrowheads.start, s.arrowheads.end].iter().flatten().all(|head| head.scale.is_finite());
    heads && paint_finite(&s.paint) && s.width.is_finite() && s.miter.is_finite() && s.dash_offset.is_finite() && s.dash.iter().all(|d| d.is_finite())
}

fn text_finite(text: &Text) -> bool {
    let frame = match &text.frame {
        Frame::Point { origin } => origin.is_finite(),
        Frame::Area { path } => subpaths_finite(path),
        Frame::OnPath { path, start, end, .. } => subpaths_finite(std::slice::from_ref(path)) && start.is_finite() && end.is_finite(),
        Frame::Unknown => true,
    };
    let baseline = match text.first_baseline {
        FirstBaseline::Fixed { offset } => offset.is_finite(),
        _ => true,
    };
    frame && baseline && text.gutter.is_finite() && insets_finite(&text.insets)
}

fn insets_finite(i: &Insets) -> bool {
    [i.top, i.right, i.bottom, i.left].iter().all(|v| v.is_finite())
}

/// The sizes, their sums (the table's width and height, which explode draws) and the formats are
/// finite.
fn table_finite(table: &Table) -> bool {
    table.columns.iter().all(|w| w.is_finite())
        && table.rows.iter().all(|r| r.height.is_finite())
        && table.width().is_finite()
        && table.height().is_finite()
        && table.formats.iter().all(|f| f.fills.iter().all(paint_finite) && borders(&f.borders).all(stroke_finite) && insets_finite(&f.insets))
}

fn char_attrs_finite(a: &CharAttrs) -> bool {
    let leading = match a.leading {
        Leading::Points(pt) => pt.is_finite(),
        Leading::Auto | Leading::Unknown => true,
    };
    leading
        && [a.size, a.tracking, a.baseline_shift, a.horizontal_scale, a.vertical_scale, a.stroke_width].iter().all(|v| v.is_finite())
        && paint_finite(&a.fill)
        && paint_finite(&a.stroke)
        && a.variations.values().all(|v| v.is_finite())
}

fn para_attrs_finite(a: &ParaAttrs) -> bool {
    [a.first_indent, a.start_indent, a.end_indent, a.space_before, a.space_after].iter().all(|v| v.is_finite())
        && a.tabs.iter().all(|t| t.position.is_finite())
}

fn subpaths_finite(subpaths: &[SubPath]) -> bool {
    subpaths.iter().flat_map(|s| s.anchors.iter()).all(|a| a.p.is_finite() && a.h_in.is_finite() && a.h_out.is_finite())
}

fn colour_finite(colour: &Colour) -> bool {
    colour.components.iter().all(|c| c.is_finite())
}

fn paint_finite(paint: &Paint) -> bool {
    match paint {
        Paint::Solid(s) => colour_finite(&s.colour) && s.opacity.is_finite() && s.tint.is_none_or(f64::is_finite),
        Paint::Gradient(g) => {
            g.start.is_finite()
                && g.end.is_finite()
                && g.focal.is_none_or(|p| p.is_finite())
                && g.transform.is_none_or(|t| t.is_finite())
                && g.stops.iter().all(|s| colour_finite(&s.colour) && s.offset.is_finite() && s.opacity.is_finite() && s.midpoint.is_finite())
        }
        Paint::None | Paint::Unknown => true,
    }
}

struct Refs<'a>(&'a Payload);

impl Refs<'_> {
    fn asset(&self, id: AssetId) -> Result<(), Error> {
        self.0.assets.get(id).map(drop).ok_or(Error::MissingAsset(id))
    }

    fn swatch(&self, id: Option<SwatchId>) -> Result<(), Error> {
        match id {
            Some(id) if !in_table(id.0, self.0.swatches.len()) => Err(Error::MissingSwatch(id)),
            _ => Ok(()),
        }
    }

    fn font(&self, id: FontId) -> Result<(), Error> {
        if in_table(id.0, self.0.fonts.len()) { Ok(()) } else { Err(Error::MissingFont(id)) }
    }

    fn story(&self, id: StoryId) -> Result<(), Error> {
        if in_table(id.0, self.0.stories.len()) { Ok(()) } else { Err(Error::MissingStory(id)) }
    }

    fn char_style(&self, id: Option<CharStyleId>) -> Result<(), Error> {
        match id {
            Some(id) if !in_table(id.0, self.0.char_styles.len()) => Err(Error::MissingCharStyle(id)),
            _ => Ok(()),
        }
    }

    fn para_style(&self, id: Option<ParaStyleId>) -> Result<(), Error> {
        match id {
            Some(id) if !in_table(id.0, self.0.para_styles.len()) => Err(Error::MissingParaStyle(id)),
            _ => Ok(()),
        }
    }

    fn char_attrs(&self, attrs: &CharAttrs) -> Result<(), Error> {
        self.font(attrs.font)?;
        self.paint(&attrs.fill)?;
        self.paint(&attrs.stroke)
    }

    fn colour(&self, colour: &Colour) -> Result<(), Error> {
        if let Some(id) = colour.profile
            && !in_table(id.0, self.0.profiles.len())
        {
            return Err(Error::MissingProfile(id));
        }
        match colour.space.components() {
            Some(n) if n != colour.components.len() => Err(Error::Components { space: colour.space, found: colour.components.len() }),
            _ => Ok(()),
        }
    }

    fn paint(&self, paint: &Paint) -> Result<(), Error> {
        match paint {
            Paint::Solid(solid) => {
                self.swatch(solid.swatch)?;
                self.colour(&solid.colour)
            }
            Paint::Gradient(gradient) => {
                self.swatch(gradient.swatch)?;
                let space = |c: &Colour| (c.space, c.profile);
                if let Some(first) = gradient.stops.first()
                    && gradient.stops.iter().any(|stop| space(&stop.colour) != space(&first.colour))
                {
                    return Err(Error::MixedGradientSpaces);
                }
                gradient.stops.iter().try_for_each(|stop| self.colour(&stop.colour))
            }
            Paint::None | Paint::Unknown => Ok(()),
        }
    }
}

fn in_table(index: u32, len: usize) -> bool {
    usize::try_from(index).is_ok_and(|i| i < len)
}
