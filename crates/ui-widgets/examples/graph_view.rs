//! Profile normal scale and overview, with or without wires. Threads are unnecessary for this UI workload.
use craft_behavior::{CanvasTransform, SpatialLayout, keyed};
use craft_ui_widgets::{
    contract::{Props as _, ShowCollection as _},
    graph::{Node, NodeGraph, NodeId, NodeKind, PortRef, Wire},
    testing::Fixture,
};
use egui::{Pos2, Rect, Vec2};
use std::{cell::Cell, env, rc::Rc, time::Instant};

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
    let [count, ports, scale, connections] = args.as_slice() else { return Err("usage: graph_view <nodes> <ports> <zoom> <wired|unwired>".into()) };
    let count: u32 = count.parse()?;
    let ports: usize = ports.parse()?;
    let zoom: f32 = scale.parse()?;
    if count == 0 || ports < 2 || zoom <= 0.0 || !zoom.is_finite() {
        return Err("use positive node count, two or more ports, and positive finite zoom".into());
    }
    let ids: Vec<_> = (0..count).map(NodeId::new).collect();
    let mut rects: Vec<_> =
        (0..count).map(|i| Rect::from_min_size(Pos2::new((i % 40) as f32 * 145.0, (i / 40) as f32 * 100.0), Vec2::new(110.0, 72.0))).collect();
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
    let travel = Rc::new(Cell::new(0.0));
    let moves = travel.clone();
    let counter = Rc::new(Cell::new(0));
    let kind = Wide { calls: counter.clone(), ports };
    let start = Instant::now();
    let mut rig = Fixture::new(move |ui| {
        rects[0] = first.translate(Vec2::new(moves.get(), 0.0));
        layout.set(0, rects[0]);
        let kinds = vec![&kind as &dyn NodeKind; ids.len()];
        let source = keyed(&ids, |k: &NodeId| *k);
        let graph = NodeGraph::new(&rects, &kinds, &wires).label("Material graph").zoom(CanvasTransform::new(zoom, Vec2::ZERO));
        let dirty = [NodeId::new(0)];
        let graph = graph.geometry_changes(1, &dirty).row_layout(layout.clone());
        let _ = graph.show_items(ui, &source, &mut |id, _| Node::new(*id, &kind));
    });
    rig.settle();
    let open = start.elapsed();
    counter.set(0);
    let mut samples = Vec::new();
    for i in 1..=24 {
        travel.set((i % 12) as f32);
        let t = Instant::now();
        rig.frame(vec![]);
        samples.push(t.elapsed());
    }
    samples.sort();
    println!(
        "{count} nodes × {ports} ports, {connections}, zoom {zoom}: open {:.1} ms, move median {:.2} ms, p95 {:.2} ms, {} port position queries",
        open.as_secs_f64() * 1e3,
        samples[12].as_secs_f64() * 1e3,
        samples[22].as_secs_f64() * 1e3,
        counter.get()
    );
    Ok(())
}
