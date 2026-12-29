//! Reads the geometry of an SVG document as Bézier paths in millimetres.
//!
//! For tools that need the shapes of a drawing and not its paint: cutters, plotters, CAD import.
//! [`import`] walks the document, applies transforms, viewport units, `<use>`/`<symbol>`
//! instances and the CSS cascade, and returns each drawable element as a [`kurbo::BezPath`] in
//! millimetres, with its stroke paint and the clip regions that apply to it. The caller tags
//! shapes through [`Kind`] (cut or engrave, layer, pen…) from each element's computed style and
//! class. Input is treated as hostile: size, node, depth and instance limits, and cyclic
//! references, are errors. [`Imported::clipped_path`] applies the collected clip regions with
//! their SVG fill rules. Stroke paint is returned as written; [`crate::color::parse_color`]
//! reads it as a CSS colour.

use kurbo::{BezPath, PathEl, Point, Shape as _};

#[cfg(feature = "tree-core")]
use crate::cascade::{Cascade, Inherits, Slots};
use crate::selector_index::{Key, SelectorIndex};

/// Why an SVG could not be read; the message starts with the name given to [`import`].
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct Error(pub String);

/// An element's computed properties, by name: the ones [`Kind::PROPERTIES`] lists and a few
/// presentation properties.
pub type StyleMap = std::collections::HashMap<String, String>;

/// The caller's tag on a shape, inherited down the element tree.
pub trait Kind: Clone + Default {
    /// Property names of the caller's own (`data-kind`, say) to follow through attributes, inline
    /// styles and stylesheets, as well as the presentation properties the reader tracks itself.
    const PROPERTIES: &'static [&'static str] = &[];

    /// Optional raw attributes to retain on source groups (for example an editor's
    /// document-local group ID). Unlike computed properties, these do not inherit.
    /// At most 16 attributes per group, with values bounded by `MAX_GROUP_LABEL`.
    const GROUP_ATTRIBUTES: &'static [GroupAttribute] = &[];

    /// The tag an element sets, from its computed style and `class` attribute; `None` inherits
    /// its parent's.
    fn of(style: &StyleMap, class: &str) -> Option<Self>;

    /// Whether an element of this kind with `stroke: none` and `fill: none` is left out, with
    /// its children.
    fn skips_unpainted(&self) -> bool {
        true
    }
}

/// For callers that only want the paths.
impl Kind for () {
    fn of(_: &StyleMap, _: &str) -> Option<Self> {
        None
    }
}

/// How a clip piece's interior is decided (`clip-rule`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FillRule {
    NonZero,
    EvenOdd,
}

/// One `clip-path` region in document space: the union of its pieces. A clip with no pieces
/// clips everything away (CSS Masking §6.1).
#[derive(Debug, Clone, PartialEq)]
pub struct Clip {
    pub pieces: Vec<(BezPath, FillRule)>,
}

/// One drawable element, transformed into the document's millimetre space.
#[derive(Debug, Clone, PartialEq)]
pub struct Shape<K> {
    pub path: BezPath,
    pub kind: K,
    /// `<tag id="…">`, for the caller's own warnings about this element.
    pub label: String,
    /// The stroke colour as written (`currentColor` and paint-server fallbacks resolved), or
    /// `None` without a stroke.
    pub stroke: Option<String>,
    /// Whether the computed style paints the path interior (`fill` defaults to black).
    pub has_fill: bool,
    /// Whether the computed style paints a stroke.
    pub has_stroke: bool,
    /// The computed `fill-rule`, defaulting to SVG's `nonzero` rule.
    pub fill_rule: FillRule,
    /// The regions the shape is clipped by, as indices into [`Imported::clips`], outermost first.
    pub clips: Vec<usize>,
    /// The name of the innermost Inkscape layer the element is in: a `<g>` with
    /// `inkscape:groupmode="layer"`, named by its `inkscape:label`, else its `id`, else empty.
    /// `None` outside any layer. At most [`MAX_LAYER_NAME`] characters.
    pub layer: Option<String>,
    /// Innermost retained source group, an index into [`Imported::groups`].
    pub group: Option<usize>,
}

/// Most characters of a layer name kept in [`Shape::layer`].
pub const MAX_LAYER_NAME: usize = 256;
const INKSCAPE_NS: &str = "http://www.inkscape.org/namespaces/inkscape";

/// Maximum characters retained for a group's source ID, label or requested attribute.
pub const MAX_GROUP_LABEL: usize = 256;
const MAX_GROUP_ATTRIBUTES: usize = 16;
const MAX_GROUP_METADATA_BYTES: usize = 8 * 1024 * 1024;

/// An attribute selector for group metadata. Namespace URIs, not document-local
/// prefixes, identify namespaced XML attributes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GroupAttribute {
    pub namespace: Option<&'static str>,
    pub name: &'static str,
}

impl GroupAttribute {
    pub const fn unqualified(name: &'static str) -> Self {
        Self { namespace: None, name }
    }

    pub const fn namespaced(namespace: &'static str, name: &'static str) -> Self {
        Self { namespace: Some(namespace), name }
    }
}

/// A requested attribute and its bounded raw value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupMetadata {
    pub attribute: GroupAttribute,
    pub value: String,
}

/// A source SVG `<g>` containing imported drawable geometry. Groups are in traversal order
/// (parents before children). Each expansion of a reused group has a distinct index even if
/// its source ID is the same; a source ID is a label, not a unique imported identity.
#[derive(Debug, Clone, PartialEq)]
pub struct Group<K> {
    pub parent: Option<usize>,
    /// Raw source ID, if present.
    pub source_id: Option<String>,
    /// Inkscape label, when present, otherwise the source ID.
    pub label: Option<String>,
    /// Effective caller-defined kind after the normal style cascade.
    pub kind: K,
    /// Only attributes explicitly requested by [`Kind::GROUP_ATTRIBUTES`].
    pub attributes: Vec<GroupMetadata>,
}

/// What [`import`] read. Shapes may lie outside the `width_mm` × `height_mm` viewport.
#[derive(Debug, Clone, PartialEq)]
pub struct Imported<K> {
    pub width_mm: f64,
    pub height_mm: f64,
    pub shapes: Vec<Shape<K>>,
    /// Ancestors of the returned shapes; empty groups are omitted. A caller that drops
    /// geometries after clipping may prune their groups as part of its model mapping.
    pub groups: Vec<Group<K>>,
    pub clips: Vec<Clip>,
    /// What was skipped or approximated. A caller adding its own goes through [`push_warning`]
    /// with `dropped_warnings`, to keep the list bounded.
    pub warnings: Vec<String>,
    /// Warnings past the bound, counted and not kept.
    pub dropped_warnings: usize,
}

impl<K> Imported<K> {
    /// Return one imported shape with every applicable SVG `clip-path` applied.
    ///
    /// Clip geometry is evaluated here so applications can map the resulting path into their own
    /// document model without reimplementing SVG fill rules or boolean clipping.
    pub fn clipped_path(&self, shape: &Shape<K>) -> Result<BezPath, Error> {
        let mut path = shape.path.clone();
        let mut work_left = MAX_CLIP_WORK;
        let mut output_left = MAX_CLIPPED_POINTS;
        for &clip_index in &shape.clips {
            let clip = self.clips.get(clip_index).ok_or_else(|| Error("SVG shape refers to a missing clip region".into()))?;
            path = apply_clip(&path, clip, shape.has_fill, shape.has_stroke, shape.fill_rule, &mut work_left, &mut output_left)?;
        }
        Ok(path)
    }
}

fn apply_clip(
    path: &BezPath,
    clip: &Clip,
    has_fill: bool,
    has_stroke: bool,
    fill_rule: FillRule,
    work_left: &mut usize,
    output_left: &mut usize,
) -> Result<BezPath, Error> {
    if clip.pieces.is_empty() {
        return Ok(BezPath::new());
    }
    let pieces: Vec<_> = clip
        .pieces
        .iter()
        .map(|(path, rule)| {
            (
                craft_geom::PathData::from_bezpath(path),
                match rule {
                    FillRule::EvenOdd => craft_geom::FillRule::EvenOdd,
                    FillRule::NonZero => craft_geom::FillRule::NonZero,
                },
            )
        })
        .collect();
    let inputs: Vec<_> = pieces.iter().map(|(path, rule)| (path, *rule)).collect();
    let region =
        craft_pathops::try_boolean_n(&inputs, |inside: &[usize]| !inside.is_empty()).map_err(|e| Error(format!("SVG clip-path: {e}")))?.to_bezpath();
    clip_path_to_region(path, &region, has_fill, has_stroke, fill_rule, work_left, output_left).map_err(|e| Error(format!("SVG clip-path: {e}")))
}

fn clip_path_to_region(
    path: &BezPath,
    region: &BezPath,
    has_fill: bool,
    has_stroke: bool,
    fill_rule: FillRule,
    work_left: &mut usize,
    output_left: &mut usize,
) -> Result<BezPath, String> {
    if region.elements().is_empty() {
        return Ok(BezPath::new());
    }
    let mut out = BezPath::new();
    if has_fill {
        let kept = craft_pathops::try_boolean(
            &craft_geom::PathData::from_bezpath(path),
            match fill_rule {
                FillRule::EvenOdd => craft_geom::FillRule::EvenOdd,
                FillRule::NonZero => craft_geom::FillRule::NonZero,
            },
            &craft_geom::PathData::from_bezpath(region),
            craft_geom::FillRule::NonZero,
            craft_pathops::BoolOp::Intersect,
            0.001,
        )
        .map_err(|e| e.to_string())?;
        out.extend(kept.to_bezpath());
    }
    // Some callers deliberately retain geometry even when the source has no paint. Keep that
    // geometry clip-able as linework instead of silently deleting it.
    if has_stroke || !has_fill {
        let polygons: Vec<Vec<Point>> =
            flatten_contours(region)?.into_iter().filter(|(points, closed)| *closed && points.len() >= 3).map(|(points, _)| points).collect();
        for (mut points, closed) in flatten_contours(path)? {
            if closed
                && points.len() > 1
                && points.first().zip(points.last()).is_some_and(|(first, last)| first.distance(*last) > 1e-9)
                && let Some(first) = points.first().copied()
            {
                points.push(first);
            }
            for piece in clip_polyline(&points, &polygons, work_left, output_left)? {
                let Some((&first, rest)) = piece.split_first() else {
                    continue;
                };
                out.move_to(first);
                for &point in rest {
                    out.line_to(point);
                }
            }
        }
    }
    Ok(out)
}

const MAX_CLIPPED_POINTS: usize = 500_000;
const MAX_CLIP_WORK: usize = 5_000_000;

fn flatten_contours(path: &BezPath) -> Result<Vec<(Vec<Point>, bool)>, String> {
    flatten_contours_with_limits(path, MAX_SVG_SEGMENTS, MAX_CLIPPED_POINTS)
}

fn flatten_contours_with_limits(path: &BezPath, max_segments: usize, max_points: usize) -> Result<Vec<(Vec<Point>, bool)>, String> {
    if path.elements().len() > max_segments {
        return Err("path exceeds the SVG segment limit".into());
    }
    let bounds = path.bounding_box();
    let tolerance = (bounds.width().max(bounds.height()) * 2e-4).max(1e-3);
    let mut contours: Vec<(Vec<Point>, bool)> = Vec::new();
    let mut total = 0usize;
    craft_geom::flatten(path.iter(), tolerance, |el| {
        total = total.saturating_add(1);
        if total > max_points {
            return;
        }
        match el {
            PathEl::MoveTo(point) => contours.push((vec![point], false)),
            PathEl::LineTo(point) => {
                if let Some((points, _)) = contours.last_mut() {
                    points.push(point);
                }
            }
            PathEl::ClosePath => {
                let start = if let Some((points, closed)) = contours.last_mut() {
                    if let Some(first) = points.first().copied()
                        && points.last().is_some_and(|last| last.distance(first) > 1e-9)
                    {
                        points.push(first);
                    }
                    *closed = true;
                    points.first().copied()
                } else {
                    None
                };
                if let Some(start) = start {
                    contours.push((vec![start], false));
                }
            }
            PathEl::QuadTo(..) | PathEl::CurveTo(..) => {}
        }
    });
    if total > max_points {
        return Err(format!("path is too detailed (over {max_points} points)"));
    }
    for (points, _) in &mut contours {
        points.dedup_by(|a, b| a.distance(*b) < 1e-9);
    }
    contours.retain(|(points, _)| points.len() > 1);
    Ok(contours)
}

fn clip_polyline(points: &[Point], polygons: &[Vec<Point>], work_left: &mut usize, output_left: &mut usize) -> Result<Vec<Vec<Point>>, String> {
    let mut out: Vec<Vec<Point>> = Vec::new();
    let mut current: Vec<Point> = Vec::new();
    let mut ts = Vec::new();
    for segment in points.windows(2) {
        let (a, b) = (segment[0], segment[1]);
        ts.clear();
        ts.push(0.0);
        crossings(polygons, a, b, &mut ts, work_left)?;
        ts.push(1.0);
        ts.sort_by(f64::total_cmp);
        for pair in ts.windows(2) {
            let (t0, t1) = (pair[0], pair[1]);
            if t1 - t0 < 1e-12 {
                continue;
            }
            if inside_even_odd(polygons, a.lerp(b, (t0 + t1) / 2.0), work_left)? {
                let (p0, p1) = (a.lerp(b, t0), a.lerp(b, t1));
                if current.last().is_none_or(|last| last.distance(p0) > 1e-9) {
                    if current.len() > 1 {
                        out.push(std::mem::take(&mut current));
                    }
                    current.clear();
                    push_clip_point(&mut current, p0, output_left)?;
                }
                push_clip_point(&mut current, p1, output_left)?;
            } else if current.len() > 1 {
                out.push(std::mem::take(&mut current));
            } else {
                current.clear();
            }
        }
    }
    if current.len() > 1 {
        out.push(current);
    }
    Ok(out)
}

fn crossings(polygons: &[Vec<Point>], a: Point, b: Point, out: &mut Vec<f64>, work_left: &mut usize) -> Result<(), String> {
    let direction = b - a;
    for polygon in polygons {
        for index in 0..polygon.len() {
            charge_clip_work(work_left)?;
            let (Some(p), Some(q)) = (polygon.get(index), polygon.get((index + 1) % polygon.len())) else {
                continue;
            };
            let edge = *q - *p;
            let denominator = direction.cross(edge);
            if denominator.abs() < 1e-15 {
                continue;
            }
            let offset = *p - a;
            let t = offset.cross(edge) / denominator;
            let u = offset.cross(direction) / denominator;
            if t > 0.0 && t < 1.0 && (0.0..1.0).contains(&u) {
                out.push(t);
            }
        }
    }
    Ok(())
}

fn inside_even_odd(polygons: &[Vec<Point>], point: Point, work_left: &mut usize) -> Result<bool, String> {
    let mut odd = false;
    for polygon in polygons {
        for index in 0..polygon.len() {
            charge_clip_work(work_left)?;
            let (Some(a), Some(b)) = (polygon.get(index), polygon.get((index + 1) % polygon.len())) else {
                continue;
            };
            let edge = *b - *a;
            let relative = point - *a;
            let length_squared = edge.dot(edge);
            let edge_length = length_squared.sqrt();
            if edge_length <= f64::EPSILON {
                if relative.x.hypot(relative.y) <= 1e-9 {
                    return Ok(true);
                }
                continue;
            }
            let tolerance = 1e-9 * edge_length.max(1.0);
            let projection = relative.dot(edge);
            let projection_tolerance = tolerance * edge_length;
            if edge.cross(relative).abs() <= projection_tolerance
                && projection >= -projection_tolerance
                && projection <= length_squared + projection_tolerance
            {
                return Ok(true);
            }
            if (a.y > point.y) != (b.y > point.y) && point.x < a.x + (point.y - a.y) / (b.y - a.y) * (b.x - a.x) {
                odd = !odd;
            }
        }
    }
    Ok(odd)
}

fn charge_clip_work(work_left: &mut usize) -> Result<(), String> {
    *work_left = work_left.checked_sub(1).ok_or_else(|| "clip-path work limit exceeded".to_string())?;
    Ok(())
}

fn push_clip_point(points: &mut Vec<Point>, point: Point, output_left: &mut usize) -> Result<(), String> {
    *output_left = output_left.checked_sub(1).ok_or_else(|| "clip-path output point limit exceeded".to_string())?;
    points.push(point);
    Ok(())
}

pub const MAX_SVG_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_SVG_NODES: usize = 100_000;
pub const MAX_SVG_DEPTH: usize = 128;
const MAX_SVG_INSTANCES: usize = 10_000;

#[derive(Clone)]
struct ImportState<K> {
    transform: kurbo::Affine,
    kind: K,
    display_none: bool,
    visibility_hidden: bool,
    inherited_style: std::collections::HashMap<String, String>,
    /// Active `clip-path` regions (indices into the context's list), outermost first.
    clips: Vec<usize>,
    /// The innermost Inkscape layer's name ([`Shape::layer`]).
    layer: Option<std::rc::Rc<str>>,
    group: Option<usize>,
}

impl<K: Kind> Default for ImportState<K> {
    fn default() -> Self {
        Self {
            transform: kurbo::Affine::IDENTITY,
            kind: K::default(),
            display_none: false,
            visibility_hidden: false,
            inherited_style: std::collections::HashMap::new(),
            clips: Vec::new(),
            layer: None,
            group: None,
        }
    }
}

/// Most warnings one import keeps; the rest are counted in one summary line.
pub const MAX_SVG_WARNINGS: usize = 64;
/// Most nested `clip-path` regions one shape is clipped by.
const MAX_SVG_CLIPS: usize = 16;
/// Most clip-path pieces one import keeps, over all its clip regions.
const MAX_SVG_CLIP_PIECES: usize = 100_000;
/// Path segments kept across the whole document: `<use>` can repeat one large path many times.
const MAX_SVG_SEGMENTS: usize = 4_000_000;
/// Selector tests across the whole document: rules × elements styled, plus each parent, ancestor or
/// sibling a combinator walks. `tree` counts those walks alone against it.
pub(crate) const MAX_CSS_SELECTOR_CHECKS: usize = 5_000_000;

/// Reads the drawable geometry of an SVG document, in document order.
///
/// Supported geometry: `<path>`, `<rect>` (including rounded corners), `<circle>`, `<ellipse>`,
/// `<line>`, `<polyline>` and `<polygon>`. Nested groups, transforms (`matrix`, `translate`,
/// `scale`, `rotate`, `skewX/Y`) and inherited presentation and inline styles (`display`,
/// `visibility`, CSS `style`, `class`) are applied. Embedded stylesheets support type, class, ID
/// and attribute selectors (`=`, `~=`, `^=`, `$=`, `*=`, `|=`), descendant, child and sibling
/// combinators, `:not()`, `:first-child`, `:last-child`, `:root`, selector lists, and a bounded
/// presentation-property cascade. Curves stay curves: nothing is flattened.
///
/// Each shape carries its source group ancestry, stroke paint as written and the `clip-path` regions that apply to it;
/// [`Imported::clipped_path`] returns its geometry with those clips applied.
///
/// What cannot be represented is skipped with a line in [`Imported::warnings`]: `<text>` (no
/// fonts here), masks and filters (the art comes unmasked and unfiltered), ignored CSS at-rules
/// and selectors, and clip paths that cannot be applied. A caller that must lose nothing
/// refuses an import with warnings.
///
/// Physical root dimensions accept unitless SVG px, `px`, `mm`, `cm`, `in`, `pt` and `pc`; a
/// `viewBox` maps its user coordinates onto that physical viewport, following
/// `preserveAspectRatio`. Without physical dimensions, `viewBox` units are read as millimetres,
/// and so is a fragment without an SVG root. Local `<use>` references instantiate supported
/// shapes, groups and `<symbol>` templates with viewBox sizing; external references and
/// percentage lengths are not expanded.
///
/// `name` (a file name, say) prefixes every error message.
pub fn import<K: Kind>(svg: &str, name: &str) -> Result<Imported<K>, Error> {
    let path_name = name;
    if svg.len() > MAX_SVG_BYTES {
        return Err(svg_error(path_name, "SVG exceeds the 16 MiB import limit"));
    }
    let xml = roxmltree::Document::parse(svg).map_err(|e| svg_error(path_name, &format!("invalid XML: {e}")))?;
    let root = xml.root_element();
    let (width_mm, height_mm, viewport, user_units_mm) = viewport_transform(root, path_name)?;

    let mut id_index = std::collections::HashMap::new();
    let mut xml_node_count = 0usize;
    for node in root.descendants() {
        xml_node_count += 1;
        if xml_node_count > MAX_SVG_NODES {
            return Err(svg_error(path_name, "SVG exceeds the 100,000-node import limit"));
        }
        if let Some(id) = node.attribute("id")
            && id_index.insert(id.to_string(), node).is_some()
        {
            return Err(svg_error(path_name, &format!("duplicate SVG id {id:?}")));
        }
    }
    let mut warnings = Vec::new();
    // CSS by its `type`, as HTML reads that attribute for a `<style>` element
    // (https://html.spec.whatwg.org/multipage/semantics.html#update-a-style-block).
    let css = |node: &roxmltree::Node<'_, '_>| node.attribute("type").is_none_or(|kind| kind.is_empty() || kind.eq_ignore_ascii_case("text/css"));
    let sheets = root.descendants().filter(|node| node.is_element() && node.tag_name().name() == "style").filter(css);
    let css_rules = parse_stylesheets(sheets.filter(is_for_screen).filter_map(|node| node.text()), K::PROPERTIES, path_name, &mut warnings)?;
    let mut context = ImportContext {
        visited: 0,
        path_name,
        user_units_mm,
        id_index,
        selectors: css_rules.iter().map(|rule| rule.selectors.len()).sum(),
        css_rules: IndexedRules::new(&css_rules),
        reference_stack: Vec::new(),
        instance_count: 0,
        shapes: Vec::new(),
        groups: Vec::new(),
        group_metadata_bytes: 0,
        uncharged_groups: Vec::new(),
        clips: Vec::new(),
        clip_pieces: 0,
        segments: 0,
        selector_checks: 0,
        warnings,
        dropped_warnings: 0,
    };
    let base = ImportState { transform: viewport, ..ImportState::default() };
    import_node(root, base, 0, &mut context)?;
    let groups = retain_drawable_groups(context.groups, &mut context.shapes);
    Ok(Imported {
        width_mm,
        height_mm,
        shapes: context.shapes,
        groups,
        clips: context.clips,
        warnings: context.warnings,
        dropped_warnings: context.dropped_warnings,
    })
}

/// Keep exactly the groups that own drawable shapes and their ancestors, remapping the
/// indices without another XML walk. Parent groups precede their descendants.
fn retain_drawable_groups<K>(groups: Vec<Group<K>>, shapes: &mut [Shape<K>]) -> Vec<Group<K>> {
    let mut used = vec![false; groups.len()];
    for shape in shapes.iter() {
        if let Some(index) = shape.group {
            used[index] = true;
        }
    }
    for (index, group) in groups.iter().enumerate().rev() {
        if used[index]
            && let Some(parent) = group.parent
        {
            used[parent] = true;
        }
    }
    let mut remap = vec![None; groups.len()];
    let mut retained = Vec::new();
    for (index, mut group) in groups.into_iter().enumerate() {
        if !used[index] {
            continue;
        }
        group.parent = group.parent.and_then(|parent| remap[parent]);
        remap[index] = Some(retained.len());
        retained.push(group);
    }
    for shape in shapes {
        shape.group = shape.group.and_then(|index| remap[index]);
    }
    retained
}

struct ImportContext<'a, 'input, K> {
    visited: usize,
    path_name: &'a str,
    user_units_mm: bool,
    id_index: std::collections::HashMap<String, roxmltree::Node<'a, 'input>>,
    css_rules: IndexedRules<'a>,
    reference_stack: Vec<String>,
    instance_count: usize,
    shapes: Vec<Shape<K>>,
    groups: Vec<Group<K>>,
    group_metadata_bytes: usize,
    /// One entry per group: its source element until a shape first needs the group and its
    /// metadata is copied, then `None`.
    uncharged_groups: Vec<Option<roxmltree::Node<'a, 'input>>>,
    clips: Vec<Clip>,
    clip_pieces: usize,
    segments: usize,
    selectors: usize,
    selector_checks: usize,
    warnings: Vec<String>,
    dropped_warnings: usize,
}

impl<K: Kind> ImportContext<'_, '_, K> {
    /// Copies the metadata of `group` and its ancestors the first time a shape is added to one
    /// of them, counting it against the document-wide limit.
    fn charge_group_metadata(&mut self, mut group: Option<usize>) -> Result<(), Error> {
        while let Some(index) = group
            && let Some(node) = self.uncharged_groups[index].take()
        {
            let bounded = |value: &str| value.chars().take(MAX_GROUP_LABEL).collect::<String>();
            let source_id = node.attribute("id").map(bounded);
            let label = node.attribute((INKSCAPE_NS, "label")).map(bounded).or_else(|| source_id.clone());
            let attributes: Vec<GroupMetadata> = K::GROUP_ATTRIBUTES
                .iter()
                .take(MAX_GROUP_ATTRIBUTES)
                .filter_map(|&attribute| {
                    let value = match attribute.namespace {
                        Some(namespace) => node.attribute((namespace, attribute.name)),
                        None => node.attribute(attribute.name),
                    }?;
                    Some(GroupMetadata { attribute, value: bounded(value) })
                })
                .collect();
            let bytes = source_id.as_ref().map_or(0, String::len)
                + label.as_ref().map_or(0, String::len)
                + attributes.iter().map(|item| item.value.len()).sum::<usize>();
            self.group_metadata_bytes = self.group_metadata_bytes.saturating_add(bytes);
            if self.group_metadata_bytes > MAX_GROUP_METADATA_BYTES {
                return Err(svg_error(self.path_name, "SVG group metadata exceeds the import limit"));
            }
            let group_ref = &mut self.groups[index];
            group_ref.source_id = source_id;
            group_ref.label = label;
            group_ref.attributes = attributes;
            group = group_ref.parent;
        }
        Ok(())
    }
}

impl<K> ImportContext<'_, '_, K> {
    /// Counts a path about to be copied into the result against the document-wide limit.
    fn charge_segments(&mut self, path: &BezPath) -> Result<(), Error> {
        self.segments = self.segments.saturating_add(path.elements().len());
        if self.segments > MAX_SVG_SEGMENTS {
            return Err(svg_error(self.path_name, "SVG exceeds the 4,000,000-segment import limit"));
        }
        Ok(())
    }

    /// Counts one element's pass over every stylesheet selector.
    fn charge_cascade(&mut self) -> Result<(), Error> {
        self.selector_checks = self.selector_checks.saturating_add(self.selectors);
        self.check_selector_budget()
    }

    fn check_selector_budget(&self) -> Result<(), Error> {
        if self.selector_checks > MAX_CSS_SELECTOR_CHECKS {
            return Err(svg_error(self.path_name, "SVG stylesheet is too large for this many elements"));
        }
        Ok(())
    }
}

/// Records a warning once, up to a fixed number; the rest are only counted in `dropped`.
pub fn push_warning(warnings: &mut Vec<String>, dropped: &mut usize, message: String) {
    if warnings.contains(&message) {
        return;
    }
    if warnings.len() < MAX_SVG_WARNINGS {
        warnings.push(message);
    } else {
        *dropped = dropped.saturating_add(1);
    }
}

impl<K> ImportContext<'_, '_, K> {
    fn warn(&mut self, message: String) {
        push_warning(&mut self.warnings, &mut self.dropped_warnings, message);
    }
}

/// Imports `node`, then drops the groups it opened when its subtree added no shapes. Those
/// groups never had their metadata copied or charged against the metadata limit.
fn import_node<'a, 'input, K: Kind>(
    node: roxmltree::Node<'a, 'input>,
    inherited: ImportState<K>,
    depth: usize,
    context: &mut ImportContext<'a, 'input, K>,
) -> Result<(), Error> {
    let (groups, shapes) = (context.groups.len(), context.shapes.len());
    import_element(node, inherited, depth, context)?;
    if context.shapes.len() == shapes {
        context.groups.truncate(groups);
        context.uncharged_groups.truncate(groups);
    }
    Ok(())
}

fn import_element<'a, 'input, K: Kind>(
    node: roxmltree::Node<'a, 'input>,
    inherited: ImportState<K>,
    depth: usize,
    context: &mut ImportContext<'a, 'input, K>,
) -> Result<(), Error> {
    context.visited = context.visited.checked_add(1).ok_or_else(|| svg_error(context.path_name, "SVG node counter overflow"))?;
    if context.visited > MAX_SVG_NODES {
        return Err(svg_error(context.path_name, "SVG exceeds the 100,000-node import limit"));
    }
    if depth > MAX_SVG_DEPTH {
        return Err(svg_error(context.path_name, "SVG nesting exceeds 128 levels"));
    }
    let tag = node.tag_name().name();
    // Definitions are not drawable content unless instantiated via `<use>`;
    // references resolve directly into supported targets inside these containers.
    // A marker's content is drawn only at path vertices, never where it is declared.
    if matches!(tag, "defs" | "symbol" | "clipPath" | "mask" | "pattern" | "marker") {
        return Ok(());
    }
    if tag == "svg" && depth > 0 && ["x", "y", "width", "height", "viewBox", "preserveAspectRatio"].iter().any(|a| node.has_attribute(*a)) {
        return Err(svg_error(context.path_name, "a nested <svg> with its own viewport is not supported yet"));
    }
    let mut state = inherited.clone();
    // SVG presentation attributes and inline declarations inherit. `display`
    // is different: a descendant cannot override an ancestor's display:none.
    if node.attribute("display") == Some("none") {
        state.display_none = true;
    }
    if let Some(transform) = node.attribute("transform") {
        let local = parse_transform(transform).map_err(|e| svg_error(context.path_name, &format!("<{}> transform: {e}", tag)))?;
        state.transform = compose(inherited.transform, local);
    }
    if tag == "g" && node.attribute((INKSCAPE_NS, "groupmode")) == Some("layer") {
        let name = node.attribute((INKSCAPE_NS, "label")).or_else(|| node.attribute("id")).unwrap_or("");
        state.layer = Some(name.chars().take(MAX_LAYER_NAME).collect::<String>().into());
    }
    context.charge_cascade()?;
    let style = computed_style(node, &state.inherited_style, &context.css_rules, K::PROPERTIES, &mut context.selector_checks);
    context.check_selector_budget()?;
    state.inherited_style = inheritable(&style);
    if let Some(kind) = K::of(&style, node.attribute("class").unwrap_or("")) {
        state.kind = kind;
    }
    if style.get("display").is_some_and(|v| v == "none") {
        state.display_none = true;
    }
    if let Some(visibility) = style.get("visibility") {
        state.visibility_hidden = visibility == "hidden" || visibility == "collapse";
    }
    let color_property = style.get("stroke").or_else(|| style.get("fill"));
    if state.kind.skips_unpainted() && color_property.is_some_and(|v| *v == "none") {
        // A line with fill:none can still be a cut path; stroke:none plus
        // fill:none is empty and can safely be ignored.
        if style.get("stroke").is_some_and(|v| v == "none") && style.get("fill").is_some_and(|v| v == "none") {
            state.display_none = true;
        }
    }
    if tag == "g" && !state.display_none {
        let index = context.groups.len();
        context.groups.push(Group { parent: state.group, source_id: None, label: None, kind: state.kind.clone(), attributes: Vec::new() });
        context.uncharged_groups.push(Some(node));
        state.group = Some(index);
    }
    if !state.display_none && !state.visibility_hidden {
        for (property, effect) in [("mask", "the art is imported unmasked"), ("filter", "the art is imported unfiltered")] {
            if style.get(property).is_some_and(|v| v != "none") {
                context.warn(format!("{}: {property} ignored; {effect}", label(node)));
            }
        }
    }
    if tag == "text" {
        // Hidden text is skipped quietly; its <tspan>s never reach the geometry readers.
        if !state.display_none && !state.visibility_hidden {
            let content: String = node
                .descendants()
                .filter(|n| n.is_text())
                .filter_map(|n| n.text())
                .collect::<String>()
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .chars()
                .take(40)
                .collect();
            context.warn(format!("{} {content:?} skipped: SVG text needs fonts; convert text to paths before importing", label(node)));
        }
        return Ok(());
    }
    if let Some(value) = style.get("clip-path").filter(|v| v.as_str() != "none")
        && let Some(region) = clip_region(node, value, state.transform, context)?
    {
        if state.clips.len() >= MAX_SVG_CLIPS {
            return Err(svg_error(context.path_name, "clip-path nesting exceeds 16 levels"));
        }
        state.clips.push(region);
    }
    if tag == "use" {
        if !state.display_none {
            let href = node
                .attribute("href")
                .or_else(|| node.attribute(("http://www.w3.org/1999/xlink", "href")))
                .ok_or_else(|| svg_error(context.path_name, "<use> has no href reference"))?;
            let id = href
                .strip_prefix('#')
                .filter(|id| !id.is_empty())
                .ok_or_else(|| svg_error(context.path_name, "<use> supports only local fragment references"))?;
            if context.reference_stack.iter().any(|active| active == id) {
                return Err(svg_error(context.path_name, &format!("cyclic <use> reference to #{id}")));
            }
            let target =
                context.id_index.get(id).copied().ok_or_else(|| svg_error(context.path_name, &format!("<use> references missing id #{id}")))?;
            if !matches!(target.tag_name().name(), "g" | "symbol" | "path" | "rect" | "circle" | "ellipse" | "line" | "polyline" | "polygon") {
                return Err(svg_error(context.path_name, &format!("<use> reference #{id} targets unsupported <{}>", target.tag_name().name())));
            }
            let x = use_viewport_length(node, "x", 0.0, context.user_units_mm, context.path_name)?;
            let y = use_viewport_length(node, "y", 0.0, context.user_units_mm, context.path_name)?;
            if x > 1.0e9 || y > 1.0e9 {
                return Err(svg_error(context.path_name, "<use> coordinates exceed ±1e9"));
            }
            context.instance_count =
                context.instance_count.checked_add(1).ok_or_else(|| svg_error(context.path_name, "SVG use-instance counter overflow"))?;
            if context.instance_count > MAX_SVG_INSTANCES {
                return Err(svg_error(context.path_name, "SVG exceeds the 10,000 use-instance limit"));
            }
            if target.tag_name().name() == "symbol" {
                import_symbol(target, node, state, x, y, depth + 1, context)?;
                return Ok(());
            }
            state.transform = compose(state.transform, kurbo::Affine::translate((x, y)));
            context.reference_stack.push(id.to_string());
            let result = import_node(target, state, depth + 1, context);
            context.reference_stack.pop();
            return result;
        }
        return Ok(());
    }
    if !state.display_none
        && !state.visibility_hidden
        && let Some((path, drawable)) = geometry_for(node, context.user_units_mm, context.path_name)?
    {
        context.charge_segments(&path)?;
        let transformed = transform_path(&path, state.transform);
        validate_import_path(&transformed, context.path_name)?;
        if drawable {
            context.charge_group_metadata(state.group)?;
        }
        context.shapes.extend(drawable.then(|| Shape {
            path: transformed,
            kind: state.kind.clone(),
            label: label(node),
            stroke: stroke_paint(&style),
            has_fill: style.get("fill").is_none_or(|value| value != "none"),
            has_stroke: style.get("stroke").is_some_and(|value| value != "none"),
            fill_rule: if style.get("fill-rule").is_some_and(|value| value == "evenodd") { FillRule::EvenOdd } else { FillRule::NonZero },
            clips: state.clips.clone(),
            layer: state.layer.as_deref().map(str::to_string),
            group: state.group,
        }));
    }
    for child in node.children().filter(|n| n.is_element()) {
        import_node(child, state.clone(), depth + 1, context)?;
    }
    Ok(())
}

fn import_symbol<'a, 'input, K: Kind>(
    symbol: roxmltree::Node<'a, 'input>,
    use_node: roxmltree::Node<'a, 'input>,
    mut state: ImportState<K>,
    x: f64,
    y: f64,
    depth: usize,
    context: &mut ImportContext<'a, 'input, K>,
) -> Result<(), Error> {
    if depth > MAX_SVG_DEPTH {
        return Err(svg_error(context.path_name, "SVG nesting exceeds 128 levels"));
    }
    let id = symbol.attribute("id").ok_or_else(|| svg_error(context.path_name, "<use> symbol target is missing its id"))?;
    if symbol.attribute("display") == Some("none") {
        return Ok(());
    }
    if let Some(transform) = symbol.attribute("transform") {
        let local = parse_transform(transform).map_err(|e| svg_error(context.path_name, &format!("<symbol> transform: {e}")))?;
        state.transform = compose(state.transform, local);
    }
    context.charge_cascade()?;
    let style = computed_style(symbol, &state.inherited_style, &context.css_rules, K::PROPERTIES, &mut context.selector_checks);
    context.check_selector_budget()?;
    if style.get("display").is_some_and(|value| value == "none") {
        return Ok(());
    }
    if let Some(visibility) = style.get("visibility") {
        state.visibility_hidden = visibility == "hidden" || visibility == "collapse";
    }
    if let Some(kind) = K::of(&style, symbol.attribute("class").unwrap_or("")) {
        state.kind = kind;
    }
    state.inherited_style = inheritable(&style);

    if let Some(raw_view_box) = symbol.attribute("viewBox") {
        let values = parse_number_list(raw_view_box)
            .filter(|values| values.len() == 4)
            .ok_or_else(|| svg_error(context.path_name, "<symbol> viewBox must contain four finite numbers"))?;
        let (min_x, min_y, vb_w, vb_h) = (values[0], values[1], values[2], values[3]);
        if values.iter().any(|value| value.abs() > 1.0e9) {
            return Err(svg_error(context.path_name, "<symbol> viewBox exceeds ±1e9"));
        }
        if vb_w <= 0.0 || vb_h <= 0.0 {
            return Err(svg_error(context.path_name, "<symbol> viewBox dimensions must be positive"));
        }
        let width = use_viewport_length(use_node, "width", vb_w, context.user_units_mm, context.path_name)?;
        let height = use_viewport_length(use_node, "height", vb_h, context.user_units_mm, context.path_name)?;
        if width == 0.0 || height == 0.0 {
            return Ok(());
        }
        let preserve = symbol.attribute("preserveAspectRatio").unwrap_or("xMidYMid meet");
        let viewport = preserve_viewbox_transform(min_x, min_y, vb_w, vb_h, width, height, preserve)
            .map_err(|message| svg_error(context.path_name, &format!("<symbol>: {message}")))?;
        if !viewport.as_coeffs().iter().all(|value| value.is_finite()) {
            return Err(svg_error(context.path_name, "<symbol> viewport transform is not finite"));
        }
        state.transform = compose(state.transform, kurbo::Affine::translate((x, y)));
        state.transform = compose(state.transform, viewport);
    } else {
        state.transform = compose(state.transform, kurbo::Affine::translate((x, y)));
    }

    context.reference_stack.push(id.to_string());
    let result = import_children(symbol, state, depth, context);
    context.reference_stack.pop();
    result
}

fn use_viewport_length(
    use_node: roxmltree::Node<'_, '_>,
    attribute: &str,
    fallback: f64,
    user_units_mm: bool,
    path_name: &str,
) -> Result<f64, Error> {
    let Some(raw) = use_node.attribute(attribute) else {
        return Ok(fallback);
    };
    let value =
        parse_length_user_units(raw, user_units_mm).ok_or_else(|| svg_error(path_name, &format!("<use> {attribute} must be a finite SVG length")))?;
    if value.abs() > 1.0e9 || (attribute != "x" && attribute != "y" && value < 0.0) {
        return Err(svg_error(path_name, &format!("<use> {attribute} is outside its supported range")));
    }
    Ok(value)
}

fn import_children<'a, 'input, K: Kind>(
    parent: roxmltree::Node<'a, 'input>,
    state: ImportState<K>,
    depth: usize,
    context: &mut ImportContext<'a, 'input, K>,
) -> Result<(), Error> {
    if depth > MAX_SVG_DEPTH {
        return Err(svg_error(context.path_name, "SVG nesting exceeds 128 levels"));
    }
    for child in parent.children().filter(|node| node.is_element()) {
        import_node(child, state.clone(), depth + 1, context)?;
    }
    Ok(())
}

/// The properties children inherit: `display`, `clip-path`, `mask` and `filter` are
/// not inherited (SVG 1.1 property index; CSS Masking §5, Filter Effects §5).
fn inheritable(style: &StyleMap) -> StyleMap {
    style
        .iter()
        .filter(|(key, _)| !matches!(key.as_str(), "display" | "clip-path" | "mask" | "filter"))
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect()
}

/// `<tag id="…">` for warnings, so a user can find the element in the file.
fn label(node: roxmltree::Node<'_, '_>) -> String {
    let tag = node.tag_name().name();
    match node.attribute("id") {
        Some(id) => format!("<{tag} id={:?}>", id.chars().take(64).collect::<String>()),
        None => format!("<{tag}>"),
    }
}

/// The colour a shape is stroked in, as written, or `None` for no stroke or a paint server
/// without a colour fallback (SVG 2 §13.2 `<paint>`).
fn stroke_paint(style: &StyleMap) -> Option<String> {
    let raw = style.get("stroke")?.trim();
    // `url(#gradient) red`: the colour after the reference is the fallback.
    let paint = match raw.strip_prefix("url(") {
        Some(rest) => rest.split_once(')')?.1.trim(),
        None => raw,
    };
    let paint = if paint.eq_ignore_ascii_case("currentcolor") {
        // `color`'s initial value is the user agent's; black is what every browser uses.
        style.get("color").map_or("black", String::as_str)
    } else {
        paint
    };
    if paint.is_empty() || paint == "none" || paint.eq_ignore_ascii_case("transparent") {
        return None;
    }
    Some(paint.to_string())
}

/// The document-space region of `clip-path: url(#id)` on `node` (CSS Masking §6) as an index
/// into the context's clips, or `None` with a warning when it cannot be applied.
fn clip_region<K>(
    node: roxmltree::Node<'_, '_>,
    value: &str,
    transform: kurbo::Affine,
    context: &mut ImportContext<'_, '_, K>,
) -> Result<Option<usize>, Error> {
    let id = value
        .trim()
        .strip_prefix("url(")
        .and_then(|rest| rest.strip_suffix(')'))
        .map(|inner| inner.trim().trim_matches(['"', '\'']))
        .and_then(|inner| inner.strip_prefix('#'));
    let Some(target) = id.and_then(|id| context.id_index.get(id).copied()) else {
        context.warn(format!(
            "{}: clip-path {:?} is not a local <clipPath> reference; imported unclipped",
            label(node),
            value.chars().take(64).collect::<String>()
        ));
        return Ok(None);
    };
    if target.tag_name().name() != "clipPath" {
        context.warn(format!("{}: clip-path targets {}, not a <clipPath>; imported unclipped", label(node), label(target)));
        return Ok(None);
    }
    if target.attribute("clipPathUnits") == Some("objectBoundingBox") {
        context.warn(format!("{}: objectBoundingBox clip units are not supported; imported unclipped", label(target)));
        return Ok(None);
    }
    if target.attribute("clip-path").is_some() {
        context.warn(format!("{}: a clip-path on a <clipPath> is not applied", label(target)));
    }
    let mut space = transform;
    if let Some(raw) = target.attribute("transform") {
        let local = parse_transform(raw).map_err(|e| svg_error(context.path_name, &format!("<clipPath> transform: {e}")))?;
        space = compose(space, local);
    }
    let mut pieces = Vec::new();
    for child in target.children().filter(|n| n.is_element()) {
        let tag = child.tag_name().name();
        if child.attribute("display") == Some("none") {
            continue;
        }
        if !matches!(tag, "path" | "rect" | "circle" | "ellipse" | "line" | "polyline" | "polygon") {
            if !matches!(tag, "title" | "desc" | "metadata") {
                context.warn(format!("{}: {} inside a clip path is not supported; it adds nothing to the clip", label(target), label(child)));
            }
            continue;
        }
        let Some((path, drawable)) = geometry_for(child, context.user_units_mm, context.path_name)? else {
            continue;
        };
        let mut child_space = space;
        if let Some(raw) = child.attribute("transform") {
            let local = parse_transform(raw).map_err(|e| svg_error(context.path_name, &format!("<{tag}> transform: {e}")))?;
            child_space = compose(child_space, local);
        }
        context.charge_segments(&path)?;
        let path = transform_path(&path, child_space);
        validate_import_path(&path, context.path_name)?;
        let evenodd = child.attribute("clip-rule").or(target.attribute("clip-rule"));
        let rule = if evenodd == Some("evenodd") { FillRule::EvenOdd } else { FillRule::NonZero };
        context.clip_pieces += 1;
        if context.clip_pieces > MAX_SVG_CLIP_PIECES {
            return Err(svg_error(context.path_name, "SVG clip paths exceed the 100,000-piece limit"));
        }
        pieces.extend(drawable.then_some((path, rule)));
    }
    context.clips.push(Clip { pieces });
    Ok(Some(context.clips.len() - 1))
}

fn geometry_for(node: roxmltree::Node<'_, '_>, user_units_mm: bool, path_name: &str) -> Result<Option<(BezPath, bool)>, Error> {
    let tag = node.tag_name().name();
    let number = |name: &str, default: f64| -> Result<f64, Error> {
        match node.attribute(name) {
            Some(value) => {
                parse_length_user_units(value, user_units_mm).ok_or_else(|| svg_error(path_name, &format!("<{tag}> has invalid {name}={value:?}")))
            }
            None => Ok(default),
        }
    };
    // Non-rendering basic shapes still carry their original geometry through validation.
    let mut drawable = true;
    let path = match tag {
        "svg" | "g" | "defs" | "symbol" | "clipPath" | "mask" | "pattern" | "title" | "desc" | "metadata" | "style" | "stop" | "namedview"
        | "guide" | "perspective" => return Ok(None),
        "path" => {
            let d = node.attribute("d").ok_or_else(|| svg_error(path_name, "<path> has no d attribute"))?;
            BezPath::from_svg(&smooth_starts(d)).map_err(|e| svg_error(path_name, &format!("bad path data: {e}")))?
        }
        "rect" => {
            let x = number("x", 0.0)?;
            let y = number("y", 0.0)?;
            let w = number("width", 0.0)?;
            let h = number("height", 0.0)?;
            if w < 0.0 || h < 0.0 {
                return Err(svg_error(path_name, "<rect> width/height cannot be negative"));
            }
            let rx = number("rx", number("ry", 0.0)?)?;
            let ry = number("ry", rx)?;
            if rx < 0.0 || ry < 0.0 {
                return Err(svg_error(path_name, "<rect> corner radii cannot be negative"));
            }
            drawable = w != 0.0 && h != 0.0;
            rounded_rect(x, y, w, h, rx.min(w / 2.0), ry.min(h / 2.0))
        }
        "circle" => {
            let cx = number("cx", 0.0)?;
            let cy = number("cy", 0.0)?;
            let r = number("r", 0.0)?;
            if r < 0.0 {
                return Err(svg_error(path_name, "<circle> radius cannot be negative"));
            }
            drawable = r != 0.0;
            ellipse_path(cx, cy, r, r)
        }
        "ellipse" => {
            let cx = number("cx", 0.0)?;
            let cy = number("cy", 0.0)?;
            let rx = number("rx", 0.0)?;
            let ry = number("ry", 0.0)?;
            if rx < 0.0 || ry < 0.0 {
                return Err(svg_error(path_name, "<ellipse> radii cannot be negative"));
            }
            drawable = rx != 0.0 && ry != 0.0;
            ellipse_path(cx, cy, rx, ry)
        }
        "line" => {
            let mut p = BezPath::new();
            p.move_to(kurbo::Point::new(number("x1", 0.0)?, number("y1", 0.0)?));
            p.line_to(kurbo::Point::new(number("x2", 0.0)?, number("y2", 0.0)?));
            p
        }
        "polyline" | "polygon" => {
            let points = node.attribute("points").ok_or_else(|| svg_error(path_name, &format!("<{tag}> has no points attribute")))?;
            points_path(points, tag == "polygon", path_name)?
        }
        "text" | "tspan" | "image" | "foreignObject" => {
            return Err(svg_error(path_name, &format!("<{tag}> is not supported yet")));
        }
        name if is_supported_non_drawable(name) => return Ok(None),
        _ => {
            return Err(svg_error(path_name, &format!("unsupported SVG element <{tag}>; import stopped to avoid silently dropping art")));
        }
    };
    Ok(Some((path, drawable)))
}

/// Path data with every smooth segment (`S`, `T`) that has no control point to reflect made to
/// start at the current point (SVG 2 §9.3.6, §9.3.7). kurbo's reader reflects whatever control
/// point came last: a quadratic's for `S`, a cubic's for `T`, and the one before a `Z`.
fn smooth_starts(d: &str) -> std::borrow::Cow<'_, str> {
    // What to write before the letter at each byte offset. Letters other than the exponent's
    // are commands; repeated segments without a letter keep their command's kind.
    let mut inserts: Vec<(usize, &str)> = Vec::new();
    let mut prev = 0u8;
    for (at, c) in d.bytes().enumerate().filter(|(_, c)| c.is_ascii_alphabetic() && !matches!(c, b'e' | b'E')) {
        let before = prev.to_ascii_uppercase();
        let stale = match c.to_ascii_uppercase() {
            b'S' => matches!(before, b'Q' | b'T' | b'Z'),
            b'T' => matches!(before, b'C' | b'S' | b'Z'),
            _ => false,
        };
        if stale {
            // After a close, a move of no length starts the subpath the segment would start
            // anyway. shortcut: inside a subpath it takes a line of no length, which stays in
            // the result; exact needs a path data reader of our own.
            inserts.push((at, if before == b'Z' { "m0 0" } else { "l0 0" }));
        }
        prev = c;
    }
    if inserts.is_empty() {
        return d.into();
    }
    let mut out = String::with_capacity(d.len() + inserts.len() * 4);
    let mut from = 0;
    for (at, text) in inserts {
        // Each offset is at an ASCII letter, so a character boundary.
        out.push_str(d.get(from..at).unwrap_or_default());
        out.push_str(text);
        from = at;
    }
    out.push_str(d.get(from..).unwrap_or_default());
    out.into()
}

fn is_supported_non_drawable(tag: &str) -> bool {
    matches!(
        tag,
        "a" | "switch"
            | "marker"
            | "linearGradient"
            | "radialGradient"
            | "filter"
            | "feGaussianBlur"
            | "feOffset"
            | "feBlend"
            | "feColorMatrix"
            | "feComponentTransfer"
            | "feComposite"
            | "feConvolveMatrix"
            | "feDiffuseLighting"
            | "feDisplacementMap"
            | "feDistantLight"
            | "feDropShadow"
            | "feFlood"
            | "feFuncA"
            | "feFuncB"
            | "feFuncG"
            | "feFuncR"
            | "feImage"
            | "feMerge"
            | "feMergeNode"
            | "feMorphology"
            | "fePointLight"
            | "feSpecularLighting"
            | "feSpotLight"
            | "feTile"
            | "feTurbulence"
            | "animate"
            | "animateMotion"
            | "animateTransform"
            | "set"
            | "view"
            | "cursor"
            | "color-profile"
            | "font"
            | "font-face"
            | "glyph"
            | "missing-glyph"
    )
}

fn points_path(points: &str, closed: bool, path_name: &str) -> Result<BezPath, Error> {
    let values = parse_number_list(points).ok_or_else(|| svg_error(path_name, "invalid points list"))?;
    if values.len() % 2 != 0 {
        return Err(svg_error(path_name, "points list must contain coordinate pairs"));
    }
    if values.len() / 2 > 500_000 {
        return Err(svg_error(path_name, "a polygon exceeds the 500,000-point limit"));
    }
    let mut path = BezPath::new();
    let mut pairs = values.as_chunks::<2>().0.iter();
    if let Some(first) = pairs.next() {
        path.move_to(kurbo::Point::new(first[0], first[1]));
        for pair in pairs {
            path.line_to(kurbo::Point::new(pair[0], pair[1]));
        }
        if closed {
            path.close_path();
        }
    }
    Ok(path)
}

fn rounded_rect(x: f64, y: f64, w: f64, h: f64, rx: f64, ry: f64) -> BezPath {
    if rx <= 0.0 || ry <= 0.0 {
        let mut p = BezPath::new();
        p.move_to(kurbo::Point::new(x, y));
        p.line_to(kurbo::Point::new(x + w, y));
        p.line_to(kurbo::Point::new(x + w, y + h));
        p.line_to(kurbo::Point::new(x, y + h));
        p.close_path();
        return p;
    }
    let k = 0.552_284_749_830_793_6;
    let mut p = BezPath::new();
    p.move_to(kurbo::Point::new(x + rx, y));
    p.line_to(kurbo::Point::new(x + w - rx, y));
    p.curve_to(kurbo::Point::new(x + w - rx + k * rx, y), kurbo::Point::new(x + w, y + ry - k * ry), kurbo::Point::new(x + w, y + ry));
    p.line_to(kurbo::Point::new(x + w, y + h - ry));
    p.curve_to(kurbo::Point::new(x + w, y + h - ry + k * ry), kurbo::Point::new(x + w - rx + k * rx, y + h), kurbo::Point::new(x + w - rx, y + h));
    p.line_to(kurbo::Point::new(x + rx, y + h));
    p.curve_to(kurbo::Point::new(x + rx - k * rx, y + h), kurbo::Point::new(x, y + h - ry + k * ry), kurbo::Point::new(x, y + h - ry));
    p.line_to(kurbo::Point::new(x, y + ry));
    p.curve_to(kurbo::Point::new(x, y + ry - k * ry), kurbo::Point::new(x + rx - k * rx, y), kurbo::Point::new(x + rx, y));
    p.close_path();
    p
}

fn ellipse_path(cx: f64, cy: f64, rx: f64, ry: f64) -> BezPath {
    let k = 0.552_284_749_830_793_6;
    let mut p = BezPath::new();
    p.move_to(kurbo::Point::new(cx + rx, cy));
    p.curve_to(kurbo::Point::new(cx + rx, cy + k * ry), kurbo::Point::new(cx + k * rx, cy + ry), kurbo::Point::new(cx, cy + ry));
    p.curve_to(kurbo::Point::new(cx - k * rx, cy + ry), kurbo::Point::new(cx - rx, cy + k * ry), kurbo::Point::new(cx - rx, cy));
    p.curve_to(kurbo::Point::new(cx - rx, cy - k * ry), kurbo::Point::new(cx - k * rx, cy - ry), kurbo::Point::new(cx, cy - ry));
    p.curve_to(kurbo::Point::new(cx + k * rx, cy - ry), kurbo::Point::new(cx + rx, cy - k * ry), kurbo::Point::new(cx + rx, cy));
    p.close_path();
    p
}

pub const MAX_CSS_BYTES: usize = 1024 * 1024;
const MAX_CSS_RULES: usize = 10_000;
const MAX_CSS_PROPERTIES: usize = 32;
const SUPPORTED_STYLE_PROPERTIES: &[&str] =
    &["display", "visibility", "fill", "fill-rule", "stroke", "stroke-width", "color", "clip-path", "mask", "filter"];

/// Whether the cascade tracks `property`: the properties above and [`Kind::PROPERTIES`].
fn supported(extra: &[&str], property: &str) -> bool {
    SUPPORTED_STYLE_PROPERTIES.contains(&property) || extra.contains(&property)
}

type CssPriority = (bool, u32, u32, u32, usize);
type CascadeWinners = std::collections::HashMap<String, (CssPriority, String)>;

#[derive(Clone)]
pub(crate) struct CssRule {
    selectors: Vec<SimpleSelector>,
    declarations: StyleMap,
    important: std::collections::HashSet<String>,
    order: usize,
    /// What it declares as usvg reads it.
    #[cfg(feature = "tree-core")]
    cascade: std::sync::Arc<Cascade<String>>,
    /// The specificity that usvg gives the selector. None when usvg does not read the selector, or one beside it, and
    /// then may leave the rule out.
    #[cfg(feature = "tree-core")]
    rank: Option<[u8; 3]>,
    /// The selector as usvg's parser writes it.
    #[cfg(feature = "tree-core")]
    read_as: Option<String>,
}

/// What the rules that match an element declare.
#[cfg(feature = "tree-core")]
pub(crate) struct Matching<'a> {
    /// Those that usvg applies, in its order.
    pub(crate) applied: Vec<&'a Cascade<String>>,
    /// Those that usvg may leave out.
    pub(crate) unsure: Vec<&'a Cascade<String>>,
}

#[cfg(feature = "tree-core")]
impl CssRule {
    /// Whether matching one of its selectors can walk to a parent, ancestor or sibling.
    pub(crate) fn has_combinator(&self) -> bool {
        self.selectors.iter().any(|selector| !selector.combinators.is_empty())
    }

    /// The properties that name elements and that it sets, with their values.
    pub(crate) fn naming_declarations(&self) -> impl Iterator<Item = (&'static str, &str)> {
        self.cascade.values(0).map(|(property, value, _)| (property, value))
    }

    /// A rule for every element that usvg may leave out.
    pub(crate) fn for_any_element(cascade: Cascade<String>) -> Self {
        let any = CompoundSelector { tag: Some("*".into()), ..CompoundSelector::default() };
        CssRule {
            selectors: vec![SimpleSelector { compounds: vec![any], combinators: Vec::new(), specificity: (0, 0, 0) }],
            declarations: StyleMap::new(),
            important: std::collections::HashSet::new(),
            order: 0,
            cascade: std::sync::Arc::new(cascade),
            rank: None,
            read_as: None,
        }
    }

    /// Lets the rule replace nothing, as one that usvg may leave out.
    pub(crate) fn make_unsure(&mut self) {
        self.rank = None;
    }
}

/// What those of `read` declare that `rules` lacks, each different one once. `read` are the rules with a property of the
/// cascade that usvg reads in the same style sheets, in its order. `None` when usvg does not apply the rules that count
/// as sure in the order they have here.
#[cfg(feature = "tree-core")]
pub(crate) fn missing_rules<'a>(rules: &'a [CssRule], read: &[simplecss::Rule<'a>]) -> Option<Vec<Cascade<&'a str>>> {
    use std::collections::{HashMap, HashSet};
    // A number for all equal declarations. Those of a rule with many selectors are at one place and compared once.
    let mut places = HashMap::<*const u8, usize>::new();
    let mut numbers = HashMap::<Cascade<&'a str>, usize>::new();
    let mut number = |place: *const u8, cascade: &dyn Fn() -> Cascade<&'a str>| {
        *places.entry(place).or_insert_with(|| {
            let next = numbers.len();
            *numbers.entry(cascade()).or_insert(next)
        })
    };
    let mut sure = Vec::new();
    let mut unsure = HashSet::new();
    for rule in rules.iter().filter(|rule| rule.cascade.effects().next().is_some()) {
        let Some(selector) = rule.read_as.as_deref() else { continue };
        let declared = number(std::sync::Arc::as_ptr(&rule.cascade).cast(), &|| rule.cascade.as_strs());
        match rule.rank {
            Some(rank) => sure.push((rank, selector, declared)),
            None => _ = unsure.insert((selector, declared)),
        }
    }
    sure.sort_by_key(|(rank, _, _)| *rank);
    let mut sure = sure.into_iter().peekable();
    let mut missing = HashSet::new();
    for rule in read {
        let Some(first) = rule.declarations.first() else { continue };
        let declared = number(first.value.as_ptr(), &|| Cascade::declaring(&rule.declarations));
        let selector = rule.selector.to_string();
        let is_next = sure.next_if(|(_, own, held)| *own == selector && *held == declared).is_some();
        if !is_next && !unsure.contains(&(selector.as_str(), declared)) {
            missing.insert(declared);
        }
    }
    if sure.next().is_some() {
        return None;
    }
    Some(numbers.into_iter().filter(|(_, number)| missing.contains(number)).map(|(cascade, _)| cascade).collect())
}

/// Style rules, with an index of what their selectors ask of the element they style.
pub(crate) struct IndexedRules<'a> {
    /// Each selector that can change a style or take a step, with its rule, in the order of the rules.
    selectors: Vec<(&'a CssRule, &'a SimpleSelector)>,
    index: SelectorIndex,
}

impl<'a> IndexedRules<'a> {
    pub(crate) fn new(rules: &'a [CssRule]) -> Self {
        let mut selectors: Vec<_> = rules.iter().flat_map(|rule| rule.selectors.iter().map(move |selector| (rule, selector))).collect();
        // A rule changes nothing when later ones with the same selector set each of its properties. Those with a
        // combinator stay, because the steps of each count.
        let mut set = std::collections::HashMap::<&SimpleSelector, std::collections::HashSet<(&str, bool)>>::new();
        selectors.reverse();
        selectors.retain(|(rule, selector)| {
            if !selector.combinators.is_empty() {
                return true;
            }
            let set = set.entry(*selector).or_default();
            rule.declarations.keys().filter(|property| set.insert((property, rule.important.contains(*property)))).count() > 0
        });
        selectors.reverse();
        Self::with_index(selectors)
    }

    /// The rules for [`IndexedRules::matching`].
    #[cfg(feature = "tree-core")]
    pub(crate) fn for_cascade(rules: &'a [CssRule]) -> Self {
        // Of the rules with the same selector, these change something for a property: the first important one, the first
        // one with an `inherit`, which can be as important, and the last of the others. Those with a combinator stay,
        // because the steps of each count. So does each value of a rule that usvg may leave out.
        let mut first = std::collections::HashSet::<(&SimpleSelector, usize, bool)>::new();
        let mut last = std::collections::HashSet::<(&SimpleSelector, usize)>::new();
        let mut unsure = std::collections::HashSet::<(&SimpleSelector, &str, &str, Inherits, Slots)>::new();
        let selectors: Vec<_> = rules.iter().flat_map(|rule| rule.selectors.iter().map(move |selector| (rule, selector))).collect();
        let mut kept = Vec::with_capacity(selectors.len());
        for (rule, selector) in &selectors {
            let mut keep = !selector.combinators.is_empty();
            if rule.rank.is_none() {
                for (property, value, inherits) in rule.cascade.values(0) {
                    keep |= unsure.insert((selector, property, value, inherits, rule.cascade.important(0)));
                }
                kept.push(keep);
                continue;
            }
            for (slot, important, inherits) in rule.cascade.effects() {
                keep |= important && first.insert((selector, slot, true));
                keep |= inherits && first.insert((selector, slot, false));
            }
            kept.push(keep);
        }
        for ((rule, selector), keep) in selectors.iter().zip(&mut kept).rev().filter(|((rule, _), _)| rule.rank.is_some()) {
            for (slot, _, _) in rule.cascade.effects().filter(|(_, important, _)| !important) {
                *keep |= last.insert((selector, slot));
            }
        }
        Self::with_index(selectors.into_iter().zip(kept).filter_map(|(selector, keep)| keep.then_some(selector)).collect())
    }

    /// What the rules that match `node` declare. Adds the steps of their combinators to `checks`.
    #[cfg(feature = "tree-core")]
    pub(crate) fn matching(&self, node: roxmltree::Node<'_, '_>, checks: &mut usize) -> Matching<'a> {
        let mut applied = Vec::new();
        let mut unsure = Vec::new();
        for (rule, selector) in self.candidates(node) {
            if selector.matches(node, has_word_between_spaces, checks) {
                match rule.rank {
                    Some(rank) => applied.push((rank, &*rule.cascade)),
                    None => unsure.push(&*rule.cascade),
                }
            }
        }
        applied.sort_by_key(|(rank, _)| *rank);
        Matching { applied: applied.into_iter().map(|(_, cascade)| cascade).collect(), unsure }
    }

    fn with_index(selectors: Vec<(&'a CssRule, &'a SimpleSelector)>) -> Self {
        let mut index = SelectorIndex::default();
        for (number, (_, selector)) in selectors.iter().enumerate() {
            index.add(selector.compounds.last().map(CompoundSelector::keys).unwrap_or_default(), number);
        }
        IndexedRules { selectors, index }
    }

    /// Those of the selectors that `node` may match, each with its rule, in the order of the rules. It matches no other.
    fn candidates(&self, node: roxmltree::Node<'_, '_>) -> impl Iterator<Item = (&'a CssRule, &'a SimpleSelector)> {
        self.index.candidates(node).into_iter().filter_map(|number| self.selectors.get(number).copied())
    }
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct SimpleSelector {
    compounds: Vec<CompoundSelector>,
    /// Between consecutive compounds: ' ' descendant, '>' child, '+' next sibling,
    /// '~' later sibling (Selectors Level 3 §8).
    combinators: Vec<char>,
    specificity: (u32, u32, u32),
}

/// `[name]` or `[name op value]`, op one of `=`, `~`, `^`, `$`, `*`, `|`.
type AttributeSelector = (String, Option<(char, String)>);

#[derive(Clone, Default, PartialEq, Eq, Hash)]
struct CompoundSelector {
    tag: Option<String>,
    id: Option<String>,
    classes: Vec<String>,
    attributes: Vec<AttributeSelector>,
    first_child: bool,
    last_child: bool,
    root: bool,
    /// `:not(…)` arguments; each is a compound without its own `:not`.
    nots: Vec<CompoundSelector>,
}

/// Whether the value of an attribute that is a list of words, such as `class`, has a word.
type HasWord = fn(list: &str, word: &str) -> bool;

fn has_word(list: &str, word: &str) -> bool {
    list.split_ascii_whitespace().any(|own| own == word)
}

/// [`has_word`] as usvg reads a list: a tab or a line break that a character reference leaves in it is a part of a word.
#[cfg(feature = "tree-core")]
fn has_word_between_spaces(list: &str, word: &str) -> bool {
    list.split(' ').any(|own| own == word)
}

impl CompoundSelector {
    /// What it asks of an element, as far as [`SelectorIndex`] looks it up.
    fn keys(&self) -> Vec<Key> {
        let mut keys: Vec<Key> = self.classes.iter().cloned().map(Key::Class).collect();
        keys.extend(self.id.clone().map(|id| Key::Attribute("id".into(), id)));
        keys.extend(self.attributes.iter().filter_map(|(name, test)| match test {
            Some(('=', value)) => Some(Key::Attribute(name.clone(), value.clone())),
            _ => None,
        }));
        keys.extend(self.tag.clone().filter(|tag| tag != "*").map(Key::Name));
        keys
    }

    fn matches(&self, node: roxmltree::Node<'_, '_>, has_word: HasWord) -> bool {
        if self.tag.as_deref().is_some_and(|tag| tag != "*" && tag != node.tag_name().name()) {
            return false;
        }
        if self.id.as_deref().is_some_and(|id| node.attribute("id") != Some(id)) {
            return false;
        }
        let class_attribute = node.attribute("class").unwrap_or("");
        if self.classes.iter().any(|class| !has_word(class_attribute, class)) {
            return false;
        }
        if (self.first_child && node.prev_sibling_element().is_some())
            || (self.last_child && node.next_sibling_element().is_some())
            || (self.root && node.parent_element().is_some())
            || self.nots.iter().any(|not| not.matches(node, has_word))
        {
            return false;
        }
        self.attributes.iter().all(|(name, test)| {
            let Some(actual) = node.attribute(name.as_str()) else {
                return false;
            };
            let Some((op, value)) = test else {
                return true;
            };
            let value = value.as_str();
            match op {
                '=' => actual == value,
                '~' => has_word(actual, value),
                '^' => !value.is_empty() && actual.starts_with(value),
                '$' => !value.is_empty() && actual.ends_with(value),
                '*' => !value.is_empty() && actual.contains(value),
                '|' => actual == value || actual.strip_prefix(value).is_some_and(|rest| rest.starts_with('-')),
                _ => false,
            }
        })
    }

    fn specificity(&self) -> (u32, u32, u32) {
        let mut total = (
            u32::from(self.id.is_some()),
            (self.classes.len() + self.attributes.len()) as u32 + u32::from(self.first_child) + u32::from(self.last_child) + u32::from(self.root),
            u32::from(self.tag.as_deref().is_some_and(|tag| tag != "*")),
        );
        // `:not()` counts as its argument (Selectors Level 3 §16).
        for not in &self.nots {
            let (a, b, c) = not.specificity();
            total = (total.0 + a, total.1 + b, total.2 + c);
        }
        total
    }
}

impl SimpleSelector {
    /// Whether `node` matches. Each compound tested on a parent, ancestor or sibling during the walk
    /// adds one to `checks`; past `MAX_CSS_SELECTOR_CHECKS` the walk stops and later calls make none (the
    /// caller then refuses the document), so a flat run of siblings under `a ~ b` cannot cost one walk per
    /// element or selector unbounded.
    ///
    /// A descendant or later-sibling step that found its element looks farther when the rest of the selector does not
    /// match from there. Only the last step of each kind can still find another element: once the ancestors of an element
    /// have run out, those farther up have only some of the same ones, and so it is with siblings.
    fn matches<'a, 'input>(&self, node: roxmltree::Node<'a, 'input>, has_word: HasWord, checks: &mut usize) -> bool {
        let Some(last) = self.compounds.last() else {
            return false;
        };
        if *checks > MAX_CSS_SELECTOR_CHECKS || !last.matches(node, has_word) {
            return false;
        }
        let toward = |at: usize, n: roxmltree::Node<'a, 'input>| {
            let is_up = matches!(self.combinators.get(at), Some('>' | ' '));
            (at, if is_up { n.parent_element() } else { n.prev_sibling_element() })
        };
        // The compounds before this one are still to match, and it matched `current`.
        let (mut matched, mut current) = (self.combinators.len(), node);
        // The last element looked at by a descendant step and by a later-sibling step after it, with the compound of each.
        let (mut ancestor, mut sibling) = (None, None);
        while let Some(before) = matched.checked_sub(1) {
            let mut candidate = toward(before, current);
            loop {
                let (at, found) = candidate;
                match (self.combinators.get(at), found) {
                    (Some(' '), Some(n)) => (ancestor, sibling) = (Some((at, n)), None),
                    (Some(' '), None) => return false,
                    (Some('~'), _) => sibling = found.map(|n| (at, n)),
                    // The siblings farther back have the same parent.
                    (Some('>'), _) => sibling = None,
                    _ => {}
                }
                if let Some(n) = found {
                    *checks = checks.saturating_add(1);
                    if *checks > MAX_CSS_SELECTOR_CHECKS {
                        return false;
                    }
                    if self.compounds.get(at).is_some_and(|compound| compound.matches(n, has_word)) {
                        (matched, current) = (at, n);
                        break;
                    }
                }
                let Some((at, n)) = sibling.or(ancestor) else {
                    return false;
                };
                candidate = toward(at, n);
            }
        }
        true
    }
}

/// CSS block at-rules whose content never styles geometry; skipped without a warning.
const QUIET_AT_RULES: &[&str] = &["font-face", "keyframes", "-webkit-keyframes", "page", "counter-style", "charset", "namespace"];

/// Whether the `media` of a `<style>` element lets it apply to a drawing on a screen.
pub(crate) fn is_for_screen(style: &roxmltree::Node<'_, '_>) -> bool {
    style.attribute("media").is_none_or(|media| matches!(media.trim(), "" | "all" | "screen"))
}

/// The rules of the style sheets with these texts, one after another.
pub(crate) fn parse_stylesheets<'a>(
    sheets: impl Iterator<Item = &'a str>,
    extra: &[&str],
    path_name: &str,
    warnings: &mut Vec<String>,
) -> Result<Vec<CssRule>, Error> {
    let mut rules = Vec::new();
    let mut dropped = 0usize;
    let mut warn = |message: String| push_warning(warnings, &mut dropped, message);
    for stylesheet in sheets {
        if stylesheet.len() > MAX_CSS_BYTES {
            return Err(svg_error(path_name, "CSS stylesheet exceeds the 1 MiB limit"));
        }
        let stylesheet = strip_css_comments(stylesheet);
        let mut rest = stylesheet.as_str();
        loop {
            rest = rest.trim_start();
            if rest.is_empty() {
                break;
            }
            if let Some(at_rule) = rest.strip_prefix('@') {
                let name: String =
                    at_rule.chars().take_while(|ch| ch.is_ascii_alphanumeric() || *ch == '-').take(64).collect::<String>().to_ascii_lowercase();
                let quiet = QUIET_AT_RULES.contains(&name.as_str());
                match at_rule_head(rest.bytes()) {
                    Some((open, b'{')) => {
                        let close = matching_brace(rest, open).ok_or_else(|| svg_error(path_name, "malformed CSS at-rule"))?;
                        if !quiet {
                            warn(format!("CSS @{name} block ignored; its rules are not applied"));
                        }
                        rest = rest.get(close + 1..).unwrap_or("");
                    }
                    Some((semi, _)) => {
                        if !quiet {
                            warn(format!("CSS @{name} ignored (external stylesheets are not loaded)"));
                        }
                        rest = rest.get(semi + 1..).unwrap_or("");
                    }
                    None => return Err(svg_error(path_name, "malformed CSS at-rule")),
                }
                continue;
            }
            let (Some(open), Some(close)) = (rest.find('{'), rest.find('}')) else {
                return Err(svg_error(path_name, "malformed CSS rule"));
            };
            if close < open {
                return Err(svg_error(path_name, "malformed CSS rule"));
            }
            let selector_text = rest.get(..open).unwrap_or("").trim();
            let raw_declarations = rest.get(open + 1..close).unwrap_or("");
            rest = rest.get(close + 1..).unwrap_or("");
            if selector_text.is_empty() {
                continue;
            }
            let (declarations, important) = parse_declarations(raw_declarations, extra, path_name)?;
            #[cfg(feature = "tree-core")]
            let cascade = std::sync::Arc::new(Cascade::of(raw_declarations).into_owned());
            // usvg can stop reading the selectors of a rule at one that it does not know.
            #[cfg(feature = "tree-core")]
            let is_sure = split_selector_list(selector_text).iter().all(|selector| simplecss::Selector::parse(selector).is_some());
            for selector in split_selector_list(selector_text) {
                let Some(parsed) = parse_selector(selector.trim()) else {
                    warn(format!("unsupported CSS selector {:?}; its rule is not applied", selector.chars().take(64).collect::<String>()));
                    continue;
                };
                #[cfg(feature = "tree-core")]
                let read = simplecss::Selector::parse(selector.trim());
                rules.push(CssRule {
                    selectors: vec![parsed],
                    declarations: declarations.clone(),
                    important: important.clone(),
                    order: rules.len(),
                    #[cfg(feature = "tree-core")]
                    cascade: cascade.clone(),
                    #[cfg(feature = "tree-core")]
                    rank: read.as_ref().filter(|_| is_sure).map(simplecss::Selector::specificity),
                    #[cfg(feature = "tree-core")]
                    read_as: read.map(|read| read.to_string()),
                });
                if rules.len() > MAX_CSS_RULES {
                    return Err(svg_error(path_name, "CSS exceeds the 10,000-rule limit"));
                }
            }
        }
    }
    if dropped > 0 {
        warnings.push(format!("…and {dropped} more CSS warnings"));
    }
    Ok(rules)
}

/// Byte index of the `{` or `;` that ends the head of the at-rule `css` starts with, and which of
/// the two it is. Reads no further, so a sheet of many at-rules is read once.
fn at_rule_head(css: impl Iterator<Item = u8>) -> Option<(usize, u8)> {
    css.enumerate().find(|(_, byte)| matches!(byte, b'{' | b';'))
}

/// Byte index of the `}` closing the `{` at `open`, counting nested blocks.
fn matching_brace(text: &str, open: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (index, byte) in text.bytes().enumerate().skip(open) {
        match byte {
            b'{' => depth += 1,
            b'}' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(index);
                }
            }
            _ => {}
        }
    }
    None
}

fn strip_css_comments(raw: &str) -> String {
    let mut output = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(start) = rest.find("/*") {
        output.push_str(&rest[..start]);
        let Some(end) = rest[start + 2..].find("*/") else {
            return output;
        };
        rest = &rest[start + end + 4..];
    }
    output.push_str(rest);
    output
}

fn split_selector_list(raw: &str) -> Vec<&str> {
    let mut selectors = Vec::new();
    let mut depth = 0usize;
    let mut start = 0usize;
    for (index, ch) in raw.char_indices() {
        match ch {
            '[' | '(' => depth += 1,
            ']' | ')' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                selectors.push(raw[start..index].trim());
                start = index + 1;
            }
            _ => {}
        }
    }
    selectors.push(raw[start..].trim());
    selectors
}

fn parse_selector(raw: &str) -> Option<SimpleSelector> {
    let mut compounds = Vec::new();
    let mut combinators = Vec::new();
    let mut compound = String::new();
    let mut depth = 0usize;
    let mut pending_space = false;
    for ch in raw.chars() {
        if matches!(ch, '[' | '(') {
            depth += 1;
            compound.push(ch);
        } else if matches!(ch, ']' | ')') {
            depth = depth.saturating_sub(1);
            compound.push(ch);
        } else if depth == 0 && ch.is_ascii_whitespace() {
            if !compound.is_empty() {
                compounds.push(parse_compound(&compound)?);
                compound.clear();
                pending_space = true;
            }
        } else if depth == 0 && matches!(ch, '>' | '+' | '~') {
            if !compound.is_empty() {
                compounds.push(parse_compound(&compound)?);
                compound.clear();
            } else if compounds.is_empty() || combinators.len() == compounds.len() {
                return None;
            }
            pending_space = false;
            combinators.push(ch);
        } else {
            if pending_space {
                combinators.push(' ');
                pending_space = false;
            }
            compound.push(ch);
        }
    }
    if !compound.is_empty() {
        compounds.push(parse_compound(&compound)?);
    }
    if compounds.is_empty() || combinators.len() + 1 != compounds.len() {
        return None;
    }
    let specificity = compounds.iter().fold((0, 0, 0), |total, part| {
        let (a, b, c) = part.specificity();
        (total.0 + a, total.1 + b, total.2 + c)
    });
    Some(SimpleSelector { compounds, combinators, specificity })
}

fn parse_compound(raw: &str) -> Option<CompoundSelector> {
    let mut selector = CompoundSelector::default();
    let chars: Vec<char> = raw.chars().collect();
    let mut index = 0usize;
    let name_char = |ch: &char| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_');
    if chars.first().is_some_and(|ch| *ch == '*' || ch.is_ascii_alphabetic() || *ch == '_') {
        let start = index;
        index += 1;
        while chars.get(index).is_some_and(|ch| name_char(ch) || *ch == '*') {
            index += 1;
        }
        selector.tag = Some(chars[start..index].iter().collect());
    }
    while let Some(&marker) = chars.get(index) {
        match marker {
            '#' | '.' => {
                index += 1;
                let start = index;
                while chars.get(index).is_some_and(name_char) {
                    index += 1;
                }
                if start == index {
                    return None;
                }
                let value: String = chars[start..index].iter().collect();
                if marker == '#' {
                    if selector.id.replace(value).is_some() {
                        return None;
                    }
                } else {
                    selector.classes.push(value);
                }
            }
            '[' => {
                index += 1;
                let start = index;
                while chars.get(index).is_some_and(|ch| *ch != ']') {
                    index += 1;
                }
                if index == chars.len() {
                    return None;
                }
                let content: String = chars[start..index].iter().collect();
                index += 1;
                selector.attributes.push(parse_attribute_selector(&content)?);
            }
            ':' => {
                index += 1;
                let start = index;
                while chars.get(index).is_some_and(name_char) {
                    index += 1;
                }
                let name: String = chars[start..index].iter().collect::<String>().to_ascii_lowercase();
                match name.as_str() {
                    "first-child" => selector.first_child = true,
                    "last-child" => selector.last_child = true,
                    "root" => selector.root = true,
                    "not" => {
                        if chars.get(index) != Some(&'(') {
                            return None;
                        }
                        let start = index + 1;
                        let end = start + chars.get(start..)?.iter().position(|ch| *ch == ')')?;
                        let inner: String = chars.get(start..end)?.iter().collect();
                        // One level only (Selectors Level 3): no recursion on hostile input.
                        if inner.contains(':') && inner.to_ascii_lowercase().contains(":not") {
                            return None;
                        }
                        selector.nots.push(parse_compound(inner.trim())?);
                        index = end + 1;
                    }
                    _ => return None,
                }
            }
            _ => return None,
        }
    }
    let empty = selector.tag.is_none()
        && selector.id.is_none()
        && selector.classes.is_empty()
        && selector.attributes.is_empty()
        && !selector.first_child
        && !selector.last_child
        && !selector.root
        && selector.nots.is_empty();
    (!empty).then_some(selector)
}

/// The inside of `[…]`: `name`, or `name` `op=` `value` with optional quotes.
fn parse_attribute_selector(content: &str) -> Option<AttributeSelector> {
    let Some((left, value)) = content.split_once('=') else {
        let name = content.trim();
        return (!name.is_empty()).then(|| (name.to_string(), None));
    };
    let left = left.trim_end();
    let (name, op) = match left.chars().last() {
        Some(op @ ('~' | '^' | '$' | '*' | '|')) => (&left[..left.len() - 1], op),
        _ => (left, '='),
    };
    let name = name.trim();
    if name.is_empty() {
        return None;
    }
    let value = value.trim();
    let quoted = ['"', '\''].into_iter().find_map(|quote| value.strip_prefix(quote)?.strip_suffix(quote));
    let value = quoted.unwrap_or_else(|| value.trim_matches(['"', '\'']));
    // No word of a list is empty or has white space in it.
    if op == '~' && (value.is_empty() || value.contains(|ch: char| ch.is_ascii_whitespace())) {
        return None;
    }
    Some((name.to_string(), Some((op, value.to_string()))))
}

fn parse_declarations(raw: &str, extra: &[&str], path_name: &str) -> Result<(StyleMap, std::collections::HashSet<String>), Error> {
    let mut declarations = StyleMap::new();
    let mut important = std::collections::HashSet::new();
    for declaration in strip_css_comments(raw).split(';') {
        let Some((property, value)) = declaration.split_once(':') else {
            if !declaration.trim().is_empty() {
                return Err(svg_error(path_name, "malformed CSS declaration"));
            }
            continue;
        };
        let property = property.trim().to_ascii_lowercase();
        if !supported(extra, property.as_str()) {
            continue;
        }
        if declarations.len() >= MAX_CSS_PROPERTIES {
            return Err(svg_error(path_name, "CSS rule has too many declarations"));
        }
        let (value, is_important) = strip_important(value.trim());
        if is_important {
            important.insert(property.clone());
        }
        declarations.insert(property, value.trim().to_string());
    }
    Ok((declarations, important))
}

pub(crate) fn computed_style(
    node: roxmltree::Node<'_, '_>,
    inherited: &StyleMap,
    rules: &IndexedRules<'_>,
    extra: &[&str],
    checks: &mut usize,
) -> StyleMap {
    let mut result = inherited.clone();
    result.remove("display");
    let mut winners = CascadeWinners::new();
    // SVG presentation attributes participate below every author stylesheet rule.
    for (property, value) in style_properties(node, extra) {
        result.insert(property, value);
    }
    for (rule, selector) in rules.candidates(node) {
        if selector.matches(node, has_word, checks) {
            let (ids, classes, tags) = selector.specificity;
            for (property, value) in &rule.declarations {
                let priority = (rule.important.contains(property), ids, classes, tags, rule.order);
                if winners.get(property).is_none_or(|(old_priority, _)| priority >= *old_priority) {
                    winners.insert(property.clone(), (priority, value.clone()));
                }
            }
        }
    }
    let mut important_winners = std::collections::HashSet::new();
    for (property, (priority, value)) in &winners {
        result.insert(property.clone(), value.clone());
        if priority.0 {
            important_winners.insert(property.clone());
        }
    }
    let mut inline_winners = std::collections::HashMap::<String, (bool, String)>::new();
    if let Some(inline) = node.attribute("style") {
        for declaration in inline.split(';') {
            let Some((property, value)) = declaration.split_once(':') else {
                continue;
            };
            let property = property.trim().to_ascii_lowercase();
            if !supported(extra, property.as_str()) {
                continue;
            }
            let (value, important) = strip_important(value.trim());
            if inline_winners.get(&property).is_none_or(|(old_important, _)| important || !old_important) {
                inline_winners.insert(property, (important, value.to_string()));
            }
        }
    }
    for (property, (important, value)) in inline_winners {
        if important || !important_winners.contains(&property) {
            result.insert(property, value);
        }
    }
    result
}

fn strip_important(value: &str) -> (&str, bool) {
    let trimmed = value.trim();
    let lower = trimmed.to_ascii_lowercase();
    if lower.ends_with("!important") { (&trimmed[..trimmed.len() - "!important".len()], true) } else { (trimmed, false) }
}

fn style_properties(node: roxmltree::Node<'_, '_>, extra: &[&str]) -> StyleMap {
    let mut properties = StyleMap::new();
    for key in SUPPORTED_STYLE_PROPERTIES.iter().chain(extra) {
        if let Some(value) = node.attribute(*key) {
            properties.insert((*key).to_string(), value.trim().to_string());
        }
    }
    if let Some(inline) = node.attribute("style") {
        for declaration in inline.split(';') {
            if let Some((property, value)) = declaration.split_once(':') {
                let property = property.trim().to_ascii_lowercase();
                if supported(extra, property.as_str()) {
                    let (value, _) = strip_important(value.trim());
                    properties.insert(property, value.trim().to_string());
                }
            }
        }
    }
    properties
}

fn viewport_transform(root: roxmltree::Node<'_, '_>, path_name: &str) -> Result<(f64, f64, kurbo::Affine, bool), Error> {
    if root.tag_name().name() == "symbol" {
        return Err(svg_error(path_name, "a standalone <symbol> cannot be an SVG root"));
    }
    let view_box = match root.attribute("viewBox") {
        Some(raw) => {
            let values =
                parse_number_list(raw).filter(|v| v.len() == 4).ok_or_else(|| svg_error(path_name, "viewBox must contain four finite numbers"))?;
            if values[2] <= 0.0 || values[3] <= 0.0 {
                return Err(svg_error(path_name, "viewBox width and height must be positive"));
            }
            Some((values[0], values[1], values[2], values[3]))
        }
        None => None,
    };
    // A size relative to what the drawing is shown in (`100%`, `2em`) is no physical size: the
    // attribute counts as absent, as viewers size such a drawing by its viewBox.
    let absolute = |raw: &&str| !["%", "em", "ex"].iter().any(|unit| raw.trim_end().ends_with(unit));
    let width_attr = root.attribute("width").filter(absolute);
    let height_attr = root.attribute("height").filter(absolute);
    let explicit_viewport = width_attr.is_some() || height_attr.is_some();
    let fallback = view_box.map(|(_, _, w, h)| (w, h)).unwrap_or((100.0, 150.0));
    let width = width_attr.map(svg_length_mm).transpose().map_err(|e| svg_error(path_name, &format!("root width: {e}")))?.unwrap_or(fallback.0);
    let height = height_attr.map(svg_length_mm).transpose().map_err(|e| svg_error(path_name, &format!("root height: {e}")))?.unwrap_or(fallback.1);
    if !width.is_finite() || !height.is_finite() || width <= 0.0 || height <= 0.0 || width > 1.0e9 || height > 1.0e9 {
        return Err(svg_error(path_name, "viewport dimensions must be positive, finite, and no larger than 1e9 mm"));
    }
    let Some((min_x, min_y, vb_w, vb_h)) = view_box else {
        // Without viewBox, physical SVG user units are CSS px (96/in). For a
        // bare SVG fragment there is no viewport and paths remain mm-based.
        let sx = if explicit_viewport { 25.4 / 96.0 } else { 1.0 };
        let sy = sx;
        return Ok((width, height, kurbo::Affine::scale_non_uniform(sx, sy), !explicit_viewport));
    };
    let preserve = root.attribute("preserveAspectRatio").unwrap_or("xMidYMid meet");
    let transform =
        preserve_viewbox_transform(min_x, min_y, vb_w, vb_h, width, height, preserve).map_err(|message| svg_error(path_name, &message))?;
    if !transform.as_coeffs().iter().all(|value| value.is_finite()) {
        return Err(svg_error(path_name, "viewBox transform is not finite"));
    }
    Ok((width, height, transform, false))
}

fn preserve_viewbox_transform(
    min_x: f64,
    min_y: f64,
    vb_w: f64,
    vb_h: f64,
    width: f64,
    height: f64,
    preserve: &str,
) -> Result<kurbo::Affine, String> {
    let tokens: Vec<&str> = preserve.split_ascii_whitespace().collect();
    let align = tokens.first().copied().unwrap_or("xMidYMid");
    let mode = tokens.get(1).copied().unwrap_or("meet");
    if tokens.len() > 2 {
        return Err("preserveAspectRatio has unexpected trailing tokens".to_string());
    }
    if align == "none" {
        if tokens.len() > 1 {
            return Err("preserveAspectRatio `none` does not accept a meet/slice mode".to_string());
        }
        return Ok(kurbo::Affine::new([width / vb_w, 0.0, 0.0, height / vb_h, -min_x * width / vb_w, -min_y * height / vb_h]));
    }
    if !matches!(mode, "meet" | "slice") {
        return Err("preserveAspectRatio supports only meet, slice, or none".to_string());
    }
    let (x_align, y_align) = match align {
        "xMinYMin" => (0.0, 0.0),
        "xMidYMin" => (0.5, 0.0),
        "xMaxYMin" => (1.0, 0.0),
        "xMinYMid" => (0.0, 0.5),
        "xMidYMid" => (0.5, 0.5),
        "xMaxYMid" => (1.0, 0.5),
        "xMinYMax" => (0.0, 1.0),
        "xMidYMax" => (0.5, 1.0),
        "xMaxYMax" => (1.0, 1.0),
        _ => return Err("unsupported preserveAspectRatio alignment".to_string()),
    };
    let sx = width / vb_w;
    let sy = height / vb_h;
    let scale = if mode == "meet" { sx.min(sy) } else { sx.max(sy) };
    let tx = (width - vb_w * scale) * x_align - min_x * scale;
    let ty = (height - vb_h * scale) * y_align - min_y * scale;
    let transform = kurbo::Affine::new([scale, 0.0, 0.0, scale, tx, ty]);
    if !transform.as_coeffs().iter().all(|value| value.is_finite()) {
        return Err("preserveAspectRatio produces a non-finite transform".to_string());
    }
    Ok(transform)
}

fn svg_length_mm(raw: &str) -> Result<f64, String> {
    let raw = raw.trim();
    let split = raw.find(|c: char| !(c.is_ascii_digit() || matches!(c, '+' | '-' | '.' | 'e' | 'E'))).unwrap_or(raw.len());
    let value = raw[..split].parse::<f64>().map_err(|_| format!("invalid length {raw:?}"))?;
    if !value.is_finite() || value <= 0.0 {
        return Err(format!("length {raw:?} must be positive and finite"));
    }
    let unit = raw[split..].trim();
    let scale = match unit {
        "" | "px" => 25.4 / 96.0,
        "mm" => 1.0,
        "cm" => 10.0,
        "in" => 25.4,
        "pt" => 25.4 / 72.0,
        "pc" => 25.4 / 6.0,
        _ => return Err(format!("unsupported length unit {unit:?}")),
    };
    Ok(value * scale)
}

fn parse_length_user_units(raw: &str, user_units_mm: bool) -> Option<f64> {
    let raw = raw.trim();
    let split = raw.find(|c: char| !(c.is_ascii_digit() || matches!(c, '+' | '-' | '.' | 'e' | 'E'))).unwrap_or(raw.len());
    let value = raw.get(..split)?.parse::<f64>().ok()?;
    if !value.is_finite() {
        return None;
    }
    let unit = raw.get(split..)?.trim();
    let scale = if user_units_mm {
        match unit {
            "" | "mm" => 1.0,
            "cm" => 10.0,
            "in" => 25.4,
            "pt" => 25.4 / 72.0,
            "pc" => 25.4 / 6.0,
            "px" => 25.4 / 96.0,
            _ => return None,
        }
    } else {
        match unit {
            "" | "px" => 1.0,
            "mm" => 96.0 / 25.4,
            "cm" => 960.0 / 25.4,
            "in" => 96.0,
            "pt" => 96.0 / 72.0,
            "pc" => 16.0,
            _ => return None,
        }
    };
    let result = value * scale;
    result.is_finite().then_some(result)
}

fn parse_number(raw: &str) -> Option<f64> {
    let value = raw.trim().parse::<f64>().ok()?;
    value.is_finite().then_some(value)
}

fn parse_number_list(raw: &str) -> Option<Vec<f64>> {
    let mut values = Vec::new();
    let mut token = String::new();
    let mut comma_pending = false;
    let mut saw_any = false;
    for ch in raw.chars() {
        if ch.is_ascii_whitespace() {
            if !token.is_empty() {
                values.push(parse_number(&token)?);
                token.clear();
                saw_any = true;
            }
        } else if ch == ',' {
            if !token.is_empty() {
                values.push(parse_number(&token)?);
                token.clear();
                saw_any = true;
                comma_pending = true;
            } else if !comma_pending && saw_any {
                // Whitespace before a comma is valid; consecutive commas or
                // a leading comma are not part of SVG's number-list grammar.
                comma_pending = true;
            } else {
                return None;
            }
        } else if (ch == '+' || ch == '-') && !token.is_empty() && !token.ends_with('e') && !token.ends_with('E') {
            values.push(parse_number(&token)?);
            token.clear();
            token.push(ch);
            saw_any = true;
            comma_pending = false;
        } else if ch.is_ascii_digit() || matches!(ch, '+' | '-' | '.' | 'e' | 'E') {
            token.push(ch);
            comma_pending = false;
        } else {
            return None;
        }
        if values.len() > 200_000 {
            return None;
        }
    }
    if comma_pending {
        return None;
    }
    if !token.is_empty() {
        values.push(parse_number(&token)?);
    }
    Some(values)
}

fn parse_transform(raw: &str) -> Result<kurbo::Affine, String> {
    let mut rest = raw.trim();
    let mut result = kurbo::Affine::IDENTITY;
    while !rest.is_empty() {
        rest = rest.trim_start_matches(|c: char| c.is_ascii_whitespace() || c == ',');
        if rest.is_empty() {
            break;
        }
        let open = rest.find('(').ok_or_else(|| "expected '(' after transform name".to_string())?;
        let name = rest[..open].trim();
        let close = rest[open + 1..].find(')').map(|i| i + open + 1).ok_or_else(|| "unterminated transform".to_string())?;
        let values = parse_number_list(&rest[open + 1..close]).ok_or_else(|| "transform has invalid numeric arguments".to_string())?;
        let local = match (name, values.as_slice()) {
            ("matrix", [a, b, c, d, e, f]) => kurbo::Affine::new([*a, *b, *c, *d, *e, *f]),
            ("translate", [x]) => kurbo::Affine::translate((*x, 0.0)),
            ("translate", [x, y]) => kurbo::Affine::translate((*x, *y)),
            ("scale", [s]) => kurbo::Affine::scale(*s),
            ("scale", [x, y]) => kurbo::Affine::scale_non_uniform(*x, *y),
            ("rotate", [deg]) => kurbo::Affine::rotate(deg.to_radians()),
            ("rotate", [deg, cx, cy]) => {
                let to = kurbo::Affine::translate((*cx, *cy));
                let rot = kurbo::Affine::rotate(deg.to_radians());
                let from = kurbo::Affine::translate((-*cx, -*cy));
                compose(compose(to, rot), from)
            }
            ("skewX", [deg]) => kurbo::Affine::new([1.0, 0.0, deg.to_radians().tan(), 1.0, 0.0, 0.0]),
            ("skewY", [deg]) => kurbo::Affine::new([1.0, deg.to_radians().tan(), 0.0, 1.0, 0.0, 0.0]),
            _ => return Err(format!("unsupported or malformed transform {name:?}")),
        };
        if !local.as_coeffs().iter().all(|v| v.is_finite()) {
            return Err("transform contains non-finite values".to_string());
        }
        result = compose(result, local);
        rest = &rest[close + 1..];
    }
    Ok(result)
}

/// Matrix composition `parent(local(point))` for kurbo's [a,b,c,d,e,f]
/// affine coefficient order.
fn compose(parent: kurbo::Affine, local: kurbo::Affine) -> kurbo::Affine {
    let [a, b, c, d, e, f] = parent.as_coeffs();
    let [g, h, i, j, k, l] = local.as_coeffs();
    kurbo::Affine::new([a * g + c * h, b * g + d * h, a * i + c * j, b * i + d * j, a * k + c * l + e, b * k + d * l + f])
}

fn transform_path(path: &BezPath, affine: kurbo::Affine) -> BezPath {
    let mut out = BezPath::new();
    for elem in path.elements() {
        match *elem {
            kurbo::PathEl::MoveTo(p) => out.move_to(affine * p),
            kurbo::PathEl::LineTo(p) => out.line_to(affine * p),
            kurbo::PathEl::QuadTo(c, p) => out.quad_to(affine * c, affine * p),
            kurbo::PathEl::CurveTo(c1, c2, p) => out.curve_to(affine * c1, affine * c2, affine * p),
            kurbo::PathEl::ClosePath => out.close_path(),
        }
    }
    out
}

fn validate_import_path(path: &BezPath, path_name: &str) -> Result<(), Error> {
    if path.elements().len() > 1_000_000 {
        return Err(svg_error(path_name, "a shape exceeds the 1,000,000-segment limit"));
    }
    let valid = |p: kurbo::Point| p.x.is_finite() && p.y.is_finite() && p.x.abs() <= 1.0e9 && p.y.abs() <= 1.0e9;
    for element in path.elements() {
        let safe = match *element {
            kurbo::PathEl::MoveTo(p) | kurbo::PathEl::LineTo(p) => valid(p),
            kurbo::PathEl::QuadTo(c, p) => valid(c) && valid(p),
            kurbo::PathEl::CurveTo(c1, c2, p) => valid(c1) && valid(c2) && valid(p),
            kurbo::PathEl::ClosePath => true,
        };
        if !safe {
            return Err(svg_error(path_name, "geometry coordinates must be finite and within ±1e9 mm"));
        }
    }
    Ok(())
}

fn svg_error(path_name: &str, message: &str) -> Error {
    Error(format!("{path_name}: {message}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A cutter's two kinds, set by `data-kind` or by class.
    #[derive(Debug, Clone, Copy, Default, PartialEq)]
    enum Tag {
        #[default]
        Cut,
        Engrave,
    }

    impl Kind for Tag {
        const GROUP_ATTRIBUTES: &'static [GroupAttribute] =
            &[GroupAttribute::unqualified("data-group"), GroupAttribute::namespaced("urn:editor-metadata", "group-id")];
        const PROPERTIES: &'static [&'static str] = &["data-kind"];

        fn of(style: &StyleMap, class: &str) -> Option<Tag> {
            match style.get("data-kind").map(String::as_str) {
                Some("cut") => Some(Tag::Cut),
                Some("engrave") => Some(Tag::Engrave),
                _ if class.contains("engrave") => Some(Tag::Engrave),
                _ => None,
            }
        }

        fn skips_unpainted(&self) -> bool {
            *self == Tag::Cut
        }
    }

    fn read(svg: &str) -> Imported<Tag> {
        import(svg, "test.svg").unwrap()
    }

    fn fails(svg: &str, with: &str) {
        match import::<Tag>(svg, "test.svg") {
            Err(Error(m)) => assert!(m.starts_with("test.svg: ") && m.contains(with), "{m}"),
            Ok(_) => panic!("{svg} was read"),
        }
    }

    fn bounds(imported: &Imported<Tag>, i: usize) -> kurbo::Rect {
        imported.shapes[i].path.bounding_box()
    }

    fn near(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    #[test]
    fn zero_sized_basic_shapes_are_not_imported() {
        // Original examples from SVG 1.1 basic-shape zero-size rules, sections 9.2-9.4.
        // These shapes are not drawable; a line/path with a zero-area bbox is different.
        let mut retained = Vec::new();
        for (label, shape) in [
            ("rect width=0", r#"<rect width="0" height="8"/>"#),
            ("rect height=0", r#"<rect width="8" height="0"/>"#),
            ("circle r=0", r#"<circle cx="2" cy="3" r="0"/>"#),
            ("ellipse rx=0", r#"<ellipse cx="2" cy="3" rx="0" ry="4"/>"#),
            ("ellipse ry=0", r#"<ellipse cx="2" cy="3" rx="4" ry="0"/>"#),
            ("default-zero dimensions", r#"<rect/><circle/><ellipse rx="4"/>"#),
        ] {
            let got = read(&format!(r#"<svg viewBox="0 0 20 20">{shape}</svg>"#));
            assert!(got.warnings.is_empty());
            if !got.shapes.is_empty() {
                retained.push(label);
            }
        }

        // Keep ordinary positive shapes and exact-zero (not epsilon) eligibility.
        let positive = read(
            r#"<svg viewBox="0 0 20 20"><rect x="1" y="2" width="4" height="6"/><circle cx="10" cy="10" r="2"/><ellipse cx="10" cy="10" rx="3" ry="2"/></svg>"#,
        );
        assert_eq!(positive.shapes.len(), 3);
        for (i, expected) in
            [kurbo::Rect::new(1.0, 2.0, 5.0, 8.0), kurbo::Rect::new(8.0, 8.0, 12.0, 12.0), kurbo::Rect::new(7.0, 8.0, 13.0, 12.0)].iter().enumerate()
        {
            let actual = bounds(&positive, i);
            assert!(near(actual.x0, expected.x0) && near(actual.y0, expected.y0));
            assert!(near(actual.x1, expected.x1) && near(actual.y1, expected.y1));
        }
        let near_positive = read(r#"<svg><rect width="0.000001" height="8"/><circle r="0.000001"/><ellipse rx="0.000001" ry="2"/></svg>"#);
        assert_eq!(near_positive.shapes.len(), 3);
        for shape in &near_positive.shapes {
            let bbox = shape.path.bounding_box();
            assert!(bbox.width() > 0.0 && bbox.height() > 0.0);
        }
        let square = read(r#"<svg><rect width="8" height="6" rx="0" ry="2"/></svg>"#);
        assert_eq!(square.shapes.len(), 1);
        assert_eq!(square.shapes[0].path.elements().len(), 5);
        assert!(!square.shapes[0].path.elements().iter().any(|e| matches!(e, PathEl::CurveTo(..))));

        // A vertical/horizontal/point line and a raw path keep their exact geometry.
        let lines = read(
            r#"<svg><line x1="2" y1="1" x2="2" y2="9" stroke="black"/><line x1="1" y1="2" x2="9" y2="2" stroke="black"/><line x1="3" y1="4" x2="3" y2="4" stroke="black"/><path d="M5 6L5 10"/></svg>"#,
        );
        assert_eq!(lines.shapes.len(), 4);
        for (shape, (from, to)) in lines.shapes.iter().zip([
            (Point::new(2.0, 1.0), Point::new(2.0, 9.0)),
            (Point::new(1.0, 2.0), Point::new(9.0, 2.0)),
            (Point::new(3.0, 4.0), Point::new(3.0, 4.0)),
            (Point::new(5.0, 6.0), Point::new(5.0, 10.0)),
        ]) {
            assert_eq!(shape.path.elements(), &[PathEl::MoveTo(from), PathEl::LineTo(to)]);
        }

        // Referenced geometry goes through the same eligibility rule as direct geometry.
        let uses = read(
            r##"<svg viewBox="0 0 20 20"><defs><rect id="zero" width="0" height="8"/><rect id="positive" width="3" height="4"/></defs><use href="#zero"/><use href="#positive" x="2" y="3"/></svg>"##,
        );
        if uses.shapes.iter().any(|shape| shape.label == r#"<rect id="zero">"#) {
            retained.push("use zero rect");
        }
        let positive_use = uses.shapes.iter().find(|shape| shape.label == r#"<rect id="positive">"#).unwrap();
        assert_eq!(positive_use.path.bounding_box(), kurbo::Rect::new(2.0, 3.0, 5.0, 7.0));

        // Invalid ordinary attributes still fail even if another dimension is zero.
        for (shape, message) in [
            (r#"<rect width="0" height="-1"/>"#, "width/height cannot be negative"),
            (r#"<rect width="0" height="8" rx="-1"/>"#, "corner radii cannot be negative"),
            (r#"<rect width="0" height="8" ry="bad"/>"#, "invalid ry"),
            (r#"<circle r="-1"/>"#, "radius cannot be negative"),
            (r#"<circle cx="bad" r="0"/>"#, "invalid cx"),
            (r#"<ellipse rx="0" ry="-1"/>"#, "radii cannot be negative"),
            (r#"<ellipse cy="bad" rx="0" ry="2"/>"#, "invalid cy"),
        ] {
            let error = import::<()>(&format!("<svg>{shape}</svg>"), "zero.svg").unwrap_err();
            assert!(error.0.contains(message), "{}", error.0);
        }

        let clipped = read(
            r##"<svg viewBox="0 0 20 20"><defs><clipPath id="zero"><rect width="0" height="8"/><rect width="8" height="0"/><circle r="0"/><ellipse rx="0" ry="4"/><ellipse rx="4" ry="0"/></clipPath></defs><rect width="8" height="8" clip-path="url(#zero)"/></svg>"##,
        );
        assert_eq!(clipped.shapes.len(), 1);
        assert_eq!(clipped.clips.len(), 1);
        assert!(clipped.warnings.is_empty());
        if !clipped.clips[0].pieces.is_empty() {
            // Record the baseline defect without sending degenerate pieces to boolean clipping.
            retained.push("clip pieces");
        } else {
            assert!(clipped.clipped_path(&clipped.shapes[0]).unwrap().elements().is_empty());
        }
        assert_zero_sized_geometry_validation();
        assert!(retained.is_empty(), "zero-sized basic shapes retained: {retained:?}");
    }

    fn assert_zero_sized_geometry_validation() {
        // Omission must not bypass validation performed on the old transformed geometry.
        fn rejects_as(svg: &str, message: &str) -> bool {
            import::<()>(svg, "zero.svg").is_err_and(|error| error.0.starts_with("zero.svg: ") && error.0.contains(message))
        }
        let mut validation_bypassed = Vec::new();
        let coordinates = "geometry coordinates must be finite and within ±1e9 mm";
        for (label, svg, message) in [
            (
                "clip transform",
                r##"<svg><defs><clipPath id="c"><rect width="0" height="8" transform="scale(nope)"/></clipPath></defs><rect width="8" height="8" clip-path="url(#c)"/></svg>"##,
                "<rect> transform: transform has invalid numeric arguments",
            ),
            ("transformed coordinates", r#"<svg><circle cx="1e10" r="0"/></svg>"#, coordinates),
            ("rect coordinates", r#"<svg><rect x="1e10" width="0" height="8"/></svg>"#, coordinates),
            ("ellipse coordinates", r#"<svg><ellipse cy="-1e10" rx="4" ry="0"/></svg>"#, coordinates),
            ("inherited coordinates", r#"<svg><g transform="translate(10000000000 0)"><rect width="0" height="8"/></g></svg>"#, coordinates),
            (
                "use coordinates",
                r##"<svg><defs><rect id="zero" width="0" height="8"/></defs><use href="#zero" transform="translate(10000000000 0)"/></svg>"##,
                coordinates,
            ),
            (
                "clip coordinates",
                r##"<svg><defs><clipPath id="c"><circle cy="1e10" r="0"/></clipPath></defs><rect width="8" height="8" clip-path="url(#c)"/></svg>"##,
                coordinates,
            ),
            (
                "clip validation precedence",
                r##"<svg><defs><clipPath id="c"><rect width="0" height="-1" transform="scale(nope)"/></clipPath></defs><rect width="8" height="8" clip-path="url(#c)"/></svg>"##,
                "width/height cannot be negative",
            ),
        ] {
            if !rejects_as(svg, message) {
                validation_bypassed.push(label);
            }
        }

        // Raw coordinates outside the bound may become valid in document millimetres.
        // Keep a positive rectangle in each control so the actual transform is observable.
        for (transform, width, height, expected) in [
            ("translate(-10000000000 0)", 4, 6, kurbo::Rect::new(0.0, 0.0, 4.0, 6.0)),
            ("scale(0.0000000001)", 100_000_000, 600_000_000, kurbo::Rect::new(1.0, 0.0, 1.01, 0.06)),
        ] {
            let got = read(&format!(
                r#"<svg><g transform="{transform}"><rect id="positive" x="10000000000" width="{width}" height="{height}"/><rect x="10000000000" width="0" height="8"/><circle cx="10000000000" r="0"/><ellipse cx="10000000000" rx="0" ry="2"/></g></svg>"#
            ));
            assert!(got.warnings.is_empty());
            let positive = got.shapes.iter().find(|shape| shape.label == r#"<rect id="positive">"#).unwrap();
            let actual = positive.path.bounding_box();
            assert!(near(actual.x0, expected.x0) && near(actual.y0, expected.y0));
            assert!(near(actual.x1, expected.x1) && near(actual.y1, expected.y1));
        }
        assert!(validation_bypassed.is_empty(), "zero-sized shape validation bypassed: {validation_bypassed:?}");
    }

    #[test]
    fn reads_all_common_basic_shapes() {
        let got = read(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100">
          <rect x="1" y="2" width="10" height="8"/>
          <circle cx="20" cy="20" r="5"/>
          <ellipse cx="40" cy="20" rx="8" ry="4"/>
          <line x1="1" y1="30" x2="20" y2="30"/>
          <polyline points="1,40 10,45 20,40"/>
          <polygon points="30,40 40,40 35,50"/>
          <path d="M50 50 C55 45 60 55 65 50 Z"/>
        </svg>"#,
        );
        assert_eq!(got.shapes.len(), 7);
        assert!(got.shapes[0].path.elements().len() >= 5);
        assert!(got.shapes[1].path.elements().len() >= 6);
        assert_eq!((got.width_mm, got.height_mm), (100.0, 100.0));
    }

    #[test]
    fn nested_group_transforms_apply_and_the_kind_inherits() {
        let got = read(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100">
          <g transform="translate(10,20)" data-kind="engrave">
            <g transform="scale(2)"><rect x="1" y="2" width="3" height="4"/></g>
          </g>
          <rect class="engrave-me" width="1" height="1"/>
          <rect width="1" height="1"/>
        </svg>"#,
        );
        assert_eq!(got.shapes.iter().map(|s| s.kind).collect::<Vec<_>>(), [Tag::Engrave, Tag::Engrave, Tag::Cut]);
        let b = bounds(&got, 0);
        assert!(near(b.x0, 12.0) && near(b.y0, 24.0) && near(b.width(), 6.0), "{b:?}");
    }

    #[test]
    fn group_ancestry_uses_the_geometry_walk_and_keeps_source_metadata() {
        let got = read(
            r#"<svg xmlns:inkscape="http://www.inkscape.org/namespaces/inkscape">
            <style>.hidden { display: none; }</style>
            <g id="unused"><g/></g>
            <g id="decor" inkscape:label="Decorative motif" data-group="15" xmlns:meta="urn:editor-metadata" meta:group-id="42">
                <g class="hidden"><rect width="2" height="2"/></g>
                <g id="details"><rect width="3" height="4"/></g>
                <path d="M10 3L12 3"/>
            </g>
            <rect x="20" width="5" height="5"/>
        </svg>"#,
        );
        assert_eq!(got.shapes.len(), 3);
        assert_eq!(got.groups.len(), 2);
        assert_eq!(got.groups[0].source_id.as_deref(), Some("decor"));
        assert_eq!(got.groups[0].label.as_deref(), Some("Decorative motif"));
        assert_eq!(
            got.groups[0].attributes,
            vec![
                GroupMetadata { attribute: GroupAttribute::unqualified("data-group"), value: "15".into() },
                GroupMetadata { attribute: GroupAttribute::namespaced("urn:editor-metadata", "group-id"), value: "42".into() },
            ]
        );
        assert!(got.groups[0].parent.is_none());
        assert_eq!(got.groups[1].source_id.as_deref(), Some("details"));
        assert_eq!(got.groups[1].parent, Some(0));
        assert!(got.groups[1].attributes.is_empty());
        assert_eq!(got.shapes.iter().map(|s| s.group).collect::<Vec<_>>(), [Some(1), Some(0), None]);
    }

    #[test]
    fn group_metadata_limit_counts_only_groups_that_keep_shapes() {
        let value = "v".repeat(MAX_GROUP_LABEL);
        let group_count = MAX_GROUP_METADATA_BYTES / (3 * MAX_GROUP_LABEL) + 1;
        let rect = r#"<rect width="2" height="3"/>"#;
        let groups = |prefix: &str, count: usize, content: &str| {
            (0..count).map(|i| format!(r#"<g id="{prefix}{i}{value}" data-group="{value}">{content}</g>"#)).collect::<String>()
        };
        let got = read(&format!(r#"<svg>{}<g id="kept">{rect}</g></svg>"#, groups("a", group_count, "")));
        assert_eq!(got.shapes.len(), 1);
        assert_eq!(got.groups.len(), 1);
        assert_eq!(got.groups[0].source_id.as_deref(), Some("kept"));
        assert_eq!(got.shapes[0].group, Some(0));
        let got = read(&format!("<svg>{}{}</svg>", groups("a", group_count - 1, rect), groups("b", group_count, "")));
        assert_eq!(got.shapes.len(), group_count - 1);
        assert_eq!(got.groups.len(), group_count - 1);
        fails(&format!("<svg>{}</svg>", groups("a", group_count, rect)), "SVG group metadata exceeds the import limit");
    }

    #[test]
    fn repeated_use_groups_have_distinct_membership_at_each_site() {
        let got = read(
            r##"<svg><defs>
            <g id="motif"><g id="detail"><rect width="5" height="6"/></g></g>
            </defs><g id="page">
                <use href="#motif"/>
                <use href="#motif" x="20"/>
            </g>
        </svg>"##,
        );
        assert_eq!(got.shapes.len(), 2);
        assert_eq!(got.groups.len(), 5);
        assert_eq!(got.groups.iter().map(|g| g.parent).collect::<Vec<_>>(), [None, Some(0), Some(1), Some(0), Some(3)]);
        assert_eq!(got.shapes.iter().map(|s| s.group).collect::<Vec<_>>(), [Some(2), Some(4)]);
        assert_eq!(got.groups[1].source_id, got.groups[3].source_id);
        assert!(bounds(&got, 1).x0 > bounds(&got, 0).x0);
    }

    #[test]
    fn local_use_instances_take_x_y_transform_and_symbol_viewboxes() {
        let got = read(
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100">
          <defs>
            <g id="shape" data-kind="engrave" transform="scale(2)">
              <rect x="1" y="2" width="3" height="4"/>
            </g>
            <symbol id="badge" viewBox="10 20 20 10" preserveAspectRatio="xMidYMid meet" data-kind="engrave">
              <rect x="10" y="20" width="20" height="10"/>
            </symbol>
          </defs>
          <use href="#shape" x="10" y="20" transform="translate(5,0)"/>
          <use xlink:href="#shape" x="30" y="5" xmlns:xlink="http://www.w3.org/1999/xlink"/>
          <use href="#badge" x="50" y="10" width="40" height="40"/>
        </svg>"##,
        );
        assert_eq!(got.shapes.len(), 3);
        assert!(got.shapes.iter().all(|s| s.kind == Tag::Engrave));
        let first = bounds(&got, 0);
        assert!(near(first.x0, 17.0) && near(first.y0, 24.0) && near(first.width(), 6.0), "{first:?}");
        let second = bounds(&got, 1);
        assert!(near(second.x0, 32.0) && near(second.y0, 9.0), "{second:?}");
        let badge = bounds(&got, 2);
        assert!(near(badge.x0, 50.0) && near(badge.y0, 20.0) && near(badge.width(), 40.0) && near(badge.height(), 20.0), "{badge:?}");
    }

    #[test]
    fn use_cycles_missing_and_external_references_are_errors() {
        for svg in [
            r##"<svg><defs><g id="a"><use href="#b"/></g><g id="b"><use href="#a"/></g></defs><use href="#a"/></svg>"##,
            r##"<svg><use href="#missing"/></svg>"##,
            r#"<svg><use href="other.svg#shape"/></svg>"#,
            r##"<svg><defs><text id="label">no</text></defs><use href="#label"/></svg>"##,
            r##"<svg><rect id="same"/><circle id="same"/></svg>"##,
            r##"<svg><defs><symbol id="cycle"><use href="#cycle"/></symbol></defs><use href="#cycle"/></svg>"##,
            r##"<svg><defs><symbol id="bad" viewBox="0 0 0 4"><rect width="2" height="2"/></symbol></defs><use href="#bad"/></svg>"##,
            r##"<svg><defs><symbol id="zero" viewBox="0 0 4 4"><rect width="2" height="2"/></symbol></defs><use href="#zero" width="-1"/></svg>"##,
        ] {
            fails(svg, "");
        }
    }

    #[test]
    fn a_viewbox_maps_onto_physical_units() {
        for preserve in ["xMidYMid meet extra", "notxMidYMid"] {
            fails(&format!(r#"<svg width="200mm" height="100mm" viewBox="0 0 100 100" preserveAspectRatio="{preserve}"/>"#), "");
        }
        let got = read(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="200mm" height="100mm"
          viewBox="0 0 100 100" preserveAspectRatio="none">
          <rect x="10" y="20" width="5" height="4"/>
        </svg>"#,
        );
        assert_eq!((got.width_mm, got.height_mm), (200.0, 100.0));
        let b = bounds(&got, 0);
        assert!(near(b.x0, 20.0) && near(b.y0, 20.0) && near(b.width(), 10.0) && near(b.height(), 4.0), "{b:?}");

        let px = read(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="96px" height="48px">
          <g transform="translate(10 0) scale(2)"><line x1="0" y1="0" x2="4" y2="0"/></g>
        </svg>"#,
        );
        assert!(near(px.width_mm, 25.4) && near(px.height_mm, 12.7));
        let b = bounds(&px, 0);
        assert!(near(b.x0, 10.0 * 25.4 / 96.0) && near(b.width(), 8.0 * 25.4 / 96.0), "{b:?}");
    }

    #[test]
    fn hidden_and_undisplayed_elements_are_left_out() {
        let got = read(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100">
          <g style="display:none"><rect width="10" height="10"/></g>
          <g style="visibility:hidden" data-kind="engrave">
            <line style="visibility:visible" x1="1" y1="2" x2="3" y2="4"/>
            <line x1="5" y1="6" x2="7" y2="8"/>
          </g>
        </svg>"#,
        );
        assert_eq!(got.shapes.len(), 1);
        assert_eq!(got.shapes[0].kind, Tag::Engrave);
    }

    #[test]
    fn the_css_cascade_follows_specificity_importance_and_the_kinds_own_property() {
        let got = read(
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100">
          <style>
            /* supported selector subset */
            path { data-kind: cut; }
            .mark { data-kind: engrave; visibility: hidden; }
            g#source > path.mark { visibility: visible; }
            path.mark[id="first"] { display: none; }
            path.mark[data-kind="engrave"] { stroke: red; }
            .mark { data-kind: cut !important; }
          </style>
          <g id="source">
            <path id="first" class="mark" d="M1 1L2 1"/>
            <path id="second" class="mark" style="data-kind:engrave" d="M3 3L4 3"/>
          </g>
        </svg>"##,
        );
        assert_eq!(got.shapes.len(), 1);
        assert_eq!(got.shapes[0].kind, Tag::Cut);
        assert_eq!(bounds(&got, 0).x0, 3.0);
        // A property the kind doesn't list is not followed: `()` ignores `data-kind` entirely.
        assert_eq!(import::<()>(r#"<svg><path style="data-kind:engrave" d="M0 0L1 1"/></svg>"#, "p.svg").unwrap().shapes.len(), 1);
    }

    #[test]
    fn the_head_of_an_at_rule_is_read_no_further_than_its_end() {
        for (css, head) in [("@a;@b;@c {}", Some((2, b';'))), ("@a {} @b; @c {}", Some((3, b'{'))), ("@a", None)] {
            let mut read = 0;
            assert_eq!(at_rule_head(css.bytes().inspect(|_| read += 1)), head, "{css}");
            assert_eq!(read, head.map_or(css.len(), |(end, _)| end + 1), "{css}");
        }
        let got = read(
            r#"<svg xmlns="http://www.w3.org/2000/svg">
              <style>@import "a.css"; @media print { rect { stroke: blue; } } rect { stroke: red; }</style>
              <rect width="1" height="1"/></svg>"#,
        );
        assert_eq!(got.shapes[0].stroke.as_deref(), Some("red"));
        assert_eq!(got.warnings.len(), 2, "{:?}", got.warnings);
        fails("<svg xmlns='http://www.w3.org/2000/svg'><style>@import 'a.css'</style></svg>", "malformed CSS at-rule");
    }

    #[test]
    fn nonfinite_geometry_and_malformed_number_lists_are_errors() {
        fails(r#"<svg viewBox="0 0 NaN 100"/>"#, "");
        fails(r#"<svg><polygon points="0,0,,1,1"/></svg>"#, "");
        fails(r#"<svg><rect x="1e400" width="10" height="10"/></svg>"#, "");
    }

    #[test]
    fn resource_limits_are_errors_not_panics() {
        fails(&format!("<svg>{}</svg>", " ".repeat(MAX_SVG_BYTES)), "16 MiB");
        let deep = format!("{}<path d=\"M0 0L1 0\"/>{}", "<g>".repeat(MAX_SVG_DEPTH + 2), "</g>".repeat(MAX_SVG_DEPTH + 2));
        fails(&deep, "nesting exceeds");
        fails(&format!("<svg>{}</svg>", "<g/>".repeat(MAX_SVG_NODES + 1)), "100,000-node");
    }

    #[test]
    fn deterministically_mutated_svg_never_panics_and_stays_in_range() {
        let seed = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 20 20"><rect x="2" y="3" width="7" height="8"/></svg>"#;
        let bytes = seed.as_bytes();
        let mut state = 0x51_6f_9a_u64;
        for _ in 0..512 {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            let index = (state as usize) % bytes.len();
            let mut mutated = bytes.to_vec();
            mutated[index] = (state >> 32) as u8;
            if let Ok(text) = std::str::from_utf8(&mutated)
                && let Ok(got) = import::<Tag>(text, "mutated.svg")
            {
                assert!(got.width_mm.is_finite() && got.height_mm.is_finite());
                for shape in &got.shapes {
                    let b = shape.path.bounding_box();
                    assert!(b.x0.abs() <= 1.0e9 && b.x1.abs() <= 1.0e9 && b.y0.abs() <= 1.0e9 && b.y1.abs() <= 1.0e9, "{text}");
                }
            }
        }
    }
    #[test]
    fn the_stroke_paint_comes_as_written_with_fallbacks_resolved() {
        let got = read(
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100">
          <style>.blue { stroke: rgb(0 0 100%); }</style>
          <rect width="1" height="1" stroke="red"/>
          <rect width="1" height="1" class="blue"/>
          <g color="rgba(0, 128, 0, 0.5)"><rect width="1" height="1" stroke="currentColor"/></g>
          <rect width="1" height="1" stroke="currentColor"/>
          <rect width="1" height="1" stroke="url(#gradient) cornflowerblue"/>
          <rect width="1" height="1" stroke="url(#gradient)"/>
          <rect width="1" height="1" fill="black"/>
          <rect width="1" height="1" stroke="none" fill="black"/>
          <rect width="1" height="1" stroke="transparent"/>
        </svg>"##,
        );
        let strokes: Vec<Option<&str>> = got.shapes.iter().map(|s| s.stroke.as_deref()).collect();
        assert_eq!(
            strokes,
            [Some("red"), Some("rgb(0 0 100%)"), Some("rgba(0, 128, 0, 0.5)"), Some("black"), Some("cornflowerblue"), None, None, None, None]
        );
        assert!(got.warnings.is_empty(), "{:?}", got.warnings);
    }

    #[test]
    fn clip_paths_come_as_regions_in_document_space() {
        let got = read(
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100">
          <defs>
            <clipPath id="half"><rect x="0" y="0" width="10" height="20"/></clipPath>
            <clipPath id="moved" transform="translate(50 0)"><rect width="5" height="5"/><circle r="1" clip-rule="evenodd"/></clipPath>
            <clipPath id="nothing"/>
          </defs>
          <g clip-path="url(#half)">
            <rect id="a" width="20" height="20"/>
            <rect width="20" height="20" clip-path="url('#moved')"/>
          </g>
          <g transform="translate(0 60)"><rect width="20" height="20" style="clip-path: url(#half)"/></g>
          <rect width="20" height="20" clip-path="url(#nothing)"/>
          <rect width="20" height="20"/>
        </svg>"##,
        );
        assert!(got.warnings.is_empty(), "{:?}", got.warnings);
        // The shape itself is not cut down, and says who it is.
        assert_eq!(bounds(&got, 0), kurbo::Rect::new(0.0, 0.0, 20.0, 20.0));
        assert_eq!(got.shapes[0].label, r#"<rect id="a">"#);
        let region = |shape: usize, clip: usize| {
            let pieces = &got.clips[got.shapes[shape].clips[clip]].pieces;
            pieces.iter().map(|(path, rule)| (path.bounding_box(), *rule)).collect::<Vec<_>>()
        };
        assert_eq!(region(0, 0), [(kurbo::Rect::new(0.0, 0.0, 10.0, 20.0), FillRule::NonZero)]);
        // Nested clips are listed outermost first; a clip path's own transform applies.
        assert_eq!(got.shapes[1].clips.len(), 2);
        assert_eq!(region(1, 0), region(0, 0));
        let moved = region(1, 1);
        assert_eq!(moved[0], (kurbo::Rect::new(50.0, 0.0, 55.0, 5.0), FillRule::NonZero));
        assert_eq!(moved[1].1, FillRule::EvenOdd);
        // The region lives in the referencing element's user space.
        assert_eq!(region(2, 0), [(kurbo::Rect::new(0.0, 60.0, 10.0, 80.0), FillRule::NonZero)]);
        // An empty clip path is a region with no pieces: it clips everything away.
        assert!(region(3, 0).is_empty());
        assert!(got.shapes[4].clips.is_empty());
    }

    #[test]
    fn clipped_paths_apply_piece_unions_fill_rules_and_nested_regions() {
        let got = read(
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100">
          <defs>
            <clipPath id="pieces"><rect width="5" height="10"/><rect x="10" width="5" height="10"/></clipPath>
            <clipPath id="ring"><path d="M0 0H20V20H0Z M5 5H15V15H5Z" clip-rule="evenodd"/></clipPath>
            <clipPath id="left"><rect width="15" height="10"/></clipPath>
            <clipPath id="right"><rect x="10" width="10" height="10"/></clipPath>
            <clipPath id="empty"/>
          </defs>
          <rect id="piece-union" width="20" height="10" clip-path="url(#pieces)"/>
          <rect id="evenodd-ring" width="20" height="20" clip-path="url(#ring)"/>
          <g clip-path="url(#left)"><line id="nested-open" x1="0" y1="5" x2="20" y2="5" stroke="black" clip-path="url(#right)"/></g>
          <line id="open" x1="0" y1="5" x2="20" y2="5" stroke="black" clip-path="url(#left)"/>
          <line id="boundary" x1="15" y1="2" x2="15" y2="8" stroke="black" clip-path="url(#pieces)"/>
          <path id="unpainted" d="M0 5H20" data-kind="engrave" fill="none" stroke="none" clip-path="url(#left)"/>
          <rect id="empty-result" width="20" height="10" clip-path="url(#empty)"/>
        </svg>"##,
        );

        let clipped = |label: &str| {
            let shape = got.shapes.iter().find(|shape| shape.label == label).unwrap();
            got.clipped_path(shape).unwrap()
        };
        let union = clipped(r#"<rect id="piece-union">"#);
        assert_eq!(union.bounding_box(), kurbo::Rect::new(0.0, 0.0, 15.0, 10.0));
        assert_eq!(union.elements().iter().filter(|el| matches!(el, PathEl::ClosePath)).count(), 2);

        let ring = clipped(r#"<rect id="evenodd-ring">"#);
        assert_eq!(ring.bounding_box(), kurbo::Rect::new(0.0, 0.0, 20.0, 20.0));
        assert_eq!(ring.elements().iter().filter(|el| matches!(el, PathEl::ClosePath)).count(), 2);

        let nested = clipped(r#"<line id="nested-open">"#);
        assert!(near(nested.bounding_box().x0, 10.0) && near(nested.bounding_box().x1, 15.0));
        let open = clipped(r#"<line id="open">"#);
        assert!(near(open.bounding_box().x0, 0.0) && near(open.bounding_box().x1, 15.0));
        let boundary = clipped(r#"<line id="boundary">"#);
        assert!(near(boundary.bounding_box().x0, 15.0) && near(boundary.bounding_box().x1, 15.0));
        let unpainted = clipped(r#"<path id="unpainted">"#);
        assert!(near(unpainted.bounding_box().x0, 0.0) && near(unpainted.bounding_box().x1, 15.0));
        assert!(clipped(r#"<rect id="empty-result">"#).elements().is_empty());

        let mut invalid = got.clone();
        invalid.shapes[0].clips.push(usize::MAX);
        assert!(invalid.clipped_path(&invalid.shapes[0]).is_err());
    }

    #[test]
    fn clipped_path_flattening_enforces_segment_and_point_bounds() {
        let mut path = kurbo::BezPath::new();
        path.move_to(kurbo::Point::ZERO);
        path.line_to(kurbo::Point::new(1.0, 0.0));
        path.line_to(kurbo::Point::new(2.0, 0.0));
        assert!(flatten_contours_with_limits(&path, 2, 100).is_err());
        assert!(flatten_contours_with_limits(&path, 100, 2).is_err());
    }

    #[test]
    fn clip_paths_that_cannot_be_applied_warn_and_leave_the_shape_unclipped() {
        for (svg, needle) in [
            (
                r##"<svg><clipPath id="c" clipPathUnits="objectBoundingBox"><rect width="1" height="1"/></clipPath><rect width="9" height="9" clip-path="url(#c)"/></svg>"##,
                "objectBoundingBox",
            ),
            (r##"<svg><rect width="9" height="9" clip-path="url(#missing)"/></svg>"##, "not a local <clipPath>"),
            (r##"<svg><rect width="9" height="9" clip-path="inset(1px)"/></svg>"##, "not a local <clipPath>"),
            (r##"<svg><rect id="r" width="1" height="1"/><rect width="9" height="9" clip-path="url(#r)"/></svg>"##, "not a <clipPath>"),
        ] {
            let got = read(svg);
            assert!(got.warnings.iter().any(|w| w.contains(needle)), "{svg}: {:?}", got.warnings);
            assert!(got.shapes.iter().all(|s| s.clips.is_empty()), "{svg}");
        }
        let deep = format!(
            "<svg><clipPath id=\"c\"><rect width=\"1\" height=\"1\"/></clipPath>{}<rect/>{}</svg>",
            "<g clip-path=\"url(#c)\">".repeat(17),
            "</g>".repeat(17)
        );
        fails(&deep, "clip-path nesting exceeds 16 levels");
    }

    #[test]
    fn text_masks_filters_and_ignored_css_warn_by_name() {
        let got = read(
            r##"<svg xmlns="http://www.w3.org/2000/svg">
          <style>@import url(other.css); rect:hover, rect.ok { stroke: red; }</style>
          <text id="title" x="0" y="10" font-size="12">Hello <tspan>  wide   world</tspan></text>
          <text display="none">hidden</text>
          <rect id="masked" class="ok" width="1" height="1" mask="url(#m)"/>
          <g filter="url(#shadow)"><rect width="1" height="1"/></g>
          <rect width="1" height="1" style="filter:none; mask:none"/>
        </svg>"##,
        );
        assert_eq!(got.shapes.len(), 3);
        // The rule's supported selector still applies.
        assert_eq!(got.shapes[0].stroke.as_deref(), Some("red"));
        let warnings = got.warnings.join("\n");
        for needle in [
            "@import",
            "rect:hover",
            r#"<text id="title"> "Hello wide world""#,
            "convert text to paths",
            r#"<rect id="masked">: mask ignored"#,
            "<g>: filter ignored",
        ] {
            assert!(warnings.contains(needle), "{needle}: {warnings}");
        }
        assert_eq!(got.warnings.len(), 5, "{warnings}");
    }

    #[test]
    fn review_fixes_markers_nested_viewports_square_corners_and_document_wide_limits() {
        let message = |svg: &str| import::<Tag>(svg, "test.svg").unwrap_err().0;
        // A marker declared outside <defs> is a template, not art.
        let got = read(r#"<svg><marker id="m"><path d="M0 0L1 1"/></marker><path d="M0 0L5 5"/></svg>"#);
        assert_eq!(got.shapes.len(), 1);
        // A nested viewport would move and scale its content: refused, not misplaced.
        assert!(message(r#"<svg><svg x="10" viewBox="0 0 1 1"><path d="M0 0L1 1"/></svg></svg>"#).contains("nested <svg>"));
        assert_eq!(read(r#"<svg><svg><path d="M0 0L1 1"/></svg></svg>"#).shapes.len(), 1);
        // rx="0" is square corners, whatever ry says: four lines, no curves.
        let square = read(r#"<svg><rect width="20" height="10" rx="0" ry="5"/></svg>"#);
        assert!(!square.shapes[0].path.elements().iter().any(|e| matches!(e, kurbo::PathEl::CurveTo(..))));
        // One 1,000-segment path instanced 5,000 times is 5,000,000 segments.
        let d: String = (0..1000).map(|i| format!("L{i} 1")).collect();
        let uses = r##"<use href="#p"/>"##.repeat(5000);
        assert!(message(&format!(r#"<svg><defs><path id="p" d="M0 0{d}"/></defs>{uses}</svg>"#)).contains("segment import limit"));
        // 5,000 rules against 5,000 elements is 25,000,000 selector tests, past the 5,000,000 allowed.
        let rules: String = (0..5000).map(|i| format!(".c{i}{{fill:red}}")).collect();
        let paths = r#"<path d="M0 0L1 1"/>"#.repeat(5000);
        assert!(message(&format!("<svg><style>{rules}</style>{paths}</svg>")).contains("stylesheet is too large"));
    }

    /// Path data and root sizes that the readers some apps keep got wrong (storytold/cadcraft
    /// #1007, #2390, #2066, #2821): the same files, read here.
    #[test]
    fn smooth_segments_after_a_close_relative_root_sizes_and_overflowing_steps() {
        let last = |d: &str| read(&format!("<svg><path d='{d}'/></svg>")).shapes[0].path.elements().last().copied();
        // T takes an (x, y) pair, absolute and relative, and reflects the control point before it.
        for d in ["M0 5 Q5 0 10 5 T20 5", "M0 5 q5 -5 10 0 t10 0"] {
            assert_eq!(last(d), Some(kurbo::PathEl::QuadTo((15.0, 10.0).into(), (20.0, 5.0).into())), "{d}");
        }
        // After Z the current point is the subpath's start, and S has no control point to reflect;
        // nor has S after a quadratic, or T after a cubic.
        let after_close = read("<svg><path d='M0 5 C0 0 10 0 10 5 Z S20 0 20 5 20 10 30 10'/></svg>");
        let want = "M0 5 C0 0 10 0 10 5 Z M0 5 C0 5 20 0 20 5 C20 10 20 10 30 10";
        assert_eq!(after_close.shapes[0].path, BezPath::from_svg(want).unwrap());
        assert_eq!(last("M0 5 Q5 0 10 5 S20 0 20 5"), Some(kurbo::PathEl::CurveTo((10.0, 5.0).into(), (20.0, 0.0).into(), (20.0, 5.0).into())));
        assert_eq!(last("M0 5 c0 -5 10 -5 10 0 t10 0"), Some(kurbo::PathEl::QuadTo((10.0, 5.0).into(), (20.0, 5.0).into())));
        assert_eq!(last("M0 5 C0 0 10 0 10 5 Z t10 0 10 0"), Some(kurbo::PathEl::QuadTo((20.0, 5.0).into(), (20.0, 5.0).into())));
        // Exponents are not commands, and smooth segments with a control point are left alone.
        assert_eq!(smooth_starts("M1e2 0 C0 0 1E1 0 10 5 S20 0 20 5 Q1 1 2 2 T3 3"), "M1e2 0 C0 0 1E1 0 10 5 S20 0 20 5 Q1 1 2 2 T3 3");
        // A percentage root width is no physical size: the viewBox is read as if it were absent.
        let body = r#"<line x1="0" y1="0" x2="1000" y2="0" stroke="black"/></svg>"#;
        let with = read(&format!(r#"<svg width="100%" viewBox="0 0 1000 500">{body}"#));
        let without = read(&format!(r#"<svg viewBox="0 0 1000 500">{body}"#));
        assert_eq!((with.width_mm, with.height_mm, &with.shapes), (without.width_mm, without.height_mm, &without.shapes));
        let relative = read(&format!(r#"<svg width="100%" height="2em" viewBox="0 0 1000 500">{body}"#));
        assert_eq!((relative.width_mm, relative.height_mm, &relative.shapes), (without.width_mm, without.height_mm, &without.shapes));
        // Elsewhere a percentage is still an error, not a guess.
        fails(r##"<svg viewBox="0 0 10 10"><use href="#a" x="50%"/><path id="a" d="M0 0L1 1"/></svg>"##, "");
        // Finite numbers whose steps or transforms overflow are an error, never a shape at infinity.
        fails(r#"<svg><path d="M1e308 0 l1e308 0"/></svg>"#, "");
        fails(r#"<svg><g transform="scale(1e308)"><path d="M1e10 0 L2e10 0"/></g></svg>"#, "");
        fails(r#"<svg><circle r="1e308" transform="matrix(2 0 0 2 0 0)"/></svg>"#, "");
    }

    /// One selector, 4,000 flat siblings: each `a ~ path` walks every sibling before it, some 8,000,000
    /// compound tests, though the rules times the elements is only 4,000. The walk is charged.
    #[test]
    fn sibling_and_descendant_walks_are_charged_to_the_selector_budget() {
        let paths = r#"<path d="M0 0L1 1"/>"#.repeat(4000);
        fails(&format!("<svg><style>a ~ path{{fill:red}}</style>{paths}</svg>"), "stylesheet is too large");
        // A descendant walk climbs its 100 ancestors: 400,000 tests, inside the budget.
        let deep = format!("<svg><style>a path{{fill:red}}</style>{}{paths}{}</svg>", "<g>".repeat(100), "</g>".repeat(100));
        assert_eq!(read(&deep).shapes.len(), 4000);
        // A short run of siblings still matches.
        let got = read(r#"<svg><style>a ~ path{data-kind:engrave}</style><a/><path d="M0 0L1 1"/></svg>"#);
        assert_eq!(got.shapes[0].kind, Tag::Engrave);
    }

    /// Whether the compounds of `selector` up to `at` match `node` from any of the elements that each step can take.
    fn matches_from_any(selector: &SimpleSelector, at: usize, node: roxmltree::Node<'_, '_>) -> bool {
        let step = |before: usize| {
            let is_match = |n: roxmltree::Node<'_, '_>| n.is_element() && matches_from_any(selector, before, n);
            match selector.combinators[before] {
                ' ' => node.ancestors().skip(1).any(is_match),
                '~' => node.prev_siblings().skip(1).any(is_match),
                '>' => node.parent_element().is_some_and(is_match),
                _ => node.prev_sibling_element().is_some_and(is_match),
            }
        };
        selector.compounds[at].matches(node, has_word) && at.checked_sub(1).is_none_or(step)
    }

    #[test]
    fn a_step_tries_farther_elements_when_the_nearest_does_not_lead_to_a_match() {
        fn elements(depth: usize, count: &mut u32) -> String {
            let one = |count: &mut u32| {
                *count += 1;
                let class = if count.count_ones() % 2 == 0 { "a" } else { "b" };
                let inner = if depth == 0 { String::new() } else { elements(depth - 1, count) };
                format!("<g class='{class}'>{inner}</g>")
            };
            (0..3).map(|_| one(count)).collect()
        }
        let text = format!("<svg>{}</svg>", elements(3, &mut 0));
        let xml = roxmltree::Document::parse(&text).unwrap();
        let (mut matched, mut tried) = (0, 0);
        // Four classes with three steps between them, in every combination.
        for number in 0..4usize.pow(3) * 2usize.pow(4) {
            let class = |place: u32| if (number >> place) & 1 == 0 { ".a" } else { ".b" };
            let step = |place: u32| [" ", ">", "+", "~"][(number >> (4 + 2 * place)) & 3];
            let text = format!("{}{}{}{}{}{}{}", class(0), step(0), class(1), step(1), class(2), step(2), class(3));
            let selector = parse_selector(&text).unwrap();
            for node in xml.descendants().filter(|n| n.is_element()) {
                let expected = matches_from_any(&selector, 3, node);
                assert_eq!(selector.matches(node, has_word, &mut 0), expected, "{text} on {node:?}");
                matched += usize::from(expected);
                tried += 1;
            }
        }
        assert!(matched > 1000 && matched < tried, "{matched} of {tried}");
    }

    #[test]
    fn an_imported_shape_takes_the_style_of_a_farther_match() {
        for css in [".a > .b path", ".q ~ .b path", ".a + .c ~ path"] {
            let text = format!(
                "<svg><style>{css}{{data-kind:engrave}}</style><g class='a'><g class='q'/><g class='b'><g><g class='b'>
                <g class='a'/><g class='c'/><g class='c'/><path d='M0 0L1 1'/></g></g></g></g></svg>"
            );
            assert_eq!(read(&text).shapes[0].kind, Tag::Engrave, "{css}");
        }
        assert_eq!(
            read("<svg><style>.a > .b path{data-kind:engrave}</style><g class='b'><g class='b'><path d='M0 0L1 1'/></g></g></svg>").shapes[0].kind,
            Tag::Cut
        );
    }

    #[test]
    fn siblings_with_one_parent_do_not_test_it_again() {
        let text = format!("<svg>{}</svg>", "<a/>".repeat(100));
        let xml = roxmltree::Document::parse(&text).unwrap();
        let last = xml.root_element().last_element_child().unwrap();
        for (selector, expected) in [("q > a ~ a", 2), ("q a ~ a", 2), ("q ~ a", 99), ("q > a a", 1)] {
            let mut checks = 0;
            assert!(!parse_selector(selector).unwrap().matches(last, has_word, &mut checks), "{selector}");
            assert_eq!(checks, expected, "{selector}");
        }
    }

    #[test]
    fn an_attribute_selector_keeps_the_other_quote() {
        let value = |content: &str| parse_attribute_selector(content).and_then(|(_, test)| test);
        for (content, op, expected) in [("id=\"a'\"", '=', "a'"), ("id='a\"'", '=', "a\""), ("id='a'", '=', "a"), ("class~=a", '~', "a")] {
            assert_eq!(value(content), Some((op, expected.to_string())), "{content}");
        }
        // No element has such a word.
        for content in ["class~=''", "class~='a b'"] {
            assert_eq!(parse_attribute_selector(content), None, "{content}");
        }
    }

    /// A `<style>` element of another type styles nothing, and its selectors take nothing from the budget.
    #[test]
    fn a_style_element_is_read_only_when_its_type_is_css() {
        let kind = |attribute: &str| {
            let got = read(&format!("<svg><style{attribute}>path{{data-kind:engrave}}</style><path d='M0 0L1 1'/></svg>"));
            got.shapes[0].kind
        };
        for attribute in ["", " type=''", " type='text/css'", " type='TEXT/CSS'"] {
            assert_eq!(kind(attribute), Tag::Engrave, "{attribute}");
        }
        for attribute in [" type='text/plain'", " type='text/less'"] {
            assert_eq!(kind(attribute), Tag::Cut, "{attribute}");
        }
        let paths = r#"<path d="M0 0L1 1"/>"#.repeat(4000);
        assert_eq!(read(&format!("<svg><style type='text/plain'>a ~ path{{fill:red}}</style>{paths}</svg>")).shapes.len(), 4000);
    }

    /// The walk past the budget makes the one test that crosses it, and the selectors after it none. The caller
    /// refuses the document only once the element's style is worked out.
    #[test]
    fn a_walk_past_the_selector_budget_ends_there_for_every_selector_of_the_element() {
        // The path has twenty siblings before it and twenty ancestors, none of them a `q`.
        let text = format!("{}{}<path/>{}", "<g>".repeat(20), "<a/>".repeat(20), "</g>".repeat(20));
        let xml = roxmltree::Document::parse(&text).unwrap();
        let path = xml.descendants().find(|n| n.has_tag_name("path")).unwrap();
        for css in ["q ~ path, q ~ path{fill:red}", "q path, q path{fill:red}", "q ~ path{fill:red} q path{fill:red}"] {
            let rules = parse_stylesheets(std::iter::once(css), &[], "", &mut Vec::new()).unwrap();
            let most = MAX_CSS_SELECTOR_CHECKS;
            for (before, after) in [(0, 40), (most - 40, most), (most - 5, most + 1)] {
                let mut checks = before;
                computed_style(path, &StyleMap::new(), &IndexedRules::new(&rules), &[], &mut checks);
                assert_eq!(checks, after, "{css} from {before}");
            }
        }
    }

    /// Every selector that matches an element is found for it, and one that asks for something else is not tried.
    #[test]
    fn an_element_is_tried_with_the_selectors_that_it_may_match() {
        let css = "rect{fill:a} *{fill:b} .a{fill:c} .b.a{fill:d} #r{fill:e} [x=\"1\"]{fill:f} [x^='1']{fill:g} g .a{fill:h} \
                   rect:not(.a){fill:i} .a:first-child{fill:j} g{fill:k}";
        let rules = parse_stylesheets(std::iter::once(css), &[], "", &mut Vec::new()).unwrap();
        let indexed = IndexedRules::new(&rules);
        let text = "<svg><rect class='a'/><g x='1'><path class='b a a' id='r'/><rect x='12'/></g></svg>";
        let xml = roxmltree::Document::parse(text).unwrap();
        let mut tried = Vec::new();
        for node in xml.descendants().filter(|n| n.is_element()) {
            let found: Vec<usize> = indexed.candidates(node).map(|(rule, _)| rule.order).collect();
            let matching = rules.iter().filter(|rule| rule.selectors[0].matches(node, has_word, &mut 0));
            assert!(matching.map(|rule| rule.order).all(|order| found.contains(&order)), "{node:?}");
            tried.push(found);
        }
        // The `svg`, the first `rect`, the `g`, the `path` and the second `rect`. `*` and `[x^='1']` are tried on each.
        let all: [&[usize]; 5] = [&[1, 6], &[0, 1, 2, 6, 7, 8, 9], &[1, 5, 6, 10], &[1, 2, 3, 4, 6, 7, 9], &[0, 1, 6, 8]];
        assert_eq!(tried, all);
    }

    /// A rule is left out only when the later ones with its selector set all that it sets, as important as it does.
    #[test]
    fn a_repeated_selector_is_tried_once_for_each_property() {
        let css = format!("{}a{{fill:c;stroke:d}} b{{fill:e}} a{{fill:f}}", "a{fill:x} a{fill:y !important} g a{fill:z}".repeat(50));
        let rules = parse_stylesheets(std::iter::once(css.as_str()), &[], "", &mut Vec::new()).unwrap();
        let indexed = IndexedRules::new(&rules);
        let xml = roxmltree::Document::parse("<svg><a/></svg>").unwrap();
        let a = xml.root_element().first_element_child().unwrap();
        // The last important one, the 50 with a step, and the last two.
        assert_eq!(indexed.candidates(a).count(), 53);
        let style = computed_style(a, &StyleMap::new(), &indexed, &[], &mut 0);
        assert_eq!((style["fill"].as_str(), style["stroke"].as_str()), ("y", "d"));
    }

    #[test]
    fn inkscape_layers_name_the_shapes_inside_them() {
        let read = read(
            r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:inkscape="http://www.inkscape.org/namespaces/inkscape">
                 <path d="M0 0L1 1"/>
                 <g inkscape:groupmode="layer" inkscape:label="Cut &amp; score" id="layer1">
                   <path d="M0 0L1 1"/>
                   <g><path d="M0 0L1 1"/></g>
                   <g inkscape:groupmode="layer" id="layer2"><path d="M0 0L1 1"/></g>
                   <g inkscape:groupmode="layer"><path d="M0 0L1 1"/></g>
                 </g>
                 <g inkscape:label="not a layer"><path d="M0 0L1 1"/></g>
                 <g groupmode="layer" label="no namespace"><path d="M0 0L1 1"/></g>
               </svg>"#,
        );
        let layers: Vec<Option<&str>> = read.shapes.iter().map(|s| s.layer.as_deref()).collect();
        assert_eq!(layers, [None, Some("Cut & score"), Some("Cut & score"), Some("layer2"), Some(""), None, None]);
        // A long name is cut, by characters.
        let long = format!(
            r#"<svg xmlns:inkscape="http://www.inkscape.org/namespaces/inkscape"><g inkscape:groupmode="layer" inkscape:label="{}"><path d="M0 0L1 1"/></g></svg>"#,
            "é".repeat(MAX_LAYER_NAME + 50)
        );
        assert_eq!(import::<Tag>(&long, "test.svg").unwrap().shapes[0].layer.as_ref().map(|n| n.chars().count()), Some(MAX_LAYER_NAME));
    }

    #[test]
    fn shape_coordinates_accept_physical_length_units() {
        let with_mm = read(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="60mm" height="40mm">
                 <rect x="7mm" y="5mm" width="30mm" height="22mm"/>
               </svg>"#,
        );
        let control = read(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="60mm" height="40mm" viewBox="0 0 60 40">
                 <rect x="7" y="5" width="30" height="22"/>
               </svg>"#,
        );
        assert_eq!(with_mm.width_mm, 60.0);
        assert_eq!(with_mm.height_mm, 40.0);
        assert_eq!(with_mm.shapes.len(), 1);
        let actual = with_mm.shapes[0].path.bounding_box();
        let expected = control.shapes[0].path.bounding_box();
        for (a, b) in [(actual.x0, expected.x0), (actual.y0, expected.y0), (actual.x1, expected.x1), (actual.y1, expected.y1)] {
            assert!((a - b).abs() < 1e-9, "actual={actual:?}, expected={expected:?}");
        }

        // Physical units also work on circle, ellipse, line, use, and bare fragments.
        let others = read(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="100mm">
                  <circle cx="2cm" cy="1in" r="5mm"/>
                  <ellipse cx="50mm" cy="50mm" rx="10mm" ry="5mm"/>
                  <line x1="0mm" y1="0mm" x2="25.4mm" y2="72pt"/>
                  <defs><rect id="box" width="10mm" height="10mm"/></defs>
                  <use href="#box" x="15mm" y="20mm"/>
                </svg>"##,
        );
        assert_eq!(others.shapes.len(), 4);
        let circle_bb = others.shapes[0].path.bounding_box();
        assert!((circle_bb.x0 - 15.0).abs() < 1e-9 && (circle_bb.x1 - 25.0).abs() < 1e-9);
        assert!((circle_bb.y0 - 20.4).abs() < 1e-9 && (circle_bb.y1 - 30.4).abs() < 1e-9);
        let line_bb = others.shapes[2].path.bounding_box();
        assert!((line_bb.x1 - 25.4).abs() < 1e-9 && (line_bb.y1 - 25.4).abs() < 1e-9);
        let use_bb = others.shapes[3].path.bounding_box();
        assert!((use_bb.x0 - 15.0).abs() < 1e-9 && (use_bb.y0 - 20.0).abs() < 1e-9);
        assert!((use_bb.width() - 10.0).abs() < 1e-9 && (use_bb.height() - 10.0).abs() < 1e-9);

        // Bare fragment without root width/height or viewBox treats mm as 1:1 mm.
        let bare = read(r#"<svg><rect x="7mm" y="5mm" width="30mm" height="22mm"/></svg>"#);
        let bare_bb = bare.shapes[0].path.bounding_box();
        assert!((bare_bb.x0 - 7.0).abs() < 1e-9 && (bare_bb.y0 - 5.0).abs() < 1e-9);
        assert!((bare_bb.width() - 30.0).abs() < 1e-9 && (bare_bb.height() - 22.0).abs() < 1e-9);

        // Relative and unknown units remain rejected.
        fails(r#"<svg width="60mm" height="40mm"><rect x="10%" y="0" width="10mm" height="10mm"/></svg>"#, "has invalid x=");
        fails(r#"<svg width="60mm" height="40mm"><rect x="7km" y="0" width="10mm" height="10mm"/></svg>"#, "has invalid x=");
    }
}
