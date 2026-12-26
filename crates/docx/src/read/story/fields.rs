use std::ops::Range;

use super::{Block, Blocks, CharProps, FieldState, InlineObject, Item, MAX_FIELD_DEPTH, MAX_TABLE_DEPTH, PB, Phase, Reader, StoryCtx};
use craft_wordmodel::link::hyperlink_target;
use craft_wordmodel::{Paragraph, Path, Pos, Run, StoryRef};

/// Enclosed characters (`eq \o\ac(○,字)`), with their style from the code's font sizes: Word
/// enlarges the symbol (bigger than the text, which keeps the field's size) or shrinks the text
/// (smaller than the symbol).
fn enclosure(f: &FieldState) -> Option<craft_wordmodel::eq::Enclosure> {
    use craft_wordmodel::eq::{EncloseShape, EncloseStyle, Enclosure};
    let mut e = Enclosure::parse(&f.instr)?;
    let size_at = |at: usize| f.sizes.iter().rev().find(|(start, _)| *start <= at).and_then(|(_, s)| *s);
    let sym = f.instr.char_indices().find(|(_, c)| EncloseShape::from_symbol(&c.to_string()) == Some(e.shape)).map(|(i, _)| i)?;
    let txt = e.text.chars().next().and_then(|c| f.instr.get(sym..)?.find(c).map(|i| i + sym)).unwrap_or(sym);
    let base = f.props.size;
    e.style = match (size_at(sym), size_at(txt)) {
        (Some(s), Some(t)) if s > t + 0.01 && base.is_none_or(|b| t >= b - 0.01) => EncloseStyle::Enlarge,
        (Some(s), None) if base.is_none_or(|b| s > b + 0.01) => EncloseStyle::Enlarge,
        _ => EncloseStyle::Shrink,
    };
    Some(e)
}

/// Fields kept as ranges: those whose result another program writes, with formatting and often
/// several paragraphs (TOCs and citation managers' `ADDIN` fields).
fn is_range_instr(instr: &str) -> bool {
    crate::read::is_toc(instr) || instr.trim_start().get(..5).is_some_and(|k| k.eq_ignore_ascii_case("ADDIN"))
}

/// What [`restyle`] does to the formatting of a span.
enum Restyle<'a> {
    /// Changes each character's own formatting.
    Apply(&'a dyn Fn(&mut CharProps)),
    /// Replaces it.
    Set(&'a CharProps),
    /// Replaces it with the formatting of the character before the span, as the spans before
    /// have left it, or with the paragraph mark's at the paragraph's start.
    LikeBefore,
}

/// Restyle the `spans` of `p`, in order and not overlapping, in one pass over its runs, as one
/// `Paragraph::format` call per span in turn would. A call per content control marker walked
/// every run each time, so a linked paragraph of many controls took time quadratic in them.
fn restyle(p: &mut Paragraph, spans: &[(Range<usize>, Restyle<'_>)]) {
    #[cfg(test)]
    if tests::PER_SPAN.get() {
        tests::restyle_per_span(p, spans);
        return;
    }
    if spans.iter().all(|(span, _)| span.is_empty()) {
        return;
    }
    #[cfg(test)]
    tests::RESTYLE_WORK.set(tests::RESTYLE_WORK.get() + p.runs.len() + spans.len());
    let mut runs: Vec<Run> = Vec::with_capacity(p.runs.len() + 2 * spans.len());
    let mut spans = spans.iter().filter(|(span, _)| !span.is_empty()).peekable();
    let mut start = 0;
    for run in std::mem::take(&mut p.runs) {
        let end = start + run.len;
        let mut at = start;
        while at < end {
            while spans.next_if(|(span, _)| span.end <= at).is_some() {}
            let (to, how) = match spans.peek() {
                Some((span, how)) if span.start <= at => (span.end.min(end), Some(how)),
                Some((span, _)) => (span.start.min(end), None),
                None => (end, None),
            };
            let props = match how {
                Some(Restyle::Apply(f)) => {
                    let mut props = run.props.clone();
                    f(&mut props);
                    props
                }
                Some(Restyle::Set(props)) => (*props).clone(),
                Some(Restyle::LikeBefore) => runs.last().map_or_else(|| p.mark.clone(), |before| before.props.clone()),
                None => run.props.clone(),
            };
            runs.push(Run { len: to - at, props });
            at = to;
        }
        start = end;
    }
    p.runs = runs;
    p.normalize();
    p.touch();
}

/// Give the content control markers of `p` the formatting reading `p` gives them: the
/// block-level control starts opening it that of the first character after them
/// (`read_block_sdt`), each control end that of the character before it, and all of them the
/// paragraph mark's when it holds nothing else.
fn control_markers_like_their_neighbours(p: &mut Paragraph) {
    let width = craft_wordmodel::para::OBJ.len_utf8();
    let markers: Vec<(usize, bool)> = p
        .objects_with_offsets()
        .filter_map(|(at, o)| match o {
            InlineObject::ControlStart { control } if control.block => Some((at, true)),
            InlineObject::ControlEnd => Some((at, false)),
            _ => None,
        })
        .collect();
    let lead = markers.iter().enumerate().take_while(|(i, (at, start))| *start && *at == i * width).count() * width;
    let mut tail = p.len();
    for (at, start) in markers.iter().rev() {
        if *start || at + width != tail || *at < lead {
            break;
        }
        tail = *at;
    }
    let first = if lead < tail { p.props_of_char(lead).clone() } else { p.mark.clone() };
    let mut spans = vec![(0..lead, Restyle::Set(&first))];
    spans.extend(markers.iter().filter(|(_, start)| !start).map(|(at, _)| (*at..at + width, Restyle::LikeBefore)));
    restyle(p, &spans);
}

/// The path of every paragraph in `blocks`, in document order, in tables as deep as the reader
/// builds them. `Document::para_paths` stops at 16, and the end of a field begun deeper would then
/// close another field.
fn all_para_paths(blocks: &Blocks, prefix: &mut Vec<u32>, out: &mut Vec<Path>, depth: usize) {
    for (i, b) in blocks.iter().enumerate() {
        prefix.push(i as u32);
        match &**b {
            Block::Para(_) => out.push(Path(prefix.clone())),
            Block::Table(t) if depth < MAX_TABLE_DEPTH => {
                for (r, row) in t.rows.iter().enumerate() {
                    for (c, cell) in row.cells.iter().enumerate() {
                        prefix.extend([r as u32, c as u32]);
                        all_para_paths(&cell.blocks, prefix, out, depth + 1);
                        prefix.truncate(prefix.len() - 2);
                    }
                }
            }
            Block::Table(_) => {}
        }
        prefix.pop();
    }
}

struct FieldLink {
    start: Pos,
    end: Pos,
    target: String,
}

/// `ASK` and `SET` only assign text to a bookmark: their result is never shown (ECMA-376 §17.16.5.4, §17.16.5.60).
fn shows_nothing(instr: &str) -> bool {
    instr.split_whitespace().next().is_some_and(|name| name.eq_ignore_ascii_case("ASK") || name.eq_ignore_ascii_case("SET"))
}

impl Reader<'_> {
    /// Pair in story order, as `end_field` does, before the model pairs each cell separately.
    /// Otherwise an end outside its start's cell can close an enclosing field instead, or the
    /// start can take that field's end. Discard both misplaced markers, not the result.
    fn field_links(&self, story: StoryRef, paths: &[Path], discard: &mut Vec<Pos>) -> Vec<FieldLink> {
        let mut open = Vec::new();
        let mut links = Vec::new();
        for path in paths {
            let Some(p) = self.doc.para(story, path) else { continue };
            for (off, obj) in p.objects_with_offsets() {
                match obj {
                    InlineObject::FieldStart { instr, .. } => open.push((Pos::new(story, path.clone(), off), instr)),
                    InlineObject::FieldEnd => {
                        let Some((start, instr)) = open.pop() else { continue };
                        let end = Pos::new(story, path.clone(), off);
                        if start.path.parent() != path.parent() {
                            discard.extend([start, end]);
                        } else if let Some(target) = hyperlink_target(instr) {
                            links.push(FieldLink { start, end, target });
                        }
                    }
                    _ => {}
                }
            }
        }
        // A field still open at the end of a `w:altChunk` document makes none. Its start goes with
        // these, so the content control markers beside it are seen to as well.
        if self.chunks.nesting > 0 {
            discard.extend(open.into_iter().map(|(start, _)| start));
        }
        links
    }

    /// Turn each `HYPERLINK` range field of a story (one whose result ran over a paragraph mark:
    /// [`Self::spill_fields`]) into its link on the text between its ends, as `end_field` does
    /// within one paragraph. Only a field with both ends becomes a link: a field left open at the
    /// end of its story makes no field (ECMA-376 Part 1 §17.16.18).
    pub(in crate::read) fn finish_field_links(&mut self, story: StoryRef) {
        let mut paths = Vec::new();
        if let Some(blocks) = self.doc.story(story) {
            all_para_paths(blocks, &mut Vec::new(), &mut paths, 0);
        }
        let (mut markers, mut touched) = (Vec::new(), Vec::new());
        // An inner hyperlink closes first and owns its text before an outer link fills gaps.
        for field in self.field_links(story, &paths, &mut markers) {
            // Empty ranges must keep their code (including the empty-link case in #3287).
            let from = paths.partition_point(|path| *path < field.start.path);
            let to = paths.partition_point(|path| *path <= field.end.path);
            let paths = paths.get(from..to).unwrap_or_default().to_vec();
            let nonempty = paths.iter().any(|path| {
                self.doc.para(story, path).is_some_and(|p| {
                    let from = if *path == field.start.path { field.start.off + craft_wordmodel::para::OBJ.len_utf8() } else { 0 };
                    let to = if *path == field.end.path { field.end.off } else { p.len() };
                    // An empty link's ends are side by side. Looking through the paragraph's objects
                    // for each would take time quadratic in its empty links.
                    if from >= to {
                        return false;
                    }
                    p.text.get(from..to).is_some_and(|text| text.chars().any(|c| c != craft_wordmodel::para::OBJ))
                        || p.objects_with_offsets().any(|(off, o)| off >= from && off < to && !o.is_marker())
                })
            });
            if !nonempty {
                continue;
            }
            // Each run of a link holds its own copy of the target: at most one for each run of these
            // paragraphs, and one more where a content control's start, which stays unlinked, splits
            // a run. Past the file's budget this field stays a field, and so does every later one: a
            // link round this field must not take its text.
            let copies: usize = paths.iter().filter_map(|path| self.doc.para(story, path)).map(|p| p.runs.len() + p.objects.len()).sum();
            self.chunks.link_bytes = self.chunks.link_bytes.saturating_sub(copies.saturating_mul(field.target.len()));
            if self.chunks.link_bytes == 0 {
                continue;
            }
            let link = |props: &mut CharProps| {
                props.link.get_or_insert_with(|| field.target.clone());
            };
            for path in paths {
                if let Ok(p) = self.doc.para_mut(story, &path) {
                    let from = if path == field.start.path { field.start.off } else { 0 };
                    let to = if path == field.end.path { field.end.off } else { p.len() };
                    // Importing a link must not change the paragraph mark's own formatting, nor an
                    // inline content control's start: a link is written inside a control, never
                    // round its start, so the start reads back without it.
                    let mut spans = Vec::new();
                    let mut at = from;
                    for (start, o) in p.objects_with_offsets() {
                        if (from..to).contains(&start) && matches!(o, InlineObject::ControlStart { control } if !control.block) {
                            spans.push((at..start, Restyle::Apply(&link)));
                            at = start + craft_wordmodel::para::OBJ.len_utf8();
                        }
                    }
                    spans.push((at..to, Restyle::Apply(&link)));
                    restyle(p, &spans);
                }
                touched.push(path);
            }
            markers.extend([field.start, field.end]);
        }
        // Remove converted links' boundaries and cross-cell pairs only after using all offsets.
        markers.sort();
        for Pos { path, off, .. } in markers.into_iter().rev() {
            if let Ok(p) = self.doc.para_mut(story, &path) {
                // Deleting a paragraph's last character gives its mark that character's
                // formatting; a link's start or end leaving its paragraph empty must not.
                let mark = p.mark.clone();
                let _ = p.delete(off, off + craft_wordmodel::para::OBJ.len_utf8());
                p.mark = mark;
                touched.push(path);
            }
        }
        // Content control markers took their formatting from the characters beside them when
        // they were read, before the field boundaries were removed.
        touched.sort();
        touched.dedup();
        for path in touched {
            if let Ok(p) = self.doc.para_mut(story, &path) {
                control_markers_like_their_neighbours(p);
            }
        }
    }

    // ---- fields ----

    pub(super) fn begin_field(&mut self, sc: &mut StoryCtx, props: CharProps, instr: String, locked: bool, dirty: bool, form: String) {
        if sc.fields.len() >= MAX_FIELD_DEPTH || sc.ignored_begins > 0 {
            sc.ignored_begins += 1;
            return;
        }
        // Fields nested deeper than the cap are ignored (their content flows to the enclosing field).
        sc.fields.push(FieldState {
            instr,
            phase: Phase::Instr,
            spilled: false,
            buf: Vec::new(),
            props,
            locked,
            dirty,
            range: false,
            sizes: Vec::new(),
            form,
        });
    }

    /// Whether the field below the innermost one is still collecting its code (a field nested
    /// in another's code contributes text to that code, never content).
    fn parent_in_instr(sc: &StoryCtx) -> bool {
        let n = sc.fields.len();
        n >= 2 && sc.fields.get(n - 2).is_some_and(|p| !p.spilled && !p.range && p.phase == Phase::Instr)
    }

    /// `separate`: the code is complete; a range field starts its result here.
    pub(super) fn separate_field(&mut self, sc: &mut StoryCtx, pb: &mut PB) {
        if sc.ignored_begins > 0 {
            return;
        }
        let nested_in_instr = Self::parent_in_instr(sc);
        let Some(f) = sc.fields.last_mut() else { return };
        if f.range {
            return;
        }
        f.phase = Phase::Result;
        if !f.spilled && !nested_in_instr && is_range_instr(&f.instr) {
            f.range = true;
            let obj =
                InlineObject::FieldStart { instr: f.instr.trim().to_string(), locked: f.locked, dirty: f.dirty, form: std::mem::take(&mut f.form) };
            let props = f.props.clone();
            self.emit_obj(sc, pb, obj, &props);
        }
    }

    pub(super) fn end_field(&mut self, sc: &mut StoryCtx, pb: &mut PB) {
        if sc.ignored_begins > 0 {
            sc.ignored_begins -= 1;
            return;
        }
        let nested_in_instr = Self::parent_in_instr(sc);
        let Some(f) = sc.fields.pop() else { return };
        if f.range {
            self.emit_obj(sc, pb, InlineObject::FieldEnd, &f.props);
            return;
        }
        if f.spilled {
            return;
        }
        // A `HYPERLINK` field with no result has no characters to carry its link (LibreOffice writes a link to
        // an anchor in another file this way, with the link's text after the field). Keep it as an empty range
        // too, so the field stays in the document and is saved again.
        let empty_link =
            !nested_in_instr && hyperlink_target(&f.instr).is_some() && f.buf.iter().all(|(it, _)| matches!(it, Item::Text(t) if t.is_empty()));
        if (f.phase == Phase::Instr && !nested_in_instr && is_range_instr(&f.instr)) || empty_link {
            // A range field with no result yet.
            self.emit_obj(
                sc,
                pb,
                InlineObject::FieldStart { instr: f.instr.trim().to_string(), locked: f.locked, dirty: f.dirty, form: f.form },
                &f.props,
            );
            self.emit_obj(sc, pb, InlineObject::FieldEnd, &f.props);
            return;
        }
        // A `HYPERLINK` field is a link, as a `w:hyperlink` is: its result stays ordinary content
        // carrying the link, so a tab in it reaches its tab stop and the `PAGEREF` in a table of
        // contents entry (Word for the web writes them this way) stays a field of its own (#2174).
        if !nested_in_instr && let Some(target) = hyperlink_target(&f.instr) {
            for (it, mut p) in f.buf {
                p.link.get_or_insert_with(|| target.clone());
                match it {
                    Item::Text(t) => self.emit_text(sc, pb, &t, &p),
                    Item::Obj(o) => self.emit_obj(sc, pb, *o, &p),
                }
            }
            return;
        }
        // A cached result holding a picture, chart or shape (`INCLUDEPICTURE`'s embedded
        // picture) can't be a text result: keep the field as a range around it so the picture
        // stays in the document and is saved again. The linked source is never read.
        // A tracked insertion or deletion inside the result (one the field itself isn't wrapped
        // in) keeps the field a range too: a cached text result has one revision at most, so
        // each piece stays an ordinary run with its own `w:ins` / `w:del` (#1037).
        let tracked_inside = f.buf.iter().any(|(_, p)| (p.ins, p.del) != (f.props.ins, f.props.del));
        // A uniform result needs one formatting revision; a mix needs independent runs.
        let mixed_format_changes = f.buf.windows(2).any(|pair| pair[0].1.fmt_change != pair[1].1.fmt_change);
        // A text result keeps no run properties of its own: a break clearing floats keeps its run,
        // except in a result that is never shown, which a range would put in the visible text.
        let clearing_break = !shows_nothing(&f.instr) && f.buf.iter().any(|(_, p)| p.break_clear.is_some());
        if !nested_in_instr
            && (tracked_inside
                || mixed_format_changes
                || clearing_break
                || f.buf.iter().any(|(it, _)| matches!(it, Item::Obj(o) if o.frame().is_some())))
        {
            self.emit_obj(
                sc,
                pb,
                InlineObject::FieldStart { instr: f.instr.trim().to_string(), locked: f.locked, dirty: f.dirty, form: f.form },
                &f.props,
            );
            for (it, p) in f.buf {
                match it {
                    Item::Text(t) => self.emit_text(sc, pb, &t, &p),
                    Item::Obj(o) => self.emit_obj(sc, pb, *o, &p),
                }
            }
            self.emit_obj(sc, pb, InlineObject::FieldEnd, &f.props);
            return;
        }
        let mut result = String::new();
        for (it, _) in &f.buf {
            match it {
                Item::Text(t) => result.push_str(t),
                Item::Obj(o) => result.push_str(o.plain_text()),
            }
        }
        let (instr, result) = match enclosure(&f) {
            // Word writes no result for enclosed characters: the text is their plain text.
            Some(e) => (e.instr(), if result.is_empty() { e.text } else { result }),
            None => (f.instr.trim().to_string(), result),
        };
        // The visible result owns the field's formatting; empty results keep the begin's.
        let props = f
            .buf
            .iter()
            .find_map(|(it, p)| match it {
                Item::Text(t) if !t.is_empty() => Some(p),
                Item::Obj(o) if !o.plain_text().is_empty() => Some(p),
                _ => None,
            })
            .unwrap_or(&f.props)
            .clone();
        let obj = InlineObject::Field { instr, result, locked: f.locked, dirty: f.dirty, code: false, form: f.form };
        if let Some(parent) = sc.fields.last_mut()
            && !parent.spilled
            && parent.phase == Phase::Instr
        {
            parent.instr.push_str(obj.plain_text());
            return;
        }
        self.emit_obj(sc, pb, obj, &props);
    }

    /// At a paragraph end, open fields can't keep buffering. A complex field ends at its end
    /// character, not at a paragraph mark (ECMA-376 Part 1 §17.16.18), so a field in its result
    /// becomes a range field here, its result flowing on as content up to its end; a `HYPERLINK`
    /// field's link waits for that end ([`Self::finish_field_links`]). A field still in its code,
    /// nested in another field's code or holding a legacy form's definition is emitted empty,
    /// and the rest of its result flows on as ordinary text.
    pub(super) fn spill_fields(&mut self, sc: &mut StoryCtx, pb: &mut PB) {
        let mut in_instr = false;
        for f in sc.fields.iter_mut() {
            let nested_in_instr = in_instr;
            in_instr |= f.phase == Phase::Instr;
            if f.spilled || f.range {
                continue;
            }
            if f.phase == Phase::Result && !nested_in_instr && f.form.is_empty() {
                f.range = true;
                let form = std::mem::take(&mut f.form);
                pb.push_obj(InlineObject::FieldStart { instr: f.instr.trim().to_string(), locked: f.locked, dirty: f.dirty, form }, &f.props);
            } else {
                // Incomplete codes and legacy form definitions keep the existing fallback: a
                // legacy form stays the compact field it was before this change.
                f.spilled = true;
                let form = std::mem::take(&mut f.form);
                pb.push_obj(
                    InlineObject::Field {
                        instr: f.instr.trim().to_string(),
                        result: String::new(),
                        locked: f.locked,
                        dirty: f.dirty,
                        code: false,
                        form,
                    },
                    &f.props,
                );
            }
            for (it, p) in f.buf.drain(..) {
                match it {
                    Item::Text(t) => pb.push_text(&t, &p),
                    Item::Obj(o) => pb.push_obj(*o, &p),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::io::Write;
    use std::ops::Range;

    use craft_wordmodel::{Document, Paragraph, StoryRef};

    use super::Restyle;

    std::thread_local! {
        /// Makes [`super::restyle`] format one span at a time, as before it: the reference its one
        /// pass is compared with.
        pub(super) static PER_SPAN: Cell<bool> = const { Cell::new(false) };
        /// The runs and spans [`super::restyle`] walked on this thread.
        pub(super) static RESTYLE_WORK: Cell<usize> = const { Cell::new(0) };
    }

    /// The formatting [`super::restyle`] replaced: one `Paragraph::format` call per span, in turn.
    pub(super) fn restyle_per_span(p: &mut Paragraph, spans: &[(Range<usize>, Restyle<'_>)]) {
        for (span, how) in spans {
            let _ = match how {
                Restyle::Apply(f) => p.format(span.start, span.end, *f),
                Restyle::Set(props) => p.format(span.start, span.end, &|c| *c = (*props).clone()),
                Restyle::LikeBefore => {
                    let before = if span.start == 0 { p.mark.clone() } else { p.props_of_char(span.start - 1).clone() };
                    p.format(span.start, span.end, &|c| *c = before.clone())
                }
            };
        }
    }

    const NS: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships""#;
    const END: &str = r#"<w:r><w:fldChar w:fldCharType="end"/></w:r>"#;

    /// A package with `body`, and `header` as the default header when given.
    fn package(body: &str, header: Option<&str>) -> Vec<u8> {
        let section = if header.is_some() { r#"<w:sectPr><w:headerReference w:type="default" r:id="rIdH"/></w:sectPr>"# } else { "" };
        let document = format!("<w:document {NS}><w:body>{body}{section}</w:body></w:document>");
        let rels = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rIdH" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/header" Target="header1.xml"/></Relationships>"#;
        let mut files = vec![("word/document.xml", document)];
        if let Some(header) = header {
            files.push(("word/_rels/document.xml.rels", rels.to_string()));
            files.push(("word/header1.xml", format!("<w:hdr {NS}>{header}</w:hdr>")));
        }
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for (name, xml) in files {
            zip.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
            zip.write_all(xml.as_bytes()).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    fn link(target: &str) -> String {
        format!(
            r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText>HYPERLINK \l "{target}"</w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r>"#
        )
    }

    fn t(text: &str) -> String {
        format!(r#"<w:r><w:t xml:space="preserve">{text}</w:t></w:r>"#)
    }

    fn bold(text: &str) -> String {
        format!(r#"<w:r><w:rPr><w:b/></w:rPr><w:t xml:space="preserve">{text}</w:t></w:r>"#)
    }

    fn p(content: &str) -> String {
        format!("<w:p>{content}</w:p>")
    }

    fn sdt(content: &str) -> String {
        format!(r#"<w:sdt><w:sdtPr><w:tag w:val="box"/></w:sdtPr><w:sdtContent>{content}</w:sdtContent></w:sdt>"#)
    }

    /// The link targets a story's text carries.
    fn targets(doc: &Document, story: StoryRef) -> Vec<String> {
        let paths = doc.para_paths(story);
        let runs = paths.iter().filter_map(|path| doc.para(story, path)).flat_map(|p| &p.runs);
        runs.filter_map(|r| r.props.link.clone()).collect()
    }

    #[test]
    fn restyling_in_one_pass_reads_as_a_format_call_per_span_did() {
        let a = || link("a");
        let shapes = [
            ("no controls", p(&format!("{}{}{}", a(), t("One "), bold("bold"))) + &p(&format!("{}{END}{}", bold("Two"), t("After"))), None),
            (
                "a link over four paragraphs",
                [p(&format!("{}{}{}", t("Before"), a(), t("One"))), p(&t("Two")), p(""), p(&format!("{}{END}{}", bold("Four"), t("After")))].concat(),
                None,
            ),
            (
                "inline controls in the link",
                p(&format!("{}{}", a(), t("One")))
                    + &p(&format!(
                        "{}{}{}{}{}{}{}{END}{}",
                        t("Two"),
                        sdt(&t("In")),
                        sdt(""),
                        sdt(&bold("Bold")),
                        sdt(&t("x")),
                        sdt(&t("y")),
                        t("Three"),
                        t("After")
                    )),
                None,
            ),
            (
                "nested inline controls",
                p(&format!("{}{}", a(), t("One")))
                    + &p(&format!("{}{END}{}", sdt(&format!("{}{}{}", t("A"), sdt(&format!("{}{}", t("B"), sdt(""))), t("C"))), t("After"))),
                None,
            ),
            (
                "a block control round the link's start",
                sdt(&(p(&t("Before")) + &p(&format!("{}{}", a(), t("In"))))) + &p(&format!("{}{END}{}", t("Mid"), t("After"))),
                None,
            ),
            (
                "a block control round the link's end",
                p(&format!("{}{}", a(), t("One"))) + &sdt(&(p(&format!("{}{END}{}", t("Two"), t("After"))) + &p(&t("Next")))),
                None,
            ),
            (
                "nested block controls round both ends",
                sdt(&(p(&t("x")) + &sdt(&p(&format!("{}{}", a(), t("In"))))))
                    + &p(&t("Mid"))
                    + &sdt(&(sdt(&p(&format!("{}{END}", t("Last")))) + &p(&t("y")))),
                None,
            ),
            (
                "an inline control round the link's start",
                p(&format!("{}{}{}", t("Before"), sdt(&format!("{}{}", a(), t("In"))), t("Out"))) + &p(&format!("{}{END}", t("Two"))),
                None,
            ),
            (
                "an inline control round the link's end",
                p(&format!("{}{}", a(), t("One"))) + &p(&format!("{}{}{}", t("Two"), sdt(&format!("{}{END}{}", t("B"), t("C"))), t("After"))),
                None,
            ),
            (
                "a link in a link",
                [
                    p(&format!("{}{}{}", link("outer"), t("A"), sdt(&t("x")))),
                    p(&format!("{}{}{}", link("inner"), t("B"), sdt(""))),
                    p(&format!("{}{END}{}{}{END}{}", t("C"), sdt(&t("y")), t("D"), t("After"))),
                ]
                .concat(),
                None,
            ),
            (
                "a link over a table cell's two paragraphs",
                format!(
                    "<w:tbl><w:tr><w:tc>{}{}</w:tc></w:tr></w:tbl>{}",
                    p(&format!("{}{}", a(), sdt(&t("x")))),
                    p(&format!("{}{END}", t("y"))),
                    p(&t("After"))
                ),
                None,
            ),
            ("many controls", p(&format!("{}{}", a(), t("One"))) + &p(&format!("{}{END}", sdt(&t("x")).repeat(40))), None),
            (
                "a header",
                p(&t("Body")),
                Some(p(&format!("{}{}{}", link("h"), t("Head"), sdt(&t("x")))) + &p(&format!("{}{}{END}", t("Two"), sdt("")))),
            ),
        ];
        for (name, body, header) in shapes {
            let bytes = package(&body, header.as_deref());
            RESTYLE_WORK.set(0);
            let one_pass = crate::read(&bytes).unwrap();
            assert!(RESTYLE_WORK.get() > 0, "{name}: nothing was restyled");
            let story = if header.is_some() { StoryRef::Part(one_pass.last_section.headers.default.unwrap()) } else { StoryRef::Body };
            assert!(!targets(&one_pass, story).is_empty(), "{name}: nothing was linked");
            PER_SPAN.set(true);
            let per_span = crate::read(&bytes);
            PER_SPAN.set(false);
            assert_eq!(one_pass, per_span.unwrap(), "{name}");
        }
    }

    /// The work [`super::restyle`] does while a link over two paragraphs is read, the second
    /// holding `n` inline content controls.
    fn restyle_work(n: usize) -> usize {
        let bytes = package(&(p(&format!("{}{}", link("a"), t("One"))) + &p(&format!("{}{END}", sdt(&t("x")).repeat(n)))), None);
        RESTYLE_WORK.set(0);
        crate::read(&bytes).unwrap();
        RESTYLE_WORK.get()
    }

    #[test]
    fn a_link_round_many_content_controls_is_formatted_in_linear_work() {
        // A format call per control start and per control end walked every run of the paragraph
        // each time: 8x the controls cost about 64x the work.
        let (small, big) = (restyle_work(500), restyle_work(4000));
        assert!(small >= 500, "{small}: the work count no longer sees the link's and the controls' formatting");
        assert!(big <= 12 * small, "8x the controls cost {:.1}x the work ({small} -> {big})", big as f64 / small as f64);
    }

    /// The steps reading a paragraph of `n` links with no text takes.
    fn empty_links_work(n: usize) -> u64 {
        let bytes = package(&p(&format!("{}{END}", link("a")).repeat(n)), None);
        craft_wordmodel::work::count(|| drop(crate::read(&bytes).unwrap()))
    }

    #[test]
    fn many_empty_links_in_a_paragraph_are_read_in_linear_work() {
        // A link with no text stays a field. Looking for its text walked the whole paragraph
        // for each link: 8x the links cost about 64x the work.
        let (small, big) = (empty_links_work(100), empty_links_work(800));
        assert!(small >= 100, "{small}: the work count no longer sees the walks of the paragraph");
        assert!(big <= 12 * small, "8x the links cost {:.1}x the work ({small} -> {big})", big as f64 / small as f64);
    }
}
