//! Fonts stored deflated in the app and unpacked in memory the first time their bytes are read.
//!
//! [`Embed::pack`](crate::Embed::pack) writes a table of [`PackedFace`]s, and [`pack_file`] packs one font file of the
//! app's own.

use std::io::{self, Read as _, Write as _};
use std::path::Path;
use std::sync::OnceLock;

use crate::embed::{MAX_FILE_BYTES, read_bounded, rerun_if_changed};
use crate::{EmbeddedFace, Error};

/// The tables [`PackedFont::metadata`] leaves empty: outlines, hinting, layout and per-glyph metrics.
const PACKED_TABLES: [&[u8; 4]; 22] = [
    b"BASE", b"CFF ", b"CFF2", b"DSIG", b"GDEF", b"GPOS", b"GSUB", b"HVAR", b"JSTF", b"VORG", b"VVAR", b"cvar", b"cvt ", b"fpgm", b"gasp", b"glyf",
    b"gvar", b"hdmx", b"hmtx", b"loca", b"prep", b"vmtx",
];

/// A font file stored in the app as a small uncompressed font of its metadata and a deflated rest.
///
/// [`Self::metadata`] answers questions about the font (its names, line metrics, axes and characters) without
/// unpacking it. [`Self::bytes`] unpacks the file the first time and keeps it for the life of the process, so every
/// reader shares one copy. Both can be called from any thread.
pub struct PackedFont {
    metadata: &'static [u8],
    deflated: &'static [u8],
    parts: &'static [[usize; 3]],
    len: usize,
    unpacked: OnceLock<Result<Box<[u8]>, UnpackError>>,
}

/// A [`PackedFont`]'s data does not unpack to a font file of the size it was made from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct UnpackError;

impl std::fmt::Display for UnpackError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the packed font data is damaged")
    }
}

impl std::error::Error for UnpackError {}

impl PackedFont {
    /// Called by the source that [`Embed::pack`](crate::Embed::pack) and [`pack_file`] generate. Each of `parts` is a
    /// range the font file shares with `metadata`: its start in the file, its start in `metadata` and its length.
    #[doc(hidden)]
    pub const fn new(metadata: &'static [u8], deflated: &'static [u8], parts: &'static [[usize; 3]], len: usize) -> Self {
        Self { metadata, deflated, parts, len, unpacked: OnceLock::new() }
    }

    /// `font` packed as [`pack_file`] would, in memory that is never freed. For tests, which have no build script.
    #[doc(hidden)]
    pub fn leaked(font: &[u8]) -> io::Result<Self> {
        let Packed { metadata, deflated, parts } = Packed::of(font, None)?;
        Ok(Self::new(metadata.leak(), deflated.leak(), parts.leak(), font.len()))
    }

    /// A font file with the same table directory as the packed one. Its tables of outlines, layout and glyph metrics
    /// are empty, and its other tables (`name`, `cmap`, `OS/2`, `head`, `hhea`, `fvar` and so on) are whole. For a font
    /// collection, which is stored as it is, this is the whole file.
    pub fn metadata(&self) -> &'static [u8] {
        self.metadata
    }

    /// The font file, unpacked by the first call. Calls on other threads meanwhile wait for it.
    ///
    /// # Errors
    ///
    /// [`UnpackError`] when the stored data is damaged; every later call gives the same answer.
    pub fn bytes(&self) -> Result<&[u8], UnpackError> {
        if self.is_whole() {
            return Ok(self.metadata);
        }
        self.unpacked.get_or_init(|| unpack(self.metadata, self.deflated, self.parts, self.len)).as_deref().map_err(|e| *e)
    }

    /// Whether [`Self::bytes`] has nothing left to unpack.
    pub fn is_unpacked(&self) -> bool {
        self.is_whole() || self.unpacked.get().is_some()
    }

    /// The size of the font file in bytes.
    pub fn size(&self) -> usize {
        self.len
    }

    /// Whether the metadata font is the font file itself.
    fn is_whole(&self) -> bool {
        self.deflated.is_empty() && self.metadata.len() == self.len
    }
}

impl std::fmt::Debug for PackedFont {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "PackedFont([{} bytes], unpacked: {})", self.len, self.is_unpacked())
    }
}

/// A craft-fonts face that [`Embed::pack`](crate::Embed::pack) stored deflated: one line of `fonts/manifest.txt`.
#[derive(Debug)]
#[non_exhaustive]
pub struct PackedFace {
    /// Family name, e.g. `"Noto Sans Arabic"`.
    pub family: &'static str,
    /// Style, e.g. `"Regular"` or `"Bold"`.
    pub style: &'static str,
    /// Script tags, as in [`EmbeddedFace::scripts`].
    pub scripts: &'static [&'static str],
    /// Face index in a font collection (`.ttc`); `0` for a single font.
    pub index: u32,
    /// The manifest line's `role`, as in [`EmbeddedFace::role`].
    pub role: Option<&'static str>,
    /// The font file.
    pub font: PackedFont,
}

impl PackedFace {
    /// A face at index 0 of `font` with no `role`.
    pub const fn new(family: &'static str, style: &'static str, scripts: &'static [&'static str], font: PackedFont) -> Self {
        Self { family, style, scripts, index: 0, role: None, font }
    }

    /// The same face at `index` in a font collection (`.ttc`).
    #[must_use]
    pub const fn with_index(mut self, index: u32) -> Self {
        self.index = index;
        self
    }

    /// The same face with the manifest line's `role`.
    #[must_use]
    pub const fn with_role(mut self, role: Option<&'static str>) -> Self {
        self.role = role;
        self
    }

    /// The face's names, scripts, index and role as an [`EmbeddedFace`] whose `bytes` are empty. It does not unpack
    /// the font.
    pub fn described(&self) -> EmbeddedFace {
        self.with_bytes(&[])
    }

    /// The face with its unpacked bytes ([`PackedFont::bytes`]).
    ///
    /// # Errors
    ///
    /// [`UnpackError`] when the stored data is damaged.
    pub fn embedded(&'static self) -> Result<EmbeddedFace, UnpackError> {
        Ok(self.with_bytes(self.font.bytes()?))
    }

    fn with_bytes(&self, bytes: &'static [u8]) -> EmbeddedFace {
        EmbeddedFace { family: self.family, style: self.style, scripts: self.scripts, index: self.index, bytes, role: self.role }
    }
}

/// Inflates `deflated` and puts it together with `parts` of `metadata` into the font file of `len` bytes.
fn unpack(metadata: &[u8], deflated: &[u8], parts: &[[usize; 3]], len: usize) -> Result<Box<[u8]>, UnpackError> {
    let mut rest = flate2::read::DeflateDecoder::new(deflated);
    let mut file = vec![0; len];
    let mut done = 0;
    for &[at, from, part_len] in parts {
        let end = at.checked_add(part_len).ok_or(UnpackError)?;
        rest.read_exact(file.get_mut(done..at).ok_or(UnpackError)?).map_err(|_| UnpackError)?;
        let source = from.checked_add(part_len).and_then(|to| metadata.get(from..to)).ok_or(UnpackError)?;
        file.get_mut(at..end).ok_or(UnpackError)?.copy_from_slice(source);
        done = end;
    }
    rest.read_exact(file.get_mut(done..).ok_or(UnpackError)?).map_err(|_| UnpackError)?;
    // The deflated data ends where the file does.
    match rest.read(&mut [0]) {
        Ok(0) => Ok(file.into_boxed_slice()),
        _ => Err(UnpackError),
    }
}

/// A font file split and deflated, as [`PackedFont::new`] takes it.
struct Packed {
    metadata: Vec<u8>,
    deflated: Vec<u8>,
    parts: Vec<[usize; 3]>,
}

impl Packed {
    /// Packs `font`, with the deflated data `kept` from an earlier build when that is still right for it. A file whose
    /// table directory can't be split (a collection, or a damaged font) is kept whole as its own metadata.
    fn of(font: &[u8], kept: Option<Vec<u8>>) -> io::Result<Self> {
        let whole = || Self { metadata: font.to_vec(), deflated: Vec::new(), parts: Vec::new() };
        let Some((metadata, parts)) = split(font) else { return Ok(whole()) };
        let unpacks = |deflated: &[u8]| unpack(&metadata, deflated, &parts, font.len()).is_ok_and(|file| *file == *font);
        let deflated = match kept.filter(|kept| unpacks(kept)) {
            Some(kept) => kept,
            None => {
                let deflated = deflate(font, &parts)?;
                // The app must read the file it was given; one whose directory describes it wrongly may not unpack.
                if !unpacks(&deflated) {
                    return Ok(whole());
                }
                deflated
            }
        };
        Ok(Self { metadata, deflated, parts })
    }
}

/// Everything in `font` outside `parts`, deflated.
fn deflate(font: &[u8], parts: &[[usize; 3]]) -> io::Result<Vec<u8>> {
    let mut deflate = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::best());
    let mut done = 0;
    for &[at, _, len] in parts {
        deflate.write_all(font.get(done..at).unwrap_or_default())?;
        done = at + len;
    }
    deflate.write_all(font.get(done..).unwrap_or_default())?;
    deflate.finish()
}

/// The metadata font of `font` and the ranges the two share, in the order they have in `font`.
fn split(font: &[u8]) -> Option<(Vec<u8>, Vec<[usize; 3]>)> {
    let be32 = |at: usize| usize::try_from(u32::from_be_bytes(font.get(at..at + 4)?.try_into().ok()?)).ok();
    if !matches!(font.get(..4)?, [0, 1, 0, 0] | b"OTTO" | b"true") {
        return None;
    }
    let tables = usize::from(u16::from_be_bytes(font.get(4..6)?.try_into().ok()?));
    let directory = 12 + 16 * tables;
    // Where each kept table is in the font (`None` for a packed one).
    let mut kept = Vec::new();
    for record in (12..directory).step_by(16) {
        let tag = font.get(record..record + 4)?;
        let (at, len) = (be32(record + 8)?, be32(record + 12)?);
        font.get(at..at.checked_add(len)?)?;
        let packed = len == 0 || PACKED_TABLES.iter().any(|packed| *packed == tag);
        kept.push((!packed).then_some((at, len)));
    }
    // Checked before anything is copied: tables that share bytes could add up to far more than the file.
    let mut ranges: Vec<(usize, usize)> = kept.iter().flatten().copied().collect();
    ranges.sort_unstable();
    if !ranges.is_sorted_by(|a, b| a.0 + a.1 <= b.0) {
        return None;
    }
    let mut metadata = font.get(..directory)?.to_vec();
    let mut parts = Vec::new();
    for (record, table) in (12..directory).step_by(16).zip(kept) {
        let from = metadata.len();
        let (at, len) = table.unwrap_or_default();
        metadata.get_mut(record + 8..record + 12)?.copy_from_slice(&u32::try_from(from).ok()?.to_be_bytes());
        metadata.get_mut(record + 12..record + 16)?.copy_from_slice(&u32::try_from(len).ok()?.to_be_bytes());
        if len > 0 {
            metadata.extend_from_slice(font.get(at..at + len)?);
            metadata.resize(metadata.len().next_multiple_of(4), 0);
            parts.push([at, from, len]);
        }
    }
    parts.sort_unstable();
    Some((metadata, parts))
}

/// Packs the font file `font` into two files in the directory `out_dir`, and returns the source of a [`PackedFont`]
/// expression that includes them; `PackedFont` must be in scope where it is used. For the fonts of an app's own, called
/// from its `build.rs`; [`Embed::pack`](crate::Embed::pack) does it for the faces of a craft-fonts checkout. Prints
/// `cargo::rerun-if-changed` for `font`. Files from an earlier build are used again while they match the font.
///
/// # Errors
///
/// [`Error::Read`] when `font` can't be read, [`Error::Write`] when the files can't be written, and
/// [`Error::NonUtf8Path`] or [`Error::LineBreakInPath`] for a path that Cargo or `include_bytes!` can't take.
pub fn pack_file(font: impl AsRef<Path>, out_dir: impl AsRef<Path>) -> Result<String, Error> {
    let font = font.as_ref();
    if font.to_str().is_none() {
        return Err(Error::NonUtf8Path { path: font.to_path_buf() });
    }
    let mut cargo = Vec::new();
    rerun_if_changed(&mut cargo, font)?;
    for line in cargo {
        println!("{line}");
    }
    pack_into(font, out_dir.as_ref())
}

/// [`pack_file`] without the line for Cargo.
pub(crate) fn pack_into(path: &Path, out_dir: &Path) -> Result<String, Error> {
    let write_error = |path: &Path, source| Error::Write { path: path.to_path_buf(), source };
    // `include_bytes!` looks for a relative path beside the source that includes it.
    let out_dir = std::path::absolute(out_dir).map_err(|source| write_error(out_dir, source))?;
    let font = read_bounded(path, MAX_FILE_BYTES).map_err(|source| Error::Read { path: path.to_path_buf(), source })?;
    let name = crate::sha256::hex(&font);
    let (metadata_file, deflated_file) = (out_dir.join(format!("{name}.metadata")), out_dir.join(format!("{name}.deflate")));
    std::fs::create_dir_all(&out_dir).map_err(|source| write_error(&out_dir, source))?;
    let kept = read_bounded(&deflated_file, MAX_FILE_BYTES).ok();
    let packed = Packed::of(&font, kept).map_err(|source| write_error(&deflated_file, source))?;
    for (path, bytes) in [(&metadata_file, &packed.metadata), (&deflated_file, &packed.deflated)] {
        // Rewriting identical bytes would make Cargo rebuild the crate that embeds them.
        if !read_bounded(path, MAX_FILE_BYTES).is_ok_and(|old| old == *bytes) {
            std::fs::write(path, bytes).map_err(|source| write_error(path, source))?;
        }
    }
    let shown = |path: &Path| path.to_str().map(str::to_owned).ok_or_else(|| Error::NonUtf8Path { path: path.to_path_buf() });
    let (metadata, deflated) = (shown(&metadata_file)?, shown(&deflated_file)?);
    Ok(format!("PackedFont::new(include_bytes!({metadata:?}), include_bytes!({deflated:?}), &{:?}, {})", packed.parts, font.len()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const TINY: &[u8] = include_bytes!("../tests/fixture/subset/Tiny-glyf.ttf");

    fn stored(font: &[u8]) -> PackedFont {
        PackedFont::leaked(font).unwrap()
    }

    /// Where the record of table `tag` is in the directory of `font`.
    fn record(font: &[u8], tag: &[u8; 4]) -> usize {
        let count = usize::from(u16::from_be_bytes([font[4], font[5]]));
        (12..12 + 16 * count).step_by(16).find(|&at| font[at..].starts_with(tag)).unwrap()
    }

    fn table<'a>(font: &'a [u8], tag: &[u8; 4]) -> &'a [u8] {
        let record = record(font, tag);
        let at = |i: usize| u32::from_be_bytes(font[record + i..record + i + 4].try_into().unwrap()) as usize;
        &font[at(8)..at(8) + at(12)]
    }

    #[test]
    fn threads_unpack_a_font_once_and_share_it() {
        let font = stored(TINY);
        assert!(!font.is_unpacked());
        let [a, b] = std::thread::scope(|scope| [(); 2].map(|()| scope.spawn(|| font.bytes().unwrap())).map(|reader| reader.join().unwrap()));
        assert_eq!(a, TINY);
        assert_eq!(a.as_ptr(), b.as_ptr());
        assert!(font.is_unpacked());
    }

    #[test]
    fn the_metadata_font_answers_without_unpacking() {
        let font = stored(TINY);
        let coverage = crate::coverage::of_face(font.metadata(), 0).unwrap();
        assert!(crate::coverage::contains(&coverage, 'A') && !crate::coverage::contains(&coverage, '\u{0E01}'));
        assert_eq!(table(font.metadata(), b"head"), table(TINY, b"head"));
        assert_ne!(table(TINY, b"glyf"), b"");
        assert_eq!(table(font.metadata(), b"glyf"), b"", "the table is listed, and empty");
        assert!(!font.is_unpacked());
    }

    #[test]
    fn a_file_that_cannot_be_split_is_kept_whole() {
        let mut overlapping = TINY.to_vec();
        let (head, name) = (record(TINY, b"head"), record(TINY, b"name"));
        overlapping.copy_within(head + 8..head + 16, name + 8);
        for font in [b"ttcf\0\x01\0\0".as_slice(), b"not a font", b"", &TINY[..40], &overlapping] {
            let whole = stored(font);
            assert!(whole.is_unpacked(), "{whole:?}");
            assert_eq!((whole.metadata(), whole.bytes()), (font, Ok(font)));
        }
    }

    #[test]
    fn damaged_data_is_an_error() {
        let Packed { metadata, deflated, parts } = Packed::of(TINY, None).unwrap();
        let cut = &deflated[..deflated.len() / 2];
        assert_eq!(unpack(&metadata, cut, &parts, TINY.len()), Err(UnpackError), "data that ends early");
        assert_eq!(unpack(&metadata, &deflated, &parts, TINY.len() - 1), Err(UnpackError), "more data than the file has");
        assert_eq!(unpack(&metadata[..12], &deflated, &parts, TINY.len()), Err(UnpackError), "metadata that is too short");
        assert_eq!(unpack(&metadata, &deflated, &[[usize::MAX, 0, 4]], TINY.len()), Err(UnpackError), "a part outside the file");
        let damaged = PackedFont::new(b"", b"\xff", &[], 4);
        assert_eq!((damaged.bytes(), damaged.bytes()), (Err(UnpackError), Err(UnpackError)));
    }

    #[test]
    fn kept_data_of_another_font_is_not_used() {
        let mut other = TINY.to_vec();
        let last = other.last_mut().unwrap();
        *last = last.wrapping_add(1);
        let kept = Packed::of(&other, None).unwrap().deflated;
        let packed = Packed::of(TINY, Some(kept)).unwrap();
        assert_eq!(unpack(&packed.metadata, &packed.deflated, &packed.parts, TINY.len()).as_deref(), Ok(TINY));
    }
}
