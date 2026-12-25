//! Unzoomed graph geometry survives pan, selection and frame boundaries. A wire's hull contains
//! even a folded cubic with both endpoints outside the viewport, and every corner of an orthogonal wire.
use super::{NodeGraph, NodeId, PortRef, Wire, WireRoute, route_controls, route_points};
use craft_behavior::SpatialLayout;
use egui::{Pos2, Rect};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, MutexGuard, OnceLock},
};

#[derive(Debug, Clone, Default)]
pub(super) struct GeometryStore(Arc<Mutex<Geometry>>);
impl GeometryStore {
    pub(super) fn get(&self) -> MutexGuard<'_, Geometry> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
}
/// A wire's path: the four points its route builds it on (`route_controls`) and, once asked for, its polyline.
#[derive(Debug, Default)]
struct Curve {
    route: WireRoute,
    controls: Option<[Pos2; 4]>,
    samples: OnceLock<Arc<[Pos2]>>,
}
impl Curve {
    fn new(route: WireRoute, controls: Option<[Pos2; 4]>) -> Self {
        Self { route, controls, samples: Default::default() }
    }
    /// The rect culling, hit-testing and the marquee find the wire by. A curve lies in its controls' hull, so its
    /// samples wait until the wire is painted or hit; an orthogonal wire's corners may stand past its controls (the
    /// detour of ends on one row), so they join it.
    fn bounds(&self) -> Rect {
        let Some(controls) = self.controls.as_ref() else { return Rect::NOTHING };
        let hull = Rect::from_points(controls);
        match self.route {
            WireRoute::Curve => hull,
            WireRoute::Orthogonal => self.points().map_or(hull, |corners| hull.union(Rect::from_points(corners))),
        }
    }
    fn points(&self) -> Option<&Arc<[Pos2]>> {
        let controls = self.controls?;
        Some(self.samples.get_or_init(|| route_points(self.route, controls).into()))
    }
}
pub(super) type IncomingPorts = Arc<HashMap<usize, (u64, PortRef)>>;

#[derive(Debug, Default)]
pub(super) struct Geometry {
    revision: Option<u64>,
    route: WireRoute,
    wires: Vec<Wire>,
    curves: Vec<Curve>,
    wire_bounds: SpatialLayout,
    pub(super) nodes: SpatialLayout,
    pub(super) incoming: HashMap<NodeId, IncomingPorts>,
    incident: HashMap<NodeId, Vec<usize>>,
    pub(super) by_id: HashMap<u64, usize>,
}
impl Geometry {
    pub(super) fn sync<E>(&mut self, graph: &NodeGraph<'_, E>) {
        let revision = graph.geometry_changes.map(|(r, _)| r);
        // A wire's look changes no geometry, so a change of look alone (the app highlighting other wires) keeps it.
        let same_ends = |a: &Wire, b: &Wire| a.id == b.id && a.from == b.from && a.to == b.to;
        let rebuild = self.nodes.rows().len() != graph.positions.len()
            || self.wires.len() != graph.wires.len()
            || self.route != graph.wire_route
            || if revision.is_some() { revision != self.revision } else { !self.wires.iter().zip(graph.wires).all(|(a, b)| same_ends(a, b)) };
        if rebuild {
            self.revision = revision;
            self.route = graph.wire_route;
            self.wires = graph.wires.to_vec();
            self.incoming.clear();
            self.incident.clear();
            self.by_id.clear();
            self.curves = graph
                .wires
                .iter()
                .enumerate()
                .map(|(i, wire)| {
                    self.by_id.insert(wire.id, i);
                    Arc::make_mut(self.incoming.entry(wire.to.node).or_default()).insert(wire.to.port, (wire.id, wire.from));
                    self.incident.entry(wire.from.node).or_default().push(i);
                    if wire.to.node != wire.from.node {
                        self.incident.entry(wire.to.node).or_default().push(i);
                    }
                    Curve::new(graph.wire_route, controls(graph, wire))
                })
                .collect();
            self.wire_bounds = SpatialLayout::new(self.curves.iter().map(Curve::bounds).collect());
            self.nodes = SpatialLayout::new(graph.positions.to_vec());
            return;
        }
        if let Some((_, dirty)) = graph.geometry_changes {
            let mut affected = Vec::new();
            for id in dirty {
                if let Some(rect) = graph.positions.get(id.0 as usize) {
                    self.nodes.set(id.0 as usize, *rect);
                }
                if let Some(wires) = self.incident.get(id) {
                    affected.extend_from_slice(wires);
                }
            }
            affected.sort_unstable();
            affected.dedup();
            for i in affected {
                self.update(i, controls(graph, &graph.wires[i]));
            }
        } else {
            for (i, rect) in graph.positions.iter().enumerate() {
                self.nodes.set(i, *rect);
            }
            for (i, w) in graph.wires.iter().enumerate() {
                self.update(i, controls(graph, w));
            }
        }
        self.revision = revision;
    }
    fn update(&mut self, i: usize, controls: Option<[Pos2; 4]>) {
        if self.curves[i].controls != controls {
            self.curves[i] = Curve::new(self.route, controls);
            self.wire_bounds.set(i, self.curves[i].bounds());
        }
    }
    pub(super) fn wires_in(&self, area: Rect) -> Vec<usize> {
        let mut hits = Vec::new();
        self.wire_bounds.intersecting(area, &mut hits);
        hits
    }
    pub(super) fn points(&self, i: usize) -> Option<&Arc<[Pos2]>> {
        self.curves.get(i)?.points()
    }
}
fn controls<E>(graph: &NodeGraph<'_, E>, wire: &Wire) -> Option<[Pos2; 4]> {
    let from = graph.port_in_body(Pos2::ZERO, wire.from)?;
    let to = graph.port_in_body(Pos2::ZERO, wire.to)?;
    Some(route_controls(graph.wire_route, from, graph.port_side(wire.from)?, to, graph.port_side(wire.to)?))
}
