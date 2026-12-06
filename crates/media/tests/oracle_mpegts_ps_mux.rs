//! Oracle tests of the program stream writer (skipped without ffmpeg/ffprobe): ffmpeg-made MPEG-2
//! video, AC-3 and MP2, and LPCM made here, written as a DVD-style program stream. ffprobe reads
//! every stream with its codec and every frame with its timestamps, and ffmpeg decodes the whole
//! file without an error and the LPCM to the samples written.
// Test code: a failed unwrap is a failed test.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use super::common;

use craft_media::mpegts::mux::ps::{BufferBound, CallerPack, Codec, Config, Frame, LpcmFormat, Muxer, Stream};
use craft_media::mpegts::{self, Codec as Demuxed};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Stereo audio with different content per channel.
const NOISE: &str = "aevalsrc=exprs=0.3*sin(2*PI*441*t)+0.1*sin(2*PI*3100*t)|0.25*sin(2*PI*660*t)+0.1*sin(2*PI*(500+4000*t)*t):s=48000";

/// 3 s of 720x576 MPEG-2 video at 25 frame/s in GOPs of 12 with B pictures (VBV of Main Level),
/// AC-3 at 192 kbit/s and MP2 at 224 kbit/s, in a transport stream.
fn source() -> Option<PathBuf> {
    let ffmpeg = common::ffmpeg_or_skip("program stream writer oracle")?;
    let out = common::fixtures_dir("mpegts").join("ps_mux_source.ts");
    common::fixtures::generate(&out, |tmp: &Path| {
        Command::new(&ffmpeg)
            .args(["-v", "error", "-y", "-nostdin", "-f", "lavfi", "-i", "testsrc2=size=720x576:rate=25", "-f", "lavfi", "-i", NOISE])
            .args(["-t", "3", "-map", "0:v", "-map", "1:a", "-map", "1:a"])
            .args(["-c:v", "mpeg2video", "-b:v", "5M", "-maxrate", "8M", "-bufsize", "1835008", "-g", "12", "-bf", "2"])
            .args(["-c:a:0", "ac3", "-b:a:0", "192k", "-c:a:1", "mp2", "-b:a:1", "224k", "-f", "mpegts"])
            .arg(tmp)
            .status()
            .is_ok_and(|s| s.success())
    })
}

struct Item {
    stream: usize,
    data: Vec<u8>,
    pts: i64,
    dts: i64,
    key: bool,
}

/// The source's frames as items of streams 0 (video), 1 (AC-3) and 2 (MP2), and LPCM made here
/// as stream 3: 48 kHz 16-bit stereo, big-endian, in runs of 20 frames (1/30 s).
fn items(ts: &[u8]) -> (Vec<Item>, Vec<u8>) {
    let file = mpegts::open(ts).unwrap();
    let mut items = Vec::new();
    for (stream, codec, step) in [(0, Demuxed::Mpeg2Video, 0), (1, Demuxed::Ac3, 2880), (2, Demuxed::MpegAudio, 2160)] {
        let k = file.streams.iter().position(|s| s.codec == codec).unwrap();
        let mut next = None;
        for (n, u) in file.streams[k].units.iter().enumerate() {
            // ffmpeg puts several audio frames in a PES packet: the others follow at a frame each
            let pts = u.pts.or(next).unwrap();
            next = Some(pts + step);
            items.push(Item { stream, data: file.read_unit(ts, k, n).unwrap(), pts, dts: u.dts.unwrap_or(pts), key: u.key });
        }
    }
    let start = items.iter().filter(|i| i.stream == 0).map(|i| i.pts).min().unwrap();
    let mut samples = Vec::new();
    for n in 0..48_000 * 3 {
        let t = n as f64 / 48_000.0;
        for (f, a) in [(440.0, 0.3), (660.0, 0.25)] {
            let v = (a * (2.0 * std::f64::consts::PI * f * t).sin() * 32767.0) as i16;
            samples.extend_from_slice(&v.to_be_bytes());
        }
    }
    for (n, run) in samples.chunks(20 * 320).enumerate() {
        let pts = start + n as i64 * 3000;
        items.push(Item { stream: 3, data: run.to_vec(), pts, dts: pts, key: true });
    }
    items.sort_by_key(|i| i.dts);
    (items, samples)
}

fn streams() -> [Stream; 4] {
    [
        Stream::new(Codec::Mpeg2Video, 0),
        Stream::new(Codec::Ac3, 0),
        Stream::new(Codec::MpegAudio, 0),
        Stream::new(Codec::Lpcm(LpcmFormat { sample_rate: 48_000, channels: 2, bits: 16 }), 0),
    ]
}

/// Writes `items` as a program stream; with `nav`, every GOP starts with a caller pack of two
/// private stream 2 packets, as a DVD-Video navigation pack.
fn write(items: &[Item], nav: bool) -> Vec<u8> {
    let cfg = if nav {
        Config {
            bounds: Some(vec![
                BufferBound { stream_id: 0xB9, size: 232_448 },
                BufferBound { stream_id: 0xB8, size: 4096 },
                BufferBound { stream_id: 0xBD, size: 65_536 },
                BufferBound { stream_id: 0xBF, size: 2048 },
            ]),
            ..Config::default()
        }
    } else {
        Config::default()
    };
    let mut pack = Vec::new();
    for (id, len) in [(0u8, 980usize), (1, 1018)] {
        pack.extend_from_slice(&[0, 0, 1, 0xBF, (len >> 8) as u8, len as u8, id]);
        pack.resize(pack.len() + len - 1, 0);
    }
    let mut m = Muxer::new(Vec::new(), cfg, &streams()).unwrap();
    for i in items {
        let pack_before = (nav && i.stream == 0 && i.key).then_some(CallerPack { system_header: true, data: &pack });
        m.write_frame(i.stream, &Frame { data: &i.data, pts: i.pts, dts: (i.dts != i.pts).then_some(i.dts), pack_before }).unwrap();
    }
    m.finish().unwrap()
}

/// ffprobe's packets of the stream with this codec name: (pts, dts, size).
fn packets(streams: &[Value], packets: &[Value], codec: &str) -> Vec<(Option<i64>, Option<i64>, i64)> {
    let s = streams.iter().find(|s| s["codec_name"] == codec).unwrap_or_else(|| panic!("ffprobe has no {codec} stream"));
    let index = common::int(&s["index"]);
    packets
        .iter()
        .filter(|p| common::int(&p["stream_index"]) == index)
        .map(|p| (common::int(&p["pts"]), common::int(&p["dts"]), common::int(&p["size"]).unwrap()))
        .collect()
}

#[test]
fn ffprobe_reads_every_stream_and_timestamp() {
    let Some(src) = source() else { return };
    let (items, samples) = items(&std::fs::read(src).unwrap());
    let dir = common::private_dir("ps-mux-oracle");
    let path = dir.join("dvd.mpg");
    std::fs::write(&path, write(&items, false)).unwrap();
    let (Some(streams), Some(all)) = (common::streams(&path), common::packets(&path)) else { return };
    let mut names: Vec<&str> = streams.iter().filter_map(|s| s["codec_name"].as_str()).collect();
    names.sort_unstable();
    assert_eq!(names, ["ac3", "mp2", "mpeg2video", "pcm_dvd"]);
    let pcm = streams.iter().find(|s| s["codec_name"] == "pcm_dvd").unwrap();
    assert_eq!((common::int(&pcm["sample_rate"]), common::int(&pcm["channels"])), (Some(48_000), Some(2)));

    let mine = |stream: usize| items.iter().filter(move |i| i.stream == stream);
    // every picture with both of its timestamps, in decoding order
    let video: Vec<(Option<i64>, Option<i64>)> = packets(&streams, &all, "mpeg2video").iter().map(|p| (p.0, p.1)).collect();
    assert_eq!(video, mine(0).map(|i| (Some(i.pts), Some(i.dts))).collect::<Vec<_>>());
    // every audio frame, with its size and time
    for (stream, codec) in [(1, "ac3"), (2, "mp2")] {
        let theirs: Vec<(Option<i64>, i64)> = packets(&streams, &all, codec).iter().map(|p| (p.0, p.2)).collect();
        assert_eq!(theirs, mine(stream).map(|i| (Some(i.pts), i.data.len() as i64)).collect::<Vec<_>>(), "{codec}");
    }
    // LPCM: ffprobe's packets keep the three format bytes after the sub-stream header
    let lpcm = packets(&streams, &all, "pcm_dvd");
    assert_eq!(lpcm[0].0, mine(3).next().map(|i| i.pts));
    assert_eq!(lpcm.iter().map(|p| p.2 as usize - 3).sum::<usize>(), samples.len());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn ffmpeg_decodes_every_stream_without_errors() {
    let Some(src) = source() else { return };
    let (items, samples) = items(&std::fs::read(src).unwrap());
    let dir = common::private_dir("ps-mux-decode");
    for nav in [false, true] {
        let path = dir.join(if nav { "nav.vob" } else { "plain.vob" });
        std::fs::write(&path, write(&items, nav)).unwrap();
        let Some(errors) = common::ffmpeg_decode_errors(&path) else { return };
        assert!(errors.trim().is_empty(), "nav {nav}: {errors}");
        // the LPCM stream decodes to the samples written
        let decoded = decode_lpcm(&path);
        assert_eq!(decoded.len(), samples.len(), "nav {nav}: LPCM length");
        assert!(decoded == samples, "nav {nav}: the LPCM decodes to other samples");
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

/// The pcm_dvd stream of `path`, decoded by ffmpeg to 16-bit big-endian samples.
fn decode_lpcm(path: &Path) -> Vec<u8> {
    let streams = common::streams(path).unwrap();
    let index = streams.iter().find(|s| s["codec_name"] == "pcm_dvd").and_then(|s| common::int(&s["index"])).unwrap();
    let o = Command::new(common::tool("ffmpeg").unwrap())
        .args(["-v", "error", "-nostdin", "-i"])
        .arg(path)
        .args(["-map", &format!("0:{index}"), "-f", "s16be", "-"])
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    o.stdout
}
