//! A fast path for a worksheet's rows.
//!
//! Spreadsheet writers emit `sheetData` in a small, regular subset of XML: `<row>`s of `<c>`s
//! holding a `<v>` and an `<f>`, unprefixed names, attribute values and text without references.
//! This module reads that subset straight from the bytes, with no tree and no owned strings for
//! names and attributes. Anything outside the subset is not guessed at:
//!
//! - a row with other markup (an inline string, a reference, a comment, an attribute with a
//!   prefix the root doesn't declare...) is read by the tree reader, with the rows around it
//!   that are outside the subset too, inside the root's start tag;
//! - anything else (markup between rows, a namespace setup other than the canonical one, a
//!   malformed tag, a row the tree reader's limits might refuse, most rows needing the tree
//!   reader) sends the part to the slow path, which leaves out the rows already handed out.
//!
//! Both paths hand every row to the same [`RowReader::read`], so they give the same [`Row`]s,
//! and rows are handed out as they are read.

use std::borrow::Cow;
use std::ops::Range;

use craft_xml::{El, Options};

use crate::sheet::{CellFormula, CellSource, ROW_ATTRS, Row, RowReader, RowSource, formula_from};

/// A worksheet part the fast path can read.
pub(crate) struct Prepared<'a> {
    text: &'a str,
    layout: Layout,
    opts: Options<'static>,
    /// Upper bounds of what the tree reader keeps before the first row: the root, the
    /// elements before `sheetData` and `sheetData` itself.
    head: Counts,
}

/// Upper bounds of what a tree read keeps, against [`craft_xml::Limits`].
#[derive(Clone, Copy, Default)]
struct Counts {
    nodes: usize,
    elements: usize,
    attrs: usize,
}

impl Counts {
    /// Upper bounds for the markup in `s`: every element starts with a `<`, every attribute
    /// has a `=`, and text lies between tags.
    fn of(s: &str) -> Counts {
        let tags = memchr::memchr_iter(b'<', s.as_bytes()).count();
        Counts { nodes: tags.saturating_mul(2).saturating_add(1), elements: tags, attrs: memchr::memchr_iter(b'=', s.as_bytes()).count() }
    }

    fn plus(self, o: Counts) -> Counts {
        Counts {
            nodes: self.nodes.saturating_add(o.nodes),
            elements: self.elements.saturating_add(o.elements),
            attrs: self.attrs.saturating_add(o.attrs),
        }
    }

    fn le(self, o: Counts) -> bool {
        self.nodes <= o.nodes && self.elements <= o.elements && self.attrs <= o.attrs
    }

    fn within(self, limits: &craft_xml::Limits) -> bool {
        self.nodes <= limits.max_nodes && self.elements <= limits.max_elements && self.attrs <= limits.max_attrs_total
    }
}

/// After this many rows, a part where most rows need the tree reader is left to the slow path.
const MOSTLY_SLOW_AFTER: usize = 256;

/// How [`Prepared::rows`] ended.
pub(crate) enum Outcome {
    /// Every row was handed out.
    Done(RowReader),
    /// The rest of the part is not in the subset, or the tree reader might refuse a row the
    /// fast path can't check: the slow path has to read the part again, without handing out
    /// the first `delivered` rows a second time.
    Fallback { delivered: usize },
}

/// Checks that `bytes` (a worksheet part) can go through the fast path; `None` to read it the
/// slow way. No row is read yet.
pub(crate) fn prepare<'a>(bytes: &'a [u8], opts: &Options<'static>) -> Option<Prepared<'a>> {
    // UTF-16 parts and byte-order marks are left to the tree reader; so are limits so tight
    // that the cells' nesting (worksheet, sheetData, row, c, v) could pass them.
    if bytes.len() > opts.limits.max_input || bytes.starts_with(&[0xEF, 0xBB, 0xBF]) || opts.limits.max_depth < 5 {
        return None;
    }
    let text = std::str::from_utf8(bytes).ok()?;
    let layout = Layout::find(text)?;
    let head = Counts::of(text.get(layout.root.start..layout.data.start)?);
    Some(Prepared { text, layout, opts: *opts, head })
}

impl Prepared<'_> {
    /// The part with an empty `sheetData`: what the tree reader still has to read.
    pub(crate) fn tree(&self) -> Vec<u8> {
        let (text, data) = (self.text, &self.layout.data);
        let mut tree = Vec::with_capacity(data.start + text.len() - data.end);
        tree.extend_from_slice(text.as_bytes().get(..data.start).unwrap_or_default());
        tree.extend_from_slice(text.as_bytes().get(data.end..).unwrap_or_default());
        tree
    }

    /// Hands the rows of `sheetData` to `each` in file order, as they are read.
    pub(crate) fn rows<E>(&self, each: &mut impl FnMut(Row) -> Result<(), E>) -> Result<Outcome, E> {
        let text = self.text;
        let limits = &self.opts.limits;
        let mut reader = RowReader::default();
        let mut scanner = Scanner::new(text, self.layout.data.clone(), &self.layout.prefixes);
        let mut delivered = 0usize;
        // Rows met so far: the tree reader keeps the text between them inside `sheetData`.
        let mut seen = 0usize;
        // Rows outside the subset waiting to be read by the tree reader, in one piece, with
        // upper bounds of what the tree reader keeps for them (counted row by row).
        let mut pending: Option<(Range<usize>, Counts)> = None;
        // Bytes of the root's start tag copied for the tree reader: bounded by twice the part's
        // size and a mebibyte, so a large root can't make the work grow with the rows squared.
        let mut copied = 0usize;
        // Rows met, and those the tree reader had to read: when most need it, the fast path
        // only adds work, and the slow path takes over.
        let (mut met, mut slow) = (0usize, 0usize);
        loop {
            scanner.skip_space();
            if scanner.at >= scanner.end {
                break;
            }
            let start = scanner.at;
            met += 1;
            let raw = scanner.row(limits.max_attrs, self.room(seen));
            let fits = raw.as_ref().is_some_and(|raw| self.fits(raw.counts(), seen));
            if let (Some(raw), true) = (raw, fits) {
                if let Some((run, _)) = pending.take() {
                    let Some(n) = self.tree_rows(run, &mut copied, &mut reader, &mut delivered, each)? else {
                        return Ok(Outcome::Fallback { delivered });
                    };
                    seen += n;
                    // The tree reader keeps the text between the rows it just read: check again.
                    if !self.fits(raw.counts(), seen) {
                        return Ok(Outcome::Fallback { delivered });
                    }
                }
                seen += 1;
                if let Some(row) = reader.read(&raw) {
                    each(row)?;
                    delivered += 1;
                }
                continue;
            }
            // Outside the subset: find where the row ends; the tree reader reads it.
            slow += 1;
            if met >= MOSTLY_SLOW_AFTER && slow * 2 > met {
                return Ok(Outcome::Fallback { delivered });
            }
            let Some(end) = row_end(text, start, scanner.end) else { return Ok(Outcome::Fallback { delivered }) };
            scanner.at = end;
            let counts = Counts::of(text.get(start..end).unwrap_or_default());
            let joined = pending.as_ref().map_or((start..end, counts), |(run, c)| (run.start..end, c.plus(counts)));
            if self.fits(joined.1, seen) {
                pending = Some(joined);
                continue;
            }
            // Too much for one read: read what is waiting first, then this row on its own.
            if let Some((run, _)) = pending.take() {
                let Some(n) = self.tree_rows(run, &mut copied, &mut reader, &mut delivered, each)? else {
                    return Ok(Outcome::Fallback { delivered });
                };
                seen += n;
            }
            if !self.fits(counts, seen) {
                return Ok(Outcome::Fallback { delivered });
            }
            pending = Some((start..end, counts));
        }
        if let Some((run, _)) = pending.take()
            && self.tree_rows(run, &mut copied, &mut reader, &mut delivered, each)?.is_none()
        {
            return Ok(Outcome::Fallback { delivered });
        }
        Ok(Outcome::Done(reader))
    }

    /// What the limits leave for rows read after `seen` others: the tree reader also keeps
    /// what comes before the first row, and the text between the rows already read.
    fn room(&self, seen: usize) -> Counts {
        let limits = &self.opts.limits;
        Counts {
            nodes: limits.max_nodes.saturating_sub(self.head.nodes.saturating_add(seen).saturating_add(1)),
            elements: limits.max_elements.saturating_sub(self.head.elements),
            attrs: limits.max_attrs_total.saturating_sub(self.head.attrs),
        }
    }

    /// Whether the tree reader keeps no more than the limits allow for rows of `counts`.
    fn fits(&self, counts: Counts, seen: usize) -> bool {
        let room = self.room(seen);
        let limits = &self.opts.limits;
        // `room` is empty when what comes before is already at a limit.
        self.head.plus(Counts { nodes: seen + 1, ..Counts::default() }).within(limits) && counts.le(room)
    }

    /// Reads the rows in `run` with the tree reader, inside the root's start tag so that their
    /// names resolve as they do in the part, and hands them out: the number of rows it held,
    /// or `None` (nothing handed out) when the slow path has to decide.
    fn tree_rows<E>(
        &self,
        run: Range<usize>,
        copied: &mut usize,
        reader: &mut RowReader,
        delivered: &mut usize,
        each: &mut impl FnMut(Row) -> Result<(), E>,
    ) -> Result<Option<usize>, E> {
        let (Some(root), Some(rows)) = (self.text.get(self.layout.root.clone()), self.text.get(run)) else { return Ok(None) };
        *copied = copied.saturating_add(root.len());
        if *copied > self.text.len().saturating_mul(2).saturating_add(1 << 20) {
            return Ok(None);
        }
        let mut wrapped = String::with_capacity(root.len() + rows.len() + 40);
        wrapped.push_str(root);
        wrapped.push_str("<sheetData>");
        wrapped.push_str(rows);
        wrapped.push_str("</sheetData></worksheet>");
        let mut els = Vec::new();
        let (_, err) = self.opts.parse_streaming_partial(wrapped.as_bytes(), &["row"], |el| {
            els.push(el);
            Ok::<(), craft_xml::Error>(())
        });
        if err.is_some() {
            return Ok(None);
        }
        let n = els.len();
        for el in els {
            if let Some(row) = reader.row(&el) {
                each(row)?;
                *delivered += 1;
            }
        }
        Ok(Some(n))
    }
}

/// Where the root start tag and `sheetData`'s content are, once the namespace setup is the
/// canonical one: the main namespace as the default, and every other prefix the one
/// [`crate::ns::CANONICAL`] gives its URI. Then the names in the part are the names a
/// canonical read gives them.
struct Layout {
    /// The root's start tag, as written.
    root: Range<usize>,
    /// Between `<sheetData>` and `</sheetData>`.
    data: Range<usize>,
    /// The prefixes the root declares: an attribute with another prefix reads differently.
    prefixes: Vec<String>,
}

impl Layout {
    fn find(text: &str) -> Option<Layout> {
        use quick_xml::events::Event;
        let mut reader = quick_xml::Reader::from_str(text);
        reader.config_mut().check_end_names = true;
        let mut depth = 0usize;
        let mut root = None;
        let mut prefixes = Vec::new();
        loop {
            let from = usize::try_from(reader.buffer_position()).ok()?;
            match reader.read_event().ok()? {
                Event::Start(e) => {
                    depth += 1;
                    let to = usize::try_from(reader.buffer_position()).ok()?;
                    if depth == 1 {
                        if e.name().as_ref() != b"worksheet" {
                            return None;
                        }
                        prefixes = canonical_decls(&e)?;
                        root = Some(from..to);
                    } else if depth == 2 && e.name().as_ref() == b"sheetData" {
                        // No attributes, so no namespace declarations either.
                        if e.attributes().next().is_some() {
                            return None;
                        }
                        let close = text.get(to..)?.find("</sheetData>")? + to;
                        return Some(Layout { root: root?, data: to..close, prefixes });
                    }
                }
                Event::End(_) => depth = depth.checked_sub(1)?,
                // An empty `<sheetData/>` has no rows to gain time on.
                Event::Eof => return None,
                _ => {}
            }
        }
    }
}

/// The prefixes the root declares, when its namespace declarations are the canonical ones.
fn canonical_decls(e: &quick_xml::events::BytesStart<'_>) -> Option<Vec<String>> {
    let mut default = false;
    let mut prefixes = Vec::new();
    for a in e.attributes().with_checks(false) {
        let a = a.ok()?;
        let key = a.key.as_ref();
        let value = std::str::from_utf8(&a.value).ok()?;
        if key == b"xmlns" {
            if value != crate::ns::MAIN && value != crate::ns::MAIN_STRICT {
                return None;
            }
            default = true;
        } else if let Some(prefix) = key.strip_prefix(b"xmlns:") {
            let prefix = std::str::from_utf8(prefix).ok()?;
            if prefix.is_empty() || crate::ns::CANONICAL.prefix(value) != prefix {
                return None;
            }
            prefixes.push(prefix.to_string());
        }
    }
    default.then_some(prefixes)
}

/// Where the row that starts at `start` ends, by a full XML read of it.
fn row_end(text: &str, start: usize, limit: usize) -> Option<usize> {
    use quick_xml::events::Event;
    let slice = text.get(start..limit)?;
    let mut reader = quick_xml::Reader::from_str(slice);
    reader.config_mut().check_end_names = true;
    let mut depth = 0usize;
    loop {
        match reader.read_event().ok()? {
            Event::Start(e) => {
                if depth == 0 && e.name().as_ref() != b"row" {
                    return None;
                }
                depth += 1;
            }
            Event::Empty(e) if depth == 0 => {
                return (e.name().as_ref() == b"row").then(|| start + usize::try_from(reader.buffer_position()).unwrap_or(usize::MAX));
            }
            Event::End(_) => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(start + usize::try_from(reader.buffer_position()).ok()?);
                }
            }
            Event::Eof => return None,
            Event::Text(t) if depth == 0 && !t.iter().all(u8::is_ascii_whitespace) => return None,
            _ if depth == 0 => return None,
            _ => {}
        }
    }
}

/// A borrowed `<c>`.
struct RawCell<'a> {
    attrs: Range<usize>,
    v: Option<Cow<'a, str>>,
    f: Option<(Cow<'a, str>, Range<usize>)>,
}

type Attr<'a> = (&'a str, Cow<'a, str>);

/// A borrowed `<row>`: its attributes and its cells' are slices of one buffer.
struct RawRow<'s, 'a> {
    attrs: &'s [Attr<'a>],
    own: Range<usize>,
    cells: &'s [RawCell<'a>],
    /// What the tree reader would keep for this row, at most.
    counts: Counts,
}

impl RawRow<'_, '_> {
    fn counts(&self) -> Counts {
        self.counts
    }
}

struct RawCellRef<'s, 'a> {
    attrs: &'s [Attr<'a>],
    cell: &'s RawCell<'a>,
}

fn find<'s>(attrs: &'s [Attr<'_>], name: &str) -> Option<&'s str> {
    attrs.iter().find(|(k, _)| *k == name).map(|(_, v)| v.as_ref())
}

impl RowSource for RawRow<'_, '_> {
    type Cell<'c>
        = RawCellRef<'c, 'c>
    where
        Self: 'c;
    fn attr(&self, name: &str) -> Option<&str> {
        find(self.attrs.get(self.own.clone())?, name)
    }
    fn other_attrs(&self) -> Vec<(String, String)> {
        let own = self.attrs.get(self.own.clone()).unwrap_or_default();
        own.iter().filter(|(k, _)| !ROW_ATTRS.contains(k)).map(|(k, v)| ((*k).to_string(), v.to_string())).collect()
    }
    fn cells(&self) -> impl Iterator<Item = RawCellRef<'_, '_>> {
        self.cells.iter().map(|cell| RawCellRef { attrs: self.attrs, cell })
    }
}

impl CellSource for RawCellRef<'_, '_> {
    fn attr(&self, name: &str) -> Option<&str> {
        find(self.attrs.get(self.cell.attrs.clone())?, name)
    }
    fn v(&self) -> Option<Cow<'_, str>> {
        self.cell.v.as_deref().map(Cow::Borrowed)
    }
    fn inline(&self) -> Option<&El> {
        None
    }
    fn formula(&self) -> Option<CellFormula> {
        let (text, range) = self.cell.f.as_ref()?;
        let attrs = self.attrs.get(range.clone()).unwrap_or_default();
        Some(formula_from(text, attrs.iter().map(|(k, v)| ((*k).to_string(), v.to_string())).collect()))
    }
}

/// The byte scanner over `sheetData`'s content.
struct Scanner<'a> {
    text: &'a str,
    at: usize,
    end: usize,
    attrs: Vec<Attr<'a>>,
    cells: Vec<RawCell<'a>>,
    /// The prefixes the root declares.
    prefixes: &'a [String],
    /// The current row's `<v>`s and `<f>`s, and all its attributes, those not kept included.
    leaves: usize,
    attr_total: usize,
}

impl<'a> Scanner<'a> {
    fn new(text: &'a str, data: Range<usize>, prefixes: &'a [String]) -> Scanner<'a> {
        Scanner { text, at: data.start, end: data.end, attrs: Vec::new(), cells: Vec::new(), prefixes, leaves: 0, attr_total: 0 }
    }

    fn bytes(&self) -> &'a [u8] {
        self.text.as_bytes()
    }

    fn peek(&self) -> Option<u8> {
        if self.at < self.end { self.bytes().get(self.at).copied() } else { None }
    }

    fn skip_space(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\n')) {
            self.at += 1;
        }
    }

    fn eat(&mut self, s: &str) -> bool {
        let b = s.as_bytes();
        if self.at + b.len() <= self.end && self.bytes().get(self.at..self.at + b.len()) == Some(b) {
            self.at += b.len();
            true
        } else {
            false
        }
    }

    /// `<name` followed by a space, `>` or `/`.
    fn open(&mut self, name: &str) -> bool {
        let save = self.at;
        if self.eat("<") && self.eat(name) && matches!(self.peek(), Some(b' ' | b'\t' | b'\n' | b'>' | b'/')) {
            return true;
        }
        self.at = save;
        false
    }

    /// The attributes of a start tag up to `>` or `/>`: `Some(true)` for an empty element.
    /// `None` outside the subset.
    fn attributes(&mut self, max_attrs: usize) -> Option<bool> {
        let mut count = 0usize;
        loop {
            self.skip_space();
            match self.peek()? {
                b'>' => {
                    self.at += 1;
                    return Some(false);
                }
                b'/' => {
                    self.at += 1;
                    return self.eat(">").then_some(true);
                }
                _ => {}
            }
            count += 1;
            self.attr_total += 1;
            if count > max_attrs {
                return None;
            }
            let name_start = self.at;
            while let Some(b) = self.peek() {
                if b.is_ascii_alphanumeric() || matches!(b, b'_' | b':' | b'.' | b'-') {
                    self.at += 1;
                } else {
                    break;
                }
            }
            let name = self.text.get(name_start..self.at)?;
            // A namespace declaration or a markup-compatibility attribute changes how names
            // read: the tree reader handles those.
            if name.is_empty() || !name.as_bytes().first()?.is_ascii_alphabetic() && !name.starts_with('_') {
                return None;
            }
            if name.starts_with("xmlns") || name.starts_with("mc:") || name.starts_with("xml:") {
                return None;
            }
            // A prefix the root doesn't declare reads as no prefix in the tree reader.
            if let Some((prefix, _)) = name.split_once(':')
                && !self.prefixes.iter().any(|p| p == prefix)
            {
                return None;
            }
            self.skip_space();
            if !self.eat("=") {
                return None;
            }
            self.skip_space();
            let quote = self.peek()?;
            if quote != b'"' && quote != b'\'' {
                return None;
            }
            self.at += 1;
            let value_start = self.at;
            let rel = memchr_in(self.bytes().get(self.at..self.end)?, quote)?;
            let value = self.text.get(value_start..value_start + rel)?;
            // `<` and white space other than spaces are normalised by the tree reader.
            if value.bytes().any(|b| matches!(b, b'<' | b'\t' | b'\n' | b'\r')) {
                return None;
            }
            let value = refs(value)?;
            self.at = value_start + rel + 1;
            if !matches!(self.peek()?, b' ' | b'\t' | b'\n' | b'>' | b'/') {
                return None;
            }
            self.attrs.push((name, value));
        }
    }

    /// Text up to the next `<`, references resolved: `None` when it holds a carriage return or
    /// a reference [`refs`] leaves to the tree reader.
    fn text_until_lt(&mut self) -> Option<Cow<'a, str>> {
        let start = self.at;
        let rel = memchr_in(self.bytes().get(self.at..self.end)?, b'<')?;
        let t = self.text.get(start..start + rel)?;
        if t.bytes().any(|b| matches!(b, b'\r' | b'>')) {
            return None;
        }
        self.at = start + rel;
        refs(t)
    }

    /// `<v>…</v>` or `<f …>…</f>` (or empty), after its name has been read.
    fn leaf(&mut self, name: &str, max_attrs: usize) -> Option<Cow<'a, str>> {
        if self.attributes(max_attrs)? {
            return Some(Cow::Borrowed(""));
        }
        let t = self.text_until_lt()?;
        if !(self.eat("</") && self.eat(name)) {
            return None;
        }
        self.skip_space();
        self.eat(">").then_some(t)
    }

    /// A row in the subset; `None` when it is not one (the scanner's position is then
    /// meaningless).
    /// A row past `room` is not one either: it stops as soon as it is, before reading more cells.
    fn row(&mut self, max_attrs: usize, room: Counts) -> Option<RawRow<'_, 'a>> {
        self.attrs.clear();
        self.cells.clear();
        self.leaves = 0;
        self.attr_total = 0;
        if !self.open("row") {
            return None;
        }
        let empty = self.attributes(max_attrs)?;
        let own = 0..self.attrs.len();
        if !empty {
            loop {
                if !self.counts().le(room) {
                    return None;
                }
                self.skip_space();
                if self.eat("</row") {
                    self.skip_space();
                    if !self.eat(">") {
                        return None;
                    }
                    break;
                }
                if !self.open("c") {
                    return None;
                }
                let first = self.attrs.len();
                let empty_cell = self.attributes(max_attrs)?;
                let attrs = first..self.attrs.len();
                let mut cell = RawCell { attrs, v: None, f: None };
                if !empty_cell {
                    loop {
                        self.skip_space();
                        if self.eat("</c") {
                            self.skip_space();
                            if !self.eat(">") {
                                return None;
                            }
                            break;
                        }
                        if self.open("v") {
                            if cell.v.is_some() {
                                return None;
                            }
                            self.leaves += 1;
                            let mark = self.attrs.len();
                            let v = self.leaf("v", max_attrs)?;
                            // `<v>`'s own attributes are not read.
                            self.attrs.truncate(mark);
                            cell.v = Some(v);
                        } else if self.open("f") {
                            if cell.f.is_some() {
                                return None;
                            }
                            self.leaves += 1;
                            let first = self.attrs.len();
                            let text = self.leaf("f", max_attrs)?;
                            cell.f = Some((text, first..self.attrs.len()));
                        } else {
                            return None;
                        }
                    }
                }
                self.cells.push(cell);
            }
        }
        let counts = self.counts();
        Some(RawRow { attrs: &self.attrs, own, cells: &self.cells, counts })
    }

    /// Upper bounds of what the tree reader keeps for the row read so far: every element of
    /// the row and the text around and inside them, three nodes each at most.
    fn counts(&self) -> Counts {
        let elements = 1 + self.cells.len() + self.leaves;
        Counts { nodes: elements.saturating_mul(3), elements, attrs: self.attr_total }
    }
}

/// `s` with its references resolved, when every one is a predefined entity or a character
/// reference written in full (`&name;`): then the tree reader resolves them the same way.
fn refs(s: &str) -> Option<Cow<'_, str>> {
    if !s.contains('&') {
        return Some(Cow::Borrowed(s));
    }
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        let after = rest.get(i + 1..)?;
        let end = after.find(';')?;
        let name = after.get(..end)?;
        if name.is_empty() || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'#') || craft_xml::entity(name).is_none() {
            return None;
        }
        rest = after.get(end + 1..)?;
    }
    Some(Cow::Owned(craft_xml::unescape(s)))
}

fn memchr_in(hay: &[u8], needle: u8) -> Option<usize> {
    memchr::memchr(needle, hay)
}

#[cfg(test)]
mod tests {
    use super::*;
    use craft_xml::{Limits, Node};

    /// What the tree reader makes of `xml`: the rows, the counts and the rest of the part with
    /// an empty `sheetData`.
    fn tree(xml: &str) -> (Vec<Row>, (u64, u64, u64), Option<El>) {
        let mut reader = RowReader::default();
        let mut rows = Vec::new();
        let (root, _) = crate::package::part_options(Limits::default()).parse_streaming_partial(xml.as_bytes(), &["row"], |e| {
            rows.extend(reader.row(&e));
            Ok::<(), craft_xml::Error>(())
        });
        (rows, (reader.rows, reader.dropped, reader.dropped_cells), root.map(empty_data))
    }

    fn empty_data(mut root: El) -> El {
        for n in &mut root.children {
            if let Node::El(e) = n
                && e.name == "sheetData"
            {
                e.children.clear();
            }
        }
        root
    }

    /// The fast path alone: its rows, counts and the rest of the part, or `None` when it
    /// leaves any of the part to the slow path.
    fn fast(xml: &str, limits: Limits) -> Option<(Vec<Row>, RowReader, Vec<u8>)> {
        let opts = crate::package::part_options(limits);
        let prepared = prepare(xml.as_bytes(), &opts)?;
        let mut rows = Vec::new();
        let outcome = prepared.rows(&mut |row| {
            rows.push(row);
            Ok::<(), ()>(())
        });
        match outcome {
            Ok(Outcome::Done(reader)) => Some((rows, reader, prepared.tree())),
            _ => None,
        }
    }

    /// The fast path reads all of `xml`, as the tree reader does.
    fn same(xml: &str) {
        let (fast_rows, reader, rest) = fast(xml, Limits::default()).expect("the fast path reads this part");
        let (rows, counts, root) = tree(xml);
        assert_eq!(fast_rows, rows);
        assert_eq!((reader.rows, reader.dropped, reader.dropped_cells), counts);
        let (rest, _) = crate::package::part_options(Limits::default()).parse_streaming_partial(&rest, &["row"], |_| Ok::<(), craft_xml::Error>(()));
        assert_eq!(rest.map(empty_data), root);
    }

    /// What a worksheet read hands out, as text: rows, counts, how it stopped and the rest.
    fn outcome(xml: &str, limits: Limits, stop_at: usize, fast: bool) -> String {
        let opts = crate::package::part_options(limits);
        let mut rows = Vec::new();
        let mut each = |row: Row| {
            if rows.len() == stop_at {
                return Err(crate::Error::Invalid("stop".into()));
            }
            rows.push(row);
            Ok(())
        };
        let (root, err, reader) = if fast {
            crate::package::sheet_rows(xml.as_bytes(), &opts, &mut each)
        } else {
            crate::package::slow_rows(xml.as_bytes(), &opts, &mut each, 0)
        };
        let err = match err {
            None => "-".to_string(),
            Some(crate::package::Stop::Caller(e)) => format!("caller {e}"),
            Some(crate::package::Stop::Xml(e)) => format!("xml {e}"),
        };
        // A caller's error ends the read: the counts and the rest of the part are not used.
        if err.starts_with("caller") {
            return format!("{rows:?}\n{err}");
        }
        let counts = (reader.rows, reader.dropped, reader.dropped_cells);
        format!("{rows:?}\n{counts:?}\n{err}\n{:?}", root.map(empty_data))
    }

    /// A worksheet read with the fast path tried first gives what the tree reader alone gives.
    fn same_read(xml: &str, limits: Limits, stop_at: usize) {
        assert_eq!(outcome(xml, limits, stop_at, true), outcome(xml, limits, stop_at, false), "{xml}");
    }

    fn sheet(decls: &str, data: &str) -> String {
        format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<worksheet xmlns="{}" xmlns:r="{}"{decls}><dimension ref="A1:C3"/><sheetViews><sheetView workbookViewId="0"><selection activeCell="B2"/></sheetView></sheetViews><cols><col min="1" max="2" width="12" customWidth="1"/></cols><sheetData>{data}</sheetData><mergeCells count="1"><mergeCell ref="A5:B5"/></mergeCells><pageMargins left="0.7" right="0.7" top="0.75" bottom="0.75" header="0.3" footer="0.3"/></worksheet>"#,
            crate::ns::MAIN,
            crate::ns::R
        )
    }

    const EXCEL_DECLS: &str = r#" xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006" mc:Ignorable="x14ac" xmlns:x14ac="http://schemas.microsoft.com/office/spreadsheetml/2009/9/ac""#;

    #[test]
    fn plain_rows_read_as_the_tree_reads_them() {
        same(&sheet(
            EXCEL_DECLS,
            concat!(
                r#"<row r="1" spans="1:3" ht="20" customHeight="1" x14ac:dyDescent="0.25"><c r="A1" t="s"><v>0</v></c><c r="B1" s="2"><v>1.5</v></c><c r="C1" t="b"><v>1</v></c></row>"#,
                r#"<row r="2" s="3" customFormat="1" hidden="1" outlineLevel="2"><c r="A2"><f>IF(B2&lt;C2,"a&amp;b","&#x41;")</f><v>3</v></c><c r="B2" t="str"><f t="shared" ref="B2:B9" si="0">A2&amp;"_x000D_"</f><v>x_x000D_y</v></c><c r="C2" t="e"><v>#N/A</v></c></row>"#,
                r#"<row r="3"><c r="A3" t="d"><v>2024-03-15</v></c><c r="B3"><f t="shared" si="0"/><v/></c><c r="C3" t='n' r='C9'><v> 7 </v></c><c/><c r="E3"></c></row>"#,
                "\n  <row>\n    <c><v>1</v></c>\n    <c t=\"s\" r=\"Z4\"><v>bad</v></c><c><v>2</v></c>\n  </row>\n",
                r#"<row r="2000000"><c r="A1"><v>1</v></c></row><row r="5"/><row><c r="XFE7"><v>1</v></c><c r="?"><v>1</v></c></row>"#,
            ),
        ));
    }

    #[test]
    fn rows_outside_the_subset_are_read_by_the_tree_reader() {
        same(&sheet(
            EXCEL_DECLS,
            concat!(
                r#"<row r="1"><c r="A1" t="inlineStr"><is><t>inline</t></is></c><c r="B1"><v>1</v></c></row>"#,
                "<row r=\"2\"><c r=\"A2\" t=\"str\"><v>a\r\nb</v></c></row>",
                r#"<row r="3"><c r="A3" t="str"><v>&unknown;</v></c><c r="B3"><v><![CDATA[4]]></v></c></row>"#,
                r#"<row r="4"><c r="A4"><!-- note --><v>4</v></c><c r="B4"><v>1</v><extLst/></c></row>"#,
                r#"<row r="5"><x14ac:c r="A5"><v>5</v></x14ac:c><c r="B5" xmlns:z="urn:z" z:a="1"><v>5</v></c></row>"#,
                r#"<row r="6" mc:Ignorable="x14ac"><c r="A6"><v>6</v></c></row><row r="7"><c r="A7"><v>1</v><v>2</v></c></row>"#,
            ),
        ));
    }

    #[test]
    fn other_parts_are_left_to_the_tree_reader() {
        let data = r#"<row r="1"><c r="A1"><v>1</v></c></row>"#;
        // Something between rows, an unknown namespace, a prefixed main namespace, an empty or
        // unfinished sheetData, UTF-16.
        for xml in [
            sheet("", &format!("{data}<!-- c -->{data}")),
            sheet("", &format!("{data}<cols/>")),
            sheet(r#" xmlns:z="urn:z""#, data),
            format!(r#"<x:worksheet xmlns:x="{}"><x:sheetData>{data}</x:sheetData></x:worksheet>"#, crate::ns::MAIN),
            sheet("", "").replace("<sheetData></sheetData>", "<sheetData/>"),
            sheet("", r#"<row r="1"><c r="A1"><v>1</v></c>"#),
        ] {
            assert!(fast(&xml, Limits::default()).is_none(), "{xml}");
            same_read(&xml, Limits::default(), usize::MAX);
        }
        let mut utf16 = vec![0xFF, 0xFE];
        utf16.extend(sheet("", data).encode_utf16().flat_map(u16::to_le_bytes));
        let opts = crate::package::part_options(Limits::default());
        assert!(prepare(&utf16, &opts).is_none());
    }

    /// A sheet the fast path can't read to the end, or whose rest is damaged, is read by the
    /// tree reader with the same rows, handed out once each.
    #[test]
    fn a_read_the_fast_path_gives_up_on_gives_the_tree_readers_rows() {
        let data = r#"<row r="1"><c r="A1"><v>1</v></c></row><row r="2"><c r="A2" t="inlineStr"><is><t>a</t></is></c></row>"#;
        let tail = r#"<row r="3"><c r="A3"><v>3</v></c></row>"#;
        for xml in [
            // A second sheetData, rows after markup the scan can't place, a damaged rest.
            sheet("", data).replace("</sheetData>", &format!("</sheetData><sheetData>{tail}</sheetData>")),
            sheet("", &format!("{data}<!-- c -->{tail}")),
            {
                // Cut short in the middle of a tag after the cells.
                let x = sheet("", data);
                x[..x.find("<pageMargins").unwrap_or(0) + 15].to_string()
            },
            // Attributes with a prefix the root doesn't declare.
            sheet("", r#"<row r="1" z:a="1"><c r="A1" z:b="2"><v>1</v></c></row>"#),
            sheet(EXCEL_DECLS, r#"<row r="1" x14ac:dyDescent="0.25" q:x="1"><c r="A1"><v>1</v></c></row>"#),
        ] {
            same_read(&xml, Limits::default(), usize::MAX);
            same_read(&xml, Limits::default(), 1);
        }
    }

    /// Tight limits refuse the same rows on both paths.
    #[test]
    fn limits_refuse_the_same_rows_on_both_paths() {
        let mut data = String::new();
        for r in 1..=12 {
            if r % 3 == 0 {
                data.push_str(&format!(r#"<row r="{r}"><c r="A{r}" t="inlineStr"><is><t>t{r}</t></is></c></row>"#));
            } else {
                data.push_str(&format!(r#"<row r="{r}" spans="1:2"><c r="A{r}" s="1"><f>B{r}+1</f><v>{r}</v></c><c r="B{r}"><v>2</v></c></row>"#));
            }
            data.push('\n');
        }
        let xml = sheet(EXCEL_DECLS, &data);
        let mut cases = Vec::new();
        for n in [8, 12, 16, 20, 24, 28, 32, 40, 60, 200] {
            cases.push(Limits { max_nodes: n, ..Limits::default() });
        }
        for n in [6, 8, 10, 12, 14, 20, 40] {
            cases.push(Limits { max_elements: n, ..Limits::default() });
        }
        for n in [3, 5, 8, 10, 12, 16, 30] {
            cases.push(Limits { max_attrs_total: n, ..Limits::default() });
        }
        for n in [2, 3, 4, 5, 6] {
            cases.push(Limits { max_depth: n, ..Limits::default() });
        }
        for n in [0, 1, 2] {
            cases.push(Limits { max_attrs: n, ..Limits::default() });
        }
        for limits in cases {
            same_read(&xml, limits, usize::MAX);
        }
    }

    /// Rows outside the subset between rows in it, many times over.
    #[test]
    fn mixed_rows_read_as_the_tree_reads_them() {
        let mut data = String::new();
        for r in 1..=200 {
            if r % 2 == 0 {
                data.push_str(&format!(r#"<row r="{r}"><c r="A{r}" t="inlineStr"><is><t>t{r}</t></is></c></row>"#));
            } else {
                data.push_str(&format!(r#"<row r="{r}"><c r="A{r}"><v>{r}</v></c></row>"#));
            }
        }
        same(&sheet(EXCEL_DECLS, &data));
        same_read(&sheet(EXCEL_DECLS, &data), Limits::default(), 57);
    }

    /// A part where most rows need the tree reader is left to the slow path after a while,
    /// with the rows already handed out left out there.
    #[test]
    fn mostly_inline_rows_go_to_the_slow_path() {
        let mut data = String::new();
        for r in 1..=MOSTLY_SLOW_AFTER * 2 {
            if r % 5 == 0 {
                data.push_str(&format!(r#"<row r="{r}"><c r="A{r}"><v>{r}</v></c></row>"#));
            } else {
                data.push_str(&format!(r#"<row r="{r}"><c r="A{r}" t="inlineStr"><is><t>t{r}</t></is></c></row>"#));
            }
        }
        let xml = sheet("", &data);
        assert!(fast(&xml, Limits::default()).is_none());
        same_read(&xml, Limits::default(), usize::MAX);
        same_read(&xml, Limits::default(), MOSTLY_SLOW_AFTER / 3);
    }
}
