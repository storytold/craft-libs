//! A phonetic guide (§6.4) is one object over the whole displayed base, even when
//! the base contains hidden text (§7.7.4). Keep the source in a locked range field
//! around that object. Formatting runs are not a reliable way to delimit a guide.

use super::{Inline, fields, writer::Writer};
use craft_xml::{El, Node};

const PREFIX: &str = "ODFRUBY ";

/// A field code holds the base's character data and visibility fields in order.
/// Use XML for the code so that neither conditions nor values need a delimiter.
pub(super) fn field(inlines: &[Inline]) -> Option<(String, String)> {
    let mut source = El::new("base");
    let mut items = inlines.iter();
    while let Some(i) = items.next() {
        match i {
            Inline::Text(t, _) => source.push(t.clone()),
            Inline::FieldStart(instr) => {
                let (Some(Inline::Text(t, fmt)), Some(Inline::FieldEnd)) = (items.next(), items.next()) else { return None };
                let mut field = El::new("field").with_attr("code", instr).with_text(t.clone());
                if fmt.extra.as_ref().is_some_and(|x| x.hidden == Some(true)) {
                    field.set_attr("hidden", true);
                }
                source.push(field);
            }
            Inline::Field { instr, result, .. } => source.push(El::new("field").with_attr("code", instr).with_text(result.clone())),
            _ => return None,
        }
    }
    let (base, hidden) = displayed(&source)?;
    Some((format!("{PREFIX}{hidden} {}", source.to_xml()), base))
}

/// If nothing is visible, hide the guide with the base, rather than showing the
/// reading on its own. A paragraph marker has no displayed result.
fn displayed(source: &El) -> Option<(String, bool)> {
    let mut base = String::new();
    for item in &source.children {
        match item {
            Node::Text(t) => base.push_str(t),
            Node::El(e) if e.name == "field" => {
                if let ("hidden-text", false, _) = fields::hidden_field(e.attr("code")?)?
                    && !e.has_attr("hidden")
                {
                    base.push_str(&e.text());
                }
            }
            _ => return None,
        }
    }
    let hidden = base.is_empty();
    if hidden {
        base = source.deep_text();
    }
    (!base.is_empty()).then_some((base, hidden))
}

fn source(instr: &str) -> Option<El> {
    let (_, xml) = instr.strip_prefix(PREFIX)?.split_once(' ')?;
    let root = craft_xml::Options::default().strict().parse(xml.as_bytes()).ok()?;
    (root.name == "base").then_some(root)
}

pub(super) fn paragraph_state(instr: &str) -> Option<bool> {
    let root = source(instr)?;
    let mut markers = root.children("field").filter_map(|e| {
        let ("hidden-paragraph", hidden, _) = fields::hidden_field(e.attr("code")?)? else { return None };
        Some(hidden)
    });
    Some(markers.next()? && markers.all(|hidden| hidden))
}

pub(super) fn show_paragraph(instr: &mut String) {
    let Some(mut root) = source(instr) else { return };
    for field in root.elements_mut() {
        if let Some((_, code)) = field.attrs.iter_mut().find(|(name, _)| name == "code") {
            fields::show_paragraph(code);
        }
    }
    if let Some((_, hidden)) = displayed(&root) {
        *instr = format!("{PREFIX}{hidden} {}", root.to_xml());
    }
}

/// Only a guide with the original base can still use the fields in the code.
/// Rebuild each element, never copying markup from a field instruction.
pub(super) fn element(writer: &mut Writer, instr: &str, base: &str) -> Option<(String, bool)> {
    let root = source(instr)?;
    let (shown, hidden) = displayed(&root)?;
    if shown != base {
        return None;
    }
    let mut xml = String::new();
    for item in &root.children {
        match item {
            Node::Text(t) => xml.push_str(&craft_xml::esc(t)),
            Node::El(e) => {
                let field = fields::element(e.attr("code")?, &e.text(), None)?;
                if e.has_attr("hidden")
                    && let Some(style) = writer.hidden_style()
                {
                    xml.push_str(&format!(r#"<text:span text:style-name="{style}">{field}</text:span>"#));
                } else {
                    xml.push_str(&field);
                }
            }
            _ => return None,
        }
    }
    Some((xml, hidden))
}
