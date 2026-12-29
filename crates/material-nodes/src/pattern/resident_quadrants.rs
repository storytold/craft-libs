use craft_material_document::{PatternGraph, PatternNodeKind, Value};

use super::{
    raster, shape,
    tile_runs::{TileCopies, UNIT_WINDOW},
};
use crate::{
    CookContext,
    function::{flush_subnormal, pixel_sin_cos, uniform_sin_cos_turns},
};

/// Raster constants for a quadrant tree or repeated leaf composited in traversal order. A device draws it from the
/// records of the traversal without reading them back.
pub struct ResidentQuadrants<'a> {
    /// A switch adds routing visits and can suppress draws, so the root count cannot size the dispatch.
    pub switched_iterations: bool,
    /// One repeated bitmap leaf, its source precision and whether sampling is restricted to the base level.
    pub bitmap: Option<(crate::atomic::MaterialInput<'a>, craft_material_document::OutputFormat, bool)>,
    /// The image size in pixels.
    pub size: [u32; 2],
    /// The gray level under the stamps without a background image.
    pub background: f32,
    /// Full-size grayscale input already in the accumulator's sampling grid.
    pub background_image: Option<crate::atomic::MaterialInput<'a>>,
    /// Whether the stamps repeat along x and y.
    pub tiling: [bool; 2],
    /// Common render and tiling region in pattern coordinates
    pub window: [f32; 4],
    /// The `blendingmode` of every stamp: 0 to 2.
    pub blend: u32,
    /// The shape of every stamp: 2 to 16, or 256 plus the slot of `bitmap`.
    pub pattern: u32,
    /// The `patternsuppl` of every stamp.
    pub variation: f32,
    /// The value that the shape derives from `variation`, such as its wave cycles or inverse width.
    pub extra: f32,
    /// The order in which the copies of a deep tree draw.
    pub copy_order: CopyOrder,
    /// Inverse root-child or grandchild permutation, four byte-sized ranks per word.
    pub shallow_order: [u32; 4],
    /// The most pixels that all stamps together may cover.
    pub sample_limit: u64,
    /// The most copies that all stamps together may draw.
    pub copy_limit: u64,
    /// Bounds sine and cosine for computed geometry, depth opacity and turns, indexed by depth.
    pub levels: Vec<[f32; 4]>,
    /// Pixel sine and cosine, then the bounds sine and cosine for literal geometry.
    pub axes: [[f32; 4]; 11],
}

impl ResidentQuadrants<'_> {
    /// Aligned projections require power-of-two dimensions and complete raster workgroups.
    pub fn supports_size(size: [u32; 2]) -> bool {
        // An 8K square still fits the u32 sample counter at the rasterizer's scaled work limit
        const MAX_SIDE: u32 = 8192;
        size.into_iter().all(|side| side.is_power_of_two() && (super::TILE_SIDE..=MAX_SIDE).contains(&side))
    }

    /// Parent endpoints, run ordering and batch capacities shared with the host planner.
    pub fn submission_plans() -> [[[u32; 4]; 37]; 2] {
        TileCopies::submission_plans()
    }

    /// The plans of [`CopyOrder::Deep`], in the layout of [`Self::submission_plans`].
    pub fn deep_submission_plans() -> Vec<[u32; 4]> {
        TileCopies::deep_submission_plans()
    }
}

/// The order in which the copies of a tree draw. Values match the submission layouts consumed by the count and rank passes.
#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum CopyOrder {
    /// The order of the visits.
    Traversal,
    /// The last two of eight levels draw.
    Terminal,
    /// Every level from the second of eight draws.
    Sparse,
    /// The last two of eight levels draw, and the level before the last has two children.
    Paired,
    /// The last three of nine levels draw.
    Deep,
}

pub(super) fn copy_order(graph: &PatternGraph, depth: u32) -> CopyOrder {
    if !matches!(depth, 8 | 9) {
        return CopyOrder::Traversal;
    }

    let mut draws = 0u32;
    let mut next = graph.root;
    let mut paired = false;
    for level in 0..=depth {
        let Some(node) = graph.nodes.iter().find(|node| Some(node.id) == next) else { return CopyOrder::Traversal };
        let literal = |name| node.parameters.get(name).map_or(Some(0), Value::as_i32);
        match literal("patterntype") {
            Some(0) => {}
            Some(2..=16) if literal("blendingmode") == Some(0) => draws |= 1 << level,
            _ => return CopyOrder::Traversal,
        }
        if level == 7 {
            paired = node.children.iter().flatten().count() == 2;
        }
        next = node.children.iter().flatten().next().copied();
    }
    if depth == 9 {
        return if draws == 0b11_1000_0000 { CopyOrder::Deep } else { CopyOrder::Traversal };
    }

    match draws {
        0b1_1000_0000 if paired => CopyOrder::Paired,
        0b1_1000_0000 => CopyOrder::Terminal,
        0b1_1111_1100 => CopyOrder::Sparse,
        _ => CopyOrder::Traversal,
    }
}

// Small irregular trees use the serial GPU traversal. Validate one definition per
// (node, depth) even when several paths reference it, without expanding visits.
fn drawing_levels(graph: &PatternGraph, depth: u32) -> Option<Vec<(u32, &craft_material_document::PatternNode)>> {
    let by_id: std::collections::BTreeMap<_, _> = graph.nodes.iter().map(|n| (n.id, n)).collect();
    let mut pending = vec![(0, graph.root?)];
    let mut visited = std::collections::BTreeSet::new();
    let mut result = Vec::new();
    while let Some((level, id)) = pending.pop() {
        if !visited.insert((level, id)) {
            continue;
        }
        let node = *by_id.get(&id)?;
        // An iteration or switch before the first quadrant keeps the same
        // spatial depth. The serial traversal retains its local variables
        if level == 0 && matches!(node.kind, PatternNodeKind::Iterate | PatternNodeKind::Switch) {
            pending.extend(node.children.iter().flatten().map(|&child| (level, child)));
            continue;
        }

        if level > depth || node.kind != PatternNodeKind::Quadrant {
            return None;
        }
        result.push((level, node));
        pending.extend(node.children.iter().flatten().map(|&child| (level + 1, child)));
    }
    Some(result)
}

/// The constants of a tree that the device draws without records, or `None` for one that needs them.
#[allow(clippy::cognitive_complexity, reason = "one check for each unsupported tree, moved as is from MaterialCraft")]
pub(super) fn parameters(context: &CookContext<'_>, graph: &PatternGraph, depth: u32, parallel: bool) -> Option<ResidentQuadrants<'static>> {
    const MAX_TREE_DEPTH: u32 = 10;

    let size = [context.w, context.h];
    if !(1..=MAX_TREE_DEPTH).contains(&depth)
        || !ResidentQuadrants::supports_size(size)
        || context.b("color_mode")
        || context.b("cull_outside")
        || context.inputs.iter().any(Option::is_some)
        || context.v4("render_region") != context.v4("tiling_region")
    {
        return None;
    }

    let [red, green, blue, _] = context.v4("background");
    let background = flush_subnormal((red + green + blue) / 3.0);
    let opacity = context.value("opacity")?.as_f32()?;
    if !background.is_finite() || !opacity.is_finite() {
        return None;
    }

    let mut drawing = None;
    let mut draws = 0u32;
    let mut full_leaves = true;
    let mut levels = [[0.0; 4]; 11];
    let mut axes = [[0.0; 4]; 11];
    for (level, node) in drawing_levels(graph, depth)? {
        if depth == 7 && level == 6 {
            full_leaves &= node.children.iter().flatten().count() == 4;
        }
        let literal = |name| node.parameters.get(name).map_or(Some(0), Value::as_i32);
        let pattern = literal("patterntype")?;
        if pattern == 0 {
            continue;
        }

        let mode = literal("blendingmode")?;
        let scalar = |name| node.parameters.get(name).map_or(Some(0.0), Value::as_f32);
        let variation = if pattern == 11 { 0.0 } else { scalar("patternsuppl")? };
        // Larger extents can exceed the bounded pool of periodic copies
        let widths = raster::MIN_STAMP_SIZE..=10.0;
        match node.parameters.get("patternsize") {
            Some(Value::Float2(size)) if size.iter().all(|side| widths.contains(side)) => {}
            Some(Value::Function(_)) | None => {}
            _ => return None,
        }

        let key = (pattern, mode, variation.to_bits());
        if level == 0 || !(2..=16).contains(&pattern) || !variation.is_finite() || !(0..=2).contains(&mode) || *drawing.get_or_insert(key) != key {
            return None;
        }

        let i = level as usize;
        let (geometry, rotation) = frame(node.parameters.get("patternrotation"))?;
        if draws & (1 << level) != 0 && (levels[i] != geometry || axes[i] != rotation) {
            return None;
        }
        draws |= 1 << level;
        levels[i] = geometry;
        axes[i] = rotation;
    }

    // A four-way root rules out a fork and maximum blends never reorder.
    // For additive trees the first depth-nine visit rules out both mixed and underfilled runs at depth ten.
    let (pattern, mode, bits) = drawing?;
    let routed = graph.nodes.iter().find(|node| Some(node.id) == graph.root)?.kind != PatternNodeKind::Quadrant;
    // A repeated additive tree may need a different submission order
    if routed && (mode == 0 || depth >= 6) {
        return None;
    }

    // A power-of-two window keeps pixel projection and period shifts exact.
    // Other layouts use unit-window permutations for their copy ranks
    let window = context.v4("render_region");
    if window != UNIT_WINDOW {
        let span = window[1] - window[0];
        let start = (1.0 - span) * 0.5;
        if !routed || !matches!(span, 2.0 | 4.0 | 8.0 | 16.0) || window != [start, start + span, start, start + span] {
            return None;
        }
    }

    // A nonuniform child layout cannot use the complete tree's permutations.
    if !parallel && depth >= 6 && mode == 0 {
        return None;
    }
    let copy_order = if parallel { copy_order(graph, depth) } else { CopyOrder::Traversal };
    let [x, y] = context.tiling_axes();
    if copy_order == CopyOrder::Deep && (!x || draws != 0b11_1000_0000) {
        return None;
    }
    if copy_order == CopyOrder::Sparse && x != y {
        return None;
    }
    let variation = f32::from_bits(bits);
    let extra = if pattern == 11 { shape::wave_cycles(variation) } else { shape::inverse_width(pattern, variation) };
    // Early draws rule out the terminal and mixed-depth permutations. A full
    // depth-eight tree starting at level two can still use sparse copy ordering.
    let first = draws.trailing_zeros();
    let sequential = match depth {
        8 => false,
        9 => first < 7,
        _ => true,
    };
    // A hard half-bell needs exact positive-u spans from the general rasterizer.
    if mode == 0 && !sequential && copy_order == CopyOrder::Traversal || !extra.is_finite() || pattern == 12 && extra == 0.0 {
        return None;
    }

    let mut shallow_order = [0; 4];
    if parallel && depth == 6 {
        // The root's four children are submitted in reverse order.
        shallow_order[0] = u32::from_le_bytes([3, 2, 1, 0]);
    } else if depth == 7 && mode == 0 && (draws == 0b1000_0000 || (full_leaves && draws == 0b1100_0000)) {
        // SevenLevelRuns reorders a partial last level only when the parents do not draw.
        for (rank, child) in super::evaluation::SEVEN_LEVEL_RUN_ORDER.into_iter().enumerate() {
            shallow_order[child / 4] |= (rank as u32) << (8 * (child % 4));
        }
    }

    let weights = raster::depth_opacities(raster::roughness(context), depth, opacity).ok()?;
    let mut levels = levels[..weights.len()].to_vec();
    for (weight, level) in weights.into_iter().zip(&mut levels) {
        if !weight.is_finite() {
            return None;
        }
        level[2] = flush_subnormal(weight);
    }

    let (sample_limit, copy_limit) = raster::limits(size[0], size[1]);
    Some(ResidentQuadrants {
        switched_iterations: routed,
        bitmap: None,
        background_image: None,
        size,
        background,
        tiling: context.tiling_axes(),
        window,
        blend: mode as u32,
        pattern: pattern as u32,
        variation,
        extra,
        axes,
        copy_order,
        shallow_order,
        sample_limit,
        copy_limit,
        levels,
    })
}

pub(super) fn frame(turns: Option<&Value>) -> Option<([f32; 4], [f32; 4])> {
    let rotation = match turns {
        Some(Value::Function(_)) => return Some(([0.0, 0.0, 0.0, f32::INFINITY], [0.0; 4])),
        Some(value) => value.as_f32()?,
        None => 0.0,
    };
    let angle = rotation * std::f32::consts::TAU;
    if !angle.is_finite() {
        return None;
    }
    // Footprint uses pixel phase for sampling but folds literal bounds at double precision
    let (sine, cosine) = if rotation == 0.0 { (0.0, 1.0) } else { pixel_sin_cos(angle) };
    let bounds = if rotation == 0.0 { (0.0, 1.0) } else { uniform_sin_cos_turns(rotation) };
    let literal = if (rotation * 4.0).fract() == 0.0 {
        bounds
    } else {
        let (s, c) = f64::from(angle).sin_cos();
        (s as f32, c as f32)
    };
    Some(([bounds.0, bounds.1, 0.0, rotation], [sine, cosine, literal.0, literal.1]))
}
