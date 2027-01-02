//! MS-OFORMS §§2.1.2.2.2, 2.1.2.3, 2.2.6 and 2.2.9, decoded independently
//! from the public specification. Binary designers remain read-only.
use super::{BTreeSet, FormData, Json, LIMIT, MAX_CONTROLS, Props, R, Reader, Site, control, form_data, json, size, valid_name};

const TAB_FIELDS: &[(usize, usize)] =
    &[(0, 4), (1, 4), (2, 4), (5, 4), (6, 1), (8, 4), (9, 4), (11, 4), (12, 4), (15, 4), (17, 4), (18, 4), (20, 4), (21, 4), (22, 4), (23, 4), (24, 2)];
struct Tabs {
    selected: i32,
    captions: Vec<String>,
    names: Vec<String>,
    flags: Vec<u32>,
    enabled: bool,
}
pub(super) fn strings(body: &mut Reader<'_>, bytes: usize) -> R<Vec<String>> {
    if bytes > LIMIT {
        return Err("oversized tab strings".into());
    }
    let mut r = Reader::new(body.take(bytes)?);
    let mut values = Vec::new();
    while r.at < r.data.len() {
        if values.len() >= MAX_CONTROLS {
            return Err("too many tabs".into());
        }
        let encoded = r.raw(4)? as u32;
        let count = encoded & 0x7fff_ffff;
        let bytes = if encoded & 0x8000_0000 != 0 { count } else { count.checked_mul(2).ok_or("tab string overflow")? };
        // The compression flag shares bit 31 with the length. A huge UTF-16
        // character count must not turn into a compressed zero-length string.
        if bytes > 65536 {
            return Err("tab string exceeds 64 KiB".into());
        }
        values.push(r.string(bytes | (encoded & 0x8000_0000))?);
    }
    Ok(values)
}
fn tabs(data: &[u8], count: usize) -> R<Tabs> {
    let mut r = Reader::new(data);
    let mut body = r.record(0x0200)?;
    let p = Props::read(&mut body, 4, TAB_FIELDS, 0x01fe_bf77, (1 << 4) | (1 << 19))?;
    if p.has(24) || p.val(8, 0) != 0 || p.val(9, 0) != 0 || p.has(10) {
        return Err("only top, single-row MultiPage tabs without mouse icons are supported".into());
    }
    size(&mut body)?;
    let mut arrays = Vec::new();
    for bit in [5, 15, 17, 21, 23] {
        let values = if p.has(bit) { strings(&mut body, p.val(bit, 0) as usize)? } else { Vec::new() };
        if p.has(bit) && values.len() != count {
            return Err("tab property count does not match PageCount".into());
        }
        arrays.push(values);
    }
    body.done()?;
    r.record(0x0200)?; // TextProps is length-delimited; styling uses host defaults.
    let n = p.val(22, 0) as usize;
    if n > count {
        return Err("too many TabStrip flags".into());
    }
    let mut flags = vec![3; count];
    for flag in flags.iter_mut().take(n) {
        *flag = r.raw(4)? as u32;
        if *flag & !3 != 0 {
            return Err("invalid TabStrip flags".into());
        }
    }
    r.done()?;
    let selected = p.val(0, u32::MAX as u64) as u32 as i32;
    if selected < -1 || selected >= count as i32 {
        return Err("MultiPage selection outside Pages".into());
    }
    let bits = p.val(18, 0x1b);
    Ok(Tabs {
        selected,
        captions: arrays.first().cloned().unwrap_or_default(),
        names: arrays.get(2).cloned().unwrap_or_default(),
        flags,
        enabled: bits & 2 != 0 && bits & 4 == 0,
    })
}
fn page_order(data: &[u8], count: usize, id: u32) -> R<(Vec<u32>, bool)> {
    let mut r = Reader::new(data);
    for index in 0..=count {
        let mut page = r.record(0x0200)?;
        if index != 0 {
            Props::read(&mut page, 4, &[(1, 4), (2, 4)], 6, 0)?;
            page.done()?;
        }
    }
    let mut body = r.record(0x0200)?;
    let p = Props::read(&mut body, 4, &[(1, 4), (2, 4)], 14, 1 << 1)?;
    if p.val(1, 0) as usize != count || (p.has(2) && p.val(2, 0) != u64::from(id)) {
        return Err("inconsistent MultiPage count or ID".into());
    }
    body.done()?;
    let mut ids = Vec::new();
    let mut seen = BTreeSet::new();
    for _ in 0..count {
        let id = r.raw(4)? as u32;
        if !seen.insert(id) {
            return Err("duplicate MultiPage PageID".into());
        }
        ids.push(id);
    }
    r.done()?;
    Ok((ids, !p.has(3)))
}

struct Decoder<'a> {
    streams: &'a [(String, Vec<u8>)],
    root_enabled: bool,
    names: BTreeSet<String>,
    controls: Vec<Json>,
}
impl<'a> Decoder<'a> {
    fn stream(&self, root: &str, name: &str, required: bool) -> R<&'a [u8]> {
        let path = format!("{root}/{name}");
        match self.streams.iter().find(|(p, _)| p.eq_ignore_ascii_case(&path)) {
            Some((_, bytes)) => Ok(bytes),
            None if !required => Ok(&[]),
            None => Err(format!("missing MSForms stream {path}")),
        }
    }
    fn push(&mut self, mut c: Json, parent: Option<&str>) -> R<usize> {
        let name = c.get("name").and_then(Json::as_str).ok_or("missing control name")?;
        if self.controls.len() >= MAX_CONTROLS || !self.names.insert(name.to_ascii_lowercase()) {
            return Err("too many or duplicate form controls".into());
        }
        c.as_object_mut().ok_or("invalid control object")?.insert("parent".into(), json!(parent));
        let i = self.controls.len();
        self.controls.push(c);
        Ok(i)
    }
    fn children(&mut self, root: &str, data: FormData, parent: Option<&str>, depth: usize) -> R<()> {
        if depth > 16 {
            return Err("UserForm nesting exceeds 16 containers".into());
        }
        let mut o = Reader::new(self.stream(root, "o", false)?);
        for site in data.sites {
            if site.flags & 0x10 != 0 {
                let bytes = o.take(site.bytes)?;
                let c = control(site, bytes, self.root_enabled)?;
                self.push(c, parent)?;
            } else {
                self.container(root, site, parent, depth + 1, None)?;
            }
        }
        o.done()
    }
    fn container(&mut self, root: &str, site: Site, parent: Option<&str>, depth: usize, page: Option<(&str, u32)>) -> R<()> {
        if depth > 16 {
            return Err("UserForm nesting exceeds 16 containers".into());
        }
        let kind = match (site.class, page.is_some()) {
            (14, false) => "Frame",
            (57, false) => "MultiPage",
            (7, true) => "Page",
            _ => return Err(format!("unsupported container class {}", site.class)),
        };
        let path = format!("{root}/i{:02}", site.id);
        let data = form_data(self.stream(&path, "f", true)?)?;
        let caption = page.map(|(s, _)| s).unwrap_or(&data.caption);
        let tabflags = page.map(|(_, f)| f).unwrap_or(3);
        let c = json!({"name":site.name,"kind":kind,"caption":caption,"value":if kind=="MultiPage" {json!(-1)} else {Json::Null},
            "left":site.left,"top":site.top,"width":data.width,"height":data.height,
            "enabled":self.root_enabled && data.enabled && tabflags&2!=0,"visible":site.flags&2!=0 && tabflags&1!=0});
        let index = self.push(c, parent)?;
        if kind != "MultiPage" {
            return self.children(&path, data, Some(&site.name), depth);
        }
        let mut pages = data.sites;
        let tab = pages.iter().position(|s| s.class == 18 && s.flags & 0x10 != 0).ok_or("MultiPage requires its TabStrip")?;
        let tab = pages.remove(tab);
        if pages.iter().any(|s| s.class != 7 || s.flags & 0x10 != 0) {
            return Err("invalid MultiPage child".into());
        }
        let o = self.stream(&path, "o", true)?;
        if tab.bytes != o.len() {
            return Err("invalid MultiPage TabStrip size".into());
        }
        let tabs = tabs(o, pages.len())?;
        let (order, multipage_enabled) = page_order(self.stream(&path, "x", true)?, pages.len(), site.id)?;
        if let Some(c) = self.controls.get_mut(index) {
            if let Some(value) = c.get_mut("value") {
                *value = json!(tabs.selected);
            }
            if let Some(enabled) = c.get_mut("enabled") {
                *enabled = json!(self.root_enabled && data.enabled && tabs.enabled && multipage_enabled);
            }
        }
        for (i, id) in order.into_iter().enumerate() {
            let at = pages.iter().position(|p| p.id == id).ok_or("MultiPage PageID has no storage site")?;
            let page = pages.remove(at);
            if tabs.names.get(i).is_some_and(|n| n != &page.name) {
                return Err("TabStrip name does not match PageID".into());
            }
            let caption = tabs.captions.get(i).map(String::as_str).unwrap_or(&page.name);
            self.container(
                &path,
                Site { name: page.name.clone(), ..page },
                Some(&site.name),
                depth + 1,
                Some((caption, tabs.flags.get(i).copied().unwrap_or(3))),
            )?;
        }
        Ok(())
    }
}

/// Decodes one form storage, with optional child storages. Stream names are CFB paths.
/// Every descriptor is published only when the whole tree passes validation.
pub fn parse_storage(name_: &str, streams: &[(String, Vec<u8>)], root: &str) -> R<Json> {
    if !valid_name(name_) {
        return Err("invalid form name".into());
    }
    let prefix = format!("{root}/");
    let mut bytes = 0usize;
    let mut paths = BTreeSet::new();
    for (path, data) in streams.iter().filter(|(p, _)| p.to_ascii_lowercase().starts_with(&prefix.to_ascii_lowercase())) {
        bytes = bytes.saturating_add(data.len());
        if bytes > LIMIT || !paths.insert(path.to_ascii_lowercase()) || paths.len() > 1024 {
            return Err("oversized or duplicate MSForms streams".into());
        }
    }
    let mut d = Decoder { streams, names: BTreeSet::new(), controls: Vec::new(), root_enabled: true };
    let data = form_data(d.stream(root, "f", true)?)?;
    let caption = data.caption.clone();
    let (width, height) = (data.width, data.height);
    d.root_enabled = data.enabled;
    d.children(root, data, None, 0)?;
    Ok(json!({"name":name_,"caption":caption,"width":width,"height":height,"controls":d.controls,
        "warnings":["Fonts, colors, transitions, tab order, accelerators and border styling use GridCraft defaults; locked controls are disabled."]}))
}
