//! U3D shading groups, lit-texture shaders, materials and encoded images (§§9.7.5, 9.8).
use super::{
    Budget,
    bits::Reader,
    large, malformed,
    mesh::{Appearance, AuthorMesh},
    push, reserve, unsupported,
};
use crate::{AlphaMode, Image, Limits, Material, Result, Scene, TextureRef, UvTransform, Wrap, srgb_to_linear};
use std::collections::HashMap;

const DEFAULT_COLOUR: [f32; 4] = [0.8, 0.8, 0.8, 1.0];
const MATERIAL_METADATA_BYTES: usize = 4096;
const VERTEX_ALPHA_WARNING: &str = "U3D GEQUAL mask makes passing fragments opaque instead of blending with varying vertex alpha";
const CONSTANT_VERTEX_ALPHA_WARNING: &str = "U3D GEQUAL mask makes passing fragments opaque instead of blending with constant vertex alpha";

struct Layer {
    name: String,
    uv_set: u32,
    /// The layer's Alpha Texture Channels bit (§9.8.3.8); when it is clear, the texture's alpha counts as 1.0.
    uses_alpha: bool,
    intensity: f32,
    blend: u8,
    mode: u8,
    transform: [f32; 16],
    repeat: u8,
}
struct Shader {
    name: String,
    material: String,
    flags: u32,
    alpha_reference: f32,
    alpha_function: u32,
    blend: u32,
    layers: Vec<Layer>,
}
struct Texture {
    image: Image,
    expected: Option<usize>,
    channels: u8,
    urls: Vec<String>,
}
struct Group {
    chain_index: u32,
    shaders: Vec<Option<String>>,
}
#[derive(Default)]
pub(super) struct Resources {
    materials: HashMap<String, Material>,
    shaders: Vec<Shader>,
    shader_ids: HashMap<String, usize>,
    /// Shader index to its material variant for parts missing the selected model UV set.
    untextured: HashMap<usize, usize>,
    textures: Vec<Texture>,
    texture_ids: HashMap<String, usize>,
    groups: [HashMap<String, Group>; 2],
    declared_image_bytes: usize,
    warnings: Vec<String>,
}

/// Alpha can vary across flat faces of one primitive. Only interpolate within a
/// triangle: a rejected face and an opaque face need not have any values between them.
fn vertex_blend_warning(part: &crate::Part, colours: &[[f32; 4]], opacity: f32, cutoff: f32) -> Option<&'static str> {
    let mut part_low = f32::INFINITY;
    let mut part_high = f32::NEG_INFINITY;
    let mut loses_blend = false;
    for face in part.triangles() {
        let [a, b, c] = face.map(|v| opacity * colours.get(v.position as usize).map_or(1.0, |rgba| rgba[3]));
        let low = a.min(b).min(c);
        let high = a.max(b).max(c);
        part_low = part_low.min(low);
        part_high = part_high.max(high);
        loses_blend |= low < 1.0 && high >= cutoff;
        if part_low < part_high && loses_blend {
            return Some(VERTEX_ALPHA_WARNING);
        }
    }
    // Only after the last face do we know that the passing opacity was constant throughout this primitive.
    loses_blend.then_some(CONSTANT_VERTEX_ALPHA_WARNING)
}

fn insert<K: std::hash::Hash + Eq, V>(map: &mut HashMap<K, V>, key: K, value: V, budget: &mut Budget) -> Result<()> {
    budget.bytes(128)?;
    map.try_reserve(1).map_err(|_| large("resource map allocation"))?;
    if map.insert(key, value).is_some() {
        return Err(malformed("duplicate resource name"));
    }
    Ok(())
}
impl Resources {
    fn warn(&mut self, message: &str, budget: &mut Budget) -> Result<()> {
        if !self.warnings.iter().any(|w| w == message) {
            budget.bytes(message.len())?;
            push(&mut self.warnings, message.to_owned(), budget)?;
        }
        Ok(())
    }
    pub fn consume(&mut self, kind: u32, name: String, r: &mut Reader<'_, '_>, limits: &Limits, palette: Option<u32>) -> Result<()> {
        match kind {
            0xffff_ff45 => self.group(name, r, limits, palette),
            0xffff_ff53 => self.shader(name, r, limits),
            0xffff_ff54 => self.material(name, r, limits),
            0xffff_ff55 => self.texture(name, r, limits),
            0xffff_ff5c => self.continuation(&name, r),
            _ => Err(unsupported("resource block")),
        }
    }
    fn group(&mut self, name: String, r: &mut Reader<'_, '_>, limits: &Limits, palette: Option<u32>) -> Result<()> {
        let palette = palette.filter(|p| *p < 2).ok_or_else(|| malformed("shading modifier outside a geometry/node chain"))?;
        let chain_index = r.u32()?;
        if chain_index == 0 {
            return Err(malformed("shading modifier chain index"));
        }
        let flags = r.u32()?;
        if flags & !15 != 0 {
            return Err(unsupported("shading modifier attributes"));
        }
        let count = r.u32()? as usize;
        if count > limits.max_parts {
            return Err(large("shader list count"));
        }
        let mut shaders = Vec::new();
        for _ in 0..count {
            let count = r.u32()? as usize;
            if count > limits.max_materials {
                return Err(large("shader count"));
            }
            let mut first = None;
            for i in 0..count {
                let shader = r.string()?;
                if i == 0 {
                    first = Some(shader);
                }
            }
            if count > 1 {
                self.warn("U3D multiple shader passes are represented by the first shader only", r.budget)?;
            }
            push(&mut shaders, first, r.budget)?;
        }
        if flags & 1 != 0 {
            let groups = self.groups.get_mut(palette as usize).ok_or_else(|| malformed("shading palette"))?;
            if let Some(previous) = groups.get(&name) {
                if chain_index <= previous.chain_index {
                    return Err(malformed("shading modifiers out of chain order"));
                }
                groups.insert(name, Group { chain_index, shaders });
            } else {
                insert(groups, name, Group { chain_index, shaders }, r.budget)?;
            }
        }
        Ok(())
    }
    fn material(&mut self, name: String, r: &mut Reader<'_, '_>, limits: &Limits) -> Result<()> {
        if self.materials.len() >= limits.max_materials {
            return Err(large("material count"));
        }
        let flags = r.u32()?;
        if flags & !63 != 0 {
            return Err(unsupported("material attributes"));
        }
        let ambient = r.vector::<3>()?;
        let diffuse = r.vector::<3>()?;
        let specular = r.vector::<3>()?;
        let emissive = r.vector::<3>()?;
        let reflectivity = r.f32()?;
        let opacity = r.f32()?;
        // ECMA-363 names no colour space. Like the other Phong-style colours this crate reads
        // (MTL, FBX, STL, 3MF), U3D material colours are taken as display values and stored
        // linear. Ambient and specular terms stay in `extras` as written.
        let rgb = if flags & 2 != 0 { diffuse.map(srgb_to_linear) } else { [0.0; 3] };
        let alpha = if flags & 32 != 0 { opacity } else { 1.0 };
        r.budget.bytes(name.len() + 2048)?;
        let mut material = Material::plain(name.clone(), [rgb[0], rgb[1], rgb[2], alpha]);
        if flags & 8 != 0 {
            material.emissive = emissive.map(srgb_to_linear);
        }
        if material.base_color.iter().chain(&material.emissive).any(|v| !v.is_finite()) {
            return Err(malformed("material colour overflows after conversion to linear"));
        }
        if alpha < 1.0 {
            material.alpha_mode = AlphaMode::Blend;
        }
        // The shared model is metallic/roughness, not U3D's ambient/diffuse/specular model.
        // Preserve the authored terms instead of claiming a lossless BRDF conversion.
        material.extras =
            Some(serde_json::json!({"u3d": {"attributes": flags,"ambient": ambient,"specular": specular,"reflectivity": reflectivity}}));
        if flags & (1 | 4 | 16) != 0 {
            self.warn("U3D ambient/specular/reflectivity terms are retained in material metadata, not converted to a PBR BRDF", r.budget)?;
        }
        insert(&mut self.materials, name, material, r.budget)
    }
    fn shader(&mut self, name: String, r: &mut Reader<'_, '_>, limits: &Limits) -> Result<()> {
        if self.shaders.len() >= limits.max_materials {
            return Err(large("shader count"));
        }
        let flags = r.u32()?;
        if flags & !7 != 0 {
            return Err(unsupported("lit-texture shader attributes"));
        }
        let alpha_reference = r.f32()?;
        let alpha_function = r.u32()?;
        let blend = r.u32()?;
        let passes = r.u32()?;
        let channels = r.u32()?;
        let alpha_channels = r.u32()?;
        if channels & !255 != 0 || alpha_channels & !channels != 0 {
            return Err(malformed("shader channel mask"));
        }
        let material = r.string()?;
        let mut layers = Vec::new();
        for uv_set in 0..8 {
            if channels & (1 << uv_set) == 0 {
                continue;
            }
            let texture = r.string()?;
            if texture.is_empty() && !self.texture_ids.contains_key("") {
                self.add_default_texture(limits, r.budget)?;
            }
            let intensity = r.f32()?;
            let texture_blend = r.u8()?;
            let source = r.u8()?;
            let _constant = r.f32()?;
            let mode = r.u8()?;
            let transform = r.vector::<16>()?;
            let _wrap_transform = r.vector::<16>()?;
            let repeat = r.u8()?;
            if texture_blend > 3 || source > 1 || mode > 4 || repeat & !3 != 0 {
                return Err(malformed("texture shader parameters"));
            }
            let uses_alpha = alpha_channels & (1 << uv_set) != 0;
            if source != 0 || texture_blend != 0 || mode != 0 || uses_alpha {
                self.warn(
                    "U3D texture blending, generated coordinates or per-layer alpha cannot be represented exactly by the shared material",
                    r.budget,
                )?;
            }
            if uv_transform(transform).is_none() {
                self.warn("U3D texture transforms with shear or projection are not applied", r.budget)?;
            }
            push(&mut layers, Layer { name: texture, uv_set, uses_alpha, intensity, blend: texture_blend, mode, transform, repeat }, r.budget)?;
        }
        if layers.len() > 1 {
            self.warn("U3D additional texture layers are retained as images; only the first is mapped to the base-colour slot", r.budget)?;
        }
        if passes != 1 {
            self.warn("U3D render-pass selection is not represented in the shared scene", r.budget)?;
        }
        // Only FB_ALPHA_BLEND (§9.8.3.5) is represented by ordinary material opacity.
        if blend != 0x606 {
            self.warn("U3D framebuffer blend mode not applied; see u3d_shader.colour_blend in material extras", r.budget)?;
        }
        r.budget.bytes(name.len())?;
        insert(&mut self.shader_ids, name.clone(), self.shaders.len(), r.budget)?;
        push(&mut self.shaders, Shader { name, material, flags, alpha_reference, alpha_function, blend, layers }, r.budget)
    }

    fn count_image_bytes(&mut self, count: usize, limits: &Limits) -> Result<()> {
        self.declared_image_bytes =
            self.declared_image_bytes.checked_add(count).filter(|n| *n <= limits.max_data_bytes).ok_or_else(|| large("total encoded image bytes"))?;
        Ok(())
    }

    // The empty name refers to a palette entry, not a missing declaration (§§5.2.9, 8.2).
    fn add_default_texture(&mut self, limits: &Limits, budget: &mut Budget) -> Result<()> {
        if self.textures.len() >= limits.max_materials {
            return Err(large("image count"));
        }
        let data = default_texture_png(budget)?;
        self.count_image_bytes(data.len(), limits)?;
        let mime = "image/png";
        budget.bytes(mime.len())?;
        let image = Image { mime_type: Some(mime.to_owned()), data: Some(data), ..Image::default() };
        insert(&mut self.texture_ids, String::new(), self.textures.len(), budget)?;
        push(&mut self.textures, Texture { image, expected: None, channels: 0x0e, urls: Vec::new() }, budget)
    }

    fn texture(&mut self, name: String, r: &mut Reader<'_, '_>, limits: &Limits) -> Result<()> {
        if self.textures.len() >= limits.max_materials {
            return Err(large("image count"));
        }
        let height = r.u32()? as usize;
        let width = r.u32()? as usize;
        if height == 0 || width == 0 {
            return Err(malformed("zero texture dimension"));
        }
        if width.checked_mul(height).and_then(|n| n.checked_mul(4)).is_none_or(|n| n > limits.max_data_bytes) {
            return Err(large("texture dimensions"));
        }
        let channels = r.u8()?;
        if !matches!(channels, 1 | 14 | 15 | 16 | 17) {
            return Err(malformed("texture image channels"));
        }
        if r.u32()? != 1 {
            return Err(unsupported("textures composed from multiple continuation images"));
        }
        let compression = r.u8()?;
        let mime = match compression {
            1 | 3 => "image/jpeg",
            2 => "image/png",
            4 => "image/tiff",
            _ => return Err(unsupported("image compression type")),
        };
        if r.u8()? != channels {
            return Err(unsupported("partial-channel texture image"));
        }
        let flags = r.u16()?;
        if flags & !1 != 0 {
            return Err(unsupported("image continuation attributes"));
        }
        r.budget.bytes(name.len() + mime.len())?;
        let mut image = Image { name: name.clone(), mime_type: Some(mime.to_owned()), ..Image::default() };
        let mut urls = Vec::new();
        let expected = if flags & 1 == 0 {
            let count = r.u32()? as usize;
            self.count_image_bytes(count, limits)?;
            image.data = Some(Vec::new());
            Some(count)
        } else {
            let count = r.u32()? as usize;
            if count > limits.max_extras {
                return Err(large("image URL count"));
            }
            for i in 0..count {
                let uri = r.string()?;
                if i == 0 {
                    r.budget.bytes(uri.len())?;
                    image.uri = Some(uri.clone());
                }
                push(&mut urls, uri, r.budget)?;
            }
            self.warn("U3D external images are listed but not loaded", r.budget)?;
            None
        };
        insert(&mut self.texture_ids, name, self.textures.len(), r.budget)?;
        push(&mut self.textures, Texture { image, expected, channels, urls }, r.budget)
    }
    fn continuation(&mut self, name: &str, r: &mut Reader<'_, '_>) -> Result<()> {
        let index = *self.texture_ids.get(name).ok_or_else(|| malformed("texture continuation without a declaration"))?;
        if r.u32()? != 0 {
            return Err(malformed("texture continuation image index"));
        }
        let image = self.textures.get_mut(index).ok_or_else(|| malformed("texture index"))?;
        let expected = image.expected.ok_or_else(|| malformed("embedded continuation for an external image"))?;
        let data = r.raw_rest()?;
        let out = image.image.data.as_mut().ok_or_else(|| malformed("missing texture byte buffer"))?;
        if data.len() > expected.saturating_sub(out.len()) {
            return Err(malformed("texture continuation exceeds declared byte count"));
        }
        reserve(out, data.len(), r.budget)?;
        out.extend_from_slice(data);
        Ok(())
    }

    fn warn_defaults(&mut self, budget: &mut Budget) -> Result<()> {
        let mut missing_material = false;
        for shader in &self.shaders {
            budget.work(1)?;
            missing_material |= !shader.material.is_empty() && !self.materials.contains_key(&shader.material);
        }
        let mut missing_shader = false;
        for name in self.groups.iter().flat_map(|groups| groups.values()).flat_map(|group| &group.shaders).flatten() {
            budget.work(1)?;
            missing_shader |= !name.is_empty() && !self.shader_ids.contains_key(name);
        }
        if missing_material {
            self.warn("U3D undefined material references use the default material", budget)?;
        }
        if missing_shader {
            self.warn("U3D undefined shader references use default shading", budget)?;
        }
        Ok(())
    }

    pub fn resolve(&mut self, scene: &mut Scene, limits: &Limits, budget: &mut Budget) -> Result<()> {
        self.warn_defaults(budget)?;
        if self.textures.iter().any(|t| t.channels == 1) {
            self.warn("U3D alpha-only textures are retained as images, not mapped to base colour", budget)?;
        }
        for texture in &mut self.textures {
            if texture.expected.is_some_and(|n| texture.image.data.as_ref().map_or(0, Vec::len) != n) {
                return Err(malformed("incomplete texture continuation"));
            }
            for uri in texture.urls.drain(..) {
                push(&mut scene.external, uri, budget)?;
            }
            push(&mut scene.images, std::mem::take(&mut texture.image), budget)?;
        }
        let mut skipped_alpha_tests = 0usize;
        let mut kept_ignored_alpha = false;
        for shader in &self.shaders {
            budget.bytes(MATERIAL_METADATA_BYTES + shader.name.len() + self.materials.get(&shader.material).map_or(0, |m| m.name.len()))?;
            let mut material = self.materials.get(&shader.material).cloned().unwrap_or_else(|| Material::plain("U3D default", DEFAULT_COLOUR));
            material.name = shader.name.clone();
            material.unlit = shader.flags & 1 == 0;
            // U3D culling belongs to model nodes; preserve their masks separately.
            material.double_sided = true;
            if shader.flags & 2 != 0 {
                if shader.alpha_function == 0x616 {
                    // GEQUAL tests before framebuffer blending (§§9.8.3.4–5). A passing constant
                    // opacity still blends; a GLB mask would make every passing fragment opaque.
                    let constant_blend_passes = shader.blend == 0x606
                        && shader.layers.is_empty()
                        && shader.flags & 4 == 0
                        && material.alpha_mode == AlphaMode::Blend
                        && material.base_color[3] >= shader.alpha_reference;
                    if !constant_blend_passes {
                        material.alpha_mode = AlphaMode::Mask(shader.alpha_reference);
                    }
                } else {
                    skipped_alpha_tests += 1;
                }
            }
            if let Some(layer) = shader.layers.first() {
                let image = *self.texture_ids.get(&layer.name).ok_or_else(|| malformed("shader references an undefined texture"))?;
                let transform = uv_transform(layer.transform);
                if layer.mode == 0 && self.textures.get(image).is_some_and(|t| t.channels != 1) {
                    material.base_color_texture = Some(TextureRef {
                        image,
                        uv_set: layer.uv_set,
                        wrap: [
                            if layer.repeat & 1 != 0 { Wrap::Repeat } else { Wrap::Clamp },
                            if layer.repeat & 2 != 0 { Wrap::Repeat } else { Wrap::Clamp },
                        ],
                        transform,
                    });
                    // A clear alpha bit takes the texel alpha as 1.0 (§9.8.3.8), which the base-colour slot cannot
                    // express: an RGBA or luminance-alpha image (§9.8.5.1.2.3) still masks or blends with its alpha.
                    kept_ignored_alpha |= !layer.uses_alpha
                        && self.textures.get(image).is_some_and(|t| t.channels & 1 != 0)
                        && matches!(material.alpha_mode, AlphaMode::Mask(_) | AlphaMode::Blend);
                    if layer.blend == 0 {
                        for c in material.base_color.iter_mut().take(3) {
                            *c *= layer.intensity;
                        }
                    }
                }
            }
            if material.base_color.iter().any(|v| !v.is_finite()) {
                return Err(malformed("texture intensity overflows the material colour"));
            }
            let old = material.extras.take();
            material.extras = Some(
                serde_json::json!({"u3d_material":old,"u3d_shader":{"attributes":shader.flags,"alpha_function":shader.alpha_function,"colour_blend":shader.blend,"first_texture_transform":shader.layers.first().map(|layer|layer.transform)}}),
            );
            if scene.materials.len() >= limits.max_materials {
                return Err(large("resolved material count"));
            }
            push(&mut scene.materials, material, budget)?;
        }
        if skipped_alpha_tests > 0 {
            // Concatenate at the final size and charge the temporary digits too.
            let count = skipped_alpha_tests.to_string();
            let message = ["U3D alpha comparison not applied to ", &count, " shader(s); see u3d_shader.alpha_function in material extras"].concat();
            budget.bytes(count.capacity() + message.capacity())?;
            push(&mut scene.warnings, message, budget)?;
        }
        if kept_ignored_alpha {
            self.warn("U3D base-colour texture alpha still affects masked or blended coverage where the shader ignores it", budget)?;
        }
        for warning in self.warnings.drain(..) {
            push(&mut scene.warnings, warning, budget)?;
        }
        Ok(())
    }
    pub fn palette(&self, name: &str, palette: u32, count: usize, budget: &mut Budget) -> Result<Option<Vec<Appearance>>> {
        let Some(group) = self.groups.get(palette as usize).and_then(|g| g.get(name)) else { return Ok(None) };
        let mut out = Vec::new();
        for i in 0..count {
            // A missing list or an empty shader name selects the default shader (§§9.7.5.4, 8.2),
            // which ignores vertex colours (§8.4.3). An empty list or unknown name stays unbound.
            let appearance = match group.shaders.get(i).map(Option::as_deref) {
                None | Some(Some("")) => Appearance { material: None, vertex_colours: false },
                Some(name) => {
                    let material = name.and_then(|s| self.shader_ids.get(s)).copied();
                    let vertex_colours = material.and_then(|id| self.shaders.get(id)).is_none_or(|s| s.flags & 4 != 0);
                    Appearance { material, vertex_colours }
                }
            };
            push(&mut out, appearance, budget)?;
        }
        Ok(Some(out))
    }

    /// Bind either a resource or a node palette. Only model coordinates (§9.8.3.10.6)
    /// produce a texture slot. Its channel (§9.8.3.7) selects a layer of this part's
    /// shading description (§9.6.1.1.3.9), not the mesh-wide, padded UV arrays.
    pub fn add_mesh(&mut self, source: &AuthorMesh, palette: &[Appearance], scene: &mut Scene, limits: &Limits, budget: &mut Budget) -> Result<()> {
        let mut mesh = source.convert(palette, budget, limits)?;
        for (part, shading) in mesh.parts.iter_mut().zip(&source.shading) {
            budget.work(1)?;
            let Some(id) = part.material.filter(|_| !part.corners.is_empty()) else { continue };
            let material = scene.materials.get(id).ok_or_else(|| malformed("part material index"))?;
            if shading.has_diffuse_corners
                && let AlphaMode::Mask(cutoff) = material.alpha_mode
                && cutoff < 1.0
                && self.shaders.get(id).is_some_and(|s| s.flags & 4 != 0 && s.layers.is_empty() && s.blend == 0x606)
                && let Some(message) = vertex_blend_warning(part, &mesh.colors, material.base_color[3], cutoff)
                && !scene.warnings.iter().any(|w| w == message)
            {
                budget.bytes(message.len())?;
                push(&mut scene.warnings, message.to_owned(), budget)?;
            }
            if material.base_color_texture.is_none_or(|t| (t.uv_set as usize) < shading.layers) {
                continue;
            }
            if let Some(&index) = self.untextured.get(&id) {
                part.material = Some(index);
                continue;
            }
            let index = scene.materials.len();
            if index >= limits.max_materials {
                return Err(large("resolved material count"));
            }
            if self.untextured.is_empty() {
                let message = "U3D base-colour textures were omitted on parts missing the selected UV set";
                budget.bytes(message.len())?;
                push(&mut scene.warnings, message.to_owned(), budget)?;
            }
            // Keep the shared shader intact. Its texture intensity (§9.8.3.10.2) was
            // folded into the colour, so recover the original rather than dividing it out.
            budget.bytes(MATERIAL_METADATA_BYTES + material.name.len())?;
            let mut plain = material.clone();
            plain.base_color_texture = None;
            plain.base_color = self.shaders.get(id).and_then(|s| self.materials.get(&s.material)).map_or(DEFAULT_COLOUR, |m| m.base_color);
            push(&mut scene.materials, plain, budget)?;
            insert(&mut self.untextured, id, index, budget)?;
            part.material = Some(index);
        }
        push(&mut scene.meshes, mesh, budget)
    }
}

/// ECMA-363 §8.4.1 specifies RGB samples, not encoded bytes. Store the two colours in a
/// single uncompressed PNG block so the image is usable like an embedded texture.
fn default_texture_png(budget: &mut Budget) -> Result<Vec<u8>> {
    fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
        out.extend((data.len() as u32).to_be_bytes());
        out.extend(kind);
        out.extend(data);
        let mut crc = !0u32;
        for byte in kind.iter().chain(data) {
            crc ^= u32::from(*byte);
            for _ in 0..8 {
                crc = (crc >> 1) ^ (0xedb8_8320 & 0u32.wrapping_sub(crc & 1));
            }
        }
        out.extend((!crc).to_be_bytes());
    }

    const ROW: usize = 1 + 8 * 3; // no filter, then eight RGB triplets
    const SIZE: usize = 8 * ROW;
    let mut z = [0u8; 7 + SIZE + 4];
    let mut png = Vec::new();
    reserve(&mut png, 8 + 3 * 12 + 13 + z.len(), budget)?;
    // zlib header, final stored block, its length and the one's complement.
    z[..3].copy_from_slice(&[0x78, 0x01, 0x01]);
    z[3..5].copy_from_slice(&(SIZE as u16).to_le_bytes());
    z[5..7].copy_from_slice(&(!(SIZE as u16)).to_le_bytes());
    let rows = &mut z[7..7 + SIZE];
    for (y, row) in rows.as_chunks_mut::<ROW>().0.iter_mut().enumerate() {
        for (x, rgb) in row[1..].as_chunks_mut::<3>().0.iter_mut().enumerate() {
            rgb.copy_from_slice(if (x < 4) == (y < 4) { &[255; 3] } else { &[255, 102, 51] });
        }
    }
    let (mut a, mut b) = (1u32, 0u32);
    for byte in rows {
        a = (a + u32::from(*byte)) % 65521;
        b = (b + a) % 65521;
    }
    z[7 + SIZE..].copy_from_slice(&((b << 16) | a).to_be_bytes());
    png.extend(b"\x89PNG\r\n\x1a\n");
    chunk(&mut png, b"IHDR", &[0, 0, 0, 8, 0, 0, 0, 8, 8, 2, 0, 0, 0]);
    chunk(&mut png, b"IDAT", &z);
    chunk(&mut png, b"IEND", &[]);
    Ok(png)
}

/// The U3D texture matrix (§9.8.3.10.7, column-major by §5.4) as a [`UvTransform`], whose
/// rotation `r` maps (u, v) to (cos r·u + sin r·v, cos r·v − sin r·u): so m0 = cos r·sx,
/// m1 = −sin r·sx, m4 = sin r·sy and m5 = cos r·sy. `None` when the matrix is not of that form.
fn uv_transform(matrix: [f32; 16]) -> Option<UvTransform> {
    let m = matrix.map(f64::from);
    let sx = m[0].hypot(m[1]);
    let rotation = if sx == 0.0 { m[4].atan2(m[5]) } else { (-m[1]).atan2(m[0]) };
    let sy = if sx > 0.0 { (m[0] * m[5] - m[1] * m[4]) / sx } else { m[4].hypot(m[5]) };
    let (sin, cos) = rotation.sin_cos();
    // Test the second column relative to its own length. A large first column must not
    // hide shear in a much smaller second column.
    let tolerance = m[4].hypot(m[5]) * 1e-5;
    let scale = [sx as f32, sy as f32];
    let representable = (m[4] - sin * sy).abs() <= tolerance
        && (m[5] - cos * sy).abs() <= tolerance
        && m[3] == 0.0
        && m[7] == 0.0
        && m[15] == 1.0
        && scale.iter().all(|v| v.is_finite());
    representable.then_some(UvTransform { offset: [matrix[12], matrix[13]], rotation: rotation as f32, scale })
}
