//! Every paper size in a driver's PrintCapabilities, read from the XML alone.
use super::{NS_PSF, expanded, integer, named};
use crate::WindowsPaperSize;
use crate::windows_paper::PAPER_TOLERANCE;
use roxmltree::Node;
use std::cell::LazyCell;

/// The most sizes listed for one driver.
pub(super) const MAX_SIZES: usize = 1024;
/// The longest side listed, in micrometres: 200 inches, the longest a job can ask for.
pub(super) const MAX_SIDE: u32 = 5_080_000;
/// The most characters kept of a paper's key and of its name.
pub(super) const MAX_NAME: usize = 256;

/// The keywords of a sheet's width and height. The PostScript custom size
/// (`psk:PSCustomMediaSize`) has the second pair.
const WIDTH: [&str; 2] = ["MediaSizeWidth", "PSWidth"];
const HEIGHT: [&str; 2] = ["MediaSizeHeight", "PSHeight"];

/// How a paper option gives one of its sides.
#[derive(Clone, Copy)]
enum Side {
    /// In micrometres.
    Fixed(u32),
    /// Through a parameter that a ticket sets.
    Parameter,
}

/// The sizes [`crate::windows_paper_sizes`] lists, in the driver's order. `default_ticket` gives the
/// user's default ticket. It is asked for once, and only when the driver has a custom size: the
/// capabilities hold just the default of the size's parameters, often the smallest the driver
/// takes. `None` when the capabilities can't be read.
pub(crate) fn paper_sizes(capabilities: &str, default_ticket: impl FnOnce() -> Option<String>) -> Option<Vec<WindowsPaperSize>> {
    let document = crate::xml::parse(capabilities).ok()?;
    let set = LazyCell::new(|| default_ticket().and_then(|ticket| ticket_paper(&ticket)));
    let sizes = document
        .root_element()
        .children()
        .filter(|n| n.has_tag_name((NS_PSF, "Feature")) && named(*n, "PageMediaSize"))
        .flat_map(|feature| feature.children())
        .filter(|n| n.has_tag_name((NS_PSF, "Option")))
        .filter_map(|option| {
            let sides = (side(option, WIDTH)?, side(option, HEIGHT)?);
            let ((width, height), custom) = match sides {
                (Side::Fixed(width), Side::Fixed(height)) => ((width, height), false),
                (width, height) => {
                    let size = (*set)?;
                    // A roll fixes one side; a ticket for another paper does not set its length.
                    let fits = |side, set: u32| match side {
                        Side::Fixed(um) => um.abs_diff(set) <= PAPER_TOLERANCE,
                        Side::Parameter => true,
                    };
                    if !fits(width, size.0) || !fits(height, size.1) {
                        return None;
                    }
                    (size, true)
                }
            };
            let key = option.attribute("name").map(|name| shown(&expanded(option, name).1)).unwrap_or_default();
            let name = display_name(option)
                .or_else(|| (!key.is_empty()).then(|| key.clone()))
                .unwrap_or_else(|| format!("{:.1} x {:.1} pt", f64::from(width) * 72.0 / 25_400.0, f64::from(height) * 72.0 / 25_400.0));
            Some(WindowsPaperSize { key, name, width, height, custom })
        })
        .take(MAX_SIZES)
        .collect();
    Some(sizes)
}

/// The size of the paper `ticket` chooses, in micrometres; `None` when a side is missing or is not
/// one that is [`listed`].
fn ticket_paper(ticket: &str) -> Option<(u32, u32)> {
    let document = crate::xml::parse(ticket).ok()?;
    let media = document.root_element().children().find(|n| n.has_tag_name((NS_PSF, "Feature")) && named(*n, "PageMediaSize"))?;
    let side = |keywords: [&str; 2]| keywords.into_iter().find_map(|keyword| integer(&document, media, "ScoredProperty", keyword));
    Some((side(WIDTH).filter(listed)?, side(HEIGHT).filter(listed)?))
}

/// Whether a side of `um` micrometres is over zero and at most [`MAX_SIDE`].
fn listed(um: &u32) -> bool {
    (1..=MAX_SIDE).contains(um)
}

/// The side of `option` that one of `keywords` names; `None` when it has none, or a value that is
/// not a whole number or not [`listed`]. A roll's fixed side is refused here, before
/// [`PAPER_TOLERANCE`] compares it with the ticket's.
fn side(option: Node<'_, '_>, keywords: [&str; 2]) -> Option<Side> {
    let property = option.children().find(|n| n.has_tag_name((NS_PSF, "ScoredProperty")) && keywords.iter().any(|keyword| named(*n, keyword)))?;
    if property.children().any(|n| n.has_tag_name((NS_PSF, "ParameterRef"))) {
        return Some(Side::Parameter);
    }
    let value = property.children().find(|n| n.has_tag_name((NS_PSF, "Value")))?;
    value.text()?.trim().parse().ok().filter(listed).map(Side::Fixed)
}

/// The name the driver shows for `option`; `None` when it has none or a blank one.
fn display_name(option: Node<'_, '_>) -> Option<String> {
    let property = option.children().find(|n| n.has_tag_name((NS_PSF, "Property")) && named(*n, "DisplayName"))?;
    let name = shown(property.children().find(|n| n.has_tag_name((NS_PSF, "Value")))?.text()?);
    (!name.is_empty()).then_some(name)
}

/// `text` as one trimmed line of at most [`MAX_NAME`] characters. The Unicode line and paragraph
/// separators break a line too, and `char::is_control` does not cover them.
fn shown(text: &str) -> String {
    let breaks = |c: char| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}');
    text.trim().chars().take(MAX_NAME).map(|c| if breaks(c) { ' ' } else { c }).collect()
}

#[cfg(test)]
pub(crate) mod tests;
