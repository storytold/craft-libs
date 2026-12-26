use super::{
    ChangeAttrs, CharProps, InlineObject, Paragraph, PartRels, Piece, PropChange, RevisionKind, W, Writer, empty_change, open_change, ppr_inner, rpr,
    rpr_inner, rt,
};

impl Writer<'_> {
    pub(super) fn para(&mut self, w: &mut W, p: &Paragraph, rels: &mut PartRels, top: bool, depth: usize) {
        // Which content control markers are written inline (set by `blocks`).
        let inline = std::mem::take(&mut self.inline_controls);
        // A drop cap is a separate framed paragraph holding the first character.
        if let Some(lines) = p.props.drop_cap.filter(|l| *l > 0)
            && let Some(first) = p.text.chars().next().filter(|c| !matches!(*c, craft_wordmodel::para::OBJ | '\t' | '\n' | '\u{c}' | '\u{e}'))
            && p.text.len() > first.len_utf8()
        {
            let mut head = p.clone();
            let tail = head.split_off(first.len_utf8()).ok();
            if let Some(mut tail) = tail {
                head.props.drop_cap = Some(lines);
                // The letter's own font goes on its run (`w:rFonts`).
                if let Some(f) = p.props.drop_cap_font.as_ref().filter(|f| !f.trim().is_empty()) {
                    for r in &mut head.runs {
                        r.props.font = Some(f.clone());
                    }
                }
                head.section = None;
                self.para_inner(w, &head, rels, false, depth, true);
                tail.props.drop_cap = None;
                tail.section = p.section.clone();
                self.inline_controls = inline.iter().filter_map(|o| o.checked_sub(first.len_utf8())).collect();
                self.para_inner(w, &tail, rels, top, depth, false);
                return;
            }
        }
        self.inline_controls = inline;
        self.para_inner(w, p, rels, top, depth, false);
    }

    fn write_mark_rpr(&mut self, w: &mut W, mark: &CharProps, mark_revs: &[(u32, &str)]) {
        w.open("w:rPr", &[]);
        for (idx, tag) in mark_revs {
            let a = self.change_attrs(*idx);
            empty_change(w, tag, &a);
        }
        rpr_inner(w, mark);
        if let Some(ch) = mark.fmt_change.as_deref() {
            self.rpr_change(w, ch);
        }
        w.close("w:rPr");
    }

    fn para_inner(&mut self, w: &mut W, p: &Paragraph, rels: &mut PartRels, top: bool, depth: usize, framed: bool) {
        let para_id = self.take_para_id(p);
        match &para_id {
            Some(id) => w.open("w:p", &[("w14:paraId", id), ("w14:textId", "77777777")]),
            None => w.open("w:p", &[]),
        }
        let mut pp = p.props.clone();
        if !framed {
            pp.drop_cap = None;
        }
        let section = if top { p.section.as_deref() } else { None };
        // A tracked paragraph mark: `w:ins` / `w:del` first in the mark's `w:rPr` (CT_ParaRPr).
        let mark_revs: Vec<(u32, &str)> = [(p.mark.ins, "w:ins"), (p.mark.del, "w:del")]
            .into_iter()
            .filter_map(|(idx, tag)| idx.filter(|i| self.rev_kind(Some(*i)).is_some_and(|k| k != RevisionKind::Format)).map(|i| (i, tag)))
            .map(|(i, tag)| (i, self.rev_tag(i, tag)))
            .collect();
        let has_mark = crate::write::props::has_rpr(&p.mark) || !mark_revs.is_empty() || p.mark.fmt_change.is_some();
        if !pp.is_empty() || has_mark || section.is_some() {
            w.open("w:pPr", &[]);
            let num_change = pp.num_change.as_ref().map(|c| {
                let mut a = self.change_attrs(c.rev);
                a.push(("w:original", c.original.clone()));
                a
            });
            // `w:jc` encodes alignment and kashida length together. A justified paragraph
            // whose kashida is unset (`None`) still inherits a length from its style; writing
            // `both` would read back as `Some(Kashida::None)` and cancel that length.
            if pp.align == Some(craft_wordmodel::props::Align::Justify) && pp.kashida.is_none() {
                pp.kashida = Some(self.styles().resolve_para(&pp).kashida);
            }
            ppr_inner(w, &pp, framed, num_change.as_ref());
            if has_mark {
                self.write_mark_rpr(w, &p.mark, &mark_revs);
            }
            if let Some(s) = section {
                self.sectpr(w, s, rels);
            }
            // The paragraph properties before a tracked change come last (§17.13.5.29).
            if let Some(ch) = &pp.fmt_change {
                let a = self.change_attrs(ch.rev);
                open_change(w, "w:pPrChange", &a);
                w.open("w:pPr", &[]);
                ppr_inner(w, &ch.old, false, None);
                w.close("w:pPr");
                w.close("w:pPrChange");
            }
            w.close("w:pPr");
        }
        // A note whose text holds no reference to the note itself starts its first paragraph with
        // its reference mark (unless it is cited only with a custom mark); a note that holds one
        // gets the mark there (`note_blocks`).
        if let Some(mark) = self.pending_mark.take() {
            w.raw("<w:r><w:rPr><w:vertAlign w:val=\"superscript\"/></w:rPr>");
            w.empty(mark, &[]);
            w.raw("</w:r>");
        }
        // A header's watermark, in its first top-level paragraph (not a table cell or text box).
        if depth == 0
            && let Some(run) = self.pending_watermark.take()
        {
            w.raw(&run);
        }
        // Taken before the content so a nested story (a text box in an entry) can't claim them.
        if std::mem::take(&mut self.toc_begin_here)
            && let Some((instr, locked, dirty, form, props)) = self.toc_field.take()
        {
            self.rev_open(w, &props);
            self.field_start(w, super::field::FieldData { instr: &instr, result: "", locked, dirty, form: &form }, &props);
            self.rev_close(w, &props);
        }
        let toc_end = std::mem::take(&mut self.toc_end_here);
        self.para_content(w, p, rels, depth);
        if toc_end {
            w.raw(r#"<w:r><w:fldChar w:fldCharType="end"/></w:r>"#);
        }
        // Move ranges stay open across a moved paragraph mark; others end with the paragraph.
        let mark_moves = self.moves_of(&p.mark);
        self.move_ranges(w, &mark_moves);
        w.close("w:p");
    }

    fn para_content(&mut self, w: &mut W, p: &Paragraph, rels: &mut PartRels, depth: usize) {
        // Taken first: a text box in this paragraph writes paragraphs of its own.
        let inline = std::mem::take(&mut self.inline_controls);
        // Split into pieces with their props.
        let mut pieces: Vec<(Piece, &CharProps)> = Vec::new();
        let mut k = 0usize;
        // Runs of mixed direction are split so Word orders them as WordCraft does (#1543).
        let rtl_para = self.doc.styles.resolve_para(&p.props).bidi;
        let styles = &self.doc.styles;
        let para_style = p.props.style.as_deref();
        let para_lang = crate::write::bidi::para_inherits_lang_bidi(styles, para_style);
        let formatted = crate::write::bidi::direction_spans(&p.text, rtl_para, p.run_ranges(), |c| {
            para_lang || crate::write::bidi::char_style_has_lang_bidi(styles, c)
        });
        // The model merges adjacent runs with equal formatting; an unedited paragraph is written
        // with the runs the file had, since Word lays merged runs out differently (#3306).
        let mut source = SourcePieces::within(p, &formatted, &self.doc.revisions, &mut self.source_run_bytes);
        let spans = source.split(&formatted);
        for (range, props) in &spans {
            source.note(range.start, pieces.len());
            let props: &CharProps = props;
            let range = range.clone();
            let base = range.start;
            let Some(text) = p.text.get(range) else { continue };
            let sym_font = props.sym_font.as_deref().filter(|f| !f.trim().is_empty());
            let mut buf = String::new();
            for (ci, c) in text.char_indices() {
                let special = if c == craft_wordmodel::para::OBJ {
                    let o = p.objects.get(k);
                    k += 1;
                    Some(match o {
                        Some(o) => Piece::Obj(o, base + ci),
                        None => Piece::Text(String::new()),
                    })
                } else {
                    char_piece(c, sym_font)
                };
                match special {
                    Some(sp) => {
                        if !buf.is_empty() {
                            pieces.push((Piece::Text(std::mem::take(&mut buf)), props));
                        }
                        pieces.push((sp, props));
                    }
                    None => buf.push(c),
                }
            }
            if !buf.is_empty() {
                pieces.push((Piece::Text(buf), props));
            }
        }

        let mut open_link = None;
        let mut i = 0;
        while i < pieces.len() {
            let Some((piece, props)) = pieces.get(i) else { break };
            let props: &CharProps = props;
            // Content control boundaries: written inline when the plan says so (else they are
            // written around the paragraph, or were left without a partner). A hyperlink never
            // crosses one.
            if let Piece::Obj(o @ (InlineObject::ControlStart { .. } | InlineObject::ControlEnd), off) = piece {
                if inline.binary_search(off).is_ok() {
                    if open_link.take().is_some() {
                        w.close("w:hyperlink");
                    }
                    match o {
                        InlineObject::ControlStart { control } => crate::write::sdt::open(w, control),
                        _ => crate::write::sdt::close(w),
                    }
                }
                i += 1;
                continue;
            }
            // Hyperlinks with different ScreenTips, destination locations or history settings
            // stay separate even if their target is shared.
            let base = link_target_tip_location;
            // Text with no history of its own (typed into a link) takes the history of the link it
            // is in: the open one, or else the first of the following text in the same link that has one.
            let link = base(props).map(|(target, tip, location)| {
                let history = match open_link {
                    Some((open_target, open_tip, open_location, open_history))
                        if (open_target, open_tip, open_location) == (target, tip, location) =>
                    {
                        props.link_history.or(open_history)
                    }
                    _ => props.link_history.or_else(|| {
                        pieces
                            .iter()
                            .skip(i + 1)
                            .map(|(_, p)| *p)
                            .take_while(|p| base(p) == Some((target, tip, location)))
                            .find_map(|p| p.link_history)
                    }),
                };
                (target, tip, location, history)
            });
            if link != open_link {
                if open_link.is_some() {
                    w.close("w:hyperlink");
                }
                if let Some((link, tip, location, hist)) = link {
                    let id;
                    let target = if let Some(anchor) = link.strip_prefix('#') {
                        ("w:anchor", anchor)
                    } else {
                        id = rels.add(rt::HYPERLINK, link, true);
                        ("r:id", id.as_str())
                    };
                    let mut attrs = [("", ""); 5];
                    let mut n = 0;
                    attrs[n] = target;
                    n += 1;
                    if let Some(h) = link_history_val(hist) {
                        attrs[n] = ("w:history", h);
                        n += 1;
                    }
                    if let Some(tip) = tip {
                        attrs[n] = ("w:tooltip", tip);
                        n += 1;
                    }
                    if let Some(location) = location {
                        attrs[n] = ("w:docLocation", location);
                        n += 1;
                    }
                    w.open("w:hyperlink", &attrs[..n]);
                }
                open_link = link;
            }
            match piece {
                Piece::Obj(o, _) => {
                    self.object(w, o, props, &source.run_attrs(i), rels, depth);
                    i += 1;
                }
                _ => {
                    // Gather simple pieces sharing these props into one run.
                    let mut j = i;
                    while let Some((pc, pr)) = pieces.get(j) {
                        if (j > i && source.starts_at(j)) || matches!(pc, Piece::Obj(..)) || !(std::ptr::eq(*pr, props) || *pr == props) {
                            break;
                        }
                        j += 1;
                    }
                    let del = self.is_del(props);
                    let moves = self.moves_of(props);
                    self.move_ranges(w, &moves);
                    self.rev_open(w, props);
                    w.open("w:r", &source.run_attrs(i));
                    self.rpr(w, props);
                    for (pc, _) in pieces.get(i..j).unwrap_or(&[]) {
                        match pc {
                            Piece::Text(t) if !t.is_empty() => w.leaf(if del { "w:delText" } else { "w:t" }, &[("xml:space", "preserve")], t),
                            Piece::Tab => w.empty("w:tab", &[]),
                            Piece::Br(None) => match props.break_clear {
                                Some(c) => w.empty("w:br", &[("w:clear", c.ooxml())]),
                                None => w.empty("w:br", &[]),
                            },
                            Piece::Br(Some(t)) => w.empty("w:br", &[("w:type", t)]),
                            Piece::NbHyphen => w.empty("w:noBreakHyphen", &[]),
                            Piece::SoftHyphen => w.empty("w:softHyphen", &[]),
                            Piece::Sym(font, c) => w.empty("w:sym", &[("w:font", font), ("w:char", &format!("{:04X}", u32::from(*c)))]),
                            _ => {}
                        }
                    }
                    w.close("w:r");
                    self.rev_close(w, props);
                    i = j.max(i + 1);
                }
            }
        }
        if open_link.is_some() {
            w.close("w:hyperlink");
        }
    }

    fn rev_kind(&self, idx: Option<u32>) -> Option<RevisionKind> {
        idx.and_then(|i| self.doc.revisions.get(i as usize)).map(|r| r.kind)
    }

    /// Deleted text goes in `w:delText`; text moved away stays in `w:t` (§17.13.5.22).
    pub(super) fn is_del(&self, props: &CharProps) -> bool {
        props.del.is_some() && self.rev_kind(props.del) != Some(RevisionKind::Format) && self.doc.move_name(props.del).is_none()
    }

    /// The revision a shape's text box text is written deleted with: the anchor's deletion. A box
    /// moved away with its anchor keeps `w:t`, as moved text does.
    pub(super) fn box_deletion(&self, props: &CharProps) -> Option<u32> {
        if self.is_del(props) { props.del } else { None }
    }

    /// `w:ins` / `w:del`, or `w:moveTo` / `w:moveFrom` when revision `idx` is one end of a move.
    fn rev_tag(&self, idx: u32, tag: &'static str) -> &'static str {
        match (self.doc.move_name(Some(idx)).is_some(), tag) {
            (true, "w:ins") => "w:moveTo",
            (true, "w:del") => "w:moveFrom",
            _ => tag,
        }
    }

    /// `w:id`, `w:author`, `w:date` and `w16du:dateUtc` of a tracked change by revision `idx`.
    pub(crate) fn change_attrs(&mut self, idx: u32) -> ChangeAttrs {
        let id = self.ids.fresh();
        let r = self.doc.revisions.get(idx as usize);
        let author = crate::write::annotation_author(self.doc, r.map_or("", |r| r.author.as_str())).to_string();
        let mut a = vec![("w:id", id.to_string()), ("w:author", author)];
        // Remove date and time (§17.15.1.69): tracked changes are saved without their dates.
        if let Some(r) = r.filter(|_| !self.doc.settings.remove_date_time) {
            if !r.date.is_empty() {
                a.push(("w:date", r.date.clone()));
            }
            if let Some(utc) = r.date_utc.as_ref().filter(|d| !d.is_empty()) {
                a.push(("w16du:dateUtc", utc.clone()));
            }
        }
        a
    }

    /// A run's `w:rPr`, with its tracked formatting change last (§17.13.5.31).
    pub(super) fn rpr(&mut self, w: &mut W, c: &CharProps) {
        let Some(ch) = c.fmt_change.as_deref() else { return rpr(w, c) };
        w.open("w:rPr", &[]);
        rpr_inner(w, c);
        self.rpr_change(w, ch);
        w.close("w:rPr");
    }

    fn rpr_change(&mut self, w: &mut W, ch: &PropChange<CharProps>) {
        let a = self.change_attrs(ch.rev);
        open_change(w, "w:rPrChange", &a);
        w.open("w:rPr", &[]);
        rpr_inner(w, &ch.old);
        w.close("w:rPr");
        w.close("w:rPrChange");
    }

    pub(super) fn rev_open(&mut self, w: &mut W, props: &CharProps) {
        for (idx, tag) in [(props.ins, "w:ins"), (props.del, "w:del")] {
            let Some(idx) = idx else { continue };
            if self.rev_kind(Some(idx)) == Some(RevisionKind::Format) {
                continue;
            }
            let tag = self.rev_tag(idx, tag);
            let a = self.change_attrs(idx);
            open_change(w, tag, &a);
        }
    }

    pub(super) fn rev_close(&mut self, w: &mut W, props: &CharProps) {
        for (idx, tag) in [(props.del, "w:del"), (props.ins, "w:ins")] {
            if let Some(i) = idx
                && self.rev_kind(idx) != Some(RevisionKind::Format)
            {
                w.close(self.rev_tag(i, tag));
            }
        }
    }
}

/// The element `c` is written as, when it is not plain text.
fn char_piece(c: char, sym_font: Option<&str>) -> Option<Piece<'_>> {
    match c {
        '\t' => Some(Piece::Tab),
        '\n' => Some(Piece::Br(None)),
        '\u{000C}' => Some(Piece::Br(Some("page"))),
        '\u{000E}' => Some(Piece::Br(Some("column"))),
        // The hyphen elements have no font of their own, so in a symbol font these two stay
        // `w:sym` below.
        '\u{2011}' if sym_font.is_none() => Some(Piece::NbHyphen),
        '\u{00AD}' if sym_font.is_none() => Some(Piece::SoftHyphen),
        // `w:char` is a two-byte code (ST_ShortHexNumber) from U+0020, as the reader takes it;
        // anything else stays text.
        c if (0x20..=0xFFFF).contains(&u32::from(c)) => sym_font.map(|f| Piece::Sym(f, c)),
        _ => None,
    }
}

/// A run's hyperlink target with the ScreenTip and destination location it is written with, or
/// `None` outside a link.
fn link_target_tip_location(p: &CharProps) -> Option<(&str, Option<&str>, Option<&str>)> {
    p.link.as_deref().filter(|target| !target.is_empty()).map(|target| {
        (target, p.link_tooltip.as_deref().and_then(crate::bounded_link_tooltip), p.link_location.as_deref().and_then(crate::bounded_doc_location))
    })
}

/// The `w:history` value a hyperlink is written with: off or none when a .docx file gave that,
/// otherwise on, as Word writes it for a new link.
fn link_history_val(history: Option<craft_wordmodel::props::LinkHistory>) -> Option<&'static str> {
    use craft_wordmodel::props::LinkHistory;
    match history {
        None => Some("1"),
        Some(LinkHistory::Off) => Some("0"),
        Some(LinkHistory::Omitted) => None,
    }
}

/// A paragraph's source text-run boundaries and their `w:rsidR`/`w:rsidRPr` ids (hints kept from
/// the file read), mapped onto the pieces the writer emits, so runs keep their original splits.
struct SourcePieces<'a> {
    boundaries: &'a [usize],
    revisions: &'a [(usize, String)],
    edits: &'a [(usize, String)],
    /// Index of the first piece of each formatted span, with that span's ids.
    starts: Vec<(usize, Option<&'a str>, Option<&'a str>)>,
}

impl<'a> SourcePieces<'a> {
    fn new(p: &'a Paragraph) -> Self {
        let s = p.source_runs.as_deref();
        SourcePieces {
            boundaries: s.map_or(&[][..], |s| s.offsets_for(&p.text)),
            revisions: s.map_or(&[][..], |s| s.formatting_revisions_for(&p.text)),
            edits: s.map_or(&[][..], |s| s.editing_revisions_for(&p.text)),
            starts: Vec::new(),
        }
    }

    /// The paragraph's hints, while `left` pays for them. Each boundary kept inside a span
    /// writes that span's formatting once more: a save spends a bounded number of bytes on
    /// that, then paragraphs are written with the model's runs.
    fn within<P: std::ops::Deref<Target = CharProps>>(
        p: &'a Paragraph,
        formatted: &[(std::ops::Range<usize>, P)],
        revisions: &[craft_wordmodel::Revision],
        left: &mut usize,
    ) -> Self {
        let source = SourcePieces::new(p);
        match left.checked_sub(source.repeated_bytes(formatted, revisions)) {
            Some(rest) => {
                *left = rest;
                source
            }
            None => SourcePieces { boundaries: &[], revisions: &[], edits: &[], starts: Vec::new() },
        }
    }

    /// Roughly the bytes written only because of the boundaries inside the formatted spans: each
    /// starts a run that repeats its span's formatting and tracked-change wrappers.
    fn repeated_bytes<P: std::ops::Deref<Target = CharProps>>(
        &self,
        formatted: &[(std::ops::Range<usize>, P)],
        revisions: &[craft_wordmodel::Revision],
    ) -> usize {
        /// A run's tags and ids, its text element and its property and change elements.
        const RUN: usize = 256;
        // A change's author and dates, each character escaped at its longest.
        let change = |idx: Option<u32>| {
            let r = idx.and_then(|i| revisions.get(i as usize));
            r.map_or(0, |r| 6 * [r.author.len(), r.date.len(), r.date_utc.as_ref().map_or(0, String::len)].into_iter().fold(0, usize::saturating_add))
        };
        let mut bytes = 0usize;
        for (range, props) in formatted {
            let inside = self.boundaries.partition_point(|&i| i < range.end).saturating_sub(self.boundaries.partition_point(|&i| i <= range.start));
            if inside == 0 {
                continue;
            }
            let mut w = W { s: String::new() };
            rpr_inner(&mut w, props);
            let was = props.fmt_change.as_deref();
            if let Some(was) = was {
                rpr_inner(&mut w, &was.old);
            }
            let run = [RUN, w.s.len(), change(props.ins), change(props.del), change(was.map(|c| c.rev))].into_iter().fold(0, usize::saturating_add);
            bytes = bytes.saturating_add(run.saturating_mul(inside));
        }
        bytes
    }

    fn active(&self) -> bool {
        !self.boundaries.is_empty() || !self.revisions.is_empty() || !self.edits.is_empty()
    }

    /// Split the formatted spans at the source boundaries. The parts of a span share its
    /// formatting: a span cut many times holds it once.
    fn split<'p, P>(&self, formatted: &'p [(std::ops::Range<usize>, P)]) -> Vec<(std::ops::Range<usize>, &'p P)> {
        let mut spans = Vec::new();
        for (range, props) in formatted {
            let first = self.boundaries.partition_point(|&i| i <= range.start);
            let mut start = range.start;
            for &end in self.boundaries.get(first..).unwrap_or(&[]).iter().take_while(|&&i| i < range.end) {
                spans.push((start..end, props));
                start = end;
            }
            spans.push((start..range.end, props));
        }
        spans
    }

    /// The span starting at text offset `at` begins at piece `piece`.
    fn note(&mut self, at: usize, piece: usize) {
        if !self.active() {
            return;
        }
        let source_start = self.boundaries.get(self.boundaries.partition_point(|&i| i <= at).wrapping_sub(1)).copied().unwrap_or(0);
        let find = |ids: &'a [(usize, String)]| ids.binary_search_by_key(&source_start, |r| r.0).ok().and_then(|i| ids.get(i)).map(|r| r.1.as_str());
        self.starts.push((piece, find(self.revisions), find(self.edits)));
    }

    /// Does a source run start at piece `j`?
    fn starts_at(&self, j: usize) -> bool {
        self.starts.binary_search_by_key(&j, |s| s.0).is_ok()
    }

    /// The attributes of the run starting at piece `i`.
    fn run_attrs(&self, i: usize) -> Vec<(&'a str, &'a str)> {
        let k = self.starts.partition_point(|s| s.0 <= i).wrapping_sub(1);
        let Some(&(_, revision, edit)) = self.starts.get(k) else { return Vec::new() };
        let mut attrs = Vec::new();
        if let Some(id) = edit {
            attrs.push(("w:rsidR", id));
        }
        if let Some(id) = revision {
            attrs.push(("w:rsidRPr", id));
        }
        attrs
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use craft_wordmodel::para::SourceRuns;

    /// The cost of keeping a paragraph's source runs follows what they repeat: nothing where
    /// the formatting changes anyway, more for each boundary inside a span and for longer
    /// formatting.
    #[test]
    fn source_boundaries_cost_the_formatting_they_repeat() {
        let cost = |offsets: Vec<usize>, font: &str| {
            let mut p = Paragraph::new();
            p.push_text("AVAT", &CharProps { font: Some(font.into()), ..Default::default() });
            p.push_text("AR", &CharProps::default());
            p.source_runs = SourceRuns::new_with_revisions(&p.text, offsets, Vec::new(), Vec::new()).map(Box::new);
            let formatted: Vec<_> = p.run_ranges().collect();
            SourcePieces::new(&p).repeated_bytes(&formatted, &[])
        };
        assert_eq!(cost(vec![4], "Serif"), 0, "a boundary where the formatting changes repeats nothing");
        let (one, two) = (cost(vec![2, 4], "Serif"), cost(vec![1, 2, 4], "Serif"));
        assert!(one > 0 && two > one, "{one} {two}");
        assert!(cost(vec![2, 4], "A Longer Serif") > one);
        // What a save has left pays for a paragraph's boundaries, or the paragraph has none.
        let mut p = Paragraph::new();
        p.push_text("AVATAR", &CharProps { font: Some("Serif".into()), ..Default::default() });
        p.source_runs = SourceRuns::new_with_revisions(&p.text, vec![2, 4], Vec::new(), Vec::new()).map(Box::new);
        let formatted: Vec<_> = p.run_ranges().collect();
        let mut left = two;
        assert_eq!(SourcePieces::within(&p, &formatted, &[], &mut left).split(&formatted).len(), 3);
        assert!(left < two);
        assert_eq!(SourcePieces::within(&p, &formatted, &[], &mut left).split(&formatted).len(), 1, "written merged once the save has spent it");
    }
}
