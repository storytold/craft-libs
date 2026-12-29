//! Custom character styles (ODF 1.3 §16.2 common `style:style` of family text): kept as document
//! character styles, the text in them keeping the style; written back as common text styles.

use crate::text::tests::{NS_T, package};
use crate::text::{export, import};
use craft_wordmodel::{Document, Rgb};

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

#[test]
fn the_text_background_of_a_style_is_written() {
    // Of a character style, of a paragraph style and of a built-in one, in a document that has no
    // ODT file's own styles to keep.
    use craft_wordmodel::props::{CharProps, ParaProps};
    use craft_wordmodel::styles::{Style, StyleKind};
    let [marked, tinted, heading] = [Rgb(0xFF, 0xEE, 0), Rgb(0xAB, 0xCD, 0xEF), Rgb(0x11, 0x22, 0x33)];
    let mut d = Document::new();
    let sheet = std::sync::Arc::make_mut(&mut d.styles);
    for (id, kind, color) in [("Marked", StyleKind::Character, marked), ("Tinted", StyleKind::Paragraph, tinted)] {
        let chr = CharProps { shading: Some(color), ..Default::default() };
        sheet.styles.push(Style { id: id.into(), name: id.into(), kind, chr, ..Default::default() });
    }
    sheet.styles.iter_mut().find(|s| s.id == "Heading1").unwrap().chr.shading = Some(heading);
    let para = |style: &str, chr: Option<&str>| {
        let mut p = craft_wordmodel::Paragraph::with_text("text", CharProps { style: chr.map(Into::into), ..Default::default() });
        p.props = ParaProps { style: Some(style.into()), ..Default::default() };
        std::sync::Arc::new(craft_wordmodel::Block::Para(p))
    };
    d.body = vec![para("Normal", Some("Marked")), para("Normal", None), para("Tinted", None), para("Heading1", None)];
    let saved = export(&d).unwrap();
    let back = import(&saved).unwrap();
    let paras = back.body.iter().filter_map(|b| b.as_para());
    let shown: Vec<_> = paras.map(|p| back.styles.resolve_char(p.props.style.as_deref(), p.props_of_char(0)).shading).collect();
    assert_eq!(shown, [Some(marked), None, Some(tinted), Some(heading)]);
    // In the styles, so that text typed in them later has it too.
    let s = crate::text::tests::entry(&saved, "styles.xml");
    for name in ["Marked", "Tinted", "Heading_20_1"] {
        let style = s.split(&format!(r#"style:name="{name}""#)).nth(1).and_then(|r| r.split("</style:style>").next()).unwrap_or("missing");
        let text = style.split("<style:text-properties").nth(1).unwrap_or("missing");
        assert!(text.contains("fo:background-color="), "{style}");
    }
}

/// Text or a style with no highlight, over a style with one, has the shading alone or no background.
#[test]
fn no_highlight_takes_away_the_highlight_of_a_style() {
    use craft_wordmodel::props::{CharProps, Highlight, ParaProps};
    use craft_wordmodel::styles::{Style, StyleKind};
    let shade = Rgb(0xAB, 0xCD, 0xEF);
    let none = CharProps { highlight: Some(Highlight::None), ..Default::default() };
    for (shading, shown) in [(None, "transparent"), (Some(shade), "#abcdef")] {
        let mut d = Document::new();
        let sheet = std::sync::Arc::make_mut(&mut d.styles);
        let marked = CharProps { highlight: Some(Highlight::Yellow), shading, ..Default::default() };
        for (id, kind) in [("Marked", StyleKind::Character), ("MarkedPara", StyleKind::Paragraph)] {
            sheet.styles.push(Style { id: id.into(), name: id.into(), kind, chr: marked.clone(), ..Default::default() });
            let (id, based_on) = (format!("{id}Off"), Some(id.to_string()));
            sheet.styles.push(Style { id: id.clone(), name: id, kind, based_on, chr: none.clone(), ..Default::default() });
        }
        let para = |style: &str, chr: CharProps| {
            let mut p = craft_wordmodel::Paragraph::with_text("text", chr);
            p.props = ParaProps { style: Some(style.into()), ..Default::default() };
            craft_wordmodel::para_block(p)
        };
        let styled = |id: &str, over: &CharProps| CharProps { style: Some(id.into()), ..over.clone() };
        let background = |xml: &str, style: &str| {
            let at = xml.split(&format!(r#"style:name="{style}""#)).nth(1).unwrap().split("</style:style>").next().unwrap().to_string();
            at.split("fo:background-color=\"").nth(1).unwrap_or("not stated").split('"').next().unwrap().to_string()
        };
        // The text's own: over a character style's highlight, and over a paragraph style's.
        for p in [para("Normal", styled("Marked", &none)), para("MarkedPara", none.clone())] {
            d.body = vec![p];
            assert_eq!(background(&crate::text::tests::content_of(&export(&d).unwrap()), "T1"), shown);
        }
        d.body = vec![para("Normal", styled("MarkedOff", &CharProps::default())), para("MarkedParaOff", CharProps::default())];
        let styles = crate::text::tests::entry(&export(&d).unwrap(), "styles.xml");
        assert_eq!([background(&styles, "MarkedOff"), background(&styles, "MarkedParaOff")], [shown, shown]);
    }
}
