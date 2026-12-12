//! The fonts a document embeds in the file it is saved as (ECMA-376 Part 1 §17.8).
//!
//! Word writes the fonts a document uses into the package (`word/fonts/fontN.odttf`, each
//! obfuscated with the key the font table gives), so the text looks the same on a computer that
//! doesn't have them. This module writes them: the files become parts of the package, and the
//! document's font table lists them (`w:embedRegular`…, with the key in `w:fontKey`).
//!
//! The document keeps the font table it brought, with its own entries and fonts; a document
//! without one gets a table naming the fonts it uses.

use std::sync::Arc;

use craft_wordmodel::Document;

use crate::package::{EMBEDDED_PARTS, EmbeddedManifest, EmbeddedPart, FONT_TABLE_PART, Rel, font_table_key, rt};
use crate::write::font_table::{font_element, font_table_root};
use crate::xml::{self, El, Node, part_xml};

/// Most fonts one document embeds.
pub const MAX_EMBEDDED_FONTS: usize = 64;
/// Most bytes of font files one document embeds.
pub const MAX_EMBEDDED_BYTES: u64 = 64 * 1024 * 1024;
/// Most bytes in one embedded font file.
pub const MAX_FONT_FILE_BYTES: usize = 16 * 1024 * 1024;

/// The content type of an obfuscated font file (ECMA-376 Part 1 §15.2.13).
const OBFUSCATED_FONT: &str = "application/vnd.openxmlformats-officedocument.obfuscatedFont";
/// The content type of a font table (§15.2.13).
const FONT_TABLE: &str = "application/vnd.openxmlformats-officedocument.wordprocessingml.fontTable+xml";

/// The faces of a font a document can embed (§17.8.3: `w:embedRegular`, `w:embedBold`,
/// `w:embedItalic` and `w:embedBoldItalic`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FontFace {
    Regular,
    Bold,
    Italic,
    BoldItalic,
}

impl FontFace {
    /// The font table's element for this face.
    pub fn element(self) -> &'static str {
        match self {
            FontFace::Regular => "w:embedRegular",
            FontFace::Bold => "w:embedBold",
            FontFace::Italic => "w:embedItalic",
            FontFace::BoldItalic => "w:embedBoldItalic",
        }
    }
}

/// A font to embed: the name the document asks for, and the file of each of its faces.
#[derive(Clone, Debug, Default)]
pub struct FontToEmbed {
    /// The font's name, as the document asks for it (the font table names the font this way).
    pub name: String,
    /// The files of the font's faces.
    pub faces: Vec<(FontFace, Vec<u8>)>,
}

/// Write `files` into `doc`: the fonts' files as obfuscated parts, listed in the document's
/// font table. The fonts whose licence forbids embedding, and the fonts the caller leaves out,
/// are not written: the caller decides which files to offer. Returns how many fonts were written.
pub fn embed_fonts(doc: &mut Document, files: &[FontToEmbed]) -> usize {
    if files.is_empty() {
        return 0;
    }
    let mut manifest = doc.passthrough.get(EMBEDDED_PARTS).map(|m| EmbeddedManifest::parse(m)).unwrap_or_default();
    // The font table: the one the file brought, else one naming the fonts the document uses.
    let table_key = font_table_key(&doc.passthrough).map(str::to_string).unwrap_or_else(|| FONT_TABLE_PART.to_string());
    let mut root = match doc.passthrough.get(&table_key).and_then(|b| xml::parse(b).ok()) {
        Some(root) => root,
        None => match font_table_root(doc) {
            Some(root) => root,
            None => return 0,
        },
    };
    // The relationship ids the table's own relationships use, so ours don't repeat one.
    let mut next_rel: u32 = manifest
        .parts
        .get(&table_key)
        .map(|p| p.rels.iter().filter_map(|r| r.id.strip_prefix("rId").and_then(|n| n.parse::<u32>().ok())).max().unwrap_or(0))
        .unwrap_or(0)
        + 1;
    // The font files the package already holds, so ours don't take their names.
    let mut next_font = doc
        .passthrough
        .keys()
        .filter_map(|k| k.rsplit('/').next().and_then(|f| f.strip_prefix("font")?.strip_suffix(".odttf")?.parse::<u32>().ok()))
        .max()
        .unwrap_or(0)
        + 1;
    let mut budget = MAX_EMBEDDED_BYTES;
    let mut written = 0usize;
    for file in files.iter().take(MAX_EMBEDDED_FONTS) {
        let name = file.name.trim();
        if name.is_empty() {
            continue;
        }
        let mut embeds: Vec<El> = Vec::new();
        for (face, bytes) in &file.faces {
            if bytes.is_empty() || bytes.len() > MAX_FONT_FILE_BYTES {
                continue;
            }
            let len = bytes.len() as u64;
            if budget < len {
                log::warn!("docx: the embedded fonts are past the {MAX_EMBEDDED_BYTES} byte budget; the rest are not written");
                break;
            }
            budget -= len;
            let Some(key) = fresh_key() else {
                log::warn!("docx: no obfuscation key for the font {name}; it is not embedded");
                break;
            };
            let part = format!("word/fonts/font{next_font}.odttf");
            next_font += 1;
            doc.passthrough.insert(part.clone(), Arc::new(obfuscate(bytes, &key)));
            manifest.parts.insert(part.clone(), EmbeddedPart { content_type: OBFUSCATED_FONT.to_string(), rels: Vec::new() });
            let id = format!("rId{next_rel}");
            next_rel += 1;
            let entry =
                manifest.parts.entry(table_key.clone()).or_insert_with(|| EmbeddedPart { content_type: FONT_TABLE.to_string(), rels: Vec::new() });
            entry.rels.push(Rel { id: id.clone(), kind: rt::FONT.to_string(), target: part.clone(), external: false });
            embeds.push(El {
                name: face.element().to_string(),
                attrs: vec![("r:id".to_string(), id), ("w:fontKey".to_string(), key)],
                kids: Vec::new(),
            });
        }
        if embeds.is_empty() {
            continue;
        }
        // The font's entry in the table: the one the table has, or a new one.
        let entry = root.kids.iter_mut().find_map(|k| match k {
            Node::El(e) if e.name == "w:font" && e.attr("w:name") == Some(name) => Some(e),
            _ => None,
        });
        match entry {
            Some(el) => {
                // The face we write replaces the one the table has for it (a font table names each
                // face once).
                el.kids.retain(|k| !matches!(k, Node::El(e) if embeds.iter().any(|n| n.name == e.name)));
                el.kids.extend(embeds.into_iter().map(Node::El));
            }
            None => {
                let mut el = font_element(doc, name);
                el.kids.extend(embeds.into_iter().map(Node::El));
                root.kids.push(Node::El(el));
            }
        }
        written += 1;
    }
    if written == 0 {
        return 0;
    }
    manifest.parts.entry(table_key.clone()).or_insert_with(|| EmbeddedPart { content_type: FONT_TABLE.to_string(), rels: Vec::new() });
    doc.passthrough.insert(table_key.clone(), Arc::new(part_xml(&root).into_bytes()));
    doc.passthrough.insert(EMBEDDED_PARTS.into(), Arc::new(manifest.to_bytes()));
    written
}

/// A fresh obfuscation key: a GUID, as `w:fontKey` holds it.
fn fresh_key() -> Option<String> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).ok()?;
    let hex: Vec<String> = bytes.iter().map(|b| format!("{b:02X}")).collect();
    Some(format!("{{{}-{}-{}-{}-{}}}", hex[0..4].concat(), hex[4..6].concat(), hex[6..8].concat(), hex[8..10].concat(), hex[10..16].concat()))
}

/// The font file as the package holds it: its first 32 bytes obfuscated with the key (ECMA-376
/// Part 1 §17.8.1).
fn obfuscate(bytes: &[u8], key: &str) -> Vec<u8> {
    let key = crate::fonts::font_key(key).unwrap_or([0; 16]);
    let mut out = bytes.to_vec();
    for (i, b) in out.iter_mut().take(32).enumerate() {
        *b ^= key.get(i % 16).copied().unwrap_or(0);
    }
    out
}
