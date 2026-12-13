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
use craft_xml::{Event, Options};

use crate::office::{self, OfficeEvents};
use crate::{Error, Limits, Package, PackageWriter};

/// Deepest nesting of one element name followed (deeper is malformed).
const MAX_XML_DEPTH: usize = 512;
const READ_LIMITS: craft_xml::Limits =
    craft_xml::Limits { max_input: usize::MAX, max_depth: MAX_XML_DEPTH, max_attrs: usize::MAX, ..craft_xml::Limits::DEFAULT };
const DRAW_URI: &str = "urn:oasis:names:tc:opendocument:xmlns:drawing:1.0";

/// The Office parts in flat document order.
const PARTS: [&str; 7] = ["meta", "settings", "font-face-decls", "styles", "automatic-styles", "master-styles", "body"];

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

#[derive(Clone)]
struct PictureHolder {
    depth: usize,
    href_at: usize,
    ole: bool,
    link: HrefPrefix,
}

#[derive(Clone)]
enum HrefPrefix {
    InScope,
    Declare(String),
}

impl HrefPrefix {
    fn at(reader: &OfficeEvents<'_, '_>) -> Self {
        match reader.namespace("xlink") {
            Some(office::XLINK_URI) => return Self::InScope,
            None => return Self::Declare("xlink".to_string()),
            Some(_) => {}
        }
        let mut prefix = "odflink".to_string();
        // Each rejected candidate names a distinct existing binding.
        let mut suffix = 0;
        while reader.namespace(&prefix).is_some() {
            suffix += 1;
            prefix = format!("odflink{suffix}");
        }
        Self::Declare(prefix)
    }

    fn write(&self, out: &mut String, path: &str) {
        match self {
            Self::InScope => {
                let _ = write!(out, " xlink:href=\"{path}\"");
            }
            Self::Declare(prefix) => {
                let _ = write!(out, " xmlns:{prefix}=\"{}\" {prefix}:href=\"{path}\"", office::XLINK_URI);
            }
        }
    }
}

struct InlinePart {
    depth: usize,
    start: usize,
    inner: usize,
    holder: Option<PictureHolder>,
}

fn drawing_asset_name<'n>(reader: &OfficeEvents<'_, '_>, name: &'n str) -> Option<&'n str> {
    let (prefix, local) = name.split_once(':').unwrap_or(("", name));
    // Keep the legacy literal prefix only when it has no explicit binding.
    (matches!(local, "image" | "object-ole" | "object") && reader.namespace(prefix).map_or(prefix == "draw", |uri| uri == DRAW_URI)).then_some(local)
}

/// Move inline pictures and formulas into package entries. A single event scan keeps
/// the lexical ranges and ignores lookalikes in comments, text, and other namespaces.
fn take_out(xml: &str, files: &mut Vec<(String, Vec<u8>)>, folders: &mut Vec<(String, String)>, max_entry: u64) -> Result<String, Error> {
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
                let asset = drawing_asset_name(&reader, &name);
                let linked = attrs.iter().any(|(key, _)| reader.xlink_attribute(key) == Some("href"));
                if matches!(asset, Some("image" | "object-ole")) && !linked {
                    holders.push(PictureHolder {
                        depth,
                        href_at: span.start + 1 + name.len(),
                        ole: asset == Some("object-ole"),
                        link: HrefPrefix::at(&reader),
                    });
                }
                let holder =
                    holders.last().filter(|h| h.depth + 1 == depth && h.href_at >= pos && reader.element(&name) == Some("binary-data")).cloned();
                if holder.is_some() || (asset == Some("object") && !linked) {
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
                        if take_picture(before, after, body, &holder, &mut out, files, max_entry).is_none() {
                            continue;
                        }
                    } else {
                        let Some(before) = xml.get(pos..part.start) else { continue };
                        let Some(tag) = xml.get(part.start..part.inner) else { continue };
                        out.push_str(before);
                        if files.len() < MAX_INLINE {
                            take_object(tag, body, &reader, &mut out, files, folders)?;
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
    Ok(out)
}

fn take_picture(
    before: &str,
    after: &str,
    body: &str,
    holder: &PictureHolder,
    out: &mut String,
    files: &mut Vec<(String, Vec<u8>)>,
    max_entry: u64,
) -> Option<()> {
    let b64: String = body.chars().filter(|c| !c.is_whitespace()).collect();
    let data = STANDARD.decode(b64.as_bytes()).ok().filter(|d| !d.is_empty() && d.len() as u64 <= max_entry)?;
    let n = files.len() + 1;
    let (name, prefix) = if holder.ole { (format!("Object flat{n}"), "./") } else { (format!("Pictures/flat{n}.{}", picture_ext(&data)), "") };
    out.push_str(before);
    holder.link.write(out, &format!("{prefix}{name}"));
    out.push_str(after);
    files.push((name, data));
    Some(())
}

fn take_object(
    tag: &str,
    body: &str,
    reader: &OfficeEvents<'_, '_>,
    out: &mut String,
    files: &mut Vec<(String, Vec<u8>)>,
    folders: &mut Vec<(String, String)>,
) -> Result<(), Error> {
    let Some(tag) = tag.strip_suffix('>') else { return Ok(()) };
    let (opening, attrs) = tag.split_at(tag.find([' ', '\t', '\r', '\n']).unwrap_or(tag.len()));
    let dir = format!("Object flat{}", files.len() + 1);
    out.push_str(opening);
    HrefPrefix::at(reader).write(out, &format!("./{dir}"));
    out.push_str(attrs);
    out.push_str("/>");
    // A sub-document goes back into its files, a formula into its content.xml.
    if let Some((mime, parts)) = package_parts(body.trim(), Some(reader.bindings()))? {
        if let Some(mime) = mime {
            folders.push((format!("{dir}/"), mime));
        }
        for (name, xml) in ["content.xml", "styles.xml", "meta.xml", "settings.xml"].into_iter().zip(parts) {
            files.push((format!("{dir}/{name}"), xml.into_bytes()));
        }
    } else {
        files.push((format!("{dir}/content.xml"), body.as_bytes().to_vec()));
    }
    Ok(())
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
/// count limit are dropped. An unreadable or incomplete part prevents the split.
pub fn split(bytes: &[u8], limits: &Limits) -> Result<FlatDocument, Error> {
    let xml = std::str::from_utf8(bytes).map_err(|_| Error::Flat("not UTF-8 text"))?;
    let (mimetype, [content, styles, meta, settings]) = package_parts(xml, None)?.ok_or(Error::Flat("no office:document"))?;
    let (mut files, mut folders) = (Vec::new(), Vec::new());
    let content = take_out(&content, &mut files, &mut folders, limits.max_entry)?;
    let styles = take_out(&styles, &mut files, &mut folders, limits.max_entry)?;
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
/// Additional namespace declarations written while combining parts are bounded by `limits.max_total`.
pub fn from_package(package: &[u8], limits: &Limits) -> Result<Vec<u8>, Error> {
    let mut z = Package::open(package, limits)?;
    let manifest = z.manifest();
    let mime = z
        .mimetype()
        .filter(|m| !m.is_empty())
        .or_else(|| manifest.media_type("/").map(str::to_string))
        .ok_or(Error::Flat("the package has no media type"))?;
    let mut bytes_of = |name: &str| z.read(name).ok().flatten();
    let mut read = |name: &str| String::from_utf8_lossy(&bytes_of(name).unwrap_or_default()).into_owned();
    let (content, styles, meta, settings) = (read("content.xml"), read("styles.xml"), read("meta.xml"), read("settings.xml"));
    let mut namespace_budget = limits.max_total;
    let document = flat_document(&mime, &content, &styles, &meta, &settings, None, &mut namespace_budget)?;
    let flat = inline_assets(&document, &mut bytes_of, &manifest, &mut namespace_budget)?;
    Ok(format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n{flat}\n").into_bytes())
}

/// Replace package asset links in their actual namespace and leave the surrounding markup intact.
fn inline_assets(
    xml: &str,
    bytes_of: &mut impl FnMut(&str) -> Option<Vec<u8>>,
    manifest: &crate::Manifest,
    namespace_budget: &mut u64,
) -> Result<String, Error> {
    let mut reader = OfficeEvents::new(xml.as_bytes(), READ_LIMITS, None);
    let mut flat = String::with_capacity(xml.len());
    let mut copied = 0;
    while let Ok(Some(event)) = reader.read() {
        let Event::Start { name, attrs } = event else { continue };
        let Some(asset) = drawing_asset_name(&reader, &name) else { continue };
        let Some((_, target)) = attrs.iter().find(|(key, _)| reader.xlink_attribute(key) == Some("href")) else { continue };
        let Some(body) = asset_body(asset, target, &reader, bytes_of, manifest, namespace_budget)? else { continue };
        let span = reader.span();
        let Some(before) = xml.get(copied..span.start) else { continue };
        let Some(tag) = xml.get(span.clone()) else { continue };
        flat.push_str(before);
        let _ = write!(flat, "<{name}");
        for (key, value) in attrs {
            if !matches!(reader.xlink_attribute(&key), Some("href" | "type" | "show" | "actuate")) {
                let _ = write!(flat, " {key}=\"{}\"", craft_xml::esc_attr(&value));
            }
        }
        let _ = write!(flat, ">{body}");
        if tag.ends_with("/>") {
            let _ = write!(flat, "</{name}>");
        }
        copied = span.end;
    }
    flat.push_str(xml.get(copied..).unwrap_or_default());
    Ok(flat)
}

fn asset_body(
    asset: &str,
    target: &str,
    reader: &OfficeEvents<'_, '_>,
    bytes_of: &mut impl FnMut(&str) -> Option<Vec<u8>>,
    manifest: &crate::Manifest,
    namespace_budget: &mut u64,
) -> Result<Option<String>, Error> {
    let path = target.trim_start_matches("./");
    let picture = path.starts_with("Pictures/") || path.starts_with("ObjectReplacements/");
    match asset {
        "image" if picture => {}
        "object-ole" if target.starts_with("./Object ") => {}
        "object" if target.starts_with("./Object ") => return object_body(path, bytes_of, manifest, reader.namespace(""), namespace_budget),
        _ => return Ok(None),
    }
    let Some(data) = bytes_of(path) else { return Ok(None) };
    let decl = if reader.namespace("office") == Some(office::URI) { String::new() } else { format!(" xmlns:office=\"{}\"", office::URI) };
    Ok(Some(format!("<office:binary-data{decl}>{}</office:binary-data>", STANDARD.encode(&data))))
}

fn object_body(
    dir: &str,
    bytes_of: &mut impl FnMut(&str) -> Option<Vec<u8>>,
    manifest: &crate::Manifest,
    outer_default: Option<&str>,
    namespace_budget: &mut u64,
) -> Result<Option<String>, Error> {
    let mut read = |name: &str| Some(String::from_utf8_lossy(&bytes_of(&format!("{dir}/{name}"))?).into_owned());
    let Some(content) = read("content.xml") else { return Ok(None) };
    // An embedded document holds its files together, and an equation holds its MathML.
    let mut reader = OfficeEvents::new(content.as_bytes(), READ_LIMITS, None);
    if matches!(first_start(&mut reader), Ok(Some(Event::Start { name, .. })) if reader.element(&name) == Some("document-content")) {
        let mime = manifest.media_type(&format!("{dir}/")).unwrap_or(crate::mime::GRAPHICS);
        let (styles, meta, settings) = (read("styles.xml"), read("meta.xml"), read("settings.xml"));
        flat_document(
            mime,
            &content,
            &styles.unwrap_or_default(),
            &meta.unwrap_or_default(),
            &settings.unwrap_or_default(),
            outer_default,
            namespace_budget,
        )
        .map(Some)
    } else {
        Ok(Some(content.split_once("?>").map_or(content.as_str(), |(_, math)| math).trim().to_string()))
    }
}

#[derive(Clone, Copy, Default)]
struct FlatPart<'i> {
    raw: &'i str,
    inner: &'i str,
}

#[derive(Default)]
struct ExportParts<'i> {
    namespaces: BTreeMap<String, String>,
    parts: [FlatPart<'i>; PARTS.len()],
}

fn first_start(reader: &mut OfficeEvents<'_, '_>) -> Result<Option<Event>, craft_xml::Error> {
    while let Some(event) = reader.read()? {
        if matches!(event, Event::Start { .. }) {
            return Ok(Some(event));
        }
    }
    Ok(None)
}

fn export_parts<'i>(xml: &'i str, root: &str) -> ExportParts<'i> {
    let options = Options { limits: READ_LIMITS, strict_end_tags: true, ..Options::default() };
    let mut reader = OfficeEvents::with_options(xml.as_bytes(), options, None);
    let Ok(Some(Event::Start { name, .. })) = first_start(&mut reader) else { return ExportParts::default() };
    if reader.element(&name) != Some(root) {
        return ExportParts::default();
    }
    let namespaces = reader.bindings().clone();
    let parts = read_flat_parts(xml, &mut reader, None::<fn(&str)>).unwrap_or_else(|_| {
        // Keep the old best-effort export for malformed conventional package parts.
        PARTS.map(|name| {
            let raw = element(xml, &format!("office:{name}"));
            FlatPart { raw, inner: inner(raw) }
        })
    });
    ExportParts { namespaces, parts }
}

fn write_namespace(out: &mut String, prefix: &str, uri: &str) {
    let uri = craft_xml::esc_attr(uri);
    if prefix.is_empty() {
        let _ = write!(out, " xmlns=\"{uri}\"");
    } else {
        let _ = write!(out, " xmlns:{prefix}=\"{uri}\"");
    }
}

fn write_relocated_namespace(out: &mut String, prefix: &str, uri: &str, namespace_budget: &mut u64) -> Result<(), Error> {
    let before = out.len();
    write_namespace(out, prefix, uri);
    *namespace_budget =
        namespace_budget.checked_sub((out.len() - before) as u64).ok_or(Error::Flat("too many bytes in relocated namespace declarations"))?;
    Ok(())
}

/// Move a fragment into the flat document, keeping any inherited bindings that would change.
fn append_scoped(
    out: &mut String,
    xml: &str,
    source: &BTreeMap<String, String>,
    flat: &BTreeMap<String, String>,
    namespace_budget: &mut u64,
) -> Result<(), Error> {
    let mut bindings: Vec<_> =
        source.iter().filter(|(prefix, uri)| flat.get(*prefix) != Some(*uri)).map(|(prefix, uri)| (prefix.as_str(), uri.as_str())).collect();
    if !source.contains_key("") && flat.get("").is_some_and(|uri| !uri.is_empty()) {
        bindings.push(("", ""));
    }
    if bindings.is_empty() {
        out.push_str(xml);
        return Ok(());
    }

    let mut reader = OfficeEvents::new(xml.as_bytes(), READ_LIMITS, None);
    let mut copied = 0;
    while let Ok(Some(event)) = reader.read() {
        if let Event::Start { name, .. } = event
            && reader.depth() == 1
        {
            let name_end = reader.span().start + 1 + name.len();
            if let Some(through_name) = xml.get(copied..name_end) {
                out.push_str(through_name);
                for &(prefix, uri) in &bindings {
                    if !reader.bindings().contains_key(prefix) {
                        // A binding on a removed wrapper can be repeated on many children.
                        write_relocated_namespace(out, prefix, uri, namespace_budget)?;
                    }
                }
                copied = name_end;
            }
        }
    }
    out.push_str(xml.get(copied..).unwrap_or_default());
    Ok(())
}

/// A sub-document's parts as one `office:document` of media type `mime`.
fn flat_document(
    mime: &str,
    content: &str,
    styles: &str,
    meta: &str,
    settings: &str,
    outer_default: Option<&str>,
    namespace_budget: &mut u64,
) -> Result<String, Error> {
    let content = export_parts(content, "document-content");
    let styles = export_parts(styles, "document-styles");
    let meta = export_parts(meta, "document-meta");
    let settings = export_parts(settings, "document-settings");
    let mut namespaces = BTreeMap::from([("office".to_string(), office::URI.to_string())]);
    for source in [&content, &styles, &meta, &settings] {
        for (prefix, uri) in &source.namespaces {
            namespaces.entry(prefix.clone()).or_insert_with(|| uri.clone());
        }
    }
    let mut out = String::from("<office:document");
    // A standalone package has no default binding unless it declares one. Inlining its
    // document under an existing default must keep its unqualified elements unqualified.
    if !namespaces.contains_key("") && outer_default.is_some_and(|uri| !uri.is_empty()) {
        write_relocated_namespace(&mut out, "", "", namespace_budget)?;
    }
    for (prefix, uri) in &namespaces {
        write_namespace(&mut out, prefix, uri);
    }
    let _ = write!(out, " office:version=\"1.3\" office:mimetype=\"{}\">", craft_xml::esc_attr(mime));
    // Font declarations and automatic styles share one wrapper each. Their children still
    // inherit the declarations from their original package part and wrapper.
    for (index, (name, source)) in PARTS.iter().zip([&meta, &settings, &styles, &styles, &styles, &styles, &content]).enumerate() {
        let part = source.parts[index];
        match *name {
            "font-face-decls" | "automatic-styles" => {
                let from_content = content.parts[index];
                if part.raw.is_empty() && from_content.raw.is_empty() {
                    continue;
                }
                let _ = write!(out, "<office:{name}>");
                for (part, root) in [(part, &source.namespaces), (from_content, &content.namespaces)] {
                    if !part.inner.is_empty() {
                        let mut inherited = root.clone();
                        let mut reader = OfficeEvents::new(part.raw.as_bytes(), READ_LIMITS, None);
                        if first_start(&mut reader).ok().flatten().is_some() {
                            inherited.extend(reader.bindings().clone());
                        }
                        append_scoped(&mut out, part.inner, &inherited, &namespaces, namespace_budget)?;
                    }
                }
                let _ = write!(out, "</office:{name}>");
            }
            _ => append_scoped(&mut out, part.raw, &source.namespaces, &namespaces, namespace_budget)?,
        }
    }
    out.push_str("</office:document>");
    Ok(out)
}

/// Split only the Office root's own parts. Copy each part from its original byte span
/// so that unrelated XML names, attribute values, and embedded markup stay as written.
type PackageParts = (Option<String>, [String; 4]);

fn package_parts(xml: &str, inherited: Option<&BTreeMap<String, String>>) -> Result<Option<PackageParts>, Error> {
    let options = Options { limits: READ_LIMITS, strict_end_tags: true, ..Options::default() };
    let mut reader = OfficeEvents::with_options(xml.as_bytes(), options, inherited);
    let Some(Event::Start { name, attrs }) = first_start(&mut reader).map_err(|_| Error::Flat("cannot read office:document root"))? else {
        return Ok(None);
    };
    if reader.element(&name) != Some("document") {
        return Ok(None);
    }
    let prefix = name.split_once(':').map_or("", |(prefix, _)| prefix);
    let mime = attrs.iter().find(|(k, _)| reader.attribute(k) == Some("mimetype"));
    let mimetype = mime.map(|(_, v)| v.clone());
    let mut root_attrs = xml
        .get(reader.span())
        .and_then(|tag| part_attributes(tag, &name, mime.map(|(k, _)| k.as_str())))
        .ok_or(Error::Flat("invalid office:document start tag"))?;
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
    let [meta, settings, fonts, styles, automatic, masters, body] =
        read_flat_parts(xml, &mut reader, inherited.map(|_| remember))?.map(|part| part.raw);
    for prefix in used {
        let ns = if prefix.is_empty() { "xmlns".to_string() } else { format!("xmlns:{prefix}") };
        let _ = write!(root_attrs, " {ns}=\"{}\"", office::URI);
    }
    let part = |kind: &str, content: &[&str]| {
        format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<{prefix}{kind}{root_attrs}>{}</{prefix}{kind}>", content.concat())
    };
    Ok(Some((
        mimetype,
        [
            part("document-content", &[fonts, automatic, body]),
            part("document-styles", &[fonts, styles, automatic, masters]),
            part("document-meta", &[meta]),
            part("document-settings", &[settings]),
        ],
    )))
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

fn read_flat_parts<'i>(
    xml: &'i str,
    reader: &mut OfficeEvents<'_, 'i>,
    mut visit: Option<impl FnMut(&str)>,
) -> Result<[FlatPart<'i>; PARTS.len()], Error> {
    let mut parts = [FlatPart::default(); PARTS.len()];
    let mut open = None;
    while let Some(event) = reader.read().map_err(|_| Error::Flat("cannot read office:document parts"))? {
        match event {
            Event::Start { name, attrs } => {
                if let Some(visit) = &mut visit {
                    visit(&name);
                    for (key, _) in &attrs {
                        visit(key);
                    }
                }
                if reader.depth() == 2 {
                    open = reader.element(&name).and_then(|local| PARTS.iter().position(|&p| p == local)).map(|i| (i, reader.span()));
                }
            }
            Event::End { .. } if reader.depth() == 2 => {
                if let Some((i, start)) = open.take()
                    && parts[i].raw.is_empty()
                {
                    let end = reader.span();
                    let raw = xml.get(start.start..end.end).ok_or(Error::Flat("invalid office:document part span"))?;
                    let inner =
                        if start == end { "" } else { xml.get(start.end..end.start).ok_or(Error::Flat("invalid office:document part span"))? };
                    parts[i] = FlatPart { raw, inner };
                }
            }
            Event::End { .. } if reader.depth() == 1 => return Ok(parts),
            _ => {}
        }
    }
    Err(Error::Flat("incomplete office:document"))
}

#[cfg(test)]
#[test]
fn flat_part_reader_returns_xml_limit_errors() {
    let xml = format!("<office:document xmlns:office='{}'><office:body><office:text/></office:body></office:document>", office::URI);
    let mut reader = OfficeEvents::new(xml.as_bytes(), craft_xml::Limits { max_depth: 2, ..READ_LIMITS }, None);
    assert!(matches!(reader.read().unwrap(), Some(Event::Start { .. })));
    assert!(matches!(read_flat_parts(&xml, &mut reader, None::<fn(&str)>), Err(Error::Flat("cannot read office:document parts"))));
}

#[cfg(test)]
#[test]
fn relocated_namespaces_respect_the_output_budget() {
    let source = BTreeMap::from([("p".to_string(), "urn:source".to_string())]);
    let mut out = String::new();
    let mut budget = r#" xmlns:p="urn:source""#.len() as u64;
    assert_eq!(
        append_scoped(&mut out, "<p:first/><p:second/>", &source, &BTreeMap::new(), &mut budget),
        Err(Error::Flat("too many bytes in relocated namespace declarations"))
    );

    let content = format!("<o:document-content xmlns:o='{}'><o:body/></o:document-content>", office::URI);
    let mut budget = " xmlns=\"\"".len() as u64 - 1;
    assert_eq!(
        flat_document(crate::mime::CHART, &content, "", "", "", Some(office::URI), &mut budget),
        Err(Error::Flat("too many bytes in relocated namespace declarations"))
    );
    budget += 1;
    let flattened = flat_document(crate::mime::CHART, &content, "", "", "", Some(office::URI), &mut budget).unwrap();
    assert!(flattened.starts_with("<office:document xmlns=\"\" "));
    assert_eq!(budget, 0);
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
