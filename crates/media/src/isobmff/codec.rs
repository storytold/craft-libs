//! Sample entries (`stsd` children) and codec configuration records: parsing and serialization.

use crate::CodecId;
use crate::bitstream::BitReader;
use crate::isobmff::bytes::{BoxBuf, Cur, FourCc, boxes};
use crate::isobmff::error::{Error, Result};

/// One sample description (an entry of `stsd`).
#[derive(Clone, Debug, PartialEq)]
pub struct SampleEntry {
    /// Sample entry format (`avc1`, `mp4a`, `apch`, …).
    pub format: FourCc,
    /// Index into the `dref` of the track's `dinf` box (1-based; usually 1).
    pub data_reference_index: u16,
    #[allow(missing_docs)]
    pub codec: CodecConfig,
    /// Present for visual sample entries.
    pub video: Option<VideoParams>,
    /// Present for audio sample entries.
    pub audio: Option<AudioParams>,
    /// `btrt` box.
    pub bitrate: Option<BitRate>,
}

/// `btrt` box.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BitRate {
    /// Decoding buffer size in bytes.
    pub buffer_size: u32,
    /// Maximum bitrate in bits per second.
    pub max_bitrate: u32,
    /// Average bitrate in bits per second.
    pub avg_bitrate: u32,
}

/// Codec configuration decoded from the sample entry.
#[derive(Clone, Debug, PartialEq)]
pub enum CodecConfig {
    #[allow(missing_docs)]
    Avc(AvcConfig),
    #[allow(missing_docs)]
    Hevc(HevcConfig),
    #[allow(missing_docs)]
    Av1(Av1Config),
    #[allow(missing_docs)]
    Vp9(VpcConfig),
    /// Apple ProRes; fourcc is `apch`/`apcn`/`apcs`/`apco`/`ap4h`/`ap4x`.
    ProRes {
        #[allow(missing_docs)]
        fourcc: FourCc,
    },
    /// Motion JPEG (`jpeg`, `mjpa`, `mjpb`).
    Jpeg {
        #[allow(missing_docs)]
        fourcc: FourCc,
    },
    /// Avid DNxHD/DNxHR (`AVdn`, `AVdh`).
    Dnx {
        #[allow(missing_docs)]
        fourcc: FourCc,
    },
    /// Advanced Professional Video (`apv1` + `apvC`).
    Apv(ApvConfig),
    /// Cinepak (`cvid`).
    Cinepak {
        #[allow(missing_docs)]
        fourcc: FourCc,
        #[allow(missing_docs)]
        color_table_id: i16,
        #[allow(missing_docs)]
        color_table: Option<Vec<u8>>,
    },
    #[allow(missing_docs)]
    Aac(AacConfig),
    /// MPEG-1/2 audio (esds object type 0x69/0x6B, or QuickTime `.mp3` / `.mp2`). Usually layer
    /// III, but these name no layer: ffmpeg stores MP2 as `mp4a` + 0x6B. Each frame header has it,
    /// and [`crate::isobmff::Track::codec_params`] reports the layer the first frame names.
    Mp3,
    /// Vorbis (`mp4a` + `esds` object type 0xDD, which ffmpeg writes): the identification,
    /// comment and setup headers, split from the Xiph-laced decoder-specific info. Empty when that
    /// is not three Xiph-laced packets.
    Vorbis {
        #[allow(missing_docs)]
        headers: Vec<Vec<u8>>,
    },
    #[allow(missing_docs)]
    Pcm(PcmConfig),
    /// ALAC magic cookie (ALACSpecificConfig, 24 bytes, optionally followed by a channel layout).
    Alac {
        #[allow(missing_docs)]
        cookie: Vec<u8>,
    },
    #[allow(missing_docs)]
    Opus(OpusConfig),
    #[allow(missing_docs)]
    Flac(FlacConfig),
    /// `dac3` payload.
    Ac3 {
        #[allow(missing_docs)]
        dac3: Vec<u8>,
    },
    /// `dec3` payload.
    Eac3 {
        #[allow(missing_docs)]
        dec3: Vec<u8>,
    },
    #[allow(missing_docs)]
    Timecode(TimecodeConfig),
    /// Anything else; `raw` is the full sample entry payload (after the 8-byte box header).
    Unknown {
        #[allow(missing_docs)]
        fourcc: FourCc,
        #[allow(missing_docs)]
        raw: Vec<u8>,
    },
}

impl CodecConfig {
    /// The codec this configuration is for. `Mp3` covers every MPEG audio layer: these entries
    /// name none, and each frame header has it (ffmpeg stores MP2 as `mp4a` + 0x6B);
    /// [`crate::isobmff::Track::codec_params`] reads it from the first frame.
    pub fn codec_id(&self) -> CodecId {
        match self {
            CodecConfig::Avc(_) => CodecId::H264,
            CodecConfig::Hevc(_) => CodecId::Hevc,
            CodecConfig::Av1(_) => CodecId::Av1,
            CodecConfig::Vp9(_) => CodecId::Vp9,
            CodecConfig::ProRes { .. } => CodecId::ProRes,
            CodecConfig::Jpeg { .. } => CodecId::Mjpeg,
            CodecConfig::Aac(_) => CodecId::Aac,
            CodecConfig::Mp3 => CodecId::Mp3,
            CodecConfig::Vorbis { .. } => CodecId::Vorbis,
            CodecConfig::Pcm(_) => CodecId::Pcm,
            CodecConfig::Alac { .. } => CodecId::Alac,
            CodecConfig::Opus(_) => CodecId::Opus,
            CodecConfig::Flac(_) => CodecId::Flac,
            CodecConfig::Ac3 { .. } => CodecId::Ac3,
            CodecConfig::Eac3 { .. } => CodecId::Eac3,
            CodecConfig::Dnx { .. } => CodecId::Dnxhd,
            CodecConfig::Apv(_) => CodecId::Apv,
            CodecConfig::Cinepak { .. } => CodecId::Cinepak,
            CodecConfig::Timecode(_) | CodecConfig::Unknown { .. } => CodecId::Unknown,
        }
    }

    /// The codec configuration in Matroska's `CodecPrivate` form (see [`crate::CodecParams`]):
    /// the `OpusHead` built from `dOps`, `fLaC` + the `dfLa` metadata blocks, the Vorbis headers
    /// Xiph-laced, the other records as stored.
    pub fn extradata(&self) -> Vec<u8> {
        match self {
            CodecConfig::Avc(c) => c.to_bytes(),
            CodecConfig::Hevc(c) => c.to_bytes(),
            CodecConfig::Av1(c) => c.to_bytes(),
            CodecConfig::Vp9(c) => c.to_bytes(),
            CodecConfig::Apv(c) => c.record_bytes(),
            CodecConfig::Aac(a) => a.asc.clone(),
            CodecConfig::Vorbis { headers } => crate::xiph_lace(headers).unwrap_or_default(),
            CodecConfig::Alac { cookie } => cookie.clone(),
            CodecConfig::Opus(o) => o.opus_head(),
            CodecConfig::Flac(f) => [b"fLaC".as_slice(), &f.metadata_blocks].concat(),
            CodecConfig::Ac3 { dac3 } => dac3.clone(),
            CodecConfig::Eac3 { dec3 } => dec3.clone(),
            _ => Vec::new(),
        }
    }

    /// A short human-readable codec name.
    pub fn name(&self) -> &'static str {
        match self {
            CodecConfig::Avc(_) => "h264",
            CodecConfig::Hevc(_) => "hevc",
            CodecConfig::Av1(_) => "av1",
            CodecConfig::Vp9(_) => "vp9",
            CodecConfig::ProRes { .. } => "prores",
            CodecConfig::Jpeg { .. } => "mjpeg",
            CodecConfig::Dnx { .. } => "dnxhd",
            CodecConfig::Apv(_) => "apv",
            CodecConfig::Cinepak { .. } => "cinepak",
            CodecConfig::Aac(_) => "aac",
            CodecConfig::Mp3 => "mp3",
            CodecConfig::Vorbis { .. } => "vorbis",
            CodecConfig::Pcm(_) => "pcm",
            CodecConfig::Alac { .. } => "alac",
            CodecConfig::Opus(_) => "opus",
            CodecConfig::Flac(_) => "flac",
            CodecConfig::Ac3 { .. } => "ac3",
            CodecConfig::Eac3 { .. } => "eac3",
            CodecConfig::Timecode(_) => "timecode",
            CodecConfig::Unknown { .. } => "unknown",
        }
    }

    /// A decoded 256-color RGB palette from this configuration, if it provides one.
    pub fn palette(&self) -> Option<[u8; 768]> {
        match self {
            CodecConfig::Cinepak { color_table: Some(table), .. } => parse_qt_palette(table),
            _ => None,
        }
    }
}

/// Parses a QuickTime color table payload into 256 RGB triplets.
pub(crate) fn parse_qt_palette(table: &[u8]) -> Option<[u8; 768]> {
    if table.len() < 8 {
        return None;
    }
    let flags = u16::from_be_bytes([table[4], table[5]]);
    let size = u16::from_be_bytes([table[6], table[7]]);
    let entries = usize::from(size).checked_add(1)?;
    let payload = &table[8..];
    if payload.len() < entries.checked_mul(8)? {
        return None;
    }
    let mut palette = [0; 768];
    for position in 0..entries.min(256) {
        let entry = &payload[position * 8..(position + 1) * 8];
        let index = if flags & 0x8000 != 0 { position } else { usize::from(u16::from_be_bytes([entry[0], entry[1]])) };
        if index >= 256 {
            continue;
        }
        palette[index * 3] = entry[2];
        palette[index * 3 + 1] = entry[4];
        palette[index * 3 + 2] = entry[6];
    }
    Some(palette)
}

mod audio;
mod parse;
mod video;
mod write;

pub use audio::{AacConfig, AudioParams, FlacConfig, OpusConfig, PcmConfig, TimecodeConfig, parse_asc};
pub(crate) use parse::parse_sample_entry;

/// What a `logs` box may hold: a non-empty identifier of at most 255 bytes with no NUL.
fn valid_log_identifier(s: &str) -> bool {
    !s.is_empty() && s.len() <= 255 && !s.as_bytes().contains(&0)
}
pub use video::{
    ApvConfig, Av1Config, AvcConfig, CleanAperture, ColorInfo, FieldInfo, HevcConfig, HevcNalArray, MasteringDisplay, VideoParams, VpcConfig,
};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::isobmff::DolbyVisionConfig;

    fn color_table() -> Vec<u8> {
        let mut table = vec![0; 16];
        table[4..6].copy_from_slice(&1u16.to_be_bytes());
        table
    }

    #[test]
    fn cinepak_writer_normalizes_custom_table_id_to_zero() {
        let fourcc = FourCc(*b"cvid");
        let entry = SampleEntry {
            format: fourcc,
            data_reference_index: 1,
            codec: CodecConfig::Cinepak { fourcc, color_table_id: 7, color_table: Some(color_table()) },
            video: Some(VideoParams { width: 4, height: 4, depth: 8, ..Default::default() }),
            audio: None,
            bitrate: None,
        };
        let mut bytes = BoxBuf::new();
        entry.write(&mut bytes, true).expect("write");
        let parsed = parse_sample_entry(fourcc, &bytes.buf[8..], FourCc(*b"vide"), true).expect("parse");
        assert!(matches!(parsed.codec, CodecConfig::Cinepak { color_table_id: 0, color_table: Some(_), .. }));
    }

    #[test]
    fn cinepak_writer_does_not_write_bare_id_zero() {
        let mut entry = SampleEntry::cinepak(4, 4);
        entry.codec = CodecConfig::Cinepak { fourcc: FourCc(*b"cvid"), color_table_id: 0, color_table: None };
        let mut bytes = BoxBuf::new();
        entry.write(&mut bytes, true).expect("write");
        let parsed = parse_sample_entry(entry.format, &bytes.buf[8..], FourCc(*b"vide"), true).expect("parse");
        assert!(matches!(parsed.codec, CodecConfig::Cinepak { color_table_id: -1, color_table: None, .. }));
    }

    #[test]
    fn cinepak_opens_without_missing_or_truncated_color_tables() {
        use crate::isobmff::{Brand, Mp4Writer, TrackConfig, WriteSample, WriterOptions, open};
        use std::io::Cursor;

        let format = FourCc(*b"cvid");
        let mut entry = SampleEntry::cinepak(4, 4);
        entry.codec = CodecConfig::Cinepak { fourcc: format, color_table_id: 0, color_table: None };
        let mut bytes = BoxBuf::new();
        entry.write(&mut bytes, true).expect("write");
        bytes.buf[84..86].copy_from_slice(&0i16.to_be_bytes());
        let parsed = parse_sample_entry(format, &bytes.buf[8..], FourCc(*b"vide"), true).expect("missing table is not fatal");
        assert!(matches!(parsed.codec, CodecConfig::Cinepak { color_table_id: 0, color_table: None, .. }));

        let mut valid = SampleEntry::cinepak(4, 4);
        valid.codec = CodecConfig::Cinepak { fourcc: format, color_table_id: 0, color_table: Some(color_table()) };
        let mut bytes = BoxBuf::new();
        valid.write(&mut bytes, true).expect("write");
        bytes.buf.truncate(bytes.buf.len() - 1);
        let parsed = parse_sample_entry(format, &bytes.buf[8..], FourCc(*b"vide"), true).expect("truncated table is not fatal");
        assert!(matches!(parsed.codec, CodecConfig::Cinepak { color_table_id: 0, color_table: None, .. }));

        entry.codec = CodecConfig::Cinepak { fourcc: format, color_table_id: 0, color_table: Some(vec![0; 8]) };
        let mut bytes = BoxBuf::new();
        assert!(entry.write(&mut bytes, true).is_err(), "the writer still refuses malformed tables");

        let mut writer = Mp4Writer::new(Cursor::new(Vec::new()), WriterOptions::new(Brand::Mov)).expect("writer");
        let track = writer.add_track(TrackConfig::new(SampleEntry::cinepak(4, 4), 100)).expect("track");
        writer.write_sample(track, WriteSample { data: &[0], duration: 1, composition_offset: 0, is_sync: true }).expect("sample");
        let mut mov = writer.finish().expect("finish").into_inner();
        let cvid = mov.windows(4).position(|window| window == b"cvid").expect("Cinepak sample entry");
        mov[cvid + 80..cvid + 82].copy_from_slice(&0i16.to_be_bytes());
        let file = open(mov.as_slice()).expect("MOV with bare ctab id 0");
        assert_eq!(file.tracks[0].codec_params().codec, CodecId::Cinepak);
        assert!(file.tracks[0].codec_params().palette.is_none());
    }

    fn roundtrip(e: &SampleEntry, qt: bool, handler: &[u8; 4]) -> SampleEntry {
        let mut b = BoxBuf::new();
        e.write(&mut b, qt).unwrap();
        read_entry(&b.buf, handler, qt)
    }

    /// The sample entry box at the start of `bytes`, parsed under a `handler` track.
    fn read_entry(bytes: &[u8], handler: &[u8; 4], qt: bool) -> SampleEntry {
        let bx = crate::isobmff::bytes::boxes(bytes).next().unwrap().unwrap();
        parse_sample_entry(bx.kind, bx.payload, FourCc(*handler), qt).unwrap()
    }

    #[test]
    fn opus_entry_preserves_pre_skip_gain_and_channel_mapping_for_the_decoder() {
        // Generate an Opus sample entry directly from Opus in ISOBMFF sections 4.3.1-2,
        // independent of the muxer. Family 1, three channels (left, centre, right).
        let mut b = BoxBuf::new();
        let entry = b.start(b"Opus");
        b.zeros(6);
        b.u16(1); // data reference
        b.zeros(8);
        b.u16(3);
        b.u16(16);
        b.zeros(4);
        b.u32(48_000 << 16);
        // Big-endian pre-skip 312, original rate 44100, gain -256, two streams, one coupled.
        b.leaf(b"dOps", &[0, 3, 0x01, 0x38, 0, 0, 0xac, 0x44, 0xff, 0, 1, 2, 1, 0, 2, 1]);
        b.end(entry);

        let parsed = read_entry(&b.buf, b"soun", false);
        let CodecConfig::Opus(ref config) = parsed.codec else { panic!("expected an Opus entry") };
        assert_eq!(config.pre_skip, 312);
        // RFC 7845 section 5.1 uses little-endian fields followed by the mapping table.
        let mut expected = b"OpusHead".to_vec();
        expected.extend([1, 3]);
        expected.extend(312u16.to_le_bytes());
        expected.extend(44_100u32.to_le_bytes());
        expected.extend((-256i16).to_le_bytes());
        expected.extend([1, 2, 1, 0, 2, 1]);
        assert_eq!(parsed.codec.extradata(), expected);
    }

    fn avc_config() -> AvcConfig {
        AvcConfig::new(vec![vec![0x67, 0x64, 0x00, 0x1F, 0xAC]], vec![vec![0x68, 0xEB]], 4)
    }

    fn hevc_config() -> HevcConfig {
        HevcConfig {
            general_profile_idc: 1,
            general_profile_compatibility_flags: 0x6000_0000,
            general_constraint_indicator_flags: 0x9000_0000_0000,
            general_level_idc: 93,
            chroma_format_idc: 1,
            bit_depth_luma: 8,
            bit_depth_chroma: 8,
            length_size: 4,
            num_temporal_layers: 1,
            temporal_id_nested: true,
            arrays: vec![
                HevcNalArray { completeness: true, nal_type: 32, nalus: vec![vec![0x40, 1]] },
                HevcNalArray { completeness: true, nal_type: 33, nalus: vec![vec![0x42, 1, 2]] },
                HevcNalArray { completeness: true, nal_type: 34, nalus: vec![vec![0x44, 1]] },
            ],
            ..Default::default()
        }
    }

    fn av1_config() -> Av1Config {
        Av1Config { seq_profile: 1, seq_level_idx_0: 8, high_bitdepth: true, config_obus: vec![1, 2], ..Default::default() }
    }

    /// A visual sample entry of type `format` (64×64, no compressor name, depth 24) with `children`
    /// after its fixed fields, laid out field by field as the writer lays them out.
    fn visual_entry(format: &[u8; 4], children: &[(&[u8; 4], &[u8])]) -> Vec<u8> {
        let mut b = BoxBuf::new();
        let m = b.start(format);
        b.zeros(6);
        b.u16(1); // data_reference_index
        b.zeros(16); // version, revision, vendor, temporal and spatial quality
        b.u16(64);
        b.u16(64);
        b.u32(0x0048_0000);
        b.u32(0x0048_0000);
        b.u32(0);
        b.u16(1); // frame count
        b.zeros(32); // compressor name
        b.u16(24);
        b.i16(-1);
        for (kind, payload) in children {
            b.leaf(kind, payload);
        }
        b.end(m);
        b.buf
    }

    /// The types of the child boxes of the visual sample entry at the start of `entry`, in order.
    fn child_kinds(entry: &[u8]) -> Vec<FourCc> {
        // 8-byte box header, then the 78 bytes of fixed visual sample entry fields.
        crate::isobmff::bytes::boxes(&entry[86..]).map(|c| c.unwrap().kind).collect()
    }

    /// A 24-byte Dolby Vision record: `head` (version, profile/level/flags, compatibility ID in
    /// the top 4 bits of byte 4), then zeros.
    fn dv_record(head: [u8; 5]) -> Vec<u8> {
        let mut r = head.to_vec();
        r.resize(24, 0);
        r
    }

    /// `colr` `nclx`: BT.2020, HLG, BT.2020 non-constant luminance, limited range.
    const HLG_NCLX: &[u8] = b"nclx\0\x09\0\x12\0\x09\0";

    /// Entry type, codec configuration box type, its payload, and the configuration it reads as.
    type EntryCodec = (&'static [u8; 4], &'static [u8; 4], Vec<u8>, CodecConfig);

    /// The base layer's codec configuration box for each Dolby Vision entry type.
    fn base_codecs() -> Vec<EntryCodec> {
        let (avc, hevc, av1) = (avc_config(), hevc_config(), av1_config());
        let avc_case = |f| (f, b"avcC", avc.to_bytes(), CodecConfig::Avc(avc.clone()));
        let hevc_case = |f| (f, b"hvcC", hevc.to_bytes(), CodecConfig::Hevc(hevc.clone()));
        vec![
            hevc_case(b"dvh1"),
            hevc_case(b"dvhe"),
            avc_case(b"dva1"),
            avc_case(b"dvav"),
            (b"dav1", b"av1C", av1.to_bytes(), CodecConfig::Av1(av1.clone())),
        ]
    }

    /// Dolby Vision entries carry their base layer's codec configuration: `dvh1` and `dvhe` read
    /// their `hvcC` as HEVC, `dva1` and `dvav` their `avcC` as H.264, `dav1` its `av1C` as AV1.
    /// The entry keeps its own type, whatever the track's handler says.
    #[test]
    fn dolby_vision_entries_read_their_base_codec() {
        for (format, kind, payload, want) in base_codecs() {
            for handler in [b"vide", b"\0\0\0\0"] {
                let e = read_entry(&visual_entry(format, &[(kind, &payload)]), handler, false);
                let ctx = format!("{} under {handler:?}", FourCc(*format));
                assert_eq!(e.format, *format, "{ctx}");
                assert_eq!(e.codec, want, "{ctx}");
                assert_ne!(e.codec.codec_id(), CodecId::Unknown, "{ctx}");
                assert_eq!(e.video.map(|v| (v.width, v.height)), Some((64, 64)), "{ctx}");
            }
        }
    }

    /// A `dvcC`, `dvvC` or `dvwC` box is read under any video entry, plain or Dolby Vision, and
    /// says whether the base layer displays without the Dolby Vision metadata.
    #[test]
    fn dolby_vision_configurations_are_read_under_any_video_entry() {
        let hevc = hevc_config().to_bytes();
        // (entry, configuration box, record head, profile, level, compatibility ID, base layer displayable)
        let cases = [
            (b"hvc1", b"dvvC", [1, 0, 0x10, 0x0D, 0x10], 8, 1, 1, true),
            (b"hvc1", b"dvvC", [1, 0, 0x10, 0x25, 0x40], 8, 4, 4, true),
            (b"hev1", b"dvvC", [1, 0, 0x10, 0x25, 0x40], 8, 4, 4, true),
            (b"dvh1", b"dvvC", [1, 0, 0x10, 0x25, 0x40], 8, 4, 4, true),
            (b"dvhe", b"dvvC", [1, 0, 0x10, 0x0D, 0x10], 8, 1, 1, true),
            (b"dvh1", b"dvcC", [1, 0, 0x0A, 0x25, 0x00], 5, 4, 0, false),
            (b"dvhe", b"dvcC", [1, 0, 0x0A, 0x25, 0x00], 5, 4, 0, false),
            (b"dvh1", b"dvwC", [1, 0, 0x28, 0x25, 0x40], 20, 4, 4, true),
            (b"dvhe", b"dvcC", [1, 0, 0x0E, 0x37, 0x60], 7, 6, 6, true),
        ];
        for (format, dv_box, head, profile, level, compat, compatible) in cases {
            let record = dv_record(head);
            let e = read_entry(&visual_entry(format, &[(b"hvcC", &hevc), (dv_box, &record), (b"colr", HLG_NCLX)]), b"vide", false);
            let ctx = format!("{} + {}", FourCc(*format), FourCc(*dv_box));
            assert_eq!(e.codec, CodecConfig::Hevc(hevc_config()), "{ctx}");
            let v = e.video.unwrap();
            assert_eq!(v.color, Some(ColorInfo::Nclx { primaries: 9, transfer: 18, matrix: 9, full_range: false }), "{ctx}");
            let dv = v.dolby_vision.unwrap();
            assert_eq!((dv.box_kind(), dv.record()), (FourCc(*dv_box), &record[..]), "{ctx}");
            assert_eq!((dv.version_major(), dv.version_minor()), (1, 0), "{ctx}");
            assert_eq!((dv.profile(), dv.level(), dv.bl_signal_compatibility_id()), (profile, level, compat), "{ctx}");
            assert_eq!((dv.rpu_present(), dv.el_present(), dv.bl_present()), (true, profile == 7, true), "{ctx}");
            assert_eq!(dv.base_layer_compatible(), compatible, "{ctx}");
        }
        // Profile 9 (H.264) and profile 10 (AV1) under their own entry types.
        for (format, kind, payload, _) in base_codecs().into_iter().filter(|c| c.1 != b"hvcC") {
            let (dv_box, head, profile) =
                if kind == b"avcC" { (b"dvcC", [1, 0, 0x12, 0x25, 0x20], 9) } else { (b"dvvC", [1, 0, 0x14, 0x25, 0x10], 10) };
            let e = read_entry(&visual_entry(format, &[(kind, &payload), (dv_box, &dv_record(head))]), b"vide", false);
            let dv = e.video.unwrap().dolby_vision.unwrap();
            assert_eq!((dv.profile(), dv.level(), dv.base_layer_compatible()), (profile, 4, true), "{}", FourCc(*format));
        }
        // An entry without a configuration box has none.
        let plain = read_entry(&visual_entry(b"hvc1", &[(b"hvcC", &hevc), (b"colr", HLG_NCLX)]), b"vide", false);
        assert_eq!(plain.video.unwrap().dolby_vision, None);
    }

    /// Read → write → read keeps the entry's type, the configuration box's type, the record byte for
    /// byte (bits after the compatibility ID included) and the order of the children: the whole
    /// entry comes back identical.
    #[test]
    fn dolby_vision_entries_round_trip_byte_for_byte() {
        let mut unknown_bits = vec![1, 0, 0x10, 0x25, 0x4F];
        unknown_bits.extend((0..19).map(|i| 0xA0 | i));
        let records = [
            (b"dvvC", dv_record([1, 0, 0x10, 0x25, 0x40])),
            (b"dvcC", dv_record([1, 0, 0x0A, 0x25, 0x00])),
            (b"dvvC", unknown_bits),
            (b"dvwC", vec![2, 3, 0x28, 0x25, 0x4C, 0xFF]),
        ];
        let mut entries = base_codecs();
        entries.push((b"hvc1", b"hvcC", hevc_config().to_bytes(), CodecConfig::Hevc(hevc_config())));
        for (format, kind, payload, _) in entries {
            for (dv_box, record) in &records {
                let bytes = visual_entry(format, &[(kind, &payload), (dv_box, record), (b"colr", HLG_NCLX)]);
                for qt in [false, true] {
                    let e = read_entry(&bytes, b"vide", qt);
                    assert_eq!(e.video.as_ref().and_then(|v| v.dolby_vision.as_ref()).map(|d| d.record()), Some(&record[..]));
                    let mut out = BoxBuf::new();
                    e.write(&mut out, qt).unwrap();
                    assert_eq!(out.buf, bytes, "{} + {} (qt {qt})", FourCc(*format), FourCc(**dv_box));
                    assert_eq!(read_entry(&out.buf, b"vide", qt), e);
                }
            }
        }
    }

    /// The configuration box goes right after the codec configuration, before the descriptive
    /// boxes, where an iPhone recording has it.
    #[test]
    fn dolby_vision_box_follows_the_codec_configuration() {
        let mut e = SampleEntry::hevc(hevc_config(), 64, 64);
        let v = e.video.as_mut().unwrap();
        v.dolby_vision = DolbyVisionConfig::new(8, 4, true, false, true, 4).ok();
        v.gamma = Some(0x0002_0000);
        v.field_info = Some(FieldInfo { fields: 1, detail: 0 });
        v.color = Some(ColorInfo::Nclx { primaries: 9, transfer: 18, matrix: 9, full_range: false });
        v.pixel_aspect = Some((1, 1));
        let mut b = BoxBuf::new();
        e.write(&mut b, true).unwrap();
        assert_eq!(child_kinds(&b.buf), [*b"hvcC", *b"dvvC", *b"gama", *b"fiel", *b"colr", *b"pasp"].map(FourCc));
        assert_eq!(roundtrip(&e, true, b"vide"), e);
    }

    /// An entry built for a new encode claims no Dolby Vision configuration, and writes none.
    #[test]
    fn new_entries_have_no_dolby_vision_configuration() {
        for e in [SampleEntry::hevc(hevc_config(), 64, 64), SampleEntry::avc(avc_config(), 64, 64), SampleEntry::av1(av1_config(), 64, 64)] {
            assert_eq!(e.video.as_ref().unwrap().dolby_vision, None);
            let mut b = BoxBuf::new();
            e.write(&mut b, false).unwrap();
            assert!(!child_kinds(&b.buf).iter().any(|k| DolbyVisionConfig::BOX_KINDS.contains(k)), "{:?}", e.format);
        }
    }

    /// A truncated, oversized, unknown or repeated configuration box reads as no configuration.
    /// The entry is otherwise read as it would be without it; nothing fails or panics.
    #[test]
    fn malformed_or_duplicate_dolby_vision_boxes_read_as_none() {
        let hevc = hevc_config().to_bytes();
        let good = dv_record([1, 0, 0x10, 0x25, 0x40]);
        let read = |dv: &[(&[u8; 4], &[u8])]| {
            let mut children: Vec<(&[u8; 4], &[u8])> = vec![(b"hvcC", &hevc)];
            children.extend_from_slice(dv);
            children.push((b"colr", HLG_NCLX));
            let e = read_entry(&visual_entry(b"dvh1", &children), b"vide", false);
            assert_eq!(e.codec, CodecConfig::Hevc(hevc_config()));
            let v = e.video.unwrap();
            assert!(v.color.is_some());
            v.dolby_vision
        };
        assert!(read(&[(b"dvvC", &good)]).is_some());
        assert!(read(&[(b"dvvC", &good[..5])]).is_some(), "5 bytes hold every field read");
        for len in [0, 1, 4, 25, 64] {
            let record: Vec<u8> = good.iter().copied().chain(std::iter::repeat(0)).take(len).collect();
            assert_eq!(read(&[(b"dvvC", &record)]), None, "{len}-byte record");
        }
        assert_eq!(read(&[(b"dvxC", &good)]), None);
        assert_eq!(read(&[(b"dvvC", &good), (b"dvvC", &good)]), None);
        assert_eq!(read(&[(b"dvcC", &good), (b"dvvC", &good)]), None);
        assert_eq!(read(&[(b"dvvC", &good[..4]), (b"dvvC", &good)]), None);
        assert_eq!(read(&[(b"dvvC", &good), (b"dvvC", &good[..4])]), None);
        assert_eq!(read(&[(b"dvvC", &good), (b"dvvC", &good), (b"dvwC", &good)]), None);

        // A configuration box whose size runs past the end of the entry ends the child boxes; the
        // ones before it are kept.
        let mut bytes = visual_entry(b"dvh1", &[(b"hvcC", &hevc), (b"colr", HLG_NCLX), (b"dvvC", &good)]);
        let at = bytes.len() - good.len() - 8;
        bytes[at..at + 4].copy_from_slice(&1000u32.to_be_bytes());
        let e = read_entry(&bytes, b"vide", false);
        assert_eq!(e.codec, CodecConfig::Hevc(hevc_config()));
        let v = e.video.unwrap();
        assert!(v.color.is_some());
        assert_eq!(v.dolby_vision, None);

        // A `logs` box is not a second configuration box, nor the reverse: in either order, both
        // are read.
        let logs: (&[u8; 4], &[u8]) = (b"logs", b"vendor.curve");
        for children in [[(b"hvcC", &hevc[..]), logs, (b"dvvC", &good)], [(b"hvcC", &hevc[..]), (b"dvvC", &good), logs]] {
            let v = read_entry(&visual_entry(b"dvh1", &children), b"vide", true).video.unwrap();
            assert_eq!(v.log_transfer_function.as_deref(), Some("vendor.curve"));
            assert_eq!(v.dolby_vision.map(|d| d.profile()), Some(8));
        }
    }

    /// A QuickTime `logs` box keeps its identifier whatever curve it names; the reader does not
    /// guess what an unknown one means.
    #[test]
    fn log_transfer_function_roundtrip() {
        for id in ["com.apple.rec2020.apple-log", "com.apple.rec2020.apple-log2", "another.vendor.unknown-curve"] {
            let mut e = SampleEntry::prores(FourCc(*b"apch"), 64, 64);
            e.video.as_mut().unwrap().log_transfer_function = Some(id.into());
            let back = roundtrip(&e, true, b"vide");
            assert_eq!(back.video.as_ref().unwrap().log_transfer_function.as_deref(), Some(id));
            assert_eq!(back, e);
        }
        // Apple Log is a 35-byte box: the 27 identifier bytes with no terminator.
        let mut e = SampleEntry::prores(FourCc(*b"apch"), 64, 64);
        e.video.as_mut().unwrap().log_transfer_function = Some("com.apple.rec2020.apple-log".into());
        let mut b = BoxBuf::new();
        e.write(&mut b, true).unwrap();
        let logs = [&35u32.to_be_bytes()[..], b"logscom.apple.rec2020.apple-log"].concat();
        assert!(b.buf.windows(logs.len()).any(|w| w == logs));
    }

    /// The writer refuses an identifier the reader would not accept; it is never truncated.
    #[test]
    fn invalid_log_transfer_functions_are_not_written() {
        for id in [String::new(), "a".repeat(256), "com.apple.rec2020.apple-log\0".into()] {
            let mut e = SampleEntry::prores(FourCc(*b"apch"), 64, 64);
            e.video.as_mut().unwrap().log_transfer_function = Some(id);
            assert!(e.write(&mut BoxBuf::new(), true).is_err());
        }
        let mut e = SampleEntry::prores(FourCc(*b"apch"), 64, 64);
        e.video.as_mut().unwrap().log_transfer_function = Some("a".repeat(255));
        assert!(e.write(&mut BoxBuf::new(), true).is_ok());
    }

    /// An `mp4a` sample entry (stereo, 48 kHz, 16-bit) whose `esds` names object type `oti` and
    /// holds `dsi` as its decoder-specific info.
    fn mp4a_entry(oti: u8, dsi: &[u8]) -> Vec<u8> {
        let mut b = BoxBuf::new();
        let m = b.start(b"mp4a");
        b.zeros(6);
        b.u16(1); // data_reference_index
        b.zeros(8); // version, revision, vendor
        b.u16(2);
        b.u16(16);
        b.zeros(4); // compression ID, packet size
        b.u32(48_000 << 16);
        b.leaf(b"esds", &write::esds_payload(oti, dsi, 0, 0, 0));
        b.end(m);
        b.buf
    }

    /// Identification, comment and setup headers; the setup header is longer than one 255-byte
    /// step of a Xiph size run.
    fn vorbis_headers() -> Vec<Vec<u8>> {
        vec![[b"\x01vorbis".as_slice(), &[0; 23]].concat(), b"\x03vorbis comment".to_vec(), [b"\x05vorbis".as_slice(), &[0x55; 600]].concat()]
    }

    /// The `esds` object type names the codec: MPEG-4 audio and the MPEG-2 AAC profiles are AAC
    /// with the decoder-specific info, if any, as their AudioSpecificConfig, MPEG-1/2 audio is MPEG
    /// audio, and the type ffmpeg writes Vorbis under is Vorbis, its three headers Xiph-laced again
    /// as `extradata`. Any other type is unknown, and written back as it was read, unless its
    /// decoder-specific info is an AAC AudioSpecificConfig.
    #[test]
    fn esds_object_types_name_their_codec() {
        let asc = [0x11, 0x90];
        for oti in [0x40, 0x66, 0x67, 0x68] {
            for dsi in [&asc[..], &[]] {
                let e = read_entry(&mp4a_entry(oti, dsi), b"soun", false);
                let CodecConfig::Aac(a) = &e.codec else { panic!("{oti:#x}: {:?}", e.codec) };
                assert_eq!((&a.asc[..], e.codec.codec_id(), e.codec.extradata()), (dsi, CodecId::Aac, dsi.to_vec()), "{oti:#x}");
            }
        }
        for oti in [0x69, 0x6B] {
            assert_eq!(read_entry(&mp4a_entry(oti, &[]), b"soun", false).codec, CodecConfig::Mp3, "{oti:#x}");
        }
        let headers = vorbis_headers();
        let laced = crate::xiph_lace(&headers).unwrap();
        let e = read_entry(&mp4a_entry(0xDD, &laced), b"soun", false);
        assert_eq!(e.codec, CodecConfig::Vorbis { headers });
        assert_eq!((e.codec.codec_id(), e.codec.extradata()), (CodecId::Vorbis, laced.clone()));
        // The types of AC-3, DTS (which ffmpeg writes with no decoder-specific info) and QCELP, the
        // forbidden type and "none specified". Neither the Vorbis headers nor an object type of 0
        // or a sampling frequency index of 13 is an AAC AudioSpecificConfig.
        for oti in [0xA5, 0xA9, 0xE1, 0x00, 0xFF] {
            for dsi in [&[][..], &laced, &[0x01, 0x90], &[0x16, 0x90]] {
                let bytes = mp4a_entry(oti, dsi);
                let e = read_entry(&bytes, b"soun", false);
                assert!(matches!(&e.codec, CodecConfig::Unknown { fourcc, .. } if *fourcc == b"mp4a"), "{oti:#x}: {:?}", e.codec);
                assert_eq!(e.codec.codec_id(), CodecId::Unknown, "{oti:#x}");
                let mut out = BoxBuf::new();
                e.write(&mut out, false).unwrap();
                assert_eq!(out.buf, bytes, "{oti:#x} written back");
            }
            // ffmpeg plays an `mp4a` entry of a type it does not know as AAC.
            let e = read_entry(&mp4a_entry(oti, &asc), b"soun", false);
            assert!(matches!(&e.codec, CodecConfig::Aac(a) if a.asc == asc), "{oti:#x}: {:?}", e.codec);
        }
    }

    /// Vorbis decoder-specific info that is not three Xiph-laced packets reads as Vorbis without
    /// headers, so a decoder reports the missing headers rather than an AAC configuration error.
    #[test]
    fn vorbis_without_three_laced_headers_has_none() {
        let headers = vorbis_headers();
        let laced = crate::xiph_lace(&headers).unwrap();
        let two = crate::xiph_lace(&headers[..2]).unwrap();
        let four = crate::xiph_lace(&[headers.clone(), vec![vec![9]]].concat()).unwrap();
        for dsi in [&[][..], &laced[..3], &two, &four] {
            let e = read_entry(&mp4a_entry(0xDD, dsi), b"soun", false);
            assert_eq!(e.codec, CodecConfig::Vorbis { headers: Vec::new() }, "{} bytes", dsi.len());
            assert_eq!((e.codec.codec_id(), e.codec.extradata()), (CodecId::Vorbis, Vec::new()));
        }
    }

    /// An empty, oversized, non-UTF-8 or NUL-holding `logs` box, or two of them, reads as unknown.
    #[test]
    fn malformed_or_duplicate_logs_boxes_read_as_unknown() {
        let read = |children: &[&[u8]]| {
            let mut b = BoxBuf::new();
            SampleEntry::prores(FourCc(*b"apch"), 64, 64).write(&mut b, true).unwrap();
            for payload in children {
                b.leaf(b"logs", payload);
            }
            let len = (b.buf.len() as u32).to_be_bytes();
            b.buf[..4].copy_from_slice(&len);
            let bx = crate::isobmff::bytes::boxes(&b.buf).next().unwrap().unwrap();
            parse_sample_entry(bx.kind, bx.payload, FourCc(*b"vide"), true).unwrap().video.unwrap().log_transfer_function
        };
        assert_eq!(read(&[b"vendor.curve"]).as_deref(), Some("vendor.curve"));
        assert_eq!(read(&[b""]), None);
        assert_eq!(read(&[&[b'a'; 256]]), None);
        assert_eq!(read(&[b"bad\xFFutf8"]), None);
        assert_eq!(read(&[b"nul\0inside"]), None);
        assert_eq!(read(&[b"vendor.curve", b"vendor.curve"]), None);
        assert_eq!(read(&[b"vendor.curve", b""]), None);
    }

    /// An `st3d` payload: the FullBox header (`version`, `flags`) and the `stereo_mode` byte.
    fn st3d(version: u8, flags: [u8; 3], stereo_mode: u8) -> Vec<u8> {
        vec![version, flags[0], flags[1], flags[2], stereo_mode]
    }

    /// An `avc1` entry with the given `st3d` payloads between its `avcC` and a `pasp`, where the
    /// Spherical Video V2 RFC places the box, as read.
    fn read_avc_with_st3d(st3d_payloads: &[&[u8]]) -> SampleEntry {
        let avc = avc_config().to_bytes();
        let mut children: Vec<(&[u8; 4], &[u8])> = vec![(b"avcC", &avc)];
        children.extend(st3d_payloads.iter().map(|p| (b"st3d", *p)));
        children.push((b"pasp", &[0, 0, 0, 1, 0, 0, 0, 1]));
        read_entry(&visual_entry(b"avc1", &children), b"vide", false)
    }

    /// The stereo mode the `st3d` payloads give; the rest of the entry is read either way.
    fn stereo_mode_of(st3d_payloads: &[&[u8]]) -> Option<u8> {
        let e = read_avc_with_st3d(st3d_payloads);
        assert_eq!(e.codec, CodecConfig::Avc(avc_config()));
        let v = e.video.unwrap();
        assert_eq!(v.pixel_aspect, Some((1, 1)));
        v.stereo_mode
    }

    /// The Spherical Video V2 RFC defines `stereo_mode` 0 (monoscopic), 1 (top-bottom), 2
    /// (left-right), 3 (stereo-custom) and 4 (right-left), and reserves the rest: every value is
    /// kept as the box holds it, and the box changes nothing else in the entry.
    #[test]
    fn st3d_stereo_mode_is_kept_as_read() {
        let without = read_avc_with_st3d(&[]);
        assert_eq!(without.video.as_ref().unwrap().stereo_mode, None);
        for mode in 0..=u8::MAX {
            let mut e = read_avc_with_st3d(&[&st3d(0, [0; 3], mode)]);
            assert_eq!(e.video.as_mut().unwrap().stereo_mode.take(), Some(mode));
            assert_eq!(e, without, "st3d {mode}");
        }
    }

    /// ISO/IEC 14496-12 4.2.2: a reader of a FullBox version keeps parsing it whatever its flags,
    /// and skips the bytes it does not recognize at the end of the box.
    #[test]
    fn st3d_flags_and_trailing_bytes_leave_its_stereo_mode_readable() {
        for flags in [[0, 0, 1], [0xFF; 3]] {
            assert_eq!(stereo_mode_of(&[&st3d(0, flags, 4)]), Some(4), "flags {flags:?}");
        }
        let longer = [st3d(0, [0; 3], 1), vec![0xAB; 7]].concat();
        assert_eq!(stereo_mode_of(&[&longer]), Some(1));
    }

    /// An `st3d` box of a version other than 0 (ignored, ISO/IEC 14496-12 4.2.2), one too short to
    /// hold `stereo_mode`, or two of them (the RFC allows zero or one) read as no stereo mode.
    /// The entry is otherwise read as it would be without them; nothing fails or panics.
    #[test]
    fn malformed_or_duplicate_st3d_boxes_read_as_none() {
        let good = st3d(0, [0; 3], 2);
        assert_eq!(stereo_mode_of(&[&good]), Some(2));
        for version in [1, 0xFF] {
            assert_eq!(stereo_mode_of(&[&st3d(version, [0; 3], 2)]), None, "version {version}");
        }
        for len in 0..good.len() {
            assert_eq!(stereo_mode_of(&[&good[..len]]), None, "{len}-byte payload");
        }
        assert_eq!(stereo_mode_of(&[&good, &good]), None);
        assert_eq!(stereo_mode_of(&[&good, &st3d(0, [0; 3], 1)]), None);
        assert_eq!(stereo_mode_of(&[&good[..4], &good]), None);
        assert_eq!(stereo_mode_of(&[&good, &good[..4]]), None);
        assert_eq!(stereo_mode_of(&[&st3d(1, [0; 3], 2), &good]), None);
    }

    /// Read → write → read keeps `st3d` byte for byte, as a version 0, flags 0 box after the codec
    /// configuration and before the optional boxes, where the RFC places it; with a Dolby Vision
    /// configuration it follows that box.
    #[test]
    fn st3d_round_trips_before_the_descriptive_boxes() {
        let avc = avc_config().to_bytes();
        for mode in [0, 1, 2, 3, 4, 0xFF] {
            let payload = st3d(0, [0; 3], mode);
            let bytes = visual_entry(b"avc1", &[(b"avcC", &avc), (b"st3d", &payload), (b"pasp", &[0, 0, 0, 1, 0, 0, 0, 1])]);
            for qt in [false, true] {
                let mut out = BoxBuf::new();
                read_entry(&bytes, b"vide", qt).write(&mut out, qt).unwrap();
                assert_eq!(out.buf, bytes, "st3d {mode} (qt {qt})");
            }
        }
        let mut e = SampleEntry::hevc(hevc_config(), 64, 64);
        let v = e.video.as_mut().unwrap();
        v.stereo_mode = Some(4);
        v.dolby_vision = DolbyVisionConfig::new(8, 4, true, false, true, 4).ok();
        v.gamma = Some(0x0002_0000);
        v.color = Some(ColorInfo::Nclx { primaries: 9, transfer: 18, matrix: 9, full_range: false });
        v.pixel_aspect = Some((1, 1));
        let mut b = BoxBuf::new();
        e.write(&mut b, false).unwrap();
        assert_eq!(child_kinds(&b.buf), [*b"hvcC", *b"dvvC", *b"st3d", *b"gama", *b"colr", *b"pasp"].map(FourCc));
        assert_eq!(roundtrip(&e, false, b"vide"), e);
    }
}
