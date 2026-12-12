//! Flat OpenDocument files (`.fodt`, `.fods`, `.fodp`, `.fodg`; ODF 1.3 Part 3 §2.1.2 and
//! §3.1.2): the whole document in one `office:document` element, its pictures inline
//! (`office:binary-data`, base64) and its embedded objects inline (`math:math` or another
//! `office:document` inside `draw:object`). [`to_package`] takes one apart into a package's
//! files; [`from_package`] puts a package's files together. Neither looks at what the document
//! says.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use craft_xml::Event;

use crate::office::{self, OfficeEvents};
use crate::{Error, Limits, Package, PackageWriter};

/// Deepest nesting of one element name followed (deeper is malformed).
const MAX_XML_DEPTH: usize = 512;
const READ_LIMITS: craft_xml::Limits =
    craft_xml::Limits { max_input: usize::MAX, max_depth: MAX_XML_DEPTH, max_attrs: usize::MAX, ..craft_xml::Limits::DEFAULT };

/// The top-level parts of a flat document, in the order a package's files take them.
const META: &str = "office:meta";
const SETTINGS: &str = "office:settings";
const FONTS: &str = "office:font-face-decls";
const STYLES: &str = "office:styles";
const AUTOMATIC: &str = "office:automatic-styles";
const MASTERS: &str = "office:master-styles";
const BODY: &str = "office:body";

/// Most pictures and formulas taken out of a flat document (hostile files).
const MAX_INLINE: usize = 10_000;

/// Element `name` in `xml` (its first one, start to end, or self-closed); "" when there is none.
fn element<'a>(xml: &'a str, name: &str) -> &'a str {
    let open = format!("<{name}");
    let Some(start) = xml
        .match_indices(&open)
        .map(|(i, _)| i)
        .find(|&i| xml.get(i + open.len()..).and_then(|r| r.chars().next()).is_some_and(|c| c == '>' || c == '/' || c.is_whitespace()))
    else {
        return "";
    };
    let Some(tag_end) = xml.get(start..).and_then(|r| r.find('>')).map(|e| start + e) else { return "" };
    if xml.get(..tag_end).is_some_and(|t| t.ends_with('/')) {
        return xml.get(start..=tag_end).unwrap_or("");
    }
    // Its end: the close tag at its own depth (a chart object inside holds an `office:body`,
    // an `office:document` of its own).
    let close = format!("</{name}>");
    let mut depth = 0usize;
    let mut at = tag_end;
    // Every step moves past a tag, so this ends; nesting is bounded like any XML here (deeper is
    // malformed), however many elements of the name sit side by side within.
    loop {
        let rest = xml.get(at..).unwrap_or("");
        let next_close = rest.find(&close);
        // Only opens before that close count (and only they are looked for).
        let before = next_close.and_then(|c| rest.get(..c)).unwrap_or(rest);
        let next_open = before.match_indices(&open).map(|(i, _)| i).find(|&i| {
            let after = rest.get(i + open.len()..).unwrap_or("");
            after.chars().next().is_some_and(|c| c == '>' || c == '/' || c.is_whitespace())
                // Not self-closed.
                && after.find('>').and_then(|e| after.get(..e)).is_some_and(|t| !t.ends_with('/'))
        });
        match (next_open, next_close) {
            (Some(o), Some(c)) if o < c => {
                depth += 1;
                if depth > MAX_XML_DEPTH {
                    return xml.get(start..).unwrap_or("");
                }
                at += o + open.len();
            }
            (_, Some(c)) if depth > 0 => {
                depth -= 1;
                at += c + close.len();
            }
            (_, Some(c)) => return xml.get(start..at + c + close.len()).unwrap_or(""),
            // Unclosed (malformed): to the end.
            (_, None) => return xml.get(start..).unwrap_or(""),
        }
    }
}

/// What is inside element `el` (an element string as [`element`] gives).
fn inner(el: &str) -> &str {
    let Some(tag_end) = el.find('>') else { return "" };
    if el.get(..tag_end).is_some_and(|t| t.ends_with('/')) {
        return "";
    }
    let end = el.rfind("</").unwrap_or(el.len());
    el.get(tag_end + 1..end.max(tag_end + 1)).unwrap_or("")
}

/// The extension of picture `data`, by its first bytes.
fn picture_ext(data: &[u8]) -> &'static str {
    if data.starts_with(b"\x89PNG") {
        "png"
    } else if data.starts_with(b"\xff\xd8") {
        "jpg"
    } else if data.starts_with(b"GIF8") {
        "gif"
    } else if data.starts_with(b"<svg") || data.starts_with(b"<?xml") {
        "svg"
    } else {
        "bin"
    }
}

#[cfg(test)]
thread_local! {
    /// Source bytes visited by the inline-item scan (#2219).
    pub(crate) static SCANNED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[derive(Clone, Copy)]
struct PictureHolder {
    depth: usize,
    href_at: usize,
    ole: bool,
}

struct InlinePart {
    depth: usize,
    start: usize,
    inner: usize,
    holder: Option<PictureHolder>,
}

/// Move inline pictures and formulas into package entries. A single event scan keeps
/// the lexical ranges and ignores lookalikes in comments, text, and other namespaces.
fn take_out(xml: &str, files: &mut Vec<(String, Vec<u8>)>, folders: &mut Vec<(String, String)>, max_entry: u64) -> String {
    let mut reader = OfficeEvents::new(xml.as_bytes(), READ_LIMITS, None);
    let mut out = String::with_capacity(xml.len());
    let mut pos = 0;
    let mut open: Option<InlinePart> = None;
    let mut holders = Vec::<PictureHolder>::new();
    while let Ok(Some(event)) = reader.read() {
        let span = reader.span();
        let depth = reader.depth();
        match event {
            Event::Start { name, attrs } if open.is_none() => {
                if xml.get(span.clone()).is_some_and(|s| s.ends_with("/>")) {
                    continue;
                }
                let linked = attrs.iter().any(|(k, _)| k == "xlink:href");
                if matches!(name.as_str(), "draw:image" | "draw:object-ole") && !linked {
                    holders.push(PictureHolder { depth, href_at: span.start + 1 + name.len(), ole: name == "draw:object-ole" });
                }
                let holder =
                    holders.last().copied().filter(|h| h.depth + 1 == depth && h.href_at >= pos && reader.element(&name) == Some("binary-data"));
                if holder.is_some() || (name == "draw:object" && !linked) {
                    open = Some(InlinePart { depth, start: span.start, inner: span.end, holder });
                }
            }
            Event::End { .. } => {
                if holders.last().is_some_and(|h| h.depth == depth) {
                    holders.pop();
                }
                if open.as_ref().is_some_and(|p| p.depth == depth)
                    && let Some(part) = open.take()
                    && (part.holder.is_none() || files.len() < MAX_INLINE)
                    && let Some(body) = xml.get(part.inner..span.start)
                {
                    if let Some(holder) = part.holder {
                        let Some(before) = xml.get(pos..holder.href_at) else { continue };
                        let Some(after) = xml.get(holder.href_at..part.start) else { continue };
                        if take_picture(before, after, body, holder.ole, &mut out, files, max_entry).is_none() {
                            continue;
                        }
                    } else {
                        let Some(before) = xml.get(pos..part.start) else { continue };
                        out.push_str(before);
                        if files.len() < MAX_INLINE {
                            take_object(body, reader.bindings(), &mut out, files, folders);
                        }
                    }
                    pos = span.end;
                }
            }
            _ => {}
        }
    }
    #[cfg(test)]
    SCANNED.with(|s| s.set(s.get().saturating_add(reader.span().end)));
    out.push_str(xml.get(pos..).unwrap_or(""));
    out
}

fn take_picture(
    before: &str,
    after: &str,
    body: &str,
    ole: bool,
    out: &mut String,
    files: &mut Vec<(String, Vec<u8>)>,
    max_entry: u64,
) -> Option<()> {
    let b64: String = body.chars().filter(|c| !c.is_whitespace()).collect();
    let data = STANDARD.decode(b64.as_bytes()).ok().filter(|d| !d.is_empty() && d.len() as u64 <= max_entry)?;
    let n = files.len() + 1;
    let (name, prefix) = if ole { (format!("Object flat{n}"), "./") } else { (format!("Pictures/flat{n}.{}", picture_ext(&data)), "") };
    out.push_str(before);
    let _ = write!(out, " xlink:href=\"{prefix}{name}\"");
    out.push_str(after);
    files.push((name, data));
    Some(())
}

fn take_object(
    body: &str,
    namespaces: &BTreeMap<String, String>,
    out: &mut String,
    files: &mut Vec<(String, Vec<u8>)>,
    folders: &mut Vec<(String, String)>,
) {
    let dir = format!("Object flat{}", files.len() + 1);
    let _ = write!(out, "<draw:object xlink:href=\"./{dir}\"/>");
    // A sub-document goes back into its files, a formula into its content.xml.
    if let Some((mime, parts)) = package_parts(body.trim(), Some(namespaces)) {
        if let Some(mime) = mime {
            folders.push((format!("{dir}/"), mime));
        }
        for (name, xml) in ["content.xml", "styles.xml", "meta.xml", "settings.xml"].into_iter().zip(parts) {
            files.push((format!("{dir}/{name}"), xml.into_bytes()));
        }
    } else {
        files.push((format!("{dir}/content.xml"), body.as_bytes().to_vec()));
    }
}

/// A flat document taken apart.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FlatDocument {
    /// The root's `office:mimetype`.
    pub mimetype: Option<String>,
    /// `content.xml`: fonts, automatic styles and the body.
    pub content: String,
    /// `styles.xml`: fonts, styles, automatic styles and master styles.
    pub styles: String,
    /// `meta.xml`.
    pub meta: String,
    /// `settings.xml`.
    pub settings: String,
    /// The pictures and embedded objects that were inline, named as a package names them
    /// (`Pictures/flat1.png`, `Object flat2/content.xml`); `content` and `styles` point at them.
    pub files: Vec<(String, Vec<u8>)>,
    /// The folders of embedded sub-documents and their media types (`Object flat2/`).
    pub folders: Vec<(String, String)>,
}

/// Takes a flat document apart. At most 10,000 pictures and objects are taken out. A picture
/// that cannot become a package entry retains its inline markup. Embedded objects over the
/// count limit are dropped.
pub fn split(bytes: &[u8], limits: &Limits) -> Result<FlatDocument, Error> {
    let xml = std::str::from_utf8(bytes).map_err(|_| Error::Flat("not UTF-8 text"))?;
    let (mimetype, [content, styles, meta, settings]) = package_parts(xml, None).ok_or(Error::Flat("no office:document"))?;
    let (mut files, mut folders) = (Vec::new(), Vec::new());
    let content = take_out(&content, &mut files, &mut folders, limits.max_entry);
    let styles = take_out(&styles, &mut files, &mut folders, limits.max_entry);
    Ok(FlatDocument { mimetype, content, styles, meta, settings, files, folders })
}

/// A flat document as a package, of the media type its root declares, else `default_mime`.
/// The files are stored, not deflated: the package is for a reader to open, not to keep.
pub fn to_package(bytes: &[u8], default_mime: &str, limits: &Limits) -> Result<Vec<u8>, Error> {
    let doc = split(bytes, limits)?;
    let mut w = PackageWriter::new(doc.mimetype.as_deref().unwrap_or(default_mime));
    for (name, xml) in [("content.xml", &doc.content), ("styles.xml", &doc.styles), ("meta.xml", &doc.meta), ("settings.xml", &doc.settings)] {
        w.stored(name, "text/xml", xml.as_bytes());
    }
    for (path, mime) in &doc.folders {
        w.folder(path, mime);
    }
    for (name, data) in &doc.files {
        w.stored(name, if name.ends_with(".xml") { "text/xml" } else { "" }, data);
    }
    w.finish()
}

/// A package as a flat document: its files in one `office:document`, the automatic styles of
/// its content and its styles together, pictures and embedded objects inline.
pub fn from_package(package: &[u8], limits: &Limits) -> Result<Vec<u8>, Error> {
    let mut z = Package::open(package, limits)?;
    let manifest = z.manifest();
    let mime = z
        .mimetype()
        .filter(|m| !m.is_empty())
        .or_else(|| manifest.media_type("/").map(str::to_string))
        .ok_or(Error::Flat("the package has no media type"))?;
    let mut bytes_of = |name: &str| -> Vec<u8> { z.read(name).ok().flatten().unwrap_or_default() };
    let mut read = |name: &str| -> String { String::from_utf8_lossy(&bytes_of(name)).into_owned() };
    let (content, styles, meta, settings) = (read("content.xml"), read("styles.xml"), read("meta.xml"), read("settings.xml"));
    let body = flat_parts(&content, &styles, &meta, &settings);
    // Pictures and formulas in the document, not beside it.
    let mut flat = String::with_capacity(body.len());
    let mut rest = body.as_str();
    while let Some(at) = rest.find("xlink:href=\"") {
        let (before, from) = rest.split_at(at);
        let target_start = "xlink:href=\"".len();
        let Some(len) = from.get(target_start..).and_then(|r| r.find('"')) else { break };
        let target = from.get(target_start..target_start + len).unwrap_or("");
        let after = from.get(target_start + len + 1..).unwrap_or("");
        let tag = before.rfind('<').and_then(|i| before.get(i..)).unwrap_or("");
        // A picture, or an embedded object's replacement picture.
        let picture = target.starts_with("Pictures/") || target.trim_start_matches("./").starts_with("ObjectReplacements/");
        // The rest of the linking element's start tag, whether it closes itself, and what follows
        // the tag (markup kept as read may have `<draw:image …></draw:image>`).
        let gt = after.find('>').unwrap_or(after.len());
        let closed = after.get(..gt).is_some_and(|t| t.ends_with('/'));
        let tag_rest = after.get(..gt).unwrap_or("").trim_end_matches('/');
        let past_tag = after.get(gt + 1..).unwrap_or("");
        // What follows the element: past its tag, or past its end tag.
        let past = |el: &str| {
            if closed { past_tag } else { past_tag.find(&format!("</{el}>")).and_then(|e| past_tag.get(e + el.len() + 3..)).unwrap_or("") }
        };
        // The link's other attributes go with it.
        let attrs: String = tag_rest.split_whitespace().filter(|a| !a.starts_with("xlink:")).map(|a| format!(" {a}")).collect();
        if tag.starts_with("<draw:image") && picture {
            // `<draw:image xlink:href="…" …/>` → `<draw:image …><office:binary-data>…`, before
            // anything else it holds.
            let data = bytes_of(target.trim_start_matches("./"));
            flat.push_str(before.trim_end());
            flat.push_str(&attrs);
            flat.push_str(&format!("><office:binary-data>{}</office:binary-data>", STANDARD.encode(&data)));
            if closed {
                flat.push_str("</draw:image>");
            }
            rest = past_tag;
        } else if tag.starts_with("<draw:object-ole") && target.starts_with("./Object ") {
            // An OLE object's file inline (§10.4.7 allows `office:binary-data` in it).
            let data = bytes_of(target.trim_start_matches("./"));
            flat.push_str(before.rfind("<draw:object-ole").and_then(|i| before.get(..i)).unwrap_or(before));
            flat.push_str(&format!("<draw:object-ole><office:binary-data>{}</office:binary-data></draw:object-ole>", STANDARD.encode(&data)));
            rest = past("draw:object-ole");
        } else if tag.starts_with("<draw:object") && target.starts_with("./Object ") {
            let dir = target.trim_start_matches("./");
            let mut text = |name: &str| String::from_utf8_lossy(&bytes_of(&format!("{dir}/{name}"))).into_owned();
            let content = text("content.xml");
            // A sub-document (a chart, a spreadsheet) goes in as an `office:document` (§3.1.2)
            // of its media type, its files together; a formula as its `math:math`.
            let math = if content.contains("<office:document-content") {
                let mime = manifest.media_type(&format!("{dir}/")).unwrap_or(crate::mime::GRAPHICS);
                let (styles, meta, settings) = (text("styles.xml"), text("meta.xml"), text("settings.xml"));
                flat_document(mime, &content, &styles, &meta, &settings)
            } else {
                content.split_once("?>").map_or(content.as_str(), |(_, m)| m).trim().to_string()
            };
            // A plain `draw:object` around it.
            flat.push_str(before.rfind("<draw:object").and_then(|i| before.get(..i)).unwrap_or(before));
            flat.push_str(&format!("<draw:object>{math}</draw:object>"));
            rest = past("draw:object");
        } else {
            flat.push_str(before);
            flat.push_str(from.get(..target_start + len + 1).unwrap_or(""));
            rest = after;
        }
    }
    flat.push_str(rest);
    Ok(format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<office:document {} office:version=\"1.3\" office:mimetype=\"{}\">{flat}</office:document>\n",
        merged_namespaces(&[&content, &styles, &meta, &settings]),
        craft_xml::esc_attr(&mime)
    )
    .into_bytes())
}

/// Every namespace the parts declare (the settings' `config`, say), each prefix once.
fn merged_namespaces(parts: &[&str]) -> String {
    let mut ns: Vec<&str> = Vec::new();
    for part in parts {
        for decl in namespaces(part) {
            let prefix = decl.split('=').next().unwrap_or("");
            if !ns.iter().any(|d| d.split('=').next() == Some(prefix)) {
                ns.push(decl);
            }
        }
    }
    ns.join(" ")
}

/// What a flat document holds, from a package's parts in the order §3.1.2 gives them: one
/// font declaration list and one automatic styles list for its content and its styles together.
fn flat_parts(content: &str, styles: &str, meta: &str, settings: &str) -> String {
    let both = |name: &str| {
        let (a, b) = (element(styles, name), element(content, name));
        if a.is_empty() && b.is_empty() { String::new() } else { format!("<{name}>{}{}</{name}>", inner(a), inner(b)) }
    };
    [
        element(meta, META).to_string(),
        element(settings, SETTINGS).to_string(),
        both(FONTS),
        element(styles, STYLES).to_string(),
        both(AUTOMATIC),
        element(styles, MASTERS).to_string(),
        element(content, BODY).to_string(),
    ]
    .concat()
}

/// A sub-document's parts as one `office:document` of media type `mime`.
fn flat_document(mime: &str, content: &str, styles: &str, meta: &str, settings: &str) -> String {
    format!(
        "<office:document {} office:version=\"1.3\" office:mimetype=\"{}\">{}</office:document>",
        merged_namespaces(&[content, styles, meta, settings]),
        craft_xml::esc_attr(mime),
        flat_parts(content, styles, meta, settings)
    )
}

/// Split only the Office root's own parts. Copy each part from its original byte span
/// so that unrelated XML names, attribute values, and embedded markup stay as written.
fn package_parts(xml: &str, inherited: Option<&BTreeMap<String, String>>) -> Option<(Option<String>, [String; 4])> {
    let mut reader = OfficeEvents::new(xml.as_bytes(), READ_LIMITS, inherited);
    let (name, attrs) = loop {
        match reader.read() {
            Ok(Some(Event::Start { name, attrs })) => break (name, attrs),
            Ok(Some(_)) => {}
            Ok(None) | Err(_) => return None,
        }
    };
    if reader.element(&name) != Some("document") {
        return None;
    }
    let prefix = name.split_once(':').map_or("", |(prefix, _)| prefix);
    let mime = attrs.iter().find(|(k, _)| reader.attribute(k) == Some("mimetype"));
    let mimetype = mime.map(|(_, v)| v.clone());
    let mut root_attrs = part_attributes(xml.get(reader.span())?, &name, mime.map(|(k, _)| k.as_str()))?;
    // A nested object's Office declarations can be inherited from the enclosing flat part.
    // Give its generated roots the same Office bindings if they do not declare them already.
    let declared = |prefix: &str| attrs.iter().any(|(key, _)| office::declaration(key) == Some(prefix));
    if prefix == "office" && !declared(prefix) && inherited.is_none_or(|b| !b.contains_key(prefix)) {
        let _ = write!(root_attrs, " xmlns:office=\"{}\"", office::URI);
    }
    let mut used = BTreeSet::new();
    let mut remember = |name: &str| {
        let prefix = name.split_once(':').map_or("", |(prefix, _)| prefix);
        if inherited.and_then(|b| b.get(prefix)).is_some_and(|uri| uri == office::URI) && !declared(prefix) {
            used.insert(prefix.to_string());
        }
    };
    remember(&name);
    let prefix = if prefix.is_empty() { String::new() } else { format!("{prefix}:") };
    let [meta, settings, fonts, styles, automatic, masters, body] = read_flat_parts(xml, &mut reader, inherited.map(|_| remember));
    for prefix in used {
        let ns = if prefix.is_empty() { "xmlns".to_string() } else { format!("xmlns:{prefix}") };
        let _ = write!(root_attrs, " {ns}=\"{}\"", office::URI);
    }
    let part = |kind: &str, content: &[&str]| {
        format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<{prefix}{kind}{root_attrs}>{}</{prefix}{kind}>", content.concat())
    };
    Some((
        mimetype,
        [
            part("document-content", &[fonts, automatic, body]),
            part("document-styles", &[fonts, styles, automatic, masters]),
            part("document-meta", &[meta]),
            part("document-settings", &[settings]),
        ],
    ))
}

/// The original root attributes minus the flat document's media type. Look at
/// attribute boundaries so text inside another attribute is kept verbatim.
fn part_attributes(tag: &str, name: &str, omit: Option<&str>) -> Option<String> {
    let attrs = tag.strip_prefix('<')?.strip_prefix(name)?.strip_suffix('>')?;
    let attrs = attrs.strip_suffix('/').unwrap_or(attrs);
    let Some(omit) = omit else { return Some(attrs.to_string()) };
    let mut rest = attrs.trim_start();
    while let Some((key, value)) = rest.split_once('=') {
        let value = value.trim_start();
        let Some(quote) = value.chars().next().filter(|&c| matches!(c, '"' | '\'')) else { break };
        let Some((_, after)) = value.get(1..).and_then(|s| s.split_once(quote)) else { break };
        if key.trim_end() == omit {
            let offset = attrs.len().checked_sub(rest.len())?;
            return Some(format!("{}{after}", attrs.get(..offset)?));
        }
        rest = after.trim_start();
    }
    Some(attrs.to_string())
}

fn read_flat_parts<'i>(xml: &'i str, reader: &mut OfficeEvents<'_, 'i>, mut visit: Option<impl FnMut(&str)>) -> [&'i str; 7] {
    const PARTS: [&str; 7] = ["meta", "settings", "font-face-decls", "styles", "automatic-styles", "master-styles", "body"];
    let mut parts = [""; PARTS.len()];
    let mut open = None;
    while let Ok(Some(event)) = reader.read() {
        match event {
            Event::Start { name, attrs } => {
                if let Some(visit) = &mut visit {
                    visit(&name);
                    for (key, _) in &attrs {
                        visit(key);
                    }
                }
                if reader.depth() == 2 {
                    open = reader.element(&name).and_then(|local| PARTS.iter().position(|&p| p == local)).map(|i| (i, reader.span().start));
                }
            }
            Event::End { .. } if reader.depth() == 2 => {
                if let Some((i, start)) = open.take()
                    && parts[i].is_empty()
                {
                    parts[i] = xml.get(start..reader.span().end).unwrap_or("");
                }
            }
            Event::End { .. } if reader.depth() == 1 => break,
            _ => {}
        }
    }
    if let Some((i, start)) = open
        && parts[i].is_empty()
    {
        parts[i] = xml.get(start..).unwrap_or("");
    }
    parts
}

/// The namespace declarations (`xmlns:p="…"`) on the root element of `xml`.
fn namespaces(xml: &str) -> Vec<&str> {
    let start = xml.find("<office:").unwrap_or(0);
    let tag = xml.get(start..).and_then(|r| r.find('>').and_then(|e| r.get(..e))).unwrap_or("");
    let mut out = Vec::new();
    let mut rest = tag;
    while let Some(i) = rest.find("xmlns:") {
        let from = rest.get(i..).unwrap_or("");
        // `xmlns:p="…"`: up to the closing quote.
        let Some(q1) = from.find('"') else { break };
        let Some(q2) = from.get(q1 + 1..).and_then(|r| r.find('"')) else { break };
        out.push(from.get(..q1 + 1 + q2 + 1).unwrap_or(""));
        rest = from.get(q1 + 1 + q2 + 1..).unwrap_or("");
    }
    out
}

#[cfg(test)]
mod element_tests {
    use super::element;

    /// An element ends at its own close tag however many elements of its name it holds side by
    /// side (inline objects' own `office:body`s), not after a count of tags.
    #[test]
    fn an_element_holding_many_of_its_name_ends_at_its_own_close() {
        let inner = "<office:body><text:p>x</text:p></office:body>".repeat(1200);
        let outer = format!("<office:body>{inner}</office:body>");
        let xml = format!("<office:document>{outer}<office:settings/></office:document>");
        assert_eq!(element(&xml, "office:body"), outer);
        // Nested deeper than any XML here: malformed, to the end, as an unclosed one.
        let deep = format!("{}{}", "<office:body>".repeat(600), "</office:body>".repeat(600));
        assert_eq!(element(&deep, "office:body"), deep);
        assert_eq!(element("<office:body><x/>", "office:body"), "<office:body><x/>");
    }
}
