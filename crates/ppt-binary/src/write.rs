//! Writing a [`craft_pptx::Presentation`] as a PowerPoint 97-2003 file, from [MS-PPT] (the
//! presentation records), [MS-ODRAW] (shapes and pictures) and [MS-CFB] (through `craft-cfb`).
//!
//! One edit, written whole: the Current User stream points at a single UserEditAtom whose persist
//! directory lists the document, the masters, the slides, the notes pages and the notes master.
//! What the format or this writer can't hold is left out and named by [`export_report`].

mod draw;
mod text;
mod timeline;

use std::collections::HashMap;

use craft_pptx::{LayoutType, Master, PhType, Presentation, Rgba, SchemeSlot, ShapeId, Slide, TextBody};

use crate::doc::rt;
use draw::{Drawing, Page, PageKind, Pictures};
use text::{Fonts, TextCtx};

/// Master units per point: [MS-PPT] coordinates are 576 to the inch.
pub(crate) const MU: f64 = 8.0;
/// The first slide id; masters take ids from `0x8000_0000` up.
const FIRST_SLIDE_ID: u32 = 256;
const MASTER_ID_BASE: u32 = 0x8000_0000;
/// Drawing ids a file can hold ([MS-ODRAW] `OfficeArtFDG`).
const MAX_DRAWINGS: usize = 0xFFE;

#[derive(Debug, thiserror::Error)]
pub enum WriteError {
    #[error("the presentation has no master")]
    NoMaster,
    #[error("the presentation is too large for a .ppt file: {0}")]
    TooLarge(String),
    #[error("writing the compound file failed: {0}")]
    Cfb(String),
}

/// Whether a .ppt file has a shape type for a preset (PowerPoint 97's). Adjustments other than
/// a rounded rectangle's corner are not kept even then.
pub fn writable_preset(name: &str) -> bool {
    draw::preset_type(name).is_some()
}

/// Whether a `.ppt` file keeps the animation `effect` (an id from craft-pptx's `ANIMATIONS`), in
/// every class that names it, as its PowerPoint 2002 timeline.
pub fn writable_animation(effect: &str) -> bool {
    let shape = craft_pptx::Shape { id: ShapeId(2), ..Default::default() };
    let slide = timeline::Slide { paragraphs: &|_, _, _| Some((0, 1)), color: &|_| [0; 3] };
    let mut infos = craft_pptx::anim::ANIMATIONS.iter().filter(|a| a.0 == effect).peekable();
    infos.peek().is_some()
        && infos.all(|info| {
            let a = craft_pptx::Animation {
                shape: shape.id,
                class: info.2,
                effect: effect.into(),
                option: info.5.first().map_or_else(String::new, |o| (*o).into()),
                duration_ms: info.4,
                preset_id: Some(info.3),
                path: craft_pptx::anim::preset_path(effect),
                ..Default::default()
            };
            craft_pptx::anim::timing_markup(&[a], std::slice::from_ref(&shape), &|_| Some(2), &|_| None)
                .and_then(|m| timeline::records(&m, &slide))
                .is_some_and(|t| !t.untargeted)
        })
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
    let mut w = Writer {
        p,
        fonts: Fonts::default(),
        pictures: Pictures::default(),
        sounds: crate::sound::Collection::default(),
        lost: Vec::new(),
        drawings: 0,
        shapes_saved: 0,
        next_cluster: 1,
        clusters: Vec::new(),
    };
    w.fonts.index(&p.masters[0].theme.fonts.minor.latin);
    w.fonts.index(&p.masters[0].theme.fonts.major.latin);
    let bytes = w.write()?;
    Ok((bytes, w.lost))
}

pub(crate) struct Writer<'a> {
    pub p: &'a Presentation,
    pub fonts: Fonts,
    pub pictures: Pictures,
    sounds: crate::sound::Collection,
    pub lost: Vec<String>,
    /// Drawings written so far (each one an OfficeArt drawing id) and their shapes.
    drawings: u32,
    shapes_saved: u32,
    /// The next free shape id cluster (1,024 ids each).
    next_cluster: u32,
    /// Each cluster used, for the drawing group.
    clusters: Vec<Cluster>,
}

/// A shape id cluster: the drawing that took it, its number and the last shape id used in it.
struct Cluster {
    drawing: u32,
    index: u32,
    last_spid: u32,
}

impl Writer<'_> {
    pub fn lose(&mut self, what: &str) {
        if !self.lost.iter().any(|l| l == what) {
            self.lost.push(what.to_string());
        }
    }

    /// A new drawing id.
    pub fn next_drawing(&mut self) -> u32 {
        self.drawings += 1;
        self.drawings
    }

    /// A fresh cluster of shape ids.
    pub fn next_cluster(&mut self) -> u32 {
        self.next_cluster += 1;
        self.next_cluster - 1
    }

    pub fn drawing_done(&mut self, d: &Drawing) {
        let last = d.clusters.len().saturating_sub(1);
        for (i, c) in d.clusters.iter().enumerate() {
            let used = if i == last { d.next_spid.saturating_sub(1) } else { c * 1024 + 1023 };
            self.clusters.push(Cluster { drawing: d.id, index: *c, last_spid: used });
        }
        self.shapes_saved += d.count;
    }

    fn write(&mut self) -> Result<Vec<u8>, WriteError> {
        let p = self.p;
        // What the presentation holds beyond its pages that isn't written.
        for (has, what) in [
            (!p.sections.is_empty(), "sections"),
            (p.handout_master.is_some(), "the handout master"),
            (!p.embedded_fonts.is_empty(), "embedded fonts"),
            (p.props != craft_pptx::Properties::default(), "document properties"),
        ] {
            if has {
                self.lose(what);
            }
        }
        let n_masters = p.masters.len() as u32;
        let n_slides = p.slides.len() as u32;
        if n_slides > 10_000 {
            return Err(WriteError::TooLarge(format!("{n_slides} slides")));
        }
        // A notes master when a slide has notes, or the presentation brings its own.
        let has_notes = p.notes_master.is_some() || p.slides.iter().any(|s| has_notes_page(s));
        // Every master, slide and notes page is a drawing, and a drawing id is at most 4,094.
        let n_drawings = n_masters as usize + p.slides.len() + p.slides.iter().filter(|s| has_notes_page(s)).count() + usize::from(has_notes);
        if n_drawings > MAX_DRAWINGS {
            return Err(WriteError::TooLarge(format!("{n_drawings} pages")));
        }
        // Persist ids: 1 the document, then the masters, the slides, the notes pages, the notes master.
        let master_pid = |i: u32| 2 + i;
        let slide_pid = |i: u32| 2 + n_masters + i;
        let noted: Vec<usize> = p.slides.iter().enumerate().filter(|(_, s)| has_notes_page(s)).map(|(i, _)| i).collect();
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
            let (rec, outline, other) = self.slide(s, k);
            objects.push((slide_pid(i as u32), rec));
            outlines.push((outline, other));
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
            .flat_map(|(i, (blocks, other))| {
                let i = i as u32;
                // fNonOutlineData: the slide has more than its outline text.
                let flags = if *other { 0x4 } else { 0 };
                let head = atom(rt::SLIDE_PERSIST_ATOM, 0, &le32(&[slide_pid(i), flags, blocks.len() as u32, FIRST_SLIDE_ID + i, 0]));
                std::iter::once(head).chain(blocks.iter().map(|b| b.block.clone()))
            })
            .collect();
        // The outline text's numbering, in one container of the document's PowerPoint 2000 tag:
        // for a numbered slide, a header (instance = outline index) and style for each block.
        let mut entries = vec![];
        for (i, (blocks, _)) in outlines.iter().enumerate() {
            if blocks.iter().all(|b| b.style9.is_none()) {
                continue;
            }
            for (k, b) in blocks.iter().enumerate() {
                entries.push(atom(rt::OUTLINE_TEXT_PROPS_HEADER, k as u16, &le32(&[FIRST_SLIDE_ID + i as u32, b.text_type])));
                entries.push(atom(rt::STYLE_TEXT_PROP9, 0, b.style9.as_deref().unwrap_or_default()));
            }
        }
        let numbering = if entries.is_empty() { vec![] } else { vec![container(rt::OUTLINE_TEXT_PROPS9, 0, &entries)] };
        let notes_list: Vec<Vec<u8>> = (0..noted.len() as u32).map(|k| persist(notes_pid(k), notes_id(k))).collect();
        let document = self.document(if has_notes { notes_master_pid } else { 0 }, masters_list, slides_list, notes_list, &numbering);
        objects.insert(0, (1, document));

        let mut stream = Vec::new();
        let mut offsets = Vec::with_capacity(objects.len());
        for (pid, rec) in &objects {
            offsets.push((*pid, stream.len() as u32));
            stream.extend_from_slice(rec);
        }
        offsets.sort_unstable();
        let dir_at = u32::try_from(stream.len()).map_err(|_| WriteError::TooLarge("the document stream".into()))?;
        // Persist ids run from 1 without a gap; an entry's count is 12 bits.
        let mut dir = vec![];
        for (k, run) in offsets.chunks(0xFFF).enumerate() {
            dir.push((1 + (k * 0xFFF) as u32) | ((run.len() as u32) << 20));
            dir.extend(run.iter().map(|(_, o)| *o));
        }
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
        // The compound file holds every stream's bytes: refuse before building one past its limit.
        if streams.iter().map(|(_, b)| b.len()).sum::<usize>() > 1 << 31 {
            return Err(WriteError::TooLarge("the file".into()));
        }
        let file = craft_cfb::write_streams(craft_cfb::Version::V3, &streams).map_err(|e| WriteError::Cfb(e.to_string()))?;
        // A compound file with 512-byte sectors holds at most 2 GB.
        if file.len() > 1 << 31 {
            return Err(WriteError::TooLarge("the file".into()));
        }
        Ok(file)
    }

    fn document(&mut self, notes_master: u32, masters: Vec<Vec<u8>>, slides: Vec<Vec<u8>>, notes: Vec<Vec<u8>>, numbering: &[Vec<u8>]) -> Vec<u8> {
        let p = self.p;
        // Page sizes run from 1 to 56 inches ([MS-PPT] `DocumentAtom`).
        // A side that isn't a number is written as the usual page's.
        let side = |v: f64, usual: f64| if v.is_finite() { v } else { usual };
        if [p.slide_size.width, p.slide_size.height, p.notes_size.width, p.notes_size.height].iter().any(|v| !v.is_finite()) {
            self.lose("page sizes that aren't numbers (written as a 10 by 7.5 inch page)");
        }
        let sizes =
            [side(p.slide_size.width, 720.0), side(p.slide_size.height, 540.0), side(p.notes_size.width, 540.0), side(p.notes_size.height, 720.0)]
                .map(|v| (v * MU).round());
        if sizes.iter().any(|v| !(576.0..=32256.0).contains(v)) {
            self.lose("page sizes outside 1 to 56 inches (written at the nearest)");
        }
        let mut doc_atom = le32(&sizes.map(|v| v.clamp(576.0, 32256.0) as u32));
        doc_atom.extend_from_slice(&le32(&[1, 2, notes_master, 0]));
        if p.first_slide_number > 9999 {
            self.lose("first slide numbers past 9999 (written as 9999)");
        }
        doc_atom.extend_from_slice(&(p.first_slide_number.min(9999) as u16).to_le_bytes());
        doc_atom.extend_from_slice(&slide_size_type(p).to_le_bytes());
        // fSaveWithFonts, fOmitTitlePlace, fRightToLeft, fShowComments
        doc_atom.extend_from_slice(&[0, u8::from(p.header_footer.hide_on_title), 0, 1]);
        let m0 = &p.masters[0];
        let scheme = m0.scheme();
        let default_style = {
            let mut cx = TextCtx { fonts: &mut self.fonts, scheme: &scheme, theme: &m0.theme.fonts, lost: vec![] };
            let style = text::master_style(4, &p.default_text_style, None, &mut cx);
            (style, cx.lost)
        };
        let (default_style, lost) = default_style;
        for l in lost {
            self.lose(l);
        }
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
        let mut dgg = le32(&[
            self.clusters.iter().map(|c| c.last_spid).max().unwrap_or(1024) + 1,
            self.clusters.len() as u32 + 1,
            self.shapes_saved,
            self.drawings,
        ]);
        // One entry per cluster, in cluster order: the drawing that owns it and its next free id.
        self.clusters.sort_unstable_by_key(|c| c.index);
        for c in &self.clusters {
            dgg.extend_from_slice(&le32(&[c.drawing, c.last_spid - c.index * 1024 + 1]));
        }
        let mut dgg_kids = vec![atom(FDGG, 0, &dgg)];
        if let Some(b) = self.pictures.bstore() {
            dgg_kids.push(b);
        }
        let mut parts = vec![atom_ver(1, rt::DOCUMENT_ATOM, 0, &doc_atom), environment];
        parts.extend(self.sounds.container());
        parts.extend([
            container(rt::DRAWING_GROUP, 0, &[container(rt::DGG_CONTAINER, 0, &dgg_kids)]),
            container(rt::SLIDE_LIST_WITH_TEXT, 1, &masters),
        ]);
        if !numbering.is_empty() {
            parts.push(container(rt::LIST, 0, &[draw::ppt9_tag(numbering)]));
        }
        parts.extend(headers_footers(&p.header_footer));
        if !slides.is_empty() {
            parts.push(container(rt::SLIDE_LIST_WITH_TEXT, 0, &slides));
        }
        if !notes.is_empty() {
            parts.push(container(rt::SLIDE_LIST_WITH_TEXT, 2, &notes));
        }
        let mut lost = vec![];
        let ids: std::collections::HashMap<craft_pptx::SlideId, u32> =
            p.slides.iter().enumerate().map(|(i, s)| (s.id, FIRST_SLIDE_ID + i as u32)).collect();
        parts.extend(crate::show::write(p, &|id| ids.get(&id).copied(), &mut |l| lost.push(l)));
        for l in lost {
            self.lose(l);
        }
        parts.push(atom(END_DOCUMENT, 0, &[]));
        container(rt::DOCUMENT, 0, &parts)
    }

    fn master(&mut self, m: &Master) -> Vec<u8> {
        let p = self.p;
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
        let mut cx = TextCtx { fonts: &mut self.fonts, scheme: &colors, theme: &m.theme.fonts, lost: vec![] };
        // Title and body, with the master's title, body, date, slide number and footer.
        // The scheme in the master's scheme list (instance 6), and as its own after the drawing.
        let mut kids = vec![slide_atom(1, &[1, 2, 7, 9, 8, 0, 0, 0], 0, 0, 0), atom(rt::COLOR_SCHEME, 6, &scheme)];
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
            kids.push(text::master_style(instance, style, Some(&p.default_text_style), &mut cx));
        }
        for l in cx.lost {
            self.lose(l);
        }
        kids.push(drawing);
        kids.push(atom(rt::COLOR_SCHEME, 1, &scheme));
        container(rt::MAIN_MASTER, 0, &kids)
    }

    /// The slide's record, and its outline text blocks for the slide list.
    fn slide(&mut self, s: &Slide, notes_id: u32) -> (Vec<u8>, Vec<draw::OutlineBlock>, bool) {
        let p = self.p;
        let (mi, kind) =
            p.masters.iter().enumerate().find_map(|(i, m)| m.layout(s.layout).map(|l| (i, l.kind))).unwrap_or((0, LayoutType::TitleAndContent));
        let m = &p.masters[mi];
        let layout = m.layout(s.layout);
        let (geom, phs) = layout_geom(kind);
        // What the slide shows of its layout: master shapes, background and colours, written on the slide.
        let mut flags = 0u16;
        if s.show_master_shapes && layout.is_none_or(|l| l.show_master_shapes) {
            flags |= 0x1; // fMasterObjects
        }
        let background = s.background.as_ref().or(layout.and_then(|l| l.background.as_ref()));
        if background.is_none() {
            flags |= 0x4; // fMasterBackground
        }
        let map = s.color_map.as_ref().or(layout.and_then(|l| l.color_map.as_ref())).unwrap_or(&m.color_map);
        let scheme = m.scheme_with(map);
        let colors = color_scheme_of(&scheme);
        if colors == color_scheme(m) {
            flags |= 0x2; // fMasterScheme
        }
        let page_scheme = scheme.clone();
        let mut d = Drawing::new(self, Page { scheme, master: m, layout, owner: PageKind::Slide });
        // No build for an effect on a paragraph the text no longer has, which the timeline drops.
        let paragraph_kept = |a: &&craft_pptx::Animation| {
            a.paragraph.is_none_or(|i| {
                craft_pptx::find_shape(&s.shapes, a.shape).and_then(|sh| sh.text.as_ref()).is_some_and(|t| (i as usize) < t.paragraphs.len())
            })
        };
        let buildable: Vec<craft_pptx::Animation> = s.animations.iter().filter(paragraph_kept).cloned().collect();
        d.builds = crate::anim97::atoms(&buildable).into_iter().collect();
        for sh in &s.shapes {
            d.shape(self, sh);
        }
        let outline = d.take_outline(&phs);
        let other = d.shape_count() > outline.len();
        let (spids, built) = (std::mem::take(&mut d.spids), std::mem::take(&mut d.built));
        let drawing = d.finish(self, background);
        let mut kids = vec![slide_atom(geom, &phs, MASTER_ID_BASE + 1 + mi as u32, notes_id, flags)];
        if s.hidden || s.transition.is_some() {
            let sound = s.transition.as_ref().and_then(|t| t.sound).and_then(|m| self.sounds.id(p, m));
            let t = crate::transition::write(s.transition.as_ref(), s.hidden, sound);
            kids.push(atom(rt::SLIDE_SHOW_SLIDE_INFO, 0, &t.info));
            if t.dropped {
                self.lose("transitions a .ppt file has no effect for");
            }
            if t.sound {
                self.lose("transition sounds that aren't embedded WAV or AIFF");
            }
            if t.shortened {
                self.lose("waits before advancing past 23:59:59 (written as 23:59:59)");
            }
            if t.cut {
                self.lose("plain cut transitions (written as no transition, which looks the same)");
            }
            if t.rounded {
                self.lose("transition lengths other than 0.25, 0.5 or 0.75 seconds (written at the nearest)");
            }
        }
        let timeline = self.timeline(s, &spids, &page_scheme, &built);
        kids.push(drawing);
        kids.push(atom(rt::COLOR_SCHEME, 1, &colors));
        let mut lost = vec![];
        let comments = crate::comment::write(&s.comments, &mut |l| lost.push(l));
        for l in lost {
            self.lose(l);
        }
        let ppt10 = [comments, timeline].concat();
        if !ppt10.is_empty() {
            kids.push(draw::binary_tag("___PPT10", &ppt10));
        }
        (container(rt::SLIDE, 0, &kids), outline, other)
    }

    /// The slide's animation records for its `___PPT10` tag: the build hash, the time node tree
    /// and the build list, from the shape ids the drawing gave and the builds it wrote.
    fn timeline(
        &mut self,
        s: &Slide,
        spids: &HashMap<ShapeId, u32>,
        scheme: &craft_pptx::ColorScheme,
        built: &[(u32, [u8; crate::anim97::ATOM_LEN])],
    ) -> Vec<Vec<u8>> {
        if s.animations.is_empty() {
            return vec![];
        }
        if s.animations.iter().any(|a| !spids.contains_key(&a.shape)) {
            self.lose("animations of shapes the file leaves out");
        }
        // An effect whose trigger isn't written would play on a click: it is left out.
        let anims: Vec<craft_pptx::Animation> = s.animations.iter().filter(|a| a.trigger.is_none_or(|t| spids.contains_key(&t))).cloned().collect();
        if anims.len() < s.animations.len() {
            self.lose("animations triggered by shapes the file leaves out");
        }
        // Each effect sound's id in the document's collection.
        let mut sounds: HashMap<craft_pptx::MediaId, u32> = HashMap::new();
        for m in anims.iter().filter_map(|a| a.sound) {
            if sounds.contains_key(&m) {
                continue;
            }
            match self.sounds.id(self.p, m) {
                Some(id) => {
                    sounds.insert(m, id);
                }
                None => self.lose("animation sounds that aren't embedded WAV or AIFF"),
            }
        }
        let by_spid: HashMap<u32, ShapeId> = spids.iter().map(|(id, spid)| (*spid, *id)).collect();
        let paragraphs = |spid: u32, st: usize, en: usize| {
            let text = craft_pptx::find_shape(&s.shapes, *by_spid.get(&spid)?)?.text.as_ref()?;
            // The characters the text writer writes, a paragraph end counting one.
            let len = |p: &craft_pptx::Paragraph| -> usize { p.runs.iter().map(crate::text::run_len).sum::<usize>() + 1 };
            let start: usize = text.paragraphs.get(..st)?.iter().map(len).sum();
            let end: usize = text.paragraphs.get(..=en)?.iter().map(len).sum();
            Some((i32::try_from(start).ok()?, i32::try_from(end).ok()?))
        };
        let colour = |c: &craft_pptx::style::ColorRef| {
            let c = c.resolve(scheme, None);
            [c.r, c.g, c.b]
        };
        let slide = timeline::Slide { paragraphs: &paragraphs, color: &colour };
        let records = craft_pptx::anim::timing_markup(&anims, &s.shapes, &|id| spids.get(&id).copied(), &|m| sounds.get(&m).map(u32::to_string))
            .and_then(|m| timeline::records(&m, &slide));
        let Some(t) = records else {
            self.lose("animations");
            return vec![];
        };
        if t.unparagraphed {
            self.lose("animations of paragraphs the text no longer has");
        }
        if t.untargeted {
            self.lose("animations of parts of a shape other than its text");
        }
        if t.truncated {
            self.lose("animations past a slide's 10,000 time nodes");
        }
        let mut out = vec![atom(HASH_CODE, 0, &crate::anim97::hash(built).to_le_bytes()), t.tree];
        out.extend(t.builds);
        out
    }

    fn notes(&mut self, s: &Slide, slide_id: u32) -> Vec<u8> {
        let p = self.p;
        let m = p.notes_master.as_deref().unwrap_or(&p.masters[0]);
        let (w, h) = (written_side(p.notes_size.width, 540.0), written_side(p.notes_size.height, 720.0));
        let mut d = Drawing::new(self, Page { scheme: m.scheme(), master: m, layout: None, owner: PageKind::Notes });
        d.notes_page(self, w, h, Some(&s.notes));
        let drawing = d.finish(self, None);
        let mut na = le32(&[slide_id]);
        na.extend_from_slice(&0x7u16.to_le_bytes()); // fMasterObjects, fMasterScheme, fMasterBackground
        na.extend_from_slice(&[0; 2]);
        container(rt::NOTES, 0, &[atom_ver(1, rt::NOTES_ATOM, 0, &na), drawing, atom(rt::COLOR_SCHEME, 1, &color_scheme(m))])
    }

    /// The notes master: the presentation's own (its slide image and notes places, other
    /// shapes and background), else the usual one.
    fn notes_master(&mut self) -> Vec<u8> {
        let p = self.p;
        let m = p.notes_master.as_deref().unwrap_or(&p.masters[0]);
        let own = p.notes_master.is_some();
        let (w, h) = (written_side(p.notes_size.width, 540.0), written_side(p.notes_size.height, 720.0));
        let mut d = Drawing::new(self, Page { scheme: m.scheme(), master: m, layout: None, owner: PageKind::Notes });
        d.notes_page(self, w, h, None::<&TextBody>);
        if own {
            for sh in m.shapes.iter().filter(|s| !matches!(s.ph_type(), Some(PhType::SlideImage | PhType::Body))) {
                d.shape(self, sh);
            }
        }
        let drawing = d.finish(self, m.background.as_ref().filter(|_| own));
        let mut na = le32(&[0]);
        na.extend_from_slice(&0u16.to_le_bytes());
        na.extend_from_slice(&[0; 2]);
        container(rt::NOTES, 0, &[atom_ver(1, rt::NOTES_ATOM, 0, &na), drawing, atom(rt::COLOR_SCHEME, 1, &color_scheme(m))])
    }
}

const TEXT_SI_EXCEPTION: u16 = 0x0FA9;
const END_DOCUMENT: u16 = 0x03EA;
/// [MS-PPT] `HashCode10Atom`.
const HASH_CODE: u16 = 0x2B00;
const FDGG: u16 = 0xF006;

/// A page side as the document atom holds it: 1 to 56 inches, the usual one when it isn't a number.
fn written_side(v: f64, usual: f64) -> f64 {
    (if v.is_finite() { v } else { usual }).clamp(72.0, 4032.0)
}

/// Whether a slide's notes make a notes page: text, or a field with no text cached.
fn has_notes_page(s: &Slide) -> bool {
    !s.notes.is_empty() || s.notes.paragraphs.iter().any(|p| p.runs.iter().any(|r| matches!(r.kind, craft_pptx::text::RunKind::Field { .. })))
}

/// The document's slide header and footer settings (`SlideHeadersFootersContainer`).
fn headers_footers(hf: &craft_pptx::HeaderFooter) -> Option<Vec<u8>> {
    if *hf == craft_pptx::HeaderFooter::default() {
        return None;
    }
    let user_date = !hf.date_text.is_empty();
    let format = hf.date_format.trim_start_matches("datetime").parse::<u16>().unwrap_or(1).clamp(1, 13) - 1;
    let flags = u16::from(hf.date)
        | if user_date { 0x4 } else { 0x2 }
        | if hf.slide_number { 0x8 } else { 0 }
        | if hf.header { 0x10 } else { 0 }
        | if hf.footer { 0x20 } else { 0 };
    let mut a = format.to_le_bytes().to_vec();
    a.extend_from_slice(&flags.to_le_bytes());
    let text = |instance: u16, s: &str| atom(rt::CSTRING, instance, &s.encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<u8>>());
    let mut kids = vec![atom(rt::HEADERS_FOOTERS_ATOM, 0, &a)];
    if user_date {
        kids.push(text(0, &hf.date_text));
    }
    if !hf.footer_text.is_empty() {
        kids.push(text(2, &hf.footer_text));
    }
    Some(container(rt::HEADERS_FOOTERS, 3, &kids))
}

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
        LayoutType::TitleAndVerticalText => (1, [0x0D, 0x12, 0, 0, 0, 0, 0, 0]),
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
    atom_ver(2, rt::SLIDE_ATOM, 0, &b)
}

/// The eight colours of a ColorSchemeAtom: background, text, shadow, title text, fill, accent,
/// hyperlink, followed hyperlink; in the theme slots the reader puts them back in.
fn color_scheme(m: &Master) -> Vec<u8> {
    color_scheme_of(&m.scheme())
}

fn color_scheme_of(s: &craft_pptx::ColorScheme) -> Vec<u8> {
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

/// `s` as UTF-16 cut to `max` units, never between the halves of a surrogate pair; true when cut.
pub(crate) fn utf16_cut(s: &str, max: usize) -> (Vec<u16>, bool) {
    let mut units: Vec<u16> = s.encode_utf16().collect();
    if units.len() <= max {
        return (units, false);
    }
    let n = if max > 0 && (0xD800..0xDC00).contains(&units[max - 1]) { max - 1 } else { max };
    units.truncate(n);
    (units, true)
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
