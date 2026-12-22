//! Suitcase fonts: classic Mac OS font files whose data fork is empty and whose fonts are `sfnt`
//! resources in the resource fork (Microsoft Office installs its fonts this way in
//! `/Library/Fonts/Microsoft`). macOS lists them as installed; a reader of the file's data finds
//! nothing, so the scan reads the resource fork. The fork's layout is Apple's published resource
//! file format (Inside Macintosh: More Macintosh Toolbox, "Resource Manager").

use std::path::Path;

use crate::confined::Confinement;

/// Caps on what a (possibly damaged) fork can make the scan read.
const MAX_FORK: u64 = 256 << 20;
const MAX_TYPES: usize = 1 << 12;
const MAX_FONTS: usize = 256;

fn be16(b: &[u8], at: usize) -> Option<usize> {
    b.get(at..at.checked_add(2)?).and_then(|s| s.try_into().ok()).map(|s| u16::from_be_bytes(s) as usize)
}

fn be32(b: &[u8], at: usize) -> Option<usize> {
    b.get(at..at.checked_add(4)?).and_then(|s| s.try_into().ok()).map(|s| u32::from_be_bytes(s) as usize)
}

/// The font files (`sfnt` resources) of a resource fork, in the order its map lists them. A
/// fork that isn't well formed gives the fonts read before the damage, or none.
pub(crate) fn sfnt_resources(fork: &[u8]) -> Vec<&[u8]> {
    let mut fonts = Vec::new();
    let _ = collect(fork, &mut fonts);
    fonts
}

fn collect<'a>(fork: &'a [u8], fonts: &mut Vec<&'a [u8]>) -> Option<()> {
    // The header: where the data and the map start.
    let data = be32(fork, 0)?;
    let map = fork.get(be32(fork, 4)?..)?;
    // The map: its type list starts at the offset kept 24 bytes in, and counts from the map.
    let types = be16(map, 24)?;
    // Counts are stored less one, so a list of none is 0xFFFF.
    let n_types = (be16(map, types)? + 1) & 0xFFFF;
    let mut total = 0usize;
    for t in 0..n_types.min(MAX_TYPES) {
        let at = types + 2 + t * 8;
        if map.get(at..at.checked_add(4)?)? != b"sfnt" {
            continue;
        }
        let count = (be16(map, at + 4)? + 1) & 0xFFFF;
        // Each reference: its data's offset is the low three bytes of the word 4 bytes in.
        let refs = types + be16(map, at + 6)?;
        for r in 0..count {
            let start = data.checked_add(be32(map, refs + r * 12 + 4)? & 0x00FF_FFFF)?;
            let len = be32(fork, start)?;
            // References can share data: cap the total too, as every font is copied out.
            total = total.checked_add(len)?;
            if fonts.len() >= MAX_FONTS || total as u64 > MAX_FORK {
                return Some(());
            }
            fonts.push(fork.get(start.checked_add(4)?..start.checked_add(4)?.checked_add(len)?)?);
        }
    }
    Some(())
}

/// The fonts of the suitcase font at `path`, read from its resource fork; none for a file
/// without one, and off macOS, the only place such a fork is a part of a file.
/// A fork past the cap gives the fonts of its first [`MAX_FORK`] bytes, as it always has. A fork opened outside
/// `confinement` is an error.
pub(crate) fn read_fonts(path: &Path, confinement: Option<&Confinement>) -> Result<Vec<Vec<u8>>, crate::FontFileError> {
    Ok(read_fork(path, MAX_FORK, confinement)?.map(|fork| fonts_of(&fork)).unwrap_or_default())
}

/// [`read_fonts`], refusing a whole resource fork (whose size the catalog reports for each face) of more than `max`
/// bytes, or of more than [`MAX_FORK`], in place of reading its prefix.
pub(crate) fn read_fonts_within(path: &Path, max: u64, confinement: Option<&Confinement>) -> Result<Vec<Vec<u8>>, crate::FontFileError> {
    let (max, limit) = fork_limits(max);
    read_fork(path, limit, confinement)?.map_or(Ok(vec![]), |fork| fonts_within(&fork, max))
}

fn fonts_within(fork: &[u8], max: u64) -> Result<Vec<Vec<u8>>, crate::FontFileError> {
    match fork.len() as u64 {
        size if size > max => Err(crate::FontFileError::TooLarge { size, max }),
        _ => Ok(fonts_of(fork)),
    }
}

fn fonts_of(fork: &[u8]) -> Vec<Vec<u8>> {
    sfnt_resources(fork).into_iter().map(<[u8]>::to_vec).collect()
}

// Clamp before reserving the sentinel, even at the catalog's own cap.
fn fork_limits(requested: u64) -> (u64, u64) {
    let max = requested.min(MAX_FORK);
    (max, max + 1)
}

/// Whether the file at `path` is a suitcase font: nothing in its data fork and something in its
/// resource fork.
pub(crate) fn is_suitcase(path: &Path) -> bool {
    // Off macOS no file has a fork: don't look at every font file twice.
    cfg!(target_os = "macos") && std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.len() == 0) && fork_len(path) > 0
}

#[cfg(target_os = "macos")]
fn fork_path(path: &Path) -> std::path::PathBuf {
    path.join("..namedfork/rsrc")
}

#[cfg(target_os = "macos")]
pub(crate) fn fork_len(path: &Path) -> u64 {
    std::fs::metadata(fork_path(path)).map_or(0, |m| m.len())
}

#[cfg(target_os = "macos")]
fn read_fork(path: &Path, limit: u64, confinement: Option<&Confinement>) -> std::io::Result<Option<Vec<u8>>> {
    use std::io::Read;
    let Ok(file) = std::fs::File::open(fork_path(path)) else { return Ok(None) };
    if let Some(confinement) = confinement {
        confinement.check(&file, path)?;
    }
    let mut fork = Vec::new();
    Ok(file.take(limit).read_to_end(&mut fork).is_ok().then_some(fork))
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn fork_len(_: &Path) -> u64 {
    0
}

#[cfg(not(target_os = "macos"))]
fn read_fork(_: &Path, _: u64, _: Option<&Confinement>) -> std::io::Result<Option<Vec<u8>>> {
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fork_read_keeps_the_sentinel_at_the_catalog_cap() {
        assert_eq!(fork_limits(48 << 20), (48 << 20, (48 << 20) + 1));
        assert_eq!(fork_limits(MAX_FORK), (MAX_FORK, MAX_FORK + 1));
        assert_eq!(fork_limits(u64::MAX), (MAX_FORK, MAX_FORK + 1));
    }

    /// A resource fork holding `fonts` as `sfnt` resources and one other resource (a `vers`), as
    /// a font utility writes them.
    fn fork_of(fonts: &[Vec<u8>]) -> Vec<u8> {
        let mut data = Vec::new();
        let mut offsets = Vec::new();
        for body in fonts.iter().map(Vec::as_slice).chain([&b"1.0"[..]]) {
            offsets.push(data.len() as u32);
            data.extend_from_slice(&(body.len() as u32).to_be_bytes());
            data.extend_from_slice(body);
        }
        let n = fonts.len();
        // The type list: `vers` (1 resource) then `sfnt`, each entry pointing at its references.
        let list = 2 + 2 * 8;
        let mut types = Vec::new();
        types.extend_from_slice(&1u16.to_be_bytes());
        types.extend_from_slice(b"vers");
        types.extend_from_slice(&0u16.to_be_bytes());
        types.extend_from_slice(&(list as u16).to_be_bytes());
        types.extend_from_slice(b"sfnt");
        types.extend_from_slice(&((n - 1) as u16).to_be_bytes());
        types.extend_from_slice(&((list + 12) as u16).to_be_bytes());
        let reference = |id: i16, offset: u32| {
            let mut r = Vec::new();
            r.extend_from_slice(&id.to_be_bytes());
            r.extend_from_slice(&0xFFFFu16.to_be_bytes());
            r.extend_from_slice(&offset.to_be_bytes());
            r.extend_from_slice(&[0; 4]);
            r
        };
        types.extend(reference(1, offsets[n]));
        // The fonts' references set an attribute (purgeable, 0x20) in the byte above the offset.
        for (i, o) in offsets[..n].iter().enumerate() {
            types.extend(reference(5000 + i as i16, 0x20 << 24 | *o));
        }
        // The map: a copy of the header, a handle, attributes, then the offsets of the lists.
        let mut map = vec![0; 24];
        map.extend_from_slice(&28u16.to_be_bytes());
        map.extend_from_slice(&((28 + types.len()) as u16).to_be_bytes());
        map.extend(types);
        let mut fork = Vec::new();
        for v in [256u32, 256 + data.len() as u32, data.len() as u32, map.len() as u32] {
            fork.extend_from_slice(&v.to_be_bytes());
        }
        fork.resize(256, 0);
        fork.extend(data);
        fork.extend(map);
        fork
    }

    #[test]
    fn a_bounded_fork_read_refuses_one_byte_over() {
        let font = b"\0\x01\0\0 regular".to_vec();
        let fork = fork_of(std::slice::from_ref(&font));
        let size = fork.len() as u64;
        assert_eq!(fonts_within(&fork, size).ok(), Some(vec![font.clone()]));
        assert!(matches!(fonts_within(&fork, size - 1), Err(crate::FontFileError::TooLarge { size: s, max }) if s == size && max == size - 1));
        // The legacy read keeps no size check: the fonts of whatever prefix it read.
        assert_eq!(fonts_of(&fork), [font]);
    }

    #[test]
    fn a_resource_fork_gives_up_its_font_files() {
        let (regular, bold) = (b"\0\x01\0\0 regular".to_vec(), b"\0\x01\0\0 bold face".to_vec());
        let fork = fork_of(&[regular.clone(), bold.clone()]);
        assert_eq!(sfnt_resources(&fork), [regular.as_slice(), bold.as_slice()]);
        // Damage keeps what was read before it, and never panics.
        for cut in [0, 3, 16, 300, fork.len() - 1] {
            let _ = sfnt_resources(&fork[..cut]);
        }
        // Cut inside the second font's reference (the map starts after the header and the data,
        // its type list 28 bytes in, the second `sfnt` reference 42 bytes into the list).
        let map = u32::from_be_bytes([fork[4], fork[5], fork[6], fork[7]]) as usize;
        assert_eq!(sfnt_resources(&fork[..map + 28 + 42 + 6]), [regular.as_slice()]);
        assert!(sfnt_resources(&[0xFF; 600]).is_empty());
        // A fork can't make the scan read more than so many fonts.
        assert_eq!(sfnt_resources(&fork_of(&vec![b"font".to_vec(); 300])).len(), MAX_FONTS);
    }
}
