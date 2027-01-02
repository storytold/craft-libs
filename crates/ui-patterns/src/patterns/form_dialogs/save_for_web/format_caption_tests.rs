//! Trials of the format name in an encoded pane's caption.
#![allow(clippy::expect_used, reason = "trials assert by panicking")]

use super::{HostedSaveForWeb, SaveForWebOptions, WebFormat, WebVariant};
use crate::dialog::{DialogHost, StackDialog};
use crate::testing::{Fixture, trial};
use craft_behavior::PixelSize;
use egui::Vec2;
use egui::load::SizedTexture;
use std::cell::RefCell;
use std::rc::Rc;

/// While the encode of a new format is awaited, the earlier encode's size is not captioned with the new format's name;
/// a change that keeps the format keeps its name.
#[trial]
fn an_encode_of_an_earlier_format_is_not_captioned_with_the_new_one() {
    let texture = SizedTexture::new(egui::TextureId::Managed(1), Vec2::new(200.0, 150.0));
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let running = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| running.borrow_mut().run(ui));
    fixture.room(Vec2::new(1400.0, 1000.0));
    let options = SaveForWebOptions { format: WebFormat::Gif, ..SaveForWebOptions::default() };
    host.borrow_mut().open(HostedSaveForWeb::new("sfw-test", PixelSize::new(200, 150), texture).options(options));
    fixture.settle();
    // Answers the last request with an encode of `bytes` bytes.
    let answer = |fixture: &mut Fixture, bytes: u64| {
        let wanted = host.borrow_mut().get_mut::<HostedSaveForWeb>().map(HostedSaveForWeb::wanted_variants).expect("the dialog is open");
        let revision = wanted.first().map(|want| want.request.revision).expect("an encode is asked for");
        let variant = WebVariant::new(0, revision, texture, bytes);
        host.borrow_mut().get_mut::<HostedSaveForWeb>().expect("the dialog is open").set_variant(variant);
        fixture.settle();
    };
    let set = |fixture: &mut Fixture, field: &str, value: serde_json::Value| {
        let mut dialogs = host.borrow_mut();
        let dialog = dialogs.get_mut::<HostedSaveForWeb>().expect("the dialog is open");
        dialog.set_json_field(fixture.ctx(), field, value).expect("a field of the dialog");
    };
    // The caption line that holds `size`.
    let line = |fixture: &Fixture, size: &str| fixture.texts().iter().map(|run| run.text.clone()).find(|text| text.contains(size));

    answer(&mut fixture, 969);
    let before = line(&fixture, "969").expect("the size of the first encode");
    assert!(before.contains("GIF"), "the format of the encode shown: {before:?}");

    set(&mut fixture, "ditherAmount", 40.into());
    fixture.settle();
    let same = line(&fixture, "969").expect("the earlier encode stays on screen");
    assert!(same.contains("GIF"), "the format did not change: {same:?}");

    set(&mut fixture, "format", "jpeg".into());
    fixture.settle();
    let waiting = line(&fixture, "969").expect("the earlier encode stays on screen");
    assert!(!waiting.contains("GIF") && !waiting.contains("JPG"), "no format name while the encode is awaited: {waiting:?}");

    answer(&mut fixture, 900);
    let after = line(&fixture, "900").expect("the size of the new encode");
    assert!(after.contains("JPG"), "the new format once its encode is shown: {after:?}");

    // Lossless WebP changes the formats of the alternatives only, so the first pane keeps its name.
    set(&mut fixture, "format", "webP".into());
    fixture.settle();
    answer(&mut fixture, 800);
    set(&mut fixture, "lossless", true.into());
    fixture.settle();
    let kept = line(&fixture, "800").expect("the earlier encode stays on screen");
    assert!(kept.contains("WEBP"), "this pane's format did not change: {kept:?}");
}
