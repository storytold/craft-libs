//! Scenarist SCC (`.scc`): CEA-608 byte pairs with SMPTE timecodes at 29.97 fps.
//!
//! ```text
//! Scenarist_SCC V1.0
//!
//! 00:00:00;00 9420 9420 94ae 94ae 1370 1370 c845 4c4c cf80 942f 942f
//!
//! 00:00:02;00 942c 942c
//! ```
//!
//! A tab separates the timecode from the code words. Each line's pairs are sent one per frame
//! starting at its timecode. **Reading** runs a channel-1
//! CEA-608 decoder (pop-on, roll-up, paint-on; redundant control codes ignored) and emits a cue
//! whenever the displayed memory changes or an End of Caption swaps it, so neighbours with the
//! same text stay separate cues; italics and underline become `<i>` and `<u>`. **Writing** produces pop-on captions: for each cue the
//! load (RCL, ENM, PAC + tab offset per row, text) is scheduled into free frames before the cue so
//! its End of Caption lands exactly on the cue start; an Erase Displayed Memory clears it at the
//! cue end (omitted when the next caption replaces it). A caption that cannot be loaded before it
//! starts shows once loaded; an MCC with a packet on every frame paints such a first caption on
//! instead. Text painted on reads as one caption from its first characters. Rows are bottom-aligned (row 15 last),
//! centred, wrapped at 32 columns; characters outside the 608 sets are dropped (see
//! [`crate::charset_warnings`]).

use std::collections::BTreeMap;

use crate::time::{FrameRate, Tick, fields_to_frames, frames_to_fields};

use crate::cea608::{self, Encoded, misc};
use crate::{Cue, Document, Error, Result};

/// SCC is always 29.97 fps.
pub const RATE: FrameRate = FrameRate::FPS_29_97;
const COLS: usize = 32;
const HEADER: &str = "Scenarist_SCC V1.0";

/// Parse `HH:MM:SS:FF` / `HH:MM:SS;FF` (drop-frame when any separator is `;` or `.`).
pub fn parse_timecode(s: &str) -> Option<i64> {
    let df = s.contains([';', '.', ',']);
    let parts: Vec<&str> = s.split([':', ';', '.', ',']).collect();
    let [h, m, sec, f] = parts.as_slice() else { return None };
    let n = |p: &str| if (1..=3).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_digit()) { p.parse::<i64>().ok() } else { None };
    let (h, m, sec, f) = (n(h)?, n(m)?, n(sec)?, n(f)?);
    if m >= 60 || sec >= 60 || f >= 30 {
        return None;
    }
    Some(fields_to_frames(h, m, sec, f, RATE, df))
}

pub fn format_timecode(frame: i64, drop_frame: bool) -> String {
    let (_, h, m, s, f) = frames_to_fields(frame.max(0), RATE, drop_frame);
    format!("{h:02}:{m:02}:{s:02}{}{f:02}", if drop_frame { ';' } else { ':' })
}

// ------------------------------------------------------------------------------------------------
// Decoder
// ------------------------------------------------------------------------------------------------

type Memory = [[Option<Cell>; COLS]; 15];

/// The style a preamble or mid-row code gives the text after it.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Pen {
    italic: bool,
    underline: bool,
}

impl Pen {
    /// The style in the low five bits of a preamble code or the low four of a mid-row code: an
    /// underline bit, and seven colours or italics (a preamble with an indent has neither).
    fn of(b2: u8) -> Self {
        Self { italic: b2 & 0x1e == 0x0e, underline: b2 & 1 != 0 }
    }
}

/// A character shown, and its style.
#[derive(Clone, Copy)]
struct Cell {
    ch: char,
    pen: Pen,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    PopOn,
    RollUp(usize),
    PaintOn,
}

/// The cue being shown.
struct Open {
    start: i64,
    /// Its characters.
    plain: String,
    /// The same as cue text.
    text: String,
}

struct Decoder {
    displayed: Memory,
    hidden: Memory,
    mode: Mode,
    row: usize,
    col: usize,
    pen: Pen,
    /// Last control pair (for redundancy filtering).
    last_ctrl: Option<(u8, u8)>,
    /// Channel of the current data (true = channel 1).
    ch1: bool,
    /// Cue being shown.
    open: Option<Open>,
    cues: Vec<(i64, i64, String)>,
}

/// The rows of a memory that show something, without the empty cells round their text.
fn text_rows(m: &Memory) -> impl Iterator<Item = &[Option<Cell>]> {
    let shows = |c: &Option<Cell>| c.is_some_and(|c| !c.ch.is_whitespace());
    m.iter().filter_map(move |r| {
        let (first, last) = (r.iter().position(shows)?, r.iter().rposition(shows)?);
        r.get(first..=last)
    })
}

/// The characters a memory shows.
fn memory_text(m: &Memory) -> String {
    text_rows(m).map(|r| r.iter().map(|c| c.map_or(' ', |c| c.ch)).collect::<String>()).collect::<Vec<_>>().join("\n")
}

/// The text a memory shows as cue text: italic and underlined runs in tags, and a `<` or a `&` that
/// would read as an entity as one.
fn memory_markup(m: &Memory) -> String {
    let mut out = String::new();
    let mut pen = Pen::default();
    let close = |out: &mut String, pen: Pen| {
        out.push_str(if pen.underline { "</u>" } else { "" });
        out.push_str(if pen.italic { "</i>" } else { "" });
    };
    for (n, row) in text_rows(m).enumerate() {
        // Spaces between two runs, and a line break, go outside the tags unless both have them.
        let mut gap = String::from(if n > 0 { "\n" } else { "" });
        for (at, cell) in row.iter().enumerate() {
            let Some(cell) = cell.filter(|c| !c.ch.is_whitespace()) else {
                gap.push(cell.map_or(' ', |c| c.ch));
                continue;
            };
            let same = cell.pen == pen;
            if !same {
                close(&mut out, pen);
            }
            out.push_str(&std::mem::take(&mut gap));
            if !same {
                out.push_str(if cell.pen.italic { "<i>" } else { "" });
                out.push_str(if cell.pen.underline { "<u>" } else { "" });
                pen = cell.pen;
            }
            match cell.ch {
                '<' => out.push_str("&lt;"),
                '&' if crate::entity_at(&row.iter().skip(at).map_while(|c| c.map(|c| c.ch)).collect::<String>()).is_some() => out.push_str("&amp;"),
                c => out.push(c),
            }
        }
    }
    close(&mut out, pen);
    out
}

impl Decoder {
    fn new() -> Self {
        Self {
            displayed: [[None; COLS]; 15],
            hidden: [[None; COLS]; 15],
            mode: Mode::PopOn,
            row: 14,
            col: 0,
            pen: Pen::default(),
            last_ctrl: None,
            ch1: true,
            open: None,
            cues: Vec::new(),
        }
    }

    fn target(&mut self) -> &mut Memory {
        if self.mode == Mode::PopOn { &mut self.hidden } else { &mut self.displayed }
    }

    fn put(&mut self, c: char) {
        let (r, col) = (self.row, self.col.min(COLS - 1));
        let pen = self.pen;
        self.target()[r][col] = Some(Cell { ch: c, pen });
        self.col = (self.col + 1).min(COLS - 1);
    }

    /// Displayed memory may have changed at frame `f`: close/open cues. Text painted on after
    /// the text already shown is the same caption arriving, so it stays one cue from its first
    /// characters.
    fn sync(&mut self, f: i64) {
        let now = memory_text(&self.displayed);
        let grows = |open: &Open| now == open.plain || self.mode == Mode::PaintOn && now.starts_with(&open.plain);
        if self.open.as_ref().is_none_or(|open| !grows(open)) {
            self.close(f);
            if now.is_empty() {
                return;
            }
            self.open = Some(Open { start: f, plain: String::new(), text: String::new() });
        }
        self.show(now);
    }

    /// Give the cue being shown the text of the displayed memory, whose characters are `plain`.
    fn show(&mut self, plain: String) {
        // The same characters can be painted again in another style.
        if let Some(open) = self.open.as_mut() {
            open.text = memory_markup(&self.displayed);
            open.plain = plain;
        }
    }

    /// End the cue being shown at frame `f` (dropped if it never reached a frame).
    fn close(&mut self, f: i64) {
        if let Some(open) = self.open.take()
            && f > open.start
        {
            self.cues.push((open.start, f, open.text));
        }
    }

    fn pair(&mut self, f: i64, b1: u8, b2: u8) {
        let (b1, b2) = (b1 & 0x7f, b2 & 0x7f);
        if (0x10..=0x1f).contains(&b1) {
            if self.last_ctrl == Some((b1, b2)) {
                self.last_ctrl = None;
                return;
            }
            self.last_ctrl = Some((b1, b2));
            self.ch1 = b1 & 0x08 == 0;
            if !self.ch1 {
                return;
            }
            self.control(f, b1 & 0x17, b2);
            return;
        }
        self.last_ctrl = None;
        if !self.ch1 {
            return;
        }
        for b in [b1, b2] {
            if let Some(c) = cea608::basic_char(b) {
                self.put(c);
            }
        }
        if self.mode != Mode::PopOn {
            self.sync(f);
        }
    }

    fn control(&mut self, f: i64, b1: u8, b2: u8) {
        // b1 has the channel bit cleared; 0x14/0x15 both carry misc codes (field 1 / 2 variants)
        if (b1 == 0x14 || b1 == 0x15) && (0x20..=0x2f).contains(&b2) {
            match b2 {
                misc::RCL => self.mode = Mode::PopOn,
                misc::RDC => self.mode = Mode::PaintOn,
                misc::RU2 | misc::RU3 | misc::RU4 => {
                    let n = (b2 - misc::RU2) as usize + 2;
                    if !matches!(self.mode, Mode::RollUp(_)) {
                        self.displayed = [[None; COLS]; 15];
                        self.row = 14;
                    }
                    self.mode = Mode::RollUp(n);
                    self.col = 0;
                }
                misc::BS => {
                    self.col = self.col.saturating_sub(1);
                    let (r, c) = (self.row, self.col);
                    self.target()[r][c] = None;
                }
                misc::DER => {
                    let (r, c) = (self.row, self.col);
                    for x in c..COLS {
                        self.target()[r][x] = None;
                    }
                }
                misc::EDM => self.displayed = [[None; COLS]; 15],
                misc::ENM => self.hidden = [[None; COLS]; 15],
                misc::EOC => {
                    std::mem::swap(&mut self.displayed, &mut self.hidden);
                    self.mode = Mode::PopOn;
                    // each swap presents its own caption, even one reading the same as the last
                    self.close(f);
                }
                misc::CR => {
                    if let Mode::RollUp(n) = self.mode {
                        let top = self.row + 1 - n.min(self.row + 1);
                        for r in top..self.row {
                            self.displayed[r] = self.displayed[r + 1];
                        }
                        if top > 0 {
                            self.displayed[top - 1] = [None; COLS];
                        }
                        self.displayed[self.row] = [None; COLS];
                        self.col = 0;
                        self.pen = Pen::default();
                    }
                }
                _ => {}
            }
            self.sync(f);
            return;
        }
        if b1 == 0x17 && (0x21..=0x23).contains(&b2) {
            self.col = (self.col + (b2 - 0x20) as usize).min(COLS - 1);
            return;
        }
        if b1 == 0x11 && (0x30..=0x3f).contains(&b2) {
            self.put(cea608::SPECIAL[(b2 - 0x30) as usize]);
            if self.mode != Mode::PopOn {
                self.sync(f);
            }
            return;
        }
        if (b1 == 0x12 || b1 == 0x13) && (0x20..=0x3f).contains(&b2) {
            // extended characters replace the preceding (fallback) character
            let before = memory_text(&self.displayed);
            self.col = self.col.saturating_sub(1);
            let set = if b1 == 0x12 { &cea608::EXT_12 } else { &cea608::EXT_13 };
            self.put(set[(b2 - 0x20) as usize]);
            if self.mode == Mode::PaintOn && self.open.as_ref().is_some_and(|open| open.plain == before) {
                // the same character painted on, not a correction: the caption goes on
                self.show(memory_text(&self.displayed));
                return;
            }
            if self.mode != Mode::PopOn {
                self.sync(f);
            }
            return;
        }
        if b1 == 0x11 && (0x20..=0x2f).contains(&b2) {
            // mid-row style change: shown as a space
            self.pen = Pen::of(b2 & 0x0f);
            self.put(' ');
            return;
        }
        if let Some((row, indent)) = cea608::decode_pac(b1, b2) {
            let row = row - 1;
            if let Mode::RollUp(n) = self.mode
                && row != self.row
            {
                // roll-up window moves with the base row
                let old = self.displayed;
                self.displayed = [[None; COLS]; 15];
                for k in 0..n {
                    if self.row >= k && row >= k {
                        self.displayed[row - k] = old[self.row - k];
                    }
                }
            }
            self.row = row;
            self.col = indent;
            self.pen = Pen::of(b2 & 0x1f);
        }
    }
}

/// Decode channel-1 CEA-608 byte pairs `(frame, b1, b2)` (with or without parity; frames
/// ascending) into cues at `rate`. A caption still showing after the last pair stays up for one
/// second more.
pub fn decode_pairs(pairs: impl IntoIterator<Item = (i64, u8, u8)>, rate: FrameRate) -> Vec<Cue> {
    let mut dec = Decoder::new();
    let mut last_frame = 0;
    for (f, b1, b2) in pairs {
        dec.pair(f, b1, b2);
        last_frame = last_frame.max(f + 1);
    }
    let one_second = rate.frame_at(Tick(crate::time::TICKS_PER_SECOND)).max(1);
    if let Some(Open { start, text, .. }) = dec.open.take() {
        let end = last_frame.max(start + 1) + one_second;
        dec.cues.push((start, end, text));
    }
    dec.cues.into_iter().map(|(s, e, text)| Cue { start: rate.tick_of(s), end: rate.tick_of(e), text, ..Default::default() }).collect()
}

pub fn parse(text: &str) -> Result<Document> {
    let mut lines = text.lines().enumerate().filter(|(_, l)| !l.trim().is_empty());
    match lines.next() {
        Some((_, l)) if l.trim().starts_with("Scenarist_SCC") => {}
        _ => return Err(Error::NotFormat("Scenarist SCC")),
    }
    let mut dec = Decoder::new();
    let mut last_frame = 0;
    let mut doc = Document::default();
    for (n, l) in lines {
        let mut it = l.split_whitespace();
        let Some(tc) = it.next() else { continue };
        let Some(frame) = parse_timecode(tc) else {
            return Err(Error::Syntax { line: n + 1, msg: format!("bad timecode \"{tc}\"") });
        };
        // the first time code says how the file counts (drop-frame or not)
        doc.labels.get_or_insert((RATE, tc.contains([';', '.', ','])));
        for (k, w) in it.enumerate() {
            let v = if w.len() == 4 && w.bytes().all(|b| b.is_ascii_hexdigit()) { u16::from_str_radix(w, 16).ok() } else { None };
            let Some(v) = v else {
                doc.warnings.push(format!("line {}: bad code word \"{w}\"", n + 1));
                continue;
            };
            let f = frame + k as i64;
            dec.pair(f, (v >> 8) as u8, v as u8);
            last_frame = last_frame.max(f + 1);
        }
    }
    // a caption still showing at the end of the file stays up for 1 s more
    if let Some(Open { start, text, .. }) = dec.open.take() {
        let end = last_frame.max(start + 1) + 30;
        dec.cues.push((start, end, text));
    }
    doc.cues = dec.cues.into_iter().map(|(s, e, text)| Cue { start: RATE.tick_of(s), end: RATE.tick_of(e), text, ..Default::default() }).collect();
    Ok(doc)
}

// ------------------------------------------------------------------------------------------------
// Encoder
// ------------------------------------------------------------------------------------------------

/// Wrap plain text into rows of at most 32 columns (word wrap, hard-splitting long words).
pub fn wrap_rows(text: &str) -> Vec<String> {
    let mut rows = Vec::new();
    for line in text.lines() {
        let mut cur = String::new();
        for word in line.split_whitespace() {
            if rows.len() == 15 {
                return rows;
            }
            // SCC can emit at most 15 32-column rows.  Do not repeatedly copy an unbounded word
            // only to discard all but that small prefix below.
            let mut word: String = word.chars().take(COLS * (15 - rows.len())).collect();
            loop {
                let need = if cur.is_empty() { word.chars().count() } else { cur.chars().count() + 1 + word.chars().count() };
                if need <= COLS {
                    if !cur.is_empty() {
                        cur.push(' ');
                    }
                    cur.push_str(&word);
                    break;
                }
                if !cur.is_empty() {
                    rows.push(std::mem::take(&mut cur));
                    if rows.len() == 15 {
                        return rows;
                    }
                    continue;
                }
                let head: String = word.chars().take(COLS).collect();
                word = word.chars().skip(COLS).collect();
                rows.push(head);
                if rows.len() == 15 {
                    return rows;
                }
                if word.is_empty() {
                    break;
                }
            }
        }
        if !cur.is_empty() {
            rows.push(cur);
        }
    }
    rows.truncate(15);
    rows
}

/// The rows the CEA-608 writers (SCC, MCC field 1) load for caption `text`: its plain text in at
/// most 15 rows of 32 columns. What does not fit is left out.
pub fn caption_rows(text: &str) -> Vec<String> {
    wrap_rows(&crate::plain_text(text))
}

/// Byte pairs (without parity) that load `text` into non-displayed memory.
fn load_pairs(text: &str) -> Vec<(u8, u8)> {
    let rows = caption_rows(text);
    let mut out = vec![(0x14, misc::RCL), (0x14, misc::RCL), (0x14, misc::ENM), (0x14, misc::ENM)];
    let first_row = 16 - rows.len();
    for (i, row) in rows.iter().enumerate() {
        let encoded: Vec<Encoded> = row.chars().filter_map(cea608::encode_char).collect();
        let width = encoded.len().min(COLS);
        let col = (COLS - width) / 2;
        let pac = cea608::encode_pac(first_row + i, col);
        out.push(pac);
        out.push(pac);
        if !col.is_multiple_of(4) {
            let to = (0x17, 0x20 + (col % 4) as u8);
            out.push(to);
            out.push(to);
        }
        let mut pending: Option<u8> = None;
        let flush = |pending: &mut Option<u8>, out: &mut Vec<(u8, u8)>| {
            if let Some(b) = pending.take() {
                out.push((b, 0x00));
            }
        };
        for e in encoded.into_iter().take(COLS) {
            match e {
                Encoded::Basic(b) => match pending.take() {
                    Some(a) => out.push((a, b)),
                    None => pending = Some(b),
                },
                Encoded::Pair { b1, b2, fallback } => {
                    if let Some(fb) = fallback {
                        match pending.take() {
                            Some(a) => out.push((a, fb)),
                            None => out.push((fb, 0x00)),
                        }
                    } else {
                        flush(&mut pending, &mut out);
                    }
                    out.push((b1, b2));
                    out.push((b1, b2));
                }
            }
        }
        flush(&mut pending, &mut out);
    }
    out
}

fn word((a, b): (u8, u8)) -> u16 {
    (cea608::with_parity(a) as u16) << 8 | cea608::with_parity(b) as u16
}

/// Schedule pop-on CEA-608 byte pairs (without parity) for `doc`, one pair per 29.97 fps frame,
/// so each caption's End of Caption lands on its start frame (see the module docs).
pub fn schedule(doc: &Document) -> BTreeMap<i64, (u8, u8)> {
    schedule_with(doc, false)
}

/// [`schedule`], and with `paint_at_start` a first caption that starts too soon after frame 0 to
/// be loaded before it is painted on from its start frame (Resume Direct Captioning), when that
/// shows its first characters sooner than loading it and showing it whole. For a stream with no
/// frames before frame 0, such as an MCC with a packet on every frame of a range: a pop-on
/// caption there shows only once its load (two characters a frame) is done.
pub(crate) fn schedule_with(doc: &Document, paint_at_start: bool) -> BTreeMap<i64, (u8, u8)> {
    let mut occ: BTreeMap<i64, (u8, u8)> = BTreeMap::new();
    let mut cursor = 0i64; // first frame this cue's load may use
    let mut prev_end: Option<i64> = None;
    let edm = (0x14, misc::EDM);
    let eoc = (0x14, misc::EOC);
    let place_free_from = |occ: &mut BTreeMap<i64, (u8, u8)>, mut f: i64, p: (u8, u8)| -> i64 {
        while occ.contains_key(&f) {
            f += 1;
        }
        occ.insert(f, p);
        f
    };
    let mut cues: Vec<&Cue> = doc.cues.iter().filter(|c| c.end > c.start).collect();
    cues.sort_by_key(|c| c.start);
    for c in cues {
        let s = RATE.frame_at(RATE.snap_nearest(c.start)).max(cursor);
        let e = RATE.frame_at(RATE.snap_nearest(c.end));
        // clear the previous caption if there is a gap before this one
        if let Some(pe) = prev_end.take()
            && pe < s
        {
            let f = place_free_from(&mut occ, pe, edm);
            if !occ.contains_key(&(f + 1)) && f + 1 < s {
                occ.insert(f + 1, edm);
            }
        }
        let load = load_pairs(&c.text);
        let n = load.len() as i64;
        if paint_at_start && cursor == 0 && occ.is_empty() && s < n {
            // RDC, EDM (whatever a decoder still shows), then the load's rows and text
            let mut paint = vec![(0x14, misc::RDC), (0x14, misc::RDC), edm, edm];
            paint.extend_from_slice(&load[4..]);
            // the first pair that puts a character on screen: a basic one, or a special one (♪)
            let shows = |&(b1, b2): &(u8, u8)| !(0x10..=0x1f).contains(&b1) || (b1 == 0x11 && (0x30..=0x3f).contains(&b2));
            let first_text = paint.iter().position(shows).map_or(n, |k| k as i64);
            // the pop-on load from frame 0 shows the caption on its last frame's End of Caption
            if s + first_text < n {
                for (k, p) in paint.iter().enumerate() {
                    occ.insert(s + k as i64, *p);
                }
                cursor = s + paint.len() as i64;
                prev_end = Some(e.max(cursor));
                continue;
            }
        }
        // Erasing displayed memory can interrupt loading non-displayed memory. Keep each
        // doubled control/character code adjacent, but allow pauses between those groups.
        let plan_load = |mut f: i64| {
            let mut plan = Vec::with_capacity(load.len());
            let mut k = 0;
            while let Some(&p) = load.get(k) {
                let doubled = (0x10..=0x1f).contains(&p.0) && load.get(k + 1) == Some(&p);
                let width = if doubled { 2 } else { 1 };
                while (f..f + width).any(|at| occ.contains_key(&at)) {
                    f += 1;
                }
                for offset in 0..width {
                    plan.push((f + offset, p));
                }
                f += width;
                k += width as usize;
            }
            (plan, f)
        };
        // Prefer the latest load that finishes by the requested start; if it cannot fit,
        // use the earliest available frames rather than waiting until the prior cue ends.
        let (plan, end) = (cursor..=s - n).rev().map(plan_load).find(|(_, end)| *end <= s).unwrap_or_else(|| plan_load(cursor));
        for (f, p) in plan {
            occ.insert(f, p);
        }
        let mut d = s.max(end);
        while occ.contains_key(&d) {
            d += 1;
        }
        occ.insert(d, eoc);
        let mut next = d + 1;
        if let std::collections::btree_map::Entry::Vacant(v) = occ.entry(next) {
            v.insert(eoc);
            next += 1;
        }
        cursor = next;
        prev_end = Some(e.max(next));
    }
    if let Some(pe) = prev_end {
        let f = place_free_from(&mut occ, pe, edm);
        occ.insert(f + 1, edm);
    }
    occ
}

/// The parity-coded SCC code word of a byte pair.
pub fn code_word(p: (u8, u8)) -> u16 {
    word(p)
}

pub fn write(doc: &Document, drop_frame: bool) -> String {
    let occ = schedule(doc);
    let origin = crate::label_frame(doc.start_timecode, RATE, drop_frame); // time codes count from the start time code
    let mut out = String::from(HEADER);
    out.push_str("\n\n");
    let mut line: Option<(i64, Vec<String>)> = None;
    let mut last = i64::MIN;
    for (f, p) in occ {
        if f != last + 1
            && let Some((start, words)) = line.take()
        {
            out.push_str(&format!("{}\t{}\n\n", format_timecode(start.saturating_add(origin), drop_frame), words.join(" ")));
        }
        line.get_or_insert_with(|| (f, Vec::new())).1.push(format!("{:04x}", word(p)));
        last = f;
    }
    if let Some((start, words)) = line {
        out.push_str(&format!("{}\t{}\n\n", format_timecode(start.saturating_add(origin), drop_frame), words.join(" ")));
    }
    out
}

/// Convert ticks to the SCC frame grid (nearest frame).
pub fn frame_of(t: Tick) -> i64 {
    RATE.frame_at(RATE.snap_nearest(t))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cue(s: i64, e: i64, text: &str) -> Cue {
        Cue { start: RATE.tick_of(s), end: RATE.tick_of(e), text: text.into(), ..Default::default() }
    }

    #[test]
    fn plus_signed_code_word_is_rejected() {
        for bad in ["+942", "-942", "+94", "94G2"] {
            let doc = parse(&format!("Scenarist_SCC V1.0\n\n00:00:01:00\t{bad} 9420\n")).unwrap();
            assert_eq!(doc.warnings.len(), 1, "{bad}: {:?}", doc.warnings);
            assert!(doc.warnings[0].contains("bad code word"));
        }
        let doc = parse("Scenarist_SCC V1.0\n\n00:00:01:00\t9420 9420\n").unwrap();
        assert!(doc.warnings.is_empty());
    }

    #[test]
    fn timecode_rejects_signed_fields() {
        assert_eq!(parse_timecode("00:00:-5:00"), None);
        assert_eq!(parse_timecode("00:+1:00:00"), None);
        assert_eq!(parse_timecode("00:00:00:"), None);
        assert_eq!(parse_timecode("00:00:01:00"), Some(30));
    }

    #[test]
    fn timecode_rejects_out_of_range_fields() {
        assert_eq!(parse_timecode("00:60:00:00"), None);
        assert_eq!(parse_timecode("00:00:60:00"), None);
        assert_eq!(parse_timecode("00:00:00:30"), None);
    }

    #[test]
    fn timecodes() {
        assert_eq!(parse_timecode("00:01:00;02"), Some(1800));
        assert_eq!(parse_timecode("00:01:00:00"), Some(1800));
        assert_eq!(format_timecode(1800, true), "00:01:00;02");
        assert_eq!(format_timecode(1800, false), "00:01:00:00");
        assert_eq!(parse_timecode("00:10:00;00"), Some(17982));
    }

    /// Time codes count from the label of the document's start time code, drop-frame or not; the
    /// code words do not change, and `Document::count_from` reads the cues back from it.
    #[test]
    fn time_codes_count_from_the_start_timecode() {
        let doc = Document { cues: vec![cue(60, 120, "Hello")], ..Default::default() };
        let hour = Tick(3600 * crate::time::TICKS_PER_SECOND); // the label 01:00:00:00
        let master = Document { start_timecode: hour, ..doc.clone() };
        let lines = |text: &str| -> Vec<(i64, String)> {
            text.lines().filter_map(|l| l.split_once('\t')).map(|(tc, words)| (parse_timecode(tc).unwrap(), words.to_string())).collect()
        };
        for (drop_frame, origin) in [(true, 107_892), (false, 108_000)] {
            let plain = lines(&write(&doc, drop_frame));
            let shifted: Vec<_> = plain.iter().map(|(f, words)| (f + origin, words.clone())).collect();
            let text = write(&master, drop_frame);
            assert_eq!(lines(&text), shifted);
            assert!(text.contains("\n01:00:0"), "{text}");
            let mut back = parse(&text).unwrap();
            assert_eq!(back.labels, Some((RATE, drop_frame)));
            assert_eq!(back.cues[0].start, RATE.tick_of(origin + 60));
            assert!(back.count_from(hour));
            assert_eq!(back.cues, parse(&write(&doc, drop_frame)).unwrap().cues, "read back from the start time code");
            assert!(!back.count_from(hour), "a cue before the start time code keeps its time");
        }
        for t in [Tick(i64::MIN), Tick(-1)] {
            assert_eq!(write(&Document { start_timecode: t, ..doc.clone() }, true), write(&doc, true), "a negative start counts from zero");
        }
        assert!(write(&Document { start_timecode: Tick(i64::MAX), ..doc }, true).contains('\t'));
    }

    #[test]
    fn decode_known_popon() {
        // "HELLO" on row 15 at 00:00:01;00, cleared at 00:00:03;00
        let scc = "Scenarist_SCC V1.0\n\n00:00:00;20\t9420 9420 94ae 94ae 94d0 94d0 c845 4c4c 4f80 942f 942f\n\n00:00:03;00\t942c 942c\n";
        let d = parse(scc).unwrap();
        assert_eq!(d.cues.len(), 1);
        assert_eq!(d.cues[0].text, "HELLO");
        assert_eq!(RATE.frame_at(d.cues[0].start), 20 + 9);
        assert_eq!(RATE.frame_at(d.cues[0].end), 90);
    }

    #[test]
    fn decode_rollup() {
        // RU2, CR, "AB", CR, "CD"
        let scc = "Scenarist_SCC V1.0\n\n00:00:00:00\t9425 9425 94ad 94ad c1c2 94ad 94ad 4344\n\n00:00:02:00\t942c 942c\n";
        let d = parse(scc).unwrap();
        let texts: Vec<&str> = d.cues.iter().map(|c| c.text.as_str()).collect();
        assert_eq!(texts, vec!["AB", "AB\nCD"]);
    }

    /// Paint-on text arrives two characters a frame: text added after the text shown reads as one
    /// caption from its first characters. A correction (backspace, delete to end of row) still
    /// starts a new caption, and roll-up captions read as before, one per line added.
    #[test]
    fn decode_paint_on_and_roll_up() {
        // (what, code words from 00:00:00, its cues as (first frame, end frame, text)); each is
        // cleared at 00:00:02 (frame 60)
        type Cues<'a> = &'a [(i64, i64, &'a str)];
        let rows: [(&str, &str, Cues); 5] = [
            // RDC, PAC row 15, "AB", "CD"
            ("paint-on", "9429 9429 94d0 94d0 c1c2 43c4", &[(4, 60, "ABCD")]),
            // RDC, PAC, "AB", "X", backspace, "C"
            ("paint-on, backspace", "9429 9429 94d0 94d0 c1c2 5880 94a1 94a1 4380", &[(4, 6, "ABX"), (6, 60, "ABC")]),
            // RDC, PAC, "AB", "CD", PAC back to column 0, delete to end of row, "XY"
            ("paint-on, delete to end of row", "9429 9429 94d0 94d0 c1c2 43c4 94d0 94d0 94a4 94a4 58d9", &[(4, 8, "ABCD"), (10, 60, "XY")]),
            // RDC, PAC, "A", "Á" (replaces its fallback "A"), "B"
            ("paint-on, extended character", "9429 9429 94d0 94d0 c180 9220 9220 c280", &[(4, 60, "ÁB")]),
            // RU2, CR, "AB", CR, "CD"
            ("roll-up", "9425 9425 94ad 94ad c1c2 94ad 94ad 4344", &[(4, 7, "AB"), (7, 60, "AB\nCD")]),
        ];
        let mut wrong = Vec::new();
        for (what, words, want) in rows {
            let d = parse(&format!("Scenarist_SCC V1.0\n\n00:00:00:00\t{words}\n\n00:00:02:00\t942c 942c\n")).unwrap();
            let got: Vec<(i64, i64, &str)> = d.cues.iter().map(|c| (RATE.frame_at(c.start), RATE.frame_at(c.end), c.text.as_str())).collect();
            if got != want {
                wrong.push(format!("{what}: {got:?}, want {want:?}"));
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    /// Italics (a thought, a voice off screen) and underline are control codes, which were read as
    /// a space or not at all.
    #[test]
    fn preamble_and_mid_row_codes_give_italics_and_underline() {
        let rows = [
            // PAC row 14 italic, "ALL OF", PAC row 15 italic, "IT"
            ("9420 9420 94ae 94ae 94ce 94ce c14c 4c20 4f46 946e 946e 4954 942f 942f", "<i>ALL OF\nIT</i>"),
            // PAC, "SEE", mid-row italics, "JAWS", mid-row white, "< NOW"
            ("9420 9420 94ae 94ae 94e0 94e0 d345 4580 91ae 91ae 4ac1 57d3 9120 9120 bc20 ce4f 5780 942f 942f", "SEE <i>JAWS</i> &lt; NOW"),
            // PAC underlined, "UNDER"
            ("9420 9420 94ae 94ae 9461 9461 d5ce c445 5280 942f 942f", "<u>UNDER</u>"),
            // PAC with an indent, "PLAIN"
            ("9420 9420 94ae 94ae 9470 9470 d04c c149 ce80 942f 942f", "PLAIN"),
            // Painted on: RDC, PAC italic, "AB", "CD"
            ("9429 9429 946e 946e c1c2 43c4", "<i>ABCD</i>"),
            // Painted on: RDC, PAC, "AB", and the same again after an italic PAC
            ("9429 9429 9460 9460 c1c2 946e 946e c1c2", "<i>AB</i>"),
            // PAC with an indent, "&lt;" as text
            ("9420 9420 94ae 94ae 9470 9470 26ec f43b 942f 942f", "&amp;lt;"),
        ];
        for (words, want) in rows {
            let d = parse(&format!("Scenarist_SCC V1.0\n\n00:00:00:00\t{words}\n\n00:00:02:00\t942c 942c\n")).unwrap();
            assert_eq!(d.cues.iter().map(|c| c.text.as_str()).collect::<Vec<_>>(), [want]);
        }
    }

    #[test]
    fn write_then_read() {
        let doc = Document {
            cues: vec![cue(60, 120, "Hello, world!"), cue(120, 200, "Second caption\nwith two lines"), cue(260, 300, "Ñandú ♪ {x} * café “q”")],
            ..Default::default()
        };
        let s = write(&doc, true);
        assert!(s.starts_with("Scenarist_SCC V1.0\n\n"));
        let back = parse(&s).unwrap();
        let got: Vec<(i64, i64, &str)> = back.cues.iter().map(|c| (RATE.frame_at(c.start), RATE.frame_at(c.end), c.text.as_str())).collect();
        assert_eq!(got, vec![(60, 120, "Hello, world!"), (120, 200, "Second caption\nwith two lines"), (260, 300, "Ñandú ♪ {x} * café “q”")]);
    }

    /// Replaying the `scc_back_to_back` proptest failure: neighbours with the same text merged.
    #[test]
    fn identical_back_to_back_cues_stay_separate() {
        let doc = Document {
            cues: vec![cue(90, 135, "Ht"), cue(135, 180, "Ht"), cue(180, 225, "Ht"), cue(225, 270, "Other"), cue(270, 315, "Ht")],
            ..Default::default()
        };
        // The stream carries each boundary: every cue has its own End of Caption on its start frame.
        let occ = schedule(&doc);
        for start in [90, 135, 180, 225, 270] {
            assert_eq!(occ.get(&start), Some(&(0x14, misc::EOC)), "frame {start}");
        }
        let s = write(&doc, false);
        let back = parse(&s).unwrap();
        assert_eq!(back.cues, doc.cues);
        assert_eq!(write(&back, false), s);
    }

    #[test]
    fn wraps_long_lines() {
        let rows = wrap_rows("the quick brown fox jumps over the lazy dog and keeps running far away");
        assert!(rows.iter().all(|r| r.chars().count() <= 32));
        assert_eq!(rows.join(" "), "the quick brown fox jumps over the lazy dog and keeps running far away");
    }

    #[test]
    fn wrapping_discards_an_unrepresentable_word_without_quadratic_copying() {
        let rows = wrap_rows(&"x".repeat(100_000));
        assert_eq!(rows.len(), 15);
        assert!(rows.iter().all(|row| row.len() == COLS));
    }

    #[test]
    fn cue_at_zero_is_delayed_not_lost() {
        let doc = Document { cues: vec![cue(0, 60, "Start")], ..Default::default() };
        let back = parse(&write(&doc, false)).unwrap();
        assert_eq!(back.cues.len(), 1);
        assert_eq!(back.cues[0].text, "Start");
        assert_eq!(RATE.frame_at(back.cues[0].end), 60);
    }
}
