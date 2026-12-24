//! `Draw::disabled_outline`: the broken line around a disabled part at high contrast.

use craft_theme::{Contrast, Mode, Rgba};
use craft_ui::runtime::env::Direction;
use craft_ui::style::{Flags, Ink, State, StateMix, StateSet, Stateful, StyleColor, SurfaceLook};
use craft_ui::testing::style::{paint_frame, tokens};
use craft_ui::testing::{Frames, trial};
use egui::{Color32, CornerRadius, Pos2, Rect, Shape, pos2, vec2};

const RADIUS: u8 = 6;

/// One dash: its points and its color.
type Dash = (Vec<Pos2>, Color32);

fn dashes(shapes: &[Shape]) -> Vec<Dash> {
    let mut out = Vec::new();
    for shape in shapes {
        match shape {
            Shape::Path(path) if !path.closed => {
                let egui::epaint::ColorMode::Solid(color) = path.stroke.color else { continue };
                out.push((path.points.clone(), color));
            }
            Shape::Vec(inner) => out.extend(dashes(inner)),
            _ => {}
        }
    }
    out
}

fn length(points: &[Pos2]) -> f32 {
    points.windows(2).map(|pair| pair[0].distance(pair[1])).sum()
}

/// The outline of `rect` in `state`, and whether it applied.
fn outline(contrast: Contrast, state: State, rect: Rect) -> (bool, Vec<Dash>) {
    let tokens = tokens(Mode::Dark, contrast);
    let state = StateSet::new(state, Flags::empty(), StateMix::REST);
    let mut applied = false;
    let (shapes, _) = paint_frame(&mut Frames::new(), &tokens, Direction::Ltr, Ink::OnPanel, |draw| {
        applied = draw.disabled_outline(rect, CornerRadius::same(RADIUS), &state);
    });
    (applied, dashes(&shapes))
}

fn control() -> Rect {
    Rect::from_min_size(pos2(20.0, 20.0), vec2(80.0, 24.0))
}

#[trial]
fn only_a_disabled_part_at_high_contrast_has_the_broken_outline() {
    for (contrast, state) in [(Contrast::High, State::Rest), (Contrast::High, State::Hover), (Contrast::Standard, State::Disabled)] {
        let (applied, dashes) = outline(contrast, state, control());
        assert!(!applied && dashes.is_empty(), "{contrast:?} {state:?}: the caller paints the part's own edge");
    }
    let (applied, dashes) = outline(Contrast::High, State::Disabled, control());
    let ink = tokens(Mode::Dark, Contrast::High).color.text.disabled;
    assert!(applied && !dashes.is_empty());
    assert!(dashes.iter().all(|(_, color)| Rgba::from(*color) == ink), "in the disabled ink");
}

/// The outline of a look with a clear fill is in the ink of the surface it stands on: the light theme's disabled ink is
/// too dark for a picture.
#[trial]
fn a_clear_look_on_a_picture_is_outlined_in_the_ink_of_the_picture() {
    let tokens = tokens(Mode::Light, Contrast::High);
    let state = StateSet::new(State::Disabled, Flags::empty(), StateMix::REST);
    let line = |host: Ink| {
        let paint_color = |color: Color32| Stateful::new(StyleColor(color));
        let look = SurfaceLook::new(paint_color(Color32::TRANSPARENT)).border(paint_color(Color32::GRAY), 1.0);
        let (shapes, _) = paint_frame(&mut Frames::new(), &tokens, Direction::Ltr, host, |draw| {
            draw.surface_look(control(), &look, &state);
        });
        let dashes = dashes(&shapes);
        dashes.first().expect("a dash").1
    };
    assert_eq!(Rgba::from(line(Ink::OnDark)), tokens.color.text.on_picture, "on a picture");
    assert_eq!(Rgba::from(line(Ink::OnPanel)), tokens.color.text.disabled, "on a panel");
}

/// A fill that nearly covers a picture is the ground of the outline, so the outline reads on the fill.
#[trial]
fn the_outline_of_a_look_that_nearly_covers_a_picture_reads_on_its_fill() {
    let tokens = tokens(Mode::Dark, Contrast::High);
    let state = StateSet::new(State::Disabled, Flags::empty(), StateMix::REST);
    let paint_color = |color: Color32| Stateful::new(StyleColor(color));
    let fill = Color32::from_rgba_unmultiplied(255, 255, 255, 254);
    let look = SurfaceLook::new(paint_color(fill)).border(paint_color(Color32::BLACK), 1.0);
    let (shapes, _) = paint_frame(&mut Frames::new(), &tokens, Direction::Ltr, Ink::OnDark, |draw| {
        draw.surface_look(control(), &look, &state);
    });
    let line = Rgba::from(dashes(&shapes).first().expect("a dash").1);
    let ratio = craft_theme::contrast_ratio(line, Rgba::rgb(255, 255, 255));
    assert!(ratio >= craft_theme::non_text_contrast_min(Contrast::High), "{ratio:.2}:1");
}

#[trial]
fn the_dashes_go_around_the_part_evenly_with_none_cut_where_the_line_closes() {
    let (_, dashes) = outline(Contrast::High, State::Disabled, control());
    let bounds = dashes.iter().flat_map(|(points, _)| points).fold(Rect::NOTHING, |bounds, at| bounds.union(Rect::from_min_max(*at, *at)));
    assert!(control().contains_rect(bounds), "inside the part: {bounds:?}");
    assert!(control().shrink(2.0).intersect(bounds) == control().shrink(2.0), "along its edge: {bounds:?}");
    let first = length(&dashes[0].0);
    let gap = |from: &Dash, to: &Dash| from.0.last().expect("a dash has points").distance(to.0[0]);
    let between = gap(&dashes[0], &dashes[1]);
    for (at, dash) in dashes.iter().enumerate() {
        assert!((length(&dash.0) - first).abs() < 0.05, "dash {at} is as long as the first");
    }
    let closing = gap(dashes.last().expect("a dash"), &dashes[0]);
    assert!((closing - between).abs() < 0.5, "the gap where the line closes ({closing}) is as wide as the others ({between})");
}

#[trial]
fn a_part_without_room_draws_nothing_and_a_huge_one_a_bounded_number_of_dashes() {
    let at = control().min;
    for size in [vec2(0.0, 24.0), vec2(80.0, 0.0), vec2(-4.0, 24.0), vec2(f32::NAN, 24.0), vec2(f32::INFINITY, 24.0)] {
        let (applied, dashes) = outline(Contrast::High, State::Disabled, Rect::from_min_size(at, size));
        assert!(applied, "{size:?}: the part is still a disabled one");
        assert!(dashes.is_empty(), "{size:?}: {} dashes", dashes.len());
    }
    let count = |side: f32| outline(Contrast::High, State::Disabled, Rect::from_min_size(at, vec2(side, side))).1.len();
    assert_eq!(count(100_000.0), count(200_000.0), "a larger surface takes longer dashes, not more of them");
}
