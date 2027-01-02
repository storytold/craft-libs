//! Status fills convey progress against a sunken track.
use craft_theme::variant::{Emphasis, Tone};
use craft_theme::{Contrast, Mode, Rgba, ThemeId, Variant, contrast_ratio, non_text_contrast_min};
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
