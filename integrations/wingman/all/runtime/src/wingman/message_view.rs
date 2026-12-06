//! Presentation only: every clipboard action borrows original bytes; nothing here executes code.
use super::{Host, composer, math_preview, mermaid, message_math};
use crate::Labels;
use egui::{Label, Ui, WidgetText};
use std::{
    ops::Range,
    sync::atomic::{AtomicU64, Ordering},
};

/// Moves with a single message, including from the streaming row into completed or archived
/// history. A pruned line drops its disclosures; identical text in another row starts fresh.
pub(super) struct MessageView {
    pub(super) id: u64,
    source_blocks: Vec<usize>,
}

impl Default for MessageView {
    fn default() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self { id: NEXT.fetch_add(1, Ordering::Relaxed), source_blocks: Vec::new() }
    }
}

#[derive(Default)]
pub(super) struct ReplyViews {
    pub(super) thinking: MessageView,
    pub(super) answer: MessageView,
}

pub(super) struct Fence<'a> {
    pub(super) start: usize,
    pub(super) language: &'a str,
    pub(super) body: &'a str,
    pub(super) closed: bool,
    pub(super) finished: bool,
}

fn without_line_ending(text: &str) -> &str {
    text.strip_suffix("\r\n").or_else(|| text.strip_suffix('\n')).unwrap_or(text)
}

impl MessageView {
    pub(super) fn code_block<S: Default>(&mut self, host: &impl Host<S>, ui: &mut Ui, l: impl Labels, fence: Fence<'_>, left: &mut usize) {
        let Fence { start, language, body, closed, finished } = fence;
        let diagram = language.eq_ignore_ascii_case("mermaid");
        let equation = ["math", "latex", "tex"].iter().any(|tag| language.eq_ignore_ascii_case(tag));
        let size_limit = if diagram { mermaid::MAX_SOURCE_BYTES } else { super::math::MAX_SOURCE_BYTES };
        let preview = closed && (diagram || equation) && *left != 0 && body.len() <= size_limit;
        if preview {
            *left -= 1;
        }
        let mut source = preview && self.source_blocks.contains(&start);
        ui.horizontal_wrapped(|ui| {
            if language.len() > 32 {
                ui.weak(l.tr("Code"));
            } else if !language.is_empty() {
                ui.weak(language);
            }
            if (closed || finished) && ui.small_button(l.tr("Copy code")).clicked() {
                ui.ctx().copy_text(body.to_owned());
            }
            if preview && ui.toggle_value(&mut source, l.tr("Source")).changed() {
                if source {
                    self.source_blocks.push(start);
                } else {
                    self.source_blocks.retain(|&s| s != start);
                }
            }
        });
        if preview && !source {
            let result = if diagram { mermaid::show(ui, body) } else { math_preview::draw(ui, body.trim(), true, l) };
            match result {
                Ok(()) => return,
                Err(reason) => {
                    ui.weak(l.tr(reason));
                }
            }
        } else if closed && (diagram || equation) && !preview {
            ui.weak(l.tr(if body.len() > size_limit {
                "This block is too large to preview; showing source."
            } else {
                "Preview limit reached; showing source."
            }));
        }
        let lang = if closed && language.len() <= 32 { language } else { "" };
        draw_source(host, ui, l, lang, body);
    }
}

fn label(ui: &mut Ui, text: &str, start: usize, refs: &[Range<usize>]) {
    if text.is_empty() {
        return;
    }
    let first = refs.partition_point(|s| s.start < start);
    let mut local = refs[first..].iter().take_while(|s| s.end <= start + text.len()).map(|s| s.start - start..s.end - start).peekable();
    let label: WidgetText = if local.peek().is_some() { composer::reference_layout(ui, text, local).into() } else { text.into() };
    ui.add(Label::new(label).wrap().selectable(true));
}

pub(super) fn prose(ui: &mut Ui, l: impl Labels, raw: &str, start: usize, refs: &[Range<usize>], left: &mut usize) {
    if raw.contains('|') && raw.contains(['$', '\\']) {
        crate::markdown::visit_tables(ui, raw, |ui, span, table| {
            let offset = start + span.start;
            if table {
                crate::markdown::show(ui, &raw[span], offset, refs);
            } else {
                prose_part(ui, l, &raw[span], offset, refs, left);
            }
        });
    } else {
        prose_part(ui, l, raw, start, refs, left);
    }
}

fn prose_part(ui: &mut Ui, l: impl Labels, raw: &str, start: usize, refs: &[Range<usize>], left: &mut usize) {
    let text = without_line_ending(raw);
    let spans = if text.contains(['$', '\\']) { message_math::spans(text, *left, start, refs) } else { Vec::new() };
    *left -= spans.len();
    let mut at = 0;
    let mut remaining = spans.as_slice();
    loop {
        let count = remaining.iter().take_while(|s| !s.display).count();
        let (inline, rest) = remaining.split_at(count);
        let until = rest.first().map_or(text.len(), |s| s.outer.start);
        let tail_end = if rest.is_empty() { until } else { at + without_line_ending(&text[at..until]).len() };
        if inline.is_empty() {
            // Preserve message-relative offsets for highlighted workbook references. Mixed
            // inline equation runs still use the workbook's native wrapping layout below.
            if at < tail_end {
                crate::markdown::show(ui, &text[at..tail_end], start + at, refs);
            }
        } else {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                for s in inline {
                    label(ui, &text[at..s.outer.start], start + at, refs);
                    if math_preview::draw(ui, &text[s.body.clone()], false, l).is_err() {
                        label(ui, &text[s.outer.clone()], start + s.outer.start, refs);
                    }
                    at = s.outer.end;
                }
                label(ui, &text[at..tail_end], start + at, refs);
            });
        }
        let Some((s, next)) = rest.split_first() else { break };
        if let Err(reason) = math_preview::draw(ui, text[s.body.clone()].trim(), true, l) {
            ui.weak(l.tr(reason));
            label(ui, &text[s.outer.clone()], start + s.outer.start, refs);
        }
        at = s.outer.end;
        let after = &text[at..];
        at += if after.starts_with("\r\n") { 2 } else { usize::from(after.starts_with('\n')) };
        remaining = next;
    }
}

// Bound tokenization *before* constructing a layout, including for a single line with no newline.
const MAX_BYTES: usize = 8 * 1024;
const MAX_LINES: usize = 64;

fn visible_source(source: &str) -> (&str, bool) {
    let source = source.strip_suffix("\r\n").or_else(|| source.strip_suffix('\n')).unwrap_or(source);
    let prefix = &source[..source.floor_char_boundary(MAX_BYTES.min(source.len()))];
    let preview = prefix.match_indices('\n').nth(MAX_LINES - 1).map_or(prefix, |(end, _)| {
        let through_line = &prefix[..end];
        through_line.strip_suffix('\r').unwrap_or(through_line)
    });
    (preview, preview.len() < source.len())
}

fn draw_source<S: Default>(host: &impl Host<S>, ui: &mut Ui, l: impl Labels, lang: &str, body: &str) {
    use egui_extras::syntax_highlighting::{CodeTheme, highlight};
    let (mut text, truncated) = visible_source(body);
    let font = egui::TextStyle::Monospace.resolve(ui.style());
    let language = lang.to_ascii_lowercase();
    let (bg, ring) = host.code_colors(ui);
    let response = ui.add(
        egui::TextEdit::multiline(&mut text)
            .font(egui::TextStyle::Monospace)
            .background_color(bg)
            .desired_width(f32::INFINITY)
            .desired_rows(1)
            .cursor_at_end(false)
            .layouter(&mut |ui, buf, width| {
                let mut job = host
                    .highlight(ui, &language, buf.as_str(), &font, width)
                    .unwrap_or_else(|| highlight(ui.ctx(), ui.style(), &CodeTheme::from_style(ui.style()), buf.as_str(), &language));
                job.wrap.max_width = width;
                job.keep_trailing_whitespace = true;
                ui.fonts_mut(|f| f.layout_job(job))
            }),
    );
    ui.ctx().accesskit_node_builder(response.id, |node| node.set_label(l.tr("Code preview")));
    if response.has_focus() {
        ui.painter().rect_stroke(response.rect, 2., egui::Stroke::new(2., ring), egui::StrokeKind::Inside);
    }
    if truncated {
        ui.label(l.tr("Showing only the beginning of this code block."));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wingman::Thread;

    #[test]
    fn preview_limits_preserve_utf8_and_crlf_source() {
        let long = format!("{}🌱", "x".repeat(MAX_BYTES - 1));
        let (shown, truncated) = visible_source(&long);
        assert!(truncated && long.starts_with(shown) && shown.ends_with('x'));
        let lines = "  行\r\n".repeat(MAX_LINES + 1);
        let (shown, truncated) = visible_source(&lines);
        assert!(truncated && lines.starts_with(shown) && shown.ends_with('行'));
        assert_eq!(shown.lines().count(), MAX_LINES);
        assert_eq!(visible_source("  x\r\n\r\n"), ("  x\r\n", false));
    }

    #[test]
    fn completed_answer_keeps_its_live_disclosure_without_sharing_identical_fences() {
        let fence = "```math\na+b\n```";
        let mut thread = Thread::default();
        thread.line("You", "An earlier message");
        let mut live = ReplyViews::default();
        live.answer.source_blocks.push(8);
        let answer_id = live.answer.id;
        thread.assistant_line("Assistant", fence, fence, true, live);
        // Emulate removal of the older row and preserve the two independently-owned messages.
        thread.log.pop_front();
        assert_ne!(thread.log[0].view.id, answer_id);
        assert!(thread.log[0].view.source_blocks.is_empty());
        assert_eq!(thread.log[1].view.id, answer_id);
        assert_eq!(thread.log[1].view.source_blocks, [8]);
        let mut next = Thread::default();
        next.assistant_line("Assistant", fence, fence, true, ReplyViews::default());
        assert!(next.log.iter().all(|line| line.view.id != answer_id && line.view.source_blocks.is_empty()));
    }
}
