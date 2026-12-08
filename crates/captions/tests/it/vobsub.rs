//! DVD subtitles: subpicture units and the VobSub `.idx` / `.sub` pair, with ffmpeg as the
//! reference (oracle; skipped when ffmpeg is absent, a failure with `CRAFT_MEDIA_REQUIRE_ORACLES=1`).

use craft_captions::bitmap::{BitmapTrack, Rgba};
use craft_captions::time::Tick;
use craft_captions::vobsub::{
    Error, Spu, SubPicture, VobSub, VobSubStream, decode_spu, delay_to_tick, encode_spu, parse_idx, read_pair, scan_sub, write_pair,
};
use proptest::prelude::*;
use std::path::Path;
use std::process::Command;

fn ms(n: i64) -> Tick {
    Tick::from_units(n, 1000)
}

/// A picture of `width × height` made of runs: each line a sequence of (value, length) runs.
fn runs_picture(width: u16, height: u16, seed: u32) -> Vec<u8> {
    let mut state = seed | 1;
    let mut pixels = Vec::with_capacity(usize::from(width) * usize::from(height));
    for _ in 0..height {
        let mut x = 0usize;
        while x < usize::from(width) {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            let value = (state & 3) as u8;
            let run = 1 + (state >> 8) as usize % 300;
            let n = run.min(usize::from(width) - x);
            pixels.extend(std::iter::repeat_n(value, n));
            x += n;
        }
    }
    pixels
}

fn spu(x: u16, y: u16, width: u16, height: u16, seed: u32) -> Spu {
    Spu {
        x,
        y,
        width,
        height,
        pixels: runs_picture(width, height, seed),
        colors: [0, 1, 2, 3],
        contrast: [0, 15, 15, 15],
        forced: false,
        start: 0,
        stop: Some(88),
    }
}

proptest! {
    #[test]
    fn a_unit_round_trips_its_picture_area_colours_and_times(
        width in 1u16..=720,
        height in 1u16..=40,
        seed in any::<u32>(),
        colors in any::<[u8; 4]>(),
        contrast in any::<[u8; 4]>(),
        forced in any::<bool>(),
        start in 0u16..100,
        stop in proptest::option::of(100u16..),
    ) {
        let unit = Spu {
            x: 720 - width,
            y: 7,
            width,
            height,
            pixels: runs_picture(width, height, seed),
            colors: colors.map(|c| c & 15),
            contrast: contrast.map(|c| c & 15),
            forced,
            start,
            stop,
        };
        let bytes = encode_spu(&unit).expect("encodes");
        // DVD-Video units are an even number of bytes, the size in their header.
        prop_assert!(bytes.len().is_multiple_of(2), "{} bytes", bytes.len());
        prop_assert_eq!(usize::from(u16::from_be_bytes([bytes[0], bytes[1]])), bytes.len());
        prop_assert_eq!(decode_spu(&bytes).expect("decodes"), unit);
    }
}

#[test]
fn units_that_cannot_be_coded_are_refused() {
    let mut unit = spu(0, 0, 4, 2, 1);
    unit.pixels[3] = 4;
    assert!(matches!(encode_spu(&unit), Err(Error::Invalid(_))));
    // 12-bit coordinates: the area ends at 4095 at most.
    let wide = spu(4000, 0, 100, 1, 1);
    assert!(matches!(encode_spu(&wide), Err(Error::TooLarge(_))));
    // A noisy full DVD frame does not fit DVD-Video's unit size.
    let mut noisy = spu(0, 0, 720, 576, 1);
    noisy.pixels.iter_mut().enumerate().for_each(|(i, p)| *p = (i % 4) as u8);
    assert!(matches!(encode_spu(&noisy), Err(Error::TooLarge(_))));
}

#[test]
fn colour_and_contrast_changes_per_pixel_are_refused() {
    let mut bytes = encode_spu(&spu(0, 0, 8, 4, 3)).expect("encodes");
    let table = usize::from(u16::from_be_bytes([bytes[2], bytes[3]]));
    // The first command after the sequence's delay and next offset.
    bytes[table + 4] = 0x07;
    assert!(matches!(decode_spu(&bytes), Err(Error::Unsupported(_))));
}

#[test]
fn a_control_sequence_without_its_end_command_is_refused() {
    // A stop delay of 0xFF00: the stop sequence starts with the byte of the end command.
    let unit = Spu { stop: Some(0xFF00), ..spu(0, 0, 8, 2, 37) };
    let mut bytes = encode_spu(&unit).expect("encodes");
    assert_eq!(decode_spu(&bytes).expect("decodes"), unit);
    // The start sequence is 24 bytes and ends with its end command: make that a second start.
    let end = usize::from(u16::from_be_bytes([bytes[2], bytes[3]])) + 23;
    assert_eq!(&bytes[end..end + 2], &[0xFF, 0xFF]);
    bytes[end] = 0x01;
    assert!(matches!(decode_spu(&bytes), Err(Error::Truncated(_))));
}

fn palette() -> [[u8; 3]; 16] {
    let mut p = [[0u8; 3]; 16];
    for (i, c) in p.iter_mut().enumerate() {
        let v = (i * 16) as u8;
        *c = [v, 255 - v, (i * 37 % 256) as u8];
    }
    p[1] = [255, 255, 255];
    p[2] = [20, 20, 20];
    p[3] = [255, 200, 0];
    p
}

fn sample_pair() -> VobSub {
    let mut big = spu(0, 300, 720, 120, 9);
    // Fine detail, so the unit spans several 2048-byte packs.
    for (i, p) in big.pixels.iter_mut().enumerate() {
        if (i / 3) % 5 == 0 {
            *p = ((i / 7) % 4) as u8;
        }
    }
    big.stop = None;
    VobSub {
        width: 720,
        height: 480,
        palette: palette(),
        streams: vec![
            VobSubStream {
                language: "en".into(),
                index: 0,
                pictures: vec![
                    SubPicture { time: ms(1000), spu: spu(100, 380, 300, 40, 5) },
                    SubPicture { time: ms(3000), spu: big },
                    SubPicture { time: ms(5000), spu: Spu { forced: true, start: 2, ..spu(10, 20, 33, 7, 6) } },
                ],
            },
            VobSubStream { language: "ja".into(), index: 3, pictures: vec![SubPicture { time: ms(2000), spu: spu(5, 5, 64, 16, 8) }] },
        ],
        warnings: Vec::new(),
    }
}

#[test]
fn a_pair_round_trips_through_its_idx_and_sub() {
    let pair = sample_pair();
    let (idx, sub) = write_pair(&pair).expect("writes");
    let index = parse_idx(idx.as_bytes()).expect("parses");
    let positions: Vec<u64> = index.streams[0].entries.iter().map(|e| e.filepos).collect();
    assert!(positions[2] - positions[1] > 2 * 2048, "the large unit spans several packs: {positions:?}");
    assert_eq!(sub.len() % 2048, 0);
    assert_eq!(read_pair(idx.as_bytes(), &sub).expect("reads"), pair);
}

#[test]
fn a_track_takes_its_colours_from_the_palette_and_its_times_from_the_delays() {
    let track: BitmapTrack = sample_pair().track(0).expect("stream 0");
    assert_eq!((track.width, track.height, track.language.as_deref()), (720, 480, Some("en")));
    let first = &track.cues[0];
    assert_eq!(first.start, ms(1000));
    assert_eq!(first.end, Some(ms(1000) + delay_to_tick(88)));
    let bitmap = &first.bitmaps[0];
    assert_eq!((bitmap.x, bitmap.y, bitmap.width, bitmap.height), (100, 380, 300, 40));
    assert_eq!(bitmap.palette[0].a, 0, "contrast 0 is transparent");
    assert_eq!(bitmap.palette[1], Rgba::new(255, 255, 255, 255));
    assert_eq!(bitmap.palette[3], Rgba::new(255, 200, 0, 255));
    // The second unit has no stop: it lasts until the third starts, which is delayed and forced.
    let third_start = ms(5000) + delay_to_tick(2);
    assert_eq!(track.cues[1].end, Some(third_start));
    assert_eq!((track.cues[2].start, track.cues[2].forced), (third_start, true));
}

#[test]
fn a_hand_written_idx_reads_its_streams_and_reports_what_it_does_not_apply() {
    let text = "\u{feff}# VobSub index file, v7 (do not modify this line!)\r\n\
        # Settings\r\nsize: 720x576\r\norg: 0, 0\r\nscale: 100%, 100%\r\nalpha: 100%\r\nfadein/out: 50, 50\r\n\
        palette: 000000, ffffff, 808080, 0000ff, 00ff00, ff0000, 111111, 222222, 333333, 444444, 555555, 666666, 777777, 888888, 999999, aaaaaa\r\n\
        time offset: 250\r\n\r\nid: de, index: 1\r\n# a comment\r\ntimestamp: 00:01:02:345, filepos: 00000a800\r\n\
        delay: 00:00:01:000\r\ntimestamp: 01:00:00:001, filepos: 000001000\r\n";
    let idx = parse_idx(text.as_bytes()).expect("parses");
    assert_eq!((idx.width, idx.height), (720, 576));
    assert_eq!(idx.palette[3], [0, 0, 255]);
    assert_eq!(idx.streams.len(), 1);
    let stream = &idx.streams[0];
    assert_eq!((stream.language.as_str(), stream.index), ("de", 1));
    assert_eq!(stream.entries[0].time, ms(62_345));
    assert_eq!(stream.entries[0].filepos, 0xa800);
    assert_eq!(stream.entries[1].time, ms(3_600_001));
    assert_eq!(idx.warnings.len(), 2, "time offset and delay: {:?}", idx.warnings);
    assert!(matches!(parse_idx(b"size: 720x480\n"), Err(Error::Invalid(_))), "no signature line");
}

#[test]
fn a_stream_number_has_one_stream() {
    let mut text = String::from("# VobSub index file, v7 (do not modify this line!)\nsize: 720x480\n");
    text += "id: en, index: 0\ntimestamp: 00:00:01:000, filepos: 000000000\n";
    text += "id: ja, index: 3\ntimestamp: 00:00:02:000, filepos: 000000800\n";
    text += "id: de, index: 0\ntimestamp: 00:00:03:000, filepos: 000001000\n";
    // Many more declarations of the same numbers, without timestamps.
    for i in 0..10_000 {
        text += &format!("id: --, index: {}\n", i % 32);
    }
    let idx = parse_idx(text.as_bytes()).expect("parses");
    assert_eq!(idx.streams.len(), 32);
    let first = &idx.streams[0];
    assert_eq!((first.language.as_str(), first.index), ("en", 0));
    let times: Vec<Tick> = first.entries.iter().map(|e| e.time).collect();
    assert_eq!(times, [ms(1000), ms(3000)], "the second declaration of stream 0 continues it");
    // A pair whose streams share a number does not write.
    let mut pair = sample_pair();
    pair.streams[1].index = pair.streams[0].index;
    assert!(matches!(write_pair(&pair), Err(Error::Invalid(_))));
}

#[test]
fn units_missing_from_the_sub_or_not_decodable_are_skipped_with_a_warning() {
    let pair = sample_pair();
    let (idx, mut sub) = write_pair(&pair).expect("writes");
    // Point the last entry of stream 0 past the end of the .sub file, and break the first unit.
    let idx = idx.replacen("timestamp: 00:00:05:000, filepos: ", "timestamp: 00:00:05:000, filepos: f", 1);
    // The first unit follows the pack header (14 bytes), the system header (15), its PES header
    // with a time stamp (14) and the sub-stream id.
    let first = 14 + 15 + 14 + 1;
    let table = first + usize::from(u16::from_be_bytes([sub[first + 2], sub[first + 3]]));
    sub[table + 4] = 0x07;
    let read = read_pair(idx.as_bytes(), &sub).expect("reads");
    assert_eq!(read.streams[0].pictures.len(), 1);
    assert_eq!(read.streams[0].pictures[0], pair.streams[0].pictures[1]);
    assert_eq!(read.warnings.len(), 2, "{:?}", read.warnings);
}

/// A private stream 1 PES packet of subpicture stream 0 with a time stamp.
fn pes(pts_90k: u64, payload: &[u8]) -> Vec<u8> {
    let t = pts_90k;
    let mut out = vec![0, 0, 1, 0xBD];
    out.extend_from_slice(&((3 + 5 + 1 + payload.len()) as u16).to_be_bytes());
    out.extend_from_slice(&[0x81, 0x80, 5]);
    out.extend_from_slice(&[
        0x21 | (((t >> 30) & 7) << 1) as u8,
        (t >> 22) as u8,
        0x01 | (((t >> 15) & 0x7F) << 1) as u8,
        (t >> 7) as u8,
        0x01 | ((t & 0x7F) << 1) as u8,
    ]);
    out.push(0x20);
    out.extend_from_slice(payload);
    out
}

#[test]
fn a_packet_with_the_forbidden_time_stamp_flags_does_not_continue_a_unit() {
    let big = encode_spu(&sample_pair().streams[0].pictures[1].spu).expect("encodes");
    let (mut sub, _) = craft_captions::vobsub::write_sub(&[(0, ms(1000), &big)]).expect("writes");
    assert_eq!(scan_sub(&sub).expect("scans").0.len(), 1);
    // The second pack's packet continues the unit. After the pack header, its PES header's start
    // code, length and first flags byte comes the byte that starts with PTS_DTS_flags.
    let flags = 2048 + 14 + 7;
    assert_eq!(sub[flags], 0x00);
    // '01', which H.222.0 forbids: the packet is not read, so the unit is cut off.
    sub[flags] = 0x40;
    let (units, warnings) = scan_sub(&sub).expect("scans");
    assert!(units.is_empty(), "{} units", units.len());
    assert_eq!(warnings.len(), 1, "{warnings:?}");
}

#[test]
fn a_repeated_time_stamp_continues_a_unit_unless_a_new_unit_starts() {
    let pictures = &sample_pair().streams[0].pictures;
    let (big, small) = (encode_spu(&pictures[1].spu).expect("encodes"), encode_spu(&pictures[0].spu).expect("encodes"));
    let (written, _) = craft_captions::vobsub::write_sub(&[(0, ms(1000), &small)]).expect("writes");
    // Packets of stream 0 after one pack header, every one with the same time stamp: the units
    // read (by name) and the number of warnings.
    let scan = |payloads: &[&[u8]]| {
        let mut sub = written[..14].to_vec();
        for payload in payloads {
            sub.extend(pes(90_000, payload));
        }
        let (units, warnings) = scan_sub(&sub).expect("scans");
        let name = |data: &Vec<u8>| [("large", &big), ("small", &small)].into_iter().find(|(_, u)| *u == data).map_or("other", |(n, _)| n);
        (units.iter().map(|u| name(&u.data)).collect::<Vec<_>>(), warnings.len())
    };
    let (head, tail) = big.split_at(1000);
    assert!(small.len() < tail.len());
    assert_eq!(scan(&[head, tail]), (vec!["large"], 0), "a packet that repeats the time stamp continues the unit");
    // The rest of the large unit is missing, and a unit with its time stamp follows: the large
    // unit is cut off, the next one read.
    assert_eq!(scan(&[head, &small]), (vec!["small"], 1), "a whole unit in one packet");
    assert_eq!(scan(&[head, head, tail]), (vec!["large"], 1), "the same unit again");
    let (most, _) = big.split_at(big.len() - 10);
    let (small_head, small_tail) = small.split_at(small.len() / 2);
    assert_eq!(scan(&[most, small_head, small_tail]), (vec!["small"], 1), "more bytes than the large unit misses");
}

#[test]
fn two_units_in_one_pack_go_to_their_two_entries() {
    let (a, b) = (spu(0, 0, 16, 4, 31), spu(8, 8, 16, 4, 32));
    let (written, _) = craft_captions::vobsub::write_sub(&[(0, ms(1000), &encode_spu(&a).expect("encodes"))]).expect("writes");
    let mut sub = written[..14].to_vec();
    sub.extend(pes(90_000, &encode_spu(&a).expect("encodes")));
    sub.extend(pes(180_000, &encode_spu(&b).expect("encodes")));
    let idx = "# VobSub index file, v7 (do not modify this line!)
size: 720x480
id: en, index: 0
        timestamp: 00:00:01:000, filepos: 000000000
timestamp: 00:00:02:000, filepos: 000000000
";
    let read = read_pair(idx.as_bytes(), &sub).expect("reads");
    let spus: Vec<&Spu> = read.streams[0].pictures.iter().map(|p| &p.spu).collect();
    assert_eq!(spus, [&a, &b], "{:?}", read.warnings);
}

#[test]
fn entries_whose_unit_is_missing_do_not_take_a_later_entrys_unit() {
    let (a, b) = (spu(0, 0, 16, 4, 33), spu(8, 8, 16, 4, 34));
    let (a_bytes, b_bytes) = (encode_spu(&a).expect("encodes"), encode_spu(&b).expect("encodes"));
    let (sub, positions) = craft_captions::vobsub::write_sub(&[(0, ms(1000), &a_bytes), (0, ms(3000), &b_bytes)]).expect("writes");
    assert_eq!(positions, [0, 2048]);
    // Two entries point inside the first pack, where no unit starts; the third owns the second unit.
    let idx = "# VobSub index file, v7 (do not modify this line!)
size: 720x480
id: en, index: 0
        timestamp: 00:00:01:000, filepos: 000000400
timestamp: 00:00:02:000, filepos: 000000400
        timestamp: 00:00:03:000, filepos: 000000800
";
    let read = read_pair(idx.as_bytes(), &sub).expect("reads");
    let pictures: Vec<(Tick, &Spu)> = read.streams[0].pictures.iter().map(|p| (p.time, &p.spu)).collect();
    assert_eq!(pictures, [(ms(3000), &b)], "{:?}", read.warnings);
    assert_eq!(read.warnings.len(), 2);
    // Positions out of order: the second entry points past the third's unit, which is still the
    // third entry's.
    let idx = idx.replacen("02:000, filepos: 000000400", "02:000, filepos: 000001000", 1);
    let read = read_pair(idx.as_bytes(), &sub).expect("reads");
    let pictures: Vec<(Tick, &Spu)> = read.streams[0].pictures.iter().map(|p| (p.time, &p.spu)).collect();
    assert_eq!(pictures, [(ms(3000), &b)], "{:?}", read.warnings);
    assert_eq!(read.warnings.len(), 2);
}

#[test]
fn a_field_that_runs_short_does_not_borrow_the_next_fields_data() {
    // Eight pixels of value 1 on two lines: one byte per field, the top field's then the bottom's.
    let unit = Spu { pixels: vec![1; 16], ..spu(0, 0, 8, 2, 35) };
    let mut bytes = encode_spu(&unit).expect("encodes");
    assert_eq!(&bytes[4..6], &[0x21, 0x21]);
    assert_eq!(decode_spu(&bytes).expect("decodes"), unit);
    // Two one-pixel runs: the top line then needs more than its field holds.
    bytes[4] = 0x55;
    assert!(matches!(decode_spu(&bytes), Err(Error::Truncated(_))));
}

#[test]
fn a_one_line_field_that_runs_short_does_not_read_the_control_sequences() {
    // One line of eight pixels of value 1: one byte of pixel data, then the control table.
    let unit = Spu { pixels: vec![1; 8], ..spu(0, 0, 8, 1, 36) };
    let mut bytes = encode_spu(&unit).expect("encodes");
    assert_eq!(&bytes[2..5], &[0, 5, 0x21]);
    // The pixel data address command follows the delay, the next offset and the colour, contrast
    // and area commands. The bottom field has no lines: point its address past the table.
    let fields = 5 + 4 + 3 + 3 + 7;
    assert_eq!(&bytes[fields..fields + 5], &[0x06, 0, 4, 0, 5]);
    let past = u16::try_from(bytes.len() - 1).expect("small unit");
    bytes[fields + 3..fields + 5].copy_from_slice(&past.to_be_bytes());
    assert_eq!(decode_spu(&bytes).expect("decodes"), unit);
    // Two one-pixel runs: the line then needs more than the data before the table holds.
    bytes[4] = 0x55;
    assert!(matches!(decode_spu(&bytes), Err(Error::Truncated(_))));
}

#[test]
fn hostile_units_and_pairs_never_panic() {
    let unit = encode_spu(&spu(3, 4, 40, 9, 11)).expect("encodes");
    craft_media_testkit::hostile::hammer("vobsub unit", &unit, 20_000, |d| {
        let _ = decode_spu(d);
    });
    let (idx, sub) = write_pair(&sample_pair()).expect("writes");
    let idx = std::sync::Arc::new(idx);
    let text = idx.clone();
    craft_media_testkit::hostile::hammer("vobsub sub", &sub[..4096], 5_000, move |d| {
        let _ = scan_sub(d);
        let _ = read_pair(text.as_bytes(), d);
    });
    let sub = std::sync::Arc::new(sub);
    craft_media_testkit::hostile::hammer("vobsub idx", idx.as_bytes(), 10_000, move |d| {
        let _ = read_pair(d, &sub);
    });
}

// --- ffmpeg as the reference ------------------------------------------------------------------

fn ffmpeg_run(ff: &Path, args: &[&str]) {
    let out = Command::new(ff).args(["-v", "error", "-nostdin", "-y"]).args(args).output().expect("run ffmpeg");
    assert!(out.status.success(), "ffmpeg {args:?}: {}", String::from_utf8_lossy(&out.stderr));
}

fn path(p: &Path) -> &str {
    p.to_str().expect("utf-8 path")
}

/// Two opaque cues on a 720 × 480 frame: white and yellow text-like blocks over a dark outline.
fn oracle_pair() -> VobSub {
    let mut a = spu(80, 360, 400, 48, 21);
    a.stop = Some(tick_delay(ms(1000)));
    // Fine detail, so the unit takes several packets in either muxer's stream.
    for (i, p) in a.pixels.iter_mut().enumerate() {
        if (i / 2) % 3 == 0 {
            *p = ((i / 5) % 3 + 1) as u8;
        }
    }
    let mut b = spu(200, 40, 160, 30, 22);
    b.colors = [0, 3, 2, 1];
    b.stop = Some(tick_delay(ms(1000)));
    VobSub {
        width: 720,
        height: 480,
        palette: palette(),
        streams: vec![VobSubStream {
            language: "en".into(),
            index: 0,
            pictures: vec![SubPicture { time: ms(1000), spu: a }, SubPicture { time: ms(3000), spu: b }],
        }],
        warnings: Vec::new(),
    }
}

fn tick_delay(t: Tick) -> u16 {
    craft_captions::vobsub::tick_to_delay(t)
}

/// The colour the frame shows at `x`, `y` with `track`'s cue at `t` drawn over black.
fn expected_pixel(track: &BitmapTrack, t: Tick, x: u16, y: u16) -> [u8; 3] {
    let shown = track.cues.iter().find(|c| c.start <= t && c.end.is_none_or(|e| t < e));
    let Some(cue) = shown else { return [0, 0, 0] };
    for b in &cue.bitmaps {
        if x >= b.x
            && y >= b.y
            && let Some(c) = b.color(x - b.x, y - b.y)
        {
            let mix = |v: u8| ((u16::from(v) * u16::from(c.a) + 127) / 255) as u8;
            return [mix(c.r), mix(c.g), mix(c.b)];
        }
    }
    [0, 0, 0]
}

#[test]
fn ffmpeg_shows_our_pair_at_its_times_in_its_colours() {
    let Some(ff) = craft_media_testkit::ffmpeg() else { return };
    let dir = craft_media_testkit::private_dir("captions-vobsub-overlay");
    let pair = oracle_pair();
    let (idx, sub) = write_pair(&pair).expect("writes");
    std::fs::write(dir.join("ours.idx"), idx).expect("write idx");
    std::fs::write(dir.join("ours.sub"), sub).expect("write sub");
    let raw = dir.join("frames.rgb");
    ffmpeg_run(
        &ff,
        &[
            "-f",
            "lavfi",
            "-i",
            "color=c=black:s=720x480:r=25:d=5,format=rgb24",
            "-i",
            path(&dir.join("ours.idx")),
            "-filter_complex",
            "[0:v][1:s]overlay=format=rgb,format=rgb24",
            "-f",
            "rawvideo",
            path(&raw),
        ],
    );
    let frames = std::fs::read(&raw).expect("frames");
    let _ = std::fs::remove_dir_all(&dir);
    let track = pair.track(0).expect("track");
    let frame_size = 720 * 480 * 3;
    // Frames well inside and outside the cues (25 fps).
    for frame in [10usize, 30, 40, 60, 80, 90, 110] {
        let t = Tick::from_units(frame as i64, 25);
        let image = frames.get(frame * frame_size..(frame + 1) * frame_size).expect("frame");
        let (mut wrong, mut lit) = (0usize, 0usize);
        for y in 0..480u16 {
            for x in 0..720u16 {
                let i = (usize::from(y) * 720 + usize::from(x)) * 3;
                let want = expected_pixel(&track, t, x, y);
                let got = [image[i], image[i + 1], image[i + 2]];
                if want.iter().zip(got).any(|(&w, g)| w.abs_diff(g) > 2) {
                    wrong += 1;
                }
                lit += usize::from(want != [0, 0, 0]);
            }
        }
        assert_eq!(wrong, 0, "frame {frame}: {wrong} pixels differ from our own reading");
        let inside = track.cues.iter().any(|c| c.start <= t && c.end.is_none_or(|e| t < e));
        assert_eq!(lit > 0, inside, "frame {frame}: a cue shows exactly while one is due");
    }
}

#[test]
fn we_read_the_units_ffmpeg_encodes_from_our_pair() {
    let Some(ff) = craft_media_testkit::ffmpeg() else { return };
    let dir = craft_media_testkit::private_dir("captions-vobsub-reencode");
    let pair = oracle_pair();
    let (idx, sub) = write_pair(&pair).expect("writes");
    std::fs::write(dir.join("ours.idx"), idx).expect("write idx");
    std::fs::write(dir.join("ours.sub"), sub).expect("write sub");
    let vob = dir.join("theirs.vob");
    ffmpeg_run(&ff, &["-i", path(&dir.join("ours.idx")), "-c:s", "dvdsub", "-f", "vob", path(&vob)]);
    let bytes = std::fs::read(&vob).expect("vob");
    let _ = std::fs::remove_dir_all(&dir);
    let (units, warnings) = scan_sub(&bytes).expect("scans");
    assert!(warnings.is_empty(), "{warnings:?}");
    assert!(units[0].data.len() > 4096, "the first unit spans packets: {} bytes", units[0].data.len());
    let decoded: Vec<(Tick, Spu)> = units.iter().map(|u| (u.pts.expect("time stamp"), decode_spu(&u.data).expect("ffmpeg's unit decodes"))).collect();
    let ours = &pair.streams[0].pictures;
    assert_eq!(decoded.len(), ours.len());
    for ((pts, theirs), mine) in decoded.iter().zip(ours) {
        let start = *pts + delay_to_tick(theirs.start);
        assert!((start - mine.time).abs() < ms(12), "start {start:?} vs {:?}", mine.time);
        // Which pixels are visible, on the frame: ffmpeg may crop the picture to them.
        for y in 0..480u16 {
            for x in 0..720u16 {
                let visible = |s: &Spu| {
                    x >= s.x && y >= s.y && x - s.x < s.width && y - s.y < s.height && {
                        let p = s.pixels[usize::from(y - s.y) * usize::from(s.width) + usize::from(x - s.x)];
                        s.contrast[usize::from(p)] > 0
                    }
                };
                assert_eq!(visible(theirs), visible(&mine.spu), "pixel {x}, {y} at {:?}", mine.time);
            }
        }
    }
}
