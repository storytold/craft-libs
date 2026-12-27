//! Content streams long enough to be compressed in pieces while they are written (krilla patch 25).
#![cfg(all(feature = "write", feature = "read"))]
#![allow(clippy::unwrap_used, clippy::panic)]

use std::sync::Arc;

use backend::configure::{Archival, PdfVersion, ValidationError};
use backend::error::KrillaError;
use backend::geom::{Path, PathBuilder, Rect};
use backend::page::PageSettings;
use backend::paint::FillRule;
use craft_pdf::write::{self, Metadata, WriteError, Writer, backend};

/// More than the length at which krilla compresses what it has written of a content stream.
const LONG: usize = 17 << 20;

/// Curves in [`curves`], each written in more than 45 bytes.
const CURVES: usize = 10_000;

/// A path of many curves whose coordinates have long decimals.
fn curves() -> Path {
    let mut path = PathBuilder::new();
    path.move_to(1.5, 1.5);
    for i in 0..CURVES {
        let at = |n: usize| ((i * n) % 9973) as f32 / 70.0 + 0.01;
        path.cubic_to(at(3), at(5), at(7), at(11), at(13), at(17));
    }
    path.finish().unwrap()
}

/// A page that draws [`LONG`] bytes inside `clips` nested clips, then inside one more, then closes them all.
fn document(compress: bool, clips: usize, archival: Option<Archival>) -> Result<Vec<u8>, WriteError> {
    let settings = backend::SerializeSettings {
        compress_content_streams: compress,
        configuration: write::configuration(PdfVersion::Pdf14, archival)?,
        ..Default::default()
    };
    let mut writer = Writer::new(settings, Metadata::default());
    let mut page = writer.document_mut().start_page_with(PageSettings::from_wh(200.0, 200.0).unwrap());
    let mut surface = page.surface();
    let mut clip = PathBuilder::new();
    clip.push_rect(Rect::from_xywh(5.0, 5.0, 150.0, 150.0).unwrap());
    let clip = clip.finish().unwrap();
    let path = curves();
    for _ in 0..clips {
        surface.push_clip_path(&clip, &FillRule::NonZero);
    }
    for _ in 0..LONG.div_ceil(CURVES * 45) {
        surface.draw_path(&path);
    }
    surface.push_clip_path(&clip, &FillRule::EvenOdd);
    surface.draw_path(&clip);
    for _ in 0..=clips {
        surface.pop();
    }
    surface.draw_path(&clip);
    surface.finish();
    page.finish();
    writer.finish()
}

/// The operands and operators of the only page, unpacked.
fn with_tokens<T>(pdf: Vec<u8>, read: impl FnOnce(&[&[u8]]) -> T) -> T {
    let pdf = hayro_syntax::Pdf::new(Arc::new(pdf)).unwrap();
    let content = pdf.pages()[0].page_stream().unwrap();
    assert!(content.len() > LONG, "the content is long enough to be compressed in pieces");
    read(&content.split(u8::is_ascii_whitespace).filter(|t| !t.is_empty()).collect::<Vec<_>>())
}

#[test]
fn content_compressed_in_pieces_keeps_its_operators_when_a_piece_ends_inside_a_clip() {
    let (plain, packed) = (document(false, 1, None).unwrap(), document(true, 1, None).unwrap());
    assert!(packed.len() < plain.len());
    with_tokens(plain, |plain| {
        with_tokens(packed, |packed| {
            let differs = plain.iter().zip(packed).position(|(a, b)| a != b);
            assert_eq!((differs, packed.len()), (None, plain.len()), "position of the first token that differs, and the token count");
        });
    });
}

#[test]
fn clips_left_open_when_a_piece_ends_still_count_towards_the_nesting_limit() {
    // PDF/A-1 allows 28 levels. The curves, inside 27 clips, are at 28; the last clip's path is at 29.
    let Err(WriteError::Serialization(error)) = document(true, 27, Some(Archival::A1_B)) else { panic!("PDF/A-1 refuses the page") };
    let KrillaError::Validation(errors) = *error else { panic!("the page breaks a PDF/A rule") };
    assert!(errors.iter().any(|(error, _)| matches!(error, ValidationError::TooHighQNestingLevel)), "{errors:?}");
}
