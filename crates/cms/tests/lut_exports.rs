//! Independent layout expectations, not snapshots of a proprietary exporter.

use craft_cms::lut_export::{Metadata, write_3dl, write_csp};
use craft_cms::lutfile::{LutFile, ThreeDlScale, parse_3dl, parse_3dl_with_scale, write_cube};
use craft_cms::pipeline::Pipeline;
use craft_cms::write_v2::{RgbDeviceLink, rgb_device_link};
use craft_cms::{Clut, ColorSpace, Intent, Profile, ProfileClass};

fn metadata() -> Metadata<'static> {
    Metadata { creator: "PhotoCraft", description: "clut-test", copyright: "" }
}

fn invert(size: usize) -> LutFile {
    LutFile::from_fn("clut-test", size, |rgb| rgb.map(|v| 1.0 - v)).unwrap()
}

fn icc_table(lut: &LutFile) -> Clut {
    let n = lut.size;
    let mut data = Vec::new();
    for r in 0..n {
        for g in 0..n {
            for b in 0..n {
                let at = ((b * n + g) * n + r) * 3;
                data.extend_from_slice(&lut.data[at..at + 3]);
            }
        }
    }
    Clut::new(vec![n; 3], 3, data).unwrap()
}

fn params(table: &Clut) -> RgbDeviceLink<'_> {
    RgbDeviceLink { table, description: "clut-test", copyright: "", date: [2026, 12, 14, 1, 2, 3] }
}

#[test]
fn three_dl_shaper_quantization_and_blue_fastest_order() {
    for (size, shaper) in [(7, "0 171 341 512 682 853 1023"), (9, "0 128 256 384 512 639 767 895 1023")] {
        let lut = invert(size);
        let text = write_3dl(&lut, &metadata()).unwrap();
        let lines: Vec<_> = text.lines().collect();
        assert_eq!(&lines[..4], &["#Created by: PhotoCraft", "#Description: clut-test", shaper, "4095 4095 4095"]);
        if size == 7 {
            assert_eq!(lines[4], "4095 4095 3413");
        }
        assert_eq!(lines.len(), 3 + size.pow(3));
        assert!(text.ends_with('\n'));
        assert!(!text.contains('\r'));
        let back = parse_3dl(&text).unwrap();
        assert_eq!(back.size, size);
        for (a, b) in back.data.iter().zip(&lut.data) {
            assert!((a - b).abs() <= 1.0 / 4095.0);
        }
    }
}

#[test]
fn one_code_3dl_exports_keep_their_depth_in_the_picker_reader() {
    for size in [2, 3, 7, 9] {
        let lut = LutFile::from_fn("dark", size, |rgb| rgb.map(|v| v / 4095.0)).unwrap();
        let text = write_3dl(&lut, &metadata()).unwrap();
        let loaded = craft_cms::lutfile::parse("dark.3dl", text.as_bytes()).unwrap();
        assert_eq!(loaded.size, size);
        for (&actual, &original) in loaded.data.iter().zip(&lut.data) {
            let expected = (original * 4095.0).round() / 4095.0;
            assert_eq!(actual, expected, "grid {size}");
        }
    }
}

#[test]
fn legacy_zero_and_one_3dl_nodes_remain_normalized() {
    let text = "# legacy table\n0 1023\n0 0 0\n0 0 1\n0 1 0\n0 1 1\n1 0 0\n1 0 1\n1 1 0\n1 1 1\n";
    assert_eq!(parse_3dl(text).unwrap().data, LutFile::identity(2).unwrap().data);
}

#[test]
fn three_dl_low_amplitude_uses_existing_standard_twelve_bit_policy() {
    // The Integer policy would infer 8 bits here; Standard explicitly retains the 12-bit floor.
    // No parser change is needed to distinguish this export from a legacy low-depth file.
    let lut = LutFile::from_fn("small", 7, |rgb| rgb.map(|v| v / 32.0)).unwrap();
    let text = write_3dl(&lut, &metadata()).unwrap();
    let back = parse_3dl_with_scale(&text, ThreeDlScale::Standard).unwrap();
    for (a, b) in back.data.iter().zip(&lut.data) {
        assert!((a - b).abs() <= 1.0 / 4095.0);
    }
    let inferred = parse_3dl_with_scale(&text, ThreeDlScale::Integer).unwrap();
    assert!(inferred.data.iter().zip(&lut.data).any(|(a, b)| (a - b).abs() > 0.1));
}

#[test]
fn three_dl_three_point_exports_declare_the_shaper_and_round_trip_without_it_too() {
    for lut in [LutFile::identity(3).unwrap(), invert(3)] {
        let text = write_3dl(&lut, &metadata()).unwrap();
        assert!(text.contains("3DMESH\nMesh 1 12\n0 512 1023\n"));
        let with_shaper = parse_3dl(&text).unwrap();
        let without_shaper = parse_3dl(&text.replacen("0 512 1023\n", "", 1)).unwrap();
        assert_eq!(with_shaper.size, 3);
        assert_eq!(without_shaper.size, 3);
        assert_eq!(with_shaper.data, without_shaper.data);
        for (actual, expected) in with_shaper.data.iter().zip(&lut.data) {
            assert!((actual - expected).abs() <= 1.0 / 4095.0);
        }
    }
    // A node-only headerless 3-point table must still keep its first numeric triple.
    let text = write_3dl(&LutFile::identity(3).unwrap(), &metadata()).unwrap();
    let node_only = text.replace("3DMESH\nMesh 1 12\n0 512 1023\n", "");
    assert_eq!(parse_3dl(&node_only).unwrap().size, 3);
}

#[test]
fn csp_has_identity_pre_luts_and_matches_cube_rows() {
    let lut = invert(7);
    let text = write_csp(&lut, &metadata()).unwrap();
    let (header, rows) = text.split_once("\n7 7 7\n").unwrap();
    assert_eq!(
        header,
        "CSPLUTV100\n3D\n\nBEGIN METADATA\n#Created by: PhotoCraft\nTITLE \"clut-test\"\nEND METADATA\n\n2\n0.0 1.0\n0.0 1.0\n2\n0.0 1.0\n0.0 1.0\n2\n0.0 1.0\n0.0 1.0\n"
    );
    let cube = write_cube(&lut);
    let cube_rows: Vec<_> = cube.lines().skip(2).collect();
    assert_eq!(rows.lines().collect::<Vec<_>>(), cube_rows);
    assert_eq!(rows.lines().nth(1), Some("0.833333 1.000000 1.000000"));
    assert!(text.ends_with('\n'));
    assert!(!text.contains('\r'));
}

#[test]
fn text_metadata_is_caller_owned_and_cannot_inject_lines() {
    let lut = invert(2);
    let meta = Metadata { copyright: "(C) Copyright 2026 Example", description: "a \"title\"", ..metadata() };
    let three_dl = write_3dl(&lut, &meta).unwrap();
    assert!(three_dl.contains("#Copyright: (C) Copyright 2026 Example\n"));
    let csp = write_csp(&lut, &meta).unwrap();
    assert!(csp.contains("TITLE \"a 'title'\"\n"));
    assert!(csp.contains("#Copyright: (C) Copyright 2026 Example\n"));
    for value in ["bad\nrow", "bad\rrow", "bad\0row", &"x".repeat(1025)] {
        for meta in
            [Metadata { creator: value, ..metadata() }, Metadata { description: value, ..metadata() }, Metadata { copyright: value, ..metadata() }]
        {
            assert!(write_3dl(&lut, &meta).is_err());
            assert!(write_csp(&lut, &meta).is_err());
        }
    }
}

fn u32_at(bytes: &[u8], at: usize) -> usize {
    u32::from_be_bytes(bytes[at..at + 4].try_into().unwrap()) as usize
}

fn tags(bytes: &[u8]) -> Vec<(&[u8], &[u8])> {
    (0..u32_at(bytes, 128))
        .map(|i| {
            let at = 132 + 12 * i;
            let offset = u32_at(bytes, at + 4);
            let len = u32_at(bytes, at + 8);
            assert!(offset.is_multiple_of(4));
            (&bytes[at..at + 4], &bytes[offset..offset + len])
        })
        .collect()
}

#[test]
fn device_link_writes_deterministic_utc_default_and_valid_override() {
    let table = icc_table(&invert(2));
    let mut params = RgbDeviceLink::new(&table, "clut-test");
    let bytes = rgb_device_link(&params).unwrap();
    assert_eq!(&bytes[24..36], &[7, 178, 0, 1, 0, 1, 0, 0, 0, 0, 0, 0]); // 1970-01-01 UTC
    params.date = [2024, 2, 29, 23, 59, 59];
    let bytes = rgb_device_link(&params).unwrap();
    assert_eq!(&bytes[24..36], &[7, 232, 0, 2, 0, 29, 0, 23, 0, 59, 0, 59]);
}

#[test]
fn device_link_rejects_invalid_utc_overrides() {
    let table = icc_table(&invert(2));
    let mut params = RgbDeviceLink::new(&table, "clut-test");
    for date in [
        [0; 6],
        [0, 1, 1, 0, 0, 0],
        [2024, 0, 1, 0, 0, 0],
        [2024, 13, 1, 0, 0, 0],
        [2024, 1, 0, 0, 0, 0],
        [2024, 4, 31, 0, 0, 0],
        [2023, 2, 29, 0, 0, 0],
        [2024, 1, 1, 24, 0, 0],
        [2024, 1, 1, 0, 60, 0],
        [2024, 1, 1, 0, 0, 60],
    ] {
        params.date = date;
        assert!(rgb_device_link(&params).is_err(), "{date:?}");
    }
}

#[test]
fn device_link_has_v21_rgb_header_and_measured_tag_types() {
    let table = icc_table(&invert(7));
    for copyright in ["", "(C) Copyright 2026 Example"] {
        let params = RgbDeviceLink { copyright, ..params(&table) };
        let bytes = rgb_device_link(&params).unwrap();
        assert_eq!(u32_at(&bytes, 0), bytes.len());
        assert_eq!(&bytes[4..24], b"Crft\x02\x10\0\0linkRGB RGB ");
        assert_eq!(&bytes[36..40], b"acsp");
        assert_eq!(u32_at(&bytes, 64), 1);
        assert_eq!(&bytes[80..84], b"Crft");
        let tags = tags(&bytes);
        let signatures: Vec<_> = tags.iter().map(|(sig, _)| *sig).collect();
        assert_eq!(signatures, [b"desc", b"cprt", b"pseq", b"A2B0"]);
        assert_eq!(&tags[1].1[..8], b"text\0\0\0\0");
        let mut copyright_text = copyright.as_bytes().to_vec();
        copyright_text.push(0);
        assert_eq!(&tags[1].1[8..], copyright_text, "the required tag keeps the caller's exact text, including empty");
        assert_eq!(&tags[0].1[..4], b"desc");
        assert_eq!(tags[tags.len() - 2].1, b"pseq\0\0\0\0\0\0\0\0");
        let lut = tags.last().unwrap().1;
        assert_eq!(&lut[..12], b"mft2\0\0\0\0\x03\x03\x07\0");
        assert_eq!(&lut[48..52], &[0, 2, 0, 2]);
        assert_eq!(&lut[52..64], &[0, 0, 255, 255, 0, 0, 255, 255, 0, 0, 255, 255]);
        assert_eq!(bytes, rgb_device_link(&params).unwrap());
        let profile = Profile::parse(&bytes).unwrap();
        assert_eq!(profile.version, (2, 0x10));
        assert_eq!(profile.class, ProfileClass::DeviceLink);
        assert_eq!(profile.color_space, ColorSpace::Rgb);
        assert_eq!(profile.rendering_intent, Intent::RelativeColorimetric);
        assert_eq!(profile.description, "clut-test");
        assert_eq!(profile.copyright, copyright);
    }
}

#[test]
fn device_link_round_trip_keeps_asymmetric_channels_and_interpolation() {
    let lut = LutFile::from_fn("asymmetric", 7, |[r, g, b]| [g * 0.75 + b * 0.25, b * 0.5 + r * 0.5, r * 0.25 + g * 0.75]).unwrap();
    let table = icc_table(&lut);
    let bytes = rgb_device_link(&params(&table)).unwrap();
    let profile = Profile::parse(&bytes).unwrap();
    let pipeline = Pipeline::new(3, profile.a2b[0].as_ref().unwrap().stages.clone()).unwrap();
    for input in [[0.0; 3], [1.0; 3], [0.13, 0.57, 0.91], [0.93, 0.07, 0.31]] {
        let [r, g, b] = input;
        let expected = [g * 0.75 + b * 0.25, b * 0.5 + r * 0.5, r * 0.25 + g * 0.75];
        let mut output = [0.0; 3];
        pipeline.eval(&input, &mut output).unwrap();
        for (a, b) in output.into_iter().zip(expected) {
            assert!((a - b).abs() <= 1.0 / 65535.0, "{input:?}: {output:?} != {expected:?}");
        }
    }
}

#[test]
fn exports_reject_hostile_tables_and_metadata() {
    for value in [f32::NAN, f32::INFINITY, -0.01, 1.01] {
        let mut lut = invert(2);
        lut.data[0] = value;
        assert!(write_3dl(&lut, &metadata()).is_err());
        assert!(write_csp(&lut, &metadata()).is_err());
        let table = icc_table(&lut);
        assert!(rgb_device_link(&params(&table)).is_err());
    }
    for size in [0, 1, 130, usize::MAX] {
        let lut = LutFile { size, ..invert(2) };
        assert!(write_3dl(&lut, &metadata()).is_err());
        assert!(write_csp(&lut, &metadata()).is_err());
    }
    let mut lut = invert(2);
    lut.data.pop();
    assert!(write_3dl(&lut, &metadata()).is_err());
    assert!(write_csp(&lut, &metadata()).is_err());
    let lut = LutFile { domain_max: [2.0; 3], ..invert(2) };
    assert!(write_3dl(&lut, &metadata()).is_err());
    assert!(write_csp(&lut, &metadata()).is_err());
    for (grid, outputs, count) in [(vec![2, 2, 3], 3, 36), (vec![2, 2], 3, 12), (vec![2; 3], 4, 32)] {
        let table = Clut::new(grid, outputs, vec![0.0; count]).unwrap();
        assert!(rgb_device_link(&params(&table)).is_err());
    }
    let table = icc_table(&invert(2));
    for value in ["bad\0text", "non-ascii é", &"x".repeat(1025)] {
        assert!(rgb_device_link(&RgbDeviceLink { description: value, ..params(&table) }).is_err());
        assert!(rgb_device_link(&RgbDeviceLink { copyright: value, ..params(&table) }).is_err());
    }
}
