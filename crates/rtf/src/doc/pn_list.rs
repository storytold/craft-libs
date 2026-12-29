//! Lists as RTF stated them before it had list tables (Word 6.0 and 95; WordPad and other programs
//! on Windows' rich text control still do): the first paragraph has a `{\*\pn …}` group with the
//! kind of its number or bullet, and the paragraphs after it keep it until `\pard`. The
//! `{\pntext …}` before each paragraph holds what its number shows as, for readers that don't
//! know lists.

use super::Reader;
use craft_flow::{Affix, Label, ListInfo};
use craft_wordmodel::section::NumFormat;

/// Most characters kept of the text before or after a number.
const MAX_TEXT: usize = 32;

/// Above the numbers ([`ListInfo::list`]) other lists of the file may have.
const FIRST_LIST: u32 = 1 << 31;

/// The `{\*\pn …}` group being read.
#[derive(Debug, Default)]
pub(super) struct OldList {
    /// The number's format, or a bullet; none for a paragraph the group gives neither
    /// (`\pnlvlcont`).
    format: Option<NumFormat>,
    level: u8,
    start: Option<u32>,
    /// The number has those of the levels above before it (`\pnprev`).
    with_above: bool,
    before: String,
    after: String,
    font: i32,
}

impl Reader {
    /// A word of the `{\*\pn …}` group.
    pub(super) fn old_list_word(&mut self, word: &str, value: i32) {
        if word == "pnf" {
            // The text before and after the number is in its font.
            self.st.cp = self.font_cps.get(&value).copied();
        }
        let list = &mut self.old_list;
        match word {
            "pnlvlblt" => list.format = Some(NumFormat::Bullet),
            "pnlvlbody" => list.format = Some(NumFormat::Decimal),
            "pnlvl" => {
                list.format = Some(NumFormat::Decimal);
                list.level = value.clamp(1, 9) as u8 - 1;
            }
            "pnf" => list.font = value,
            "pnstart" => list.start = Some(value.clamp(0, 32_767) as u32),
            "pnprev" => list.with_above = true,
            _ => {
                if let (Some(format), Some(f)) = (number_format(word), &mut list.format)
                    && *f != NumFormat::Bullet
                {
                    *f = format;
                }
            }
        }
    }

    /// Text before (`\pntxtb`) or after (`\pntxta`) the number, or the bullet.
    pub(super) fn old_list_text(&mut self, after: bool, s: &str) {
        let text = if after { &mut self.old_list.after } else { &mut self.old_list.before };
        text.extend(s.chars().take(MAX_TEXT.saturating_sub(text.chars().count())));
    }

    /// The list of the paragraphs after the `{\*\pn …}` group that ends.
    pub(super) fn end_old_list(&mut self) -> Option<ListInfo> {
        let list = std::mem::take(&mut self.old_list);
        let format = list.format?;
        let ordered = format != NumFormat::Bullet;
        let label = if ordered {
            let shown = if list.with_above { list.level + 1 } else { 1 };
            let (prefix, suffix) = (Affix::new(&list.before), Affix::new(&list.after));
            Label { prefix, suffix, shown, ..Label::of_level(format, "%1") }
        } else {
            // The bullet is a character of its font, which a label doesn't keep.
            let font = self.fonts.get(&list.font).map_or("", |f| &**f);
            Label::of_level(format, &craft_wordmodel::symbol_fonts::map_text(font, &list.before))
        };
        let mut info = ListInfo { ordered, level: list.level, start: list.start.unwrap_or(1), label: Some(label), ..Default::default() };
        info.list = self.old_top.map_or(0, |top| top.list);
        if info.level == 0 {
            // Every paragraph may have the group, so one like the last goes on with its list. Another
            // number or bullet starts a list of its own.
            if self.old_top.is_some_and(|top| top != info) {
                self.old_lists = self.old_lists.saturating_add(1);
                info.list = FIRST_LIST.saturating_add(self.old_lists);
            }
            self.old_top = Some(info);
        }
        Some(info)
    }
}

fn number_format(word: &str) -> Option<NumFormat> {
    Some(match word {
        "pndec" => NumFormat::Decimal,
        "pncard" => NumFormat::CardinalText,
        "pnucltr" => NumFormat::UpperLetter,
        "pnucrm" => NumFormat::UpperRoman,
        "pnlcltr" => NumFormat::LowerLetter,
        "pnlcrm" => NumFormat::LowerRoman,
        "pnord" => NumFormat::Ordinal,
        "pnordt" => NumFormat::OrdinalText,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use craft_wordmodel::numbering::Counters;

    /// Each paragraph of `body` after the label it shows.
    fn shown(body: &str) -> Vec<String> {
        let rtf = format!(r"{{\rtf1\ansi{{\fonttbl{{\f0 Arial;}}{{\f3\fcharset2 Symbol;}}{{\f4\fcharset204 Arial Cyr;}}}}{body}}}");
        let d = crate::doc::import(rtf.as_bytes()).unwrap();
        let mut counters = Counters::default();
        let paras = d.body.iter().filter_map(|b| b.as_para());
        paras
            .map(|p| {
                let label = p.props.numbering.and_then(|n| counters.next_label(&d.numbering, n.num, n.level));
                format!("{} {}", label.map(|(l, _)| l).unwrap_or_default(), p.plain_text()).trim_start().to_string()
            })
            .collect()
    }

    /// As WordPad writes them: the group is only before the first paragraph of each list.
    #[test]
    fn lists_without_a_list_table_show_their_bullets_and_numbers() {
        let got = shown(
            r"\pard Before\par
\pard{\pntext\f3\'B7\tab}{\*\pn\pnlvlblt\pnf3\pnindent0{\pntxtb\'B7}}\fi-360\li720 one\par
{\pntext\f3\'B7\tab}two\par
\pard{\pntext\f0 (c)\tab}{\*\pn\pnlvlbody\pnf0\pnindent0\pnstart3\pnlcltr{\pntxtb(}{\*\pntxta)}}\fi-360\li720 three\par
{\pntext\f0 (d)\tab}four\par
\pard After\par",
        );
        assert_eq!(got, ["Before", "• one", "• two", "(c) three", "(d) four", "After"]);
    }

    /// Lists one right after the other don't run on, whatever makes them differ.
    #[test]
    fn adjacent_lists_are_numbered_apart() {
        let list = |words: &str| format!(r"\pard{{\*\pn\pnlvlbody{words}}}");
        let (dot, paren, letter, from) =
            (list(r"\pndec{\pntxta.}"), list(r"\pndec{\pntxta)}"), list(r"\pnlcltr{\pntxta)}"), list(r"\pndec\pnstart7{\pntxta.}"));
        let got = shown(&format!(r"{dot}a\par {dot}b\par {paren}c\par d\par {letter}e\par {dot}f\par {from}g\par h\par \pard i\par {dot}j\par"));
        assert_eq!(got, ["1. a", "2. b", "1) c", "2) d", "a) e", "1. f", "7. g", "8. h", "i", "1. j"]);
        // A cell's list is its own, too.
        let rtf = format!(r"{{\rtf1\trowd\cellx2000\cellx4000 {dot}\intbl a\par {paren}\intbl b\cell {paren}\intbl c\cell\row}}");
        let d = crate::doc::import(rtf.as_bytes()).unwrap();
        let mut counters = Counters::default();
        let cells = d.body.iter().filter_map(|b| b.as_table()).flat_map(|t| &t.rows).flat_map(|r| &r.cells);
        let paras = cells.flat_map(|c| c.blocks.iter()).filter_map(|b| b.as_para());
        let labels: Vec<String> = paras
            .filter_map(|p| p.props.numbering)
            .filter_map(|n| counters.next_label(&d.numbering, n.num, n.level))
            .map(|(label, _)| label)
            .collect();
        assert_eq!(labels, ["1.", "1)", "1)"]);
    }

    #[test]
    fn the_text_of_a_number_is_read_in_its_font_and_with_its_symbol_words() {
        let got = shown(
            r"\pard\f0{\*\pn\pnlvlbody\pndec{\pntxtb\emdash}{\pntxta\u8226\bullet\rquote}}a\par
\pard\f0{\*\pn\pnlvlbody\pnf4\pndec{\pntxta\'e6}}b\par",
        );
        assert_eq!(got, ["\u{2014}1\u{2022}\u{2019} a", "1\u{436} b"]);
    }

    #[test]
    fn an_old_outline_shows_the_numbers_above_and_skips_what_has_none() {
        let level = |n: u8, prev: &str| format!(r"\pard{{\*\pn\pnlvl{n}\pndec{prev}\pnstart1{{\pntxta.}}}}");
        let (first, second) = (level(1, ""), level(2, r"\pnprev"));
        let got = shown(&format!(r"{first}a\par {second}b\par c\par {first}d\par \pard{{\*\pn\pnlvlcont}}e\par"));
        assert_eq!(got, ["1. a", "1.1. b", "1.2. c", "2. d", "e"]);
    }
}
