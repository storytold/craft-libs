//! A first-stream reader over compressed bytes the caller already holds.

use std::io::{self, Read};

use crate::bitreader::BitReader;
use crate::block::Block;
use crate::header::Header;

/// Decode one bzip2 stream without copying or capping its compressed block bytes.
///
/// The block parser retains its normal scratch and CRC checks. Output is written
/// only into the caller's slice; concatenated streams and trailing bytes are ignored.
pub struct SliceDecoderReader<'a> {
    bits: BitReader<'a>,
    block: Block,
    done: bool,
}

impl<'a> SliceDecoderReader<'a> {
    /// Read a validated bzip2 header and borrow the remaining compressed input.
    pub fn new(input: &'a [u8]) -> io::Result<Self> {
        let header = input
            .get(..4)
            .ok_or_else(|| io::Error::from(io::ErrorKind::UnexpectedEof))?;
        let header = Header::parse([header[0], header[1], header[2], header[3]])?;
        let rest = input
            .get(4..)
            .ok_or_else(|| io::Error::from(io::ErrorKind::UnexpectedEof))?;
        Ok(Self {
            bits: BitReader::new(rest),
            block: Block::new(header),
            done: false,
        })
    }
}

impl Read for SliceDecoderReader<'_> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if self.done || out.is_empty() {
            return Ok(0);
        }
        loop {
            if self.block.is_not_ready() {
                self.block.set_ready_for_read();
            }
            let boundary = self.block.is_ready_for_read();
            let read = self.block.read(&mut self.bits, out)?;
            if read != 0 {
                return Ok(read);
            }
            if boundary {
                // At a block boundary zero means the first stream's FINAL marker,
                // not a request to interpret a concatenated stream's header.
                self.done = true;
                return Ok(0);
            }
        }
    }
}
