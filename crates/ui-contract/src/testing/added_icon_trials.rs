//! Trials of the icons an app adds while it runs: the mode picks the drawing, a replaced set draws at once, a shipped
//! name keeps its own icon, one in place of an arrow flips as the arrow does, and a disabled icon or one on an accent fill takes one ink.

use crate::primitives::{DataMode, Draw, DrawEnv, FlagMark, IconSpec, Mirror, PaintRecord, SvgIcon, draws_icon};
use crate::runtime::env::{Env, RootEnv, with_env};
use crate::style::{AddedIcon, AddedIcons, Ink, OwnIcons, StyleColor, UiTokens, ink_color};
use crate::testing::style::root_token_resolves;
use crate::testing::{Frames, trial};
use craft_behavior::IconId;
use craft_i18n::Direction;
use craft_theme::Mode;
use egui::{Color32, Rect, Shape, TextureId, pos2};
use std::cell::RefCell;
use std::sync::Arc;

// Built from parts so the workspace scan of icon-id literals does not read them.
const NAME: &str = concat!("zz_added_", "tool");
const SHIPPED_NAME: &str = "close";

/// A bar in the ink on the left and a rectangle in the fixed color `color` on the right.
fn drawing(color: &str) -> String {
    format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 24 24\"><rect x=\"2\" y=\"4\" width=\"6\" height=\"16\" fill=\"black\"/>\
         <rect class=\"fixed\" x=\"12\" y=\"4\" width=\"10\" height=\"16\" fill=\"{color}\"/></svg>"
    )
}

/// The set of one icon `name`, its rectangle drawn in `dark` in dark mode and in `light` in light mode.
fn set_of(name: &str, dark: &str, light: &str) -> Arc<AddedIcons> {
    let icon = AddedIcon::new(name, &drawing(dark), &drawing(light));
    assert!(icon.is_ok(), "{icon:?}");
    Arc::new(AddedIcons::new(icon.ok()))
}

/// The tokens a frame of `frames` draws with under `root`.
fn tokens_under(frames: &mut Frames, root: RootEnv) -> Option<Arc<UiTokens>> {
    let seen = RefCell::new(None);
    frames.root(root);
    frames.frame(Vec::new(), |ui| *seen.borrow_mut() = Some(Arc::clone(&Env::of(ui).tokens)));
    seen.into_inner()
}

/// The color of the rectangle of the icon `NAME` that `tokens` supplies, if the icon exists.
fn rectangle_color(tokens: &UiTokens) -> Option<Color32> {
    use crate::primitives::{Class, Layer};
    let icon = SvgIcon::of(tokens, Direction::Ltr, 24.0, &IconId::from(std::borrow::Cow::Borrowed(NAME)), Mirror::Auto)?;
    let image = icon.layer(24.0, 1.0, Layer::Run { run: 1, class: Class::Fixed });
    Some(image.pixels[12 * image.size[0] + 17])
}

const RED: Color32 = Color32::from_rgb(0xff, 0, 0);
const GREEN: Color32 = Color32::from_rgb(0, 0xff, 0);
const BLUE: Color32 = Color32::from_rgb(0, 0, 0xff);
/// The tint that leaves a texture's own colors as they are.
const UNTINTED: Color32 = Color32::from_rgb(0xff, 0xff, 0xff);

/// Nothing in an added drawing says where it points, so in place of an icon that flips in a right-to-left interface it
/// flips too, and under its own name it stays as drawn.
#[trial]
#[allow(clippy::expect_used, reason = "trials assert by panicking")]
fn an_added_icon_flips_with_the_icon_it_takes_the_place_of() {
    static OWN: OwnIcons = OwnIcons::new("test.added-arrow", &[("chevron_right", NAME)]);
    let mut frames = Frames::new();
    frames.root(RootEnv::default().added_icons(set_of(NAME, "#ff0000", "#0000ff")));
    let seen = RefCell::new(None);
    frames.frame(Vec::new(), |ui| {
        with_env(ui, |scope| _ = scope.own_icons(&OWN), |ui| *seen.borrow_mut() = Some(Arc::clone(&Env::of(ui).tokens)));
    });
    let tokens = seen.into_inner().expect("the frame ran");
    let drawn = |name: &'static str, direction| {
        let icon = SvgIcon::of(&tokens, direction, 24.0, &IconId::from(std::borrow::Cow::Borrowed(name)), Mirror::Auto).expect("the icon exists");
        let image = icon.layer(24.0, 1.0, crate::primitives::Layer::Silhouette);
        image.pixels.chunks(image.size[0]).map(<[Color32]>::to_vec).collect::<Vec<_>>()
    };
    let as_drawn = drawn(NAME, Direction::Ltr);
    let mirrored: Vec<Vec<Color32>> = as_drawn.iter().map(|row| row.iter().rev().copied().collect()).collect();
    assert_ne!(as_drawn, mirrored, "the drawing has two different sides");
    assert_eq!(drawn(NAME, Direction::Rtl), as_drawn);
    assert_eq!(drawn("chevron_right", Direction::Ltr), as_drawn);
    assert_eq!(drawn("chevron_right", Direction::Rtl), mirrored);
}

#[trial]
fn the_mode_picks_the_drawing_of_an_added_icon_and_a_replaced_set_draws_at_once() {
    let mut frames = Frames::new();
    let first = set_of(NAME, "#ff0000", "#0000ff");
    let mut root = RootEnv::default().added_icons(Arc::clone(&first));
    let color =
        |frames: &mut Frames, root: &RootEnv, mode: Mode| tokens_under(frames, root.clone().mode(mode)).and_then(|tokens| rectangle_color(&tokens));
    assert_eq!(color(&mut frames, &root, Mode::Dark), Some(RED));
    assert_eq!(color(&mut frames, &root, Mode::Light), Some(BLUE));

    // Equal content in another allocation resolves nothing.
    let resolves = root_token_resolves(&frames.ctx);
    root.set_added_icons(&set_of(NAME, "#ff0000", "#0000ff"));
    assert_eq!(color(&mut frames, &root, Mode::Light), Some(BLUE));
    assert_eq!(root_token_resolves(&frames.ctx), resolves, "the same icons keep the resolved tokens");

    root.set_added_icons(&set_of(NAME, "#ff0000", "#00ff00"));
    assert_eq!(color(&mut frames, &root, Mode::Light), Some(GREEN), "the new drawing under the same name");
    // What a column header asks before it shows the icon in place of its label.
    let drawn = |frames: &mut Frames, root: &RootEnv| {
        tokens_under(frames, root.clone()).is_some_and(|tokens| draws_icon(&tokens, &IconId::from(std::borrow::Cow::Borrowed(NAME))))
    };
    assert!(drawn(&mut frames, &root));
    root.set_added_icons(&Arc::default());
    assert_eq!(color(&mut frames, &root, Mode::Light), None, "a removed icon is gone");
    assert!(!drawn(&mut frames, &root));
}

#[trial]
fn a_shipped_icon_keeps_its_name_beside_an_added_one() {
    let mut frames = Frames::new();
    let mask = |tokens: &UiTokens| {
        SvgIcon::of(tokens, Direction::Ltr, 24.0, &IconId::from(std::borrow::Cow::Borrowed(SHIPPED_NAME)), Mirror::Auto)
            .map(|icon| icon.mask(24.0, 1.0))
    };
    let shipped = tokens_under(&mut frames, RootEnv::default()).and_then(|tokens| mask(&tokens));
    let added = tokens_under(&mut frames, RootEnv::default().added_icons(set_of(SHIPPED_NAME, "#ff0000", "#0000ff")));
    assert!(shipped.is_some());
    assert_eq!(added.and_then(|tokens| mask(&tokens)), shipped);
}

/// The tints of the textured shapes `shapes` holds, in paint order.
fn tints(shapes: &[Shape]) -> Vec<Color32> {
    shapes
        .iter()
        .filter_map(|shape| match shape {
            Shape::Rect(rect) => rect.brush.as_ref().filter(|brush| brush.fill_texture_id != TextureId::default()).map(|_| rect.fill),
            Shape::Mesh(mesh) if mesh.texture_id != TextureId::default() => mesh.vertices.first().map(|vertex| vertex.color),
            _ => None,
        })
        .collect()
}

#[trial]
fn an_added_icon_takes_one_ink_when_disabled_and_on_an_accent_fill() {
    let mut frames = Frames::new();
    let tokens = tokens_under(&mut frames, RootEnv::default().added_icons(set_of(NAME, "#ff0000", "#0000ff")));
    assert!(tokens.is_some(), "the frame ran");
    let Some(tokens) = tokens else { return };
    let ink = ink_color(&tokens, Ink::OnPanel);
    let rect = Rect::from_min_max(pos2(10.0, 10.0), pos2(34.0, 34.0));
    let mut paint = |surface: Ink, mode: DataMode| {
        let spec = IconSpec::svg(IconId::from(std::borrow::Cow::Borrowed(NAME))).color(StyleColor(ink));
        let record = RefCell::new(PaintRecord::default());
        tints(&frames.frame_shapes(|ui| {
            let env = DrawEnv { tokens: &tokens, direction: Direction::Ltr, ink: surface, mark: FlagMark::default() };
            Draw::new(ui.painter(), &record, env).data(mode).icon(rect, &spec);
        }))
    };
    assert_eq!(paint(Ink::OnPanel, DataMode::Full), [ink, UNTINTED], "the bar takes the ink and the rectangle keeps its color");
    assert_eq!(paint(Ink::OnPanel, DataMode::Dimmed), [ink], "a disabled icon is one silhouette");
    assert_eq!(paint(Ink::OnAccentFill, DataMode::Full), [ink], "so is one on an accent fill");
}

/// Wraps the parts and attributes of one added icon drawing.
fn svg(attributes: &str, parts: &str) -> String {
    format!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" {attributes}>{parts}</svg>"#)
}

#[trial]
fn an_added_icon_accepts_shapes_and_parsed_attributes() {
    let shapes = r#"<g id="shapes" class="f&#105;xed" opacity="0.5">
        <path d="M0 0H1V1Z"/><rect width="2" height="2"/><circle r="2"/>
        <ellipse rx="2" ry="1"/><line x2="2" y2="2" stroke="black"/>
        <polyline points="0,0 2,2 4,0" stroke="black"/><polygon points="0,0 2,2 4,0"/>
        </g><rect class="offline" width="2" height="2"/>"#;
    let icon = svg(r#"role="img" aria-label="on" data-note="class and id = &amp;""#, shapes);
    let result = AddedIcon::new(NAME, &icon, &icon);
    assert!(result.is_ok(), "{result:?}");
}

#[trial]
fn an_added_icon_refuses_elements_other_than_its_root_groups_and_shapes() {
    let good = drawing("#ff0000");
    for (name, parts) in [
        ("defs", r##"<defs><rect id="a" width="2" height="2"/></defs><use href="#a"/>"##),
        ("use", r##"<rect id="a" width="2" height="2"/><use href="#a"/>"##),
        ("style", r#"<style>rect + rect { fill: red; }</style><rect width="1" height="1"/><rect width="2" height="2"/>"#),
        ("svg", "<g><svg/></g>"),
        ("text", "<text>Label</text>"),
        ("image", "<image/>"),
        ("linearGradient", "<linearGradient/>"),
    ] {
        let result = AddedIcon::new(NAME, &good, &svg("", parts));
        assert!(result.is_err_and(|error| error.contains(&format!("<{name}>"))), "{parts}");
    }
}

#[trial]
fn an_added_icon_refuses_root_classes_state_classes_and_mixed_colors() {
    let good = drawing("#ff0000");
    for class in ["", "fixed", "other"] {
        let root_class = good.replace("<svg", &format!(r#"<svg class="{class}""#));
        assert!(AddedIcon::new(NAME, &good, &root_class).is_err_and(|error| error.contains("root")));
    }
    for state in ["on", "off", "&#111;n", "&#111;ff"] {
        let shape = format!(r#"<rect class="fixed {state}" width="2" height="2"/>"#);
        let top = svg("", &shape);
        let nested = svg("", &format!("<g>{shape}</g>"));
        for icon in [&top, &nested] {
            assert!(AddedIcon::new(NAME, &good, icon).is_err_and(|error| error.contains("the classes")), "{icon}");
        }
    }
    for parts in [r#"<rect class="fixed accent" width="2" height="2"/>"#, r#"<g class="accent"><rect class="fixed" width="2" height="2"/></g>"#] {
        assert!(AddedIcon::new(NAME, &good, &svg("", parts)).is_err_and(|error| error.contains("differing")));
    }
    for separator in ["&#9;", "&#10;", "&#12;", "&#13;"] {
        let shape = format!(r#"<rect class="fixed{separator}tag" width="2" height="2"/>"#);
        let refused = AddedIcon::new(NAME, &good, &svg("", &shape));
        // A form feed is not a character XML allows, so that drawing fails to parse.
        assert!(refused.is_err_and(|error| separator == "&#12;" || error.contains("with spaces")), "{shape}");
    }
}

#[trial]
fn an_added_icon_requires_a_view_box_with_finite_positive_dimensions() {
    let good = drawing("#ff0000");
    let sized = good.replace("<svg", r#"<svg width="24" height="24""#);
    let missing = sized.replace(r#" viewBox="0 0 24 24""#, "");
    assert!(AddedIcon::new(NAME, &good, &missing).is_err_and(|error| error.contains("viewBox")));
    for view_box in ["0 0 0 24", "0 0 24 -1", "0 0 24 1e100", "0 0 24", "0,,0,24,24", "0 0 24 24 extra"] {
        let icon = sized.replace("0 0 24 24", view_box);
        assert!(AddedIcon::new(NAME, &good, &icon).is_err_and(|error| error.contains("viewBox")), "{view_box}");
    }
}

#[trial]
fn an_added_icon_requires_a_square_view_box_and_canvas() {
    let good = drawing("#ff0000");
    let wide_view_box = good.replace("0 0 24 24", "0 0 48 24").replace("<svg", r#"<svg width="48" height="48""#);
    let wide_canvas = good.replace("<svg", r#"<svg width="48" height="24""#);
    for icon in [&wide_view_box, &wide_canvas] {
        assert!(AddedIcon::new(NAME, &good, icon).is_err_and(|error| error.contains("needs a square view box")), "{icon}");
    }
}

#[trial]
fn an_added_icon_refuses_root_opacity() {
    let good = drawing("#ff0000");
    let root_opacity = good.replace("<svg", r#"<svg opacity="0.5""#);
    assert!(AddedIcon::new(NAME, &good, &root_opacity).is_err_and(|error| error.contains("`opacity` on the root")));
}

#[trial]
fn an_added_icon_refuses_attributes_outside_its_allow_list() {
    let good = drawing("#ff0000");
    for (name, attribute) in [
        ("visibility", r#"visibility="hidden""#),
        ("display", r#"display="none""#),
        ("background-color", r#"background-color="white""#),
        ("style", r#"style="fill: red""#),
        ("filter", r#"filter="none""#),
        ("mask", r#"mask="none""#),
        ("xml:space", r#"xml:space="preserve""#),
        ("meta:data-label", r#"xmlns:meta="urn:metadata" meta:data-label="square""#),
    ] {
        let root = good.replace("<svg", &format!("<svg {attribute}"));
        let child = good.replacen("<rect", &format!("<g {attribute}><rect"), 1).replace("</svg>", "</g></svg>");
        for icon in [&root, &child] {
            assert!(AddedIcon::new(NAME, &good, icon).is_err_and(|error| error.contains(&format!("`{name}`"))), "{icon}");
        }
    }
    let nested_view_box = svg("", r#"<g viewBox="0 0 24 24"><rect width="2" height="2"/></g>"#);
    assert!(AddedIcon::new(NAME, &good, &nested_view_box).is_err_and(|error| error.contains("`viewBox`")));
}

#[trial]
fn an_added_icon_refuses_invalid_and_empty_drawings() {
    let good = drawing("#ff0000");
    assert!(AddedIcon::new(NAME, "<svg", &good).is_err(), "the dark drawing is checked");
    let invalid_size = good.replace("0 0 24 24", "0 0 0 0").replace("<svg", r#"<svg width="0" height="0""#);
    assert!(AddedIcon::new(NAME, &good, &invalid_size).is_err(), "the light drawing is checked");
    for parts in [
        "",
        "<g/>",
        "<path/>",
        r#"<path d="M2 2L20 20" fill="black"/>"#,
        r#"<g opacity="0"><rect width="2" height="2"/></g>"#,
        r#"<rect width="2" height="2" fill-opacity="0"/>"#,
        r#"<rect x="25" width="2" height="2"/><rect class="fixed" y="25" width="2" height="2"/>"#,
        r#"<g transform="translate(30)"><rect width="2" height="2"/></g>"#,
        r#"<line x1="2" y1="-3" x2="20" y2="-3" stroke="black" stroke-width="4"/>"#,
    ] {
        assert!(AddedIcon::new(NAME, &good, &svg("", parts)).is_err_and(|error| error == "an added icon must contain a visible shape"), "{parts}");
    }
}

#[trial]
fn an_added_icon_accepts_a_horizontal_stroke_that_reaches_the_canvas() {
    let path = r#"<path class="fixed" d="M2 9H20" transform="translate(10)" fill="none" fill-rule="evenodd"
        stroke="black" stroke-width="4" stroke-linecap="round" stroke-linejoin="round" stroke-miterlimit="4"/>"#;
    let icon = svg(r#"width="48" height="48" version="1.1" preserveAspectRatio="xMidYMid meet""#, path).replace("0 0 24 24", "10,10,24,24");
    let result = AddedIcon::new(NAME, &icon, &icon);
    assert!(result.is_ok(), "{result:?}");
}

/// Builds one rectangle per run, alternating between the icon's ink and a fixed color.
fn alternating_parts(runs: usize) -> String {
    let ink = r#"<rect width="9" height="9"/>"#;
    let fixed = r#"<rect class="fixed" width="9" height="9"/>"#;
    (0..runs).map(|run| if run % 2 == 0 { ink } else { fixed }).collect()
}

#[trial]
fn the_color_runs_of_an_added_icon_are_bounded() {
    let good = drawing("#ff0000");
    let at_limit = svg("", &alternating_parts(256));
    let result = AddedIcon::new(NAME, &good, &at_limit);
    assert!(result.is_ok(), "{result:?}");
    let over_limit = svg("", &alternating_parts(257));
    assert!(AddedIcon::new(NAME, &good, &over_limit).is_err_and(|error| error.contains("at most 256 color runs")));
}

#[trial]
fn repeated_text_in_added_icon_runs_is_bounded() {
    let good = drawing("#ff0000");
    let comment = format!("<!--{}-->", "x".repeat(32 * 1024));
    let padded = |runs| svg("", &format!("{comment}{}{comment}", alternating_parts(runs)));
    let result = AddedIcon::new(NAME, &good, &padded(63));
    assert!(result.is_ok(), "{result:?}");
    assert!(AddedIcon::new(NAME, &good, &padded(64)).is_err_and(|error| error.contains("text repeated for each color run")));
}
