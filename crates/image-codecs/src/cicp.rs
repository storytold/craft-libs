//! ITU-T H.273 colour descriptions (CICP: coding-independent code points), as HEIF `colr`
//! `nclx` boxes and video streams declare them, and the HDR transfer functions of ITU-R BT.2100.
//!
//! PQ and HLG can't be written as an ICC tone curve, so an image using them is decoded here to
//! linear light (32-bit float) instead: diffuse white (BT.2408's 203 cd/m²) becomes 1.0 and the
//! highlights above it are kept as values over 1.0, as Photoshop holds HDR in a 32-bit document.
//! The caller tags the result with a linear profile on the declared primaries.

use craft_color_transform::hlg::{Ootf, REFERENCE_PEAK_NITS};

use crate::error::CodecError;
use crate::image::{Image, SampleType};

/// A colour description: the four H.273 code points as written in the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cicp {
    /// Colour primaries: 1 BT.709, 9 BT.2020, 12 P3-D65…
    pub primaries: u16,
    /// Transfer characteristics: 13 sRGB, 1/6/14/15 BT.709, 8 linear, 16 PQ, 18 HLG…
    pub transfer: u16,
    /// Matrix coefficients.
    pub matrix: u16,
    /// Full-range samples rather than studio swing.
    pub full_range: bool,
}

impl Cicp {
    /// SMPTE ST 2084 / BT.2100 perceptual quantizer.
    pub const TRANSFER_PQ: u16 = 16;
    /// ARIB STD-B67 / BT.2100 hybrid log-gamma.
    pub const TRANSFER_HLG: u16 = 18;
    /// Linear light.
    pub const TRANSFER_LINEAR: u16 = 8;

    /// PQ or HLG: samples that [`linearize`] decodes to linear light.
    pub fn is_hdr(self) -> bool {
        matches!(self.transfer, Cicp::TRANSFER_PQ | Cicp::TRANSFER_HLG)
    }
}

/// The luminance that becomes 1.0: BT.2408's HDR reference (diffuse) white.
pub const REFERENCE_WHITE_NITS: f32 = craft_color::REFERENCE_WHITE_NITS as f32;
/// The nominal display peak HLG is rendered for (BT.2100's reference display).
pub const HLG_PEAK_NITS: f32 = REFERENCE_PEAK_NITS as f32;
/// PQ's absolute peak.
pub const PQ_PEAK_NITS: f32 = craft_color::PQ_PEAK_NITS as f32;

/// HDR content light levels in the units used by PNG `cLLI` (0.0001 cd/m² per unit).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContentLightLevel {
    /// Maximum content light level in 0.0001 cd/m² units.
    pub max_content_light_level: u32,
    /// Maximum frame-average light level in 0.0001 cd/m² units.
    pub max_frame_average_light_level: u32,
}

/// BT.2100 HLG inverse OETF: non-linear signal `E'` (0..1) to normalised scene light `E` (0..1).
/// A signal outside 0..1 reads as the nearest end and a non-finite one as 0.
pub fn hlg_inverse_oetf(e: f32) -> f32 {
    craft_color::hlg_inverse_oetf(clamp_signal(e))
}

/// BT.2100 HLG signal to display light relative to [`REFERENCE_WHITE_NITS`]: the inverse OETF,
/// then the OOTF ([`Ootf`]) for a [`HLG_PEAK_NITS`] display (system gamma 1.2, zero black
/// level), whose luminance uses the weights of the `luma` primaries.
pub fn hlg_to_linear(rgb: [f32; 3], luma: [f32; 3]) -> [f32; 3] {
    hlg_to_linear_with(&hlg_ootf(luma), rgb)
}

/// The OOTF of the [`HLG_PEAK_NITS`] display, whose luminance uses the weights of the `luma`
/// primaries. A caller decoding many pixels builds it once: building it costs about as much as
/// decoding a pixel.
pub(crate) fn hlg_ootf(luma: [f32; 3]) -> Ootf {
    Ootf::with_weights(REFERENCE_PEAK_NITS, luma)
}

/// [`hlg_to_linear`] through an OOTF from [`hlg_ootf`].
pub(crate) fn hlg_to_linear_with(ootf: &Ootf, rgb: [f32; 3]) -> [f32; 3] {
    // The OOTF gives light relative to the display's peak.
    ootf.apply(rgb.map(hlg_inverse_oetf)).map(|v| v * (HLG_PEAK_NITS / REFERENCE_WHITE_NITS))
}

/// SMPTE ST 2084 (PQ) signal `E'` (0..1) to display light relative to [`REFERENCE_WHITE_NITS`].
/// A signal outside 0..1 reads as the nearest end and a non-finite one as 0.
pub fn pq_to_linear(e: f32) -> f32 {
    craft_color::pq_eotf(clamp_signal(e)) * PQ_PEAK_NITS / REFERENCE_WHITE_NITS
}

/// BT.2100 PQ signal for linear light relative to [`REFERENCE_WHITE_NITS`]. Light beyond PQ's
/// peak encodes as the peak; negative and non-finite light as 0.
pub fn linear_to_pq(linear: f32) -> f32 {
    craft_color::linear_to_pq(linear)
}

/// A transfer signal clamped to 0..1, with a non-finite one read as 0: `craft_color`'s curves
/// take their input as given and leave their range outside 0..1.
fn clamp_signal(e: f32) -> f32 {
    if e.is_finite() { e.clamp(0.0, 1.0) } else { 0.0 }
}

/// The primaries code point `code`, with 2 (unspecified) read as 1 (BT.709).
pub(crate) fn primaries_or_bt709(code: u16) -> u16 {
    if code == 2 { 1 } else { code }
}

/// Relative luminance weights of the RGB primaries `code` (BT.2020's for anything else, the
/// space BT.2100 defines HLG in).
pub(crate) fn luma_weights(code: u16) -> [f32; 3] {
    match code {
        1 => [0.2126, 0.7152, 0.0722],
        12 => [0.2290, 0.6917, 0.0793],
        _ => [0.2627, 0.6780, 0.0593],
    }
}

/// `img` (RGB or RGBA, decoded with `cicp`'s PQ or HLG transfer) as linear light in 32-bit float,
/// alpha unchanged. Its ICC profile is dropped: whatever it said described the encoded samples,
/// not linear light. Anything else comes back unchanged. The HLG gain uses the luma weights of
/// the primaries, with unspecified primaries read as BT.709.
pub fn linearize(img: Image, cicp: Cicp) -> Result<Image, CodecError> {
    let layout = img.layout();
    if !cicp.is_hdr() || !layout.is_rgb() {
        return Ok(img);
    }
    let (w, h) = img.dimensions();
    let ch = layout.channels();
    let mut v = img.to_normalized();
    let ootf = hlg_ootf(luma_weights(primaries_or_bt709(cicp.primaries)));
    for px in v.chunks_exact_mut(ch) {
        let [r, g, b, ..] = *px else { continue };
        let out = if cicp.transfer == Cicp::TRANSFER_HLG { hlg_to_linear_with(&ootf, [r, g, b]) } else { [r, g, b].map(pq_to_linear) };
        px[..3].copy_from_slice(&out);
    }
    let mut out = Image::from_raw(w, h, layout, SampleType::F32, v.iter().flat_map(|x| x.to_ne_bytes()).collect())?;
    out.set_cursor_hotspot(img.cursor_hotspot());
    out.meta = img.meta;
    out.warnings = img.warnings;
    // CICP describes the samples, not their source encoding. These samples are now linear.
    out.cicp = Some(Cicp { transfer: Cicp::TRANSFER_LINEAR, matrix: 0, full_range: true, ..cicp });
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::image::ChannelLayout;

    const BT2020: [f32; 3] = [0.2627, 0.6780, 0.0593];

    fn close(a: f32, b: f32, tol: f32) -> bool {
        (a - b).abs() <= tol
    }

    #[test]
    fn hlg_inverse_oetf_matches_bt2100() {
        assert_eq!(hlg_inverse_oetf(0.0), 0.0);
        // The two segments meet at E' = 0.5, E = 1/12.
        assert!(close(hlg_inverse_oetf(0.5), 1.0 / 12.0, 1e-6));
        assert!(close(hlg_inverse_oetf(0.500_001), 1.0 / 12.0, 1e-5));
        assert!(close(hlg_inverse_oetf(1.0), 1.0, 1e-4));
        // BT.2408's HLG reference white, 75 % signal, is E ≈ 0.265.
        assert!(close(hlg_inverse_oetf(0.75), 0.2650, 1e-3));
        for bad in [f32::NAN, f32::INFINITY, -1.0] {
            assert!(hlg_inverse_oetf(bad).is_finite());
        }
    }

    #[test]
    fn hlg_reference_white_is_one_and_highlights_are_kept() {
        // BT.2408: a 75 % HLG grey on a 1000 cd/m² display is 203 cd/m², our 1.0.
        let white = hlg_to_linear([0.75; 3], BT2020);
        assert!(white.iter().all(|&v| close(v, 1.0, 0.005)), "{white:?}");
        // Peak signal is the display peak: 1000 / 203.
        let peak = hlg_to_linear([1.0; 3], BT2020);
        assert!(peak.iter().all(|&v| close(v, 1000.0 / 203.0, 0.01)), "{peak:?}");
        // 50 % grey: 1000 · (1/12)^1.2 ≈ 50.7 cd/m².
        let mid = hlg_to_linear([0.5; 3], BT2020);
        assert!(mid.iter().all(|&v| close(v * 203.0, 50.71, 0.1)), "{mid:?}");
        assert_eq!(hlg_to_linear([0.0; 3], BT2020), [0.0; 3]);
        // A saturated colour keeps its hue: only red lit stays only red.
        let red = hlg_to_linear([0.75, 0.0, 0.0], BT2020);
        assert!(red[0] > 0.0 && red[1] == 0.0 && red[2] == 0.0, "{red:?}");
    }

    #[test]
    fn pq_matches_st2084() {
        assert_eq!(pq_to_linear(0.0), 0.0);
        assert!(close(pq_to_linear(1.0), 10_000.0 / 203.0, 0.05));
        // 203 cd/m² is PQ signal ≈ 0.5807 (BT.2408).
        assert!(close(pq_to_linear(0.5807), 1.0, 0.005), "{}", pq_to_linear(0.5807));
        assert!(close(linear_to_pq(1.0), 0.5807, 0.0001));
        assert!(close(pq_to_linear(linear_to_pq(4.0)), 4.0, 0.001));
        assert!(pq_to_linear(f32::NAN).is_finite());
        assert!(linear_to_pq(f32::NAN).is_finite());
    }

    #[test]
    fn a_signal_past_either_end_reads_as_that_end_and_a_non_finite_one_as_zero() {
        let hlg_grey = |e: f32| hlg_to_linear([e; 3], BT2020)[0];
        for decode in [pq_to_linear as fn(f32) -> f32, hlg_inverse_oetf, hlg_grey] {
            for over in [1.0 + f32::EPSILON, 1.5, 1.0e30, f32::MAX] {
                assert_eq!(decode(over), decode(1.0), "{over}");
            }
            for under in [-f32::EPSILON, -1.0, f32::MIN, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
                assert_eq!(decode(under), decode(0.0), "{under}");
            }
        }
    }

    #[test]
    fn linearize_decodes_hlg_to_float_and_keeps_alpha() {
        let hlg = Cicp { primaries: 9, transfer: Cicp::TRANSFER_HLG, matrix: 9, full_range: true };
        let three_quarters = (0.75f32 * 65535.0).round() as u16;
        let img = Image::from_u16(2, 1, ChannelLayout::Rgba, &[three_quarters, three_quarters, three_quarters, 65535, 0, 0, 0, 32768])
            .unwrap()
            .with_icc(Some(b"encoded-profile".to_vec()));
        let out = linearize(img, hlg).unwrap();
        assert_eq!(
            (out.sample_type(), out.layout(), out.icc.as_deref(), out.cicp),
            (
                SampleType::F32,
                ChannelLayout::Rgba,
                None,
                Some(Cicp { primaries: hlg.primaries, transfer: Cicp::TRANSFER_LINEAR, matrix: 0, full_range: true })
            )
        );
        let v = out.to_normalized();
        assert!(v[..3].iter().all(|&x| close(x, 1.0, 0.005)), "{v:?}");
        assert!(close(v[3], 1.0, 1e-6) && v[4..7] == [0.0; 3] && close(v[7], 0.5, 1e-3), "{v:?}");
    }

    /// The OOTF weighs luminance with the file's primaries: light on one primary gets a gain of
    /// its weight to the OOTF's exponent, so HLG red on BT.709 primaries, whose red weighs less
    /// than BT.2020's, is darker by the ratio of the two weights to that power.
    #[test]
    fn linearize_weighs_hlg_luminance_with_the_files_primaries() {
        let red = |primaries| {
            let img = Image::from_u16(1, 1, ChannelLayout::Rgb, &[(0.75f32 * 65535.0).round() as u16, 0, 0]).unwrap();
            let hlg = Cicp { primaries, transfer: Cicp::TRANSFER_HLG, matrix: 0, full_range: true };
            linearize(img, hlg).unwrap().to_normalized()[0]
        };
        let [bt709, bt2020] = [1, 9].map(|primaries| luma_weights(primaries)[0]);
        let want = (bt709 / bt2020).powf(hlg_ootf(BT2020).exponent());
        assert!(close(red(1) / red(9), want, 1e-5), "{} vs {want}", red(1) / red(9));
    }

    #[test]
    fn linearize_leaves_sdr_untouched() {
        let srgb = Cicp { primaries: 1, transfer: 13, matrix: 6, full_range: false };
        let img = Image::from_u16(1, 1, ChannelLayout::Rgb, &[1, 2, 3]).unwrap();
        assert_eq!(linearize(img.clone(), srgb).unwrap(), img);
    }

    #[test]
    fn linearize_keeps_the_cursor_hotspot() {
        // Linearization changes samples, not positions, so a cursor hotspot still points at the
        // same pixel.
        let hlg = Cicp { primaries: 9, transfer: Cicp::TRANSFER_HLG, matrix: 9, full_range: true };
        let img = Image::from_u16(1, 1, ChannelLayout::Rgb, &[1000, 1000, 1000]).unwrap().with_cursor_hotspot((0, 0));
        assert_eq!(linearize(img, hlg).unwrap().cursor_hotspot(), Some((0, 0)));
    }
}
