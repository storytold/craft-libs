use super::toc::is_toc;
use super::{CharProps, W, Writer, rpr};
use craft_wordmodel::para::FieldPayload;

pub(super) struct FieldData<'a> {
    pub instr: &'a str,
    pub result: &'a str,
    pub locked: bool,
    pub dirty: bool,
    pub form: &'a str,
    pub payload: Option<&'a FieldPayload>,
}

impl Writer<'_> {
    pub(super) fn field(&mut self, w: &mut W, field: FieldData<'_>, props: &CharProps) {
        let FieldData { instr, result, locked, dirty, form, .. } = field;
        if self.toc_hold_end && is_toc(instr) {
            // A TOC heading's field opens in the first entry and closes after the last (see `toc_span`).
            self.toc_hold_end = false;
            self.toc_field = Some((instr.to_string(), locked, dirty, form.to_string(), props.clone()));
            return;
        }
        if let Some(e) = craft_wordmodel::eq::Enclosure::parse(instr) {
            self.rev_open(w, props);
            self.enclosure(w, &e, locked, props);
            self.rev_close(w, props);
            return;
        }
        let del = self.is_del(props);
        self.rev_open(w, props);
        self.field_start(w, field, props);
        if !result.is_empty() {
            w.open("w:r", &[]);
            self.rpr(w, props);
            let mut buf = String::new();
            let flush = |w: &mut W, buf: &mut String| {
                if !buf.is_empty() {
                    w.leaf(if del { "w:delText" } else { "w:t" }, &[("xml:space", "preserve")], buf);
                    buf.clear();
                }
            };
            for c in result.chars() {
                match c {
                    '\t' => {
                        flush(w, &mut buf);
                        w.empty("w:tab", &[]);
                    }
                    '\n' | '\r' => {
                        flush(w, &mut buf);
                        w.empty("w:br", &[]);
                    }
                    c if (c as u32) < 0x20 || c == craft_wordmodel::para::OBJ => {}
                    c => buf.push(c),
                }
            }
            flush(w, &mut buf);
            w.close("w:r");
        }
        field_run(w, props, &|w| w.empty("w:fldChar", &[("w:fldCharType", "end")]));
        self.rev_close(w, props);
    }

    /// Enclosed characters as Word stores them: an `eq \o\ac(○,字)` field with no result, whose
    /// code is split so the symbol and the text get their own sizes: "shrink text" makes the text
    /// smaller (raised to sit in the middle), "enlarge symbol" makes the symbol bigger (lowered).
    fn enclosure(&mut self, w: &mut W, e: &craft_wordmodel::eq::Enclosure, locked: bool, props: &CharProps) {
        use craft_wordmodel::eq::EncloseStyle;
        let del = self.is_del(props);
        let tag = if del { "w:delInstrText" } else { "w:instrText" };
        let base = props.size.unwrap_or_else(|| self.doc.styles.resolve_char(None, props).size).clamp(1.0, 1638.0);
        let half = |pt: f32| (pt * 2.0).round() / 2.0;
        let (mut sym, mut txt) = (props.clone(), props.clone());
        match e.style {
            EncloseStyle::Shrink => {
                txt.size = Some(half(base * 0.7).max(1.0));
                txt.position = Some(half(base * 0.1));
            }
            EncloseStyle::Enlarge => {
                sym.size = Some(half(base * 1.5));
                sym.position = Some(-half(base * 0.2));
            }
        }
        let run = |w: &mut W, p: &CharProps, f: &dyn Fn(&mut W)| {
            w.open("w:r", &[]);
            rpr(w, p);
            f(w);
            w.close("w:r");
        };
        w.open("w:r", &[]);
        self.rpr(w, props);
        if locked {
            w.empty("w:fldChar", &[("w:fldCharType", "begin"), ("w:fldLock", "1")]);
        } else {
            w.empty("w:fldChar", &[("w:fldCharType", "begin")]);
        }
        w.close("w:r");
        let code = e.word_instr();
        // `eq \o\ac(` + symbol, `,`, the text, `)`.
        let open = code.find('(').map(|i| i + 1).unwrap_or(0);
        let comma = open + e.shape.symbol().len_utf8();
        let (head, rest) = code.split_at(comma.min(code.len()));
        let text = rest.get(1..rest.len().saturating_sub(1)).unwrap_or("");
        run(w, &sym, &|w| w.leaf(tag, &[("xml:space", "preserve")], &format!(" {head}")));
        run(w, props, &|w| w.leaf(tag, &[("xml:space", "preserve")], ","));
        run(w, &txt, &|w| w.leaf(tag, &[("xml:space", "preserve")], text));
        run(w, props, &|w| w.leaf(tag, &[("xml:space", "preserve")], ")"));
        run(w, props, &|w| w.empty("w:fldChar", &[("w:fldCharType", "end")]));
    }

    /// A field's begin, code and separator. Its legacy form data belongs inside the begin.
    pub(super) fn field_start(&mut self, w: &mut W, field: FieldData<'_>, props: &CharProps) {
        let FieldData { instr, result, locked, dirty, form, payload } = field;
        let del = self.is_del(props);
        w.open("w:r", &[]);
        // A compact field with visible text writes the revision there; empty fields and
        // range starts own their revision on the begin run.
        if result.is_empty() {
            self.rpr(w, props);
        } else {
            rpr(w, props);
        }
        let mut attrs: Vec<(&str, &str)> = vec![("w:fldCharType", "begin")];
        if locked {
            attrs.push(("w:fldLock", "1"));
        }
        if dirty {
            attrs.push(("w:dirty", "true"));
        }
        // A begin holds form data or field data, never both (`CT_FldChar` is a choice).
        if form.is_empty() {
            field_begin(w, &attrs, payload.map_or("", |p| &p.data));
        } else {
            w.open("w:fldChar", &attrs);
            w.raw(form);
            w.close("w:fldChar");
        }
        w.close("w:r");
        field_code(w, props, del, instr);
        // Each data field goes in its own tracked change. The caller has the field's open, and closes it.
        let mut open = props.clone();
        for nested in payload.iter().flat_map(|p| &p.nested) {
            self.switch_change(w, &mut open, nested.ins, nested.del);
            field_run(w, &open, &|w| field_begin(w, &[("w:fldCharType", "begin")], &nested.data));
            field_code(w, &open, self.is_del(&open), &nested.instr);
            field_run(w, &open, &|w| w.empty("w:fldChar", &[("w:fldCharType", "end")]));
        }
        self.switch_change(w, &mut open, props.ins, props.del);
        field_run(w, props, &|w| w.empty("w:fldChar", &[("w:fldCharType", "separate")]));
    }

    /// Closes the tracked change `open` is in and opens that of `ins` and `del`, unless they are the same.
    fn switch_change(&mut self, w: &mut W, open: &mut CharProps, ins: Option<u32>, del: Option<u32>) {
        if (open.ins, open.del) != (ins, del) {
            self.rev_close(w, open);
            (open.ins, open.del) = (ins, del);
            self.rev_open(w, open);
        }
    }
}

/// The run holding a field's code.
fn field_code(w: &mut W, props: &CharProps, del: bool, instr: &str) {
    let instr_text = format!(" {} ", instr.trim());
    field_run(w, props, &|w| w.leaf(if del { "w:delInstrText" } else { "w:instrText" }, &[("xml:space", "preserve")], &instr_text));
}

/// A begin marker with its `w:fldData`, if any.
fn field_begin(w: &mut W, attrs: &[(&str, &str)], data: &str) {
    if data.is_empty() {
        w.empty("w:fldChar", attrs);
        return;
    }
    w.open("w:fldChar", attrs);
    w.leaf("w:fldData", &[("xml:space", "preserve")], data);
    w.close("w:fldChar");
}

/// One `w:r` with `props`, holding what `f` writes (a field character or code).
pub(super) fn field_run(w: &mut W, props: &CharProps, f: &dyn Fn(&mut W)) {
    w.open("w:r", &[]);
    rpr(w, props);
    f(w);
    w.close("w:r");
}
