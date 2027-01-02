//! Cell sizes: a grid sizes content cells from what its tiles measure and keeps that measure while nothing it reads
//! changes, and packs tiles without a caption closer than captioned ones.

use craft_behavior::{DisplayOrder, IconId, ItemSource, keyed};
use craft_ui::contract::{Props as _, ShowCollection as _, Sizing};
use craft_ui::primitives::IconSpec;
use craft_ui::testing::{Fixture, pointer, trial, widest_runs};
use craft_ui::tile_grid::{CaptionPlace, TailRow, Tile, TileActionPlace, TileGrid, TileGroup};
use egui::Vec2;
use std::cell::Cell;
use std::rc::Rc;

const KEYS: [usize; 12] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11];

#[trial]
fn band_tile_check_does_not_cover_its_picture() {
    let picture = Rc::new(Cell::new(egui::Rect::NOTHING));
    let painted = Rc::clone(&picture);
    let mut fixture = Fixture::new(move |ui| {
        let source = keyed(&KEYS[..1], |key: &usize| *key);
        let _ = TileGrid::new("Pages").checks(true).action_place(TileActionPlace::Band).show_items(ui, &source, &mut |_, _| {
            let painted = Rc::clone(&painted);
            Tile::new("Page").thumb(craft_ui::list::ThumbAspect::SQUARE, move |_, rect| painted.set(rect))
        });
    });
    fixture.room(Vec2::new(600.0, 400.0)).settle();
    let check = fixture.by_role(craft_ui::contract::Role::CHECK_BOX).first().expect("page check").rect;
    assert!(check.bottom() <= picture.get().top(), "check {check:?} overlaps picture {:?}", picture.get());
}

/// The pointer over a grid tile's picture reports where along it the pointer is, so a host can scrub the item's media
/// by hovering: further along the picture reads further along.
#[trial]
fn hovering_a_grid_tiles_picture_reports_how_far_along_it_the_pointer_is() {
    use craft_ui::contract::CollectionEvent;
    use craft_ui::tile_grid::TilePartEvent;
    use std::cell::RefCell;
    let picture = Rc::new(Cell::new(egui::Rect::NOTHING));
    let painted = Rc::clone(&picture);
    let scrubs = Rc::new(RefCell::new(Vec::new()));
    let seen = Rc::clone(&scrubs);
    let mut fixture = Fixture::new(move |ui| {
        let source = keyed(&KEYS[..2], |key: &usize| *key);
        // A media bin's grid: its tiles rename, delete and reorder by drag.
        let grid = TileGrid::new("Clips").detail_line().rename(true).deletable(true).reorder(craft_ui::contract::ReorderRule::new());
        let out = grid.show_items(ui, &source, &mut |key, _| {
            let (painted, first) = (Rc::clone(&painted), *key == 0);
            Tile::new(format!("Clip {key}")).thumb(craft_ui::list::ThumbAspect::SQUARE, move |_, rect| {
                if first {
                    painted.set(rect);
                }
            })
        });
        seen.borrow_mut().extend(out.response.events.into_iter().filter_map(|event| match event {
            CollectionEvent::Item(0, TilePartEvent::Scrub(fraction)) => Some(fraction),
            _ => None,
        }));
    });
    fixture.room(Vec2::new(600.0, 400.0)).settle();
    let rect = picture.get();
    let mut along = |fraction: f32| {
        scrubs.borrow_mut().clear();
        fixture.frame(vec![pointer::moved(egui::pos2(rect.left() + rect.width() * fraction, rect.center().y))]).settle();
        scrubs.borrow().last().copied()
    };
    let early = along(0.25).expect("hovering the picture a quarter in scrubs");
    let late = along(0.75).expect("hovering it three quarters in scrubs");
    assert!(early < late, "further along the picture reads further along: {early} then {late}");
}

fn icon_grid(content_cells: bool) -> Fixture {
    let mut fixture = Fixture::new(move |ui| {
        let source = keyed(&KEYS, |key: &usize| *key);
        let grid = TileGrid::new("Icons").caption(CaptionPlace::None).rows_stamp(1);
        let grid = if content_cells { grid.content_cells() } else { grid };
        let _ = grid.show_items(ui, &source, &mut |key, _| Tile::new(format!("Icon {key}")).icon(IconSpec::svg(IconId::new("settings"))));
    });
    fixture.room(Vec2::new(600.0, 400.0));
    fixture.settle();
    fixture
}

/// Icon tiles in content cells are as large as their icon and its inset, so a row holds more of them than of the
/// thumbnail-sized cards a grid uses otherwise; a settled grid moves the pointer over them without measuring a tile.
#[trial]
fn content_cells_fit_the_icons_and_keep_their_measure() {
    let width = |fixture: &Fixture| fixture.by_label("Icon 0").expect("the first tile has a node").rect.width();
    let mut cells = icon_grid(true);
    let thumbs = icon_grid(false);
    assert!(width(&cells) < width(&thumbs), "content cells are smaller than thumbnail cards");
    let row = |fixture: &Fixture| {
        let top = fixture.by_label("Icon 0").expect("tile").rect.top();
        KEYS.iter().filter(|key| fixture.by_label(&format!("Icon {key}")).is_some_and(|tile| (tile.rect.top() - top).abs() < 0.5)).count()
    };
    assert!(row(&cells) > row(&thumbs), "a row holds more content cells than thumbnail cards");
    let over = cells.by_label("Icon 1").expect("tile").center();
    cells.frame(vec![pointer::moved(over)]);
    assert!(widest_runs(cells.ctx()).is_empty(), "a pointer move measured the tiles again: {:?}", widest_runs(cells.ctx()));
}

/// Shows a field with a grid whose first tile is an icon and whose other tiles are pictures. The cells take their size
/// from the tiles while `content_cells` is true. Each call of the returned closure runs three frames and gives the
/// narrowest width at which they painted a picture.
fn narrowest_picture(content_cells: Rc<Cell<bool>>) -> impl FnMut() -> f32 {
    use craft_ui::contract::ShowContainer as _;
    use craft_ui::form::Field;
    use craft_ui::list::ThumbAspect;
    use std::cell::RefCell;

    let keys: Vec<usize> = (0..200).collect();
    let widths = Rc::new(RefCell::new(Vec::<f32>::new()));
    let painted = Rc::clone(&widths);
    let mut fixture = Fixture::new(move |ui| {
        let source = keyed(&keys, |key: &usize| *key);
        let _ = Field::new("Pictures").show(ui, |ui, _| {
            let grid = TileGrid::new("Pictures").caption(CaptionPlace::None).rows_stamp(1);
            let grid = if content_cells.get() { grid.content_cells() } else { grid };
            let _ = grid.show_items(ui, &source, &mut |key, _| {
                let tile = Tile::new(format!("Picture {key}"));
                if *key == 0 {
                    tile.icon(IconSpec::svg(IconId::new("settings")))
                } else {
                    let painted = Rc::clone(&painted);
                    tile.thumb(ThumbAspect::SQUARE, move |_, rect| painted.borrow_mut().push(rect.width()))
                }
            });
        });
    });
    fixture.room(Vec2::new(600.0, 200.0)).settle();
    move || {
        widths.borrow_mut().clear();
        fixture.idle(3);
        widths.borrow().iter().copied().fold(f32::INFINITY, f32::min)
    }
}

/// A grid under a label measures its first tile for the narrowest width of the label's control. When its cells begin to
/// take their size from the tiles, they take it from the largest tile, in the first pass already.
#[trial]
fn cells_that_begin_to_fit_their_tiles_take_the_size_of_the_largest() {
    let mut fitted_from_the_start = narrowest_picture(Rc::new(Cell::new(true)));
    let expected = fitted_from_the_start();
    let content_cells = Rc::new(Cell::new(false));
    let mut narrowest = narrowest_picture(Rc::clone(&content_cells));
    narrowest();
    content_cells.set(true);
    let now = narrowest();
    assert!((now - expected).abs() < 0.5, "a picture is {now} wide, and {expected} in a grid whose cells always fit their tiles");
}

/// Counts tile key reads and lets the source advertise its direct lookup.
struct CountedTiles<'a> {
    reads: &'a Cell<usize>,
    indexed: bool,
}

impl DisplayOrder<usize> for CountedTiles<'_> {
    fn len(&self) -> usize {
        KEYS.len()
    }

    fn key(&self, at: usize) -> usize {
        self.reads.set(self.reads.get() + 1);
        KEYS[at]
    }

    fn index_of(&self, key: &usize) -> Option<usize> {
        (*key < self.len()).then_some(*key)
    }
}

impl ItemSource<usize> for CountedTiles<'_> {
    fn indexed_auto_rows(&self) -> bool {
        self.indexed
    }
}

/// Measuring a stamped content-cell grid skips caller position lookups for the group and tail rows.
#[trial]
fn group_and_tail_rows_do_not_scan_the_tile_source_for_caller_positions() {
    let reads_in_first_frame = |indexed| {
        let reads = Rc::new(Cell::new(0));
        let counted = Rc::clone(&reads);
        let mut fixture = Fixture::new(move |ui| {
            let source = CountedTiles { reads: &counted, indexed };
            let groups = [TileGroup::new(100, 0, source.len(), "Group")];
            let tail = [TailRow::new(101, "Add tile")];
            let _ = TileGrid::new("Icons").caption(CaptionPlace::None).content_cells().rows_stamp(1).groups(&groups).tail(&tail).show_items(
                ui,
                &source,
                &mut |key, _| Tile::new(format!("Icon {key}")).icon(IconSpec::svg(IconId::new("settings"))),
            );
        });
        fixture.room(Vec2::new(600.0, 400.0)).frame(Vec::new());
        reads.get()
    };
    let indexed_reads = reads_in_first_frame(true);
    assert!(indexed_reads > 0, "the grid reads its tile keys");
    // Looking up a section key would read every tile key when the source does not advertise an index.
    assert_eq!(reads_in_first_frame(false), indexed_reads, "section stops do not add tile key reads");
}

/// A content-sized grid of `count` icon cells that asks for nine columns, with an empty text.
fn nine_columns(count: usize) -> Fixture {
    let mut fixture = Fixture::new(move |ui| {
        let source = keyed(&KEYS[..count], |key: &usize| *key);
        let grid = TileGrid::new("Icons")
            .caption(CaptionPlace::None)
            .content_cells()
            .card_columns(9)
            .sizing(Sizing::Content)
            .empty("No icons match.")
            .rows_stamp(1);
        let _ = grid.show_items(ui, &source, &mut |key, _| Tile::new(format!("Icon {key}")).icon(IconSpec::svg(IconId::new("settings"))));
    });
    fixture.room(Vec2::new(1600.0, 400.0));
    fixture.settle();
    fixture
}

/// With no tiles there is no cell to size the asked columns from: an empty content-cell grid is no wider than the same
/// grid with its columns full, not as wide as the columns of thumbnail cards.
#[trial]
fn an_empty_content_cell_grid_asks_no_wider_than_its_full_columns() {
    let width = |fixture: &Fixture| fixture.by_label("Icons").expect("the grid has a node").rect.width();
    let (full, empty) = (nine_columns(9), nine_columns(0));
    assert!(width(&empty) <= width(&full), "the empty grid ({}) is wider than its full columns ({})", width(&empty), width(&full));
}

fn photo_grid(caption: CaptionPlace) -> Fixture {
    let mut fixture = Fixture::new(move |ui| {
        let source = keyed(&KEYS, |key: &usize| *key);
        let grid = TileGrid::new("Photos").caption(caption).rows_stamp(1);
        let _ = grid.show_items(ui, &source, &mut |key, _| Tile::new(format!("Photo {key}")));
    });
    fixture.room(Vec2::new(600.0, 400.0));
    fixture.settle();
    fixture
}

/// Tiles without a caption pack closer than captioned tiles of the same picture size: neighbours in a row are nearer.
#[trial]
fn bare_tiles_pack_closer_than_captioned_tiles() {
    let pitch = |fixture: &Fixture| {
        let at = |key: usize| fixture.by_label(&format!("Photo {key}")).expect("the tile has a node").rect;
        assert!((at(0).top() - at(1).top()).abs() < 0.5, "the first two tiles share a row");
        (at(1).center().x - at(0).center().x).abs()
    };
    let (bare, captioned) = (photo_grid(CaptionPlace::None), photo_grid(CaptionPlace::Below));
    assert!(pitch(&bare) < pitch(&captioned), "bare tiles sit closer than captioned ones");
}

/// A thumbnail grid of `count` tiles with no content version, in a row that does not give it a width when `in_row`,
/// else on its own with `Sizing::Content`: the fixture, and how many tiles the grid built in one settled frame.
fn unstamped_grid(count: usize, in_row: bool) -> (Fixture, usize) {
    use craft_ui::contract::ShowContainer as _;
    use craft_ui::layout_components::Row;
    let keys: Vec<usize> = (0..count).collect();
    let built = Rc::new(Cell::new(0usize));
    let counted = Rc::clone(&built);
    let mut fixture = Fixture::new(move |ui| {
        let show = |ui: &mut egui::Ui| {
            let source = keyed(&keys, |key: &usize| *key);
            let grid = TileGrid::new("Glyphs").caption(CaptionPlace::None);
            let grid = if in_row { grid } else { grid.sizing(Sizing::Content) };
            let _ = grid.show_items(ui, &source, &mut |key, _| {
                counted.set(counted.get() + 1);
                Tile::new(format!("Glyph {key}"))
            });
        };
        if in_row {
            Row::new().show(ui, |ui, _| show(ui));
        } else {
            show(ui);
        }
    });
    fixture.room(Vec2::new(360.0, 600.0)).settle();
    built.set(0);
    fixture.frame(Vec::new());
    (fixture, built.get())
}

/// Thumbnail cards take their size from the zoom, so a grid that takes its width from its content builds the tiles in
/// view only: a source ten times longer builds no more tiles in a frame, and the first tile still shows.
#[trial]
fn a_thumbnail_grid_sized_from_its_content_builds_only_the_tiles_in_view() {
    for in_row in [true, false] {
        let (short, short_built) = unstamped_grid(100, in_row);
        let (_, long_built) = unstamped_grid(1000, in_row);
        assert!(short_built > 0, "the frame builds the tiles in view (in a row: {in_row})");
        assert!(short_built < 100, "a frame builds fewer tiles than the grid's 100: {short_built} (in a row: {in_row})");
        assert_eq!(long_built, short_built, "a grid of 1000 tiles builds as many tiles in a frame as one of 100 (in a row: {in_row})");
        let first = short.by_label("Glyph 0").expect("the first tile has a node");
        assert!(short.visible(&first).is_some(), "the first tile is in view (in a row: {in_row})");
        assert!(first.rect.width() > 0.0, "the grid gives its first tile room (in a row: {in_row})");
    }
}
