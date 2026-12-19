//! Slide comments: `Comment10Container` records in the slide's `___PPT10` binary tag ([MS-PPT]
//! §2.5.25). Each holds its author, text and initials (`CString` instances 0, 1, 2) and a
//! `Comment10Atom`: an index, the creation time and the label's place in master units.

use chrono::{Datelike, NaiveDate, NaiveDateTime, Timelike};
use craft_pptx::Comment;

use crate::doc::{self, rt};
use crate::record::{Rec, Records};

pub const COMMENT10: u16 = 0x2EE0;
pub const COMMENT10_ATOM: u16 = 0x2EE1;
/// Master units per point.
const MU: f64 = 8.0;
/// Comments read from one slide, against a hostile file.
const MAX_COMMENTS: usize = 10_000;
/// The author and initials atoms hold at most 104 bytes, the text 64000.
const MAX_NAME: usize = 52;
const MAX_TEXT: usize = 32_000;

/// The comments in a slide's `___PPT10` tag.
pub fn read(slide: &Rec) -> Vec<Comment> {
    let Some(data) = slide.child(rt::PROG_TAGS).and_then(|t| doc::binary_tag_data(&t, "___PPT10")) else { return vec![] };
    Records::new(data).filter(|r| r.kind == COMMENT10).take(MAX_COMMENTS).map(|c| one(&c)).collect()
}

fn one(c: &Rec) -> Comment {
    let text = |instance: u16| {
        let limit = if instance == 1 { MAX_TEXT } else { MAX_NAME };
        c.children()
            .find(|r| r.kind == rt::CSTRING && r.instance == instance)
            .map(|r| {
                let mut units: Vec<u16> = doc::cstring_units(r.data).take(limit).collect();
                // A cut between a surrogate pair leaves the pair out.
                if units.len() == limit && units.last().is_some_and(|u| (0xD800..0xDC00).contains(u)) {
                    units.pop();
                }
                String::from_utf16_lossy(&units)
            })
            .unwrap_or_default()
    };
    let atom = c.child(COMMENT10_ATOM);
    let point = |at: usize| atom.as_ref().and_then(|a| a.i32(at)).map_or(0.0, |v| (f64::from(v) / MU).max(0.0));
    Comment {
        author: text(0),
        text: text(1).replace("\r\n", "\n").replace('\r', "\n"),
        initials: text(2),
        date: atom.as_ref().and_then(|a| date(a.data.get(4..20)?)).unwrap_or_default(),
        x: point(20),
        y: point(24),
        ..Default::default()
    }
}

/// A `DateTimeStruct` (year, month, day of week, day, hour, minute, second, millisecond) as ISO 8601.
fn date(b: &[u8]) -> Option<String> {
    let v: Vec<u32> = b.as_chunks::<2>().0.iter().map(|c| u32::from(u16::from_le_bytes(*c))).collect();
    let day = NaiveDate::from_ymd_opt(i32::try_from(*v.first()?).ok()?, *v.get(1)?, *v.get(3)?)?;
    let t = day.and_hms_milli_opt(*v.get(4)?, *v.get(5)?, *v.get(6)?, *v.get(7)?)?;
    Some(t.format("%Y-%m-%dT%H:%M:%S%.3f").to_string())
}

fn date_struct(iso: &str) -> [u8; 16] {
    let t = NaiveDateTime::parse_from_str(iso.trim_end_matches('Z'), "%Y-%m-%dT%H:%M:%S%.f")
        .ok()
        .or_else(|| chrono::DateTime::parse_from_rfc3339(iso).ok().map(|d| d.naive_utc()))
        .or_else(|| NaiveDate::parse_from_str(iso, "%Y-%m-%d").ok().and_then(|d| d.and_hms_opt(0, 0, 0)));
    let mut out = [0u8; 16];
    if let Some(t) = t.filter(|t| (1601..=30827).contains(&t.year())) {
        let v = [
            t.year() as u16,
            t.month() as u16,
            t.weekday().num_days_from_sunday() as u16,
            t.day() as u16,
            t.hour() as u16,
            t.minute() as u16,
            t.second() as u16,
            (t.nanosecond() / 1_000_000).min(999) as u16,
        ];
        for (k, x) in v.iter().enumerate() {
            out[k * 2..k * 2 + 2].copy_from_slice(&x.to_le_bytes());
        }
    }
    out
}

/// The `Comment10Container` records of `comments`, replies after the comment they answer.
/// `lose` names what the format can't hold.
pub fn write(comments: &[Comment], lose: &mut dyn FnMut(&'static str)) -> Vec<Vec<u8>> {
    use crate::write::{atom, container};
    // Every reply level, each comment before its replies, up to the limit.
    let mut flat: Vec<&Comment> = vec![];
    let mut stack: Vec<&Comment> = comments.iter().rev().collect();
    while let Some(c) = stack.pop() {
        if flat.len() == MAX_COMMENTS {
            lose("comments past 10000 on a slide");
            break;
        }
        flat.push(c);
        if !c.replies.is_empty() {
            lose("comment replies (written as comments of their own)");
        }
        stack.extend(c.replies.iter().rev());
    }
    // Each author's comments numbered from 1, as their labels show.
    let mut counts: std::collections::HashMap<&str, i32> = std::collections::HashMap::new();
    let mut out = vec![];
    for c in flat {
        if c.resolved {
            lose("the resolved state of comments");
        }
        if c.shape.is_some() {
            lose("comments attached to a shape (written on the slide)");
        }
        let mut cut = |s: &str, max: usize| -> Vec<u8> {
            let units: Vec<u16> = s.encode_utf16().collect();
            let mut n = units.len().min(max);
            // Not between the halves of a surrogate pair.
            if n < units.len() && n > 0 && (0xD800..0xDC00).contains(&units[n - 1]) {
                n -= 1;
            }
            if n < units.len() {
                lose("comment names past 52 characters and texts past 32000 (cut)");
            }
            units[..n].iter().flat_map(|u| u.to_le_bytes()).collect()
        };
        let index = counts.entry(c.author.as_str()).or_insert(0);
        *index = index.saturating_add(1);
        let pos = |v: f64| if v.is_finite() { (v * MU).round().clamp(0.0, f64::from(i32::MAX)) as i32 } else { 0 };
        let mut a = index.to_le_bytes().to_vec();
        a.extend_from_slice(&date_struct(&c.date));
        a.extend_from_slice(&pos(c.x).to_le_bytes());
        a.extend_from_slice(&pos(c.y).to_le_bytes());
        let kids = [
            atom(rt::CSTRING, 0, &cut(&c.author, MAX_NAME)),
            atom(rt::CSTRING, 1, &cut(&c.text.replace("\r\n", "\r").replace('\n', "\r"), MAX_TEXT)),
            atom(rt::CSTRING, 2, &cut(&c.initials, MAX_NAME)),
            atom(COMMENT10_ATOM, 0, &a),
        ];
        out.push(container(COMMENT10, 0, &kids));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::write::{atom, container};

    /// Oversized names and texts are cut to what the format holds, never inside a surrogate pair.
    #[test]
    fn oversized_fields_are_cut_on_read() {
        let units = |s: &str| s.encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<u8>>();
        let author = format!("{}\u{1F600}tail", "a".repeat(MAX_NAME - 1));
        let text = "b".repeat(MAX_TEXT + 10);
        let kids = [atom(rt::CSTRING, 0, &units(&author)), atom(rt::CSTRING, 1, &units(&text)), atom(rt::CSTRING, 2, &units("AB"))];
        let bytes = container(COMMENT10, 0, &kids);
        let c = one(&Rec::at(&bytes, 0).unwrap());
        assert_eq!(c.author, "a".repeat(MAX_NAME - 1), "the half pair at the limit is left out");
        assert_eq!(c.text.len(), MAX_TEXT);
        assert_eq!(c.initials, "AB");
    }
}
