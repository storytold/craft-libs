use super::*;
use craft_material_document::FunctionGraph;
use craft_texture::{Image, Kind};
use std::collections::BTreeSet;

fn options<'a>(functions: &'a PropertyPrograms<'a>, fixed_switches: &'a BTreeSet<u32>) -> TraversalOptions<'a> {
    TraversalOptions { functions, fixed_switches, opacity_depth: 0, separate_children: false, bound_draw: false }
}

#[test]
fn repeated_traversal_rebinds_seed_image_and_format_and_refreshes_folded_values() {
    let mut opacity = FunctionGraph::default();
    let uv = opacity.add_constant(Value::Float2([0.25, 0.75]));
    opacity.output = Some(opacity.add("samplelum", &[uv], Some(Value::Int2([0, 0]))));
    let mut graph = PatternGraph::with_root(PatternNodeKind::Quadrant);
    let node = &mut graph.nodes[0];
    node.parameters.insert("patterntype".into(), Value::Int(3));
    node.parameters.insert("opacity".into(), Value::Function(Box::new(opacity.clone())));
    let functions = PropertyPrograms::from([((node.id, "opacity"), (crate::function::compile(&opacity, 18).unwrap(), BTreeMap::new()))]);
    let first_input = [None, Some(Image::filled(4, 8, Kind::Gray, [0.5; 4]))];
    let second_input = [None, Some(Image::filled(8, 4, Kind::Gray, [0.25; 4]))];
    let first = CookContext {
        w: 16,
        h: 16,
        seed: 18,
        format: OutputFormat::F32,
        input_formats: &[OutputFormat::U8; 2],
        tile: true,
        inputs: &first_input,
        params: &BTreeMap::new(),
        resource: &|_| None,
        vars: &BTreeMap::from([("$randomseed".into(), Value::Int(18))]),
    };
    let second = CookContext {
        seed: 19,
        vars: &BTreeMap::from([("$randomseed".into(), Value::Int(19))]),
        inputs: &second_input,
        input_formats: &[OutputFormat::F32; 2],
        ..first
    };

    let fixed_switches = BTreeSet::new();
    let options = options(&functions, &fixed_switches);
    let original = plan(&first, &graph, &options, 32, &[]).unwrap();
    let edited = plan(&second, &graph, &options, 64, &[]).unwrap();
    assert!(Arc::ptr_eq(&original.source, &edited.source));
    assert_eq!(original.constants[0][0], first.seed);
    assert_eq!(edited.constants[0][0], second.seed);
    assert_eq!(original.constants[1..], edited.constants[1..]);
    assert_ne!(original.sampled_images[0].1.size(), edited.sampled_images[0].1.size());
    assert_eq!(edited.sampled_images[0].2, second.input_formats[1]);
    assert_ne!(original.visit_limit, edited.visit_limit);

    graph.nodes[0].parameters.insert("patterntype".into(), Value::Int(4));
    let changed = plan(&second, &graph, &options, 64, &[]).unwrap();
    let fresh = build(&second, &graph, &options, &[0]).unwrap();
    assert_ne!(changed.constants, edited.constants);
    assert_eq!(changed.constants[1..], fresh.constants[1..]);
    assert_eq!(changed.source, fresh.source);
}

#[test]
fn traversal_matches_renumbered_nodes_and_distinguishes_child_order() {
    let context = CookContext {
        w: 16,
        h: 16,
        seed: 1,
        format: OutputFormat::F32,
        input_formats: &[],
        tile: true,
        inputs: &[],
        params: &BTreeMap::new(),
        resource: &|_| None,
        vars: &BTreeMap::new(),
    };
    let (functions, fixed_switches) = Default::default();
    let options = options(&functions, &fixed_switches);
    let source = |graph: &PatternGraph| plan(&context, graph, &options, 32, &[]).unwrap().source;
    let mut graph = PatternGraph::with_root(PatternNodeKind::Quadrant);
    let child = graph.add(PatternNodeKind::Quadrant).unwrap();
    graph.nodes[0].children[0] = Some(child);
    let original = source(&graph);
    graph.root = Some(72);
    graph.nodes[0].id = 72;
    graph.nodes[1].id = 13;
    graph.nodes[0].children[0] = Some(13);
    assert!(Arc::ptr_eq(&original, &source(&graph)));

    graph.nodes[0].children.swap(0, 1);
    assert_ne!(original, source(&graph));
}

#[test]
fn regular_trees_reuse_the_pipeline_across_depth_and_per_level_edits() {
    let context = CookContext {
        w: 64,
        h: 64,
        seed: 1,
        format: OutputFormat::U16,
        input_formats: &[],
        tile: true,
        inputs: &[],
        params: &BTreeMap::new(),
        resource: &|_| None,
        vars: &BTreeMap::new(),
    };
    let (functions, fixed_switches) = Default::default();
    let options = options(&functions, &fixed_switches);
    let compile = |graph: &PatternGraph| build(&context, graph, &options, &[]).unwrap();
    let mut graph = PatternGraph::with_root(PatternNodeKind::Quadrant);
    for parent in 0..3 {
        let child = graph.add(PatternNodeKind::Quadrant).unwrap();
        graph.nodes[parent].children.fill(Some(child));
    }

    let original = compile(&graph);
    graph.nodes[1].parameters.insert("branchoffset".into(), Value::Float2([0.25, -0.25]));
    let edited = compile(&graph);
    let child = graph.add(PatternNodeKind::Quadrant).unwrap();
    graph.nodes[3].children.fill(Some(child));
    let deeper = compile(&graph);

    assert_eq!(original.source, edited.source);
    assert_ne!(original.constants, edited.constants);
    assert!(deeper.max_records > edited.max_records);
    assert_eq!(edited.source, deeper.source);
}

#[test]
fn a_quadrant_tree_that_exceeds_one_block_may_continue() {
    let context = CookContext {
        w: 64,
        h: 64,
        seed: 0,
        format: OutputFormat::U16,
        input_formats: &[],
        tile: true,
        inputs: &[],
        params: &BTreeMap::new(),
        resource: &|_| None,
        vars: &BTreeMap::new(),
    };
    let mut graph = PatternGraph::with_root(PatternNodeKind::Quadrant);
    let (functions, fixed_switches) = Default::default();
    let options = options(&functions, &fixed_switches);
    let depth: usize = 8;
    for parent in 0..depth {
        let child = graph.add(PatternNodeKind::Quadrant).unwrap();
        graph.nodes[parent].children.fill(Some(child));
        if parent == 2 {
            let job = plan(&context, &graph, &options, 128, &[]).unwrap();
            assert!(job.quadrant_groups > 0);
            assert!(!job.may_continue());
        }
    }
    let visits = (4_u32.pow(depth as u32 + 1) - 1) / 3;
    let job = plan(&context, &graph, &options, visits as usize, &[]).unwrap();
    assert!(job.quadrant_groups > 0);
    assert!(job.max_records - 1 < visits);
    assert!(job.may_continue());
}
