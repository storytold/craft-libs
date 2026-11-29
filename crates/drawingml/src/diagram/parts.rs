//! SmartArt (DrawingML diagrams): the outline ⇄ the data model, and the layout, quick style and
//! colour definitions written for the layout kinds of [`crate::diagram::Diagram`].
//!
//! A diagram's data part holds its points (`dgm:pt`: the document, one per node, and the
//! transitions PowerPoint pairs with each link) and its links (`dgm:cxn` of type `parOf`, parent →
//! child, ordered by `srcOrd`). The outline is that tree flattened depth first.

use std::collections::HashMap;

use crate::diagram::{Diagram, DiagramNode};
use crate::style::ColorRef;

use craft_xml::{El, Local, Writer, value};

use crate::xmlx::{A, TagExt};

pub const NS_DGM: &str = "http://schemas.openxmlformats.org/drawingml/2006/diagram";
pub const NS_DSP: &str = "http://schemas.microsoft.com/office/drawing/2008/diagram";
pub const CT_DATA: &str = "application/vnd.openxmlformats-officedocument.drawingml.diagramData+xml";
pub const CT_LAYOUT: &str = "application/vnd.openxmlformats-officedocument.drawingml.diagramLayout+xml";
pub const CT_STYLE: &str = "application/vnd.openxmlformats-officedocument.drawingml.diagramStyle+xml";
pub const CT_COLORS: &str = "application/vnd.openxmlformats-officedocument.drawingml.diagramColors+xml";
pub const CT_DRAWING: &str = "application/vnd.ms-office.drawingml.diagramDrawing+xml";
pub const RT_DRAWING: &str = "http://schemas.microsoft.com/office/2007/relationships/diagramDrawing";
const QS_BASE: &str = "urn:microsoft.com/office/officeart/2005/8/quickstyle/";
const CS_BASE: &str = "urn:microsoft.com/office/officeart/2005/8/colors/";

/// PowerPoint's quick style for a SmartArt Style.
pub fn qs_id(style: &str) -> String {
    let s = match style {
        "subtle" => "simple3",
        "intense" => "simple5",
        "outline" => "simple4",
        "polished" => "3d1",
        "inset" => "3d2",
        "cartoon" => "3d3",
        "powder" => "3d4",
        "brick" => "3d5",
        _ => "simple1",
    };
    format!("{QS_BASE}{s}")
}

/// The SmartArt Style closest to a quick style id.
pub fn style_for(qs: &str) -> &'static str {
    match qs.rsplit('/').next().unwrap_or("") {
        "simple1" | "" => "",
        "simple4" => "outline",
        "3d1" => "polished",
        "3d2" => "inset",
        "3d3" => "cartoon",
        "3d4" => "powder",
        "3d5" => "brick",
        "simple2" | "simple3" => "subtle",
        _ => "intense",
    }
}

/// PowerPoint's colour definition for Change Colors.
pub fn cs_id(colors: &str) -> String {
    if let Some(a @ 2..=5) = colors.strip_prefix("range").and_then(|r| r.get(..1)).and_then(|n| n.parse::<u8>().ok()) {
        return format!("{CS_BASE}colorful{a}");
    }
    let grad = colors.ends_with("Grad");
    match colors.strip_prefix("accent").and_then(|r| r.get(..1)).and_then(|n| n.parse::<u8>().ok()) {
        Some(n @ 1..=6) => format!("{CS_BASE}accent{n}_{}", if grad { 3 } else { 2 }),
        _ => format!("{CS_BASE}colorful1"),
    }
}

/// The accents a Change Colors choice fills shapes with, in turn.
fn fill_accents(colors: &str) -> Vec<String> {
    if let Some(a @ 2..=5) = colors.strip_prefix("range").and_then(|r| r.get(..1)).and_then(|n| n.parse::<u8>().ok()) {
        return vec![format!("accent{a}"), format!("accent{}", a + 1)];
    }
    match colors.strip_prefix("accent").and_then(|r| r.get(..1)).and_then(|n| n.parse::<u8>().ok()) {
        Some(n @ 1..=6) => vec![format!("accent{n}")],
        _ => (1..=6).map(|k| format!("accent{k}")).collect(),
    }
}

/// Change Colors from a colour definition id: `accentN_…` keeps accent N, anything else is colourful.
pub fn colors_for(cs: &str) -> String {
    let last = cs.rsplit('/').next().unwrap_or("");
    if let Some(a @ 2..=5) = last.strip_prefix("colorful").and_then(|n| n.parse::<u8>().ok()) {
        return format!("range{a}{}", a + 1);
    }
    let mut parts = last.strip_prefix("accent").unwrap_or("").split('_');
    match (parts.next().and_then(|n| n.parse::<u8>().ok()), parts.next()) {
        (Some(n @ 1..=6), Some("3" | "4" | "5")) => format!("accent{n}Grad"),
        (Some(n @ 1..=6), _) => format!("accent{n}"),
        _ => String::new(),
    }
}
/// Most nodes read from one diagram.
const MAX_NODES: usize = 2000;

/// PowerPoint's built-in layout a layout `kind` is written as.
pub fn layout_id(kind: &str) -> &'static str {
    match kind {
        "blockList" => "urn:microsoft.com/office/officeart/2005/8/layout/default",
        "hBulletList" => "urn:microsoft.com/office/officeart/2005/8/layout/hList1",
        "process" => "urn:microsoft.com/office/officeart/2005/8/layout/process1",
        "chevron" => "urn:microsoft.com/office/officeart/2005/8/layout/chevron1",
        "verticalProcess" => "urn:microsoft.com/office/officeart/2005/8/layout/process2",
        "stepUp" => "urn:microsoft.com/office/officeart/2009/3/layout/StepUpProcess",
        "cycle" => "urn:microsoft.com/office/officeart/2005/8/layout/cycle2",
        "blockCycle" => "urn:microsoft.com/office/officeart/2005/8/layout/cycle5",
        "radial" => "urn:microsoft.com/office/officeart/2005/8/layout/radial1",
        "hierarchy" => "urn:microsoft.com/office/officeart/2005/8/layout/hierarchy1",
        "pyramid" => "urn:microsoft.com/office/officeart/2005/8/layout/pyramid1",
        "invertedPyramid" => "urn:microsoft.com/office/officeart/2005/8/layout/pyramid3",
        "matrix" => "urn:microsoft.com/office/officeart/2005/8/layout/matrix3",
        "titledMatrix" => "urn:microsoft.com/office/officeart/2005/8/layout/matrix1",
        "pictureList" => "urn:microsoft.com/office/officeart/2005/8/layout/vList4",
        "pictureCaption" => "urn:microsoft.com/office/officeart/2005/8/layout/pList1",
        "pictureProcess" => "urn:microsoft.com/office/officeart/2005/8/layout/hProcess10",
        "pictureHList" => "urn:microsoft.com/office/officeart/2005/8/layout/pList2",
        "timeline" => "urn:microsoft.com/office/officeart/2005/8/layout/hProcess11",
        "venn" => "urn:microsoft.com/office/officeart/2005/8/layout/venn1",
        "target" => "urn:microsoft.com/office/officeart/2005/8/layout/target1",
        "textCycle" => "urn:microsoft.com/office/officeart/2005/8/layout/cycle1",
        "continuousCycle" => "urn:microsoft.com/office/officeart/2005/8/layout/cycle3",
        "horizontalHierarchy" => "urn:microsoft.com/office/officeart/2005/8/layout/hierarchy2",
        "gridMatrix" => "urn:microsoft.com/office/officeart/2005/8/layout/matrix2",
        "gear" => "urn:microsoft.com/office/officeart/2005/8/layout/gear1",
        "funnel" => "urn:microsoft.com/office/officeart/2005/8/layout/funnel1",
        "segmentedCycle" => "urn:microsoft.com/office/officeart/2005/8/layout/cycle8",
        "multidirectionalCycle" => "urn:microsoft.com/office/officeart/2005/8/layout/cycle7",
        "orgChart" => "urn:microsoft.com/office/officeart/2005/8/layout/orgChart1",
        "halfCircleOrgChart" => "urn:microsoft.com/office/officeart/2008/layout/HalfCircleOrganizationChart",
        "nameTitleOrgChart" => "urn:microsoft.com/office/officeart/2008/layout/NameandTitleOrganizationalChart",
        "verticalBoxList" => "urn:microsoft.com/office/officeart/2005/8/layout/list1",
        "trapezoidList" => "urn:microsoft.com/office/officeart/2005/8/layout/hList6",
        "tableList" => "urn:microsoft.com/office/officeart/2005/8/layout/hList3",
        "accentProcess" => "urn:microsoft.com/office/officeart/2005/8/layout/process3",
        "continuousBlockProcess" => "urn:microsoft.com/office/officeart/2005/8/layout/hProcess9",
        "bendingProcess" => "urn:microsoft.com/office/officeart/2005/8/layout/process5",
        "linearVenn" => "urn:microsoft.com/office/officeart/2005/8/layout/venn3",
        "stackedVenn" => "urn:microsoft.com/office/officeart/2005/8/layout/venn2",
        "nestedTarget" => "urn:microsoft.com/office/officeart/2005/8/layout/target2",
        "cycleMatrix" => "urn:microsoft.com/office/officeart/2005/8/layout/cycle4",
        "segmentedPyramid" => "urn:microsoft.com/office/officeart/2005/8/layout/pyramid4",
        "pie" => "urn:microsoft.com/office/officeart/2005/8/layout/chart3",
        _ => "urn:microsoft.com/office/officeart/2005/8/layout/vList2",
    }
}

/// The layout `kind` closest to a PowerPoint layout (by its id and category).
pub fn kind_for(layout_id: &str, category: &str) -> &'static str {
    let last = layout_id.rsplit('/').next().unwrap_or("").to_ascii_lowercase();
    // Writers before Picture Accent Process got its own id wrote it as pList2 (Horizontal
    // Picture List) with its own layout part in the process category; PowerPoint's pList2 is a list.
    if last == "plist2" && category.eq_ignore_ascii_case("process") {
        return "pictureProcess";
    }
    // Exact ids first: the layouts written here, and their closest siblings.
    for k in [
        "blockList",
        "hBulletList",
        "process",
        "chevron",
        "verticalProcess",
        "stepUp",
        "cycle",
        "blockCycle",
        "radial",
        "hierarchy",
        "pyramid",
        "invertedPyramid",
        "matrix",
        "titledMatrix",
        "pictureList",
        "pictureCaption",
        "pictureProcess",
        "pictureHList",
        "timeline",
        "venn",
        "target",
        "textCycle",
        "continuousCycle",
        "horizontalHierarchy",
        "gridMatrix",
        "gear",
        "funnel",
        "segmentedCycle",
        "multidirectionalCycle",
        "orgChart",
        "halfCircleOrgChart",
        "nameTitleOrgChart",
        "verticalBoxList",
        "trapezoidList",
        "tableList",
        "accentProcess",
        "continuousBlockProcess",
        "bendingProcess",
        "linearVenn",
        "stackedVenn",
        "nestedTarget",
        "cycleMatrix",
        "segmentedPyramid",
        "pie",
        "list",
    ] {
        if layout_id == layout_id_of(k) {
            return k;
        }
    }
    let s = format!("{last} {}", category.to_ascii_lowercase());
    if s.contains("gear") {
        "gear"
    } else if s.contains("funnel") {
        "funnel"
    } else if s.contains("venn") {
        "venn"
    } else if s.contains("target") {
        "target"
    } else if s.contains("timeline") {
        "timeline"
    } else if s.contains("nameandtitle") {
        "nameTitleOrgChart"
    } else if s.contains("orgchart") || s.contains("organizationchart") || s.contains("organizationalchart") {
        "orgChart"
    } else if s.contains("hierarchy") {
        "hierarchy"
    } else if s.contains("radial") {
        "radial"
    } else if s.contains("cycle") {
        "cycle"
    } else if s.contains("pyramid") {
        "pyramid"
    } else if s.contains("matrix") {
        "matrix"
    } else if s.contains("chevron") {
        "chevron"
    } else if s.contains("process") || s.contains("arrow") {
        "process"
    } else if last == "default" {
        "blockList"
    } else if last.starts_with("hlist") {
        "hBulletList"
    } else {
        "list"
    }
}

fn layout_id_of(kind: &str) -> &'static str {
    layout_id(kind)
}

fn category(kind: &str) -> &'static str {
    match kind {
        "process"
        | "chevron"
        | "verticalProcess"
        | "stepUp"
        | "pictureProcess"
        | "timeline"
        | "gear"
        | "funnel"
        | "accentProcess"
        | "continuousBlockProcess"
        | "bendingProcess" => "process",
        "venn" | "target" | "linearVenn" | "stackedVenn" | "nestedTarget" => "relationship",
        "cycle" | "blockCycle" | "radial" | "textCycle" | "continuousCycle" | "segmentedCycle" | "multidirectionalCycle" | "cycleMatrix" | "pie" => {
            "cycle"
        }
        "hierarchy" | "horizontalHierarchy" | "orgChart" | "halfCircleOrgChart" | "nameTitleOrgChart" => "hierarchy",
        "pyramid" | "invertedPyramid" | "segmentedPyramid" => "pyramid",
        "matrix" | "titledMatrix" | "gridMatrix" => "matrix",
        _ => "list",
    }
}

/// A model id, stable for a given diagram (`seed`) and point number.
fn guid(seed: u32, n: usize) -> String {
    format!("{{{seed:08X}-D1A6-4C0A-9E5B-{n:012X}}}")
}

/// A point's text. `d` is the diagram for a node's own text, whose runs carry the size and colour
/// set for every node (`Diagram::font_size`, `Diagram::text_color`); None for the other points.
fn text(w: &mut Writer, t: &str, d: Option<&Diagram>) {
    w.open("dgm:t", &[]);
    w.empty("a:bodyPr", &[]);
    w.empty("a:lstStyle", &[]);
    w.open("a:p", &[]);
    // ST_TextFontSize: hundredths of a point, 1 to 4000 pt.
    let sz = d.and_then(|d| d.font_size).filter(|v| v.is_finite()).map(|v| (v * 100.0).round().clamp(100.0, 400_000.0));
    let tag = if t.is_empty() {
        "a:endParaRPr"
    } else {
        w.open("a:r", &[]);
        "a:rPr"
    };
    let pr = w.tag(tag).attr("lang", "en-US").attr_opt("sz", sz);
    match d.and_then(|d| d.text_color.as_ref()) {
        Some(c) => {
            pr.open();
            crate::write::solid(w, c);
            w.close();
        }
        None => pr.empty(),
    }
    if !t.is_empty() {
        w.leaf("a:t", &[], t);
        w.close();
    }
    w.close();
    w.close();
}

/// The runs and fields of a paragraph that carry text: what [`outline`] reads (line breaks and
/// empty runs carry none).
fn text_carriers(p: &El) -> Vec<&El> {
    p.elements().filter(|e| (e.is(Local("r")) || e.is(Local("fld"))) && e.child(Local("t")).is_some_and(|t| !t.text().is_empty())).collect()
}

/// The size and colour every node's text shares in a data part ([`text_size`], [`text_color`]):
/// each from every run and field that carries text in the paragraphs [`outline`] keeps, or from
/// the paragraph ends of a node with no text, and only when all of them agree.
fn text_look(data: &El) -> (Option<f64>, Option<ColorRef>) {
    let Some(pts) = data.child(Local("ptLst")) else { return (None, None) };
    let custom = |pr: Option<&El>| pr.and_then(|p| p.attr_local("custT")).is_some_and(|v| v == "1" || v == "true");
    let mut marked = true;
    let mut sizes = vec![];
    let mut colors = vec![];
    for pt in pts.children(Local("pt")).take(MAX_NODES * 4) {
        if !matches!(pt.attr_local("type").unwrap_or("node"), "node" | "asst") {
            continue;
        }
        let Some(t) = pt.child(Local("t")) else { return (None, None) };
        let paras: Vec<&El> = t.children(Local("p")).collect();
        if paras.is_empty() {
            return (None, None);
        }
        marked &= custom(pt.child(Local("prSet")));
        // `outline` drops paragraphs whose text is blank.
        let kept: Vec<&El> = paras
            .iter()
            .copied()
            .filter(|p| !text_carriers(p).iter().filter_map(|r| r.child(Local("t"))).map(|t| t.text()).collect::<String>().trim().is_empty())
            .collect();
        // A run without `a:rPr` inherits its size and colour, so it counts as unsized and uncoloured.
        let rprs: Vec<Option<&El>> = if kept.is_empty() {
            // A whitespace-only node is styled runs with no paragraph end mark, and every one of
            // them counts; a paragraph with no run at all has only its end mark.
            paras
                .iter()
                .flat_map(|p| match text_carriers(p) {
                    runs if runs.is_empty() => vec![p.child(Local("endParaRPr"))],
                    runs => runs.into_iter().map(|r| r.child(Local("rPr"))).collect(),
                })
                .collect()
        } else {
            kept.iter().flat_map(|p| text_carriers(p)).map(|r| r.child(Local("rPr"))).collect()
        };
        for r in rprs {
            sizes.push(r.and_then(|r| r.attr_f64("sz")).map(|v| v / 100.0).filter(|v| (1.0..=4000.0).contains(v)));
            colors.push(r.and_then(|r| r.child(Local("solidFill"))).and_then(crate::read::color));
        }
    }
    fn uniform<T: PartialEq + Clone>(v: &[Option<T>]) -> Option<T> {
        let first = v.first()?.clone()?;
        v.iter().all(|x| x.as_ref() == Some(&first)).then_some(first)
    }
    (if marked { uniform(&sizes) } else { None }, uniform(&colors))
}

/// The size (points) set for every node's text in a data part, as [`data_xml`] writes it: from
/// every run and field that carries text in the paragraphs [`outline`] keeps, or from the paragraph
/// ends of a node with no text, and only when all of them agree. Line breaks and the end marks of
/// paragraphs with text do not count. Sizes that agree are a set size only where the text is marked
/// customised (`custT` on the node's own properties, ECMA-376 21.4.3.4, where PowerPoint writes it):
/// without the mark, layout still sizes the text, so the graphic stays automatic. The mark on a
/// presentation point is about that shape's own text, so it does not count.
pub fn text_size(data: &El) -> Option<f64> {
    text_look(data).0
}

/// The colour set for every node's text in a data part, as [`data_xml`] writes it: read like
/// [`text_size`], from the same runs and paragraph ends, but on its own, so nodes of different
/// sizes keep the colour they share. It needs no customised-text mark.
pub fn text_color(data: &El) -> Option<ColorRef> {
    text_look(data).1
}

/// `ppt/diagrams/dataN.xml` for the outline. `drawing_rel` is the slide's relationship id of the
/// cached drawing; `pics` the data part's relationship ids of node pictures, by node index.
pub fn data_xml(d: &Diagram, seed: u32, drawing_rel: &str, pics: &[(usize, String)]) -> Vec<u8> {
    let lo = if d.layout_id.is_empty() { layout_id(&d.kind).to_string() } else { d.layout_id.clone() };
    let mut w = Writer::document();
    w.tag("dgm:dataModel").attr("xmlns:dgm", NS_DGM).attr("xmlns:a", crate::ns::NS_A).attr("xmlns:r", crate::ns::NS_R).open();
    w.open("dgm:ptLst", &[]);
    let doc = guid(seed, 0);
    w.tag("dgm:pt").attr("modelId", &doc).attr("type", "doc").open();
    w.tag("dgm:prSet")
        .attr("loTypeId", &lo)
        .attr("loCatId", category(&d.kind))
        .attr("qsTypeId", qs_id(&d.style))
        .attr("qsCatId", "simple")
        .attr("csTypeId", cs_id(&d.colors))
        .attr("csCatId", if d.colors.starts_with("accent") { d.colors.as_str() } else { "colorful" })
        .attr("phldr", "1")
        .empty();
    w.empty("dgm:spPr", &[]);
    text(&mut w, "", None);
    w.close();
    // Node k: model id 1 + 3k; its link's parent and sibling transitions 2 + 3k and 3 + 3k.
    let node = |k: usize| guid(seed, 1 + 3 * k);
    let sized = d.font_size.is_some_and(|v| v.is_finite());
    for (k, n) in d.nodes.iter().enumerate() {
        let mut a = A::new().a("modelId", node(k));
        if n.assistant {
            a = a.a("type", "asst");
        }
        w.tag("dgm:pt").list(a).open();
        // A set size is customised text (`custT`, ECMA-376 21.4.3.4): the mark that tells a size the
        // user chose from sizes that merely agree.
        w.tag("dgm:prSet").attr("phldrT", "[Text]").attr_opt("custT", sized.then_some("1")).empty();
        w.empty("dgm:spPr", &[]);
        text(&mut w, &n.text, Some(d));
        w.close();
        let cxn = guid(seed, 0x10_0000 + k);
        for (i, ty) in [(2, "parTrans"), (3, "sibTrans")] {
            w.tag("dgm:pt").attr("modelId", guid(seed, i + 3 * k)).attr("type", ty).attr("cxnId", &cxn).open();
            w.empty("dgm:prSet", &[]);
            w.empty("dgm:spPr", &[]);
            text(&mut w, "", None);
            w.close();
        }
    }
    // A node's picture sits on the presentation point of its picture placeholder, as PowerPoint
    // stores it (`presAssocID` names the node, the blip is a relationship of the data part).
    // Name and Title: a node's title is the text of its title box's presentation point.
    for (k, n) in d.nodes.iter().enumerate() {
        if n.title.is_empty() {
            continue;
        }
        w.tag("dgm:pt").attr("modelId", guid(seed, 0x30_0000 + k)).attr("type", "pres").open();
        w.tag("dgm:prSet").attr("presAssocID", node(k)).attr("presName", "titleText1").attr("presStyleLbl", "fgAcc1").attr("custT", "1").empty();
        w.empty("dgm:spPr", &[]);
        text(&mut w, &n.title, None);
        w.close();
    }
    for (k, rid) in pics {
        if *k >= d.nodes.len() {
            continue;
        }
        w.tag("dgm:pt").attr("modelId", guid(seed, 0x20_0000 + k)).attr("type", "pres").open();
        w.tag("dgm:prSet").attr("presAssocID", node(*k)).attr("presName", "Image").attr("presStyleLbl", "fgImgPlace1").empty();
        w.open("dgm:spPr", &[]);
        w.open("a:blipFill", &[]);
        w.tag("a:blip").attr("r:embed", rid.as_str()).empty();
        w.open("a:stretch", &[]);
        w.empty("a:fillRect", &[]);
        w.close();
        w.close();
        w.close();
        w.close();
    }
    w.close();
    w.open("dgm:cxnLst", &[]);
    let mut stack: Vec<(u8, String)> = vec![];
    let mut ords: HashMap<String, usize> = HashMap::new();
    for (k, n) in d.nodes.iter().enumerate() {
        while stack.last().is_some_and(|(l, _)| *l >= n.level) {
            stack.pop();
        }
        let parent = stack.last().map(|(_, id)| id.clone()).unwrap_or_else(|| doc.clone());
        let ord = ords.entry(parent.clone()).or_insert(0);
        w.tag("dgm:cxn")
            .attr("modelId", guid(seed, 0x10_0000 + k))
            .attr("srcId", &parent)
            .attr("destId", node(k))
            .attr("srcOrd", *ord)
            .attr("destOrd", 0)
            .attr("parTransId", guid(seed, 2 + 3 * k))
            .attr("sibTransId", guid(seed, 3 + 3 * k))
            .empty();
        *ord += 1;
        stack.push((n.level, node(k)));
    }
    w.close();
    w.empty("dgm:bg", &[]);
    w.empty("dgm:whole", &[]);
    w.open("dgm:extLst", &[]);
    w.tag("a:ext").attr("uri", "http://schemas.microsoft.com/office/drawing/2008/diagram").open();
    w.tag("dsp:dataModelExt")
        .attr("xmlns:dsp", NS_DSP)
        .attr("relId", drawing_rel)
        .attr("minVer", "http://schemas.openxmlformats.org/drawingml/2006/diagram")
        .empty();
    w.close();
    w.close();
    w.close();
    w.into_bytes()
}

/// The outline of a data part: the `parOf` tree under the document point, depth first, or the data points in `ptLst` order when no `parOf` connections exist.
pub fn outline(data: &El) -> Vec<DiagramNode> {
    outline_ids(data).into_iter().map(|(_, n)| n).collect()
}

/// The relationship ids (of the data part) of node pictures, by node index in [`outline`]: the
/// blip fill of a presentation point associated with the node.
pub fn node_pictures(data: &El) -> Vec<(usize, String)> {
    let ids: HashMap<String, usize> = outline_ids(data).into_iter().enumerate().map(|(k, (id, _))| (id, k)).collect();
    let Some(pts) = data.child(Local("ptLst")) else { return vec![] };
    let mut out: Vec<(usize, String)> = vec![];
    for pt in pts.children(Local("pt")).take(MAX_NODES * 8) {
        if pt.attr_local("type") != Some("pres") {
            continue;
        }
        let Some(k) = pt.child(Local("prSet")).and_then(|p| p.attr_local("presAssocID")).and_then(|a| ids.get(a)) else { continue };
        let Some(rid) = pt
            .child(Local("spPr"))
            .and_then(|s| s.child(Local("blipFill")))
            .and_then(|b| b.child(Local("blip")))
            .and_then(|b| b.attr_local("r:embed"))
        else {
            continue;
        };
        if !out.iter().any(|(j, _)| j == k) {
            out.push((*k, rid.to_string()));
        }
    }
    out
}

/// Extracts diagram outline `(modelId, DiagramNode)` pairs in tree order from a `dgm:dataModel` element.
fn outline_ids(data: &El) -> Vec<(String, DiagramNode)> {
    let Some(pts) = data.child(Local("ptLst")) else { return vec![] };
    let mut texts: HashMap<&str, String> = HashMap::new();
    let mut assistants: std::collections::HashSet<&str> = std::collections::HashSet::new();
    let mut titles: HashMap<&str, String> = HashMap::new();
    let mut pt_order: Vec<&str> = Vec::new();
    let mut doc: Option<&str> = None;
    for pt in pts.children(Local("pt")).take(MAX_NODES * 4) {
        let Some(id) = pt.attr_local("modelId") else { continue };
        match pt.attr_local("type").unwrap_or("node") {
            "doc" => doc = doc.or(Some(id)),
            ty @ ("node" | "asst") => {
                let t = pt.child(Local("t")).map(paragraphs).unwrap_or_default();
                texts.insert(id, t);
                pt_order.push(id);
                if ty == "asst" {
                    assistants.insert(id);
                }
            }
            "pres" => {
                // Name and Title: the title box's own text, on its presentation point.
                let pr = pt.child(Local("prSet"));
                if pr.and_then(|p| p.attr_local("presName")).is_some_and(|n| n.starts_with("titleText"))
                    && let Some(node) = pr.and_then(|p| p.attr_local("presAssocID"))
                    && let Some(t) = pt.child(Local("t")).map(paragraphs).filter(|t| !t.is_empty())
                {
                    titles.insert(node, t);
                }
            }
            _ => {}
        }
    }
    let mut kids: HashMap<&str, Vec<(i64, &str)>> = HashMap::new();
    if let Some(cx) = data.child(Local("cxnLst")) {
        for c in cx.children(Local("cxn")).take(MAX_NODES * 4) {
            if c.attr_local("type").unwrap_or("parOf") != "parOf" {
                continue;
            }
            let (Some(src), Some(dst)) = (c.attr_local("srcId"), c.attr_local("destId")) else { continue };
            if texts.contains_key(dst) {
                kids.entry(src).or_default().push((c.attr_local("srcOrd").and_then(value::to_i64_lossy).unwrap_or(0), dst));
            }
        }
    }
    for v in kids.values_mut() {
        v.sort_by_key(|(o, _)| *o);
    }
    let mut out = vec![];
    let mut seen = std::collections::HashSet::new();
    // Depth first, iteratively; a node reached twice (a cycle in a hostile file) is skipped.
    let mut stack: Vec<(&str, u8)> = doc.and_then(|d| kids.get(d)).map(|v| v.iter().rev().map(|(_, id)| (*id, 0u8)).collect()).unwrap_or_default();
    while let Some((id, level)) = stack.pop() {
        if out.len() >= MAX_NODES || !seen.insert(id) {
            continue;
        }
        out.push((
            id.to_string(),
            DiagramNode {
                text: texts.get(id).cloned().unwrap_or_default(),
                level: level.min(8),
                picture: None,
                assistant: assistants.contains(id),
                title: titles.get(id).cloned().unwrap_or_default(),
            },
        ));
        if let Some(v) = kids.get(id) {
            stack.extend(v.iter().rev().map(|(_, c)| (*c, level.saturating_add(1))));
        }
    }
    if out.is_empty() && kids.is_empty() {
        for id in pt_order {
            if out.len() >= MAX_NODES || !seen.insert(id) {
                continue;
            }
            out.push((
                id.to_string(),
                DiagramNode {
                    text: texts.get(id).cloned().unwrap_or_default(),
                    level: 0,
                    picture: None,
                    assistant: assistants.contains(id),
                    title: titles.get(id).cloned().unwrap_or_default(),
                },
            ));
        }
    }
    out
}

/// A text body's paragraphs joined by spaces.
fn paragraphs(t: &El) -> String {
    t.children(Local("p"))
        .map(|p| p.find_all(Local("t")).map(|e| e.deep_text()).collect::<String>())
        .filter(|s| !s.trim().is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// The layout algorithm and node shape of a layout `kind`.
fn alg(kind: &str) -> (&'static str, Vec<(&'static str, &'static str)>, &'static str) {
    match kind {
        "process" | "stepUp" | "pictureProcess" | "pictureCaption" | "pictureHList" | "timeline" => {
            ("lin", vec![("linDir", "fromL"), ("nodeVertAlign", "mid")], "roundRect")
        }
        "chevron" => ("lin", vec![("linDir", "fromL"), ("nodeVertAlign", "mid")], "chevron"),
        "verticalProcess" => ("lin", vec![("linDir", "fromT"), ("nodeHorzAlign", "ctr")], "roundRect"),
        "cycle"
        | "radial"
        | "venn"
        | "target"
        | "textCycle"
        | "continuousCycle"
        | "gear"
        | "segmentedCycle"
        | "multidirectionalCycle"
        | "cycleMatrix"
        | "pie" => ("cycle", vec![("stAng", "0"), ("spanAng", "360")], "ellipse"),
        "blockCycle" => ("cycle", vec![("stAng", "0"), ("spanAng", "360")], "roundRect"),
        "pyramid" | "invertedPyramid" | "segmentedPyramid" => {
            ("pyra", vec![("linDir", if kind == "pyramid" { "fromT" } else { "fromB" }), ("txDir", "fromT"), ("pyraAcctPos", "bef")], "trapezoid")
        }
        "matrix" | "titledMatrix" | "gridMatrix" | "blockList" => (
            "snake",
            vec![("grDir", "tL"), ("flowDir", "row"), ("contDir", "sameDir"), ("off", "ctr")],
            if kind == "blockList" { "rect" } else { "roundRect" },
        ),
        "hBulletList" => ("lin", vec![("linDir", "fromL"), ("nodeVertAlign", "t")], "roundRect"),
        _ => ("lin", vec![("linDir", "fromT"), ("vertAlign", "mid")], "roundRect"),
    }
}

fn node_layout(w: &mut Writer, shape: &str, bullets: bool) {
    w.tag("dgm:layoutNode").attr("name", "node").open();
    w.open("dgm:varLst", &[]);
    w.tag("dgm:bulletEnabled").attr("val", if bullets { "1" } else { "0" }).empty();
    w.close();
    w.tag("dgm:alg").attr("type", "tx").empty();
    w.tag("dgm:shape").attr("type", shape).attr("r:blip", "").open();
    w.empty("dgm:adjLst", &[]);
    w.close();
    w.tag("dgm:presOf").attr("axis", if bullets { "desOrSelf" } else { "self" }).attr("ptType", "node").empty();
    w.open("dgm:constrLst", &[]);
    for side in ["tMarg", "bMarg", "lMarg", "rMarg"] {
        w.tag("dgm:constr").attr("type", side).attr("refType", "primFontSz").attr("fact", "0.3").empty();
    }
    w.close();
    w.open("dgm:ruleLst", &[]);
    w.tag("dgm:rule").attr("type", "primFontSz").attr("val", "5").attr("fact", "NaN").attr("max", "NaN").empty();
    w.close();
    w.close();
}

fn space(w: &mut Writer) {
    w.tag("dgm:forEach").attr("name", "sibling").attr("axis", "followSib").attr("ptType", "sibTrans").attr("cnt", "1").open();
    w.tag("dgm:layoutNode").attr("name", "space").open();
    w.tag("dgm:alg").attr("type", "sp").empty();
    w.tag("dgm:shape").attr("r:blip", "").open();
    w.empty("dgm:adjLst", &[]);
    w.close();
    w.empty("dgm:presOf", &[]);
    w.empty("dgm:constrLst", &[]);
    w.empty("dgm:ruleLst", &[]);
    w.close();
    w.close();
}

/// `ppt/diagrams/layoutN.xml`: a layout definition for the layout `kind`, under the id of
/// the closest built-in PowerPoint layout.
pub fn layout_xml(kind: &str) -> Vec<u8> {
    let mut w = Writer::document();
    w.tag("dgm:layoutDef")
        .attr("xmlns:dgm", NS_DGM)
        .attr("xmlns:a", crate::ns::NS_A)
        .attr("xmlns:r", crate::ns::NS_R)
        .attr("uniqueId", layout_id(kind))
        .open();
    w.tag("dgm:title").attr("val", "").empty();
    w.tag("dgm:desc").attr("val", "").empty();
    w.open("dgm:catLst", &[]);
    w.tag("dgm:cat").attr("type", category(kind)).attr("pri", "1000").empty();
    w.close();
    w.tag("dgm:layoutNode").attr("name", "diagram").open();
    w.open("dgm:varLst", &[]);
    w.empty("dgm:dir", &[]);
    w.tag("dgm:resizeHandles").attr("val", "exact").empty();
    w.close();
    if matches!(kind, "hierarchy" | "horizontalHierarchy" | "orgChart" | "halfCircleOrgChart" | "nameTitleOrgChart") {
        // Each node over the row of its children, recursively.
        w.tag("dgm:alg").attr("type", "hierChild").empty();
        w.tag("dgm:shape").attr("r:blip", "").open();
        w.empty("dgm:adjLst", &[]);
        w.close();
        w.empty("dgm:presOf", &[]);
        w.empty("dgm:constrLst", &[]);
        w.empty("dgm:ruleLst", &[]);
        w.tag("dgm:forEach").attr("name", "level").attr("axis", "ch").attr("ptType", "node").open();
        w.tag("dgm:layoutNode").attr("name", "hierRoot").open();
        w.tag("dgm:alg").attr("type", "hierRoot").empty();
        w.tag("dgm:shape").attr("r:blip", "").open();
        w.empty("dgm:adjLst", &[]);
        w.close();
        w.empty("dgm:presOf", &[]);
        w.empty("dgm:constrLst", &[]);
        w.empty("dgm:ruleLst", &[]);
        node_layout(&mut w, "roundRect", false);
        w.tag("dgm:layoutNode").attr("name", "hierChild").open();
        w.tag("dgm:alg").attr("type", "hierChild").empty();
        w.tag("dgm:shape").attr("r:blip", "").open();
        w.empty("dgm:adjLst", &[]);
        w.close();
        w.empty("dgm:presOf", &[]);
        w.empty("dgm:constrLst", &[]);
        w.empty("dgm:ruleLst", &[]);
        w.tag("dgm:forEach").attr("name", "repeat").attr("ref", "level").empty();
        w.close();
        w.close();
        w.close();
    } else {
        let (ty, params, shape) = alg(kind);
        w.tag("dgm:alg").attr("type", ty).open();
        for (k, v) in params {
            w.tag("dgm:param").attr("type", k).attr("val", v).empty();
        }
        w.close();
        w.tag("dgm:shape").attr("r:blip", "").open();
        w.empty("dgm:adjLst", &[]);
        w.close();
        w.empty("dgm:presOf", &[]);
        w.open("dgm:constrLst", &[]);
        w.tag("dgm:constr").attr("type", "w").attr("for", "ch").attr("forName", "node").attr("refType", "w").empty();
        w.tag("dgm:constr")
            .attr("type", "h")
            .attr("for", "ch")
            .attr("forName", "node")
            .attr("refType", "w")
            .attr("refFor", "ch")
            .attr("refForName", "node")
            .attr("fact", "0.6")
            .empty();
        w.tag("dgm:constr")
            .attr("type", "w")
            .attr("for", "ch")
            .attr("forName", "space")
            .attr("refType", "w")
            .attr("refFor", "ch")
            .attr("refForName", "node")
            .attr("fact", "0.1")
            .empty();
        w.tag("dgm:constr").attr("type", "primFontSz").attr("for", "ch").attr("forName", "node").attr("op", "equ").attr("val", "65").empty();
        w.close();
        w.empty("dgm:ruleLst", &[]);
        w.tag("dgm:forEach").attr("name", "nodes").attr("axis", "ch").attr("ptType", "node").open();
        node_layout(&mut w, shape, true);
        if !matches!(kind, "cycle" | "blockCycle" | "radial") {
            space(&mut w);
        }
        w.close();
    }
    w.close();
    w.close();
    w.into_bytes()
}

/// The top bevel (preset, width in EMU) of a 3-D SmartArt Style.
fn bevel(style: &str) -> Option<(&'static str, i64)> {
    Some(match style {
        "polished" => ("circle", 76200),
        "inset" => ("relaxedInset", 63500),
        "cartoon" => ("softRound", 50800),
        "powder" => ("convex", 101600),
        "brick" => ("slope", 50800),
        _ => return None,
    })
}

/// `ppt/diagrams/quickStyleN.xml`: flat shapes drawn from the theme's first styles.
pub fn style_xml(style: &str) -> Vec<u8> {
    // Brick Scene looks at the diagram from above and to the side.
    let camera = if style == "brick" { "isometricOffAxis2Top" } else { "orthographicFront" };
    let mut w = Writer::document();
    w.tag("dgm:styleDef").attr("xmlns:dgm", NS_DGM).attr("xmlns:a", crate::ns::NS_A).attr("uniqueId", qs_id(style)).open();
    w.tag("dgm:title").attr("val", "").empty();
    w.tag("dgm:desc").attr("val", "").empty();
    w.open("dgm:catLst", &[]);
    w.tag("dgm:cat").attr("type", if bevel(style).is_some() { "3D" } else { "simple" }).attr("pri", "10100").empty();
    w.close();
    w.open("dgm:scene3d", &[]);
    w.tag("a:camera").attr("prst", camera).empty();
    w.tag("a:lightRig").attr("rig", "threePt").attr("dir", "t").empty();
    w.close();
    w.tag("dgm:styleLbl").attr("name", "node1").open();
    w.open("dgm:scene3d", &[]);
    w.tag("a:camera").attr("prst", camera).empty();
    w.tag("a:lightRig").attr("rig", "threePt").attr("dir", "t").empty();
    w.close();
    match bevel(style) {
        Some((prst, w_emu)) => {
            w.open("dgm:sp3d", &[]);
            w.tag("a:bevelT").attr("w", w_emu.to_string()).attr("h", (w_emu * 3 / 5).to_string()).attr("prst", prst).empty();
            w.close();
        }
        None => w.empty("dgm:sp3d", &[]),
    }
    w.tag("dgm:txPr").empty();
    w.open("dgm:style", &[]);
    for (tag, idx) in [("a:lnRef", "2"), ("a:fillRef", "1"), ("a:effectRef", "0")] {
        w.tag(tag).attr("idx", idx).open();
        w.tag("a:scrgbClr").attr("r", "0").attr("g", "0").attr("b", "0").empty();
        w.close();
    }
    w.tag("a:fontRef").attr("idx", "minor").open();
    w.tag("a:schemeClr").attr("val", "lt1").empty();
    w.close();
    w.close();
    w.close();
    w.close();
    w.into_bytes()
}

/// `ppt/diagrams/colorsN.xml`: accent 1 fills with light text.
pub fn colors_xml(colors: &str) -> Vec<u8> {
    let mut w = Writer::document();
    w.tag("dgm:colorsDef").attr("xmlns:dgm", NS_DGM).attr("xmlns:a", crate::ns::NS_A).attr("uniqueId", cs_id(colors)).open();
    w.tag("dgm:title").attr("val", "").empty();
    w.tag("dgm:desc").attr("val", "").empty();
    let accents = fill_accents(colors);
    let single = accents.len() == 1;
    let cat = if single { accents.first().map(String::as_str).unwrap_or("accent1") } else { "colorful" };
    w.open("dgm:catLst", &[]);
    w.tag("dgm:cat").attr("type", cat).attr("pri", "11200").empty();
    w.close();
    w.tag("dgm:styleLbl").attr("name", "node1").open();
    if colors.ends_with("Grad") {
        // Gradient Range: the accent shaded darker across the shapes.
        w.tag("dgm:fillClrLst").attr("meth", "repeat").open();
        for k in 0..4 {
            w.tag("a:schemeClr").attr("val", cat).open();
            w.tag("a:lumMod").attr("val", (100_000 - k * 15_000).to_string()).empty();
            w.close();
        }
        w.close();
    } else {
        w.tag("dgm:fillClrLst").attr("meth", "repeat").open();
        for a in &accents {
            w.tag("a:schemeClr").attr("val", a.as_str()).empty();
        }
        w.close();
    }
    w.tag("dgm:linClrLst").attr("meth", "repeat").open();
    w.tag("a:schemeClr").attr("val", "lt1").empty();
    w.close();
    w.empty("dgm:effectClrLst", &[]);
    w.empty("dgm:txLinClrLst", &[]);
    w.empty("dgm:txFillClrLst", &[]);
    w.empty("dgm:txEffectClrLst", &[]);
    w.close();
    w.close();
    w.into_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn nodes(v: &[(&str, u8)]) -> Vec<DiagramNode> {
        v.iter().map(|(t, l)| DiagramNode { text: (*t).into(), level: *l, picture: None, assistant: false, title: String::new() }).collect()
    }

    #[test]
    fn outline_survives_the_data_model() {
        let d =
            Diagram { kind: "hierarchy".into(), nodes: nodes(&[("CEO", 0), ("CTO", 1), ("Dev", 2), ("CFO", 1), ("Board", 0)]), ..Default::default() };
        let xml = data_xml(&d, 7, "rId9", &[]);
        let doc = crate::xmlx::parse(&xml).unwrap();
        assert_eq!(outline(&doc), d.nodes);
        let s = String::from_utf8(xml).unwrap();
        assert!(s.contains("hierarchy1") && s.contains("relId=\"rId9\""));
        for x in [
            layout_xml("hierarchy"),
            layout_xml("cycle"),
            style_xml("subtle"),
            colors_xml(""),
            colors_xml("accent3"),
            style_xml("polished"),
            colors_xml("range23"),
            colors_xml("accent6Grad"),
            layout_xml("pictureList"),
        ] {
            assert!(crate::xmlx::parse(&x).is_ok());
        }
    }

    #[test]
    fn assistants_survive_the_data_model() {
        let mut v = nodes(&[("CEO", 0), ("Aide", 1), ("CTO", 1)]);
        v[1].assistant = true;
        v[0].title = "Chief Executive".into();
        let d = Diagram { kind: "orgChart".into(), nodes: v, ..Default::default() };
        let xml = data_xml(&d, 5, "rId1", &[]);
        assert!(String::from_utf8(xml.clone()).unwrap().contains("type=\"asst\""));
        let doc = crate::xmlx::parse(&xml).unwrap();
        assert_eq!(outline(&doc), d.nodes);
    }

    /// The size set for every node is on each node's runs (the paragraph end for an empty node)
    /// and read back only when all the nodes agree.
    #[test]
    fn a_size_for_every_node_survives_the_data_model() {
        let size = |xml: &str| text_size(&crate::xmlx::parse(xml.as_bytes()).unwrap());
        let mut d = Diagram { kind: "process".into(), nodes: nodes(&[("A", 0), ("B", 0), ("", 0)]), ..Default::default() };
        assert_eq!(size(&String::from_utf8(data_xml(&d, 4, "rId1", &[])).unwrap()), None, "automatic");
        d.font_size = Some(18.5);
        let xml = String::from_utf8(data_xml(&d, 4, "rId1", &[])).unwrap();
        assert_eq!(xml.matches("sz=\"1850\"").count(), 3, "{xml}");
        assert_eq!(size(&xml), d.font_size);
        assert_eq!(outline(&crate::xmlx::parse(xml.as_bytes()).unwrap()), d.nodes);
        // The size is marked as customised text; sizes that merely agree, without the mark, leave
        // the graphic automatic.
        assert_eq!(xml.matches("custT=\"1\"").count(), 3, "{xml}");
        let unmarked = xml.replace(" custT=\"1\"", "");
        assert_eq!(size(&unmarked), None);
        assert_eq!(size(&xml.replacen(" custT=\"1\"", "", 1)), None);
        // The mark on a presentation point of a node is about that shape, not the node's text.
        let ids: Vec<&str> = unmarked
            .split("<dgm:pt modelId=\"")
            .skip(1)
            .filter(|p| p.contains("phldrT") && !p.starts_with('<'))
            .filter_map(|p| p.split('"').next())
            .collect();
        let marked: Vec<&str> = ids.iter().copied().filter(|id| unmarked.contains(&format!("<dgm:pt modelId=\"{id}\"><dgm:prSet phldrT"))).collect();
        assert_eq!(marked.len(), 3, "{unmarked}");
        let pres: String = marked
            .iter()
            .map(|id| format!("<dgm:pt modelId=\"{{pres-{id}}}\" type=\"pres\"><dgm:prSet presAssocID=\"{id}\" presName=\"node\" custT=\"1\"/><dgm:spPr/></dgm:pt>"))
            .collect();
        assert_eq!(size(&unmarked.replacen("</dgm:ptLst>", &format!("{pres}</dgm:ptLst>"), 1)), None);
        // Nodes that differ have no size for the whole graphic.
        assert_eq!(size(&xml.replacen("sz=\"1850\"", "sz=\"2000\"", 1)), None);
        // So do runs of one node: a later run at another size is not skipped.
        assert_eq!(size(&xml.replacen("</a:r>", "</a:r><a:r><a:rPr lang=\"en-US\" sz=\"2000\"/><a:t>x</a:t></a:r>", 1)), None);
        // A run with no `a:rPr` inherits its size, so it is unsized too.
        assert_eq!(size(&xml.replacen("</a:r>", "</a:r><a:r><a:t>x</a:t></a:r>", 1)), None);
        // A field counts like a run: unsized, or at another size, it is no shared size.
        let sized = |extra: &str| size(&xml.replacen("</a:r>", &format!("</a:r>{extra}"), 1));
        assert_eq!(sized("<a:fld id=\"{1}\" type=\"x\"><a:t>1</a:t></a:fld>"), None);
        assert_eq!(sized("<a:fld id=\"{1}\" type=\"x\"><a:rPr sz=\"2000\"/><a:t>1</a:t></a:fld>"), None);
        assert_eq!(sized("<a:fld id=\"{1}\" type=\"x\"><a:rPr sz=\"1850\"/><a:t>1</a:t></a:fld>"), Some(18.5));
        // Line breaks, runs with no text and blank paragraphs carry no text (the outline drops
        // them), and the end mark of a paragraph with text is not text: none of them count.
        assert_eq!(sized("<a:br><a:rPr sz=\"2000\"/></a:br>"), Some(18.5));
        assert_eq!(sized("<a:r><a:rPr sz=\"2000\"/><a:t></a:t></a:r>"), Some(18.5));
        assert_eq!(sized("<a:endParaRPr sz=\"2000\"/>"), Some(18.5));
        assert_eq!(sized("</a:p><a:p><a:r><a:rPr sz=\"2000\"/><a:t> </a:t></a:r><a:endParaRPr sz=\"2000\"/>"), Some(18.5));
        // A node of only whitespace keeps its size on its run, with no paragraph end mark.
        let blank = xml.replacen("<a:t>A</a:t>", "<a:t> </a:t>", 1);
        assert_eq!(size(&blank), Some(18.5));
        assert_eq!(size(&blank.replacen("sz=\"1850\"", "sz=\"2000\"", 1)), None);
        // Every run of such a node counts: a second one at another size, or unsized, is no shared size.
        let second = |rpr: &str| size(&blank.replacen("<a:t> </a:t></a:r>", &format!("<a:t> </a:t></a:r><a:r>{rpr}<a:t> </a:t></a:r>"), 1));
        assert_eq!(second("<a:rPr lang=\"en-US\" sz=\"1850\"/>"), Some(18.5));
        assert_eq!(second("<a:rPr lang=\"en-US\" sz=\"2000\"/>"), None);
        assert_eq!(second(""), None);
        // A field alone is the node's text, so its size is the node's.
        let only_field = xml.replacen("<a:r>", "<a:fld id=\"{1}\" type=\"x\">", 1).replacen("</a:r>", "</a:fld>", 1);
        assert_eq!(size(&only_field), Some(18.5));
        assert_eq!(size(&only_field.replacen("sz=\"1850\"", "sz=\"2000\"", 1)), None);
    }

    /// The colour set for every node is inside each node's run properties (the paragraph end for an
    /// empty node) and read back when every run and field with text agrees, whatever the sizes.
    #[test]
    fn a_colour_for_every_node_survives_the_data_model() {
        use crate::color::SchemeSlot;
        use crate::style::ColorRef;
        let color = |xml: &str| text_color(&crate::xmlx::parse(xml.as_bytes()).unwrap());
        let mut d = Diagram { kind: "process".into(), nodes: nodes(&[("A", 0), ("B", 0), ("", 0)]), ..Default::default() };
        assert_eq!(color(&String::from_utf8(data_xml(&d, 4, "rId1", &[])).unwrap()), None, "automatic");
        d.text_color = Some(ColorRef::scheme(SchemeSlot::Accent2));
        let xml = String::from_utf8(data_xml(&d, 4, "rId1", &[])).unwrap();
        assert_eq!(xml.matches("<a:solidFill>").count(), 3, "{xml}");
        assert_eq!(color(&xml), d.text_color);
        assert_eq!(text_size(&crate::xmlx::parse(xml.as_bytes()).unwrap()), None, "a colour alone sets no size");
        assert_eq!(outline(&crate::xmlx::parse(xml.as_bytes()).unwrap()), d.nodes);
        // A run with no `a:rPr`, or with none of its own colour, inherits it: no shared colour.
        assert_eq!(color(&xml.replacen("</a:r>", "</a:r><a:r><a:t>x</a:t></a:r>", 1)), None);
        assert_eq!(color(&xml.replacen("</a:r>", "</a:r><a:r><a:rPr lang=\"en-US\"/><a:t>x</a:t></a:r>", 1)), None);
        // A node in another colour is no shared colour either.
        assert_eq!(color(&xml.replacen("accent2", "accent3", 1)), None);
        // With a size too, each is read on its own: nodes whose sizes differ keep the colour they share.
        d.font_size = Some(18.5);
        let both = String::from_utf8(data_xml(&d, 4, "rId1", &[])).unwrap();
        let doc = crate::xmlx::parse(both.as_bytes()).unwrap();
        assert_eq!((text_size(&doc), text_color(&doc)), (d.font_size, d.text_color.clone()));
        let mixed = crate::xmlx::parse(both.replacen("sz=\"1850\"", "sz=\"2000\"", 1).as_bytes()).unwrap();
        assert_eq!((text_size(&mixed), text_color(&mixed)), (None, d.text_color.clone()));
    }

    #[test]
    fn node_pictures_come_from_presentation_points() {
        let d = Diagram { kind: "pictureList".into(), nodes: nodes(&[("A", 0), ("a", 1), ("B", 0)]), ..Default::default() };
        let xml = data_xml(&d, 3, "rId1", &[(2, "rId7".into()), (9, "rId8".into())]);
        let doc = crate::xmlx::parse(&xml).unwrap();
        assert_eq!(node_pictures(&doc), vec![(2, "rId7".to_string())]);
    }

    #[test]
    fn style_and_colour_ids_round_trip() {
        for st in ["", "subtle", "intense", "outline", "polished", "inset", "cartoon", "powder", "brick"] {
            assert_eq!(style_for(&qs_id(st)), st);
        }
        for c in ["", "range23", "range56", "accent1", "accent4Grad"] {
            assert_eq!(colors_for(&cs_id(c)), c);
        }
        assert!(String::from_utf8(style_xml("cartoon")).unwrap().contains("bevelT"));
        assert!(layout_id("pictureProcess").ends_with("/hProcess10"), "Picture Accent Process");
        assert!(layout_id("pictureHList").ends_with("/pList2"), "Horizontal Picture List");
        // Picture Accent Process as an earlier writer wrote it (pList2, process category).
        assert_eq!(kind_for("urn:microsoft.com/office/officeart/2005/8/layout/pList2", "process"), "pictureProcess");
        assert_eq!(kind_for("urn:microsoft.com/office/officeart/2005/8/layout/pList2", "list"), "pictureHList");
        for k in [
            "pictureList",
            "pictureCaption",
            "pictureProcess",
            "pictureHList",
            "timeline",
            "venn",
            "target",
            "textCycle",
            "continuousCycle",
            "horizontalHierarchy",
            "gridMatrix",
            "gear",
            "funnel",
            "segmentedCycle",
            "multidirectionalCycle",
            "orgChart",
            "halfCircleOrgChart",
            "cycleMatrix",
            "segmentedPyramid",
            "pie",
            "nameTitleOrgChart",
            "verticalBoxList",
            "trapezoidList",
            "tableList",
            "accentProcess",
            "continuousBlockProcess",
            "bendingProcess",
            "linearVenn",
            "stackedVenn",
            "nestedTarget",
        ] {
            assert_eq!(kind_for(layout_id(k), ""), k);
        }
    }

    #[test]
    fn hostile_links_are_bounded() {
        let xml = br#"<dgm:dataModel xmlns:dgm="d"><dgm:ptLst><dgm:pt modelId="0" type="doc"/><dgm:pt modelId="1"><dgm:t><a:p xmlns:a="a"><a:r><a:t>A</a:t></a:r></a:p></dgm:t></dgm:pt><dgm:pt modelId="2"/></dgm:ptLst><dgm:cxnLst><dgm:cxn srcId="0" destId="1"/><dgm:cxn srcId="1" destId="2"/><dgm:cxn srcId="2" destId="1"/><dgm:cxn type="presOf" srcId="0" destId="2"/></dgm:cxnLst></dgm:dataModel>"#;
        let doc = crate::xmlx::parse(xml).unwrap();
        assert_eq!(outline(&doc), nodes(&[("A", 0), ("", 1)]));
        assert_eq!(kind_for("urn:microsoft.com/office/officeart/2005/8/layout/orgChart1", ""), "orgChart");
        assert_eq!(kind_for("urn:x/layout/NameandTitleOrganizationalChart", ""), "nameTitleOrgChart");
        assert_eq!(kind_for("urn:x/layout/chevron2", "process"), "chevron");
        assert_eq!(kind_for("urn:x/layout/hProcess9", "process"), "process");
        assert_eq!(kind_for("urn:x/layout/default", "list"), "blockList");
        assert_eq!(colors_for(&cs_id("accent4")), "accent4");
        assert_eq!(colors_for(&cs_id("")), "");
        assert_eq!(style_for(&qs_id("outline")), "outline");

        let unconnected = br#"<dgm:dataModel xmlns:dgm="d"><dgm:ptLst><dgm:pt modelId="0" type="doc"/><dgm:pt modelId="1" type="node"><dgm:t><a:p xmlns:a="a"><a:r><a:t>Alpha</a:t></a:r></a:p></dgm:t></dgm:pt><dgm:pt modelId="2" type="node"><dgm:t><a:p xmlns:a="a"><a:r><a:t>Beta</a:t></a:r></a:p></dgm:t></dgm:pt></dgm:ptLst><dgm:cxnLst/></dgm:dataModel>"#;
        let unconnected_doc = crate::xmlx::parse(unconnected).unwrap();
        assert_eq!(outline(&unconnected_doc), nodes(&[("Alpha", 0), ("Beta", 0)]));

        // When parOf connections exist but no root (type="doc") reaches them, do not flatten the hierarchy to level 0.
        let unrooted_hierarchy = br#"<dgm:dataModel xmlns:dgm="d"><dgm:ptLst><dgm:pt modelId="1" type="node"><dgm:t><a:p xmlns:a="a"><a:r><a:t>Parent</a:t></a:r></a:p></dgm:t></dgm:pt><dgm:pt modelId="2" type="node"><dgm:t><a:p xmlns:a="a"><a:r><a:t>Child</a:t></a:r></a:p></dgm:t></dgm:pt></dgm:ptLst><dgm:cxnLst><dgm:cxn srcId="1" destId="2"/></dgm:cxnLst></dgm:dataModel>"#;
        let unrooted_doc = crate::xmlx::parse(unrooted_hierarchy).unwrap();
        assert!(outline(&unrooted_doc).is_empty());
    }
}
