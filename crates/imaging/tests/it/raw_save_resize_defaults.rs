//! RAW Develop's Save Options: the sizes Resize to Fit starts with, and the size the window shows for the first photo
//! saved.
//!
//! Each trial takes seconds in a debug build: it runs the whole RAW Develop workspace with the Save Options window
//! over it, and every pass lays both out.

use std::sync::Arc;

use craft_host::{AppInfo, Host, InlineJobs};
use craft_imaging::save_images::{NameInput, SaveFit, SaveFormat, SaveImagesOptions};
use craft_imaging::ui::raw_develop::{RawDevelopEvent, RawFilmItem};
use craft_ui::runtime::access::Role;
use craft_ui::testing::trial;
use egui::Vec2;
use serde_json::json;

use super::raw_develop_sync::{Harness, NAMES, open_with, settings};

/// A host whose numbers read as the region `en-US` writes them, so the size line ("0.7MP") does not depend on the
/// machine's own region. Its jobs run inline, so the preview behind the window lands in the same pass on every run.
fn host() -> Arc<Host> {
    let (i18n, problems) = craft_i18n::I18n::from_owned(std::iter::empty(), &[]);
    assert!(problems.is_empty(), "{problems:?}");
    i18n.set_format(craft_i18n::Format::from_tag("en-US"));
    Arc::new(Host::builder(AppInfo { id: "trial", name: "Trial", version: "0" }).i18n(Arc::new(i18n)).jobs(Arc::new(InlineJobs)).build())
}

/// The Save Options window over four raws, the first shown: each tile has the size of `pixels` the app knows, and
/// the room is tall enough to show all of the window.
fn window(pixels: [Option<[u32; 2]>; 4]) -> Harness {
    let mut items = NAMES.map(|name| RawFilmItem::new(name).settings(settings(0.0, 0.0)));
    for (item, pixels) in items.iter_mut().zip(pixels) {
        item.meta.pixels = pixels;
    }
    let open = open_with(settings(0.0, 0.0), items).save_images(vec![SaveFormat::Jpeg], NAMES.map(NameInput::new).to_vec());
    let mut harness = Harness::new(open);
    harness.fixture.host(host()).room(Vec2::new(1400.0, 3000.0));
    harness.set("saveImages", json!(true)).expect("Save Images opens its window");
    harness.fixture.idle(6);
    harness
}

/// Shows the raw at `index` of the filmstrip, as the app does for a pick.
fn show(harness: &mut Harness, index: usize) {
    harness.with(|hosted| hosted.workspace_mut().show_item(index, settings(0.0, 0.0), settings(0.0, 0.0), None));
    harness.fixture.idle(4);
}

/// The size line of the window, if it shows one.
fn shown_size(harness: &Harness) -> Option<String> {
    let tree = harness.fixture.tree();
    harness
        .fixture
        .by_role(Role::LABEL)
        .into_iter()
        .filter_map(|label| tree.name_of(label.node).map(str::to_owned))
        .find(|name| name.ends_with("MP)"))
}

/// The size line of a picture of `width` by `height` pixels, in the form the issue measured: megapixels to one decimal.
fn size_line((width, height): (u32, u32)) -> String {
    format!("{width} x {height} ({:.1}MP)", f64::from(width) * f64::from(height) / 1.0e6)
}

#[trial]
fn first_use_fits_a_small_photo_into_1000_by_1000_and_shows_the_size_it_gets() {
    let mut harness = window([Some([600, 400]), Some([400, 600]), None, None]);
    assert_eq!(shown_size(&harness), None, "Resize to Fit starts off, and no size shows while it is");

    harness.click(Role::CHECK_BOX, "Resize to Fit");
    assert_eq!(shown_size(&harness).as_deref(), Some("1000 x 667 (0.7MP)"), "the measured case: a 600 by 400 photo is enlarged into the box");

    // The box is as high as it is wide: the same photo turned gets the same size turned.
    show(&mut harness, 1);
    assert_eq!(shown_size(&harness).as_deref(), Some("667 x 1000 (0.7MP)"));
}

#[trial]
fn the_size_shown_is_the_size_the_first_photo_saved_is_written_at() {
    // Four shapes, so a fit gives each another size, and none has the shape of the harness's own picture.
    let pixels = [[600, 400], [400, 600], [2500, 1500], [1200, 900]];
    let mut harness = window(pixels.map(Some));
    show(&mut harness, 2);
    harness.select(&[0, 1, 3]);

    // Each fit in turn: the options the window holds, the size it shows for them and the size its reply gives.
    let mut lines = Vec::new();
    for fit in SaveFit::ALL {
        let sizes = json!({"resize": true, "fit": fit, "width": 900, "height": 500, "side": 700, "megapixels": 0.5, "percent": 50.0});
        harness.set("saveOptions", sizes).expect("the window takes the sizes");
        let reply = harness.fields()["saveImages"].clone();
        let held: SaveImagesOptions = serde_json::from_value(reply["options"].clone()).expect("the window's options");
        lines.push((held, shown_size(&harness), reply["fittedSize"].clone()));
    }
    harness.events();
    harness.set("saveImagesSave", json!(true)).expect("Save saves");
    let events = harness.events();
    let mut saves = events.iter().filter_map(|event| match event {
        RawDevelopEvent::SaveImages { raws, options, .. } => Some((raws, options)),
        _ => None,
    });
    let (Some((raws, options)), None) = (saves.next(), saves.next()) else { panic!("one save of the selection") };
    assert_eq!(lines.last().map(|(held, ..)| held), Some(&**options), "the save gets the options the window held");

    // What the app's writer does with the first raw of the save: it fits the developed picture with the options.
    let [width, height] = pixels[raws[0]];
    for (held, shown, reply) in lines {
        let written = held.fitted(width, height);
        assert_eq!(shown, Some(size_line(written)), "{:?}", held.fit);
        assert_eq!(reply, json!([written.0, written.1]), "{:?}: the automation reply gives the same size", held.fit);
    }
}

#[trial]
fn a_photo_whose_size_the_app_did_not_give_shows_no_size() {
    let mut harness = window([None, Some([600, 400]), Some([600, 400]), Some([600, 400])]);
    harness.set("saveOptions", json!({"resize": true})).expect("the window takes the option");
    show(&mut harness, 1);
    assert!(shown_size(&harness).is_some(), "a raw whose size the app gave shows its size");

    show(&mut harness, 0);
    harness.select(&[1, 2, 3]);
    assert_eq!(shown_size(&harness), None, "neither the size of another raw nor the one the workspace opened with stands in");
    assert_eq!(harness.fields()["saveImages"]["fittedSize"], json!(null), "and the automation reply gives none");
}
