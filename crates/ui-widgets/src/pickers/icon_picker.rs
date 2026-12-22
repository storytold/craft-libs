//! `IconPicker`: a search field over a grid of icon tiles in named groups.
//!
//! The pattern puts a `TextField::search` over a `TileGrid`. The field drives the grid: Up and Down move into the
//! tiles, Enter picks the active tile, and focus stays in the field. A click on a tile picks it.

#[cfg(feature = "suite")]
pub(crate) mod stories;

use super::words::PickerWords;
use crate::contract::{
    ActivateOn, Bind, BodyCx, CollectionEvent, LeadOnOpen, NoValue, Outcome, Pattern, Props, Remember as _, SelectMode, Show as _,
    ShowCollection as _, ShowContainer as _, Tooltip,
};
use crate::layout_components::Stack;
use crate::primitives::IconSpec;
use crate::runtime::env::{Env, Label};
use crate::tabs::{DialogTabLook, Tab, TabStrip};
use crate::text::TextField;
use crate::tile_grid::{CaptionPlace, GlyphLayout, GridEvent, PictureEdge, Tile, TileGrid, TileGroup};
use craft_behavior::{DisplayOrder, EditEvent, ItemSource, Mixed, Selection, SelectionChange, keyed};
use craft_i18n::matcher::Matcher;
use craft_theme::variant::Tone;
use egui::{Response, Ui};
use std::borrow::Cow;
use std::collections::HashSet;
use std::hash::Hash;
use std::sync::Arc;

/// One cell: what it picks, its name (tooltip, accessible name, search) and more words it is found by.
#[derive(Clone, Debug, PartialEq, Props)]
#[non_exhaustive]
pub struct IconPickerItem<K> {
    /// What the cell picks.
    pub key: K,
    /// The cell's name.
    pub label: String,
    /// Words the search also matches ("arrow", "direction").
    #[prop]
    pub keywords: Vec<String>,
    /// The cell's icon; a cell without an icon or glyph shows the placeholder.
    #[prop(into)]
    pub icon: Option<IconSpec<'static>>,
    /// The cell shows this text instead of an icon; search also matches the glyph.
    #[prop(into)]
    pub glyph: Option<String>,
    /// The glyph cell's layout; square unless a wider text face is requested.
    #[prop]
    pub glyph_layout: GlyphLayout,
    /// A lit lamp in this tone at the cell's start before a wide glyph (`GlyphLayout::Wide`): the kind of thing the
    /// cell adds, as an instrument or an effect. The cell widens for it, so the text stays clear.
    #[prop(into)]
    pub lamp: Option<Tone>,
    /// The automation key of the item's tile, so cells keep the host's keys; unset, the tile keeps its collection key.
    #[prop(into)]
    pub automation_key: Option<Arc<str>>,
    /// What picking the cell does ("Add Sampler as a channel"), shown as its tile's tooltip; unset, the tile's own.
    #[prop(into)]
    pub tooltip: Option<Tooltip>,
}

impl<K> IconPickerItem<K> {
    /// A cell that picks `key`, named `label`, found by no other words.
    pub fn new(key: K, label: impl Into<String>) -> Self {
        Self {
            key,
            label: label.into(),
            keywords: Vec::new(),
            icon: None,
            glyph: None,
            glyph_layout: GlyphLayout::default(),
            lamp: None,
            automation_key: None,
            tooltip: None,
        }
    }

    /// Whether the name, glyph or a keyword matches `matcher`.
    fn matches(&self, matcher: &Matcher) -> bool {
        matcher.score(&self.label).is_some()
            || self.glyph.as_ref().is_some_and(|glyph| matcher.score(glyph).is_some())
            || self.keywords.iter().any(|word| matcher.score(word).is_some())
    }
}

/// A titled group of cells; with a search typed the groups with no match are hidden.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct IconPickerGroup<K> {
    /// The group's title.
    pub name: String,
    /// The group's cells, in display order.
    pub items: Vec<IconPickerItem<K>>,
}

impl<K> IconPickerGroup<K> {
    /// A group titled `name` holding `items`.
    pub fn new(name: impl Into<String>, items: Vec<IconPickerItem<K>>) -> Self {
        Self { name: name.into(), items }
    }
}

/// What the picker reported this pass.
#[derive(Debug)]
#[non_exhaustive]
pub struct IconPickerOutput<K> {
    /// The grid's response.
    pub response: Response,
    /// The cell clicked or activated with Enter this pass. A host showing the picker in a popover closes it.
    pub picked: Option<K>,
    /// The search text changed.
    pub search_changed: bool,
}

impl<K> Outcome for IconPickerOutput<K> {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }

    #[cfg(feature = "testing")]
    fn story_facts(&self) -> crate::testing::StoryOutput {
        Outcome::story_facts(&self.response)
    }
}

/// A searchable grid of icons in named groups. The cell of the bound key is selected; a pick writes its key to the
/// binding and is reported in `picked`. Each cell shows its item's glyph or icon; the cell's name is its tooltip and
/// accessible name, and the search matches it, its glyph and its keywords.
///
/// ```ignore
/// let groups = [IconPickerGroup::new("Drawing", vec![IconPickerItem::new(Tool::Brush, "Brush").icon(IconId::new("brush"))])];
/// let out = IconPicker::new("Tool", Bind::bound(&mut tool), &groups).show(ui);
/// ```
#[derive(Pattern, Props)]
#[pattern(probe(IconPicker<'static, u8>))]
pub struct IconPicker<'a, K: Clone + Eq + Hash + Send + Sync + 'static> {
    label: Label,
    value: Bind<'a, Option<K>>,
    groups: &'a [IconPickerGroup<K>],
    /// How the groups show: as headings over their cells, or as a filter row.
    #[prop]
    group_display: IconPickerGroups,
    /// Shown when there are no cells.
    #[prop(into)]
    empty: Option<Label>,
    /// The icons are drawn at the large thumbnail step, so they fill their cells.
    #[prop(flag)]
    large_previews: bool,
    /// Whether the picker draws a search field.
    #[prop]
    search: IconPickerSearch,
    /// The search field's name and placeholder when the tiles represent something other than icons.
    #[prop(into)]
    search_label: Option<Label>,
    /// The grid takes its full content height and owns no scroll: for a picker shown in a body that scrolls.
    #[prop]
    natural_height: bool,
    /// The grid shows at most this many rows and scrolls the rest itself, inside a body that scrolls too: for a long
    /// picker in a menu or popover, whose search field stays in view above the rows.
    #[prop]
    max_rows: Option<u16>,
    /// The columns of cells the picker asks for where it takes its width from its content (a dialog sized from its
    /// rows): its width holds this many cells. 0 asks for one cell, and the room offered decides the rest.
    #[prop]
    columns: usize,
    /// In a content-sized picker, ask for no more columns than the number of matching cells.
    /// A lone wide result then takes its own width, without empty copies beside it.
    #[prop(flag)]
    fit_columns: bool,
    /// How the chosen cell shows: a ring round its picture (the default), or the selection fill across the cell
    /// ([`PictureEdge::Fill`]).
    #[prop]
    picture_edge: PictureEdge,
    /// Binds the search field to the host's string, so the host can set and read the filter. Without a search field
    /// the string still filters the cells.
    #[prop]
    query: Bind<'a, String>,
    /// Names the picker's grid for automation: the cells' collection key, and `<key>.empty` for its empty line. A cell
    /// keyed by its item (`IconPickerItem::automation_key`) keeps its own key.
    #[prop(into, name = "automation_key")]
    key: Option<Arc<str>>,
    /// The grid's tooltip: the picker's hint, shown over the cells' gaps and reported to assistive technology.
    #[prop(into)]
    tooltip: Option<Tooltip>,
}

/// Whether the icon picker draws its search field.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum IconPickerSearch {
    /// Draw the search field. Escape clears its text first, and goes on to the host once it is empty.
    #[default]
    Field,
    /// Draw the search field as a live filter that keeps its query on Escape and hands the same Escape on: for a
    /// picker in a popover, which one Escape closes whatever is typed.
    KeepsQuery,
    /// Draw no search field.
    None,
}

/// How an [`IconPicker`] shows its groups.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum IconPickerGroups {
    /// Each group's name is a heading over its cells.
    #[default]
    Headings,
    /// A filter row: All first, then each group.
    Filter,
    /// As `Headings` while the search is empty; a typed search lists its matches as one run without headings, for a
    /// library whose search results read as a single list.
    FlatWhileSearching,
}

/// The visible cells as the grid's source, keyed by position.
struct Cells<'a, K> {
    items: Vec<&'a IconPickerItem<K>>,
}

impl<K> DisplayOrder<usize> for Cells<'_, K> {
    fn len(&self) -> usize {
        self.items.len()
    }

    fn key(&self, at: usize) -> usize {
        at
    }

    fn index_of(&self, key: &usize) -> Option<usize> {
        (*key < self.items.len()).then_some(*key)
    }

    fn is_section(&self, _: usize) -> bool {
        false
    }

    fn text(&self, at: usize) -> Option<Cow<'_, str>> {
        Some(Cow::Borrowed(self.items[at].label.as_str()))
    }
}

impl<K> ItemSource<usize> for Cells<'_, K> {}

type PickerBodyOptions<'a> = (
    IconPickerGroups,
    Option<&'a Label>,
    IconPickerSearch,
    Option<&'a Label>,
    bool,
    Option<u16>,
    bool,
    (usize, bool),
    PictureEdge,
    Option<&'a Arc<str>>,
    Option<&'a Tooltip>,
);

impl<'a, K: Clone + Eq + Hash + Send + Sync + 'static> IconPicker<'a, K> {
    /// A picker named `label` over `value`, choosing among the cells of `groups`.
    pub fn new(label: impl Into<Label>, value: Bind<'a, Option<K>>, groups: &'a [IconPickerGroup<K>]) -> Self {
        IconPicker {
            label: label.into(),
            value,
            groups,
            group_display: IconPickerGroups::default(),
            empty: None,
            search: IconPickerSearch::default(),
            search_label: None,
            natural_height: false,
            max_rows: None,
            large_previews: false,
            columns: 0,
            fit_columns: false,
            picture_edge: PictureEdge::default(),
            query: Bind::kept(),
            key: None,
            tooltip: None,
        }
    }

    /// Shows the picker and returns what the user did this pass.
    pub fn show(self, ui: &mut Ui) -> IconPickerOutput<K> {
        let IconPicker {
            label,
            mut value,
            groups,
            group_display,
            empty,
            search,
            search_label,
            natural_height,
            max_rows,
            large_previews,
            columns,
            fit_columns,
            picture_edge,
            mut query,
            key,
            tooltip,
        } = self;
        let shown = Stack::new().show(ui, |ui, cx| {
            Self::body(
                ui,
                cx,
                &label,
                &mut value,
                &mut query,
                groups,
                (
                    group_display,
                    empty.as_ref(),
                    search,
                    search_label.as_ref(),
                    natural_height,
                    max_rows,
                    large_previews,
                    (columns, fit_columns),
                    picture_edge,
                    key.as_ref(),
                    tooltip.as_ref(),
                ),
            )
        });
        shown.inner.unwrap_or_else(|| IconPickerOutput { response: shown.output.clone(), picked: None, search_changed: false })
    }

    /// The search field over the grid, inside the picker's root container. The names of the closed groups are kept in
    /// the container's memory.
    fn body(
        ui: &mut Ui,
        cx: &mut BodyCx<'_>,
        label: &Label,
        value: &mut Bind<'a, Option<K>>,
        query: &mut Bind<'a, String>,
        groups: &[IconPickerGroup<K>],
        (group_display, empty, search, search_label, natural_height, max_rows, large_previews, (columns, fit_columns), picture_edge, key, tooltip): PickerBodyOptions<'_>,
    ) -> IconPickerOutput<K> {
        let env = Env::of(ui);
        let words = env.words::<PickerWords>();
        let grid_id = ui.scope_id().with("icons");
        let (query, search_changed) = match search {
            IconPickerSearch::Field | IconPickerSearch::KeepsQuery => {
                let name = search_label.cloned().unwrap_or_else(|| words.icon_search.clone());
                let field = TextField::search(name.clone(), query.reborrowed()).placeholder(name).drives(grid_id);
                let field = if search == IconPickerSearch::KeepsQuery { field.keeps_on_escape() } else { field };
                let field = field.show(ui);
                let query = match &field.shown {
                    Some(Mixed::Same(shown)) => shown.trim().to_owned(),
                    _ => String::new(),
                };
                (query, !field.events.is_empty())
            }
            IconPickerSearch::None => (query.value().map(|text| text.trim().to_owned()).unwrap_or_default(), false),
        };
        let matcher = (!query.is_empty()).then(|| Matcher::new(&env.folder(), &query));

        // The chosen category under `Filter`: 0 is All, `n` the group at `n - 1`. The strip's change applies before the
        // cells are built, so the grid shows the new category in the same pass.
        let mut category = 0;
        if group_display == IconPickerGroups::Filter {
            category = cx.memory::<Category>().0.min(groups.len());
            let tabs: Vec<(usize, String)> = std::iter::once((0, words.all.as_str().to_owned()))
                .chain(groups.iter().enumerate().map(|(at, group)| (at + 1, group.name.clone())))
                .collect();
            let source = keyed(&tabs, |tab: &(usize, String)| tab.0).with_text(|tab| Cow::Borrowed(tab.1.as_str()));
            let strip = TabStrip::new(label.clone()).kind(Env::of(ui).get::<DialogTabLook>().kind()).shown(category).show_items(
                ui,
                &source,
                &mut |key, _| Tab::new(tabs[*key].1.clone()),
            );
            for event in &strip.response.events {
                if let CollectionEvent::Selection { change: SelectionChange::Set(keys), .. } = event
                    && let Some(key) = keys.last()
                {
                    category = (*key).min(groups.len());
                }
            }
            // A tab the strip moved to its overflow menu is picked there, and reported as `picked`.
            if let Some(key) = strip.picked {
                category = key.min(groups.len());
            }
            cx.memory::<Category>().0 = category;
        }

        let mut items = Vec::new();
        let mut named = Vec::new();
        for (_, group) in groups.iter().enumerate().filter(|(at, _)| category == 0 || at + 1 == category) {
            let kept: Vec<&IconPickerItem<K>> =
                group.items.iter().filter(|item| matcher.as_ref().is_none_or(|matcher| item.matches(matcher))).collect();
            if kept.is_empty() {
                continue;
            }
            let headings = match group_display {
                IconPickerGroups::Headings => true,
                IconPickerGroups::FlatWhileSearching => matcher.is_none(),
                IconPickerGroups::Filter => false,
            };
            if headings && !group.name.is_empty() {
                named.push((items.len(), kept.len(), group.name.clone()));
            }
            items.extend(kept);
        }
        let closed = cx.memory::<ClosedGroups>().clone();
        // The header rows are keyed after the cells, whose keys are their positions.
        let shown_groups: Vec<TileGroup<usize>> = named
            .iter()
            .enumerate()
            .map(|(at, (start, count, name))| TileGroup::new(items.len() + at, *start, *count, name.clone()).open(!closed.0.contains(name)))
            .collect();
        let held: Option<K> = match value.reborrow().get() {
            Some(Mixed::Same(Some(key))) => Some(key),
            _ => None,
        };
        let selection =
            held.as_ref().and_then(|held| items.iter().position(|item| item.key == *held)).map_or_else(Selection::default, Selection::single);
        let columns = if fit_columns { columns.min(items.len()) } else { columns };
        let source = Cells { items };
        // The grid keeps the height of the tallest set it has shown at this width, so a category with fewer icons, or a
        // search, does not shrink the picker and the dialog around it. Not where `max_rows` caps the grid: that picker
        // sits in a popover that shrinks to a short search result.
        let width = ui.available_width();
        let kept = cx.memory::<Tallest>().clone();
        if max_rows.is_none() && kept.width.to_bits() == width.to_bits() {
            ui.set_min_height(kept.height);
        }
        let mut grid = TileGrid::<usize>::new(label.clone());
        if let Some(rows) = max_rows {
            grid = grid.max_rows(rows);
        }
        if let Some(key) = key {
            grid = grid.automation_key(key.clone());
        }
        if let Some(tooltip) = tooltip {
            grid = grid.tooltip(tooltip.clone());
        }
        // While a query narrows the cells the first match is active, so Enter in the field picks it; the stamp the query
        // gives the rows starts the lead afresh at each change.
        let lead = if matcher.is_some() { LeadOnOpen::First } else { LeadOnOpen::Selected };
        let grid = grid
            .id(grid_id)
            .lead_on_open(lead)
            .select(SelectMode::Single)
            .activate(ActivateOn::Click)
            .caption(CaptionPlace::None)
            .content_cells()
            .card_columns(columns)
            .picture_edge(picture_edge)
            .groups(&shown_groups)
            .collapsible()
            .selection(Bind::given(selection))
            .rows_stamp(query_stamp(&query, category))
            .natural_height(natural_height)
            .empty(empty.cloned().unwrap_or_else(|| words.icon_no_match.clone()))
            .show_items(ui, &source, &mut |at, _| {
                let item = source.items[*at];
                let tile = Tile::new(item.label.clone()).glyph_layout(item.glyph_layout);
                let tile = if large_previews { tile.large_icon() } else { tile };
                let tile = match item.lamp {
                    Some(tone) => tile.lamp(tone),
                    None => tile,
                };
                let tile = match &item.automation_key {
                    Some(key) => tile.automation_key(key.clone()),
                    None => tile,
                };
                let tile = match &item.tooltip {
                    Some(tooltip) => tile.tooltip(tooltip.clone()),
                    None => tile,
                };
                match (&item.glyph, &item.icon) {
                    (Some(glyph), _) => tile.glyph(glyph.clone()),
                    (None, Some(icon)) => tile.icon(icon.clone()),
                    (None, None) => tile,
                }
            });
        for event in &grid.events {
            let (group, open) = match event {
                GridEvent::GroupOpen { group, open } => (*group, Some(*open)),
                GridEvent::GroupPicked { group, .. } => (*group, None),
                _ => continue,
            };
            if let Some((_, _, name)) = named.get(group) {
                let closed = &mut cx.memory::<ClosedGroups>().0;
                if open.unwrap_or_else(|| closed.contains(name)) {
                    closed.remove(name);
                } else {
                    closed.insert(name.clone());
                }
            }
        }
        let picked = grid.response.events.iter().find_map(|event| match event {
            CollectionEvent::Activate(at) => source.items.get(*at).map(|item| item.key.clone()),
            _ => None,
        });
        if let Some(key) = &picked
            && held.as_ref() != Some(key)
        {
            let name: Arc<str> = Arc::from(label.as_str());
            value.reborrow().apply(&EditEvent::set(Mixed::Same(held), Some(key.clone()), name, None));
        }
        let height = grid.response.response.rect.height();
        let tallest = cx.memory::<Tallest>();
        if tallest.width.to_bits() != width.to_bits() {
            *tallest = Tallest { width, height };
        } else {
            tallest.height = tallest.height.max(height);
        }
        IconPickerOutput { response: grid.response.response, picked, search_changed }
    }
}

/// The names of the groups the user closed.
#[derive(Clone, Default)]
struct ClosedGroups(HashSet<String>);

/// The tallest the grid has been at a width.
#[derive(Clone, Default)]
struct Tallest {
    width: f32,
    height: f32,
}

/// The category the filter row shows: 0 is All, `n` the group at `n - 1`.
#[derive(Clone, Default)]
struct Category(usize);

/// The rows stamp of a search text inside a category: the same pair keeps the layout, another one rebuilds it.
fn query_stamp(query: &str, category: usize) -> u64 {
    use std::hash::Hasher as _;
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    (query, category).hash(&mut hasher);
    hasher.finish()
}
