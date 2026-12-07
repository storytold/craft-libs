//! The library's photo grid, its toolbar and the filmstrip: one `TileGrid` over the photos at two sizes.

use craft_behavior::{Selection, keyed};
use craft_theme::Srgba;
use craft_ui::choice::Segmented;
use craft_ui::contract::{Entry, Show as _, ShowCollection as _, ShowContainer as _, Tracked, bind_tracked};
use craft_ui::layout_components::Row;
use craft_ui::list::ThumbAspect;
use craft_ui::pickers::Select;
use craft_ui::runtime::env::Env;
use craft_ui::testing::pictures::StoryPictures;
use craft_ui::tile_grid::{CaptionPlace, GridEvent, GridZoom, RatingKeys, ThumbnailSlider, Tile, TileGrid, TileZoom};
use egui::Ui;

/// Photos in the library.
const PHOTOS: usize = 48;
/// The filmstrip's tile size factor.
const FILM_ZOOM: f64 = 0.35;
/// The photo that starts selected.
const FIRST: usize = 6;

/// How the grid's photos are ordered.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, craft_ui::contract::PlainData)]
enum Sort {
    #[default]
    CaptureTime,
    Name,
    Rating,
}

/// The view modes of the toolbar.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, craft_ui::contract::PlainData)]
enum View {
    #[default]
    Grid,
    Loupe,
    Compare,
    Survey,
}

/// What the grid, the toolbar and the filmstrip share.
#[derive(Clone, Debug, PartialEq, craft_ui::contract::PlainData)]
pub(super) struct Library {
    selection: Selection<usize>,
    ratings: Vec<u8>,
    zoom: f64,
    sort: Sort,
    view: View,
}

impl Default for Library {
    fn default() -> Self {
        let ratings = (0..PHOTOS).map(|key| (key.wrapping_mul(2_654_435_761) >> 7) as u8 % 6).collect();
        Library { selection: Selection::new(vec![FIRST], Some(FIRST), Some(FIRST)), ratings, zoom: 1.0, sort: Sort::default(), view: View::default() }
    }
}

fn aspect(key: usize) -> ThumbAspect {
    [ThumbAspect::new(3, 2), ThumbAspect::SQUARE, ThumbAspect::new(3, 4), ThumbAspect::new(16, 9)][key % 4]
}

/// Photo `key`: its picture, rating, and from the key the odd pick, reject and colour label.
fn photo(pictures: &StoryPictures, labels: &[Srgba; 4], key: usize, rating: u8) -> Tile<'static> {
    use craft_ui::tile_grid::TileFlag;
    let mut tile = Tile::new(format!("IMG_{:04}", key + 1)).thumb(aspect(key), pictures.thumb(key as u64)).rating(rating);
    if key.is_multiple_of(11) {
        tile = tile.flag(TileFlag::Picked);
    }
    if key.is_multiple_of(17) && key > 0 {
        tile = tile.flag(TileFlag::Rejected).rejected();
    }
    if key.is_multiple_of(5) {
        tile = tile.label_color(labels[key / 5 % 4]);
    }
    tile
}

/// The colour labels, from the theme's categorical series.
fn labels(ui: &Ui) -> [Srgba; 4] {
    let tokens = Env::of(ui).tokens.clone();
    std::array::from_fn(|at| Srgba::from(tokens.color.data.series[at]))
}

fn show_photos(library: &mut &mut Tracked<Library>, ui: &mut Ui, name: &'static str, strip: bool) {
    let pictures = StoryPictures::of(ui.ctx());
    let labels = labels(ui);
    let keys: Vec<usize> = (0..PHOTOS).collect();
    let source = keyed(&keys, |key: &usize| *key);
    let ratings = library.ratings.clone();
    let events = {
        let (selection, zoom) = bind_tracked!(library => selection, zoom);
        let grid = TileGrid::new(name).selection(selection).rating_keys(RatingKeys::CommandDigits);
        let out = if strip {
            grid.justified()
                .max_rows(1)
                .caption(CaptionPlace::None)
                .zoom(GridZoom::Fixed(FILM_ZOOM))
                .show_items(ui, &source, &mut |key, _| photo(&pictures, &labels, *key, ratings[*key]))
        } else {
            grid.zoom(GridZoom::Bound(zoom, TileZoom::Ladder)).show_items(ui, &source, &mut |key, _| photo(&pictures, &labels, *key, ratings[*key]))
        };
        out.events
    };
    for event in events {
        if let GridEvent::Rate { keys, rating, .. } = event {
            for key in keys {
                library.ratings[key] = rating;
            }
        }
    }
}

/// The photo grid.
pub(super) fn grid(library: &mut &mut Tracked<Library>, ui: &mut Ui) {
    show_photos(library, ui, "Library", false);
}

/// The filmstrip: the same photos in one row, the selection shared with the grid.
pub(super) fn filmstrip(library: &mut &mut Tracked<Library>, ui: &mut Ui) {
    show_photos(library, ui, "Filmstrip", true);
}

/// The grid's toolbar: view modes, sort order and the thumbnail size.
pub(super) fn toolbar(library: &mut &mut Tracked<Library>, ui: &mut Ui) {
    let views = [View::Grid, View::Loupe, View::Compare, View::Survey].map(|view| Entry::new(view, format!("{view:?}")));
    let sorts = [Sort::CaptureTime, Sort::Name, Sort::Rating].map(|sort| {
        Entry::new(
            sort,
            match sort {
                Sort::CaptureTime => "Capture Time",
                Sort::Name => "File Name",
                Sort::Rating => "Rating",
            },
        )
    });
    let (mut view, mut sort, mut zoom) = bind_tracked!(library => view, sort, zoom);
    Row::new().fill_width().show(ui, |ui, _| {
        Segmented::new("View", view.reborrowed(), &views).show(ui);
        Select::new("Sort", sort.reborrowed(), &sorts).show(ui);
        ThumbnailSlider::new("Thumbnails", zoom.reborrowed(), TileZoom::Ladder).show(ui);
    });
}
