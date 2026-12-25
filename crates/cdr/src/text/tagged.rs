//! Text with length-prefixed styles in X6/X7 `txsm` chunks (R100–R101).

use std::sync::Arc;

use serde_json::Value;

use super::{Refused, Txsm, Unit, Walk, units, weight};
use crate::bytes::Rd;
use crate::model::{Align, Color};
use crate::records::MAX_NAME;

pub(super) const VERSIONS: std::ops::Range<u16> = 1600..1800;
/// Limit JSON size before decoding, in addition to the total text budget.
const MAX_STYLE_BYTES: usize = 64 * 1024;

#[derive(Debug, PartialEq)]
pub(crate) struct Paragraph {
    pub(crate) align: Align,
    pub(crate) looks: Vec<Look>,
    pub(crate) chars: Vec<(usize, Unit)>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Look {
    pub(crate) font: Option<Arc<str>>,
    pub(crate) charset: u16,
    pub(crate) size: Option<f64>,
    pub(crate) weight: u16,
    pub(crate) italic: bool,
    pub(crate) fill: Option<Option<Color>>,
}

pub(super) fn read(bytes: &[u8], version: u16, left: usize) -> Result<Txsm, Refused> {
    let mut r = Rd::new(bytes);
    let mut walk = Walk { on_path: false, frames: 0, left, over: false };
    let mut damaged = false;
    let mut approximated = false;
    let (tagged, point) = parse(&mut r, version, &mut walk, &mut approximated, &mut damaged).filter(|_| r.left() == 0).ok_or(if walk.over {
        Refused::Limit
    } else {
        Refused::Damaged
    })?;
    Ok(Txsm {
        paras: Vec::new(),
        tagged: Some(tagged),
        point,
        on_path: walk.on_path,
        approximated,
        damaged,
        taken: left - walk.left,
        frames: walk.frames,
    })
}

fn parse(r: &mut Rd<'_>, version: u16, walk: &mut Walk, approximated: &mut bool, damaged: &mut bool) -> Option<(Vec<Paragraph>, bool)> {
    let point = r.u32()? != 0;
    r.skip(32)?;
    let layout = r.u16()?;
    if !matches!(layout, 1500 | 1600 | 1700 | 1800) {
        return None;
    }
    r.skip(3)?;
    let frames = r.u32()? as usize;
    if frames == 0 || frames > r.left() / 64 {
        return None;
    }
    *approximated |= frames > 1;
    walk.frames = frames;
    for _ in 0..frames {
        r.skip(52)?;
        if r.u32()? != 0 {
            walk.on_path = true;
            r.skip(40)?;
        }
        r.skip(8)?;
        if !point {
            r.skip(16)?;
            let data = sized(r, code_unit_bytes(version))?;
            let frame = json(data, version, walk, approximated)?;
            *approximated |= frame.get("frame").and_then(|f| f.get("columns")).and_then(Value::as_array).is_some_and(|cols| cols.len() > 1);
        }
    }
    let count = r.u32()? as usize;
    if count > r.left() / 17 {
        return None;
    }
    walk.take(count)?;
    let mut paras = Vec::with_capacity(count);
    for _ in 0..count {
        paras.push(paragraph(r, version, layout, point, walk, approximated, damaged)?);
    }
    Some((paras, point))
}

fn paragraph(
    r: &mut Rd<'_>,
    version: u16,
    layout: u16,
    point: bool,
    walk: &mut Walk,
    approximated: &mut bool,
    damaged: &mut bool,
) -> Option<Paragraph> {
    r.skip(5)?;
    if point && r.u8()? == 1 {
        r.skip(64)?;
    }
    let extra = if !point && (1600..1700).contains(&layout) { style(r, version, walk, approximated)? } else { Value::Null };
    walk.take(1)?; // The paragraph's default character style.
    let base = style(r, version, walk, approximated)?;
    let align = alignment(base.pointer("/paragraph/justify").or_else(|| extra.pointer("/paragraph/justify")), approximated);
    let mut default = Look { weight: 400, ..Look::default() };
    apply(&mut default, &extra, approximated, damaged);
    apply(&mut default, &base, approximated, damaged);
    let count = r.u32()? as usize;
    if count > r.left() / 6 {
        return None;
    }
    walk.take(count)?;
    let mut looks = Vec::with_capacity(count.clamp(1, 128));
    for i in 0..count {
        let style = override_style(r, version, walk, approximated)?;
        // The seven-bit selector cannot name any override after the first 128.
        if i < 128 {
            let mut look = default.clone();
            apply(&mut look, &style, approximated, damaged);
            looks.push(look);
        }
    }
    if looks.is_empty() {
        looks.push(default);
    }
    let n = r.u32()? as usize;
    if n > r.left() / 8 {
        return None;
    }
    walk.take(n)?;
    let mut descs = Vec::with_capacity(n);
    for _ in 0..n {
        let flags = r.u16()?;
        let at = usize::from(r.u8()? >> 1);
        r.skip(5)?;
        descs.push((flags, at));
    }
    let data = sized(r, 1)?;
    if r.u8()? != 0 {
        walk.on_path = true;
        r.skip(n.checked_mul(24)?)?;
    }
    let chars = units(&descs, data, version)?;
    if chars.iter().any(|(at, _)| *at >= looks.len()) {
        return None;
    }
    Some(Paragraph { align, looks, chars })
}

fn override_style(r: &mut Rd<'_>, version: u16, walk: &mut Walk, approximated: &mut bool) -> Option<Value> {
    r.skip(2)?;
    let properties = r.u16()?;
    let flags = r.u16()?;
    if properties == 0x3fff && flags & 1 != 0 {
        let _ = sized(r, code_unit_bytes(version))?;
        *approximated = true;
    }
    if flags & 4 != 0 {
        let _ = sized(r, 2)?; // Locale, UTF-16LE in both versions.
    }
    if properties != 0 || flags & 4 != 0 { style(r, version, walk, approximated) } else { Some(Value::Null) }
}

fn code_unit_bytes(version: u16) -> usize {
    if version >= 1700 { 1 } else { 2 }
}

fn sized<'a>(r: &mut Rd<'a>, unit: usize) -> Option<&'a [u8]> {
    let len = (r.u32()? as usize).checked_mul(unit)?;
    r.bytes(len)
}

fn style(r: &mut Rd<'_>, version: u16, walk: &mut Walk, approximated: &mut bool) -> Option<Value> {
    let data = sized(r, code_unit_bytes(version))?;
    json(data, version, walk, approximated)
}

fn json(data: &[u8], version: u16, walk: &mut Walk, approximated: &mut bool) -> Option<Value> {
    if data.len() > MAX_STYLE_BYTES {
        walk.over = true;
        return None;
    }
    // Style strings can be far bigger than the text. Charge the scan and cache proportionally.
    walk.take(data.len().div_ceil(32))?;
    if data.is_empty() {
        return Some(Value::Null);
    }
    let val = if version >= 1700 {
        serde_json::from_slice::<Value>(data).ok()
    } else {
        let units: Vec<_> = data.as_chunks::<2>().0.iter().copied().map(u16::from_le_bytes).collect();
        String::from_utf16(&units).ok().and_then(|s| serde_json::from_str(&s).ok())
    };
    // The framing was valid; keep its characters even where the style cannot be interpreted.
    *approximated |= !val.as_ref().is_some_and(Value::is_object);
    Some(val.filter(Value::is_object).unwrap_or(Value::Null))
}

fn apply(look: &mut Look, style: &Value, approximated: &mut bool, damaged: &mut bool) {
    let Some(characters) = style.get("character") else { return };
    if let Some(latin) = characters.get("latin") {
        if let Some(name) = latin.get("font").and_then(Value::as_str).filter(|name| !name.trim().is_empty()) {
            if name.chars().take(MAX_NAME + 1).count() <= MAX_NAME {
                look.font = Some(Arc::from(name));
            } else {
                *approximated = true;
            }
        }
        if let Some(charset) = obj_num(latin, "charset").and_then(|n| u16::try_from(n).ok()) {
            look.charset = charset;
        }
        if let Some(size) = obj_num(latin, "size") {
            if size > 0 {
                look.size = Some(f64::from(size) * 72.0 / 254_000.0);
            } else {
                *damaged = true;
            }
        }
        if let Some(flags) = obj_num(latin, "weight").and_then(|n| u32::try_from(n).ok()) {
            look.weight = weight(flags).0;
        }
        if let Some(italic) = obj_num(latin, "italic") {
            look.italic = italic != 0;
        }
        *approximated |= ["underline", "overline", "strikeout", "script"].iter().any(|k| obj_num(latin, k).is_some_and(|n| n != 0));
    }
    *approximated |= ["angle", "h_shift", "v_shift"].iter().any(|k| obj_num(characters, k).is_some_and(|n| n != 0));
    *approximated |= characters.pointer("/outline/type").and_then(number).is_some_and(|n| n != 0);
    if let Some(fill) = characters.get("fill") {
        match obj_num(fill, "type") {
            Some(0) => look.fill = Some(None),
            Some(1) => match fill.get("primaryColor").and_then(Value::as_str).and_then(color) {
                Some(c) => look.fill = Some(Some(c)),
                None => *approximated = true,
            },
            Some(_) => *approximated = true,
            None => {}
        }
    }
}

fn obj_num(value: &Value, key: &str) -> Option<i32> {
    number(value.get(key)?)
}

fn number(value: &Value) -> Option<i32> {
    match value {
        Value::String(s) => s.parse().ok(),
        Value::Number(n) => i32::try_from(n.as_i64()?).ok(),
        _ => None,
    }
}

fn alignment(value: Option<&Value>, approximated: &mut bool) -> Align {
    match value.and_then(number) {
        None | Some(0) => Align::None,
        Some(1) => Align::Left,
        Some(2) => Align::Center,
        Some(3) => Align::Right,
        Some(4) => Align::Justify,
        Some(5) => Align::ForceJustify,
        Some(_) => {
            *approximated = true;
            Align::None
        }
    }
}

/// Solid process colors. Palette links, overprint and compound colors are not inferred.
fn color(value: &str) -> Option<Color> {
    let mut parts = value.split(',');
    let model = parts.next()?;
    parts.next()?; // Palette name.
    let mut channel = |max: u8| {
        let n = parts.next()?.parse::<u8>().ok()?;
        (n <= max).then(|| f32::from(n) / f32::from(max))
    };
    match model {
        "RGB255" => Some(Color::Rgb([channel(255)?, channel(255)?, channel(255)?])),
        "CMYK255" | "CMYK" => {
            let max = if model == "CMYK255" { 255 } else { 100 };
            Some(Color::Cmyk([channel(max)?, channel(max)?, channel(max)?, channel(max)?]))
        }
        _ => None,
    }
}
