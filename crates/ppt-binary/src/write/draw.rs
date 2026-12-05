//! OfficeArt drawings ([MS-ODRAW]): a page's shapes, groups, pictures, placeholders, text boxes
//! and background, and the blip store the pictures go to.

use std::collections::HashMap;

use md4::Digest;

use craft_pptx::placeholder::{Owner, parents};
use craft_pptx::style::{Compound, Dash, GradientShape, LineCap, LineJoin, PictureMode};
use craft_pptx::text::{Anchor as TextAnchor, LevelStyle, ParaProps, RunProps};
use craft_pptx::{
    Background, ColorBase, ColorRef, ColorScheme, Fill, Geom, Layout, Line, Master, MediaId, PhType, Presentation, SchemeSlot, Shape, ShapeKind,
    TextBody, Xfrm,
};

use super::text::{self, TextCtx, ty};
use super::{MU, Writer, atom, atom_ver, container, le32};
use crate::doc::rt;
use crate::draw::prop;

/// EMUs per point.
const EMU: f64 = 12700.0;
/// Groups nested deeper than this are flattened into their last level.
const MAX_GROUP_DEPTH: usize = 32;
/// `msosptPictureFrame`, `msosptTextBox`, `msosptRectangle`.
const PICTURE_FRAME: u16 = 75;
const TEXT_BOX: u16 = 202;
const RECT: u16 = 1;

const FDG: u16 = 0xF008;

/// Where a page sits: what its colours resolve against and what its placeholders inherit.
pub(crate) struct Page<'p> {
    pub scheme: ColorScheme,
    pub master: &'p Master,
    pub layout: Option<&'p Layout>,
    pub owner: PageKind,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum PageKind {
    Master,
    Slide,
    Notes,
}

/// The pictures written so far: the blip store entries and the `Pictures` stream.
#[derive(Default)]
pub(crate) struct Pictures {
    pub stream: Vec<u8>,
    entries: Vec<Vec<u8>>,
    by_media: HashMap<MediaId, Result<u32, &'static str>>,
}

/// Blip store entries a file can count (`recInstance` is 12 bits).
const MAX_PICTURES: usize = 0xFFF;
/// Where `cRef` sits in an `FBSE` record: its header, two types, the UID, the tag and the size.
const FBSE_CREF: usize = 8 + 2 + 16 + 2 + 4;

impl Pictures {
    /// The `BStoreContainer`, when there are pictures.
    pub fn bstore(&self) -> Option<Vec<u8>> {
        (!self.entries.is_empty()).then(|| container(rt::BSTORE, self.entries.len() as u16, &self.entries))
    }

    /// The 1-based blip store index of picture `media`, added on first use, or what keeps it out of
    /// the file.
    fn index(&mut self, p: &Presentation, media: MediaId) -> Result<u32, &'static str> {
        if let Some(i) = self.by_media.get(&media) {
            // One more use of the entry: its reference count.
            if let Ok(i) = i
                && let Some(c) = self.entries.get_mut(*i as usize - 1).and_then(|e| e.get_mut(FBSE_CREF..FBSE_CREF + 4))
            {
                let n = u32::from_le_bytes([c[0], c[1], c[2], c[3]]).saturating_add(1);
                c.copy_from_slice(&n.to_le_bytes());
            }
            return *i;
        }
        let blip = p.media(media).and_then(|m| blip(&m.data)).ok_or("pictures in a format a .ppt file can't hold (GIF, WebP, SVG)");
        let i = blip.and_then(|b| if self.entries.len() < MAX_PICTURES { Ok(b) } else { Err("pictures past the 4,095 a .ppt file can hold") });
        let i = i.map(|(bt, id, rec)| {
            let offset = self.stream.len() as u32;
            let mut fbse = vec![bt, bt];
            fbse.extend_from_slice(&id);
            fbse.extend_from_slice(&0x00FFu16.to_le_bytes()); // tag
            fbse.extend_from_slice(&le32(&[rec.len() as u32, 1, offset]));
            fbse.extend_from_slice(&[0, 0, 0, 0]); // unused, cbName, unused, unused
            self.stream.extend_from_slice(&rec);
            self.entries.push(atom_ver(2, rt::FBSE, u16::from(bt), &fbse));
            self.entries.len() as u32
        });
        self.by_media.insert(media, i);
        i
    }
}

/// A blip record for a picture file, with its `MSOBLIPTYPE` and UID: PNG, JPEG, TIFF and BMP as
/// they are, EMF and WMF deflated behind a metafile header.
fn blip(data: &[u8]) -> Option<(u8, [u8; 16], Vec<u8>)> {
    let raster = |bt: u8, kind: u16, instance: u16, tagged: &[u8]| {
        let id = uid(tagged);
        let mut b = id.to_vec();
        b.push(0xFF);
        b.extend_from_slice(tagged);
        Some((bt, id, atom(kind, instance, &b)))
    };
    if data.starts_with(b"\x89PNG") {
        return raster(6, 0xF01E, 0x6E0, data);
    }
    if data.starts_with(&[0xFF, 0xD8]) {
        return raster(5, 0xF01D, 0x46A, data);
    }
    if data.starts_with(b"II*\0") || data.starts_with(b"MM\0*") {
        return raster(17, 0xF029, 0x6E4, data);
    }
    if data.starts_with(b"BM") && data.len() > 14 {
        return raster(7, 0xF01F, 0x7A8, &data[14..]);
    }
    let emf = data.len() >= 44 && data[..4] == [1, 0, 0, 0] && &data[40..44] == b" EMF";
    let wmf = data.starts_with(&[0xD7, 0xCD, 0xC6, 0x9A]) || data.starts_with(&[1, 0, 9, 0]) || data.starts_with(&[2, 0, 9, 0]);
    if emf || wmf {
        // A placeable WMF's header carries its bounds; the blip holds the records after it.
        let (records, bounds) = if data.starts_with(&[0xD7, 0xCD, 0xC6, 0x9A]) && data.len() > 22 {
            let i = |o: usize| i32::from(i16::from_le_bytes([data[o], data[o + 1]]));
            (&data[22..], [i(6), i(8), i(10), i(12)])
        } else if emf {
            let i = |o: usize| i32::from_le_bytes([data[o], data[o + 1], data[o + 2], data[o + 3]]);
            (data, [i(8), i(12), i(16), i(20)])
        } else {
            (data, [0, 0, 1000, 1000])
        };
        let packed = miniz_oxide::deflate::compress_to_vec_zlib(records, 6);
        let id = uid(records);
        let mut b = id.to_vec();
        b.extend_from_slice(&le32(&[records.len() as u32]));
        for v in bounds {
            b.extend_from_slice(&v.to_le_bytes());
        }
        let (w, h) = (bounds[2].abs_diff(bounds[0]), bounds[3].abs_diff(bounds[1]));
        b.extend_from_slice(&le32(&[w.saturating_mul(12700), h.saturating_mul(12700), packed.len() as u32]));
        b.extend_from_slice(&[0, 0xFE]); // deflated, no filter
        b.extend_from_slice(&packed);
        return Some(if emf { (2, id, atom(0xF01A, 0x3D4, &b)) } else { (3, id, atom(0xF01B, 0x216, &b)) });
    }
    None
}

/// A picture's UID: the MD4 digest of its uncompressed data ([MS-ODRAW] `rgbUid`).
fn uid(data: &[u8]) -> [u8; 16] {
    md4::Md4::digest(data).into() // NOSONAR: MS-ODRAW spec-mandated BLIP UID (non-security format identifier)
}

/// One page's drawing being written.
pub(crate) struct Drawing<'p> {
    pub id: u32,
    /// The shape id clusters this drawing took, the last one in use.
    pub clusters: Vec<u32>,
    pub next_spid: u32,
    pub count: u32,
    page: Page<'p>,
    shapes: Vec<Vec<u8>>,
    /// Placeholders numbered so far, for their `PlaceholderAtom.position`.
    body_slots: i32,
    /// A slide's title and body text, for the slide list, their shapes pointing at it.
    outline: Vec<Outline>,
}

struct Outline {
    title: bool,
    text_type: u32,
    /// The shape's place in `shapes`.
    at: usize,
    block: Vec<u8>,
    style9: Option<Vec<u8>>,
}

/// A slide's outline text block: its type, records and numbering.
pub(crate) struct OutlineBlock {
    pub text_type: u32,
    pub block: Vec<u8>,
    pub style9: Option<Vec<u8>>,
}

/// A `ProgTags` holding PowerPoint 2000 records (`___PPT9`), as shapes and the document carry them.
pub(crate) fn ppt9_tag(records: &[Vec<u8>]) -> Vec<u8> {
    let name: Vec<u8> = "___PPT9".encode_utf16().flat_map(u16::to_le_bytes).collect();
    let tag = container(rt::PROG_BINARY_TAG, 0, &[atom(rt::CSTRING, 0, &name), atom(rt::BINARY_TAG_DATA, 0, &records.concat())]);
    container(rt::PROG_TAGS, 0, &[tag])
}

/// Outline text blocks a slide can have ([MS-PPT] `SlidePersistAtom.cTexts`).
const MAX_OUTLINE: usize = 8;

impl<'p> Drawing<'p> {
    pub fn new(w: &mut Writer, page: Page<'p>) -> Self {
        let id = w.next_drawing();
        let cluster = w.next_cluster();
        // The patriarch takes the first shape id.
        Drawing { id, clusters: vec![cluster], next_spid: cluster * 1024 + 1, count: 1, page, shapes: Vec::new(), body_slots: 0, outline: Vec::new() }
    }

    /// The next shape id, in a new cluster when this one is full.
    fn spid(&mut self, w: &mut Writer) -> u32 {
        if self.next_spid.is_multiple_of(1024) {
            let c = w.next_cluster();
            self.clusters.push(c);
            self.next_spid = c * 1024;
        }
        let s = self.next_spid;
        self.next_spid += 1;
        self.count += 1;
        s
    }

    /// Adds a shape of the page.
    pub fn shape(&mut self, w: &mut Writer, sh: &Shape) {
        if let Some(rec) = self.record(w, sh, None, 0) {
            self.shapes.push(rec);
        }
    }

    /// A notes page (or, with no text, the notes master): the slide image and the notes body.
    pub fn notes_page(&mut self, w: &mut Writer, width: f64, height: f64, notes: Option<&TextBody>) {
        let master = notes.is_none();
        let image = Xfrm::new(width * 0.15, height * 0.08, width * 0.7, height * 0.37);
        let body = Xfrm::new(width * 0.1, height * 0.5, width * 0.8, height * 0.4);
        let spid = self.spid(w);
        let mut kids = vec![fsp(RECT, spid, 0xA00), fopt(vec![Prop::new(prop::FILL_BOOLS, 0x0010_0000), Prop::new(prop::LINE_BOOLS, 0x0008_0008)])];
        kids.push(client_anchor(&image));
        kids.push(container(rt::CLIENT_DATA, 0, &[placeholder_atom(-1, if master { 0x05 } else { 0x0B })]));
        self.shapes.push(container(rt::SP_CONTAINER, 0, &kids));
        let spid = self.spid(w);
        let mut kids = vec![fsp(RECT, spid, 0xA00), fopt(vec![Prop::new(prop::FILL_BOOLS, 0x0010_0000), Prop::new(prop::LINE_BOOLS, 0x0008_0000)])];
        kids.push(client_anchor(&body));
        kids.push(container(rt::CLIENT_DATA, 0, &[placeholder_atom(1, if master { 0x06 } else { 0x0C })]));
        let text = notes.cloned().unwrap_or_default();
        let scheme = self.page.scheme.clone();
        let fonts = self.page.master.theme.fonts.clone();
        let mut cx = TextCtx { fonts: &mut w.fonts, scheme: &scheme, theme: &fonts, lost: vec![] };
        let base = |_: u8| LevelStyle { run: RunProps { size: Some(12.0), ..Default::default() }, para: ParaProps::default() };
        let block = text::text_block(&text, ty::NOTES, &base, &mut cx);
        for l in std::mem::take(&mut cx.lost) {
            w.lose(l);
        }
        if let Some(s) = block.style9
            && let Some(cd) = kids.pop()
        {
            // The placeholder's client data, with the notes' numbering.
            let body = cd.get(8..).unwrap_or_default().to_vec();
            kids.push(container(rt::CLIENT_DATA, 0, &[body, ppt9_tag(&[atom(rt::STYLE_TEXT_PROP9, 0, &s)])]));
        }
        kids.push(container(rt::CLIENT_TEXTBOX, 0, &block.records));
        self.shapes.push(container(rt::SP_CONTAINER, 0, &kids));
    }

    /// The slide's outline text blocks, titles first as the layout's placeholder list has them,
    /// each numbered by its place; past [`MAX_OUTLINE`] the text goes back in its shape.
    pub fn take_outline(&mut self, w: &mut Writer) -> Vec<OutlineBlock> {
        let mut blocks = std::mem::take(&mut self.outline);
        blocks.sort_by_key(|b| !b.title);
        let mut out = vec![];
        for (i, Outline { at, mut block, style9, text_type, .. }) in blocks.into_iter().enumerate() {
            let Some(rec) = self.shapes.get_mut(at) else { continue };
            // The shape ends with its ClientTextbox holding the 4-byte OutlineTextRefAtom.
            let tail = rec.len().saturating_sub(20);
            if i < MAX_OUTLINE {
                rec[tail + 16..].copy_from_slice(&(i as u32).to_le_bytes());
                if let Some(h) = block.get_mut(..2) {
                    h.copy_from_slice(&((i as u16) << 4).to_le_bytes());
                }
                out.push(OutlineBlock { text_type, block, style9 });
            } else {
                // Kept in the shape, without its numbering: the client data is written already.
                if style9.is_some() {
                    w.lose("numbering in more than eight title and body placeholders on a slide (written as bullets)");
                }
                rec.truncate(tail);
                rec.extend(container(rt::CLIENT_TEXTBOX, 0, &[block]));
                let len = (rec.len() - 8) as u32;
                rec[4..8].copy_from_slice(&len.to_le_bytes());
            }
        }
        out
    }

    /// The `DrawingContainer`: the patriarch group with the shapes, then the background shape.
    pub fn finish(mut self, w: &mut Writer, background: Option<&Background>) -> Vec<u8> {
        let patriarch_id = self.clusters[0] * 1024;
        let patriarch = container(rt::SP_CONTAINER, 0, &[atom_ver(1, rt::FSPGR, 0, &[0u8; 16]), fsp(0, patriarch_id, 0x5)]);
        let mut group = vec![patriarch];
        group.append(&mut self.shapes);
        let bg_spid = self.spid(w);
        let bg_props = match background {
            Some(Background::Fill { fill }) => self.fill_props(w, Some(fill), true),
            Some(Background::Ref { color, .. }) => {
                vec![Prop::new(prop::FILL_COLOR, colorref(color.resolve(&self.page.scheme, None))), Prop::new(prop::FILL_BOOLS, 0x0010_0010)]
            }
            _ => vec![
                Prop::new(prop::FILL_COLOR, colorref(self.page.scheme.get(craft_pptx::SchemeSlot::Lt1))),
                Prop::new(prop::FILL_BOOLS, 0x0010_0010),
            ],
        };
        let mut props = bg_props;
        props.push(Prop::new(prop::LINE_BOOLS, 0x0008_0000));
        let bg = container(rt::SP_CONTAINER, 0, &[fsp(RECT, bg_spid, 0xC00), fopt(props)]);
        w.drawing_done(&self);
        let fdg = atom(FDG, self.id as u16, &le32(&[self.count, self.next_spid - 1]));
        container(rt::DRAWING, 0, &[container(rt::DG_CONTAINER, 0, &[fdg, container(rt::SPGR_CONTAINER, 0, &group), bg])])
    }

    /// A shape's record: an `SpContainer`, or an `SpgrContainer` for a group. `child` is the group
    /// it sits in (its child space is the anchor's space).
    fn record(&mut self, w: &mut Writer, sh: &Shape, child: Option<()>, depth: usize) -> Option<Vec<u8>> {
        let in_group = child.is_some();
        let Some(x) = self.xfrm_of(sh) else {
            w.lose("shapes with no position");
            return None;
        };
        // InteractiveInfo atoms aren't written yet (text links are named where the text is written).
        if sh.click.is_some() || sh.hover.is_some() {
            w.lose("links and click actions");
        }
        match &sh.kind {
            ShapeKind::Group { children, child: space } => {
                if depth >= MAX_GROUP_DEPTH {
                    w.lose("groups nested more than 32 deep");
                    return None;
                }
                let spid = self.spid(w);
                let mut flags = 0x201 | flips(&x);
                if in_group {
                    flags |= 0x2;
                }
                let rect = [space.x, space.y, space.x + space.w, space.y + space.h].map(|v| (v * MU).round().clamp(-1e9, 1e9) as i32);
                let mut head = vec![atom_ver(1, rt::FSPGR, 0, &rect.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>()), fsp(0, spid, flags)];
                let mut props = vec![];
                rotation_prop(&mut props, &x);
                name_props(&mut props, sh);
                if sh.hidden {
                    props.push(Prop::new(prop::GROUP_BOOLS, 0x0002_0002));
                }
                if !props.is_empty() {
                    head.push(fopt(props));
                }
                head.push(anchor(&x, in_group));
                let mut parts = vec![container(rt::SP_CONTAINER, 0, &head)];
                for c in children {
                    if let Some(r) = self.record(w, c, Some(()), depth + 1) {
                        parts.push(r);
                    }
                }
                Some(container(rt::SPGR_CONTAINER, 0, &parts))
            }
            ShapeKind::Table(t) => self.table(w, sh, t, &x, in_group),
            _ => self.leaf(w, sh, &x, in_group),
        }
    }

    /// A table: a group marked as one, holding a rectangle per cell and the border lines, with
    /// the rows' heights ([`crate::table`]).
    fn table(&mut self, w: &mut Writer, sh: &Shape, t: &craft_pptx::Table, x: &Xfrm, in_group: bool) -> Option<Vec<u8>> {
        let flat = Xfrm { rot: 0.0, flip_h: false, flip_v: false, ..*x };
        // Hand-built tables may have short rows; the writer needs a full grid.
        let mut t = t.clone();
        t.normalize();
        let (shapes, heights) = crate::table::to_shapes(&t, &flat);
        let spid = self.spid(w);
        let mut flags = 0x201;
        if in_group {
            flags |= 0x2;
        }
        // The group's child space is its own box, in master units, so cells keep slide positions.
        let rect = [flat.x, flat.y, flat.x + flat.w, flat.y + flat.h].map(|v| (v * MU).round().clamp(-1e9, 1e9) as i32);
        let mut head = vec![atom_ver(1, rt::FSPGR, 0, &rect.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>()), fsp(0, spid, flags)];
        let mut props = vec![];
        name_props(&mut props, sh);
        if sh.hidden {
            props.push(Prop::new(prop::GROUP_BOOLS, 0x0002_0002));
        }
        if !props.is_empty() {
            head.push(fopt(props));
        }
        let mut rows = Vec::with_capacity(6 + heights.len() * 4);
        let n = heights.len().min(0xFFFF) as u16;
        for v in [n, n, 4] {
            rows.extend_from_slice(&v.to_le_bytes());
        }
        // Heights from rounded row lines, so they add up to the cells' own edges.
        let mut y = flat.y;
        for h in heights.iter().take(usize::from(n)) {
            let next = y + h.max(0.0);
            let mu = ((next * MU).round() - (y * MU).round()).clamp(0.0, 1e9) as i32;
            rows.extend_from_slice(&mu.to_le_bytes());
            y = next;
        }
        let tertiary = vec![
            Prop::new(crate::table::TABLE_PROPERTIES, crate::table::IS_TABLE),
            Prop { id: 0x8000 | crate::table::TABLE_ROW_PROPERTIES, op: rows.len() as u32, complex: rows },
        ];
        head.push(fopt_as(rt::TERTIARY_FOPT, tertiary));
        head.push(anchor(&flat, in_group));
        let mut parts = vec![container(rt::SP_CONTAINER, 0, &head)];
        for c in &shapes {
            let cx = c.xfrm?;
            if let Some(r) = self.leaf(w, c, &cx, true) {
                parts.push(r);
            }
        }
        if x.rot.abs() > f64::EPSILON || x.flip_h || x.flip_v {
            w.lose("turned or flipped tables (written upright)");
        }
        // Cells keep only their own look; the caller bakes a style in beforehand.
        if crate::table::hidden_columns(&t) {
            w.lose("table columns every row merges across (written joined)");
        }
        if !t.style.is_empty() && t.style != "none" {
            w.lose("table styles (cells keep their own fill and borders)");
        }
        Some(container(rt::SPGR_CONTAINER, 0, &parts))
    }

    /// Where a shape sits: its own box, else (for a placeholder) its layout's or master's.
    fn xfrm_of(&self, sh: &Shape) -> Option<Xfrm> {
        if let Some(x) = sh.xfrm {
            return Some(x);
        }
        let (lp, mp) = self.parents(sh);
        lp.and_then(|s| s.xfrm).or_else(|| mp.and_then(|s| s.xfrm))
    }

    fn parents(&self, sh: &Shape) -> (Option<&'p Shape>, Option<&'p Shape>) {
        match self.page.owner {
            PageKind::Slide => parents(self.page.master, self.page.layout, Owner::Slide, sh),
            _ => (None, None),
        }
    }

    fn leaf(&mut self, w: &mut Writer, sh: &Shape, x: &Xfrm, in_group: bool) -> Option<Vec<u8>> {
        let mut picture = None;
        match &sh.kind {
            ShapeKind::Picture { fill } => picture = Some((fill.media, fill.crop)),
            ShapeKind::Opaque { preview: Some(m), .. } => {
                w.lose("embedded objects (kept as their picture)");
                picture = Some((*m, [0.0; 4]));
            }
            ShapeKind::Model3d { poster: Some(m), .. } => {
                w.lose("3-D models (kept as their picture)");
                picture = Some((*m, [0.0; 4]));
            }
            ShapeKind::Opaque { .. } => w.lose("embedded objects without a picture"),
            ShapeKind::Model3d { .. } => w.lose("3-D models"),
            ShapeKind::Chart(_) => {
                w.lose("charts");
                return None;
            }
            ShapeKind::Media(_) => {
                w.lose("audio and video");
                return None;
            }
            ShapeKind::Ink { .. } => {
                w.lose("ink drawings");
                return None;
            }
            _ => {}
        }
        let is_master = self.page.owner == PageKind::Master;
        let ph = sh.ph.as_ref().filter(|_| self.page.owner != PageKind::Notes);
        let shape_type = if picture.is_some() {
            PICTURE_FRAME
        } else if sh.text_box && ph.is_none() {
            if matches!(&sh.geom, Geom::Preset { name, .. } if name != "rect" && preset_type(name).is_none()) {
                w.lose("shapes with no PowerPoint 97 form (written as rectangles)");
            }
            TEXT_BOX
        } else {
            match &sh.geom {
                Geom::Preset { name, .. } => preset_type(name).unwrap_or_else(|| {
                    w.lose("shapes with no PowerPoint 97 form (written as rectangles)");
                    RECT
                }),
                Geom::Custom { .. } => {
                    w.lose("freeform shapes (written as their bounding box)");
                    RECT
                }
            }
        };
        let spid = self.spid(w);
        let mut flags = 0xA00 | flips(x);
        if in_group {
            flags |= 0x2;
        }
        let mut props = vec![];
        rotation_prop(&mut props, x);
        // A rounded rectangle's corner; other presets' adjustments have no mapping here yet.
        if let Geom::Preset { name, adj } = &sh.geom
            && shape_type != PICTURE_FRAME
            && shape_type != TEXT_BOX
        {
            match adj.first() {
                Some(a) if name == "roundRect" => {
                    props.push(Prop::new(prop::ADJUST_VALUE, (a / 100_000.0 * 21600.0).round().clamp(0.0, 10800.0) as u32))
                }
                Some(_) => w.lose("shape adjustments other than a rounded rectangle's corner (written at their defaults)"),
                None => {}
            }
        }
        let (lp, mp) = self.parents(sh);
        if let Some((media, crop)) = picture {
            picture_props(&mut props, w, media, crop);
        }
        // Fill and line: the shape's own, its placeholder parents', then its style's.
        // A style's fill and line are the theme's, in the style's colour.
        let theme = &self.page.master.theme.format;
        let style = sh.style.as_ref().filter(|_| picture.is_none() && ph.is_none() && !sh.text_box);
        let fill = sh.fill.as_ref().or(lp.and_then(|s| s.fill.as_ref())).or(mp.and_then(|s| s.fill.as_ref())).cloned().or_else(|| {
            style.filter(|s| s.fill_ref.0 > 0).map(|s| {
                let f = theme.fills.get(s.fill_ref.0 as usize - 1).cloned().unwrap_or_else(|| Fill::solid(ColorRef::scheme(SchemeSlot::PhClr)));
                with_ph(&f, &s.fill_ref.1)
            })
        });
        props.extend(self.fill_props(w, fill.as_ref(), false));
        let style_line = style.filter(|s| s.line_ref.0 > 0).map(|s| {
            let mut l = theme.lines.get(s.line_ref.0 as usize - 1).cloned().unwrap_or_else(|| Line::solid(ColorRef::scheme(SchemeSlot::PhClr), 0.75));
            l.fill = l.fill.as_ref().map(|f| with_ph(f, &s.line_ref.1));
            l
        });
        // Each line field from the nearest place that sets it.
        let mut line: Option<Line> = None;
        for l in [sh.line.as_ref(), lp.and_then(|s| s.line.as_ref()), mp.and_then(|s| s.line.as_ref()), style_line.as_ref()].into_iter().flatten() {
            match &mut line {
                Some(have) => have.inherit(l),
                None => line = Some(l.clone()),
            }
        }
        props.extend(self.line_props(line.as_ref()));
        shadow_props(&mut props, sh, &self.page.scheme);
        // An empty placeholder still has its text box, so it shows its prompt.
        let empty = TextBody::default();
        let text = sh.text.as_ref().or(ph.map(|_| &empty));
        if let Some(t) = text {
            let (ib, mb) = (lp.and_then(|s| s.text.as_ref()), mp.and_then(|s| s.text.as_ref()));
            body_props(&mut props, &t.body, ib.map(|t| &t.body), mb.map(|t| &t.body));
        }
        name_props(&mut props, sh);
        if sh.hidden {
            props.push(Prop::new(prop::GROUP_BOOLS, 0x0002_0002));
        }
        let mut kids = vec![fsp(shape_type, spid, flags), fopt(props), anchor(x, in_group)];
        // The client data's records, and the text box.
        let mut client = vec![];
        let mut textbox = None;
        if let Some(ph) = ph {
            let kind = if is_master { master_ph_kind(ph.kind) } else { slide_ph_kind(ph.kind) };
            if let Some(kind) = kind {
                let position = match ph.kind {
                    PhType::Title | PhType::CtrTitle => 0,
                    PhType::Date | PhType::Footer | PhType::SlideNum | PhType::Header => -1,
                    _ => {
                        self.body_slots += 1;
                        self.body_slots
                    }
                };
                client.push(placeholder_atom(position, kind));
            }
        }
        if let Some(t) = text {
            let text_type = match ph.map(|p| p.kind) {
                Some(PhType::Title) => ty::TITLE,
                Some(PhType::CtrTitle) => ty::CENTER_TITLE,
                Some(PhType::SubTitle) => ty::CENTER_BODY,
                Some(PhType::Body | PhType::Obj) => ty::BODY,
                _ => ty::OTHER,
            };
            let page = &self.page;
            let master = page.master;
            let p = w.p;
            let group = match sh.ph_type() {
                Some(PhType::Title | PhType::CtrTitle) => &master.title_style,
                Some(PhType::Date | PhType::Footer | PhType::SlideNum | PhType::Header) => &master.other_style,
                Some(_) => &master.body_style,
                None => &p.default_text_style,
            };
            let font_ref = sh.style.as_ref().or(lp.and_then(|s| s.style.as_ref())).map(|st| RunProps {
                font: match st.font_ref.0.as_str() {
                    "major" => Some("+mj-lt".into()),
                    "minor" => Some("+mn-lt".into()),
                    _ => None,
                },
                fill: st.font_ref.1.clone().map(Fill::solid),
                ..Default::default()
            });
            let inherited = |level: u8| {
                let mut out = LevelStyle::default();
                let add = |out: &mut LevelStyle, l: Option<&LevelStyle>| {
                    if let Some(l) = l {
                        out.para.inherit(&l.para);
                        out.run.inherit(&l.run);
                    }
                };
                for s in [lp, mp].into_iter().flatten() {
                    add(&mut out, s.text.as_ref().and_then(|t| t.list_style.level(level)));
                }
                if let Some(r) = &font_ref {
                    out.run.inherit(r);
                }
                add(&mut out, group.level(level));
                add(&mut out, p.default_text_style.level(level));
                out.run.inherit(&RunProps {
                    size: Some(18.0),
                    font: Some("+mn-lt".into()),
                    bold: Some(false),
                    italic: Some(false),
                    ..Default::default()
                });
                out
            };
            let scheme = page.scheme.clone();
            let mut cx = TextCtx { fonts: &mut w.fonts, scheme: &scheme, theme: &master.theme.fonts, lost: vec![] };
            let text::Block { records: block, style9 } = text::text_block(t, text_type, &inherited, &mut cx);
            for l in std::mem::take(&mut cx.lost) {
                w.lose(l);
            }
            // A slide's title and body text lives in the slide list, as PowerPoint's outline reads it.
            let outline =
                self.page.owner == PageKind::Slide && !in_group && matches!(text_type, ty::TITLE | ty::BODY | ty::CENTER_BODY | ty::CENTER_TITLE);
            if outline {
                // The index is set by `take_outline`, once the slide's blocks are in order.
                let title = matches!(text_type, ty::TITLE | ty::CENTER_TITLE);
                self.outline.push(Outline { title, text_type, at: self.shapes.len(), block: block.concat(), style9 });
                textbox = Some(container(rt::CLIENT_TEXTBOX, 0, &[atom(rt::OUTLINE_TEXT_REF, 0, &0u32.to_le_bytes())]));
            } else {
                client.extend(style9.map(|s| ppt9_tag(&[atom(rt::STYLE_TEXT_PROP9, 0, &s)])));
                textbox = Some(container(rt::CLIENT_TEXTBOX, 0, &block));
            }
        }
        if !client.is_empty() {
            kids.push(container(rt::CLIENT_DATA, 0, &client));
        }
        kids.extend(textbox);
        Some(container(rt::SP_CONTAINER, 0, &kids))
    }

    fn fill_props(&mut self, w: &mut Writer, fill: Option<&Fill>, background: bool) -> Vec<Prop> {
        let scheme = &self.page.scheme;
        let on = Prop::new(prop::FILL_BOOLS, 0x0010_0010);
        let opacity = |c: &craft_pptx::ColorRef| {
            let a = c.alpha();
            (a < 1.0).then(|| Prop::new(prop::FILL_OPACITY, (a * 65536.0).round() as u32))
        };
        match fill {
            None | Some(Fill::None | Fill::Group) => {
                if background {
                    vec![Prop::new(prop::FILL_COLOR, colorref(scheme.get(craft_pptx::SchemeSlot::Lt1))), on]
                } else {
                    vec![Prop::new(prop::FILL_BOOLS, 0x0010_0000)]
                }
            }
            Some(Fill::Solid { color }) => {
                let mut v = vec![Prop::new(prop::FILL_TYPE, 0), Prop::new(prop::FILL_COLOR, colorref(color.resolve(scheme, None)))];
                v.extend(opacity(color));
                v.push(on);
                v
            }
            Some(Fill::Pattern(pt)) => {
                w.lose("pattern fills (written as their foreground colour)");
                vec![Prop::new(prop::FILL_COLOR, colorref(pt.fg.resolve(scheme, None))), on]
            }
            Some(Fill::Background) => vec![Prop::new(prop::FILL_TYPE, 9), on],
            Some(Fill::Picture(pf)) => match w.pictures.index(w.p, pf.media) {
                Ok(i) => {
                    let tiled = matches!(pf.mode, PictureMode::Tile { .. });
                    vec![Prop::new(prop::FILL_TYPE, if tiled { 2 } else { 3 }), Prop::new(0x4000 | prop::FILL_BLIP, i), on]
                }
                Err(why) => {
                    w.lose(why);
                    vec![Prop::new(prop::FILL_BOOLS, 0x0010_0000)]
                }
            },
            Some(Fill::Gradient(g)) => {
                let stops = g.sorted_stops();
                let (Some(first), Some(last)) = (stops.first(), stops.last()) else { return vec![Prop::new(prop::FILL_BOOLS, 0x0010_0000)] };
                // Two colours run from the back colour to the fill colour (focus 0); three with
                // matching ends put the back colour at the middle stop's place; more go in the
                // shade colours, from the fill colour (0) to the back colour (1).
                let (fg, bg, focus, shades) = match stops.as_slice() {
                    [a, m, b] if a.color == b.color => (&a.color, &m.color, -((m.pos.clamp(0.0, 1.0) * 100.0).round() as i32), None),
                    [_, _] => (&last.color, &first.color, 0, None),
                    _ => (&last.color, &first.color, 0, Some(&stops)),
                };
                let mut v = vec![];
                if let Some(stops) = shades {
                    let mut b = [stops.len() as u16, stops.len() as u16, 8].iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>();
                    for s in stops.iter().rev() {
                        b.extend_from_slice(&le32(&[
                            colorref(s.color.resolve(scheme, None)),
                            ((1.0 - s.pos.clamp(0.0, 1.0)) * 65536.0).round() as u32,
                        ]));
                    }
                    v.push(Prop { id: 0x8000 | prop::FILL_SHADE_COLORS, op: b.len() as u32, complex: b });
                    // The shade type PowerPoint writes with them.
                    v.push(Prop::new(prop::FILL_SHADE_TYPE, 0x4000_0003));
                }
                let kind = match &g.shape {
                    Some(GradientShape::Path { path, .. }) => {
                        if path == "rect" {
                            5
                        } else {
                            6
                        }
                    }
                    Some(GradientShape::Linear { angle, .. }) => {
                        let a = if (angle - 90.0).abs() < 1e-6 { 0.0 } else { (270.0 - angle).rem_euclid(360.0) - 360.0 };
                        v.push(Prop::new(prop::FILL_ANGLE, ((a * 65536.0).round() as i32) as u32));
                        7
                    }
                    None => 7,
                };
                v.push(Prop::new(prop::FILL_TYPE, kind));
                v.push(Prop::new(prop::FILL_COLOR, colorref(fg.resolve(scheme, None))));
                v.extend(opacity(fg));
                v.push(Prop::new(prop::FILL_BACK_COLOR, colorref(bg.resolve(scheme, None))));
                let a = bg.alpha();
                if a < 1.0 {
                    v.push(Prop::new(prop::FILL_BACK_OPACITY, (a * 65536.0).round() as u32));
                }
                v.push(Prop::new(prop::FILL_FOCUS, focus as u32));
                v.push(on);
                v
            }
        }
    }

    fn line_props(&self, line: Option<&Line>) -> Vec<Prop> {
        let off = vec![Prop::new(prop::LINE_BOOLS, 0x0008_0000)];
        let Some(l) = line else { return off };
        let color = match l.fill.as_ref() {
            None | Some(Fill::None) => return off,
            Some(f) => text::fill_rgb(f, &self.page.scheme).unwrap_or(craft_pptx::Rgba::BLACK),
        };
        let mut v = vec![Prop::new(prop::LINE_COLOR, colorref(color))];
        if let Some(Fill::Solid { color: c }) = &l.fill
            && c.alpha() < 1.0
        {
            v.push(Prop::new(prop::LINE_OPACITY, (c.alpha() * 65536.0).round() as u32));
        }
        v.push(Prop::new(prop::LINE_WIDTH, (l.width.unwrap_or(0.75).max(0.0) * EMU).round() as u32));
        if let Some(c) = l.compound {
            let s = match c {
                Compound::Double => 1,
                Compound::ThickThin => 2,
                Compound::ThinThick => 3,
                Compound::Triple => 4,
                _ => 0,
            };
            v.push(Prop::new(prop::LINE_STYLE, s));
        }
        if let Some(Dash::Preset { name }) = &l.dash {
            let d = match name.as_str() {
                "sysDash" => 1,
                "sysDot" => 2,
                "sysDashDot" => 3,
                "sysDashDotDot" => 4,
                "dot" => 5,
                "dash" => 6,
                "lgDash" => 7,
                "dashDot" => 8,
                "lgDashDot" => 9,
                "lgDashDotDot" => 10,
                _ => 0,
            };
            if d != 0 {
                v.push(Prop::new(prop::LINE_DASHING, d));
            }
        }
        for (end, kind, wid, len) in [
            (&l.head, prop::LINE_START_ARROW, prop::LINE_START_ARROW_WIDTH, prop::LINE_START_ARROW_LENGTH),
            (&l.tail, prop::LINE_END_ARROW, prop::LINE_END_ARROW_WIDTH, prop::LINE_END_ARROW_LENGTH),
        ] {
            let Some(e) = end else { continue };
            let k = match e.kind.as_str() {
                "triangle" => 1,
                "stealth" => 2,
                "diamond" => 3,
                "oval" => 4,
                "arrow" => 5,
                _ => continue,
            };
            let size = |s: &str| match s {
                "sm" => 0,
                "lg" => 2,
                _ => 1,
            };
            v.push(Prop::new(kind, k));
            v.push(Prop::new(wid, size(&e.w)));
            v.push(Prop::new(len, size(&e.len)));
        }
        if let Some(j) = l.join {
            v.push(Prop::new(
                prop::LINE_JOIN,
                match j {
                    LineJoin::Bevel => 0,
                    LineJoin::Miter => 1,
                    _ => 2,
                },
            ));
        }
        if let Some(c) = l.cap {
            v.push(Prop::new(
                prop::LINE_CAP,
                match c {
                    LineCap::Round => 0,
                    LineCap::Square => 1,
                    _ => 2,
                },
            ));
        }
        v.push(Prop::new(prop::LINE_BOOLS, 0x0008_0008));
        v
    }
}

/// The OfficeArt shape type of a preset geometry.
pub(super) fn preset_type(name: &str) -> Option<u16> {
    (0..=202u16).find(|&t| crate::geom::preset_name(t) == Some(name))
}

fn flips(x: &Xfrm) -> u32 {
    (if x.flip_h { 0x40 } else { 0 }) | (if x.flip_v { 0x80 } else { 0 })
}

/// A box as the file stores it: a shape turned by 45 to 135 or 225 to 315 degrees keeps the box
/// of its turned outline.
fn stored_box(x: &Xfrm) -> [f64; 4] {
    let rot = x.rot.rem_euclid(360.0);
    let (mut w, mut h) = (x.w, x.h);
    if (45.0..135.0).contains(&rot) || (225.0..315.0).contains(&rot) {
        std::mem::swap(&mut w, &mut h);
    }
    let (cx, cy) = (x.x + x.w / 2.0, x.y + x.h / 2.0);
    [cx - w / 2.0, cy - h / 2.0, cx + w / 2.0, cy + h / 2.0]
}

fn anchor(x: &Xfrm, in_group: bool) -> Vec<u8> {
    if in_group {
        let [l, t, r, b] = stored_box(x).map(|v| (v * MU).round().clamp(-1e9, 1e9) as i32);
        atom(rt::CHILD_ANCHOR, 0, &[l, t, r, b].iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>())
    } else {
        client_anchor(x)
    }
}

/// A `ClientAnchor` in master units: top, left, right, bottom, in 16 bits when they fit.
fn client_anchor(x: &Xfrm) -> Vec<u8> {
    let [l, t, r, b] = stored_box(x).map(|v| (v * MU).round().clamp(-1e9, 1e9) as i32);
    let small: Option<Vec<u8>> =
        [t, l, r, b].iter().map(|v| i16::try_from(*v).ok().map(i16::to_le_bytes)).collect::<Option<Vec<_>>>().map(|v| v.concat());
    let body = small.unwrap_or_else(|| [t, l, r, b].iter().flat_map(|v| v.to_le_bytes()).collect());
    atom(rt::CLIENT_ANCHOR, 0, &body)
}

fn fsp(shape_type: u16, spid: u32, flags: u32) -> Vec<u8> {
    atom_ver(2, rt::FSP, shape_type, &le32(&[spid, flags]))
}

fn placeholder_atom(position: i32, kind: u8) -> Vec<u8> {
    let mut b = position.to_le_bytes().to_vec();
    b.extend_from_slice(&[kind, 0, 0, 0]);
    atom(rt::PLACEHOLDER_ATOM, 0, &b)
}

fn name_props(props: &mut Vec<Prop>, sh: &Shape) {
    for (id, s) in [(prop::NAME, &sh.name), (prop::DESCRIPTION, &sh.descr)] {
        if !s.is_empty() {
            let mut b: Vec<u8> = s.encode_utf16().take(1024).flat_map(u16::to_le_bytes).collect();
            b.extend_from_slice(&[0, 0]);
            props.push(Prop { id: 0x8000 | id, op: b.len() as u32, complex: b });
        }
    }
}

fn slide_ph_kind(k: PhType) -> Option<u8> {
    Some(match k {
        PhType::Title => 0x0D,
        PhType::CtrTitle => 0x0F,
        PhType::SubTitle => 0x10,
        PhType::Body => 0x0E,
        PhType::Date => 0x07,
        PhType::SlideNum => 0x08,
        PhType::Footer => 0x09,
        PhType::Header => 0x0A,
        PhType::Obj => 0x13,
        PhType::Chart => 0x14,
        PhType::Table => 0x15,
        PhType::ClipArt => 0x16,
        PhType::Diagram => 0x17,
        PhType::Media => 0x18,
        PhType::Picture => 0x1A,
        _ => return None,
    })
}

fn master_ph_kind(k: PhType) -> Option<u8> {
    Some(match k {
        PhType::Title => 0x01,
        PhType::CtrTitle => 0x03,
        PhType::SubTitle => 0x04,
        PhType::Body | PhType::Obj => 0x02,
        PhType::Date => 0x07,
        PhType::SlideNum => 0x08,
        PhType::Footer => 0x09,
        PhType::Header => 0x0A,
        _ => return None,
    })
}

/// An OfficeArt `COLORREF`: red, green, blue, flags.
pub(crate) fn colorref(c: craft_pptx::Rgba) -> u32 {
    u32::from(c.r) | (u32::from(c.g) << 8) | (u32::from(c.b) << 16)
}

pub(crate) struct Prop {
    id: u16,
    op: u32,
    complex: Vec<u8>,
}

impl Prop {
    fn new(id: u16, op: u32) -> Self {
        Prop { id, op, complex: Vec::new() }
    }
}

/// An `FOPT` with the properties sorted by id, complex data after the table in the same order.
fn fopt(props: Vec<Prop>) -> Vec<u8> {
    fopt_as(rt::FOPT, props)
}

/// [`fopt`] as another property table record (the tertiary one).
fn fopt_as(kind: u16, mut props: Vec<Prop>) -> Vec<u8> {
    props.sort_by_key(|p| p.id & 0x3FFF);
    props.dedup_by_key(|p| p.id & 0x3FFF);
    let mut b = Vec::with_capacity(props.len() * 6);
    for p in &props {
        b.extend_from_slice(&p.id.to_le_bytes());
        b.extend_from_slice(&p.op.to_le_bytes());
    }
    for p in &props {
        b.extend_from_slice(&p.complex);
    }
    atom_ver(3, kind, props.len().min(0xFFF) as u16, &b)
}

/// A picture's index in the file's picture store and its crop.
fn picture_props(props: &mut Vec<Prop>, w: &mut Writer, media: MediaId, crop: [f64; 4]) {
    match w.pictures.index(w.p, media) {
        Ok(i) => props.push(Prop::new(0x4000 | prop::PIB, i)),
        Err(why) => w.lose(why),
    }
    for (id, c) in [(prop::CROP_LEFT, crop[0]), (prop::CROP_TOP, crop[1]), (prop::CROP_RIGHT, crop[2]), (prop::CROP_BOTTOM, crop[3])] {
        if c.abs() > 1e-6 {
            props.push(Prop::new(id, ((c.clamp(-1.0, 1.0) * 65536.0).round() as i32) as u32));
        }
    }
}

/// A shape's outer shadow.
fn shadow_props(props: &mut Vec<Prop>, sh: &Shape, scheme: &ColorScheme) {
    if let Some(sd) = sh.effects.as_ref().and_then(|e| e.outer_shadow.as_ref()) {
        let (dx, dy) = (sd.dist * sd.dir.to_radians().cos(), sd.dist * sd.dir.to_radians().sin());
        props.push(Prop::new(prop::SHADOW_COLOR, colorref(sd.color.resolve(scheme, None))));
        if sd.color.alpha() < 1.0 {
            props.push(Prop::new(prop::SHADOW_OPACITY, (sd.color.alpha() * 65536.0).round() as u32));
        }
        props.push(Prop::new(prop::SHADOW_OFFSET_X, ((dx * EMU).round() as i32) as u32));
        props.push(Prop::new(prop::SHADOW_OFFSET_Y, ((dy * EMU).round() as i32) as u32));
        props.push(Prop::new(prop::SHADOW_BOOLS, 0x0002_0002));
    }
}

/// A text box's insets, wrapping and anchoring: its own, else its layout's, else its master's.
fn body_props(
    props: &mut Vec<Prop>,
    b: &craft_pptx::text::BodyProps,
    ib: Option<&craft_pptx::text::BodyProps>,
    mb: Option<&craft_pptx::text::BodyProps>,
) {
    let pick = |f: fn(&craft_pptx::text::BodyProps) -> Option<f64>| f(b).or(ib.and_then(f)).or(mb.and_then(f));
    for (id, v) in [
        (prop::TEXT_LEFT, pick(|b| b.inset_l)),
        (prop::TEXT_TOP, pick(|b| b.inset_t)),
        (prop::TEXT_RIGHT, pick(|b| b.inset_r)),
        (prop::TEXT_BOTTOM, pick(|b| b.inset_b)),
    ] {
        if let Some(v) = v {
            props.push(Prop::new(id, (v.max(0.0) * EMU).round() as u32));
        }
    }
    if b.wrap.or(ib.and_then(|b| b.wrap)).or(mb.and_then(|b| b.wrap)) == Some(false) {
        props.push(Prop::new(prop::WRAP_TEXT, 2));
    }
    let anchor = b.anchor.or(ib.and_then(|b| b.anchor)).or(mb.and_then(|b| b.anchor));
    let centred = b.anchor_ctr.or(ib.and_then(|b| b.anchor_ctr)).or(mb.and_then(|b| b.anchor_ctr)).unwrap_or(false);
    let a = match anchor {
        Some(TextAnchor::Middle) => 1,
        Some(TextAnchor::Bottom) => 2,
        _ => 0,
    } + if centred { 3 } else { 0 };
    if a != 0 {
        props.push(Prop::new(prop::ANCHOR_TEXT, a));
    }
}

fn rotation_prop(props: &mut Vec<Prop>, x: &Xfrm) {
    if x.rot.abs() > f64::EPSILON {
        props.push(Prop::new(prop::ROTATION, ((x.rot * 65536.0).round() as i64 as i32) as u32));
    }
}

/// `f` with the style matrix colour (`phClr`) replaced by `ph`.
fn with_ph(f: &Fill, ph: &ColorRef) -> Fill {
    let c = |c: &ColorRef| match c.base {
        ColorBase::Scheme { slot: SchemeSlot::PhClr } => ColorRef { mods: ph.mods.iter().chain(&c.mods).cloned().collect(), ..ph.clone() },
        _ => c.clone(),
    };
    match f {
        Fill::Solid { color } => Fill::Solid { color: c(color) },
        Fill::Gradient(g) => {
            let mut g = g.clone();
            for s in &mut g.stops {
                s.color = c(&s.color);
            }
            Fill::Gradient(g)
        }
        Fill::Pattern(p) => {
            let mut p = p.clone();
            (p.fg, p.bg) = (c(&p.fg), c(&p.bg));
            Fill::Pattern(p)
        }
        other => other.clone(),
    }
}
