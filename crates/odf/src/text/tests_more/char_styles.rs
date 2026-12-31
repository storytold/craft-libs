//! Custom character styles (ODF 1.3 §16.2 common `style:style` of family text): kept as document
//! character styles, the text in them keeping the style; written back as common text styles.

use crate::text::tests::{NS_T, package};
use crate::text::{export, import};
use craft_wordmodel::Document;

fn open() -> Document {
    let styles = format!(
        r##"<office:document-styles {NS_T}><office:styles><style:style style:name="Emphasis" style:family="text"><style:text-properties fo:font-style="italic"/></style:style><style:style style:name="Loud" style:display-name="Loud words" style:family="text" style:parent-style-name="Emphasis"><style:text-properties fo:font-weight="bold" fo:color="#aa0000"/></style:style></office:styles></office:document-styles>"##
    );
    let content = format!(
        r#"<office:document-content {NS_T}><office:automatic-styles><style:style style:name="T1" style:family="text" style:parent-style-name="Loud"><style:text-properties fo:font-size="18pt"/></style:style></office:automatic-styles><office:body><office:text><text:p>a <text:span text:style-name="Emphasis">em</text:span> b <text:span text:style-name="Loud">loud</text:span> c <text:span text:style-name="T1">big</text:span></text:p></office:text></office:body></office:document-content>"#
    );
    import(&package(&content, Some(&styles))).unwrap()
}

/// Each run of the first paragraph: (its text, its character style's name, resolved bold, italic, size).
fn runs(d: &Document) -> Vec<(String, Option<String>, bool, bool, f32)> {
    let p = d.body[0].as_para().unwrap();
    p.run_ranges()
        .map(|(r, props)| {
            let c = d.styles.resolve_char(p.props.style.as_deref(), props);
            let name = props.style.as_ref().and_then(|id| d.styles.get(id)).map(|s| s.name.clone());
            (p.text.get(r).unwrap_or("").to_string(), name, c.bold, c.italic, c.size)
        })
        .filter(|r| r.0.trim().len() > 1)
        .collect()
}

#[test]
fn text_keeps_its_character_style() {
    let d = open();
    let r = runs(&d);
    assert_eq!(
        r.iter().map(|x| (x.0.as_str(), x.1.as_deref())).collect::<Vec<_>>(),
        [("em", Some("Emphasis")), ("loud", Some("Loud words")), ("big", Some("Loud words"))]
    );
    // As shown: its style's formatting, and the parent's.
    assert!(r[0].3 && !r[0].2);
    assert!(r[1].2 && r[1].3);
    assert!(r[2].2 && r[2].3 && r[2].4 == 18.0, "{:?}", r[2]);
    // The style's own formatting stays in it.
    let p = d.body[0].as_para().unwrap();
    let loud = p.run_ranges().find(|(r, _)| p.text.get(r.clone()) == Some("loud")).map(|(_, c)| c.clone()).unwrap();
    assert!(loud.bold.is_none() && loud.italic.is_none() && loud.color.is_none(), "{loud:?}");
}

#[test]
fn character_styles_round_trip() {
    let d = open();
    let back = import(&export(&d).unwrap()).unwrap();
    assert_eq!(runs(&back), runs(&d));
}

#[test]
fn what_a_character_style_turns_off_stays_off() {
    // "Plain" is based on the bold, italic "Loud" and turns both off.
    let styles = format!(
        r#"<office:document-styles {NS_T}><office:styles><style:style style:name="Loud" style:family="text"><style:text-properties fo:font-weight="bold" fo:font-style="italic"/></style:style><style:style style:name="Plain" style:family="text" style:parent-style-name="Loud"><style:text-properties fo:font-weight="normal" fo:font-style="normal"/></style:style></office:styles></office:document-styles>"#
    );
    let content = format!(
        r#"<office:document-content {NS_T}><office:body><office:text><text:p><text:span text:style-name="Loud">a</text:span><text:span text:style-name="Plain">b</text:span></text:p></office:text></office:body></office:document-content>"#
    );
    let d = import(&package(&content, Some(&styles))).unwrap();
    let p = d.body[0].as_para().unwrap();
    let shown: Vec<(bool, bool)> =
        p.runs.iter().map(|r| d.styles.resolve_char(p.props.style.as_deref(), &r.props)).map(|c| (c.bold, c.italic)).collect();
    assert_eq!(shown, [(true, true), (false, false)]);
    let s = crate::text::tests::entry(&export(&d).unwrap(), "styles.xml");
    let plain = s.split(r#"style:name="Plain""#).nth(1).and_then(|r| r.split("</style:style>").next()).unwrap_or("missing");
    assert!(plain.contains(r#"fo:font-weight="normal""#) && plain.contains(r#"fo:font-style="normal""#), "{plain}");
}

#[test]
fn a_character_style_based_on_a_missing_one_keeps_its_own_look() {
    // "Orphan" names a parent the file doesn't define; "Tilted" comes after it.
    let styles = format!(
        r#"<office:document-styles {NS_T}><office:styles><style:style style:name="Orphan" style:family="text" style:parent-style-name="Nowhere"><style:text-properties fo:font-weight="bold"/></style:style><style:style style:name="Tilted" style:family="text"><style:text-properties fo:font-style="italic"/></style:style></office:styles></office:document-styles>"#
    );
    let content = format!(
        r#"<office:document-content {NS_T}><office:body><office:text><text:p><text:span text:style-name="Orphan">aa</text:span> <text:span text:style-name="Tilted">bb</text:span></text:p></office:text></office:body></office:document-content>"#
    );
    let d = import(&package(&content, Some(&styles))).unwrap();
    let r = runs(&d);
    assert_eq!(
        r.iter().map(|x| (x.0.as_str(), x.1.as_deref(), x.2, x.3)).collect::<Vec<_>>(),
        [("aa", Some("Orphan"), true, false), ("bb", Some("Tilted"), false, true)]
    );
    assert!(d.styles.get("Nowhere").is_none(), "no style for the missing parent");
}

/// Character styles `{prefix}0` … `{prefix}{n-1}`, each based on the next (the last on
/// `{prefix}0` when `looped`, else on none), where style `i` has the text properties `own(i)`.
fn chain_of(prefix: &str, n: usize, looped: bool, own: impl Fn(usize) -> &'static str) -> String {
    (0..n)
        .map(|i| {
            let parent = match i + 1 == n {
                true if looped => format!(r#" style:parent-style-name="{prefix}0""#),
                true => String::new(),
                false => format!(r#" style:parent-style-name="{prefix}{}""#, i + 1),
            };
            format!(r#"<style:style style:name="{prefix}{i}" style:family="text"{parent}><style:text-properties {}/></style:style>"#, own(i))
        })
        .collect()
}

/// A document with the common styles `defs` and one paragraph, in paragraph style `para` if
/// given, with a span "xx" in each of the character styles `named`.
fn open_in(defs: &str, para: Option<&str>, named: &[&str]) -> Document {
    let styles = format!(r#"<office:document-styles {NS_T}><office:styles>{defs}</office:styles></office:document-styles>"#);
    let spans: String = named.iter().map(|n| format!(r#"<text:span text:style-name="{n}">xx</text:span> "#)).collect();
    let para = para.map(|p| format!(r#" text:style-name="{p}""#)).unwrap_or_default();
    let content = format!(
        r#"<office:document-content {NS_T}><office:body><office:text><text:p{para}>{spans}</text:p></office:text></office:body></office:document-content>"#
    );
    import(&package(&content, Some(&styles))).unwrap()
}

#[test]
fn a_character_style_keeps_what_its_seventeenth_style_states() {
    // #13339: the chain ended at 16 styles, so the text opened without the bold of the last.
    let defs = chain_of("C", 17, false, |i| if i == 16 { r#"fo:font-weight="bold""# } else { "" });
    let d = open_in(&defs, None, &["C0"]);
    let r = runs(&d);
    assert_eq!(r.iter().map(|x| (x.1.as_deref(), x.2)).collect::<Vec<_>>(), [(Some("C0"), true)]);
    // Each style is still a style of the document, based on the next: the bold is the last's.
    let p = d.body[0].as_para().unwrap();
    let id = p.runs.iter().find_map(|r| r.props.style.clone()).expect("its style");
    let c0 = d.styles.get(&id).expect("the style");
    assert!(c0.chr.bold.is_none() && c0.based_on.is_some(), "{c0:?}");
    assert!(p.runs.iter().all(|r| r.props.bold.is_none()), "{:?}", p.runs);
}

#[test]
fn a_character_style_chain_longer_than_the_document_follows_looks_the_same() {
    // The farthest style is bold and 18 pt; one in the middle is italic and 24 pt, and one
    // nearer turns the bold off.
    let defs = chain_of("C", 100, false, |i| match i {
        99 => r#"fo:font-weight="bold" fo:font-size="18pt""#,
        40 => r#"fo:font-style="italic" fo:font-size="24pt""#,
        20 => r#"fo:font-weight="normal""#,
        _ => "",
    });
    // Whichever span comes first: the styles are found from the one a span names.
    for named in [["C0", "C20", "C21", "C39", "C41", "C70", "C99"], ["C99", "C70", "C41", "C39", "C21", "C20", "C0"]] {
        let d = open_in(&defs, None, &named);
        // And written and read again, with the file's definitions and from the model alone.
        let (kept, model) = (import(&export(&d).unwrap()).unwrap(), import(&crate::text::tests::export_model(&d).unwrap()).unwrap());
        for (d, what) in [(&d, "read"), (&kept, "written and read"), (&model, "written from the model and read")] {
            let r = runs(d);
            assert_eq!(r.len(), named.len(), "{what}");
            for (name, (_, style, bold, italic, size)) in named.iter().zip(r) {
                let at: usize = name[1..].parse().unwrap();
                assert_eq!(style.as_deref(), Some(*name), "{what}");
                assert_eq!((bold, italic, size), (at > 20, at <= 40, if at <= 40 { 24.0 } else { 18.0 }), "{name}, {what}");
            }
        }
    }
}

#[test]
fn thousands_of_character_styles_in_a_chain_or_a_loop_are_read() {
    // A chain of 3,000 styles, and 3,000 more in a loop, with a span in every third.
    let n = 3000;
    let mut defs = chain_of("C", n, false, |i| if i == 2999 { r#"fo:font-weight="bold""# } else { "" });
    defs.push_str(&chain_of("L", n, true, |i| if i == 2999 { r#"fo:font-style="italic""# } else { "" }));
    let names: Vec<String> = (0..n).step_by(3).flat_map(|i| [format!("C{i}"), format!("L{i}")]).collect();
    let d = open_in(&defs, None, &names.iter().map(String::as_str).collect::<Vec<_>>());
    let r = runs(&d);
    assert_eq!(r.len(), names.len());
    for (name, (_, style, bold, ..)) in names.iter().zip(&r) {
        assert_eq!(style.as_deref(), Some(name.as_str()));
        // Every style of the chain shows what its last states; a loop has no last.
        assert_eq!(*bold, name.starts_with('C'), "{name}");
    }
    // The document follows each chain to its end.
    let p = d.body[0].as_para().unwrap();
    for id in p.runs.iter().filter_map(|r| r.props.style.as_deref()).filter(|id| id.starts_with('C')) {
        assert!(d.styles.chain(id).first().is_some_and(|root| root.based_on.is_none()), "{id}: its chain is cut short");
    }
}

/// The paragraph's automatic style turns bold and italic off; a span's character style is
/// bold by its seventeenth style, and another's italic by its hundredth and in small capitals by
/// a style of a loop.
#[test]
fn a_far_style_of_a_spans_wins_over_its_paragraph_turning_off() {
    let mut defs = chain_of("C", 17, false, |i| if i == 16 { r#"fo:font-weight="bold""# } else { "" });
    defs.push_str(&chain_of("D", 100, false, |i| if i == 99 { r#"fo:font-style="italic""# } else { "" }));
    defs.push_str(&chain_of("L", 40, true, |i| if i == 39 { r#"fo:font-variant="small-caps""# } else { "" }));
    defs.push_str(r#"<style:style style:name="Standard" style:family="paragraph"/>"#);
    let styles = format!(r#"<office:document-styles {NS_T}><office:styles>{defs}</office:styles></office:document-styles>"#);
    let content = format!(
        r#"<office:document-content {NS_T}><office:automatic-styles><style:style style:name="P1" style:family="paragraph" style:parent-style-name="Standard"><style:text-properties fo:font-weight="normal" fo:font-style="normal" fo:font-variant="normal"/></style:style></office:automatic-styles><office:body><office:text><text:p text:style-name="P1">plain <text:span text:style-name="C0">cc</text:span> <text:span text:style-name="D0">dd</text:span> <text:span text:style-name="L1">ll</text:span></text:p></office:text></office:body></office:document-content>"#
    );
    let d = import(&package(&content, Some(&styles))).unwrap();
    let p = d.body[0].as_para().unwrap();
    let shown: Vec<_> = p
        .run_ranges()
        .map(|(r, props)| (p.text.get(r).unwrap_or(""), d.styles.resolve_char(p.props.style.as_deref(), props)))
        .filter(|(t, _)| t.trim().len() > 1)
        .map(|(t, c)| (t.trim(), c.bold, c.italic, c.small_caps))
        .collect();
    assert_eq!(shown, [("plain", false, false, false), ("cc", true, false, false), ("dd", false, true, false), ("ll", false, false, true)]);
}
