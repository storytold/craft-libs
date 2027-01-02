//! A log for the report file: its start, its end, and equal lines as one.

// lightcraft: crates/ui-egui/src/bug_report.rs (`read_end`)

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;

use crate::mask::{DATE_PREFIX_LEN, Masks, TextKind, divided_tail, starts_with_date, starts_with_date_bytes, whole_head};
use crate::text::ReportText;

/// Bytes [`Log::read`] and [`Log::read_earlier`] can keep at the start of a long log.
pub const LOG_START: usize = 64 * 1024;
/// Bytes at the end of this run's log that are kept.
pub const LOG_END: usize = 1024 * 1024;
/// Bytes at the end of an earlier run's log that are kept.
pub const EARLIER_LOG_END: usize = 256 * 1024;
/// Characters of a log's name.
pub(crate) const NAME_CHARS: usize = 100;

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
    /// The log of this run at `path`. A long log keeps up to [`LOG_START`] bytes at the start and [`LOG_END`] at the end.
    pub fn read(path: &Path) -> io::Result<Self> {
        Self::read_parts(path, TextKind::Message, LOG_END)
    }

    /// The log of a run before this one, masked as [`TextKind::EarlierLog`]. A long log keeps up to [`LOG_START`] bytes
    /// at the start and [`EARLIER_LOG_END`] at the end. Backtrace source locations and built-in known words in quotes stay.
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
            let text = String::from_utf8_lossy(&read_bytes(&mut file, len)?).into_owned();
            return Ok(Self { name, kind, start: text, end: String::new(), left_out: 0 });
        }
        let head = read_bytes(&mut file, LOG_START as u64)?;
        let between_records = head.ends_with(b"\n") && starts_with_date_bytes(&read_bytes(&mut file, DATE_PREFIX_LEN as u64)?);
        // Only whole lines: half a name in a cut line would match no mask.
        let whole_lines = head.iter().rposition(|&b| b == b'\n').map_or(0, |i| i + 1);
        let start = head.get(..whole_lines).unwrap_or_default();
        // One byte more tells whether the cut falls between two lines.
        file.seek(SeekFrom::Start(len - keep as u64 - 1))?;
        let tail = read_bytes(&mut file, keep as u64 + 1)?;
        let end = tail.iter().position(|&b| b == b'\n').and_then(|i| tail.get(i + 1..)).unwrap_or_default();
        let last = record_starts(start).last();
        let first = record_starts(end).next();
        // Keep whole records so quotes are masked with their opening lines.
        let (start, end) = if between_records || last.is_some() || first.is_some() {
            let head_end = if between_records { start.len() } else { last.unwrap_or(start.len()) };
            (start.get(..head_end).unwrap_or_default(), end.get(first.unwrap_or(end.len())..).unwrap_or_default())
        } else {
            // Without dates, only a key or a quoted value tells that lines belong together.
            (start.get(..whole_head(start)).unwrap_or_default(), end.get(divided_tail(end)..).unwrap_or_default())
        };
        let left_out = len.saturating_sub((start.len() + end.len()) as u64);
        Ok(Self { name, kind, start: String::from_utf8_lossy(start).into_owned(), end: String::from_utf8_lossy(end).into_owned(), left_out })
    }

    /// Takes the whole text of a log, such as that of a web version. The report file can still cut it to fit.
    pub fn from_text(name: &str, text: &str) -> Self {
        Self { name: name.to_owned(), kind: TextKind::Message, start: text.to_owned(), end: String::new(), left_out: 0 }
    }

    /// The masked name in full. The log's heading has at most [`NAME_CHARS`] of it.
    pub(crate) fn masked_name(&self, masks: &Masks) -> ReportText {
        masks.mask(&self.name, TextKind::Message)
    }

    /// The masked log with `name` in its heading.
    pub(crate) fn finish_with_name(&self, masks: &Masks, name: ReportText) -> FinishedLog {
        let mask = |text: &str| folded_lines(&masks.mask(text.trim_end_matches('\n'), self.kind));
        FinishedLog { name, start: mask(&self.start), end: mask(&self.end), left_out: self.left_out }
    }
}

/// The byte offsets of dated records in the original log.
fn record_starts(text: &[u8]) -> impl Iterator<Item = usize> + '_ {
    let mut at = 0;
    text.split_inclusive(|&b| b == b'\n').filter_map(move |line| {
        let start = at;
        at += line.len();
        starts_with_date_bytes(line).then_some(start)
    })
}

fn read_bytes(file: &mut File, bytes: u64) -> io::Result<Vec<u8>> {
    let mut buffer = Vec::new();
    file.take(bytes).read_to_end(&mut buffer)?;
    Ok(buffer)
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
        let total = size(&lines);
        if total > room {
            let cut = fitting(before.iter(), room / 2);
            let cut = split_record(before, cut, room).map_or(cut, |(start, _)| start);
            before = before.get(..cut).unwrap_or_default();
            let used = size(before);
            let rest = lines.get(cut..).unwrap_or_default();
            let cut = rest.len() - fitting(rest.iter().rev(), room - used);
            let cut = split_record(rest, cut, room).map_or(cut, |(_, end)| end);
            after = rest.get(cut..).unwrap_or_default();
            gone += (total - used - size(after)) as u64;
        }
        push_lines(&mut out, before);
        if gone > 0 {
            out.push_str(&format!("({} KB of the log are left out here)\n", gone.div_ceil(1024)));
        }
        push_lines(&mut out, after);
        out
    }
}

/// The bounds of a record split at `cut` if it could fit in the log's room.
fn split_record(lines: &[&ReportText], cut: usize, room: usize) -> Option<(usize, usize)> {
    let (before, after) = lines.split_at_checked(cut)?;
    let dated = |line: &&ReportText| starts_with_date(line.as_str());
    if after.first().is_none_or(dated) {
        return None;
    }
    let start = before.iter().rposition(dated)?;
    let end = cut + after.iter().position(dated).unwrap_or(after.len());
    (size(lines.get(start..end)?) <= room).then_some((start, end))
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
