use super::{CharProps, FieldState, InlineObject, Item, MAX_FIELD_DEPTH, PB, Phase, Reader, StoryCtx};
use craft_wordmodel::link::hyperlink_target;
use craft_wordmodel::{Pos, StoryRef};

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

/// Give the content control markers of `p` the formatting reading `p` gives them: the
/// block-level control starts opening it that of the first character after them
/// (`read_block_sdt`), each control end that of the character before it, and all of them the
/// paragraph mark's when it holds nothing else.
fn control_markers_like_their_neighbours(p: &mut craft_wordmodel::Paragraph) {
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
    let _ = p.format(0, lead, &|c| *c = first.clone());
    for (at, _) in markers.iter().filter(|(_, start)| !start) {
        let before = if *at == 0 { p.mark.clone() } else { p.props_of_char(at - 1).clone() };
        let _ = p.format(*at, at + width, &|c| *c = before.clone());
    }
}

struct FieldLink {
    start: Pos,
    end: Pos,
    target: String,
}

impl Reader<'_> {
    /// Pair in story order, as `end_field` does, before the model pairs each cell separately.
    /// Otherwise an end outside its start's cell can close an enclosing field instead, or the
    /// start can take that field's end. Discard both misplaced markers, not the result.
    fn field_links(&self, story: StoryRef, discard: &mut Vec<Pos>) -> Vec<FieldLink> {
        let mut open = Vec::new();
        let mut links = Vec::new();
        for path in self.doc.para_paths(story) {
            let Some(p) = self.doc.para(story, &path) else { continue };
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
        links
    }

    /// Turn each `HYPERLINK` range field of a story (one whose result ran over a paragraph mark:
    /// [`Self::spill_fields`]) into its link on the text between its ends, as `end_field` does
    /// within one paragraph. Only a field with both ends becomes a link: a field left open at the
    /// end of its story makes no field (ECMA-376 Part 1 §17.16.18).
    pub(in crate::read) fn finish_field_links(&mut self, story: StoryRef) {
        let (mut markers, mut touched) = (Vec::new(), Vec::new());
        // An inner hyperlink closes first and owns its text before an outer link fills gaps.
        for field in self.field_links(story, &mut markers) {
            // Empty ranges must keep their code (including the empty-link case in #3287).
            let paths = self.doc.paths_between(&field.start, &field.end);
            let nonempty = paths.iter().any(|path| {
                self.doc.para(story, path).is_some_and(|p| {
                    let from = if *path == field.start.path { field.start.off + craft_wordmodel::para::OBJ.len_utf8() } else { 0 };
                    let to = if *path == field.end.path { field.end.off } else { p.len() };
                    p.text.get(from..to).is_some_and(|text| text.chars().any(|c| c != craft_wordmodel::para::OBJ))
                        || p.objects_with_offsets().any(|(off, o)| off >= from && off < to && !o.is_marker())
                })
            });
            if !nonempty {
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
                    let starts: Vec<usize> = p
                        .objects_with_offsets()
                        .filter(|(at, o)| (from..to).contains(at) && matches!(o, InlineObject::ControlStart { control } if !control.block))
                        .map(|(at, _)| at)
                        .collect();
                    let mut at = from;
                    for start in starts {
                        let _ = p.format(at, start, &link);
                        at = start + craft_wordmodel::para::OBJ.len_utf8();
                    }
                    let _ = p.format(at, to, &link);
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
        if f.phase == Phase::Instr && !nested_in_instr && is_range_instr(&f.instr) {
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
        if !nested_in_instr
            && (tracked_inside || mixed_format_changes || f.buf.iter().any(|(it, _)| matches!(it, Item::Obj(o) if o.frame().is_some())))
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
