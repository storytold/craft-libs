//! Write plain 8-bit and 16-bit PNGs from packed samples.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

use std::io::{self, Write};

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

#[cfg(test)]
mod tests {
    use std::io::{self, Cursor};

    use super::{EncodeError, Layout, Write, write_8bit, write_16bit};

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
}
