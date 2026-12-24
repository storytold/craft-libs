//! The faces of a tile with nothing in its picture area (`Tile::empty_face`): a dashed edge with no fill for something
//! not made yet, and a well with a thin edge for a picture that is waited for.

use craft_behavior::IconId;
use craft_theme::{Contrast, Mode, Rgba, ThemeId, contrast_ratio, non_text_contrast_min};
use craft_ui::contract::{Props as _, Show as _};
use craft_ui::display::{EmptyFace, Picture};
use craft_ui::list::ThumbAspect;
use craft_ui::primitives::IconSpec;
use craft_ui::runtime::env::Env;
use craft_ui::testing::layout::in_region;
use craft_ui::testing::{Fixture, trial};
use craft_ui::tile_grid::{PictureEdge, Tile, TileActionPlace};
use egui::epaint::RectShape;
use egui::{Color32, Rect, Shape, pos2, vec2};
use std::cell::Cell;
use std::rc::Rc;

/// What a tile paints: its rects that show, the ends of its line segments, and its picture area, where a painter with
/// no empty face draws.
struct Painted {
    rects: Vec<RectShape>,
    dashes: Vec<[egui::Pos2; 2]>,
    picture: Rect,
    sunken: Color32,
}

impl Painted {
    /// The fills inside the picture area.
    fn wells(&self) -> Vec<Color32> {
        let inside = |rect: &&RectShape| rect.fill.a() > 0 && self.picture.expand(0.5).contains_rect(rect.rect) && rect.rect.area() > 100.0;
        self.rects.iter().filter(inside).map(|rect| rect.fill).collect()
    }

    /// The edges stroked along the picture area.
    fn edges(&self) -> usize {
        let along = |rect: &&RectShape| {
            rect.stroke.width > 0.0
                && rect.stroke.color.a() > 0
                && rect.rect.contains_rect(self.picture.shrink(2.0))
                && self.picture.expand(2.0).contains_rect(rect.rect)
        };
        self.rects.iter().filter(along).count()
    }
}

fn fixture(tile: impl Fn() -> Tile<'static> + 'static, sunken: &Rc<Cell<Color32>>) -> Fixture {
    let sunken = Rc::clone(sunken);
    Fixture::new(move |ui| {
        let [r, g, b, a] = Env::of(ui).tokens.color.surface.sunken.0;
        sunken.set(Color32::from_rgba_unmultiplied(r, g, b, a));
        in_region(ui, Rect::from_min_size(pos2(20.0, 20.0), vec2(120.0, 200.0)), |ui| {
            tile().show(ui);
        });
    })
}

fn shapes(mut fixture: Fixture) -> Vec<Shape> {
    fixture.settle();
    fixture.frame_shapes()
}

/// Paints `tile` with `face`, at `ppp` pixels per point.
fn painted(tile: impl Fn() -> Tile<'static> + Copy + 'static, face: EmptyFace, ppp: f32) -> Painted {
    let sunken = Rc::new(Cell::new(Color32::TRANSPARENT));
    let area = Rc::new(Cell::new(Rect::NOTHING));
    let seen = Rc::clone(&area);
    let mut plain = fixture(
        move || {
            tile().thumb(ThumbAspect::SQUARE, {
                let seen = Rc::clone(&seen);
                move |_, rect| seen.set(rect)
            })
        },
        &sunken,
    );
    plain.pixels_per_point(ppp).settle();
    let mut shown = fixture(move || tile().empty_face(face), &sunken);
    shown.pixels_per_point(ppp);
    let shapes = shapes(shown);
    let rects = shapes.iter().filter_map(|shape| if let Shape::Rect(rect) = shape { Some(rect.clone()) } else { None }).collect();
    let dashes = shapes.iter().filter_map(|shape| if let Shape::LineSegment { points, .. } = shape { Some(*points) } else { None }).collect();
    Painted { rects, dashes, picture: area.get(), sunken: sunken.get() }
}

/// An unmade tile shows a dashed edge along all four sides of its picture area, inside it, and no fill, at interface
/// scales 1 and 2 alike.
#[trial]
fn an_unmade_tile_has_a_dashed_edge_and_no_fill() {
    for ppp in [1.0, 2.0] {
        let tile = painted(|| Tile::new("Q"), EmptyFace::Unmade, ppp);
        let picture = tile.picture;
        assert!(picture.is_positive(), "the tile has a picture area");
        assert!(tile.wells().is_empty(), "scale {ppp}: no fill in the picture area: {:?}", tile.wells());
        assert!(tile.dashes.iter().flatten().all(|end| picture.expand(0.1).contains(*end)), "scale {ppp}: the dashes stay inside {picture:?}");
        let near = |side: Rect| tile.dashes.iter().filter(|ends| ends.iter().all(|end| side.contains(*end))).count();
        let sides = [
            Rect::from_min_max(picture.min, pos2(picture.right(), picture.top() + 2.0)),
            Rect::from_min_max(pos2(picture.left(), picture.bottom() - 2.0), picture.max),
            Rect::from_min_max(picture.min, pos2(picture.left() + 2.0, picture.bottom())),
            Rect::from_min_max(pos2(picture.right() - 2.0, picture.top()), picture.max),
        ];
        for side in sides {
            assert!(near(side) > 1, "scale {ppp}: more than one dash along {side:?}: {:?}", tile.dashes);
        }
    }
}

/// A waiting tile shows the sunken well with an edge and no dashes; the tile without a face has the well and no edge.
#[trial]
fn a_waiting_tile_has_a_well_with_an_edge() {
    let waiting = painted(|| Tile::new("Poster"), EmptyFace::Waiting, 1.0);
    assert_eq!((waiting.wells(), waiting.edges(), waiting.dashes.len()), (vec![waiting.sunken], 1, 0));
    let plain = painted(|| Tile::new("Poster"), EmptyFace::None, 1.0);
    assert_eq!((plain.wells(), plain.edges(), plain.dashes.len()), (vec![plain.sunken], 0, 0));
}

/// A face has the one edge it draws itself where the tile frames its pictures, in the corner layout, in the band
/// layout and on a card.
#[trial]
fn a_waiting_face_has_one_edge_on_tiles_that_frame_their_pictures() {
    let framed: fn() -> Tile<'static> = || Tile::new("Page 1").picture_edge(PictureEdge::Framed);
    let band: fn() -> Tile<'static> = || Tile::new("Page 1").picture_edge(PictureEdge::Framed).action_place(TileActionPlace::Band);
    let card: fn() -> Tile<'static> = || Tile::new("Poster").card();
    for (name, tile) in [("framed", framed), ("band", band), ("card", card)] {
        let shown = painted(tile, EmptyFace::Waiting, 1.0);
        assert_eq!(shown.edges(), 1, "{name}: {:?} round {:?}", shown.rects, shown.picture);
    }
}

/// The selection of a band tile shows through the picture area of a waiting one: the face adds no well over it.
#[trial]
fn a_waiting_band_tile_keeps_its_selection_behind_the_picture_area() {
    let tile = || Tile::new("Page 1").action_place(TileActionPlace::Band).selected(true);
    let waiting = painted(tile, EmptyFace::Waiting, 1.0);
    let covers = waiting.rects.iter().any(|rect| rect.fill.a() > 0 && rect.rect.contains_rect(waiting.picture));
    assert!(covers, "the selection fills the tile: {:?}", waiting.rects);
    assert_eq!(waiting.wells(), Vec::<Color32>::new(), "no fill over the selection");
}

/// The edge of a face on a selected band tile, and on a selected card with a flat thumbnail, stands out from the
/// selection behind it, in a theme with a dark selection on light panels.
#[trial]
fn a_faces_edge_stands_out_from_the_selection_behind_it() {
    let tiles: [fn() -> Tile<'static>; 2] =
        [|| Tile::new("Page 1").action_place(TileActionPlace::Band), || Tile::new("Page 1").card().flat_thumbnail()];
    for (contrast, tile) in [Contrast::Standard, Contrast::High].into_iter().flat_map(|contrast| tiles.map(|tile| (contrast, tile))) {
        let selection = Rc::new(Cell::new(Rgba::TRANSPARENT));
        let seen = Rc::clone(&selection);
        let mut fixture = Fixture::new(move |ui| {
            seen.set(Env::of(ui).tokens.color.state.selected);
            tile().selected(true).empty_face(EmptyFace::Unmade).show(ui);
        });
        fixture.theme_id(ThemeId::parse("craft.classic").expect("a theme id")).theme(Mode::Light, contrast).settle();
        let shapes = fixture.frame_shapes();
        let color = shapes.iter().find_map(|shape| match shape {
            Shape::LineSegment { stroke, .. } => Some(stroke.color.to_array()),
            _ => None,
        });
        let ratio = contrast_ratio(Rgba(color.expect("the face has a dashed edge")), selection.get());
        assert!(ratio >= non_text_contrast_min(contrast), "{contrast:?}: {color:?} on {:?} is {ratio}", selection.get());
    }
}

/// While a selected card with a flat thumbnail is held down it shows the pressed fill in place of the selection's, and
/// the face's edge stands out from that one.
#[trial]
fn a_faces_edge_stands_out_from_the_fill_of_a_pressed_card() {
    let pressed = Rc::new(Cell::new(Rgba::TRANSPARENT));
    let seen = Rc::clone(&pressed);
    let mut fixture = Fixture::new(move |ui| {
        seen.set(Env::of(ui).tokens.color.state.pressed);
        Tile::new("Page 1").card().flat_thumbnail().selected(true).empty_face(EmptyFace::Unmade).show(ui);
    });
    fixture.theme_id(ThemeId::parse("craft.classic").expect("a theme id")).theme(Mode::Light, Contrast::High);
    fixture.motion(craft_behavior::MotionMode::Off).settle();
    let card = fixture.by_label("Page 1").expect("the card shows");
    fixture.press(&card);
    let shapes = fixture.frame_shapes();
    let [r, g, b, a] = pressed.get().0;
    let fill = Color32::from_rgba_unmultiplied(r, g, b, a);
    assert!(shapes.iter().any(|shape| matches!(shape, Shape::Rect(rect) if rect.fill == fill)), "the card shows the pressed fill {fill:?}");
    let color = shapes.iter().find_map(|shape| match shape {
        Shape::LineSegment { stroke, .. } => Some(stroke.color.to_array()),
        _ => None,
    });
    let ratio = contrast_ratio(Rgba(color.expect("the face has a dashed edge")), pressed.get());
    assert!(ratio >= non_text_contrast_min(Contrast::High), "{color:?} on {:?} is {ratio}", pressed.get());
}

/// On a selected filled tile the edge of a waiting face stands out from the face's own well, which covers the
/// selection.
#[trial]
fn a_waiting_faces_edge_stands_out_from_its_well_on_a_selected_filled_tile() {
    let well = Rc::new(Cell::new(Rgba::TRANSPARENT));
    let seen = Rc::clone(&well);
    let mut fixture = Fixture::new(move |ui| {
        seen.set(Env::of(ui).tokens.color.surface.sunken);
        Tile::new("Page 1").picture_edge(PictureEdge::Fill).selected(true).empty_face(EmptyFace::Waiting).show(ui);
    });
    fixture.theme_id(ThemeId::parse("craft.classic").expect("a theme id")).theme(Mode::Light, Contrast::High).settle();
    let edges: Vec<Rgba> = fixture
        .frame_shapes()
        .iter()
        .filter_map(|shape| match shape {
            Shape::Rect(rect) if rect.stroke.width > 0.0 && rect.stroke.color.a() > 0 => Some(Rgba(rect.stroke.color.to_array())),
            _ => None,
        })
        .collect();
    let stands_out = |edge: &Rgba| contrast_ratio(*edge, well.get()) >= non_text_contrast_min(Contrast::High);
    assert!(!edges.is_empty() && edges.iter().all(stands_out), "{edges:?} on {:?}", well.get());
}

/// In high contrast the edge of a waiting face stands out from a panel, a card and a well by the non-text minimum.
#[trial]
fn a_faces_edge_stands_out_in_high_contrast() {
    for mode in [Mode::Light, Mode::Dark] {
        let grounds = Rc::new(Cell::new([Rgba::TRANSPARENT; 3]));
        let seen = Rc::clone(&grounds);
        let mut fixture = Fixture::new(move |ui| {
            let surface = Env::of(ui).tokens.color.surface;
            seen.set([surface.panel, surface.raised, surface.sunken]);
            Picture::painter("Poster", ThumbAspect::SQUARE, |_, _| {}).empty_face(EmptyFace::Waiting).show(ui);
        });
        fixture.theme(mode, Contrast::High).settle();
        let shapes = fixture.frame_shapes();
        let color = shapes.iter().find_map(|shape| match shape {
            Shape::Rect(rect) if rect.stroke.width > 0.0 && rect.stroke.color.a() > 0 => Some(rect.stroke.color.to_array()),
            _ => None,
        });
        let edge = Rgba(color.expect("the face has an edge"));
        for ground in grounds.get() {
            let ratio = contrast_ratio(edge, ground);
            assert!(ratio >= non_text_contrast_min(Contrast::High), "{mode:?}: {edge:?} on {ground:?} is {ratio}");
        }
    }
}

/// While a face shows, the tile's painter is not called; it draws once the face is gone.
#[trial]
fn a_face_stands_in_for_the_tiles_painter() {
    for (face, drawn) in [(EmptyFace::Unmade, false), (EmptyFace::Waiting, false), (EmptyFace::None, true)] {
        let called = Rc::new(Cell::new(false));
        let seen = Rc::clone(&called);
        let mut fixture = Fixture::new(move |ui| {
            let seen = Rc::clone(&seen);
            Tile::new("Poster").thumb(ThumbAspect::SQUARE, move |_, _| seen.set(true)).empty_face(face).show(ui);
        });
        fixture.settle();
        assert_eq!(called.get(), drawn, "{face:?}");
    }
}

/// A summary card draws no empty face, so its letter and its icon look the same with one set as without.
#[trial]
fn a_summary_card_keeps_its_letter_and_icon_whatever_the_empty_face() {
    let shown = |tile: fn() -> Tile<'static>, face: EmptyFace| {
        let mut fixture = Fixture::new(move |ui| {
            tile().card().summary_action("Use now").empty_face(face).show(ui);
        });
        fixture.settle();
        let shapes = fixture.frame_shapes();
        assert!(!shapes.iter().any(|shape| matches!(shape, Shape::LineSegment { .. })), "{face:?}: no dashed edge");
        shapes
    };
    let letter: fn() -> Tile<'static> = || Tile::new("Letter").glyph("Q");
    let icon: fn() -> Tile<'static> = || Tile::new("Letter").icon(IconSpec::svg(IconId::new("folder")));
    for (name, tile) in [("letter", letter), ("icon", icon)] {
        assert_eq!(shown(tile, EmptyFace::Unmade), shown(tile, EmptyFace::None), "{name}");
    }
}

/// An unmade letter is smaller than a drawn one in light, dark and high contrast, and in another ink at the standard
/// contrast; selected, it reads in the ink of a drawn one.
#[trial]
fn an_unmade_letter_is_quieter_than_a_drawn_one() {
    let letter = |face: EmptyFace, selected: bool, mode: Mode, contrast: Contrast| {
        let mut fixture = Fixture::new(move |ui| {
            Tile::new("Letter").glyph("Q").empty_face(face).selected(selected).show(ui);
        });
        fixture.theme(mode, contrast).settle();
        let shapes = fixture.frame_shapes();
        let letter = shapes.iter().find_map(|shape| match shape {
            Shape::Text(text) if text.galley.job.text == "Q" => text.galley.job.sections.first(),
            _ => None,
        });
        let format = &letter.expect("the letter is painted").format;
        (format.font_id.size, format.color)
    };
    for (mode, contrast) in [(Mode::Light, Contrast::Standard), (Mode::Dark, Contrast::Standard), (Mode::Dark, Contrast::High)] {
        let (drawn, unmade) = (letter(EmptyFace::None, false, mode, contrast), letter(EmptyFace::Unmade, false, mode, contrast));
        assert!(unmade.0 < drawn.0, "{mode:?} {contrast:?}: smaller type: {unmade:?} against {drawn:?}");
        // High contrast may give the faint ink the color of the normal one; the size still tells the two apart.
        if contrast == Contrast::Standard {
            assert_ne!(unmade.1, drawn.1, "{mode:?}: another ink");
        }
        let selected = letter(EmptyFace::Unmade, true, mode, contrast);
        assert_eq!(selected.1, letter(EmptyFace::None, true, mode, contrast).1, "{mode:?} {contrast:?}: the selected ink");
    }
}
