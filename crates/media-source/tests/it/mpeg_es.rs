//! MPEG-1/2 video elementary streams through `MpegEsSource`. Streams come from craft-video's
//! MPEG-2 encoder (always) and from ffmpeg (an external generator and reference decoder, skipped
//! when it is not installed).

use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, PoisonError};

use craft_frame::{PixelData, VideoFrame};
use craft_media::ByteSource;
use craft_media_source::mpeg_es::{MpegEsSource, reader_opener};
use craft_media_source::{FrameRequest, MediaSource, SharedBytes, open_reader};
use craft_time::{FrameRate, Tick};
use craft_video::mpeg2::{Decoder, Encoder, EncoderConfig, Picture, RateControl, YuvFrame, access_units};

type TestResult<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;

/// Bytes that record every read.
struct Counted {
    bytes: Vec<u8>,
    reads: Mutex<Vec<(u64, usize)>>,
}

impl Counted {
    fn new(bytes: Vec<u8>) -> Arc<Self> {
        Arc::new(Self { bytes, reads: Mutex::new(Vec::new()) })
    }

    fn take_reads(&self) -> Vec<(u64, usize)> {
        std::mem::take(&mut *self.reads.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

impl ByteSource for Counted {
    fn len(&self) -> u64 {
        self.bytes.len() as u64
    }

    fn read_at(&self, offset: u64, out: &mut [u8]) -> io::Result<()> {
        self.reads.lock().unwrap_or_else(PoisonError::into_inner).push((offset, out.len()));
        self.bytes.as_slice().read_at(offset, out)
    }
}

/// Deterministic xorshift.
struct Rng(u32);

impl Rng {
    fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0
    }
}

/// `frames` 4:2:0 pictures from craft-video's encoder, a pattern moving a few samples a frame or
/// noise: the coded pictures in stream order, each with whether it is an I picture.
fn encode_pictures(cfg: EncoderConfig, frames: u32, noise: bool) -> Vec<(bool, Vec<u8>)> {
    let (w, h) = (cfg.width as usize, cfg.height as usize);
    let mut enc = Encoder::new(cfg).unwrap();
    let mut out = Vec::new();
    let mut rng = Rng(0x2545_F491);
    for t in 0..frames as usize {
        let mut plane = |w: usize, h: usize, k: usize| -> Vec<u8> {
            (0..w * h)
                .map(|i| if noise { rng.next() as u8 } else { (((i % w) + 3 * t + k) ^ ((i / w) + 2 * t)) as u8 & 0xF8 | (16 * k) as u8 })
                .collect()
        };
        let (y, cb, cr) = (plane(w, h, 0), plane(w / 2, h / 2, 1), plane(w / 2, h / 2, 2));
        let frame = YuvFrame { y: &y, cb: &cb, cr: &cr, y_stride: w, c_stride: w / 2 };
        out.extend(enc.encode(&frame, t as i64).unwrap().into_iter().map(|p| (p.keyframe, p.data)));
    }
    out.extend(enc.flush().into_iter().map(|p| (p.keyframe, p.data)));
    out.push((false, enc.end_of_sequence().to_vec()));
    out
}

/// The elementary stream of [`encode_pictures`].
fn encode(cfg: EncoderConfig, frames: u32, noise: bool) -> Vec<u8> {
    encode_pictures(cfg, frames, noise).into_iter().flat_map(|(_, data)| data).collect()
}

/// Open GOPs of six pictures, two B pictures between references, 25 fps.
fn open_gops(w: u32, h: u32) -> EncoderConfig {
    let mut cfg = EncoderConfig::new(w, h, 25, 1);
    cfg.gop_size = 6;
    cfg.b_pictures = 2;
    cfg.closed_gop = false;
    cfg
}

/// Every picture of `es`, decoded in stream order, in display order.
fn sequential(es: &[u8]) -> Vec<Picture> {
    let mut dec = Decoder::new();
    let mut out = Vec::new();
    for (i, r) in access_units(es).into_iter().enumerate() {
        out.extend(dec.decode(&es[r], i as i64).unwrap());
    }
    out.extend(dec.flush());
    out
}

fn planes(frame: &VideoFrame) -> [&[u8]; 3] {
    match &frame.data {
        PixelData::Yuv8 { planes, .. } => planes.each_ref().map(|p| p.as_slice()),
        _ => panic!("expected 8-bit Y'CbCr, got {}", frame.format_label()),
    }
}

fn open(name: &str, bytes: SharedBytes) -> TestResult<Arc<dyn MediaSource>> {
    Ok(open_reader(name, bytes, &[reader_opener], &[])?)
}

#[test]
fn requests_in_any_order_give_the_pictures_sequential_decoding_gives() -> TestResult {
    let es = encode(open_gops(64, 48), 36, false);
    let reference = sequential(&es);
    assert_eq!(reference.len(), 36);
    let source = open("moving.m2v", Arc::new(es))?;
    let info = source.info();
    let video = info.video.as_ref().ok_or("no video")?;
    assert_eq!((video.width, video.height, video.frame_rate, info.duration), (64, 48, FrameRate::FPS_25, FrameRate::FPS_25.tick_of(36)));
    assert!(!info.has_audio() && source.audio(0, 16, 48_000).is_err());
    // first the B pictures shown before the I pictures of open GOPs (they need the GOP before),
    // a P picture and then a B picture that decoding it passed over, then backwards, then a
    // shuffle, then one frame time at a time
    let mut order = vec![10, 4, 5, 15, 13, 35, 34, 33, 30, 29, 18, 17, 12, 11, 6, 1, 0];
    let mut rng = Rng(7);
    order.extend((0..24).map(|_| rng.next() as usize % 36));
    order.extend(0..36);
    for d in order {
        for time in [FrameRate::FPS_25.tick_of(d as i64), Tick(FrameRate::FPS_25.tick_of(d as i64 + 1).0 - 1)] {
            let frame = source.video_frame(FrameRequest::full(time))?;
            let want = &reference[d];
            assert_eq!(planes(&frame), [&want.y[..], &want.cb[..], &want.cr[..]], "frame {d} at {time:?}");
            assert_eq!(frame.pts, FrameRate::FPS_25.tick_of(d as i64), "frame {d}");
        }
    }
    Ok(())
}

#[test]
fn a_stream_cut_at_a_gop_shows_what_decoding_it_from_the_start_shows() -> TestResult {
    // the B pictures before the first I picture decode from it alone in a closed GOP, and need the
    // GOP that was cut off in an open one
    for closed in [true, false] {
        let mut cfg = open_gops(64, 48);
        cfg.closed_gop = closed;
        let pictures = encode_pictures(cfg, 24, false);
        let second_gop = pictures.iter().skip(1).position(|(key, _)| *key).ok_or("one GOP")? + 1;
        let es: Vec<u8> = pictures[second_gop..].iter().flat_map(|(_, data)| data.clone()).collect();
        let reference = sequential(&es);
        assert_eq!(reference.len(), if closed { 20 } else { 18 }, "closed {closed}");
        let source = open("cut.m2v", Arc::new(es))?;
        assert_eq!(source.info().duration, FrameRate::FPS_25.tick_of(reference.len() as i64), "closed {closed}");
        for d in (0..reference.len()).rev() {
            let frame = source.video_frame(FrameRequest::full(FrameRate::FPS_25.tick_of(d as i64)))?;
            let want = &reference[d];
            assert_eq!(planes(&frame), [&want.y[..], &want.cb[..], &want.cr[..]], "closed {closed} frame {d}");
        }
    }
    Ok(())
}

#[test]
fn b_pictures_after_a_broken_link_are_not_shown_unless_the_gop_is_closed() -> TestResult {
    // H.262 §6.3.8: an edit that sets broken_link removed the reference the B pictures right
    // after the GOP's first I picture predict from, unless closed_gop says they need none
    for closed in [false, true] {
        let mut cfg = open_gops(64, 48);
        cfg.closed_gop = closed;
        let mut clip = encode_pictures(cfg.clone(), 24, false);
        let second_gop = clip.iter().skip(1).position(|(key, _)| *key).ok_or("one GOP")? + 1;
        let cut = clip.split_off(second_gop);
        let gop = cut[0].1.windows(4).position(|w| w == [0, 0, 1, 0xB8]).ok_or("no GOP header")?;
        let mut edited: Vec<u8> = cut.iter().flat_map(|(_, data)| data.clone()).collect();
        // the GOP header's fourth byte: the time code's last bit, closed_gop, broken_link
        edited[gop + 7] |= 0x20;
        // the edited GOP at the start of a stream, and after another stream's pictures (its
        // sequence end left out)
        let other = encode_pictures(cfg, 12, false);
        let before: Vec<u8> = other[..other.len() - 1].iter().flat_map(|(_, data)| data.clone()).collect();
        for (lead, es) in [(0, edited.clone()), (other.len() - 1, [before, edited].concat())] {
            // the two coded frames after the edited GOP's I picture are its leading B pictures
            let leading = [lead + 1, lead + 2].map(|unit| unit as i64);
            let reference: Vec<_> = sequential(&es).into_iter().filter(|p| closed || !leading.contains(&p.pts)).collect();
            let source = open("edited.m2v", Arc::new(es))?;
            assert_eq!(source.info().duration, FrameRate::FPS_25.tick_of(reference.len() as i64), "closed {closed}, edit at {lead}");
            for d in (0..reference.len()).rev() {
                let frame = source.video_frame(FrameRequest::full(FrameRate::FPS_25.tick_of(d as i64)))?;
                let want = &reference[d];
                assert_eq!(planes(&frame), [&want.y[..], &want.cb[..], &want.cr[..]], "closed {closed}, edit at {lead}: frame {d}");
                assert_eq!(frame.pts, FrameRate::FPS_25.tick_of(d as i64), "closed {closed}, edit at {lead}: frame {d}");
            }
        }
    }
    Ok(())
}

#[test]
fn a_seek_into_a_gop_without_a_sequence_header_uses_the_one_in_effect() -> TestResult {
    // a second sequence with its own quantiser matrices, whose GOPs after the first one do not
    // repeat its sequence header
    let first = encode_pictures(open_gops(64, 48), 12, false);
    let mut cfg = open_gops(64, 48);
    cfg.intra_matrix = Some(std::array::from_fn(|i| if i == 0 { 8 } else { 40 + i as u8 }));
    cfg.non_intra_matrix = Some([48; 64]);
    let second = encode_pictures(cfg, 24, false);
    let mut es: Vec<u8> = first.into_iter().flat_map(|(_, data)| data).collect();
    for (k, (key, data)) in second.into_iter().enumerate() {
        let gop = data.windows(4).position(|w| w == [0, 0, 1, 0xB8]);
        match gop {
            Some(at) if key && k > 0 => es.extend_from_slice(&data[at..]),
            _ => es.extend(data),
        }
    }
    let reference = sequential(&es);
    assert_eq!(reference.len(), 36);
    // a fresh source for each frame of the second sequence's later GOPs, so each one starts there
    for (d, want) in reference.iter().enumerate().skip(18) {
        let source = open("two-sequences.m2v", Arc::new(es.clone()))?;
        let frame = source.video_frame(FrameRequest::full(FrameRate::FPS_25.tick_of(d as i64)))?;
        assert_eq!(planes(&frame), [&want.y[..], &want.cb[..], &want.cr[..]], "frame {d}");
    }
    Ok(())
}

#[test]
fn reads_stay_within_the_coded_frames_a_request_decodes() -> TestResult {
    // noise at a fine quantiser, the stream twelve times over (each copy starts with a closed
    // GOP): a few megabytes, more than one scan chunk
    let mut cfg = open_gops(352, 288);
    cfg.rate = RateControl::Quantiser(2);
    cfg.adaptive_quant = false;
    let es = encode(cfg, 12, true).repeat(12);
    let file = es.len();
    let units: Vec<usize> = access_units(&es).into_iter().map(|r| r.len()).collect();
    let largest = units.iter().copied().max().ok_or("no units")?;
    assert!(file > 2 << 20, "{file} bytes");
    let bytes = Counted::new(es);
    let source = open("noise.m2v", bytes.clone())?;
    let reads = bytes.take_reads();
    let total: usize = reads.iter().map(|r| r.1).sum();
    assert!(reads.iter().all(|r| r.1 <= 1 << 20), "open reads in chunks: {reads:?}");
    assert!(total < file + (256 << 10), "open reads the file once: {total} of {file}");

    // one frame time at a time: the next coded frame or two, never more
    let mut most = 0;
    for d in 0..36 {
        source.video_frame(FrameRequest::full(FrameRate::FPS_25.tick_of(d)))?;
        let read: usize = bytes.take_reads().iter().map(|r| r.1).sum();
        assert!(read <= 2 * largest, "frame {d}: {read} bytes");
        most = most.max(read);
    }
    // a seek reads the GOPs the picture depends on, not the file
    source.video_frame(FrameRequest::full(FrameRate::FPS_25.tick_of(100)))?;
    let seek: usize = bytes.take_reads().iter().map(|r| r.1).sum();
    assert!(seek > 0 && seek < file / 3, "seek: {seek} of {file} bytes");
    let largest_read = reads.iter().map(|r| r.1).max().unwrap_or(0);
    println!("{file} byte file: open reads {total} bytes, at most {largest_read} at once; playing reads at most {most} bytes a frame; a seek {seek}");
    Ok(())
}

/// Sets 3:2 pulldown flags on every picture of a progressive stream from craft-video's encoder
/// (I and P pictures only, so display order is stream order): the sequence becomes interlaced and
/// the pictures repeat their first field in turn, top field first, bottom, bottom, top.
fn soft_pulldown(es: &mut [u8]) {
    let mut picture = 0;
    let mut k = 0;
    while k + 8 < es.len() {
        if es[k..k + 3] == [0, 0, 1] && es[k + 3] == 0xB5 {
            match es[k + 4] >> 4 {
                // sequence extension: clear progressive_sequence
                1 => es[k + 5] &= !0x08,
                // picture coding extension: top_field_first and repeat_first_field
                8 => {
                    let (tff, rff) = [(true, true), (false, false), (false, true), (true, false)][picture % 4];
                    es[k + 7] = (es[k + 7] & !0x82) | if tff { 0x80 } else { 0 } | if rff { 0x02 } else { 0 };
                    picture += 1;
                }
                _ => {}
            }
        }
        k += 1;
    }
}

#[test]
fn soft_pulldown_holds_each_coded_frame_for_its_fields() -> TestResult {
    let mut cfg = EncoderConfig::new(64, 64, 30_000, 1_001);
    cfg.gop_size = 4;
    cfg.b_pictures = 0;
    let mut es = encode(cfg, 8, false);
    soft_pulldown(&mut es);
    let reference = sequential(&es);
    let source = open("telecined.m2v", Arc::new(es))?;
    let rate = FrameRate::new(30_000, 1_001);
    let fields = FrameRate::new(60_000, 1_001);
    // eight coded frames of 3, 2, 3, 2 fields: twenty fields, ten frame periods
    assert_eq!(source.info().duration, rate.tick_of(10));
    let first_field = [0, 3, 5, 8];
    for frame_period in 0..10i64 {
        let coded = 4 * (frame_period as usize / 5) + [0, 0, 1, 2, 3][frame_period as usize % 5];
        let frame = source.video_frame(FrameRequest::full(rate.tick_of(frame_period)))?;
        let want = &reference[coded];
        assert_eq!(planes(&frame), [&want.y[..], &want.cb[..], &want.cr[..]], "frame period {frame_period}");
        assert_eq!(frame.pts, fields.tick_of(10 * (coded as i64 / 4) + first_field[coded % 4]), "frame period {frame_period}");
    }
    Ok(())
}

#[test]
fn damaged_streams_never_panic() {
    let mut cfg = open_gops(32, 32);
    cfg.gop_size = 4;
    let seed = encode(cfg, 9, false);
    craft_media_testkit::hostile::hammer("mpeg-es source", &seed, 600, |d| {
        let bytes: SharedBytes = Arc::new(d.to_vec());
        let _ = reader_opener("damaged.m2v", &d[..d.len().min(craft_media_source::HEAD_LEN)], &bytes);
        let Ok(source) = MpegEsSource::open("damaged.m2v", bytes) else { return };
        let end = source.info().duration;
        for time in [Tick::ZERO, Tick(end.0 / 2), Tick(end.0 - 1), end, Tick(-1), Tick(i64::MAX), Tick(end.0 / 3)] {
            let _ = source.video_frame(FrameRequest::full(time));
        }
    });
}

// ---- ffmpeg ----

/// An elementary stream that ffmpeg encodes from a test pattern.
struct Spec {
    name: &'static str,
    lavfi: &'static str,
    frames: u32,
    enc: &'static [&'static str],
}

const SPECS: &[Spec] = &[
    // PAL 16:9, interlaced (field DCT and motion compensation), open GOPs with B pictures
    Spec {
        name: "pal_16x9_interlaced",
        lavfi: "testsrc2=size=720x576:rate=50,tinterlace=mode=interleave_top,setfield=tff",
        frames: 40,
        enc: &["-c:v", "mpeg2video", "-flags", "+ilme+ildct", "-bf", "2", "-g", "12", "-b:v", "6M", "-aspect", "16:9"],
    },
    // NTSC 4:3 progressive at 29.97 fps with B pictures
    Spec {
        name: "ntsc_4x3_progressive",
        lavfi: "testsrc2=size=720x480:rate=30000/1001",
        frames: 45,
        enc: &["-c:v", "mpeg2video", "-bf", "2", "-g", "15", "-b:v", "5M", "-aspect", "4:3"],
    },
    // 1080p with its colour signalled in a sequence display extension
    Spec {
        name: "hd_1080p_bt709",
        lavfi: "testsrc2=size=1920x1080:rate=25",
        frames: 20,
        enc: &[
            "-c:v",
            "mpeg2video",
            "-bf",
            "2",
            "-g",
            "8",
            "-b:v",
            "15M",
            "-color_primaries",
            "bt709",
            "-color_trc",
            "bt709",
            "-colorspace",
            "bt709",
        ],
    },
];

fn make(ff: &Path, spec: &Spec) -> Option<PathBuf> {
    let out = craft_media_testkit::fixtures_dir("media-source-mpeg-es").join(format!("{}.m2v", spec.name));
    craft_media_testkit::fixtures::generate(&out, |tmp| {
        Command::new(ff)
            .args(["-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i", spec.lavfi, "-frames:v", &spec.frames.to_string()])
            .args(spec.enc)
            .args(["-f", "mpeg2video"])
            .arg(tmp)
            .stdin(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    })
}

/// ffprobe's `key=value` lines for the video stream, frames counted by decoding.
fn probe(fp: &Path, file: &Path) -> TestResult<std::collections::HashMap<String, String>> {
    let o = Command::new(fp)
        .args(["-v", "error", "-select_streams", "v:0", "-count_frames", "-show_entries"])
        .arg("stream=width,height,r_frame_rate,sample_aspect_ratio,nb_read_frames,color_space")
        .args(["-of", "default=nw=1"])
        .arg(file)
        .stdin(Stdio::null())
        .output()?;
    assert!(o.status.success(), "ffprobe: {}", String::from_utf8_lossy(&o.stderr));
    Ok(String::from_utf8_lossy(&o.stdout).lines().filter_map(|l| l.split_once('=')).map(|(k, v)| (k.to_string(), v.trim().to_string())).collect())
}

fn ratio(s: &str) -> TestResult<(i64, i64)> {
    let (n, d) = s.split_once([':', '/']).ok_or("not a ratio")?;
    Ok((n.parse()?, d.parse()?))
}

/// PSNR of 8-bit planes against the same planes packed one after another in `raw`.
fn psnr(planes: [&[u8]; 3], raw: &[u8]) -> f64 {
    let mut sse = 0f64;
    let mut n = 0usize;
    let mut at = 0;
    for p in planes {
        for (a, b) in p.iter().zip(&raw[at..at + p.len()]) {
            sse += f64::from(a.abs_diff(*b)).powi(2);
        }
        n += p.len();
        at += p.len();
    }
    if sse == 0.0 { f64::INFINITY } else { 10.0 * (255.0 * 255.0 * n as f64 / sse).log10() }
}

/// About a second once the fixtures exist: ffprobe and ffmpeg decode three streams, and the
/// source plays each of them through.
#[test]
fn ffmpeg_streams_play_as_ffprobe_describes_and_ffmpeg_decodes() -> TestResult {
    let (Some(ff), Some(fp)) = (craft_media_testkit::ffmpeg(), craft_media_testkit::ffprobe()) else { return Ok(()) };
    for spec in SPECS {
        let Some(file) = make(&ff, spec) else { continue };
        let probed = probe(&fp, &file)?;
        let field = |k: &str| probed.get(k).map(String::as_str).ok_or_else(|| format!("{}: ffprobe gave no {k}", spec.name));
        let frames: usize = field("nb_read_frames")?.parse()?;
        let bytes: SharedBytes = Arc::new(craft_media::FileReader::open(&file)?);
        let source = open(&format!("{}.m2v", spec.name), bytes.clone())?;
        let info = source.info();
        let video = info.video.as_ref().ok_or("no video")?;
        let (rn, rd) = ratio(field("r_frame_rate")?)?;
        let (sn, sd) = ratio(field("sample_aspect_ratio")?)?;
        assert_eq!((video.width.to_string(), video.height.to_string()), (field("width")?.to_string(), field("height")?.to_string()), "{}", spec.name);
        assert_eq!(video.frame_rate, FrameRate::new(rn, rd), "{}", spec.name);
        assert_eq!(video.par, (sn as u32, sd as u32), "{}", spec.name);
        assert_eq!(info.duration, video.frame_rate.tick_of(frames as i64), "{}", spec.name);
        if field("color_space")? == "bt709" {
            assert_eq!(video.color, craft_color::ColorInfo::REC709, "{}", spec.name);
        }

        let o = Command::new(&ff)
            .args(["-hide_banner", "-loglevel", "error", "-i"])
            .arg(&file)
            .args(["-fps_mode", "passthrough", "-f", "rawvideo", "-pix_fmt", "yuv420p", "-"])
            .stdin(Stdio::null())
            .output()?;
        assert!(o.status.success(), "ffmpeg: {}", String::from_utf8_lossy(&o.stderr));
        let size = (video.width * video.height * 3 / 2) as usize;
        assert_eq!(o.stdout.len(), frames * size, "{}", spec.name);

        // a spread of times forwards, then backwards, on one source
        let last = frames - 1;
        let order = [0, 1, 2, frames / 3, frames / 2, last - 1, last, last - 3, frames / 2 - 1, frames / 4, 5, 3, 0];
        let mut seen = Vec::new();
        let mut lowest = f64::INFINITY;
        for &d in &order {
            let frame = source.video_frame(FrameRequest::full(video.frame_rate.tick_of(d as i64)))?;
            assert_eq!((frame.color, frame.par), (video.color, video.par), "{} frame {d}", spec.name);
            let db = psnr(planes(&frame), &o.stdout[d * size..(d + 1) * size]);
            assert!(db >= 45.0, "{} frame {d}: {db:.1} dB against ffmpeg", spec.name);
            lowest = lowest.min(db);
            seen.push((d, frame));
        }
        println!(
            "{}: {frames} frames, {}x{} {:?} par {:?}, lowest PSNR against ffmpeg {lowest:.1} dB",
            spec.name, video.width, video.height, video.frame_rate, video.par
        );
        // the same pictures as playing the file from the start
        let player = open(&format!("{}.m2v", spec.name), bytes)?;
        let played: Vec<_> =
            (0..frames).map(|d| player.video_frame(FrameRequest::full(video.frame_rate.tick_of(d as i64)))).collect::<Result<_, _>>()?;
        for (d, frame) in &seen {
            assert_eq!(planes(frame), planes(&played[*d]), "{} frame {d}", spec.name);
        }
    }
    Ok(())
}
