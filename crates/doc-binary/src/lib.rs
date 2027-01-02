//! Reader and writer for the Word 97-2003 binary file format (`.doc`, [MS-DOC]), WordCraft's.
//!
//! [`read`] turns the bytes of a `.doc` file into a [`craft_wordmodel::Document`], and [`write()`]
//! turns a document into a Word 97-2003 `.doc` file (the `write` module lists what it keeps).
//! Both follow the public specification ([MS-DOC], Word (.doc) Binary File Format, Microsoft Open
//! Specifications). The reader, like the other Craft parsers, is lenient by design (unknown
//! structures are skipped, bad numbers fall back to defaults) and bounded (stream sizes, piece
//! counts and property counts are capped), so hostile input yields an error or a best-effort
//! document, never a panic.
//!
//! Word 6.0/95 files, which that specification does not cover, are read by `word6` from their
//! observed layout: their text, formatting and tables so far.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
// The code came from an app whose lints allow this.
#![allow(clippy::type_complexity)]

#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct ReadmeExamples;

mod crypt;
mod drawing;
mod fib;
mod fkp;
mod fmt;
mod list;
mod media;
mod metadata;
mod notes;
mod officeart;
mod piece;
mod rmark;
mod sections;
mod sprm;
mod stsh;
mod table;
mod word6;
mod write;

pub use write::write;

use std::sync::Arc;

use craft_wordmodel::link::hyperlink_target;
use craft_wordmodel::para::InlineObject;
use craft_wordmodel::para::NoteKind;
use craft_wordmodel::para::Paragraph;
use craft_wordmodel::para::Run;
use craft_wordmodel::props::CharProps;
use craft_wordmodel::props::NumRef;
use craft_wordmodel::section::HeaderSet;
use craft_wordmodel::styles::StyleSheet;
use craft_wordmodel::{Document, PartKind};

use fkp::Bins;
use piece::{PieceTable, PrmRef};
use sprm::Prl;
use table::ParaOut;

/// Largest stream we materialise (bytes); the engine already caps whole files at 2 GB.
const MAX_STREAM: u64 = 1 << 30;
/// Most header/footer parts we create (matches the docx reader's cap).
const MAX_PARTS: usize = 50_000;
/// Default for [`Limits::max_chars`]: the most characters materialised across every story walk
/// of one document (body, headers, notes, text boxes) by [`read`]. The working budget is also
/// tied to the WordDocument stream (see [`Limits`]); this caps even a maximal stream. A caller
/// of [`read_with_limits`] may set a higher value.
const MAX_TOTAL_CHARS: u64 = 64 << 20;
/// Default for [`Limits::max_paragraphs`]: the most paragraph and cell marks across every story
/// walk of one document that [`read`] allows (a caller of [`read_with_limits`] may set a higher
/// value, and then the figures below grow with it). The character
/// budget does not see them: a mark is one byte of the file but about 1 KB of document, so a
/// file of nothing but marks would grow memory about a thousand times faster than its size.
/// The cap bounds a flood to about 2 GB while reading (about 4 GB at the very cap, when the
/// blocks are assembled). Past it the read fails with [`DocbinError::Limit`]. Real documents stay far below it:
/// 50 paragraphs on each of 10,000 pages is 500,000, and a 10,000-page one-column table (46
/// rows, each a cell mark plus a row mark) is about 920,000.
const MAX_PARAGRAPHS: usize = 2_000_000;
/// Bytes of repeated work per document beyond the text itself: piece Prm grpprls (Prcs, up
/// to 64 KB each) interpreted (#3692), hyperlink targets (#3708), picture alt text (#3709)
/// and floating objects (#3710) copied into every run or anchor, and bookmarks copied into
/// every walk of their story (#1818; a header is walked once per section). Past it Prms are
/// skipped, copied strings left empty and floating objects and bookmarks dropped, each kind
/// logged once a document ([`Work::log`]).
const MAX_WORK: u64 = 64 << 20;

/// What the [`MAX_WORK`] budget pays for, and leaves out once it is spent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Cost {
    /// A piece's Prm grpprl: past the budget the piece keeps its CHPX formatting only.
    Formatting,
    /// A hyperlink target copied into a run of its result: past it the text is kept, unlinked.
    LinkTarget,
    /// A picture's alt text copied into an anchor: past it the picture has none.
    AltText,
    /// A floating object copied into its anchor: past it the object is left out.
    FloatingObject,
    /// A bookmark's start and end copied into a story walk: past it the bookmark is left out
    /// and its text kept.
    Bookmark,
}

impl Cost {
    const ALL: [Cost; 5] = [Cost::Formatting, Cost::LinkTarget, Cost::AltText, Cost::FloatingObject, Cost::Bookmark];

    /// What is left out, for the log.
    fn left_out(self) -> &'static str {
        match self {
            Cost::Formatting => "some text keeps only part of its formatting",
            Cost::LinkTarget => "some hyperlinks' text is kept without its link",
            Cost::AltText => "some pictures are left without their alt text",
            Cost::FloatingObject => "some floating shapes and pictures are left out",
            Cost::Bookmark => "some bookmarks are left out",
        }
    }
}

/// One document's [`MAX_WORK`] budget, and what it has left out (each kind logged once when
/// the document has been read, [`Work::log`]).
struct Work {
    left: std::cell::Cell<u64>,
    dropped: std::cell::Cell<[bool; Cost::ALL.len()]>,
}

impl Work {
    fn new(budget: u64) -> Self {
        Work { left: std::cell::Cell::new(budget), dropped: std::cell::Cell::new([false; Cost::ALL.len()]) }
    }

    /// Spends `cost` bytes on `what`: false (and `what` noted as left out) when they aren't left.
    fn charge(&self, cost: u64, what: Cost) -> bool {
        match self.left.get().checked_sub(cost) {
            Some(left) => {
                self.left.set(left);
                true
            }
            None => {
                let mut dropped = self.dropped.get();
                if let Some(d) = Cost::ALL.iter().position(|c| *c == what).and_then(|i| dropped.get_mut(i)) {
                    *d = true;
                }
                self.dropped.set(dropped);
                false
            }
        }
    }

    /// The kinds of work left out so far, in [`Cost::ALL`] order.
    fn dropped(&self) -> Vec<Cost> {
        Cost::ALL.iter().zip(self.dropped.get()).filter(|(_, d)| *d).map(|(c, _)| *c).collect()
    }

    /// Logs one warning for each kind left out.
    fn log(&self) {
        let dropped = self.dropped();
        for c in &dropped {
            log::warn!(".doc: the document repeats more than WordCraft copies ({MAX_WORK} bytes): {}", c.left_out());
        }
        #[cfg(test)]
        LAST_DROPPED.with(|d| *d.borrow_mut() = dropped);
    }
}

#[cfg(test)]
thread_local! {
    /// What the last document read on this thread left out for the work budget ([`Work::log`]).
    static LAST_DROPPED: std::cell::RefCell<Vec<Cost>> = const { std::cell::RefCell::new(Vec::new()) };
}
/// `sprmCPicLocation`: the fc of a picture in the Data stream.
const C_PIC_LOCATION: u16 = 0x6A03;
/// `sprmCSymbol`: the record font and character of a symbol character ([MS-DOC] §2.6.1); the
/// text stream holds the placeholder U+0028 at its position.
const C_SYMBOL: u16 = 0x6A09;
/// `sprmPIlvl` / `sprmPIlfo`: the paragraph's list level and list.
const P_ILVL: u16 = 0x260A;
const P_ILFO: u16 = 0x460B;

/// Errors from reading a Word 97-2003 binary file.
#[derive(Debug, thiserror::Error, Clone, PartialEq)]
pub enum DocbinError {
    /// The bytes are not a readable compound file (OLE2/CFB container).
    #[error("not a Word document (compound file): {0}")]
    Container(String),
    /// The compound file is readable but is not a Word 97-2003 document.
    #[error("not a Word 97-2003 document: {0}")]
    NotWord(String),
    /// The document is password-protected and no password was given.
    #[error("this document is protected with a password")]
    PasswordRequired,
    /// The password does not open the document.
    #[error("the password is incorrect")]
    WrongPassword,
    /// The document is encrypted in a way WordCraft can't read (AES, an external provider, an
    /// unknown header).
    #[error("encrypted document: {0}")]
    Encryption(String),
    /// The input exceeds a safety limit (stream size, piece count…).
    #[error("limit exceeded: {0}")]
    Limit(String),
    /// A structure is malformed beyond recovery.
    #[error("malformed document: {0}")]
    Malformed(String),
}

/// Is this `.doc` password-protected (XOR obfuscation, RC4 or RC4 CryptoAPI)? False for
/// anything that is not a readable Word 97-2003 file.
pub fn is_encrypted(bytes: &[u8]) -> bool {
    let Ok(comp) = open_container(bytes) else { return false };
    stream(&comp, "WordDocument").ok().flatten().is_some_and(|w| fib::peek_encryption(&w).is_some())
}

/// Open the compound file around a `.doc` with `craft-cfb`, which bounds the directory and the
/// streams it reads.
fn open_container(bytes: &[u8]) -> Result<craft_cfb::CompoundFile<'_>, DocbinError> {
    craft_cfb::CompoundFile::open_with(bytes, craft_cfb::Limits { max_stream_size: MAX_STREAM, ..craft_cfb::Limits::default() })
        .map_err(|e| DocbinError::Container(e.to_string()))
}

/// Caps on what one `.doc` read may materialise.
///
/// The character budget is also capped at twice the `WordDocument` stream size so an aliased
/// piece or story table cannot multiply a small stream past that limit either. Exceeding either
/// limit fails the read with [`DocbinError::Limit`] instead of returning truncated text.
///
/// [`Limits::default`] gives the ceilings [`read`] uses. [`read_with_limits`] takes any values,
/// so a caller may raise the caps above those defaults.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// Most characters materialised across every story walk (body, headers, notes, text boxes).
    pub max_chars: u64,
    /// Most paragraph and cell marks across every story walk.
    pub max_paragraphs: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self { max_chars: MAX_TOTAL_CHARS, max_paragraphs: MAX_PARAGRAPHS }
    }
}

/// Read a `.doc` (Word 97-2003 binary) file into a [`Document`]. A password-protected file
/// gives [`DocbinError::PasswordRequired`]; see [`read_with_password`].
pub fn read(bytes: &[u8]) -> Result<Document, DocbinError> {
    read_with_password(bytes, None)
}

/// [`read`] for a file that may be password-protected: it is checked against the file's stored
/// verifier ([`DocbinError::WrongPassword`] when it does not match) and then decrypted. The
/// password is ignored for an unprotected file.
pub fn read_with_password(bytes: &[u8], password: Option<&str>) -> Result<Document, DocbinError> {
    read_with_limits(bytes, password, Limits::default())
}

/// [`read_with_password`] with caller-chosen [`Limits`]. The caps are not clamped to the
/// defaults, so a caller may raise them above what [`read`] allows.
pub fn read_with_limits(bytes: &[u8], password: Option<&str>, limits: Limits) -> Result<Document, DocbinError> {
    let comp = open_container(bytes)?;
    let mut word = stream(&comp, "WordDocument")?.ok_or_else(|| DocbinError::NotWord("no WordDocument stream".into()))?;
    if word.len() as u64 > MAX_STREAM {
        return Err(DocbinError::Limit(format!("WordDocument stream is {} bytes", word.len())));
    }
    if word6::is_word6(&word) {
        return read_word6(&comp, &word, limits);
    }
    let enc = fib::peek_encryption(&word);
    // The FIB names the Table stream (0Table or 1Table); fall back to whichever exists,
    // since files written by other writers sometimes carry the wrong bit.
    let which = if let Some(e) = enc { e.which_tbl_stm } else { fib::Fib::parse(&word)?.which_tbl_stm };
    let named = if which { "1Table" } else { "0Table" };
    let other = if which { "0Table" } else { "1Table" };
    let mut table = match stream(&comp, named)? {
        Some(t) => t,
        None => stream(&comp, other)?.unwrap_or_default(),
    };
    if table.len() as u64 > MAX_STREAM {
        return Err(DocbinError::Limit(format!("Table stream is {} bytes", table.len())));
    }
    let mut data = stream(&comp, "Data")?.unwrap_or_default();
    if data.len() as u64 > MAX_STREAM {
        return Err(DocbinError::Limit(format!("Data stream is {} bytes", data.len())));
    }
    if let Some(e) = enc {
        // Verify the password first; only then is anything decrypted.
        let password = password.ok_or(DocbinError::PasswordRequired)?;
        let cipher = crypt::Cipher::open(e.flags, e.lkey, &table, password)?;
        cipher.decrypt_word(&mut word);
        cipher.decrypt_table(&mut table);
        cipher.decrypt_data(&mut data);
    }
    let fib = fib::Fib::parse(&word)?;

    // The piece table locates every character in the WordDocument stream.
    let (fc_clx, lcb_clx) =
        fib.pair(fib::pair::CLX).filter(|(_, lcb)| *lcb > 0).ok_or_else(|| DocbinError::Malformed("the FIB has no piece table (Clx)".into()))?;
    let pieces = piece::PieceTable::parse(&table, fc_clx, lcb_clx)?;

    // Styles, fonts and the formatting bin tables; each is optional in broken files.
    let fonts = fib.pair(fib::pair::STTBF_FFN).map(|(f, l)| stsh::fonts(&table, f, l)).unwrap_or_default();
    let raw_styles = match fib.pair(fib::pair::STSHF) {
        Some((f, l)) => stsh::parse(&table, f, l)?,
        None => Vec::new(),
    };
    let standard_fonts = fib.pair(fib::pair::STSHF).map(|(f, l)| stsh::standard_fonts(&table, f, l)).unwrap_or_default();
    let chpx_bins = match fib.pair(fib::pair::PLCF_BTE_CHPX) {
        Some((f, l)) => Bins::parse(&table, f, l)?,
        None => Bins::parse(&[], 0, 0)?,
    };
    let papx_bins = match fib.pair(fib::pair::PLCF_BTE_PAPX) {
        Some((f, l)) => Bins::parse(&table, f, l)?,
        None => Bins::parse(&[], 0, 0)?,
    };

    let mut doc = Document::new();
    // Word opens Word 97-2003 files in compatibility mode 11 (Word 2003); the model's default
    // 15 would apply Word 2013+ justification and line-breaking rules to them.
    doc.settings.compat_mode = Some(11);
    if let Some(core) = metadata::read(&comp) {
        doc.core = core;
    }
    doc.body.clear();
    doc.styles = Arc::new(fmt::stylesheet(&raw_styles, &fonts, standard_fonts));
    doc.numbering = Arc::new(list::parse(&table, &fib, &fonts));
    let sheet: StyleSheet = StyleSheet::clone(&doc.styles);
    let revs = rmark::Revisions::new(&table, &fib);
    let sects = sections::parse(&word, &table, &fib, &revs);
    let stories = sections::header_stories(&table, &fib);
    // Subdocument layout in the CP space: main document, footnotes, headers, comments,
    // endnotes, text boxes, header text boxes.
    // Story ranges from the Table stream are hostile: each is clamped to its subdocument's
    // length here and to the last piece's CP inside `walk`.
    let ftn_base = fib.ccp.text;
    let hdd_base = fib.ccp.text.saturating_add(fib.ccp.ftn);
    let edn_base = hdd_base.saturating_add(fib.ccp.hdd).saturating_add(fib.ccp.atn);
    let mut pics = media::Pictures::for_input(word.len().saturating_add(data.len()));
    // Every materialised character comes from at least one byte of the WordDocument stream, so a
    // legitimate document's total text (body plus every header, footnote and text box, each read
    // once) cannot exceed its stream. A hostile piece or story table that aliases the same bytes
    // many times can, so the walk is held to twice the stream's size — generous for real files,
    // tight against aliasing — and never past `limits.max_chars`.
    let chars = CharBudget::new(word.len(), limits.max_chars);
    let work = Work::new(MAX_WORK);
    let paragraphs = ParaBudget::new(limits.max_paragraphs);
    // Bookmark CPs are in the whole document's CP space, so every story walk gets them and
    // emits those in its own range: a header's bookmarks lie in the header subdocument.
    let marks = notes::parse_bookmarks(&table, &fib);

    let ctx = WalkCtx {
        word: &word,
        data: &data,
        pieces: &pieces,
        chpx_bins: &chpx_bins,
        papx_bins: &papx_bins,
        fonts: &fonts,
        raw_styles: &raw_styles,
        sheet: &sheet,
        notes: &[],
        marks: &marks,
        drawn: &[],
        sect_ends: &[],
        chars: &chars,
        paragraphs: &paragraphs,
        work: &work,
        revs: &revs,
    };

    // Drawings: text box stories become parts first, then the floating shapes and pictures
    // anchored in the main document and the headers, found by their anchor CP while walking.
    let txbx_base = edn_base.saturating_add(fib.ccp.edn);
    let hdr_txbx_base = txbx_base.saturating_add(fib.ccp.txbx);
    let art = fib
        .pair(fib::pair::DGG_INFO)
        .and_then(|(f, l)| table.get(f as usize..(f as usize).saturating_add(l as usize)))
        .map(officeart::content)
        .unwrap_or_default();
    let mut tb_stories = std::collections::HashMap::new();
    for (pair, base, len) in [(fib::pair::PLCF_TXBX_TXT, txbx_base, fib.ccp.txbx), (fib::pair::PLCF_HDR_TXBX_TXT, hdr_txbx_base, fib.ccp.hdr_txbx)] {
        for (spid, ab) in drawing::textbox_stories(&table, fib.pair(pair)) {
            let Some((a, b)) = story(base, len, ab) else { continue };
            if doc.parts.len() >= MAX_PARTS || tb_stories.contains_key(&spid) {
                continue;
            }
            let blocks = story_blocks(&ctx, a, b, &mut pics)?;
            tb_stories.insert(spid, doc.add_part(PartKind::TextBox, blocks));
        }
    }
    let build = drawing::Build { bstore: &art.bstore, delay: &word, stories: &tb_stories };
    let mut drawn = drawing::anchors(&table, fib.pair(fib::pair::PLC_SPA_MOM), 0, &art.main, &build, &mut pics);
    drawn.extend(drawing::anchors(&table, fib.pair(fib::pair::PLC_SPA_HDR), hdd_base, &art.header, &build, &mut pics));
    drawn.sort_by_key(|(cp, _)| *cp);
    let ctx = WalkCtx { drawn: &drawn, ..ctx };

    // Header and footer parts: skip the six separator stories, then six stories per section
    // in the order even header, odd (default) header, even footer, odd (default) footer,
    // first header, first footer. Empty stories inherit from the previous section.
    let mut hf_ids: Vec<(usize, usize, u32)> = Vec::new();
    for si in 0..sects.len() {
        for k in 0..6usize {
            let Some(&ab) = stories.get(6 + si * 6 + k) else { break };
            let Some((a, b)) = story(hdd_base, fib.ccp.hdd, ab) else { continue };
            if doc.parts.len() >= MAX_PARTS {
                continue;
            }
            let kind = match k {
                0 | 1 | 4 => PartKind::Header,
                _ => PartKind::Footer,
            };
            let blocks = header_story_blocks(&ctx, a, b, &mut pics)?;
            if !blocks.is_empty() {
                let id = doc.add_part(kind, blocks);
                hf_ids.push((si, k, id));
            }
        }
    }

    // Footnote and endnote stories: each text range becomes a part; the reference CPs then
    // link to the part ids during the main walk.
    let mut note_links: Vec<(u32, NoteKind, u32)> = Vec::new();
    for (cp, ab) in notes::parse_notes(&table, &fib, fib::pair::PLCF_FND_REF, fib::pair::PLCF_FND_TXT) {
        let Some((a, b)) = story(ftn_base, fib.ccp.ftn, ab) else { continue };
        let blocks = story_blocks(&ctx, a, b, &mut pics)?;
        if !blocks.is_empty() && doc.parts.len() < MAX_PARTS {
            let id = doc.add_part(PartKind::Footnote, blocks);
            note_links.push((cp, NoteKind::Footnote, id));
        }
    }
    for (cp, ab) in notes::parse_notes(&table, &fib, fib::pair::PLCF_END_REF, fib::pair::PLCF_END_TXT) {
        let Some((a, b)) = story(edn_base, fib.ccp.edn, ab) else { continue };
        let blocks = story_blocks(&ctx, a, b, &mut pics)?;
        if !blocks.is_empty() && doc.parts.len() < MAX_PARTS {
            let id = doc.add_part(PartKind::Endnote, blocks);
            note_links.push((cp, NoteKind::Endnote, id));
        }
    }
    // Sorted so the main walk finds each reference by binary search.
    note_links.sort_by_key(|(cp, _, _)| *cp);
    let mut sect_ends: Vec<u32> = sects.iter().map(|s| s.end_cp).collect();
    sect_ends.sort_unstable();
    let ctx = WalkCtx { notes: &note_links, sect_ends: &sect_ends, ..ctx };

    // Sections: each section's properties attach to the paragraph that ends it (its story of
    // header/footer parts included); the section reaching the end of the text is the final one.
    let mut paras = walk(&ctx, 0, fib.ccp.text, &mut pics);
    ctx.check_budgets()?;
    // The first paragraph ending at each CP, found once rather than by a scan per section.
    let mut ending: std::collections::HashMap<u32, usize> = std::collections::HashMap::new();
    for (i, p) in paras.iter().enumerate() {
        ending.entry(p.end_cp).or_insert(i);
    }
    let last = sects.last().map(|s| s.props.clone());
    for (si, sec) in sects.iter().enumerate() {
        let mut props = sec.props.clone();
        let id_of = |k: usize| hf_ids.iter().find(|(s, kk, _)| *s == si && *kk == k).map(|(_, _, id)| *id);
        props.headers = HeaderSet { even: id_of(0), default: id_of(1), first: id_of(4) };
        props.footers = HeaderSet { even: id_of(2), default: id_of(3), first: id_of(5) };
        let is_final = si + 1 == sects.len() || sec.end_cp >= fib.ccp.text;
        if is_final {
            continue; // handled below through `last`
        }
        if let Some(p) = ending.get(&sec.end_cp).and_then(|&i| paras.get_mut(i)) {
            p.para.section = Some(Box::new(props));
        }
    }
    if let Some(mut l) = last {
        let si = sects.len().saturating_sub(1);
        let id_of = |k: usize| hf_ids.iter().find(|(s, kk, _)| *s == si && *kk == k).map(|(_, _, id)| *id);
        l.headers = HeaderSet { even: id_of(0), default: id_of(1), first: id_of(4) };
        l.footers = HeaderSet { even: id_of(2), default: id_of(3), first: id_of(5) };
        doc.last_section = l;
    }

    doc.media.extend(pics.media);
    doc.revisions = revs.take();
    doc.body = table::assemble(paras);
    doc.ensure_nonempty();
    work.log();
    Ok(doc)
}

/// Read a Word 6.0/95 file ([`word6`]): its main text, with its character and paragraph
/// formatting and table rows translated to Word 97 sprms, through the same walk as a Word 97 file.
/// Its paragraph styles are read too; character styles and the other stories are not yet, and a
/// section mark reads as a page break.
fn read_word6(comp: &craft_cfb::CompoundFile<'_>, word: &[u8], limits: Limits) -> Result<Document, DocbinError> {
    let fib = word6::Fib6::parse(word)?;
    let content = word6::content(word, &fib)?;
    let mut doc = Document::new();
    // Word opens these files in compatibility mode 11 too.
    doc.settings.compat_mode = Some(11);
    if let Some(core) = metadata::read(comp) {
        doc.core = core;
    }
    doc.body.clear();
    // The paragraph styles, built as for Word 97 files from their translated formatting.
    doc.styles = Arc::new(fmt::stylesheet(&content.styles, &content.fonts, stsh::StandardFonts::default()));
    let sheet: StyleSheet = StyleSheet::clone(&doc.styles);
    // As for Word 97 files: the text read can't exceed twice the stream, nor `limits.max_chars`.
    let chars = CharBudget::new(word.len(), limits.max_chars);
    let work = Work::new(MAX_WORK);
    let paragraphs = ParaBudget::new(limits.max_paragraphs);
    let mut pics = media::Pictures::for_input(word.len());
    let revs = rmark::Revisions::none();
    let ctx = WalkCtx {
        word,
        data: &[],
        pieces: &content.pieces,
        chpx_bins: &content.chpx,
        papx_bins: &content.papx,
        fonts: &content.fonts,
        raw_styles: &content.styles,
        sheet: &sheet,
        notes: &[],
        marks: &[],
        drawn: &[],
        sect_ends: &[],
        chars: &chars,
        paragraphs: &paragraphs,
        work: &work,
        revs: &revs,
    };
    let paras = walk(&ctx, 0, fib.ccp_text, &mut pics);
    ctx.check_budgets()?;
    doc.body = table::assemble(paras);
    doc.ensure_nonempty();
    work.log();
    Ok(doc)
}

/// Walks one story into blocks. A walk that spent a shared budget is refused before its partial
/// list is assembled, so a flood does not build blocks it will throw away.
fn story_blocks(ctx: &WalkCtx<'_>, a: u32, b: u32, pics: &mut media::Pictures) -> Result<craft_wordmodel::Blocks, DocbinError> {
    let paras = walk(ctx, a, b, pics);
    ctx.check_budgets()?;
    Ok(table::assemble(paras))
}

/// A header or footer story's blocks without its guard paragraph mark. [MS-DOC] 2.3.3: a
/// non-empty header story ends with a paragraph mark that only separates it from the next story
/// and is not part of its contents, so a one-line header is stored as `text\r\r`. Laid out, the
/// guard would add an empty paragraph to every header and footer and push the body down when
/// the header reaches past the top margin (#5922).
///
/// Only an empty last paragraph after an ordinary one is dropped: a story that is nothing but a
/// mark stays a part (an empty header, not one linked to the previous section), and a mark right
/// after a table row stays the paragraph that closes the table.
fn header_story_blocks(ctx: &WalkCtx<'_>, a: u32, b: u32, pics: &mut media::Pictures) -> Result<craft_wordmodel::Blocks, DocbinError> {
    let mut paras = walk(ctx, a, b, pics);
    ctx.check_budgets()?;
    let outside_table = |p: &table::ParaOut| p.row.as_ref().is_none_or(|r| !r.in_table && !r.ttp && !r.cell_mark);
    // Bookmark boundaries at the guard's CP sit in the guard paragraph as U+FFFC objects. They
    // do not make it content: they move to the previous paragraph, so the bookmark keeps its
    // range, and the guard goes.
    let is_mark = |o: &InlineObject| matches!(o, InlineObject::BookmarkStart { .. } | InlineObject::BookmarkEnd { .. });
    if let [.., prev, last] = paras.as_slice() {
        let only_marks = last.para.objects.iter().all(is_mark)
            && last.para.text.chars().count() == last.para.objects.len()
            && last.para.text.chars().all(|c| c == '\u{FFFC}');
        let guard = outside_table(last) && only_marks && last.para.section.is_none();
        if guard
            && outside_table(prev)
            && let Some(last) = paras.pop()
            && let Some(prev) = paras.last_mut()
        {
            for run in last.para.runs {
                match prev.para.runs.last_mut() {
                    Some(r) if r.props == run.props => r.len += run.len,
                    _ => prev.para.runs.push(run),
                }
            }
            prev.para.text.push_str(&last.para.text);
            prev.para.objects.extend(last.para.objects);
        }
    }
    Ok(table::assemble(paras))
}

/// A story's CP range `[a, b)`, relative to a subdocument starting at `base` with `len`
/// CPs, as absolute CPs clamped to that subdocument; `None` when empty.
fn story(base: u32, len: u32, (a, b): (u32, u32)) -> Option<(u32, u32)> {
    let (a, b) = (a.min(len), b.min(len));
    if b <= a {
        return None;
    }
    Some((base.checked_add(a)?, base.checked_add(b)?))
}

/// Everything the walker needs besides its CP range.
struct WalkCtx<'a> {
    word: &'a [u8],
    data: &'a [u8],
    pieces: &'a PieceTable,
    chpx_bins: &'a Bins,
    papx_bins: &'a Bins,
    fonts: &'a [String],
    raw_styles: &'a [stsh::RawStyle],
    sheet: &'a StyleSheet,
    /// (reference CP in the main document, kind, part id) for notes.
    notes: &'a [(u32, NoteKind, u32)],
    /// Bookmark boundaries (CPs in the whole document, every story), sorted for a sequential walk.
    marks: &'a [(u32, notes::Mark)],
    /// Floating shapes and pictures by anchor CP (absolute), sorted.
    drawn: &'a [(u32, InlineObject)],
    /// Where sections end (main-document CPs, sorted): the section mark (0x0C) just before
    /// each ends the section's last paragraph, it isn't a page break inside it.
    sect_ends: &'a [u32],
    /// Characters still allowed across every story walk of this document. Story ranges (headers,
    /// footnotes, text boxes) are hostile and can each span a whole subdocument, so thousands of
    /// them could otherwise materialise the same text thousands of times; this bounds the total.
    chars: &'a CharBudget,
    /// Paragraph and cell marks still allowed across every story walk ([`Limits::max_paragraphs`]).
    paragraphs: &'a ParaBudget,
    /// Repeated-work bytes left ([`MAX_WORK`]), and what they left out.
    work: &'a Work,
    /// Tracked insertions and deletions met so far.
    revs: &'a rmark::Revisions,
}

impl WalkCtx<'_> {
    fn check_budgets(&self) -> Result<(), DocbinError> {
        if self.paragraphs.exceeded.get() {
            return Err(self.paragraphs.limit_error());
        }
        if self.chars.exceeded.get() {
            return Err(self.chars.limit_error());
        }
        Ok(())
    }
}

/// Characters still allowed across every story walk of this document, and whether a walk ran into
/// the end of them (the read then fails with [`DocbinError::Limit`]).
struct CharBudget {
    left: std::cell::Cell<u64>,
    exceeded: std::cell::Cell<bool>,
    cap: u64,
    aliased: bool,
}

impl CharBudget {
    fn new(word_len: usize, max_chars: u64) -> Self {
        let stream_cap = (word_len as u64).saturating_mul(2);
        let aliased = stream_cap <= max_chars;
        let cap = stream_cap.min(max_chars);
        Self { left: std::cell::Cell::new(cap), exceeded: std::cell::Cell::new(false), cap, aliased }
    }

    /// Spends one character; false (and the overrun noted) when none are left.
    fn spend(&self) -> bool {
        match self.left.get().checked_sub(1) {
            Some(left) => {
                self.left.set(left);
                true
            }
            None => {
                self.exceeded.set(true);
                false
            }
        }
    }

    fn limit_error(&self) -> DocbinError {
        if self.aliased {
            DocbinError::Limit(format!("the document's text repeats more than {} characters", self.cap))
        } else {
            DocbinError::Limit(format!("the document has more than {} characters", self.cap))
        }
    }
}

/// The paragraph and cell marks still allowed in this document, and whether a walk ran into
/// the end of them (the read then fails).
struct ParaBudget {
    left: std::cell::Cell<usize>,
    exceeded: std::cell::Cell<bool>,
    cap: usize,
}

impl ParaBudget {
    fn new(max_paragraphs: usize) -> Self {
        Self { left: std::cell::Cell::new(max_paragraphs), exceeded: std::cell::Cell::new(false), cap: max_paragraphs }
    }

    /// Spends one mark; false (and the overrun noted) when none are left.
    fn spend(&self) -> bool {
        match self.left.get().checked_sub(1) {
            Some(left) => {
                self.left.set(left);
                true
            }
            None => {
                self.exceeded.set(true);
                false
            }
        }
    }

    fn limit_error(&self) -> DocbinError {
        DocbinError::Limit(format!("the document has more than {} paragraphs and table cells", self.cap))
    }
}

/// State while assembling one paragraph from per-CP formatting.
#[derive(Default)]
struct ParaBuild {
    text: String,
    runs: Vec<Run>,
    props: craft_wordmodel::props::ParaProps,
    mark: CharProps,
    /// Which resolved formatting ([`FmtState::generation`]) the last character came from, while
    /// the last run is still the one it extended: the same generation means equal properties.
    run_gen: Option<u64>,
    /// Inline objects, each anchored at a U+FFFC pushed into `text`.
    objects: Vec<InlineObject>,
}

impl ParaBuild {
    fn push(&mut self, c: char, props: CharProps) {
        self.run_gen = None;
        let len = c.len_utf8();
        match self.runs.last_mut() {
            Some(r) if r.props == props => r.len += len,
            _ => self.runs.push(Run { len, props }),
        }
        self.text.push(c);
    }

    /// [`ParaBuild::push`] for properties that are resolved once and shared by many characters:
    /// they are cloned only when a run starts, and not even compared while `generation` stays
    /// the same.
    fn push_shared(&mut self, c: char, props: &CharProps, generation: u64) {
        let len = c.len_utf8();
        match self.runs.last_mut() {
            Some(r) if self.run_gen == Some(generation) || r.props == *props => r.len += len,
            _ => self.runs.push(Run { len, props: props.clone() }),
        }
        self.run_gen = Some(generation);
        self.text.push(c);
    }

    /// Append `c` to the current run, whose properties the caller knows it matches.
    fn extend(&mut self, c: char) {
        if let Some(r) = self.runs.last_mut() {
            r.len += c.len_utf8();
        }
        self.text.push(c);
    }
}

impl ParaBuild {
    /// Emit a bookmark boundary at the current position: its U+FFFC anchor with
    /// default properties, then the boundary object.
    fn push_mark(&mut self, obj: InlineObject) {
        self.push('\u{FFFC}', CharProps::default());
        self.objects.push(obj);
    }

    /// Emit an inline object at the current position: its U+FFFC anchor, carrying
    /// the object's own anchor properties, then the object itself.
    fn push_object(&mut self, obj: InlineObject, props: CharProps) {
        self.push('\u{FFFC}', props);
        self.objects.push(obj);
    }
}

/// One story walk's bookmark boundaries: only those in its own range, since the CPs are in the
/// whole document's CP space and those before the range belong to earlier stories.
struct MarkWalk<'a> {
    marks: std::iter::Peekable<std::slice::Iter<'a, (u32, notes::Mark)>>,
    /// Bookmarks this walk started and has not ended, by name. A story's last CP is the next
    /// one's first, so an end found there closes a bookmark of the story before and is left out;
    /// what is still open when the walk stops is closed at its end ([`MarkWalk::close_open`]).
    open: std::collections::BTreeMap<&'a str, usize>,
    /// Pays for each bookmark copied ([`Cost::Bookmark`]).
    work: &'a Work,
}

impl<'a> MarkWalk<'a> {
    fn new(marks: &'a [(u32, notes::Mark)], cp_start: u32, work: &'a Work) -> Self {
        let first = marks.partition_point(|(mcp, _)| *mcp < cp_start);
        MarkWalk { marks: marks[first..].iter().peekable(), open: std::collections::BTreeMap::new(), work }
    }

    /// Emit the boundaries up to `cp` as inline objects. `<=` so a boundary inside a skipped
    /// stretch is still emitted (late) rather than blocking every later one.
    ///
    /// A start is charged for itself and its end together, so a start emitted always has its
    /// end paid for; a start the budget refuses is not opened, and its end is then left out too.
    ///
    /// With an open field result the boundaries are buffered with it instead of
    /// going into `pb` ([`FieldResult::push_mark`]): the result's content is only
    /// emitted when the field ends or crosses a paragraph mark, and a boundary
    /// emitted into `pb` here would land ahead of the content it belongs inside.
    fn emit_through(&mut self, cp: u32, pb: &mut ParaBuild, mut result: Option<&mut FieldResult>) {
        while let Some((_, m)) = self.marks.next_if(|(mcp, _)| *mcp <= cp) {
            let obj = match m {
                notes::Mark::Start(name) => {
                    let pair = 2 * (std::mem::size_of::<InlineObject>() + name.len()) as u64;
                    if !self.work.charge(pair, Cost::Bookmark) {
                        continue;
                    }
                    *self.open.entry(name.as_str()).or_default() += 1;
                    InlineObject::BookmarkStart { name: name.clone() }
                }
                notes::Mark::End(name) => match self.open.get_mut(name.as_str()) {
                    Some(n) if *n > 0 => {
                        *n -= 1;
                        InlineObject::BookmarkEnd { name: name.clone() }
                    }
                    _ => continue,
                },
            };
            match &mut result {
                Some(r) => r.push_mark(obj),
                None => pb.push_mark(obj),
            }
        }
    }

    /// Ends every bookmark this walk started and did not end, at the end of the walk's text:
    /// in `pb` when it holds text, else in the last paragraph that is not an empty row-end
    /// mark. A walk can stop before an end: at the story's last CP (an end there is the next
    /// story's first), or early when the character budget is spent. The ends were paid for
    /// with their starts.
    ///
    /// An empty row-end (TTP) mark only terminates its row; text in it would make
    /// [`table::assemble`] read it as one more cell, so the ends go into the cell before it.
    fn close_open(self, pb: &mut ParaBuild, out: &mut [ParaOut]) {
        let ends = self.open.into_iter().flat_map(|(name, n)| std::iter::repeat_n(name, n));
        let row_end = |p: &ParaOut| p.para.text.is_empty() && p.row.as_ref().is_some_and(|r| r.ttp);
        let last = out.iter_mut().rev().find(|p| !row_end(p)).filter(|_| pb.text.is_empty());
        let (text, runs, objects) = match last {
            Some(p) => (&mut p.para.text, &mut p.para.runs, &mut p.para.objects),
            None => (&mut pb.text, &mut pb.runs, &mut pb.objects),
        };
        for name in ends {
            match runs.last_mut() {
                Some(r) if r.props == CharProps::default() => r.len += '\u{FFFC}'.len_utf8(),
                _ => runs.push(Run { len: '\u{FFFC}'.len_utf8(), props: CharProps::default() }),
            }
            text.push('\u{FFFC}');
            objects.push(InlineObject::BookmarkEnd { name: name.to_string() });
        }
    }
}

/// Walk a CP range, splitting paragraphs at 0x0D/0x07 marks, applying the direct character
/// formatting of each CP and the paragraph formatting of each mark. Works for the main
/// document and for any subdocument range (headers, footers, notes…). Field characters,
/// note references, bookmarks and inline pictures become inline objects; pictures go into
/// `pics`, which shares one media entry per Data-stream location.
///
/// The range is clamped to the last piece's CP, and unreadable stretches (gaps, truncated
/// pieces) are skipped a whole piece at a time, so the work is bounded by the text that
/// really exists, not by the CP numbers a file claims.
fn walk<'a>(ctx: &WalkCtx<'a>, cp_start: u32, cp_end: u32, pics: &mut media::Pictures) -> Vec<ParaOut> {
    let cp_end = cp_end.min(ctx.pieces.cp_end());
    let mut out = Vec::new();
    let mut pb = ParaBuild::default();
    let mut cp = cp_start;
    let mut marks = MarkWalk::new(ctx.marks, cp_start, ctx.work);
    // Field assembly state: instruction characters are swallowed, the result is kept until
    // the end character, then emitted as one object (hyperlinks keep their result text).
    let mut field: Option<FieldBuild> = None;
    let mut fmt = FmtState::default();
    while cp < cp_end {
        marks.emit_through(cp, &mut pb, field.as_mut().and_then(|f| f.sep.as_mut()));
        let (c, units) = match ctx.pieces.char_at(ctx.word, cp) {
            Ok(found) => found,
            Err(next) => {
                cp = next;
                continue;
            }
        };
        // Every real character counts against the document-wide budget; once it is spent, stop
        // and fail the read rather than returning truncated text.
        if !ctx.chars.spend() {
            break;
        }
        // A section mark (0x0C) at a section's end is that section's last paragraph mark.
        let section_mark = c == '\u{C}' && ctx.sect_ends.binary_search(&cp.saturating_add(1)).is_ok();
        match c {
            '\r' | '\u{7}' | '\u{C}' if c != '\u{C}' || section_mark => {
                if !ctx.paragraphs.spend() {
                    break;
                }
                // Paragraph mark: its PAPX covers the FC range of the paragraph it ends, so
                // querying at the mark's own FC finds that paragraph's properties.
                let fc_mark = ctx.pieces.fc_of_cp(cp).unwrap_or(0);
                let (istd, papx) = ctx.papx_bins.papx(ctx.word, fc_mark);
                // The Prm of the piece holding the mark adds its paragraph sprms after the PAPX's
                // ([MS-DOC] §2.4.6.1, step 5), as Word 6/95's fast saves record a paragraph change.
                let extra = prm_paragraph_sprms(ctx.pieces.piece_prm(cp), ctx.work);
                let combined;
                let papx: &[u8] = if extra.is_empty() {
                    papx
                } else {
                    // Re-framed from its Prls, so that a pad byte at its end can't swallow the
                    // first appended opcode.
                    let mut v: Vec<u8> = sprm::iter(papx).flat_map(|p| p.op.to_le_bytes().into_iter().chain(p.operand.iter().copied())).collect();
                    v.extend_from_slice(&extra);
                    combined = v;
                    &combined
                };
                if let Some(st) = ctx.raw_styles.get(istd as usize).filter(|s| !s.name.is_empty()) {
                    pb.props.style = Some(fmt::style_id(&st.name));
                }
                let mut row = table::decode_with_revs(papx, Some(ctx.revs));
                row.cell_mark = c == '\u{7}';
                // Only table marks keep their table context; a plain paragraph would carry
                // a `RowInfo` (about 300 bytes) it never uses.
                let row = row.is_table().then(|| Box::new(row));
                apply_para_sprms(&mut pb.props, papx, ctx.revs);
                let fc = ctx.pieces.fc_of_cp(cp).unwrap_or(0);
                let chpx = ctx.chpx_bins.chpx(ctx.word, fc);
                pb.mark = char_props_with_revs(chpx, ctx.pieces.piece_prm(cp), ctx.fonts, &CharProps::default(), ctx.work, ctx.revs);
                // A field result that crosses this mark keeps its text buffered until
                // the field ends, but its objects belong to this paragraph (before the
                // result buffered objects, they were emitted here): flush them now and
                // remember their anchors, so `finish_field` skips the anchors it no
                // longer owns. A bookmark boundary at or before a flushed object's
                // anchor belongs to this paragraph too — one at the anchor's end
                // closes over that object — so flush those boundaries alongside
                // their object; later boundaries stay buffered with the text.
                // A HYPERLINK result is the exception: its text becomes this
                // paragraph's own linked runs, so the whole buffered prefix — text,
                // boundaries, and objects in encounter order — is emitted here and
                // the field stays open for later paragraphs. Flushing only the
                // objects would strand a boundary pair whose text stayed buffered:
                // a bookmark covering only `a` beside a flushed picture would
                // collapse to an empty pair before the picture.
                if let Some(f) = field.as_mut() {
                    flush_field_at_paragraph_mark(&mut pb, f, ctx.work);
                }
                let done = std::mem::take(&mut pb);
                out.push(ParaOut {
                    para: Paragraph {
                        text: done.text,
                        runs: done.runs,
                        props: done.props,
                        mark: done.mark,
                        objects: done.objects,
                        ..Default::default()
                    },
                    end_cp: cp.saturating_add(1),
                    row,
                });
            }
            // Field begin/separator/end ([MS-DOC] §2.9.84 Plcfld).
            '\u{13}' => {
                match field.as_mut() {
                    Some(f) => {
                        f.depth = f.depth.saturating_add(1);
                    }
                    None => field = Some(FieldBuild { depth: 1, instr: String::new(), target: None, sep: None, anchor: anchor_props(ctx, cp) }),
                }
                cp = cp.saturating_add(1);
                continue;
            }
            '\u{14}' => {
                if let Some(f) = field.as_mut()
                    && f.depth == 1
                    && f.sep.is_none()
                {
                    f.sep = Some(FieldResult::default());
                    f.target = Some(hyperlink_target(f.instr.trim()));
                    if let Some(result) = f.sep.as_mut() {
                        result.skip_cached = matches!(f.target, Some(Some(_)));
                    }
                }
                cp = cp.saturating_add(1);
                continue;
            }
            '\u{15}' => {
                if let Some(mut f) = field.take() {
                    if f.depth > 1 {
                        f.depth -= 1;
                        field = Some(f);
                    } else {
                        finish_field(&mut pb, f, ctx.work);
                    }
                }
                cp = cp.saturating_add(1);
                continue;
            }
            '\u{1}' => {
                // Inline picture: the CHPX of the anchor carries sprmCPicLocation.
                let fc = ctx.pieces.fc_of_cp(cp).unwrap_or(0);
                let chpx = ctx.chpx_bins.chpx(ctx.word, fc);
                let fc_pic = pic_location(chpx);
                match fc_pic.and_then(|at| pics.get(ctx.data, at)) {
                    Some(p) => {
                        // Every anchor of a picture gets its own copy of the alt text; the
                        // copies are charged to the work budget (#3709).
                        let alt = if ctx.work.charge(p.alt.len() as u64, Cost::AltText) { p.alt.clone() } else { String::new() };
                        let props = char_props_with_revs(chpx, ctx.pieces.piece_prm(cp), ctx.fonts, &CharProps::default(), ctx.work, ctx.revs);
                        let obj = InlineObject::Image {
                            media: p.key.clone(),
                            w: p.w,
                            h: p.h,
                            alt,
                            float: Default::default(),
                            crop: p.crop,
                            fx: Default::default(),
                            ole: None,
                        };
                        match field.as_mut().and_then(|f| f.sep.as_mut()) {
                            Some(result) => result.push_object(obj, props),
                            None => pb.push_object(obj, props),
                        }
                    }
                    None => pics.dropped(cp),
                }
            }
            '\u{8}' => {
                // Drawn object anchor: the floating shape or picture anchored at this CP.
                let at = ctx.drawn.partition_point(|(c, _)| *c < cp);
                // Each copy (a story can be walked more than once) is charged to the work budget
                // by what a clone copies: a picture's alt text, a group with all its members (#3710).
                for (_, obj) in ctx.drawn.get(at..).unwrap_or_default().iter().take_while(|(c, _)| *c == cp) {
                    if !ctx.work.charge(object_cost(obj), Cost::FloatingObject) {
                        continue;
                    }
                    let props = anchor_props(ctx, cp);
                    let obj = obj.clone();
                    match field.as_mut().and_then(|f| f.sep.as_mut()) {
                        Some(result) => result.push_object(obj, props),
                        None => pb.push_object(obj, props),
                    }
                }
            }
            '\u{2}' => {
                // Footnote or endnote reference; custom symbols share the same character.
                let at = ctx.notes.partition_point(|(c, _, _)| *c < cp);
                if let Some((_, kind, id)) = ctx.notes.get(at).filter(|(c, _, _)| *c == cp) {
                    let props = anchor_props(ctx, cp);
                    let obj = InlineObject::NoteRef { kind: *kind, id: *id, custom: String::new() };
                    match field.as_mut().and_then(|f| f.sep.as_mut()) {
                        Some(result) => result.push_object(obj, props),
                        None => pb.push_object(obj, props),
                    }
                }
            }
            '\t' => push_formatted(&mut pb, cp, '\t', ctx, field.as_mut(), &mut fmt),
            '\u{B}' => push_formatted(&mut pb, cp, '\n', ctx, field.as_mut(), &mut fmt),
            '\u{C}' => push_formatted(&mut pb, cp, '\u{C}', ctx, field.as_mut(), &mut fmt),
            '\u{E}' => push_formatted(&mut pb, cp, '\u{E}', ctx, field.as_mut(), &mut fmt),
            '\u{1E}' => push_formatted(&mut pb, cp, '\u{2011}', ctx, field.as_mut(), &mut fmt),
            '\u{1F}' => push_formatted(&mut pb, cp, '\u{AD}', ctx, field.as_mut(), &mut fmt),
            // Object anchors, comment references and other special characters are dropped
            // (or handled by later passes).
            c if (c as u32) < 0x20 => {}
            c => push_formatted(&mut pb, cp, c, ctx, field.as_mut(), &mut fmt),
        }
        cp = cp.saturating_add(units);
    }
    // A field left open when the walk stops loses its cached result text
    // (that text is only ever emitted whole, at the field's end character,
    // by `finish_field`), but its buffered boundaries and objects are
    // emitted here, as the walk's other content is, with its parked loose
    // ends drained back into the boundaries first (see `drain_parked_ends`).
    if let Some(f) = field
        && let Some(result) = f.sep
    {
        flush_rest(&mut pb, drain_parked_ends(result.marks, result.parked_ends), result.objects);
    }
    marks.close_open(&mut pb, &mut out);
    if !pb.text.is_empty() {
        let done = pb;
        out.push(ParaOut {
            para: Paragraph { text: done.text, runs: done.runs, props: done.props, mark: done.mark, objects: done.objects, ..Default::default() },
            end_cp: cp_end,
            row: None,
        });
    }
    out
}

/// Field assembly: `instr` collects everything before the separator (nested fields
/// flattened), `sep` holds the cached result once the separator was seen.
struct FieldBuild {
    depth: u32,
    instr: String,
    /// The HYPERLINK target resolved once, when the separator completed the
    /// instruction (`Some` from that point on); paragraph flushes and field
    /// completion borrow it instead of reparsing the instruction each time.
    target: Option<Option<String>>,
    sep: Option<FieldResult>,
    /// The begin character's revision marks, for the field object's anchor.
    anchor: CharProps,
}

/// A field's cached result: its text, the formatting of that text as runs, any bookmark
/// boundaries that fell inside the result, and any inline objects anchored inside it (both
/// by byte offset in `text`). A run is added only when the formatting changes, so a result
/// of millions of equally formatted characters costs one `CharProps`, not one per character
/// (365 bytes each).
#[derive(Default)]
struct FieldResult {
    text: String,
    /// (byte length in `text`, formatting) in order; adjacent runs differ.
    runs: Vec<(usize, CharProps)>,
    /// Bookmark boundaries recorded during the result: (byte offset in `text`, object), in order.
    marks: Vec<(usize, InlineObject)>,
    /// Inline objects anchored during the result (pictures, drawn objects, note
    /// references): (byte offset of the anchor in `text`, the anchor's properties, object),
    /// in encounter order.
    objects: Vec<(usize, CharProps, InlineObject)>,
    /// Byte offsets of anchors whose objects were already emitted into an earlier
    /// paragraph (the result crossed a paragraph mark before the field ended);
    /// `finish_field` skips these anchors instead of emitting an object for them.
    early: Vec<usize>,
    /// Byte offsets of the cached text's non-anchor characters, in order:
    /// appended by `push` as the text grows (object anchors are skipped), so a
    /// paragraph flush never has to rescan the accumulated text to find them.
    /// A HYPERLINK result never consults them (its emission walks the text
    /// itself, and the paragraph flush for a hyperlink emits rather than
    /// classifying), so `skip_cached` leaves the index empty for one.
    cached: Vec<usize>,
    /// True for a HYPERLINK field's result: `cached` is not maintained.
    skip_cached: bool,
    /// Names of bookmark ends held for the field object because their start
    /// was already emitted with an object the pair also covered: the pair no
    /// longer appears whole in `marks`, so later classifications consult this
    /// set to keep holding the end.
    held_ends: std::collections::HashSet<String>,
    /// How many of the leading `marks` are held for the field
    /// object: an earlier flush already classified them as enclosing the
    /// cached text, and that verdict cannot change — the cached text only
    /// grows, and a completed pair can gain no new object inside it (any
    /// later object is anchored at or after its end). Later flushes skip
    /// that prefix instead of reclassifying and re-moving every held
    /// boundary at each object-bearing paragraph mark. (A held end whose
    /// start already went out waits apart from `marks`, in `parked_ends`.)
    parked: usize,
    /// Bookmark ends held for the field object whose start already went
    /// out: the only held marks a later flush can release (see
    /// `release_parked_ends`). They wait in their own queue, apart from
    /// `marks`, so a flush that releases one examines this queue alone —
    /// the held pairs parked in `marks` are never drained, re-examined or
    /// re-collected to get at an end, however many pairs there are. Each
    /// entry carries how many of the held marks in `marks` precede it, so
    /// `drain_parked_ends` can restore the ends to their exact places among
    /// the parked marks; the queue is in encounter order, so those counts
    /// are non-decreasing.
    parked_ends: Vec<(usize, (usize, InlineObject))>,
    /// The latest byte offset of each bookmark start already emitted into
    /// an earlier paragraph, indexed by name as the starts go out:
    /// `finish_field` and the paragraph-flush classification use it to place
    /// a later-seen end of the same bookmark on the correct side of the
    /// field anchor, without rescanning every start ever emitted.
    emitted_latest: std::collections::HashMap<String, usize>,
}

impl FieldResult {
    fn push(&mut self, c: char, props: CharProps) {
        if !self.skip_cached {
            self.cached.push(self.text.len());
        }
        let len = c.len_utf8();
        match self.runs.last_mut() {
            Some((n, last)) if *last == props => *n += len,
            _ => self.runs.push((len, props)),
        }
        self.text.push(c);
    }

    /// Buffer a bookmark boundary at the current end of the result text, to be
    /// emitted in text order when the result is.
    fn push_mark(&mut self, obj: InlineObject) {
        self.marks.push((self.text.len(), obj));
    }

    /// Buffer an inline object anchored in the result: the object is recorded at the
    /// current offset and its U+FFFC anchor goes into `text` with the anchor's own
    /// properties, so the result's emission can interleave it in encounter order
    /// with the text and the boundaries.
    fn push_object(&mut self, obj: InlineObject, props: CharProps) {
        self.objects.push((self.text.len(), props.clone(), obj));
        self.push('\u{FFFC}', props);
        // The anchor is not cached text: drop the offset `push` just recorded.
        if !self.skip_cached {
            self.cached.pop();
        }
    }
}

/// Emit what's left of a field result's buffered boundaries and objects into `pb`, in
/// encounter order: by byte offset in the result, with a boundary before an object at the
/// same offset (the walk records a CP's boundaries before its character).
fn flush_rest(pb: &mut ParaBuild, marks: Vec<(usize, InlineObject)>, objects: Vec<(usize, CharProps, InlineObject)>) {
    let mut marks = marks.into_iter().peekable();
    let mut objects = objects.into_iter().peekable();
    loop {
        let take_mark = match (marks.peek(), objects.peek()) {
            (Some((moff, _)), Some((ooff, _, _))) => moff <= ooff,
            (Some(_), None) => true,
            (None, Some(_)) => false,
            (None, None) => break,
        };
        if take_mark {
            if let Some((_, obj)) = marks.next() {
                pb.push_mark(obj);
            }
        } else if let Some((_, props, obj)) = objects.next() {
            pb.push_object(obj, props);
        }
    }
}

/// Flush an open field result's paragraph-local content at a paragraph mark:
/// a HYPERLINK result emits its whole buffered prefix (text, boundaries, and
/// objects in encounter order) and stays open; any other result flushes only
/// its buffered objects, whose cached text must stay whole until the field ends.
///
/// The instruction is complete once the separator was seen; the target was
/// resolved at that point and is only borrowed here, however many paragraph
/// marks the still-open field crosses.
fn flush_field_at_paragraph_mark(pb: &mut ParaBuild, field: &mut FieldBuild, work: &Work) {
    // Before the separator the instruction is still incomplete: resolving
    // the target here would cache a verdict reached on partial text, and
    // `finish_field` would reuse it for a field that never gets a separator
    // instead of resolving the completed instruction.
    let Some(result) = field.sep.as_mut() else { return };
    if field.target.is_none() {
        field.target = Some(hyperlink_target(field.instr.trim()));
    }
    match &field.target {
        Some(Some(target)) => {
            let buffered = std::mem::take(result);
            // The emptied result stays open for the text of later paragraphs:
            // restore the verdict the separator reached, or that text would
            // rebuild the cached-offset index a hyperlink never consults.
            result.skip_cached = buffered.skip_cached;
            emit_hyperlink_result(pb, buffered, target, work);
        }
        _ => flush_early_objects(pb, result),
    }
}

#[cfg(test)]
thread_local! {
    /// The parked loose ends [`release_parked_ends`] has reconsidered on this thread:
    /// the reader's work, which a trial can bound where wall time would depend on the
    /// machine's load.
    pub(crate) static PARKED_REVIEWED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Split the parked loose ends into those that stay parked and any this
/// flush releases: an end is released when one of the objects being
/// flushed is anchored at or after the end's own offset, so holding the
/// end past that object would stretch the bookmark's span over content
/// its source range excludes. Only ends wait in this queue — an end is
/// queued only once its start has already gone out with an earlier
/// object — so no start check is needed here, and the held pairs parked
/// in `marks` are never examined: a pair whose boundaries both stay
/// buffered moves as one, and no flushed object can land inside its span.
fn release_parked_ends(
    parked_ends: Vec<(usize, (usize, InlineObject))>,
    objects: &[(usize, CharProps, InlineObject)],
) -> (Vec<(usize, (usize, InlineObject))>, Vec<(usize, InlineObject)>) {
    #[cfg(test)]
    PARKED_REVIEWED.with(|n| n.set(n.get() + parked_ends.len()));
    let mut kept = Vec::new();
    let mut released = Vec::new();
    for (rank, (off, obj)) in parked_ends {
        if objects.iter().any(|(o, ..)| *o >= off) {
            released.push((off, obj));
        } else {
            kept.push((rank, (off, obj)));
        }
    }
    (kept, released)
}

/// Flush a field result's buffered objects into `pb` at a paragraph mark, before the
/// paragraph is committed: the objects belong to the paragraph they were anchored in,
/// not the one where the field ends. Their anchor offsets are recorded in
/// `result.early`, so `finish_field` skips the anchors it no longer owns. A bookmark
/// boundary at or before an object's anchor goes with it (one at the anchor's end
/// closes over that object); later boundaries stay buffered with the result text.
/// A parked end whose start already went out is the exception: when a flush
/// reaches an object anchored at or after the end's own offset, the end is
/// released and emitted ahead of that object (see `release_parked_ends`).
fn flush_early_objects(pb: &mut ParaBuild, result: &mut FieldResult) {
    // Nothing to flush: the classification below would only rescan the
    // cached text to decide boundaries that, with no object to carry them,
    // all stay buffered anyway.
    if result.objects.is_empty() {
        return;
    }
    let parked = result.parked;
    let (suffix_cover, split_ends, suffix_loose) =
        if result.marks.len() <= parked { (Vec::new(), Vec::new(), Vec::new()) } else { marks_cover_cached_text(result) };
    for name in split_ends {
        result.held_ends.insert(name);
    }
    let mut emitted: Vec<(String, usize)> = Vec::new();
    let objects = std::mem::take(&mut result.objects);
    let mut marks = std::mem::take(&mut result.marks);
    // The parked prefix stays where it is — split off, never drained,
    // re-examined or re-collected: its verdicts cannot change. Only a
    // parked loose end can be released, and those wait in their own
    // queue, so the release pass examines the queue alone, however many
    // pairs are parked. (A released end rejoins the stream ahead of the
    // unparked suffix: its offset precedes every suffix offset, and it is
    // emitted at its own offset like any unheld boundary, so the cover
    // vector gains a `false` for each released end in front of the
    // suffix's verdicts.)
    let suffix = marks.split_off(parked);
    let parked_marks = marks;
    let (mut parked_ends, released) = release_parked_ends(std::mem::take(&mut result.parked_ends), &objects);
    let mut stream: Vec<(usize, InlineObject)> = released;
    let mut cover: Vec<bool> = vec![false; stream.len()];
    let mut loose: Vec<bool> = vec![false; stream.len()];
    stream.extend(suffix);
    cover.extend_from_slice(&suffix_cover);
    loose.extend_from_slice(&suffix_loose);
    let mut rest = stream.into_iter().enumerate();
    let mut pending = rest.next();
    let mut held: Vec<(usize, InlineObject)> = Vec::new();
    let mut held_ends: Vec<(usize, (usize, InlineObject))> = Vec::new();
    let take_up_to = |limit: usize,
                      pb: &mut ParaBuild,
                      held: &mut Vec<(usize, InlineObject)>,
                      held_ends: &mut Vec<(usize, (usize, InlineObject))>,
                      emitted: &mut Vec<(String, usize)>,
                      pending: &mut Option<(usize, (usize, InlineObject))>,
                      rest: &mut std::iter::Enumerate<std::vec::IntoIter<(usize, InlineObject)>>| {
        while pending.as_ref().is_some_and(|(_, (moff, _))| *moff <= limit) {
            let Some((i, (moff, mobj))) = pending.take() else { break };
            if cover[i] {
                if loose[i] {
                    // The end joins the loose-end queue, ranked by the
                    // held marks that precede it — the parked prefix plus
                    // the pairs this flush has already held — so
                    // `finish_field` can restore its exact place.
                    held_ends.push((parked + held.len(), (moff, mobj)));
                } else {
                    held.push((moff, mobj));
                }
            } else {
                if let InlineObject::BookmarkStart { name } = &mobj {
                    emitted.push((name.clone(), moff));
                }
                pb.push_mark(mobj);
            }
            *pending = rest.next();
        }
    };
    for (off, props, obj) in objects {
        result.early.push(off);
        take_up_to(off, pb, &mut held, &mut held_ends, &mut emitted, &mut pending, &mut rest);
        pb.push_object(obj, props);
        take_up_to(off + '\u{FFFC}'.len_utf8(), pb, &mut held, &mut held_ends, &mut emitted, &mut pending, &mut rest);
    }
    for (name, off) in emitted {
        result.emitted_latest.insert(name, off);
    }
    result.parked = parked_marks.len() + held.len();
    parked_ends.extend(held_ends);
    result.parked_ends = parked_ends;
    result.marks = parked_marks;
    result.marks.extend(held);
    result.marks.extend(pending.into_iter().chain(rest).map(|(_, m)| m));
}

/// Whether each of `result`'s buffered boundaries belongs to a bookmark pair
/// that encloses a character of the cached result text (any character that is
/// not an object's anchor): such a pair belongs to the field object the
/// cached text becomes, so it stays buffered until `finish_field` even when
/// an object inside the pair is flushed into an earlier paragraph. A pair
/// over only an object does not enclose cached text and goes with the object.
/// An end is the exception: when the flush also carries an object anchored
/// at or after the end's own offset, that object lies outside the pair's
/// range, so the end is not held past it — it goes out in the flush, ahead
/// of the object, and the field object is left outside the bookmark.
fn marks_cover_cached_text(result: &FieldResult) -> (Vec<bool>, Vec<String>, Vec<bool>) {
    // `cached` is maintained by `push` as the text grows: the non-anchor
    // offsets, already in order — no rescan of the accumulated text here.
    let cached = &result.cached;
    // Only the unparked suffix is classified: the leading `parked` marks
    // were held by an earlier flush and cannot change verdict, and no
    // suffix boundary pairs with a parked start (a parked start's end was
    // parked with it; a split pair's start is in `emitted_latest` instead).
    let mut cover = vec![false; result.marks.len() - result.parked];
    // Which of the covered boundaries are ends held on their own — their start
    // goes out with a flushed object, in this flush or an earlier one — aligned
    // with `cover`: the caller counts them as the parked marks a later flush
    // can still release.
    let mut loose = vec![false; cover.len()];
    // Ends whose pair covers cached text but whose start goes out with a
    // flushed object: the caller records these so later flushes, which can
    // no longer pair the end with its emitted start, keep holding it.
    let mut split_ends: Vec<String> = Vec::new();
    // The latest start already emitted for each name, for ends whose pair
    // was split by an earlier flush: `emitted_latest` is maintained as the
    // starts go out, so the lookup below is a direct index consult, not a
    // rebuild of the whole emission history on every flush.
    let emitted = &result.emitted_latest;
    let mut open: std::collections::HashMap<String, Vec<(usize, usize)>> = std::collections::HashMap::new();
    for (i, (off, obj)) in result.marks[result.parked..].iter().enumerate() {
        match obj {
            InlineObject::BookmarkStart { name } => open.entry(name.clone()).or_default().push((i, *off)),
            InlineObject::BookmarkEnd { name } => {
                // Holding an end for the field object carries it past every
                // object flushed from now on, so it is only sound while the
                // objects being flushed all precede the end: an object
                // anchored at or after the end's own offset lies outside
                // the pair's range, and holding the end past it would
                // stretch the bookmark's span over that object. Such an end
                // goes out in this flush, ahead of that object, and the
                // field object is left outside the bookmark — a bookmark
                // covers a field whole or not at all. (The one exception is
                // a pair whose start is still buffered: the pair moves
                // together, so no flushed object can land inside its span.)
                let beyond = result.objects.partition_point(|(o, ..)| *o < *off) < result.objects.len();
                if let Some((start_i, start_off)) = open.get_mut(name).and_then(Vec::pop) {
                    // `cached` is sorted: the first offset at or after the
                    // pair's start is the only candidate that can lie inside it.
                    let first = cached.partition_point(|&at| at < start_off);
                    if cached.get(first).is_some_and(|&at| at < *off) {
                        // A pair over cached text stays with the field object
                        // that text becomes — unless it also covers an object
                        // being flushed into this paragraph: then its start
                        // goes with that object (so the object stays inside
                        // the bookmark) and only its end stays buffered.
                        // `objects` is in encounter order, so its offsets are
                        // sorted too: a lower-bound lookup replaces the scan.
                        let first_obj = result.objects.partition_point(|(o, ..)| *o < start_off);
                        let covers_object = result.objects.get(first_obj).is_some_and(|(o, ..)| *o < *off);
                        if covers_object {
                            if !beyond {
                                split_ends.push(name.clone());
                                cover[i] = true;
                                loose[i] = true;
                            }
                        } else {
                            cover[start_i] = true;
                            cover[i] = true;
                        }
                    }
                } else if result.held_ends.contains(name) {
                    // The start was emitted with an object in an earlier
                    // flush and this end was recorded as held for the field.
                    if !beyond {
                        cover[i] = true;
                        loose[i] = true;
                    }
                } else if let Some(&start_off) = emitted.get(name.as_str()) {
                    // The start was emitted with an object in an earlier
                    // flush, but this end was not buffered yet at that
                    // point, so it was never recorded as held: hold it now
                    // if the pair encloses cached text, the same judgement
                    // `finish_field` makes for an unpaired end.
                    let first = cached.partition_point(|&at| at < start_off);
                    if cached.get(first).is_some_and(|&at| at < *off) && !beyond {
                        cover[i] = true;
                        loose[i] = true;
                    }
                }
            }
            _ => {}
        }
    }
    (cover, split_ends, loose)
}

/// Emit a hyperlink field's result into `pb`: the result text as linked runs,
/// with its buffered bookmark boundaries and inline objects in encounter order.
/// Called by `finish_field` with the whole result, and by the paragraph-mark
/// flush with the buffered prefix of a result that crosses the mark (the field
/// itself stays open for the text of later paragraphs).
///
/// The target is copied once per run segment of equally formatted result text,
/// not per character, and each copy is charged to `work` ([`MAX_WORK`]); once
/// that is spent the rest of the result is kept as plain text (#3708).
fn emit_hyperlink_result(pb: &mut ParaBuild, result: FieldResult, target: &str, work: &Work) {
    let cost = target.len() as u64;
    let mut chars = result.text.chars();
    let mut byte_pos = 0usize;
    let mut marks = result.marks.into_iter().peekable();
    let mut objects = result.objects.into_iter().peekable();
    let mut early = result.early.into_iter().peekable();
    for (len, props) in result.runs {
        while marks.peek().is_some_and(|&(off, _)| off <= byte_pos) {
            if let Some((_, obj)) = marks.next() {
                pb.push_mark(obj);
            }
        }
        let run_end = byte_pos.saturating_add(len);
        let has_mid = marks.peek().is_some_and(|&(off, _)| off < run_end)
            || objects.peek().is_some_and(|&(off, ..)| off < run_end)
            || early.peek().is_some_and(|&off| off < run_end);
        let mut props = Some(props);
        let mut left = len;
        let mut need_push = true;
        while left > 0 {
            if has_mid {
                while marks.peek().is_some_and(|&(off, _)| off <= byte_pos) {
                    if let Some((_, obj)) = marks.next() {
                        pb.push_mark(obj);
                        need_push = true;
                    }
                }
                // An object anchored here is emitted with its own anchor properties,
                // not the link's; its anchor character is skipped in the result text.
                // The loop stops when this run's bytes are spent: an adjacent object
                // belongs to its own run, whose formatting it must keep.
                let mut consumed_object = false;
                // At most one object per pass: the loop returns to the boundary
                // check above before a second adjacent object is emitted, so a
                // bookmark ending at the first object's end is not pulled past
                // the second object with the same formatting.
                if left > 0
                    && let Some((_, oprops, obj)) = objects.next_if(|(off, ..)| *off == byte_pos)
                {
                    pb.push_object(obj, oprops);
                    let clen = chars.next().map_or(3, |c| c.len_utf8());
                    byte_pos += clen;
                    left = left.saturating_sub(clen);
                    need_push = true;
                    consumed_object = true;
                }
                if left == 0 {
                    break;
                }
                // After an object (or an anchor whose object an earlier paragraph
                // already took), marks at the new byte_pos are re-checked before
                // another character is consumed, so a boundary at the object's end
                // is not emitted after the following text.
                if consumed_object {
                    continue;
                }
                if early.peek().is_some_and(|&off| off == byte_pos) {
                    early.next();
                    let clen = chars.next().map_or(3, |c| c.len_utf8());
                    byte_pos += clen;
                    left = left.saturating_sub(clen);
                    continue;
                }
            }
            let Some(c) = chars.next() else { break };
            if need_push {
                let mut linked = if has_mid { props.as_ref().cloned().unwrap_or_default() } else { props.take().unwrap_or_default() };
                if work.charge(cost, Cost::LinkTarget) {
                    linked.link = Some(target.to_string());
                }
                pb.push(c, linked);
                need_push = false;
            } else {
                pb.extend(c);
            }
            let clen = c.len_utf8();
            byte_pos += clen;
            left = left.saturating_sub(clen);
        }
    }
    flush_rest(pb, marks.collect(), objects.collect());
}

/// Bytes a clone of `obj` copies: the object itself plus a picture's alt text, a group with all
/// its members (#3710).
fn object_cost(obj: &InlineObject) -> u64 {
    let shallow = std::mem::size_of::<InlineObject>() as u64;
    match obj {
        InlineObject::Image { alt, .. } => shallow.saturating_add(alt.len() as u64),
        InlineObject::Group { children, .. } => children.iter().fold(shallow, |n, c| n.saturating_add(object_cost(&c.obj))),
        _ => shallow,
    }
}

/// The properties of an object anchor at `cp`: only its revision marks, so a tracked
/// insertion or deletion of a picture, note reference or field survives.
fn anchor_props(ctx: &WalkCtx<'_>, cp: u32) -> CharProps {
    let fc = ctx.pieces.fc_of_cp(cp).unwrap_or(0);
    let mut props = CharProps::default();
    ctx.revs.mark(&mut props, ctx.chpx_bins.chpx(ctx.word, fc), ctx.pieces.piece_prm(cp));
    props
}

/// Drain a field result's parked loose ends back into its marks: each end
/// goes at its recorded rank among the held marks — an end's rank is how
/// many held marks precede it — ahead of the unparked suffix, so the result
/// is every boundary in encounter order (see `FieldResult::parked_ends`).
/// `finish_field` drains them before partitioning the marks around the
/// field anchor; the walk-end fallback for a field left open drains them
/// the same way before flushing what's left, so a truncated field keeps
/// the bookmark ends a closed field would have kept.
fn drain_parked_ends(marks: Vec<(usize, InlineObject)>, parked_ends: Vec<(usize, (usize, InlineObject))>) -> Vec<(usize, InlineObject)> {
    if parked_ends.is_empty() {
        return marks;
    }
    let mut merged = Vec::with_capacity(marks.len() + parked_ends.len());
    let mut ends = parked_ends.into_iter().peekable();
    for (i, mark) in marks.into_iter().enumerate() {
        while ends.peek().is_some_and(|(rank, _)| *rank == i) {
            if let Some((_, end)) = ends.next() {
                merged.push(end);
            }
        }
        merged.push(mark);
    }
    merged.extend(ends.map(|(_, end)| end));
    merged
}

/// Emit a finished field: HYPERLINK keeps its result text as linked runs (with
/// its buffered boundaries and objects interleaved, [`emit_hyperlink_result`]);
/// every other field becomes one inline object with its cached result.
fn finish_field(pb: &mut ParaBuild, f: FieldBuild, work: &Work) {
    let instr = f.instr.trim().to_string();
    let result = f.sep.unwrap_or_default();
    if let Some(target) = f.target.unwrap_or_else(|| hyperlink_target(&instr)) {
        emit_hyperlink_result(pb, result, &target, work);
        return;
    }
    // The parked loose ends wait apart from `marks` (see `FieldResult`):
    // drain them back into the marks at their recorded ranks, so the
    // partition below sees every boundary in encounter order.
    let marks = drain_parked_ends(result.marks, result.parked_ends);
    let objects = result.objects;
    // The cached result text omits the buffered objects' anchors: it is read as the
    // field's plain text, and an object's U+FFFC is not part of it (a + picture + b
    // caches "ab"). Only the recorded anchor offsets are dropped, so a genuine U+FFFC
    // elsewhere in the text survives. Hyperlink results keep their anchors — the
    // emission above indexes into their text by offset.
    let mut anchor_offsets: Vec<usize> = objects.iter().map(|(off, ..)| *off).collect();
    anchor_offsets.extend_from_slice(&result.early);
    anchor_offsets.sort_unstable();
    let mut cached = String::with_capacity(result.text.len());
    for (at, c) in result.text.char_indices() {
        if anchor_offsets.binary_search(&at).is_err() {
            cached.push(c);
        }
    }
    // Boundaries and objects that precede the first cached character precede
    // the field anchor too, in encounter order: a bookmark over only a leading
    // picture closes before the field object, not around it. The remaining
    // boundaries and objects follow the anchor, so a bookmark that covers
    // cached text (its end lies past the first cached character) wraps the
    // field object. With no cached text at all, everything precedes the
    // anchor, as every boundary and object precedes the (absent) first
    // cached character.
    let first_cached = result.text.char_indices().map(|(at, _)| at).find(|at| anchor_offsets.binary_search(at).is_err());
    let bound = first_cached.unwrap_or(usize::MAX);
    // An end whose start was already emitted into an earlier paragraph has
    // no pair left in `marks` to classify it: it precedes the field anchor
    // unless the pair covered cached text (judged from the emitted start's
    // offset against the maintained cached offsets), in which case it wraps
    // the field object like a pair that stayed whole.
    let paired_starts: std::collections::HashSet<String> = marks
        .iter()
        .filter_map(|(_, o)| match o {
            InlineObject::BookmarkStart { name } => Some(name.clone()),
            _ => None,
        })
        .collect();
    // The latest emitted start per name is already indexed on the result:
    // the partition below consults that index for every unpaired end.
    let (before_marks, rest_marks): (Vec<(usize, InlineObject)>, Vec<(usize, InlineObject)>) = marks.into_iter().partition(|(off, obj)| match obj {
        InlineObject::BookmarkEnd { name } if !paired_starts.contains(name) => match result.emitted_latest.get(name.as_str()) {
            Some(&start_off) => {
                let first = result.cached.partition_point(|&at| at < start_off);
                !result.cached.get(first).is_some_and(|&at| at < *off)
            }
            None => *off <= bound,
        },
        _ => *off <= bound,
    });
    let (before_objects, rest_objects): (Vec<(usize, CharProps, InlineObject)>, Vec<(usize, CharProps, InlineObject)>) =
        objects.into_iter().partition(|(off, ..)| *off < bound);
    flush_rest(pb, before_marks, before_objects);
    pb.push('\u{FFFC}', f.anchor);
    pb.objects.push(InlineObject::Field { instr, result: cached, locked: false, dirty: false, code: false, form: String::new() });
    flush_rest(pb, rest_marks, rest_objects);
}

/// `sprmCPicLocation` from a CHPX grpprl: the fc of the picture in the Data stream.
fn pic_location(chpx: &[u8]) -> Option<u32> {
    for prl in sprm::iter(chpx) {
        if prl.op == C_PIC_LOCATION {
            return match prl.operand {
                [b0, b1, b2, b3, ..] => Some(u32::from_le_bytes([*b0, *b1, *b2, *b3])),
                _ => None,
            };
        }
    }
    None
}

/// `sprmCSymbol` from a CHPX grpprl: the font table index and the character code of a symbol
/// character ([MS-DOC] §2.6.1, CSymbolOperand).
fn symbol_operand(chpx: &[u8]) -> Option<(u16, u16)> {
    for prl in sprm::iter(chpx) {
        if prl.op == C_SYMBOL
            && let [f0, f1, c0, c1, ..] = prl.operand
        {
            return Some((u16::from_le_bytes([*f0, *f1]), u16::from_le_bytes([*c0, *c1])));
        }
    }
    None
}

/// `sprmPIlfo` operand (a signed 16-bit value, [MS-DOC] §2.6.2) → the num id, if the
/// paragraph is in a list. 0x0001-0x07FE is a 1-based LFO index; 0xF802-0xFFFF (-2046..=-1)
/// is the negation of one and keeps the paragraph's own indents, which we do by leaving the
/// level's indents out of the paragraph (they never enter `ParaProps` anyway). 0 and 0xF801
/// mean "not in a list".
fn num_of(ilfo: i32) -> Option<u32> {
    match ilfo {
        0x0001..=0x07FE | -0x07FE..=-1 => Some(ilfo.unsigned_abs()),
        _ => None,
    }
}

/// Resolve the character properties for the character at `cp`: the CHPX grpprl of its FC,
/// plus the piece's Prm, over the paragraph style's base character props. Inside a field,
/// the character is recorded into the instruction or the cached result instead of (or as
/// well as) the visible text.
fn push_formatted<'a>(pb: &mut ParaBuild, cp: u32, c: char, ctx: &WalkCtx<'a>, field: Option<&mut FieldBuild>, st: &mut FmtState<'a>) {
    // The piece and the CHPX run of the previous character usually cover this one too.
    let span = match st.span.filter(|s| s.contains(cp)) {
        Some(s) => Some(s),
        None => {
            st.span = ctx.pieces.span(cp);
            st.span
        }
    };
    let fc = span.and_then(|s| s.fc_at(cp)).unwrap_or(0);
    let run = match st.chpx.filter(|r| r.contains(fc)) {
        Some(r) => r,
        None => {
            let r = ctx.chpx_bins.chpx_run(ctx.word, fc);
            st.chpx = Some(r);
            r
        }
    };
    let grpprl = run.grpprl;
    let prm = span.map_or(0, |s| s.prm());
    let style = pb.props.style.as_deref();
    let hit = st.memo.as_ref().is_some_and(|m| std::ptr::eq(m.chpx, grpprl) && m.prm == prm && m.style.as_deref() == style);
    if !hit {
        let default;
        let base = match style.and_then(|id| ctx.sheet.get(id)) {
            Some(sty) => &sty.chr,
            None => {
                default = CharProps::default();
                &default
            }
        };
        let piece_prm = ctx.pieces.piece_prm(cp);
        let props = char_props_with_revs(grpprl, piece_prm, ctx.fonts, base, ctx.work, ctx.revs);
        st.memo = Some(FmtMemo { chpx: grpprl, prm, style: style.map(str::to_owned), props });
        st.generation += 1;
    }
    let Some(m) = st.memo.as_ref() else { return };
    // A symbol character (Insert › Symbol) is stored as the placeholder U+0028 with
    // sprmCSymbol carrying the font and the character code ([MS-DOC] §2.6.1).
    let symbol = if c == '(' { symbol_operand(grpprl) } else { None };
    if field.is_none() && symbol.is_none() {
        pb.push_shared(c, &m.props, st.generation);
        return;
    }
    let mut props = m.props.clone();
    let mut c = c;
    if let Some((ftc, xchar)) = symbol {
        if let Some(font) = ctx.fonts.get(usize::from(ftc)) {
            props.font = Some(font.clone());
        }
        if let Some(sym) = char::from_u32(u32::from(xchar)) {
            c = sym;
        }
    }
    match field {
        Some(f) => match f.sep.as_mut() {
            // Inside a field, characters are recorded for the field object instead of shown;
            // `finish_field` emits the visible text (hyperlink runs or one object anchor).
            Some(result) => result.push(c, props),
            None => f.instr.push(c),
        },
        None => pb.push(c, props),
    }
}

/// What the walk carries from one character to the next while it resolves formatting: the piece
/// and the CHPX run the last character was in (so most characters need no search), and the last
/// formatting resolved.
#[derive(Default)]
struct FmtState<'a> {
    span: Option<piece::PieceSpan<'a>>,
    chpx: Option<fkp::ChpxRun<'a>>,
    memo: Option<FmtMemo<'a>>,
    /// Counts the memo's replacements, so equal values mean the same properties.
    generation: u64,
}

/// The last character formatting resolved, reused while the CHPX, the piece's Prm and the
/// paragraph style stay the same, so a Prm grpprl (up to 64 KB) is interpreted once per
/// formatting change, not once per character (#3692).
struct FmtMemo<'a> {
    /// The CHPX grpprl, compared by address: a slice of the WordDocument stream, or of a Word 6.0/95
    /// file's translated runs, both of which stay put for the walk.
    chpx: &'a [u8],
    prm: u16,
    style: Option<String>,
    props: CharProps,
}

/// The paragraph and table sprms (sgc 1 and 5) of a piece's Prm, as Prls to append to a
/// paragraph's PAPX: a Prm0's single sprm, or those of the Prm1's grpprl. A Prm1 grpprl is
/// charged to `work`, as for [`apply_prm`].
fn prm_paragraph_sprms(prm: PrmRef<'_>, work: &Work) -> Vec<u8> {
    let mut out = Vec::new();
    match prm {
        PrmRef::Sprm0 { isprm, val } => {
            if let Some(op) = sprm::from_prm0(isprm)
                && matches!(Prl { op, operand: &[] }.sgc(), 1 | 5)
            {
                out.extend_from_slice(&op.to_le_bytes());
                out.push(val);
            }
        }
        PrmRef::Grpprl { grpprl: Some(g), .. } => {
            if !work.charge(g.len() as u64, Cost::Formatting) {
                return out;
            }
            for prl in sprm::iter(g).filter(|p| matches!(p.sgc(), 1 | 5)) {
                out.extend_from_slice(&prl.op.to_le_bytes());
                out.extend_from_slice(prl.operand);
            }
        }
        PrmRef::None | PrmRef::Grpprl { grpprl: None, .. } => {}
    }
    out
}

/// Apply paragraph sprms from `papx`, including numbering and tracked formatting revisions
/// (`sprmPWall` + `sprmPPropRMark`).
fn apply_para_sprms(props: &mut craft_wordmodel::props::ParaProps, papx: &[u8], revs: &rmark::Revisions) {
    let mut ilvl = 0u8;
    let mut ilfo = 0i32;
    let mut old_para: Option<craft_wordmodel::props::ParaProps> = None;
    let mut para_rmark = rmark::PropRMark::default();
    for prl in sprm::iter(papx) {
        match prl.op {
            P_ILVL => ilvl = prl.operand.first().copied().unwrap_or(0).min(8),
            P_ILFO => {
                ilfo = match prl.operand {
                    [b0, b1, ..] => i16::from_le_bytes([*b0, *b1]) as i32,
                    _ => 0,
                };
            }
            rmark::P_WALL => {
                old_para = if rmark::wall_on(prl.operand) {
                    let mut snap = props.clone();
                    if let Some(num) = num_of(ilfo) {
                        snap.numbering = Some(NumRef { num, level: ilvl });
                    }
                    Some(snap)
                } else {
                    None
                };
            }
            rmark::P_PROP_RMARK | rmark::P_PROP_RMARK_90 => para_rmark.apply(prl.operand),
            _ if prl.sgc() == 1 => fmt::apply_para(props, &prl),
            _ => {}
        }
    }
    if let Some(num) = num_of(ilfo) {
        props.numbering = Some(NumRef { num, level: ilvl });
    }
    if let Some(mut prev) = old_para
        && let Some(rev) = para_rmark.revision(revs)
    {
        prev.num_change = None;
        prev.fmt_change = None;
        props.fmt_change = craft_wordmodel::props::PropChange::boxed(rev, prev);
    }
}

/// Character props from a CHPX grpprl and a piece's Prm, including tracked insertions,
/// deletions, and formatting revisions (`sprmCWall` + `sprmCPropRMark`).
fn char_props_with_revs(grpprl: &[u8], prm: PrmRef<'_>, fonts: &[String], base: &CharProps, work: &Work, revs: &rmark::Revisions) -> CharProps {
    let mut p = base.clone();
    let mut old: Option<CharProps> = None;
    let mut prop_rmark = rmark::PropRMark::default();
    let mut apply = |prl: &Prl<'_>| {
        if prl.sgc() != 2 {
            return;
        }
        match prl.op {
            rmark::C_WALL => old = if rmark::wall_on(prl.operand) { Some(p.clone()) } else { None },
            rmark::C_PROP_RMARK90 | rmark::C_PROP_RMARK => prop_rmark.apply(prl.operand),
            _ => fmt::apply_char(&mut p, prl, base, fonts),
        }
    };
    for prl in sprm::iter(grpprl) {
        apply(&prl);
    }
    match prm {
        PrmRef::None | PrmRef::Grpprl { grpprl: None, .. } => {}
        PrmRef::Sprm0 { isprm, val } => {
            if let Some(op) = sprm::from_prm0(isprm) {
                let operand = [val];
                apply(&Prl { op, operand: &operand });
            }
        }
        PrmRef::Grpprl { grpprl: Some(g), .. } => {
            if work.charge(g.len() as u64, Cost::Formatting) {
                for prl in sprm::iter(g) {
                    apply(&prl);
                }
            }
        }
    }
    revs.mark(&mut p, grpprl, prm);
    if let Some(mut prev) = old
        && let Some(rev) = prop_rmark.revision(revs)
    {
        prev.ins = None;
        prev.del = None;
        prev.link = None;
        prev.fmt_change = None;
        p.fmt_change = craft_wordmodel::props::PropChange::boxed(rev, prev);
    }
    p
}

/// Read a root-level stream fully; `None` if it is absent or cannot be read. A stream larger than
/// [`MAX_STREAM`] is [`DocbinError::Limit`], and nothing is allocated for it.
fn stream(comp: &craft_cfb::CompoundFile<'_>, name: &str) -> Result<Option<Vec<u8>>, DocbinError> {
    match comp.read_path_capped(name, MAX_STREAM) {
        Ok(v) => Ok(Some(v)),
        Err(craft_cfb::Error::LimitExceeded(e)) => Err(DocbinError::Limit(format!("{name} stream: {e}"))),
        Err(_) => Ok(None),
    }
}

#[cfg(test)]
mod tests;
