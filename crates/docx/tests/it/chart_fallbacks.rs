//! Charts survive saving whatever an Office 2016 chart's fallback is (storytold/wordcraft#7238).
//!
//! Random documents of classic charts (`c:chart`) and Office 2016 charts (`cx:chart`) in
//! paragraphs and table cells, each Office 2016 chart in an `mc:AlternateContent` whose
//! `mc:Fallback` is a picture, text, a run of text or missing (`mc:Fallback` is optional in
//! ECMA-376 Part 3, Markup Compatibility). Hand-written from the spec for these tests.

use std::collections::BTreeMap;
use std::io::{Read, Write};

use proptest::prelude::*;

const W_NS: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture" xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006""#;
const ROOT_RELS: &str = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#;
const C_NS: &str = "http://schemas.openxmlformats.org/drawingml/2006/chart";
const CX_NS: &str = "http://schemas.microsoft.com/office/drawing/2014/chartex";
const CX1_NS: &str = "http://schemas.microsoft.com/office/drawing/2015/9/8/chartex";
const LAYOUTS: [&str; 6] = ["boxWhisker", "sunburst", "waterfall", "treemap", "funnel", "clusteredColumn"];

#[derive(Clone, Copy, Debug, PartialEq)]
enum Fallback {
    Picture,
    Text,
    Run,
    None,
}

#[derive(Clone, Debug)]
enum Item {
    Word,
    Classic,
    Modern { layout: usize, fallback: Fallback, cx1: bool },
}

#[derive(Clone, Debug)]
enum Block {
    Para(Vec<Item>),
    Table(Vec<Vec<Item>>),
}

fn item() -> impl Strategy<Value = Item> {
    let fallback = prop_oneof![Just(Fallback::Picture), Just(Fallback::Text), Just(Fallback::Run), Just(Fallback::None)];
    prop_oneof![
        2 => Just(Item::Word),
        1 => Just(Item::Classic),
        3 => (0..LAYOUTS.len(), fallback, any::<bool>()).prop_map(|(layout, fallback, cx1)| Item::Modern { layout, fallback, cx1 }),
    ]
}

fn blocks() -> impl Strategy<Value = Vec<Block>> {
    let para = || prop::collection::vec(item(), 1..5);
    let block = prop_oneof![
        3 => para().prop_map(Block::Para),
        1 => prop::collection::vec(para(), 1..3).prop_map(Block::Table),
    ];
    prop::collection::vec(block, 1..6)
}

/// What a chart was written with, in document order.
#[derive(Clone, Debug, PartialEq)]
struct Chart {
    modern: bool,
    layout: String,
    workbook: Vec<u8>,
    /// Office 2016 charts: the fallback's kind and its text, if any.
    fallback: Option<(Fallback, String)>,
}

struct Built {
    bytes: Vec<u8>,
    text: String,
    charts: Vec<Chart>,
}

fn frame(n: usize) -> String {
    format!(
        r#"<wp:inline distT="0" distB="0" distL="0" distR="0"><wp:extent cx="2743200" cy="1371600"/><wp:docPr id="{n}" name="Chart {n}"/><wp:cNvGraphicFramePr/>"#
    )
}

fn build(blocks: &[Block]) -> Built {
    let (mut body, mut text, mut charts) = (String::new(), String::new(), Vec::new());
    let (mut rels, mut types, mut parts) = (String::new(), String::new(), Vec::<(String, Vec<u8>)>::new());
    let mut para = |items: &[Item], body: &mut String| {
        body.push_str("<w:p>");
        for it in items {
            let n = charts.len() + text.len() + 1;
            match it {
                Item::Word => {
                    let w = format!("[w{n}]");
                    body.push_str(&format!("<w:r><w:t>{w}</w:t></w:r>"));
                    text.push_str(&w);
                }
                Item::Classic | Item::Modern { .. } => {
                    let workbook = format!("PK\u{3}\u{4} workbook {n}").into_bytes();
                    let (modern, layout) = match it {
                        Item::Modern { layout, .. } => (true, LAYOUTS[*layout].to_string()),
                        _ => (false, "barChart".to_string()),
                    };
                    let (dir_kind, part, ct) = if modern {
                        (
                            "http://schemas.microsoft.com/office/2014/relationships/chartEx",
                            format!("charts/chartEx{n}.xml"),
                            "application/vnd.ms-office.chartex+xml",
                        )
                    } else {
                        (
                            "http://schemas.openxmlformats.org/officeDocument/2006/relationships/chart",
                            format!("charts/chart{n}.xml"),
                            "application/vnd.openxmlformats-officedocument.drawingml.chart+xml",
                        )
                    };
                    rels.push_str(&format!(r#"<Relationship Id="rIdC{n}" Type="{dir_kind}" Target="{part}"/>"#));
                    types.push_str(&format!(r#"<Override PartName="/word/{part}" ContentType="{ct}"/>"#));
                    let xml = if modern {
                        format!(
                            r#"<cx:chartSpace xmlns:cx="{CX_NS}" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><cx:chartData><cx:externalData r:id="rId1" cx:autoUpdate="0"/></cx:chartData><cx:chart><cx:plotArea><cx:plotAreaRegion><cx:series layoutId="{layout}"/></cx:plotAreaRegion></cx:plotArea></cx:chart></cx:chartSpace>"#
                        )
                    } else {
                        format!(
                            r#"<c:chartSpace xmlns:c="{C_NS}" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><c:chart><c:plotArea><c:{layout}><c:ser><c:val><c:numLit><c:ptCount val="1"/><c:pt idx="0"><c:v>1</c:v></c:pt></c:numLit></c:val></c:ser></c:{layout}></c:plotArea></c:chart><c:externalData r:id="rId1"><c:autoUpdate val="0"/></c:externalData></c:chartSpace>"#
                        )
                    };
                    let (dir, file) = part.rsplit_once('/').unwrap();
                    parts.push((format!("word/{part}"), xml.into_bytes()));
                    parts.push((
                        format!("word/{dir}/_rels/{file}.rels"),
                        format!(r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/package" Target="../embeddings/Workbook{n}.xlsx"/></Relationships>"#).into_bytes(),
                    ));
                    parts.push((format!("word/embeddings/Workbook{n}.xlsx"), workbook.clone()));
                    let f = frame(n);
                    let fallback = match it {
                        Item::Classic => {
                            body.push_str(&format!(
                                r#"<w:r><w:drawing>{f}<a:graphic><a:graphicData uri="{C_NS}"><c:chart xmlns:c="{C_NS}" r:id="rIdC{n}"/></a:graphicData></a:graphic></wp:inline></w:drawing></w:r>"#
                            ));
                            None
                        }
                        Item::Modern { fallback, cx1, .. } => {
                            let words = format!("{{fallback {n}}}");
                            let (fb_xml, fb_text) = match fallback {
                                Fallback::Picture => {
                                    rels.push_str(&format!(r#"<Relationship Id="rIdP{n}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/image{n}.png"/>"#));
                                    parts.push((format!("word/media/image{n}.png"), format!("picture {n}").into_bytes()));
                                    (
                                        format!(
                                            r#"<mc:Fallback><w:drawing>{f}<a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:pic><pic:nvPicPr><pic:cNvPr id="{n}" name="Chart {n}"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:blip r:embed="rIdP{n}"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill><pic:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="2743200" cy="1371600"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></pic:spPr></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></mc:Fallback>"#
                                        ),
                                        String::new(),
                                    )
                                }
                                Fallback::Text => (format!("<mc:Fallback><w:t>{words}</w:t></mc:Fallback>"), words),
                                Fallback::Run => (format!("<mc:Fallback><w:r><w:rPr><w:i/></w:rPr><w:t>{words}</w:t></w:r></mc:Fallback>"), words),
                                Fallback::None => (String::new(), String::new()),
                            };
                            let (prefix, ns) = if *cx1 { ("cx1", CX1_NS) } else { ("cx", CX_NS) };
                            body.push_str(&format!(
                                r#"<w:r><mc:AlternateContent><mc:Choice xmlns:{prefix}="{ns}" Requires="{prefix}"><w:drawing>{f}<a:graphic><a:graphicData uri="{CX_NS}"><cx:chart xmlns:cx="{CX_NS}" r:id="rIdC{n}"/></a:graphicData></a:graphic></wp:inline></w:drawing></mc:Choice>{fb_xml}</mc:AlternateContent></w:r>"#
                            ));
                            Some((*fallback, fb_text))
                        }
                        Item::Word => None,
                    };
                    charts.push(Chart { modern, layout, workbook, fallback });
                }
            }
        }
        body.push_str("</w:p>");
    };
    for b in blocks {
        match b {
            Block::Para(items) => para(items, &mut body),
            Block::Table(cells) => {
                body.push_str(r#"<w:tbl><w:tblGrid>"#);
                for _ in cells {
                    body.push_str(r#"<w:gridCol w:w="4000"/>"#);
                }
                body.push_str("</w:tblGrid><w:tr>");
                for c in cells {
                    body.push_str(r#"<w:tc><w:tcPr><w:tcW w:w="4000" w:type="dxa"/></w:tcPr>"#);
                    para(c, &mut body);
                    body.push_str("</w:tc>");
                }
                body.push_str("</w:tr></w:tbl>");
            }
        }
    }
    let doc = format!(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document {W_NS}><w:body>{body}<w:p/></w:body></w:document>"#);
    let rels = format!(r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">{rels}</Relationships>"#);
    let types = format!(
        r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Default Extension="png" ContentType="image/png"/><Default Extension="xlsx" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>{types}</Types>"#
    );
    let mut entries: Vec<(String, Vec<u8>)> = vec![
        ("[Content_Types].xml".into(), types.into_bytes()),
        ("_rels/.rels".into(), ROOT_RELS.as_bytes().to_vec()),
        ("word/document.xml".into(), doc.into_bytes()),
        ("word/_rels/document.xml.rels".into(), rels.into_bytes()),
    ];
    entries.extend(parts);
    Built { bytes: zip(&entries), text, charts }
}

fn zip(entries: &[(String, Vec<u8>)]) -> Vec<u8> {
    let mut zw = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, bytes) in entries {
        zw.start_file(name.as_str(), zip::write::SimpleFileOptions::default()).unwrap();
        zw.write_all(bytes).unwrap();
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

/// Relationship id -> package part (internal targets only) of the part `part`.
fn rels_of(files: &BTreeMap<String, Vec<u8>>, part: &str) -> BTreeMap<String, String> {
    let (dir, file) = part.rsplit_once('/').unwrap_or(("", part));
    let Some(x) = files.get(&format!("{dir}/_rels/{file}.rels")) else { return BTreeMap::new() };
    let x = String::from_utf8_lossy(x);
    let attr = |r: &str, a: &str| r.split(&format!(" {a}=\"")).nth(1).and_then(|s| s.split('"').next()).map(str::to_string);
    let mut out = BTreeMap::new();
    for r in x.split("<Relationship ").skip(1).map(|r| format!(" {}", r.split('>').next().unwrap_or(""))) {
        if attr(&r, "TargetMode").as_deref() == Some("External") {
            continue;
        }
        if let (Some(id), Some(t)) = (attr(&r, "Id"), attr(&r, "Target")) {
            let mut segs: Vec<&str> = if t.starts_with('/') { Vec::new() } else { dir.split('/').filter(|s| !s.is_empty()).collect() };
            for s in t.split('/') {
                match s {
                    ".." => {
                        segs.pop();
                    }
                    "" | "." => {}
                    s => segs.push(s),
                }
            }
            out.insert(id, segs.join("/"));
        }
    }
    out
}

/// The text of every `w:t`, in order, leaving out what is inside `mc:Fallback`.
fn body_text(doc: &str) -> String {
    let mut out = String::new();
    let mut rest = doc;
    while let Some(i) = rest.find("<mc:Fallback") {
        out.push_str(&texts(&rest[..i]));
        rest = rest[i..].split_once("</mc:Fallback>").map_or("", |(_, r)| r);
    }
    out.push_str(&texts(rest));
    out
}

fn texts(s: &str) -> String {
    s.split("<w:t").skip(1).filter(|t| t.starts_with('>') || t.starts_with(' ')).filter_map(|t| t.split_once('>')?.1.split("</w:t>").next()).collect()
}

/// The charts a written package holds, in document order, read back from its parts.
fn charts_in(files: &BTreeMap<String, Vec<u8>>) -> Result<Vec<Chart>, String> {
    let doc = String::from_utf8_lossy(files.get("word/document.xml").ok_or("no document part")?).to_string();
    let rels = rels_of(files, "word/document.xml");
    let mut out = Vec::new();
    // Each chart reference, with the alternate content it sits in.
    let mut pos = 0;
    while let Some(i) = [doc[pos..].find("<c:chart "), doc[pos..].find("<cx:chart ")].into_iter().flatten().min() {
        let at = pos + i;
        let tag = &doc[at..at + doc[at..].find('>').ok_or("open tag")?];
        let modern = tag.starts_with("<cx:");
        let id = tag.split(" r:id=\"").nth(1).and_then(|s| s.split('"').next()).ok_or(format!("no r:id: {tag}"))?;
        let part = rels.get(id).ok_or(format!("no relationship {id}"))?;
        let xml = String::from_utf8_lossy(files.get(part).ok_or(format!("no part {part}"))?).to_string();
        if !xml.contains(if modern { "<cx:chartSpace" } else { "<c:chartSpace" }) {
            return Err(format!("{part} is not a chart"));
        }
        let layout = if modern {
            xml.split("layoutId=\"").nth(1).and_then(|s| s.split('"').next()).unwrap_or("").to_string()
        } else {
            xml.split("<c:plotArea><c:").nth(1).and_then(|s| s.split(['>', ' ']).next()).unwrap_or("").to_string()
        };
        let wb = rels_of(files, part).get("rId1").cloned().ok_or(format!("{part} lost its workbook relationship"))?;
        let workbook = files.get(&wb).cloned().ok_or(format!("{part}: workbook {wb} missing"))?;
        let fallback = if modern {
            let ac_start = doc[..at].rfind("<mc:AlternateContent").ok_or("Office 2016 chart outside mc:AlternateContent")?;
            let ac_end = at + doc[at..].find("</mc:AlternateContent>").ok_or("unclosed mc:AlternateContent")?;
            let ac = &doc[ac_start..ac_end];
            let choice = ac.find("<mc:Choice").ok_or("no mc:Choice")?;
            if !(choice < at - ac_start && ac[choice..].find("</mc:Choice>").is_some_and(|e| choice + e > at - ac_start)) {
                return Err("the chart is not inside its mc:Choice".into());
            }
            Some(match ac.split_once("<mc:Fallback").map(|(_, f)| f.split_once('>').map_or("", |(_, f)| f)) {
                None => (Fallback::None, String::new()),
                Some(f) if f.contains("<w:r>") || f.contains("<w:r ") => return Err(format!("a run inside the chart's run: {ac}")),
                Some(f) if f.contains("<pic:pic") => (Fallback::Picture, String::new()),
                Some(f) => (Fallback::Text, texts(f)),
            })
        } else {
            None
        };
        out.push(Chart { modern, layout, workbook, fallback });
        pos = at + tag.len();
    }
    Ok(out)
}

fn check(case: &Built, files: &BTreeMap<String, Vec<u8>>) -> Result<(), String> {
    let doc = String::from_utf8_lossy(&files["word/document.xml"]).to_string();
    let got = body_text(&doc);
    if got != case.text {
        return Err(format!("text changed: {:?} -> {got:?}", case.text));
    }
    // A run fallback is written as text: same words, no run (checked in `charts_in`).
    let want: Vec<Chart> = case
        .charts
        .iter()
        .cloned()
        .map(|mut c| {
            if let Some((Fallback::Run, t)) = &c.fallback {
                c.fallback = Some((Fallback::Text, t.clone()));
            }
            c
        })
        .collect();
    let got = charts_in(files)?;
    if got != want {
        return Err(format!("charts changed:\n want {want:?}\n  got {got:?}"));
    }
    Ok(())
}

proptest! {
    /// Every chart keeps its part and its own workbook through two saves; each Office 2016 chart
    /// stays in its `mc:Choice` and keeps the kind and words of its fallback (a run's words
    /// written without the run); the text outside fallbacks doesn't change.
    #[test]
    fn charts_and_their_fallbacks_survive_two_saves(blocks in blocks()) {
        let case = build(&blocks);
        let mut d = craft_docx::read(&case.bytes).map_err(|e| TestCaseError::fail(format!("{e:?}")))?;
        for save in 1..=2 {
            let out = craft_docx::write(&d).map_err(|e| TestCaseError::fail(format!("{e:?}")))?;
            let files = unzip(&out);
            check(&case, &files).map_err(|e| TestCaseError::fail(format!("save {save}: {e}")))?;
            d = craft_docx::read(&out).map_err(|e| TestCaseError::fail(format!("{e:?}")))?;
        }
    }
}
