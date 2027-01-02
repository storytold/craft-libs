//! ODF hidden text (§7.7.4) holds characters, not spans. On save each run in the
//! field becomes an element, in its own formatting, even after a paragraph split.

use super::{FBlock, Fmt, Inline, Para};
use crate::text::fields::{fmt_mut, hidden_field, hides_para, show_paragraph};
use craft_flow::ObjectVisibility;

/// Bound the extra copies of a long condition when an edit made many runs.
const MAX_REPEATED: usize = 64 << 10;

pub(in crate::text) fn by_element(blocks: &[FBlock]) -> Option<Vec<FBlock>> {
    let mut starts = Vec::new();
    let mut open = Vec::new();
    let mut found = false;
    // An edit can delete one bound. Only matching pairs may take in text.
    for b in blocks {
        let FBlock::Para(p) = b else { continue };
        for i in &p.inlines {
            match i {
                Inline::FieldStart(instr) => {
                    open.push(starts.len());
                    starts.push(false);
                    found |= hidden_field(instr).is_some() || instr.starts_with("ODFRUBY ");
                }
                Inline::FieldEnd => {
                    if let Some(k) = open.pop() {
                        starts[k] = true;
                    }
                }
                Inline::Field { instr, .. } => found |= hidden_field(instr).is_some(),
                _ => {}
            }
        }
    }
    if !found {
        return None;
    }
    let mut matched = starts.into_iter();
    let mut fields = Vec::new();
    let mut out = blocks.to_vec();
    for block in &mut out {
        let FBlock::Para(p) = block else { continue };
        let paragraph = leave_to_markers(p);
        for i in std::mem::take(&mut p.inlines) {
            let written = match (i, fields.last_mut()) {
                (Inline::FieldStart(instr), _) => {
                    let paired = matched.next() == Some(true);
                    if let Some(("hidden-text", hidden, _)) = hidden_field(&instr) {
                        fields.push(paired.then_some(HiddenText { instr, hidden, has_text: false, written: 0 }));
                        continue;
                    }
                    fields.push(None);
                    Inline::FieldStart(instr)
                }
                (Inline::FieldEnd, _) => match fields.pop().flatten() {
                    // An object in place of the last letter leaves an empty field.
                    Some(field) if !field.has_text => Inline::Field { instr: field.instr, result: String::new(), fmt: Fmt::default(), locked: true },
                    Some(_) => continue,
                    None => Inline::FieldEnd,
                },
                (Inline::Text(t, f) | Inline::Ruby { base: t, fmt: f, .. }, Some(Some(field))) => field.run(t, f, paragraph),
                (other, _) => other,
            };
            p.inlines.push(written);
        }
    }
    Some(out)
}

struct HiddenText {
    instr: String,
    hidden: bool,
    has_text: bool,
    written: usize,
}

impl HiddenText {
    fn run(&mut self, t: String, mut fmt: Fmt, paragraph: bool) -> Inline {
        self.has_text = true;
        // Never turn a visible run (typed or shown by hand) back into hidden text.
        // Only emitted fields count. The extra bytes after one more copy are the bytes
        // already written, including the original.
        if (self.hidden && !paragraph && !t.is_empty() && !is_hidden(&fmt)) || self.written > MAX_REPEATED {
            return Inline::Text(t, fmt);
        }
        self.written = self.written.saturating_add(self.instr.len());
        if self.hidden {
            unhide(&mut fmt);
        }
        Inline::Field { instr: self.instr.clone(), result: t, fmt, locked: true }
    }
}

/// Leave the hiding to the markers unless an edit brought something into sight.
/// In that case save the markers as shown and keep the hiding on individual runs.
fn leave_to_markers(p: &mut Para) -> bool {
    if !hides_para(p) {
        return false;
    }
    let all = p.content_hidden();
    if all {
        for v in &mut p.object_visibility {
            if *v == ObjectVisibility::Hidden {
                *v = ObjectVisibility::Visible;
            }
        }
        p.inlines.iter_mut().filter_map(fmt_mut).for_each(unhide);
    } else {
        for i in &mut p.inlines {
            match i {
                Inline::Field { instr, .. } => show_paragraph(instr),
                Inline::FieldStart(instr) => crate::text::ruby::show_paragraph(instr),
                _ => {}
            }
        }
    }
    all
}

fn is_hidden(f: &Fmt) -> bool {
    f.extra.as_ref().is_some_and(|x| x.hidden == Some(true))
}

fn unhide(f: &mut Fmt) {
    if let Some(x) = &mut f.extra
        && !x.hidden_without_field
    {
        x.hidden = None;
    }
}
