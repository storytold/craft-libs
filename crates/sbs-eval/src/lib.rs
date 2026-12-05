//! Evaluate the SBS entry graph of an MCMAT v3 material to texture maps.
//!
//! An MCMAT v3 archive ([`craft_mcmat`]) carries one `source.sbs` package and the files under
//! `resources/` it uses. This crate reads the package with [`craft_sbs`], turns the root graph's
//! nodes into a graph of the shared node-graph evaluator ([`craft_material_graph`]) and evaluates
//! it, returning one floating-point RGBA map per output usage (base colour, roughness, metallic,
//! normal, height, opacity, …).
//!
//! It is written to move into craft-libs: no window, no GPU, no knowledge of any one app. What a
//! host does with the maps (colour space, which texture slot) stays with the host.
//!
//! What is understood: the atomic filters MaterialCraft writes — uniform colour, bitmap, blend,
//! levels, HSL, normal from height, blur, transformation, greyscale conversion, channel shuffle,
//! gradient map and pass-through — with their inputs and constant parameters, and the graph's
//! output bridges and their usages. Anything else (curves, library instances, function-driven
//! parameters, other filters) is refused with an [`Error::Unsupported`] naming it, never guessed.
//!
//! Every input is hostile: the archive and the XML are bounded by their readers, and here the
//! node count, the picture size, the number of inputs, parameters and array cells, and the bytes
//! and decoded pixels of the resources are capped before anything is built ([`Limits`]); links
//! that loop are refused by the evaluator.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

use std::collections::{BTreeMap, HashMap, HashSet};

use craft_material_graph::context::{EvalContext, Files};
use craft_material_graph::graph::{Graph, Node};
use craft_sbs::value::{SbsValue, sbs_constant};
use craft_sbs::xml::{child_element, child_value, children_named};
use roxmltree::Node as XmlNode;

/// Bounds on what one material may ask for.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// Most nodes in the entry graph.
    pub max_nodes: usize,
    /// Largest side of the maps, in pixels; a larger graph size is brought down to it.
    pub max_side: u32,
    /// Most bytes of the SBS document.
    pub max_source_bytes: u64,
    /// Most XML nodes in the SBS document.
    pub max_xml_nodes: u32,
    /// Most bytes of all the resources the graph's bitmaps use, together.
    pub max_resource_bytes: u64,
    /// Most pixels of all the graph's bitmaps once decoded, together, as their PNG headers state
    /// them (each decoded pixel takes 16 bytes). A small PNG can decode to a very large picture,
    /// and each bitmap node decodes its picture again, so every node counts.
    pub max_bitmap_pixels: u64,
    /// Most pixels the evaluation may hold at once, estimated before it starts: every node may
    /// keep one map until its last reader is done, each as large as the graph's size or the
    /// largest bitmap, plus the decoded bitmaps. Over it, the graph's size is halved until the
    /// estimate fits; a graph that still does not fit is refused.
    pub max_working_pixels: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            max_nodes: 4096,
            max_side: 2048,
            max_source_bytes: 64 << 20,
            max_xml_nodes: 2_000_000,
            max_resource_bytes: 512 << 20,
            max_bitmap_pixels: 16 << 20,
            max_working_pixels: 128 << 20,
        }
    }
}

/// Inputs, parameters and array cells read per node at most.
const MAX_PER_NODE: usize = 256;

/// Why a material could not be evaluated.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("the material archive: {0}")]
    Archive(String),
    #[error("the SBS document: {0}")]
    Document(String),
    #[error("the SBS document has no material graph")]
    NoGraph,
    #[error("the graph has more than the {limit} nodes read")]
    TooManyNodes { limit: usize },
    #[error("{what} is not supported yet")]
    Unsupported { what: String },
    #[error("node {node}: {why}")]
    BadNode { node: String, why: String },
    #[error("the graph's resources are larger than the {0} bytes read")]
    ResourcesTooLarge(u64),
    #[error("the graph's bitmaps have more than the {0} pixels read")]
    BitmapsTooLarge(u64),
    #[error("evaluating the graph would hold more than the {0} pixels allowed at once")]
    WorkingSetTooLarge(u64),
    #[error("evaluating the graph: {0}")]
    Evaluation(String),
}

/// What a map is for, by the names MCMAT and SBS outputs use.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Usage {
    BaseColor,
    Normal,
    Roughness,
    Metallic,
    Height,
    AmbientOcclusion,
    Emissive,
    Opacity,
}

impl Usage {
    pub const ALL: [Usage; 8] =
        [Usage::BaseColor, Usage::Normal, Usage::Roughness, Usage::Metallic, Usage::Height, Usage::AmbientOcclusion, Usage::Emissive, Usage::Opacity];

    /// The name an SBS output usage has (`baseColor`, `ambientOcclusion`, …).
    pub fn sbs_name(self) -> &'static str {
        match self {
            Usage::BaseColor => "baseColor",
            Usage::Normal => "normal",
            Usage::Roughness => "roughness",
            Usage::Metallic => "metallic",
            Usage::Height => "height",
            Usage::AmbientOcclusion => "ambientOcclusion",
            Usage::Emissive => "emissive",
            Usage::Opacity => "opacity",
        }
    }

    /// The evaluator's name for the same usage (lower case, words joined by `_`).
    fn graph_name(self) -> &'static str {
        match self {
            Usage::BaseColor => "basecolor",
            Usage::Normal => "normal",
            Usage::Roughness => "roughness",
            Usage::Metallic => "metallic",
            Usage::Height => "height",
            Usage::AmbientOcclusion => "ambient_occlusion",
            Usage::Emissive => "emissive",
            Usage::Opacity => "opacity",
        }
    }

    pub fn from_sbs(name: &str) -> Option<Usage> {
        Usage::ALL.into_iter().find(|u| u.sbs_name().eq_ignore_ascii_case(name))
    }
}

/// One evaluated map: `width × height` RGBA pixels, rows from the top, as the graph made them
/// (a base colour holds sRGB-encoded values by convention; data maps are linear).
#[derive(Clone, Debug, PartialEq)]
pub struct Map {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<[f32; 4]>,
}

/// Open an MCMAT v3 archive and evaluate its entry graph. Another archive version is reported as
/// [`Error::Archive`] with the reader's message (hosts read older versions their own way).
pub fn evaluate_archive(bytes: &[u8], limits: &Limits) -> Result<BTreeMap<Usage, Map>, Error> {
    let material = craft_mcmat::Material::open(bytes, craft_mcmat::Limits::default()).map_err(|e| Error::Archive(e.to_string()))?;
    evaluate(&material.source, &material.resources, limits)
}

/// Evaluate the entry graph of `source` (an SBS document) with the archive's `resources` (keys
/// are paths relative to the document, `resources/…`).
pub fn evaluate(source: &[u8], resources: &BTreeMap<String, Vec<u8>>, limits: &Limits) -> Result<BTreeMap<Usage, Map>, Error> {
    let graph = build(source, resources, limits)?;
    let ec = EvalContext { files: Files::none(), ..EvalContext::default() };
    let out = graph.evaluate_in(&ec, None, &[]).map_err(|e| Error::Evaluation(e.to_string()))?;
    let mut maps = BTreeMap::new();
    for usage in Usage::ALL {
        if let Some(t) = out.get(usage.graph_name()) {
            maps.insert(usage, Map { width: t.w as u32, height: t.h as u32, pixels: t.px.clone() });
        }
    }
    Ok(maps)
}

/// The evaluator's graph for the entry graph of `source` (public so tests and tools can look at
/// what was built).
pub fn build(source: &[u8], resources: &BTreeMap<String, Vec<u8>>, limits: &Limits) -> Result<Graph, Error> {
    let doc = craft_sbs::PackageDocument::parse_with_limits(source, limits.max_source_bytes, limits.max_xml_nodes)
        .map_err(|e| Error::Document(e.to_string()))?;
    let content = doc.content().ok_or(Error::NoGraph)?;
    // The entry graph is the one at the root of the package; library graphs live in groups.
    let entry = children_named(content, "graph").next().ok_or(Error::NoGraph)?;
    // Every resource by identifier, found in one pass (the first of a repeated identifier wins).
    let mut resource_index = HashMap::new();
    for r in content.descendants().take(limits.max_xml_nodes as usize).filter(|n| n.has_tag_name("resource")) {
        if let Some(ident) = value(r, "identifier") {
            resource_index.entry(ident).or_insert(r);
        }
    }
    Builder {
        resources,
        resource_index,
        limits,
        graph: Graph::default(),
        ids: HashMap::new(),
        resource_bytes: 0,
        bitmap_pixels: 0,
        png_sizes: HashMap::new(),
        largest_bitmap: 0,
        usages_built: HashSet::new(),
    }
    .graph(entry)
}

struct Builder<'a, 'd, 'i> {
    /// The document's `resource` elements by identifier.
    resource_index: HashMap<&'d str, XmlNode<'d, 'i>>,
    resources: &'a BTreeMap<String, Vec<u8>>,
    limits: &'a Limits,
    graph: Graph,
    /// SBS node uid → evaluator node id.
    ids: HashMap<String, u32>,
    resource_bytes: u64,
    /// Decoded pixels of every bitmap node, and of the largest one.
    bitmap_pixels: u64,
    largest_bitmap: u64,
    /// The size each picture's header states, by archive file: its chunks are walked once.
    png_sizes: HashMap<String, (u32, u32)>,
    /// The usages an output node was built for.
    usages_built: HashSet<Usage>,
}

fn value<'a>(node: XmlNode<'a, '_>, tag: &str) -> Option<&'a str> {
    child_value(node, tag)
}

impl Builder<'_, '_, '_> {
    fn graph(mut self, entry: XmlNode) -> Result<Graph, Error> {
        self.graph.size = graph_size(entry, self.limits.max_side);
        let nodes: Vec<XmlNode> = child_element(entry, "compNodes")
            .map(|c| children_named(c, "compNode").take(self.limits.max_nodes.saturating_add(1)).collect())
            .unwrap_or_default();
        if nodes.len() > self.limits.max_nodes {
            return Err(Error::TooManyNodes { limit: self.limits.max_nodes });
        }
        // Number every node first, so links can point forwards.
        for (k, node) in nodes.iter().enumerate() {
            let uid = value(*node, "uid").ok_or_else(|| bad("a node", "it has no uid"))?;
            if self.ids.insert(uid.to_string(), k as u32 + 1).is_some() {
                return Err(bad(uid, "two nodes share this uid"));
            }
        }
        let usages = output_usages(entry)?;
        for node in nodes {
            self.node(node, &usages)?;
        }
        if self.graph.nodes.values().all(|n| n.kind != "output") {
            return Err(Error::Unsupported { what: "a graph without outputs".into() });
        }
        self.fit_working_set()?;
        Ok(self.graph)
    }

    /// Bring the graph's size down until the estimated working set fits
    /// [`Limits::max_working_pixels`], or refuse the graph. Two maps beyond the node count stand
    /// for the one being made and a node's scratch copy.
    fn fit_working_set(&mut self) -> Result<(), Error> {
        let maps = self.graph.nodes.len() as u64 + 2;
        let estimate = |side: usize| {
            let map = (side as u64 * side as u64).max(self.largest_bitmap);
            maps.saturating_mul(map).saturating_add(self.bitmap_pixels)
        };
        let mut side = self.graph.size;
        while estimate(side) > self.limits.max_working_pixels && side > 1 && (side as u64 * side as u64) > self.largest_bitmap {
            side /= 2;
        }
        if estimate(side) > self.limits.max_working_pixels {
            return Err(Error::WorkingSetTooLarge(self.limits.max_working_pixels));
        }
        self.graph.size = side;
        Ok(())
    }

    fn node(&mut self, node: XmlNode, usages: &HashMap<String, Usage>) -> Result<(), Error> {
        let uid = value(node, "uid").unwrap_or_default().to_string();
        let id = self.ids.get(&uid).copied().ok_or_else(|| bad(&uid, "unknown node"))?;
        let imp = child_element(node, "compImplementation").ok_or_else(|| bad(&uid, "it has no implementation"))?;
        let links = self.links(node, &uid)?;
        let built = if let Some(bridge) = child_element(imp, "compOutputBridge") {
            let output = value(bridge, "output").unwrap_or_default();
            // An output whose usage has no name here is left out, not an error.
            let Some(usage) = usages.get(output) else { return Ok(()) };
            // The evaluator keys its results by usage: a second output of it would replace the first.
            if !self.usages_built.insert(*usage) {
                return Err(bad(&uid, &format!("a second output for the `{}` usage", usage.sbs_name())));
            }
            let mut n = Node { kind: "output".into(), ..Node::default() };
            n.strs.insert("usage".into(), usage.graph_name().into());
            n.strs.insert("identifier".into(), usage.graph_name().into());
            if let Some(src) = links.get("inputNodeOutput") {
                n.ins.insert("in".into(), *src);
            }
            n
        } else if let Some(filter) = child_element(imp, "compFilter") {
            let name = value(filter, "filter").unwrap_or_default();
            let params = parameters(filter, &uid)?;
            self.filter(&uid, name, &params, &links)?
        } else if child_element(imp, "compInstance").is_some() {
            return Err(Error::Unsupported { what: format!("node {uid}: a library graph instance") });
        } else {
            return Err(Error::Unsupported { what: format!("node {uid}: an input bridge or another node kind") });
        };
        self.graph.nodes.insert(id, built);
        Ok(())
    }

    /// The node's input connections: slot name → evaluator id of the node feeding it.
    fn links(&self, node: XmlNode, uid: &str) -> Result<HashMap<String, u32>, Error> {
        let mut links = HashMap::new();
        let Some(conns) = child_element(node, "connections") else { return Ok(links) };
        for c in at_most(children_named(conns, "connection"), MAX_PER_NODE, uid, "connections")? {
            let slot = value(c, "identifier").ok_or_else(|| bad(uid, "a connection has no slot"))?;
            let from = value(c, "connRef").ok_or_else(|| bad(uid, "a connection has no source"))?;
            let src = self.ids.get(from).copied().ok_or_else(|| bad(uid, &format!("a connection comes from the unknown node {from}")))?;
            links.insert(slot.to_string(), src);
        }
        Ok(links)
    }

    fn filter(&mut self, uid: &str, name: &str, p: &HashMap<String, SbsValue>, links: &HashMap<String, u32>) -> Result<Node, Error> {
        let mut n = Node::default();
        let num = |n: &mut Node, k: &str, v: f32| {
            n.nums.insert(k.into(), if v.is_finite() { v } else { 0.0 });
        };
        let float = |k: &str, i: usize, d: f32| p.get(k).map_or(d, |v| v.float(i));
        let int = |k: &str, d: i32| p.get(k).map_or(d, |v| v.int(0));
        let flag = |k: &str, d: bool| p.get(k).map_or(d, SbsValue::truthy);
        let link = |n: &mut Node, sbs: &str, slot: &str| {
            if let Some(src) = links.get(sbs) {
                n.ins.insert(slot.into(), *src);
            }
        };
        match name {
            "uniform" => {
                n.kind = "color".into();
                // MaterialCraft reads an omitted colour as opaque black.
                let c = [float("outputcolor", 0, 0.0), float("outputcolor", 1, 0.0), float("outputcolor", 2, 0.0), float("outputcolor", 3, 1.0)];
                if flag("colorswitch", true) {
                    for (k, v) in ["r", "g", "b", "a"].iter().zip(c) {
                        num(&mut n, k, v);
                    }
                } else {
                    num(&mut n, "gray", 1.0);
                    let grey = match p.get("outputcolor") {
                        Some(v) if v.component_count() >= 3 => (c[0] + c[1] + c[2]) / 3.0,
                        _ => c[0],
                    };
                    num(&mut n, "v", grey);
                }
            }
            "bitmap" => {
                n.kind = "bitmap".into();
                let path = match p.get("bitmapresourcepath") {
                    Some(SbsValue::Text(t)) => t.clone(),
                    _ => return Err(bad(uid, "a bitmap without a resource")),
                };
                let key = self.resource(uid, &path)?;
                if !flag("colorswitch", true) {
                    num(&mut n, "gray", 1.0);
                }
                n.strs.insert("file".into(), key);
            }
            "blend" => {
                n.kind = "blend".into();
                link(&mut n, "source", "fg");
                link(&mut n, "destination", "bg");
                link(&mut n, "opacity", "mask");
                let mode = blend_mode(int("blendingmode", 0)).ok_or_else(|| bad(uid, "an unknown blending mode"))?;
                num(&mut n, "mode", mode as f32);
                num(&mut n, "opacity", float("opacitymult", 0, 1.0).clamp(0.0, 1.0));
                num(&mut n, "alpha_mode", int("colorblending", 0).clamp(0, 3) as f32);
                if !n.ins.contains_key("fg") || !n.ins.contains_key("bg") {
                    return Err(bad(uid, "a blend needs both its inputs"));
                }
            }
            "levels" => {
                n.kind = "levels_mid".into();
                link(&mut n, "input1", "in");
                for (sbs, key, d) in [
                    ("levelinlow", "low", 0.0),
                    ("levelinhigh", "high", 1.0),
                    ("levelinmid", "mid", 0.5),
                    ("leveloutlow", "out_low", 0.0),
                    ("levelouthigh", "out_high", 1.0),
                ] {
                    match p.get(sbs) {
                        // One value per channel, or one for all of them.
                        Some(v) if v.component_count() >= 4 => {
                            for (i, c) in ["r", "g", "b", "a"].iter().enumerate() {
                                num(&mut n, &format!("{key}_{c}"), v.float(i));
                            }
                        }
                        Some(v) => num(&mut n, key, v.float(0)),
                        None => num(&mut n, key, d),
                    }
                }
            }
            "hsl" => {
                n.kind = "hsl_centered".into();
                link(&mut n, "input1", "in");
                num(&mut n, "hue", float("hue", 0, 0.5));
                num(&mut n, "sat", float("saturation", 0, 0.5));
                let lum = p.get("luminosity").or_else(|| p.get("luminance")).map_or(0.5, |v| v.float(0));
                num(&mut n, "lum", lum);
            }
            "normal" => {
                n.kind = "normal_map".into();
                link(&mut n, "input1", "in");
                num(&mut n, "intensity", float("intensity", 0, 1.0).clamp(0.0, 1000.0));
                num(&mut n, "flip_y", if flag("inversedy", false) { 1.0 } else { 0.0 });
                num(&mut n, "alpha", if flag("input2alpha", true) { 1.0 } else { 0.0 });
            }
            "blur" => {
                n.kind = "box_blur".into();
                link(&mut n, "input1", "in");
                num(&mut n, "intensity", float("intensity", 0, 10.0).clamp(0.0, 256.0));
            }
            "transformation" => {
                n.kind = "transform_matrix".into();
                link(&mut n, "input1", "in");
                let m = |i: usize, d: f32| p.get("matrix22").map_or(d, |v| v.float(i));
                let (m00, m01, m10, m11) = (m(0, 1.0), m(1, 0.0), m(2, 0.0), m(3, 1.0));
                let det = m00 * m11 - m01 * m10;
                if !det.is_finite() || det.abs() < 1e-8 {
                    return Err(bad(uid, "a transformation that flattens the picture"));
                }
                for (k, v) in [
                    ("m00", m00),
                    ("m01", m01),
                    ("m10", m10),
                    ("m11", m11),
                    ("offset_x", float("offset", 0, 0.0)),
                    ("offset_y", float("offset", 1, 0.0)),
                ] {
                    num(&mut n, k, v);
                }
                // SBS: 0 bilinear, 1 nearest; the evaluator: 1 bilinear, 0 nearest.
                num(&mut n, "filter", if int("filtering", 0) == 1 { 0.0 } else { 1.0 });
                let mip = if int("mipmapmode", 0) == 1 { int("manualmiplevel", 0).clamp(0, 13) as f32 } else { 31.0 };
                num(&mut n, "mip", mip);
                for (i, k) in ["bg_r", "bg_g", "bg_b", "bg_a"].iter().enumerate() {
                    num(&mut n, k, float("mattecolor", i, 0.0));
                }
            }
            "grayscaleconversion" => {
                n.kind = "grayscale_conversion".into();
                link(&mut n, "input1", "in");
                if flag("alphamult", false) {
                    return Err(Error::Unsupported { what: format!("node {uid}: greyscale conversion flattened on a matte") });
                }
                let d = [1.0 / 3.0, 1.0 / 3.0, 1.0 / 3.0, 0.0];
                for (i, (k, d)) in ["r", "g", "b", "a"].iter().zip(d).enumerate() {
                    num(&mut n, k, p.get("channelsweights").map_or(d, |v| v.float(i)));
                }
            }
            "shuffle" => {
                n.kind = "channel_shuffle".into();
                link(&mut n, "input1", "in");
                link(&mut n, "input2", "in2");
                if !n.ins.contains_key("in") {
                    return Err(bad(uid, "a channel shuffle needs its first input"));
                }
                for (sbs, key, d) in
                    [("channelred", "src_r", 0), ("channelgreen", "src_g", 1), ("channelblue", "src_b", 2), ("channelalpha", "src_a", 3)]
                {
                    num(&mut n, key, (int(sbs, d) & 7) as f32);
                }
            }
            "gradient" => {
                n.kind = "colorize".into();
                link(&mut n, "input1", "in");
                let stops = gradient_stops(p, uid)?;
                if stops.is_empty() {
                    return Err(bad(uid, "a gradient map without colours"));
                }
                if int("interpmode", 0) == 1 && stops.iter().any(|s| s.midpoint.abs() > 1e-4) {
                    return Err(Error::Unsupported { what: format!("node {uid}: a smooth gradient map with shifted midpoints") });
                }
                for (i, s) in stops.iter().enumerate() {
                    for (k, v) in [("p", s.position), ("r", s.value[0]), ("g", s.value[1]), ("b", s.value[2]), ("a", s.value[3])] {
                        num(&mut n, &format!("{k}{i}"), v);
                    }
                }
                num(&mut n, "interp", if int("interpmode", 0) == 1 { 1.0 } else { 0.0 });
                num(&mut n, "use_alpha", 1.0);
            }
            "passthrough" => {
                n.kind = "dot".into();
                link(&mut n, "input", "in");
                link(&mut n, "input1", "in");
            }
            other => return Err(Error::Unsupported { what: format!("node {uid}: the `{other}` filter") }),
        }
        Ok(n)
    }

    /// The archive key of the picture a bitmap names (`pkg:///Resources/asset_N?dependency=…`),
    /// copied into the graph's resources once; every bitmap node counts its decoded pixels.
    fn resource(&mut self, uid: &str, path: &str) -> Result<String, Error> {
        let path = path.strip_prefix("pkg:///").unwrap_or(path);
        let path = path.split('?').next().unwrap_or_default();
        let ident = path.rsplit('/').next().unwrap_or_default();
        let found = *self.resource_index.get(ident).ok_or_else(|| bad(uid, &format!("no resource `{ident}`")))?;
        let file = child_element(found, "source")
            .and_then(|s| child_element(s, "externalcopy"))
            .and_then(|e| value(e, "filename"))
            .or_else(|| value(found, "filepath"))
            .filter(|f| !f.is_empty())
            .ok_or_else(|| bad(uid, &format!("resource `{ident}` names no file")))?;
        let bytes = self.resources.get(file).ok_or_else(|| bad(uid, &format!("the archive has no `{file}`")))?;
        if !self.graph.resources.contains_key(file) {
            if !bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
                return Err(Error::Unsupported { what: format!("node {uid}: the picture `{file}`, which is not a PNG") });
            }
            self.resource_bytes = self.resource_bytes.saturating_add(bytes.len() as u64);
            if self.resource_bytes > self.limits.max_resource_bytes {
                return Err(Error::ResourcesTooLarge(self.limits.max_resource_bytes));
            }
        }
        // The decoder allocates the whole picture: bound it by the size the header states first.
        let (width, height) = match self.png_sizes.get(file) {
            Some(&size) => size,
            None => {
                let size = png_size(bytes).ok_or_else(|| bad(uid, &format!("the picture `{file}` has no PNG header")))?;
                self.png_sizes.insert(file.to_string(), size);
                size
            }
        };
        let pixels = u64::from(width) * u64::from(height);
        self.largest_bitmap = self.largest_bitmap.max(pixels);
        self.bitmap_pixels = self.bitmap_pixels.saturating_add(pixels);
        if self.bitmap_pixels > self.limits.max_bitmap_pixels {
            return Err(Error::BitmapsTooLarge(self.limits.max_bitmap_pixels));
        }
        self.graph.resources.entry(file.to_string()).or_insert_with(|| bytes.clone());
        Ok(file.to_string())
    }
}

/// The width and height a PNG's header chunk states: the signature is followed by the 13-byte
/// `IHDR` chunk, whose data starts with the width and the height as big-endian `u32`s. Every
/// chunk up to `IEND` is walked (length, type, data, CRC), and a file with another `IHDR` is
/// refused (`None`): the format allows exactly one, and a decoder that took a later one would
/// otherwise allocate for a size this check never saw.
fn png_size(bytes: &[u8]) -> Option<(u32, u32)> {
    #[cfg(test)]
    tests::PNG_SCANS.with(|n| n.set(n.get() + 1));
    let head = bytes.get(8..24)?;
    if head.get(0..4)? != 13u32.to_be_bytes() || head.get(4..8)? != b"IHDR" {
        return None;
    }
    let be = |b: &[u8]| -> Option<u32> { Some(u32::from_be_bytes(b.try_into().ok()?)) };
    let size = (be(head.get(8..12)?)?, be(head.get(12..16)?)?);
    // The header chunk is 8 + 13 + 4 bytes long, after the 8-byte signature.
    let mut pos: usize = 8 + 25;
    while let Some(chunk) = bytes.get(pos..pos.checked_add(8)?) {
        let len = be(chunk.get(0..4)?)? as usize;
        match chunk.get(4..8)? {
            b"IHDR" => return None,
            b"IEND" => break,
            _ => {}
        }
        pos = pos.checked_add(12)?.checked_add(len)?;
    }
    Some(size)
}

/// At most `limit` items, or an error when there are more: refusing, rather than reading only
/// the first ones, keeps a later item (such as a function-driven parameter) from being skipped.
fn at_most<T>(items: impl Iterator<Item = T>, limit: usize, uid: &str, what: &str) -> Result<Vec<T>, Error> {
    let items: Vec<T> = items.take(limit.saturating_add(1)).collect();
    if items.len() > limit {
        return Err(bad(uid, &format!("it has more than {limit} {what}")));
    }
    Ok(items)
}

fn bad(node: &str, why: &str) -> Error {
    Error::BadNode { node: node.to_string(), why: why.to_string() }
}

/// The graph's size from its `defaultParentSize` option (`"10x10"`: powers of two), at most
/// `max_side`; 1024 when it has none.
fn graph_size(graph: XmlNode, max_side: u32) -> usize {
    let log2 = child_element(graph, "options")
        .into_iter()
        .flat_map(|o| children_named(o, "option"))
        .find(|o| value(*o, "name") == Some("defaultParentSize"))
        .and_then(|o| value(o, "value"))
        .and_then(|v| v.split('x').next())
        .and_then(|v| v.trim().parse::<u32>().ok())
        .unwrap_or(10)
        .min(13);
    (1u32 << log2).clamp(1, max_side.clamp(1, 8192)) as usize
}

/// The graph's outputs: uid → usage (outputs whose usage has no name here are left out).
fn output_usages(graph: XmlNode) -> Result<HashMap<String, Usage>, Error> {
    let mut out = HashMap::new();
    let Some(outputs) = child_element(graph, "graphOutputs") else { return Ok(out) };
    for o in at_most(children_named(outputs, "graphoutput"), MAX_PER_NODE, "the graph", "outputs")? {
        let Some(uid) = value(o, "uid") else { continue };
        let usage = child_element(o, "usages")
            .into_iter()
            .flat_map(|u| children_named(u, "usage"))
            .filter_map(|u| value(u, "name"))
            .find_map(Usage::from_sbs);
        if let Some(usage) = usage {
            out.insert(uid.to_string(), usage);
        }
    }
    Ok(out)
}

/// Read one `parameters` element into `out`, each name prefixed by `prefix`.
fn read_parameters(list: XmlNode, prefix: &str, uid: &str, out: &mut HashMap<String, SbsValue>) -> Result<(), Error> {
    for p in at_most(children_named(list, "parameter"), MAX_PER_NODE, uid, "parameters")? {
        // A parameter is read or refused, never left to the filter's default.
        let name = value(p, "name").ok_or_else(|| bad(uid, "a parameter has no name"))?;
        let holder = child_element(p, "paramValue").ok_or_else(|| bad(uid, &format!("the parameter `{name}` has no value")))?;
        if child_element(holder, "dynamicValue").is_some() {
            return Err(Error::Unsupported { what: format!("node {uid}: the parameter `{name}` set by a function") });
        }
        let v = sbs_constant(holder).ok_or_else(|| Error::Unsupported { what: format!("node {uid}: the value of the parameter `{name}`") })?;
        check_numbers(holder, name, uid)?;
        out.insert(format!("{prefix}{name}"), v);
    }
    Ok(())
}

/// A numeric constant (`constantValueFloat…`, `constantValueInt…`) must state 1 to 16 numbers, each
/// finite: the shared reader would read a missing or unreadable one as 0.
fn check_numbers(holder: XmlNode, name: &str, uid: &str) -> Result<(), Error> {
    let Some(element) = holder.children().find(|c| c.is_element()) else { return Ok(()) };
    let tag = element.tag_name().name();
    let int = tag.starts_with("constantValueInt");
    if !int && !tag.starts_with("constantValueFloat") {
        return Ok(());
    }
    let text = element.attribute("v").ok_or_else(|| bad(uid, &format!("the parameter `{name}` has no numbers")))?;
    let numbers: Vec<&str> = text.split_whitespace().collect();
    if numbers.is_empty() || numbers.len() > 16 {
        return Err(bad(uid, &format!("the parameter `{name}` has {} numbers", numbers.len())));
    }
    for n in numbers {
        let ok =
            if int { n.parse::<i64>().is_ok() || n.parse::<f64>().is_ok_and(f64::is_finite) } else { n.parse::<f32>().is_ok_and(f32::is_finite) };
        if !ok {
            return Err(bad(uid, &format!("the parameter `{name}` has the unreadable number `{n}`")));
        }
    }
    Ok(())
}

/// A filter's constant parameters by name, and the cells of its parameter arrays as
/// `array.cell.name`. A parameter driven by a function graph is refused.
fn parameters(filter: XmlNode, uid: &str) -> Result<HashMap<String, SbsValue>, Error> {
    let mut out = HashMap::new();
    if let Some(list) = child_element(filter, "parameters") {
        read_parameters(list, "", uid, &mut out)?;
    }
    if let Some(arrays) = child_element(filter, "paramsArrays") {
        for array in at_most(children_named(arrays, "paramsArray"), 16, uid, "parameter arrays")? {
            let Some(name) = value(array, "name") else { continue };
            // Each cell keeps its values in a `parameters` element of its own.
            let cells = at_most(array.descendants().filter(|d| d.has_tag_name("parameters")), MAX_PER_NODE, uid, "array cells")?;
            for (i, cell) in cells.into_iter().enumerate() {
                read_parameters(cell, &format!("{name}.{i}."), uid, &mut out)?;
            }
        }
    }
    Ok(out)
}

struct Stop {
    position: f32,
    midpoint: f32,
    value: [f32; 4],
}

/// Most colours of a gradient map the evaluator takes.
const MAX_GRADIENT_STOPS: usize = 64;

/// The cells of a gradient map's `gradientrgba` array. More cells than the evaluator takes, or a
/// cell without a position or a colour, is refused rather than left out.
fn gradient_stops(p: &HashMap<String, SbsValue>, uid: &str) -> Result<Vec<Stop>, Error> {
    let cells = p.keys().filter_map(|k| k.strip_prefix("gradientrgba.")?.split('.').next()?.parse::<usize>().ok()).max().map_or(0, |last| last + 1);
    if cells > MAX_GRADIENT_STOPS {
        return Err(Error::Unsupported { what: format!("node {uid}: a gradient map with more than {MAX_GRADIENT_STOPS} colours") });
    }
    let mut stops = Vec::new();
    for i in 0..cells {
        let get = |k: &str| p.get(&format!("gradientrgba.{i}.{k}"));
        let (Some(pos), Some(val)) = (get("position"), get("value")) else {
            return Err(bad(uid, &format!("gradient colour {i} has no position or no value")));
        };
        stops.push(Stop {
            position: pos.float(0),
            midpoint: get("midpoint").map_or(0.0, |m| m.float(0)),
            value: [val.float(0), val.float(1), val.float(2), if val.component_count() >= 4 { val.float(3) } else { 1.0 }],
        });
    }
    Ok(stops)
}

/// The evaluator's blend mode for an SBS `blendingmode`. Add, subtract, add-sub, divide and soft
/// light use the evaluator's versions written for compiled graphs, whose opacity acts before the
/// result is limited, as these graphs expect.
fn blend_mode(sbs: i32) -> Option<u32> {
    Some(match sbs {
        0 => 0,   // copy
        1 => 32,  // add
        2 => 33,  // subtract
        3 => 3,   // multiply
        4 => 34,  // add_sub
        5 => 6,   // max
        6 => 7,   // min
        7 => 21,  // switch
        8 => 35,  // divide
        9 => 5,   // overlay
        10 => 4,  // screen
        11 => 36, // soft_light
        12 => 8,  // difference
        13 => 10, // color_dodge
        14 => 11, // color_burn
        15 => 13, // hard_light
        _ => return None,
    })
}

#[cfg(test)]
mod tests;
