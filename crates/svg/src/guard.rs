//! Checks on SVG text made before any XML reader sees it.
//!
//! XML readers and SVG converters read elements by recursion and expand a document type's
//! entities with no total limit, so a short hostile file can overflow the stack (an abort, not
//! an error) or allocate far more than it holds. [`prescan`] measures how deep the elements nest
//! in one pass over the text; [`entities_expand_past`] bounds what the entity references expand
//! to; [`too_wide`] bounds the attributes an element has. All read the text as it is written and
//! never build a tree.

use std::borrow::Cow;
use std::collections::HashMap;

/// The most text the references to entities may expand to in all (bytes), as a limit for
/// [`entities_expand_past`]: far more than the namespace entities drawing apps declare.
pub const MAX_ENTITY_EXPANSION: usize = 16 << 20;

/// How deep entities that refer to entities are followed (XML readers' own limits are lower).
const MAX_NESTING: u32 = 16;

/// The longest entity name a reference is looked for with ([`references`]).
const MAX_NAME: usize = 256;

/// The longest prefix of `s` of at most `max` bytes that ends on a character boundary.
/// Unlike `s.get(..s.len().min(max)).unwrap_or(s)`, a mid-character cut does not
/// fall back to the rest of the string.
fn bounded_prefix(s: &str, max: usize) -> &str {
    let mut end = s.len().min(max);
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

/// A char-bounded prefix of `rest` longer than [`MAX_NAME`], used when the bounded
/// window found no whitespace and `rest` itself is overlong.
fn overlong_name_key<'a>(rest: &'a str, window: &'a str) -> &'a str {
    if window.len() > MAX_NAME {
        return window;
    }
    let mut end = (MAX_NAME + 1).min(rest.len());
    while end < rest.len() && !rest.is_char_boundary(end) {
        end += 1;
    }
    rest.get(..end).filter(|key| key.len() > MAX_NAME).unwrap_or(window)
}

/// Past the first `close` in `b` at or after `from`; the end of `b` when there is none.
fn past(b: &[u8], from: usize, close: &[u8]) -> usize {
    b.get(from..).and_then(|rest| rest.windows(close.len()).position(|w| w == close)).map_or(b.len(), |n| from + n + close.len())
}

/// Whether `rest` starts an element, attribute list or notation declaration. XML readers skip
/// these to their first `>`, quotes and brackets included.
fn skipped_to_first_close(rest: &[u8]) -> bool {
    [b"<!ELEMENT".as_slice(), b"<!ATTLIST", b"<!NOTATION"].iter().any(|kind| rest.starts_with(kind))
}

/// The end of the markup declaration that starts at `at` (`<!ENTITY`, `<!ATTLIST`, the start of
/// a `<!DOCTYPE`): past its `>`, or past the `[` that opens a document type's internal subset.
/// Quoted literals are skipped, so a `<!--`, `]>` or `>` inside one ends nothing. An element,
/// attribute list or notation declaration ends at its first `>`, as XML readers read it.
fn declaration_end(b: &[u8], at: usize) -> usize {
    if skipped_to_first_close(b.get(at..).unwrap_or_default()) {
        return past(b, at + 2, b">");
    }
    let mut i = at + 2;
    while let Some(&c) = b.get(i) {
        i = match c {
            b'"' | b'\'' => past(b, i + 1, &[c]),
            b'>' | b'[' => return i + 1,
            _ => i + 1,
        };
    }
    b.len()
}

/// The end of the internal subset of a document type that starts at `from` (past its `[`): past
/// the `]` that closes it. Quoted literals, comments, processing instructions and element,
/// attribute list and notation declarations are skipped, so a `]` inside one closes nothing.
fn subset_end(b: &[u8], from: usize) -> usize {
    let mut i = from;
    while let Some(&c) = b.get(i) {
        let rest = b.get(i..).unwrap_or_default();
        i = match c {
            b'"' | b'\'' => past(b, i + 1, &[c]),
            b']' => return i + 1,
            _ if skipped_to_first_close(rest) => past(b, i + 2, b">"),
            _ if rest.starts_with(b"<!--") => past(b, i + 4, b"-->"),
            _ if rest.starts_with(b"<?") => past(b, i + 2, b"?>"),
            _ => i + 1,
        };
    }
    b.len()
}

/// Past the comment, character data or instruction that starts at `at` inside a declaration's
/// literal ending at `end`, when it closes before `end`. `missed` holds, for each kind, the literal
/// end at which its close was last not found, so a literal full of openers is searched once.
fn closed_in_literal(b: &[u8], at: usize, end: usize, missed: &mut [usize; 3]) -> Option<usize> {
    const KINDS: [(&[u8], &[u8]); 3] = [(b"<!--", b"-->"), (b"<![CDATA[", b"]]>"), (b"<?", b"?>")];
    let rest = b.get(at..end)?;
    let (kind, (open, close)) = KINDS.iter().enumerate().find(|(_, (open, _))| rest.starts_with(open))?;
    let miss = missed.get_mut(kind)?;
    if *miss == end {
        return None;
    }
    let found = rest.get(open.len()..).and_then(|r| r.windows(close.len()).position(|w| w == *close)).map(|n| at + open.len() + n + close.len());
    if found.is_none() {
        *miss = end;
    }
    found
}

/// Whether `c` is XML's white space, which ends a name. `char::is_whitespace` is also true of
/// characters that a name may hold.
fn is_xml_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\r' | '\n')
}

/// The internal general entities declared in `svg`: name → every value declared for it. Text that
/// only looks like a declaration in another entity's value is kept too: the largest value counts,
/// so it can only make the estimate larger. Comments and CDATA are skipped, so markers there are
/// not treated as declarations. A `<!--` or `<![CDATA[` inside a declaration's quoted literal or
/// a processing instruction starts neither, so the declarations after it are still read.
fn declared(svg: &str) -> HashMap<&str, Vec<&str>> {
    let b = svg.as_bytes();
    let mut map: HashMap<&str, Vec<&str>> = HashMap::new();
    let mut i = 0;
    // The end of the declaration or processing instruction the scan is in.
    let mut literal_end = 0;
    while let Some(rel) = svg.get(i..).and_then(|s| s.find('<')) {
        let at = i + rel;
        let after = svg.get(at + 1..).unwrap_or("");
        if at >= literal_end {
            if let Some(body) = after.strip_prefix("!--") {
                i = match body.find("-->") {
                    Some(n) => at + 1 + 3 + n + 3,
                    None => svg.len(),
                };
                continue;
            }
            if let Some(body) = after.strip_prefix("![CDATA[") {
                i = match body.find("]]>") {
                    Some(n) => at + 1 + 8 + n + 3,
                    None => svg.len(),
                };
                continue;
            }
            if after.starts_with('?') {
                literal_end = past(b, at + 2, b"?>");
            } else if after.starts_with('!') {
                literal_end = declaration_end(b, at);
            }
        }
        if let Some(rest) = after.strip_prefix("!ENTITY") {
            let rest = rest.trim_start_matches(is_xml_space);
            // A parameter entity (`%`) isn't referenced as `&name;`.
            if rest.starts_with('%') {
                i = at + 1;
                continue;
            }
            // Bound the name scan: a comment full of `<!ENTITYx` with no spaces must not
            // search the rest of the file for whitespace after every marker. Floor the
            // cut to a character boundary; never fall back to the whole suffix.
            let window = bounded_prefix(rest, MAX_NAME + 1);
            if let Some(end) = window.find(is_xml_space) {
                let (name, rest) = rest.split_at(end);
                let rest = rest.trim_start_matches(is_xml_space);
                if let Some(quote) = rest.chars().next().filter(|q| matches!(q, '"' | '\''))
                    && let Some(value) = rest.get(1..).and_then(|r| r.split_once(quote)).map(|(v, _)| v)
                {
                    map.entry(name).or_default().push(value);
                }
            } else if rest.len() > MAX_NAME {
                // A name longer than MAX_NAME cannot be referenced, but it must still be
                // recorded so `entities_expand_past` can refuse the document. If the
                // MAX_NAME+1 cut split a character, extend to the next boundary so the
                // recorded key is still longer than MAX_NAME.
                map.entry(overlong_name_key(rest, window)).or_default().push("");
            }
            i = at + 1;
            continue;
        }
        i = at + 1;
    }
    map
}

/// The names of the `&name;` references in `text`.
fn references(text: &str) -> impl Iterator<Item = &str> {
    text.match_indices('&').filter_map(|(at, _)| {
        let rest = text.get(at + 1..)?;
        // Look no further than the longest name: a file of `&`s without `;` would be read quadratically.
        let mut read = 0usize;
        let end = rest.bytes().take(MAX_NAME + 1).position(|b| {
            read += 1;
            b == b';'
        });
        count_name_bytes(read);
        let name = rest.get(..end?)?;
        (!name.is_empty() && name.len() <= MAX_NAME && !name.starts_with('#') && !name.contains(is_xml_space)).then_some(name)
    })
}

// The bytes `references` reads after each `&` while looking for the `;`, on this thread, and the
// most a test lets it read: past that the count fails the test at once rather than after the rest
// of the work.
#[cfg(test)]
std::thread_local! {
    static NAME_BYTES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static NAME_BYTE_LIMIT: std::cell::Cell<usize> = const { std::cell::Cell::new(usize::MAX) };
}

#[inline]
fn count_name_bytes(count: usize) {
    #[cfg(test)]
    {
        let read = NAME_BYTES.with(|read| {
            read.set(read.get().saturating_add(count));
            read.get()
        });
        let limit = NAME_BYTE_LIMIT.with(std::cell::Cell::get);
        assert!(read <= limit, "{read} bytes read for reference names, more than the {limit} allowed");
    }
    #[cfg(not(test))]
    let _ = count;
}

// The bytes `prescan` reads while looking for the ends of a document type and of its declarations,
// on this thread.
#[cfg(test)]
std::thread_local! {
    static DOCTYPE_BYTES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[inline]
fn count_doctype_bytes(count: usize) {
    #[cfg(test)]
    DOCTYPE_BYTES.with(|read| read.set(read.get().saturating_add(count)));
    #[cfg(not(test))]
    let _ = count;
}

/// What entity `name` expands to (bytes), references in its value followed.
fn expanded<'a>(name: &'a str, entities: &HashMap<&'a str, Vec<&'a str>>, memo: &mut HashMap<&'a str, usize>, depth: u32) -> usize {
    if let Some(n) = memo.get(name) {
        return *n;
    }
    let Some(values) = entities.get(name) else { return 0 };
    if depth >= MAX_NESTING {
        return usize::MAX;
    }
    let mut most = 0usize;
    for value in values {
        let mut total = value.len();
        for inner in references(value) {
            total = total.saturating_add(expanded(inner, entities, memo, depth + 1));
        }
        most = most.max(total);
    }
    memo.insert(name, most);
    most
}

/// Whether the references to the entities `svg` declares expand to more than `most` bytes in
/// all. False for a file that declares none.
pub fn entities_expand_past(svg: &str, most: usize) -> bool {
    let entities = declared(svg);
    if entities.is_empty() {
        return false;
    }
    // A reference to a longer name isn't looked for: refuse such a declaration instead.
    if entities.keys().any(|name| name.len() > MAX_NAME) {
        return true;
    }
    let mut memo = HashMap::new();
    let mut total = 0usize;
    for name in references(svg) {
        total = total.saturating_add(expanded(name, &entities, &mut memo, 0));
        if total > most {
            return true;
        }
    }
    false
}

/// Whether the document type of `svg` declares an entity whose value holds markup (a `<`). Such
/// an entity becomes elements where it is referenced, so what the text shows of the tree is not
/// what a reader builds; drawing apps declare entities for namespace names only. A caller may
/// refuse these outright instead of counting them ([`prescan`] counts them ten times). Text that
/// only looks like a declaration in another entity's value counts too; comments are skipped.
/// `&#60;` is text, not markup.
pub fn entity_holds_markup(svg: &str) -> bool {
    declared(svg).values().flatten().any(|value| value.contains('<'))
}

/// The most attributes one element may have, as a limit for [`too_wide`]: real elements have a
/// few dozen at most, and SVG's attribute set is a few hundred names in total.
pub const MAX_ATTRIBUTES: usize = 4096;

/// The most the duplicate-attribute checks of an XML reader may cost over a whole document, as
/// a limit for [`too_wide`]: the sum of each element's attribute count squared (a real file
/// with 100,000 elements of 20 attributes is 40 million).
pub const MAX_ATTRIBUTE_WORK: usize = 1 << 28;

/// Whether an element of `svg` has more than `most` attributes, or all elements cost more than
/// `most_work` (the sum of each element's attribute count squared). An XML reader checks each
/// attribute against the earlier ones on its element, so an element with millions of them is
/// quadratic work before any other limit applies. Counted as quoted values per start tag,
/// before a reader sees them; the declarations of a document type count as one element, as
/// entities can hold elements.
pub fn too_wide(svg: &str, most: usize, most_work: usize) -> bool {
    let data = svg.as_bytes();
    let find = |from: usize, pat: &[u8]| -> usize {
        data.get(from..).and_then(|r| r.windows(pat.len()).position(|w| w == pat)).map_or(data.len(), |p| from + p + pat.len())
    };
    let (mut i, mut work) = (0usize, 0usize);
    let mut over = |attrs: usize| {
        work = work.saturating_add(attrs.saturating_mul(attrs));
        attrs > most || work > most_work
    };
    while let Some(off) = data.get(i..).and_then(|r| r.iter().position(|b| *b == b'<')) {
        i += off;
        let rest = data.get(i..).unwrap_or(&[]);
        if rest.starts_with(b"<!--") {
            i = find(i + 4, b"-->");
        } else if rest.starts_with(b"<![CDATA[") {
            i = find(i + 9, b"]]>");
        } else if rest.starts_with(b"<!DOCTYPE") {
            // To the `>` after the `]` closing its subset (its first `>` when it has none),
            // quoted literals, comments and instructions skipped.
            let head = declaration_end(data, i);
            let end = if data.get(head.wrapping_sub(1)) == Some(&b'[') { find(subset_end(data, head), b">") } else { head };
            let quotes = data.get(i..end).unwrap_or(&[]).iter().filter(|b| matches!(**b, b'"' | b'\'')).count();
            if over(quotes / 2) {
                return true;
            }
            i = end;
        } else if rest.starts_with(b"<?") {
            i = find(i + 2, b"?>");
        } else if rest.starts_with(b"<!") || rest.starts_with(b"</") {
            i = find(i + 2, b">");
        } else {
            // A start tag: to its `>` outside quotes.
            let (mut quote, mut j, mut attrs) = (None, i + 1, 0usize);
            while let Some(&c) = data.get(j) {
                match quote {
                    Some(q) if c == q => quote = None,
                    Some(_) => {}
                    None if c == b'"' || c == b'\'' => {
                        quote = Some(c);
                        attrs += 1;
                    }
                    None if c == b'>' => break,
                    None => {}
                }
                j += 1;
            }
            if over(attrs) {
                return true;
            }
            i = j + 1;
        }
    }
    false
}

/// What one pass over the XML text of an SVG finds before any XML reader ([`prescan`]).
pub struct Prescan<'s> {
    /// Whether the elements nest deeper than the cap. The pass stops there.
    pub too_deep: bool,
    /// Deepest element nesting observed (markup entities count ten times).
    pub depth: usize,
    /// Deepest stack of unclosed source elements, excluding self-closing leaves.
    pub open_depth: usize,
    /// The text with each data URL in an element's attribute values left out: a `data:` value's
    /// quotes kept, a `url(…)`'s parentheses and quotes. Borrowed when there is none, and the
    /// whole text when `too_deep`. An embedded picture is a data URL and most of the text when
    /// there is one, and no tag, attribute name, selector or CSS declaration can be inside it:
    /// substring searches for markers go over this instead of the text.
    pub markers: Cow<'s, str>,
}

/// Do the elements of the XML text `svg` nest deeper than `most`? See [`prescan`].
pub fn deeper_than(svg: &str, most: usize) -> bool {
    prescan(svg, most).too_deep
}

/// The one pass, with elements allowed to nest `most` deep (the root alone is 1): tags are
/// counted as the text has them; markup in the values of a document type's entities counts ten
/// times (how deep entities may refer to one another), on top of the deepest element. Comments,
/// character data and processing instructions hold no elements, and a `>` or a tag inside a
/// quoted attribute value is not one. A file has one document type at most: the first is measured,
/// and in a damaged file the end of a later one is not looked for.
pub fn prescan(svg: &str, most: usize) -> Prescan<'_> {
    let b = svg.as_bytes();
    let find =
        |from: usize, what: &[u8]| b.get(from..).and_then(|rest| rest.windows(what.len()).position(|w| w == what)).map(|at| from + at + what.len());
    // The `data:` attribute values seen: each from past its opening quote to its closing quote.
    let mut data_values: Vec<(usize, usize)> = vec![];
    let is = |at: usize, what: &[u8]| b.get(at..at + what.len()).is_some_and(|v| v.eq_ignore_ascii_case(what));
    // The end of the tag starting at `from` (past its `>`), and whether it closes itself. An
    // element's `data:` values are noted, and in its other values (a `style`, a `fill`) the data
    // URL of each `url(…)`, up to its closing quote or `)`: what follows it, `display:none` say,
    // stays. The document type's quoted values are entities, whose markup becomes elements, so
    // none of them is. Where a URL's end is unclear, less is left out, never more.
    // The first `what` or `quote` at or after `at`: a data URL's end, or its value's.
    let next = |at: usize, what: u8, quote: u8| b.get(at..).and_then(|rest| rest.iter().position(|c| *c == what || *c == quote)).map(|n| at + n);
    let mut tag_end = |from: usize, element: bool| {
        let mut quote = None;
        let mut i = from;
        while let Some(&c) = b.get(i) {
            match quote {
                None if c == b'"' || c == b'\'' => {
                    quote = Some(c);
                    // A `data:` value: one search for its closing quote, not a step a byte.
                    if element && is(i + 1, b"data:") {
                        let Some(end) = next(i + 1, c, c) else { return (b.len(), false) };
                        data_values.push((i + 1, end));
                        i = end;
                        continue;
                    }
                }
                None if c == b'>' => return (i + 1, b.get(i.wrapping_sub(1)) == Some(&b'/')),
                Some(q) if c == q => quote = None,
                Some(q) if element && is(i, b"url(") => {
                    let at = b.get(i + 4..).and_then(|rest| rest.iter().position(|c| !c.is_ascii_whitespace())).map_or(b.len(), |n| i + 4 + n);
                    let (at, close) = match b.get(at) {
                        Some(&inner @ (b'"' | b'\'')) if inner != q => (at + 1, inner),
                        _ => (at, b')'),
                    };
                    // Its data URL, up to the byte that closes it; a value that ends first keeps it.
                    if is(at, b"data:") {
                        let Some(end) = next(at, close, q) else { return (b.len(), false) };
                        if b.get(end) == Some(&close) {
                            data_values.push((at, end));
                        }
                        i = end;
                        continue;
                    }
                }
                _ => {}
            }
            i += 1;
        }
        (b.len(), false)
    };
    // (now, deepest) of the elements, and of the markup inside the document type.
    let (mut elements, mut entities, mut open_depth) = ((0usize, 0usize), (0usize, 0usize), 0usize);
    // Where the document type ends, once the scan has met its start.
    let mut doctype_end = None;
    // The end of the declaration the scan is in: a `<!--`, `<?` or `<![CDATA[` in its quoted
    // literals starts nothing, and the markup there is counted.
    let mut literal_end = 0;
    let mut missed = [0usize; 3];
    let mut i = 0;
    while let Some(at) = b.get(i..).and_then(|rest| rest.iter().position(|c| *c == b'<')).map(|at| i + at) {
        let rest = b.get(at..).unwrap_or_default();
        let in_doctype = doctype_end.is_some_and(|end| at < end);
        let depth = if in_doctype { &mut entities } else { &mut elements };
        let open = at >= literal_end;
        // Each ends as XML readers end it, at the first close past its whole opening mark: the
        // dashes of a `<!--` are no part of its `-->`.
        i = if open && rest.starts_with(b"<!--") {
            past(b, at + 4, b"-->")
        } else if open && rest.starts_with(b"<![CDATA[") {
            past(b, at + 9, b"]]>")
        } else if open && rest.starts_with(b"<?") {
            past(b, at + 2, b"?>")
        } else if let Some(end) = (!open).then(|| closed_in_literal(b, at, literal_end, &mut missed)).flatten() {
            // A comment, character data or instruction that closes inside the literal holds no
            // element of the entity's markup.
            end
        } else if open && doctype_end.is_none() && rest.starts_with(b"<!DOCTYPE") {
            // Up to the end of its internal subset (`[` … `]`) when it has one, otherwise its `>`.
            // XML has one document type at most and its readers refuse a file with another, so
            // the end of a later one is not looked for.
            let head = declaration_end(b, at);
            let end = if b.get(head.wrapping_sub(1)) == Some(&b'[') { subset_end(b, head) } else { head };
            count_doctype_bytes(end.saturating_sub(at));
            literal_end = head;
            doctype_end = Some(end);
            at + 2
        } else if rest.starts_with(b"<!") {
            // A declaration of the document type: the markup in its value is counted as it comes.
            if open {
                literal_end = declaration_end(b, at);
                count_doctype_bytes(literal_end.saturating_sub(at));
            }
            at + 2
        } else if rest.starts_with(b"<?") {
            // An instruction in a declaration's literal opens no element; the markup after it is
            // counted as it comes.
            at + 2
        } else if rest.starts_with(b"</") {
            depth.0 = depth.0.saturating_sub(1);
            tag_end(at, false).0
        } else if in_doctype {
            // In an entity's value, itself in quotes: up to the tag's `>`.
            let end = find(at, b">").unwrap_or(b.len());
            depth.1 = depth.1.max(depth.0 + 1);
            depth.0 += usize::from(b.get(end.wrapping_sub(2)) != Some(&b'/'));
            end
        } else {
            let (end, empty) = tag_end(at, true);
            depth.1 = depth.1.max(depth.0 + 1);
            depth.0 += usize::from(!empty);
            end
        };
        if elements.1.saturating_add(entities.1.saturating_mul(10)) > most {
            return Prescan {
                too_deep: true,
                depth: elements.1.saturating_add(entities.1.saturating_mul(10)),
                open_depth,
                markers: Cow::Borrowed(svg),
            };
        }
        open_depth = open_depth.max(elements.0);
    }
    let markers = if data_values.is_empty() {
        Cow::Borrowed(svg)
    } else {
        let mut text = String::with_capacity(svg.len().saturating_sub(data_values.iter().map(|(start, end)| end.saturating_sub(*start)).sum()));
        let mut from = 0;
        for &(start, end) in &data_values {
            // Each end is at a quote or a `)`, so both are character boundaries.
            text.push_str(svg.get(from..start).unwrap_or_default());
            from = end;
        }
        text.push_str(svg.get(from..).unwrap_or_default());
        Cow::Owned(text)
    };
    Prescan { too_deep: false, depth: elements.1.saturating_add(entities.1.saturating_mul(10)), open_depth, markers }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DEPTH: usize = 256;

    fn too_deep(svg: &str) -> bool {
        deeper_than(svg, DEPTH)
    }

    fn expansion_too_large(svg: &str) -> bool {
        entities_expand_past(svg, MAX_ENTITY_EXPANSION)
    }

    #[test]
    fn a_repeated_large_entity_is_too_large_and_a_namespace_entity_is_not() {
        // (the limit is passed in: the same arithmetic as `MAX_ENTITY_EXPANSION` over entities 256 times smaller, which
        // only expand to 16 references' worth, so the strings the test builds and scans stay small)
        let big = "x".repeat(1 << 16);
        let expansion_too_large = |svg: &str| entities_expand_past(svg, 16 << 16);
        let refs = "&a;".repeat(20);
        let bomb = format!("<!DOCTYPE svg [<!ENTITY a \"{big}\">]><svg xmlns=\"http://www.w3.org/2000/svg\" id=\"{refs}\"/>");
        assert!(expansion_too_large(&bomb));
        let nested = format!("<!DOCTYPE svg [<!ENTITY a \"{big}\"><!ENTITY b \"{}\">]><svg id=\"{}\"/>", "&a;".repeat(8), "&b;".repeat(8));
        assert!(expansion_too_large(&nested));
        let ns = "<!DOCTYPE svg [<!ENTITY ns_svg \"http://www.w3.org/2000/svg\">]><svg xmlns=\"&ns_svg;\"/>";
        assert!(!expansion_too_large(ns));
        assert!(!expansion_too_large("<svg a=\"&amp;&#10;\"/>"));
        // Many `&`s with no `;` after them are read in linear time.
        let ampersands = format!("<!DOCTYPE svg [<!ENTITY a \"x\">]><svg id=\"{}\"/>", "&".repeat(1 << 20));
        // At most the longest name and its `;` after each `&`; a quadratic read is past this limit
        // long before its end.
        NAME_BYTES.with(|read| read.set(0));
        NAME_BYTE_LIMIT.with(|limit| limit.set(ampersands.matches('&').count() * (MAX_NAME + 1)));
        assert!(!expansion_too_large(&ampersands));
        NAME_BYTE_LIMIT.with(|limit| limit.set(usize::MAX));
    }

    #[test]
    fn an_entity_holding_markup_is_found_and_a_namespace_entity_is_not() {
        assert!(entity_holds_markup("<!DOCTYPE svg [<!ENTITY a \"<g><rect/></g>\">]><svg>&a;</svg>"));
        assert!(entity_holds_markup("<!DOCTYPE svg [<!ENTITY ns 'http://x'><!ENTITY b '<g/>'>]><svg/>"));
        assert!(!entity_holds_markup("<!DOCTYPE svg [<!ENTITY ns_svg \"http://www.w3.org/2000/svg\">]><svg xmlns=\"&ns_svg;\"/>"));
        assert!(!entity_holds_markup("<!DOCTYPE svg [<!ENTITY lt \"&#60;\">]><svg/>"));
        assert!(!entity_holds_markup("<svg><g/></svg>"));
    }

    fn wide(svg: &str) -> bool {
        too_wide(svg, MAX_ATTRIBUTES, MAX_ATTRIBUTE_WORK)
    }

    #[test]
    fn an_element_with_thousands_of_attributes_is_too_wide() {
        let many = |n: usize| (0..n).map(|i| format!(" a{i}=\"1\"")).collect::<String>();
        assert!(!wide(&format!("<svg{}/>", many(4096))));
        assert!(wide(&format!("<svg><g{}/></svg>", many(4097))));
        assert!(!wide(&format!("<svg>{}</svg>", "<g a='1' b='2'/>".repeat(10_000))), "per element, not per file");
        assert!(too_wide("<svg a='1' b='2' c='3'/>", 2, usize::MAX) && !too_wide("<svg a='1' b='2' c='3'/>", 3, usize::MAX));
        assert!(!wide("<svg><!-- ' \" ' \" --><![CDATA[ '' \"\" ]]></svg>"), "quotes outside tags are no attributes");
    }

    #[test]
    fn attribute_work_is_bounded_over_the_whole_document_and_its_dtd() {
        let many = |n: usize| (0..n).map(|i| format!(" a{i}=\"1\"")).collect::<String>();
        let tag = format!("<g{}/>", many(4000));
        assert!(!wide(&format!("<svg>{}</svg>", tag.repeat(10))));
        assert!(wide(&format!("<svg>{}</svg>", tag.repeat(40))), "each element is within the limit, all together are not");
        let dtd = format!("<!DOCTYPE svg [<!ENTITY e '<g{}/>'>]><svg>&e;</svg>", many(5000));
        assert!(wide(&dtd), "entities can hold elements");
        assert!(!wide("<?xml version='1.0'?><!DOCTYPE svg [<!ENTITY ns 'http://www.w3.org/2000/svg'>]><svg/>"));
    }

    #[test]
    fn declarations_in_comments_and_long_names_cannot_hide_a_large_entity() {
        let big = "x".repeat(1 << 20);
        let refs = "&a;".repeat(20);
        let commented = format!("<!DOCTYPE svg [<!-- <!ENTITY a \"x\"> --><!ENTITY a \"{big}\">]><svg id=\"{refs}\"/>");
        assert!(expansion_too_large(&commented));
        let in_value = format!("<!DOCTYPE svg [<!ENTITY c \"<!ENTITY a 'x'>\"><!ENTITY a \"{big}\">]><svg id=\"{refs}\"/>");
        assert!(expansion_too_large(&in_value));
        let long = "n".repeat(MAX_NAME + 1);
        let long_name = format!("<!DOCTYPE svg [<!ENTITY {long} \"x\">]><svg id=\"&{long};\"/>");
        assert!(expansion_too_large(&long_name));
    }

    #[test]
    fn a_comment_or_cdata_marker_in_a_literal_or_an_instruction_hides_no_declaration() {
        let big = "x".repeat(1 << 20);
        let refs = "&a;".repeat(20);
        let large = format!("<!ENTITY a \"{big}\">");
        for hidden in [
            format!("<!DOCTYPE svg [<!ENTITY c \"<!--\">{large}]>"),
            format!("<!DOCTYPE svg [<!ENTITY c '<![CDATA['>{large}]>"),
            format!("<!DOCTYPE svg SYSTEM \"<!--\" [{large}]>"),
            format!("<!DOCTYPE svg [<!NOTATION n SYSTEM '<!--'>{large}]>"),
            format!("<?pi <!-- ?><!DOCTYPE svg [{large}]>"),
            format!("<!DOCTYPE svg [<?pi <![CDATA[ ?>{large}]>"),
            format!("<!DOCTYPE svg [<!ELEMENT svg [<!-- >{large}]>"),
        ] {
            assert!(expansion_too_large(&format!("{hidden}<svg id=\"{refs}\"/>")));
        }
        assert!(entity_holds_markup("<?pi <!-- ?><!DOCTYPE svg [<!ENTITY m '<g/>'>]><svg/>"));
        // A real comment still hides a declaration-like text.
        assert!(!entity_holds_markup("<!DOCTYPE svg [<!-- <!ENTITY m '<g/>'> -->]><svg/>"));
    }

    #[test]
    fn markers_in_a_literal_hide_no_markup_from_the_depth_or_attribute_counts() {
        let tenth = DEPTH / 10 + 1;
        let nested = format!("{}{}", "<g>".repeat(tenth), "</g>".repeat(tenth));
        for bait in ["<!ENTITY c \"<!--\">", "<!ENTITY c \"<?\">", "<!ENTITY c \"]>\">", "<!ELEMENT svg ] >"] {
            assert!(too_deep(&format!("<!DOCTYPE svg [{bait}<!ENTITY a \"{nested}\">]><svg>&a;</svg>")), "{bait}");
        }
        // Comments and instructions in a value open and close no element.
        let quiet = format!("<!ENTITY c \"{}\">", "<!-- x --><?pi x?>".repeat(DEPTH));
        assert!(!too_deep(&format!("<!DOCTYPE svg [{quiet}]>{}", svg(&groups(8)))));
        let closers = format!("<!ENTITY a \"{}\">", "<g><!-- </g> --><?pi </g>?><![CDATA[</g>]]>".repeat(tenth));
        assert!(too_deep(&format!("<!DOCTYPE svg [{closers}]><svg>&a;</svg>")));
        // Openers that never close in the value are read once each.
        let openers = format!("<!ENTITY c \"{}\">", "<!--<?<![CDATA[".repeat(100_000));
        assert!(!too_deep(&format!("<!DOCTYPE svg [{openers}]>{}", svg(&groups(8)))));
        let many = (0..5000).map(|i| format!(" a{i}=\"1\"")).collect::<String>();
        assert!(wide(&format!("<!DOCTYPE svg [<!ENTITY c \"]>\"><!ENTITY e '<g{many}/>'>]><svg>&e;</svg>")));
        // An element declaration ends at its first `>`, so a `]` inside it does not end the subset.
        assert!(wide(&format!("<!DOCTYPE svg [<!ELEMENT svg ] ><!ENTITY e '<g{many}/>'>]><svg>&e;</svg>")));
    }

    #[test]
    fn entity_markers_in_a_comment_are_scanned_in_linear_time() {
        // 100,000 `<!ENTITYx` markers with no whitespace: the old scan searched the rest of
        // the file after every marker. Skipping comments and bounding the name makes this
        // linear, and none of the markers is a declaration.
        let markers = "<!ENTITYx".repeat(100_000);
        let svg = format!("<svg><!--{markers}--></svg>");
        assert!(!entities_expand_past(&svg, MAX_ENTITY_EXPANSION));
    }

    #[test]
    fn a_multibyte_cut_does_not_scan_the_rest_of_the_suffix() {
        // The MAX_NAME+1 window ends in the middle of `é`. Falling back to the whole
        // suffix would walk every following `x` looking for whitespace. Inside an
        // entity value the marker is still counted (same conservative rule as other
        // declarations in values), and because the name is overlong the document is
        // refused — but the scan stays linear.
        let mid = format!("{}é{}", "x".repeat(MAX_NAME), "x".repeat(200_000));
        let in_value = format!("<!DOCTYPE svg [<!ENTITY c \"<!ENTITY{mid}\">]><svg/>");
        assert!(entities_expand_past(&in_value, MAX_ENTITY_EXPANSION));
        // The recorded overlong key must stay a short prefix, not the whole suffix
        // the old unwrap_or(rest) fallback would have stored.
        assert!(declared(&in_value).keys().all(|name| name.len() <= MAX_NAME + 4));
        // A short multibyte name is still read as a normal declaration.
        let short = "<!DOCTYPE svg [<!ENTITY é \"x\">]><svg id=\"&é;\"/>";
        assert!(!entities_expand_past(short, MAX_ENTITY_EXPANSION));
        // An overlong name that straddles the window is still refused.
        let long = format!("{}é", "n".repeat(MAX_NAME));
        let long_name = format!("<!DOCTYPE svg [<!ENTITY {long} \"x\">]><svg id=\"&{long};\"/>");
        assert!(entities_expand_past(&long_name, MAX_ENTITY_EXPANSION));
    }

    #[test]
    fn an_entity_name_ends_where_the_xml_reader_ends_it() {
        let file = |space: &str, name: &str, value: &str| {
            format!("<!DOCTYPE svg [<!ENTITY{space}{name}{space}\"{value}\">]><svg><g id=\"&{name};&{name};\"/></svg>")
        };
        let counted = |space: &str, name: &str| {
            let text = file(space, name, "0123456789");
            let options = roxmltree::ParsingOptions { allow_dtd: true, ..Default::default() };
            assert!(roxmltree::Document::parse_with_options(&text, options).is_ok(), "{text:?}");
            assert!(entities_expand_past(&text, 19) && !entities_expand_past(&text, 20), "{text:?}");
            assert!(entity_holds_markup(&file(space, name, "<g/>")), "{text:?}");
        };
        for space in [" ", "\t", "\r", "\n", " \r\n\t"] {
            counted(space, "a");
        }
        // A character XML allows first and later in a name, though Unicode counts it as white space.
        for name in ["\u{1680}a", "a\u{1680}b"] {
            counted(" ", name);
        }
    }

    fn svg(body: &str) -> String {
        format!(r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="10" height="10">{body}</svg>"#)
    }

    /// `n` groups in one another around a rectangle.
    fn groups(n: usize) -> String {
        format!("{}<rect width='1' height='1'/>{}", "<g>".repeat(n), "</g>".repeat(n))
    }

    #[test]
    fn elements_nest_up_to_the_cap() {
        // The root, the groups and the rectangle.
        let (at, past) = (svg(&groups(DEPTH - 2)), svg(&groups(DEPTH - 1)));
        assert!(!too_deep(&at));
        assert!(too_deep(&past));
        assert!(too_deep(&svg(&groups(200_000))), "any depth is measured");
        let ten = svg(&groups(8));
        assert!(!deeper_than(&ten, 10) && deeper_than(&ten, 9));
        assert!(!deeper_than("<svg/>", 1) && deeper_than("<svg/>", 0));
    }

    #[test]
    fn the_text_is_measured_as_xml_reads_it() {
        let many = r#"<g a='>' b="<g>"><rect/></g>"#.repeat(500);
        assert!(!too_deep(&svg(&many)), "side by side, with `>` and tags in attribute values");
        let hidden = format!("<!-- {0} --><![CDATA[{0}]]><?pi {0}?>", "<g>".repeat(500));
        assert!(!too_deep(&svg(&hidden)), "comments, character data and instructions hold no elements");
        assert!(too_deep(&format!("<svg>{}", "<g>".repeat(DEPTH))), "never closed");
        assert!(!too_deep(&format!("{}<svg/>", "</g>".repeat(2 * DEPTH))), "ends without beginnings");
        // Entities: namespaces as drawing apps declare them, and markup that would be read ten deep.
        let names = r#"<!DOCTYPE svg PUBLIC "-//W3C//DTD SVG 1.1//EN" "http://www.w3.org/Graphics/SVG/1.1/DTD/svg11.dtd" [ <!ENTITY ns_svg "http://www.w3.org/2000/svg"> ]>"#;
        assert!(!too_deep(&format!("{names}{}", svg(&groups(30)))));
        let tenth = DEPTH / 10 + 1;
        let bomb = format!("<!DOCTYPE svg [ <!ENTITY a \"{}&a;{}\"> ]>", "<g>".repeat(tenth), "</g>".repeat(tenth));
        assert!(too_deep(&format!("{bomb}<svg>&a;</svg>")));
        assert!(!too_deep(""));
    }

    /// Markup in an entity's value, too deep once it counts ten times.
    fn entity_groups() -> String {
        let tenth = DEPTH / 10 + 1;
        format!("{}{}", "<g>".repeat(tenth), "</g>".repeat(tenth))
    }

    #[test]
    fn a_damaged_document_type_is_searched_for_its_end_once() {
        let text = "<!DOCTYPE svg [".repeat(500);
        DOCTYPE_BYTES.with(|read| read.set(0));
        assert!(!too_deep(&text));
        let read = DOCTYPE_BYTES.with(std::cell::Cell::get);
        assert!(read >= text.len(), "the search for the end is counted: {read}");
        assert!(read <= 2 * text.len(), "{read} bytes read of {}", text.len());
    }

    #[test]
    fn a_later_document_type_does_not_end_the_first() {
        let file = |markup: &str| format!("<!DOCTYPE svg [<!DOCTYPE x><!ENTITY a \"{markup}\">]><svg>&a;</svg>");
        assert!(too_deep(&file(&entity_groups())));
        assert!(!too_deep(&file("<g></g>")));
    }

    #[test]
    fn a_comment_ends_past_its_whole_opening_mark() {
        let reads = |svg: &str| {
            let options = roxmltree::ParsingOptions { allow_dtd: true, ..Default::default() };
            roxmltree::Document::parse_with_options(svg, options).is_ok()
        };
        // A document type in a comment is not the file's.
        let file = |markup: &str| format!("<!--><!DOCTYPE x>--><!DOCTYPE svg [<!ENTITY a \"{markup}\">]><svg>&a;</svg>");
        let (deep, shallow) = (file(&entity_groups()), file("<g></g>"));
        assert!(reads(&deep) && too_deep(&deep));
        assert!(reads(&shallow) && !too_deep(&shallow));
        // An end tag in one closes nothing, and a start tag opens nothing.
        let ends = svg(&format!("{}{}", "<g><!--></g>-->".repeat(DEPTH), "</g>".repeat(DEPTH)));
        assert!(reads(&ends) && too_deep(&ends));
        let starts = svg(&format!("<!-->{}-->", "<g>".repeat(DEPTH)));
        assert!(reads(&starts) && !too_deep(&starts));
    }

    #[test]
    fn an_instruction_hides_no_wide_element_after_it() {
        let many = (0..=MAX_ATTRIBUTES).map(|i| format!(" a{i}=\"1\"")).collect::<String>();
        assert!(wide(&format!("<?pi ><!-- ?><svg{many}/>")));
        assert!(!wide(&format!("<?pi ><g{many}/> ?><svg/>")), "nor does it hold one");
    }

    /// Searches go over the markers, not the text: an embedded picture is left out of them, and
    /// everything a search may need to find stays, a short `style` value included.
    #[test]
    fn the_markers_leave_out_every_data_url_and_keep_the_rest() {
        let picture = format!("data:image/png;base64,{}", "<use>display<script>".repeat(1000));
        let text = svg(&format!(
            r#"<image href="{picture}"/><image xlink:href='{picture}'/><rect style="display:none" data-x='1' d="M0 0h1"/><a HREF="DATA:text/plain,<g>"><g/></a>"#
        ));
        let scan = prescan(&text, DEPTH);
        assert!(!scan.too_deep);
        let markers = scan.markers.as_ref();
        assert!(!markers.contains("<use") && !markers.contains("script") && !markers.contains("base64"), "{markers}");
        assert!(markers.contains(r#"href=""/>"#) && markers.contains("xlink:href=''/>") && markers.contains(r#"HREF="""#), "{markers}");
        assert!(markers.contains(r#"style="display:none" data-x='1' d="M0 0h1""#) && markers.contains("<g/></a>"), "{markers}");
        assert!(markers.len() < text.len() / 10);
        // Without one, the text itself is the markers, unchanged.
        let plain = svg("<rect width='1' height='1' style='fill:url(#p)'/>");
        assert!(matches!(prescan(&plain, DEPTH).markers, Cow::Borrowed(m) if m == plain));
        // A quote inside a comment or character data starts no value.
        let odd = svg(r#"<!-- "data:x --><![CDATA["data:y]]><rect/>"#);
        assert!(matches!(prescan(&odd, DEPTH).markers, Cow::Borrowed(_)));
        // Nor does one in the document type: an entity's value is markup the tree will hold.
        let entity = format!(r#"<!DOCTYPE svg [<!ENTITY e "data:<script href='a.js'/>">]>{}"#, svg("<g>&e;</g>"));
        assert!(matches!(prescan(&entity, DEPTH).markers, Cow::Borrowed(_)));
        // In a style or a paint, the data URL of a `url(…)` alone, up to its quote or `)`; what
        // follows it stays.
        let styled = svg(&format!(
            r#"<rect style="fill:url(data:image/png;base64,{0});display:none"/><rect fill='url( "{1}" )' stroke="URL(DATA:x)"/>"#,
            "script".repeat(500),
            picture
        ));
        let markers = prescan(&styled, DEPTH).markers.into_owned();
        assert!(!markers.contains("script") && !markers.contains("base64") && !markers.contains("DATA:"), "{markers}");
        assert!(markers.contains(r#"style="fill:url();display:none""#) && markers.contains(r#"fill='url( "" )' stroke="URL()""#), "{markers}");
        // A `url(…)` that does not hold a data URL, or never closes inside its value, is kept.
        let kept = svg(r#"<rect style="fill:url(#p);stroke:url( data:x" fill="url('data:y)"/><rect fill="url("data:z)"/>"#);
        assert!(matches!(prescan(&kept, DEPTH).markers, Cow::Borrowed(_)));
        // Past the cap, nothing more is read.
        assert!(prescan(&svg(&groups(DEPTH)), DEPTH).too_deep);
    }
}
