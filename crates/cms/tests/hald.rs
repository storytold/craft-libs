use craft_cms::Lut3d;
use craft_cms::hald::{LEVELS, Sample, chart_side, identity_chart, read_chart};
use craft_cms::lutfile::{LutFile, parse_cube, write_cube};

/// The samples of FFmpeg 6.1's `haldclutsrc=level=2` in order, each divided by 85.
const FFMPEG_LEVEL_2: &str = "000100200300010110210310020120220320030130230330001101201301011111211311021121221321031131231331\
                              002102202302012112212312022122222322032132232332003103203303013113213313023123223323033133233333";

/// `chart` with `grade` applied to each pixel.
fn graded(chart: &[f32], grade: impl Fn([f32; 3]) -> [f32; 3]) -> Vec<f32> {
    chart.as_chunks::<3>().0.iter().flat_map(|&c| grade(c)).collect()
}

/// `lut` as the table that the crate's evaluator samples.
fn table(lut: &LutFile) -> Lut3d {
    let (n, rows) = (lut.size, lut.data.as_chunks::<3>().0);
    let at = |v: f32| (v * (n - 1) as f32).round() as usize;
    Lut3d::from_fn(n, |[r, g, b]| rows[at(r) + n * (at(g) + n * at(b))]).unwrap()
}

fn assert_close(a: [f32; 3], b: [f32; 3], tolerance: f32) {
    assert!(a.iter().zip(b).all(|(a, b)| (a - b).abs() <= tolerance), "{a:?} {b:?}");
}

#[test]
fn the_pixels_are_in_the_order_of_ffmpeg() {
    let ffmpeg: Vec<u8> = FFMPEG_LEVEL_2.bytes().map(|digit| (digit - b'0') * 85).collect();
    assert_eq!(identity_chart::<u8>(2).unwrap(), ffmpeg);
}

#[test]
fn an_untouched_chart_gives_the_identity_at_every_depth() {
    fn worst_error<S: Sample>(level: usize) -> f32 {
        let side = chart_side(level).unwrap();
        let lut = read_chart("Look", side, side, &identity_chart::<S>(level).unwrap()).unwrap();
        assert_eq!((lut.title.as_str(), lut.size), ("Look", level * level));
        lut.data.iter().zip(LutFile::identity(level * level).unwrap().data).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max)
    }
    for level in [2, 3, 8, 11] {
        // Half a code value, and the rounding of an `f32`.
        assert!(worst_error::<u8>(level) <= 1.0 / 510.0 + f32::EPSILON, "{level}");
        assert!(worst_error::<u16>(level) <= 1.0 / 131070.0 + f32::EPSILON, "{level}");
        assert_eq!(worst_error::<f32>(level), 0.0, "{level}");
    }
}

#[test]
fn a_grade_made_on_the_chart_applies_to_other_colours() {
    let grade = |[r, g, b]: [f32; 3]| [b * 0.5, g * 0.5 + 0.25, r];
    let lut = read_chart("Swap", 64, 64, &graded(&identity_chart(4).unwrap(), grade)).unwrap();
    let from_cube = parse_cube(&write_cube(&lut)).unwrap();
    for colour in [[0.0; 3], [1.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [0.13, 0.48, 0.91], [0.77, 0.02, 0.35]] {
        assert_close(table(&lut).sample(colour), grade(colour), 1e-5);
        assert_close(table(&from_cube).sample(colour), grade(colour), 1e-5);
    }
}

#[test]
fn float_samples_are_clamped_and_must_be_numbers() {
    let mut chart = identity_chart::<f32>(2).unwrap();
    (chart[0], chart[1]) = (-0.5, 1.5);
    assert_eq!(read_chart("", 8, 8, &chart).unwrap().data[..3], [0.0, 1.0, 0.0]);
    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        chart[100] = bad;
        assert!(read_chart("", 8, 8, &chart).is_err(), "{bad}");
    }
}

#[test]
fn what_is_not_a_chart_is_refused() {
    let chart = identity_chart::<u8>(2).unwrap();
    for (width, height) in [(0, 0), (1, 1), (8, 9), (9, 8), (64, 1), (1728, 1728), (1920, 1080), (usize::MAX, usize::MAX)] {
        assert!(read_chart("", width, height, &chart).is_err(), "{width} x {height}");
    }
    for samples in [&chart[..0], &chart[..191], &[&chart[..], &[0]].concat()] {
        assert!(read_chart("", 8, 8, samples).is_err(), "{} samples", samples.len());
    }
    for level in [0, 1, LEVELS.end() + 1, usize::MAX] {
        assert!(chart_side(level).is_err() && identity_chart::<u8>(level).is_err(), "{level}");
    }
}
