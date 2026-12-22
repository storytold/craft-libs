//! Parts for an older IDML version: what goes, what the references to it become, what raises it.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use craft_idml::version::{designmap_xml_for, for_version};
use craft_idml::{El, ExportVersion, Local, designmap_xml, parse_part};

const DESIGNMAP: &str = r#"<Document DOMVersion="16.0" Self="d" StoryList="u1 udrop1 u2">
	<idPkg:Spread src="Spreads/Spread_us.xml" />
	<Section Self="usec" Name="udrop1" AlternateLayout="A4 V" AlternateLayoutLength="1" />
	<Hyperlink Self="uh" Source="uh1" Items="Style/With space udrop2 uframe"><Properties><Destination type="object">udrop2</Destination><Name type="string">udrop2</Name></Properties></Hyperlink>
	<HyperlinkPageItemSource Self="uh1" SourcePageItem="udrop1" />
</Document>"#;

// The picture is newer than 14.0, and so are column rules; the page rule is newer than 6.0. The
// SVG in the SVG and the link in it go with it. `Other` has a page's attribute, which on it is
// not the page's.
const SPREAD: &str = r#"<idPkg:Spread>
	<Spread Self="us">
		<Page Self="up" LayoutRule="Scale" OverrideList="um1 uframe um2 udrop1 udrop1 uframe" />
		<Other Self="Style/With space" LayoutRule="Scale" />
		<Rectangle Self="uframe"><SVG Self="udrop1"><SVG Self="udrop3" /><Link Self="udrop2" /></SVG></Rectangle>
		<TextFrame Self="ut" ParentStory="u1"><TextFramePreference TextColumnCount="2" ColumnRuleOverride="true"><Properties><ColumnRuleStrokeColor type="object">Color/Black</ColumnRuleStrokeColor></Properties></TextFramePreference></TextFrame>
		<TextFrame Self="uv" ParentStory="u1"><TextFramePreference TextColumnCount="1" ColumnRuleOverride="false" /></TextFrame>
	</Spread>
</idPkg:Spread>"#;

const STORY: &str = r#"<idPkg:Story DOMVersion="16.0"><Story Self="u1"><ParagraphStyleRange ParagraphBorderOn="true"><CharacterStyleRange><Content>About udrop1, </Content><Br /><Content>and more</Content></CharacterStyleRange></ParagraphStyleRange></Story></idPkg:Story>"#;

const ENDNOTES: &str = r#"<idPkg:Story DOMVersion="16.0"><Story Self="u2"><EndnoteRange Self="ue"><ParagraphStyleRange><Content>A note</Content></ParagraphStyleRange></EndnoteRange></Story></idPkg:Story>"#;

const CONTAINER: &str = r#"<container version="1.0"><rootfiles /></container>"#;

fn parts(xml: &[&'static str]) -> Vec<(usize, El)> {
    xml.iter().map(|x| parse_part(x.as_bytes()).unwrap()).enumerate().collect()
}

fn text(part: &El) -> String {
    part.find_all(Local("Content")).map(El::deep_text).collect::<Vec<_>>().join("|")
}

#[test]
fn the_current_version_changes_nothing() {
    let package = parts(&[DESIGNMAP, SPREAD, STORY, ENDNOTES, CONTAINER]);
    let (same, report) = for_version(package.clone(), ExportVersion::default());
    assert_eq!(same, package);
    assert!(report.dropped.is_empty() && report.raised.is_empty() && report.references == 0, "{report:?}");
    assert_eq!(designmap_xml_for(&package[0].1, ExportVersion::default()), designmap_xml(&package[0].1));
    let (none, report) = for_version(Vec::<(usize, El)>::new(), ExportVersion::V6_0);
    assert!(none.is_empty() && report.written == ExportVersion::V6_0, "{report:?}");
}

#[test]
fn an_older_version_lacks_what_is_newer_and_every_reference_to_it() {
    let (older, report) = for_version(parts(&[DESIGNMAP, SPREAD, STORY, CONTAINER]), ExportVersion::V6_0);
    assert_eq!(report.written, ExportVersion::V6_0);
    let [(_, designmap), (_, spread), (_, story), (_, container)] = &older[..] else { panic!("{} parts", older.len()) };
    for part in [designmap, spread, story] {
        assert_eq!(part.attr("DOMVersion"), Some("6.0"), "{}", part.name);
    }
    assert_eq!(container, &parse_part(CONTAINER.as_bytes()).unwrap());

    assert!(!spread.to_xml().contains("udrop"), "{}", spread.to_xml());
    assert_eq!(spread.find(Local("Page")).unwrap().attr("OverrideList"), Some("um1 uframe um2 n"), "the pairs stay pairs");
    assert_eq!(designmap.attr("StoryList"), Some("u1 u2"));
    let link = designmap.find(Local("Hyperlink")).unwrap();
    assert_eq!((link.attr("Source"), link.attr("Items")), (Some("uh1"), Some("Style/With space uframe")));
    assert!(link.find(Local("Destination")).is_none());
    assert_eq!(link.find(Local("Name")).unwrap().text(), "udrop2", "a string is not a reference");
    assert!(!designmap.find(Local("HyperlinkPageItemSource")).unwrap().has_attr("SourcePageItem"));
    let section = designmap.find(Local("Section")).unwrap();
    assert_eq!((section.attr("Name"), section.attr("AlternateLayout")), (Some("udrop1"), None));

    assert!(!spread.find(Local("Page")).unwrap().has_attr("LayoutRule"));
    assert!(spread.find(Local("Other")).unwrap().has_attr("LayoutRule"), "only a page has page rules");
    let columns: Vec<_> = spread.find_all(Local("TextFramePreference")).map(El::to_xml).collect();
    assert_eq!(columns, [r#"<TextFramePreference TextColumnCount="2"/>"#, r#"<TextFramePreference TextColumnCount="1"/>"#]);
    assert_eq!(text(story), text(&parse_part(STORY.as_bytes()).unwrap()));

    let dropped = |name: &str| report.dropped.iter().find(|d| d.names.contains(name)).map(|d| (d.count, d.used));
    assert_eq!(dropped("SVG"), Some((2, 2)), "the picture, and the one in it");
    assert_eq!(dropped("ColumnRuleOverride"), Some((2, 1)), "one of the two frames has a rule");
    assert_eq!(dropped("ParagraphBorderOn"), Some((1, 1)));
    assert_eq!(report.references, 6, "in the story list, two overrides, the items, the destination and the source");
}

#[test]
fn an_element_that_holds_text_raises_the_version() {
    let (older, report) = for_version(parts(&[DESIGNMAP, SPREAD, ENDNOTES]), ExportVersion::V8_0);
    assert_eq!((report.target, report.written), (ExportVersion::V8_0, ExportVersion::V14_0));
    assert_eq!(report.raised.iter().map(|r| (r.feature.since, r.count)).collect::<Vec<_>>(), [(ExportVersion::V14_0, 1)]);
    assert!(older.iter().all(|(_, part)| part.attr("DOMVersion") == Some("14.0")));
    assert_eq!(text(&older[2].1), "A note");
    assert!(older[1].1.find(Local("SVG")).is_none(), "what 14.0 lacks still goes");
    assert!(older[1].1.find(Local("Page")).unwrap().has_attr("LayoutRule"), "what 14.0 has stays");
}

#[test]
fn a_tracked_change_keeps_its_text_by_raising_the_version() {
    let story = r#"<idPkg:Story DOMVersion="16.0"><Story Self="u1" TrackChanges="false"><ParagraphStyleRange><CharacterStyleRange><Change Self="uc1" ChangeType="InsertedText"><Content>new</Content></Change><Change Self="uc2" ChangeType="DeletedText"><Content>old</Content></Change></CharacterStyleRange></ParagraphStyleRange></Story></idPkg:Story>"#;
    let (older, report) = for_version(parts(&[story]), ExportVersion::V6_0);
    assert_eq!(report.written, ExportVersion::V8_0);
    assert_eq!(report.raised.iter().map(|r| r.count).collect::<Vec<_>>(), [2]);
    assert_eq!(text(&older[0].1), "new|old");
}

#[test]
fn corners_are_in_use_when_any_of_them_has_a_shape() {
    let spread = r#"<idPkg:Spread DOMVersion="16.0"><Spread Self="us">
        <Rectangle Self="ur1" TopLeftCornerOption="None" TopRightCornerOption="None" BottomLeftCornerOption="None" BottomRightCornerOption="None" TopLeftCornerRadius="12" />
        <Rectangle Self="ur2" TopLeftCornerOption="None" TopRightCornerOption="None" BottomLeftCornerOption="None" BottomRightCornerOption="RoundedCorner" BottomRightCornerRadius="12" />
    </Spread></idPkg:Spread>"#;
    let (older, report) = for_version(parts(&[spread]), ExportVersion::V6_0);
    assert!(!older[0].1.to_xml().contains("Corner"), "{}", older[0].1.to_xml());
    assert_eq!(report.dropped.iter().map(|d| (d.count, d.used)).collect::<Vec<_>>(), [(2, 1)]);
}

#[test]
fn colour_groups_go_with_their_members_and_the_references_to_both() {
    let graphic = r#"<idPkg:Graphic DOMVersion="16.0">
        <Color Self="Color/Red" SwatchColorGroupReference="um1" />
        <ColorGroup Self="ColorGroup/[Root Color Group]" IsRootColorGroup="true"><ColorGroupSwatch Self="um0" SwatchItemRef="Color/Red" /></ColorGroup>
        <ColorGroup Self="ColorGroup/Warm tones" IsRootColorGroup="false"><ColorGroupSwatch Self="um1" SwatchItemRef="Color/Red" /></ColorGroup>
        <Other Items="ColorGroup/Warm tones Color/Red" />
    </idPkg:Graphic>"#;
    let (older, report) = for_version(parts(&[graphic]), ExportVersion::V8_0);
    let older = &older[0].1;
    assert_eq!(older.elements().map(El::to_xml).collect::<Vec<_>>(), [r#"<Color Self="Color/Red"/>"#, r#"<Other Items="Color/Red"/>"#]);
    assert_eq!(report.dropped.iter().map(|d| (d.count, d.used)).collect::<Vec<_>>(), [(4, 2)], "the root group is always there");
    assert_eq!(report.references, 2);
}

#[test]
fn the_options_of_a_graphic_cell_are_in_use_only_in_one() {
    let story = r#"<idPkg:Story DOMVersion="16.0"><Story Self="u1"><Table Self="ut">
        <Cell Self="uc1" GraphicTopInset="4" /><Cell Self="uc2" GraphicTopInset="4" ClipContentToGraphicCell="false"><Table Self="un"><Cell Self="uc3"><Rectangle Self="ur1"><Image Self="ui1" /></Rectangle></Cell></Table></Cell>
        <Cell Self="uc4" GraphicTopInset="4" ClipContentToGraphicCell="false"><ParagraphStyleRange><CharacterStyleRange><Rectangle Self="ur2"><Image Self="ui2" /></Rectangle></CharacterStyleRange></ParagraphStyleRange></Cell>
    </Table></Story></idPkg:Story>"#;
    let (older, report) = for_version(parts(&[story]), ExportVersion::V10_0);
    assert!(!older[0].1.to_xml().contains("Graphic"), "{}", older[0].1.to_xml());
    assert_eq!(report.dropped.iter().map(|d| (d.count, d.used)).collect::<Vec<_>>(), [(3, 1)]);
}
