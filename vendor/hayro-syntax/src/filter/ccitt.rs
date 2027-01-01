use crate::object::Dict;
use crate::object::dict::keys::{
    BLACK_IS_1, COLUMNS, ENCODED_BYTE_ALIGN, END_OF_BLOCK, END_OF_LINE, K, ROWS,
};
use crate::object::stream::{FilterResult, ImageColorSpace, ImageData, ImageDecodeParams};
use alloc::borrow::Cow;
use alloc::vec::Vec;
use core::iter;
use hayro_ccitt::{DecodeSettings, Decoder, DecoderContext, EncodingMode};

/// PdfCraft patch: `limit` is the most bytes the filter may produce (see `decode_limit`), and
/// `max_pixels` the most pixels (columns × rows) the image may decode to. Craft patch (cut images):
/// `cut` is set when they leave out rows the data holds.
pub(crate) fn decode(
    data: &[u8],
    params: &Dict<'_>,
    image_params: &ImageDecodeParams,
    limit: usize,
    max_pixels: u64,
    cut: &mut bool,
) -> Option<FilterResult<'static>> {
    let k = params.get::<i32>(K).unwrap_or(0);

    // PdfCraft patch: `/Rows 0` means the height is not predetermined (ISO 32000-2 Table 11, and
    // the default), not zero rows. Scanners write it on Group 4 pages, which rendered blank.
    // PdfCraft patch (19): fewer `/Rows` than the image's `/Height` doesn't cut the image short: a
    // plotter driver wrote `/Rows` equal to `/Columns`, and the rows after it were drawn black
    // (#3308). The decoder still stops where the data ends.
    // PdfCraft patch (41): more `/Rows` than the image's `/Height` doesn't make the decoder go
    // past it either: the image is `/Height` rows (ISO 32000-2 Table 87), and a `/Rows` of
    // 1,084,975,104 on 2,592 columns had the size check refuse every page of a scan (PDFBOX-771).
    // `/Rows` counts only for a stream decoded without an image's height.
    let rows = match image_params.height {
        0 => params.get::<u32>(ROWS).unwrap_or(0),
        height => height,
    };
    let end_of_block = params.get::<bool>(END_OF_BLOCK).unwrap_or(true);
    // A `/Columns` past `u32::MAX` is refused: truncated, it would wrap to a small width that
    // passes `ccitt_size_within` and decode the image at the wrong width.
    let columns = match params.get::<usize>(COLUMNS) {
        Some(columns) => u32::try_from(columns).ok()?,
        None => 1728,
    };

    let settings = DecodeSettings {
        columns,
        rows,
        end_of_block,
        end_of_line: params.get::<bool>(END_OF_LINE).unwrap_or(false),
        rows_are_byte_aligned: params.get::<bool>(ENCODED_BYTE_ALIGN).unwrap_or(false),
        encoding: if k < 0 {
            EncodingMode::Group4
        } else if k == 0 {
            EncodingMode::Group3_1D
        } else {
            EncodingMode::Group3_2D { k: k as u32 }
        },
        invert_black: params.get::<bool>(BLACK_IS_1).unwrap_or(false),
    };

    // PdfCraft patch: refuse absurd sizes before the decoder allocates for them.
    if !super::ccitt_size_within(settings.columns, settings.rows, max_pixels) {
        return None;
    }
    // PdfCraft patch: the decoder stops after `rows` rows; with `/Rows 0` (unknown) it ran to the
    // end of the data, and a bit of 2D code can repeat a whole row, so a small stream produced
    // gigabytes. Decode at most the rows that fit the output limit and the pixel limit. The limit
    // counts the stream's own 1-bit rows (`decode_limit`), whatever depth the rows are widened to.
    let mut settings = settings;
    let fit = super::ccitt_max_rows(settings.columns, settings.columns.div_ceil(8), limit, max_pixels);
    // Craft patch (cut images): one row past those that fit is decoded, without keeping it, to say
    // whether the limit leaves any out.
    if settings.rows == 0 || settings.rows > fit {
        settings.rows = fit.saturating_add(1);
    }

    // Whenever possible (if we don't have an indexed color space), we convert
    // the data as 8-bit instead of 1-bit, so that it can be easier converted
    // into an RGBA8 image.

    let (decoded, decoded_rows, bpc) = if image_params.is_indexed {
        struct BitPackDecoder {
            output: Vec<u8>,
            decoded_rows: u32,
            /// The rows to keep: those after them are only counted.
            fit: u32,
            buffer: u8,
            bit_count: u8,
        }

        impl BitPackDecoder {
            fn push_bit(&mut self, white: bool) {
                let bit = if white { 1 } else { 0 };
                self.buffer = (self.buffer << 1) | bit;
                self.bit_count += 1;

                if self.bit_count == 8 {
                    self.output.push(self.buffer);
                    self.buffer = 0;
                    self.bit_count = 0;
                }
            }

            fn flush(&mut self) {
                if self.bit_count > 0 {
                    let padded = self.buffer << (8 - self.bit_count);
                    self.output.push(padded);
                    self.buffer = 0;
                    self.bit_count = 0;
                }
            }
        }

        impl Decoder for BitPackDecoder {
            fn push_pixel(&mut self, white: bool) {
                if self.decoded_rows < self.fit {
                    self.push_bit(white);
                }
            }

            fn push_pixel_chunk(&mut self, white: bool, chunk_count: u32) {
                if self.decoded_rows >= self.fit {
                    return;
                }
                let byte = if white { 0xFF } else { 0x00 };
                self.output
                    .extend(iter::repeat_n(byte, chunk_count as usize));
            }

            fn next_line(&mut self) {
                self.decoded_rows += 1;
                self.flush();
            }
        }

        let mut decoder = BitPackDecoder {
            output: Vec::new(),
            decoded_rows: 0,
            fit,
            buffer: 0,
            bit_count: 0,
        };
        let mut context = DecoderContext::new(settings);
        let result = hayro_ccitt::decode(data, &mut decoder, &mut context);

        // If we decoded at least one row, let's be lenient and return what we got.
        // See also 0001763.pdf.
        if result.is_err() && decoder.decoded_rows == 0 {
            return None;
        }

        (decoder.output, decoder.decoded_rows, 1)
    } else {
        struct Luma8Decoder {
            output: Vec<u8>,
            decoded_rows: u32,
            /// The rows to keep: those after them are only counted.
            fit: u32,
        }

        impl Decoder for Luma8Decoder {
            fn push_pixel(&mut self, white: bool) {
                if self.decoded_rows < self.fit {
                    self.output.push(if white { 0xFF } else { 0x00 });
                }
            }

            fn push_pixel_chunk(&mut self, white: bool, chunk_count: u32) {
                if self.decoded_rows >= self.fit {
                    return;
                }
                let byte = if white { 0xFF } else { 0x00 };
                self.output
                    .extend(iter::repeat_n(byte, chunk_count as usize * 8));
            }

            fn next_line(&mut self) {
                self.decoded_rows += 1;
            }
        }

        let mut decoder = Luma8Decoder {
            output: Vec::new(),
            decoded_rows: 0,
            fit,
        };
        let mut context = DecoderContext::new(settings);
        let result = hayro_ccitt::decode(data, &mut decoder, &mut context);

        if result.is_err() && decoder.decoded_rows == 0 {
            return None;
        }

        (decoder.output, decoder.decoded_rows, 8)
    };
    *cut = decoded_rows > fit;
    if *cut {
        warn!("ccitt stream stopped at its decode limit of {fit} rows");
    }
    if fit == 0 {
        return None;
    }

    Some(FilterResult {
        data: Cow::Owned(decoded),
        image_data: Some(ImageData {
            alpha: None,
            color_space: Some(ImageColorSpace::Gray),
            bits_per_component: bpc,
            width: settings.columns,
            height: image_params.height,
        }),
    })
}

#[cfg(test)]
mod tests {
    use super::decode;
    use crate::object::stream::ImageDecodeParams;
    use crate::object::{Dict, FromBytes};

    // Craft patch (cut images): one horizontal-mode row, two V0 codes for each of the next
    // three all-black rows, then EOFB.
    const ALL_BLACK_8X4: [u8; 6] = [0x26, 0xa2, 0xfe, 0x00, 0x20, 0x02];

    #[test]
    fn columns_past_u32_max_are_refused_not_wrapped() {
        let params = ImageDecodeParams { width: 8, height: 4, ..Default::default() };
        let decoded = |dict: &[u8]| decode(&ALL_BLACK_8X4, &Dict::from_bytes(dict).unwrap(), &params, 1 << 20, 1 << 28, &mut false);
        assert!(decoded(b"<< /K -1 /Columns 8 >>").is_some());
        // 2^32 + 8 would wrap to 8 columns.
        assert!(decoded(b"<< /K -1 /Columns 4294967304 >>").is_none());
    }

    /// Craft patch (cut images): the rows that fit the byte limit are kept, whole, and the image is
    /// cut only when its data holds another row.
    #[test]
    fn only_a_limit_that_leaves_rows_out_cuts() {
        let dict = Dict::from_bytes(b"<< /K -1 /Columns 8 >>").unwrap();
        // An encoded row is one byte; an indexed image keeps it so, and another gets one per pixel.
        for (is_indexed, row_bytes) in [(true, 1), (false, 8)] {
            let decoded = |height, limit| {
                let params = ImageDecodeParams { width: 8, height, is_indexed, ..Default::default() };
                let mut cut = false;
                let decoded = decode(&ALL_BLACK_8X4, &dict, &params, limit, 1 << 28, &mut cut);
                (decoded.map(|d| d.data.len() / row_bytes), cut)
            };
            assert_eq!(decoded(4, 3), (Some(3), true));
            assert_eq!(decoded(4, 4), (Some(4), false));
            // The data ends at the limit, before the image's height does.
            assert_eq!(decoded(5, 4), (Some(4), false));
            // Without a height, the rows are those the data holds.
            assert_eq!(decoded(0, 3), (Some(3), true));
            assert_eq!(decoded(0, 4), (Some(4), false));
            // No row fits.
            assert_eq!(decoded(4, 0), (None, true));
        }
        // No row fits, and the data holds none.
        let params = ImageDecodeParams { width: 8, height: 4, ..Default::default() };
        let mut cut = false;
        assert!(decode(&[], &dict, &params, 0, 1 << 28, &mut cut).is_none());
        assert!(!cut);
    }

    /// The image's 32 pixels are decoded with a pixel limit of 32 and refused with one of 31.
    #[test]
    fn the_pixel_limit_given_is_the_one_applied() {
        let params = ImageDecodeParams { width: 8, height: 4, ..Default::default() };
        let dict = Dict::from_bytes(b"<< /K -1 /Columns 8 >>").unwrap();
        let decoded = |max_pixels| decode(&ALL_BLACK_8X4, &dict, &params, 1 << 20, max_pixels, &mut false);
        assert_eq!(decoded(32).map(|r| r.data.len()), Some(32));
        assert!(decoded(31).is_none());
    }
}
