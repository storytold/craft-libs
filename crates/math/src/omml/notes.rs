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
const FOOT_END: &str = "</w:footnoteReference>";
const END_END: &str = "</w:endnoteReference>";

/// Whether kept source has note references for [`map_notes`].
pub fn has_notes(omml: &str) -> bool {
    omml.contains(FOOT) || omml.contains(END)
}

/// The ids of the notes kept source refers to.
pub fn note_ids(omml: &str) -> impl Iterator<Item = &str> {
    let tags = [FOOT, END].into_iter().flat_map(|tag| omml.match_indices(tag));
    tags.filter_map(|(at, _)| attr(omml.get(at..)?.split('>').next()?, "w:id"))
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
        // Written with an end tag, a reference goes with it. (It has no content of its own.)
        let empty = tag.ends_with("/>");
        rest = if empty { after } else { after.split_once(if foot { FOOT_END } else { END_END }).map_or(after, |(_, rest)| rest) };
        let mark = attr(tag, "w:customMarkFollows").is_some_and(|v| !matches!(v.trim(), "0" | "false" | "off")).then(|| run_text(rest));
        if let Some(id) = attr(tag, "w:id")
            && let Some((new_foot, new_id)) = to(NoteCite { foot, id, mark })
        {
            let attrs = tag.get(if foot { FOOT } else { END }.len()..).unwrap_or_default().trim_end_matches(['/', '>']);
            out.push_str(if new_foot { FOOT } else { END });
            // A space in front, so that no other attribute's name ends the same way.
            out.push_str(format!(" {attrs}").replacen(&format!(" w:id=\"{id}\""), &format!(" w:id=\"{new_id}\""), 1).trim_start());
            out.push_str("/>");
        }
    }
    out.push_str(rest);
    out
}

fn attr<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    tag.split_once(&format!(" {name}=\""))?.1.split_once('"').map(|(value, _)| value)
}

/// What the text elements say from `xml` on, to the end of the run it starts in. (The space
/// between elements is no text.)
fn run_text(xml: &str) -> String {
    let run = xml.split_once("</m:r>").map_or(xml, |(run, _)| run);
    let is_text = |tag: &str| matches!(tag.split([' ', '/']).next(), Some("m:t" | "w:t"));
    let text: String =
        run.split('<').skip(1).filter_map(|piece| piece.split_once('>')).filter(|(tag, _)| is_text(tag)).map(|(_, text)| text).collect();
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
        assert_eq!(note_ids(RUN).collect::<Vec<_>>(), ["8", "4"]);
    }

    /// An empty element may be written with an end tag, which goes where its start tag goes.
    #[test]
    fn a_reference_with_an_end_tag_is_changed_whole() {
        let run = |tag: &str, id: u32| format!(r#"<m:r><w:{tag} w:id="{id}"></w:{tag}></m:r><m:r><m:t>x</m:t></m:r>"#);
        let kept = |tag: &str, id: u32| format!(r#"<m:r><w:{tag} w:id="{id}"/></m:r><m:r><m:t>x</m:t></m:r>"#);
        assert_eq!(map_notes(&run("footnoteReference", 8), &mut |_| Some((false, "3".into()))), kept("endnoteReference", 3));
        assert_eq!(map_notes(&run("endnoteReference", 8), &mut |_| Some((false, "3".into()))), kept("endnoteReference", 3));
        assert_eq!(map_notes(&run("footnoteReference", 8), &mut |_| None), "<m:r></m:r><m:r><m:t>x</m:t></m:r>");
    }

    /// The line breaks of an indented file are not part of the mark; the spaces in its text are.
    #[test]
    fn a_mark_is_read_from_the_text_elements_alone() {
        let run =
            "<m:r>\n  <w:footnoteReference w:id=\"8\" w:customMarkFollows=\"1\"/>\n  <m:t xml:space=\"preserve\">a </m:t>\n  <w:t>b</w:t>\n</m:r>\n";
        let mut mark = None;
        map_notes(run, &mut |n| {
            mark = n.mark;
            None
        });
        assert_eq!(mark.as_deref(), Some("a b"));
    }
}
