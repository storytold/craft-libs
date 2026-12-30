//! Plain OpenType resources only. No Adobe-specific location or encoding is inferred.
//! Structural SFNT validation uses `skrifa` directly (table directory, checksums, required
//! tables, outline tables). The OS/2 policy follows the OpenType fsType fields used by
//! craft-font-subset, with a stricter allowlist for editable projects. A missing permission
//! record is not an opt-in.

use crate::{Context, EmbeddedFont, IssueCode};
use skrifa::{
    FontRef, MetadataProvider, Tag,
    raw::{TableProvider, tables::compute_checksum, types::Version16Dot16},
    string::StringId,
};
use std::collections::HashSet;

const SFNT_CHECKSUM: u32 = 0xb1b0_afba;
const HEAD_TAG: Tag = Tag::new(b"head");

pub(super) fn candidate(name: &str) -> bool {
    name.rsplit_once('.')
        .is_some_and(|(_, ext)| matches!(ext.to_ascii_lowercase().as_str(), "ttf" | "otf" | "ttc" | "otc" | "odttf" | "woff" | "woff2"))
}

#[derive(Default)]
pub(super) struct Faces {
    seen: HashSet<String>,
    pub accepted: Vec<EmbeddedFont>,
}

impl Faces {
    pub fn collect(&mut self, name: &str, bytes: Vec<u8>, field: &'static str, ctx: &mut Context) {
        let Some((postscript_name, family, fs_type)) = identify(name, &bytes) else {
            ctx.issue(IssueCode::UnsupportedFont, None, field);
            return;
        };
        if !self.seen.insert(postscript_name.to_ascii_lowercase()) {
            // An ambiguous name must never pick a winner by ZIP order.
            self.accepted.retain(|f| !f.postscript_name.eq_ignore_ascii_case(&postscript_name));
            ctx.issue(IssueCode::AmbiguousFont, None, field);
        } else if editable(fs_type) {
            self.accepted.push(EmbeddedFont { bytes: bytes.into(), postscript_name, family, fs_type });
        } else {
            ctx.issue(IssueCode::UnsupportedFont, None, "fsType");
        }
    }
}

fn editable(fs_type: u16) -> bool {
    // Installable or editable. Do not infer permission from combined, reserved,
    // restricted, preview-only, no-subsetting or bitmap-only bits.
    matches!(fs_type, 0 | 8)
}

fn validate_sfnt(bytes: &[u8]) -> Option<FontRef<'_>> {
    let is_tt = bytes.starts_with(b"\0\x01\0\0");
    let is_cff = bytes.starts_with(b"OTTO");
    if !(is_tt || is_cff) {
        return None;
    }
    let font = FontRef::new(bytes).ok()?;
    let directory = font.table_directory();
    let records = directory.table_records();
    if records.is_empty() || records.windows(2).any(|pair| pair[0].tag() >= pair[1].tag()) {
        return None;
    }
    let data_start = directory.table_records_byte_range().end;
    let mut ranges = Vec::with_capacity(records.len());
    for record in records {
        let start = record.offset() as usize;
        let end = start.checked_add(record.length() as usize)?;
        if start < data_start || !start.is_multiple_of(4) || end > bytes.len() {
            return None;
        }
        if start != end {
            ranges.push((start, end));
        }
    }
    ranges.sort_unstable_by_key(|r| r.0);
    if ranges.windows(2).any(|pair| pair[1].0 < pair[0].1) {
        return None;
    }
    for record in records {
        let start = record.offset() as usize;
        let table = &bytes[start..start + record.length() as usize];
        let checksum = if record.tag() == HEAD_TAG {
            let after_adj = table.get(12..)?;
            compute_checksum(&table[..8]).wrapping_add(compute_checksum(after_adj))
        } else {
            compute_checksum(table)
        };
        if checksum != record.checksum() {
            return None;
        }
    }
    if compute_checksum(bytes) != SFNT_CHECKSUM {
        return None;
    }
    for tag in [b"cmap", b"head", b"hhea", b"hmtx", b"maxp", b"name", b"OS/2", b"post"] {
        font.table_data(Tag::new(tag))?;
    }
    let head = font.head().ok()?;
    if head.magic_number() != 0x5f0f_3cf5 || !(16..=16_384).contains(&head.units_per_em()) {
        return None;
    }
    let _ = font.post().ok()?;
    let _ = font.cmap().ok()?;
    let _ = font.hhea().ok()?;
    let maxp = font.maxp().ok()?;
    let (want_ver, want_len) = if is_tt { (Version16Dot16::VERSION_1_0, 32) } else { (Version16Dot16::VERSION_0_5, 6) };
    if maxp.version() != want_ver || maxp.offset_data().len() < want_len || maxp.num_glyphs() == 0 {
        return None;
    }
    if is_tt {
        font.table_data(Tag::new(b"glyf"))?;
        font.table_data(Tag::new(b"loca"))?;
    } else if font.table_data(Tag::new(b"CFF ")).is_none() && font.table_data(Tag::new(b"CFF2")).is_none() {
        return None;
    }
    Some(font)
}

fn identify(name: &str, bytes: &[u8]) -> Option<(String, String, u16)> {
    // Reject wrappers before structural SFNT validation.
    let ext = name.rsplit_once('.')?.1;
    if !(ext.eq_ignore_ascii_case("ttf") || ext.eq_ignore_ascii_case("otf")) {
        return None;
    }
    let font = validate_sfnt(bytes)?;
    let fs_type = font.os2().ok()?.fs_type();
    if font.name().ok()?.count() > 1024 {
        return None;
    }
    let mut names = font.localized_strings(StringId::POSTSCRIPT_NAME).map(|s| s.chars().take(128).collect::<String>());
    let ps = names.next()?;
    if ps.is_empty() || ps.len() >= 128 || ps.bytes().any(|b| !b.is_ascii_graphic() || b"[](){}<>/%\\".contains(&b)) || names.any(|other| other != ps)
    {
        return None;
    }
    let family = [StringId::TYPOGRAPHIC_FAMILY_NAME, StringId::FAMILY_NAME]
        .into_iter()
        .find_map(|id| font.localized_strings(id).english_or_first())?
        .chars()
        .take(257)
        .collect::<String>();
    if family.trim().is_empty() || family.chars().count() > 256 || family.chars().any(char::is_control) {
        return None;
    }
    Some((ps, family, fs_type))
}

#[cfg(test)]
mod tests {
    #[test]
    fn editable_uses_a_closed_permission_set() {
        assert!(super::editable(0) && super::editable(8));
        for flags in [1, 2, 4, 6, 10, 12, 0x100, 0x200, 0x208, u16::MAX] {
            assert!(!super::editable(flags));
        }
    }
}
