//! Suitcase fonts: classic Mac OS font files whose data fork is empty and whose fonts are `sfnt`
//! resources in the resource fork (Microsoft Office installs its fonts this way in
//! `/Library/Fonts/Microsoft`). macOS lists them as installed; a reader of the file's data finds
//! nothing, so the scan reads the resource fork. The fork's layout is Apple's published resource
//! file format (Inside Macintosh: More Macintosh Toolbox, "Resource Manager").

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::ops::Range;
use std::path::Path;
use std::sync::Arc;

use crate::FontFileError;
use crate::catalog::FileStamp;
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
    let _ = collect(fork.len(), MAX_FONTS, |at, len| fork.get(at..at.saturating_add(len).min(fork.len())), &mut fonts);
    fonts.into_iter().filter_map(|font| fork.get(font)).collect()
}

/// Where the first `most` fonts of a fork of `end` bytes are in it. `read` gives the bytes of the fork at a place, as many
/// as asked for or those up to its end. Only the header, the lists of the map and the lengths of these fonts are read. The
/// length the header gives for the map is not used: a fork whose header is wrong about it still gives its fonts.
fn collect<B: AsRef<[u8]>>(end: usize, most: usize, mut read: impl FnMut(usize, usize) -> Option<B>, fonts: &mut Vec<Range<usize>>) -> Option<()> {
    // The header: where the data and the map start.
    let header = read(0, 8)?;
    let (data, map) = (be32(header.as_ref(), 0)?, be32(header.as_ref(), 4)?);
    // The map: its type list starts at the offset kept 24 bytes in, and counts from the map.
    let list = map.checked_add(be16(read(map.checked_add(24)?, 2)?.as_ref(), 0)?)?;
    // Counts are stored less one, so a list of none is 0xFFFF.
    let n_types = ((be16(read(list, 2)?.as_ref(), 0)? + 1) & 0xFFFF).min(MAX_TYPES);
    let types = read(list.checked_add(2)?, n_types * 8)?;
    let types = types.as_ref();
    let mut total = 0usize;
    for at in (0..n_types).map(|t| t * 8) {
        if types.get(at..at + 4)? != b"sfnt" {
            continue;
        }
        let count = (be16(types, at + 4)? + 1) & 0xFFFF;
        if count == 0 {
            continue;
        }
        // Each reference: its data's offset is the low three bytes of the word 4 bytes in.
        let wanted = count.min(most - fonts.len());
        let refs = read(list.checked_add(be16(types, at + 6)?)?, wanted * 12)?;
        for r in 0..wanted {
            let start = data.checked_add(be32(refs.as_ref(), r * 12 + 4)? & 0x00FF_FFFF)?;
            let len = be32(read(start, 4)?.as_ref(), 0)?;
            // References can share data: cap the total too, as every font is copied out.
            total = total.checked_add(len)?;
            if total as u64 > MAX_FORK {
                return Some(());
            }
            let font = start.checked_add(4)?;
            let font = font..font.checked_add(len)?;
            if font.end > end {
                return None;
            }
            fonts.push(font);
        }
        if wanted < count {
            return Some(());
        }
    }
    Some(())
}

/// The fonts at the places `indexes` of the suitcase font at `path`, from one opening of its resource fork. Only the
/// fork's map, the lengths of its fonts up to the last of `indexes` and the fonts asked for are read. A place the fork
/// has no font at is left out.
/// A fork of more than `max` bytes, or of more than [`MAX_FORK`], is refused. Without a limit (`u64::MAX`), a fork past
/// the cap gives the fonts of its first [`MAX_FORK`] bytes, as [`read_fonts`] does.
/// An error when the fork can't be read now, is gone, was opened outside `confinement`, or changed while it was read.
pub(crate) fn fonts_at(
    path: &Path,
    confinement: Option<&Confinement>,
    max: u64,
    indexes: &HashSet<u32>,
) -> Result<HashMap<u32, Arc<[u8]>>, FontFileError> {
    let fork = open_fork(path, confinement)?;
    let opened = fork.metadata()?;
    let fonts = fonts_in(&mut &fork, readable(opened.len(), max)?, indexes)?;
    if FileStamp::of(&fork.metadata()?) != FileStamp::of(&opened) {
        return Err(io::Error::other("the font file changed while it was being loaded").into());
    }
    Ok(fonts)
}

/// How many bytes of a fork of `size` bytes can be read under the limit `max`: see [`fonts_at`].
fn readable(size: u64, max: u64) -> Result<usize, FontFileError> {
    let cap = max.min(MAX_FORK);
    if max != u64::MAX && size > cap {
        return Err(FontFileError::TooLarge { size, max: cap });
    }
    Ok(size.min(cap) as usize)
}

/// The fonts at the places `indexes` of the first `end` bytes of `fork`: those [`sfnt_resources`] gives for these bytes.
fn fonts_in(fork: &mut (impl Read + Seek), end: usize, indexes: &HashSet<u32>) -> io::Result<HashMap<u32, Arc<[u8]>>> {
    let mut fonts = Vec::new();
    let mut failed = None;
    let read = |at: usize, len: usize| part(fork, at..at.saturating_add(len).min(end)).map_err(|error| failed = Some(error)).ok();
    // The fonts after the last one asked for aren't looked at.
    let most = indexes.iter().max().map_or(0, |last| (*last as usize).saturating_add(1)).min(MAX_FONTS);
    let _ = collect(end, most, read, &mut fonts);
    if let Some(error) = failed {
        return Err(error);
    }
    // References can share data: it is read once.
    let mut read: HashMap<Range<usize>, Arc<[u8]>> = HashMap::new();
    let mut asked = HashMap::new();
    for (index, font) in (0..).zip(fonts).filter(|(index, _)| indexes.contains(index)) {
        let bytes = match read.get(&font) {
            Some(bytes) => Arc::clone(bytes),
            None => part(fork, font.clone())?.into(),
        };
        read.insert(font, Arc::clone(&bytes));
        asked.insert(index, bytes);
    }
    Ok(asked)
}

/// The bytes of `fork` at `range`, none when `range` ends before it starts. An error when the fork ends before them.
fn part(fork: &mut (impl Read + Seek), range: Range<usize>) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    if !range.is_empty() {
        fork.seek(SeekFrom::Start(range.start as u64))?;
        fork.take(range.len() as u64).read_to_end(&mut bytes)?;
        if bytes.len() < range.len() {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
    }
    #[cfg(test)]
    tests::FORK_BYTES.set(tests::FORK_BYTES.get() + bytes.len() as u64);
    Ok(bytes)
}

/// The fonts of the suitcase font at `path` ([`check_suitcase`]), read from its resource fork; none off macOS,
/// the only place such a fork is a part of a file.
/// A fork past the cap gives the fonts of its first [`MAX_FORK`] bytes, as it always has.
/// An error when the fork can't be read now, is gone, ends before the size it had when it was opened, or was opened
/// outside `confinement`.
pub(crate) fn read_fonts(path: &Path, confinement: Option<&Confinement>) -> io::Result<Vec<Vec<u8>>> {
    Ok(scan_fonts(path, confinement)?.0)
}

/// [`read_fonts`], and the metadata of the opened resource fork: its size, and the times and number of the file it is in.
pub(crate) fn scan_fonts(path: &Path, confinement: Option<&Confinement>) -> io::Result<(Vec<Vec<u8>>, Option<std::fs::Metadata>)> {
    let (fork, opened) = scan_fork(path, u64::MAX, confinement)?;
    Ok((sfnt_resources(&fork).into_iter().map(<[u8]>::to_vec).collect(), opened))
}

/// The read budget includes space for owned copies of suitcase fonts. A scan borrows the fonts from the fork.
pub(crate) fn read_cost(path: &Path) -> u64 {
    if is_suitcase(path) { fork_len(path).min(MAX_FORK).saturating_mul(2) } else { 0 }
}

/// Whether the file at `path` is a suitcase font: nothing in its data fork and something in its
/// resource fork.
pub(crate) fn is_suitcase(path: &Path) -> bool {
    check_suitcase(path).unwrap_or(false)
}

/// [`is_suitcase`], with an error when the file's data is empty and its resource fork can't be looked at now.
pub(crate) fn check_suitcase(path: &Path) -> io::Result<bool> {
    // Off macOS no file has a fork (but in this crate's tests, see `fork_path`): don't look at every font file twice.
    if !cfg!(any(target_os = "macos", test)) {
        return Ok(false);
    }
    std::fs::metadata(path).map_or(Ok(false), |meta| check_suitcase_of(path, &meta))
}

/// [`check_suitcase`] of the file at `path` whose metadata is `meta`.
pub(crate) fn check_suitcase_of(path: &Path, meta: &std::fs::Metadata) -> io::Result<bool> {
    if meta.is_file() && meta.len() == 0 { has_fork(fork_size(path)) } else { Ok(false) }
}

/// Whether a file has something in its resource fork, from the fork's length: a file without a fork has nothing,
/// and any other failure stays an error.
fn has_fork(size: io::Result<u64>) -> io::Result<bool> {
    match size {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        size => Ok(size? > 0),
    }
}

/// The length of the file's resource fork; 0 when there is none or it can't be looked at.
pub(crate) fn fork_len(path: &Path) -> u64 {
    fork_size(path).unwrap_or(0)
}

#[cfg(target_os = "macos")]
fn fork_path(path: &Path) -> std::path::PathBuf {
    path.join("..namedfork/rsrc")
}

/// The tests keep a fork in a file of its own where files have none, so every system runs them.
#[cfg(all(test, not(target_os = "macos")))]
fn fork_path(path: &Path) -> std::path::PathBuf {
    let mut fork = path.as_os_str().to_owned();
    fork.push(".fork");
    fork.into()
}

/// [`fork_len`], with an error when there is no resource fork or it can't be looked at.
#[cfg(any(target_os = "macos", test))]
pub(crate) fn fork_size(path: &Path) -> io::Result<u64> {
    std::fs::metadata(fork_path(path)).map(|m| m.len())
}

/// The file's resource fork, opened inside `confinement`.
#[cfg(any(target_os = "macos", test))]
fn open_fork(path: &Path, confinement: Option<&Confinement>) -> io::Result<File> {
    #[cfg(test)]
    tests::FORK_OPENS.set(tests::FORK_OPENS.get() + 1);
    let fork_path = fork_path(path);
    let file = File::open(&fork_path)?;
    if let Some(confinement) = confinement {
        confinement.check(&file, &fork_path)?;
    }
    Ok(file)
}

/// Read up to [`MAX_FORK`] bytes from the confined fork. Return no bytes if the fork exceeds `max_read`.
/// The metadata comes from the open file after the read.
#[cfg(any(target_os = "macos", test))]
pub(super) fn scan_fork(path: &Path, max_read: u64, confinement: Option<&Confinement>) -> io::Result<(Vec<u8>, Option<std::fs::Metadata>)> {
    let file = open_fork(path, confinement)?;
    let before = file.metadata()?;
    if before.len() > max_read {
        return Ok((Vec::new(), Some(before)));
    }
    let fork = read_measured(&file, before.len(), max_read.min(MAX_FORK))?;
    #[cfg(test)]
    tests::FORK_BYTES.set(tests::FORK_BYTES.get() + fork.len() as u64);
    let opened = file.metadata().ok();
    if opened.as_ref().is_some_and(|meta| meta.len() > max_read) {
        return Ok((Vec::new(), opened));
    }
    Ok((fork, opened))
}

/// The first `limit` bytes of `fork`, which had `size` bytes when it was opened. An error when it ends before that, since
/// a font could be missing or cut short then.
#[cfg(any(target_os = "macos", test))]
fn read_measured(fork: impl Read, size: u64, limit: u64) -> io::Result<Vec<u8>> {
    let mut read = Vec::new();
    fork.take(limit).read_to_end(&mut read)?;
    if (read.len() as u64) < size.min(limit) {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    Ok(read)
}

#[cfg(not(any(target_os = "macos", test)))]
pub(crate) fn fork_size(_: &Path) -> io::Result<u64> {
    Ok(0)
}

#[cfg(not(any(target_os = "macos", test)))]
fn open_fork(_: &Path, _: Option<&Confinement>) -> io::Result<File> {
    Err(io::ErrorKind::NotFound.into())
}

#[cfg(not(any(target_os = "macos", test)))]
pub(super) fn scan_fork(_: &Path, _: u64, _: Option<&Confinement>) -> io::Result<(Vec<u8>, Option<std::fs::Metadata>)> {
    Ok((Vec::new(), None))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    thread_local! {
        /// How many times this thread has opened a resource fork to read it.
        pub(crate) static FORK_OPENS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
        /// How many bytes of resource forks this thread has read.
        pub(crate) static FORK_BYTES: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    }

    /// Saves a suitcase font holding `fonts` at `path`, in a folder that exists, and gives the size of its resource fork.
    pub(crate) fn write_suitcase(path: &Path, fonts: &[Vec<u8>]) -> u64 {
        let fork = fork_of(fonts);
        std::fs::write(path, b"").unwrap();
        std::fs::write(fork_path(path), &fork).unwrap();
        fork.len() as u64
    }

    #[test]
    fn a_limit_refuses_a_fork_one_byte_over_it_and_never_passes_the_catalog_cap() {
        for (limit, max) in [(48 << 20, 48 << 20), (MAX_FORK, MAX_FORK), (MAX_FORK + 5, MAX_FORK)] {
            assert_eq!(readable(max, limit).ok(), Some(max as usize));
            assert!(matches!(readable(max + 1, limit), Err(FontFileError::TooLarge { size, max: m }) if size == max + 1 && m == max));
        }
        // Without a limit nothing is refused: the fonts of the bytes up to the cap.
        assert_eq!(readable(MAX_FORK + 1, u64::MAX).ok(), Some(MAX_FORK as usize));
    }

    /// A resource fork holding `fonts` as `sfnt` resources and one other resource (a `vers`), as
    /// a font utility writes them.
    pub(crate) fn fork_of(fonts: &[Vec<u8>]) -> Vec<u8> {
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

    /// The fork [`fork_of`] gives, with its map before its data.
    fn map_first(fonts: &[Vec<u8>]) -> Vec<u8> {
        let fork = fork_of(fonts);
        let (head, rest) = fork.split_at(256);
        let (data, map) = rest.split_at(be32(head, 8).unwrap());
        let mut first = Vec::new();
        for v in [256 + map.len() as u32, 256, data.len() as u32, map.len() as u32] {
            first.extend_from_slice(&v.to_be_bytes());
        }
        first.resize(256, 0);
        first.extend_from_slice(map);
        first.extend_from_slice(data);
        first
    }

    #[test]
    fn a_fork_read_in_parts_gives_the_fonts_a_whole_read_gives() {
        let fonts = [&b"\0\x01\0\0 regular"[..], b"", b"\0\x01\0\0 bold face"].map(<[u8]>::to_vec);
        let all: HashSet<u32> = (0..4).collect();
        for (order, fork) in [("the data first", fork_of(&fonts)), ("the map first", map_first(&fonts))] {
            let whole = |end: usize| -> HashMap<u32, Arc<[u8]>> { (0..).zip(sfnt_resources(&fork[..end]).into_iter().map(Arc::from)).collect() };
            assert_eq!(sfnt_resources(&fork), fonts, "{order}");
            // Damage keeps the same fonts either way: cut short at each byte, or each byte changed.
            for end in 0..=fork.len() {
                assert_eq!(fonts_in(&mut io::Cursor::new(&fork), end, &all).unwrap(), whole(end), "{order}: the first {end} bytes");
            }
            for at in 0..fork.len() {
                let mut damaged = fork.clone();
                damaged[at] ^= 0x81;
                let expected: Vec<&[u8]> = sfnt_resources(&damaged).into_iter().take(4).collect();
                let parts = fonts_in(&mut io::Cursor::new(&damaged), damaged.len(), &all).unwrap();
                let parts: Vec<&[u8]> = (0..4).map_while(|index| parts.get(&index).map(|font| &**font)).collect();
                assert_eq!(parts, expected, "{order}: byte {at} changed");
            }
            // Only the fonts asked for are given.
            let asked = fonts_in(&mut io::Cursor::new(&fork), fork.len(), &HashSet::from([2, 9])).unwrap();
            assert_eq!(asked, HashMap::from([(2, Arc::from(fonts[2].as_slice()))]), "{order}");
        }
    }

    #[test]
    fn a_font_is_read_without_the_others_wherever_the_map_is() {
        let fonts = [vec![1u8; 1024], vec![2; 1024], vec![3; 1024]];
        for (order, fork) in [("the data first", fork_of(&fonts)), ("the map first", map_first(&fonts))] {
            // The header, the lengths of the fonts and the map.
            let rest = 8 + 3 * 4 + be32(&fork, 12).unwrap() as u64;
            for (index, font) in (0..).zip(&fonts) {
                let before = FORK_BYTES.get();
                let asked = fonts_in(&mut io::Cursor::new(&fork), fork.len(), &HashSet::from([index])).unwrap();
                let bytes = FORK_BYTES.get() - before;
                assert_eq!(asked, HashMap::from([(index, Arc::from(font.as_slice()))]), "{order}: font {index}");
                assert!(bytes <= 1024 + rest, "{order}: font {index} read {bytes} bytes of {}", fork.len());
            }
        }
    }

    #[test]
    fn a_fork_that_ends_early_is_an_error_and_shared_data_is_read_once() {
        let fonts = [&b"\0\x01\0\0 regular"[..], b"\0\x01\0\0 bold face"].map(<[u8]>::to_vec);
        let mut fork = fork_of(&fonts);
        let all = HashSet::from([0, 1]);
        // The fork lost its last byte since its size was taken.
        let short = fonts_in(&mut io::Cursor::new(&fork[..fork.len() - 1]), fork.len(), &all);
        assert_eq!(short.unwrap_err().kind(), io::ErrorKind::UnexpectedEof);

        // The second font's reference (42 bytes into the type list, 28 bytes into the map) names the first one's data.
        let map = be32(&fork, 4).unwrap();
        let first = map + 28 + 30;
        fork.copy_within(first + 4..first + 8, first + 12 + 4);
        let shared = fonts_in(&mut io::Cursor::new(&fork), fork.len(), &all).unwrap();
        assert_eq!(&*shared[&0], fonts[0]);
        assert!(Arc::ptr_eq(&shared[&0], &shared[&1]));
    }

    #[test]
    fn a_fork_that_ends_before_its_size_is_an_error_and_one_past_the_limit_is_not() {
        let fork = fork_of(&[b"\0\x01\0\0 regular".to_vec()]);
        let size = fork.len() as u64;
        let read = |bytes: &[u8], limit| read_measured(bytes, size, limit).map_err(|error| error.kind());
        assert_eq!(read(&fork, size), Ok(fork.clone()));
        assert_eq!(read(&fork[..fork.len() - 1], MAX_FORK), Err(io::ErrorKind::UnexpectedEof));
        assert_eq!(read(&fork, size - 1), Ok(fork[..fork.len() - 1].to_vec()), "the limit ended the read");
        let grown = [fork.as_slice(), b"more"].concat();
        assert_eq!(read(&grown, MAX_FORK), Ok(grown.clone()));
    }

    #[test]
    fn a_fork_that_cannot_be_looked_at_is_an_error_and_a_missing_one_is_no_fork() {
        for kind in [io::ErrorKind::TimedOut, io::ErrorKind::PermissionDenied, io::ErrorKind::Other] {
            assert_eq!(has_fork(Err(kind.into())).unwrap_err().kind(), kind);
        }
        assert!(!has_fork(Err(io::ErrorKind::NotFound.into())).unwrap());
        assert!(!has_fork(Ok(0)).unwrap());
        assert!(has_fork(Ok(286)).unwrap());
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
