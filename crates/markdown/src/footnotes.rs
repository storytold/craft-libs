//! Footnotes: `[^label]` in the text and `[^label]: …` for the note, as GitHub reads them. A note
//! written where it belongs, `^[text]`, is read by `inlines`.
//!
//! Nothing is lost for not matching: a reference without a definition, a definition without a
//! reference and a second definition of a label all stay in the document as text.

use super::blocks::{
    Refs, atx_heading, fence, indent, interrupts, is_blank, item_start, list_marker, parse_blocks, ref_label, strip_indent, table_starts,
    thematic_break,
};
use super::{Arc, FBlock, HashMap};
use std::cell::{Cell, OnceCell};
use std::collections::HashSet;

/// Longest label, as CommonMark's for links.
const MAX_LABEL: usize = 999;

/// Source text that further references to notes already placed may copy, in all. Each reference
/// is a note of its own in the document, so without a limit one long note and many references to
/// it would multiply. Past it a reference stays text.
const MAX_REPEATED: usize = 1 << 20;

/// What the inline parser looks labels up in.
pub(super) struct Defs<'a> {
    pub(super) refs: &'a Refs,
    notes: Option<&'a Notes<'a>>,
    /// Whether the text can hold notes at all: one in a note or a picture's description can't.
    pub(super) holds_notes: bool,
}

impl<'a> Defs<'a> {
    /// For text that holds no notes.
    pub(super) fn new(refs: &'a Refs) -> Self {
        Self { refs, notes: None, holds_notes: false }
    }

    /// For the document's own text, with its footnote definitions if it has any.
    pub(super) fn body(refs: &'a Refs, notes: Option<&'a Notes<'a>>) -> Self {
        Self { refs, notes, holds_notes: true }
    }

    /// The content of the note a reference to `label` places, or `None` when the reference is text.
    pub(super) fn note(&self, label: &str) -> Option<Vec<FBlock>> {
        self.notes?.place(label)
    }
}

/// A part of the document, in order.
pub(super) enum Piece {
    Text(Vec<String>),
    /// A footnote definition: its content, and its lines as text in case nothing refers to it.
    Note {
        label: Arc<str>,
        content: Vec<String>,
        source: Vec<String>,
    },
}

struct Note<'a> {
    content: &'a [String],
    /// About what a copy costs.
    size: usize,
    /// The content and its table cells, read when the first reference places the note: one that
    /// nothing places takes no cells from the document's tables.
    placed: OnceCell<(Vec<FBlock>, usize)>,
    /// Written in the document as text, so references to it are text as well.
    closed: Cell<bool>,
}

pub(super) struct Notes<'a> {
    by_label: HashMap<Arc<str>, Note<'a>>,
    refs: &'a Refs,
    /// The table cells the document may still make, shared with its text.
    cells: &'a Cell<usize>,
    repeats: Cell<usize>,
}

impl<'a> Notes<'a> {
    pub(super) fn new(pieces: &'a [Piece], refs: &'a Refs, cells: &'a Cell<usize>) -> Self {
        let by_label = pieces
            .iter()
            .filter_map(|piece| match piece {
                Piece::Text(_) => None,
                Piece::Note { label, content, .. } => {
                    let size = 64 + content.iter().map(|l| l.len() + 64).sum::<usize>();
                    Some((label.clone(), Note { content, size, placed: OnceCell::new(), closed: Cell::new(false) }))
                }
            })
            .collect();
        Self { by_label, refs, cells, repeats: Cell::new(MAX_REPEATED) }
    }

    fn place(&self, label: &str) -> Option<Vec<FBlock>> {
        let note = self.by_label.get(ref_label(label).as_str())?;
        if note.closed.get() {
            return None;
        }
        if let Some((blocks, cells)) = note.placed.get() {
            let repeats = self.repeats.get().checked_sub(note.size)?;
            self.cells.set(self.cells.get().checked_sub(*cells)?);
            self.repeats.set(repeats);
            return Some(blocks.clone());
        }
        let before = self.cells.get();
        // A note holds no notes, so a reference in one stays text.
        let blocks = parse_blocks(note.content, 1, 0, &Defs::new(self.refs), self.cells);
        Some(note.placed.get_or_init(|| (blocks, before - self.cells.get())).0.clone())
    }

    /// Close the note if no reference placed it; whether that happened.
    pub(super) fn close_unused(&self, label: &str) -> bool {
        self.by_label.get(label).is_some_and(|note| note.placed.get().is_none() && !note.closed.replace(true))
    }
}

/// `[^label]` at the start of `s`: the label and the length of the whole reference.
pub(super) fn reference(s: &str) -> Option<(&str, usize)> {
    let rest = s.strip_prefix("[^")?;
    let end = rest.bytes().take(MAX_LABEL + 1).position(|b| b == b']' || b == b'[' || b.is_ascii_whitespace())?;
    let label = rest.get(..end)?;
    (!label.is_empty() && rest.as_bytes().get(end) == Some(&b']')).then_some((label, end + 3))
}

/// `[^label]: …` on its own line: the label and what follows.
fn definition(line: &str) -> Option<(&str, &str)> {
    if indent(line) > 3 {
        return None;
    }
    let t = line.trim_start_matches(' ');
    let (label, len) = reference(t)?;
    Some((label, t.get(len..)?.strip_prefix(':')?))
}

/// The labels referred to in `lines`. A reference in code counts too; a definition only referred
/// to there is put back as text when the document has been read.
fn referred(lines: &[String]) -> HashSet<String> {
    let mut labels = HashSet::new();
    for line in lines {
        let skip = definition(line).map_or(0, |(_, rest)| line.len() - rest.len());
        let mut rest = line.get(skip..).unwrap_or("");
        while let Some(at) = rest.find("[^") {
            rest = rest.get(at..).unwrap_or("");
            match reference(rest) {
                Some((label, len)) => {
                    labels.insert(ref_label(label));
                    rest = rest.get(len..).unwrap_or("");
                }
                None => rest = rest.get(2..).unwrap_or(""),
            }
        }
    }
    labels
}

/// Split `lines` at the footnote definitions something refers to; `None` when there are none.
/// Lines in fenced code, in HTML comments and in list items are never definitions.
pub(super) fn split(lines: &[String]) -> Option<Vec<Piece>> {
    if !lines.iter().any(|l| definition(l).is_some()) {
        return None;
    }
    let labels = referred(lines);
    let mut seen: HashSet<Arc<str>> = HashSet::new();
    let mut pieces = Vec::new();
    let mut text: Vec<String> = Vec::new();
    let mut open: Option<(char, usize)> = None;
    let mut comment = false;
    // Where the text of the list item the lines are in starts, as `parse_list` reads it.
    let mut item: Option<usize> = None;
    // Whether the line before was blank, and whether it left no paragraph to go on with.
    let (mut blank, mut fresh) = (true, true);
    let mut i = 0;
    while let Some(line) = lines.get(i) {
        i += 1;
        let t = line.trim_start_matches([' ', '\t']);
        let inside = item.filter(|&start| indent(line) >= start);
        let starts = interrupts(line) || if item.is_some() { blank || list_marker(t).is_some() } else { fresh };
        if inside.is_none() && !is_blank(line) && starts {
            if item.take().is_some() {
                // Code or a comment the item leaves open ends with it.
                (open, comment) = (None, false);
            }
            if open.is_none()
                && !comment
                && !thematic_break(t)
                && let Some((_, start, first)) = item_start(line)
            {
                item = Some(start);
                open = fence(&first);
            }
        }
        let marker = (indent(line) - inside.unwrap_or(0) < 4).then(|| fence(t)).flatten();
        blank = is_blank(line);
        fresh = blank || marker.is_some() || atx_heading(t).is_some() || thematic_break(t);
        if comment {
            comment = !line.contains("-->");
        } else if open.is_some() {
            if closes(open, marker, t) {
                open = None;
            }
        } else if marker.is_some() {
            open = marker;
        } else if indent(line) < 4 && t.starts_with("<!--") {
            comment = !line.contains("-->");
        } else if let Some((label, first)) = definition(line) {
            let label: Arc<str> = ref_label(label).into();
            let start = i - 1;
            if inside.is_none() && labels.contains(&*label) && seen.insert(label.clone()) {
                let mut content = vec![first.trim_start().to_string()];
                i = continuation(lines, i, &mut content);
                let mut source: Vec<String> = lines.get(start..i).unwrap_or_default().to_vec();
                escape_label(&mut source);
                if !text.is_empty() {
                    pieces.push(Piece::Text(std::mem::take(&mut text)));
                }
                pieces.push(Piece::Note { label, content, source });
                item = None;
                (blank, fresh) = (true, true);
                continue;
            }
            // Not a definition after all: its label is no reference either.
            let mut own = vec![line.clone()];
            escape_label(&mut own);
            text.append(&mut own);
            continue;
        }
        text.push(line.clone());
    }
    if seen.is_empty() {
        return None;
    }
    if !text.is_empty() {
        pieces.push(Piece::Text(text));
    }
    Some(pieces)
}

/// Whether the line `t`, whose fence is `marker`, closes the fenced code `open` started.
fn closes(open: Option<(char, usize)>, marker: Option<(char, usize)>, t: &str) -> bool {
    open.zip(marker).is_some_and(|((c, n), (with, len))| with == c && len >= n && t.trim_start_matches(c).trim().is_empty())
}

/// `line` without the list markers and quote marks it starts with.
fn inner_text(line: &str) -> &str {
    let mut text = line;
    while indent(text) < 4 && !thematic_break(text.trim_start_matches(' ')) {
        let t = text.trim_start_matches(' ');
        let len = match list_marker(t) {
            Some(m) => m.len,
            None if t.starts_with('>') => 1,
            None => break,
        };
        let after = t.get(len..).unwrap_or("");
        text = after.strip_prefix(' ').unwrap_or(after);
    }
    text
}

/// Make the label a line starts with plain text.
fn escape_label(lines: &mut [String]) {
    if let Some(first) = lines.first_mut() {
        first.insert(indent(first), '\\');
    }
}

/// Take the lines from `i` that go on with the note `content` starts: those indented by four, and
/// the rest of a paragraph. Returns the index after them.
fn continuation(lines: &[String], mut i: usize, content: &mut Vec<String>) -> usize {
    let mut open: Option<(char, usize)> = None;
    // Whether the content ends in a paragraph, which a line without the indent goes on with.
    let mut paragraph = false;
    let (mut comment, mut table) = (false, false);
    // Whether the last line came without the indent, which starts no table.
    let mut lazy = false;
    let mut read = 0;
    while let Some(line) = lines.get(i) {
        for (k, l) in content.iter().enumerate().skip(read) {
            // In a list item or a quote, what its text is.
            let inner = if comment || open.is_some() { l } else { inner_text(l) };
            let t = inner.trim_start_matches(' ');
            let marker = (indent(inner) < 4).then(|| fence(t)).flatten();
            table = !is_blank(l)
                && (table && l.contains('|') && !interrupts(l)
                    || !lazy && paragraph && k.checked_sub(1).and_then(|k| content.get(k)).is_some_and(|head| table_starts(head, l)));
            if comment {
                comment = !l.contains("-->");
            } else if open.is_some() {
                paragraph = false;
                if closes(open, marker, t) {
                    open = None;
                }
            } else {
                open = marker;
                comment = indent(inner) < 4 && t.starts_with("<!--") && !l.contains("-->");
                let block = table || marker.is_some() || atx_heading(t).is_some() || thematic_break(t) || t.starts_with("<!--");
                paragraph = !is_blank(inner) && !block && (paragraph || indent(inner) < 4);
            }
        }
        read = content.len();
        if is_blank(line) {
            // Blank lines are the note's only when more of it follows them.
            let next = lines.iter().skip(i).position(|l| !is_blank(l)).map(|n| i + n);
            let Some(next) = next.filter(|&n| lines.get(n).is_some_and(|l| indent(l) >= 4)) else { break };
            content.resize(content.len() + (next - i), String::new());
            i = next;
            continue;
        }
        if indent(line) >= 4 {
            content.push(strip_indent(line, 4).to_string());
            lazy = false;
        } else if paragraph && !interrupts(line) && list_marker(line.trim_start_matches(' ')).is_none() && definition(line).is_none() {
            content.push(line.trim_start_matches(' ').to_string());
            lazy = true;
        } else {
            break;
        }
        i += 1;
    }
    i
}
