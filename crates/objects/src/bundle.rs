//! Encoding a [`Payload`] as a craft-objects bundle and decoding one.
//!
//! The bundle is a ZIP archive written through `craft-document-bundle`: a stored `mimetype` entry
//! ([`crate::MIME`]), the bundle's `meta.json`, `objects.json`, and one `assets/<id>.<ext>` entry
//! per embedded file, stored as given.
//!
//! `objects.json` keeps its nesting shallow: `nodes` is a flat list of every node, groups and
//! fallbacks list their members by id, and `roots` lists the top-level nodes. Its JSON nesting
//! stays the same however deeply groups nest, so nesting depth is a property of the node graph,
//! which [`decode`] checks against [`Limits::depth`] without recursion.

use std::collections::{BTreeMap, HashMap, HashSet};

use craft_document_bundle::Spec;
use kurbo::{Affine, Rect, Size};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::Error;
use crate::limits::{Limit, Limits};
use crate::model::{
    Asset, AssetId, Assets, BlendMode, Colour, Fallback, Font, Generator, Group, Image, Node, NodeId, NodeKind, Paint, Path, Payload, Profile,
    Source, Swatch, SwatchId, VERSION, Version,
};
use crate::wire::{is_default, is_false, is_one, is_true, one, yes};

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

/// Encode `payload` as a bundle. The same payload always gives the same bytes.
///
/// The payload is checked as [`decode`] checks it (references, node ids, colour components,
/// fallbacks), and every number must be finite, so what encodes also decodes; the decode limits
/// are not applied.
pub fn encode(payload: &Payload) -> Result<Vec<u8>, Error> {
    validate(payload)?;
    finite(payload)?;
    if let Some((id, _)) = payload.assets.iter().find(|(_, asset)| asset.bytes.is_empty()) {
        return Err(Error::EmptyAsset(id));
    }
    let mut nodes = Vec::new();
    walk(&payload.nodes, |node, _| {
        nodes.push(NodeOut::new(node));
        Ok(())
    })?;
    let document = DocumentOut {
        version: VERSION,
        generator: &payload.generator,
        source: payload.source.as_ref(),
        page: payload.page,
        bounds: payload.bounds,
        profiles: &payload.profiles,
        swatches: &payload.swatches,
        fonts: &payload.fonts,
        assets: payload.assets.iter().map(|(id, asset)| (id, AssetOut { mime: &asset.mime })).collect(),
        roots: payload.nodes.iter().map(|node| node.id).collect(),
        nodes,
    };
    let json = serde_json::to_vec(&document)?;
    let ids: Vec<String> = payload.assets.iter().map(|(id, _)| id.to_string()).collect();
    let assets: Vec<craft_document_bundle::Asset<'_>> =
        payload.assets.iter().zip(&ids).map(|((_, asset), id)| craft_document_bundle::Asset { id, mime: &asset.mime, data: &asset.bytes }).collect();
    let generator = format!("{} {}", payload.generator.app, payload.generator.version);
    craft_document_bundle::write(&json, VERSION.major, generator.trim(), None, &assets, &[], SPEC).map_err(Error::Bundle)
}

/// Decode a bundle within `limits`.
///
/// A payload of a later minor version decodes: unknown fields are skipped, and unknown enum
/// values and node kinds become their `Unknown` variants. Another major version, bytes that are
/// not a craft-objects bundle, a payload over a limit, and a payload whose references do not
/// resolve are refused.
pub fn decode(bytes: &[u8], limits: &Limits) -> Result<Payload, Error> {
    if !craft_document_bundle::starts_with_mimetype(bytes, SPEC) {
        return Err(Error::NotObjects);
    }
    let package = craft_document_bundle::read_with_limits(bytes, VERSION.major, SPEC, limits.bundle).map_err(|e| match e {
        craft_document_bundle::Error::TooNew(major) => Error::Major(major),
        e => Error::Bundle(e),
    })?;
    let mut document = package.document;
    let object = document.as_object_mut().ok_or_else(|| Error::Json("the document is not an object".into()))?;
    let version: Version = serde_json::from_value(object.remove("version").unwrap_or_default())?;
    if version.major != VERSION.major {
        return Err(Error::Major(version.major.into()));
    }
    let nodes = match object.remove("nodes") {
        Some(Value::Array(nodes)) => nodes,
        None => Vec::new(),
        Some(_) => return Err(Error::Json("nodes is not a list".into())),
    };
    within(Limit::Nodes, nodes.len(), limits.nodes)?;
    let header: DocumentIn = serde_json::from_value(document)?;
    within(Limit::Assets, header.assets.len(), limits.assets)?;
    let table = parse_nodes(nodes, limits.anchors)?;
    let assets = collect_assets(header.assets, package.assets)?;
    let nodes = build_tree(table, &header.roots, limits.depth)?;
    let payload = Payload {
        version,
        generator: header.generator,
        source: header.source,
        page: header.page,
        bounds: header.bounds,
        profiles: header.profiles,
        swatches: header.swatches,
        fonts: header.fonts,
        nodes,
        assets,
    };
    validate(&payload)?;
    Ok(payload)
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
        #[serde(skip_serializing_if = "is_false")]
        clip: bool,
        #[serde(skip_serializing_if = "is_false")]
        isolate: bool,
        #[serde(skip_serializing_if = "is_false")]
        knockout: bool,
    },
    Path(&'a Path),
    Image(&'a Image),
    Unknown {
        kind: &'a str,
    },
}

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
    assets: BTreeMap<AssetId, AssetIn>,
    #[serde(default)]
    roots: Vec<NodeId>,
}

#[derive(Deserialize)]
struct AssetIn {
    mime: String,
}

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
    #[serde(default)]
    fallback: Option<FallbackIn>,
    kind: Value,
}

#[derive(Deserialize)]
struct FallbackIn {
    #[serde(default)]
    nodes: Option<Vec<NodeId>>,
    #[serde(default)]
    asset: Option<AssetId>,
    #[serde(default)]
    transform: Option<Affine>,
}

#[derive(Deserialize)]
struct GroupIn {
    #[serde(default)]
    children: Vec<NodeId>,
    #[serde(default)]
    clip: bool,
    #[serde(default)]
    isolate: bool,
    #[serde(default)]
    knockout: bool,
}

enum KindIn {
    Group(GroupIn),
    Path(Path),
    Image(Image),
    Unknown(String),
}

enum FallbackRef {
    Nodes(Vec<NodeId>),
    Image { asset: AssetId, transform: Affine },
}

/// One entry of the flat node list, with its members still as ids.
struct Entry {
    head: NodeIn,
    kind: KindIn,
    fallback: Option<FallbackRef>,
}

impl Entry {
    fn parse(value: Value) -> Result<Self, Error> {
        let mut head: NodeIn = serde_json::from_value(value)?;
        let kind = std::mem::take(&mut head.kind);
        let name = kind.get("type").and_then(Value::as_str).map(str::to_owned);
        let name = name.ok_or_else(|| Error::Json(format!("node {} has no kind type", head.id)))?;
        let kind = match name.as_str() {
            "group" => KindIn::Group(serde_json::from_value(kind)?),
            "path" => KindIn::Path(serde_json::from_value(kind)?),
            "image" => KindIn::Image(serde_json::from_value(kind)?),
            "unknown" => KindIn::Unknown(kind.get("kind").and_then(Value::as_str).unwrap_or("unknown").to_owned()),
            _ => KindIn::Unknown(name),
        };
        let fallback = match head.fallback.take() {
            None => None,
            Some(FallbackIn { nodes: Some(nodes), .. }) => Some(FallbackRef::Nodes(nodes)),
            Some(FallbackIn { asset: Some(asset), transform, .. }) => {
                Some(FallbackRef::Image { asset, transform: transform.unwrap_or(Affine::IDENTITY) })
            }
            Some(_) => return Err(Error::Json(format!("node {}'s fallback has neither nodes nor an asset", head.id))),
        };
        Ok(Self { head, kind, fallback })
    }

    fn anchors(&self) -> usize {
        let subpaths = match &self.kind {
            KindIn::Path(path) => path.subpaths.as_slice(),
            KindIn::Image(Image { clip: Some(clip), .. }) => clip.subpaths.as_slice(),
            _ => &[],
        };
        subpaths.iter().map(|s| s.anchors.len()).sum()
    }

    /// The ids this entry lists: group children, then fallback nodes.
    fn members(&self) -> impl Iterator<Item = NodeId> + '_ {
        let children = match &self.kind {
            KindIn::Group(g) => g.children.as_slice(),
            _ => &[],
        };
        let fallback = match &self.fallback {
            Some(FallbackRef::Nodes(nodes)) => nodes.as_slice(),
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
            KindIn::Unknown(kind) => NodeKind::Unknown { kind },
        };
        let fallback = match self.fallback {
            None => None,
            Some(FallbackRef::Nodes(nodes)) => Some(Fallback::Nodes(nodes.into_iter().map(&mut *take).collect::<Result<_, _>>()?)),
            Some(FallbackRef::Image { asset, transform }) => Some(Fallback::Image { asset, transform }),
        };
        let h = self.head;
        Ok(Node {
            id: h.id,
            name: h.name,
            visible: h.visible,
            locked: h.locked,
            opacity: h.opacity,
            blend: h.blend,
            transform: h.transform,
            fallback,
            kind,
        })
    }
}

/// Parse the flat node list one node at a time, refusing it once its anchors pass `max_anchors`.
fn parse_nodes(nodes: Vec<Value>, max_anchors: usize) -> Result<Vec<Entry>, Error> {
    let mut anchors = 0usize;
    let mut table = Vec::with_capacity(nodes.len());
    for value in nodes {
        let entry = Entry::parse(value)?;
        anchors = anchors.saturating_add(entry.anchors());
        within(Limit::Anchors, anchors, max_anchors)?;
        table.push(entry);
    }
    Ok(table)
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

/// Turn the flat list into the tree under `roots`. Every listed id must name a node and be listed
/// once, so the nodes reached form a tree; nodes nothing lists (members of an unknown kind) are
/// left out. Depth is checked while walking, before any node is built.
fn build_tree(table: Vec<Entry>, roots: &[NodeId], max_depth: usize) -> Result<Vec<Node>, Error> {
    let mut index = HashMap::with_capacity(table.len());
    for (i, entry) in table.iter().enumerate() {
        if index.insert(entry.head.id, i).is_some() {
            return Err(Error::DuplicateNode(entry.head.id));
        }
    }
    let mut listed = vec![false; table.len()];
    let mut claim = |id: NodeId| -> Result<usize, Error> {
        let i = *index.get(&id).ok_or(Error::MissingNode(id))?;
        match listed.get_mut(i) {
            Some(seen) if !*seen => {
                *seen = true;
                Ok(i)
            }
            _ => Err(Error::NodeListedTwice(id)),
        }
    };
    let mut stack = roots.iter().rev().map(|id| Ok((claim(*id)?, 0))).collect::<Result<Vec<(usize, usize)>, Error>>()?;
    let mut order = Vec::new();
    while let Some((i, depth)) = stack.pop() {
        within(Limit::Depth, depth, max_depth)?;
        order.push(i);
        let entry = table.get(i).ok_or_else(|| Error::Json("node index out of range".into()))?;
        for id in entry.members() {
            stack.push((claim(id)?, depth + 1));
        }
    }
    // Members come after their owner in `order`, so building it backwards builds them first.
    let mut entries: Vec<Option<Entry>> = table.into_iter().map(Some).collect();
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
    roots.iter().map(|id| take(&mut built, *id)).collect()
}

/// Visit every node under `roots` before its members: group children, then fallback nodes. The
/// flag is whether the node sits inside a fallback.
fn walk<'a>(roots: &'a [Node], mut visit: impl FnMut(&'a Node, bool) -> Result<(), Error>) -> Result<(), Error> {
    let mut stack: Vec<(&Node, bool)> = roots.iter().rev().map(|n| (n, false)).collect();
    while let Some((node, in_fallback)) = stack.pop() {
        visit(node, in_fallback)?;
        if let Some(Fallback::Nodes(nodes)) = &node.fallback {
            stack.extend(nodes.iter().rev().map(|n| (n, true)));
        }
        if let NodeKind::Group(g) = &node.kind {
            stack.extend(g.children.iter().rev().map(|n| (n, in_fallback)));
        }
    }
    Ok(())
}

/// Check the references and rules that serde cannot: ids resolve, node ids are unique, colours
/// have their space's component count, and fallback nodes have no fallback.
fn validate(payload: &Payload) -> Result<(), Error> {
    let refs = Refs(payload);
    for profile in &payload.profiles {
        if let Some(asset) = profile.bytes {
            refs.asset(asset)?;
        }
    }
    for swatch in &payload.swatches {
        refs.paint(&swatch.paint)?;
    }
    let mut ids = HashSet::new();
    walk(&payload.nodes, |node, in_fallback| {
        if !ids.insert(node.id) {
            return Err(Error::DuplicateNode(node.id));
        }
        match &node.fallback {
            Some(_) if in_fallback => return Err(Error::NestedFallback(node.id)),
            Some(Fallback::Image { asset, .. }) => refs.asset(*asset)?,
            _ => {}
        }
        match &node.kind {
            NodeKind::Path(path) => {
                path.fills.iter().try_for_each(|paint| refs.paint(paint))?;
                path.strokes.iter().try_for_each(|stroke| refs.paint(&stroke.paint))?;
            }
            NodeKind::Image(image) => refs.asset(image.asset)?,
            NodeKind::Group(_) | NodeKind::Unknown { .. } => {}
        }
        Ok(())
    })
}

/// Refuse infinite and NaN numbers, which serde_json would write as `null`.
fn finite(payload: &Payload) -> Result<(), Error> {
    let header = payload.page.is_none_or(Size::is_finite)
        && payload.bounds.is_none_or(|b| b.is_finite())
        && payload.swatches.iter().all(|s| paint_finite(&s.paint))
        && payload.fonts.iter().all(|f| f.weight.is_finite() && f.width.is_finite());
    if !header {
        return Err(Error::NonFinite { node: None });
    }
    walk(&payload.nodes, |node, _| if node_finite(node) { Ok(()) } else { Err(Error::NonFinite { node: Some(node.id) }) })
}

fn node_finite(node: &Node) -> bool {
    let own = match &node.kind {
        NodeKind::Path(path) => {
            subpaths_finite(&path.subpaths)
                && path.fills.iter().all(paint_finite)
                && path.strokes.iter().all(|s| {
                    paint_finite(&s.paint)
                        && s.width.is_finite()
                        && s.miter.is_finite()
                        && s.dash_offset.is_finite()
                        && s.dash.iter().all(|d| d.is_finite())
                })
        }
        NodeKind::Image(image) => image.clip.as_ref().is_none_or(|clip| subpaths_finite(&clip.subpaths)),
        NodeKind::Group(_) | NodeKind::Unknown { .. } => true,
    };
    let fallback = match &node.fallback {
        Some(Fallback::Image { transform, .. }) => transform.is_finite(),
        _ => true,
    };
    own && fallback && node.opacity.is_finite() && node.transform.is_none_or(|t| t.is_finite())
}

fn subpaths_finite(subpaths: &[craft_geom::SubPath]) -> bool {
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
                gradient.stops.iter().try_for_each(|stop| self.colour(&stop.colour))
            }
            Paint::None | Paint::Unknown => Ok(()),
        }
    }
}

fn in_table(index: u32, len: usize) -> bool {
    usize::try_from(index).is_ok_and(|i| i < len)
}
