//! The space above and below a paragraph.

use craft_wordmodel::props::ParaProps;
use craft_wordmodel::styles::StyleSheet;

use super::{Kind, Para, Writer, model};

/// `spacing` and `contextual` (no space between paragraphs of one style) of something based on
/// the paragraph style `parent`, as they are written. LibreOffice takes `fo:margin-top`,
/// `fo:margin-bottom` and `style:contextual-spacing` as one: when a style states only some, the
/// others are the document's defaults, not its parent's (observed). So with one of them all are
/// stated, those not set here as the parent has them, or without one as the document's defaults
/// do: its ODF parent is then Standard, which is Normal.
pub(in crate::text) fn margins(
    sheet: &StyleSheet,
    parent: Option<&str>,
    mut spacing: model::Spacing,
    contextual: Option<bool>,
) -> (model::Spacing, Option<bool>) {
    if spacing.before.is_none() && spacing.after.is_none() && contextual.is_none() {
        return (spacing, contextual);
    }
    let Some(parent) = parent else {
        let under = &sheet.default_para;
        spacing.before.get_or_insert(under.space_before.unwrap_or(0.0));
        spacing.after.get_or_insert(under.space_after.unwrap_or(0.0));
        return (spacing, contextual.or(Some(under.contextual_spacing == Some(true))));
    };
    let under = sheet.resolve_para(&ParaProps { style: Some(parent.into()), ..Default::default() });
    spacing.before.get_or_insert(under.space_before);
    spacing.after.get_or_insert(under.space_after);
    (spacing, contextual.or(under.contextual_spacing.then_some(true)))
}

impl Writer {
    /// The [`margins`] of a paragraph.
    pub(super) fn para_margins(&self, p: &Para) -> (model::Spacing, Option<bool>) {
        let named = p.extra.as_ref().and_then(|x| x.style.clone());
        let style = named.unwrap_or_else(|| match (p.kind, self.note_parent) {
            (Kind::Normal, Some(note)) => format!("{note}Text"),
            (Kind::Heading(n), _) => format!("Heading{}", n.clamp(1, 6)),
            (Kind::Title, _) => "Title".into(),
            (Kind::Quote, _) => "Quote".into(),
            (Kind::Code, _) => model::CODE_STYLE.into(),
            (Kind::Normal | Kind::Rule, _) => "Normal".into(),
        });
        margins(&self.sheet, Some(&style), p.spacing, p.extra.as_ref().and_then(|x| x.contextual_spacing))
    }
}
