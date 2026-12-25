//! List labels as a document's numbering shows them.

use craft_wordmodel::numbering::{Counters, Numbering};
use craft_wordmodel::symbol_fonts;

use super::types::ListInfo;

/// The labels a document's list paragraphs show, one after another in document order: each
/// level's own `w:lvlText` and number format, counted per abstract list, so that two lists count
/// apart while two numbering instances of one abstract list keep counting together.
///
/// A format that writes lists of its own ([`ListInfo`]) keeps its numbering to itself; this is
/// for a text format that writes the label as it reads on the page.
#[derive(Debug)]
pub struct ListLabels<'a> {
    numbering: &'a Numbering,
    counters: Counters,
}

impl<'a> ListLabels<'a> {
    /// Labels of the paragraphs of the document whose numbering this is.
    pub fn new(numbering: &'a Numbering) -> Self {
        ListLabels { numbering, counters: Counters::default() }
    }

    /// The label the list paragraph `li` shows, counting it. `None` when the source states no
    /// numbering instance for it ([`ListInfo::num`] is 0) or the numbering defines no such level.
    pub fn label(&mut self, li: &ListInfo) -> Option<String> {
        if li.num == 0 {
            return None;
        }
        let (label, level) = self.counters.next_label(self.numbering, li.num, li.level)?;
        // A bullet level's label is the character it shows, which may be a glyph of a symbol font
        // (Word's own bullets are): the label is the character that glyph stands for.
        Some(match level.chr.font.as_deref() {
            Some(font) => symbol_fonts::map_text(font, &label),
            None => label,
        })
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use craft_wordmodel::numbering::{AbstractNum, Level, Num};
    use craft_wordmodel::props::NumRef;
    use craft_wordmodel::section::NumFormat;
    use craft_wordmodel::{CharProps, Document, Paragraph, para_block};

    use super::*;
    use crate::{FBlock, FlowOpts, from_doc_with};

    fn level(format: NumFormat, text: &str) -> Level {
        Level { format, text: text.into(), ..Level::default() }
    }

    /// Two lists: an outline numbered through the Heading styles (`%1.`, `%1.%2.`), and a list
    /// of its own (`%1)`, `%2.`) with two numbering instances.
    fn document() -> Document {
        let mut doc = Document::new();
        for (style, level) in [("Heading1", 0), ("Heading2", 1)] {
            if let Some(s) = Arc::make_mut(&mut doc.styles).get_mut(style) {
                s.para.numbering = Some(NumRef { num: 1, level });
            }
        }
        doc.numbering = Arc::new(Numbering {
            abstracts: vec![
                AbstractNum { id: 0, levels: vec![level(NumFormat::Decimal, "%1."), level(NumFormat::Decimal, "%1.%2.")], ..Default::default() },
                AbstractNum { id: 1, levels: vec![level(NumFormat::LowerLetter, "%1)"), level(NumFormat::Decimal, "%2.")], ..Default::default() },
            ],
            nums: vec![
                Num { id: 1, abstract_id: 0, ..Default::default() },
                Num { id: 2, abstract_id: 1, ..Default::default() },
                Num { id: 3, abstract_id: 1, ..Default::default() },
            ],
        });
        let heading = |text: &str, style: &str| {
            let mut p = Paragraph::with_text(text, CharProps::default());
            p.props.style = Some(style.into());
            para_block(p)
        };
        let item = |text: &str, num: u32| {
            let mut p = Paragraph::with_text(text, CharProps::default());
            p.props.numbering = Some(NumRef { num, level: 1 });
            para_block(p)
        };
        doc.body = vec![
            heading("Scope", "Heading1"),
            heading("Purpose", "Heading2"),
            heading("Applicability", "Heading2"),
            heading("Procedure", "Heading1"),
            heading("Preparation", "Heading2"),
            item("Step one", 2),
            item("Step two", 2),
            item("Step three", 2),
            heading("Cleaning", "Heading2"),
            item("Task one", 3),
            item("Task two", 3),
        ];
        doc
    }

    /// The labels of a text export follow the document's numbering, not the paragraph's level:
    /// a level shows its own level text, the lists count apart, and two numbering instances of
    /// one abstract list keep counting together.
    #[test]
    fn labels_follow_the_numbering() {
        let doc = document();
        let flow = from_doc_with(&doc, FlowOpts { numbering: true, ..Default::default() });
        let mut labels = ListLabels::new(&doc.numbering);
        let shown: Vec<String> = flow
            .blocks
            .iter()
            .filter_map(|b| match b {
                FBlock::Para(p) => p.list.as_ref().and_then(|li| labels.label(li)),
                FBlock::Table(_) => None,
            })
            .collect();
        assert_eq!(shown, ["1.", "1.1.", "1.2.", "2.", "2.1.", "1.", "2.", "3.", "2.2.", "4.", "5."]);
    }

    /// A bullet level whose character is a glyph of a symbol font (Word's own bullets are)
    /// shows the character that glyph stands for, not the private-use code Word stores.
    #[test]
    fn a_symbol_font_bullet_shows_its_character() {
        let mut doc = Document::new();
        doc.numbering = Arc::new(Numbering {
            abstracts: vec![AbstractNum {
                id: 0,
                levels: vec![Level {
                    format: NumFormat::Bullet,
                    text: "\u{f0b7}".into(),
                    chr: CharProps { font: Some("Symbol".into()), ..CharProps::default() },
                    ..Level::default()
                }],
                ..Default::default()
            }],
            nums: vec![Num { id: 1, abstract_id: 0, ..Default::default() }],
        });
        let mut p = Paragraph::with_text("alpha", CharProps::default());
        p.props.numbering = Some(NumRef { num: 1, level: 0 });
        doc.body = vec![para_block(p)];
        let mut labels = ListLabels::new(&doc.numbering);
        assert_eq!(labels.label(&ListInfo { num: 1, level: 0, ..Default::default() }), Some("•".to_string()));
    }

    /// A list the source states no numbering instance for (ODT) gets no label here, so that
    /// such a format keeps numbering its own way.
    #[test]
    fn a_list_without_a_numbering_instance_has_no_label() {
        let doc = document();
        let mut labels = ListLabels::new(&doc.numbering);
        assert_eq!(labels.label(&ListInfo { num: 2, level: 0, ..Default::default() }), Some("a)".to_string()));
        assert_eq!(labels.label(&ListInfo { ordered: true, ..Default::default() }), None);
    }
}
