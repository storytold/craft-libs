//! The budgets one picture's images and items share, with a small part of each left.

use super::*;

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
