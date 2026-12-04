//! Finding one element in XML text by its bytes, without building a tree.

use crate::{Event, Options};

/// The first element `<tag …>…</tag>` (or `<tag …/>`) in `xml` that starts outside a CDATA
/// section, as `(start, end, inner)`: `xml[start..end]` is the whole element and `inner` the raw
/// text between its start and end tags (empty for `<tag/>`), not unescaped.
///
/// `tag` is matched as written, prefix included. A start tag must be `<tag` followed by `>`,
/// `/` or XML whitespace, so `<dc:title` does not match `<dc:titleX>`. The start tag ends at the
/// first `>` outside a quoted attribute value. The element ends at the
/// first `</tag>` after its start tag; elements of the same name nested inside it are not
/// counted. Neither the start tag nor the end tag is taken from inside a CDATA section, so a
/// section that quotes markup (`<![CDATA[<dc:title>x</dc:title>]]>`) is skipped.
///
/// CDATA sections are found with [`Options::events`] at the default options, only when `xml`
/// holds `<![CDATA[`. If that reader stops at an error, the sections before the error are
/// skipped and text after it is searched as plain text.
pub fn find_element<'a>(xml: &'a str, tag: &str) -> Option<(usize, usize, &'a str)> {
    let open = format!("<{tag}");
    let mut from = xml.find(&open)?;
    let mut cdata = Vec::new();
    if xml.contains("<![CDATA[") {
        let mut events = Options::default().events(xml.as_bytes());
        while let Ok(Some(event)) = events.next() {
            if matches!(event, Event::CData(_)) {
                cdata.push(events.span());
            }
        }
    }
    let mut cdata = cdata.into_iter().peekable();
    let mut find_markup = |mut from: usize, token: &str| loop {
        let at = xml[from..].find(token)? + from;
        while cdata.peek().is_some_and(|span| span.end <= at) {
            cdata.next();
        }
        match cdata.peek() {
            Some(span) if span.contains(&at) => from = span.end,
            _ => return Some(at),
        }
    };
    while let Some(i) = find_markup(from, &open) {
        let after = xml[i + open.len()..].chars().next();
        if matches!(after, Some('>' | ' ' | '/' | '\n' | '\r' | '\t')) {
            let gt = start_tag_end(xml, i)?;
            if xml[..gt].ends_with('/') {
                return Some((i, gt + 1, ""));
            }
            let close = format!("</{tag}>");
            let c = find_markup(gt, &close)?;
            return Some((i, c + close.len(), &xml[gt + 1..c]));
        }
        from = i + open.len();
    }
    None
}

/// The index of the `>` that ends the start tag at `from`, skipping any `>` inside a single- or
/// double-quoted attribute value.
fn start_tag_end(xml: &str, from: usize) -> Option<usize> {
    let mut quote = None;
    for (at, b) in xml.bytes().enumerate().skip(from) {
        match (quote, b) {
            (Some(q), _) if b == q => quote = None,
            (Some(_), _) => {}
            (None, b'\'' | b'"') => quote = Some(b),
            (None, b'>') => return Some(at),
            _ => {}
        }
    }
    None
}
