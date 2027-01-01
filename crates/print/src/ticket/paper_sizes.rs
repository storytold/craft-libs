//! Every paper size in a driver's PrintCapabilities, read from the XML alone.
use super::{NS_PSF, NS_PSK, NS_XSD, NS_XSI, Paper, completed_sizes, expanded, integer, named};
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
    let options: Vec<Node<'_, '_>> = document
        .root_element()
        .children()
        .filter(|n| n.has_tag_name((NS_PSF, "Feature")) && named(*n, "PageMediaSize"))
        .flat_map(|feature| feature.children())
        .filter(|n| n.has_tag_name((NS_PSF, "Option")))
        .collect();
    let (papers, keywords): (Vec<Paper<'_>>, Vec<Option<&str>>) = options.iter().map(|option| one_sided(*option)).unzip();
    let completed = completed_sizes(&papers, |index| keywords[index]);
    let sizes = options
        .into_iter()
        .enumerate()
        .filter_map(|(index, option)| {
            let sides = match completed.iter().find(|(i, _)| *i == index) {
                Some((_, (width, height))) => (Side::Fixed(*width), Side::Fixed(*height)),
                None => (side(option, WIDTH)?, side(option, HEIGHT)?),
            };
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

/// `option` as a job reads it, and its Print Schema keyword, for [`completed_sizes`]. A side that is
/// missing or can't be read is zero, and an option with one that can't be read gives no keyword.
/// A job reads sides from `xsd:integer` values and the display name from an `xsd:string` value.
/// Both sides are zero when a ticket sets either of them: the size such an option has by default
/// does not keep a standard paper out of the list, since the option itself is listed at the ticket's
/// size. A job reads option and property names without a prefix in no namespace.
fn one_sided<'a>(option: Node<'a, '_>) -> (Paper<'a>, Option<&'a str>) {
    let scored = |keywords: &[&str]| property(option, "ScoredProperty", keywords);
    let parameter = |property: Node<'_, '_>| property.children().any(|n| n.has_tag_name((NS_PSF, "ParameterRef")));
    let number = |property: Node<'_, '_>| typed_value(property, "integer").and_then(|value| value.trim().parse::<i32>().ok());
    let (width, height) = (scored(&WIDTH[..1]), scored(&HEIGHT[..1]));
    let set_by_ticket = [width, height].into_iter().flatten().any(parameter);
    let side = |property: Option<Node<'_, '_>>| match property.and_then(number) {
        // A side below zero is not a missing one.
        Some(side) if !set_by_ticket => u32::try_from(side).unwrap_or(u32::MAX),
        _ => 0,
    };
    let keyword = option
        .attribute("name")
        .and_then(|name| name.split_once(':'))
        .filter(|(prefix, _)| option.lookup_namespace_uri(Some(*prefix)) == Some(NS_PSK))
        .map(|(_, keyword)| keyword);
    let name = property(option, "Property", &["DisplayName"]).and_then(|property| typed_value(property, "string"));
    let paper = Paper { width: side(width), height: side(height), name, keyword: keyword.is_some() };
    let readable = [width, height].into_iter().flatten().all(|property| number(property).is_some()) && scored(&[WIDTH[1], HEIGHT[1]]).is_none();
    (paper, keyword.filter(|_| readable))
}

/// The text of a prefixed property's `Value` with the given XML Schema type.
fn typed_value<'a>(property: Node<'a, '_>, kind: &str) -> Option<&'a str> {
    property.attribute("name")?.split_once(':')?;
    let value = property.children().find(|n| n.has_tag_name((NS_PSF, "Value")))?;
    let (prefix, local) = value.attribute((NS_XSI, "type"))?.split_once(':')?;
    if local != kind || value.lookup_namespace_uri(Some(prefix)) != Some(NS_XSD) {
        return None;
    }
    value.text()
}

/// The child of `option` with this tag that one of `keywords` names.
fn property<'a, 'input>(option: Node<'a, 'input>, tag: &str, keywords: &[&str]) -> Option<Node<'a, 'input>> {
    option.children().find(|n| n.has_tag_name((NS_PSF, tag)) && keywords.iter().any(|keyword| named(*n, keyword)))
}

/// The text of the `Value` of `property`.
fn value<'a>(property: Node<'a, '_>) -> Option<&'a str> {
    property.children().find(|n| n.has_tag_name((NS_PSF, "Value")))?.text()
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
    let property = property(option, "ScoredProperty", &keywords)?;
    if property.children().any(|n| n.has_tag_name((NS_PSF, "ParameterRef"))) {
        return Some(Side::Parameter);
    }
    value(property)?.trim().parse().ok().filter(listed).map(Side::Fixed)
}

/// The name the driver shows for `option`; `None` when it has none or a blank one.
fn display_name(option: Node<'_, '_>) -> Option<String> {
    let name = shown(value(property(option, "Property", &["DisplayName"])?)?);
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
