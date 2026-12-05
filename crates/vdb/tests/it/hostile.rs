//! Damaged, truncated and oversized input is refused with an error, never a panic.

use craft_vdb::{Compression, Limits, VdbError, WriteOptions, is_vdb, read, read_with_limits, write_float_grid};

use crate::fixtures::{B, GridBody, file, header, limits, mask_compressed_leaf, options, transform};
use crate::roundtrip::sample_grid;

fn small_file() -> Vec<u8> {
    let mut g = craft_vdb::FloatGrid::new("d", 0.0);
    g.set([1, 2, 3], 1.0);
    g.set([-9, 0, 4000], 2.0);
    g.set_with_state([1, 2, 4], 3.0, false);
    g.set_tile(1, [16, 0, 0], 4.0, true).unwrap();
    write_float_grid(&g, &options(|o| o.compression = Compression::Zip)).unwrap()
}

fn tight_limits() -> Limits {
    limits(|l| {
        l.max_voxels = 1 << 16;
        l.max_decompressed_bytes = 8 << 20;
        l.max_internal_nodes = 64;
        l.max_tiles = 1 << 16;
        l.max_metadata_value_bytes = 1 << 16;
    })
}

#[test]
fn every_truncation_is_an_error() {
    let bytes = small_file();
    assert!(read(&bytes).is_ok());
    for len in 0..bytes.len() {
        assert!(read(&bytes[..len]).is_err(), "prefix of {len} bytes was accepted");
    }
}

#[test]
fn non_vdb_input_is_refused() {
    assert_eq!(read(&[]), Err(VdbError::NotVdb));
    assert_eq!(read(b"VDB but not really"), Err(VdbError::NotVdb));
    assert!(!is_vdb(b"\x89PNG\r\n\x1a\n"));
    assert!(is_vdb(&small_file()));
}

/// xorshift64*, so the sweep is the same on every run.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

#[test]
fn random_mutations_never_panic() {
    let base = small_file();
    let limits = tight_limits();
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    for _ in 0..3000 {
        let mut bytes = base.clone();
        for _ in 0..1 + rng.below(4) {
            let i = rng.below(bytes.len());
            bytes[i] = rng.next() as u8;
        }
        if rng.below(4) == 0 {
            let cut = rng.below(bytes.len());
            bytes.truncate(cut);
        }
        let _ = read_with_limits(&bytes, &limits);
    }
}

#[test]
fn random_bytes_after_a_valid_header_never_panic() {
    let limits = tight_limits();
    let mut rng = Rng(0x0123_4567_89ab_cdef);
    for _ in 0..2000 {
        let mut bytes = header(224).0;
        let n = rng.below(512);
        for _ in 0..n {
            // Mostly small numbers, so counts and lengths are sometimes plausible.
            let b = if rng.below(3) == 0 { rng.next() as u8 } else { rng.below(3) as u8 };
            bytes.push(b);
        }
        let _ = read_with_limits(&bytes, &limits);
    }
}

#[test]
fn oversized_counts_are_refused_before_allocating() {
    // Grid count.
    let mut b = header(224);
    b.u32(0).i32(i32::MAX);
    assert_eq!(read(&b.0), Err(VdbError::LimitExceeded("grid count")));
    // Negative grid count.
    let mut b = header(224);
    b.u32(0).i32(-1);
    assert!(matches!(read(&b.0), Err(VdbError::Malformed(_))));
    // Metadata entry count.
    let mut b = header(224);
    b.u32(u32::MAX);
    assert_eq!(read(&b.0), Err(VdbError::LimitExceeded("metadata entries")));
    // String length.
    let mut b = header(224);
    b.u32(1).u32(u32::MAX);
    assert_eq!(read(&b.0), Err(VdbError::LimitExceeded("string length")));
    // Metadata value size beyond the data.
    let mut b = header(224);
    b.u32(1).str("x").str("string").u32(1 << 20);
    assert!(matches!(read(&b.0), Err(VdbError::Truncated { .. })));
}

#[test]
fn root_counts_beyond_the_data_are_truncation() {
    let mut g = B::default();
    g.u32(0).u32(0);
    transform(&mut g, [0.0; 3], 1.0);
    g.i32(1).f32(0.0).u32(u32::MAX).u32(u32::MAX);
    let bytes = file(&[0, 0, 0, 0], &[GridBody { name: "d".into(), type_name: "Tree_float_5_4_3".into(), bytes: g.0 }]);
    assert!(matches!(read(&bytes), Err(VdbError::Truncated { .. })));
}

#[test]
fn misaligned_root_children_and_bad_offsets_are_malformed() {
    let mut g = B::default();
    g.u32(0).u32(0);
    transform(&mut g, [0.0; 3], 1.0);
    g.i32(1).f32(0.0).u32(0).u32(1).i32(5).i32(0).i32(0);
    let bytes = file(&[0, 0, 0, 0], &[GridBody { name: "d".into(), type_name: "Tree_float_5_4_3".into(), bytes: g.0 }]);
    assert!(matches!(read(&bytes), Err(VdbError::Malformed(_))));

    let mut bytes = small_file();
    // The grid's end offset is the last of the three offsets after the first descriptor;
    // point it past the end of the file.
    let len = bytes.len();
    let end_at = find_end_offset(&bytes, len as i64).expect("end offset present");
    bytes[end_at..end_at + 8].copy_from_slice(&(len as i64 + 1).to_le_bytes());
    assert!(matches!(read(&bytes), Err(VdbError::Malformed(_))));
}

/// Position of the `i64` that equals `value` (the single grid's end offset).
fn find_end_offset(bytes: &[u8], value: i64) -> Option<usize> {
    let needle = value.to_le_bytes();
    bytes.windows(8).position(|w| w == needle)
}

#[test]
fn zero_scale_transforms_are_malformed() {
    let mut g = B::default();
    g.u32(0).u32(0).str("ScaleMap").f64s(&[0.0; 15]);
    g.i32(1).f32(0.0).u32(0).u32(0);
    let bytes = file(&[0, 0, 0, 0], &[GridBody { name: "d".into(), type_name: "Tree_float_5_4_3".into(), bytes: g.0 }]);
    assert!(matches!(read(&bytes), Err(VdbError::Malformed(_))));
}

#[test]
fn voxel_and_node_limits_apply() {
    let bytes = write_float_grid(&sample_grid(), &WriteOptions::default()).unwrap();
    assert_eq!(read_with_limits(&bytes, &limits(|l| l.max_voxels = 512)), Err(VdbError::LimitExceeded("voxel count")));
    assert_eq!(read_with_limits(&bytes, &limits(|l| l.max_internal_nodes = 1)), Err(VdbError::LimitExceeded("internal node count")));
    assert_eq!(read_with_limits(&bytes, &limits(|l| l.max_decompressed_bytes = 16)), Err(VdbError::LimitExceeded("decompressed bytes")));
}

#[test]
fn writer_refuses_what_it_cannot_store() {
    let mut g = craft_vdb::FloatGrid::new("a\u{1e}b", 0.0);
    assert!(matches!(write_float_grid(&g, &WriteOptions::default()), Err(VdbError::Encode(_))));
    g.name = "ok".into();
    g.transform.scale = [0.0, 1.0, 1.0];
    assert!(matches!(write_float_grid(&g, &WriteOptions::default()), Err(VdbError::Encode(_))));
    g.transform.scale = [1.0; 3];
    assert!(matches!(write_float_grid(&g, &options(|o| o.uuid = Some("short".into()))), Err(VdbError::Encode(_))));
}

/// One parent grid (one leaf block, 512 voxels) and `copies` instance grids of it, each body
/// only a compression word, empty metadata and a transform.
fn instanced(copies: usize) -> Vec<u8> {
    let mut b = header(224);
    b.u32(0).i32(i32::try_from(copies + 1).unwrap());
    let grid = |b: &mut B, name: &str, parent: &str, body: &[u8]| {
        b.str(name).str("Tree_float_5_4_3").str(parent);
        let pos = b.0.len() as i64 + 24;
        b.i64(pos).i64(pos).i64(pos + body.len() as i64);
        b.0.extend_from_slice(body);
    };
    grid(&mut b, "parent", "", &mask_compressed_leaf(None, 2));
    let mut instance = B::default();
    instance.u32(2).u32(0);
    transform(&mut instance, [0.0; 3], 1.0);
    for i in 0..copies {
        grid(&mut b, &format!("copy{i}"), "parent", &instance.0);
    }
    b.0
}

#[test]
fn instance_grids_count_their_copies_against_the_limits() {
    let four_blocks = limits(|l| l.max_voxels = 4 * 512);
    let f = read_with_limits(&instanced(3), &four_blocks).unwrap();
    assert_eq!(f.grids.len(), 4);
    assert_eq!(read_with_limits(&instanced(8), &four_blocks), Err(VdbError::LimitExceeded("voxel count")));
}
