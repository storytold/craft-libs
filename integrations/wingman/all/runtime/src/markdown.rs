//! Native Markdown presentation for Wingman transcripts. Source and tool receipts stay untouched.
use egui::{
    Align, FontSelection, Label, RichText, Ui,
    cache::{ComputerMut, FrameCache},
    text::LayoutJob,
};
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
use std::{ops::Range, sync::Arc};

const PREVIEW_BYTES: usize = 32 * 1024;
const MAX_EVENTS: usize = 8192;
const MAX_CELLS: usize = 512;

#[derive(Clone, Copy, Default)]
struct Style {
    strong: usize,
    emphasis: usize,
    strike: usize,
    link: usize,
    code: bool,
    heading: bool,
}
struct Run {
    value: String,
    source: Option<usize>,
    style: Style,
}
type Line = Vec<Run>;
enum Block {
    Text(Line),
    Rule,
    Table(Range<usize>, Vec<Vec<Line>>),
}

fn flush(out: &mut Vec<Block>, line: &mut Line) {
    if !line.is_empty() {
        out.push(Block::Text(std::mem::take(line)));
    }
}

fn parse(text: &str) -> Option<Vec<Block>> {
    let mut blocks = Vec::new();
    let mut line = Line::new();
    let mut style = Style::default();
    let mut lists: Vec<Option<u64>> = Vec::new();
    let mut table: Vec<Vec<Line>> = Vec::new();
    let mut row = Vec::new();
    let mut cells = 0;
    let mut header = false;
    let mut in_table = false;
    let mut table_start = 0;
    let events = Parser::new_ext(text, Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS);
    for (i, (event, range)) in events.into_offset_iter().enumerate() {
        if i >= MAX_EVENTS {
            return None;
        }
        let mut add = |value: &str, style: Style| {
            let source = (text.get(range.clone()) == Some(value)).then_some(range.start);
            line.push(Run { value: value.to_owned(), source, style });
        };
        match event {
            Event::Start(tag) => match tag {
                Tag::Strong => style.strong += 1,
                Tag::Emphasis => style.emphasis += 1,
                Tag::Strikethrough => style.strike += 1,
                Tag::Heading { .. } => style.heading = true,
                Tag::Link { .. } => style.link += 1,
                Tag::CodeBlock(_) => style.code = true,
                Tag::BlockQuote(_) => add("▏ ", style),
                Tag::List(first) => lists.push(first),
                Tag::Item => {
                    flush(&mut blocks, &mut line);
                    let mut marker = "  ".repeat(lists.len().saturating_sub(1).min(8));
                    if let Some(Some(n)) = lists.last_mut() {
                        marker.push_str(&format!("{n}. "));
                        *n = n.saturating_add(1);
                    } else {
                        marker.push_str("• ");
                    }
                    line.push(Run { value: marker, source: None, style });
                }
                Tag::Table(_) => {
                    flush(&mut blocks, &mut line);
                    table_start = range.start;
                    in_table = true;
                }
                Tag::TableHead => header = true,
                Tag::TableCell => {
                    cells += 1;
                    if cells > MAX_CELLS {
                        return None;
                    }
                }
                _ => {}
            },
            Event::End(tag) => match tag {
                TagEnd::Strong => style.strong = style.strong.saturating_sub(1),
                TagEnd::Emphasis => style.emphasis = style.emphasis.saturating_sub(1),
                TagEnd::Strikethrough => style.strike = style.strike.saturating_sub(1),
                TagEnd::Link => style.link = style.link.saturating_sub(1),
                TagEnd::Heading(_) => {
                    flush(&mut blocks, &mut line);
                    style.heading = false;
                }
                TagEnd::CodeBlock => {
                    flush(&mut blocks, &mut line);
                    style.code = false;
                }
                TagEnd::List(_) => {
                    lists.pop();
                }
                TagEnd::Paragraph | TagEnd::Item | TagEnd::BlockQuote(_) if !in_table => flush(&mut blocks, &mut line),
                TagEnd::TableCell => row.push(std::mem::take(&mut line)),
                TagEnd::TableHead | TagEnd::TableRow => {
                    table.push(std::mem::take(&mut row));
                    header = false;
                }
                TagEnd::Table => {
                    blocks.push(Block::Table(table_start..range.end, std::mem::take(&mut table)));
                    in_table = false;
                }
                _ => {}
            },
            Event::Text(v) | Event::Html(v) | Event::InlineHtml(v) => add(&v, Style { strong: style.strong + usize::from(header), ..style }),
            Event::Code(v) => add(&v, Style { code: true, ..style }),
            Event::SoftBreak | Event::HardBreak => add("\n", style),
            Event::Rule => {
                flush(&mut blocks, &mut line);
                blocks.push(Block::Rule);
            }
            Event::TaskListMarker(done) => add(if done { "☑ " } else { "☐ " }, style),
            _ => {}
        }
    }
    flush(&mut blocks, &mut line);
    Some(blocks)
}

#[derive(Default)]
struct ParserCache;
impl ComputerMut<&str, Option<Arc<Vec<Block>>>> for ParserCache {
    fn compute(&mut self, text: &str) -> Option<Arc<Vec<Block>>> {
        parse(text).map(Arc::new)
    }
}

fn line(ui: &mut Ui, runs: &Line, base: usize, refs: &[Range<usize>]) {
    let mut job = LayoutJob::default();
    for run in runs {
        let mut append = |text: &str, reference: bool| {
            let style = run.style;
            let mut rich = RichText::new(text);
            if style.heading {
                rich = rich.heading();
            }
            if style.strong > 0 || style.heading {
                rich = rich.strong();
            }
            if style.emphasis > 0 {
                rich = rich.italics();
            }
            if style.strike > 0 {
                rich = rich.strikethrough();
            }
            if style.code {
                rich = rich.code();
            }
            if reference || style.link > 0 {
                rich = rich.color(ui.visuals().hyperlink_color);
            }
            rich.append_to(&mut job, ui.style(), FontSelection::Default, Align::Center);
        };
        let mut cursor = 0;
        if let Some(first) = run.source.map(|n| n.saturating_add(base)) {
            let end = first.saturating_add(run.value.len());
            for span in refs[refs.partition_point(|s| s.end <= first)..].iter().take_while(|s| s.start < end) {
                let a = span.start.saturating_sub(first).max(cursor);
                let b = span.end.min(end) - first;
                if let (Some(before), Some(marked)) = (run.value.get(cursor..a), run.value.get(a..b)) {
                    append(before, false);
                    append(marked, true);
                    cursor = b;
                }
            }
        }
        append(&run.value[cursor..], false);
    }
    ui.add(Label::new(job).wrap().selectable(true));
}

fn parsed(ui: &Ui, text: &str) -> Option<Arc<Vec<Block>>> {
    if text.len() <= PREVIEW_BYTES {
        ui.ctx().memory_mut(|m| m.caches.cache::<FrameCache<Option<Arc<Vec<Block>>>, ParserCache>>().get(text).clone())
    } else {
        None
    }
}

/// Allow host-specific math rendering between tables. Table cells remain literal text or Markdown.
pub fn visit_tables(ui: &mut Ui, text: &str, mut visit: impl FnMut(&mut Ui, Range<usize>, bool)) {
    let mut at = 0;
    if text.contains('|')
        && let Some(blocks) = parsed(ui, text)
    {
        for block in blocks.iter() {
            if let Block::Table(span, _) = block {
                if at < span.start {
                    visit(ui, at..span.start, false);
                }
                visit(ui, span.clone(), true);
                at = span.end;
            }
        }
    }
    if at < text.len() {
        visit(ui, at..text.len(), false);
    }
}

/// Render display-only prose using sorted, document-relative reference spans.
/// Never loads a linked image or opens a URL in response to assistant output.
pub fn show(ui: &mut Ui, text: &str, start: usize, refs: &[Range<usize>]) {
    if text.is_empty() {
        return;
    }
    let Some(blocks) = parsed(ui, text) else {
        ui.add(Label::new(text).wrap().selectable(true));
        return;
    };
    for (i, block) in blocks.iter().enumerate() {
        match block {
            Block::Rule => {
                ui.separator();
            }
            Block::Text(runs) => line(ui, runs, start, refs),
            Block::Table(_, rows) => {
                let id = ui.next_auto_id().with(("markdown_table", i));
                let width = ui.available_width().clamp(64., 240.);
                egui::ScrollArea::horizontal().id_salt(id).auto_shrink([false, true]).show(ui, |ui| {
                    egui::Grid::new(id.with("cells")).striped(true).min_col_width(32.).max_col_width(width).show(ui, |ui| {
                        for row in rows {
                            for cell in row {
                                line(ui, cell, start, refs);
                            }
                            ui.end_row();
                        }
                    });
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn table_cells_keep_inline_styles_source_ranges_and_escaped_pipes() {
        let src = "| A | B |\n|---|---|\n| **@selection** | \x60x\x60 and a\\|b |";
        let blocks = parse(src).unwrap();
        let [Block::Table(span, rows)] = &blocks[..] else { panic!("expected one table") };
        assert_eq!(&src[span.clone()], src);
        assert_eq!(rows.len(), 2);
        let first = &rows[1][0][0];
        assert!(first.style.strong > 0);
        assert_eq!(first.source, src.find("@selection"));
        assert!(rows[1][1].iter().any(|r| r.style.code && r.value == "x"));
        assert_eq!(rows[1][1].iter().map(|r| r.value.as_str()).collect::<String>(), "x and a|b");
    }
    #[test]
    fn incomplete_table_is_literal_and_pathological_tables_fall_back() {
        assert!(!matches!(parse("a | b\nnot a divider").unwrap().first(), Some(Block::Table(..))));
        let huge = format!("a|b\n---|---\n{}", "x|y\n".repeat(MAX_CELLS));
        assert!(parse(&huge).is_none());
    }

    #[test]
    fn mixed_math_and_tables_render_without_splitting_a_currency_cell() {
        let src = "Outside $x$\n\n| Item | Price |\n|---|---|\n| Pen | $3 |\n\nAfter";
        let ctx = egui::Context::default();
        let mut frame = ctx.run_ui(Default::default(), |ui| {
            let mut seen = Vec::new();
            visit_tables(ui, src, |ui, range, table| {
                seen.push((range.clone(), table));
                if table {
                    show(ui, &src[range.clone()], range.start, &[]);
                }
            });
            assert_eq!(seen.len(), 3);
            assert!(!seen[0].1 && seen[1].1 && !seen[2].1);
            assert!(src[seen[1].0.clone()].contains("| Pen | $3 |"));
            assert_eq!(seen.iter().map(|(r, _)| &src[r.clone()]).collect::<String>(), src);
        });
        frame.textures_delta.clear();
    }
}
