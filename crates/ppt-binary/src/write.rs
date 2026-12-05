//! Writing a [`craft_pptx::Presentation`] as a PowerPoint 97-2003 file, from [MS-PPT] (the
//! presentation records), [MS-ODRAW] (shapes and pictures) and [MS-CFB] (through `craft-cfb`).
//!
//! One edit, written whole: the Current User stream points at a single UserEditAtom whose persist
//! directory lists the document, the masters, the slides, the notes pages and the notes master.
//! What the format or this writer can't hold is left out and named by [`export_report`].

mod draw;
mod text;

use std::collections::HashMap;

use craft_pptx::{LayoutType, Master, Presentation, Rgba, SchemeSlot, Slide, TextBody};

use crate::doc::rt;
use draw::{Drawing, Page, PageKind, Pictures};
use text::{Fonts, TextCtx};

/// Master units per point: [MS-PPT] coordinates are 576 to the inch.
pub(crate) const MU: f64 = 8.0;
/// The first slide id; masters take ids from `0x8000_0000` up.
const FIRST_SLIDE_ID: u32 = 256;
const MASTER_ID_BASE: u32 = 0x8000_0000;

#[derive(Debug, thiserror::Error)]
pub enum WriteError {
    #[error("the presentation has no master")]
    NoMaster,
    #[error("the presentation is too large for a .ppt file: {0}")]
    TooLarge(String),
    #[error("writing the compound file failed: {0}")]
    Cfb(String),
}

/// Write `p` as a `.ppt` file.
pub fn export(p: &Presentation) -> Result<Vec<u8>, WriteError> {
    export_report(p).map(|(b, _)| b)
}

/// [`export`], plus what the file couldn't keep (one line each, the first time it comes up).
pub fn export_report(p: &Presentation) -> Result<(Vec<u8>, Vec<String>), WriteError> {
    if p.masters.is_empty() {
        return Err(WriteError::NoMaster);
    }
    let mut w =
        Writer { p, fonts: Fonts::default(), pictures: Pictures::default(), lost: Vec::new(), drawings: 0, shapes_saved: 0, clusters: Vec::new() };
    w.fonts.index(&p.masters[0].theme.fonts.minor.latin);
    w.fonts.index(&p.masters[0].theme.fonts.major.latin);
    let bytes = w.write()?;
    Ok((bytes, w.lost))
}

pub(crate) struct Writer<'a> {
    pub p: &'a Presentation,
    pub fonts: Fonts,
    pub pictures: Pictures,
    pub lost: Vec<String>,
    /// Drawings written so far (each one an OfficeArt drawing id) and their shapes.
    drawings: u32,
    shapes_saved: u32,
    /// (drawing id, last shape id) of each drawing, for the drawing group.
    clusters: Vec<(u32, u32)>,
}

impl Writer<'_> {
    pub fn lose(&mut self, what: &str) {
        if !self.lost.iter().any(|l| l == what) {
            self.lost.push(what.to_string());
        }
    }

    /// A new drawing id and its first shape id.
    pub fn next_drawing(&mut self) -> (u32, u32) {
        self.drawings += 1;
        (self.drawings, self.drawings * 1024)
    }

    pub fn drawing_done(&mut self, d: &Drawing) {
        self.clusters.push((d.id, d.next_spid.saturating_sub(1)));
        self.shapes_saved += d.count;
    }

    fn write(&mut self) -> Result<Vec<u8>, WriteError> {
        let p = self.p;
        let n_masters = p.masters.len() as u32;
        let n_slides = p.slides.len() as u32;
        if n_slides > 10_000 {
            return Err(WriteError::TooLarge(format!("{n_slides} slides")));
        }
        let has_notes = p.slides.iter().any(|s| !s.notes.is_empty());
        // Persist ids: 1 the document, then the masters, the slides, the notes pages, the notes master.
        let master_pid = |i: u32| 2 + i;
        let slide_pid = |i: u32| 2 + n_masters + i;
        let noted: Vec<usize> = p.slides.iter().enumerate().filter(|(_, s)| !s.notes.is_empty()).map(|(i, _)| i).collect();
        let notes_pid = |k: u32| 2 + n_masters + n_slides + k;
        let notes_master_pid = 2 + n_masters + n_slides + noted.len() as u32;
        let notes_id = |k: u32| FIRST_SLIDE_ID + n_slides + k;

        let mut objects: Vec<(u32, Vec<u8>)> = Vec::new();
        for (i, m) in p.masters.iter().enumerate() {
            let rec = self.master(m);
            objects.push((master_pid(i as u32), rec));
        }
        let mut outlines = Vec::with_capacity(p.slides.len());
        for (i, s) in p.slides.iter().enumerate() {
            let k = noted.iter().position(|&n| n == i).map(|k| notes_id(k as u32)).unwrap_or(0);
            let (rec, outline) = self.slide(s, k);
            objects.push((slide_pid(i as u32), rec));
            outlines.push(outline);
        }
        for (k, &i) in noted.iter().enumerate() {
            let rec = self.notes(&p.slides[i], FIRST_SLIDE_ID + i as u32);
            objects.push((notes_pid(k as u32), rec));
        }
        if has_notes {
            let rec = self.notes_master();
            objects.push((notes_master_pid, rec));
        }

        let persist = |pid: u32, id: u32| atom(rt::SLIDE_PERSIST_ATOM, 0, &le32(&[pid, 0, 0, id, 0]));
        let masters_list: Vec<Vec<u8>> = (0..n_masters).map(|i| persist(master_pid(i), MASTER_ID_BASE + 1 + i)).collect();
        // Each slide's persist atom, then its title and body text, which its placeholders point at.
        let slides_list: Vec<Vec<u8>> = outlines
            .iter()
            .enumerate()
            .flat_map(|(i, blocks)| {
                let i = i as u32;
                let head = atom(rt::SLIDE_PERSIST_ATOM, 0, &le32(&[slide_pid(i), 0, blocks.len() as u32, FIRST_SLIDE_ID + i, 0]));
                std::iter::once(head).chain(blocks.iter().cloned())
            })
            .collect();
        let notes_list: Vec<Vec<u8>> = (0..noted.len() as u32).map(|k| persist(notes_pid(k), notes_id(k))).collect();
        let document = self.document(if has_notes { notes_master_pid } else { 0 }, masters_list, slides_list, notes_list);
        objects.insert(0, (1, document));

        let mut stream = Vec::new();
        let mut offsets = Vec::with_capacity(objects.len());
        for (pid, rec) in &objects {
            offsets.push((*pid, stream.len() as u32));
            stream.extend_from_slice(rec);
        }
        offsets.sort_unstable();
        let dir_at = u32::try_from(stream.len()).map_err(|_| WriteError::TooLarge("the document stream".into()))?;
        let mut dir = vec![1u32 | ((offsets.len() as u32) << 20)];
        dir.extend(offsets.iter().map(|(_, o)| *o));
        stream.extend_from_slice(&atom(rt::PERSIST_DIRECTORY, 0, &le32(&dir)));
        let edit_at = stream.len() as u32;
        let last_slide = if n_slides > 0 { FIRST_SLIDE_ID } else { 0 };
        let mut edit = le32(&[last_slide]);
        edit.extend_from_slice(&0u16.to_le_bytes()); // version
        edit.extend_from_slice(&[0, 3]); // minorVersion, majorVersion
        edit.extend_from_slice(&le32(&[0, dir_at, 1, offsets.len() as u32 + 1]));
        edit.extend_from_slice(&1u16.to_le_bytes()); // lastView: slide view
        edit.extend_from_slice(&[0; 2]);
        stream.extend_from_slice(&atom(rt::USER_EDIT, 0, &edit));
        if stream.len() > u32::MAX as usize / 2 {
            return Err(WriteError::TooLarge("the document stream".into()));
        }

        let mut cu = le32(&[0x14, 0xE391_C05F, edit_at]);
        cu.extend_from_slice(&0u16.to_le_bytes()); // lenUserName
        cu.extend_from_slice(&0x03F4u16.to_le_bytes()); // docFileVersion
        cu.extend_from_slice(&[3, 0]); // majorVersion, minorVersion
        cu.extend_from_slice(&[0; 2]);
        cu.extend_from_slice(&8u32.to_le_bytes()); // relVersion
        let current_user = atom(rt::CURRENT_USER, 0, &cu);

        let pictures = std::mem::take(&mut self.pictures.stream);
        let mut streams: Vec<(&str, &[u8])> = vec![("Current User", &current_user), ("PowerPoint Document", &stream)];
        if !pictures.is_empty() {
            streams.push(("Pictures", &pictures));
        }
        craft_cfb::write_streams(craft_cfb::Version::V3, &streams).map_err(|e| WriteError::Cfb(e.to_string()))
    }

    fn document(&mut self, notes_master: u32, masters: Vec<Vec<u8>>, slides: Vec<Vec<u8>>, notes: Vec<Vec<u8>>) -> Vec<u8> {
        let p = self.p;
        let pt = |v: f64| (v * MU).round().clamp(1.0, i32::MAX as f64) as u32;
        let mut doc_atom =
            le32(&[pt(p.slide_size.width), pt(p.slide_size.height), pt(p.notes_size.width.max(1.0)), pt(p.notes_size.height.max(1.0))]);
        doc_atom.extend_from_slice(&le32(&[1, 2, notes_master, 0]));
        doc_atom.extend_from_slice(&(p.first_slide_number.clamp(0, 9999) as u16).to_le_bytes());
        doc_atom.extend_from_slice(&slide_size_type(p).to_le_bytes());
        doc_atom.extend_from_slice(&[0, 0, 0, 1]); // fSaveWithFonts, fOmitTitlePlace, fRightToLeft, fShowComments
        let m0 = &p.masters[0];
        let scheme = m0.scheme();
        let default_style = {
            let mut cx = TextCtx { fonts: &mut self.fonts, scheme: &scheme, major: &m0.theme.fonts.major.latin, minor: &m0.theme.fonts.minor.latin };
            text::master_style(4, &p.default_text_style, &mut cx)
        };
        // The font collection last: every text record above has named its fonts by now.
        let environment = container(
            rt::ENVIRONMENT,
            0,
            &[
                self.fonts.collection(),
                atom(rt::TEXT_CF_EXCEPTION, 0, &text::cf_default()),
                atom(rt::TEXT_PF_EXCEPTION, 0, &text::pf_default()),
                atom(TEXT_SI_EXCEPTION, 0, &0u32.to_le_bytes()),
                default_style,
            ],
        );
        let mut dgg =
            le32(&[self.clusters.iter().map(|c| c.1).max().unwrap_or(1024) + 1, self.clusters.len() as u32 + 1, self.shapes_saved, self.drawings]);
        for (id, last) in &self.clusters {
            dgg.extend_from_slice(&le32(&[*id, last - id * 1024 + 1]));
        }
        let mut dgg_kids = vec![atom(FDGG, 0, &dgg)];
        if let Some(b) = self.pictures.bstore() {
            dgg_kids.push(b);
        }
        let mut parts = vec![
            atom(rt::DOCUMENT_ATOM, 0, &doc_atom),
            environment,
            container(rt::DRAWING_GROUP, 0, &[container(rt::DGG_CONTAINER, 0, &dgg_kids)]),
            container(rt::SLIDE_LIST_WITH_TEXT, 1, &masters),
        ];
        if !slides.is_empty() {
            parts.push(container(rt::SLIDE_LIST_WITH_TEXT, 0, &slides));
        }
        if !notes.is_empty() {
            parts.push(container(rt::SLIDE_LIST_WITH_TEXT, 2, &notes));
        }
        parts.push(atom(END_DOCUMENT, 0, &[]));
        container(rt::DOCUMENT, 0, &parts)
    }

    fn master(&mut self, m: &Master) -> Vec<u8> {
        let scheme = color_scheme(m);
        let mut d = Drawing::new(self, Page { scheme: m.scheme(), master: m, layout: None, owner: PageKind::Master });
        for sh in &m.shapes {
            d.shape(self, sh);
        }
        if m.layouts.iter().any(|l| l.shapes.iter().any(|s| s.ph.is_none())) {
            self.lose("shapes on slide layouts");
        }
        let drawing = d.finish(self, m.background.as_ref());
        let colors = m.scheme();
        let mut cx = TextCtx { fonts: &mut self.fonts, scheme: &colors, major: &m.theme.fonts.major.latin, minor: &m.theme.fonts.minor.latin };
        let mut kids = vec![slide_atom(2, &[1, 2, 0, 0, 0, 0, 0, 0], 0, 0, 0), atom(rt::COLOR_SCHEME, 1, &scheme)];
        for (instance, style) in [
            (0, &m.title_style),
            (1, &m.body_style),
            (2, &m.other_style),
            (4, &m.other_style),
            (5, &m.body_style),
            (6, &m.title_style),
            (7, &m.body_style),
            (8, &m.body_style),
        ] {
            kids.push(text::master_style(instance, style, &mut cx));
        }
        kids.push(drawing);
        container(rt::MAIN_MASTER, 0, &kids)
    }

    /// The slide's record, and its outline text blocks for the slide list.
    fn slide(&mut self, s: &Slide, notes_id: u32) -> (Vec<u8>, Vec<Vec<u8>>) {
        let p = self.p;
        let (mi, kind) =
            p.masters.iter().enumerate().find_map(|(i, m)| m.layout(s.layout).map(|l| (i, l.kind))).unwrap_or((0, LayoutType::TitleAndContent));
        let m = &p.masters[mi];
        let (geom, phs) = layout_geom(kind);
        let mut flags = 0u16;
        if s.show_master_shapes {
            flags |= 0x1; // fMasterObjects
        }
        flags |= 0x2 | 0x4; // fMasterScheme, fMasterBackground
        if s.background.is_some() {
            flags &= !0x4;
        }
        let mut d = Drawing::new(self, Page { scheme: m.scheme(), master: m, layout: m.layout(s.layout), owner: PageKind::Slide });
        for sh in &s.shapes {
            d.shape(self, sh);
        }
        let outline = std::mem::take(&mut d.outline);
        let drawing = d.finish(self, s.background.as_ref());
        let mut kids = vec![slide_atom(geom, &phs, MASTER_ID_BASE + 1 + mi as u32, notes_id, flags)];
        if s.hidden {
            let mut info = vec![0u8; 16];
            info[10] = 0x4; // fHidden
            kids.push(atom(rt::SLIDE_SHOW_SLIDE_INFO, 0, &info));
        }
        if s.transition.is_some() || !s.animations.is_empty() {
            self.lose("slide transitions and animations");
        }
        kids.push(drawing);
        kids.push(atom(rt::COLOR_SCHEME, 1, &color_scheme(m)));
        (container(rt::SLIDE, 0, &kids), outline)
    }

    fn notes(&mut self, s: &Slide, slide_id: u32) -> Vec<u8> {
        let p = self.p;
        let m = &p.masters[0];
        let (w, h) = (p.notes_size.width.max(1.0), p.notes_size.height.max(1.0));
        let mut d = Drawing::new(self, Page { scheme: m.scheme(), master: m, layout: None, owner: PageKind::Notes });
        d.notes_page(self, w, h, Some(&s.notes));
        let drawing = d.finish(self, None);
        let mut na = le32(&[slide_id]);
        na.extend_from_slice(&0x7u16.to_le_bytes()); // fMasterObjects, fMasterScheme, fMasterBackground
        na.extend_from_slice(&[0; 2]);
        container(rt::NOTES, 0, &[atom(rt::NOTES_ATOM, 0, &na), drawing, atom(rt::COLOR_SCHEME, 1, &color_scheme(m))])
    }

    fn notes_master(&mut self) -> Vec<u8> {
        let p = self.p;
        let m = &p.masters[0];
        let (w, h) = (p.notes_size.width.max(1.0), p.notes_size.height.max(1.0));
        let mut d = Drawing::new(self, Page { scheme: m.scheme(), master: m, layout: None, owner: PageKind::Notes });
        d.notes_page(self, w, h, None::<&TextBody>);
        let drawing = d.finish(self, None);
        let mut na = le32(&[0]);
        na.extend_from_slice(&0u16.to_le_bytes());
        na.extend_from_slice(&[0; 2]);
        container(rt::NOTES, 0, &[atom(rt::NOTES_ATOM, 0, &na), drawing, atom(rt::COLOR_SCHEME, 1, &color_scheme(m))])
    }
}

const TEXT_SI_EXCEPTION: u16 = 0x0FA9;
const END_DOCUMENT: u16 = 0x03EA;
const FDGG: u16 = 0xF006;

/// [MS-PPT] SlideSizeEnum from the slide size, for the Page Setup a reader shows.
fn slide_size_type(p: &Presentation) -> u16 {
    let (w, h) = (p.slide_size.width, p.slide_size.height);
    let near = |a: f64, b: f64| (a - b).abs() < 1.0;
    if near(w, 720.0) && near(h, 540.0) {
        0 // on-screen 4:3
    } else {
        6 // custom
    }
}

/// The SlideLayoutType and placeholder list a slide atom gives for a layout.
fn layout_geom(kind: LayoutType) -> (u32, [u8; 8]) {
    match kind {
        LayoutType::Title => (0, [0x0F, 0x10, 0, 0, 0, 0, 0, 0]),
        LayoutType::TitleOnly => (7, [0x0D, 0, 0, 0, 0, 0, 0, 0]),
        LayoutType::TwoContent | LayoutType::Comparison => (8, [0x0D, 0x0E, 0x0E, 0, 0, 0, 0, 0]),
        LayoutType::Blank => (16, [0; 8]),
        LayoutType::TitleAndVerticalText => (17, [0x0D, 0x12, 0, 0, 0, 0, 0, 0]),
        LayoutType::VerticalTitleAndText => (17, [0x11, 0x12, 0, 0, 0, 0, 0, 0]),
        _ => (1, [0x0D, 0x0E, 0, 0, 0, 0, 0, 0]),
    }
}

fn slide_atom(geom: u32, phs: &[u8; 8], master: u32, notes: u32, flags: u16) -> Vec<u8> {
    let mut b = geom.to_le_bytes().to_vec();
    b.extend_from_slice(phs);
    b.extend_from_slice(&le32(&[master, notes]));
    b.extend_from_slice(&flags.to_le_bytes());
    b.extend_from_slice(&[0; 2]);
    atom(rt::SLIDE_ATOM, 0, &b)
}

/// The eight colours of a ColorSchemeAtom: background, text, shadow, title text, fill, accent,
/// hyperlink, followed hyperlink; in the theme slots the reader puts them back in.
fn color_scheme(m: &Master) -> Vec<u8> {
    let s = m.scheme();
    let slots = [
        SchemeSlot::Lt1,
        SchemeSlot::Dk1,
        SchemeSlot::Lt2,
        SchemeSlot::Dk2,
        SchemeSlot::Accent1,
        SchemeSlot::Accent2,
        SchemeSlot::Hlink,
        SchemeSlot::FolHlink,
    ];
    slots.iter().flat_map(|sl| rgb4(s.get(*sl))).collect()
}

pub(crate) fn rgb4(c: Rgba) -> [u8; 4] {
    [c.r, c.g, c.b, 0]
}

pub(crate) fn le32(v: &[u32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

pub(crate) fn atom(kind: u16, instance: u16, body: &[u8]) -> Vec<u8> {
    head(0, kind, instance, body)
}

pub(crate) fn atom_ver(ver: u16, kind: u16, instance: u16, body: &[u8]) -> Vec<u8> {
    head(ver, kind, instance, body)
}

pub(crate) fn container(kind: u16, instance: u16, children: &[Vec<u8>]) -> Vec<u8> {
    head(0xF, kind, instance, &children.concat())
}

fn head(ver: u16, kind: u16, instance: u16, body: &[u8]) -> Vec<u8> {
    let mut v = Vec::with_capacity(body.len() + 8);
    v.extend_from_slice(&(ver | (instance << 4)).to_le_bytes());
    v.extend_from_slice(&kind.to_le_bytes());
    v.extend_from_slice(&(body.len() as u32).to_le_bytes());
    v.extend_from_slice(body);
    v
}

/// Font names to FontEntityAtom indices, in order of first use.
pub(crate) type FontMap = HashMap<String, u16>;

#[cfg(test)]
mod tests;
