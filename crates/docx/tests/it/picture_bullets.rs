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
    let mut zw = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, mut bytes) in unzip(&docx(true)) {
        if name == "word/numbering.xml" {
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
    let plain = |pic: u32| lvl(pic).replace(&format!(r#"<w:lvlPicBulletId w:val="{pic}"/>"#), "");
    // An abstract list keeps its last definition of a level.
    let saved = |from: &str, to: &str| shown(&craft_docx::write(&craft_docx::read(&numbering_changed(from, to)).unwrap()).unwrap());
    assert_eq!(saved(&lvl(1), &(lvl(1) + &plain(1))), [None, Some(RED.to_vec())]);
    assert_eq!(saved(&lvl(1), &(plain(1) + &lvl(1))), [Some(BLUE.to_vec()), Some(RED.to_vec())]);
    // A list keeps its first definition of its own.
    let own = |l: String| format!(r#"<w:lvlOverride w:ilvl="0">{l}</w:lvlOverride>"#);
    assert_eq!(saved(&own(lvl(0)), &(own(lvl(0)) + &own(plain(0)))), [Some(BLUE.to_vec()), Some(RED.to_vec())]);
    assert_eq!(saved(&own(lvl(0)), &(own(plain(0)) + &own(lvl(0)))), [Some(BLUE.to_vec()), None]);
}
