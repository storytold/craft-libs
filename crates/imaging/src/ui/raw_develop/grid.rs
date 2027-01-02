//! Sorting out the raws: the colour labels, the per-photo marks, the sort and the filter, the browse state the
//! workspace keeps between openings, the star bar under the preview, the bar under the filmstrip with its filter row,
//! and the grid view that replaces the preview (G).

use std::cmp::Ordering;

use craft_behavior::{IconId, Selection, SelectionChange};
use craft_theme::variant::Tone;
use craft_theme::{LabelColor, Srgba};
use craft_ui::buttons::ToggleButton;
use craft_ui::choice::{Checkbox, Rating};
use craft_ui::contract::{
    Bind, CollectionEvent, Entry, LeadSource, Props as _, SelectMode, Show as _, ShowCollection as _, ShowContainer as _, Sizing,
};
use craft_ui::display::Text;
use craft_ui::layout_components::{Row, Stack};
use craft_ui::menu::Menu;
use craft_ui::pickers::Select;
use craft_ui::primitives::IconSpec;
use craft_ui::runtime::env::{Env, Label};
use craft_ui::runtime::memory::{Remember as _, SaveKey, run_value, set_run_value};
use craft_ui::tile_grid::{BadgeKind, BadgeSlot, GridEvent, GridZoom, ThumbnailSlider, TileBadge, TileGrid, TileZoom};
use egui::Ui;

use super::filmstrip::{MenuOpen, Order, PhotoMenu, RawFilmItem, held_for_menu, keep_shown, strip_menu, tile_of};
use super::words::RawDevelopWords;

/// A photo's colour label, with the reference application's names and keys (6 to 9, Ctrl+Shift+0).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub enum RawLabel {
    /// Red, key 6.
    Select,
    /// Yellow, key 7.
    Second,
    /// Green, key 8.
    Approved,
    /// Blue, key 9.
    Review,
    /// Purple, Ctrl+Shift+0.
    ToDo,
}

impl RawLabel {
    /// Every label, in menu order.
    pub const ALL: [RawLabel; 5] = [RawLabel::Select, RawLabel::Second, RawLabel::Approved, RawLabel::Review, RawLabel::ToDo];

    /// The name a sidecar's `xmp:Label` holds.
    pub const fn xmp_name(self) -> &'static str {
        match self {
            RawLabel::Select => "Select",
            RawLabel::Second => "Second",
            RawLabel::Approved => "Approved",
            RawLabel::Review => "Review",
            RawLabel::ToDo => "To Do",
        }
    }

    /// The label a sidecar's `xmp:Label` names, by its name or its colour (other applications write `Red`, …); `None`
    /// for any other text.
    pub fn from_xmp(name: &str) -> Option<RawLabel> {
        let name = name.trim();
        RawLabel::ALL.into_iter().find(|label| {
            label.xmp_name().eq_ignore_ascii_case(name)
                || label.color_name().eq_ignore_ascii_case(name)
                || (*label == RawLabel::ToDo && name.eq_ignore_ascii_case("Purple"))
        })
    }

    /// The colour other applications name the label by.
    const fn color_name(self) -> &'static str {
        match self {
            RawLabel::Select => "Red",
            RawLabel::Second => "Yellow",
            RawLabel::Approved => "Green",
            RawLabel::Review => "Blue",
            RawLabel::ToDo => "Violet",
        }
    }

    /// The label's colour: a data colour, the same in every theme.
    pub const fn color(self) -> LabelColor {
        match self {
            RawLabel::Select => LabelColor::Red,
            RawLabel::Second => LabelColor::Yellow,
            RawLabel::Approved => LabelColor::Green,
            RawLabel::Review => LabelColor::Blue,
            RawLabel::ToDo => LabelColor::Violet,
        }
    }

    /// The colour of the label's dot on a tile.
    pub(crate) fn swatch(self) -> Srgba {
        Srgba::from(self.color().swatch())
    }

    /// The label's name in the user's language.
    pub(crate) fn word(self, words: &RawDevelopWords) -> Label {
        match self {
            RawLabel::Select => words.label_select.clone(),
            RawLabel::Second => words.label_second.clone(),
            RawLabel::Approved => words.label_approved.clone(),
            RawLabel::Review => words.label_review.clone(),
            RawLabel::ToDo => words.label_to_do.clone(),
        }
    }
}

/// What the app knows of a raw besides its name, for sorting and filtering: what it has no data for stays `None`, and
/// the sort and filter entries that need it are left out.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct RawFilmMeta {
    /// When it was taken, as ISO 8601 text (`2026-05-01T10:20:30`): sorts as text, and its first ten characters are
    /// the day the Date filter offers.
    pub captured: Option<String>,
    /// The camera's make and model.
    pub camera: Option<String>,
    /// The lens.
    pub lens: Option<String>,
    /// The f-number.
    pub aperture: Option<f64>,
    /// The focal length in millimetres.
    pub focal_length: Option<f64>,
    /// The exposure time in seconds.
    pub shutter: Option<f64>,
    /// The ISO speed.
    pub iso: Option<f64>,
    /// The developed picture's width and height in pixels.
    pub pixels: Option<[u32; 2]>,
}

/// What a sort orders the raws by. Custom Order is left out: the filmstrip has no drag to reorder its tiles.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub enum RawSortBy {
    /// The order the raws were opened in.
    #[default]
    Added,
    /// When each was taken.
    CaptureDate,
    /// The file name.
    FileName,
    /// The file's extension, then its name.
    FileType,
    /// Width times height.
    PixelDimensions,
    /// Width over height.
    AspectRatio,
    /// The stars.
    Rating,
    /// The colour label, in menu order; unlabelled last.
    Label,
    /// The f-number.
    Aperture,
    /// The focal length.
    FocalLength,
    /// The exposure time.
    ShutterSpeed,
    /// The ISO speed.
    Iso,
}

impl RawSortBy {
    /// Every sort, in the menu's order.
    pub const ALL: [RawSortBy; 12] = [
        RawSortBy::Added,
        RawSortBy::CaptureDate,
        RawSortBy::FileName,
        RawSortBy::FileType,
        RawSortBy::PixelDimensions,
        RawSortBy::AspectRatio,
        RawSortBy::Rating,
        RawSortBy::Label,
        RawSortBy::Aperture,
        RawSortBy::FocalLength,
        RawSortBy::ShutterSpeed,
        RawSortBy::Iso,
    ];

    /// Whether any of `items` has what this sort needs: the menu offers only these.
    pub fn has_data(self, items: &[RawFilmItem]) -> bool {
        let any = |f: fn(&RawFilmMeta) -> bool| items.iter().any(|item| f(&item.meta));
        match self {
            RawSortBy::Added | RawSortBy::FileName | RawSortBy::FileType | RawSortBy::Rating | RawSortBy::Label => true,
            RawSortBy::CaptureDate => any(|m| m.captured.is_some()),
            RawSortBy::PixelDimensions | RawSortBy::AspectRatio => any(|m| m.pixels.is_some()),
            RawSortBy::Aperture => any(|m| m.aperture.is_some()),
            RawSortBy::FocalLength => any(|m| m.focal_length.is_some()),
            RawSortBy::ShutterSpeed => any(|m| m.shutter.is_some()),
            RawSortBy::Iso => any(|m| m.iso.is_some()),
        }
    }

    /// `a` against `b` by this sort; a raw without the data comes after one with it.
    fn compare(self, a: &RawFilmItem, b: &RawFilmItem) -> Ordering {
        fn known<T: PartialOrd>(a: Option<T>, b: Option<T>) -> Ordering {
            match (a, b) {
                (Some(a), Some(b)) => a.partial_cmp(&b).unwrap_or(Ordering::Equal),
                (Some(_), None) => Ordering::Less,
                (None, Some(_)) => Ordering::Greater,
                (None, None) => Ordering::Equal,
            }
        }
        let area = |item: &RawFilmItem| item.meta.pixels.map(|[w, h]| u64::from(w) * u64::from(h));
        let aspect = |item: &RawFilmItem| item.meta.pixels.filter(|[_, h]| *h > 0).map(|[w, h]| f64::from(w) / f64::from(h));
        match self {
            RawSortBy::Added => Ordering::Equal,
            RawSortBy::CaptureDate => known(a.meta.captured.as_deref(), b.meta.captured.as_deref()),
            RawSortBy::FileName => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
            RawSortBy::FileType => extension(&a.name).cmp(&extension(&b.name)).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())),
            RawSortBy::PixelDimensions => known(area(a), area(b)),
            RawSortBy::AspectRatio => known(aspect(a), aspect(b)),
            RawSortBy::Rating => a.rating.cmp(&b.rating),
            RawSortBy::Label => known(a.label, b.label),
            RawSortBy::Aperture => known(a.meta.aperture, b.meta.aperture),
            RawSortBy::FocalLength => known(a.meta.focal_length, b.meta.focal_length),
            RawSortBy::ShutterSpeed => known(a.meta.shutter, b.meta.shutter),
            RawSortBy::Iso => known(a.meta.iso, b.meta.iso),
        }
    }

    /// The sort's name in the user's language.
    fn word(self, words: &RawDevelopWords) -> Label {
        match self {
            RawSortBy::Added => words.sort_added.clone(),
            RawSortBy::CaptureDate => words.sort_capture_date.clone(),
            RawSortBy::FileName => words.sort_file_name.clone(),
            RawSortBy::FileType => words.sort_file_type.clone(),
            RawSortBy::PixelDimensions => words.sort_pixel_dimensions.clone(),
            RawSortBy::AspectRatio => words.sort_aspect_ratio.clone(),
            RawSortBy::Rating => words.sort_rating.clone(),
            RawSortBy::Label => words.sort_label.clone(),
            RawSortBy::Aperture => words.sort_aperture.clone(),
            RawSortBy::FocalLength => words.sort_focal_length.clone(),
            RawSortBy::ShutterSpeed => words.sort_shutter_speed.clone(),
            RawSortBy::Iso => words.sort_iso.clone(),
        }
    }
}

/// The file type of `name`: its extension, lower case; empty without one.
pub(crate) fn extension(name: &str) -> String {
    name.rsplit_once('.').map(|(_, ext)| ext.to_lowercase()).filter(|ext| !ext.contains(['/', '\\'])).unwrap_or_default()
}

/// How the rating filter compares a photo's stars with its own.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub enum RatingCompare {
    /// At least the stars.
    #[default]
    AtLeast,
    /// Exactly the stars.
    Exactly,
    /// At most the stars.
    AtMost,
}

/// The filter bar's criteria: a photo shows when it passes every one that is set.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", default)]
#[non_exhaustive]
pub struct RawFilter {
    /// How `stars` compares.
    pub compare: RatingCompare,
    /// The stars the rating is compared with; 0 is off.
    pub stars: u8,
    /// The labels shown, `None` for unlabelled photos; empty shows every label.
    pub labels: Vec<Option<RawLabel>>,
    /// Only rejected photos.
    pub rejected: bool,
    /// Only photos marked for deletion.
    pub delete: bool,
    /// Only photos taken on this day (`2026-05-01`).
    pub date: Option<String>,
    /// Only files of this type (the extension, lower case).
    pub file_type: Option<String>,
    /// Only photos from this camera.
    pub camera: Option<String>,
    /// Only photos taken with this lens.
    pub lens: Option<String>,
}

impl RawFilter {
    /// Whether `item` passes the filter.
    pub fn shows(&self, item: &RawFilmItem) -> bool {
        let stars = match (self.stars, self.compare) {
            (0, _) => true,
            (n, RatingCompare::AtLeast) => item.rating >= n,
            (n, RatingCompare::Exactly) => item.rating == n,
            (n, RatingCompare::AtMost) => item.rating <= n,
        };
        let same = |want: &Option<String>, have: Option<&str>| want.as_deref().is_none_or(|want| have == Some(want));
        stars
            && (self.labels.is_empty() || self.labels.contains(&item.label))
            && (!self.rejected || item.rejected)
            && (!self.delete || item.delete)
            && same(&self.date, item.meta.captured.as_deref().map(day))
            && same(&self.file_type, Some(extension(&item.name).as_str()))
            && same(&self.camera, item.meta.camera.as_deref())
            && same(&self.lens, item.meta.lens.as_deref())
    }

    /// Whether any criterion is set.
    pub fn is_set(&self) -> bool {
        *self != RawFilter { compare: self.compare, ..RawFilter::default() }
    }
}

/// The day of an ISO 8601 date and time: its first ten characters.
fn day(captured: &str) -> &str {
    captured.get(..10).unwrap_or(captured)
}

/// Where the filmstrip runs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub enum StripOrientation {
    /// A column at the start edge.
    #[default]
    Vertical,
    /// A row under the preview.
    Horizontal,
}

/// The tile size factor of the grid view: from small to large thumbnails, 1 the filmstrip's large thumbnail.
pub(crate) const GRID_ZOOM: TileZoom = TileZoom::bounded(0.6, 3.0, 0.2, 1.2);

/// How the raws are browsed: the grid view and its tile size, the sort, the filmstrip's orientation and what its
/// tiles show are kept between openings; the filter starts empty each time.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", default)]
#[non_exhaustive]
pub struct RawBrowse {
    /// The grid view replaces the preview.
    pub grid: bool,
    /// The grid view's tile size factor.
    pub grid_size: f64,
    /// What the raws are sorted by.
    pub sort: RawSortBy,
    /// The sort runs backwards.
    pub reverse: bool,
    /// Where the filmstrip runs.
    pub orientation: StripOrientation,
    /// Tiles show the raws' names.
    pub show_names: bool,
    /// Tiles show the stars and the colour label.
    pub show_marks: bool,
    /// The filter row shows under the bar.
    #[serde(skip)]
    pub filter_bar: bool,
    /// The filter's criteria.
    #[serde(skip)]
    pub filter: RawFilter,
}

impl Default for RawBrowse {
    fn default() -> Self {
        RawBrowse {
            grid: false,
            grid_size: GRID_ZOOM.default_value(),
            sort: RawSortBy::Added,
            reverse: false,
            orientation: StripOrientation::Vertical,
            show_names: true,
            show_marks: true,
            filter_bar: false,
            filter: RawFilter::default(),
        }
    }
}

impl RawBrowse {
    /// The indexes of `items` the filter shows, in the sort's order (ties keep the order they were opened in).
    pub fn order(&self, items: &[RawFilmItem]) -> Vec<usize> {
        let sort = if self.sort.has_data(items) { self.sort } else { RawSortBy::Added };
        let mut order: Vec<usize> = (0..items.len()).filter(|&i| self.filter.shows(&items[i])).collect();
        order.sort_by(|&a, &b| sort.compare(&items[a], &items[b]));
        if self.reverse {
            order.reverse();
        }
        order
    }
}

/// A mark the user set on photos: what [`RawMarks`] apply.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mark {
    /// The stars, 0 clears.
    Rating(u8),
    /// A label; the label a photo already has clears it.
    Label(RawLabel),
    /// Reject, or take the reject back.
    Reject,
    /// Mark for deletion, or take the mark back.
    Delete,
}

impl Mark {
    /// Applies the mark to `targets` of `items`. A toggle (a label, reject, delete) follows the first target: when it
    /// has the mark every target loses it, else every target gets it, so a mixed selection ends the same. Whether
    /// anything changed.
    pub(crate) fn apply(self, items: &mut [RawFilmItem], targets: &[usize]) -> bool {
        let Some(first) = targets.first().and_then(|&i| items.get(i)) else { return false };
        let before: Vec<RawFilmItem> = items.to_vec();
        match self {
            Mark::Rating(stars) => each(items, targets, |item| item.rating = stars.min(5)),
            Mark::Label(label) => {
                let next = (first.label != Some(label)).then_some(label);
                each(items, targets, |item| item.label = next);
            }
            Mark::Reject => {
                let on = !first.rejected;
                each(items, targets, |item| item.rejected = on);
            }
            Mark::Delete => {
                let on = !first.delete;
                each(items, targets, |item| item.delete = on);
            }
        }
        before.iter().zip(items.iter()).any(|(a, b)| (a.rating, a.label, a.rejected, a.delete) != (b.rating, b.label, b.rejected, b.delete))
    }
}

/// Runs `f` on each of `targets` that is in `items`.
fn each(items: &mut [RawFilmItem], targets: &[usize], mut f: impl FnMut(&mut RawFilmItem)) {
    for &i in targets {
        if let Some(item) = items.get_mut(i) {
            f(item);
        }
    }
}

/// The star bar centred under the preview: the shown photo's stars and its Mark for Deletion button. What it set.
pub(crate) fn star_bar(ui: &mut Ui, words: &RawDevelopWords, item: &RawFilmItem) -> Option<Mark> {
    let mut mark = None;
    Row::new().show(ui, |ui, _| {
        let rated = Rating::new(Bind::given(item.rating), 5).label(words.star_rating.clone()).show(ui);
        if let Some(stars) = rated.value() {
            mark = Some(Mark::Rating(*stars));
        }
        let trash =
            ToggleButton::new(words.mark_delete.clone(), Bind::given(item.delete)).icon(IconSpec::svg(IconId::new("trash"))).icon_only().show(ui);
        if trash.value().is_some() {
            mark = Some(Mark::Delete);
        }
    });
    mark
}

/// The bar under the filmstrip: Grid View, Sort By with Reverse Order, and Filter, which shows the filter row over the
/// preview ([`filter_row`]).
pub(crate) fn browse_bar(ui: &mut Ui, words: &RawDevelopWords, items: &[RawFilmItem], browse: &mut RawBrowse) {
    Row::new().wrap(true).show(ui, |ui, _| {
        let grid = ToggleButton::new(words.grid_view.clone(), Bind::given(browse.grid)).icon(IconSpec::svg(IconId::new("grid"))).icon_only().show(ui);
        if let Some(on) = grid.value() {
            browse.grid = *on;
        }
        let sorts: Vec<Entry<RawSortBy>> =
            RawSortBy::ALL.into_iter().filter(|sort| sort.has_data(items)).map(|sort| Entry::new(sort, sort.word(words))).collect();
        let shown = if browse.sort.has_data(items) { browse.sort } else { RawSortBy::Added };
        let picked = Select::new(words.sort_by.clone(), Bind::given(shown), &sorts).sizing(Sizing::Content).show(ui);
        if let Some(sort) = picked.value() {
            browse.sort = *sort;
        }
        let reverse = Checkbox::new(Bind::given(browse.reverse)).label(words.sort_reverse.clone()).show(ui);
        if let Some(on) = reverse.value() {
            browse.reverse = *on;
        }
        let filter =
            ToggleButton::new(words.filter.clone(), Bind::given(browse.filter_bar)).icon(IconSpec::svg(IconId::new("funnel"))).icon_only().show(ui);
        if let Some(on) = filter.value() {
            browse.filter_bar = *on;
        }
    });
}

/// The filter row over the preview or the grid, across their width: the rating comparison and its stars, a toggle per label and one for no label, Rejected and Marked
/// for Deletion, then the Date, Type, Camera and Lens selects the raws have values for.
pub(crate) fn filter_row(ui: &mut Ui, words: &RawDevelopWords, items: &[RawFilmItem], filter: &mut RawFilter) {
    Row::new().wrap(true).show(ui, |ui, _| {
        let compares = [
            Entry::new(RatingCompare::AtLeast, words.rating_at_least.clone()),
            Entry::new(RatingCompare::Exactly, words.rating_exactly.clone()),
            Entry::new(RatingCompare::AtMost, words.rating_at_most.clone()),
        ];
        let compare = Select::new(words.filter_rating.clone(), Bind::given(filter.compare), &compares).sizing(Sizing::Content).show(ui);
        if let Some(compare) = compare.value() {
            filter.compare = *compare;
        }
        let stars = Rating::new(Bind::given(filter.stars), 5).label(words.filter_stars.clone()).show(ui);
        if let Some(stars) = stars.value() {
            filter.stars = *stars;
        }
        let labels = RawLabel::ALL.into_iter().map(|label| (Some(label), label.word(words))).chain([(None, words.no_label.clone())]);
        for (label, name) in labels {
            let on = filter.labels.contains(&label);
            let mut toggle = ToggleButton::new(name, Bind::given(on)).id_salt(label.map_or("none", RawLabel::xmp_name));
            if let Some(label) = label {
                toggle = toggle.icon(IconSpec::swatch(label.swatch()));
            }
            if let Some(ticked) = toggle.show(ui).value() {
                filter.labels.retain(|held| *held != label);
                if *ticked {
                    filter.labels.push(label);
                }
            }
        }
        for (on, name) in [(&mut filter.rejected, words.rejected.clone()), (&mut filter.delete, words.marked_delete.clone())] {
            if let Some(ticked) = ToggleButton::new(name, Bind::given(*on)).show(ui).value() {
                *on = *ticked;
            }
        }
        let dates = values(items, |item| item.meta.captured.as_deref().map(|c| day(c).to_owned()));
        let types = values(items, |item| Some(extension(&item.name)).filter(|ext| !ext.is_empty()));
        let cameras = values(items, |item| item.meta.camera.clone());
        let lenses = values(items, |item| item.meta.lens.clone());
        for (name, offered, held) in [
            (words.filter_date.clone(), dates, &mut filter.date),
            (words.filter_type.clone(), types, &mut filter.file_type),
            (words.filter_camera.clone(), cameras, &mut filter.camera),
            (words.filter_lens.clone(), lenses, &mut filter.lens),
        ] {
            if offered.is_empty() {
                continue;
            }
            let entries: Vec<Entry<Option<String>>> = std::iter::once(Entry::new(None, words.filter_any.clone()))
                .chain(offered.into_iter().map(|v| Entry::new(Some(v.clone()), v)))
                .collect();
            if let Some(picked) = Select::new(name, Bind::given(held.clone()), &entries).sizing(Sizing::Content).show(ui).value() {
                held.clone_from(picked);
            }
        }
    });
}

/// The distinct values `of` gives for `items`, sorted.
fn values(items: &[RawFilmItem], of: impl Fn(&RawFilmItem) -> Option<String>) -> Vec<String> {
    let mut all: Vec<String> = items.iter().filter_map(of).collect();
    all.sort();
    all.dedup();
    all
}

/// The photos the grid's clicks act on: the workspace's own state.
pub(crate) struct GridPicks<'a> {
    /// The raw shown.
    pub(crate) current: usize,
    /// The selection, which is the filmstrip's.
    pub(crate) selection: &'a mut craft_behavior::Selection<usize>,
    /// The selection leaves the raw shown out: see [`RawFilmstrip::apart`](super::filmstrip::RawFilmstrip::apart).
    pub(crate) apart: &'a mut bool,
    /// The photo menu: see [`RawFilmstrip::menu`](super::filmstrip::RawFilmstrip::menu).
    pub(crate) menu: &'a mut PhotoMenu,
    /// It leaves it out because a drag swept other tiles, not because of a pick.
    pub(crate) swept: bool,
    /// What put the raw shown back in the selection from outside a drag.
    pub(crate) joined: Joined,
}

/// How often the raw shown was put back in the selection from outside a drag.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Joined {
    /// The app showed a raw, or the selection was set.
    pub(crate) shown: u64,
    /// Grid View was left, which takes back what a drag there left out, but no pick the app has not answered.
    pub(crate) grid_left: u64,
}

/// The selection a press in the grid found: a drag from empty space builds on it, and gives it back when it is cancelled.
const DRAG_START_KEY: SaveKey = SaveKey::new("craft_imaging.raw_develop.grid_drag_start");

#[derive(Clone, Debug, PartialEq)]
struct DragStart {
    selection: Selection<usize>,
    apart: bool,
    swept: bool,
    /// [`GridPicks::joined`] at the press.
    joined: Joined,
    /// Shift, Cmd/Ctrl or Alt was held: the drag adds, turns or takes out tiles.
    modified: bool,
    /// The first frame the button was up again.
    up: Option<u64>,
}

impl DragStart {
    /// This start for a pass with `joined`: once the raw shown was put back in the selection since the press, it is in it as
    /// in a drag that began now.
    fn at(mut self, joined: Joined, selection: &Selection<usize>) -> Self {
        if self.joined.shown != joined.shown {
            self.selection.clone_from(selection);
            (self.apart, self.swept) = (false, false);
        } else if self.swept && self.joined.grid_left != joined.grid_left {
            (self.apart, self.swept) = (false, false);
        }
        self.joined = joined;
        self
    }

    /// What a drag that adds, turns or takes out tiles leaves selected of `order`, the tiles shown: `tiles`, and the
    /// photos the filter hides, which the grid does not know. Back on the tiles it found, the drag has changed nothing.
    /// Whether the shown raw is left out starts over from the press at each step, so tiles the drag passed on its way
    /// change nothing.
    fn turned(&self, tiles: &[usize], order: &[usize], (selection, apart, swept): (&mut Selection<usize>, &mut bool, &mut Option<bool>)) {
        if order.iter().filter(|index| self.selection.contains(index)).eq(tiles) {
            self.give_back((selection, apart, swept));
        } else {
            selection.items.extend(self.selection.items.iter().filter(|index| !order.contains(index)));
            *apart = self.apart;
            *swept = Some(self.swept);
        }
    }

    /// Puts back what the press found.
    fn give_back(&self, (selection, apart, swept): (&mut Selection<usize>, &mut bool, &mut Option<bool>)) {
        selection.clone_from(&self.selection);
        *apart = self.apart;
        *swept = Some(self.swept);
    }
}

/// What a primary press in the grid found, for the click or the drag it makes; `None` without one. A quick press reports
/// its release a frame late, so its start is kept for that frame.
fn drag_start(ui: &Ui, joined: Joined, selection: &Selection<usize>, now: impl FnOnce() -> DragStart) -> Option<DragStart> {
    let ctx = ui.ctx();
    let (pressed, down) = ui.input(|input| (input.pointer.primary_pressed(), input.pointer.primary_down()));
    let mut start = if pressed { Some(now()) } else { run_value::<Option<DragStart>>(ctx, &DRAG_START_KEY).map(|start| start.at(joined, selection)) };
    if !down {
        let frame = ctx.cumulative_frame_nr();
        start = start.filter(|start| start.up.is_none_or(|up| frame <= up + 1));
        if let Some(start) = &mut start {
            start.up.get_or_insert(frame);
        }
    }
    set_run_value(ctx, &DRAG_START_KEY, start.clone());
    start
}
/// The run slot of the grid's selection at a right-button press, kept until its release.
const RIGHT_KEY: SaveKey = SaveKey::new("craft_imaging.raw_develop.grid_right");

/// What the grid view reports.
#[derive(Default)]
pub(crate) struct GridOutput {
    /// A tile picked: the raw to show.
    pub(crate) picked: Option<usize>,
    /// Stars clicked on a tile: the tiles and the stars.
    pub(crate) rated: Option<(Vec<usize>, u8)>,
    /// A drag swept tiles without the shown raw's, which is out of the selection now; or, cancelled, gave the selection
    /// back with what held before it (see [`GridPicks::swept`]).
    pub(crate) swept: Option<bool>,
}

/// The grid view: the raws `order` shows as large tiles with their names, stars and edited dot, and the size slider.
/// The selection is the filmstrip's: a click shows a raw and selects it alone, Shift-click selects the range from the
/// shown raw, Cmd/Ctrl-click adds a raw or takes it out, and a drag from empty space selects the tiles it sweeps, so
/// the grid shows the photos the marks act on. Tiles swept without the shown raw's leave it out of the selection, and
/// its tile then carries an eye badge that says so: the ring round it is the same as a selected tile's.
/// A right-click on a tile opens the filmstrip's menu (with `save_rows` its Save Image rows) and leaves the selection
/// as it was: on a tile inside it the menu acts on all of it, on a tile outside it the menu's marks are for that tile
/// alone.
pub(crate) fn grid_view(
    ui: &mut Ui,
    items: &[RawFilmItem],
    order: &[usize],
    picks: GridPicks<'_>,
    browse: &mut RawBrowse,
    save_rows: bool,
) -> GridOutput {
    let GridPicks { current, selection, apart, menu: photo_menu, swept, joined } = picks;
    let words = Env::of(ui).words::<RawDevelopWords>();
    let mut out = GridOutput::default();
    let show_marks = browse.show_marks;
    Stack::new().fill().label(words.grid_view.clone()).show(ui, |ui, cx| {
        let mut size = browse.grid_size;
        let _ = ThumbnailSlider::new(words.thumbnail_size.clone(), Bind::bound(&mut size), GRID_ZOOM).show(ui);
        keep_shown(selection, current, apart);
        let left_out = *apart;
        let mut menu = cx.memory::<MenuOpen>().0;
        let kept = held_for_menu(ui, &RIGHT_KEY, Some(&*selection));
        let ctx = ui.ctx().clone();
        let held = craft_ui::runtime::pointer::mods(&ctx);
        let pressed = ui.input(|input| input.pointer.primary_pressed());
        let start = drag_start(ui, joined, selection, || {
            let mods = craft_ui::runtime::pointer::frame(&ctx).press_mods.unwrap_or(held);
            let modified = mods.shift || mods.cmd || mods.ctrl || mods.alt;
            DragStart { selection: selection.clone(), apart: *apart, swept, joined, modified, up: None }
        });
        let grid = TileGrid::<usize>::new(words.grid_view.clone())
            .zoom(GridZoom::Bound(Bind::bound(&mut size), GRID_ZOOM))
            .select(SelectMode::Multi)
            .marquee(true)
            .picks_beside_current(true)
            .current(Some(current))
            .activate(craft_ui::contract::ActivateOn::Click)
            .selection(Bind::bound(&mut *selection))
            .show_items(ui, &Order::new(items, order), &mut |key, _| {
                let tile = tile_of(&items[*key], &words, show_marks);
                if left_out && *key == current {
                    let eye = BadgeKind::Glyph(IconId::new("eye"));
                    tile.badge(TileBadge::new(BadgeSlot::EndTop, eye, Tone::Neutral, Some(words.shown_unselected.clone())))
                } else {
                    tile
                }
            });
        // A Shift- or Cmd/Ctrl-click changes the selection only: the raw shown stays.
        let modified = held.shift || held.cmd;
        for event in grid.response.events {
            match event {
                CollectionEvent::Activate(key) if !modified => out.picked = Some(key),
                // A drag from empty space selects the tiles it sweeps and no other (the grid reports a set of tiles
                // without modifiers only for it: a plain click clears the picks beside the shown raw). Tiles swept
                // without the shown raw's leave it out of the selection, so a mark meant for them does not reach it.
                CollectionEvent::Selection { change: SelectionChange::Set(tiles), by: LeadSource::Pointer, mods }
                    if !(mods.shift || mods.cmd || mods.ctrl || mods.alt) =>
                {
                    match &start {
                        Some(start) if start.modified => start.turned(&tiles, order, (&mut *selection, &mut *apart, &mut out.swept)),
                        // A plain drag replaces the selection, the photos the filter hides included.
                        _ if !tiles.contains(&current) => {
                            *apart = true;
                            out.swept = Some(true);
                        }
                        _ => {}
                    }
                }
                // A drag that leaves none of the tiles selected. One the press itself reports is a click's.
                CollectionEvent::Selection { change: SelectionChange::Clear, by: LeadSource::Pointer, .. } if !pressed => {
                    if let Some(start) = start.as_ref().filter(|start| start.modified) {
                        start.turned(&[], order, (&mut *selection, &mut *apart, &mut out.swept));
                    }
                }
                CollectionEvent::MarqueeEnded { cancelled, .. } => match &start {
                    Some(start) if cancelled => start.give_back((&mut *selection, &mut *apart, &mut out.swept)),
                    // A plain drag that ends on the tiles it found selected has reported no change: the photos the filter
                    // hides leave the selection here.
                    Some(start) if !start.modified => {
                        selection.items.retain(|index| order.contains(index));
                        if !selection.items.is_empty() && !selection.contains(&current) {
                            *apart = true;
                            out.swept = Some(true);
                        }
                    }
                    _ => {}
                },
                CollectionEvent::ContextMenu(request) => {
                    let group = kept.as_ref().unwrap_or(&*selection);
                    photo_menu.tile = (!group.contains(&request.key)).then_some(request.key);
                    menu = true;
                }
                _ => {}
            }
        }
        if let Some(kept) = kept {
            *selection = kept;
        }
        selection.items.retain(|index| *index < items.len());
        // A raw picked is selected alone from now on: the raw still shown is out of the selection until the app shows
        // the one picked.
        match out.picked.filter(|index| *index != current && *index < items.len()) {
            Some(index) => {
                *selection = craft_behavior::Selection::single(index);
                *apart = true;
            }
            None => keep_shown(selection, current, apart),
        }
        for event in grid.events {
            if let GridEvent::Rate { keys, rating, .. } = event {
                out.rated = Some((keys, rating));
            }
        }
        if size.is_finite() {
            browse.grid_size = size;
        }
        if order.is_empty() {
            Text::new(words.none_shown.clone()).show(ui);
        }
        if menu {
            let shown = Menu::context(words.filmstrip_menu.clone(), &grid.response.response).show(ui, |ui, _| strip_menu(ui, &words, save_rows));
            // The menu reports its close once: `menu` is whether it is open, not whether it ever was.
            menu = shown.inner.is_some() && shown.output.closed.is_none();
        }
        cx.memory::<MenuOpen>().0 = menu;
        photo_menu.open |= menu;
    });
    out
}
