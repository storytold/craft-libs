use craft_media::caption_probe::{Coverage, probe};

const LIMIT: usize = 64 * 1024;

#[cfg(feature = "isobmff")]
mod mp4 {
    use super::*;
    use craft_media::isobmff::boxes::BoxIter;

    const AUDIBLE: &[u8] = include_bytes!("fixtures/caption-probe/clip-h264.mp4");
    const SILENT: &[u8] = include_bytes!("fixtures/caption-probe/clip-h264.mov");
    const AUDIO: &[u8] = include_bytes!("fixtures/caption-probe/tone.m4a");

    fn with_caption() -> Vec<u8> {
        let mut file = AUDIBLE.to_vec();
        let movie = craft_media::isobmff::open(AUDIBLE).unwrap();
        let video = movie.track_of_kind(craft_media::isobmff::TrackKind::Video).unwrap();
        let offset = movie.tracks[video].samples[0].offset as usize + 4;
        let size = u32::from_be_bytes(file[offset - 4..offset].try_into().unwrap()) as usize;
        let sei = &mut file[offset..offset + size];
        assert_eq!(&sei[..2], &[0x06, 0x05]); // The original unregistered encoder message.
        // ATSC A/53 registered payload with one field-1 CEA-608 pair: HI (odd parity).
        let header = [0x06, 0x04, 0x0e, 0xb5, 0x00, 0x31, b'G', b'A', b'9', b'4', 3, 0x41, 0xff, 0xfc, 0xc8, 0x49, 0xff];
        sei[..header.len()].copy_from_slice(&header);
        // Filler keeps the NAL, sample, and all offsets exactly the original sizes.
        sei[header.len()..header.len() + 4].copy_from_slice(&[3, 255, 255, 150]);
        sei[header.len() + 4..size - 1].fill(0xff);
        sei[size - 1] = 0x80;
        file
    }

    #[test]
    fn matched_avc_samples_report_registered_caption_data() {
        let positive = with_caption();
        let negative_header = craft_media::isobmff::open(AUDIBLE).unwrap();
        let positive_header = craft_media::isobmff::open(positive.as_slice()).unwrap();
        assert_eq!(negative_header, positive_header);
        assert_eq!(probe(AUDIBLE, LIMIT), Coverage::Absent);
        assert_eq!(probe(&positive, LIMIT), Coverage::Present);
        let mut unregistered = AUDIBLE.to_vec();
        unregistered[65..69].copy_from_slice(b"GA94");
        assert_eq!(probe(&unregistered, LIMIT), Coverage::Absent);
        assert_eq!(probe(SILENT, LIMIT), Coverage::Absent);
        assert_eq!(probe(AUDIO, LIMIT), Coverage::Absent);
    }

    #[test]
    fn malformed_truncated_unsupported_and_budgeted_inputs_are_unknown() {
        assert_eq!(probe(AUDIBLE, AUDIBLE.len() - 1), Coverage::Unknown);
        assert_eq!(probe(&AUDIBLE[..AUDIBLE.len() - 1], LIMIT), Coverage::Unknown);
        assert_eq!(probe(b"not a media file", LIMIT), Coverage::Unknown);

        let mut malformed = with_caption();
        let pair = malformed.windows(3).position(|w| w == [0xfc, 0xc8, 0x49]).unwrap();
        malformed[pair + 1] ^= 0x80;
        assert_eq!(probe(&malformed, LIMIT), Coverage::Unknown);

        let mut skipped_samples = AUDIBLE.to_vec();
        let stsc = skipped_samples.windows(4).position(|w| w == b"stsc").unwrap();
        skipped_samples[stsc + 16..stsc + 20].fill(0);
        assert_eq!(probe(&skipped_samples, LIMIT), Coverage::Unknown);

        let mut external = AUDIBLE.to_vec();
        let url = external.windows(4).position(|w| w == b"url ").unwrap();
        external[url + 7] = 0; // Clear the self-contained flag.
        assert_eq!(probe(&external, LIMIT), Coverage::Unknown);

        let mut other_codec = AUDIBLE.to_vec();
        let avcc = other_codec.windows(4).position(|w| w == b"avcC").unwrap();
        other_codec[avcc + 8] = (other_codec[avcc + 8] & !3) | 2; // Invalid three-byte NAL lengths.
        assert_eq!(probe(&other_codec, LIMIT), Coverage::Unknown);
    }

    fn atom(kind: &[u8; 4], fields: &[u8]) -> Vec<u8> {
        let size = u32::try_from(8 + fields.len()).unwrap();
        [&size.to_be_bytes(), kind.as_slice(), fields].concat()
    }

    fn child<'a>(parent: &'a [u8], kind: &[u8; 4]) -> &'a [u8] {
        BoxIter::new(parent).map(Result::unwrap).find(|atom| atom.kind == *kind).unwrap().payload
    }

    fn role_track(handler: &[u8; 4], format: &[u8; 4], role: &[u8], sample: &[u8]) -> Vec<u8> {
        let movie = child(AUDIO, b"moov");
        let audio = child(movie, b"trak");
        let mut tkhd = child(audio, b"tkhd").to_vec();
        assert_eq!(tkhd[0], 0);
        tkhd[12..16].copy_from_slice(&2u32.to_be_bytes());
        let audio_media = child(audio, b"mdia");
        let header = child(audio_media, b"mdhd");
        let mut hdlr = child(audio_media, b"hdlr").to_vec();
        hdlr[8..12].copy_from_slice(handler);
        let dinf = child(child(audio_media, b"minf"), b"dinf");
        let mut out = Vec::new();
        let mut media_start = None;
        let mut movie_payload = None;
        for top in BoxIter::new(AUDIO).map(Result::unwrap) {
            match &top.kind.0 {
                b"moov" => movie_payload = Some(top.payload),
                b"mdat" => {
                    media_start = Some(out.len() + 8 + top.payload.len());
                    out.extend(atom(b"mdat", &[top.payload, sample].concat()));
                }
                _ => out.extend_from_slice(&AUDIO[top.range()]),
            }
        }
        let offset = u32::try_from(media_start.unwrap()).unwrap();
        let sample_size = u32::try_from(sample.len()).unwrap();
        let mut entry_header = vec![0, 0, 0, 0, 0, 0, 0, 1];
        if format == b"wvtt" {
            entry_header.extend(atom(b"vttC", b"WEBVTT"));
        }
        let entry = atom(format, &entry_header);
        let stsd = atom(b"stsd", &[[0, 0, 0, 0, 0, 0, 0, 1].as_slice(), entry.as_slice()].concat());
        let stts = atom(b"stts", &[0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 4, 0]);
        let stsc = atom(b"stsc", &[0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 1]);
        let stsz = atom(b"stsz", &[[0, 0, 0, 0].as_slice(), sample_size.to_be_bytes().as_slice(), &[0, 0, 0, 1]].concat());
        let stco = atom(b"stco", &[[0, 0, 0, 0, 0, 0, 0, 1].as_slice(), offset.to_be_bytes().as_slice()].concat());
        let stbl = atom(b"stbl", &[stsd, stts, stsc, stsz, stco].concat());
        let minf = atom(b"minf", &[atom(b"dinf", dinf), stbl].concat());
        let mdia = atom(b"mdia", &[atom(b"mdhd", header), atom(b"hdlr", &hdlr), minf].concat());
        let kind = if role.is_empty() {
            Vec::new()
        } else {
            atom(b"udta", &atom(b"kind", &[b"\0\0\0\0urn:mpeg:dash:role:2011\0".as_slice(), role, b"\0"].concat()))
        };
        let track = atom(b"trak", &[atom(b"tkhd", &tkhd), mdia, kind].concat());
        out.extend(atom(b"moov", &[movie_payload.unwrap(), track.as_slice()].concat()));
        out
    }

    #[test]
    fn dedicated_mp4_caption_tracks_are_distinct_from_descriptions_and_metadata() {
        let captions = role_track(b"clcp", b"c608", b"", &atom(b"cdat", &[0xc8, 0x49]));
        assert_eq!(probe(&captions, LIMIT), Coverage::Present);
        let subtitle = role_track(b"sbtl", b"tx3g", b"subtitle", b"\0\x02Hi");
        assert_eq!(probe(&subtitle, LIMIT), Coverage::Present);
        let webvtt = role_track(b"text", b"wvtt", b"caption", &atom(b"vttc", &atom(b"payl", b"Hi")));
        assert_eq!(probe(&webvtt, LIMIT), Coverage::Present);
        let description = role_track(b"sbtl", b"tx3g", b"description", b"\0\x02Hi");
        assert_eq!(probe(&description, LIMIT), Coverage::Absent);
        let metadata = role_track(b"meta", b"mett", b"metadata", b"metadata only");
        assert_eq!(probe(&metadata, LIMIT), Coverage::Absent);
        let ambiguous = role_track(b"text", b"text", b"", b"\0\x02Hi");
        assert_eq!(probe(&ambiguous, LIMIT), Coverage::Unknown);
    }
}

#[cfg(feature = "matroska")]
mod mkv {
    use std::io::Cursor;

    use super::*;
    use craft_media::matroska::{MkvWriter, MuxOptions, TrackKind, TrackSpec};

    fn clip(kind: TrackKind, codec: &str, cue: Option<&[u8]>) -> Vec<u8> {
        let mut audio = TrackSpec::new(TrackKind::Audio, "A_PCM/INT/LIT");
        audio.audio = Some((48_000.0, 1, Some(16)));
        let mut secondary = TrackSpec::new(kind, codec);
        if kind == TrackKind::Video {
            secondary.video_size = Some((16, 16));
        }
        let mut writer = MkvWriter::new(Cursor::new(Vec::new()), vec![audio, secondary], MuxOptions::default()).unwrap();
        writer.write_frame(0, 0, true, &[0x01, 0x02, 0x03, 0x04], None).unwrap();
        if let Some(data) = cue {
            writer.write_frame(1, 0, true, data, Some(500_000_000)).unwrap();
        }
        writer.finish().unwrap().into_inner()
    }

    #[test]
    fn matroska_uses_raw_webvtt_roles_and_requires_caption_samples() {
        for codec in ["D_WEBVTT/CAPTIONS", "D_WEBVTT/SUBTITLES", "S_TEXT/UTF8"] {
            let media = clip(TrackKind::Subtitle, codec, Some(b"Hi"));
            assert_eq!(probe(&media, LIMIT), Coverage::Present);
            assert_eq!(probe(&media[..media.len() - 1], LIMIT), Coverage::Unknown);
        }
        for codec in ["D_WEBVTT/DESCRIPTIONS", "D_WEBVTT/METADATA"] {
            assert_eq!(probe(&clip(TrackKind::Subtitle, codec, Some(b"Only metadata")), LIMIT), Coverage::Absent);
        }
        assert_eq!(probe(&clip(TrackKind::Subtitle, "S_TEXT/UTF8", None), LIMIT), Coverage::Unknown);
        assert_eq!(probe(&clip(TrackKind::Video, "V_VP9", Some(b"unscanned")), LIMIT), Coverage::Unknown);
    }
}
