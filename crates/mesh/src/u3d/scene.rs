//! Named U3D resources and the node DAG (ECMA-363 §§9.3, 9.5).
use super::{Budget, bits::Reader, large, malformed, mesh::AuthorMesh, push, reserve, resources::Resources, unsupported};
use crate::{Limits, Mat4, Node, Result, Scene};
use std::collections::{HashMap, HashSet, VecDeque};

struct RawNode {
    name: String,
    parents: Vec<(String, Mat4)>,
    mesh: Option<String>,
    visibility: u32,
}
#[derive(Default)]
pub(super) struct State {
    meshes: Vec<AuthorMesh>,
    mesh_ids: HashMap<String, usize>,
    nodes: Vec<RawNode>,
    node_ids: HashMap<String, usize>,
    resources: Resources,
    omitted_presentation: bool,
    skipped_animation: bool,
    skipped_extensions: bool,
    /// Names that New Object blocks declare: extension geometry such as free-form surfaces.
    extension_names: HashSet<String>,
}

impl State {
    pub fn consume(&mut self, kind: u32, r: &mut Reader<'_, '_>, limits: &Limits, chain: Option<(&str, u32)>) -> Result<()> {
        // §9.4.1.2 asks a loader to load what it can. Animation (§9.7.3, §9.7.4, §9.8.6) and
        // extension blocks (§9.4.5, §9.4.6) do not change the stored geometry, so they are
        // skipped and reported. Other geometry this reader cannot build remains an error.
        match kind {
            0xffff_ff43 | 0xffff_ff44 | 0xffff_ff56 => {
                self.skipped_animation = true;
                r.raw_rest()?;
                return Ok(());
            }
            // The file header was consumed separately. Later uses of its type are New Objects (§9.4.6).
            0xffff_ff16 | 0x0000_0100..=0x00ff_ffff => {
                self.skipped_extensions = true;
                // A New Object block names its object first. Clause 11 sends free-form surfaces
                // this way, as a model resource's geometry generator (§11.3, §11.5); a model that
                // uses one is refused as unsupported, not drawn without its geometry.
                if kind != 0xffff_ff16 {
                    let name = r.string()?;
                    for name in chain.filter(|(_, palette)| *palette == 1).map(|(chain, _)| chain.to_owned()).into_iter().chain([name]) {
                        r.budget.bytes(name.len() + 64)?;
                        self.extension_names.try_reserve(1).map_err(|_| large("extension name allocation"))?;
                        self.extension_names.insert(name);
                    }
                }
                r.raw_rest()?;
                return Ok(());
            }
            _ => {}
        }
        let palette = match kind {
            0xffff_ff21..=0xffff_ff24 => Some(0),
            0xffff_ff31 | 0xffff_ff3b | 0xffff_ff3c => Some(1),
            0xffff_ff55 | 0xffff_ff5c => Some(2),
            0xffff_ff45 | 0xffff_ff46 => chain.map(|(_, p)| p),
            0xffff_ff51..=0xffff_ff54 => None,
            _ => return Err(unsupported(format!("block type {kind:#010x}"))),
        };
        let name = r.string()?;
        if chain.is_some_and(|(chain_name, chain_palette)| chain_name != name || palette != Some(chain_palette)) {
            return Err(malformed("modifier name or palette differs from its chain"));
        }
        match kind {
            0xffff_ff45 | 0xffff_ff53..=0xffff_ff55 | 0xffff_ff5c => return self.resources.consume(kind, name, r, limits, chain.map(|(_, p)| p)),
            0xffff_ff51 | 0xffff_ff52 => {
                self.omitted_presentation = true;
                r.raw_rest()?;
            }
            0xffff_ff46 => {
                r.u32()?;
                r.u32()?;
                r.vector::<2>()?;
            } // explicitly reconstruct full resolution, not a runtime LOD
            0xffff_ff31 => {
                if self.mesh_ids.contains_key(&name) {
                    return Err(malformed("duplicate mesh declaration"));
                }
                if self.meshes.len() >= limits.max_meshes {
                    return Err(large("mesh count"));
                }
                r.budget.bytes(name.len() + 64)?;
                self.mesh_ids.try_reserve(1).map_err(|_| large("mesh name allocation"))?;
                self.mesh_ids.insert(name.clone(), self.meshes.len());
                let mesh = AuthorMesh::declaration(name, r, limits)?;
                push(&mut self.meshes, mesh, r.budget)?;
            }
            0xffff_ff3b | 0xffff_ff3c => {
                let index = self.mesh_ids.get(&name).copied().ok_or_else(|| malformed("continuation without a declaration"))?;
                let mesh = self.meshes.get_mut(index).ok_or_else(|| malformed("missing declared mesh"))?;
                if kind == 0xffff_ff3b {
                    mesh.base(r)?;
                } else {
                    mesh.progressive(r)?;
                }
            }
            0xffff_ff21..=0xffff_ff24 => {
                if self.node_ids.contains_key(&name) {
                    return Err(malformed("duplicate node"));
                }
                if self.nodes.len() >= limits.max_nodes {
                    return Err(large("node count"));
                }
                let n = r.u32()? as usize;
                if n > limits.max_nodes {
                    return Err(large("parent count"));
                }
                let mut parents = Vec::new();
                for _ in 0..n {
                    let parent = r.string()?;
                    let matrix = r.vector::<16>()?.map(f64::from);
                    if matrix[3] != 0.0 || matrix[7] != 0.0 || matrix[11] != 0.0 || matrix[15] != 1.0 {
                        return Err(unsupported("non-affine node transform"));
                    }
                    push(&mut parents, (parent, matrix), r.budget)?;
                }
                let mesh = if kind == 0xffff_ff22 { Some(r.string()?) } else { None };
                let visibility = if mesh.is_some() { r.u32()? } else { 0 };
                if visibility > 3 {
                    return Err(malformed("model visibility"));
                }
                if matches!(kind, 0xffff_ff23 | 0xffff_ff24) {
                    self.omitted_presentation = true;
                    r.raw_rest()?;
                }
                r.budget.bytes(name.len() + 64)?;
                self.node_ids.try_reserve(1).map_err(|_| large("node name allocation"))?;
                self.node_ids.insert(name.clone(), self.nodes.len());
                push(&mut self.nodes, RawNode { name, parents, mesh, visibility }, r.budget)?;
            }
            _ => return Err(unsupported("block")),
        }
        Ok(())
    }

    pub fn finish(mut self, limits: &Limits, budget: &mut Budget, units: Option<f64>) -> Result<Scene> {
        let mut scene = Scene::default();
        self.resources.resolve(&mut scene, limits, budget)?;
        if self.omitted_presentation {
            let message = "U3D artwork cameras and lights were not imported";
            budget.bytes(message.len())?;
            push(&mut scene.warnings, message.to_owned(), budget)?;
        }
        if self.skipped_animation {
            let message = "U3D animation and bone weights were not applied; the model is in its stored pose";
            budget.bytes(message.len())?;
            push(&mut scene.warnings, message.to_owned(), budget)?;
        }
        if self.skipped_extensions {
            let message = "U3D extension blocks were skipped";
            budget.bytes(message.len())?;
            push(&mut scene.warnings, message.to_owned(), budget)?;
        }
        if self.meshes.iter().any(|mesh| mesh.shading.iter().any(|s| s.colours & 2 != 0)) {
            let message = "U3D per-corner specular colours are not represented in the shared mesh";
            budget.bytes(message.len())?;
            push(&mut scene.warnings, message.to_owned(), budget)?;
        }
        if self.nodes.iter().any(|node| node.mesh.is_some() && matches!(node.visibility, 1 | 2)) {
            let message = "U3D front/back face visibility is retained in node metadata; the shared material draws both sides";
            budget.bytes(message.len())?;
            push(&mut scene.warnings, message.to_owned(), budget)?;
        }
        let mut palettes = Vec::new();
        for source in &self.meshes {
            let palette = self.resources.palette(&source.name, 1, source.shading.len(), budget)?.unwrap_or_default();
            self.resources.add_mesh(source, &palette, &mut scene, limits, budget)?;
            push(&mut palettes, palette, budget)?;
        }
        if let Some(units) = units {
            budget.bytes(256)?;
            scene.extras = Some(serde_json::json!({"u3d": {"metres_per_unit": units}}));
        }
        let mut indegrees = Vec::new();
        let mut graph = Vec::new();
        for raw in &self.nodes {
            // The default generator (§§8.2, 8.3.1) draws nothing. Keep the model node, its visibility and its children.
            let mut mesh = raw
                .mesh
                .as_ref()
                .filter(|name| !name.is_empty())
                .map(|name| {
                    self.mesh_ids.get(name).copied().ok_or_else(|| {
                        if self.extension_names.contains(name) {
                            unsupported("extension geometry such as free-form surfaces is not read")
                        } else {
                            malformed("node references an undefined mesh")
                        }
                    })
                })
                .transpose()?;
            if let Some(index) = mesh.filter(|_| raw.visibility != 0) {
                let source = self.meshes.get(index).ok_or_else(|| malformed("node mesh index"))?;
                // Compare what conversion uses. An unbound resource keeps authored colours, but
                // the shader's colour switch has no effect on a part without diffuse indices.
                if let Some(palette) = self.resources.palette(&raw.name, 0, source.shading.len(), budget)?
                    && palette.iter().zip(&source.shading).enumerate().any(|(i, (node, part))| {
                        let base = palettes.get(index).and_then(|p| p.get(i));
                        node.material != base.and_then(|a| a.material)
                            || (part.has_diffuse_corners && node.vertex_colours != base.is_none_or(|a| a.vertex_colours))
                    })
                {
                    if scene.meshes.len() >= limits.max_meshes {
                        return Err(large("instance material variants"));
                    }
                    mesh = Some(scene.meshes.len());
                    self.resources.add_mesh(source, &palette, &mut scene, limits, budget)?;
                }
            }
            budget.bytes(raw.name.len())?;
            let extras = if raw.mesh.is_some() {
                budget.bytes(256)?;
                Some(serde_json::json!({"u3d": {"visibility": raw.visibility}}))
            } else {
                None
            };
            push(&mut scene.nodes, Node { name: raw.name.clone(), mesh: mesh.filter(|_| raw.visibility != 0), extras, ..Node::default() }, budget)?;
            push(&mut indegrees, 0usize, budget)?;
            push(&mut graph, Vec::<usize>::new(), budget)?;
        }
        for (index, raw) in self.nodes.iter().enumerate() {
            for (parent, transform) in &raw.parents {
                budget.work(1)?;
                if scene.nodes.len() >= limits.max_nodes {
                    return Err(large("node placements"));
                }
                let edge = scene.nodes.len();
                let mut children = Vec::new();
                push(&mut children, index, budget)?;
                push(&mut scene.nodes, Node { transform: *transform, children, ..Node::default() }, budget)?;
                if parent.is_empty() {
                    push(&mut scene.roots, edge, budget)?;
                } else {
                    let parent_id = *self.node_ids.get(parent).ok_or_else(|| malformed("undefined parent node"))?;
                    let node = scene.nodes.get_mut(parent_id).ok_or_else(|| malformed("parent node index"))?;
                    push(&mut node.children, edge, budget)?;
                    if let Some(degree) = indegrees.get_mut(index) {
                        *degree += 1;
                    }
                    let children = graph.get_mut(parent_id).ok_or_else(|| malformed("parent graph index"))?;
                    push(children, index, budget)?;
                }
            }
        }
        // Kahn's algorithm also catches disconnected cycles: only walking the roots would miss them.
        let mut queue = VecDeque::new();
        budget.bytes(indegrees.len().saturating_mul(std::mem::size_of::<usize>()))?;
        queue.try_reserve_exact(indegrees.len()).map_err(|_| large("node queue allocation"))?;
        queue.extend(indegrees.iter().enumerate().filter_map(|(i, degree)| (*degree == 0).then_some(i)));
        let mut visited = 0;
        while let Some(index) = queue.pop_front() {
            visited += 1;
            for child in graph.get(index).into_iter().flatten() {
                budget.work(1)?;
                let degree = indegrees.get_mut(*child).ok_or_else(|| malformed("child graph index"))?;
                *degree = degree.checked_sub(1).ok_or_else(|| malformed("invalid node indegree"))?;
                if *degree == 0 {
                    queue.push_back(*child);
                }
            }
        }
        if visited != self.nodes.len() {
            return Err(malformed("cyclic node hierarchy"));
        }
        copy_shared_nodes(&mut scene, limits, budget)?;
        let mut stack = Vec::new();
        for root in &scene.roots {
            push(&mut stack, (*root, 0usize, crate::IDENTITY), budget)?;
        }
        while let Some((index, depth, parent)) = stack.pop() {
            budget.work(1)?;
            if depth > limits.max_depth {
                return Err(large("node hierarchy depth"));
            }
            let node = scene.nodes.get(index).ok_or_else(|| malformed("node index"))?;
            let world = crate::mat_mul(&parent, &node.transform);
            if world.iter().any(|v| !v.is_finite()) {
                return Err(malformed("node transforms overflow in world space"));
            }
            for child in &node.children {
                push(&mut stack, (*child, depth + 1, world), budget)?;
            }
        }
        let validation_work = budget.output[4]
            .checked_mul(3)
            .and_then(|n| n.checked_add(budget.output[3]))
            .and_then(|n| n.checked_add(scene.nodes.len()))
            .and_then(|n| scene.materials.len().checked_mul(16).and_then(|m| n.checked_add(m)))
            .ok_or_else(|| large("scene validation work"))?;
        budget.work(validation_work)?;
        scene.validate()?;
        Ok(scene)
    }
}

/// A node appears once for each appearance of each of its parents (§8.7). The first appearance
/// keeps the node and each later one gets a copy that shares its mesh, so that a scene node has
/// one parent, as glTF requires and as the 3MF and COLLADA readers place a repeated object.
fn copy_shared_nodes(scene: &mut Scene, limits: &Limits, budget: &mut Budget) -> Result<()> {
    let mut placed = Vec::new();
    reserve(&mut placed, scene.nodes.len(), budget)?;
    placed.resize(scene.nodes.len(), false);
    let mut parent = 0;
    // A copy joins the end of the list and names the same children, which are copied in their turn.
    while parent < scene.nodes.len() {
        for slot in 0..scene.nodes[parent].children.len() {
            let child = scene.nodes[parent].children[slot];
            if !std::mem::replace(&mut placed[child], true) {
                continue;
            }
            if scene.nodes.len() >= limits.max_nodes {
                return Err(large("node placements"));
            }
            let node = &scene.nodes[child];
            // The name, the links and, as in `finish`, 256 bytes for the visibility in `extras`.
            budget.bytes(node.name.len() + node.children.len() * std::mem::size_of::<usize>() + 256)?;
            let copy = node.clone();
            scene.nodes[parent].children[slot] = scene.nodes.len();
            push(&mut placed, true, budget)?;
            push(&mut scene.nodes, copy, budget)?;
        }
        parent += 1;
    }
    Ok(())
}
