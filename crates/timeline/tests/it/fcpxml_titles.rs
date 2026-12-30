//! FCPXML `<title>` elements: hand-written documents after the public FCPXML element reference.

use super::support;

use craft_timeline::fcpxml::{TITLE, TITLE_ITEM};
use craft_timeline::interchange::{ItemKind, ParamValue, Sequence, TrackItem, Vec2};
use craft_timeline::{Format, FrameRate, Imported, Report, Tick};
use craft_ui::testing::trial;
#[allow(clippy::wildcard_imports, reason = "tests use most of the module under test and its helpers")]
use support::*;

const RATE: FrameRate = FrameRate::FPS_25;

/// Imports a 1920×1080, 25 fps sequence whose primary storyline is `spine`.
fn import_spine(spine: &str) -> (Imported, Report) {
    let doc = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE fcpxml>
<fcpxml version="1.10">
  <resources>
    <format id="r1" frameDuration="1/25s" width="1920" height="1080"/>
    <asset id="r2" name="Pier" start="0s" duration="60s" hasVideo="1" format="r1"><media-rep kind="original-media" src="file:///Media/pier.mov"/></asset>
    <effect id="r3" name="Basic Title" uid="example.title"/>
  </resources>
  <library><event name="E"><project name="P"><sequence format="r1" tcStart="0s"><spine>{spine}</spine></sequence></project></event></library>
</fcpxml>"#
    );
    import(doc.as_bytes(), Format::Fcpxml, None).unwrap()
}

fn sequence(imported: &Imported) -> &Sequence {
    imported.project.sequence(only_seq(imported)).unwrap()
}

/// The parameter `id` of the title effect of `clip`.
fn value(clip: &TrackItem, id: &str) -> Option<ParamValue> {
    clip.effect(TITLE).expect("a title effect").param(id).map(|p| p.value.clone())
}

fn text(s: &str) -> Option<ParamValue> {
    Some(ParamValue::Text(s.into()))
}

/// Imports one two-second title holding `inner`, which must give a clip.
fn title(inner: &str) -> (TrackItem, Report) {
    let (imported, report) = import_spine(&format!(r#"<title ref="r3" name="T" offset="0s" duration="2s">{inner}</title>"#));
    let clip = sequence(&imported).video_tracks[0].items.first().cloned();
    (clip.unwrap_or_else(|| panic!("no title clip: {report}")), report)
}

/// One styled title: `def` are the attributes of its style definition, `run` those of its run.
fn styled(def: &str, run: &str) -> (TrackItem, Report) {
    title(&format!(r#"<text><text-style ref="ts1" {run}>Hi</text-style></text><text-style-def id="ts1"><text-style {def}/></text-style-def>"#))
}

#[trial]
fn connected_and_storyline_titles_become_title_clips() {
    let (imported, report) = import_spine(
        r#"<asset-clip ref="r2" name="Pier" offset="0s" start="10s" duration="4s">
             <title ref="r3" lane="1" name="Lower Third" offset="11s" start="3600s" duration="2s" enabled="0">
               <text><text-style ref="ts1">Harbour</text-style></text>
               <text-style-def id="ts1"><text-style font="Futura" fontSize="54" fontColor="1 0.5 0 1" alignment="left"/></text-style-def>
               <marker start="3601s" duration="1/25s" value="here"/>
             </title>
           </asset-clip>
           <title ref="r3" name="End Card" offset="4s" start="3600s" duration="3s">
             <param name="Position" key="1/2/3" value="100 -200"/>
             <text><text-style>The End</text-style></text>
             <adjust-blend amount="0.5"/>
           </title>
           <asset-clip ref="r2" name="After" offset="7s" start="0s" duration="1s"/>"#,
    );
    let s = sequence(&imported);
    let at = |secs: i64| RATE.tick_of(secs * 25);

    let lower = &s.video_tracks[1].items[0];
    assert_eq!((lower.name.as_str(), lower.start, lower.duration, lower.enabled), ("Lower Third", at(1), at(2), false));
    assert_eq!(value(lower, "text"), text("Harbour"));
    assert_eq!(value(lower, "font"), text("Futura"));
    assert_eq!(value(lower, "color"), Some(ParamValue::Color([1.0, 0.5, 0.0, 1.0])));
    assert_eq!(value(lower, "alignment"), text("left"));
    assert_eq!(value(lower, "position"), Some(ParamValue::Vec2(Vec2::new(960.0, 540.0))), "centred without a Position");
    assert_eq!(lower.markers.iter().map(|m| m.start).collect::<Vec<_>>(), [at(1)]);

    let names: Vec<_> = s.video_tracks[0].items.iter().map(|i| (i.name.as_str(), i.start)).collect();
    assert_eq!(names, [("Pier", Tick::ZERO), ("End Card", at(4)), ("After", at(7))]);
    let end = &s.video_tracks[0].items[1];
    assert_eq!(value(end, "position"), Some(ParamValue::Vec2(Vec2::new(1060.0, 740.0))), "y points up in FCPXML");
    assert_eq!(end.effect("opacity").unwrap().param("opacity").unwrap().value, ParamValue::Float(50.0));

    assert_eq!(lower.item, end.item, "titles of one frame size and rate share an item");
    let item = &imported.project.item(end.item).unwrap().kind;
    assert!(matches!(item, ItemKind::Uncarried { what, width: 1920, height: 1080, rate: RATE, .. } if what == TITLE_ITEM), "{item:?}");
    assert!(report.mentions("animation were not") && !report.has_warnings(), "{report}");
}

#[trial]
fn title_text_comes_from_every_run_and_text_element() {
    let cases = [
        (r"<text><text-style>The </text-style><text-style>End</text-style></text>", "The End"),
        ("<text>\n    <text-style>A</text-style>\n    <text-style>B</text-style>\n  </text>", "AB"),
        (r"<text><text-style>A</text-style> <text-style>B</text-style></text>", "A B"),
        (r"<text>Hello</text>", "Hello"),
        ("<text>\n    Hello <text-style>World</text-style>\n\t</text>", "Hello World"),
        ("<text>One&#10;<text-style>Two</text-style></text>", "One\nTwo"),
        ("<text><text-style>One</text-style>&#10;Two</text>", "One\nTwo"),
        ("<text>\n    <![CDATA[One\n]]>\n    <text-style>Two</text-style>\n  </text>", "One\nTwo"),
        (r"<text><text-style>Name</text-style></text><text/><text>Role</text>", "Name\nRole"),
        (r"<text><text-style>One<!-- c -->&#13;<![CDATA[<Two>]]></text-style></text>", "One\n<Two>"),
    ];
    for (inner, expected) in cases {
        assert_eq!(value(&title(inner).0, "text"), text(expected), "{inner}");
    }
}

#[trial]
fn a_run_overrides_the_style_it_refers_to() {
    let (clip, report) = styled(r#"font="Futura" fontSize="54" fontColor="1 1 1 1""#, r#"fontSize="108" fontColor="0 0 1""#);
    assert_eq!(value(&clip, "font"), text("Futura"));
    assert_eq!(value(&clip, "color"), Some(ParamValue::Color([0.0, 0.0, 1.0, 1.0])), "three components are opaque");
    let plain = styled(r#"font="Futura" fontSize="54""#, "").0;
    let size = |c: &TrackItem| value(c, "size").and_then(|v| v.as_f64()).unwrap();
    assert!(size(&clip) > size(&plain), "{} and {}", size(&clip), size(&plain));
    assert!(!report.has_warnings(), "{report}");
}

/// A face that names the weight or slant already is that face: a bold flag on top would embolden it twice.
#[trial]
fn bold_and_italic_are_set_only_when_the_face_does_not_name_them() {
    let on = Some(ParamValue::Bool(true));
    for (style, bold, italic) in [
        (r#"bold="1""#, true, false),
        (r#"fontFace="Regular" bold="1" italic="1""#, true, true),
        (r#"fontFace="Bold" bold="1" italic="1""#, false, true),
        (r#"fontFace="Semibold Oblique" bold="1" italic="1""#, false, false),
        (r#"bold="0""#, false, false),
    ] {
        let clip = styled(style, "").0;
        assert_eq!((value(&clip, "bold") == on, value(&clip, "italic") == on), (bold, italic), "{style}");
    }
}

/// A title's own definition wins over another title's with the same id; a reference to a
/// definition elsewhere in the document still resolves.
#[trial]
fn style_references_resolve_in_the_title_and_then_in_the_document() {
    let def = |font: &str| format!(r#"<text-style-def id="ts1"><text-style font="{font}"/></text-style-def>"#);
    let one = |at: i64, inner: &str| {
        format!(r#"<title name="T" offset="{at}s" duration="1s"><text><text-style ref="ts1">x</text-style></text>{inner}</title>"#)
    };
    let (imported, report) = import_spine(&[one(0, &def("Futura")), one(1, &def("Didot")), one(2, "")].concat());
    let fonts: Vec<_> = sequence(&imported).video_tracks[0].items.iter().map(|c| value(c, "font")).collect();
    assert_eq!(fonts, [text("Futura"), text("Didot"), text("Futura")]);
    assert!(!report.has_warnings(), "{report}");
}

#[trial]
fn runs_with_different_styles_are_reported() {
    let runs = |second: &str| {
        title(&format!(
            r#"<text><text-style ref="a">x</text-style><text-style ref="{second}">y</text-style></text>
               <text-style-def id="a"><text-style font="Futura"/></text-style-def>
               <text-style-def id="b"><text-style font="Futura"/></text-style-def>
               <text-style-def id="c"><text-style font="Didot"/></text-style-def>"#
        ))
    };
    let (clip, report) = runs("c");
    assert_eq!(value(&clip, "font"), text("Futura"), "the first run's style");
    assert!(report.mentions("different styles"), "{report}");
    assert!(!runs("b").1.mentions("different styles"), "two definitions of one style");
}

#[trial]
fn titles_that_cannot_be_placed_are_reported() {
    let words = "<text><text-style>x</text-style></text>";
    for (attrs, inner, message) in [
        (r#"lane="1" duration="0s""#, words, "no duration"),
        (r#"lane="1""#, words, "no duration"),
        (r#"lane="1" duration="-1s""#, words, "no duration"),
        (r#"lane="1" duration="1s""#, "", "no text"),
        (r#"lane="1" duration="1s""#, "<text> \n </text>", "no text"),
        (r#"lane="-1" duration="1s""#, words, "below the primary storyline"),
    ] {
        let (imported, report) = import_spine(&format!(
            r#"<asset-clip ref="r2" offset="0s" start="0s" duration="4s"><title name="Card" {attrs}>{inner}</title></asset-clip>"#
        ));
        assert_eq!(sequence(&imported).video_tracks.iter().map(|t| t.items.len()).sum::<usize>(), 1, "{attrs} {inner}");
        assert!(report.warnings().any(|w| w.message.contains("\"Card\"") && w.message.contains(message)), "{attrs} {inner}: {report}");
    }
}

/// What cannot be read is left out with a warning; the title keeps its text.
#[trial]
fn malformed_title_styles_are_reported_and_left_out() {
    let long = format!(r#"font="{}""#, "F".repeat(100_000));
    for (style, param) in [
        (r#"fontColor="1 1 1 1 1""#, "color"),
        (r#"fontColor="1 1""#, "color"),
        (r#"fontColor="1 NaN 1 1""#, "color"),
        (long.as_str(), "font"),
        (r#"alignment="sideways""#, "alignment"),
        (r#"bold="invalid""#, "bold"),
        (r#"italic="""#, "italic"),
    ] {
        let (clip, report) = styled(style, "");
        assert_eq!((value(&clip, "text"), value(&clip, param)), (text("Hi"), None), "{param}");
        assert!(report.has_warnings(), "{param}: {report}");
    }
    for size in ["NaN", "inf", "-5", "0", "big"] {
        let (clip, report) = styled(&format!(r#"fontSize="{size}""#), "");
        assert_eq!(value(&clip, "size"), value(&styled("", "").0, "size"), "{size}: the default size");
        assert!(report.has_warnings(), "{size}: {report}");
    }
    for position in ["", "1", "NaN 0", "1 2 3", "a b", "1e999 0"] {
        let (clip, report) = title(&format!(r#"<param name="Position" value="{position}"/><text>Hi</text>"#));
        assert_eq!(value(&clip, "position"), Some(ParamValue::Vec2(Vec2::new(960.0, 540.0))), "{position}");
        assert!(report.has_warnings(), "{position}: {report}");
    }
    let (clip, report) = title(r#"<text><text-style ref="gone">Hi</text-style></text>"#);
    assert_eq!((value(&clip, "text"), value(&clip, "font")), (text("Hi"), None));
    assert!(report.mentions("text style that is not in the document"), "{report}");
}

#[trial]
fn styling_a_title_effect_has_no_parameter_for_is_reported() {
    let (_, report) = styled(r#"font="Futura" strokeColor="0 0 0 1" strokeWidth="3" shadowColor="0 0 0 1""#, "");
    assert!(report.mentions("outline, shadow"), "{report}");
    assert!(!styled(r#"font="Futura""#, "").1.mentions("outline, shadow"));
}

#[trial]
fn deeply_nested_titles_are_cut_off_and_reported() {
    let open = r#"<title name="T" lane="1" offset="0s" duration="1s"><text>x</text>"#;
    let (imported, report) = import_spine(&format!("{}{}", open.repeat(200), "</title>".repeat(200)));
    assert!(sequence(&imported).video_tracks.iter().any(|t| !t.items.is_empty()));
    assert!(report.mentions("nested too deeply"), "{report}");
}

#[trial]
fn an_export_names_the_titles_it_leaves_out() {
    let (imported, _) = import_spine(r#"<title name="End Card" duration="2s"><text>The End</text></title>"#);
    let mut report = Report::default();
    let written = craft_timeline::fcpxml::export(&imported.project, only_seq(&imported), &xopts(), &mut report).unwrap();
    assert!(!written.contains("The End") && report.mentions(r#"title "End Card" at frame 0"#), "{report}");
}

/// The item is shared, so it covers the longest title whichever comes first.
#[trial]
fn the_title_item_is_as_long_as_its_longest_title() {
    let one = |at: i64, secs: i64| format!(r#"<title name="T" offset="{at}s" duration="{secs}s"><text>x</text></title>"#);
    let (imported, _) = import_spine(&[one(0, 2), one(2, 5), one(7, 1)].concat());
    let clips = &sequence(&imported).video_tracks[0].items;
    assert_eq!(imported.project.item(clips[0].item).unwrap().duration(), clips[1].duration);
}

#[trial]
fn an_implausible_frame_rate_does_not_reach_the_title_item() {
    let doc = r#"<fcpxml version="1.10"><resources><format id="r1" frameDuration="1/1000001s" width="1920" height="1080"/></resources>
      <library><event><project name="P"><sequence format="r1"><spine><title name="T" duration="1s"><text>x</text></title></spine></sequence></project></event></library></fcpxml>"#;
    let (imported, report) = import(doc.as_bytes(), Format::Fcpxml, None).unwrap();
    let s = sequence(&imported);
    assert_eq!(imported.project.item(s.video_tracks[0].items[0].item).unwrap().frame_rate(), s.settings.frame_rate);
    assert!(report.mentions("implausible frame rate"), "{report}");
}
