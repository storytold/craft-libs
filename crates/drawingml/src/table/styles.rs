//! Table styles: our style ids ↔ table style GUIDs, and `tableStyles.xml` definitions for the
//! styles we write (generated from theme accents, matching how they are drawn).

use crate::ns::NS_A;
use craft_xml::{Local, Writer};

/// Well-known built-in table style GUIDs (format identifiers) and our equivalent ids.
const KNOWN: &[(&str, &str)] = &[
    ("{2D5ABB26-0587-4C30-8999-92F81FD0307C}", "none"),
    ("{5940675A-B579-460E-94D1-54222C63F5DA}", "grid"),
    ("{5C22544A-7EE6-4342-B048-85BDC9FD1C3A}", "medium2-accent1"),
    ("{073A0DAA-6AF3-43AB-8588-CEC1D06C72B9}", "medium2-tx1"),
    ("{21E4AEA4-8DFA-4A89-87EB-49C32662AFE0}", "medium2-accent2"),
    // As earlier versions wrote it, with one digit wrong.
    ("{21E4AEA4-8DFA-4A89-87EB-49C32662AFE8}", "medium2-accent2"),
    ("{F5AB1C69-6EDB-4FF4-983F-18BD219EF322}", "medium2-accent3"),
    ("{00A15C55-8517-42AA-B614-E9B94910E393}", "medium2-accent4"),
    ("{7DF18680-E054-41AD-8BC1-D1AEF772440D}", "medium2-accent5"),
    ("{93296810-A885-4BE3-A3E7-6D5BEEA58F35}", "medium2-accent6"),
];

fn fnv(s: &str, seed: u64) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64 ^ seed;
    for b in s.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

/// A stable GUID derived from text (version-4 layout).
pub fn guid(text: &str) -> String {
    let a = fnv(text, 0x5163_7261_6674);
    let b = fnv(text, 0x7461_626c_6573);
    format!(
        "{{{:08X}-{:04X}-4{:03X}-8{:03X}-{:012X}}}",
        (a >> 32) as u32,
        (a >> 16) as u16,
        (a & 0x0fff) as u16,
        (b >> 48) as u16 & 0x0fff,
        b & 0xffff_ffff_ffff
    )
}

fn own_guid(style: &str) -> String {
    // The seed is part of the format: files written earlier carry GUIDs made from it.
    guid(&format!("deckcraft-table-style:{style}"))
}

/// Is `g` the GUID [`guid_for_style`] makes for one of the styles in [`crate::table::table_styles`]?
pub fn is_own_guid(g: &str) -> bool {
    let up = g.to_ascii_uppercase();
    crate::table::table_styles().iter().any(|(id, _)| own_guid(id) == up)
}

/// Table style GUID → our style id (or the GUID itself when unknown).
pub fn style_from_guid(g: &str) -> String {
    let up = g.to_ascii_uppercase();
    if let Some((_, s)) = KNOWN.iter().find(|(k, _)| *k == up) {
        return s.to_string();
    }
    for (id, _) in crate::table::table_styles() {
        if own_guid(&id) == up {
            return id;
        }
    }
    if g.is_empty() { "none".into() } else { g.to_string() }
}

/// GUID to write for our style id, and whether a definition must be written: PowerPoint has its own
/// of the ones in [`KNOWN`].
pub fn guid_for_style(style: &str) -> (String, bool) {
    if style.starts_with('{') {
        return (style.to_string(), false);
    }
    if let Some((g, _)) = KNOWN.iter().find(|(_, s)| *s == style) {
        return (g.to_string(), false);
    }
    let known = crate::table::table_styles().iter().any(|(id, _)| id == style);
    if known { (own_guid(style), true) } else { ("{5C22544A-7EE6-4342-B048-85BDC9FD1C3A}".into(), false) }
}

fn clr(w: &mut Writer, slot: &str, mods: &[(&str, i32)]) {
    if mods.is_empty() {
        w.tag("a:schemeClr").attr("val", slot).empty();
        return;
    }
    w.tag("a:schemeClr").attr("val", slot).open();
    for (n, v) in mods {
        w.tag(n).attr("val", v).empty();
    }
    w.close();
}

fn solid(w: &mut Writer, slot: &str, mods: &[(&str, i32)]) {
    w.open("a:fill", &[]);
    w.open("a:solidFill", &[]);
    clr(w, slot, mods);
    w.close();
    w.close();
}

/// A border: scheme colour, its transforms, width in EMU.
type Border<'a> = (&'a str, &'a [(&'a str, i32)], i32);

fn borders(w: &mut Writer, b: Option<Border<'_>>) {
    w.open("a:tcBdr", &[]);
    if let Some((slot, mods, width)) = b {
        for side in ["a:left", "a:right", "a:top", "a:bottom", "a:insideH", "a:insideV"] {
            w.open(side, &[]);
            w.tag("a:ln").attr("w", width).attr("cmpd", "sng").open();
            w.open("a:solidFill", &[]);
            clr(w, slot, mods);
            w.close();
            w.close();
            w.close();
        }
    }
    w.close();
}

fn txt(w: &mut Writer, bold: bool, color: Option<&str>) {
    w.tag("a:tcTxStyle").attr_opt("b", bold.then_some("on")).open();
    w.tag("a:fontRef").attr("idx", "minor").open();
    w.tag("a:prstClr").attr("val", "black").empty();
    w.close();
    match color {
        Some(c) => w.tag("a:schemeClr").attr("val", c).empty(),
        None => w.tag("a:schemeClr").attr("val", "dk1").empty(),
    }
    w.close();
}

/// Write one `a:tblStyle` for our style id.
fn style_def(w: &mut Writer, id: &str, name: &str) {
    let kind = id.split('-').next().unwrap_or("medium2");
    let acc = match id.rsplit('-').next().unwrap_or("accent1") {
        "tx1" => "dk1",
        a if a.starts_with("accent") => a,
        _ => "accent1",
    };
    let acc: &str = acc;
    w.tag("a:tblStyle").attr("styleId", own_guid(id)).attr("styleName", name).open();
    let part = |w: &mut Writer, tag: &str, bold: bool, text: Option<&str>, fill: Option<(&str, &[(&str, i32)])>, bdr: Option<Border<'_>>| {
        w.open(tag, &[]);
        if bold || text.is_some() {
            txt(w, bold, text);
        }
        w.open("a:tcStyle", &[]);
        borders(w, bdr);
        if let Some((s, m)) = fill {
            solid(w, s, m);
        }
        w.close();
        w.close();
    };
    match kind {
        "grid" => {
            part(w, "a:wholeTbl", false, Some("dk1"), None, Some(("dk1", &[], 9525)));
        }
        "light1" => {
            part(w, "a:wholeTbl", false, Some("dk1"), None, None);
            part(w, "a:band1H", false, None, Some((acc, &[("a:tint", 20000)])), None);
            part(w, "a:band1V", false, None, Some((acc, &[("a:tint", 20000)])), None);
            part(w, "a:lastCol", true, None, None, None);
            part(w, "a:firstCol", true, None, None, None);
            part(w, "a:lastRow", true, None, None, None);
            part(w, "a:firstRow", true, None, None, Some((acc, &[], 12700)));
        }
        "light2" => {
            part(w, "a:wholeTbl", false, Some("dk1"), None, Some((acc, &[], 12700)));
            // Schema order: … lastCol, firstCol, lastRow, …, firstRow.
            part(w, "a:firstCol", true, None, None, None);
            part(w, "a:lastRow", true, None, None, None);
            part(w, "a:firstRow", true, Some("lt1"), Some((acc, &[])), Some((acc, &[], 12700)));
        }
        "dark1" => {
            part(w, "a:wholeTbl", false, Some("lt1"), Some((acc, &[("a:shade", 75000)])), Some(("lt1", &[], 12700)));
            part(w, "a:band1H", false, None, Some((acc, &[("a:shade", 60000)])), None);
            part(w, "a:band1V", false, None, Some((acc, &[("a:shade", 60000)])), None);
            part(w, "a:firstCol", true, None, None, None);
            part(w, "a:lastRow", true, None, None, None);
            part(w, "a:firstRow", true, Some("lt1"), Some(("dk1", &[])), None);
        }
        "medium4" => {
            part(w, "a:wholeTbl", false, Some("dk1"), Some((acc, &[("a:tint", 20000)])), Some((acc, &[], 9525)));
            part(w, "a:band1H", false, None, Some((acc, &[("a:tint", 40000)])), None);
            part(w, "a:band1V", false, None, Some((acc, &[("a:tint", 40000)])), None);
            part(w, "a:lastCol", true, None, None, None);
            part(w, "a:firstCol", true, None, None, None);
            part(w, "a:lastRow", true, None, None, None);
            part(w, "a:firstRow", true, None, Some((acc, &[("a:tint", 40000)])), None);
        }
        _ => {
            // medium2
            part(w, "a:wholeTbl", false, Some("dk1"), Some((acc, &[("a:tint", 20000)])), Some(("lt1", &[], 12700)));
            part(w, "a:band1H", false, None, Some((acc, &[("a:tint", 40000)])), None);
            part(w, "a:band1V", false, None, Some((acc, &[("a:tint", 40000)])), None);
            part(w, "a:lastCol", true, Some("lt1"), Some((acc, &[])), None);
            part(w, "a:firstCol", true, Some("lt1"), Some((acc, &[])), None);
            part(w, "a:lastRow", true, Some("lt1"), Some((acc, &[])), None);
            part(w, "a:firstRow", true, Some("lt1"), Some((acc, &[])), None);
        }
    }
    w.close();
}

/// `ppt/tableStyles.xml` with definitions for the styles in `used`: ours, generated, and those the
/// opened file defined (`defs`), written back as they were read. A generated style is named
/// `"{name_prefix} {label}"` (`"Acme Medium 2 Accent 1"`).
pub fn table_styles_xml(used: &[String], defs: &[crate::table::TableStyleDef], name_prefix: &str) -> Vec<u8> {
    table_styles_xml_with(used, defs.iter().map(|d| (d.id.as_str(), d.raw.as_str())), name_prefix, |raw| {
        crate::xmlx::parse(raw.as_bytes()).is_ok_and(|x| x.is(Local("tblStyle")))
    })
}

/// Write table style definitions without copying a caller's model or raw XML.
///
/// `defs` yields `(id, raw_xml)` in file order and must replay the same sequence when cloned.
/// `valid` retains the caller's bounded XML-admission policy; accepted fragments are emitted
/// verbatim. It must reject fragments the caller cannot safely preserve. The ordinary
/// [`table_styles_xml`] API continues to use this crate's bounded parser.
///
/// Input/output budgets remain caller-owned. Duplicate selection, case handling, and validation
/// order match [`table_styles_xml`]; invalid first definitions do not fall through to later ones.
pub fn table_styles_xml_with<'a>(
    used: &[String],
    defs: impl Iterator<Item = (&'a str, &'a str)> + Clone,
    name_prefix: &str,
    mut valid: impl FnMut(&str) -> bool,
) -> Vec<u8> {
    let mut w = Writer::document();
    w.tag("a:tblStyleLst").attr("xmlns:a", NS_A).attr("def", "{5C22544A-7EE6-4342-B048-85BDC9FD1C3A}").open();
    let names = crate::table::table_styles();
    // Indexes instead of scans: written ids (as given and ASCII lower-case), and the file's
    // definitions by lower-case id (the first wins).
    let mut done: std::collections::HashSet<&str> = std::collections::HashSet::new();
    let mut done_lower: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut def_of: std::collections::HashMap<String, &'a str> = std::collections::HashMap::new();
    for (id, raw) in defs.clone() {
        def_of.entry(id.to_ascii_lowercase()).or_insert(raw);
    }
    for s in used {
        if !done.insert(s.as_str()) {
            continue;
        }
        done_lower.insert(s.to_ascii_lowercase());
        if let Some(raw) = def_of.get(&s.to_ascii_lowercase())
            && valid(raw)
        {
            w.raw(raw);
            continue;
        }
        let (_, define) = guid_for_style(s);
        if !define {
            continue;
        }
        let name = names.iter().find(|(id, _)| id == s).map(|(_, n)| format!("{name_prefix} {n}")).unwrap_or_else(|| s.clone());
        style_def(&mut w, s, &name);
    }
    // Styles the file defined but no table uses still belong to the deck.
    for (id, raw) in defs {
        if done_lower.contains(&id.to_ascii_lowercase()) {
            continue;
        }
        if valid(raw) {
            done_lower.insert(id.to_ascii_lowercase());
            w.raw(raw);
        }
    }
    w.close();
    w.into_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn borrowed_writer_preserves_model_api_and_validation_order() {
        let defs = [
            crate::table::TableStyleDef { id: "custom".into(), raw: "<tblStyle/>".into(), ..Default::default() },
            crate::table::TableStyleDef { id: "CUSTOM".into(), raw: "<tblStyle duplicate=\"1\"/>".into(), ..Default::default() },
        ];
        let used = vec!["custom".into(), "custom".into(), "light1-accent1".into()];
        let borrowed = || defs.iter().map(|d| (d.id.as_str(), d.raw.as_str()));
        assert_eq!(
            table_styles_xml(&used, &defs, "App"),
            table_styles_xml_with(&used, borrowed(), "App", |raw| { crate::xmlx::parse(raw.as_bytes()).is_ok_and(|x| x.is(Local("tblStyle"))) })
        );
        let mut checked = Vec::new();
        let bytes = table_styles_xml_with(&used, borrowed(), "App", |raw| {
            checked.push(raw.to_owned());
            false
        });
        assert_eq!(checked, ["<tblStyle/>"]);
        assert!(!String::from_utf8(bytes).unwrap().contains("duplicate="));
    }

    #[test]
    fn style_parts_follow_schema_order() {
        const ORDER: [&str; 14] = [
            "tblBg", "wholeTbl", "band1H", "band2H", "band1V", "band2V", "lastCol", "firstCol", "lastRow", "seCell", "swCell", "firstRow", "neCell",
            "nwCell",
        ];
        let used: Vec<String> = crate::table::table_styles().into_iter().map(|(id, _)| id).collect();
        let d = crate::xmlx::parse(&table_styles_xml(&used, &[], "Test")).unwrap();
        let mut n = 0;
        for st in d.children(Local("tblStyle")) {
            n += 1;
            let pos: Vec<usize> = st.elements().map(|e| ORDER.iter().position(|o| *o == e.local()).unwrap()).collect();
            assert!(pos.windows(2).all(|w| w[0] < w[1]), "{:?}: {pos:?}", st.attr_local("styleName"));
        }
        assert!(n > 25);
    }

    #[test]
    fn guids_round_trip() {
        for (id, _) in crate::table::table_styles() {
            let (g, _) = guid_for_style(&id);
            assert_eq!(style_from_guid(&g), id, "{id} via {g}");
            assert_eq!(g.len(), 38);
        }
        assert_eq!(style_from_guid("{5C22544A-7EE6-4342-B048-85BDC9FD1C3A}"), "medium2-accent1");
        // PowerPoint's own of the family, which files refer to without a definition.
        assert_eq!(guid_for_style("medium2-accent2"), ("{21E4AEA4-8DFA-4A89-87EB-49C32662AFE0}".into(), false));
        assert_eq!(guid_for_style("medium2-accent6"), ("{93296810-A885-4BE3-A3E7-6D5BEEA58F35}".into(), false));
        assert_eq!(style_from_guid("{21E4AEA4-8DFA-4A89-87EB-49C32662AFE8}"), "medium2-accent2", "as older versions wrote it");
        assert_eq!(style_from_guid("{ABCDEF00-0000-0000-0000-000000000000}"), "{ABCDEF00-0000-0000-0000-000000000000}");
    }
}
