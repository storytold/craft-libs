//! Advanced SubStation Alpha and SubStation Alpha (`.ass`, `.ssa`).
//!
//! Reading takes the `[Events]` section: its `Format:` line gives the field order (ASS v4+ and SSA
//! v4 differ in the first field only), each `Dialogue:` line becomes a cue; `Comment:` lines are
//! skipped. A cue gets the `Name` field as its speaker. The text keeps what the neutral model can
//! show: `\N` and `\n` become a line break and a space, `\h` a no-break space, and italic, bold
//! and underline, from the line's style in the styles section or from the override tags `\i`, `\b`,
//! `\u` and `\r`, become `<i>`, `<b>` and `<u>`. The rest of a style is skipped, and every other
//! override tag (colours, fonts, positions, karaoke, animation) is dropped, and a line that draws
//! vector shapes (`\p1`) is skipped with a warning.
//!
//! Writing gives a minimal ASS v4+ file: one `Default` style, one `Dialogue:` line per cue with
//! times to the centisecond. Braces in the text, which ASS reads as override blocks, are written
//! as the full-width `｛` and `｝`.

use std::collections::HashMap;

use crate::time::{TICKS_PER_SECOND, Tick};
use crate::{Cue, Document, Error, Result};

const TICKS_PER_CS: i64 = TICKS_PER_SECOND / 100;

/// `H:MM:SS.cc`, the form SSA and ASS use (any number of fraction digits is read).
fn parse_time(s: &str) -> Option<Tick> {
    let s = s.trim();
    let (hms, frac) = s.split_once('.').unwrap_or((s, ""));
    let mut parts = hms.split(':');
    let (h, m, sec) = (parts.next()?, parts.next()?, parts.next()?);
    if parts.next().is_some() {
        return None;
    }
    let num = |p: &str| -> Option<i64> { (!p.is_empty() && p.len() <= 9 && p.bytes().all(|b| b.is_ascii_digit())).then(|| p.parse().ok()).flatten() };
    let (h, m, sec) = (num(h)?, num(m)?, num(sec)?);
    if m >= 60 || sec >= 60 || h > 9999 {
        return None;
    }
    let mut ticks = ((h * 60 + m) * 60 + sec) * TICKS_PER_SECOND;
    if !frac.is_empty() {
        if frac.len() > 9 || !frac.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let d: i64 = frac.parse().ok()?;
        ticks += (i128::from(d) * i128::from(TICKS_PER_SECOND) / 10i128.pow(frac.len() as u32)) as i64;
    }
    Some(Tick(ticks))
}

fn format_time(t: Tick) -> String {
    let cs = (i128::from(t.0.max(0)) + i128::from(TICKS_PER_CS) / 2) / i128::from(TICKS_PER_CS);
    let (h, m, s, c) = (cs / 360_000, (cs / 6000) % 60, (cs / 100) % 60, cs % 100);
    format!("{h}:{m:02}:{s:02}.{c:02}")
}

/// The styles of the styles section: whether each is italic, bold and underlined.
#[derive(Default)]
struct Styles(HashMap<String, [bool; 3]>);

/// The tag of each flag of a style.
const LETTERS: [char; 3] = ['i', 'b', 'u'];

/// Columns of a Style line: its name and its flags. Found once per `Format:` line, so a file with a
/// long one and many styles does not search it again for each.
#[derive(Default)]
struct StyleCols {
    name: Option<usize>,
    flags: [Option<usize>; 3],
}

impl StyleCols {
    fn new(cols: &[String]) -> Self {
        let at = |name: &str| cols.iter().position(|c| c == name);
        Self { name: at("name"), flags: ["italic", "bold", "underline"].map(at) }
    }
}

impl Styles {
    /// Add a `Style:` line.
    fn add(&mut self, cols: &StyleCols, line: &str) {
        let fields: Vec<&str> = line.split(',').map(str::trim).collect();
        let get = |col: Option<usize>| fields.get(col?).copied();
        // -1 is on, 0 is off.
        let on = |col: Option<usize>| get(col).and_then(|v| v.parse::<i32>().ok()).is_some_and(|v| v != 0);
        if let Some(name) = get(cols.name) {
            self.0.insert(name.to_string(), cols.flags.map(on));
        }
    }

    /// The style a line names, or `Default` when the file has no such style, as players do.
    fn get(&self, name: &str) -> [bool; 3] {
        // Old versions write a `*` before the name.
        self.0.get(name.trim().trim_start_matches('*')).or_else(|| self.0.get("Default")).copied().unwrap_or_default()
    }
}

/// Close and open tags at the end of `out` so that `flags` are on; `open` has the open tags, in
/// the order they were opened.
fn set_tags(out: &mut String, open: &mut Vec<char>, flags: [bool; 3]) {
    let on = |letter: char| LETTERS.iter().zip(flags).any(|(l, flag)| *l == letter && flag);
    // Closing one closes what was opened after it, which then opens again.
    let keep = open.iter().take_while(|l| on(**l)).count();
    for o in open.drain(keep..).rev() {
        out.push_str(&format!("</{o}>"));
    }
    for letter in LETTERS {
        if on(letter) && !open.contains(&letter) {
            open.push(letter);
            out.push_str(&format!("<{letter}>"));
        }
    }
}

/// The Text field of a Dialogue line in `style` as cue text; `None` when the line draws shapes.
fn convert_text(raw: &str, style: [bool; 3], styles: &Styles) -> Option<String> {
    let mut out = String::new();
    let mut open: Vec<char> = Vec::new();
    // The style a tag without a value goes back to.
    let mut base = style;
    // The flags of the text to come.
    let mut now = style;
    let mut chars = raw.chars().peekable();
    let mut drawing = false;
    let mut dropped_drawing = false;
    // Whether there is text to see, which a tag is not.
    let mut visible = false;
    while let Some(c) = chars.next() {
        match c {
            '{' => {
                let mut block = String::new();
                let mut closed = false;
                for b in chars.by_ref() {
                    if b == '}' {
                        closed = true;
                        break;
                    }
                    block.push(b);
                }
                if !closed {
                    // An unterminated block is literal text.
                    set_tags(&mut out, &mut open, now);
                    visible = true;
                    out.push('{');
                    out.push_str(&block);
                    continue;
                }
                for tag in block.split('\\').skip(1) {
                    let tag = tag.trim_end();
                    let (name, val) = tag.split_at(tag.find(|c: char| !c.is_ascii_alphabetic()).unwrap_or(tag.len()));
                    match name {
                        "i" | "b" | "u" => {
                            for (k, flag) in now.iter_mut().enumerate() {
                                if name.starts_with(LETTERS[k]) {
                                    *flag = if val.trim().is_empty() { base[k] } else { val.trim() != "0" };
                                }
                            }
                        }
                        _ if tag.starts_with('r') => {
                            let name = tag.get(1..).unwrap_or("");
                            // `\r` goes back to the line's style, `\rName` to that one.
                            base = styles.0.get(name).copied().unwrap_or(style);
                            now = base;
                        }
                        "p" => drawing = val.trim().parse::<u32>().unwrap_or(0) != 0,
                        _ => {}
                    }
                }
            }
            '\\' => {
                let shown = match chars.peek() {
                    Some('N') => Some('\n'),
                    Some('n') => Some(' '),
                    Some('h') => Some('\u{a0}'),
                    _ => None,
                };
                if shown.is_some() {
                    chars.next();
                }
                set_tags(&mut out, &mut open, now);
                visible |= shown.is_none();
                out.push(shown.unwrap_or('\\'));
            }
            _ if drawing => dropped_drawing = true,
            c => {
                set_tags(&mut out, &mut open, now);
                visible |= !c.is_whitespace();
                out.push(c);
            }
        }
    }
    if dropped_drawing && !visible {
        return None;
    }
    while let Some(o) = open.pop() {
        out.push_str(&format!("</{o}>"));
    }
    Some(out)
}

pub fn parse(text: &str) -> Result<Document> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut doc = Document::default();
    let mut in_events = false;
    let mut in_styles = false;
    let mut saw_events = false;
    let mut styles = Styles::default();
    let mut style_cols = StyleCols::default();
    // Column of each field in a Dialogue line.
    let mut cols: Vec<String> =
        ["layer", "start", "end", "style", "name", "marginl", "marginr", "marginv", "effect", "text"].map(String::from).to_vec();
    let mut drawings = 0usize;
    for (n, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.starts_with('[') && line.ends_with(']') {
            in_events = line.eq_ignore_ascii_case("[events]");
            in_styles = line.to_ascii_lowercase().ends_with("styles]");
            saw_events |= in_events;
            continue;
        }
        if !in_events && !in_styles {
            continue;
        }
        let Some((key, rest)) = line.split_once(':') else { continue };
        let rest = rest.trim_start();
        let columns = || -> Vec<String> { rest.split(',').map(|f| f.trim().to_ascii_lowercase()).collect() };
        if in_styles {
            match key.trim().to_ascii_lowercase().as_str() {
                "format" => style_cols = StyleCols::new(&columns()),
                "style" => styles.add(&style_cols, rest),
                _ => {}
            }
            continue;
        }
        match key.trim().to_ascii_lowercase().as_str() {
            "format" => cols = columns(),
            "dialogue" => {
                // The last column (Text) keeps its commas.
                let fields: Vec<&str> = rest.splitn(cols.len(), ',').collect();
                let get = |name: &str| cols.iter().position(|c| c == name).and_then(|i| fields.get(i)).copied();
                let (Some(start), Some(end), Some(raw)) = (get("start").and_then(parse_time), get("end").and_then(parse_time), get("text")) else {
                    doc.warnings.push(format!("line {}: not a Dialogue line this reader understands", n + 1));
                    continue;
                };
                let Some(text) = convert_text(raw, styles.get(get("style").unwrap_or_default()), &styles) else {
                    drawings += 1;
                    continue;
                };
                let name = get("name").map(str::trim).filter(|s| !s.is_empty());
                doc.cues.push(Cue { start, end, text, speaker: name.map(str::to_string), ..Default::default() });
            }
            _ => {}
        }
    }
    if !saw_events {
        return Err(Error::NotFormat("ASS"));
    }
    if drawings > 0 {
        doc.warnings.push(format!("{drawings} vector drawing line(s) were skipped"));
    }
    Ok(doc)
}

fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 8);
    let mut rest = text;
    while !rest.is_empty() {
        if let Some(r) = rest.strip_prefix("\r\n") {
            out.push_str("\\N");
            rest = r;
        } else if let Some(r) = rest.strip_prefix("<i>") {
            out.push_str("{\\i1}");
            rest = r;
        } else if let Some(r) = rest.strip_prefix("</i>") {
            out.push_str("{\\i0}");
            rest = r;
        } else if let Some(r) = rest.strip_prefix("<b>") {
            out.push_str("{\\b1}");
            rest = r;
        } else if let Some(r) = rest.strip_prefix("</b>") {
            out.push_str("{\\b0}");
            rest = r;
        } else if let Some(r) = rest.strip_prefix("<u>") {
            out.push_str("{\\u1}");
            rest = r;
        } else if let Some(r) = rest.strip_prefix("</u>") {
            out.push_str("{\\u0}");
            rest = r;
        } else if let Some(c) = rest.chars().next() {
            match c {
                '\n' | '\r' => out.push_str("\\N"),
                // A no-op override separates a literal slash from N/n/h.
                '\\' => out.push_str("\\{\\}"),
                '{' => out.push('\u{ff5b}'),
                '}' => out.push('\u{ff5d}'),
                '\u{a0}' => out.push_str("\\h"),
                c => out.push(c),
            }
            rest = &rest[c.len_utf8()..];
        }
    }
    out
}

pub fn write(doc: &Document) -> String {
    let mut out = String::from(
        "[Script Info]\n; Written by craft-captions\nScriptType: v4.00+\nWrapStyle: 0\nScaledBorderAndShadow: yes\nPlayResX: 384\nPlayResY: 288\n\n\
         [V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n\
         Style: Default,Arial,16,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,1,0,2,10,10,10,1\n\n\
         [Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
    );
    for c in &doc.cues {
        // A comma in the Name field would shift the columns; the other fields are fixed text.
        let name = c.speaker.as_deref().unwrap_or("").replace([',', '\n', '\r'], " ");
        out.push_str(&format!("Dialogue: 0,{},{},Default,{},0,0,0,,{}\n", format_time(c.start), format_time(c.end), name, escape(&c.text)));
    }
    out
}
