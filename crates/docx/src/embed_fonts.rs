//! The fonts a document embeds in the file it is saved as (ECMA-376 Part 1 §17.8).
//!
//! Word writes the fonts a document uses into the package (`word/fonts/fontN.odttf`, each
//! obfuscated with the key the font table gives), so the text looks the same on a computer that
//! doesn't have them. This module writes them: the files become parts of the package, and the
//! document's font table lists them (`w:embedRegular`…, with the key in `w:fontKey`).
//!
//! The font table a file brought is edited in place, so its own entries, its namespaces and the
//! markup the writer doesn't model stay as they are; a document without one gets a table naming
//! the fonts it uses.
//!
//! The fonts whose licence forbids embedding, and the common system fonts, are the caller's
//! choice: it offers the files it wants embedded.

use std::collections::BTreeMap;
use std::sync::Arc;

use craft_wordmodel::Document;

use crate::children::{Child, element_children, first_element, namespaced_children};
use crate::package::{EMBEDDED_PARTS, EmbeddedManifest, EmbeddedPart, FONT_TABLE_PART, Rel, font_table_key, rt};
use crate::write::font_table::font_table_root;
use crate::xml::{self, El, part_xml};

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
/// The WordprocessingML namespace, transitional and strict.
const W_NS: [&str; 2] = ["http://schemas.openxmlformats.org/wordprocessingml/2006/main", "http://purl.oclc.org/ooxml/wordprocessingml/main"];
/// The relationships namespace, transitional and strict.
const R_NS: [&str; 2] =
    ["http://schemas.openxmlformats.org/officeDocument/2006/relationships", "http://purl.oclc.org/ooxml/officeDocument/relationships"];

/// The faces of a font a document can embed (§17.8.3: `w:embedRegular`, `w:embedBold`,
/// `w:embedItalic` and `w:embedBoldItalic`), in CT_Font's order.
const FACES: [(FontFace, &str); 4] = [
    (FontFace::Regular, "embedRegular"),
    (FontFace::Bold, "embedBold"),
    (FontFace::Italic, "embedItalic"),
    (FontFace::BoldItalic, "embedBoldItalic"),
];

/// The faces of a font, as the font table names them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FontFace {
    Regular,
    Bold,
    Italic,
    BoldItalic,
}

/// A font to embed: the name the document asks for, and the file of each of its faces.
#[derive(Clone, Debug, Default)]
pub struct FontToEmbed {
    /// The font's name, as the document asks for it (the font table names the font this way).
    pub name: String,
    /// The files of the font's faces.
    pub faces: Vec<(FontFace, Vec<u8>)>,
}

fn grouped_requests(files: &[FontToEmbed]) -> BTreeMap<String, Vec<(FontFace, &[u8])>> {
    let mut grouped = BTreeMap::new();
    for file in files {
        let name = file.name.trim();
        if name.is_empty() {
            continue;
        }
        let faces = grouped.entry(name.to_string()).or_insert_with(Vec::new);
        for (face, bytes) in &file.faces {
            if !bytes.is_empty() && bytes.len() <= MAX_FONT_FILE_BYTES && !faces.iter().any(|(seen, _)| seen == face) {
                faces.push((*face, bytes.as_slice()));
            }
        }
    }
    grouped
}

/// An edit to the font table: a range to cut out, to replace, or a place to put text.
enum Edit {
    Cut(usize, usize),
    Insert(usize, String),
    Replace(usize, usize, String),
}

/// The font table as it will be written, with what editing it needs to know.
struct Table {
    text: String,
    /// The end of the root's content and its direct children, with canonical names and
    /// attributes.
    close: usize,
    kids: Vec<Child>,
    /// The namespace-aware tree, for resolving an entry's own children.
    canonical: El,
    prefixes: Prefixes,
}

/// One face element an entry already has.
struct OldFace {
    face: FontFace,
    child: Child,
}

/// The faces a group of requests may write: the ones that fit the table's face count and the
/// package's limits. A face that replaces one the table has takes its place; the relationship it
/// replaces goes, so it fits whatever the table had room for.
fn admit_faces<'a>(
    candidates: &[(FontFace, &'a [u8])],
    old_faces: &[OldFace],
    existing_faces: usize,
    manifest: &EmbeddedManifest,
    table_key: &str,
    references: &BTreeMap<&str, usize>,
) -> Vec<(FontFace, &'a [u8])> {
    // The relationships the replacements free: one only when every reference to it is a face
    // this call replaces.
    let mut replaced_by_id: BTreeMap<String, usize> = BTreeMap::new();
    for (face, _) in candidates {
        if let Some(old) = old_face(old_faces, *face)
            && let Some(id) = old.child.attr("r:id")
        {
            *replaced_by_id.entry(id.to_string()).or_default() += 1;
        }
    }
    let mut committed_rels = manifest.parts.get(table_key).map_or(0, |p| p.rels.len());
    let mut committed_parts = manifest.parts.values().filter(|p| p.content_type == OBFUSCATED_FONT).count();
    let mut additions = 0usize;
    let mut admitted: Vec<(FontFace, &'a [u8])> = Vec::new();
    let mut admitted_by_id: BTreeMap<String, usize> = BTreeMap::new();
    // The replacements first: they take the place of a face that is there, and the relationship
    // they replace goes.
    let mut ordered: Vec<(FontFace, &'a [u8])> = Vec::new();
    ordered.extend(candidates.iter().copied().filter(|(face, _)| old_face(old_faces, *face).is_some()));
    ordered.extend(candidates.iter().copied().filter(|(face, _)| old_face(old_faces, *face).is_none()));
    for (face, bytes) in ordered {
        let old_id = old_face(old_faces, face).and_then(|old| old.child.attr("r:id")).map(str::to_string);
        // The relationship goes when this face is the last one that names it.
        let completes = old_id.as_ref().is_some_and(|id| {
            references.get(id.as_str()).copied().unwrap_or(0) == replaced_by_id.get(id).copied().unwrap_or(0)
                && admitted_by_id.get(id).copied().unwrap_or(0) + 1 == replaced_by_id.get(id).copied().unwrap_or(0)
        });
        let mut new_rels = committed_rels + 1;
        let mut new_parts = committed_parts + 1;
        if completes {
            new_rels -= 1;
            // The part the relationship names goes too, when nothing else points at it.
            let target = old_id
                .as_ref()
                .and_then(|id| manifest.parts.get(table_key).and_then(|p| p.rels.iter().find(|r| &r.id == id)).map(|r| r.target.clone()));
            let shared = target
                .as_ref()
                .is_some_and(|target| manifest.parts.values().any(|p| p.rels.iter().any(|r| r.target == *target && Some(&r.id) != old_id.as_ref())));
            if !shared {
                new_parts -= 1;
            }
        }
        let addition = old_face(old_faces, face).is_none();
        if addition && existing_faces + additions + 1 > MAX_EMBEDDED_FONTS {
            continue;
        }
        if new_rels > crate::package::MAX_EMBEDDED_RELS || new_parts > crate::package::MAX_EMBEDDED_PARTS {
            continue;
        }
        committed_rels = new_rels;
        committed_parts = new_parts;
        if addition {
            additions += 1;
        }
        if let Some(id) = old_id {
            *admitted_by_id.entry(id).or_default() += 1;
        }
        admitted.push((face, bytes));
    }
    admitted
}

/// The face an entry has for this kind of face, if it has one.
fn old_face(old: &[OldFace], face: FontFace) -> Option<&OldFace> {
    old.iter().find(|old| old.face == face)
}

/// Write `files` into `doc`: the fonts' files as obfuscated parts, listed in the document's
/// font table. Returns how many fonts were written.
pub fn embed_fonts(doc: &mut Document, files: &[FontToEmbed]) -> usize {
    if files.is_empty() {
        return 0;
    }
    let mut manifest = doc.passthrough.get(EMBEDDED_PARTS).map(|m| EmbeddedManifest::parse(m)).unwrap_or_default();
    let table_key = font_table_key(&doc.passthrough).map(str::to_string).unwrap_or_else(|| FONT_TABLE_PART.to_string());
    // The font table as it will be written: the file's own (edited below) or one we build.
    let table = match doc.passthrough.get(&table_key) {
        Some(bytes) => match std::str::from_utf8(bytes) {
            Ok(text) => text.to_string(),
            Err(_) => {
                log::warn!("docx: the font table is not text; no font is embedded");
                return 0;
            }
        },
        None => match font_table_root(doc) {
            Some(root) => part_xml(&root),
            None => return 0,
        },
    };
    let Some(mut table) = Table::prepare(table) else {
        log::warn!("docx: the font table cannot be edited safely; no font is embedded");
        return 0;
    };
    let mut edits: Vec<Edit> = Vec::new();
    let grouped = grouped_requests(files);
    let mut existing_faces =
        table.canonical.els().flat_map(|font| font.els()).filter(|face| FACES.iter().any(|(_, local)| face.name == format!("w:{local}"))).count();
    let mut committed_old_ids = BTreeMap::<String, usize>::new();
    let mut affected_ids = std::collections::BTreeSet::<String>::new();
    let mut budget = MAX_EMBEDDED_BYTES;
    let mut written = 0usize;
    for (name, requested) in grouped {
        if requested.is_empty() {
            continue;
        }
        // Find the entry before allocating anything, so a table we cannot edit is left alone.
        let Some(entry) = table.entry(&name) else { continue };
        let entry_close = entry.as_ref().map_or(table.close, |(entry, _)| entry.close_start);
        // Resolve and reserve the root insertion point before committing any part or relation.
        if entry_close > table.text.len() {
            continue;
        }
        // The faces the entry already has, by face.
        let old_faces: &[OldFace] = entry.as_ref().map_or(&[], |(_, old)| old.as_slice());
        // The faces in CT_Font's order, whatever order they were given in.
        let mut candidates: Vec<(FontFace, &[u8])> = requested;
        candidates.sort_by_key(|(face, _)| FACES.iter().position(|(f, _)| f == face).unwrap_or(FACES.len()));
        // The relationships the replacements free: one only when every reference to it is a face
        // this call replaces.
        let mut references = BTreeMap::new();
        count_references(&table.canonical, &mut references);
        let admitted = admit_faces(&candidates, old_faces, existing_faces, &manifest, &table_key, &references);
        if admitted.is_empty() {
            continue;
        }
        let mut new_faces: Vec<(FontFace, String)> = Vec::new();
        for (face, bytes) in &admitted {
            let len = bytes.len() as u64;
            if budget < len {
                log::warn!("docx: the embedded fonts are past the {MAX_EMBEDDED_BYTES} byte budget; the rest are not written");
                break;
            }
            let Some(key) = fresh_key() else {
                log::warn!("docx: no obfuscation key for the font {name}; it is not embedded");
                break;
            };
            let part = font_part(doc);
            let id = rel_id(&manifest, &table_key, &table.canonical);
            doc.passthrough.insert(part.clone(), Arc::new(obfuscate(bytes, &key)));
            manifest.parts.insert(part.clone(), EmbeddedPart { content_type: OBFUSCATED_FONT.to_string(), rels: Vec::new() });
            manifest
                .parts
                .entry(table_key.clone())
                .or_insert_with(|| EmbeddedPart { content_type: FONT_TABLE.to_string(), rels: Vec::new() })
                .rels
                .push(Rel { id: id.clone(), kind: rt::FONT.to_string(), target: part, external: false });
            new_faces.push((*face, table.prefixes.embed(*face, &id, &key)));
            budget -= len;
        }
        if new_faces.is_empty() {
            continue;
        }
        match &entry {
            Some((entry_child, old)) => {
                for old in old.iter().filter(|old| new_faces.iter().any(|(face, _)| face == &old.face)) {
                    if let Some(id) = old.child.attr("r:id") {
                        *committed_old_ids.entry(id.to_string()).or_default() += 1;
                    }
                }
                edits.extend(table.prefixes.replace(&table.text, entry_child, old, &new_faces));
            }
            None => edits.push(Edit::Insert(entry_close, table.prefixes.font_entry(&name, &new_faces))),
        }
        // The faces the table has now: the ones this call wrote, less the ones it replaced.
        let replaced = new_faces.iter().filter(|(face, _)| old_face(old_faces, *face).is_some()).count();
        existing_faces = existing_faces.saturating_sub(replaced).saturating_add(new_faces.len());
        written += 1;
    }
    if written == 0 {
        return 0;
    }
    // The edits, from the end of the table backwards, so the positions hold. At one position a
    // cut goes before an insertion: the cut's range still names the original bytes.
    edits.sort_by_key(|e| match e {
        Edit::Cut(from, _) => (*from, 1),
        Edit::Insert(at, _) | Edit::Replace(at, _, _) => (*at, 0),
    });
    for edit in edits.into_iter().rev() {
        match edit {
            Edit::Cut(from, to) => table.text.replace_range(from..to, ""),
            Edit::Insert(at, text) => table.text.insert_str(at, &text),
            Edit::Replace(from, to, text) => table.text.replace_range(from..to, &text),
        }
    }
    let final_table = xml::parse_strict_counted(table.text.as_bytes(), xml::MAX_ELEMENTS).ok().map(|v| v.0);
    if let Some(final_table) = final_table {
        let mut remaining = BTreeMap::new();
        count_references(&final_table, &mut remaining);
        for id in committed_old_ids.keys().filter(|id| !remaining.contains_key(id.as_str())) {
            affected_ids.insert(id.clone());
        }
        for id in affected_ids {
            drop_reference(doc, &mut manifest, &table_key, &id);
        }
    }
    manifest.parts.entry(table_key.clone()).or_insert_with(|| EmbeddedPart { content_type: FONT_TABLE.to_string(), rels: Vec::new() });
    doc.passthrough.insert(table_key.clone(), Arc::new(table.text.into_bytes()));
    doc.passthrough.insert(EMBEDDED_PARTS.into(), Arc::new(manifest.to_bytes()));
    written
}

impl Table {
    /// Read the table's namespace scope, add the declarations embedded-font attributes need,
    /// expand an empty root, and index its children without changing any other markup.
    fn prepare(mut text: String) -> Option<Table> {
        let canonical = xml::parse_strict_counted(text.as_bytes(), xml::MAX_ELEMENTS).ok()?.0;
        if canonical.name != "w:fonts" {
            return None;
        }
        let written = xml::parse_as_written_strict(text.as_bytes()).ok()?;
        let (_, open_end, root_name, empty) = first_element(&text)?;
        let declarations: Vec<(String, String)> = written.ns_decls().map(|(prefix, uri)| (prefix.to_string(), uri.to_string())).collect();
        let w_uri = W_NS.iter().find(|uri| declarations.iter().any(|(_, declared)| declared == *uri))?;
        let r_uri = if *w_uri == W_NS[1] { R_NS[1] } else { R_NS[0] };
        let explicit = |uri: &str| {
            declarations.iter().find(|(_, declared)| declared == uri).map(|(prefix, _)| prefix.as_str()).filter(|prefix| !prefix.is_empty())
        };
        // Elements may use the default namespace; attributes never inherit it.
        let element_w = explicit(w_uri).unwrap_or_default().to_string();
        let attr_w = explicit(w_uri).map(str::to_string).unwrap_or_else(|| fresh_prefix("w", &declarations));
        let attr_r = explicit(r_uri)
            .filter(|prefix| !text.get(open_end..).is_some_and(|rest| rest.contains(&format!("xmlns:{prefix}="))))
            .map(str::to_string)
            .unwrap_or_else(|| fresh_prefix("r", &declarations));
        let mut additions = String::new();
        if explicit(w_uri).is_none() {
            additions.push_str(&format!(" xmlns:{attr_w}=\"{w_uri}\""));
        }
        if explicit(r_uri) != Some(attr_r.as_str()) {
            additions.push_str(&format!(" xmlns:{attr_r}=\"{r_uri}\""));
        }
        if empty {
            text.replace_range(open_end - 2..open_end, &format!("{additions}></{root_name}>"));
        } else if !additions.is_empty() {
            text.insert_str(open_end - 1, &additions);
        }
        let canonical = xml::parse_strict_counted(text.as_bytes(), xml::MAX_ELEMENTS).ok()?.0;
        let (_, close, kids) = namespaced_children(&text, "w:fonts", true)?;
        Some(Table { text, close, kids, canonical, prefixes: Prefixes { element_w, attr_w, attr_r } })
    }

    /// The font's entry and the face elements it has, or `None` for an entry that isn't there.
    /// `None` without an entry means the markup cannot be matched to the parsed tree.
    fn entry(&self, name: &str) -> Option<Option<(Child, Vec<OldFace>)>> {
        let Some(index) = self.kids.iter().position(|kid| kid.name == "w:font" && kid.attr("w:name") == Some(name)) else {
            return Some(None);
        };
        let entry = self.kids.get(index)?.clone();
        let mut inner = element_children(&self.text, &entry)?;
        let canonical = self.canonical.els().nth(index)?;
        let canonical_kids: Vec<_> = canonical.els().collect();
        if canonical_kids.len() != inner.len() {
            return None;
        }
        let mut old = Vec::new();
        for (child, canonical) in inner.iter_mut().zip(canonical_kids) {
            child.name.clone_from(&canonical.name);
            child.attrs.clone_from(&canonical.attrs);
            if let Some((face, _)) = FACES.iter().find(|(_, element)| canonical.name == format!("w:{element}")) {
                old.push(OldFace { face: *face, child: child.clone() });
            }
        }
        Some(Some((entry, old)))
    }
}

/// The names a font table uses for the WordprocessingML and relationships namespaces, and the
/// markup that goes with them.
struct Prefixes {
    /// The prefix for WordprocessingML elements: empty for the default namespace.
    element_w: String,
    /// The prefix for WordprocessingML attributes (attributes never use the default namespace).
    attr_w: String,
    /// The prefix for relationship attributes.
    attr_r: String,
}

impl Prefixes {
    fn element(&self, local: &str) -> String {
        if self.element_w.is_empty() { local.to_string() } else { format!("{}:{local}", self.element_w) }
    }

    /// The markup of the embed element for a face.
    fn embed(&self, face: FontFace, id: &str, key: &str) -> String {
        let element = FACES.iter().find(|(f, _)| *f == face).map(|(_, e)| *e).unwrap_or("embedRegular");
        format!(
            r#"<{element} {r}:id="{id}" {w}:fontKey="{key}"/>"#,
            element = self.element(element),
            r = self.attr_r,
            w = self.attr_w,
            id = id,
            key = key
        )
    }

    /// The markup of a font's entry in the table.
    fn font_entry(&self, name: &str, faces: &[(FontFace, String)]) -> String {
        let font = self.element("font");
        let elements: String = faces.iter().map(|(_, markup)| markup.as_str()).collect();
        format!(r#"<{font} {w}:name="{name}">{elements}</{font}>"#, w = self.attr_w, name = xml::esc(name))
    }

    /// The edits that put the new faces into the font's entry: every face element is rebuilt in
    /// CT_Font's order, keeping the faces this call doesn't replace exactly as they were.
    fn replace(&self, table: &str, entry: &Child, old: &[OldFace], new: &[(FontFace, String)]) -> Vec<Edit> {
        let mut ordered = Vec::new();
        for (face, _) in FACES {
            if let Some((_, markup)) = new.iter().find(|(f, _)| *f == face) {
                ordered.push(markup.as_str());
            } else if let Some(old) = old.iter().find(|old| old.face == face) {
                ordered.push(table.get(old.child.start..old.child.end).unwrap_or_default());
            }
        }
        let text = ordered.concat();
        let tag = table.get(entry.start..entry.end).unwrap_or_default();
        if tag.trim_end().ends_with("/>") {
            // An empty entry becomes one with the faces in it.
            let slash = tag.rfind("/>").map(|at| entry.start + at).unwrap_or(entry.end - 2);
            return vec![Edit::Replace(slash, entry.end, format!(">{text}</{}>", entry.written_name))];
        }
        let mut edits: Vec<Edit> = old.iter().map(|old| Edit::Cut(old.child.start, old.child.end)).collect();
        let at = old.first().map(|old| old.child.start).unwrap_or(entry.close_start);
        edits.push(Edit::Insert(at, text));
        edits
    }
}

/// A prefix `base` (or `base1`, `base2`…) the root doesn't declare yet.
fn fresh_prefix(base: &str, declarations: &[(String, String)]) -> String {
    let mut n = 0usize;
    loop {
        let prefix = if n == 0 { base.to_string() } else { format!("{base}{n}") };
        if !declarations.iter().any(|(declared, _)| declared == &prefix) {
            return prefix;
        }
        n += 1;
    }
}

/// Count the relationship ids the table's markup names.
fn count_references<'a>(element: &'a El, out: &mut BTreeMap<&'a str, usize>) {
    for (name, value) in &element.attrs {
        if xml::is_rel_attr(&element.name, name) {
            *out.entry(value.as_str()).or_default() += 1;
        }
    }
    for child in element.els() {
        count_references(child, out);
    }
}

/// A part name for a font file, one the package doesn't hold yet.
fn font_part(doc: &Document) -> String {
    let mut n = 1;
    loop {
        let part = format!("word/fonts/font{n}.odttf");
        if !doc.passthrough.keys().any(|k| k.eq_ignore_ascii_case(&part)) {
            return part;
        }
        n += 1;
    }
}

/// A relationship id the font table's own relationships don't use.
fn rel_id(manifest: &EmbeddedManifest, table_key: &str, table: &El) -> String {
    let mut used: BTreeMap<String, usize> =
        manifest.parts.get(table_key).into_iter().flat_map(|p| p.rels.iter().map(|rel| (rel.id.clone(), 1))).collect();
    let mut references = BTreeMap::new();
    count_references(table, &mut references);
    used.extend(references.into_keys().map(|id| (id.to_string(), 1)));
    let mut n = 1;
    loop {
        let id = format!("rId{n}");
        if !used.contains_key(&id) {
            return id;
        }
        n += 1;
    }
}

/// The relationship the font table's `id` points at, dropped with the part it names when
/// nothing else points at it.
fn drop_reference(doc: &mut Document, manifest: &mut EmbeddedManifest, table_key: &str, id: &str) {
    let target = manifest.parts.get_mut(table_key).and_then(|p| {
        let at = p.rels.iter().position(|r| r.id == id)?;
        Some(p.rels.remove(at).target)
    });
    let Some(target) = target else { return };
    // The part stays when another relationship still points at it.
    if manifest.parts.values().any(|p| p.rels.iter().any(|r| r.target == target)) {
        return;
    }
    manifest.parts.remove(&target);
    doc.passthrough.remove(&target);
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
