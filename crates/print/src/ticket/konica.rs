//! Duplex features exposed by the Konica Minolta A3 PS-PPD driver.
use super::{Duplex, NS_PSF, NS_PSK, named_in};
use roxmltree::{Document, Node};

const KM: &str = "http://www.konicaminolta.com/printschema/2006";
const SIDES: &str = "DocumentKMDuplex";
const BINDING: &str = "DocumentBinding";

fn features<'a>(doc: &'a Document<'_>, ns: &'static str, feature: &'static str) -> impl Iterator<Item = Node<'a, 'a>> {
    doc.root_element().children().filter(move |n| n.has_tag_name((NS_PSF, "Feature")) && named_in(*n, ns, feature))
}

fn offers(doc: &Document<'_>, feature: &'static str, option: &str) -> bool {
    features(doc, KM, feature).flat_map(|f| f.children()).any(|n| n.has_tag_name((NS_PSF, "Option")) && named_in(n, KM, option))
}

pub(super) fn present(doc: &Document<'_>) -> bool {
    features(doc, KM, SIDES).next().is_some()
}

pub(super) fn supports_duplex(doc: &Document<'_>) -> bool {
    offers(doc, SIDES, "_2Sided") && ["LeftBinding", "RightBinding", "TopBinding"].iter().any(|o| offers(doc, BINDING, o))
}

fn horizontal_binding(duplex: Duplex, landscape: bool) -> bool {
    (duplex == Duplex::LongEdge) == landscape
}

/// Generate only advertised vendor options. An unsupported request is refused before spooling.
pub(super) fn request(doc: &Document<'_>, duplex: Duplex, landscape: bool) -> Result<String, crate::Error> {
    let feature = |f: &str, o: &str| format!(r#"<psf:Feature xmlns:km="{KM}" name="km:{f}"><psf:Option name="km:{o}"/></psf:Feature>"#);
    let sides = if duplex == Duplex::Off { "_1Sided" } else { "_2Sided" };
    let unsupported = || super::spool_error("the printer does not offer the requested simplex/duplex setting");
    if !offers(doc, SIDES, sides) {
        return Err(unsupported());
    }
    let mut xml = feature(SIDES, sides);
    if duplex != Duplex::Off {
        let options: &[&str] = if horizontal_binding(duplex, landscape) { &["TopBinding"] } else { &["LeftBinding", "RightBinding"] };
        let binding = options.iter().find(|o| offers(doc, BINDING, o)).ok_or_else(unsupported)?;
        xml.push_str(&feature(BINDING, binding));
    }
    Ok(xml)
}

/// A validated ticket has one feature with one option. Duplicate or unresolved values are ambiguous.
fn selected<'a>(doc: &'a Document<'_>, ns: &'static str, feature: &'static str) -> Option<Node<'a, 'a>> {
    let mut matches = features(doc, ns, feature);
    let f = matches.next()?;
    if matches.next().is_some() {
        return None;
    }
    let mut options = f.children().filter(|n| n.has_tag_name((NS_PSF, "Option")));
    let o = options.next()?;
    options.next().is_none().then_some(o)
}

pub(super) fn sides(doc: &Document<'_>) -> Option<bool> {
    let node = selected(doc, KM, SIDES)?;
    if named_in(node, KM, "_1Sided") {
        Some(false)
    } else if named_in(node, KM, "_2Sided") {
        Some(true)
    } else {
        None
    }
}

pub(super) fn retained(doc: &Document<'_>, duplex: Duplex) -> bool {
    if sides(doc) != Some(duplex != Duplex::Off) {
        return false;
    }
    if duplex == Duplex::Off {
        return true;
    }
    let Some(orientation) = selected(doc, NS_PSK, "PageOrientation") else { return false };
    let landscape = if ["Landscape", "ReverseLandscape"].iter().any(|n| named_in(orientation, NS_PSK, n)) {
        true
    } else if ["Portrait", "ReversePortrait"].iter().any(|n| named_in(orientation, NS_PSK, n)) {
        false
    } else {
        return false;
    };
    let Some(binding) = selected(doc, KM, BINDING) else { return false };
    if horizontal_binding(duplex, landscape) {
        named_in(binding, KM, "TopBinding")
    } else {
        named_in(binding, KM, "LeftBinding") || named_in(binding, KM, "RightBinding")
    }
}
