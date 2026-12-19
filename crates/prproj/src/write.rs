//! Bounded expand, field patch, and gzip/plain encode for an existing `.prproj`.
//!
//! This is not a greenfield exporter: it only rewrites text of fields that already exist under an
//! `ObjectID` or `ObjectUID`. Unmodeled siblings stay in the XML. Apps decide which fields to
//! change; this module only applies the text.

use std::collections::BTreeMap;
use std::io::Write;
use std::ops::Range;

use flate2::Compression;
use flate2::write::GzEncoder;
use roxmltree::Node;

use crate::Result;
use crate::read::{MAX_COMPRESSED_BYTES, MAX_DOCUMENT_BYTES, MAX_NODES, error, expand_bytes};

/// Which Premiere object key to match when patching a field.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ObjectKey {
    /// `ObjectID` (ClipTrackItem, VideoClip, SubClip, …).
    Id,
    /// `ObjectUID` (Sequence, Media, …).
    Uid,
}

/// One field rewrite: the first descendant named [`FieldPatch::field`] under the first matching object.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FieldPatch<'a> {
    /// ObjectID or ObjectUID.
    pub object: ObjectKey,
    /// The object's id string.
    pub id: &'a str,
    /// Child element name (`Start`, `End`, `FilePath`, `Name`, …).
    pub field: &'a str,
    /// Replacement text (XML-escaped on write).
    pub value: &'a str,
}

/// Expanded Premiere XML kept for round-trip. Never gzip here; [`encode`] compresses on write.
#[derive(Clone, Debug)]
pub struct Source {
    xml: String,
}

impl Source {
    /// Wrap already-expanded UTF-8 Premiere XML (for example a recovery sidecar).
    pub fn from_xml(xml: String) -> Self {
        Self { xml }
    }

    /// UTF-8 `PremiereData` document.
    pub fn xml(&self) -> &str {
        &self.xml
    }

    /// Take the expanded XML.
    pub fn into_xml(self) -> String {
        self.xml
    }
}

/// Gunzip or accept plain XML with the same bounds as [`crate::read`].
pub fn expand(bytes: &[u8]) -> Result<Source> {
    let expanded = expand_bytes(bytes)?;
    let xml = match expanded {
        std::borrow::Cow::Borrowed(b) => std::str::from_utf8(b).map(str::to_owned).map_err(|e| error(e.to_string()))?,
        std::borrow::Cow::Owned(v) => String::from_utf8(v).map_err(|e| error(e.to_string()))?,
    };
    Ok(Source { xml })
}

/// Gzip (or plain) bytes for a `.prproj` file from the expanded source.
pub fn encode(source: &Source, gzip: bool) -> Result<Vec<u8>> {
    if source.xml.len() > MAX_DOCUMENT_BYTES {
        return Err(error("project exceeds 512 MiB limit"));
    }
    if !gzip {
        return Ok(source.xml.as_bytes().to_vec());
    }
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(source.xml.as_bytes()).map_err(|e| error(format!("gzip: {e}")))?;
    let out = encoder.finish().map_err(|e| error(format!("gzip: {e}")))?;
    check_gzip_len(&out)?;
    Ok(out)
}

/// Reject gzip bytes that `expand` / `read` would refuse (64 MiB compressed input).
fn check_gzip_len(out: &[u8]) -> Result<()> {
    if out.len() > MAX_COMPRESSED_BYTES {
        return Err(error("compressed project exceeds 64 MiB input limit"));
    }
    Ok(())
}

/// Patch the first descendant named `field` under the first object with `object`=`id`.
/// Missing objects or fields are left unchanged (`Ok(false)`). Does not invent nodes.
pub fn set_field(source: &mut Source, object: ObjectKey, id: &str, field: &str, value: &str) -> Result<bool> {
    let n = apply_patches(source, &[FieldPatch { object, id, field, value }])?;
    Ok(n > 0)
}

/// Apply many field patches with one parse. Last queued value for a byte range wins. Missing objects/fields are skipped.
pub fn apply_patches(source: &mut Source, patches: &[FieldPatch<'_>]) -> Result<usize> {
    let doc = roxmltree::Document::parse_with_options(&source.xml, roxmltree::ParsingOptions { nodes_limit: MAX_NODES, ..Default::default() })
        .map_err(|e| error(e.to_string()))?;
    let objects = index_xml_objects(&doc);
    let mut queued: BTreeMap<(usize, usize), String> = BTreeMap::new();
    for patch in patches {
        queue_field_patch(&source.xml, &objects, patch, &mut queued)?;
    }
    Ok(apply_patches_once(&mut source.xml, queued))
}

struct XmlObjects<'a, 'input> {
    by_id: BTreeMap<&'a str, Node<'a, 'input>>,
    by_uid: BTreeMap<&'a str, Node<'a, 'input>>,
}

fn index_xml_objects<'a, 'input>(doc: &'a roxmltree::Document<'input>) -> XmlObjects<'a, 'input> {
    let mut by_id = BTreeMap::new();
    let mut by_uid = BTreeMap::new();
    for node in doc.descendants().filter(Node::is_element) {
        if let Some(id) = node.attribute("ObjectID") {
            by_id.entry(id).or_insert(node);
        }
        if let Some(uid) = node.attribute("ObjectUID") {
            by_uid.entry(uid).or_insert(node);
        }
    }
    XmlObjects { by_id, by_uid }
}

fn object_node<'a, 'input>(objects: &XmlObjects<'a, 'input>, key: ObjectKey, id: &str) -> Option<Node<'a, 'input>> {
    match key {
        ObjectKey::Id => objects.by_id.get(id).copied(),
        ObjectKey::Uid => objects.by_uid.get(id).copied(),
    }
}

fn queue_field_patch(xml: &str, objects: &XmlObjects<'_, '_>, patch: &FieldPatch<'_>, patches: &mut BTreeMap<(usize, usize), String>) -> Result<()> {
    let Some(object) = object_node(objects, patch.object, patch.id) else { return Ok(()) };
    // Skip the object itself: descendants() yields it first, and a field name equal to the tag would wipe nested XML.
    let Some(node) = object.descendants().skip(1).find(|n| n.is_element() && n.tag_name().name() == patch.field) else {
        return Ok(());
    };
    match text_patch(xml, node, patch.value)? {
        TextPatch::Change { range, replacement } => {
            patches.insert((range.start, range.end), replacement);
        }
        TextPatch::Unchanged { range } => {
            // Last requested value matches the original: drop any earlier edit for this range.
            patches.remove(&(range.start, range.end));
        }
    }
    Ok(())
}

/// One-pass rebuild: unchanged slices plus replacements, after overlap resolution (last-wins already in the map).
fn apply_patches_once(xml: &mut String, patches: BTreeMap<(usize, usize), String>) -> usize {
    let mut list: Vec<(Range<usize>, String)> = patches.into_iter().map(|((start, end), text)| (start..end, text)).collect();
    list.sort_by(|a, b| a.0.start.cmp(&b.0.start).then(a.0.end.cmp(&b.0.end)));
    let mut kept: Vec<(Range<usize>, String)> = Vec::with_capacity(list.len());
    let mut last_end = 0usize;
    for (range, replacement) in list {
        if range.start < last_end {
            continue;
        }
        last_end = range.end;
        kept.push((range, replacement));
    }
    if kept.is_empty() {
        return 0;
    }
    let applied = kept.len();
    let mut out = String::with_capacity(xml.len());
    let mut cursor = 0usize;
    for (range, replacement) in &kept {
        out.push_str(&xml[cursor..range.start]);
        out.push_str(replacement);
        cursor = range.end;
    }
    out.push_str(&xml[cursor..]);
    *xml = out;
    applied
}

enum TextPatch {
    Change { range: Range<usize>, replacement: String },
    Unchanged { range: Range<usize> },
}

fn text_patch(xml: &str, node: Node<'_, '_>, value: &str) -> Result<TextPatch> {
    let range = node.range();
    let slice = &xml[range.clone()];
    let qname = open_tag_qname(slice)?;
    let open_end = open_tag_end(slice, qname)?;
    let escaped = escape_text(value)?;
    let Some(close_at) = close_tag_start(slice, qname) else {
        // Self-closing: keep attributes from the original open tag (`<Name vendorFlag="keep"/>`).
        let open = &slice[..open_end];
        let open_prefix = open.trim_end_matches('>').trim_end_matches('/').trim_end();
        return Ok(TextPatch::Change { range, replacement: format!("{open_prefix}>{escaped}</{qname}>") });
    };
    if close_at < open_end {
        return Err(error(format!("malformed <{qname}>")));
    }
    let from = range.start + open_end;
    let to = range.start + close_at;
    let text_range = from..to;
    if xml[text_range.clone()] == *escaped {
        return Ok(TextPatch::Unchanged { range: text_range });
    }
    Ok(TextPatch::Change { range: text_range, replacement: escaped })
}

/// Raw open-tag name from source bytes (`Name` or `x:Name`), not the local-only `tag_name().name()`.
fn open_tag_qname(slice: &str) -> Result<&str> {
    let bytes = slice.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() && bytes[i] != b'<' {
        i += 1;
    }
    if i >= bytes.len() || bytes[i] != b'<' {
        return Err(error("malformed element: missing '<'"));
    }
    i += 1;
    let start = i;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'/' || b == b'>' || b.is_ascii_whitespace() {
            break;
        }
        i += 1;
    }
    if start == i {
        return Err(error("malformed element: empty name"));
    }
    std::str::from_utf8(&bytes[start..i]).map_err(|e| error(e.to_string()))
}

/// Index of the real closing tag (`</Name>` / `</x:Name >`), scanned from the end of the element slice so CDATA content cannot match.
fn close_tag_start(slice: &str, qname: &str) -> Option<usize> {
    let bytes = slice.as_bytes();
    if bytes.is_empty() || bytes[bytes.len() - 1] != b'>' {
        return None;
    }
    // Optional whitespace before the final `>`.
    let mut i = bytes.len() - 1;
    while i > 0 {
        i -= 1;
        if !bytes[i].is_ascii_whitespace() {
            break;
        }
    }
    let name_bytes = qname.as_bytes();
    if i + 1 < name_bytes.len() {
        return None;
    }
    let name_start = i + 1 - name_bytes.len();
    if &bytes[name_start..=i] != name_bytes {
        return None;
    }
    if name_start < 2 || bytes[name_start - 1] != b'/' || bytes[name_start - 2] != b'<' {
        return None;
    }
    Some(name_start - 2)
}

/// Index just past the opening tag's `>`, ignoring `>` inside quoted attribute values (`hint="a>b"`).
fn open_tag_end(slice: &str, name: &str) -> Result<usize> {
    let bytes = slice.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() && bytes[i] != b'<' {
        i += 1;
    }
    if i >= bytes.len() {
        return Err(error(format!("malformed <{name}>")));
    }
    let mut quote: Option<u8> = None;
    while i < bytes.len() {
        let b = bytes[i];
        match quote {
            Some(q) if b == q => quote = None,
            Some(_) => {}
            None if b == b'"' || b == b'\'' => quote = Some(b),
            None if b == b'>' => return Ok(i + 1),
            _ => {}
        }
        i += 1;
    }
    Err(error(format!("malformed <{name}>")))
}

/// XML 1.0 Char production: tab, LF, CR, and the remaining Unicode ranges (excluding surrogates).
fn is_xml_char(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\r' | '\u{20}'..='\u{D7FF}' | '\u{E000}'..='\u{FFFD}' | '\u{10000}'..='\u{10FFFF}')
}

fn escape_text(s: &str) -> Result<String> {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        if !is_xml_char(c) {
            return Err(error(format!("forbidden XML character U+{:04X}", c as u32)));
        }
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '\r' => o.push_str("&#13;"),
            c => o.push(c),
        }
    }
    Ok(o)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::read;

    fn fixture() -> &'static str {
        r#"<PremiereData>
<Sequence ObjectUID="parent"><Name>Parent</Name><TrackGroups><TrackGroup><Second ObjectRef="group"/></TrackGroup></TrackGroups></Sequence>
<VideoTrackGroup ObjectID="group"><TrackGroup><FrameRate>8467200000</FrameRate><Tracks><Track ObjectURef="track"/></Tracks></TrackGroup></VideoTrackGroup>
<VideoClipTrack ObjectUID="track"><ClipTrack><Track><Index>0</Index></Track><ClipItems><TrackItems><TrackItem ObjectRef="one"/></TrackItems></ClipItems></ClipTrack></VideoClipTrack>
<VideoClipTrackItem ObjectID="one"><ClipTrackItem><TrackItem><Start>0</Start><End>254016000000</End></TrackItem><SubClip ObjectRef="sub-one"/></ClipTrackItem></VideoClipTrackItem>
<SubClip ObjectID="sub-one"><Name>FIRST.MOV</Name><Clip ObjectRef="clip-one"/></SubClip>
<VideoClip ObjectID="clip-one"><Clip><InPoint>0</InPoint><OutPoint>254016000000</OutPoint><PlaybackSpeed>1</PlaybackSpeed><Source ObjectRef="source-one"/></Clip></VideoClip>
<VideoMediaSource ObjectID="source-one"><MediaSource><Media ObjectURef="media-one"/></MediaSource></VideoMediaSource>
<Media ObjectUID="media-one"><Title>first.mov</Title><FilePath>first.mov</FilePath></Media>
<OrphanCustom ObjectUID="keep-me"><Payload>unmodeled</Payload></OrphanCustom>
</PremiereData>"#
    }

    fn gzip(xml: &[u8]) -> Vec<u8> {
        let mut encoder = GzEncoder::new(Vec::new(), Compression::fast());
        encoder.write_all(xml).unwrap();
        encoder.finish().unwrap()
    }

    fn patch_start_end_path(source: &mut Source) {
        let start = "100";
        let end = "200";
        let path = "relocated.mov";
        assert!(set_field(source, ObjectKey::Id, "one", "Start", start).unwrap());
        assert!(set_field(source, ObjectKey::Id, "one", "End", end).unwrap());
        assert!(set_field(source, ObjectKey::Uid, "media-one", "FilePath", path).unwrap());
        assert!(source.xml().contains(&format!("<Start>{start}</Start>")) && source.xml().contains(&format!("<End>{end}</End>")));
        assert!(source.xml().contains(&format!("<FilePath>{path}</FilePath>")));
        assert!(source.xml().contains("OrphanCustom") && source.xml().contains("unmodeled"));
    }

    fn reopen_sees_patches(bytes: &[u8]) {
        let mut report = crate::Report::default();
        let doc = read(bytes, None, &mut report).unwrap();
        let item = &doc.sequences[0].tracks[0].items[0];
        assert_ne!(item.start.0, 0, "patched Start must differ from the fixture");
        assert_eq!(item.start.0, 100);
        assert_eq!(item.end.0, 200);
        assert_eq!(item.media_path.as_deref(), Some("relocated.mov"));
    }

    #[test]
    fn plain_round_trip_patch_survives_read_and_keeps_unknown_xml() {
        let mut source = expand(fixture().as_bytes()).unwrap();
        patch_start_end_path(&mut source);
        let bytes = encode(&source, false).unwrap();
        assert!(!bytes.starts_with(&[0x1f, 0x8b]));
        assert!(std::str::from_utf8(&bytes).unwrap().contains("OrphanCustom"));
        reopen_sees_patches(&bytes);
    }

    #[test]
    fn gzip_round_trip_patch_survives_read_and_keeps_unknown_xml() {
        let gz_in = gzip(fixture().as_bytes());
        let mut source = expand(&gz_in).unwrap();
        patch_start_end_path(&mut source);
        let bytes = encode(&source, true).unwrap();
        assert!(bytes.starts_with(&[0x1f, 0x8b]));
        let again = expand(&bytes).unwrap();
        assert!(again.xml().contains("OrphanCustom") && again.xml().contains("unmodeled"));
        reopen_sees_patches(&bytes);
    }

    #[test]
    fn text_patch_ignores_greater_than_inside_quoted_attributes() {
        let xml = r#"<PremiereData><Sequence ObjectUID="s"><Name hint="a>b">Parent</Name></Sequence></PremiereData>"#;
        let mut source = expand(xml.as_bytes()).unwrap();
        assert!(set_field(&mut source, ObjectKey::Uid, "s", "Name", "Renamed").unwrap());
        assert!(source.xml().contains(r#"<Name hint="a>b">Renamed</Name>"#), "{}", source.xml());
        assert!(roxmltree::Document::parse(source.xml()).is_ok(), "patched XML must still parse");
        assert_eq!(open_tag_end(r#"<Name hint='x>y'>T</Name>"#, "Name").unwrap(), r#"<Name hint='x>y'>"#.len());
    }

    #[test]
    fn text_patch_keeps_attributes_when_expanding_self_closing_fields() {
        let xml = r#"<PremiereData><Sequence ObjectUID="s"><Name vendorFlag="keep"/></Sequence></PremiereData>"#;
        let mut source = expand(xml.as_bytes()).unwrap();
        assert!(set_field(&mut source, ObjectKey::Uid, "s", "Name", "Renamed").unwrap());
        assert!(source.xml().contains(r#"<Name vendorFlag="keep">Renamed</Name>"#), "{}", source.xml());
    }

    #[test]
    fn missing_object_or_field_is_skipped() {
        let mut source = expand(fixture().as_bytes()).unwrap();
        assert!(!set_field(&mut source, ObjectKey::Id, "no-such", "Start", "1").unwrap());
        assert!(!set_field(&mut source, ObjectKey::Id, "one", "NoSuchField", "1").unwrap());
        assert!(source.xml().contains("<Start>0</Start>"));
    }

    #[test]
    fn check_gzip_len_rejects_over_compressed_cap() {
        let over = vec![0u8; MAX_COMPRESSED_BYTES + 1];
        assert!(check_gzip_len(&over).is_err());
        assert!(check_gzip_len(&over[..MAX_COMPRESSED_BYTES]).is_ok());
    }

    #[test]
    fn apply_patches_last_value_can_restore_original() {
        let xml = r#"<PremiereData><Sequence ObjectUID="s"><Name>A</Name></Sequence></PremiereData>"#;
        let mut source = expand(xml.as_bytes()).unwrap();
        let n = apply_patches(
            &mut source,
            &[
                FieldPatch { object: ObjectKey::Uid, id: "s", field: "Name", value: "B" },
                FieldPatch { object: ObjectKey::Uid, id: "s", field: "Name", value: "A" },
            ],
        )
        .unwrap();
        assert_eq!(n, 0, "restoring the original should drop the earlier edit");
        assert!(source.xml().contains("<Name>A</Name>"), "{}", source.xml());
    }

    #[test]
    fn text_patch_uses_real_close_tag_not_cdata_lookalike() {
        let xml = r#"<PremiereData><Sequence ObjectUID="s"><Name><![CDATA[x </Name> y]]></Name ></Sequence></PremiereData>"#;
        let mut source = expand(xml.as_bytes()).unwrap();
        assert!(set_field(&mut source, ObjectKey::Uid, "s", "Name", "New").unwrap());
        assert!(source.xml().contains("<Name>New</Name >") || source.xml().contains("<Name>New</Name>"), "{}", source.xml());
        assert!(roxmltree::Document::parse(source.xml()).is_ok(), "patched XML must still parse: {}", source.xml());
    }

    #[test]
    fn text_patch_preserves_prefixed_close_tag() {
        let xml = r#"<PremiereData xmlns:x="urn:test"><Sequence ObjectUID="s"><x:Name>Parent</x:Name></Sequence></PremiereData>"#;
        let mut source = expand(xml.as_bytes()).unwrap();
        assert!(set_field(&mut source, ObjectKey::Uid, "s", "Name", "Renamed").unwrap());
        assert!(source.xml().contains("<x:Name>Renamed</x:Name>"), "{}", source.xml());
        assert!(roxmltree::Document::parse(source.xml()).is_ok(), "{}", source.xml());
    }

    #[test]
    fn field_matching_object_tag_does_not_wipe_object() {
        let xml = r#"<PremiereData><Sequence ObjectUID="s"><Name>Keep</Name><Nested/></Sequence></PremiereData>"#;
        let mut source = expand(xml.as_bytes()).unwrap();
        assert!(!set_field(&mut source, ObjectKey::Uid, "s", "Sequence", "wiped").unwrap());
        assert!(source.xml().contains("<Name>Keep</Name>") && source.xml().contains("<Nested/>"), "{}", source.xml());
    }

    #[test]
    fn escape_preserves_carriage_return_as_character_reference() {
        let xml = r#"<PremiereData><Sequence ObjectUID="s"><Name>A</Name></Sequence></PremiereData>"#;
        let mut source = expand(xml.as_bytes()).unwrap();
        assert!(set_field(&mut source, ObjectKey::Uid, "s", "Name", "x\ry").unwrap());
        assert!(source.xml().contains("&#13;"), "{}", source.xml());
        let doc = roxmltree::Document::parse(source.xml()).unwrap();
        let name = doc.descendants().find(|n| n.is_element() && n.tag_name().name() == "Name").unwrap();
        assert_eq!(name.text(), Some("x\ry"));
    }

    #[test]
    fn forbidden_xml_char_leaves_source_unchanged() {
        let xml = r#"<PremiereData><Sequence ObjectUID="s"><Name>A</Name></Sequence></PremiereData>"#;
        let mut source = expand(xml.as_bytes()).unwrap();
        let before = source.xml().to_string();
        assert!(set_field(&mut source, ObjectKey::Uid, "s", "Name", "a\0b").is_err());
        assert_eq!(source.xml(), before);
    }
}
