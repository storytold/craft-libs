//! A tile's badge bar never draws one part over another: at every width the stars, the flag and the colour dot it
//! shows are apart and inside the tile, and a part that does not fit is left out.

use craft_theme::{Opacity, Srgba};
use craft_ui::contract::{Props as _, Show as _};
use craft_ui::list::ThumbAspect;
use craft_ui::testing::layout::in_region;
use craft_ui::testing::{Frames, trial};
use craft_ui::tile_grid::{BadgeVisibility, CaptionPlace, CaptionType, CardText, Tile, TileFlag};
use egui::{Color32, Rect, Shape, pos2, vec2};

#[trial]
fn a_status_tip_shows_on_hover() {
    use craft_ui::testing::{Fixture, pointer};
    use craft_ui::tile_grid::TileStatus;
    use std::cell::Cell;
    use std::rc::Rc;
    for (status, tip, expected) in [
        (TileStatus::Offline(Some("Missing media".into())), Some("Reconnect the media"), "Reconnect the media"),
        (TileStatus::Offline(Some("Missing media".into())), None, "Missing media"),
        (TileStatus::Unreadable, Some("Permission denied"), "Permission denied"),
    ] {
        let rect = Rc::new(Cell::new(Rect::NOTHING));
        let seen = rect.clone();
        let unreadable = matches!(status, TileStatus::Unreadable);
        let mut fixture = Fixture::new(move |ui| {
            let tile = Tile::new("Asset").status(status.clone());
            let tile = if let Some(tip) = &tip { tile.status_tip((*tip).into()) } else { tile };
            seen.set(tile.show(ui).response.rect);
        });
        fixture.settle();
        let tile = rect.get();
        let at = if unreadable {
            fixture.texts().iter().find(|run| run.text == "Unreadable").expect("failure badge").rect.center()
        } else {
            fixture.texts().iter().find(|run| run.text == "Missing media").map_or(tile.center(), |run| run.rect.center())
        };
        if expected != "Missing media" {
            let node = fixture
                .by_role(craft_ui::contract::Role::LIST_ITEM)
                .into_iter()
                .find(|target| fixture.tree().name_of(target.node).is_some_and(|name| name.starts_with("Asset")))
                .expect("tile")
                .node;
            assert!(fixture.tree().description_of(node).is_some_and(|description| description.contains(expected)));
        }
        let before = fixture.texts().iter().filter(|run| run.text == expected && !run.elided).count();
        fixture.frame(vec![pointer::moved(at)]).advance(craft_ui::contract::tooltip::DELAY).settle();
        let after = fixture.texts().iter().filter(|run| run.text == expected && !run.elided).count();
        assert!(after > before, "the status tip shows on hover");
    }
}

/// The accessible name says "Loading" whether the busy mark is drawn or not.
#[trial]
fn a_loading_tile_paints_the_busy_mark() {
    use craft_ui::tile_grid::TileStatus;
    let shapes = |status: TileStatus| {
        let scene = move |ui: &mut egui::Ui| {
            in_region(ui, Rect::from_min_size(pos2(0.0, 0.0), vec2(200.0, 200.0)), |ui| {
                Tile::new("Asset").status(status.clone()).show(ui);
            });
        };
        let mut frames = Frames::new();
        frames.idle(4, &scene);
        frames.frame_shapes(&scene).len()
    };
    let (loading, plain) = (shapes(TileStatus::Loading), shapes(TileStatus::Normal));
    assert!(loading > plain, "{loading} shapes, {plain} without the mark");
}

/// The colour the name "Asset" is painted in, on a tile `selected` with `status`.
fn name_colour(status: craft_ui::tile_grid::TileStatus, selected: bool) -> Option<Color32> {
    let scene = move |ui: &mut egui::Ui| {
        in_region(ui, Rect::from_min_size(pos2(0.0, 0.0), vec2(200.0, 200.0)), |ui| {
            Tile::new("Asset").status(status.clone()).selected(selected).show(ui);
        });
    };
    let mut frames = Frames::new();
    frames.idle(4, &scene);
    frames.frame_shapes(&scene).into_iter().find_map(|shape| match shape {
        Shape::Text(text) if text.galley.job.text == "Asset" => text.galley.job.sections.first().map(|section| section.format.color),
        _ => None,
    })
}

/// Regression: a selected offline tile wrote its name in the normal ink, where the selection is a ring and no fill:
/// the name keeps the offline tone it has unselected, apart from a plain selected tile's name.
#[trial]
fn a_selected_offline_tiles_name_keeps_its_tone() {
    use craft_ui::tile_grid::TileStatus;
    let offline = TileStatus::Offline(Some("Media missing".into()));
    let (rest, selected) = (name_colour(offline.clone(), false), name_colour(offline, true));
    let plain = name_colour(TileStatus::default(), true);
    assert!(rest.is_some() && selected.is_some() && plain.is_some(), "every name is painted");
    assert_eq!(selected, rest, "selecting the tile keeps the offline name's colour");
    assert_ne!(selected, plain, "and it stays apart from a plain name");
}

/// A keyed tile's offline sign, the band of an offline file or the badge of an unreadable one, is its own node
/// `<key>.offline` inside the tile, and the reason shows on hovering it. A badge the app keyed is `<key>.<part>`, a
/// node apart from the sign, the unreadable badge after it included.
#[trial]
fn a_keyed_tiles_offline_sign_is_keyed_and_hovers_with_its_reason() {
    use craft_theme::variant::Tone;
    use craft_ui::testing::{Fixture, pointer};
    use craft_ui::tile_grid::{BadgeKind, BadgeSlot, TileBadge, TileStatus};
    use std::cell::Cell;
    use std::rc::Rc;
    for status in [TileStatus::Offline(None), TileStatus::Unreadable] {
        let rect = Rc::new(Cell::new(Rect::NOTHING));
        let seen = rect.clone();
        let mut fixture = Fixture::new(move |ui| {
            let proxy = TileBadge::new(BadgeSlot::EndTop, BadgeKind::Text("P".into()), Tone::Neutral, Some("Proxy".into())).keyed("proxy");
            seen.set(
                Tile::new("Asset")
                    .status(status.clone())
                    .status_tip("Permission denied".into())
                    .badge(proxy)
                    .automation_key("item.7")
                    .show(ui)
                    .response
                    .rect,
            );
        });
        fixture.settle();
        let nodes = fixture.tree().find_key("item.7.offline");
        assert_eq!(nodes.len(), 1, "the offline sign is one keyed node");
        let sign = fixture.tree().bounds_of(nodes[0]).expect("the sign has bounds");
        assert!(rect.get().contains_rect(sign) && sign.area() < rect.get().area(), "the sign is a part inside the tile");
        let badges = fixture.tree().find_key("item.7.proxy");
        assert_eq!(badges.len(), 1, "the keyed badge is one keyed node");
        assert_ne!(badges[0], nodes[0], "the keyed badge is not the offline sign");
        let badge = fixture.tree().bounds_of(badges[0]).expect("the badge has bounds");
        assert!(rect.get().contains_rect(badge), "the badge is a part inside the tile");
        let shown = |fixture: &Fixture| fixture.texts().iter().filter(|run| run.text == "Permission denied" && !run.elided).count();
        let before = shown(&fixture);
        fixture.frame(vec![pointer::moved(sign.center())]).advance(craft_ui::contract::tooltip::DELAY).settle();
        assert!(shown(&fixture) > before, "the reason shows on hovering the sign");
    }
}

#[trial]
fn a_cut_caption_shows_its_full_name_on_hover() {
    use craft_ui::testing::{Fixture, pointer};
    use std::cell::Cell;
    use std::rc::Rc;
    for (name, cut) in [("A very long recording name that cannot fit inside a tile caption.mov", true), ("Short", false)] {
        let caption = Rc::new(Cell::new(Rect::NOTHING));
        let seen = caption.clone();
        let mut fixture = Fixture::new(move |ui| {
            seen.set(Tile::new(name).show(ui).caption.expect("caption"));
        });
        fixture.settle();
        let before = fixture.texts().iter().filter(|run| run.text == name && !run.elided).count();
        fixture.frame(vec![pointer::moved(caption.get().center())]).advance(craft_ui::contract::tooltip::DELAY).settle();
        let after = fixture.texts().iter().filter(|run| run.text == name && !run.elided).count();
        assert_eq!(after > before, cut, "only a cut caption shows its whole name");
    }
}

/// A two-line caption cuts a one-word name too wide for a line with an ellipsis and shows the whole name on hover,
/// instead of breaking the word onto the second line; a two-word name that fits two lines wraps between its words.
#[trial]
fn a_two_line_caption_cuts_a_word_too_wide_for_a_line_and_shows_it_on_hover() {
    use craft_ui::testing::{Fixture, pointer};
    use std::cell::Cell;
    use std::rc::Rc;
    for (name, cut) in [("Underpaintingwatercolorgouache", true), ("Dry Brush", false)] {
        let caption = Rc::new(Cell::new(Rect::NOTHING));
        let seen = caption.clone();
        let mut fixture = Fixture::new(move |ui| {
            let region = Rect::from_min_size(pos2(0.0, 0.0), vec2(96.0, 400.0));
            seen.set(in_region(ui, region, |ui| Tile::new(name).name_lines(2).show(ui).caption.expect("caption")));
        });
        fixture.settle();
        let elided = fixture.texts().iter().any(|run| run.text == name && run.elided);
        assert_eq!(elided, cut, "{name:?}: only a name with a word too wide for a line is cut");
        let before = fixture.texts().iter().filter(|run| run.text == name && !run.elided).count();
        fixture.frame(vec![pointer::moved(caption.get().center())]).advance(craft_ui::contract::tooltip::DELAY).settle();
        let after = fixture.texts().iter().filter(|run| run.text == name && !run.elided).count();
        assert_eq!(after > before, cut, "{name:?}: only a cut caption shows its whole name on hover");
    }
}

/// The tile's rect and the bounds of the glyphs (stars and flag) and colour dots it paints in a region `width` wide.
fn badges(width: f32) -> (Rect, Vec<Rect>, Vec<Rect>) {
    let mut frames = Frames::new();
    let (mut tile, mut shapes) = (Rect::NOTHING, Vec::new());
    for _ in 0..3 {
        shapes = frames.frame_shapes(|ui| {
            let region = Rect::from_min_size(pos2(0.0, 0.0), vec2(width, 400.0));
            tile = in_region(ui, region, |ui| {
                Tile::new("IMG_0002.jpg")
                    .rating(5)
                    .flag(TileFlag::Picked)
                    .label_color(Srgba::rgb(0.86, 0.31, 0.24))
                    .bar(BadgeVisibility::Always)
                    .show(ui)
                    .response
                    .rect
            });
        });
    }
    let glyphs = shapes.iter().filter(|shape| matches!(shape, Shape::Mesh(_))).map(Shape::visual_bounding_rect).collect();
    let mut dots: Vec<Rect> = Vec::new();
    for shape in &shapes {
        if let Shape::Circle(circle) = shape {
            let at = Rect::from_center_size(circle.center, vec2(2.0 * circle.radius, 2.0 * circle.radius));
            if !dots.iter().any(|dot| dot.center() == at.center()) {
                dots.push(at);
            }
        }
    }
    (tile, glyphs, dots)
}

fn overlap(a: &Rect, b: &Rect) -> bool {
    let both = a.intersect(*b);
    both.width() > 0.01 && both.height() > 0.01
}

#[trial]
fn summary_card_paints_title_description_and_action() {
    let mut frames = Frames::new();
    let mut shapes = Vec::new();
    for _ in 0..3 {
        shapes = frames.frame_shapes(|ui| {
            Tile::new("Arrange").icon(craft_behavior::IconId::new("grid")).detail("Move pages").summary_action("Use now").card().show(ui);
        });
    }
    let texts: Vec<_> = shapes
        .iter()
        .filter_map(|shape| match shape {
            Shape::Text(text) => Some(text.galley.job.text.as_str()),
            _ => None,
        })
        .collect();
    for text in ["Arrange", "Move pages", "Use now"] {
        assert!(texts.contains(&text), "missing {text}: {texts:?}");
    }
}

/// A summary card's description wraps onto a second line, as production's recommended-tool cards do, instead of being
/// cut with an ellipsis; the action stays below it.
#[trial]
fn a_summary_cards_long_description_wraps_instead_of_eliding() {
    const DETAIL: &str = "Sticky note \u{b7} Highlight text \u{b7} Underline";
    let mut frames = Frames::new();
    let mut shapes = Vec::new();
    for _ in 0..3 {
        shapes = frames.frame_shapes(|ui| {
            Tile::new("Add comments").icon(craft_behavior::IconId::new("grid")).detail(DETAIL).summary_action("Use now").card().show(ui);
        });
    }
    let text = |wanted: &str| {
        shapes.iter().find_map(|shape| match shape {
            Shape::Text(text) if text.galley.job.text.starts_with(wanted) => Some((text.galley.rows.len(), text.visual_bounding_rect())),
            _ => None,
        })
    };
    let (lines, detail) = text("Sticky note").expect("the description is painted");
    let (_, action) = text("Use now").expect("the action is painted");
    assert!(lines >= 2, "the description wraps onto {lines} line(s) instead of being cut");
    assert!(detail.max.y <= action.min.y + 0.5, "the description {detail:?} stays above the action {action:?}");
}

#[trial]
fn the_badge_bar_leaves_out_what_does_not_fit_and_never_overlaps() {
    let (_, glyphs, dots) = badges(400.0);
    assert_eq!((glyphs.len(), dots.len()), (6, 1), "at the default card width the five stars, the flag and the dot show");
    for width in [40.0, 64.0, 80.0, 96.0, 128.0, 400.0] {
        let (tile, glyphs, dots) = badges(width);
        let parts: Vec<Rect> = glyphs.into_iter().chain(dots).collect();
        for (at, a) in parts.iter().enumerate() {
            assert!(tile.expand(0.5).contains_rect(*a), "at {width}: {a:?} is inside the tile {tile:?}");
            for b in &parts[at + 1..] {
                assert!(!overlap(a, b), "at {width}: {a:?} and {b:?} overlap");
            }
        }
    }
}

/// A named hover action carries its tile in its accessible name, so the shown actions of different tiles are told
/// apart; a selected tile shows its actions without the pointer, and the actions of a tile that does not show them
/// stay out of the tree.
#[trial]
fn a_named_action_is_exposed_by_its_own_name_while_its_tile_shows_it() {
    use craft_behavior::IconId;
    use craft_ui::contract::Props as _;
    use craft_ui::runtime::commands::CommandRef;
    use craft_ui::testing::Fixture;
    use craft_ui::testing::pointer::moved;
    const NAMES: [&str; 3] = ["Rotate page 1 clockwise", "Rotate page 2 clockwise", "Rotate page 3 clockwise"];
    const PAGES: [&str; 3] = ["Page 1", "Page 2", "Page 3"];
    let mut fixture = Fixture::new(|ui| {
        ui.horizontal(|ui| {
            for (at, (page, name)) in PAGES.iter().zip(NAMES).enumerate() {
                Tile::new(*page).action_named(IconId::new("rotate_cw"), CommandRef::new("page.rotate"), name).selected(at == 2).show(ui);
            }
        });
    });
    fixture.room(vec2(600.0, 300.0)).settle();
    assert!(NAMES[..2].iter().all(|name| fixture.by_label(name).is_none()), "no tile is hovered, so no action shows");
    assert!(fixture.by_label(NAMES[2]).is_some(), "the selected tile shows its action unhovered");
    let over = fixture.by_label(PAGES[1]).expect("the second tile").rect.center();
    fixture.frame(vec![moved(over)]).settle();
    assert!(fixture.by_label(NAMES[1]).is_some(), "the hovered tile's action is named for its tile");
    assert!(fixture.by_label(NAMES[0]).is_none(), "the other tile's action stays hidden");
}

/// A selected band tile (the organize grid's) is outlined as a whole: it paints an edge that the same tile unselected
/// does not.
#[trial]
fn a_selected_band_tile_is_outlined() {
    let edges = |selected: bool| {
        let mut frames = Frames::new();
        let mut shapes = Vec::new();
        for _ in 0..3 {
            shapes = frames.frame_shapes(|ui| {
                Tile::new("Page 1").action_place(craft_ui::tile_grid::TileActionPlace::Band).selected(selected).show(ui);
            });
        }
        shapes.iter().filter(|shape| matches!(shape, Shape::Rect(rect) if rect.stroke.width > 0.0 && rect.stroke.color.a() > 0)).count()
    };
    assert!(edges(true) > edges(false), "selected {} against unselected {}", edges(true), edges(false));
}

/// A band tile whose picture cell holds no page (no area, or not finite) frames nothing, so no ring or halo is stroked
/// as a stray outline at a corner of the window; a cell with an area frames its fitted page.
#[trial]
fn a_band_tile_with_no_page_area_frames_nothing() {
    use craft_ui::list::ThumbAspect;
    let tile = Tile::new("Page 1").thumb(ThumbAspect::from_ratio(0.75), |_, _| {}).action_place(craft_ui::tile_grid::TileActionPlace::Band);
    let nan = f32::NAN;
    let none = [
        Rect::EVERYTHING,
        Rect::from_min_max(egui::pos2(nan, 1.0), egui::pos2(5.0, nan)),
        Rect::from_min_size(egui::pos2(10.0, 20.0), egui::vec2(0.0, 100.0)),
        Rect::from_min_max(egui::pos2(50.0, 60.0), egui::pos2(10.0, 20.0)),
        Rect::from_min_max(egui::pos2(0.0, nan), egui::pos2(10.0, 20.0)),
        Rect::NOTHING,
        Rect::from_min_max(egui::pos2(10.0, f32::INFINITY), egui::pos2(210.0, f32::NEG_INFINITY)),
        Rect::from_min_max(egui::pos2(10.0, 20.0), egui::pos2(210.0, f32::NEG_INFINITY)),
    ];
    for cell in none {
        assert_eq!(tile.framed_page(cell), None, "{cell:?}: no page, no frame");
    }
    let cell = Rect::from_min_size(egui::pos2(10.0, 20.0), egui::vec2(200.0, 100.0));
    let page = tile.framed_page(cell).expect("a cell with an area frames its page");
    assert!(cell.expand(1e-3).contains_rect(page) && page.width() > 0.0, "the page lies inside the cell: {page:?}");
    assert!((page.width() / page.height() - 0.75).abs() < 1e-3 && page.width() < cell.width(), "the page is fitted at its aspect: {page:?}");
}

/// A framed picture shows its edge at rest, where an open one shows none, and its selection ring has rounded corners,
/// where an open one's is square.
#[trial]
fn a_framed_picture_has_an_edge_at_rest_and_a_rounded_selection_ring() {
    use craft_ui::tile_grid::PictureEdge;
    let painted = |edge: PictureEdge, selected: bool| {
        let mut rects: Vec<_> = tile_shapes(|| Tile::new("1").picture_edge(edge).selected(selected))
            .into_iter()
            .filter_map(|shape| if let Shape::Rect(rect) = shape { Some(rect) } else { None })
            .filter(|rect| rect.fill.a() > 0 || (rect.stroke.width > 0.0 && rect.stroke.color.a() > 0))
            .collect();
        rects.sort_by(|a, b| b.visual_bounding_rect().area().total_cmp(&a.visual_bounding_rect().area()));
        rects
    };
    let (open, framed) = (painted(PictureEdge::Open, false), painted(PictureEdge::Framed, false));
    let (open_bounds, framed_bounds) = (open[0].visual_bounding_rect(), framed[0].visual_bounding_rect());
    assert!(framed_bounds.contains_rect(open_bounds) && framed_bounds != open_bounds, "the frame lies round the picture at rest");
    let (open, framed) = (painted(PictureEdge::Open, true), painted(PictureEdge::Framed, true));
    assert!(open[0].corner_radius == egui::CornerRadius::ZERO, "an open picture's ring is square");
    assert!(framed[0].corner_radius != egui::CornerRadius::ZERO, "a framed picture's ring is rounded");
}

/// The shapes a lone tile paints once it has settled.
fn tile_shapes(tile: impl Fn() -> Tile<'static>) -> Vec<Shape> {
    let mut frames = Frames::new();
    let mut shapes = Vec::new();
    for _ in 0..3 {
        shapes = frames.frame_shapes(|ui| {
            tile().show(ui);
        });
    }
    shapes
}

/// A file name too long for a narrow tile is cut before its extension, which stays whole after the ellipsis.
#[trial]
fn a_long_file_name_under_a_narrow_tile_keeps_its_extension() {
    let name = "a-very-long-example-photo-name-from-the-summer.jpeg";
    let mut fixture = craft_ui::testing::Fixture::new(move |ui| {
        in_region(ui, Rect::from_min_size(pos2(0.0, 0.0), vec2(72.0, 200.0)), |ui| {
            Tile::new(name).show(ui);
        });
    });
    fixture.room(vec2(300.0, 300.0)).settle();
    let texts: Vec<String> = fixture
        .frame_shapes()
        .iter()
        .filter_map(|shape| if let Shape::Text(text) = shape { Some(text.galley.job.text.clone()) } else { None })
        .collect();
    let cut = texts.iter().find(|text| text.contains('\u{2026}')).unwrap_or_else(|| panic!("the name is cut: {texts:?}"));
    let (head, tail) = cut.split_once('\u{2026}').expect("the ellipsis");
    assert!(name.starts_with(head) && !head.is_empty() && tail.ends_with(".jpeg") && name.ends_with(tail), "{cut}");
}

/// A card marked as a whole (`CardMark::Card`) shows its choice as an outline round the whole card, where a card's
/// default mark rings its picture: selecting it adds no ring inside the card, and one round all of it.
#[trial]
fn a_card_marked_whole_outlines_the_card_not_its_picture() {
    use craft_ui::tile_grid::CardMark;
    // The rings inside the card (the largest fill) and the rings round all of it.
    let painted = |mark: CardMark, selected: bool| {
        let rects: Vec<_> = tile_shapes(move || Tile::new("Lower Third").detail("Titles").card().card_mark(mark).selected(selected))
            .into_iter()
            .filter_map(|shape| if let Shape::Rect(rect) = shape { Some(rect) } else { None })
            .collect();
        let card =
            rects.iter().filter(|rect| rect.fill.a() > 0).map(|rect| rect.rect).max_by(|a, b| a.area().total_cmp(&b.area())).expect("the card");
        let rings: Vec<Rect> = rects.iter().filter(|rect| rect.stroke.width > 0.0 && rect.stroke.color.a() > 0).map(|rect| rect.rect).collect();
        let inside = rings.iter().filter(|ring| ring.area() < card.area() * 0.9).count();
        let round = rings.iter().filter(|ring| ring.contains_rect(card.shrink(1.0))).count();
        (inside, round)
    };
    let ((picture_rest, _), (picture_on, _)) = (painted(CardMark::Picture, false), painted(CardMark::Picture, true));
    assert!(picture_on > picture_rest, "a card's default mark rings its picture");
    let ((whole_rest, round_rest), (whole_on, round_on)) = (painted(CardMark::Card, false), painted(CardMark::Card, true));
    assert_eq!(whole_on, whole_rest, "a card marked whole adds no ring inside the card");
    assert!(round_on > round_rest, "a card marked whole is outlined round all of it");
}

/// The picture of a lone tile (the placeholder that fills it) and the rings stroked round it, innermost first.
fn picture_and_rings(tile: impl Fn() -> Tile<'static>) -> (Rect, Vec<egui::epaint::RectShape>) {
    let rects: Vec<_> = tile_shapes(tile).into_iter().filter_map(|shape| if let Shape::Rect(rect) = shape { Some(rect) } else { None }).collect();
    let picture =
        rects.iter().filter(|rect| rect.fill.a() > 0).map(|rect| rect.rect).max_by(|a, b| a.area().total_cmp(&b.area())).expect("the picture");
    let mut rings: Vec<_> = rects.into_iter().filter(|rect| rect.stroke.width > 0.0 && rect.stroke.color.a() > 0).collect();
    rings.sort_by(|a, b| a.rect.area().total_cmp(&b.rect.area()));
    (picture, rings)
}

/// A framed band tile (the Organize grid's) shows the frame line round its picture at rest, as a framed tile with its
/// action beside the picture does; an open band tile shows none.
#[trial]
fn a_framed_band_tile_has_an_edge_at_rest() {
    use craft_ui::tile_grid::{PictureEdge, TileActionPlace};
    let lines = |edge: PictureEdge| {
        tile_shapes(|| Tile::new("1").picture_edge(edge).action_place(TileActionPlace::Band))
            .into_iter()
            .filter(|shape| matches!(shape, Shape::Rect(rect) if rect.stroke.width > 0.0 && rect.stroke.color.a() > 0))
            .count()
    };
    assert!(
        lines(PictureEdge::Framed) > lines(PictureEdge::Open),
        "{} lines against an open band tile's {}",
        lines(PictureEdge::Framed),
        lines(PictureEdge::Open)
    );
}

/// The caption under a framed picture starts below its selection ring, which stands off the picture and has a width,
/// so the ring does not run into the name.
#[trial]
fn a_framed_selection_ring_clears_the_caption() {
    use craft_ui::tile_grid::PictureEdge;
    let mut fixture = craft_ui::testing::Fixture::new(|ui| {
        Tile::new("Caption").picture_edge(PictureEdge::Framed).selected(true).show(ui);
    });
    fixture.room(vec2(300.0, 300.0)).settle();
    let shapes = fixture.frame_shapes();
    let ring = shapes
        .iter()
        .filter_map(|shape| if let Shape::Rect(rect) = shape { Some(rect) } else { None })
        .filter(|rect| rect.stroke.width > 0.0 && rect.stroke.color.a() > 0)
        .min_by(|a, b| a.rect.area().total_cmp(&b.rect.area()))
        .expect("the selection ring");
    let name = fixture.texts().iter().find(|text| text.text == "Caption").expect("the name").rect;
    let outer = ring.rect.bottom()
        + match ring.stroke_kind {
            egui::StrokeKind::Outside => ring.stroke.width,
            egui::StrokeKind::Middle => ring.stroke.width / 2.0,
            egui::StrokeKind::Inside => 0.0,
        };
    assert!(outer <= name.top(), "the ring's outer edge {outer} lies above the name {name:?}");
}

/// A framed picture's selection ring stands off the picture, so the pane shows between them, and needs no halo; an
/// open picture's ring lies against the picture, with a halo so it reads on any picture.
#[trial]
fn a_framed_selection_ring_stands_off_the_picture_without_a_halo() {
    use craft_ui::tile_grid::PictureEdge;
    let (picture, open) = picture_and_rings(|| Tile::new("1").picture_edge(PictureEdge::Open).selected(true));
    assert_eq!(open.first().map(|ring| ring.rect), Some(picture), "an open ring lies against its picture");
    let (picture, framed) = picture_and_rings(|| Tile::new("1").picture_edge(PictureEdge::Framed).selected(true));
    let ring = framed.first().expect("a framed picture's ring").rect;
    assert!(ring.contains_rect(picture) && ring.left() < picture.left() && ring.top() < picture.top(), "the ring {ring:?} stands off {picture:?}");
    assert!(framed.len() < open.len(), "a framed ring has no halo: {} rings against an open picture's {}", framed.len(), open.len());
}

/// A selected tile whose selection is a pick beside a current tile is ringed thinner and in another ink than a
/// selected tile is otherwise, which is how the current tile is ringed.
#[trial]
fn a_pick_beside_a_current_tile_has_a_ring_of_its_own() {
    let ring = |pick: bool| {
        let (picture, rings) = picture_and_rings(move || Tile::new("1").pick_beside_current(pick).selected(true));
        let ring = rings.first().expect("a selected tile's ring").clone();
        assert_eq!(ring.rect, picture, "the ring lies against the picture");
        (ring.stroke.width, ring.stroke.color)
    };
    let ((plain_width, plain_ink), (pick_width, pick_ink)) = (ring(false), ring(true));
    assert!(pick_width < plain_width, "a pick's ring is thinner: {pick_width} against {plain_width}");
    assert_ne!(pick_ink, plain_ink, "and in another ink");
    let unpicked = picture_and_rings(|| Tile::new("1").pick_beside_current(true)).1.len();
    assert!(unpicked < picture_and_rings(|| Tile::new("1").pick_beside_current(true).selected(true)).1.len(), "a tile not picked has no ring");
}

/// A selected tile under `PictureEdge::Fill` shows its choice as a fill across the cell, with no ring round its glyph,
/// where an open tile rings it.
#[trial]
fn a_filled_tile_shows_its_selection_as_a_fill_not_a_ring() {
    use craft_ui::tile_grid::PictureEdge;
    let painted = |edge: PictureEdge, selected: bool| {
        let rects: Vec<_> = tile_shapes(|| Tile::new("Bullet").glyph("•").picture_edge(edge).selected(selected))
            .into_iter()
            .filter_map(|shape| if let Shape::Rect(rect) = shape { Some(rect) } else { None })
            .collect();
        let rings = rects.iter().filter(|rect| rect.stroke.width > 0.0 && rect.stroke.color.a() > 0).count();
        let fills = rects.iter().filter(|rect| rect.fill.a() > 0).count();
        (rings, fills)
    };
    let ((open_rings, _), (rings, fills), (_, rest_fills)) =
        (painted(PictureEdge::Open, true), painted(PictureEdge::Fill, true), painted(PictureEdge::Fill, false));
    assert!(open_rings > 0, "an open tile rings its selection");
    assert_eq!(rings, 0, "a filled tile draws no ring");
    assert!(fills > rest_fills, "the selected filled tile adds a fill: {fills} against {rest_fills} at rest");
}

/// A hidden framed picture fades into the surface under it, lighter than the scrim that veils an open one.
#[trial]
fn a_hidden_framed_picture_fades_instead_of_going_under_the_scrim() {
    use craft_ui::tile_grid::PictureEdge;
    let veil = |edge: PictureEdge| {
        let shapes = tile_shapes(|| Tile::new("1").picture_edge(edge).hidden());
        let fills: Vec<_> = shapes.into_iter().filter_map(|shape| if let Shape::Rect(rect) = shape { Some(rect) } else { None }).collect();
        let picture = fills.iter().filter(|rect| rect.fill.a() > 0).map(|rect| rect.rect).max_by(|a, b| a.area().total_cmp(&b.area()));
        let last = fills.iter().rev().find(|rect| Some(rect.rect) == picture && rect.fill.a() > 0).expect("the veil").fill;
        let [r, g, b, _] = last.to_srgba_unmultiplied();
        u32::from(r) + u32::from(g) + u32::from(b)
    };
    assert!(veil(PictureEdge::Framed) > veil(PictureEdge::Open), "the framed veil is lighter than the scrim");
}

/// A selected framed tile keeps its mark in the faint ink it has at rest; an open tile's mark takes the normal ink.
#[trial]
fn a_selected_framed_tiles_mark_keeps_its_faint_ink() {
    use craft_behavior::IconId;
    use craft_ui::tile_grid::{CaptionPlace, PictureEdge, TileMark};
    let mark = |edge: PictureEdge, selected: bool| {
        tile_shapes(|| {
            let mark = TileMark::new(IconId::new("star_filled"), "Has animation");
            Tile::new("1").caption(CaptionPlace::Start).picture_edge(edge).mark(mark).selected(selected)
        })
        .into_iter()
        .find_map(|shape| match shape {
            Shape::Mesh(mesh) => mesh.vertices.iter().map(|vertex| vertex.color).find(|color| color.a() > 0),
            _ => None,
        })
        .expect("the mark is painted")
    };
    assert_ne!(mark(PictureEdge::Open, true), mark(PictureEdge::Open, false), "an open tile's mark changes ink when selected");
    assert_eq!(mark(PictureEdge::Framed, true), mark(PictureEdge::Framed, false), "a framed tile's mark keeps its ink");
}

/// A card of a preset centres its name; a card of a file sets it at the reading start.
#[trial]
fn card_text_places_the_name_centred_for_presets_and_at_the_start_for_files() {
    let name_in = |text: CardText| {
        let mut frames = Frames::new();
        let mut tile = Rect::NOTHING;
        for _ in 0..3 {
            frames.frame(Vec::new(), |ui| {
                let region = Rect::from_min_size(pos2(0.0, 0.0), vec2(300.0, 300.0));
                tile = in_region(ui, region, |ui| Tile::new("Poster").card().card_text(text).detail("Just now").show(ui).response.rect);
            });
        }
        let name = frames.texts().iter().find(|line| line.text == "Poster").expect("the name is painted").rect;
        (tile, name)
    };
    let (tile, name) = name_in(CardText::Preset);
    assert!((name.center().x - tile.center().x).abs() <= 1.0, "a preset's name is centred: {name:?} in {tile:?}");
    let (tile, name) = name_in(CardText::File);
    assert!(name.left() - tile.left() < tile.width() / 4.0, "a file's name starts at the tile's start edge: {name:?} in {tile:?}");
    let (tile, name) = name_in(CardText::Library);
    assert!(name.left() - tile.left() < tile.width() / 4.0, "a library card's name starts at the tile's start edge: {name:?} in {tile:?}");
}

/// A preset card's name is set in the body type, and a card that asks for the strong preset name sets it as strongly as a
/// file card's.
#[trial]
fn a_preset_cards_name_is_strong_only_when_the_card_asks_for_it() {
    let width = |text: CardText| {
        let mut frames = Frames::new();
        // A fixture's context has the suite's fonts without the facts text layout reads of them, so a semibold role
        // paints in the regular face there and both roles measure alike. Loading them as an app does (`fonts::load`)
        // records that the semibold family exists, so the strong name paints in Inter SemiBold and is wider.
        craft_ui::fonts::load(&frames.ctx, craft_ui::fonts::deflated_default_definitions());
        for _ in 0..3 {
            frames.frame(Vec::new(), |ui| {
                let region = Rect::from_min_size(pos2(0.0, 0.0), vec2(300.0, 300.0));
                in_region(ui, region, |ui| Tile::new("Letter Poster").card().card_text(text).detail("Just now").show(ui).response.rect);
            });
        }
        frames.texts().iter().find(|line| line.text == "Letter Poster").expect("the name is painted").rect.width()
    };
    let (body, strong, file) = (width(CardText::Preset), width(CardText::PresetStrong), width(CardText::File));
    assert!(strong > body, "a preset's name is set in the body type until the card asks for the strong one: {body} against {strong}");
    assert!((strong - file).abs() < 0.5, "the strong preset name is set as strongly as a file's: {strong} against {file}");
    let library = width(CardText::Library);
    assert!(library < file, "a library card's name is set in the body type, not a file's strong one: {library} against {file}");
}

/// An icon-only card tile with paper paints the paper fill, draws a crisp frame border, and scales the centered icon.
#[trial]
fn card_tile_with_paper_paints_paper_surface_frame_and_large_icon() {
    let mut frames = Frames::new();
    let mut tile_rect = Rect::NOTHING;
    let mut shapes = Vec::new();
    for _ in 0..3 {
        shapes = frames.frame_shapes(|ui| {
            let region = Rect::from_min_size(pos2(0.0, 0.0), vec2(300.0, 300.0));
            tile_rect = in_region(ui, region, |ui| {
                Tile::new("Personal Template").card().paper(Color32::WHITE).icon(craft_behavior::IconId::new("file")).show(ui).response.rect
            });
        });
    }
    // Verify white paper fill exists inside the tile
    let paper_rect = shapes
        .iter()
        .find_map(|s| match s {
            Shape::Rect(r) if r.fill == Color32::WHITE => Some(r.rect),
            _ => None,
        })
        .expect("the white paper fill is painted");
    assert!(tile_rect.contains_rect(paper_rect), "paper {paper_rect:?} is inside tile {tile_rect:?}");

    // Verify frame stroke exists around the paper rect
    let has_frame = shapes.iter().any(|s| matches!(s, Shape::Rect(r) if r.rect == paper_rect && r.stroke.width > 0.0));
    assert!(has_frame, "a frame border is drawn around the paper rect");

    // Verify icon is centered on paper and sized at 44 pt (twice tokens.size.icon.lg = 22 pt in comfortable)
    let glyphs: Vec<Rect> = shapes.iter().filter(|s| matches!(s, Shape::Mesh(_))).map(Shape::visual_bounding_rect).collect();
    assert!(!glyphs.is_empty(), "icon glyph is painted");
    let icon_bounds = glyphs.into_iter().fold(Rect::NOTHING, |a, b| a.union(b));
    assert!((icon_bounds.center().x - paper_rect.center().x).abs() <= 2.0, "icon is centered horizontally");
    assert!((icon_bounds.center().y - paper_rect.center().y).abs() <= 2.0, "icon is centered vertically");
    // With 2x face side (44 pt), the visual bounding rect of the icon glyph is wider than 22 pt:
    assert!(icon_bounds.width() > 22.0 || icon_bounds.height() > 22.0, "icon is larger than 22 pt: bounds {icon_bounds:?}");
}

/// An icon-only card tile without paper paints a sunken well and a standard-size icon.
#[trial]
fn card_tile_without_paper_keeps_default_sunken_well_and_standard_icon() {
    let mut frames = Frames::new();
    let mut tile_rect = Rect::NOTHING;
    let mut shapes = Vec::new();
    for _ in 0..3 {
        shapes = frames.frame_shapes(|ui| {
            let region = Rect::from_min_size(pos2(0.0, 0.0), vec2(300.0, 300.0));
            tile_rect = in_region(ui, region, |ui| Tile::new("Asset").card().icon(craft_behavior::IconId::new("file")).show(ui).response.rect);
        });
    }
    // Standard icon is clamped to tokens.size.icon.lg (22 pt max side)
    let glyphs: Vec<Rect> = shapes.iter().filter(|s| matches!(s, Shape::Mesh(_))).map(Shape::visual_bounding_rect).collect();
    assert!(!glyphs.is_empty(), "icon glyph is painted");
    let icon_bounds = glyphs.into_iter().fold(Rect::NOTHING, |a, b| a.union(b));
    assert!(icon_bounds.width() <= 22.0 && icon_bounds.height() <= 22.0, "standard icon bounds {icon_bounds:?} <= 22 pt");
}

/// Dedicated icon_zoom allows explicit scaling.
#[trial]
fn card_tile_icon_zoom_scales_icon() {
    let mut frames = Frames::new();
    let mut shapes = Vec::new();
    for _ in 0..3 {
        shapes = frames.frame_shapes(|ui| {
            let region = Rect::from_min_size(pos2(0.0, 0.0), vec2(300.0, 300.0));
            in_region(ui, region, |ui| Tile::new("Asset").card().icon(craft_behavior::IconId::new("file")).icon_zoom(1.5).show(ui).response.rect);
        });
    }
    let glyphs: Vec<Rect> = shapes.iter().filter(|s| matches!(s, Shape::Mesh(_))).map(Shape::visual_bounding_rect).collect();
    let icon_bounds = glyphs.into_iter().fold(Rect::NOTHING, |a, b| a.union(b));
    // 1.5 * 22 pt = 33 pt
    assert!(icon_bounds.width() > 22.0 || icon_bounds.height() > 22.0, "icon scaled by zoom factor");
}

/// Hostile or extreme icon_zoom values (huge, infinity, NaN, negative) are clamped and do not crash or panic.
#[trial]
fn card_tile_icon_zoom_hostile_values_handled_safely() {
    let mut frames = Frames::new();
    let region = Rect::from_min_size(pos2(0.0, 0.0), vec2(300.0, 300.0));

    // Test extreme zoom (10000.0) -> capped at picture rect, does not abort
    let shapes = frames.frame_shapes(|ui| {
        in_region(ui, region, |ui| {
            Tile::new("Huge Zoom").card().paper(Color32::WHITE).icon(craft_behavior::IconId::new("file")).icon_zoom(10000.0).show(ui);
        });
    });
    let paper_rect = shapes
        .iter()
        .find_map(|s| match s {
            Shape::Rect(r) if r.fill == Color32::WHITE => Some(r.rect),
            _ => None,
        })
        .expect("paper fill exists");
    let glyphs: Vec<Rect> = shapes.iter().filter(|s| matches!(s, Shape::Mesh(_))).map(Shape::visual_bounding_rect).collect();
    let icon_bounds = glyphs.into_iter().fold(Rect::NOTHING, |a, b| a.union(b));
    assert!(paper_rect.expand(0.5).contains_rect(icon_bounds), "extreme zoom icon is bounded within paper rect: {icon_bounds:?} in {paper_rect:?}");

    // Test capacity overflow candidate (1e9)
    let _ = frames.frame_shapes(|ui| {
        in_region(ui, region, |ui| {
            Tile::new("Overflow Zoom").card().paper(Color32::WHITE).icon(craft_behavior::IconId::new("file")).icon_zoom(1e9).show(ui);
        });
    });

    // Test NaN and negative zoom on card tile
    let _ = frames.frame_shapes(|ui| {
        in_region(ui, region, |ui| {
            Tile::new("NaN Zoom").card().paper(Color32::WHITE).icon(craft_behavior::IconId::new("file")).icon_zoom(f32::NAN).show(ui);
        });
    });
    let shapes_neg = frames.frame_shapes(|ui| {
        in_region(ui, region, |ui| {
            Tile::new("Negative Zoom").card().paper(Color32::WHITE).icon(craft_behavior::IconId::new("file")).icon_zoom(-5.0).show(ui);
        });
    });
    let glyphs_neg: Vec<Rect> = shapes_neg.iter().filter(|s| matches!(s, Shape::Mesh(_))).map(Shape::visual_bounding_rect).collect();
    assert!(!glyphs_neg.is_empty(), "negative zoom icon is rendered at default size, not 0x0");

    // Test non-card tile with NaN and negative zoom
    let _ = frames.frame_shapes(|ui| {
        in_region(ui, region, |ui| {
            Tile::new("Non-card NaN").icon(craft_behavior::IconId::new("file")).icon_zoom(f32::NAN).show(ui);
        });
    });
    let non_card_neg = frames.frame_shapes(|ui| {
        in_region(ui, region, |ui| {
            Tile::new("Non-card Neg").icon(craft_behavior::IconId::new("file")).icon_zoom(-2.0).show(ui);
        });
    });
    let glyphs_non_card: Vec<Rect> = non_card_neg.iter().filter(|s| matches!(s, Shape::Mesh(_))).map(Shape::visual_bounding_rect).collect();
    assert!(!glyphs_non_card.is_empty(), "non-card negative zoom renders icon");
}

/// A flat_thumbnail tile with paper does not paint paper fill or frame, and keeps standard icon zoom and proper contrast across themes.
#[trial]
fn flat_thumbnail_with_paper_keeps_standard_icon_and_no_paper_surface() {
    use craft_theme::{Contrast, Mode};
    use craft_ui::runtime::env::RootEnv;

    for (mode, contrast) in [(Mode::Light, Contrast::Standard), (Mode::Dark, Contrast::Standard), (Mode::Dark, Contrast::High)] {
        let mut frames = Frames::new();
        frames.root(RootEnv::default().mode(mode).contrast(contrast));
        let mut shapes = Vec::new();
        for _ in 0..3 {
            shapes = frames.frame_shapes(|ui| {
                let region = Rect::from_min_size(pos2(0.0, 0.0), vec2(300.0, 300.0));
                in_region(ui, region, |ui| {
                    Tile::new("Flat Preset").card().flat_thumbnail().paper(Color32::WHITE).icon(craft_behavior::IconId::new("file")).show(ui);
                });
            });
        }
        // No white paper fill painted
        assert!(
            !shapes.iter().any(|s| matches!(s, Shape::Rect(r) if r.fill == Color32::WHITE)),
            "{mode:?} {contrast:?}: no paper fill painted on flat thumbnail"
        );
        // Standard icon is clamped to tokens.size.icon.lg (22 pt max side)
        let glyphs: Vec<Rect> = shapes.iter().filter(|s| matches!(s, Shape::Mesh(_))).map(Shape::visual_bounding_rect).collect();
        assert!(!glyphs.is_empty(), "{mode:?} {contrast:?}: icon glyph is painted");
        let icon_bounds = glyphs.into_iter().fold(Rect::NOTHING, |a, b| a.union(b));
        assert!(
            icon_bounds.width() <= 22.0 && icon_bounds.height() <= 22.0,
            "{mode:?} {contrast:?}: icon bounds {icon_bounds:?} <= 22 pt on flat thumbnail"
        );

        // In dark mode, icon ink must NOT be dark text chosen against white paper; it must be light against the dark surface
        if mode == Mode::Dark {
            let icon_colors: Vec<Color32> = shapes
                .iter()
                .filter_map(|s| match s {
                    Shape::Mesh(m) if !m.vertices.is_empty() => Some(m.vertices[0].color),
                    _ => None,
                })
                .collect();
            for color in icon_colors {
                let lum = f32::from(color.r()) * 0.2126 + f32::from(color.g()) * 0.7152 + f32::from(color.b()) * 0.0722;
                assert!(lum > 100.0, "{mode:?} {contrast:?}: icon color {color:?} on flat thumbnail should be light in dark mode (lum {lum})");
            }
        }
    }
}

/// In a narrow room, zoom does not paint the icon outside the paper rect.
#[trial]
fn card_tile_in_narrow_room_caps_icon_at_picture_rect() {
    let mut frames = Frames::new();
    let mut shapes = Vec::new();
    for _ in 0..3 {
        shapes = frames.frame_shapes(|ui| {
            let region = Rect::from_min_size(pos2(0.0, 0.0), vec2(60.0, 100.0));
            in_region(ui, region, |ui| {
                Tile::new("Narrow").card().paper(Color32::WHITE).icon(craft_behavior::IconId::new("file")).icon_zoom(20.0).show(ui);
            });
        });
    }
    let paper_rect = shapes
        .iter()
        .find_map(|s| match s {
            Shape::Rect(r) if r.fill == Color32::WHITE => Some(r.rect),
            _ => None,
        })
        .expect("paper fill exists");
    let glyphs: Vec<Rect> = shapes.iter().filter(|s| matches!(s, Shape::Mesh(_))).map(Shape::visual_bounding_rect).collect();
    let icon_bounds = glyphs.into_iter().fold(Rect::NOTHING, |a, b| a.union(b));
    assert!(paper_rect.expand(0.5).contains_rect(icon_bounds), "icon {icon_bounds:?} is inside narrow paper {paper_rect:?}");
}

/// A source card's glyph leads from the picture's top corner at the reading start: in a picture taller than the glyph,
/// the room left open lies under the glyph, between it and the name, not above it.
#[trial]
fn a_source_cards_glyph_stands_at_the_top_of_its_picture() {
    use craft_behavior::{IconId, keyed};
    use craft_ui::contract::ShowCollection as _;
    use craft_ui::list::ThumbSize;
    use craft_ui::primitives::IconSpec;
    use craft_ui::testing::Fixture;
    use craft_ui::tile_grid::{GridZoom, TileGrid};
    // Five glyphs wide and two high: the picture is taller than its glyph.
    let mut fixture = Fixture::new(|ui| {
        let keys = [0_usize];
        let source = keyed(&keys, |key: &usize| *key);
        let _ = TileGrid::new("Sources")
            .card()
            .card_text(CardText::Source)
            .thumb_size(ThumbSize::Large)
            .zoom(GridZoom::Fixed(5.0))
            .aspect(2.5)
            .detail_line()
            .natural_height(true)
            .show_items(ui, &source, &mut |_, _| Tile::new("Browse files").icon(IconSpec::svg(IconId::new("folder"))).detail("From disk"));
    });
    fixture.room(vec2(600.0, 400.0)).settle();
    let tile = fixture.by_role(craft_ui::contract::Role::LIST_ITEM).first().expect("the card shows").rect;
    let shapes = fixture.frame_shapes();
    let glyph = shapes
        .iter()
        .filter(|s| matches!(s, Shape::Mesh(_)))
        .map(Shape::visual_bounding_rect)
        .filter(|rect| tile.contains_rect(*rect))
        .fold(Rect::NOTHING, |a, b| a.union(b));
    let name = fixture.texts().iter().find(|line| line.text == "Browse files").expect("the name is painted").rect;
    assert!(glyph.is_positive(), "the glyph is painted on the card {tile:?}");
    let (above, under) = (glyph.top() - tile.top(), name.top() - glyph.bottom());
    // A glyph centred in the picture would split the open room evenly round it; at the top, the room lies under it.
    assert!(under > 2.0 * above, "the open room lies under the glyph ({under}), not round it ({above} above): {glyph:?} over {name:?} in {tile:?}");
    assert!(glyph.left() - tile.left() < tile.right() - glyph.right(), "the glyph leads at the reading start: {glyph:?} in {tile:?}");
}

/// A source card stands its name the roomy padding (`space.pad.roomy`) in from its start edge, a larger target than a
/// file card's control padding.
#[trial]
fn a_source_card_stands_its_name_the_roomy_padding_in() {
    use craft_behavior::{IconId, keyed};
    use craft_ui::contract::ShowCollection as _;
    use craft_ui::list::ThumbSize;
    use craft_ui::primitives::IconSpec;
    use craft_ui::testing::Fixture;
    use craft_ui::tile_grid::{GridZoom, TileGrid};
    let roomy = std::rc::Rc::new(std::cell::Cell::new(0.0_f32));
    let seen = roomy.clone();
    let mut fixture = Fixture::new(move |ui| {
        seen.set(craft_ui::runtime::env::Env::of(ui).tokens.space.pad.roomy);
        let keys = [0_usize];
        let source = keyed(&keys, |key: &usize| *key);
        let _ = TileGrid::new("Sources")
            .card()
            .card_text(CardText::Source)
            .thumb_size(ThumbSize::Large)
            .zoom(GridZoom::Fixed(5.0))
            .aspect(2.5)
            .detail_line()
            .natural_height(true)
            .show_items(ui, &source, &mut |_, _| Tile::new("Browse files").icon(IconSpec::svg(IconId::new("folder"))).detail("From disk"));
    });
    fixture.room(vec2(600.0, 400.0)).settle();
    let tile = fixture.by_role(craft_ui::contract::Role::LIST_ITEM).first().expect("the card shows").rect;
    let name = fixture.texts().iter().find(|line| line.text == "Browse files").expect("the name is painted").rect;
    let inset = name.left() - tile.left();
    assert!(inset >= roomy.get() - 0.5, "the name stands {inset} in from the card's edge, at least the roomy padding {}", roomy.get());
}

/// A page card's name wraps onto a second line, centred, where one line would cut it, and the detail follows the name
/// inside the card, whether the name took one line or two.
#[trial]
fn a_page_card_wraps_its_name_and_sets_the_detail_under_it() {
    let shown = |name: &'static str| {
        let mut frames = Frames::new();
        let mut tile = Rect::NOTHING;
        for _ in 0..3 {
            frames.frame(Vec::new(), |ui| {
                let region = Rect::from_min_size(pos2(0.0, 0.0), vec2(300.0, 300.0));
                tile = in_region(ui, region, |ui| {
                    Tile::new(name).card().card_text(CardText::Page).detail("1080 × 1080 px").page(1080.0, 1080.0).show(ui).response.rect
                });
            });
        }
        let texts = frames.texts();
        let name = texts.iter().find(|line| line.text == name).expect("the name is painted").rect;
        let detail = texts.iter().find(|line| line.text == "1080 × 1080 px").expect("the detail is painted").rect;
        (tile, name, detail)
    };
    let (_, short, short_detail) = shown("Letter");
    let long_name = "Social Square Post 1080×1080 for every network";
    let (tile, long, detail) = shown(long_name);
    assert!(long.height() > short.height() * 1.5, "the long name takes a second line: {long:?} against {short:?}");
    assert!((long.center().x - tile.center().x).abs() <= 1.0, "the name is centred: {long:?} in {tile:?}");
    for (name, detail) in [(short, short_detail), (long, detail)] {
        assert!(
            detail.top() >= name.bottom() - 1.0 && detail.top() - name.bottom() < short.height(),
            "the detail follows the name: {detail:?} under {name:?}"
        );
        assert!(tile.contains_rect(detail), "the detail is inside the card: {detail:?} in {tile:?}");
    }
}

/// A wrapped caption shows a name too long for one line whole on two, centred under the picture and inside the tile,
/// where the one-line caption cuts it; a short name keeps one line and the tile the same height.
#[trial]
fn a_wrapped_caption_sets_a_long_name_on_two_lines() {
    let shown = |name: &'static str, place: CaptionPlace| {
        let mut frames = Frames::new();
        let mut tile = Rect::NOTHING;
        for _ in 0..3 {
            frames.frame(Vec::new(), |ui| {
                let region = Rect::from_min_size(pos2(0.0, 0.0), vec2(180.0, 300.0));
                tile = in_region(ui, region, |ui| Tile::new(name).caption(place).thumb(ThumbAspect::new(16, 9), |_, _| {}).show(ui).response.rect);
            });
        }
        let texts = frames.texts();
        let line = texts.iter().find(|line| line.text == name).expect("the name is painted");
        (tile, line.elided, line.rect)
    };
    let long_name = "Sample deck: Northern Lights over the harbour";
    let (_, cut, _) = shown(long_name, CaptionPlace::Below);
    assert!(cut, "the one-line caption cuts the long name");
    let (short_tile, _, short) = shown("Slate", CaptionPlace::BelowWrapped);
    let (tile, elided, long) = shown(long_name, CaptionPlace::BelowWrapped);
    assert!(!elided, "the wrapped caption shows the whole name");
    assert!(long.height() > short.height() * 1.5, "the long name takes a second line: {long:?} against {short:?}");
    assert!((long.center().x - tile.center().x).abs() <= 1.0, "the name is centred: {long:?} in {tile:?}");
    assert!(tile.contains_rect(long), "the name is inside the tile: {long:?} in {tile:?}");
    assert_eq!(short_tile.height(), tile.height(), "the band keeps both lines whatever the name");
}

/// A wrapped caption keeps a line for the detail under the name's lines, so a two-line name and its detail both stay
/// inside the tile, and the band grows by that line over a wrapped caption without a detail.
#[trial]
fn a_wrapped_caption_keeps_room_for_its_detail_line() {
    let shown = |detail: Option<&'static str>| {
        let mut frames = Frames::new();
        let mut tile = Rect::NOTHING;
        for _ in 0..3 {
            frames.frame(Vec::new(), |ui| {
                let region = Rect::from_min_size(pos2(0.0, 0.0), vec2(180.0, 300.0));
                tile = in_region(ui, region, |ui| {
                    let tile = Tile::new("Sample deck: Northern Lights over the harbour")
                        .caption(CaptionPlace::BelowWrapped)
                        .thumb(ThumbAspect::new(16, 9), |_, _| {});
                    let tile = match detail {
                        Some(detail) => tile.detail(detail),
                        None => tile,
                    };
                    tile.show(ui).response.rect
                });
            });
        }
        let detail = detail.and_then(|detail| frames.texts().iter().find(|line| line.text == detail).map(|line| line.rect));
        (tile, detail)
    };
    let (plain, _) = shown(None);
    let (tile, detail) = shown(Some("00:00:12:00"));
    let detail = detail.expect("the detail is painted");
    assert!(tile.contains_rect(detail), "the detail is inside the tile: {detail:?} in {tile:?}");
    assert!(tile.height() > plain.height(), "the band grows by the detail line: {tile:?} against {plain:?}");
}

/// A body caption sets the name of a tile that is not a card taller than the default small caption, and the tile
/// grows its caption band to hold it, so the name stays inside the tile.
#[trial]
fn a_body_caption_sets_the_name_larger_inside_a_taller_tile() {
    let shown = |caption_type: CaptionType| {
        let mut frames = Frames::new();
        let mut tile = Rect::NOTHING;
        for _ in 0..3 {
            frames.frame(Vec::new(), |ui| {
                let region = Rect::from_min_size(pos2(0.0, 0.0), vec2(180.0, 300.0));
                tile = in_region(ui, region, |ui| {
                    Tile::new("Slate").caption_type(caption_type).thumb(ThumbAspect::new(16, 9), |_, _| {}).show(ui).response.rect
                });
            });
        }
        let name = frames.texts().iter().find(|line| line.text == "Slate").expect("the name is painted").rect;
        (tile, name)
    };
    let (small_tile, small) = shown(CaptionType::Small);
    let (body_tile, body) = shown(CaptionType::Body);
    assert!(body.height() > small.height(), "the body name is taller: {body:?} against {small:?}");
    assert!(body_tile.height() > small_tile.height(), "the tile grows with its name: {body_tile:?} against {small_tile:?}");
    assert!(body_tile.contains_rect(body), "the name is inside the tile: {body:?} in {body_tile:?}");
}

/// Rich item content stays out of the grid until the pointer rests long enough to open its tooltip layer.
#[trial]
fn an_items_painted_tip_shows_after_the_pointer_rests_on_it() {
    use craft_behavior::keyed;
    use craft_ui::contract::ShowCollection as _;
    use craft_ui::contract::tooltip::DELAY;
    use craft_ui::display::Text;
    use craft_ui::runtime::env::Label;
    use craft_ui::runtime::overlay::{self, OpenFilter};
    use craft_ui::testing::{Fixture, pointer};
    use craft_ui::tile_grid::TileGrid;
    use std::cell::Cell;
    use std::rc::Rc;

    let detail = Label::from("A painted preview with document details");
    let content = detail.clone();
    let layer = Rc::new(Cell::new(None::<egui::LayerId>));
    let painted_on = layer.clone();
    let twice = Rc::new(Cell::new(false));
    let discard = twice.clone();
    let mut fixture = Fixture::new(move |ui| {
        let keys = [0u64];
        let source = keyed(&keys, |key: &u64| *key);
        let _ = TileGrid::new("Documents").show_items(ui, &source, &mut |_, cx| {
            let detail = content.clone();
            let painted_on = painted_on.clone();
            cx.tip(move |ui| {
                painted_on.set(Some(ui.layer_id()));
                Text::new(detail).show(ui);
            });
            Tile::new("Preview")
        });
        if discard.get() && ui.ctx().current_pass_index() == 0 {
            ui.ctx().request_discard("a rich item tooltip must also paint on the input-free second pass");
        }
    });
    fixture.settle();
    let tile = fixture.by_label("Preview").expect("the grid shows its tile");
    fixture.frame(vec![pointer::moved(tile.center())]);
    assert!(!overlay::any_open(fixture.ctx(), OpenFilter::Any), "moving onto the tile does not open its tooltip");
    assert!(!fixture.texts().iter().any(|run| run.text == detail.as_str()), "the rich content is hidden before the delay");
    // Each frame advances 1/60 s; half the delay leaves room for the settling frames too.
    fixture.advance(DELAY / 2.0).settle();
    assert!(!overlay::any_open(fixture.ctx(), OpenFilter::Any), "the tooltip stays hidden while the rest is too short");
    assert!(!fixture.texts().iter().any(|run| run.text == detail.as_str()), "the rich content does not paint early");
    twice.set(true);
    fixture.advance(DELAY).settle();
    twice.set(false);
    assert!(overlay::any_open(fixture.ctx(), OpenFilter::Any), "the rest opens the rich content's layer");
    let painted = fixture.texts().iter().find(|run| run.text == detail.as_str()).expect("the tooltip paints the ItemCx::tip content");
    assert_eq!(layer.get().map(|layer| layer.order), Some(egui::Order::Tooltip), "the rich content paints on the tooltip layer");
    assert!(!tile.rect.contains(painted.rect.center()), "the rich content is outside the tile's face");
}

/// A `PageTile` card paints a veil of the scrim at the theme's tint opacity over the whole card at rest, and a `Page`
/// card paints no fill of its own.
#[trial]
fn a_page_tile_card_rests_on_a_tile_and_a_page_card_does_not() {
    use craft_ui::runtime::env::Env;
    // The scrim and the fills of the rects that cover the whole card.
    let shown = |text: CardText| {
        let mut frames = Frames::new();
        let (mut tile, mut scrim, mut shapes) = (Rect::NOTHING, Color32::TRANSPARENT, Vec::new());
        for _ in 0..3 {
            shapes = frames.frame_shapes(|ui| {
                let [r, g, b, a] = Env::of(ui).tokens.tokens().color.surface.scrim.0;
                scrim = Color32::from_rgba_unmultiplied(r, g, b, a);
                let region = Rect::from_min_size(pos2(0.0, 0.0), vec2(300.0, 300.0));
                tile = in_region(ui, region, |ui| {
                    Tile::new("Letter").card().card_text(text).detail("8.5 × 11 in").page(612.0, 792.0).show(ui).response.rect
                });
            });
        }
        let covering: Vec<Color32> = shapes
            .iter()
            .filter_map(|shape| match shape {
                Shape::Rect(rect) if rect.rect.contains_rect(tile.shrink(1.0)) && tile.expand(1.0).contains_rect(rect.rect) => Some(rect.fill),
                _ => None,
            })
            .collect();
        (scrim, covering)
    };
    let (scrim, covering) = shown(CardText::PageTile);
    let tint = (f32::from(scrim.a()) * Opacity::TINT + 0.5) as u8;
    let veil = |fill: &Color32| fill.a() == tint && fill.to_opaque() == scrim.to_opaque();
    assert!(covering.iter().any(veil), "a page tile card rests on a veil of the scrim {scrim:?} at alpha {tint}: {covering:?}");
    let (_, covering) = shown(CardText::Page);
    assert!(covering.iter().all(|fill| *fill == Color32::TRANSPARENT), "a page card lies flat, with no fill of its own: {covering:?}");
}

/// Corner badges never cover the tile's edge or one another: at every width each badge shown lies inside the tile and
/// apart from the others, and one that would leave the picture or touch another corner's is left out. On plates
/// (`BadgeLook::Plate`) the badges of a corner run along the picture's edge, so on a card they all show, in one row.
#[trial]
fn corner_badges_stay_inside_the_tile_and_apart() {
    use craft_behavior::IconId;
    use craft_theme::variant::Tone;
    use craft_ui::list::ThumbAspect;
    use craft_ui::testing::Fixture;
    use craft_ui::tile_grid::{BadgeKind, BadgeLook, BadgeSlot, TileBadge};
    use std::cell::Cell;
    use std::rc::Rc;
    const PARTS: [&str; 4] = ["video", "audio", "sequence", "proxy"];
    for look in [BadgeLook::Pill, BadgeLook::Plate] {
        for width in [48.0, 80.0, 110.0, 240.0] {
            let rect = Rc::new(Cell::new(Rect::NOTHING));
            let seen = rect.clone();
            let mut fixture = Fixture::new(move |ui| {
                let glyph = |part: &'static str| {
                    TileBadge::new(BadgeSlot::EndBottom, BadgeKind::Glyph(IconId::new("film")), Tone::Neutral, Some(part.into())).keyed(part)
                };
                let proxy = TileBadge::new(BadgeSlot::EndTop, BadgeKind::Text("P".into()), Tone::Neutral, Some("Proxy".into())).keyed("proxy");
                let region = Rect::from_min_size(pos2(0.0, 0.0), vec2(width, 400.0));
                seen.set(in_region(ui, region, |ui| {
                    Tile::new("Clip.mov")
                        .thumb(ThumbAspect::new(16, 9), |_, _| {})
                        .badge(glyph("video"))
                        .badge(glyph("audio"))
                        .badge(glyph("sequence"))
                        .badge(proxy)
                        .badge_look(look)
                        .automation_key("clip")
                        .show(ui)
                        .response
                        .rect
                }));
            });
            fixture.settle();
            let shown: Vec<(&str, Rect)> = PARTS
                .iter()
                .filter_map(|part| {
                    let nodes = fixture.tree().find_key(&format!("clip.{part}"));
                    nodes.first().and_then(|node| fixture.tree().bounds_of(*node)).map(|bounds| (*part, bounds))
                })
                .collect();
            let tile = rect.get();
            for (at, (part, a)) in shown.iter().enumerate() {
                assert!(tile.expand(0.5).contains_rect(*a), "{look:?} at {width}: {part} {a:?} is inside the tile {tile:?}");
                for (other, b) in &shown[at + 1..] {
                    assert!(!overlap(a, b), "{look:?} at {width}: {part} {a:?} and {other} {b:?} overlap");
                }
            }
            if width >= 240.0 && look == BadgeLook::Plate {
                assert_eq!(shown.len(), PARTS.len(), "a card this wide shows every plate");
                let row = |part: &str| shown.iter().find(|(p, _)| *p == part).map(|(_, rect)| rect.center().y);
                assert_eq!(row("video"), row("audio"), "plates of one corner share a row");
            }
        }
    }
}

/// A plain tile asked for two name lines wraps a long name onto them instead of cutting it, and grows by one caption
/// line; with the default one line the name is cut and the tile keeps its height.
#[trial]
fn a_tile_with_two_name_lines_wraps_its_name_and_grows_by_a_line() {
    const NAME: &str = "Channels shuffle with a long name";
    let shown = |lines: u8| {
        let mut frames = Frames::new();
        let (mut rect, mut shapes) = (Rect::NOTHING, Vec::new());
        for _ in 0..3 {
            shapes = frames.frame_shapes(|ui| {
                let region = Rect::from_min_size(pos2(0.0, 0.0), vec2(96.0, 400.0));
                rect = in_region(ui, region, |ui| Tile::new(NAME).name_lines(lines).show(ui).response.rect);
            });
        }
        let rows = shapes
            .iter()
            .find_map(|shape| match shape {
                Shape::Text(text) if NAME.starts_with(text.galley.job.text.split('\u{2026}').next().unwrap_or_default()) => {
                    Some(text.galley.rows.len())
                }
                _ => None,
            })
            .expect("the name is painted");
        (rect, rows)
    };
    let (one, one_rows) = shown(1);
    let (two, two_rows) = shown(2);
    assert_eq!(one_rows, 1, "one line by default");
    assert_eq!(two_rows, 2, "the long name wraps onto the second line");
    assert!(two.height() > one.height(), "the tile grows by the second line: {one:?} -> {two:?}");
}

/// A glyph badge on a plate in a tone other than the neutral one draws its glyph in that tone's ink, as a media bin's
/// accent kind glyphs; a neutral one keeps the plate's light glyph.
#[trial]
fn a_toned_glyph_badge_draws_its_glyph_in_its_tone() {
    use craft_behavior::IconId;
    use craft_theme::variant::Tone;
    use craft_ui::testing::Fixture;
    use craft_ui::tile_grid::{BadgeKind, BadgeLook, BadgeSlot, TileBadge};
    fn colours(shapes: &[Shape], out: &mut Vec<Color32>) {
        for shape in shapes {
            match shape {
                Shape::Vec(inner) => colours(inner, out),
                Shape::Mesh(mesh) => out.extend(mesh.vertices.iter().map(|vertex| vertex.color)),
                _ => {}
            }
        }
    }
    let painted = |tone: Tone| {
        let mut fixture = Fixture::new(move |ui| {
            let badge = TileBadge::new(BadgeSlot::EndBottom, BadgeKind::Glyph(IconId::new("film")), tone, Some("Video".into()));
            let _ = Tile::new("Clip.mov").thumb(ThumbAspect::new(16, 9), |_, _| {}).badge(badge).badge_look(BadgeLook::Plate).show(ui);
        });
        fixture.settle();
        let mut out = Vec::new();
        colours(&fixture.frame_shapes(), &mut out);
        out
    };
    let (neutral, accent) = (painted(Tone::Neutral), painted(Tone::Accent));
    assert!(accent.iter().any(|colour| !neutral.contains(colour)), "the accent badge paints a glyph ink the neutral one does not");
}

/// What a tile with a transparent `.thumb` painter paints: the rect the painter was given, the filled rects, the
/// stroked rects, and the sunken plate when it paints one. `selected` and `hovered` ring it; `band` puts its actions in
/// a band (the Organize grid's tiles).
struct PainterTile {
    picture: Rect,
    fills: Vec<Rect>,
    strokes: Vec<Rect>,
    plate: Option<Rect>,
}

fn painter_tile(plateless: bool, band: bool, selected: bool, hovered: bool) -> PainterTile {
    use craft_ui::runtime::env::Env;
    use craft_ui::tile_grid::TileActionPlace;
    use std::cell::Cell;
    let mut frames = Frames::new();
    let painter = Cell::new(None);
    let (mut sunken, mut shapes) = (Color32::TRANSPARENT, Vec::new());
    let mut body = |ui: &mut egui::Ui| {
        let [r, g, b, a] = Env::of(ui).tokens.tokens().color.surface.sunken.0;
        sunken = Color32::from_rgba_unmultiplied(r, g, b, a);
        let region = Rect::from_min_size(pos2(20.0, 20.0), vec2(160.0, 200.0));
        in_region(ui, region, |ui| {
            // A painter whose art sits on the surface under the tile: it paints no ground of its own.
            let tile = Tile::new("Painter").thumb(ThumbAspect::SQUARE, |_, rect| painter.set(Some(rect))).selected(selected);
            let tile = if band { tile.action_place(TileActionPlace::Band) } else { tile };
            let _ = (if plateless { tile.plateless() } else { tile }).show(ui);
        });
    };
    for _ in 0..3 {
        painter.set(None);
        if hovered {
            frames.frame(vec![egui::Event::PointerMoved(pos2(100.0, 60.0))], &mut body);
        }
        shapes = frames.frame_shapes(&mut body);
    }
    let picture = painter.get().expect("the tile calls its painter");
    let fills: Vec<(Rect, Color32)> = shapes
        .iter()
        .filter_map(|shape| if let Shape::Rect(r) = shape { Some((r.rect, r.fill)).filter(|(_, fill)| fill.a() > 0) } else { None })
        .collect();
    let plate = fills.iter().find(|(rect, fill)| *fill == sunken && rect.area() > 100.0).map(|(rect, _)| *rect);
    let strokes = shapes
        .iter()
        .filter_map(|shape| if let Shape::Rect(r) = shape { (r.stroke.width > 0.0 && r.stroke.color.a() > 0).then_some(r.rect) } else { None })
        .collect();
    PainterTile { picture, fills: fills.into_iter().map(|(rect, _)| rect).collect(), strokes, plate }
}

/// A plateless tile with a transparent `.thumb` painter paints no sunken plate under it (a default one keeps it), and
/// its hover and selection rings go around the painter's rect without filling it, so the art is not flooded by the
/// accent or the muted ink.
#[trial]
fn a_plateless_painter_tile_paints_no_plate_and_its_rings_leave_the_picture_clear() {
    let default = painter_tile(false, false, false, false);
    let plate = default.plate.expect("a default tile paints the plate under its painter");
    assert!(plate.contains_rect(default.picture.shrink(1.0)), "the plate lies under the painter: {plate:?}, {:?}", default.picture);
    let plain = painter_tile(true, false, false, false);
    assert!(plain.plate.is_none(), "a plateless tile paints no plate under its painter: {:?}", plain.fills);
    for (selected, hovered) in [(false, false), (true, false), (false, true)] {
        let tile = painter_tile(true, false, selected, hovered);
        let picture = tile.picture;
        let inside = picture.shrink(1.0);
        assert!(
            !tile.fills.iter().any(|r| overlap(r, &inside)),
            "selected {selected}, hovered {hovered}: nothing fills the painter's rect {picture:?}: {:?}",
            tile.fills
        );
        if selected || hovered {
            assert!(
                tile.strokes.iter().any(|r| r.contains_rect(picture) && picture.expand(2.0).contains_rect(*r)),
                "selected {selected}, hovered {hovered}: a ring is stroked around the painter's rect: {:?}",
                tile.strokes
            );
        }
    }
}

/// A selected band tile is selected as a whole card, with no picture well of its own, and `.plateless()` changes
/// neither: the selection fill still covers the whole tile, picture included, and the selected tile paints the same
/// with it as without.
#[trial]
fn a_selected_band_tile_keeps_its_whole_card_selection_and_no_picture_well() {
    let unselected = painter_tile(false, true, false, false);
    let selected = painter_tile(false, true, true, false);
    let picture = selected.picture;
    let whole = |tile: &PainterTile| tile.fills.iter().copied().filter(|r| r.contains_rect(picture.expand(1.0))).collect::<Vec<_>>();
    assert!(whole(&unselected).is_empty(), "an unselected band tile has no fill over its picture: {:?}", unselected.fills);
    assert!(!whole(&selected).is_empty(), "a selected band tile's fill covers the whole tile, picture included: {:?}", selected.fills);
    for tile in [&unselected, &selected] {
        assert!(tile.plate.is_none(), "a band tile paints no picture well: {:?}", tile.fills);
        let wells: Vec<_> = tile.fills.iter().filter(|r| overlap(r, &picture.shrink(1.0)) && !r.contains_rect(picture.expand(1.0))).collect();
        assert!(wells.is_empty(), "no fill sits on the picture alone: {wells:?}");
    }
    let plateless = painter_tile(true, true, true, false);
    assert_eq!(plateless.picture, selected.picture, "plateless moves no band picture");
    assert_eq!(plateless.fills, selected.fills, "plateless changes no band tile's fills");
    assert_eq!(plateless.strokes, selected.strokes, "plateless changes no band tile's outline or frame");
}

/// On a tile as small as RAW Develop's filmstrip shows, the stars have no room: the flag and the label's dot still show,
/// and stars alone leave no empty bar over the picture (photocraft#27673).
#[trial]
fn a_tile_too_small_for_its_stars_keeps_flag_and_label_and_shows_no_empty_bar() {
    let (_, glyphs, dots) = badges(57.0);
    assert_eq!((glyphs.len(), dots.len()), (1, 1), "the flag and the dot show without the stars");

    let painted = |rating: Option<u8>| {
        let mut frames = Frames::new();
        let mut shapes = Vec::new();
        for _ in 0..3 {
            shapes = frames.frame_shapes(|ui| {
                in_region(ui, Rect::from_min_size(pos2(0.0, 0.0), vec2(57.0, 400.0)), |ui| {
                    let tile = Tile::new("IMG_0002.jpg").bar(BadgeVisibility::Always);
                    match rating {
                        Some(stars) => tile.rating(stars).show(ui),
                        None => tile.show(ui),
                    };
                });
            });
        }
        shapes.iter().map(Shape::visual_bounding_rect).filter(|rect| rect.is_positive()).count()
    };
    assert_eq!(painted(Some(3)), painted(None), "a bar with nothing on it is not drawn");
}
