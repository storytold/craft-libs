//! What a report holds, and the texts for copying and for the report file.

use crate::issue::TITLE_CHARS;
use crate::log::{FinishedLog, Log, NAME_CHARS};
use crate::mask::{Masks, ShortTexts, TextKind};
use crate::text::ReportText;

/// Characters that the text for Copy has at most.
pub const COPY_LIMIT: usize = 60_000;
/// Bytes that a report file has at most.
pub const FILE_LIMIT: usize = 4 * 1024 * 1024;
/// Lines at the start of each text, up to the end of the summary.
pub const SUMMARY_LINES: usize = 25;
/// Characters at the start of each text, up to the end of the summary.
pub const SUMMARY_CHARS: usize = 2_500;
/// Characters that one line of the summary has at most.
const SUMMARY_LINE_CHARS: usize = 300;
/// Characters of the one-line heading.
const HEADING_CHARS: usize = SUMMARY_LINE_CHARS;
/// Characters of a crash or freeze entry in the text for Copy.
pub const COPY_ENTRY_CHARS: usize = 4_000;
/// Room for a line that says what was left out.
const NOTE: usize = 100;
/// The least room in which a log is of use.
const LOG_ROOM: usize = 4 * 1024;

/// One part of a report, which the person can tick or untick.
#[derive(Clone, Debug)]
pub struct Section {
    id: &'static str,
    title: &'static str,
    kinds: Vec<&'static str>,
    ticked: bool,
    items: Vec<Item>,
}

#[derive(Clone, Debug)]
enum Item {
    Fact { kinds: Vec<&'static str>, label: String, value: String },
    History { title: &'static str, lines: Vec<(u64, String)> },
    Entries { title: &'static str, entries: Vec<(u64, String)> },
}

impl Section {
    /// A section that is in every report until the person unticks it. The title is text of the app, so it is not masked.
    pub fn new(id: &'static str, title: &'static str) -> Self {
        Self { id, title, kinds: Vec::new(), ticked: true, items: Vec::new() }
    }

    /// Only for reports of one of these kinds: see [`Report::kind`].
    #[must_use]
    pub fn for_kinds(mut self, kinds: &[&'static str]) -> Self {
        self.kinds = kinds.to_vec();
        self
    }

    /// Left out until the person ticks it.
    #[must_use]
    pub fn unticked(mut self) -> Self {
        self.ticked = false;
        self
    }

    /// The id that [`new`](Self::new) got.
    pub fn id(&self) -> &'static str {
        self.id
    }

    /// The heading above the section.
    pub fn title(&self) -> &'static str {
        self.title
    }

    /// Whether the person's box for the section is ticked.
    pub fn is_ticked(&self) -> bool {
        self.ticked
    }

    /// Ticks or unticks the section.
    pub fn set_ticked(&mut self, on: bool) {
        self.ticked = on;
    }

    /// A line `label: value`. An empty value shows as "not known".
    #[must_use]
    pub fn fact(self, label: impl Into<String>, value: impl Into<String>) -> Self {
        self.fact_for_kinds(&[], label, value)
    }

    /// A [`fact`](Self::fact) that is only in reports of one of these kinds.
    #[must_use]
    pub fn fact_for_kinds(mut self, kinds: &[&'static str], label: impl Into<String>, value: impl Into<String>) -> Self {
        self.items.push(Item::Fact { kinds: kinds.to_vec(), label: label.into(), value: value.into() });
        self
    }

    /// A fact whose source gave no answer in time.
    #[must_use]
    pub fn no_answer(self, label: impl Into<String>) -> Self {
        self.fact(label, "did not answer")
    }

    /// Lines about what happened over time, each with its time on a clock that all histories of the report share. When a text
    /// is too long, the oldest lines of all histories go first.
    #[must_use]
    pub fn history(mut self, title: &'static str, lines: impl IntoIterator<Item = (u64, String)>) -> Self {
        self.items.push(Item::History { title, lines: sorted(lines) });
        self
    }

    /// Long entries, such as crashes or freezes, each with its time. The text for Copy has only the newest one, and at most
    /// [`COPY_ENTRY_CHARS`] of it.
    #[must_use]
    pub fn entries(mut self, title: &'static str, entries: impl IntoIterator<Item = (u64, String)>) -> Self {
        self.items.push(Item::Entries { title, entries: sorted(entries) });
        self
    }

    /// The system and the computer, from a snapshot that the app took on a worker.
    #[cfg(feature = "diagnostics")]
    pub fn computer(system: &craft_platform::diagnostics::SystemDiagnostics) -> Self {
        let known = |section: Section, label: &str, value: Option<String>| match value {
            Some(value) => section.fact(label, value),
            None => section,
        };
        let runtime = &system.runtime;
        let name = [Some(system.os.as_str()), system.os_version.as_deref()].into_iter().flatten().collect::<Vec<_>>().join(" ");
        let mut section = Section::new("computer", "Computer").fact("System", name);
        section = known(section, "Kernel or build", system.kernel_version.clone());
        section = section.fact("Processor type of the app", system.architecture);
        section = known(section, "Processor", system.cpu_model.clone());
        section = known(section, "Processors", system.logical_cpus.map(|n| n.to_string()));
        section = known(section, "Memory", system.memory_gib.map(|n| format!("{n} GiB")));
        section = known(section, "Graphics adapter", runtime.graphics_adapter.clone());
        section = known(section, "Graphics backend", runtime.graphics_backend.clone());
        known(section, "Previous frame", runtime.previous_frame_cpu_ms.map(|ms| format!("{ms} ms")))
    }
}

/// The oldest first.
fn sorted(lines: impl IntoIterator<Item = (u64, String)>) -> Vec<(u64, String)> {
    let mut lines: Vec<_> = lines.into_iter().collect();
    lines.sort_by_key(|(at, _)| *at);
    lines
}

/// Whether a part for `kinds` is in a report of `kind`.
fn is_for(kinds: &[&str], kind: Option<&str>) -> bool {
    kinds.is_empty() || kind.is_some_and(|kind| kinds.contains(&kind))
}

/// Everything that a report can hold. [`finish`](Self::finish) makes the texts of it.
#[derive(Clone, Debug)]
pub struct Report {
    app: &'static str,
    when: String,
    kind: Option<(&'static str, &'static str)>,
    answers: Vec<(&'static str, String)>,
    description: String,
    summary: Vec<(String, String)>,
    sections: Vec<Section>,
    logs: Vec<Log>,
}

impl Report {
    /// A report of the app with the name `app`, made at `when`, such as `2026-12-30 14:03`.
    pub fn new(app: &'static str, when: impl Into<String>) -> Self {
        Self {
            app,
            when: when.into(),
            kind: None,
            answers: Vec::new(),
            description: String::new(),
            summary: Vec::new(),
            sections: Vec::new(),
            logs: Vec::new(),
        }
    }

    /// The kind of problem: the id that sections and facts name, and its English text.
    #[must_use]
    pub fn kind(mut self, id: &'static str, text: &'static str) -> Self {
        self.kind = Some((id, text));
        self
    }

    /// A question that the dialog asked for the kind, in English, and its answer.
    #[must_use]
    pub fn answer(mut self, question: &'static str, answer: impl Into<String>) -> Self {
        self.answers.push((question, answer.into()));
        self
    }

    /// What the person wrote.
    #[must_use]
    pub fn description(mut self, text: impl Into<String>) -> Self {
        self.description = text.into();
        self
    }

    /// A line of the summary, the most important first: version and package, system, adapter with driver, displays, how the
    /// last run ended, the last error, then what is out of the ordinary. The kind and the answers stand above these lines.
    #[must_use]
    pub fn summary(mut self, label: impl Into<String>, value: impl Into<String>) -> Self {
        self.summary.push((label.into(), value.into()));
        self
    }

    /// Adds a section after the others.
    #[must_use]
    pub fn section(mut self, section: Section) -> Self {
        self.sections.push(section);
        self
    }

    /// Adds a log to the report file: this run's first, then the earlier ones from the newest on. No other text has a log.
    #[must_use]
    pub fn log(mut self, log: Log) -> Self {
        self.logs.push(log);
        self
    }

    /// The sections, to tick or untick them.
    pub fn sections_mut(&mut self) -> &mut [Section] {
        &mut self.sections
    }

    /// Masks the whole report. Call it on a worker, and again after each change of a box, a word to hide or the description.
    pub fn finish(&self, masks: &Masks) -> FinishedReport {
        let kind = self.kind.map(|(id, _)| id);
        let (masks, start) = masks.with_short_texts(|masks, texts| self.start(masks, texts));
        let masks = &masks;
        let blocks = self
            .sections
            .iter()
            .filter(|s| s.ticked && is_for(&s.kinds, kind))
            .map(|s| Block {
                title: masks.mask_own_words(s.title),
                items: s.items.iter().filter_map(|item| finish_item(item, kind, masks)).collect(),
            })
            .filter(|b: &Block| !b.items.is_empty())
            .collect();
        FinishedReport {
            heading: start.heading,
            issue_title: start.issue_title,
            asked: start.asked,
            description: start.description,
            summary: start.summary,
            blocks,
            logs: self.logs.iter().zip(start.log_names).map(|(log, name)| log.finish_with_name(masks, name)).collect(),
        }
    }

    /// The texts that have a limit, and the description, from which the title comes.
    fn start(&self, masks: &Masks, texts: &mut ShortTexts) -> Start {
        // Masks come before any change of the spaces, because a name can have two spaces or a line break.
        let mut line = |label: &str, value: &str, kind| {
            let joined = masks.mask(&fact_line(label, value), kind).joined(" ");
            texts.add(masks, joined, SUMMARY_LINE_CHARS)
        };
        let mut asked = Vec::new();
        if let Some((_, text)) = self.kind {
            asked.push(line("Kind", text, TextKind::Typed));
        }
        asked.extend(self.answers.iter().map(|(question, answer)| line(question, answer, TextKind::Typed)));
        let summary = self.summary.iter().map(|(label, value)| line(label, value, TextKind::Message)).collect();
        let description = masks.mask(self.description.trim(), TextKind::Typed);
        let title = crate::issue::title_line(&description, self.kind.map(|(_, text)| text), masks);
        let heading =
            format!("{} problem report, {}", self.app, self.when).replace("\r\n", "\n").replace(['\r', '\u{0085}', '\u{2028}', '\u{2029}'], "\n");
        Start {
            heading: texts.add(masks, masks.mask_own_words(&heading).joined(" "), HEADING_CHARS),
            issue_title: texts.add(masks, title, TITLE_CHARS),
            asked,
            description,
            summary,
            log_names: self.logs.iter().map(|log| texts.add(masks, log.masked_name(masks), NAME_CHARS)).collect(),
        }
    }
}

/// The parts of a finished report that decide what else a pick hides.
struct Start {
    heading: ReportText,
    issue_title: ReportText,
    asked: Vec<ReportText>,
    description: ReportText,
    summary: Vec<ReportText>,
    log_names: Vec<ReportText>,
}

/// What stands before the second and each further line of a value, so that it does not look like another fact.
const SET_IN: &str = "\n    ";

fn fact_line(label: &str, value: &str) -> String {
    let value = value.trim();
    format!("{label}: {}", if value.is_empty() { "not known" } else { value })
}

fn finish_item(item: &Item, kind: Option<&str>, masks: &Masks) -> Option<FinishedItem> {
    let mask = |text: &str| masks.mask_picks(masks.mask(text.trim_end(), TextKind::Message).joined(SET_IN));
    let rows = |rows: &[(u64, String)]| rows.iter().enumerate().map(|(i, (at, text))| ((*at, i), mask(text))).collect::<Vec<_>>();
    match item {
        Item::Fact { kinds, label, value } => is_for(kinds, kind).then(|| FinishedItem::Fact(mask(&fact_line(label, value)))),
        Item::History { lines, .. } if lines.is_empty() => None,
        Item::Entries { entries, .. } if entries.is_empty() => None,
        Item::History { title, lines } => Some(FinishedItem::History { title: masks.mask_own_words(title), lines: rows(lines) }),
        Item::Entries { title, entries } => Some(FinishedItem::Entries { title: masks.mask_own_words(title), entries: rows(entries) }),
    }
}

#[derive(Clone, Debug)]
struct Block {
    title: ReportText,
    items: Vec<FinishedItem>,
}

/// The time of a line and its place in its list, which tells lines of one time apart.
type Moment = (u64, usize);

#[derive(Clone, Debug)]
enum FinishedItem {
    Fact(ReportText),
    History { title: ReportText, lines: Vec<(Moment, ReportText)> },
    Entries { title: ReportText, entries: Vec<(Moment, ReportText)> },
}

/// A masked report. Each text is made from the same masked parts, so what the person reads in one is what every other has.
#[derive(Clone, Debug)]
pub struct FinishedReport {
    heading: ReportText,
    pub(crate) issue_title: ReportText,
    pub(crate) asked: Vec<ReportText>,
    pub(crate) description: ReportText,
    pub(crate) summary: Vec<ReportText>,
    blocks: Vec<Block>,
    logs: Vec<FinishedLog>,
}

/// How a text is measured and what goes into it.
#[derive(Clone, Copy)]
struct Shape {
    limit: usize,
    size: fn(&str) -> usize,
    /// Only the newest entry of each list, cut to [`COPY_ENTRY_CHARS`].
    short: bool,
}

pub(crate) fn chars(text: &str) -> usize {
    text.chars().count()
}

impl FinishedReport {
    /// The text for Copy: summary, description and sections without the logs, at most [`COPY_LIMIT`] characters.
    pub fn copy_text(&self) -> ReportText {
        self.compose(Shape { limit: COPY_LIMIT, size: chars, short: true })
    }

    /// The text of the report file: everything with the logs, at most [`FILE_LIMIT`] bytes. When it is too long, the logs of
    /// earlier runs lose their middle first.
    pub fn file_text(&self) -> ReportText {
        // Room stays for the line about logs that are left out.
        let limit = if self.logs.is_empty() { FILE_LIMIT } else { FILE_LIMIT - NOTE };
        let mut out = self.compose(Shape { limit, size: str::len, short: false });
        for (i, log) in self.logs.iter().enumerate() {
            let room = limit.saturating_sub(out.as_str().len());
            if room < LOG_ROOM {
                out.push_str(&format!("\n({} logs are left out: the report is too long)\n", self.logs.len() - i));
                break;
            }
            out.push(&log.within(room));
        }
        out
    }

    fn compose(&self, shape: Shape) -> ReportText {
        let mut out = self.start();
        if !self.description.is_empty() {
            out.push_str("\n== What happened ==\n");
            // A pasted text must not push the facts out of the report.
            let most = shape.limit / 4;
            if (shape.size)(self.description.as_str()) > most {
                // A character has at most four bytes, so this fits in both measures.
                let chars = if shape.short { most } else { most / 4 };
                out.push(&self.description.first_chars(chars));
                out.push_str("\n(The rest of the description is left out: it is too long.)");
            } else {
                out.push(&self.description);
            }
            out.push_str("\n");
        }
        let until = self.left_out_until(shape, (shape.size)(out.as_str()));
        for block in &self.blocks {
            out.push_str("\n== ");
            out.push(&block.title);
            out.push_str(" ==\n");
            for item in &block.items {
                push_item(&mut out, item, shape.short, until);
            }
        }
        cut_end(out, shape)
    }

    /// Heading and summary, within [`SUMMARY_LINES`] and [`SUMMARY_CHARS`].
    fn start(&self) -> ReportText {
        let mut out = self.heading.clone();
        out.push_str("\n\n== Summary ==\n");
        let rows: Vec<&ReportText> = self.asked.iter().chain(&self.summary).collect();
        let lines = |text: &str| text.matches('\n').count();
        for (i, row) in rows.iter().enumerate() {
            // One line and its characters stay free for the note.
            let more_lines = lines(out.as_str()) + lines(row.as_str()) + 1;
            let more_chars = chars(out.as_str()) + chars(row.as_str()) + 1;
            if more_lines > SUMMARY_LINES - 1 || more_chars > SUMMARY_CHARS - NOTE {
                out.push_str(&format!("({} more lines of the summary are left out)\n", rows.len() - i));
                break;
            }
            out.push(row);
            out.push_str("\n");
        }
        out
    }

    /// The time up to which history lines have to be left out so that the text fits.
    fn left_out_until(&self, shape: Shape, start: usize) -> Option<Moment> {
        let mut total = start;
        let mut lines = Vec::new();
        let mut omitted = Vec::new();
        for block in &self.blocks {
            total += (shape.size)(block.title.as_str()) + "\n== ".len() + " ==\n".len();
            for item in &block.items {
                if let FinishedItem::History { title, lines: rows } = item {
                    let history = omitted.len();
                    omitted.push(0);
                    total += (shape.size)(title.as_str()) + ":\n".len();
                    lines.extend(rows.iter().map(|(at, row)| {
                        let size = (shape.size)(row.as_str()) + 1;
                        total += size;
                        (*at, size, history)
                    }));
                } else {
                    let mut one = ReportText::default();
                    push_item(&mut one, item, shape.short, None);
                    total += (shape.size)(one.as_str());
                }
            }
        }
        if total <= shape.limit {
            return None;
        }
        history_cutoff(lines, omitted, total, shape.limit)
    }
}

const HISTORY_NOTE_END: &str = " older lines are left out)\n";

fn history_note_size(count: usize) -> usize {
    count.checked_ilog10().map_or(0, |digits| digits as usize + 2 + HISTORY_NOTE_END.len())
}

/// Removes lines in time order and counts each history's omission note.
fn history_cutoff(mut lines: Vec<(Moment, usize, usize)>, mut omitted: Vec<usize>, mut total: usize, limit: usize) -> Option<Moment> {
    lines.sort_unstable_by_key(|(at, _, _)| *at);
    let mut until = None;
    for group in lines.chunk_by(|a, b| a.0 == b.0) {
        for &(at, size, history) in group {
            let Some(count) = omitted.get_mut(history) else { continue };
            total -= size + history_note_size(*count);
            *count += 1;
            total += history_note_size(*count);
            until = Some(at);
        }
        if total <= limit {
            break;
        }
    }
    until
}

/// Writes an item, without its history lines up to the time `until`.
fn push_item(out: &mut ReportText, item: &FinishedItem, short: bool, until: Option<Moment>) {
    let push_title = |out: &mut ReportText, title: &ReportText| {
        out.push(title);
        out.push_str(":\n");
    };
    match item {
        FinishedItem::Fact(row) => {
            out.push(row);
            out.push_str("\n");
        }
        FinishedItem::History { title, lines } => {
            push_title(out, title);
            let gone = lines.partition_point(|(at, _)| until.is_some_and(|until| *at <= until));
            if gone > 0 {
                out.push_str(&format!("({gone}{HISTORY_NOTE_END}"));
            }
            for (_, row) in lines.iter().skip(gone) {
                out.push(row);
                out.push_str("\n");
            }
        }
        FinishedItem::Entries { title, entries } => {
            push_title(out, title);
            let shown = if short { 1 } else { entries.len() };
            for (_, entry) in entries.iter().rev().take(shown) {
                if short && chars(entry.as_str()) > COPY_ENTRY_CHARS {
                    out.push(&entry.first_chars(COPY_ENTRY_CHARS));
                    out.push_str("\n(The copy leaves out the rest of this entry.)");
                } else {
                    out.push(entry);
                }
                out.push_str("\n");
            }
            let more = entries.len() - shown;
            if more > 0 {
                let entries = if more == 1 { "entry" } else { "entries" };
                out.push_str(&format!("(The copy leaves out {more} older {entries}.)\n"));
            }
        }
    }
}

/// The last resort for a text that is too long without any history: its end goes, at a line break.
fn cut_end(out: ReportText, shape: Shape) -> ReportText {
    if (shape.size)(out.as_str()) <= shape.limit {
        return out;
    }
    let text = out.as_str();
    let mut used = 0;
    let end = text.char_indices().find(|(_, c)| {
        used += if shape.short { 1 } else { c.len_utf8() };
        used > shape.limit.saturating_sub(NOTE)
    });
    let end = end.map_or(text.len(), |(at, _)| at);
    let line = text.get(..end).and_then(|t| t.rfind('\n')).map_or(end, |i| i + 1);
    let mut cut = out.slice(0..line);
    cut.push_str("(The rest is left out: the report is too long.)\n");
    cut
}

#[cfg(test)]
mod tests;
