//! Charts: the parts an unchanged chart carried (workbook, styles, colours), written back under
//! fresh names.

use craft_drawingml::chart::read::read_chart_xml;
use craft_drawingml::chart::write::sidecar_part;
pub(crate) use craft_drawingml::chart::write::{chart_xml, chartex_part};

use craft_drawingml::xmlx;
use craft_xml::Local;

use crate::chart::{Chart, ChartPart, ChartRel};

/// A fresh name for a kept part: `ppt/<folder>/keptN.<ext>`. The writer generates no `kept…`
/// names and `n` is unique within the package, so a kept part never lands on (or duplicates) a
/// part the writer makes, whatever the source file called it.
fn kept_name(original: &str, n: u32) -> String {
    let norm = craft_opc::normalize(original);
    let area = norm.split('/').nth(1).unwrap_or("embeddings");
    let area = if matches!(area, "embeddings" | "charts" | "drawings" | "media") { area } else { "embeddings" };
    let file = craft_opc::file_of(&norm);
    let ext = file
        .rsplit_once('.')
        .map(|(_, e)| e)
        .filter(|e| !e.is_empty() && e.len() <= 8 && e.chars().all(|c| c.is_ascii_alphanumeric()))
        .unwrap_or("bin");
    format!("ppt/{area}/kept{n}.{ext}")
}

/// Write an unchanged chart's own relationships and the parts they reach. Each kept part is
/// written under a fresh name ([`kept_name`]) and the relationships between kept parts are
/// rewritten to those names; a relationship to anything that was not kept is dropped.
/// `n_kept` numbers kept parts across the package.
pub fn write_kept(pkg: &mut craft_opc::PackageOut, chart_name: &str, c: &Chart, n_kept: &mut u32) {
    use std::collections::HashMap;

    use craft_opc::{RelOut, RelsOut, normalize as norm, relative, rels_path};

    if c.kept.rels.is_empty() {
        return;
    }
    // Original part name (normalized) → the name written.
    let mut names: HashMap<String, String> = HashMap::new();
    for p in c.kept.parts.iter().filter(|p| kept_payload(&p.name)) {
        let key = norm(&p.name);
        if names.contains_key(&key) {
            continue;
        }
        *n_kept += 1;
        let new = kept_name(&p.name, *n_kept);
        let ct = if !p.content_type.is_empty() { p.content_type.clone() } else { crate::mime_for(&p.name).to_string() };
        // An override per part: a kept part never sets the package-wide default for its extension.
        pkg.xml_part(&new, &ct, p.bytes.clone());
        names.insert(key, new);
    }
    let mut rels = RelsOut::default();
    for r in &c.kept.rels {
        if r.external {
            rels.items.push(RelOut { id: r.id.clone(), ty: r.rel_type.clone(), target: r.target.clone(), external: true });
        } else if let Some(new) = names.get(&norm(&r.part)) {
            rels.items.push(RelOut { id: r.id.clone(), ty: r.rel_type.clone(), target: relative(chart_name, new), external: false });
        } else {
            log::warn!("pptx: chart relationship {} has no kept part; dropped", r.id);
        }
    }
    pkg.rels(chart_name, &rels);
    let mut parts_by_norm = std::collections::HashMap::new();
    for p in &c.kept.parts {
        parts_by_norm.entry(norm(&p.name)).or_insert(p);
    }
    let mut seen_payloads = std::collections::HashSet::new();
    // The kept parts' own relationships, pointed at the new names.
    for p in c.kept.parts.iter().filter(|p| kept_payload(&p.name)) {
        let norm_name = norm(&p.name);
        if !seen_payloads.insert(norm_name.clone()) {
            continue;
        }
        let Some(new_source) = names.get(&norm_name) else { continue };
        let rp = norm(&rels_path(&p.name));
        let Some(rels_part) = parts_by_norm.get(&rp) else { continue };
        let mut out = RelsOut::default();
        for r in craft_opc::Rels::parse(&rels_part.bytes, &p.name).list {
            if r.external {
                out.items.push(RelOut { id: r.id, ty: r.ty, target: r.target_raw, external: true });
            } else if let Some(new) = names.get(&norm(&r.target)) {
                out.items.push(RelOut { id: r.id, ty: r.ty, target: relative(new_source, new), external: false });
            } else {
                log::warn!("pptx: relationship {} of kept chart part {} has no kept target; dropped", r.id, p.name);
            }
        }
        pkg.rels(new_source, &out);
    }
}

/// A kept part to write itself (relationships parts are rewritten from the relationships).
fn kept_payload(name: &str) -> bool {
    !name.to_ascii_lowercase().ends_with(".rels") && sidecar_part(name)
}

/// A chart written from the model because something in it changed, with what the model does not
/// hold: its workbook and drawn-over shapes. The workbook is the file's while
/// the data is what the file had; else it is a new one with the chart's data. Returns the chart
/// part and a chart whose `kept` is what to write beside it.
pub fn edited_chart(c: &Chart) -> Option<(Vec<u8>, Chart)> {
    let raw = c.raw.as_deref().filter(|r| !r.contains(craft_drawingml::chart::write::NS_CX));
    let back = raw.and_then(|r| read_chart_xml(r.as_bytes()));
    let root = raw.and_then(|r| xmlx::parse(r.as_bytes()).ok());
    let child = |n: &str| root.as_ref().and_then(|r| r.child(Local(n)));
    let kept_id = |id: &str| c.kept.rels.iter().any(|r| r.id == id && (r.external || kept_has(c, &r.part)));
    let link = |n: &str| child(n).and_then(|e| e.attr_local("r:id")).filter(|id| kept_id(id));

    let mut out = c.clone();
    let mut data_id = None;
    if let Some(b) = back.as_ref().filter(|b| same_data(b, c)) {
        data_id = link("externalData").map(str::to_string);
        for (s, from) in out.series.iter_mut().zip(&b.series) {
            s.refs = from.refs.clone();
        }
    }
    if data_id.is_none() {
        // The old workbook holds other numbers: opening it from PowerPoint would undo the edit.
        let old = child("externalData").and_then(|e| e.attr_local("r:id"));
        out.kept.rels.retain(|r| Some(r.id.as_str()) != old && !matches!(r.rel_type.rsplit('/').next(), Some("package" | "oleObject")));
        if !c.series.is_empty()
            && let Some((bytes, refs)) = super::sheet::workbook(c)
        {
            for (s, r) in out.series.iter_mut().zip(refs) {
                s.refs = r;
            }
            let id = (1..).map(|n| format!("rId{n}")).find(|id| out.kept.rels.iter().all(|r| r.id != *id))?;
            let part = "ppt/embeddings/Microsoft_Excel_Sheet_data.xlsx".to_string();
            out.kept.parts.retain(|p| craft_opc::normalize(&p.name) != craft_opc::normalize(&part));
            out.kept.parts.push(ChartPart { name: part.clone(), content_type: super::sheet::CT_XLSX.into(), bytes, native_entry: None });
            let rel_type = format!("{}/package", super::NS_R);
            out.kept.rels.push(ChartRel { id: id.clone(), rel_type, target: String::new(), part, external: false });
            data_id = Some(id);
        }
    }
    // Only parts something still points at are written.
    let reached = reached_parts(&out);
    out.kept.parts.retain(|p| reached.contains(&craft_opc::normalize(&p.name)));

    let (xml, _) = chart_xml(&out);
    let mut xml = String::from_utf8(xml).ok()?;
    let mut tail = String::new();
    if let Some(id) = data_id {
        let id = craft_xml::esc_attr(&id);
        tail.push_str(&format!(r#"<c:externalData r:id="{id}"><c:autoUpdate val="0"/></c:externalData>"#));
    }
    if let Some(id) = link("userShapes") {
        let id = craft_xml::esc_attr(id);
        tail.push_str(&format!(r#"<c:userShapes r:id="{id}"/>"#));
    }
    let end = xml.rfind("</c:chartSpace>")?;
    xml.insert_str(end, &tail);
    Some((xml.into_bytes(), out))
}

fn kept_has(c: &Chart, part: &str) -> bool {
    let n = craft_opc::normalize(part);
    c.kept.parts.iter().any(|p| kept_payload(&p.name) && craft_opc::normalize(&p.name) == n)
}

/// The kept parts the chart's relationships reach, their relationships parts included.
fn reached_parts(c: &Chart) -> std::collections::HashSet<String> {
    let mut seen = std::collections::HashSet::new();
    let mut todo: Vec<String> = c.kept.rels.iter().filter(|r| !r.external).map(|r| r.part.clone()).collect();
    while let Some(name) = todo.pop() {
        let key = craft_opc::normalize(&name);
        let rels = craft_opc::normalize(&craft_opc::rels_path(&name));
        if !seen.insert(key) {
            continue;
        }
        if let Some(p) = c.kept.parts.iter().find(|p| craft_opc::normalize(&p.name) == rels) {
            todo.extend(craft_opc::Rels::parse(&p.bytes, &name).list.into_iter().filter(|r| !r.external).map(|r| r.target));
            seen.insert(rels);
        }
    }
    seen
}

/// Whether the two charts plot the same numbers under the same names.
fn same_data(a: &Chart, b: &Chart) -> bool {
    a.categories == b.categories
        && a.category_levels == b.category_levels
        && a.series.len() == b.series.len()
        && a.series.iter().zip(&b.series).all(|(x, y)| x.name == y.name && x.values == y.values && x.x_values == y.x_values && x.sizes == y.sizes)
}
