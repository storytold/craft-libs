//! Reading `.vdb` files.

use std::collections::HashMap;

use crate::bytes::{Cursor, bit};
use crate::codec::{Budget, ReadCtx, read_full_value, read_values};
use crate::grid::{Grid, GridClass, LEAF_VOXELS, LeafBlock, MetaValue, Metadata, Transform};
use crate::value::Value;
use crate::{GridData, Header, Result, VdbError};

/// The 64-bit magic number every file starts with (`"VDB "` in its low bytes).
pub(crate) const MAGIC: i64 = 0x5644_4220;
/// Oldest file version read: per-grid compression flags and per-node inactive-value encoding.
pub const MIN_FILE_VERSION: u32 = 222;
/// The file version the writer produces.
pub const FILE_VERSION: u32 = 224;
/// Suffix of a grid type name whose buffers are stored as half floats.
pub(crate) const HALF_SUFFIX: &str = "_HalfFloat";
/// Separator between a grid name and the suffix that makes duplicate names unique.
pub(crate) const UNIQUE_SEPARATOR: char = '\u{1e}';

/// Caps on what a file may make the reader allocate or decompress. Counts are for the whole
/// file, across all grids. `#[non_exhaustive]`: start from [`Limits::default`] and change the
/// fields you need.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct Limits {
    /// Most grids a file may declare.
    pub max_grids: usize,
    /// Most metadata entries in one metadata block.
    pub max_metadata_entries: usize,
    /// Longest name, type name or other length-prefixed string, in bytes.
    pub max_string_bytes: usize,
    /// Largest single metadata value, in bytes.
    pub max_metadata_value_bytes: usize,
    /// Most voxels held in leaf blocks (512 per block).
    pub max_voxels: u64,
    /// Most internal nodes (each needs a transient buffer of up to 32768 values).
    pub max_internal_nodes: u64,
    /// Most tiles kept (active tiles and inactive tiles whose value is not the background).
    pub max_tiles: u64,
    /// Most bytes all zlib chunks may inflate to.
    pub max_decompressed_bytes: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_grids: 4096,
            max_metadata_entries: 65_536,
            max_string_bytes: 1 << 20,
            max_metadata_value_bytes: 64 << 20,
            max_voxels: 1 << 28,
            max_internal_nodes: 1 << 20,
            max_tiles: 1 << 24,
            max_decompressed_bytes: 16 << 30,
        }
    }
}

/// A grid the reader did not load, and why.
#[derive(Debug, Clone, PartialEq)]
pub struct SkippedGrid {
    /// The grid's name.
    pub name: String,
    /// The grid type as written (for example `Tree_double_5_4_3` or `Tree_float_5_4_3_HalfFloat`).
    pub type_name: String,
    /// Why it was skipped; always [`VdbError::Unsupported`].
    pub reason: VdbError,
}

/// A whole `.vdb` file.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct VdbFile {
    /// The file header.
    pub header: Header,
    /// File-level metadata (for example `creator`).
    pub metadata: Metadata,
    /// The grids read, in file order.
    pub grids: Vec<GridData>,
    /// Grids the reader does not support (other value types or tree layouts, Blosc
    /// compression, rotated or perspective transforms), in file order.
    pub skipped: Vec<SkippedGrid>,
}

/// Whether `data` starts with the `.vdb` magic number.
#[must_use]
pub fn is_vdb(data: &[u8]) -> bool {
    data.get(..8).is_some_and(|m| m == MAGIC.to_le_bytes())
}

/// Reads a file with the default [`Limits`].
///
/// # Errors
/// See [`read_with_limits`].
pub fn read(data: &[u8]) -> Result<VdbFile> {
    read_with_limits(data, &Limits::default())
}

/// Reads only the header.
///
/// # Errors
/// [`VdbError::NotVdb`] without the magic number, [`VdbError::Unsupported`] for a file version
/// below [`MIN_FILE_VERSION`], [`VdbError::Truncated`] when the header is cut short.
pub fn read_header(data: &[u8]) -> Result<Header> {
    parse_header(&mut Cursor::new(data))
}

/// Reads a file.
///
/// Grids of unsupported types are listed in [`VdbFile::skipped`] when the file records grid
/// offsets (every seekable file does), so the other grids still load.
///
/// # Errors
/// [`VdbError::NotVdb`], [`VdbError::Truncated`], [`VdbError::Malformed`] or
/// [`VdbError::Decompress`] for damaged input, [`VdbError::LimitExceeded`] when the file asks
/// for more than `limits` allow, [`VdbError::Unsupported`] for a file version below
/// [`MIN_FILE_VERSION`] or an unsupported grid in a stream without grid offsets.
pub fn read_with_limits(data: &[u8], limits: &Limits) -> Result<VdbFile> {
    let mut cur = Cursor::new(data);
    let header = parse_header(&mut cur)?;
    let has_offsets = header.has_grid_offsets;
    let metadata = read_metadata(&mut cur, limits)?;
    let count = cur.i32()?;
    let count = usize::try_from(count).map_err(|_| VdbError::Malformed("negative grid count"))?;
    if count > limits.max_grids {
        return Err(VdbError::LimitExceeded("grid count"));
    }
    let mut budget = Budget {
        decompressed_bytes: limits.max_decompressed_bytes,
        voxels: limits.max_voxels,
        internal_nodes: limits.max_internal_nodes,
        tiles: limits.max_tiles,
    };
    let mut file = VdbFile { header, metadata, grids: Vec::new(), skipped: Vec::new() };
    let mut by_unique_name: HashMap<String, usize> = HashMap::new();
    for _ in 0..count {
        let desc = Descriptor::parse(&mut cur, limits)?;
        let mut grid_cur = cur.clone();
        if has_offsets {
            let (start, end) = desc.span(data.len())?;
            grid_cur.seek(start)?;
            cur.seek(end)?;
        }
        let parsed = parse_grid(&mut grid_cur, &desc, &file.grids, &by_unique_name, limits, &mut budget);
        let parsed = match parsed {
            // Without offsets the next descriptor follows this grid, so any failure is final.
            Err(e) if !has_offsets => return Err(e),
            other => other,
        };
        if !has_offsets {
            cur = grid_cur;
        }
        match parsed {
            Ok(grid) => {
                by_unique_name.insert(desc.unique_name.clone(), file.grids.len());
                file.grids.push(grid);
            }
            Err(reason @ VdbError::Unsupported(_)) => {
                file.skipped.push(SkippedGrid { name: desc.name().to_owned(), type_name: desc.type_name.clone(), reason });
            }
            Err(e) => return Err(e),
        }
    }
    Ok(file)
}

fn parse_header(cur: &mut Cursor<'_>) -> Result<Header> {
    let magic = cur.i64().map_err(|_| VdbError::NotVdb)?;
    if magic != MAGIC {
        return Err(VdbError::NotVdb);
    }
    let file_version = cur.u32()?;
    if file_version < MIN_FILE_VERSION {
        return Err(VdbError::Unsupported(format!("file version {file_version}; {MIN_FILE_VERSION} or later is read")));
    }
    let library_version = (cur.u32()?, cur.u32()?);
    let has_grid_offsets = cur.u8()? != 0;
    let uuid = String::from_utf8_lossy(cur.bytes(36)?).into_owned();
    Ok(Header { file_version, library_version, has_grid_offsets, uuid })
}

/// Reads a metadata block: a count, then name, type name, size and value bytes per entry.
pub(crate) fn read_metadata(cur: &mut Cursor<'_>, limits: &Limits) -> Result<Metadata> {
    let count = usize::try_from(cur.u32()?).map_err(|_| VdbError::LimitExceeded("metadata entries"))?;
    if count > limits.max_metadata_entries {
        return Err(VdbError::LimitExceeded("metadata entries"));
    }
    // Each entry takes at least 12 bytes, so a short file cannot claim a huge count.
    let mut out = Vec::with_capacity(count.min(cur.remaining() / 12));
    for _ in 0..count {
        let name = cur.string(limits.max_string_bytes)?;
        let type_name = cur.string(limits.max_string_bytes)?;
        let size = usize::try_from(cur.u32()?).map_err(|_| VdbError::LimitExceeded("metadata value size"))?;
        if size > limits.max_metadata_value_bytes {
            return Err(VdbError::LimitExceeded("metadata value size"));
        }
        let bytes = cur.bytes(size)?;
        out.push((name, parse_meta_value(type_name, bytes)));
    }
    Ok(out)
}

fn parse_meta_value(type_name: String, bytes: &[u8]) -> MetaValue {
    let mut c = Cursor::new(bytes);
    let exact = |n: usize| bytes.len() == n;
    let parsed = match type_name.as_str() {
        "bool" if exact(1) => c.u8().ok().map(|b| MetaValue::Bool(b != 0)),
        "int32" if exact(4) => c.i32().ok().map(MetaValue::Int32),
        "int64" if exact(8) => c.i64().ok().map(MetaValue::Int64),
        "float" if exact(4) => c.f32().ok().map(MetaValue::Float),
        "double" if exact(8) => c.f64().ok().map(MetaValue::Double),
        "string" => Some(MetaValue::String(String::from_utf8_lossy(bytes).into_owned())),
        "vec3i" if exact(12) => c.coord().ok().map(MetaValue::Vec3i),
        "vec3s" if exact(12) => vec3s(&mut c).map(MetaValue::Vec3s),
        "vec3d" if exact(24) => c.vec3d().ok().map(MetaValue::Vec3d),
        _ => None,
    };
    parsed.unwrap_or_else(|| MetaValue::Unknown { type_name, bytes: bytes.to_vec() })
}

fn vec3s(c: &mut Cursor<'_>) -> Option<[f32; 3]> {
    Some([c.f32().ok()?, c.f32().ok()?, c.f32().ok()?])
}

/// A grid descriptor: names and stream offsets.
struct Descriptor {
    unique_name: String,
    type_name: String,
    instance_parent: String,
    grid_pos: i64,
    end_pos: i64,
}

impl Descriptor {
    fn parse(cur: &mut Cursor<'_>, limits: &Limits) -> Result<Self> {
        let unique_name = cur.string(limits.max_string_bytes)?;
        let type_name = cur.string(limits.max_string_bytes)?;
        let instance_parent = cur.string(limits.max_string_bytes)?;
        let grid_pos = cur.i64()?;
        let _block_pos = cur.i64()?;
        let end_pos = cur.i64()?;
        Ok(Self { unique_name, type_name, instance_parent, grid_pos, end_pos })
    }

    fn name(&self) -> &str {
        self.unique_name.split(UNIQUE_SEPARATOR).next().unwrap_or("")
    }

    /// The grid's byte range, checked against the file length.
    fn span(&self, len: usize) -> Result<(usize, usize)> {
        let start = usize::try_from(self.grid_pos).map_err(|_| VdbError::Malformed("grid offset"))?;
        let end = usize::try_from(self.end_pos).map_err(|_| VdbError::Malformed("grid end offset"))?;
        if start > end || end > len {
            return Err(VdbError::Malformed("grid offsets outside the file"));
        }
        Ok((start, end))
    }

    /// The tree type without the half-float suffix, and whether the suffix was present.
    fn tree_type(&self) -> (&str, bool) {
        match self.type_name.strip_suffix(HALF_SUFFIX) {
            Some(base) => (base, true),
            None => (&self.type_name, false),
        }
    }
}

fn parse_grid(
    cur: &mut Cursor<'_>,
    desc: &Descriptor,
    earlier: &[GridData],
    by_unique_name: &HashMap<String, usize>,
    limits: &Limits,
    budget: &mut Budget,
) -> Result<GridData> {
    let (tree_type, half) = desc.tree_type();
    let parent = if desc.instance_parent.is_empty() {
        None
    } else {
        let index = by_unique_name.get(&desc.instance_parent).ok_or_else(|| VdbError::Unsupported("instance of a grid that was not read".into()))?;
        Some(earlier.get(*index).ok_or(VdbError::Malformed("instance parent index"))?)
    };
    let opts = GridOpts { name: desc.name(), half, limits };
    if tree_type == <f32 as Value>::TREE_TYPE {
        let parent = match parent {
            Some(GridData::Float(g)) => Some(g),
            Some(_) => return Err(VdbError::Malformed("instance parent has another value type")),
            None => None,
        };
        parse_typed_grid::<f32>(cur, &opts, parent, budget).map(GridData::Float)
    } else if tree_type == <[f32; 3] as Value>::TREE_TYPE {
        let parent = match parent {
            Some(GridData::Vec3(g)) => Some(g),
            Some(_) => return Err(VdbError::Malformed("instance parent has another value type")),
            None => None,
        };
        parse_typed_grid::<[f32; 3]>(cur, &opts, parent, budget).map(GridData::Vec3)
    } else {
        Err(VdbError::Unsupported(format!("grid type {}", desc.type_name)))
    }
}

struct GridOpts<'a> {
    name: &'a str,
    half: bool,
    limits: &'a Limits,
}

/// Metadata names the format manages; they are interpreted, not kept in [`Grid::metadata`].
pub(crate) fn is_reserved_meta(name: &str) -> bool {
    matches!(name, "class" | "name" | "is_saved_as_half_float") || name.starts_with("file_")
}

fn parse_typed_grid<T: Value>(cur: &mut Cursor<'_>, opts: &GridOpts<'_>, parent: Option<&Grid<T>>, budget: &mut Budget) -> Result<Grid<T>> {
    let compression = cur.u32()?;
    let meta = read_metadata(cur, opts.limits)?;
    let transform = read_transform(cur, opts.limits)?;
    let mut grid = match parent {
        Some(p) => {
            // The copy counts against the file's allowances like the grid it copies.
            let voxels = u64::try_from(p.blocks().len()).unwrap_or(u64::MAX).saturating_mul(LEAF_VOXELS as u64);
            Budget::take(&mut budget.voxels, voxels, "voxel count")?;
            Budget::take(&mut budget.tiles, u64::try_from(p.tiles().count()).unwrap_or(u64::MAX), "tile count")?;
            let mut g = p.clone();
            g.metadata.clear();
            g
        }
        None => read_tree::<T>(cur, compression, opts.half, budget)?,
    };
    grid.name = opts.name.to_owned();
    grid.transform = transform;
    grid.saved_as_half = opts.half;
    grid.class = GridClass::Unknown;
    for (name, value) in meta {
        if let ("class", MetaValue::String(s)) = (name.as_str(), &value) {
            grid.class = GridClass::parse(s);
        }
        if !is_reserved_meta(&name) {
            grid.metadata.push((name, value));
        }
    }
    Ok(grid)
}

/// Reads a transform: the map type name, then that map's fields.
fn read_transform(cur: &mut Cursor<'_>, limits: &Limits) -> Result<Transform> {
    let map_type = cur.string(limits.max_string_bytes)?;
    let transform = match map_type.as_str() {
        "UniformScaleTranslateMap" | "ScaleTranslateMap" => {
            let translation = cur.vec3d()?;
            let scale = cur.vec3d()?;
            skip_derived_scale_fields(cur)?;
            Transform { scale, translation }
        }
        "UniformScaleMap" | "ScaleMap" => {
            let scale = cur.vec3d()?;
            skip_derived_scale_fields(cur)?;
            Transform { scale, translation: [0.0; 3] }
        }
        "TranslationMap" => Transform { scale: [1.0; 3], translation: cur.vec3d()? },
        "AffineMap" => {
            let mut m = [0f64; 16];
            for v in &mut m {
                *v = cur.f64()?;
            }
            affine_to_transform(&m)?
        }
        other => return Err(VdbError::Unsupported(format!("transform map {other}"))),
    };
    transform.validate()?;
    Ok(transform)
}

/// The voxel size, inverse scale, inverse squared scale and half inverse scale that follow
/// the scale; all are derived from it.
fn skip_derived_scale_fields(cur: &mut Cursor<'_>) -> Result<()> {
    cur.bytes(4 * 24).map(|_| ())
}

/// An affine map stored as a row-major 4×4 matrix acting on row vectors (translation in the
/// last row). Only axis-aligned scale plus translation is accepted.
fn affine_to_transform(m: &[f64; 16]) -> Result<Transform> {
    let off_diagonal = [1, 2, 3, 4, 6, 7, 8, 9, 11];
    if off_diagonal.iter().any(|&i| m.get(i).is_none_or(|v| *v != 0.0)) || m.get(15).is_none_or(|v| *v != 1.0) {
        return Err(VdbError::Unsupported("affine transform with rotation, shear or projection".into()));
    }
    Ok(Transform { scale: [m[0], m[5], m[10]], translation: [m[12], m[13], m[14]] })
}

/// Edge of the region an upper internal node covers, in voxels.
const UPPER_EDGE: i32 = 4096;

/// Reads the tree: topology (root, internal nodes, leaf masks), then the leaf buffers.
fn read_tree<T: Value>(cur: &mut Cursor<'_>, compression: u32, half: bool, budget: &mut Budget) -> Result<Grid<T>> {
    let _buffer_count = cur.i32()?;
    let background: T = read_full_value(cur)?;
    let mut grid = Grid::new("", background);
    let ctx = ReadCtx { compression, half, background };
    let tile_count = cur.u32()?;
    let child_count = cur.u32()?;
    let tile_bytes = 12 + 4 * T::COMPONENTS + 1;
    if u64::from(tile_count) > (cur.remaining() / tile_bytes) as u64 {
        return Err(VdbError::Truncated { offset: cur.pos() });
    }
    for _ in 0..tile_count {
        let origin = cur.coord()?;
        let value: T = read_full_value(cur)?;
        let active = cur.u8()? != 0;
        if origin.iter().any(|v| v & (UPPER_EDGE - 1) != 0) {
            return Err(VdbError::Malformed("root tile origin not aligned"));
        }
        keep_tile(&mut grid, budget, 3, origin, value, active)?;
    }
    let mut leaves: Vec<[i32; 3]> = Vec::new();
    for _ in 0..child_count {
        let origin = cur.coord()?;
        if origin.iter().any(|v| v & (UPPER_EDGE - 1) != 0) {
            return Err(VdbError::Malformed("root child origin not aligned"));
        }
        read_internal(cur, origin, Level::Upper, &ctx, &mut grid, &mut leaves, budget)?;
    }
    for origin in leaves {
        let mask = cur.mask(8)?;
        let values = read_values::<T>(cur, LEAF_VOXELS, &mask, &ctx, budget)?;
        let values: Box<[T; LEAF_VOXELS]> = values.into_boxed_slice().try_into().map_err(|_| VdbError::Malformed("leaf value count"))?;
        let mut active = [0u64; 8];
        for (dst, src) in active.iter_mut().zip(mask.iter()) {
            *dst = *src;
        }
        grid.insert_block(origin, LeafBlock::from_parts(values, active));
    }
    Ok(grid)
}

fn keep_tile<T: Value>(grid: &mut Grid<T>, budget: &mut Budget, level: u8, origin: [i32; 3], value: T, active: bool) -> Result<()> {
    if active || !value.same_bits(grid.background) {
        Budget::take(&mut budget.tiles, 1, "tile count")?;
        grid.set_tile(level, origin, value, active)?;
    }
    Ok(())
}

/// The two internal node levels of the 5-4-3 tree.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Level {
    /// 32³ slots of 128³ voxels.
    Upper,
    /// 16³ slots of 8³ voxels.
    Lower,
}

impl Level {
    fn log2_dim(self) -> u32 {
        match self {
            Self::Upper => 5,
            Self::Lower => 4,
        }
    }
    fn child_log2(self) -> u32 {
        match self {
            Self::Upper => 7,
            Self::Lower => 3,
        }
    }
    fn tile_level(self) -> u8 {
        match self {
            Self::Upper => 2,
            Self::Lower => 1,
        }
    }
}

/// Origin of slot `slot` of a node at `origin`.
pub(crate) fn slot_origin(origin: [i32; 3], slot: usize, log2_dim: u32, child_log2: u32) -> [i32; 3] {
    let dim_mask = (1usize << log2_dim) - 1;
    let local = [(slot >> (2 * log2_dim)) & dim_mask, (slot >> log2_dim) & dim_mask, slot & dim_mask];
    // `local` is below 32 and `child_log2` at most 7, so the offset is below 4096 and the
    // aligned origin plus it stays inside i32.
    [0, 1, 2].map(|a| origin[a].wrapping_add(i32::try_from(local[a]).unwrap_or(0) << child_log2))
}

fn read_internal<T: Value>(
    cur: &mut Cursor<'_>,
    origin: [i32; 3],
    level: Level,
    ctx: &ReadCtx<T>,
    grid: &mut Grid<T>,
    leaves: &mut Vec<[i32; 3]>,
    budget: &mut Budget,
) -> Result<()> {
    Budget::take(&mut budget.internal_nodes, 1, "internal node count")?;
    let slots = 1usize << (3 * level.log2_dim());
    let words = slots / 64;
    let child_mask = cur.mask(words)?;
    let value_mask = cur.mask(words)?;
    let values = read_values::<T>(cur, slots, &value_mask, ctx, budget)?;
    let mut children = Vec::new();
    for (slot, value) in values.into_iter().enumerate() {
        let slot_at = slot_origin(origin, slot, level.log2_dim(), level.child_log2());
        if bit(&child_mask, slot) {
            children.push(slot_at);
        } else {
            keep_tile(grid, budget, level.tile_level(), slot_at, value, bit(&value_mask, slot))?;
        }
    }
    for child in children {
        match level {
            Level::Upper => read_internal(cur, child, Level::Lower, ctx, grid, leaves, budget)?,
            Level::Lower => {
                Budget::take(&mut budget.voxels, LEAF_VOXELS as u64, "voxel count")?;
                // Leaf topology is the leaf's value mask; the buffer pass stores it again.
                cur.mask(8)?;
                leaves.push(child);
            }
        }
    }
    Ok(())
}
