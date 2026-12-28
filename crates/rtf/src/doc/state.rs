use craft_wordmodel::para::Anchor;
use craft_wordmodel::props::TableFloat;

use super::{Align, Cell, FBlock, Fmt, Para, Rgb, VAlign};

/// Most characters kept of one list level's `\leveltext` (a length, then up to 255 characters).
pub(super) const MAX_LEVEL_TEXT: usize = 256;

/// One level of an RTF list table (`\listlevel`): whether it is numbered, its number format
/// (`\levelnfc`), the number of its first item (`\levelstartat`) and its level text as read.
#[derive(Clone, Debug)]
pub(super) struct ListLevel {
    pub(super) ordered: bool,
    pub(super) format: craft_wordmodel::section::NumFormat,
    pub(super) start: u32,
    pub(super) text: String,
}

impl Default for ListLevel {
    fn default() -> Self {
        ListLevel { ordered: true, format: craft_wordmodel::section::NumFormat::Decimal, start: 1, text: String::new() }
    }
}

impl ListLevel {
    /// The number format of an RTF `\levelnfc` code, the MSONFC codes of Word's lists: 0x00 to
    /// 0x27 in the order of `NumFormat::ALL` (0x17 bullet), 0xFF none, any other decimal.
    pub(super) fn format_of(nfc: i32) -> craft_wordmodel::section::NumFormat {
        use craft_wordmodel::section::NumFormat;
        match nfc {
            255 => NumFormat::None,
            0..=0x27 => usize::try_from(nfc).ok().and_then(|i| NumFormat::ALL.get(i)).copied().unwrap_or(NumFormat::Decimal),
            _ => NumFormat::Decimal,
        }
    }

    /// The level text in Word's notation (`%1)`, `(%1)`, `%1.%2.`): the characters its first one
    /// counts, with the placeholders 0 to 8 as `%1` to `%9`. Empty when the file gave none. A
    /// length past the characters takes those there, without the `;` that ends the group's text.
    pub(super) fn word_text(&self) -> String {
        let mut chars = self.text.chars();
        let Some(len) = chars.next() else { return String::new() };
        let mut body: Vec<char> = chars.take(len as usize).collect();
        if body.len() < len as usize && body.last() == Some(&';') {
            body.pop();
        }
        let mut out = String::new();
        for c in body {
            match c as u32 {
                n @ 0..=8 => out.push_str(&format!("%{}", n + 1)),
                _ => out.push(c),
            }
        }
        out
    }

    /// The label the level's paragraphs show, when the file gave its level text: its format and
    /// text, or its bullet.
    pub(super) fn label(&self) -> Option<craft_flow::Label> {
        use craft_wordmodel::section::NumFormat;
        let text = self.word_text();
        if text.is_empty() || self.format == NumFormat::None {
            return None;
        }
        Some(craft_flow::Label::of_level(self.format, &text))
    }
}

/// Deepest group nesting we track; deeper groups share the innermost state.
pub(super) const MAX_GROUPS: usize = 512;

/// Largest picture we decode (bytes).
pub(super) const MAX_PICT: usize = 64 << 20;
/// Most notes, and most comments, one file may bring in.
pub(super) const MAX_NOTES: usize = 5_000;
/// Most blocks kept of one note's or comment's text.
pub(super) const MAX_NOTE_BLOCKS: usize = 500;
/// Brackets of a place marker in text: a note reference or a comment range end travels through the
/// flow model as `OPEN tag number CLOSE` (private-use characters, which both the reader and the
/// writer keep out of real text) and becomes an inline object once the document exists.
pub(super) const MARK_OPEN: char = '\u{F8F0}';
pub(super) const MARK_CLOSE: char = '\u{F8F1}';

/// Most sections we read (`\sect`); later breaks end paragraphs only.
pub(super) const MAX_SECTIONS: usize = 10_000;
pub(super) const MAX_SECTION_COLUMNS: usize = 45;
/// Word's 22" page limit, in twips.
pub(super) const MAX_COLUMN_TWIPS: i32 = 31_680;

// ---------------------------------------------------------------------------------------------
// Import

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Dest {
    Body,
    Skip,
    FontTbl,
    ColorTbl,
    StyleSheet,
    InfoRoot,
    Info(u8),
    Created,
    ListTable,
    /// A list level's `\leveltext`: its length, then its characters, a level number placeholder
    /// as the bytes 0 to 8 (#2085).
    LevelText,
    ListOverride,
    FldInst,
    Pict,
    Bookmark,
    /// A comment's text-valued word: 1 `\atrfstart`, 2 `\atrfend`, 3 `\atnid`, 4 `\atnauthor`,
    /// 5 `\atndate`/`\atntime`, 6 `\atnref`.
    Atn(u8),
    /// The author table of tracked changes (`\revtbl`).
    RevTbl,
    /// Formatting before a tracked change (`\oldpprops` when true, else `\oldcprops`): read
    /// into the group's own state, which the group's end keeps as the change's old formatting.
    OldProps(bool),
    /// A shape's description (`\shpinst`), and the name (`\sn`) and value (`\sv`) of one of
    /// its properties.
    ShpInst,
    ShpSn,
    ShpSv,
}

/// A footnote, endnote or comment group being read into an output of its own.
pub(super) struct Sub {
    pub(super) depth: usize,
    pub(super) comment: bool,
    pub(super) endnote: bool,
    pub(super) saved: Box<Output>,
}

/// A note read: its kind and text.
pub(super) struct NoteData {
    pub(super) endnote: bool,
    pub(super) blocks: Vec<FBlock>,
}

/// A comment read: the id its range markers carry, who wrote it and when, and its text.
pub(super) struct CommentData {
    pub(super) rtf_id: i32,
    pub(super) author: String,
    pub(super) initials: String,
    pub(super) date: String,
    pub(super) blocks: Vec<FBlock>,
}

/// A tracked formatting change being read (`\crauth`/`\crdate` with `\oldcprops`,
/// `\prauth`/`\prdate` with `\oldpprops`): author (`\revtbl` index), date (DTTM) and the old
/// formatting, once its group has been read.
#[derive(Clone, Debug, Default)]
pub(super) struct FmtRevSt<T> {
    pub(super) auth: i32,
    pub(super) date: u32,
    pub(super) old: Option<Box<T>>,
}

/// Character formatting words of an `\oldcprops` group, with their parameters.
type OldWords = Vec<(String, Option<i32>)>;

/// Most words kept from one `\oldcprops` group (hostile input).
pub(super) const MAX_OLD_WORDS: usize = 64;

/// Most authors read from a `\revtbl` (hostile input).
pub(super) const MAX_REV_AUTHORS: usize = 10_000;

/// Tracked-change character properties: `\revised` / `\deleted`, their authors (`\revtbl`
/// indices) and dates (DTTM).
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct RevSt {
    pub(super) ins: bool,
    pub(super) del: bool,
    pub(super) auth: i32,
    pub(super) authdel: i32,
    pub(super) dttm: u32,
    pub(super) dttmdel: u32,
}

/// Which header or footer a `\header…`/`\footer…` group is: footer or header, and the pages
/// (`\headerf` first, `\headerl` left = even, `\header`/`\headerr` the others).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct HeaderFooter {
    pub(super) footer: bool,
    pub(super) pages: HfPages,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum HfPages {
    Default,
    First,
    Even,
}

/// The reader's output so far, set aside while a header or footer is read.
#[derive(Default)]
pub(super) struct Output {
    pub(super) body: Vec<FBlock>,
    pub(super) para: Para,
    pub(super) para_has: bool,
    pub(super) bookmark_starts: std::collections::HashMap<String, bool>,
    pub(super) table: Vec<Vec<Cell>>,
    pub(super) row: Vec<Cell>,
    pub(super) cell: Vec<FBlock>,
    pub(super) defs: Vec<CellDef>,
    pub(super) def_cur: CellDef,
    pub(super) row_header: bool,
    pub(super) row_rtl: bool,
    pub(super) table_rtl: bool,
    pub(super) row_float: RowFloat,
    pub(super) table_float: Option<TableFloat>,
    pub(super) rule_pending: bool,
    pub(super) table_rights: Vec<Vec<i32>>,
}

#[derive(Clone, Debug)]
pub(super) struct St {
    pub(super) dest: Dest,
    pub(super) fmt: Fmt,
    pub(super) rev: RevSt,
    /// Tracked change of the character formatting (reset by `\plain`). Its old formatting is
    /// the `\oldcprops` words, applied on top of the run's formatting when text is read: Word
    /// writes only the properties that changed there.
    pub(super) chg_c: FmtRevSt<OldWords>,
    /// While an `\oldcprops` group is read: its character formatting words, and the author and
    /// date of the change (`\crauth`/`\crdate`, which Word writes inside the group).
    pub(super) old_words: OldWords,
    pub(super) old_rev: (Option<i32>, Option<u32>),
    /// Tracked change of the paragraph formatting (reset by `\pard`).
    pub(super) chg_p: FmtRevSt<Para>,
    pub(super) uc: usize,
    pub(super) hidden: bool,
    // Paragraph properties.
    pub(super) align: Option<Align>,
    /// `\rtlpar`: the paragraph reads right to left.
    pub(super) rtldir: Option<bool>,
    pub(super) style: i32,
    pub(super) intbl: bool,
    pub(super) ls: Option<i32>,
    pub(super) ilvl: u8,
    pub(super) outline: Option<u8>,
    pub(super) pagebb: bool,
    /// Widow control for this paragraph: `\widctlpar` on, `\nowidctlpar` off, none set
    /// follows the document-level `\widowctrl` (`w:widowControl`).
    pub(super) widctlpar: Option<bool>,
    /// The document-level `\widowctrl`, which `\pard` leaves alone like the other defaults.
    pub(super) widow_doc: bool,
    pub(super) field: Option<usize>,
    /// Inside a group of shapes (`\shpgrp`), whose members are not read as shapes of their own.
    pub(super) in_shpgrp: bool,
    /// The code page of the current font's charset (`\fcharset`), when it names one.
    pub(super) cp: Option<u16>,
    /// Space before/after (`\sb`, `\sa`), line spacing (`\sl`, `\slmult`) and indents
    /// (`\li`, `\ri`, `\fi`), twips.
    /// The paragraph's borders (`\brdrt`, `\brdrb`, `\brdrl`, `\brdrr`) and the side being
    /// described.
    pub(super) borders: craft_wordmodel::props::Borders,
    pub(super) border_side: Option<char>,
    /// `\chbrdr`: the border words that follow describe a border around the run, not the
    /// paragraph's. It is character formatting, so `\plain` clears it and `\pard` keeps it.
    pub(super) ch_brdr: bool,
    pub(super) sb: Option<i32>,
    pub(super) sa: Option<i32>,
    pub(super) sl: Option<i32>,
    pub(super) slmult: Option<bool>,
    pub(super) li: Option<i32>,
    pub(super) ri: Option<i32>,
    pub(super) fi: Option<i32>,
}

impl Default for St {
    fn default() -> Self {
        St {
            dest: Dest::Body,
            fmt: Fmt::default(),
            rev: RevSt::default(),
            chg_c: FmtRevSt::default(),
            chg_p: FmtRevSt::default(),
            old_words: Vec::new(),
            old_rev: (None, None),
            uc: 1,
            hidden: false,
            align: None,
            rtldir: None,
            style: 0,
            intbl: false,
            ls: None,
            ilvl: 0,
            outline: None,
            pagebb: false,
            widctlpar: None,
            widow_doc: false,
            field: None,
            in_shpgrp: false,
            cp: None,
            borders: Default::default(),
            border_side: None,
            ch_brdr: false,
            sb: None,
            sa: None,
            sl: None,
            slmult: None,
            li: None,
            ri: None,
            fi: None,
        }
    }
}

/// Farthest a floating table stands from its reference frame, points: Word's limit, 22 inches.
pub(super) const MAX_TABLE_OFFSET: f32 = 1584.0;

/// A floating table's offset or distance in points, from twips.
pub(super) fn table_offset(twips: i32) -> f32 {
    (twips as f32 / 20.0).clamp(-MAX_TABLE_OFFSET, MAX_TABLE_OFFSET)
}

/// Where the row definition floats its table (RTF 1.9.1, "Positioned Wrapped Tables").
#[derive(Clone, Copy, Default)]
pub(super) struct RowFloat {
    /// Set by the first word that places the table or gives its distance from the text.
    place: Option<TableFloat>,
    /// `\tabsnoovrlp`, which alone doesn't make the table float.
    pub(super) no_overlap: bool,
    /// `\tposyil`: the table stands at the height of the text it is in, whatever its frame.
    pub(super) inline_y: bool,
}

impl RowFloat {
    /// The place, over the reference frames RTF starts from (`\tphcol`, `\tpvmrg`).
    pub(super) fn place(&mut self) -> &mut TableFloat {
        self.place.get_or_insert(TableFloat { h_rel: Anchor::Column, v_rel: Anchor::Margin, ..Default::default() })
    }

    pub(super) fn get(self) -> Option<TableFloat> {
        let placed = self.place.map(|f| TableFloat { overlap: !self.no_overlap, ..f })?;
        Some(if self.inline_y { TableFloat { v_rel: Anchor::Paragraph, y: 0.0, v_align: None, ..placed } } else { placed })
    }
}

#[derive(Default, Clone)]
pub(super) struct CellDef {
    pub(super) vmerge: u8,
    pub(super) hmerge: u8,
    pub(super) shading: Option<Rgb>,
    pub(super) right: i32,
    /// The borders the cell names (`\clbrdrt` … `\clbrdrr`, each with its line style, `\brdrw`
    /// width and `\brdrcf` colour).
    pub(super) borders: craft_wordmodel::props::Borders,
    pub(super) valign: Option<VAlign>,
}

/// Page size and margins in twips (`\paperw`, `\margl`… and their `…sxn` section forms).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct PageGeom {
    pub(super) w: Option<i32>,
    pub(super) h: Option<i32>,
    pub(super) left: Option<i32>,
    pub(super) right: Option<i32>,
    pub(super) top: Option<i32>,
    pub(super) bottom: Option<i32>,
    pub(super) header: Option<i32>,
    pub(super) footer: Option<i32>,
    pub(super) landscape: bool,
}

impl PageGeom {
    /// The section properties these give, Word's defaults where the file names none.
    fn section(&self) -> craft_wordmodel::SectionProps {
        let mut s = craft_wordmodel::SectionProps::default();
        // Twips to points, ignoring nonsense (zero, negative, or beyond Word's 22").
        let pt = |v: Option<i32>, lo: f32, hi: f32| v.map(|t| t as f32 / 20.0).filter(|v| v.is_finite() && (lo..=hi).contains(v));
        if let Some(w) = pt(self.w, 72.0, 1584.0) {
            s.page_w = w;
        }
        if let Some(h) = pt(self.h, 72.0, 1584.0) {
            s.page_h = h;
        }
        if self.landscape && s.page_w < s.page_h {
            std::mem::swap(&mut s.page_w, &mut s.page_h);
        }
        s.landscape = s.page_w > s.page_h;
        for (v, f) in [
            (self.left, &mut s.margin_left),
            (self.right, &mut s.margin_right),
            (self.top, &mut s.margin_top),
            (self.bottom, &mut s.margin_bottom),
            (self.header, &mut s.header),
            (self.footer, &mut s.footer),
        ] {
            if let Some(v) = pt(v, 0.0, 720.0) {
                *f = v;
            }
        }
        // Margins that leave no room for text fall back to Word's.
        let d = craft_wordmodel::SectionProps::default();
        if s.page_w - s.margin_left - s.margin_right < 72.0 {
            (s.margin_left, s.margin_right) = (d.margin_left, d.margin_right);
        }
        if s.page_h - s.margin_top - s.margin_bottom < 72.0 {
            (s.margin_top, s.margin_bottom) = (d.margin_top, d.margin_bottom);
        }
        s
    }
}

#[derive(Clone, Debug, Default)]
pub(super) struct ColumnSpec {
    pub(super) width: Option<i32>,
    pub(super) gap: Option<i32>,
}

/// Section formatting (`\sectd` resets it): the section's page words (`\pgwsxn`…, over the
/// document's `\paperw`…), its break, columns, page numbering and title page.
#[derive(Clone, Debug, Default)]
pub(super) struct SecFmt {
    pub(super) page: PageGeom,
    pub(super) start: craft_wordmodel::section::SectionStart,
    pub(super) cols: Option<i32>,
    pub(super) colsx: Option<i32>,
    column_index: Option<usize>,
    column_specs: Vec<ColumnSpec>,
    pub(super) linebetcol: bool,
    pub(super) pgn_restart: bool,
    pub(super) pgn_start: Option<i32>,
    pub(super) pgn_fmt: craft_wordmodel::section::NumFormat,
    pub(super) title_page: bool,
}

impl SecFmt {
    pub(super) fn select_column(&mut self, number: Option<i32>) {
        self.column_index = number.filter(|n| (1..=MAX_SECTION_COLUMNS as i32).contains(n)).map(|n| (n - 1) as usize);
    }

    pub(super) fn column_mut(&mut self) -> Option<&mut ColumnSpec> {
        let index = self.column_index?;
        self.column_specs.resize(self.column_specs.len().max(index + 1), ColumnSpec::default());
        self.column_specs.get_mut(index)
    }

    /// The section's properties over the document's page (`doc`); headers and footers unset.
    pub(super) fn props(&self, doc: &PageGeom) -> craft_wordmodel::SectionProps {
        let p = &self.page;
        let page = PageGeom {
            w: p.w.or(doc.w),
            h: p.h.or(doc.h),
            left: p.left.or(doc.left),
            right: p.right.or(doc.right),
            top: p.top.or(doc.top),
            bottom: p.bottom.or(doc.bottom),
            header: p.header.or(doc.header),
            footer: p.footer.or(doc.footer),
            // A section that gives its own page size or orientation has its own orientation;
            // the document's `\landscape` only applies to sections that give neither.
            landscape: if p.w.is_some() || p.h.is_some() || p.landscape { p.landscape } else { doc.landscape },
        };
        let mut s = page.section();
        s.start = self.start;
        if let Some(n) = self.cols {
            s.columns.count = n.clamp(1, MAX_SECTION_COLUMNS as i32) as u32;
        }
        if let Some(x) = self.colsx {
            s.columns.space = (x as f32 / 20.0).clamp(0.0, 1584.0);
        }
        let count = s.columns.count as usize;
        if count > 1
            && let Some(specs) = self.column_specs.get(..count)
        {
            // The model needs a width for each column. An incomplete definition keeps the
            // equal layout. An unstated gap uses the section gap, except after the last column.
            s.columns.widths = specs
                .iter()
                .enumerate()
                .map(|(index, spec)| {
                    let width = spec.width? as f32 / 20.0;
                    let gap = spec.gap.map_or_else(|| if index + 1 == count { 0.0 } else { s.columns.space }, |twips| twips as f32 / 20.0);
                    Some((width, gap))
                })
                .collect::<Option<Vec<_>>>()
                .unwrap_or_default();
        }
        s.columns.separator = self.linebetcol;
        if self.pgn_restart {
            s.page_num_start = Some(self.pgn_start.unwrap_or(1).clamp(0, 32_767) as u32);
        }
        s.page_num_format = self.pgn_fmt;
        s.title_page = self.title_page;
        s
    }
}
