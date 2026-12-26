//! New character shapes, paragraph shapes, border fills and fonts in an HWP 5.0 DocInfo stream.
//!
//! 본 제품은 한글과컴퓨터의 한글 문서 파일(.hwp) 공개 문서를 참고하여 개발하였습니다.
//!
//! The new-file writer ([`crate::new`]) makes DocInfo from the header of the HWPX it wrote: each
//! shape becomes a record, an empty record of its kind with the fields set that the XML holds. A
//! field is set only when its XML differs from what the record holds already, so a record copied
//! from a file's own keeps what the XML does not hold (shadow colours, emphasis marks, border
//! offsets ...).
//!
//! Field positions are those the reader decodes ([`crate::read`](mod@crate::read)): from Hancom's document, with
//! what the files showed (margins stored doubled, the underline shape table shifted by one).

use crate::enc::{child, put, put_bits, u32_at};
use crate::read::LANGS;
use crate::read::{ALIGNS, HEADINGS, LINE_SPACING, LINE_TYPES, LINE_WIDTHS};
use craft_hwpx::owpml::Element;

/// "#RRGGBB" (or "none") as a COLORREF.
pub(crate) fn colorref(v: &str) -> Option<u32> {
    if v == "none" {
        return Some(0xFFFF_FFFF);
    }
    let h = v.strip_prefix('#')?;
    let n = u32::from_str_radix(h.get(..6)?, 16).ok()?;
    Some(((n >> 16) & 0xFF) | (n & 0xFF00) | ((n & 0xFF) << 16))
}

fn attr<'a>(e: &'a Element, name: &str) -> &'a str {
    e.get(name).unwrap_or("")
}

/// A child's attribute, or "" when the child or attribute is missing.
fn child_attr<'a>(e: &'a Element, tag: &str, name: &str) -> &'a str {
    child(e, tag).map(|c| attr(c, name)).unwrap_or("")
}

fn num(v: &str) -> i64 {
    v.trim().parse().unwrap_or(0)
}

fn index(table: &[&str], v: &str) -> Option<u32> {
    table.iter().position(|t| *t == v).map(|i| i as u32)
}

/// A character shape record `d` (the source's) with the fields where `new` differs from `old`.
pub(crate) fn patch_char(d: &mut [u8], old: &Element, new: &Element) {
    let differs = |name: &str| attr(old, name) != attr(new, name);
    if differs("height") {
        put(d, 42, &(num(attr(new, "height")) as i32).to_le_bytes());
    }
    for (name, o) in [("textColor", 52), ("shadeColor", 60)] {
        if differs(name)
            && let Some(c) = colorref(attr(new, name))
        {
            put(d, o, &c.to_le_bytes());
        }
    }
    if differs("borderFillIDRef") {
        put(d, 68, &(num(attr(new, "borderFillIDRef")) as u16).to_le_bytes());
    }
    // per language: font ids (WORD), ratio, spacing, relative size, offset (one byte each)
    for (tag, base, width) in [("hh:fontRef", 0usize, 2usize), ("hh:ratio", 14, 1), ("hh:spacing", 21, 1), ("hh:relSz", 28, 1), ("hh:offset", 35, 1)]
    {
        for (k, a) in LANGS.iter().enumerate() {
            let (o, n) = (child_attr(old, tag, a), child_attr(new, tag, a));
            if o == n || n.is_empty() {
                continue;
            }
            let v = num(n);
            if width == 2 {
                put(d, base + 2 * k, &(v as u16).to_le_bytes());
            } else {
                put(d, base + k, &[v as u8]);
            }
        }
    }
    let flag = |e: &Element, tag: &str| child(e, tag).is_some();
    for (tag, bit) in [("hh:italic", 0), ("hh:bold", 1), ("hh:emboss", 13), ("hh:engrave", 14), ("hh:supscript", 15), ("hh:subscript", 16)] {
        if flag(old, tag) != flag(new, tag) {
            put_bits(d, 46, bit, 1, u32::from(flag(new, tag)));
        }
    }
    // a line kind written explicitly as NONE is the same as none written
    let kind = |e: &Element, tag: &str, a: &str| match child_attr(e, tag, a) {
        "" | "NONE" => "NONE".to_string(),
        v => v.to_string(),
    };
    let underline = |e: &Element| (kind(e, "hh:underline", "type"), child_attr(e, "hh:underline", "shape").to_string());
    if underline(old) != underline(new) {
        let (t, shape) = underline(new);
        put_bits(
            d,
            46,
            2,
            2,
            if t == "NONE" {
                0
            } else if t == "TOP" {
                3
            } else {
                1
            },
        );
        if t != "NONE" {
            put_bits(d, 46, 4, 4, index(LINE_TYPES, &shape).unwrap_or(1).saturating_sub(1));
        }
    }
    if child_attr(old, "hh:underline", "color") != child_attr(new, "hh:underline", "color")
        && let Some(c) = colorref(child_attr(new, "hh:underline", "color"))
    {
        put(d, 56, &c.to_le_bytes());
    }
    let strike = |e: &Element| kind(e, "hh:strikeout", "shape");
    if strike(old) != strike(new) {
        let s = strike(new);
        put_bits(d, 46, 18, 3, u32::from(s != "NONE"));
        if s != "NONE" {
            put_bits(d, 46, 26, 4, index(LINE_TYPES, &s).unwrap_or(1).saturating_sub(1));
        }
    }
    if kind(old, "hh:outline", "type") != kind(new, "hh:outline", "type") {
        put_bits(d, 46, 8, 3, u32::from(kind(new, "hh:outline", "type") != "NONE"));
    }
    if kind(old, "hh:shadow", "type") != kind(new, "hh:shadow", "type") {
        put_bits(d, 46, 11, 2, u32::from(kind(new, "hh:shadow", "type") != "NONE"));
    }
}

/// A paragraph shape record `d` with the fields where `new` differs from `old`.
pub(crate) fn patch_para(d: &mut [u8], old: &Element, new: &Element) {
    let align = |e: &Element| child_attr(e, "hh:align", "horizontal").to_string();
    if align(old) != align(new) {
        put_bits(d, 0, 2, 3, index(ALIGNS, &align(new)).unwrap_or(0));
    }
    let heading = |e: &Element| ["type", "idRef", "level"].map(|a| child_attr(e, "hh:heading", a).to_string());
    if heading(old) != heading(new) {
        let [t, id, level] = heading(new);
        put_bits(d, 0, 23, 2, index(HEADINGS, &t).unwrap_or(0));
        put_bits(d, 0, 25, 3, num(&level) as u32);
        put(d, 30, &(num(&id) as u16).to_le_bytes());
    }
    for (a, bit) in [("widowOrphan", 16), ("keepWithNext", 17), ("keepLines", 18), ("pageBreakBefore", 19)] {
        let (o, n) = (child_attr(old, "hh:breakSetting", a), child_attr(new, "hh:breakSetting", a));
        if o != n && !n.is_empty() {
            put_bits(d, 0, bit, 1, u32::from(n == "1"));
        }
    }
    let word = |e: &Element| child_attr(e, "hh:breakSetting", "breakNonLatinWord") == "BREAK_WORD";
    if word(old) != word(new) {
        put_bits(d, 0, 7, 1, u32::from(word(new)));
    }
    // margins are stored doubled (see the reader)
    let margin = |e: &Element, tag: &str| child(e, "hh:margin").map(|m| child_attr(m, tag, "value").to_string()).unwrap_or_default();
    for (tag, o) in [("hc:intent", 12), ("hc:left", 4), ("hc:right", 8), ("hc:prev", 16), ("hc:next", 20)] {
        if margin(old, tag) != margin(new, tag) {
            put(d, o, &((num(&margin(new, tag)) * 2) as i32).to_le_bytes());
        }
    }
    let spacing = |e: &Element| ["type", "value"].map(|a| child_attr(e, "hh:lineSpacing", a).to_string());
    if spacing(old) != spacing(new) {
        let [t, v] = spacing(new);
        let t = index(LINE_SPACING, &t).unwrap_or(0);
        // a line height other than a percentage is stored doubled, like the margins (see the
        // reader)
        let v = if t == 0 { num(&v) } else { num(&v).saturating_mul(2) } as u32;
        if d.len() >= 54 {
            put_bits(d, 46, 0, 5, t);
            put(d, 50, &v.to_le_bytes());
        } else {
            put_bits(d, 0, 0, 2, t);
            put(d, 24, &v.to_le_bytes());
        }
    }
    if attr(old, "tabPrIDRef") != attr(new, "tabPrIDRef") {
        put(d, 28, &(num(attr(new, "tabPrIDRef")) as u16).to_le_bytes());
    }
    if child_attr(old, "hh:border", "borderFillIDRef") != child_attr(new, "hh:border", "borderFillIDRef") {
        put(d, 32, &(num(child_attr(new, "hh:border", "borderFillIDRef")) as u16).to_le_bytes());
    }
}

/// A border fill record for `new` (a generated cell's: four sides and maybe a solid fill), made
/// from a record of the same fill kind when the document has one.
pub(crate) fn border_fill(templates: &[&[u8]], new: &Element) -> Vec<u8> {
    let face = child(new, "hc:fillBrush").and_then(|f| child(f, "hc:winBrush")).map(|w| attr(w, "faceColor"));
    let solid = face.and_then(colorref);
    let kind = |d: &[u8]| u32_at(d, 32) & 7;
    let template = templates.iter().find(|d| kind(d) == if solid.is_some() { 1 } else { 0 } && d.len() >= 36).or(templates.first());
    let mut d = template.map(|t| t.to_vec()).unwrap_or_else(|| vec![0u8; 40]);
    d.resize(d.len().max(36), 0);
    match solid {
        Some(c) if kind(&d) == 1 => put(&mut d, 36, &c.to_le_bytes()),
        Some(c) => {
            // no solid template: fill kind 1, colour, hatch colour, no hatch; then the extra size
            d.truncate(32);
            d.extend_from_slice(&1u32.to_le_bytes());
            d.extend_from_slice(&c.to_le_bytes());
            d.extend_from_slice(&0u32.to_le_bytes());
            d.extend_from_slice(&u32::MAX.to_le_bytes());
            d.extend_from_slice(&0u32.to_le_bytes());
            d.push(0);
        }
        None if kind(&d) != 0 => {
            d.truncate(32);
            d.extend_from_slice(&[0u8; 8]);
        }
        None => {}
    }
    put(&mut d, 0, &0u16.to_le_bytes()); // no slashes
    for (k, tag) in ["hh:leftBorder", "hh:rightBorder", "hh:topBorder", "hh:bottomBorder"].iter().enumerate() {
        let o = 2 + 6 * k;
        let t = index(LINE_TYPES, child_attr(new, tag, "type")).unwrap_or(0);
        let w = index(LINE_WIDTHS, child_attr(new, tag, "width")).unwrap_or(0);
        put(&mut d, o, &[t as u8, w as u8]);
        put(&mut d, o + 2, &colorref(child_attr(new, tag, "color")).unwrap_or(0).to_le_bytes());
    }
    d
}

/// A font name record (no substitute or type information).
pub(crate) fn face_name(name: &str) -> Vec<u8> {
    let w: Vec<u16> = name.encode_utf16().take(u16::MAX as usize).collect();
    let mut d = vec![0u8];
    d.extend_from_slice(&(w.len() as u16).to_le_bytes());
    d.extend(w.iter().flat_map(|c| c.to_le_bytes()));
    d
}
