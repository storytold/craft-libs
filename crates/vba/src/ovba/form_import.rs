//! Explicit .frm + .frx import. File references are metadata, never paths to open.
//! Only a bounded CFB designer payload is accepted; other FRX resource formats
//! return an error. The short client prefix is opaque and never interpreted.
use super::{ModuleKind, Project};
use std::io::{Cursor, Read};

pub struct ImportedForm {
    name: String,
    source: String,
    streams: Vec<(String, Vec<u8>)>,
    storages: Vec<String>,
    descriptor: serde_json::Value,
}

fn metadata(frm: &str) -> Result<(String, String, usize), String> {
    if frm.len() > 1 << 20 || frm.contains('\0') {
        return Err("invalid or oversized FRM source".into());
    }
    let mut name = None;
    let mut blob = None;
    let mut source = String::new();
    let mut depth = 0usize;
    let mut ended = false;
    for line in frm.lines() {
        let t = line.trim();
        if ended {
            source.push_str(line);
            source.push('\n');
            continue;
        }
        if let Some(begin) = t.strip_prefix("Begin ") {
            depth += 1;
            if depth > 16 {
                return Err("too deeply nested FRM".into());
            }
            if depth == 1 {
                let (class, n) = begin.rsplit_once(' ').ok_or("invalid FRM Begin")?;
                if !class.eq_ignore_ascii_case("{C62A69F0-16DC-11CE-9E98-00AA00574A4F}")
                    || !crate::oforms::valid_name(n)
                    || ["VBA", "PROJECT", "PROJECTwm"].iter().any(|s| s.eq_ignore_ascii_case(n))
                {
                    return Err("expected an exported MSForms UserForm".into());
                }
                name = Some(n.to_string());
            }
        } else if t == "End" {
            depth = depth.checked_sub(1).ok_or("unexpected FRM End")?;
            ended = depth == 0;
        } else if let Some((key, value)) = t.split_once('=')
            && key.trim().eq_ignore_ascii_case("OleObjectBlob")
        {
            if depth != 1 || blob.is_some() {
                return Err("ambiguous OleObjectBlob reference".into());
            }
            let (file, offset) = value.trim().rsplit_once(':').ok_or("invalid OleObjectBlob reference")?;
            let file = file.strip_prefix('"').and_then(|s| s.strip_suffix('"')).ok_or("invalid FRX filename")?;
            if file.is_empty() || file.len() > 255 || file.contains(['/', '\\', ':', '\0']) || !file.to_ascii_lowercase().ends_with(".frx") {
                return Err("FRX reference must be a filename, without a directory".into());
            }
            if offset.is_empty() || offset.len() > 8 || !offset.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err("invalid FRX offset".into());
            }
            blob = Some(usize::from_str_radix(offset, 16).map_err(|_| "invalid FRX offset")?);
        }
    }
    if !ended || depth != 0 {
        return Err("incomplete FRM designer".into());
    }
    let name = name.ok_or("missing UserForm name")?;
    // Source identity must agree with the designer; it cannot rename another module.
    for line in source.lines() {
        if let Some((k, v)) = line.trim().split_once('=')
            && k.trim().eq_ignore_ascii_case("Attribute VB_Name")
            && v.trim() != format!("\"{name}\"")
        {
            return Err("FRM source and designer names differ".into());
        }
    }
    Ok((name, source, blob.ok_or("missing OleObjectBlob reference")?))
}

impl ImportedForm {
    pub fn read(frm: &str, frx: &[u8]) -> Result<Self, String> {
        if frx.len() > (8 << 20) + 64 {
            return Err("FRX exceeds 8 MiB".into());
        }
        let (name, source, offset) = metadata(frm)?;
        let tail = frx.get(offset..).ok_or("FRX offset outside file")?;
        let signature = [0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1];
        // Clients can prepend an opaque wrapper. Locate only a short, unambiguous
        // payload after the explicitly supplied offset; never search arbitrary data.
        let positions: Vec<_> = tail.windows(8).take(65).enumerate().filter(|(_, b)| *b == signature).map(|(i, _)| i).collect();
        if positions.len() != 1 {
            return Err("FRX requires a CFB designer at its reference or within a 64-byte client prefix".into());
        }
        let at = positions.first().copied().ok_or("missing CFB designer")?;
        let owned = tail.get(at..).ok_or("invalid FRX payload")?.to_vec();
        let result = std::panic::catch_unwind(move || Self::read_storage(name, source, owned));
        result.unwrap_or_else(|_| Err("damaged FRX compound file".into()))
    }
    fn read_storage(name: String, source: String, bytes: Vec<u8>) -> Result<Self, String> {
        let mut cf = cfb::CompoundFile::open(Cursor::new(bytes)).map_err(|e| format!("invalid FRX compound file: {e}"))?;
        let mut entries = Vec::new();
        for e in cf.walk() {
            if entries.len() >= 1024 {
                return Err("too many FRX entries".into());
            }
            entries.push((e.path().to_string_lossy().replace('\\', "/"), e.is_stream(), e.len()));
        }
        let mut streams = Vec::new();
        let mut storages = Vec::new();
        let mut total = 0u64;
        for (path, is_stream, len) in entries {
            if path == "/" {
                continue;
            }
            if !is_stream {
                storages.push(path);
                continue;
            }
            total = total.saturating_add(len);
            if total > 8 << 20 {
                return Err("FRX expanded streams exceed 8 MiB".into());
            }
            let mut data = Vec::new();
            cf.open_stream(&path).map_err(|e| e.to_string())?.take((8 << 20) + 1).read_to_end(&mut data).map_err(|e| e.to_string())?;
            if data.len() as u64 != len {
                return Err("truncated FRX stream".into());
            }
            streams.push((path, data));
        }
        let descriptor = crate::oforms::parse_storage(&name, &streams, "")?;
        crate::vba::parser::parse_module(&name, &source).map_err(|(line, e)| format!("FRM line {line}: {e}"))?;
        Ok(Self { name, source, streams, storages, descriptor })
    }
    /// Install only after decoding/compilation succeed. Unrelated project bytes remain.
    pub fn install(self, project: &mut Project) -> Result<serde_json::Value, String> {
        if project.module(&self.name).is_some() {
            return Err("a module with that form name already exists".into());
        }
        let report = project.form_designers()?;
        if ["forms", "unsupported"].iter().map(|k| report.get(k).and_then(serde_json::Value::as_array).map(Vec::len).unwrap_or(0)).sum::<usize>() >= 32 {
            return Err("limit of 32 UserForms".into());
        }
        let root = format!("/{}", self.name);
        if project.other_storages.iter().any(|p| p.eq_ignore_ascii_case(&root))
            || project.other.iter().any(|(p, _)| p.eq_ignore_ascii_case(&root) || p.to_ascii_lowercase().starts_with(&(root.to_ascii_lowercase() + "/")))
        {
            return Err("designer storage already exists".into());
        }
        let mut next = project.clone();
        next.set_module(&self.name, &self.source)?;
        if let Some(m) = next.modules.iter_mut().find(|m| m.name == self.name) {
            m.kind = ModuleKind::Class;
        }
        next.designer_names.push(self.name);
        next.other_storages.push(root.clone());
        next.other_storages.extend(self.storages.into_iter().map(|p| format!("{root}{p}")));
        next.other.extend(self.streams.into_iter().map(|(p, b)| (format!("{root}{p}"), b)));
        if next.write()?.len() > 128 << 20 {
            return Err("project exceeds 128 MiB".into());
        }
        *project = next;
        Ok(self.descriptor)
    }
}
