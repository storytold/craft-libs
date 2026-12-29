//! Page fields kept as fields (#6222). The reader writes a field's result (`\fldrslt`) into the
//! paragraph like any text, which for a page number is the number Word last stored. When the
//! group of a field the layout works out from where it lands closes (`PAGE`, `NUMPAGES`,
//! `SECTIONPAGES`, `SECTION`, `PAGEREF`), a result that is plain text in one formatting, in the
//! paragraph the field started in, is replaced by an [`Inline::Field`] holding the instruction
//! (`\fldinst`) and that result, as for a DOCX field. Any other field, a result over several
//! paragraphs or formats, or one holding pictures or other objects stays what the reader made of
//! it: a field's result is drawn as one piece that does not wrap, so a long `MERGEFIELD` result
//! in a narrow table cell would overflow it. Only `import` keeps fields: `parse`, the flow
//! reader, reads their results as text.
//!
//! A phonetic guide is an `EQ` field without a result: both of its texts stand in the
//! instruction. Both readers make it an [`Inline::Ruby`].

use craft_wordmodel::eq::parse_phonetic_guide;

use super::reader::Reader;
use super::state::Dest;
use super::{Fmt, Inline};

/// The open fields read so far; deeper nesting keeps its results as text.
const MAX_OPEN: usize = 32;

/// A field being read in the body text.
pub(super) struct OpenField {
    /// The depth of the `{\field` group.
    depth: usize,
    /// Its instruction, in [`Reader::fields`].
    index: usize,
    /// The paragraph it started in ([`Reader::para_seq`]).
    para: u64,
    /// The paragraph's inlines when it started, and the length of the last one when that was
    /// text: a result in the same formatting runs on in that text.
    start: usize,
    tail_from: Option<usize>,
    /// Its result group was met in the text (not inside another field's instruction).
    result: bool,
    locked: bool,
    /// Hidden text of its result was left out: the result is not what showed.
    hidden: bool,
    /// Opened in hidden text: a `\plain` inside the group cannot reveal it at the close.
    opened_hidden: bool,
    /// The formatting of the last text in an `EQ` instruction's brackets, a phonetic guide's
    /// base text.
    base_fmt: Option<Fmt>,
    /// The formatting of the text since the last bracket closed: a later one makes it `base_fmt`,
    /// and switches after the brackets are left out.
    tail_fmt: Option<Fmt>,
}

impl Reader {
    /// `\field`, after its instruction slot is made: note where its result starts.
    pub(super) fn open_field(&mut self) {
        // A field inside hidden text opens anyway: the hidden text of its result drops with
        // it (the field's own close then refuses to make it, #7116).
        if self.st.dest != Dest::Body || self.open_fields.len() >= MAX_OPEN {
            return;
        }
        let Some(index) = self.st.field else { return };
        let tail_from = match self.para.inlines.last() {
            Some(Inline::Text(t, _)) => Some(t.len()),
            _ => None,
        };
        let (depth, para, start) = (self.depth(), self.para_seq, self.para.inlines.len());
        self.open_fields.push(OpenField {
            depth,
            index,
            para,
            start,
            tail_from,
            result: false,
            locked: false,
            hidden: false,
            opened_hidden: self.st.hidden,
            base_fmt: None,
            tail_fmt: None,
        });
    }

    /// `s` was added to the instruction of the field being read.
    pub(super) fn note_guide_format(&mut self, s: &str) {
        let Some(index) = self.st.field else { return };
        let shows = |s: &str| s.chars().any(|c| !c.is_whitespace() && c != ')');
        let (closed, tail) = s.rsplit_once(')').map_or((None, s), |(before, after)| (Some(before), after));
        let guide = |instr: &String| instr.trim_start().get(..2).is_some_and(|name| name.eq_ignore_ascii_case("eq"));
        if self.open_fields.last().is_some_and(|f| f.index == index) && self.fields.get(index).is_some_and(guide) {
            let fmt = self.text_fmt();
            if let Some(f) = self.open_fields.last_mut() {
                if let Some(before) = closed {
                    let last = f.tail_fmt.take();
                    f.base_fmt = if shows(before) { Some(fmt.clone()) } else { last.or(f.base_fmt.take()) };
                }
                if shows(tail) {
                    f.tail_fmt = Some(fmt);
                }
            }
        }
    }

    /// `\fldrslt` and `\fldlock`, read in a field's group.
    pub(super) fn field_word(&mut self, w: &str) {
        let (depth, field, body) = (self.depth(), self.st.field, self.st.dest == Dest::Body);
        let Some(f) = self.open_fields.last_mut() else { return };
        match w {
            "fldrslt" if body && field == Some(f.index) && depth == f.depth + 1 => f.result = true,
            "fldlock" if depth == f.depth => f.locked = true,
            _ => {}
        }
    }

    /// `\chpgn`, the current page number: a `PAGE` field.
    pub(super) fn page_number_symbol(&mut self) {
        if self.st.dest == Dest::Body && self.st.hidden {
            self.hidden_text_dropped();
            return;
        }
        if self.marks_on && self.st.dest == Dest::Body {
            // Tracked like text, so Accept and Reject apply to it.
            let fmt = self.text_fmt();
            self.para.inlines.push(Inline::Field { instr: "PAGE".into(), result: String::new(), fmt, locked: false });
            self.para_has = true;
        }
    }

    /// Hidden text left out of the body: an open field's result is then not what showed, and the
    /// field is left as read rather than made a field that would show.
    pub(super) fn hidden_text_dropped(&mut self) {
        // An omitted nested result is also omitted from each enclosing result.
        for f in &mut self.open_fields {
            if f.result {
                f.hidden = true;
            }
        }
    }

    /// A group closes: if it is an open field's, make the field.
    pub(super) fn close_field_group(&mut self) {
        if self.open_fields.last().is_none_or(|f| f.depth != self.depth()) {
            return;
        }
        let Some(f) = self.open_fields.pop() else { return };
        // Hidden at the close — or at the open, which a `\plain` inside the group cannot
        // undo: the whole field sits in hidden text, and stays out with it.
        if f.hidden || f.para != self.para_seq || self.st.hidden || f.opened_hidden {
            return;
        }
        let instr = self.fields.get(f.index).map_or("", |s| s.trim());
        let guide = parse_phonetic_guide(instr);
        if guide.is_none() && !(f.result && self.marks_on && page_dependent(instr)) {
            return;
        }
        let instr = instr.to_string();
        // An empty result has no run to carry the group's revision marks.
        let group = self.text_fmt();
        let Some((result, fmt)) = result_text(&self.para.inlines, &f, &group) else { return };
        let field = match guide {
            Some(g) if result.is_empty() => {
                // A `\plain` in the instruction doesn't take the field out of a tracked change.
                let fmt = f.base_fmt.map_or(fmt, |base| Fmt { ins: group.ins.or(base.ins), del: group.del.or(base.del), ..base });
                Inline::Ruby { base: g.base, ruby: g.ruby, fmt }
            }
            Some(_) => return,
            None => Inline::Field { instr, result, fmt, locked: f.locked },
        };
        let inlines = &mut self.para.inlines;
        inlines.truncate(f.start);
        if let (Some(n), Some(Inline::Text(t, _))) = (f.tail_from, inlines.last_mut()) {
            t.truncate(n);
        }
        inlines.push(field);
        self.para_has = true;
    }
}

/// A field whose result the layout works out from the page it lands on. `STYLEREF` is not one
/// here: the layout looks its style up by name, and a running head whose style the RTF names
/// differently would show an error instead of Word's text.
fn page_dependent(instr: &str) -> bool {
    let name = instr.split_whitespace().next().unwrap_or("");
    ["PAGE", "NUMPAGES", "SECTIONPAGES", "SECTION", "PAGEREF"].iter().any(|n| name.eq_ignore_ascii_case(n))
}

/// The text the field's result added to the paragraph and its formatting, when that is plain
/// text in one formatting with no tracked change; `None` otherwise. An empty result takes the
/// field group's formatting.
fn result_text(inlines: &[Inline], f: &OpenField, group: &Fmt) -> Option<(String, Fmt)> {
    if inlines.len() < f.start {
        return None;
    }
    let mut runs: Vec<(&str, &Fmt)> = Vec::new();
    if let Some(n) = f.tail_from {
        let Some(Inline::Text(t, fmt)) = f.start.checked_sub(1).and_then(|i| inlines.get(i)) else { return None };
        let tail = t.get(n..)?;
        if !tail.is_empty() {
            runs.push((tail, fmt));
        }
    }
    for i in inlines.get(f.start..)? {
        match i {
            Inline::Text(t, fmt) => runs.push((t, fmt)),
            _ => return None,
        }
    }
    match runs.as_slice() {
        [] => Some((String::new(), group.clone())),
        [(t, fmt)] if fmt.ins.is_none() && fmt.del.is_none() && fmt.fmt_change.is_none() => Some(((*t).to_string(), (*fmt).clone())),
        _ => None,
    }
}
