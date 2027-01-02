//! Custom document properties (`docProps/custom.xml`, ECMA-376 Part 1 §22.3). Citation
//! managers keep their document preferences here (Zotero: `ZOTERO_PREF_1`…), so they must
//! survive a round trip intact.

use craft_wordmodel::CustomProp;

use crate::xml::{El, MAX_DEPTH, Node, W, esc};

/// The format identifier every custom property carries (§22.3.2.2).
const FMTID: &str = "{D5CDD505-2E9C-101B-9397-08002B2CF9AE}";
/// Most properties we keep from one file.
const MAX_PROPS: usize = 10_000;

/// Simple variant types kept as text.
const SIMPLE: &[&str] = &[
    "lpwstr", "lpstr", "bstr", "i1", "i2", "i4", "i8", "int", "ui1", "ui2", "ui4", "ui8", "uint", "r4", "r8", "decimal", "bool", "date", "filetime",
    "cy", "error", "clsid",
];

/// Properties of a parsed `docProps/custom.xml` root.
pub fn read(root: &El) -> Vec<CustomProp> {
    let mut out = Vec::new();
    for p in root.els().filter(|e| e.local() == "property").take(MAX_PROPS) {
        let Some(name) = p.attr("name").filter(|n| !n.is_empty()) else { continue };
        let Some(v) = p.els().next() else { continue };
        let kind = v.local();
        let prop = if SIMPLE.contains(&kind) {
            CustomProp {
                name: name.to_string(),
                kind: kind.to_string(),
                value: v.text(),
                link_target: p.attr("linkTarget").map(str::to_string),
                odf_user_field: false,
            }
        } else {
            let mut xml = String::new();
            el_xml(v, &mut xml, 0);
            CustomProp {
                name: name.to_string(),
                kind: "raw".into(),
                value: xml,
                link_target: p.attr("linkTarget").map(str::to_string),
                odf_user_field: false,
            }
        };
        out.push(prop);
    }
    out
}

/// `docProps/custom.xml` for `props`.
pub fn write(props: &[CustomProp]) -> Vec<u8> {
    let mut w = W::new();
    w.open(
        "Properties",
        &[
            ("xmlns", "http://schemas.openxmlformats.org/officeDocument/2006/custom-properties"),
            ("xmlns:vt", "http://schemas.openxmlformats.org/officeDocument/2006/docPropsVTypes"),
        ],
    );
    // Property ids start at 2 (§22.3.2.2).
    for (pid, p) in (2u32..).zip(props.iter().filter(|p| !p.name.is_empty())) {
        if p.kind == "raw" && !raw_is_wellformed(&p.value) {
            continue;
        }
        let pid = pid.to_string();
        let mut attrs = vec![("fmtid", FMTID), ("pid", &pid), ("name", &p.name)];
        if let Some(target) = &p.link_target {
            attrs.push(("linkTarget", target));
        }
        w.open("property", &attrs);
        if p.kind == "raw" {
            w.raw(&p.value);
        } else {
            let kind = if SIMPLE.contains(&p.kind.as_str()) { p.kind.as_str() } else { "lpwstr" };
            w.leaf(&format!("vt:{kind}"), &[], &p.value);
        }
        w.close("property");
    }
    w.close("Properties");
    w.into_bytes()
}

/// The namespace of `dt:dt`, a property's type in Word 2003 XML.
pub(crate) const DT_NS: &str = "uuid:C2F41010-65B3-11d1-A29F-00AA00C14882";

/// Properties of `o:CustomDocumentProperties` in Word 2003 XML (Office 2003 XML Reference Schemas,
/// Common Properties): an element per property, named after it, with its type in `dt:dt`.
pub(crate) fn read_2003(root: &El) -> Vec<CustomProp> {
    let prop = |e: &El| {
        let text = e.text();
        let value = text.trim();
        let (kind, value) = match e.attr("dt:dt").unwrap_or_default() {
            "float" if value.parse::<i32>().is_ok() => ("i4", value.to_string()),
            "float" if value.parse::<f64>().is_ok_and(f64::is_finite) => ("r8", value.to_string()),
            "boolean" => truth(value).map_or(("lpwstr", text), |b| ("bool", b.to_string())),
            // The schemas' text says `date`, their example and Word `dateTime.tz`.
            "date" | "dateTime.tz" => timestamp(value).map_or(("lpwstr", text), |t| ("filetime", t)),
            _ => ("lpwstr", text),
        };
        CustomProp {
            name: decode_name(e.local()),
            kind: kind.into(),
            value,
            link_target: e.attr("o:link").map(str::to_string),
            odf_user_field: false,
        }
    };
    root.els().take(MAX_PROPS).map(prop).filter(|p| !p.name.is_empty()).collect()
}

/// `o:CustomDocumentProperties` for `props`, or `None` when it would be empty. Vectors and blobs
/// have no type in Word 2003 XML and are left out.
pub(crate) fn write_2003(props: &[CustomProp]) -> Option<El> {
    let kids: Vec<Node> = props
        .iter()
        .filter(|p| !p.name.is_empty() && p.kind != "raw")
        .map(|p| {
            let value = p.value.trim();
            let (kind, value) = match p.kind.as_str() {
                "i1" | "i2" | "i4" | "i8" | "int" | "ui1" | "ui2" | "ui4" | "ui8" | "uint" | "r4" | "r8" | "decimal" | "cy"
                    if value.parse::<f64>().is_ok_and(f64::is_finite) =>
                {
                    ("float", value)
                }
                "bool" if truth(value) == Some(true) => ("boolean", "1"),
                "bool" if truth(value) == Some(false) => ("boolean", "0"),
                "date" | "filetime" if timestamp(value).is_some() => ("dateTime.tz", value),
                _ => ("string", p.value.as_str()),
            };
            let mut attrs = vec![("dt:dt".to_string(), kind.to_string())];
            attrs.extend(p.link_target.iter().map(|t| ("link".to_string(), t.clone())));
            Node::El(El { name: format!("o:{}", encode_name(&p.name)), attrs, kids: vec![Node::Text(value.to_string())] })
        })
        .collect();
    (!kids.is_empty()).then(|| El { name: "o:CustomDocumentProperties".into(), attrs: Vec::new(), kids })
}

/// An XML Schema boolean.
fn truth(value: &str) -> Option<bool> {
    match value {
        "1" => Some(true),
        "0" => Some(false),
        _ if value.eq_ignore_ascii_case("true") => Some(true),
        _ if value.eq_ignore_ascii_case("false") => Some(false),
        _ => None,
    }
}

/// An XML Schema date or date and time as a date and time: a date alone is its midnight, in its
/// own zone or else UTC. `None` for what is neither.
fn timestamp(value: &str) -> Option<String> {
    let valid = |t: &str| t.parse::<jiff::Timestamp>().is_ok();
    if value.contains('T') {
        return (valid(value) || valid(&format!("{value}Z"))).then(|| value.to_string());
    }
    let (date, zone) = value.split_at_checked(10)?;
    let whole = format!("{date}T00:00:00{}", if zone.is_empty() { "Z" } else { zone });
    valid(&whole).then_some(whole)
}

/// A property's name as an element name: what can't stand in one is `_xHHHH_`, a UTF-16 unit each.
fn encode_name(name: &str) -> String {
    let mut out = String::new();
    for (i, c) in name.char_indices() {
        let plain = match c {
            '_' => escape_at(&name[i..]).is_none(),
            '0'..='9' | '-' | '.' => i > 0,
            _ => c.is_ascii_alphabetic(),
        };
        if plain {
            out.push(c);
        } else {
            for unit in c.encode_utf16(&mut [0; 2]) {
                out.push_str(&format!("_x{unit:04X}_"));
            }
        }
    }
    out
}

/// The name [`encode_name`] was given.
fn decode_name(name: &str) -> String {
    let mut units = Vec::new();
    let mut rest = name;
    while let Some(c) = rest.chars().next() {
        if let Some(unit) = escape_at(rest) {
            units.push(unit);
            rest = &rest[ESCAPE_LEN..];
        } else {
            units.extend_from_slice(c.encode_utf16(&mut [0; 2]));
            rest = &rest[c.len_utf8()..];
        }
    }
    String::from_utf16_lossy(&units)
}

/// The length of `_xHHHH_`.
const ESCAPE_LEN: usize = 7;

/// The UTF-16 unit of the `_xHHHH_` that `s` starts with.
fn escape_at(s: &str) -> Option<u16> {
    let hex = s.get(..ESCAPE_LEN)?.strip_prefix("_x")?.strip_suffix('_')?;
    hex.bytes().all(|b| b.is_ascii_hexdigit()).then(|| u16::from_str_radix(hex, 16).ok())?
}

/// A raw value is written only if it parses inside a `vt`-namespaced wrapper.
fn raw_is_wellformed(xml: &str) -> bool {
    let doc = format!(r#"<x xmlns:vt="http://schemas.openxmlformats.org/officeDocument/2006/docPropsVTypes">{xml}</x>"#);
    crate::xml::parse(doc.as_bytes()).is_ok()
}

/// Serialise an element with its canonical prefixes.
fn el_xml(e: &El, out: &mut String, depth: usize) {
    if depth > MAX_DEPTH {
        return;
    }
    out.push('<');
    out.push_str(&e.name);
    for (k, v) in &e.attrs {
        if k.starts_with("xmlns") {
            continue;
        }
        out.push(' ');
        out.push_str(k);
        out.push_str("=\"");
        out.push_str(&esc(v));
        out.push('"');
    }
    if e.kids.is_empty() {
        out.push_str("/>");
        return;
    }
    out.push('>');
    for k in &e.kids {
        match k {
            Node::El(c) => el_xml(c, out, depth + 1),
            Node::Text(t) => out.push_str(&esc(t)),
        }
    }
    out.push_str("</");
    out.push_str(&e.name);
    out.push('>');
}
