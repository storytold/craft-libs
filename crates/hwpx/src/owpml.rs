//! Reading and saving a document another Hangul format rebuilds as OWPML element trees.
//! `craft-hwp` reads HWP 5.0 records into a header and sections of the same elements an HWPX
//! holds, and this crate's reader makes the document, so both formats read the same way; saving
//! edits back, this crate's write-back says which elements change ([`plan`]), so both formats
//! save the same way.
//!
//! 본 제품은 한글과컴퓨터의 한글 문서 파일(.hwp) 공개 문서를 참고하여 개발하였습니다.

use craft_wordmodel::Document;

pub use crate::xml::Element;
use crate::{HwpxError, SaveReport, WriteOptions, package::Package};

/// Namespaces bound on the XML of the section trees handed to the write-back.
const SECTION_NS: &str = r#"xmlns:hs="http://www.hancom.co.kr/hwpml/2011/section" xmlns:hp="http://www.hancom.co.kr/hwpml/2011/paragraph" xmlns:hc="http://www.hancom.co.kr/hwpml/2011/core""#;
/// Namespaces bound on the XML of the header tree.
const HEAD_NS: &str = r#"xmlns:hh="http://www.hancom.co.kr/hwpml/2011/head" xmlns:hc="http://www.hancom.co.kr/hwpml/2011/core""#;

/// A picture or other binary item the sections refer to by its `id` (`binaryItemIDRef`).
#[derive(Clone, Debug)]
pub struct Binary {
    pub id: String,
    /// Its name, with the extension that tells its type ("BinData/BIN0001.png").
    pub name: String,
    pub data: Vec<u8>,
}

/// The size in pixels of a stored image (PNG, JPEG, GIF, BMP ...), as the reader takes it.
pub fn picture_pixels(data: &[u8]) -> Option<(u32, u32)> {
    crate::read::pixel_size(data)
}

/// The crop of a picture whose `hp:imgClip` is `clip` (left, top, right, bottom), as the reader
/// takes it: the fraction cut from each side (left, top, right, bottom). The clip is in the
/// picture's own size: `dim` (`hp:imgDim` width, height) when given, else its `pixels`
/// ([`picture_pixels`]) at 96 dpi.
pub fn picture_crop(clip: [i64; 4], dim: Option<(i64, i64)>, pixels: Option<(u32, u32)>) -> [f32; 4] {
    let full = dim.filter(|d| d.0 > 0).unwrap_or_else(|| {
        let (w, h) = pixels.unwrap_or((0, 0));
        (i64::from(w) * 75, i64::from(h) * 75)
    });
    crate::read::drawing::crop_of(clip, full)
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

/// The attribute a reader of another format puts on the paragraphs of the trees it passes to
/// [`plan`], naming where each came from in its file. A paragraph [`plan`] makes as a copy of
/// another doesn't keep it, so new paragraphs are told from the ones read.
pub const SOURCE_RECORD: &str = "hwprec";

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

/// A shape the write-back added to the header: its element (`charPr`, `paraPr`, `borderFill`,
/// `fontface` ...), its new id, and the id of the shape it is a copy of with some values changed
/// (none for one made from scratch, as a new table's cell borders).
#[derive(Clone, Debug, PartialEq)]
pub struct AddedShape {
    pub element: &'static str,
    pub id: i64,
    pub copies: Option<i64>,
}

/// A picture the write-back added: its name with its extension ("BinData/image3.png"), the id
/// the sections refer to it by (`binaryItemIDRef`), its media type and its bytes.
#[derive(Clone, Debug)]
pub struct NewPicture {
    pub name: String,
    pub id: String,
    pub media_type: &'static str,
    pub data: Vec<u8>,
}

/// What saving an edited document into the trees it was read from changes ([`plan`]).
#[derive(Debug)]
pub struct Planned {
    /// Each section with the edits written into it, in the order given; `None` where nothing
    /// changed.
    pub sections: Vec<Option<Element>>,
    /// The header with the shapes the edits need added; `None` when none were.
    pub header: Option<Element>,
    /// The shapes added to the header, in the order they were added.
    pub added: Vec<AddedShape>,
    /// The pictures added.
    pub pictures: Vec<NewPicture>,
    /// What was written and what was left out, as [`crate::write_reported`] reports it.
    pub report: SaveReport,
}

/// The edits of `edited` (a document read with [`read`] from `header`, `sections` and
/// `binaries`, then edited) written into those trees as this crate writes them into an HWPX
/// file: the paragraphs, tables and pictures that changed, everything else as it was. With
/// `formatting` false only text edits are written, the header is left alone and no pictures are
/// added (for a format whose header can't take the shapes the edits need). Every paragraph of a
/// section keeps the attributes it was read with, so the caller can find its source again.
pub fn plan(
    header: &Element,
    sections: &[Element],
    binaries: Vec<Binary>,
    edited: &Document,
    opts: &WriteOptions,
    formatting: bool,
) -> Result<Planned, HwpxError> {
    let texts: Vec<String> = sections.iter().map(|s| s.to_xml(SECTION_NS)).collect();
    let pkg = Package::from_trees(header.clone(), sections.to_vec(), binaries);
    let (before, origins) = crate::read::read_with_origins(&pkg)?;
    let owned = crate::write::back::unshared(edited);
    let after = owned.as_ref().unwrap_or(edited);
    let (before_marks, after_marks) = crate::write::marks::mark(&before, &origins, after);
    let docs =
        crate::write::back::Docs { before: &before, before_marks: &before_marks, after, after_marks: &after_marks, hangul_font: opts.hangul_font };
    let head = formatting.then(|| header.to_xml(HEAD_NS));
    let made = crate::write::back::plan(&pkg, texts, head, &docs, formatting, formatting, formatting)?;
    let parse = |t: &str| crate::xml::parse(t.as_bytes(), false);
    Ok(Planned {
        sections: made.sections.iter().map(|t| t.as_deref().map(parse).transpose()).collect::<Result<_, _>>()?,
        header: made.header.as_deref().map(parse).transpose()?,
        added: made
            .sources
            .into_iter()
            .map(|(element, id, copies)| AddedShape { element, id, copies: copies.and_then(|c| c.parse().ok()) })
            .collect(),
        pictures: made.media.into_iter().map(|(name, id, media_type, data)| NewPicture { name, id, media_type, data }).collect(),
        report: made.report,
    })
}
