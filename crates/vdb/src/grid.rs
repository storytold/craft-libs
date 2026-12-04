//! The in-memory sparse grid: 8³ leaf blocks plus constant tiles over a background value.

use std::collections::{BTreeMap, HashMap, HashSet};

use crate::value::Value;
use crate::{Result, VdbError};

/// Voxels along one edge of a leaf block.
pub const LEAF_DIM: i32 = 8;
/// Voxels in one leaf block (8³).
pub const LEAF_VOXELS: usize = 512;

/// Edge length in voxels of a tile at each [`Tile::level`]: level 1 covers one leaf block (8),
/// level 2 one lower internal node (128), level 3 one upper internal node (4096).
pub const TILE_EDGE: [i32; 4] = [1, 8, 128, 4096];

/// Index-to-world mapping of a grid: `world = index * scale + translation`, per axis. Only axis
/// aligned scale-and-translate maps are represented; rotations, shears and frustums are refused
/// by the reader as [`VdbError::Unsupported`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Transform {
    /// World size of one voxel step along each index axis (may be negative to flip an axis, never 0).
    pub scale: [f64; 3],
    /// World position of index `(0, 0, 0)`.
    pub translation: [f64; 3],
}

impl Default for Transform {
    fn default() -> Self {
        Self { scale: [1.0; 3], translation: [0.0; 3] }
    }
}

impl Transform {
    /// A uniform voxel size with no translation.
    #[must_use]
    pub fn uniform(voxel_size: f64) -> Self {
        Self { scale: [voxel_size; 3], translation: [0.0; 3] }
    }

    /// The edge lengths of one voxel in world units.
    #[must_use]
    pub fn voxel_size(&self) -> [f64; 3] {
        self.scale.map(f64::abs)
    }

    /// Whether all three axes share one scale.
    #[must_use]
    pub fn is_uniform(&self) -> bool {
        self.scale[0] == self.scale[1] && self.scale[1] == self.scale[2]
    }

    /// World position of a (possibly fractional) index-space point.
    #[must_use]
    pub fn index_to_world(&self, ijk: [f64; 3]) -> [f64; 3] {
        [0, 1, 2].map(|a| ijk[a] * self.scale[a] + self.translation[a])
    }

    /// Index-space position of a world point.
    #[must_use]
    pub fn world_to_index(&self, xyz: [f64; 3]) -> [f64; 3] {
        [0, 1, 2].map(|a| (xyz[a] - self.translation[a]) / self.scale[a])
    }

    pub(crate) fn validate(&self) -> Result<()> {
        let ok = self.scale.iter().all(|s| s.is_finite() && *s != 0.0) && self.translation.iter().all(|t| t.is_finite());
        if ok { Ok(()) } else { Err(VdbError::Malformed("transform scale must be finite and non-zero")) }
    }
}

/// What a grid's values mean, from the grid's `class` metadata.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum GridClass {
    /// No class given, or `unknown`.
    #[default]
    Unknown,
    /// A narrow-band signed distance field (`level set`).
    LevelSet,
    /// A density field such as smoke or fog (`fog volume`).
    FogVolume,
    /// A staggered (MAC) vector grid (`staggered`).
    Staggered,
    /// Any other class string, kept as written.
    Other(String),
}

impl GridClass {
    /// The metadata string the format uses.
    #[must_use]
    pub fn as_str(&self) -> &str {
        match self {
            Self::Unknown => "unknown",
            Self::LevelSet => "level set",
            Self::FogVolume => "fog volume",
            Self::Staggered => "staggered",
            Self::Other(s) => s,
        }
    }

    /// Parses the metadata string.
    #[must_use]
    pub fn parse(s: &str) -> Self {
        match s {
            "" | "unknown" => Self::Unknown,
            "level set" => Self::LevelSet,
            "fog volume" => Self::FogVolume,
            "staggered" => Self::Staggered,
            other => Self::Other(other.to_owned()),
        }
    }
}

/// One metadata value (file-level or per grid).
#[derive(Debug, Clone, PartialEq)]
pub enum MetaValue {
    /// `bool`
    Bool(bool),
    /// `int32`
    Int32(i32),
    /// `int64`
    Int64(i64),
    /// `float`
    Float(f32),
    /// `double`
    Double(f64),
    /// `string`
    String(String),
    /// `vec3i`
    Vec3i([i32; 3]),
    /// `vec3s`
    Vec3s([f32; 3]),
    /// `vec3d`
    Vec3d([f64; 3]),
    /// A type this crate does not interpret, kept as its type name and raw bytes.
    Unknown {
        /// The type name as written.
        type_name: String,
        /// The value bytes.
        bytes: Vec<u8>,
    },
}

impl MetaValue {
    /// The type name the format uses for this value.
    #[must_use]
    pub fn type_name(&self) -> &str {
        match self {
            Self::Bool(_) => "bool",
            Self::Int32(_) => "int32",
            Self::Int64(_) => "int64",
            Self::Float(_) => "float",
            Self::Double(_) => "double",
            Self::String(_) => "string",
            Self::Vec3i(_) => "vec3i",
            Self::Vec3s(_) => "vec3s",
            Self::Vec3d(_) => "vec3d",
            Self::Unknown { type_name, .. } => type_name,
        }
    }
}

/// An ordered list of named metadata values.
pub type Metadata = Vec<(String, MetaValue)>;

/// One 8³ block of voxels: a value per voxel and an active bit per voxel. Voxel `(x, y, z)`
/// inside the block (each `0..8`) is at index `x * 64 + y * 8 + z`.
#[derive(Debug, Clone, PartialEq)]
pub struct LeafBlock<T: Value> {
    values: Box<[T; LEAF_VOXELS]>,
    active: [u64; 8],
}

impl<T: Value> LeafBlock<T> {
    /// A block with every voxel set to `fill` and inactive.
    #[must_use]
    pub fn new(fill: T) -> Self {
        Self { values: Box::new([fill; LEAF_VOXELS]), active: [0; 8] }
    }

    pub(crate) fn from_parts(values: Box<[T; LEAF_VOXELS]>, active: [u64; 8]) -> Self {
        Self { values, active }
    }

    /// Index of local voxel `(x, y, z)`; each coordinate is taken modulo 8.
    #[must_use]
    pub fn index(x: i32, y: i32, z: i32) -> usize {
        // Masked to 0..8, so the casts cannot lose anything.
        (((x & 7) as usize) << 6) | (((y & 7) as usize) << 3) | ((z & 7) as usize)
    }

    /// The value at a voxel index (`0..512`); `None` out of range.
    #[must_use]
    pub fn get(&self, index: usize) -> Option<T> {
        self.values.get(index).copied()
    }

    /// Whether the voxel at `index` is active; `false` out of range.
    #[must_use]
    pub fn is_active(&self, index: usize) -> bool {
        index < LEAF_VOXELS && self.active.get(index >> 6).is_some_and(|w| w >> (index & 63) & 1 == 1)
    }

    /// Sets a voxel's value and active state; ignored out of range.
    pub fn set(&mut self, index: usize, value: T, active: bool) {
        if let Some(slot) = self.values.get_mut(index) {
            *slot = value;
            if let Some(word) = self.active.get_mut(index >> 6) {
                let bit = 1u64 << (index & 63);
                if active { *word |= bit } else { *word &= !bit }
            }
        }
    }

    /// All 512 values, in index order.
    #[must_use]
    pub fn values(&self) -> &[T; LEAF_VOXELS] {
        &self.values
    }

    /// The active bits, voxel `i` in bit `i % 64` of word `i / 64`.
    #[must_use]
    pub fn active_mask(&self) -> &[u64; 8] {
        &self.active
    }

    /// Number of active voxels.
    #[must_use]
    pub fn active_count(&self) -> u32 {
        self.active.iter().map(|w| w.count_ones()).sum()
    }
}

/// A region of constant value above leaf level: level 1 is 8³ voxels, level 2 is 128³, level 3
/// is 4096³ (see [`TILE_EDGE`]). Its origin is a multiple of its edge.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tile<T: Value> {
    /// Tree level, `1..=3`.
    pub level: u8,
    /// The minimum corner in index space.
    pub origin: [i32; 3],
    /// The value of every voxel in the region.
    pub value: T,
    /// Whether every voxel in the region is active.
    pub active: bool,
}

/// What hides parts of tiles: a block hides every tile under it, and a smaller tile hides the
/// larger ones it lies in. Cells nest (8³ in 128³ in 4096³), so each cell is either wholly
/// inside a larger one or outside it.
struct Overrides<'a, T: Value> {
    blocks: &'a BTreeMap<[i32; 3], LeafBlock<T>>,
    /// 128³ cells that hold a level-2 tile.
    cells128: HashSet<[i32; 3]>,
    /// Per 128³ cell, the 8³ cells inside it that hold a block or a level-1 tile.
    in128: HashMap<[i32; 3], HashSet<[i32; 3]>>,
    /// Per 4096³ cell, the 128³ cells inside it that hold a level-2 tile or any of `in128`.
    in4096: HashMap<[i32; 3], HashSet<[i32; 3]>>,
}

impl<'a, T: Value> Overrides<'a, T> {
    fn new(grid: &'a Grid<T>) -> Self {
        let [_, e1, e2, e3] = TILE_EDGE;
        let cells8 = grid.blocks.keys().chain(grid.tiles[0].keys());
        let cells128: HashSet<[i32; 3]> = grid.tiles[1].keys().copied().collect();
        let mut in128: HashMap<[i32; 3], HashSet<[i32; 3]>> = HashMap::new();
        for c in cells8 {
            in128.entry(align3(*c, e2)).or_default().insert(align3(*c, e1));
        }
        let mut in4096: HashMap<[i32; 3], HashSet<[i32; 3]>> = HashMap::new();
        for c in cells128.iter().chain(in128.keys()) {
            in4096.entry(align3(*c, e3)).or_default().insert(*c);
        }
        Self { blocks: &grid.blocks, cells128, in128, in4096 }
    }

    /// Voxels of `tile` that blocks or smaller tiles hide.
    fn hidden_voxels(&self, tile: &Tile<T>) -> u64 {
        const CELL8: u64 = LEAF_VOXELS as u64;
        let cells8_in = |c: &[i32; 3]| self.in128.get(c).map_or(0, |s| s.len() as u64) * CELL8;
        match tile.level {
            1 => {
                if self.blocks.contains_key(&tile.origin) {
                    CELL8
                } else {
                    0
                }
            }
            2 => cells8_in(&tile.origin),
            _ => self
                .in4096
                .get(&tile.origin)
                .map_or(0, |inside| inside.iter().map(|c| if self.cells128.contains(c) { 128u64.pow(3) } else { cells8_in(c) }).sum()),
        }
    }

    /// The inclusive bounds of the voxels of `tile` that nothing hides, `None` when all are.
    fn visible_bounds(&self, tile: &Tile<T>) -> Option<([i32; 3], [i32; 3])> {
        let edge = TILE_EDGE.get(usize::from(tile.level)).copied().unwrap_or(1);
        if tile.level == 1 {
            let whole = (tile.origin, tile.origin.map(|v| v.saturating_add(edge - 1)));
            return (!self.blocks.contains_key(&tile.origin)).then_some(whole);
        }
        let mut lo = [0; 3];
        let mut hi = [0; 3];
        for (axis, (l, h)) in lo.iter_mut().zip(hi.iter_mut()).enumerate() {
            *l = self.extreme(tile.origin, edge, axis, false)?;
            *h = self.extreme(tile.origin, edge, axis, true)?;
        }
        Some((lo, hi))
    }

    /// The lowest (or, with `high`, the highest) coordinate on `axis` of a voxel of the 128³ or
    /// 4096³ cell at `origin` that nothing inside it hides, `None` when all are hidden. The cell
    /// is cut into slabs of child cells across `axis`; a slab with a child nothing touches
    /// reaches its own edge, and a slab of touched children reaches as far as the partly
    /// hidden ones do.
    fn extreme(&self, origin: [i32; 3], edge: i32, axis: usize, high: bool) -> Option<i32> {
        let [_, e1, e2, e3] = TILE_EDGE;
        let (child, touched) = if edge == e3 { (e2, self.in4096.get(&origin)) } else { (e1, self.in128.get(&origin)) };
        let per_axis = edge / child;
        let mut slabs: HashMap<i32, Vec<[i32; 3]>> = HashMap::new();
        for c in touched.into_iter().flatten() {
            slabs.entry((c[axis] - origin[axis]) / child).or_default().push(*c);
        }
        let full = usize::try_from(per_axis * per_axis).unwrap_or(usize::MAX);
        for i in 0..per_axis {
            let slab = if high { per_axis - 1 - i } else { i };
            let start = origin[axis].saturating_add(slab * child);
            let reach = if high { start.saturating_add(child - 1) } else { start };
            let Some(children) = slabs.get(&slab).filter(|c| c.len() >= full) else { return Some(reach) };
            // An 8³ child is wholly hidden, and so is a 128³ child holding a level-2 tile.
            let partly = children.iter().filter(|c| child == e2 && !self.cells128.contains(*c)).filter_map(|c| self.extreme(*c, child, axis, high));
            let best = if high { partly.max() } else { partly.min() };
            if best.is_some() {
                return best;
            }
        }
        None
    }
}

/// A sparse volume grid of the standard 5-4-3 layout.
///
/// Voxels live in [`LeafBlock`]s keyed by their origin (a multiple of 8), and in [`Tile`]s for
/// larger constant regions; everything else has the [`Grid::background`] value and is inactive.
/// A leaf block takes precedence over a tile that covers it.
#[derive(Debug, Clone, PartialEq)]
pub struct Grid<T: Value> {
    /// The grid's name (unique per file when written).
    pub name: String,
    /// What the values mean.
    pub class: GridClass,
    /// Index-to-world mapping.
    pub transform: Transform,
    /// The value of every voxel not stored in a block or tile.
    pub background: T,
    /// Grid metadata other than the entries the format itself manages (`class`, `name`,
    /// `is_saved_as_half_float` and the writer's `file_*` statistics).
    pub metadata: Metadata,
    /// Whether the file stored the values as half floats (read), or should (write; see
    /// [`crate::WriteOptions::half`]).
    pub saved_as_half: bool,
    blocks: BTreeMap<[i32; 3], LeafBlock<T>>,
    tiles: [HashMap<[i32; 3], (T, bool)>; 3],
}

/// Floor of `v` to a multiple of `edge` (a power of two).
pub(crate) fn align(v: i32, edge: i32) -> i32 {
    v & !(edge - 1)
}

fn align3(c: [i32; 3], edge: i32) -> [i32; 3] {
    c.map(|v| align(v, edge))
}

impl<T: Value> Grid<T> {
    /// An empty grid.
    #[must_use]
    pub fn new(name: impl Into<String>, background: T) -> Self {
        Self {
            name: name.into(),
            class: GridClass::Unknown,
            transform: Transform::default(),
            background,
            metadata: Vec::new(),
            saved_as_half: false,
            blocks: BTreeMap::new(),
            tiles: [HashMap::new(), HashMap::new(), HashMap::new()],
        }
    }

    /// The leaf blocks, keyed by origin, in `(x, y, z)` order.
    #[must_use]
    pub fn blocks(&self) -> &BTreeMap<[i32; 3], LeafBlock<T>> {
        &self.blocks
    }

    /// The block at an origin (a multiple of 8).
    #[must_use]
    pub fn block(&self, origin: [i32; 3]) -> Option<&LeafBlock<T>> {
        self.blocks.get(&origin)
    }

    /// Inserts or replaces the block whose origin is `origin` floored to a multiple of 8.
    pub fn insert_block(&mut self, origin: [i32; 3], block: LeafBlock<T>) {
        self.blocks.insert(align3(origin, LEAF_DIM), block);
    }

    /// Removes the block at an origin.
    pub fn remove_block(&mut self, origin: [i32; 3]) -> Option<LeafBlock<T>> {
        self.blocks.remove(&align3(origin, LEAF_DIM))
    }

    /// All tiles, smallest level first, each level in no particular order.
    pub fn tiles(&self) -> impl Iterator<Item = Tile<T>> + '_ {
        self.tiles
            .iter()
            .zip(1u8..)
            .flat_map(|(map, level)| map.iter().map(move |(origin, (value, active))| Tile { level, origin: *origin, value: *value, active: *active }))
    }

    /// Sets a tile; the origin is floored to the tile's edge. A tile at `level` outside `1..=3`
    /// is refused.
    ///
    /// # Errors
    /// [`VdbError::Malformed`] for a level outside `1..=3`.
    pub fn set_tile(&mut self, level: u8, origin: [i32; 3], value: T, active: bool) -> Result<()> {
        let edge = *TILE_EDGE.get(usize::from(level)).ok_or(VdbError::Malformed("tile level must be 1, 2 or 3"))?;
        let map = self.tiles.get_mut(usize::from(level).wrapping_sub(1)).ok_or(VdbError::Malformed("tile level must be 1, 2 or 3"))?;
        map.insert(align3(origin, edge), (value, active));
        Ok(())
    }

    /// The tile that covers a voxel, smallest level first.
    #[must_use]
    pub fn tile_at(&self, ijk: [i32; 3]) -> Option<Tile<T>> {
        for (level, map) in (1u8..).zip(self.tiles.iter()) {
            let edge = TILE_EDGE.get(usize::from(level)).copied().unwrap_or(1);
            let origin = align3(ijk, edge);
            if let Some((value, active)) = map.get(&origin) {
                return Some(Tile { level, origin, value: *value, active: *active });
            }
        }
        None
    }

    /// Value and active state of a voxel.
    #[must_use]
    pub fn probe(&self, ijk: [i32; 3]) -> (T, bool) {
        if let Some(block) = self.blocks.get(&align3(ijk, LEAF_DIM)) {
            let i = LeafBlock::<T>::index(ijk[0], ijk[1], ijk[2]);
            return (block.get(i).unwrap_or(self.background), block.is_active(i));
        }
        match self.tile_at(ijk) {
            Some(tile) => (tile.value, tile.active),
            None => (self.background, false),
        }
    }

    /// The value of a voxel.
    #[must_use]
    pub fn get(&self, ijk: [i32; 3]) -> T {
        self.probe(ijk).0
    }

    /// Whether a voxel is active.
    #[must_use]
    pub fn is_active(&self, ijk: [i32; 3]) -> bool {
        self.probe(ijk).1
    }

    /// The block holding `ijk`, created on demand from what covers it now (a tile or the
    /// background), so creating it never changes a voxel.
    fn block_mut(&mut self, ijk: [i32; 3]) -> &mut LeafBlock<T> {
        let origin = align3(ijk, LEAF_DIM);
        let (fill, active) = match self.tile_at(origin) {
            Some(tile) => (tile.value, tile.active),
            None => (self.background, false),
        };
        self.blocks.entry(origin).or_insert_with(|| {
            let mut block = LeafBlock::new(fill);
            if active {
                block.active = [u64::MAX; 8];
            }
            block
        })
    }

    /// Sets a voxel's value and makes it active.
    pub fn set(&mut self, ijk: [i32; 3], value: T) {
        let i = LeafBlock::<T>::index(ijk[0], ijk[1], ijk[2]);
        self.block_mut(ijk).set(i, value, true);
    }

    /// Sets a voxel's value and active state.
    pub fn set_with_state(&mut self, ijk: [i32; 3], value: T, active: bool) {
        let i = LeafBlock::<T>::index(ijk[0], ijk[1], ijk[2]);
        self.block_mut(ijk).set(i, value, active);
    }

    /// Active voxels stored in leaf blocks, as `(index, value)`, blocks in origin order. Voxels
    /// of active tiles are not listed (a single tile can cover billions); see
    /// [`Grid::tiles`] and [`Grid::active_voxel_count`].
    pub fn active_voxels(&self) -> impl Iterator<Item = ([i32; 3], T)> + '_ {
        self.blocks.iter().flat_map(|(origin, block)| {
            (0..LEAF_VOXELS).filter(move |i| block.is_active(*i)).filter_map(move |i| {
                let local = [(i >> 6) & 7, (i >> 3) & 7, i & 7].map(|v| i32::try_from(v).unwrap_or(0));
                let value = block.get(i)?;
                Some(([origin[0] + local[0], origin[1] + local[1], origin[2] + local[2]], value))
            })
        })
    }

    /// Number of active voxels, counting every voxel of an active tile that no block or smaller
    /// tile hides (the precedence [`Grid::probe`] uses).
    #[must_use]
    pub fn active_voxel_count(&self) -> u64 {
        let in_blocks: u64 = self.blocks.values().map(|b| u64::from(b.active_count())).sum();
        let hiding = Overrides::new(self);
        let in_tiles: u64 = self
            .tiles()
            .filter(|t| t.active)
            .map(|t| {
                let edge = u64::try_from(TILE_EDGE.get(usize::from(t.level)).copied().unwrap_or(0)).unwrap_or(0);
                (edge * edge * edge).saturating_sub(hiding.hidden_voxels(&t))
            })
            .sum();
        in_blocks.saturating_add(in_tiles)
    }

    /// The inclusive index-space bounds of all active voxels (blocks and the parts of active
    /// tiles that no block or smaller tile hides), or `None` when nothing is active.
    #[must_use]
    pub fn active_bounds(&self) -> Option<([i32; 3], [i32; 3])> {
        let mut bounds: Option<([i32; 3], [i32; 3])> = None;
        let mut include = |lo: [i32; 3], hi: [i32; 3]| {
            bounds = Some(match bounds {
                None => (lo, hi),
                Some((a, b)) => ([0, 1, 2].map(|i| a[i].min(lo[i])), [0, 1, 2].map(|i| b[i].max(hi[i]))),
            });
        };
        for (ijk, _) in self.active_voxels() {
            include(ijk, ijk);
        }
        let hiding = Overrides::new(self);
        for tile in self.tiles().filter(|t| t.active) {
            if let Some((lo, hi)) = hiding.visible_bounds(&tile) {
                include(lo, hi);
            }
        }
        bounds
    }

    /// Samples every voxel of the inclusive box `min..=max` into a dense array, x fastest:
    /// the value of `(x, y, z)` is at `(x - min.x) + nx * ((y - min.y) + ny * (z - min.z))`.
    ///
    /// # Errors
    /// [`VdbError::Malformed`] when `max < min` on an axis, [`VdbError::LimitExceeded`] when
    /// the box has more than `max_voxels` voxels.
    pub fn sample_box(&self, min: [i32; 3], max: [i32; 3], max_voxels: u64) -> Result<DenseBox<T>> {
        let mut dims = [0usize; 3];
        for a in 0..3 {
            let extent = i64::from(max[a]) - i64::from(min[a]) + 1;
            if extent <= 0 {
                return Err(VdbError::Malformed("dense box maximum is below its minimum"));
            }
            dims[a] = usize::try_from(extent).map_err(|_| VdbError::LimitExceeded("dense box size"))?;
        }
        let total = (dims[0] as u64).saturating_mul(dims[1] as u64).saturating_mul(dims[2] as u64);
        if total > max_voxels {
            return Err(VdbError::LimitExceeded("dense box voxel count"));
        }
        let count = usize::try_from(total).map_err(|_| VdbError::LimitExceeded("dense box voxel count"))?;
        let mut values = Vec::new();
        values.try_reserve_exact(count).map_err(|_| VdbError::LimitExceeded("dense box allocation"))?;
        for z in min[2]..=max[2] {
            for y in min[1]..=max[1] {
                for x in min[0]..=max[0] {
                    values.push(self.get([x, y, z]));
                }
            }
        }
        Ok(DenseBox { min, dims, values })
    }

    /// Number of leaf blocks (for limits and statistics).
    #[must_use]
    pub fn block_count(&self) -> usize {
        self.blocks.len()
    }
}

/// A dense copy of a box of voxels, x fastest (see [`Grid::sample_box`]).
#[derive(Debug, Clone, PartialEq)]
pub struct DenseBox<T: Value> {
    /// The minimum corner in index space.
    pub min: [i32; 3],
    /// Voxels along x, y and z.
    pub dims: [usize; 3],
    /// `dims[0] * dims[1] * dims[2]` values, x fastest.
    pub values: Vec<T>,
}

impl<T: Value> DenseBox<T> {
    /// The value at an index-space voxel, or `None` outside the box.
    #[must_use]
    pub fn get(&self, ijk: [i32; 3]) -> Option<T> {
        let mut offset = [0usize; 3];
        for a in 0..3 {
            let d = usize::try_from(i64::from(ijk[a]) - i64::from(self.min[a])).ok()?;
            if d >= self.dims[a] {
                return None;
            }
            offset[a] = d;
        }
        self.values.get(offset[0] + self.dims[0] * (offset[1] + self.dims[1] * offset[2])).copied()
    }
}
