//! `.flac` files on the native path (RFC 9639): the metadata blocks, then an index of the audio
//! frames, built in one pass over the file when it is opened.
//!
//! FLAC frames carry no length. A frame starts at a sync code whose header passes its CRC-8 and
//! matches the STREAMINFO, and its subframes say where it ends: the indexer reads them as the
//! decoder does and keeps the frame when the CRC-16 of its footer holds, and the next frame
//! starts where it ends, so a copy of a frame header in an intact frame's samples is read past
//! like any other samples. A frame that does not decode is dropped from the index, the
//! search for the next frame goes on from the byte after its start, and the frame numbers of the
//! frames after it say how much audio was lost: the reader plays that as silence, so the audio
//! after a damaged frame keeps its place.

use super::source::Src;
use crate::flac_decode::{DecodeError, Decoder, HeaderFields, StreamInfo};
use crate::{AudioError, Result};

/// Metadata blocks read before the audio; real files have a handful.
const MAX_BLOCKS: usize = 4096;
/// Bytes read from the source at a time while indexing.
const WINDOW: usize = 1 << 16;
/// The most bytes a frame header takes, sync code to CRC-8.
const HEADER: usize = 16;
/// The longest run of lost audio believed when STREAMINFO gives no length; a frame number that
/// jumps further is not a loss.
const MAX_GAP: u64 = 1 << 20;
/// The most bytes a frame is read from while indexing. STREAMINFO's maximum frame size is a
/// 24-bit field, so no stream can declare a frame this long, and it is over seven times what the
/// largest frame takes verbatim (65,536 samples of 8 channels at 33 bits). A frame that needs more
/// is taken for damage, so a damaged frame cannot make indexing read most of the file at once.
const MAX_FRAME: u64 = 1 << 24;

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
    /// Whether a frame was found that did not decode.
    pub(super) rejected: bool,
}

fn malformed(why: &str) -> AudioError {
    AudioError::Malformed(format!("FLAC: {why}"))
}

/// Open the `.flac` stream that starts at `at` (after any ID3v2 tags).
pub(super) fn open(src: &Src<'_>, at: u64) -> Result<FlacFile> {
    if src.read(at, 4)? != b"fLaC" {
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
        let head = src.read(pos, 4)?;
        let head = u32::from_be_bytes([head[0], head[1], head[2], head[3]]);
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
    let (frames, end, rejected) = Indexer::new(src, info).index(pos)?;
    Ok(FlacFile { info, extradata, frames, end, rejected })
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
    /// The stream's block strategy, from its first frame that decodes.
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

    /// The bytes first read for the frame `h` heads: 40 bits a sample is more than verbatim
    /// subframes of the widest samples need, though Rice-coded ones can take more.
    fn bound(&self, h: &HeaderFields) -> u64 {
        let coded = (h.block_size as u64).saturating_mul(u64::from(self.info.channels)).saturating_mul(5).saturating_add(1024);
        coded.max(u64::from(self.info.max_frame_size))
    }

    /// Where the frame `h` at `s` ends, or `None` when it does not decode. Its subframes fix its
    /// length and its CRC-16 confirms it. It is read from the bound's bytes, doubled while it
    /// needs more and the file has them, up to [`MAX_FRAME`]. Until a frame has set the stream's
    /// block strategy, a frame's samples must decode too.
    fn frame_end(&mut self, s: u64, h: &HeaderFields) -> Result<Option<u64>> {
        let left = (self.size - s).min(MAX_FRAME);
        let mut n = self.bound(h).min(left);
        let first = self.variable.is_none();
        loop {
            let dec = self.dec;
            let want = usize::try_from(n).unwrap_or(usize::MAX);
            let b = self.get(s, want)?;
            let b = &b[..b.len().min(want)];
            let len = dec.frame_len(b).and_then(|len| if first { dec.decode_frame(&b[..len]).map(|_| len) } else { Ok(len) });
            let read = b.len() as u64;
            match len {
                Ok(len) => {
                    self.spend(len as u64)?;
                    return Ok(Some(s + len as u64));
                }
                Err(DecodeError::Truncated) if read < left => {
                    self.spend(read)?;
                    n = n.saturating_mul(2).min(left);
                }
                Err(_) => {
                    self.spend(read)?;
                    return Ok(None);
                }
            }
        }
    }

    /// The index of the frames from `first`, the end of the decoded timeline, and whether a frame
    /// was found that did not decode.
    fn index(mut self, first: u64) -> Result<(Vec<FlacFrame>, u64, bool)> {
        let total = self.info.total_samples;
        let mut frames = Vec::new();
        let mut rejected = false;
        let (mut expected, mut timeline) = (0u64, 0u64);
        let mut cand = self.next_header(first)?;
        while let Some((s, h)) = cand {
            cand = match self.frame_end(s, &h)? {
                Some(e) => {
                    // The first frame that decodes, samples and all, sets the block strategy,
                    // so a header or frame that only looked valid does not.
                    if self.variable.is_none() {
                        self.variable = Some(h.variable);
                        if self.nominal == 0 {
                            self.nominal = h.block_size as u64;
                        }
                    }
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
                    // The next frame starts here, unless other data (a tag) or damage does.
                    self.next_header(e)?
                }
                // The next frame may start inside this one, where its damage is.
                None => {
                    rejected = true;
                    self.next_header(s + 1)?
                }
            };
        }
        Ok((frames, timeline, rejected))
    }
}

#[cfg(test)]
mod tests {
    use crate::flac_decode::crc16_update;
    use crate::read::source::Src;
    use craft_media::ByteSource;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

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
        header_of(number, 1)
    }

    /// The header of frame `number` of a 48 kHz, 16-bit stream of 16-sample blocks with
    /// `channels` independent channels.
    fn header_of(number: u8, channels: u8) -> Vec<u8> {
        let mut h = vec![0xFF, 0xF8, 0x6A, (channels - 1) << 4 | 0x08, number, (BLOCK - 1) as u8];
        h.push(crc8(&h));
        h
    }

    /// A mono `.flac` file of `count` frames, frame `n` holding `body(n)` after its header.
    fn stream(count: usize, body: impl Fn(usize) -> Vec<u8>) -> Vec<u8> {
        stream_of(count, 1, body)
    }

    /// A `.flac` file of `count` frames of `channels` channels, frame `n` holding `body(n)`
    /// after its header.
    fn stream_of(count: usize, channels: u8, body: impl Fn(usize) -> Vec<u8>) -> Vec<u8> {
        let total = (count * BLOCK) as u64;
        let packed: u64 = 48_000 << 44 | u64::from(channels - 1) << 41 | 15 << 36 | total;
        let mut out = b"fLaC".to_vec();
        out.extend_from_slice(&[0x80, 0, 0, 34]);
        out.extend_from_slice(&(BLOCK as u16).to_be_bytes());
        out.extend_from_slice(&(BLOCK as u16).to_be_bytes());
        out.extend_from_slice(&[0; 6]);
        out.extend_from_slice(&packed.to_be_bytes());
        out.extend_from_slice(&[0; 16]);
        for n in 0..count {
            let mut f = header_of(n as u8, channels);
            f.extend(body(n));
            f.extend_from_slice(&crc16_update(0, &f).to_be_bytes());
            out.extend_from_slice(&f);
        }
        out
    }

    /// A `.flac` file of verbatim frames holding `frames`.
    fn file(frames: &[[i16; BLOCK]]) -> Vec<u8> {
        stream(frames.len(), |n| {
            let mut body = vec![0x02];
            body.extend(frames[n].iter().flat_map(|s| s.to_be_bytes()));
            body
        })
    }

    /// Distinct samples for `count` frames.
    fn ramps(count: usize) -> Vec<[i16; BLOCK]> {
        (0..count).map(|n| std::array::from_fn(|i| (n * 1000 + i * 37) as i16)).collect()
    }

    /// Write `h` into `frame`'s samples, from the third on.
    fn embed(frame: &mut [i16; BLOCK], h: &[u8]) {
        for (i, pair) in h.chunks(2).enumerate() {
            frame[2 + i] = i16::from_be_bytes([pair[0], *pair.get(1).unwrap_or(&0)]);
        }
    }

    fn samples(frames: &[[i16; BLOCK]]) -> Vec<f32> {
        frames.iter().flatten().map(|&s| f32::from(s) / 32768.0).collect()
    }

    /// A sync code with a valid header inside a frame's samples does not split the frame.
    #[test]
    fn a_header_inside_frame_data_is_not_a_frame() {
        let mut frames = ramps(3);
        // Frame 1's samples hold a copy of its own header.
        embed(&mut frames[1], &header(1));
        let (info, buf) = crate::decode(&file(&frames), None).unwrap();
        assert_eq!(info.damaged, 0);
        assert_eq!(buf.channels, vec![samples(&frames)]);
    }

    /// A copy of the next frame's header inside an intact frame's samples does not mark the
    /// frame damaged.
    #[test]
    fn the_next_frames_header_inside_frame_data_is_not_damage() {
        let mut frames = ramps(3);
        embed(&mut frames[1], &header(2));
        let (info, buf) = crate::decode(&file(&frames), None).unwrap();
        assert_eq!(info.damaged, 0);
        assert_eq!(buf.channels, vec![samples(&frames)]);
    }

    /// The last frame is kept when the data after it (a tag) is longer than a frame can be.
    #[test]
    fn the_last_frame_before_a_long_trailer_is_kept() {
        let frames = ramps(3);
        let mut bytes = file(&frames);
        bytes.extend(std::iter::repeat_n(b'T', 4096));
        let (info, buf) = crate::decode(&bytes, None).unwrap();
        assert_eq!(info.damaged, 0);
        assert_eq!(buf.channels, vec![samples(&frames)]);
    }

    /// The body of frame `n`: verbatim silence, except frame `long`, which is fixed order 0 with
    /// one Rice partition of parameter 0 and every sample -32768, so each residual takes 65,536
    /// bits and the frame is far longer than its samples would be verbatim.
    fn rice(n: usize, long: usize) -> Vec<u8> {
        if n != long {
            let mut body = vec![0x02];
            body.extend_from_slice(&[0; 2 * BLOCK]);
            return body;
        }
        let mut bits = vec![false; 10];
        for _ in 0..BLOCK {
            bits.extend(std::iter::repeat_n(false, 65_535));
            bits.push(true);
        }
        let mut body = vec![0x10];
        body.extend(bits.chunks(8).map(|c| c.iter().enumerate().fold(0u8, |b, (i, &x)| b | u8::from(x) << (7 - i))));
        body
    }

    /// A header of the other block strategy that passes its CRC-8 but does not decode, before
    /// the first frame, does not set the stream's strategy.
    #[test]
    fn a_header_that_does_not_decode_does_not_set_the_block_strategy() {
        let frames = ramps(3);
        let mut bytes = file(&frames);
        let mut fake = header(0);
        fake[1] = 0xF9;
        fake.pop();
        let crc = crc8(&fake);
        fake.push(crc);
        // a subframe header whose padding bit is set
        fake.extend_from_slice(&[0x80, 0, 0, 0]);
        bytes.splice(42..42, fake);
        let (info, buf) = crate::decode(&bytes, None).unwrap();
        assert_eq!(info.damaged, 0);
        assert_eq!(buf.channels, vec![samples(&frames)]);
    }

    /// A first frame of the other block strategy whose length and CRC-16 read but whose samples
    /// overflow their bit depth does not set the stream's strategy.
    #[test]
    fn a_frame_whose_samples_do_not_decode_does_not_set_the_block_strategy() {
        let frames = ramps(3);
        let mut bytes = file(&frames);
        let mut bad = header(0);
        bad[1] = 0xF9;
        bad.pop();
        let crc = crc8(&bad);
        bad.push(crc);
        // fixed order 1 from a warm-up sample of 32,767, then residuals of +1: past 16 bits
        let mut bits = Vec::new();
        let mut push = |value: u32, n: u32| bits.extend((0..n).rev().map(|i| value >> i & 1 == 1));
        push(0x12, 8);
        push(0x7FFF, 16);
        push(0, 10);
        for _ in 1..BLOCK {
            push(0b001, 3);
        }
        bad.extend(bits.chunks(8).map(|c| c.iter().enumerate().fold(0u8, |b, (i, &x)| b | u8::from(x) << (7 - i))));
        bad.extend_from_slice(&crc16_update(0, &bad).to_be_bytes());
        bytes.splice(42..42, bad);
        let (info, buf) = crate::decode(&bytes, None).unwrap();
        assert_eq!(info.damaged, 0);
        assert_eq!(buf.channels, vec![samples(&frames)]);
    }

    /// Without a declared length, a file whose every frame fails is damaged, not an empty track;
    /// one with no frames at all is empty.
    #[test]
    fn a_file_whose_every_frame_fails_is_not_an_empty_track() {
        // STREAMINFO's 36-bit total sample count: the low nibble of byte 21 and bytes 22 to 25
        let unknown = |mut bytes: Vec<u8>| {
            bytes[21] &= 0xF0;
            bytes[22..26].fill(0);
            bytes
        };
        let mut bytes = unknown(file(&ramps(3)));
        for n in 0..3 {
            bytes[42 + 42 * n + 10] ^= 0x01;
        }
        assert!(crate::decode(&bytes, None).is_err());
        let (info, buf) = crate::decode(&unknown(file(&[])), None).unwrap();
        assert_eq!((info.damaged, buf.frames()), (0, 0));
    }

    /// A Rice-coded frame longer than its samples would be verbatim is not taken for damage.
    #[test]
    fn a_frame_longer_than_verbatim_is_kept() {
        let (info, buf) = crate::decode(&stream(3, |n| rice(n, 1)), None).unwrap();
        assert_eq!(info.damaged, 0);
        let ch = &buf.channels[0];
        assert_eq!(ch.len(), 3 * BLOCK);
        assert!(ch[BLOCK..2 * BLOCK].iter().all(|&s| s == -1.0));
    }

    /// `prefix` and then zeros, `len` bytes in all, keeping the length of the longest read.
    struct Zeros {
        prefix: Vec<u8>,
        len: u64,
        longest: Arc<AtomicUsize>,
    }

    impl ByteSource for Zeros {
        fn len(&self) -> u64 {
            self.len
        }
        fn read_at(&self, offset: u64, buf: &mut [u8]) -> std::io::Result<()> {
            self.longest.fetch_max(buf.len(), Ordering::Relaxed);
            buf.fill(0);
            let from = usize::try_from(offset).unwrap_or(usize::MAX).min(self.prefix.len());
            let n = (self.prefix.len() - from).min(buf.len());
            buf[..n].copy_from_slice(&self.prefix[from..from + n]);
            Ok(())
        }
    }

    /// A frame whose Rice-coded residual runs into zeros reads as one ever longer unary code; the
    /// indexer gives up on it well before reading the rest of the file at once.
    #[test]
    fn a_frame_running_into_zeros_is_not_read_to_the_end_of_the_file() {
        let frames = ramps(3);
        let mut prefix = file(&frames);
        prefix.extend(header(3));
        // fixed order 0, then the zeros: one partition of Rice parameter 0 and a unary code
        prefix.push(0x10);
        let rest = (40 << 20) - prefix.len();
        let longest = Arc::new(AtomicUsize::new(0));
        let zeros = Zeros { len: (prefix.len() + rest) as u64, prefix, longest: longest.clone() };
        let indexed = super::open(&Src::Shared(Arc::new(zeros)), 0).unwrap();
        assert_eq!(indexed.frames.len(), 3);
        let longest = longest.load(Ordering::Relaxed);
        assert!(longest < rest / 2, "a read of {longest} bytes, with {rest} left after the frame");
    }

    /// A last frame longer than verbatim is kept when a tag follows it.
    #[test]
    fn a_long_last_frame_before_a_tag_is_kept() {
        let mut bytes = stream(2, |n| rice(n, 1));
        let mut tag = b"TAG".to_vec();
        tag.resize(128, 0);
        bytes.extend(tag);
        let (info, buf) = crate::decode(&bytes, None).unwrap();
        assert_eq!(info.damaged, 0);
        let ch = &buf.channels[0];
        assert_eq!(ch.len(), 2 * BLOCK);
        assert!(ch[BLOCK..].iter().all(|&s| s == -1.0));
    }

    /// A header in a frame's samples, at a point where the bytes before it happen to pass the
    /// CRC-16, does not cut the frame short.
    #[test]
    fn a_header_where_the_crc_is_zero_does_not_end_the_frame() {
        let mut frames = ramps(3);
        // Frame 1's second sample is the CRC-16 of the bytes before it, so the CRC of the frame
        // up to its third sample is zero; a header of another frame follows there.
        let mut start = header(1);
        start.push(0x02);
        start.extend_from_slice(&frames[1][0].to_be_bytes());
        frames[1][1] = crc16_update(0, &start) as i16;
        embed(&mut frames[1], &header(0));
        let (info, buf) = crate::decode(&file(&frames), None).unwrap();
        assert_eq!(info.damaged, 0);
        assert_eq!(buf.channels, vec![samples(&frames)]);
    }

    /// The same with the next frame's header after the bytes that pass the CRC-16.
    #[test]
    fn the_next_frames_header_where_the_crc_is_zero_does_not_end_the_frame() {
        let mut frames = ramps(3);
        let mut start = header(1);
        start.push(0x02);
        start.extend_from_slice(&frames[1][0].to_be_bytes());
        frames[1][1] = crc16_update(0, &start) as i16;
        embed(&mut frames[1], &header(2));
        let (info, buf) = crate::decode(&file(&frames), None).unwrap();
        assert_eq!(info.damaged, 0);
        assert_eq!(buf.channels, vec![samples(&frames)]);
    }

    /// A stereo frame body: `left` verbatim, then the long Rice-coded subframe of [`rice`].
    fn verbatim_then_long(left: &[i16; BLOCK]) -> Vec<u8> {
        let mut body = vec![0x02];
        body.extend(left.iter().flat_map(|s| s.to_be_bytes()));
        body.extend(rice(0, 0));
        body
    }

    /// Three stereo frames: silence, then `left` with a long Rice-coded right channel, then
    /// silence. Decodes to `left` and full-scale negative samples in frame 1, with no damage.
    fn assert_long_stereo_frame_is_kept(left: [i16; BLOCK]) {
        let silence = [&[0x02][..], &[0; 2 * BLOCK], &[0x02], &[0; 2 * BLOCK]].concat();
        let bytes = stream_of(3, 2, |n| if n == 1 { verbatim_then_long(&left) } else { silence.clone() });
        let (info, buf) = crate::decode(&bytes, None).unwrap();
        assert_eq!(info.damaged, 0);
        assert_eq!(buf.channels[0][BLOCK..2 * BLOCK], samples(&[left]));
        assert!(buf.channels[1][BLOCK..2 * BLOCK].iter().all(|&s| s == -1.0));
    }

    /// A header in one channel's samples does not make a frame whose other channel is longer
    /// than verbatim look damaged.
    #[test]
    fn a_header_before_a_long_channel_does_not_drop_the_frame() {
        let mut left = ramps(2)[1];
        embed(&mut left, &header_of(0, 2));
        assert_long_stereo_frame_is_kept(left);
    }

    /// The same with the next frame's header in the samples.
    #[test]
    fn the_next_frames_header_before_a_long_channel_does_not_drop_the_frame() {
        let mut left = ramps(2)[1];
        embed(&mut left, &header_of(2, 2));
        assert_long_stereo_frame_is_kept(left);
    }
}
