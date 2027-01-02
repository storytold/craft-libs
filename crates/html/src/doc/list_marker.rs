//! List items that a word processor writes as paragraphs. The paragraph's `mso-list` names its list
//! and level, and its bullet or number stands before its text for programs that know no lists:
//! between `<![if !supportLists]>` and `<![endif]>` ([conditional comments]), in a span styled
//! `mso-list:Ignore`, or both. Read here, that marker becomes the label of a real list item, in a
//! list that shows it as it was written.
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
    /// The next item of `list`, on `level`, that the marker, `written` in its paragraph, stands for:
    /// bulleted for one symbol or one picture, else numbered. `None` when its label there would not
    /// read as the marker does. No label does when the marker is blank, has more than that or no
    /// number (`••`, `Note:`), or has more text around its number than a label keeps.
    pub(super) fn item(&self, written: &[Inline], level: u8, list: &mut List) -> Option<ListInfo> {
        let texts = written.iter().filter_map(|inline| match inline {
            Inline::Text(text, fmt) => Some((text.as_str(), fmt)),
            _ => None,
        });
        let text: String = texts.clone().map(|(text, _)| text).collect();
        // No-break spaces fill the room up to the item's text.
        let text = text.trim();
        // A label holds no picture: one by itself is the usual round bullet.
        if let [picture, more @ ..] = self.pictures.as_slice() {
            return if more.is_empty() && text == picture.trim() { list.next(level, text, Some(Label::bulleted(Some('•')))) } else { None };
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
            // A small letter o by itself is a hollow round bullet drawn with a letter, unless its list is at n.
            None if text == "o" => Some('○'),
            None if alone && !first.is_alphanumeric() => Some(first),
            None => return list.next(level, text, None),
        };
        let label = Label::bulleted(bullet);
        // A label drops a `%`, which would stand for a number in it.
        if label.bullet() != bullet {
            return None;
        }
        list.next(level, text, Some(label))
    }
}

/// A list while its items are read, counted as its document will count it
/// ([`Counters`](craft_wordmodel::numbering::Counters)): so an item is only put into a list that
/// shows what was written before the item's text.
pub(super) struct List {
    /// Its number ([`ListInfo::list`]).
    pub(super) number: u32,
    levels: [Level; 9],
}

#[derive(Clone, Copy, Default)]
struct Level {
    /// The label of its items, once it has one.
    label: Option<Label>,
    /// The number it starts from.
    start: u32,
    /// The number it is at, when it has counted since an item above it.
    at: Option<u32>,
}

impl Level {
    /// The number it is at, as its label writes it.
    fn number(&self) -> Option<String> {
        let label = self.label.filter(|label| label.format != NumFormat::Bullet)?;
        Some(label.format.format(self.at?))
    }
}

impl List {
    pub(super) fn new(number: u32) -> List {
        List { number, levels: Default::default() }
    }

    /// The list's next item, on `level`, if its label then shows a number that reads as `marker`, or
    /// is the `bullet` that the marker can be.
    fn next(&mut self, level: u8, marker: &str, bullet: Option<Label>) -> Option<ListInfo> {
        let mut levels = self.levels;
        let (above, rest) = levels.split_at_mut(level.into());
        let (own, below) = rest.split_first_mut()?;
        // An item counts the levels above it that have not counted yet, and has those below it start over.
        for level in above.iter_mut() {
            level.at.get_or_insert(level.start);
        }
        for level in below {
            level.at = None;
        }
        match (own.label, own.at) {
            (Some(_), at) => own.at = Some(at.map_or(own.start, |number| number.saturating_add(1))),
            (None, None) => {
                let (label, start) = bullet.map(|label| (label, 1)).or_else(|| numbered(marker, above))?;
                *own = Level { label: Some(label), start, at: Some(start) };
            }
            // Only items below it came so far: the number that they counted for it is not known.
            (None, Some(_)) => return None,
        }
        let label = own.label?;
        let ordered = label.format != NumFormat::Bullet;
        // On the list's first level this is the number of the item itself, for a writer that opens
        // the list again after other text. Not below it: such a writer opens the levels above with
        // the same number, and their next item would count on from that.
        let start = if ordered && above.iter().all(|level| level.label.is_none()) { own.at? } else { own.start };
        let fits = if ordered {
            let shown = levels.get(..=usize::from(level))?.iter().rev().take(label.shown.into());
            let numbers = shown.filter_map(Level::number).reduce(|below, above| format!("{above}.{below}"))?;
            format!("{}{numbers}{}", label.prefix.as_str(), label.suffix.as_str()) == marker
        } else {
            bullet == Some(label)
        };
        if !fits {
            return None;
        }
        self.levels = levels;
        Some(ListInfo { ordered, level, start, list: self.number, label: Some(label), ..Default::default() })
    }
}

/// The label that reads as `marker`, and the number in it: `1.`, `(b)`, `Article IV`, `2.1`.
fn numbered(marker: &str, above: &[Level]) -> Option<(Label, u32)> {
    let number = marker.split(|c: char| !c.is_alphanumeric()).rfind(|word| !word.is_empty())?;
    let (format, start) = written(number)?;
    let (mut prefix, suffix) = marker.rsplit_once(number)?;
    // The numbers that the levels above it are at, joined to its own by full stops, are theirs.
    // Any other number there is plain text, like that of a level that has no items in this list.
    let mut shown = 1;
    for level in above.iter().rev() {
        let Some(rest) = level.number().and_then(|number| prefix.strip_suffix('.')?.strip_suffix(number.as_str())) else { break };
        if rest.ends_with(char::is_alphanumeric) {
            break;
        }
        (prefix, shown) = (rest, shown + 1);
    }
    Some((Label { format, prefix: Affix::new(prefix), suffix: Affix::new(suffix), shown, indent: None, hanging: None, align: None }, start))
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
