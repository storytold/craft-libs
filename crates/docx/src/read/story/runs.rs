use craft_wordmodel::math::MathJc;
use craft_wordmodel::props::BreakClear;

use super::{
    CharProps, El, FieldState, InlineObject, Item, MAX_FORM, MAX_INSTR, MAX_RESULT, NoteKind, PB, PTabAlign, PTabBase, Phase, Reader, Rels,
    RevisionKind, RunCtx, StoryCtx, TextColor, children_of_choice, clean_text,
    fields::{is_result_marker, shows_nothing},
    int, measure, on_off_attr, placeholder_of, sink,
};

impl Reader<'_> {
    pub(super) fn read_inline_children(&mut self, sc: &mut StoryCtx, pb: &mut PB, e: &El, rels: &Rels, ctx: &RunCtx, depth: usize) {
        if depth > crate::xml::MAX_DEPTH {
            return;
        }
        for k in e.els() {
            self.read_inline(sc, pb, k, rels, ctx, depth);
        }
    }

    /// Read an inline child element (`w:r`, `m:oMath`, `m:oMathPara`, `w:ins`, etc.).
    fn read_inline(&mut self, sc: &mut StoryCtx, pb: &mut PB, k: &El, rels: &Rels, ctx: &RunCtx, depth: usize) {
        match k.name.as_str() {
            "w:r" => self.read_run(sc, pb, k, rels, ctx, depth),
            "w:hyperlink" => {
                let mut c = ctx.clone();
                let url = k.attr("r:id").and_then(|id| rels.by_id(id)).map(|r| r.target.trim().to_string()).filter(|u| !u.is_empty());
                let anchor = k.attr("w:anchor").filter(|a| !a.is_empty());
                let link = match (url, anchor) {
                    (Some(u), Some(a)) => Some(format!("{u}#{a}")),
                    (Some(u), None) => Some(u),
                    (None, Some(a)) => Some(format!("#{a}")),
                    (None, None) => None,
                };
                if let Some(link) = link {
                    c.link = Some(link);
                    c.link_location = k.attr("w:docLocation").and_then(crate::bounded_doc_location).map(str::to_string);
                    c.link_tooltip = k.attr("w:tooltip").and_then(crate::bounded_link_tooltip).map(std::sync::Arc::from);
                    // History on stays `None`: it is what the writer writes for a link with none.
                    c.link_history = match k.attr("w:history") {
                        Some(v) if crate::units::is_off_val(v) => Some(craft_wordmodel::props::LinkHistory::Off),
                        Some(_) => None,
                        None => Some(craft_wordmodel::props::LinkHistory::Omitted),
                    };
                }
                self.read_inline_children(sc, pb, k, rels, &c, depth + 1);
            }
            "w:ins" | "w:moveTo" => {
                let mut c = ctx.clone();
                c.ins = Some(if k.name == "w:moveTo" { self.move_revision(true, k, false) } else { self.revision(RevisionKind::Insert, k) });
                self.read_inline_children(sc, pb, k, rels, &c, depth + 1);
            }
            "w:del" | "w:moveFrom" => {
                let mut c = ctx.clone();
                c.del = Some(if k.name == "w:moveFrom" { self.move_revision(false, k, false) } else { self.revision(RevisionKind::Delete, k) });
                self.read_inline_children(sc, pb, k, rels, &c, depth + 1);
            }
            "w:moveFromRangeStart" | "w:moveFromRangeEnd" | "w:moveToRangeStart" | "w:moveToRangeEnd" => self.move_range(k),
            "w:fldSimple" => {
                let instr = k.attr("w:instr").unwrap_or("").to_string();
                let props = k.child("w:r").and_then(|r| r.child("w:rPr")).map(|p| self.run_props(p, ctx)).unwrap_or_else(|| self.run_props_none(ctx));
                self.begin_field(sc, props, instr, on_off_attr(k, "w:fldLock"), on_off_attr(k, "w:dirty"), String::new());
                self.separate_field(sc, pb);
                self.read_inline_children(sc, pb, k, rels, ctx, depth + 1);
                self.end_field(sc, pb);
            }
            "w:bookmarkStart" | "w:bookmarkEnd" | "w:commentRangeStart" | "w:commentRangeEnd" | "w:permStart" | "w:permEnd" => {
                if let Some(o) = self.marker(k) {
                    let props = self.run_props_none(ctx);
                    self.emit_marker(sc, pb, o, &props);
                }
            }
            "w:sdt" => self.read_inline_control(sc, pb, k, rels, ctx, depth),
            "w:smartTag" | "w:customXml" | "w:dir" | "w:bdo" => self.read_inline_children(sc, pb, k, rels, ctx, depth + 1),
            "m:oMath" => {
                let props = self.run_props_none(ctx);
                self.emit_omath(sc, pb, k, Default::default(), false, &props);
            }
            "m:oMathPara" => {
                let base_props = self.run_props_none(ctx);
                let jc = crate::read::math::para_jc(k);
                for c in k.els() {
                    match c.name.as_str() {
                        "m:oMath" => self.emit_omath(sc, pb, c, jc, true, &base_props),
                        "w:ins" | "w:moveTo" => {
                            let mut sub_ctx = ctx.clone();
                            sub_ctx.ins =
                                Some(if c.name == "w:moveTo" { self.move_revision(true, c, false) } else { self.revision(RevisionKind::Insert, c) });
                            let sub_props = self.run_props_none(&sub_ctx);
                            for m in c.children("m:oMath") {
                                self.emit_omath(sc, pb, m, jc, true, &sub_props);
                            }
                        }
                        "w:del" | "w:moveFrom" => {
                            let mut sub_ctx = ctx.clone();
                            sub_ctx.del = Some(if c.name == "w:moveFrom" {
                                self.move_revision(false, c, false)
                            } else {
                                self.revision(RevisionKind::Delete, c)
                            });
                            let sub_props = self.run_props_none(&sub_ctx);
                            for m in c.children("m:oMath") {
                                self.emit_omath(sc, pb, m, jc, true, &sub_props);
                            }
                        }
                        _ => {}
                    }
                }
            }
            "mc:AlternateContent" => {
                if let Some((o, link)) = self.read_alternate(sc, k, rels) {
                    let props = self.run_props_none(ctx);
                    self.emit_linked_obj(sc, pb, o, &props, link);
                } else if let Some(c) = children_of_choice(k) {
                    self.read_inline_children(sc, pb, c, rels, ctx, depth + 1);
                }
            }
            // Some generators write a break directly under the paragraph instead of inside a run.
            "w:br" | "w:cr" => {
                let props = self.run_props_none(ctx);
                self.read_run_child(sc, pb, k, (&props, rels), &mut None, depth + 1);
            }
            _ => {}
        }
    }

    /// An inline content control (`w:sdt`). Its start and end go where its content goes, into
    /// the paragraph or into the result of the field buffering it, so the control keeps it. A
    /// field can begin or end inside the control, moving its start or content out of the result
    /// it was read into, so its placeholder text waits for the paragraph
    /// ([`Self::placeholders_shown`]).
    fn read_inline_control(&mut self, sc: &mut StoryCtx, pb: &mut PB, k: &El, rels: &Rels, ctx: &RunCtx, depth: usize) {
        let Some(content) = k.child("w:sdtContent") else { return };
        let mut control = crate::read::sdt::sdt_pr(k.child("w:sdtPr"), false);
        control.end_pr_xml = crate::read::sdt::sdt_end_pr(k.child("w:sdtEndPr"));
        control.run_props = k.child("w:sdtPr").and_then(|pr| pr.child("w:rPr")).map(|r| self.pc.rpr(r));
        // The markers take the formatting of the content's first run (typing at the start of the
        // content continues it).
        let props = content.find("w:rPr").map(|p| self.run_props(p, ctx)).unwrap_or_else(|| self.run_props_none(ctx));
        self.emit_marker(sc, pb, InlineObject::ControlStart { control: Box::new(control) }, &props);
        self.read_inline_children(sc, pb, content, rels, ctx, depth + 1);
        // The end takes the formatting of what comes before it where it goes: the result of the
        // field buffering markers now, or the paragraph.
        let before = match Self::marker_field(&sc.fields) {
            Some(field) => sc.fields.get(field).and_then(|f| f.buf.last()).map(|(_, p)| p.clone()),
            None => pb.runs.last().map(|r| r.props.clone()),
        };
        self.emit_marker(sc, pb, InlineObject::ControlEnd, &before.unwrap_or(props));
    }

    /// Give each inline content control showing its placeholder the text it shows, once the
    /// paragraph is read: the text between its start and its end, with the results its compact
    /// fields show.
    pub(super) fn placeholders_shown(pb: &mut PB) {
        let width = craft_wordmodel::para::OBJ.len_utf8();
        let (mut open, mut shown) = (Vec::new(), Vec::new());
        let objects = pb.text.char_indices().filter(|(_, c)| *c == craft_wordmodel::para::OBJ).map(|(at, _)| at);
        for (index, (at, o)) in objects.zip(&pb.objects).enumerate() {
            match o {
                InlineObject::ControlStart { control } if !control.block => open.push((index, at + width, control.showing_placeholder)),
                InlineObject::ControlEnd => {
                    // Copy text only for a control that keeps it, and no more than it keeps: over a
                    // hundred controls can nest round one long text.
                    if let Some((start, from, true)) = open.pop() {
                        let results = pb.objects.get(start + 1..index).unwrap_or_default().iter().map(|o| match o {
                            InlineObject::Field { instr, result, .. } if !shows_nothing(instr) => result.as_str(),
                            _ => "",
                        });
                        let texts = pb.text.get(from..at).unwrap_or("").split(craft_wordmodel::para::OBJ);
                        let text = texts.zip(results.chain([""])).flat_map(|(text, result)| text.chars().chain(result.chars()));
                        shown.push((start, placeholder_of(&text.take(craft_wordmodel::control::MAX_CONTROL_TEXT).collect::<String>())));
                    }
                }
                _ => {}
            }
        }
        for (start, text) in shown {
            if let Some(InlineObject::ControlStart { control }) = pb.objects.get_mut(start) {
                control.placeholder_text = text;
            }
        }
    }

    fn run_props(&mut self, rpr: &El, ctx: &RunCtx) -> CharProps {
        let mut p = self.pc.rpr(rpr);
        p.link = ctx.link.clone();
        p.link_location = ctx.link_location.clone();
        p.link_tooltip = ctx.link_tooltip.clone();
        p.link_history = ctx.link_history;
        p.ins = ctx.ins;
        p.del = ctx.del;
        p.fmt_change = self.rpr_change(rpr);
        p
    }

    fn run_props_none(&self, ctx: &RunCtx) -> CharProps {
        CharProps {
            link: ctx.link.clone(),
            link_location: ctx.link_location.clone(),
            link_tooltip: ctx.link_tooltip.clone(),
            link_history: ctx.link_history,
            ins: ctx.ins,
            del: ctx.del,
            ..Default::default()
        }
    }

    fn read_run(&mut self, sc: &mut StoryCtx, pb: &mut PB, r: &El, rels: &Rels, ctx: &RunCtx, depth: usize) {
        let props = match r.child("w:rPr") {
            Some(p) => self.run_props(p, ctx),
            None => self.run_props_none(ctx),
        };
        let mut note: Option<(NoteKind, u32, Option<String>)> = None;
        for k in r.els() {
            self.read_run_child(sc, pb, k, (&props, rels), &mut note, depth + 1);
        }
        if let Some((kind, id, custom)) = note.take() {
            self.emit_obj(sc, pb, InlineObject::NoteRef { kind, id, custom: custom.unwrap_or_default() }, &props);
        }
    }

    fn read_run_child(
        &mut self,
        sc: &mut StoryCtx,
        pb: &mut PB,
        k: &El,
        (props, rels): (&CharProps, &Rels),
        note: &mut Option<(NoteKind, u32, Option<String>)>,
        depth: usize,
    ) {
        if depth > crate::xml::MAX_DEPTH {
            return;
        }
        // A custom footnote mark: the text right after the reference is the mark.
        if let Some((_, _, Some(custom))) = note.as_mut()
            && k.name == "w:t"
        {
            custom.push_str(&clean_text(&k.text()));
            return;
        }
        if k.name != "w:rPr"
            && let Some((kind, id, custom)) = note.take()
        {
            self.emit_obj(sc, pb, InlineObject::NoteRef { kind, id, custom: custom.unwrap_or_default() }, props);
        }
        match k.name.as_str() {
            "w:t" | "w:delText" => {
                let t = clean_text(&k.text());
                self.emit_text(sc, pb, &t, props);
            }
            "w:instrText" | "w:delInstrText" => {
                if let Some(f) = sc.fields.last_mut()
                    && f.phase == Phase::Instr
                    && !f.spilled
                    && f.instr.len() < MAX_INSTR
                {
                    if f.sizes.len() < 64 {
                        f.sizes.push((f.instr.len(), props.size));
                    }
                    f.instr.push_str(&k.text());
                }
            }
            "w:tab" => self.emit_text(sc, pb, "\t", props),
            // Alignment and base are required (ECMA-376 §17.3.3.23); without them it stays a plain tab.
            "w:ptab" => match (k.attr("w:alignment").and_then(PTabAlign::from_ooxml), k.attr("w:relativeTo").and_then(PTabBase::from_ooxml)) {
                (Some(align), Some(relative_to)) => {
                    let leader = crate::read::props::tab_leader(k.attr("w:leader").unwrap_or("none"));
                    self.emit_obj(sc, pb, InlineObject::PositionalTab { align, relative_to, leader }, props)
                }
                _ => self.emit_text(sc, pb, "\t", props),
            },
            "w:br" => {
                if sc.fields.iter().any(|f| f.phase == Phase::Instr) {
                    return;
                }
                let ty = k.attr("w:type").map(|t| t.trim().to_ascii_lowercase());
                let c = match ty.as_deref() {
                    Some("page") => "\u{000C}",
                    Some("column") => "\u{000E}",
                    _ => "\n",
                };
                match k.attr("w:clear").and_then(BreakClear::from_ooxml).filter(|_| c == "\n") {
                    Some(clear) => self.emit_text(sc, pb, c, &CharProps { break_clear: Some(clear), ..props.clone() }),
                    None => self.emit_text(sc, pb, c, props),
                }
            }
            "w:cr" if !sc.fields.iter().any(|f| f.phase == Phase::Instr) => {
                self.emit_text(sc, pb, "\n", props);
            }
            "w:cr" => {}
            "w:noBreakHyphen" => self.emit_text(sc, pb, "\u{2011}", props),
            "w:softHyphen" => self.emit_text(sc, pb, "\u{00AD}", props),
            "w:sym" => {
                let h_str = k.attr("w:char").map(|h| {
                    let s = h.trim();
                    let s = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")).unwrap_or(s);
                    let s = s.strip_prefix("U+").or_else(|| s.strip_prefix("u+")).unwrap_or(s);
                    s.strip_prefix("#x").or_else(|| s.strip_prefix("#X")).unwrap_or(s)
                });
                let ch = h_str.and_then(|h| u32::from_str_radix(h, 16).ok()).and_then(char::from_u32).filter(|c| *c as u32 >= 0x20);
                if let Some(ch) = ch {
                    let mut p = props.clone();
                    // The symbol's own font, kept apart from the run's (ECMA-376 §17.3.3.30).
                    if let Some(f) = k.attr("w:font").filter(|f| !f.trim().is_empty()) {
                        p.sym_font = Some(f.to_string());
                        // It is run content, which a tracked formatting change (`w:rPrChange`,
                        // §17.13.5.31) doesn't record: the symbol had it before the change too.
                        if let Some(change) = p.fmt_change.as_deref_mut() {
                            change.old.sym_font = Some(f.to_string());
                        }
                    }
                    self.emit_text(sc, pb, &ch.to_string(), &p);
                }
            }
            "w:fldChar" => match k.attr("w:fldCharType") {
                Some("begin") => {
                    let form = k.child("w:ffData").map(|f| f.to_xml()).filter(|x| x.len() <= MAX_FORM).unwrap_or_default();
                    self.begin_field(sc, props.clone(), String::new(), on_off_attr(k, "w:fldLock"), on_off_attr(k, "w:dirty"), form)
                }
                Some("separate") => self.separate_field(sc, pb),
                Some("end") => self.end_field(sc, pb),
                _ => {}
            },
            "w:drawing" => {
                if let Some(o) = self.read_drawing(sc, k, rels) {
                    let link = self.drawing_link(k, rels);
                    self.emit_linked_obj(sc, pb, o, props, link);
                }
            }
            "w:pict" => {
                if let Some((o, link)) = self.read_signature_line(sc, k, rels) {
                    self.emit_linked_obj(sc, pb, o, props, link);
                } else {
                    for (o, target) in self.read_vml_all(sc, k, rels) {
                        let link = target.and_then(|target| self.keep_drawing_link(target));
                        self.emit_linked_obj(sc, pb, o, props, link);
                    }
                }
            }
            "w:object" => {
                if let Some((o, link)) = self.read_object(sc, k, rels) {
                    self.emit_linked_obj(sc, pb, o, props, link);
                }
            }
            "w:contentPart" => {
                if let Some(o) = self.read_ink_content_part(k, rels) {
                    self.emit_obj(sc, pb, o, props);
                }
            }
            "w:footnoteReference" | "w:endnoteReference" => {
                let foot = k.local() == "footnoteReference";
                let fid = k.attr("w:id").and_then(int).unwrap_or(i64::MIN);
                let map = if foot { &self.footnotes } else { &self.endnotes };
                if let Some(id) = map.get(&fid).copied() {
                    let kind = if foot { NoteKind::Footnote } else { NoteKind::Endnote };
                    let custom = on_off_attr(k, "w:customMarkFollows").then(String::new);
                    *note = Some((kind, id, custom));
                }
            }
            // The note's own number at the start of its text: a reference to the note being read.
            "w:footnoteRef" | "w:endnoteRef" => {
                let kind = if k.local() == "footnoteRef" { NoteKind::Footnote } else { NoteKind::Endnote };
                if let Some((nk, id)) = self.current_note
                    && nk == kind
                {
                    *note = Some((kind, id, None));
                }
            }
            // The lines of a note separator (only there).
            "w:separator" | "w:continuationSeparator" if self.in_note_sep => {
                self.emit_obj(sc, pb, InlineObject::note_separator(k.name == "w:continuationSeparator"), props);
            }
            "w:commentReference" => {
                if let Some(cid) = k.attr("w:id").and_then(|i| self.comment_id(i))
                    && !self.comments_ended.contains(&cid)
                {
                    self.comments_ended.insert(cid);
                    self.emit_marker(sc, pb, InlineObject::CommentEnd { id: cid }, props);
                }
            }
            "w:pgNum" => self.emit_obj(
                sc,
                pb,
                InlineObject::Field { instr: "PAGE".into(), result: String::new(), locked: false, dirty: false, code: false, form: String::new() },
                props,
            ),
            "w:ruby" => self.read_ruby(sc, pb, k, props),
            "mc:AlternateContent" => {
                if let Some((o, link)) = self.read_alternate(sc, k, rels) {
                    self.emit_linked_obj(sc, pb, o, props, link);
                } else if let Some(c) = children_of_choice(k) {
                    for x in c.els() {
                        self.read_run_child(sc, pb, x, (props, rels), note, depth + 1);
                    }
                }
            }
            _ => {}
        }
    }

    /// `w:ruby` (ECMA-376 §17.3.3.25): ruby text (`w:rt`) over base text (`w:rubyBase`), kept as
    /// one [`InlineObject::Ruby`] in the base text's formatting (the first base run's).
    fn read_ruby(&mut self, sc: &mut StoryCtx, pb: &mut PB, k: &El, props: &CharProps) {
        const MAX: usize = 4096;
        // The text of a part's runs and the formatting of its first run.
        let part = |name: &str| -> (String, Option<CharProps>) {
            let mut text = String::new();
            let mut first = None;
            for r in k.child(name).map(|e| e.children("w:r").collect::<Vec<_>>()).unwrap_or_default() {
                if first.is_none() {
                    first = Some(r.child("w:rPr").map(|p| self.pc.rpr(p)).unwrap_or_default());
                }
                for t in r.els().filter(|t| matches!(t.name.as_str(), "w:t" | "w:delText")) {
                    if text.len() < MAX {
                        text.push_str(&clean_text(&t.text()).replace('\t', " "));
                    }
                }
            }
            (text.chars().take(MAX).collect(), first)
        };
        let (base, base_props) = part("w:rubyBase");
        let (ruby, ruby_props) = part("w:rt");
        let mut bp = base_props.unwrap_or_default();
        (bp.link, bp.link_history, bp.ins, bp.del) = (props.link.clone(), props.link_history, props.ins, props.del);
        if base.is_empty() {
            return;
        }
        if ruby.is_empty() {
            self.emit_text(sc, pb, &base, &bp);
            return;
        }
        let pr = k.child("w:rubyPr");
        let val = |n: &str| pr.and_then(|p| p.child(n)).and_then(|e| e.attr("w:val"));
        let pt = |n: &str| val(n).and_then(|v| measure(v, 2.0)).filter(|v| v.is_finite() && *v >= 0.0);
        let mut rp = ruby_props.unwrap_or_default();
        let base_size = pt("w:hpsBaseText").filter(|v| *v > 0.0).or(bp.size).unwrap_or(0.0).min(1584.0);
        let size = pt("w:hps").filter(|v| *v > 0.0).or(rp.size).unwrap_or(if base_size > 0.0 { base_size / 2.0 } else { 5.0 }).clamp(1.0, 1584.0);
        let raise = pt("w:hpsRaise").unwrap_or_else(|| craft_wordmodel::para::ruby_raise(0.0, base_size.max(size), size)).min(1584.0);
        // The ruby's size is `size`; its run keeps what it sets beyond the base text's formatting
        // (writers repeat the base's).
        (rp.size, rp.size_cs) = (None, None);
        let rp = rp.minus(&bp);
        let obj = InlineObject::Ruby {
            base,
            ruby,
            align: val("w:rubyAlign").and_then(craft_wordmodel::para::RubyAlign::from_ooxml).unwrap_or_default(),
            size,
            raise,
            base_size,
            lang: val("w:lid").map(|l| l.chars().take(32).collect()).unwrap_or_default(),
            props: Box::new(rp),
        };
        self.emit_obj(sc, pb, obj, &bp);
    }

    /// The field whose cached result takes a bookmark, comment, editable range or content
    /// control read now, so it stays among the result's text: the innermost field that buffers
    /// content, while it is in its result. A field still collecting its code (a field nested in
    /// a code is folded into that code, which holds no objects) and a legacy form field take
    /// none: a marker read inside one goes before that field, where the field itself will go.
    /// That is the result around it or, with none (`None`), the paragraph, so the two ends of a
    /// range stay in order.
    fn marker_field(fields: &[FieldState]) -> Option<usize> {
        let closed = |f: &FieldState| !f.form.is_empty() || (!f.spilled && !f.range && f.phase == Phase::Instr);
        let around = fields.iter().position(closed).unwrap_or(fields.len());
        let i = fields.iter().take(around).rposition(|f| !f.range)?;
        fields.get(i).is_some_and(|f| !f.spilled).then_some(i)
    }

    pub(super) fn emit_marker(&mut self, sc: &mut StoryCtx, pb: &mut PB, o: InlineObject, props: &CharProps) {
        Self::hold_marker(&mut sc.fields, pb, o, props);
    }

    /// Put a marker into the result that takes it, of one of `fields`, or into the paragraph.
    fn hold_marker(fields: &mut [FieldState], pb: &mut PB, o: InlineObject, props: &CharProps) {
        let i = Self::marker_field(fields).unwrap_or(fields.len());
        let (around, [f, ..]) = fields.split_at_mut(i) else { return pb.push_obj(o, props) };
        if f.markers == MAX_RESULT {
            // Too many to hold back. A lost marker would leave its partner alone, so those held
            // go before the field, in order.
            f.markers = 0;
            for (item, p) in f.buf.extract_if(.., |(it, _)| is_result_marker(it)) {
                if let Item::Obj(o) = item {
                    Self::hold_marker(around, pb, *o, &p);
                }
            }
        }
        f.markers += 1;
        f.buf.push((Item::Obj(Box::new(o)), props.clone()));
    }

    pub(super) fn emit_text(&mut self, sc: &mut StoryCtx, pb: &mut PB, s: &str, props: &CharProps) {
        match sink(sc) {
            Some(f) => {
                if f.phase == Phase::Result && f.buf.len() < MAX_RESULT + f.markers {
                    f.buf.push((Item::Text(s.to_string()), props.clone()));
                }
            }
            _ => pb.push_text(s, props),
        }
    }

    /// [`Self::emit_obj`] for a drawing that carries its own `link`: a link around the run wins.
    fn emit_linked_obj(&mut self, sc: &mut StoryCtx, pb: &mut PB, o: InlineObject, props: &CharProps, link: Option<String>) {
        match link.filter(|_| props.link.is_none()) {
            Some(link) => {
                let link_tooltip = if props.link.as_deref() == Some(link.as_str()) { props.link_tooltip.clone() } else { None };
                self.emit_obj(sc, pb, o, &CharProps { link: Some(link), link_tooltip, ..props.clone() });
            }
            None => self.emit_obj(sc, pb, o, props),
        }
    }

    /// Read an `m:oMath` element and emit its [`InlineObject::Equation`].
    fn emit_omath(&mut self, sc: &mut StoryCtx, pb: &mut PB, m: &El, jc: MathJc, display: bool, props: &CharProps) {
        let mut math = crate::read::math::read_omath(m, jc);
        let mut props = props.clone();
        if let Some(color) = crate::read::math::lift_color(&mut math) {
            props.color = Some(TextColor::Rgb(color));
        }
        let linear = craft_wordmodel::math::to_linear(&math.nodes);
        self.emit_obj(sc, pb, InlineObject::Equation { linear, display, math }, &props);
    }

    pub(super) fn emit_obj(&mut self, sc: &mut StoryCtx, pb: &mut PB, o: InlineObject, props: &CharProps) {
        match sink(sc) {
            Some(f) => {
                if f.phase == Phase::Result && f.buf.len() < MAX_RESULT + f.markers {
                    f.buf.push((Item::Obj(Box::new(o)), props.clone()));
                }
            }
            _ => pb.push_obj(o, props),
        }
    }
}
