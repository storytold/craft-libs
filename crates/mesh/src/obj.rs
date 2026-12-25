//! Wavefront OBJ geometry and MTL materials, read and written.
//!
//! OBJ read: `v x y z` with optional vertex colours (`v x y z r g b`), `vt`, `vn`, `f` with
//! `v`, `v/vt`, `v//vn` and `v/vt/vn` references (negative ones count back from the end),
//! polygons of any size kept whole, `o` objects (one [`Mesh`] each, holding only the vertices
//! it uses), `g` groups, `usemtl` and `s` smoothing groups (a [`Part`] per combination),
//! `mtllib` (asked of the resolver), `\` line continuations and `#` comments. Lines (`l`),
//! points (`p`) and free-form geometry are passed over. A vertex or face line that cannot be
//! read is left out and counted in one warning; the numbering of later vertices is kept.
//!
//! MTL materials map onto metallic-roughness: `Kd` → base colour, `d`/`Tr` → alpha (blended
//! when below 1), `Ke` → emissive, `Pr`/`Pm` (the PBR extension) → roughness/metallic,
//! otherwise roughness from the Phong exponent `Ns` (`sqrt(2 / (Ns + 2))`) and metallic 0;
//! `map_Kd`, `map_Ke`, `map_Bump`/`bump`/`norm` name base colour, emissive and normal images.
//! An image is only named ([`Image::uri`]); reading and decoding it is the caller's.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;

use crate::{
    AlphaMode, Corner, Error, Image, Limits, Material, Mesh, NONE, Part, Resolver, Result, Scene, TextureRef, count_warning, is_mirror,
    linear_to_srgb, malformed, srgb_to_linear, too_large, transform_normal, transform_point,
};

const KIND: &str = "OBJ";

/// The last component of a referenced path, treating `\` as a separator too: a path from a
/// machine of another kind (`C:\textures\checker.png`) still names `checker.png`. `None` when
/// the name carries no path at all.
pub fn sibling_name(name: &str) -> Option<&str> {
    let file = name.rsplit(['/', '\\']).next()?;
    (!file.is_empty() && file.len() < name.len()).then_some(file)
}

/// The image a `map_*` line names: the rest of the line after its options
/// (`-bm 1 -o 0.5 0.5 my file.png`). Options are passed over by their argument counts, so a
/// name with spaces is one name; after an option this reader does not know, the name is the
/// final token.
fn map_name(args: &str) -> &str {
    fn split(s: &str) -> (&str, &str) {
        s.split_once(char::is_whitespace).map_or((s, ""), |(a, b)| (a, b.trim_start()))
    }
    let mut rest = args.trim();
    loop {
        let (token, after) = split(rest);
        if after.is_empty() {
            break;
        }
        // How many arguments the option takes, and from which one they may be left out:
        // `-o`, `-s` and `-t` take one to three numbers.
        let (count, optional_from) = match token {
            "-blendu" | "-blendv" | "-bm" | "-boost" | "-cc" | "-clamp" | "-imfchan" | "-texres" | "-type" => (1, 1),
            "-mm" => (2, 2),
            "-o" | "-s" | "-t" => (3, 1),
            t if t.strip_prefix('-').is_some_and(|o| o.starts_with(|c: char| c.is_ascii_alphabetic())) => {
                return args.split_whitespace().last().unwrap_or(args);
            }
            _ => break,
        };
        rest = after;
        for i in 0..count {
            let (arg, after) = split(rest);
            // The last token is always the name.
            if after.is_empty() || (i >= optional_from && arg.parse::<f32>().is_err()) {
                break;
            }
            rest = after;
        }
    }
    rest.trim_end()
}

/// Materials of an MTL library and the images they name. `TextureRef::image` indexes the
/// returned images.
pub fn read_mtl(bytes: &[u8], limits: &Limits) -> Result<(Vec<Material>, Vec<Image>)> {
    let text = String::from_utf8_lossy(bytes);
    let mut out: Vec<Material> = vec![];
    let mut images: Vec<Image> = vec![];
    let mut pr_seen = false;
    for line in text.lines() {
        let line = line.trim();
        let (key, rest) = line.split_once(char::is_whitespace).map(|(k, r)| (k, r.trim())).unwrap_or((line, ""));
        if key == "newmtl" {
            if out.len() >= limits.max_materials {
                return Err(too_large("MTL", format!("more than {} materials", limits.max_materials)));
            }
            pr_seen = false;
            out.push(Material::plain(rest, [1.0; 4]));
            continue;
        }
        let Some(m) = out.last_mut() else { continue };
        mtl_line(m, key, rest, &mut pr_seen, &mut images, limits)?;
    }
    for m in &mut out {
        if m.base_color[3] < 0.999 {
            m.alpha_mode = AlphaMode::Blend;
        }
    }
    Ok((out, images))
}

fn mtl_line(m: &mut Material, key: &str, rest: &str, pr_seen: &mut bool, images: &mut Vec<Image>, limits: &Limits) -> Result<()> {
    let finite = |x: &str| x.parse::<f32>().ok().filter(|v| v.is_finite());
    let f3 = || -> [f32; 3] {
        let v: Vec<f32> = rest.split_whitespace().take(3).filter_map(finite).collect();
        match v[..] {
            [a, b, c] => [a, b, c],
            [a, ..] => [a; 3],
            [] => [0.0; 3],
        }
    };
    let f1 = || rest.split_whitespace().next().and_then(finite);
    let mut tex = || -> Result<Option<TextureRef>> {
        let name = map_name(rest);
        if name.is_empty() {
            return Ok(None);
        }
        let image = match images.iter().position(|i| i.uri.as_deref() == Some(name)) {
            Some(i) => i,
            None if images.len() >= limits.max_materials => return Err(too_large("MTL", format!("more than {} images", limits.max_materials))),
            None => {
                images.push(Image { name: name.to_string(), uri: Some(name.to_string()), ..Image::default() });
                images.len() - 1
            }
        };
        Ok(Some(TextureRef { image, ..TextureRef::default() }))
    };
    match key {
        "Kd" => {
            let c = f3().map(srgb_to_linear);
            m.base_color = [c[0], c[1], c[2], m.base_color[3]];
        }
        "Ke" => m.emissive = f3().map(srgb_to_linear),
        "d" => m.base_color[3] = f1().unwrap_or(1.0).clamp(0.0, 1.0),
        "Tr" => m.base_color[3] = (1.0 - f1().unwrap_or(0.0)).clamp(0.0, 1.0),
        "Ns" if !*pr_seen => m.roughness = (2.0 / (f1().unwrap_or(0.0).max(0.0) + 2.0)).sqrt(),
        "Pr" => {
            m.roughness = f1().unwrap_or(0.5).clamp(0.0, 1.0);
            *pr_seen = true;
        }
        "Pm" => m.metallic = f1().unwrap_or(0.0).clamp(0.0, 1.0),
        "map_Kd" => m.base_color_texture = tex()?,
        "map_Ke" => {
            m.emissive_texture = tex()?;
            if m.emissive == [0.0; 3] {
                m.emissive = [1.0; 3];
            }
        }
        "map_Bump" | "map_bump" | "bump" | "norm" => m.normal_texture = tex()?,
        _ => {}
    }
    Ok(())
}

/// A 1-based (or negative, counting back) OBJ reference as an index into `len` entries.
fn index(token: &str, len: usize) -> Option<u32> {
    let value: i64 = token.parse().ok()?;
    let len = i64::try_from(len).ok()?;
    let value = if value < 0 { len.checked_add(value)? } else { value.checked_sub(1)? };
    (0..len).contains(&value).then(|| u32::try_from(value).ok()).flatten()
}

/// The entries of one pool that the corners of `parts` use (`of` picks the pool's index from a
/// corner), each once and in pool order. `table` is `NONE` for every entry of the pool before the
/// call; afterwards `table[entry]` is the entry's place in the returned list. Call [`release`]
/// when the places have been read.
fn number_used(table: &mut Vec<u32>, pool: usize, parts: &[Part], of: fn(&Corner) -> u32) -> Vec<u32> {
    if table.len() < pool {
        table.resize(pool, NONE);
    }
    let mut used = Vec::new();
    for i in parts.iter().flat_map(|p| p.corners.iter().map(of)) {
        if i != NONE
            && let Some(slot) = table.get_mut(i as usize)
            && *slot == NONE
        {
            // Marked as seen; the place comes after the sort.
            *slot = 0;
            used.push(i);
        }
    }
    used.sort_unstable();
    for (place, i) in used.iter().enumerate() {
        if let Some(slot) = table.get_mut(*i as usize) {
            *slot = place as u32;
        }
    }
    used
}

/// Sets the entries [`number_used`] numbered back to `NONE`, leaving the rest of the table alone.
fn release(table: &mut [u32], used: &[u32]) {
    for i in used {
        if let Some(slot) = table.get_mut(*i as usize) {
            *slot = NONE;
        }
    }
}

#[derive(Default)]
struct Object {
    name: String,
    parts: Vec<Part>,
    slots: HashMap<(String, Option<usize>, u32), usize>,
}

/// Options for callers that need strict parsing or original face-run order.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ReadOptions {
    /// Return an error when a vertex or face line cannot be read.
    pub strict: bool,
    /// Keep separate runs when groups, materials or smoothing change.
    pub preserve_runs: bool,
    /// Do not resolve or report material libraries; `usemtl` names remain available.
    pub ignore_material_libraries: bool,
    /// Treat each group declaration as an object boundary, retaining repeated names.
    pub groups_as_objects: bool,
}

struct Reader<'a, 'r> {
    limits: &'a Limits,
    options: ReadOptions,
    resolve: Resolver<'r>,
    objects: Vec<Object>,
    scene: Scene,
    material_ids: HashMap<String, usize>,
    /// The `mtllib` names already read: exporters repeat the line for every object.
    libraries: HashSet<String>,
    material: Option<usize>,
    group: String,
    smoothing: u32,
    /// The part faces go to until the object, group, material or smoothing changes.
    slot: Option<usize>,
    triangles: usize,
    parts: usize,
    data_bytes: usize,
    /// Per pool (positions, normals, UVs), as long as the pool: `NONE` except while `finish`
    /// numbers the entries one object uses. Kept between objects, so no object scans a pool.
    remap: [Vec<u32>; 3],
}

const NAN3: [f64; 3] = [f64::NAN; 3];

/// `N` finite numbers from the next `N` tokens.
fn numbers<'a, const N: usize>(mut it: impl Iterator<Item = &'a str>) -> Option<[f64; N]> {
    let mut out = [0.0; N];
    for v in &mut out {
        *v = it.next()?.parse::<f64>().ok().filter(|v| v.is_finite())?;
    }
    Some(out)
}

impl<'a, 'r> Reader<'a, 'r> {
    fn new(limits: &'a Limits, options: ReadOptions, resolve: Resolver<'r>) -> Self {
        Reader {
            limits,
            options,
            resolve,
            objects: vec![],
            scene: Scene::default(),
            material_ids: HashMap::new(),
            libraries: HashSet::new(),
            material: None,
            group: String::new(),
            smoothing: 0,
            slot: None,
            triangles: 0,
            parts: 0,
            data_bytes: 0,
            remap: [Vec::new(), Vec::new(), Vec::new()],
        }
    }

    fn start_object(&mut self, name: String) -> Result<()> {
        self.slot = None;
        let full = self.objects.len() >= self.limits.max_meshes;
        match self.objects.last_mut() {
            // An empty object takes the name instead of starting another.
            Some(o) if o.parts.is_empty() => o.name = name,
            _ if full => return Err(too_large(KIND, format!("more than {} objects", self.limits.max_meshes))),
            _ => self.objects.push(Object { name, ..Object::default() }),
        }
        Ok(())
    }

    fn use_material(&mut self, name: &str) -> Result<()> {
        self.slot = None;
        if name.trim().is_empty() {
            // A bare `usemtl` selects no named material. In particular, do not create a
            // material with an empty name: callers can map the missing material to their own
            // default, and writers need not emit a meaningless empty material name.
            self.material = None;
            return Ok(());
        }
        self.material = match self.material_ids.get(name) {
            Some(i) => Some(*i),
            None if self.scene.materials.len() >= self.limits.max_materials => {
                return Err(too_large(KIND, format!("more than {} materials", self.limits.max_materials)));
            }
            None => {
                // Not in any library read: a named grey default.
                self.scene.materials.push(Material::plain(name, [0.8, 0.8, 0.8, 1.0]));
                self.material_ids.insert(name.to_string(), self.scene.materials.len() - 1);
                Some(self.scene.materials.len() - 1)
            }
        };
        Ok(())
    }

    fn library(&mut self, name: &str) -> Result<()> {
        // A library named again is already read: reading it again would add its materials and
        // images a second time and count its bytes against the limit once per line.
        if name.is_empty() || !self.libraries.insert(name.to_string()) {
            return Ok(());
        }
        if self.scene.external.len() >= self.limits.max_materials {
            return Err(too_large(KIND, format!("more than {} material libraries", self.limits.max_materials)));
        }
        self.scene.external.push(name.to_string());
        // The name as written (it may hold spaces), then each of several names, then the file
        // name of a path from another machine.
        let Some(bytes) = std::iter::once(name).chain(name.split_whitespace()).chain(sibling_name(name)).find_map(&mut *self.resolve) else {
            self.scene.warnings.push(format!("material library `{name}` was not supplied"));
            return Ok(());
        };
        self.data_bytes = self.data_bytes.saturating_add(bytes.len());
        if self.data_bytes > self.limits.max_data_bytes {
            return Err(too_large(KIND, format!("material libraries of more than {} bytes", self.limits.max_data_bytes)));
        }
        let (materials, images) = read_mtl(&bytes, self.limits)?;
        let base = self.scene.images.len();
        if base.saturating_add(images.len()) > self.limits.max_materials
            || self.scene.materials.len().saturating_add(materials.len()) > self.limits.max_materials
        {
            return Err(too_large(KIND, format!("more than {} materials or images", self.limits.max_materials)));
        }
        self.scene.external.extend(images.iter().filter_map(|i| i.uri.clone()));
        self.scene.images.extend(images);
        for mut m in materials {
            for t in [&mut m.base_color_texture, &mut m.emissive_texture, &mut m.normal_texture].into_iter().flatten() {
                t.image += base;
            }
            // The first definition of a name wins, as for a reader that looks names up in order.
            self.material_ids.entry(m.name.clone()).or_insert(self.scene.materials.len());
            self.scene.materials.push(m);
        }
        Ok(())
    }

    fn part(&mut self) -> Result<Option<&mut Part>> {
        if self.objects.is_empty() {
            self.objects.push(Object::default());
        }
        let Some(object) = self.objects.last_mut() else { return Ok(None) };
        let slot = match self.slot {
            Some(s) => s,
            None => match (!self.options.preserve_runs).then(|| object.slots.get(&(self.group.clone(), self.material, self.smoothing))).flatten() {
                Some(s) => *s,
                None => {
                    if self.parts >= self.limits.max_parts {
                        return Err(too_large(KIND, format!("more than {} groups", self.limits.max_parts)));
                    }
                    self.parts += 1;
                    object.parts.push(Part { name: self.group.clone(), material: self.material, smoothing: self.smoothing, ..Part::default() });
                    object.slots.insert((self.group.clone(), self.material, self.smoothing), object.parts.len() - 1);
                    object.parts.len() - 1
                }
            },
        };
        self.slot = Some(slot);
        Ok(object.parts.get_mut(slot))
    }

    fn count_triangles(&mut self, triangles: usize) -> Result<()> {
        self.triangles = self.triangles.saturating_add(triangles);
        if self.triangles > self.limits.max_triangles {
            return Err(too_large(KIND, format!("more than {} triangles", self.limits.max_triangles)));
        }
        Ok(())
    }

    /// The part the next faces go to, after counting their triangles.
    fn part_for(&mut self, triangles: usize) -> Result<Option<&mut Part>> {
        self.count_triangles(triangles)?;
        self.part()
    }

    fn replay(&mut self, event: Event) -> Result<()> {
        match event {
            Event::Change(change) => self.change(change.map(String::as_str)),
            Event::Faces(run) => {
                // `plan` reads a file in stretches only when all its faces fit the triangle limit,
                // so this count does not trip here; it stays as a safety net.
                if let Some(part) = self.part_for(run.triangles)? {
                    add_run(part, run);
                }
                Ok(())
            }
        }
    }

    /// Each object as a mesh holding only the vertices it uses.
    fn finish(mut self, lines: Lines<'_>) -> Result<Scene> {
        if self.options.strict && lines.bad_lines > 0 {
            return Err(malformed(KIND, "invalid vertex or face line"));
        }
        // Vertices after the last coloured one are white.
        let colored = !lines.colors.is_empty();
        let mut meshes = Vec::new();
        for object in std::mem::take(&mut self.objects) {
            if object.parts.is_empty() {
                continue;
            }
            let mut mesh = Mesh { name: object.name, parts: object.parts, ..Mesh::default() };
            // The file's order is kept within each pool.
            let [pt, nt, ut] = &mut self.remap;
            let pu = number_used(pt, lines.v.len(), &mesh.parts, |c| c.position);
            let nu = number_used(nt, lines.vn.len(), &mesh.parts, |c| c.normal);
            let tu = number_used(ut, lines.vt.len(), &mesh.parts, |c| c.uv);
            let place = |table: &[u32], i: u32| if i == NONE { NONE } else { table.get(i as usize).copied().unwrap_or(NONE) };
            for c in mesh.parts.iter_mut().flat_map(|p| p.corners.iter_mut()) {
                *c = Corner { position: place(pt.as_slice(), c.position), normal: place(nt.as_slice(), c.normal), uv: place(ut.as_slice(), c.uv) };
            }
            release(pt, &pu);
            release(nt, &nu);
            release(ut, &tu);
            mesh.positions = pu.iter().map(|i| lines.v.get(*i as usize).copied().unwrap_or_default()).collect();
            if colored {
                mesh.colors = pu.iter().map(|i| lines.colors.get(*i as usize).copied().unwrap_or([1.0; 4])).collect();
            }
            mesh.normals = nu.iter().map(|i| lines.vn.get(*i as usize).copied().unwrap_or_default()).collect();
            let uvs: Vec<[f32; 2]> = tu.iter().map(|i| lines.vt.get(*i as usize).copied().unwrap_or_default()).collect();
            if !uvs.is_empty() {
                mesh.uv_sets.push(uvs);
            }
            meshes.push(mesh);
        }
        if meshes.is_empty() {
            return Err(malformed(KIND, "no faces"));
        }
        let mut scene = Scene::from_meshes(meshes, std::mem::take(&mut self.scene.materials));
        scene.images = std::mem::take(&mut self.scene.images);
        scene.external = std::mem::take(&mut self.scene.external);
        scene.warnings = std::mem::take(&mut self.scene.warnings);
        count_warning(&mut scene.warnings, lines.bad_lines, "vertex or face line(s) could not be read and were left out");
        Ok(scene)
    }
}

impl Sink for Reader<'_, '_> {
    fn face(&mut self, corners: &[Corner]) -> Result<()> {
        if let Some(part) = self.part_for(corners.len() - 2)? {
            add_face(&mut part.corners, &mut part.face_sizes, corners);
        }
        Ok(())
    }

    fn change(&mut self, change: Change<&str>) -> Result<()> {
        match change {
            Change::Object(name) => self.start_object(name.to_string()),
            Change::Group(name) if self.options.groups_as_objects => {
                self.group.clear();
                self.start_object(name.to_string())
            }
            Change::Group(name) => {
                self.slot = None;
                self.group = name.to_string();
                Ok(())
            }
            Change::Material(name) => self.use_material(name),
            Change::Smoothing(smoothing) => {
                self.slot = None;
                self.smoothing = smoothing;
                Ok(())
            }
            Change::Library(name) => self.library(name),
        }
    }
}

/// A line that changes the part the next faces go to, or names a material library.
enum Change<S> {
    Object(S),
    Group(S),
    Material(S),
    Smoothing(u32),
    Library(S),
}

impl<S> Change<S> {
    fn map<'s, T>(&'s self, f: impl Fn(&'s S) -> T) -> Change<T> {
        match self {
            Change::Object(s) => Change::Object(f(s)),
            Change::Group(s) => Change::Group(f(s)),
            Change::Material(s) => Change::Material(f(s)),
            Change::Smoothing(n) => Change::Smoothing(*n),
            Change::Library(s) => Change::Library(f(s)),
        }
    }
}

/// Where the faces and changes of the lines go: straight into the scene ([`Reader`]), or into
/// a record of one stretch of the file that is replayed in file order ([`Recorder`]).
trait Sink {
    /// One face that passed its checks: at least three corners.
    fn face(&mut self, corners: &[Corner]) -> Result<()>;
    fn change(&mut self, change: Change<&str>) -> Result<()>;
}

/// Adds one face to the corners and face sizes of a part or run. Sizes are only kept once a face
/// is not a triangle.
fn add_face(corners: &mut Vec<Corner>, face_sizes: &mut Vec<u32>, face: &[Corner]) {
    if face.len() != 3 && face_sizes.is_empty() {
        *face_sizes = vec![3; corners.len() / 3];
    }
    if face.len() != 3 || !face_sizes.is_empty() {
        face_sizes.push(face.len() as u32);
    }
    corners.extend_from_slice(face);
}

/// Faces that follow each other with no change between them, built by [`add_face`].
#[derive(Default)]
struct Run {
    corners: Vec<Corner>,
    face_sizes: Vec<u32>,
    triangles: usize,
}

/// Adds the faces of a run to a part, as [`add_face`] would one by one.
fn add_run(part: &mut Part, run: Run) {
    if part.corners.is_empty() {
        part.corners = run.corners;
        part.face_sizes = run.face_sizes;
        return;
    }
    if !run.face_sizes.is_empty() || !part.face_sizes.is_empty() {
        if part.face_sizes.is_empty() {
            part.face_sizes = vec![3; part.corners.len() / 3];
        }
        if run.face_sizes.is_empty() {
            let sizes = part.face_sizes.len() + run.corners.len() / 3;
            part.face_sizes.resize(sizes, 3);
        } else {
            part.face_sizes.extend_from_slice(&run.face_sizes);
        }
    }
    part.corners.extend_from_slice(&run.corners);
}

enum Event {
    Change(Change<String>),
    Faces(Run),
}

/// The faces and changes of one stretch of the file, in order.
struct Recorder {
    events: Vec<Event>,
}

impl Sink for Recorder {
    fn face(&mut self, corners: &[Corner]) -> Result<()> {
        let triangles = corners.len() - 2;
        match self.events.last_mut() {
            Some(Event::Faces(run)) => {
                run.triangles = run.triangles.saturating_add(triangles);
                add_face(&mut run.corners, &mut run.face_sizes, corners);
            }
            _ => {
                let mut run = Run { triangles, ..Run::default() };
                add_face(&mut run.corners, &mut run.face_sizes, corners);
                self.events.push(Event::Faces(run));
            }
        }
        Ok(())
    }

    fn change(&mut self, change: Change<&str>) -> Result<()> {
        self.events.push(Event::Change(change.map(|s| (*s).to_owned())));
        Ok(())
    }
}

/// The vertex data of the file, or of one stretch of it, and the reading of its lines.
struct Lines<'a> {
    limits: &'a Limits,
    options: ReadOptions,
    /// The entries of each pool (positions, texture coordinates, normals) that come before these
    /// lines in the file.
    base: [usize; 3],
    v: Vec<[f64; 3]>,
    colors: Vec<[f32; 4]>,
    vt: Vec<[f32; 2]>,
    vn: Vec<[f64; 3]>,
    /// Some entry here has a first value that is not finite: a face that uses such a vertex is left
    /// out, and a corner that uses such a texture coordinate or normal goes without it. A face in
    /// a later stretch cannot see that (see [`read_stretches`]).
    unusable: bool,
    bad_lines: usize,
    /// The corners of the face line being read, kept between lines so no line allocates.
    scratch: Vec<Corner>,
}

/// Whether entry `i` of a pool may be used, where `pool` holds its entries from `base` on. An
/// entry before `base` belongs to an earlier stretch; [`read_stretches`] reads the file in one
/// pass when an earlier stretch holds an entry that may not be used.
fn usable<T>(pool: &[T], base: usize, i: u32, finite: fn(&T) -> bool) -> bool {
    (i as usize).checked_sub(base).is_none_or(|j| pool.get(j).is_some_and(finite))
}

impl<'a> Lines<'a> {
    /// `room`: how many entries of each pool the lines hold, to reserve.
    fn new(limits: &'a Limits, options: ReadOptions, base: [usize; 3], room: [usize; 3]) -> Self {
        // Not past the limit: the read stops there.
        let room: [usize; 3] = std::array::from_fn(|k| room[k].min(limits.max_vertices.saturating_sub(base[k])));
        Lines {
            limits,
            options,
            base,
            v: Vec::with_capacity(room[0]),
            colors: vec![],
            vt: Vec::with_capacity(room[1]),
            vn: Vec::with_capacity(room[2]),
            unusable: false,
            bad_lines: 0,
            scratch: Vec::new(),
        }
    }

    fn pool_room(&self, len: usize, what: &str) -> Result<()> {
        if len >= self.limits.max_vertices {
            return Err(too_large(KIND, format!("more than {} {what}", self.limits.max_vertices)));
        }
        Ok(())
    }

    fn vertex(&mut self, rest: &[&str]) -> Result<()> {
        self.pool_room(self.base[0] + self.v.len(), "vertices")?;
        let p = numbers::<3>(rest.iter().copied());
        // Keep the numbering: later faces count vertices by position.
        self.v.push(p.unwrap_or(NAN3));
        self.unusable |= p.is_none();
        self.bad_lines += usize::from(p.is_none());
        // `v x y z r g b`: vertices without a colour are white.
        if let (true, Some([r, g, b])) = (rest.len() >= 6, numbers::<3>(rest.iter().skip(3).copied())) {
            self.colors.resize(self.v.len() - 1, [1.0; 4]);
            self.colors.push([r as f32, g as f32, b as f32, 1.0]);
        }
        Ok(())
    }

    fn corner(&self, token: &str) -> Option<Corner> {
        let mut fields = token.split('/');
        let position = index(fields.next()?, self.base[0] + self.v.len())?;
        if !usable(&self.v, self.base[0], position, |p| p[0].is_finite()) {
            return None;
        }
        let uv =
            fields.next().and_then(|t| index(t, self.base[1] + self.vt.len())).filter(|i| usable(&self.vt, self.base[1], *i, |t| t[0].is_finite()));
        let normal =
            fields.next().and_then(|t| index(t, self.base[2] + self.vn.len())).filter(|i| usable(&self.vn, self.base[2], *i, |n| n[0].is_finite()));
        Some(Corner { position, normal: normal.unwrap_or(NONE), uv: uv.unwrap_or(NONE) })
    }

    fn face<'t>(&mut self, rest: impl Iterator<Item = &'t str>, sink: &mut impl Sink) -> Result<()> {
        let mut corners = std::mem::take(&mut self.scratch);
        corners.clear();
        let result = match self.face_corners(rest, &mut corners) {
            Ok(true) => sink.face(&corners),
            other => other.map(|_| ()),
        };
        self.scratch = corners;
        result
    }

    /// The corners of a face line. `false`: the line cannot be read, and is counted.
    fn face_corners<'t>(&mut self, rest: impl Iterator<Item = &'t str>, corners: &mut Vec<Corner>) -> Result<bool> {
        let mut invalid = false;
        for token in rest {
            // Check before collecting tokens or corners: one line can hold millions of them.
            if corners.len() >= self.limits.max_face_corners {
                return Err(too_large(KIND, format!("a face of more than {} corners", self.limits.max_face_corners)));
            }
            match self.corner(token) {
                Some(corner) => corners.push(corner),
                None => {
                    invalid = true;
                    corners.push(Corner::at(0));
                }
            }
        }
        if invalid || corners.len() < 3 {
            self.bad_lines += 1;
            return Ok(false);
        }
        Ok(true)
    }

    fn line(&mut self, line: &str, sink: &mut impl Sink) -> Result<()> {
        let mut it = line.split_whitespace();
        let Some(key) = it.next() else { return Ok(()) };
        let after = line.get(key.len()..).unwrap_or("").trim();
        match key {
            "v" => {
                let mut tokens = [""; 6];
                let mut n = 0;
                for (slot, tok) in tokens.iter_mut().zip(it) {
                    *slot = tok;
                    n += 1;
                }
                self.vertex(tokens.get(..n).unwrap_or_default())?;
            }
            "vt" => {
                self.pool_room(self.base[1] + self.vt.len(), "texture coordinates")?;
                // `vt u` alone is a 1D coordinate; OBJ's v axis points up the image.
                let uv = numbers::<2>(it.chain(["0"]));
                let t = uv.map_or([f32::NAN; 2], |[u, v]| [u as f32, 1.0 - v as f32]);
                // A finite `u` can still be too large for an `f32`.
                self.unusable |= !t[0].is_finite();
                self.vt.push(t);
                self.bad_lines += usize::from(uv.is_none());
            }
            "vn" => {
                self.pool_room(self.base[2] + self.vn.len(), "normals")?;
                let n = numbers::<3>(it);
                self.vn.push(n.unwrap_or(NAN3));
                self.unusable |= n.is_none();
                self.bad_lines += usize::from(n.is_none());
            }
            "s" if self.options.groups_as_objects => {}
            "s" => {
                let smoothing = match it.next() {
                    Some("off" | "0") | None => 0,
                    Some("on") => 1,
                    Some(v) => v.parse::<u32>().unwrap_or(0),
                };
                sink.change(Change::Smoothing(smoothing))?;
            }
            "o" => sink.change(Change::Object(after))?,
            "g" => sink.change(Change::Group(after))?,
            "usemtl" => sink.change(Change::Material(after))?,
            "mtllib" if !self.options.ignore_material_libraries => sink.change(Change::Library(after))?,
            "f" => self.face(it, sink)?,
            _ => {}
        }
        Ok(())
    }

    /// Reads `text`, which is whole lines. `first`: it starts the file.
    fn read(&mut self, text: &str, first: bool, sink: &mut impl Sink) -> Result<()> {
        let limits = self.limits;
        logical_lines(text, first, limits, |line| self.line(line, sink))
    }

    /// Adds the entries of the stretch that follows.
    fn append(&mut self, next: &Lines<'_>) {
        if !next.colors.is_empty() {
            self.colors.resize(self.v.len(), [1.0; 4]);
            self.colors.extend_from_slice(&next.colors);
        }
        self.v.extend_from_slice(&next.v);
        self.vt.extend_from_slice(&next.vt);
        self.vn.extend_from_slice(&next.vn);
        self.bad_lines += next.bad_lines;
    }
}

/// A line without the `\` that continues it on the next, or `None` when it does not continue.
/// The caller cuts the comment off first.
fn continued(line: &str) -> Option<&str> {
    line.trim_end().strip_suffix('\\')
}

/// Calls `f` with each line of `text` (whole lines), its comment cut off and the lines that
/// continue it joined. `first`: `text` starts the file, so a byte order mark is passed over.
fn logical_lines(text: &str, first: bool, limits: &Limits, mut f: impl FnMut(&str) -> Result<()>) -> Result<()> {
    let mut joined = String::new();
    for (i, raw) in text.lines().enumerate() {
        let raw = if first && i == 0 { raw.trim_start_matches('\u{feff}') } else { raw };
        let line = raw.split('#').next().unwrap_or("");
        if line.len() > limits.max_data_bytes || joined.len().checked_add(line.len()).is_none_or(|n| n > limits.max_data_bytes) {
            return Err(too_large(KIND, "a continued line exceeds the memory limit"));
        }
        if let Some(head) = continued(line) {
            joined.push_str(head);
            joined.push(' ');
            continue;
        }
        if joined.is_empty() {
            f(line.trim())?;
        } else {
            joined.push_str(line);
            f(joined.trim())?;
            joined.clear();
        }
    }
    f(joined.trim())
}

/// Read an OBJ file. Its material libraries are asked of `resolve` by the name the file
/// writes; every name asked, and every image a library names, is listed in
/// [`Scene::external`].
pub fn read(bytes: &[u8], limits: &Limits, resolve: Resolver) -> Result<Scene> {
    read_with_options(bytes, limits, resolve, &ReadOptions::default())
}

/// Files smaller than this are read in one pass on the calling thread: handing stretches to
/// other threads would cost more than it saves.
const STRETCHED_FROM: usize = 256 * 1024;
/// The smallest stretch a larger file is cut into.
const STRETCH_MIN: usize = 64 * 1024;

/// The pool OBJ and FBX reads hand work to, or `None` when its threads could not be started (or on
/// wasm32, which has none). It is not rayon's global pool: asking that for its threads panics
/// when the system refuses to start them (a process or pid limit, seccomp), and keeps panicking
/// for the rest of the process. One pool serves both, so a system with room for one can run both.
/// Without a pool a read does its work on the calling thread.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn pool() -> Option<&'static rayon::ThreadPool> {
    static POOL: std::sync::OnceLock<Option<rayon::ThreadPool>> = std::sync::OnceLock::new();
    POOL.get_or_init(|| pool_from(rayon::ThreadPoolBuilder::new().build())).as_ref()
}

/// The pool `built` is, or `None` when its threads could not be started.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn pool_from(built: std::result::Result<rayon::ThreadPool, rayon::ThreadPoolBuildError>) -> Option<rayon::ThreadPool> {
    built.ok()
}

/// The threads a read can use: the pool's, one without a pool.
fn threads() -> usize {
    #[cfg(not(target_arch = "wasm32"))]
    {
        pool().map_or(1, rayon::ThreadPool::current_num_threads)
    }
    #[cfg(target_arch = "wasm32")]
    {
        1
    }
}

/// Read an OBJ using the selected compatibility behavior.
pub fn read_with_options(bytes: &[u8], limits: &Limits, resolve: Resolver, options: &ReadOptions) -> Result<Scene> {
    // Several stretches per thread, so a thread that finishes early takes another. A small file
    // does not ask for threads, which would start the pool's.
    let threads = if bytes.len() >= STRETCHED_FROM { threads() } else { 1 };
    let size = (threads > 1).then(|| (bytes.len() / threads.saturating_mul(4)).max(STRETCH_MIN));
    read_in_stretches(bytes, limits, resolve, options, size)
}

/// [`read_with_options`], reading stretches of about `size` bytes on several threads, or the
/// whole file in one pass for `None`. The scene, warnings and errors are the same either way.
pub(crate) fn read_in_stretches(bytes: &[u8], limits: &Limits, resolve: Resolver, options: &ReadOptions, size: Option<usize>) -> Result<Scene> {
    let text = match std::str::from_utf8(bytes) {
        Ok(text) => std::borrow::Cow::Borrowed(text),
        // Lossy UTF-8 conversion can allocate, so bound it before copying invalid input.
        Err(_) if bytes.len() > limits.max_data_bytes => return Err(too_large(KIND, "invalid UTF-8 text exceeds the memory limit")),
        Err(_) => String::from_utf8_lossy(bytes),
    };
    match size {
        Some(size) => read_stretches(&text, size, limits, resolve, options),
        None => read_whole(&text, limits, resolve, options),
    }
}

fn read_whole(text: &str, limits: &Limits, resolve: Resolver, options: &ReadOptions) -> Result<Scene> {
    let mut reader = Reader::new(limits, *options, resolve);
    let mut lines = Lines::new(limits, *options, [0; 3], [0; 3]);
    lines.read(text, true, &mut reader)?;
    reader.finish(lines)
}

/// `text` cut after line ends into stretches of `size` bytes or a little more. A line that
/// continues on the next stays in the stretch of the line it continues on.
fn split(text: &str, size: usize) -> Vec<&str> {
    let bytes = text.as_bytes();
    let line_end = |from: usize| bytes.get(from..).and_then(|rest| rest.iter().position(|b| *b == b'\n')).map(|at| from + at);
    let mut stretches = Vec::new();
    let mut start = 0;
    while start < text.len() {
        let mut from = start.saturating_add(size.max(1) - 1);
        let end = loop {
            let Some(end) = line_end(from) else { break text.len() };
            let line_start = bytes.get(..end).and_then(|b| b.iter().rposition(|b| *b == b'\n')).map_or(0, |at| at + 1);
            let line = text.get(line_start..end).unwrap_or("");
            if continued(line.split('#').next().unwrap_or("")).is_none() {
                break end + 1;
            }
            from = end + 1;
        };
        stretches.push(text.get(start..end).unwrap_or(""));
        start = end;
    }
    stretches
}

/// `f` with each stretch and its number, in order, on several threads where there are any.
fn each<T: Send>(stretches: &[&str], f: impl Fn(usize, &str) -> T + Sync) -> Vec<T> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        each_on(pool(), stretches, f)
    }
    #[cfg(target_arch = "wasm32")]
    {
        stretches.iter().enumerate().map(|(i, s)| f(i, s)).collect()
    }
}

/// [`each`] on `pool`, or one after another on this thread without one.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn each_on<T: Send>(pool: Option<&rayon::ThreadPool>, stretches: &[&str], f: impl Fn(usize, &str) -> T + Sync) -> Vec<T> {
    use rayon::prelude::*;
    match pool {
        Some(pool) => pool.install(|| stretches.par_iter().enumerate().map(|(i, s)| f(i, s)).collect()),
        None => stretches.iter().enumerate().map(|(i, s)| f(i, s)).collect(),
    }
}

/// What the counting pass finds in one stretch.
#[derive(Clone, Copy, Default)]
pub(crate) struct Counts {
    /// Vertex, texture coordinate and normal lines.
    pools: [usize; 3],
    faces: usize,
    /// The most triangles the face lines can give: each line's references less two.
    triangles: usize,
    /// Object and group lines.
    objects: usize,
    /// Material, material library and smoothing lines.
    changes: usize,
}

impl Counts {
    fn and(self, other: &Counts) -> Counts {
        Counts {
            pools: std::array::from_fn(|k| self.pools[k].saturating_add(other.pools[k])),
            faces: self.faces.saturating_add(other.faces),
            triangles: self.triangles.saturating_add(other.triangles),
            objects: self.objects.saturating_add(other.objects),
            changes: self.changes.saturating_add(other.changes),
        }
    }
}

fn count_lines(text: &str, first: bool, limits: &Limits, options: &ReadOptions) -> Counts {
    let mut counts = Counts::default();
    // A line over the limit ends the count; the read stops at the same line.
    let _ = logical_lines(text, first, limits, |line| {
        let mut words = line.split_whitespace();
        match words.next() {
            Some("v") => counts.pools[0] += 1,
            Some("vt") => counts.pools[1] += 1,
            Some("vn") => counts.pools[2] += 1,
            Some("f") => {
                counts.faces += 1;
                counts.triangles = counts.triangles.saturating_add(words.count().saturating_sub(2));
            }
            Some("o" | "g") => counts.objects += 1,
            // Only the lines the read passes on: the others are not kept.
            Some("usemtl") => counts.changes += 1,
            Some("mtllib") if !options.ignore_material_libraries => counts.changes += 1,
            Some("s") if !options.groups_as_objects => counts.changes += 1,
            _ => {}
        }
        Ok(())
    });
    counts
}

/// The stretches of `text` and what each holds, or `None` when the file is better read in one
/// pass. Every stretch keeps its faces until they are joined, so a file whose faces may give more
/// triangles than the limit is read in one pass, which stops where the limit trips. Objects of a
/// face or two (an object or group line for every two faces) are also read in one pass: joining
/// them costs more than it saves. Every stretch also keeps a copy of each material, library and
/// smoothing line, so a file with more of those lines than its faces can give triangles is read in
/// one pass, which keeps none. The copies then stay under the triangle limit.
pub(crate) fn plan<'t>(text: &'t str, size: usize, limits: &Limits, options: &ReadOptions) -> Option<(Vec<&'t str>, Vec<Counts>)> {
    let stretches = split(text, size);
    if stretches.len() < 2 {
        return None;
    }
    let counts = each(&stretches, |i, s| count_lines(s, i == 0, limits, options));
    let total = counts.iter().fold(Counts::default(), Counts::and);
    let one_pass = total.triangles > limits.max_triangles || total.objects.saturating_mul(2) > total.faces || total.changes > total.triangles;
    (!one_pass).then_some((stretches, counts))
}

/// Reads stretches of the file on several threads, then puts their entries, faces and changes
/// together in file order on this one.
fn read_stretches(text: &str, size: usize, limits: &Limits, resolve: Resolver, options: &ReadOptions) -> Result<Scene> {
    let Some((stretches, counts)) = plan(text, size, limits, options) else {
        return read_whole(text, limits, resolve, options);
    };
    // Where each stretch's entries start in the file's numbering, which negative and
    // out-of-range references need.
    let mut bases = Vec::with_capacity(counts.len());
    let mut total = [0usize; 3];
    for count in &counts {
        bases.push(total);
        for (t, n) in total.iter_mut().zip(count.pools) {
            *t = t.saturating_add(n);
        }
    }
    let read = each(&stretches, |i, s| {
        let base = bases.get(i).copied().unwrap_or_default();
        let room = counts.get(i).map_or([0; 3], |c| c.pools);
        let mut lines = Lines::new(limits, *options, base, room);
        let mut recorder = Recorder { events: Vec::new() };
        let end = lines.read(s, i == 0, &mut recorder);
        (lines, recorder.events, end)
    });
    // A face cannot see whether an entry of an earlier stretch may be used. Such entries come
    // from lines that cannot be read, so files that hold one are read in one pass.
    if read.iter().rev().skip(1).any(|(lines, ..)| lines.unusable) {
        drop(read);
        return read_whole(text, limits, resolve, options);
    }
    let mut reader = Reader::new(limits, *options, resolve);
    let mut whole = Lines::new(limits, *options, [0; 3], total);
    for (lines, events, end) in read {
        whole.append(&lines);
        for event in events {
            reader.replay(event)?;
        }
        end?;
    }
    reader.finish(whole)
}

/// A name as one OBJ token: whitespace and control characters become `_`.
fn token(name: &str) -> String {
    let t: String = name.trim().chars().map(|c| if c.is_whitespace() || c.is_control() { '_' } else { c }).collect();
    if t.is_empty() { "material".into() } else { t }
}

/// The name each material is written with: its `token`, made unique with `_2`, `_3`… where
/// two would be the same, also ignoring case (the names may become file names).
pub fn material_names(scene: &Scene) -> Vec<String> {
    let mut seen = std::collections::BTreeSet::new();
    scene
        .materials
        .iter()
        .map(|m| {
            let base = token(&m.name);
            let mut unique = base.clone();
            let mut n = 1u32;
            while !seen.insert(unique.to_lowercase()) {
                n = n.saturating_add(1);
                unique = format!("{base}_{n}");
            }
            unique
        })
        .collect()
}

/// The scene as OBJ text: every mesh placed by its nodes as an object (`o`), with its vertex
/// colours, first UV set and normals, a group (`g`), material (`usemtl`) and smoothing group
/// (`s`) per part, and polygons kept whole. `mtllib` is the material library's file name, to
/// be written next to the OBJ from [`write_mtl`]; `None` writes no `mtllib` line.
pub fn write(scene: &Scene, mtllib: Option<&str>, limits: &Limits) -> Result<String> {
    let mut text = String::new();
    if let Some(lib) = mtllib.filter(|_| !scene.materials.is_empty()) {
        let _ = writeln!(text, "mtllib {}", lib.replace(['\n', '\r'], " "));
    }
    let materials = material_names(scene);
    // OBJ indices run on across objects.
    let (mut vbase, mut tbase, mut nbase) = (1u64, 1u64, 1u64);
    let mut smoothing = 0;
    let mut current_material: Option<Option<usize>> = None;
    for (index, world) in scene.instances(limits)? {
        let Some(mesh) = scene.meshes.get(index) else { continue };
        mesh.validate()?;
        if !mesh.name.trim().is_empty() {
            let _ = writeln!(text, "o {}", mesh.name.trim().replace(|c: char| c.is_control(), " "));
        }
        let colors = mesh.colors.len() == mesh.positions.len();
        let mirror = is_mirror(&world);
        for (i, p) in mesh.positions.iter().enumerate() {
            let p = transform_point(&world, *p);
            let _ = write!(text, "v {} {} {}", p[0], p[1], p[2]);
            if let Some(c) = mesh.colors.get(i).filter(|_| colors) {
                let _ = write!(text, " {} {} {}", c[0], c[1], c[2]);
            }
            text.push('\n');
        }
        let uvs = mesh.uv_sets.first().map_or(&[][..], Vec::as_slice);
        for t in uvs {
            let _ = writeln!(text, "vt {} {}", t[0], 1.0 - t[1]);
        }
        for n in &mesh.normals {
            let n = transform_normal(&world, *n);
            let _ = writeln!(text, "vn {} {} {}", n[0], n[1], n[2]);
        }
        for part in &mesh.parts {
            if !part.name.trim().is_empty() {
                let _ = writeln!(text, "g {}", part.name.trim().replace(|c: char| c.is_control(), " "));
            }
            if current_material != Some(part.material) {
                match part.material.and_then(|m| materials.get(m)) {
                    Some(m) => {
                        let _ = writeln!(text, "usemtl {m}");
                    }
                    None if current_material.is_some() => {
                        let _ = writeln!(text, "usemtl");
                    }
                    None => {}
                }
                current_material = Some(part.material);
            }
            if part.smoothing != smoothing {
                smoothing = part.smoothing;
                let _ = if smoothing == 0 { writeln!(text, "s off") } else { writeln!(text, "s {smoothing}") };
            }
            for face in part.faces() {
                text.push('f');
                // A mirrored placement turns the winding; turn it back so the face faces out.
                let mut face = face.to_vec();
                if mirror {
                    face.reverse();
                }
                for c in face {
                    let v = vbase + u64::from(c.position);
                    let _ = match (c.uv != NONE, c.normal != NONE) {
                        (true, true) => write!(text, " {v}/{}/{}", tbase + u64::from(c.uv), nbase + u64::from(c.normal)),
                        (true, false) => write!(text, " {v}/{}", tbase + u64::from(c.uv)),
                        (false, true) => write!(text, " {v}//{}", nbase + u64::from(c.normal)),
                        (false, false) => write!(text, " {v}"),
                    };
                }
                text.push('\n');
            }
        }
        vbase += mesh.positions.len() as u64;
        tbase += uvs.len() as u64;
        nbase += mesh.normals.len() as u64;
    }
    if vbase == 1 {
        return Err(Error::Malformed("OBJ: the scene has no placed mesh to write".into()));
    }
    Ok(text)
}

/// The scene as OBJ text and its MTL material library (`(obj, mtl)`), with `mtllib` naming
/// the material library file to write next to the OBJ.
pub fn write_with_mtl(scene: &Scene, mtllib: &str, limits: &Limits) -> Result<(String, String)> {
    Ok((write(scene, Some(mtllib), limits)?, write_mtl(scene)))
}

/// The scene's materials as an MTL library, named as [`fn@write`] names them: `Kd`, `d`, `Ke`,
/// `Ns` (for readers without the PBR extension) with `Pr` and `Pm`, and `map_Kd`, `map_Ke`,
/// `norm`, `map_Pc`, and `map_Pcr` for images that have an [`Image::uri`].
pub fn write_mtl(scene: &Scene) -> String {
    let mut mtl = String::new();
    for (m, name) in scene.materials.iter().zip(material_names(scene)) {
        let kd = [m.base_color[0], m.base_color[1], m.base_color[2]].map(linear_to_srgb);
        let ke = m.emissive.map(linear_to_srgb);
        let r = m.roughness.clamp(0.0, 1.0);
        let ns = if r > 0.0 { (2.0 / (r * r) - 2.0).clamp(0.0, 1000.0) } else { 1000.0 };
        let _ = writeln!(
            mtl,
            "newmtl {name}\nKd {} {} {}\nd {}\nKe {} {} {}\nNs {ns}\nPr {r}\nPm {}",
            kd[0], kd[1], kd[2], m.base_color[3], ke[0], ke[1], ke[2], m.metallic
        );
        for (key, tex) in [
            ("map_Kd", m.base_color_texture),
            ("map_Ke", m.emissive_texture),
            ("norm", m.normal_texture),
            ("map_Pc", m.clearcoat_texture),
            ("map_Pcr", m.clearcoat_roughness_texture),
        ] {
            if let Some(uri) = tex.and_then(|t| scene.images.get(t.image)).and_then(|i| i.uri.as_deref()) {
                let _ = writeln!(mtl, "{key} {}", uri.replace(['\n', '\r'], " "));
            }
        }
        mtl.push('\n');
    }
    mtl
}
