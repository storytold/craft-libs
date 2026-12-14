//! Vorbis in Matroska after a seek: packets with their exact places on the decoded timeline.

use symphonia::core::errors::Result;
use symphonia::core::packet::Packet;
use symphonia::core::units::{Duration, Timestamp};

use craft_media::matroska::{self, MkvFile};

use super::Bytes;
use crate::track::TrackDecoder;

/// The packets of a Vorbis track in Matroska, from craft-media's index of the file, which symphonia's reader does not
/// go to exactly: it can land seconds late, does not go back in a file without Cues, and goes nowhere once it has read
/// to the end. Timestamps do not place a packet either, as Matroska rounds them, to milliseconds by default. So its
/// place is the sum of the frames before it: each packet gives a quarter of its block and a quarter of the one before
/// (Vorbis I §4.3.8), and its first byte says which of the stream's two sizes its block has.
pub(super) struct MkvVorbis {
    bytes: Bytes,
    file: MkvFile,
    track: usize,
    /// Symphonia's ID of the track, which is its TrackNumber.
    id: u32,
    /// The frame the audio of each packet starts at, then the end of the last one's.
    starts: Vec<u64>,
    /// The packet to give next.
    next: usize,
}

impl MkvVorbis {
    /// `None` when the file's index or the track's headers cannot be read.
    pub(super) fn open(bytes: Bytes, id: u32) -> Option<MkvVorbis> {
        let data = bytes.as_ref();
        let file = matroska::open(data).ok()?;
        let track = file.track_by_number(u64::from(id))?;
        let t = file.tracks.get(track).filter(|t| t.frames_readable())?;
        let dec = TrackDecoder::new(&t.codec_params(), &[]).ok()?;
        let prefix = t.frame_prefix(0);
        let mut starts = vec![0];
        let (mut at, mut previous) = (0u64, None);
        for s in &t.samples {
            let stored = usize::try_from(s.offset).ok().and_then(|offset| data.get(offset..)?.get(..s.size as usize)).unwrap_or_default();
            let first = prefix.first().or(stored.first());
            let block = dec.vorbis_block_size(first.map_or(&[], std::slice::from_ref), previous)?;
            // the first packet only primes the overlap of the second
            at += previous.map_or(0, |previous| (previous / 4 + block / 4) as u64);
            starts.push(at);
            previous = Some(block);
        }
        Some(MkvVorbis { file, track, id, starts, next: 0, bytes })
    }

    /// Go to the packet before the one with the audio of `frame`: decoded first, it gives no audio and primes the overlap
    /// of that one. Returns `frame`, or the end of the track when that comes first, and how many frames come before it.
    pub(super) fn seek(&mut self, frame: u64) -> (u64, u64) {
        let frame = frame.min(self.starts.last().copied().unwrap_or(0));
        self.next = self.starts.partition_point(|&start| start <= frame).saturating_sub(2);
        (frame, frame - self.starts.get(self.next + 1).copied().unwrap_or(frame))
    }

    /// The next packet, with the frame its audio starts at and its frames as timestamp and duration.
    pub(super) fn next_packet(&mut self) -> Result<Option<Packet>> {
        let Some(&[start, end]) = self.starts.get(self.next..).and_then(<[u64]>::first_chunk) else { return Ok(None) };
        let Ok(data) = self.file.read_sample(self.bytes.as_ref(), self.track, self.next) else { return Ok(None) };
        self.next += 1;
        Ok(Some(Packet::new(self.id, Timestamp::new(start.cast_signed()), Duration::new(end - start), data)))
    }
}
