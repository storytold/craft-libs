//! New data in the caches of a chart part that is kept as XML: only series names and points change,
//! so number formats, text properties and extensions stay. Which charts may be patched, and what
//! happens to an embedded workbook that still holds the old data, is the caller's decision.
//!
//! The functions edit a [`craft_xml::El`] tree in place. After a `None` the tree is unchanged.
//! A cache takes at most 100,000 slots, as many as the chart reader reads back.
//! The reader's budget for a whole chart (1,000,000 slots) is not checked here: that is the caller's.

use std::collections::HashMap;

use craft_xml::{El, Local, Node, value};

use super::read::MAX_CACHE_POINTS;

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
/// own attributes (a `formatCode`), and the cache its format and extensions. `None`, with the cache
/// unchanged, when it has no `ptCount` or when `values` (gaps included) are more than the 100,000
/// slots the chart reader reads back.
pub fn set_points(cache: &mut El, values: &[Option<String>]) -> Option<()> {
    // Both checks before the first change, so a refused update leaves the cache as it was.
    if values.len() > MAX_CACHE_POINTS {
        return None;
    }
    cache.child(Local("ptCount"))?;
    let prefix = cache.prefix().to_string();
    // By index: searching the old points for each new one is quadratic. The index is a number, read
    // as the chart reader does: `00` is the point `0`, no readable index is 0, and the last of two wins.
    // The reader stops after `MAX_CACHE_POINTS` points, so a later duplicate must not win here.
    let mut old: HashMap<usize, El> = HashMap::new();
    for pt in cache.children(Local("pt")).take(MAX_CACHE_POINTS) {
        let idx = pt.attr_local("idx").and_then(value::to_u32_lossy).unwrap_or(0);
        old.insert(idx as usize, pt.clone());
    }
    cache.children.retain(|n| !matches!(n, Node::El(e) if e.local() == "pt"));
    cache.child_mut(Local("ptCount"))?.set_attr("val", values.len());
    let at = cache.children.iter().position(|n| matches!(n, Node::El(e) if e.local() == "extLst")).unwrap_or(cache.children.len());
    let points: Vec<Node> = values
        .iter()
        .enumerate()
        .filter_map(|(i, value)| {
            let value = value.as_ref()?;
            let mut pt = old.remove(&i).unwrap_or_else(|| El::new(prefixed(&prefix, "pt")));
            pt.set_attr("idx", i);
            // The point's prefix, not the cache's: a kept point may bind the cache's to another namespace.
            pt.children = vec![Node::El(El::new(prefixed(pt.prefix(), "v")).with_text(value.clone()))];
            Some(Node::El(pt))
        })
        .collect();
    cache.children.splice(at..at, points);
    Some(())
}

fn prefixed(prefix: &str, local: &str) -> String {
    match prefix {
        "" => local.to_string(),
        p => format!("{p}:{local}"),
    }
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
    fn a_refused_cache_is_left_unchanged() {
        let uncounted = el("<c:numCache><c:pt idx=\"0\"><c:v>1</c:v></c:pt></c:numCache>");
        let mut cache = uncounted.clone();
        assert!(set_points(&mut cache, &texts(&[Some("5")])).is_none());
        assert_eq!(cache.to_xml(), uncounted.to_xml());

        let counted = el("<c:numCache><c:ptCount val=\"1\"/><c:pt idx=\"0\"><c:v>1</c:v></c:pt></c:numCache>");
        let over = MAX_CACHE_POINTS + 1;
        let value = || Some("5".to_string());
        let mut trailing_gap = vec![value(); over];
        trailing_gap[over - 1] = None;
        let mut only_last = vec![None; over];
        only_last[over - 1] = value();
        for values in [vec![value(); over], trailing_gap, only_last, vec![None; over]] {
            let mut cache = counted.clone();
            assert!(set_points(&mut cache, &values).is_none());
            assert_eq!(cache.to_xml(), counted.to_xml());
        }
    }

    #[test]
    fn a_cache_at_the_limit_is_read_back_in_full() {
        let full: Vec<_> = (0..MAX_CACHE_POINTS).map(|i| Some(i.to_string())).collect();
        let mut gaps = full.clone();
        gaps.iter_mut().step_by(3).for_each(|v| *v = None);
        gaps[MAX_CACHE_POINTS - 1] = None;
        for values in [full, gaps, vec![None; MAX_CACHE_POINTS]] {
            let mut cache = el("<c:numCache><c:ptCount val=\"0\"/></c:numCache>");
            set_points(&mut cache, &values).unwrap();
            let chart = crate::chart::read::read_chart_xml(
                format!(
                    "<c:chartSpace xmlns:c=\"http://schemas.openxmlformats.org/drawingml/2006/chart\"><c:chart><c:plotArea><c:barChart><c:ser><c:val><c:numRef>{}</c:numRef></c:val></c:ser></c:barChart></c:plotArea></c:chart></c:chartSpace>",
                    cache.to_xml()
                )
                .as_bytes(),
            )
            .unwrap();
            assert!(!chart.verbatim, "the reader cut nothing");
            let want: Vec<_> = values.iter().map(|v| v.as_ref().and_then(|v| v.parse::<f64>().ok())).collect();
            assert!(chart.series[0].values == want);
        }
    }

    #[test]
    fn a_point_is_kept_however_its_index_is_written() {
        let mut cache = el(concat!(
            "<c:numCache><c:ptCount val=\"2\"/><c:pt idx=\"00\" formatCode=\"0.0\"><c:v>1</c:v></c:pt>",
            "<c:pt idx=\"+1\" formatCode=\"0%\"><c:v>2</c:v></c:pt></c:numCache>"
        ));
        set_points(&mut cache, &texts(&[Some("5"), Some("6")])).unwrap();
        let formats: Vec<_> = cache.children(Local("pt")).map(|pt| pt.attr("formatCode")).collect();
        assert_eq!(formats, [Some("0.0"), Some("0%")]);
    }

    #[test]
    fn a_kept_point_keeps_its_value_in_its_own_namespace() {
        let mut cache = el(concat!(
            "<c:numCache xmlns:c=\"urn:chart\" xmlns:d=\"urn:chart\"><c:ptCount val=\"1\"/>",
            "<d:pt xmlns:c=\"urn:other\" idx=\"0\"><d:v>1</d:v></d:pt></c:numCache>"
        ));
        set_points(&mut cache, &texts(&[Some("5"), Some("6")])).unwrap();
        let points: Vec<_> = cache.children(Local("pt")).map(|pt| (pt.name.as_str(), pt.child(Local("v")).unwrap().name.as_str())).collect();
        assert_eq!(points, [("d:pt", "d:v"), ("c:pt", "c:v")]);
    }

    #[test]
    fn a_point_without_a_readable_index_is_point_zero() {
        for idx in ["", " idx=\"x\""] {
            let mut cache = el(&format!("<c:numCache><c:ptCount val=\"1\"/><c:pt{idx} formatCode=\"0.0\"><c:v>1</c:v></c:pt></c:numCache>"));
            set_points(&mut cache, &texts(&[Some("5")])).unwrap();
            let point = cache.child(Local("pt")).unwrap();
            assert_eq!((point.attr("idx"), point.attr("formatCode")), (Some("0"), Some("0.0")), "{idx}");
        }
    }

    #[test]
    fn of_two_points_with_one_index_the_last_is_kept() {
        let mut cache = el(concat!(
            "<c:numCache><c:ptCount val=\"1\"/><c:pt idx=\"0\" formatCode=\"0%\"><c:v>1</c:v></c:pt>",
            "<c:pt idx=\"00\" formatCode=\"0.0\"><c:v>2</c:v></c:pt></c:numCache>"
        ));
        set_points(&mut cache, &texts(&[Some("5")])).unwrap();
        let formats: Vec<_> = cache.children(Local("pt")).map(|pt| pt.attr("formatCode")).collect();
        assert_eq!(formats, [Some("0.0")]);
    }

    #[test]
    fn a_duplicate_past_the_reader_limit_does_not_win() {
        let mut xml = String::from("<c:numCache><c:ptCount val=\"1\"/><c:pt idx=\"0\" formatCode=\"0.0\"/>");
        for idx in 1..MAX_CACHE_POINTS {
            xml.push_str(&format!("<c:pt idx=\"{idx}\"/>"));
        }
        xml.push_str("<c:pt idx=\"0\" formatCode=\"0%\"/></c:numCache>");
        let mut cache = el(&xml);
        set_points(&mut cache, &texts(&[Some("5")])).unwrap();
        let formats: Vec<_> = cache.children(Local("pt")).map(|pt| pt.attr("formatCode")).collect();
        assert_eq!(formats, [Some("0.0")]);
    }

    #[test]
    fn a_kept_point_in_the_default_namespace_gets_an_unprefixed_value() {
        let mut cache =
            el(concat!("<c:numCache xmlns:c=\"urn:c\"><c:ptCount val=\"1\"/>", "<pt xmlns=\"urn:c\" idx=\"0\"><v>1</v></pt></c:numCache>"));
        set_points(&mut cache, &texts(&[Some("5")])).unwrap();
        let point = cache.child(Local("pt")).unwrap();
        assert_eq!((point.name.as_str(), point.child(Local("v")).unwrap().name.as_str()), ("pt", "v"));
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
