//! Status fills convey progress against a sunken track.
use craft_theme::variant::{Emphasis, Tone};
use craft_theme::{Contrast, Mode, Rgba, Variant, contrast_ratio, non_text_contrast_min};
use craft_ui::contract::{Props as _, Show as _};
use craft_ui::display::Progress;
use craft_ui::testing::{Fixture, trial};
use egui::{Color32, Rect, Shape, pos2, vec2};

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
