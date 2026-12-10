//! A fast path for a worksheet's rows.
//!
//! Spreadsheet writers emit `sheetData` in a small, regular subset of XML: `<row>`s of `<c>`s
//! holding a `<v>` and an `<f>`, unprefixed names, attribute values and text without references.
//! This module reads that subset straight from the bytes, with no tree and no owned strings for
//! names and attributes. Anything outside the subset is not guessed at:
//!
//! - a row with other markup (an inline string, a reference, a comment, a namespace
//!   declaration...) is read by the tree reader, alone, exactly as [`crate::Package::sheet`] reads
//!   it on the slow path;
//! - anything else (markup between rows, a namespace setup other than the canonical one, a
//!   malformed tag) gives `None`, and the caller reads the whole part the slow way.
//!
//! Both paths hand every row to the same [`RowReader::read`], so they give the same [`Row`]s.

use std::borrow::Cow;
use std::ops::Range;

use craft_xml::{El, Options};

use crate::sheet::{CellFormula, CellSource, ROW_ATTRS, Row, RowReader, RowSource, formula_from};

/// The rows of a worksheet part read on the fast path, and the rest of the part.
pub(crate) struct FastSheet {
    pub rows: Vec<Row>,
    pub reader: RowReader,
    /// The part with an empty `sheetData`: what the tree reader still has to read.
    pub tree: Vec<u8>,
}

/// Reads `bytes` (a worksheet part) on the fast path; `None` to read it the slow way.
pub(crate) fn read(bytes: &[u8], limits: craft_xml::Limits) -> Option<FastSheet> {
    let opts = &crate::package::part_options(limits);
    // UTF-16 parts and byte-order marks are left to the tree reader.
    if bytes.len() > opts.limits.max_input || bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        return None;
    }
    let text = std::str::from_utf8(bytes).ok()?;
    let layout = Layout::find(text)?;
    let mut fast = FastSheet { rows: Vec::new(), reader: RowReader::default(), tree: Vec::new() };
    let (rows, reader) = scan(text, &layout, opts)?;
    fast.rows = rows;
    fast.reader = reader;
    let mut tree = Vec::with_capacity(layout.data.start + text.len() - layout.data.end);
    tree.extend_from_slice(text.get(..layout.data.start)?.as_bytes());
    tree.extend_from_slice(text.get(layout.data.end..)?.as_bytes());
    fast.tree = tree;
    Some(fast)
}

/// Reads the rows of `sheetData`'s content.
fn scan(text: &str, layout: &Layout, opts: &Options<'_>) -> Option<(Vec<Row>, RowReader)> {
    let mut rows = Vec::new();
    let mut reader = RowReader::default();
    let mut scanner = Scanner { text, at: layout.data.start, end: layout.data.end, attrs: Vec::new(), cells: Vec::new() };
    let max_cells = (opts.limits.max_nodes / 4).min(opts.limits.max_attrs_total / 8).max(1);
    loop {
        scanner.skip_space();
        if scanner.at >= scanner.end {
            break;
        }
        let start = scanner.at;
        match scanner.row(opts.limits.max_attrs, max_cells) {
            Some(raw) => {
                if let Some(row) = reader.read(&raw) {
                    rows.push(row);
                }
            }
            None => {
                // Outside the subset: find where the row ends and read it with the tree reader.
                let end = row_end(text, start, scanner.end)?;
                let el = tree_row(text.get(layout.root.clone())?, text.get(start..end)?, opts)?;
                if let Some(row) = reader.row(&el) {
                    rows.push(row);
                }
                scanner.at = end;
            }
        }
    }
    Some((rows, reader))
}

/// Where the root start tag and `sheetData`'s content are, once the namespace setup is the
/// canonical one: the main namespace as the default, and every other prefix the one
/// [`crate::ns::NAMESPACES`] gives its URI. Then the names in the part are the names a
/// canonical read gives them.
struct Layout {
    /// The root's start tag, as written.
    root: Range<usize>,
    /// Between `<sheetData>` and `</sheetData>`.
    data: Range<usize>,
}

impl Layout {
    fn find(text: &str) -> Option<Layout> {
        use quick_xml::events::Event;
        let mut reader = quick_xml::Reader::from_str(text);
        reader.config_mut().check_end_names = true;
        let mut depth = 0usize;
        let mut root = None;
        loop {
            let from = usize::try_from(reader.buffer_position()).ok()?;
            match reader.read_event().ok()? {
                Event::Start(e) => {
                    depth += 1;
                    let to = usize::try_from(reader.buffer_position()).ok()?;
                    if depth == 1 {
                        if e.name().as_ref() != b"worksheet" || !canonical_decls(&e) {
                            return None;
                        }
                        root = Some(from..to);
                    } else if depth == 2 && e.name().as_ref() == b"sheetData" {
                        // No attributes, so no namespace declarations either.
                        if e.attributes().next().is_some() {
                            return None;
                        }
                        let close = text.get(to..)?.find("</sheetData>")? + to;
                        return Some(Layout { root: root?, data: to..close });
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

/// Whether the root's namespace declarations are the canonical ones.
fn canonical_decls(e: &quick_xml::events::BytesStart<'_>) -> bool {
    let mut default = false;
    for a in e.attributes().with_checks(false) {
        let Ok(a) = a else { return false };
        let key = a.key.as_ref();
        let Ok(value) = std::str::from_utf8(&a.value) else { return false };
        if key == b"xmlns" {
            if value != crate::ns::MAIN && value != crate::ns::MAIN_STRICT {
                return false;
            }
            default = true;
        } else if let Some(prefix) = key.strip_prefix(b"xmlns:") {
            let Ok(prefix) = std::str::from_utf8(prefix) else { return false };
            if !crate::ns::NAMESPACES.iter().any(|(p, uri)| *p == prefix && *uri == value) {
                return false;
            }
        }
    }
    default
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

/// One row read by the tree reader, inside the root's start tag so that its names resolve as
/// they do in the part.
fn tree_row(root: &str, row: &str, opts: &Options<'_>) -> Option<El> {
    let mut wrapped = String::with_capacity(root.len() + row.len() + 40);
    wrapped.push_str(root);
    wrapped.push_str("<sheetData>");
    wrapped.push_str(row);
    wrapped.push_str("</sheetData></worksheet>");
    let mut out = None;
    let (_, err) = opts.parse_streaming_partial(wrapped.as_bytes(), &["row"], |el| {
        out = Some(el);
        Ok::<(), craft_xml::Error>(())
    });
    if err.is_some() {
        return None;
    }
    out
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
}

impl<'a> Scanner<'a> {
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
    fn row(&mut self, max_attrs: usize, max_cells: usize) -> Option<RawRow<'_, 'a>> {
        self.attrs.clear();
        self.cells.clear();
        if !self.open("row") {
            return None;
        }
        let empty = self.attributes(max_attrs)?;
        let own = 0..self.attrs.len();
        if !empty {
            loop {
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
                if self.cells.len() >= max_cells {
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
                            let mark = self.attrs.len();
                            let v = self.leaf("v", max_attrs)?;
                            // `<v>`'s own attributes are not read.
                            self.attrs.truncate(mark);
                            cell.v = Some(v);
                        } else if self.open("f") {
                            if cell.f.is_some() {
                                return None;
                            }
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
        Some(RawRow { attrs: &self.attrs, own, cells: &self.cells })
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

    /// The fast path reads `xml` as the tree reader does.
    fn same(xml: &str) {
        let fast = read(xml.as_bytes(), Limits::default()).expect("the fast path reads this part");
        let (rows, counts, root) = tree(xml);
        assert_eq!(fast.rows, rows);
        assert_eq!((fast.reader.rows, fast.reader.dropped, fast.reader.dropped_cells), counts);
        let (rest, _) =
            crate::package::part_options(Limits::default()).parse_streaming_partial(&fast.tree, &["row"], |_| Ok::<(), craft_xml::Error>(()));
        assert_eq!(rest.map(empty_data), root);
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
            assert!(read(xml.as_bytes(), Limits::default()).is_none(), "{xml}");
        }
        let mut utf16 = vec![0xFF, 0xFE];
        utf16.extend(sheet("", data).encode_utf16().flat_map(u16::to_le_bytes));
        assert!(read(&utf16, Limits::default()).is_none());
    }
}
