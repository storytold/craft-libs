use super::{CharProps, FieldState, InlineObject, Item, MAX_FIELD_DEPTH, PB, Phase, Reader, StoryCtx};
use craft_wordmodel::link::hyperlink_target;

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

/// `ASK` and `SET` only assign text to a bookmark: their result is never shown (ECMA-376 §17.16.5.4, §17.16.5.60).
pub(super) fn shows_nothing(instr: &str) -> bool {
    instr.split_whitespace().next().is_some_and(|name| name.eq_ignore_ascii_case("ASK") || name.eq_ignore_ascii_case("SET"))
}

/// A bookmark's, comment's, editable range's or content control's boundary in a field's result. It
/// shows nothing, so its run properties aren't the result's. A nested field's boundaries don't count.
fn is_result_marker(item: &Item) -> bool {
    matches!(item, Item::Obj { value: o, .. } if o.is_marker() && !matches!(**o, InlineObject::FieldStart { .. } | InlineObject::FieldEnd))
}

/// Which pieces of the result should precede the compact field? Of those before the first
/// visible one, keep an opening whose range ends partway through the text after the
/// field, but don't move an independent end with it. Record interior ends even without a
/// local start: an enclosing field may hold the start and see only the compacted child.
/// Without a local start, an editable range's interior end precedes the field: the range
/// must not grow over protected text.
fn leading_markers(buf: &mut [(Item, CharProps)], first: usize, last: usize) -> Vec<bool> {
    #[derive(PartialEq, Eq, Hash)]
    enum Range<'a> {
        Bookmark(&'a str),
        Comment(u32),
        Permission(u32),
    }
    let mut before = vec![true; first];
    before.resize(buf.len(), false);
    let mut open: std::collections::HashMap<Range, Vec<usize>> = std::collections::HashMap::new();
    let mut leading_end = false;
    for (i, (item, _)) in buf.iter_mut().enumerate() {
        let Item::Obj { value, interior_end } = item else { continue };
        let (range, start) = match &**value {
            InlineObject::BookmarkStart { name } => (Range::Bookmark(name), true),
            InlineObject::BookmarkEnd { name } => (Range::Bookmark(name), false),
            InlineObject::CommentStart { id } => (Range::Comment(*id), true),
            InlineObject::CommentEnd { id } => (Range::Comment(*id), false),
            InlineObject::PermStart { id, .. } => (Range::Permission(*id), true),
            InlineObject::PermEnd { id } => (Range::Permission(*id), false),
            _ => continue,
        };
        if start {
            open.entry(range).or_default().push(i);
        } else if i < first {
            // A comment or permission at this edge has a position even if collapsed.
            let paired = open.get_mut(&range).and_then(Vec::pop).is_some();
            leading_end |= !paired || !matches!(range, Range::Bookmark(_));
        } else {
            *interior_end |= i < last;
            if *interior_end {
                match open.get_mut(&range).and_then(Vec::pop) {
                    Some(at) => before[at] = false,
                    None => before[i] = matches!(range, Range::Permission(_)),
                }
            }
        }
    }
    // Empty bookmarks and empty controls alone still follow a compact field.
    if !leading_end && open.values().flatten().all(|at| *at >= first) {
        before[..first].fill(false);
    }
    before
}

impl Reader<'_> {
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
        // too, so the field stays in the document and is saved again. Markers in its result stay in that range.
        let empty_link = !nested_in_instr
            && hyperlink_target(&f.instr).is_some()
            && f.buf.iter().all(|(it, _)| is_result_marker(it) || matches!(it, Item::Text(t) if t.is_empty()));
        if (f.phase == Phase::Instr && !nested_in_instr && is_range_instr(&f.instr)) || empty_link {
            // A range field with no result yet.
            self.emit_obj(
                sc,
                pb,
                InlineObject::FieldStart { instr: f.instr.trim().to_string(), locked: f.locked, dirty: f.dirty, form: f.form },
                &f.props,
            );
            self.emit_result_markers(sc, pb, f.buf.into_iter());
            self.emit_obj(sc, pb, InlineObject::FieldEnd, &f.props);
            return;
        }
        // A `HYPERLINK` field is a link, as a `w:hyperlink` is: its result stays ordinary content
        // carrying the link, so a tab in it reaches its tab stop and the `PAGEREF` in a table of
        // contents entry (Word for the web writes them this way) stays a field of its own (#2174).
        if !nested_in_instr && let Some(target) = hyperlink_target(&f.instr) {
            let mut before = None;
            for (it, mut p) in f.buf {
                match &it {
                    // A content control's start keeps its own formatting and its end takes that
                    // of the piece before it, as they read back: a link is written inside a
                    // control, never round its start.
                    Item::Obj { value: o, .. } if matches!(**o, InlineObject::ControlStart { .. }) => {}
                    Item::Obj { value: o, .. } if matches!(**o, InlineObject::ControlEnd) => p.link = before,
                    _ => {
                        p.link.get_or_insert_with(|| target.clone());
                    }
                }
                before = p.link.clone();
                match it {
                    Item::Text(t) => self.emit_text(sc, pb, &t, &p),
                    Item::Obj { value, interior_end } => self.emit_result_obj(sc, pb, *value, &p, interior_end),
                }
            }
            return;
        }
        // A cached result holding a picture, chart or shape (`INCLUDEPICTURE`'s embedded
        // picture) can't be a text result: keep the field as a range around it so the picture
        // stays in the document and is saved again. The linked source is never read.
        // A tracked insertion or deletion inside the result (one the field itself isn't wrapped
        // in) keeps the field a range too: a cached text result has one revision at most, so
        // each piece stays an ordinary run with its own `w:ins` / `w:del` (#1037). A marker
        // between such wrappers isn't a run.
        let tracked_inside = f.buf.iter().any(|(it, p)| !is_result_marker(it) && (p.ins, p.del) != (f.props.ins, f.props.del));
        // So does a content control's boundary among the result's text or objects. With the
        // control markers after a compact field a control begun in the result would lose its
        // content, and one begun before the field would gain the text after its end. Markers
        // alone (empty controls among them) never require a range field, nor does a result that
        // is never shown.
        let (mut control_depth, mut ended_from_before) = (0_usize, false);
        let controlled_result = f.form.is_empty()
            && !shows_nothing(&f.instr)
            && f.buf.iter().any(|(item, _)| match item {
                Item::Obj { value: o, .. } if matches!(**o, InlineObject::ControlStart { .. }) => {
                    control_depth += 1;
                    false
                }
                Item::Obj { value: o, .. } if matches!(**o, InlineObject::ControlEnd) => {
                    match control_depth.checked_sub(1) {
                        Some(depth) => control_depth = depth,
                        None => ended_from_before = true,
                    }
                    false
                }
                Item::Text(text) => (control_depth > 0 || ended_from_before) && !text.is_empty(),
                Item::Obj { value: o, .. } => (control_depth > 0 || ended_from_before) && !o.is_marker(),
            });
        // A uniform result needs one formatting revision; a mix needs independent runs. Markers
        // aren't runs of the result.
        let format_changes = || f.buf.iter().filter(|(it, _)| !is_result_marker(it)).map(|(_, p)| &p.fmt_change);
        let mixed_format_changes = format_changes().zip(format_changes().skip(1)).any(|(a, b)| a != b);
        // A text result keeps no run properties of its own: a break clearing floats keeps its run,
        // except in a result that is never shown, which a range would put in the visible text.
        let clearing_break = !shows_nothing(&f.instr) && f.buf.iter().any(|(_, p)| p.break_clear.is_some());
        if !nested_in_instr
            && (tracked_inside
                || mixed_format_changes
                || clearing_break
                || controlled_result
                || f.buf.iter().any(|(it, _)| matches!(it, Item::Obj { value: o, .. } if o.frame().is_some())))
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
                    Item::Obj { value, interior_end } => self.emit_result_obj(sc, pb, *value, &p, interior_end),
                }
            }
            self.emit_obj(sc, pb, InlineObject::FieldEnd, &f.props);
            return;
        }
        let mut result = String::new();
        // The visible result owns the field's formatting; empty results keep the begin's.
        let mut props = &f.props;
        let (mut first, mut last) = (0, 0);
        for (i, (it, p)) in f.buf.iter().enumerate() {
            let text = match it {
                Item::Text(t) => t.as_str(),
                Item::Obj { value: o, .. } => o.plain_text(),
            };
            if !text.is_empty() {
                if result.is_empty() {
                    first = i;
                    props = p;
                }
                last = i;
                result.push_str(text);
            }
        }
        let (instr, result) = match enclosure(&f) {
            // Word writes no result for enclosed characters: the text is their plain text.
            Some(e) => (e.instr(), if result.is_empty() { e.text } else { result }),
            None => (f.instr.trim().to_string(), result),
        };
        let obj = InlineObject::Field { instr, result, locked: f.locked, dirty: f.dirty, code: false, form: f.form };
        if let Some(parent) = sc.fields.last_mut()
            && !parent.spilled
            && parent.phase == Phase::Instr
        {
            parent.instr.push_str(obj.plain_text());
            return;
        }
        // Keep both sides in source order. A whole-result range can wrap the field, and
        // an end at the next field's leading edge need not include that field's text.
        let props = props.clone();
        let mut pieces = f.buf;
        let mut before = leading_markers(&mut pieces, first, last).into_iter();
        let leading = pieces.extract_if(.., |_| before.next().unwrap_or(false));
        self.emit_result_markers(sc, pb, leading);
        self.emit_obj(sc, pb, obj, &props);
        self.emit_result_markers(sc, pb, pieces.into_iter());
    }

    fn emit_result_markers(&mut self, sc: &mut StoryCtx, pb: &mut PB, pieces: impl Iterator<Item = (Item, CharProps)>) {
        for (item, props) in pieces.filter(|(item, _)| is_result_marker(item)) {
            if let Item::Obj { value, interior_end } = item {
                self.emit_result_obj(sc, pb, *value, &props, interior_end);
            }
        }
    }

    /// At a paragraph end, or at a marker after a full result, open fields can't keep
    /// buffering: emit them (empty result) and let the rest of their result flow as ordinary
    /// text.
    pub(super) fn spill_fields(&mut self, sc: &mut StoryCtx, pb: &mut PB) {
        for f in sc.fields.iter_mut() {
            if f.spilled || f.range {
                continue;
            }
            f.spilled = true;
            let form = std::mem::take(&mut f.form);
            pb.push_obj(
                InlineObject::Field { instr: f.instr.trim().to_string(), result: String::new(), locked: f.locked, dirty: f.dirty, code: false, form },
                &f.props,
            );
            for (it, p) in f.buf.drain(..) {
                match it {
                    Item::Text(t) => pb.push_text(&t, &p),
                    Item::Obj { value: o, .. } => pb.push_obj(*o, &p),
                }
            }
        }
    }
}
