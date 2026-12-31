use craft_cms::math::{self, delta_e76, delta_e2000};
use craft_cms::pipeline::{Pipeline, Stage};
use craft_cms::profile::Lut;
use craft_cms::synth::{OUTPUT_A2B_GRID, OUTPUT_B2A_GRID, OUTPUT_GAMUT_DELTA_E, OUTPUT_GAMUT_GRID, cmyk_output_profile};
use craft_cms::{Builtin, Intent, Profile, Transform};

/// Lab (L 0 to 100) as the Lab D50 built-in's channels.
fn to_unit(l: [f32; 3]) -> [f32; 3] {
    [l[0] / 100.0, (l[1] + 128.0) / 255.0, (l[2] + 128.0) / 255.0]
}

fn from_unit(v: [f32; 3]) -> [f32; 3] {
    [v[0] * 100.0, v[1] * 255.0 - 128.0, v[2] * 255.0 - 128.0]
}

/// A press to sample: the Coated FOGRA39 built-in, CMYK to Lab and back.
struct Press {
    forward: Transform,
    perceptual: Transform,
    colorimetric: Transform,
}

impl Press {
    fn new() -> Self {
        let (cmyk, lab) = (Builtin::CoatedFogra39.profile(), Builtin::LabD50.profile());
        Self {
            forward: Transform::new(cmyk, lab, Intent::RelativeColorimetric, false).unwrap(),
            perceptual: Transform::new(lab, cmyk, Intent::Perceptual, false).unwrap(),
            colorimetric: Transform::new(lab, cmyk, Intent::RelativeColorimetric, false).unwrap(),
        }
    }

    fn to_lab(&self, cmyk: [f32; 4]) -> [f32; 3] {
        let mut out = [0.0; 3];
        self.forward.eval(&cmyk, &mut out).unwrap();
        from_unit(out)
    }

    fn separate(t: &Transform, lab: [f32; 3]) -> [f32; 4] {
        let mut out = [0.0; 4];
        t.eval(&to_unit(lab), &mut out).unwrap();
        out
    }

    fn profile(&self, paper: [f64; 3]) -> Result<Profile, craft_cms::CmsError> {
        cmyk_output_profile(
            "Test Press",
            "No copyright",
            paper,
            |c| self.to_lab(c),
            |l| Self::separate(&self.perceptual, l),
            |l| Self::separate(&self.colorimetric, l),
        )
    }
}

const PAPER: [f64; 3] = [0.8912, 0.9256, 0.7602];

fn be(b: &[u8], at: usize) -> usize {
    u32::from_be_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]]) as usize
}

fn clut_data(l: &Lut) -> &[f32] {
    l.stages.iter().find_map(|s| if let Stage::Clut(c) = s { Some(c.data()) } else { None }).unwrap()
}

/// The tables carry every tag ICC.1 requires of an output profile (all three intents and the
/// gamut tag), each on a 4-byte boundary, and read back.
#[test]
fn cmyk_output_profiles_have_the_tags_of_an_output_profile() {
    let bytes = Press::new().profile(PAPER).unwrap().to_bytes();
    assert_eq!(be(&bytes, 0), bytes.len());
    assert_eq!(bytes.len() % 4, 0);
    let tags: Vec<&[u8]> = (0..be(&bytes, 128)).map(|i| &bytes[132 + 12 * i..136 + 12 * i]).collect();
    for want in [b"desc", b"cprt", b"wtpt", b"A2B0", b"A2B1", b"A2B2", b"B2A0", b"B2A1", b"B2A2", b"gamt"] {
        assert!(tags.contains(&&want[..]), "no {}", String::from_utf8_lossy(want));
    }
    for i in 0..tags.len() {
        let (off, size) = (be(&bytes, 132 + 12 * i + 4), be(&bytes, 132 + 12 * i + 8));
        assert_eq!(off % 4, 0, "tag {i} at {off}");
        assert!(off + size <= bytes.len());
    }
    let p = Profile::parse(&bytes).unwrap();
    assert!(p.a2b.iter().all(Option::is_some) && p.b2a.iter().all(Option::is_some), "{p:?}");
    let gamut = p.gamut.as_ref().unwrap();
    assert_eq!((gamut.inputs, gamut.outputs), (3, 1));
    assert_eq!((p.description.as_str(), p.copyright.as_str()), ("Test Press", "No copyright"));
}

/// The bytes decode to what the conversions gave at every node, to 16-bit precision: CMYK to Lab
/// for every intent, the gamut-mapped separation for perceptual and saturation, the colorimetric
/// one for relative colorimetric.
#[test]
fn cmyk_output_profile_bytes_decode_to_the_sampled_conversions() {
    let press = Press::new();
    let p = Profile::parse(&press.profile(PAPER).unwrap().to_bytes()).unwrap();
    let close = |a: &[f32], b: &[f32]| a.iter().zip(b).all(|(x, y)| (x - y).abs() <= 0.6 / 65535.0);
    let unit = |i: usize, n: usize| i as f32 / (n - 1) as f32;
    for l in p.a2b.iter().flatten() {
        let data = clut_data(l);
        for i in 0..OUTPUT_A2B_GRID.pow(4) {
            let cmyk = [3, 2, 1, 0].map(|d| unit(i / OUTPUT_A2B_GRID.pow(d) % OUTPUT_A2B_GRID, OUTPUT_A2B_GRID));
            let want = to_unit(press.to_lab(cmyk)).map(|v| (v.clamp(0.0, 1.0) * 65535.0).round() / 65535.0);
            assert!(close(&data[i * 3..i * 3 + 3], &want), "{cmyk:?}: {:?} vs {want:?}", &data[i * 3..i * 3 + 3]);
        }
    }
    let lab_node = |i: usize| {
        let n = OUTPUT_B2A_GRID;
        from_unit([2, 1, 0].map(|d| unit(i / n.pow(d) % n, n)))
    };
    for (index, t) in [(0, &press.perceptual), (1, &press.colorimetric), (2, &press.perceptual)] {
        let data = clut_data(p.b2a[index].as_ref().unwrap());
        for i in (0..OUTPUT_B2A_GRID.pow(3)).step_by(7) {
            let want = Press::separate(t, lab_node(i)).map(|v| (v.clamp(0.0, 1.0) * 65535.0).round() / 65535.0);
            assert!(close(&data[i * 4..i * 4 + 4], &want), "B2A{index} node {i}: {:?} vs {want:?}", &data[i * 4..i * 4 + 4]);
        }
    }
    // And the profile converts as the press does.
    let through = Transform::new(&p, Builtin::LabD50.profile(), Intent::RelativeColorimetric, false).unwrap();
    for cmyk in [[0.0; 4], [1.0, 0.0, 0.0, 0.0], [0.25, 0.5, 0.75, 0.125], [0.0, 0.0, 0.0, 1.0]] {
        let mut out = [0.0; 3];
        through.eval(&cmyk, &mut out).unwrap();
        let (got, want) = (from_unit(out).map(f64::from), press.to_lab(cmyk).map(f64::from));
        assert!(delta_e76(got, want) < 0.05, "{cmyk:?}: {got:?} vs {want:?}");
    }
}

fn gamut_node(i: usize) -> [f32; 3] {
    let n = OUTPUT_GAMUT_GRID;
    from_unit([2, 1, 0].map(|d| (i / n.pow(d) % n) as f32 / (n - 1) as f32))
}

/// The parsed gamut tag of `p`, evaluated at a Lab color.
fn gamut_flag(p: &Profile) -> impl Fn([f32; 3]) -> f32 {
    let tag = Pipeline::new(3, p.gamut.as_ref().unwrap().stages.clone()).unwrap();
    move |lab| {
        let mut out = [0.0];
        tag.eval(&to_unit(lab), &mut out).unwrap();
        out[0]
    }
}

/// A conversion pair whose round trip shifts L* by `shift` and keeps a* and b*.
fn shifted(shift: f32, ink_offset: f32) -> Profile {
    let to_lab = move |c: [f32; 4]| [(c[0] - ink_offset) * 100.0 + shift, c[1] * 255.0 - 128.0, c[2] * 255.0 - 128.0];
    let inks = move |l: [f32; 3]| [l[0] / 100.0 + ink_offset, (l[1] + 128.0) / 255.0, (l[2] + 128.0) / 255.0, 0.0];
    Profile::parse(&cmyk_output_profile("x", "x", PAPER, to_lab, inks, inks).unwrap().to_bytes()).unwrap()
}

/// A node whose round trip misses by just under the cutoff stays in gamut, and one just over
/// it is out.
#[test]
fn cmyk_output_profile_gamut_tag_cuts_off_at_its_delta_e() {
    let mid_gray = [50.0, -0.5, -0.5];
    let error = |shift: f32| delta_e2000([50.0, -0.5, -0.5], [50.0 + f64::from(shift), -0.5, -0.5]);
    assert!((2.99..OUTPUT_GAMUT_DELTA_E).contains(&error(3.015)), "{}", error(3.015));
    assert_eq!(gamut_flag(&shifted(3.015, 0.0))(mid_gray), 0.0);
    assert!(error(3.1) > OUTPUT_GAMUT_DELTA_E);
    assert_eq!(gamut_flag(&shifted(3.1, 0.0))(mid_gray), 1.0);
    // Just past the cutoff, inside the first 16-bit step above it, the node is still out.
    let mut checked = 0;
    for step in 0..60 {
        let p = shifted(3.0 + step as f32 * 0.001, 0.0);
        let back = colorimetric_round_trip(&p, mid_gray);
        let error = delta_e2000(mid_gray.map(f64::from), back.map(f64::from));
        if error > OUTPUT_GAMUT_DELTA_E && error < OUTPUT_GAMUT_DELTA_E + 0.002 {
            // ICC.1 reads any value above 0 as out of gamut.
            assert!(gamut_flag(&p)(mid_gray) > 0.0, "ΔE {error}");
            checked += 1;
        }
    }
    assert!(checked > 0);
}

/// The gamut tag judges the inks the colorimetric table stores: inks the conversion gives above
/// 100% are stored as 100%, and the color they print then is out of gamut.
#[test]
fn cmyk_output_profile_gamut_tag_judges_the_stored_inks() {
    let p = shifted(0.0, 0.5);
    let flag = gamut_flag(&p);
    assert_eq!(flag([50.0, -0.5, -0.5]), 0.0);
    assert_eq!(flag([100.0, -0.5, -0.5]), 1.0);
}

/// Lab through `p`'s colorimetric tables: B2A1, then A2B1.
fn colorimetric_round_trip(p: &Profile, lab: [f32; 3]) -> [f32; 3] {
    let pipe = |l: &Option<Lut>, inputs: usize| Pipeline::new(inputs, l.as_ref().unwrap().stages.clone()).unwrap();
    let (mut inks, mut back) = ([0.0; 4], [0.0; 3]);
    pipe(&p.b2a[1], 3).eval(&to_unit(lab), &mut inks).unwrap();
    pipe(&p.a2b[1], 4).eval(&inks, &mut back).unwrap();
    from_unit(back)
}

/// The gamut tag holds 0 exactly where a Lab node separates through the profile's colorimetric
/// tables and prints back within the tag's ΔE, and both kinds of node occur.
#[test]
fn cmyk_output_profile_gamut_tag_marks_reproduced_colors() {
    let press = Press::new();
    let p = Profile::parse(&press.profile(PAPER).unwrap().to_bytes()).unwrap();
    let flag = gamut_flag(&p);
    let n = OUTPUT_GAMUT_GRID;
    let (mut inside, mut outside) = (0, 0);
    for i in 0..n.pow(3) {
        let want = gamut_node(i);
        let back = colorimetric_round_trip(&p, want);
        let error = delta_e2000(want.map(f64::from), back.map(f64::from));
        if (error - OUTPUT_GAMUT_DELTA_E).abs() < 0.01 {
            continue;
        }
        let reproduced = error < OUTPUT_GAMUT_DELTA_E;
        // ICC.1 reads any value above 0 as out of gamut.
        assert_eq!(flag(want) == 0.0, reproduced, "{want:?} prints {back:?}: {}", flag(want));
        if reproduced { inside += 1 } else { outside += 1 }
    }
    assert!(inside > 0 && outside > 0, "{inside} in, {outside} out");
    // Colors between nodes that the press reproduces stay in gamut: paper white and light grays
    // lie between the chroma nodes.
    for lab in [[100.0, 0.0, 0.0], [90.0, 0.0, 0.0], [75.0, 2.0, -3.0]] {
        let back = press.to_lab(Press::separate(&press.colorimetric, lab));
        assert!(delta_e2000(lab.map(f64::from), back.map(f64::from)) < 1.0, "{lab:?} prints {back:?}");
        assert_eq!(flag(lab), 0.0, "{lab:?}");
    }
}

/// The media white point is the paper, which ICC-absolute colorimetric reproduces; a paper that
/// ICC fixed point can't store as a positive XYZ is refused, and so is a conversion that gives a
/// value that is not finite.
#[test]
fn cmyk_output_profile_carries_its_paper_as_the_media_white() {
    let p = Profile::parse(&Press::new().profile(PAPER).unwrap().to_bytes()).unwrap();
    assert!(p.white_point.iter().zip(PAPER).all(|(a, b)| (a - b).abs() < 2e-5), "{:?}", p.white_point);
    let lab = Builtin::LabD50.profile();
    let abs = Transform::new(&p, lab, Intent::AbsoluteColorimetric, false).unwrap();
    let mut out = [0.0; 3];
    abs.eval(&[0.0; 4], &mut out).unwrap();
    let paper = math::xyz_to_lab(PAPER, math::D50);
    assert!(delta_e76(from_unit(out).map(f64::from), paper) < 0.5, "{out:?} vs {paper:?}");
    for bad in [[0.0, 1.0, 1.0], [-0.1, 1.0, 1.0], [f64::NAN, 1.0, 1.0], [f64::INFINITY, 1.0, 1.0], [1e-6, 1.0, 1.0], [40000.0, 1.0, 1.0]] {
        assert!(Press::new().profile(bad).is_err(), "{bad:?}");
    }
    let press = Press::new();
    let nan_at_white = |l: [f32; 3]| if l == [100.0, 127.0, 127.0] { [f32::NAN; 4] } else { [0.0; 4] };
    let refused = cmyk_output_profile("x", "x", PAPER, |c| press.to_lab(c), |_| [0.0; 4], nan_at_white);
    assert!(refused.is_err());
    let nan_at_black = |c: [f32; 4]| if c == [1.0; 4] { [f32::NAN; 3] } else { press.to_lab(c) };
    assert!(cmyk_output_profile("x", "x", PAPER, nan_at_black, |_| [0.0; 4], |_| [0.0; 4]).is_err());
    let infinite = |_: [f32; 3]| [f32::INFINITY, 0.0, 0.0, 0.0];
    assert!(cmyk_output_profile("x", "x", PAPER, |c| press.to_lab(c), infinite, |_| [0.0; 4]).is_err());
}

/// Encoding is reproducible, and a parsed profile encodes its gamut tag again.
#[test]
fn cmyk_output_profiles_encode_reproducibly() {
    let press = Press::new();
    let (a, b) = (press.profile(PAPER).unwrap().to_bytes(), press.profile(PAPER).unwrap().to_bytes());
    assert_eq!(a, b);
    let again = Profile::parse(&a).unwrap().with_encoded_bytes();
    assert_eq!(again.gamut, Profile::parse(&a).unwrap().gamut);
    assert_eq!(*again.to_bytes(), *a);
}

/// A gamut tag that doesn't read, or that isn't a 3 → 1 table, is left out; the profile still
/// loads.
#[test]
fn a_malformed_gamut_tag_is_left_out() {
    let bytes = Press::new().profile(PAPER).unwrap().to_bytes();
    let entry = (0..be(&bytes, 128)).map(|i| 132 + 12 * i).find(|e| &bytes[*e..*e + 4] == b"gamt").unwrap();
    let off = be(&bytes, entry + 4);
    let mut unreadable = bytes.to_vec();
    unreadable[off..off + 4].copy_from_slice(b"junk");
    let p = Profile::parse(&unreadable).unwrap();
    assert!(p.gamut.is_none() && p.b2a.iter().all(Option::is_some));
    // A lutAToB table is not a gamut tag type.
    let mut a_to_b = bytes.to_vec();
    a_to_b[off..off + 4].copy_from_slice(b"mAB ");
    assert!(Profile::parse(&a_to_b).unwrap().gamut.is_none());
    // The B2A1 table in the gamut tag's place: 3 → 4 channels.
    let b2a1 = (0..be(&bytes, 128)).map(|i| 132 + 12 * i).find(|e| &bytes[*e..*e + 4] == b"B2A1").unwrap();
    let mut wide = bytes.to_vec();
    wide.copy_within(b2a1 + 4..b2a1 + 12, entry + 4);
    assert!(Profile::parse(&wide).unwrap().gamut.is_none());
}

/// A gamut table that isn't 3 → 1 is not written as a gamut tag.
#[test]
fn a_gamut_table_of_other_dimensions_is_not_written() {
    let mut p = Profile::parse(&Press::new().profile(PAPER).unwrap().to_bytes()).unwrap();
    p.gamut = p.b2a[1].clone();
    let bytes = p.with_encoded_bytes().to_bytes();
    let tags: Vec<&[u8]> = (0..be(&bytes, 128)).map(|i| &bytes[132 + 12 * i..136 + 12 * i]).collect();
    assert!(!tags.contains(&&b"gamt"[..]));
    assert!(tags.contains(&&b"B2A1"[..]));
}
