//! Hard caps on the memory resvg needs to draw a subtree of a [`usvg::Tree`], checked before it
//! draws.
//!
//! A cap on the target pixmap bounds the target only. While it draws, resvg also allocates, and
//! a failed allocation aborts the process rather than returning an error:
//! - a layer for every isolated group (opacity, blend mode, clip, mask, filter), clamped to 5 × 5
//!   times the target, and one more per link of a clip-path chain, per clip child that has its own
//!   clip-path, and per link of a mask-on-mask chain;
//! - for a filter, a result per primitive (all kept until the filter ends) and a clone of the layer.
//!   The filter region is NOT clamped: `x`, `y`, `width` and `height` in the file set the size;
//! - a pattern tile of `width × height × scale`;
//! - for an embedded SVG image or an `feImage`, a pixmap of the current layer or filter region with
//!   a nested drawing inside.
//!
//! The checks are worst-case products, not a model of resvg's phases. A node is checked against
//! the layers of its ancestors (which are alive while it is drawn) and nothing else, and each
//! shared definition is walked once per size class, so the walk is linear in the file.
//!
//! The allocation counts come from PhotoCraft's `svg/limits.rs`, based on resvg 0.45.1.
//! The `draw` feature uses the version of resvg pinned in Cargo.toml.

use std::collections::HashMap;
#[cfg(feature = "draw")]
use std::{collections::HashSet, sync::Arc};

use usvg::Transform;

#[cfg(feature = "draw")]
pub use resvg;
#[cfg(feature = "draw")]
pub use resvg::tiny_skia;

#[cfg(feature = "tree-render")]
mod raster;
#[cfg(feature = "tree-render")]
pub use raster::{RasterValidationFailure, validate_raster};
#[cfg(feature = "tree-render")]
pub(super) use raster::{decode_raster, probe_raster_pixels};

/// Filter primitives per filter. A result of every primitive is kept; real filters have 1 to 12
/// (Inkscape's drop shadow has 5), and 64 leaves headroom for generated ones.
const MAX_PRIMITIVES: usize = 64;
/// How far from the origin, in pixels, a filter region or the subregion of a primitive may reach. resvg
/// rounds each to an `IntRect`, moves it by the corner of the layer, and panics when an edge leaves the
/// range of `i32`.
const MAX_REACH: usize = 1 << 29;
/// Links of one clip-path chain, mask-on-mask chain or nested clip children with their own
/// clip-path. Each link keeps a layer-sized buffer alive while the next is applied; real files use
/// one or two, and 16 layers of a 24 MP canvas (1.5 GiB) is the whole budget anyway.
const MAX_LINKS: usize = 16;
/// Patterns drawn inside patterns. Each tile is alive while the inner one is drawn.
const MAX_PATTERN_DEPTH: usize = 8;
/// Embedded SVG images inside embedded SVG images. Each draws on a pixmap of the enclosing
/// layer, which the live-bytes check charges, so deep chains of small images are harmless and
/// chains of big ones stop at the budget long before this.
const MAX_IMAGE_DEPTH: usize = 24;
/// Nested isolated groups, patterns, embedded images and filter images followed. It keeps this
/// walk, and resvg's own recursion, far from a stack overflow; real drawings stay under a few dozen.
const MAX_DEPTH: usize = 200;
/// Nested groups of any kind. usvg expands `<use>` chains up to its own 1024-level limit, possibly
/// two groups per level; resvg recurses three frames per level too, so a walk that stops here is
/// lighter on the stack than the drawing it guards.
const MAX_NEST: usize = 2_100;
/// Nodes the walk visits before it gives up as too complex to check. A node costs a few
/// nanoseconds, so this bounds the walk to well under a second.
const MAX_NODES: usize = 2_000_000;

/// Why a drawing should not be drawn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    /// Too many elements to check, rather than too much memory.
    pub complex: bool,
    /// Over the memory budget, as opposed to a nesting, chain or element-count cap.
    pub memory: bool,
    pub message: String,
}

fn mib(bytes: f64) -> String {
    if bytes < 1e15 { format!("about {} MiB", (bytes / 1_048_576.0).ceil()) } else { "an enormous amount of memory".to_string() }
}

fn memory(what: &str, bytes: f64, budget: f64) -> Refusal {
    let limit = budget as u64 >> 20;
    Refusal { complex: false, memory: true, message: format!("{what} needs {}, over the {limit} MiB limit", mib(bytes)) }
}

fn limit(what: &str, value: usize) -> Refusal {
    Refusal { complex: false, memory: false, message: format!("{what} (limit {value})") }
}

/// A pixel count that is never NaN: unknown sizes count as unbounded.
pub fn px(v: f64) -> f64 {
    if v.is_nan() { f64::INFINITY } else { v }
}

/// What is alive where a node is drawn.
#[derive(Clone, Copy)]
struct Cx {
    /// Bytes held by the target and the layers of the ancestors.
    live: f64,
    /// Pixels of the pixmap being drawn on.
    layer: f64,
    /// Pixels of the largest group layer resvg makes in it (5 × 5 times its first target).
    cap: f64,
    /// Nested layers (isolated groups, patterns, embedded images, filter images).
    depth: usize,
    patterns: usize,
    images: usize,
    /// Nested groups of any kind: resvg and this walk recurse once per level.
    nest: usize,
}

/// What a subtree needs, relative to what is alive where it starts. A shared definition is walked
/// once per transform and size, and every later reference re-checks its profile against where it
/// is used, so nothing is skipped and the walk stays linear. A mask with a filter in it is walked
/// once per place too, since how far the filter reaches from the origin depends on that.
#[derive(Clone, Copy, Default)]
struct Profile {
    /// Most bytes it holds beyond the incoming live bytes.
    extra: f64,
    /// Most extra levels of nested layers, patterns, embedded images and groups below it.
    depth: usize,
    patterns: usize,
    images: usize,
    nest: usize,
    /// Whether it has a filter, or a layer without an area that can hold one.
    filters: bool,
}

impl Profile {
    fn max(self, o: Self) -> Self {
        Self {
            extra: self.extra.max(o.extra),
            depth: self.depth.max(o.depth),
            patterns: self.patterns.max(o.patterns),
            images: self.images.max(o.images),
            nest: self.nest.max(o.nest),
            filters: self.filters || o.filters,
        }
    }

    /// This profile seen from a parent that adds `bytes` and one level of each kind in `levels`
    /// (layers, patterns, images, groups).
    fn under(self, bytes: f64, levels: [usize; 4]) -> Self {
        Self {
            extra: self.extra + bytes,
            depth: self.depth + levels[0],
            patterns: self.patterns + levels[1],
            images: self.images + levels[2],
            nest: self.nest + levels[3],
            filters: self.filters,
        }
    }
}

/// A shared definition at one linear transform, layer size and clamp, and for one with a filter at one place.
type Key = (usize, [u32; 4], u64, u64, Option<[u32; 2]>);

fn key(ptr: usize, ts: Transform, cx: Cx) -> Key {
    (ptr, [ts.sx.to_bits(), ts.kx.to_bits(), ts.ky.to_bits(), ts.sy.to_bits()], cx.layer.to_bits(), cx.cap.to_bits(), None)
}

struct Walk {
    /// Bytes of RGBA8 buffers alive at once that the drawing may need.
    budget: f64,
    visited: usize,
    shared: HashMap<Key, Profile>,
    clips: HashMap<usize, usize>,
    masks: HashMap<usize, usize>,
    /// Addresses of shared PNG data that passed the palette check during this walk.
    #[cfg(feature = "draw")]
    checked_pngs: HashSet<*const Vec<u8>>,
}

/// Check that drawing `nodes` at `ts` onto a `width × height` pixmap keeps the RGBA8 buffers alive
/// at once inside `budget` bytes, given `held` bytes already in use (anything the caller keeps;
/// the target itself is counted here).
/// With `draw`, also checks the palettes of visible embedded PNGs.
pub fn check(nodes: &[usvg::Node], ts: Transform, width: u32, height: u32, held: u64, budget: u64) -> Result<(), Refusal> {
    let target = f64::from(width) * f64::from(height);
    let cx = Cx { live: held as f64 + target * 4.0, layer: target, cap: 25.0 * target, depth: 0, patterns: 0, images: 0, nest: 0 };
    let mut walk = Walk {
        budget: budget as f64,
        visited: 0,
        shared: HashMap::new(),
        clips: HashMap::new(),
        masks: HashMap::new(),
        #[cfg(feature = "draw")]
        checked_pngs: HashSet::new(),
    };
    walk.nodes(nodes, ts, cx).map(|_| ())
}

/// Draws a complete tree onto a transparent pixmap after checking the peak RGBA allocation.
/// `held` is caller-owned RGBA storage that remains live during the draw; the target itself is
/// charged by this function. A panic in resvg returns an error in builds where panics unwind.
/// Refuses visible embedded PNGs that fail the palette check.
#[cfg(feature = "draw")]
pub fn render(tree: &usvg::Tree, ts: Transform, width: u32, height: u32, held: u64, budget: u64) -> Result<tiny_skia::Pixmap, Refusal> {
    check_filter_cost(tree, ts, 2_000_000_000, 10_000_000, 200)?;
    // Even an empty tree allocates the target. `check` only walks buffers added by nodes, so
    // enforce the target allocation here before `Pixmap::new` (whose OOM handler aborts).
    let target = u64::from(width).saturating_mul(u64::from(height)).saturating_mul(4).saturating_add(held);
    if target > budget {
        return Err(memory("the target pixmap", target as f64, budget as f64));
    }
    check(tree.root().children(), ts, width, height, held, budget)?;
    let mut pixmap = tiny_skia::Pixmap::new(width, height).ok_or_else(|| Refusal {
        complex: false,
        memory: true,
        message: format!("the {width}×{height} px target pixmap could not be allocated"),
    })?;
    caught(|| resvg::render(tree, ts, &mut pixmap.as_mut()))?;
    Ok(pixmap)
}

/// Draws one node onto `target` after checking the peak RGBA allocation. The node remains in its
/// parent's coordinate space, matching `resvg::render_node`. A panic in resvg returns an error in
/// builds where panics unwind, and `target` may hold a part of the drawing.
/// Refuses visible embedded PNGs that fail the palette check.
#[cfg(feature = "draw")]
pub fn render_node(node: &usvg::Node, ts: Transform, target: &mut tiny_skia::Pixmap, held: u64, budget: u64) -> Result<bool, Refusal> {
    check(std::slice::from_ref(node), ts, target.width(), target.height(), held, budget)?;
    caught(|| resvg::render_node(node, ts, &mut target.as_mut()).is_some())
}

/// Runs `draw`, with a panic in it as an error. resvg 0.48.1 panics in a lighting, displacement map
/// or arithmetic composite primitive whose input is not as large as the filter region: a layer that
/// is rounded to one pixel more, or one that covers the regions of several filters.
#[cfg(feature = "draw")]
fn caught<T>(draw: impl FnOnce() -> T) -> Result<T, Refusal> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(draw)).map_err(|_| Refusal {
        complex: false,
        memory: false,
        message: "the drawing has a part that cannot be drawn, such as a filter".into(),
    })
}

/// Refuse a tree whose filters would exceed `max_work` pixel reads, or whose referenced roots
/// exceed `max_visits` and `max_depth`.
pub fn check_filter_cost(tree: &usvg::Tree, ts: Transform, max_work: u64, max_visits: usize, max_depth: usize) -> Result<(), Refusal> {
    filter_work(tree, ts, max_work, max_visits, max_depth).map(|_| ())
}

/// Returns the estimated filter work after applying the same limits as [`check_filter_cost`].
/// Pass the remaining work allowance when drawing several trees so each accepted draw can
/// debit its estimate from one cumulative budget. The estimate depends on the draw transform.
pub fn filter_work(tree: &usvg::Tree, ts: Transform, max_work: u64, max_visits: usize, max_depth: usize) -> Result<u64, Refusal> {
    let mut visits = Visits { left: max_visits, ran_out: false };
    let cost = filter_cost(tree.root(), Space::Document(ts), 0, &mut visits, max_depth);
    checked_filter_work(cost, visits.left == 0, max_work)
}

/// Estimates filter work for a selected node, its children and the definitions it references.
/// `ts` is the transform [`render_node`] takes: it maps the node's parent space to pixels, so the
/// transforms of the node's ancestors are not applied. Sibling nodes outside the selection are not
/// charged.
///
/// `max_visits` counts nodes. The selected node takes one visit and may take the last one. Each
/// node walked below it or in a definition it references takes one more and is refused if it
/// takes the last one: a plain path needs 1, and a group holding one plain path needs 3.
/// [`filter_work`] does not count the tree's root, so there a tree of one plain path needs 2.
pub fn check_node_filter_cost(node: &usvg::Node, ts: Transform, max_work: u64, max_visits: usize, max_depth: usize) -> Result<u64, Refusal> {
    let too_many = || Refusal {
        complex: true,
        memory: false,
        message: format!("the drawing has too many elements to check for filter cost (visit limit {max_visits})"),
    };
    let Some(left) = max_visits.checked_sub(1) else {
        return Err(too_many());
    };
    let mut visits = Visits { left, ran_out: false };
    let space = Space::Parent(ts);
    let mut cost = match node {
        usvg::Node::Group(group) => filter_cost(group, space, 0, &mut visits, max_depth),
        _ => 0,
    };
    if cost != u64::MAX {
        cost = cost.saturating_add(referenced_filter_cost(node, space, 0, &mut visits, max_depth));
    }
    if visits.ran_out {
        return Err(too_many());
    }
    checked_filter_work(cost, false, max_work)
}

fn checked_filter_work(cost: u64, complex: bool, max_work: u64) -> Result<u64, Refusal> {
    if cost == u64::MAX || cost > max_work {
        Err(Refusal {
            complex,
            memory: false,
            message: "the drawing's filters are too costly to render (a large morphology radius, convolution kernel or turbulence octave count, or patterns nested too deep)".into(),
        })
    } else {
        Ok(cost)
    }
}

struct Visits {
    left: usize,
    /// The walk stopped because a node took the last visit.
    ran_out: bool,
}

impl Visits {
    fn take(&mut self) -> bool {
        self.left = self.left.saturating_sub(1);
        self.ran_out |= self.left == 0;
        self.left != 0
    }
}

/// How the filter-cost walk finds the pixel transform of what it meets.
#[derive(Clone, Copy)]
enum Space {
    /// The base transform times each node's `abs_transform`.
    Document(Transform),
    /// The parent's transform times each group's own transform on the way down, as resvg draws.
    Parent(Transform),
    /// Flattened text in a document walk. usvg gives its outline paths the text's absolute
    /// transform, but leaves it out of the groups it makes for SVG-table and COLR glyphs.
    Flattened { base: Transform, text: Transform },
}

impl Space {
    /// The pixel transform of `group`, and the space its children are in.
    fn enter(self, group: &usvg::Group) -> (Transform, Self) {
        match self {
            Self::Document(base) | Self::Flattened { base, .. } => (base.pre_concat(group.abs_transform()), self),
            Self::Parent(parent) => {
                let ts = parent.pre_concat(group.transform());
                (ts, Self::Parent(ts))
            }
        }
    }

    /// The space to walk the child group `group` in.
    fn child(self, group: &usvg::Group) -> Self {
        match self {
            Self::Flattened { base, text } => Self::Document(base.pre_concat(text).pre_concat(group.transform())),
            _ => self,
        }
    }
}

fn filter_cost(root: &usvg::Group, space: Space, rec: usize, visits: &mut Visits, max_depth: usize) -> u64 {
    use usvg::filter::Kind;
    let mut cost = 0u64;
    let mut stack: Vec<(&usvg::Group, Space)> = vec![(root, space)];
    while let Some((group, space)) = stack.pop() {
        let (ts, inner) = space.enter(group);
        let (sx, sy) = ts.get_scale();
        for filter in group.filters() {
            let Some(rect) = filter.rect().transform(ts) else { continue };
            let (width, height) = (rect.width().ceil() as u64, rect.height().ceil() as u64);
            let window = |radius: f32, scale: f32, side: u64| ((radius * scale).ceil() as u64).saturating_mul(2).min(side);
            for primitive in filter.primitives() {
                let reads = match primitive.kind() {
                    Kind::ConvolveMatrix(conv) => u64::from(conv.matrix().columns()) * u64::from(conv.matrix().rows()),
                    Kind::Morphology(morphology) => {
                        window(morphology.radius_x().get(), sx, width).saturating_mul(window(morphology.radius_y().get(), sy, height))
                    }
                    Kind::Turbulence(turbulence) => u64::from(turbulence.num_octaves()).saturating_mul(16),
                    _ => 0,
                };
                cost = cost.saturating_add(width.saturating_mul(height).saturating_mul(reads.saturating_sub(256)));
            }
        }
        for node in group.children() {
            if !visits.take() {
                return u64::MAX;
            }
            if let usvg::Node::Group(child) = node {
                stack.push((child, inner.child(child)));
            }
            let subroots = referenced_filter_cost(node, inner, rec, visits, max_depth);
            if subroots == u64::MAX {
                return u64::MAX;
            }
            cost = cost.saturating_add(subroots);
        }
    }
    cost
}

fn referenced_filter_cost(node: &usvg::Node, space: Space, rec: usize, visits: &mut Visits, max_depth: usize) -> u64 {
    let mut cost = 0u64;
    let mut visit = |root: &usvg::Group, space: Space| {
        cost = if rec >= max_depth { u64::MAX } else { cost.saturating_add(filter_cost(root, space, rec + 1, visits, max_depth)) };
    };
    let world = match (space, node) {
        (Space::Document(base) | Space::Flattened { base, .. }, _) => base.pre_concat(node.abs_transform()),
        (Space::Parent(parent), usvg::Node::Group(group)) => parent.pre_concat(group.transform()),
        (Space::Parent(parent), _) => parent,
    };
    match node {
        usvg::Node::Path(path) => {
            for paint in [path.fill().map(|fill| fill.paint()), path.stroke().map(|stroke| stroke.paint())].into_iter().flatten() {
                if let usvg::Paint::Pattern(pattern) = paint {
                    let (sx, sy) = world.pre_concat(pattern.transform()).get_scale();
                    visit(pattern.root(), Space::Document(Transform::from_scale(sx, sy)));
                }
            }
        }
        usvg::Node::Text(text) => visit(
            text.flattened(),
            match space {
                Space::Document(base) | Space::Flattened { base, .. } => Space::Flattened { base, text: text.abs_transform() },
                Space::Parent(_) => space,
            },
        ),
        _ => node.subroots(|root| {
            visit(
                root,
                match space {
                    Space::Parent(_) => Space::Parent(world),
                    _ => Space::Document(world),
                },
            )
        }),
    }
    cost
}

impl Walk {
    fn need(&self, live: f64, what: impl FnOnce() -> String) -> Result<(), Refusal> {
        if live > self.budget { Err(memory(&what(), live, self.budget)) } else { Ok(()) }
    }
}

impl Walk {
    fn nodes(&mut self, nodes: &[usvg::Node], ts: Transform, cx: Cx) -> Result<Profile, Refusal> {
        let mut profile = Profile::default();
        for n in nodes {
            profile = profile.max(self.node(n, ts, cx)?);
        }
        Ok(profile)
    }

    // The recursion through plain groups is the deep one (usvg allows 1,000+ levels), so only small
    // functions sit on it; everything with many locals is kept off it with `inline(never)`.
    fn node(&mut self, node: &usvg::Node, ts: Transform, cx: Cx) -> Result<Profile, Refusal> {
        self.visited += 1;
        if self.visited > MAX_NODES {
            return Err(Refusal { complex: true, memory: false, message: format!("the drawing has more than {MAX_NODES} elements to check") });
        }
        match node {
            usvg::Node::Group(g) if !g.should_isolate() => self.plain(g, ts, cx),
            usvg::Node::Group(g) => self.group(g, ts, cx),
            usvg::Node::Text(t) => self.group(t.flattened(), ts, cx),
            usvg::Node::Path(p) => self.path(p, ts, cx),
            usvg::Node::Image(image) => self.image(image, ts, cx),
        }
    }

    /// A plain group is no layer.
    fn plain(&mut self, g: &usvg::Group, ts: Transform, cx: Cx) -> Result<Profile, Refusal> {
        if cx.nest >= MAX_NEST {
            return Err(limit("groups are nested too deeply", MAX_NEST));
        }
        let inside = self.nodes(g.children(), ts.pre_concat(g.transform()), Cx { nest: cx.nest + 1, ..cx })?;
        Ok(inside.under(0.0, [0, 0, 0, 1]))
    }

    #[inline(never)]
    fn path(&mut self, p: &usvg::Path, ts: Transform, cx: Cx) -> Result<Profile, Refusal> {
        let mut profile = Profile::default();
        if !p.is_visible() {
            return Ok(profile);
        }
        for paint in p.fill().map(|f| f.paint()).into_iter().chain(p.stroke().map(|s| s.paint())) {
            if let usvg::Paint::Pattern(pattern) = paint {
                profile = profile.max(self.pattern(pattern, ts, cx)?);
            }
        }
        Ok(profile)
    }

    /// resvg draws an embedded SVG on a pixmap the size of the current one, with its own 5 × 5 clamp.
    #[inline(never)]
    fn image(&mut self, image: &usvg::Image, ts: Transform, cx: Cx) -> Result<Profile, Refusal> {
        if !image.is_visible() {
            return Ok(Profile::default());
        }
        #[cfg(feature = "draw")]
        if let usvg::ImageKind::PNG(data) = image.kind()
            && !self.checked_pngs.contains(&Arc::as_ptr(data))
        {
            craft_png::check_palette(data).map_err(|error| Refusal {
                complex: false,
                memory: false,
                message: format!("an embedded PNG image failed the palette check ({error})"),
            })?;
            self.checked_pngs.insert(Arc::as_ptr(data));
        }
        let usvg::ImageKind::SVG(tree) = image.kind() else { return Ok(Profile::default()) };
        if cx.images >= MAX_IMAGE_DEPTH {
            return Err(limit("embedded SVG images are nested too deeply", MAX_IMAGE_DEPTH));
        }
        let bytes = cx.layer * 4.0;
        self.need(cx.live + bytes, || "an embedded SVG image".to_string())?;
        let nested = Cx { live: cx.live + bytes, cap: 25.0 * cx.layer, depth: cx.depth + 1, images: cx.images + 1, nest: cx.nest + 1, ..cx };
        deeper(nested)?;
        let inside = self.nodes(tree.root().children(), ts, nested)?;
        Ok(Profile { extra: bytes, ..Profile::default() }.max(inside.under(bytes, [1, 0, 1, 1])))
    }

    /// Walk a definition shared by reference (pattern, mask, filter image) once per transform and
    /// size; a repeat only re-checks its profile where it is used now.
    fn shared(&mut self, key: Key, cx: Cx, walk: impl FnOnce(&mut Self) -> Result<Profile, Refusal>) -> Result<Profile, Refusal> {
        let Some(p) = self.shared.get(&key).copied() else {
            let p = walk(self)?;
            self.shared.insert(key, p);
            return Ok(p);
        };
        self.need(cx.live + p.extra, || "a shared definition used here".to_string())?;
        if cx.depth + p.depth > MAX_DEPTH {
            return Err(limit("layers are nested too deeply", MAX_DEPTH));
        }
        if cx.patterns + p.patterns > MAX_PATTERN_DEPTH {
            return Err(limit("patterns are nested too deeply", MAX_PATTERN_DEPTH));
        }
        if cx.images + p.images > MAX_IMAGE_DEPTH {
            return Err(limit("embedded SVG images are nested too deeply", MAX_IMAGE_DEPTH));
        }
        if cx.nest + p.nest > MAX_NEST {
            return Err(limit("groups are nested too deeply", MAX_NEST));
        }
        Ok(p)
    }

    #[inline(never)]
    fn group(&mut self, g: &usvg::Group, ts: Transform, cx: Cx) -> Result<Profile, Refusal> {
        if !g.should_isolate() {
            return self.plain(g, ts, cx);
        }
        let ts = ts.pre_concat(g.transform());
        if cx.nest >= MAX_NEST {
            return Err(limit("groups are nested too deeply", MAX_NEST));
        }
        // At another place, rounding can leave the layer an area, and what is in it can have a filter.
        let Some(bb) = g.layer_bounding_box().transform(ts) else { return Ok(Profile { filters: true, ..Profile::default() }) };
        let own = px((f64::from(bb.width()).ceil() + 4.0) * (f64::from(bb.height()).ceil() + 4.0)).min(cx.cap);
        let inner = Cx { live: cx.live + own * 4.0, layer: own, depth: cx.depth + 1, nest: cx.nest + 1, ..cx };
        deeper(inner)?;
        // Filter, clip and mask are applied one after another; each needs its own extra buffers
        // beside the group's layer. A clip or mask link is a 4 B/px pixmap and a 1 B/px mask.
        let clip = g.clip_path().map_or(Ok(0), |c| self.clip_links(c, 0))?;
        let mask = g.mask().map_or(Ok(0), |m| self.mask_links(m, 0))?;
        let links = clip.max(mask);
        let layers = own * 4.0 + own * 5.0 * links as f64;
        self.need(cx.live + layers, || format!("a group with {links} clip or mask layers of {} px", own as u64))?;
        let mut profile = Profile { extra: layers, ..Profile::default() };
        for filter in g.filters() {
            profile = profile.max(self.filter(filter, ts, cx, own)?);
        }
        let mut mask_ref = g.mask();
        let mut link = 1.0;
        while let Some(mask) = mask_ref {
            // The mask content is drawn while this and every earlier link's pixmap and mask are alive.
            let bytes = own * 4.0 + own * 5.0 * link;
            let content = Cx { live: cx.live + bytes, ..inner };
            let mut key = key(std::ptr::from_ref(mask) as usize, ts, content);
            if self.shared.get(&key).is_some_and(|known| known.filters) {
                key.4 = Some([ts.tx.to_bits(), ts.ty.to_bits()]);
            }
            let inside = self.shared(key, content, |w| w.nodes(mask.root().children(), ts, content))?;
            profile = profile.max(inside.under(bytes, [1, 0, 0, 1]));
            mask_ref = mask.mask();
            link += 1.0;
        }
        let inside = self.nodes(g.children(), ts, inner)?;
        Ok(profile.max(inside.under(own * 4.0, [1, 0, 0, 1])))
    }

    /// Layers a clip-path keeps alive: its own, the deepest clip child with a clip-path of its own,
    /// or the next link of the chain, whichever is deepest. Nothing is walked twice.
    fn clip_links(&mut self, clip: &usvg::ClipPath, depth: usize) -> Result<usize, Refusal> {
        let key = std::ptr::from_ref(clip) as usize;
        if let Some(n) = self.clips.get(&key) {
            return Ok(*n);
        }
        let too_long = || limit("clip-paths are chained or nested too deeply", MAX_LINKS);
        if depth >= MAX_LINKS {
            return Err(too_long());
        }
        let inside = self.clip_children(clip.root(), depth + 1)?;
        let next = clip.clip_path().map_or(Ok(0), |c| self.clip_links(c, depth + 1))?;
        let n = 1 + inside.max(next);
        if n > MAX_LINKS {
            return Err(too_long());
        }
        self.clips.insert(key, n);
        Ok(n)
    }

    /// resvg's `clip_group`: a clip child with its own clip-path is drawn on a layer of its own,
    /// kept while its descendants are drawn and its clip is applied.
    fn clip_children(&mut self, group: &usvg::Group, depth: usize) -> Result<usize, Refusal> {
        let mut deepest = 0;
        for child in group.children() {
            let inner = match child {
                usvg::Node::Group(g) => {
                    let inside = self.clip_children(g, depth + usize::from(g.clip_path().is_some()))?;
                    match g.clip_path() {
                        Some(c) => 1 + inside.max(self.clip_links(c, depth + 1)?),
                        None => inside,
                    }
                }
                usvg::Node::Text(t) => self.clip_children(t.flattened(), depth)?,
                _ => 0,
            };
            if inner + depth > MAX_LINKS {
                return Err(limit("clip-paths are chained or nested too deeply", MAX_LINKS));
            }
            deepest = deepest.max(inner);
        }
        Ok(deepest)
    }

    /// Layers a mask chain keeps alive: a mask pixmap per link while the next is applied.
    fn mask_links(&mut self, mask: &usvg::Mask, depth: usize) -> Result<usize, Refusal> {
        let key = std::ptr::from_ref(mask) as usize;
        if let Some(n) = self.masks.get(&key) {
            return Ok(*n);
        }
        if depth >= MAX_LINKS {
            return Err(limit("masks are chained too deeply", MAX_LINKS));
        }
        let n = 1 + mask.mask().map_or(Ok(0), |m| self.mask_links(m, depth + 1))?;
        // A cached tail can make the chain longer than `depth` shows; the cap is on the whole chain.
        if n > MAX_LINKS {
            return Err(limit("masks are chained too deeply", MAX_LINKS));
        }
        self.masks.insert(key, n);
        Ok(n)
    }

    /// A filter keeps a result per primitive, each as large as the filter region or the layer it
    /// filters, whichever is larger (usvg makes the layer the union of all of a group's filter
    /// regions, and `SourceGraphic` clones the whole layer). `own` is the size of that layer.
    fn filter(&mut self, f: &usvg::filter::Filter, ts: Transform, cx: Cx, own: f64) -> Result<Profile, Refusal> {
        use usvg::filter::Kind;
        let prims = f.primitives().len();
        if prims > MAX_PRIMITIVES {
            return Err(limit("a filter has too many primitives", MAX_PRIMITIVES));
        }
        let Some(region) = f.rect().transform(ts) else { return Ok(Profile { filters: true, ..Profile::default() }) };
        let reaches_too_far = |r: usvg::NonZeroRect| [r.left(), r.top(), r.right(), r.bottom()].iter().any(|edge| edge.abs() > MAX_REACH as f32);
        if reaches_too_far(region) || f.primitives().iter().filter_map(|p| p.rect().transform(ts)).any(reaches_too_far) {
            return Err(limit("a filter reaches too far from the origin", MAX_REACH));
        }
        let region = px(f64::from(region.width()).ceil() * f64::from(region.height()).ceil());
        let slot = region.max(own) * 4.0;
        // Buffers a primitive allocates beside its result (resvg 0.45.1 `filter/`): a blur works
        // on one copy, an IIR blur (sigma under 2 after scaling) also on f64 scratch; blend,
        // composite and displacement map convert two inputs; a drop shadow holds the input, its
        // blur, the shadow and the result.
        let (sx, sy) = ts.get_scale();
        let transient = |kind: &Kind| match kind {
            Kind::GaussianBlur(b) if b.std_dev_x().get() * sx >= 2.0 || b.std_dev_y().get() * sy >= 2.0 => 1.0,
            Kind::GaussianBlur(_) => 2.0,
            Kind::Blend(_) | Kind::Composite(_) | Kind::DisplacementMap(_) => 2.0,
            // A tile of the source graphic converts and tiles two copies.
            Kind::Tile(t) if matches!(t.input(), usvg::filter::Input::SourceGraphic) => 2.0,
            Kind::DropShadow(_) => 4.0,
            _ => 1.0,
        };
        let most = f.primitives().iter().map(|p| transient(p.kind())).fold(0.0, f64::max);
        let extra = own * 4.0 + slot * (prims as f64 + most);
        self.need(cx.live + extra, || format!("a filter with {prims} primitives over a region of {} px", region.min(1e18) as u64))?;
        let mut profile = Profile { extra, filters: true, ..Profile::default() };
        for (i, primitive) in f.primitives().iter().enumerate() {
            if let Kind::Image(fe) = primitive.kind() {
                // What an feImage draws sees the results kept so far.
                let bytes = own * 4.0 + slot * (i + 1) as f64;
                let (sx, sy) = ts.get_scale();
                let scaled = Transform::from_scale(sx, sy);
                let nested = Cx { live: cx.live + bytes, layer: region, cap: region, depth: cx.depth + 1, nest: cx.nest + 1, ..cx };
                deeper(nested)?;
                let inside =
                    self.shared(key(std::ptr::from_ref(fe) as usize, scaled, nested), nested, |w| w.nodes(fe.root().children(), scaled, nested))?;
                profile = profile.max(inside.under(bytes, [1, 0, 0, 1]));
            }
        }
        Ok(profile)
    }

    /// A pattern tile is `width × height × scale` pixels, whatever the target.
    fn pattern(&mut self, pattern: &usvg::Pattern, ts: Transform, cx: Cx) -> Result<Profile, Refusal> {
        let (sx, sy) = ts.pre_concat(pattern.transform()).get_scale();
        let rect = pattern.rect();
        let (tw, th) = (f64::from(rect.width() * sx).round(), f64::from(rect.height() * sy).round());
        // resvg draws no tile smaller than a pixel (or not a number).
        if !(tw >= 1.0 && th >= 1.0) {
            return Ok(Profile::default());
        }
        let tile = tw * th;
        let bytes = tile * 4.0;
        self.need(cx.live + bytes, || format!("a pattern tile of {tw} × {th} px"))?;
        if cx.patterns >= MAX_PATTERN_DEPTH {
            return Err(limit("patterns are nested too deeply", MAX_PATTERN_DEPTH));
        }
        let nested = Cx { live: cx.live + bytes, layer: tile, depth: cx.depth + 1, patterns: cx.patterns + 1, nest: cx.nest + 1, ..cx };
        deeper(nested)?;
        let inner_ts = Transform::from_scale(sx, sy);
        let inside = self
            .shared(key(std::ptr::from_ref(pattern) as usize, inner_ts, nested), nested, |w| w.nodes(pattern.root().children(), inner_ts, nested))?;
        Ok(Profile { extra: bytes, ..Profile::default() }.max(inside.under(bytes, [1, 1, 0, 1])))
    }
}

fn deeper(cx: Cx) -> Result<(), Refusal> {
    if cx.depth > MAX_DEPTH {
        return Err(limit("layers are nested too deeply", MAX_DEPTH));
    }
    Ok(())
}

#[cfg(all(test, feature = "tree-render"))]
mod decoder_edges;

#[cfg(all(test, feature = "draw"))]
mod caught_tests {
    use super::*;

    /// A light on a filter region that is smaller than the layer of the shape.
    #[test]
    fn a_filter_that_resvg_cannot_draw_is_an_error() {
        let light = |second: &str| {
            let svg = format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" width="99" height="99">
                  <filter id="small" x="0" y="0" width="1" height="1"><feDiffuseLighting><feDistantLight elevation="40"/></feDiffuseLighting></filter>
                  <filter id="large" x="-1" y="-1" width="3" height="3"><feOffset/></filter>
                  <rect id="r" x="30" y="30" width="30" height="30" filter="url(#small) {second}"/>
                </svg>"#
            );
            usvg::Tree::from_str(&svg, &usvg::Options::default()).unwrap()
        };
        let mut target = tiny_skia::Pixmap::new(99, 99).unwrap();
        for (second, drawn) in [("", true), ("url(#large)", false)] {
            let tree = light(second);
            let error = render(&tree, Transform::default(), 99, 99, 0, 1 << 30).err();
            assert_eq!(error.is_none(), drawn, "{error:?}");
            assert!(!error.is_some_and(|e| e.memory || e.complex));
            let node = &tree.root().children()[0];
            assert_eq!(render_node(node, Transform::default(), &mut target, 0, 1 << 30).is_ok(), drawn);
        }
    }
}

#[cfg(test)]
mod filter_work_tests {
    use super::*;

    #[test]
    fn selected_glyph_ignores_a_filtered_sibling() {
        let tree = usvg::Tree::from_str(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="256" height="256">
              <defs><filter id="soft" filterUnits="userSpaceOnUse" x="0" y="0" width="256" height="256">
                <feMorphology operator="dilate" radius="20"/>
              </filter></defs>
              <rect id="glyph1" width="20" height="20"/>
              <g id="glyph2" filter="url(#soft)"><rect x="30" width="30" height="30"/></g>
            </svg>"#,
            &usvg::Options::default(),
        )
        .unwrap();
        let plain = tree.node_by_id("glyph1").unwrap();
        let filtered = tree.node_by_id("glyph2").unwrap();
        let ts = Transform::default();
        let visits = 100;
        let depth = 10;
        assert_eq!(check_node_filter_cost(plain, ts, 0, 1, depth), Ok(0));
        assert!(check_node_filter_cost(plain, ts, 0, 0, depth).is_err());
        assert!(filter_work(&tree, ts, 0, visits, depth).is_err());
        let cost = check_node_filter_cost(filtered, ts, 1_000_000_000, visits, depth).unwrap();
        assert!(cost > 0);
        assert!(check_node_filter_cost(filtered, ts, cost - 1, visits, depth).is_err());
        assert!(check_node_filter_cost(filtered, ts, u64::MAX, 1, depth).is_err());
    }

    #[test]
    fn selected_paths_charge_referenced_patterns_with_the_same_depth_bound() {
        let tree = usvg::Tree::from_str(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="128" height="128">
              <defs>
                <filter id="soft" filterUnits="userSpaceOnUse" x="0" y="0" width="64" height="64">
                  <feMorphology operator="dilate" radius="20"/>
                </filter>
                <pattern id="tile" patternUnits="userSpaceOnUse" width="64" height="64">
                  <g filter="url(#soft)"><rect width="64" height="64"/></g>
                </pattern>
              </defs>
              <rect id="glyph" width="128" height="128" fill="url(#tile)"/>
            </svg>"#,
            &usvg::Options::default(),
        )
        .unwrap();
        let path = tree.node_by_id("glyph").unwrap();
        let ts = Transform::default();
        assert!(check_node_filter_cost(path, ts, 1_000_000_000, 100, 10).unwrap() > 0);
        assert!(check_node_filter_cost(path, ts, u64::MAX, 100, 0).is_err());
    }

    #[cfg(feature = "tree-render")]
    #[test]
    fn flattened_text_and_paths_charge_patterns_at_the_same_document_scale() {
        let mut options = usvg::Options::default();
        options.fontdb_mut().load_font_data(include_bytes!("../../../font-subset/tests/data/abel/Abel-Regular.ttf").to_vec());
        let tree = usvg::Tree::from_str(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="128" height="128">
              <defs>
                <filter id="soft" filterUnits="userSpaceOnUse" x="0" y="0" width="64" height="64">
                  <feMorphology operator="dilate" radius="20"/>
                </filter>
                <pattern id="tile" patternUnits="userSpaceOnUse" width="64" height="64">
                  <g filter="url(#soft)"><rect width="64" height="64"/></g>
                </pattern>
              </defs>
              <g transform="scale(0.5)">
                <rect id="path" width="48" height="48" fill="url(#tile)"/>
                <text id="text" x="24" y="48" font-family="Abel" font-size="32" fill="url(#tile)">A</text>
              </g>
            </svg>"#,
            &options,
        )
        .unwrap();
        let text = tree.node_by_id("text").unwrap();
        assert!(matches!(text, usvg::Node::Text(_)), "use usvg's actual flattened text path");
        let path = tree.node_by_id("path").unwrap();
        // Both nodes' parent space is the `scale(0.5)` group.
        let ts = Transform::from_scale(0.5, 0.5);
        let work = check_node_filter_cost(path, ts, 1_000_000, 100, 10).unwrap();
        assert!(work > 0);
        assert_eq!(check_node_filter_cost(text, ts, 1_000_000, 100, 10), Ok(work));

        // usvg gives an SVG-table glyph's group neither the text's nor the glyph's transform.
        {
            let doc = br#"<svg xmlns="http://www.w3.org/2000/svg" width="2000" height="2000">
              <defs><filter id="soft" filterUnits="userSpaceOnUse" x="0" y="0" width="2000" height="2000">
                <feMorphology operator="dilate" radius="1000"/>
              </filter></defs>
              <g filter="url(#soft)"><rect width="2000" height="2000"/></g>
            </svg>"#;
            // One record per glyph, all sharing the document, so usvg takes its whole tree.
            const GLYPHS: u16 = 512;
            let mut table = [0u16.to_be_bytes().as_slice(), &10u32.to_be_bytes(), &[0; 4], &GLYPHS.to_be_bytes()].concat();
            for glyph in 0..GLYPHS {
                table.extend([glyph.to_be_bytes(), glyph.to_be_bytes()].concat());
                table.extend((2 + 12 * u32::from(GLYPHS)).to_be_bytes());
                table.extend((doc.len() as u32).to_be_bytes());
            }
            table.extend_from_slice(doc);
            let abel = include_bytes!("../../../font-subset/tests/data/abel/Abel-Regular.ttf");
            let count = u16::from_be_bytes([abel[4], abel[5]]);
            let directory_end = 12 + 16 * usize::from(count);
            let table_offset = (abel.len() + 16).next_multiple_of(4);
            let mut records: Vec<[u8; 16]> = abel[12..directory_end]
                .as_chunks::<16>()
                .0
                .iter()
                .map(|&(mut record)| {
                    let offset = u32::from_be_bytes(record[8..12].try_into().unwrap()) + 16;
                    record[8..12].copy_from_slice(&offset.to_be_bytes());
                    record
                })
                .collect();
            let svg_record = [b"SVG ".as_slice(), &[0; 4], &(table_offset as u32).to_be_bytes(), &(table.len() as u32).to_be_bytes()].concat();
            records.push(svg_record.try_into().unwrap());
            records.sort();
            let mut font = [&abel[..4], (count + 1).to_be_bytes().as_slice(), &abel[6..12]].concat();
            font.extend(records.concat());
            font.extend_from_slice(&abel[directory_end..]);
            font.resize(table_offset, 0);
            font.extend(table);

            let mut options = usvg::Options::default();
            options.fontdb_mut().load_font_data(font);
            let cost = |size: u32, scale: u32| {
                let svg = format!(
                    r#"<svg xmlns="http://www.w3.org/2000/svg" width="512" height="512">
                      <g transform="scale({scale})"><text y="128" font-family="Abel" font-size="{size}">A</text></g>
                    </svg>"#
                );
                let tree = usvg::Tree::from_str(&svg, &options).unwrap();
                filter_work(&tree, Transform::default(), u64::MAX / 2, 100, 10).unwrap()
            };
            let small = cost(64, 1);
            assert!(small > 0);
            assert!(cost(128, 1) > small, "the glyph transform scales the filter");
            assert!(cost(64, 2) > small, "the text's transform scales the filter");
        }
    }

    #[test]
    fn selected_node_is_estimated_in_its_parent_space() {
        let cost = |wrapper: &str, ts: Transform| {
            let svg = format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" width="256" height="256">
                  <defs><filter id="soft" filterUnits="userSpaceOnUse" x="0" y="0" width="256" height="256">
                    <feMorphology operator="dilate" radius="20"/>
                  </filter></defs>
                  <g transform="{wrapper}"><g id="glyph" filter="url(#soft)"><rect width="256" height="256"/></g></g>
                </svg>"#
            );
            let tree = usvg::Tree::from_str(&svg, &usvg::Options::default()).unwrap();
            check_node_filter_cost(tree.node_by_id("glyph").unwrap(), ts, u64::MAX / 2, 100, 10).unwrap()
        };
        let plain = cost("scale(1)", Transform::default());
        assert!(plain > 0);
        assert_eq!(cost("scale(0.1)", Transform::default()), plain);
        assert_eq!(cost("scale(4)", Transform::default()), plain);
        assert!(cost("scale(1)", Transform::from_scale(2.0, 2.0)) > plain);
    }

    #[test]
    fn only_an_exhausted_visit_budget_is_too_complex() {
        let tree = usvg::Tree::from_str(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="256" height="256">
              <defs><filter id="soft" filterUnits="userSpaceOnUse" x="0" y="0" width="256" height="256">
                <feFlood/><feMorphology operator="dilate" radius="20"/>
              </filter></defs>
              <g id="empty" filter="url(#soft)"/>
              <g id="full" filter="url(#soft)"><rect width="30" height="30"/></g>
            </svg>"#,
            &usvg::Options::default(),
        )
        .unwrap();
        let ts = Transform::default();
        let empty = tree.node_by_id("empty").unwrap();
        let full = tree.node_by_id("full").unwrap();
        let costly = check_node_filter_cost(empty, ts, 0, 1, 10).unwrap_err();
        assert!(!costly.complex);
        assert_eq!(costly, check_node_filter_cost(empty, ts, 0, 2, 10).unwrap_err());
        for visits in [0, 1] {
            let refused = check_node_filter_cost(full, ts, u64::MAX, visits, 10).unwrap_err();
            assert!(refused.complex);
            assert_ne!(refused.message, costly.message);
        }
    }

    #[test]
    fn accepted_filter_work_can_be_debited_across_draws() {
        let tree = usvg::Tree::from_str(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="256" height="256">
              <defs><filter id="soft" filterUnits="userSpaceOnUse" x="0" y="0" width="256" height="256">
                <feMorphology operator="dilate" radius="20"/>
              </filter></defs>
              <rect width="256" height="256" filter="url(#soft)"/>
            </svg>"#,
            &usvg::Options::default(),
        )
        .unwrap();
        let ts = Transform::default();
        let visits = 100;
        let depth = 10;
        let once = filter_work(&tree, ts, u64::MAX / 2, visits, depth).unwrap();
        assert!(once > 0);
        let mut remaining = 2 * once - 1;
        remaining -= filter_work(&tree, ts, remaining, visits, depth).unwrap();
        assert!(filter_work(&tree, ts, remaining, visits, depth).is_err());
        assert!(check_filter_cost(&tree, ts, remaining, visits, depth).is_err());
        assert!(check_filter_cost(&tree, ts, once, visits, depth).is_ok());
    }
}

#[cfg(all(test, feature = "draw"))]
mod filter_region_tests {
    use super::*;

    /// An attribute of a primitive's subregion is read in the primitive units, and a missing one has the value of the
    /// filter region.
    #[test]
    fn a_missing_part_of_a_subregion_comes_from_the_filter_region() {
        // The object's box is 20, 40, 40, 20, and the filter region 10, 35, 60, 30.
        for (units, attributes, expected) in [
            ("objectBoundingBox", "", [10.0, 35.0, 60.0, 30.0]),
            ("objectBoundingBox", r#"x="0" y="0" width="1" height="1""#, [20.0, 40.0, 40.0, 20.0]),
            ("objectBoundingBox", r#"x="0.5""#, [40.0, 35.0, 60.0, 30.0]),
            ("userSpaceOnUse", "", [10.0, 35.0, 60.0, 30.0]),
            ("userSpaceOnUse", r#"y="45" width="5""#, [10.0, 45.0, 5.0, 30.0]),
        ] {
            for primitive in ["feFlood", "feGaussianBlur"] {
                let svg = format!(
                    r#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100">
                      <filter id="f" primitiveUnits="{units}" x="-0.25" y="-0.25" width="1.5" height="1.5"><{primitive} {attributes}/></filter>
                      <rect x="20" y="40" width="40" height="20" filter="url(#f)"/>
                    </svg>"#
                );
                let tree = usvg::Tree::from_str(&svg, &usvg::Options::default()).unwrap();
                let rect = tree.filters()[0].primitives()[0].rect();
                assert_eq!([rect.x(), rect.y(), rect.width(), rect.height()], expected, "{primitive} {units} {attributes}");
            }
        }
    }

    /// A shadow in box units is cut at the object's box only when its `feFlood` asks for that, on each object that has
    /// the filter.
    #[test]
    fn a_box_unit_shadow_is_drawn_outside_the_box_unless_its_flood_is_cut() {
        for (flood, outside) in [("", 255), (r#"x="0" y="0" width="1" height="1""#, 0)] {
            let svg = format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" width="140" height="80">
                  <filter id="shadow" primitiveUnits="objectBoundingBox">
                    <feOffset in="SourceAlpha" dx="0.1" dy="0.1" result="offset"/>
                    <feFlood flood-color="red" {flood}/>
                    <feComposite in2="offset" operator="in" result="shadow"/>
                    <feMerge><feMergeNode in="shadow"/><feMergeNode in="SourceGraphic"/></feMerge>
                  </filter>
                  <rect x="20" y="20" width="40" height="40" filter="url(#shadow)"/>
                  <rect x="80" y="20" width="40" height="40" filter="url(#shadow)"/>
                </svg>"#
            );
            let tree = usvg::Tree::from_str(&svg, &usvg::Options::default()).unwrap();
            let drawn = render(&tree, Transform::default(), 140, 80, 0, 1 << 30).unwrap();
            // The shadow is 4 to the right of and below the box, inside the filter region.
            for right in [60, 120] {
                let shadow = drawn.pixel(right + 2, 50).unwrap();
                assert_eq!((shadow.red(), shadow.alpha()), (outside, outside), "{flood} at {right}");
                assert_eq!(drawn.pixel(right - 20, 40).unwrap().alpha(), 255, "{flood} at {right}");
            }
        }
    }

    /// The alpha at `points` of a rectangle that fills a drawing of 100 by 100 and has a filter of `primitives`. `None`
    /// when it cannot be drawn.
    fn alphas<const N: usize>(primitives: &str, points: [(u32, u32); N]) -> Option<[u8; N]> {
        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100">
              <filter id="f" x="0" y="0" width="1" height="1">{primitives}</filter>
              <rect width="100" height="100" filter="url(#f)"/>
            </svg>"#
        );
        let tree = usvg::Tree::from_str(&svg, &usvg::Options::default()).ok()?;
        let drawn = render(&tree, Transform::default(), 100, 100, 0, 1 << 30).ok()?;
        let mut alphas = [0; N];
        for (alpha, (x, y)) in alphas.iter_mut().zip(points) {
            *alpha = drawn.pixel(x, y)?.alpha();
        }
        Some(alphas)
    }

    /// A blur of a flood is cut at the edges of the flood, unless it has a subregion of its own.
    #[test]
    fn a_primitive_is_cut_at_the_subregion_of_its_input() {
        let flood = r#"<feFlood x="40" y="40" width="20" height="20"/>"#;
        // Next to an edge of the flood, on its outer and on its inner side.
        let points = [(62, 50), (57, 50)];
        let [outside, inside] = alphas(&format!(r#"{flood}<feGaussianBlur stdDeviation="4"/>"#), points).unwrap();
        assert_eq!(outside, 0);
        assert!(inside > 0);
        let whole = r#"x="0" y="0" width="100" height="100""#;
        let [outside, inside] = alphas(&format!(r#"{flood}<feGaussianBlur stdDeviation="4" {whole}/>"#), points).unwrap();
        assert!(0 < outside && outside < inside);
    }

    /// A filter region or a subregion that resvg cannot round is refused. The union of two that reach far to opposite
    /// sides is drawn.
    #[test]
    fn a_filter_that_reaches_too_far_is_refused() {
        let flood = |x: f32, width: f32| format!(r#"<feFlood x="{x}" y="0" width="{width}" height="9"/>"#);
        for (region, primitives, drawn) in [
            (100.0, flood(0.0, 3e9), false),
            (3e9, flood(0.0, 9.0), false),
            (100.0, flood(-5e8, 1024.0) + r#"<feFlood x="5e8" y="0" width="1024" height="9"/><feBlend in2="result1"/>"#, true),
        ] {
            let svg = format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100">
                  <filter id="f" filterUnits="userSpaceOnUse" x="0" y="0" width="{region}" height="100">{primitives}</filter>
                  <rect width="100" height="100" filter="url(#f)"/>
                </svg>"#
            );
            let tree = usvg::Tree::from_str(&svg, &usvg::Options::default()).unwrap();
            let result = render(&tree, Transform::default(), 100, 100, 0, 1 << 30);
            if drawn {
                let rect = tree.filters()[0].primitives().last().unwrap().rect();
                assert!((rect.width() - (1e9 + 1024.0)).abs() <= 64.0, "{rect:?}");
                assert!(result.is_ok(), "{primitives}: {result:?}");
            } else {
                assert_eq!(result.unwrap_err().message, format!("a filter reaches too far from the origin (limit {MAX_REACH})"), "{primitives}");
            }
        }
    }

    /// Two groups share a mask whose content has a filter, and one of them is moved too far away for it. Also a third
    /// group, far enough from the first, is checked at its own place. At the farthest place the filter has no
    /// area, because rounding takes its width.
    #[test]
    fn a_filter_in_a_shared_mask_is_checked_at_each_place() {
        let (far, farthest) = (600_000_000_u64, 4_000_000_000);
        for (places, drawn) in [
            ([0, far, 0], false),
            ([far, 0, 0], false),
            ([0, 0, far], false),
            ([farthest, far, 0], false),
            ([farthest, 0, 10], true),
            ([0, 10, 20], true),
        ] {
            let groups: String =
                places.iter().map(|x| format!(r#"<g transform="translate({x} 0)"><rect width="1000" height="100" mask="url(#m)"/></g>"#)).collect();
            let svg = format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100">
                  <filter id="f" filterUnits="userSpaceOnUse" x="0" y="0" width="100" height="100"><feFlood/></filter>
                  <mask id="m" maskUnits="userSpaceOnUse" x="0" y="0" width="100" height="100">
                    <rect width="100" height="100" filter="url(#f)"/>
                  </mask>{groups}
                </svg>"#
            );
            let tree = usvg::Tree::from_str(&svg, &usvg::Options::default()).unwrap();
            let refusal = render(&tree, Transform::default(), 100, 100, 0, 1 << 30).err().map(|refusal| refusal.message);
            let too_far = format!("a filter reaches too far from the origin (limit {MAX_REACH})");
            assert_eq!(refusal, (!drawn).then_some(too_far), "{places:?}");
        }
    }

    /// A primitive with a zero or negative width draws nothing, and those after it are drawn.
    #[test]
    fn a_primitive_without_an_area_does_not_end_the_filter() {
        for width in ["0", "-5"] {
            let none = format!(r#"<feFlood width="{width}" result="none"/>"#);
            assert_eq!(alphas(&none, [(50, 50)]), Some([0]), "{width}");
            let merge = r#"<feMerge><feMergeNode in="none"/><feMergeNode in="SourceGraphic"/></feMerge>"#;
            assert_eq!(alphas(&format!("{none}{merge}"), [(50, 50)]), Some([255]), "{width}");
        }
    }

    /// A flood after a tile of an offscreen result is still drawn.
    #[test]
    fn a_tile_of_an_offscreen_result_does_not_end_the_filter() {
        let offscreen = r#"<feFlood x="110" y="40" width="10" height="20"/>"#;
        let visible = r#"<feFlood x="40" y="40" width="20" height="20"/>"#;
        for blur in ["", r#"<feGaussianBlur stdDeviation="2"/>"#] {
            let primitives = format!("{offscreen}{blur}<feTile/>{visible}");
            assert_eq!(alphas(&primitives, [(50, 50), (20, 20)]), Some([255, 0]));
        }
    }
}
