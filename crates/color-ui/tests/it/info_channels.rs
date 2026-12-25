//! The Info panel's first colour readout in the document's own channels, its caption, and its names without a document.

use craft_color_ui::ui::{InfoChannels, InfoColor, InfoPanel, InfoReadings};
use craft_ui::runtime::env::Label;
use craft_ui::testing::{Fixture, trial};
use egui::{Rect, vec2};

/// A red the app has sampled, in 8-bit sRGB and CMYK percent.
const RED: InfoColor = InfoColor::from_parts([220, 30, 30], [5, 97, 93, 1]);

/// The Info panel over `readings`, settled.
fn painted(readings: InfoReadings<'static>) -> Fixture {
    let mut fixture = Fixture::new(move |ui| {
        let _ = InfoPanel::new("Info", &readings).show(ui);
    });
    fixture.room(vec2(320.0, 600.0)).settle();
    fixture
}

/// The painted runs whose text is `text`, without a colon, top to bottom.
fn runs(fixture: &Fixture, text: &str) -> Vec<Rect> {
    let mut rects: Vec<_> = fixture.texts().iter().filter(|run| run.text.trim_end_matches(':') == text).map(|run| run.rect).collect();
    rects.sort_by(|a, b| a.top().total_cmp(&b.top()));
    rects
}

/// The first painted run whose text is `text`, without a colon.
fn run(fixture: &Fixture, text: &str) -> Rect {
    *runs(fixture, text).first().unwrap_or_else(|| panic!("no run \"{text}\""))
}

/// The app's channels and values take R, G and B's place in the first half, each value beside its name and readable
/// as its field's value; the CMYK half stays.
#[trial]
fn the_info_panels_first_readout_shows_the_channels_the_app_gives() {
    let cases: [(&[&str], &[&str]); 4] = [
        (&["L", "a", "b"], &["48", "69", "52"]),
        (&["K"], &["55%"]),
        (&["R", "G", "B"], &["28270", "3855", "3856"]),
        (&["R", "G", "B"], &["0.716", "0.013", "0.014"]),
    ];
    for (names, values) in cases {
        let channels = InfoChannels::new(names.iter().copied()).values(values.iter().copied());
        let fixture = painted(InfoReadings::new().color(Some(RED)).channels(Some(channels)).document(Some([640, 480])));
        let c = run(&fixture, "C");
        assert!(runs(&fixture, "220").is_empty(), "{names:?}: the 8-bit red gives way to the app's values");
        for (name, value) in names.iter().zip(values) {
            let (name_at, value_at) = (run(&fixture, name), run(&fixture, value));
            assert!(value_at.left() > name_at.right() && (value_at.center().y - name_at.center().y).abs() < 2.0, "{value} sits beside {name}");
            assert!(value_at.right() < c.left(), "{value} is in the first half, left of C");
            let field = fixture.by_label(name).unwrap_or_else(|| panic!("{name} is in the tree"));
            assert_eq!(fixture.tree().value_of(field.node), Some(*value), "{name}'s field reads {value}");
        }
        assert!(!runs(&fixture, "97%").is_empty(), "{names:?}: the CMYK half stays");
    }
    let lone = painted(InfoReadings::new().color(Some(RED)).channels(Some(InfoChannels::new(["K"]))).document(Some([640, 480])));
    assert!(runs(&lone, "G").is_empty() && runs(&lone, "B").is_empty(), "a lone K leaves no G or B");
    let k = run(&lone, "K");
    let dash =
        lone.texts().iter().any(|run| run.text == "\u{2013}" && run.rect.left() > k.right() && (run.rect.center().y - k.center().y).abs() < 2.0);
    assert!(dash, "a channel without a value shows a dash");
    let plain = painted(InfoReadings::new().color(Some(RED)).document(Some([640, 480])));
    assert!(!runs(&plain, "220").is_empty() && !runs(&plain, "R").is_empty(), "without channels R, G and B come back");
}

/// The caption shows under each half of the colour block, readable in the tree, and not under the other blocks.
#[trial]
fn the_info_panel_shows_its_caption_under_both_colour_halves() {
    let fixture = painted(InfoReadings::new().color(Some(RED)).caption(Some(Label::from("8-bit"))).document(Some([640, 480])));
    let captions = runs(&fixture, "8-bit");
    assert_eq!(captions.len(), 2, "one caption per colour half: {captions:?}");
    let (b, c, k, x) = (run(&fixture, "B"), run(&fixture, "C"), run(&fixture, "K"), run(&fixture, "X"));
    let (under_rgb, under_cmyk) = if captions[0].left() < captions[1].left() { (captions[0], captions[1]) } else { (captions[1], captions[0]) };
    assert!(under_rgb.top() >= b.bottom() && under_rgb.right() < c.left(), "a caption sits under B, in the RGB half: {under_rgb:?}");
    let in_cmyk = under_cmyk.left() > under_rgb.right() && under_cmyk.right() > c.left() && under_cmyk.left() < c.right();
    assert!(under_cmyk.top() >= k.bottom() && in_cmyk, "a caption sits under K, in the CMYK half: {under_cmyk:?}");
    assert!(captions.iter().all(|caption| caption.bottom() <= x.top()), "both captions sit above the position block");
    assert!(fixture.by_label("8-bit").is_some(), "the caption is readable text");
    let plain = painted(InfoReadings::new().color(Some(RED)).document(Some([640, 480])));
    assert!(runs(&plain, "8-bit").is_empty(), "without a caption none shows");
}

/// Asked for, the no-document state shows the colour block's names and caption with no values in place of the notice;
/// by default it keeps the notice.
#[trial]
fn the_info_panel_without_a_document_can_show_its_colour_names_without_values() {
    let caption = Some(Label::from("8-bit"));
    let fixture = painted(InfoReadings::new().caption(caption.clone()).names_without_document(true));
    for name in ["R", "G", "B", "C", "M", "Y", "K"] {
        assert!(!runs(&fixture, name).is_empty(), "{name} shows");
        assert!(fixture.by_label(name).is_some(), "{name} is in the tree");
    }
    assert_eq!(runs(&fixture, "8-bit").len(), 2, "the caption shows under both halves");
    assert!(fixture.by_label("No document").is_none(), "the names take the notice's place");
    let valued = fixture.texts().iter().any(|run| run.text == "\u{2013}" || (run.text != "8-bit" && run.text.chars().any(|c| c.is_ascii_digit())));
    assert!(!valued, "no values, not even dashes");
    let notice = painted(InfoReadings::new().caption(caption));
    assert!(notice.by_label("No document").is_some(), "by default the notice shows");
    assert!(runs(&notice, "R").is_empty() && runs(&notice, "8-bit").is_empty(), "by default no names or caption");
}
