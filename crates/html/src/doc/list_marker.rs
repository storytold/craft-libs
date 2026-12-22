//! List items that a word processor writes as paragraphs. The paragraph's `mso-list` names its list
//! and level, and its bullet or number stands before its text for programs that know no lists:
//! between `<![if !supportLists]>` and `<![endif]>` ([conditional comments]), in a span styled
//! `mso-list:Ignore`, or both. Read here, that marker becomes the label of a real list item.
//!
//! [conditional comments]: https://learn.microsoft.com/en-us/previous-versions/windows/internet-explorer/ie-developer/compatibility/ms537512(v=vs.85)

use std::collections::HashMap;
use std::sync::LazyLock;

use craft_flow::{Affix, Inline, Label, ListInfo};
use craft_wordmodel::section::NumFormat;
use craft_wordmodel::symbol_fonts::{is_symbol_font, symbol_char};

use super::builder::decls;

#[cfg(test)]
mod tests;

/// What `mso-list` says of an element.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum MsoList {
    /// `l0 level1 lfo1`: an item of list `l0` as `lfo1` numbers it, on the first level (0 here).
    Item { list: u32, numbering: u32, level: u8 },
    /// `Ignore`: an item's written-out bullet or number.
    Marker,
}

impl MsoList {
    /// The `mso-list` that counts in `css`, an element's declarations in cascade order.
    pub(super) fn of(css: &str) -> Option<MsoList> {
        let (_, value) = decls(css).filter(|(name, _)| name == "mso-list").last()?;
        if value.eq_ignore_ascii_case("ignore") {
            return Some(MsoList::Marker);
        }
        let number = |key: &str| value.split_whitespace().find_map(|word| word.strip_prefix(key)?.parse::<u32>().ok());
        let level = number("level")?.clamp(1, 9) as u8 - 1;
        Some(MsoList::Item { list: number("l")?, numbering: number("lfo")?, level })
    }
}

/// The level (from 0) of an item that names none, by where its text starts, `left` points in: a
/// level starts half an inch further in than the one above it, as in craft-wordmodel's own lists.
pub(super) fn level_at(left: f32) -> u8 {
    ((left / 36.0).round() - 1.0).clamp(0.0, 8.0) as u8
}

/// An item's written-out bullet or number while it is read. It goes into its paragraph as anything
/// else does, and only leaves it when a list label can stand for it.
pub(super) struct Marker {
    /// How many of the paragraph's inlines come before it.
    pub(super) from: usize,
    /// What stands in its text for each picture in it: the alternative text of one that can't be
    /// shown, nothing for one that is there.
    pub(super) pictures: Vec<String>,
}

impl Marker {
    /// The item on `level` that the marker, `written` in its paragraph, stands for: bulleted for one
    /// symbol or one picture, else numbered. `None` when no list label reads as it does: it is
    /// blank, has more than that or no number (`••`, `Note:`), or has one that a label can't show.
    pub(super) fn item(&self, written: &[Inline], level: u8) -> Option<ListInfo> {
        let bulleted = |bullet| ListInfo { level, label: Some(Label::bulleted(bullet)), ..Default::default() };
        let texts = written.iter().filter_map(|inline| match inline {
            Inline::Text(text, fmt) => Some((text.as_str(), fmt)),
            _ => None,
        });
        let text: String = texts.clone().map(|(text, _)| text).collect();
        // No-break spaces fill the room up to the item's text.
        let text = text.trim();
        // A label holds no picture: one by itself is the usual round bullet.
        if let [picture, more @ ..] = self.pictures.as_slice() {
            return (more.is_empty() && text == picture.trim()).then(|| bulleted(Some('•')));
        }
        let mut chars = text.chars();
        let (first, alone) = (chars.next()?, chars.next().is_none());
        // The font is that of the first character to show.
        let font = texts.clone().find(|(text, _)| !text.trim().is_empty()).and_then(|(_, fmt)| fmt.font.as_deref());
        let bullet = match font.filter(|font| is_symbol_font(font)) {
            Some(_) if !alone => return None,
            // The font's own codes stand for other characters, or for none: then the usual bullet.
            Some(font) if matches!(first, '\0'..='\u{ff}' | '\u{f000}'..='\u{f0ff}') => symbol_char(font, first),
            Some(_) => Some(first),
            // A small letter o by itself is a hollow round bullet drawn with a letter.
            None if text == "o" => Some('○'),
            None if alone && !first.is_alphanumeric() => Some(first),
            None => return numbered(text, level),
        };
        Some(bulleted(bullet))
    }
}

/// The numbered item whose label reads as `marker`: `1.`, `(b)`, `Article IV`, `2.1`.
fn numbered(marker: &str, level: u8) -> Option<ListInfo> {
    let number = last_word(marker)?;
    let (format, start) = written(number)?;
    let (mut prefix, suffix) = marker.rsplit_once(number)?;
    // Numbers joined to the item's own by full stops are those of the levels above it. The first
    // level has none above: there all that stands before the number is plain text.
    let mut shown = 1;
    while shown <= level
        && let Some(above) = prefix.strip_suffix('.')
    {
        prefix = above.trim_end_matches(char::is_alphanumeric);
        shown += 1;
    }
    let label = Label { format, prefix: Affix::new(prefix), suffix: Affix::new(suffix), shown, indent: None, hanging: None, align: None };
    // A label keeps short text only, and shows the levels above only so joined (not `1-1`).
    let kept = label.prefix.as_str() == prefix && label.suffix.as_str() == suffix;
    let joined = level == 0 || last_word(prefix).and_then(written).is_none();
    // Only the first level goes on from the number written: one below it starts over under each
    // item above, so a copy that begins inside a sublist must not set where the next one starts.
    let start = if level == 0 { start } else { 1 };
    (kept && joined).then(|| ListInfo { ordered: true, level, start, label: Some(label), ..Default::default() })
}

/// The last word of letters and digits in `text`.
fn last_word(text: &str) -> Option<&str> {
    text.split(|c: char| !c.is_alphanumeric()).rfind(|word| !word.is_empty())
}

/// The format that writes a number as `text`, and the number. Formats can write different numbers
/// alike (`i` is the first roman number and the ninth letter): then the lowest number, as most
/// lists are met near their start.
fn written(text: &str) -> Option<(NumFormat, u32)> {
    static WRITTEN: LazyLock<HashMap<String, (NumFormat, u32)>> = LazyLock::new(|| {
        let mut written = HashMap::new();
        for n in 1..=100 {
            // `一` to `九` are ideographic digits too, but lists count on with `十`.
            for format in NumFormat::ALL.into_iter().filter(|format| *format != NumFormat::IdeographDigital) {
                written.entry(format.format(n)).or_insert((format, n));
            }
        }
        written
    });
    // Higher numbers are read in plain digits only.
    WRITTEN.get(text).copied().or_else(|| Some((NumFormat::Decimal, text.parse::<u32>().ok()?.min(32_767))))
}
