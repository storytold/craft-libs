//! Trials of the pane captions: the encoded size, the settings summary, and the Original pane's name and size.
#![allow(clippy::expect_used, reason = "trials assert by panicking")]

use super::{ColorTable, Dither, HostedSaveForWeb, SaveForWebOptions, WebFormat, WebVariant};
use crate::dialog::{DialogHost, StackDialog};
use crate::testing::{Fixture, trial};
use craft_behavior::PixelSize;
use egui::Vec2;
use egui::load::SizedTexture;
use std::cell::RefCell;
use std::rc::Rc;

/// The test document of the measured reference: 200 x 150 px, 8-bit RGB.
const IMAGE: PixelSize = PixelSize::new(200, 150);

fn texture() -> SizedTexture {
    SizedTexture::new(egui::TextureId::Managed(1), Vec2::new(200.0, 150.0))
}

/// The texts on screen once the dialog over `sfw-test` with `options` has the Optimized pane's encode of `bytes` bytes
/// with `colors` palette colours.
fn shown(options: SaveForWebOptions, bytes: u64, colors: Option<u16>) -> Vec<String> {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let running = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| running.borrow_mut().run(ui));
    fixture.room(Vec2::new(1400.0, 1000.0));
    host.borrow_mut().open(HostedSaveForWeb::new("sfw-test", IMAGE, texture()).options(options));
    fixture.settle();
    let wanted = host.borrow_mut().get_mut::<HostedSaveForWeb>().map(HostedSaveForWeb::wanted_variants).expect("the dialog is open");
    let revision = wanted.first().map_or(1, |want| want.request.revision);
    shown_at(&host, &mut fixture, revision, bytes, colors)
}

/// The texts on screen once the open dialog has the Optimized pane's encode of `bytes` bytes, answered for `revision`.
fn shown_at(host: &Rc<RefCell<DialogHost>>, fixture: &mut Fixture, revision: u64, bytes: u64, colors: Option<u16>) -> Vec<String> {
    let mut variant = WebVariant::new(0, revision, texture(), bytes);
    if let Some(colors) = colors {
        variant = variant.colors(colors);
    }
    host.borrow_mut().get_mut::<HostedSaveForWeb>().expect("the dialog is open").set_variant(variant);
    fixture.settle();
    fixture.texts().iter().map(|run| run.text.clone()).collect()
}

/// The caption line that holds `part`.
fn line_with<'t>(texts: &'t [String], part: &str) -> Option<&'t str> {
    texts.iter().map(String::as_str).find(|text| text.contains(part))
}

/// GIF, Selective, 100 % diffusion dither: the measured reference settings.
fn gif() -> SaveForWebOptions {
    SaveForWebOptions {
        format: WebFormat::Gif,
        color_table: ColorTable::Selective,
        dither: Dither::Diffusion,
        dither_amount: 100,
        colors: 6,
        ..SaveForWebOptions::default()
    }
}

/// Below 1 K the size is written in bytes; from 1 K up in K with three decimals, beside the format.
#[trial]
fn the_encoded_size_is_in_bytes_below_one_k_and_in_k_with_three_decimals_above() {
    let small = shown(gif(), 969, Some(6));
    assert!(line_with(&small, "GIF").is_some_and(|line| line.contains("969 bytes")), "the size in bytes beside the format: {small:?}");

    // 2565 bytes are 2.5049 K.
    let large = shown(gif(), 2565, Some(6));
    assert!(line_with(&large, "GIF").is_some_and(|line| line.contains("2.505K")), "the size in K with three decimals: {large:?}");
}

/// An indexed format's summary names the dither amount, the palette method and the colour count.
#[trial]
fn a_gif_summary_names_the_dither_the_palette_and_the_colors() {
    let texts = shown(gif(), 969, Some(6));
    let line = line_with(&texts, "dither").expect("a summary with the dither");
    for part in ["100% dither", "Selective palette", "6 colors"] {
        assert!(line.contains(part), "{part:?} in the summary {line:?}");
    }
    assert!(!line.contains("lossy"), "no Lossy part when Lossy is 0: {line:?}");

    let mut thinner = gif();
    thinner.dither_amount = 88;
    let texts = shown(thinner, 969, Some(6));
    assert!(line_with(&texts, "88% dither").is_some(), "the summary follows the dither amount: {texts:?}");
}

/// A GIF with Lossy above 0 adds the Lossy amount after the colour count.
#[trial]
fn a_lossy_gif_summary_adds_the_lossy_amount() {
    let mut options = gif();
    options.lossy = 100;
    let texts = shown(options, 969, Some(6));
    assert!(line_with(&texts, "6 colors, 100 lossy").is_some(), "the Lossy amount after the colours: {texts:?}");
}

/// A JPEG's summary is its quality.
#[trial]
fn a_jpeg_summary_is_the_quality() {
    let options = SaveForWebOptions { format: WebFormat::Jpeg, quality: 60, ..SaveForWebOptions::default() };
    let texts = shown(options, 4000, None);
    let line = line_with(&texts, "60 quality").expect("the quality in the summary");
    assert!(!line.contains("palette") && !line.contains("dither"), "no palette words for JPEG: {line:?}");
}

/// The Original pane names the document in quotes and gives its uncompressed size: 200 x 150 x 3 bytes are 87.9 K.
#[trial]
fn the_original_pane_names_the_document_and_its_uncompressed_size() {
    let texts = shown(gif(), 969, Some(6));
    assert!(texts.iter().any(|text| text == "Original: \"sfw-test\""), "the name line: {texts:?}");
    assert!(texts.iter().any(|text| text == "87.9K"), "the uncompressed size: {texts:?}");
}

/// The sizes that would round to 1024.0 K are written in the shared file-size words, like every larger one.
#[trial]
fn a_size_just_under_one_megabyte_never_reads_1024_k() {
    let edge = shown(gif(), 1_048_575, Some(6));
    let megabyte = shown(gif(), 1_048_576, Some(6));
    let line = line_with(&edge, "GIF").expect("the size line");
    assert!(!line.contains("024"), "no 1024 K just under a megabyte: {line:?}");
    assert_eq!(Some(line), line_with(&megabyte, "GIF"), "the last bytes below a megabyte read as the megabyte does");
}

/// A lossy GIF whose encode came without a colour count still names its Lossy amount.
#[trial]
fn a_lossy_gif_without_a_color_count_still_names_the_lossy_amount() {
    let mut options = gif();
    options.lossy = 100;
    let texts = shown(options, 969, None);
    let line = line_with(&texts, "100 lossy").expect("the Lossy amount in the summary");
    assert!(!line.contains("colors"), "no colour count when the encode gave none: {line:?}");
}

/// While the encode of changed settings is awaited, the pane keeps the earlier encode's size without a summary of the
/// new settings; the summary returns with the new encode.
#[trial]
fn an_encode_of_earlier_settings_shows_no_settings_summary() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let running = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| running.borrow_mut().run(ui));
    fixture.room(Vec2::new(1400.0, 1000.0));
    host.borrow_mut().open(HostedSaveForWeb::new("sfw-test", IMAGE, texture()).options(gif()));
    fixture.settle();
    let wanted = |host: &Rc<RefCell<DialogHost>>| {
        let wanted = host.borrow_mut().get_mut::<HostedSaveForWeb>().map(HostedSaveForWeb::wanted_variants).expect("the dialog is open");
        wanted.first().map(|want| want.request.revision)
    };
    let first = wanted(&host).expect("the dialog asks for its first encode");
    let before = shown_at(&host, &mut fixture, first, 969, Some(6));
    assert!(line_with(&before, "100% dither").is_some(), "the summary of the settings encoded: {before:?}");

    host.borrow_mut()
        .get_mut::<HostedSaveForWeb>()
        .expect("the dialog is open")
        .set_json_field(fixture.ctx(), "ditherAmount", 88.into())
        .expect("the dither amount is a field");
    fixture.settle();
    let waiting: Vec<String> = fixture.texts().iter().map(|run| run.text.clone()).collect();
    assert!(line_with(&waiting, "GIF").is_some_and(|line| line.contains("969 bytes")), "the size of the encode shown: {waiting:?}");
    assert!(line_with(&waiting, "% dither").is_none(), "no summary of settings not encoded yet: {waiting:?}");

    let second = wanted(&host).expect("the changed settings ask for an encode");
    let after = shown_at(&host, &mut fixture, second, 900, Some(6));
    assert!(line_with(&after, "88% dither").is_some(), "the summary once the encode is of the settings: {after:?}");
}
