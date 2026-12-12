//! LRC lyrics (`.lrc`): one start time per line of lyrics.
//!
//! ```text
//! [ti:Song title]
//! [offset:+250]
//! [00:12.00]First line
//! [00:15.30][01:02.10]A line sung twice
//! [00:18.00]
//! ```
//!
//! A line is one or more `[mm:ss]` time tags, each with an optional fraction after `.` or `:`
//! (hundredths are usual, any of one to three digits is read; minutes may pass 59), then the text.
//! A line with several time tags is sung at each of them. A caption lasts until the next time in
//! the file; a time with no text clears it. Lines at the same time become one caption of several
//! lines (files often carry a translation that way). The last caption lasts until the `[length:]`
//! tag when that is later, else four seconds.
//!
//! Before the time tags, `[key:value]` tags describe the song (`ti`, `ar`, `al`, `by`…) and are
//! skipped, except `[offset:±ms]`, which moves every time earlier by that many milliseconds (a
//! negative offset, later), and `[length:mm:ss]`. Word times of the enhanced form (`<mm:ss.xx>`
//! inside the text) are dropped with a warning. Lines that start with `#` are comments.
//!
//! Writing puts each caption line on a line of its own at the caption's start time, a clearing
//! line where a caption ends before the next one starts, drops tags, rounds to a hundredth of a
//! second, and writes a text line that would read as a tag with a full-width `［`.
//!
//! Written from the public descriptions of the format; no other implementation was consulted.

use crate::text::{escape_markup, last_cue_end, ms_to_tick, number, plain_lines, round_ticks, sequential};
use crate::time::{TICKS_PER_SECOND, Tick};
use crate::{Cue, Document, Error, Result};

const TICKS_PER_CS: i64 = TICKS_PER_SECOND / 100;

/// The most minutes a time tag may give (9999 hours), so a time cannot overflow.
const MAX_MINUTES: i64 = 9999 * 60;

/// The milliseconds of a time tag's content, `mm:ss`, `mm:ss.f`, `mm:ss.ff`, `mm:ss.fff` or the
/// same with `:` before the fraction.
fn parse_time(s: &str) -> Option<i64> {
    let (m, rest) = s.split_once(':')?;
    let (sec, frac) = match rest.find(['.', ':']) {
        Some(i) => (rest.get(..i)?, Some(rest.get(i + 1..)?)),
        None => (rest, None),
    };
    let (m, sec) = (number(m.trim())?, number(sec)?);
    if sec >= 60 || m > MAX_MINUTES {
        return None;
    }
    let ms = match frac {
        Some(f) if !f.is_empty() && f.len() <= 3 => number(f)? * 10_i64.pow(3 - f.len() as u32),
        Some(_) => return None,
        None => 0,
    };
    Some((m * 60 + sec) * 1000 + ms)
}

/// An ID tag's content as its key and value: `ar:Artist` is `("ar", "Artist")`.
fn id_tag(s: &str) -> Option<(String, &str)> {
    let (key, value) = s.split_once(':')?;
    let key = key.trim();
    (!key.is_empty() && key.len() <= 16 && key.bytes().all(|b| b.is_ascii_alphabetic() || b == b'#'))
        .then(|| (key.to_ascii_lowercase(), value.trim()))
}

/// A signed whole number of milliseconds (`+250`, `-100`, `40`).
fn signed(s: &str) -> Option<i64> {
    let s = s.trim();
    match s.strip_prefix('-') {
        Some(n) => number(n.trim()).map(|n| -n),
        None => number(s.strip_prefix('+').unwrap_or(s).trim()),
    }
}

/// The text with the enhanced form's `<mm:ss.xx>` word times taken out; whether there were any.
fn drop_word_times(text: &str) -> (String, bool) {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    let mut dropped = false;
    while let Some(at) = rest.find('<') {
        let (before, tail) = rest.split_at(at);
        out.push_str(before);
        match tail.find('>').filter(|&close| tail.get(1..close).and_then(parse_time).is_some()) {
            Some(close) => {
                dropped = true;
                rest = tail.get(close + 1..).unwrap_or("");
            }
            None => {
                out.push('<');
                rest = tail.get(1..).unwrap_or("");
            }
        }
    }
    out.push_str(rest);
    (out, dropped)
}

/// What one line of the file holds.
enum Line<'a> {
    /// Time tags (milliseconds) and the text after them.
    Timed(Vec<i64>, &'a str),
    /// Only `[key:value]` tags.
    Tags(Vec<(String, &'a str)>),
}

fn split_line(line: &str) -> Option<Line<'_>> {
    let mut times = Vec::new();
    let mut tags = Vec::new();
    let mut rest = line;
    while let Some(inner) = rest.strip_prefix('[') {
        let Some(close) = inner.find(']') else { break };
        let content = inner.get(..close)?;
        if let Some(t) = parse_time(content) {
            times.push(t);
        } else if times.is_empty()
            && let Some(tag) = id_tag(content)
        {
            tags.push(tag);
        } else {
            // text that starts with a bracket, such as `[laughs]`
            break;
        }
        rest = inner.get(close + 1..)?;
    }
    if !times.is_empty() {
        Some(Line::Timed(times, rest))
    } else if !tags.is_empty() && rest.trim().is_empty() {
        Some(Line::Tags(tags))
    } else {
        None
    }
}

/// Whether the start of a file reads as LRC: its first line (comments aside) is a tag line and one
/// of its first 40 lines has a time tag.
pub(crate) fn is_lrc(head: &str) -> bool {
    let mut lines = head.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')).take(40);
    let Some(first) = lines.next() else { return false };
    let Some(first) = split_line(first) else { return false };
    matches!(first, Line::Timed(..)) || lines.any(|l| matches!(split_line(l), Some(Line::Timed(..))))
}

/// Whether a line of text would read as a tag line when written after a time tag.
fn reads_as_tags(line: &str) -> bool {
    line.starts_with('[') && split_line(line).is_some()
}

pub fn parse(text: &str) -> Result<Document> {
    let mut doc = Document::default();
    let mut starts: Vec<(i64, String)> = Vec::new();
    let mut offset = 0i64;
    let mut length: Option<i64> = None;
    let mut found = false;
    let mut word_times = 0usize;
    for (n, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        match split_line(line) {
            Some(Line::Timed(times, raw)) => {
                found = true;
                let (raw, dropped) = drop_word_times(raw.trim());
                word_times += usize::from(dropped);
                let raw = raw.trim();
                // the writer's full-width bracket in front of text that would read as a tag
                let raw = match raw.strip_prefix('\u{ff3b}') {
                    Some(r) if reads_as_tags(&format!("[{r}")) => format!("[{r}"),
                    _ => raw.to_string(),
                };
                let text = escape_markup(&raw);
                for t in times {
                    starts.push((t, text.clone()));
                }
            }
            Some(Line::Tags(tags)) => {
                found = true;
                for (key, value) in tags {
                    match key.as_str() {
                        "offset" => match signed(value) {
                            Some(v) => offset = v,
                            None => doc.warnings.push(format!("line {}: offset \"{value}\" is not a number of milliseconds; ignored", n + 1)),
                        },
                        "length" => length = parse_time(value),
                        _ => {}
                    }
                }
            }
            None => doc.warnings.push(format!("line {}: not an LRC line, skipped", n + 1)),
        }
    }
    if !found && !text.trim().is_empty() {
        return Err(Error::NotFormat("LRC"));
    }
    if word_times > 0 {
        doc.warnings.push(format!("word timing on {word_times} line(s) was dropped; each line shows whole"));
    }
    // a positive offset shows the lyrics sooner
    // and stays inside the times a tag may give, so a cue still fits after it
    let at = |ms: i64| ms_to_tick(ms.saturating_sub(offset).clamp(0, MAX_MINUTES * 60_000));
    let mut starts: Vec<(Tick, String)> = starts.into_iter().map(|(ms, text)| (at(ms), text)).collect();
    starts.sort_by_key(|(t, _)| *t);
    // lines at the same time are one caption
    let mut merged: Vec<(Tick, String)> = Vec::with_capacity(starts.len());
    for (t, text) in starts {
        match merged.last_mut() {
            Some((prev, joined)) if *prev == t => {
                if !text.is_empty() {
                    if !joined.is_empty() {
                        joined.push('\n');
                    }
                    joined.push_str(&text);
                }
            }
            _ => merged.push((t, text)),
        }
    }
    let end_of_song = length.map(at);
    for (i, (start, text)) in merged.iter().enumerate() {
        if text.is_empty() {
            continue;
        }
        let end = match merged.get(i + 1) {
            Some((next, _)) => *next,
            None => end_of_song.filter(|e| e > start).unwrap_or_else(|| last_cue_end(*start)),
        };
        doc.cues.push(Cue { start: *start, end, text: text.clone(), ..Default::default() });
    }
    Ok(doc)
}

fn cs(t: Tick) -> i64 {
    round_ticks(t, TICKS_PER_CS)
}

fn tag(cs: i64) -> String {
    format!("[{:02}:{:02}.{:02}]", cs / 6000, (cs / 100) % 60, cs % 100)
}

pub fn write(doc: &Document) -> String {
    let mut timed: Vec<(i64, i64, Vec<String>)> = Vec::new();
    let mut prev_end = 0i64;
    for c in sequential(doc) {
        let lines = plain_lines(&c.text);
        if lines.is_empty() {
            continue;
        }
        let start = cs(c.start).max(prev_end);
        let end = cs(c.end).max(start + 1);
        prev_end = end;
        let lines = lines
            .into_iter()
            .map(|l| match l.strip_prefix('[') {
                Some(r) if reads_as_tags(&l) => format!("\u{ff3b}{r}"),
                _ => l,
            })
            .collect();
        timed.push((start, end, lines));
    }
    let mut out = String::new();
    for (i, (start, end, lines)) in timed.iter().enumerate() {
        for line in lines {
            out.push_str(&format!("{}{line}\n", tag(*start)));
        }
        if timed.get(i + 1).map(|(next, _, _)| *next) != Some(*end) {
            out.push_str(&format!("{}\n", tag(*end)));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(ms: i64) -> Tick {
        ms_to_tick(ms)
    }

    fn spans(d: &Document) -> Vec<(Tick, Tick, &str)> {
        d.cues.iter().map(|c| (c.start, c.end, c.text.as_str())).collect()
    }

    #[test]
    fn a_line_lasts_until_the_next_time() {
        let d = parse("[ti:Song]\n[ar:Someone]\n[00:01.50]One\n[00:04.25]Two\n[00:06.00]\n").unwrap();
        assert_eq!(spans(&d), vec![(ms(1500), ms(4250), "One"), (ms(4250), ms(6000), "Two")]);
        assert!(d.warnings.is_empty(), "{:?}", d.warnings);
    }

    #[test]
    fn repeated_lines_offset_and_length() {
        let d = parse("[offset:+500]\n[length: 01:10]\n[00:10.00][01:00.00]Chorus\n[00:20.00]Verse\n").unwrap();
        assert_eq!(spans(&d), vec![(ms(9500), ms(19500), "Chorus"), (ms(19500), ms(59500), "Verse"), (ms(59500), ms(69500), "Chorus")]);
    }

    #[test]
    fn lines_at_one_time_join_and_word_times_go() {
        let d = parse("[00:01.00]<00:01.00>Hel<00:01.40>lo\n[00:01.00]Olá\n[00:03.00] a < b\n").unwrap();
        assert_eq!(d.cues[0].text, "Hello\nOlá");
        assert_eq!(d.cues[1].text, "a &lt; b");
        assert_eq!(d.warnings.len(), 1, "{:?}", d.warnings);
    }

    #[test]
    fn bracketed_text_stays_text() {
        let d = parse("[00:01.00][laughs] okay\n").unwrap();
        assert_eq!(d.cues[0].text, "[laughs] okay");
    }

    #[test]
    fn other_files_are_refused() {
        assert!(parse("1\n00:00:01,000 --> 00:00:02,000\nx\n").is_err());
        assert!(parse("[10][35]MPL2 text\n").is_err());
    }

    #[test]
    fn written_files_read_back() {
        let doc = Document {
            cues: vec![
                Cue { start: ms(1000), end: ms(2500), text: "<i>Two</i>\nlines".into(), ..Default::default() },
                Cue { start: ms(2500), end: ms(4000), text: "[00:09.00] looks like a time".into(), ..Default::default() },
                Cue { start: ms(65_000), end: ms(66_000), text: "Later".into(), ..Default::default() },
            ],
            ..Default::default()
        };
        let back = parse(&write(&doc)).unwrap();
        assert_eq!(
            spans(&back),
            vec![(ms(1000), ms(2500), "Two\nlines"), (ms(2500), ms(4000), "[00:09.00] looks like a time"), (ms(65_000), ms(66_000), "Later")]
        );
    }
}
