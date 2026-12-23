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
        CodecId::Av1 => sequence_header_color(crate::track::av1c_config_obus(&params.extradata).ok()?, false),
        _ => None,
    }
}

/// The colour of the picture in the last sample of `run`, from the parameter set it decodes with.
/// That one can be in the sample, in the samples before it or in the configuration of the track
/// `params` describes: a decoder keeps parameter sets by id, each in place of the one before it, and
/// a slice names its own. An AV1 frame has the last sequence header before it. So `run` is the
/// picture's sample alone where decoding can start at it, or else the samples from where decoding
/// starts.
///
/// Samples are as [`TrackDecoder::decode`](crate::TrackDecoder::decode) takes them:
/// length-prefixed NAL units when the configuration is an `avcC` or `hvcC` record, else Annex B.
///
/// `None` when the picture leads to no parameter set, and for the codecs [`from_configuration`] does
/// not read. A sample that is cut short before its first slice counts as far as it goes: the last SPS
/// is then the best guess.
pub fn from_picture<S: AsRef<[u8]>>(params: &CodecParams, run: &[S]) -> Option<ColorTags> {
    match params.codec {
        #[cfg(feature = "h264-decode")]
        CodecId::H264 => h264(params)?.picture(run),
        #[cfg(feature = "hevc-decode")]
        CodecId::Hevc => hevc(params)?.picture(run),
        #[cfg(feature = "av1-decode")]
        CodecId::Av1 => {
            let (picture, before) = run.split_last()?;
            sequence_header_color(picture.as_ref(), true)
                .or_else(|| before.iter().rev().find_map(|sample| sequence_header_color(sample.as_ref(), false)))
                .or_else(|| from_configuration(params))
        }
        _ => None,
    }
}

/// The colour in the last sequence header OBU of `obus`; with `to_frame`, in the last one before the
/// first frame, as a later one is not that frame's.
#[cfg(feature = "av1-decode")]
fn sequence_header_color(obus: &[u8], to_frame: bool) -> Option<ColorTags> {
    let (mut rest, mut stated) = (obus, None);
    while let Ok((obu_type, payload, after)) = crate::av1::decode::bits::split_obu(rest) {
        match obu_type {
            // OBU_SEQUENCE_HEADER
            1 => {
                if let Ok(header) = crate::av1::decode::SequenceHeader::parse(payload) {
                    stated = Some(ColorTags {
                        primaries: header.color.color_primaries,
                        transfer: header.color.transfer_characteristics,
                        matrix: header.color.matrix_coefficients,
                        full_range: header.color.color_range,
                    });
                }
            }
            // OBU_FRAME_HEADER, OBU_FRAME
            3 | 6 if to_frame => break,
            _ => {}
        }
        rest = after;
    }
    stated
}

#[cfg(feature = "h264-decode")]
fn h264(params: &CodecParams) -> Option<nal::Track<'_>> {
    nal::Track::new(params, |record| boxed(crate::h264::decode::avcc_parameter_sets(record)), nal::h264_unit)
}

#[cfg(feature = "hevc-decode")]
fn hevc(params: &CodecParams) -> Option<nal::Track<'_>> {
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
    use craft_media::bitstream::{BitReader, annexb_nals, length_prefixed_nal_units, unescape_rbsp};

    use crate::frame::ColorTags;

    /// What an `avcC` or `hvcC` record holds: the size of the length before each NAL unit of a
    /// sample, and the record's own NAL units, one at a time as a hostile one can hold millions.
    pub(super) type Record<'a> = (usize, Box<dyn Iterator<Item = &'a [u8]> + 'a>);

    /// What leads from a picture to its colour, as a NAL unit states it.
    pub(super) enum Unit {
        Sps { id: u32, color: ColorTags },
        Pps { id: u32, sps_id: u32 },
        Slice { pps_id: u32 },
    }

    /// A track's configuration, and how its samples are read.
    pub(super) struct Track<'a> {
        /// The NAL units in the configuration.
        sets: Box<dyn Iterator<Item = &'a [u8]> + 'a>,
        /// The size of the length before each NAL unit of a sample; `None` for Annex B samples.
        length_size: Option<usize>,
        /// Reads a NAL unit of the codec: `None` for one that leads nowhere and for a damaged one.
        unit: fn(&[u8]) -> Option<Unit>,
    }

    impl<'a> Track<'a> {
        /// `record` reads an `avcC` or `hvcC` record. `None` when it cannot, as the decoder cannot.
        pub(super) fn new(params: &'a CodecParams, record: fn(&'a [u8]) -> Option<Record<'a>>, unit: fn(&[u8]) -> Option<Unit>) -> Option<Self> {
            let extradata = params.extradata.as_slice();
            if extradata.is_empty() || crate::track::is_annex_b(extradata) {
                return Some(Track { sets: Box::new(annexb_nals(extradata).into_iter()), length_size: None, unit });
            }
            let (length_size, sets) = record(extradata)?;
            Some(Track { sets, length_size: Some(length_size), unit })
        }

        /// The colour of the first SPS in the configuration.
        pub(super) fn configured(self) -> Option<ColorTags> {
            self.sets.filter_map(self.unit).find_map(|unit| if let Unit::Sps { color, .. } = unit { Some(color) } else { None })
        }

        /// The colour of the SPS that the picture in the last sample of `run` decodes with.
        pub(super) fn picture<S: AsRef<[u8]>>(self, run: &'a [S]) -> Option<ColorTags> {
            let (picture, before) = run.split_last()?;
            let Track { sets, length_size, unit } = self;
            let earlier = sets.chain(before.iter().flat_map(|sample| nals(sample.as_ref(), length_size)));
            let earlier = earlier.filter_map(unit).filter(|unit| !matches!(unit, Unit::Slice { .. }));
            // H.264 has 32 SPS ids and 256 PPS ids, and HEVC fewer.
            let (mut sps_colors, mut pps_sps_ids) = ([None; 32], [None; 256]);
            let mut last = None;
            for unit in earlier.chain(nals(picture.as_ref(), length_size).filter_map(unit)) {
                match unit {
                    Unit::Sps { id, color } => {
                        if let Some(slot) = sps_colors.get_mut(id as usize) {
                            *slot = Some(color);
                            last = Some(color);
                        }
                    }
                    Unit::Pps { id, sps_id } => {
                        if let Some(slot) = pps_sps_ids.get_mut(id as usize) {
                            *slot = Some(sps_id);
                        }
                    }
                    Unit::Slice { pps_id } => {
                        let sps_id: u32 = (*pps_sps_ids.get(pps_id as usize)?)?;
                        return *sps_colors.get(sps_id as usize)?;
                    }
                }
            }
            last
        }
    }

    /// The NAL units of a sample, up to one that is cut short.
    fn nals(sample: &[u8], length_size: Option<usize>) -> Box<dyn Iterator<Item = &[u8]> + '_> {
        match length_size {
            Some(size) => Box::new(length_prefixed_nal_units(sample, size).map_while(Result::ok)),
            None => Box::new(annexb_nals(sample).into_iter()),
        }
    }

    #[cfg(feature = "h264-decode")]
    pub(super) fn h264_unit(nal: &[u8]) -> Option<Unit> {
        use crate::h264::decode::{
            params::Sps,
            slice::{NalHeader, nal_type},
        };
        let (&header, payload) = nal.split_first()?;
        match NalHeader::parse(header).ok()?.nal_unit_type {
            nal_type::SPS => {
                let sps = Sps::parse(&unescape_rbsp(payload)).ok()?;
                let vui = sps.vui.unwrap_or_default();
                let color = ColorTags {
                    primaries: vui.colour_primaries,
                    transfer: vui.transfer_characteristics,
                    matrix: vui.matrix_coefficients,
                    full_range: vui.full_range,
                };
                Some(Unit::Sps { id: sps.id, color })
            }
            nal_type::PPS => pps(payload),
            nal_type::SLICE | nal_type::IDR => {
                let start = rbsp_start(payload);
                let mut r = BitReader::new(&start);
                let _first_mb_in_slice = r.read_ue().ok()?;
                let _slice_type = r.read_ue().ok()?;
                Some(Unit::Slice { pps_id: r.read_ue().ok()? })
            }
            _ => None,
        }
    }

    #[cfg(feature = "hevc-decode")]
    pub(super) fn hevc_unit(nal: &[u8]) -> Option<Unit> {
        use crate::hevc::decode::{
            params::Sps,
            slice::{NalHeader, nal_type},
        };
        let header = NalHeader::parse(nal).ok()?;
        // The decoder skips what isn't the base layer's, as a spatial video's other eye.
        if header.layer_id != 0 {
            return None;
        }
        let payload = nal.get(2..)?;
        match header.nal_type {
            nal_type::SPS => {
                let sps = Sps::parse(&unescape_rbsp(payload)).ok()?;
                let vui = sps.vui.unwrap_or_default();
                let color = ColorTags {
                    primaries: vui.colour_primaries,
                    transfer: vui.transfer_characteristics,
                    matrix: vui.matrix_coefficients,
                    full_range: vui.full_range,
                };
                Some(Unit::Sps { id: sps.id, color })
            }
            nal_type::PPS => pps(payload),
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
            _ => None,
        }
    }

    /// A PPS starts with its own id and its SPS's, in H.264 and HEVC.
    fn pps(payload: &[u8]) -> Option<Unit> {
        let start = rbsp_start(payload);
        let mut r = BitReader::new(&start);
        Some(Unit::Pps { id: r.read_ue().ok()?, sps_id: r.read_ue().ok()? })
    }

    /// Enough of a unit's payload for the ids it starts with, so that a large slice isn't copied.
    fn rbsp_start(payload: &[u8]) -> Vec<u8> {
        unescape_rbsp(payload.get(..32).unwrap_or(payload))
    }
}
