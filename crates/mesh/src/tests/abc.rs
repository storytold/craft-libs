use super::*;
use crate::abc::{Animated, Timeline, read, read_at, timeline, write, write_animated};
use std::collections::HashSet;

const DATA_BIT: u64 = 1 << 63;
const OGAWA_MAGIC: &[u8] = b"Ogawa";
const KEY_BYTES: usize = 16;
const OBJECT_HASH_BYTES: usize = 32;
const F32: u32 = 10;
const I32: u32 = 6;
const U32: u32 = 5;
const U8: u32 = 1;
const F64: u32 = 11;

struct Writer {
    b: Vec<u8>,
}

impl Writer {
    fn new() -> Writer {
        Writer { b: vec![0; 16] }
    }

    fn data(&mut self, bytes: &[u8]) -> u64 {
        let at = self.b.len() as u64;
        self.b.extend_from_slice(&(bytes.len() as u64).to_le_bytes());
        self.b.extend_from_slice(bytes);
        at | DATA_BIT
    }

    fn group(&mut self, children: &[u64]) -> u64 {
        let at = self.b.len() as u64;
        self.b.extend_from_slice(&(children.len() as u64).to_le_bytes());
        for c in children {
            self.b.extend_from_slice(&c.to_le_bytes());
        }
        at
    }

    fn finish(mut self, root: u64) -> Vec<u8> {
        self.b[..5].copy_from_slice(OGAWA_MAGIC);
        self.b[5] = 0xff;
        self.b[6..8].copy_from_slice(&[0, 1]);
        self.b[8..16].copy_from_slice(&root.to_le_bytes());
        self.b
    }
}

struct P {
    name: &'static str,
    meta: String,
    info: u32,
    group: u64,
    /// Header fields of a scalar or array: samples, first and last changed, time sampling.
    samples: u32,
    changed: Option<(u32, u32)>,
    sampling: Option<u32>,
}

impl P {
    fn new(name: &'static str, meta: String, info: u32, group: u64) -> P {
        P { name, meta, info, group, samples: 1, changed: None, sampling: None }
    }
}

struct Abc {
    w: Writer,
}

impl Abc {
    fn sample(&mut self, raw: &[u8]) -> u64 {
        let mut v = vec![7u8; KEY_BYTES];
        v.extend_from_slice(raw);
        self.w.data(&v)
    }

    fn array(&mut self, name: &'static str, meta: &str, pod: u32, extent: u32, raw: &[u8]) -> P {
        let (d, dims) = (self.sample(raw), self.w.data(&[]));
        let group = self.w.group(&[d, dims]);
        P::new(name, meta.into(), 2 | (2 << 2) | (pod << 4) | (extent << 12), group)
    }

    /// An array property with one stored sample per entry of `stored`, `samples` in all.
    /// `header`: samples in all, the first and last that change, and the time sampling.
    fn array_samples(&mut self, name: &'static str, pod: u32, extent: u32, stored: &[Vec<u8>], header: (u32, (u32, u32), u32)) -> P {
        let (samples, changed, sampling) = header;
        let mut kids = Vec::new();
        for raw in stored {
            kids.push(self.sample(raw));
            kids.push(self.w.data(&[]));
        }
        let group = self.w.group(&kids);
        let info = 2 | (2 << 2) | (pod << 4) | (extent << 12) | 0x100 | 0x200;
        P { samples, changed: Some(changed), sampling: Some(sampling), ..P::new(name, String::new(), info, group) }
    }

    fn scalar(&mut self, name: &'static str, pod: u32, extent: u32, raw: &[u8]) -> P {
        let d = self.sample(raw);
        let group = self.w.group(&[d]);
        P::new(name, String::new(), 1 | (2 << 2) | (pod << 4) | (extent << 12), group)
    }

    fn compound(&mut self, name: &'static str, meta: &str, props: Vec<P>) -> P {
        let mut header = Vec::new();
        for p in &props {
            let info = p.info | (0xff << 20);
            header.extend_from_slice(&info.to_le_bytes());
            if info & 3 != 0 {
                header.extend_from_slice(&p.samples.to_le_bytes());
                if let Some((first, last)) = p.changed {
                    header.extend_from_slice(&first.to_le_bytes());
                    header.extend_from_slice(&last.to_le_bytes());
                }
                if let Some(ts) = p.sampling {
                    header.extend_from_slice(&ts.to_le_bytes());
                }
            }
            header.extend_from_slice(&(p.name.len() as u32).to_le_bytes());
            header.extend_from_slice(p.name.as_bytes());
            header.extend_from_slice(&(p.meta.len() as u32).to_le_bytes());
            header.extend_from_slice(p.meta.as_bytes());
        }
        let mut children: Vec<u64> = props.iter().map(|p| p.group).collect();
        children.push(self.w.data(&header));
        let group = self.w.group(&children);
        P::new(name, meta.into(), 2 << 2, group)
    }

    fn object(&mut self, props: Vec<P>, children: &[(&str, &str, u64)]) -> u64 {
        let props = self.compound("", "", props).group;
        let mut header = Vec::new();
        for (name, meta, _) in children {
            header.extend_from_slice(&(name.len() as u32).to_le_bytes());
            header.extend_from_slice(name.as_bytes());
            if meta.is_empty() {
                header.push(1);
            } else {
                header.push(0xff);
                header.extend_from_slice(&(meta.len() as u32).to_le_bytes());
                header.extend_from_slice(meta.as_bytes());
            }
        }
        header.extend_from_slice(&[0; OBJECT_HASH_BYTES]);
        let mut kids = vec![props];
        kids.extend(children.iter().map(|c| c.2));
        kids.push(self.w.data(&header));
        self.w.group(&kids)
    }

    fn archive(self, top: u64, indexed_meta: &[&str]) -> Vec<u8> {
        self.archive_timed(top, indexed_meta, &[])
    }

    fn archive_timed(mut self, top: u64, indexed_meta: &[&str], samplings: &[u8]) -> Vec<u8> {
        let mut im = Vec::new();
        for m in indexed_meta {
            im.push(m.len() as u8);
            im.extend_from_slice(m.as_bytes());
        }
        let kids = [
            self.w.data(&0i32.to_le_bytes()),
            self.w.data(&10709i32.to_le_bytes()),
            top,
            self.w.data(b"_ai_Application=test"),
            self.w.data(samplings),
            self.w.data(&im),
        ];
        let root = self.w.group(&kids);
        self.w.finish(root)
    }
}

fn f32s(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

fn i32s(v: &[i32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

fn sample_file() -> Vec<u8> {
    let mut a = Abc { w: Writer::new() };
    let p = f32s(&[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 2.0, 0.0, 0.0, 0.0, 1.0, 0.0, 1.0, 1.0, 0.0, 2.0, 1.0, 0.0]);
    let indices = i32s(&[0, 3, 4, 1, 1, 4, 5, 2]);
    let counts = i32s(&[4, 4]);
    let pp = a.array("P", "interpretation=point", F32, 3, &p);
    let fi = a.array(".faceIndices", "", I32, 1, &indices);
    let fc = a.array(".faceCounts", "", I32, 1, &counts);
    let vals = a.array(".vals", "", F32, 2, &f32s(&[0.0, 0.0, 0.5, 0.0, 1.0, 0.0, 0.0, 1.0, 0.5, 1.0, 1.0, 1.0]));
    let uvi = a.array(".indices", "", U32, 1, &i32s(&[0, 3, 4, 1, 1, 4, 5, 2]));
    let uv = a.compound("uv", "geoScope=fvr;podName=float32_t;podExtent=2", vec![vals, uvi]);
    let n = a.array("N", "geoScope=vtx", F32, 3, &f32s(&[0.0, 0.0, 1.0].repeat(6)));
    let geom = a.compound(".geom", "schema=AbcGeom_PolyMesh_v1", vec![pp, fi, fc, uv, n]);
    let left_faces = a.array(".faces", "", I32, 1, &i32s(&[0]));
    let left_fs = a.compound(".faceset", "schema=AbcGeom_FaceSet_v1", vec![left_faces]);
    let left = a.object(vec![left_fs], &[]);
    let right_faces = a.array(".faces", "", I32, 1, &i32s(&[1]));
    let right_fs = a.compound(".faceset", "schema=AbcGeom_FaceSet_v1", vec![right_faces]);
    let right = a.object(vec![right_fs], &[]);
    let fs_meta = "schema=AbcGeom_FaceSet_v1;schemaObjTitle=AbcGeom_FaceSet_v1:.faceset";
    let mesh = a.object(vec![geom], &[("left", fs_meta, left), ("right", fs_meta, right)]);
    let ops = a.scalar(".ops", U8, 2, &[0x10, 0x00]);
    let xv: Vec<u8> = [1.0f64, 2.0, 3.0, 2.0, 2.0, 2.0].iter().flat_map(|x| x.to_le_bytes()).collect();
    let vals = a.scalar(".vals", F64, 6, &xv);
    let xform = a.compound(".xform", "schema=AbcGeom_Xform_v3", vec![ops, vals]);
    let xf = a.object(vec![xform], &[("stripShape", "schema=AbcGeom_PolyMesh_v1;schemaObjTitle=AbcGeom_PolyMesh_v1:.geom", mesh)]);
    let top = a.object(vec![], &[("strip", "schema=AbcGeom_Xform_v3", xf)]);
    a.archive(top, &["schema=AbcGeom_PolyMesh_v1"])
}

#[test]
fn reads_polymesh_xform_face_sets_and_uvs() {
    let scene = read(&sample_file(), &Limits::default()).unwrap();
    scene.validate().unwrap();
    assert_eq!(scene.materials.iter().map(|m| m.name.as_str()).collect::<Vec<_>>(), ["left", "right"]);
    assert_eq!(scene.meshes.len(), 1);
    assert_eq!(scene.meshes[0].name, "strip");
    assert_eq!(scene.meshes[0].triangle_count(), 4);
    let inst = scene.instances(&Limits::default()).unwrap();
    assert_eq!(inst.len(), 1);
    let p0 = transform_point(&inst[0].1, scene.meshes[0].positions[0]);
    assert_eq!(p0, [1.0, 2.0, 3.0]);
}

#[test]
fn hdf5_returns_unsupported() {
    let err = read(b"\x89HDF\r\n\x1a\n rest", &Limits::default()).unwrap_err();
    assert!(matches!(err, Error::Unsupported(_)));
}

#[test]
fn hammer_never_panics() {
    hammer(&sample_file(), &|b| read(b, &Limits::default()));
}

// ---- time samples ----

/// A quad whose `P` has five samples but stores three: sample 0, then the two that change
/// (2 and 3); samples 1 and 4 repeat their neighbours. Time sampling 1 is uniform: a quarter of
/// a second per cycle, starting at 1 s.
fn sampled_file() -> Vec<u8> {
    let mut a = Abc { w: Writer::new() };
    let quad = |x: f32| f32s(&[x, 0.0, 0.0, x + 1.0, 0.0, 0.0, x + 1.0, 1.0, 0.0, x, 1.0, 0.0]);
    let pp = a.array_samples("P", F32, 3, &[quad(0.0), quad(2.0), quad(3.0)], (5, (2, 3), 1));
    let fi = a.array(".faceIndices", "", I32, 1, &i32s(&[0, 1, 2, 3]));
    let fc = a.array(".faceCounts", "", I32, 1, &i32s(&[4]));
    let geom = a.compound(".geom", "schema=AbcGeom_PolyMesh_v1", vec![pp, fi, fc]);
    let mesh = a.object(vec![geom], &[]);
    let top = a.object(vec![], &[("quad", "schema=AbcGeom_PolyMesh_v1", mesh)]);
    let mut ts = Vec::new();
    for (most, per_cycle, times) in [(1u32, 1.0f64, vec![0.0f64]), (5, 0.25, vec![1.0])] {
        ts.extend_from_slice(&most.to_le_bytes());
        ts.extend_from_slice(&per_cycle.to_le_bytes());
        ts.extend_from_slice(&(times.len() as u32).to_le_bytes());
        ts.extend(times.iter().flat_map(|t| t.to_le_bytes()));
    }
    a.archive_timed(top, &[], &ts)
}

#[test]
fn samples_that_are_not_stored_repeat_their_neighbours() {
    let bytes = sampled_file();
    let x_at = |i: usize| read_at(&bytes, &Limits::default(), i).unwrap().meshes[0].positions[0][0];
    assert_eq!([0, 1, 2, 3, 4, 9].map(x_at), [0.0, 0.0, 2.0, 3.0, 3.0, 3.0]);
    assert_eq!(read(&bytes, &Limits::default()).unwrap(), read_at(&bytes, &Limits::default(), 0).unwrap());
    assert_eq!(timeline(&bytes, &Limits::default()).unwrap(), Timeline { samples: 5, times: vec![1.0, 1.25, 1.5, 1.75, 2.0] });
}

#[test]
fn a_still_file_has_one_sample_at_time_zero() {
    assert_eq!(timeline(&sample_file(), &Limits::default()).unwrap(), Timeline { samples: 1, times: vec![0.0] });
}

#[test]
fn sampled_reading_never_panics() {
    hammer(&sampled_file(), &|b| read_at(b, &Limits::default(), 3));
    hammer(&sampled_file(), &|b| timeline(b, &Limits::default()).map(|_| Scene::default()));
}

// ---- writing ----

/// A face's material name and, per corner, its world position, normal and UV.
type Face = (Option<String>, Vec<([f64; 3], [f64; 3], [f32; 2])>);

fn material(name: &str) -> Material {
    Material { name: name.into(), ..Material::default() }
}

/// A quad (material "red") and a triangle (material "blue") with normals and UVs, under a
/// node moved and scaled, under a root moved again.
fn written_scene() -> Scene {
    let positions = vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 1.0, 0.0], [0.0, 1.0, 0.0], [2.0, 0.0, 0.0]];
    let normals = vec![[0.0, 0.0, 1.0], [0.0, 1.0, 0.0]];
    let uvs = vec![[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0], [0.5, 0.25]];
    let corner = |p: u32, n: u32, uv: u32| Corner { position: p, normal: n, uv };
    let quad = Part {
        material: Some(0),
        face_sizes: vec![4],
        corners: vec![corner(0, 0, 0), corner(1, 0, 1), corner(2, 0, 2), corner(3, 0, 3)],
        ..Part::default()
    };
    let tri = Part { material: Some(1), corners: vec![corner(1, 1, 1), corner(4, 1, 4), corner(2, 1, 2)], ..Part::default() };
    let mesh = Mesh { name: "plate".into(), positions, normals, uv_sets: vec![uvs], parts: vec![quad, tri], ..Mesh::default() };
    let mut child = Node { name: "plate".into(), mesh: Some(0), ..Node::default() };
    child.transform = [2.0, 0.0, 0.0, 0.0, 0.0, 2.0, 0.0, 0.0, 0.0, 0.0, 2.0, 0.0, 1.0, 2.0, 3.0, 1.0];
    let mut root = Node { name: "rig/top".into(), children: vec![1], ..Node::default() };
    root.transform[13] = 10.0;
    Scene { meshes: vec![mesh], materials: vec![material("red"), material("blue")], nodes: vec![root, child], roots: vec![0], ..Scene::default() }
}

/// Every face of every placed mesh as world positions, normals and UVs per corner, in order.
fn faces(scene: &Scene) -> Vec<Face> {
    let mut out = Vec::new();
    for (m, world) in scene.instances(&Limits::default()).unwrap() {
        let mesh = &scene.meshes[m];
        for part in &mesh.parts {
            let material = part.material.map(|i| scene.materials[i].name.clone());
            for f in part.faces() {
                let corners = f
                    .iter()
                    .map(|c| {
                        (
                            transform_point(&world, mesh.positions[c.position as usize]),
                            mesh.normals[c.normal as usize],
                            mesh.uv_sets[0][c.uv as usize],
                        )
                    })
                    .collect();
                out.push((material.clone(), corners));
            }
        }
    }
    out
}

fn close(a: &[Face], b: &[Face]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|((ma, ca), (mb, cb))| {
            ma == mb
                && ca.len() == cb.len()
                && ca.iter().zip(cb).all(|(x, y)| {
                    x.0.iter().zip(y.0).all(|(p, q)| (p - q).abs() < 1e-5)
                        && x.1.iter().zip(y.1).all(|(p, q)| (p - q).abs() < 1e-6)
                        && x.2.iter().zip(y.2).all(|(p, q)| (p - q).abs() < 1e-6)
                })
        })
}

#[test]
fn a_written_scene_reads_back_with_its_faces_materials_normals_and_uvs() {
    let scene = written_scene();
    let bytes = write(&scene, &Limits::default()).unwrap();
    let back = read(&bytes, &Limits::default()).unwrap();
    back.validate().unwrap();
    assert!(close(&faces(&back), &faces(&scene)), "{:?}\nvs\n{:?}", faces(&back), faces(&scene));
    assert_eq!(back.materials.iter().map(|m| m.name.as_str()).collect::<Vec<_>>(), ["red", "blue"]);
    // The node names stay (a slash, Alembic's path separator, becomes an underscore).
    let names: Vec<&str> = back.nodes.iter().map(|n| n.name.as_str()).collect();
    assert!(names.contains(&"rig_top") && names.contains(&"plate"), "{names:?}");
    assert_eq!(timeline(&bytes, &Limits::default()).unwrap(), Timeline { samples: 1, times: vec![0.0] });
}

#[test]
fn an_animated_scene_reads_back_at_every_sample() {
    let scene = written_scene();
    let moved = |dx: f64| scene.meshes[0].positions.iter().map(|p| [p[0] + dx, p[1], p[2]]).collect::<Vec<_>>();
    let lift = |y: f64| {
        let mut m = scene.nodes[0].transform;
        m[13] = y;
        m
    };
    let animated = Animated {
        times: vec![0.0, 0.5, 1.25],
        transforms: vec![(0, vec![lift(0.0), lift(1.0), lift(2.0)])],
        positions: vec![(0, vec![moved(0.0), moved(1.0), moved(3.0)])],
    };
    let bytes = write_animated(&scene, &animated, &Limits::default()).unwrap();
    assert_eq!(timeline(&bytes, &Limits::default()).unwrap(), Timeline { samples: 3, times: vec![0.0, 0.5, 1.25] });
    for (i, (dx, y)) in [(0.0, 0.0), (1.0, 1.0), (3.0, 2.0)].into_iter().enumerate() {
        let back = read_at(&bytes, &Limits::default(), i).unwrap();
        let (m, world) = back.instances(&Limits::default()).unwrap()[0];
        let p0 = transform_point(&world, back.meshes[m].positions[0]);
        // The child's scale of 2 and offset (1, 2, 3) apply to the moved point, then the lift.
        assert_eq!(p0, [1.0 + 2.0 * dx, 2.0 + y, 3.0], "sample {i}");
    }
    // Past the last sample, the last one.
    assert_eq!(read_at(&bytes, &Limits::default(), 99).unwrap(), read_at(&bytes, &Limits::default(), 2).unwrap());
    hammer(&bytes, &|b| read_at(b, &Limits::default(), 1));
}

#[test]
fn the_writer_refuses_what_it_cannot_write_and_stays_in_its_limits() {
    let scene = written_scene();
    let limits = Limits::default();
    let times = |t: Vec<f64>| Animated { times: t, ..Animated::default() };
    for bad in [times(vec![0.0, 0.0]), times(vec![1.0, f64::NAN]), Animated { transforms: vec![(0, vec![IDENTITY])], ..Animated::default() }] {
        assert!(matches!(write_animated(&scene, &bad, &limits), Err(Error::Malformed(_))), "{bad:?}");
    }
    let short = Animated { times: vec![0.0, 1.0], positions: vec![(0, vec![scene.meshes[0].positions.clone()])], ..Animated::default() };
    assert!(write_animated(&scene, &short, &limits).is_err());
    let missing = Animated { times: vec![0.0], transforms: vec![(7, vec![IDENTITY])], ..Animated::default() };
    assert!(write_animated(&scene, &missing, &limits).is_err());
    // Output size and hierarchy are bounded: a node that is its own child stops at the limits.
    assert!(matches!(write(&scene, &Limits { max_data_bytes: 256, ..limits.clone() }), Err(Error::TooLarge(_))));
    let mut looped = scene.clone();
    looped.nodes[1].children.push(1);
    assert!(matches!(write(&looped, &limits), Err(Error::TooLarge(_))));
    // Siblings get names of their own.
    let mut twins = Scene::from_meshes(vec![tri_mesh(), tri_mesh(), tri_mesh()], Vec::new());
    for (n, name) in twins.nodes.iter_mut().zip(["a", "a", "a_2"]) {
        n.name = name.into();
    }
    let back = read(&write(&twins, &limits).unwrap(), &limits).unwrap();
    let mut names: Vec<String> = back.roots.iter().map(|r| back.nodes[*r].name.clone()).collect();
    names.sort();
    assert_eq!(names, ["a", "a_2", "a_2_2"]);
}

/// A quad whose `P` is constant (flag 0x800): three samples on a uniform time sampling, one
/// stored value and no range of changed samples in its header.
#[test]
fn a_constant_property_gives_its_one_value_at_every_sample() {
    let mut a = Abc { w: Writer::new() };
    let mut pp = a.array("P", "", F32, 3, &f32s(&[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0, 1.0, 0.0]));
    pp.info |= 0x100 | 0x800;
    (pp.samples, pp.sampling) = (3, Some(1));
    let fi = a.array(".faceIndices", "", I32, 1, &i32s(&[0, 1, 2, 3]));
    let fc = a.array(".faceCounts", "", I32, 1, &i32s(&[4]));
    let geom = a.compound(".geom", "schema=AbcGeom_PolyMesh_v1", vec![pp, fi, fc]);
    let mesh = a.object(vec![geom], &[]);
    let top = a.object(vec![], &[("quad", "schema=AbcGeom_PolyMesh_v1", mesh)]);
    let mut ts = Vec::new();
    for (most, per_cycle, start) in [(1u32, 1.0f64, 0.0f64), (3, 0.5, 0.0)] {
        ts.extend_from_slice(&most.to_le_bytes());
        ts.extend_from_slice(&per_cycle.to_le_bytes());
        ts.extend_from_slice(&1u32.to_le_bytes());
        ts.extend_from_slice(&start.to_le_bytes());
    }
    let bytes = a.archive_timed(top, &[], &ts);
    let limits = Limits::default();
    for i in 0..3 {
        assert_eq!(read_at(&bytes, &limits, i).unwrap().meshes[0].positions[1], [1.0, 0.0, 0.0], "sample {i}");
    }
    assert_eq!(timeline(&bytes, &limits).unwrap(), Timeline { samples: 3, times: vec![0.0, 0.5, 1.0] });
}

#[test]
fn the_writer_refuses_positions_too_large_for_32_bit_floats() {
    let scene = written_scene();
    let mut far = scene.meshes[0].positions.clone();
    far[0][0] = 1e39;
    let animated = Animated { times: vec![0.0], positions: vec![(0, vec![far])], ..Animated::default() };
    assert!(matches!(write_animated(&scene, &animated, &Limits::default()), Err(Error::Malformed(_))));
}

#[test]
fn a_single_animated_sample_keeps_its_time() {
    let scene = written_scene();
    let limits = Limits::default();
    let at_five = Timeline { samples: 1, times: vec![5.0] };
    let moved = Animated { times: vec![5.0], transforms: vec![(0, vec![scene.nodes[0].transform])], ..Animated::default() };
    assert_eq!(timeline(&write_animated(&scene, &moved, &limits).unwrap(), &limits).unwrap(), at_five);
    let bent = Animated { times: vec![5.0], positions: vec![(0, vec![scene.meshes[0].positions.clone()])], ..Animated::default() };
    assert_eq!(timeline(&write_animated(&scene, &bent, &limits).unwrap(), &limits).unwrap(), at_five);
}

/// Where `name` (with its length before it, as a property header writes it) is in `bytes`.
fn header_names(bytes: &[u8], name: &str) -> Vec<usize> {
    let mut needle = (name.len() as u32).to_le_bytes().to_vec();
    needle.extend_from_slice(name.as_bytes());
    bytes.windows(needle.len()).enumerate().filter(|(_, w)| *w == needle.as_slice()).map(|(i, _)| i).collect()
}

fn u32_at(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
}

#[test]
fn written_transforms_say_whether_they_are_the_identity_and_inherit_on_every_sample() {
    let scene = written_scene();
    let limits = Limits::default();
    // Both nodes of the written scene move; a node of `from_meshes` stays at the identity.
    assert_eq!(header_names(&write(&scene, &limits).unwrap(), "isNotConstantIdentity").len(), 2);
    let still = Scene::from_meshes(vec![tri_mesh()], Vec::new());
    assert!(still.nodes.iter().all(|n| n.transform == IDENTITY));
    assert!(header_names(&write(&still, &limits).unwrap(), "isNotConstantIdentity").is_empty());
    // An animated identity is still marked, since it may change.
    let held = Animated { times: vec![0.0, 1.0], transforms: vec![(0, vec![IDENTITY, IDENTITY])], ..Animated::default() };
    let bytes = write_animated(&still, &held, &limits).unwrap();
    assert_eq!(header_names(&bytes, "isNotConstantIdentity").len(), 1);
    // `.inherits` has the samples and time sampling of `.vals`: info, 2 samples, sampling 1.
    let inherits = header_names(&bytes, ".inherits");
    assert_eq!(inherits.len(), 1);
    let at = inherits[0];
    assert_ne!(u32_at(&bytes, at - 12) & 0x100, 0);
    assert_eq!([u32_at(&bytes, at - 8), u32_at(&bytes, at - 4)], [2, 1]);
    read(&bytes, &limits).unwrap();
}

#[test]
fn written_uv_values_carry_their_scope() {
    let bytes = write(&written_scene(), &Limits::default()).unwrap();
    let meta = "geoScope=fvr;interpretation=vector";
    let mut tail = (meta.len() as u32).to_le_bytes().to_vec();
    tail.extend_from_slice(meta.as_bytes());
    let carried = header_names(&bytes, ".vals").into_iter().any(|at| bytes[at + 4 + ".vals".len()..].starts_with(&tail));
    assert!(carried, "the indexed uv .vals has no geoScope");
}

#[test]
fn single_samples_are_marked_constant_and_keep_their_time_sampling() {
    let limits = Limits::default();
    let scene = written_scene();
    let still = write(&scene, &limits).unwrap();
    // A still property: info, then one sample (no time sampling).
    let at = header_names(&still, ".faceIndices")[0];
    assert_ne!(u32_at(&still, at - 8) & 0x800, 0);
    assert_eq!(u32_at(&still, at - 4), 1);
    let frames = |n: usize| vec![scene.meshes[0].positions.clone(); n];
    // Three samples of `P` are not constant; one animated sample is, on time sampling 1.
    for (n, constant) in [(3usize, false), (1, true)] {
        let times = (0..n).map(|t| t as f64).collect();
        let bytes = write_animated(&scene, &Animated { times, positions: vec![(0, frames(n))], ..Animated::default() }, &limits).unwrap();
        let at = header_names(&bytes, ".selfBnds")[0];
        let info = u32_at(&bytes, at - 12);
        assert_eq!((info & 0x800 != 0, info & 0x100 != 0), (constant, true), "{n} samples");
        assert_eq!([u32_at(&bytes, at - 8), u32_at(&bytes, at - 4)], [n as u32, 1]);
    }
}

fn u64_at(bytes: &[u8], at: u64) -> u64 {
    let at = at as usize;
    u64::from_le_bytes(bytes[at..at + 8].try_into().unwrap())
}

fn group_children(bytes: &[u8], group: u64) -> Vec<u64> {
    (0..u64_at(bytes, group)).map(|i| u64_at(bytes, group + 8 + 8 * i)).collect()
}

/// The archive's top object.
fn top_object(bytes: &[u8]) -> u64 {
    group_children(bytes, u64_at(bytes, 8))[2]
}

/// The last 32 bytes of an object's header: the digests of its properties and its children.
fn object_digests(bytes: &[u8], object: u64) -> Vec<u8> {
    let header = *group_children(bytes, object).last().unwrap() & !DATA_BIT;
    let len = u64_at(bytes, header) as usize;
    let end = header as usize + 8 + len;
    bytes[end - OBJECT_HASH_BYTES..end].to_vec()
}

#[test]
fn object_digests_follow_their_content() {
    let limits = Limits::default();
    let mut scene = Scene::from_meshes(vec![tri_mesh(), tri_mesh()], Vec::new());
    let same = write(&scene, &limits).unwrap();
    // The top object holds its properties, the two nodes, then its header.
    let kids = group_children(&same, top_object(&same));
    let first = object_digests(&same, kids[1]);
    assert_ne!(first, vec![0u8; OBJECT_HASH_BYTES]);
    assert_eq!(object_digests(&same, kids[2]), first, "equal content, equal digests");

    scene.meshes[1].positions[0][0] = 0.5;
    let moved = write(&scene, &limits).unwrap();
    let kids = group_children(&moved, top_object(&moved));
    assert_eq!(object_digests(&moved, kids[1]), first);
    assert_ne!(object_digests(&moved, kids[2]), first, "a moved point changes its node's digest");
    assert_ne!(object_digests(&moved, top_object(&moved)), object_digests(&same, top_object(&same)));
}

#[test]
fn bounds_hold_the_points_as_stored() {
    // 16777217 is not a 32-bit float: the point is stored as 16777216, and so is its bound.
    let mut mesh = tri_mesh();
    mesh.positions[1][0] = 16_777_217.0;
    let bytes = write(&Scene::from_meshes(vec![mesh], Vec::new()), &Limits::default()).unwrap();
    let has = |v: f64| bytes.windows(8).any(|w| w == v.to_le_bytes());
    assert!(has(16_777_216.0));
    assert!(!has(16_777_217.0));
}

#[test]
fn the_writer_refuses_normals_too_large_for_32_bit_floats() {
    let mut scene = written_scene();
    scene.meshes[0].normals[0] = [1e39, 0.0, 0.0];
    assert!(matches!(write(&scene, &Limits::default()), Err(Error::Malformed(_))));
}

#[test]
fn many_siblings_with_one_name_each_get_their_own() {
    let mut scene = Scene::default();
    for _ in 0..10_000 {
        scene.roots.push(scene.nodes.len());
        scene.nodes.push(Node { name: "part".into(), ..Node::default() });
    }
    // A sibling already named like a suffix the others would take.
    scene.nodes[1].name = "part_3".into();
    let limits = Limits::default();
    let back = read(&write(&scene, &limits).unwrap(), &limits).unwrap();
    let names: HashSet<String> = back.roots.iter().map(|r| back.nodes[*r].name.clone()).collect();
    assert_eq!(names.len(), 10_000);
    for name in ["part", "part_2", "part_3", "part_4", "part_10000"] {
        assert!(names.contains(name), "{name}");
    }
}

#[test]
fn the_writer_refuses_still_transforms_that_are_not_finite() {
    let mut scene = written_scene();
    scene.nodes[1].transform[12] = f64::NAN;
    assert!(matches!(write(&scene, &Limits::default()), Err(Error::Malformed(_))));
}

#[test]
fn parts_of_one_material_share_a_face_set() {
    // Red, blue, then red again: two face sets, red first.
    let mut scene = written_scene();
    let mut again = scene.meshes[0].parts[0].clone();
    again.corners.reverse();
    scene.meshes[0].parts.push(again);
    let bytes = write(&scene, &Limits::default()).unwrap();
    assert_eq!(header_names(&bytes, ".faces").len(), 2);
    let back = read(&bytes, &Limits::default()).unwrap();
    let (mut want, got) = (faces(&scene), faces(&back));
    assert_eq!(want.len(), got.len());
    for g in &got {
        let at = want.iter().position(|w| close(std::slice::from_ref(w), std::slice::from_ref(g)));
        want.remove(at.unwrap_or_else(|| panic!("{g:?} was not written")));
    }
}

#[test]
fn face_sets_carry_bounds_at_every_sample() {
    let scene = written_scene();
    let limits = Limits::default();
    // The mesh and its two face sets.
    assert_eq!(header_names(&write(&scene, &limits).unwrap(), ".selfBnds").len(), 3);
    let frames = vec![scene.meshes[0].positions.clone(); 2];
    let animated = Animated { times: vec![0.0, 1.0], positions: vec![(0, frames)], ..Animated::default() };
    let bytes = write_animated(&scene, &animated, &limits).unwrap();
    let bounds = header_names(&bytes, ".selfBnds");
    assert_eq!(bounds.len(), 3);
    for at in bounds {
        assert_eq!([u32_at(&bytes, at - 8), u32_at(&bytes, at - 4)], [2, 1]);
    }
}

#[test]
fn the_writer_counts_mesh_objects_against_max_nodes_as_reading_does() {
    // One root node with a mesh: the top object, its Xform and its PolyMesh.
    let scene = Scene::from_meshes(vec![tri_mesh()], Vec::new());
    for max_nodes in 1..=4 {
        let limits = Limits { max_nodes, ..Limits::default() };
        let written = write(&scene, &limits);
        assert_eq!(written.is_ok(), max_nodes >= 3, "max_nodes {max_nodes}");
        match written {
            Ok(bytes) => {
                read(&bytes, &limits).unwrap();
            }
            Err(e) => {
                assert!(matches!(e, Error::TooLarge(_)), "{e:?}");
                // The same file, written without the limit, does not read back under it.
                assert!(read(&write(&scene, &Limits::default()).unwrap(), &limits).is_err());
            }
        }
    }
}

/// The archive's time samplings: per sampling, its most samples and its times.
fn samplings(bytes: &[u8]) -> Vec<(u32, Vec<f64>)> {
    let block = group_children(bytes, u64_at(bytes, 8))[4] & !DATA_BIT;
    let len = u64_at(bytes, block) as usize;
    let b = &bytes[block as usize + 8..block as usize + 8 + len];
    let (mut out, mut at) = (Vec::new(), 0);
    while at < b.len() {
        let most = u32_at(b, at);
        let n = u32_at(b, at + 12) as usize;
        let times = (0..n).map(|i| f64::from_le_bytes(b[at + 16 + 8 * i..at + 24 + 8 * i].try_into().unwrap())).collect();
        out.push((most, times));
        at += 16 + 8 * n;
    }
    out
}

#[test]
fn time_samplings_state_the_most_samples_written_on_them() {
    let limits = Limits::default();
    // No property at all: no samples on the default sampling.
    assert_eq!(samplings(&write(&Scene::default(), &limits).unwrap()), [(0, vec![0.0])]);
    let scene = Scene::from_meshes(vec![tri_mesh()], Vec::new());
    assert_eq!(samplings(&write(&scene, &limits).unwrap()), [(1, vec![0.0])]);
    // Sample times with nothing animated: no property is on them.
    let idle = Animated { times: vec![5.0, 9.0], ..Animated::default() };
    assert_eq!(samplings(&write_animated(&scene, &idle, &limits).unwrap()), [(1, vec![0.0]), (0, vec![5.0, 9.0])]);
    let moving = Animated { positions: vec![(0, vec![scene.meshes[0].positions.clone(); 2])], ..idle };
    assert_eq!(samplings(&write_animated(&scene, &moving, &limits).unwrap()), [(1, vec![0.0]), (2, vec![5.0, 9.0])]);
}

#[test]
fn digests_cover_the_sample_times() {
    let limits = Limits::default();
    let scene = Scene::from_meshes(vec![tri_mesh()], Vec::new());
    let mut moved = IDENTITY;
    moved[12] = 1.0;
    let at = |times: Vec<f64>| {
        let bytes =
            write_animated(&scene, &Animated { times, transforms: vec![(0, vec![IDENTITY, moved])], ..Animated::default() }, &limits).unwrap();
        object_digests(&bytes, top_object(&bytes))
    };
    assert_eq!(at(vec![0.0, 1.0]), at(vec![0.0, 1.0]));
    assert_ne!(at(vec![0.0, 1.0]), at(vec![0.0, 2.0]), "the same samples at other times");
}

#[test]
fn animated_transforms_list_the_matrix_values_that_change() {
    let limits = Limits::default();
    let scene = Scene::from_meshes(vec![tri_mesh()], Vec::new());
    let mut moved = IDENTITY;
    (moved[12], moved[13]) = (1.0, 2.0);
    let two = |second: Mat4| Animated { times: vec![0.0, 1.0], transforms: vec![(0, vec![IDENTITY, second])], ..Animated::default() };
    let bytes = write_animated(&scene, &two(moved), &limits).unwrap();
    assert_eq!(header_names(&bytes, ".animChans").len(), 1);
    // One stored sample (key, then the indices 12 and 13).
    let sample = 24u64.to_le_bytes();
    let chans = [12u32.to_le_bytes(), 13u32.to_le_bytes()].concat();
    let found = (0..bytes.len().saturating_sub(32)).any(|i| bytes[i..i + 8] == sample[..] && bytes[i + 24..i + 32] == chans[..]);
    assert!(found, "no .animChans sample [12, 13]");
    // A held matrix changes nothing, and a still one is not animated.
    assert!(header_names(&write_animated(&scene, &two(IDENTITY), &limits).unwrap(), ".animChans").is_empty());
    assert!(header_names(&write(&scene, &limits).unwrap(), ".animChans").is_empty());
    read(&bytes, &limits).unwrap();
}

#[test]
fn the_writer_counts_depth_as_reading_does() {
    // A root node with a mesh: reading finds the node at depth 1 and the mesh at depth 2.
    let scene = Scene::from_meshes(vec![tri_mesh()], Vec::new());
    let unlimited = write(&scene, &Limits::default()).unwrap();
    for max_depth in 0..=3 {
        let limits = Limits { max_depth, ..Limits::default() };
        match write(&scene, &limits) {
            Ok(bytes) => {
                assert!(max_depth >= 2, "max_depth {max_depth}");
                read(&bytes, &limits).unwrap();
            }
            Err(e) => {
                assert!(max_depth < 2 && matches!(e, Error::TooLarge(_)), "max_depth {max_depth}: {e:?}");
                assert!(read(&unlimited, &limits).is_err());
            }
        }
    }
    // A root node alone is at depth 1.
    let bare = Scene { nodes: vec![Node::default()], roots: vec![0], ..Scene::default() };
    assert!(matches!(write(&bare, &Limits { max_depth: 0, ..Limits::default() }), Err(Error::TooLarge(_))));
    let limits = Limits { max_depth: 1, ..Limits::default() };
    read(&write(&bare, &limits).unwrap(), &limits).unwrap();
}

#[test]
fn the_writer_counts_meshes_as_reading_does() {
    // Two nodes share one mesh: two PolyMesh objects.
    let mut scene = Scene::from_meshes(vec![tri_mesh()], Vec::new());
    scene.nodes.push(scene.nodes[0].clone());
    scene.roots.push(1);
    let one = Limits { max_meshes: 1, ..Limits::default() };
    assert!(matches!(write(&scene, &one), Err(Error::TooLarge(_))));
    assert!(read(&write(&scene, &Limits::default()).unwrap(), &one).is_err());
    let two = Limits { max_meshes: 2, ..Limits::default() };
    assert_eq!(read(&write(&scene, &two).unwrap(), &two).unwrap().meshes.len(), 2);
}

#[test]
fn positions_too_large_for_the_budget_are_refused_before_they_are_encoded() {
    let mut mesh = tri_mesh();
    mesh.positions.resize(10_000, [0.5, 0.5, 0.5]);
    let scene = Scene::from_meshes(vec![mesh], Vec::new());
    let frames = vec![scene.meshes[0].positions.clone(); 50];
    let animated = Animated { times: (0..50).map(f64::from).collect(), positions: vec![(0, frames)], ..Animated::default() };
    let small = Limits { max_data_bytes: 1 << 20, ..Limits::default() };
    assert!(matches!(write_animated(&scene, &animated, &small), Err(Error::TooLarge(_))));
    assert!(write_animated(&scene, &animated, &Limits::default()).is_ok());
}

#[test]
fn the_writer_refuses_uvs_that_are_not_finite() {
    let mut scene = written_scene();
    scene.meshes[0].uv_sets[0][0] = [f32::NAN, 0.5];
    assert!(matches!(write(&scene, &Limits::default()), Err(Error::Malformed(_))));
}

#[test]
fn face_sets_of_an_animated_mesh_are_on_the_clock_of_their_bounds() {
    let scene = written_scene();
    let limits = Limits::default();
    let still = write(&scene, &limits).unwrap();
    for at in header_names(&still, ".faces") {
        // info, then one sample and no time sampling.
        assert_eq!(u32_at(&still, at - 8) & 0x100, 0);
        assert_eq!(u32_at(&still, at - 4), 1);
    }
    let frames = vec![scene.meshes[0].positions.clone(); 2];
    let animated = Animated { times: vec![12.0, 24.0], positions: vec![(0, frames)], ..Animated::default() };
    let bytes = write_animated(&scene, &animated, &limits).unwrap();
    let faces = header_names(&bytes, ".faces");
    assert_eq!(faces.len(), 2);
    for at in faces {
        assert_ne!(u32_at(&bytes, at - 12) & 0x100, 0);
        assert_eq!([u32_at(&bytes, at - 8), u32_at(&bytes, at - 4)], [2, 1]);
    }
    read_at(&bytes, &limits, 1).unwrap();
}

#[test]
fn a_material_has_one_face_set_name_in_every_mesh() {
    // Materials 0 and 1 share a name. Mesh A uses only material 1; mesh B uses 0, then 1.
    let mut a = tri_mesh();
    a.parts[0].material = Some(1);
    let mut b = tri_mesh();
    let corners = b.parts[0].corners.clone();
    b.parts = vec![
        Part { material: Some(0), corners: corners[..3].to_vec(), ..Part::default() },
        Part { material: Some(1), corners: corners[3..].to_vec(), ..Part::default() },
    ];
    let scene = Scene::from_meshes(vec![a, b], vec![material("paint"), material("paint")]);
    let limits = Limits::default();
    let back = read(&write(&scene, &limits).unwrap(), &limits).unwrap();
    let materials = |m: usize| back.meshes[m].parts.iter().map(|p| p.material).collect::<Vec<_>>();
    let (in_a, in_b) = (materials(0), materials(1));
    assert_eq!(in_b.len(), 2);
    assert_ne!(in_b[0], in_b[1], "two materials stay two");
    assert_eq!(in_a, [in_b[1]], "one material stays one");
}

#[test]
fn face_sets_count_against_neither_max_nodes_nor_max_depth_in_writing_or_reading() {
    // The top object, the root Xform (depth 1), the child Xform (depth 2) and its PolyMesh
    // (depth 3): four objects. The mesh's two FaceSets are not nodes, and reading does not
    // descend into them, so neither side charges them.
    let scene = written_scene();
    let unlimited = write(&scene, &Limits::default()).unwrap();
    for max_nodes in 1..=7 {
        let limits = Limits { max_nodes, ..Limits::default() };
        let written = write(&scene, &limits);
        assert_eq!(written.is_ok(), read(&unlimited, &limits).is_ok(), "max_nodes {max_nodes}");
        assert_eq!(written.is_ok(), max_nodes >= 4, "max_nodes {max_nodes}");
        match written {
            Ok(bytes) => assert_eq!(read(&bytes, &limits).unwrap().materials.len(), 2, "max_nodes {max_nodes}"),
            Err(e) => assert!(matches!(e, Error::TooLarge(_)), "max_nodes {max_nodes}: {e:?}"),
        }
    }
    for max_depth in 0..=5 {
        let limits = Limits { max_depth, ..Limits::default() };
        let written = write(&scene, &limits);
        assert_eq!(written.is_ok(), read(&unlimited, &limits).is_ok(), "max_depth {max_depth}");
        assert_eq!(written.is_ok(), max_depth >= 3, "max_depth {max_depth}");
        match written {
            Ok(bytes) => assert_eq!(read(&bytes, &limits).unwrap().materials.len(), 2, "max_depth {max_depth}"),
            Err(e) => assert!(matches!(e, Error::TooLarge(_)), "max_depth {max_depth}: {e:?}"),
        }
    }
}

#[test]
fn writing_refuses_a_file_with_more_materials_than_reading_accepts() {
    // The scene's mesh has a part in each of two materials: reading makes two materials, and
    // writing refuses exactly when reading would.
    let scene = written_scene();
    let unlimited = write(&scene, &Limits::default()).unwrap();
    assert_eq!(read(&unlimited, &Limits::default()).unwrap().materials.len(), 2);
    for max_materials in 0..=3 {
        let limits = Limits { max_materials, ..Limits::default() };
        let written = write(&scene, &limits);
        assert_eq!(written.is_ok(), read(&unlimited, &limits).is_ok(), "max_materials {max_materials}");
        assert_eq!(written.is_ok(), max_materials >= 2, "max_materials {max_materials}");
        match written {
            Ok(bytes) => assert_eq!(read(&bytes, &limits).unwrap().materials.len(), 2, "max_materials {max_materials}"),
            Err(e) => assert!(matches!(e, Error::TooLarge(_)), "max_materials {max_materials}: {e:?}"),
        }
    }
}
