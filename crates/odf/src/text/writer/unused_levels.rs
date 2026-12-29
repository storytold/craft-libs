//! The levels of a list no item of it is at.

use craft_wordmodel::numbering::Numbering;
use craft_wordmodel::section::NumFormat;

use super::{ListOut, Writer, model};

impl Writer {
    /// `levels`, as the items of a stretch of numbering instance `num` give them, with the document's own
    /// definition where no item is at a level. An item below shows that level's number too
    /// ("A.1"), and the list may go on there later.
    pub(super) fn all_levels(&self, num: u32, mut levels: [ListOut; 9]) -> [ListOut; 9] {
        // The levels a legal item shows in Arabic digits, whatever their own format.
        let mut legal = [false; 9];
        for (at, _) in (0..).zip(&levels).filter(|(_, l)| l.label.is_some()) {
            let Some(level) = self.numbering.level(num, at).filter(|l| l.legal) else { continue };
            for (shown, legal) in (1..=at).zip(&mut legal) {
                *legal |= level.text.contains(&format!("%{shown}"));
            }
        }
        for ((at, level), legal) in (0..).zip(&mut levels).zip(legal).filter(|((_, l), _)| l.label.is_none()) {
            *level = defined(&self.numbering, num, at, legal).unwrap_or(*level);
        }
        levels
    }
}

/// Level `at` of instance `num` as the document defines it, in Arabic digits for a `legal` item.
fn defined(numbering: &Numbering, num: u32, at: u8, legal: bool) -> Option<ListOut> {
    let level = numbering.level(num, at)?;
    let format = match level.format {
        f @ (NumFormat::Bullet | NumFormat::None | NumFormat::DecimalZero) => f,
        _ if legal => NumFormat::Decimal,
        f => f,
    };
    let own_start = numbering.num(num)?.start_overrides.iter().find(|(l, _)| *l == at);
    Some(ListOut {
        // One without a number shows its text, if any, and no bullet.
        ordered: level.format != NumFormat::Bullet,
        label: Some(model::Label::of_level(format, &level.text).placed(level.indent, level.hanging, level.align)),
        start: own_start.map_or(level.start, |(_, start)| *start),
    })
}
