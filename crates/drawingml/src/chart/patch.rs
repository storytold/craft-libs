//! New data in the caches of a chart part that is kept as XML: only series names and points change,
//! so number formats, text properties and extensions stay. Which charts may be patched, and what
//! happens to an embedded workbook that still holds the old data, is the caller's decision.
//!
//! The functions edit a [`craft_xml::El`] tree in place. After a `None` the tree may be partly
//! edited: drop it.

use std::collections::HashMap;

use craft_xml::{El, Local, Node};

/// The cache of a data source (`c:val`, `c:yVal`, `c:cat`): under its `reference` child
/// (`numRef/numCache`, `strRef/strCache`), or the `literal` child itself (`numLit`, `strLit`).
/// `None` when there is neither, or the reference has no cache.
pub fn cache_mut<'a>(source: &'a mut El, reference: &str, cache: &str, literal: &str) -> Option<&'a mut El> {
    if source.child(Local(reference)).is_some() {
        source.child_mut(Local(reference))?.child_mut(Local(cache))
    } else {
        source.child_mut(Local(literal))
    }
}

/// Renames a series (`c:ser`): its literal `c:tx/c:v`, or the one point of the cache under
/// `c:tx/c:strRef`. The formula stays. `None` when the series has neither.
pub fn set_name(ser: &mut El, name: &str) -> Option<()> {
    let tx = ser.child_mut(Local("tx"))?;
    if let Some(v) = tx.child_mut(Local("v")) {
        v.children = vec![Node::Text(name.to_string())];
        return Some(());
    }
    set_points(tx.child_mut(Local("strRef"))?.child_mut(Local("strCache"))?, &[Some(name.to_string())])
}

/// Replaces a cache's points with `values`, one per index; a `None` leaves a gap. A point keeps its
/// own attributes (a `formatCode`), and the cache its format and extensions. `None` when the cache
/// has no `ptCount`.
pub fn set_points(cache: &mut El, values: &[Option<String>]) -> Option<()> {
    let prefix = match cache.prefix() {
        "" => String::new(),
        p => format!("{p}:"),
    };
    // By index: searching the old points for each new one is quadratic.
    let mut old: HashMap<String, El> = HashMap::new();
    for pt in cache.children(Local("pt")) {
        if let Some(idx) = pt.attr("idx") {
            old.entry(idx.to_string()).or_insert_with(|| pt.clone());
        }
    }
    cache.children.retain(|n| !matches!(n, Node::El(e) if e.local() == "pt"));
    cache.child_mut(Local("ptCount"))?.set_attr("val", values.len());
    let at = cache.children.iter().position(|n| matches!(n, Node::El(e) if e.local() == "extLst")).unwrap_or(cache.children.len());
    let points: Vec<Node> = values
        .iter()
        .enumerate()
        .filter_map(|(i, value)| {
            let value = value.as_ref()?;
            let idx = i.to_string();
            let mut pt = old.remove(&idx).unwrap_or_else(|| El::new(format!("{prefix}pt")).with_attr("idx", &idx));
            pt.children = vec![Node::El(El::new(format!("{prefix}v")).with_text(value.clone()))];
            Some(Node::El(pt))
        })
        .collect();
    cache.children.splice(at..at, points);
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::xmlx;

    fn el(xml: &str) -> El {
        xmlx::parse(xml.as_bytes()).unwrap()
    }

    fn texts(v: &[Option<&str>]) -> Vec<Option<String>> {
        v.iter().map(|s| s.map(str::to_string)).collect()
    }

    #[test]
    fn a_cache_is_found_under_its_reference_or_as_the_literal() {
        let mut referenced = el("<c:val><c:numRef><c:f>A1</c:f><c:numCache/></c:numRef></c:val>");
        assert_eq!(cache_mut(&mut referenced, "numRef", "numCache", "numLit").unwrap().local(), "numCache");
        let mut literal = el("<c:val><c:numLit/></c:val>");
        assert_eq!(cache_mut(&mut literal, "numRef", "numCache", "numLit").unwrap().local(), "numLit");
        let mut uncached = el("<c:val><c:numRef><c:f>A1</c:f></c:numRef><c:numLit/></c:val>");
        assert!(cache_mut(&mut uncached, "numRef", "numCache", "numLit").is_none());
        assert!(cache_mut(&mut el("<c:cat/>"), "strRef", "strCache", "strLit").is_none());
    }

    #[test]
    fn new_points_keep_the_format_point_attributes_and_extensions() {
        let mut cache = el(concat!(
            "<c:numCache><c:formatCode>0%</c:formatCode><c:ptCount val=\"2\"/>",
            "<c:pt idx=\"0\" formatCode=\"0.0\"><c:v>1</c:v></c:pt><c:pt idx=\"1\"><c:v>2</c:v></c:pt>",
            "<c:extLst><c:ext/></c:extLst></c:numCache>"
        ));
        set_points(&mut cache, &texts(&[Some("5"), None, Some("7")])).unwrap();
        let want = el(concat!(
            "<c:numCache><c:formatCode>0%</c:formatCode><c:ptCount val=\"3\"/>",
            "<c:pt idx=\"0\" formatCode=\"0.0\"><c:v>5</c:v></c:pt><c:pt idx=\"2\"><c:v>7</c:v></c:pt>",
            "<c:extLst><c:ext/></c:extLst></c:numCache>"
        ));
        assert_eq!(cache.to_xml(), want.to_xml());
    }

    #[test]
    fn new_points_take_the_cache_prefix_and_a_cache_without_a_count_is_refused() {
        let mut plain = el("<strLit><ptCount val=\"0\"/></strLit>");
        set_points(&mut plain, &texts(&[Some("a & <b>")])).unwrap();
        let point = plain.child(Local("pt")).unwrap();
        assert_eq!(point.name, "pt");
        assert_eq!(point.child(Local("v")).unwrap().name, "v");
        let written = el(&plain.to_xml());
        assert_eq!(written, plain, "the text survives a round trip");
        assert!(set_points(&mut el("<c:strCache/>"), &texts(&[Some("a")])).is_none());
    }

    #[test]
    fn a_series_is_renamed_in_its_literal_or_its_cache() {
        let mut literal = el("<c:ser><c:tx><c:v>Old</c:v></c:tx></c:ser>");
        set_name(&mut literal, "New").unwrap();
        assert_eq!(literal.to_xml(), el("<c:ser><c:tx><c:v>New</c:v></c:tx></c:ser>").to_xml());

        let cached = |name: &str| {
            el(&format!(
                "<c:ser><c:tx><c:strRef><c:f>B1</c:f><c:strCache><c:ptCount val=\"1\"/><c:pt idx=\"0\"><c:v>{name}</c:v></c:pt></c:strCache></c:strRef></c:tx></c:ser>"
            ))
        };
        let mut referenced = cached("Old");
        set_name(&mut referenced, "New").unwrap();
        assert_eq!(referenced.to_xml(), cached("New").to_xml());

        assert!(set_name(&mut el("<c:ser/>"), "New").is_none());
        assert!(set_name(&mut el("<c:ser><c:tx><c:strRef/></c:tx></c:ser>"), "New").is_none());
    }
}
