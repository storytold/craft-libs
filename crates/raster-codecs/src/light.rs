//! HDR pictures (HLG or PQ) as the 8-bit sRGB pixels an ordinary screen shows.

use craft_color::{Primaries, linear_to_srgb_u8};
use craft_color_transform::gamut::desaturate_into_gamut;
use craft_color_transform::hlg::{Ootf, REFERENCE_PEAK_NITS};
use craft_color_transform::tonemap::ToneMap;
use craft_color_transform::{RgbSpace, SRGB};
use craft_image_codecs::{ChannelLayout, Cicp, Image, SampleType, cicp};

/// Entries of the signal and curve tables.
const TABLE: usize = 1 << 16;
/// The brightest light the highlight curve makes room for, relative to diffuse white. Light above it is white.
const PEAK: f32 = REFERENCE_PEAK_NITS as f32 / cicp::REFERENCE_WHITE_NITS;
/// The share of pixels, one in this many, that may be brighter than the peak the curve is built for.
const BRIGHTER: usize = 1000;
/// The pixels read to find that peak, spread over the picture.
const PEAK_PIXELS: usize = 1 << 20;

/// `image` as straight-alpha RGBA, 8 bits per sample. An HDR one is converted to sRGB, and its highlights above diffuse
/// white roll off instead of clipping. Any other picture keeps its samples, whatever its colour space.
pub(crate) fn screen_rgba8(image: &Image) -> Vec<u8> {
    let Some(light) = Light::of(image) else { return image.to_rgba8() };
    let highlights = Highlights::up_to(light.peak());
    let mut shown = vec![0; image.pixel_count() * 4];
    for (at, pixel) in shown.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let [r, g, b] = highlights.apply(light.srgb(at)).map(linear_to_srgb_u8);
        *pixel = [r, g, b, (light.alpha(at) * 255.0 + 0.5) as u8];
    }
    shown
}

/// How the samples of an HDR picture become light.
enum Signal {
    /// The samples are linear light already: the codec crate gives an HDR HEIF or AVIF this way.
    Linear,
    /// PQ, or HLG with the look (OOTF) of its reference display, by a table over 0 to 1.
    Coded { table: Vec<f32>, look: Option<Ootf> },
}

/// An HDR picture read as linear light in sRGB's primaries, 1.0 being diffuse white.
struct Light<'a> {
    image: &'a Image,
    signal: Signal,
    to_srgb: [[f32; 3]; 3],
    luma: [f32; 3],
}

impl<'a> Light<'a> {
    /// `None` for a picture that is not HDR.
    fn of(image: &'a Image) -> Option<Self> {
        let colour = image.cicp?;
        if matches!(image.layout(), ChannelLayout::Cmyk | ChannelLayout::CmykA) {
            return None;
        }
        let space = colour_space(colour);
        let signal = match colour.transfer {
            Cicp::TRANSFER_PQ => Signal::Coded { table: table(cicp::pq_to_linear), look: None },
            Cicp::TRANSFER_HLG => {
                let look = Ootf::with_weights(REFERENCE_PEAK_NITS, space.luma().map(|weight| weight as f32));
                Signal::Coded { table: table(cicp::hlg_inverse_oetf), look: Some(look) }
            }
            Cicp::TRANSFER_LINEAR if is_float(image) => Signal::Linear,
            _ => return None,
        };
        Some(Light { image, signal, to_srgb: space.to_space(&SRGB).to_f32(), luma: SRGB.luma().map(|weight| weight as f32) })
    }

    /// The light of pixel `at`, without negative channels.
    fn srgb(&self, at: usize) -> [f32; 3] {
        let channels = self.image.layout().channels();
        let samples = if self.image.layout().is_rgb() { [0, 1, 2] } else { [0; 3] };
        let light = self.decoded(samples.map(|channel| self.image.sample_normalized(at * channels + channel)));
        desaturate_into_gamut(self.to_srgb.map(|row| row[0] * light[0] + row[1] * light[1] + row[2] * light[2]), self.luma)
    }

    /// The light of the samples `rgb`, on the file's primaries.
    fn decoded(&self, rgb: [f32; 3]) -> [f32; 3] {
        match &self.signal {
            Signal::Linear => rgb.map(|v| if v.is_nan() { 0.0 } else { v.clamp(-f32::from(u16::MAX), f32::from(u16::MAX)) }),
            Signal::Coded { table, look: None } => rgb.map(|v| looked_up(table, v)),
            Signal::Coded { table, look: Some(look) } => look.apply(rgb.map(|v| looked_up(table, v))).map(|v| v * PEAK),
        }
    }

    /// The straight alpha of pixel `at`, 1 for a picture without any.
    fn alpha(&self, at: usize) -> f32 {
        let channels = self.image.layout().channels();
        if self.image.layout().has_alpha() { self.image.sample_normalized(at * channels + channels - 1).clamp(0.0, 1.0) } else { 1.0 }
    }

    /// The light of the picture's highlights, at most [`PEAK`]: the brightest there is, but for a few pixels, so that one
    /// glint does not change the brightness of the whole picture. Transparent pixels don't count.
    fn peak(&self) -> f32 {
        const STEPS: usize = 1024;
        let mut counts = [0usize; STEPS + 1];
        let mut seen = 0;
        for pixel in spread(self.image.pixel_count(), PEAK_PIXELS).filter(|pixel| self.alpha(*pixel) > 0.0) {
            let step = (brightest(self.srgb(pixel)) / PEAK * STEPS as f32).ceil() as usize;
            counts[step.min(STEPS)] += 1;
            seen += 1;
        }
        let mut brighter = 0;
        let step = counts.iter().rposition(|count| {
            brighter += count;
            brighter > seen / BRIGHTER
        });
        step.unwrap_or(0) as f32 / STEPS as f32 * PEAK
    }
}

/// One place in each of at most `most` equal runs of `count` pixels. The place differs from run to run, so that no column
/// of the picture is always missed.
fn spread(count: usize, most: usize) -> impl Iterator<Item = usize> {
    let run = count.div_ceil(most).max(1);
    (0..count).step_by(run).map(move |start| start + scattered(start) % run.min(count - start))
}

/// A number that looks random, the same one for the same `seed`.
fn scattered(seed: usize) -> usize {
    let mixed = (seed as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    ((mixed ^ (mixed >> 32)).wrapping_mul(0xd6e8_feb8_6659_fd93) >> 32) as usize
}

/// The curve that brings highlights down to diffuse white.
struct Highlights {
    /// The factor for light whose brightest channel is `(at / TABLE)²` of [`PEAK`]; empty when nothing is above white.
    factors: Vec<f32>,
}

impl Highlights {
    /// The BT.2408 curve for light that ends at `peak`.
    fn up_to(peak: f32) -> Self {
        let white = f64::from(cicp::REFERENCE_WHITE_NITS);
        let curve = ToneMap::new(f64::from(peak) * white, white);
        if curve.is_identity() {
            return Highlights { factors: Vec::new() };
        }
        let factor = |level: f32| if level > 0.0 { curve.apply([level * level * PEAK; 3])[0] / (level * level * PEAK) } else { 1.0 };
        Highlights { factors: table(factor) }
    }

    fn apply(&self, light: [f32; 3]) -> [f32; 3] {
        if self.factors.is_empty() {
            return light;
        }
        let top = brightest(light);
        // Above the table's end the brightest channel is white.
        let factor = if top > PEAK { 1.0 / top } else { looked_up(&self.factors, (top / PEAK).sqrt()) };
        light.map(|v| v * factor)
    }
}

/// The colour space `colour` names, sRGB's when it names none.
fn colour_space(colour: Cicp) -> RgbSpace {
    let known = u8::try_from(colour.primaries).ok().and_then(Primaries::nearest_from_code);
    known.map_or(SRGB, |(primaries, _)| primaries.into())
}

fn is_float(image: &Image) -> bool {
    matches!(image.sample_type(), SampleType::F16 | SampleType::F32)
}

fn brightest([r, g, b]: [f32; 3]) -> f32 {
    r.max(g).max(b)
}

/// `value` at every entry of a table over 0 to 1.
fn table(value: impl Fn(f32) -> f32) -> Vec<f32> {
    (0..TABLE).map(|at| value(at as f32 / (TABLE - 1) as f32)).collect()
}

/// The entry of `table` nearest to `at`, its first for one that is no number.
fn looked_up(table: &[f32], at: f32) -> f32 {
    let entry = (at.clamp(0.0, 1.0) * (TABLE - 1) as f32 + 0.5) as usize;
    table.get(entry).copied().unwrap_or(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    const HLG: u16 = Cicp::TRANSFER_HLG;
    const PQ: u16 = Cicp::TRANSFER_PQ;
    const LINEAR: u16 = Cicp::TRANSFER_LINEAR;
    /// Diffuse white and mid grey (18 % of it), as each transfer writes them.
    const WHITE: [(u16, f32); 3] = [(HLG, 0.75), (PQ, 0.5807), (LINEAR, 1.0)];
    const GREY: [(u16, f32); 3] = [(HLG, 0.4362), (PQ, 0.4109), (LINEAR, 0.18)];

    fn picture(colour: (u16, u16), layout: ChannelLayout, sample: SampleType, pixels: &[f32]) -> Image {
        let width = u32::try_from(pixels.len() / layout.channels()).unwrap();
        let mut image = Image::from_normalized(width, 1, layout, sample, pixels).unwrap();
        image.cicp = Some(Cicp { primaries: colour.0, transfer: colour.1, matrix: 0, full_range: true });
        image
    }

    /// One grey pixel of `level` per level, shown.
    fn shown(colour: (u16, u16), layout: ChannelLayout, sample: SampleType, levels: &[f32]) -> Vec<[u8; 4]> {
        let colours = if layout.is_rgb() { 3 } else { 1 };
        let alpha = usize::from(layout.has_alpha());
        let pixels: Vec<f32> = levels.iter().flat_map(|level| std::iter::repeat_n(*level, colours).chain(std::iter::repeat_n(1.0, alpha))).collect();
        let bytes = screen_rgba8(&picture(colour, layout, sample, &pixels));
        bytes.as_chunks::<4>().0.to_vec()
    }

    #[test]
    fn light_up_to_diffuse_white_shows_as_srgb_in_every_layout() {
        for ((transfer, white), (_, grey)) in WHITE.into_iter().zip(GREY) {
            for primaries in [1, 2, 5, 6, 9, 11, 12, 22, 300] {
                for layout in [ChannelLayout::Gray, ChannelLayout::GrayA, ChannelLayout::Rgb, ChannelLayout::Rgba] {
                    for sample in [SampleType::U16, SampleType::F16, SampleType::F32] {
                        if transfer == LINEAR && sample == SampleType::U16 {
                            continue;
                        }
                        let case = format!("primaries {primaries}, transfer {transfer}, {layout:?} {sample:?}");
                        // sRGB writes 18 % grey as 118.
                        for (pixel, want) in shown((primaries, transfer), layout, sample, &[0.0, grey, white]).iter().zip([0u8, 118, 255]) {
                            assert!(pixel[..3].iter().all(|v| v.abs_diff(want) <= 2) && pixel[3] == 255, "{case}: {pixel:?}, not {want}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn a_colour_profile_beside_an_hdr_transfer_changes_nothing() {
        let hdr = picture((9, PQ), ChannelLayout::Rgb, SampleType::U16, &[0.5, 0.4, 0.3]);
        assert_eq!(screen_rgba8(&hdr.clone().with_icc(Some(b"no profile".to_vec()))), screen_rgba8(&hdr));
    }

    #[test]
    fn highlights_keep_their_steps_and_end_at_white() {
        for (transfer, levels) in [(HLG, [0.6, 0.75, 0.85, 0.93, 1.0]), (PQ, [0.5, 0.5807, 0.65, 0.7, 0.75]), (LINEAR, [0.5, 1.0, 2.0, 3.0, 5.0])] {
            let steps: Vec<u8> = shown((9, transfer), ChannelLayout::Rgb, SampleType::F32, &levels).iter().map(|pixel| pixel[1]).collect();
            assert!(steps.windows(2).all(|pair| pair[1] > pair[0]), "transfer {transfer}: the highlights stay apart: {steps:?}");
            assert_eq!(steps.last(), Some(&255), "transfer {transfer}");
        }
        // A saturated colour keeps its steps and its hue too.
        let orange: Vec<f32> = [0.5, 0.8, 1.1, 2.7].iter().flat_map(|light| [*light, light * 0.4, light * 0.05]).collect();
        let bytes = screen_rgba8(&picture((9, LINEAR), ChannelLayout::Rgb, SampleType::F32, &orange));
        let steps = bytes.as_chunks::<4>().0;
        assert!(steps.windows(2).all(|pair| pair[1][0] > pair[0][0] && pair[1][1] > pair[0][1]), "{steps:?}");
    }

    /// A picture of 2000 pixels of diffuse white, with `odd` pixels of `light` and `alpha`.
    fn white_with(odd: usize, light: f32, alpha: f32) -> u8 {
        let white = [1.0, 1.0, 1.0, 1.0].repeat(2000 - odd);
        let pixels = [white, [light, light, light, alpha].repeat(odd)].concat();
        screen_rgba8(&picture((9, LINEAR), ChannelLayout::Rgba, SampleType::F32, &pixels))[0]
    }

    #[test]
    fn a_glint_and_transparent_light_do_not_darken_the_picture() {
        assert_eq!([white_with(0, 1.0, 1.0), white_with(1, 50.0, 1.0), white_with(200, 50.0, 0.0)], [255; 3]);
        // Real highlights take some of the range, the same amount from the reference peak on.
        let (sun, brighter_sun) = (white_with(200, PEAK, 1.0), white_with(200, 50.0, 1.0));
        assert!((215..250).contains(&sun), "{sun}");
        assert_eq!(sun, brighter_sun);
    }

    /// The highlights of a picture of diffuse white, large enough that only every second pixel is read, with light of
    /// twice that in `columns`.
    fn peak_with_bright(columns: [usize; 3]) -> f32 {
        const WIDTH: usize = 2048;
        let row: Vec<u16> = (0..WIDTH).map(|x| if columns.contains(&x) { 42_872 } else { 38_056 }).collect();
        let mut image = Image::from_u16(WIDTH as u32, 1024, ChannelLayout::Gray, &row.repeat(1024)).unwrap();
        image.cicp = Some(Cicp { primaries: 9, transfer: PQ, matrix: 0, full_range: true });
        assert_eq!(image.pixel_count(), 2 * PEAK_PIXELS);
        Light::of(&image).unwrap().peak()
    }

    #[test]
    fn narrow_highlights_count_wherever_they_are() {
        for columns in [[0, 2, 4], [1, 3, 5], [1001, 1003, 1005], [2043, 2045, 2047]] {
            let peak = peak_with_bright(columns);
            assert!((peak - 2.0).abs() < 0.02, "columns {columns:?}: {peak}");
        }
    }

    #[test]
    fn the_places_read_are_one_per_run_and_inside_the_picture() {
        for (count, most) in [(0usize, 4), (1, 4), (4, 4), (5, 4), (9, 4), (1000, 7), (1024, 1000)] {
            let run = count.div_ceil(most).max(1);
            let places: Vec<usize> = spread(count, most).collect();
            assert_eq!(places.len(), count.div_ceil(run), "{count} pixels");
            assert!(places.iter().enumerate().all(|(at, place)| place / run == at && *place < count), "{count} pixels: {places:?}");
        }
    }

    #[test]
    fn colours_go_from_the_files_primaries_to_srgb() {
        // Linear BT.2020 light of sRGB's red at half strength (BT.2087).
        let red = [0.3137, 0.0346, 0.0082];
        let bytes = screen_rgba8(&picture((9, LINEAR), ChannelLayout::Rgb, SampleType::F32, &red));
        assert!(bytes[0].abs_diff(188) <= 1 && bytes[1] <= 8 && bytes[2] <= 8, "{bytes:?}");
    }

    #[test]
    fn alpha_and_samples_that_are_not_hdr_stay() {
        assert_eq!(screen_rgba8(&picture((9, HLG), ChannelLayout::Rgba, SampleType::U16, &[1.0, 1.0, 1.0, 0.5]))[3], 128);
        for primaries in [1, 9, 12] {
            for transfer in [1, 2, 13, LINEAR] {
                for sample in [SampleType::U8, SampleType::U16, SampleType::F32] {
                    if transfer == LINEAR && sample == SampleType::F32 {
                        continue;
                    }
                    let image = picture((primaries, transfer), ChannelLayout::Rgb, sample, &[0.2, 0.5, 0.9]);
                    assert_eq!(screen_rgba8(&image), image.to_rgba8(), "{primaries} {transfer} {sample:?}");
                }
            }
        }
        let untagged = Image::from_f32(1, 1, ChannelLayout::Rgb, &[0.2, 0.5, 0.9]).unwrap();
        assert_eq!(screen_rgba8(&untagged), untagged.to_rgba8());
    }

    #[test]
    fn odd_light_is_bounded() {
        for odd in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -4.0, f32::MAX] {
            for transfer in [HLG, PQ, LINEAR] {
                let image = picture((9, transfer), ChannelLayout::Rgba, SampleType::F32, &[odd, 0.18, 0.18, odd, 0.18, 0.18, 0.18, 1.0]);
                assert_eq!(screen_rgba8(&image).len(), 8, "{odd}");
            }
        }
    }
}
