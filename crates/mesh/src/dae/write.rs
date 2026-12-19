use std::fmt::{Display, Write as _};

use craft_xml::Writer;

use crate::{AlphaMode, Corner, Limits, Material, Mesh, NONE, Part, Result, Scene, TextureRef, Wrap, malformed, too_large};

use super::{KIND, MAX_XML_DEPTH};

// XML levels from the document root through an instance_material at scene depth zero.
const MATERIAL_BINDING_DEPTH: usize = 8;

/// Write static geometry in [COLLADA 1.4.1](https://www.khronos.org/files/collada_spec_1_4.pdf).
///
/// The output preserves the node hierarchy, matrices, polygons, normals, aligned UV sets,
/// and material assignments. For each of normals and UVs, a face supplies the input on every
/// corner or omits it entirely.
/// The common material profile carries base colour or its named texture and wrap modes, emissive
/// colour, and blended opacity. An image used by a base-colour texture must have a URI; the caller
/// supplies those files. Alpha cutoffs, skinning, animation, cameras, lights and other material
/// channels are outside this writer. Input is in Y-up metres.
pub fn write(scene: &Scene, limits: &Limits) -> Result<Vec<u8>> {
    scene.validate()?;
    if scene.meshes.len() > limits.max_meshes || scene.materials.len() > limits.max_materials {
        return Err(too_large(KIND, "too many meshes or materials"));
    }

    let mut out = Output { xml: Writer::document(), max_bytes: limits.max_data_bytes };
    out.xml.tag("COLLADA").attrs(&[("xmlns", "http://www.collada.org/2005/11/COLLADASchema"), ("version", "1.4.1")]).open();
    asset(&mut out.xml);
    materials(&mut out, scene)?;
    geometries(&mut out, scene, limits)?;
    if !scene.roots.is_empty() {
        out.xml.tag("library_visual_scenes").open();
        out.xml.tag("visual_scene").attr("id", "scene").open();
        let mut visits = 0;
        for &index in &scene.roots {
            node(&mut out, scene, limits, index, 0, &mut visits)?;
        }
        out.xml.close();
        out.xml.close();
        out.xml.tag("scene").open();
        out.xml.tag("instance_visual_scene").attr("url", "#scene").empty();
        out.xml.close();
    }
    out.xml.close();
    out.check()?;
    Ok(out.xml.finish().into_bytes())
}

struct Output {
    xml: Writer,
    max_bytes: usize,
}

impl Output {
    fn check(&self) -> Result<()> {
        if self.xml.as_str().len() > self.max_bytes {
            return Err(too_large(KIND, "file exceeds the output byte limit"));
        }
        Ok(())
    }

    fn numbers<T: Display>(&mut self, values: impl IntoIterator<Item = T>) -> Result<()> {
        let mut chunk = String::new();
        for value in values {
            let _ = write!(chunk, "{value} ");
            if chunk.len() >= 4096 {
                self.xml.text(&chunk);
                self.check()?;
                chunk.clear();
            }
        }
        self.xml.text(&chunk);
        self.check()
    }
}

fn asset(xml: &mut Writer) {
    xml.tag("asset").open();
    // The schema requires these timestamps even when a scene has no date metadata.
    xml.tag("created").text("1970-01-01T00:00:00Z");
    xml.tag("modified").text("1970-01-01T00:00:00Z");
    xml.tag("unit").attrs(&[("meter", "1"), ("name", "metre")]).empty();
    xml.tag("up_axis").text("Y_UP");
    xml.close();
}

fn name(label: &str, fallback: &str) -> String {
    if label.is_empty() {
        return fallback.into();
    }
    let mut name = String::new();
    for (index, ch) in label.chars().enumerate() {
        let valid = ch.is_alphabetic() || ch == '_' || (index > 0 && (ch.is_ascii_digit() || matches!(ch, '-' | '.')));
        if index == 0 && ch.is_ascii_digit() {
            name.push('_');
            name.push(ch);
        } else {
            name.push(if valid { ch } else { '_' });
        }
    }
    name
}

fn base_texture(scene: &Scene, material: &Material) -> Result<Option<TextureRef>> {
    let Some(texture) = material.base_color_texture else { return Ok(None) };
    let image = &scene.images[texture.image];
    if !image.uri.as_deref().is_some_and(|uri| !uri.is_empty() && !uri.chars().any(char::is_control)) {
        return Err(malformed(KIND, "base-colour texture needs an image URI"));
    }
    Ok(Some(texture))
}

fn wrap_mode(wrap: Wrap) -> &'static str {
    match wrap {
        Wrap::Repeat => "WRAP",
        Wrap::Clamp => "CLAMP",
        Wrap::Mirror => "MIRROR",
    }
}

fn texture_input(xml: &mut Writer) {
    xml.tag("texture").attrs(&[("texture", "image-sampler"), ("texcoord", "BASE_UV")]).empty();
}

fn materials(out: &mut Output, scene: &Scene) -> Result<()> {
    if scene.materials.is_empty() {
        return Ok(());
    }
    let textures = scene.materials.iter().map(|mat| base_texture(scene, mat)).collect::<Result<Vec<_>>>()?;
    let images: std::collections::BTreeSet<_> = textures.iter().flatten().map(|texture| texture.image).collect();
    if !images.is_empty() {
        out.xml.tag("library_images").open();
        for image in images {
            let uri = scene.images[image].uri.as_deref().ok_or_else(|| malformed(KIND, "base-colour texture is missing its URI"))?;
            out.xml.tag("image").attr("id", format_args!("image-{image}")).open();
            out.xml.tag("init_from").text(uri);
            out.xml.close();
            out.check()?;
        }
        out.xml.close();
    }

    out.xml.tag("library_effects").open();
    for (index, (material, texture)) in scene.materials.iter().zip(textures).enumerate() {
        out.xml.tag("effect").attr("id", format_args!("effect-{index}")).open();
        out.xml.tag("profile_COMMON").open();
        if let Some(texture) = texture {
            out.xml.tag("newparam").attr("sid", "image-surface").open();
            out.xml.tag("surface").attr("type", "2D").open();
            out.xml.tag("init_from").text(&format!("image-{}", texture.image));
            out.xml.close();
            out.xml.close();
            out.xml.tag("newparam").attr("sid", "image-sampler").open();
            out.xml.tag("sampler2D").open();
            out.xml.tag("source").text("image-surface");
            out.xml.tag("wrap_s").text(wrap_mode(texture.wrap[0]));
            out.xml.tag("wrap_t").text(wrap_mode(texture.wrap[1]));
            out.xml.close();
            out.xml.close();
        }
        out.xml.tag("technique").attr("sid", "common").open();
        out.xml.tag("lambert").open();
        let [r, g, b] = material.emissive;
        colour(out, "emission", [r, g, b, 1.0])?;
        let [r, g, b, alpha] = material.base_color;
        if !alpha.is_finite() {
            return Err(malformed(KIND, "material opacity is not finite"));
        }
        let opaque = material.alpha_mode == AlphaMode::Opaque;
        if texture.is_some() {
            out.xml.tag("diffuse").open();
            texture_input(&mut out.xml);
            out.xml.close();
        } else {
            colour(out, "diffuse", [r, g, b, if opaque { 1.0 } else { alpha }])?;
        }
        let texture_alpha = material.alpha_mode == AlphaMode::Blend && texture.is_some();
        if texture_alpha || (!opaque && alpha < 1.0) {
            out.xml.tag("transparent").attr("opaque", "A_ONE").open();
            if texture_alpha {
                texture_input(&mut out.xml);
            } else {
                out.xml.tag("color").open();
                out.numbers([1.0, 1.0, 1.0, alpha.clamp(0.0, 1.0)])?;
                out.xml.close();
            }
            out.xml.close();
            let multiplier = if texture_alpha { alpha.clamp(0.0, 1.0) } else { 1.0 };
            out.xml.tag("transparency").open();
            out.xml.tag("float").text(&multiplier.to_string());
            out.xml.close();
        }
        out.xml.close();
        out.xml.close();
        out.xml.close();
        out.xml.close();
        out.check()?;
    }
    out.xml.close();

    out.xml.tag("library_materials").open();
    for (index, material) in scene.materials.iter().enumerate() {
        let id = format!("material-{index}");
        out.xml.tag("material").attr("id", &id).attr("name", name(&material.name, &id)).open();
        out.xml.tag("instance_effect").attr("url", format_args!("#effect-{index}")).empty();
        out.xml.close();
        out.check()?;
    }
    out.xml.close();
    Ok(())
}

fn colour(out: &mut Output, tag: &str, colour: [f32; 4]) -> Result<()> {
    if !colour.iter().all(|v| v.is_finite()) {
        return Err(malformed(KIND, "material colour is not finite"));
    }
    out.xml.tag(tag).open();
    out.xml.tag("color").open();
    out.numbers(colour)?;
    out.xml.close();
    out.xml.close();
    Ok(())
}

fn geometries(out: &mut Output, scene: &Scene, limits: &Limits) -> Result<()> {
    if scene.meshes.is_empty() {
        return Ok(());
    }
    out.xml.tag("library_geometries").open();
    let (mut parts, mut triangles) = (0usize, 0usize);
    for (index, mesh) in scene.meshes.iter().enumerate() {
        if mesh.positions.is_empty() || mesh.parts.iter().all(|p| p.corners.is_empty()) {
            return Err(malformed(KIND, "mesh has no polygons"));
        }
        let id = format!("geometry-{index}");
        out.xml.tag("geometry").attr("id", &id).attr("name", name(&mesh.name, &id)).open();
        out.xml.tag("mesh").open();
        let positions = format!("{id}-positions");
        let normals = format!("{id}-normals");
        let vertices = format!("{id}-vertices");
        source(out, &positions, ["X", "Y", "Z"], mesh.positions.len(), mesh.positions.iter().copied(), limits)?;
        if !mesh.normals.is_empty() {
            source(out, &normals, ["X", "Y", "Z"], mesh.normals.len(), mesh.normals.iter().copied(), limits)?;
        }
        for (set, uvs) in mesh.uv_sets.iter().enumerate().filter(|(_, uvs)| !uvs.is_empty()) {
            let values = uvs.iter().map(|&[u, v]| [f64::from(u), 1.0 - f64::from(v)]);
            source(out, &format!("{id}-uv-{set}"), ["S", "T"], uvs.len(), values, limits)?;
        }
        out.xml.tag("vertices").attr("id", &vertices).open();
        out.xml.tag("input").attr("semantic", "POSITION").attr("source", format_args!("#{positions}")).empty();
        out.xml.close();

        for part in mesh.parts.iter().filter(|p| !p.corners.is_empty()) {
            triangles = triangles.saturating_add(part.triangle_count());
            if triangles > limits.max_triangles {
                return Err(too_large(KIND, "too many parts or triangles"));
            }
            primitives(out, scene, mesh, part, &id, limits, &mut parts)?;
        }
        out.xml.close();
        out.xml.close();
        out.check()?;
    }
    out.xml.close();
    Ok(())
}

fn source<const N: usize>(
    out: &mut Output,
    id: &str,
    parameters: [&str; N],
    count: usize,
    values: impl IntoIterator<Item = [f64; N]>,
    limits: &Limits,
) -> Result<()> {
    if count > limits.max_vertices {
        return Err(too_large(KIND, "attribute pool exceeds the vertex limit"));
    }
    let array = format!("{id}-array");
    out.xml.tag("source").attr("id", id).open();
    out.xml.tag("float_array").attr("id", &array).attr("count", count * N).open();
    let mut values = values.into_iter();
    let mut rows = Vec::with_capacity(256);
    loop {
        rows.clear();
        rows.extend(values.by_ref().take(256));
        if rows.is_empty() {
            break;
        }
        if !rows.iter().flatten().all(|value| value.is_finite()) {
            return Err(malformed(KIND, "geometry attribute is not finite"));
        }
        out.numbers(rows.iter().flatten())?;
    }
    out.xml.close();
    out.xml.tag("technique_common").open();
    out.xml.tag("accessor").attr("source", format_args!("#{array}")).attr("count", count).attr("stride", N).open();
    for name in parameters {
        out.xml.tag("param").attr("name", name).attr("type", "float").empty();
    }
    out.xml.close();
    out.xml.close();
    out.xml.close();
    out.check()
}

fn primitives(out: &mut Output, scene: &Scene, mesh: &Mesh, part: &Part, id: &str, limits: &Limits, parts: &mut usize) -> Result<()> {
    let texture = part.material.and_then(|index| scene.materials[index].base_color_texture);
    let inputs = |corner: &Corner| (corner.normal != NONE, corner.uv != NONE);
    // COLLADA requires an index for each declared input at every corner.
    for face in part.faces() {
        if face.len() > limits.max_face_corners {
            return Err(too_large(KIND, "face exceeds the corner limit"));
        }
        let attributes = inputs(&face[0]);
        if face[1..].iter().any(|corner| inputs(corner) != attributes) {
            return Err(malformed(KIND, "face has partially populated normals or UVs"));
        }
    }
    let mut faces = part.faces().peekable();
    let (mut first_face, mut first_corner) = (0, 0);
    while let Some(face) = faces.next() {
        let attributes @ (_, has_uvs) = inputs(&face[0]);
        if let Some(texture) = texture
            && (!has_uvs || texture.uv_set as usize >= mesh.uv_sets.len())
        {
            return Err(malformed(KIND, "base-colour texture names a UV set the geometry does not have"));
        }
        *parts = parts.saturating_add(1);
        if *parts > limits.max_parts {
            return Err(too_large(KIND, "too many parts or triangles"));
        }
        let (mut end_face, mut end_corner) = (first_face + 1, first_corner + face.len());
        while let Some(next) = faces.next_if(|next| inputs(&next[0]) == attributes) {
            end_face += 1;
            end_corner += next.len();
        }
        primitive(out, mesh, part, id, first_face..end_face, &part.corners[first_corner..end_corner], attributes)?;
        (first_face, first_corner) = (end_face, end_corner);
    }
    Ok(())
}

fn primitive(
    out: &mut Output,
    mesh: &Mesh,
    part: &Part,
    id: &str,
    faces: std::ops::Range<usize>,
    corners: &[Corner],
    (has_normals, has_uvs): (bool, bool),
) -> Result<()> {
    let tag = if part.face_sizes.is_empty() { "triangles" } else { "polylist" };
    out.xml.tag(tag).attr("count", faces.len()).attr_opt("material", part.material.map(|m| format!("slot-{m}"))).open();
    out.xml.tag("input").attr("semantic", "VERTEX").attr("source", format_args!("#{id}-vertices")).attr("offset", 0).empty();
    if has_normals {
        out.xml.tag("input").attr("semantic", "NORMAL").attr("source", format_args!("#{id}-normals")).attr("offset", 1).empty();
    }
    let uv_offset = 1 + u8::from(has_normals);
    if has_uvs {
        for set in 0..mesh.uv_sets.len() {
            out.xml
                .tag("input")
                .attr("semantic", "TEXCOORD")
                .attr("source", format_args!("#{id}-uv-{set}"))
                .attr("offset", uv_offset)
                .attr("set", set)
                .empty();
        }
    }
    if tag == "polylist" {
        out.xml.tag("vcount").open();
        out.numbers(&part.face_sizes[faces])?;
        out.xml.close();
    }
    out.xml.tag("p").open();
    for corners in corners.chunks(256) {
        let words = corners
            .iter()
            .flat_map(|corner| std::iter::once(corner.position).chain(has_normals.then_some(corner.normal)).chain(has_uvs.then_some(corner.uv)));
        out.numbers(words)?;
    }
    out.xml.close();
    out.xml.close();
    out.check()
}

fn node(out: &mut Output, scene: &Scene, limits: &Limits, index: usize, depth: usize, visits: &mut usize) -> Result<()> {
    if depth > limits.max_depth.min(MAX_XML_DEPTH - MATERIAL_BINDING_DEPTH) || *visits >= limits.max_nodes {
        return Err(too_large(KIND, "scene graph exceeds the output depth or node limit"));
    }
    *visits += 1;
    let node = &scene.nodes[index];
    if !node.transform.iter().all(|v| v.is_finite()) {
        return Err(malformed(KIND, "node matrix is not finite"));
    }
    let id = format!("node-{visits}");
    out.xml.tag("node").attr("id", &id).attr("name", name(&node.name, &id)).open();
    out.xml.tag("matrix").open();
    out.numbers((0..4).flat_map(|row| (0..4).map(move |column| node.transform[column * 4 + row])))?;
    out.xml.close();
    if let Some(mesh) = node.mesh {
        out.xml.tag("instance_geometry").attr("url", format_args!("#geometry-{mesh}")).open();
        bindings(out, scene, &scene.meshes[mesh], depth)?;
        out.xml.close();
    }
    for &child in &node.children {
        self::node(out, scene, limits, child, depth + 1, visits)?;
    }
    out.xml.close();
    out.check()
}

fn bindings(out: &mut Output, scene: &Scene, mesh: &Mesh, depth: usize) -> Result<()> {
    let used: std::collections::BTreeSet<_> = mesh.parts.iter().filter_map(|p| p.material).collect();
    if used.is_empty() {
        return Ok(());
    }
    out.xml.tag("bind_material").open();
    out.xml.tag("technique_common").open();
    for index in used {
        let material =
            out.xml.tag("instance_material").attr("symbol", format_args!("slot-{index}")).attr("target", format_args!("#material-{index}"));
        if let Some(texture) = scene.materials[index].base_color_texture {
            if depth >= MAX_XML_DEPTH - MATERIAL_BINDING_DEPTH {
                return Err(too_large(KIND, "textured material binding exceeds the output depth limit"));
            }
            material.open();
            out.xml.tag("bind_vertex_input").attr("semantic", "BASE_UV").attr("input_semantic", "TEXCOORD").attr("input_set", texture.uv_set).empty();
            out.xml.close();
        } else {
            material.empty();
        }
        out.check()?;
    }
    out.xml.close();
    out.xml.close();
    Ok(())
}
