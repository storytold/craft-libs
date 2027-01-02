//! Blu-ray presentation graphics: run-length coding, segments, display sets and `.sup` files, with
//! ffmpeg as the reference (oracle; skipped when ffmpeg is absent, a failure with
//! `CRAFT_MEDIA_REQUIRE_ORACLES=1`).

use craft_captions::bitmap::{Bitmap, BitmapCue, BitmapTrack, Rgba};
use craft_captions::pgs::{
    ColorMatrix, Composition, CompositionObject, CompositionState, Crop, MAX_SEGMENT_BODY, ObjectFragment, PaletteEntry, Segment, Subtitle,
    TimedSegment, Window, decode_segments, encode_subtitles, end, ods, parse_segment, pcs, pds, read, read_with, rle_decode, rle_encode, to_sup, wds,
    write,
};
use craft_captions::time::Tick;
use proptest::prelude::*;
use std::path::Path;
use std::process::Command;

fn ms(n: i64) -> Tick {
    Tick::from_units(n, 1000)
}

/// A picture made of runs of up to `longest` pixels.
fn runs_picture(width: u16, height: u16, longest: usize, seed: u32) -> Vec<u8> {
    let mut state = seed | 1;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        state
    };
    let mut pixels = Vec::with_capacity(usize::from(width) * usize::from(height));
    for _ in 0..height {
        let mut x = 0;
        while x < usize::from(width) {
            let r = next();
            // Index 0 often (its runs have their own codes), the others across the range.
            let value = if r & 3 == 0 { 0 } else { (r >> 3) as u8 };
            let n = (1 + (next() as usize) % longest).min(usize::from(width) - x);
            pixels.extend(std::iter::repeat_n(value, n));
            x += n;
        }
    }
    pixels
}

proptest! {
    #[test]
    fn an_object_round_trips_its_run_length_coding(width in 1u16..=20_000, height in 1u16..=3, longest in 1usize..=20_000, seed in any::<u32>()) {
        let pixels = runs_picture(width, height, longest, seed);
        let coded = rle_encode(width, height, &pixels).expect("codes");
        prop_assert_eq!(rle_decode(width, height, &coded).expect("decodes"), pixels);
    }
}

#[test]
fn runs_take_the_shortest_codes() {
    // The forms of the published table: one byte, 00 0L, 00 01LL LL, 00 10L C, 00 11LL LL C, 00 00.
    let mut line = vec![0u8; 3];
    line.extend([5, 5, 5, 1]);
    line.extend([0; 70]);
    line.extend([7; 70]);
    let coded = rle_encode(line.len() as u16, 1, &line).expect("codes");
    assert_eq!(coded, [0x00, 0x03, 0x00, 0x83, 0x05, 0x01, 0x00, 0x40, 70, 0x00, 0xC0, 70, 0x07, 0x00, 0x00]);
}

#[test]
fn segments_read_back_as_written() {
    let composition = Composition {
        width: 1920,
        height: 1080,
        number: 7,
        state: CompositionState::AcquisitionPoint,
        palette_update: true,
        palette_id: 3,
        objects: vec![
            CompositionObject { object_id: 1, window_id: 0, x: 10, y: 20, forced: true, crop: None },
            CompositionObject { object_id: 2, window_id: 1, x: 300, y: 900, forced: false, crop: Some(Crop { x: 4, y: 5, width: 60, height: 7 }) },
        ],
    };
    assert_eq!(parse_segment(&pcs(&composition).expect("pcs")).expect("parses"), Segment::Composition(composition));
    let windows = vec![Window { id: 0, x: 1, y: 2, width: 3, height: 4 }, Window { id: 1, x: 300, y: 900, width: 600, height: 100 }];
    assert_eq!(parse_segment(&wds(&windows).expect("wds")).expect("parses"), Segment::Windows(windows));
    let entries = vec![PaletteEntry { id: 0, y: 16, cr: 128, cb: 128, alpha: 0 }, PaletteEntry { id: 9, y: 235, cr: 100, cb: 200, alpha: 255 }];
    assert_eq!(parse_segment(&pds(3, 1, &entries).expect("pds")).expect("parses"), Segment::Palette { id: 3, version: 1, entries });
    assert_eq!(parse_segment(&end()).expect("parses"), Segment::End);

    // An object too large for one segment is split into fragments that each fit a PES packet.
    let rle = vec![1u8; 2 * MAX_SEGMENT_BODY];
    let parts = ods(5, 2, 640, 480, &rle).expect("ods");
    assert_eq!(parts.len(), 3);
    assert!(parts.iter().all(|p| p.len() - 3 <= MAX_SEGMENT_BODY));
    let fragments: Vec<ObjectFragment> = parts
        .iter()
        .map(|p| match parse_segment(p).expect("parses") {
            Segment::Object(o) => o,
            other => panic!("not an object: {other:?}"),
        })
        .collect();
    assert_eq!(fragments.iter().map(|f| (f.first, f.last)).collect::<Vec<_>>(), [(true, false), (false, false), (false, true)]);
    assert_eq!(fragments[0].size, Some((640, 480)));
    assert_eq!(fragments.iter().flat_map(|f| f.data.iter().copied()).collect::<Vec<u8>>(), rle);
    // The first fragment's data length counts the width and height.
    assert_eq!(&parts[0][7..10], &((rle.len() + 4) as u32).to_be_bytes()[1..]);
}

#[test]
fn the_matrices_give_the_standards_colours() {
    // Limited-range Y'CbCr of full red under each matrix (ITU-R BT.601 and BT.709).
    let red = Rgba::new(255, 0, 0, 255);
    let e601 = PaletteEntry::from_rgba(0, red, ColorMatrix::Bt601);
    assert_eq!((e601.y, e601.cb, e601.cr), (81, 90, 240));
    let e709 = PaletteEntry::from_rgba(0, red, ColorMatrix::Bt709);
    assert_eq!((e709.y, e709.cb, e709.cr), (63, 102, 240));
    for matrix in [ColorMatrix::Bt601, ColorMatrix::Bt709] {
        for c in [red, Rgba::new(0, 255, 0, 9), Rgba::new(0, 0, 255, 255), Rgba::new(255, 255, 255, 1), Rgba::new(37, 140, 201, 128)] {
            let back = PaletteEntry::from_rgba(0, c, matrix).to_rgba(matrix);
            let close = [(back.r, c.r), (back.g, c.g), (back.b, c.b)].iter().all(|&(a, b)| a.abs_diff(b) <= 2);
            assert!(close && back.a == c.a, "{c:?} came back as {back:?} through {matrix:?}");
        }
    }
}

fn entries(colors: &[(u8, u8, u8, u8)]) -> Vec<PaletteEntry> {
    colors.iter().enumerate().map(|(i, &(y, cr, cb, alpha))| PaletteEntry { id: i as u8, y, cr, cb, alpha }).collect()
}

fn subtitle(start: i64, end: Option<i64>, x: u16, y: u16, width: u16, height: u16, seed: u32) -> Subtitle {
    let palette = entries(&[(16, 128, 128, 0), (235, 128, 128, 255), (16, 128, 128, 255), (150, 44, 21, 200)]);
    let pixels = runs_picture(width, height, 40, seed).into_iter().map(|p| p % 4).collect();
    Subtitle { start: ms(start), end: end.map(ms), x, y, width, height, pixels, palette, forced: false }
}

#[test]
fn subtitles_read_back_with_their_pictures_palettes_and_times() {
    let subs = vec![
        subtitle(1000, Some(2500), 100, 800, 700, 90, 1),
        Subtitle { forced: true, ..subtitle(3000, None, 0, 0, 1920, 50, 2) },
        subtitle(4000, Some(4100), 1900, 1070, 20, 10, 3),
    ];
    let sup = to_sup(&encode_subtitles(&subs, 1920, 1080).expect("encodes"));
    let track = read_with(&sup, Some(ColorMatrix::Bt709)).expect("reads");
    assert_eq!((track.width, track.height), (1920, 1080));
    assert!(track.warnings.is_empty(), "{:?}", track.warnings);
    assert_eq!(track.cues.len(), 3);
    for (cue, sub) in track.cues.iter().zip(&subs) {
        // A subtitle without an end lasts until the next one.
        let end = sub.end.or_else(|| subs.iter().find(|s| s.start > sub.start).map(|s| s.start));
        assert_eq!((cue.start, cue.end, cue.forced), (sub.start, end, sub.forced));
        let b = &cue.bitmaps[0];
        assert_eq!((b.x, b.y, b.width, b.height), (sub.x, sub.y, sub.width, sub.height));
        assert_eq!(b.pixels, sub.pixels);
        for e in &sub.palette {
            assert_eq!(b.palette[usize::from(e.id)], e.to_rgba(ColorMatrix::Bt709));
        }
    }
    assert!(encode_subtitles(&[subtitle(0, Some(10), 0, 0, 2, 2, 4), subtitle(5, Some(15), 0, 0, 2, 2, 5)], 4, 4).is_err(), "overlap");
    assert!(encode_subtitles(&[subtitle(0, Some(10), 3, 3, 2, 2, 4)], 4, 4).is_err(), "outside the frame");
}

fn bitmap(x: u16, y: u16, width: u16, height: u16, palette: Vec<Rgba>, seed: u32) -> Bitmap {
    let n = palette.len() as u8;
    let pixels = runs_picture(width, height, 30, seed).into_iter().map(|p| p % n).collect();
    Bitmap { x, y, width, height, pixels, palette }
}

fn sample_track(width: u16, height: u16) -> BitmapTrack {
    let text = vec![Rgba::TRANSPARENT, Rgba::new(255, 255, 255, 255), Rgba::new(10, 10, 10, 255), Rgba::new(240, 200, 30, 255)];
    let other = vec![Rgba::TRANSPARENT, Rgba::new(30, 220, 90, 255), Rgba::new(200, 40, 60, 255)];
    BitmapTrack {
        width,
        height,
        cues: vec![
            BitmapCue {
                start: ms(1100),
                end: Some(ms(2100)),
                forced: false,
                bitmaps: vec![bitmap(width / 8, height * 3 / 4, width / 2, 60, text.clone(), 1)],
            },
            BitmapCue {
                start: ms(3100),
                end: Some(ms(4100)),
                forced: true,
                bitmaps: vec![bitmap(width / 10, 20, width / 3, 40, other, 2), bitmap(width / 2, height / 2, 120, 50, text, 3)],
            },
        ],
        language: None,
        warnings: Vec::new(),
    }
}

/// The frame `track` shows at time `t` over black, as RGB bytes: its pictures drawn in order, each
/// pixel blended over the frame by its alpha.
fn render(track: &BitmapTrack, t: Tick) -> Vec<u8> {
    let (width, height) = (usize::from(track.width), usize::from(track.height));
    let mut frame = vec![0u8; width * height * 3];
    let shown = track.cues.iter().find(|c| c.start <= t && c.end.is_none_or(|e| t < e));
    for b in shown.map(|c| c.bitmaps.as_slice()).unwrap_or_default() {
        for row in 0..b.height {
            for column in 0..b.width {
                let Some(c) = b.color(column, row).filter(|c| c.a > 0) else { continue };
                let i = ((usize::from(b.y) + usize::from(row)) * width + usize::from(b.x) + usize::from(column)) * 3;
                let a = u32::from(c.a);
                let mix = |v: u8, under: u8| ((u32::from(v) * a + u32::from(under) * (255 - a) + 127) / 255) as u8;
                let (r, g, b) = (mix(c.r, frame[i]), mix(c.g, frame[i + 1]), mix(c.b, frame[i + 2]));
                frame[i..i + 3].copy_from_slice(&[r, g, b]);
            }
        }
    }
    frame
}

/// The largest difference between two frames, and how many of their pixels are lit.
fn compare(ours: &[u8], theirs: &[u8]) -> (u8, usize) {
    let worst = ours.iter().zip(theirs).map(|(a, b)| a.abs_diff(*b)).max().unwrap_or(0);
    (worst, ours.as_chunks::<3>().0.iter().filter(|p| **p != [0, 0, 0]).count())
}

#[test]
fn a_track_written_and_read_back_shows_the_same_pictures_at_the_same_times() {
    let track = sample_track(640, 360);
    let back = read(&write(&track, None).expect("writes")).expect("reads");
    assert_eq!(back.cues.len(), track.cues.len());
    for (b, t) in back.cues.iter().zip(&track.cues) {
        assert_eq!((b.start, b.end, b.forced), (t.start, t.end, t.forced));
        // Several pictures become one, on a transparent background, showing the same colours.
        assert_eq!(b.bitmaps.len(), 1);
        let (worst, lit) = compare(&render(&back, b.start), &render(&track, b.start));
        assert!(worst <= 2 && lit > 0, "colours differ by up to {worst}");
    }
}

#[test]
fn pictures_that_overlap_are_drawn_over_one_another() {
    // Rows of opaque white and of translucent grey, then over their lower right quarter a picture
    // whose pixels are transparent, opaque red and translucent blue in turn.
    let under = Bitmap {
        x: 0,
        y: 0,
        width: 32,
        height: 16,
        pixels: (0..32 * 16).map(|i| 1 + (i / 32 % 2) as u8).collect(),
        palette: vec![Rgba::TRANSPARENT, Rgba::new(255, 255, 255, 255), Rgba::new(128, 128, 128, 100)],
    };
    let over = Bitmap {
        x: 16,
        y: 8,
        width: 32,
        height: 16,
        pixels: (0..32 * 16).map(|i| (i % 3) as u8).collect(),
        palette: vec![Rgba::TRANSPARENT, Rgba::new(200, 40, 60, 255), Rgba::new(20, 60, 230, 128)],
    };
    let cue = BitmapCue { start: ms(1000), end: Some(ms(2000)), forced: false, bitmaps: vec![under, over] };
    let track = BitmapTrack { width: 64, height: 32, cues: vec![cue], language: None, warnings: Vec::new() };
    let back = read(&write(&track, None).expect("writes")).expect("reads");
    let (worst, lit) = compare(&render(&back, ms(1000)), &render(&track, ms(1000)));
    assert!(worst <= 2 && lit > 0, "colours differ by up to {worst}");
}

fn seg(pts: i64, data: Vec<u8>) -> TimedSegment {
    TimedSegment { pts: ms(pts), dts: ms(pts), data }
}

fn object_segments(id: u16, width: u16, height: u16, pixels: &[u8]) -> Vec<Vec<u8>> {
    ods(id, 0, width, height, &rle_encode(width, height, pixels).expect("codes")).expect("ods")
}

#[test]
fn display_sets_crop_clip_update_and_clear() {
    let palette = entries(&[(16, 128, 128, 0), (235, 128, 128, 255), (81, 240, 90, 255)]);
    let recolored = entries(&[(16, 128, 128, 0), (81, 240, 90, 255), (235, 128, 128, 255)]);
    // Object 1: 10 × 4, its columns numbered 0 to 9 by index 1 and 2 alternately.
    let one: Vec<u8> = (0..40).map(|i| 1 + (i % 10 % 2) as u8).collect();
    let two = vec![1u8; 6 * 6];
    let placed = |id, window, x, y, crop| CompositionObject { object_id: id, window_id: window, x, y, forced: false, crop };
    let composition =
        |number, state, palette_update, objects| Composition { width: 720, height: 480, number, state, palette_update, palette_id: 0, objects };
    let objects = vec![placed(1, 0, 100, 200, Some(Crop { x: 2, y: 1, width: 5, height: 3 })), placed(2, 1, 400, 300, None)];
    let mut stream = vec![
        seg(1000, pcs(&composition(0, CompositionState::EpochStart, false, objects.clone())).expect("pcs")),
        // Window 1 cuts object 2 to its left 4 columns and top 5 rows.
        seg(1000, wds(&[Window { id: 0, x: 0, y: 0, width: 720, height: 480 }, Window { id: 1, x: 400, y: 300, width: 4, height: 5 }]).expect("wds")),
        seg(1000, pds(0, 0, &palette).expect("pds")),
    ];
    stream.extend(object_segments(1, 10, 4, &one).into_iter().map(|d| seg(1000, d)));
    stream.extend(object_segments(2, 6, 6, &two).into_iter().map(|d| seg(1000, d)));
    stream.push(seg(1000, end()));
    // An acquisition point that repeats the display continues the cue.
    stream.push(seg(1500, pcs(&composition(1, CompositionState::AcquisitionPoint, false, objects.clone())).expect("pcs")));
    stream.push(seg(1500, end()));
    // A palette update changes the colours from its time on.
    stream.push(seg(2000, pcs(&composition(2, CompositionState::Normal, true, objects.clone())).expect("pcs")));
    stream.push(seg(2000, pds(0, 1, &recolored).expect("pds")));
    stream.push(seg(2000, end()));
    // An empty composition clears the display.
    stream.push(seg(3000, pcs(&composition(3, CompositionState::Normal, false, Vec::new())).expect("pcs")));
    stream.push(seg(3000, end()));
    // A new epoch forgets the objects before it.
    stream.push(seg(4000, pcs(&composition(4, CompositionState::EpochStart, false, objects)).expect("pcs")));
    stream.push(seg(4000, end()));

    let track = decode_segments(&stream, None);
    assert_eq!(track.cues.len(), 2, "{:?}", track.cues.iter().map(|c| (c.start, c.end)).collect::<Vec<_>>());
    let (first, second) = (&track.cues[0], &track.cues[1]);
    assert_eq!((first.start, first.end), (ms(1000), Some(ms(2000))));
    assert_eq!((second.start, second.end), (ms(2000), Some(ms(3000))));
    let cropped = &first.bitmaps[0];
    assert_eq!((cropped.x, cropped.y, cropped.width, cropped.height), (100, 200, 5, 3));
    assert_eq!(&cropped.pixels[..5], &[1, 2, 1, 2, 1], "columns 2 to 6 of the object");
    let clipped = &first.bitmaps[1];
    assert_eq!((clipped.x, clipped.y, clipped.width, clipped.height), (400, 300, 4, 5));
    let white = PaletteEntry { id: 1, y: 235, cr: 128, cb: 128, alpha: 255 }.to_rgba(ColorMatrix::Bt601);
    assert_eq!(first.bitmaps[0].color(0, 0), Some(white));
    assert_eq!(second.bitmaps[0].color(1, 0), Some(white), "index 2 is white after the update");
    assert_eq!(track.warnings.len(), 3, "the palette and objects 1 and 2 of the old epoch: {:?}", track.warnings);
}

#[test]
fn an_object_past_the_epochs_pixels_is_skipped() {
    let placed = |id| CompositionObject { object_id: id, window_id: 0, x: 0, y: 0, forced: false, crop: None };
    let composition = Composition {
        width: 1920,
        height: 1080,
        number: 0,
        state: CompositionState::EpochStart,
        palette_update: false,
        palette_id: 0,
        objects: vec![placed(1), placed(2)],
    };
    let mut stream = vec![
        seg(1000, pcs(&composition).expect("pcs")),
        seg(1000, wds(&[Window { id: 0, x: 0, y: 0, width: 1920, height: 1080 }]).expect("wds")),
        seg(1000, pds(0, 0, &entries(&[(16, 128, 128, 0), (235, 128, 128, 255)])).expect("pds")),
    ];
    // 200,000 pixels held, then an object declared 65535 × 65535: together more than an epoch
    // keeps, and more than a 32-bit count holds.
    stream.extend(object_segments(1, 500, 400, &[1; 500 * 400]).into_iter().map(|d| seg(1000, d)));
    stream.extend(ods(2, 0, u16::MAX, u16::MAX, &[0, 0]).expect("ods").into_iter().map(|d| seg(1000, d)));
    stream.push(seg(1000, end()));
    let track = decode_segments(&stream, None);
    let shown: Vec<(u16, u16)> = track.cues.iter().flat_map(|c| &c.bitmaps).map(|b| (b.width, b.height)).collect();
    assert_eq!(shown, [(500, 400)], "{:?}", track.warnings);
    assert!(track.warnings.iter().any(|w| w.contains("epoch")), "skipped by the epoch's limit: {:?}", track.warnings);
}

#[test]
fn hostile_sup_files_never_panic() {
    let subs = vec![subtitle(1000, Some(2000), 10, 10, 300, 20, 1), Subtitle { forced: true, ..subtitle(3000, None, 0, 0, 64, 64, 2) }];
    let mut segments = encode_subtitles(&subs, 720, 480).expect("encodes");
    // A cropped object in a palette update, so the sweep reaches those fields too.
    let crop = CompositionObject { object_id: 0, window_id: 0, x: 5, y: 5, forced: false, crop: Some(Crop { x: 1, y: 1, width: 9, height: 9 }) };
    let update =
        Composition { width: 720, height: 480, number: 9, state: CompositionState::Normal, palette_update: true, palette_id: 0, objects: vec![crop] };
    segments.push(TimedSegment { pts: ms(3500), dts: ms(3500), data: pcs(&update).expect("pcs") });
    segments.push(TimedSegment { pts: ms(3500), dts: ms(3500), data: end() });
    let sup = to_sup(&segments);
    craft_media_testkit::hostile::hammer("pgs sup", &sup, 20_000, |d| {
        let _ = read(d);
    });
}

// --- ffmpeg as the reference ------------------------------------------------------------------

fn ffmpeg_run(ff: &Path, args: &[&str]) {
    let out = Command::new(ff).args(["-v", "error", "-nostdin", "-y"]).args(args).output().expect("run ffmpeg");
    assert!(out.status.success(), "ffmpeg {args:?}: {}", String::from_utf8_lossy(&out.stderr));
}

/// ffmpeg overlays the `.sup` we write on black video at 4 frames a second; each frame must show
/// what our reading of the same file shows, within 2 levels.
fn ffmpeg_shows_what_we_read(width: u16, height: u16) {
    let Some(ff) = craft_media_testkit::ffmpeg() else { return };
    let dir = craft_media_testkit::private_dir("captions-pgs-overlay");
    let sup = write(&sample_track(width, height), None).expect("writes");
    std::fs::write(dir.join("ours.sup"), &sup).expect("write sup");
    let ours = read(&sup).expect("reads");
    let raw = dir.join("frames.rgb");
    let source = format!("color=c=black:s={width}x{height}:r=4:d=5,format=rgb24");
    let input = dir.join("ours.sup");
    let input = input.to_str().expect("path");
    // `-copyts`: ffmpeg would otherwise count the file's times from its first one.
    ffmpeg_run(
        &ff,
        &[
            "-copyts",
            "-f",
            "lavfi",
            "-i",
            &source,
            "-i",
            input,
            "-filter_complex",
            "[0:v][1:s]overlay=format=rgb,format=rgb24",
            "-f",
            "rawvideo",
            raw.to_str().expect("path"),
        ],
    );
    let frames = std::fs::read(&raw).expect("frames");
    let _ = std::fs::remove_dir_all(&dir);
    let size = usize::from(width) * usize::from(height) * 3;
    for frame in 0..20usize {
        let t = Tick::from_units(frame as i64, 4);
        let (worst, lit) = compare(&render(&ours, t), frames.get(frame * size..(frame + 1) * size).expect("frame"));
        assert!(worst <= 2, "{width}x{height}, frame {frame}: ffmpeg's colours differ from ours by up to {worst}");
        let due = ours.cues.iter().any(|c| c.start <= t && c.end.is_none_or(|e| t < e));
        assert_eq!(lit > 0, due, "frame {frame}: a cue shows exactly while one is due");
    }
}

#[test]
fn ffmpeg_shows_our_hd_sup_as_we_read_it() {
    ffmpeg_shows_what_we_read(1280, 720);
}

#[test]
fn ffmpeg_shows_our_sd_sup_as_we_read_it() {
    ffmpeg_shows_what_we_read(720, 480);
}
