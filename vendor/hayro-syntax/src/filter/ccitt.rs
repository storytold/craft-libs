use crate::object::Dict;
use crate::object::dict::keys::{
    BLACK_IS_1, COLUMNS, ENCODED_BYTE_ALIGN, END_OF_BLOCK, K, ROWS,
};
use crate::object::stream::{FilterResult, ImageColorSpace, ImageData, ImageDecodeParams};
use alloc::borrow::Cow;
use alloc::vec::Vec;
use core::iter;
use hayro_ccitt::{DecodeSettings, Decoder, DecoderContext, EncodingMode};

/// PdfCraft patch: `limit` is the most bytes the filter may produce (see `decode_limit`), and
/// `max_pixels` the most pixels (columns × rows) the image may decode to.
pub(crate) fn decode(
    data: &[u8],
    params: &Dict<'_>,
    image_params: &ImageDecodeParams,
    limit: usize,
    max_pixels: u64,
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
        // The codes in the data decide whether rows are read by end-of-line codes: 0.5 finds them
        // when the data starts with one, and `/EndOfLine` alone makes it skip byte alignment and
        // search for codes that byte-aligned rows without them don't hold (only the first row then
        // decodes). 0.3 ignored the flag.
        end_of_line: false,
        rows_are_byte_aligned: params.get::<bool>(ENCODED_BYTE_ALIGN).unwrap_or(false),        encoding: if k < 0 {
            EncodingMode::Group4
        } else if k == 0 {
            EncodingMode::Group3_1D
        } else {
            EncodingMode::Group3_2D
        },
        // This reads the rows before damaged data, as before: one bad row doesn't hide the rest.
        strict: false,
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
    settings.rows = if settings.rows == 0 { fit } else { settings.rows.min(fit) };
    if settings.rows == 0 {
        return None;
    }

    // Whenever possible (if we don't have an indexed color space), we convert
    // the data as 8-bit instead of 1-bit, so that it can be easier converted
    // into an RGBA8 image.

    // `/BlackIs1` says a 1 bit is black, so a white sample is 0 then and 255 otherwise. hayro-ccitt
    // 0.5 decodes each row as its black spans (`push_row`) and leaves the colour to the caller,
    // where 0.3 took `invert_black`.
    let black_is_1 = params.get::<bool>(BLACK_IS_1).unwrap_or(false);
    let white_sample = if black_is_1 { 0x00 } else { 0xFF };

    let (decoded, bpc) = if image_params.is_indexed {
        struct BitPackDecoder {
            output: Vec<u8>,
            columns: u32,
            bit_for_white: u8,
            decoded_rows: u32,
            buffer: u8,
            bit_count: u8,
        }

        impl BitPackDecoder {
            fn push_run(&mut self, white: bool, count: u32) {
                let bit = if white { self.bit_for_white } else { 1 - self.bit_for_white };
                for _ in 0..count {
                    self.buffer = (self.buffer << 1) | bit;
                    self.bit_count += 1;

                    if self.bit_count == 8 {
                        self.output.push(self.buffer);
                        self.buffer = 0;
                        self.bit_count = 0;
                    }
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
            fn push_row(&mut self, changes: &[u32]) {
                let columns = self.columns;
                each_run(changes, columns, |white, count| self.push_run(white, count));
                self.decoded_rows += 1;
                self.flush();
            }
        }

        let mut decoder = BitPackDecoder {
            output: Vec::new(),
            columns,
            bit_for_white: 1 - u8::from(black_is_1),
            decoded_rows: 0,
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

        (decoder.output, 1)
    } else {
        struct Luma8Decoder {
            output: Vec<u8>,
            columns: u32,
            white_sample: u8,
            decoded_rows: u32,
        }

        impl Decoder for Luma8Decoder {
            fn push_row(&mut self, changes: &[u32]) {
                let columns = self.columns;
                let white_sample = self.white_sample;
                each_run(changes, columns, |white, count| {
                    let byte = if white { white_sample } else { !white_sample };
                    self.output.extend(iter::repeat_n(byte, count as usize));
                });
                self.decoded_rows += 1;
            }
        }

        let mut decoder = Luma8Decoder {
            output: Vec::new(),
            columns,
            white_sample,
            decoded_rows: 0,
        };
        let mut context = DecoderContext::new(settings);
        let result = hayro_ccitt::decode(data, &mut decoder, &mut context);

        if result.is_err() && decoder.decoded_rows == 0 {
            return None;
        }

        (decoder.output, 8)
    };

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

/// Calls `run` for each of a decoded row's runs, `columns` pixels in all: a row starts white and
/// each change (strictly ascending, below `columns`) swaps the colour. Changes out of order and
/// past the row's end are clamped, and a row that comes up short continues its last colour to
/// `columns` (an odd number of changes ends the row black, as the decoder's contract says).
pub(crate) fn each_run(changes: &[u32], columns: u32, mut run: impl FnMut(bool, u32)) {
    let mut x = 0;
    let mut white = true;
    for &change in changes {
        let change = change.clamp(x, columns);
        if change > x {
            run(white, change - x);
            x = change;
        }
        white = !white;
    }
    if x < columns {
        run(white, columns - x);
    }
}

#[cfg(test)]
mod tests {
    use super::decode;
    use crate::object::stream::ImageDecodeParams;
    use crate::object::{Dict, FromBytes};

    // An 8 x 4 all-black Group 4 stream: one horizontal-mode row, three V0 rows, then EOFB.
    const ALL_BLACK_8X4: [u8; 6] = [0x26, 0xa2, 0xfe, 0x00, 0x20, 0x02];

    #[test]
    fn columns_past_u32_max_are_refused_not_wrapped() {
        let params = ImageDecodeParams { width: 8, height: 4, ..Default::default() };
        let decoded = |dict: &[u8]| decode(&ALL_BLACK_8X4, &Dict::from_bytes(dict).unwrap(), &params, 1 << 20, 1 << 28);
        assert!(decoded(b"<< /K -1 /Columns 8 >>").is_some());
        // 2^32 + 8 would wrap to 8 columns.
        assert!(decoded(b"<< /K -1 /Columns 4294967304 >>").is_none());
    }

    /// The image's 32 pixels are decoded with a pixel limit of 32 and refused with one of 31.
    #[test]
    fn the_pixel_limit_given_is_the_one_applied() {
        let params = ImageDecodeParams { width: 8, height: 4, ..Default::default() };
        let dict = Dict::from_bytes(b"<< /K -1 /Columns 8 >>").unwrap();
        let decoded = |max_pixels| decode(&ALL_BLACK_8X4, &dict, &params, 1 << 20, max_pixels);
        assert_eq!(decoded(32).map(|r| r.data.len()), Some(32));
        assert!(decoded(31).is_none());
    }

    /// Two 8-pixel Group 3 rows, each four white samples and four black, with an end-of-line code
    /// after 23 or more fill zeros (the second EOL ends 40 bits after the first). PdfCraft #8911's
    /// fax writes rows this way; hayro-ccitt 0.3 stopped at the first row, so the page drew blank.
    #[test]
    fn fill_before_an_end_of_line_does_not_hide_the_next_row() {
        const TWO_ROWS: [u8; 10] = [0x00, 0x1b, 0x60, 0x00, 0x00, 0x00, 0x1b, 0x60, 0x00, 0x00];
        let params = ImageDecodeParams { width: 8, height: 2, ..Default::default() };
        let dict = Dict::from_bytes(b"<< /K 0 /Columns 8 >>").unwrap();
        let decoded = decode(&TWO_ROWS, &dict, &params, 1 << 20, 1 << 20).unwrap();
        let row = [0xFF, 0xFF, 0xFF, 0xFF, 0x00, 0x00, 0x00, 0x00];
        assert_eq!(decoded.data.as_ref(), [row, row].concat());
    }

    /// `/EndOfLine true` on byte-aligned rows that carry no end-of-line codes must not turn off
    /// byte alignment: hayro-ccitt 0.5 reads the flag as "look for these codes", and searching for
    /// them skips the second row. Both rows decode.
    #[test]
    fn end_of_line_does_not_hide_aligned_rows_without_codes() {
        const TWO_ROWS: [u8; 11] = [0xB6, 0xB6, 0x00, 0x10, 0x01, 0x00, 0x10, 0x01, 0x00, 0x10, 0x01];
        let params = ImageDecodeParams { width: 8, height: 2, ..Default::default() };
        let dict = Dict::from_bytes(b"<< /K 0 /Columns 8 /EndOfLine true /EncodedByteAlign true >>").unwrap();
        let decoded = decode(&TWO_ROWS, &dict, &params, 1 << 20, 1 << 20).unwrap();
        let row = [0xFF, 0xFF, 0xFF, 0xFF, 0x00, 0x00, 0x00, 0x00];
        assert_eq!(decoded.data.as_ref(), [row, row].concat());
    }
}
