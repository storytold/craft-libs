//! Forward-only package events for applications that can consume graph records as they arrive.
pub use quick_xml::events::Event;
use quick_xml::{
    NsReader,
    name::{QName, ResolveResult},
};
use std::io::{self, BufRead, Read};

#[derive(Clone, Copy, Debug)]
/// Admission budgets for forward XML parsing.
pub struct Limits {
    /// Maximum size of the entire encoded document.
    pub bytes: u64,
    /// Maximum scratch bytes for one XML token.
    pub event_bytes: usize,
    /// Maximum XML nodes visited.
    pub nodes: u32,
}
impl Default for Limits {
    fn default() -> Self {
        Self { bytes: super::MAX_SBS_BYTES, event_bytes: super::MAX_SBS_BYTES as usize, nodes: super::MAX_XML_NODES }
    }
}

/// Limits the scratch allocation of a single XML token as well as total bytes. Both limits apply while reading.
struct Input<R> {
    inner: R,
    total: u64,
    event: usize,
}
impl<R: BufRead> Read for Input<R> {
    fn read(&mut self, dst: &mut [u8]) -> io::Result<usize> {
        let buf = self.fill_buf()?;
        let n = buf.len().min(dst.len());
        dst[..n].copy_from_slice(&buf[..n]);
        self.consume(n);
        Ok(n)
    }
}
impl<R: BufRead> BufRead for Input<R> {
    fn fill_buf(&mut self) -> io::Result<&[u8]> {
        let buf = self.inner.fill_buf()?;
        let n = buf.len().min(self.event).min(usize::try_from(self.total).unwrap_or(usize::MAX));
        if n == 0 && !buf.is_empty() {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "SBS input or XML event exceeds its byte budget"));
        }
        Ok(&buf[..n])
    }
    fn consume(&mut self, n: usize) {
        self.inner.consume(n);
        self.total -= n as u64;
        self.event -= n;
    }
}

fn invalid(why: impl std::fmt::Display) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, why.to_string())
}

fn validate_reference(name: &str) -> io::Result<()> {
    if quick_xml::escape::resolve_xml_entity(name).is_some() {
        return Ok(());
    }
    let value = if let Some(hex) = name.strip_prefix("#x") {
        (!hex.is_empty() && hex.bytes().all(|b| b.is_ascii_hexdigit())).then(|| u32::from_str_radix(hex, 16).ok()).flatten()
    } else {
        name.strip_prefix('#')
            .filter(|digits| !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()))
            .and_then(|digits| digits.parse().ok())
    };
    if value.and_then(char::from_u32).is_some_and(craft_xml::is_xml_char) { Ok(()) } else { Err(invalid("invalid XML reference")) }
}

/// An XML declaration has an ordered set of quoted fields separated by XML whitespace.
fn declaration_field<'a>(text: &mut &'a str, name: &str) -> Option<&'a str> {
    let field = text.trim_ascii_start();
    if field.len() == text.len() {
        return None;
    }
    let quoted = field.strip_prefix(name)?.trim_ascii_start().strip_prefix('=')?.trim_ascii_start();
    let quote = quoted.chars().next().filter(|ch| matches!(ch, '\'' | '"'))?;
    let (value, rest) = quoted.strip_prefix(quote)?.split_once(quote)?;
    *text = rest;
    Some(value)
}

fn validate_declaration(text: &str) -> io::Result<()> {
    let mut fields = text.strip_prefix("xml").ok_or_else(|| invalid("invalid XML declaration"))?;
    let version = declaration_field(&mut fields, "version").and_then(|v| v.strip_prefix("1."));
    if !version.is_some_and(|v| !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit())) {
        return Err(invalid("invalid XML declaration version"));
    }
    if let Some(name) = declaration_field(&mut fields, "encoding")
        && !(name.starts_with(|c: char| c.is_ascii_alphabetic())
            && name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-')))
    {
        return Err(invalid("invalid XML declaration encoding"));
    }
    if let Some(value) = declaration_field(&mut fields, "standalone")
        && !matches!(value, "yes" | "no")
    {
        return Err(invalid("invalid XML standalone value"));
    }
    if !fields.trim_ascii().is_empty() {
        return Err(invalid("unexpected XML declaration field"));
    }
    Ok(())
}

fn validate_name(name: QName<'_>, binding: ResolveResult<'_>) -> io::Result<()> {
    let name = std::str::from_utf8(name.as_ref()).map_err(invalid)?;
    let mut parts = name.split(':');
    if !parts.next().is_some_and(craft_xml::is_name)
        || parts.next().is_some_and(|local| !craft_xml::is_name(local))
        || parts.next().is_some()
        || matches!(binding, ResolveResult::Unknown(_))
    {
        return Err(invalid("invalid or unbound qualified XML name"));
    }
    Ok(())
}

/// Visit the original, borrowed events in order. The reader retains one bounded event and the open
/// element names. The visitor can copy, index or spool its own records, or return an error to stop.
pub fn visit<R: BufRead>(source: R, limits: Limits, mut visitor: impl FnMut(Event<'_>) -> io::Result<()>) -> io::Result<()> {
    let mut xml = NsReader::from_reader(Input { inner: source, total: limits.bytes, event: limits.event_bytes });
    xml.config_mut().check_comments = true;
    let mut data = Vec::new();
    let mut depth = 0u32;
    let mut seen = false;
    let mut nodes = 0u32;
    let mut at_start = true;
    loop {
        xml.get_mut().event = limits.event_bytes;
        data.clear();
        let event = xml.read_event_into(&mut data).map_err(invalid)?;
        let text = std::str::from_utf8(&event).map_err(invalid)?;
        if !text.chars().all(craft_xml::is_xml_char) {
            return Err(invalid("invalid literal XML character"));
        }
        match &event {
            Event::Start(e) | Event::Empty(e) => {
                let name = e.name();
                validate_name(name, xml.resolver().resolve_element(name).0)?;
                if depth == 0 {
                    if seen || e.local_name().as_ref() != b"package" {
                        return Err(invalid("expected one SBS package root"));
                    }
                    seen = true;
                }
                let mut expanded = std::collections::HashSet::new();
                for attr in e.attributes() {
                    let attr = attr.map_err(invalid)?;
                    let (namespace, local) = xml.resolver().resolve_attribute(attr.key);
                    if attr.key.as_namespace_binding().is_none()
                        && let ResolveResult::Bound(uri) = &namespace
                        && !expanded.insert((uri.0, local.into_inner()))
                    {
                        return Err(invalid("duplicate expanded XML attribute name"));
                    }
                    validate_name(attr.key, namespace)?;
                    if attr.value.contains(&b'<') {
                        return Err(invalid("literal '<' in XML attribute value"));
                    }
                    if attr.value.contains(&b'&') {
                        for part in attr.value.split(|&b| b == b'&').skip(1) {
                            let end = part.iter().position(|&b| b == b';').ok_or_else(|| invalid("unclosed XML reference"))?;
                            validate_reference(std::str::from_utf8(&part[..end]).map_err(invalid)?)?;
                        }
                    }
                }
                if matches!(event, Event::Start(_)) {
                    depth = depth.checked_add(1).ok_or_else(|| invalid("XML nesting overflow"))?;
                }
            }
            Event::End(_) => depth = depth.checked_sub(1).ok_or_else(|| invalid("unexpected closing element"))?,
            Event::Decl(_) if !at_start => return Err(invalid("misplaced XML declaration")),
            Event::Decl(_) => validate_declaration(text)?,
            Event::GeneralRef(reference) if depth != 0 => validate_reference(std::str::from_utf8(reference).map_err(invalid)?)?,
            Event::DocType(_) => return Err(invalid("SBS document types are disabled")),
            Event::Text(t) if depth == 0 && !t.iter().all(u8::is_ascii_whitespace) => return Err(invalid("text outside the SBS package")),
            Event::CData(_) | Event::GeneralRef(_) if depth == 0 => return Err(invalid("content outside the SBS package")),
            Event::Eof => return if seen && depth == 0 { Ok(()) } else { Err(invalid("incomplete SBS package")) },
            _ => {}
        }
        if !matches!(event, Event::End(_) | Event::Decl(_)) {
            nodes = nodes.checked_add(1).filter(|n| *n <= limits.nodes).ok_or_else(|| invalid("SBS node budget exceeded"))?;
        }
        at_start = false;
        visitor(event)?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::PackageDocument;
    use craft_zip::{Compression, SeekableArchive, SeekableLimits, Writer};
    use std::io::{BufReader, Cursor};

    #[test]
    fn a_large_embedded_resource_accepted_by_the_dom_also_streams() {
        let encoded = "AAAA".repeat((2 << 20) + 1);
        let xml = format!("<package><resource><data>{encoded}</data></resource></package>");
        let doc = PackageDocument::parse(xml.as_bytes()).unwrap();
        let expected = doc.root().descendants().find(|n| n.has_tag_name("data")).unwrap().text().unwrap();
        let mut len = 0;
        visit(xml.as_bytes(), Limits::default(), |event| {
            if let Event::Text(text) = event {
                len += text.len();
            }
            Ok(())
        })
        .unwrap();
        assert_eq!(len, expected.len());
    }

    #[test]
    fn namespace_bindings_are_scoped_and_checked_before_visiting() {
        for (xml, visited_before_error) in [
            ("<p:package xmlns:p='urn:test' xml:lang='en'><p:a xmlns:p='urn:inner'/><p:b/></p:package>", None),
            ("<package xmlns='urn:sbs'><a x='ok'/></package>", None),
            ("<p:package/>", Some(0)),
            ("<package p:a='x'/>", Some(0)),
            ("<package><a xmlns:p='urn:t'/><p:b/></package>", Some(2)),
            ("<package xmlns:p='urn:t' xmlns:q='urn:t' p:a='x' q:a='y'/>", Some(0)),
        ] {
            let valid = visited_before_error.is_none();
            assert_eq!(PackageDocument::parse(xml.as_bytes()).is_ok(), valid, "{xml}");
            let mut visited = 0;
            let streamed = visit(xml.as_bytes(), Limits::default(), |event| {
                if matches!(event, Event::Start(_) | Event::Empty(_)) {
                    visited += 1;
                }
                Ok(())
            });
            assert_eq!(streamed.is_ok(), valid, "{xml}");
            if let Some(expected) = visited_before_error {
                assert_eq!(visited, expected, "{xml}");
            }
        }
    }

    #[test]
    fn archive_round_trip_keeps_typed_ports_and_the_last_connection() {
        use std::fmt::Write;
        let mut source = String::from("<package><graph>");
        for n in 0..300 {
            write!(source, "<node id='{n}'><port name='mask_{n}' type='grayscale'/></node>").unwrap();
        }
        let topology: Vec<_> = (1..300).map(|i| ((i - 1) / 2, i, format!("mask_{i}"))).collect();
        for (from, to, port) in &topology {
            write!(source, "<edge from='{from}' to='{to}' port='{port}'/>").unwrap();
        }
        source.push_str("</graph></package>");
        let mut zip = Writer::new();
        zip.add_with("graph.sbs", Compression::Stored, |sink| {
            let mut writer = quick_xml::Writer::new(sink);
            visit(source.as_bytes(), Limits::default(), |event| writer.write_event(event))
        })
        .unwrap();
        let archive = zip.finish().unwrap();
        let limits = SeekableLimits { max_entries: 2, max_metadata_bytes: 1 << 20, max_total_bytes: 1 << 20 };
        let mut zip = SeekableArchive::open(Cursor::new(archive), limits).unwrap();
        let entry = zip.open_entry("graph.sbs", 1 << 20).unwrap().unwrap();
        let mut copy = quick_xml::Writer::new(Vec::new());
        visit(BufReader::with_capacity(17, entry), Limits::default(), |event| copy.write_event(event)).unwrap();
        let bytes = copy.into_inner();
        let dom = PackageDocument::parse(&bytes).unwrap();
        let records: Vec<_> = dom.root().descendants().filter(|n| n.has_tag_name("port")).collect();
        assert_eq!(records.len(), 300);
        let edges: Vec<_> = dom.root().descendants().filter(|n| n.has_tag_name("edge")).collect();
        let reopened: Vec<_> = edges
            .iter()
            .map(|n| {
                (
                    n.attribute("from").unwrap().parse::<i32>().unwrap(),
                    n.attribute("to").unwrap().parse::<i32>().unwrap(),
                    n.attribute("port").unwrap().to_owned(),
                )
            })
            .collect();
        assert_eq!(reopened, topology);
        let edge = edges.last().unwrap();
        assert_eq!(records.last().unwrap().attribute("name"), edge.attribute("port"));
        assert_eq!(records.last().unwrap().attribute("type"), Some("grayscale"));
        assert_eq!(source.as_bytes(), bytes);
    }

    #[test]
    fn rejects_partial_and_over_budget_streams_before_publishing_a_record() {
        assert!(
            visit(
                br#"<?xml version="1.0"?><package><node name="a&amp;b">&#x1F642;&#65;&lt;</node></package>"#.as_slice(),
                Limits::default(),
                |_| Ok(())
            )
            .is_ok()
        );
        for invalid in [
            "<?xml?><package/>",
            "<?xml version='2'?><package/>",
            "<?xml version='1.0' standalone='maybe'?><package/>",
            "<?xml version='1.0' standalone='yes' encoding='UTF-8'?><package/>",
            "<?xml version='1.0'encoding='UTF-8'?><package/>",
            "<?xml version='1.0' encoding='1bad'?><package/>",
            "<package>\u{1}</package>",
            "<package><!--\u{1}--></package>",
            "<package attr='<'/>",
            "<package><?xml version='1.0'?></package>",
            "<package><1bad/></package>",
            "<package>&missing;</package>",
            "<package a='&#0;'/>",
            "<package><node>",
            "<package/><package/>",
            "<!DOCTYPE package><package/>",
            "<package x='1' x='2'/>",
        ] {
            assert!(visit(invalid.as_bytes(), Limits::default(), |_| Ok(())).is_err(), "{invalid:?}");
        }
        let valid = "<?xml\tversion = '1.0' encoding='UTF-8' standalone='no'?><package a='&lt;'> \t\r\n🙂</package>";
        let mut writer = quick_xml::Writer::new(Vec::new());
        visit(valid.as_bytes(), Limits::default(), |e| writer.write_event(e)).unwrap();
        assert_eq!(writer.into_inner(), valid.as_bytes());
        for limits in
            [Limits { event_bytes: 7, ..Default::default() }, Limits { bytes: 12, ..Default::default() }, Limits { nodes: 1, ..Default::default() }]
        {
            assert!(visit("<package><record/></package>".as_bytes(), limits, |_| Ok(())).is_err());
        }
    }
}
