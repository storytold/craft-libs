//! Grids written by this crate read back unchanged.

use crate::fixtures::options;
use craft_vdb::{
    Compression, FloatGrid, GridClass, GridData, GridRef, MetaValue, Transform, Vec3Grid, WriteOptions, f16_to_f32, f32_to_f16, read, read_header,
    round_to_half, write, write_float_grid,
};

/// A grid that exercises every writer path: blocks on both sides of zero and across upper
/// node boundaries, inactive voxels equal to the background, to minus the background, to one
/// other value and to several values, and tiles at all three levels.
pub fn sample_grid() -> FloatGrid {
    let mut g = FloatGrid::new("density", 0.25);
    g.class = GridClass::FogVolume;
    g.transform = Transform { scale: [0.1, 0.1, 0.1], translation: [-1.0, 2.0, 0.5] };
    g.metadata = vec![("source".into(), MetaValue::String("unit test".into())), ("steps".into(), MetaValue::Int32(12))];
    for (i, p) in [[0, 0, 0], [7, 7, 7], [-1, -1, -1], [-5000, 30, 4100], [4095, 4096, -4097], [130, -9, 64]].iter().enumerate() {
        g.set(*p, i as f32 + 0.5);
    }
    // One inactive voxel with minus the background in an otherwise background block.
    g.set([20, 20, 20], 1.0);
    g.set_with_state([21, 20, 20], -0.25, false);
    // One inactive non-background value shared by all inactive voxels of a block.
    for x in 40..48 {
        for y in 40..48 {
            for z in 40..48 {
                g.set_with_state([x, y, z], 9.0, (x + y + z) % 5 == 0);
            }
        }
    }
    // Mixed inactive values.
    g.set([60, 60, 60], 2.0);
    g.set_with_state([61, 60, 60], 3.0, false);
    g.set_with_state([62, 60, 60], 4.0, false);
    // Tiles: 8³ active, 128³ inactive non-background, 4096³ active far away.
    g.set_tile(1, [8, 0, 0], 5.0, true).unwrap();
    g.set_tile(2, [256, 0, 0], -3.0, false).unwrap();
    g.set_tile(3, [-8192, 8192, 0], 1.5, true).unwrap();
    g
}

fn only_float(bytes: &[u8]) -> FloatGrid {
    let f = read(bytes).unwrap();
    assert!(f.skipped.is_empty(), "{:?}", f.skipped);
    match f.grids.into_iter().next() {
        Some(GridData::Float(g)) => g,
        other => panic!("expected one float grid, got {other:?}"),
    }
}

#[test]
fn float_grid_round_trips_uncompressed_and_zipped() {
    let g = sample_grid();
    for compression in [Compression::None, Compression::Zip] {
        let back = only_float(&write_float_grid(&g, &options(|o| o.compression = compression)).unwrap());
        assert_eq!(back, g, "{compression:?}");
    }
}

#[test]
fn zip_makes_sparse_grids_smaller() {
    let g = sample_grid();
    let raw = write_float_grid(&g, &options(|o| o.compression = Compression::None)).unwrap();
    let zipped = write_float_grid(&g, &options(|o| o.compression = Compression::Zip)).unwrap();
    assert!(zipped.len() < raw.len());
}

#[test]
fn half_float_grids_round_trip_to_half_precision() {
    let g = sample_grid();
    let half = options(|o| {
        o.compression = Compression::None;
        o.half = true;
    });
    let full = options(|o| o.compression = Compression::None);
    let bytes = write_float_grid(&g, &half).unwrap();
    let back = only_float(&bytes);
    assert!(back.saved_as_half);
    assert_eq!(back.background, round_to_half(g.background));
    for (ijk, v) in g.active_voxels() {
        assert_eq!(back.probe(ijk), (round_to_half(v), true), "{ijk:?}");
    }
    // Half storage is smaller than full storage of the same grid.
    assert!(bytes.len() < write_float_grid(&g, &full).unwrap().len());
}

#[test]
fn vector_grids_and_duplicate_names_round_trip() {
    let mut v = Vec3Grid::new("vel", [0.0; 3]);
    v.set([1, 2, 3], [1.0, -2.0, 3.5]);
    v.set([-100, 0, 9], [0.0, 0.0, -1.0]);
    v.metadata = vec![("vector_type".into(), MetaValue::String("contravariant relative".into()))];
    let a = FloatGrid::new("density", 0.0);
    let mut b = FloatGrid::new("density", 0.0);
    b.set([0, 0, 0], 1.0);
    let bytes = write(&[GridRef::Float(&a), GridRef::Vec3(&v), GridRef::Float(&b)], &WriteOptions::default()).unwrap();
    let f = read(&bytes).unwrap();
    assert_eq!(f.grids.len(), 3);
    assert_eq!(f.grids[0], GridData::Float(a));
    assert_eq!(f.grids[1], GridData::Vec3(v));
    assert_eq!(f.grids[2], GridData::Float(b));
    assert_eq!(f.grids[2].name(), "density");
}

#[test]
fn writing_is_deterministic_and_the_uuid_is_well_formed() {
    let g = sample_grid();
    let a = write_float_grid(&g, &WriteOptions::default()).unwrap();
    let b = write_float_grid(&g, &WriteOptions::default()).unwrap();
    assert_eq!(a, b);
    let h = read_header(&a).unwrap();
    assert_eq!(h.file_version, 224);
    assert!(h.has_grid_offsets);
    let parts: Vec<_> = h.uuid.split('-').map(str::len).collect();
    assert_eq!(parts, [8, 4, 4, 4, 12]);
    // Different content, different UUID.
    let mut other = g.clone();
    other.set([0, 0, 0], 99.0);
    assert_ne!(read_header(&write_float_grid(&other, &WriteOptions::default()).unwrap()).unwrap().uuid, h.uuid);
}

#[test]
fn file_metadata_round_trips() {
    let o = options(|o| {
        o.metadata = vec![
            ("creator".into(), MetaValue::String("craft-vdb test".into())),
            ("frame".into(), MetaValue::Int64(-3)),
            ("bounds".into(), MetaValue::Vec3d([1.0, 2.0, 3.0])),
            ("tint".into(), MetaValue::Vec3s([0.5, 0.25, 1.0])),
            ("on".into(), MetaValue::Bool(true)),
            ("scale".into(), MetaValue::Double(2.5)),
            ("gain".into(), MetaValue::Float(0.5)),
            ("cell".into(), MetaValue::Vec3i([-1, 0, 1])),
        ];
    });
    let f = read(&write(&[], &o).unwrap()).unwrap();
    assert_eq!(f.metadata, o.metadata);
}

#[test]
fn dense_sampling_and_voxel_iteration_agree() {
    let g = sample_grid();
    let dense = g.sample_box([-2, -2, -2], [9, 9, 9], 1 << 20).unwrap();
    assert_eq!(dense.dims, [12, 12, 12]);
    for z in -2..=9 {
        for y in -2..=9 {
            for x in -2..=9 {
                assert_eq!(dense.get([x, y, z]), Some(g.get([x, y, z])));
            }
        }
    }
    assert_eq!(dense.get([10, 0, 0]), None);
    // A tile shows through where no block covers it.
    assert_eq!(dense.get([9, 1, 1]), Some(5.0));
    assert!(g.sample_box([0, 0, 0], [1000, 1000, 1000], 1 << 20).is_err());
    assert!(g.active_voxels().all(|(ijk, v)| g.probe(ijk) == (v, true)));
}

#[test]
fn setting_a_voxel_inside_a_tile_keeps_the_rest_of_the_tile() {
    let mut g = FloatGrid::new("d", 0.0);
    g.set_tile(2, [0, 0, 0], 4.0, true).unwrap();
    g.set([3, 3, 3], 1.0);
    assert_eq!(g.probe([3, 3, 4]), (4.0, true));
    assert_eq!(g.probe([100, 3, 4]), (4.0, true));
    let back = only_float(&write_float_grid(&g, &WriteOptions::default()).unwrap());
    for p in [[3, 3, 3], [3, 3, 4], [100, 3, 4], [127, 127, 127], [128, 0, 0]] {
        assert_eq!(back.probe(p), g.probe(p), "{p:?}");
    }
}

#[test]
fn half_conversion_is_exact_for_every_half_value() {
    for h in 0..=u16::MAX {
        let f = f16_to_f32(h);
        if f.is_nan() {
            assert!(f16_to_f32(f32_to_f16(f)).is_nan());
        } else {
            assert_eq!(f32_to_f16(f), h, "{h:#06x}");
        }
    }
    assert_eq!(f32_to_f16(1.0), 0x3c00);
    assert_eq!(f32_to_f16(65520.0), 0x7c00);
    assert_eq!(f32_to_f16(1e-9), 0);
    // Ties go to even: halfway between 1.0 and the next half rounds down to 1.0.
    assert_eq!(f32_to_f16(1.0 + 1.0 / 2048.0), 0x3c00);
    assert_eq!(f32_to_f16(1.0 + 3.0 / 2048.0), 0x3c02);
}
