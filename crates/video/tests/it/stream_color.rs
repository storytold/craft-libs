//! `craft_video::stream_color` against the decoders: the colour it reads without decoding is the
//! one the decoded picture is tagged with. The streams are encoded here; no media files.

use craft_media::bitstream::{BitReader, BitWriter, escape_rbsp, length_prefixed_nals, unescape_rbsp};
use craft_media::isobmff::{AvcConfig, HevcConfig};
use craft_media::{CodecId, CodecParams};
use craft_video::TrackDecoder;
use craft_video::frame::ColorTags;
use craft_video::stream_color::{from_configuration, from_picture};

const HLG: ColorTags = ColorTags { primaries: 9, transfer: 18, matrix: 9, full_range: false };
const PQ_FULL: ColorTags = ColorTags { primaries: 9, transfer: 16, matrix: 9, full_range: true };
const BT709: ColorTags = ColorTags { primaries: 1, transfer: 1, matrix: 1, full_range: false };

const NAL_CODECS: [CodecId; 2] = [CodecId::H264, CodecId::Hevc];

/// Pictures of one H.264 or HEVC stream, and the parameter sets they decode with.
struct Encoded {
    codec: CodecId,
    /// The `avcC` or `hvcC` record with the parameter sets, for 4-byte NAL lengths, and one that
    /// holds none, for 2-byte ones.
    record: Vec<u8>,
    bare_record: Vec<u8>,
    /// The parameter sets as NAL units, the SPS and then the PPS last.
    sets: Vec<Vec<u8>>,
    /// The NAL units of an intra picture, and of one predicted from it.
    pictures: [Vec<Vec<u8>>; 2],
}

/// Encodes two pictures whose parameter sets state `color`.
fn encode(codec: CodecId, color: ColorTags) -> Encoded {
    let (y, uv) = (vec![500u16; 64 * 48], vec![512u16; 32 * 24]);
    let units = |sample: &[u8]| length_prefixed_nals(sample, 4).unwrap().into_iter().map(<[u8]>::to_vec).collect::<Vec<_>>();
    let (record, bare_record, sets, mut packets) = match codec {
        CodecId::H264 => {
            use craft_video::h264::{ColorConfig, Encoder, EncoderConfig, PacketFormat, Profile, YuvFrame16};
            let mut config = EncoderConfig::new(64, 48, 30, 1);
            (config.profile, config.bit_depth, config.bframes, config.threads) = (Profile::High10, 10, 0, 1);
            config.format = PacketFormat::LengthPrefixed;
            config.color = ColorConfig { primaries: color.primaries, transfer: color.transfer, matrix: color.matrix, full_range: color.full_range };
            let mut encoder = Encoder::new(config).unwrap();
            let frame = YuvFrame16 { y: &y, u: &uv, v: &uv, y_stride: 64, uv_stride: 32 };
            let mut packets: Vec<_> = (0..2).flat_map(|pts| encoder.encode16(&frame, pts).unwrap()).collect();
            packets.extend(encoder.flush());
            let mut bare = AvcConfig::parse(&encoder.avcc()).unwrap();
            bare.length_size = 2;
            let sets = [std::mem::take(&mut bare.sps), std::mem::take(&mut bare.pps)].concat();
            (encoder.avcc(), bare.to_bytes(), sets, packets.into_iter().map(|p| units(&p.data)).collect::<Vec<_>>())
        }
        CodecId::Hevc => {
            use craft_video::hevc::{Encoder, EncoderConfig, Frame, Profile};
            let mut config = EncoderConfig::new(64, 48, 30, 1);
            (config.profile, config.full_range) = (Profile::Main10, color.full_range);
            (config.colour_primaries, config.transfer_characteristics, config.matrix_coeffs) = (color.primaries, color.transfer, color.matrix);
            let mut encoder = Encoder::new(config).unwrap();
            let frame = Frame { y: &y, u: &uv, v: &uv, y_stride: 64, uv_stride: 32 };
            let packets = (0..2).map(|_| units(&encoder.encode(&frame).unwrap().data)).collect();
            let mut bare = HevcConfig::parse(&encoder.hvcc()).unwrap();
            bare.length_size = 2;
            bare.arrays.clear();
            (encoder.hvcc(), bare.to_bytes(), encoder.parameter_sets().to_vec(), packets)
        }
        other => panic!("no encoder here for {other:?}"),
    };
    let predicted = packets.remove(1);
    Encoded { codec, record, bare_record, sets, pictures: [packets.remove(0), predicted] }
}

/// A sample whose NAL units are each behind their length in `size` bytes.
fn prefixed<U: AsRef<[u8]>>(units: &[U], size: usize) -> Vec<u8> {
    let length = |unit: &[u8]| (unit.len() as u32).to_be_bytes()[4 - size..].to_vec();
    units.iter().map(AsRef::as_ref).flat_map(|unit| [length(unit), unit.to_vec()].concat()).collect()
}

fn annex_b<U: AsRef<[u8]>>(units: &[U]) -> Vec<u8> {
    units.iter().flat_map(|unit| [&[0, 0, 0, 1], unit.as_ref()].concat()).collect()
}

fn params(codec: CodecId, configuration: &[u8]) -> CodecParams {
    CodecParams::new(codec).with_extradata(configuration)
}

/// The colour a decoder of the track tags the last picture of `run` with.
fn decoded(params: &CodecParams, run: &[Vec<u8>]) -> ColorTags {
    let (refused, colors) = decode(params, run);
    assert_eq!((refused, colors.len()), (vec![], run.len()));
    *colors.last().unwrap()
}

/// The samples of `run` that a decoder of the track refuses, and the colours of the pictures it gives.
fn decode(params: &CodecParams, run: &[Vec<u8>]) -> (Vec<usize>, Vec<ColorTags>) {
    let mut decoder = TrackDecoder::new(params).unwrap();
    let (mut refused, mut frames) = (Vec::new(), Vec::new());
    for (at, sample) in run.iter().enumerate() {
        match decoder.decode(sample, at as i64) {
            Ok(decoded) => frames.extend(decoded),
            Err(_) => refused.push(at),
        }
    }
    frames.extend(decoder.flush().unwrap());
    (refused, frames.iter().map(|frame| frame.color).collect())
}

/// A track has its parameter sets in its record, in its samples below a record that holds none (as
/// `avc3` and `hev1` can), in an MPEG-TS stream's samples with no configuration at all, or in an AVI
/// stream header as Annex B. Only a configuration that holds them states a colour, and the picture
/// states the colour it is decoded with wherever they are.
#[test]
fn the_colour_read_is_the_one_the_picture_is_decoded_with() {
    for color in [HLG, PQ_FULL, ColorTags::UNSPECIFIED] {
        for codec in NAL_CODECS {
            let e = encode(codec, color);
            let [intra, _] = &e.pictures;
            let in_band = [e.sets.as_slice(), intra].concat();
            for (place, configuration, sample, configured) in [
                ("the record", e.record.clone(), prefixed(intra, 4), true),
                ("the sample, below a record", e.bare_record.clone(), prefixed(&in_band, 2), false),
                ("an Annex B sample", Vec::new(), annex_b(&in_band), false),
                ("an Annex B configuration", annex_b(&e.sets), annex_b(intra), true),
            ] {
                let (params, run) = (params(codec, &configuration), [sample]);
                let name = format!("{codec:?} with its parameter sets in {place}, stating {color:?}");
                assert_eq!(decoded(&params, &run), color, "{name}: decoded");
                assert_eq!(from_configuration(&params), configured.then_some(color), "{name}: the configuration");
                assert_eq!(from_picture(&params, &run), Some(color), "{name}: the picture");
            }
        }
        let (av1c, header, [unit, _]) = av1(color);
        let headless = without_header(&unit, &header);
        for (place, configuration, sample, configured) in
            [("av1C", &av1c[..], headless, true), ("the sample, below av1C", &av1c[..4], unit.clone(), false), ("a sample alone", &[], unit, false)]
        {
            let (params, run) = (params(CodecId::Av1, configuration), [sample]);
            let name = format!("AV1 with its sequence header in {place}, stating {color:?}");
            assert_eq!(decoded(&params, &run), color, "{name}: decoded");
            assert_eq!(from_configuration(&params), configured.then_some(color), "{name}: the configuration");
            assert_eq!(from_picture(&params, &run), Some(color), "{name}: the picture");
        }
    }
}

/// An `av1C` record, its sequence header OBU, and the temporal units of a key frame, which hold that
/// too, and of a frame predicted from it, which takes the first of the decoder's slots.
fn av1(color: ColorTags) -> (Vec<u8>, Vec<u8>, [Vec<u8>; 2]) {
    use craft_video::av1::{Encoder, EncoderConfig, Frame};
    let (y, uv) = (vec![500u16; 64 * 48], vec![512u16; 32 * 24]);
    let mut config = EncoderConfig::new(64, 48, 30, 1);
    (config.bit_depth, config.full_range) = (10, color.full_range);
    (config.color_primaries, config.transfer_characteristics, config.matrix_coefficients) = (color.primaries, color.transfer, color.matrix);
    let mut encoder = Encoder::new(config).unwrap();
    let units = [(); 2].map(|()| encoder.encode(&Frame { y: &y, u: &uv, v: &uv, y_stride: 64, uv_stride: 32 }).unwrap().data);
    (encoder.av1c(), encoder.sequence_header_obu(), units)
}

/// The temporal unit `unit` without its sequence header OBU.
fn without_header(unit: &[u8], header: &[u8]) -> Vec<u8> {
    let at = unit.windows(header.len()).position(|w| w == header).unwrap();
    [&unit[..at], &unit[at + header.len()..]].concat()
}

/// A picture that decoding can't start at takes its colour from the parameter sets of the samples
/// before it, and those of a stream that replaced them on the way.
#[test]
fn a_predicted_picture_has_the_colour_of_the_run_it_decodes_in() {
    for codec in NAL_CODECS {
        let [first, second] = [HLG, BT709].map(|color| encode(codec, color));
        let sample = |e: &Encoded, sets: &[Vec<u8>], picture: usize| annex_b(&[sets, &e.pictures[picture]].concat());
        let (params, predicted) = (params(codec, &[]), sample(&first, &[], 1));
        let run = [sample(&first, &first.sets, 0), predicted.clone()];
        assert_eq!((decoded(&params, &run), from_picture(&params, &run)), (HLG, Some(HLG)), "{codec:?}");
        assert_eq!(from_picture(&params, &[predicted]), None, "{codec:?}: alone, it leads to no parameter set");
        let run = [sample(&first, &first.sets, 0), sample(&second, &second.sets, 0), sample(&second, &[], 1)];
        assert_eq!((decoded(&params, &run), from_picture(&params, &run)), (BT709, Some(BT709)), "{codec:?}: a new SPS on the way");
        assert_eq!(from_picture::<Vec<u8>>(&params, &[]), None, "{codec:?}: no picture");
    }
}

/// A decoder takes no unit of a sample whose framing is broken, and none that follows one it refuses. A
/// picture after such a sample keeps the parameter sets from before it.
#[test]
fn an_earlier_sample_counts_as_far_as_the_decoder_takes_it() {
    for codec in NAL_CODECS {
        let [hlg, pq] = [HLG, PQ_FULL].map(|color| encode(codec, color));
        let [.., sps, pps] = pq.sets.as_slice() else { panic!("{codec:?} without an SPS and a PPS") };
        // a set's header and one byte more, which holds a PPS's ids
        let start = |set: &[u8]| set[..if codec == CodecId::Hevc { 3 } else { 2 }].to_vec();
        let invalid = vec![0x80, 1];
        let other = if codec == CodecId::Hevc { start(&pq.sets[0]) } else { vec![0x42, 0x80] };
        let skipped = if codec == CodecId::Hevc { vec![8 << 1, 1, 0] } else { vec![6] };
        let track = params(codec, &hlg.bare_record);
        for (case, units, cut_short, refused, stated) in [
            ("a new SPS", vec![sps.clone()], false, false, PQ_FULL),
            ("a new SPS after an empty unit", vec![Vec::new(), sps.clone()], false, false, PQ_FULL),
            ("a new SPS after an empty SEI, or in HEVC a RASL slice without a PPS id", vec![skipped, sps.clone()], false, false, PQ_FULL),
            ("a new SPS, then a damaged one", vec![sps.clone(), start(sps)], false, true, PQ_FULL),
            ("a new SPS, then a unit that is cut short", vec![sps.clone()], true, true, HLG),
            ("a new SPS after a damaged one", vec![start(sps), sps.clone()], false, true, HLG),
            ("a new SPS after a damaged PPS", vec![start(pps), sps.clone()], false, true, HLG),
            ("a new SPS after a data partition, or in HEVC a damaged VPS", vec![other.clone(), sps.clone()], false, true, HLG),
            ("a new SPS after an invalid header", vec![invalid.clone(), sps.clone()], false, true, HLG),
        ] {
            let mut sample = prefixed(&units, 2);
            if cut_short {
                sample.extend([0, 9, 0x26]);
            }
            let run = [prefixed(&[hlg.sets.as_slice(), &hlg.pictures[0]].concat(), 2), sample, prefixed(&hlg.pictures[1], 2)];
            let expected = (if refused { vec![1] } else { vec![] }, vec![HLG, stated]);
            assert_eq!(decode(&track, &run), expected, "{codec:?}: {case}: decoded");
            assert_eq!(from_picture(&track, &run), Some(stated), "{codec:?}: {case}");
        }
    }
    // AV1 takes a sample as far as it goes, framing and all.
    let [(_, _, [key, predicted]), (_, header, _)] = [HLG, PQ_FULL].map(av1);
    let track = params(CodecId::Av1, &[]);
    for (case, sample, stated) in [
        ("a new sequence header, then an OBU that is cut short", [&header[..], &[(5 << 3) | 2, 9, 0]].concat(), PQ_FULL),
        ("a new sequence header after a damaged one", [&obu(1, &[0]), &header[..]].concat(), HLG),
        ("a new sequence header after an invalid OBU header", [&[0x80 | (2 << 3) | 2, 0], &header[..]].concat(), HLG),
    ] {
        let run = [key.clone(), sample, predicted.clone()];
        assert_eq!(decode(&track, &run), (vec![1], vec![HLG, stated]), "AV1: {case}: decoded");
        assert_eq!(from_picture(&track, &run), Some(stated), "AV1: {case}");
    }
}

/// An AV1 decoder keeps one sequence header, the last, so a frame has the last one before it, whichever
/// sample or configuration that is in.
#[test]
fn an_av1_picture_has_the_last_sequence_header_before_its_frame() {
    let [(_, hlg_header, [hlg, _]), (av1c, bt709_header, [bt709, _])] = [HLG, BT709].map(av1);
    let headless = without_header(&hlg, &hlg_header);
    let track = params(CodecId::Av1, &av1c);
    for (case, run, stated) in [
        ("each sample has one", vec![bt709, hlg.clone()], HLG),
        ("two before the frame", vec![[bt709_header.as_slice(), &hlg].concat()], HLG),
        ("one after the frame", vec![hlg.clone(), [headless.as_slice(), &bt709_header].concat()], HLG),
        ("one after the frame before", vec![[hlg.as_slice(), &bt709_header].concat(), headless.clone()], BT709),
    ] {
        assert_eq!(decoded(&track, &run), stated, "{case}: decoded");
        assert_eq!(from_picture(&track, &run), Some(stated), "{case}");
    }
    let two = params(CodecId::Av1, &[av1c, hlg_header].concat());
    assert_eq!((decoded(&two, &[headless]), from_configuration(&two)), (HLG, Some(HLG)), "two in the configuration");
    assert_eq!(from_picture::<Vec<u8>>(&two, &[]), None, "no picture");
}

fn obu(obu_type: u8, payload: &[u8]) -> Vec<u8> {
    [&[(obu_type << 3) | 2, payload.len() as u8], payload].concat()
}

/// The payload of the first OBU of the type in `unit`, whose OBUs are all short.
fn payload(unit: &[u8], obu_type: u8) -> &[u8] {
    let (payload, rest) = unit[2..].split_at(unit[1].into());
    if unit[0] == (obu_type << 3) | 2 { payload } else { self::payload(rest, obu_type) }
}

/// Only a configuration that a decoder opens the track with states a colour, that of its first SPS or last
/// sequence header.
#[test]
fn a_configuration_that_a_decoder_refuses_states_no_colour() {
    let check = |codec: CodecId, configuration: &[u8], sample: Vec<u8>, stated: Option<ColorTags>, case: &str| {
        let track = params(codec, configuration);
        assert_eq!(TrackDecoder::new(&track).is_ok(), stated.is_some(), "{codec:?}: {case}: opened");
        assert_eq!((from_configuration(&track), from_picture(&track, &[sample])), (stated, stated), "{codec:?}: {case}");
    };
    for (codec, id_at) in [(CodecId::H264, 8 + 24), (CodecId::Hevc, 16 + 104)] {
        let [hlg, pq] = [HLG, PQ_FULL].map(|color| encode(codec, color));
        let [others @ .., sps, pps] = hlg.sets.as_slice() else { panic!("{codec:?} without an SPS and a PPS") };
        let second = with_one_at(&pq.sets[others.len()], id_at);
        let damaged = sps[..3].to_vec();
        for (case, spss, stated) in [
            ("a second SPS", [sps, &second], Some(HLG)),
            ("a damaged SPS first", [&damaged, sps], None),
            ("a damaged SPS last", [sps, &damaged], None),
        ] {
            let spss = spss.map(Clone::clone);
            let sets = [others, &spss, std::slice::from_ref(pps)].concat();
            check(codec, &with_spss(&hlg, spss.to_vec()), prefixed(&hlg.pictures[0], 4), stated, case);
            check(codec, &annex_b(&sets), annex_b(&hlg.pictures[0]), stated, &format!("{case}, as Annex B"));
        }
        let picture = [hlg.sets.as_slice(), &hlg.pictures[0]].concat();
        check(codec, &annex_b(&picture), annex_b(&hlg.pictures[0]), None, "a picture");
    }
    let (av1c, header, [unit, _]) = av1(HLG);
    let frame = without_header(&unit, &header);
    check(CodecId::Av1, &av1c, frame.clone(), Some(HLG), "a sequence header");
    // These samples state a colour themselves, so that a refused configuration can't pass for an absent one.
    check(CodecId::Av1, &[av1c.as_slice(), &obu(1, &[0])].concat(), unit.clone(), None, "a damaged sequence header last");
    check(CodecId::Av1, &[av1c.as_slice(), &frame].concat(), unit, None, "a picture");
}

/// The record of `e` with the SPSs `spss` in place of its own.
fn with_spss(e: &Encoded, spss: Vec<Vec<u8>>) -> Vec<u8> {
    if e.codec == CodecId::H264 {
        let mut config = AvcConfig::parse(&e.record).unwrap();
        config.sps = spss;
        return config.to_bytes();
    }
    let mut config = HevcConfig::parse(&e.record).unwrap();
    config.arrays.iter_mut().find(|array| array.nal_type == 33).unwrap().nalus = spss;
    config.to_bytes()
}

/// The bits of `bytes`, and `bits` as bytes.
fn unpacked(bytes: &[u8]) -> Vec<u8> {
    bytes.iter().flat_map(|byte| (0..8).rev().map(move |at| (byte >> at) & 1)).collect()
}
fn packed(bits: &[&[u8]]) -> Vec<u8> {
    bits.concat().chunks(8).map(|bits| bits.iter().zip((0..8).rev()).map(|(bit, at)| bit << at).sum()).collect()
}

/// A decoder tags a frame it shows again with the colour the frame was decoded with, whatever sequence
/// header came since. The colour read is that one where every frame that can be meant has it, as in any
/// conforming stream, and otherwise it can't be told.
#[test]
fn an_av1_frame_shown_again_has_the_colour_it_was_decoded_with() {
    let [(av1c, hlg_header, [hlg, predicted]), (_, bt709_header, [bt709, _])] = [HLG, BT709].map(av1);
    // a frame header that is only show_existing_frame and the slot, with its trailing bits
    let shown = |slot: u8| obu(3, &[0x88 | (slot << 4)]);
    let retagged = [bt709_header.as_slice(), &predicted].concat();
    // The key frame with show_frame 0, then showable_frame and error_resilient_mode, and further on the
    // first slot as the one it takes. Its header takes 53 bits.
    let (header, tiles) = payload(&hlg, 6).split_at(7);
    let bits = unpacked(header);
    let hidden = packed(&[&bits[..3], &[0, 1, 1], &bits[4..6], &[0, 0, 0, 0, 0, 0, 0, 1], &bits[6..53]]);
    // A frame whose tiles are in an OBU of their own, which leaves room for copies of its header.
    let separate = |header: &[u8], copy: &[u8]| [&obu(3, header), copy, &obu(4, tiles)].concat();
    let (hidden_with_copy, hidden_without_tiles) = (separate(&hidden, &obu(7, &[0x88])), obu(3, &hidden));
    let hidden = [bt709_header.as_slice(), &obu(6, &[hidden.as_slice(), tiles].concat())].concat();
    // A sequence header whose operating point is temporal layer 0 of spatial layer 0, and an OBU in
    // another layer.
    let layered = |header: &[u8]| {
        let bits = unpacked(payload(header, 1));
        obu(1, &packed(&[&bits[..12], &[0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 1], &bits[24..]]))
    };
    let (temporal, spatial) = (1 << 5, 1 << 3);
    let in_layer = |obu: &[u8], layer: u8| [&[obu[0] | 4, layer], &obu[1..]].concat();
    let beside = |layer: u8| [layered(&bt709_header), in_layer(&shown(0), layer), without_header(&bt709, &bt709_header)].concat();
    let track = params(CodecId::Av1, &[]);
    for (case, run, decoded_color, stated) in [
        ("under its own header", vec![hlg.clone(), shown(0)], HLG, Some(HLG)),
        ("under another header", vec![hlg.clone(), [bt709_header.as_slice(), &shown(0)].concat()], HLG, Some(HLG)),
        ("again", vec![hlg.clone(), shown(0), [bt709_header.as_slice(), &shown(0)].concat()], HLG, Some(HLG)),
        (
            "whose tiles had an OBU of their own",
            vec![[hlg_header.clone(), separate(header, &[])].concat(), [bt709_header.as_slice(), &shown(0)].concat()],
            HLG,
            Some(HLG),
        ),
        (
            "after a header without tiles",
            vec![hlg.clone(), hidden_without_tiles, [&[(2 << 3) | 2, 0], bt709_header.as_slice(), &shown(0)].concat()],
            HLG,
            Some(HLG),
        ),
        ("only by a copy of a hidden frame's header", vec![hlg.clone(), [hidden_with_copy.as_slice(), &bt709].concat()], BT709, Some(BT709)),
        ("only in a temporal layer that is not decoded", vec![hlg.clone(), beside(temporal)], BT709, Some(BT709)),
        ("only in a spatial layer that is not decoded", vec![hlg.clone(), beside(spatial)], BT709, Some(BT709)),
        (
            "not at all, and a layer that is not decoded has the sequence header",
            vec![[layered(&hlg_header), in_layer(&bt709_header, temporal), without_header(&bt709, &bt709_header)].concat()],
            BT709,
            Some(BT709),
        ),
        ("in a redundant header", vec![hlg.clone(), [bt709_header.as_slice(), &obu(7, &[0x88])].concat()], HLG, Some(HLG)),
        ("of two colours, the later", vec![hlg.clone(), retagged.clone(), shown(0)], BT709, None),
        ("of two colours, the earlier", vec![hlg.clone(), retagged.clone(), shown(1)], HLG, None),
        ("of two colours, the later a hidden key frame's", vec![hlg.clone(), hidden.clone(), shown(0)], BT709, None),
        ("of two colours, the earlier not a hidden key frame's", vec![hlg.clone(), hidden, shown(1)], HLG, None),
        ("after a key frame, which takes every slot", vec![hlg.clone(), retagged, bt709, shown(1)], BT709, Some(BT709)),
    ] {
        let (refused, colors) = decode(&track, &run);
        assert_eq!((refused, colors.last()), (vec![], Some(&decoded_color)), "{case}: decoded");
        assert_eq!(from_picture(&track, &run), stated, "{case}");
    }
    assert_eq!(from_picture(&params(CodecId::Av1, &av1c), &[shown(0)]), Some(HLG), "without the frame, the configuration is the best guess");
}

/// A sample can hold frames that it doesn't show before the one it does, and a still picture's frame
/// header doesn't say that it is shown.
#[test]
fn an_av1_sample_has_the_colour_of_the_frame_it_shows() {
    let [(_, _, [hlg, predicted]), (_, bt709_header, [bt709, _])] = [HLG, BT709].map(av1);
    let track = params(CodecId::Av1, &[]);

    // show_frame, the fourth bit, 0 and then showable_frame, for which the 13 bytes that the header
    // takes have room
    let (header, tiles) = payload(&predicted, 6).split_at(13);
    let bits = unpacked(header);
    let hidden = [packed(&[&bits[..3], &[0, 1], &bits[4..bits.len() - 1]]).as_slice(), tiles].concat();
    let run = [hlg.clone(), [obu(6, &hidden).as_slice(), &bt709_header, &predicted].concat()];
    assert_eq!((decoded(&track, &run), from_picture(&track, &run)), (BT709, Some(BT709)), "a hidden frame first");

    // still_picture and reduced_still_picture_header set, without the fields that leaves out
    let bits = unpacked(payload(&bt709_header, 1));
    let still_header = packed(&[&bits[..3], &[1, 1], &bits[24..49], &bits[50..53], &bits[60..]]);
    // the header's first eight bits give way to disable_cdf_update, set, and two flags that are not
    let (header, tiles) = payload(&bt709, 6).split_at(7);
    let still = [packed(&[&[1, 0, 0], &unpacked(header)[8..53]]).as_slice(), tiles].concat();
    let run = [hlg, [obu(1, &still_header), obu(6, &still)].concat()];
    assert_eq!((decoded(&track, &run), from_picture(&track, &run)), (BT709, Some(BT709)), "a still picture");
}

/// The parameter set `nal` with the id 0 that is at its bit `at` made a 1.
fn with_one_at(nal: &[u8], at: usize) -> Vec<u8> {
    let bytes = unescape_rbsp(nal);
    let stop = bytes.len() * 8 - 1 - bytes.last().unwrap().trailing_zeros() as usize;
    let mut r = BitReader::new(&bytes);
    let mut w = BitWriter::new();
    (0..at).for_each(|_| w.write_bit(r.read_bit().unwrap()));
    assert_eq!(r.read_ue(), Ok(0));
    w.write_ue(1);
    (at + 1..stop).for_each(|_| w.write_bit(r.read_bit().unwrap()));
    w.rbsp_trailing();
    escape_rbsp(&w.finish())
}

/// A decoder keeps the parameter sets by id, and a slice names its picture's. So an SPS states the
/// picture's colour only when the slice leads there, and the configuration's does when it leads to
/// that one.
#[test]
fn a_picture_answers_with_the_sps_its_slice_names() {
    let h264 = [HLG, PQ_FULL, ColorTags::UNSPECIFIED].map(|color| encode(CodecId::H264, color));
    let hevc = [HLG, PQ_FULL, ColorTags::UNSPECIFIED].map(|color| encode(CodecId::Hevc, color));
    // `id_at`: the bit of an SPS's id. Then the header of an SPS the decoder leaves out (a subset
    // SPS, or another layer's), and a slice's header and what comes before its PPS's id: a random
    // access picture's has one flag more in HEVC.
    for (what, [configured, pq, bare], id_at, left_out, header, before) in [
        ("H.264", &h264, 8 + 24, vec![0x6f], vec![0x41], (0b1000_1000, 8)),
        ("H.264 IDR", &h264, 8 + 24, vec![0x6f], vec![0x65], (0b1000_1000, 8)),
        ("HEVC", &hevc, 16 + 104, vec![33 << 1, (1 << 3) | 1], vec![1 << 1, 1], (0b1, 1)),
        ("HEVC BLA", &hevc, 16 + 104, vec![(33 << 1) | 1, 1], vec![16 << 1, 1], (0b10, 2)),
        ("HEVC CRA", &hevc, 16 + 104, vec![33 << 1, (1 << 3) | 1], vec![21 << 1, 1], (0b10, 2)),
    ] {
        let slice = |pps_id| {
            let mut w = BitWriter::new();
            w.write_bits(before.0, before.1);
            w.write_ue(pps_id);
            w.rbsp_trailing();
            [header.as_slice(), &w.finish()].concat()
        };
        let sps = |e: &Encoded| e.sets[e.sets.len() - 2].clone();
        let left_out = [left_out.as_slice(), &sps(pq)[header.len()..]].concat();
        let added = || with_one_at(&sps(pq), id_at);
        // its own id and its SPS's
        let pps = || with_one_at(&with_one_at(&configured.sets[configured.sets.len() - 1], 8 * header.len() + 1), 8 * header.len());
        // a PPS whose id no decoder has room for
        let unusable = || {
            let mut w = BitWriter::new();
            w.write_ue(1 << 20);
            w.write_ue(0);
            w.rbsp_trailing();
            [&configured.sets[configured.sets.len() - 1][..header.len()], &w.finish()].concat()
        };
        let params = params(configured.codec, &configured.record);
        for (case, run, stated) in [
            ("no parameter set but the configuration's", vec![vec![slice(0)]], Some(HLG)),
            ("an SPS in place of the configuration's", vec![vec![sps(pq), slice(0)]], Some(PQ_FULL)),
            ("an SPS without colour in place of the configuration's", vec![vec![sps(bare), slice(0)]], Some(ColorTags::UNSPECIFIED)),
            ("an SPS beside the configuration's", vec![vec![added(), slice(0)]], Some(HLG)),
            ("an SPS and the PPS that names it", vec![vec![added(), pps(), slice(1)]], Some(PQ_FULL)),
            ("the same, and a slice with the configuration's PPS", vec![vec![added(), pps(), slice(0)]], Some(HLG)),
            ("the same in the sample before", vec![vec![added(), pps(), slice(0)], vec![slice(1)]], Some(PQ_FULL)),
            ("an SPS after the picture's first slice", vec![vec![slice(0), sps(pq)]], Some(HLG)),
            ("an SPS the decoder leaves out", vec![vec![left_out, slice(0)]], Some(HLG)),
            ("a PPS with an unusable id", vec![vec![unusable(), slice(0)]], Some(HLG)),
            ("the same, and an SPS after it, where the decoder has stopped", vec![vec![unusable(), sps(pq), slice(0)]], Some(HLG)),
            ("a slice without a PPS id before it", vec![vec![header.clone(), slice(0)]], Some(HLG)),
            ("a slice whose PPS is nowhere", vec![vec![sps(pq), slice(5)]], None),
            ("no slice", vec![vec![sps(pq)]], Some(PQ_FULL)),
        ] {
            let run: Vec<_> = run.iter().map(|units| prefixed(units, 4)).collect();
            assert_eq!(from_picture(&params, &run), stated, "{what}: {case}");
        }
    }
}

/// A sample states its colour whatever it holds around the parameter set: empty units before it, and
/// after it one that is cut short, as in a file still being written, or one that the decoder refuses, with
/// a parameter set of another colour behind it that is never reached.
#[test]
fn a_sample_states_its_colour_before_where_decoding_it_stops() {
    for codec in NAL_CODECS {
        let [hlg, pq] = [HLG, PQ_FULL].map(|color| encode(codec, color));
        let track = params(codec, &hlg.bare_record);
        let cut_short = [&[0; 8][..], &prefixed(&hlg.sets, 2), &[1, 0, 0x26]].concat();
        assert_eq!(from_picture(&track, &[cut_short]), Some(HLG), "{codec:?}: cut short");
        // the first bytes of the last PPS, which end after its ids
        let damaged = vec![pq.sets.last().unwrap()[..if codec == CodecId::Hevc { 3 } else { 2 }].to_vec()];
        let refused = [prefixed(&[hlg.sets, damaged, pq.sets, pq.pictures[0].clone()].concat(), 2)];
        assert_eq!(decode(&track, &refused), (vec![0], vec![]), "{codec:?}: a damaged PPS: decoded");
        assert_eq!(from_picture(&track, &refused), Some(HLG), "{codec:?}: a damaged PPS");
    }
    let [(_, header, _), (_, _, [other, _])] = [HLG, PQ_FULL].map(av1);
    let track = params(CodecId::Av1, &[]);
    for (case, sample) in [
        // empty temporal delimiters, the sequence header, then a padding OBU that says it is 127 bytes long
        ("cut short", [&[(2 << 3) | 2, 0, (2 << 3) | 2, 0], header.as_slice(), &[(15 << 3) | 2, 127, 0]].concat()),
        ("a damaged sequence header", [header.as_slice(), &obu(1, &[0]), &other].concat()),
    ] {
        let run = [sample];
        assert_eq!(decode(&track, &run), (vec![0], vec![]), "AV1: {case}: decoded");
        assert_eq!(from_picture(&track, &run), Some(HLG), "AV1: {case}");
    }
}

/// Damaged configurations and samples never panic, and empty ones state nothing.
#[test]
fn hostile_parameter_sets_do_not_panic() {
    let hammer = |codec: CodecId, configuration: Vec<u8>, sample: Vec<u8>| {
        let track = params(codec, &configuration);
        craft_media_testkit::hostile::hammer(&format!("{codec:?} configuration"), &configuration, 2000, move |data| {
            let _ = from_configuration(&params(codec, data));
        });
        craft_media_testkit::hostile::hammer(&format!("{codec:?} sample"), &sample, 2000, move |data| {
            let _ = from_picture(&track, &[data]);
        });
    };
    for codec in NAL_CODECS {
        let e = encode(codec, HLG);
        let in_band = [e.sets.as_slice(), &e.pictures[0]].concat();
        hammer(codec, e.record, prefixed(&in_band, 4));
        hammer(codec, annex_b(&e.sets), annex_b(&in_band));
    }
    let (av1c, _, [unit, _]) = av1(HLG);
    hammer(CodecId::Av1, av1c, unit);
    for codec in [CodecId::H264, CodecId::Hevc, CodecId::Av1, CodecId::ProRes] {
        assert_eq!(from_configuration(&params(codec, &[])), None, "{codec:?} without a configuration");
        assert_eq!(from_picture(&params(codec, &[]), &[[]]), None, "{codec:?}: an empty sample");
    }
}
