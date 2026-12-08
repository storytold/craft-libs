//! bzip2 decoding APIs

use std::convert::TryInto;

pub use self::error::DecoderError;
pub use self::reader::DecoderReader;
pub use self::slice::SliceDecoderReader;
use crate::bitreader::BitReader;
use crate::block::Block;
use crate::header::Header;

mod error;
mod reader;
mod slice;

/// A low-level decoder implementation
///
/// This decoder does no IO by itself, instead enough data
/// has to be written to it in order for it to be able
/// to decode the next block. After that the decompressed content
/// for the block can be read until all of the data from the block
/// has been exhausted.
/// Repeating this process for every block in sequence will result
/// into the entire file being decompressed.
///
/// ```rust
/// use bzip2_rs::decoder::{Decoder, ReadState, WriteState};
///
/// # fn main() -> Result<(), Box<dyn std::error::Error>> {
/// let mut compressed_file: &[u8] = include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/text.bz2")).as_ref();
/// let mut output = Vec::new();
///
/// let mut decoder = Decoder::new();
///
/// assert!(
///     !compressed_file.is_empty(),
///     "empty files will cause the following loop to spin forever"
/// );
///
/// let mut buf = [0; 1024];
/// loop {
///     match decoder.read(&mut buf)? {
///         ReadState::NeedsWrite(space) => {
///             // `Decoder` needs more data to be written to it before it
///             // can decode the next block.
///             // If we reached the end of the file `compressed_file.len()` will be 0,
///             // signaling to the `Decoder` that the last block is smaller and it can
///             // proceed with reading.
///             match decoder.write(&compressed_file)? {
///                 WriteState::NeedsRead => unreachable!(),
///                 WriteState::Written(written) => compressed_file = &compressed_file[written..],
///             };
///         }
///         ReadState::Read(n) => {
///             // `n` uncompressed bytes have been read into `buf`
///             output.extend_from_slice(&buf[..n]);
///         }
///         ReadState::Eof => {
///             // we reached the end of the file
///             break;
///         }
///     }
/// }
///
/// // `output` contains the decompressed file
/// let decompressed_file: &[u8] = include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/text.ref")).as_ref();
/// assert_eq!(output, decompressed_file);
/// #
/// # Ok(())
/// # }
/// ```
pub struct Decoder {
    header_block: Option<(Header, Block)>,

    skip_bits: usize,
    in_buf: Vec<u8>,

    eof: bool,
}

/// State returned by [`Decoder::write`]
pub enum WriteState {
    /// Enough data has already been written to [`Decoder`]
    /// in order for it to be able to decode the next block.
    /// Now call [`Decoder::read`] to read the decompressed data.
    NeedsRead,
    /// N. number of bytes have been written.
    Written(usize),
}

/// State returned by [`Decoder::read`]
pub enum ReadState {
    /// Not enough data has been written to the underlying [`Decoder`]
    /// in order to allow the next block to be decoded. Call
    /// [`Decoder::write`] to write more data. If the end of the file
    /// has been reached, call [`Decoder::write`] with an empty buffer.
    NeedsWrite(usize),
    /// N. number of data has been read
    Read(usize),
    /// The end of the compressed file has been reached and
    /// there is no more data to read
    Eof,
}

impl Decoder {
    /// Construct a new [`Decoder`], ready to decompress a new bzip2 file
    pub fn new() -> Self {
        Self {
            header_block: None,

            skip_bits: 0,
            in_buf: Vec::new(),

            eof: false,
        }
    }

    fn space(&self) -> usize {
        match &self.header_block {
            Some((_, block)) if block.is_reading() => 0,
            Some((header, _)) => {
                let max_length = header.max_blocksize() as usize + (self.skip_bits / 8) + 1;
                max_length - self.in_buf.len()
            }
            None => {
                Header::from_raw_blocksize(1)
                    .expect("blocksize is valid")
                    .max_blocksize() as usize
                    + 4
            }
        }
    }

    /// Write more compressed data into this [`Decoder`]
    ///
    /// See the documentation for [`WriteState`] to decide
    /// what to do next.
    pub fn write(&mut self, buf: &[u8]) -> Result<WriteState, DecoderError> {
        let space = self.space();

        match &mut self.header_block {
            Some((_, block)) if block.is_reading() => Ok(WriteState::NeedsRead),
            Some((header, block)) => {
                let written = space.min(buf.len());

                self.in_buf.extend_from_slice(&buf[..written]);

                let minimum = (self.skip_bits / 8) + header.max_blocksize() as usize;
                if buf.is_empty() || self.in_buf.len() >= minimum {
                    block.set_ready_for_read();
                }

                Ok(WriteState::Written(written))
            }
            None => {
                let written = space.min(buf.len());
                self.in_buf.extend_from_slice(&buf[..written]);

                if self.in_buf.len() < 4 {
                    return Ok(WriteState::Written(buf.len()));
                }

                let header = Header::parse(self.in_buf[..4].try_into().unwrap())?;
                let block = Block::new(header.clone());
                self.header_block = Some((header, block));

                self.skip_bits = 4 * 8;

                if written == buf.len() {
                    return Ok(WriteState::Written(written));
                }

                match self.write(&buf[written..])? {
                    WriteState::NeedsRead => unreachable!(),
                    WriteState::Written(n) => Ok(WriteState::Written(n + written)),
                }
            }
        }
    }

    /// Read more decompressed data from this [`Decoder`]
    ///
    /// See the documentation for [`ReadState`] to decide
    /// what to do next.
    pub fn read(&mut self, buf: &mut [u8]) -> Result<ReadState, DecoderError> {
        match &mut self.header_block {
            Some(_) if self.eof => Ok(ReadState::Eof),
            Some((_, block)) if block.is_not_ready() => Ok(ReadState::NeedsWrite(self.space())),
            Some((_, block)) => {
                let mut reader = BitReader::new(&self.in_buf);
                reader.advance_by(self.skip_bits);

                let ready_for_read = block.is_ready_for_read();

                let read = block.read(&mut reader, buf)?;

                // A ready block that became not ready without yielding data consumed the footer.
                // Report EOF now so the high-level reader does not read its source again.
                if ready_for_read && block.is_not_ready() {
                    self.eof = true;
                    return Ok(ReadState::Eof);
                }

                self.skip_bits = reader.position();

                if block.is_not_ready() {
                    let bytes = self.skip_bits / 8;

                    self.in_buf.drain(..bytes);

                    self.skip_bits -= bytes * 8;
                }

                if read == 0 {
                    Ok(ReadState::NeedsWrite(self.space()))
                } else {
                    Ok(ReadState::Read(read))
                }
            }
            None => Ok(ReadState::NeedsWrite(self.space())),
        }
    }
}

impl Default for Decoder {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{self, Read};

    const PLAIN: &[u8] = b"Craft bzip2 footer and completed block test";
    const COMPRESSED: &[u8] = &[
        66, 90, 104, 49, 49, 65, 89, 38, 83, 89, 140, 180, 82, 45, 0, 0, 3, 157, 128, 64, 0, 16, 0,
        8, 0, 63, 47, 220, 16, 32, 0, 34, 154, 54, 160, 50, 49, 5, 48, 154, 104, 13, 49, 26, 240,
        70, 142, 98, 211, 114, 71, 19, 99, 79, 119, 93, 208, 184, 99, 120, 88, 33, 234, 89, 119,
        241, 119, 36, 83, 133, 9, 8, 203, 69, 34, 208,
    ];

    #[test]
    fn consuming_the_stream_footer_reports_eof_immediately() {
        let mut decoder = Decoder::new();
        assert!(
            matches!(decoder.write(COMPRESSED).unwrap(), WriteState::Written(n) if n == COMPRESSED.len())
        );
        let mut output = [0; 64];
        loop {
            match decoder.read(&mut output).unwrap() {
                ReadState::NeedsWrite(_) => {
                    decoder.write(&[]).unwrap();
                }
                ReadState::Read(n) => {
                    assert_eq!(&output[..n], PLAIN);
                    break;
                }
                ReadState::Eof => panic!("data precedes the footer"),
            }
        }
        assert!(matches!(
            decoder.read(&mut output).unwrap(),
            ReadState::NeedsWrite(_)
        ));
        decoder.write(&[]).unwrap();
        assert!(matches!(decoder.read(&mut output).unwrap(), ReadState::Eof));
    }

    #[test]
    fn finishing_a_data_block_discards_its_compressed_prefix() {
        let mut decoder = Decoder::new();
        decoder.write(COMPRESSED).unwrap();
        decoder.write(&[]).unwrap();
        let mut output = [0; 64];
        assert!(
            matches!(decoder.read(&mut output).unwrap(), ReadState::Read(n) if n == PLAIN.len())
        );
        let consumed = decoder.skip_bits / 8;
        assert!(consumed > 4);
        assert!(matches!(
            decoder.read(&mut output).unwrap(),
            ReadState::NeedsWrite(_)
        ));
        assert_eq!(decoder.in_buf, COMPRESSED[consumed..]);
        assert!(decoder.skip_bits < 8);
    }

    #[test]
    fn decoder_reader_does_not_read_again_after_the_stream_footer() {
        struct BlockThenFooter<'a> {
            remaining: &'a [u8],
            eof_reads: usize,
        }
        impl Read for BlockThenFooter<'_> {
            fn read(&mut self, output: &mut [u8]) -> io::Result<usize> {
                // This small stream needs an empty write to start its data block and another to
                // start its footer. Once it has done both, the reader has no more work to request.
                if self.eof_reads == 2 {
                    return Err(io::Error::other("compressed source read after the footer"));
                }
                let read = self.remaining.read(output)?;
                if read == 0 {
                    self.eof_reads += 1;
                }
                Ok(read)
            }
        }
        let mut reader = DecoderReader::new(BlockThenFooter {
            remaining: COMPRESSED,
            eof_reads: 0,
        });
        let mut output = Vec::new();
        reader.read_to_end(&mut output).unwrap();
        assert_eq!(output, PLAIN);
    }
}
