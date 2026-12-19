//! Unit tests over hand-built streams (headers, robustness). Decoding accuracy against ffmpeg is
//! in `tests/it/mpeg2/oracle.rs`.

use super::*;

/// A minimal bit writer for building streams.
pub(crate) struct W {
    pub(crate) out: Vec<u8>,
    acc: u64,
    n: u32,
}

impl W {
    pub(crate) fn new() -> W {
        W { out: Vec::new(), acc: 0, n: 0 }
    }
    pub(crate) fn put(&mut self, v: u32, bits: u32) {
        for i in (0..bits).rev() {
            self.acc = (self.acc << 1) | ((v >> i) & 1) as u64;
            self.n += 1;
            if self.n == 8 {
                self.out.push(self.acc as u8);
                self.acc = 0;
                self.n = 0;
            }
        }
    }
    pub(crate) fn code(&mut self, s: &str) {
        for c in s.chars().filter(|c| *c != ' ') {
            self.put((c == '1') as u32, 1);
        }
    }
    pub(crate) fn align(&mut self) {
        while self.n != 0 {
            self.put(0, 1);
        }
    }
    pub(crate) fn start(&mut self, code: u8) {
        self.align();
        self.out.extend_from_slice(&[0, 0, 1, code]);
    }
}

/// An MPEG-2 4:2:0 progressive 32×16 I picture whose macroblocks all have DC `dc` (luma) and
/// no AC: two macroblocks, one slice.
fn intra_stream(dc_luma: i32) -> Vec<u8> {
    let mut w = W::new();
    w.start(0xB3);
    w.put(32, 12);
    w.put(16, 12);
    w.put(1, 4); // square samples
    w.put(3, 4); // 25 fps
    w.put(1000, 18);
    w.put(1, 1);
    w.put(10, 10);
    w.put(0, 1);
    w.put(0, 1);
    w.put(0, 1);
    w.start(0xB5);
    w.put(1, 4);
    w.put(0x48, 8); // Main@Main
    w.put(1, 1); // progressive
    w.put(1, 2); // 4:2:0
    w.put(0, 2);
    w.put(0, 2);
    w.put(0, 12);
    w.put(1, 1);
    w.put(0, 8);
    w.put(0, 1);
    w.put(0, 2);
    w.put(0, 5);
    w.start(0x00);
    w.put(0, 10);
    w.put(1, 3); // I
    w.put(0xFFFF, 16);
    w.put(0, 1); // extra_bit_picture
    w.start(0xB5);
    w.put(8, 4);
    for _ in 0..4 {
        w.put(15, 4);
    }
    w.put(0, 2); // 8-bit DC
    w.put(3, 2); // frame picture
    w.put(0, 1);
    w.put(1, 1); // frame_pred_frame_dct
    w.put(0, 1);
    w.put(0, 1);
    w.put(0, 1);
    w.put(0, 1);
    w.put(0, 1);
    w.put(1, 1);
    w.put(1, 1); // progressive_frame
    w.put(0, 1);
    w.start(0x01);
    w.put(8, 5); // quantiser_scale_code
    w.put(0, 1); // extra_bit_slice
    for mb in 0..2 {
        w.code("1"); // address increment 1
        w.code("1"); // macroblock_type: intra
        for b in 0..6 {
            // DC differential: the first luma block of the slice carries dc - 128
            let diff = if b == 0 && mb == 0 { dc_luma - 128 } else { 0 };
            if b < 4 {
                if diff == 0 {
                    w.code("100");
                } else {
                    // size 6 covers |diff| < 64
                    w.code("1111 0");
                    let v = if diff > 0 { diff as u32 } else { (diff + 63) as u32 };
                    w.put(v, 6);
                }
            } else {
                w.code("00");
            }
            w.code("10"); // EOB (table zero)
        }
    }
    w.start(0xB7);
    w.out
}

#[test]
fn decodes_a_hand_built_intra_picture() {
    let s = intra_stream(160);
    let info = probe(&s).unwrap();
    assert_eq!((info.width, info.height, info.mpeg2, info.frame_rate), (32, 16, true, Some((25, 1))));
    assert_eq!(info.codec_name(), "MPEG-2 Video (Main@Main)");
    let mut d = Decoder::new();
    let mut pics = d.decode(&s, 7).unwrap();
    pics.extend(d.flush());
    assert_eq!(pics.len(), 1);
    let p = &pics[0];
    assert_eq!(d.errors(), 0);
    assert_eq!((p.width, p.height, p.pts, p.picture_type), (32, 16, 7, PictureType::I));
    // DC 160 everywhere (the mismatch-control toggle of F[7][7] is far below rounding)
    assert!(p.y.iter().all(|&v| v == 160), "{:?}", &p.y[..8]);
    assert!(p.cb.iter().chain(&p.cr).all(|&v| v == 128));
    assert_eq!(p.field_order(), None);
}

#[test]
fn truncation_and_mutation_never_panic() {
    let s = intra_stream(100);
    for cut in 0..s.len() {
        let mut d = Decoder::new();
        let _ = d.decode(&s[..cut], 0);
        let _ = d.flush();
    }
    let mut x = 0x1234_5678u32;
    for _ in 0..3000 {
        let mut m = s.clone();
        for _ in 0..3 {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            let i = x as usize % m.len();
            m[i] ^= (x >> 8) as u8;
        }
        let mut d = Decoder::new();
        let _ = d.decode(&m, 0);
        let _ = d.flush();
    }
}

#[test]
fn access_unit_scan() {
    let s = intra_stream(128);
    let au = scan_access_unit(&s);
    assert!(au.sequence_header && au.is_intra() && !au.is_disposable());
    assert_eq!(au.pictures[0].1.unwrap().picture_structure, 3);
}

/// One MPEG-1 access-unit head for [`presentation_order`]: an optional GOP header, one picture
/// header and the first slice's start code. `coding_type` is the picture_coding_type (1 I, 2 P,
/// 3 B).
fn order_head(closed_gop: Option<bool>, temporal_reference: u16, coding_type: u8) -> Vec<u8> {
    let mut head = order_picture_header(closed_gop, temporal_reference, coding_type);
    head.extend_from_slice(&[0, 0, 1, 0x01]);
    head
}

/// [`order_head`] cut before the slice.
fn order_picture_header(closed_gop: Option<bool>, temporal_reference: u16, coding_type: u8) -> Vec<u8> {
    let mut head = Vec::new();
    if let Some(closed) = closed_gop {
        head.extend_from_slice(&[0, 0, 1, 0xB8, 0, 0, 0, if closed { 0x40 } else { 0 }]);
    }
    let word = ((temporal_reference as u32) << 22) | ((coding_type as u32) << 19);
    head.extend_from_slice(&[0, 0, 1, 0x00]);
    head.extend_from_slice(&word.to_be_bytes());
    head.extend_from_slice(&[0; 4]);
    head
}

/// [`order_head`] for one field picture: a picture coding extension with `picture_structure`
/// 1 (top) or 2 (bottom) follows the picture header.
fn order_field_head(temporal_reference: u16, coding_type: u8, structure: u8) -> Vec<u8> {
    let mut head = order_picture_header(None, temporal_reference, coding_type);
    head.extend_from_slice(&[0, 0, 1, 0xB5, 0x8F, 0xFF, 0xF0 | structure, 0, 0, 0, 0]);
    head
}

#[test]
fn gops_without_headers_open_at_a_restarted_intra_picture() {
    // stored I(2) B(0) B(1) I(2) B(0) B(1), no GOP headers: the second I picture's reference is
    // above the B picture stored just before it, but not above the GOP's anchor, so it opens
    // the second GOP
    let heads = [(2, 1), (0, 3), (1, 3), (2, 1), (0, 3), (1, 3)].map(|(r, t)| order_head(None, r, t));
    let pts = presentation_order(heads, FieldPacking::FramePerUnit).expect("synthetic heads carry picture headers");
    assert_eq!(pts, [2, 0, 1, 5, 3, 4]);
}

#[test]
fn second_field_of_an_intra_frame_stays_in_its_gop() {
    // field pictures stored one per access unit, two GOPs of I(2) B(0) B(1) without GOP
    // headers: each frame's two fields share a reference, and the intra frame's second field
    // must not open a GOP of its own
    let gop = [(2, 1, 1), (2, 1, 2), (0, 3, 1), (0, 3, 2), (1, 3, 1), (1, 3, 2)];
    let heads: Vec<Vec<u8>> = gop.iter().chain(gop.iter()).map(|&(r, t, s)| order_field_head(r, t, s)).collect();
    let pts = presentation_order(&heads, FieldPacking::FieldPerUnit).expect("synthetic heads carry picture headers");
    assert_eq!(pts, [4, 5, 0, 1, 2, 3, 10, 11, 6, 7, 8, 9]);
}

#[test]
fn gop_headers_open_gops_and_a_head_without_a_picture_is_none() {
    // stored I(2) B(0) B(1) behind a GOP header: the leading B pictures present first
    let heads = [order_head(Some(true), 2, 1), order_head(None, 0, 3), order_head(None, 1, 3)];
    assert_eq!(presentation_order(&heads, FieldPacking::FramePerUnit), Some(vec![2, 0, 1]));
    assert_eq!(presentation_order([order_head(None, 0, 1), Vec::new()], FieldPacking::FramePerUnit), None);
}

#[test]
fn closed_gop_reads_from_the_gop_header() {
    assert_eq!(scan_access_unit(&order_head(Some(true), 2, 1)).opens_closed_gop(), Some(true));
    assert_eq!(scan_access_unit(&order_head(Some(false), 2, 1)).opens_closed_gop(), Some(false));
    assert_eq!(scan_access_unit(&order_head(None, 2, 1)).opens_closed_gop(), None);
    // a broken link keeps a closed GOP's leading B pictures: they predict only from its I picture
    let mut broken = order_head(Some(true), 2, 1);
    broken[7] |= 0x20;
    assert_eq!(scan_access_unit(&broken).opens_closed_gop(), Some(true));
    let mut open_broken = order_head(Some(false), 2, 1);
    open_broken[7] |= 0x20;
    assert_eq!(scan_access_unit(&open_broken).opens_closed_gop(), Some(false));
}

#[test]
fn a_head_cut_before_the_coding_extension_ends_is_none() {
    // one GOP of I(2) B(0) B(1) as field pairs, one field per access unit
    let heads: Vec<Vec<u8>> = [(2, 1, 1), (2, 1, 2), (0, 3, 1), (0, 3, 2), (1, 3, 1), (1, 3, 2)].map(|(r, t, s)| order_field_head(r, t, s)).to_vec();
    let header = order_picture_header(None, 2, 1).len();
    let full = heads[0].len();
    let cut = |len: usize| presentation_order(heads.iter().map(|h| &h[..len]), FieldPacking::FieldPerUnit);
    // the extension is whole once its last flag is in: 34 bits after the 4-byte start code
    let needed = header + 4 + 34usize.div_ceil(8);
    for len in 0..needed {
        assert_eq!(cut(len), None, "heads of {len} bytes");
    }
    for len in needed..=full {
        assert_eq!(cut(len), Some(vec![4, 5, 0, 1, 2, 3]), "heads of {len} bytes");
    }
}

#[test]
fn a_head_cut_inside_the_composite_display_fields_is_none() {
    // as above, with composite_display_flag set on every field: the extension then runs 20 bits
    // past the flag, to 54 bits after its start code
    let composite = |r: u16, t: u8, s: u8| {
        let mut head = order_picture_header(None, r, t);
        head.extend_from_slice(&[0, 0, 1, 0xB5, 0x8F, 0xFF, 0xF0 | s, 0, 0x40, 0, 0]);
        head
    };
    let heads: Vec<Vec<u8>> = [(2, 1, 1), (2, 1, 2), (0, 3, 1), (0, 3, 2), (1, 3, 1), (1, 3, 2)].map(|(r, t, s)| composite(r, t, s)).to_vec();
    let header = order_picture_header(None, 2, 1).len();
    let full = heads[0].len();
    // the parser stops before the composite display fields, so it takes the cut extension;
    // presentation_order checks that they are there
    assert!(matches!(Extension::parse(&heads[0][header + 4..full - 1]), Ok(Extension::PictureCoding(p)) if p.picture_structure == 1));
    assert!(matches!(Extension::parse(&heads[0][header + 4..]), Ok(Extension::PictureCoding(p)) if p.picture_structure == 1));
    let cut = |len: usize| presentation_order(heads.iter().map(|h| &h[..len]), FieldPacking::FieldPerUnit);
    for len in 0..full {
        assert_eq!(cut(len), None, "heads of {len} bytes");
    }
    assert_eq!(cut(full), Some(vec![4, 5, 0, 1, 2, 3]));
}

#[test]
fn fields_whose_extensions_stop_at_the_composite_flag_stay_one_access_unit() {
    // two fields of one I frame, each coding extension setting composite_display_flag and ending
    // there, a slice after each: the splitter still reads them as fields and keeps them together
    let field = |structure: u8| {
        let mut f = order_picture_header(None, 0, 1);
        f.extend_from_slice(&[0, 0, 1, 0xB5, 0x8F, 0xFF, 0xF0 | structure, 0, 0x40]);
        f.extend_from_slice(&[0, 0, 1, 0x01, 0x80]);
        f
    };
    let es = [field(1), field(2)].concat();
    assert_eq!(access_units(&es).len(), 1);
}

#[test]
fn an_mpeg1_head_reaches_its_first_slice() {
    // an MPEG-1 picture header followed by a sequence end, with no slice between them, does not
    // show that its headers are complete
    let ended = [order_picture_header(None, 0, 1), vec![0, 0, 1, 0xB7]].concat();
    assert_eq!(presentation_order([&ended], FieldPacking::FramePerUnit), None);
    assert_eq!(presentation_order([order_head(None, 0, 1)], FieldPacking::FramePerUnit), Some(vec![0]));
}

#[test]
fn a_gop_after_a_whole_field_pair_is_not_taken_for_its_second_field() {
    // each access unit holds both fields of a frame; B(1) is bottom field first, and the next
    // GOP's I(1) is top field first with the same reference
    let pair = |gop: bool, r: u16, t: u8, first: u8| {
        let mut head = if gop { order_picture_header(Some(false), r, t)[..8].to_vec() } else { Vec::new() };
        head.extend(order_field_head(r, t, first));
        let one_field = head.len();
        head.extend(order_field_head(r, t, 3 - first));
        (head, one_field)
    };
    for gop_headers in [true, false] {
        let heads = [pair(gop_headers, 2, 1, 1), pair(false, 0, 3, 1), pair(false, 1, 3, 2), pair(gop_headers, 1, 1, 1), pair(false, 0, 3, 1)];
        assert_eq!(
            presentation_order(heads.iter().map(|(h, _)| h), FieldPacking::FramePerUnit),
            Some(vec![2, 0, 1, 4, 3]),
            "gop headers: {gop_headers}"
        );
        // a head that reaches only the first field of each pair
        assert_eq!(
            presentation_order(heads.iter().map(|(h, n)| &h[..*n]), FieldPacking::FramePerUnit),
            Some(vec![2, 0, 1, 4, 3]),
            "gop headers: {gop_headers}"
        );
    }
}

#[test]
fn references_past_1023_keep_counting() {
    // no GOP headers: one I picture, then P pictures only
    let heads = (0..1030u16).map(|r| order_head(None, r % 1024, if r == 0 { 1 } else { 2 }));
    assert_eq!(presentation_order(heads, FieldPacking::FramePerUnit), Some((0..1030).collect()));
    // I(2) after the wrap is stored before the B pictures 1023, 0 and 1 it follows on screen
    let lead = (0..1023u16).map(|r| (r, if r == 0 { 1 } else { 2 }));
    let heads = lead.chain([(2, 1), (1023, 3), (0, 3), (1, 3)]).map(|(r, t)| order_head(None, r, t));
    assert_eq!(presentation_order(heads, FieldPacking::FramePerUnit), Some((0..1023).chain([1026, 1023, 1024, 1025]).collect()));
}

#[test]
fn two_gops_meeting_on_one_reference_are_not_a_field_pair() {
    // whole field pairs of I(0) P(1) I(2) and I(2) B(0) B(1), no GOP headers, the second GOP
    // bottom field first: a head that ends in the first field must give the order of a whole one
    let heads = [(0, 1, 1), (1, 2, 1), (2, 1, 1), (2, 1, 2), (0, 3, 2), (1, 3, 2)].map(|(r, t, first)| {
        let head = order_field_head(r, t, first);
        let one_field = head.len();
        ([head, order_field_head(r, t, 3 - first)].concat(), one_field)
    });
    let order = Some(vec![0, 1, 2, 5, 3, 4]);
    assert_eq!(presentation_order(heads.iter().map(|(h, _)| h), FieldPacking::FramePerUnit), order);
    assert_eq!(presentation_order(heads.iter().map(|(h, n)| &h[..*n]), FieldPacking::FramePerUnit), order);
}

#[test]
fn a_p_picture_presents_last_however_many_b_pictures_follow() {
    let heads = [(0, 1), (600, 2)].into_iter().chain((100..600).map(|r| (r, 3))).map(|(r, t)| order_head(None, r, t));
    assert_eq!(presentation_order(heads, FieldPacking::FramePerUnit), Some([0, 501].into_iter().chain(1..501).collect()));
}

#[test]
fn b_pictures_far_below_their_anchor_present_before_it() {
    let heads = [(0, 1), (600, 2)].into_iter().chain((1..600).map(|r| (r, 3))).map(|(r, t)| order_head(None, r, t));
    assert_eq!(presentation_order(heads, FieldPacking::FramePerUnit), Some([0, 600].into_iter().chain(1..600).collect()));
}

#[test]
fn a_rejected_coding_extension_is_none_not_mpeg1() {
    // one GOP of I(2) B(0) B(1) as field pairs, one field per access unit; the first field's coding
    // extension stops two bits short of its last flag and a slice follows, so the parser rejects it
    let mut heads: Vec<Vec<u8>> =
        [(2, 1, 1), (2, 1, 2), (0, 3, 1), (0, 3, 2), (1, 3, 1), (1, 3, 2)].map(|(r, t, s)| order_field_head(r, t, s)).to_vec();
    assert_eq!(presentation_order(&heads, FieldPacking::FieldPerUnit), Some(vec![4, 5, 0, 1, 2, 3]));
    let mut rejected = order_picture_header(None, 2, 1);
    rejected.extend_from_slice(&[0, 0, 1, 0xB5, 0x8F, 0xFF, 0xF1, 0x00, 0, 0, 1, 0x01]);
    heads[0] = rejected;
    assert_eq!(presentation_order(&heads, FieldPacking::FieldPerUnit), None);
}

#[test]
fn whole_frame_units_never_pair_fields_across_units() {
    // whole field pairs of I(2), then I(2) B(0) B(1) bottom field first, no GOP headers: the second
    // I(2) opens a GOP, whether each head holds the whole pair or ends after the first field
    let heads = [(2, 1, 1), (2, 1, 2), (0, 3, 2), (1, 3, 2)].map(|(r, t, first)| {
        let head = order_field_head(r, t, first);
        let one_field = head.len();
        ([head, order_field_head(r, t, 3 - first)].concat(), one_field)
    });
    let order = Some(vec![0, 3, 1, 2]);
    assert_eq!(presentation_order(heads.iter().map(|(h, _)| h), FieldPacking::FramePerUnit), order);
    assert_eq!(presentation_order(heads.iter().map(|(h, n)| &h[..*n]), FieldPacking::FramePerUnit), order);
}

#[test]
fn heads_that_contradict_the_packing_are_none() {
    let pair = [order_field_head(2, 1, 1), order_field_head(2, 1, 2)].concat();
    // one field per unit, but a unit holds both
    assert_eq!(presentation_order([&pair], FieldPacking::FieldPerUnit), None);
    // one field per unit, and the last field has no second
    assert_eq!(presentation_order([order_field_head(2, 1, 1)], FieldPacking::FieldPerUnit), None);
    // whole frames per unit, and the second picture is not the other field of the first
    let mismatched = [order_field_head(2, 1, 1), order_field_head(0, 3, 2)].concat();
    assert_eq!(presentation_order([&mismatched], FieldPacking::FramePerUnit), None);
    assert_eq!(presentation_order([&pair], FieldPacking::FramePerUnit), Some(vec![0]));
}

#[test]
fn whole_frame_units_reject_a_gop_header_between_fields() {
    // I(2) top, GOP header, I(2) bottom in one unit: the fields cannot form one frame across a GOP
    let mut split = order_field_head(2, 1, 1);
    split.extend_from_slice(&[0, 0, 1, 0xB8, 0, 0, 0, 0]);
    split.extend_from_slice(&order_field_head(2, 1, 2));
    assert_eq!(presentation_order([&split], FieldPacking::FramePerUnit), None);
    // a GOP header before the first field is accepted
    let mut opened = vec![0, 0, 1, 0xB8, 0, 0, 0, 0];
    opened.extend_from_slice(&order_field_head(2, 1, 1));
    opened.extend_from_slice(&order_field_head(2, 1, 2));
    assert_eq!(presentation_order([&opened], FieldPacking::FramePerUnit), Some(vec![0]));
}

#[test]
fn a_cut_extension_after_the_coding_extension_is_none() {
    // a whole frame picture coding extension, then a quant matrix extension cut after its first
    // load flag: the picture's extensions do not all parse
    let mut head = order_picture_header(None, 0, 1);
    head.extend_from_slice(&[0, 0, 1, 0xB5, 0x8F, 0xFF, 0xF3, 0, 0, 0, 0]);
    assert_eq!(presentation_order([&head], FieldPacking::FramePerUnit), Some(vec![0]));
    head.extend_from_slice(&[0, 0, 1, 0xB5, 0x38]);
    assert_eq!(presentation_order([&head], FieldPacking::FramePerUnit), None);
}

#[test]
fn an_mpeg2_picture_without_its_coding_extension_is_not_taken_for_mpeg1() {
    // a sequence extension before the picture marks the stream MPEG-2, so a picture that reaches
    // its slice without a picture coding extension is damaged, not an MPEG-1 frame
    let sequence_extension = [0, 0, 1, 0xB5, 0x14, 0x8A, 0, 0x01, 0, 0];
    let head = [&sequence_extension[..], &order_head(None, 0, 1)].concat();
    assert_eq!(presentation_order([order_head(None, 0, 1)], FieldPacking::FramePerUnit), Some(vec![0]));
    assert_eq!(presentation_order([&head], FieldPacking::FramePerUnit), None);
    // one field per unit, and the two fields of the I frame lost their extensions: the other
    // heads are MPEG-2, so the pair is not read as two MPEG-1 frames
    let mut heads: Vec<Vec<u8>> =
        [(2, 1, 1), (2, 1, 2), (0, 3, 1), (0, 3, 2), (1, 3, 1), (1, 3, 2)].map(|(r, t, s)| order_field_head(r, t, s)).to_vec();
    heads[0] = order_head(None, 2, 1);
    heads[1] = order_head(None, 2, 1);
    assert_eq!(presentation_order(&heads, FieldPacking::FieldPerUnit), None);
    heads.reverse();
    assert_eq!(presentation_order(&heads, FieldPacking::FieldPerUnit), None);
}
