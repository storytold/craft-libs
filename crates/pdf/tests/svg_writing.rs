//! SVG drawings on a PDF page: parsed with the usvg of craft-svg and drawn by krilla-svg.
#![cfg(feature = "write-svg")]
#![allow(clippy::unwrap_used, clippy::panic)]

use std::sync::Arc;

use backend::geom::Size;
use backend::page::PageSettings;
use craft_pdf::write::svg::usvg::fontdb::{FaceInfo, ID, Language, Source, Stretch, Style, Weight};
use craft_pdf::write::svg::{Document, Error, Limits, SvgSettings, usvg};
use craft_pdf::write::{Metadata, Writer, backend};
use hayro_syntax::Pdf;
use hayro_syntax::object::{Name, Object, Stream};

/// A TrueType font named "Tiny" that has an "A".
const TINY_GLYF: &[u8] = include_bytes!("../../fonts-build/tests/fixture/subset/Tiny-glyf.ttf");

/// A drawing 40 wide and 20 high around `body`.
fn svg(body: &str) -> String {
    format!("<svg xmlns='http://www.w3.org/2000/svg' width='40' height='20'>{body}</svg>")
}

fn parsed(text: &str, options: usvg::Options<'_>) -> Document {
    Document::parse(text.as_bytes(), Limits::default(), options).unwrap()
}

/// `drawing` on a page of its own size, 40 by 20 points, with filters at one pixel to the point.
fn page(drawing: &Document) -> (Result<(), Error>, Pdf) {
    let mut writer = Writer::new(backend::SerializeSettings::default(), Metadata::default());
    let mut page = writer.document_mut().start_page_with(PageSettings::from_wh(40.0, 20.0).unwrap());
    let mut surface = page.surface();
    let settings = SvgSettings { filter_scale: 1.0, ..SvgSettings::default() };
    let drawn = drawing.draw(&mut surface, Size::from_wh(40.0, 20.0).unwrap(), settings);
    surface.finish();
    page.finish();
    (drawn, Pdf::new(Arc::new(writer.finish().unwrap())).unwrap())
}

/// The width and height of each image in `pdf` that is not a soft mask.
fn images(pdf: &Pdf) -> Vec<(i32, i32)> {
    let mut sizes = Vec::new();
    for object in pdf.objects() {
        let Object::Stream(stream) = object else { continue };
        let dict = stream.dict();
        let named = |key: &[u8], value: &[u8]| dict.get::<Name<'_>>(key).is_some_and(|name| &*name == value);
        if named(b"Subtype", b"Image") && !named(b"ColorSpace", b"DeviceGray") {
            sizes.push((dict.get::<i32>(b"Width").unwrap(), dict.get::<i32>(b"Height").unwrap()));
        }
    }
    sizes
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn a_filter_is_drawn_over_its_whole_region() {
    // The rectangle is 20 by 10, and the region of the filter twice that.
    let filter = "<filter id='f' x='-.5' y='-.5' width='2' height='2'><feFlood flood-color='red' flood-opacity='.5'/></filter>";
    let drawing = svg(&format!("{filter}<rect x='10' y='5' width='20' height='10' filter='url(#f)'/>"));
    let drawn = |text: &str| {
        let (result, pdf) = page(&parsed(text, usvg::Options::default()));
        result.unwrap();
        images(&pdf)
    };
    assert_eq!(drawn(&drawing), [(40, 20)]);
    // Without the filter there is nothing to turn into an image.
    assert!(drawn(&svg("<rect x='10' y='5' width='20' height='10'/>")).is_empty());
}

/// A font database with [`TINY_GLYF`], read from `source`, as the family "Tiny". The font has no PostScript name, which
/// loading it would ask for.
fn tiny(source: Source) -> usvg::fontdb::Database {
    let mut fonts = usvg::fontdb::Database::new();
    fonts.push_face_info(FaceInfo {
        id: ID::dummy(),
        source,
        index: 0,
        families: vec![("Tiny".into(), Language::English_UnitedStates)],
        post_script_name: "Tiny".into(),
        style: Style::Normal,
        weight: Weight::NORMAL,
        stretch: Stretch::Normal,
        monospaced: false,
    });
    fonts
}

/// A drawing of an "A" in the font `family` of `fonts`, beside a rectangle.
fn letter(fonts: usvg::fontdb::Database, family: &str) -> Document {
    let options = usvg::Options { fontdb: Arc::new(fonts), ..Default::default() };
    parsed(&svg(&format!("<text x='2' y='15' font-size='10' font-family='{family}'>A</text><rect x='20' y='5' width='10' height='10'/>")), options)
}

/// How many fonts the PDF of [`letter`] embeds.
fn embedded(fonts: usvg::fontdb::Database, family: &str) -> usize {
    let (result, pdf) = page(&letter(fonts, family));
    result.unwrap();
    let descriptor = |object: &Object<'_>| matches!(object, Object::Dict(dict) if dict.get::<Stream<'_>>(b"FontFile2").is_some());
    pdf.objects().into_iter().filter(descriptor).count()
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn text_is_embedded_with_the_font_of_the_options() {
    let fonts = tiny(Source::Binary(Arc::new(TINY_GLYF)));
    assert_eq!(embedded(fonts.clone(), "Tiny"), 1);
    assert_eq!(embedded(fonts, "Missing"), 0);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn text_in_a_font_file_is_embedded_or_refused() {
    use hayro_syntax::content::ops::TypedInstruction;

    let folder = craft_testkit::temp::TempDir::new("svg-font").unwrap();
    let path = folder.file("tiny.ttf").unwrap();
    std::fs::write(&path, TINY_GLYF).unwrap();
    let fonts = tiny(Source::File(path.clone()));
    assert_eq!(embedded(fonts.clone(), "Tiny"), 1);

    // Parse with the intact font, then draw after changing or removing its file.
    let drawing = letter(fonts, "Tiny");
    let most = u64::try_from(craft_pdf::write::MAX_FONT_BYTES).unwrap();
    std::fs::OpenOptions::new().write(true).open(&path).unwrap().set_len(most + 1).unwrap();
    assert!(matches!(page(&drawing).0, Err(Error::Draw)));
    std::fs::write(&path, b"invalid font data").unwrap();
    let (result, pdf) = page(&drawing);
    assert!(matches!(result, Err(Error::Draw)));
    let mut operations = pdf.pages()[0].typed_operations();
    let mut filled_shape = false;
    while let Some(operation) = operations.next() {
        if matches!(operation, TypedInstruction::FillPathNonZero(_)) {
            filled_shape = true;
            break;
        }
    }
    assert!(filled_shape);
    std::fs::remove_file(&path).unwrap();
    assert!(matches!(page(&drawing).0, Err(Error::Draw)));
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen_test::wasm_bindgen_test)]
#[cfg_attr(not(target_arch = "wasm32"), test)]
fn the_options_say_how_many_elements_a_drawing_may_have() {
    // The field is one of the copy in `vendor/usvg`: a parser of another version would not have it.
    let drawing = svg(&"<rect width='1' height='1'/>".repeat(20));
    let parse = |max_elements: usize| {
        let options = usvg::Options { max_elements, ..Default::default() };
        Document::parse(drawing.as_bytes(), Limits::default(), options).map(|_| ())
    };
    assert!(parse(100).is_ok());
    assert!(matches!(parse(10), Err(Error::Parse(_))));
}
