//! Writing `.vdb` files.

use std::collections::{BTreeMap, HashMap};

use crate::bytes::{Put, set_bit};
use crate::codec::{COMPRESS_ACTIVE_MASK, COMPRESS_ZIP, WriteCtx, put_full_value, write_values};
use crate::grid::{Grid, LEAF_VOXELS, MetaValue, Metadata, TILE_EDGE, Transform, align};
use crate::read::{FILE_VERSION, HALF_SUFFIX, MAGIC, UNIQUE_SEPARATOR, is_reserved_meta, slot_origin};
use crate::value::{Value, round_to_half};
use crate::{GridData, Result, VdbError};

/// Library version recorded in written headers: the release line that introduced file
/// version 224, so every reader of that version accepts it.
pub const WRITER_LIBRARY_VERSION: (u32, u32) = (10, 0);

/// How value buffers are compressed on write.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Compression {
    /// Stored as they are (only active values, see the crate docs).
    None,
    /// zlib streams, each kept only when it is smaller than the raw bytes.
    #[default]
    Zip,
}

/// Options for [`write`]. `#[non_exhaustive]`: start from [`WriteOptions::default`].
#[derive(Debug, Clone, PartialEq, Default)]
#[non_exhaustive]
pub struct WriteOptions {
    /// Value buffer compression.
    pub compression: Compression,
    /// Store every grid's values as half floats (a grid with [`Grid::saved_as_half`] set is
    /// stored as half floats either way).
    pub half: bool,
    /// The 36-character file UUID; `None` derives one from the file's content, so the same
    /// grids always give the same bytes.
    pub uuid: Option<String>,
    /// File-level metadata (for example a `creator` string).
    pub metadata: Metadata,
}

/// A borrowed grid to write.
#[derive(Debug, Clone, Copy)]
pub enum GridRef<'a> {
    /// A scalar grid.
    Float(&'a Grid<f32>),
    /// A vector grid.
    Vec3(&'a Grid<[f32; 3]>),
}

impl GridData {
    /// Borrows the grid for [`write`].
    #[must_use]
    pub fn as_grid_ref(&self) -> GridRef<'_> {
        match self {
            Self::Float(g) => GridRef::Float(g),
            Self::Vec3(g) => GridRef::Vec3(g),
        }
    }
}

/// Writes one scalar grid as a complete file.
///
/// # Errors
/// See [`write`].
pub fn write_float_grid(grid: &Grid<f32>, options: &WriteOptions) -> Result<Vec<u8>> {
    write(&[GridRef::Float(grid)], options)
}

/// Writes grids as a complete `.vdb` file (file version 224, with grid offsets).
///
/// Grids that share a name are written with the format's unique-name suffix, so they read
/// back under the same name.
///
/// # Errors
/// [`VdbError::Encode`] for a UUID that is not 36 ASCII characters, a grid name containing
/// the unique-name separator (U+001E), a transform with a zero or non-finite scale, or a
/// string longer than 4 GiB.
pub fn write(grids: &[GridRef<'_>], options: &WriteOptions) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    out.put_i64(MAGIC);
    out.put_u32(FILE_VERSION);
    out.put_u32(WRITER_LIBRARY_VERSION.0);
    out.put_u32(WRITER_LIBRARY_VERSION.1);
    // Grid offsets are recorded, so readers can seek to any grid.
    out.put_u8(1);
    let uuid_at = out.len();
    match &options.uuid {
        Some(u) if u.len() == 36 && u.is_ascii() => out.extend_from_slice(u.as_bytes()),
        Some(_) => return Err(VdbError::Encode("the file UUID must be 36 ASCII characters".into())),
        None => out.extend_from_slice(&[b'0'; 36]),
    }
    write_metadata(&mut out, &options.metadata)?;
    let count = i32::try_from(grids.len()).map_err(|_| VdbError::Encode("too many grids".into()))?;
    out.put_i32(count);
    let mut seen: HashMap<&str, usize> = HashMap::new();
    for grid in grids {
        let name = match *grid {
            GridRef::Float(g) => g.name.as_str(),
            GridRef::Vec3(g) => g.name.as_str(),
        };
        if name.contains(UNIQUE_SEPARATOR) {
            return Err(VdbError::Encode("grid names cannot contain U+001E".into()));
        }
        let n = seen.entry(name).or_insert(0);
        let unique = if *n == 0 { name.to_owned() } else { format!("{name}{UNIQUE_SEPARATOR}{n}") };
        *n += 1;
        match *grid {
            GridRef::Float(g) => write_grid(&mut out, g, &unique, options)?,
            GridRef::Vec3(g) => write_grid(&mut out, g, &unique, options)?,
        }
    }
    if options.uuid.is_none() {
        let uuid = content_uuid(out.get(uuid_at + 36..).unwrap_or(&[]));
        if let Some(slot) = out.get_mut(uuid_at..uuid_at + 36) {
            slot.copy_from_slice(uuid.as_bytes());
        }
    }
    Ok(out)
}

/// A version-4-shaped UUID from two FNV-1a hashes of the content.
fn content_uuid(content: &[u8]) -> String {
    let fnv = |seed: u64| content.iter().fold(seed, |h, b| (h ^ u64::from(*b)).wrapping_mul(0x0000_0100_0000_01b3));
    let a = fnv(0xcbf2_9ce4_8422_2325);
    let b = fnv(0x6c62_272e_07bb_0142);
    let hex = format!("{a:016x}{b:016x}");
    let mut chars: Vec<char> = hex.chars().collect();
    if let Some(c) = chars.get_mut(12) {
        *c = '4';
    }
    if let Some(c) = chars.get_mut(16) {
        *c = ['8', '9', 'a', 'b'][usize::from((b >> 60) as u8 & 3)];
    }
    let s: String = chars.into_iter().collect();
    format!("{}-{}-{}-{}-{}", &s[0..8], &s[8..12], &s[12..16], &s[16..20], &s[20..32])
}

/// Writes a metadata block.
pub(crate) fn write_metadata(out: &mut Vec<u8>, meta: &[(String, MetaValue)]) -> Result<()> {
    let count = u32::try_from(meta.len()).map_err(|_| VdbError::Encode("too many metadata entries".into()))?;
    out.put_u32(count);
    for (name, value) in meta {
        out.put_string(name)?;
        out.put_string(value.type_name())?;
        let mut body = Vec::new();
        match value {
            MetaValue::Bool(b) => body.put_u8(u8::from(*b)),
            MetaValue::Int32(v) => body.put_i32(*v),
            MetaValue::Int64(v) => body.put_i64(*v),
            MetaValue::Float(v) => body.put_f32(*v),
            MetaValue::Double(v) => body.put_f64(*v),
            MetaValue::String(s) => body.extend_from_slice(s.as_bytes()),
            MetaValue::Vec3i(v) => v.iter().for_each(|c| body.put_i32(*c)),
            MetaValue::Vec3s(v) => v.iter().for_each(|c| body.put_f32(*c)),
            MetaValue::Vec3d(v) => v.iter().for_each(|c| body.put_f64(*c)),
            MetaValue::Unknown { bytes, .. } => body.extend_from_slice(bytes),
        }
        let size = u32::try_from(body.len()).map_err(|_| VdbError::Encode("metadata value longer than 4 GiB".into()))?;
        out.put_u32(size);
        out.extend_from_slice(&body);
    }
    Ok(())
}

/// The grid metadata as written: the format's own entries, then the caller's, sorted by name.
fn grid_metadata<T: Value>(grid: &Grid<T>, half: bool) -> Metadata {
    let mut meta: BTreeMap<String, MetaValue> = BTreeMap::new();
    for (name, value) in &grid.metadata {
        // Reserved entries are produced below; double-underscore types are reader-private
        // (such as delayed-load tables) and would be stale.
        let private = matches!(value, MetaValue::Unknown { type_name, .. } if type_name.starts_with("__"));
        if !is_reserved_meta(name) && !private {
            meta.insert(name.clone(), value.clone());
        }
    }
    meta.insert("class".into(), MetaValue::String(grid.class.as_str().to_owned()));
    meta.insert("name".into(), MetaValue::String(grid.name.clone()));
    meta.insert("is_saved_as_half_float".into(), MetaValue::Bool(half));
    if let Some((lo, hi)) = grid.active_bounds() {
        meta.insert("file_bbox_min".into(), MetaValue::Vec3i(lo));
        meta.insert("file_bbox_max".into(), MetaValue::Vec3i(hi));
    }
    let voxels = i64::try_from(grid.active_voxel_count()).unwrap_or(i64::MAX);
    meta.insert("file_voxel_count".into(), MetaValue::Int64(voxels));
    meta.into_iter().collect()
}

fn put3(out: &mut Vec<u8>, v: [f64; 3]) {
    for c in v {
        out.put_f64(c);
    }
}

fn write_transform(out: &mut Vec<u8>, t: &Transform) -> Result<()> {
    t.validate().map_err(|_| VdbError::Encode("transform scale must be finite and non-zero".into()))?;
    let map = if t.is_uniform() { "UniformScaleTranslateMap" } else { "ScaleTranslateMap" };
    out.put_string(map)?;
    put3(out, t.translation);
    put3(out, t.scale);
    put3(out, t.voxel_size());
    let inverse = t.scale.map(|s| 1.0 / s);
    put3(out, inverse);
    put3(out, inverse.map(|i| i * i));
    put3(out, inverse.map(|i| i * 0.5));
    Ok(())
}

/// Upper node origin → upper slot → lower slot → leaf origin.
type Plan = BTreeMap<[i32; 3], BTreeMap<usize, BTreeMap<usize, [i32; 3]>>>;

/// Index of the slot holding `c` in a node of `log2_dim` with children of `child_log2`.
fn slot_index(c: [i32; 3], log2_dim: u32, child_log2: u32) -> usize {
    let edge_mask = (1i32 << (log2_dim + child_log2)) - 1;
    let l = c.map(|v| ((v & edge_mask) >> child_log2) as usize);
    (l[0] << (2 * log2_dim)) | (l[1] << log2_dim) | l[2]
}

fn plan_tree<T: Value>(grid: &Grid<T>) -> Plan {
    let mut plan = Plan::new();
    for origin in grid.blocks().keys() {
        let upper = origin.map(|v| align(v, TILE_EDGE[3]));
        plan.entry(upper).or_default().entry(slot_index(*origin, 5, 7)).or_default().insert(slot_index(*origin, 4, 3), *origin);
    }
    for tile in grid.tiles() {
        let upper = tile.origin.map(|v| align(v, TILE_EDGE[3]));
        match tile.level {
            1 => {
                plan.entry(upper).or_default().entry(slot_index(tile.origin, 5, 7)).or_default();
            }
            2 => {
                plan.entry(upper).or_default();
            }
            _ => {}
        }
    }
    plan
}

fn write_grid<T: Value>(out: &mut Vec<u8>, grid: &Grid<T>, unique_name: &str, options: &WriteOptions) -> Result<()> {
    let half = options.half || grid.saved_as_half;
    let zip = options.compression == Compression::Zip;
    out.put_string(unique_name)?;
    let type_name = if half { format!("{}{HALF_SUFFIX}", T::TREE_TYPE) } else { T::TREE_TYPE.to_owned() };
    out.put_string(&type_name)?;
    // Not an instance of another grid.
    out.put_string("")?;
    let offsets_at = out.len();
    out.extend_from_slice(&[0u8; 24]);
    let grid_pos = out.len();
    out.put_u32(COMPRESS_ACTIVE_MASK | if zip { COMPRESS_ZIP } else { 0 });
    write_metadata(out, &grid_metadata(grid, half))?;
    write_transform(out, &grid.transform)?;

    let ctx = WriteCtx { zip, half, background: grid.background };
    let plan = plan_tree(grid);
    // Topology.
    out.put_i32(1);
    put_full_value(out, if half { round_to_half(grid.background) } else { grid.background });
    let root_tiles: Vec<_> = {
        let mut t: Vec<_> = grid.tiles().filter(|t| t.level == 3 && !plan.contains_key(&t.origin)).collect();
        t.sort_by_key(|tile| tile.origin);
        t
    };
    out.put_u32(u32::try_from(root_tiles.len()).map_err(|_| VdbError::Encode("too many tiles".into()))?);
    out.put_u32(u32::try_from(plan.len()).map_err(|_| VdbError::Encode("too many nodes".into()))?);
    for tile in &root_tiles {
        tile.origin.iter().for_each(|c| out.put_i32(*c));
        put_full_value(out, tile.value);
        out.put_u8(u8::from(tile.active));
    }
    for (origin, lowers) in &plan {
        origin.iter().for_each(|c| out.put_i32(*c));
        write_upper(out, grid, *origin, lowers, &ctx)?;
    }
    // Leaf buffers, in the same depth-first order as the topology.
    let block_pos = out.len();
    for lowers in plan.values() {
        for leaves in lowers.values() {
            for origin in leaves.values() {
                if let Some(block) = grid.block(*origin) {
                    out.put_mask(block.active_mask());
                    write_values(out, block.values(), block.active_mask(), None, &ctx)?;
                }
            }
        }
    }
    let end_pos = out.len();
    let mut offsets = Vec::with_capacity(24);
    for pos in [grid_pos, block_pos, end_pos] {
        offsets.put_i64(i64::try_from(pos).map_err(|_| VdbError::Encode("file too large".into()))?);
    }
    if let Some(slot) = out.get_mut(offsets_at..offsets_at + 24) {
        slot.copy_from_slice(&offsets);
    }
    Ok(())
}

/// The slot values and masks of an internal node: a child where `is_child` says so, otherwise
/// whatever covers the slot (a tile or the background).
fn node_slots<T: Value>(
    grid: &Grid<T>,
    origin: [i32; 3],
    log2_dim: u32,
    child_log2: u32,
    is_child: impl Fn(usize) -> bool,
) -> (Vec<T>, Vec<u64>, Vec<u64>) {
    let slots = 1usize << (3 * log2_dim);
    let mut values = Vec::with_capacity(slots);
    let mut child_mask = vec![0u64; slots / 64];
    let mut value_mask = vec![0u64; slots / 64];
    for slot in 0..slots {
        if is_child(slot) {
            set_bit(&mut child_mask, slot);
            values.push(T::zero());
            continue;
        }
        let at = slot_origin(origin, slot, log2_dim, child_log2);
        let (value, active) = grid.tile_at(at).map_or((grid.background, false), |t| (t.value, t.active));
        if active {
            set_bit(&mut value_mask, slot);
        }
        values.push(value);
    }
    (values, child_mask, value_mask)
}

fn write_upper<T: Value>(
    out: &mut Vec<u8>,
    grid: &Grid<T>,
    origin: [i32; 3],
    lowers: &BTreeMap<usize, BTreeMap<usize, [i32; 3]>>,
    ctx: &WriteCtx<T>,
) -> Result<()> {
    let (values, child_mask, value_mask) = node_slots(grid, origin, 5, 7, |s| lowers.contains_key(&s));
    out.put_mask(&child_mask);
    out.put_mask(&value_mask);
    write_values(out, &values, &value_mask, Some(&child_mask), ctx)?;
    for (slot, leaves) in lowers {
        let lower_origin = slot_origin(origin, *slot, 5, 7);
        let (values, child_mask, value_mask) = node_slots(grid, lower_origin, 4, 3, |s| leaves.contains_key(&s));
        out.put_mask(&child_mask);
        out.put_mask(&value_mask);
        write_values(out, &values, &value_mask, Some(&child_mask), ctx)?;
        for leaf in leaves.values() {
            match grid.block(*leaf) {
                Some(block) => out.put_mask(block.active_mask()),
                None => out.put_mask(&[0u64; LEAF_VOXELS / 64]),
            }
        }
    }
    Ok(())
}
