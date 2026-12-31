//! Read and write plain 8-bit and 16-bit PNGs from packed samples, and check the palette of a PNG that another decoder
//! reads ([`check_palette`]).
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

mod palette;

use std::io::{self, BufRead, Seek, Write};

#[cfg(any(test, feature = "test-support"))]
pub use palette::test_support;
pub use palette::{PaletteError, check_icon_palettes, check_palette};

/// Stored samples per pixel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layout {
    Gray,
    Rgb,
    Rgba,
}

impl Layout {
    fn color_and_channels(self) -> (png::ColorType, usize) {
        match self {
            Layout::Gray => (png::ColorType::Grayscale, 1),
            Layout::Rgb => (png::ColorType::Rgb, 3),
            Layout::Rgba => (png::ColorType::Rgba, 4),
        }
    }
}

/// PNG encoding or sample validation failure.
#[derive(Debug, thiserror::Error)]
pub enum EncodeError {
    #[error("invalid PNG dimensions {0}×{1}")]
    Dimensions(u32, u32),
    #[error("PNG needs {expected} sample bytes, got {actual}")]
    SampleLength { expected: usize, actual: usize },
    #[error(transparent)]
    Png(#[from] png::EncodingError),
}

fn validate_dimensions(width: u32, height: u32, channels: usize, sample_bytes: usize) -> Result<(usize, usize), EncodeError> {
    const MAX_DIMENSION: u32 = i32::MAX as u32;
    let invalid_dimensions = || EncodeError::Dimensions(width, height);
    if !(1..=MAX_DIMENSION).contains(&width) || !(1..=MAX_DIMENSION).contains(&height) {
        return Err(invalid_dimensions());
    }
    let bytes_per_pixel = channels.checked_mul(sample_bytes).ok_or_else(invalid_dimensions)?;
    let row_bytes = (width as usize).checked_mul(bytes_per_pixel).ok_or_else(invalid_dimensions)?;
    // Include each scanline's filter byte in the encoder's uncompressed size.
    let with_filters = row_bytes.checked_add(1).and_then(|stride| stride.checked_mul(height as usize)).filter(|&size| size <= isize::MAX as usize);
    let expected_bytes = with_filters.ok_or_else(invalid_dimensions)? - height as usize;
    Ok((row_bytes, expected_bytes))
}

/// The caller's output, which gets no more calls once one has failed: `png::Writer` writes IEND when it is dropped, after a
/// failed write too.
struct Latch<W> {
    output: W,
    failed: bool,
}

impl<W> Latch<W> {
    fn check(&self) -> io::Result<()> {
        if self.failed { Err(io::Error::other("an earlier write to the output failed")) } else { Ok(()) }
    }
}

impl<W: Write> Write for Latch<W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.check()?;
        let written = self.output.write(bytes);
        self.failed = match &written {
            // An output that takes no bytes is full, which `write_all` reports as an error.
            Ok(count) => *count == 0 && !bytes.is_empty(),
            // `write_all` makes an interrupted write again.
            Err(error) => error.kind() != io::ErrorKind::Interrupted,
        };
        written
    }

    fn write_all(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.check()?;
        self.output.write_all(bytes).inspect_err(|_| self.failed = true)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.check()?;
        self.output.flush().inspect_err(|_| self.failed = true)
    }
}

fn write_png(output: impl Write, width: u32, height: u32, color: png::ColorType, depth: png::BitDepth, bytes: &[u8]) -> Result<(), EncodeError> {
    let mut encoder = png::Encoder::new(Latch { output, failed: false }, width, height);
    encoder.set_color(color);
    encoder.set_depth(depth);
    encoder.set_compression(png::Compression::Fast);
    encoder.set_filter(png::Filter::Adaptive);
    let mut writer = encoder.write_header()?;
    writer.write_image_data(bytes)?;
    writer.finish()?;
    Ok(())
}

/// Write an 8-bit PNG with fast compression and adaptive row filtering.
///
/// Samples are packed without padding in top-to-bottom row order. The dimensions and
/// exact input length are checked before a header is written. Success includes IEND
/// and flushing the sink. A sink that fails gets no more calls.
pub fn write_8bit(output: impl Write, width: u32, height: u32, layout: Layout, samples: &[u8]) -> Result<(), EncodeError> {
    let (color, channels) = layout.color_and_channels();
    let (_, expected) = validate_dimensions(width, height, channels, 1)?;
    if samples.len() != expected {
        return Err(EncodeError::SampleLength { expected, actual: samples.len() });
    }
    write_png(output, width, height, color, png::BitDepth::Eight, samples)
}

/// Write a 16-bit PNG with fast compression and adaptive row filtering.
///
/// Samples are native `u16` values packed without padding in top-to-bottom row order
/// and written in big-endian PNG byte order. The dimensions and exact input length are
/// checked before a header is written. Success includes IEND and flushing the sink. A
/// sink that fails gets no more calls.
pub fn write_16bit(output: impl Write, width: u32, height: u32, layout: Layout, samples: &[u16]) -> Result<(), EncodeError> {
    let (color, channels) = layout.color_and_channels();
    let (_, expected_bytes) = validate_dimensions(width, height, channels, 2)?;
    let expected_samples = expected_bytes / 2;
    let actual_bytes = samples.len().saturating_mul(2);
    if samples.len() != expected_samples {
        return Err(EncodeError::SampleLength { expected: expected_bytes, actual: actual_bytes });
    }
    let mut big_endian = Vec::with_capacity(expected_bytes);
    for &sample in samples {
        big_endian.extend_from_slice(&sample.to_be_bytes());
    }
    write_png(output, width, height, color, png::BitDepth::Sixteen, &big_endian)
}

/// Bounds for decoding a PNG image from untrusted input.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ReadLimits {
    /// Maximum allowed image width in pixels.
    pub max_width: u32,
    /// Maximum allowed image height in pixels.
    pub max_height: u32,
    /// Maximum combined memory, in bytes, allowed for the decoded frame buffer, PNG unfiltering
    /// workspace, and underlying decoder metadata allocations.
    pub max_decoder_bytes: usize,
}

impl ReadLimits {
    /// Construct decode limits with explicit dimension and memory caps.
    pub const fn new(max_width: u32, max_height: u32, max_decoder_bytes: usize) -> Self {
        Self { max_width, max_height, max_decoder_bytes }
    }
}

/// A decoded 8-bit PNG image with tightly packed samples in top-to-bottom row order.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct DecodedImage {
    pub width: u32,
    pub height: u32,
    pub layout: Layout,
    pub samples: Vec<u8>,
}

/// PNG decoding or validation failure.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum DecodeError {
    #[error("invalid or oversized PNG dimensions {width}×{height}")]
    Dimensions { width: u32, height: u32 },
    #[error("animated PNG streams are not supported")]
    Animated,
    #[error("unsupported PNG bit depth or color type")]
    UnsupportedFormat,
    #[error("decoded PNG image size ({actual} bytes) exceeds {limit}-byte limit")]
    OutputLimit { actual: usize, limit: usize },
    #[error("decoded PNG frame size did not match image dimensions")]
    FrameSizeMismatch,
    #[error(transparent)]
    Png(#[from] png::DecodingError),
}

/// Upper bound on the scanline unfiltering buffer `png::Decoder::read_info` allocates for an 8-bit
/// image of `width` × `height` with `channels` samples per pixel.
fn unfilter_workspace_bytes(width: u32, height: u32, channels: usize) -> Option<usize> {
    const PREALLOC_CAP: usize = 128 * 1024;
    let raw_row = (width as usize).checked_mul(channels)?.checked_add(1)?;
    let prealloc =
        raw_row.checked_mul(height.min(128) as usize).and_then(|v| v.checked_next_multiple_of(256)).map_or(PREALLOC_CAP, |v| v.min(PREALLOC_CAP));
    let two_rows = raw_row.checked_mul(2)?;
    Some(prealloc.max(two_rows))
}

fn decode_static_8bit(input: impl BufRead + Seek, limits: ReadLimits, expected_layout: Option<Layout>) -> Result<DecodedImage, DecodeError> {
    let mut decoder = png::Decoder::new(input);
    decoder.set_limits(png::Limits { bytes: limits.max_decoder_bytes });
    let info = decoder.read_header_info()?;
    let (width, height) = (info.width, info.height);
    if width == 0 || height == 0 || width > limits.max_width || height > limits.max_height {
        return Err(DecodeError::Dimensions { width, height });
    }
    if info.bit_depth != png::BitDepth::Eight {
        return Err(DecodeError::UnsupportedFormat);
    }
    let layout = match info.color_type {
        png::ColorType::Grayscale => Layout::Gray,
        png::ColorType::Rgb => Layout::Rgb,
        png::ColorType::Rgba => Layout::Rgba,
        _ => return Err(DecodeError::UnsupportedFormat),
    };
    if let Some(required) = expected_layout
        && layout != required
    {
        return Err(DecodeError::UnsupportedFormat);
    }
    let (_, channels) = layout.color_and_channels();
    let expected_bytes = (width as usize)
        .checked_mul(height as usize)
        .and_then(|pixels| pixels.checked_mul(channels))
        .ok_or(DecodeError::Dimensions { width, height })?;
    let unfilter_bytes = unfilter_workspace_bytes(width, height, channels).ok_or(DecodeError::Dimensions { width, height })?;
    let total_needed =
        expected_bytes.checked_add(unfilter_bytes).ok_or(DecodeError::OutputLimit { actual: usize::MAX, limit: limits.max_decoder_bytes })?;
    if total_needed > limits.max_decoder_bytes {
        return Err(DecodeError::OutputLimit { actual: total_needed, limit: limits.max_decoder_bytes });
    }
    decoder.set_limits(png::Limits { bytes: limits.max_decoder_bytes - total_needed });
    let mut reader = decoder.read_info()?;
    if reader.info().animation_control.is_some() {
        return Err(DecodeError::Animated);
    }
    if reader.output_buffer_size() != Some(expected_bytes) {
        return Err(DecodeError::FrameSizeMismatch);
    }
    let mut samples = vec![0u8; expected_bytes];
    let frame = reader.next_frame(&mut samples)?;
    if frame.buffer_size() != expected_bytes {
        return Err(DecodeError::FrameSizeMismatch);
    }
    reader.finish()?;
    Ok(DecodedImage { width, height, layout, samples })
}

/// Decode a single static 8-bit grayscale, RGB or RGBA PNG subject to `limits`.
///
/// Rejects animated PNGs (`acTL`), non-8-bit or paletted/gray-alpha images, zero or oversized
/// dimensions, and decoder or output allocations exceeding `limits.max_decoder_bytes`.
pub fn read_8bit(input: impl BufRead + Seek, limits: ReadLimits) -> Result<DecodedImage, DecodeError> {
    decode_static_8bit(input, limits, None)
}

/// Decode a single static 8-bit RGBA PNG subject to `limits`.
///
/// Rejects animated PNGs (`acTL`), non-8-bit or non-RGBA images, zero or oversized
/// dimensions, and decoder or output allocations exceeding `limits.max_decoder_bytes`.
pub fn read_8bit_rgba(input: impl BufRead + Seek, limits: ReadLimits) -> Result<DecodedImage, DecodeError> {
    decode_static_8bit(input, limits, Some(Layout::Rgba))
}

#[cfg(test)]
mod tests {
    use std::io::{self, Cursor};

    use super::{DecodeError, EncodeError, Layout, ReadLimits, Write, read_8bit, read_8bit_rgba, write_8bit, write_16bit};

    #[test]
    fn decodes_exact_samples_in_each_layout() -> Result<(), Box<dyn std::error::Error>> {
        let (width, height) = (513, 131);
        for (layout, color, channels) in
            [(Layout::Gray, png::ColorType::Grayscale, 1), (Layout::Rgb, png::ColorType::Rgb, 3), (Layout::Rgba, png::ColorType::Rgba, 4)]
        {
            let expected: Vec<u8> = (0..width * height * channels).map(|i| (i * 17 + i / (width * channels)) as u8).collect();
            let mut encoded = Vec::new();
            write_8bit(&mut encoded, width, height, layout, &expected)?;

            assert!(encoded.ends_with(b"\0\0\0\0IEND\xaeB\x60\x82"));
            let mut reader = png::Decoder::new(Cursor::new(encoded)).read_info()?;
            let mut decoded = vec![0; reader.output_buffer_size().ok_or("output size")?];
            let info = reader.next_frame(&mut decoded)?;
            assert_eq!((info.width, info.height, info.color_type, info.bit_depth), (width, height, color, png::BitDepth::Eight));
            assert_eq!(decoded, expected);
        }
        Ok(())
    }

    #[test]
    fn rejects_invalid_dimensions_and_sample_lengths_before_output() {
        let mut encoded = Vec::new();
        for (width, height) in [(0, 1), (1, 0), (u32::MAX, 1), (i32::MAX as u32, i32::MAX as u32)] {
            assert!(matches!(write_8bit(&mut encoded, width, height, Layout::Rgba, &[]), Err(EncodeError::Dimensions(..))));
        }
        for actual in [7, 9] {
            assert!(matches!(
                write_8bit(&mut encoded, 2, 1, Layout::Rgba, &[0; 9][..actual]),
                Err(EncodeError::SampleLength { expected: 8, actual: n }) if n == actual
            ));
        }
        assert!(encoded.is_empty());
    }

    #[test]
    fn returns_an_error_when_the_sink_cannot_write_or_flush() {
        struct FlushError;

        impl Write for FlushError {
            fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
                Ok(bytes.len())
            }

            fn flush(&mut self) -> io::Result<()> {
                Err(io::ErrorKind::BrokenPipe.into())
            }
        }

        let mut short = [0; 20];
        assert!(matches!(write_8bit(short.as_mut_slice(), 1, 1, Layout::Gray, &[19]), Err(EncodeError::Png(_))));
        assert!(matches!(write_8bit(FlushError, 1, 1, Layout::Gray, &[19]), Err(EncodeError::Png(_))));
    }

    /// An output whose call number `fail_at` fails, by an error or by taking no bytes. Later calls succeed and are counted.
    /// Every write is interrupted once first.
    struct FailsOnce {
        fail_at: usize,
        takes_no_bytes: bool,
        interrupted: bool,
        calls: usize,
        calls_after_the_failure: usize,
        bytes: Vec<u8>,
    }

    impl FailsOnce {
        fn new(fail_at: usize, takes_no_bytes: bool) -> Self {
            Self { fail_at, takes_no_bytes, interrupted: false, calls: 0, calls_after_the_failure: 0, bytes: Vec::new() }
        }

        /// Counts a call, and says whether it is the one that fails.
        fn fails(&mut self) -> bool {
            self.calls_after_the_failure += usize::from(self.calls > self.fail_at);
            self.calls += 1;
            self.calls - 1 == self.fail_at
        }
    }

    impl Write for FailsOnce {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.interrupted = !self.interrupted;
            if self.interrupted {
                return Err(io::ErrorKind::Interrupted.into());
            }
            match self.fails() {
                true if self.takes_no_bytes => Ok(0),
                true => Err(io::ErrorKind::StorageFull.into()),
                false => self.bytes.write(bytes),
            }
        }

        fn flush(&mut self) -> io::Result<()> {
            if self.fails() { Err(io::ErrorKind::StorageFull.into()) } else { Ok(()) }
        }
    }

    #[test]
    fn a_sink_that_failed_gets_no_more_calls() -> Result<(), Box<dyn std::error::Error>> {
        let samples = [7; 64];
        let mut expected = Vec::new();
        write_8bit(&mut expected, 8, 8, Layout::Gray, &samples)?;
        let mut whole = FailsOnce::new(usize::MAX, false);
        write_8bit(&mut whole, 8, 8, Layout::Gray, &samples)?;
        assert_eq!(whole.bytes, expected, "an interrupted write is made again");

        for takes_no_bytes in [false, true] {
            for fail_at in 0..whole.calls {
                let mut sink = FailsOnce::new(fail_at, takes_no_bytes);
                let result = write_8bit(&mut sink, 8, 8, Layout::Gray, &samples);
                assert!(matches!(result, Err(EncodeError::Png(_))), "call {fail_at}: {result:?}");
                assert_eq!(sink.calls_after_the_failure, 0, "call {fail_at} failed, takes no bytes: {takes_no_bytes}");
            }
        }
        Ok(())
    }

    #[test]
    fn decodes_exact_16bit_samples_in_each_layout() -> Result<(), Box<dyn std::error::Error>> {
        let (width, height) = (37, 19);
        for (layout, color, channels) in
            [(Layout::Gray, png::ColorType::Grayscale, 1), (Layout::Rgb, png::ColorType::Rgb, 3), (Layout::Rgba, png::ColorType::Rgba, 4)]
        {
            let expected: Vec<u16> = (0..width * height * channels).map(|i| ((i * 257 + 13) & 0xFFFF) as u16).collect();
            let mut encoded = Vec::new();
            write_16bit(&mut encoded, width, height, layout, &expected)?;

            assert!(encoded.ends_with(b"\0\0\0\0IEND\xaeB\x60\x82"));
            let mut reader = png::Decoder::new(Cursor::new(encoded)).read_info()?;
            let mut decoded = vec![0u8; reader.output_buffer_size().ok_or("output size")?];
            let info = reader.next_frame(&mut decoded)?;
            assert_eq!((info.width, info.height, info.color_type, info.bit_depth), (width, height, color, png::BitDepth::Sixteen));
            let decoded_u16: Vec<u16> = decoded.as_chunks::<2>().0.iter().copied().map(u16::from_be_bytes).collect();
            assert_eq!(decoded_u16, expected);
        }
        Ok(())
    }

    #[test]
    fn rejects_invalid_16bit_dimensions_and_sample_lengths_before_output() {
        let mut encoded = Vec::new();
        for (width, height) in [(0, 1), (1, 0), (u32::MAX, 1), (i32::MAX as u32, i32::MAX as u32)] {
            assert!(matches!(write_16bit(&mut encoded, width, height, Layout::Rgba, &[]), Err(EncodeError::Dimensions(..))));
        }
        for actual in [3, 5] {
            assert!(matches!(
                write_16bit(&mut encoded, 1, 1, Layout::Rgba, &[0u16; 5][..actual]),
                Err(EncodeError::SampleLength { expected: 8, actual: n }) if n == actual * 2
            ));
        }
        assert!(encoded.is_empty());
    }

    #[test]
    fn reads_8bit_images_and_enforces_format_and_dimension_limits() -> Result<(), Box<dyn std::error::Error>> {
        let (width, height) = (19, 11);
        for (layout, channels) in [(Layout::Gray, 1), (Layout::Rgb, 3), (Layout::Rgba, 4)] {
            let expected: Vec<u8> = (0..width * height * channels).map(|i| (i * 29 + 7) as u8).collect();
            let mut encoded = Vec::new();
            write_8bit(&mut encoded, width, height, layout, &expected)?;

            let limits = ReadLimits::new(32, 32, 64 * 1024);
            let decoded = read_8bit(Cursor::new(&encoded), limits)?;
            assert_eq!((decoded.width, decoded.height, decoded.layout), (width, height, layout));
            assert_eq!(decoded.samples, expected);

            let rgba = read_8bit_rgba(Cursor::new(&encoded), limits);
            if layout == Layout::Rgba {
                assert_eq!(rgba?.samples, expected);
            } else {
                assert!(matches!(rgba, Err(DecodeError::UnsupportedFormat)));
            }
        }

        let mut rgba_png = Vec::new();
        write_8bit(&mut rgba_png, 8, 6, Layout::Rgba, &[0x44; 8 * 6 * 4])?;
        assert!(matches!(
            read_8bit_rgba(Cursor::new(&rgba_png), ReadLimits::new(7, 6, 64 * 1024)),
            Err(DecodeError::Dimensions { width: 8, height: 6 })
        ));
        assert!(matches!(
            read_8bit_rgba(Cursor::new(&rgba_png), ReadLimits::new(8, 5, 64 * 1024)),
            Err(DecodeError::Dimensions { width: 8, height: 6 })
        ));
        assert!(matches!(
            read_8bit_rgba(Cursor::new(&rgba_png), ReadLimits::new(32, 32, 100)),
            Err(DecodeError::OutputLimit { actual, limit: 100 }) if actual > 192
        ));
        // Even when the raw pixel buffer (192 B) fits, frame + unfilter workspace exceeds 200 B.
        assert!(matches!(
            read_8bit_rgba(Cursor::new(&rgba_png), ReadLimits::new(32, 32, 200)),
            Err(DecodeError::OutputLimit { actual, limit: 200 }) if actual > 200
        ));

        let mut png16 = Vec::new();
        write_16bit(&mut png16, 2, 2, Layout::Rgba, &[0x1234; 2 * 2 * 4])?;
        assert!(matches!(read_8bit(Cursor::new(&png16), ReadLimits::new(32, 32, 64 * 1024)), Err(DecodeError::UnsupportedFormat)));

        assert!(matches!(read_8bit_rgba(Cursor::new(b"not a png"), ReadLimits::new(32, 32, 64 * 1024)), Err(DecodeError::Png(_))));

        // Corrupt trailing IEND CRC must be rejected by reader.finish().
        let mut corrupt_iend = rgba_png.clone();
        if let Some(last) = corrupt_iend.last_mut() {
            *last ^= 0xff;
        }
        assert!(matches!(read_8bit_rgba(Cursor::new(&corrupt_iend), ReadLimits::new(32, 32, 64 * 1024)), Err(DecodeError::Png(_))));
        Ok(())
    }

    #[test]
    fn rejects_animated_png_streams() -> Result<(), Box<dyn std::error::Error>> {
        let mut encoded = Vec::new();
        let mut encoder = png::Encoder::new(&mut encoded, 2, 2);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_animated(2, 0)?;
        let mut writer = encoder.write_header()?;
        writer.write_image_data(&[0xaa; 16])?;
        writer.write_image_data(&[0xbb; 16])?;
        writer.finish()?;

        assert!(matches!(read_8bit_rgba(Cursor::new(&encoded), ReadLimits::new(32, 32, 64 * 1024)), Err(DecodeError::Animated)));
        Ok(())
    }
}
