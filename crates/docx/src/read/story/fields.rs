use super::{
    CharProps, El, FieldState, InlineObject, Item, MAX_FIELD_DATA, MAX_FIELD_DEPTH, MAX_FORM, MAX_NESTED_DATA, PB, Phase, Reader, StoryCtx,
    on_off_attr,
};
use craft_wordmodel::link::hyperlink_target;
use craft_wordmodel::para::{FieldPayload, NestedDataField};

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
    crate::read::is_toc(instr) || is_addin(instr)
}

fn is_addin(instr: &str) -> bool {
    instr.trim_start().get(..5).is_some_and(|k| k.eq_ignore_ascii_case("ADDIN"))
}

/// The begin marker's `w:fldData`, exactly as written.
fn field_data(begin: &El) -> String {
    let Some(data) = begin.child("w:fldData").map(|d| d.text()) else { return String::new() };
    if data.len() > MAX_FIELD_DATA {
        log::warn!("docx: field data of {} bytes is over the limit and is dropped", data.len());
        return String::new();
    }
    data
}

impl FieldState {
    /// The start marker that keeps this field as a range. Takes the form and payload.
    fn start_marker(&mut self) -> InlineObject {
        let payload = std::mem::take(&mut self.payload);
        InlineObject::FieldStart {
            instr: self.instr.trim().to_string(),
            locked: self.locked,
            dirty: self.dirty,
            form: std::mem::take(&mut self.form),
            payload: (payload != FieldPayload::default()).then(|| std::sync::Arc::new(payload)),
        }
    }
}

/// `ASK` and `SET` only assign text to a bookmark: their result is never shown (ECMA-376 §17.16.5.4, §17.16.5.60).
fn shows_nothing(instr: &str) -> bool {
    instr.split_whitespace().next().is_some_and(|name| name.eq_ignore_ascii_case("ASK") || name.eq_ignore_ascii_case("SET"))
}

impl Reader<'_> {
    // ---- fields ----

    /// Opens a field at `begin`: a `w:fldChar` begin, or a `w:fldSimple`, whose code is `instr`.
    pub(super) fn begin_field(&mut self, sc: &mut StoryCtx, props: CharProps, instr: String, begin: &El) {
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
            locked: on_off_attr(begin, "w:fldLock"),
            dirty: on_off_attr(begin, "w:dirty"),
            range: false,
            sizes: Vec::new(),
            form: begin.child("w:ffData").map(|f| f.to_xml()).filter(|x| x.len() <= MAX_FORM).unwrap_or_default(),
            payload: FieldPayload { data: field_data(begin), nested: Vec::new() },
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
            let obj = f.start_marker();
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
        let Some(mut f) = sc.fields.pop() else { return };
        if f.range {
            self.emit_obj(sc, pb, InlineObject::FieldEnd, &f.props);
            return;
        }
        if f.spilled {
            return;
        }
        // An `ADDIN` field with no result in another's code only holds data for it: a citation manager's
        // record, which the program needs to find the citation's sources again.
        if nested_in_instr
            && f.buf.is_empty()
            && is_addin(&f.instr)
            && let Some(parent) = sc.fields.last_mut().filter(|p| is_addin(&p.instr))
        {
            if parent.payload.nested.len() < MAX_NESTED_DATA {
                parent.payload.nested.push(NestedDataField {
                    instr: f.instr.trim().to_string(),
                    data: f.payload.data,
                    ins: f.props.ins,
                    del: f.props.del,
                });
            } else {
                log::warn!("docx: more than {MAX_NESTED_DATA} data fields in one field's code; the rest are dropped");
            }
            return;
        }
        // A `HYPERLINK` field with no result has no characters to carry its link (LibreOffice writes a link to
        // an anchor in another file this way, with the link's text after the field). Keep it as an empty range
        // too, so the field stays in the document and is saved again.
        let empty_link =
            !nested_in_instr && hyperlink_target(&f.instr).is_some() && f.buf.iter().all(|(it, _)| matches!(it, Item::Text(t) if t.is_empty()));
        if (f.phase == Phase::Instr && !nested_in_instr && is_range_instr(&f.instr)) || empty_link {
            // A range field with no result yet.
            let start = f.start_marker();
            self.emit_obj(sc, pb, start, &f.props);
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
            let start = f.start_marker();
            self.emit_obj(sc, pb, start, &f.props);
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

    /// At a paragraph end, open fields can't keep buffering: emit them (empty result) and
    /// let the rest of their result flow as ordinary text.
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
                    Item::Obj(o) => pb.push_obj(*o, &p),
                }
            }
        }
    }
}
