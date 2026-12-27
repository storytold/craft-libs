use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::fmt::Write as _;
use std::mem::size_of;

use crate::{Corner, Limits, Mat4, Mesh, NONE, Result, Scene, is_mirror, malformed, too_large, transform_normal, transform_point};

use super::{KIND, MAX_HEADER};

/// Write PLY 1.0 in binary little endian, using the element and property layout described by
/// [Greg Turk](https://gamma-web.iacs.umd.edu/POWERPLANT/papers/ply.pdf).
///
/// Node placements are baked into one object. Polygons stay whole and corners with different
/// normals or first-set UVs get different vertex indices. A column is written only when every
/// output vertex has the attribute. Point clouds keep their points. PLY has no scene graph,
/// part names, per-part materials or additional standard UV sets. `texture_file`, when present,
/// names a single adjacent base-colour map through the `TextureFile` convention recognized by
/// [`super::read`], which gives it to faces only: a point cloud read back has the UVs and no
/// texture. Textured output, a point cloud's included, requires first-set UVs for every emitted
/// vertex and is an error without them.
/// No external files are opened or written.
pub fn write_binary(scene: &Scene, texture_file: Option<&str>, limits: &Limits) -> Result<Vec<u8>> {
    if texture_file.is_some_and(|name| {
        name.is_empty() || name.trim() != name || matches!(name, "." | "..") || name.contains(['/', '\\', ':']) || name.chars().any(char::is_control)
    }) {
        return Err(malformed(KIND, "TextureFile must be a single adjacent filename"));
    }

    let placements = scene.instances(limits)?;
    let mut mesh = Indexed::default();
    for (placement, &(index, world)) in placements.iter().enumerate() {
        let source = &scene.meshes[index];
        source.validate()?;
        mesh.append(placement, source, &world, limits)?;
    }
    mesh.encode(scene, &placements, texture_file, limits)
}

struct Index {
    placement: usize,
    corner: Corner,
}

#[derive(Default)]
struct Indexed {
    vertices: Vec<Index>,
    face_words: Vec<u32>,
    faces: usize,
    triangles: usize,
}

impl Indexed {
    fn append(&mut self, placement: usize, mesh: &Mesh, world: &Mat4, limits: &Limits) -> Result<()> {
        if mesh.parts.iter().all(|part| part.corners.is_empty()) {
            let has_uvs = mesh.uv_sets.first().is_some_and(|uvs| uvs.len() == mesh.positions.len());
            let has_normals = mesh.normals.len() == mesh.positions.len();
            for position in 0..mesh.positions.len() {
                let position = u32::try_from(position).map_err(|_| too_large(KIND, "point index exceeds uint"))?;
                let corner = Corner { position, normal: if has_normals { position } else { NONE }, uv: if has_uvs { position } else { NONE } };
                self.add(placement, corner, limits)?;
            }
            return Ok(());
        }

        let mirror = is_mirror(world);
        let mut indices = HashMap::new();
        for face in mesh.parts.iter().flat_map(|part| part.faces()) {
            if face.len() > limits.max_face_corners {
                return Err(too_large(KIND, format!("more than {} corners in a face", limits.max_face_corners)));
            }
            self.triangles = self.triangles.saturating_add(face.len() - 2);
            if self.triangles > limits.max_triangles {
                return Err(too_large(KIND, format!("more than {} triangles", limits.max_triangles)));
            }
            let count = u32::try_from(face.len()).map_err(|_| too_large(KIND, "face corner count exceeds uint"))?;
            let more_words = face.len().saturating_add(1);
            if self.face_words.len().saturating_add(more_words) > limits.max_data_bytes / size_of::<u32>() {
                return Err(too_large(KIND, "face data exceeds the output byte limit"));
            }
            reserve(self.face_words.try_reserve(more_words))?;
            self.face_words.push(count);
            self.faces += 1;

            let ordered = (0..face.len()).map(|i| face[if mirror { face.len() - 1 - i } else { i }]);
            for corner in ordered {
                if indices.len() == indices.capacity() {
                    reserve(indices.try_reserve(1))?;
                }
                let index = match indices.entry(corner) {
                    Entry::Occupied(entry) => *entry.get(),
                    Entry::Vacant(entry) => *entry.insert(self.add(placement, corner, limits)?),
                };
                self.face_words.push(index);
            }
        }
        Ok(())
    }

    fn add(&mut self, placement: usize, corner: Corner, limits: &Limits) -> Result<u32> {
        if self.vertices.len() >= limits.max_vertices || self.vertices.len() >= limits.max_data_bytes / POSITION_BYTES {
            return Err(too_large(KIND, "vertex data exceeds the output limit"));
        }
        let index = u32::try_from(self.vertices.len()).map_err(|_| too_large(KIND, "vertex index exceeds uint"))?;
        reserve(self.vertices.try_reserve(1))?;
        self.vertices.push(Index { placement, corner });
        Ok(index)
    }

    fn encode(self, scene: &Scene, placements: &[(usize, Mat4)], texture_file: Option<&str>, limits: &Limits) -> Result<Vec<u8>> {
        let has_vertices = !self.vertices.is_empty();
        let normals = has_vertices && self.vertices.iter().all(|v| v.corner.normal != NONE);
        let uvs = has_vertices && self.vertices.iter().all(|v| v.corner.uv != NONE);
        let colours = has_vertices && self.vertices.iter().all(|v| !scene.meshes[placements[v.placement].0].colors.is_empty());
        let header = header(self.vertices.len(), self.faces, normals, uvs, colours, texture_file)?;
        let stride = POSITION_BYTES + usize::from(normals) * POSITION_BYTES + usize::from(uvs) * size_of::<[f32; 2]>() + usize::from(colours) * 4;
        let bytes = header.len().saturating_add(self.vertices.len().saturating_mul(stride)).saturating_add(self.face_words.len() * size_of::<u32>());
        if bytes > limits.max_data_bytes {
            return Err(too_large(KIND, "mesh exceeds the output byte limit"));
        }

        let mut out = header.into_bytes();
        reserve(out.try_reserve_exact(bytes - out.len()))?;
        for vertex in self.vertices {
            let (index, world) = &placements[vertex.placement];
            let mesh = &scene.meshes[*index];
            let position = vertex.corner.position as usize;
            write_finite(&mut out, transform_point(world, mesh.positions[position]))?;
            if normals {
                let normal = mesh.normals[vertex.corner.normal as usize];
                write_finite(&mut out, transform_normal(world, normal))?;
            }
            if uvs {
                let [u, v] = mesh.uv_sets[0][vertex.corner.uv as usize];
                if !(u.is_finite() && v.is_finite()) {
                    return Err(malformed(KIND, "UV is not finite"));
                }
                out.extend_from_slice(&u.to_le_bytes());
                out.extend_from_slice(&(1.0 - v).to_le_bytes());
            }
            if colours {
                let rgba = mesh.colors[position];
                if !rgba.iter().all(|value| value.is_finite()) {
                    return Err(malformed(KIND, "colour is not finite"));
                }
                out.extend(rgba.map(|channel| (channel.clamp(0.0, 1.0) * 255.0).round() as u8));
            }
        }
        for word in self.face_words {
            out.extend_from_slice(&word.to_le_bytes());
        }
        Ok(out)
    }
}

const POSITION_BYTES: usize = size_of::<[f64; 3]>();

fn reserve(result: std::result::Result<(), std::collections::TryReserveError>) -> Result<()> {
    result.map_err(|_| too_large(KIND, "could not reserve memory for the output mesh"))
}

fn write_finite(out: &mut Vec<u8>, xyz: [f64; 3]) -> Result<()> {
    if !xyz.iter().all(|value| value.is_finite()) {
        return Err(malformed(KIND, "position or normal is not finite"));
    }
    for value in xyz {
        out.extend_from_slice(&value.to_le_bytes());
    }
    Ok(())
}

fn header(vertex_count: usize, face_count: usize, normals: bool, uvs: bool, colours: bool, texture_file: Option<&str>) -> Result<String> {
    let mut header = String::from("ply\nformat binary_little_endian 1.0\n");
    if let Some(name) = texture_file {
        if vertex_count > 0 && !uvs {
            return Err(malformed(KIND, "TextureFile requires first-set UVs for every output vertex"));
        }
        if name.len() >= MAX_HEADER {
            return Err(too_large(KIND, "TextureFile name exceeds the header limit"));
        }
        let _ = writeln!(header, "comment TextureFile {name}");
    }
    let _ = writeln!(header, "element vertex {vertex_count}");
    header.push_str("property double x\nproperty double y\nproperty double z\n");
    if normals {
        header.push_str("property double nx\nproperty double ny\nproperty double nz\n");
    }
    if uvs {
        header.push_str("property float s\nproperty float t\n");
    }
    if colours {
        header.push_str("property uchar red\nproperty uchar green\nproperty uchar blue\nproperty uchar alpha\n");
    }
    if face_count > 0 {
        let _ = writeln!(header, "element face {face_count}\nproperty list uint uint vertex_indices");
    }
    header.push_str("end_header\n");
    if header.len() > MAX_HEADER {
        return Err(too_large(KIND, "header exceeds the PLY header limit"));
    }
    Ok(header)
}
