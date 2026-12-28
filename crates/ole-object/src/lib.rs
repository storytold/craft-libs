#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
//! The file inside an embedded OLE object, from the object's storage: the compound file
//! ([MS-CFB]) that a document keeps for it, such as `word/embeddings/oleObject1.bin`.
//!
//! [`read`] tells two kinds apart:
//!
//! - [`Embedded::Office`]: an older Office document. The storage is the document, so its bytes are
//!   the file.
//! - [`Embedded::Packaged`]: any other file, wrapped by the Windows packager in the stream
//!   `\1Ole10Native` with its name.
//!
//! The README says where each part of the layout comes from. The storage is untrusted: a packaged
//! file comes out at the length its stream gives for it or not at all, and never larger than its
//! storage. A wrong length that fits in the stream is not noticed. The names are not made safe to
//! save under. That is up to the app.

use craft_cfb::CompoundFile;

/// What an object's storage holds.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Embedded {
    /// The storage itself is a document of this program. Save the bytes given to [`read`]. This is
    /// told by the name of the document's main stream. Its contents are only checked to leave out a
    /// Microsoft Graph chart, which uses Excel's name: a damaged document is still the author's
    /// file, and its program may be able to repair it.
    Office(OfficeProgram),
    /// A file wrapped by the packager.
    Packaged(PackagedFile),
}

/// The program of an older Office document.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum OfficeProgram {
    Word,
    Excel,
    PowerPoint,
}

impl OfficeProgram {
    /// The extension of the program's documents, without a dot.
    pub fn extension(self) -> &'static str {
        match self {
            Self::Word => "doc",
            Self::Excel => "xls",
            Self::PowerPoint => "ppt",
        }
    }
}

/// A file wrapped by the packager. The two names come from the document's author, and either can be
/// empty. They are the UTF-16 names when the stream has those in full, each unless it is empty, and
/// otherwise the ones in the author's Windows code page, read as Windows-1252. A part of a name that
/// is not valid UTF-16 becomes U+FFFD.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct PackagedFile {
    /// The text shown under the object's icon: the file's name, unless the author typed a caption.
    pub label: String,
    /// The path the file was embedded from, usually a Windows path. It can hold the author's user
    /// name.
    pub source_path: String,
    /// The file, at the length the stream gives for it.
    pub bytes: Vec<u8>,
}

/// Why no file came out of a storage.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// The bytes are not a compound file, or it is too damaged to read.
    #[error("the object's storage can't be read: {0}")]
    Storage(craft_cfb::Error),
    /// The storage holds something else, such as another program's own data.
    #[error("the object holds no file of a known kind")]
    Unknown,
    /// The packager's stream ends before the file it describes.
    #[error("the packaged file is cut off")]
    Truncated,
}

/// The packager's stream ([MS-OLEDS] §2.3.6).
const NATIVE: &str = "\u{1}Ole10Native";

/// The main stream of an Excel workbook, and of a Microsoft Graph chart.
const WORKBOOK: &str = "Workbook";

/// The main stream of each kind of Office document: [MS-DOC] §2.1.1, [MS-XLS] §2.1.7.20, PRONOM fmt/59 for
/// Excel 5.0 and 95, and [MS-PPT] §2.1.2.
const OFFICE: [(&str, OfficeProgram); 4] = [
    ("WordDocument", OfficeProgram::Word),
    (WORKBOOK, OfficeProgram::Excel),
    ("Book", OfficeProgram::Excel),
    ("PowerPoint Document", OfficeProgram::PowerPoint),
];

/// Reads what the object's `storage` holds.
pub fn read(storage: &[u8]) -> Result<Embedded, Error> {
    let file = CompoundFile::open(storage).map_err(Error::Storage)?;
    if let Some((stream, program)) = OFFICE.iter().find(|(stream, _)| file.has_stream(stream)) {
        if *stream == WORKBOOK && is_graph(&file) {
            return Err(Error::Unknown);
        }
        return Ok(Embedded::Office(*program));
    }
    if !file.has_stream(NATIVE) {
        return Err(Error::Unknown);
    }
    let stream = file.read_path_capped(NATIVE, storage.len() as u64).map_err(Error::Storage)?;
    unpack(stream).map(Embedded::Packaged)
}

/// Whether the `Workbook` stream is a Microsoft Graph chart's ([MS-OGRAPH] §2.1.7.3). The version in
/// its first record, BOF, is 0x0680 (§2.4.13) where Excel's is 0x0600 ([MS-XLS] §2.4.21). A stream
/// that can't be read is not taken for a chart.
fn is_graph(file: &CompoundFile) -> bool {
    let mut start = Vec::new();
    let read = file.find(WORKBOOK).and_then(|id| file.copy_stream_range(id, 0, 6, &mut start));
    // The record's number, its length, and the version.
    read.is_ok() && matches!(start[..], [0x09, 0x08, _, _, 0x80, 0x06])
}

/// The packager's stream: the size of the rest, a marker, the label and the source path, two more
/// numbers, a temporary path, and the file. Newer writers repeat the three texts in UTF-16 after
/// the file, because the first ones are in the author's Windows code page, which isn't stored.
fn unpack(mut stream: Vec<u8>) -> Result<PackagedFile, Error> {
    /// The markers of a named file. Other programs keep their own data in this stream.
    const NAMED: u16 = 2;
    const EMBEDDED: u16 = 3;
    let mut r = Reader { bytes: &stream, at: 0 };
    // Not checked: the file has a count of its own, which has to fit in the stream.
    let _size = r.u32()?;
    if r.u16()? != NAMED {
        return Err(Error::Unknown);
    }
    let (label, source_path) = (r.ansi()?, r.ansi()?);
    let _reserved = r.u16()?;
    if r.u16()? != EMBEDDED {
        return Err(Error::Unknown);
    }
    let _temporary_path = r.counted(1)?;
    let start = r.at + 4;
    let end = start + r.counted(1)?.len();
    let (wide_label, wide_source_path) = r.utf16_names().unwrap_or_default();
    let label = if wide_label.is_empty() { label } else { wide_label };
    let source_path = if wide_source_path.is_empty() { source_path } else { wide_source_path };
    stream.truncate(end);
    stream.drain(..start);
    Ok(PackagedFile { label, source_path, bytes: stream })
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, len: usize) -> Result<&'a [u8], Error> {
        let end = self.at.checked_add(len).ok_or(Error::Truncated)?;
        let taken = self.bytes.get(self.at..end).ok_or(Error::Truncated)?;
        self.at = end;
        Ok(taken)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N], Error> {
        self.take(N)?.try_into().map_err(|_| Error::Truncated)
    }

    fn u16(&mut self) -> Result<u16, Error> {
        self.array().map(u16::from_le_bytes)
    }

    fn u32(&mut self) -> Result<u32, Error> {
        self.array().map(u32::from_le_bytes)
    }

    /// A count of units, then that many units of `unit` bytes.
    fn counted(&mut self, unit: usize) -> Result<&'a [u8], Error> {
        let len = usize::try_from(self.u32()?).ok().and_then(|n| n.checked_mul(unit));
        self.take(len.ok_or(Error::Truncated)?)
    }

    /// Text up to a NUL, read as Windows-1252.
    fn ansi(&mut self) -> Result<String, Error> {
        let rest = self.bytes.get(self.at..).unwrap_or_default();
        let len = rest.iter().position(|&b| b == 0).ok_or(Error::Truncated)?;
        let text = self.take(len)?.iter().map(|&b| craft_codepage::cp1252(b)).collect();
        self.take(1)?;
        Ok(text)
    }

    /// The label and source path in UTF-16, when both are there in full. Either can be empty.
    fn utf16_names(&mut self) -> Option<(String, String)> {
        let _temporary_path = self.counted(2).ok()?;
        Some((utf16(self.counted(2).ok()?), utf16(self.counted(2).ok()?)))
    }
}

/// UTF-16 text, up to a NUL if there is one.
fn utf16(bytes: &[u8]) -> String {
    let units = bytes.as_chunks::<2>().0.iter().map(|b| u16::from_le_bytes(*b)).take_while(|&u| u != 0);
    char::decode_utf16(units).map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER)).collect()
}

#[cfg(test)]
mod tests;
