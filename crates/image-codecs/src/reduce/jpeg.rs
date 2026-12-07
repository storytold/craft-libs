//! The JPEGs [`crate::JpegBands`] can't take (progressive, 12-bit, arithmetic-coded,
//! turned by their EXIF orientation): decoded at 1/2, 1/4 or 1/8 from their coefficients with
//! [`craft_jpeg::decode_reduced`], then averaged to the exact size.
//!
//! The header is read here rather than with the JPEG codec's `scan_metadata`, because charging
//! the decode needs each component's sampling factors.

use crate::codecs::jpeg::{check_scan_data, craft_image, craft_jpeg_error};
use crate::jpeg_probe::{JpegVisit, strict_exif_orientation, walk_jpeg_segments};
use crate::{ChannelLayout, CodecError, DecodeOptions, DecodeWarning, Format, Image, SampleType};

use super::bands::{BoxAccumulator, conversion_bytes, profile, to_rgba8, turn_bytes, upright};
use super::{charge, source_limits, stored};

/// Width, height and each component's sampling factors (horizontal, vertical).
type Frame = (u32, u32, Vec<(u32, u32)>);

/// What the marker segments before the first scan say.
#[derive(Default)]
struct Header<'a> {
    frame: Option<Frame>,
    adobe_marker: bool,
    adobe_transform: Option<u8>,
    /// `ICC_PROFILE` chunks by their sequence number, borrowed from the file until they are joined.
    icc: Vec<(u8, u8, &'a [u8])>,
}

fn header(bytes: &[u8]) -> Header<'_> {
    let mut hd = Header::default();
    let _ = walk_jpeg_segments(bytes, |marker, _, seg| {
        match marker {
            0xC0..=0xCF if !matches!(marker, 0xC4 | 0xC8 | 0xCC) && hd.frame.is_none() && seg.len() >= 6 => {
                let height = u32::from(u16::from_be_bytes([seg[1], seg[2]]));
                let width = u32::from(u16::from_be_bytes([seg[3], seg[4]]));
                let comps = seg.get(6..).unwrap_or_default().as_chunks::<3>().0.iter().take(usize::from(seg[5]));
                // Sampling factors as the decoder clamps them.
                let sampling = comps.map(|c| (u32::from(c[1] >> 4).clamp(1, 4), u32::from(c[1] & 15).clamp(1, 4))).collect();
                hd.frame = Some((width, height, sampling));
            }
            0xEE if seg.starts_with(b"Adobe") => {
                hd.adobe_marker = true;
                hd.adobe_transform = seg.get(11).copied();
            }
            0xE2 if seg.starts_with(b"ICC_PROFILE\0") && seg.len() >= 14 => {
                hd.icc.push((seg[12], seg[13], &seg[14..]));
            }
            _ => {}
        }
        Ok(JpegVisit::Continue)
    });
    hd
}

/// The ICC profile its chunks make, when every chunk is there once.
fn icc(mut chunks: Vec<(u8, u8, &[u8])>) -> Option<Vec<u8>> {
    chunks.sort_by_key(|c| c.0);
    let count = chunks.first()?.1;
    let complete = chunks.len() == usize::from(count) && chunks.iter().enumerate().all(|(i, c)| usize::from(c.0) == i + 1 && c.1 == count);
    complete.then(|| chunks.iter().flat_map(|c| c.2).copied().collect())
}

/// Bytes of coefficients the decoder holds: 64 four-byte values for every block of every component.
fn coefficient_bytes(width: u32, height: u32, sampling: &[(u32, u32)]) -> u64 {
    let hmax = sampling.iter().map(|s| s.0).max().unwrap_or(1);
    let vmax = sampling.iter().map(|s| s.1).max().unwrap_or(1);
    let mcux = u64::from(width.div_ceil(8 * hmax));
    let mcuy = u64::from(height.div_ceil(8 * vmax));
    sampling.iter().map(|&(h, v)| mcux * u64::from(h) * mcuy * u64::from(v) * 256).sum()
}

/// The JPEG reduced to `target` (upright unless the options keep the orientation) and the
/// shrink it was decoded at; None when it can't be decoded at half its size or less.
pub(super) fn reduced(bytes: &[u8], target: (u32, u32), opts: &DecodeOptions) -> Result<Option<(Image, u8)>, CodecError> {
    let hd = header(bytes);
    let Some((width, height, sampling)) = hd.frame else { return Ok(None) };
    let l = &opts.limits;
    if width > l.max_width || height > l.max_height || u64::from(width) * u64::from(height) > l.max_pixels {
        return Err(CodecError::LimitExceeded(format!("{width} × {height} pixels is past the limits")));
    }
    let o = if opts.keep_orientation { 1 } else { strict_exif_orientation(bytes) };
    let (tw, th) = stored(target, o);
    let fits = |s: u8| width.div_ceil(1 << s) >= tw && height.div_ceil(1 << s) >= th;
    let Some(shrink) = (1..=craft_jpeg::MAX_SHRINK).rev().find(|&s| fits(s)) else { return Ok(None) };
    // Refused as the whole decoder refuses it: no scan data, or a cut scan too short for its frame.
    check_scan_data(bytes, width, height)?;
    // craft-jpeg checks its limits as if it decoded the whole picture, and allocates every
    // block's coefficients as it reads the frame. What it holds, the coefficients and the reduced
    // planes (four bytes a sample, and four a pixel for the output), is charged here against the
    // caller's limit before it is given the file.
    let (rw, rh) = (width.div_ceil(1 << shrink), height.div_ceil(1 << shrink));
    let planes = u64::from(rw) * u64::from(rh) * (sampling.len() as u64 * 4 + 4);
    let coefficients = coefficient_bytes(width, height, &sampling);
    let layout = if sampling.len() == 4 { ChannelLayout::Cmyk } else { ChannelLayout::Rgb };
    let converted = conversion_bytes(u64::from(rw) * u64::from(rh), layout, SampleType::U8);
    let held = BoxAccumulator::bytes((rw, rh), (tw, th)).unwrap_or(u64::MAX).saturating_add(turn_bytes((tw, th), o));
    charge(planes.saturating_add(coefficients).saturating_add(converted).saturating_add(held), l, "reducing the JPEG")?;
    let mut lim = craft_jpeg::Limits::default();
    lim.max_pixels = l.max_pixels;
    lim.max_alloc = source_limits(l).max_alloc;

    let d = craft_jpeg::decode_reduced(bytes, &lim, hd.adobe_transform, shrink).map_err(craft_jpeg_error)?;
    let damaged = d.damaged;
    let img = craft_image(d.width, d.height, d.components, d.samples, hd.adobe_marker)?;
    let layout = img.layout();
    let mut acc = BoxAccumulator::new((img.width(), img.height()), (tw, th), layout.without_alpha())?;
    acc.add(0, &to_rgba8(img.data(), img.width(), img.height(), (layout, img.sample_type()))?)?;
    drop(img);
    let mut out = acc.finish()?.with_icc(profile(layout, icc(hd.icc)));
    if damaged {
        out.warnings.push(DecodeWarning::Truncated { format: Format::Jpeg });
    }
    upright(out, o, opts).map(|img| Some((img, shrink)))
}
