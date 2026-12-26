//! Footnote and endnote references inside an equation's kept source: a run of an equation may
//! hold one (ECMA-376 §22.1.2.87: an `m:r` takes the run content of WordprocessingML). The
//! equation tree has no place for them, and the source is written back unchanged, so whoever
//! gives notes new ids or kinds changes the source with [`map_notes`].

/// A note reference in kept source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoteCite<'a> {
    /// A footnote's, not an endnote's.
    pub foot: bool,
    pub id: &'a str,
    /// The text of its own mark (`w:customMarkFollows`), when it isn't numbered.
    pub mark: Option<String>,
}

const FOOT: &str = "<w:footnoteReference ";
const END: &str = "<w:endnoteReference ";

/// Whether kept source has note references for [`map_notes`].
pub fn has_notes(omml: &str) -> bool {
    omml.contains(FOOT) || omml.contains(END)
}

/// `omml` with each note reference naming the note `to` gives for it (whether it is a footnote,
/// its id). A reference `to` has no answer for is left out.
pub fn map_notes(omml: &str, to: &mut dyn FnMut(NoteCite) -> Option<(bool, String)>) -> String {
    let mut out = String::with_capacity(omml.len());
    let mut rest = omml;
    while let Some((at, foot)) = [(FOOT, true), (END, false)].into_iter().filter_map(|(tag, foot)| Some((rest.find(tag)?, foot))).min() {
        let (before, tail) = rest.split_at(at);
        let Some(end) = tail.find('>') else { break };
        let (tag, after) = tail.split_at(end + 1);
        out.push_str(before);
        rest = after;
        let mark = attr(tag, "w:customMarkFollows").is_some_and(|v| !matches!(v.trim(), "0" | "false" | "off")).then(|| run_text(after));
        if let Some(id) = attr(tag, "w:id")
            && let Some((new_foot, new_id)) = to(NoteCite { foot, id, mark })
        {
            let attrs = tag.get(if foot { FOOT } else { END }.len()..).unwrap_or_default();
            out.push_str(if new_foot { FOOT } else { END });
            // A space in front, so that no other attribute's name ends the same way.
            out.push_str(format!(" {attrs}").replacen(&format!(" w:id=\"{id}\""), &format!(" w:id=\"{new_id}\""), 1).trim_start());
        }
    }
    out.push_str(rest);
    out
}

fn attr<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    tag.split_once(&format!(" {name}=\""))?.1.split_once('"').map(|(value, _)| value)
}

/// The text up to the end of the run `xml` starts in.
fn run_text(xml: &str) -> String {
    let run = xml.split_once("</m:r>").map_or(xml, |(run, _)| run);
    let text: String = run.split('<').skip(1).filter_map(|piece| piece.split_once('>')).map(|(_, text)| text).collect();
    craft_xml::unescape(&text)
}

#[cfg(test)]
mod tests {
    use super::*;

    const RUN: &str = r#"<m:oMath><m:r><w:footnoteReference w:id="8"/></m:r><m:r><w:endnoteReference w:customMarkFollows="1" w:id="4"/><m:t>&lt;a</m:t></m:r></m:oMath>"#;

    #[test]
    fn references_take_the_note_they_are_given() {
        let mut seen = Vec::new();
        let got = map_notes(RUN, &mut |n| {
            seen.push((n.foot, n.id.to_string(), n.mark.clone()));
            Some((!n.foot, format!("{}0", n.id)))
        });
        assert_eq!(seen, [(true, "8".to_string(), None), (false, "4".to_string(), Some("<a".to_string()))]);
        assert_eq!(
            got,
            r#"<m:oMath><m:r><w:endnoteReference w:id="80"/></m:r><m:r><w:footnoteReference w:customMarkFollows="1" w:id="40"/><m:t>&lt;a</m:t></m:r></m:oMath>"#
        );
        assert!(!has_notes(&map_notes(RUN, &mut |_| None)));
    }
}
