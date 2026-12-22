//! Notes and comments written (ODF 1.3 §6.3, §14.1): their citations, authors, dates, replies and
//! content, the paragraph being written put aside meanwhile.

use super::{FBlock, Fmt, Inline, Para, Writer, model, x};

fn walk_para_comment_ends(p: &Para, walk_notes: bool, f: &mut impl FnMut(u32) -> bool) -> bool {
    for i in &p.inlines {
        match i {
            Inline::CommentEnd(id) if f(*id) => return true,
            // The writer restarts each note body at depth 1 (see `Writer::note`).
            Inline::Note { blocks, .. } if walk_notes && walk_comment_ends(blocks, 1, true, f) => return true,
            _ => {}
        }
    }
    false
}

fn walk_comment_ends(blocks: &[FBlock], depth: usize, walk_notes: bool, f: &mut impl FnMut(u32) -> bool) -> bool {
    if depth > model::MAX_DEPTH {
        return false;
    }
    for b in blocks {
        match b {
            FBlock::Para(p) => {
                if walk_para_comment_ends(p, walk_notes, f) {
                    return true;
                }
            }
            FBlock::Table(t) if depth < model::MAX_DEPTH => {
                for c in t.rows.iter().flatten().filter(|c| !c.covered) {
                    if walk_comment_ends(&c.blocks, depth + 1, walk_notes, f) {
                        return true;
                    }
                }
            }
            FBlock::Table(_) => {}
        }
    }
    false
}

fn comment_ends_at(blocks: &[FBlock], depth: usize) -> std::collections::HashSet<u32> {
    let mut ends = std::collections::HashSet::new();
    walk_comment_ends(blocks, depth, false, &mut |id| {
        ends.insert(id);
        false
    });
    ends
}

/// Comments in `blocks` that have an `Inline::CommentEnd` in the same container (body paragraphs
/// and emitted table cells, skipping covered cells of merged tables and separate note bodies).
pub(in crate::text) fn comment_ends(blocks: &[FBlock]) -> std::collections::HashSet<u32> {
    comment_ends_at(blocks, 0)
}

/// Whether `p` (including any note bodies inside it) contains a comment end matching `pred`.
pub(in crate::text) fn para_has_comment_end(p: &Para, mut pred: impl FnMut(u32) -> bool) -> bool {
    walk_para_comment_ends(p, true, &mut pred)
}

/// The `office:name` of comment `id` written by a writer with names prefixed `prefix`.
pub(in crate::text) fn annotation_name(prefix: &str, id: u32) -> String {
    format!("__Annotation__{prefix}{id}")
}

impl Writer {
    /// Emit a comment immediately, or hold a reply until its parent thread's
    /// `office:annotation-end` is written (LibreOffice treats replies placed before the parent's
    /// end as separate comments).
    pub(in crate::text) fn push_comment(&mut self, id: u32, c: &model::FComment, out: &mut String, prev_space: &mut bool) {
        let Some(p) = c.parent else {
            self.started_comments.insert(id);
            self.comment(id, c, out);
            *prev_space = false;
            return;
        };
        let root = self.comment_roots.get(&p).copied().unwrap_or(p);
        self.comment_roots.insert(id, root);
        let reply = if p == root { c.clone() } else { model::FComment { parent: Some(root), ..c.clone() } };
        if !self.ended_comments.contains(&root) && self.comment_ends.contains(&root) {
            self.pending_replies.entry(root).or_default().push((id, reply));
            return;
        }
        self.comment(id, &reply, out);
        *prev_space = false;
    }

    pub(in crate::text) fn has_pending_replies(&self) -> bool {
        !self.pending_replies.is_empty()
    }

    /// Write `<office:annotation-end>` for `id` and flush any replies held for its thread.
    pub(in crate::text) fn comment_end(&mut self, id: u32, out: &mut String, prev_space: &mut bool) {
        out.push_str(&format!("<office:annotation-end office:name=\"{}\"/>", annotation_name(self.prefix, id)));
        self.ended_comments.insert(id);
        let Some(replies) = self.pending_replies.remove(&id) else {
            return;
        };
        for (rid, reply) in &replies {
            self.comment(*rid, reply, out);
            *prev_space = false;
        }
    }
    /// A comment (ODF 1.3 §14.1): named, so its `office:annotation-end` closes its range, or for
    /// a reply naming the comment it answers (LibreOffice's `loext:parent-name`); its author,
    /// date, initials, resolved state (`loext:resolved`) and text.
    pub(in crate::text) fn comment(&mut self, id: u32, c: &model::FComment, out: &mut String) {
        let reopen = self.open_ins.as_ref().map(|(m, _)| m.clone());
        self.close_ins(out);
        let mut attrs = match c.parent {
            Some(p) => format!(" loext:parent-name=\"{}\"", annotation_name(self.prefix, p)),
            None => format!(" office:name=\"{}\"", annotation_name(self.prefix, id)),
        };
        if c.resolved {
            attrs.push_str(" loext:resolved=\"true\"");
        }
        let mut head = String::new();
        if !c.author.is_empty() {
            head.push_str(&format!("<dc:creator>{}</dc:creator>", x(&c.author)));
        }
        if !c.date.is_empty() {
            head.push_str(&format!("<dc:date>{}</dc:date>", x(&c.date)));
        }
        if !c.initials.is_empty() {
            head.push_str(&format!("<meta:creator-initials>{}</meta:creator-initials>", x(&c.initials)));
        }
        let saved = (std::mem::take(&mut self.cur_style), std::mem::take(&mut self.chain), self.part, self.note_parent.take());
        let mut body = String::new();
        // An annotation holds paragraphs and lists only: a table's text goes in as paragraphs.
        self.blocks(&model::flatten_tables(&c.blocks), &mut body, 1);
        self.close_ins(&mut body);
        (self.cur_style, self.chain, self.part, self.note_parent) = saved;
        out.push_str(&format!("<office:annotation{attrs}>{head}{body}</office:annotation>"));
        if let Some(m) = reopen {
            self.open_ins(&m, out);
        }
    }

    /// A footnote or endnote (ODF 1.3 §6.3): its citation (the number LibreOffice shows until it
    /// renumbers, or the custom mark) and its content. The paragraph being written is put aside
    /// meanwhile, and an insertion open around the note ends before it and goes on after it.
    /// A note whose reference has its own look `fmt`: in a span of it (the citation takes the
    /// text's formatting).
    pub(in crate::text) fn styled_note(&mut self, endnote: bool, custom: &str, blocks: &[FBlock], fmt: &Fmt, out: &mut String) {
        match self.text_style(&Fmt { link: None, ins: None, del: None, ..fmt.clone() }) {
            Some(n) => {
                out.push_str(&format!("<text:span text:style-name=\"{n}\">"));
                self.note(endnote, custom, blocks, out);
                out.push_str("</text:span>");
            }
            None => self.note(endnote, custom, blocks, out),
        }
    }

    pub(in crate::text) fn note(&mut self, endnote: bool, custom: &str, blocks: &[FBlock], out: &mut String) {
        let reopen = self.open_ins.as_ref().map(|(m, _)| m.clone());
        self.close_ins(out);
        self.notes += 1;
        let id = format!("{}ftn{}", self.prefix, self.notes);
        let (class, parent) = if endnote { ("endnote", "Endnote") } else { ("footnote", "Footnote") };
        let saved = (
            std::mem::take(&mut self.cur_style),
            std::mem::take(&mut self.chain),
            self.part,
            self.note_parent.replace(parent),
            std::mem::replace(&mut self.comment_ends, comment_ends_at(blocks, 1)),
            std::mem::take(&mut self.pending_replies),
        );
        let mut body = String::new();
        self.blocks(blocks, &mut body, 1);
        self.close_ins(&mut body);
        (self.cur_style, self.chain, self.part, self.note_parent, self.comment_ends, self.pending_replies) = saved;
        if body.is_empty() {
            body.push_str(&format!("<text:p text:style-name=\"{parent}\"/>"));
        }
        // Its number in document order, in the document's format from its first number (§6.3.3:
        // the citation is the text shown; LibreOffice renumbers on opening, other readers may
        // not). Without the document's numbering, LibreOffice's defaults: 1, 2, 3 and i, ii, iii.
        let nth = if endnote { &mut self.endnotes } else { &mut self.footnotes };
        *nth = nth.saturating_add(1);
        let (fmt, start) = match self.note_numbers {
            Some(n) => n[usize::from(endnote)],
            None if endnote => (craft_wordmodel::section::NumFormat::LowerRoman, 1),
            None => (craft_wordmodel::section::NumFormat::Decimal, 1),
        };
        let number = fmt.format(start.max(1).saturating_add(*nth - 1));
        let (label, citation) = if custom.is_empty() { (String::new(), number) } else { (format!(" text:label=\"{}\"", x(custom)), x(custom)) };
        out.push_str(&format!(
            "<text:note text:id=\"{id}\" text:note-class=\"{class}\"><text:note-citation{label}>{citation}</text:note-citation><text:note-body>{body}</text:note-body></text:note>"
        ));
        if let Some(m) = reopen {
            self.open_ins(&m, out);
        }
    }
}
