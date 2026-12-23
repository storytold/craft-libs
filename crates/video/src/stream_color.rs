//! The colour a video track states in its own parameter sets: the video usability information
//! (VUI) of an H.264 or HEVC sequence parameter set (SPS), or an AV1 sequence header. A container
//! often leaves the colour out, and then these are the only place that has it.
//!
//! [`from_configuration`] reads the parameter sets in the track's codec configuration.
//! [`from_picture`] reads those a picture decodes with, for a track that keeps them in its
//! samples. Neither decodes a picture, and both take the parameter sets with the decoders' own code.
//!
//! What the container says, which source wins and what is assumed where none says anything are the
//! caller's to decide. So is how large a sample may be to be read: these functions take bytes that
//! are already in memory.

use craft_media::{CodecId, CodecParams};

use crate::frame::ColorTags;
#[cfg(feature = "h264-decode")]
use crate::h264;
#[cfg(feature = "hevc-decode")]
use crate::hevc;
#[cfg(any(feature = "h264-decode", feature = "hevc-decode"))]
use crate::track;

/// The colour that the codec configuration of the track `params` describes states: its `avcC`,
/// `hvcC` or `av1C` record, or Annex B parameter sets.
///
/// `None` when the configuration holds no parameter set, so only the samples can say
/// ([`from_picture`]), when the decoder refuses anything in it, and for a codec that is not H.264, HEVC
/// or AV1 or has no decoder in this build. A parameter set that states no colour gives
/// [`ColorTags::UNSPECIFIED`]. Of several SPSs the first answers, as only a picture names its own; of
/// several sequence headers the last, which is the one a decoder keeps.
pub fn from_configuration(params: &CodecParams) -> Option<ColorTags> {
    match params.codec {
        #[cfg(feature = "h264-decode")]
        CodecId::H264 => h264(params)?.configured,
        #[cfg(feature = "hevc-decode")]
        CodecId::Hevc => hevc(params)?.configured,
        #[cfg(feature = "av1-decode")]
        CodecId::Av1 => obu::Track::open(params)?.stated(),
        _ => None,
    }
}

/// The colour of the picture in the last sample of `run` (the first one there, if it holds several), from
/// the parameter set it decodes with. That one can be in the sample, in the samples before it or in the
/// configuration of the track `params` describes: a decoder keeps parameter sets by id, each in place of
/// the one before it, and a slice names its own. An AV1 frame has the last sequence header before it, also
/// where a later sample shows it again (`show_existing_frame`). So `run` is the picture's sample alone
/// where decoding can start at it, or else the samples from where decoding starts.
///
/// Samples are as [`TrackDecoder::decode`](crate::TrackDecoder::decode) takes them:
/// length-prefixed NAL units when the configuration is an `avcC` or `hvcC` record, else Annex B.
///
/// For a stream that follows its standard, this is the colour of the decoded picture. In a damaged one
/// it follows the decoder through parameter sets and framing, but not through slices or frames, of which
/// it reads no more than the start of the header. So a sample before the picture's counts not at all when
/// the framing of its NAL units is broken, and else up to a parameter set that is refused; a slice or
/// frame that is refused goes unnoticed. The picture's own sample counts up to where it is cut short or a
/// parameter set is refused, and when that is before the picture, the last SPS or sequence header is the
/// best guess.
///
/// `None` when the picture leads to no parameter set, when the decoder refuses the configuration, and
/// for the codecs [`from_configuration`] does not read. `None` also when the picture is an AV1 frame
/// shown again and can't be told from others of another colour, which only a stream that changes its
/// colour without a shown key frame has.
pub fn from_picture<S: AsRef<[u8]>>(params: &CodecParams, run: &[S]) -> Option<ColorTags> {
    match params.codec {
        #[cfg(feature = "h264-decode")]
        CodecId::H264 => h264(params)?.picture(run),
        #[cfg(feature = "hevc-decode")]
        CodecId::Hevc => hevc(params)?.picture(run),
        #[cfg(feature = "av1-decode")]
        CodecId::Av1 => obu::Track::open(params)?.picture(run),
        _ => None,
    }
}

#[cfg(feature = "h264-decode")]
fn h264(params: &CodecParams) -> Option<nal::Track<h264::decode::Sets>> {
    nal::Track::open(&params.extradata, track::check_h264_annex_b, h264::decode::avcc_parameter_sets)
}

#[cfg(feature = "hevc-decode")]
fn hevc(params: &CodecParams) -> Option<nal::Track<hevc::decode::Sets>> {
    nal::Track::open(&params.extradata, track::check_hevc_annex_b, hevc::decode::hvcc_nals)
}

/// H.264 and HEVC, whose slices lead to their SPS in the same way.
#[cfg(any(feature = "h264-decode", feature = "hevc-decode"))]
mod nal {
    use craft_media::bitstream::annexb_nal_units;

    use crate::access_unit::{ParameterSets, Unit, leading_nal_units, nal_units};
    use crate::error::VideoError;
    use crate::frame::ColorTags;
    use crate::track::is_annex_b;

    /// What a decoder of a track holds that a picture's colour depends on.
    pub(super) struct Track<P> {
        sets: P,
        /// The size of the length before each NAL unit of a sample; `None` for Annex B samples.
        length_size: Option<usize>,
        /// The colour of the first SPS in the configuration.
        pub(super) configured: Option<ColorTags>,
        /// The colour of the last SPS.
        last: Option<ColorTags>,
    }

    impl<P: ParameterSets> Track<P> {
        /// The track with the configuration `extradata`, `None` when a decoder can't open it. `check`
        /// refuses what Annex B may not hold there, and `record` reads an `avcC` or `hvcC` record: its
        /// length size and its NAL units.
        pub(super) fn open<'a, N: IntoIterator<Item = &'a [u8]>, E>(
            extradata: &'a [u8],
            check: impl Fn(&[u8]) -> Result<(), VideoError>,
            record: impl Fn(&'a [u8]) -> Result<(usize, N), E>,
        ) -> Option<Self> {
            let mut track = Track { sets: P::default(), length_size: None, configured: None, last: None };
            if extradata.is_empty() || is_annex_b(extradata) {
                check(extradata).ok()?;
                track.configure(annexb_nal_units(extradata))?;
            } else {
                let (length_size, nals) = record(extradata).ok()?;
                track.length_size = Some(length_size);
                track.configure(nals)?;
            }
            Some(track)
        }

        fn configure<'a>(&mut self, nals: impl IntoIterator<Item = &'a [u8]>) -> Option<()> {
            for nal in nals {
                self.take(nal)?;
                self.configured = self.configured.or(self.last);
            }
            Some(())
        }

        /// `None` when the decoder refuses `nal`.
        fn take(&mut self, nal: &[u8]) -> Option<Unit<P>> {
            let unit = self.sets.take(nal).ok()?;
            if let Unit::Sps(color) = unit {
                self.last = Some(color);
            }
            Some(unit)
        }

        /// The colour of the SPS that the picture in the last sample of `run` decodes with.
        pub(super) fn picture<T: AsRef<[u8]>>(mut self, run: &[T]) -> Option<ColorTags> {
            let (picture, before) = run.split_last()?;
            // The decoder takes nothing from a sample whose framing is broken, and leaves out what
            // follows a unit that it refuses.
            for sample in before {
                let Ok(mut nals) = nal_units(sample.as_ref(), self.length_size) else { continue };
                let _ = nals.try_for_each(|nal| self.take(nal).map(drop));
            }
            for nal in leading_nal_units(picture.as_ref(), self.length_size) {
                let Some(unit) = self.take(nal) else { break };
                if let Unit::Slice(header) = unit
                    && let Some(pps_id) = P::pps_id(nal, header)
                {
                    return self.sets.color(pps_id);
                }
            }
            self.last
        }
    }
}

/// AV1, whose frames have the last sequence header before them, and can be shown again under a later
/// one.
#[cfg(feature = "av1-decode")]
mod obu {
    use craft_media::CodecParams;

    use crate::av1::decode::bits::{
        BitReader, OBU_FRAME, OBU_FRAME_HEADER, OBU_REDUNDANT_FRAME_HEADER, OBU_SEQUENCE_HEADER, OBU_TEMPORAL_DELIMITER, OBU_TILE_GROUP, Obu,
        next_obu,
    };
    use crate::av1::decode::{Error, Result, SequenceHeader};
    use crate::frame::ColorTags;

    /// What a decoder of a track holds that a picture's colour depends on.
    pub(super) struct Track {
        /// The last sequence header.
        header: Option<SequenceHeader>,
        slots: Slots,
        /// Whether a frame header waits for its tiles. A decoder skips the copies of it until it has the
        /// last tile. Which one that is takes parsing the header whole, so here the first tiles end the
        /// wait: a copy that comes later says the same as the header.
        pending: bool,
    }

    /// The colour of the frames that a decoder can show again, which it keeps in slots.
    #[derive(PartialEq)]
    enum Slots {
        Empty,
        Alike(ColorTags),
        /// Of more than one colour. A conforming stream does not get here, as its sequence header changes
        /// only at a shown key frame. Which slot has which would take parsing the frame headers whole.
        Unlike,
    }

    /// A frame header, as far as it matters here.
    enum Frame {
        Hidden,
        /// The colour of the picture it shows, `None` when that can't be told.
        Shown(Option<ColorTags>),
    }

    impl Track {
        /// The track `params` describes before its first sample, `None` when a decoder can't open it.
        pub(super) fn open(params: &CodecParams) -> Option<Self> {
            let mut track = Track { header: None, slots: Slots::Empty, pending: false };
            track.next_frame(&mut crate::track::av1c_config_obus(&params.extradata).ok()?).ok()?;
            Some(track)
        }

        /// The colour the last sequence header states.
        pub(super) fn stated(&self) -> Option<ColorTags> {
            let color = &self.header.as_ref()?.color;
            Some(ColorTags {
                primaries: color.color_primaries,
                transfer: color.transfer_characteristics,
                matrix: color.matrix_coefficients,
                full_range: color.color_range,
            })
        }

        /// The colour of the first picture that the last sample of `run` shows.
        pub(super) fn picture<S: AsRef<[u8]>>(mut self, run: &[S]) -> Option<ColorTags> {
            let (picture, before) = run.split_last()?;
            for mut obus in before.iter().map(AsRef::as_ref) {
                while let Ok(Some(_)) = self.next_frame(&mut obus) {}
            }
            let mut obus = picture.as_ref();
            while let Ok(Some(frame)) = self.next_frame(&mut obus) {
                if let Frame::Shown(color) = frame {
                    return color;
                }
            }
            self.stated()
        }

        /// Reads `obus` through the next frame header, `None` without one. An error is the decoder's for an
        /// OBU that it refuses, and it leaves out what follows.
        fn next_frame(&mut self, obus: &mut &[u8]) -> Result<Option<Frame>> {
            while let Some(Obu { obu_type, payload, .. }) = next_obu(obus, self.header.as_ref())? {
                match obu_type {
                    OBU_SEQUENCE_HEADER => self.header = Some(SequenceHeader::parse(payload)?),
                    OBU_TEMPORAL_DELIMITER | OBU_TILE_GROUP => self.pending = false,
                    OBU_FRAME_HEADER | OBU_REDUNDANT_FRAME_HEADER if self.pending => {}
                    OBU_FRAME_HEADER | OBU_REDUNDANT_FRAME_HEADER | OBU_FRAME => return self.frame(obu_type, payload).map(Some),
                    _ => {}
                }
            }
            Ok(None)
        }

        fn frame(&mut self, obu_type: u8, header: &[u8]) -> Result<Frame> {
            let (Some(color), Some(sequence)) = (self.stated(), &self.header) else {
                return Err(Error::Invalid("frame before sequence header"));
            };
            let mut r = BitReader::new(header);
            // Then the frame is a shown key frame, and its header leaves out the fields that say so.
            let reduced = sequence.reduced_still_picture_header;
            let show_existing_frame = !reduced && r.flag()?;
            // An OBU_FRAME has its tiles with it.
            self.pending = !show_existing_frame && obu_type != OBU_FRAME;
            if show_existing_frame {
                return Ok(Frame::Shown(match self.slots {
                    Slots::Alike(color) => Some(color),
                    Slots::Unlike => None,
                    // The frame isn't in the run: the last sequence header is the best guess.
                    Slots::Empty => Some(color),
                }));
            }
            let key_frame = reduced || r.f(2)? == 0;
            let show_frame = reduced || r.flag()?;
            // A shown key frame takes every slot, and another frame can take any.
            let alike = (key_frame && show_frame) || self.slots == Slots::Empty || self.slots == Slots::Alike(color);
            self.slots = if alike { Slots::Alike(color) } else { Slots::Unlike };
            Ok(if show_frame { Frame::Shown(Some(color)) } else { Frame::Hidden })
        }
    }
}
