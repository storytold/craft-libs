use super::parse::column_grid;
use super::state::{
    CellDef, CommentData, Dest, HeaderFooter, ListLevel, MARK_CLOSE, MARK_OPEN, MAX_GROUPS, MAX_NOTE_BLOCKS, MAX_NOTE_MARK, MAX_NOTES,
    MAX_REV_AUTHORS, MAX_SECTIONS, NoteData, Output, PageGeom, SecFmt, St, Sub,
};
use super::styles::{StyleDef, drop_style_formatting, style_fmt};
use super::{Arc, Cell, FBlock, FTable, Fmt, HashMap, HashSet, Inline, Kind, Meta, Para, Rgb, model};
use crate::date::{dttm_to_iso, iso_date};

pub(super) struct BookmarkCapture {
    depth: usize,
    end: bool,
    pub(super) name: String,
}

#[derive(Default)]
pub(super) struct Reader {
    pub(super) st: St,
    stack: Vec<St>,
    pub(super) overflow: usize,
    pub(super) fonts: HashMap<i32, Arc<str>>,
    pub(super) font_cur: i32,
    pub(super) font_name: String,
    /// Code pages of the fonts whose charset names one (`\fcharset204` → 1251).
    pub(super) font_cps: HashMap<i32, u16>,
    pub(super) font_cp_cur: Option<u16>,
    /// The document's code page (`\ansicpg`); 0 until it names one (Windows-1252 then).
    pub(super) ansicpg: u16,
    /// The default font (`\deff`), whose charset applies before any `\f`.
    pub(super) deff: i32,
    /// The document's page (`\paperw`, `\margl`…) and the current section's formatting.
    pub(super) page: PageGeom,
    pub(super) sec: SecFmt,
    /// A `\chftn` in the body stands right before the note to come: it is numbered.
    pub(super) note_numbered: bool,
    /// The headers and footers of each section ended so far (`\sect`); `hf_parts` holds the
    /// current section's.
    pub(super) section_parts: Vec<Vec<(HeaderFooter, Vec<FBlock>)>>,
    /// The header or footer being read: the group depth it started at, which one, and the
    /// body's output, put back when the group closes.
    pub(super) hf: Option<(usize, HeaderFooter, Box<Output>)>,
    /// The current section's headers and footers, in order.
    pub(super) hf_parts: Vec<(HeaderFooter, Vec<FBlock>)>,
    /// The cell border side being described (`\clbrdrt`, `l`, `b`, `r`): its line style, width
    /// and colour follow.
    pub(super) cell_side: Option<char>,
    /// Each table row's cell right edges (`\cellx`, twips), for the table's column grid.
    table_rights: Vec<Vec<i32>>,
    pub(super) colors: Vec<Option<Rgb>>,
    pub(super) color_cur: (u8, u8, u8, bool),
    pub(super) styles: HashMap<i32, String>,
    /// Each style's own character formatting, as its `\stylesheet` entry writes it.
    pub(super) style_defs: HashMap<i32, StyleDef>,
    pub(super) style_cur: i32,
    pub(super) style_name: String,
    pub(super) style_def_cur: StyleDef,
    pub(super) meta: Meta,
    pub(super) info_text: String,
    // Lists: list id → its levels; override ls → list id.
    pub(super) lists: HashMap<i32, Vec<ListLevel>>,
    pub(super) list_cur: Vec<ListLevel>,
    pub(super) list_cur_id: i32,
    pub(super) overrides: HashMap<i32, i32>,
    pub(super) ov_list: i32,
    pub(super) ov_ls: i32,
    pub(super) fields: Vec<String>,
    /// The fields being read in the text, innermost last (`import` only).
    pub(super) open_fields: Vec<super::field::OpenField>,
    /// Counts the paragraphs ended, so a field knows whether its result stayed in one.
    pub(super) para_seq: u64,
    // Picture being read.
    pub(super) pict_depth: Option<usize>,
    pub(super) pict_hex: Vec<u8>,
    pub(super) pict_half: Option<u8>,
    pub(super) pict_kind: u8,
    pub(super) pict_w: Option<f32>,
    pub(super) pict_h: Option<f32>,
    pub(super) pict_sx: f32,
    pub(super) pict_sy: f32,
    /// `\picw`/`\pich` as written, read for metafiles (0 when absent).
    pub(super) pict_nat: (i32, i32),
    /// The mapping mode `N` of `\wmetafileN`.
    pub(super) pict_mm: i32,
    pub(super) bkmk: Option<BookmarkCapture>,
    /// Starts in the current story, keyed by name, and whether their first end was kept.
    bookmark_starts: HashMap<String, bool>,
    /// Authors of tracked changes (`\revtbl`), and the entry being read.
    rev_authors: Vec<String>,
    pub(super) rev_name: String,
    pub(super) skip_chars: usize,
    pub(super) pending_high: Option<u16>,
    /// A streaming decoder for the current multibyte code page, and the code page it was made for.
    /// A lead byte and its trail byte decode together even when a text word, a group boundary or the
    /// end of a chunk falls between them, so a run of any length never splits a character.
    pub(super) mb_decoder: Option<encoding_rs::Decoder>,
    pub(super) mb_cp: u16,
    // Output.
    pub(super) body: Vec<FBlock>,
    pub(super) para: Para,
    pub(super) para_has: bool,
    table: Vec<Vec<Cell>>,
    row: Vec<Cell>,
    cell: Vec<FBlock>,
    pub(super) defs: Vec<CellDef>,
    pub(super) def_cur: CellDef,
    pub(super) row_header: bool,
    /// `\taprtl` (or `\rtlrow`) in the row definition: its cells run right to left.
    pub(super) row_rtl: bool,
    /// The table being read runs right to left (its first row does).
    pub(super) table_rtl: bool,
    pub(super) created: Option<(u32, u32, u32, u32, u32)>,
    pub(super) rule_pending: bool,
    // Notes and comments (only when the caller wants them).
    pub(super) marks_on: bool,
    pub(super) sub: Option<Sub>,
    pub(super) notes: Vec<NoteData>,
    pub(super) comments: Vec<CommentData>,
    pub(super) atn_text: String,
    pub(super) atn_initials: String,
    pub(super) atn_author: String,
    pub(super) atn_date: String,
    pub(super) atn_parts: Option<(u32, u32, u32, u32, u32)>,
    pub(super) atn_ref: Option<i32>,
    pub(super) last_end: Option<i32>,
    pub(super) range_starts: HashSet<i32>,
    pub(super) range_ends: HashSet<i32>,
    pub(super) claimed: HashSet<i32>,
    pub(super) synth: i32,
    /// Drawing shapes and text boxes (only when the caller wants them), and the one being read.
    pub(super) boxes_on: bool,
    pub(super) shape: Option<Box<super::shape::ShapeSt>>,
    /// The depth of the group the last shape closed in, when it was read (the picture of it Word
    /// writes right after it is not a picture of its own); whether the picture being read follows
    /// it, and whether it is marked `\defshp`.
    pub(super) shape_read_at: Option<usize>,
    pub(super) pict_after_shape: bool,
    /// The depth of the open `\*\shppict` group: a picture in it stands where the group does.
    pub(super) shppict_at: Option<usize>,
    pub(super) pict_defshp: bool,
}

impl Reader {
    pub(super) fn depth(&self) -> usize {
        self.stack.len()
    }

    /// Set the output aside (a header or footer starts) or put it back (it ended), returning the
    /// other one.
    pub(super) fn swap_output(&mut self, mut o: Output) -> Output {
        std::mem::swap(&mut o.body, &mut self.body);
        std::mem::swap(&mut o.para, &mut self.para);
        std::mem::swap(&mut o.para_has, &mut self.para_has);
        std::mem::swap(&mut o.bookmark_starts, &mut self.bookmark_starts);
        std::mem::swap(&mut o.table, &mut self.table);
        std::mem::swap(&mut o.row, &mut self.row);
        std::mem::swap(&mut o.cell, &mut self.cell);
        std::mem::swap(&mut o.defs, &mut self.defs);
        std::mem::swap(&mut o.def_cur, &mut self.def_cur);
        std::mem::swap(&mut o.row_header, &mut self.row_header);
        std::mem::swap(&mut o.row_rtl, &mut self.row_rtl);
        std::mem::swap(&mut o.table_rtl, &mut self.table_rtl);
        std::mem::swap(&mut o.rule_pending, &mut self.rule_pending);
        std::mem::swap(&mut o.table_rights, &mut self.table_rights);
        o
    }

    /// The border of the cell side being described, else of the paragraph side.
    pub(super) fn cell_border_slot(&mut self) -> Option<&mut Option<craft_wordmodel::props::Border>> {
        let (b, side) = match self.cell_side {
            Some(c) => (&mut self.def_cur.borders, c),
            None => (&mut self.st.borders, self.st.border_side?),
        };
        match side {
            't' => Some(&mut b.top),
            'l' => Some(&mut b.left),
            'b' => Some(&mut b.bottom),
            'r' => Some(&mut b.right),
            _ => None,
        }
    }

    /// A header or footer group starts: read it into an output of its own.
    pub(super) fn start_header_footer(&mut self, which: HeaderFooter) {
        let body = self.swap_output(Output::default());
        self.hf = Some((self.depth(), which, Box::new(body)));
        self.st.intbl = false;
    }

    /// The header or footer group closed: keep what it held and go back to the body.
    pub(super) fn end_header_footer(&mut self) {
        let Some((_, which, body)) = self.hf.take() else { return };
        self.attach_trailing_bookmark_ends();
        if self.para_has || !self.para.inlines.is_empty() {
            self.end_para(false);
        }
        self.close_table();
        let part = self.swap_output(*body);
        // A section names each one once; a repeat replaces it.
        self.hf_parts.retain(|(w, _)| *w != which);
        if self.hf_parts.len() < 16 {
            self.hf_parts.push((which, part.body));
        }
    }

    /// A footnote, endnote or comment group starts: read it into an output of its own.
    pub(super) fn start_sub(&mut self, comment: bool) {
        let numbered = !comment && std::mem::take(&mut self.note_numbered);
        // A note in a text box's text is not kept (it would have no place in the body).
        if self.overflow > 0 || self.notes.len() >= MAX_NOTES || self.comments.len() >= MAX_NOTES || self.in_shape_text() {
            self.st.dest = Dest::Skip;
            return;
        }
        let mark = if comment || numbered { String::new() } else { self.take_note_mark() };
        let saved = self.swap_output(Output::default());
        self.sub = Some(Sub { depth: self.depth(), comment, endnote: false, mark, saved: Box::new(saved) });
        self.st.intbl = false;
    }

    /// The mark the author typed for the note that starts here, taken out of the paragraph: the
    /// superscript text right before it (RTF 1.9.1, "Footnotes"). Empty when there is none, or
    /// it is longer than a mark can be.
    fn take_note_mark(&mut self) -> String {
        let inlines = &mut self.para.inlines;
        let mut mark = String::new();
        // Where it starts: other formatting on some of it splits it into several texts.
        let mut start = (inlines.len(), 0);
        for (i, inline) in inlines.iter().enumerate().rev() {
            let Inline::Text(t, Fmt { sup: true, .. }) = inline else { break };
            // Superscript text goes on from the marker of a note right before it.
            let at = t.rfind(MARK_CLOSE).map_or(0, |i| i + MARK_CLOSE.len_utf8());
            mark.insert_str(0, t.get(at..).unwrap_or_default());
            if mark.chars().count() > MAX_NOTE_MARK {
                return String::new();
            }
            start = (i, at);
            if at > 0 {
                break;
            }
        }
        if mark.trim().is_empty() {
            return String::new();
        }
        let (first, at) = start;
        inlines.truncate(if at > 0 { first + 1 } else { first });
        if at > 0
            && let Some(Inline::Text(t, _)) = inlines.last_mut()
        {
            t.truncate(at);
        }
        mark
    }

    /// A place marker as text in the current paragraph.
    pub(super) fn push_mark(&mut self, tag: char, n: i64, fmt: Fmt) {
        self.para.push_text(&format!("{MARK_OPEN}{tag}{n}{MARK_CLOSE}"), &fmt);
        self.para_has = true;
    }

    /// The footnote or comment group closed: keep its text and leave a marker in the body.
    pub(super) fn end_sub(&mut self) {
        let Some(sub) = self.sub.take() else { return };
        self.attach_trailing_bookmark_ends();
        if self.para_has || !self.para.inlines.is_empty() {
            self.end_para(false);
        }
        self.close_table();
        let fmt = self.stack.last().map(|s| s.fmt.clone()).unwrap_or_default();
        let mut inner = self.swap_output(*sub.saved);
        inner.body.truncate(MAX_NOTE_BLOCKS);
        if !sub.comment {
            self.push_mark('N', self.notes.len() as i64, fmt);
            self.notes.push(NoteData { endnote: sub.endnote, mark: sub.mark, blocks: inner.body });
            return;
        }
        let want = self.atn_ref.take().or(self.last_end.take());
        let id = match want {
            Some(i) if self.range_starts.contains(&i) && self.range_ends.contains(&i) && self.claimed.insert(i) => i,
            _ => {
                // No range of its own: the comment sits at this point.
                self.synth = self.synth.saturating_sub(1);
                let id = self.synth;
                self.push_mark('B', i64::from(id), fmt.clone());
                self.push_mark('E', i64::from(id), fmt);
                id
            }
        };
        let date =
            if !self.atn_date.is_empty() { std::mem::take(&mut self.atn_date) } else { self.atn_parts.take().map(iso_date).unwrap_or_default() };
        self.atn_parts = None;
        self.comments.push(CommentData {
            rtf_id: id,
            author: std::mem::take(&mut self.atn_author),
            initials: std::mem::take(&mut self.atn_initials),
            date,
            blocks: inner.body,
        });
    }

    /// A comment word's text group closed (`\atrfstart 3`, `\atnauthor Ann`…).
    pub(super) fn commit_atn(&mut self, kind: u8) {
        let text = std::mem::take(&mut self.atn_text);
        let text = text.trim();
        let id = text.parse::<i32>().ok();
        let fmt = self.stack.last().map(|s| s.fmt.clone()).unwrap_or_default();
        match kind {
            1 => {
                if let Some(id) = id {
                    self.range_starts.insert(id);
                    self.push_mark('B', i64::from(id), fmt);
                }
            }
            2 => {
                if let Some(id) = id {
                    self.range_ends.insert(id);
                    self.last_end = Some(id);
                    self.push_mark('E', i64::from(id), fmt);
                }
            }
            3 => self.atn_initials = text.to_string(),
            4 => self.atn_author = text.to_string(),
            5 => {
                // Either `\yr\mo\dy\hr\min` words (read as they came) or a packed date-time number.
                if let Some(parts) = self.atn_parts.take() {
                    self.atn_date = iso_date(parts);
                } else if let Some(n) = text.parse::<u32>().ok().filter(|n| *n != 0) {
                    self.atn_date = iso_date((1900 + ((n >> 20) & 0x1FF), (n >> 16) & 0xF, (n >> 11) & 0x1F, (n >> 6) & 0x1F, n & 0x3F));
                }
            }
            6 => self.atn_ref = id,
            _ => {}
        }
    }

    /// `\sect`: end the paragraph, and with it the section, which takes its formatting and the
    /// headers and footers read since the last break. Inside a header, footer or table, and past
    /// [`MAX_SECTIONS`], it only ends the paragraph.
    pub(super) fn end_section(&mut self) {
        self.end_para_mark();
        if self.hf.is_some() || self.sub.is_some() || self.st.intbl || self.section_parts.len() + 1 >= MAX_SECTIONS {
            return;
        }
        let props = self.sec.props(&self.page);
        if let Some(FBlock::Para(p)) = self.body.last_mut() {
            p.section = Some(Box::new(props));
            self.section_parts.push(std::mem::take(&mut self.hf_parts));
        }
    }

    /// A section formatting word: applied to the current section, unless it's inside a header
    /// or footer (whose `\sectd` isn't the body's). False when `w` isn't one.
    pub(super) fn section_word(&mut self, w: &str, p: Option<i32>) -> bool {
        use craft_wordmodel::section::{NumFormat, SectionStart};
        let on = p != Some(0);
        let pv = p.unwrap_or(0);
        // Shape text also uses the body reader, but its column controls are local to the box.
        let shape_column_word = matches!(w, "colno" | "colw" | "colsr") && self.in_shape_text();
        // Section words in a header, footer or note must not change the body's section.
        let mut scratch;
        let sec = if self.hf.is_some() || self.sub.is_some() || shape_column_word {
            scratch = SecFmt::default();
            &mut scratch
        } else {
            &mut self.sec
        };
        match w {
            "sectd" => *sec = SecFmt::default(),
            "titlepg" => sec.title_page = on,
            "pgwsxn" => sec.page.w = Some(pv),
            "pghsxn" => sec.page.h = Some(pv),
            "marglsxn" => sec.page.left = Some(pv),
            "margrsxn" => sec.page.right = Some(pv),
            "margtsxn" => sec.page.top = Some(pv),
            "margbsxn" => sec.page.bottom = Some(pv),
            "headery" => sec.page.header = Some(pv),
            "footery" => sec.page.footer = Some(pv),
            "lndscpsxn" => sec.page.landscape = on,
            "sbknone" => sec.start = SectionStart::Continuous,
            "sbkcol" => sec.start = SectionStart::NextColumn,
            "sbkpage" => sec.start = SectionStart::NextPage,
            "sbkeven" => sec.start = SectionStart::EvenPage,
            "sbkodd" => sec.start = SectionStart::OddPage,
            "cols" => sec.cols = Some(pv),
            "colsx" => sec.colsx = Some(pv),
            "colno" => sec.select_column(p),
            "colw" => {
                if let Some(width) = p.filter(|n| (1..=super::state::MAX_COLUMN_TWIPS).contains(n))
                    && let Some(column) = sec.column_mut()
                {
                    column.width = Some(width);
                }
            }
            "colsr" => {
                if let Some(gap) = p.filter(|n| (0..=super::state::MAX_COLUMN_TWIPS).contains(n))
                    && let Some(column) = sec.column_mut()
                {
                    column.gap = Some(gap);
                }
            }
            "linebetcol" => sec.linebetcol = on,
            "pgnrestart" => sec.pgn_restart = true,
            "pgncont" => sec.pgn_restart = false,
            "pgnstarts" => sec.pgn_start = Some(pv),
            "pgndec" => sec.pgn_fmt = NumFormat::Decimal,
            "pgnucrm" => sec.pgn_fmt = NumFormat::UpperRoman,
            "pgnlcrm" => sec.pgn_fmt = NumFormat::LowerRoman,
            "pgnucltr" => sec.pgn_fmt = NumFormat::UpperLetter,
            "pgnlcltr" => sec.pgn_fmt = NumFormat::LowerLetter,
            _ => return false,
        }
        true
    }

    pub(super) fn open(&mut self) {
        self.skip_chars = 0;
        if self.stack.len() >= MAX_GROUPS {
            self.overflow += 1;
            return;
        }
        self.stack.push(self.st.clone());
    }

    pub(super) fn close(&mut self) {
        // A group end decodes the multibyte bytes read in it, before the state is restored.
        self.finish_multibyte();
        self.skip_chars = 0;
        if self.overflow > 0 {
            self.overflow -= 1;
            return;
        }
        if self.sub.as_ref().is_some_and(|s| s.depth == self.depth()) {
            self.end_sub();
        }
        if self.closes_shape_text() {
            self.end_shape_text();
        }
        self.close_field_group();
        let closing = self.st.dest;
        // Destination-level commits.
        match closing {
            Dest::FontTbl if !self.font_name.is_empty() => self.commit_font(),
            Dest::StyleSheet if !self.style_name.is_empty() => self.commit_style(),
            Dest::RevTbl if !self.rev_name.trim().is_empty() => self.commit_author(),
            Dest::Info(k) if self.stack.last().is_none_or(|parent| parent.dest != closing) => {
                let t = std::mem::take(&mut self.info_text).trim().to_string();
                match k {
                    1 => self.meta.title = t,
                    2 => self.meta.author = t,
                    3 => self.meta.subject = t,
                    4 => self.meta.keywords = t,
                    5 => self.meta.description = t,
                    _ => {}
                }
            }
            Dest::Atn(k) => self.commit_atn(k),
            Dest::ShpSv => self.commit_shape_prop(),
            Dest::ShpInst if self.closes_shape_inst() => self.finish_shape(),
            _ => {}
        }
        let Some(mut prev) = self.stack.pop() else { return };
        // The end of old formatting read in the body: the formatting it holds is the change's
        // old formatting (nested old-formatting groups only change their parent's copy).
        if let Dest::OldProps(para) = closing
            && prev.dest == Dest::Body
        {
            if para {
                prev.chg_p.old = Some(Box::new(self.para_props(&self.st)));
            } else {
                prev.chg_c.old = Some(Box::new(std::mem::take(&mut self.st.old_words)));
                if let Some(a) = self.st.old_rev.0 {
                    prev.chg_c.auth = a;
                }
                if let Some(d) = self.st.old_rev.1 {
                    prev.chg_c.date = d;
                }
            }
        }
        if self.pict_depth.is_some_and(|d| self.depth() < d) {
            self.pict_depth = None;
            self.finish_pict();
        }
        let depth = self.depth();
        if let Some(bookmark) = self.bkmk.take_if(|b| depth < b.depth) {
            self.finish_bookmark(bookmark);
        }
        self.st = prev;
        self.after_shape_group();
        if self.hf.as_ref().is_some_and(|(d, _, _)| self.depth() < *d) {
            self.end_header_footer();
        }
    }

    pub(super) fn capture_bookmark(&mut self, end: bool) {
        self.bkmk = Some(BookmarkCapture { depth: self.depth(), end, name: String::new() });
    }

    fn finish_bookmark(&mut self, bookmark: BookmarkCapture) {
        let name = bookmark.name.trim();
        if name.is_empty() {
            return;
        }
        let inline = if bookmark.end {
            // An unmatched or duplicate end would otherwise create a paragraph of its own.
            let Some(ended) = self.bookmark_starts.get_mut(name) else { return };
            if std::mem::replace(ended, true) {
                return;
            }
            Inline::AnchorEnd(name.to_string())
        } else {
            self.bookmark_starts.entry(name.to_string()).or_insert(false);
            Inline::Anchor(name.to_string())
        };
        self.para.inlines.push(inline);
        self.para_has = true;
    }

    /// The last paragraph read into the current story, in the open cell, row or table or else the body.
    fn last_para_mut(&mut self) -> Option<&mut Para> {
        let blocks = if !self.cell.is_empty() {
            &mut self.cell
        } else if let Some(c) = self.row.last_mut() {
            &mut c.blocks
        } else if let Some(c) = self.table.last_mut().and_then(|r| r.last_mut()) {
            &mut c.blocks
        } else {
            &mut self.body
        };
        match blocks.last_mut() {
            Some(FBlock::Para(p)) => Some(p),
            _ => None,
        }
    }

    /// When the pending paragraph holds only bookmark ends, and the story is about to close, move
    /// them to the end of its last paragraph so that they don't make a paragraph (or cell) of their own.
    pub(super) fn attach_trailing_bookmark_ends(&mut self) {
        if self.para.inlines.is_empty() || !self.para.inlines.iter().all(|i| matches!(i, Inline::AnchorEnd(_))) {
            return;
        }
        let ends = std::mem::take(&mut self.para.inlines);
        match self.last_para_mut() {
            Some(p) => {
                p.inlines.extend(ends);
                self.para_has = false;
            }
            None => self.para.inlines = ends,
        }
    }

    pub(super) fn commit_author(&mut self) {
        let name = std::mem::take(&mut self.rev_name).trim().to_string();
        if self.rev_authors.len() < MAX_REV_AUTHORS {
            self.rev_authors.push(name);
        }
    }

    /// The tracked-change mark for `\revtbl` author index `i` and DTTM `dttm`; an index outside
    /// the table is "Unknown".
    pub(super) fn rev_mark(&self, i: i32, dttm: u32) -> model::RevMark {
        let author = usize::try_from(i).ok().and_then(|i| self.rev_authors.get(i)).cloned().unwrap_or_else(|| "Unknown".to_string());
        model::RevMark { author, date: dttm_to_iso(dttm).unwrap_or_default(), id: None }
    }

    /// `\par` (or `\sect`): end the paragraph, whose mark is tracked as inserted or deleted when the text
    /// at it is.
    pub(super) fn end_para_mark(&mut self) {
        let r = self.st.rev;
        self.para.mark_ins = r.ins.then(|| Box::new(self.rev_mark(r.auth, r.dttm)));
        self.para.mark_del = r.del.then(|| Box::new(self.rev_mark(r.authdel, r.dttmdel)));
        self.end_para(false);
    }

    /// End the current paragraph (`\par`, `\cell`).
    pub(super) fn end_para(&mut self, in_cell: bool) {
        self.para_seq += 1;
        self.note_numbered = false;
        let read = std::mem::take(&mut self.para);
        let props = self.para_props(&self.st);
        let mut p = Para { inlines: read.inlines, mark_ins: read.mark_ins, mark_del: read.mark_del, ..props };
        // Bookmark ends show nothing: an empty paragraph that only closes bookmarks is still a rule.
        if p.kind == Kind::Normal && p.inlines.iter().all(|i| matches!(i, Inline::AnchorEnd(_))) && self.rule_pending {
            p.kind = Kind::Rule;
        }
        self.rule_pending = false;
        let c = &self.st.chg_p;
        if let Some(old) = &c.old {
            p.fmt_change = Some(Box::new(model::FmtChange { mark: self.rev_mark(c.auth, c.date), old: (**old).clone() }));
        }
        // Headings, code, titles and quotes keep their style formatting implicit, in the text's
        // formatting and in the formatting before a tracked change alike. The style is the
        // file's when its name gave the kind (not an outline level on another style).
        let base = if self.style_kind(&self.st) == Some(p.kind) { self.style_base(p.kind, self.st.style) } else { style_fmt(p.kind) };
        for i in &mut p.inlines {
            if let Inline::Text(_, f) = i {
                drop_style_formatting(p.kind, &base, f);
                if let Some(c) = f.fmt_change.as_deref_mut() {
                    drop_style_formatting(p.kind, &base, &mut c.old);
                }
            }
        }
        self.para_has = false;
        if self.st.intbl || in_cell {
            self.cell.push(FBlock::Para(p));
        } else {
            self.close_table();
            self.body.push(FBlock::Para(p));
        }
    }

    pub(super) fn end_cell(&mut self) {
        self.end_para(true);
        let blocks = std::mem::take(&mut self.cell);
        if self.row.len() < 63 {
            self.row.push(Cell { blocks, ..Default::default() });
        }
    }

    pub(super) fn end_row(&mut self) {
        self.attach_trailing_bookmark_ends();
        if self.para_has {
            self.end_cell();
        }
        let mut cells = std::mem::take(&mut self.row);
        let defs = self.defs.clone();
        let mut out: Vec<Cell> = Vec::new();
        let mut rights: Vec<i32> = Vec::new();
        for (i, mut c) in cells.drain(..).enumerate() {
            let d = defs.get(i).cloned().unwrap_or_default();
            // A merged-in cell widens the cell it joins.
            if d.hmerge == 2
                && let Some(last) = rights.last_mut()
            {
                *last = d.right;
            } else {
                rights.push(d.right);
            }
            c.shading = d.shading;
            c.borders = d.borders.any_visible().then_some(d.borders);
            c.header = self.row_header;
            c.valign = d.valign;
            match d.vmerge {
                1 => c.rowspan = 2,
                2 => c.covered = true,
                _ => {}
            }
            if d.hmerge == 2
                && let Some(prev) = out.last_mut()
            {
                prev.colspan = (prev.colspan + 1).min(63);
                // The dropped cell's bookmark ends move to the end of the cell it joins.
                let ends: Vec<Inline> = c
                    .blocks
                    .iter_mut()
                    .filter_map(|b| if let FBlock::Para(p) = b { Some(p) } else { None })
                    .flat_map(|p| {
                        let (ends, rest) = std::mem::take(&mut p.inlines).into_iter().partition(|i| matches!(i, Inline::AnchorEnd(_)));
                        p.inlines = rest;
                        ends
                    })
                    .collect::<Vec<_>>();
                if !ends.is_empty() {
                    match prev.blocks.last_mut() {
                        Some(FBlock::Para(p)) => p.inlines.extend(ends),
                        _ => prev.blocks.push(FBlock::Para(Para { inlines: ends, ..Default::default() })),
                    }
                }
                continue;
            }
            out.push(c);
        }
        if !out.is_empty() && self.table.len() < craft_wordmodel::table::MAX_ROWS {
            rights.truncate(out.len());
            if self.table.is_empty() {
                self.table_rtl = self.row_rtl;
            }
            self.table.push(out);
            self.table_rights.push(rights);
        }
    }

    pub(super) fn close_table(&mut self) {
        if !self.row.is_empty() || !self.cell.is_empty() {
            if !self.cell.is_empty() {
                let blocks = std::mem::take(&mut self.cell);
                self.row.push(Cell { blocks, ..Default::default() });
            }
            self.end_row();
        }
        if !self.table.is_empty() {
            let mut rows = std::mem::take(&mut self.table);
            let rights = std::mem::take(&mut self.table_rights);
            let widths = column_grid(&mut rows, &rights);
            // Word draws only the borders the cells name: no grid style, each cell its own.
            let extra = std::mem::take(&mut self.table_rtl).then(|| Box::new(model::TableExtra { rtl: true, ..Default::default() }));
            self.body.push(FBlock::Table(FTable { rows, widths, borderless: true, extra, kept: None, wrap: None }));
        }
    }
}
