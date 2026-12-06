//! `w:altChunk` (ECMA-376 §17.17.2.1): content kept in another format (HTML, MHT, RTF, plain
//! text, another WordprocessingML document) that Word brings into the document where the chunk
//! stands when it opens the file. A nested WordprocessingML package is read here; other formats
//! go to the caller's [`ChunkImporter`] (the format crates sit beside this one), and without one
//! the chunk is left out.

use std::sync::Arc;

use craft_wordmodel::{Block, Blocks, CharProps, Document, StyleKind};

use super::story::StoryCtx;
use super::{Reader, part_of};
use crate::package::{ContentTypes, MAX_PART, MAX_TOTAL, Package, Rels, rt};
use crate::xml::El;

/// Most chunks brought in from one file (nested documents' chunks included).
pub(crate) const MAX_CHUNKS: usize = 256;
/// Deepest a WordprocessingML chunk may nest in another.
pub(crate) const MAX_CHUNK_NESTING: u8 = 4;

/// An alternative format chunk's content, as a [`ChunkImporter`] gets it.
pub struct AltChunk<'a> {
    /// The part's content type (`application/xhtml+xml`, `message/rfc822`, `application/rtf`,
    /// `text/plain`…), empty when the package doesn't give one.
    pub content_type: &'a str,
    /// The part's name (`word/afchunk.mht`): its extension tells the format when the content type
    /// doesn't.
    pub part: &'a str,
    pub bytes: &'a [u8],
}

/// A paragraph style a Word chunk names but doesn't have as a paragraph style is its Normal, as in
/// any document Word opens. So such a paragraph is read as being in none before the chunk's
/// styles are adopted, where the id could otherwise land on a style of ours (a character style of
/// that id, say).
fn forget_missing_para_styles(styles: &craft_wordmodel::StyleSheet, blocks: &mut Blocks) {
    for b in blocks.iter_mut() {
        let missing = |id: &str| styles.get(id).is_none_or(|s| s.kind != StyleKind::Paragraph);
        match &**b {
            Block::Para(p) if p.props.style.as_deref().is_some_and(missing) => {
                if let Block::Para(p) = Arc::make_mut(b) {
                    p.props.style = None;
                }
            }
            Block::Table(_) => {
                if let Block::Table(t) = Arc::make_mut(b) {
                    for cell in t.rows.iter_mut().flat_map(|r| r.cells.iter_mut()) {
                        forget_missing_para_styles(styles, &mut cell.blocks);
                    }
                }
            }
            Block::Para(_) => {}
        }
    }
}

/// A `w:matchSrc` chunk's paragraphs, the last one aside, come in as Word brings them: Word gives
/// each its style's look as direct formatting on Normal, but not the style's `w:cs` or `w:rtl`
/// (measured in Word for Windows: bold and sizes come, the text is drawn neither complex script
/// nor right to left, whether or not we have a style of that id). The paragraphs keep their
/// styles here, so where a paragraph's style (or the chunk's run defaults) makes its text complex
/// script or right to left and a run doesn't say so itself, the run is told it isn't.
fn drop_style_script(styles: &craft_wordmodel::StyleSheet, blocks: &mut [Arc<Block>]) {
    for b in blocks.iter_mut() {
        match Arc::make_mut(b) {
            Block::Para(p) => {
                let (_, chr) = styles.para_style_props(p.props.style.as_deref().unwrap_or("Normal"));
                let (cs, rtl) = (chr.cs == Some(true), chr.rtl == Some(true));
                if !cs && !rtl {
                    continue;
                }
                for c in p.runs.iter_mut().map(|r| &mut r.props).chain(std::iter::once(&mut p.mark)) {
                    if cs {
                        c.cs.get_or_insert(false);
                    }
                    if rtl {
                        c.rtl.get_or_insert(false);
                    }
                }
            }
            Block::Table(t) => {
                for cell in t.rows.iter_mut().flat_map(|r| r.cells.iter_mut()) {
                    drop_style_script(styles, &mut cell.blocks);
                }
            }
        }
    }
}

/// Turns a chunk the docx reader can't read itself into a document whose body takes the chunk's
/// place; `None` leaves the chunk out.
pub type ChunkImporter<'a> = &'a dyn Fn(&AltChunk) -> Option<Document>;

/// How [`crate::read_with`] reads a package.
#[derive(Clone, Copy, Default)]
pub struct ReadOptions<'a> {
    /// The password of an encrypted package.
    pub password: Option<&'a str>,
    /// Imports `w:altChunk` content in formats other than WordprocessingML.
    pub chunks: Option<ChunkImporter<'a>>,
}

impl Reader<'_> {
    /// Bring the chunk `e` names into `out` where it stands (`depth`: of the XML around it).
    pub(crate) fn read_alt_chunk(&mut self, sc: &mut StoryCtx, e: &El, rels: &Rels, out: &mut Blocks, depth: usize) {
        let Some(part) = e.attr("r:id").and_then(|id| part_of(rels, id, rt::AF_CHUNK)) else { return };
        let pkg = self.pkg;
        let Some(bytes) = pkg.get(&part) else {
            log::warn!("docx: alternative format chunk {part} is missing");
            return;
        };
        // Every chunk's bytes count against one budget for the whole file, however often the same
        // part is named and however deep chunks nest.
        if self.chunks.left == 0 || bytes.len() as u64 > self.chunks.bytes {
            log::warn!("docx: more than {MAX_CHUNKS} alternative format chunks or {MAX_TOTAL} bytes of them; the rest are left out");
            return;
        }
        self.chunks.left -= 1;
        self.chunks.bytes -= bytes.len() as u64;
        let ct = self.content_types.get_or_insert_with(|| ContentTypes::read(pkg)).of(&part).unwrap_or("").to_string();
        let chunk = AltChunk { content_type: &ct, part: &part, bytes };
        // A WordprocessingML chunk is a package; one that isn't Word's fails to read (logged).
        let is_docx = bytes.starts_with(b"PK\x03\x04");
        let doc = if is_docx { self.read_nested(bytes, depth, &part) } else { self.chunks.import.and_then(|f| f(&chunk)) };
        let Some(mut doc) = doc else {
            log::warn!("docx: alternative format chunk {part} ({ct}) is in a format WordCraft can't bring in");
            return;
        };
        // The chunk flows in the section it stands in; its own section breaks don't come along.
        for b in &mut doc.body {
            if let Block::Para(p) = &**b
                && p.section.is_some()
                && let Block::Para(p) = Arc::make_mut(b)
            {
                p.section = None;
            }
        }
        if is_docx {
            forget_missing_para_styles(&doc.styles, &mut doc.body);
        }
        // `w:matchSrc`: a Word document's content keeps its own styles (other formats' formatting
        // is their own already).
        let keep = is_docx && e.child("w:altChunkPr").and_then(|p| p.child("w:matchSrc")).is_some_and(crate::units::on_off);
        // The pictures the chunk's own reader dropped are the file's too (strict export, #6005),
        // each named by the chunk and its part in it (`word/afchunk1.docx > word/header1.xml`).
        // A chunk in another format brings none: those importers record nothing yet (#6007).
        let skipped = std::mem::take(&mut doc.skipped_parts);
        self.doc.skipped_parts.extend(skipped.into_iter().map(|name| format!("{part} > {name}")));
        let nested = std::mem::take(&mut doc.missing_pictures);
        let list_len = nested.list.len() as u64;
        for mut item in nested.list {
            let inner = if item.story.is_empty() { nested.main.as_str() } else { item.story.as_str() };
            item.story = format!("{part} > {inner}");
            self.doc.missing_pictures.push(item);
        }
        // The nested records past its list are the file's too; their stories carry the chunk's
        // part, so none is one the outer list already counted.
        let unlisted = nested.total.saturating_sub(list_len);
        self.doc.missing_pictures.add_unlisted(&part, unlisted);
        self.doc.missing_pictures.truncated |= nested.truncated;
        let last_style = if keep { self.keep_last_look(&mut doc) } else { None };
        if keep {
            // The last paragraph is Word's too: it keeps its style's (`keep_last_look`).
            let end = doc.body.len() - usize::from(matches!(doc.body.last().map(|b| &**b), Some(Block::Para(_))));
            let styles = Arc::clone(&doc.styles);
            drop_style_script(&styles, &mut doc.body[..end]);
        }
        let mut blocks = self.doc.adopt_blocks(doc, keep, &mut self.next_perm);
        if let Some(style) = last_style
            && let Some(Block::Para(p)) = blocks.last_mut()
        {
            p.props.style = style;
        }
        // Bookmarks and comment marks read before the chunk stay before it.
        self.flush_pending_before(sc, out, &mut blocks);
        out.extend(blocks.into_iter().map(Arc::new));
    }

    /// A `w:matchSrc` chunk's last paragraph, as Word brings it in (measured): like a file Word
    /// inserts, its paragraph mark is the one of the paragraph it lands in, so when we have a
    /// paragraph style of its style's id it stands on ours, with only its own paragraph
    /// formatting, while its text keeps the look the chunk's style gave it (as direct
    /// formatting). The chunk's other paragraphs, and a last one in a style we don't have, keep
    /// the chunk's styles. Sets the runs of `doc`'s last paragraph; the style (`None`: our Normal)
    /// to give it once adopted, or `None` to leave it.
    fn keep_last_look(&self, doc: &mut Document) -> Option<Option<String>> {
        let Some(Block::Para(p)) = doc.body.last().map(|b| &**b) else { return None };
        let id = p.props.style.clone().unwrap_or_else(|| "Normal".into());
        self.doc.styles.get(&id).filter(|s| s.kind == StyleKind::Paragraph)?;
        let (_, theirs) = doc.styles.para_style_props(&id);
        let (_, ours) = self.doc.styles.para_style_props(&id);
        let look = theirs.against(&ours);
        let styles = Arc::clone(&doc.styles);
        // A run's character style still beats what its paragraph's style gave it.
        let over = |c: &CharProps| {
            let mut by_style = CharProps::default();
            for s in c.style.as_deref().map(|cs| styles.chain(cs)).unwrap_or_default() {
                if matches!(s.kind, StyleKind::Character | StyleKind::Paragraph) {
                    by_style.overlay(&s.chr);
                }
            }
            let mut out = look.clone();
            out.overlay(&by_style);
            let mut out = out.minus(&by_style);
            // Effect by effect, as they overlay: one the character style gives is its own, the
            // others stay the paragraph style's look.
            if let (Some(fx), Some(own)) = (out.text_effects.as_deref_mut(), by_style.text_effects.as_deref()) {
                if own.fill.is_some() {
                    fx.fill = None;
                }
                if own.outline.is_some() {
                    fx.outline = None;
                }
                if own.shadow.is_some() {
                    fx.shadow = None;
                }
                if own.glow.is_some() {
                    fx.glow = None;
                }
                if own.reflection.is_some() {
                    fx.reflection = None;
                }
            }
            if out.text_effects.as_deref().is_some_and(|fx| *fx == Default::default()) {
                out.text_effects = None;
            }
            out.overlay(c);
            out
        };
        let Some(Block::Para(p)) = doc.body.last_mut().map(Arc::make_mut) else { return None };
        for r in &mut p.runs {
            r.props = over(&r.props);
        }
        p.mark = over(&p.mark);
        Some((id != "Normal").then_some(id))
    }

    /// A WordprocessingML chunk: its document, read with the same importer and what is left of
    /// the budgets, its XML depth counting on from `depth`.
    fn read_nested(&mut self, bytes: &[u8], depth: usize, part: &str) -> Option<Document> {
        if self.chunks.nesting >= MAX_CHUNK_NESTING {
            log::warn!("docx: alternative format chunks nest deeper than {MAX_CHUNK_NESTING}; the inner ones are left out");
            return None;
        }
        // The nested document shares the file's element budget: open_limited_within, not a
        // fresh cap — nesting goes deep, so 5 packages each getting 16M is the OOM class the
        // budget exists for. The container's own parse spent part of the chain, so the cap is
        // the lesser of the chain and what the container has left.
        let cap = self.chunks.elements.min(self.pkg.elements_left());
        let pkg = Package::open_limited_within(bytes, MAX_PART, self.chunks.bytes, cap)
            .map_err(|e| log::warn!("docx: unreadable nested document chunk: {e}"))
            .ok()?;
        self.chunks.bytes = self.chunks.bytes.saturating_sub(pkg.size());
        let state = ChunkState { nesting: self.chunks.nesting + 1, depth: depth + 1, ..self.chunks };
        let read = super::read_opened_in(&pkg, state);
        // A parsed main part can still fail semantic validation (for example, a non-Word
        // root). Charge its elements before returning that error, so later siblings cannot
        // reuse the reservation. On success this is the same single charge as before.
        let elements = pkg.elements_left();
        self.chunks.elements = elements;
        let spent = cap.saturating_sub(elements);
        if let Err(e) = self.pkg.charge(spent) {
            log::warn!("docx: nested document chunk outspent the container's element budget: {e}");
        }
        let (doc, left, bytes, graphic, _) = match read {
            Ok(read) => read,
            Err(e) => {
                log::warn!("docx: unreadable nested document chunk: {e}");
                self.doc.skipped_parts.extend(pkg.skipped().iter().map(|name| format!("{part} > {name}")));
                return None;
            }
        };
        self.chunks.left = left;
        self.chunks.bytes = bytes;
        self.chunks.graphic = graphic;
        // Its comments, and those its own chunks brought in, come along with their extensions.
        let extensions: usize = doc.comments.values().filter_map(|c| c.extensions.as_ref()).map(String::len).sum();
        self.chunks.extensions = self.chunks.extensions.saturating_sub(extensions);
        Some(doc)
    }
}

/// What a reader may still bring in from chunks.
#[derive(Clone, Copy)]
pub(crate) struct ChunkState<'a> {
    /// Chunks left in the file's budget ([`MAX_CHUNKS`]).
    pub left: usize,
    /// Chunk bytes (nested packages unpacked) left in the file's budget.
    pub bytes: u64,
    /// Graphic work left in the file's budget ([`super::MAX_GRAPHIC_WORK`]): nested documents'
    /// charts and diagrams count against it too.
    pub graphic: usize,
    /// XML elements left in the file's budget: nested packages share their container's
    /// ([`crate::xml::MAX_ELEMENTS_TOTAL`]), not one of their own.
    pub elements: usize,
    /// Comment extension markup bytes left in the file's budget
    /// ([`super::meta::MAX_COMMENT_EXTENSIONS`]): nested documents' count against it too.
    pub extensions: usize,
    /// How deep in nested WordprocessingML chunks this reader is.
    pub nesting: u8,
    /// The XML depth its stories start at (a nested document's: that of the chunk naming it).
    pub depth: usize,
    pub import: Option<ChunkImporter<'a>>,
}

impl<'a> ChunkState<'a> {
    pub fn new(import: Option<ChunkImporter<'a>>) -> Self {
        ChunkState {
            left: MAX_CHUNKS,
            bytes: MAX_TOTAL,
            graphic: super::MAX_GRAPHIC_WORK,
            elements: crate::xml::MAX_ELEMENTS_TOTAL,
            extensions: super::meta::MAX_COMMENT_EXTENSIONS,
            nesting: 0,
            depth: 0,
            import,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use craft_wordmodel::{Block, Document, InlineObject};

    use super::ChunkState;
    use crate::package::{MAX_PART, MAX_TOTAL, Package};

    /// A package whose body is `body`, with the document relationship `rel` (id, type, target) to
    /// the part `(name, bytes)`.
    fn package(body: &str, (id, ty, target): (&str, &str, &str), (name, bytes): (&str, &[u8])) -> Vec<u8> {
        let ns = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main""#;
        let rels =
            |inner: &str| format!(r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">{inner}</Relationships>"#);
        let rel = |id: &str, ty: &str, target: &str| {
            format!(r#"<Relationship Id="{id}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/{ty}" Target="{target}"/>"#)
        };
        let files: [(&str, Vec<u8>); 4] = [
            ("_rels/.rels", rels(&rel("rId1", "officeDocument", "word/document.xml")).into_bytes()),
            ("word/document.xml", format!(r#"<w:document {ns}><w:body>{body}</w:body></w:document>"#).into_bytes()),
            ("word/_rels/document.xml.rels", rels(&rel(id, ty, target)).into_bytes()),
            (name, bytes.to_vec()),
        ];
        let mut zw = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for (name, bytes) in files {
            zw.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
            zw.write_all(&bytes).unwrap();
        }
        zw.finish().unwrap().into_inner()
    }

    /// Whether the body's first paragraph's chart is drawn.
    fn drawn(d: &Document) -> bool {
        let Some(Block::Para(p)) = d.body.first().map(|b| &**b) else { panic!("no paragraph") };
        p.objects.iter().any(|o| matches!(o, InlineObject::Graphic { graphic, .. } if !graphic.items.is_empty()))
    }

    #[test]
    fn a_nested_documents_charts_count_against_the_files_graphic_budget() {
        let chart = r#"<c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart"><c:chart><c:plotArea><c:barChart><c:ser><c:val><c:numLit><c:ptCount val="2"/><c:pt idx="0"><c:v>1</c:v></c:pt><c:pt idx="1"><c:v>2</c:v></c:pt></c:numLit></c:val></c:ser></c:barChart></c:plotArea></c:chart></c:chartSpace>"#;
        let drawing = r#"<w:p><w:r><w:drawing><wp:inline><wp:extent cx="2743200" cy="1828800"/><wp:docPr id="5" name="G"/><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/chart"><c:chart xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart" r:id="rIdChart"/></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>"#;
        let inner = package(drawing, ("rIdChart", "chart", "charts/chart1.xml"), ("word/charts/chart1.xml", chart.as_bytes()));
        let outer = package(r#"<w:altChunk r:id="rIdC"/>"#, ("rIdC", "aFChunk", "afchunk.docx"), ("word/afchunk.docx", &inner));
        let pkg = Package::open(&outer).unwrap();
        let read = |graphic| {
            let (d, .., work, _) = super::super::read_opened_in(&pkg, ChunkState { graphic, ..ChunkState::new(None) }).unwrap();
            (drawn(&d), work)
        };
        let (shown, left) = read(super::super::MAX_GRAPHIC_WORK);
        assert!(shown);
        assert!(left < super::super::MAX_GRAPHIC_WORK, "the nested chart's work is the file's");
        // With the file's budget spent, the nested document doesn't get one of its own.
        assert_eq!(read(0), (false, 0));
    }

    /// A package whose body is `body`, with the document relationships `rels` (id, type, target)
    /// and the parts `(name, bytes)` they name.
    fn package_parts(body: &str, rels: &[(&str, &str, &str)], parts: &[(&str, &[u8])]) -> Vec<u8> {
        let ns = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main""#;
        let rels_xml =
            |inner: &str| format!(r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">{inner}</Relationships>"#);
        let rel = |(id, ty, target): &(&str, &str, &str)| {
            format!(r#"<Relationship Id="{id}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/{ty}" Target="{target}"/>"#)
        };
        let names: String = rels.iter().map(rel).collect::<Vec<_>>().join("");
        let mut files: Vec<(&str, Vec<u8>)> = vec![
            ("_rels/.rels", rels_xml(&rel(&("rId1", "officeDocument", "word/document.xml"))).into_bytes()),
            ("word/document.xml", format!(r#"<w:document {ns}><w:body>{body}</w:body></w:document>"#).into_bytes()),
            ("word/_rels/document.xml.rels", rels_xml(&names).into_bytes()),
        ];
        files.extend(parts.iter().map(|(name, bytes)| (*name, bytes.to_vec())));
        let mut zw = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for (name, bytes) in files {
            zw.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
            zw.write_all(&bytes).unwrap();
        }
        zw.finish().unwrap().into_inner()
    }

    /// Whether the body holds a paragraph with `s`.
    fn has(d: &Document, s: &str) -> bool {
        d.body.iter().any(|b| b.as_para().map(|p| p.text.contains(s)).unwrap_or(false))
    }

    #[test]
    fn a_nested_documents_elements_come_out_of_the_files_budget() {
        // Three levels: the outer's altChunk names the inner, whose altChunk names the
        // innermost. The chain spends down: the inner's own parse charges the file's budget,
        // so the innermost opens with what the inner has left, not a fresh cap.
        let innermost = package(r#"<w:p><w:r><w:t>innermost</w:t></w:r></w:p>"#, ("rIdZ", "chart", "charts/z.xml"), ("word/charts/z.xml", b"<a/>"));
        let inner = package(
            r#"<w:p><w:r><w:t>inner</w:t></w:r></w:p><w:altChunk r:id="rIdD"/>"#,
            ("rIdD", "aFChunk", "afchunk.docx"),
            ("word/afchunk.docx", &innermost),
        );
        let outer = package(r#"<w:altChunk r:id="rIdC"/>"#, ("rIdC", "aFChunk", "afchunk.docx"), ("word/afchunk.docx", &inner));
        let pkg = Package::open(&outer).unwrap();
        let read = |elements| {
            let (d, ..) = super::super::read_opened_in(&pkg, ChunkState { elements, ..ChunkState::new(None) }).unwrap();
            (has(&d, "inner"), has(&d, "innermost"))
        };
        // With room, both levels flow in.
        assert_eq!(read(crate::xml::MAX_ELEMENTS_TOTAL), (true, true));
        // The inner's own parse (its rels, then its main part) charged the file's budget: the
        // innermost is left out instead of getting one of its own (before this, each nested
        // package started with the full 16M).
        assert_eq!(read(10), (true, false));
    }

    #[test]
    fn a_nested_documents_elements_charge_the_container() {
        // The nested document's XML usage comes out of the container's budget too: the cap
        // the nested package was given, minus its returned remainder, is charged, so the
        // container's remaining parts parse against what is left of the shared cap — not a
        // budget that ignores the chunk.
        let nested = package(r#"<w:p><w:r><w:t>inner</w:t></w:r></w:p>"#, ("rIdZ", "chart", "charts/z.xml"), ("word/charts/z.xml", b"<a/>"));
        let body = r#"<w:p><w:r><w:t>after</w:t></w:r></w:p>"#;
        let with = package(&format!(r#"<w:altChunk r:id="rIdC"/>{body}"#), ("rIdC", "aFChunk", "afchunk.docx"), ("word/afchunk.docx", &nested));
        let without = package(body, ("rIdZ", "chart", "charts/z.xml"), ("word/charts/z.xml", b"<a/>"));
        let read = |outer: &[u8]| {
            let pkg = Package::open(outer).unwrap();
            let (d, ..) = super::super::read_opened_in(&pkg, ChunkState { elements: 10, ..ChunkState::new(None) }).unwrap();
            (has(&d, "inner"), pkg.elements_left())
        };
        let (inner_in, charged) = read(&with);
        assert!(inner_in);
        let (_, base) = read(&without);
        assert!(charged < base, "the nested document's usage is the container's: {charged} of {base}");
    }

    #[test]
    fn a_grandchilds_reservation_charges_every_level() {
        // Three levels: the innermost's reservation comes out of the inner's budget, and the
        // inner's out of the outer's — the chain charges every container, so the outer's
        // remainder is smaller with the deeper chain than with a shallow one.
        let innermost = package(r#"<w:p><w:r><w:t>leaf</w:t></w:r></w:p>"#, ("rIdZ", "chart", "charts/z.xml"), ("word/charts/z.xml", b"<a/>"));
        let inner = package(
            r#"<w:p><w:r><w:t>mid</w:t></w:r></w:p><w:altChunk r:id="rIdD"/>"#,
            ("rIdD", "aFChunk", "afchunk.docx"),
            ("word/afchunk.docx", &innermost),
        );
        let outer = package(r#"<w:altChunk r:id="rIdC"/>"#, ("rIdC", "aFChunk", "afchunk.docx"), ("word/afchunk.docx", &inner));
        let pkg = Package::open(&outer).unwrap();
        let (d, .., elements) = super::super::read_opened_in(&pkg, ChunkState::new(None)).unwrap();
        assert!(has(&d, "mid"), "the inner document didn't flow in");
        assert!(has(&d, "leaf"), "the innermost document didn't flow in");
        // The same container with a shallow chain: one reservation instead of two.
        let shallow = package(r#"<w:altChunk r:id="rIdC"/>"#, ("rIdC", "aFChunk", "afchunk.docx"), ("word/afchunk.docx", &innermost));
        let pkg = Package::open(&shallow).unwrap();
        let (.., shallow_elements) = super::super::read_opened_in(&pkg, ChunkState::new(None)).unwrap();
        assert!(elements < shallow_elements, "every level's reservation is charged: {elements} of {shallow_elements}");
    }

    #[test]
    fn a_charged_budget_bounds_the_containers_part_and_the_sibling_after_it() {
        // The container's budget pays for the parts it parses (the section's header, read
        // during the chunk's own walk) and for the chunks after the first one: with a budget
        // that fits the grandchild chunk and the header but not the sibling document's XML,
        // the sibling is left out; skip the header's charge and it would flow in.
        let hdr = r#"<w:hdr xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:p><w:r><w:t>head</w:t></w:r></w:p><w:p><w:r><w:t>head</w:t></w:r></w:p><w:p><w:r><w:t>head</w:t></w:r></w:p></w:hdr>"#;
        let gc = package(r#"<w:p><w:r><w:t>gc</w:t></w:r></w:p>"#, ("rIdZ", "chart", "charts/z.xml"), ("word/charts/z.xml", b"<a/>"));
        let sibling =
            package(&r#"<w:p><w:r><w:t>sibling</w:t></w:r></w:p>"#.repeat(8), ("rIdZ", "chart", "charts/z.xml"), ("word/charts/z.xml", b"<a/>"));
        let inner = package_parts(
            r#"<w:p><w:r><w:t>mid</w:t></w:r></w:p><w:altChunk r:id="rIdD"/><w:p><w:pPr><w:sectPr><w:headerReference r:id="rIdH"/></w:sectPr></w:pPr></w:p><w:altChunk r:id="rIdS"/>"#,
            &[("rIdD", "aFChunk", "afchunk.docx"), ("rIdH", "header", "header1.xml"), ("rIdS", "aFChunk", "afchunk2.docx")],
            &[("word/afchunk.docx", &gc), ("word/header1.xml", hdr.as_bytes()), ("word/afchunk2.docx", &sibling)],
        );
        let outer = package(r#"<w:altChunk r:id="rIdC"/>"#, ("rIdC", "aFChunk", "afchunk.docx"), ("word/afchunk.docx", &inner));
        let pkg = Package::open(&outer).unwrap();
        let read = |elements| {
            let (d, ..) = super::super::read_opened_in(&pkg, ChunkState { elements, ..ChunkState::new(None) }).unwrap();
            (has(&d, "mid"), has(&d, "gc"), has(&d, "sibling"))
        };
        // With room, everything flows in.
        assert_eq!(read(crate::xml::MAX_ELEMENTS_TOTAL), (true, true, true));
        // The grandchild chunk and the header fit the file's budget; the sibling document's
        // XML (8 paragraphs) doesn't, so it's left out instead of getting a fresh cap.
        assert_eq!(read(40), (true, true, false));
    }

    #[test]
    fn a_rejected_nested_root_still_charges_the_siblings_budget() {
        // Four outer elements, sixty rejected elements, five sibling elements: 69 in total.
        let bad_xml = format!("<notword>{}</notword>", "<a/>".repeat(59));
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        zip.start_file("word/document.xml", zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(bad_xml.as_bytes()).unwrap();
        let bad = zip.finish().unwrap().into_inner();
        let sibling = package_parts(r#"<w:p><w:r><w:t>sibling</w:t></w:r></w:p>"#, &[], &[]);
        let outer = package_parts(
            r#"<w:altChunk r:id="bad"/><w:altChunk r:id="good"/>"#,
            &[("bad", "aFChunk", "bad.docx"), ("good", "aFChunk", "good.docx")],
            &[("word/bad.docx", &bad), ("word/good.docx", &sibling)],
        );
        for (cap, included, remaining) in [(69, true, 0), (68, false, 4)] {
            let pkg = Package::open_limited_within(&outer, MAX_PART, MAX_TOTAL, cap).unwrap();
            let doc = super::super::read_opened(&pkg, None).unwrap();
            assert_eq!(has(&doc, "sibling"), included, "budget {cap}");
            assert_eq!(pkg.elements_left(), remaining, "budget {cap}");
        }
    }

    /// A package with one comment whose extension list holds a reaction, and `body` beside its
    /// mark; `chunk`, when given, is the nested package `rIdC` names.
    fn commented(body: &str, chunk: Option<&[u8]>) -> Vec<u8> {
        let w = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:w14="http://schemas.microsoft.com/office/word/2010/wordml""#;
        let rel = |id: &str, ty: &str, target: &str| format!(r#"<Relationship Id="{id}" Type="{ty}" Target="{target}"/>"#);
        let rels =
            |inner: String| format!(r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">{inner}</Relationships>"#);
        let doc_rels = [
            rel("rId1", "http://schemas.openxmlformats.org/officeDocument/2006/relationships/comments", "comments.xml"),
            rel("rId2", "http://schemas.microsoft.com/office/2016/09/relationships/commentsIds", "commentsIds.xml"),
            rel("rId3", "http://schemas.microsoft.com/office/2018/08/relationships/commentsExtensible", "commentsExtensible.xml"),
            rel("rIdC", crate::package::rt::AF_CHUNK, "afchunk.docx"),
        ];
        let mut files: Vec<(&str, Vec<u8>)> = vec![
            ("_rels/.rels", rels(rel("rId1", "http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument", "word/document.xml")).into_bytes()),
            ("word/document.xml", format!(r#"<w:document {w}><w:body><w:p><w:commentRangeStart w:id="0"/><w:r><w:t>Text</w:t></w:r><w:commentRangeEnd w:id="0"/><w:r><w:commentReference w:id="0"/></w:r></w:p>{body}</w:body></w:document>"#).into_bytes()),
            ("word/_rels/document.xml.rels", rels(doc_rels.concat()).into_bytes()),
            ("word/comments.xml", format!(r#"<w:comments {w}><w:comment w:id="0" w:author="Ann"><w:p w14:paraId="11111111"><w:r><w:t>Note</w:t></w:r></w:p></w:comment></w:comments>"#).into_bytes()),
            ("word/commentsIds.xml", br#"<c:commentsIds xmlns:c="http://schemas.microsoft.com/office/word/2016/wordml/cid"><c:commentId c:paraId="11111111" c:durableId="5A1B2C3D"/></c:commentsIds>"#.to_vec()),
            ("word/commentsExtensible.xml", br#"<x:commentsExtensible xmlns:x="http://schemas.microsoft.com/office/word/2018/wordml/cex" xmlns:cr="http://schemas.microsoft.com/office/comments/2020/reactions"><x:commentExtensible x:durableId="5A1B2C3D"><x:extLst><cr:reactions><cr:reaction reactionType="1"/></cr:reactions></x:extLst></x:commentExtensible></x:commentsExtensible>"#.to_vec()),
        ];
        if let Some(chunk) = chunk {
            files.push(("word/afchunk.docx", chunk.to_vec()));
        }
        let mut zw = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for (name, bytes) in files {
            zw.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
            zw.write_all(&bytes).unwrap();
        }
        zw.finish().unwrap().into_inner()
    }

    #[test]
    fn a_nested_documents_comment_extensions_count_against_the_files_budget() {
        let inner = commented("", None);
        // The same document in twice, after the outer one's own comment.
        let outer = commented(r#"<w:altChunk r:id="rIdC"/><w:altChunk r:id="rIdC"/>"#, Some(&inner));
        let read = |bytes: &[u8], extensions| {
            let (d, ..) = super::super::read_opened_in(&Package::open(bytes).unwrap(), ChunkState { extensions, ..ChunkState::new(None) }).unwrap();
            d.comments.values().filter_map(|c| c.extensions.clone()).collect::<Vec<_>>()
        };
        let one = read(&inner, super::super::meta::MAX_COMMENT_EXTENSIONS).concat().len();
        assert!(one > 0, "the nested document keeps its list on its own");
        assert_eq!(read(&outer, super::super::meta::MAX_COMMENT_EXTENSIONS).len(), 3, "all three lists fit the whole budget");
        // What the first nested document kept is spent for the second.
        assert_eq!(read(&outer, 2 * one).len(), 2, "nested documents get no budget of their own");
    }
}
