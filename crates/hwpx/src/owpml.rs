//! Reading a document another Hangul format rebuilds as OWPML element trees. `craft-hwp` reads
//! HWP 5.0 records into a header and sections of the same elements an HWPX holds, and this
//! crate's reader makes the document, so both formats read the same way.
//!
//! 본 제품은 한글과컴퓨터의 한글 문서 파일(.hwp) 공개 문서를 참고하여 개발하였습니다.

use craft_wordmodel::Document;

pub use crate::xml::Element;
use crate::{HwpxError, package::Package};

/// A picture or other binary item the sections refer to by its `id` (`binaryItemIDRef`).
#[derive(Clone, Debug)]
pub struct Binary {
    pub id: String,
    /// Its name, with the extension that tells its type ("BinData/BIN0001.png").
    pub name: String,
    pub data: Vec<u8>,
}

/// Read a header (`hh:head`) and sections (`hs:sec`, in order) into the model, as [`crate::read`]
/// reads them from an HWPX. Each paragraph's source is kept in `Document::kept`
/// ([`crate::KEPT_FORMAT`], numbered in document order per section); no file is kept in
/// `Document::passthrough`, so [`crate::write`] makes a new package of such a document.
pub fn read(header: Element, sections: Vec<Element>, binaries: Vec<Binary>) -> Result<Document, HwpxError> {
    let pkg = Package::from_trees(header, sections, binaries);
    crate::read::read(&pkg)
}

/// Parse OWPML XML into an element tree (prefixes made canonical, `hp:switch` blocks resolved);
/// with `number_paragraphs`, each paragraph is given its source number as a section's are.
pub fn parse(xml: &[u8], number_paragraphs: bool) -> Result<Element, HwpxError> {
    crate::xml::parse(xml, number_paragraphs)
}

/// The attribute this crate's writer puts on a table cell whose numbers or bullets it left out (a
/// cell of a table written on its own, as for another format).
pub const NUMBERED_CELL: &str = crate::write::new::NUMBERED_CELL;

/// An HWPX package as element trees: its header, its sections in reading order, and the binary
/// items (pictures) its manifest lists, for another format to be made from it (`craft-hwp` makes
/// an HWP 5.0 file of a new package so).
pub struct Opened {
    pub header: Element,
    pub sections: Vec<Element>,
    pub binaries: Vec<Binary>,
}

/// Open an HWPX package as element trees ([`Opened`]).
pub fn open(bytes: &[u8]) -> Result<Opened, HwpxError> {
    let pkg = Package::open(bytes)?;
    let header = match pkg.header_name.as_deref() {
        Some(name) => pkg.xml(name)?,
        None => Element::new("hh:head"),
    };
    let sections = pkg.section_names.iter().map(|name| pkg.xml(name)).collect::<Result<Vec<_>, _>>()?;
    let binaries = pkg
        .items
        .iter()
        .filter(|it| it.href.starts_with("BinData/"))
        .filter_map(|it| pkg.read(&it.href).map(|data| Binary { id: it.id.clone(), name: it.href.clone(), data: data.to_vec() }))
        .collect();
    Ok(Opened { header, sections, binaries })
}
