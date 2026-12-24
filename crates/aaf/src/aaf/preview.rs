//! Seekable AAF preview and reads of selected interleaved, packed PCM frames.
//! Preview constructs the usual editorial model but defers stream properties, including
//! embedded media. Source indices refer to the same document for the life of the preview.
use std::collections::HashMap;
use std::io::{Read, Seek, Write};

use super::{
    ReadOptions,
    ids::{cls, pid},
    read, store,
};
use crate::{
    Error, Report, Result,
    model::{CTrack, Document, TrackMix},
};
use craft_cfb::{CompoundFile, Limits};

/// An open preview. Keep the input stable until extraction finishes.
pub struct Preview {
    cf: CompoundFile<'static>,
    document: Document,
    embedded: HashMap<usize, Embedded>,
    track_mixes: read::TrackMixes,
    right_channels: read::RightChannels,
}

struct Embedded {
    entry: usize,
    pcm: Option<Pcm>,
}

/// Raw interleaved PCM layout. Frame counts exclude any trailing storage padding.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pcm {
    /// Number of sample frames in the descriptor.
    pub frames: u64,
    /// Interleaved bytes in one frame, including all file channels.
    pub block_align: u16,
}

fn layout(d: &store::Obj, size: u64) -> Option<Pcm> {
    if d.class != cls::PCM_DESCRIPTOR || d.get(pid::SOUND_COMPRESSION).is_some() {
        return None;
    }
    let bits = d.u32(pid::QUANTIZATION_BITS)?;
    let channels = d.u32(pid::CHANNELS)?;
    let block_align = d.u16(pid::BLOCK_ALIGN)?;
    let audio_rate = d.rational(pid::AUDIO_SAMPLING_RATE)?;
    let edit_rate = d.rational(pid::SAMPLE_RATE)?;
    if !matches!(bits, 8 | 16 | 24 | 32)
        || block_align == 0
        || channels.checked_mul(bits / 8)? != u32::from(block_align)
        || audio_rate.0 <= 0
        || audio_rate.1 <= 0
        || edit_rate.0 <= 0
        || edit_rate.1 <= 0
        || audio_rate.0 * edit_rate.1 != edit_rate.0 * audio_rate.1
    {
        return None;
    }
    let frames = u64::try_from(d.i64(pid::FILE_LENGTH)?).ok()?;
    (frames.checked_mul(u64::from(block_align))? <= size).then_some(Pcm { frames, block_align })
}

/// How much of an embedded stream is read for a WAVE header's rate: enough for the RIFF header,
/// an RF64 `ds64` chunk and the `fmt ` chunk, with room for small chunks before them.
const HEADER_BYTES: u64 = 4096;

fn error(message: impl ToString) -> Error {
    Error::Other(message.to_string())
}

impl Preview {
    /// Parse editorial metadata from a seekable input. No embedded essence is read, except the first
    /// bytes of a stream whose sample rate only its WAVE header gives.
    pub fn open(reader: impl Read + Seek + Send + 'static, options: &ReadOptions, report: &mut Report) -> Result<Self> {
        Self::parse(reader, options, report, false, false)
    }

    /// Like [`Preview::open`], but reads the gain and pan around whole sound tracks for
    /// [`Preview::track_mix`]. Without it they are dropped with a warning, except the gain of a track
    /// of one clip, which becomes the clip's.
    pub fn open_with_track_mix(reader: impl Read + Seek + Send + 'static, options: &ReadOptions, report: &mut Report) -> Result<Self> {
        Self::parse(reader, options, report, true, false)
    }

    /// Like [`Preview::open_with_track_mix`], but also reads the right channel of the sound tracks that
    /// join two mono ones, for [`Preview::right_channel`]. Without it only their left channel is read,
    /// with a warning.
    pub fn open_with_stereo(reader: impl Read + Seek + Send + 'static, options: &ReadOptions, report: &mut Report) -> Result<Self> {
        Self::parse(reader, options, report, true, true)
    }

    fn parse(reader: impl Read + Seek + Send + 'static, options: &ReadOptions, report: &mut Report, track_mix: bool, stereo: bool) -> Result<Self> {
        let cf = CompoundFile::open_reader(reader, Limits::default()).map_err(error)?;
        let mut found = Vec::new();
        let mut root = store::read_tree(&cf, Some(&mut found)).map_err(error)?;
        let ancestors = super::classes::built_in_ancestors(&root);
        let streams = store::essence_streams(found, |c| ancestors.get(c).copied().unwrap_or(*c)).map_err(error)?;
        super::classes::resolve(&mut root);
        // An embedded stream that is a whole WAVE file says its rate in its header. Only a source
        // whose rate nothing else gives asks for it, and only the header's first bytes are read.
        let rate = |id: &[u8; 32]| {
            let entry = *streams.get(id)?;
            let size = cf.entry(entry)?.size.min(HEADER_BYTES);
            let mut head = Vec::new();
            cf.copy_stream_range(entry, 0, size, &mut head).ok()?;
            read::wave_rate(&head)
        };
        let mut embedded = HashMap::new();
        let mut track_mixes = read::TrackMixes::new();
        let mut right_channels = read::RightChannels::new();
        let extras = read::Extras {
            references: None,
            track_mixes: track_mix.then_some(&mut track_mixes),
            right_channels: stereo.then_some(&mut right_channels),
        };
        let document = read::document(&root, options, report, Some(&streams), &rate, extras, |index, id, desc| {
            if let Some(&entry) = streams.get(&id)
                && let Some(e) = cf.entry(entry)
            {
                embedded.insert(index, Embedded { entry, pcm: layout(desc, e.size) });
            }
        })?;
        Ok(Self { cf, document, embedded, track_mixes, right_channels })
    }

    /// The editorial model. Each nested reference exposes its addressed slot. The primary
    /// timecode is preferred over auxiliary clocks. Embedded byte buffers are omitted.
    pub fn document(&self) -> &Document {
        &self.document
    }

    /// The own gain and pan of a sound track, by its composition and its place among that one's tracks,
    /// when it has any and [`Preview::open_with_track_mix`] opened the file.
    pub fn track_mix(&self, composition: usize, track: usize) -> Option<&TrackMix> {
        self.track_mixes.get(&(composition, track))
    }

    /// The right channel of a sound track that joins two mono ones, by its composition and its place
    /// among that one's tracks, when [`Preview::open_with_stereo`] opened the file. The track itself is
    /// the left channel, and the mix of [`Preview::track_mix`] is that of both. The two have their cuts
    /// at the same times. A clip that is in only one of them leaves the other silent there, and one
    /// that joins no channels is in both.
    pub fn right_channel(&self, composition: usize, track: usize) -> Option<&CTrack> {
        self.right_channels.get(&(composition, track))
    }

    /// Whether the given document source has an embedded essence stream.
    pub fn is_embedded(&self, source: usize) -> bool {
        self.embedded.contains_key(&source)
    }

    /// Layout for packed 8/16/24/32-bit PCM descriptors with matching audio and
    /// descriptor sample rates and no explicit compression label. A wrapped WAVE or
    /// unsupported descriptor remains visible as embedded without a PCM range API.
    pub fn pcm(&self, source: usize) -> Option<Pcm> {
        self.embedded.get(&source)?.pcm
    }

    /// Copy only the selected frame interval, with at most one CFB sector (4 KiB)
    /// per write. Samples are copied unchanged, before gain or pan. As with any
    /// streaming write, an I/O failure may leave a prefix in the destination.
    pub fn copy_pcm(&self, source: usize, first: u64, frames: u64, sink: impl Write) -> Result<()> {
        let e = self.embedded.get(&source).ok_or_else(|| error("source does not have embedded essence"))?;
        let pcm = e.pcm.ok_or_else(|| error("unsupported embedded PCM layout"))?;
        if first.checked_add(frames).is_none_or(|end| end > pcm.frames) {
            return Err(error("frame interval outside embedded PCM"));
        }
        let block = u64::from(pcm.block_align);
        self.cf.copy_stream_range(e.entry, first * block, frames * block, sink).map_err(error)
    }
}
