/// Length → points.
pub(super) fn length(v: &str) -> Option<f32> {
    let v = v.trim().to_ascii_lowercase();
    let num = |s: &str| s.trim().parse::<f32>().ok().filter(|x| x.is_finite());
    if let Some(n) = v.strip_suffix("pt") {
        num(n)
    } else if let Some(n) = v.strip_suffix("in") {
        num(n).map(|x| x * 72.0)
    } else if let Some(n) = v.strip_suffix("cm") {
        num(n).map(|x| x * 72.0 / 2.54)
    } else if let Some(n) = v.strip_suffix("mm") {
        num(n).map(|x| x * 72.0 / 25.4)
    } else if let Some(n) = v.strip_suffix("pc") {
        num(n).map(|x| x * 12.0)
    } else if let Some(n) = v.strip_suffix("px") {
        num(n).map(|x| x * 0.75)
    } else {
        num(&v)
    }
}

pub(super) type Attrs = Vec<(String, String)>;

pub(super) fn get<'a>(a: &'a Attrs, k: &str) -> Option<&'a str> {
    a.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str())
}

pub(super) fn local(q: &str) -> &str {
    q.rsplit(':').next().unwrap_or(q)
}

pub(super) enum Ev {
    Start(String, Attrs),
    End(String),
    Text(String),
}

/// No limit but the input's own size (each part is at most a package entry).
const LIMITS: craft_xml::Limits = craft_xml::Limits {
    max_input: usize::MAX,
    max_depth: usize::MAX,
    max_nodes: usize::MAX,
    max_elements: usize::MAX,
    max_attrs: usize::MAX,
    max_attrs_total: usize::MAX,
};

/// Stream XML events (empty elements become start + end). Malformed XML ends the stream.
pub(super) fn events(xml: &[u8], mut f: impl FnMut(Ev)) {
    events_at(xml, |ev, _| f(ev));
}

/// [`events`], each with the byte range of `xml` its markup takes (an empty element's start
/// and end both take the whole element).
pub(super) fn events_at(xml: &[u8], mut f: impl FnMut(Ev, (usize, usize))) {
    // Names and attributes as written, and at most 128 attributes kept per element.
    let opts = craft_xml::Options::default().with_limits(LIMITS);
    let mut events = opts.events(xml);
    // Malformed XML ends the stream.
    while let Ok(Some(ev)) = events.next() {
        let span = events.span();
        let at = (span.start, span.end);
        match ev {
            craft_xml::Event::Start { name, mut attrs } => {
                attrs.truncate(128);
                f(Ev::Start(name, attrs), at)
            }
            craft_xml::Event::End { name } => f(Ev::End(name), at),
            craft_xml::Event::Text(t) | craft_xml::Event::CData(t) => f(Ev::Text(t), at),
            _ => {}
        }
    }
}

/// `xml` as it is when it is one well-formed document, else written again from what [`events`]
/// reads of it. Markup kept from a part is saved back as its bytes, so damage the reader reads
/// past (an `&` that starts no reference, an end tag missing or out of place, a part cut short)
/// would otherwise leave a saved file no other program opens. The new markup leaves out comments,
/// processing instructions and names and characters XML doesn't allow.
pub(super) fn mended(xml: &[u8]) -> std::borrow::Cow<'_, [u8]> {
    if well_formed(xml) { std::borrow::Cow::Borrowed(xml) } else { std::borrow::Cow::Owned(rewritten(xml).into_bytes()) }
}

/// Whether `xml` reads as one XML document. A strict read lets through a character XML doesn't
/// allow (XML 1.0 (Fifth Edition) §2.2) and a `<` in an attribute value (§2.3), a comment with `--` in it
/// (§2.5) and an XML declaration past the start (§2.8), so those are looked for here.
fn well_formed(xml: &[u8]) -> bool {
    let mut events = craft_xml::Options::default().with_limits(LIMITS).strict().events(xml);
    let allowed = |s: &str| s.chars().all(craft_xml::is_xml_char);
    let mut root = false;
    let mut read = 0;
    loop {
        let event = events.next();
        // The reader passes over a declaration without an event.
        let end = if matches!(event, Ok(None)) { xml.len() } else { events.span().start };
        if xml.get(read.max(1)..end).is_some_and(|passed| passed.windows(5).any(|w| w == b"<?xml")) {
            return false;
        }
        read = events.span().end;
        let sound = match event {
            Ok(Some(craft_xml::Event::Start { name, attrs })) => {
                root = true;
                let tag = xml.get(events.span()).unwrap_or_default();
                craft_xml::is_name(&name) && !tag.iter().skip(1).any(|b| *b == b'<') && attrs.iter().all(|(k, v)| craft_xml::is_name(k) && allowed(v))
            }
            Ok(Some(craft_xml::Event::Text(t) | craft_xml::Event::CData(t))) => allowed(&t),
            Ok(Some(craft_xml::Event::Comment(t))) => allowed(&t) && !t.contains("--") && !t.ends_with('-'),
            Ok(Some(_)) => true,
            Ok(None) => return root,
            Err(_) => false,
        };
        if !sound {
            return false;
        }
    }
}

/// What a lenient read makes of `xml`, as a well-formed document. An end tag closes the nearest
/// open element of its name, with those left open inside it; one that names no open element is
/// left out. One of a part's own container with another still open in it (`office:text`) ends
/// only what is open in that one, so what follows is still read.
fn rewritten(xml: &[u8]) -> String {
    let mut events = craft_xml::Options::default().with_limits(LIMITS).events(xml);
    let mut out = String::from(craft_xml::DECL);
    let mut open = Open::default();
    // Whether the next end event is the one an empty element comes with.
    let mut empty = false;
    let mut root = false;
    while let Ok(Some(ev)) = events.next() {
        let tag = xml.get(events.span()).unwrap_or_default();
        match ev {
            // One root element: what follows it is no part of the document.
            craft_xml::Event::Start { .. } if root && open.names.is_empty() => break,
            craft_xml::Event::Start { name, attrs } => {
                empty = tag.ends_with(b"/>");
                if !craft_xml::is_name(&name) {
                    continue;
                }
                root = true;
                out.push('<');
                out.push_str(&name);
                open.declare(&attrs);
                let mut seen = std::collections::HashSet::new();
                for (k, v) in attrs.iter().filter(|(k, _)| craft_xml::is_name(k)) {
                    if seen.insert(open.expanded(k)) {
                        out.extend([" ", k, "=\"", &craft_xml::esc_attr(v), "\""]);
                    }
                }
                out.push_str(if empty { "/>" } else { ">" });
                if empty {
                    open.undeclare();
                } else {
                    open.push(name);
                }
            }
            craft_xml::Event::End { .. } if std::mem::take(&mut empty) => {}
            craft_xml::Event::End { .. } => {
                let name = String::from_utf8_lossy(tag).trim_start_matches("</").trim_end_matches('>').trim_end().to_string();
                let containers = open.names.iter().take(CONTAINERS).take_while(|n| n.starts_with("office:")).count();
                if open.count.get(&name) == Some(&1) && open.names.iter().take(containers.saturating_sub(1)).any(|n| *n == name) {
                    while open.names.len() > containers {
                        open.close(&mut out);
                    }
                } else if open.count.get(&name).is_some_and(|n| *n > 0) {
                    while open.close(&mut out).is_some_and(|closed| closed != name) {}
                }
            }
            craft_xml::Event::Text(t) | craft_xml::Event::CData(t) if !open.names.is_empty() => craft_xml::push_esc(&mut out, &t),
            _ => {}
        }
    }
    while open.close(&mut out).is_some() {}
    out
}

/// Most `office:` elements that hold one another around a part's contents: the root,
/// `office:body` and `office:text`.
const CONTAINERS: usize = 3;

/// The elements [`rewritten`] has open, and how many of each name: an end tag that names none of
/// them is known without a search.
#[derive(Default)]
struct Open {
    names: Vec<String>,
    count: std::collections::HashMap<String, usize>,
    /// The prefixes each open element declares, and those of the start tag being read.
    declared: Vec<Vec<String>>,
    /// The namespaces each prefix is bound to, the innermost last, as their places in `uris`.
    bound: std::collections::HashMap<String, Vec<usize>>,
    uris: std::collections::HashMap<String, usize>,
}

impl Open {
    /// Binds the prefixes a start tag's attributes declare.
    fn declare(&mut self, attrs: &Attrs) {
        let mut own = std::collections::BTreeSet::new();
        for (k, uri) in attrs {
            if let Some(prefix) = k.strip_prefix("xmlns:").filter(|_| craft_xml::is_name(k))
                && own.insert(prefix.to_string())
            {
                let next = self.uris.len();
                let id = *self.uris.entry(uri.clone()).or_insert(next);
                self.bound.entry(prefix.to_string()).or_default().push(id);
            }
        }
        self.declared.push(own.into_iter().collect());
    }

    /// Ends the scope of the last [`Self::declare`].
    fn undeclare(&mut self) {
        for prefix in self.declared.pop().unwrap_or_default() {
            if let Some(ids) = self.bound.get_mut(&prefix) {
                ids.pop();
            }
        }
    }

    /// Attribute name `k` as its namespace and local name: two prefixes of one namespace name the
    /// same attribute. One with no prefix, or an undeclared one, is only itself.
    fn expanded<'a>(&self, k: &'a str) -> (Option<usize>, &'a str) {
        let named = k.split_once(':').and_then(|(prefix, local)| Some((Some(*self.bound.get(prefix)?.last()?), local)));
        named.unwrap_or((None, k))
    }

    fn push(&mut self, name: String) {
        *self.count.entry(name.clone()).or_default() += 1;
        self.names.push(name);
    }

    /// Writes the innermost open element's end tag. Its name, or `None` when none is open.
    fn close(&mut self, out: &mut String) -> Option<String> {
        let name = self.names.pop()?;
        self.undeclare();
        if let Some(n) = self.count.get_mut(&name) {
            *n -= 1;
        }
        out.extend(["</", &name, ">"]);
        Some(name)
    }
}

/// Most events, and bytes, [`holds_words`] looks at: an element still open past them counts as
/// holding words (an empty one LibreOffice writes is a handful of events).
pub(super) const LOOK_EVENTS: usize = 64;
pub(super) const LOOK_BYTES: usize = 4096;

#[cfg(test)]
thread_local! {
    /// What [`holds_words`] has looked at on this thread: how many elements it looked into, and
    /// the most bytes and the most events it looked at in one (tests: each element is looked into
    /// only so far).
    pub(super) static LOOKED: std::cell::Cell<[usize; 3]> = const { std::cell::Cell::new([0; 3]) };
}

/// Whether the element whose start tag ends at `from` in `xml` holds any words before its end,
/// read as [`events`] reads them: text, CDATA or a reference that isn't only whitespace (comments
/// and processing instructions hold none). Any end at its own depth ends it, as in [`events`].
/// `true` when that can't be told within [`LOOK_EVENTS`] events and [`LOOK_BYTES`] bytes, or
/// the markup is malformed, so nothing in it is taken for empty unread.
pub(super) fn holds_words(xml: &[u8], from: usize) -> bool {
    let Some(rest) = xml.get(from..from.saturating_add(LOOK_BYTES).min(xml.len())) else { return true };
    #[cfg(test)]
    LOOKED.with(|l| {
        let [n, bytes, events] = l.get();
        l.set([n.saturating_add(1), bytes.max(rest.len()), events]);
    });
    // The reader skips an end tag with nothing open, so the contents are read inside a stand-in
    // start tag, which the element's own end (any end at its depth) closes.
    const OPEN: &[u8] = b"<_>";
    let mut wrapped = Vec::with_capacity(OPEN.len().saturating_add(rest.len()));
    wrapped.extend_from_slice(OPEN);
    wrapped.extend_from_slice(rest);
    // An unknown entity is an error rather than left out, so that it counts as words.
    let opts = craft_xml::Options { unknown_entity: craft_xml::UnknownEntity::Error, ..craft_xml::Options::default().with_limits(LIMITS) };
    let mut r = opts.events(&wrapped);
    if !matches!(r.next(), Ok(Some(craft_xml::Event::Start { .. }))) {
        return true;
    }
    let mut depth = 0usize;
    let mut looked = 0usize;
    // An empty element's start and end are one piece of markup (one span): counted once.
    let mut last = 0..0;
    while looked < LOOK_EVENTS {
        let ev = match r.next() {
            Ok(Some(ev)) => ev,
            Ok(None) | Err(_) => return true,
        };
        let span = r.span();
        if span != last {
            looked = looked.saturating_add(1);
            #[cfg(test)]
            LOOKED.with(|l| {
                let [n, bytes, events] = l.get();
                l.set([n, bytes, events.max(looked)]);
            });
        }
        let markup = wrapped.get(span.clone()).unwrap_or_default();
        last = span;
        match ev {
            craft_xml::Event::Start { .. } => depth = depth.saturating_add(1),
            craft_xml::Event::End { .. } if depth == 0 => return false,
            craft_xml::Event::End { .. } => depth = depth.saturating_sub(1),
            // A reference, resolved: words whatever it stands for.
            craft_xml::Event::Text(_) if markup.starts_with(b"&") => return true,
            craft_xml::Event::Text(t) | craft_xml::Event::CData(t) if t.bytes().any(|b| !b.is_ascii_whitespace()) => return true,
            _ => {}
        }
    }
    true
}

/// Rewrite only the first interpreted draw:z-index value in each start tag.
/// Event spans exclude comments/CDATA and retain the reader's first-128-attribute
/// policy. All bytes outside changed values (including unknown markup) survive.
pub(super) fn remap_orders(xml: &[u8], map: impl Fn(u32) -> u32) -> Result<std::borrow::Cow<'_, [u8]>, String> {
    // Callers only remove one unused upper-order slot: unchanged MAX means identity.
    if map(u32::MAX) == u32::MAX {
        return Ok(std::borrow::Cow::Borrowed(xml));
    }
    let mut out = Vec::new();
    let mut copied = 0;
    let mut error = None;
    events_at(xml, |ev, (start, end)| {
        if error.is_some() {
            return;
        }
        let Ev::Start(_, attrs) = ev else { return };
        let Some(raw) = get(&attrs, "draw:z-index").and_then(|s| s.trim().parse::<u32>().ok()) else { return };
        let mapped = map(raw);
        if mapped == raw {
            return;
        }
        let Some(tag) = xml.get(start..end) else { return };
        let Some(range) = order_value(tag) else {
            error = Some("ODT: cannot locate retained stacking attribute".to_string());
            return;
        };
        let from = start + range.start;
        let to = start + range.end;
        // Maps never increase a value; decimal replacement cannot exceed its source bytes.
        if out.is_empty() && out.try_reserve_exact(xml.len()).is_err() {
            error = Some("ODT: cannot allocate normalized stacking markup".to_string());
            return;
        }
        out.extend_from_slice(&xml[copied..from]);
        out.extend_from_slice(mapped.to_string().as_bytes());
        copied = to;
    });
    if let Some(error) = error {
        return Err(error);
    }
    if copied == 0 {
        return Ok(std::borrow::Cow::Borrowed(xml));
    }
    out.extend_from_slice(&xml[copied..]);
    Ok(std::borrow::Cow::Owned(out))
}

/// Locate a quoted value in an already parsed start tag, not in arbitrary XML.
/// Skip entire quoted values so attribute-looking text inside them is untouched.
fn order_value(tag: &[u8]) -> Option<std::ops::Range<usize>> {
    let mut i = 1;
    while i < tag.len() && !tag[i].is_ascii_whitespace() && !matches!(tag[i], b'/' | b'>') {
        i += 1;
    }
    while i < tag.len() {
        while i < tag.len() && tag[i].is_ascii_whitespace() {
            i += 1;
        }
        let begin = i;
        while i < tag.len() && !tag[i].is_ascii_whitespace() && !matches!(tag[i], b'=' | b'/' | b'>') {
            i += 1;
        }
        let name = tag.get(begin..i)?;
        if name.is_empty() {
            // The lenient parser can recover after a stray delimiter before an attribute.
            i += 1;
            continue;
        }
        while i < tag.len() && tag[i].is_ascii_whitespace() {
            i += 1;
        }
        if tag.get(i) != Some(&b'=') {
            continue;
        }
        i += 1;
        while i < tag.len() && tag[i].is_ascii_whitespace() {
            i += 1;
        }
        let quote = *tag.get(i)?;
        if !matches!(quote, b'\'' | b'"') {
            while i < tag.len() && !tag[i].is_ascii_whitespace() {
                i += 1;
            }
            continue;
        }
        i += 1;
        let from = i;
        while i < tag.len() && tag[i] != quote {
            i += 1;
        }
        if i == tag.len() {
            return None;
        }
        if name == b"draw:z-index" {
            return Some(from..i);
        }
        i += 1;
    }
    None
}

#[cfg(test)]
mod order_tests {
    use super::*;

    #[test]
    fn order_remap_preserves_every_other_byte() {
        let xml = br#"<p a="draw:z-index='99'"><!-- draw:z-index="99" --><![CDATA[draw:z-index="99"]]><x q='&amp;' draw:z-index = ' 9&#57; ' weird="stay" draw:z-index="88"/><y draw:z-index="bad"/><z draw:z-index="0"/></p>"#;
        let expected = br#"<p a="draw:z-index='99'"><!-- draw:z-index="99" --><![CDATA[draw:z-index="99"]]><x q='&amp;' draw:z-index = '98' weird="stay" draw:z-index="88"/><y draw:z-index="bad"/><z draw:z-index="0"/></p>"#;
        assert_eq!(remap_orders(xml, |n| n.saturating_sub(1)).unwrap().as_ref(), expected);
        assert!(matches!(remap_orders(xml, |n| n).unwrap(), std::borrow::Cow::Borrowed(_)));
        let late = format!("<x {} draw:z-index='99'/>", (0..128).map(|i| format!("a{i}='x'")).collect::<Vec<_>>().join(" "));
        assert_eq!(remap_orders(late.as_bytes(), |n| n - 1).unwrap().as_ref(), late.as_bytes());
        for broken in ["=bad", "x=bad", "x==bad", "x", "x='a' x", "x=\"bad\"", "'odd'", "/odd", "x='a>b'"] {
            let input = format!("<x {broken} draw:z-index='99'/>");
            let mut seen = false;
            events(input.as_bytes(), |e| {
                if let Ev::Start(_, a) = e {
                    seen |= get(&a, "draw:z-index") == Some("99");
                }
            });
            if seen {
                let changed = remap_orders(input.as_bytes(), |n| n - 1).unwrap_or_else(|e| panic!("{input}: {e}"));
                let mut found = false;
                events(&changed, |e| {
                    if let Ev::Start(_, a) = e {
                        found |= get(&a, "draw:z-index") == Some("98");
                    }
                });
                assert!(found, "{input}");
            }
        }
        // Lenient malformed attributes are skipped just as in the reader.
        let malformed = b"<x broken draw:z-index='99'/>";
        assert_eq!(remap_orders(malformed, |n| n - 1).unwrap().as_ref(), b"<x broken draw:z-index='98'/>");
    }
}
