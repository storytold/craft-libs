mod draw_order;

use craft_material_document::{PatternNode, PatternNodeKind, Value, ValueType};
use draw_order::DrawOrder;
use std::collections::{BTreeMap, BTreeSet};

use super::conditional_tint::{ConditionalStamps, ConditionalTint, DrawingExpressions};
use super::mixed_depth_runs::MixedDepthRuns;
use super::stamp_cache::{self, StampCache, Storage};
use super::{
    catalog, footprint::SampleGrid, gpu_traversal::TraversalOptions, pattern_inputs::PatternInputs, pattern_stamp::PatternStamp,
    pattern_visit::PatternVisit, raster, variables::PatternVariables,
};
use crate::function::{EvaluationContext, EvaluationState, Program, ValueImageSampler, compile_with_literal_inputs};
use crate::random::FunctionRandom;
use crate::{
    CookContext, CookResult,
    atomic::{BlurExecution, BlurExecutor, ComputedImage, MaterialImage, accumulate_execution},
};
use craft_material_document::OutputFormat;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

// Allow several passes over a 512-by-512 quadtree of 349,525 visits
const MAX_VISITS: usize = 1_048_576;

// A parent shares its allowance with up to four terminal draws
const PROPERTY_EVALUATIONS_PER_VISIT: usize = 5;
const MAX_STAMPS_PER_CHUNK: usize = 4_096;

// Raster pattern codes reserve the lower range for analytic shapes and the image selector
const FIRST_IMAGE_PATTERN: i32 = 256;

// The drawing order of the grandchildren in a regular seven-level tree
pub(super) const SEVEN_LEVEL_RUN_ORDER: [usize; 16] = [12, 13, 8, 9, 14, 0, 1, 15, 2, 11, 6, 7, 10, 3, 4, 5];

#[derive(Clone, Copy, PartialEq, Eq)]
enum QuadrantChildren {
    None,
    AllTerminal,
    Other,
}

type PatternNodes<'a> = BTreeMap<u32, (&'a PatternNode, bool, QuadrantChildren)>;
pub(super) type PropertyPrograms<'a> = BTreeMap<(u32, &'a str), (Program, BTreeMap<String, ValueType>)>;

fn reusable_properties(
    node: &PatternNode,
    children: QuadrantChildren,
    programs: &PropertyPrograms,
    assigned: &BTreeSet<&str>,
    grayscale: bool,
    groups: &mut stamp_cache::BranchGroups,
) -> Option<Storage> {
    if node.kind != PatternNodeKind::Quadrant {
        return None;
    }
    let shape = node.parameters.get("patterntype")?.as_i32()?;
    let image = image_pattern(shape);
    if !(2..=18).contains(&shape) && !(grayscale && image) {
        return None;
    }
    let mut computed = false;
    let mut placement = grayscale && (2..=16).contains(&shape);
    let mut geometry = placement;
    let mut branch_tint = placement && programs.contains_key(&(node.id, "branchoffset"));
    let definition = catalog::definition(node.kind)?;
    for name in definition.params.iter().map(|p| p.id).filter(|name| uses_property(node.kind, name, shape)) {
        if let Some((program, _)) = programs.get(&(node.id, name)) {
            // A fixed-image entry stores the branch offset, size and grayscale tint.
            // Every other field, including the selected slot, must be constant for this leaf.
            if image && !matches!(name, "branchoffset" | "patternsize" | "opacity") {
                return None;
            }
            if matches!(name, "patterntype" | "randomseed" | "randominherited") || !stamp_cache::reusable(program, assigned) {
                return None;
            }
            placement &= matches!(name, "frameoffset" | "patternrotation" | "opacity");
            geometry &= matches!(name, "branchoffset" | "frameoffset" | "patternsize" | "patternrotation" | "opacity");
            branch_tint = branch_tint && matches!(name, "branchoffset" | "opacity") && stamp_cache::independent_of_depth(program);
            computed = true;
        }
    }
    if branch_tint && let Some(storage) = groups.storage(node) {
        return Some(storage);
    }
    if !computed || children == QuadrantChildren::Other || (children == QuadrantChildren::AllTerminal && !placement && !geometry) {
        return None;
    }
    Some(if image {
        Storage::FixedImage
    } else if placement {
        Storage::Placement
    } else if geometry {
        Storage::Geometry { terminal: children == QuadrantChildren::None }
    } else {
        Storage::Full
    })
}

fn conditional_tint<'a>(node: &PatternNode, programs: &'a PropertyPrograms, assigned: &BTreeSet<&str>) -> Option<ConditionalTint<'a>> {
    if node.kind != PatternNodeKind::Quadrant {
        return None;
    }
    let shape @ 2..=16 = node.parameters.get("patterntype")?.as_i32()? else { return None };
    let (program, names) = programs.get(&(node.id, "opacity"))?;
    let tint = ConditionalTint::identify(program, assigned)?;
    let (frame, _) = programs.get(&(node.id, "frameoffset"))?;
    if names.len() != 1 || names.get(tint.offset) != Some(&ValueType::Float2) || frame.input_identifier() != Some(tint.offset) {
        return None;
    }
    let fields = &catalog::definition(node.kind)?.params;
    let fixed = fields.iter().filter(|field| uses_property(node.kind, field.id, shape)).all(|field| {
        matches!(field.id, "opacity" | "frameoffset")
            || programs.get(&(node.id, field.id)).is_none_or(|(program, _)| {
                matches!(field.id, "branchoffset" | "patternrotation" | "patternsize") && stamp_cache::reusable(program, assigned)
            })
    });
    fixed.then_some(tint)
}

struct TerminalSiblings {
    stack: usize,
    discarded: bool,
}

// Analytic shapes have a fixed raster order. Bitmap slots instead acquire ranks on first use
fn deep_draw_shapes(root: Option<u32>, nodes: &PatternNodes) -> Option<(i32, i32)> {
    let mut pending: Vec<_> = root.into_iter().map(|id| (id, 0_u8)).collect();
    let mut seen = BTreeSet::new();
    let mut order = None;
    let mut first = i32::MAX;
    let mut last = i32::MIN;
    while let Some((id, depth)) = pending.pop() {
        if !seen.insert((id, depth)) {
            continue;
        }

        let &(node, _, _) = nodes.get(&id)?;
        let quadrant = node.kind == PatternNodeKind::Quadrant;
        if quadrant {
            let literal = |name: &str| node.parameters.get(name).map_or(Some(0), Value::as_i32);
            let shape = literal("patterntype")?;
            if shape != 0 {
                // A drawing first-level quadrant can require reordering across outer iterations
                let Some(blend @ 0..=2) = literal("blendingmode") else { return None };
                let (pattern, filter) = if image_pattern(shape) {
                    let slot = fixed_image_slot(shape, literal("imageindex")?)?;
                    let Some(filter @ 0..=2) = literal("imagefiltering") else { return None };
                    if slot >= crate::MAX_IMAGE_INPUTS as i32 {
                        return None;
                    }

                    (FIRST_IMAGE_PATTERN + slot, filter)
                } else if (2..=16).contains(&shape) {
                    (shape, 0)
                } else {
                    return None;
                };

                first = first.min(pattern);
                last = last.max(pattern);
                let rank = (filter, blend != 0);
                if depth < 2 || (last >= FIRST_IMAGE_PATTERN && first != last) || *order.get_or_insert(rank) != rank {
                    return None;
                }
            }
        }
        let child_depth = (depth + u8::from(quadrant)).min(2);
        pending.extend(node.children.iter().flatten().map(|&child| (child, child_depth)));
    }
    order.map(|_| (first, last))
}

/// Whether the property `name` of a pattern node selects how a quadrant draws, rather than where or in which color.
pub fn quadrant_mode(kind: PatternNodeKind, name: &str) -> bool {
    kind == PatternNodeKind::Quadrant && matches!(name, "patterntype" | "blendingmode" | "imagefiltering" | "imagepremul" | "randominherited")
}

/// Whether a Quadrant with pattern type `pattern` draws an image input, so its image settings apply.
pub fn image_pattern(pattern: i32) -> bool {
    pattern == 1 || (FIRST_IMAGE_PATTERN..FIRST_IMAGE_PATTERN + crate::MAX_IMAGE_INPUTS as i32).contains(&pattern)
}

/// The image slot that a Quadrant with the literal `patterntype` and `imageindex` draws, or `None` for a negative index.
pub fn fixed_image_slot(pattern: i32, requested: i32) -> Option<i32> {
    // A zero selector keeps the packed slot or defaults to the first image
    (requested >= 0).then_some(if requested == 0 { pattern.max(FIRST_IMAGE_PATTERN) - FIRST_IMAGE_PATTERN } else { requested })
}

fn property_value<T>(name: &str, value: Option<&Value>, convert: impl FnOnce(&Value) -> Option<T>, default: T) -> Result<T, String> {
    match value {
        Some(value) => convert(value).ok_or_else(|| format!("pattern property {name} cannot use {}", value.type_name())),
        None => Ok(default),
    }
}

fn uses_property(kind: PatternNodeKind, name: &str, pattern: i32) -> bool {
    match name {
        "randomseed" | "randominherited" | "patterntype" | "branchoffset" => true,
        "imageindex" | "imagefiltering" | "imagepremul" => image_pattern(pattern),
        _ => kind != PatternNodeKind::Quadrant || pattern != 0,
    }
}

fn has_bound_draw(
    root: Option<u32>,
    nodes: &PatternNodes,
    programs: &PropertyPrograms,
    context: &CookContext,
    modes: &BTreeMap<String, Value>,
    sample: &ValueImageSampler,
) -> bool {
    let shadowing_locals: BTreeSet<_> = programs
        .iter()
        .filter(|&(&(id, field), _)| nodes.get(&id).is_some_and(|(node, _, _)| !quadrant_mode(node.kind, field)))
        .flat_map(|(_, (_, locals))| locals.keys().map(String::as_str))
        .collect();
    // Both connected alternatives contribute, even when a switch or zero iteration skips one during traversal.
    let mut pending: Vec<_> = root.into_iter().collect();
    let mut seen = BTreeSet::new();
    let mut state = EvaluationState::default();
    while let Some(id) = pending.pop() {
        if !seen.insert(id) {
            continue;
        }
        let Some(&(node, _, _)) = nodes.get(&id) else { continue };
        pending.extend(node.children.iter().flatten().copied());
        let Some(definition) = catalog::definition(node.kind) else { continue };
        let mut pattern = None;
        for field in &definition.params {
            if field.id == "randominherited"
                || quadrant_mode(node.kind, field.id)
                || !programs
                    .get(&(id, field.id))
                    .is_some_and(|(program, locals)| program.reads_bound_input(|name| !locals.contains_key(name) && context.vars.contains_key(name)))
            {
                continue;
            }
            if uses_property(node.kind, field.id, 0) {
                return true;
            }
            let shape = pattern.get_or_insert_with(|| {
                if let Some((program, _)) = programs.get(&(id, "patterntype")) {
                    // An active local can hide a published binding from the shape program.
                    if program.reads_bound_input(|name| modes.contains_key(name) && shadowing_locals.contains(name)) {
                        return None;
                    }
                    let evaluation = EvaluationContext {
                        image_formats: context.input_formats.get(1..).unwrap_or(&[]),
                        scope: crate::function::FunctionScope::FxMap,
                        position: [0.0; 2],
                        size: [context.w as f32, context.h as f32],
                        images: context.inputs.get(1..).unwrap_or(&[]),
                        tile: context.tile,
                        variables: modes,
                    };
                    let start = FunctionRandom::image(context.seed);
                    let mut random = start;
                    let shape = program.evaluate_pattern(&evaluation, &mut state, &mut random, sample).ok().and_then(|v| v.as_i32());

                    // A random shape differs from visit to visit, because each visit has its own seed
                    shape.filter(|_| random == start)
                } else {
                    Some(node.parameters.get("patterntype").and_then(Value::as_i32).unwrap_or(0))
                }
            });

            // A failed probe cannot rule out a draw that reads this property
            if shape.is_none_or(|shape| uses_property(node.kind, field.id, shape)) {
                return true;
            }
        }
    }
    false
}

fn has_uniform_quadrant_leaves(root: u32, depth: u32, nodes: &PatternNodes) -> bool {
    let mut level = BTreeSet::from([root]);
    for current in 0..=depth {
        let mut next = BTreeSet::new();
        for id in level {
            let Some(&(node, _, children)) = nodes.get(&id) else { return false };
            if node.kind != PatternNodeKind::Quadrant || (children == QuadrantChildren::None) != (current == depth) {
                return false;
            }
            next.extend(node.children.iter().flatten().copied());
        }
        level = next;
    }
    true
}

#[derive(Default)]
struct SevenLevelRuns {
    seen_root: bool,
    starts: [usize; 17],
    grandchildren: usize,
    child_counts: [Option<usize>; 2],
    parents_drawn: usize,
    leaves_drawn: usize,
}

impl SevenLevelRuns {
    fn visit(&mut self, node: &PatternNode, depth: u32, retained: usize) -> bool {
        if node.kind != PatternNodeKind::Quadrant {
            return true;
        }
        if depth == 0 {
            // A second quadrant tree interleaves its draws with the first tree's grandchildren.
            if self.seen_root {
                return false;
            }
            self.seen_root = true;
        }
        if depth == 2 {
            let Some(start) = self.starts.get_mut(self.grandchildren) else { return false };
            *start = retained;
            self.grandchildren += 1;
        }
        match depth {
            0..=4 => !node.children.contains(&None),
            5 | 6 => {
                let count = node.children.iter().flatten().count();
                count > 0 && *self.child_counts[(depth - 5) as usize].get_or_insert(count) == count
            }
            _ => true,
        }
    }

    fn draw(&mut self, stamp: &PatternStamp) -> bool {
        if stamp.blend != 0 || !(2..=18).contains(&stamp.pattern) {
            return false;
        }
        match stamp.depth {
            6 => self.parents_drawn += 1,
            7 => self.leaves_drawn += 1,
            _ => return false,
        }
        true
    }

    fn finish(mut self, retained: usize) -> Option<[usize; 17]> {
        let [Some(penultimate), Some(terminal)] = self.child_counts else { return None };
        // The first five full subdivisions give 1,024 parents of the penultimate level.
        let leaves = 1024 * penultimate * terminal;
        let known_layout =
            (self.parents_drawn == 0 && (penultimate == 4 || (penultimate == 3 && terminal == 4))) || (self.parents_drawn == 4096 && leaves == 16384);
        if self.grandchildren != SEVEN_LEVEL_RUN_ORDER.len() || self.leaves_drawn != leaves || !known_layout {
            return None;
        }
        self.starts[SEVEN_LEVEL_RUN_ORDER.len()] = retained;
        Some(self.starts)
    }
}

pub(crate) fn cook(context: &CookContext) -> CookResult {
    cook_with_base_level_inputs(context, &[])
}

/// Cook a pattern node on the CPU. `base_level_only` says for each image port, the background first, whether its image
/// has no smaller filter levels. Missing entries are `false`.
pub fn cook_with_base_level_inputs(context: &CookContext, base_level_only: &[bool]) -> CookResult {
    cook_with_bound_properties(context, base_level_only, false)
}

/// [`cook_with_base_level_inputs`] for a node whose own parameters read a graph input when `bound_property` is true.
/// A live input to a drawing property affects reads of a local preceding its first assignment.
pub fn cook_with_bound_properties(context: &CookContext, base_level_only: &[bool], bound_property: bool) -> CookResult {
    cook_with_visit_limit(context, base_level_only, MAX_VISITS, bound_property)
}

/// [`cook_with_bound_properties`] that also returns whether a drawing property read a live input. Pass that on as the
/// `bound_property` of a pattern that uses the image.
pub fn cook_with_image_dependencies(
    context: &CookContext,
    base_level_only: &[bool],
    bound_property: bool,
) -> Result<(craft_texture::Image, bool), String> {
    let (image, bound, _) = cook_with_executor(context, base_level_only, bound_property, OutputFormat::Inherit, None, None, None)?;
    Ok((image.into_host().ok_or("pattern rasterizer returned no host image")?, bound))
}

/// Place the stamps on the CPU and draw them with `executor` when it can. `background` is a device image under the
/// stamps, for a context without one. [`cook_with_material_inputs`] also places the stamps on the device.
///
/// Returns the image, whether a drawing property read a live input, and the work of the device.
pub fn cook_with_executor(
    context: &CookContext,
    base_level_only: &[bool],
    bound_property: bool,
    format: OutputFormat,
    background: Option<&MaterialImage>,
    executor: Option<&dyn BlurExecutor>,
    cancel: Option<&AtomicBool>,
) -> Result<(ComputedImage, bool, Option<BlurExecution>), String> {
    let inputs = PatternInputs { context, base_level_only, background, device_inputs: &[], executor, cancel };
    place_on_cpu(&inputs, bound_property, format)
}

/// Place the stamps on the CPU and draw them on the device. Draw all of them again on the CPU when the device stops
/// halfway and cannot return the stamps that it drew.
fn place_on_cpu(
    inputs: &PatternInputs<'_>,
    bound_property: bool,
    format: OutputFormat,
) -> Result<(ComputedImage, bool, Option<BlurExecution>), String> {
    let result = evaluate(inputs, MAX_VISITS, bound_property, format, false);
    if matches!(&result, Err(error) if error == raster::ACCUMULATOR_LOST) {
        return evaluate(&PatternInputs { executor: None, ..*inputs }, MAX_VISITS, bound_property, format, false);
    }
    result
}

/// Place and draw the stamps on the device of `executor`. The CPU cooks what the device cannot, unless
/// [`BlurExecutor::require_fx_map_gpu`] forbids it. `device_inputs` holds the device images of the ports, for those
/// without an image in the context. The result is that of [`cook_with_executor`].
pub fn cook_with_material_inputs(
    context: &CookContext,
    base_level_only: &[bool],
    bound_property: bool,
    format: OutputFormat,
    device_inputs: &[Option<&MaterialImage>],
    executor: Option<&dyn BlurExecutor>,
    cancel: Option<&AtomicBool>,
) -> Result<(ComputedImage, bool, Option<BlurExecution>), String> {
    let inputs = PatternInputs { context, base_level_only, background: None, device_inputs, executor, cancel };
    if let Some(executor) = executor {
        let result = evaluate(&inputs, MAX_VISITS, bound_property, format, true);
        if result.is_ok() {
            return result;
        }
        inputs.check_cancel()?;
        if executor.require_fx_map_gpu() {
            return result;
        }
    }
    place_on_cpu(&inputs, bound_property, format)
}

pub(super) fn cook_with_visit_limit(context: &CookContext, base_level_only: &[bool], visit_limit: usize, bound_property: bool) -> CookResult {
    let inputs = PatternInputs { context, base_level_only, background: None, device_inputs: &[], executor: None, cancel: None };
    let (image, _, _) = evaluate(&inputs, visit_limit, bound_property, OutputFormat::Inherit, false)?;
    Ok(vec![image.into_host().ok_or("pattern rasterizer returned no host image")?])
}

#[allow(clippy::cognitive_complexity, reason = "the traversal and its work limits, moved as is from MaterialCraft")]
fn evaluate(
    inputs: &PatternInputs<'_>,
    visit_limit: usize,
    bound_property: bool,
    format: OutputFormat,
    device_traversal: bool,
) -> Result<(ComputedImage, bool, Option<BlurExecution>), String> {
    inputs.check_cancel()?;
    let PatternInputs { context, base_level_only, background, device_inputs, executor, cancel } = *inputs;
    let Some(Value::PatternGraph(graph)) = context.params.get("pattern") else {
        return Err("missing pattern graph".into());
    };

    let opacity_depth = graph.validated_depth()?;
    // Nonfinite grayscale opacity participates in the blend.
    let opacity = context.value("opacity").and_then(Value::as_f32).unwrap_or(0.0);
    let roughness = raster::roughness(context);
    let opacities = raster::depth_opacities(roughness, opacity_depth, opacity);
    if !roughness.is_finite() {
        opacities.as_ref().map_err(Clone::clone)?;
    }
    let terminal_nodes: BTreeSet<_> = graph
        .nodes
        .iter()
        .filter(|node| node.kind == PatternNodeKind::Quadrant && node.children.iter().all(Option::is_none))
        .map(|node| node.id)
        .collect();
    let mut nodes = BTreeMap::new();
    let mut functions = BTreeMap::new();
    let mut fixed_switches = BTreeSet::new();
    for node in &graph.nodes {
        inputs.check_cancel()?;
        let mut fixed = node.kind == PatternNodeKind::Switch && node.children.contains(&None);
        let mut literal_geometry = true;
        for (name, value) in &node.parameters {
            if let Value::Function(function) = value {
                inputs.check_cancel()?;
                let program = compile_with_literal_inputs(function, context.seed, context.vars.literal_inputs())?;
                if matches!(name.as_str(), "patternsize" | "patternrotation") {
                    literal_geometry &= program.output_is_literal();
                }
                fixed = fixed && name == "switch" && program.depends_only_on_image_size();
                let mut names = BTreeMap::new();
                super::variables::declarations(&program, &mut names);
                functions.insert((node.id, name.as_str()), (program, names));
            }
        }
        if fixed {
            fixed_switches.insert(node.id);
        }
        let quadrant_children = if terminal_nodes.contains(&node.id) {
            QuadrantChildren::None
        } else if node.kind == PatternNodeKind::Quadrant && node.children.iter().flatten().all(|id| terminal_nodes.contains(id)) {
            QuadrantChildren::AllTerminal
        } else {
            QuadrantChildren::Other
        };
        nodes.insert(node.id, (node, literal_geometry, quadrant_children));
    }
    let grayscale = !context.b("color_mode");
    let assigned = functions.values().flat_map(|(_, names)| names.keys().map(String::as_str)).collect();
    let mut branch_groups = stamp_cache::BranchGroups::default();
    let reusable: BTreeMap<_, _> = nodes
        .values()
        .filter_map(|&(node, _, children)| {
            reusable_properties(node, children, &functions, &assigned, grayscale, &mut branch_groups).map(|storage| (node.id, storage))
        })
        .collect();
    drop(branch_groups);
    let mut stamp_cache = StampCache::default();
    let tint_plans: BTreeMap<_, _> = if grayscale {
        graph.nodes.iter().filter_map(|node| conditional_tint(node, &functions, &assigned).map(|plan| (node.id, plan))).collect()
    } else {
        BTreeMap::new()
    };

    // An empty quadrant can move its children without evaluating drawing fields
    let branch_offsets: BTreeSet<_> = graph
        .nodes
        .iter()
        .filter(|node| {
            node.kind == PatternNodeKind::Quadrant
                && node.parameters.get("patterntype").is_none_or(|v| v.as_i32() == Some(0))
                && functions.contains_key(&(node.id, "branchoffset"))
                && !functions.contains_key(&(node.id, "randomseed"))
                && !functions.contains_key(&(node.id, "randominherited"))
        })
        .map(|node| node.id)
        .collect();
    let mut conditional_stamps = ConditionalStamps::default();
    let mut expressions = DrawingExpressions::default();

    let image_slots: Vec<_> = (0..crate::MAX_IMAGE_INPUTS)
        .filter(|&i| context.input(i + 1).is_some() || device_inputs.get(i + 1).is_some_and(Option::is_some))
        .map(|i| i as i32)
        .collect();
    let mut pending = Vec::new();
    if let Some(root) = graph.root {
        pending.push((PatternVisit { node: root, center: [0.5; 2], extent: 1.0, depth: 0, number: 0, seed: context.seed }, 0_u32));
    }

    let mut stamps = Vec::new();
    let mut runtime_image_selector = false;
    let mut root_siblings = None;
    let mut root_children_pending = 0;
    let mut branch_starts = [None; 4];

    let mut variables = PatternVariables::new(context.vars.graph_values());

    // A connected image can select a slot without ever being sampled
    let probe_bytes = std::cell::Cell::new(0_u64);

    // Bound device waits for skipped branches and retain uncertain dependencies
    const MAX_DEPENDENCY_DEVICE_READS: usize = 16;
    let remaining_probe_reads = std::cell::Cell::new(MAX_DEPENDENCY_DEVICE_READS);
    let sample_input = |slot: usize, uv, bilinear, repeat, probe: bool| {
        let Some(index) = slot.checked_add(1) else { return Ok(None) };
        let format = context.input_formats.get(index).copied().unwrap_or(OutputFormat::F32);
        let image = if let Some(image) = context.input(index) {
            image
        } else if let Some(Some(image)) = device_inputs.get(index) {
            inputs.check_cancel()?;
            if probe {
                if image.ready_host().is_none() {
                    let remaining = remaining_probe_reads.get().checked_sub(1).ok_or("pattern dependency probe exhausted device read allowance")?;
                    remaining_probe_reads.set(remaining);
                }

                let sampled = image.sample_uniform(uv, format, bilinear, repeat, cancel);
                inputs.check_cancel()?;
                let (pixel, bytes) = sampled.ok_or("pattern input could not be sampled")?;
                probe_bytes.set(probe_bytes.get().saturating_add(bytes));
                return Ok(Some((pixel, image.kind)));
            }

            inputs.read_device(image, "pattern input could not be read")?
        } else {
            return Ok(None);
        };

        Ok(Some((crate::texture_sampler::sample_uniform(image, uv, format, bilinear, repeat), image.kind())))
    };
    let probe = |slot, uv, bilinear, repeat| sample_input(slot, uv, bilinear, repeat, true);
    let sample = |slot, uv, bilinear, repeat| sample_input(slot, uv, bilinear, repeat, false);
    let has_locals = functions.values().any(|(_, names)| !names.is_empty());
    inputs.check_cancel()?;
    variables.bound_draw = bound_property
        || (context.vars.keys().any(|name| !name.starts_with('$'))
            && has_bound_draw(graph.root, &nodes, &functions, context, &variables.modes, &probe));
    inputs.check_cancel()?;
    let separate_child_variables =
        opacity_depth == 6 && has_locals && graph.root.is_some_and(|root| has_uniform_quadrant_leaves(root, opacity_depth, &nodes));
    let mut traversal_stats = None;

    // A literal leaf needs no graph program
    let mut records = if device_traversal && graph.root.is_some() && (!functions.is_empty() || graph.nodes.len() > 1) {
        let executor = executor.ok_or("pattern GPU executor unavailable")?;
        let options = TraversalOptions {
            functions: &functions,
            fixed_switches: &fixed_switches,
            opacity_depth,
            separate_children: separate_child_variables,
            bound_draw: variables.bound_draw,
        };
        let job =
            super::gpu_traversal::plan(context, graph, &options, visit_limit * 2, device_inputs).ok_or("pattern GPU property compilation failed")?;
        let resident = if background.is_some() || !job.sampled_images.is_empty() {
            None
        } else if opacity_depth > 0 && device_inputs.iter().all(Option::is_none) {
            super::resident_quadrants::parameters(context, graph, opacity_depth, job.quadrant_groups != 0)
        } else {
            super::resident_iterations::parameters(context, graph, device_inputs, &image_slots, base_level_only)
        };
        inputs.check_cancel()?;
        if let Some(params) = resident
            && (!params.switched_iterations || job.max_records.saturating_sub(1) as usize <= visit_limit)
            && let Some((image, mut execution)) = executor.fx_map_resident(&job, &params, format, cancel)
        {
            inputs.check_cancel()?;
            execution.readback_bytes = execution.readback_bytes.saturating_add(probe_bytes.get());
            return Ok((ComputedImage::Device(image), variables.bound_draw, Some(execution)));
        }

        inputs.check_cancel()?;
        let Some((records, mut execution)) = executor.fx_map_traversal(&job, cancel) else {
            inputs.check_cancel()?;
            return Err("pattern GPU traversal failed or exceeded its execution budget".into());
        };
        let mut records = records.into_iter();
        let header = records.next().ok_or("missing pattern GPU traversal header")?;
        if header[1] != 1 || header[0] as usize != records.len() {
            return Err("incomplete pattern GPU traversal".into());
        }

        runtime_image_selector = header[2] != 0;
        execution.readback_bytes = execution.readback_bytes.saturating_add(probe_bytes.get());
        traversal_stats = Some(execution);
        pending.clear();
        Some(records)
    } else {
        None
    };
    let mut max_depth = 0;
    let mut state = EvaluationState::default();
    let mut terminal_siblings: Option<TerminalSiblings> = None;
    let mut covered_terminal_misses = 0_usize;
    let mut remaining = visit_limit;
    let mut discard_allowance = visit_limit;

    // Only work already saved by completed bound evaluations can cover additional cache hits
    let mut saved_property_work = 0_usize;
    let mut property_work = visit_limit.saturating_mul(PROPERTY_EVALUATIONS_PER_VISIT).saturating_mul(DrawingExpressions::FULL_COST);
    let mut cached_stream_allowance = visit_limit;
    let mut accounted_stamps = 0_usize;
    let stream_chunk = (visit_limit / 4).clamp(1, MAX_STAMPS_PER_CHUNK);
    let draw_shapes = if opacity_depth > 6 { deep_draw_shapes(graph.root, &nodes) } else { None };
    let mut deferred = Vec::new();
    let mut raster_work = raster::RasterWork::new(context.w, context.h);
    raster_work.device_execution = traversal_stats;
    let mut repeated_roots = None;
    let quadrant_fork =
        (grayscale && opacity_depth > 6 && !context.b("cull_outside")).then(|| super::quadrant_fork::QuadrantFork::new(opacity_depth - 6));
    let repeated_six_level: Option<super::repeated_six_level::RepeatedSixLevelRuns> = None;
    let terminal_quadrants =
        (grayscale && opacity_depth == 8 && !context.b("cull_outside")).then(super::terminal_quadrants::TerminalQuadrants::default);
    let seven_level_runs = (grayscale && opacity_depth == 7).then(SevenLevelRuns::default);
    let underfilled = (grayscale && opacity_depth >= 8 && !context.b("cull_outside"))
        .then(|| super::underfilled_quadrants::UnderfilledQuadrants::new(opacity_depth));
    let sparse_runs = if grayscale && opacity_depth == 8 { super::tile_runs::SparseQuadrantRuns::new(context) } else { None };
    let mixed_depth_runs = if grayscale && matches!(opacity_depth, 8..=10) {
        // A single tiling axis can order fixed-image draws differently from analytic draws
        let [tile_x, tile_y] = context.tiling_axes();
        let fixed_image = opacity_depth <= 9 && tile_x == tile_y && !image_slots.is_empty() && draw_shapes.is_some_and(|(first, last)| first == last);
        MixedDepthRuns::new(context, opacity_depth, fixed_image)
    } else {
        None
    };
    let mut order = DrawOrder {
        grayscale,
        six_level: opacity_depth == 6 && !context.b("cull_outside"),
        quadrant_fork,
        underfilled,
        seven_level_runs,
        terminal_quadrants,
        sparse_runs,
        mixed_depth_runs,
        repeated_six_level,
    };

    let nonfinite_gray_opacity = grayscale && !opacity.is_finite();
    let grid = opacities.as_deref().ok().and_then(|weights| SampleGrid::new(context, weights));
    let mut parameter_values = Vec::new();
    let mut children = Vec::new();
    let mut empty_switches = BTreeSet::new();
    let mut stream = |stamps: &mut Vec<PatternStamp>,
                      order: &mut DrawOrder,
                      max_depth: u32,
                      runtime_image_selector: bool,
                      raster_work: &mut raster::RasterWork|
     -> Result<Option<usize>, String> {
        // Equal ranks without subtree reordering allow streaming in traversal order
        // Keep F32 additions in their original order
        if stamps.len() >= stream_chunk
            && max_depth > 6
            && order.mixed_depth_runs.is_none()
            && order.terminal_quadrants.is_none()
            && order.sparse_runs.is_none()
            && order.underfilled.is_none()
            && order.seven_level_runs.is_none()
            && order.repeated_six_level.is_none()
            && let Some((first, last)) = draw_shapes
            && (first == last || order.quadrant_fork.is_none())
        {
            // Defer later shapes in encounter order until the first shape finishes
            if first != last {
                stamps.retain(|stamp| {
                    if stamp.pattern == first {
                        return true;
                    }

                    deferred.push(stamp.clone());
                    false
                });
                if stamps.is_empty() {
                    return Ok(Some(0));
                }
            }

            // These stamps have already been composited when the next chunk starts
            order.quadrant_fork = None;
            raster_work.streaming = true;
            let group = [super::pattern_stamp::DrawRun::whole(stamps)];
            inputs.check_cancel()?;
            if raster_work.background.is_none()
                && !nonfinite_gray_opacity
                && let Some((plane, execution)) =
                    raster::render_gpu(inputs, &group, &opacities, OutputFormat::F32, runtime_image_selector, raster_work)
            {
                let kind = if grayscale { craft_texture::Kind::Gray } else { craft_texture::Kind::Color };
                let (width, height) = craft_texture::clamp_size(context.w, context.h);
                raster_work.device_background = Some(Arc::new(MaterialImage::new([width, height], kind, OutputFormat::F32, plane, || None)));
                accumulate_execution(&mut raster_work.device_execution, execution);
            } else {
                inputs.check_cancel()?;
                if device_traversal {
                    return Err("pattern GPU rasterization failed".into());
                }

                raster_work.background =
                    Some(raster::render(inputs, &group, &opacities, nonfinite_gray_opacity, runtime_image_selector, raster_work)?);
            }
            let drawn = stamps.len();
            stamps.clear();
            return Ok(Some(drawn));
        }

        Ok(None)
    };

    let mut immediate = None;
    loop {
        inputs.check_cancel()?;
        let record = records.as_mut().and_then(Iterator::next);
        let stack = record.as_ref().map_or_else(|| pending.len().saturating_sub(usize::from(immediate.is_none())), |data| (data[14] >> 2) as usize);
        if record.is_none() && immediate.is_none() && pending.is_empty() {
            break;
        }

        if stack < root_children_pending {
            root_children_pending = stack;
            if let Some(slot) = root_siblings.and_then(|siblings| stack.checked_sub(siblings)).and_then(|slot| branch_starts.get_mut(slot)) {
                *slot = Some(stamps.len());
            }
        }
        if let Some(data) = record {
            let node = graph.nodes.get((data[15] >> 1).wrapping_sub(1) as usize).ok_or("invalid pattern GPU visit")?;
            let depth = data[9];
            max_depth = max_depth.max(depth);
            order.visit(node, depth, stamps.len());
            if node.kind == PatternNodeKind::Iterate {
                order.iteration(graph, node, depth, data[0], &mut repeated_roots);
            }
            if node.kind == PatternNodeKind::Quadrant && depth == 0 {
                if let Some(active) = &mut repeated_roots {
                    *active += 1;
                }
                if grayscale && (Some(node.id) == graph.root || opacity_depth == 6) {
                    if root_siblings.is_some() {
                        branch_starts.fill(None);
                        root_children_pending = 0;
                    } else {
                        // A repetition queues its next sibling before visiting this root
                        let queued = stack + usize::from(data[14] & 2 != 0);
                        root_siblings = Some(queued);
                        root_children_pending = queued + node.children.iter().flatten().count();
                    }
                }
            }
            if data[10] != 0 {
                let stamp = super::gpu_traversal::decode(data);
                if !order.draw(&stamp, stamps.len(), false, opacities.as_deref().unwrap_or_default(), grid.as_ref()) {
                    stamps.push(stamp);
                }
            }
            stream(&mut stamps, &mut order, max_depth, runtime_image_selector, &mut raster_work)?;
            continue;
        }

        let Some((mut visit, repeats_left)) = immediate.take().or_else(|| pending.pop()) else { break };
        variables.resume(pending.len());
        if separate_child_variables && visit.depth == 1 {
            variables.start_root_child();
        }
        max_depth = max_depth.max(visit.depth);
        if empty_switches.contains(&visit.node) {
            continue;
        }

        remaining = remaining.checked_sub(1).ok_or("pattern graph exceeded its execution budget")?;
        if repeats_left != 0 {
            // Restore the prior scope before scheduling the next sibling
            // Descendants inherit the current iteration number and seed
            let next = PatternVisit { number: visit.number + 1, seed: crate::random::iteration_child(visit.seed), ..visit.clone() };
            pending.push((next, repeats_left - 1));
        }
        let &(node, literal_geometry, quadrant_children) = nodes.get(&visit.node).ok_or("missing pattern node")?;
        order.visit(node, visit.depth, stamps.len());
        if node.kind == PatternNodeKind::Dot {
            if let Some(Some(child)) = node.children.first() {
                visit.node = *child;
                pending.push((visit, 0));
            }
            continue;
        }

        let definition = catalog::definition(node.kind).ok_or("missing pattern definition")?;
        for (name, value) in [("$depth", visit.depth as f32), ("$depthpow2", visit.extent), ("$number", visit.number as f32)] {
            if let Some(bound) = variables.drawing.get_mut(name) {
                *bound = Value::Float(value);
            } else {
                variables.drawing.insert(name.into(), Value::Float(value));
            }
        }
        let mut declared = Vec::new();
        let tint_plan = tint_plans.get(&node.id);
        let scale = tint_plan.and_then(|plan| plan.scale(&variables.drawing));
        let mut base_tint = None;
        let tint = tint_plan.zip(scale);
        let placement = matches!(reusable.get(&node.id), Some(Storage::Placement));
        let mut bound = if tint.is_some() || placement || branch_offsets.contains(&node.id) {
            expressions.for_draw(&visit, tint, placement, &functions, &variables.drawing, &assigned)
        } else {
            None
        };
        let property_cost = bound.as_ref().map_or(DrawingExpressions::FULL_COST, |plan| plan.cost);

        let mut evaluate = |id: &str, random: &mut FunctionRandom| -> Result<Option<Value>, String> {
            let Some((program, names)) = functions.get(&(node.id, id)) else { return Ok(node.parameters.get(id).cloned()) };
            let mode = quadrant_mode(node.kind, id);
            if !mode {
                variables.enter(names, visit.depth, &mut declared);
            }
            let bindings = if mode { &variables.modes } else { &variables.drawing };

            // Unbound links keep defaults but getters in expressions return typed zero
            if program.input_identifier().is_some_and(|name| !name.starts_with('$') && !bindings.contains_key(name)) {
                return Ok(None);
            }

            if let Some(expression) = bound.as_deref_mut().and_then(|plan| plan.fields.get_mut(id)) {
                let (value, assignment) = expression.evaluate(random)?;
                if let Some(offset) = assignment {
                    let (Some(tint), Some(scale), Value::Float(base)) = (tint_plan, scale, value) else {
                        return Err("invalid bound pattern tint".into());
                    };
                    if let Some(slot) = variables.drawing.get_mut(tint.offset) {
                        *slot = offset;
                    }
                    base_tint = base.is_finite().then_some(base);
                    return Ok(Some(Value::Float(scale.apply(base))));
                }

                if id != "opacity" && value.as_vec4().is_some_and(|channels| channels.iter().any(|v| !v.is_finite())) {
                    return Err("function produced a non-finite output".into());
                }

                return Ok(Some(value));
            }

            let evaluation = EvaluationContext {
                image_formats: context.input_formats.get(1..).unwrap_or(&[]),
                scope: if id == "randomseed" { crate::function::FunctionScope::FxMapRandomSeed } else { crate::function::FunctionScope::FxMap },
                position: if mode { [0.0; 2] } else { visit.center },
                size: [context.w as f32, context.h as f32],
                images: context.inputs.get(1..).unwrap_or(&[]),
                tile: context.tile,
                variables: bindings,
            };
            let value = if id == "randomseed" {
                program.evaluate_pattern_seed(&evaluation, &mut state, random, variables.seed_integers(context.vars.assigned_integers()), &sample)
            } else if node.kind == PatternNodeKind::Quadrant && id == "opacity" {
                program.evaluate_pattern_tint(&evaluation, &mut state, random, &sample)
            } else {
                program.evaluate_pattern(&evaluation, &mut state, random, &sample)
            };
            if value.is_err() {
                inputs.check_cancel()?;
            }
            let value = value?;
            if id == "opacity"
                && let Some(plan) = tint_plan
            {
                base_tint = plan.base(&state);
            }

            // Keep mode writes local and expose draw writes to later stamp properties
            if !mode {
                for (name, value) in state.assignments() {
                    if let Some(bound) = variables.drawing.get_mut(name) {
                        *bound = value.clone();
                    }
                }
            }
            Ok(Some(value))
        };

        // Read the incoming seed before offsetting this stamp and its descendants
        let incoming_seed = visit.seed;
        let offset =
            property_value("randomseed", evaluate("randomseed", &mut FunctionRandom::uniform(incoming_seed))?.as_ref(), Value::as_i32, 0)? as u32;
        let inherits = property_value(
            "randominherited",
            evaluate("randominherited", &mut FunctionRandom::image(incoming_seed))?.as_ref(),
            Value::as_bool,
            true,
        )?;
        visit.seed = if inherits { incoming_seed.wrapping_add(offset) } else { offset };
        parameter_values.clear();
        let mut random = FunctionRandom::image(visit.seed);
        let mut pattern = if node.kind == PatternNodeKind::Quadrant {
            property_value("patterntype", evaluate("patterntype", &mut random)?.as_ref(), Value::as_i32, 0)?
        } else {
            0
        };
        let image_pattern = image_pattern(pattern);

        // Streaming preserves child positions and visit order
        let cache = reusable
            .get(&node.id)
            .filter(|storage| {
                quadrant_children == QuadrantChildren::None
                    || raster_work.streaming
                    || matches!(storage, Storage::BranchTint { .. } | Storage::Geometry { .. })
            })
            .map(|&storage| {
                let (node, depth) = match storage {
                    Storage::BranchTint { group, .. } => (group, u32::MAX),
                    _ => (node.id, visit.depth),
                };
                (stamp_cache::Key { node, depth, seed: visit.seed }, storage)
            });
        let tint_key = stamp_cache::Key { node: node.id, depth: visit.depth, seed: visit.seed };
        let conditional = scale.and_then(|scale| conditional_stamps.get(tint_key, scale));
        let written_offset = conditional.as_ref().map(|properties| properties.stamp.center);
        let cached = conditional.or_else(|| {
            cache.and_then(|(key, storage)| {
                let mut properties = stamp_cache.get(key, storage)?;
                if let Storage::BranchTint { size, .. } = storage {
                    properties.stamp.depth = visit.depth;
                    properties.stamp.size = size.map(|v| v * visit.extent);
                }
                Some(properties)
            })
        });
        let reused = cached.is_some();

        // Skip unused writes but keep the branch offset for children
        let active = |id: &str| !matches!(id, "patterntype" | "randomseed" | "randominherited") && uses_property(node.kind, id, pattern);
        if !reused {
            property_work = property_work.checked_sub(property_cost).ok_or("pattern graph exceeded its execution budget")?;
            saved_property_work = saved_property_work.saturating_add(DrawingExpressions::FULL_COST - property_cost);
            for parameter in definition.params.iter().filter(|p| active(p.id)) {
                let mut stream = FunctionRandom::pattern(visit.seed, parameter.id);
                let value = evaluate(parameter.id, stream.as_mut().unwrap_or(&mut random))?.unwrap_or_else(|| parameter.default.clone());
                parameter_values.push((parameter.id, value));
            }
        }

        // A cache hit must publish the same offset in the declaring depth's scope
        if let (Some(offset), Some(plan), Some((_, names))) = (written_offset, tint_plan, functions.get(&(node.id, "opacity"))) {
            variables.enter(names, visit.depth, &mut declared);
            if let Some(bound) = variables.drawing.get_mut(plan.offset) {
                *bound = Value::Float2(offset);
            }
        }
        let field = |name: &str| parameter_values.iter().find_map(|(id, value)| (*id == name).then_some(value));
        let scalar = |name: &str| property_value(name, field(name), Value::as_f32, 0.0);
        let integer = |name: &str| property_value(name, field(name), Value::as_i32, 0);
        let boolean = |name: &str| property_value(name, field(name), Value::as_bool, false);
        let vector = |name: &str| property_value(name, field(name), Value::as_vec4, [0.0; 4]).map(|[x, y, _, _]| [x, y]);
        children.clear();
        let mut repeated = None;
        let mut discarded_draw = false;
        let track_root_children =
            grayscale && node.kind == PatternNodeKind::Quadrant && visit.depth == 0 && (Some(node.id) == graph.root || opacity_depth == 6);
        match node.kind {
            PatternNodeKind::Dot => {}
            PatternNodeKind::Quadrant => {
                if visit.depth == 0
                    && let Some(active) = &mut repeated_roots
                {
                    // A switch on the repeated branch may omit an entire quadrant tree
                    *active += 1;
                }
                let offset = match &cached {
                    Some(properties) => properties.branch_offset,
                    None => vector("branchoffset")?,
                };
                visit.center = [visit.center[0] + offset[0], visit.center[1] + offset[1]];
                if let Some(properties) = &cached {
                    pattern = properties.stamp.pattern;
                } else if image_pattern {
                    let requested = integer("imageindex")?;
                    let slot =
                        if functions.get(&(node.id, "imageindex")).is_some_and(|(program, _)| !program.uses_fixed_image_slot(&variables.drawing)) {
                            // Off-grid stamps still establish image draw order
                            runtime_image_selector = true;

                            // Skip unwired slots and stop at the last wired image
                            let pos = image_slots.partition_point(|&i| i < requested);
                            image_slots.get(pos).or_else(|| image_slots.last()).copied()
                        } else {
                            fixed_image_slot(pattern, requested)
                        };
                    pattern = slot.map_or(0, |i| i.saturating_add(FIRST_IMAGE_PATTERN));
                }
                if pattern != 0 {
                    let mut stamp = if let Some(properties) = cached {
                        properties.stamp
                    } else {
                        let tint = field("opacity");
                        let rgba = property_value("opacity", tint, Value::as_vec4, [1.0; 4])?;
                        let computed_tint = functions.contains_key(&(node.id, "opacity"));
                        if rgba.iter().any(|v| v.is_infinite() || (v.is_nan() && !computed_tint)) {
                            return Err("pattern color must be finite".into());
                        }

                        let color = match tint {
                            Some(Value::Float(luminosity)) => [1.0, 1.0, 1.0, *luminosity],
                            _ if grayscale => {
                                // Use expression alpha or the mean RGB of a literal swatch
                                let luminosity = if computed_tint { rgba[3] } else { (rgba[0] + rgba[1] + rgba[2]) / 3.0 };
                                [1.0, 1.0, 1.0, luminosity]
                            }
                            _ => rgba,
                        };

                        let stamp = PatternStamp {
                            center: vector("frameoffset")?,
                            size: vector("patternsize")?.map(|size| size * visit.extent),
                            rotation: scalar("patternrotation")?,
                            literal_geometry,
                            color,
                            depth: visit.depth,
                            pattern,
                            variation: scalar("patternsuppl")?,
                            blend: integer("blendingmode")?,
                            filtering: integer("imagefiltering")?,
                            premultiplied: boolean("imagepremul")?,
                        };
                        if let (Some(scale), Some(base)) = (scale, base_tint) {
                            conditional_stamps.insert(tint_key, scale, base, offset, &stamp);
                        }
                        if let Some((key, storage)) = cache {
                            stamp_cache.insert(
                                key,
                                stamp_cache::Properties { branch_offset: offset, stamp: stamp.clone() },
                                storage,
                                raster_work.streaming,
                            );
                        }
                        stamp
                    };
                    stamp.center = [visit.center[0] + stamp.center[0], visit.center[1] + stamp.center[1]];
                    let missed =
                        order.draw(&stamp, stamps.len(), raster_work.background.is_some(), opacities.as_deref().unwrap_or_default(), grid.as_ref());
                    if missed {
                        let reusable_parent = scale.is_some() || matches!(cache, Some((_, Storage::BranchTint { .. } | Storage::Geometry { .. })));

                        // Terminal siblings already evaluated their properties before missing the grid
                        let compact = property_cost < DrawingExpressions::FULL_COST;
                        if let Some(siblings) = &mut terminal_siblings {
                            siblings.discarded = true;
                            covered_terminal_misses = covered_terminal_misses.saturating_add(usize::from(reused || compact));
                            remaining += 1;
                        } else if quadrant_children == QuadrantChildren::AllTerminal
                            && ((reused && cached_stream_allowance > 0) || (!reused && covered_terminal_misses > 0 && reusable_parent))
                        {
                            // A covered leaf pays for a missed parent draw after full evaluation
                            // Cached parents spend a streaming credit
                            if reused {
                                cached_stream_allowance -= 1;
                            } else {
                                covered_terminal_misses -= 1;
                            }
                            remaining += 1;
                        } else if compact && !reused {
                            // The bound properties and their writes ran before the footprint test
                            remaining += 1;
                        } else if compact && discard_allowance == 0 && saved_property_work >= property_cost && property_work >= property_cost {
                            // Credit reused off-grid stamps only against saved bound arithmetic
                            // Charge recomputation against both work limits
                            saved_property_work -= property_cost;
                            property_work -= property_cost;
                            remaining += 1;
                        } else {
                            discarded_draw = true;
                        }
                    } else {
                        // Refund fresh streamed draws independently of deferred cache hits
                        if draw_shapes.is_some_and(|(first, _)| stamp.pattern == first) {
                            accounted_stamps += usize::from(!reused || terminal_siblings.is_some());
                        }
                        stamps.push(stamp);
                    }
                }

                if quadrant_children == QuadrantChildren::AllTerminal {
                    terminal_siblings = Some(TerminalSiblings { stack: pending.len(), discarded: false });
                }
                if quadrant_children != QuadrantChildren::None {
                    let mut child_random = visit.seed;
                    for (child, center) in node.children.iter().zip(visit.quadrant_centers()) {
                        let child_seed = crate::random::quadrant_child(&mut child_random, visit.depth.saturating_add(1));
                        if let Some(child) = child {
                            let mut child_visit = visit.clone();
                            child_visit.node = *child;
                            child_visit.depth = visit.depth.saturating_add(1);
                            child_visit.extent *= 0.5;
                            child_visit.seed = child_seed;
                            child_visit.center = center;
                            children.push(child_visit);
                        }
                    }
                }
            }
            PatternNodeKind::Switch => {
                let slot = usize::from(boolean("switch")?);
                if let Some(Some(child)) = node.children.get(slot) {
                    visit.node = *child;
                    children.push(visit);
                } else if fixed_switches.contains(&node.id) {
                    empty_switches.insert(node.id);
                }
            }
            PatternNodeKind::Iterate => {
                let count = u32::try_from(integer("numberadded")?).map_err(|_| "iteration count cannot be negative")?;

                let active_count = if node.children.get(1).copied().flatten().is_some_and(|id| empty_switches.contains(&id)) { 0 } else { count };
                order.iteration(graph, node, visit.depth, active_count, &mut repeated_roots);
                if let Some(Some(child)) = node.children.first() {
                    // The initial branch keeps the enclosing iteration's number and seed
                    children.push(PatternVisit { node: *child, seed: incoming_seed, ..visit.clone() });
                }
                if let Some(repeats_left) = count.checked_sub(1)
                    && let Some(Some(child)) = node.children.get(1)
                    && !empty_switches.contains(child)
                {
                    // Each connected visit costs at least one unit, even if its stamp is discarded
                    // A fixed switch can discover an empty branch on its first visit and skip the rest
                    if count as usize > remaining + discard_allowance && !fixed_switches.contains(child) {
                        return Err("pattern iteration count exceeds the execution budget".into());
                    }

                    let first = PatternVisit { node: *child, number: 0, seed: crate::random::iteration_child(visit.seed), ..visit };
                    repeated = Some((first, repeats_left));
                }
            }
        }

        if !empty_switches.is_empty() {
            children.retain(|child| {
                if empty_switches.contains(&child.node) {
                    // A cached empty branch still contributes its visited depth to draw ordering
                    max_depth = max_depth.max(child.depth);
                    false
                } else {
                    true
                }
            });
        }

        // Charge leafless empty quadrants against the discard allowance
        let empty_quadrant = node.kind == PatternNodeKind::Quadrant && pattern == 0 && children.is_empty();
        if quadrant_children == QuadrantChildren::None
            && terminal_siblings.as_ref().is_some_and(|siblings| pending.len() == siblings.stack)
            && let Some(siblings) = terminal_siblings.take()
            && siblings.discarded
        {
            // One reused or compact pass covers the first miss in a group
            // Reused sibling counts vary but full evaluations stay bounded
            // Parents and visible stamps still pay for their visits
            if covered_terminal_misses > 0 {
                covered_terminal_misses -= 1;
            } else if discard_allowance > 0 {
                discard_allowance -= 1;
            } else {
                remaining = remaining.checked_sub(1).ok_or("pattern graph exceeded its execution budget")?;
            }
        }
        if node.kind == PatternNodeKind::Quadrant && pattern == 0 && !children.is_empty() && property_cost < DrawingExpressions::FULL_COST {
            // The bound branch expression already paid for this routing quadrant
            // Keep the stack and child visit limits
            remaining += 1;
        }
        if discard_allowance > 0 && (discarded_draw || empty_quadrant) {
            discard_allowance -= 1;
            remaining += 1;
        }
        if let Some(drawn) = stream(&mut stamps, &mut order, max_depth, runtime_image_selector, &mut raster_work)? {
            // Other cached draws, including direct repetitions, have a separate bounded allowance
            let cached_credit = (drawn - accounted_stamps).min(cached_stream_allowance);
            cached_stream_allowance -= cached_credit;
            remaining = remaining.saturating_add(accounted_stamps + cached_credit);
            accounted_stamps = 0;
        }

        // A lone repetition can enter its child directly after evaluating the count
        if children.is_empty() && matches!(repeated, Some((_, 0))) {
            immediate = repeated.take();
            remaining += 1;
        }
        if children.len() + pending.len() + usize::from(repeated.is_some() || immediate.is_some()) > remaining {
            return Err("pattern graph exceeded its execution budget".into());
        }

        variables.keep_for_children(pending.len(), declared);
        if track_root_children {
            if root_siblings.is_some() {
                // Interleaved trees invalidate the four contiguous child ranges
                branch_starts.fill(None);
                root_children_pending = 0;
            } else {
                // Outer repetitions can stay on the stack while this tree visits its children
                root_siblings = Some(pending.len());
                root_children_pending = pending.len() + children.len();
            }
        }
        pending.extend(repeated);
        pending.extend(children.drain(..).rev().map(|visit| (visit, 0)));
    }

    if !deferred.is_empty() {
        // The rasterizer's stable sort puts the tail's first shape before all deferred draws
        deferred.append(&mut stamps);
        stamps = deferred;
    }

    let mut groups = [&[][..]; SEVEN_LEVEL_RUN_ORDER.len()];
    if let Some(run_starts) = order.seven_level_runs.and_then(|runs| runs.finish(stamps.len())) {
        for (group, run) in groups.iter_mut().zip(SEVEN_LEVEL_RUN_ORDER) {
            *group = stamps.get(run_starts[run]..run_starts[run + 1]).ok_or("invalid pattern draw range")?;
        }
    } else {
        let mut prefix = stamps.as_slice();
        if max_depth == 6 {
            // At depth six, draw the root before child streams in reverse slot order
            // Preserve order within each stream
            for (group, start) in groups[1..].iter_mut().zip(branch_starts.into_iter().flatten()) {
                let (earlier, branch) = prefix.split_at(start);
                *group = branch;
                prefix = earlier;
            }
        }
        groups[0] = prefix;
    }
    let groups = groups.map(super::pattern_stamp::DrawRun::whole);
    let mixed_groups = order
        .mixed_depth_runs
        .and_then(|runs| runs.finish(&stamps))
        .or_else(|| order.terminal_quadrants.and_then(|runs| runs.finish(&stamps)))
        .or_else(|| order.sparse_runs.and_then(|runs| runs.finish(&stamps)))
        .or_else(|| order.underfilled.and_then(|runs| runs.finish(&stamps)))
        .or_else(|| order.repeated_six_level.and_then(|runs| runs.finish(&stamps, repeated_roots.unwrap_or_default())))
        .or_else(|| repeated_roots.and_then(|repeats| super::repeated_quadrants::runs(context, &stamps, repeats, max_depth)))
        .or_else(|| order.quadrant_fork.and_then(|fork| fork.runs(&stamps)));
    let groups = mixed_groups.as_deref().unwrap_or(&groups);
    inputs.check_cancel()?;
    if (!raster_work.streaming || raster_work.device_background.is_some())
        && !nonfinite_gray_opacity
        && let Some((image, execution)) = raster::render_gpu(inputs, groups, &opacities, format, runtime_image_selector, &mut raster_work)
    {
        inputs.check_cancel()?;
        accumulate_execution(&mut raster_work.device_execution, execution);
        return Ok((ComputedImage::Device(image), variables.bound_draw, raster_work.device_execution));
    }

    inputs.check_cancel()?;
    if device_traversal {
        return Err("pattern GPU rasterization failed".into());
    }

    let image = raster::render(inputs, groups, &opacities, nonfinite_gray_opacity, runtime_image_selector, &mut raster_work)?;
    Ok((ComputedImage::Host(image), variables.bound_draw, None))
}
