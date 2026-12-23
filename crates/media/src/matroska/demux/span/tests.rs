//! Cue spans against the full index: the same samples for a fraction of the reads, and an error,
//! never other samples, when the Cues are wrong.

use std::cell::Cell;
use std::io::Cursor;

use crate::matroska::ebml::{write_id, write_unknown_size};
use crate::matroska::ids::*;
use crate::matroska::mux::{el, el_str, el_uint};
use crate::matroska::{
    ByteSource, CueSpan, Error, LacingMode, MkvFile, MkvWriter, MuxOptions, OpenOptions, Sample, TrackKind, TrackSpec, open, open_with,
};

const MS: i64 = 1_000_000;

/// Opened from its head and Cues, without scanning Clusters.
fn open_lazily<S: ByteSource>(src: S) -> MkvFile {
    open_with(src, &OpenOptions { index: false, ..OpenOptions::default() }).expect("open")
}

/// Counts the bytes read, and fails every read once `fail` is set.
struct Counting<'a> {
    data: &'a [u8],
    read: Cell<u64>,
    fail: Cell<bool>,
}

impl<'a> Counting<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, read: Cell::new(0), fail: Cell::new(false) }
    }
}

impl ByteSource for Counting<'_> {
    fn len(&self) -> u64 {
        self.data.len() as u64
    }
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> std::io::Result<()> {
        if self.fail.get() {
            return Err(std::io::ErrorKind::WouldBlock.into());
        }
        self.read.set(self.read.get() + buf.len() as u64);
        self.data.read_at(offset, buf)
    }
}

/// Panics unless the tables of `spans`, one after another, are those of the full index.
fn assert_union_is_full(name: &str, bytes: &[u8], lazy: &MkvFile, spans: &[CueSpan]) {
    let full = open(bytes).expect("full index");
    let mut clusters = Vec::new();
    let mut samples = vec![Vec::new(); lazy.tracks.len()];
    for span in spans {
        let part = lazy.index_span(bytes, span).unwrap_or_else(|e| panic!("{name}, {span:?}: {e}"));
        for (all, part) in samples.iter_mut().zip(part.samples) {
            all.extend(part.into_iter().map(|mut s| {
                s.cluster += clusters.len() as u32;
                s
            }));
        }
        clusters.extend(part.clusters);
    }
    assert_eq!(clusters, full.clusters, "{name}: clusters");
    assert_eq!(samples.len(), full.tracks.len(), "{name}");
    for (i, (a, b)) in samples.iter().zip(&full.tracks).enumerate() {
        assert_eq!(*a, b.samples, "{name}: track {i}");
    }
}

fn video() -> TrackSpec {
    let mut v = TrackSpec::new(TrackKind::Video, "V_MJPEG");
    v.video_size = Some((16, 16));
    v.default_duration_ns = Some(40 * MS as u64);
    v
}

fn audio() -> TrackSpec {
    let mut a = TrackSpec::new(TrackKind::Audio, "A_PCM/INT/LIT");
    a.audio = Some((48_000.0, 1, Some(16)));
    a.default_duration_ns = Some(10 * MS as u64);
    a
}

/// `frames` frames of 40 ms, a keyframe every ten, shown in the order I B B P; every video track
/// gets them. Audio track `i` starts at frame `audio_from[i]`.
fn written(video_tracks: Vec<TrackSpec>, audio_from: &[i64], frames: i64, size: usize, opts: MuxOptions) -> Vec<u8> {
    let videos = video_tracks.len();
    let tracks = video_tracks.into_iter().chain(audio_from.iter().map(|_| audio())).collect();
    let mut w = MkvWriter::new(Cursor::new(Vec::new()), tracks, opts).expect("writer");
    for k in 0..frames {
        let shown = match k % 10 {
            0 | 9 => k,
            n if n % 3 == 1 => k + 2,
            _ => k - 1,
        };
        for track in 0..videos {
            w.write_frame(track, shown * 40 * MS, k % 10 == 0, &vec![k as u8; size + track], None).expect("frame");
        }
        for (i, _) in audio_from.iter().enumerate().filter(|(_, from)| k >= **from) {
            for n in 0..4 {
                w.write_frame(videos + i, (k * 40 + n * 10) * MS, true, &[n as u8; 40], None).expect("frame");
            }
        }
    }
    w.finish().expect("finish").into_inner()
}

#[test]
fn a_span_of_a_long_file_reads_a_small_part_of_it() {
    let bytes = written(vec![video()], &[0], 3_000, 4_000, MuxOptions::default());
    let all = bytes.len() as u64;
    let src = Counting::new(&bytes);
    let file = open_lazily(&src);
    let spans = file.cue_spans(0).expect("spans");
    let middle = &spans[spans.len() / 2];
    let index = file.index_span(&src, middle).expect("span");
    assert!(index.samples.iter().all(|s| !s.is_empty()), "every track has samples in the span");
    assert!(src.read.get() * 20 < all, "the open and one span read {} of {all} bytes", src.read.get());
    // for contrast
    let src = Counting::new(&bytes);
    open(&src).expect("full index");
    assert!(src.read.get() * 2 > all, "the full index read {} of {all} bytes", src.read.get());
}

#[test]
fn the_spans_together_are_the_full_index() {
    for lacing in [LacingMode::None, LacingMode::Xiph, LacingMode::Ebml, LacingMode::FixedOrEbml] {
        let opts = || MuxOptions { lacing, ..MuxOptions::default() };
        let mut delayed = video();
        delayed.codec_delay_ns = 6_500_000;
        let mut no_duration = video();
        no_duration.default_duration_ns = None;
        for (name, bytes) in [
            ("video and audio", written(vec![video()], &[0], 95, 50, opts())),
            ("late audio before early audio", written(vec![video()], &[57, 0], 95, 50, opts())),
            ("two video tracks", written(vec![video(), video()], &[0], 95, 50, opts())),
            ("codec delay", written(vec![delayed], &[0], 95, 50, opts())),
            ("no DefaultDuration", written(vec![no_duration], &[0], 95, 50, opts())),
            ("audio only", written(vec![], &[0, 0], 95, 50, opts())),
        ] {
            let name = format!("{name}, {lacing:?}");
            let file = open_lazily(&bytes[..]);
            let spans = file.cue_spans(0).expect("spans");
            assert!(spans.len() > 2, "{name}: {} spans", spans.len());
            assert_union_is_full(&name, &bytes, &file, &spans);
            // a span's time is that of a sample in it, on the samples' own scale
            for span in &spans {
                let index = file.index_span(&bytes[..], span).expect("span");
                assert!(index.samples[0].iter().any(|s| Some(s.pts) == span.pts), "{name}: {span:?}");
            }
        }
    }
}

/// A cue: time in ticks, track number, Cluster position from the Segment's data.
type Cue = (u64, u64, u64);

/// Makes the cues of a file from each Cluster's (time, position).
type Cueing<'a> = &'a dyn Fn(&[(u64, u64)]) -> Vec<Cue>;

/// What [`built`] gives: the file and each Cluster's (time, position from the Segment's data).
struct Built {
    bytes: Vec<u8>,
    clusters: Vec<(u64, u64)>,
}

/// A keyframe at the time of its Cluster, `t`, and then a frame that refers to it, on track 1; a
/// laced block on track 2; and in every other Cluster a second keyframe. `forged` is put in the last
/// frame of the first Cluster.
fn cluster(t: u64, n: usize, unknown: bool, forged: &[u8]) -> Vec<u8> {
    let mut c = Vec::new();
    el_uint(&mut c, TIMESTAMP, t);
    el(&mut c, SIMPLE_BLOCK, &[0x82, 0, 0, 0x80 | 0x04, 1, 7, 7, 8, 8]); // two frames, fixed-size lacing
    let mut key = vec![0x81, 0, 0, 0x80];
    key.extend_from_slice(&[n as u8; 30]);
    el(&mut c, SIMPLE_BLOCK, &key);
    if n % 2 == 1 {
        let mut group = Vec::new();
        el(&mut group, BLOCK, &[0x81, 0, 60, 0, 5, 5]);
        el_uint(&mut group, BLOCK_DURATION, 33);
        el(&mut c, BLOCK_GROUP, &group); // no ReferenceBlock: a keyframe
    }
    let mut group = Vec::new();
    let mut block = vec![0x81, 0, 40, 0];
    block.extend_from_slice(&[n as u8; 20]);
    block.extend_from_slice(forged);
    el(&mut group, BLOCK, &block);
    el(&mut group, REFERENCE_BLOCK, &[0xD8]);
    el(&mut c, BLOCK_GROUP, &group);
    let mut out = Vec::new();
    if unknown {
        write_id(&mut out, CLUSTER);
        write_unknown_size(&mut out, 8);
        out.extend_from_slice(&c);
    } else {
        el(&mut out, CLUSTER, &c);
    }
    out
}

/// Eight Clusters 100 ticks apart, Tags and a Void among them, then the Cues that `cues` makes from
/// each Cluster's (time, position), behind a SeekHead. With `unknown`, the Clusters have unknown sizes,
/// and the Segment's size takes in a second file that follows.
fn built(unknown: bool, forged: &[u8], cues: Cueing<'_>) -> Built {
    let mut between = Vec::new();
    el(&mut between, TAGS, &[]);
    el(&mut between, VOID, &[0; 9]);
    laid_out(unknown, forged, &between, cues)
}

/// A SeekHead of (element ID, position from the Segment's data) entries.
fn seek_head(entries: &[(u32, u64)]) -> Vec<u8> {
    let mut seeks = Vec::new();
    for (id, at) in entries {
        let mut entry = Vec::new();
        el_uint(&mut entry, SEEK_ID, u64::from(*id));
        el(&mut entry, SEEK_POSITION, &at.to_be_bytes());
        el(&mut seeks, SEEK, &entry);
    }
    let mut out = Vec::new();
    el(&mut out, SEEK_HEAD, &seeks);
    out
}

/// The Cues of (time, track, position) entries.
fn cues_element(cues: &[Cue]) -> Vec<u8> {
    let mut points = Vec::new();
    for &(time, track, position) in cues {
        let mut p = Vec::new();
        el_uint(&mut p, CUE_TRACK, track);
        el_uint(&mut p, CUE_CLUSTER_POSITION, position);
        let mut point = Vec::new();
        el_uint(&mut point, CUE_TIME, time);
        el(&mut point, CUE_TRACK_POSITIONS, &p);
        el(&mut points, CUE_POINT, &point);
    }
    let mut out = Vec::new();
    el(&mut out, CUES, &points);
    out
}

/// [`built`] with `between` after the third Cluster. If that is an Info, only a second SeekHead, after
/// the Cues, lists it.
fn laid_out(unknown: bool, forged: &[u8], between: &[u8], cues: Cueing<'_>) -> Built {
    let head = |cues_at: u64, second_at: u64| {
        let mut s = seek_head(&[(CUES, cues_at), (SEEK_HEAD, second_at)]);
        let mut tracks = Vec::new();
        for (number, kind, codec) in [(1, 1, "V_MJPEG"), (2, 2, "A_PCM/INT/LIT")] {
            let mut t = Vec::new();
            el_uint(&mut t, TRACK_NUMBER, number);
            el_uint(&mut t, TRACK_TYPE, kind);
            el_str(&mut t, CODEC_ID, codec);
            if number == 1 {
                el_uint(&mut t, DEFAULT_DURATION, 40 * MS as u64);
            }
            el(&mut tracks, TRACK_ENTRY, &t);
        }
        el(&mut s, TRACKS, &tracks);
        s
    };
    let mut s = head(0, 0);
    let mut between_at = 0;
    let mut clusters = Vec::new();
    for n in 0..8usize {
        let t = n as u64 * 100;
        clusters.push((t, s.len() as u64));
        s.extend(cluster(t, n, unknown, if n == 0 { forged } else { &[] }));
        if n == 2 {
            between_at = s.len() as u64;
            s.extend_from_slice(between);
        }
    }
    let cues_at = s.len() as u64;
    s.extend(cues_element(&cues(&clusters)));
    s.splice(..head(0, 0).len(), head(cues_at, s.len() as u64));
    let info = between.starts_with(&INFO.to_be_bytes()).then_some((INFO, between_at));
    s.extend(seek_head(info.as_slice()));
    let mut bytes = Vec::new();
    let mut ebml = Vec::new();
    el_str(&mut ebml, DOC_TYPE, "matroska");
    el(&mut bytes, EBML, &ebml);
    if unknown {
        let mut second = Vec::new();
        el(&mut second, EBML, &ebml);
        el(&mut second, SEGMENT, &s);
        s.extend(second);
    }
    el(&mut bytes, SEGMENT, &s);
    Built { bytes, clusters }
}

/// The right cue of every Cluster for the video track.
fn every(clusters: &[(u64, u64)]) -> Vec<Cue> {
    clusters.iter().map(|&(t, at)| (t, 1, at)).collect()
}

#[test]
fn sparse_cues_and_unknown_sizes_still_cover_every_cluster() {
    for unknown in [false, true] {
        let cases: [(&str, &[usize], Cueing<'_>); 5] = [
            ("every Cluster", &[0, 1, 2, 3, 4, 5, 6, 7], &every),
            ("audio cued apart from video", &[0, 1, 2, 3, 4, 5, 6, 7], &|c| {
                every(c).into_iter().chain(c.iter().step_by(3).map(|&(t, at)| (t, 2, at))).collect()
            }),
            ("both keyframes of a Cluster", &[0, 1, 2, 3, 4, 5, 6, 7], &|c| {
                every(c).into_iter().chain(c.iter().skip(1).step_by(2).map(|&(t, at)| (t + 60, 1, at))).collect()
            }),
            ("not the first Clusters", &[0, 3, 6], &|c| vec![every(c)[3], every(c)[6]]),
            ("nothing after the third", &[0, 1, 2], &|c| every(c)[..3].to_vec()),
        ];
        for (name, starts, cues) in cases {
            let name = format!("{name}, unknown sizes {unknown}");
            // a Cluster of unknown size has no end of its own: only the next element ends it, so the
            // Cues can leave Clusters out there too
            let file = built(unknown, &[], cues);
            let lazy = open_lazily(&file.bytes[..]);
            let spans = lazy.cue_spans(0).expect("spans");
            let want: Vec<u64> = starts.iter().map(|&i| lazy.segment_data_start + file.clusters[i].1).collect();
            assert_eq!(spans.iter().map(|s| s.start).collect::<Vec<_>>(), want, "{name}");
            assert_union_is_full(&name, &file.bytes, &lazy, &spans);
        }
    }
}

#[test]
fn wrong_cues_are_an_error() {
    let forged = cluster(100, 1, false, &[]);
    for unknown in [false, true] {
        // where the bytes of `forged` lie in a file that holds them
        let plain = built(unknown, &forged, &every);
        let segment = open_lazily(&plain.bytes[..]).segment_data_start;
        let forged_at = plain.bytes.windows(forged.len()).position(|w| w == forged).expect("forged") as u64 - segment;
        let cases: [(&str, Cueing<'_>); 12] = [
            ("absent", &|_| Vec::new()),
            ("another track's only", &|c| c.iter().map(|&(t, at)| (t, 2, at)).collect()),
            ("past the end", &|c| c.iter().map(|&(t, at)| (t, 1, at + (1 << 40))).collect()),
            ("before the first Cluster", &|c| c.iter().map(|&(t, at)| (t, 1, at / 1000)).collect()),
            ("times past any timestamp", &|c| c.iter().map(|&(t, at)| (t + (1 << 63), 1, at)).collect()),
            ("times that name no frame", &|c| c.iter().map(|&(t, at)| (t + 1, 1, at)).collect()),
            ("times that name no keyframe", &|c| c.iter().map(|&(t, at)| (t + 40, 1, at)).collect()),
            ("two Clusters swapped", &|c| {
                let mut v = every(c);
                (v[3].2, v[4].2) = (v[4].2, v[3].2);
                v
            }),
            ("the time of the Cluster before", &|c| c.windows(2).map(|w| (w[0].0, 1, w[1].1)).collect()),
            ("a block, not a Cluster", &|c| c.iter().map(|&(t, at)| (t, 1, at + 12)).collect()),
            ("the Tags between Clusters", &|c| {
                let mut v = every(c);
                v[3].2 -= 16; // Tags (4 + 1 bytes) and Void (1 + 1 + 9)
                v
            }),
            ("a Cluster inside a frame", &|c| {
                let mut v = every(c);
                v[1].2 = forged_at;
                v
            }),
        ];
        for (name, cues) in cases {
            let file = built(unknown, &forged, cues);
            let lazy = open_lazily(&file.bytes[..]);
            let indexed: Result<Vec<_>, Error> = lazy.cue_spans(0).and_then(|s| s.iter().map(|s| lazy.index_span(&file.bytes[..], s)).collect());
            match indexed {
                Err(Error::Invalid(_)) => {}
                other => panic!("{name}, unknown sizes {unknown}: {other:?}"),
            }
        }
    }
}

#[test]
fn a_failed_read_is_told_from_wrong_cues_and_can_be_repeated() {
    let file = built(false, &[], &every);
    let src = Counting::new(&file.bytes);
    let lazy = open_lazily(&src);
    let spans = lazy.cue_spans(0).expect("spans");
    src.fail.set(true);
    assert!(matches!(lazy.index_span(&src, &spans[4]), Err(Error::Io(_))));
    src.fail.set(false);
    assert_eq!(lazy.index_span(&src, &spans[4]).expect("again"), lazy.index_span(&file.bytes[..], &spans[4]).expect("span"));
}

#[test]
fn a_span_that_starts_at_another_element_is_an_error_by_itself() {
    let tags_at = |c: &[(u64, u64)]| c[3].1 - 16; // Tags (4 + 1 bytes) and Void (1 + 1 + 9) before the Cluster
    let file = built(false, &[], &|c| vec![(300, 1, tags_at(c))]);
    let lazy = open_lazily(&file.bytes[..]);
    let spans = lazy.cue_spans(0).expect("spans");
    assert!(matches!(lazy.index_span(&file.bytes[..], &spans[1]), Err(Error::Invalid(_))));
}

#[test]
fn an_info_the_open_did_not_read_is_an_error() {
    // in place of the Tags and the Void: the full index takes its scale from here on
    let mut file = built(false, &[], &every);
    let lazy = open_lazily(&file.bytes[..]);
    let spans = lazy.cue_spans(0).expect("spans");
    let mut children = Vec::new();
    el(&mut children, TIMESTAMP_SCALE, &[1, 0, 0]);
    el(&mut children, VOID, &[0; 2]);
    let mut info = Vec::new();
    el(&mut info, INFO, &children);
    let end = spans[3].start as usize;
    file.bytes[end - info.len()..end].copy_from_slice(&info);
    assert_ne!(open(&file.bytes[..]).expect("full index").info, lazy.info);
    assert!(matches!(lazy.index_span(&file.bytes[..], &spans[2]), Err(Error::Invalid(_))));
}

/// Panics if a span, indexed without the others, gives other samples than the full index has there.
/// Returns how many spans gave samples.
fn assert_each_is_full_or_an_error(name: &str, bytes: &[u8], file: &MkvFile) -> usize {
    let full = open(bytes).expect("full index");
    let Ok(spans) = file.cue_spans(0) else { return 0 };
    let indexed = spans.iter().filter_map(|span| Some((span, file.index_span(bytes, span).ok()?)));
    indexed
        .map(|(span, index)| {
            for (i, (part, t)) in index.samples.iter().zip(&full.tracks).enumerate() {
                let bare = |s: &Sample| Sample { cluster: 0, ..*s };
                let want: Vec<_> = t.samples.iter().filter(|s| (span.start..span.end).contains(&s.block_offset)).map(bare).collect();
                assert_eq!(part.iter().map(bare).collect::<Vec<_>>(), want, "{name}: track {i} of {span:?}");
            }
        })
        .count()
}

#[test]
fn an_info_between_clusters_never_gives_other_durations() {
    let mut children = Vec::new();
    el_uint(&mut children, TIMESTAMP_SCALE, 2 * MS as u64);
    let mut info = Vec::new();
    el(&mut info, INFO, &children);
    let bytes = laid_out(false, &[], &info, &every).bytes;
    let lazy = open_lazily(&bytes[..]);
    assert!(lazy.seek_head.iter().any(|e| e.id == INFO), "the second SeekHead is read");
    assert_eq!(assert_each_is_full_or_an_error("listed, not read", &bytes, &lazy), 0);
    // read, but only after the Clusters before it were indexed with the other scale
    let full = open(&bytes[..]).expect("full index");
    assert_eq!(assert_each_is_full_or_an_error("read on the way", &bytes, &full), 0);
}

#[test]
fn a_span_kept_from_before_the_timestamp_scale_changed_is_an_error() {
    let mut children = Vec::new();
    el_uint(&mut children, TIMESTAMP_SCALE, 2 * MS as u64);
    let mut info = Vec::new();
    el(&mut info, INFO, &children);
    // the Cues of the first three Clusters come right after them, and then the Info
    let mut between = cues_element(&every(&built(false, &[], &every).clusters[..3]));
    between.extend_from_slice(&info);
    let bytes = laid_out(false, &[], &between, &|_| Vec::new()).bytes;
    let info_at = bytes.windows(info.len()).position(|w| w == info).expect("Info") as u64;
    let up_to = |index_limit| OpenOptions { index_limit, ..OpenOptions::default() };
    let mut file = open_with(&bytes[..], &up_to(Some(info_at))).expect("open");
    let spans = file.cue_spans(0).expect("spans");
    let before = file.index_span(&bytes[..], &spans[0]).expect("span");
    file.extend_index(&bytes[..], &up_to(None)).expect("the rest");
    assert_eq!(before.samples[0][0], file.tracks[0].samples[0], "the full index keeps the first scale here");
    assert!(matches!(file.index_span(&bytes[..], &spans[0]), Err(Error::Invalid(_))));
}

#[test]
fn a_cue_into_a_file_that_follows_a_segment_of_unknown_size_gives_no_samples() {
    let fourth = cluster(300, 3, true, &[]);
    let with_cue_at = |at: u64| built(true, &[], &|c| every(&c[..3]).into_iter().chain([(300, 1, at)]).collect()).bytes;
    let in_second = |bytes: &[u8]| bytes.windows(fourth.len()).rposition(|w| w == fourth).expect("second file") as u64;
    let guess = with_cue_at(1 << 10);
    let segment = open_lazily(&guess[..]).segment_data_start;
    let mut bytes = with_cue_at(in_second(&guess) - segment);
    assert_eq!(bytes.len(), guess.len(), "the cue did not move the second file");
    // the Segment's two-byte size: unknown
    let size = segment as usize - 2;
    bytes[size..size + 2].copy_from_slice(&[0x7F, 0xFF]);
    let lazy = open_lazily(&bytes[..]);
    assert!(lazy.live && lazy.cues.len() == 4, "{:?}", lazy.cues);
    assert_eq!(assert_each_is_full_or_an_error("chained", &bytes, &lazy), 0);
}

/// Whatever the bytes: no panic, no more read than a few times the span, and when every span of a
/// track gives samples, they are the full index's.
fn exercise(bytes: &[u8]) {
    let src = Counting::new(bytes);
    let Ok(lazy) = open_with(&src, &OpenOptions { index: false, ..OpenOptions::default() }) else { return };
    for track in 0..lazy.tracks.len().min(4) {
        let Ok(spans) = lazy.cue_spans(track) else { continue };
        assert!(spans.windows(2).all(|w| w[0].end == w[1].start && w[0].pts < w[1].pts), "{spans:?}");
        let mut whole = true;
        for span in &spans {
            src.read.set(0);
            whole &= lazy.index_span(&src, span).is_ok();
            // the window is refilled once more for every block body read apart from it
            assert!(src.read.get() <= 4 * (span.end - span.start) + 64, "{} bytes read for {span:?}", src.read.get());
        }
        if whole && open(bytes).is_ok() {
            assert_union_is_full("mutated", bytes, &lazy, &spans);
        }
    }
}

#[test]
fn hostile_input_never_panics_or_gives_other_samples() {
    let opts = |lacing| MuxOptions { lacing, cluster_duration_ns: 100 * MS as u64, ..MuxOptions::default() };
    let forged = cluster(100, 1, false, &[]);
    for (i, seed) in [
        written(vec![video()], &[0], 25, 30, opts(LacingMode::Xiph)),
        written(vec![video()], &[0], 25, 30, opts(LacingMode::Ebml)),
        built(false, &forged, &every).bytes,
        built(true, &[], &every).bytes,
    ]
    .iter()
    .enumerate()
    {
        craft_media_testkit::hostile::hammer(&format!("cue span seed {i}"), seed, 20_000, exercise);
    }
}
