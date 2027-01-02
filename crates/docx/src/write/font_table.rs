//! A font table (`word/fontTable.xml`, ECMA-376 Part 1 §17.8) for a document that brings none of
//! its own: one built in code, or read from another format. It names each font the document
//! uses with its generic family and pitch, so a reader without the font draws a like one (a sans
//! for Arial, not its own serif default). A table read from a file is written back as it was
//! instead, unless it isn't well-formed XML ([`super::embed::EmbedWriter::font_table`]), with the
//! fonts it embeds.

use craft_wordmodel::Document;
use craft_wordmodel::font_kind::GenericFamily;
use craft_wordmodel::symbol_fonts::is_symbol_font;

use crate::fonts::used_fonts;
use crate::xml::{El, Node, part_xml};

/// The font table for `doc`: one `w:font` element per font the document names.
pub(crate) fn font_table_root(doc: &Document) -> Option<El> {
    let fonts = used_fonts(doc);
    if fonts.is_empty() {
        return None;
    }
    let mut root = El { name: "w:fonts".into(), attrs: Vec::new(), kids: Vec::new() };
    for name in fonts {
        root.kids.push(Node::El(font_element(doc, &name)));
    }
    Some(root)
}

/// The font table for `doc`, as the part's bytes.
pub(super) fn font_table_xml(doc: &Document) -> Option<Vec<u8>> {
    font_table_root(doc).map(|root| part_xml(&root).into_bytes())
}

/// The `w:font` element for a font: its name, and the family and pitch a reader without the
/// font needs to draw a like one.
pub(crate) fn font_element(doc: &Document, name: &str) -> El {
    let mut el = El { name: "w:font".into(), attrs: vec![("w:name".into(), name.to_string())], kids: Vec::new() };
    if is_symbol_font(name) {
        // Symbol, Wingdings…: the symbol character set, so a reader maps their codes as the
        // font's own and doesn't substitute a text face.
        el.kids.push(Node::El(val("w:charset", "02")));
        el.kids.push(Node::El(val("w:family", "auto")));
        el.kids.push(Node::El(val("w:pitch", "variable")));
    } else {
        // A family the file's own table named roman stays roman (Word draws it in a serif).
        let family =
            if doc.settings.roman_fonts.iter().any(|r| r.eq_ignore_ascii_case(name)) { GenericFamily::Roman } else { GenericFamily::of(name) };
        el.kids.push(Node::El(val("w:family", family.name())));
        el.kids.push(Node::El(val("w:pitch", if family.fixed_pitch() { "fixed" } else { "variable" })));
    }
    el
}

/// An empty element with a `w:val` attribute.
fn val(name: &str, value: &str) -> El {
    El { name: name.into(), attrs: vec![("w:val".into(), value.into())], kids: Vec::new() }
}
