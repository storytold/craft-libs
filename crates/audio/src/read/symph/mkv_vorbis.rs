//! Vorbis in Matroska after a seek: packets with their exact places on the decoded timeline.

use std::io::Cursor;

use symphonia::core::errors::Result;
use symphonia::core::formats::{FormatOptions, FormatReader};
use symphonia::core::io::{MediaSourceStream, MediaSourceStreamOptions};
use symphonia::core::packet::Packet;
use symphonia::core::units::{Duration, Timestamp};
use symphonia::default::formats::MkvReader;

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
    /// Whether the decoder can read each packet's block size, so that the packet primes the overlap of the next.
    primers: Vec<bool>,
    /// The packet to give next.
    next: usize,
}

impl MkvVorbis {
    /// `None` when the file's index or the track's headers cannot be read. `frames` is how many frames a packet that
    /// cannot be decoded is concealed for by its duration, if by that.
    pub(super) fn open(bytes: Bytes, id: u32, frames: impl Fn(Duration) -> Option<usize>) -> Option<MkvVorbis> {
        let data = bytes.as_ref();
        let file = matroska::open(data).ok()?;
        let track = file.track_by_number(u64::from(id))?;
        let t = file.tracks.get(track).filter(|t| t.frames_readable())?;
        let dec = TrackDecoder::new(&t.codec_params(), &[]).ok()?;
        let prefix = t.frame_prefix(0);
        let (mut starts, mut primers) = (vec![0], Vec::new());
        let (mut at, mut last, mut previous, mut durations) = (0u64, 0, None, None);
        for (i, s) in t.samples.iter().enumerate() {
            let stored = usize::try_from(s.offset).ok().and_then(|offset| data.get(offset..)?.get(..s.size as usize)).unwrap_or_default();
            // the decode from the start ends at a packet without data
            let Some(first) = prefix.first().or(stored.first()).map(std::slice::from_ref) else { break };
            let readable = dec.vorbis_mode_readable(first);
            at += if readable {
                let block = dec.vorbis_block_size(first, None)?;
                // the first packet only primes the overlap of the second
                last = previous.map_or(0, |previous: usize| previous / 4 + block / 4);
                previous = Some(block);
                last
            } else {
                // concealed as the decode from the start does it: for the duration symphonia's reader gives the packet,
                // else for as long as the last one that could be read
                let durations = durations.get_or_insert_with(|| durations_of(bytes.clone(), id));
                frames(*durations.get(i)?).unwrap_or(last)
            } as u64;
            starts.push(at);
            primers.push(readable);
        }
        Some(MkvVorbis { file, track, id, starts, primers, next: 0, bytes })
    }

    /// Go to the last packet the decoder can read before the one with the audio of `frame`: decoded first, it gives no
    /// audio and primes the overlap of that one. Returns `frame`, or the end of the track when that comes first, and how
    /// many frames come before it.
    pub(super) fn seek(&mut self, frame: u64) -> (u64, u64) {
        let frame = frame.min(self.starts.last().copied().unwrap_or(0));
        let target = self.starts.partition_point(|&start| start <= frame).saturating_sub(1);
        let primer = self.primers.get(..target).and_then(|before| before.iter().rposition(|&primer| primer));
        self.next = primer.unwrap_or(0);
        let first = primer.map_or(0, |primer| primer + 1);
        (frame, frame - self.starts.get(first).copied().unwrap_or(frame))
    }

    /// The next packet, with the frame its audio starts at and its frames as timestamp and duration.
    pub(super) fn next_packet(&mut self) -> Result<Option<Packet>> {
        let Some(&[start, end]) = self.starts.get(self.next..).and_then(<[u64]>::first_chunk) else { return Ok(None) };
        let Ok(data) = self.file.read_sample(self.bytes.as_ref(), self.track, self.next) else { return Ok(None) };
        self.next += 1;
        Ok(Some(Packet::new(self.id, Timestamp::new(start.cast_signed()), Duration::new(end - start), data)))
    }
}

/// The durations symphonia's reader gives the packets of track `id`, in order: from their blocks or the track, in whole
/// ticks.
fn durations_of(bytes: Bytes, id: u32) -> Vec<Duration> {
    let stream = MediaSourceStream::new(Box::new(Cursor::new(bytes)), MediaSourceStreamOptions::default());
    let Ok(mut reader) = MkvReader::try_new(stream, FormatOptions::default()) else { return Vec::new() };
    let packets = std::iter::from_fn(|| reader.next_packet().ok().flatten());
    packets.filter(|packet| packet.track_id == id).map(|packet| packet.dur).collect()
}
