//! Alembic (`.abc` Ogawa) writer: every node as an `AbcGeom_Xform` with one matrix operation
//! and `.inherits` (plus `isNotConstantIdentity` when it is not always the identity, and
//! `.animChans` listing the matrix values that change when it is animated), every mesh as an
//! `AbcGeom_PolyMesh` below its node's transform (named `<node>Shape`), and the faces of each
//! material as an `AbcGeom_FaceSet` named after the material (one name per material in the file,
//! made unique when two materials share one).
//!
//! A mesh is written as positions `P` (32-bit floats, with `.selfBnds`), `.faceIndices` and
//! `.faceCounts` (wound clockwise, as Alembic winds them), per-corner normals `N` when every
//! corner has one, and per-corner indexed UVs `uv` from the first UV set (v flipped back to a
//! bottom-left origin) when every corner has one. Cameras, lights, skins, colours and morph
//! targets are not written.
//!
//! [`write_animated`] adds samples: the local transforms of some nodes and the positions of some
//! meshes at each of a list of times, on an acyclic time sampling. Topology, normals and UVs are
//! written once; a face set of an animated mesh repeats its faces at each time, on the clock of
//! its bounds. Every sample is stored (none is shared with the one before). An animated
//! property is on that time sampling even with a single sample.
//!
//! Sample keys are a 128-bit digest of the sample's bytes, so equal samples get equal keys; it
//! is not the MD5 digest other writers use. A property's digest also covers the times of its
//! time sampling. Each time sampling states the most samples a property written on it has.

use std::collections::{HashMap, HashSet};

use super::{DATA_BIT, KEY_BYTES, KIND, OBJECT_HASH_BYTES, OGAWA_MAGIC};
use crate::{Error, IDENTITY, Limits, Mat4, NONE, Result, Scene, too_large};

const BOOL: u32 = 0;
const U8: u32 = 1;
const U32: u32 = 5;
const I32: u32 = 6;
const F32: u32 = 10;
const F64: u32 = 11;
/// Archive and library versions, as the files this format was learned from carry them.
const FILE_VERSION: i32 = 0;
const LIBRARY_VERSION: i32 = 10709;
const XFORM: &str = "schema=AbcGeom_Xform_v3;schemaObjTitle=AbcGeom_Xform_v3:.xform";
const POLYMESH: &str = "schema=AbcGeom_PolyMesh_v1;schemaObjTitle=AbcGeom_PolyMesh_v1:.geom";
const FACESET: &str = "schema=AbcGeom_FaceSet_v1;schemaObjTitle=AbcGeom_FaceSet_v1:.faceset";
/// The time per cycle that marks an acyclic time sampling.
const ACYCLIC_PER_CYCLE: f64 = f64::MAX / 32.0;

/// What changes over time in an animated Alembic file.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Animated {
    /// The time of each sample in seconds, increasing.
    pub times: Vec<f64>,
    /// Per node (an index into [`Scene::nodes`]): its local transform at each time.
    pub transforms: Vec<(usize, Vec<Mat4>)>,
    /// Per mesh (an index into [`Scene::meshes`]): its positions at each time, as many as the
    /// mesh has.
    pub positions: Vec<(usize, Vec<Vec<[f64; 3]>>)>,
}

/// Write `scene` as an Alembic Ogawa file with one sample.
pub fn write(scene: &Scene, limits: &Limits) -> Result<Vec<u8>> {
    write_animated(scene, &Animated::default(), limits)
}

/// Write `scene` as an Alembic Ogawa file whose transforms and positions named in `animated`
/// change at `animated.times`. The output may be at most `limits.max_data_bytes`, the hierarchy
/// as deep as `limits.max_depth`, with `limits.max_nodes` nodes and `limits.max_meshes` meshes,
/// counted as reading counts them, else the result is an error.
pub fn write_animated(scene: &Scene, animated: &Animated, limits: &Limits) -> Result<Vec<u8>> {
    scene.validate()?;
    let bad = |m: String| Err(Error::Malformed(format!("{KIND}: {m}")));
    let frames = animated.times.len();
    if animated.times.iter().any(|t| !t.is_finite()) || animated.times.windows(2).any(|w| w[0] >= w[1]) {
        return bad("the sample times must be numbers that increase".into());
    }
    if frames == 0 && (!animated.transforms.is_empty() || !animated.positions.is_empty()) {
        return bad("animated transforms or positions need sample times".into());
    }
    let mut transforms: HashMap<usize, &[Mat4]> = HashMap::new();
    for (node, mats) in &animated.transforms {
        if *node >= scene.nodes.len() || mats.len() != frames || mats.iter().flatten().any(|v| !v.is_finite()) {
            return bad(format!("the transforms of node {node} need one finite matrix per sample time"));
        }
        transforms.insert(*node, mats);
    }
    let mut positions: HashMap<usize, &[Vec<[f64; 3]>]> = HashMap::new();
    for (mesh, frames_of) in &animated.positions {
        let count = scene.meshes.get(*mesh).map(|m| m.positions.len());
        if count.is_none()
            || frames_of.len() != frames
            || frames_of.iter().any(|f| Some(f.len()) != count || f.iter().flatten().any(|v| !v.is_finite()))
        {
            return bad(format!("the positions of mesh {mesh} need one full, finite set per sample time"));
        }
        positions.insert(*mesh, frames_of);
    }

    // The top object counts as a node, as it does when the file is read.
    let mut definition = ACYCLIC_PER_CYCLE.to_le_bytes().to_vec();
    definition.extend(f64s(animated.times.iter().copied()));
    let mut w = Writer {
        b: vec![0; 16],
        max: limits.max_data_bytes,
        visits: 1,
        meshes: 0,
        most: [0; 2],
        times_key: key(&definition),
        material_names: HashMap::new(),
        material_taken: Names::default(),
    };
    let ctx = Ctx { scene, limits, transforms, positions };
    let mut names = Names::default();
    let mut top = Vec::new();
    // Reading finds the top object at depth 0, so a root node is at depth 1.
    for &r in &scene.roots {
        let group = w.node(&ctx, r, 1)?;
        top.push((names.unique(&node_name(scene, r)), XFORM, group));
    }
    let top = w.object(Vec::new(), &top)?.group;

    // Each time sampling states the most samples of the properties written on it.
    let most = |n: usize| u32::try_from(n).map_err(|_| too_large(KIND, "too many samples"));
    let mut samplings = Vec::new();
    push_sampling(&mut samplings, most(w.most[STILL as usize])?, 1.0, &[0.0]);
    if frames > 0 {
        push_sampling(&mut samplings, most(w.most[ANIMATED as usize])?, ACYCLIC_PER_CYCLE, &animated.times);
    }
    let kids = [
        w.data(&FILE_VERSION.to_le_bytes())?,
        w.data(&LIBRARY_VERSION.to_le_bytes())?,
        top,
        w.data(b"_ai_Application=craft-mesh")?,
        w.data(&samplings)?,
        w.data(&[])?,
    ];
    let root = w.group(&kids)?;
    let mut b = w.b;
    b[..5].copy_from_slice(OGAWA_MAGIC);
    // Frozen (fully written), then the Ogawa version, then where the root group is.
    b[5] = 0xff;
    b[6..8].copy_from_slice(&[0, 1]);
    b[8..16].copy_from_slice(&root.to_le_bytes());
    Ok(b)
}

fn push_sampling(out: &mut Vec<u8>, most: u32, per_cycle: f64, times: &[f64]) {
    out.extend_from_slice(&most.to_le_bytes());
    out.extend_from_slice(&per_cycle.to_le_bytes());
    out.extend_from_slice(&(times.len() as u32).to_le_bytes());
    for t in times {
        out.extend_from_slice(&t.to_le_bytes());
    }
}

struct Ctx<'a> {
    scene: &'a Scene,
    limits: &'a Limits,
    transforms: HashMap<usize, &'a [Mat4]>,
    positions: HashMap<usize, &'a [Vec<[f64; 3]>]>,
}

/// Object names, unique among their siblings and without the path separator.
#[derive(Default)]
struct Names {
    /// The names taken so far.
    used: HashSet<String>,
    /// Per base name, the suffix to try next, so repeated names do not search from the start.
    next: HashMap<String, usize>,
}

impl Names {
    fn unique(&mut self, name: &str) -> String {
        let base: String = name.chars().map(|c| if c == '/' || c.is_control() { '_' } else { c }).collect();
        let base = if base.is_empty() { "object".to_string() } else { base };
        // A suffix is skipped only when another sibling took that exact name, so this ends
        // within as many tries as there are siblings.
        let mut n = self.next.get(&base).copied().unwrap_or(1);
        loop {
            let name = if n == 1 { base.clone() } else { format!("{base}_{n}") };
            n += 1;
            if self.used.insert(name.clone()) {
                self.next.insert(base, n);
                return name;
            }
        }
    }
}

fn node_name(scene: &Scene, index: usize) -> String {
    scene.nodes.get(index).map(|n| n.name.clone()).filter(|n| !n.is_empty()).unwrap_or_else(|| format!("node{index}"))
}

/// A property written into a compound: its header fields and its group.
struct P {
    name: String,
    meta: String,
    info: u32,
    samples: usize,
    /// Its time sampling: 0, the default, or 1, the sample times of [`Animated`].
    sampling: u32,
    group: u64,
    /// A digest of its content: its samples, or its header and the digests of its properties.
    hash: [u8; KEY_BYTES],
}

/// A written object: its group and a digest of its properties and children.
#[derive(Clone, Copy)]
struct Obj {
    group: u64,
    hash: [u8; KEY_BYTES],
}

/// The time sampling of a property: [`ANIMATED`] for one that changes at [`Animated::times`]
/// (even with a single sample), else the default.
const STILL: u32 = 0;
const ANIMATED: u32 = 1;

impl P {
    /// This property on time sampling `sampling`, which its header then names.
    fn on(mut self, sampling: u32) -> P {
        if sampling != STILL {
            self.info |= 0x100;
        }
        self.sampling = sampling;
        self
    }
}

struct Writer {
    b: Vec<u8>,
    max: usize,
    /// Objects written that reading counts against `max_nodes`, the top object included.
    visits: usize,
    /// `PolyMesh` objects written, which reading counts against `max_meshes`.
    meshes: usize,
    /// Per time sampling, the most samples of a property written on it.
    most: [usize; 2],
    /// A digest of the animated time sampling's times, part of the digest of every property on it.
    times_key: [u8; KEY_BYTES],
    /// The face-set name of each material, the same in every mesh.
    material_names: HashMap<usize, String>,
    material_taken: Names,
}

/// A 128-bit digest of a sample: two 64-bit FNV-1a hashes with different starting values.
fn key(raw: &[u8]) -> [u8; KEY_BYTES] {
    let mut out = [0u8; KEY_BYTES];
    for (slot, basis) in out.as_chunks_mut::<8>().0.iter_mut().zip([0xcbf2_9ce4_8422_2325u64, 0x6c62_272e_07bb_0142]) {
        let h = raw.iter().fold(basis, |h, b| (h ^ u64::from(*b)).wrapping_mul(0x0000_0100_0000_01b3));
        slot.copy_from_slice(&h.to_le_bytes());
    }
    out
}

fn f32s(v: impl IntoIterator<Item = f64>) -> Vec<u8> {
    v.into_iter().flat_map(|x| (x as f32).to_le_bytes()).collect()
}

/// Vectors (positions or normals, named by `what`) as 32-bit floats; a value too large for one
/// (which would become infinite) is an error.
fn checked_f32s(vectors: &[[f64; 3]], what: &str) -> Result<Vec<u8>> {
    let mut out = Vec::with_capacity(vectors.len() * 12);
    for x in vectors.iter().flatten() {
        let v = *x as f32;
        if !v.is_finite() {
            return Err(Error::Malformed(format!("{KIND}: {what} value {x} is too large for a 32-bit float")));
        }
        out.extend_from_slice(&v.to_le_bytes());
    }
    Ok(out)
}

/// Points as the 32-bit floats they are stored as.
fn as_stored(points: &[[f64; 3]]) -> Vec<[f64; 3]> {
    points.iter().map(|p| p.map(|v| f64::from(v as f32))).collect()
}

fn f64s(v: impl IntoIterator<Item = f64>) -> Vec<u8> {
    v.into_iter().flat_map(f64::to_le_bytes).collect()
}

fn i32s(v: &[i32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

fn u32s(v: &[u32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

/// The box around some points: min x, y, z, then max x, y, z.
fn bounds(points: &[[f64; 3]]) -> [f64; 6] {
    let mut b = [f64::INFINITY, f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];
    for p in points {
        for (a, v) in p.iter().enumerate() {
            b[a] = b[a].min(*v);
            b[a + 3] = b[a + 3].max(*v);
        }
    }
    if points.is_empty() { [0.0; 6] } else { b }
}

impl Writer {
    fn room(&self, more: usize) -> Result<()> {
        if self.b.len().saturating_add(more) > self.max {
            return Err(too_large(KIND, format!("the file would be larger than {} bytes", self.max)));
        }
        Ok(())
    }

    fn data(&mut self, bytes: &[u8]) -> Result<u64> {
        self.room(bytes.len().saturating_add(8))?;
        let at = self.b.len() as u64;
        self.b.extend_from_slice(&(bytes.len() as u64).to_le_bytes());
        self.b.extend_from_slice(bytes);
        Ok(at | DATA_BIT)
    }

    fn group(&mut self, children: &[u64]) -> Result<u64> {
        self.room(children.len().saturating_add(1).saturating_mul(8))?;
        let at = self.b.len() as u64;
        self.b.extend_from_slice(&(children.len() as u64).to_le_bytes());
        for c in children {
            self.b.extend_from_slice(&c.to_le_bytes());
        }
        Ok(at)
    }

    fn sample(&mut self, raw: &[u8]) -> Result<u64> {
        let mut v = Vec::with_capacity(KEY_BYTES + raw.len());
        v.extend_from_slice(&key(raw));
        v.extend_from_slice(raw);
        self.data(&v)
    }

    /// A still scalar (`array` false) or array property with one stored sample per entry of
    /// `samples` ([`P::on`] puts it on another time sampling).
    fn property(&mut self, name: &str, meta: &str, array: bool, pod: u32, extent: u32, samples: &[Vec<u8>]) -> Result<P> {
        let mut kids = Vec::with_capacity(samples.len() * 2);
        for raw in samples {
            kids.push(self.sample(raw)?);
            if array {
                // A one-dimensional array's dimensions follow from its length: an empty block.
                kids.push(self.data(&[])?);
            }
        }
        let group = self.group(&kids)?;
        let kind: u32 = if array { 2 } else { 1 };
        let mut info = kind | (2 << 2) | (pod << 4) | (extent << 12);
        if samples.len() == 1 {
            // A single sample is constant: the same value at every time.
            info |= 0x800;
        }
        let keys: Vec<u8> = samples.iter().map(Vec::as_slice).flat_map(key).collect();
        Ok(P { name: name.into(), meta: meta.into(), info, samples: samples.len(), sampling: STILL, group, hash: key(&keys) })
    }

    fn compound(&mut self, name: &str, meta: &str, props: Vec<P>) -> Result<P> {
        let mut header = Vec::new();
        let u32_of = |n: usize| u32::try_from(n).map_err(|_| too_large(KIND, "a name or count is too long"));
        for p in &props {
            let info = p.info | (0xff << 20);
            header.extend_from_slice(&info.to_le_bytes());
            if info & 3 != 0 {
                header.extend_from_slice(&u32_of(p.samples)?.to_le_bytes());
                if info & 0x100 != 0 {
                    header.extend_from_slice(&p.sampling.to_le_bytes());
                }
            }
            header.extend_from_slice(&u32_of(p.name.len())?.to_le_bytes());
            header.extend_from_slice(p.name.as_bytes());
            header.extend_from_slice(&u32_of(p.meta.len())?.to_le_bytes());
            header.extend_from_slice(p.meta.as_bytes());
        }
        let mut children: Vec<u64> = props.iter().map(|p| p.group).collect();
        children.push(self.data(&header)?);
        let group = self.group(&children)?;
        let mut digest = header;
        for p in &props {
            digest.extend_from_slice(&p.hash);
            if p.info & 3 != 0 {
                let most = &mut self.most[p.sampling as usize];
                *most = (*most).max(p.samples);
            }
            // The header names the time sampling by index only: the digest covers its times.
            if p.info & 0x100 != 0 {
                digest.extend_from_slice(&self.times_key);
            }
        }
        Ok(P { name: name.into(), meta: meta.into(), info: 2 << 2, samples: 0, sampling: STILL, group, hash: key(&digest) })
    }

    /// An object: its properties, then its children (name, metadata, object). Its header ends
    /// with a digest of its properties and one of its children (names, metadata and digests).
    fn object(&mut self, props: Vec<P>, children: &[(String, &str, Obj)]) -> Result<Obj> {
        let props = self.compound("", "", props)?;
        let mut header = Vec::new();
        let mut of_children = Vec::new();
        for (name, meta, child) in children {
            let name_len = u32::try_from(name.len()).map_err(|_| too_large(KIND, "an object name is too long"))?;
            let start = header.len();
            header.extend_from_slice(&name_len.to_le_bytes());
            header.extend_from_slice(name.as_bytes());
            header.push(0xff);
            header.extend_from_slice(&(meta.len() as u32).to_le_bytes());
            header.extend_from_slice(meta.as_bytes());
            of_children.extend_from_slice(&header[start..]);
            of_children.extend_from_slice(&child.hash);
        }
        let hashes = [props.hash, key(&of_children)].concat();
        debug_assert_eq!(hashes.len(), OBJECT_HASH_BYTES);
        header.extend_from_slice(&hashes);
        let mut kids = vec![props.group];
        kids.extend(children.iter().map(|c| c.2.group));
        kids.push(self.data(&header)?);
        Ok(Obj { group: self.group(&kids)?, hash: key(&hashes) })
    }

    /// Counts one more written object that reading makes a node of (an `Xform` or a `PolyMesh`),
    /// so a file that would not read back within `limits.max_nodes` is not written.
    fn count_node(&mut self, limits: &Limits) -> Result<()> {
        self.visits += 1;
        if self.visits > limits.max_nodes {
            return Err(too_large(KIND, format!("the file would have more than {} nodes", limits.max_nodes)));
        }
        Ok(())
    }

    fn node(&mut self, ctx: &Ctx, index: usize, depth: usize) -> Result<Obj> {
        if depth > ctx.limits.max_depth {
            return Err(too_large(KIND, format!("the hierarchy is deeper than {}", ctx.limits.max_depth)));
        }
        self.count_node(ctx.limits)?;
        let scene = ctx.scene;
        let node = scene.nodes.get(index).ok_or_else(|| Error::Malformed(format!("{KIND}: node {index} does not exist")))?;
        let (frames, sampling): (&[Mat4], u32) = match ctx.transforms.get(&index) {
            Some(frames) => (*frames, ANIMATED),
            None => (std::slice::from_ref(&node.transform), STILL),
        };
        if frames.iter().flatten().any(|v| !v.is_finite()) {
            return Err(Error::Malformed(format!("{KIND}: the transform of node {index} has a value that is not finite")));
        }
        let mats: Vec<Vec<u8>> = frames.iter().map(|m| f64s(m.iter().copied())).collect();
        // Every sample inherits its parent's transform.
        let inherits = vec![vec![1u8]; mats.len()];
        let mut props = vec![
            self.property(".inherits", "", false, BOOL, 1, &inherits)?.on(sampling),
            // One matrix operation (type 3), its sixteen values in each sample.
            self.property(".ops", "", false, U8, 1, &[vec![0x30]])?,
            self.property(".vals", "", false, F64, 16, &mats)?.on(sampling),
        ];
        // Its presence tells readers the transform is not always the identity.
        if sampling == ANIMATED || frames.iter().any(|m| *m != IDENTITY) {
            props.push(self.property("isNotConstantIdentity", "", false, BOOL, 1, &[vec![1u8]])?);
        }
        // Readers learn which matrix values change from `.animChans`, not from `.vals`.
        let changing: Vec<u32> = (0..16u32).filter(|&i| frames.iter().any(|m| m[i as usize] != frames[0][i as usize])).collect();
        if sampling == ANIMATED && !changing.is_empty() {
            props.push(self.property(".animChans", "", true, U32, 1, &[u32s(&changing)])?);
        }
        let xform = self.compound(".xform", "schema=AbcGeom_Xform_v3", props)?;

        let mut names = Names::default();
        let mut children = Vec::new();
        if let Some(m) = node.mesh {
            // Reading finds the mesh one level below its node.
            if depth + 1 > ctx.limits.max_depth {
                return Err(too_large(KIND, format!("the hierarchy is deeper than {}", ctx.limits.max_depth)));
            }
            let group = self.mesh(ctx, m)?;
            children.push((names.unique(&format!("{}Shape", node_name(scene, index))), POLYMESH, group));
        }
        for &c in &node.children {
            let group = self.node(ctx, c, depth + 1)?;
            children.push((names.unique(&node_name(scene, c)), XFORM, group));
        }
        self.object(vec![xform], &children)
    }

    fn mesh(&mut self, ctx: &Ctx, index: usize) -> Result<Obj> {
        self.count_node(ctx.limits)?;
        if self.meshes >= ctx.limits.max_meshes {
            return Err(too_large(KIND, format!("the file would have more than {} meshes", ctx.limits.max_meshes)));
        }
        self.meshes += 1;
        let scene = ctx.scene;
        let mesh = scene.meshes.get(index).ok_or_else(|| Error::Malformed(format!("{KIND}: mesh {index} does not exist")))?;
        if i32::try_from(mesh.positions.len()).is_err() {
            return Err(too_large(KIND, "more points than a 32-bit index reaches"));
        }
        let corners = || mesh.parts.iter().flat_map(|p| p.corners.iter());
        let uv_set = mesh.uv_sets.first();
        let has_normals = !mesh.normals.is_empty() && corners().all(|c| c.normal != NONE);
        let has_uvs = uv_set.is_some_and(|s| !s.is_empty()) && corners().all(|c| c.uv != NONE);
        let (mut indices, mut counts, mut normals, mut uv_indices) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        // Faces of each material, in the order the materials first appear, and where each
        // material is in that list.
        let mut sets: Vec<(usize, Vec<i32>)> = Vec::new();
        let mut slot_of: HashMap<usize, usize> = HashMap::new();
        let mut face = 0i32;
        for part in &mesh.parts {
            let slot = part.material.map(|m| {
                *slot_of.entry(m).or_insert_with(|| {
                    sets.push((m, Vec::new()));
                    sets.len() - 1
                })
            });
            for f in part.faces() {
                counts.push(i32::try_from(f.len()).map_err(|_| too_large(KIND, "a face has too many corners"))?);
                // Alembic winds faces clockwise.
                for c in f.iter().rev() {
                    indices.push(c.position as i32);
                    if has_normals {
                        normals.push(mesh.normals.get(c.normal as usize).copied().unwrap_or_default());
                    }
                    if has_uvs {
                        uv_indices.push(c.uv);
                    }
                }
                if let Some((_, faces)) = slot.and_then(|s| sets.get_mut(s)) {
                    faces.push(face);
                }
                face = face.checked_add(1).ok_or_else(|| too_large(KIND, "more faces than a 32-bit index reaches"))?;
            }
        }

        let (frames, sampling): (Vec<&[[f64; 3]]>, u32) = match ctx.positions.get(&index) {
            Some(f) => (f.iter().map(Vec::as_slice).collect(), ANIMATED),
            None => (vec![mesh.positions.as_slice()], STILL),
        };
        // Every sample holds 12 bytes a point: refuse before encoding any when they cannot all fit.
        self.room(frames.len().saturating_mul(mesh.positions.len().saturating_mul(12)))?;
        let points: Vec<Vec<u8>> = frames.iter().map(|f| checked_f32s(f, "position")).collect::<Result<_>>()?;
        // The bounds of the points as stored, rounded to 32-bit floats.
        let boxes: Vec<Vec<u8>> = frames.iter().map(|f| f64s(bounds(&as_stored(f)))).collect();
        let mut props = vec![
            self.property("P", "interpretation=point", true, F32, 3, &points)?.on(sampling),
            self.property(".faceIndices", "", true, I32, 1, &[i32s(&indices)])?,
            self.property(".faceCounts", "", true, I32, 1, &[i32s(&counts)])?,
            self.property(".selfBnds", "interpretation=box", false, F64, 6, &boxes)?.on(sampling),
        ];
        if has_normals {
            props.push(self.property("N", "geoScope=fvr;interpretation=normal", true, F32, 3, &[checked_f32s(&normals, "normal")?])?);
        }
        if let Some(set) = uv_set.filter(|_| has_uvs) {
            if set.iter().flatten().any(|v| !v.is_finite()) {
                return Err(Error::Malformed(format!("{KIND}: a UV value is not finite")));
            }
            // Readers take the scope from the values, so they carry it as well as the compound.
            let uv_vals = f32s(set.iter().flat_map(|[u, v]| [f64::from(*u), 1.0 - f64::from(*v)]));
            let vals = self.property(".vals", "geoScope=fvr;interpretation=vector", true, F32, 2, &[uv_vals])?;
            let ix = self.property(".indices", "", true, U32, 1, &[u32s(&uv_indices)])?;
            props.push(self.compound("uv", "geoScope=fvr;interpretation=vector;podName=float32_t;podExtent=2", vec![vals, ix])?);
        }
        let geom = self.compound(".geom", "schema=AbcGeom_PolyMesh_v1", props)?;

        let mut children = Vec::new();
        // A material whose part has no faces has no face set. Face sets are not counted against
        // `max_nodes` or `max_depth`: reading reads them with their mesh and neither counts them
        // nor descends into them.
        for (m, faces) in sets.iter().filter(|(_, faces)| !faces.is_empty()) {
            let name = self.material_name(scene, *m, ctx.limits)?;
            // On the clock of the bounds, with as many samples: the faces stay the same.
            let faces = self.property(".faces", "", true, I32, 1, &vec![i32s(faces); boxes.len()])?.on(sampling);
            // The mesh's bounds at every sample: they hold every face of the set.
            let bounds = self.property(".selfBnds", "interpretation=box", false, F64, 6, &boxes)?.on(sampling);
            let set = self.compound(".faceset", "schema=AbcGeom_FaceSet_v1", vec![faces, bounds])?;
            let group = self.object(vec![set], &[])?;
            children.push((name, FACESET, group));
        }
        self.object(vec![geom], &children)
    }

    /// The face-set name of material `m`: its own (or `material<m>`), unique in the file, and the
    /// same in every mesh, since reading merges face sets of one name into one material. Each new
    /// name is a material reading counts against `limits.max_materials`, so a file that would not
    /// read back within it is not written.
    fn material_name(&mut self, scene: &Scene, m: usize, limits: &Limits) -> Result<String> {
        if let Some(name) = self.material_names.get(&m) {
            return Ok(name.clone());
        }
        if self.material_names.len() >= limits.max_materials {
            return Err(too_large(KIND, format!("the file would have more than {} materials", limits.max_materials)));
        }
        let own = scene.materials.get(m).map(|mat| mat.name.clone()).filter(|n| !n.is_empty()).unwrap_or_else(|| format!("material{m}"));
        let name = self.material_taken.unique(&own);
        self.material_names.insert(m, name.clone());
        Ok(name)
    }
}
