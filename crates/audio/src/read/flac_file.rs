//! `.flac` files on the native path (RFC 9639): the metadata blocks, then an index of the audio
//! frames, built in one pass over the file when it is opened.
//!
//! FLAC frames carry no length. A frame starts at a sync code whose header passes its CRC-8 and
//! matches the STREAMINFO; it ends where the bytes since its start pass the CRC-16 of the frame
//! footer and the next frame starts (or the file ends). A frame that fails its CRC-16 is dropped
//! from the index, and the frame numbers of the frames after it say how much audio was lost: the
//! reader plays that as silence, so the audio after a damaged frame keeps its place.

use super::source::Src;
use crate::flac_decode::{Decoder, HeaderFields, StreamInfo, crc16_update};
use crate::{AudioError, Result};

/// Metadata blocks read before the audio; real files have a handful.
const MAX_BLOCKS: usize = 4096;
/// Bytes read from the source at a time while indexing.
const WINDOW: usize = 1 << 16;
/// The most bytes a frame header takes, sync code to CRC-8.
const HEADER: usize = 16;
/// The fewest bytes a frame takes: a header, one subframe header and the CRC-16.
const MIN_FRAME: u64 = 8;
/// The longest run of lost audio believed when STREAMINFO gives no length; a frame number that
/// jumps further is not a loss.
const MAX_GAP: u64 = 1 << 20;

/// One frame of the index.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct FlacFrame {
    /// Where the frame starts in the file, and its length in bytes.
    pub(super) offset: u64,
    pub(super) len: u32,
    /// Lost frames (silence) before this one.
    pub(super) lost: u64,
    /// Where the silence for `lost` starts on the decoded timeline; the frame itself starts
    /// `lost` later.
    pub(super) start: u64,
}

/// An opened `.flac` file.
pub(super) struct FlacFile {
    pub(super) info: StreamInfo,
    /// `fLaC`, the STREAMINFO block and the Vorbis comment block when there is one: the
    /// configuration [`crate::TrackDecoder`] takes for FLAC, with the channel mask comment.
    pub(super) extradata: Vec<u8>,
    pub(super) frames: Vec<FlacFrame>,
    /// The end of the decoded timeline, lost frames included.
    pub(super) end: u64,
}

fn malformed(why: &str) -> AudioError {
    AudioError::Malformed(format!("FLAC: {why}"))
}

/// Open the `.flac` stream that starts at `at` (after any ID3v2 tags).
pub(super) fn open(src: &Src<'_>, at: u64) -> Result<FlacFile> {
    if src.bytes(at, 4).as_deref() != Some(b"fLaC") {
        return Err(malformed("missing fLaC marker"));
    }
    let size = src.size();
    let mut pos = at + 4;
    let mut info = None;
    let mut comments: Option<Vec<u8>> = None;
    let mut blocks = 0;
    loop {
        blocks += 1;
        if blocks > MAX_BLOCKS {
            return Err(malformed("too many metadata blocks"));
        }
        let head = src.be_u32(pos).ok_or_else(|| malformed("truncated metadata"))?;
        let (last, kind, len) = (head >> 31 == 1, (head >> 24) & 0x7F, u64::from(head & 0x00FF_FFFF));
        let body = pos + 4;
        if body + len > size {
            return Err(malformed("a metadata block runs past the end of the file"));
        }
        match (kind, info.is_some()) {
            (0, false) => {
                let bytes = src.read(body, 34.min(len as usize))?;
                let parsed = StreamInfo::parse(&bytes).map_err(|e| malformed(&e.to_string()))?;
                if parsed.sample_rate == 0 {
                    return Err(malformed("the sample rate is zero"));
                }
                info = Some(parsed);
            }
            (0, true) => return Err(malformed("a second STREAMINFO block")),
            (_, false) => return Err(malformed("STREAMINFO is not the first metadata block")),
            (127, _) => return Err(malformed("forbidden metadata block type")),
            (4, true) if comments.is_none() => comments = Some(src.read(body, len as usize)?),
            _ => {}
        }
        pos = body + len;
        if last {
            break;
        }
    }
    let info = info.ok_or_else(|| malformed("no STREAMINFO"))?;
    let extradata = extradata(src.read(at + 8, 34)?, comments.as_deref());
    let (frames, end) = Indexer::new(src, info).index(pos)?;
    Ok(FlacFile { info, extradata, frames, end })
}

/// `fLaC`, the STREAMINFO block and the Vorbis comment block, as one FLAC header.
fn extradata(streaminfo: Vec<u8>, comments: Option<&[u8]>) -> Vec<u8> {
    let mut out = b"fLaC".to_vec();
    out.extend_from_slice(&[if comments.is_some() { 0x00 } else { 0x80 }, 0, 0, 34]);
    out.extend_from_slice(&streaminfo);
    if let Some(c) = comments {
        let len = c.len() as u32;
        out.extend_from_slice(&(0x8400_0000 | len).to_be_bytes());
        out.extend_from_slice(c);
    }
    out
}

/// How the search for a frame's end came out.
enum End {
    /// The frame is whole and ends here, where the next frame (if any) starts.
    Whole(u64, Option<HeaderFields>),
    /// The frame failed its CRC-16; the next frame starts at the first offset, if one was found,
    /// else the search goes on from the second.
    Damaged(Option<(u64, HeaderFields)>, u64),
}

/// Builds the frame index, reading the file in windows.
struct Indexer<'s, 'a> {
    src: &'s Src<'a>,
    size: u64,
    dec: Decoder,
    info: StreamInfo,
    /// The window's start and bytes.
    at: u64,
    buf: Vec<u8>,
    /// Bytes still to be stepped over: a file whose damage would make indexing take longer than a
    /// few passes over it is refused.
    budget: u64,
    /// The stream's block strategy, from its first frame.
    variable: Option<bool>,
    /// Samples per frame of a fixed block size stream.
    nominal: u64,
}

impl<'s, 'a> Indexer<'s, 'a> {
    fn new(src: &'s Src<'a>, info: StreamInfo) -> Indexer<'s, 'a> {
        let size = src.size();
        Indexer {
            src,
            size,
            dec: Decoder::new(info),
            info,
            at: 0,
            buf: Vec::new(),
            budget: size.saturating_mul(4).saturating_add(1 << 26),
            variable: None,
            nominal: u64::from(info.max_block_size),
        }
    }

    /// The bytes from `p` to the end of the window, at least `n` of them unless the file ends
    /// first; the window moves to `p` only when it holds fewer.
    fn get(&mut self, p: u64, n: usize) -> Result<&[u8]> {
        let end = p.saturating_add(n as u64).min(self.size);
        if p < self.at || end > self.at + self.buf.len() as u64 {
            self.buf = self.src.read_upto(p, WINDOW.max(n))?;
            self.at = p;
        }
        let from = usize::try_from(p - self.at).unwrap_or(usize::MAX);
        Ok(self.buf.get(from..).unwrap_or_default())
    }

    /// The frame header at `p`, if a valid one of this stream's block strategy starts there.
    fn header_at(&mut self, p: u64) -> Result<Option<HeaderFields>> {
        let variable = self.variable;
        let dec = self.dec;
        let b = self.get(p, HEADER)?;
        if b.len() < 2 || b[0] != 0xFF || b[1] & 0xFE != 0xF8 {
            return Ok(None);
        }
        Ok(dec.header_fields(b).filter(|h| variable.is_none_or(|v| v == h.variable)))
    }

    fn spend(&mut self, n: u64) -> Result<()> {
        self.budget = self.budget.checked_sub(n).ok_or_else(|| malformed("too much damage to index the frames"))?;
        Ok(())
    }

    /// The first frame header at or after `p`.
    fn next_header(&mut self, mut p: u64) -> Result<Option<(u64, HeaderFields)>> {
        while p < self.size {
            if let Some(h) = self.header_at(p)? {
                return Ok(Some((p, h)));
            }
            self.spend(1)?;
            p += 1;
        }
        Ok(None)
    }

    /// The first sample of the frame `h` heads, as its number counts it.
    fn coded(&self, h: &HeaderFields) -> u64 {
        if h.variable { h.number } else { h.number.saturating_mul(self.nominal) }
    }

    /// The most bytes the frame `h` heads can take: 40 bits a sample is more than verbatim
    /// subframes of the widest samples need.
    fn bound(&self, h: &HeaderFields) -> u64 {
        let coded = (h.block_size as u64).saturating_mul(u64::from(self.info.channels)).saturating_mul(5).saturating_add(1024);
        coded.max(u64::from(self.info.max_frame_size))
    }

    /// Where the frame `h` at `s` ends.
    fn frame_end(&mut self, s: u64, h: &HeaderFields) -> Result<End> {
        let successor = self.coded(h).saturating_add(h.block_size as u64);
        let limit = s.saturating_add(self.bound(h));
        let mut first_after = None;
        let mut crc = 0u16;
        let mut p = s;
        loop {
            if p == self.size {
                if crc == 0 {
                    return Ok(End::Whole(p, None));
                }
                return self.tail(s, h, first_after);
            }
            if p >= s + MIN_FRAME
                && let Some(next) = self.header_at(p)?
            {
                if crc == 0 {
                    return Ok(End::Whole(p, Some(next)));
                }
                // The next frame's header, by its number: this frame is damaged.
                if self.coded(&next) == successor {
                    return Ok(End::Damaged(Some((p, next)), p));
                }
                first_after.get_or_insert((p, next));
            }
            if p >= limit {
                return Ok(End::Damaged(first_after, p));
            }
            // Step over the window's bytes up to the next possible sync code at once.
            let stop = limit.min(self.size);
            let b = self.get(p, HEADER)?;
            let room = usize::try_from(stop - p).unwrap_or(usize::MAX).min(b.len());
            let run = b[..room].iter().skip(1).position(|&x| x == 0xFF).map_or(room, |i| i + 1).max(1);
            let run = if p < s + MIN_FRAME { run.min(usize::try_from(s + MIN_FRAME - p).unwrap_or(1)) } else { run };
            crc = crc16_update(crc, &b[..run]);
            self.spend(run as u64)?;
            p += run as u64;
        }
    }

    /// The last frame, when the bytes to the end of the file do not pass its CRC-16: other data
    /// may follow it (an ID3v1 or APE tag), so the frame is decoded to find its length.
    fn tail(&mut self, s: u64, h: &HeaderFields, first_after: Option<(u64, HeaderFields)>) -> Result<End> {
        let bytes = self.src.read_upto(s, usize::try_from(self.bound(h)).unwrap_or(usize::MAX))?;
        match self.dec.decode_frame(&bytes) {
            Ok(frame) => Ok(End::Whole(s + frame.size as u64, None)),
            Err(_) => Ok(End::Damaged(first_after, self.size)),
        }
    }

    /// The index of the frames from `first`, and the end of the decoded timeline.
    fn index(mut self, first: u64) -> Result<(Vec<FlacFrame>, u64)> {
        let total = self.info.total_samples;
        let mut frames = Vec::new();
        let (mut expected, mut timeline) = (0u64, 0u64);
        let mut cand = self.next_header(first)?;
        while let Some((s, h)) = cand {
            if self.variable.is_none() {
                self.variable = Some(h.variable);
                if self.nominal == 0 {
                    self.nominal = h.block_size as u64;
                }
            }
            cand = match self.frame_end(s, &h)? {
                End::Whole(e, next) => {
                    let coded = self.coded(&h);
                    let block = h.block_size as u64;
                    // Never past the declared length; without one, a jump longer than any loss
                    // believed is not one.
                    let room = if total > 0 { total.saturating_sub(expected) } else { MAX_GAP };
                    let lost = Some(coded.saturating_sub(expected)).filter(|&l| l <= room).unwrap_or(0);
                    let len = u32::try_from(e - s).map_err(|_| malformed("a frame is too long"))?;
                    frames.push(FlacFrame { offset: s, len, lost, start: timeline });
                    timeline = timeline.saturating_add(lost).saturating_add(block);
                    expected = coded.saturating_add(block);
                    match next {
                        Some(n) => Some((e, n)),
                        None if e < self.size => self.next_header(e)?,
                        None => None,
                    }
                }
                End::Damaged(Some(next), _) => Some(next),
                End::Damaged(None, p) => self.next_header(p)?,
            };
        }
        Ok((frames, timeline))
    }
}

#[cfg(test)]
mod tests {
    use crate::flac_decode::crc16_update;

    const BLOCK: usize = 16;

    fn crc8(data: &[u8]) -> u8 {
        data.iter().fold(0u8, |mut crc, &b| {
            crc ^= b;
            for _ in 0..8 {
                crc = if crc & 0x80 != 0 { crc << 1 ^ 0x07 } else { crc << 1 };
            }
            crc
        })
    }

    /// The header of frame `number` of a 48 kHz, 16-bit mono stream of 16-sample blocks.
    fn header(number: u8) -> Vec<u8> {
        let mut h = vec![0xFF, 0xF8, 0x6A, 0x08, number, (BLOCK - 1) as u8];
        h.push(crc8(&h));
        h
    }

    /// A `.flac` file of verbatim frames holding `frames`.
    fn file(frames: &[[i16; BLOCK]]) -> Vec<u8> {
        let total = (frames.len() * BLOCK) as u64;
        let packed: u64 = 48_000 << 44 | 15 << 36 | total;
        let mut out = b"fLaC".to_vec();
        out.extend_from_slice(&[0x80, 0, 0, 34]);
        out.extend_from_slice(&(BLOCK as u16).to_be_bytes());
        out.extend_from_slice(&(BLOCK as u16).to_be_bytes());
        out.extend_from_slice(&[0; 6]);
        out.extend_from_slice(&packed.to_be_bytes());
        out.extend_from_slice(&[0; 16]);
        for (n, samples) in frames.iter().enumerate() {
            let mut f = header(n as u8);
            f.push(0x02);
            f.extend(samples.iter().flat_map(|s| s.to_be_bytes()));
            f.extend_from_slice(&crc16_update(0, &f).to_be_bytes());
            out.extend_from_slice(&f);
        }
        out
    }

    /// A sync code with a valid header inside a frame's samples does not split the frame.
    #[test]
    fn a_header_inside_frame_data_is_not_a_frame() {
        let mut frames = [[0i16; BLOCK]; 3];
        for (n, f) in frames.iter_mut().enumerate() {
            for (i, s) in f.iter_mut().enumerate() {
                *s = (n * 1000 + i * 37) as i16;
            }
        }
        // Frame 1's samples hold a copy of its own header.
        for (i, pair) in header(1).chunks(2).enumerate() {
            frames[1][2 + i] = i16::from_be_bytes([pair[0], *pair.get(1).unwrap_or(&0)]);
        }
        let (info, buf) = crate::decode(&file(&frames), None).unwrap();
        assert_eq!(info.damaged, 0);
        let want: Vec<f32> = frames.iter().flatten().map(|&s| f32::from(s) / 32768.0).collect();
        assert_eq!(buf.channels, vec![want]);
    }
}
