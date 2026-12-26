//! The program stream writer: its output read back with the demuxer, checked against H.222.0's
//! syntax and against a replay of the decoder model, DVD-Video sub-stream headers and caller packs,
//! and refused input.
// Test code: a failed unwrap is a failed test.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::HashMap;

use super::mpegts_mux::ps::{self as walker, EsModel};
use super::mpegts_mux::{ac3, fill, mp3};

use craft_media::mpegts::mux::ps::{
    BufferBound, CallerPack, Codec, Config, Error, Frame, LpcmFormat, MAX_TIMESTAMP, Muxer, PackContent, PackSize, Stream,
};
use craft_media::mpegts::{self, Codec as Demuxed, StreamId};
use craft_media_testkit::hostile;
use proptest::prelude::*;

/// The first DTS of the test programs: the first pictures need time to arrive.
const START: i64 = 45_000;
const STEREO_16: LpcmFormat = LpcmFormat { sample_rate: 48_000, channels: 2, bits: 16 };

/// A frame to write.
#[derive(Clone, Debug)]
struct Item {
    stream: usize,
    data: Vec<u8>,
    pts: i64,
    dts: i64,
}

/// An MPEG-2 picture of `size` bytes: coding type 1 I (with a sequence and GOP header), 2 P,
/// 3 B.
fn picture(coding_type: u8, temporal_reference: u16, size: usize, seed: u8) -> Vec<u8> {
    let mut v = Vec::new();
    if coding_type == 1 {
        v.extend_from_slice(&[0, 0, 1, 0xB3, 0x2D, 0x02, 0x40, 0x33, 0xFF, 0xFF, 0xE0, 0x18]);
        v.extend_from_slice(&[0, 0, 1, 0xB8, 0x00, 0x08, 0x00, 0x00]);
    }
    let tr = temporal_reference & 0x3FF;
    v.extend_from_slice(&[0, 0, 1, 0x00, (tr >> 2) as u8, ((tr & 3) as u8) << 6 | coding_type << 3 | 0x07, 0xFF, 0xF8]);
    v.extend_from_slice(&[0, 0, 1, 0x01, 0x12]);
    fill(&mut v, size, seed);
    v
}

/// A sub-picture unit of `size` bytes: its size, then bytes that never form a start code.
fn subpicture(size: usize, seed: u8) -> Vec<u8> {
    let mut v = vec![(size >> 8) as u8, size as u8, 0, 4];
    fill(&mut v, size, seed);
    v
}

/// An MPEG-1 audio frame of `size` bytes at 48 kHz: Layer III (24 ms), or Layer I (8 ms).
fn mpeg_audio(layer_1: bool, size: usize, seed: u8) -> Vec<u8> {
    let mut v = vec![0xFF, if layer_1 { 0xFF } else { 0xFB }, 0x94, 0x44];
    fill(&mut v, size, seed);
    v
}

/// `frames` 1/600 s frames of 16-bit stereo LPCM, big-endian.
fn lpcm(frames: usize, seed: u8) -> Vec<u8> {
    let mut v = Vec::new();
    fill(&mut v, frames * 320, seed);
    v
}

/// The streams of the DVD-like program: video 0xE0, MPEG audio 0xC0, AC-3 0x80, LPCM 0xA0 and
/// sub-pictures 0x20.
fn dvd_streams() -> Vec<Stream> {
    vec![
        Stream::new(Codec::Mpeg2Video, 0),
        Stream::new(Codec::MpegAudio, 0),
        Stream::new(Codec::Ac3, 0),
        Stream::new(Codec::Lpcm(STEREO_16), 0),
        Stream::new(Codec::Subpicture, 0),
    ]
}

/// `seconds` of the DVD-like program, in DTS order: 25 frame/s video in GOPs of I B B P B B P..
/// (12 pictures), MPEG audio frames of 24 ms, AC-3 frames of 32 ms, LPCM in runs of 8 frames,
/// and a sub-picture unit every 1.5 s.
fn dvd_items(seconds: i64) -> Vec<Item> {
    let mut items = Vec::new();
    let pictures = seconds * 25;
    for n in 0..pictures {
        // decoding order I0 P3 B1 B2 P6 B4 B5 P9 B7 B8 P11 B10: each anchor goes before the B
        // pictures shown before it
        let gop = n / 12 * 12;
        let k = n % 12;
        let display = match k {
            0 => 0,
            _ if k % 3 == 1 => (k + 2).min(11),
            _ => k - 1,
        };
        let coding_type = if k == 0 {
            1
        } else if k % 3 == 1 {
            2
        } else {
            3
        };
        let size = [0, 40_000, 15_000, 6_000][coding_type as usize];
        let data = picture(coding_type as u8, display as u16, size + (n as usize * 37) % 900, n as u8);
        items.push(Item { stream: 0, data, pts: START + (gop + display + 1) * 3600, dts: START + n * 3600 });
    }
    for n in 0..seconds * 90_000 / 2160 {
        let t = START + 3600 + n * 2160;
        items.push(Item { stream: 1, data: mp3(false, n as u8), pts: t, dts: t });
    }
    for n in 0..seconds * 90_000 / 2880 {
        let t = START + 3600 + n * 2880;
        items.push(Item { stream: 2, data: ac3(n as u8), pts: t, dts: t });
    }
    for n in 0..seconds * 600 / 8 {
        let t = START + 3600 + n * 1200;
        items.push(Item { stream: 3, data: lpcm(8, n as u8), pts: t, dts: t });
    }
    for (n, t) in (0..seconds * 2 / 3).map(|n| (n, START + 3600 + n * 135_000)) {
        let size = if n % 2 == 0 { 9_000 } else { 70 };
        items.push(Item { stream: 4, data: subpicture(size, n as u8), pts: t, dts: t });
    }
    items.sort_by_key(|i| i.dts);
    items
}

fn frame(i: &Item) -> Frame<'_> {
    Frame { data: &i.data, pts: i.pts, dts: (i.dts != i.pts).then_some(i.dts), pack_before: None }
}

fn mux(cfg: Config, streams: &[Stream], items: &[Item]) -> Result<Vec<u8>, Error> {
    let mut m = Muxer::new(Vec::new(), cfg, streams)?;
    for i in items {
        m.write_frame(i.stream, &frame(i))?;
    }
    m.finish()
}

/// The access units the decoder model sees for `items`: LPCM runs split into 1/600 s frames.
fn models(streams: &[Stream], items: &[Item]) -> Vec<EsModel> {
    streams
        .iter()
        .enumerate()
        .map(|(k, s)| {
            let mut units = Vec::new();
            for i in items.iter().filter(|i| i.stream == k) {
                match s.codec {
                    Codec::Lpcm(f) => {
                        let bytes = (f.sample_rate / 600 * f.channels * f.bits / 8) as usize;
                        for n in 0..i.data.len() / bytes {
                            units.push((bytes, i.dts + 150 * n as i64));
                        }
                    }
                    _ => units.push((i.data.len(), i.dts)),
                }
            }
            EsModel { stream_id: s.stream_id(), sub_id: s.sub_stream_id(), units }
        })
        .collect()
}

/// The buffer sizes the streams declare, by stream id.
fn sizes(streams: &[Stream]) -> HashMap<u8, u64> {
    streams
        .iter()
        .map(|s| {
            let unit = if matches!(s.stream_id(), 0xC0..=0xDF) { 128 } else { 1024 };
            (s.stream_id(), u64::from(s.buffer_size) / unit * unit)
        })
        .collect()
}

/// The demuxed stream of `s`, and its index.
fn demuxed<'a>(file: &'a mpegts::File, s: &Stream) -> (usize, &'a mpegts::Stream) {
    let k = file.streams.iter().position(|d| d.id == StreamId::Ps { stream_id: s.stream_id(), sub_id: s.sub_stream_id() }).unwrap();
    (k, &file.streams[k])
}

/// The demuxer gives back every frame's bytes; every timestamp it finds is the frame's, and every
/// video frame has both of its timestamps.
fn check_round_trip(ps: &[u8], streams: &[Stream], items: &[Item]) {
    let mut file = mpegts::open(ps).unwrap();
    assert_eq!(file.format, mpegts::Format::Ps { mpeg1: false });
    // the demuxer counts the program end code at the end of a file as garbage (#4674)
    if ps.ends_with(&[0, 0, 1, 0xB9]) {
        file.warnings.retain(|w| w != "resynchronised 1 time(s)");
    }
    assert!(file.warnings.is_empty(), "{:?}", file.warnings);
    assert_eq!(file.streams.len(), streams.len());
    for (k, s) in streams.iter().enumerate() {
        let mine: Vec<&Item> = items.iter().filter(|i| i.stream == k).collect();
        let (index, d) = demuxed(&file, s);
        let units: Vec<Vec<u8>> = (0..d.units.len()).map(|n| file.read_unit(ps, index, n).unwrap()).collect();
        match s.codec {
            Codec::Mpeg2Video | Codec::MpegAudio | Codec::Ac3 => {
                // the demuxer splits these into frames by their headers
                assert_eq!(d.units.len(), mine.len(), "{:?}", s.codec);
                for (n, ((u, bytes), i)) in d.units.iter().zip(&units).zip(&mine).enumerate() {
                    assert_eq!(bytes, &i.data, "{:?} frame {n}", s.codec);
                    if s.codec.is_video() {
                        assert_eq!((u.pts, u.dts.or(u.pts)), (Some(i.pts), Some(i.dts)), "picture {n}");
                    } else if let Some(pts) = u.pts {
                        assert_eq!(pts, i.pts, "{:?} frame {n}", s.codec);
                    }
                }
                assert!(d.units.first().is_some_and(|u| u.pts.is_some()), "{:?}: the first frame has a PTS", s.codec);
            }
            _ => {
                // LPCM and sub-pictures come back one PES packet per unit
                let all: Vec<u8> = mine.iter().flat_map(|i| i.data.iter().copied()).collect();
                assert_eq!(units.concat(), all, "{:?}", s.codec);
            }
        }
        if let Codec::Lpcm(f) = s.codec {
            assert_eq!(d.lpcm, Some(f));
        }
    }
    for s in streams {
        let want = match s.codec {
            Codec::Mpeg2Video => Demuxed::Mpeg2Video,
            Codec::MpegAudio => Demuxed::MpegAudio,
            Codec::Ac3 => Demuxed::Ac3,
            Codec::Lpcm(_) => Demuxed::LpcmDvd,
            _ => Demuxed::Subtitle("DVD sub-pictures"),
        };
        assert_eq!(demuxed(&file, s).1.codec, want);
    }
}

#[test]
fn every_frame_reads_back_with_its_timestamps() {
    let streams = dvd_streams();
    let items = dvd_items(2);
    for pack_size in [PackSize::Fixed(2048), PackSize::Max(16_384)] {
        let ps = mux(Config { pack_size, ..Config::default() }, &streams, &items).unwrap();
        check_round_trip(&ps, &streams, &items);
        let (packs, end) = walker::walk(&ps);
        assert!(end, "{pack_size:?}: the program end code");
        if let PackSize::Fixed(n) = pack_size {
            assert!(packs.iter().all(|p| p.size == n as usize), "every pack is {n} bytes");
        }
    }
}

/// The P-STD of §2.5.2, replayed from the written bytes, never overflows or underflows a buffer,
/// and no byte waits longer than the configured delay; the system header bounds every buffer and
/// the stream's first packets state their buffer sizes.
#[test]
fn the_decoder_model_holds_for_every_byte() {
    let streams = dvd_streams();
    let items = dvd_items(4);
    for (pack_size, max_delay) in [(PackSize::Fixed(2048), 63_000), (PackSize::Max(8192), 90_000), (PackSize::Fixed(4096), 20_000)] {
        let cfg = Config { pack_size, max_delay, ..Config::default() };
        let ps = mux(cfg.clone(), &streams, &items).unwrap();
        let (packs, _) = walker::walk(&ps);
        walker::replay(&packs, &models(&streams, &items), &sizes(&streams), i64::from(max_delay));

        let header = packs[0].system_header.as_ref().expect("the first pack has the system header");
        assert!(packs.iter().filter_map(|p| p.system_header.as_ref()).all(|h| h == header), "system headers are identical");
        let h = walker::system_header(header);
        // audio_bound counts the AC-3 and LPCM streams with the MPEG audio one; sub-pictures are
        // not audio
        assert_eq!((h.rate_bound, h.audio_bound, h.video_bound, h.fixed, h.csps), (cfg.mux_rate, 3, 1, false, false));
        assert!(packs.iter().all(|p| p.mux_rate == cfg.mux_rate));
        for (id, size) in sizes(&streams) {
            assert_eq!(h.bounds.iter().filter(|b| b.0 == id).count(), 1, "one bound for 0x{id:02X}");
            assert!(h.bounds.iter().any(|&(i, b)| i == id && b >= size));
            let first = packs.iter().flat_map(|p| &p.packets).find(|p| p.stream_id == id).unwrap();
            let (kilobytes, units) = first.pstd.expect("the first packet of a stream states its buffer size");
            assert_eq!(u64::from(units) * if kilobytes { 1024 } else { 128 }, size);
            assert_eq!(kilobytes, !matches!(id, 0xC0..=0xDF), "audio buffers in 128-byte units, others in kilobytes");
        }
        // coded PTSs of each stream, in presentation order, are at most 0.7 s apart
        let mut coded: HashMap<(u8, Option<u8>), Vec<i64>> = HashMap::new();
        for p in packs.iter().flat_map(|p| &p.packets) {
            if let Some(pts) = p.pts {
                coded.entry((p.stream_id, walker::sub_stream(p).map(|s| s.0))).or_default().push(pts);
            }
        }
        for (id, mut pts) in coded {
            if id.1.is_some_and(|s| s < 0x80) {
                continue; // sub-pictures are not video or audio
            }
            pts.sort_unstable();
            assert!(pts.windows(2).all(|w| w[1] - w[0] <= 63_000), "{id:?}: coded PTSs more than 0.7 s apart");
        }
    }
}

/// AC-3 and LPCM packets count the frames that start in them and point at the first, whose PTS
/// the header carries; LPCM packets hold whole sample pairs and state the format and the frame
/// number.
#[test]
fn sub_stream_headers_count_and_point_at_frames() {
    let streams = dvd_streams();
    let items = dvd_items(3);
    let ps = mux(Config::default(), &streams, &items).unwrap();
    let (packs, _) = walker::walk(&ps);
    for (k, s) in streams.iter().enumerate().filter(|(_, s)| matches!(s.codec, Codec::Ac3 | Codec::Lpcm(_))) {
        let model = &models(&streams, &items)[k];
        // (ES offset, PTS) of every frame start
        let mut starts = Vec::new();
        let mut at = 0;
        for (n, &(size, dts)) in model.units.iter().enumerate() {
            starts.push((at, dts, n));
            at += size;
        }
        let mut es = 0;
        for p in packs.iter().flat_map(|p| &p.packets).filter(|p| walker::sub_stream(p).map(|x| x.0) == s.sub_stream_id()) {
            let (_, skip) = walker::sub_stream(p).unwrap();
            let len = p.payload.len() - skip;
            let inside: Vec<&(usize, i64, usize)> = starts.iter().filter(|(o, _, _)| *o >= es && *o < es + len).collect();
            assert_eq!(p.payload[1] as usize, inside.len(), "frame count");
            let pointer = u16::from_be_bytes([p.payload[2], p.payload[3]]) as usize;
            match inside.first() {
                Some(&&(o, pts, n)) => {
                    assert_eq!(pointer, o - es + skip - 3, "first access unit pointer");
                    assert_eq!(p.pts, Some(pts), "the PTS is the first starting frame's");
                    if let Codec::Lpcm(f) = s.codec {
                        assert_eq!(p.payload[4], (n % 20) as u8, "LPCM frame number");
                        assert_eq!(p.payload[5], ((f.channels - 1) as u8), "16 bits, 48 kHz, channels");
                        assert_eq!(p.payload[6], 0x80);
                    }
                }
                None => assert_eq!((pointer, p.pts), (0, None)),
            }
            if let Codec::Lpcm(_) = s.codec {
                assert_eq!(len % 8, 0, "an LPCM packet holds whole sample pairs");
            }
            es += len;
        }
        assert_eq!(es, at, "every byte of the stream");
    }
}

/// A DVD-style program: every GOP starts with a caller pack of two private stream 2 packets
/// (navigation data), with the system header; the GOP's first picture starts the next pack, and
/// the pack records say where each landed.
#[test]
fn caller_packs_come_right_before_their_frame() {
    let streams = dvd_streams();
    let items = dvd_items(2);
    let cfg = Config {
        bounds: Some(vec![
            BufferBound { stream_id: 0xB9, size: 232_448 },
            BufferBound { stream_id: 0xB8, size: 4096 },
            BufferBound { stream_id: 0xBD, size: 65_536 },
            BufferBound { stream_id: 0xBF, size: 2048 },
        ]),
        record_packs: true,
        ..Config::default()
    };
    let mut m = Muxer::new(Vec::new(), cfg, &streams).unwrap();
    // four bounds make a 24-byte system header and leave 2010 bytes: a 980-byte and a 1018-byte
    // private stream 2 packet
    assert_eq!(m.system_header().len(), 24);
    assert_eq!(m.caller_pack_room(true), 2010);
    let mut nav = Vec::new();
    for (id, len) in [(0x00u8, 980usize), (0x01, 1018)] {
        nav.extend_from_slice(&[0, 0, 1, 0xBF, (len >> 8) as u8, len as u8, id]);
        nav.resize(nav.len() + len - 1, 0);
    }
    let mut gops = 0;
    let mut video_frame = 0u64;
    let mut gop_frames = Vec::new();
    for i in &items {
        let mut f = frame(i);
        if i.stream == 0 {
            if i.data.starts_with(&[0, 0, 1, 0xB3]) {
                f.pack_before = Some(CallerPack { system_header: true, data: &nav });
                gops += 1;
                gop_frames.push(video_frame);
            }
            video_frame += 1;
        }
        m.write_frame(i.stream, &f).unwrap();
    }
    let mut records = m.take_packs();
    let (ps, rest) = m.finish_with_packs().unwrap();
    records.extend(rest);
    let (packs, _) = walker::walk(&ps);
    assert_eq!(records.len(), packs.len());
    for (r, p) in records.iter().zip(&packs) {
        assert_eq!((r.offset as usize, r.size as usize, r.scr), (p.offset, p.size, p.scr));
    }
    assert!(matches!(records[0].content, PackContent::Caller { stream: 0, frame: 0 }), "the stream starts with a caller pack");
    let mut seen = 0;
    for (n, r) in records.iter().enumerate() {
        let PackContent::Caller { stream: 0, frame } = r.content else { continue };
        seen += 1;
        assert!(gop_frames.contains(&frame));
        let p = &packs[n];
        assert!(p.system_header.is_some());
        assert_eq!(p.packets.iter().map(|x| (x.stream_id, x.payload.len())).collect::<Vec<_>>(), [(0xBF, 980), (0xBF, 1018)]);
        // the next pack starts the picture, and the last video pack before it ends the picture before
        assert!(
            matches!(records[n + 1].content, PackContent::Stream { stream: 0, first_frame, starts_with_frame: true, .. } if first_frame == frame),
            "{:?}",
            records[n + 1].content
        );
        if frame > 0 {
            let before = records[..n].iter().rev().find_map(|r| match r.content {
                PackContent::Stream { stream: 0, last_frame, .. } => Some(last_frame),
                _ => None,
            });
            assert_eq!(before, Some(frame - 1), "the last video pack before the caller pack ends with the picture before");
        }
    }
    assert_eq!(seen, gops);
    // the navigation packets are not a stream the demuxer reads; everything else reads back
    check_round_trip(&ps, &streams, &items);
    walker::replay(&packs, &models(&streams, &items), &sizes(&streams), 63_000);
}

/// A mux rate too low for the streams is an error, not a stream that breaks the decoder model.
#[test]
fn a_rate_too_low_is_an_error() {
    let streams = dvd_streams();
    let items = dvd_items(2);
    let r = mux(Config { mux_rate: 4_000, ..Config::default() }, &streams, &items);
    assert!(matches!(r, Err(Error::Late { .. })), "{r:?}");
}

/// A gap in the timeline is bridged by padding packs whose SCRs are at most 0.7 s apart; a stream
/// without frames is one pack with the system header.
#[test]
fn gaps_get_padding_packs() {
    let streams = [Stream::new(Codec::Subpicture, 0)];
    let items: Vec<Item> = [0i64, 5, 6, 30]
        .iter()
        .map(|&s| Item { stream: 0, data: subpicture(300, s as u8), pts: START + s * 90_000, dts: START + s * 90_000 })
        .collect();
    let ps = mux(Config::default(), &streams, &items).unwrap();
    let (packs, end) = walker::walk(&ps);
    assert!(end);
    // the replay checks the SCR intervals
    walker::replay(&packs, &models(&streams, &items), &sizes(&streams), 63_000);
    assert!(packs.iter().filter(|p| p.packets.iter().all(|x| x.stream_id == 0xBE)).count() >= 30 / 7 * 10 - 4);
    check_round_trip(&ps, &streams, &items);

    for pack_size in [PackSize::Fixed(2048), PackSize::Max(2048)] {
        let ps = Muxer::new(Vec::new(), Config { pack_size, ..Config::default() }, &streams).unwrap().finish().unwrap();
        let (packs, end) = walker::walk(&ps);
        assert_eq!(packs.len(), 1);
        assert!(packs[0].system_header.is_some() && end);
    }
}

/// Timestamps past the 33-bit wrap are written modulo 2^33 and read back on one timeline.
#[test]
fn timestamps_run_past_the_33_bit_wrap() {
    let streams = [Stream::new(Codec::Mpeg2Video, 0), Stream::new(Codec::Ac3, 0)];
    let shift = (1i64 << 33) - 2 * 90_000;
    let items: Vec<Item> = dvd_items(3)
        .into_iter()
        .filter(|i| i.stream == 0 || i.stream == 2)
        .map(|i| Item { stream: i.stream / 2, pts: i.pts + shift, dts: i.dts + shift, ..i })
        .collect();
    let ps = mux(Config::default(), &streams, &items).unwrap();
    check_round_trip(&ps, &streams, &items);
    let (first, last) = mpegts::open(&ps).unwrap().pcr_range.unwrap();
    assert!(first < (1 << 33) * 300 && last > (1 << 33) * 300, "the SCR runs past the wrap: {first} {last}");
}

fn mpeg_frame(pts: i64) -> Item {
    Item { stream: 0, data: picture(1, 0, 500, 1), pts, dts: pts }
}

/// Bad settings, frames and caller packs are refused before anything is written.
#[test]
fn bad_input_is_refused_and_writes_nothing() {
    let video = Stream::new(Codec::Mpeg2Video, 0);
    // the checks that are more than one comparison: a pack too slow for 0.7 s at the rate,
    // streams that collide or share a buffer of two sizes, LPCM formats, a buffer that rounds to
    // nothing, and bounds that miss a stream, cover one twice, are too small or name a stream id
    // that has none
    let bad_configs: Vec<(Config, Vec<Stream>)> = vec![
        (Config { mux_rate: 58, ..Config::default() }, vec![video]),
        (Config::default(), vec![video, video]),
        (Config::default(), vec![Stream::new(Codec::Ac3, 0), Stream::new(Codec::Subpicture, 0).with_buffer_size(30_000)]),
        (Config::default(), vec![Stream::new(Codec::Lpcm(LpcmFormat { sample_rate: 44_100, channels: 2, bits: 16 }), 0)]),
        (Config::default(), vec![Stream::new(Codec::Lpcm(LpcmFormat { sample_rate: 48_000, channels: 9, bits: 16 }), 0)]),
        (Config::default(), vec![Stream::new(Codec::Lpcm(LpcmFormat { sample_rate: 48_000, channels: 2, bits: 18 }), 0)]),
        (Config::default(), vec![video.with_buffer_size(1023)]),
        (Config { bounds: Some(vec![]), ..Config::default() }, vec![video]),
        (Config { bounds: Some(vec![BufferBound { stream_id: 0xE0, size: 1024 }]), ..Config::default() }, vec![video]),
        (
            Config {
                bounds: Some(vec![BufferBound { stream_id: 0xE0, size: 232_448 }, BufferBound { stream_id: 0xB9, size: 232_448 }]),
                ..Config::default()
            },
            vec![video],
        ),
        (
            Config {
                bounds: Some(vec![BufferBound { stream_id: 0xE0, size: 232_448 }, BufferBound { stream_id: 0xBE, size: 2048 }]),
                ..Config::default()
            },
            vec![video],
        ),
    ];
    for (cfg, streams) in bad_configs {
        assert!(Muxer::new(Vec::new(), cfg.clone(), &streams).is_err(), "{cfg:?} {streams:?}");
    }

    let streams = [video, Stream::new(Codec::MpegAudio, 0), Stream::new(Codec::Lpcm(STEREO_16), 0), Stream::new(Codec::Subpicture, 0)];
    let mut m = Muxer::new(Vec::new(), Config::default(), &streams).unwrap();
    let first = mpeg_frame(START);
    m.write_frame(0, &frame(&first)).unwrap();
    let pic = picture(2, 1, 100, 2);
    let f = |stream: usize, data: &[u8], pts: i64, dts: Option<i64>| (stream, data.to_vec(), pts, dts);
    let refused = [
        f(0, &[1, 2, 3, 4], START + 3600, None),
        f(0, &pic, START, None),
        f(0, &pic, START + 3600, Some(START + 7200)),
        f(0, &pic, -1, None),
        f(0, &pic, MAX_TIMESTAMP + 1, None),
        f(0, &pic, i64::MAX, None),
        f(0, &pic, START + 3600, Some(i64::MIN)),
        f(0, &pic, START + 700 * 90_000, None),
        f(0, &picture(1, 0, 300_000, 3), START + 3600, None),
        f(1, &[0xFF, 0xEB, 0x90, 0x44], START, None),
        f(1, &[0xFF, 0xF9, 0x90, 0x44], START, None),
        f(1, &[0x0B, 0x77, 0, 0], START, None),
        f(2, &lpcm(1, 1)[..319], START, None),
        f(3, &[0, 9, 0, 4, 1, 1, 1, 1], START, None),
    ];
    let written = m.get_ref().len();
    for (stream, data, pts, dts) in refused {
        let r = m.write_frame(stream, &Frame { data: &data, pts, dts, pack_before: None });
        assert!(r.is_err(), "stream {stream} pts {pts} dts {dts:?} {} bytes", data.len());
    }
    assert_eq!(m.get_ref().len(), written, "a refused frame writes nothing");
    // far behind the largest DTS
    m.write_frame(1, &frame(&Item { stream: 1, data: mp3(false, 1), pts: START + 90_000, dts: START + 90_000 })).unwrap();
    let written = m.get_ref().len();
    let late = mp3(false, 2);
    assert!(matches!(m.write_frame(1, &Frame { data: &late, pts: START + 10, dts: None, pack_before: None }), Err(Error::Timestamp(_))));
    let behind = picture(2, 1, 100, 2);
    assert!(matches!(
        m.write_frame(0, &Frame { data: &behind, pts: START + 90_000 - 63_001, dts: None, pack_before: None }),
        Err(Error::Timestamp(_))
    ));
    // caller packs: wrong size, a broken packet, the writer's own stream id, an id without a bound,
    // padding bytes other than 0xFF
    let room = m.caller_pack_room(false);
    let mut own = vec![0, 0, 1, 0xE0, ((room - 6) >> 8) as u8, (room - 6) as u8];
    own.resize(room, 0);
    let mut unbound = own.clone();
    unbound[3] = 0xBF;
    let mut broken = own.clone();
    broken[3] = 0xBE;
    broken[4] = 0xFF;
    let mut dirty = own.clone();
    dirty[3] = 0xBE;
    for data in [vec![0u8; room - 1], vec![0u8; room], own, unbound, broken, dirty] {
        let pack_before = Some(CallerPack { system_header: false, data: &data });
        let r = m.write_frame(0, &Frame { data: &pic, pts: START + 97_200, dts: Some(START + 93_600), pack_before });
        assert!(matches!(r, Err(Error::BadPack(_))), "{r:?}");
    }
    assert_eq!(m.get_ref().len(), written, "a refused frame writes nothing");
    assert_eq!(m.stats().frames, 2);
}

/// Damaged caller packs never panic the writer, and those it takes leave a valid program stream.
#[test]
fn hostile_caller_packs_never_panic() {
    let streams = [Stream::new(Codec::Mpeg2Video, 0)];
    let cfg = Config {
        pack_size: PackSize::Max(2048),
        bounds: Some(vec![BufferBound { stream_id: 0xE0, size: 232_448 }, BufferBound { stream_id: 0xBF, size: 2048 }]),
        ..Config::default()
    };
    let mut seed = vec![0, 0, 1, 0xBF, 0, 10, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 0, 0, 1, 0xBE, 0, 4, 0xFF, 0xFF, 0xFF, 0xFF];
    seed.extend_from_slice(&[0, 0, 1, 0xBC, 0, 0]);
    hostile::hammer("ps mux caller pack", &seed, 2000, move |data| {
        let mut m = Muxer::new(Vec::new(), cfg.clone(), &streams).unwrap();
        let pic = picture(1, 0, 3000, 1);
        let written = m.write_frame(
            0,
            &Frame { data: &pic, pts: START, dts: None, pack_before: Some(CallerPack { system_header: data.len().is_multiple_of(2), data }) },
        );
        if let (Ok(()), Ok(ps)) = (written, m.finish()) {
            walker::walk(&ps);
        }
    });
}

/// Programs that fit the decoder model only just, at 60 000 bytes/s, where a 2048-byte pack takes
/// 34 ms: each is written and holds the model.
#[test]
fn programs_at_the_limit_of_the_rate_are_written() {
    const MS: i64 = 90;
    let at = |pack_size, max_delay| Config { pack_size, mux_rate: 1200, max_delay, ..Config::default() };
    let item = |stream, data, ms: i64| Item { stream, data, pts: START + ms * MS, dts: START + ms * MS };
    let (video, audio, ac3_stream) = (Stream::new(Codec::Mpeg2Video, 0), Stream::new(Codec::MpegAudio, 0), Stream::new(Codec::Ac3, 0));
    let cases = [
        // the frame's bytes are in by its DTS; the padding of its fixed-size pack arrives after it
        ("padding after the packet", at(PackSize::Fixed(2048), 900), vec![ac3_stream], vec![item(0, ac3(1), 0)]),
        // the video packet can start first and fits before the audio packet that decodes first
        (
            "the packet that can start first",
            at(PackSize::Max(2048), 4500),
            vec![video, audio],
            vec![item(1, mpeg_audio(false, 576, 1), 100), item(0, picture(1, 0, 1700, 2), 110), item(1, mpeg_audio(false, 576, 3), 124)],
        ),
        // one pack carries the frame in time; at half the buffer per packet it would take two
        (
            "a frame over half its buffer",
            at(PackSize::Fixed(2048), 900),
            vec![audio.with_buffer_size(128)],
            vec![item(0, mpeg_audio(false, 96, 1), 100)],
        ),
        // only one pack carries both frames in time, and the second frame's bytes arrive after
        // the first's, within max_delay of its DTS
        (
            "two frames in one pack",
            at(PackSize::Fixed(2048), 1800),
            vec![audio],
            vec![item(0, mpeg_audio(true, 700, 1), 100), item(0, mpeg_audio(true, 700, 2), 108)],
        ),
        // a gap of more than 0.7 s: the padding pack ends before the next frame's pack is due
        ("padding over a gap", at(PackSize::Fixed(2048), 2250), vec![ac3_stream], vec![item(0, ac3(1), 75), item(0, ac3(2), 785)]),
    ];
    for (name, cfg, streams, items) in cases {
        let ps = mux(cfg.clone(), &streams, &items).unwrap_or_else(|e| panic!("{name}: {e}"));
        walker::replay(&walker::walk(&ps).0, &models(&streams, &items), &sizes(&streams), i64::from(cfg.max_delay));
    }
    // a caller pack with the system header goes early enough for its frame's packet to be in time
    let streams = [video];
    let mut m = Muxer::new(Vec::new(), at(PackSize::Fixed(2048), 4500), &streams).unwrap();
    let room = m.caller_pack_room(true);
    let mut padding = vec![0, 0, 1, 0xBE, ((room - 6) >> 8) as u8, (room - 6) as u8];
    padding.resize(room, 0xFF);
    let i = item(0, picture(1, 0, 1000, 1), 100);
    m.write_frame(0, &Frame { pack_before: Some(CallerPack { system_header: true, data: &padding }), ..frame(&i) }).unwrap();
    let ps = m.finish().unwrap();
    walker::replay(&walker::walk(&ps).0, &models(&streams, std::slice::from_ref(&i)), &sizes(&streams), 4500);
}

/// An audio frame that does not follow the one before it without a gap gets its own PTS, since a
/// decoder would derive its time from the frames before it (H.222.0 §2.5.2.3); frames that follow
/// on share packets.
#[test]
fn an_audio_frame_after_a_gap_has_its_own_pts() {
    for (codec, data, step) in [(Codec::MpegAudio, mp3(false, 1), 2160), (Codec::Ac3, ac3(1), 2880), (Codec::Lpcm(STEREO_16), lpcm(4, 1), 600)] {
        let streams = [Stream::new(codec, 0)];
        // eight frames back to back, then one after a gap of a frame
        let items: Vec<Item> =
            (0..8).chain([9]).map(|n| Item { stream: 0, data: data.clone(), pts: START + n * step, dts: START + n * step }).collect();
        let ps = mux(Config::default(), &streams, &items).unwrap();
        let (packs, _) = walker::walk(&ps);
        let coded: Vec<i64> = packs.iter().flat_map(|p| &p.packets).filter_map(|p| p.pts).collect();
        assert!(coded.contains(&(START + 9 * step)), "{codec:?}: the frame after the gap has its PTS: {coded:?}");
        assert!(coded.len() < models(&streams, &items)[0].units.len(), "{codec:?}: frames that follow on share packets");
        check_round_trip(&ps, &streams, &items);
    }
}

/// After a write to the output fails, the output may end inside a pack: the writer writes nothing
/// more, even to an output that takes writes again.
#[test]
fn nothing_is_written_after_the_output_fails() {
    /// Takes the first 3000 bytes, fails once, then takes everything.
    struct Flaky {
        taken: Vec<u8>,
        failed: bool,
    }
    impl std::io::Write for Flaky {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            let room = 3000usize.saturating_sub(self.taken.len());
            if !self.failed && b.len() > room {
                if room == 0 {
                    self.failed = true;
                    return Err(std::io::Error::other("the link dropped"));
                }
                self.taken.extend_from_slice(&b[..room]);
                return Ok(room);
            }
            self.taken.extend_from_slice(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let streams = dvd_streams();
    let items = dvd_items(2);
    let mut m = Muxer::new(Flaky { taken: Vec::new(), failed: false }, Config::default(), &streams).unwrap();
    let mut rest = items.iter();
    assert!(rest.by_ref().any(|i| matches!(m.write_frame(i.stream, &frame(i)), Err(Error::Io(_)))));
    let taken = m.get_ref().taken.len();
    for i in rest {
        assert!(matches!(m.write_frame(i.stream, &frame(i)), Err(Error::OutputFailed)));
    }
    assert_eq!(m.get_ref().taken.len(), taken, "nothing is written after the failure");
    assert!(matches!(m.finish(), Err(Error::OutputFailed)));
}

fn random_frame(codec: Codec, size: usize, n: usize) -> Vec<u8> {
    let seed = n as u8;
    match codec {
        Codec::Mpeg2Video => picture(if n.is_multiple_of(7) { 1 } else { 2 }, 0, size.max(40), seed),
        Codec::MpegAudio => mp3(n.is_multiple_of(2), seed),
        Codec::Ac3 => ac3(seed),
        Codec::Dts => {
            let mut v = vec![0x7F, 0xFE, 0x80, 0x01];
            fill(&mut v, 1006, seed);
            v
        }
        Codec::Lpcm(f) => {
            let mut v = Vec::new();
            fill(&mut v, (f.sample_rate / 600 * f.channels * f.bits / 8) as usize * (1 + size % 6), seed);
            v
        }
        _ => subpicture(size.clamp(4, 20_000), seed),
    }
}

proptest! {
    /// Random programs, rates, pack sizes and timelines: whatever is written holds the decoder
    /// model and reads back; what cannot be written is refused with an error.
    #[test]
    fn random_programs_keep_the_model_and_read_back(
        pick in prop::collection::vec(any::<bool>(), 7),
        lpcm_format in (prop::sample::select(vec![16u32, 20, 24]), any::<bool>(), 1u32..=8),
        steps in prop::collection::vec((0usize..7, 1usize..30_000, 0i64..9_000, 0i64..12_000, prop::bool::weighted(0.05)), 1..80),
        fixed in any::<bool>(),
        pack in 512u32..20_000,
        mux_rate in 2_000u32..40_000,
        max_delay in 9_000u32..=90_000,
    ) {
        let codecs = [
            Codec::Mpeg2Video,
            Codec::MpegAudio,
            Codec::Ac3,
            Codec::Dts,
            Codec::Lpcm(LpcmFormat { sample_rate: if lpcm_format.1 { 96_000 } else { 48_000 }, channels: lpcm_format.2, bits: lpcm_format.0 }),
            Codec::Subpicture,
            Codec::MpegAudio,
        ];
        let chosen: Vec<usize> = (0..7).filter(|&k| pick[k]).collect();
        prop_assume!(!chosen.is_empty());
        let streams: Vec<Stream> = chosen.iter().map(|&k| Stream::new(codecs[k], if k == 6 { 1 } else { 0 })).collect();
        let pack_size = if fixed { PackSize::Fixed(pack) } else { PackSize::Max(pack) };
        let cfg = Config { pack_size, mux_rate, max_delay, ..Config::default() };
        let Ok(mut m) = Muxer::new(Vec::new(), cfg, &streams) else { return Ok(()) };
        // caller packs of one padding packet, with and without the system header: the whole room,
        // or a short one in packs of any size
        let padding = |system_header: bool| {
            let room = if fixed { m.caller_pack_room(system_header) } else { 6 + pack as usize % 64 };
            let mut v = vec![0, 0, 1, 0xBE, ((room - 6) >> 8) as u8, (room - 6) as u8];
            v.resize(room, 0xFF);
            v
        };
        let paddings = [padding(false), padding(true)];
        let mut items: Vec<Item> = Vec::new();
        let mut cuts = Vec::new();
        let mut dts = vec![START * 2; streams.len()];
        for (n, &(s, size, step, offset, cut)) in steps.iter().enumerate() {
            let s = s % streams.len();
            dts[s] += step.max(if streams[s].codec.is_video() { 1 } else { 0 });
            let d = dts[s];
            let pts = if streams[s].codec.is_video() { d + offset } else { d };
            items.push(Item { stream: s, data: random_frame(streams[s].codec, size, n), pts, dts: d });
            cuts.push(cut);
        }
        let mut order: Vec<usize> = (0..items.len()).collect();
        order.sort_by_key(|&k| items[k].dts);
        let mut written = Vec::new();
        let mut failed = false;
        for &k in &order {
            let i = &items[k];
            let mut f = frame(i);
            if cuts[k] {
                let system_header = k.is_multiple_of(2);
                f.pack_before = Some(CallerPack { system_header, data: &paddings[usize::from(system_header)] });
            }
            match m.write_frame(i.stream, &f) {
                Ok(()) => written.push(i.clone()),
                Err(Error::Late { .. }) => { failed = true; break }
                Err(Error::Timestamp(_) | Error::FrameTooLarge { .. }) => {}
                Err(e) => panic!("{e}"),
            }
        }
        if failed {
            return Ok(());
        }
        let ps = match m.finish() {
            Ok(ps) => ps,
            Err(Error::Late { .. }) => return Ok(()),
            Err(e) => panic!("{e}"),
        };
        let (packs, end) = walker::walk(&ps);
        prop_assert!(end);
        if let PackSize::Fixed(n) = pack_size {
            prop_assert!(packs.iter().all(|p| p.size == n as usize));
        } else {
            prop_assert!(packs.iter().all(|p| p.size <= pack as usize));
        }
        walker::replay(&packs, &models(&streams, &written), &sizes(&streams), i64::from(max_delay));
        if !written.is_empty() {
            let file = mpegts::open(&ps).unwrap();
            for (k, s) in streams.iter().enumerate() {
                let mine: Vec<u8> = written.iter().filter(|i| i.stream == k).flat_map(|i| i.data.iter().copied()).collect();
                // the demuxer splits DTS by the frame headers, which random frames do not have
                if mine.is_empty() || s.codec == Codec::Dts {
                    continue;
                }
                let (index, d) = demuxed(&file, s);
                let back: Vec<u8> = (0..d.units.len()).flat_map(|n| file.read_unit(&ps, index, n).unwrap()).collect();
                prop_assert_eq!(back, mine, "{:?}", s.codec);
                if let Codec::Lpcm(f) = s.codec {
                    prop_assert_eq!(d.lpcm, Some(f), "the LPCM header codes the format");
                }
            }
        }
    }
}
