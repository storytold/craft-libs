//! The limits of a whole file hold for each chunk its caller counts in it.

use std::cell::RefCell;
use std::io::{Cursor, ErrorKind};
use std::num::NonZeroUsize;
use std::panic::{catch_unwind, resume_unwind};

use super::model::png;
use super::{cat, e32, emf, erec, h32};
use crate::canvas::Canvas;
use crate::{Limits, MAX_BYTES, MAX_ITEMS, MAX_PATH_OPS, PartReader, TruncationReason, budget, dib, limits, parse, parse_cgm, parse_pict};

/// What a picture is asked room for with each further share of bytes.
const SHARE: u64 = 2 * MAX_BYTES as u64;

fn chunks(n: usize) -> Limits {
    Limits::for_chunks(NonZeroUsize::new(n).unwrap())
}

thread_local! {
    /// What [`some_room`] was asked for.
    static ASKED: RefCell<Vec<u64>> = const { RefCell::new(Vec::new()) };
}

fn asked() -> Vec<u64> {
    ASKED.with_borrow(Vec::clone)
}

/// Room for the first two requests.
fn some_room(bytes: u64) -> bool {
    ASKED.with_borrow_mut(|asked| {
        asked.push(bytes);
        asked.len() <= 2
    })
}

/// A file of one square.
fn square() -> Vec<u8> {
    emf(&[erec(43, &cat(vec![e32(0), e32(0), e32(10), e32(10)]))], [0; 4], [0; 4])
}

/// A stroked bracket of `records` polylines, each one point short of the most a record may have.
/// The first adds the start of the figure.
fn bracket(records: usize) -> Vec<u8> {
    let count = MAX_PATH_OPS - 1;
    let mut points = vec![0; 16];
    points.extend(h32(count as u32));
    points.resize(20 + 4 * count, 0);
    let mut file = vec![erec(59, &[])];
    file.extend(vec![erec(89, &points); records]);
    file.extend([erec(60, &[]), erec(64, &[0; 16])]);
    emf(&file, [0, 0, 10, 10], [0, 0, 254, 254])
}

#[test]
fn each_chunk_gets_the_items_of_a_file() {
    let rect = erec(43, &cat(vec![e32(0), e32(0), e32(10), e32(10)]));
    let file = emf(&vec![rect; MAX_ITEMS + 1], [0; 4], [0; 4]);
    let one = parse(&file).unwrap();
    assert_eq!((one.items.len(), one.truncated), (MAX_ITEMS, true));
    let two = chunks(2).parse(&file).unwrap().unwrap();
    assert_eq!((two.items.len(), two.truncated), (MAX_ITEMS + 1, false));
    let mut parts = PartReader::new(Cursor::new(&file)).unwrap().with_limits(chunks(2));
    assert_eq!(parts.parse().unwrap(), Ok(two));
}

#[test]
fn each_chunk_gets_the_opcodes_of_a_quickdraw_picture() {
    let mut file = vec![0; 512];
    file.extend([0, 0, 0, 0, 0, 0, 0, 10, 0, 10, 0x00, 0x11, 0x02, 0xFF, 0x0C, 0x00]);
    file.extend([0xFF, 0xFF, 0, 0]);
    file.resize(file.len() + 20, 0);
    file.resize(file.len() + 2 * crate::pict::MAX_OPS, 0);
    file.extend([0x00, 0xFF]);
    assert!(parse_pict(&file).unwrap().truncated);
    assert!(!chunks(2).parse_pict(&file).unwrap().unwrap().truncated);
    assert!(!chunks(2).parse_pict_blended(&file).unwrap().unwrap().picture.truncated);
    let mut parts = PartReader::new(Cursor::new(&file)).unwrap().with_limits(chunks(2));
    assert!(!parts.parse_pict().unwrap().unwrap().truncated);
    assert!(!parts.parse_pict_blended().unwrap().unwrap().picture.truncated);
}

#[test]
fn each_chunk_gets_the_elements_of_a_cgm() {
    // Begin metafile, begin picture, and begin picture body.
    let mut file = vec![0, 0x22, 0, 0, 0, 0x62, 0, 0, 0, 0x80];
    file.resize(file.len() + 2 * ((1 << 24) + 1), 0);
    // A rectangle, end picture, and end metafile.
    file.extend([0x41, 0x68, 0, 0, 0, 0, 0, 10, 0, 10, 0, 0xA0, 0, 0x40]);

    let one = parse_cgm(&file, 72.0).unwrap().picture;
    assert!(one.truncated && one.items.is_empty());
    assert_eq!(one.truncation_reason, Some(TruncationReason::OpcodeLimitExceeded));
    let mut parts = PartReader::new(Cursor::new(&file)).unwrap().with_limits(chunks(2));
    let two = parts.parse_cgm(72.0).unwrap().unwrap().picture;
    assert_eq!((two.items.len(), two.truncated), (1, false));
}

#[test]
fn each_chunk_gets_the_operations_of_a_path_bracket() {
    let file = bracket(2);
    assert!(parse(&file).unwrap().truncated);
    let two = chunks(2).parse(&file).unwrap().unwrap();
    assert_eq!((two.items.len(), two.truncated), (1, false));
}

#[test]
fn each_chunk_gets_the_work_and_the_decoded_pixels_of_a_file() {
    let left = || (budget::left() / budget::MAX_WORK, dib::decode_left() / dib::MAX_DECODE_PIXELS);
    assert_eq!(chunks(3).run(left).unwrap(), (3, 3));
    assert_eq!(Limits::default().run(left).unwrap(), (1, 1));
}

#[test]
fn the_most_chunks_do_not_overflow() {
    assert_eq!(Limits::for_chunks(NonZeroUsize::MAX).parse(&square()).unwrap(), parse(&square()));
}

#[test]
fn bytes_past_the_largest_count_stop_the_parse() {
    let read = || {
        let mut cv = Canvas::new();
        let most = usize::MAX - 10;
        assert!(cv.charge(most));
        assert!(!cv.charge(20));
        assert_eq!((cv.used(), cv.full()), (most, true));
    };
    Limits::for_chunks(NonZeroUsize::MAX).run(read).unwrap();
}

#[test]
fn a_picture_asks_for_room_with_each_further_share_of_bytes() {
    let out = chunks(9).with_room(some_room).run(|| {
        let mut cv = Canvas::new();
        for (held, requests, full) in [
            (MAX_BYTES, vec![], false),
            (MAX_BYTES + 1, vec![SHARE], false),
            (2 * MAX_BYTES, vec![SHARE], false),
            (4 * MAX_BYTES, vec![SHARE, 2 * SHARE], false),
            (4 * MAX_BYTES + 1, vec![SHARE, 2 * SHARE, SHARE], true),
            (5 * MAX_BYTES + 1, vec![SHARE, 2 * SHARE, SHARE], true),
        ] {
            cv.hold(held);
            assert_eq!((asked(), cv.full()), (requests, full), "{held}");
        }
        assert!(!limits::may_hold(1), "a refusal holds for the rest of the file");
    });
    assert_eq!(out.unwrap_err().kind(), ErrorKind::OutOfMemory);
}

#[test]
fn a_nested_picture_asks_for_room_beside_the_picture_around_it() {
    let read = || {
        assert!(limits::may_hold(MAX_BYTES - 10));
        limits::nested(|| {
            assert!(limits::may_hold(10));
            assert_eq!(asked(), []);
            assert!(limits::may_hold(11));
            assert_eq!(asked(), [SHARE]);
        });
        // The inner picture is gone, and what was given for it stays.
        assert!(limits::may_hold(2 * MAX_BYTES));
        assert_eq!(asked(), [SHARE]);
    };
    chunks(9).with_room(some_room).run(read).unwrap();
}

#[test]
fn a_nested_metafile_counts_the_bytes_of_the_outer_picture() {
    let file = square();
    let limits = chunks(2).with_room(|_| false);
    assert_eq!(limits.parse(&file).unwrap().unwrap().items.len(), 1);
    let refused = limits.run(|| {
        assert!(limits::may_hold(MAX_BYTES - 1));
        crate::parse_nested(&file, 1)
    });
    assert_eq!(refused.unwrap_err().kind(), ErrorKind::OutOfMemory);
}

#[test]
fn room_refused_for_a_picture_that_can_be_left_out_is_not_refused_for_the_file() {
    let read = || {
        assert!(limits::may_hold(MAX_BYTES));
        limits::optional(|| {
            assert!(limits::may_hold(MAX_BYTES));
            assert!(limits::may_hold(2 * MAX_BYTES));
            assert!(!limits::may_hold(3 * MAX_BYTES));
        });
        // What was given inside stays, and only the share that was refused is asked for again.
        assert!(limits::may_hold(3 * MAX_BYTES));
        assert_eq!(asked(), [SHARE; 3]);
        assert!(!limits::may_hold(4 * MAX_BYTES));
        assert_eq!(asked(), [SHARE; 4]);
    };
    let refused = chunks(9).with_room(some_room).run(read);
    assert_eq!(refused.unwrap_err().kind(), ErrorKind::OutOfMemory);
}

#[test]
fn a_wmf_keeps_its_drawing_when_its_emf_gets_no_room() {
    let icon = super::blended_icon(&super::dib24_bottom_up()[..40]);
    let inner = emf(&[icon, super::emf_caption()], [0; 4], [0, 0, 2500, 1250]);
    let play = |file: &[u8], room: usize| {
        chunks(2).with_room(|_| false).run(|| {
            assert!(limits::may_hold(MAX_BYTES - room));
            crate::parse_nested(file, 1).map(|played| played.picture)
        })
    };
    let bounds = Some([0, 0, 100, 100]);
    let own = super::wmf(&[super::wmf_caption()], bounds);
    let file = super::wmf(&super::captioned(&inner), bounds);
    assert!(super::has_bitmap(&play(&file, MAX_BYTES).unwrap().unwrap()));
    // Room for the WMF's own caption, and for nothing beside it.
    let room = (0..1 << 16).step_by(16).find(|&room| play(&own, room).is_ok()).unwrap();
    assert_eq!(play(&file, room).unwrap(), play(&own, room).unwrap());
    // A WMF that draws nothing itself has nothing to show then.
    let empty = super::wmf(&super::wmfc_chunks(&inner, &[inner.len()]), bounds);
    assert_eq!(play(&empty, 0).unwrap_err().kind(), ErrorKind::OutOfMemory);
}

#[test]
fn a_discarded_path_bracket_leaves_room_for_the_next_bitmap() {
    let discard: [fn(&mut Canvas); 5] = [
        Canvas::begin_path,
        Canvas::abort_path,
        |cv| cv.select_clip_path(0),
        |cv| cv.paint_path(true, false),
        |cv| {
            cv.line_to((1.0, 1.0));
            cv.paint_path(false, false);
        },
    ];
    let info = super::info_header(16, 8, 32, 512);
    for discard in discard {
        chunks(2)
            .with_room(some_room)
            .run(|| {
                let mut cv = Canvas::new();
                cv.hold(MAX_BYTES - 512);
                cv.begin_path();
                cv.move_to((0.0, 0.0));
                discard(&mut cv);
                assert!(cv.items.is_empty());
                assert!(dib::decode(crate::bytes::Bytes(&info), crate::bytes::Bytes(&[9; 512]), false).is_some());
                assert_eq!(asked(), []);
            })
            .unwrap();
    }
}

#[test]
fn an_image_is_not_decoded_without_room() {
    // A 4 x 4 image of 32 bits a pixel.
    let info = super::info_header(4, 4, 32, 64);
    let decode = || dib::decode(crate::bytes::Bytes(&info), crate::bytes::Bytes(&[9; 64]), false).is_some();
    let limits = chunks(2).with_room(|_| false);
    assert!(limits.run(|| limits::may_hold(MAX_BYTES - 64) && decode()).unwrap());
    let refused = limits.run(|| {
        assert!(limits::may_hold(MAX_BYTES - 63));
        assert!(!decode());
        assert!(Canvas::new().full(), "the reader stops");
    });
    assert_eq!(refused.unwrap_err().kind(), ErrorKind::OutOfMemory);
}

#[test]
fn a_compressed_image_is_not_decoded_without_room() {
    let png = png(4, 4, [9; 4]);
    let limits = chunks(2).with_room(|_| false);
    limits
        .run(|| {
            assert!(limits::may_hold(MAX_BYTES - 64));
            assert!(dib::decode_compressed(&png).is_some());
        })
        .unwrap();
    let refused = limits.run(|| {
        assert!(limits::may_hold(MAX_BYTES - 63));
        assert!(dib::decode_compressed(&png).is_none());
        assert!(Canvas::new().full());
    });
    assert_eq!(refused.unwrap_err().kind(), ErrorKind::OutOfMemory);
}

#[test]
fn a_gif_asks_for_room_for_a_frame_larger_than_its_screen() {
    let mut gif = Vec::new();
    image::codecs::gif::GifEncoder::new(&mut gif).encode(&[255; 8], 2, 1, image::ExtendedColorType::Rgba8).unwrap();
    // A 1 x 1 screen with a 2 x 1 frame needs room for three pixels.
    gif[6] = 1;
    let limits = chunks(2).with_room(|_| false);
    assert!(limits.run(|| limits::may_hold(MAX_BYTES - 12) && dib::decode_compressed(&gif).is_some()).unwrap());
    let refused = limits.run(|| {
        assert!(limits::may_hold(MAX_BYTES - 11));
        assert!(dib::decode_compressed(&gif).is_none());
    });
    assert_eq!(refused.unwrap_err().kind(), ErrorKind::OutOfMemory);
}

#[test]
fn a_check_may_read_a_metafile_itself() {
    let read = || {
        assert!(budget::spend(5));
        assert!(limits::may_hold(MAX_BYTES + 1));
        (limits::count(1), budget::left(), dib::decode_left())
    };
    let left = (3, 3 * budget::MAX_WORK - 5, 3 * dib::MAX_DECODE_PIXELS);
    assert_eq!(chunks(3).with_room(|_| parse(&square()).is_ok()).run(read).unwrap(), left);
}

#[test]
fn a_panic_in_an_inner_read_leaves_the_outer_file_as_it_was() {
    let inner = || {
        assert!(budget::spend(7));
        assert!(!limits::may_hold(MAX_BYTES + 1));
        resume_unwind(Box::new("the source panicked"))
    };
    let read = || {
        assert!(budget::spend(5));
        let caught = catch_unwind(|| chunks(2).with_room(|_| false).run::<()>(inner));
        assert_eq!(caught.unwrap_err().downcast_ref(), Some(&"the source panicked"));
        (limits::count(1), limits::refused(), budget::left(), dib::decode_left())
    };
    let left = (3, false, 3 * budget::MAX_WORK - 5, 3 * dib::MAX_DECODE_PIXELS);
    assert_eq!(chunks(3).run(read).unwrap(), left);
}

#[test]
fn a_file_without_room_is_an_error_and_the_next_one_is_read() {
    let limits = chunks(3).with_room(|_| false);
    let file = bracket(3);
    assert_eq!(limits.parse(&file).unwrap_err().kind(), ErrorKind::OutOfMemory);
    let mut parts = PartReader::new(Cursor::new(&file)).unwrap().with_limits(limits);
    assert_eq!(parts.parse().unwrap_err().kind(), ErrorKind::OutOfMemory);
    assert_eq!(limits.parse(&square()).unwrap(), parse(&square()));
}
