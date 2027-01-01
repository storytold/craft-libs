//! Colours a slide or a layout has instead of its theme's.

use super::common;

use common::{deck, export, import, rewrite};

const SLIDE: &str = "ppt/slides/slide1.xml";
const LAYOUT: &str = "ppt/slideLayouts/slideLayout1.xml";

/// A two-slide deck with each `(part, from, to)` replaced once.
fn changed(edits: &[(&str, &str, &str)]) -> Vec<u8> {
    let mut p = deck();
    common::add_slide(&mut p);
    rewrite(
        &export(&p),
        |name, data| {
            let mut s = String::from_utf8_lossy(data).into_owned();
            for (_, from, to) in edits.iter().filter(|(part, ..)| *part == name) {
                assert!(s.contains(from), "no {from} in {name}: {s}");
                s = s.replacen(from, to, 1);
            }
            Some(s.into_bytes())
        },
        &[],
    )
}

/// Colours a slide or a layout has instead of its theme's.
#[test]
fn a_slide_keeps_its_own_theme_colours() {
    let map = r#"<p:clrMapOvr><a:overrideClrMapping bg1="lt1" tx1="dk1" bg2="lt2" tx2="dk2" accent1="accent1" accent2="accent2" accent3="accent3" accent4="accent4" accent5="accent5" accent6="accent6" hlink="hlink" folHlink="folHlink"/></p:clrMapOvr>"#;
    let from = "<p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr>";
    let rel = |n: u32| {
        format!(
            r#"<Relationship Id="rId80" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/themeOverride" Target="../theme/themeOverride{n}.xml"/></Relationships>"#
        )
    };
    let colours = |accent: &str| {
        format!(
            r#"<a:themeOverride xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><a:clrScheme name="Own"><a:accent1><a:srgbClr val="{accent}"/></a:accent1><a:accent2><a:srgbClr val="FFFFFF"><a:shade val="0"/></a:srgbClr></a:accent2><a:accent3><a:srgbClr val="123456"><a:alpha val="50196"/></a:srgbClr></a:accent3></a:clrScheme></a:themeOverride>"#
        )
    };
    let pptx = changed(&[
        (SLIDE, from, map),
        (LAYOUT, from, map),
        ("ppt/slides/_rels/slide1.xml.rels", "</Relationships>", &rel(1)),
        ("ppt/slideLayouts/_rels/slideLayout1.xml.rels", "</Relationships>", &rel(2)),
    ]);
    let (one, two) = (colours("123456"), colours("654321"));
    let pptx = rewrite(&pptx, |_, data| Some(data.to_vec()), &[("ppt/theme/themeOverride1.xml", &one), ("ppt/theme/themeOverride2.xml", &two)]);
    for p in [import(&pptx), import(&export(&import(&pptx)))] {
        let accent = |c: &Option<craft_drawingml::color::ColorScheme>| c.as_ref().map(|c| c.get(craft_drawingml::color::SchemeSlot::Accent1).hex());
        assert_eq!(accent(&p.slides[0].theme_colors).as_deref(), Some("123456"));
        assert_eq!(accent(&p.masters[0].layouts[0].theme_colors).as_deref(), Some("654321"));
        assert_eq!(p.slides[1].theme_colors, None);
        // A colour changed by others is the colour that gives.
        let own = p.slides[0].theme_colors.as_ref().unwrap();
        let slot = |s| own.get(s);
        assert_eq!(slot(craft_drawingml::color::SchemeSlot::Accent2).hex(), "000000");
        assert_eq!(slot(craft_drawingml::color::SchemeSlot::Accent3).a, 128);
    }
}

/// Any number of slides can point at one part: what they copy from it has a limit.
#[test]
fn the_colours_of_all_the_slides_have_one_limit() {
    let mut p = deck();
    for _ in 0..299 {
        common::add_slide(&mut p);
    }
    let over = format!(
        r#"<a:themeOverride xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><a:clrScheme name="{}"/></a:themeOverride>"#,
        "x".repeat(250 << 10)
    );
    let rel = r#"<Relationship Id="rId80" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/themeOverride" Target="../theme/themeOverride1.xml"/></Relationships>"#;
    let pptx = rewrite(
        &export(&p),
        |name, data| {
            let slide = name.starts_with("ppt/slides/_rels/");
            Some(if slide { String::from_utf8_lossy(data).replace("</Relationships>", rel).into_bytes() } else { data.to_vec() })
        },
        &[("ppt/theme/themeOverride1.xml", &over)],
    );
    let p = import(&pptx);
    let own = p.slides.iter().filter(|s| s.theme_colors.is_some()).count();
    assert_eq!(p.slides.len(), 300);
    assert!((200..300).contains(&own), "{own}");
}
