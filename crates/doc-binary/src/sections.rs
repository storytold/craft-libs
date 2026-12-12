//! Sections and headers/footers: `PlcfSed` → `Sed` → `Sepx` (grpprls of section sprms) and
//! the `Plcfhdd` stories of the header subdocument ([MS-DOC] §2.8.25, §2.9.244).

use craft_wordmodel::props::PropChange;
use craft_wordmodel::section::{Columns, LineNumberRestart, LineNumbering, SectionProps, SectionStart};

use crate::fib::{Fib, pair};
use crate::rmark::{self, PropRMark, Revisions};
use crate::sprm::{self, Prl};

/// Most sections we read.
const MAX_SECTIONS: usize = 1024;

// Section sprms ([MS-DOC] §2.6.4).
const S_BKC: u16 = 0x3009;
const S_TITLE_PAGE: u16 = 0x300A; // sprmSFTitlePage
const S_CCOLUMNS: u16 = 0x500B;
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
const S_LNC: u16 = 0x3013; // sprmSLnc
const S_NLNN_MOD: u16 = 0x5015; // sprmSNLnnMod
const S_DXA_LNN: u16 = 0x9016; // sprmSDxaLnn
const S_LNN_MIN: u16 = 0x501B; // sprmSLnnMin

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
        let mut old_snap: Option<(SectionProps, bool, bool, u32)> = None;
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
                        old_snap = if rmark::wall_on(prl.operand) { Some((props.clone(), explicit_orient, restart, page_num_start)) } else { None };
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
        drop_unnumbered(&mut props);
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
        if let Some((mut old, old_explicit, old_restart, old_page_num_start)) = old_snap
            && let Some(rev) = prop_rmark.revision(revs)
        {
            old.page_num_start = old_restart.then_some(old_page_num_start);
            drop_unnumbered(&mut old);
            infer_orient(&mut old, old_explicit);
            old.fmt_change = None;
            props.fmt_change = PropChange::boxed(rev, old);
        }
        out.push(Section { end_cp, props });
    }
    out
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
                s.columns = Columns { count: (c as u32).saturating_add(1).min(44), ..Default::default() };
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
        // Line numbering ([MS-DOC] §2.6.4): on only when sprmSNLnnMod gives an interval above 0.
        // The other three can come first, so they fill in a numbering that stays off until then
        // ([`drop_unnumbered`]).
        S_LNC => {
            let restart = match prl.operand.first() {
                Some(0) => LineNumberRestart::Page,
                Some(1) => LineNumberRestart::Section,
                Some(2) => LineNumberRestart::Continuous,
                _ => return,
            };
            line_numbers(s).restart = restart;
        }
        S_NLNN_MOD => {
            if let Some(v) = s16(prl) {
                line_numbers(s).count_by = (v.max(0) as u32).min(100);
            }
        }
        S_DXA_LNN => {
            if let Some(v) = s16(prl) {
                line_numbers(s).distance = tw(i32::from(v.max(0)));
            }
        }
        S_LNN_MIN => {
            if let Some(v) = s16(prl) {
                line_numbers(s).start = u32::from(v as u16).saturating_add(1);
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

/// The section's line numbering, made off (an interval of 0) when a line numbering sprm arrives
/// before the interval.
fn line_numbers(s: &mut SectionProps) -> &mut LineNumbering {
    s.line_numbers.get_or_insert_with(|| LineNumbering { count_by: 0, ..LineNumbering::default() })
}

/// No line numbering unless sprmSNLnnMod turned it on: Word numbers lines only with an
/// interval above 0, whatever the other line numbering sprms say.
fn drop_unnumbered(s: &mut SectionProps) {
    if s.line_numbers.as_ref().is_some_and(|l| l.count_by == 0) {
        s.line_numbers = None;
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
