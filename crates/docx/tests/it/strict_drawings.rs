//! Shapes, text boxes, groups and canvases in a Strict document (#3548). ISO/IEC 29500 Strict
//! puts them in the one WordprocessingDrawing namespace, where Transitional documents use Word
//! 2010's `wps`, `wpg` and `wpc` namespaces. Fixtures are original and hand-written from
//! ECMA-376 Part 1, 5th edition (`dml-wordprocessingDrawing.xsd`, Strict and Transitional): each
//! drawing is written once and filled in with either set of namespaces.

use std::io::{Read, Write};

use craft_wordmodel::{Document, InlineObject, PartKind};

const STRICT_NS: &str = r#"xmlns:w="http://purl.oclc.org/ooxml/wordprocessingml/main" xmlns:r="http://purl.oclc.org/ooxml/officeDocument/relationships" xmlns:wp="http://purl.oclc.org/ooxml/drawingml/wordprocessingDrawing" xmlns:a="http://purl.oclc.org/ooxml/drawingml/main" xmlns:wne="http://schemas.microsoft.com/office/word/2006/wordml" w:conformance="strict""#;
const TRANSITIONAL_NS: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:wps="http://schemas.microsoft.com/office/word/2010/wordprocessingShape" xmlns:wpg="http://schemas.microsoft.com/office/word/2010/wordprocessingGroup" xmlns:wpc="http://schemas.microsoft.com/office/word/2010/wordprocessingCanvas""#;
const STRICT_RELS: &str = r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://purl.oclc.org/ooxml/officeDocument/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#;
const TRANSITIONAL_RELS: &str = r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#;

/// How a fixture names its drawing elements: the shape, group and canvas prefixes, and the
/// text box content element.
struct Names {
    ns: &'static str,
    rels: &'static str,
    shape: &'static str,
    group: &'static str,
    canvas: &'static str,
    content: &'static str,
}

/// Word's Strict output: everything in `wp:`, text box content in `wne:txbxContent`.
const STRICT_WORD: Names = Names { ns: STRICT_NS, rels: STRICT_RELS, shape: "wp", group: "wp", canvas: "wp", content: "wne:txbxContent" };
/// The Strict schema's own names: the text box content in `wp:` too.
const STRICT_SCHEMA: Names = Names { ns: STRICT_NS, rels: STRICT_RELS, shape: "wp", group: "wp", canvas: "wp", content: "wp:txbxContent" };
/// The same drawings in a Transitional document.
const TRANSITIONAL: Names =
    Names { ns: TRANSITIONAL_NS, rels: TRANSITIONAL_RELS, shape: "wps", group: "wpg", canvas: "wpc", content: "w:txbxContent" };

fn zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut zw = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, bytes) in entries {
        zw.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
        zw.write_all(bytes).unwrap();
    }
    zw.finish().unwrap().into_inner()
}

fn document_xml(bytes: &[u8]) -> String {
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut s = String::new();
    z.by_name("word/document.xml").unwrap().read_to_string(&mut s).unwrap();
    s
}

fn solid(rgb: &str) -> String {
    format!(r#"<a:solidFill><a:srgbClr val="{rgb}"/></a:solidFill>"#)
}

/// A `wsp` at (`x`, `y`) EMUs in its group, `cx` × `cy`. `text` gives it a text box.
fn shape(n: &Names, prst: &str, (x, y, cx, cy): (u32, u32, u32, u32), fill: &str, text: Option<&str>) -> String {
    let s = n.shape;
    let connector = prst.contains("Connector");
    let nv = if connector {
        format!("<{s}:cNvCnPr/>")
    } else if text.is_some() {
        format!(r#"<{s}:cNvSpPr txBox="1"/>"#)
    } else {
        format!("<{s}:cNvSpPr/>")
    };
    let fill = if connector { String::new() } else { solid(fill) };
    let line =
        if connector { r#"<a:ln w="25400"><a:solidFill><a:srgbClr val="117A65"/></a:solidFill><a:tailEnd type="triangle"/></a:ln>"# } else { "" };
    let txbx = match text {
        Some(t) => {
            let c = n.content;
            format!(r#"<{s}:txbx><{c}><w:p><w:r><w:t>{t}</w:t></w:r></w:p></{c}></{s}:txbx>"#)
        }
        None => String::new(),
    };
    format!(
        r#"<{s}:wsp><{s}:cNvPr id="{cx}" name="{prst}"/>{nv}<{s}:spPr><a:xfrm><a:off x="{x}" y="{y}"/><a:ext cx="{cx}" cy="{cy}"/></a:xfrm><a:prstGeom prst="{prst}"><a:avLst/></a:prstGeom>{fill}{line}</{s}:spPr>{txbx}<{s}:bodyPr anchor="ctr"/></{s}:wsp>"#
    )
}

/// Drawing `id`, anchored `x` EMUs from the page's left edge, 1 in × ½ in.
fn anchor(id: u32, x: u32, uri: &str, payload: &str) -> String {
    format!(
        r#"<w:r><w:drawing><wp:anchor distT="0" distB="0" distL="0" distR="0" simplePos="0" relativeHeight="{id}" behindDoc="0" locked="0" layoutInCell="1" allowOverlap="1"><wp:simplePos x="0" y="0"/><wp:positionH relativeFrom="page"><wp:posOffset>{x}</wp:posOffset></wp:positionH><wp:positionV relativeFrom="page"><wp:posOffset>914400</wp:posOffset></wp:positionV><wp:extent cx="914400" cy="457200"/><wp:effectExtent l="0" t="0" r="0" b="0"/><wp:wrapNone/><wp:docPr id="{id}" name="Drawing {id}"/><wp:cNvGraphicFramePr/><a:graphic><a:graphicData uri="{uri}">{payload}</a:graphicData></a:graphic></wp:anchor></w:drawing></w:r>"#
    )
}

/// A rectangle, a text box, an arrow, a group holding a nested group, and a canvas holding a
/// shape and a group, each 1 in × ½ in.
fn package(n: &Names) -> Vec<u8> {
    const WPS: &str = "http://schemas.microsoft.com/office/word/2010/wordprocessingShape";
    const WPG: &str = "http://schemas.microsoft.com/office/word/2010/wordprocessingGroup";
    const WPC: &str = "http://schemas.microsoft.com/office/word/2010/wordprocessingCanvas";
    let full = (0, 0, 914_400, 457_200);
    let half = (0, 0, 457_200, 457_200);
    let g = n.group;
    let group_xfrm = |(x, y, cx, cy): (u32, u32, u32, u32)| {
        format!(
            r#"<{g}:cNvGrpSpPr/><{g}:grpSpPr><a:xfrm><a:off x="{x}" y="{y}"/><a:ext cx="{cx}" cy="{cy}"/><a:chOff x="0" y="0"/><a:chExt cx="{cx}" cy="{cy}"/></a:xfrm>{}</{g}:grpSpPr>"#,
            solid("F39C12")
        )
    };
    let group = format!(
        "<{g}:wgp>{}{}<{g}:grpSp>{}{}</{g}:grpSp></{g}:wgp>",
        group_xfrm(full),
        shape(n, "ellipse", half, "28B463", None),
        group_xfrm((457_200, 0, 457_200, 457_200)),
        shape(n, "triangle", half, "8E44AD", None),
    );
    let c = n.canvas;
    let canvas = format!(
        r#"<{c}:wpc><{c}:bg>{}</{c}:bg><{c}:whole><a:ln w="12700">{}</a:ln></{c}:whole>{}<{g}:wgp>{}{}</{g}:wgp></{c}:wpc>"#,
        solid("FDF2E9"),
        solid("A04000"),
        shape(n, "roundRect", (45_720, 45_720, 365_760, 365_760), "16A085", None),
        group_xfrm((457_200, 45_720, 365_760, 365_760)),
        shape(n, "diamond", (0, 0, 365_760, 365_760), "2E86C1", None),
    );
    let drawings = [
        anchor(1, 914_400, WPS, &shape(n, "rect", full, "C0392B", None)),
        anchor(2, 2_286_000, WPS, &shape(n, "rect", full, "EAF2F8", Some("Strict text box"))),
        anchor(3, 3_657_600, WPS, &shape(n, "straightConnector1", full, "", None)),
        anchor(4, 5_029_200, WPG, &group),
        anchor(5, 6_400_800, WPC, &canvas),
    ];
    let doc = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document {}><w:body><w:p><w:r><w:t>Shapes</w:t></w:r>{}</w:p><w:sectPr><w:pgSz w:w="12240" w:h="15840"/></w:sectPr></w:body></w:document>"#,
        n.ns,
        drawings.concat()
    );
    zip(&[("_rels/.rels", n.rels.as_bytes()), ("word/document.xml", doc.as_bytes())])
}

fn objects(d: &Document) -> Vec<InlineObject> {
    d.body[0].as_para().unwrap().objects.clone()
}

/// The text of each text box story, in reading order.
fn box_texts(d: &Document) -> Vec<String> {
    let mut ids = Vec::new();
    d.objects_in_reading_order(&mut |o| ids.extend(o.text_boxes()));
    ids.iter()
        .filter_map(|id| d.parts.get(id).filter(|p| p.kind == PartKind::TextBox))
        .map(|p| p.blocks.iter().filter_map(|b| b.as_para()).map(|p| p.text.clone()).collect::<Vec<_>>().join("\n"))
        .collect()
}

#[test]
fn strict_shapes_read_like_their_transitional_twins() {
    let transitional = craft_docx::read(&package(&TRANSITIONAL)).unwrap();
    let want = objects(&transitional);
    // The twin itself reads every drawing: a rectangle, a text box, an arrow, a group whose
    // nested group is flattened into it, and a canvas with its background.
    assert_eq!(want.len(), 5, "{want:#?}");
    assert!(matches!(&want[0], InlineObject::Shape { story: None, freeform: None, .. }), "{:?}", want[0]);
    assert!(matches!(&want[1], InlineObject::Shape { story: Some(_), .. }), "{:?}", want[1]);
    assert!(matches!(&want[3], InlineObject::Group { children, canvas: None, .. } if children.len() == 2), "{:?}", want[3]);
    assert!(
        matches!(&want[4], InlineObject::Group { children, canvas: Some(c), .. } if children.len() == 2 && c.fill.is_some() && c.stroke.is_some()),
        "{:?}",
        want[4]
    );
    assert_eq!(box_texts(&transitional), ["Strict text box"]);
    for (name, names) in [("Word's Strict names", &STRICT_WORD), ("the Strict schema's names", &STRICT_SCHEMA)] {
        let strict = craft_docx::read(&package(names)).unwrap();
        assert_eq!(objects(&strict), want, "{name}");
        assert_eq!(box_texts(&strict), ["Strict text box"], "{name}");
    }
}

#[test]
fn strict_shapes_are_saved_and_reopened() {
    let strict = craft_docx::read(&package(&STRICT_WORD)).unwrap();
    let saved = craft_docx::write(&strict).unwrap();
    let xml = document_xml(&saved);
    for name in ["<wps:wsp>", "<wpg:wgp>", "<wpc:wpc>", "<wpc:bg>", "<w:txbxContent>", "<wps:cNvCnPr"] {
        assert!(xml.contains(name), "{name} missing from the saved document");
    }
    let reopened = craft_docx::read(&saved).unwrap();
    assert_eq!(objects(&reopened), objects(&strict));
    assert_eq!(box_texts(&reopened), ["Strict text box"]);
}

/// `xml`, written with Transitional URIs, as a Strict producer names them.
fn strictly(xml: &str) -> String {
    xml.replace("schemas.openxmlformats.org/drawingml/2006/", "purl.oclc.org/ooxml/drawingml/")
        .replace("schemas.openxmlformats.org/officeDocument/2006/", "purl.oclc.org/ooxml/officeDocument/")
}

const CUSTOM_DATA: &[u8] = br#"<data xmlns="http://purl.oclc.org/ooxml/drawingml/chart">mine</data>"#;
const WORKBOOK: &[u8] = b"PK not really a workbook \x00\xff http://purl.oclc.org/ooxml/drawingml/main";

/// An inline bar chart (with shapes drawn on it and an embedded workbook) and a SmartArt diagram. A
/// glossary entry has the same chart, as after inserting the entry in the document.
fn objects_package(strict: bool) -> Vec<u8> {
    const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    const DML: &str = "http://schemas.openxmlformats.org/drawingml/2006";
    const DSP: &str = "http://schemas.microsoft.com/office/drawing/2008/diagram";
    const DRAWING_REL: &str = "http://schemas.microsoft.com/office/2007/relationships/diagramDrawing";
    const CT: &str = "application/vnd.openxmlformats-officedocument";
    let n = if strict { &STRICT_WORD } else { &TRANSITIONAL };
    let named = |xml: String| if strict { strictly(&xml) } else { xml };
    let rels = |list: &[(&str, String, &str)]| {
        let list: String = list.iter().map(|(id, kind, target)| format!(r#"<Relationship Id="{id}" Type="{kind}" Target="{target}"/>"#)).collect();
        named(format!(r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">{list}</Relationships>"#))
    };
    let rel = |id, kind: &str, target| (id, format!("{REL}/{kind}"), target);
    let inline = |id: u32, uri: &str, payload: String| {
        named(format!(
            r#"<w:r><w:drawing><wp:inline><wp:extent cx="2743200" cy="1828800"/><wp:docPr id="{id}" name="Object {id}"/><a:graphic xmlns:a="{DML}/main"><a:graphicData uri="{DML}/{uri}">{payload}</a:graphicData></a:graphic></wp:inline></w:drawing></w:r>"#
        ))
    };
    let chart_ref = inline(1, "chart", format!(r#"<c:chart xmlns:c="{DML}/chart" xmlns:r="{REL}" r:id="rIdChart"/>"#));
    let diagram_ref = inline(
        2,
        "diagram",
        format!(r#"<dgm:relIds xmlns:dgm="{DML}/diagram" xmlns:r="{REL}" r:dm="rIdData" r:lo="rIdLayout" r:qs="rIdStyle" r:cs="rIdColors"/>"#),
    );
    let document =
        format!(r#"<?xml version="1.0" encoding="UTF-8"?><w:document {}><w:body><w:p>{chart_ref}{diagram_ref}</w:p></w:body></w:document>"#, n.ns);
    let chart = named(format!(
        r#"<c:chartSpace xmlns:c="{DML}/chart" xmlns:a="{DML}/main" xmlns:r="{REL}"><c:chart><c:plotArea><c:barChart><c:barDir val="col"/><c:ser><c:idx val="0"/><c:order val="0"/><c:val><c:numLit><c:ptCount val="2"/><c:pt idx="0"><c:v>3</c:v></c:pt><c:pt idx="1"><c:v>5</c:v></c:pt></c:numLit></c:val></c:ser></c:barChart></c:plotArea></c:chart><c:externalData r:id="rIdBook"/><c:userShapes r:id="rIdShapes"/></c:chartSpace>"#
    ));
    let shapes = named(format!(r#"<c:userShapes xmlns:c="{DML}/chart" xmlns:cdr="{DML}/chartDrawing"/>"#));
    let data = named(format!(
        r#"<dgm:dataModel xmlns:dgm="{DML}/diagram" xmlns:a="{DML}/main"><dgm:ptLst/><dgm:extLst><a:ext uri="{DSP}"><dsp:dataModelExt xmlns:dsp="{DSP}" relId="rIdDrawing"/></a:ext></dgm:extLst></dgm:dataModel>"#
    ));
    let empty = |root: &str| named(format!(r#"<dgm:{root} xmlns:dgm="{DML}/diagram"/>"#));
    let drawing = named(format!(
        r#"<dsp:drawing xmlns:dsp="{DSP}" xmlns:a="{DML}/main"><dsp:spTree><dsp:sp><dsp:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="914400" cy="457200"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom>{}</dsp:spPr></dsp:sp></dsp:spTree></dsp:drawing>"#,
        solid("2E86C1")
    ));
    let glossary = named(format!(
        r#"<w:glossaryDocument {}><w:docParts><w:docPart><w:docPartPr><w:name w:val="Sales"/><w:category><w:name w:val="General"/><w:gallery w:val="autoTxt"/></w:category></w:docPartPr><w:docPartBody><w:p>{}</w:p></w:docPartBody></w:docPart></w:docParts></w:glossaryDocument>"#,
        n.ns,
        inline(3, "chart", format!(r#"<c:chart xmlns:c="{DML}/chart" xmlns:r="{REL}" r:id="rIdChart"/>"#))
    ));
    let glossary_rels = rels(&[rel("rIdChart", "chart", "../charts/chart1.xml")]);
    let parts = [
        ("word/charts/chart1.xml", format!("{CT}.drawingml.chart+xml"), chart),
        // Typed only by the default for `.xml`, as some producers leave it.
        ("word/drawings/drawing1.xml", "application/xml".to_string(), shapes),
        ("word/glossary/document.xml", format!("{CT}.wordprocessingml.document.glossary+xml"), glossary),
        ("word/diagrams/data1.xml", format!("{CT}.drawingml.diagramData+xml"), data),
        ("word/diagrams/layout1.xml", format!("{CT}.drawingml.diagramLayout+xml"), empty("layoutDef")),
        ("word/diagrams/quickStyle1.xml", format!("{CT}.drawingml.diagramStyle+xml"), empty("styleDef")),
        ("word/diagrams/colors1.xml", format!("{CT}.drawingml.diagramColors+xml"), empty("colorsDef")),
        ("word/diagrams/drawing1.xml", "application/vnd.ms-office.drawingml.diagramDrawing+xml".to_string(), drawing),
    ];
    let overrides: String = parts.iter().map(|(name, ct, _)| format!(r#"<Override PartName="/{name}" ContentType="{ct}"/>"#)).collect();
    let types = format!(
        r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Default Extension="xlsx" ContentType="{CT}.spreadsheetml.sheet"/>{overrides}</Types>"#
    );
    let document_rels = rels(&[
        rel("rIdChart", "chart", "charts/chart1.xml"),
        rel("rIdData", "diagramData", "diagrams/data1.xml"),
        rel("rIdLayout", "diagramLayout", "diagrams/layout1.xml"),
        rel("rIdStyle", "diagramQuickStyle", "diagrams/quickStyle1.xml"),
        rel("rIdColors", "diagramColors", "diagrams/colors1.xml"),
        ("rIdDrawing", DRAWING_REL.to_string(), "diagrams/drawing1.xml"),
        rel("rIdCustom", "customXml", "../customXml/item1.xml"),
        rel("rIdGlossary", "glossaryDocument", "glossary/document.xml"),
    ]);
    let chart_rels = rels(&[
        rel("rIdBook", "package", "../embeddings/book.xlsx"),
        rel("rIdShapes", "chartUserShapes", "../drawings/drawing1.xml"),
        rel("rIdStore", "customXml", "../../customXml/item1.xml"),
    ]);
    let mut entries: Vec<(&str, &[u8])> = vec![
        ("[Content_Types].xml", types.as_bytes()),
        ("_rels/.rels", n.rels.as_bytes()),
        ("word/document.xml", document.as_bytes()),
        ("word/_rels/document.xml.rels", document_rels.as_bytes()),
        ("word/charts/_rels/chart1.xml.rels", chart_rels.as_bytes()),
        ("word/embeddings/book.xlsx", WORKBOOK),
        ("customXml/item1.xml", CUSTOM_DATA),
        ("word/glossary/_rels/document.xml.rels", glossary_rels.as_bytes()),
    ];
    entries.extend(parts.iter().map(|(name, _, xml)| (*name, xml.as_bytes())));
    zip(&entries)
}

#[test]
fn strict_charts_and_diagrams_read_like_their_transitional_twins() {
    let transitional = craft_docx::read(&objects_package(false)).unwrap();
    let want = objects(&transitional);
    assert_eq!(want.len(), 2, "{want:#?}");
    for o in &want {
        assert!(matches!(o, InlineObject::Graphic { graphic, .. } if !graphic.items.is_empty() && graphic.source.is_some()), "{o:?}");
    }
    let strict = craft_docx::read(&objects_package(true)).unwrap();
    assert_eq!(objects(&strict), want);
}

#[test]
fn strict_charts_and_diagrams_are_saved_as_transitional() {
    let strict = craft_docx::read(&objects_package(true)).unwrap();
    let saved = craft_docx::write(&strict).unwrap();
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(&saved[..])).unwrap();
    let mut files = std::collections::BTreeMap::new();
    for i in 0..z.len() {
        let mut f = z.by_index(i).unwrap();
        let mut bytes = Vec::new();
        f.read_to_end(&mut bytes).unwrap();
        let name = f.name().unwrap().into_owned();
        files.insert(name, bytes);
    }
    let text = |name: &str| String::from_utf8(files[name].clone()).unwrap();

    let xml = document_xml(&saved);
    let rels = text("word/_rels/document.xml.rels");
    for tag in ["<c:chart", "<dgm:relIds"] {
        let element = xml.split_once(tag).unwrap_or_else(|| panic!("{tag} is missing: {xml}")).1.split_once('>').unwrap().0;
        let ids: Vec<&str> = element.split(" r:").skip(1).map(|a| a.split('"').nth(1).unwrap()).collect();
        assert!(!ids.is_empty(), "{element}");
        for id in ids {
            let rel = rels.split("<Relationship ").find(|r| r.contains(&format!(r#"Id="{id}""#))).unwrap_or_else(|| panic!("{id}: {rels}"));
            let target = rel.split_once(r#"Target=""#).unwrap().1.split('"').next().unwrap();
            assert!(files.contains_key(&format!("word/{target}")), "{target}");
        }
    }
    for uri in ["chart", "diagram"] {
        assert!(xml.contains(&format!(r#"uri="http://schemas.openxmlformats.org/drawingml/2006/{uri}""#)), "{xml}");
    }
    let drawn = ["word/document.xml", "word/charts/chart1.xml", "word/charts/_rels/chart1.xml.rels", "word/drawings/drawing1.xml", "word/diagrams/"];
    for (name, bytes) in files.iter().filter(|(name, _)| drawn.iter().any(|d| name.starts_with(d))) {
        assert!(!String::from_utf8_lossy(bytes).contains("purl.oclc.org/ooxml"), "{name}");
    }
    for kind in ["chart", "diagramData", "diagramLayout", "diagramQuickStyle", "diagramColors"] {
        assert!(rels.contains(&format!("schemas.openxmlformats.org/officeDocument/2006/relationships/{kind}\"")), "{kind}: {rels}");
    }
    assert_eq!(files["word/embeddings/book.xlsx"], WORKBOOK);
    // The chart has a relationship to the document's custom XML too: that one keeps its bytes.
    let store = rels.split("<Relationship ").find(|r| r.contains("/customXml\"")).unwrap();
    let store = store.split_once(r#"Target="../"#).unwrap().1.split('"').next().unwrap();
    assert_eq!(files[store], CUSTOM_DATA, "{store}");
    // The glossary keeps its own namespaces, so it has the chart as the file had it.
    assert!(text("word/glossary/document.xml").contains("http://purl.oclc.org/ooxml/drawingml/chart"));
    let rels = text("word/glossary/_rels/document.xml.rels");
    let chart = rels.split_once(r#"Target="../"#).unwrap().1.split('"').next().unwrap();
    assert!(text(&format!("word/{chart}")).contains(r#"<c:chartSpace xmlns:c="http://purl.oclc.org/ooxml/drawingml/chart""#), "{chart}");
    // Saving renumbers the relationship ids, so compare what is drawn.
    let drawn_items = |d: &Document| {
        let of = |o: InlineObject| match o {
            InlineObject::Graphic { graphic, .. } => (graphic.kind, graphic.items.clone(), graphic.source.is_some()),
            other => panic!("{other:?}"),
        };
        objects(d).into_iter().map(of).collect::<Vec<_>>()
    };
    assert_eq!(drawn_items(&craft_docx::read(&saved).unwrap()), drawn_items(&strict));
}
