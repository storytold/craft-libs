//! The in-ribbon gallery: its tile count follows the group's level, and its stepping stays in range.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use craft_behavior::IconId;
use craft_menu::{Gallery, GalleryFace, GalleryItem, GroupLevel, Ribbon, RibbonGroup, RibbonTab};
use craft_ui::buttons::{IconButton, RibbonLook};
use craft_ui::contract::{Bind, Gap, Props as _, Show as _, ShowContainer as _};
use craft_ui::display::PictureStyle;
use craft_ui::layout_components::Stack;
use craft_ui::list::{ThumbAspect, ThumbSize};
use craft_ui::primitives::ContentPainterCx;
use craft_ui::runtime::env::{Label, with_env};
use craft_ui::style::Adjust;
use craft_ui::testing::{Fixture, trial};
use craft_ui::tile_grid::CaptionPlace;
use egui::Rect;

/// The tiles of a gallery over `items`, six at the full level and three at the compact one: which of the first
/// `of` tiles show, by their labels.
fn shown(fixture: &Fixture, of: usize) -> Vec<usize> {
    (0..of).filter(|at| fixture.by_label(&format!("Tile {at}")).is_some()).collect()
}

#[trial]
fn the_tile_count_follows_the_group_level_and_stepping_stays_in_range_when_the_items_change() {
    let level = Rc::new(Cell::new(GroupLevel::Full));
    let count = Rc::new(Cell::new(10_usize));
    let picks = Rc::new(RefCell::new(Vec::<usize>::new()));
    let mut fixture = {
        let (level, count, picks) = (Rc::clone(&level), Rc::clone(&count), Rc::clone(&picks));
        Fixture::new(move |ui| {
            let paint = |_: &ContentPainterCx, _: Rect| {};
            let items: Vec<GalleryItem<'_, usize>> = (0..count.get())
                .map(|at| GalleryItem { key: at, label: Label::from(format!("Tile {at}")), face: GalleryFace::Paint(&paint) })
                .collect();
            let at_level = level.get();
            let out = with_env(
                ui,
                |set| {
                    set.values.set(at_level);
                },
                |ui| Gallery::new("Styles", &items, None).tiles(6, 3).show(ui),
            );
            if let Some(key) = out.picked {
                picks.borrow_mut().push(key);
            }
        })
    };
    fixture.settle();
    assert_eq!(shown(&fixture, 10), vec![0, 1, 2, 3, 4, 5], "six tiles at the full level");

    let down = fixture.by_label("Next row").unwrap_or_else(|| panic!("the down button is named"));
    fixture.click(&down);
    fixture.settle();
    assert_eq!(shown(&fixture, 10), vec![4, 5, 6, 7, 8, 9], "a step down moves by the shown count, to the last full run of ten");
    let up = fixture.by_label("Previous row").unwrap_or_else(|| panic!("the up button is named"));
    fixture.click(&up);
    fixture.settle();
    assert_eq!(shown(&fixture, 10), vec![0, 1, 2, 3, 4, 5], "a step up goes back");

    level.set(GroupLevel::Compact);
    fixture.settle();
    assert_eq!(shown(&fixture, 10), vec![0, 1, 2], "three tiles at the compact level");

    level.set(GroupLevel::Full);
    fixture.settle();
    let down = fixture.by_label("Next row").unwrap_or_else(|| panic!("the down button is named"));
    fixture.click(&down);
    fixture.settle();
    assert_eq!(shown(&fixture, 10), vec![4, 5, 6, 7, 8, 9], "stepped to the end");
    count.set(3);
    fixture.settle();
    assert_eq!(shown(&fixture, 3), vec![0, 1, 2], "three items under a step past their end still show, none of the strip empty");

    let tile = fixture.by_label("Tile 1").unwrap_or_else(|| panic!("the second tile shows"));
    fixture.click(&tile);
    fixture.settle();
    assert_eq!(*picks.borrow(), vec![1], "a click on a tile picks its key");
}

/// The tiles' rects and the painted texts (with their rects) of a gallery of three, square and uncaptioned or two to
/// one and named under each picture.
fn tiles(wide: bool) -> (Vec<Rect>, Vec<(String, Rect)>) {
    let mut fixture = Fixture::new(move |ui| {
        let paint = |_: &ContentPainterCx, _: Rect| {};
        let items: Vec<GalleryItem<'_, usize>> =
            (0..3).map(|at| GalleryItem { key: at, label: Label::from(format!("Tile {at}")), face: GalleryFace::Paint(&paint) }).collect();
        let gallery = Gallery::new("Styles", &items, None).tiles(3, 3);
        let gallery = if wide { gallery.aspect(ThumbAspect::new(2, 1)).caption(CaptionPlace::Below) } else { gallery };
        let _ = gallery.show(ui);
    });
    fixture.settle();
    let rects = (0..3).filter_map(|at| fixture.by_label(&format!("Tile {at}")).map(|tile| tile.rect)).collect();
    (rects, fixture.texts().iter().map(|run| (run.text.clone(), run.rect)).collect())
}

/// The rect of the first tile of a square gallery of three at thumbnail `size`; the default without one.
fn first_tile(size: Option<ThumbSize>) -> Rect {
    let mut fixture = Fixture::new(move |ui| {
        let paint = |_: &ContentPainterCx, _: Rect| {};
        let items: Vec<GalleryItem<'_, usize>> =
            (0..3).map(|at| GalleryItem { key: at, label: Label::from(format!("Tile {at}")), face: GalleryFace::Paint(&paint) }).collect();
        let gallery = Gallery::new("Style Sets", &items, None).tiles(3, 3);
        let gallery = match size {
            Some(size) => gallery.thumb(size),
            None => gallery,
        };
        let _ = gallery.show(ui);
    });
    fixture.settle();
    fixture.by_label("Tile 0").map_or(Rect::NOTHING, |tile| tile.rect)
}

/// A gallery's tiles take the thumbnail size it names: a square large tile is much wider than the default medium one
/// and no shorter, and `ThumbSize::None` keeps the
/// medium size, since a gallery tile always shows its picture.
#[trial]
fn a_gallery_at_the_large_thumbnail_size_shows_larger_tiles() {
    let (medium, large, none) = (first_tile(None), first_tile(Some(ThumbSize::Large)), first_tile(Some(ThumbSize::None)));
    assert!(medium.is_positive(), "the default tile shows: {medium:?}");
    assert!(large.width() > 1.5 * medium.width(), "a large tile is wider: {large:?} against {medium:?}");
    assert!(large.height() >= medium.height() - 0.5, "a large tile is no shorter: {large:?} against {medium:?}");
    assert!((none.size() - medium.size()).length() < 0.5, "no thumbnail size keeps the medium tile: {none:?} against {medium:?}");
}

/// A style gallery's tiles are twice as wide as a square one's and name their items under the pictures, inside the
/// tile; a plain gallery's tiles are square and show no names. A captioned tile is as
/// high as the strip (its column of buttons), so a caption takes its line inside the tile rather than making it taller.
#[trial]
fn a_wide_captioned_gallery_names_its_tiles_under_wide_pictures() {
    let (square, plain) = tiles(false);
    let (wide, named) = tiles(true);
    assert_eq!((square.len(), wide.len()), (3, 3), "every tile shows");
    let (square, wide) = (square[0], wide[0]);
    assert!(wide.width() > 1.5 * square.width(), "a two to one tile is wider: {wide:?} against {square:?}");
    let name = named.iter().find(|(text, _)| text == "Tile 0").map(|(_, rect)| *rect);
    let Some(name) = name else { panic!("a captioned tile paints its name: {named:?}") };
    assert!(wide.expand(0.5).contains_rect(name), "the name {name:?} keeps its line inside its tile {wide:?}");
    // The picture is at the tile's top, at least half as high as the square tile is wide: the name is under it.
    assert!(name.min.y >= wide.min.y + square.width() / 2.0, "the name {name:?} is under the picture in {wide:?}");
    assert!(!plain.iter().any(|(text, _)| text == "Tile 0"), "a plain tile paints no name: {plain:?}");
}

/// A framed gallery paints a sunken well fill over its bounds, and a panel fill over its stepper button track.
#[trial]
fn a_framed_gallery_paints_sunken_well_and_stepper_track() {
    use craft_ui::runtime::env::Env;
    use egui::Color32;

    fn fills(shapes: &[egui::Shape], out: &mut Vec<(egui::Rect, egui::Color32)>) {
        for shape in shapes {
            match shape {
                egui::Shape::Vec(inner) => fills(inner, out),
                egui::Shape::Rect(rect) => out.push((rect.rect, rect.fill)),
                _ => {}
            }
        }
    }

    let colors_and_rect = Rc::new(Cell::new((Rect::NOTHING, Color32::TRANSPARENT, Color32::TRANSPARENT)));
    let held = colors_and_rect.clone();
    let mut fixture = Fixture::new(move |ui| {
        let [sr, sg, sb, sa] = Env::of(ui).tokens.tokens().color.surface.sunken.0;
        let [pr, pg, pb, pa] = Env::of(ui).tokens.tokens().color.surface.panel.0;
        let sunken = Color32::from_rgba_unmultiplied(sr, sg, sb, sa);
        let panel = Color32::from_rgba_unmultiplied(pr, pg, pb, pa);

        let paint = |_: &ContentPainterCx, _: Rect| {};
        let items: Vec<GalleryItem<'_, usize>> =
            (0..10).map(|at| GalleryItem { key: at, label: Label::from(format!("Tile {at}")), face: GalleryFace::Paint(&paint) }).collect();
        let out = Gallery::new("Styles", &items, None).tiles(6, 3).framed().show(ui);
        held.set((out.response.rect, sunken, panel));
    });
    fixture.settle();

    let (gallery_rect, sunken, panel) = colors_and_rect.get();
    assert!(gallery_rect.is_positive(), "the gallery paints a positive rect");

    let mut seen = Vec::new();
    fills(&fixture.frame_shapes(), &mut seen);

    assert!(
        seen.iter()
            .any(|(rect, fill)| *fill == sunken && rect.contains_rect(gallery_rect.shrink(1.0)) && gallery_rect.expand(1.0).contains_rect(*rect)),
        "a sunken fill covers the gallery {gallery_rect:?}: {seen:?}"
    );

    let up = fixture.by_label("Previous row").expect("the up button shows");
    let down = fixture.by_label("Next row").expect("the down button shows");
    let more = fixture.by_label("More").expect("the more button shows");
    let column = up.rect.union(down.rect).union(more.rect);
    let stepper_track =
        seen.iter().find(|(rect, fill)| *fill == panel && rect.contains_rect(column.shrink(1.0)) && gallery_rect.contains_rect(*rect));
    assert!(stepper_track.is_some(), "a panel fill covers the stepper track column {column:?}: {seen:?}");
}

/// The pointer resting on a tile fills it and shows the item's name, which an uncaptioned gallery does not paint.
#[trial]
fn a_tile_under_the_pointer_fills_and_names_its_item() {
    use craft_ui::contract::tooltip::DELAY;
    use craft_ui::testing::pointer::moved;

    fn fills_over(shapes: &[egui::Shape], tile: Rect) -> usize {
        shapes
            .iter()
            .map(|shape| match shape {
                egui::Shape::Vec(inner) => fills_over(inner, tile),
                egui::Shape::Rect(rect) => {
                    usize::from(rect.fill.a() > 0 && rect.rect.contains_rect(tile.shrink(1.0)) && tile.expand(1.0).contains_rect(rect.rect))
                }
                _ => 0,
            })
            .sum()
    }

    let mut fixture = Fixture::new(|ui| {
        let paint = |_: &ContentPainterCx, _: Rect| {};
        let items: Vec<GalleryItem<'_, usize>> =
            (0..10).map(|at| GalleryItem { key: at, label: Label::from(format!("Tile {at}")), face: GalleryFace::Paint(&paint) }).collect();
        let _ = Gallery::new("Styles", &items, None).tiles(6, 3).show(ui);
    });
    fixture.settle();
    let tile = fixture.by_label("Tile 1").expect("the second tile shows").rect;
    let at_rest = fills_over(&fixture.frame_shapes(), tile);
    fixture.frame(vec![moved(tile.center())]).advance(DELAY).settle();
    assert!(fills_over(&fixture.frame_shapes(), tile) > at_rest, "the tile under the pointer is filled");
    let texts: Vec<String> = fixture.texts().iter().map(|run| run.text.clone()).collect();
    assert!(texts.iter().any(|text| text == "Tile 1"), "the tile's item names it: {texts:?}");
}

/// The current tile paints an `accent.soft` fill and a 1 pt `accent.indicator` edge stroked inside it, and a non-current
/// tile paints neither; nothing filled `accent.indicator` lies under the tile's content (a translucent `accent.soft`
/// would show it through); the fill stays under the focus ring, so a focused current tile still reads as current.
/// This holds in light and dark, at standard and high contrast.
#[trial]
fn the_current_tile_paints_an_accent_fill_and_edge_even_when_focused() {
    use craft_theme::{Contrast, Mode};
    use craft_ui::runtime::env::Env;
    use egui::Color32;

    /// A painted rect: its bounds, fill, and the colour of its stroke when it has one.
    struct Painted {
        rect: Rect,
        fill: Color32,
        stroke: Option<Color32>,
    }
    fn rects(shapes: &[egui::Shape], out: &mut Vec<Painted>) {
        for shape in shapes {
            match shape {
                egui::Shape::Vec(inner) => rects(inner, out),
                egui::Shape::Rect(r) => out.push(Painted { rect: r.rect, fill: r.fill, stroke: (r.stroke.width > 0.0).then_some(r.stroke.color) }),
                _ => {}
            }
        }
    }

    for (mode, contrast) in
        [(Mode::Light, Contrast::Standard), (Mode::Dark, Contrast::Standard), (Mode::Light, Contrast::High), (Mode::Dark, Contrast::High)]
    {
        let colors = Rc::new(Cell::new((craft_theme::Rgba::TRANSPARENT, craft_theme::Rgba::TRANSPARENT)));
        let held = colors.clone();
        let mut fixture = Fixture::new(move |ui| {
            let accent = Env::of(ui).tokens.tokens().color.accent;
            held.set((accent.soft, accent.indicator));
            let paint = |_: &ContentPainterCx, _: Rect| {};
            let items: Vec<GalleryItem<'_, usize>> =
                (0..3).map(|at| GalleryItem { key: at, label: Label::from(format!("Tile {at}")), face: GalleryFace::Paint(&paint) }).collect();
            let _ = Gallery::new("Styles", &items, Some(&0)).tiles(3, 3).show(ui);
        });
        fixture.theme(mode, contrast).settle();
        let (soft, solid) = colors.get();
        let [fill, edge] = [soft, solid].map(|c| {
            let [r, g, b, a] = c.0;
            Color32::from_rgba_unmultiplied(r, g, b, a)
        });
        assert_ne!(fill, edge, "{mode:?} {contrast:?}: the fill and the edge are different colours");
        let [current, other] = ["Tile 0", "Tile 1"].map(|name| fixture.by_label(name).expect("the tile shows"));
        let (current, other) = (current.rect, other.rect);
        let near = |p: &Painted, tile: Rect| p.rect.intersects(tile) && tile.expand(8.0).contains_rect(p.rect);
        let seen = |fixture: &mut Fixture| {
            let mut seen = Vec::new();
            rects(&fixture.frame_shapes(), &mut seen);
            seen
        };
        let shapes = seen(&mut fixture);
        let who = format!("{mode:?} {contrast:?}");
        assert!(shapes.iter().any(|p| p.fill == fill && near(p, current)), "{who}: the current tile fills accent.soft");
        assert!(shapes.iter().any(|p| p.stroke == Some(edge) && near(p, current)), "{who}: the current tile's edge is an accent.indicator stroke");
        assert!(
            !shapes.iter().any(|p| p.fill == edge && p.rect.contains_rect(current.shrink(2.0))),
            "{who}: no accent.indicator fill lies under the tile"
        );
        assert!(!shapes.iter().any(|p| (p.fill == fill || p.stroke == Some(edge)) && near(p, other)), "{who}: another tile paints neither");

        fixture.key(egui::Key::Tab, egui::Modifiers::NONE).settle();
        let tile0 = fixture.by_label("Tile 0").expect("the tile shows").node;
        assert_eq!(craft_ui::testing::access::focused_key(fixture.tree()), tile0, "{who}: Tab focused the current tile");
        let shapes = seen(&mut fixture);
        assert!(shapes.iter().any(|p| p.fill == fill && near(p, current)), "{who}: the focused current tile keeps its fill");
    }
}

/// What a ribbon row shows of a framed gallery of three 3:2 tiles in a titled group, beside a column of three buttons.
struct InRow {
    /// The gallery's own rect.
    gallery: Rect,
    tile: Rect,
    /// The three buttons together.
    column: Rect,
    /// The column of three buttons beside the gallery, one in each of the ribbon's rows.
    rows: Rect,
    /// The sunken fills painted inside the gallery's rect.
    frames: Vec<Rect>,
}

/// The gallery in a ribbon whose rows are `row` high, its tiles' pictures `size` high.
fn in_row(row: u8, size: ThumbSize) -> InRow {
    fn fills(shapes: &[egui::Shape], fill: egui::Color32, out: &mut Vec<Rect>) {
        for shape in shapes {
            match shape {
                egui::Shape::Vec(inner) => fills(inner, fill, out),
                egui::Shape::Rect(rect) if rect.fill == fill => out.push(rect.rect),
                _ => {}
            }
        }
    }
    let seen = Rc::new(Cell::new((Rect::NOTHING, egui::Color32::TRANSPARENT)));
    let held = Rc::clone(&seen);
    let mut fixture = Fixture::new(move |ui| {
        let [r, g, b, a] = craft_ui::runtime::env::Env::of(ui).tokens.tokens().color.surface.sunken.0;
        let sunken = egui::Color32::from_rgba_unmultiplied(r, g, b, a);
        let tabs = [RibbonTab::new(0_usize, "Home")];
        let held = &held;
        let _ = Ribbon::new("Ribbon", &tabs, Bind::given(0_usize)).look(RibbonLook::default().row(row)).show(ui, |body, _| {
            body.group(RibbonGroup::new("styles", "Styles", IconId::new("list").into()), |ui| {
                let paint = |_: &ContentPainterCx, _: Rect| {};
                let items: Vec<GalleryItem<'_, usize>> =
                    (0..9).map(|at| GalleryItem { key: at, label: Label::from(format!("Tile {at}")), face: GalleryFace::Paint(&paint) }).collect();
                let out = Gallery::new("Styles", &items, None).tiles(3, 3).aspect(ThumbAspect::new(3, 2)).thumb(size).framed().show(ui);
                held.set((out.response.rect, sunken));
                let _ = Stack::new().gap(Gap::Tight).show(ui, |ui, _| {
                    for name in ["Row 0", "Row 1", "Row 2"] {
                        IconButton::new(IconId::new("list")).label(name).show(ui);
                    }
                });
            });
        });
    });
    fixture.settle();
    let rect = |name: &str| fixture.by_label(name).unwrap_or_else(|| panic!("{name} shows")).rect;
    let (tile, column) = (rect("Tile 0"), rect("Previous row").union(rect("Next row")).union(rect("More")));
    let rows = rect("Row 0").union(rect("Row 2"));
    let (gallery, sunken) = seen.get();
    let mut frames = Vec::new();
    fills(&fixture.frame_shapes(), sunken, &mut frames);
    frames.retain(|frame| gallery.expand(1.0).contains_rect(*frame));
    InRow { gallery, tile, column, rows, frames }
}

/// Taller rows don't stretch a gallery: its tiles keep their shape, its buttons and frame are as high as the tiles or
/// as three small buttons, whichever is taller, and all of them are centred in the gallery's room.
#[trial]
fn taller_rows_keep_a_gallerys_tiles_and_centre_its_strip() {
    for size in [ThumbSize::Medium, ThumbSize::Large] {
        let (low, high) = (in_row(20, size), in_row(24, size));
        assert!((high.tile.size() - low.tile.size()).length() < 0.5, "{size:?}: the tile keeps its shape: {:?} against {:?}", high.tile, low.tile);
        let strip = high.tile.height().max(low.column.height());
        assert!((high.column.height() - strip).abs() < 0.5, "{size:?}: the buttons {:?} are {strip} high", high.column);
        assert!(high.gallery.height() > strip, "{size:?}: the gallery keeps the room of its rows");
        assert!((high.gallery.min.y - high.rows.min.y).abs() < 0.5, "{size:?}: the gallery starts with the rows {:?}", high.rows);
        assert!((high.gallery.max.y - high.rows.max.y).abs() < 0.5, "{size:?}: {:?} ends with the rows {:?}", high.gallery, high.rows);
        for part in [high.tile, high.column] {
            assert!((part.center().y - high.gallery.center().y).abs() < 0.5, "{size:?}: {part:?} is centred in {:?}", high.gallery);
        }
        assert!(
            high.frames.iter().any(|frame| (frame.height() - strip).abs() < 1.0 && frame.contains_rect(high.tile.shrink(1.0))),
            "{size:?}: a frame {strip} high holds the tile {:?}: {:?}",
            high.tile,
            high.frames
        );
    }
}

/// A gallery of three shown tiles in a ribbon.
#[derive(Clone, Copy, Debug)]
struct Shaped {
    /// The height of the ribbon's rows; 0 for a look that sets none.
    row: u8,
    /// The width and height of the pictures' shape.
    aspect: (u16, u16),
    size: ThumbSize,
    caption: CaptionPlace,
    framed: bool,
    /// Whether every item shows, so the gallery has no buttons.
    every: bool,
}

/// The first tile, the room its picture is drawn in and the "More" button of `shaped`; no button's rect without one.
fn drawn(shaped: Shaped) -> (Rect, Rect, Rect) {
    let picture = Rc::new(Cell::new(Rect::NOTHING));
    let held = Rc::clone(&picture);
    let mut fixture = Fixture::new(move |ui| {
        let tabs = [RibbonTab::new(0_usize, "Home")];
        let held = &held;
        let _ = Ribbon::new("Ribbon", &tabs, Bind::given(0_usize)).look(RibbonLook::default().row(shaped.row)).show(ui, |body, _| {
            body.group(RibbonGroup::new("styles", "Styles", IconId::new("list").into()), |ui| {
                let first = |_: &ContentPainterCx, rect: Rect| held.set(rect);
                let other = |_: &ContentPainterCx, _: Rect| {};
                let face = |at: usize| if at == 0 { GalleryFace::Paint(&first) } else { GalleryFace::Paint(&other) };
                let count = if shaped.every { 3 } else { 9 };
                let items: Vec<GalleryItem<'_, usize>> =
                    (0..count).map(|at| GalleryItem { key: at, label: Label::from(format!("Tile {at}")), face: face(at) }).collect();
                let (width, height) = shaped.aspect;
                let gallery = Gallery::new("Styles", &items, None).tiles(3, 3).spare_buttons();
                let gallery = gallery.aspect(ThumbAspect::new(width, height)).thumb(shaped.size).caption(shaped.caption);
                let _ = if shaped.framed { gallery.framed() } else { gallery }.show(ui);
            });
        });
    });
    fixture.settle();
    let tile = fixture.by_label("Tile 0").unwrap_or_else(|| panic!("{shaped:?}: the first tile shows")).rect;
    (tile, picture.get(), fixture.by_label("More").map_or(Rect::NOTHING, |more| more.rect))
}

/// A tile's picture keeps its shape beside a taller column of buttons, for every row height, size, shape and caption.
/// A tile without a caption is only as high as its picture and its edge, in the middle of the column.
#[trial]
fn a_tiles_picture_keeps_its_shape_beside_a_taller_column_of_buttons() {
    for row in [0, 20, 24, 28] {
        for aspect in [(1, 1), (16, 9), (2, 1), (2, 3)] {
            for size in [ThumbSize::Small, ThumbSize::Medium, ThumbSize::Large] {
                for caption in [CaptionPlace::None, CaptionPlace::Below] {
                    for (framed, every) in [(false, false), (true, false), (false, true), (true, true)] {
                        let shaped = Shaped { row, aspect, size, caption, framed, every };
                        let (tile, picture, more) = drawn(shaped);
                        let wanted = picture.height() * f32::from(aspect.0) / f32::from(aspect.1);
                        assert!((picture.width() - wanted).abs() < 1.0, "{shaped:?}: the picture {picture:?} keeps its shape");
                        assert!(tile.contains_rect(picture), "{shaped:?}: {picture:?} is inside its tile {tile:?}");
                        assert_eq!(more.is_positive(), !every, "{shaped:?}: the buttons show while there is more to see");
                        if caption == CaptionPlace::None {
                            let (across, down) = (tile.width() - picture.width(), tile.height() - picture.height());
                            assert!((across - down).abs() < 1.0, "{shaped:?}: the tile {tile:?} is an even edge around {picture:?}");
                        }
                    }
                }
            }
        }
    }
}

/// How many shapes a gallery of one rendered tile of a transparent image paints, as built or with `checker(false)`.
fn shapes_of_rendered(opt_out: bool) -> usize {
    use craft_ui::primitives::textures::{FakeThumbSource, ThumbnailOptions, Thumbnails};
    let mut fixture = Fixture::new(move |ui| {
        let options = ThumbnailOptions::new().jobs(std::sync::Arc::new(craft_host::InlineJobs));
        let thumbnails = Thumbnails::<u64>::in_context(ui.ctx(), "gallery_checker_test", options);
        let source = FakeThumbSource::<u64>::new();
        // The default case sets nothing, so a default that turned the grid off fails here.
        let face = GalleryFace::rendered(1, &thumbnails, &source);
        let face = if opt_out { face.checker(false) } else { face };
        let items = [GalleryItem { key: 0_usize, label: Label::from("Mask"), face }];
        Gallery::new("Symbols", &items, None).tiles(1, 1).show(ui);
    });
    fixture.settle();
    fixture.frame_shapes().len()
}

#[trial]
fn a_rendered_gallery_tile_paints_a_checker_unless_it_opts_out() {
    let (with, without) = (shapes_of_rendered(false), shapes_of_rendered(true));
    assert!(with > without, "the default paints {with} shapes, the opt-out {without}: the grid is the difference");
}

/// The rect of the first overflow tile inside the More popup for a gallery at `size` and `aspect`.
fn more_popup_tile_with(size: ThumbSize, aspect: ThumbAspect) -> Rect {
    let mut fixture = Fixture::new(move |ui| {
        let paint = |_: &ContentPainterCx, _: Rect| {};
        let items: Vec<GalleryItem<'_, usize>> =
            (0..10).map(|at| GalleryItem { key: at, label: Label::from(format!("Tile {at}")), face: GalleryFace::Paint(&paint) }).collect();
        let _ = Gallery::new("Shapes", &items, None).tiles(3, 3).thumb(size).aspect(aspect).show(ui);
    });
    fixture.room(egui::Vec2::new(800.0, 600.0)).settle();
    let more = fixture.by_label("More").expect("More button");
    fixture.click(&more).settle();
    fixture.by_label("Tile 3").map_or(Rect::NOTHING, |tile| tile.rect)
}

/// The rect of the first overflow tile inside the More popup for a gallery at `size`.
fn more_popup_tile(size: ThumbSize) -> Rect {
    more_popup_tile_with(size, ThumbAspect::SQUARE)
}

#[trial]
fn the_more_popup_passes_the_gallery_thumb_size() {
    let (small, medium, large) = (more_popup_tile(ThumbSize::Small), more_popup_tile(ThumbSize::Medium), more_popup_tile(ThumbSize::Large));
    assert!(small.is_positive(), "small More tile shows: {small:?}");
    assert!(medium.width() > small.width(), "medium More tile is wider than small: {medium:?} vs {small:?}");
    assert!(large.width() > medium.width(), "large More tile is wider than medium: {large:?} vs {medium:?}");
}

#[trial]
fn the_more_popup_keeps_thumb_height_and_scales_width_by_gallery_aspect() {
    let square = more_popup_tile_with(ThumbSize::Medium, ThumbAspect::SQUARE);
    let wide = more_popup_tile_with(ThumbSize::Medium, ThumbAspect::new(2, 1));
    assert!(square.is_positive() && wide.is_positive(), "both More tiles show: {square:?} vs {wide:?}");
    assert!((wide.height() - square.height()).abs() < 0.5, "wide More tile keeps square thumb height: {wide:?} vs {square:?}");
    assert!(wide.width() > 1.5 * square.width(), "wide More tile scales width by gallery aspect: {wide:?} vs {square:?}");
}

static HIGH_PICTURE: Adjust<PictureStyle> = Adjust::new("test.high-picture", |style, _| style.height = 80.0);

/// A tile's name stands under the whole picture an app made higher.
#[trial]
fn a_captioned_tile_keeps_the_height_of_its_picture() {
    let mut fixture = Fixture::new(move |ui| {
        let paint = |_: &ContentPainterCx, _: Rect| {};
        let items = [GalleryItem { key: 0_usize, label: Label::from("Tile 0"), face: GalleryFace::Paint(&paint) }];
        let gallery = Gallery::new("Shapes", &items, None).tiles(1, 1).caption(CaptionPlace::Below);
        with_env(ui, |scope| _ = scope.adjust(&HIGH_PICTURE), |ui| gallery.show(ui));
    });
    fixture.room(egui::vec2(800.0, 600.0)).settle();
    let tile = fixture.by_label("Tile 0").expect("the tile").rect;
    let name = fixture.texts().iter().find(|text| text.text == "Tile 0").expect("the tile's name").rect;
    assert!(name.top() >= tile.top() + 80.0 && name.bottom() <= tile.bottom() + 0.5, "the name {name:?} in the tile {tile:?}");
}
