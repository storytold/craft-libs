//! Hand-built files exercising features FFmpeg does not write: unknown-size Segment/Clusters,
//! header stripping, BlockGroups, Colour + mastering metadata, Chapters, Tags, Attachments, CRC-32.

use crate::matroska::codec::Codec;
use crate::matroska::ebml::{self, write_id, write_unknown_size};
use crate::matroska::ids::*;
use crate::matroska::mux::{el, el_float, el_str, el_uint};
use crate::matroska::track::ContentEncoding;
use crate::matroska::{ByteSource, Demuxer, MkvFile, OpenOptions, Packet, open_with};
use std::cell::{Cell, RefCell};

mod dolby_vision_mapping;
mod hostile;
mod store_reads;

fn block(track: u8, rel: i16, flags: u8, data: &[u8]) -> Vec<u8> {
    let mut b = vec![0x80 | track];
    b.extend_from_slice(&rel.to_be_bytes());
    b.push(flags);
    b.extend_from_slice(data);
    b
}

fn synthetic() -> Vec<u8> {
    synthetic_with(el_uint)
}

/// [`synthetic`] with each integer element written by `int_el`, so a test can change how the file
/// states it. The file holds every integer element the demuxer reads. `DateUTC` and
/// `DiscardPadding` are signed: their values keep the top bit of their shortest unsigned form
/// clear, so they read back the same.
fn synthetic_with(int_el: impl Fn(&mut Vec<u8>, u32, u64)) -> Vec<u8> {
    let mut f = Vec::new();
    let mut h = Vec::new();
    el_str(&mut h, DOC_TYPE, "matroska");
    int_el(&mut h, DOC_TYPE_VERSION, 4);
    int_el(&mut h, DOC_TYPE_READ_VERSION, 2);
    int_el(&mut h, EBML_MAX_ID_LENGTH, 4);
    int_el(&mut h, EBML_MAX_SIZE_LENGTH, 8);
    el(&mut f, EBML, &h);
    write_id(&mut f, SEGMENT);
    write_unknown_size(&mut f, 8);
    // a SeekHead entry for a Cluster: listed, but the demuxer follows only metadata entries
    let mut seek = Vec::new();
    int_el(&mut seek, SEEK_ID, u64::from(CLUSTER));
    int_el(&mut seek, SEEK_POSITION, 1);
    let mut seek_head = Vec::new();
    el(&mut seek_head, SEEK, &seek);
    el(&mut f, SEEK_HEAD, &seek_head);
    // Info with a correct CRC-32 and a Void
    let mut info = Vec::new();
    int_el(&mut info, TIMESTAMP_SCALE, 1_000_000);
    el_str(&mut info, TITLE, "Synthetic");
    int_el(&mut info, DATE_UTC, 1_000_000_000);
    el(&mut info, VOID, &[0; 3]);
    let mut crc_info = Vec::new();
    el(&mut crc_info, CRC32, &ebml::crc32(&info).to_le_bytes());
    crc_info.extend_from_slice(&info);
    el(&mut f, INFO, &crc_info);
    // Tracks
    let mut v = Vec::new();
    int_el(&mut v, TRACK_NUMBER, 1);
    int_el(&mut v, TRACK_UID, 11);
    int_el(&mut v, TRACK_TYPE, 1);
    int_el(&mut v, FLAG_ENABLED, 1);
    int_el(&mut v, FLAG_DEFAULT, 1);
    int_el(&mut v, FLAG_FORCED, 0);
    int_el(&mut v, FLAG_HEARING_IMPAIRED, 0);
    int_el(&mut v, FLAG_LACING, 0);
    el_str(&mut v, CODEC_ID, "V_MPEG4/ISO/AVC");
    el(&mut v, CODEC_PRIVATE, &[1, 0x64, 0, 0x1F]);
    int_el(&mut v, DEFAULT_DURATION, 40_000_000);
    let mut mm = Vec::new();
    for (id, val) in
        [(PRIMARY_R_X, 0.708), (PRIMARY_R_Y, 0.292), (PRIMARY_G_X, 0.17), (PRIMARY_G_Y, 0.797), (PRIMARY_B_X, 0.131), (PRIMARY_B_Y, 0.046)]
    {
        el_float(&mut mm, id, val);
    }
    el_float(&mut mm, WHITE_POINT_X, 0.3127);
    el_float(&mut mm, WHITE_POINT_Y, 0.329);
    el_float(&mut mm, LUMINANCE_MAX, 1000.0);
    el_float(&mut mm, LUMINANCE_MIN, 0.0001);
    let mut col = Vec::new();
    int_el(&mut col, MATRIX_COEFFICIENTS, 9);
    int_el(&mut col, BITS_PER_CHANNEL, 10);
    int_el(&mut col, CHROMA_SUBSAMPLING_HORZ, 1);
    int_el(&mut col, CHROMA_SUBSAMPLING_VERT, 1);
    int_el(&mut col, CB_SUBSAMPLING_HORZ, 0);
    int_el(&mut col, CB_SUBSAMPLING_VERT, 0);
    int_el(&mut col, CHROMA_SITING_HORZ, 1);
    int_el(&mut col, CHROMA_SITING_VERT, 2);
    int_el(&mut col, RANGE, 2);
    int_el(&mut col, TRANSFER_CHARACTERISTICS, 16);
    int_el(&mut col, PRIMARIES, 9);
    int_el(&mut col, MAX_CLL, 1000);
    int_el(&mut col, MAX_FALL, 400);
    el(&mut col, MASTERING_METADATA, &mm);
    let mut vid = Vec::new();
    int_el(&mut vid, PIXEL_WIDTH, 1440);
    int_el(&mut vid, PIXEL_HEIGHT, 1080);
    int_el(&mut vid, DISPLAY_WIDTH, 1920);
    int_el(&mut vid, DISPLAY_HEIGHT, 1080);
    int_el(&mut vid, DISPLAY_UNIT, 0);
    // no crop: the pixel aspect is that of the whole picture
    for id in [PIXEL_CROP_TOP, PIXEL_CROP_BOTTOM, PIXEL_CROP_LEFT, PIXEL_CROP_RIGHT] {
        int_el(&mut vid, id, 0);
    }
    int_el(&mut vid, FLAG_INTERLACED, 2);
    int_el(&mut vid, FIELD_ORDER, 0);
    int_el(&mut vid, STEREO_MODE, 0);
    int_el(&mut vid, ALPHA_MODE, 0);
    el(&mut vid, COLOUR, &col);
    // rectangular, a quarter turn clockwise (portrait phone video)
    let mut proj = Vec::new();
    int_el(&mut proj, PROJECTION_TYPE, 0);
    el_float(&mut proj, PROJECTION_POSE_ROLL, -90.0);
    el(&mut vid, PROJECTION, &proj);
    el(&mut v, VIDEO, &vid);
    // header stripping: every frame starts with 00 00 00 01
    let mut comp = Vec::new();
    int_el(&mut comp, CONTENT_COMP_ALGO, 3);
    el(&mut comp, CONTENT_COMP_SETTINGS, &[0, 0, 0, 1]);
    let mut enc = Vec::new();
    el(&mut enc, CONTENT_COMPRESSION, &comp);
    let mut encs = Vec::new();
    el(&mut encs, CONTENT_ENCODING, &enc);
    el(&mut v, CONTENT_ENCODINGS, &encs);
    let mut a = Vec::new();
    int_el(&mut a, TRACK_NUMBER, 2);
    int_el(&mut a, TRACK_TYPE, 2);
    el_str(&mut a, CODEC_ID, "A_AAC/MPEG4/LC/SBR");
    el_str(&mut a, LANGUAGE, "ger");
    // no delay: it would move the packet timestamps
    int_el(&mut a, CODEC_DELAY, 0);
    int_el(&mut a, SEEK_PRE_ROLL, 80_000_000);
    let mut au = Vec::new();
    el_float(&mut au, SAMPLING_FREQUENCY, 24000.0);
    el_float(&mut au, OUTPUT_SAMPLING_FREQUENCY, 48000.0);
    int_el(&mut au, CHANNELS, 2);
    int_el(&mut au, BIT_DEPTH, 16);
    el(&mut a, AUDIO, &au);
    // two encodings that strip no bytes, so only their order shows
    let mut encs = Vec::new();
    for (order, scope) in [(0, 1), (1, 2)] {
        let mut comp = Vec::new();
        int_el(&mut comp, CONTENT_COMP_ALGO, 3);
        let mut enc = Vec::new();
        int_el(&mut enc, CONTENT_ENCODING_ORDER, order);
        int_el(&mut enc, CONTENT_ENCODING_SCOPE, scope);
        int_el(&mut enc, CONTENT_ENCODING_TYPE, 0);
        el(&mut enc, CONTENT_COMPRESSION, &comp);
        el(&mut encs, CONTENT_ENCODING, &enc);
    }
    el(&mut a, CONTENT_ENCODINGS, &encs);
    let mut tr = Vec::new();
    el(&mut tr, TRACK_ENTRY, &v);
    el(&mut tr, TRACK_ENTRY, &a);
    el(&mut f, TRACKS, &tr);
    // Chapters
    let mut disp = Vec::new();
    el_str(&mut disp, CHAP_STRING, "Intro");
    let mut atom = Vec::new();
    int_el(&mut atom, CHAPTER_UID, 5);
    int_el(&mut atom, CHAPTER_TIME_START, 0);
    int_el(&mut atom, CHAPTER_TIME_END, 40_000_000);
    int_el(&mut atom, CHAPTER_FLAG_HIDDEN, 0);
    int_el(&mut atom, CHAPTER_FLAG_ENABLED, 1);
    el(&mut atom, CHAPTER_DISPLAY, &disp);
    let mut ed = Vec::new();
    int_el(&mut ed, EDITION_UID, 3);
    int_el(&mut ed, EDITION_FLAG_HIDDEN, 0);
    int_el(&mut ed, EDITION_FLAG_DEFAULT, 1);
    int_el(&mut ed, EDITION_FLAG_ORDERED, 0);
    el(&mut ed, CHAPTER_ATOM, &atom);
    let mut ch = Vec::new();
    el(&mut ch, EDITION_ENTRY, &ed);
    el(&mut f, CHAPTERS, &ch);
    // Attachments
    let mut af = Vec::new();
    el_str(&mut af, FILE_NAME, "font.ttf");
    el_str(&mut af, FILE_MEDIA_TYPE, "font/ttf");
    int_el(&mut af, FILE_UID, 77);
    el(&mut af, FILE_DATA, &[9; 100]);
    let mut att = Vec::new();
    el(&mut att, ATTACHED_FILE, &af);
    el(&mut f, ATTACHMENTS, &att);
    // Cues for a track the file does not have, so seeking still finds no cue
    let mut pos = Vec::new();
    int_el(&mut pos, CUE_TRACK, 9);
    int_el(&mut pos, CUE_CLUSTER_POSITION, 7);
    int_el(&mut pos, CUE_RELATIVE_POSITION, 3);
    int_el(&mut pos, CUE_BLOCK_NUMBER, 1);
    int_el(&mut pos, CUE_DURATION, 40);
    let mut point = Vec::new();
    int_el(&mut point, CUE_TIME, 1000);
    el(&mut point, CUE_TRACK_POSITIONS, &pos);
    let mut cues = Vec::new();
    el(&mut cues, CUE_POINT, &point);
    el(&mut f, CUES, &cues);
    // Cluster 1 (unknown size): keyframe SimpleBlock, BlockGroup with ReferenceBlock + duration
    write_id(&mut f, CLUSTER);
    write_unknown_size(&mut f, 1);
    int_el(&mut f, TIMESTAMP, 1000);
    el(&mut f, SIMPLE_BLOCK, &block(1, 0, 0x80, &[0x65, 1, 2]));
    el(&mut f, SIMPLE_BLOCK, &block(2, 5, 0x80, &[0xAA; 10]));
    let mut g = Vec::new();
    el(&mut g, BLOCK, &block(1, 40, 0, &[0x41, 3]));
    el(&mut g, REFERENCE_BLOCK, &[0xD8]);
    int_el(&mut g, BLOCK_DURATION, 80);
    int_el(&mut g, DISCARD_PADDING, 1000);
    let mut more = Vec::new();
    int_el(&mut more, BLOCK_ADD_ID, 1);
    el(&mut more, BLOCK_ADDITIONAL, &[7, 7]);
    let mut additions = Vec::new();
    el(&mut additions, BLOCK_MORE, &more);
    el(&mut g, BLOCK_ADDITIONS, &additions);
    el(&mut f, BLOCK_GROUP, &g);
    el(&mut f, SIMPLE_BLOCK, &block(9, 0, 0x80, &[1])); // unknown track: ignored
    // Cluster 2 (unknown size), ended by Tags
    write_id(&mut f, CLUSTER);
    write_unknown_size(&mut f, 8);
    int_el(&mut f, TIMESTAMP, 1120);
    el(&mut f, SIMPLE_BLOCK, &block(1, 0, 0x80, &[0x65, 4]));
    let mut st = Vec::new();
    el_str(&mut st, TAG_NAME, "ARTIST");
    el_str(&mut st, TAG_STRING, "Nobody");
    int_el(&mut st, TAG_DEFAULT, 1);
    let mut tg = Vec::new();
    let mut tgt = Vec::new();
    int_el(&mut tgt, TARGET_TYPE_VALUE, 30);
    int_el(&mut tgt, TAG_TRACK_UID, 11);
    int_el(&mut tgt, TAG_EDITION_UID, 3);
    int_el(&mut tgt, TAG_CHAPTER_UID, 5);
    int_el(&mut tgt, TAG_ATTACHMENT_UID, 77);
    el(&mut tg, TARGETS, &tgt);
    el(&mut tg, SIMPLE_TAG, &st);
    let mut tags = Vec::new();
    el(&mut tags, TAG, &tg);
    el(&mut f, TAGS, &tags);
    f
}

fn assert_synthetic_metadata(f: &MkvFile, bytes: &[u8]) {
    assert!(f.live);
    assert!(f.warnings.is_empty(), "{:?}", f.warnings);
    assert_eq!((f.crc_checked, f.crc_errors.len()), (1, 0));
    assert_eq!(f.info.title.as_deref(), Some("Synthetic"));
    let video = &f.tracks[0];
    assert!(matches!(&video.codec, Codec::Avc { avcc } if avcc[1] == 0x64));
    let info = video.video.as_ref().unwrap();
    assert_eq!(info.pixel_aspect(), (4, 3));
    assert_eq!(info.projection.as_ref().map(|projection| projection.roll), Some(-90.0));
    assert_eq!(info.display_rotation(), Some(1));
    let color = info.color.as_ref().unwrap();
    assert!(color.full_range());
    assert_eq!(
        (color.matrix_coefficients, color.transfer_characteristics, color.primaries, color.max_cll, color.max_fall),
        (Some(9), Some(16), Some(9), Some(1000), Some(400))
    );
    let mastering = color.mastering.as_ref().unwrap();
    assert_eq!(mastering.primaries[1], (0.17, 0.797));
    assert_eq!(mastering.white_point, (0.3127, 0.329));
    assert_eq!((mastering.luminance_max, mastering.luminance_min), (1000.0, 0.0001));
    assert_eq!(video.encodings, vec![ContentEncoding::HeaderStripping { bytes: vec![0, 0, 0, 1], scope: 1 }]);
    // Legacy AAC ID synthesizes explicit SBR signaling (LC, 24 kHz, stereo to 48 kHz).
    assert_eq!(f.tracks[1].codec, Codec::Aac { asc: vec![0x13, 0x10, 0x56, 0xE5, 0x98] });
    assert_eq!(f.tracks[1].language, "ger");
    assert_eq!(f.chapters[0].chapters[0].title(), Some("Intro"));
    assert_eq!(f.chapters[0].chapters[0].end_ns, Some(40_000_000));
    assert_eq!(f.attachments.len(), 1);
    let attachment = &f.attachments[0];
    assert_eq!((attachment.name.as_str(), attachment.media_type.as_str(), attachment.uid), ("font.ttf", "font/ttf", 77));
    assert_eq!(&bytes[attachment.data_offset as usize..][..100], &[9; 100]);
    assert_eq!(f.tags[0].targets.track_uids, vec![11]);
    assert_eq!(f.tags[0].simple[0].string.as_deref(), Some("Nobody"));
    assert_eq!(f.clusters.len(), 2);
    assert_eq!(video.samples.len(), 3);
    assert_eq!(video.keyframes(), &[0, 2]);
}

fn assert_synthetic_packets(f: &MkvFile, bytes: &[u8]) {
    let packets: Vec<Packet> = Demuxer::from_slice(bytes).unwrap().map(|packet| packet.unwrap()).collect();
    assert_eq!(packets.len(), 4);
    assert_eq!((packets[0].track, packets[0].pts, packets[0].keyframe, packets[0].duration), (0, 1000, true, 40));
    assert_eq!(packets[0].data, [0, 0, 0, 1, 0x65, 1, 2]);
    assert_eq!((packets[1].track, packets[1].pts, packets[1].data.len()), (1, 1005, 10));
    assert_eq!((packets[2].pts, packets[2].keyframe, packets[2].duration), (1040, false, 80));
    assert_eq!(packets[2].data, [0, 0, 0, 1, 0x41, 3]);
    assert_eq!((packets[3].pts, packets[3].pts_ns), (1120, 1_120_000_000));
    assert_eq!(f.read_sample(bytes, 0, 1).unwrap(), packets[2].data);
}

fn assert_crc_mismatch_is_reported(bytes: &[u8]) {
    let mut corrupted = bytes.to_vec();
    let title = corrupted.windows(9).position(|window| window == b"Synthetic").unwrap();
    corrupted[title] = b's';
    let file = open_with(&corrupted[..], &OpenOptions { index: true, verify_crc: true, index_limit: None }).unwrap();
    assert_eq!(file.crc_errors.len(), 1);
}

fn assert_seek_builds_an_index(bytes: &[u8]) {
    let mut demuxer = Demuxer::with_options(bytes, OpenOptions { index: false, verify_crc: false, index_limit: None }).unwrap();
    assert_eq!(demuxer.file().tracks.len(), 2);
    assert_eq!(demuxer.seek(0, 1_100_000_000).unwrap().pts, 1000);
    assert_eq!(demuxer.seek(0, 1_130_000_000).unwrap().pts, 1120);
    assert_eq!(demuxer.next_packet().unwrap().unwrap().pts, 1120);
    assert!(demuxer.file().indexed);
}

#[test]
fn synthetic_file() {
    let bytes = synthetic();
    let file = open_with(&bytes[..], &OpenOptions { index: true, verify_crc: true, index_limit: None }).unwrap();
    assert_synthetic_metadata(&file, &bytes);
    assert_synthetic_packets(&file, &bytes);
    assert_crc_mismatch_is_reported(&bytes);
    assert_seek_builds_an_index(&bytes);
}

/// Integer element data a byte longer than an integer can be, whose first 8 bytes state `v`.
fn over_long(v: u64) -> Vec<u8> {
    let mut data = vec![0; ebml::MAX_INT_LEN + 1];
    data[..8].copy_from_slice(&v.to_be_bytes());
    data
}

/// What a reader makes of a file: all that `open` parses, and every packet the `Demuxer` reads.
fn read_all(bytes: &[u8]) -> String {
    let file = open_with(bytes, &OpenOptions { index: true, verify_crc: true, index_limit: None });
    let packets = Demuxer::from_slice(bytes).map(|demuxer| demuxer.collect::<Vec<_>>());
    format!("{file:?}\n{packets:?}")
}

/// [`synthetic`] with its `target`-th integer element written by `write`, after a valid copy of it
/// when `after_valid`.
fn synthetic_with_one(target: usize, after_valid: bool, write: impl Fn(&mut Vec<u8>, u32)) -> Vec<u8> {
    let written = Cell::new(0);
    synthetic_with(|out, id, v| {
        let i = written.replace(written.get() + 1);
        if i != target || after_valid {
            el_uint(out, id, v);
        }
        if i == target {
            write(out, id);
        }
    })
}

/// Each integer element of [`synthetic`] in turn, made over-long (alone, or after a valid copy):
/// the file reads exactly as it does with a Void of the same size in its place.
#[test]
fn an_integer_element_over_eight_bytes_reads_as_if_it_were_not_there() {
    let ids = RefCell::new(Vec::new());
    synthetic_with(|out, id, v| {
        ids.borrow_mut().push(id);
        el_uint(out, id, v);
    });
    let mut wrong = Vec::new();
    for (target, &id) in ids.borrow().iter().enumerate() {
        for after_valid in [false, true] {
            // a Void of the same size (its ID and size take a byte each) keeps every offset
            let absent = read_all(&synthetic_with_one(target, after_valid, |out, id| {
                let mut element = Vec::new();
                el(&mut element, id, &over_long(0));
                el(out, VOID, &vec![0; element.len() - 2]);
            }));
            for first in [0, 1, 256] {
                if read_all(&synthetic_with_one(target, after_valid, |out, id| el(out, id, &over_long(first)))) != absent {
                    wrong.push(format!("integer {target} (0x{id:X}), after a valid copy: {after_valid}, first 8 bytes stating {first}"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "over-long integers read differently from a file without them:\n{}", wrong.join("\n"));
}

/// An in-memory [`crate::matroska::IndexStore`] that counts what it is asked for one key, and
/// serves only the thread that made it: other tests open files, the same one too, while it is
/// registered, and they neither find nor save anything in it.
struct CountingStore {
    key: String,
    thread: std::thread::ThreadId,
    kept: std::sync::Mutex<std::collections::HashMap<String, Vec<u8>>>,
    loads: std::sync::atomic::AtomicUsize,
    saves: std::sync::atomic::AtomicUsize,
}

impl CountingStore {
    fn new(key: String) -> Self {
        CountingStore {
            key,
            thread: std::thread::current().id(),
            kept: std::sync::Mutex::default(),
            loads: std::sync::atomic::AtomicUsize::new(0),
            saves: std::sync::atomic::AtomicUsize::new(0),
        }
    }

    fn counts(&self) -> (usize, usize) {
        (self.loads.load(std::sync::atomic::Ordering::SeqCst), self.saves.load(std::sync::atomic::Ordering::SeqCst))
    }
}

impl crate::matroska::IndexStore for CountingStore {
    fn load(&self, key: &str) -> Option<Vec<u8>> {
        if std::thread::current().id() != self.thread {
            return None;
        }
        if key == self.key {
            self.loads.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
        self.kept.lock().unwrap().get(key).cloned()
    }
    fn save(&self, key: &str, index: &[u8]) {
        if std::thread::current().id() != self.thread {
            return;
        }
        if key == self.key {
            self.saves.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
        self.kept.lock().unwrap().insert(key.to_owned(), index.to_vec());
    }
}

/// Held by each test that registers a store: one store serves the whole process.
static STORE_TESTS: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Bytes in memory with a content version, as a file on disk has one, so the store is used for
/// them (a plain buffer has none, and is scanned at every open).
struct Versioned<'a>(&'a [u8]);

impl ByteSource for Versioned<'_> {
    fn len(&self) -> u64 {
        self.0.len() as u64
    }
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> std::io::Result<()> {
        self.0.read_at(offset, buf)
    }
    fn content_version(&self) -> Option<Vec<u8>> {
        Some(vec![1])
    }
}

/// The key an open of `src` saves its tables under (`None` for a source without a content
/// version, which does not use the store).
fn store_key<S: ByteSource + ?Sized>(src: &S) -> Option<String> {
    crate::matroska::index_store::key_of(src, &src.content_version()?)
}

/// A store registered for as long as this lives: dropping it (at the end of a scope, or when an
/// assertion fails) registers again the store that was registered before.
struct Registered(Option<std::sync::Arc<dyn crate::matroska::IndexStore>>);

impl Registered {
    fn new(store: std::sync::Arc<dyn crate::matroska::IndexStore>) -> Self {
        let before = crate::matroska::index_store::index_store();
        crate::matroska::set_index_store(Some(store));
        Registered(before)
    }
}

impl Drop for Registered {
    fn drop(&mut self) {
        crate::matroska::set_index_store(self.0.take());
    }
}

/// The parts of an open file the scan builds or reads after the clusters, its Info and SeekHead
/// entries, and its warnings.
fn scanned(f: &MkvFile) -> String {
    let tracks: Vec<_> = f.tracks.iter().map(|t| (t.number, t.samples.clone(), t.keyframes().to_vec())).collect();
    let rest = (&f.info, &f.seek_head, &f.cues, &f.chapters, &f.tags, &f.attachments, f.first_cluster, f.indexed, &f.warnings);
    format!("{:?} {tracks:?} {rest:?}", f.clusters)
}

/// A file's sample tables are saved to the registered store after a scan and taken from it at the
/// next open, which then gives the same file (its Chapters and Attachments before the clusters,
/// its Tags after them, in an unknown-size Segment). Tables that do not fit the file, or that were
/// damaged in the store, are not used: it is scanned again (and saved again). Elements after the
/// clusters are read in the scan's order, not first those the SeekHead points at, and the scan's
/// warnings come back with the tables. A buffer without a content version does not use the store.
#[test]
fn an_index_store_keeps_the_scan() {
    let _serial = STORE_TESTS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let bytes = synthetic();
    let plain = OpenOptions { index: true, verify_crc: false, index_limit: None };
    let reference = open_with(&bytes[..], &plain).unwrap();
    assert!(store_key(&bytes[..]).is_none());
    let key = store_key(&Versioned(&bytes)).unwrap();
    let store = std::sync::Arc::new(CountingStore::new(key.clone()));
    let registered = Registered::new(store.clone());
    let counts = || store.counts();
    // Scanned and saved.
    let first = open_with(Versioned(&bytes), &plain).unwrap();
    assert_eq!(counts(), (1, 1));
    // Taken from the store: the same file.
    let second = open_with(Versioned(&bytes), &plain).unwrap();
    assert_eq!(counts(), (2, 1));
    // A buffer without a content version is scanned, and nothing is saved for it.
    let plain_buffer = open_with(&bytes[..], &plain).unwrap();
    assert_eq!(scanned(&plain_buffer), scanned(&reference));
    assert_eq!(counts(), (2, 1));
    assert_eq!(store.kept.lock().unwrap().len(), 1);
    assert_eq!(scanned(&first), scanned(&reference));
    assert_eq!(scanned(&second), scanned(&reference));
    assert_eq!(second.info.title.as_deref(), Some("Synthetic"));
    // The packets of a Demuxer over a plain buffer (no store), and the samples of the file from it.
    assert_synthetic_packets(&second, &bytes);
    assert_eq!(counts(), (2, 1));
    // A Demuxer opens through the store too, and reads the same packets.
    let demuxer = Demuxer::new(Versioned(&bytes)).unwrap();
    assert_eq!(scanned(demuxer.file()), scanned(&reference));
    assert_eq!(counts(), (3, 1));
    let packets: Vec<String> = demuxer.map(|packet| format!("{:?}", packet.unwrap())).collect();
    let scanned_packets: Vec<String> = Demuxer::from_slice(&bytes).unwrap().map(|packet| format!("{:?}", packet.unwrap())).collect();
    assert_eq!(packets, scanned_packets);
    assert_eq!(counts(), (3, 1));
    // Saved clusters that are not Clusters in the file (an index saved whole, its checksum
    // matching): scanned again, and saved again.
    {
        let mut kept = store.kept.lock().unwrap();
        let saved = kept.get_mut(&key).unwrap();
        // The first saved cluster's offset (after the magic, the length and the cluster count).
        let at = 8 + 8 + 8;
        let offset = u64::from_le_bytes(saved[at..at + 8].try_into().unwrap());
        saved[at..at + 8].copy_from_slice(&(offset - 1).to_le_bytes());
        saved.truncate(saved.len() - 8);
        crate::matroska::index_store::seal(saved);
    }
    let third = open_with(Versioned(&bytes), &plain).unwrap();
    assert_eq!(scanned(&third), scanned(&reference));
    assert_eq!(counts(), (4, 2));
    // An index damaged in the store (its checksum does not match): scanned again, and saved again.
    {
        let mut kept = store.kept.lock().unwrap();
        let saved = kept.get_mut(&key).unwrap();
        let middle = saved.len() / 2;
        saved[middle] ^= 0x10;
    }
    let fourth = open_with(Versioned(&bytes), &plain).unwrap();
    assert_eq!(scanned(&fourth), scanned(&reference));
    assert_eq!(counts(), (5, 3));
    // With CRC checks or an index limit the store is not used: a limited open stops at the limit
    // and can go on from there, though the store holds the whole index.
    let _ = open_with(Versioned(&bytes), &OpenOptions { index: true, verify_crc: true, index_limit: None }).unwrap();
    assert_eq!(counts(), (5, 3));
    assert!(reference.clusters.len() >= 2);
    let limit = reference.clusters[1].offset;
    let limited = open_with(Versioned(&bytes), &OpenOptions { index: true, verify_crc: false, index_limit: Some(limit) }).unwrap();
    assert_eq!(counts(), (5, 3));
    assert_eq!(limited.clusters.len(), 1);
    assert!(!limited.indexed);
    assert!(limited.index_end.is_some_and(|end| end <= limit), "{:?}", limited.index_end);
    drop(registered);
    the_store_keeps_the_order_of_elements_after_the_clusters();
    the_store_keeps_the_scan_warnings();
}

/// The tables of `bytes` are saved, then changed in the store by `change` and saved whole (their
/// checksum matches): the next open does not use them, but scans the file again and saves them anew.
fn scanned_again_after(bytes: &[u8], change: impl FnOnce(&mut MkvFile)) {
    use crate::matroska::index_store;
    let _serial = STORE_TESTS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let plain = OpenOptions::default();
    let mut file = open_with(bytes, &plain).unwrap();
    let reference = scanned(&file);
    let key = store_key(&Versioned(bytes)).unwrap();
    let store = std::sync::Arc::new(CountingStore::new(key.clone()));
    let registered = Registered::new(store.clone());
    assert_eq!(scanned(&open_with(Versioned(bytes), &plain).unwrap()), reference);
    assert_eq!(scanned(&open_with(Versioned(bytes), &plain).unwrap()), reference);
    assert_eq!(store.counts(), (2, 1));
    change(&mut file);
    {
        let mut kept = store.kept.lock().unwrap();
        let saved = kept.get_mut(&key).unwrap();
        let len = bytes.len() as u64;
        let elements = index_store::decode(saved, len).unwrap().elements;
        let tracks: Vec<_> = file.tracks.iter().map(|t| (t.number, t.samples.as_slice(), t.keyframes())).collect();
        let changed = index_store::encode(&file.clusters, &tracks, &elements, &file.warnings, len);
        assert_ne!(&changed, saved);
        *saved = changed;
    }
    assert_eq!(scanned(&open_with(Versioned(bytes), &plain).unwrap()), reference);
    assert_eq!(store.counts(), (3, 2));
    assert_eq!(scanned(&open_with(Versioned(bytes), &plain).unwrap()), reference);
    assert_eq!(store.counts(), (4, 2));
    drop(registered);
}

/// Used, they would make a file with clusters one without: no packets, nothing to seek to.
#[test]
fn saved_tables_without_clusters_are_not_used_for_a_file_with_one() {
    scanned_again_after(&synthetic(), |f| {
        f.clusters.clear();
        for t in &mut f.tracks {
            t.samples.clear();
            t.sync.clear();
        }
    });
}

/// Every saved cluster is one of the file, but the first of them is missing.
#[test]
fn saved_tables_that_miss_the_first_cluster_are_not_used() {
    scanned_again_after(&spread_clusters(3, 100, 0, 0), |f| {
        f.clusters.remove(0);
        f.tracks[0].samples.remove(0);
        f.tracks[0].samples.iter_mut().for_each(|s| s.cluster -= 1);
        f.tracks[0].sync.pop();
    });
}

/// A frame's position inside its cluster and its block, but not where the frame starts: a read of
/// the sample would give other bytes.
#[test]
fn a_saved_sample_that_is_not_its_blocks_frame_is_not_used() {
    scanned_again_after(&spread_clusters(3, 100, 0, 0), |f| {
        let s = &mut f.tracks[0].samples[0];
        (s.offset, s.size) = (s.offset + 1, s.size - 1);
    });
}

/// A sample that names a block of the file, with that block's frame, but of another track.
#[test]
fn a_saved_sample_at_another_tracks_block_is_not_used() {
    scanned_again_after(&hostile::muxed(hostile::LacingMode::None), |f| {
        let other = f.tracks[1].samples[0];
        let s = &mut f.tracks[0].samples[0];
        (s.offset, s.size, s.cluster, s.block_offset, s.lace) = (other.offset, other.size, other.cluster, other.block_offset, other.lace);
    });
}

/// More damaged Clusters than a scan warns about: its warnings, the most any scan gives, come back
/// from the store. A saved list with one more is not used.
#[test]
fn more_saved_warnings_than_a_scan_keeps_are_not_used() {
    let damaged = 300;
    let mut bytes = spread_clusters(1, 100, 0, 0);
    for n in 1..=damaged {
        let mut c = Vec::new();
        el_uint(&mut c, TIMESTAMP, n * 40);
        // A Void that says it is 100 bytes long, at the end of the Cluster.
        write_id(&mut c, VOID);
        ebml::write_size(&mut c, 100, 1);
        el(&mut bytes, CLUSTER, &c);
    }
    scanned_again_after(&bytes, |f| {
        assert!(f.warnings.len() < f.clusters.len() - 1, "a warning for every damaged cluster");
        f.warnings.push(String::new());
    });
}

/// Tables saved in the form before this one, from a scan that read an integer element over 8 bytes
/// by its first 8 (here a second Timestamp in the cluster): whole, and they fit the file, but with
/// other sample times than a scan gives now. The file is scanned again and its tables saved anew.
#[test]
fn tables_saved_in_an_earlier_form_are_not_used() {
    use crate::matroska::index_store;
    let _serial = STORE_TESTS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut v = Vec::new();
    el_uint(&mut v, TRACK_NUMBER, 1);
    el_uint(&mut v, TRACK_TYPE, 1);
    el_str(&mut v, CODEC_ID, "V_MPEG4/ISO/AVC");
    let mut content = el_to(TIMESTAMP, &over_long(5000));
    el(&mut content, SIMPLE_BLOCK, &block(1, 0, 0x80, &[0x65, 1]));
    let bytes = with_tracks(&[v], 1000, &content);
    let plain = OpenOptions::default();
    let mut file = open_with(&bytes[..], &plain).unwrap();
    let reference = scanned(&file);
    assert_eq!(file.tracks[0].samples[0].pts, 1000);
    file.clusters[0].timestamp = 5000;
    file.tracks[0].samples[0].pts = 5000;
    let tracks: Vec<_> = file.tracks.iter().map(|t| (t.number, t.samples.as_slice(), t.keyframes())).collect();
    let mut earlier = index_store::encode(&file.clusters, &tracks, &[], &file.warnings, bytes.len() as u64);
    earlier[..8].copy_from_slice(b"CMKVIX03");
    earlier.truncate(earlier.len() - 8);
    index_store::seal(&mut earlier);
    let key = store_key(&Versioned(&bytes)).unwrap();
    let store = std::sync::Arc::new(CountingStore::new(key.clone()));
    store.kept.lock().unwrap().insert(key, earlier);
    let registered = Registered::new(store.clone());
    assert_eq!(scanned(&open_with(Versioned(&bytes), &plain).unwrap()), reference);
    assert_eq!(store.counts(), (1, 1));
    assert_eq!(scanned(&open_with(Versioned(&bytes), &plain).unwrap()), reference);
    assert_eq!(store.counts(), (2, 1));
    drop(registered);
}

/// Two Tags after the clusters, the SeekHead pointing at the second only: a scan reads them in the
/// file's order, and so does an open from the store (not the SeekHead's target first).
fn the_store_keeps_the_order_of_elements_after_the_clusters() {
    let tags = |value: &str| {
        let mut st = Vec::new();
        el_str(&mut st, TAG_NAME, "TITLE");
        el_str(&mut st, TAG_STRING, value);
        let mut tg = Vec::new();
        el(&mut tg, SIMPLE_TAG, &st);
        let mut tags = Vec::new();
        el(&mut tags, TAG, &tg);
        let mut o = Vec::new();
        el(&mut o, TAGS, &tags);
        o
    };
    let seek_head = |position: u64| {
        let mut s = Vec::new();
        el(&mut s, SEEK_ID, &TAGS.to_be_bytes());
        el(&mut s, SEEK_POSITION, &position.to_be_bytes());
        let mut entry = Vec::new();
        el(&mut entry, SEEK, &s);
        let mut o = Vec::new();
        el(&mut o, SEEK_HEAD, &entry);
        o
    };
    let mut info = Vec::new();
    el_uint(&mut info, TIMESTAMP_SCALE, 1_000_000);
    let mut v = Vec::new();
    el_uint(&mut v, TRACK_NUMBER, 1);
    el_uint(&mut v, TRACK_TYPE, 1);
    el_str(&mut v, CODEC_ID, "V_MPEG4/ISO/AVC");
    let mut tracks = Vec::new();
    el(&mut tracks, TRACK_ENTRY, &v);
    let mut cluster = Vec::new();
    el_uint(&mut cluster, TIMESTAMP, 0);
    el(&mut cluster, SIMPLE_BLOCK, &block(1, 0, 0x80, &[0x65, 1]));
    let mut middle = Vec::new();
    el(&mut middle, INFO, &info);
    el(&mut middle, TRACKS, &tracks);
    el(&mut middle, CLUSTER, &cluster);
    middle.extend_from_slice(&tags("A"));
    // The SeekHead's position of the second Tags (from the Segment's data).
    let second = (seek_head(0).len() + middle.len()) as u64;
    let mut f = Vec::new();
    let mut h = Vec::new();
    el_str(&mut h, DOC_TYPE, "matroska");
    el(&mut f, EBML, &h);
    write_id(&mut f, SEGMENT);
    write_unknown_size(&mut f, 8);
    f.extend_from_slice(&seek_head(second));
    f.extend_from_slice(&middle);
    f.extend_from_slice(&tags("B"));

    let plain = OpenOptions { index: true, verify_crc: false, index_limit: None };
    let reference = open_with(&f[..], &plain).unwrap();
    let values: Vec<String> = reference.tags.iter().map(|t| format!("{t:?}")).collect();
    assert_eq!(values.len(), 2, "{values:?}");
    assert!(values[0].contains("\"A\"") && values[1].contains("\"B\""), "{values:?}");
    let store = std::sync::Arc::new(CountingStore::new(store_key(&Versioned(&f)).unwrap()));
    let registered = Registered::new(store.clone());
    let scan = open_with(Versioned(&f), &plain).unwrap();
    let from_store = open_with(Versioned(&f), &plain).unwrap();
    drop(registered);
    assert_eq!(store.counts(), (2, 1));
    assert_eq!(scanned(&scan), scanned(&reference));
    assert_eq!(scanned(&from_store), scanned(&reference));
}

/// A file whose first Cluster holds an element running past its end: the scan warns about it, and
/// an open from the store (which does not read the clusters) gives the same warnings.
fn the_store_keeps_the_scan_warnings() {
    let mut info = Vec::new();
    el_uint(&mut info, TIMESTAMP_SCALE, 1_000_000);
    let mut v = Vec::new();
    el_uint(&mut v, TRACK_NUMBER, 1);
    el_uint(&mut v, TRACK_TYPE, 1);
    el_str(&mut v, CODEC_ID, "V_MPEG4/ISO/AVC");
    let mut tracks = Vec::new();
    el(&mut tracks, TRACK_ENTRY, &v);
    let mut damaged = Vec::new();
    el_uint(&mut damaged, TIMESTAMP, 0);
    el(&mut damaged, SIMPLE_BLOCK, &block(1, 0, 0x80, &[0x65, 1]));
    // A Void that says it is 100 bytes long, with 2 bytes left in the Cluster.
    write_id(&mut damaged, VOID);
    ebml::write_size(&mut damaged, 100, 1);
    damaged.extend_from_slice(&[0, 0]);
    let mut f = Vec::new();
    let mut h = Vec::new();
    el_str(&mut h, DOC_TYPE, "matroska");
    el(&mut f, EBML, &h);
    write_id(&mut f, SEGMENT);
    write_unknown_size(&mut f, 8);
    el(&mut f, INFO, &info);
    el(&mut f, TRACKS, &tracks);
    el(&mut f, CLUSTER, &damaged);
    f.extend_from_slice(&one_cluster_body(40));

    let plain = OpenOptions { index: true, verify_crc: false, index_limit: None };
    let reference = open_with(&f[..], &plain).unwrap();
    assert!(reference.warnings.iter().any(|w| w.starts_with("damaged cluster")), "{:?}", reference.warnings);
    assert_eq!(reference.clusters.len(), 2);
    let store = std::sync::Arc::new(CountingStore::new(store_key(&Versioned(&f)).unwrap()));
    let registered = Registered::new(store.clone());
    let _ = open_with(Versioned(&f), &plain).unwrap();
    let from_store = open_with(Versioned(&f), &plain).unwrap();
    drop(registered);
    assert_eq!(store.counts(), (2, 1));
    assert_eq!(from_store.warnings, reference.warnings);
    assert_eq!(scanned(&from_store), scanned(&reference));
}

/// `clusters` Clusters 40 ms apart, each with one keyframe of `payload` bytes; the block of
/// Cluster `edited` sits `shift` ms after its Cluster's timestamp, the others at it.
fn spread_clusters(clusters: u64, payload: usize, edited: u64, shift: i16) -> Vec<u8> {
    let mut info = Vec::new();
    el_uint(&mut info, TIMESTAMP_SCALE, 1_000_000);
    let mut v = Vec::new();
    el_uint(&mut v, TRACK_NUMBER, 1);
    el_uint(&mut v, TRACK_TYPE, 1);
    el_str(&mut v, CODEC_ID, "V_MPEG4/ISO/AVC");
    let mut tracks = Vec::new();
    el(&mut tracks, TRACK_ENTRY, &v);
    let mut f = Vec::new();
    let mut h = Vec::new();
    el_str(&mut h, DOC_TYPE, "matroska");
    el(&mut f, EBML, &h);
    write_id(&mut f, SEGMENT);
    write_unknown_size(&mut f, 8);
    el(&mut f, INFO, &info);
    el(&mut f, TRACKS, &tracks);
    let data = vec![0x65; payload];
    for n in 0..clusters {
        let mut c = Vec::new();
        el_uint(&mut c, TIMESTAMP, n * 40);
        el(&mut c, SIMPLE_BLOCK, &block(1, if n == edited { shift } else { 0 }, 0x80, &data));
        el(&mut f, CLUSTER, &c);
    }
    f
}

/// A file on disk whose tables were saved, then edited in the middle: one block's timestamp
/// changed, its length and its first and last 64 KiB as they were, its modification time not. An
/// open then gives what a scan of the edited file gives, not the saved tables, through a
/// [`crate::file::FileReader`] and through a `std::fs::File`.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_file_edited_in_the_middle_is_not_taken_from_the_store() {
    use std::time::{Duration, SystemTime};
    let _serial = STORE_TESTS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let before = spread_clusters(6, 40_000, 3, 0);
    let after = spread_clusters(6, 40_000, 3, 7);
    assert_eq!(before.len(), after.len());
    let window = 64 * 1024;
    let changed: Vec<usize> = (0..before.len()).filter(|&i| before[i] != after[i]).collect();
    assert!(!changed.is_empty() && changed.iter().all(|&i| i >= window && i < before.len() - window), "{changed:?}");
    let plain = OpenOptions::default();
    let scan_before = scanned(&open_with(&before[..], &plain).unwrap());
    let scan_after = scanned(&open_with(&after[..], &plain).unwrap());
    assert_ne!(scan_before, scan_after);
    let dir = craft_media_testkit::private_dir("mkv-index-store-edit");
    let path = dir.join("edited.mkv");
    let write = |bytes: &[u8], modified: u64| {
        std::fs::write(&path, bytes).unwrap();
        let file = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
        file.set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(modified)).unwrap();
    };
    write(&before, 1_600_000_000);
    let key = store_key(&crate::file::FileReader::open(&path).unwrap()).unwrap();
    let store = std::sync::Arc::new(CountingStore::new(key));
    let registered = Registered::new(store.clone());
    let open_file = || open_with(crate::file::FileReader::open(&path).unwrap(), &plain).unwrap();
    // Scanned and saved, then taken from the store.
    assert_eq!(scanned(&open_file()), scan_before);
    assert_eq!(scanned(&open_file()), scan_before);
    assert_eq!(store.counts(), (2, 1));
    // Edited in the middle: what a scan of the edited file gives.
    write(&after, 1_700_000_000);
    assert_eq!(scanned(&open_file()), scan_after);
    assert_eq!(scanned(&open_file()), scan_after);
    assert_eq!(scanned(&open_with(std::fs::File::open(&path).unwrap(), &plain).unwrap()), scan_after);
    drop(registered);
    std::fs::remove_dir_all(&dir).ok();
}

/// Two files on disk that differ in the middle only (one block's timestamp), with the same length
/// and times. Each is opened twice, the first one first: every open gives what a scan of its own
/// file gives, not the other's tables. So does a Demuxer that builds its index later, and one that
/// seeks delivers the packet it says it is at, not one after the time asked for. Files that
/// `open_source` gives a content version keep their tables apart in the store; the others do not
/// use it.
#[cfg(not(target_arch = "wasm32"))]
fn alike_files_keep_their_own_tables<S: ByteSource>(name: &str, stored: bool, open_source: impl Fn(&std::path::Path) -> S) {
    let _serial = STORE_TESTS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let bytes = [spread_clusters(9, 24_000, 4, 0), spread_clusters(9, 24_000, 4, 11)];
    assert_eq!(bytes[0].len(), bytes[1].len());
    let window = 64 * 1024;
    let changed: Vec<usize> = (0..bytes[0].len()).filter(|&i| bytes[0][i] != bytes[1][i]).collect();
    assert!(!changed.is_empty() && changed.iter().all(|&i| i >= window && i < bytes[0].len() - window), "{changed:?}");
    let dir = craft_media_testkit::private_dir(name);
    let paths = [dir.join("a.mkv"), dir.join("b.mkv")];
    let plain = OpenOptions::default();
    let unindexed = OpenOptions { index: false, verify_crc: false, index_limit: None };
    let store = std::sync::Arc::new(CountingStore::new(String::new()));
    let registered = Registered::new(store.clone());
    for (path, bytes) in paths.iter().zip(&bytes) {
        crate::file::tests::write_with_equal_times(path, bytes);
    }
    // The block's time in each file, and where a seek to 165 ms lands: in the second file the block
    // starts after that, so the keyframe before it.
    for (path, bytes, time, landed) in [(&paths[0], &bytes[0], 160, 160), (&paths[1], &bytes[1], 171, 120)] {
        let scan = scanned(&open_with(&bytes[..], &plain).unwrap());
        for _ in 0..2 {
            let file = open_with(open_source(path), &plain).unwrap();
            assert_eq!(scanned(&file), scan);
            assert_eq!(file.tracks[0].samples[4].pts, time);
        }
        let mut later = Demuxer::with_options(open_source(path), unindexed.clone()).unwrap();
        later.build_index().unwrap();
        assert_eq!(scanned(later.file()), scan);
        for mut demuxer in [later, Demuxer::new(open_source(path)).unwrap()] {
            let point = demuxer.seek(0, 165_000_000).unwrap();
            assert_eq!(point.pts, landed);
            assert_eq!(demuxer.next_packet().unwrap().unwrap().pts, landed);
        }
    }
    drop(registered);
    assert_eq!(store.kept.lock().unwrap().len(), if stored { 2 } else { 0 });
    std::fs::remove_dir_all(&dir).ok();
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn alike_files_keep_their_own_tables_through_file_readers() {
    alike_files_keep_their_own_tables("mkv-index-store-alike-readers", true, |path| crate::file::FileReader::open(path).unwrap());
}

/// A `std::fs::File` can tell itself from another on Unix only: it does not use the store elsewhere.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn alike_files_keep_their_own_tables_through_raw_files() {
    alike_files_keep_their_own_tables("mkv-index-store-alike-files", cfg!(unix), |path| std::fs::File::open(path).unwrap());
}

/// A file written while it is read: `before` with content version 1 until a read reaches between
/// its first and last 64 KiB, then `after` with content version 2.
struct EditedWhileRead<'a> {
    before: &'a [u8],
    after: &'a [u8],
    edited: std::sync::atomic::AtomicBool,
}

impl ByteSource for EditedWhileRead<'_> {
    fn len(&self) -> u64 {
        self.before.len() as u64
    }
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> std::io::Result<()> {
        let window = 64 * 1024;
        if offset + buf.len() as u64 > window && offset < self.len() - window {
            self.edited.store(true, std::sync::atomic::Ordering::SeqCst);
        }
        let bytes = if self.edited.load(std::sync::atomic::Ordering::SeqCst) { self.after } else { self.before };
        bytes.read_at(offset, buf)
    }
    fn content_version(&self) -> Option<Vec<u8>> {
        Some(vec![if self.edited.load(std::sync::atomic::Ordering::SeqCst) { 2 } else { 1 }])
    }
}

/// A file edited in the middle during the scan of an open (its content version changing with it)
/// gives what the scan read, and that is not saved under the key of the file before the edit: when
/// the file is back as it was, with the content version it had (a copy that keeps its times), an
/// open gives what a scan of it gives, not the tables of the edited bytes.
#[test]
fn a_file_edited_during_the_scan_is_not_saved() {
    let _serial = STORE_TESTS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let before = spread_clusters(6, 40_000, 3, 0);
    let after = spread_clusters(6, 40_000, 3, 7);
    assert_eq!(before.len(), after.len());
    let plain = OpenOptions::default();
    let scan_before = scanned(&open_with(&before[..], &plain).unwrap());
    let scan_after = scanned(&open_with(&after[..], &plain).unwrap());
    assert_ne!(scan_before, scan_after);
    let store = std::sync::Arc::new(CountingStore::new(store_key(&Versioned(&before)).unwrap()));
    let registered = Registered::new(store.clone());
    let edited = EditedWhileRead { before: &before, after: &after, edited: Default::default() };
    assert_eq!(scanned(&open_with(&edited, &plain).unwrap()), scan_after);
    assert!(edited.edited.load(std::sync::atomic::Ordering::SeqCst));
    // Back as it was: scanned and saved, then taken from the store.
    assert_eq!(scanned(&open_with(Versioned(&before), &plain).unwrap()), scan_before);
    assert_eq!(scanned(&open_with(Versioned(&before), &plain).unwrap()), scan_before);
    assert_eq!(store.counts(), (3, 1));
    drop(registered);
}

/// A file that is `before` with content version 1 until `edited` is set, then `after` with content
/// version `after_version`.
struct EditedBetweenReads<'a> {
    before: &'a [u8],
    after: &'a [u8],
    after_version: Option<Vec<u8>>,
    edited: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl ByteSource for EditedBetweenReads<'_> {
    fn len(&self) -> u64 {
        self.before.len() as u64
    }
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> std::io::Result<()> {
        let bytes = if self.edited.load(std::sync::atomic::Ordering::SeqCst) { self.after } else { self.before };
        bytes.read_at(offset, buf)
    }
    fn content_version(&self) -> Option<Vec<u8>> {
        if self.edited.load(std::sync::atomic::Ordering::SeqCst) { self.after_version.clone() } else { Some(vec![1]) }
    }
}

/// A small file (all of it in the read window) opened by a Demuxer without an index, then edited
/// (one block's timestamp, a new content version) before the Demuxer builds its index: the index
/// is the one of the edited file, not of the bytes the first open read, and so is what the store
/// keeps under the edited file's key for the next open.
#[test]
fn an_index_built_after_an_edit_is_the_edited_files() {
    let _serial = STORE_TESTS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let before = spread_clusters(6, 2_000, 3, 0);
    let after = spread_clusters(6, 2_000, 3, 7);
    assert_eq!(before.len(), after.len());
    assert!(before.len() < 64 * 1024);
    let plain = OpenOptions::default();
    let scan_before = scanned(&open_with(&before[..], &plain).unwrap());
    let scan_after = scanned(&open_with(&after[..], &plain).unwrap());
    assert_ne!(scan_before, scan_after);
    let source = EditedBetweenReads { before: &before, after: &after, after_version: Some(vec![2]), edited: Default::default() };
    let unindexed = OpenOptions { index: false, verify_crc: false, index_limit: None };
    let mut demuxer = Demuxer::with_options(&source, unindexed).unwrap();
    assert!(!demuxer.file().indexed);
    source.edited.store(true, std::sync::atomic::Ordering::SeqCst);
    let store = std::sync::Arc::new(CountingStore::new(store_key(&source).unwrap()));
    let registered = Registered::new(store.clone());
    demuxer.build_index().unwrap();
    assert_eq!(scanned(demuxer.file()), scan_after);
    // The next open takes the tables from the store: those of the edited file.
    assert_eq!(scanned(&open_with(&source, &plain).unwrap()), scan_after);
    assert_eq!(store.counts(), (2, 1));
    drop(registered);
}

/// A [`CountingStore`] during whose load the file is edited: once `edits` is set, the next index it
/// finds is given back only after `edited` is set.
struct EditingStore {
    store: CountingStore,
    edits: std::sync::atomic::AtomicBool,
    edited: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl crate::matroska::IndexStore for EditingStore {
    fn load(&self, key: &str) -> Option<Vec<u8>> {
        let found = self.store.load(key)?;
        if self.edits.swap(false, std::sync::atomic::Ordering::SeqCst) {
            self.edited.store(true, std::sync::atomic::Ordering::SeqCst);
        }
        Some(found)
    }
    fn save(&self, key: &str, index: &[u8]) {
        self.store.save(key, index);
    }
}

/// A file edited (one block's timestamp, its content version changing with it) while the store
/// loads its tables is scanned: the open gives the edited file's sample times, not the saved ones.
/// So does a Demuxer that builds its index then, though its read window still holds the small file
/// as it was. The tables go under the edited file's key, or nowhere when the source can no longer
/// tell its version, and those of the file before the edit stay.
#[test]
fn a_file_edited_during_the_load_is_scanned() {
    use std::sync::atomic::Ordering::SeqCst;
    let _serial = STORE_TESTS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let plain = OpenOptions::default();
    let unindexed = OpenOptions { index: false, verify_crc: false, index_limit: None };
    for (payload, after_version) in [(40_000, Some(vec![2])), (2_000, Some(vec![2])), (2_000, None)] {
        let before = spread_clusters(6, payload, 3, 0);
        let after = spread_clusters(6, payload, 3, 7);
        assert_eq!(before.len(), after.len());
        let scan_before = scanned(&open_with(&before[..], &plain).unwrap());
        let scan_after = scanned(&open_with(&after[..], &plain).unwrap());
        assert_ne!(scan_before, scan_after);
        let edited = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let source = EditedBetweenReads { before: &before, after: &after, after_version, edited: edited.clone() };
        let key = store_key(&source).unwrap();
        let store = std::sync::Arc::new(EditingStore { store: CountingStore::new(key.clone()), edits: Default::default(), edited: edited.clone() });
        let registered = Registered::new(store.clone());
        // Scanned and saved, then taken from the store.
        assert_eq!(scanned(&open_with(&source, &plain).unwrap()), scan_before);
        assert_eq!(scanned(&open_with(&source, &plain).unwrap()), scan_before);
        assert_eq!(store.store.counts(), (2, 1));
        // Edited during the load.
        store.edits.store(true, SeqCst);
        assert_eq!(scanned(&open_with(&source, &plain).unwrap()), scan_after);
        assert!(edited.load(SeqCst));
        assert_eq!(scanned(&open_with(&source, &plain).unwrap()), scan_after);
        // The same, as a Demuxer opened before the edit builds its index.
        edited.store(false, SeqCst);
        let mut demuxer = Demuxer::with_options(&source, unindexed.clone()).unwrap();
        store.edits.store(true, SeqCst);
        demuxer.build_index().unwrap();
        assert!(edited.load(SeqCst));
        assert_eq!(scanned(demuxer.file()), scan_after);
        let mut keys: Vec<String> = [Some(key), store_key(&source)].into_iter().flatten().collect();
        // Back as it was: the tables saved first.
        edited.store(false, SeqCst);
        assert_eq!(scanned(&open_with(&source, &plain).unwrap()), scan_before);
        assert_eq!(store.store.counts(), (5, 1));
        let mut kept: Vec<String> = store.store.kept.lock().unwrap().keys().cloned().collect();
        keys.sort();
        kept.sort();
        assert_eq!(kept, keys);
        drop(registered);
    }
}

/// A Cluster at timestamp `ts` with one keyframe of track 1.
fn one_cluster_body(ts: u64) -> Vec<u8> {
    let mut c = Vec::new();
    el_uint(&mut c, TIMESTAMP, ts);
    el(&mut c, SIMPLE_BLOCK, &block(1, 0, 0x80, &[0x65, 2]));
    let mut o = Vec::new();
    el(&mut o, CLUSTER, &c);
    o
}

/// A file with a track for each of `entries`, the bodies of its `TrackEntry` elements, and one
/// cluster at timestamp `ts` holding `content`.
fn with_tracks(entries: &[Vec<u8>], ts: u64, content: &[u8]) -> Vec<u8> {
    let built: Vec<Vec<u8>> = entries.iter().map(|body| el_to(TRACK_ENTRY, body)).collect();
    with_track_entries(&built, ts, content)
}

/// A file whose `Tracks` holds `elements`, whole `TrackEntry` elements or ones cut short by the
/// end of `Tracks`, and one cluster at timestamp `ts` holding `content`.
fn with_track_entries(elements: &[Vec<u8>], ts: u64, content: &[u8]) -> Vec<u8> {
    let mut f = Vec::new();
    let mut h = Vec::new();
    el_str(&mut h, DOC_TYPE, "matroska");
    el(&mut f, EBML, &h);
    write_id(&mut f, SEGMENT);
    write_unknown_size(&mut f, 8);
    let mut info = Vec::new();
    el_uint(&mut info, TIMESTAMP_SCALE, 1_000_000);
    el(&mut f, INFO, &info);
    let mut tr = Vec::new();
    for element in elements {
        tr.extend_from_slice(element);
    }
    el(&mut f, TRACKS, &tr);
    write_id(&mut f, CLUSTER);
    write_unknown_size(&mut f, 8);
    el_uint(&mut f, TIMESTAMP, ts);
    f.extend_from_slice(content);
    f
}

/// A whole element of `id` holding `data`.
fn el_to(id: u32, data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    el(&mut out, id, data);
    out
}

/// One video track and one cluster at timestamp `ts` holding `content`.
fn one_cluster(ts: u64, content: &[u8]) -> Vec<u8> {
    let mut v = Vec::new();
    el_uint(&mut v, TRACK_NUMBER, 1);
    el_uint(&mut v, TRACK_UID, 1);
    el_uint(&mut v, TRACK_TYPE, 1);
    el_str(&mut v, CODEC_ID, "V_VP9");
    with_tracks(&[v], ts, content)
}

/// Counts the bytes read from `data`.
struct Counting<'a>(&'a [u8], std::cell::Cell<u64>);

impl ByteSource for Counting<'_> {
    fn len(&self) -> u64 {
        self.0.len() as u64
    }
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> std::io::Result<()> {
        self.1.set(self.1.get() + buf.len() as u64);
        self.0.read_at(offset, buf)
    }
}

/// Fake Cluster candidates every 16 bytes: a Cluster of 512 KiB whose first child is a 64 KiB Void, so
/// `plausible` has to look 64 KiB away from each candidate and then finds a Cluster ID, not a Timestamp.
fn dense_fake_clusters(total: usize) -> Vec<u8> {
    let unit = fake_cluster_unit();
    assert_eq!(unit.len(), 16);
    let mut f = Vec::new();
    let mut h = Vec::new();
    el_str(&mut h, DOC_TYPE, "matroska");
    el(&mut f, EBML, &h);
    write_id(&mut f, SEGMENT);
    write_unknown_size(&mut f, 8);
    // an undecodable first Segment child forces a resync into the fake candidates
    f.push(0x00);
    while f.len() < total {
        f.extend_from_slice(&unit);
    }
    f
}

#[test]
fn resync_over_dense_fake_clusters_is_bounded_by_the_recovery_budget() {
    let f = dense_fake_clusters(1 << 20);
    let src = Counting(&f, std::cell::Cell::new(0));
    let _ = open_with(&src, &OpenOptions::default());
    let read = src.1.get();
    // 64 MiB of recovery work plus the one candidate that overdraws it; unbounded this is gigabytes
    assert!(read <= (64 << 20) + (1 << 20), "read {read} bytes of a {}-byte file", f.len());
}

/// `prefix` followed by zeros up to `len` bytes, without holding them.
struct Sparse {
    prefix: Vec<u8>,
    len: u64,
}

impl ByteSource for Sparse {
    fn len(&self) -> u64 {
        self.len
    }
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> std::io::Result<()> {
        if offset.checked_add(buf.len() as u64).is_none_or(|e| e > self.len) {
            return Err(std::io::ErrorKind::UnexpectedEof.into());
        }
        if buf.len() > 64 << 20 {
            return Err(std::io::Error::other("a read this large is the bug under test"));
        }
        for (i, b) in buf.iter_mut().enumerate() {
            *b = self.prefix.get((offset as usize).saturating_add(i)).copied().unwrap_or(0);
        }
        Ok(())
    }
}

#[test]
fn a_block_larger_than_u32_is_skipped_without_reading_its_body() {
    // flags 0x00 / 0x02 / 0x06 / 0x04: no lacing, Xiph, EBML and fixed-size lacing
    for flags in [0x80u8, 0x82, 0x86, 0x84] {
        let frame = (1u64 << 32) + 100;
        let mut hdr = Vec::new();
        write_id(&mut hdr, SIMPLE_BLOCK);
        ebml::write_size(&mut hdr, 4 + frame, 8);
        hdr.extend_from_slice(&[0x81, 0, 0, flags]);
        let prefix = one_cluster(0, &hdr);
        let len = prefix.len() as u64 + frame;
        let f = open_with(Sparse { prefix, len }, &OpenOptions::default());
        let f = f.unwrap_or_else(|e| panic!("flags {flags:#x}: {e:?}"));
        assert!(f.tracks[0].samples.is_empty(), "flags {flags:#x}: {:?}", f.tracks[0].samples);
    }
}

/// One fake Cluster candidate: it costs the resync two window refills, about 128 KiB.
fn fake_cluster_unit() -> Vec<u8> {
    let mut unit = Vec::new();
    write_id(&mut unit, CLUSTER);
    ebml::write_size(&mut unit, 512 << 10, 8);
    write_id(&mut unit, VOID);
    ebml::write_size(&mut unit, 64 << 10, 3);
    unit
}

#[test]
fn packet_reading_keeps_its_recovery_budget_after_the_index_is_built() {
    // a Cluster, about 40 MiB of recovery reads of damage, then a second Cluster
    let mut f = one_cluster(0, &{
        let mut b = Vec::new();
        el(&mut b, SIMPLE_BLOCK, &block(1, 0, 0x80, &[1]));
        b
    });
    f.push(0x00);
    for _ in 0..320 {
        f.extend_from_slice(&fake_cluster_unit());
    }
    f.resize(f.len() + (700 << 10), 0);
    write_id(&mut f, CLUSTER);
    write_unknown_size(&mut f, 8);
    el_uint(&mut f, TIMESTAMP, 10);
    el(&mut f, SIMPLE_BLOCK, &block(1, 0, 0x80, &[2]));
    let mut d = Demuxer::with_options(&f[..], OpenOptions { index: false, verify_crc: false, index_limit: None }).unwrap();
    d.build_index().unwrap();
    assert_eq!(d.file().tracks[0].samples.len(), 2, "the index found both clusters: {:?}", d.file().warnings);
    let mut n = 0;
    while d.next_packet().unwrap().is_some() {
        n += 1;
    }
    assert_eq!(n, 2, "reading ended at the damage: {:?}", d.file().warnings);
}
