#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
//! OpenVDB sparse volumes (`.vdb`), read and written from the format's public description
//! (the OpenVDB documentation and Museth, "VDB: High-Resolution Sparse Volumes with Dynamic
//! Topology", ACM TOG 32(3), 2013) and the bytes of files written in code. No OpenVDB code is
//! used or copied.
//!
//! **Reading** ([`read`], [`read_with_limits`]): file versions 222 to 224 (OpenVDB 3 onwards),
//! scalar `float` grids and `vec3s` vector grids of the standard 5-4-3 tree (an upper internal
//! node of 32³ slots, a lower one of 16³, leaf blocks of 8³ voxels), stored uncompressed or
//! with zip (zlib), as full or half floats, with every per-node inactive-value encoding;
//! instanced grids; scale-and-translate transforms. Grids of other value types or tree layouts,
//! Blosc-compressed chunks and rotated, sheared or perspective (frustum) transforms are reported
//! in [`VdbFile::skipped`] as [`VdbError::Unsupported`], and the other grids still load.
//!
//! **Writing** ([`write`], [`write_float_grid`]): file version 224 with grid offsets, zip or
//! no compression, full or half floats, active-mask compression of inactive values, leaf
//! blocks and tiles at every level.
//!
//! **Hostile input**: every count, length and offset is checked against the data left and
//! against [`Limits`] (grids, metadata, voxels, internal nodes, tiles, inflated bytes) before
//! anything is allocated; zlib chunks may not inflate past the size their node needs. The tree
//! depth is fixed by the type name, so nothing recurses on input.
//!
//! **Model**: a [`Grid`] holds [`LeafBlock`]s keyed by origin, [`Tile`]s for larger constant
//! regions, a background value and a [`Transform`]. [`Grid::active_voxels`] iterates the active
//! voxels of the blocks, [`Grid::sample_box`] copies a box into a dense array.

mod bytes;
mod codec;
mod grid;
mod read;
mod value;
mod write;

pub use grid::{DenseBox, Grid, GridClass, LEAF_DIM, LEAF_VOXELS, LeafBlock, MetaValue, Metadata, TILE_EDGE, Tile, Transform};
pub use read::{FILE_VERSION, Limits, MIN_FILE_VERSION, SkippedGrid, VdbFile, is_vdb, read, read_header, read_with_limits};
pub use value::{Value, f16_to_f32, f32_to_f16, round_to_half};
pub use write::{Compression, GridRef, WRITER_LIBRARY_VERSION, WriteOptions, write, write_float_grid};

/// A scalar grid (density, temperature, a level set).
pub type FloatGrid = Grid<f32>;
/// A vector grid (velocity).
pub type Vec3Grid = Grid<[f32; 3]>;

/// Why a file could not be read or written.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum VdbError {
    /// The data does not start with the `.vdb` magic number.
    #[error("not an OpenVDB file")]
    NotVdb,
    /// The data ends before a structure it declares.
    #[error("OpenVDB: truncated at byte {offset}")]
    Truncated {
        /// Where the missing structure starts.
        offset: usize,
    },
    /// A structure is inconsistent.
    #[error("OpenVDB: {0}")]
    Malformed(&'static str),
    /// A zlib chunk failed to inflate or inflated to the wrong size.
    #[error("OpenVDB: zip chunk: {0}")]
    Decompress(String),
    /// Something this crate does not read (see the crate documentation).
    #[error("unsupported OpenVDB: {0}")]
    Unsupported(String),
    /// The file asks for more than [`Limits`] allow.
    #[error("OpenVDB exceeds a limit: {0}")]
    LimitExceeded(&'static str),
    /// The grids handed to the writer cannot be stored.
    #[error("OpenVDB: cannot write: {0}")]
    Encode(String),
}

/// Result of this crate's functions.
pub type Result<T> = std::result::Result<T, VdbError>;

/// The file header.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Header {
    /// File format version (222 to 224 are read; 224 is written).
    pub file_version: u32,
    /// Major and minor version of the library that wrote the file.
    pub library_version: (u32, u32),
    /// Whether grid descriptors carry byte offsets (seekable files); without them grids are
    /// read in sequence and an unsupported grid ends the read.
    pub has_grid_offsets: bool,
    /// The file's 36-character UUID text.
    pub uuid: String,
}

/// A grid read from a file.
#[derive(Debug, Clone, PartialEq)]
pub enum GridData {
    /// A `float` grid.
    Float(FloatGrid),
    /// A `vec3s` grid.
    Vec3(Vec3Grid),
}

impl GridData {
    /// The grid's name.
    #[must_use]
    pub fn name(&self) -> &str {
        match self {
            Self::Float(g) => &g.name,
            Self::Vec3(g) => &g.name,
        }
    }
}

impl VdbFile {
    /// The first grid with this name.
    #[must_use]
    pub fn grid(&self, name: &str) -> Option<&GridData> {
        self.grids.iter().find(|g| g.name() == name)
    }

    /// The first scalar grid with this name.
    #[must_use]
    pub fn float_grid(&self, name: &str) -> Option<&FloatGrid> {
        self.grids.iter().find_map(|g| match g {
            GridData::Float(f) if f.name == name => Some(f),
            _ => None,
        })
    }
}
