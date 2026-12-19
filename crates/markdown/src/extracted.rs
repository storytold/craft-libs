//! Markdown export for extracted text: one line per paragraph, conservative markup escaping,
//! styled runs, pipe tables and explicit page separators. Unlike [`crate::export`], this mode
//! does not infer a word-processing document or normalize its block structure. Callers keep
//! layout/reading-order detection and bound the amount of supplied text and table data.
// Extracted from PDFCraft's Markdown writer (Adrian), including the empty-run correction
// by jonathanwxh-cell. The source remains shared here rather than copied into app adapters.

const MAX_HEADING: u8 = 6;
/// Deepest list level written (CommonMark sets no nesting limit, so the writer bounds hostile
/// input itself). Items claiming a deeper level flatten onto it.
const MAX_LIST_DEPTH: u8 = 6;
/// Largest ordered number CommonMark 0.31.2 §5.2 reads: at most nine digits. A larger number
/// makes the item a plain paragraph, since no marker could carry it.
const MAX_ORDERED_NUMBER: u64 = 999_999_999;
/// Largest span represented by a table cell, matching the supported pipe-table grid.
pub const MAX_SPAN: usize = 63;

fn md_text(s: &str) -> String {
    crate::escaping::escape(s, true)
}

/// A table cell supplied by the caller's existing model, without a second table allocation.
pub trait TableCell {
    fn text(&self) -> &str;
    fn bold(&self) -> bool {
        false
    }
    fn italic(&self) -> bool {
        false
    }
    fn span(&self) -> usize {
        1
    }
}

/// `line` with its start escaped where Markdown would read a list item there (`- `, `+ `,
/// `1. `, `1) `); the other block markers (`#`, `>`) are escaped by [`md_text`] already.
fn block_start(line: String) -> String {
    let digits = line.bytes().take_while(u8::is_ascii_digit).count();
    match line.as_bytes().get(digits) {
        Some(b'.' | b')') if digits > 0 => format!("{}\\{}", line.get(..digits).unwrap_or_default(), line.get(digits..).unwrap_or_default()),
        Some(b'-' | b'+') if digits == 0 => format!("\\{line}"),
        _ => line,
    }
}

/// `text` (already escaped) in bold and/or italic, its outer spaces kept outside. `open` and
/// `close` say whether `*` markers would be read as emphasis on that side;
/// where they would not, as in `foo` + bold `.` + `bar`, the run is wrapped in HTML tags, which
/// CommonMark takes inline. The text's own outer spaces count as a side that marks.
pub fn emphasis(text: &str, bold: bool, italic: bool, open: bool, close: bool) -> String {
    let core = text.trim();
    if core.is_empty() || !(bold || italic) {
        return text.to_string();
    }
    let lead = text.get(..text.len().saturating_sub(text.trim_start().len())).unwrap_or_default();
    let trail = text.get(text.trim_end().len()..).unwrap_or_default();
    let markers = (open || !lead.is_empty()) && (close || !trail.is_empty());
    let (before, after) = match (markers, bold, italic) {
        (true, true, true) => ("***", "***"),
        (true, true, false) => ("**", "**"),
        (true, false, _) => ("*", "*"),
        (false, true, true) => ("<strong><em>", "</em></strong>"),
        (false, true, false) => ("<strong>", "</strong>"),
        (false, false, _) => ("<em>", "</em>"),
    };
    format!("{lead}{before}{core}{after}{trail}")
}

/// A paragraph's runs (text, bold, italic) as one line of Markdown. Neighbouring runs in the
/// same style are joined first, so two bold runs never meet as `****`.
pub fn paragraph(runs: &[(&str, bool, bool)]) -> String {
    let mut merged: Vec<(String, bool, bool)> = Vec::new();
    for &(text, bold, italic) in runs {
        let text = md_text(text);
        if text.is_empty() {
            continue;
        }
        match merged.last_mut() {
            Some(last) if last.1 == bold && last.2 == italic => last.0.push_str(&text),
            _ => merged.push((text, bold, italic)),
        }
    }
    let mut out = String::new();
    for (k, (text, bold, italic)) in merged.iter().enumerate() {
        let core = text.trim();
        let open = marks(core.chars().next(), out.chars().last());
        // Markers of a styled neighbour right next to these would join them into one run.
        let close = match merged.get(k.saturating_add(1)) {
            Some((next, b, i)) if (*b || *i) && !next.starts_with(char::is_whitespace) => false,
            next => marks(core.chars().last(), next.and_then(|(n, ..)| n.chars().next())),
        };
        out.push_str(&emphasis(text, *bold, *italic, open, close));
    }
    out
}

/// Whether a `*` marker between the text's `edge` character and the `outside` one is read as
/// emphasis (CommonMark's flanking rules for `*`): always next to a space or the line's edge,
/// never next to another `*`, and otherwise unless the text's edge is punctuation while the
/// outside is a letter or digit.
fn marks(edge: Option<char>, outside: Option<char>) -> bool {
    match (edge, outside) {
        (_, None) => true,
        (_, Some(o)) if o.is_whitespace() => true,
        (_, Some('*')) => false,
        (Some(e), Some(o)) => e.is_alphanumeric() || o.is_ascii_punctuation(),
        (None, Some(_)) => false,
    }
}

fn cell(c: &impl TableCell) -> String {
    emphasis(&md_text(c.text()), c.bold(), c.italic(), true, true)
}

/// A list item's marker, as CommonMark 0.31.2 §5.2 reads one: a bullet, or an ordered item's
/// number. A number §5.2 cannot read (more than nine digits, above `MAX_ORDERED_NUMBER`) is
/// written as a plain paragraph.
pub enum ListMarker {
    /// A bullet, written `-`.
    Bullet,
    /// An ordered item, written `N.` with the given number. Only the first item's number sets
    /// an ordered list's start (CommonMark 0.31.2 §5.3): a Markdown reader does not keep the
    /// numbers of later items.
    Ordered(u64),
}

impl ListMarker {
    fn ordered(&self) -> bool {
        matches!(self, Self::Ordered(_))
    }
}

/// A list still being written: the last block in `blocks` holds its items.
struct ListOpen {
    last_depth: u8,
    last_ordered: bool,
    /// The content column of the item last written at each depth 0..=last_depth: where a
    /// child item's marker sits, its parent marker's width plus one space.
    columns: Vec<usize>,
}

/// Incremental block writer. Input text is escaped; no caller-provided markup is trusted.
#[derive(Default)]
pub struct Writer {
    blocks: Vec<String>,
    /// The list whose items [`Writer::list_item`] is still appending to the last block.
    list: Option<ListOpen>,
}

impl Writer {
    /// Create an empty extracted-text document.
    pub fn new() -> Self {
        Self::default()
    }

    /// Append a paragraph or heading (levels above six are clamped). Heading weight comes
    /// from its heading marker; callers may still supply italic runs.
    pub fn paragraph(&mut self, runs: &[(&str, bool, bool)], level: u8) {
        let text = paragraph(runs);
        let text = text.trim();
        if text.is_empty() {
            return;
        }
        // A new block ends any open list: `finish` separates blocks with a blank line, so the
        // paragraph cannot become a lazy continuation of the list's last item (§5.3).
        self.list = None;
        self.blocks.push(match level {
            0 => block_start(text.to_string()),
            l => format!("{} {text}", "#".repeat(usize::from(l.min(MAX_HEADING)))),
        });
    }

    /// Append a list item (CommonMark 0.31.2 §5.2, list items, and §5.3, lists). Consecutive
    /// items form one tight list: items joined by single newlines in one block, which
    /// `finish` separates from the other blocks with a blank line, so a following paragraph
    /// cannot become a lazy continuation of the last item. A child item is indented to its
    /// parent item's content column, the parent marker's width plus one space, computed from
    /// the actual parent markers. `depth` is clamped to at most one more than the previous
    /// item's depth (the first item starts the list at level 0) and to `MAX_LIST_DEPTH`, onto
    /// which deeper items flatten. A number §5.2 cannot read writes the item as a plain
    /// paragraph. Only the first item's number sets an ordered list's start (§5.3): a Markdown
    /// reader does not keep the numbers of later items. Item text is escaped exactly as
    /// paragraph text, and its start with the same [`block_start`] rule, so `- 1. x` can never
    /// become a nested list and `#` never a heading. Item text empty after escaping is
    /// skipped, as an empty paragraph is. Where CommonMark would otherwise misread the
    /// structure, the item is separated from the previous one by a blank line: a change of
    /// marker kind at the same depth, and an ordered item whose number is not 1 and does not
    /// continue the same list as the previous item's sibling (§5.3: only a start of 1 may
    /// interrupt a paragraph, or it becomes lazy continuation text).
    pub fn list_item(&mut self, runs: &[(&str, bool, bool)], marker: ListMarker, depth: u8) {
        if let ListMarker::Ordered(n) = marker
            && n > MAX_ORDERED_NUMBER
        {
            self.paragraph(runs, 0);
            return;
        }
        let text = paragraph(runs);
        let text = text.trim();
        if text.is_empty() {
            return;
        }
        let text = block_start(text.to_string());
        // The first item starts the list at level 0; a later item sits at most one level
        // deeper than the one before it, and never below MAX_LIST_DEPTH.
        let depth = match self.list.as_ref() {
            None => 0,
            Some(l) => depth.min(l.last_depth.saturating_add(1)).min(MAX_LIST_DEPTH),
        };
        let separate = match self.list.as_ref() {
            // The block boundary already separates the first item.
            None => false,
            Some(l) => match marker {
                // Bullets and a start of 1 may interrupt a paragraph (§5.3), so only a
                // same-depth change of marker kind needs the blank line.
                ListMarker::Bullet | ListMarker::Ordered(1) => l.last_depth == depth && l.last_ordered != marker.ordered(),
                // A number other than 1 cannot (§5.3): unless it continues the same list as
                // the previous item's sibling, it would be read into that item's text.
                ListMarker::Ordered(_) => !(l.last_depth == depth && l.last_ordered),
            },
        };
        let indent = if depth == 0 { 0 } else { self.list.as_ref().map_or(0, |l| l.columns.get(usize::from(depth) - 1).copied().unwrap_or(0)) };
        let marker_text = match marker {
            ListMarker::Bullet => "-".to_string(),
            ListMarker::Ordered(n) => format!("{n}."),
        };
        let line = format!("{}{} {}", " ".repeat(indent), marker_text, text);
        if self.list.is_some()
            && let Some(block) = self.blocks.last_mut()
        {
            block.push_str(if separate { "\n\n" } else { "\n" });
            block.push_str(&line);
        } else {
            self.blocks.push(line);
        }
        let column = indent + marker_text.len() + 1;
        match self.list.as_mut() {
            Some(l) => {
                l.last_depth = depth;
                l.last_ordered = marker.ordered();
                l.columns.truncate(usize::from(depth));
                l.columns.push(column);
            }
            None => self.list = Some(ListOpen { last_depth: depth, last_ordered: marker.ordered(), columns: vec![column] }),
        }
    }

    /// Append a pipe table with the first row as its header. Short rows are padded to the
    /// widest row, and each span is clamped to 1..=MAX_SPAN. Callers bound input rows/cells.
    /// As any new block, a table ends any open list.
    pub fn table<C: TableCell>(&mut self, rows: &[Vec<C>]) {
        let span = |c: &C| c.span().clamp(1, MAX_SPAN);
        let width = rows.iter().map(|r| r.iter().map(span).fold(0usize, usize::saturating_add)).max().unwrap_or(0);
        if width == 0 {
            return;
        }
        self.list = None;
        let mut lines = Vec::with_capacity(rows.len().saturating_add(1));
        for (i, row) in rows.iter().enumerate() {
            let mut cells: Vec<String> = Vec::with_capacity(width);
            for c in row {
                cells.push(cell(c));
                cells.extend(std::iter::repeat_n(String::new(), span(c).saturating_sub(1)));
            }
            cells.resize(width, String::new());
            lines.push(format!("| {} |", cells.join(" | ")));
            if i == 0 {
                lines.push(format!("|{}", " --- |".repeat(width)));
            }
        }
        self.blocks.push(lines.join("\n"));
    }

    /// Append a thematic break, including consecutive and leading page separators. As any new
    /// block, a page break ends any open list.
    pub fn page_break(&mut self) {
        self.list = None;
        self.blocks.push("---".into());
    }

    /// Join blocks with blank lines and finish with a newline (also for an empty document).
    pub fn finish(self) -> String {
        let mut out = self.blocks.join("\n\n");
        out.push('\n');
        out
    }
}
#[cfg(test)]
mod tests {
    use super::paragraph;

    #[test]
    fn empty_or_control_run_does_not_split_styled_runs() {
        assert_eq!(paragraph(&[("hello", true, false), ("", false, false), ("world", true, false)]), "**helloworld**");
        assert_eq!(paragraph(&[("hello", true, false), ("\u{1}", false, false), ("world", true, false)]), "**helloworld**");
    }

    #[test]
    fn empty_styled_run_does_not_affect_neighbor_emphasis() {
        assert_eq!(paragraph(&[("x", true, false), ("", false, true)]), "**x**");
        assert_eq!(paragraph(&[("foo", false, false), (".", true, false), ("", true, true), ("bar", false, false)]), "foo<strong>.</strong>bar");
        // Empty/control runs between differently styled runs still look ahead to the next non-empty run.
        assert_eq!(paragraph(&[("bold", true, false), ("", false, false), ("italic", false, true)]), "<strong>bold</strong>*italic*");
        assert_eq!(paragraph(&[("bold", true, false), ("\u{1}", false, false), (" italic", false, true)]), "**bold** *italic*");
        // Leading empty/control runs do not affect the opening delimiter.
        assert_eq!(paragraph(&[("", false, true), ("\u{1}", true, false), ("lead", true, false)]), "**lead**");
        // All-empty/control paragraphs produce empty output.
        assert_eq!(paragraph(&[("", true, false), ("\u{1}", false, true), ("\u{7f}", false, false)]), "");
    }
}

#[cfg(test)]
mod writer_tests {
    use super::*;
    use crate::parse;
    use craft_flow::FBlock;

    struct Cell(&'static str, usize);
    impl TableCell for Cell {
        fn text(&self) -> &str {
            self.0
        }
        fn span(&self) -> usize {
            self.1
        }
    }

    #[test]
    fn preserves_block_spacing_heading_clamp_and_table_spans() {
        let mut w = Writer::new();
        w.page_break();
        w.paragraph(&[("12. item\nnext", false, false)], 0);
        w.paragraph(&[("Title", false, true)], 255);
        w.table(&[vec![Cell("A|B", 2)], vec![Cell("C", 0)]]);
        w.page_break();
        assert_eq!(w.finish(), "---\n\n12\\. item next\n\n###### *Title*\n\n| A\\|B |  |\n| --- | --- |\n| C |  |\n\n---\n");
        assert_eq!(Writer::new().finish(), "\n");
    }

    #[test]
    fn control_filter_and_literal_punctuation_stay_explicit() {
        assert_eq!(paragraph(&[("\0\u{7f}\u{fffe}\u{ffff}\n\r\t#!&", false, false)]), "   \\#\\!\\&");
        // Ordinary export retains its existing newline/control policy and #/! behavior.
        assert_eq!(crate::escaping::escape("\0\n#!\u{c}\u{e}&", false), "\0\n#!\\&");
    }

    /// The list items in the written Markdown: (ordered, level, start, text) per item.
    fn items(md: &str) -> Vec<(bool, u8, u32, String)> {
        parse(md)
            .blocks
            .into_iter()
            .filter_map(|b| match b {
                FBlock::Para(p) => p.list.map(|l| (l.ordered, l.level, l.start, p.text())),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn flat_bullets_form_one_tight_list() {
        let mut w = Writer::new();
        for text in ["alpha", "beta", "gamma"] {
            w.list_item(&[(text, false, false)], ListMarker::Bullet, 0);
        }
        let md = w.finish();
        // Tight (§5.3): three items on three lines, no blank line between them.
        assert_eq!(md.lines().count(), 3);
        assert_eq!(items(&md), vec![(false, 0, 1, "alpha".into()), (false, 0, 1, "beta".into()), (false, 0, 1, "gamma".into())]);
    }

    #[test]
    fn an_ordered_list_keeps_the_start_of_its_first_item() {
        let mut w = Writer::new();
        w.list_item(&[("gamma", false, false)], ListMarker::Ordered(3), 0);
        w.list_item(&[("delta", false, false)], ListMarker::Ordered(4), 0);
        // §5.3: the parser takes the start from the first item and disregards the rest.
        assert_eq!(items(&w.finish()), vec![(true, 0, 3, "gamma".into()), (true, 0, 3, "delta".into())]);
    }

    #[test]
    fn a_child_item_nests_under_a_bullet_parent() {
        let mut w = Writer::new();
        w.list_item(&[("alpha", false, false)], ListMarker::Bullet, 0);
        w.list_item(&[("alpha.one", false, false)], ListMarker::Bullet, 1);
        w.list_item(&[("beta", false, false)], ListMarker::Bullet, 0);
        assert_eq!(items(&w.finish()), vec![(false, 0, 1, "alpha".into()), (false, 1, 1, "alpha.one".into()), (false, 0, 1, "beta".into())]);
    }

    #[test]
    fn a_child_item_nests_under_an_ordered_parent() {
        // An ordered marker is wider than a bullet, so the child must sit at the parent's
        // own content column, not at a bullet's two spaces (§5.2).
        let mut w = Writer::new();
        w.list_item(&[("alpha", false, false)], ListMarker::Ordered(1), 0);
        w.list_item(&[("alpha.one", false, false)], ListMarker::Ordered(2), 1);
        w.list_item(&[("beta", false, false)], ListMarker::Ordered(3), 0);
        assert_eq!(items(&w.finish()), vec![(true, 0, 1, "alpha".into()), (true, 1, 2, "alpha.one".into()), (true, 0, 1, "beta".into())]);
    }

    #[test]
    fn children_of_a_wide_ordered_marker_sit_at_its_content_column() {
        // `10. ` is four columns wide, so each child sits at exactly four spaces, whatever its
        // own marker: the parent's content column (§5.2), not a bullet's two spaces.
        let mut w = Writer::new();
        w.list_item(&[("a", false, false)], ListMarker::Ordered(10), 0);
        w.list_item(&[("b", false, false)], ListMarker::Bullet, 1);
        w.list_item(&[("c", false, false)], ListMarker::Ordered(1), 1);
        let md = w.finish();
        assert!(md.contains("\n    - b"), "{md}");
        assert!(md.contains("\n    1. c"), "{md}");
        assert_eq!(items(&md), vec![(true, 0, 10, "a".into()), (false, 1, 1, "b".into()), (true, 1, 1, "c".into())]);
    }

    #[test]
    fn a_number_other_than_one_under_a_parent_stays_a_nested_list() {
        // §5.3: only a start of 1 may interrupt a paragraph, so the child needs the blank
        // line, or it would be read into the parent item's own text.
        let mut w = Writer::new();
        w.list_item(&[("alpha", false, false)], ListMarker::Bullet, 0);
        w.list_item(&[("three", false, false)], ListMarker::Ordered(3), 1);
        assert_eq!(items(&w.finish()), vec![(false, 0, 1, "alpha".into()), (true, 1, 3, "three".into())]);
    }

    #[test]
    fn a_number_other_than_one_after_another_kind_stays_a_list() {
        let mut w = Writer::new();
        w.list_item(&[("alpha", false, false)], ListMarker::Bullet, 0);
        w.list_item(&[("three", false, false)], ListMarker::Ordered(3), 0);
        let md = w.finish();
        // The blank line keeps the ordered item from becoming lazy continuation of the
        // bullet item's paragraph (§5.3).
        assert!(md.contains("\n\n3. three"));
        assert_eq!(items(&md), vec![(false, 0, 1, "alpha".into()), (true, 0, 3, "three".into())]);
    }

    #[test]
    fn a_change_of_marker_kind_starts_another_list() {
        let mut w = Writer::new();
        w.list_item(&[("alpha", false, false)], ListMarker::Bullet, 0);
        w.list_item(&[("one", false, false)], ListMarker::Ordered(1), 0);
        let md = w.finish();
        assert!(md.contains("\n\n1. one"));
        assert_eq!(items(&md), vec![(false, 0, 1, "alpha".into()), (true, 0, 1, "one".into())]);
    }

    #[test]
    fn a_paragraph_after_a_list_stays_a_paragraph() {
        let mut w = Writer::new();
        w.list_item(&[("alpha", false, false)], ListMarker::Bullet, 0);
        w.list_item(&[("beta", false, false)], ListMarker::Bullet, 0);
        w.paragraph(&[("after", false, false)], 0);
        let md = w.finish();
        assert_eq!(items(&md), vec![(false, 0, 1, "alpha".into()), (false, 0, 1, "beta".into())]);
        // It must not become a lazy continuation of the last item (§5.3).
        assert!(matches!(parse(&md).blocks.last(), Some(FBlock::Para(p)) if p.list.is_none() && p.text() == "after"));
    }

    #[test]
    fn hostile_item_text_stays_item_text() {
        let hostile = ["# heading?", "1. item", "- dash", "* star", "[x] task", "> quote", "+ plus", "1) paren", "\u{1}", "   "];
        let mut w = Writer::new();
        for text in hostile {
            w.list_item(&[(text, false, false)], ListMarker::Bullet, 0);
        }
        let md = w.finish();
        // The control character and the spaces vanish, as in a paragraph. Everything else
        // stays an item: no heading, no nested list, no emphasis, no GFM task marker, no
        // block quote and no `+` or `1)` marker of a second list.
        assert_eq!(parse(&md).blocks.len(), 8);
        assert_eq!(
            items(&md),
            vec![
                (false, 0, 1, "# heading?".into()),
                (false, 0, 1, "1. item".into()),
                (false, 0, 1, "- dash".into()),
                (false, 0, 1, "* star".into()),
                (false, 0, 1, "[x] task".into()),
                (false, 0, 1, "> quote".into()),
                (false, 0, 1, "+ plus".into()),
                (false, 0, 1, "1) paren".into())
            ]
        );
    }

    #[test]
    fn a_depth_jump_is_clamped_and_deeper_items_flatten_onto_the_cap() {
        let mut w = Writer::new();
        w.list_item(&[("base", false, false)], ListMarker::Bullet, 0);
        w.list_item(&[("deep", false, false)], ListMarker::Bullet, 9);
        for (depth, text) in [(0u8, "l0"), (1, "l1"), (2, "l2"), (3, "l3"), (4, "l4"), (5, "l5"), (6, "l6")] {
            w.list_item(&[(text, false, false)], ListMarker::Bullet, depth);
        }
        w.list_item(&[("flat", false, false)], ListMarker::Bullet, 9);
        let levels: Vec<u8> = items(&w.finish()).iter().map(|i| i.1).collect();
        assert_eq!(levels, vec![0, 1, 0, 1, 2, 3, 4, 5, 6, 6]);
    }

    #[test]
    fn a_number_commonmark_cannot_read_is_a_plain_paragraph() {
        let mut w = Writer::new();
        w.list_item(&[("small", false, false)], ListMarker::Ordered(1), 0);
        w.list_item(&[("big", false, false)], ListMarker::Ordered(1_000_000_000), 0);
        let md = w.finish();
        assert_eq!(items(&md), vec![(true, 0, 1, "small".into())]);
        assert!(matches!(parse(&md).blocks.last(), Some(FBlock::Para(p)) if p.list.is_none() && p.text() == "big"));
    }
}
