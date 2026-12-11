//! Files assembled byte by byte from the format description, without this crate's writer, so
//! the reader is checked against the layout itself rather than against its own writer.

use craft_vdb::{GridClass, GridData, Limits, MetaValue, VdbError, WriteOptions, read};

/// Write options from the defaults, changed by `f`.
pub fn options(f: impl FnOnce(&mut WriteOptions)) -> WriteOptions {
    let mut o = WriteOptions::default();
    f(&mut o);
    o
}

/// Reader limits from the defaults, changed by `f`.
pub fn limits(f: impl FnOnce(&mut Limits)) -> Limits {
    let mut l = Limits::default();
    f(&mut l);
    l
}

/// A little-endian byte builder.
#[derive(Default)]
pub struct B(pub Vec<u8>);

impl B {
    pub fn u8(&mut self, v: u8) -> &mut Self {
        self.0.push(v);
        self
    }
    pub fn u32(&mut self, v: u32) -> &mut Self {
        self.0.extend_from_slice(&v.to_le_bytes());
        self
    }
    pub fn i32(&mut self, v: i32) -> &mut Self {
        self.0.extend_from_slice(&v.to_le_bytes());
        self
    }
    pub fn i64(&mut self, v: i64) -> &mut Self {
        self.0.extend_from_slice(&v.to_le_bytes());
        self
    }
    pub fn f32(&mut self, v: f32) -> &mut Self {
        self.0.extend_from_slice(&v.to_le_bytes());
        self
    }
    pub fn f64s(&mut self, v: &[f64]) -> &mut Self {
        for x in v {
            self.0.extend_from_slice(&x.to_le_bytes());
        }
        self
    }
    pub fn str(&mut self, s: &str) -> &mut Self {
        self.u32(s.len() as u32);
        self.0.extend_from_slice(s.as_bytes());
        self
    }
    pub fn mask(&mut self, words: usize, on: &[usize]) -> &mut Self {
        let mut w = vec![0u64; words];
        for &i in on {
            w[i / 64] |= 1 << (i % 64);
        }
        for x in w {
            self.0.extend_from_slice(&x.to_le_bytes());
        }
        self
    }
    pub fn floats(&mut self, values: &[f32]) -> &mut Self {
        for v in values {
            self.f32(*v);
        }
        self
    }
}

/// Header through the UUID, with grid offsets.
pub fn header(version: u32) -> B {
    let mut b = B::default();
    b.i64(0x5644_4220).u32(version).u32(9).u32(1).u8(1);
    b.0.extend_from_slice(b"0123abcd-0000-4000-8000-00000000cafe");
    b
}

/// One grid's body (from the compression flags on), the descriptor written by [`file`].
pub struct GridBody {
    pub name: String,
    pub type_name: String,
    pub bytes: Vec<u8>,
}

/// A complete file: header, the given file metadata bytes, and the grids with correct offsets.
pub fn file(file_meta: &[u8], grids: &[GridBody]) -> Vec<u8> {
    let mut b = header(224);
    b.0.extend_from_slice(file_meta);
    b.i32(grids.len() as i32);
    for g in grids {
        b.str(&g.name).str(&g.type_name).str("");
        let grid_pos = b.0.len() as i64 + 24;
        let end_pos = grid_pos + g.bytes.len() as i64;
        b.i64(grid_pos).i64(grid_pos).i64(end_pos);
        b.0.extend_from_slice(&g.bytes);
    }
    b.0
}

/// A scale-and-translate transform: translation, scale, then the four derived vectors.
pub fn transform(b: &mut B, translation: [f64; 3], scale: f64) {
    b.str("UniformScaleTranslateMap");
    b.f64s(&translation).f64s(&[scale; 3]).f64s(&[scale; 3]).f64s(&[1.0 / scale; 3]).f64s(&[1.0 / (scale * scale); 3]).f64s(&[0.5 / scale; 3]);
}

/// A float grid with one leaf at the origin, every buffer stored in full (no active mask).
/// The leaf has voxel 83 = (1, 2, 3) active with 0.75.
fn single_leaf_full() -> Vec<u8> {
    let mut g = B::default();
    g.u32(0); // no compression
    g.u32(1).str("class").str("string").u32(10);
    g.0.extend_from_slice(b"fog volume");
    transform(&mut g, [1.0, 2.0, 3.0], 0.5);
    g.i32(1).f32(0.0).u32(0).u32(1); // buffer count, background, tiles, children
    g.i32(0).i32(0).i32(0);
    // Upper node: child in slot 0, no active tiles, all 32768 values stored.
    g.mask(512, &[0]).mask(512, &[]).u8(6).floats(&vec![0.0; 32768]);
    // Lower node: child in slot 0.
    g.mask(64, &[0]).mask(64, &[]).u8(6).floats(&vec![0.0; 4096]);
    // Leaf topology: its value mask.
    g.mask(8, &[83]);
    // Leaf buffer: mask again, then all 512 values.
    let mut values = vec![0.0f32; 512];
    values[83] = 0.75;
    g.mask(8, &[83]).u8(6).floats(&values);
    g.0
}

fn file_metadata() -> Vec<u8> {
    let mut m = B::default();
    m.u32(3);
    m.str("creator").str("string").u32(4);
    m.0.extend_from_slice(b"test");
    m.str("flag").str("bool").u32(1).u8(1);
    m.str("blob").str("some_private_type").u32(3);
    m.0.extend_from_slice(&[7, 8, 9]);
    m.0
}

#[test]
fn hand_built_file_reads_header_metadata_transform_and_voxels() {
    let bytes = file(&file_metadata(), &[GridBody { name: "density".into(), type_name: "Tree_float_5_4_3".into(), bytes: single_leaf_full() }]);
    let f = read(&bytes).unwrap();
    assert_eq!(f.header.file_version, 224);
    assert_eq!(f.header.library_version, (9, 1));
    assert!(f.header.has_grid_offsets);
    assert_eq!(f.header.uuid.len(), 36);
    assert_eq!(f.metadata[0], ("creator".to_owned(), MetaValue::String("test".into())));
    assert_eq!(f.metadata[1], ("flag".to_owned(), MetaValue::Bool(true)));
    assert!(matches!(&f.metadata[2].1, MetaValue::Unknown { type_name, bytes } if type_name == "some_private_type" && bytes == &[7, 8, 9]));

    let g = f.float_grid("density").unwrap();
    assert_eq!(g.class, GridClass::FogVolume);
    assert_eq!(g.transform.translation, [1.0, 2.0, 3.0]);
    assert_eq!(g.transform.voxel_size(), [0.5; 3]);
    assert_eq!(g.probe([1, 2, 3]), (0.75, true));
    assert_eq!(g.probe([1, 2, 4]), (0.0, false));
    assert_eq!(g.active_voxels().collect::<Vec<_>>(), vec![([1, 2, 3], 0.75)]);
    // The world position of the voxel follows the transform.
    assert_eq!(g.transform.index_to_world([1.0, 2.0, 3.0]), [1.5, 3.0, 4.5]);
}

/// A leaf stored with the active-mask flag and encoding 4: one stored inactive value, a
/// selection mask choosing the background where set.
pub fn mask_compressed_leaf(chunk_header: Option<i64>, compression: u32) -> Vec<u8> {
    let mut g = B::default();
    g.u32(compression);
    g.u32(0);
    transform(&mut g, [0.0; 3], 1.0);
    g.i32(1).f32(0.5).u32(0).u32(1);
    g.i32(-4096).i32(0).i32(0);
    // Leaf at (-8, 0, 0): upper slot 31*1024 + 0 + 0 (x offset 4088 → slot 31), lower slot
    // 15*256 (x offset 120 → slot 15), leaf voxels 0 and 9 active.
    let upper_slot = 31 * 1024;
    let lower_slot = 15 * 256;
    // Internal nodes: encoding 0, nothing active, so no values stored at all.
    g.mask(512, &[upper_slot]).mask(512, &[]).u8(0);
    if chunk_header.is_some() {
        g.i64(0);
    }
    g.mask(64, &[lower_slot]).mask(64, &[]).u8(0);
    if chunk_header.is_some() {
        g.i64(0);
    }
    g.mask(8, &[0, 9]);
    g.mask(8, &[0, 9]).u8(4).f32(-1.0).mask(8, &[1, 2]);
    if let Some(h) = chunk_header {
        g.i64(h);
    }
    g.floats(&[10.0, 20.0]);
    g.0
}

#[test]
fn active_mask_encoding_rebuilds_inactive_values_from_the_selection_mask() {
    for (chunk, flags) in [(None, 2u32), (Some(-8i64), 2 | 1), (Some(-8i64), 2 | 4)] {
        let bytes =
            file(&[0, 0, 0, 0], &[GridBody { name: "d".into(), type_name: "Tree_float_5_4_3".into(), bytes: mask_compressed_leaf(chunk, flags) }]);
        let f = read(&bytes).unwrap();
        assert!(f.skipped.is_empty(), "{:?}", f.skipped);
        let g = f.float_grid("d").unwrap();
        // Voxel index i in the leaf at (-8, 0, 0): x = -8 + i / 64, y = (i / 8) % 8, z = i % 8.
        assert_eq!(g.probe([-8, 0, 0]), (10.0, true));
        assert_eq!(g.probe([-8, 1, 1]), (20.0, true));
        // Selected inactive voxels hold the background, the others the stored value.
        assert_eq!(g.probe([-8, 0, 1]), (0.5, false));
        assert_eq!(g.probe([-8, 0, 2]), (0.5, false));
        assert_eq!(g.probe([-8, 0, 3]), (-1.0, false));
        // Outside every node: the background.
        assert_eq!(g.probe([100, 100, 100]), (0.5, false));
    }
}

#[test]
fn blosc_chunks_are_reported_unsupported_and_other_grids_still_load() {
    let blosc = mask_compressed_leaf(Some(8), 2 | 4);
    let plain = mask_compressed_leaf(None, 2);
    let bytes = file(
        &[0, 0, 0, 0],
        &[
            GridBody { name: "smoke".into(), type_name: "Tree_float_5_4_3".into(), bytes: blosc },
            GridBody { name: "ids".into(), type_name: "Tree_int32_5_4_3".into(), bytes: vec![1, 2, 3] },
            GridBody { name: "fire".into(), type_name: "Tree_float_5_4_3".into(), bytes: plain },
        ],
    );
    let f = read(&bytes).unwrap();
    assert_eq!(f.grids.len(), 1);
    assert_eq!(f.grids[0].name(), "fire");
    assert_eq!(f.skipped.len(), 2);
    assert_eq!(f.skipped[0].name, "smoke");
    assert!(matches!(f.skipped[0].reason, VdbError::Unsupported(_)));
    assert_eq!(f.skipped[1].type_name, "Tree_int32_5_4_3");
}

#[test]
fn rotated_transforms_are_unsupported_but_axis_aligned_affine_maps_read() {
    let mut matrix = [0f64; 16];
    matrix[0] = 2.0;
    matrix[5] = 2.0;
    matrix[10] = 2.0;
    matrix[15] = 1.0;
    matrix[12] = 5.0;
    let build = |m: &[f64; 16]| {
        let mut g = B::default();
        g.u32(0).u32(0).str("AffineMap").f64s(m);
        g.i32(1).f32(0.0).u32(0).u32(0);
        file(&[0, 0, 0, 0], &[GridBody { name: "d".into(), type_name: "Tree_float_5_4_3".into(), bytes: g.0 }])
    };
    let f = read(&build(&matrix)).unwrap();
    let GridData::Float(g) = &f.grids[0] else { panic!("float grid expected") };
    assert_eq!(g.transform.scale, [2.0; 3]);
    assert_eq!(g.transform.translation, [5.0, 0.0, 0.0]);

    matrix[1] = 0.5;
    let f = read(&build(&matrix)).unwrap();
    assert!(f.grids.is_empty());
    assert!(matches!(f.skipped[0].reason, VdbError::Unsupported(_)));
}

#[test]
fn root_tiles_and_internal_tiles_are_kept() {
    let mut g = B::default();
    g.u32(2).u32(0);
    transform(&mut g, [0.0; 3], 1.0);
    // One active root tile at (4096, 0, 0) with 3.0, one child at the origin.
    g.i32(1).f32(0.0).u32(1).u32(1);
    g.i32(4096).i32(0).i32(0).f32(3.0).u8(1);
    g.i32(0).i32(0).i32(0);
    // Upper node: an active 128³ tile in slot 1 (z offset 128) with value 2.0, no children.
    g.mask(512, &[]).mask(512, &[1]).u8(0).f32(2.0);
    let bytes = file(&[0, 0, 0, 0], &[GridBody { name: "t".into(), type_name: "Tree_float_5_4_3".into(), bytes: g.0 }]);
    let f = read(&bytes).unwrap();
    let g = f.float_grid("t").unwrap();
    assert_eq!(g.probe([4096 + 17, 5, 4000]), (3.0, true));
    assert_eq!(g.probe([0, 127, 128]), (2.0, true));
    assert_eq!(g.probe([0, 0, 127]), (0.0, false));
    assert_eq!(g.active_voxel_count(), 4096u64.pow(3) + 128u64.pow(3));
}

#[test]
fn old_file_versions_are_refused_as_unsupported() {
    let mut b = header(221);
    b.u32(0).i32(0);
    assert!(matches!(read(&b.0), Err(VdbError::Unsupported(_))));
}

/// A half-float grid, zipped with the active-mask flag: one leaf at the origin with voxel 0
/// active (10.0). The internal nodes store no values, so their buffers have no chunk at all,
/// not even a chunk header; the leaf's two bytes follow a header marking them uncompressed.
fn half_leaf() -> Vec<u8> {
    let mut g = B::default();
    g.u32(1 | 2).u32(0);
    transform(&mut g, [0.0; 3], 1.0);
    g.i32(1).f32(0.0).u32(0).u32(1);
    g.i32(0).i32(0).i32(0);
    g.mask(512, &[0]).mask(512, &[]).u8(0);
    g.mask(64, &[0]).mask(64, &[]).u8(0);
    g.mask(8, &[0]);
    g.mask(8, &[0]).u8(0).i64(-2);
    g.0.extend_from_slice(&0x4900u16.to_le_bytes());
    g.0
}

#[test]
fn empty_half_float_buffers_have_no_chunk() {
    let bytes = file(&[0, 0, 0, 0], &[GridBody { name: "d".into(), type_name: "Tree_float_5_4_3_HalfFloat".into(), bytes: half_leaf() }]);
    let f = read(&bytes).unwrap();
    assert!(f.skipped.is_empty(), "{:?}", f.skipped);
    let g = f.float_grid("d").unwrap();
    assert_eq!(g.probe([0, 0, 0]), (10.0, true));
    assert_eq!(g.probe([0, 0, 1]), (0.0, false));
    assert_eq!(g.active_voxel_count(), 1);
}
