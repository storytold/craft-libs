//! The FLAC encoder (RFC 9639): planar integer samples (8–32 bit, 1–8 channels) → `fLaC`, STREAMINFO,
//! a VORBIS_COMMENT naming the encoder, then fixed-size frames. Each channel of each frame is coded
//! as constant, verbatim, a fixed polynomial predictor or linear prediction, whichever is smallest,
//! with partitioned Rice codes; of the linear prediction orders, only the one whose Levinson–Durbin
//! error promises the fewest bits is coded (level 8 codes more, so that it never loses to a lower
//! level; see [`Effort`]). Stereo frames also try
//! left/side, side/right and mid/side. The STREAMINFO sizes and MD5 are only known at the end:
//! [`Encoder::streaminfo`] is written over [`STREAMINFO_OFFSET`] once [`Encoder::finish`] has run.
//!
//! From FilmCraft's `filmcraft-flac` (storytold/filmcraft@8fda2f2).

use super::frame::{FrameSpec, Stereo};
use super::predict::{Effort, Subframe};

/// Byte offset of the 34-byte STREAMINFO body in [`Encoder::header`].
pub const STREAMINFO_OFFSET: u64 = 8;

/// Why the encoder refused a configuration or a block of samples.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    /// The configuration is outside what FLAC can code; the text names the field.
    #[error("invalid configuration: {0}")]
    InvalidConfig(&'static str),
    /// A block had a different number of channels than the configuration.
    #[error("expected {expected} channels, got {got}")]
    Channels {
        /// The configured channel count.
        expected: usize,
        /// The channels in the block.
        got: usize,
    },
    /// The channels of a block differ in length.
    #[error("channels of unequal length")]
    UnequalChannels,
    /// A sample is outside the configured sample size.
    #[error("sample {0} does not fit the configured sample size")]
    SampleRange(i32),
}

/// What to encode and how hard to try.
#[derive(Clone, Debug)]
pub struct EncoderConfig {
    /// 1 to 1 048 575 Hz.
    pub sample_rate: u32,
    /// 1–8 (FLAC channel order: L R C LFE Ls Rs … for 5.1).
    pub channels: u8,
    /// 8–32. At 32 bits stereo channels are coded independently: the side channel of
    /// left/side, side/right and mid/side coding would need 33 bits.
    pub bits_per_sample: u8,
    /// Samples per channel per frame, 16–65535 (4096 by default).
    pub block_size: u16,
    /// 0 (fastest) to 8 (smallest); 5 by default.
    pub level: u8,
}

impl EncoderConfig {
    /// 4096-sample blocks at level 5.
    pub fn new(sample_rate: u32, channels: u8, bits_per_sample: u8) -> Self {
        EncoderConfig { sample_rate, channels, bits_per_sample, block_size: 4096, level: 5 }
    }
}

/// The packet encoder: [`Encoder::header`], then frames from [`Encoder::encode`] and
/// [`Encoder::finish`], then [`Encoder::streaminfo`] over [`STREAMINFO_OFFSET`].
pub struct Encoder {
    cfg: EncoderConfig,
    effort: Effort,
    /// Samples waiting for a full block, per channel.
    pending: Vec<Vec<i32>>,
    frame_number: u64,
    total_samples: u64,
    min_frame: u32,
    max_frame: u32,
    md5: super::md5::Md5,
    /// The LPC analysis window for the current block length.
    window: Vec<f64>,
}

impl Encoder {
    /// An encoder for `cfg`, or [`Error::InvalidConfig`] when FLAC cannot code it.
    pub fn new(cfg: EncoderConfig) -> Result<Self, Error> {
        if !(1..=8).contains(&cfg.channels) {
            return Err(Error::InvalidConfig("1 to 8 channels"));
        }
        if !(8..=32).contains(&cfg.bits_per_sample) {
            return Err(Error::InvalidConfig("8 to 32 bits per sample"));
        }
        if !(1..=1_048_575).contains(&cfg.sample_rate) {
            return Err(Error::InvalidConfig("sample rate 1 to 1048575 Hz"));
        }
        if cfg.block_size < 16 {
            return Err(Error::InvalidConfig("block size 16 to 65535"));
        }
        let effort = Effort::level(cfg.level);
        Ok(Encoder {
            pending: vec![Vec::new(); usize::from(cfg.channels)],
            cfg,
            effort,
            frame_number: 0,
            total_samples: 0,
            min_frame: 0,
            max_frame: 0,
            // STREAMINFO holds an MD5 signature of the unencoded audio (RFC 9639 §8.2); this is an
            // integrity checksum, not a password hash or a security boundary.
            md5: super::md5::Md5::default(), // NOSONAR
            window: Vec::new(),
        })
    }

    /// Code every linear prediction order fully instead of the best estimated ones: the reference
    /// the size tests compare with.
    #[cfg(all(test, feature = "flac-decode"))]
    pub(super) fn code_every_order(&mut self) {
        self.effort.lpc_coded = usize::MAX;
    }

    /// `fLaC`, the STREAMINFO block (sizes and MD5 unknown yet: see [`Encoder::streaminfo`]) and a
    /// VORBIS_COMMENT block with the vendor string and `comments` (`NAME=value`, each short).
    pub fn header(&self, comments: &[&str]) -> Vec<u8> {
        let mut v = b"fLaC".to_vec();
        v.extend_from_slice(&[0, 0, 0, 34]);
        v.extend_from_slice(&self.streaminfo_with(0, 0, 0, [0; 16]));
        let vendor = concat!("craft-audio ", env!("CARGO_PKG_VERSION"));
        let len = 4 + vendor.len() + 4 + comments.iter().map(|c| 4 + c.len()).sum::<usize>();
        // last metadata block, type 4 (VORBIS_COMMENT), little-endian lengths inside
        v.push(0x84);
        v.extend_from_slice(&(len as u32).to_be_bytes()[1..]);
        v.extend_from_slice(&(vendor.len() as u32).to_le_bytes());
        v.extend_from_slice(vendor.as_bytes());
        v.extend_from_slice(&(comments.len() as u32).to_le_bytes());
        for c in comments {
            v.extend_from_slice(&(c.len() as u32).to_le_bytes());
            v.extend_from_slice(c.as_bytes());
        }
        v
    }

    /// The final STREAMINFO body: frame sizes, total samples and MD5 of what has been encoded.
    pub fn streaminfo(&self) -> [u8; 34] {
        self.streaminfo_with(self.min_frame, self.max_frame, self.total_samples, self.md5.digest())
    }

    fn streaminfo_with(&self, min_frame: u32, max_frame: u32, total: u64, md5: [u8; 16]) -> [u8; 34] {
        let mut w = craft_media::bitstream::BitWriter::new();
        let bs = u32::from(self.cfg.block_size);
        w.write_bits(bs, 16);
        w.write_bits(bs, 16);
        w.write_bits(min_frame.min(0xFF_FFFF), 24);
        w.write_bits(max_frame.min(0xFF_FFFF), 24);
        w.write_bits(self.cfg.sample_rate, 20);
        w.write_bits(u32::from(self.cfg.channels) - 1, 3);
        w.write_bits(u32::from(self.cfg.bits_per_sample) - 1, 5);
        // 36 bits; 0 means unknown, and a count that does not fit is left unknown
        let total = if total >> 36 == 0 { total } else { 0 };
        w.write_bits((total >> 32) as u32, 4);
        w.write_bits(total as u32, 32);
        w.write_bytes(&md5);
        let mut out = [0u8; 34];
        out.copy_from_slice(w.bytes().get(..34).unwrap_or(&[0; 34]));
        out
    }

    /// Add samples (one slice per channel, equal lengths); returns the frames completed.
    pub fn encode(&mut self, planar: &[&[i32]]) -> Result<Vec<u8>, Error> {
        Ok(self.encode_frames(planar)?.concat())
    }

    /// [`Encoder::encode`] with each completed frame on its own (one MP4 / QuickTime sample each).
    pub fn encode_frames(&mut self, planar: &[&[i32]]) -> Result<Vec<Vec<u8>>, Error> {
        if planar.len() != self.pending.len() {
            return Err(Error::Channels { expected: self.pending.len(), got: planar.len() });
        }
        let n = planar.first().map_or(0, |c| c.len());
        if planar.iter().any(|c| c.len() != n) {
            return Err(Error::UnequalChannels);
        }
        // i64: at 32 bits the range is all of i32 (1 << 31 overflows i32)
        let max = (1i64 << (self.cfg.bits_per_sample - 1)) - 1;
        if let Some(&bad) = planar.iter().flat_map(|c| c.iter()).find(|&&s| i64::from(s) > max || i64::from(s) < -max - 1) {
            return Err(Error::SampleRange(bad));
        }
        for (p, c) in self.pending.iter_mut().zip(planar) {
            p.extend_from_slice(c);
        }
        let bs = usize::from(self.cfg.block_size);
        let mut out = Vec::new();
        // Walk the buffered samples by offset and compact once: draining each block from the
        // front moved the whole remainder per frame, quadratic in the batch length.
        let mut at = 0;
        while self.pending.first().is_some_and(|p| p.len() - at >= bs) {
            let block: Vec<Vec<i32>> = self.pending.iter().map(|p| p.get(at..at + bs).unwrap_or_default().to_vec()).collect();
            out.push(self.frame(&block));
            at += bs;
        }
        for p in &mut self.pending {
            p.drain(..at);
        }
        Ok(out)
    }

    /// Samples per channel waiting for a full block: the length of the frame [`Encoder::finish`]
    /// would write.
    pub fn pending_samples(&self) -> usize {
        self.pending.first().map_or(0, Vec::len)
    }

    /// Encode what is left as a final, shorter frame.
    pub fn finish(&mut self) -> Vec<u8> {
        if self.pending.first().is_none_or(Vec::is_empty) {
            return Vec::new();
        }
        let block: Vec<Vec<i32>> = self.pending.iter_mut().map(std::mem::take).collect();
        self.frame(&block)
    }

    fn frame(&mut self, block: &[Vec<i32>]) -> Vec<u8> {
        let n = block.first().map_or(0, Vec::len);
        let bps = self.cfg.bits_per_sample;
        // the MD5 of the unencoded audio: interleaved, little-endian, whole bytes per sample
        let bytes = usize::from(bps.div_ceil(8));
        let mut raw = Vec::with_capacity(n * block.len() * bytes);
        for i in 0..n {
            for c in block {
                raw.extend_from_slice(c.get(i).copied().unwrap_or(0).to_le_bytes().get(..bytes).unwrap_or_default());
            }
        }
        self.md5.update(&raw);

        let effort = self.effort;
        if self.window.len() != n {
            self.window = super::predict::window(n);
        }
        let win = &self.window;
        let code = |x: &[i32], b: u8| super::predict::choose(x, b, effort, win);
        let data = match block {
            // the side channel takes one bit more than the samples: at most 32 (i32)
            [l, r] if effort.stereo && bps < 32 => {
                let side: Vec<i32> = l.iter().zip(r).map(|(&a, &b)| a - b).collect();
                let mid: Vec<i32> = l.iter().zip(r).map(|(&a, &b)| (a + b) >> 1).collect();
                let (cl, cr, cs, cm) = (code(l, bps), code(r, bps), code(&side, bps + 1), code(&mid, bps));
                let options = [
                    (Stereo::Independent, cl.1 + cr.1),
                    (Stereo::LeftSide, cl.1 + cs.1),
                    (Stereo::SideRight, cs.1 + cr.1),
                    (Stereo::MidSide, cm.1 + cs.1),
                ];
                let best = options.iter().min_by_key(|o| o.1).map_or(Stereo::Independent, |o| o.0);
                let channels: Vec<(&[i32], Subframe, u8)> = match best {
                    Stereo::Independent => vec![(l, cl.0, bps), (r, cr.0, bps)],
                    Stereo::LeftSide => vec![(l, cl.0, bps), (&side, cs.0, bps + 1)],
                    Stereo::SideRight => vec![(&side, cs.0, bps + 1), (r, cr.0, bps)],
                    Stereo::MidSide => vec![(&mid, cm.0, bps), (&side, cs.0, bps + 1)],
                };
                super::frame::write(&FrameSpec {
                    number: self.frame_number,
                    sample_rate: self.cfg.sample_rate,
                    bps,
                    stereo: Some(best),
                    channels: &channels,
                })
            }
            _ => {
                let channels: Vec<(&[i32], Subframe, u8)> = block.iter().map(|c| (c.as_slice(), code(c, bps).0, bps)).collect();
                super::frame::write(&FrameSpec {
                    number: self.frame_number,
                    sample_rate: self.cfg.sample_rate,
                    bps,
                    stereo: None,
                    channels: &channels,
                })
            }
        };
        self.frame_number += 1;
        self.total_samples += n as u64;
        let size = u32::try_from(data.len()).unwrap_or(u32::MAX);
        self.min_frame = if self.min_frame == 0 { size } else { self.min_frame.min(size) };
        self.max_frame = self.max_frame.max(size);
        data
    }
}

#[cfg(test)]
#[cfg(feature = "flac-decode")]
mod tests {
    use super::*;

    /// Two seconds of synthesised speech over a guitar, 44.1 kHz 16-bit stereo
    /// (`tests/fixtures/speech-guitar.py`).
    fn clip() -> Vec<Vec<i32>> {
        let bytes = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/speech-guitar.flac")).unwrap();
        crate::flac::decode(&bytes).unwrap().channels
    }

    fn encode(planar: &[Vec<i32>], level: u8, every_order: bool) -> Vec<u8> {
        let mut enc = Encoder::new(EncoderConfig { level, ..EncoderConfig::new(44_100, 2, 16) }).unwrap();
        if every_order {
            enc.code_every_order();
        }
        let mut file = enc.header(&[]);
        let refs: Vec<&[i32]> = planar.iter().map(Vec::as_slice).collect();
        file.extend(enc.encode(&refs).unwrap());
        file.extend(enc.finish());
        let at = STREAMINFO_OFFSET as usize;
        file[at..at + 34].copy_from_slice(&enc.streaminfo());
        file
    }

    /// Coding only the best estimated linear prediction orders makes files at most 0.1% larger
    /// than coding every order, at each level that searches orders, and they still decode to the
    /// clip. Level 8 is no larger than any lower level.
    #[test]
    fn estimated_orders_cost_at_most_a_tenth_of_a_percent() {
        let clip = clip();
        let mut sizes = Vec::new();
        for level in 0..=8 {
            let file = encode(&clip, level, false);
            let every = encode(&clip, level, true).len();
            assert!(file.len() * 1000 <= every * 1001, "level {level}: {} bytes, {every} coding every order", file.len());
            assert_eq!(crate::flac::decode(&file).unwrap().channels, clip, "level {level}");
            sizes.push(file.len());
        }
        let smallest = sizes.iter().copied().min();
        assert_eq!(sizes.last().copied(), smallest, "level 8 is not the smallest: sizes of levels 0-8 {sizes:?}");
    }
}
