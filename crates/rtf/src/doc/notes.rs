//! How footnotes and endnotes are numbered and placed (RTF 1.9.1, "Footnotes and Endnotes" and
//! "Section Formatting Properties"): `\ftnstartN`, `\ftnnar`… for the document's footnotes,
//! `\aftn…` for its endnotes, and the same with an `s` before them for one section's.

use craft_wordmodel::section::{MAX_NOTE_START, NotePos, NoteProps, NoteRestart, NumFormat};

/// The number formats and the end of their words, after `\ftn` or `\aftn`.
const FORMATS: [(&str, NumFormat); 6] = [
    ("nar", NumFormat::Decimal),
    ("nalc", NumFormat::LowerLetter),
    ("nauc", NumFormat::UpperLetter),
    ("nrlc", NumFormat::LowerRoman),
    ("nruc", NumFormat::UpperRoman),
    ("nchi", NumFormat::Chicago),
];

const RESTARTS: [(&str, NoteRestart); 3] =
    [("rstcont", NoteRestart::Continuous), ("restart", NoteRestart::EachSect), ("rstpg", NoteRestart::EachPage)];

/// The words that place notes at an end, footnotes' then endnotes'.
const ENDS: [[(&str, NotePos); 2]; 2] =
    [[("endnotes", NotePos::SectEnd), ("enddoc", NotePos::DocEnd)], [("aendnotes", NotePos::SectEnd), ("aenddoc", NotePos::DocEnd)]];

const FOOTS: [(&str, NotePos); 2] = [("bj", NotePos::PageBottom), ("tj", NotePos::BeneathText)];

fn value<T: Copy>(table: &[(&str, T)], word: &str) -> Option<T> {
    table.iter().find(|(w, _)| *w == word).map(|(_, v)| *v)
}

fn word<T: PartialEq>(table: &[(&'static str, T)], value: Option<T>) -> Option<&'static str> {
    table.iter().find(|(_, v)| Some(v) == value.as_ref()).map(|(w, _)| *w)
}

/// The options of footnotes, then endnotes, of a document or one of its sections.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct NoteWords(pub(super) [NoteProps; 2]);

impl NoteWords {
    /// Takes the document word `w`; false when it isn't about notes' numbers or places.
    pub(super) fn take(&mut self, w: &str, p: Option<i32>) -> bool {
        for (props, ends) in self.0.iter_mut().zip(&ENDS) {
            if let Some(pos) = value(ends, w) {
                props.pos = Some(pos);
                return true;
            }
        }
        let [foot, end] = &mut self.0;
        let (props, w) = match (w.strip_prefix("ftn"), w.strip_prefix("aftn")) {
            (Some(w), _) => (foot, w),
            (_, Some(w)) => (end, w),
            _ => return false,
        };
        if let Some(f) = value(&FORMATS, w) {
            props.num_fmt = Some(f);
        } else if let Some(r) = value(&RESTARTS, w) {
            props.num_restart = Some(r);
        } else if let Some(pos) = value(&FOOTS, w) {
            props.pos = Some(pos);
        } else if w == "start" {
            props.num_start = Some(p.unwrap_or(1).clamp(1, MAX_NOTE_START as i32) as u32);
        } else {
            return false;
        }
        true
    }

    /// The document's words for these options, or a section's (which has none for notes at an
    /// end). A format RTF has no word for is left out.
    pub(super) fn words(&self, section: bool) -> String {
        let mut out = String::new();
        let s = if section { "s" } else { "" };
        for ((props, ends), a) in self.0.iter().zip(&ENDS).zip(["", "a"]) {
            let ftn = format!("\\{s}{a}ftn");
            if let Some(w) = word(ends, props.pos).filter(|_| !section) {
                out.push_str(&format!("\\{w}"));
            }
            for w in [word(&FOOTS, props.pos), word(&FORMATS, props.num_fmt), word(&RESTARTS, props.num_restart)].into_iter().flatten() {
                out.push_str(&format!("{ftn}{w}"));
            }
            if let Some(n) = props.num_start {
                out.push_str(&format!("{ftn}start{}", n.clamp(1, MAX_NOTE_START)));
            }
        }
        out
    }
}
