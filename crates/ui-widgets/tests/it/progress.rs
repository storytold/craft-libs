//! Status fills convey progress against a sunken track.
use craft_theme::variant::{Emphasis, Tone};
use craft_theme::{Contrast, Mode, Rgba, ThemeId, Variant, contrast_ratio, non_text_contrast_min, text_contrast_min};
use craft_ui::contract::{Props as _, Show as _};
use craft_ui::display::{Progress, Text};
use craft_ui::testing::{Fixture, trial};
use egui::{Color32, Rect, Shape, pos2, vec2};

/// The parts painted inside `room`, in paint order: each rect, stroked or filled, and each mesh's bounds; filled rects
/// are marked.
fn parts(shapes: &[Shape], room: Rect, out: &mut Vec<(Rect, bool)>) {
    for shape in shapes {
        match shape {
            Shape::Vec(nested) => parts(nested, room, out),
            Shape::Rect(r) if room.contains_rect(r.rect) => out.push((r.rect, r.fill.a() > 0)),
            Shape::Mesh(mesh) if room.contains_rect(mesh.calc_bounds()) => out.push((mesh.calc_bounds(), false)),
            _ => {}
        }
    }
}

/// A bar and a text with a number report it, and offer assistive technology no value to set.
#[trial]
fn a_display_reports_its_number_and_offers_no_edit() {
    let mut fixture = Fixture::new(|ui| {
        Progress::new(0.5).label("Export").show(ui);
        Text::new("12 of 40").numeric(12.).show(ui);
    });
    fixture.settle();
    for name in ["Export", "12 of 40"] {
        let node = fixture.by_label(name).unwrap_or_else(|| panic!("{name} has a node")).node;
        let number = fixture.tree().numeric_of(node).unwrap_or_else(|| panic!("{name} has a number"));
        assert!(number.value.is_some() && !number.settable, "{name}: {number:?}");
    }
}

/// A bar's fill stays inside its well's edge in every theme: inside both bevel rings under Classic, inside the outline
/// under a flat theme, so the edge shows along the fill.
#[trial]
fn a_bar_fill_leaves_the_well_edge_visible() {
    let room = Rect::from_min_size(pos2(20., 20.), vec2(160., 32.));
    // Classic's edge is two rings of one pixel; a flat theme's outline is one.
    for (theme, edge) in [("craft.classic", 2.0), ("craft.graphite", 1.0)] {
        let mut fixture = Fixture::new(move |ui| {
            Progress::new(0.5).label("Export").show_at(ui, room);
        });
        fixture.theme_id(ThemeId::parse(theme).expect("a theme id")).theme(Mode::Light, Contrast::Standard).pixels_per_point(1.0);
        fixture.settle();
        let mut drawn = Vec::new();
        parts(&fixture.frame_shapes(), room, &mut drawn);
        let Some(&(fill, true)) = drawn.last() else { panic!("{theme}: the fill is painted last: {drawn:?}") };
        let well = drawn[..drawn.len() - 1].iter().map(|(rect, _)| *rect).reduce(Rect::union).expect("a well under the fill");
        assert!(well.shrink(edge).contains_rect(fill), "{theme}: the fill {fill:?} stays inside the well {well:?}'s edge");
    }
}

fn bars(shapes: &[Shape], room: Rect, out: &mut Vec<Color32>) {
    for shape in shapes {
        match shape {
            Shape::Vec(nested) => bars(nested, room, out),
            Shape::Rect(r) if room.contains_rect(r.rect) && r.fill.a() > 0 => out.push(r.fill),
            _ => {}
        }
    }
}

#[trial]
fn status_progress_contrasts_with_its_track() {
    let room = Rect::from_min_size(pos2(20., 20.), vec2(160., 32.));
    for tone in [Tone::Good, Tone::Warn, Tone::Bad] {
        let mut fixture = Fixture::new(move |ui| {
            Progress::new(0.5).label("Export").variant(Variant::look(Emphasis::Solid, tone)).show_at(ui, room);
        });
        for contrast in [Contrast::Standard, Contrast::High] {
            fixture.theme(Mode::Light, contrast).settle();
            let mut fills = Vec::new();
            bars(&fixture.frame_shapes(), room, &mut fills);
            assert_eq!(fills.len(), 2, "{fills:?}");
            let ratio = contrast_ratio(Rgba::from(fills[0]), Rgba::from(fills[1]));
            assert!(ratio >= non_text_contrast_min(contrast), "{tone:?} {contrast:?}: {ratio}");
        }
    }
}

/// The colour a text shape is painted in.
fn ink(shape: &egui::epaint::TextShape) -> Color32 {
    let own = shape.galley.job.sections.first().map(|section| section.format.color).filter(|color| *color != Color32::PLACEHOLDER);
    shape.override_text_color.or(own).unwrap_or(shape.fallback_color)
}

/// A bar with its value inside stands higher than a plain bar beside it, and assistive technology reads the text as
/// its value.
#[trial]
fn a_bar_with_its_value_inside_is_higher_and_reports_the_text() {
    let mut fixture = Fixture::new(|ui| {
        Progress::new(0.4).label("Export").show(ui);
        Progress::new(0.4).value_inside("5 / 12").label("Reading frames").show(ui);
    });
    fixture.settle();
    let plain = fixture.by_label("Export").expect("the plain bar shows").rect;
    let inside = fixture.by_label("Reading frames").expect("the bar with its value shows");
    assert!(inside.rect.height() > plain.height(), "{:?} is higher than {plain:?}", inside.rect);
    let number = fixture.tree().numeric_of(inside.node).expect("the bar has a number");
    assert_eq!(number.text.as_deref(), Some("5 / 12"), "{number:?}");
    assert!(number.value.is_some() && !number.settable, "{number:?}");
}

/// In every built-in theme, mode, contrast and tone, the value inside a half-full bar is painted twice at one place: in
/// an ink that reaches the text minimum on the track, and, cut to the fill, in an ink that reaches it on the fill. The
/// fill ends within the text, so both inks show, and it reaches the non-text minimum on the track.
#[trial]
fn the_value_inside_a_bar_reads_on_the_fill_and_on_the_track() {
    const TEXT: &str = "12,345 / 24,690";
    let room = Rect::from_min_size(pos2(20., 20.), vec2(200., 48.));
    let accent = Variant::look(Emphasis::Solid, Tone::Accent);
    let variants = [accent, Variant::look(Emphasis::Solid, Tone::Good), Variant::look(Emphasis::Solid, Tone::Warn), Variant::DANGER];
    for variant in variants {
        let mut fixture = Fixture::new(move |ui| {
            Progress::new(0.5).value_inside(TEXT).label("Reading frames").variant(variant).show_at(ui, room);
        });
        fixture.pixels_per_point(1.0);
        for theme in craft_theme::builtins() {
            for (mode, contrast) in [Mode::Light, Mode::Dark].into_iter().flat_map(|mode| [Contrast::Standard, Contrast::High].map(|c| (mode, c))) {
                fixture.theme_id(theme.id.clone()).theme(mode, contrast).settle();
                let case = format!("{} {mode:?} {contrast:?} {variant:?}", theme.id);
                let shapes = fixture.frame_clipped_shapes();
                let fills: Vec<(Rect, Color32)> = shapes
                    .iter()
                    .filter_map(|(_, shape)| match shape {
                        Shape::Rect(r) if room.contains_rect(r.rect) && r.fill.a() > 0 => Some((r.rect, r.fill)),
                        _ => None,
                    })
                    .collect();
                let (Some(&(_, track)), Some(&(filled, fill))) = (fills.first(), fills.last()) else { panic!("{case}: a track and a fill") };
                let texts: Vec<_> = shapes
                    .iter()
                    .filter_map(|(clip, shape)| match shape {
                        Shape::Text(text) if text.galley.text() == TEXT => Some((*clip, text.pos, text.visual_bounding_rect(), ink(text))),
                        _ => None,
                    })
                    .collect();
                let [(wide, at, letters, on_track), (cut, again, _, on_fill)] = texts[..] else { panic!("{case}: the text twice: {texts:?}") };
                assert_eq!(at, again, "{case}: both paints of the text are at one place");
                assert!(room.contains_rect(letters), "{case}: the text {letters:?} is inside the bar");
                assert!(wide.contains_rect(letters), "{case}: the text on the track is whole");
                assert!(filled.expand(0.5).contains_rect(cut), "{case}: the second paint is cut to the fill {filled:?}: {cut:?}");
                assert!(letters.left() < filled.right() && filled.right() < letters.right(), "{case}: the fill ends within the text");
                let least = text_contrast_min(contrast);
                let (over_track, over_fill) =
                    (contrast_ratio(Rgba::from(on_track), Rgba::from(track)), contrast_ratio(Rgba::from(on_fill), Rgba::from(fill)));
                assert!(over_track >= least, "{case}: the text on the track has {over_track}, least {least}");
                assert!(over_fill >= least, "{case}: the text on the fill has {over_fill}, least {least}");
                let (edge, edge_least) = (contrast_ratio(Rgba::from(fill), Rgba::from(track)), non_text_contrast_min(contrast));
                assert!(edge >= edge_least, "{case}: the fill on the track has {edge}, least {edge_least}");
            }
        }
    }
}
