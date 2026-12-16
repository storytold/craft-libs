//! `LayersPanel` thumbnail badges: what each paints in the thumbnail's corner and how the row names it.

use craft_layers::testing;
use craft_layers::ui::mock::FakeLayers;
use craft_layers::ui::options::LayersSettings;
use craft_layers::ui::panel::LayersPanel;
use craft_layers::ui::tree::{LayerInfo, LayerKind, LayerPart, ThumbBadge};
use craft_ui::contract::Tracked;
use craft_ui::list::ThumbSize;
use craft_ui::testing::{Fixture, trial};
use egui::{Color32, Rect, Shape, Vec2};

/// The panel's room: wide enough for a row's parts and inside the 800 by 600 screen of a fixture.
const PANEL: Vec2 = Vec2::new(420.0, 560.0);

/// The filled rects painted wholly inside the bottom corner of `thumb` where a badge sits, short of the whole
/// thumbnail's tile, each relative to the thumbnail's corner, with its fill.
fn corner_fills(shapes: &[Shape], thumb: Rect) -> Vec<(Rect, Color32)> {
    let corner = Rect::from_min_max(thumb.max - Vec2::splat(thumb.width().min(thumb.height()) * 0.9), thumb.max).expand(0.5);
    shapes
        .iter()
        .filter_map(|shape| match shape {
            Shape::Rect(r) if r.fill.a() > 0 && corner.contains_rect(r.rect) => Some((r.rect.translate(-thumb.max.to_vec2()), r.fill)),
            _ => None,
        })
        .collect()
}

/// A video layer's thumbnail carries a film strip in its corner: an ink strip with lighter holes punched in it,
/// which neither a pixel layer nor the smart object or shape badges paint, at every thumbnail size. Its row names the
/// layer a video layer for a screen reader, where a plain pixel layer is named a pixel layer (photocraft#20359).
#[trial]
fn a_video_layer_thumbnail_shows_a_film_strip_badge_and_is_named_a_video_layer() {
    let layer = |name: &str, kind: LayerKind, badge: Option<ThumbBadge>| {
        let mut info = LayerInfo::new(name, kind);
        info.thumb_badge = badge;
        info
    };
    let layers = [
        layer("Plain", LayerKind::Pixel, None),
        layer("Clip", LayerKind::Pixel, Some(ThumbBadge::Video)),
        layer("Placed", LayerKind::SmartObject, Some(ThumbBadge::SmartObject)),
        layer("Rectangle", LayerKind::Shape, Some(ThumbBadge::Shape)),
    ];
    for size in [ThumbSize::Small, ThumbSize::Medium, ThumbSize::Large] {
        let mut tree = FakeLayers::default();
        for info in &layers {
            tree.add(None, info.clone(), false);
        }
        let tree = Tracked::new(tree);
        let mut settings = LayersSettings::default();
        settings.options.thumbnail_size = size;
        let mut fixture = Fixture::new(move |ui| {
            let _ = LayersPanel::new(&tree).settings(&settings).show(ui);
        });
        fixture.room(PANEL);
        fixture.settle();
        let shapes = fixture.frame_shapes();
        let seen: Vec<(Vec<(Rect, Color32)>, String)> = layers
            .iter()
            .map(|info| {
                let row = fixture.by_label(&info.name).unwrap_or_else(|| panic!("no row named {:?}", info.name));
                let thumb = testing::thumb_rect(fixture.ctx(), row.node.into(), info, LayerPart::Pixels).expect("the layer's thumbnail");
                let said = fixture.tree().description_of(row.node).unwrap_or_default().to_owned();
                (corner_fills(&shapes, thumb), said)
            })
            .collect();
        let [(plain, plain_said), (video, video_said), (smart, _), (shape, _)] = &seen[..] else { unreachable!() };

        // Holes: fills inside a larger fill of another colour that itself lies on the badge's well, as the frame and
        // the sprockets are punched in the strip.
        let holes = |fills: &[(Rect, Color32)]| {
            let inside =
                |(inner, a): &(Rect, Color32), (outer, b): &(Rect, Color32)| a != b && outer.area() > inner.area() && outer.contains_rect(*inner);
            fills.iter().filter(|hole| fills.iter().any(|strip| inside(hole, strip) && fills.iter().any(|well| inside(strip, well)))).count()
        };
        assert!(holes(video) >= 3, "{size:?}: the film strip has a frame and sprocket holes punched in it: {video:?}");
        for (what, other) in [("a pixel layer", plain), ("a smart object", smart), ("a shape layer", shape)] {
            assert_ne!(video, other, "{size:?}: the video badge paints apart from {what}");
            assert!(holes(other) < holes(video), "{size:?}: {what} paints no film strip: {other:?}");
        }
        assert!(video_said.contains("video layer") && !video_said.contains("pixel layer"), "{size:?}: {video_said:?}");
        assert!(plain_said.contains("pixel layer") && !plain_said.contains("video"), "{size:?}: {plain_said:?}");
    }
}

/// A frame's badge is its content's (`LayerInfo::thumb_badge`): a frame holding a video is still named a frame for a
/// screen reader, not a video layer.
#[trial]
fn a_frame_holding_a_video_is_named_a_frame() {
    let mut frame = LayerInfo::new("Frame 1", LayerKind::Frame);
    frame.thumb_badge = Some(ThumbBadge::Video);
    let mut tree = FakeLayers::default();
    tree.add(None, frame, false);
    let tree = Tracked::new(tree);
    let mut fixture = Fixture::new(move |ui| {
        let _ = LayersPanel::new(&tree).show(ui);
    });
    fixture.room(PANEL);
    fixture.settle();
    let row = fixture.by_label("Frame 1").unwrap_or_else(|| panic!("no frame row"));
    let said = fixture.tree().description_of(row.node).unwrap_or_default().to_owned();
    assert!(said.contains("frame") && !said.contains("video"), "{said:?}");
}

/// The vertex tints of the meshes (icons) centred in the bottom corner of `thumb` where a badge sits.
fn corner_tints(shapes: &[Shape], thumb: Rect) -> Vec<Color32> {
    let corner = Rect::from_min_max(thumb.max - Vec2::splat(thumb.width().min(thumb.height()) * 0.9), thumb.max).expand(0.5);
    let mut tints = Vec::new();
    for shape in shapes {
        if let Shape::Mesh(mesh) = shape
            && corner.contains(mesh.calc_bounds().center())
        {
            tints.extend(mesh.vertices.iter().map(|vertex| vertex.color).filter(|tint| tint.a() > 0));
        }
    }
    tints
}

/// A warning colour: well away from grey towards yellow (red and green both clearly above blue), as no neutral ink,
/// the type tile's ink or a theme's tinted grey is.
fn warm(tint: Color32) -> bool {
    let [r, g, b, _] = tint.to_srgba_unmultiplied();
    r >= b.saturating_add(60) && g >= b.saturating_add(30)
}

/// A type layer whose font is missing carries a warning triangle in its thumbnail's corner, in a warning colour,
/// in light and dark themes and at Small, Medium and Large thumbnails; a type layer with its fonts and a pixel layer carry none. The
/// row says the font is missing for a screen reader, so the badge is not told by colour alone (photocraft#18326).
#[trial]
fn a_type_layer_with_a_missing_font_shows_a_warning_badge_and_says_so() {
    use craft_theme::{Contrast, Mode};

    let layer = |name: &str, kind: LayerKind, badge: Option<ThumbBadge>| {
        let mut info = LayerInfo::new(name, kind);
        info.thumb_badge = badge;
        info
    };
    let layers = [
        layer("Missing", LayerKind::Text, Some(ThumbBadge::MissingFont)),
        layer("Installed", LayerKind::Text, None),
        layer("Plain", LayerKind::Pixel, None),
    ];
    for mode in [Mode::Light, Mode::Dark] {
        for size in [ThumbSize::Small, ThumbSize::Medium, ThumbSize::Large] {
            let mut tree = FakeLayers::default();
            for info in &layers {
                tree.add(None, info.clone(), false);
            }
            let tree = Tracked::new(tree);
            let mut settings = LayersSettings::default();
            settings.options.thumbnail_size = size;
            let mut fixture = Fixture::new(move |ui| {
                let _ = LayersPanel::new(&tree).settings(&settings).show(ui);
            });
            fixture.theme(mode, Contrast::Standard);
            fixture.room(PANEL);
            fixture.settle();
            let shapes = fixture.frame_shapes();
            let seen: Vec<(Vec<Color32>, String)> = layers
                .iter()
                .map(|info| {
                    let row = fixture.by_label(&info.name).unwrap_or_else(|| panic!("no row named {:?}", info.name));
                    let thumb = testing::thumb_rect(fixture.ctx(), row.node.into(), info, LayerPart::Pixels).expect("the layer's thumbnail");
                    let said = fixture.tree().description_of(row.node).unwrap_or_default().to_owned();
                    (corner_tints(&shapes, thumb), said)
                })
                .collect();
            let [(missing, missing_said), (installed, installed_said), (plain, plain_said)] = &seen[..] else { unreachable!() };

            let warnings = |tints: &[Color32]| tints.iter().copied().filter(|tint| warm(*tint)).collect::<Vec<_>>();
            assert!(!warnings(missing).is_empty(), "{mode:?} {size:?}: the missing-font badge paints in a warning colour: {missing:?}");
            for (what, other) in [("a type layer with its fonts", installed), ("a pixel layer", plain)] {
                assert!(warnings(other).is_empty(), "{mode:?} {size:?}: {what} carries no warning badge: {other:?}");
                assert!(warnings(missing).iter().all(|tint| !other.contains(tint)), "{mode:?} {size:?}: the warning badge paints apart from {what}");
            }

            assert!(missing_said.contains("type layer") && missing_said.contains("font missing"), "{mode:?} {size:?}: {missing_said:?}");
            for said in [installed_said, plain_said] {
                assert!(!said.contains("missing"), "{mode:?} {size:?}: {said:?}");
            }
        }
    }
}

/// With No Thumbnails there is no corner for the badge: the row shows a trailing warning icon named for the missing
/// font, and its description keeps the kind and says the font is missing once. A warning of the app's own takes the
/// icon's place.
#[trial]
fn a_type_layer_with_a_missing_font_and_no_thumbnail_shows_a_trailing_warning() {
    for warning in [None, Some("Not rendered")] {
        let mut info = LayerInfo::new("Missing", LayerKind::Text);
        info.thumb_badge = Some(ThumbBadge::MissingFont);
        info.warning = warning.map(str::to_owned);
        let mut tree = FakeLayers::default();
        tree.add(None, info, false);
        let tree = Tracked::new(tree);
        let mut settings = LayersSettings::default();
        settings.options.thumbnail_size = ThumbSize::None;
        let mut fixture = Fixture::new(move |ui| {
            let _ = LayersPanel::new(&tree).settings(&settings).show(ui);
        });
        fixture.room(PANEL);
        fixture.settle();
        let row = fixture.by_label("Missing").unwrap_or_else(|| panic!("no row named \"Missing\""));
        let said = fixture.tree().description_of(row.node).unwrap_or_default().to_owned();
        if warning.is_none() {
            assert!(said.contains("type layer") && said.matches("font missing").count() == 1, "{said:?}");
        }
        let icon = fixture.by_label(warning.unwrap_or("font missing")).unwrap_or_else(|| panic!("{warning:?}: no trailing warning icon"));
        assert!(row.rect.contains_rect(icon.rect), "{warning:?}: the warning icon is in the layer's row");
        assert_eq!(fixture.by_label("font missing").is_some(), warning.is_none(), "{warning:?}: one warning icon");
    }
}
