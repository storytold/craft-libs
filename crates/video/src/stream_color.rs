//! The colour a video track states in its own parameter sets: the video usability information
//! (VUI) of an H.264 or HEVC sequence parameter set (SPS), or an AV1 sequence header. A container
//! often leaves the colour out, and then these are the only place that has it.
//!
//! [`from_configuration`] reads the parameter sets in the track's codec configuration.
//! [`from_picture`] reads those a picture decodes with, for a track that keeps them in its
//! samples. Both read the records and parse the parameter sets with the decoders' own code, so the
//! colour is the one a decoded picture is tagged with, and neither decodes a picture.
//!
//! What the container says, which source wins and what is assumed where none says anything are the
//! caller's to decide. So is how large a sample may be to be read: these functions take bytes that
//! are already in memory.

use craft_media::{CodecId, CodecParams};

use crate::frame::ColorTags;

/// The colour that the codec configuration of the track `params` describes states: its `avcC`,
/// `hvcC` or `av1C` record, or Annex B parameter sets.
///
/// `None` when the configuration holds no parameter set a decoder can read, so only the samples can
/// say ([`from_picture`]), and for a codec that is not H.264, HEVC or AV1 or has no decoder in this
/// build. A parameter set that states no colour gives [`ColorTags::UNSPECIFIED`]. Of several SPSs the
/// first answers, as only a picture names its own; of several sequence headers the last, which is the
/// one a decoder keeps.
pub fn from_configuration(params: &CodecParams) -> Option<ColorTags> {
    match params.codec {
        #[cfg(feature = "h264-decode")]
        CodecId::H264 => h264(params)?.configured(),
        #[cfg(feature = "hevc-decode")]
        CodecId::Hevc => hevc(params)?.configured(),
        #[cfg(feature = "av1-decode")]
        CodecId::Av1 => obu::Track::new(params).stated(),
        _ => None,
    }
}

/// The colour of the picture in the last sample of `run`, from the parameter set it decodes with.
/// That one can be in the sample, in the samples before it or in the configuration of the track
/// `params` describes: a decoder keeps parameter sets by id, each in place of the one before it, and
/// a slice names its own. An AV1 frame has the last sequence header before it, also where a later sample
/// shows it again (`show_existing_frame`). So `run` is the picture's sample alone where decoding can
/// start at it, or else the samples from where decoding starts.
///
/// Samples are as [`TrackDecoder::decode`](crate::TrackDecoder::decode) takes them:
/// length-prefixed NAL units when the configuration is an `avcC` or `hvcC` record, else Annex B.
///
/// A sample before the picture's counts as far as a decoder takes it: not at all when the framing of
/// its NAL units is broken, and else up to a parameter set that the decoder refuses. A slice or frame
/// that it refuses goes unnoticed, as only decoding tells. The picture's own sample counts up to where
/// it is cut short, and when that is before the picture, the last SPS or sequence header is the best
/// guess.
///
/// `None` when the picture leads to no parameter set, and for the codecs [`from_configuration`] does
/// not read. `None` also when the picture is an AV1 frame shown again and can't be told from others of
/// another colour, which only a stream that changes its colour without a shown key frame has.
pub fn from_picture<S: AsRef<[u8]>>(params: &CodecParams, run: &[S]) -> Option<ColorTags> {
    match params.codec {
        #[cfg(feature = "h264-decode")]
        CodecId::H264 => h264(params)?.picture(run),
        #[cfg(feature = "hevc-decode")]
        CodecId::Hevc => hevc(params)?.picture(run),
        #[cfg(feature = "av1-decode")]
        CodecId::Av1 => obu::Track::new(params).picture(run),
        _ => None,
    }
}

#[cfg(feature = "h264-decode")]
fn h264(params: &CodecParams) -> Option<nal::Track<'_, crate::h264::decode::params::Sps>> {
    nal::Track::new(params, |record| boxed(crate::h264::decode::avcc_parameter_sets(record)), nal::h264_unit)
}

#[cfg(feature = "hevc-decode")]
fn hevc(params: &CodecParams) -> Option<nal::Track<'_, ()>> {
    nal::Track::new(params, |record| boxed(crate::hevc::decode::hvcc_nals(record)), nal::hevc_unit)
}

/// What a decoder reads in an `avcC` or `hvcC` record, as [`nal::Track::new`] takes it for either.
#[cfg(any(feature = "h264-decode", feature = "hevc-decode"))]
fn boxed<'a, E>(record: Result<(usize, impl IntoIterator<Item = &'a [u8]> + 'a), E>) -> Option<nal::Record<'a>> {
    record.ok().map(|(length_size, sets)| (length_size, Box::new(sets.into_iter()) as _))
}

/// H.264 and HEVC, whose slices lead to their SPS in the same way.
#[cfg(any(feature = "h264-decode", feature = "hevc-decode"))]
mod nal {
    use craft_media::CodecParams;
    use craft_media::bitstream::{BitReader, unescape_rbsp};

    use crate::access_unit::{leading_nal_units, nal_units};
    use crate::frame::ColorTags;

    /// What an `avcC` or `hvcC` record holds: the size of the length before each NAL unit of a
    /// sample, and the record's own NAL units, one at a time as a hostile one can hold millions.
    pub(super) type Record<'a> = (usize, Box<dyn Iterator<Item = &'a [u8]> + 'a>);

    /// What leads from a picture to its colour, as a NAL unit states it.
    pub(super) enum Unit<S> {
        /// `sps` is what a later unit is read with.
        Sps {
            id: u32,
            color: ColorTags,
            sps: S,
        },
        Pps {
            id: u32,
            sps_id: u32,
        },
        Slice {
            pps_id: u32,
        },
        /// One that leads nowhere.
        Other,
    }

    /// Reads a NAL unit of a codec with the SPSs before it, by id: `None` for one that the decoder
    /// refuses.
    type ReadUnit<S> = fn(&[u8], &[Option<S>]) -> Option<Unit<S>>;

    /// The parameter sets a decoder keeps, each in place of the one before it with its id.
    struct Sets<S> {
        // H.264 has 32 SPS ids and 256 PPS ids, and HEVC fewer.
        spss: Vec<Option<S>>,
        colors: [Option<ColorTags>; 32],
        pps_sps_ids: [Option<u32>; 256],
        /// The colour of the last SPS.
        last: Option<ColorTags>,
    }

    impl<S> Sets<S> {
        fn new() -> Self {
            Sets { spss: std::iter::repeat_with(|| None).take(32).collect(), colors: [None; 32], pps_sps_ids: [None; 256], last: None }
        }

        /// Keeps `unit` if it is a parameter set.
        fn keep(&mut self, unit: Unit<S>) {
            match unit {
                Unit::Sps { id, color, sps } => {
                    if let (Some(slot), Some(slot_color)) = (self.spss.get_mut(id as usize), self.colors.get_mut(id as usize)) {
                        (*slot, *slot_color, self.last) = (Some(sps), Some(color), Some(color));
                    }
                }
                Unit::Pps { id, sps_id } => {
                    if let Some(slot) = self.pps_sps_ids.get_mut(id as usize) {
                        *slot = Some(sps_id);
                    }
                }
                Unit::Slice { .. } | Unit::Other => {}
            }
        }

        /// The colour of the SPS that the PPS `pps_id` names.
        fn color(&self, pps_id: u32) -> Option<ColorTags> {
            let sps_id = (*self.pps_sps_ids.get(pps_id as usize)?)?;
            *self.colors.get(sps_id as usize)?
        }
    }

    /// A track's configuration, and how its samples are read.
    pub(super) struct Track<'a, S> {
        /// The NAL units in the configuration.
        configuration: Box<dyn Iterator<Item = &'a [u8]> + 'a>,
        /// The size of the length before each NAL unit of a sample; `None` for Annex B samples.
        length_size: Option<usize>,
        unit: ReadUnit<S>,
    }

    impl<'a, S> Track<'a, S> {
        /// `record` reads an `avcC` or `hvcC` record. `None` when it cannot, as the decoder cannot.
        pub(super) fn new(params: &'a CodecParams, record: fn(&'a [u8]) -> Option<Record<'a>>, unit: ReadUnit<S>) -> Option<Self> {
            let extradata = params.extradata.as_slice();
            if extradata.is_empty() || crate::track::is_annex_b(extradata) {
                return Some(Track { configuration: Box::new(leading_nal_units(extradata, None)), length_size: None, unit });
            }
            let (length_size, configuration) = record(extradata)?;
            Some(Track { configuration, length_size: Some(length_size), unit })
        }

        /// The colour of the first SPS in the configuration.
        pub(super) fn configured(mut self) -> Option<ColorTags> {
            self.configuration.find_map(|nal| if let Some(Unit::Sps { color, .. }) = (self.unit)(nal, &[]) { Some(color) } else { None })
        }

        /// The colour of the SPS that the picture in the last sample of `run` decodes with.
        pub(super) fn picture<T: AsRef<[u8]>>(self, run: &[T]) -> Option<ColorTags> {
            let (picture, before) = run.split_last()?;
            let Track { configuration, length_size, unit } = self;
            let mut sets = Sets::new();
            for nal in configuration {
                if let Some(unit) = unit(nal, &sets.spss) {
                    sets.keep(unit);
                }
            }
            // The decoder takes nothing from a sample whose framing is broken, and leaves out what
            // follows a unit that it refuses.
            for nals in before.iter().filter_map(|sample| nal_units(sample.as_ref(), length_size).ok()) {
                for nal in nals {
                    let Some(unit) = unit(nal, &sets.spss) else { break };
                    sets.keep(unit);
                }
            }
            for nal in leading_nal_units(picture.as_ref(), length_size) {
                match unit(nal, &sets.spss) {
                    Some(Unit::Slice { pps_id }) => return sets.color(pps_id),
                    Some(unit) => sets.keep(unit),
                    None => {}
                }
            }
            sets.last
        }
    }

    #[cfg(feature = "h264-decode")]
    pub(super) fn h264_unit(nal: &[u8], spss: &[Option<crate::h264::decode::params::Sps>]) -> Option<Unit<crate::h264::decode::params::Sps>> {
        use crate::h264::decode::{
            params::{Pps, Sps},
            slice::{NalHeader, nal_type},
        };
        let Some((&header, payload)) = nal.split_first() else { return Some(Unit::Other) };
        match NalHeader::parse(header).ok()?.nal_unit_type {
            nal_type::SPS => {
                let sps = Sps::parse(&unescape_rbsp(payload)).ok()?;
                let vui = sps.vui.clone().unwrap_or_default();
                let color = ColorTags {
                    primaries: vui.colour_primaries,
                    transfer: vui.transfer_characteristics,
                    matrix: vui.matrix_coefficients,
                    full_range: vui.full_range,
                };
                Some(Unit::Sps { id: sps.id, color, sps })
            }
            nal_type::PPS => {
                let pps = Pps::parse(&unescape_rbsp(payload), spss).ok()?;
                Some(Unit::Pps { id: pps.id, sps_id: pps.sps_id })
            }
            nal_type::SLICE | nal_type::IDR => {
                let start = rbsp_start(payload);
                let mut r = BitReader::new(&start);
                let _first_mb_in_slice = r.read_ue().ok()?;
                let _slice_type = r.read_ue().ok()?;
                Some(Unit::Slice { pps_id: r.read_ue().ok()? })
            }
            nal_type::SLICE_DPA | nal_type::SLICE_DPB | nal_type::SLICE_DPC => None,
            _ => Some(Unit::Other),
        }
    }

    #[cfg(feature = "hevc-decode")]
    pub(super) fn hevc_unit(nal: &[u8], _: &[Option<()>]) -> Option<Unit<()>> {
        use crate::hevc::decode::{
            params::{Pps, Sps, Vps},
            slice::{NalHeader, nal_type},
        };
        // The decoder skips one too short for a header.
        let Some((_, payload)) = nal.split_at_checked(2) else { return Some(Unit::Other) };
        let header = NalHeader::parse(nal).ok()?;
        // The decoder skips what isn't the base layer's, as a spatial video's other eye.
        if header.layer_id != 0 {
            return Some(Unit::Other);
        }
        match header.nal_type {
            nal_type::VPS => Vps::parse(&unescape_rbsp(payload)).ok().map(|_| Unit::Other),
            nal_type::SPS => {
                let sps = Sps::parse(&unescape_rbsp(payload)).ok()?;
                let vui = sps.vui.unwrap_or_default();
                let color = ColorTags {
                    primaries: vui.colour_primaries,
                    transfer: vui.transfer_characteristics,
                    matrix: vui.matrix_coefficients,
                    full_range: vui.full_range,
                };
                Some(Unit::Sps { id: sps.id, color, sps: () })
            }
            nal_type::PPS => {
                let pps = Pps::parse(&unescape_rbsp(payload)).ok()?;
                Some(Unit::Pps { id: pps.id, sps_id: pps.sps_id })
            }
            nal_type::TRAIL_N..=nal_type::RASL_R | nal_type::BLA_W_LP..=nal_type::CRA => {
                let start = rbsp_start(payload);
                let mut r = BitReader::new(&start);
                let _first_slice_segment_in_pic = r.read_flag().ok()?;
                // A random access picture also has no_output_of_prior_pics_flag.
                if header.is_irap() {
                    r.read_flag().ok()?;
                }
                Some(Unit::Slice { pps_id: r.read_ue().ok()? })
            }
            _ => Some(Unit::Other),
        }
    }

    /// Enough of a slice's payload for the PPS id it starts with, so that a large one isn't copied.
    fn rbsp_start(payload: &[u8]) -> Vec<u8> {
        unescape_rbsp(payload.get(..32).unwrap_or(payload))
    }
}

/// AV1, whose frames have the last sequence header before them, and can be shown again under a later
/// one.
#[cfg(feature = "av1-decode")]
mod obu {
    use craft_media::CodecParams;

    use crate::av1::decode::SequenceHeader;
    use crate::av1::decode::bits::{BitReader, split_obu};
    use crate::frame::ColorTags;

    /// What a decoder of a track holds that a picture's colour depends on.
    pub(super) struct Track {
        /// The last sequence header.
        header: Option<SequenceHeader>,
        slots: Slots,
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
        /// The decoder of the track `params` describes before its first sample.
        pub(super) fn new(params: &CodecParams) -> Self {
            let mut track = Track { header: None, slots: Slots::Empty };
            track.read(crate::track::av1c_config_obus(&params.extradata).unwrap_or_default());
            track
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
            before.iter().for_each(|sample| self.read(sample.as_ref()));
            let mut obus = picture.as_ref();
            while let Some(frame) = self.next_frame(&mut obus) {
                if let Frame::Shown(color) = frame {
                    return color;
                }
            }
            self.stated()
        }

        fn read(&mut self, mut obus: &[u8]) {
            while self.next_frame(&mut obus).is_some() {}
        }

        /// Reads `obus` through the next frame header, or to an OBU that the decoder refuses, as it
        /// leaves out what follows.
        fn next_frame(&mut self, obus: &mut &[u8]) -> Option<Frame> {
            loop {
                let (obu_type, payload, rest) = split_obu(obus).ok()?;
                *obus = rest;
                match obu_type {
                    // OBU_SEQUENCE_HEADER
                    1 => self.header = Some(SequenceHeader::parse(payload).ok()?),
                    // OBU_FRAME_HEADER, OBU_FRAME, OBU_REDUNDANT_FRAME_HEADER
                    3 | 6 | 7 => return self.frame(payload),
                    _ => {}
                }
            }
        }

        fn frame(&mut self, header: &[u8]) -> Option<Frame> {
            let color = self.stated()?;
            let mut r = BitReader::new(header);
            // Then the frame is a shown key frame, and its header leaves out the fields that say so.
            let reduced = self.header.as_ref()?.reduced_still_picture_header;
            let show_existing_frame = !reduced && r.flag().ok()?;
            if show_existing_frame {
                return Some(Frame::Shown(match self.slots {
                    Slots::Alike(color) => Some(color),
                    Slots::Unlike => None,
                    // The frame isn't in the run: the last sequence header is the best guess.
                    Slots::Empty => Some(color),
                }));
            }
            let key_frame = reduced || r.f(2).ok()? == 0;
            let show_frame = reduced || r.flag().ok()?;
            // A shown key frame takes every slot, and another frame can take any.
            let alike = (key_frame && show_frame) || self.slots == Slots::Empty || self.slots == Slots::Alike(color);
            self.slots = if alike { Slots::Alike(color) } else { Slots::Unlike };
            Some(if show_frame { Frame::Shown(Some(color)) } else { Frame::Hidden })
        }
    }
}
