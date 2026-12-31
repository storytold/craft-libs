//! A log for the report file: its start, its end, and equal lines as one.

// lightcraft: crates/ui-egui/src/bug_report.rs (`read_end`)

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;

use crate::mask::{Masks, TextKind, starts_with_date};
use crate::report::shortened;
use crate::text::ReportText;

/// Bytes at the start of a log that are always kept: the version, the adapters and the displays are there.
pub const LOG_START: usize = 64 * 1024;
/// Bytes at the end of this run's log that are kept.
pub const LOG_END: usize = 1024 * 1024;
/// Bytes at the end of an earlier run's log that are kept.
pub const EARLIER_LOG_END: usize = 256 * 1024;
/// Characters of a log's name.
const NAME_CHARS: usize = 100;

/// One log for the report file. Read it on a worker, and only when the person ticked it.
#[derive(Clone, Debug)]
pub struct Log {
    name: String,
    kind: TextKind,
    start: String,
    end: String,
    /// Bytes between the two.
    left_out: u64,
}

impl Log {
    /// The log of this run at `path`.
    pub fn read(path: &Path) -> io::Result<Self> {
        Self::read_parts(path, TextKind::Message, LOG_END)
    }

    /// The log of a run before this one. Its masks are stricter: see [`TextKind::EarlierLog`].
    pub fn read_earlier(path: &Path) -> io::Result<Self> {
        Self::read_parts(path, TextKind::EarlierLog, EARLIER_LOG_END)
    }

    fn read_parts(path: &Path, kind: TextKind, keep: usize) -> io::Result<Self> {
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let mut file = File::open(path)?;
        // The log can grow while it is read: this is all that the report takes.
        let len = file.metadata()?.len();
        let whole = (LOG_START + keep) as u64;
        if len <= whole {
            let text = read_text(&mut file, len)?;
            return Ok(Self { name, kind, start: text, end: String::new(), left_out: 0 });
        }
        let start = read_text(&mut file, LOG_START as u64)?;
        // Only whole lines: half a name in a cut line would match no mask.
        let whole_lines = start.rfind('\n').map_or(0, |i| i + 1);
        let start = start.get(..whole_lines).unwrap_or_default();
        // One byte more tells whether the cut falls between two lines.
        file.seek(SeekFrom::Start(len - keep as u64 - 1))?;
        let end = read_text(&mut file, keep as u64 + 1)?;
        let end = end.split_once('\n').map(|(_, lines)| lines).unwrap_or_default();
        let last = last_record(start);
        let first = first_record(end);
        // Keep whole records so quotes are masked with their opening lines.
        let (start, end) = if last.is_some() || first < end.len() {
            (start.get(..last.unwrap_or(start.len())).unwrap_or_default(), end.get(first..).unwrap_or_default())
        } else {
            (start, end)
        };
        let left_out = len.saturating_sub((start.len() + end.len()) as u64);
        Ok(Self { name, kind, start: start.to_owned(), end: end.to_owned(), left_out })
    }

    /// A log that is not in a file, such as that of a web version.
    pub fn from_text(name: &str, text: &str) -> Self {
        Self { name: name.to_owned(), kind: TextKind::Message, start: text.to_owned(), end: String::new(), left_out: 0 }
    }

    pub(crate) fn finish(&self, masks: &Masks) -> FinishedLog {
        let mask = |text: &str| folded_lines(&masks.mask(text.trim_end_matches('\n'), self.kind));
        let name = shortened(masks.mask(&self.name, TextKind::Message), NAME_CHARS);
        FinishedLog { name, start: mask(&self.start), end: mask(&self.end), left_out: self.left_out }
    }
}

/// Where the last record starts, which can go on after the cut.
fn last_record(text: &str) -> Option<usize> {
    text.rmatch_indices('\n').map(|(i, _)| i + 1).chain(std::iter::once(0)).find(|at| text.get(*at..).is_some_and(starts_with_date))
}

/// Where the first record starts after a cut.
fn first_record(text: &str) -> usize {
    let mut at = 0;
    for line in text.split_inclusive('\n') {
        if starts_with_date(line) {
            break;
        }
        at += line.len();
    }
    at
}

fn read_text(file: &mut File, bytes: u64) -> io::Result<String> {
    let mut buffer = Vec::new();
    file.take(bytes).read_to_end(&mut buffer)?;
    Ok(String::from_utf8_lossy(&buffer).into_owned())
}

/// A log with its masks.
#[derive(Clone, Debug)]
pub(crate) struct FinishedLog {
    name: ReportText,
    start: Vec<ReportText>,
    end: Vec<ReportText>,
    left_out: u64,
}

impl FinishedLog {
    /// The log in at most `limit` bytes. When it does not fit, more of its middle is left out.
    pub(crate) fn within(&self, limit: usize) -> ReportText {
        let mut out = ReportText::plain("\n== ");
        out.push(&self.name);
        out.push_str(" ==\n");
        // For the line that says what was left out.
        let room = limit.saturating_sub(out.as_str().len() + 80);
        let lines: Vec<&ReportText> = self.start.iter().chain(&self.end).collect();
        let (mut before, mut after) = lines.split_at_checked(self.start.len()).unwrap_or_default();
        let mut gone = self.left_out;
        if size(&lines) > room {
            before = before.get(..fitting(before.iter(), room / 2)).unwrap_or_default();
            let rest = lines.get(before.len()..).unwrap_or_default();
            after = rest.get(rest.len() - fitting(rest.iter().rev(), room - size(before))..).unwrap_or_default();
            gone += (size(&lines) - size(before) - size(after)) as u64;
        }
        push_lines(&mut out, before);
        if gone > 0 {
            out.push_str(&format!("({} KB of the log are left out here)\n", gone.div_ceil(1024)));
        }
        push_lines(&mut out, after);
        out
    }
}

/// The bytes of `lines` with their line breaks.
fn size(lines: &[&ReportText]) -> usize {
    lines.iter().map(|line| line.as_str().len() + 1).sum()
}

/// How many of `lines` have room in `limit` bytes.
fn fitting<'a>(lines: impl Iterator<Item = &'a &'a ReportText>, limit: usize) -> usize {
    let mut used = 0;
    lines
        .take_while(|line| {
            used += line.as_str().len() + 1;
            used <= limit
        })
        .count()
}

fn push_lines(out: &mut ReportText, lines: &[&ReportText]) {
    for line in lines {
        out.push(line);
        out.push_str("\n");
    }
}

/// The lines of a log, where equal ones after each other become one with their number. The time does not count.
fn folded_lines(text: &ReportText) -> Vec<ReportText> {
    let mut out: Vec<ReportText> = Vec::new();
    let mut again = 0usize;
    let mut last = String::new();
    let close = |out: &mut Vec<ReportText>, again: usize, last: &str| {
        if again > 0 {
            let times = if again == 1 { "once more".to_owned() } else { format!("{again} more times") };
            let until = if last.is_empty() { String::new() } else { format!(", last at {last}") };
            out.push(ReportText::plain(format!("    (the same line {times}{until})")));
        }
    };
    let mut before: Option<String> = None;
    for line in text.lines() {
        let (time, message) = split_time(line.as_str());
        if before.as_deref() == Some(message) && !message.is_empty() {
            again += 1;
            last = time.to_owned();
            continue;
        }
        close(&mut out, again, &last);
        again = 0;
        before = Some(message.to_owned());
        out.push(line);
    }
    close(&mut out, again, &last);
    out
}

/// The time at the start of a line, as `craft_platform::logs` writes it, and what follows.
fn split_time(line: &str) -> (&str, &str) {
    match line.split_once(' ') {
        Some((time, message)) if starts_with_date(line) => (time, message),
        _ => ("", line),
    }
}

#[cfg(test)]
mod tests;
