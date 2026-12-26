//! Picture bullets (`w:numPicBullet`, ECMA-376 Part 1 §17.9.20) survive a save, with their
//! pictures (wordcraft#7366). Hand-written fixtures (from the spec), no files produced by Word.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::sync::Arc;

use craft_wordmodel::section::NumFormat;

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
/// Opaque to the reader: only the bytes matter.
const RED: &[u8] = b"GIF89a red";
const BLUE: &[u8] = b"GIF89a blue";

fn pic_bullet(id: u32, rid: &str) -> String {
    format!(
        r#"<w:numPicBullet w:numPicBulletId="{id}"><w:pict><v:shape id="b{id}" style="width:9pt;height:9pt" o:bullet="t"><v:imagedata r:id="{rid}" o:title="dot"/></v:shape></w:pict></w:numPicBullet>"#
    )
}

fn lvl(pic: u32) -> String {
    format!(
        r#"<w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="bullet"/><w:lvlText w:val="*"/><w:lvlPicBulletId w:val="{pic}"/><w:lvlJc w:val="left"/></w:lvl>"#
    )
}

/// Two picture bullets: list 1 shows the second one, list 2 replaces its level with the first.
fn docx(with_red: bool) -> Vec<u8> {
    let rels = |list: &[(&str, &str, &str)]| {
        let list: String =
            list.iter().map(|(id, kind, target)| format!(r#"<Relationship Id="{id}" Type="{REL}/{kind}" Target="{target}"/>"#)).collect();
        format!(r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">{list}</Relationships>"#).into_bytes()
    };
    let item =
        |num: u32| format!(r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="{num}"/></w:numPr></w:pPr><w:r><w:t>x</w:t></w:r></w:p>"#);
    let doc = format!(r#"<w:document xmlns:w="{W}"><w:body>{}{}</w:body></w:document>"#, item(1), item(2));
    let numbering = format!(
        r#"<w:numbering xmlns:w="{W}" xmlns:r="{REL}" xmlns:v="urn:schemas-microsoft-com:vml" xmlns:o="urn:schemas-microsoft-com:office:office">{}{}<w:abstractNum w:abstractNumId="0">{}</w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num><w:num w:numId="2"><w:abstractNumId w:val="0"/><w:lvlOverride w:ilvl="0">{}</w:lvlOverride></w:num></w:numbering>"#,
        pic_bullet(0, "rId1"),
        pic_bullet(1, "rId2"),
        lvl(1),
        lvl(0)
    );
    let types = br#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="xml" ContentType="application/xml"/><Default Extension="gif" ContentType="image/gif"/></Types>"#;
    let mut parts = vec![
        ("[Content_Types].xml", types.to_vec()),
        ("_rels/.rels", rels(&[("rId1", "officeDocument", "word/document.xml")])),
        ("word/document.xml", doc.into_bytes()),
        ("word/_rels/document.xml.rels", rels(&[("rId1", "numbering", "numbering.xml")])),
        ("word/numbering.xml", numbering.into_bytes()),
        ("word/_rels/numbering.xml.rels", rels(&[("rId1", "image", "media/red.gif"), ("rId2", "image", "media/blue.gif")])),
        ("word/media/blue.gif", BLUE.to_vec()),
    ];
    if with_red {
        parts.push(("word/media/red.gif", RED.to_vec()));
    }
    let mut zw = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, bytes) in parts {
        zw.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
        zw.write_all(&bytes).unwrap();
    }
    zw.finish().unwrap().into_inner()
}

fn unzip(bytes: &[u8]) -> BTreeMap<String, Vec<u8>> {
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut out = BTreeMap::new();
    for i in 0..z.len() {
        let mut f = z.by_index(i).unwrap();
        let mut b = Vec::new();
        f.read_to_end(&mut b).unwrap();
        out.insert(f.name().unwrap().to_string(), b);
    }
    out
}

/// The picture each saved list shows at its first level: list 1 (its abstract list's level), then
/// list 2 (its own level). `None` where the level names no picture bullet.
fn shown(bytes: &[u8]) -> [Option<Vec<u8>>; 2] {
    let files = unzip(bytes);
    let xml = craft_xml::parse(&files["word/numbering.xml"]).unwrap();
    let rels = files.get("word/_rels/numbering.xml.rels").map(|r| craft_xml::parse(r).unwrap());
    let picture = |level: &craft_xml::El| {
        let id = level.child_attr("w:lvlPicBulletId", "w:val")?;
        let bullet = xml.children("w:numPicBullet").find(|b| b.attr("w:numPicBulletId") == Some(id)).expect("a level names a missing bullet");
        let rid = bullet.find("v:imagedata").unwrap().attr("r:id").unwrap();
        let rel = rels.as_ref().unwrap().elements().find(|r| r.attr("Id") == Some(rid)).expect("the bullet's picture isn't related");
        Some(files[&format!("word/{}", rel.attr("Target").unwrap())].clone())
    };
    let level = |list: &str| picture(xml.child(list).unwrap().find("w:lvl").unwrap());
    let own = xml.children("w:num").find_map(|n| n.find("w:lvl")).unwrap();
    [level("w:abstractNum"), picture(own)]
}

#[test]
fn picture_bullets_and_their_pictures_survive_saves() {
    let once = craft_docx::write(&craft_docx::read(&docx(true)).unwrap()).unwrap();
    let twice = craft_docx::write(&craft_docx::read(&once).unwrap()).unwrap();
    for saved in [&once, &twice] {
        assert_eq!(shown(saved), [Some(BLUE.to_vec()), Some(RED.to_vec())]);
        // The schema's order: the bullets before the lists, the reference right after the text.
        let xml = String::from_utf8(unzip(saved)["word/numbering.xml"].clone()).unwrap();
        assert!(xml.rfind("<w:numPicBullet ").unwrap() < xml.find("<w:abstractNum ").unwrap());
        assert!(xml.contains(r#"<w:lvlText w:val="*"/><w:lvlPicBulletId "#), "{xml}");
    }
}

#[test]
fn a_bullet_changed_since_it_was_read_loses_its_picture() {
    let mut d = craft_docx::read(&docx(true)).unwrap();
    let level = &mut Arc::make_mut(&mut d.numbering).abstracts[0].levels[0];
    level.format = NumFormat::Decimal;
    level.text = "%1.".into();
    assert_eq!(shown(&craft_docx::write(&d).unwrap()), [None, Some(RED.to_vec())]);
}

#[test]
fn a_picture_bullet_whose_picture_is_missing_falls_back_to_its_text() {
    let saved = craft_docx::write(&craft_docx::read(&docx(false)).unwrap()).unwrap();
    assert_eq!(shown(&saved), [Some(BLUE.to_vec()), None]);
}

/// `docx(true)` with `from` replaced by `to` in its numbering part.
fn numbering_changed(from: &str, to: &str) -> Vec<u8> {
    changed("word/numbering.xml", from, to, &[])
}

/// `docx(true)` with `from` replaced by `to` in `part`, and with the parts `more`.
fn changed(part: &str, from: &str, to: &str, more: &[(&str, &[u8])]) -> Vec<u8> {
    let mut zw = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, bytes) in more {
        zw.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
        zw.write_all(bytes).unwrap();
    }
    for (name, mut bytes) in unzip(&docx(true)) {
        if name == part {
            let xml = String::from_utf8(bytes).unwrap();
            assert!(xml.contains(from), "{xml}");
            bytes = xml.replace(from, to).into_bytes();
        }
        zw.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
        zw.write_all(&bytes).unwrap();
    }
    zw.finish().unwrap().into_inner()
}

#[test]
fn a_bullet_given_another_font_loses_its_picture_whichever_script_the_font_is_for() {
    use craft_wordmodel::props::{CharProps, ThemeFont};
    let changes: [fn(&mut CharProps); 4] = [
        |c| c.font = Some("Wingdings".into()),
        |c| c.font_ea = Some("SimSun".into()),
        |c| c.font_cs = Some("Arial".into()),
        |c| c.font_hansi_theme = Some(ThemeFont::MinorHAnsi),
    ];
    for (i, change) in changes.into_iter().enumerate() {
        let mut doc = craft_docx::read(&docx(true)).unwrap();
        change(&mut Arc::make_mut(&mut doc.numbering).abstracts[0].levels[0].chr);
        assert_eq!(shown(&craft_docx::write(&doc).unwrap()), [None, Some(RED.to_vec())], "change {i}");
    }
}

#[test]
fn a_restarted_list_shows_the_pictures_of_the_list_it_restarts() {
    let mut doc = craft_docx::read(&docx(true)).unwrap();
    let restarted = Arc::make_mut(&mut doc.numbering).restart(2).unwrap();
    // A second time too, when the list restarted is in the file itself.
    for _ in 0..2 {
        let saved = craft_docx::write(&doc).unwrap();
        let xml = craft_xml::parse(&unzip(&saved)["word/numbering.xml"]).unwrap();
        for num in [2, restarted] {
            let list = xml.children("w:num").find(|n| n.attr("w:numId") == Some(&num.to_string())).unwrap();
            let level = list.children("w:lvlOverride").find_map(|o| o.child("w:lvl")).unwrap();
            assert_eq!(level.child_attr("w:lvlPicBulletId", "w:val"), Some("0"), "list {num}");
        }
        doc = craft_docx::read(&saved).unwrap();
    }
}

#[test]
fn of_a_level_defined_twice_the_definition_kept_has_the_picture_or_not() {
    // An abstract list keeps its last definition of a level.
    let saved = |from: &str, to: &str| shown(&craft_docx::write(&craft_docx::read(&numbering_changed(from, to)).unwrap()).unwrap());
    assert_eq!(saved(&lvl(1), &(lvl(1) + &plain(1))), [None, Some(RED.to_vec())]);
    assert_eq!(saved(&lvl(1), &(plain(1) + &lvl(1))), [Some(BLUE.to_vec()), Some(RED.to_vec())]);
    // A list keeps its first definition of its own.
    let own = |l: String| format!(r#"<w:lvlOverride w:ilvl="0">{l}</w:lvlOverride>"#);
    assert_eq!(saved(&own(lvl(0)), &(own(lvl(0)) + &own(plain(0)))), [Some(BLUE.to_vec()), Some(RED.to_vec())]);
    assert_eq!(saved(&own(lvl(0)), &(own(plain(0)) + &own(lvl(0)))), [Some(BLUE.to_vec()), None]);
}

/// The level of `docx` that shows picture bullet `pic`, without it.
fn plain(pic: u32) -> String {
    lvl(pic).replace(&format!(r#"<w:lvlPicBulletId w:val="{pic}"/>"#), "")
}

#[test]
fn a_restarted_list_shows_its_own_source_not_a_list_like_it() {
    // List 3's own level is like list 2's, with the other picture, or with none.
    for (level, expected) in [(lvl(1), Some("1")), (plain(1), None)] {
        let third =
            format!(r#"<w:num w:numId="3"><w:abstractNumId w:val="0"/><w:lvlOverride w:ilvl="0">{level}</w:lvlOverride></w:num></w:numbering>"#);
        let mut doc = craft_docx::read(&numbering_changed("</w:numbering>", &third)).unwrap();
        let numbering = Arc::make_mut(&mut doc.numbering);
        let once = numbering.restart(3).unwrap();
        let again = numbering.restart(once).unwrap();
        let xml = craft_xml::parse(&unzip(&craft_docx::write(&doc).unwrap())["word/numbering.xml"]).unwrap();
        for num in [3, once, again] {
            let list = xml.children("w:num").find(|n| n.attr("w:numId") == Some(&num.to_string())).unwrap();
            let level = list.find("w:lvl").unwrap();
            assert_eq!(level.child_attr("w:lvlPicBulletId", "w:val"), expected, "list {num}");
        }
    }
}

#[test]
fn a_picture_bullet_no_level_shows_is_not_kept() {
    let doc = craft_docx::read(&numbering_changed(&lvl(0), &plain(0))).unwrap();
    assert!(!doc.passthrough.contains_key("word/media/red.gif"));
    let saved = craft_docx::write(&doc).unwrap();
    assert_eq!(shown(&saved), [Some(BLUE.to_vec()), None]);
    assert_eq!(String::from_utf8(unzip(&saved)["word/numbering.xml"].clone()).unwrap().matches("<w:numPicBullet ").count(), 1);
}

#[test]
fn a_picture_bullet_brings_only_its_picture() {
    const OTHER: &[u8] = b"<other/>";
    let holds = |bytes: &[u8]| unzip(bytes).values().any(|b| b == OTHER);
    let save = |bytes: &[u8]| craft_docx::write(&craft_docx::read(bytes).unwrap()).unwrap();
    // A bullet related to a part that isn't a picture, by its relationship or its content type.
    for (from, to) in
        [(r#"/image" Target="media/red.gif""#, r#"/glossaryDocument" Target="other.xml""#), (r#"Target="media/red.gif""#, r#"Target="other.xml""#)]
    {
        let saved = save(&changed("word/_rels/numbering.xml.rels", from, to, &[("word/other.xml", OTHER)]));
        assert_eq!(shown(&saved), [Some(BLUE.to_vec()), None], "{to}");
        assert!(!holds(&saved), "{to}");
    }
    // What the file relates to the picture itself.
    let rels = format!(
        r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="{REL}/customXml" Target="../other.xml"/></Relationships>"#
    );
    let more: [(&str, &[u8]); 2] = [("word/other.xml", OTHER), ("word/media/_rels/red.gif.rels", rels.as_bytes())];
    let saved = save(&changed("word/document.xml", "", "", &more));
    assert_eq!(shown(&saved), [Some(BLUE.to_vec()), Some(RED.to_vec())]);
    assert!(!holds(&saved));
}

#[test]
fn a_rebuilt_glossary_has_the_picture_bullets_of_its_entries_lists_only() {
    use craft_wordmodel::{Block, BuildingBlock, Paragraph, props::NumRef};
    for (num, expected) in [(None, 0), (Some(1), 1), (Some(2), 2)] {
        let mut doc = craft_docx::read(&docx(true)).unwrap();
        let mut p = Paragraph::default();
        p.props.numbering = num.map(|num| NumRef { num, level: 0 });
        doc.glossary.push(BuildingBlock { name: "Entry".into(), blocks: vec![Arc::new(Block::Para(p))], ..Default::default() });
        let files = unzip(&craft_docx::write(&doc).unwrap());
        let count = |part: &str| String::from_utf8(files[part].clone()).unwrap().matches("<w:numPicBullet ").count();
        assert_eq!((count("word/glossaryNumbering1.xml"), count("word/numbering.xml")), (expected, 2), "{num:?}");
    }
}

#[test]
fn a_rebuilt_glossary_has_the_picture_bullets_of_text_boxes_defaults_and_tracked_changes() {
    use craft_wordmodel::para::ShapeKind;
    use craft_wordmodel::props::{NumRef, ParaProps, PropChange};
    use craft_wordmodel::{Block, BuildingBlock, Document, InlineObject, Paragraph, PartKind};
    let listed = || ParaProps { numbering: Some(NumRef { num: 1, level: 0 }), ..Default::default() };
    // A paragraph with a text box that holds `inside`.
    fn boxed(doc: &mut Document, inside: Paragraph) -> Paragraph {
        let story = doc.add_part(PartKind::TextBox, vec![Arc::new(Block::Para(inside))]);
        let shape = InlineObject::Shape {
            kind: ShapeKind::TextBox,
            w: 100.0,
            h: 50.0,
            fill: None,
            stroke: None,
            stroke_width: 0.75,
            float: Default::default(),
            story: Some(story),
            effects: Default::default(),
            freeform: None,
            extra: Default::default(),
        };
        let mut p = Paragraph::with_text("box", Default::default());
        p.insert_object(0, shape, &Default::default()).unwrap();
        p
    }
    type Case = (&'static str, usize, fn(&mut Document, ParaProps) -> Paragraph);
    let cases: [Case; 6] = [
        ("no list", 0, |_, _| Paragraph::default()),
        ("a text box", 1, |doc, props| boxed(doc, Paragraph { props, ..Default::default() })),
        ("a text box in a text box", 1, |doc, props| {
            let inner = boxed(doc, Paragraph { props, ..Default::default() });
            boxed(doc, inner)
        }),
        ("the defaults", 1, |doc, props| {
            Arc::make_mut(&mut doc.styles).default_para = props;
            Paragraph::default()
        }),
        ("a paragraph's change", 1, |_, old| Paragraph {
            props: ParaProps { fmt_change: PropChange::boxed(0, old), ..Default::default() },
            ..Default::default()
        }),
        ("a style's change", 1, |doc, old| {
            Arc::make_mut(&mut doc.styles).styles[0].para_change = PropChange::boxed(0, old);
            Paragraph::default()
        }),
    ];
    for (what, expected, entry) in cases {
        let mut doc = craft_docx::read(&docx(true)).unwrap();
        let p = entry(&mut doc, listed());
        doc.glossary.push(BuildingBlock { name: "Entry".into(), blocks: vec![Arc::new(Block::Para(p))], ..Default::default() });
        let files = unzip(&craft_docx::write(&doc).unwrap());
        let numbering = String::from_utf8(files["word/glossaryNumbering1.xml"].clone()).unwrap();
        assert_eq!(numbering.matches("<w:numPicBullet ").count(), expected, "{what}");
    }
}
