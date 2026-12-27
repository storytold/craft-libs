//! Read-only MS-OFORMS (2025-08-19), §§2.1.1.2, 2.2.1, 2.2.4, 2.2.5, 2.2.10.
//! Cached controls and bounded Frame/MultiPage/Page trees are imported. Unsupported semantics reject
//! the entire form; original streams stay in Project and are never rewritten here.
use serde_json::{Value as Json, json};
use std::collections::BTreeSet;

type R<T> = Result<T, String>;
const LIMIT: usize = 8 << 20;
const MAX_CONTROLS: usize = 256;

struct Reader<'a> {
    data: &'a [u8],
    at: usize,
}
impl<'a> Reader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, at: 0 }
    }
    fn take(&mut self, n: usize) -> R<&'a [u8]> {
        let end = self.at.checked_add(n).ok_or("MS-OFORMS size overflow")?;
        let bytes = self.data.get(self.at..end).ok_or("truncated MS-OFORMS record")?;
        self.at = end;
        Ok(bytes)
    }
    fn raw(&mut self, n: usize) -> R<u64> {
        let mut v = 0u64;
        for (i, b) in self.take(n)?.iter().enumerate() {
            v |= u64::from(*b) << (i * 8);
        }
        Ok(v)
    }
    fn align(&mut self, n: usize) -> R<()> {
        let pad = (n - self.at % n) % n;
        self.take(pad).map(|_| ())
    }
    fn int(&mut self, n: usize) -> R<u64> {
        self.align(n)?;
        self.raw(n)
    }
    fn record(&mut self, version: u16) -> R<Reader<'a>> {
        if self.raw(2)? != u64::from(version) {
            return Err("unsupported MS-OFORMS record version".into());
        }
        let n = self.raw(2)? as usize;
        Ok(Reader::new(self.take(n)?))
    }
    fn done(&self) -> R<()> {
        if self.at == self.data.len() { Ok(()) } else { Err("unexpected data in MS-OFORMS record".into()) }
    }
    fn string(&mut self, encoded: u32) -> R<String> {
        let n = (encoded & 0x7fff_ffff) as usize;
        if n > 65536 {
            return Err("MSForms text exceeds 64 KiB".into());
        }
        let bytes = self.take(n)?;
        let value = if encoded & 0x8000_0000 != 0 {
            bytes.iter().map(|c| char::from(*c)).collect()
        } else {
            if !n.is_multiple_of(2) {
                return Err("invalid UTF-16 MSForms string".into());
            }
            let words = bytes
                .as_chunks::<2>()
                .0
                .iter()
                .map(|b| u16::from_le_bytes([b.first().copied().unwrap_or(0), b.get(1).copied().unwrap_or(0)]))
                .collect::<Vec<_>>();
            String::from_utf16(&words).map_err(|_| "invalid UTF-16 MSForms string")?
        };
        self.take((4 - n % 4) % 4)?;
        if value.len() > 65536 || value.contains('\0') {
            return Err("invalid or oversized MSForms string".into());
        }
        Ok(value)
    }
    fn pair(&mut self) -> R<(i32, i32)> {
        Ok((self.raw(4)? as u32 as i32, self.raw(4)? as u32 as i32))
    }
}

struct Props {
    mask: u64,
    values: [u64; 33],
}
impl Props {
    fn read(r: &mut Reader<'_>, width: usize, sizes: &[(usize, usize)], allowed: u64, required: u64) -> R<Self> {
        let mask = r.raw(width)?;
        if mask & !allowed != 0 || mask & required != required {
            return Err("invalid or unsupported MSForms property mask".into());
        }
        let mut p = Self { mask, values: [0; 33] };
        for &(bit, size) in sizes {
            if p.has(bit) {
                *p.values.get_mut(bit).ok_or("invalid property index")? = r.int(size)?;
            }
        }
        r.align(4)?;
        Ok(p)
    }
    fn has(&self, bit: usize) -> bool {
        self.mask & (1u64 << bit) != 0
    }
    fn val(&self, bit: usize, default: u64) -> u64 {
        if self.has(bit) { self.values.get(bit).copied().unwrap_or(default) } else { default }
    }
    fn text(&self, r: &mut Reader<'_>, bit: usize) -> R<String> {
        if self.has(bit) { r.string(self.val(bit, 0) as u32) } else { Ok(String::new()) }
    }
}
pub(crate) fn valid_name(s: &str) -> bool {
    !s.is_empty() && s.len() <= 31 && s.as_bytes().first().is_some_and(u8::is_ascii_alphabetic) && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}
fn point(n: i32) -> R<f32> {
    if !(0..=52916).contains(&n) {
        return Err("MSForms coordinate outside supported 0..1500 points".into());
    }
    Ok(n as f32 * 72.0 / 2540.0)
}
fn size(r: &mut Reader<'_>) -> R<(f32, f32)> {
    let (w, h) = r.pair()?;
    Ok((point(w)?, point(h)?))
}

const FORM_FIELDS: &[(usize, usize)] = &[
    (1, 4),
    (2, 4),
    (3, 4),
    (6, 4),
    (7, 1),
    (8, 1),
    (9, 1),
    (13, 4),
    (15, 2),
    (16, 1),
    (17, 1),
    (18, 4),
    (19, 4),
    (20, 2),
    (21, 2),
    (22, 4),
    (23, 1),
    (25, 1),
    (26, 4),
    (27, 4),
];
const SITE_FIELDS: &[(usize, usize)] = &[(0, 4), (1, 4), (2, 4), (3, 4), (4, 4), (5, 4), (6, 2), (7, 2), (9, 2), (11, 4), (12, 4), (13, 4), (14, 4)];
const MORPH_FIELDS: &[(usize, usize)] = &[
    (0, 4),
    (1, 4),
    (2, 4),
    (3, 4),
    (4, 1),
    (5, 1),
    (6, 1),
    (7, 1),
    (9, 2),
    (10, 4),
    (11, 2),
    (12, 2),
    (13, 2),
    (14, 2),
    (15, 2),
    (16, 1),
    (17, 1),
    (18, 1),
    (20, 1),
    (21, 1),
    (22, 4),
    (23, 4),
    (24, 4),
    (25, 4),
    (26, 4),
    (27, 2),
    (28, 2),
    (29, 2),
    (32, 4),
];
const LABEL_FIELDS: &[(usize, usize)] = &[(0, 4), (1, 4), (2, 4), (3, 4), (4, 4), (6, 1), (7, 4), (8, 2), (9, 2), (10, 2), (11, 2), (12, 2)];
const BUTTON_FIELDS: &[(usize, usize)] = &[(0, 4), (1, 4), (2, 4), (3, 4), (4, 4), (6, 1), (7, 2), (8, 2), (10, 2)];

fn font(r: &mut Reader<'_>) -> R<()> {
    let guid = r.take(16)?;
    if guid == [0x03, 0x52, 0xe3, 0x0b, 0x91, 0x8f, 0xce, 0x11, 0x9d, 0xe3, 0, 0xaa, 0, 0x4b, 0xb8, 0x51] {
        let fixed = r.take(10)?;
        if fixed.first() != Some(&1) {
            return Err("unsupported StdFont version".into());
        }
        let n = r.raw(1)? as usize;
        if n > 31 {
            return Err("invalid StdFont name".into());
        }
        r.take(n)?;
    } else if guid == [0x20, 0x09, 0xc2, 0xaf, 0x4e, 0xda, 0xce, 0x11, 0xb9, 0x43, 0, 0xaa, 0, 0x68, 0x87, 0xb4] {
        r.record(0x0200)?;
    } else {
        return Err("unsupported MSForms font GUID".into());
    }
    Ok(())
}

struct Site {
    id: u32,
    name: String,
    flags: u32,
    bytes: usize,
    class: u16,
    left: f32,
    top: f32,
}
fn site(r: &mut Reader<'_>) -> R<Site> {
    let mut body = r.record(0)?;
    let p = Props::read(&mut body, 4, SITE_FIELDS, 0x7bff, 0)?;
    let control_name = p.text(&mut body, 0)?;
    // A MultiPage's internal TabStrip may be unnamed. It is consumed only by
    // that container and is never published as a VBA-visible control.
    if !(valid_name(&control_name) || control_name.is_empty() && p.val(7, 0x7fff) == 18) {
        return Err("unsupported or invalid control name".into());
    }
    p.text(&mut body, 1)?;
    let (left, top) = if p.has(8) { size(&mut body)? } else { (0.0, 0.0) };
    p.text(&mut body, 11)?;
    p.text(&mut body, 12)?;
    if !p.text(&mut body, 13)?.is_empty() || !p.text(&mut body, 14)?.is_empty() {
        return Err("ControlSource/RowSource binding is not supported yet".into());
    }
    body.done()?;
    let flags = p.val(4, 0x33) as u32;
    let bytes = p.val(5, 0) as usize;
    if bytes > LIMIT {
        return Err("control stream exceeds 8 MiB".into());
    }
    Ok(Site { id: p.val(2, 0) as u32, name: control_name, flags, bytes, class: p.val(7, 0x7fff) as u16, left, top })
}

fn control(site: Site, data: &[u8], form_enabled: bool) -> R<Json> {
    let mut stream = Reader::new(data);
    let mut body = stream.record(0x0200)?;
    let morph = matches!(site.class, 15 | 23 | 24 | 25 | 26);
    let p = if morph {
        Props::read(&mut body, 8, MORPH_FIELDS, 0x1_bff7_ffff, 0x8000_0100)?
    } else if site.class == 17 {
        Props::read(&mut body, 4, BUTTON_FIELDS, 0x7ff, 1 << 5)?
    } else if site.class == 21 {
        Props::read(&mut body, 4, LABEL_FIELDS, 0x1fff, 1 << 5)?
    } else {
        return Err(format!("unsupported cached MSForms control type {}", site.class));
    };
    let (kind, caption, value, width, height, bits) = if morph {
        if p.has(27) || p.has(28) {
            return Err("control pictures/mouse icons are not supported yet".into());
        }
        let style = p.val(6, 1);
        let kind = match style {
            1 => "TextBox",
            2 => "ListBox",
            3 | 7 => "ComboBox",
            4 => "CheckBox",
            _ => return Err(format!("unsupported MorphData DisplayStyle {style}")),
        };
        if site.class != 15 && !matches!((site.class, kind), (23, "TextBox") | (24, "ListBox") | (25, "ComboBox") | (26, "CheckBox")) {
            return Err("inconsistent cached control type and DisplayStyle".into());
        }
        let (w, h) = size(&mut body)?;
        let v = p.text(&mut body, 22)?;
        let caption = p.text(&mut body, 23)?;
        p.text(&mut body, 32)?;
        let bits = p.val(0, 0x2c80081b) as u32;
        if p.val(9, 0) != 0 || p.val(3, 0) != 0 || bits & (1 << 31) != 0 || bits & (1 << 10) != 0 {
            return Err("PasswordChar, MaxLength, MultiLine or ColumnHeads requires additional control support".into());
        }
        let cols = p.val(13, 1) as u16 as i16;
        let text = p.val(12, u16::MAX as u64) as u16 as i16;
        if !(-1..=10).contains(&cols) || !(-1..=10).contains(&text) || p.val(11, 1) > 10 || p.val(21, 0) > 2 {
            return Err("unsupported list dimensions or binding properties".into());
        }
        if kind == "ListBox" && !v.is_empty() {
            return Err("persisted ListBox selection requires a supported data source".into());
        }
        let value = if kind == "CheckBox" {
            match v.as_str() {
                "" | "0" => json!(false),
                "1" | "-1" => json!(true),
                _ => return Err("tri-state CheckBox is not supported yet".into()),
            }
        } else {
            json!(v)
        };
        (kind, caption, value, w, h, bits)
    } else {
        let (pic, mouse) = if site.class == 17 { (7, 10) } else { (10, 12) };
        if p.has(pic) || p.has(mouse) {
            return Err("control pictures/mouse icons are not supported yet".into());
        }
        let caption = p.text(&mut body, 3)?;
        let (w, h) = size(&mut body)?;
        (if site.class == 17 { "CommandButton" } else { "Label" }, caption, Json::Null, w, h, p.val(2, if site.class == 17 { 0x1b } else { 0x80001b }) as u32)
    };
    body.done()?;
    // Every supported child has a length-delimited TextProps record, even when all defaults.
    stream.record(0x0200)?;
    let mut column_widths = Vec::new();
    if morph {
        let count = p.val(15, 0) as usize;
        if count > 10 {
            return Err("more than ten list columns are unsupported".into());
        }
        for _ in 0..count {
            let mut column = stream.record(0x0200)?;
            let cp = Props::read(&mut column, 4, &[(0, 4)], 1, 0)?;
            let width = cp.val(0, u32::MAX as u64) as u32 as i32;
            column_widths.push(if width == -1 { String::new() } else { point(width)?.to_string() });
            column.done()?;
        }
    }
    stream.done()?;
    Ok(
        json!({"name":site.name,"kind":kind,"caption":caption,"value":value,"left":site.left,"top":site.top,"width":width,"height":height,"enabled":form_enabled && bits&2!=0 && bits&4==0,"visible":site.flags&2!=0,"column_count":if morph{p.val(13,1) as u16 as i16}else{1},"bound_column":p.val(11,1),"text_column":p.val(12,u16::MAX as u64) as u16 as i16,"multi_select":p.val(21,0),"column_widths":column_widths.join(";")}),
    )
}

/// Parse one UserForm's `f` and `o` streams. Reading designers never executes VBA.
fn form_data(form: &[u8]) -> R<FormData> {
    let mut stream = Reader::new(form);
    let mut body = stream.record(0x0400)?;
    let p = Props::read(&mut body, 4, FORM_FIELDS, 0x0fff_bfce, 1 << 27)?;
    if !(16000..=1048576).contains(&p.val(27, 0)) {
        return Err("invalid Form DrawBuffer".into());
    }
    if p.has(15) || p.has(21) {
        return Err("form pictures/mouse icons are not supported yet".into());
    }
    if p.val(9, 0) != 0 || p.val(22, 100) != 100 {
        return Err("scrollable or zoomed forms are not supported yet".into());
    }
    let (width, height) = if p.has(10) {
        size(&mut body)?
    } else {
        return Err("form DisplayedSize is required by this importer".into());
    };
    if p.has(11) {
        size(&mut body)?;
    }
    if p.has(12) && body.pair()? != (0, 0) {
        return Err("scrolled forms are not supported yet".into());
    }
    let caption = p.text(&mut body, 19)?;
    body.done()?;
    if p.has(20) {
        font(&mut stream)?;
    }
    let flags = p.val(6, 4) as u32;
    if flags & !0xc004 != 0 {
        return Err("invalid FormFlags".into());
    }
    if flags & 0x8000 == 0 && stream.raw(2)? != 0 {
        return Err("custom ActiveX class tables are not supported yet".into());
    }
    let count = stream.raw(4)? as usize;
    let bytes = stream.raw(4)? as usize;
    if count > MAX_CONTROLS || bytes > LIMIT {
        return Err("too many controls or oversized site data".into());
    }
    let mut sites = Reader::new(stream.take(bytes)?);
    let mut seen = 0usize;
    while seen < count {
        let depth = sites.raw(1)?;
        let ty = sites.raw(1)? as u8;
        if depth != 0 {
            return Err("nested control depths are not supported yet".into());
        }
        let (n, kind) = if ty & 0x80 != 0 { ((ty & 0x7f) as usize, sites.raw(1)?) } else { (1, u64::from(ty)) };
        if n == 0 || kind != 1 || n > count - seen {
            return Err("invalid site depth/type run".into());
        }
        seen += n;
    }
    sites.align(4)?;
    let mut ids = BTreeSet::new();
    let mut children = Vec::new();
    for _ in 0..count {
        let child = site(&mut sites)?;
        if child.id > i32::MAX as u32 || !ids.insert(child.id) {
            return Err("invalid or duplicate site ID".into());
        }
        children.push(child);
    }
    sites.done()?;
    if flags & 0x4000 != 0 {
        stream.record(0x0200)?;
    }
    stream.done()?;
    Ok(FormData { caption, width, height, enabled: flags & 4 != 0, sites: children })
}

struct FormData {
    caption: String,
    width: f32,
    height: f32,
    enabled: bool,
    sites: Vec<Site>,
}

mod containers;
pub use containers::parse_storage;

/// Reads a flat form; nested forms additionally need their child storage streams.
pub fn parse(name_: &str, form: &[u8], objects: &[u8]) -> R<Json> {
    if form.len().saturating_add(objects.len()) > LIMIT {
        return Err("form exceeds 8 MiB".into());
    }
    parse_storage(name_, &[("/f".into(), form.to_vec()), ("/o".into(), objects.to_vec())], "")
}

#[cfg(test)]
mod tests;
