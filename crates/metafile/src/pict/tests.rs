//! The budgets one picture's images and items share, with a small part of each left.

use std::cell::Cell;

use super::*;

thread_local! {
    static ASKED: Cell<u64> = const { Cell::new(0) };
}

fn refuse(bytes: u64) -> bool {
    ASKED.set(ASKED.get() + bytes);
    false
}

fn picture() -> Pict {
    dib::set_decode_budget(dib::MAX_DECODE_PIXELS);
    Pict::new(Rect::new(0.0, 0.0, 100.0, 100.0), true)
}

fn play(q: &mut Pict, op: u16, data: &[u8]) {
    assert_eq!(q.op(op, &mut Be::new(data, 0)), Some(()));
}

/// The data of a `CompressedQuickTime` opcode that holds a red 4 × 4 `rpza` image.
fn red_blocks() -> Vec<u8> {
    let one = 0x1_0000u32.to_be_bytes();
    let mut q = vec![0; 2];
    for v in [one, [0; 4], [0; 4], [0; 4], one, [0; 4], [0; 4], [0; 4], one] {
        q.extend(v);
    }
    q.extend([0; 14]);
    q.extend([0, 0, 0, 0, 0, 4, 0, 4]);
    q.extend([0; 8]);
    let data = [0xE1, 0, 0, 7, 0xA0, 0x7C, 0];
    let mut desc = vec![0, 0, 0, 86];
    desc.extend(b"rpza");
    desc.resize(32, 0);
    desc.extend([0, 4, 0, 4]);
    desc.resize(44, 0);
    desc.extend((data.len() as u32).to_be_bytes());
    desc.resize(86, 0);
    q.extend(desc);
    q.extend(data);
    [(q.len() as u32).to_be_bytes().to_vec(), q].concat()
}

/// A 16 × 1 bitmap.
fn bitmap() -> Vec<u8> {
    let rect = [0, 0, 0, 0, 0, 1, 0, 16];
    [vec![0, 2], rect.to_vec(), rect.to_vec(), rect.to_vec(), vec![0, 0], vec![0xFF, 0]].concat()
}

#[test]
fn every_image_of_a_picture_draws_on_one_pixel_budget() {
    let mut q = picture();
    q.pixels_left = 40;
    play(&mut q, 0x8200, &red_blocks());
    play(&mut q, 0x90, &bitmap());
    assert_eq!((q.items.len(), q.dropped_images, q.pixels_left), (2, 0, 8));
    // 8 pixels are left: neither kind of image is decoded.
    play(&mut q, 0x8200, &red_blocks());
    play(&mut q, 0x90, &bitmap());
    assert_eq!((q.items.len(), q.dropped_images, q.pixels_left), (2, 2, 8));
}

#[test]
fn a_bitmap_drawn_past_the_side_cap_leaves_the_pixels_to_the_next() {
    // 1 bit a pixel, one row of 30,001 pixels in 3752 bytes, the first `across` of them drawn.
    let wide = |across: u16| {
        let rect = |right: u16| [vec![0; 5], vec![1], right.to_be_bytes().to_vec()].concat();
        [vec![0x0E, 0xA8], rect(30_001), rect(across), rect(across), vec![0, 0], vec![0xFF; 3752]].concat()
    };
    let mut q = picture();
    q.pixels_left = 30_001 + 16;
    play(&mut q, 0x90, &wide(30_001));
    assert_eq!((q.items.len(), q.dropped_images, q.pixels_left), (0, 1, 30_001 + 16));
    play(&mut q, 0x90, &wide(30_000));
    play(&mut q, 0x90, &bitmap());
    assert_eq!((q.items.len(), q.dropped_images, q.pixels_left), (2, 1, 0));
}

#[test]
fn a_quicktime_image_that_fails_to_decode_leaves_the_pictures_pixels_alone() {
    let mut damaged = red_blocks();
    // The opcode of the only blocks: 0xE0 is not one.
    let op = damaged.len() - 3;
    assert_eq!(damaged[op], 0xA0);
    damaged[op] = 0xE0;
    let mut q = picture();
    q.pixels_left = 16;
    play(&mut q, 0x8200, &damaged);
    assert_eq!((q.items.len(), q.dropped_images, q.pixels_left), (0, 1, 16));
    assert_eq!(dib::decode_left(), dib::MAX_DECODE_PIXELS - 16, "the attempt is charged to the file");
    play(&mut q, 0x90, &bitmap());
    assert_eq!((q.items.len(), q.dropped_images, q.pixels_left), (1, 1, 0));
}

/// [`red_blocks`] with a 4 × 4 matte whose format is `codec`.
fn matted(codec: &[u8; 4], matte: &[u8]) -> Vec<u8> {
    let mut data = red_blocks();
    let size = (matte.len() as u32).to_be_bytes();
    let mut coded = data[72..158].to_vec();
    coded[4..8].copy_from_slice(codec);
    coded[44..48].copy_from_slice(&size);
    coded.extend_from_slice(matte);
    data[42..46].copy_from_slice(&size);
    data.splice(72..72, coded);
    let size = data.len() as u32 - 4;
    data[..4].copy_from_slice(&size.to_be_bytes());
    data
}

#[test]
fn a_matte_asks_for_room_beside_its_image() {
    // One strip whose only block is black.
    let frame: [u8; 10] = [0, 0, 0, 35, 0, 4, 0, 4, 0, 1];
    let strip: [u8; 25] = [0x10, 0, 0, 25, 0, 0, 0, 0, 0, 4, 0, 4, 0x26, 0, 0, 8, 0, 0, 0, 0, 0x32, 0, 0, 5, 0];
    let cinepak = [&frame[..], &strip].concat();
    // Two colors and a first frame of 8 × 8 pixels, which the decoder keeps beside the image. Its
    // pixels are cut short.
    let gif = [&b"GIF89a\x04\0\x04\0\x80\0\0"[..], &[0; 6], b"\x2C\0\0\0\0\x08\0\x08\0\0\x02\0\x3B"].concat();
    let frames = 2 * craft_video::cinepak::picture_bytes(4, 4).unwrap() as usize;
    // A fax image. Its decoder holds two copies of the rows, each up to twice their 4 bytes, and 64 bytes a column.
    let mut fax = craft_tiff::IfdBuilder::new();
    for (tag, value) in [(256, 4), (257, 4), (258, 1), (259, 4), (262, 0), (277, 1)] {
        fax.set(tag, craft_tiff::Value::Short(vec![value]));
    }
    let strip = craft_stream_codecs::encode_g4(&[0xF0; 4], 4, 4).unwrap();
    fax.image = Some(craft_tiff::ImageData::Strips { rows_per_strip: 4, strips: vec![strip] });
    let fax = craft_tiff::TiffWriter::new(craft_tiff::ByteOrder::Little, false).write(&[fax]).unwrap();
    let mattes = [
        (matted(b"rpza", &red_blocks()[158..]), 64),
        (matted(b"cvid", &cinepak), frames),
        (matted(b"gif ", &gif), (16 + 64) * 4),
        (matted(b"tiff", &fax), 64 + 4 * 4 + 64 * 4),
    ];
    for (data, bytes) in mattes {
        let read = |q: &mut Pict| {
            dib::set_decode_budget(dib::MAX_DECODE_PIXELS);
            q.items.reserve_exact(1);
            q.used_bytes -= limits::bytes_of::<(Raw, Option<Blend>)>(q.items.capacity());
            let _ = q.op(0x8200, &mut Be::new(&data, 0));
            assert_eq!(q.items.len(), if limits::refused() { 0 } else { 1 });
        };
        // The 64 bytes are the image's.
        assert!(!refused(64 + bytes, read));
        assert!(refused(64 + bytes - 1, read));
    }
}

#[test]
fn a_matte_takes_its_pixels_from_the_pictures_budget() {
    let mut data = matted(b"rpza", &red_blocks()[158..]);
    let mut q = picture();
    q.pixels_left = 48;
    play(&mut q, 0x8200, &data);
    assert_eq!((q.items.len(), q.ignored_clips, q.pixels_left), (1, 0, 16));
    // The image fits what is left and its matte does not.
    play(&mut q, 0x8200, &data);
    assert_eq!((q.items.len(), q.ignored_clips, q.pixels_left), (2, 1, 0));
    // A source rectangle that shows nothing of the image.
    data[56..64].fill(0);
    q.pixels_left = 48;
    play(&mut q, 0x8200, &data);
    assert_eq!((q.items.len(), q.ignored_clips, q.pixels_left), (2, 1, 32));
    // The decoded matte does not cover the source, so only the image takes picture pixels.
    data[46..54].copy_from_slice(&[0, 0, 0, 0, 0, 1, 0, 1]);
    data[56..64].copy_from_slice(&[0, 0, 0, 0, 0, 4, 0, 4]);
    play(&mut q, 0x8200, &data);
    assert_eq!((q.items.len(), q.ignored_clips, q.pixels_left), (3, 2, 16));
}

#[test]
fn quicktime_images_draw_on_the_files_decode_budget() {
    let mut q = picture();
    dib::set_decode_budget(20);
    play(&mut q, 0x8200, &red_blocks());
    assert_eq!((q.items.len(), q.dropped_images), (1, 0));
    play(&mut q, 0x8200, &red_blocks());
    assert_eq!((q.items.len(), q.dropped_images), (1, 1));
}

#[test]
fn the_paper_under_a_blend_counts_as_an_item_and_as_bytes() {
    let invert = [0, 0, 0, 0, 0, 10, 0, 10];
    let mut q = picture();
    let blank = || (solid(Vec::new(), [0; 4], false, RawClip::default()), None);
    q.items = std::iter::repeat_with(blank).take(MAX_ITEMS - 2).collect();
    play(&mut q, 0x33, &invert);
    assert_eq!((q.items.len(), q.paper.len(), q.truncated), (MAX_ITEMS - 1, 1, false));
    play(&mut q, 0x33, &invert);
    assert_eq!((q.items.len(), q.paper.len(), q.truncated), (MAX_ITEMS - 1, 1, true));

    // The bytes one shape holds, then too few for the paper and the shape.
    let mut q = picture();
    play(&mut q, 0x31, &invert);
    let shape = q.used_bytes;
    q.used_bytes = MAX_BYTES - 2 * shape + 1;
    play(&mut q, 0x33, &invert);
    assert_eq!((q.items.len(), q.truncated), (1, true));
    assert!(q.used_bytes <= MAX_BYTES);
}

#[test]
fn each_chunk_of_a_picture_gets_its_items_bytes_and_images() {
    let limits = Limits::for_chunks(std::num::NonZeroUsize::new(2).unwrap());
    let play_past_one_chunk = || {
        let mut q = Pict::new(Rect::new(0.0, 0.0, 100.0, 100.0), true);
        assert_eq!((q.pixels_left, q.row_bytes_left), (2 * MAX_PIXELS as u64, 2 * MAX_FILE_ROW_BYTES));
        assert_eq!(q.region_work, 2 * MAX_REGION_WORK);
        q.used_bytes = MAX_BYTES;
        q.items = std::iter::repeat_with(|| (solid(Vec::new(), [0; 4], false, RawClip::default()), None)).take(MAX_ITEMS).collect();
        play(&mut q, 0x31, &[0, 0, 0, 0, 0, 10, 0, 10]);
        assert_eq!((q.items.len(), q.truncated), (MAX_ITEMS + 1, false));
    };
    limits.run(play_past_one_chunk).unwrap();
}

#[test]
fn a_quicktime_image_past_the_pixel_cap_is_not_read_whatever_the_picture_may_take() {
    let read = |w: u16, h: u16| {
        let mut data = red_blocks();
        let at = data.windows(4).position(|b| b == b"rpza").unwrap() + 28;
        data[at..at + 4].copy_from_slice(&[w.to_be_bytes(), h.to_be_bytes()].concat());
        quicktime::compressed(&data[4..]).unwrap().coded.image().is_some()
    };
    assert!(read(8000, 5000));
    assert!(!read(8000, 5001));
}

#[test]
fn a_bitmap_asks_for_room_for_both_its_rows_and_its_pixels() {
    let limits = Limits::for_chunks(std::num::NonZeroUsize::new(2).unwrap()).with_room(refuse);
    let setup = || {
        let mut q = Pict::new(Rect::new(0.0, 0.0, 100.0, 100.0), true);
        // The list of items has room for the image already.
        q.items.reserve_exact(1);
        q.used_bytes = MAX_BYTES - 64 - std::mem::size_of_val(q.items.spare_capacity_mut());
        assert!(q.has_room());
        q
    };
    // The QuickTime image holds just the 64 pixel bytes.
    limits
        .run(|| {
            let mut q = setup();
            play(&mut q, 0x8200, &red_blocks());
            assert_eq!(q.items.len(), 1);
        })
        .unwrap();
    assert_eq!(ASKED.get(), 0);
    // The bitmap also holds its two row bytes.
    let out = limits.run(|| setup().op(0x90, &mut Be::new(&bitmap(), 0)));
    assert_eq!(ASKED.get(), 2 * MAX_BYTES as u64);
    assert_eq!(out.unwrap_err().kind(), io::ErrorKind::OutOfMemory);
}

#[test]
fn a_bitmap_asks_for_room_beside_the_flushed_line() {
    let line = [0, 0, 0, 0, 0, 10, 0, 10];
    let mut q = picture();
    play(&mut q, 0x20, &line);
    let pending = limits::bytes_of::<PathEl>(q.pending.capacity());
    q.flush();
    let kept = q.used_bytes + limits::bytes_of::<(Raw, Option<Blend>)>(q.items.capacity());
    assert!(kept > pending);

    let limits = Limits::for_chunks(std::num::NonZeroUsize::new(2).unwrap()).with_room(refuse);
    let out = limits.run(|| {
        let mut q = picture();
        // After the flush, there is room for the 64 pixel bytes but only one of the two row bytes.
        q.used_bytes = MAX_BYTES - kept - 65;
        play(&mut q, 0x20, &line);
        assert!(q.has_room());
        let data = bitmap();
        let mut r = Be::new(&data, 0);
        assert_eq!(q.op(0x90, &mut r), None);
        assert_eq!(r.pos, data.len() - 2);
        assert_eq!(q.items.len(), 1);
    });
    assert_eq!(ASKED.get(), 2 * MAX_BYTES as u64);
    assert_eq!(out.unwrap_err().kind(), io::ErrorKind::OutOfMemory);
}

#[test]
fn the_last_line_asks_for_room_after_it_is_flushed() {
    // A version 1 picture with one line and an end opcode.
    let file = [0, 0, 0, 0, 0, 0, 0, 10, 0, 10, 0x11, 1, 0x20, 0, 0, 0, 0, 0, 10, 0, 10, 0xFF];
    assert_eq!(parse(&file).unwrap().items.len(), 1);
    let limits = Limits::for_chunks(std::num::NonZeroUsize::new(2).unwrap()).with_room(refuse);
    let out = limits.run(|| {
        // The outer picture leaves room for the list of the pending move and line.
        let pending = limits::growth(&Vec::<PathEl>::new(), 2);
        assert!(limits::may_hold(MAX_BYTES - pending));
        crate::parse_nested(&file, 1)
    });
    assert_eq!(ASKED.get(), 2 * MAX_BYTES as u64);
    assert_eq!(out.unwrap_err().kind(), io::ErrorKind::OutOfMemory);
}

#[test]
fn only_a_memory_refusal_stops_before_the_bitmap_rows() {
    let limits = Limits::for_chunks(std::num::NonZeroUsize::new(2).unwrap()).with_room(refuse);
    let data = bitmap();
    for refused in [false, true] {
        let out = limits.run(|| {
            let mut q = Pict::new(Rect::new(0.0, 0.0, 100.0, 100.0), true);
            q.used_bytes = MAX_BYTES - 63;
            assert!(q.has_room());
            if !refused {
                q.pixels_left = 0;
            }
            let mut r = Be::new(&data, 0);
            let played = q.op(0x90, &mut r);
            assert_eq!(q.items.len(), 0);
            assert!(!r.eof);
            if refused {
                assert_eq!(played, None);
                assert_eq!(r.pos, data.len() - 2);
            } else {
                assert_eq!(played, Some(()));
                assert_eq!(r.pos, data.len());
            }
        });
        if refused {
            assert_eq!(ASKED.get(), 2 * MAX_BYTES as u64);
            assert_eq!(out.unwrap_err().kind(), io::ErrorKind::OutOfMemory);
        } else {
            assert_eq!(ASKED.get(), 0);
            out.unwrap();
        }
    }
}

#[test]
fn a_picture_without_room_stops() {
    let limits = Limits::for_chunks(std::num::NonZeroUsize::new(2).unwrap()).with_room(|_| false);
    let out = limits.run(|| {
        let mut q = Pict::new(Rect::new(0.0, 0.0, 100.0, 100.0), true);
        q.used_bytes = MAX_BYTES;
        assert!(q.has_room());
        // A line that is still being joined counts too, before its list is there.
        assert_eq!(q.op(0x20, &mut Be::new(&[0, 0, 0, 0, 0, 10, 0, 10], 0)), None);
        assert!(q.pending.is_empty() && !q.has_room());
    });
    assert_eq!(out.unwrap_err().kind(), io::ErrorKind::OutOfMemory);
}

/// Whether `read` is refused memory when a picture has room for `room` bytes and the caller gives no
/// more.
fn refused(room: usize, read: impl Fn(&mut Pict)) -> bool {
    let limits = Limits::for_chunks(std::num::NonZeroUsize::new(2).unwrap()).with_room(|_| false);
    let out = limits.run(|| {
        let mut q = Pict::new(Rect::new(0.0, 0.0, 100.0, 100.0), true);
        q.used_bytes = MAX_BYTES - room;
        read(&mut q);
    });
    out.is_err_and(|e| e.kind() == io::ErrorKind::OutOfMemory)
}

#[test]
fn the_lists_of_a_picture_count_with_their_unused_room() {
    let of = limits::bytes_of::<PathEl>(9);
    let ask = |q: &mut Pict| {
        q.pending.reserve_exact(9);
        assert_eq!(q.has_room(), !limits::refused());
    };
    assert!(!refused(of, ask));
    assert!(refused(of - 1, ask));
    let of = limits::bytes_of::<(Raw, Option<Blend>)>(9);
    let ask = |q: &mut Pict| {
        q.items.reserve_exact(9);
        assert_eq!(q.has_room(), !limits::refused());
    };
    assert!(!refused(of, ask));
    assert!(refused(of - 1, ask));
    let of = limits::bytes_of::<Raw>(9);
    let ask = |q: &mut Pict| {
        q.paper.reserve_exact(9);
        assert_eq!(q.has_room(), !limits::refused());
    };
    assert!(!refused(of, ask));
    assert!(refused(of - 1, ask));
}

#[test]
fn a_joined_line_asks_for_room_before_its_list_grows() {
    // A move and three lines fill a list of four, which doubles for the fourth line.
    let lines = |q: &mut Pict| {
        for x in 1..5 {
            let _ = q.op(0x21, &mut Be::new(&[0, 0, 0, x], 0));
        }
        assert_eq!(q.pending.len(), if limits::refused() { 4 } else { 5 });
    };
    let grown = limits::bytes_of::<PathEl>(8);
    assert!(!refused(grown, lines));
    assert!(refused(grown - 1, lines));
}

#[test]
fn an_item_asks_for_room_before_its_list_grows() {
    let push = |q: &mut Pict| {
        q.items.reserve_exact(1);
        for _ in 0..2 {
            q.push(solid(Vec::new(), [0; 4], false, RawClip::default()), Mix::default());
        }
        assert_eq!(q.items.len(), if limits::refused() { 1 } else { 2 });
    };
    // An item without operations counts 64 bytes, and the list of one item grows to four.
    let grown = 2 * 64 + limits::bytes_of::<(Raw, Option<Blend>)>(4);
    assert!(!refused(grown, push));
    assert!(refused(grown - 1, push));
}

#[test]
fn a_large_quickdraw_picture_without_room_is_an_error() {
    const POINTS: u16 = 16_381;
    const POLYGONS: usize = 320;

    let mut poly = (10 + 4 * POINTS).to_be_bytes().to_vec();
    poly.extend([0, 0, 0, 0, 0, 1, 0x40, 0]);
    for x in 0..POINTS {
        poly.extend((x % 2).to_be_bytes());
        poly.extend(x.to_be_bytes());
    }

    let mut q = picture();
    play(&mut q, 0x0071, &poly);
    let Raw::Path { ops, .. } = &q.items[0].0 else { panic!("expected a path") };
    assert!(POLYGONS * std::mem::size_of_val(ops.as_slice()) > MAX_BYTES);

    let mut file = vec![0; 512];
    for word in [0u16, 0, 0, 10, 0x4000, 0x0011, 0x02FF, 0x0C00, 0xFFFF, 0] {
        file.extend(word.to_be_bytes());
    }
    file.resize(file.len() + 20, 0);
    file.reserve_exact(POLYGONS * (2 + poly.len()) + 2);
    for _ in 0..POLYGONS {
        file.extend([0, 0x71]);
        file.extend_from_slice(&poly);
    }
    file.extend([0, 0xFF]);

    let limits = Limits::for_chunks(std::num::NonZeroUsize::new(2).unwrap()).with_room(|_| false);
    assert_eq!(limits.parse_pict(&file).unwrap_err().kind(), io::ErrorKind::OutOfMemory);
    assert_eq!(limits.parse_pict_blended(&file).unwrap_err().kind(), io::ErrorKind::OutOfMemory);
}

#[test]
fn an_image_the_files_budget_refuses_leaves_the_pictures_pixels_alone() {
    let mut q = picture();
    q.pixels_left = 24;
    dib::set_decode_budget(4);
    play(&mut q, 0x8200, &red_blocks());
    assert_eq!((q.items.len(), q.dropped_images, q.pixels_left), (0, 1, 24));
    play(&mut q, 0x90, &bitmap());
    assert_eq!((q.items.len(), q.dropped_images), (1, 1));
}

#[test]
fn a_drawing_is_kept_with_its_paper_and_its_limit_or_not_at_all() {
    let rect = [0, 0, 0, 0, 0, 10, 0, 10];
    // The bitmap in mode `srcXor`, which needs paper.
    let mut xor = bitmap();
    xor[27] = 2;
    // A pen that adds up to a color needs paper and a second item that holds it to the color.
    let add = |q: &mut Pict| (q.pen_mode, q.inks.op) = (33, Some([100; 3]));
    let drawings: [(u16, &[u8], usize, u32); 3] = [(0x33, &rect, 2, 0), (0x90, &xor, 2, 1), (0x31, &rect, 3, 0)];
    for (op, data, parts, images) in drawings {
        let mut q = picture();
        add(&mut q);
        play(&mut q, op, data);
        assert_eq!((q.items.len(), q.paper.len(), q.truncated), (parts - 1, 1, false));
        let bytes = q.used_bytes;

        // One item too few.
        let blank = || (solid(Vec::new(), [0; 4], false, RawClip::default()), None);
        let mut q = picture();
        add(&mut q);
        let before = MAX_ITEMS + 1 - parts;
        q.items = std::iter::repeat_with(blank).take(before).collect();
        play(&mut q, op, data);
        assert_eq!((q.items.len(), q.paper.len(), q.used_bytes), (before, 0, 0), "{op:#x}");
        assert_eq!((q.truncated, q.dropped_images), (true, images));

        // One byte too few.
        let mut q = picture();
        add(&mut q);
        let before = MAX_BYTES + 1 - bytes;
        q.used_bytes = before;
        play(&mut q, op, data);
        assert_eq!((q.items.len(), q.paper.len(), q.used_bytes), (0, 0, before), "{op:#x}");
        assert_eq!((q.truncated, q.dropped_images), (true, images));
    }
}
