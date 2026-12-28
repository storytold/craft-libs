//! Bounded, transactional relationship graphs of unmodelled objects (DeckCraft #1993).

use super::chart::{MAX_KEPT_DEPTH, MAX_KEPT_PARTS, MAX_KEPT_TOTAL_BYTES};
use super::{Imp, Part};
use crate::{PartRel, PartRelTarget};
use craft_drawingml::xmlx;
use craft_xml::El;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// Validate the whole graph before retaining media, and undo any failed data-part conversion.
pub(super) fn capture(imp: &mut Imp, part: &Part, el: &El) -> Option<KeptParts> {
    let mut planned = Vec::new();
    for id in xmlx::rel_refs(el) {
        if planned.len() >= MAX_OBJECT_RELS {
            return None;
        }
        let rel = part.rels.by_id(&id)?;
        if !safe_rel(&rel.id, &rel.ty, &rel.target_raw) {
            return None;
        }
        if rel.external {
            planned.push((id, rel.ty.clone(), rel.target_raw.clone(), Keep::Link));
        } else {
            let target = kept_target(&part.name, rel)?;
            imp.pkg.get(&target)?;
            let keep = if rel.kind() == "diagramData" { Keep::Data } else { Keep::Part };
            planned.push((id, rel.ty.clone(), target, keep));
        }
    }
    let (next, count, retained) = (imp.next, imp.media.len(), imp.kept_sidecar_bytes);
    let result = keep_parts(imp, planned);
    if result.is_none() {
        imp.next = next;
        imp.media.truncate(count);
        imp.media_by_part.retain(|_, id| id.0 <= next);
        imp.diagram_data_by_part.retain(|_, id| id.0 <= next);
        imp.kept_sidecar_bytes = retained;
    }
    result
}

/// How an unmodelled object keeps one of its relationships.
enum Keep {
    /// An external target, kept as a link.
    Link,
    /// A diagram's data part (see [`super::shapes::diagram_data`]).
    Data,
    /// Any other part, as it is.
    Part,
}

/// Relationships an unmodelled object keeps from the parts it carries along, all of them: one
/// part's own relationships can't run past this.
const MAX_OBJECT_RELS: usize = 1024;

/// The parts an unmodelled object keeps, and the relationships of those parts.
type KeptParts = (Vec<(String, String, crate::MediaId)>, Vec<PartRel>);

/// Where a relationship found by [`walk`] points: a part (by its index in [`Graph::parts`]) or an
/// external target.
enum Reach {
    Part(usize),
    External(String),
}

/// The parts an unmodelled object would keep and their relationships, found without copying any.
#[derive(Default)]
struct Graph {
    /// Each part visited, by normalized name, and its index in `parts`: a cycle ends here.
    seen: HashMap<String, usize>,
    parts: Vec<String>,
    /// (index of the part it belongs to, id, type, target).
    rels: Vec<(usize, String, String, Reach)>,
    /// Bytes the relationships and the parts they reach (not read yet) would retain.
    cost: usize,
    /// The parts whose bytes are in `cost`, by normalized name.
    charged: HashSet<String>,
    /// Newly retained diagram definitions, counted once per raw or converted representation.
    diagrams: HashSet<(String, bool)>,
    diagram_cost: usize,
}

/// Copy what `planned` (relationship id, type, target, how) reaches, with the parts those reach
/// in turn (#1993). The whole closure is checked first ([`walk`]) and its cost charged before any
/// part is copied, so a graph that can't be kept copies nothing, however many frames share it.
/// `None` when any of it can't be kept.
fn keep_parts(imp: &mut Imp, planned: Vec<(String, String, String, Keep)>) -> Option<KeptParts> {
    let mut g = Graph::default();
    for (_, ty, target, keep) in &planned {
        if !matches!(keep, Keep::Link) {
            diagram_part(imp, &mut g, target, ty, matches!(keep, Keep::Data))?;
            walk(imp, target, &mut g, 0)?;
        }
    }
    let mut data_needed = vec![false; g.parts.len()];
    let mut raw_needed = vec![false; g.parts.len()];
    for (_, _, target, keep) in &planned {
        if !matches!(keep, Keep::Link) {
            let i = *g.seen.get(&craft_opc::normalize(target))?;
            if matches!(keep, Keep::Data) {
                data_needed[i] = true;
            } else {
                raw_needed[i] = true;
            }
        }
    }
    for (_, _, _, reach) in &g.rels {
        if let Reach::Part(i) = reach {
            raw_needed[*i] = true;
        }
    }
    // A package back-edge can require a raw copy of a converted diagram root without itself
    // being a diagram relationship. Both retained representations must fit the diagram budget.
    for (_, ty, target, keep) in &planned {
        if matches!(keep, Keep::Data) && raw_needed[*g.seen.get(&craft_opc::normalize(target))?] {
            diagram_part(imp, &mut g, target, ty, false)?;
        }
    }
    // Distinct representations are distinct output parts and must still fit the graph limits.
    let extra_parts = data_needed.iter().zip(&raw_needed).filter(|(data, raw)| **data && **raw).count();
    if g.parts.len() + extra_parts > MAX_KEPT_PARTS {
        return None;
    }
    let mut rel_count = g.rels.len();
    for (from, id, ty, reach) in &g.rels {
        if data_needed[*from] && raw_needed[*from] {
            rel_count += 1;
            if rel_count > MAX_OBJECT_RELS {
                return None;
            }
            let target = match reach {
                Reach::Part(i) => &g.parts[*i],
                Reach::External(url) => url,
            };
            g.cost = g.cost.saturating_add(id.len() + ty.len() + target.len());
        }
    }
    // An object with relationships beyond its own parts (#1993) is charged whole: its own
    // relationships and its own parts not read yet, except a diagram's data part (it has its own
    // budget). One without them is kept as #203 kept it.
    let mut cost = g.cost;
    if !g.rels.is_empty() || planned.iter().any(|(.., keep)| matches!(keep, Keep::Link)) {
        let mut charged = std::mem::take(&mut g.charged);
        for (id, ty, target, keep) in &planned {
            cost = cost.saturating_add(id.len() + ty.len() + target.len());
            let key = craft_opc::normalize(target);
            if matches!(keep, Keep::Part) && !imp.media_by_part.contains_key(&key) && charged.insert(key) {
                cost = cost.saturating_add(imp.pkg.get(target).map_or(0, <[u8]>::len));
            }
        }
    }
    charge(imp, cost)?;
    // Direct diagram data is converted, but nested graph references always retain raw bytes.
    // Allocate a raw item only when a raw consumer exists, not for a converted-only root.
    let mut converted = vec![None; g.parts.len()];
    for ((slot, name), needed) in converted.iter_mut().zip(&g.parts).zip(data_needed) {
        if needed {
            *slot = Some(super::shapes::diagram_data(imp, name)?);
        }
    }
    let mut media = vec![None; g.parts.len()];
    for ((slot, name), needed) in media.iter_mut().zip(&g.parts).zip(raw_needed) {
        if needed {
            *slot = Some(imp.media_for(name)?);
        }
    }
    let item = |i: usize| media.get(i).copied().flatten();
    let mut parts = Vec::with_capacity(planned.len());
    for (id, ty, target, keep) in planned {
        let m = match keep {
            Keep::Link => imp.media_link(&target),
            Keep::Data => converted[*g.seen.get(&craft_opc::normalize(&target))?]?,
            Keep::Part => item(*g.seen.get(&craft_opc::normalize(&target))?)?,
        };
        parts.push((id, ty, m));
    }
    let mut rels = Vec::with_capacity(rel_count);
    for (from, id, rel_type, reach) in g.rels {
        let target = match reach {
            Reach::Part(i) => PartRelTarget::Part(item(i)?),
            Reach::External(url) => PartRelTarget::External(url),
        };
        // Both representations keep their own relationships when both are consumed.
        if let (Some(raw), Some(_)) = (item(from), converted[from]) {
            rels.push(PartRel { from: raw, id: id.clone(), rel_type: rel_type.clone(), target: target.clone() });
        }
        rels.push(PartRel { from: converted[from].or_else(|| item(from))?, id, rel_type, target });
    }
    imp.diagram_xml_bytes += g.diagram_cost;
    Some((parts, rels))
}

/// Check every diagram definition before copying, including definitions reached from other parts.
fn diagram_part(imp: &Imp, g: &mut Graph, target: &str, ty: &str, converted: bool) -> Option<()> {
    if !ty.rsplit('/').next()?.starts_with("diagram") {
        return Some(());
    }
    let len = imp.pkg.get(target)?.len();
    if len > 4 << 20 {
        return None;
    }
    let key = craft_opc::normalize(target);
    let cached = if converted { &imp.diagram_data_by_part } else { &imp.media_by_part };
    if !cached.contains_key(&key) && g.diagrams.insert((key, converted)) {
        g.diagram_cost = g.diagram_cost.checked_add(len)?;
        if imp.diagram_xml_bytes.checked_add(g.diagram_cost)? > 32 << 20 {
            return None;
        }
    }
    Some(())
}

/// Visit `part` and, through its relationships, the parts it reaches in turn, without copying
/// any: its index in `g.parts`. Internal targets become parts the object keeps (a save writes
/// them under new names); external ones stay links that are never fetched. `None`, so the object
/// falls back to its preview, when any of it can't be kept safely: a target
/// [`kept_target`] refuses, a relationship that can't be written back as it was, a
/// missing or empty part, a relationships part that is there but can't be read (its relationships would be
/// lost and the part's ids left dangling), or a graph past the depth, part, relationship or
/// retained-byte limits the chart sidecars use too.
fn walk(imp: &mut Imp, part: &str, g: &mut Graph, depth: usize) -> Option<usize> {
    if imp.pkg.get(part)?.is_empty() {
        return None;
    }
    let key = craft_opc::normalize(part);
    if let Some(&i) = g.seen.get(&key) {
        return Some(i);
    }
    if g.parts.len() >= MAX_KEPT_PARTS {
        log::warn!("pptx: object part closure stopped at {part}");
        return None;
    }
    let i = g.parts.len();
    g.seen.insert(key.clone(), i);
    g.parts.push(part.to_string());
    let pkg = imp.pkg;
    let Some(rels) = imp
        .part_rels
        .entry(key)
        .or_insert_with(|| {
            pkg.rels_checked(part)
                .filter(|r| r.list.len() <= MAX_OBJECT_RELS && r.list.iter().all(|r| safe_rel(&r.id, &r.ty, &r.target_raw)))
                .map(Arc::new)
        })
        .clone()
    else {
        log::warn!("pptx: the relationships of {part} can't be read or are too many to keep");
        return None;
    };
    if rels.list.is_empty() {
        return Some(i);
    }
    if depth >= MAX_KEPT_DEPTH {
        log::warn!("pptx: object part closure stopped at {part}");
        return None;
    }
    let mut ids = HashSet::new();
    for r in &rels.list {
        // As `Rels::get`: the first relationship with an id is the one the part's XML reaches.
        if !ids.insert(r.id.as_str()) {
            continue;
        }
        if g.rels.len() >= MAX_OBJECT_RELS {
            log::warn!("pptx: relationship {} of {part} can't be kept", r.id);
            return None;
        }
        g.cost = g.cost.saturating_add(r.id.len() + r.ty.len() + r.target_raw.len());
        let reach = if r.external {
            Reach::External(r.target_raw.clone())
        } else {
            let Some(name) = kept_target(part, r) else {
                log::warn!("pptx: relationship {} of {part} points outside what an object may keep", r.id);
                return None;
            };
            diagram_part(imp, g, &name, &r.ty, false)?;
            let to_key = craft_opc::normalize(&name);
            let Some(bytes) = pkg.get(&name) else {
                log::warn!("pptx: relationship {} of {part} points at a missing part", r.id);
                return None;
            };
            // Visiting a root doesn't retain its raw bytes: a back-edge may require that copy
            // for the first time. Charge each uncached raw representation once, even in cycles.
            if !imp.media_by_part.contains_key(&to_key) && g.charged.insert(to_key) {
                g.cost = g.cost.saturating_add(bytes.len());
            }
            Reach::Part(walk(imp, &name, g, depth + 1)?)
        };
        if g.rels.len() >= MAX_OBJECT_RELS || imp.kept_sidecar_bytes.saturating_add(g.cost) > MAX_KEPT_TOTAL_BYTES {
            log::warn!("pptx: retained byte budget exceeded by an object's parts");
            return None;
        }
        g.rels.push((i, r.id.clone(), r.ty.clone(), reach));
    }
    Some(i)
}

/// Charge `bytes` an object carries along to the presentation's retained-sidecar budget.
fn charge(imp: &mut Imp, bytes: usize) -> Option<()> {
    let Some(total) = imp.kept_sidecar_bytes.checked_add(bytes).filter(|t| *t <= MAX_KEPT_TOTAL_BYTES) else {
        log::warn!("pptx: retained byte budget exceeded by an object's parts");
        return None;
    };
    imp.kept_sidecar_bytes = total;
    Some(())
}

/// A relationship we can write back as it was read: id, type and target present, of a sane
/// length, and free of control characters and of characters that would need escaping.
pub(super) fn safe_rel(id: &str, ty: &str, target: &str) -> bool {
    [id, ty, target].iter().all(|s| !s.is_empty() && s.len() <= 4096 && !s.chars().any(|c| c.is_control() || matches!(c, '<' | '>' | '"' | '\'')))
}

/// The part an internal relationship of `part` reaches, when an unmodelled object may carry it
/// along (#1993): a path that stays inside the package and lands in one of the folders embedded
/// objects keep their parts in. It is relative to `part`'s folder, or to the package root after
/// one leading `/` (a package-absolute target, as ECMA-376 Part 2 allows). Like OPC, lookup tries
/// the as-written path before decoding percent escapes. The selected path must have no scheme,
/// query, fragment, backslash, empty segment, climb above the root or relationships folder;
/// otherwise the object falls back to its preview.
fn kept_target(part: &str, rel: &craft_opc::Rel) -> Option<String> {
    let plain = |s: &str| !s.is_empty() && !s.starts_with('/') && !s.chars().any(|c| c.is_control() || matches!(c, ':' | '\\' | '#' | '?'));
    let (absolute, rest) = match rel.target_raw.strip_prefix('/') {
        Some(rest) => (true, rest),
        None => (false, rel.target_raw.as_str()),
    };
    if !plain(rest) {
        return None;
    }
    // OPC deliberately tolerates malformed paths; opaque objects retain only safe references.
    let mut depth = if absolute { 0 } else { craft_opc::dir_of(part).split('/').filter(|s| !s.is_empty()).count() };
    for s in rest.split('/') {
        match s {
            "" => return None,
            "." => {}
            ".." => depth = depth.checked_sub(1)?,
            _ => depth += 1,
        }
    }
    // Reuse the package resolver's as-written-first choice, including its stored spelling.
    let name = &rel.target;
    if !plain(name) || name.split('/').any(|s| matches!(s, "" | "." | "..")) {
        return None;
    }
    let n = craft_opc::normalize(name);
    let mut it = n.split('/');
    let kept_area = it.next() == Some("ppt") && matches!(it.next(), Some("embeddings" | "media" | "diagrams" | "drawings")) && it.next().is_some();
    (kept_area && !n.split('/').any(|s| s == "_rels")).then(|| name.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    const RT: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

    /// A relationships part: (id, type, target, external).
    fn rels(items: &[(&str, &str, &str, bool)]) -> Vec<u8> {
        let mut out = String::from(r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#);
        for (id, ty, target, external) in items {
            let mode = if *external { r#" TargetMode="External""# } else { "" };
            out += &format!(r#"<Relationship Id="{id}" Type="{RT}/{ty}" Target="{target}"{mode}/>"#);
        }
        out += "</Relationships>";
        out.into_bytes()
    }

    fn package(parts: &[(&str, Vec<u8>)]) -> crate::package::Package {
        let entries: Vec<(String, Vec<u8>)> = parts.iter().map(|(n, d)| (n.to_string(), d.clone())).collect();
        crate::package::Package::open(&craft_opc::zip_entries(&entries).expect("zip")).expect("package")
    }

    /// An object whose only relationship reaches `target`.
    fn ole(target: &str) -> Vec<(String, String, String, Keep)> {
        vec![("rId2".into(), format!("{RT}/oleObject"), target.into(), Keep::Part)]
    }

    /// #1993 review: frames sharing a graph that can't be kept (a large part, then a missing one)
    /// don't each copy the large part before the refusal.
    #[test]
    fn a_refused_graph_copies_no_part() {
        let pkg = package(&[
            ("ppt/embeddings/a.bin", b"a".to_vec()),
            ("ppt/embeddings/_rels/a.bin.rels", rels(&[("rId1", "package", "b.bin", false)])),
            ("ppt/embeddings/b.bin", vec![7; 1 << 20]),
            ("ppt/embeddings/_rels/b.bin.rels", rels(&[("rId1", "package", "missing.bin", false)])),
        ]);
        let mut imp = Imp::new(&pkg, &crate::Plain, 0, usize::MAX);
        for _ in 0..3 {
            // As `frame` does with each object.
            assert!(keep_parts(&mut imp, ole("ppt/embeddings/a.bin")).is_none());
        }
        assert_eq!(imp.next, 0, "no media item was made, not even one rolled back");
        assert_eq!(imp.kept_sidecar_bytes, 0);
    }

    /// #1993 review: an object kept with relationships of its own pays for its own part too, not
    /// only for the relationships; one without them is kept as #203 kept it, uncharged.
    #[test]
    fn an_object_with_relationships_is_charged_for_its_own_part() {
        let pkg = package(&[
            ("ppt/embeddings/a.bin", vec![1; 4096]),
            ("ppt/embeddings/_rels/a.bin.rels", rels(&[("rId1", "hyperlink", "https://example.com/", true)])),
            ("ppt/embeddings/plain.bin", vec![2; 4096]),
        ]);
        let mut imp = Imp::new(&pkg, &crate::Plain, 0, usize::MAX);
        // Room for the relationship strings, not for the part's 4 KiB.
        imp.kept_sidecar_bytes = MAX_KEPT_TOTAL_BYTES - 1024;
        assert!(keep_parts(&mut imp, ole("ppt/embeddings/a.bin")).is_none(), "the part's bytes are over the budget");
        assert_eq!(imp.kept_sidecar_bytes, MAX_KEPT_TOTAL_BYTES - 1024);

        imp.kept_sidecar_bytes = MAX_KEPT_TOTAL_BYTES - 8192;
        let (parts, part_rels) = keep_parts(&mut imp, ole("ppt/embeddings/a.bin")).expect("kept");
        assert_eq!((parts.len(), part_rels.len()), (1, 1));
        assert!(imp.kept_sidecar_bytes > MAX_KEPT_TOTAL_BYTES - 8192 + 4096, "{}", imp.kept_sidecar_bytes);

        imp.kept_sidecar_bytes = MAX_KEPT_TOTAL_BYTES;
        imp.diagram_xml_bytes = 32 << 20;
        let (parts, part_rels) = keep_parts(&mut imp, ole("ppt/embeddings/plain.bin")).expect("kept");
        assert_eq!((parts.len(), part_rels.len()), (1, 0));
        assert_eq!(imp.kept_sidecar_bytes, MAX_KEPT_TOTAL_BYTES, "plain objects stay exempt even with both budgets full");
        assert_eq!(imp.diagram_xml_bytes, 32 << 20);
        assert_eq!(imp.media.last().unwrap().data.as_slice(), &[2; 4096]);
    }

    /// #1993 review: a part whose relationships part is there but can't be read isn't kept as if
    /// it had none (its ids would dangle after a save): the object falls back to its preview.
    #[test]
    fn an_unreadable_relationships_part_refuses_the_object() {
        for bad in [&b"<Relationships xmlns=\"x\"><Relationship"[..], b"<Other/>"] {
            let pkg = package(&[("ppt/embeddings/a.bin", b"a".to_vec()), ("ppt/embeddings/_rels/a.bin.rels", bad.to_vec())]);
            let mut imp = Imp::new(&pkg, &crate::Plain, 0, usize::MAX);
            assert!(keep_parts(&mut imp, ole("ppt/embeddings/a.bin")).is_none(), "{}", String::from_utf8_lossy(bad));
        }
        // With no relationships part at all, the part simply has none.
        let pkg = package(&[("ppt/embeddings/a.bin", b"a".to_vec())]);
        let mut imp = Imp::new(&pkg, &crate::Plain, 0, usize::MAX);
        assert!(keep_parts(&mut imp, ole("ppt/embeddings/a.bin")).is_some());
    }

    /// #1993 review: a relationships part listing more relationships than an object may keep
    /// refuses the object, and the import keeps only that refusal, not the parsed list.
    #[test]
    fn too_many_relationships_are_refused_and_not_kept() {
        let links: Vec<(String, &str, String, bool)> =
            (0..=MAX_OBJECT_RELS).map(|i| (format!("rId{i}"), "hyperlink", format!("https://example.com/{i}"), true)).collect();
        let items: Vec<(&str, &str, &str, bool)> = links.iter().map(|(id, ty, t, e)| (id.as_str(), *ty, t.as_str(), *e)).collect();
        let pkg = package(&[("ppt/embeddings/a.bin", b"a".to_vec()), ("ppt/embeddings/_rels/a.bin.rels", rels(&items))]);
        let mut imp = Imp::new(&pkg, &crate::Plain, 0, usize::MAX);
        assert!(keep_parts(&mut imp, ole("ppt/embeddings/a.bin")).is_none());
        assert!(matches!(imp.part_rels.get("ppt/embeddings/a.bin"), Some(None)), "only the refusal is cached");
    }

    #[test]
    fn closure_limits_refuse_before_copying_parts() {
        let links: Vec<(String, &str, String, bool)> =
            (0..MAX_OBJECT_RELS).map(|i| (format!("rId{i}"), "hyperlink", format!("https://example.com/{i}"), true)).collect();
        let items: Vec<(&str, &str, &str, bool)> = links.iter().map(|(id, ty, t, e)| (id.as_str(), *ty, t.as_str(), *e)).collect();
        let pkg = package(&[
            ("ppt/embeddings/a.bin", vec![1]),
            ("ppt/embeddings/_rels/a.bin.rels", rels(&[("rId1", "package", "b.bin", false)])),
            ("ppt/embeddings/b.bin", vec![2]),
            ("ppt/embeddings/_rels/b.bin.rels", rels(&items)),
        ]);
        let mut imp = Imp::new(&pkg, &crate::Plain, 0, usize::MAX);
        assert!(keep_parts(&mut imp, ole("ppt/embeddings/a.bin")).is_none(), "a parent relationship also counts");
        assert!(imp.media.is_empty());
        assert_eq!(imp.kept_sidecar_bytes, 0);

        let names: Vec<String> = (0..MAX_KEPT_PARTS).map(|i| format!("{i}.bin")).collect();
        let ids: Vec<String> = (0..names.len()).map(|i| format!("rId{i}")).collect();
        let items: Vec<(&str, &str, &str, bool)> = ids.iter().zip(&names).map(|(id, n)| (id.as_str(), "package", n.as_str(), false)).collect();
        let mut parts = vec![("ppt/embeddings/a.bin".to_string(), vec![1]), ("ppt/embeddings/_rels/a.bin.rels".to_string(), rels(&items))];
        parts.extend(names.iter().map(|n| (format!("ppt/embeddings/{n}"), vec![2])));
        let refs: Vec<(&str, Vec<u8>)> = parts.iter().map(|(n, d)| (n.as_str(), d.clone())).collect();
        let pkg = package(&refs);
        let mut imp = Imp::new(&pkg, &crate::Plain, 0, usize::MAX);
        assert!(keep_parts(&mut imp, ole("ppt/embeddings/a.bin")).is_none(), "the root also counts");
        assert!(imp.media.is_empty());
        assert_eq!(imp.kept_sidecar_bytes, 0);
    }

    #[test]
    fn diagram_back_edges_charge_raw_and_converted_copies_before_allocation() {
        let mut raw =
            br#"<data xmlns:dsp="http://schemas.microsoft.com/office/drawing/2008/diagram"><extLst><ext><dsp:dataModelExt/></ext></extLst></data>"#
                .to_vec();
        raw.resize(4096, b' ');
        let name = "ppt/diagrams/data1.xml";
        let doc =
            crate::package::parse(br#"<frame xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" r:dm="rIdDm"/>"#).unwrap();
        for through_other_part in [false, true] {
            let mut entries = vec![
                (
                    "[Content_Types].xml",
                    br#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="xml" ContentType="application/xml"/></Types>"#.to_vec(),
                ),
                (name, raw.to_vec()),
                ("ppt/slides/_rels/slide1.xml.rels", rels(&[("rIdDm", "diagramData", "../diagrams/data1.xml", false)])),
            ];
            if through_other_part {
                entries.extend([
                    ("ppt/diagrams/_rels/data1.xml.rels", rels(&[("rIdOther", "package", "other.xml", false)])),
                    ("ppt/diagrams/other.xml", b"<other/>".to_vec()),
                    (
                        "ppt/diagrams/_rels/other.xml.rels",
                        rels(&[("rIdBack", "package", "data1.xml", false), ("rIdAgain", "package", "data1.xml", false)]),
                    ),
                ]);
            } else {
                entries.push((
                    "ppt/diagrams/_rels/data1.xml.rels",
                    rels(&[("rIdBack", "package", "data1.xml", false), ("rIdAgain", "package", "data1.xml", false)]),
                ));
            }
            let pkg = package(&entries);
            let part = Part::new(&pkg, "ppt/slides/slide1.xml", &doc);
            // Room for one representation, not both; refusal must precede even the first copy.
            for (sidecar_used, diagram_used) in [(0, (32 << 20) - raw.len()), (MAX_KEPT_TOTAL_BYTES - raw.len(), 0)] {
                let mut imp = Imp::new(&pkg, &crate::Plain, 0, usize::MAX);
                imp.kept_sidecar_bytes = sidecar_used;
                imp.diagram_xml_bytes = diagram_used;
                assert!(capture(&mut imp, &part, &doc.root).is_none(), "back-edge via another part: {through_other_part}");
                assert!(imp.media.is_empty());
                assert_eq!(imp.next, 0);
                assert!(imp.media_by_part.is_empty());
                assert!(imp.diagram_data_by_part.is_empty());
                assert_eq!(imp.kept_sidecar_bytes, sidecar_used);
                assert_eq!(imp.diagram_xml_bytes, diagram_used);
            }

            let mut imp = Imp::new(&pkg, &crate::Plain, 0, usize::MAX);
            let (parts, rels) = capture(&mut imp, &part, &doc.root).expect("both representations fit");
            let raw_id = imp.media_by_part[name];
            let converted_id = imp.diagram_data_by_part[name];
            assert_ne!(raw_id, converted_id);
            assert_eq!(parts[0].2, converted_id);
            assert!(rels.iter().any(|r| matches!(r.target, PartRelTarget::Part(id) if id == raw_id)));
            assert_eq!(imp.media.iter().find(|m| m.id == raw_id).unwrap().data.as_slice(), raw);
            assert!(!String::from_utf8_lossy(&imp.media.iter().find(|m| m.id == converted_id).unwrap().data).contains("dataModelExt"));
            assert_eq!(imp.diagram_xml_bytes, 2 * raw.len(), "repeated back-edges charge each representation once");
            let sidecar_cost = imp.kept_sidecar_bytes;
            assert!(sidecar_cost > raw.len(), "raw bytes and the retained relationships are charged");

            let mut boundary = Imp::new(&pkg, &crate::Plain, 0, usize::MAX);
            boundary.kept_sidecar_bytes = MAX_KEPT_TOTAL_BYTES - sidecar_cost;
            boundary.diagram_xml_bytes = (32 << 20) - 2 * raw.len();
            let (parts, _) = capture(&mut boundary, &part, &doc.root).expect("exact remaining budget is sufficient");
            assert_eq!(boundary.kept_sidecar_bytes, MAX_KEPT_TOTAL_BYTES);
            assert_eq!(boundary.diagram_xml_bytes, 32 << 20);
            let count = boundary.media.len();
            boundary.kept_sidecar_bytes = 0;
            let (again, _) = capture(&mut boundary, &part, &doc.root).expect("cached representations are not charged again");
            assert_eq!(parts, again);
            assert_eq!(boundary.media.len(), count);
            assert_eq!(boundary.diagram_xml_bytes, 32 << 20);
            let raw_bytes = raw.len() + if through_other_part { b"<other/>".len() } else { 0 };
            assert_eq!(boundary.kept_sidecar_bytes, sidecar_cost - raw_bytes, "each uncached raw copy was charged exactly once");
        }
    }

    #[test]
    fn failed_diagram_conversion_rolls_back_the_object_budget() {
        let pkg = package(&[
            (
                "[Content_Types].xml",
                br#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="xml" ContentType="application/xml"/></Types>"#.to_vec(),
            ),
            ("ppt/diagrams/valid.xml", b"<data/>".to_vec()),
            ("ppt/diagrams/data1.xml", b"not XML".to_vec()),
            ("ppt/diagrams/_rels/data1.xml.rels", rels(&[("rId1", "hyperlink", "https://example.com/", true)])),
            (
                "ppt/slides/_rels/slide1.xml.rels",
                rels(&[("rIdGood", "diagramData", "../diagrams/valid.xml", false), ("rIdDm", "diagramData", "../diagrams/data1.xml", false)]),
            ),
        ]);
        let doc = crate::package::parse(
            br#"<frame xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" r:lo="rIdGood" r:dm="rIdDm"/>"#,
        )
        .unwrap();
        let part = Part::new(&pkg, "ppt/slides/slide1.xml", &doc);
        let mut imp = Imp::new(&pkg, &crate::Plain, 0, usize::MAX);
        assert!(capture(&mut imp, &part, &doc.root).is_none());
        assert!(imp.media.is_empty());
        assert_eq!(imp.next, 0);
        assert_eq!(imp.kept_sidecar_bytes, 0);
        assert_eq!(imp.diagram_xml_bytes, 0);
        assert!(imp.media_by_part.is_empty());
        assert!(imp.diagram_data_by_part.is_empty());
    }

    #[test]
    fn missing_relationship_fields_refuse_the_whole_object() {
        for attributes in [
            r#"Type="hyperlink" Target="https://example.com/missing-id" TargetMode="External""#,
            r#"Id="bad" Type="hyperlink" TargetMode="External""#,
            r#"Id="bad" Target="https://example.com/missing-type" TargetMode="External""#,
        ] {
            let valid = String::from_utf8(rels(&[("good", "hyperlink", "https://example.com/", true)])).unwrap();
            let bad = valid.replace("</Relationships>", &format!("<Relationship {attributes}/></Relationships>"));
            let pkg = package(&[("ppt/embeddings/a.bin", vec![1]), ("ppt/embeddings/_rels/a.bin.rels", bad.into_bytes())]);
            let mut imp = Imp::new(&pkg, &crate::Plain, 0, usize::MAX);
            assert!(keep_parts(&mut imp, ole("ppt/embeddings/a.bin")).is_none(), "{attributes}");
            assert!(imp.media.is_empty());
            assert!(matches!(imp.part_rels.get("ppt/embeddings/a.bin"), Some(None)));
        }
    }

    #[test]
    fn unsafe_relationship_fields_cache_only_the_refusal() {
        let long = "x".repeat(4097);
        for (id, ty, target) in [
            (long.as_str(), "hyperlink", "https://example.com/"),
            ("rId1", long.as_str(), "https://example.com/"),
            ("rId1", "hyperlink", long.as_str()),
            ("bad&quot;id", "hyperlink", "https://example.com/"),
            ("rId1", "hyperlink", "https://example.com/&quot;"),
        ] {
            let pkg = package(&[("ppt/embeddings/a.bin", vec![1]), ("ppt/embeddings/_rels/a.bin.rels", rels(&[(id, ty, target, true)]))]);
            let mut imp = Imp::new(&pkg, &crate::Plain, 0, usize::MAX);
            assert!(keep_parts(&mut imp, ole("ppt/embeddings/a.bin")).is_none());
            assert!(matches!(imp.part_rels.get("ppt/embeddings/a.bin"), Some(None)), "the invalid fields aren't retained");
            assert!(imp.media.is_empty());
        }
    }

    fn nested_diagram(size: usize) -> crate::package::Package {
        let mut definition = vec![b' '; size];
        definition[..8].copy_from_slice(b"<layout>");
        definition[size - 9..].copy_from_slice(b"</layout>");
        package(&[
            ("ppt/embeddings/a.bin", vec![1]),
            (
                "ppt/embeddings/_rels/a.bin.rels",
                rels(&[("rId1", "diagramLayout", "../diagrams/layout1.xml", false), ("rId2", "diagramQuickStyle", "../diagrams/layout1.xml", false)]),
            ),
            ("ppt/diagrams/layout1.xml", definition),
        ])
    }

    #[test]
    fn nested_diagram_definitions_obey_both_budgets() {
        for (size, used) in [(5 << 20, 0), (1024, (32 << 20) - 512)] {
            let pkg = nested_diagram(size);
            let mut imp = Imp::new(&pkg, &crate::Plain, 0, usize::MAX);
            imp.diagram_xml_bytes = used;
            assert!(keep_parts(&mut imp, ole("ppt/embeddings/a.bin")).is_none());
            assert!(imp.media.is_empty(), "refused definitions aren't copied");
            assert_eq!(imp.kept_sidecar_bytes, 0);
            assert_eq!(imp.diagram_xml_bytes, used);
        }
        let pkg = nested_diagram(1024);
        let mut imp = Imp::new(&pkg, &crate::Plain, 0, usize::MAX);
        assert!(keep_parts(&mut imp, ole("ppt/embeddings/a.bin")).is_some());
        assert_eq!(imp.diagram_xml_bytes, 1024, "two references retain the definition only once");
        assert!(keep_parts(&mut imp, ole("ppt/embeddings/a.bin")).is_some());
        assert_eq!(imp.diagram_xml_bytes, 1024, "an already retained definition isn't copied again");
    }

    #[test]
    fn a_previously_read_media_part_still_obeys_the_diagram_part_limit() {
        let pkg = nested_diagram(5 << 20);
        let mut imp = Imp::new(&pkg, &crate::Plain, 0, usize::MAX);
        imp.media_for("ppt/diagrams/layout1.xml").unwrap();
        let before = imp.next;
        assert!(keep_parts(&mut imp, ole("ppt/embeddings/a.bin")).is_none());
        assert_eq!(imp.media.len(), 1, "only the earlier plain-media item remains");
        assert_eq!(imp.next, before);
        assert_eq!(imp.diagram_xml_bytes, 0);
    }
}
