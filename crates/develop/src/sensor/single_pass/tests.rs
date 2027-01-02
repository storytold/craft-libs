use super::*;
use crate::raster::Rgb32f;
use crate::sensor::{BlackLevel, ColorData, Method, OpcodeLists, RawFormat, Rect, demosaic};
use craft_raw::Orientation;
use craft_raw::opcodes::Opcode;

const GAINS: [f32; 3] = [2.1, 1.0, 1.6];

/// A 12-bit Bayer raw with masked borders, an odd active-area origin, a black level per site and clipped samples.
fn raw(pattern: &str) -> RawImage {
    let (w, h) = (53, 149);
    let mut seed = 1u32;
    let data = (0..w * h)
        .map(|_| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 20) as u16
        })
        .collect();
    RawImage {
        format: RawFormat::Dng,
        width: w,
        height: h,
        cpp: 1,
        data: RawData::U16(data),
        cfa: Cfa::bayer(pattern),
        bits: 12,
        black: BlackLevel { repeat_rows: 2, repeat_cols: 2, values: vec![250.0, 260.0, 255.0, 270.0], ..Default::default() },
        white: vec![4000.0],
        active_area: Rect::new(3, 5, 47, 141),
        crop: Rect::new(1, 2, 44, 137),
        orientation: Orientation::Normal,
        color: ColorData::default(),
        wb_multipliers: None,
        linearized: true,
        pixel_aspect: 1.0,
        lens_metadata: Default::default(),
        opcodes: OpcodeLists::default(),
        linearization_table: None,
        camera: Default::default(),
        cinema: Default::default(),
        level_sources: Default::default(),
        notices: Default::default(),
    }
}

fn gain() -> Opcode {
    Opcode::FixVignetteRadial { k: [0.3, 0.0, 0.0, 0.0, 0.0], center: [0.5, 0.5] }
}

/// The same pixels one stage at a time, each over the whole image.
fn stages(raw: &RawImage) -> Rgb32f {
    let mut n = raw.normalized().unwrap();
    let cfa = n.cfa.clone().unwrap();
    for (i, v) in n.data.iter_mut().enumerate() {
        *v = (*v * GAINS[cfa.color_at(i % n.width, i / n.width) as usize]).clamp(-1.0, 1.0);
    }
    raw.finish_demosaiced(demosaic(&n, Method::Malvar))
}

fn assert_same(what: &str, raw: &RawImage) {
    let fast = develop_single_pass(raw, GAINS, |rgb| rgb).unwrap().unwrap_or_else(|| panic!("{what}: not developed"));
    let plain = stages(raw);
    assert_eq!((fast.width, fast.height), (plain.width, plain.height), "{what}");
    for (i, (a, b)) in fast.data.iter().zip(&plain.data).enumerate() {
        assert_eq!(a, b, "{what}: pixel ({}, {})", i % fast.width, i / fast.width);
    }
}

#[test]
fn one_pass_gives_the_pixels_of_the_separate_stages() {
    for pattern in ["RGGB", "BGGR", "GRBG", "GBRG"] {
        assert_same(pattern, &raw(pattern));
    }
    let with = |edit: &dyn Fn(&mut RawImage)| {
        let mut r = raw("GRBG");
        edit(&mut r);
        r
    };
    assert_same("whole frame", &with(&|r| (r.active_area, r.crop) = (Rect::new(0, 0, 53, 149), Rect::new(0, 0, 53, 149))));
    for crop in [Rect::new(0, 0, 1, 1), Rect::new(1, 140, 2, 1), Rect::new(45, 31, 2, 2), Rect::new(0, 0, 0, 0)] {
        assert_same(&format!("crop {crop:?}"), &with(&|r| r.crop = crop));
    }
    assert_same("smallest", &with(&|r| (r.active_area, r.crop) = (Rect::new(2, 3, 4, 4), Rect::new(0, 0, 4, 4))));
    assert_same("more bits than the file says", &with(&|r| r.bits = 8));
    assert_same(
        "three-column black pattern",
        &with(&|r| (r.black.repeat_rows, r.black.repeat_cols, r.black.values) = (1, 3, vec![200.0, 260.0, 240.0])),
    );
    assert_same("black deltas", &with(&|r| (r.black.delta_h, r.black.delta_v) = (vec![3.0; 47], (0..141).map(|y| y as f32).collect())));
    assert_same("float samples", &with(&|r| r.data = RawData::F32((0..53 * 149).map(|i| (i * 37 % 4096) as f32 + 0.5).collect())));
    let lists = [
        ("deferred linearization", OpcodeLists::default(), Some((0..4096).map(|c: u16| c / 2 + 1000).collect::<Vec<u16>>())),
        ("OpcodeList1", OpcodeLists { list1: vec![gain()], ..Default::default() }, None),
        ("OpcodeList2", OpcodeLists { list2: vec![gain()], ..Default::default() }, None),
    ];
    for (what, opcodes, table) in lists {
        let r = with(&|r| {
            r.linearized = table.is_none();
            (r.opcodes, r.linearization_table) = (opcodes.clone(), table.clone());
        });
        assert_same(what, &r);
    }
}

#[test]
fn what_one_pass_cannot_develop_is_left_to_the_caller() {
    let refused = |what: &str, gains: [f32; 3], edit: &dyn Fn(&mut RawImage)| {
        let mut r = raw("RGGB");
        edit(&mut r);
        assert!(develop_single_pass(&r, gains, |rgb| rgb).unwrap().is_none(), "{what}");
    };
    refused("X-Trans", GAINS, &|r| r.cfa = Some(Cfa::xtrans()));
    refused("adjacent greens", GAINS, &|r| r.cfa.as_mut().unwrap().pattern = vec![0, 1, 2, 1]);
    refused("monochrome", GAINS, &|r| r.cfa = None);
    refused("tiny", GAINS, &|r| (r.active_area, r.crop) = (Rect::new(0, 0, 3, 9), Rect::new(0, 0, 3, 9)));
    refused("OpcodeList3", GAINS, &|r| r.opcodes.list3 = vec![gain()]);
    refused("tall pixels", GAINS, &|r| r.pixel_aspect = 2.0);
    for bad in [0.0, -1.0, f32::NAN, f32::INFINITY] {
        refused("gains", [1.0, bad, 1.0], &|_| {});
    }
    let mut short = raw("RGGB");
    short.data = RawData::U16(vec![0; 10]);
    assert!(develop_single_pass(&short, GAINS, |rgb| rgb).is_err());
}

/// A file's own numbers can be anything: none panics, gives a value that isn't finite or allocates a table of its size.
#[test]
fn hostile_levels_and_samples_stay_finite() {
    let mut r = raw("RGGB");
    (r.black.repeat_rows, r.black.repeat_cols, r.bits) = (1 << 20, 1 << 20, u32::MAX);
    assert!(develop_single_pass(&r, GAINS, |rgb| rgb).unwrap().is_some());
    r = raw("RGGB");
    r.opcodes.list2 = vec![gain()];
    let mut mosaic = Mosaic::new(&r, GAINS, r.cfa.as_ref().unwrap()).unwrap();
    let Source::Normalized(n) = &mut mosaic.source else { panic!("expected the opcode path") };
    n.data[0] = f32::NAN;
    let mut row = vec![1.0; n.width];
    mosaic.row(0, &mut row);
    assert_eq!(row[0], 0.0);
    let extremes = [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, f32::MAX, f32::MIN, 0.0];
    r = raw("RGGB");
    r.data = RawData::F32(extremes.into_iter().cycle().take(53 * 149).collect());
    let out = develop_single_pass(&r, [f32::MAX, 1.0, f32::MIN_POSITIVE], |rgb| rgb).unwrap().unwrap();
    assert!(out.data.iter().flatten().all(|v| v.is_finite()));
}

#[test]
fn strip_size_bounds_short_wide_crops_before_multiplying() {
    let width = 134_217_728;
    assert_eq!(strip_size(width, 1), Some((1, width)));
    assert_eq!(strip_size(usize::MAX, 1), Some((1, usize::MAX)));
    assert_eq!(strip_size(usize::MAX, 2), None);
    assert_eq!(strip_size(9, STRIP + 1), Some((STRIP, 9 * STRIP)));
}
