//! Search for a quality that keeps the complete encoded file within a byte limit.
//! Adapted from LightCraft's JPEG export (see `ATTRIBUTION.md`).

/// Why the search could not return a file.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum SizeLimitError<E> {
    /// There is no quality in the allowed range.
    #[error("maximum quality must be at least 1")]
    ZeroQuality,
    /// The encoder failed. The original error is retained, even if an earlier file fit.
    #[error("{0}")]
    Encoder(E),
    /// None of the qualities tried produced a file within the limit.
    #[error("cannot fit within {limit_bytes} bytes (smallest file tried was {smallest_bytes} bytes)")]
    CannotFit { limit_bytes: u64, smallest_bytes: u64 },
}

/// Bisect `1..=max_quality.min(100)` for the highest quality that fits in `limit_bytes`.
/// Pass the complete file back from `encode`, including metadata and any auxiliary images.
/// A zero byte limit is literal. Call the encoder directly for an unlimited export.
///
/// The search makes at most seven calls and keeps only the best file and the current
/// attempt. It stops on the first encoder error. Success always pairs a fitting file
/// with the quality passed to the encoder for that file.
///
/// The highest quality is guaranteed only when size never decreases with quality.
/// With dips (including in JPEG and lossy JPEG XL), bisection can miss a higher
/// quality or even the only fit. The smallest size on failure covers just the probes.
///
/// ```
/// use craft_image_codecs::{CodecError, EncodeOptions, Format, Image, encode};
/// use craft_image_codecs::size_limit::{SizeLimitError, encode_to_size_limit};
///
/// fn jpeg(image: &Image, budget: u64) -> Result<(Vec<u8>, u8), SizeLimitError<CodecError>> {
///     encode_to_size_limit(budget, 90, |jpeg_quality| {
///         encode(image, Format::Jpeg, &EncodeOptions { jpeg_quality, ..Default::default() })
///     })
/// }
/// ```
pub fn encode_to_size_limit<E>(
    limit_bytes: u64,
    max_quality: u8,
    mut encode: impl FnMut(u8) -> Result<Vec<u8>, E>,
) -> Result<(Vec<u8>, u8), SizeLimitError<E>> {
    if max_quality == 0 {
        return Err(SizeLimitError::ZeroQuality);
    }
    let (mut lo, mut hi) = (1u8, max_quality.min(100));
    let mut best = None;
    let mut smallest_bytes = u64::MAX;
    while lo <= hi {
        let mid = lo + (hi - lo) / 2;
        let file = encode(mid).map_err(SizeLimitError::Encoder)?;
        let size = file.len() as u64;
        if size <= limit_bytes {
            best = Some((file, mid));
            lo = mid + 1;
        } else {
            smallest_bytes = smallest_bytes.min(size);
            hi = mid - 1;
        }
    }
    best.ok_or(SizeLimitError::CannotFit { limit_bytes, smallest_bytes })
}

/// Below this many bits per pixel, baseline JPEG can show visible blocks in smooth
/// areas such as skies. LightCraft measured this estimate for JPEG only.
pub const JPEG_TIGHT_LIMIT_BITS_PER_PIXEL: f64 = 0.5;

/// Estimate whether the byte limit is tight for a JPEG of this many output pixels.
/// This is a pre-encode warning only. It does not predict quality for JPEG XL.
pub fn jpeg_size_limit_is_tight(limit_bytes: u64, pixels: usize) -> bool {
    pixels > 0 && limit_bytes as f64 * 8.0 / (pixels as f64) < JPEG_TIGHT_LIMIT_BITS_PER_PIXEL
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ChannelLayout, EncodeOptions, Format, Image, SampleType, encode};

    #[test]
    fn jpeg_fits_and_matches_the_reported_quality() -> Result<(), Box<dyn std::error::Error>> {
        // LightCraft's size_limit_respected image and budget.
        let pixels = (0..64).flat_map(|y| (0..96).flat_map(move |x| [(x * 2) as u8, (y * 3) as u8, ((x * y) % 255) as u8, 255])).collect();
        let image = Image::from_raw(96, 64, ChannelLayout::Rgba, SampleType::U8, pixels)?;
        let jpeg = |jpeg_quality| encode(&image, Format::Jpeg, &EncodeOptions { jpeg_quality, ..Default::default() });
        let limit = (jpeg(100)?.len() / 2048).max(2) * 1024;
        let (file, quality) = encode_to_size_limit(limit as u64, 100, jpeg)?;
        assert!(file.len() <= limit);
        assert!(quality < 100);
        assert_eq!(file, jpeg(quality)?);
        Ok(())
    }

    #[test]
    fn monotone_sizes_reach_the_best_fit_in_at_most_seven_calls() {
        for max in [0, 1, 90, 100, u8::MAX] {
            for limit in 0..=101 {
                let mut calls = 0;
                let result = encode_to_size_limit(limit, max, |q| {
                    calls += 1;
                    assert!(calls <= 7);
                    Ok::<_, ()>(vec![q; usize::from(q)])
                });
                let expected = max.min(100).min(limit as u8);
                if max == 0 {
                    assert_eq!(calls, 0);
                    assert!(matches!(result, Err(SizeLimitError::ZeroQuality)));
                } else if expected == 0 {
                    assert!(matches!(result, Err(SizeLimitError::CannotFit { .. })));
                } else {
                    assert_eq!(result.ok(), Some((vec![expected; usize::from(expected)], expected)));
                }
            }
        }
    }

    #[test]
    fn dips_keep_the_file_and_quality_together_and_report_the_smallest_attempt() {
        let encode = |q: u8| Ok::<_, ()>(vec![q; [8, 5, 9, 6, 10, 7, 11][usize::from(q - 1)]]);
        let fit = encode_to_size_limit(6, 7, encode);
        assert!(fit.is_ok_and(|(file, quality)| file.len() <= 6 && Ok(file) == encode(quality)));
        assert!(matches!(encode_to_size_limit(4, 7, encode), Err(SizeLimitError::CannotFit { limit_bytes: 4, smallest_bytes: 5 })));
    }

    #[test]
    fn an_encoder_failure_wins_even_after_a_fit() {
        let mut calls = 0;
        let result = encode_to_size_limit(1024, 100, |_| {
            calls += 1;
            if calls == 1 { Ok(vec![0]) } else { Err("cancelled") }
        });
        assert!(matches!(result, Err(SizeLimitError::Encoder("cancelled"))));
        assert_eq!(calls, 2);
    }

    #[test]
    fn jpeg_limit_is_tight_below_half_a_bit_per_pixel() {
        assert!(jpeg_size_limit_is_tight(1024 * 1024, 5152 * 7728));
        assert!(!jpeg_size_limit_is_tight(1024 * 1024, 1365 * 2048));
        assert!(!jpeg_size_limit_is_tight(200 * 1024, 1365 * 2048));
        assert!(!jpeg_size_limit_is_tight(1024 * 1024, 0));
        assert!(!jpeg_size_limit_is_tight(1, 16));
    }
}
