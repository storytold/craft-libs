//! Save for Web's readout of the encoded pixel under the pointer (storytold/photocraft#26513).

use craft_behavior::PixelSize;
use craft_ui::dialog::DialogHost;
use craft_ui::patterns::form_dialogs::{HostedSaveForWeb, WebPixels, WebVariant};
use craft_ui::testing::{Fixture, Target, pointer, trial};
use egui::load::SizedTexture;
use egui::{Pos2, Vec2, vec2};
use std::cell::RefCell;
use std::rc::Rc;

const IMAGE: PixelSize = PixelSize::new(200, 100);

/// The encoded pixels: a 2 by 1 proxy of the 200 by 100 picture, an opaque olive left half (colour table entry 2) and
/// a half-transparent blue right half (entry 5).
const OLIVE: [u8; 4] = [100, 95, 15, 255];
const BLUE: [u8; 4] = [0, 0, 255, 128];

fn pixels(indexed: bool) -> WebPixels {
    let rgba: Vec<u8> = [OLIVE, BLUE].concat();
    let pixels = WebPixels::new(2, 1, rgba);
    if indexed { pixels.indices(vec![2u8, 5]) } else { pixels }
}

/// A host running Save for Web in 2-Up, its Optimized pane answered with `pixels`.
fn open(pixels: WebPixels) -> Fixture {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(Vec2::new(1400.0, 1000.0));
    let texture = SizedTexture::new(egui::TextureId::Managed(1), Vec2::new(200.0, 100.0));
    host.borrow_mut().open(HostedSaveForWeb::new("poster.psd", IMAGE, texture));
    fixture.settle();
    {
        let mut host = host.borrow_mut();
        let web = host.get_mut::<HostedSaveForWeb>().expect("the dialog is open");
        for variant in web.wanted_variants() {
            web.set_variant(WebVariant::new(variant.index, variant.request.revision, texture, 1000).pixels(pixels.clone()));
        }
    }
    fixture.settle();
    fixture
}

fn pane(fixture: &Fixture, prefix: &str) -> Target {
    let tree = fixture.tree();
    tree.keys()
        .into_iter()
        .find(|key| tree.name_of(*key).is_some_and(|name| name.starts_with(prefix)))
        .and_then(|key| fixture.target(key))
        .expect("the pane")
}

/// The readout's text, from the accessible tree.
fn readout(fixture: &Fixture) -> String {
    let tree = fixture.tree();
    tree.keys()
        .into_iter()
        .filter_map(|key| tree.name_of(key))
        .find(|name| name.starts_with("R: "))
        .map(|name| name.to_string())
        .expect("the pixel readout")
}

fn hover(fixture: &mut Fixture, at: Pos2) -> String {
    fixture.frame(vec![pointer::moved(at)]).settle();
    readout(fixture)
}

/// No value while the pointer is off the encoded picture: every field reads `--`, no number shows.
fn empty(text: &str) -> bool {
    ["R:", "G:", "B:", "Alpha:", "Hex:", "Index:"].iter().all(|label| text.contains(&format!("{label} --")))
        && !text.chars().any(|c| c.is_ascii_digit())
}

/// The readout shows the encoded pixel under the pointer, from the pane's own pixels (a proxy smaller than the picture
/// included), and `--` off the picture, over Original and once the pointer leaves.
#[trial]
fn pixel_readout_follows_the_encoded_pixel_under_the_pointer() {
    let mut fixture = open(pixels(true));
    assert!(empty(&readout(&fixture)), "before any hover: {}", readout(&fixture));

    let optimized = pane(&fixture, "Optimized: ").rect.center();
    let left = hover(&mut fixture, optimized - vec2(10.0, 0.0));
    for part in ["R: 100", "G: 95", "B: 15", "Alpha: 255", "Hex: 645F0F", "Index: 2"] {
        assert!(left.contains(part), "the olive half shows {part}: {left}");
    }
    let right = hover(&mut fixture, optimized + vec2(10.0, 0.0));
    for part in ["R: 0", "B: 255", "Alpha: 128", "Hex: 0000FF", "Index: 5"] {
        assert!(right.contains(part), "the blue half shows {part}: {right}");
    }

    let original = pane(&fixture, "Original: ").rect.center();
    let over_original = hover(&mut fixture, original);
    assert!(empty(&over_original), "over Original: {over_original}");

    hover(&mut fixture, optimized);
    fixture.frame(vec![pointer::gone()]).settle();
    let gone = readout(&fixture);
    assert!(empty(&gone), "after the pointer left: {gone}");
}

/// A format without a colour table (the app gives no entries) fills the colour and leaves Index at `--`.
#[trial]
fn pixel_readout_without_a_colour_table_has_no_index() {
    let mut fixture = open(pixels(false));
    let optimized = pane(&fixture, "Optimized: ").rect.center();
    let left = hover(&mut fixture, optimized - vec2(10.0, 0.0));
    assert!(left.contains("Hex: 645F0F"), "the colour shows: {left}");
    assert!(left.contains("Index: --"), "no colour table entry: {left}");
}
