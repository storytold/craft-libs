//! Save for Web's 4-Up view: which settings the two lower panes are asked to encode (storytold/photocraft#26510).

use craft_behavior::PixelSize;
use craft_ui::dialog::DialogHost;
use craft_ui::patterns::form_dialogs::{Dither, HostedSaveForWeb, SaveForWebOptions, WebFormat};
use craft_ui::testing::{Fixture, trial};
use egui::Vec2;
use egui::load::SizedTexture;
use std::cell::RefCell;
use std::rc::Rc;

const IMAGE: PixelSize = PixelSize::new(200, 100);

/// The settings the 4-Up panes 0 (current), 1 (bottom left) and 2 (bottom right) are asked to encode, after opening
/// the dialog with `options` and switching to 4-Up.
fn four_up_panes(options: SaveForWebOptions) -> [SaveForWebOptions; 3] {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(Vec2::new(1400.0, 1000.0));
    let texture = SizedTexture::new(egui::TextureId::Managed(1), Vec2::new(200.0, 100.0));
    host.borrow_mut().open(HostedSaveForWeb::new("poster.psd", IMAGE, texture).options(options));
    fixture.settle();
    let four_up = fixture.by_label("4-Up").expect("the 4-Up view");
    fixture.click(&four_up).idle(4);
    let wanted = host.borrow_mut().get_mut::<HostedSaveForWeb>().map(HostedSaveForWeb::wanted_variants).expect("the dialog is open");
    let pane = |index: usize| wanted.iter().find(|variant| variant.index == index).expect("the 4-Up pane is asked for").request.options.clone();
    [pane(0), pane(1), pane(2)]
}

fn with(format: WebFormat, dither: Dither) -> SaveForWebOptions {
    let mut options = SaveForWebOptions::default();
    options.format = format;
    options.colors = 128;
    options.dither = dither;
    options.dither_amount = 88;
    options
}

/// A dithered GIF (the reference application's GIF 128 Dithered): the bottom left pane encodes the current settings,
/// the bottom right pane the same settings without dither.
#[trial]
fn four_up_dithered_gif_shows_the_current_settings_and_no_dither() {
    let [current, left, right] = four_up_panes(with(WebFormat::Gif, Dither::Diffusion));
    assert_eq!(left, current, "the bottom left pane encodes the current settings");
    assert!(current.dither_amount > 0, "the current settings dither");
    assert_eq!(right.dither_amount, 0, "the bottom right pane has no dither");
    let mut right_with_dither = right;
    right_with_dither.dither_amount = current.dither_amount;
    assert_eq!(right_with_dither, current, "the bottom right pane changes nothing but the dither amount");

    let [current, left, right] = four_up_panes(with(WebFormat::Gif, Dither::Noise));
    assert_eq!(left, current, "every dither algorithm but None gets the dither panes");
    assert_eq!(right.dither_amount, 0);
}

/// The cases the reference application was not measured in keep fewer colours or a lower quality.
#[trial]
fn four_up_keeps_the_cheaper_variants_for_the_unmeasured_cases() {
    // A dither algorithm at 0 % does not dither: its panes must differ from the current settings, not repeat them.
    let mut gif_at_zero = with(WebFormat::Gif, Dither::Diffusion);
    gif_at_zero.dither_amount = 0;
    for options in [with(WebFormat::Gif, Dither::None), gif_at_zero, with(WebFormat::Png8, Dither::Diffusion)] {
        let [current, left, right] = four_up_panes(options);
        assert!(left.colors < current.colors && right.colors < left.colors, "{:?} {:?}: fewer colours", current.format, current.dither);
        assert_eq!(right.dither_amount, current.dither_amount, "{:?} {:?}: the dither stays", current.format, current.dither);
    }

    let [current, left, right] = four_up_panes(with(WebFormat::Jpeg, Dither::Diffusion));
    assert!(left.quality < current.quality && right.quality < left.quality, "JPEG: a lower quality");

    let [current, left, right] = four_up_panes(with(WebFormat::Png24, Dither::Diffusion));
    assert_eq!(current.format, WebFormat::Png24);
    assert_eq!((left.format, right.format), (WebFormat::Png8, WebFormat::Gif), "PNG-24: the indexed formats");
}
