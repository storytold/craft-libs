//! Floating pictures: a `Spa` places each one from its anchor character ([MS-DOC] §2.8.27
//! PlcfSpa), and the `OfficeArtContent` ([MS-DOC] §2.9.172) holds the shapes, one drawing for the
//! main text and one for the headers, and the store of the images they show.

use std::collections::HashMap;

use craft_wordmodel::geom::normalize_degrees;
use craft_wordmodel::para::{Anchor, Float, FloatAlign, Wrap, WrapText};
use craft_wordmodel::section::SectionProps;

use super::fkp;
use super::picture::{self, Blip, SP_CONTAINER, SPT_PICTURE_FRAME, StoredBlip, emu, fixed, fsp, rec};

/// OfficeArt record types ([MS-ODRAW] §2.2).
const DGG_CONTAINER: u16 = 0xF000;
const BSTORE_CONTAINER: u16 = 0xF001;
const DG_CONTAINER: u16 = 0xF002;
const SPGR_CONTAINER: u16 = 0xF003;
const FDGG_BLOCK: u16 = 0xF006;
const FDG: u16 = 0xF008;
const FSPGR: u16 = 0xF009;
const CLIENT_ANCHOR: u16 = 0xF010;
const CLIENT_DATA: u16 = 0xF011;
const TERTIARY_FOPT: u16 = 0xF122;

/// FSP flags ([MS-ODRAW] §2.2.40).
const IS_PATRIARCH: u32 = 0x0005;
const FLIP_H: u32 = 0x0040;
const FLIP_V: u32 = 0x0080;
const IS_ANCHORED: u32 = 0x0A00;
const IS_BACKGROUND: u32 = 0x0E00;

/// Shape ids come in clusters of this many, each cluster one drawing's.
const CLUSTER: u32 = 1024;
/// A picture's largest side, and the farthest its edges are from its frame of reference (points),
/// as the reader keeps them.
const MAX_SIDE: f32 = 1584.0;
const MAX_OFFSET: f32 = 2.0 * MAX_SIDE;

/// A picture anchored at a character of the main text or of a header.
pub(crate) struct FloatingPicture {
    /// The anchor's CP (absolute).
    pub(crate) cp: u32,
    /// The image's place in the [`BlipStore`], from 1.
    pub(crate) pib: u32,
    pub(crate) w: f32,
    pub(crate) h: f32,
    pub(crate) crop: [f32; 4],
    pub(crate) alt: String,
    pub(crate) float: Float,
}

/// The images floating pictures show, each stored once.
#[derive(Default)]
pub(crate) struct BlipStore {
    blips: Vec<(StoredBlip, u32)>,
    by_media: HashMap<String, u32>,
    /// Size of the images, the one that went past the limit included.
    bytes: usize,
}

impl BlipStore {
    /// The store index (`pib`) of a media item shown `w` × `h` points; `None` when it can't be stored.
    pub(crate) fn add(&mut self, media: &str, bytes: &[u8], (w, h): (f32, f32), crop: [f32; 4]) -> Option<u32> {
        if let Some(&pib) = self.by_media.get(media) {
            if let Some((_, refs)) = self.blips.get_mut(pib as usize - 1) {
                *refs += 1;
            }
            return Some(pib);
        }
        if bytes.len() > picture::MAX_PICTURE || self.bytes > picture::MAX_DATA {
            return None;
        }
        let [(goal_w, _), (goal_h, _)] = picture::goals_and_ratios(w, h, picture::crop_fractions(crop));
        let blip = StoredBlip::new(&Blip::of(bytes)?, (goal_w, goal_h));
        self.bytes = self.bytes.saturating_add(blip.record.len());
        if self.bytes > picture::MAX_DATA {
            return None;
        }
        self.blips.push((blip, 1));
        let pib = u32::try_from(self.blips.len()).ok()?;
        self.by_media.insert(media.to_string(), pib);
        Some(pib)
    }

    /// Size of the images, past [`picture::MAX_DATA`] once one was refused for it.
    pub(crate) fn bytes(&self) -> usize {
        self.bytes
    }

    /// The `OfficeArtBStoreContainer`; the images go at the end of the WordDocument stream, where
    /// Word keeps them.
    pub(crate) fn write(&self, word: &mut Vec<u8>) -> Vec<u8> {
        let mut entries = Vec::new();
        for (blip, refs) in &self.blips {
            let at = word.len() as u32;
            word.extend_from_slice(&blip.record);
            entries.extend_from_slice(&blip.fbse(*refs, Some(at)));
        }
        rec(0xF, self.blips.len().min(0xFFF) as u16, BSTORE_CONTAINER, &entries)
    }
}

/// The format has no margin areas to place a picture in: give each picture in one the same place
/// on the page of its section (its odd pages, where the inside margin is the left one).
pub(crate) fn place_from_page<'s>(pictures: &mut [FloatingPicture], gutter_at_top: bool, section_of: impl Fn(u32) -> Option<&'s SectionProps>) {
    for p in pictures {
        let Some(s) = section_of(p.cp) else { continue };
        let (left_gutter, top_gutter) = if gutter_at_top { (0.0, s.gutter) } else { (s.gutter, 0.0) };
        let f = &mut p.float;
        if let Some(area) = margin_area(f.h_rel, s.page_w, s.margin_left + left_gutter, s.margin_right) {
            f.x = place_in(area, f.h_align.take(), f.x, p.w);
            f.h_rel = Anchor::Page;
        }
        if let Some(area) = margin_area(f.v_rel, s.page_h, s.margin_top.abs() + top_gutter, s.margin_bottom.abs()) {
            f.y = place_in(area, f.v_align.take(), f.y, p.h);
            f.v_rel = Anchor::Page;
        }
    }
}

/// Where a margin area starts on a page `size` long, and how long it is.
fn margin_area(anchor: Anchor, size: f32, before: f32, after: f32) -> Option<(f32, f32)> {
    match anchor {
        Anchor::LeftMargin | Anchor::TopMargin | Anchor::InsideMargin => Some((0.0, before)),
        Anchor::RightMargin | Anchor::BottomMargin | Anchor::OutsideMargin => Some((size - after, after)),
        _ => None,
    }
}

/// The offset from the page's edge of something `size` long in an area.
fn place_in((start, len): (f32, f32), align: Option<FloatAlign>, offset: f32, size: f32) -> f32 {
    start
        + match align {
            None => offset,
            Some(FloatAlign::Start | FloatAlign::Inside) => 0.0,
            Some(FloatAlign::Center) => (len - size) / 2.0,
            Some(FloatAlign::End | FloatAlign::Outside) => len - size,
        }
}

/// A subdocument pictures float in: its first CP and its length.
#[derive(Clone, Copy)]
pub(crate) struct Subdocument {
    pub(crate) start: u32,
    pub(crate) len: u32,
}

/// What the Table stream holds of the floating pictures; all empty when there are none.
#[derive(Default)]
pub(crate) struct Drawings {
    /// `OfficeArtContent`.
    pub(crate) content: Vec<u8>,
    /// The `PlcfSpa` of the main text and of the headers.
    pub(crate) main_anchors: Vec<u8>,
    pub(crate) header_anchors: Vec<u8>,
}

/// Build the drawings of the main text and of the headers around the image `store`.
pub(crate) fn write(pictures: &[FloatingPicture], store: &[u8], main: Subdocument, headers: Subdocument) -> Drawings {
    if pictures.is_empty() {
        return Drawings::default();
    }
    let (in_main, in_headers) = (pictures_in(pictures, main), pictures_in(pictures, headers));
    let body = Drawing::new(0, 1, &in_main);
    let after_body = 1 + body.clusters();
    let mut drawings = vec![body];
    if !in_headers.is_empty() {
        drawings.push(Drawing::new(1, after_body, &in_headers));
    }
    let mut content = drawing_group(&drawings, store);
    for d in &drawings {
        content.push(d.label);
        content.extend_from_slice(&d.record());
    }
    let mut anchors = drawings.iter().zip([main, headers]).map(|(d, sub)| d.anchors(sub));
    Drawings { content, main_anchors: anchors.next().unwrap_or_default(), header_anchors: anchors.next().unwrap_or_default() }
}

fn pictures_in(pictures: &[FloatingPicture], sub: Subdocument) -> Vec<&FloatingPicture> {
    pictures.iter().filter(|p| (sub.start..sub.start + sub.len).contains(&p.cp)).collect()
}

/// One `OfficeArtDgContainer`: a patriarch, the pictures and, in the main text, the page background.
struct Drawing<'a> {
    /// `dgglbl`: 0 for the main text, 1 for the headers.
    label: u8,
    first_cluster: u32,
    pictures: &'a [&'a FloatingPicture],
}

impl<'a> Drawing<'a> {
    /// Ids kept for the patriarch and the background; the pictures' follow.
    const FIRST_PICTURE: u32 = 2;

    fn new(label: u8, first_cluster: u32, pictures: &'a [&'a FloatingPicture]) -> Self {
        Drawing { label, first_cluster, pictures }
    }

    fn id(&self) -> u16 {
        u16::from(self.label) + 1
    }

    fn shape_ids(&self) -> u32 {
        Self::FIRST_PICTURE + self.pictures.len() as u32
    }

    fn clusters(&self) -> u32 {
        self.shape_ids().div_ceil(CLUSTER)
    }

    fn spid(&self, index: u32) -> u32 {
        self.first_cluster * CLUSTER + index
    }

    fn picture_spid(&self, index: usize) -> u32 {
        self.spid(Self::FIRST_PICTURE + index as u32)
    }

    fn record(&self) -> Vec<u8> {
        let mut fdg = (self.pictures.len() as u32 + 1).to_le_bytes().to_vec();
        fdg.extend_from_slice(&self.spid(self.shape_ids() - 1).to_le_bytes());
        let mut body = rec(0, self.id(), FDG, &fdg);
        let mut shapes = patriarch(self.spid(0));
        for i in self.back_to_front() {
            if let Some(p) = self.pictures.get(i) {
                shapes.extend_from_slice(&picture_shape(p, self.picture_spid(i), i as u32));
            }
        }
        body.extend_from_slice(&rec(0xF, 0, SPGR_CONTAINER, &shapes));
        if self.label == 0 {
            body.extend_from_slice(&background(self.spid(1)));
        }
        rec(0xF, 0, DG_CONTAINER, &body)
    }

    /// The `PlcfSpa`: each picture's anchor in `sub`; nothing when there is no picture.
    fn anchors(&self, sub: Subdocument) -> Vec<u8> {
        if self.pictures.is_empty() {
            return Vec::new();
        }
        let mut cps: Vec<u32> = self.pictures.iter().map(|p| p.cp - sub.start).collect();
        cps.push(sub.len);
        let spas: Vec<Vec<u8>> = self.pictures.iter().enumerate().map(|(i, p)| spa(p, self.picture_spid(i))).collect();
        fkp::plc(&cps, &spas.iter().map(Vec::as_slice).collect::<Vec<_>>())
    }

    /// The pictures' indexes in stacking order: a drawing's later shapes cover its earlier ones.
    fn back_to_front(&self) -> Vec<usize> {
        let mut order: Vec<usize> = (0..self.pictures.len()).collect();
        order.sort_by_key(|&i| self.pictures.get(i).map(|p| p.float.stack()));
        order
    }
}

/// The `OfficeArtDggContainer`: the shape ids each drawing has taken, and the images.
fn drawing_group(drawings: &[Drawing], store: &[u8]) -> Vec<u8> {
    let mut clusters: Vec<(u16, u32)> = Vec::new();
    for d in drawings {
        for n in 0..d.clusters() {
            clusters.push((d.id(), (d.shape_ids() - n * CLUSTER).min(CLUSTER)));
        }
    }
    let shapes: usize = drawings.iter().map(|d| d.pictures.len() + 1).sum();
    let next_spid = (clusters.len() as u32 + 1) * CLUSTER;
    let mut block: Vec<u8> =
        [next_spid, clusters.len() as u32 + 1, shapes as u32, drawings.len() as u32].iter().flat_map(|v| v.to_le_bytes()).collect();
    for (id, used) in clusters {
        block.extend_from_slice(&u32::from(id).to_le_bytes());
        block.extend_from_slice(&used.to_le_bytes());
    }
    let mut body = rec(0, 0, FDGG_BLOCK, &block);
    body.extend_from_slice(store);
    rec(0xF, 0, DGG_CONTAINER, &body)
}

/// The group every shape of a drawing belongs to.
fn patriarch(spid: u32) -> Vec<u8> {
    let mut sp = rec(1, 0, FSPGR, &[0; 16]);
    sp.extend_from_slice(&fsp(0, spid, IS_PATRIARCH));
    rec(0xF, 0, SP_CONTAINER, &sp)
}

/// The page background, unfilled and without a line.
fn background(spid: u32) -> Vec<u8> {
    let mut sp = fsp(1, spid, IS_BACKGROUND);
    sp.extend_from_slice(&picture::fopt(vec![(0x01BF, 0x0010_0000), (0x01FF, 0x0008_0000)], ""));
    sp.extend_from_slice(&rec(0, 0, CLIENT_DATA, &1u32.to_le_bytes()));
    rec(0xF, 0, SP_CONTAINER, &sp)
}

/// A picture's shape; `anchor` is the index of its `Spa`.
fn picture_shape(p: &FloatingPicture, spid: u32, anchor: u32) -> Vec<u8> {
    let f = &p.float;
    let flags = IS_ANCHORED | if f.flip_h { FLIP_H } else { 0 } | if f.flip_v { FLIP_V } else { 0 };
    let mut props = picture::picture_props(picture::crop_fractions(p.crop), p.pib);
    props.push((0x0004, stored_rotation(f)));
    props.push((0x01FF, 0x0008_0000)); // fLine off: a picture has no outline of its own
    for (pid, dist) in [(0x0384, f.dist), (0x0385, f.dist_top), (0x0386, f.dist), (0x0387, f.dist_bottom)] {
        props.push((pid, emu(side(dist)) as u32));
    }
    let behind = if f.wrap == Wrap::BehindText { 0x0020_0020 } else { 0 }; // fBehindDocument
    let hidden = if f.hidden { picture::HIDDEN } else { 0 };
    if behind | hidden != 0 {
        props.push((picture::GROUP_BOOLS, behind | hidden));
    }
    let mut sp = fsp(SPT_PICTURE_FRAME, spid, flags);
    sp.extend_from_slice(&picture::fopt(props, &p.alt));
    let position = position_props(f);
    sp.extend_from_slice(&rec(3, position.len() as u16, TERTIARY_FOPT, &picture::property_table(&position)));
    sp.extend_from_slice(&rec(0, 0, CLIENT_ANCHOR, &anchor.to_le_bytes()));
    sp.extend_from_slice(&rec(0, 0, CLIENT_DATA, &1u32.to_le_bytes()));
    rec(0xF, 0, SP_CONTAINER, &sp)
}

/// `posh`, `posrelh`, `posv` and `posrelv`, which Word 2000 and later place the shape by, and
/// `fLayoutInCell` when it is off.
fn position_props(f: &Float) -> Vec<(u16, u32)> {
    let mut props = vec![(0x038F, alignment(f.h_align)), (0x0390, frame(f.h_rel)), (0x0391, alignment(f.v_align)), (0x0392, frame(f.v_rel))];
    if f.outside_cell {
        props.push((picture::GROUP_BOOLS, 0x8000_0000));
    }
    props
}

/// `posrelh` and `posrelv` values: what a position is measured from.
const FROM_MARGIN: u32 = 0;
const FROM_PAGE: u32 = 1;
const FROM_TEXT: u32 = 2;
const FROM_CHARACTER: u32 = 3;

fn frame(anchor: Anchor) -> u32 {
    match anchor {
        Anchor::Margin => FROM_MARGIN,
        Anchor::Column | Anchor::Paragraph => FROM_TEXT,
        Anchor::Character | Anchor::Line => FROM_CHARACTER,
        // The margin areas are resolved to the page (`place_from_page`).
        _ => FROM_PAGE,
    }
}

/// A `posh` or `posv` value; 0 places the shape by its offset.
fn alignment(align: Option<FloatAlign>) -> u32 {
    match align {
        None => 0,
        Some(FloatAlign::Start) => 1,
        Some(FloatAlign::Center) => 2,
        Some(FloatAlign::End) => 3,
        Some(FloatAlign::Inside) => 4,
        Some(FloatAlign::Outside) => 5,
    }
}

/// A `Spa` ([MS-DOC] §2.9.253): the shape, its bounds in twips and how the text runs around it.
fn spa(p: &FloatingPicture, spid: u32) -> Vec<u8> {
    let f = &p.float;
    let mut v = spid.to_le_bytes().to_vec();
    for side in anchored_bounds(p) {
        v.extend_from_slice(&((side * 20.0).round() as i32).to_le_bytes());
    }
    // From Word 97, which has no character or line frames: those are the text's.
    let from = |anchor| frame(anchor).min(FROM_TEXT) as u16;
    let mut flags = (from(f.h_rel) << 1) | (from(f.v_rel) << 3) | (wrapping(f.wrap) << 5) | (wrapped_sides(f.wrap_text) << 9);
    if f.wrap == Wrap::BehindText {
        flags |= 1 << 14; // fBelowText
    }
    v.extend_from_slice(&flags.to_le_bytes());
    v.extend_from_slice(&[0; 4]); // cTxbx
    v
}

/// Left, top, right and bottom (points). A picture turned by 45°–135° (or 225°–315°) is anchored
/// by its turned bounds: width and height exchanged about the same centre.
fn anchored_bounds(p: &FloatingPicture) -> [f32; 4] {
    let (mut x, mut y) = (finite(p.float.x), finite(p.float.y));
    let (mut w, mut h) = (side(p.w), side(p.h));
    let turned = stored_rotation(&p.float) as f32 / 65_536.0;
    if (45.0..135.0).contains(&turned) || (225.0..315.0).contains(&turned) {
        x += (w - h) / 2.0;
        y += (h - w) / 2.0;
        std::mem::swap(&mut w, &mut h);
    }
    let (x, y) = (within(x, MAX_OFFSET), within(y, MAX_OFFSET));
    [x, y, x + w, y + h]
}

/// The clockwise rotation as the file holds it: 0 to 360 degrees, 16.16 fixed point.
fn stored_rotation(f: &Float) -> u32 {
    fixed(normalize_degrees(f.rot))
}

fn side(v: f32) -> f32 {
    within(v, MAX_SIDE).max(0.0)
}

fn within(v: f32, limit: f32) -> f32 {
    finite(v).clamp(-limit, limit)
}

fn finite(v: f32) -> f32 {
    if v.is_finite() { v } else { 0.0 }
}

/// `Spa.wr`. A picture in line has no `Spa`.
fn wrapping(wrap: Wrap) -> u16 {
    match wrap {
        Wrap::TopAndBottom => 1,
        Wrap::Inline | Wrap::Square => 2,
        Wrap::BehindText | Wrap::InFrontOfText => 3,
        Wrap::Tight => 4,
        Wrap::Through => 5,
    }
}

/// `Spa.wrk`.
fn wrapped_sides(sides: WrapText) -> u16 {
    match sides {
        WrapText::BothSides => 0,
        WrapText::Left => 1,
        WrapText::Right => 2,
        WrapText::Largest => 3,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture(cp: u32, float: Float) -> FloatingPicture {
        FloatingPicture { cp, pib: 1, w: 10.0, h: 10.0, crop: [0.0; 4], alt: String::new(), float }
    }

    #[test]
    fn a_drawings_shapes_go_from_back_to_front() {
        let at = |z: u32| picture(0, Float { z, ..Float::default() });
        let pictures = [at(0), at(7), at(2), at(0), at(5)];
        let refs: Vec<&FloatingPicture> = pictures.iter().collect();
        assert_eq!(Drawing::new(0, 1, &refs).back_to_front(), [2, 4, 1, 0, 3]);
    }

    /// Images that go past the limit together fail the save; one that can't be stored doesn't.
    #[test]
    fn images_past_the_limit_are_counted() {
        let mut bmp = std::io::Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(3, 3).write_to(&mut bmp, image::ImageFormat::Bmp).unwrap();
        let bmp = bmp.into_inner();
        let add = |store: &mut BlipStore, name: &str, bytes: &[u8]| store.add(name, bytes, (10.0, 10.0), [0.0; 4]);
        let mut store = BlipStore::default();
        assert_eq!(add(&mut store, "a", &bmp), Some(1));
        let one = store.bytes();
        assert_eq!(add(&mut store, "text", b"not an image"), None);
        assert_eq!(store.bytes(), one);

        store.bytes = picture::MAX_DATA - one;
        assert_eq!(add(&mut store, "b", &bmp), Some(2), "exactly at the limit");
        assert_eq!(add(&mut store, "c", &bmp), None);
        assert!(store.bytes() > picture::MAX_DATA);
    }

    #[test]
    fn the_sides_text_wraps_on_are_kept() {
        for (wrap_text, wrk) in [(WrapText::BothSides, 0), (WrapText::Left, 1), (WrapText::Right, 2), (WrapText::Largest, 3)] {
            let spa = spa(&picture(0, Float { wrap: Wrap::Square, wrap_text, ..Float::default() }), 1026);
            assert_eq!((spa[21] >> 1) & 0xF, wrk);
        }
    }

    /// Shape ids are unique across the drawings, however many clusters each takes.
    #[test]
    fn shape_ids_never_repeat() {
        for (in_text, in_headers) in [(1, 0), (0, 1), (1022, 1), (1023, 1022), (3000, 1500)] {
            let pictures: Vec<FloatingPicture> = (0..in_text + in_headers).map(|cp| picture(cp, Float::default())).collect();
            let refs: Vec<&FloatingPicture> = pictures.iter().collect();
            let (text, headers) = refs.split_at(in_text as usize);
            let text = Drawing::new(0, 1, text);
            let headers = Drawing::new(1, 1 + text.clusters(), headers);
            let last = text.spid(text.shape_ids() - 1);
            assert!(last < headers.spid(0), "{last} and {}", headers.spid(0));
            assert_eq!(last / CLUSTER + 1, headers.first_cluster, "no cluster is skipped");
        }
    }
}
