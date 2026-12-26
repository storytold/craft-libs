//! Binary node records follow the [public binary format description].
//! Mesh layer mappings follow the [public FBX SDK documentation]. The version echo and
//! alignment after the root terminator follow the [observed binary footer layout].
//! Texture records follow the documented [FBX scene objects] and [relative texture fields].
//!
//! [public binary format description]: https://code.blender.org/2013/08/fbx-binary-file-format-specification/
//! [public FBX SDK documentation]: https://help.autodesk.com/cloudhelp/2020/ENU/FBX-API-Reference/cpp_ref/class_fbx_layer_element_material.html
//! [observed binary footer layout]: https://docs.rs/oxideav-fbx/latest/oxideav_fbx/binary/constant.FOOTER_TRAILER.html
//! [FBX scene objects]: https://fileformats.org/3d/scene/fbx/binary/scene/
//! [relative texture fields]: https://forum.aspose.com/t/fbx-texture-relativefilename-access/230430

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::rc::Rc;

use super::{BINARY_MAGIC, KIND, MAX_ARRAY_BYTES};
use crate::{
    AlphaMode, Corner, Error, Limits, Mat4, Material, Mesh, NONE, Part, Result, Scene, is_mirror, linear_to_srgb, malformed, too_large,
    transform_normal, transform_point,
};

const VERSION: u32 = 7400;
const NULL_RECORD: [u8; 13] = [0; 13];
const FOOTER_ID: [u8; 16] = [0xfa, 0xbc, 0xab, 0x09, 0xd0, 0xc8, 0xd4, 0x66, 0xb1, 0x76, 0xfb, 0x83, 0x1c, 0xf7, 0x26, 0x7e];
const FOOTER_SIGNATURE: [u8; 16] = [0xf8, 0x5a, 0x8c, 0x6a, 0xde, 0xf5, 0xd9, 0x7e, 0xec, 0xe9, 0x0c, 0xe3, 0x75, 0x8f, 0x29, 0x0b];

/// Write placed polygon meshes as a binary FBX 7.4 file. World transforms are baked into the
/// geometry, including mirrored winding and inverse-transpose normals. Coordinates stay as
/// supplied and are declared as right-handed Y-up metres.
///
/// Keeps per-corner normals, all UV sets and per-polygon material assignments. Unmapped
/// corners or faces use an empty index. Material output is Phong (diffuse and emissive
/// colours, opacity and approximate roughness). Opaque materials write full opacity. Blend
/// uses base-colour alpha, and Mask uses that same scalar approximation without the cutoff.
/// Diffuse, normal and emissive texture slots name relative external files from their images'
/// URIs. The caller supplies those files.
/// A supported texture slot without a usable relative URI is an error.
/// If images share a normalized URI, any supplied bytes must agree.
/// A texture file cannot also be a parent directory of another texture file.
/// Embedded image bytes, PBR-only texture slots, sampler wrap modes, UV transforms, group
/// names, smoothing groups, vertex colours, tangents, hierarchy, rigging, animation, morphs,
/// lights and cameras are omitted. Meshes without polygons are omitted.
/// `limits.max_data_bytes` bounds the encoded file size.
pub fn write_binary(scene: &Scene, limits: &Limits) -> Result<Vec<u8>> {
    scene.validate()?;
    let (placed, materials) = placements(scene, limits)?;
    let mut out = Binary { bytes: Vec::new(), max_bytes: limits.max_data_bytes.min(u32::MAX as usize) };
    let model_count = fbx_i32(placed.len())?;
    let material_count = fbx_i32(materials.len())?;
    let material_start = i64::from(model_count) * 2 + 1;
    let document_id = material_start + i64::from(material_count);
    let textures = external_textures(scene, materials.iter().copied().zip(material_start..), document_id + 1, limits)?;
    let texture_count = fbx_i32(textures.len())?;
    let material_ids: HashMap<_, _> = materials.into_iter().zip(material_start..).collect();
    out.append(BINARY_MAGIC)?;
    out.append(&VERSION.to_le_bytes())?;
    out.record("FBXHeaderExtension", &[], |w| {
        w.leaf("FBXHeaderVersion", &[Value::Int(1003)])?;
        w.leaf("FBXVersion", &[Value::Int(VERSION as i32)])?;
        w.leaf("Creator", &[Value::Text("craft-mesh")])
    })?;
    global_settings(&mut out)?;
    out.record("Documents", &[], |w| {
        w.leaf("Count", &[Value::Int(1)])?;
        w.record("Document", &[Value::Id(document_id), Value::Text("Scene"), Value::Text("Scene")], |w| w.leaf("RootNode", &[Value::Id(0)]))
    })?;
    out.leaf("References", &[])?;
    definitions(
        &mut out,
        &[
            ("GlobalSettings", 1),
            ("Model", model_count),
            ("Geometry", model_count),
            ("Material", material_count),
            ("Texture", texture_count),
            ("Video", texture_count),
        ],
    )?;
    out.record("Objects", &[], |w| {
        for placement in &placed {
            placement.write(w)?;
        }
        // Match the deterministic order used to assign the material IDs.
        for (index, material) in scene.materials.iter().enumerate() {
            if let Some(&id) = material_ids.get(&index) {
                write_material(w, id, material)?;
            }
        }
        for texture in &textures {
            texture.write(w)?;
        }
        Ok(())
    })?;
    out.record("Connections", &[], |w| {
        for placement in &placed {
            connect(w, placement.model_id, 0)?;
            connect(w, placement.geometry_id, placement.model_id)?;
            for index in placement.materials() {
                connect(w, material_ids[&index], placement.model_id)?;
            }
        }
        for texture in &textures {
            connect(w, texture.id + 1, texture.id)?;
            w.leaf("C", &[Value::Text("OP"), Value::Id(texture.id), Value::Id(texture.material), Value::Text(texture.property)])?;
        }
        Ok(())
    })?;
    out.append(&NULL_RECORD)?;
    out.append(&FOOTER_ID)?;
    out.append(&[0; 16][..(16 - out.bytes.len() % 16) % 16])?;
    out.append(&[0; 4])?;
    out.append(&VERSION.to_le_bytes())?;
    out.append(&[0; 120])?;
    out.append(&FOOTER_SIGNATURE)?;
    Ok(out.bytes)
}

fn placements<'a>(scene: &'a Scene, limits: &Limits) -> Result<(Vec<Placed<'a>>, BTreeSet<usize>)> {
    let instances = scene.instances(limits)?;
    let mut placed = Vec::new();
    let mut mesh_parts = HashMap::new();
    let mut materials = BTreeSet::new();
    let (mut triangles, mut parts) = (0usize, 0usize);
    for (mesh_index, world) in instances {
        let mesh = &scene.meshes[mesh_index];
        let (nonempty, uv_count) = mesh_parts.entry(mesh_index).or_insert_with(|| {
            let parts: Rc<[_]> = mesh.parts.iter().filter(|p| !p.corners.is_empty()).collect::<Vec<_>>().into();
            let uv_count = if parts.iter().flat_map(|p| &p.corners).any(|c| c.uv != NONE) { mesh.uv_sets.len() } else { 0 };
            (parts, uv_count)
        });
        if nonempty.is_empty() {
            continue;
        }
        check_placement(mesh, &world, nonempty, limits)?;
        for part in nonempty.iter() {
            triangles = triangles.saturating_add(part.triangle_count());
            parts = parts.saturating_add(1);
            if triangles > limits.max_triangles || parts > limits.max_parts {
                return Err(too_large(KIND, "placements exceed the triangle or part limit"));
            }
            if let Some(material) = part.material {
                check_texture_uvs(mesh, &scene.materials[material], *uv_count)?;
                if materials.insert(material) && materials.len() > limits.max_materials {
                    return Err(too_large(KIND, "too many used materials"));
                }
            }
        }
        let i = i64::from(fbx_i32(placed.len())?);
        placed.push(Placed { mesh, world, nonempty: Rc::clone(nonempty), uv_count: *uv_count, model_id: i * 2 + 1, geometry_id: i * 2 + 2 });
        if placed.len() > limits.max_meshes {
            return Err(too_large(KIND, "too many placed meshes"));
        }
    }
    if placed.is_empty() {
        return Err(malformed(KIND, "scene has no placed polygons"));
    }
    Ok((placed, materials))
}

fn check_placement(mesh: &Mesh, world: &Mat4, parts: &[&Part], limits: &Limits) -> Result<()> {
    let uvs = mesh.uv_sets.first().map_or(0, Vec::len);
    let pool_limit = limits.max_vertices.min(i32::MAX as usize);
    if [mesh.positions.len(), mesh.normals.len(), uvs].into_iter().any(|n| n > pool_limit) {
        return Err(too_large(KIND, "attribute pool exceeds the vertex or FBX index limit"));
    }
    if !world.iter().copied().all(f64::is_finite) || [world[3], world[7], world[11], world[15]] != [0.0, 0.0, 0.0, 1.0] {
        return Err(malformed(KIND, "mesh placement is not a finite affine transform"));
    }
    if mesh.uv_sets.len() > i32::MAX as usize {
        return Err(too_large(KIND, "too many UV sets"));
    }
    if limits.max_face_corners < 3 || parts.iter().flat_map(|p| &p.face_sizes).any(|&n| n as usize > limits.max_face_corners) {
        return Err(too_large(KIND, "polygon exceeds the face corner limit"));
    }
    Ok(())
}

fn check_texture_uvs(mesh: &Mesh, material: &Material, uv_count: usize) -> Result<()> {
    for (property, texture) in texture_slots(material) {
        if texture.uv_set as usize >= uv_count {
            return Err(malformed(KIND, format!("mesh `{}` has no UV set {} for its {property} texture", mesh.name, texture.uv_set)));
        }
    }
    Ok(())
}

fn definitions(w: &mut Binary, counts: &[(&str, i32)]) -> Result<()> {
    w.record("Definitions", &[], |w| {
        w.leaf("Version", &[Value::Int(100)])?;
        let total = counts.iter().try_fold(0_i32, |n, &(_, count)| n.checked_add(count)).ok_or_else(|| too_large(KIND, "too many objects"))?;
        w.leaf("Count", &[Value::Int(total)])?;
        for &(kind, n) in counts {
            if n != 0 {
                w.record("ObjectType", &[Value::Text(kind)], |w| w.leaf("Count", &[Value::Int(n)]))?;
            }
        }
        Ok(())
    })
}

fn fbx_i32(n: usize) -> Result<i32> {
    i32::try_from(n).map_err(|_| too_large(KIND, "count exceeds the FBX 32-bit range"))
}

struct Placed<'a> {
    mesh: &'a Mesh,
    world: Mat4,
    nonempty: Rc<[&'a Part]>,
    uv_count: usize,
    model_id: i64,
    geometry_id: i64,
}

impl Placed<'_> {
    fn parts(&self) -> impl Iterator<Item = &Part> {
        self.nonempty.iter().copied()
    }

    fn faces(&self) -> impl Iterator<Item = &[Corner]> {
        self.parts().flat_map(Part::faces)
    }

    fn materials(&self) -> BTreeSet<usize> {
        self.parts().filter_map(|p| p.material).collect()
    }

    fn write(&self, w: &mut Binary) -> Result<()> {
        let mesh = self.mesh;
        let linear = scaled_linear(&self.world);
        let mirror = is_mirror(&linear);
        let corners = self.parts().fold(0usize, |n, part| n.saturating_add(part.corners.len()));
        let normals = self.parts().any(|p| p.corners.iter().any(|c| c.normal != NONE));
        let uv_count = self.uv_count;
        let slots: HashMap<_, _> = self.materials().into_iter().zip(0_i32..).collect();
        let name = if mesh.name.is_empty() { "Mesh" } else { &mesh.name };
        let ordered_corners = || {
            self.faces().flat_map(|face| {
                (0..face.len()).map(move |i| {
                    let j = if mirror { face.len() - 1 - i } else { i };
                    (face[j], i + 1 == face.len())
                })
            })
        };
        w.record("Geometry", &[Value::Id(self.geometry_id), Value::ObjectName(name, "Geometry"), Value::Text("Mesh")], |w| {
            w.leaf("GeometryVersion", &[Value::Int(124)])?;
            w.doubles("Vertices", mesh.positions.len() * 3, mesh.positions.iter().flat_map(|&p| transform_point(&self.world, p)))?;
            w.ints(
                "PolygonVertexIndex",
                corners,
                ordered_corners().map(|(c, last)| {
                    let index = c.position as i32;
                    if last { !index } else { index }
                }),
            )?;
            if normals {
                layer(w, "LayerElementNormal", 0, "", "ByPolygonVertex", |w| {
                    w.doubles("Normals", mesh.normals.len() * 3, mesh.normals.iter().flat_map(|&n| transform_normal(&linear, n)))?;
                    w.ints("NormalsIndex", corners, ordered_corners().map(|(c, _)| c.normal as i32))
                })?;
            }
            for (i, uv) in mesh.uv_sets.iter().take(uv_count).enumerate() {
                let set = fbx_i32(i)?;
                layer(w, "LayerElementUV", set, &uv_set_name(i as u64), "ByPolygonVertex", |w| {
                    w.doubles("UV", uv.len() * 2, uv.iter().flat_map(|&[u, v]| [f64::from(u), 1.0 - f64::from(v)]))?;
                    w.ints("UVIndex", corners, ordered_corners().map(|(c, _)| c.uv as i32))
                })?;
            }
            if !slots.is_empty() {
                layer(w, "LayerElementMaterial", 0, "", "ByPolygon", |w| {
                    let faces = self.parts().fold(0usize, |n, p| n.saturating_add(face_count(p)));
                    let assignments = self.parts().flat_map(|p| {
                        let slot = p.material.and_then(|i| slots.get(&i).copied()).unwrap_or(-1);
                        std::iter::repeat_n(slot, face_count(p))
                    });
                    w.ints("Materials", faces, assignments)
                })?;
            }
            for i in 0..uv_count.max(usize::from(normals || !slots.is_empty())) {
                let n = fbx_i32(i)?;
                w.record("Layer", &[Value::Int(n)], |w| {
                    w.leaf("Version", &[Value::Int(100)])?;
                    if n == 0 && normals {
                        layer_link(w, "LayerElementNormal", 0)?;
                    }
                    if n == 0 && !slots.is_empty() {
                        layer_link(w, "LayerElementMaterial", 0)?;
                    }
                    if i < uv_count {
                        layer_link(w, "LayerElementUV", n)?;
                    }
                    Ok(())
                })?;
            }
            Ok(())
        })?;
        w.record("Model", &[Value::Id(self.model_id), Value::ObjectName(name, "Model"), Value::Text("Mesh")], |w| {
            w.leaf("Version", &[Value::Int(232)])?;
            w.leaf("Shading", &[Value::Bool(true)])?;
            w.leaf("Culling", &[Value::Text("CullingOff")])
        })
    }
}

// A common positive scale leaves winding and normalized normals unchanged.
fn scaled_linear(world: &Mat4) -> Mat4 {
    let mut matrix = *world;
    let linear = [0, 1, 2, 4, 5, 6, 8, 9, 10];
    let scale = linear.into_iter().map(|i| matrix[i].abs()).fold(0.0, f64::max);
    if scale > 0.0 {
        for i in linear {
            matrix[i] /= scale;
        }
    }
    matrix
}

fn face_count(part: &Part) -> usize {
    if part.face_sizes.is_empty() { part.corners.len() / 3 } else { part.face_sizes.len() }
}

fn connect(w: &mut Binary, child: i64, parent: i64) -> Result<()> {
    w.leaf("C", &[Value::Text("OO"), Value::Id(child), Value::Id(parent)])
}

fn global_settings(w: &mut Binary) -> Result<()> {
    w.record("GlobalSettings", &[], |w| {
        w.leaf("Version", &[Value::Int(1000)])?;
        w.record("Properties70", &[], |w| {
            for (name, value) in [("UpAxis", 1), ("UpAxisSign", 1), ("FrontAxis", 2), ("FrontAxisSign", 1), ("CoordAxis", 0), ("CoordAxisSign", 1)] {
                w.leaf("P", &[Value::Text(name), Value::Text("int"), Value::Text("Integer"), Value::Text(""), Value::Int(value)])?;
            }
            w.number("UnitScaleFactor", 100.0)
        })
    })
}

fn layer(w: &mut Binary, kind: &str, index: i32, name: &str, mapping: &str, data: impl FnOnce(&mut Binary) -> Result<()>) -> Result<()> {
    w.record(kind, &[Value::Int(index)], |w| {
        w.leaf("Version", &[Value::Int(101)])?;
        w.leaf("Name", &[Value::Text(name)])?;
        w.leaf("MappingInformationType", &[Value::Text(mapping)])?;
        w.leaf("ReferenceInformationType", &[Value::Text("IndexToDirect")])?;
        data(w)
    })
}

fn layer_link(w: &mut Binary, kind: &str, index: i32) -> Result<()> {
    w.record("LayerElement", &[], |w| {
        w.leaf("Type", &[Value::Text(kind)])?;
        w.leaf("TypedIndex", &[Value::Int(index)])
    })
}

fn write_material(w: &mut Binary, id: i64, material: &Material) -> Result<()> {
    let [r, g, b, alpha] = material.base_color;
    let roughness = f64::from(material.roughness.clamp(0.0, 1.0));
    let shininess = (2.0 / (roughness * roughness) - 2.0).min(1000.0);
    let opacity = match material.alpha_mode {
        AlphaMode::Opaque => 1.0,
        AlphaMode::Blend | AlphaMode::Mask(_) => f64::from(alpha.clamp(0.0, 1.0)),
    };
    w.record("Material", &[Value::Id(id), Value::ObjectName(&material.name, "Material"), Value::Text("")], |w| {
        w.leaf("Version", &[Value::Int(102)])?;
        w.leaf("ShadingModel", &[Value::Text("phong")])?;
        w.leaf("MultiLayer", &[Value::Bool(false)])?;
        w.record("Properties70", &[], |w| {
            w.color("DiffuseColor", [r, g, b].map(|v| f64::from(linear_to_srgb(v.clamp(0.0, 1.0)))))?;
            w.number("DiffuseFactor", 1.0)?;
            w.color("EmissiveColor", material.emissive.map(|v| f64::from(linear_to_srgb(v.clamp(0.0, 1.0)))))?;
            w.number("EmissiveFactor", 1.0)?;
            if material.normal_texture.is_some() {
                w.leaf(
                    "P",
                    &[
                        Value::Text("NormalMap"),
                        Value::Text("Vector3D"),
                        Value::Text("Vector"),
                        Value::Text(""),
                        Value::Double(0.0),
                        Value::Double(0.0),
                        Value::Double(0.0),
                    ],
                )?;
            }
            w.color("TransparentColor", [1.0; 3])?;
            w.number("TransparencyFactor", 1.0 - opacity)?;
            w.number("Opacity", opacity)?;
            w.number("Shininess", shininess)
        })
    })
}

struct ExternalTexture {
    id: i64,
    material: i64,
    property: &'static str,
    uri: String,
    uv_set: u32,
}

fn external_textures(scene: &Scene, materials: impl Iterator<Item = (usize, i64)>, first_id: i64, limits: &Limits) -> Result<Vec<ExternalTexture>> {
    let mut out = Vec::new();
    let mut uris = BTreeMap::new();
    let mut checked_images = HashSet::new();
    let mut uri_bytes = 0usize;
    for (index, material) in materials {
        let m = &scene.materials[index];
        for (property, texture) in texture_slots(m) {
            let image = &scene.images[texture.image];
            let uri = image.uri.as_deref().ok_or_else(|| Error::Unsupported(format!("{KIND}: {property} texture needs a relative image file")))?;
            let uri = super::package::below(uri)
                .filter(|path| !path.contains(char::is_control))
                .ok_or_else(|| malformed(KIND, format!("{property} texture does not name a relative image file")))?;
            uri_bytes = uri_bytes.saturating_add(uri.len());
            if uri_bytes > limits.max_data_bytes {
                return Err(too_large(KIND, "texture paths exceed the FBX byte limit"));
            }
            let known_data = uris.entry(uri.clone()).or_insert(None);
            // An image index always refers to the same URI and bytes within this scene.
            if let Some(bytes) = image.data.as_deref()
                && checked_images.insert(texture.image)
            {
                match *known_data {
                    Some(previous) if previous != bytes => {
                        return Err(malformed(KIND, format!("texture file `{uri}` has conflicting image data")));
                    }
                    None => *known_data = Some(bytes),
                    _ => {}
                }
            }
            if uris.len() > limits.max_materials {
                return Err(too_large(KIND, "too many used images"));
            }
            let id = first_id + 2 * i64::from(fbx_i32(out.len())?);
            out.push(ExternalTexture { id, material, property, uri, uv_set: texture.uv_set });
        }
    }
    for uri in uris.keys() {
        if let Some((nested, _)) = uris.range(format!("{uri}/")..).next()
            && nested.strip_prefix(uri.as_str()).is_some_and(|suffix| suffix.starts_with('/'))
        {
            return Err(malformed(KIND, format!("texture file `{uri}` is also a parent directory of texture file `{nested}`")));
        }
    }
    Ok(out)
}

fn texture_slots(material: &Material) -> impl Iterator<Item = (&'static str, crate::TextureRef)> {
    [("DiffuseColor", material.base_color_texture), ("NormalMap", material.normal_texture), ("EmissiveColor", material.emissive_texture)]
        .into_iter()
        .filter_map(|(property, texture)| Some((property, texture?)))
}

impl ExternalTexture {
    fn write(&self, w: &mut Binary) -> Result<()> {
        let name = format!("Map_{}", self.id);
        let file = &[Value::Text(&self.uri)];
        w.record("Texture", &[Value::Id(self.id), Value::ObjectName(&name, "Texture"), Value::Text("")], |w| {
            w.leaf("Type", &[Value::Text("TextureVideoClip")])?;
            w.leaf("Version", &[Value::Int(202)])?;
            w.leaf("TextureName", &[Value::ObjectName(&name, "Texture")])?;
            let uv_name = uv_set_name(u64::from(self.uv_set));
            w.record("Properties70", &[], |w| {
                w.leaf("P", &[Value::Text("UVSet"), Value::Text("KString"), Value::Text(""), Value::Text(""), Value::Text(&uv_name)])
            })?;
            w.leaf("Media", &[Value::ObjectName(&name, "Video")])?;
            w.leaf("FileName", file)?;
            w.leaf("RelativeFilename", file)
        })?;
        w.record("Video", &[Value::Id(self.id + 1), Value::ObjectName(&name, "Video"), Value::Text("Clip")], |w| {
            w.leaf("Type", &[Value::Text("Clip")])?;
            w.leaf("Filename", file)?;
            w.leaf("RelativeFilename", file)
        })
    }
}

fn uv_set_name(index: u64) -> String {
    format!("UVSet{}", index + 1)
}

enum Value<'a> {
    Bool(bool),
    Int(i32),
    Id(i64),
    Double(f64),
    Text(&'a str),
    ObjectName(&'a str, &'a str),
}

struct Binary {
    bytes: Vec<u8>,
    max_bytes: usize,
}

impl Binary {
    fn reserve(&mut self, count: usize) -> Result<()> {
        if count > self.max_bytes.saturating_sub(self.bytes.len()) {
            return Err(too_large(KIND, "encoded file exceeds its byte limit"));
        }
        self.bytes.try_reserve(count).map_err(|_| too_large(KIND, "could not allocate encoded file"))
    }

    fn append(&mut self, bytes: &[u8]) -> Result<()> {
        self.reserve(bytes.len())?;
        self.bytes.extend_from_slice(bytes);
        Ok(())
    }

    fn start(&mut self, name: &str) -> Result<usize> {
        let start = self.bytes.len();
        self.append(&NULL_RECORD[..12])?;
        let name_len = u8::try_from(name.len()).map_err(|_| too_large(KIND, "record name is too long"))?;
        self.append(&[name_len])?;
        self.append(name.as_bytes())?;
        Ok(start)
    }

    fn value(&mut self, value: &Value<'_>) -> Result<()> {
        match *value {
            Value::Bool(b) => self.append(&[b'C', u8::from(b)]),
            Value::Int(n) => {
                self.append(b"I")?;
                self.append(&n.to_le_bytes())
            }
            Value::Id(n) => {
                self.append(b"L")?;
                self.append(&n.to_le_bytes())
            }
            Value::Double(n) => {
                self.append(b"D")?;
                self.append(&finite_bytes(n)?)
            }
            Value::Text(s) => self.string(&[s.as_bytes()]),
            Value::ObjectName(name, class) => {
                if name.contains('\0') {
                    return Err(malformed(KIND, "object name contains a NUL"));
                }
                self.string(&[name.as_bytes(), b"\0\x01", class.as_bytes()])
            }
        }
    }

    fn string(&mut self, slices: &[&[u8]]) -> Result<()> {
        let len = slices.iter().fold(0usize, |n, s| n.saturating_add(s.len()));
        self.append(b"S")?;
        self.append(&fbx_u32(len)?.to_le_bytes())?;
        for bytes in slices {
            self.append(bytes)?;
        }
        Ok(())
    }

    fn record(&mut self, name: &str, props: &[Value<'_>], children: impl FnOnce(&mut Binary) -> Result<()>) -> Result<()> {
        let start = self.start(name)?;
        let payload = self.bytes.len();
        for prop in props {
            self.value(prop)?;
        }
        let end_props = self.bytes.len();
        children(self)?;
        if self.bytes.len() != end_props {
            self.append(&NULL_RECORD)?;
        }
        self.size_record(start, props.len(), end_props - payload)
    }

    fn size_record(&mut self, start: usize, props: usize, prop_bytes: usize) -> Result<()> {
        for (i, n) in [self.bytes.len(), props, prop_bytes].into_iter().enumerate() {
            let offset = start + i * 4;
            self.bytes[offset..offset + 4].copy_from_slice(&fbx_u32(n)?.to_le_bytes());
        }
        Ok(())
    }

    fn leaf(&mut self, name: &str, props: &[Value<'_>]) -> Result<()> {
        self.record(name, props, |_| Ok(()))
    }

    fn number(&mut self, name: &str, value: f64) -> Result<()> {
        self.leaf("P", &[Value::Text(name), Value::Text("double"), Value::Text("Number"), Value::Text(""), Value::Double(value)])
    }

    fn color(&mut self, name: &str, [r, g, b]: [f64; 3]) -> Result<()> {
        self.leaf(
            "P",
            &[Value::Text(name), Value::Text("Color"), Value::Text(""), Value::Text(""), Value::Double(r), Value::Double(g), Value::Double(b)],
        )
    }

    fn array<const N: usize>(&mut self, name: &str, code: u8, count: usize, values: impl Iterator<Item = Result<[u8; N]>>) -> Result<()> {
        let length = count.checked_mul(N).filter(|&n| n <= MAX_ARRAY_BYTES).ok_or_else(|| too_large(KIND, "array exceeds the FBX byte limit"))?;
        let start = self.start(name)?;
        self.append(&[code])?;
        self.append(&fbx_u32(count)?.to_le_bytes())?;
        self.append(&[0; 4])?; // Encoding 0 stores the array uncompressed.
        self.append(&fbx_u32(length)?.to_le_bytes())?;
        self.reserve(length)?;
        let end = self.bytes.len() + length;
        for value in values {
            if self.bytes.len() == end {
                return Err(malformed(KIND, "array contains more elements than declared"));
            }
            self.bytes.extend_from_slice(&value?);
        }
        if self.bytes.len() != end {
            return Err(malformed(KIND, "array contains fewer elements than declared"));
        }
        self.size_record(start, 1, 13 + length)
    }

    fn doubles(&mut self, name: &str, count: usize, values: impl Iterator<Item = f64>) -> Result<()> {
        self.array(name, b'd', count, values.map(finite_bytes))
    }

    fn ints(&mut self, name: &str, count: usize, values: impl Iterator<Item = i32>) -> Result<()> {
        self.array(name, b'i', count, values.map(|v| Ok(v.to_le_bytes())))
    }
}

fn fbx_u32(n: usize) -> Result<u32> {
    u32::try_from(n).map_err(|_| too_large(KIND, "value exceeds the FBX 32-bit range"))
}

fn finite_bytes(n: f64) -> Result<[u8; 8]> {
    if !n.is_finite() {
        return Err(malformed(KIND, "geometry or material value is not finite"));
    }
    Ok(n.to_le_bytes())
}
