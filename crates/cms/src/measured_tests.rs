use super::*;
use sha2::{Digest, Sha256};

fn hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

/// The data files ship exactly as Fogra publishes them in
/// https://fogra.org/fileadmin/files/7_downloads/Charakterisierungsdaten/F51-52.zip.
#[test]
fn characterization_data_is_the_published_files() {
    let want = [
        ("FOGRA51", "ad472a1c0bdafd558597ff93eeda5175805086565af814cb6346e910e2f25aa5", 57_111),
        ("FOGRA52", "be4f0732328ed62ade63ec7f317d3b9e9dad6bbe2430fefddaf0f901d5ba13d6", 56_781),
    ];
    for (c, (reference, sha, len)) in CONDITIONS.iter().zip(want) {
        assert_eq!(c.reference, reference);
        assert_eq!((c.data.len(), hex(c.data).as_str()), (len, sha), "{reference}");
    }
    assert_eq!(condition(FOGRA51_CMYK).map(|c| c.reference), Some("FOGRA51"));
    assert_eq!(condition(FOGRA52_CMYK).map(|c| c.reference), Some("FOGRA52"));
    assert!(condition(crate::press_generic::GENERIC_CMYK).is_none());
}

#[test]
fn the_data_parses_into_its_patches() {
    for c in &CONDITIONS {
        let patches = parse(c.data).unwrap();
        assert_eq!(patches.len(), 1617, "{}", c.reference);
        assert_eq!(patches[0].cmyk, [0.0; 4]);
    }
    let p = parse(CONDITIONS[0].data).unwrap();
    assert_eq!(p[0].lab, Lab::new(95.0, 1.5, -6.0));
    assert_eq!(p[1].cmyk, [0.0, 0.1, 0.0, 0.0]);
    assert_eq!(p[1].lab, Lab::new(90.08, 8.15, -7.42));
}

#[test]
fn malformed_data_is_refused() {
    let file = |format: &str, rows: &str| format!("ISO28178\nBEGIN_DATA_FORMAT\n{format}\nEND_DATA_FORMAT\nBEGIN_DATA\n{rows}\nEND_DATA\n");
    let fields = "SAMPLE_ID CMYK_C CMYK_M CMYK_Y CMYK_K LAB_L LAB_A LAB_B";
    let good = file(fields, "1 0 0 0 0 95 1 -6\n2 100 0 0 0 55 -37 -50");
    assert_eq!(parse(good.as_bytes()).map(|p| p.len()), Some(2));
    // Lines may end with CR LF or CR alone.
    assert_eq!(parse(good.replace('\n', "\r\n").as_bytes()), parse(good.as_bytes()));
    assert_eq!(parse(good.replace('\n', "\r").as_bytes()), parse(good.as_bytes()));
    for commented in [
        good.replace("BEGIN_DATA\n", "BEGIN_DATA # patches\n"),
        good.replace("BEGIN_DATA_FORMAT\n", "BEGIN_DATA_FORMAT # fields\n"),
        good.replace("END_DATA_FORMAT\n", "END_DATA_FORMAT # fields end\n"),
        good.replace("END_DATA\n", "END_DATA # patches end\n"),
        good.replace("BEGIN_DATA\n", "BEGIN_DATA\n  # a comment with an unmatched \"\n"),
        good.replace("95 1 -6\n", "95 1 -6# paper\n"),
        good.replace(fields, &format!("{fields} # columns")),
    ] {
        assert_eq!(parse(commented.as_bytes()), parse(good.as_bytes()), "{commented}");
    }
    for bad in [
        file("SAMPLE_ID CMYK_C CMYK_M CMYK_Y LAB_L LAB_A LAB_B", "1 0 0 0 95 1 -6"),
        file(fields, "1 0 0 0 0 95 1"),
        file(fields, "1 0 0 0 0 95 NaN -6"),
        file(fields, "1 0 0 0 0 95 x -6"),
        file(fields, "1 0 0 0 101 95 1 -6"),
        file(fields, "1 -1 0 0 0 95 1 -6"),
        file(fields, ""),
        "BEGIN_DATA\n1 0 0 0 0 95 1 -6\nEND_DATA\n".into(),
    ] {
        assert_eq!(parse(bad.as_bytes()), None, "{bad}");
    }
    assert_eq!(parse(&[0xff, 0xfe, 0x00]), None);
    // A quoted value is one field, and every row holds one value per field.
    let named = "SAMPLE_ID SAMPLE_NAME CMYK_C CMYK_M CMYK_Y CMYK_K LAB_L LAB_A LAB_B";
    let quoted = file(named, "1 \"paper white\" 0 0 0 0 95 1 -6\n2 \"cyan\" 100 0 0 0 55 -37 -50");
    assert_eq!(parse(quoted.as_bytes()).map(|p| p.len()), Some(2));
    assert_eq!(parse(quoted.as_bytes()).map(|p| p[1].cmyk), Some([1.0, 0.0, 0.0, 0.0]));
    let with_hash = quoted.replace("paper white", "patch #1").replace("95 1 -6\n", "95 1 -6 # paper\n");
    assert_eq!(parse(with_hash.as_bytes()), parse(quoted.as_bytes()));
    assert_eq!(fields_of(without_comment("\"patch #1\" # comment")), Some(vec!["\"patch #1\""]));
    for bad in
        [file(named, "1 \"paper white 0 0 0 0 95 1 -6"), file(&format!("{fields} EXTRA"), "1 0 0 0 0 95 1 -6"), file(fields, "1 0 0 0 0 95 1 -6 7")]
    {
        assert_eq!(parse(bad.as_bytes()), None, "{bad}");
    }
    // The rows end with END_DATA, and a NUMBER_OF_SETS in the header counts them.
    let rows = "1 0 0 0 0 95 1 -6\n2 100 0 0 0 55 -37 -50";
    let header = |sets: &str| format!("ISO28178\nBEGIN_DATA_FORMAT\n{fields}\nEND_DATA_FORMAT\n{sets}\nBEGIN_DATA\n{rows}\n");
    assert_eq!(parse(header("NUMBER_OF_SETS\t2").as_bytes()), None, "no END_DATA");
    for (sets, len) in [
        ("NUMBER_OF_SETS\t2", Some(2)),
        ("NUMBER_OF_SETS\t2 # patches", Some(2)),
        ("NUMBER_OF_SETS\t\"2\"# patches", Some(2)),
        ("NUMBER_OF_SETS\t3", None),
        ("NUMBER_OF_SETS\t1", None),
        ("NUMBER_OF_SETS\tx", None),
        ("NUMBER_OF_SETS\t\"2", None),
        ("NUMBER_OF_SETS\t2 2", None),
        ("NUMBER_OF_SETS", None),
    ] {
        assert_eq!(parse(format!("{}END_DATA\n", header(sets)).as_bytes()).map(|p| p.len()), len, "{sets}");
    }
}

/// A CMYK or Lab field named twice makes the file ambiguous.
#[test]
fn a_repeated_field_is_refused() {
    let file = |format: &str, rows: &str| format!("ISO28178\nBEGIN_DATA_FORMAT\n{format}\nEND_DATA_FORMAT\nBEGIN_DATA\n{rows}\nEND_DATA\n");
    for field in ["CMYK_C", "CMYK_K", "LAB_L", "LAB_B"] {
        let format = format!("SAMPLE_ID CMYK_C CMYK_M CMYK_Y CMYK_K LAB_L LAB_A LAB_B {field}");
        assert_eq!(parse(file(&format, "1 0 0 0 0 95 1 -6 50").as_bytes()), None, "{field}");
    }
}

/// A NUMBER_OF_FIELDS in the header counts the fields of the format block.
#[test]
fn number_of_fields_counts_the_format_block() {
    let file = |count: &str| {
        format!(
            "ISO28178\n{count}\nBEGIN_DATA_FORMAT\nSAMPLE_ID CMYK_C CMYK_M CMYK_Y CMYK_K LAB_L LAB_A LAB_B\nEND_DATA_FORMAT\nBEGIN_DATA\n1 0 0 0 0 95 1 -6\nEND_DATA\n"
        )
    };
    for (count, len) in [
        ("", Some(1)),
        ("NUMBER_OF_FIELDS\t8", Some(1)),
        ("NUMBER_OF_FIELDS\t\"8\" # fields", Some(1)),
        ("NUMBER_OF_FIELDS\t7", None),
        ("NUMBER_OF_FIELDS\t9", None),
        ("NUMBER_OF_FIELDS\tx", None),
        ("NUMBER_OF_FIELDS\t\"8", None),
        ("NUMBER_OF_FIELDS\t8\"", None),
        ("NUMBER_OF_FIELDS\t8 9", None),
        ("NUMBER_OF_FIELDS", None),
    ] {
        assert_eq!(parse(file(count).as_bytes()).map(|p| p.len()), len, "{count}");
    }
}

/// A closing quote ends a value only where white space or the end of the line follows it.
#[test]
fn a_quote_must_be_followed_by_white_space() {
    assert_eq!(fields_of("\"a\" b"), Some(vec!["\"a\"", "b"]));
    assert_eq!(fields_of("\"a\"\tb"), Some(vec!["\"a\"", "b"]));
    assert_eq!(fields_of("\"a\""), Some(vec!["\"a\""]));
    assert_eq!(fields_of("\"a\"b c"), None);
    let file = |rows: &str| {
        format!(
            "ISO28178\nBEGIN_DATA_FORMAT\nSAMPLE_ID SAMPLE_NAME CMYK_C CMYK_M CMYK_Y CMYK_K LAB_L LAB_A LAB_B\nEND_DATA_FORMAT\nBEGIN_DATA\n{rows}\nEND_DATA\n"
        )
    };
    assert_eq!(parse(file("1 \"paper\" 0 0 0 0 95 1 -6").as_bytes()).map(|p| p.len()), Some(1));
    assert_eq!(parse(file("1 \"paper\"0 0 0 0 95 1 -6 7").as_bytes()), None);
}

/// A paper measured as black has no XYZ to make the other patches relative to.
#[test]
fn a_paper_without_light_is_refused() {
    let c = &CONDITIONS[0];
    let mut patches = parse(c.data).unwrap();
    for p in patches.iter_mut().filter(|p| p.cmyk == [0.0; 4]) {
        p.lab = Lab::new(0.0, 0.0, 0.0);
    }
    assert!(fit(c, &patches, SMOOTHING).is_none());
}

/// A measured Lab value too large to convert gives no model rather than one without its
/// correction.
#[test]
fn a_lab_value_too_large_to_convert_is_refused() {
    let c = &CONDITIONS[0];
    let mut patches = parse(c.data).unwrap();
    let mixed = patches.iter_mut().find(|p| p.cmyk.iter().filter(|v| **v > 0.0).count() == 2).unwrap();
    mixed.lab = Lab::new(1e20, 0.0, 0.0);
    assert!(fit(c, &patches, SMOOTHING).is_none());
}

/// ΔE2000 between each measured patch and the model's absolute Lab for its inks: (mean, max).
fn accuracy(g: &GenericCmyk, patches: &[Patch]) -> (f32, f32) {
    let errors: Vec<f32> = patches.iter().map(|p| g.to_lab_abs(p.cmyk).delta_e2000(p.lab)).collect();
    (errors.iter().sum::<f32>() / errors.len() as f32, errors.iter().copied().fold(0.0, f32::max))
}

#[test]
fn the_working_spaces_reproduce_the_measured_patches() {
    for c in &CONDITIONS {
        let patches = parse(c.data).unwrap();
        let start = std::time::Instant::now();
        let g = model(c).unwrap();
        let took = start.elapsed();
        let (mean, max) = accuracy(&g, &patches);
        println!("{}: computed in {took:?}, mean ΔE2000 {mean:.3}, max {max:.3}", c.reference);
        assert!(mean < 0.1 && max < 0.6, "{}: mean {mean}, max {max}", c.reference);
        assert_eq!(g.name(), c.name);
        // The paper is the measured blank patch.
        assert!(g.to_lab_abs([0.0; 4]).delta_e2000(patches[0].lab) < 0.05);
    }
}

/// A model fitted without every fourth patch (the paper and the solids and overprints stay in)
/// predicts the patches it left out. The data repeats some builds, and every row of a build is
/// on the side of the build's first row, so the fit never sees a left-out build.
#[test]
fn the_fit_predicts_patches_it_left_out() {
    for c in &CONDITIONS {
        let patches = parse(c.data).unwrap();
        let corner = |p: &Patch| p.cmyk.iter().all(|v| *v == 0.0 || *v == 1.0);
        let first = |p: &Patch| patches.iter().position(|q| q.cmyk == p.cmyk).unwrap_or(0);
        let (kept, left): (Vec<&Patch>, Vec<_>) = patches.iter().partition(|p| first(p) % 4 != 3 || corner(p));
        assert!(!left.is_empty(), "{}: nothing left out", c.reference);
        assert!(left.iter().all(|l| kept.iter().all(|k| k.cmyk != l.cmyk)), "{}", c.reference);
        let kept: Vec<Patch> = kept.into_iter().copied().collect();
        let left: Vec<Patch> = left.into_iter().copied().collect();
        let g = fit(c, &kept, SMOOTHING).unwrap();
        let (mean, max) = accuracy(&g, &left);
        println!("{}: {} patches left out, mean ΔE2000 {mean:.3}, max {max:.3}", c.reference, left.len());
        assert!(mean < 0.3 && max < 2.5, "{}: mean {mean}, max {max}", c.reference);
    }
}

/// More of any ink makes a build lighter by less than 0.3 L*, also where the data has few patches
/// (black above 60%, and builds over the ink limit).
#[test]
fn more_ink_lightens_a_build_by_less_than_0_3_l() {
    let steps: Vec<f32> = (0..=20).map(|i| i as f32 / 20.0).collect();
    let coarse = [0.0, 0.25, 0.5, 0.75, 1.0];
    for c in &CONDITIONS {
        let g = model(c).unwrap();
        let mut worst = 0f32;
        for ink in 0..4 {
            for a in coarse {
                for b in coarse {
                    for d in coarse {
                        let mut others = [a, b, d].into_iter();
                        let mut build = [0f32; 4];
                        for (i, slot) in build.iter_mut().enumerate() {
                            if i != ink {
                                *slot = others.next().unwrap();
                            }
                        }
                        let mut last = f32::INFINITY;
                        for &v in &steps {
                            build[ink] = v;
                            let l = g.to_lab_rel(build).l;
                            worst = worst.max(l - last);
                            last = l;
                        }
                    }
                }
            }
        }
        println!("{}: largest L* rise with more ink {worst:.3}", c.reference);
        assert!(worst < 0.3, "{}: {worst}", c.reference);
    }
}
