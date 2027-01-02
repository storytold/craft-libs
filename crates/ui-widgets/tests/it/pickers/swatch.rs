//! `Swatch`: the focus ring of a shaped well follows its outline, a swatch with a drag payload drags it, a secondary
//! click or Shift+F10 reports its context request, a mixed well shows the mark it is given, a ring well's band ends at
//! the outline round its open middle, and the corner marks stay inside the well, apart from each other.

use std::cell::Cell;
use std::rc::Rc;

use craft_behavior::Mixed;
use craft_theme::{Contrast, ControlSize, Mode, Srgba};
use craft_ui::choice::{CellMarks, RadioGroup, RingWell, Swatch, SwatchShape, paint_mixed_ring_in, paint_ring, paint_ring_edges};
use craft_ui::contract::{Bind, Component as _, Meta as _, Props as _, Role, Show as _, ShowContainer as _};
use craft_ui::layout_components::{Row, Stack};
use craft_ui::primitives::{MixedMark, StrokeWidth, TextRun};
use craft_ui::runtime::drag;
use craft_ui::runtime::env::Direction;
use craft_ui::style::{DataChannel, Flags, Ink, State, StateMix, StateSet, SurfaceKind, UiTokens, Variant, rgba_color};
use craft_ui::testing::style::{paint_frame, tokens, tokens_named, with_cx};
use craft_ui::testing::{Fixture, Frames, pointer, trial};
use egui::emath::GuiRounding as _;
use egui::epaint::{ClippedShape, Primitive};
use egui::{Key, Modifiers, Rect, Shape, vec2};

/// A swatch given a payload with `drag` starts a drag session carrying it once the pointer passes the slop, and a
/// click on it still reports `clicked`; a swatch given `None` starts no drag.
#[trial]
fn a_swatch_with_a_payload_drags_it_and_keeps_its_click() {
    let clicked = Rc::new(Cell::new(false));
    let seen = clicked.clone();
    let mut fixture = Fixture::new(move |ui| {
        Row::new().show(ui, |ui, _| {
            if Swatch::new("Dragged", Srgba::rgb(0.2, 0.4, 0.8)).drag(Some(7u8)).show(ui).clicked {
                seen.set(true);
            }
            Swatch::new("Still", Srgba::rgb(0.8, 0.4, 0.2)).drag(None::<u8>).show(ui);
        });
    });
    fixture.room(vec2(300.0, 100.0));
    fixture.settle();
    let dragged = fixture.by_label("Dragged").expect("the swatch with a payload").rect;
    let still = fixture.by_label("Still").expect("the swatch without one").rect;

    let held = Cell::new(None);
    fixture.drag_at_pausing(dragged.center(), vec2(0.0, 40.0), |fixture| held.set(drag::active::<u8>(fixture.ctx()).map(|payload| *payload)));
    assert_eq!(held.get(), Some(7), "the drag carries the swatch's payload");
    fixture.settle();

    let held = Cell::new(true);
    fixture.drag_at_pausing(still.center(), vec2(0.0, 40.0), |fixture| held.set(drag::active::<u8>(fixture.ctx()).is_some()));
    assert!(!held.get(), "a swatch given no payload starts no drag");
    fixture.settle();

    fixture.click_at(dragged.center());
    fixture.settle();
    assert!(clicked.get(), "a click on the swatch with a payload still reports clicked");
}

/// What the two swatches of `context_fixture` reported since the last `take`: each one's `context` and `clicked`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Reports {
    first_context: bool,
    first_clicked: bool,
    second_context: bool,
}

/// Two swatches side by side, "First" and "Second", whose reports gather in the returned cell.
fn context_fixture() -> (Fixture, Rc<Cell<Reports>>) {
    let reports = Rc::new(Cell::new(Reports::default()));
    let seen = reports.clone();
    let mut fixture = Fixture::new(move |ui| {
        Row::new().show(ui, |ui, _| {
            let first = Swatch::new("First", Srgba::rgb(0.2, 0.4, 0.8)).show(ui);
            let second = Swatch::new("Second", Srgba::rgb(0.8, 0.4, 0.2)).show(ui);
            let mut now = seen.get();
            now.first_context |= first.context;
            now.first_clicked |= first.clicked;
            now.second_context |= second.context;
            seen.set(now);
        });
    });
    fixture.room(vec2(300.0, 100.0));
    fixture.settle();
    reports.set(Reports::default());
    (fixture, reports)
}

/// A secondary click on a swatch reports `context` on that swatch alone and is not a click; a primary click reports
/// `clicked` and no `context`.
#[trial]
fn a_secondary_click_on_a_swatch_reports_its_context_request() {
    let (mut fixture, reports) = context_fixture();
    let at = fixture.by_label("First").expect("the first swatch").rect.center();

    fixture.frame(vec![pointer::moved(at), pointer::secondary(at, true)]);
    fixture.frame(vec![pointer::secondary(at, false)]).settle();
    assert_eq!(
        reports.take(),
        Reports { first_context: true, first_clicked: false, second_context: false },
        "a secondary click asks the first swatch for its menu and activates nothing"
    );

    fixture.click_at(at);
    fixture.settle();
    assert_eq!(
        reports.take(),
        Reports { first_context: false, first_clicked: true, second_context: false },
        "a primary click activates the swatch and asks for no menu"
    );
}

/// A secondary click on a disabled swatch reports no `context`, as a disabled control opens no context menu.
#[trial]
fn a_secondary_click_on_a_disabled_swatch_reports_no_context_request() {
    let context = Rc::new(Cell::new(false));
    let seen = context.clone();
    let mut fixture = Fixture::new(move |ui| {
        let output = Swatch::new("Off", Srgba::rgb(0.2, 0.4, 0.8)).enabled(false).show(ui);
        seen.set(seen.get() | output.context);
    });
    fixture.room(vec2(300.0, 100.0));
    fixture.settle();
    context.set(false);
    let at = fixture.by_label("Off").expect("the disabled swatch").rect.center();

    fixture.frame(vec![pointer::moved(at), pointer::secondary(at, true)]);
    fixture.frame(vec![pointer::secondary(at, false)]).settle();
    assert!(!context.get(), "a secondary click on a disabled swatch asks for no menu");
}

/// Shift+F10 on the focused swatch reports `context` on it, not on the swatch beside it.
#[trial]
fn shift_f10_on_a_focused_swatch_reports_its_context_request() {
    let (mut fixture, reports) = context_fixture();
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    reports.set(Reports::default());

    fixture.key(Key::F10, Modifiers::SHIFT).settle();
    assert_eq!(
        reports.take(),
        Reports { first_context: true, first_clicked: false, second_context: false },
        "Shift+F10 asks the focused first swatch for its menu"
    );
}

#[trial]
fn context_key_lookup_ignores_pointer_but_accepts_keyboard_and_accessibility() {
    use craft_ui::contract::overlay::{Opener, offer_context_menu};
    use craft_ui::testing::focus::AccessActionKind;
    let make_fixture = || {
        let seen = Rc::new(Cell::new((false, false)));
        let report = seen.clone();
        let component = Rc::new(Cell::new(egui::Id::NULL));
        let drawn = component.clone();
        let mut fixture = Fixture::new(move |ui| {
            let swatch = Swatch::new("Swatch", Srgba::rgb(0.2, 0.4, 0.8)).show(ui);
            drawn.set(swatch.response.id);
            offer_context_menu(ui.ctx(), swatch.response.id);
            let (mut any, mut key) = report.get();
            any |= swatch.context;
            key |= Opener::context_key_at(&swatch.response).is_some();
            report.set((any, key));
        });
        fixture.settle();
        (fixture, seen, component)
    };
    let (mut fixture, seen, _) = make_fixture();
    let target = fixture.by_label("Swatch").expect("the swatch");
    let at = target.rect.center();
    fixture.frame(vec![pointer::moved(at), pointer::secondary(at, true)]);
    fixture.frame(vec![pointer::secondary(at, false)]).settle();
    assert_eq!(seen.replace((false, false)), (true, false));
    let (mut fixture, seen, component) = make_fixture();
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    assert_eq!(fixture.focused_stop().map(|(id, _)| id), Some(component.get()));
    fixture.key(Key::F10, Modifiers::SHIFT).settle();
    assert_eq!(seen.get(), (true, true));

    let (mut fixture, seen, component) = make_fixture();
    use craft_ui::testing::access::Declared;
    let root = fixture.node_of(component.get()).expect("the context opener's accessibility node");
    assert!(fixture.tree().declares_key(root.node, Declared::ContextMenu));
    fixture.access(AccessActionKind::ShowContextMenu, &root).settle();
    assert_eq!(seen.get(), (true, true));
}

/// Every shape of the frame, groups opened.
fn flat(shapes: Vec<Shape>) -> Vec<Shape> {
    shapes.into_iter().flat_map(|shape| if let Shape::Vec(inner) = shape { flat(inner) } else { vec![shape] }).collect()
}

/// The question marks the frame draws with their centers inside `well`.
fn question_marks(shapes: &[Shape], well: egui::Rect) -> usize {
    shapes
        .iter()
        .filter(|shape| {
            matches!(shape, Shape::Text(text) if text.galley.text() == "?"
                && well.contains(egui::Rect::from_min_size(text.pos, text.galley.size()).center()))
        })
        .count()
}

/// A mixed swatch shows the dash unless `mixed_mark` asks for the question mark, which it draws inside its well; a
/// swatch with a color of its own shows no mark whichever mark it is given.
#[trial]
fn a_mixed_swatch_shows_the_mark_it_is_given() {
    let mut fixture = Fixture::new(|ui| {
        Row::new().show(ui, |ui, _| {
            Swatch::new("Dash", Mixed::<Srgba>::Mixed).show(ui);
            Swatch::new("Question", Mixed::<Srgba>::Mixed).mixed_mark(MixedMark::Question).show(ui);
            Swatch::new("Solid", Srgba::rgb(0.2, 0.4, 0.8)).mixed_mark(MixedMark::Question).show(ui);
        });
    });
    fixture.room(vec2(300.0, 100.0));
    fixture.settle();
    let shapes = flat(fixture.frame_shapes());
    let well = |label: &str| fixture.by_label(label).expect(label).rect;
    assert_eq!(question_marks(&shapes, well("Question")), 1, "the question mark is inside the mixed well that asks for it");
    assert_eq!(question_marks(&shapes, well("Dash")), 0, "a mixed well keeps the dash by default");
    assert_eq!(question_marks(&shapes, well("Solid")), 0, "a well with a colour shows no mark");
}

/// A mixed swatch with `stroke()` is a ring, as one of a color is: an outline runs round its open middle, which a mixed
/// swatch without it does not have, and the question mark lies inside that outline. `QuestionOnWhite` paints the band
/// white.
#[trial]
fn a_mixed_stroke_swatch_is_a_ring_with_its_mark_in_the_middle() {
    let mut fixture = Fixture::new(|ui| {
        Row::new().show(ui, |ui, _| {
            Swatch::new("Filled", Mixed::<Srgba>::Mixed).mixed_mark(MixedMark::Question).show(ui);
            Swatch::new("Ring", Mixed::<Srgba>::Mixed).mixed_mark(MixedMark::Question).stroke().show(ui);
            Swatch::new("White ring", Mixed::<Srgba>::Mixed).mixed_mark(MixedMark::QuestionOnWhite).stroke().show(ui);
        });
    });
    // The dark theme, whose neutral fill is not white.
    fixture.theme(Mode::Dark, Contrast::Standard).room(vec2(300.0, 100.0)).settle();
    let shapes = flat(fixture.frame_shapes());
    let lines = |label: &str| {
        let well = fixture.by_label(label).expect(label).rect;
        let lines: Vec<_> = shapes
            .iter()
            .filter_map(|shape| match shape {
                Shape::Rect(rect) if rect.stroke.width > 0.0 && rect.stroke.color.a() > 0 && rect.rect.center().distance(well.center()) < 1.0 => {
                    Some((rect.rect.shrink(rect.stroke.width), rect.stroke))
                }
                _ => None,
            })
            .collect();
        (well, lines)
    };
    let hole = |label: &str| {
        let (well, lines) = lines(label);
        lines
            .into_iter()
            .map(|(inside, _)| inside)
            .filter(|inside| inside.height() < well.height() * 0.7)
            .min_by(|a, b| a.area().total_cmp(&b.area()))
    };
    assert_eq!(hole("Filled"), None, "a mixed swatch without `stroke` is filled");
    for label in ["Ring", "White ring"] {
        let hole = hole(label).unwrap_or_else(|| panic!("{label}: an outline runs round the open middle"));
        let inside = |shape: &&Shape| {
            matches!(shape, Shape::Text(text) if text.galley.text() == "?"
                && hole.expand(0.01).contains_rect(text.galley.mesh_bounds.translate(text.pos.to_vec2())))
        };
        assert_eq!(shapes.iter().filter(inside).count(), 1, "{label}: the question mark is inside the open middle {hole:?}");
    }
    // A ring's outlines are one point thick and may be white; its band is thicker.
    let white = |label: &str| lines(label).1.iter().any(|(_, line)| line.color == egui::Color32::WHITE && line.width > 1.5);
    assert!(white("White ring") && !white("Ring"), "only the band of `QuestionOnWhite` is white");
}

/// The channel bar and the caption of a ring swatch are drawn over its ring, for a color and for a mixed one, and the
/// caption reads on the panel that shows through the open middle.
#[trial]
fn a_ring_swatchs_channel_bar_and_caption_are_drawn_over_its_ring() {
    let blue = Mixed::Same(Srgba::rgb(0.2, 0.4, 0.8));
    for (color, size) in [(blue, ControlSize::Md), (Mixed::Mixed, ControlSize::Md), (blue, ControlSize::Sm)] {
        let mut fixture = Fixture::new(move |ui| {
            Swatch::new("Red", color).stroke().bar(DataChannel::Red).caption("R").size(size).show(ui);
        });
        fixture.theme(Mode::Light, Contrast::Standard).room(vec2(300.0, 100.0)).settle();
        let well = fixture.by_role(Role::COLOR_WELL).first().expect("the swatch").rect;
        let shapes = flat(fixture.frame_shapes());
        let last_line = shapes
            .iter()
            .rposition(|shape| {
                matches!(shape, Shape::Rect(rect) if rect.stroke.width > 0.0 && rect.stroke.color.a() > 0 && rect.rect.center().distance(well.center()) < 1.0)
            })
            .expect("the swatch is a ring");
        let bar = shapes
            .iter()
            .position(|shape| {
                matches!(shape, Shape::Rect(rect) if rect.fill.a() > 0 && well.contains_rect(rect.rect) && rect.rect.height() < well.height() / 3.0)
            })
            .expect("the channel bar");
        // The part in the middle: letters taller than the middle have their ends on the band.
        let captions = fixture.frame_clipped_shapes().into_iter().enumerate().filter_map(|(at, (clip, shape))| match shape {
            Shape::Text(text) if text.galley.text().eq_ignore_ascii_case("r") => {
                let shown = text.galley.mesh_bounds.translate(text.pos.to_vec2()).intersect(clip);
                shown.is_positive().then_some((at, shown.area(), text.galley.job.sections.first()?.format.color))
            }
            _ => None,
        });
        let (caption, _, ink) = captions.max_by(|a, b| a.1.total_cmp(&b.1)).expect("the caption");
        assert!(bar > last_line && caption > last_line, "{color:?}: the bar ({bar}) and caption ({caption}) follow the ring ({last_line})");
        let panel = tokens(Mode::Light, Contrast::Standard).color.surface.panel;
        let ratio = craft_theme::contrast_ratio(craft_theme::Rgba::from(ink), panel);
        assert!(ratio >= 4.5, "{color:?}: the caption reads on the panel in the open middle: {ratio}");
    }
}

/// A ring swatch widens until its caption fits between the sides of its band, and a mixed one shows the caption in
/// place of its mark, which would be drawn over the same spot. A channel bar leaves the caption in the open middle.
#[trial]
fn a_ring_swatchs_caption_has_the_open_middle_to_itself() {
    for (color, bar) in [(Mixed::Same(Srgba::rgb(0.2, 0.4, 0.8)), true), (Mixed::Mixed, false), (Mixed::Mixed, true)] {
        let mut fixture = Fixture::new(move |ui| {
            let swatch = Swatch::new("Ink", color).stroke().mixed_mark(MixedMark::Question).caption("Magenta");
            if bar { swatch.bar(DataChannel::Red) } else { swatch }.show(ui);
        });
        fixture.room(vec2(300.0, 100.0)).settle();
        let well = fixture.by_role(Role::COLOR_WELL).first().expect("the swatch").rect;
        let shapes = flat(fixture.frame_shapes());
        let inside = shapes.iter().filter_map(|shape| match shape {
            Shape::Rect(rect) if rect.stroke.width > 0.0 && rect.stroke.color.a() > 0 && rect.rect.center().distance(well.center()) < 1.0 => {
                Some(rect.rect.shrink(rect.stroke.width))
            }
            _ => None,
        });
        let hole = inside.min_by(|a, b| a.area().total_cmp(&b.area())).expect("the swatch is a ring");
        let texts: Vec<_> = shapes
            .iter()
            .filter_map(|shape| match shape {
                Shape::Text(text) => Some((text.galley.text().to_uppercase(), text.galley.mesh_bounds.translate(text.pos.to_vec2()))),
                _ => None,
            })
            .collect();
        assert_eq!(texts.iter().map(|(text, _)| text.as_str()).collect::<Vec<_>>(), ["MAGENTA"], "{color:?}: the caption alone");
        // Centered text starts on a whole pixel, so it can lie half a pixel to one side.
        let (bounds, hole) = (texts[0].1, hole.expand(0.51));
        assert!(hole.contains_rect(bounds), "{color:?}, bar {bar}: the caption {bounds:?} is inside the band {hole:?}");
    }
}

/// A round ring keeps its shape, so a caption wider than its open middle crosses the band. Every part of it is drawn
/// once, and reads on what it lies on: the panel in the round opening and the ring's color, or the white of
/// `QuestionOnWhite`, on the band. A band less than half opaque can be too far from the panel for the panel's ink.
#[trial]
fn a_caption_wider_than_a_round_rings_middle_reads_on_its_band_and_in_the_middle() {
    let (dark, light) = (Srgba::rgb(0.05, 0.05, 0.4), Srgba::rgb(0.9, 0.9, 0.6));
    let translucent = Srgba { a: 0.49, ..Srgba::WHITE };
    for (mode, color, band, scale) in [
        (Mode::Light, Mixed::Same(dark), dark, 1.0),
        (Mode::Dark, Mixed::Same(light), light, 2.0),
        (Mode::Dark, Mixed::Same(translucent), translucent, 2.0),
        (Mode::Dark, Mixed::Mixed, Srgba::WHITE, 3.0),
    ] {
        let mut fixture = Fixture::new(move |ui| {
            Swatch::new("Shadows", color).shape(SwatchShape::Round).stroke().mixed_mark(MixedMark::QuestionOnWhite).caption("RGB").show(ui);
        });
        fixture.theme(mode, Contrast::Standard).pixels_per_point(scale).room(vec2(300.0, 100.0)).settle();
        let well = fixture.by_role(Role::COLOR_WELL).first().expect("the swatch").rect;
        let shapes = fixture.frame_clipped_shapes();
        let inside = shapes.iter().filter_map(|(_, shape)| match shape {
            Shape::Rect(rect) if rect.stroke.width > 0.0 && rect.stroke.color.a() > 0 && rect.rect.center().distance(well.center()) < 1.0 => {
                Some(rect.rect.shrink(rect.stroke.width).width() / 2.0)
            }
            _ => None,
        });
        // The outline round the open middle lies in it, so the opening ends within a line and a half of that outline.
        let radius = inside.min_by(f32::total_cmp).expect("the swatch is a ring");
        let parts: Vec<_> = shapes
            .iter()
            .filter_map(|(clip, shape)| match shape {
                Shape::Text(text) => {
                    let letters = text.galley.mesh_bounds.translate(text.pos.to_vec2());
                    let ink = craft_theme::Rgba::from(text.galley.job.sections.first()?.format.color);
                    Some((letters, letters.intersect(*clip), ink)).filter(|(_, shown, _)| shown.is_positive())
                }
                _ => None,
            })
            .collect();
        let area: f32 = parts.iter().map(|(_, shown, _)| shown.area()).sum();
        let letters = parts.first().expect("the caption").0;
        assert!((area - letters.area()).abs() < 0.01 * letters.area(), "{mode:?}, {color:?}: every part is drawn once: {area} of {letters:?}");
        let panel = tokens(mode, Contrast::Standard).color.surface.panel;
        let band = craft_theme::over(band.to_rgba(), panel);
        let (mut on_panel, mut on_band) = (0, 0);
        for (_, shown, ink) in parts {
            let behind = if shown.center().distance(well.center()) < radius {
                on_panel += 1;
                panel
            } else if shown.center().distance(well.center()) > radius + 2.0 {
                on_band += 1;
                band
            } else {
                continue;
            };
            let ratio = craft_theme::contrast_ratio(ink, behind);
            assert!(ratio >= 4.5, "{mode:?}, {color:?}: the part {shown:?} has {ratio}:1");
        }
        assert!(on_panel > 0 && on_band > 0, "{mode:?}, {color:?}: the caption lies on both");
    }
}

/// The open middle of a square ring has rounded corners when the theme's corners are rounder than the band is thick. A
/// caption as high as the middle is drawn in the panel's ink inside those corners only, and in the band's outside them.
#[trial]
fn a_caption_across_a_square_rings_rounded_middle_keeps_the_panels_ink_inside_its_corners() {
    let mut fixture = Fixture::new(|ui| {
        Swatch::new("Ink", Srgba::rgb(0.05, 0.05, 0.4)).stroke().caption("Tint").show(ui);
    });
    let mut sizes = craft_theme::AppSizes::default();
    for (path, value) in [("radius.control", 40.0), ("size.control.md", 28.0), ("typography.caption.size", 22.0)] {
        sizes.all.insert(path.to_owned(), craft_theme::SizeValue::Number(value));
    }
    let mut root = craft_ui::runtime::env::RootEnv::default();
    root.sizes = std::sync::Arc::new(sizes);
    fixture.root(root).rounded_theme().theme(Mode::Light, Contrast::Standard).pixels_per_point(2.0).room(vec2(300.0, 100.0)).settle();
    let well = fixture.by_role(Role::COLOR_WELL).first().expect("the swatch").rect;
    let shapes = fixture.frame_clipped_shapes();
    let middles = shapes.iter().filter_map(|(_, shape)| match shape {
        Shape::Rect(rect) if rect.stroke.width > 0.0 && rect.stroke.color.a() > 0 && rect.rect.center().distance(well.center()) < 1.0 => {
            Some((rect.rect.shrink(rect.stroke.width), f32::from(rect.corner_radius.nw) - rect.stroke.width))
        }
        _ => None,
    });
    let (hole, corner) = middles.min_by(|a, b| a.0.area().total_cmp(&b.0.area())).expect("the swatch is a ring");
    // A hair under half its height: the rect of the corners' centers stays positive.
    let corner = corner.min(hole.height() / 2.0 - 0.01);
    assert!(corner > 3.0, "the open middle {hole:?} has round corners: {corner}");
    let text = tokens_named("pro", Mode::Light, Contrast::Standard).color.text.normal;
    let (mut on_panel, mut on_band) = (0, 0);
    for (clip, shape) in shapes {
        let Shape::Text(caption) = shape else { continue };
        let shown = caption.galley.mesh_bounds.translate(caption.pos.to_vec2()).intersect(clip);
        let ink = caption.galley.job.sections.first().map(|section| craft_theme::Rgba::from(section.format.color));
        if !shown.is_positive() {
            continue;
        }
        if ink != Some(text) {
            on_band += 1;
            continue;
        }
        on_panel += 1;
        // The opening is as wide as it is half a pixel into a part's first and last row.
        let part = shown.shrink2(vec2(0.0, 0.25));
        for at in [part.left_top(), part.right_top(), part.left_bottom(), part.right_bottom()] {
            let off = at.distance(hole.shrink(corner).clamp(at));
            assert!(off <= corner + 0.3, "the part {shown:?} in the panel's ink leaves the open middle {hole:?} at {at:?}: {off} of {corner}");
        }
    }
    assert!(on_panel > 0 && on_band > 0, "the caption lies on both");
}

/// The global mark of a faint white ring in the dark theme stands out from the band as it shows over the panel. No
/// checker lies under a ring, whose light squares would call for a dark mark.
#[trial]
fn a_global_mark_on_a_faint_ring_reads_on_the_band_over_the_panel() {
    let faint = Srgba { a: 0.2, ..Srgba::WHITE };
    let mut fixture = Fixture::new(move |ui| {
        Swatch::new("Ink", faint).stroke().marks(CellMarks::default().global(true)).show(ui);
    });
    fixture.theme(Mode::Dark, Contrast::Standard).room(vec2(300.0, 100.0)).settle();
    let band = craft_theme::over(faint.to_rgba(), tokens(Mode::Dark, Contrast::Standard).color.surface.panel);
    let mut inks = Vec::new();
    for shape in flat(fixture.frame_shapes()) {
        if let Shape::Mesh(mesh) = shape {
            inks.extend(mesh.vertices.iter().map(|vertex| vertex.color).filter(|color| color.a() == 255));
        }
    }
    assert!(!inks.is_empty(), "the mark is drawn");
    for ink in inks {
        let ratio = craft_theme::contrast_ratio(craft_theme::Rgba::from(ink), band);
        assert!(ratio >= 4.5, "the mark {ink:?} has {ratio}:1 on the band {band:?}");
    }
}

/// The transparent mark shows a light checker in the end half of a ring in the dark theme. The caption, or the mark of a
/// mixed ring, is drawn once in parts that each read on what they lie on: the panel or the checker in the open middle,
/// and on the band the ring's color over either.
#[trial]
fn text_across_the_checker_half_of_a_ring_reads_on_both_halves() {
    let (dark, gray) = (Srgba::rgb(0.05, 0.05, 0.4), Srgba { a: 0.6, ..Srgba::rgb(0.63, 0.63, 0.63) });
    // The band is given where the caption is wider than the open middle.
    let cases = [
        (SwatchShape::Square, Mixed::Same(dark), "Magenta", None),
        (SwatchShape::Round, Mixed::Same(gray), "RGB", Some(gray)),
        (SwatchShape::Square, Mixed::Mixed, "", None),
    ];
    // On Pro Medium Gray's panel the caption needs one ink in the middle and another on the band. On ArtCraft's darker
    // panel one ink reads on both, and the caption is not split there.
    let gray_theme = craft_theme::ThemeId::parse("craft.pro-medium-gray").expect("a theme id");
    let theme = tokens_named("pro-medium-gray", Mode::Dark, Contrast::Standard).color;
    let checker = [theme.overlay.checker_light, theme.overlay.checker_dark];
    for (shape, color, caption, band) in cases {
        for direction in [Direction::Ltr, Direction::Rtl] {
            let mut fixture = Fixture::new(move |ui| {
                let swatch = Swatch::new("Ink", color).shape(shape).stroke().mixed_mark(MixedMark::Question);
                swatch.marks(CellMarks::default().transparent(true)).caption(caption).show(ui);
            });
            fixture
                .theme_id(gray_theme.clone())
                .theme(Mode::Dark, Contrast::Standard)
                .direction(direction)
                .pixels_per_point(2.0)
                .room(vec2(300.0, 100.0))
                .settle();
            let well = fixture.by_role(Role::COLOR_WELL).first().expect("the swatch").rect;
            let shapes = fixture.frame_clipped_shapes();
            let inside = shapes.iter().filter_map(|(_, shape)| match shape {
                Shape::Rect(rect) if rect.stroke.width > 0.0 && rect.stroke.color.a() > 0 && rect.rect.center().distance(well.center()) < 1.0 => {
                    Some(rect.rect.shrink(rect.stroke.width).width() / 2.0)
                }
                _ => None,
            });
            let radius = inside.min_by(f32::total_cmp).expect("the swatch is a ring");
            let name = format!("{shape:?}, {caption:?}, {direction:?}");
            let (mut drawn, mut letters) = (0.0, Rect::NOTHING);
            // The parts on the panel and on the checker in the open middle, then those on the band over each.
            let mut seen = [[0; 2]; 2];
            for (clip, shape) in shapes {
                let Shape::Text(text) = shape else { continue };
                letters = text.galley.mesh_bounds.translate(text.pos.to_vec2());
                let shown = letters.intersect(clip);
                if !shown.is_positive() {
                    continue;
                }
                drawn += shown.area();
                let from = shown.center().distance(well.center());
                let on_band = band.is_some() && from >= radius;
                // The outlines between the band and the open middle.
                if on_band && from <= radius + 2.0 {
                    continue;
                }
                let end = (shown.center().x > well.center().x) == (direction == Direction::Ltr);
                seen[usize::from(on_band)][usize::from(end)] += 1;
                let ink = craft_theme::Rgba::from(text.galley.job.sections.first().expect("a run").format.color);
                for ground in if end { checker } else { [theme.surface.panel; 2] } {
                    let behind = band.filter(|_| on_band).map_or(ground, |band| craft_theme::over(band.to_rgba(), ground));
                    let ratio = craft_theme::contrast_ratio(ink, behind);
                    assert!(ratio >= 4.5, "{name}: the part {shown:?} in {ink:?} has {ratio}:1 on {behind:?}");
                }
            }
            assert!((drawn - letters.area()).abs() < 0.01 * letters.area(), "{name}: every part is drawn once: {drawn} of {letters:?}");
            assert!(seen[0].iter().all(|&count| count > 0), "{name}: the text lies in both halves of the open middle: {seen:?}");
            assert_eq!(seen[1].iter().all(|&count| count > 0), band.is_some(), "{name}: only the wide caption lies on the band: {seen:?}");
        }
    }
}

/// The transparent mark covers the end half of a filled well with the checker too. A caption on a black well is light on
/// the black and dark on the checker, and a global or inverted mark, which lies on the checker, shows there.
#[trial]
fn the_caption_and_marks_of_a_filled_well_read_on_its_checker_half() {
    let theme = tokens(Mode::Dark, Contrast::Standard).color;
    let mut fixture = Fixture::new(|ui| {
        Swatch::new("Ink", Srgba::BLACK).marks(CellMarks::default().transparent(true)).caption("Magenta").show(ui);
    });
    fixture.theme(Mode::Dark, Contrast::Standard).direction(Direction::Ltr).room(vec2(300.0, 100.0)).settle();
    let well = fixture.by_role(Role::COLOR_WELL).first().expect("the swatch").rect;
    let mut halves = [0; 2];
    for (clip, shape) in fixture.frame_clipped_shapes() {
        let Shape::Text(text) = shape else { continue };
        let shown = text.galley.mesh_bounds.translate(text.pos.to_vec2()).intersect(clip);
        let end = shown.center().x > well.center().x;
        halves[usize::from(end)] += 1;
        let ink = craft_theme::Rgba::from(text.galley.job.sections.first().expect("a run").format.color);
        for behind in if end { [theme.overlay.checker_light, theme.overlay.checker_dark] } else { [Srgba::BLACK.to_rgba(); 2] } {
            let ratio = craft_theme::contrast_ratio(ink, behind);
            assert!(ratio >= 4.5, "the part {shown:?} in {ink:?} has {ratio}:1 on {behind:?}");
        }
    }
    assert_eq!(halves, [1, 1], "the caption is drawn once in each half");
    let base = CellMarks::default().transparent(true);
    for (name, show) in MARKED_WELLS {
        for direction in [Direction::Ltr, Direction::Rtl] {
            let (_, plain) = marked(show, base, direction);
            for marks in [base.global(true), base.inverted(true)] {
                let (_, image) = marked(show, marks, direction);
                let count = image.iter().zip(&plain).filter(|(a, b)| differs(**a, **b)).count();
                assert!(count >= 3, "{name} {direction:?}: {marks:?} shows on the checker: {count} pixels");
            }
        }
    }
}

/// The panel shows through the band of a nearly clear ring, so a caption that crosses it reads on the panel throughout.
#[trial]
fn a_caption_across_a_nearly_clear_ring_reads_on_the_panel() {
    let mut fixture = Fixture::new(|ui| {
        let faint = Srgba { a: 0.1, ..Srgba::rgb(0.9, 0.9, 0.6) };
        Swatch::new("Shadows", faint).shape(SwatchShape::Round).stroke().caption("RGB").show(ui);
    });
    fixture.theme(Mode::Dark, Contrast::Standard).room(vec2(300.0, 100.0)).settle();
    let panel = tokens(Mode::Dark, Contrast::Standard).color.surface.panel;
    let inks = flat(fixture.frame_shapes()).into_iter().filter_map(|shape| match shape {
        Shape::Text(text) => text.galley.job.sections.first().map(|section| section.format.color),
        _ => None,
    });
    let ratios: Vec<f64> = inks.map(|ink| craft_theme::contrast_ratio(craft_theme::Rgba::from(ink), panel)).collect();
    assert!(!ratios.is_empty() && ratios.iter().all(|ratio| *ratio >= 4.5), "the caption reads on the panel: {ratios:?}");
}

/// White ink has less than text contrast on a scrim over a light surface. A nearly clear ring looks like the scrim there,
/// so its caption is white on the band as well as in the open middle.
#[trial]
fn a_caption_across_a_nearly_clear_ring_on_a_scrim_keeps_one_ink() {
    let mut fixture = Fixture::new(|ui| {
        Stack::new().surface(SurfaceKind::Scrim).show(ui, |ui, _| {
            let faint = Srgba { a: 0.1, ..Srgba::rgb(0.9, 0.9, 0.6) };
            Swatch::new("Shadows", faint).shape(SwatchShape::Round).stroke().caption("RGB").show(ui);
        });
    });
    fixture.theme(Mode::Light, Contrast::Standard).room(vec2(300.0, 100.0)).settle();
    let white = tokens(Mode::Light, Contrast::Standard).color.text.on_picture;
    let inks = flat(fixture.frame_shapes()).into_iter().filter_map(|shape| match shape {
        Shape::Text(text) => text.galley.job.sections.first().map(|section| craft_theme::Rgba::from(section.format.color)),
        _ => None,
    });
    let inks: Vec<_> = inks.collect();
    assert!(!inks.is_empty() && inks.iter().all(|ink| *ink == white), "the whole caption is in the scrim's ink: {inks:?}");
}

/// A toggle chip is a ring when off, so its caption lies inside the band then, and the chip keeps its size when it is
/// turned on.
#[trial]
fn a_toggle_chips_caption_fits_its_ring_and_the_chip_keeps_its_size() {
    let chip = |on: bool| {
        let mut fixture = Fixture::new(move |ui| {
            Swatch::new("Ink", Srgba::rgb(0.2, 0.4, 0.8)).toggled(Some(on)).caption("Magenta").show(ui);
        });
        fixture.room(vec2(300.0, 100.0)).settle();
        let well = fixture.by_role(Role::BUTTON).first().expect("the chip").rect;
        (well, flat(fixture.frame_shapes()))
    };
    let (well, shapes) = chip(false);
    let inside = shapes.iter().filter_map(|shape| match shape {
        Shape::Rect(rect) if rect.stroke.width > 0.0 && rect.stroke.color.a() > 0 && rect.rect.center().distance(well.center()) < 1.0 => {
            Some(rect.rect.shrink(rect.stroke.width))
        }
        _ => None,
    });
    let hole = inside.min_by(|a, b| a.area().total_cmp(&b.area())).expect("the off chip is a ring");
    let caption = shapes.iter().find_map(|shape| match shape {
        Shape::Text(text) => Some(text.galley.mesh_bounds.translate(text.pos.to_vec2())),
        _ => None,
    });
    let caption = caption.expect("the caption");
    // Centered text starts on a whole pixel, so it can lie half a pixel to one side.
    assert!(hole.expand(0.51).contains_rect(caption), "the caption {caption:?} is inside the band {hole:?}");
    assert_eq!(chip(true).0.size(), well.size(), "the chip is as large on as off");
}

/// A mixed hexagon swatch with `stroke()` keeps its hexagon: a ring is drawn on a square or round well only, so no
/// outline of a rect is drawn round the cell's center.
#[trial]
fn a_mixed_hexagon_swatch_with_a_stroke_stays_a_hexagon() {
    let mut fixture = Fixture::new(|ui| {
        Swatch::new("Cell", Mixed::<Srgba>::Mixed).shape(SwatchShape::Hexagon).stroke().show(ui);
    });
    fixture.room(vec2(300.0, 100.0)).settle();
    let well = fixture.by_label("Cell").expect("the swatch").rect;
    let square = flat(fixture.frame_shapes()).into_iter().any(|shape| {
        matches!(shape, Shape::Rect(rect) if rect.stroke.width > 0.0 && rect.stroke.color.a() > 0 && rect.rect.center().distance(well.center()) < 1.0)
    });
    assert!(!square, "the hexagon well has no square band");
}

/// The colours of the question marks the frame draws with their centres inside `well`.
fn question_mark_colors(shapes: &[Shape], well: egui::Rect) -> Vec<egui::Color32> {
    shapes
        .iter()
        .filter_map(|shape| match shape {
            Shape::Text(text) if text.galley.text() == "?" && well.contains(egui::Rect::from_min_size(text.pos, text.galley.size()).center()) => {
                text.galley.job.sections.first().map(|section| section.format.color)
            }
            _ => None,
        })
        .collect()
}

/// The fills of the rects drawn inside `well` (to a point of slack) that cover its centre: the well's own face.
fn well_fills(shapes: &[Shape], well: egui::Rect) -> Vec<egui::Color32> {
    shapes
        .iter()
        .filter_map(|shape| match shape {
            Shape::Rect(rect) if rect.rect.contains(well.center()) && well.expand(1.0).contains_rect(rect.rect) => Some(rect.fill),
            _ => None,
        })
        .collect()
}

/// #21480 (PhotoCraft): a mixed swatch given `QuestionOnWhite` draws a black question mark on a white well whatever the
/// theme (the themed `Question` is a muted mark on the sunken well, neither of them in a dark theme), with at least the
/// 3:1 a control needs, and still reads "Mixed"; a swatch with a colour of its own keeps its colour and shows no mark.
#[trial]
fn a_question_on_white_is_a_black_mark_on_a_white_well_in_every_theme() {
    let (white, black) = (egui::Color32::from(Srgba::WHITE), egui::Color32::from(Srgba::BLACK));
    for mode in [Mode::Light, Mode::Dark] {
        let mut fixture = Fixture::new(|ui| {
            Row::new().show(ui, |ui, _| {
                Swatch::new("On white", Mixed::<Srgba>::Mixed).mixed_mark(MixedMark::QuestionOnWhite).show(ui);
                Swatch::new("Solid", Srgba::rgb(0.2, 0.4, 0.8)).mixed_mark(MixedMark::QuestionOnWhite).show(ui);
            });
        });
        fixture.theme(mode, Contrast::Standard);
        fixture.room(vec2(300.0, 100.0));
        fixture.settle();
        let shapes = flat(fixture.frame_shapes());
        let on_white = fixture.by_label("On white").expect("the black-on-white well");
        let well = on_white.rect;
        assert_eq!(fixture.tree().value_of(on_white.node), Some("Mixed"), "{mode:?}: the well still reads Mixed");
        let marks = question_mark_colors(&shapes, well);
        assert_eq!(marks, vec![black], "{mode:?}: one question mark, in black, inside the well");
        let fills = well_fills(&shapes, well);
        assert!(fills.contains(&white), "{mode:?}: the well under the mark is white: {fills:?}");
        let ratio = craft_theme::contrast_ratio(craft_theme::Rgba::from(marks[0]), craft_theme::Rgba::from(white));
        assert!(ratio >= 3.0, "{mode:?}: the mark has 3:1 on its well: {ratio}");
        let solid = fixture.by_label("Solid").expect("the solid well").rect;
        assert!(question_mark_colors(&shapes, solid).is_empty(), "{mode:?}: a well with a colour shows no mark");
        assert!(!well_fills(&shapes, solid).contains(&white), "{mode:?}: and keeps its own colour");
    }
}

/// The dashes of mixed wells the frame draws with their centers inside `well`.
fn dashes(shapes: &[Shape], well: Rect) -> usize {
    shapes
        .iter()
        .filter(|shape| {
            matches!(shape, Shape::Path(path) if path.points.len() == 2 && path.points[0].y == path.points[1].y
                && well.contains(Rect::from_points(&path.points).center()))
        })
        .count()
}

/// A mixed swatch of any shape shows its caption in place of its mark, which would be drawn over the same spot, in an ink
/// that reads on its well: the white one of `QuestionOnWhite`, also in the dark theme, or the sunken one. Without a
/// caption, or with a blank one, it keeps its mark.
#[trial]
fn a_mixed_swatchs_caption_takes_the_place_of_its_mark_and_reads_on_its_well() {
    // A hexagon with `stroke()` is filled too.
    let filled = [(SwatchShape::Square, false), (SwatchShape::Round, false), (SwatchShape::Hexagon, false), (SwatchShape::Hexagon, true)];
    for mode in [Mode::Light, Mode::Dark] {
        for mark in [MixedMark::Dash, MixedMark::Question, MixedMark::QuestionOnWhite] {
            for (shape, stroke) in filled {
                let mut fixture = Fixture::new(move |ui| {
                    Row::new().show(ui, |ui, _| {
                        for (name, caption) in [("Captioned", Some("R")), ("Empty", Some("")), ("Blank", Some(" ")), ("Plain", None)] {
                            let swatch = Swatch::new(name, Mixed::<Srgba>::Mixed).shape(shape).mixed_mark(mark);
                            let swatch = if stroke { swatch.stroke() } else { swatch };
                            if let Some(caption) = caption { swatch.caption(caption) } else { swatch }.show(ui);
                        }
                    });
                });
                fixture.theme(mode, Contrast::Standard).room(vec2(300.0, 100.0)).settle();
                let name = format!("{mode:?}, {mark:?}, {shape:?}, stroke {stroke}");
                let shapes = flat(fixture.frame_shapes());
                let wells = fixture.by_role(Role::COLOR_WELL);
                assert_eq!(wells.len(), 4, "{name}: four swatches");
                let marks = |well: Rect| question_marks(&shapes, well) + dashes(&shapes, well);
                assert_eq!(wells.iter().map(|well| marks(well.rect)).collect::<Vec<_>>(), [0, 1, 1, 1], "{name}: only a caption replaces the mark");

                let well = wells[0].rect;
                let white = mark == MixedMark::QuestionOnWhite;
                let behind = if white { Srgba::WHITE.to_rgba() } else { tokens(mode, Contrast::Standard).color.surface.sunken };
                if shape != SwatchShape::Hexagon {
                    // The sunken surface of a light theme can be white as well, so the fill is compared with the marked well's.
                    let fills = well_fills(&shapes, well);
                    assert!(fills.contains(&rgba_color(behind)), "{name}: the captioned well has the fill of its mark, {behind:?}: {fills:?}");
                    assert_eq!(fills, well_fills(&shapes, wells[3].rect), "{name}: the captioned well is painted as the marked one");
                }
                let inks: Vec<_> = shapes
                    .iter()
                    .filter_map(|shape| match shape {
                        Shape::Text(text) if text.galley.text().eq_ignore_ascii_case("r") => text.galley.job.sections.first(),
                        _ => None,
                    })
                    .map(|section| craft_theme::Rgba::from(section.format.color))
                    .collect();
                assert_eq!(inks.len(), 1, "{name}: the caption is drawn once");
                let ratio = craft_theme::contrast_ratio(inks[0], behind);
                assert!(ratio >= 4.5, "{name}: the caption reads on its well: {ratio}");
            }
        }
    }
}

/// A bar well is too narrow for its caption, so a mixed one keeps its mark and draws no ellipsis over it.
#[trial]
fn a_captioned_mixed_bar_well_keeps_its_mark() {
    for mark in [MixedMark::Dash, MixedMark::Question, MixedMark::QuestionOnWhite] {
        let mut fixture = Fixture::new(move |ui| {
            Swatch::new("Bar", Mixed::<Srgba>::Mixed).shape(SwatchShape::Bar).mixed_mark(mark).caption("R").show(ui);
        });
        fixture.room(vec2(300.0, 100.0)).settle();
        let well = fixture.by_role(Role::COLOR_WELL).first().expect("the swatch").rect;
        let shapes = flat(fixture.frame_shapes());
        assert_eq!(question_marks(&shapes, well) + dashes(&shapes, well), 1, "{mark:?}: the mark stays");
        let texts = shapes.iter().filter(|shape| matches!(shape, Shape::Text(text) if text.galley.text() != "?")).count();
        assert_eq!(texts, 0, "{mark:?}: no caption is drawn over the mark");
    }
}

/// A focused round member swatch draws its ring as a circle round its well, a square one round its rect: the component's
/// declared focus shape (`Cx::focus_shape`) reaches the ring.
#[trial]
fn a_focused_round_swatch_has_a_round_ring() {
    for (shape, round) in [(SwatchShape::Round, true), (SwatchShape::Square, false)] {
        let mut fixture = Fixture::new(move |ui| {
            let _ = RadioGroup::new("Ranges", Bind::given(0u8)).show(ui, |ui, _| {
                Row::new().show(ui, |ui, _| {
                    for n in 0..3u8 {
                        Swatch::new(format!("Range {n}"), Srgba::rgb(0.2, 0.4, 0.8)).shape(shape).member(n).show(ui);
                    }
                });
            });
        });
        fixture.room(vec2(300.0, 100.0));
        fixture.settle();
        fixture.key(Key::Tab, Modifiers::NONE).settle();
        let well = fixture.by_label("Range 0").expect("the first swatch").rect;
        let rings = flat(fixture.frame_shapes())
            .into_iter()
            .filter(|shape| {
                matches!(shape, Shape::Circle(circle) if circle.stroke.width > 0.0 && circle.center.distance(well.center()) < 0.5 && circle.radius >= well.width() / 2.0)
            })
            .count();
        assert_eq!(rings > 0, round, "{shape:?}: a circle ring round the focused well");
    }
}

/// A dot is a small round well in a cell narrower than a round well's, and the ring of the picked dot stands round the
/// cell, clear of its dot, where a well's ring lies on the well's outline.
#[trial]
fn a_picked_dot_wears_its_ring_clear_of_the_dot() {
    let mut fixture = Fixture::new(|ui| {
        let _ = RadioGroup::new("Channel", Bind::given(0u8)).show(ui, |ui, _| {
            Row::new().show(ui, |ui, _| {
                Swatch::new("Dot", Srgba::rgb(0.9, 0.3, 0.3)).dot().member(0u8).show(ui);
                Swatch::new("Well", Srgba::rgb(0.2, 0.4, 0.8)).shape(SwatchShape::Round).member(1u8).show(ui);
            });
        });
    });
    fixture.room(vec2(300.0, 100.0));
    fixture.settle();
    let dot = fixture.by_label("Dot").expect("the dot").rect;
    let well = fixture.by_label("Well").expect("the well").rect;
    assert!(dot.width() < well.width(), "a dot's cell is smaller than a round well: {dot:?} against {well:?}");
    let centred = |rect: egui::Rect| rect.center().distance(dot.center()) < 0.5;
    let shapes = flat(fixture.frame_shapes());
    let filled = shapes
        .iter()
        .filter_map(|shape| match shape {
            Shape::Rect(r) if centred(r.rect) && r.fill.a() > 0 => Some(r.rect.width()),
            _ => None,
        })
        .fold(f32::INFINITY, f32::min);
    let ring = shapes
        .iter()
        .filter_map(|shape| match shape {
            Shape::Rect(r) if centred(r.rect) && r.stroke.width > 0.0 => Some(r.rect.width() - r.stroke.width),
            _ => None,
        })
        .fold(0.0, f32::max);
    assert!(filled.is_finite(), "the dot is filled");
    assert!(ring > filled + 1.0, "the ring's inner edge ({ring}) stands clear of the dot ({filled})");
}

/// The pixels `shapes` paint on a display of `pixels_per_point`, `side` pixels square, as premultiplied colors over a
/// clear ground, each sampled near its center as a GPU samples a triangle.
fn pixels(ctx: &egui::Context, shapes: Vec<Shape>, pixels_per_point: f32, side: usize) -> Vec<[f32; 4]> {
    let mut image = vec![[0.0; 4]; side * side];
    let clipped = shapes.into_iter().map(|shape| ClippedShape {
        clip_rect: Rect::EVERYTHING,
        shape,
        transform_after_tessellation: egui::emath::TSTransform::IDENTITY,
    });
    for primitive in ctx.tessellate(clipped.collect(), pixels_per_point) {
        let Primitive::Mesh(mesh) = primitive.primitive else { panic!("a ring paints no callback") };
        for triangle in mesh.indices.as_chunks::<3>().0 {
            let corner = |k: usize| mesh.vertices[triangle[k] as usize];
            let [a, b, c] = [0, 1, 2].map(|k| corner(k).pos.to_vec2() * pixels_per_point);
            let cross = |u: egui::Vec2, v: egui::Vec2| u.x * v.y - u.y * v.x;
            let area = cross(b - a, c - a);
            if area == 0.0 {
                continue;
            }
            let (low, high) = (a.min(b).min(c), a.max(b).max(c));
            let span = |low: f32, high: f32| (low.max(0.0) as usize)..(high.max(0.0).ceil() as usize).min(side);
            for y in span(low.y, high.y) {
                for x in span(low.x, high.x) {
                    // A little off the center, so a sample never lies on an edge two triangles share.
                    let at = vec2(x as f32 + 0.5013, y as f32 + 0.5007);
                    let shares = [cross(c - b, at - b) / area, cross(a - c, at - c) / area, cross(b - a, at - a) / area];
                    if shares.iter().any(|&share| share < 0.0) {
                        continue;
                    }
                    let channel = |n: usize| (0..3).map(|k| shares[k] * f32::from(corner(k).color.to_array()[n]) / 255.0).sum::<f32>();
                    let over = [0, 1, 2, 3].map(channel);
                    let under = &mut image[y * side + x];
                    *under = [0, 1, 2, 3].map(|n| over[n] + under[n] * (1.0 - over[3]));
                }
            }
        }
    }
    image
}

/// A ring well of any size, at any display scale and between any pixels, has a band that stops at the outline round
/// its open middle: nothing is painted inside that outline, and the painted frame round the middle is equally thick on
/// all four sides.
#[trial]
fn a_ring_well_paints_nothing_inside_its_open_middle() {
    let tokens = tokens(Mode::Dark, Contrast::Standard);
    let band = Srgba::rgb(0.2, 0.9, 0.2);
    for pixels_per_point in [1.0, 1.25, 1.5, 2.0] {
        let mut frames = Frames::new();
        frames.pixels_per_point(pixels_per_point);
        let ctx = frames.ctx.clone();
        let style = with_cx(&ctx, &tokens, Variant::SECONDARY, ControlSize::Sm, |cx| Swatch::<()>::style(cx, Swatch::new("", band).style_key()));
        let state = StateSet::new(State::Rest, Flags::empty(), StateMix::new(0.0, 0.0, 0.0));
        let squares = (12..=32).map(|side| vec2(side as f32, side as f32));
        for size in squares.chain([vec2(21.0, 14.0)]) {
            for offset in [vec2(0.0, 0.0), vec2(0.5, 0.5), vec2(0.3, 0.7)] {
                let well = Rect::from_min_size(egui::Pos2::ZERO + vec2(4.0, 4.0) + offset, size);
                let radius = UiTokens::corner(tokens.shape.radius.sm);
                let case = format!("a {size:?} well at {offset:?}, scale {pixels_per_point}");
                let side = ((size.max_elem() + 9.0) * pixels_per_point).ceil() as usize;
                let mut image = |solid: bool| {
                    let (shapes, _) = paint_frame(&mut frames, &tokens, Direction::Ltr, Ink::default(), |draw| {
                        let pixel = draw.width(StrokeWidth::Hairline);
                        assert!((pixel * pixels_per_point - 1.0).abs() < 1e-3, "{case}: the display scale is in force");
                        if solid {
                            paint_ring(draw, well, band, &style, &state, radius);
                        } else {
                            paint_ring_edges(draw, well, Some(band), &style, &state, radius);
                        }
                    });
                    pixels(&ctx, shapes, pixels_per_point, side)
                };
                let (ring, outlines) = (image(true), image(false));
                let center = (well.center().to_vec2() * pixels_per_point).floor();
                // An antialiased corner leaves a trace too faint to see in the pixel it touches.
                let clear = |image: &[[f32; 4]], x: usize, y: usize| image[y * side + x][3] < 0.02;
                // From the middle to each side: the pixels of the open middle, then those of the painted frame.
                let walk = |image: &[[f32; 4]], step: (isize, isize)| {
                    let at = |n: usize| ((center.x as isize + step.0 * n as isize) as usize, (center.y as isize + step.1 * n as isize) as usize);
                    let open = (0..).take_while(|&n| clear(image, at(n).0, at(n).1)).count();
                    let frame = (open..).take_while(|&n| !clear(image, at(n).0, at(n).1)).count();
                    (open, frame)
                };
                let sides = [(-1, 0), (1, 0), (0, -1), (0, 1)];
                let shown = sides.map(|step| walk(&ring, step));
                let outlined = sides.map(|step| walk(&outlines, step).0);
                assert!(shown.iter().all(|&(open, _)| open > 0), "{case}: the middle is open: {shown:?}");
                assert_eq!(shown.map(|(open, _)| open), outlined, "{case}: the band reaches past the outline round the middle");
                assert!(shown.iter().all(|&(_, frame)| frame == shown[0].1), "{case}: the frame is not as thick on each side: {shown:?}");
                let [left, right, up, down] = shown.map(|(open, _)| open);
                let (x, y) = (center.x as usize, center.y as usize);
                let painted = ((y + 1 - up)..(y + down)).flat_map(|y| ((x + 1 - left)..(x + right)).map(move |x| (x, y)));
                let painted: Vec<_> = painted.filter(|&(x, y)| !clear(&ring, x, y)).map(|(x, y)| (x, y, ring[y * side + x])).collect();
                assert!(painted.is_empty(), "{case}: painted pixels in the open middle: {painted:?}");
            }
        }
    }
}

/// The band reaches the tighter northwest corner and stays inside the rounder northeast corner. The outermost and
/// innermost outlines preserve the difference between those corners.
#[trial]
fn a_ring_wells_band_follows_a_corner_rounder_than_the_others() {
    let tokens = tokens(Mode::Dark, Contrast::Standard);
    let band = Srgba::rgb(0.2, 0.9, 0.2);
    let mut frames = Frames::new();
    let ctx = frames.ctx.clone();
    let style = with_cx(&ctx, &tokens, Variant::SECONDARY, ControlSize::Sm, |cx| Swatch::<()>::style(cx, Swatch::new("", band).style_key()));
    let state = StateSet::new(State::Rest, Flags::empty(), StateMix::new(0.0, 0.0, 0.0));
    let well = Rect::from_min_size(egui::pos2(4.0, 4.0), vec2(32.0, 32.0));
    let radius = egui::CornerRadius { nw: 2, ne: 15, sw: 2, se: 2 };
    let (shapes, _) = paint_frame(&mut frames, &tokens, Direction::Ltr, Ink::default(), |draw| {
        paint_ring(draw, well, band, &style, &state, radius);
    });
    let mut outlines: Vec<_> = shapes
        .iter()
        .filter_map(|shape| match shape {
            Shape::Rect(r) if r.stroke.width > 0.0 && r.stroke.color.a() > 0 && r.stroke.color != egui::Color32::from(band) => Some(r),
            _ => None,
        })
        .collect();
    outlines.sort_by(|a, b| a.rect.width().total_cmp(&b.rect.width()));
    let outermost = outlines.last().expect("the well has an outer outline");
    let innermost = outlines.first().expect("the hole has an inner outline");
    assert!(outermost.rect.width() > innermost.rect.width(), "the well and hole have separate outlines");
    for outline in [outermost, innermost] {
        assert!(outline.corner_radius.ne > outline.corner_radius.nw, "the outline keeps the rounder north-east corner: {outline:?}");
    }
    // The band alone: the strokes of its own color.
    let bands: Vec<Shape> =
        shapes.into_iter().filter(|shape| matches!(shape, Shape::Rect(r) if r.stroke.color == egui::Color32::from(band))).collect();
    let side = 40;
    let image = pixels(&ctx, bands, 1.0, side);
    let center = egui::pos2(well.right() - 15.0, well.top() + 15.0);
    let outside = (0..side * side).filter(|&n| {
        let at = egui::pos2((n % side) as f32 + 0.5, (n / side) as f32 + 0.5);
        at.x > center.x && at.y < center.y && at.distance(center) > 16.5 && image[n][3] > 0.02
    });
    assert_eq!(outside.count(), 0, "the band paints outside the well's round corner");
    assert!(image.iter().any(|pixel| pixel[3] > 0.9), "the band is drawn");
    let sample = |at: egui::Pos2| image[at.y.floor() as usize * side + at.x.floor() as usize];
    let straight = sample(well.center_top() + vec2(0.0, 2.0));
    for inset in [1.0, 2.0, 3.0] {
        let corner = sample(well.min + vec2(inset, inset));
        assert!(
            corner.iter().zip(straight).all(|(&actual, expected)| (actual - expected).abs() < 0.05),
            "the band just inside the northwest outline has the same color as its straight side: {corner:?} versus {straight:?}"
        );
    }
}

/// The lines round the open middle of a very small well stay inside its band: they cover neither the middle nor the
/// line round the well.
#[trial]
fn a_small_ring_wells_inner_lines_stay_inside_its_band() {
    let tokens = tokens(Mode::Dark, Contrast::Standard);
    let band = Srgba::rgb(0.2, 0.9, 0.2);
    let mut frames = Frames::new();
    let ctx = frames.ctx.clone();
    let style = with_cx(&ctx, &tokens, Variant::SECONDARY, ControlSize::Sm, |cx| Swatch::<()>::style(cx, Swatch::new("", band).style_key()));
    let state = StateSet::new(State::Rest, Flags::empty(), StateMix::new(0.0, 0.0, 0.0));
    for side in [3.0, 6.0, 9.0] {
        let mut ring = None;
        let (shapes, _) = paint_frame(&mut frames, &tokens, Direction::Ltr, Ink::default(), |draw| {
            let well = Rect::from_min_size(egui::pos2(4.0, 4.0), vec2(side, side));
            ring = Some(RingWell::new(draw, well));
            paint_ring_edges(draw, well, Some(band), &style, &state, egui::CornerRadius::ZERO);
        });
        let ring = ring.expect("the frame painted");
        let hole = ring.hole.expect("the well has an open middle");
        let mut lines: Vec<(Rect, Rect)> = shapes
            .into_iter()
            .map(|shape| {
                let Shape::Rect(line) = shape else { panic!("an outline is a rect: {shape:?}") };
                (line.rect, line.rect.shrink(line.stroke.width))
            })
            .collect();
        lines.sort_by(|a, b| b.0.width().total_cmp(&a.0.width()));
        for pair in lines.windows(2) {
            assert!(pair[0].1.expand(0.01).contains_rect(pair[1].0), "a {side} point well: one line covers another: {lines:?}");
        }
        let innermost = lines.last().expect("the well is outlined").1;
        assert!(innermost.expand(0.01).contains_rect(hole), "a {side} point well: {innermost:?} cuts into the middle {hole:?}");
    }
}

/// The band of a translucent color is nowhere more opaque than the color, whatever the corner's radius beside the
/// band's thickness: no part of it is painted twice.
#[trial]
fn a_translucent_ring_wells_band_is_painted_once() {
    let tokens = tokens(Mode::Dark, Contrast::Standard);
    let band = Srgba { a: 0.5, ..Srgba::rgb(0.2, 0.9, 0.2) };
    let mut frames = Frames::new();
    let ctx = frames.ctx.clone();
    let style = with_cx(&ctx, &tokens, Variant::SECONDARY, ControlSize::Sm, |cx| Swatch::<()>::style(cx, Swatch::new("", band).style_key()));
    let state = StateSet::new(State::Rest, Flags::empty(), StateMix::new(0.0, 0.0, 0.0));
    // The band of this well is 6 pixels thick.
    let well = Rect::from_min_size(egui::pos2(4.0, 4.0), vec2(20.0, 20.0));
    let radii = [0, 2, 5, 6, 8, 10].map(egui::CornerRadius::same);
    for radius in radii.into_iter().chain([egui::CornerRadius { nw: 1, ne: 2, sw: 3, se: 4 }]) {
        let (shapes, _) = paint_frame(&mut frames, &tokens, Direction::Ltr, Ink::default(), |draw| {
            paint_ring(draw, well, band, &style, &state, radius);
        });
        let bands: Vec<Shape> =
            shapes.into_iter().filter(|shape| matches!(shape, Shape::Rect(r) if r.stroke.color == egui::Color32::from(band))).collect();
        let most = pixels(&ctx, bands, 1.0, 28).iter().map(|pixel| pixel[3]).fold(0.0, f32::max);
        assert!((most - 0.5).abs() < 0.05, "corners of {radius:?}: the most opaque pixel of a half-opaque band is {most}");
    }
}

/// Moving a well at a fractional display scale preserves its band thickness, including for fractional pixel widths.
/// A well with whole pixel dimensions also preserves its opening size.
#[trial]
fn a_ring_wells_band_depends_on_its_size_not_its_position() {
    let tokens = tokens(Mode::Dark, Contrast::Standard);
    let mut frames = Frames::new();
    frames.pixels_per_point(1.25);
    paint_frame(&mut frames, &tokens, Direction::Ltr, Ink::default(), |draw| {
        let [first, moved] = [0.0, 27.0].map(|offset| {
            let well = Rect::from_min_size(egui::pos2(offset / 1.25, offset / 1.25), vec2(15.0, 15.0) / 1.25);
            RingWell::new(draw, well)
        });
        assert_eq!(first.band, moved.band, "moving the well preserves its band thickness");
        let first_hole = first.hole.expect("the first well has an open middle");
        let moved_hole = moved.hole.expect("the moved well has an open middle");
        assert!((first_hole.size() - moved_hole.size()).abs().max_elem() < 1e-3, "moving the well preserves its opening size");

        let [first, moved] = [0.0, 0.6].map(|offset| {
            let well = Rect::from_min_size(egui::pos2(offset / 1.25, offset / 1.25), vec2(14.6, 20.0) / 1.25);
            RingWell::new(draw, well)
        });
        assert_eq!(first.band, moved.band, "moving a well with a fractional pixel width preserves its band thickness");
    });
}

/// A well too small for an open middle reports no hole and paints its band color with no negative-size rects.
#[trial]
fn a_ring_well_of_two_pixels_has_no_open_middle() {
    let tokens = tokens(Mode::Dark, Contrast::Standard);
    let band = Srgba::rgb(0.2, 0.9, 0.2);
    let mut frames = Frames::new();
    let style = with_cx(&frames.ctx, &tokens, Variant::SECONDARY, ControlSize::Sm, |cx| Swatch::<()>::style(cx, Swatch::new("", band).style_key()));
    let state = StateSet::new(State::Rest, Flags::empty(), StateMix::new(0.0, 0.0, 0.0));
    let mut rings = Vec::new();
    paint_frame(&mut frames, &tokens, Direction::Ltr, Ink::default(), |draw| {
        rings = [1.0, 2.0, 3.0].map(|side| RingWell::new(draw, Rect::from_min_size(egui::Pos2::ZERO, vec2(side, side)))).to_vec();
    });
    assert!(rings[0].hole.is_none() && rings[1].hole.is_none(), "one or two pixels hold only the band: {rings:?}");
    let hole = rings[2].hole.expect("three pixels hold a band and a middle");
    assert!(rings[2].well.contains_rect(hole) && hole.left() - rings[2].well.left() == rings[2].band, "{rings:?}");
    assert!(rings.iter().all(|ring| ring.band >= 1.0), "the band is at least a pixel: {rings:?}");
    for ring in &rings[..2] {
        let (shapes, _) = paint_frame(&mut frames, &tokens, Direction::Ltr, Ink::default(), |draw| {
            paint_ring(draw, ring.well, band, &style, &state, egui::CornerRadius::ZERO);
        });
        let rects: Vec<_> = flat(shapes)
            .into_iter()
            .filter_map(|shape| match shape {
                Shape::Rect(rect) => Some(rect),
                _ => None,
            })
            .collect();
        assert!(rects.iter().all(|rect| rect.rect.width() >= 0.0 && rect.rect.height() >= 0.0), "{ring:?}: no painted rect has a negative size");
        assert!(
            rects.iter().any(|rect| {
                rect.fill == egui::Color32::from(band) || (rect.stroke.width > 0.0 && rect.stroke.color == egui::Color32::from(band))
            }),
            "{ring:?}: the band color is painted"
        );
    }
}

/// A mixed well and a mixed ring given a part of themselves for the mark keep it inside that part, and a ring inside its
/// open middle too. The very small ring has no open middle and shows the mark as a filled well does. A part with no area
/// shows no mark.
#[trial]
fn a_mixed_wells_mark_stays_in_the_room_it_is_given() {
    let tokens = tokens(Mode::Dark, Contrast::Standard);
    let mut frames = Frames::new();
    let style =
        with_cx(&frames.ctx, &tokens, Variant::SECONDARY, ControlSize::Sm, |cx| Swatch::<()>::style(cx, Swatch::new("", Srgba::BLACK).style_key()));
    let state = StateSet::new(State::Rest, Flags::empty(), StateMix::new(0.0, 0.0, 0.0));
    let square = egui::CornerRadius::ZERO;
    for mark in [MixedMark::Dash, MixedMark::Question, MixedMark::QuestionOnWhite] {
        for (side, ring) in [(20.0, false), (20.0, true), (2.0, true)] {
            let well = Rect::from_min_size(egui::pos2(4.0, 4.0), vec2(side, side));
            let strip = Rect::from_min_max(egui::pos2(well.center().x, well.top()), well.max);
            for room in [strip, Rect::from_min_max(well.max, well.max)] {
                let mut inside = room;
                let (shapes, _) = paint_frame(&mut frames, &tokens, Direction::Ltr, Ink::default(), |draw| {
                    if ring {
                        inside = RingWell::new(draw, well).hole.map_or(room, |hole| hole.intersect(room));
                        paint_mixed_ring_in(draw, well, mark, room, &style, &state, square);
                    } else {
                        draw.mixed_well_in(well, square, mark, room);
                    }
                });
                let marks: Vec<Rect> = flat(shapes)
                    .iter()
                    .filter_map(|shape| match shape {
                        Shape::Text(text) => Some(text.galley.mesh_bounds.translate(text.pos.to_vec2())),
                        Shape::Path(path) => Some(Rect::from_points(&path.points).expand2(vec2(0.0, path.stroke.width / 2.0))),
                        _ => None,
                    })
                    .collect();
                let case = format!("{mark:?}, {side} points, ring {ring}, in {inside:?}");
                if room == strip {
                    assert_eq!(marks.len(), 1, "{case}: one mark: {marks:?}");
                    // A glyph takes a pixel at least. In the very small ring `Draw::mark_within` cuts the question mark to
                    // the pixels of the room with a clip rect, which these shapes do not carry.
                    let whole = side > 2.0 || mark == MixedMark::Dash;
                    assert!(!whole || inside.expand(0.01).contains_rect(marks[0]), "{case}: the mark {:?} is inside", marks[0]);
                } else {
                    assert!(marks.is_empty(), "{case}: no mark: {marks:?}");
                }
            }
        }
    }
}

/// A mark painted in a rect with room to spare keeps the size its run asks for, in the middle of the rect.
#[trial]
fn a_mark_with_room_to_spare_keeps_the_size_of_its_run() {
    let tokens = tokens(Mode::Dark, Contrast::Standard);
    let mut frames = Frames::new();
    let room = Rect::from_min_size(egui::pos2(4.0, 4.0), vec2(80.0, 80.0));
    let [plain, large] = [1.0, 2.0].map(|scale| {
        let (shapes, _) = paint_frame(&mut frames, &tokens, Direction::Ltr, Ink::default(), |draw| {
            draw.mark_within(&TextRun::new("?").size_scale(scale), room);
        });
        let mark = flat(shapes).into_iter().find_map(|shape| match shape {
            Shape::Text(text) => Some(text.galley.mesh_bounds.translate(text.pos.to_vec2())),
            _ => None,
        });
        mark.expect("the mark")
    });
    assert!(large.height() > plain.height() * 1.5, "twice the size asked for: {large:?} against {plain:?}");
    assert!([plain, large].iter().all(|mark| mark.center().distance(room.center()) < 1.0), "in the middle: {plain:?} {large:?}");
}

/// The name of a well in a failure message, and the swatch that shows it.
type MarkedWell = (&'static str, fn() -> Swatch);

/// The wells the corner marks are checked on: a control-high well and a table's cell in each shape, and a dot.
const MARKED_WELLS: [MarkedWell; 7] = [
    ("square well", || black_well(SwatchShape::Square)),
    ("square cell", || black_well(SwatchShape::Square).cell()),
    ("round well", || black_well(SwatchShape::Round)),
    ("round cell", || black_well(SwatchShape::Round).cell()),
    ("hexagon well", || black_well(SwatchShape::Hexagon)),
    ("hexagon cell", || black_well(SwatchShape::Hexagon).cell()),
    ("dot", || black_well(SwatchShape::Square).dot()),
];

/// A black well, on which the contrasting ink of the kind and inverted marks is white.
fn black_well(shape: SwatchShape) -> Swatch {
    Swatch::new("Marked", Srgba::BLACK).shape(shape)
}

/// The pixels along a side of the square frame `marked` paints, and the pixels along a point.
const MARKED_SIDE: usize = 160;
const MARKED_SCALE: f32 = 2.0;

/// The rect of the swatch of `show` with `marks`, and the pixels its frame paints.
fn marked(show: fn() -> Swatch, marks: CellMarks, direction: Direction) -> (Rect, Vec<[f32; 4]>) {
    let mut fixture = Fixture::new(move |ui| {
        craft_ui::testing::show_as_only_item(ui, show().marks(marks));
    });
    fixture.pixels_per_point(MARKED_SCALE).direction(direction).room(vec2(80.0, 80.0)).settle();
    let rect = fixture.by_label("Marked").expect("the swatch").rect;
    let shapes = fixture.frame_shapes();
    (rect, pixels(fixture.ctx(), shapes, MARKED_SCALE, MARKED_SIDE))
}

/// Whether the two colors differ clearly, more than the faint edge of an antialiased shape.
fn differs(a: [f32; 4], b: [f32; 4]) -> bool {
    a.iter().zip(b).any(|(a, b)| (a - b).abs() > 0.25)
}

/// Every combination of the source, inverted, global and spot marks. The source color is white, the ink of the others
/// on a black well.
fn mark_combinations() -> Vec<CellMarks> {
    let mut out = Vec::new();
    for kind in [CellMarks::default(), CellMarks::default().global(true), CellMarks::default().spot(true)] {
        for inverted in [false, true] {
            let marks = kind.inverted(inverted);
            out.extend([marks, marks.source(Srgba::WHITE)]);
        }
    }
    out
}

/// No mark of a round, hexagon or bar well or of a dot paints outside the well's outline, alone or with the others,
/// in either direction: the panel round the well stays as an unmarked swatch leaves it.
#[trial]
fn the_marks_of_a_shaped_well_stay_inside_its_outline() {
    let dot = tokens(Mode::Dark, Contrast::Standard).size.icon.sm;
    let mut spilled = Vec::new();
    let bar: MarkedWell = ("bar", || black_well(SwatchShape::Bar));
    for (name, show) in MARKED_WELLS.into_iter().chain([bar]).filter(|(name, _)| !name.starts_with("square")) {
        for direction in [Direction::Ltr, Direction::Rtl] {
            let (cell, plain) = marked(show, CellMarks::default(), direction);
            let well = if name == "dot" { Rect::from_center_size(cell.center(), vec2(dot, dot)) } else { cell };
            // How far `at` lies outside the outline of the well, in points.
            let outside = |at: egui::Pos2| {
                let from = (at - well.center()).abs();
                if name.starts_with("hexagon") {
                    let slant = vec2(well.height() / 4.0, well.width() / 2.0).normalized();
                    (from.x - well.width() / 2.0).max(slant.dot(from - vec2(0.0, well.height() / 2.0)))
                } else if name == "bar" {
                    (from - well.size() / 2.0).max_elem()
                } else {
                    from.length() - well.width() / 2.0
                }
            };
            let single = [CellMarks::default().locked(true), CellMarks::default().transparent(true), CellMarks::default().web_safe(true)];
            for marks in mark_combinations().into_iter().chain(single) {
                let (_, image) = marked(show, marks, direction);
                let count = (0..MARKED_SIDE * MARKED_SIDE)
                    .filter(|&n| differs(image[n], plain[n]))
                    .filter(|&n| outside((vec2((n % MARKED_SIDE) as f32 + 0.5, (n / MARKED_SIDE) as f32 + 0.5) / MARKED_SCALE).to_pos2()) > 0.5)
                    .count();
                if count > 0 {
                    spilled.push(format!("{name} {direction:?} {marks:?}: {count} pixels"));
                }
            }
        }
    }
    assert!(spilled.is_empty(), "marks painted outside the well:\n{}", spilled.join("\n"));
}

/// Each combination of the source, inverted, global and spot marks looks different from every other on every well,
/// small cells included, when all of them share one ink.
#[trial]
fn every_combination_of_corner_marks_looks_different() {
    let mut same = Vec::new();
    for (name, show) in MARKED_WELLS {
        for direction in [Direction::Ltr, Direction::Rtl] {
            let shown: Vec<_> = mark_combinations().into_iter().map(|marks| (marks, marked(show, marks, direction).1)).collect();
            for (n, (first, a)) in shown.iter().enumerate() {
                for (second, b) in &shown[n + 1..] {
                    let count = a.iter().zip(b).filter(|(a, b)| differs(**a, **b)).count();
                    // The smallest difference is the dot of a spot mark, about one point across.
                    if count < 3 {
                        same.push(format!("{name} {direction:?}: {first:?} and {second:?} differ in {count} pixels"));
                    }
                }
            }
        }
    }
    assert!(same.is_empty(), "marks that cannot be told apart:\n{}", same.join("\n"));
}

/// The kind, source and inverted marks of a square well each keep their own corner: one at a time they sit at the
/// well's end corners, and beside a source mark the kind moves to the bottom start corner.
#[trial]
fn the_kind_mark_moves_to_the_free_corner_beside_a_source_mark() {
    for (name, show) in MARKED_WELLS.into_iter().filter(|(name, _)| name.starts_with("square")) {
        for direction in [Direction::Ltr, Direction::Rtl] {
            // The bounds of what `marks` change on the well, its x measured from the start edge.
            let bounds = |marks: CellMarks, base: CellMarks| {
                let (well, plain) = marked(show, base, direction);
                let (_, image) = marked(show, marks, direction);
                (0..MARKED_SIDE * MARKED_SIDE)
                    .filter(|&n| differs(image[n], plain[n]))
                    .map(|n| {
                        let at = (vec2((n % MARKED_SIDE) as f32 + 0.5, (n / MARKED_SIDE) as f32 + 0.5) / MARKED_SCALE).to_pos2();
                        let x = if direction == Direction::Rtl { well.right() - at.x } else { at.x - well.left() };
                        vec2(x / well.width(), (at.y - well.top()) / well.height()).to_pos2()
                    })
                    .fold(Rect::NOTHING, |bounds, at| bounds.union(Rect::from_pos(at)))
            };
            let plain = CellMarks::default();
            let source = plain.source(Srgba::WHITE);
            for kind in [plain.global(true), plain.spot(true)] {
                let alone = bounds(kind, plain);
                assert!(alone.min.x > 0.6 && alone.min.y > 0.6, "{name} {direction:?}: the kind alone is at the bottom end corner: {alone:?}");
                let beside = bounds(kind.source(Srgba::WHITE), plain.source(Srgba::WHITE));
                assert!(beside.min.x < 0.2 && beside.max.y > 0.8, "{name} {direction:?}: beside a source it is at the start: {beside:?}");
                // The locked square leaves the bottom half to the kind and source marks.
                let pair = kind.source(Srgba::WHITE);
                let locked = bounds(pair.locked(true), pair);
                assert!(
                    locked.min.x < 0.1 && locked.min.y < 0.1 && locked.max.y < 0.55,
                    "{name} {direction:?}: the locked mark is clear of the kind: {locked:?}"
                );
            }
            let alone = bounds(source, plain);
            assert!(alone.max.x > 0.9 && alone.max.y > 0.9, "{name} {direction:?}: the source is at the bottom end corner: {alone:?}");
            let inverted = bounds(plain.inverted(true), plain);
            assert!(inverted.max.x > 0.9 && inverted.min.y < 0.1, "{name} {direction:?}: the inverted mark is at the top end corner: {inverted:?}");
        }
    }
}

/// The description a host gives a swatch is read before the words of its marks.
#[trial]
fn a_marked_swatch_keeps_its_hosts_description() {
    let cases = [
        ("Kind", None, CellMarks::default().global(true), "Global"),
        ("Empty", Some(""), CellMarks::default().global(true), "Global"),
        ("Global", Some("Used by 3 objects"), CellMarks::default().global(true), "Used by 3 objects. Global"),
        ("Sentence", Some("Used by 3 objects."), CellMarks::default().spot(true), "Used by 3 objects. Spot"),
        ("Inverted", Some("Used by 3 objects"), CellMarks::default().inverted(true), "Used by 3 objects. Inverted"),
        ("Both", Some("Used by 3 objects"), CellMarks::default().spot(true).inverted(true), "Used by 3 objects. Spot, Inverted"),
        ("Plain", Some("Used by 3 objects"), CellMarks::default(), "Used by 3 objects"),
    ];
    let mut fixture = Fixture::new(move |ui| {
        Row::new().show(ui, |ui, _| {
            for (name, host, marks, _) in cases {
                let swatch = Swatch::new(name, Srgba::BLACK).marks(marks);
                match host {
                    Some(host) => swatch.description(host).show(ui),
                    None => swatch.show(ui),
                };
            }
        });
    });
    fixture.room(vec2(400.0, 100.0)).settle();
    for (name, _, _, read) in cases {
        let node = fixture.by_label(name).expect("the swatch").node;
        assert_eq!(fixture.tree().description_of(node), Some(read), "{name}");
    }
}

/// The outline of a ring swatch ends at the edges of the swatch's cell on every side, at a scale where the line is not
/// a whole number of pixels wide.
#[trial]
fn a_ring_swatch_fills_its_cell_evenly() {
    let mut fixture = Fixture::new(|ui| {
        Swatch::new("Ring", Srgba::rgb(0.2, 0.4, 0.8)).stroke().show(ui);
    });
    fixture.pixels_per_point(1.5).room(vec2(100.0, 100.0)).settle();
    let cell = fixture.by_label("Ring").expect("the swatch").rect;
    let outline = flat(fixture.frame_shapes())
        .into_iter()
        .filter_map(|shape| match shape {
            Shape::Rect(r) if r.stroke.width > 0.0 && r.stroke.color.a() > 0 => Some(r.rect),
            _ => None,
        })
        .reduce(Rect::union)
        .expect("the ring's outlines");
    let snapped = cell.round_to_pixels(1.5);
    assert!((outline.min - snapped.min).length() < 0.01 && (outline.max - snapped.max).length() < 0.01, "{outline:?} fills {snapped:?}");
}

/// At low display scales, rounding a corner can leave it nonzero after a stroke. The band still reaches its inner
/// edge on every side, with no paint in the hole and no extra opacity from overlapping strokes.
#[trial]
fn a_ring_wells_band_is_complete_below_one_pixel_per_point() {
    let tokens = tokens(Mode::Dark, Contrast::Standard);
    let band = Srgba { a: 0.5, ..Srgba::rgb(0.2, 0.9, 0.2) };
    let state = StateSet::new(State::Rest, Flags::empty(), StateMix::new(0.0, 0.0, 0.0));
    for scale in [0.5, 0.8, 1.0, 1.25, 2.0] {
        let mut frames = Frames::new();
        frames.pixels_per_point(scale);
        let ctx = frames.ctx.clone();
        let style = with_cx(&ctx, &tokens, Variant::SECONDARY, ControlSize::Sm, |cx| Swatch::<()>::style(cx, Swatch::new("", band).style_key()));
        let radii = [egui::CornerRadius::ZERO, egui::CornerRadius::same(3), egui::CornerRadius { nw: 3, ne: 6, sw: 9, se: 12 }];
        for radius in radii {
            let mut ring = None;
            let (shapes, _) = paint_frame(&mut frames, &tokens, Direction::Ltr, Ink::default(), |draw| {
                let well = Rect::from_min_size(egui::pos2(8.0, 8.0), vec2(64.0, 64.0));
                ring = Some(RingWell::new(draw, well));
                paint_ring(draw, well, band, &style, &state, radius);
            });
            let ring = ring.expect("the frame painted");
            let bands = shapes.into_iter().filter(|shape| matches!(shape, Shape::Rect(r) if r.stroke.color == egui::Color32::from(band))).collect();
            let side = (80.0 * scale).ceil() as usize;
            let image = pixels(&ctx, bands, scale, side);
            let hole = ring.hole.expect("the large well has a hole");
            let center = (ring.well.center().to_vec2() * scale).floor();
            let [left, top, right, bottom] =
                [ring.well.left(), ring.well.top(), ring.well.right(), ring.well.bottom()].map(|v| (v * scale).round() as usize);
            let thickness = (ring.band * scale).round() as usize;
            for inset in 1..thickness {
                let samples = [
                    (left + inset, center.y as usize),
                    (right - 1 - inset, center.y as usize),
                    (center.x as usize, top + inset),
                    (center.x as usize, bottom - 1 - inset),
                ];
                for (x, y) in samples {
                    let alpha = image[y * side + x][3];
                    assert!(
                        (alpha - 0.5).abs() < 0.05,
                        "scale {scale}, corners {radius:?}, inset {inset}: the full band is painted once, alpha {alpha}"
                    );
                }
            }
            let at = (hole.center().to_vec2() * scale).floor();
            assert!(image[at.y as usize * side + at.x as usize][3] < 0.02, "scale {scale}, corners {radius:?}: the middle stays clear");
        }
    }
}
