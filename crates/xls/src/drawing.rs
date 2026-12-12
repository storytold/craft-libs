//! Pictures, from the Office Drawing records ([MS-ODRAW]): the workbook's
//! MsoDrawingGroup holds the pictures (a BStore of FBSE entries, each with its BLIP), and each
//! sheet's MsoDrawing records hold its shapes; a shape whose properties name a BLIP (`pib`,
//! 0x0104) and that has a client anchor (cells and fractions of them) is a picture.

use std::cell::RefCell;
use std::ops::Range;
use std::sync::Arc;

use craft_officeart::blip::{Decode, Format, parse};
use craft_officeart::props::{entries, prop};
use craft_officeart::record::{MAX_DEPTH, Rec, Records};
use craft_officeart::{dib, rt};

use crate::model::{ClientAnchor, Picture};

/// Bytes all of a workbook's pictures may produce together, inflated or copied.
const MAX_PICTURE_BYTES: usize = 256 << 20;

/// One stored picture: its bytes (shared by every shape that shows it) and MIME type, or `None`
/// for a format that is not read (PICT, TIFF) or a damaged one, so that `pib` indexes still
/// line up.
pub(crate) type Blip = Option<(Arc<Vec<u8>>, &'static str)>;

/// The workbook's pictures, from its MsoDrawingGroup's BStore (`pib` 1 is the first).
pub(crate) struct BlipStore {
    /// The MsoDrawingGroup's records joined.
    dgg: Vec<u8>,
    /// Where each slot's FBSE body sits in `dgg`; `None` for a store child that isn't an FBSE,
    /// so that `pib` indexes still line up.
    slots: Vec<Option<Range<usize>>>,
    /// What the workbook's pictures may still produce, and each slot once it has been read.
    read: RefCell<(Decode, Vec<Option<Blip>>)>,
}

impl Default for BlipStore {
    fn default() -> Self {
        BlipStore::new(Vec::new())
    }
}

impl BlipStore {
    pub(crate) fn new(dgg: Vec<u8>) -> Self {
        BlipStore::within(dgg, MAX_PICTURE_BYTES)
    }

    /// A store whose pictures may produce at most `budget` bytes together.
    fn within(dgg: Vec<u8>, budget: usize) -> Self {
        let mut slots = Vec::new();
        'stores: for group in Records::new(&dgg).filter(|r| r.kind == rt::DGG_CONTAINER) {
            let group_at = group.offset + 8;
            for store in Records::new(group.data).filter(|r| r.kind == rt::BSTORE_CONTAINER) {
                let store_at = group_at + store.offset + 8;
                for entry in Records::new(store.data) {
                    if slots.len() == craft_officeart::blip::MAX_ENTRIES {
                        break 'stores;
                    }
                    let at = store_at + entry.offset + 8;
                    slots.push((entry.kind == rt::FBSE).then(|| at..at + entry.data.len()));
                }
            }
        }
        let read = vec![None; slots.len()];
        BlipStore { dgg, slots, read: RefCell::new((Decode::new(budget), read)) }
    }

    /// How many slots the store has.
    #[cfg(test)]
    fn len(&self) -> usize {
        self.slots.len()
    }

    /// The picture `pib` names, `None` when there is none or it can't be read. A picture is read
    /// the first time a shape asks for it and kept, read or not, for every later shape: a picture
    /// no sheet shows costs nothing of the allowance, and one shown twice is charged once.
    pub(crate) fn get(&self, pib: u32) -> Blip {
        let i = usize::try_from(pib).ok()?.checked_sub(1)?;
        let mut read = self.read.try_borrow_mut().ok()?;
        let (work, read) = &mut *read;
        let slot = read.get_mut(i)?;
        if let Some(blip) = slot {
            return blip.clone();
        }
        let entry = self.slots.get(i).cloned().flatten().and_then(|r| self.dgg.get(r));
        let blip = entry.and_then(|f| fbse_blip(f, work)).map(|(b, m)| (Arc::new(b), m));
        *slot = Some(blip.clone());
        blip
    }
}

/// A picture's bytes and MIME type.
type Bytes = Option<(Vec<u8>, &'static str)>;

/// The picture of one FBSE (its BLIP record after its description and name), within `work`: a
/// metafile inflated, a WMF with its placeable header put back so the picture keeps its size, a
/// DIB as a BMP file. PICT and TIFF are not read. The BLIP is the record embedded after the
/// name, whatever the FBSE's `size` says (a workbook has no delay stream): unlike a `.doc`, a
/// size of 0 doesn't mean there is no picture.
fn fbse_blip(fbse: &[u8], work: &mut Decode) -> Bytes {
    let name = usize::from(*fbse.get(33)?);
    let rec = Rec::at(fbse, 36usize.checked_add(name)?)?;
    let blip = parse(&rec)?;
    let mime = match blip.format {
        Format::Pict | Format::Tiff => return None,
        f => f.file().1,
    };
    let bytes = match blip.format {
        // The DIB is copied once, into its BMP file, charged whole.
        Format::Dib => dib::to_bmp_within(blip.raw(), usize::MAX, work)?,
        // With its placeable header, the copy that adds it charged too.
        Format::Wmf => craft_officeart::blip::with_placeable_header(&blip, usize::MAX, work)?,
        _ => blip.bytes(usize::MAX, work)?,
    };
    Some((bytes, mime))
}

/// A picture shape: its BLIP (1-based) and client anchor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PictureShape {
    pub pib: u32,
    pub anchor: ClientAnchor,
}

/// The picture shapes in a sheet's drawing (its MsoDrawing records joined), reading at most
/// `budget` records more (one budget for the whole workbook, [`craft_officeart::record::MAX_RECORDS`] to start with),
/// and whether the budget ran out before the drawing's last record or a container nested past
/// [`MAX_DEPTH`] was left unread, so shapes may be missing.
pub(crate) fn picture_shapes(dg: &[u8], budget: &mut usize) -> (Vec<PictureShape>, bool) {
    let mut out = Vec::new();
    let mut cut = false;
    walk(dg, 0, &mut out, budget, &mut cut);
    (out, cut)
}

/// The picture shapes in containers nested at most [`MAX_DEPTH`] deep, reading at most `budget`
/// records more (shared by the whole workbook); `cut` is set when a record is left unread, by the
/// budget or the depth limit.
fn walk(b: &[u8], depth: usize, out: &mut Vec<PictureShape>, budget: &mut usize, cut: &mut bool) {
    if depth > MAX_DEPTH {
        *cut |= !b.is_empty();
        return;
    }
    for r in Records::new(b) {
        if *budget == 0 {
            *cut = true;
            return;
        }
        *budget -= 1;
        if r.kind == rt::SP_CONTAINER {
            if let Some(p) = shape(r.data, budget, cut) {
                out.push(p);
            }
        } else if r.is_container() {
            walk(r.data, depth + 1, out, budget, cut);
        }
    }
}

/// A shape container's BLIP and anchor, when it has both and the budget reads all its records.
fn shape(sp: &[u8], budget: &mut usize, cut: &mut bool) -> Option<PictureShape> {
    let (mut pib, mut anchor) = (None, None);
    for r in Records::new(sp) {
        if *budget == 0 {
            *cut = true;
            return None;
        }
        *budget -= 1;
        let body = r.data;
        match r.kind {
            // Properties: `instance` of them, six bytes each (id with flags, value).
            rt::FOPT => {
                // The last `pib` entry counts; a complex one (its operand a length) is no index.
                if let Some(e) = entries(body, usize::from(r.instance)).filter(|e| e.pid == prop::PIB).last() {
                    pib = (!e.is_complex).then_some(e.op);
                }
            }
            // Client anchor: flags, then eight 16-bit values.
            rt::CLIENT_ANCHOR => {
                let mut v = [0u16; 8];
                for (i, slot) in v.iter_mut().enumerate() {
                    let at = 2 + i * 2;
                    *slot = u16::from_le_bytes([*body.get(at)?, *body.get(at + 1)?]);
                }
                let [col1, dx1, row1, dy1, col2, dx2, row2, dy2] = v;
                anchor = Some(ClientAnchor { col1, dx1, row1, dy1, col2, dx2, row2, dy2 });
            }
            _ => {}
        }
    }
    Some(PictureShape { pib: pib.filter(|p| *p > 0)?, anchor: anchor? })
}

/// Adds the pictures `shapes` show to a sheet's `pictures`, keeping at most `cap`, and whether
/// a shape's picture was left out: unreadable, or past the cap. A shape past the cap asks the
/// store for nothing, so a picture the sheet can't keep costs none of the workbook's allowance.
pub(crate) fn add_pictures(store: &BlipStore, shapes: Vec<PictureShape>, pictures: &mut Vec<Picture>, cap: usize) -> bool {
    let mut skipped = false;
    for shape in shapes {
        if pictures.len() >= cap {
            return true;
        }
        match store.get(shape.pib) {
            Some((data, mime)) => pictures.push(Picture { anchor: shape.anchor, data, mime }),
            None => skipped = true,
        }
    }
    skipped
}

#[cfg(test)]
mod tests {
    use super::*;
    use craft_officeart::record::MAX_RECORDS;

    fn rec(vi: u16, ty: u16, body: &[u8]) -> Vec<u8> {
        [&vi.to_le_bytes()[..], &ty.to_le_bytes(), &(body.len() as u32).to_le_bytes(), body].concat()
    }

    /// An FBSE body holding `blip`: 36 bytes of description (its size at 20), then the BLIP.
    fn fbse_of(blip: &[u8]) -> Vec<u8> {
        let mut d = [0u8; 36];
        d[20..24].copy_from_slice(&(blip.len() as u32).to_le_bytes());
        [&d[..], blip].concat()
    }

    /// A metafile BLIP: one identifier, the 34-byte header (`fields` as eight u32s, then the
    /// compression and filter bytes), then `saved`.
    fn metafile_blip(ty: u16, instance: u16, fields: [u32; 8], compression: u8, saved: &[u8]) -> Vec<u8> {
        let mut header: Vec<u8> = fields.iter().flat_map(|v| v.to_le_bytes()).collect();
        header.extend_from_slice(&[compression, 0xFE]);
        rec(instance << 4, ty, &[&[0u8; 16][..], &header, saved].concat())
    }

    #[test]
    fn pictures_and_their_anchors_are_found_and_hostile_drawings_are_harmless() {
        let png = [0x89, b'P', b'N', b'G'];
        let blip = rec(0x6E00, 0xF01E, &[&[0u8; 17][..], &png].concat());
        let fbse = rec(0x0062, 0xF007, &fbse_of(&blip));
        let wmf = rec(0x0062, 0xF007, &fbse_of(&rec(0x2160, 0xF01B, &[0; 60])));
        let dgg = rec(0x000F, 0xF000, &rec(0x002F, 0xF001, &[fbse, wmf].concat()));
        let store = BlipStore::new(dgg.clone());
        assert_eq!(store.len(), 2);
        assert_eq!(store.get(1), Some((Arc::new(png.to_vec()), "image/png")));
        assert_eq!(store.get(2), None, "a damaged metafile keeps its slot");
        // A shape with pib 1 and an anchor from B2 (half way across) to D5.
        let opt = rec(0x0013, 0xF00B, &[&0x4104u16.to_le_bytes()[..], &1u32.to_le_bytes()].concat());
        let anchor_body: Vec<u8> = [0u16, 1, 512, 1, 0, 3, 0, 4, 0].iter().flat_map(|v| v.to_le_bytes()).collect();
        let sp = rec(0x000F, 0xF004, &[opt, rec(0x0000, 0xF010, &anchor_body)].concat());
        let dg = rec(0x000F, 0xF002, &rec(0x000F, 0xF003, &sp));
        let anchor = ClientAnchor { col1: 1, dx1: 512, row1: 1, dy1: 0, col2: 3, dx2: 0, row2: 4, dy2: 0 };
        assert_eq!(picture_shapes(&dg, &mut MAX_RECORDS.clone()), (vec![PictureShape { pib: 1, anchor }], false));
        // Truncated or nonsense drawings give nothing, never a panic.
        for bad in [&[][..], &[0xFF; 8][..], &[0; 70][..], &fbse_of(&[0xFF; 60])[..]] {
            let _ = fbse_blip(bad, &mut Decode::new(usize::MAX));
        }
        for bad in [&dg[..dg.len() - 5], &[0xFF; 40][..], &[][..], &dgg[..20]] {
            let _ = picture_shapes(bad, &mut MAX_RECORDS.clone());
            let _ = BlipStore::new(bad.to_vec()).get(1);
        }
    }

    /// A store child that isn't an FBSE (here a BLIP stored in the store itself) keeps its `pib`
    /// slot, so the FBSE after it is still `pib` 2.
    #[test]
    fn a_store_child_that_isnt_an_fbse_keeps_its_slot() {
        let png = [0x89, b'P', b'N', b'G'];
        let blip = rec(0x6E00, 0xF01E, &[&[0u8; 17][..], &png].concat());
        let fbse = rec(0x0062, 0xF007, &fbse_of(&blip));
        let dgg = rec(0x000F, 0xF000, &rec(0x002F, 0xF001, &[blip, fbse].concat()));
        let store = BlipStore::new(dgg);
        assert_eq!(store.len(), 2);
        assert_eq!(store.get(2), Some((Arc::new(png.to_vec()), "image/png")));
    }

    /// A picture is read when a sheet first shows it: pictures no sheet shows don't use up the
    /// allowance a shown one needs, and a picture shown twice is charged once.
    #[test]
    fn pictures_are_charged_when_first_shown() {
        let png = |n: u8| [&[0x89, b'P', b'N', b'G'][..], &[n; 100]].concat();
        let entry = |p: &[u8]| rec(0x0062, 0xF007, &fbse_of(&rec(0x6E00, 0xF01E, &[&[0u8; 17][..], p].concat())));
        let dgg = rec(0x000F, 0xF000, &rec(0x002F, 0xF001, &[entry(&png(1)), entry(&png(2)), entry(&png(3))].concat()));
        // Room for one picture's copy (104 bytes), not two.
        let store = BlipStore::within(dgg, 150);
        let shown = |pib| store.get(pib).map(|(b, _)| b[4]);
        assert_eq!(shown(3), Some(3), "the picture shown is read; the two before it weren't");
        assert_eq!(shown(3), Some(3), "shown again, it isn't charged again");
        assert_eq!(shown(1), None, "a second picture is past the allowance");
    }

    /// A sheet at its picture cap reads no more pictures, so one it would throw away doesn't use
    /// up the allowance a later sheet's picture needs.
    #[test]
    fn a_sheet_at_its_picture_cap_reads_no_more_pictures() {
        let png = |n: u8| [&[0x89, b'P', b'N', b'G'][..], &[n; 100]].concat();
        let entry = |p: &[u8]| rec(0x0062, 0xF007, &fbse_of(&rec(0x6E00, 0xF01E, &[&[0u8; 17][..], p].concat())));
        let dgg = rec(0x000F, 0xF000, &rec(0x002F, 0xF001, &[entry(&png(1)), entry(&png(2)), entry(&png(3))].concat()));
        // Room for two pictures' copies (104 bytes each), not three.
        let store = BlipStore::within(dgg, 250);
        let at = |pib| PictureShape { pib, anchor: ClientAnchor::default() };
        let (mut first, mut second) = (Vec::new(), Vec::new());
        assert!(add_pictures(&store, vec![at(1), at(2)], &mut first, 1), "the second shape is past the cap");
        assert_eq!(first.len(), 1);
        assert!(!add_pictures(&store, vec![at(3)], &mut second, 1), "the later sheet's picture fits the allowance");
        assert_eq!(second.iter().map(|p| p.data[4]).collect::<Vec<_>>(), [3]);
    }

    #[test]
    fn metafiles_share_one_budget() {
        // A zlib metafile of 1000 zero bytes, as an EMF BLIP with one identifier.
        let raw = vec![0u8; 1000];
        let z = miniz_oxide::deflate::compress_to_vec_zlib(&raw, 6);
        let fbse = fbse_of(&metafile_blip(0xF01A, 0x3D4, [1000, 0, 0, 10, 10, 0, 0, z.len() as u32], 0, &z));
        let mut work = Decode::new(1500);
        assert_eq!(fbse_blip(&fbse, &mut work).map(|(b, _)| b.len()), Some(1000));
        assert_eq!(work.left, 500 - z.len(), "its compressed bytes and what they inflated to");
        // The second would inflate past what is left: refused, not cut.
        assert_eq!(fbse_blip(&fbse, &mut work), None);
    }

    #[test]
    fn a_wmf_gets_its_placeable_header_back_and_a_dib_becomes_a_bmp() {
        // Bounds 0,0–2000×1000 units over 2 × 1 inches (EMUs): 1000 units an inch; stored as is.
        let wmf = b"WMF records".to_vec();
        let n = wmf.len() as u32;
        let fbse = fbse_of(&metafile_blip(0xF01B, 0x216, [n, 0, 0, 2000, 1000, 2 * 914_400, 914_400, n], 0xFE, &wmf));
        let (bytes, mime) = fbse_blip(&fbse, &mut Decode::new(usize::MAX)).expect("wmf");
        assert_eq!(mime, "image/x-wmf");
        assert_eq!(&bytes[..4], &0x9AC6_CDD7u32.to_le_bytes());
        assert_eq!(u16::from_le_bytes([bytes[14], bytes[15]]), 1000, "units per inch");
        let sum = bytes[..20].chunks(2).fold(0u16, |x, w| x ^ u16::from_le_bytes([w[0], w[1]]));
        assert_eq!(u16::from_le_bytes([bytes[20], bytes[21]]), sum);
        assert_eq!(&bytes[22..], &wmf[..]);
        // A 1 × 1, 24-bit DIB: the pixels start right after the file and info headers.
        let mut dib = Vec::new();
        for v in [40u32, 1, 1] {
            dib.extend_from_slice(&v.to_le_bytes());
        }
        dib.extend_from_slice(&1u16.to_le_bytes());
        dib.extend_from_slice(&24u16.to_le_bytes());
        dib.extend_from_slice(&[0; 24]);
        dib.extend_from_slice(&[0, 0, 255, 0]);
        let fbse = fbse_of(&rec(0x7A80, 0xF01F, &[&[0u8; 17][..], &dib].concat()));
        let (bmp, mime) = fbse_blip(&fbse, &mut Decode::new(usize::MAX)).expect("bmp");
        assert_eq!(mime, "image/bmp");
        assert_eq!(&bmp[..2], b"BM");
        assert_eq!(u32::from_le_bytes(bmp[10..14].try_into().unwrap()), 54);
        assert_eq!(bmp.len(), 14 + dib.len());
    }

    /// A workbook's drawings read at most the shared limit of records together, and containers
    /// nested at most the shared depth.
    #[test]
    fn a_drawing_walk_is_bounded() {
        let opt = rec(0x0013, 0xF00B, &[&0x4104u16.to_le_bytes()[..], &1u32.to_le_bytes()].concat());
        let anchor_body: Vec<u8> = [0u16; 9].iter().flat_map(|v| v.to_le_bytes()).collect();
        let picture = rec(0x000F, 0xF004, &[opt, rec(0x0000, 0xF010, &anchor_body)].concat());
        // Three records a picture: half as many pictures as the limit need half again its records.
        let count = MAX_RECORDS / 4;
        let many = rec(0x000F, 0xF003, &vec![picture.clone(); count].concat());
        let mut budget = MAX_RECORDS;
        let (first, first_cut) = picture_shapes(&many, &mut budget);
        let (second, second_cut) = picture_shapes(&many, &mut budget);
        let (first, second) = (first.len(), second.len());
        assert!(first == count && second < count, "{first} then {second}: the second sheet gets what is left");
        // The second sheet is told its drawing was cut short; the first, read whole, isn't.
        assert!(!first_cut && second_cut);
        // A budget used up exactly by the drawing's last record cuts nothing.
        let one = rec(0x000F, 0xF003, &picture);
        assert!(!picture_shapes(&one, &mut 4).1);
        assert!(picture_shapes(&one, &mut 3).1);
        let nested = |levels: usize| (0..levels).fold(picture.clone(), |inner, _| rec(0x000F, 0xF003, &inner));
        assert_eq!(
            picture_shapes(&nested(MAX_DEPTH), &mut MAX_RECORDS.clone()),
            (vec![PictureShape { pib: 1, anchor: ClientAnchor::default() }], false)
        );
        let (deep, deep_cut) = picture_shapes(&nested(MAX_DEPTH + 2), &mut MAX_RECORDS.clone());
        assert!(deep.is_empty() && deep_cut, "past the depth limit, and told so");
    }
}
