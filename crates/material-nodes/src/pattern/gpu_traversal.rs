use std::{
    collections::BTreeMap,
    fmt::Write,
    sync::{Arc, LazyLock, Mutex},
};

use craft_material_document::{OutputFormat, PatternGraph, PatternNodeKind, Value};

use super::{
    catalog,
    evaluation::{self, PropertyPrograms},
    pattern_stamp::PatternStamp,
    quadrant_program::QuadrantProgram,
    traversal_program::TraversalProgram,
    variables::PatternVariables,
};
use crate::{
    CookContext, MAX_IMAGE_INPUTS,
    atomic::{MaterialImage, MaterialInput},
    function::{EvaluationContext, EvaluationState, FunctionScope, PatternShader, ProgramCache},
    random::FunctionRandom,
};

/// The number of 32-bit words in one record of a traversal.
pub const TRAVERSAL_WORDS: usize = 16;

/// The bytes at the start of a traversal's state to clear before each block after the first: the record count, the
/// status and the image selector flag. The word after them tracks the subtree cursor.
pub const BLOCK_STATUS_BYTES: u64 = 3 * size_of::<u32>() as u64;
const VISITS_PER_DISPATCH: u32 = 8192;
// The first constants row also holds the total number of quadrant subtrees.
const QUADRANT_SUBTREES_WORD: usize = 2;

/// A compute shader that visits a pattern graph and writes one record for each visit.
///
/// The first record is a header: the number of records after it, then 1 when the traversal completed, then whether an
/// image selector ran. A dispatch writes status 2 when another block remains.
pub struct GpuTraversal<'a> {
    /// The WGSL source.
    pub source: Arc<str>,
    /// The rows of the shader's constants. The first word is the seed.
    pub constants: Vec<[u32; 4]>,
    /// The images that functions of the graph read: the image slot, the image and its storage format.
    pub sampled_images: Vec<(usize, MaterialInput<'a>, OutputFormat)>,
    /// The most records of one dispatch, with the header.
    pub max_records: u32,
    /// Advisory only. A different seed or sampled image can change the number of visits.
    pub previous_records: Arc<std::sync::atomic::AtomicU32>,
    /// Number of independent subtrees per dispatch, or zero for a single workgroup
    pub quadrant_groups: u32,
    /// The size of the traversal's state without its records.
    pub state_bytes: u64,
    /// The most records of all dispatches together. A longer traversal is an error.
    pub visit_limit: usize,
}

/// What a traversal program depends on besides the context and the graph.
#[derive(Clone, Copy)]
pub(super) struct TraversalOptions<'a> {
    pub functions: &'a PropertyPrograms<'a>,
    /// The switches whose choice does not change during a cook.
    pub fixed_switches: &'a std::collections::BTreeSet<u32>,
    pub opacity_depth: u32,
    /// Whether each child of the root starts with its own variables.
    pub separate_children: bool,
    pub bound_draw: bool,
}

impl GpuTraversal<'_> {
    /// Whether the executor may need to read the status and dispatch another block.
    /// Status 2 requests another block. For quadrants, clear `BLOCK_STATUS_BYTES` before
    /// dispatching that block and keep the subtree cursor.
    pub fn may_continue(&self) -> bool {
        if self.quadrant_groups == 0 {
            self.max_records == VISITS_PER_DISPATCH + 1
        } else {
            self.constants.first().is_some_and(|row| row[QUADRANT_SUBTREES_WORD] > self.quadrant_groups)
        }
    }
}

pub(super) fn plan<'a>(
    context: &'a CookContext<'a>,
    graph: &PatternGraph,
    options: &TraversalOptions<'_>,
    visit_limit: usize,
    inputs: &[Option<&'a MaterialImage>],
) -> Option<GpuTraversal<'a>> {
    const TRAVERSAL_CACHE_BYTES: usize = 8 * 1024 * 1024;
    static CACHE: LazyLock<Mutex<ProgramCache<TraversalProgram>>> = LazyLock::new(|| Mutex::new(ProgramCache::new(TRAVERSAL_CACHE_BYTES)));

    let images: Vec<_> = (0..MAX_IMAGE_INPUTS)
        .map(|slot| context.input(slot + 1).map(MaterialInput::Host).or_else(|| inputs.get(slot + 1).copied().flatten().map(MaterialInput::Device)))
        .collect();
    let slots: Vec<_> = images.iter().enumerate().filter_map(|(slot, image)| image.is_some().then_some(slot)).collect();
    let key = TraversalProgram::key(context, graph, &slots, options.opacity_depth, options.separate_children, options.bound_draw);
    let cached = key.as_ref().and_then(|key| CACHE.lock().ok()?.get(key));
    let program = if let Some(program) = cached {
        program
    } else {
        let program = Arc::new(build(context, graph, options, &slots)?);
        if let Some(key) = key
            && let Ok(mut cache) = CACHE.lock()
        {
            cache.insert(key, program.clone(), program.cache_bytes());
        }
        program
    };

    let mut constants = program.constants.clone();
    constants.first_mut()?[0] = context.seed;
    let sampled_images = program
        .sampled_slots
        .iter()
        .filter_map(|&slot| {
            let image = images.get(slot).copied().flatten()?;
            let format = context.input_formats.get(slot + 1).copied().unwrap_or(OutputFormat::F32);
            Some((slot, image, format))
        })
        .collect();
    Some(GpuTraversal {
        source: program.source.clone(),
        constants,
        sampled_images,
        max_records: program.max_records,
        previous_records: program.previous_records.clone(),
        quadrant_groups: program.quadrant_groups,
        state_bytes: program.state_bytes,
        visit_limit,
    })
}

#[allow(clippy::cognitive_complexity, reason = "one block of shader code for each kind of node and property, moved as is from MaterialCraft")]
fn build(context: &CookContext<'_>, graph: &PatternGraph, options: &TraversalOptions<'_>, slots: &[usize]) -> Option<TraversalProgram> {
    let TraversalOptions { functions, fixed_switches, opacity_depth, separate_children, bound_draw } = *options;
    let variables = PatternVariables::new(context.vars.graph_values());
    let mut seed_variables = variables.drawing.clone();
    for (name, value) in variables.seed_integers(context.vars.assigned_integers()) {
        seed_variables.insert(name.to_owned(), Value::Int((value as f32).to_bits() as i32));
    }
    let reachable = visit_bounds(graph);
    let records = reachable[&graph.root?].clamp(1, VISITS_PER_DISPATCH) + 1;
    let mut shader = PatternShader::default();
    let ids = graph.nodes.iter().enumerate().map(|(index, node)| (node.id, index as u32 + 1)).collect::<BTreeMap<_, _>>();
    let root = *ids.get(&graph.root?)?;

    // Seed edits reuse the compiled pipeline
    // The second word must stay zero for stored_scalar in gpu_traversal.wgsl
    shader.constants.push([0; 4]);
    let mut coefficients = [[0_u32; 4]; 16];
    for (depth, entry) in coefficients.iter_mut().enumerate() {
        let b = crate::random::quadrant_child(&mut 0, depth as u32);
        let a = crate::random::quadrant_child(&mut 1, depth as u32).wrapping_sub(b) & 0x00ff_ffff;
        *entry = [a, b, 0, 0];
    }
    shader.constants.extend(coefficients);
    shader.declare_scopes(
        functions.iter().filter(|((id, _), _)| reachable.contains_key(id)).map(|(_, (_, names))| names),
        opacity_depth,
        bound_draw,
    )?;
    let layout = regular_quadrants(graph, &ids).filter(|_| shader.scope_bytes == 0);
    let mut quadrants = if layout.is_some() { Some(QuadrantProgram::new(&mut shader, graph.nodes.len())?) } else { None };
    let mut bodies = String::new();
    let mut state = EvaluationState::default();
    for node in graph.nodes.iter().filter(|node| reachable.contains_key(&node.id)) {
        let id = ids[&node.id];
        let child = |index: usize| node.children.get(index).copied().flatten().and_then(|id| ids.get(&id)).copied().unwrap_or_default();
        if let Some(table) = &mut quadrants {
            table.begin(&mut shader, [child(0), child(1), child(2), child(3)]);
        } else {
            writeln!(bodies, "        case {id}u: {{").ok()?;
        }

        if node.kind == PatternNodeKind::Dot {
            writeln!(bodies, "            visit.node = {}u;\n            push(visit);\n        }}", child(0)).ok()?;
            continue;
        }

        let literal_geometry = ["patternsize", "patternrotation"]
            .into_iter()
            .all(|name| functions.get(&(node.id, name)).is_none_or(|(program, _)| program.output_is_literal()));
        let definition = catalog::definition(node.kind)?;
        let grayscale = !context.b("color_mode");
        let mut field = |name: &str, body: &mut String| -> Option<()> {
            let parameter = definition.params.iter().find(|p| p.id == name)?;
            let function = functions.get(&(node.id, name)).map(|(program, _)| program);
            let modes = evaluation::quadrant_mode(node.kind, name);
            let scope = if name == "randomseed" { FunctionScope::FxMapRandomSeed } else { FunctionScope::FxMap };
            let frame = EvaluationContext {
                scope,
                position: [0.0; 2],
                size: [context.w as f32, context.h as f32],
                images: &[],
                image_formats: &[],
                tile: context.tile,
                variables: if modes {
                    &variables.modes
                } else if name == "randomseed" {
                    &seed_variables
                } else {
                    &variables.drawing
                },
            };
            let default = &parameter.default;
            let direct = function.and_then(|program| program.input_identifier()).filter(|n| !n.starts_with('$'));
            let binding = direct.filter(|n| frame.variables.contains_key(*n) == modes).and_then(|n| shader.binding(n, modes));
            let unbound = binding.is_none() && direct.is_some_and(|n| !frame.variables.contains_key(n));
            let mut computed = false;
            let (expression, kind) = if let Some(program) = function.filter(|_| !unbound) {
                computed = true;
                let kind = craft_material_document::ValueType::from_code(program.output_type())?;
                let random = match name {
                    "randomseed" => Some(FunctionRandom::uniform(0)),
                    "randominherited" => Some(FunctionRandom::image(0)),
                    _ => FunctionRandom::pattern(0, name),
                };
                let expression = if program.output_is_literal() {
                    // Validate folded tints at the same stage as runtime tints
                    // The image selector can suppress the stamp entirely
                    let value = if name == "opacity" {
                        program.evaluate_pattern_tint(&frame, &mut state, &mut FunctionRandom::default(), &|_, _, _, _| Ok(None))
                    } else {
                        program.evaluate_with_random(&frame, &mut state, &mut FunctionRandom::default())
                    }
                    .ok()?;
                    shader.constant(&value)?
                } else {
                    if let Some(random) = random {
                        let [a, b, uniform] = random.parameters();
                        let seed = if matches!(name, "randomseed" | "randominherited") { "incoming_seed" } else { "visit.seed" };
                        writeln!(body, "            begin_random({seed}, {a}u, {b}u, {uniform}u);").ok()?;
                    } else {
                        writeln!(body, "            restore_shared_random();").ok()?;
                    }
                    let name = shader.program(program, &frame, modes)?;
                    format!("{name}()")
                };
                (expression, kind)
            } else {
                let value = if unbound { default } else { node.parameters.get(name).unwrap_or(default) };
                (shader.constant(value)?, craft_material_document::ValueType::of(value)?)
            };
            use craft_material_document::ValueType::{Boolean, Float, Float2, Float4, Integer};
            let source = if name == "opacity" {
                match kind {
                    Float => format!("vec4f(1.0, 1.0, 1.0, {expression})"),
                    Float4 => expression,
                    _ => return None,
                }
            } else {
                let expected = craft_material_document::ValueType::of(default)?;
                match (expected, kind) {
                    (Float, Float) | (Float2, Float2) | (Integer, Integer) | (Boolean, Boolean) => expression,
                    (Boolean, Integer) => format!("({expression} != 0)"),
                    _ => return None,
                }
            };
            let source = if let Some(defined) = binding {
                let fallback = if name == "opacity" { "vec4f(1.0)".to_owned() } else { shader.constant(default)? };
                format!("select({fallback}, {source}, {defined})")
            } else {
                source
            };
            let field_name = if name == "switch" { "select_branch" } else { name };
            writeln!(body, "            let {field_name} = {source};").ok()?;
            if computed
                && function.is_some_and(|program| !program.output_is_literal())
                && !matches!(name, "randomseed" | "randominherited")
                && FunctionRandom::pattern(0, name).is_none()
            {
                writeln!(body, "            shared_random = random_state;").ok()?;
            }
            let width = match name {
                "opacity" => 0,
                _ => match kind {
                    Float => 1,
                    Float2 => 2,
                    _ => 0,
                },
            };
            if width > 0 {
                writeln!(body, "            if !finite{width}({name}) {{ invalid = true; }}").ok()?;
            }
            Some(())
        };
        writeln!(bodies, "            let incoming_seed = visit.seed;").ok()?;
        field("randomseed", &mut bodies)?;
        field("randominherited", &mut bodies)?;
        writeln!(
            bodies,
            "            visit.seed = select(0u, incoming_seed, randominherited) + bitcast<u32>(randomseed);\n            shared_random = visit.seed;"
        )
        .ok()?;
        match node.kind {
            PatternNodeKind::Dot => return None,
            PatternNodeKind::Switch => {
                field("switch", &mut bodies)?;
                writeln!(bodies, "            visit.node = select({}u, {}u, select_branch);", child(0), child(1)).ok()?;
                if fixed_switches.contains(&node.id) {
                    // The continuation is on top until the switch pushes its selected child
                    writeln!(bodies, "            if visit.node == 0u {{ state.empty_switch_{id} = 1u; if repeating {{ pending_count -= 1u; }} }}")
                        .ok()?;
                    writeln!(shader.scope_fields, "    empty_switch_{id}: u32,").ok()?;
                    shader.scope_bytes += 16;
                }
                writeln!(bodies, "            push(visit);").ok()?;
            }
            PatternNodeKind::Iterate => {
                field("numberadded", &mut bodies)?;
                writeln!(bodies, "            state.records[count - 1u].words[0] = u32(numberadded); if numberadded < 0 {{ invalid = true; }}")
                    .ok()?;
                if node.children.get(1).copied().flatten().is_some_and(|id| fixed_switches.contains(&id)) {
                    writeln!(bodies, "            if state.empty_switch_{} != 0u {{ state.records[count - 1u].words[0] = 0u; }}", child(1)).ok()?;
                }
                if child(1) != 0 {
                    writeln!(bodies, "            if state.records[count - 1u].words[0] > 0u {{ push(Visit(visit.center, visit.extent, visit.depth, 0u, iteration_seed(visit.seed), {}u, u32(numberadded) - 1u)); }}", child(1)).ok()?;
                }
                writeln!(bodies, "            visit.seed = incoming_seed;\n            visit.node = {}u;\n            push(visit);", child(0))
                    .ok()?;
            }
            PatternNodeKind::Quadrant => {
                field("patterntype", &mut bodies)?;

                // Opacity precedes branch placement in the CPU evaluator, even for an image with no wired slot
                writeln!(bodies, "            var draw_color = vec4f(0.0);\n            if patterntype != 0 {{").ok()?;
                field("opacity", &mut bodies)?;
                writeln!(bodies, "            draw_color = opacity;\n            }}").ok()?;
                field("branchoffset", &mut bodies)?;
                writeln!(bodies, "            let branch_center = stored_position(visit.center + stored_position(branchoffset));").ok()?;
                writeln!(bodies, "            if patterntype != 0 {{").ok()?;
                for name in ["frameoffset", "patternsize", "patternrotation", "patternsuppl", "blendingmode"] {
                    field(name, &mut bodies)?;
                }
                writeln!(bodies, "            var shape = patterntype;\n            var filtering = 0;\n            var premul = false;\n            if shape == 1 || (shape >= 256 && shape < {}) {{", 256 + MAX_IMAGE_INPUTS).ok()?;
                for name in ["imagefiltering", "imagepremul", "imageindex"] {
                    field(name, &mut bodies)?;
                }
                let runtime = functions.get(&(node.id, "imageindex")).and_then(|(program, _)| shader.runtime_selector(program, &variables.drawing));
                if let Some(condition) = &runtime {
                    writeln!(bodies, "            if {condition} {{").ok()?;

                    // Track whether a runtime selector actually executed, including those with no visible stamps
                    writeln!(bodies, "            runtime_selector = true;").ok()?;
                    if let Some(last) = slots.last() {
                        writeln!(bodies, "            shape = {};", last + 256).ok()?;
                        for &slot in slots.iter().rev() {
                            writeln!(bodies, "            if imageindex <= {slot} {{ shape = {}; }}", slot + 256).ok()?;
                        }
                    } else {
                        writeln!(bodies, "            shape = 0;").ok()?;
                    }
                    writeln!(bodies, "            }} else {{").ok()?;
                }
                writeln!(bodies, "            shape = select(0, select(imageindex + 256, max(shape, 256), imageindex == 0), imageindex >= 0);\n            if imageindex > 2147483391 {{ shape = 2147483647; }}").ok()?;
                if runtime.is_some() {
                    writeln!(bodies, "            }}").ok()?;
                }
                writeln!(bodies, "            filtering = imagefiltering;\n            premul = imagepremul;\n            }}").ok()?;
                writeln!(bodies, "            if shape != 0 {{").ok()?;
                if functions.contains_key(&(node.id, "opacity")) {
                    // Validate all computed lanes before discarding RGB, but only for an emitted stamp
                    // Computed NaN opacity can represent an undefined local. Raster rules discard its stamp
                    writeln!(
                        bodies,
                        "                if any((bitcast<vec4u>(draw_color) & vec4u(0x7fffffffu)) == vec4u(0x7f800000u)) {{ invalid = true; }}"
                    )
                    .ok()?;
                    if grayscale {
                        writeln!(bodies, "                draw_color = vec4f(1.0, 1.0, 1.0, draw_color.w);").ok()?;
                    }
                } else {
                    writeln!(bodies, "                if !finite4(draw_color) {{ invalid = true; }}").ok()?;
                    if grayscale {
                        let parameter = definition.params.iter().find(|p| p.id == "opacity")?;
                        let literal = node.parameters.get("opacity").unwrap_or(&parameter.default);
                        if craft_material_document::ValueType::of(literal) == Some(craft_material_document::ValueType::Float4) {
                            writeln!(bodies, "                let luminance = ((draw_color.x + draw_color.y) + draw_color.z) / 3.0;").ok()?;
                            writeln!(bodies, "                if !finite4(vec4f(luminance)) {{ invalid = true; }}").ok()?;
                            writeln!(bodies, "                draw_color = vec4f(1.0, 1.0, 1.0, luminance);").ok()?;
                        }
                    }
                }
                writeln!(bodies, "                stamp(branch_center + stored_position(frameoffset), patternsize * visit.extent, patternrotation, draw_color, shape, patternsuppl, blendingmode, filtering, premul, {literal_geometry});\n            }}\n            }}").ok()?;
                writeln!(bodies, "            visit.center = branch_center;").ok()?;
                if let Some(table) = &mut quadrants {
                    table.finish(&mut shader, id, std::mem::take(&mut bodies))?;
                    continue;
                }

                writeln!(bodies, "            quadrants(vec4u({}u, {}u, {}u, {}u));", child(0), child(1), child(2), child(3)).ok()?;
            }
        }
        writeln!(bodies, "        }}").ok()?;
    }

    // A branch queues at most three siblings, or one continuation for an iteration
    let capacity = u32::try_from(graph.nodes.len()).ok()?.checked_mul(3)?.checked_add(1)?;
    let state_bytes = u64::from(capacity) * 32 + 16 + u64::try_from(shader.scope_bytes).ok()?;
    let (entry, records, quadrant_groups) = if let Some((depth, mask)) = layout {
        // Each group owns three full levels, their connected leaves and its share of the prefix.
        // Every block except the first shares some ancestors with earlier blocks
        // A copy permutation spans the full tree and needs every record for ranking
        let group_limit = match super::resident_quadrants::copy_order(graph, depth) {
            super::CopyOrder::Traversal => 512,
            super::CopyOrder::Deep => 4096,
            _ => 1024,
        };
        let subtrees = 1_u32 << (2 * (depth - 3));
        shader.constants[0][QUADRANT_SUBTREES_WORD] = subtrees;
        let groups = subtrees.min(group_limit);
        let mut ancestors = groups;
        let mut visits = groups * (21 + 16 * mask.count_ones());
        for _ in 0..depth - 3 {
            ancestors = ancestors.div_ceil(4);
            visits += ancestors;
        }
        (include_str!("parallel_quadrants.wgsl"), visits + 1, groups)
    } else if shader.scope_bytes == 0 && matches!(repeated_leaf(graph), Some((_, false))) {
        (include_str!("parallel_iterations.wgsl"), records, 0)
    } else {
        (include_str!("serial_traversal.wgsl"), records, 0)
    };
    let traversal = include_str!("gpu_traversal.wgsl");
    let sampler = include_str!("../function/value_sampler.wgsl");
    let code = if let (Some(table), Some((depth, mask))) = (quadrants, layout) {
        table.emit(&mut shader, [root, depth, mask, quadrant_groups])?
    } else {
        let stack = include_str!("traversal_stack.wgsl").replace("// SCOPE_FIELDS", &shader.scope_fields);
        format!(
            "const RECORDS: u32 = {records}u;\nconst STACK_SIZE: u32 = {capacity}u;\nconst ROOT: u32 = {root}u;\n{stack}\nfn step(repeating: bool) {{ switch visit.node {{\n{bodies}\n default: {{ invalid = true; }}\n }} }}"
        )
    };
    let source = format!("const SEPARATE_CHILD_VARIABLES: bool = {separate_children};\n{traversal}\n{sampler}\n{}\n{code}\n{entry}", shader.source);
    Some(TraversalProgram {
        source: source.into(),
        constants: shader.constants,
        sampled_slots: shader.sampled_slots.into_iter().collect(),
        max_records: records,
        previous_records: Arc::new(std::sync::atomic::AtomicU32::new(records)),
        quadrant_groups,
        state_bytes,
    })
}

// Shared definitions allow each group to replay its own ancestor path. A partial
// last level keeps the original quadrant slots for offsets and seed advancement.
fn regular_quadrants(graph: &PatternGraph, ids: &BTreeMap<u32, u32>) -> Option<(u32, u32)> {
    let mut id = graph.root?;
    let mut mask = 15u32;
    for depth in 0..=10 {
        let node = graph.nodes.get((*ids.get(&id)? - 1) as usize)?;
        if node.kind != PatternNodeKind::Quadrant {
            return None;
        }
        if node.children.iter().all(Option::is_none) {
            return (depth >= 3).then_some((depth, mask));
        }
        if mask != 15 || node.children.len() != 4 {
            return None;
        }
        id = *node.children.iter().flatten().next()?;
        if node.children.as_slice() != [Some(id); 4] {
            // The four root branches may use distinct offsets or seeds if they
            // converge on the same grandchildren before the next descent
            if depth == 0 {
                let grandchildren = &graph.nodes.get((*ids.get(&id)? - 1) as usize)?.children;
                for child in &node.children {
                    let branch = graph.nodes.get((*ids.get(&(*child)?)? - 1) as usize)?;
                    if branch.kind != PatternNodeKind::Quadrant
                        || branch.children != *grandchildren
                        || branch.parameters.get("patterntype").is_some_and(|shape| shape.as_i32() != Some(0))
                    {
                        return None;
                    }
                }
                continue;
            }

            if node.children.iter().flatten().any(|&child| child != id) {
                return None;
            }
            mask = node.children.iter().enumerate().fold(0, |bits, (slot, child)| bits | (u32::from(child.is_some()) << slot));
            match (depth, mask.count_ones()) {
                (6, 3) => {}
                (7, 2) if super::resident_quadrants::copy_order(graph, 8) == super::CopyOrder::Paired => {}
                _ => return None,
            }
        }
    }
    None
}

// Only one repeated leaf may draw. A switch adds routing visits and can carry
// assignments between iterations, so it always uses the serial traversal
pub(super) fn repeated_leaf(graph: &PatternGraph) -> Option<(&craft_material_document::PatternNode, bool)> {
    let node = |id| graph.nodes.iter().find(|node| node.id == id);
    let root = node(graph.root?)?;
    if root.kind != PatternNodeKind::Iterate {
        return None;
    }

    let [None, Some(child)] = root.children.as_slice() else { return None };
    let repeated = node(*child)?;
    let switched = repeated.kind == PatternNodeKind::Switch;
    let leaf = if switched {
        let ([Some(id), None] | [None, Some(id)]) = repeated.children.as_slice() else { return None };
        node(*id)?
    } else {
        repeated
    };
    (leaf.kind == PatternNodeKind::Quadrant && leaf.children.iter().all(Option::is_none)).then_some((leaf, switched))
}

fn visit_bounds(graph: &PatternGraph) -> BTreeMap<u32, u32> {
    // Size only the next block. Iterative postorder also handles long chains of routing nodes
    let nodes: BTreeMap<_, _> = graph.nodes.iter().map(|n| (n.id, n)).collect();
    let mut bounds = BTreeMap::new();
    let Some(root) = graph.root else { return bounds };
    let mut pending = vec![(root, false)];
    while let Some((id, ready)) = pending.pop() {
        if bounds.contains_key(&id) {
            continue;
        }

        let node = nodes[&id];
        if !ready {
            pending.push((id, true));
            pending.extend(node.children.iter().flatten().map(|&id| (id, false)));
            continue;
        }

        let mut children = node.children.iter().map(|child| child.map_or(0u32, |id| bounds[&id]));
        let count = match node.kind {
            PatternNodeKind::Switch => children.max().unwrap_or_default(),
            PatternNodeKind::Iterate => {
                let count = match node.parameters.get("numberadded") {
                    Some(Value::Function(_)) => VISITS_PER_DISPATCH,
                    Some(value) => value.as_i32().unwrap_or_default().max(0) as u32,
                    None => 1,
                };
                children.next().unwrap_or_default().saturating_add(children.next().unwrap_or_default().saturating_mul(count))
            }
            _ => children.fold(0_u32, u32::saturating_add),
        };
        let count = count.saturating_add(1).min(VISITS_PER_DISPATCH);
        bounds.insert(id, count);
    }
    bounds
}

pub(super) fn decode(
    [x, y, w, h, rotation, r, g, b, a, depth, shape, variation, blend, filter, premul, literal]: [u32; TRAVERSAL_WORDS],
) -> PatternStamp {
    PatternStamp {
        center: [x, y].map(f32::from_bits),
        size: [w, h].map(f32::from_bits),
        rotation: f32::from_bits(rotation),
        color: [r, g, b, a].map(f32::from_bits),
        depth,
        pattern: shape as i32,
        variation: f32::from_bits(variation),
        blend: blend as i32,
        filtering: filter as i32,
        premultiplied: premul & 1 != 0,
        literal_geometry: literal & 1 != 0,
    }
}

#[cfg(test)]
#[path = "gpu_traversal.test.rs"]
mod tests;

#[cfg(test)]
#[cfg(not(target_arch = "wasm32"))]
#[path = "gpu_traversal_device.test.rs"]
mod device_tests;
