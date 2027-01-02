//! Where a collection's items come from: the data traits and the one way to show a slice.

use crate::columns::ColumnKey;
use crate::extent_cache::{ExtentKey, MeasuredExtent};
use crate::item_layout::ItemLayout;
use crate::nav::NavOutline;
use crate::row_plan::ContentHash;
use crate::scroll::ScrollPos;
use emath::{Rect, Vec2};
use std::borrow::Cow;

/// How tall (or what shape) an item wants to be.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum SizeHint {
    /// Measured by the item at its own step 5.
    Auto,
    /// A height the app gives, in points.
    Height(f32),
    /// Width over height; the layout picks the width.
    Aspect(f32),
    /// A size the app gives, in points.
    Rect(Vec2),
}

/// What a source knows of the height of an entry, for a collection whose rows a [`RowWindow`](crate::RowWindow) places.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum RowExtent {
    /// The height of the entry as it is painted, with how far that rests on the faces of the key. A source that says of a row
    /// later that its height is pending has it measured again.
    Exact(MeasuredExtent),
    /// The entry is not measured yet for the key it was asked for. It is about `guess` points high: the scroll bar counts
    /// it so, and nothing is painted by it.
    Pending {
        /// The guess, which counts as one point where it is not above 0.
        guess: f32,
    },
}

impl RowExtent {
    /// The height `extent`: a plain number is one that no face changes, as that of a picture or of a row of one size.
    pub fn exact(extent: impl Into<MeasuredExtent>) -> Self {
        Self::Exact(extent.into())
    }

    /// About how high the entry is.
    pub(crate) fn about(self) -> f32 {
        match self {
            Self::Exact(measured) => measured.extent,
            Self::Pending { guess } => guess,
        }
    }
}

/// The guess for an entry whose source says nothing of its height: a few lines of text.
const GUESS: f32 = 48.0;

/// The order a collection shows its entries in. The library never owns the data.
pub trait DisplayOrder<K> {
    /// The number of entries.
    fn len(&self) -> usize;

    /// The key of entry `at`. Items take their id from it, never from the position.
    fn key(&self, at: usize) -> K;

    /// The position of `key`, `None` when the source no longer holds it. The default scans; a source over a
    /// large collection answers from its own index.
    fn index_of(&self, key: &K) -> Option<usize>
    where
        K: PartialEq,
    {
        (0..self.len()).find(|&at| self.key(at) == *key)
    }

    /// The nesting depth of entry `at`, 0 for a root.
    fn depth(&self, _at: usize) -> usize {
        0
    }

    /// Whether entry `at` has children.
    fn has_children(&self, _at: usize) -> bool {
        false
    }

    /// Whether a pointer drop in the middle of entry `at` may land inside it.
    fn allows_center_drop(&self, at: usize) -> bool {
        self.has_children(at)
    }

    /// Whether the children of entry `at` show.
    fn open(&self, _at: usize) -> bool {
        false
    }

    /// Whether entry `at` is a part of the row above it that holds it (a layer's effects), not one of its children.
    /// Over the lower edge of an open row whose next entry is a part, a tree drop is marked on the whole row instead of
    /// as a line between the row and its parts. Refusing a drop among the parts is left to the host.
    fn is_part(&self, _at: usize) -> bool {
        false
    }

    /// Whether entry `at` is a section header, which navigation skips.
    fn is_section(&self, _at: usize) -> bool {
        false
    }

    /// Whether section `at` is a stop of navigation: it holds the lead, takes Enter, the context-menu key and a
    /// press, and opens or closes with Forward and Back when it has children. A move stops on it. By default it is
    /// not selected or extended over; see `selectable_section`. It is not toggled, marqueed, dragged, renamed or
    /// reached by type-ahead. Only meaningful for a section.
    fn section_stop(&self, _at: usize) -> bool {
        false
    }

    /// Whether a section stop also represents an item that keyboard selection can pick or extend over.
    fn selectable_section(&self, _at: usize) -> bool {
        false
    }

    /// How many section stops (`section_stop`) come before entry `at`. They are not members of the set of items, so
    /// the positions an item reports to assistive technology do not count them.
    fn section_stops_before(&self, _at: usize) -> usize {
        0
    }

    /// Whether entry `at` can take the lead.
    fn enabled(&self, _at: usize) -> bool {
        true
    }

    /// The text type-ahead matches entry `at` against.
    fn text(&self, _at: usize) -> Option<Cow<'_, str>> {
        None
    }

    /// A number that changes whenever the entries or their order change; `None` when the source does not report.
    fn revision(&self) -> Option<u64> {
        None
    }

    /// Whether there are no entries.
    fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// The faces that an entry waits for ([`ItemSource::awaited_faces`]), each by a number that stands for the search for it, as
/// the one for a script. It has to be another number once the face is there, so that the entries that lack a further one wait
/// for that.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AwaitedFaces(Vec<u64>);

impl AwaitedFaces {
    /// Whether the entry waits for none.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Their numbers.
    pub fn iter(&self) -> impl Iterator<Item = u64> + '_ {
        self.0.iter().copied()
    }
}

impl FromIterator<u64> for AwaitedFaces {
    fn from_iter<I: IntoIterator<Item = u64>>(numbers: I) -> Self {
        AwaitedFaces(numbers.into_iter().collect())
    }
}

/// A display order that also says how tall its entries want to be.
pub trait ItemSource<K>: DisplayOrder<K> {
    /// The position of view entry `at` in the source the caller gave. Returns `None` by default, when the view
    /// does not supply the position or added the entry.
    fn given_at(&self, _at: usize) -> Option<usize> {
        None
    }

    /// The size entry `at` wants.
    fn size_hint(&self, _at: usize) -> SizeHint {
        SizeHint::Auto
    }

    /// The height of entry `at` laid out by `key`, or that it is not known. Only a collection whose rows a
    /// [`RowWindow`](crate::RowWindow) places asks, of the entries near its view, so a source may look it up in a cache. By
    /// default it is the height the [`size_hint`](Self::size_hint) gives, and pending without one.
    fn extent(&self, at: usize, _key: &ExtentKey) -> RowExtent {
        match self.size_hint(at) {
            SizeHint::Height(height) => RowExtent::exact(height),
            SizeHint::Rect(size) => RowExtent::exact(size.y),
            SizeHint::Auto | SizeHint::Aspect(_) => RowExtent::Pending { guess: GUESS },
        }
    }

    /// What entry `at` shows, as a hash. A row window then notices by itself that an entry near the view changed, and finds
    /// its height again when the collection goes back to a width it had. `None`, the default, does neither: the app marks an
    /// entry that changed ([`ListWindow::mark_pending`](crate::ListWindow::mark_pending)).
    fn content(&self, _at: usize) -> Option<ContentHash> {
        None
    }

    /// Measures entry `at` as laid out by `key` now, in the frame. A frame asks this of every row in view whose height is not
    /// known, so that a new width and a row that grows while it is written show at once, and of a few rows near the view
    /// ([`RowWindow::budget`](crate::RowWindow::budget)). The rows further on are left to whoever takes the window's work
    /// ([`RowWindow::take_work`](crate::RowWindow::take_work)). `None`, the default, has the collection measure the row it
    /// would show, which is right for every row, and slower than a source that knows its texts.
    fn measure_extent(&self, _at: usize, _key: &ExtentKey) -> Option<MeasuredExtent> {
        None
    }

    /// The faces on their way for the texts of entry `at` that have none, so that its height may be another one in a frame or
    /// some. A row window does not show such an entry for the first time without them, but for a moment
    /// ([`RowWindow`](crate::RowWindow)). It asks this of entries whose height rests on that
    /// ([`Reliance::Open`](crate::Reliance::Open)). Name only what the entry needs: others do not wait for it, and one that
    /// needs a face which was waited for too long does not wait again. A collection knows of the faces that the items it
    /// measures itself lack; the default says none.
    fn awaited_faces(&self, _at: usize) -> AwaitedFaces {
        AwaitedFaces::default()
    }

    /// Whether entry `at`, which shows something else by now, can still be painted as it was in the last frame, where
    /// [`ContentHash::stamp`] of what it showed was `stamp`. An entry that is written again in another script then stays as it
    /// was until its faces are there ([`RowWindow`](crate::RowWindow)), and the source paints what it kept of it where
    /// [`RowWindow::shows_earlier`](crate::RowWindow::shows_earlier) says so. `false`, the default, shows what was written at
    /// once, with the faces at hand.
    fn has_painted(&self, _at: usize, _stamp: u64) -> bool {
        false
    }

    /// Whether entry `at` takes too long to measure in a frame, as a text of a megabyte does. A placeholder stands for it
    /// until somebody takes the window's work. One that is on screen is measured in the frame all the same when it changes or
    /// the width does, so that it never gives way to a placeholder.
    fn is_slow(&self, _at: usize) -> bool {
        false
    }

    /// Whether entry `at` is being written, or goes on by itself: an answer until its last word, also while it pauses, a line
    /// that says what runs, a tool that works. What changes in such an entry, and what comes beside it, is then not taken for
    /// something that the person opened by a press ([`RowWindow::act_on`](crate::RowWindow::act_on)), however long after the
    /// last change it comes. It is asked of the entries near the view. Say `Some` for all entries or for none: `Some(false)`
    /// for those that are done. `None`, the default, has the window guess by what changed in the last two seconds, and so take a
    /// pause for the end.
    fn is_live(&self, _at: usize) -> Option<bool> {
        None
    }

    /// Every row is auto-height, every key is unique, and `index_of` looks up a key without
    /// scanning the source. A span layout can restore measurements by their known keys when
    /// the source also reports its display order's `revision`.
    fn indexed_auto_rows(&self) -> bool {
        false
    }

    /// Whether the cell of entry `at` in the toggle column `column` is on.
    fn toggled(&self, _at: usize, _column: &ColumnKey) -> bool {
        false
    }

    /// Whether the cell of entry `at` in the toggle column `column` can be flipped: a locked field's cell shows its
    /// value and takes neither a press, a sweep nor the Space key.
    fn toggle_enabled(&self, _at: usize, _column: &ColumnKey) -> bool {
        true
    }

    /// `Some(steps)` when entry `at` is a sub-row of an entry above it (a layer's effects): a compact row whose toggle
    /// cells sit in its content, `steps` indent steps from its start, instead of in their columns (`sub_row_cells`).
    /// A press flips them there, and a sweep down the toggle columns passes them by. A drag, stacking key or Delete on
    /// a selected sub-row takes the selected sub-rows only; on any other selected row it takes the selected rows that
    /// are not sub-rows.
    fn sub_row(&self, _at: usize) -> Option<usize> {
        None
    }

    /// Whether a plain primary click on entry `at`, or Enter on it as the lead, asks for its menu, under the
    /// collection's `menu_on_click` prop. The default `true` leaves the prop's answer for every entry; a source returns
    /// `false` for an entry whose click and Enter only pick and activate (a rack's filled effect slot, beside the empty
    /// one that lists effects to load). Without the prop no click asks for a menu, whatever this returns. A secondary
    /// click and the context-menu key are not filtered.
    fn menu_on_click(&self, _at: usize) -> bool {
        true
    }
}

/// `DisplayOrder` as the key-free outline the navigation core steps over.
pub struct Outline<'a, K> {
    order: &'a dyn DisplayOrder<K>,
    columns: usize,
    layout: Option<&'a dyn ItemLayout>,
}

impl<'a, K> Outline<'a, K> {
    /// The outline of `order`.
    pub fn new(order: &'a dyn DisplayOrder<K>) -> Self {
        Outline { order, columns: 1, layout: None }
    }

    /// The rows and hidden items of `layout`, for ragged-grid navigation.
    #[must_use]
    pub fn layout(mut self, layout: &'a dyn ItemLayout) -> Self {
        self.layout = Some(layout);
        self
    }

    /// The cells of every position, for a sheet's cell navigation.
    #[must_use]
    pub fn columns(mut self, columns: usize) -> Self {
        self.columns = columns.max(1);
        self
    }
}

impl<K> NavOutline for Outline<'_, K> {
    fn len(&self) -> usize {
        let len = self.order.len();
        self.layout.map_or(len, |layout| layout.item_count(len).min(len))
    }

    fn depth(&self, at: usize) -> usize {
        self.order.depth(at)
    }

    fn has_children(&self, at: usize) -> bool {
        self.order.has_children(at)
    }

    fn allows_center_drop(&self, at: usize) -> bool {
        self.order.allows_center_drop(at)
    }

    fn open(&self, at: usize) -> bool {
        self.order.open(at)
    }

    fn is_part(&self, at: usize) -> bool {
        self.order.is_part(at)
    }

    fn is_section(&self, at: usize) -> bool {
        self.order.is_section(at) && !self.order.section_stop(at)
    }

    fn enabled(&self, at: usize) -> bool {
        self.order.enabled(at) && self.layout.is_none_or(|layout| layout.shown(at))
    }

    fn row_len(&self, row: usize) -> Option<usize> {
        self.layout.and_then(|layout| layout.row_len(row))
    }

    fn column_shift(&self, from: usize, to: usize) -> isize {
        self.layout.map_or(0, |layout| layout.column_shift(from, to))
    }

    fn columns(&self) -> usize {
        self.columns
    }

    /// The layout's rect of the item in content space (scroll offset zero), so a scrolled outline moves the same way.
    fn rect(&self, at: usize) -> Option<Rect> {
        let rect = self.layout?.rect(at, ScrollPos::default());
        rect.is_finite().then_some(rect)
    }
}

type KeyFn<'a, T, K> = Box<dyn Fn(&T) -> K + 'a>;
type TextFn<'a, T> = Box<dyn for<'t> Fn(&'t T) -> Cow<'t, str> + 'a>;
type ToggledFn<'a, T> = Box<dyn Fn(&T, &ColumnKey) -> bool + 'a>;
type MenuOnClickFn<'a> = Box<dyn Fn(usize) -> bool + 'a>;

/// A slice as an item source, each entry keyed by `key`.
pub struct Keyed<'a, T, K> {
    items: &'a [T],
    key: KeyFn<'a, T, K>,
    text: Option<TextFn<'a, T>>,
    toggled: Option<ToggledFn<'a, T>>,
    menu_on_click: Option<MenuOnClickFn<'a>>,
}

/// Shows `items` keyed by `key`: the one way to show a slice (7.1 rule 4).
pub fn keyed<'a, T, K>(items: &'a [T], key: impl Fn(&T) -> K + 'a) -> Keyed<'a, T, K> {
    Keyed { items, key: Box::new(key), text: None, toggled: None, menu_on_click: None }
}

impl<'a, T, K> Keyed<'a, T, K> {
    /// The text type-ahead matches each entry against.
    #[must_use]
    pub fn with_text(mut self, text: impl for<'t> Fn(&'t T) -> Cow<'t, str> + 'a) -> Self {
        self.text = Some(Box::new(text));
        self
    }

    /// Whether an entry's cell in a toggle column is on. Without it every toggle cell is off.
    #[must_use]
    pub fn with_toggled(mut self, toggled: impl Fn(&T, &ColumnKey) -> bool + 'a) -> Self {
        self.toggled = Some(Box::new(toggled));
        self
    }

    /// Which entries, by position, a plain click asks the menu of under the collection's `menu_on_click` prop
    /// (`ItemSource::menu_on_click`). Without it every entry does.
    #[must_use]
    pub fn with_menu_on_click(mut self, menu_on_click: impl Fn(usize) -> bool + 'a) -> Self {
        self.menu_on_click = Some(Box::new(menu_on_click));
        self
    }
}

impl<T, K> DisplayOrder<K> for Keyed<'_, T, K> {
    fn len(&self) -> usize {
        self.items.len()
    }

    fn key(&self, at: usize) -> K {
        (self.key)(&self.items[at])
    }

    fn text(&self, at: usize) -> Option<Cow<'_, str>> {
        self.text.as_ref().map(|text| text(&self.items[at]))
    }
}

impl<T, K> ItemSource<K> for Keyed<'_, T, K> {
    fn toggled(&self, at: usize, column: &ColumnKey) -> bool {
        self.toggled.as_ref().is_some_and(|toggled| toggled(&self.items[at], column))
    }

    fn menu_on_click(&self, at: usize) -> bool {
        self.menu_on_click.as_ref().is_none_or(|menu_on_click| menu_on_click(at))
    }
}
