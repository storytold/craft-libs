//! Profile normal scale and overview, with or without wires. Threads are unnecessary for this UI workload.
use craft_behavior::{CanvasTransform, Selection, SpatialLayout, keyed};
use craft_ui_widgets::{
    contract::{Bind, Props as _, ShowCollection as _},
    graph::{Node, NodeGraph, NodeId, NodeKind, PortRef, Wire},
    testing::Fixture,
};
use egui::{Pos2, Rect, Vec2};
use std::{cell::Cell, env, rc::Rc, time::Duration};

/// Document-space extent of each synthetic node in the profiling workload.
const NODE_SIZE: Vec2 = Vec2::new(110.0, 72.0);

struct Wide {
    calls: Rc<Cell<usize>>,
    ports: usize,
}
impl NodeKind for Wide {
    fn title(&self) -> &str {
        "Instance"
    }
    fn port_count(&self) -> usize {
        self.ports
    }
    fn port_name(&self, at: usize) -> String {
        format!("Socket {at}")
    }
    fn port_offset(&self, at: usize, size: Vec2) -> Vec2 {
        self.calls.set(self.calls.get() + 1);
        Vec2::new(if at == 0 { size.x } else { 0.0 }, size.y * (at as f32 + 1.0) / (self.ports + 1) as f32)
    }
}
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = env::args().skip(1).collect();
    let [count, ports, scale, connections, options @ ..] = args.as_slice() else {
        return Err("usage: graph_view <nodes> <ports> <zoom> <wired|unwired> [move|pan|zoom|select|delete|inspect] [access|no-access]".into());
    };
    let motion = options.first().map_or("move", String::as_str);
    let access = options.get(1).map_or("access", String::as_str);
    if options.len() > 2 || !matches!(motion, "move" | "pan" | "zoom" | "select" | "delete" | "inspect") || !matches!(access, "access" | "no-access")
    {
        return Err("unknown frame workload or accessibility setting".into());
    }
    let detailed = !options.is_empty();
    let count: u32 = count.parse()?;
    let ports: usize = ports.parse()?;
    let zoom: f32 = scale.parse()?;
    if count == 0 || ports < 2 || zoom <= 0.0 || !zoom.is_finite() {
        return Err("use positive node count, two or more ports, and positive finite zoom".into());
    }
    let ids: Vec<_> = (0..count).map(NodeId::new).collect();
    let mut rects: Vec<_> = (0..count).map(|i| Rect::from_min_size(Pos2::new((i % 40) as f32 * 145.0, (i / 40) as f32 * 100.0), NODE_SIZE)).collect();
    let wired = match connections.as_str() {
        "wired" => true,
        "unwired" => false,
        _ => return Err("expected wired or unwired".into()),
    };
    let wires: Vec<_> = (1..count)
        .filter(|_| wired)
        .map(|i| Wire::new(u64::from(i), PortRef::new(NodeId::new(i - 1), 0), PortRef::new(NodeId::new(i), ports - 1)))
        .collect();
    let first = rects[0];
    let mut layout = SpatialLayout::new(rects.clone());
    let travel = Rc::new(Cell::new(0usize));
    let moves = travel.clone();
    let counter = Rc::new(Cell::new(0));
    let kind = Wide { calls: counter.clone(), ports };
    let layout_time = Rc::new(Cell::new(Duration::ZERO));
    let measure_layout = layout_time.clone();
    let workload = motion.to_owned();
    #[cfg(not(target_arch = "wasm32"))]
    let phases = Rc::new(Cell::new(craft_ui_widgets::graph::timings::FrameWork::default()));
    #[cfg(not(target_arch = "wasm32"))]
    let frame_timings = phases.clone();
    let start = craft_ui_widgets::runtime::motion::now();
    let mut rig = Fixture::new(move |ui| {
        let motion = workload.as_str();
        let frame = moves.get();
        let distance = (frame % 12) as f32;
        let t = craft_ui_widgets::runtime::motion::now();
        let mut transform = CanvasTransform::new(zoom, Vec2::ZERO);
        let mut len = ids.len();
        let mut links = wires.len();
        match motion {
            "move" => {
                rects[0] = first.translate(Vec2::new(distance, 0.0));
                layout.set(0, rects[0]);
            }
            "pan" => transform = CanvasTransform::new(zoom, Vec2::splat(distance)),
            "zoom" => transform = CanvasTransform::new(zoom * (1.0 + distance / 100.0), Vec2::ZERO),
            "delete" => {
                len = len.saturating_sub(frame).max(1);
                // Remove the incident wire and a second independent selected wire each edit.
                links = links.saturating_sub(2 * frame);
                if layout.rows().len() != len {
                    layout = SpatialLayout::new(rects[..len].to_vec());
                }
            }
            _ => {}
        }
        measure_layout.set(measure_layout.get() + t.elapsed());
        let source = keyed(&ids[..len], |k: &NodeId| *k);
        let kinds = vec![&kind as &dyn NodeKind; len];
        let mut selection = Selection::single(ids[if motion == "select" { frame % len } else { 0 }]);
        let graph = NodeGraph::new(&rects[..len], &kinds, &wires[..links]).label("Material graph").zoom(transform);
        let graph = if motion == "select" { graph.selection(Bind::bound(&mut selection)) } else { graph };
        let dirty = [NodeId::new(0)];
        let revision = if motion == "delete" { len as u64 } else { 1 };
        let graph = graph.geometry_changes(revision, if motion == "move" { &dirty } else { &[] }).row_layout(layout.clone());
        #[cfg(not(target_arch = "wasm32"))]
        let graph = if detailed { graph.frame_timings(&frame_timings) } else { graph };
        let _ = graph.show_items(ui, &source, &mut |id, _| {
            let node = Node::new(*id, &kind);
            #[cfg(not(target_arch = "wasm32"))]
            let node = if detailed { node.frame_timings(&frame_timings) } else { node };
            node
        });
    });
    if access == "no-access" {
        rig.ctx().disable_accesskit();
    }
    if detailed {
        rig.record_paint();
    }
    rig.settle();
    if motion == "inspect" {
        let host = craft_ui_contract::runtime::windows::WindowHost::of(rig.ctx());
        let read = || host.access_tree(egui::ViewportId::ROOT).ok_or("no settled accessibility tree");
        let first = read()?;
        let keys = first.keys();
        let queries: Vec<_> =
            keys.iter().step_by((keys.len() / 64).max(1)).take(64).map(|&key| (key, first.name_of(key).map(str::to_owned))).collect();
        let mut snapshots = Vec::new();
        let mut lookups = Vec::new();
        for step in 0..35 {
            let start = craft_ui_widgets::runtime::motion::now();
            let snapshot = read()?;
            let fetch = start.elapsed();
            let start = craft_ui_widgets::runtime::motion::now();
            for (key, name) in &queries {
                assert_eq!(snapshot.name_of(*key), name.as_deref());
            }
            let inspect = start.elapsed();
            if step >= 4 {
                snapshots.push(fetch);
                lookups.push(inspect);
            }
        }
        for (label, mut samples) in [("snapshot", snapshots), ("names", lookups)] {
            samples.sort();
            println!(
                "{label},nodes={},names={},median-us={:.3},p95-us={:.3}",
                keys.len(),
                queries.len(),
                samples[15].as_secs_f64() * 1e6,
                samples[29].as_secs_f64() * 1e6
            );
        }
        return Ok(());
    }
    let _ = rig.take_paint();
    let open = start.elapsed();
    counter.set(0);
    let mut samples = Vec::new();
    let mut tessellation = Vec::new();
    let mut layout_samples = Vec::new();
    #[cfg(not(target_arch = "wasm32"))]
    let mut frame_samples = Vec::new();
    for i in 1..=24 {
        travel.set(i);
        layout_time.set(Duration::ZERO);
        let t = craft_ui_widgets::runtime::motion::now();
        #[cfg(not(target_arch = "wasm32"))]
        phases.take();
        rig.frame(vec![]);
        #[cfg(not(target_arch = "wasm32"))]
        if detailed {
            frame_samples.push(phases.take());
        }
        let paint = craft_ui_widgets::runtime::motion::now();
        if let Some(output) = rig.take_paint() {
            let _mesh = rig.ctx().tessellate(output.shapes, output.pixels_per_point);
        }
        tessellation.push(paint.elapsed());
        layout_samples.push(layout_time.get());
        samples.push(t.elapsed());
    }
    samples.sort();
    tessellation.sort();
    layout_samples.sort();
    println!(
        "{count} nodes × {ports} ports, {connections}, zoom {zoom}, {motion}, {access}: open {:.1} ms, median {:.2} ms, p95 {:.2} ms, {} port position queries",
        open.as_secs_f64() * 1e3,
        samples[12].as_secs_f64() * 1e3,
        samples[22].as_secs_f64() * 1e3,
        counter.get()
    );
    if detailed {
        let nodes = &rig.tree().update().nodes;
        let hidden_parents = nodes.iter().filter(|(_, node)| node.is_hidden() && !node.children().is_empty()).count();
        println!("accessibility nodes {}, hidden parents {hidden_parents}", nodes.len());
        println!(
            "host layout median/p95 {:.3}/{:.3} ms, CPU tessellation {:.3}/{:.3} ms",
            layout_samples[12].as_secs_f64() * 1e3,
            layout_samples[22].as_secs_f64() * 1e3,
            tessellation[12].as_secs_f64() * 1e3,
            tessellation[22].as_secs_f64() * 1e3
        );
        #[cfg(not(target_arch = "wasm32"))]
        for (label, mut values) in [
            ("geometry sync", frame_samples.iter().map(|p| p.geometry).collect::<Vec<_>>()),
            ("wire hit geometry", frame_samples.iter().map(|p| p.wire_hits).collect()),
            ("wire paint", frame_samples.iter().map(|p| p.wire_paint).collect()),
            ("node paint", frame_samples.iter().map(|p| p.node_paint).collect()),
            ("port accessibility declarations", frame_samples.iter().map(|p| p.port_access).collect()),
        ] {
            values.sort();
            println!("{label} median/p95 {:.3}/{:.3} ms", values[12].as_secs_f64() * 1e3, values[22].as_secs_f64() * 1e3);
        }
    }
    Ok(())
}
