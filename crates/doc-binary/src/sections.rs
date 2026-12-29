//! Sections and headers/footers: `PlcfSed` → `Sed` → `Sepx` (grpprls of section sprms) and
//! the `Plcfhdd` stories of the header subdocument ([MS-DOC] §2.8.25, §2.9.244).

use craft_wordmodel::props::PropChange;
use craft_wordmodel::section::{Columns, SectionProps, SectionStart};

use crate::fib::{Fib, pair};
use crate::rmark::{self, PropRMark, Revisions};
use crate::sprm::{self, Prl};

/// Most sections we read.
const MAX_SECTIONS: usize = 1024;
/// Most columns of a section.
const MAX_COLUMNS: u32 = 44;

// Section sprms ([MS-DOC] §2.6.4).
const S_BKC: u16 = 0x3009;
const S_TITLE_PAGE: u16 = 0x300A; // sprmSFTitlePage
const S_CCOLUMNS: u16 = 0x500B;
const S_DXA_COLUMNS: u16 = 0x900C; // the space between columns
const S_EVENLY_SPACED: u16 = 0x3005; // sprmSFEvenlySpaced
const S_COLUMN_WIDTH: u16 = 0xF203; // sprmSDxaColWidth
const S_COLUMN_SPACING: u16 = 0xF204; // sprmSDxaColSpacing
const S_LINE_BETWEEN: u16 = 0x3019; // sprmSLBetween
const S_NFC_PGN: u16 = 0x300E; // sprmSNfcPgn
const S_PGN_RESTART: u16 = 0x3011; // sprmSFPgnRestart
const S_PGN_START97: u16 = 0x501C; // sprmSPgnStart97
const S_PGN_START: u16 = 0x7044; // sprmSPgnStart
const S_ORIENTATION: u16 = 0x301D; // sprmSBOrientation
const S_HDR_TOP: u16 = 0xB017;
const S_HDR_BOTTOM: u16 = 0xB018;
const S_XA_PAGE: u16 = 0xB01F;
const S_YA_PAGE: u16 = 0xB020;
const S_DXA_LEFT: u16 = 0xB021;
const S_DXA_RIGHT: u16 = 0xB022;
const S_DYA_TOP: u16 = 0x9023;
const S_DYA_BOTTOM: u16 = 0x9024;
const S_DXA_GUTTER: u16 = 0xB025;

/// One section: covers paragraphs up to (excluding) `end_cp`, with its properties.
pub(crate) struct Section {
    pub(crate) end_cp: u32,
    pub(crate) props: SectionProps,
}

/// Parse `PlcfSed` and each section's `Sepx` grpprl.
pub(crate) fn parse(word: &[u8], table: &[u8], fib: &Fib, revs: &Revisions) -> Vec<Section> {
    let Some((fc, lcb)) = fib.pair(pair::PLCF_SED) else { return Vec::new() };
    let Some(plc) = table.get(fc as usize..(fc as usize).saturating_add(lcb as usize)) else { return Vec::new() };
    // PlcSed: aCp[n+1] u32s + aSed[n] (Sed = fn 2, fcSepx 4, fnMpr 2, fcMpr 4).
    if plc.len() < 4 || (plc.len() - 4) % 16 != 0 {
        return Vec::new();
    }
    let n = (plc.len() - 4) / 16;
    let cp_at = |i: usize| -> Option<u32> { plc.get(i * 4..i * 4 + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])) };
    let mut out = Vec::with_capacity(n.min(MAX_SECTIONS));
    for i in 0..n.min(MAX_SECTIONS) {
        let Some(end_cp) = cp_at(i + 1) else { break };
        let sed_at = (n + 1) * 4 + i * 12;
        let fc_sepx = plc.get(sed_at + 2..sed_at + 6).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])).unwrap_or(0xFFFF_FFFF);
        let mut props = SectionProps::default();
        // [MS-DOC] 2.6.4: restart and start are independent, defaulting to false and 0.
        // Resolve them after the group; a start can precede its restart flag.
        let mut restart = false;
        let mut page_num_start = 0;
        // Sepx: cb u16, then a grpprl of section sprms.
        let mut explicit_orient = false;
        // Columns of equal width have no widths of their own, whatever is stated before or after.
        let mut evenly_spaced = false;
        let mut old_snap: Option<(SectionProps, bool, bool, u32, bool)> = None;
        let mut prop_rmark = PropRMark::default();
        if let Some(grpprl) =
            word.get(fc_sepx as usize..).and_then(|sepx| sepx.get(..2).map(|b| u16::from_le_bytes([b[0], b[1]]) as usize)).and_then(|cb| {
                let at = (fc_sepx as usize).checked_add(2)?;
                word.get(at..at.checked_add(cb)?)
            })
        {
            for prl in sprm::iter(grpprl) {
                match prl.op {
                    rmark::S_WALL => {
                        old_snap = if rmark::wall_on(prl.operand) {
                            Some((props.clone(), explicit_orient, restart, page_num_start, evenly_spaced))
                        } else {
                            None
                        };
                    }
                    rmark::S_PROP_RMARK | rmark::S_PROP_RMARK_90 => prop_rmark.apply(prl.operand),
                    _ => {
                        // Only a defined operand counts as explicit; anything else leaves the
                        // orientation to the page shape.
                        if prl.op == S_ORIENTATION && matches!(prl.operand.first(), Some(1 | 2)) {
                            explicit_orient = true;
                        }
                        // Property storage (2.2.5) applies records in order. Retain the last
                        // valid start, including the full-width form after its legacy form.
                        match prl.op {
                            S_EVENLY_SPACED => evenly_spaced = prl.operand.first().is_some_and(|&v| v != 0),
                            S_PGN_RESTART => match prl.operand.first() {
                                Some(0) => restart = false,
                                Some(1) => restart = true,
                                _ => {}
                            },
                            S_PGN_START97 => {
                                if let [b0, b1, ..] = prl.operand {
                                    page_num_start = u16::from_le_bytes([*b0, *b1]) as u32;
                                }
                            }
                            S_PGN_START => {
                                if let [b0, b1, b2, b3, ..] = prl.operand {
                                    let value = u32::from_le_bytes([*b0, *b1, *b2, *b3]);
                                    if value <= 0x7FFF_FFFE {
                                        page_num_start = value;
                                    }
                                }
                            }
                            _ => apply_section(&mut props, &prl),
                        }
                    }
                }
            }
        }
        props.page_num_start = restart.then_some(page_num_start);
        let infer_orient = |p: &mut SectionProps, explicit: bool| {
            if !explicit {
                if p.page_w < p.page_h {
                    p.landscape = false;
                } else if p.page_w > p.page_h {
                    p.landscape = true;
                }
            }
        };
        // Without an explicit orientation sprm, infer it from the page shape.
        infer_orient(&mut props, explicit_orient);
        keep_whole_widths(&mut props.columns, evenly_spaced);
        if let Some((mut old, old_explicit, old_restart, old_page_num_start, old_evenly_spaced)) = old_snap
            && let Some(rev) = prop_rmark.revision(revs)
        {
            old.page_num_start = old_restart.then_some(old_page_num_start);
            infer_orient(&mut old, old_explicit);
            keep_whole_widths(&mut old.columns, old_evenly_spaced);
            old.fmt_change = None;
            props.fmt_change = PropChange::boxed(rev, old);
        }
        out.push(Section { end_cp, props });
    }
    out
}

/// Columns are of unequal width only when each has one of its own and they are not evenly spaced.
fn keep_whole_widths(columns: &mut Columns, evenly_spaced: bool) {
    if evenly_spaced || columns.count < 2 || columns.widths.len() != columns.count as usize || columns.widths.iter().any(|(width, _)| *width <= 0.0) {
        columns.widths.clear();
    }
}

/// Apply a section sprm to the model's section properties. All the measurement sprms here
/// carry 16-bit twip operands ([MS-DOC] §2.6.4).
fn apply_section(s: &mut SectionProps, prl: &Prl) {
    let tw = |v: i32| (v as f32 / 20.0).clamp(0.0, 1584.0);
    let s16 = |prl: &Prl| -> Option<i16> {
        match prl.operand {
            [b0, b1, ..] => Some(i16::from_le_bytes([*b0, *b1])),
            _ => None,
        }
    };
    match prl.op {
        S_BKC => {
            s.start = match prl.operand.first().copied().unwrap_or(2) {
                // SBkcOperand ([MS-DOC] sprmSBkc): bkcContinuous, bkcNewColumn, bkcNewPage,
                // bkcEvenPage, bkcOddPage; anything else falls back to the default (new page).
                0 => SectionStart::Continuous,
                1 => SectionStart::NextColumn,
                3 => SectionStart::EvenPage,
                4 => SectionStart::OddPage,
                _ => SectionStart::NextPage,
            };
        }
        S_TITLE_PAGE => s.title_page = prl.operand.first().is_some_and(|&v| v != 0),
        S_CCOLUMNS => {
            if let Some(c) = s16(prl) {
                s.columns.count = (c as u32).saturating_add(1).min(MAX_COLUMNS);
            }
        }
        S_DXA_COLUMNS => {
            if let Some(v) = s16(prl) {
                s.columns.space = tw(v as i32);
            }
        }
        S_LINE_BETWEEN => s.columns.separator = prl.operand.first().is_some_and(|&v| v != 0),
        // A column's number, then its width or the space after it.
        S_COLUMN_WIDTH | S_COLUMN_SPACING => {
            if let [col, b0, b1, ..] = prl.operand
                && u32::from(*col) < MAX_COLUMNS
            {
                let at = usize::from(*col);
                if s.columns.widths.len() <= at {
                    s.columns.widths.resize(at + 1, (0.0, 0.0));
                }
                if let Some((width, space)) = s.columns.widths.get_mut(at) {
                    let v = tw(i16::from_le_bytes([*b0, *b1]) as i32);
                    *(if prl.op == S_COLUMN_WIDTH { width } else { space }) = v;
                }
            }
        }
        S_NFC_PGN => {
            if let Some(&format) = prl.operand.first() {
                s.page_num_format = crate::list::num_format(format);
            }
        }
        // SBOrientationOperand ([MS-DOC] §2.9.236): 1 portrait, 2 landscape.
        S_ORIENTATION => match prl.operand.first() {
            Some(1) => s.landscape = false,
            Some(2) => s.landscape = true,
            _ => {}
        },
        S_HDR_TOP => {
            if let Some(v) = s16(prl) {
                s.header = tw(v as i32);
            }
        }
        S_HDR_BOTTOM => {
            if let Some(v) = s16(prl) {
                s.footer = tw(v as i32);
            }
        }
        S_XA_PAGE => {
            if let Some(v) = s16(prl) {
                s.page_w = tw(v as i32).max(7.2);
            }
        }
        S_YA_PAGE => {
            if let Some(v) = s16(prl) {
                s.page_h = tw(v as i32).max(7.2);
            }
        }
        S_DXA_LEFT => {
            if let Some(v) = s16(prl) {
                s.margin_left = tw(v as i32);
            }
        }
        S_DXA_RIGHT => {
            if let Some(v) = s16(prl) {
                s.margin_right = tw(v as i32);
            }
        }
        S_DYA_TOP => {
            if let Some(v) = s16(prl) {
                s.margin_top = tw(v as i32);
            }
        }
        S_DYA_BOTTOM => {
            if let Some(v) = s16(prl) {
                s.margin_bottom = tw(v as i32);
            }
        }
        S_DXA_GUTTER => {
            if let Some(v) = s16(prl) {
                s.gutter = tw(v as i32);
            }
        }
        _ => {}
    }
}

/// The header stories' CP ranges from `Plcfhdd` (a PLC of bare CPs): story i spans
/// `[cps[i], cps[i+1])`. Stories 0-5 are footnote/endnote separators; every section then owns
/// six stories in the order even header, odd (default) header, even footer, odd (default)
/// footer, first header, first footer. The CPs are relative to the header subdocument.
///
/// The CPs of a well-formed PLC ascend, so the stories are disjoint. A story starting before
/// the end of an earlier one (a hostile table pointing many sections at the same text, each
/// read into its own part) is left empty, like a slot linked to the previous section's:
/// every subdocument CP becomes at most one story.
pub(crate) fn header_stories(table: &[u8], fib: &Fib) -> Vec<(u32, u32)> {
    let Some((fc, lcb)) = fib.pair(pair::PLCF_HDD) else { return Vec::new() };
    let Some(plc) = table.get(fc as usize..(fc as usize).saturating_add(lcb as usize)) else { return Vec::new() };
    // Only the six separator stories and six per section (at most 1024) are ever used.
    let n = (lcb as usize / 4).min(6 + 6 * MAX_SECTIONS + 1);
    let cp_at = |i: usize| -> Option<u32> { plc.get(i * 4..i * 4 + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])) };
    let mut stories = Vec::with_capacity(n);
    let mut kept_to = 0u32;
    for i in 0..n.saturating_sub(1) {
        if let (Some(a), Some(b)) = (cp_at(i), cp_at(i + 1)) {
            let b = if a < kept_to { a } else { b.max(a) };
            kept_to = kept_to.max(b);
            stories.push((a, b));
        }
    }
    stories
}
