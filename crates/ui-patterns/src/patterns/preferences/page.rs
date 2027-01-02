//! `PreferencesPage`: the preferences body without a window, applying each value at once.

#[cfg(feature = "suite")]
pub(crate) mod stories;

use super::model::{PageArrangement, PageSpec, PreferencesModel};
use super::results;
use super::rows::{RowsOut, ShownRow, reset_button, show_row};
use super::search::{self, Listed};
use super::window::PreferencesState;
use super::words::PreferencesWords;
use crate::contract::{
    Bind, BodyCx, CollectionEvent, Gap, Lazy, LeastWidth, NoValue, Outcome, Pad, Pattern, Politeness, Props, Scroll, Show as _, ShowCollection as _,
    ShowContainer as _, Sizing, announce,
};
use crate::dialog::TitleSlot;
use crate::display::{Divider, Shade, Text};
use crate::form::FieldGroup;
use crate::layout::{CellAlign, GridFit};
use crate::layout_components::{Grid, Row, Stack};
use crate::list::{List, ListRow, RowInk};
use crate::notices::{Notice, NoticeLayout};
use crate::patterns::form_dialogs::SectionList;
use crate::patterns::form_dialogs::section_list::section_body;
use crate::popover::PopupList;
use crate::primitives::IconSpec;
use crate::runtime::access::{announce_focus_entry, part_key};
use crate::runtime::env::{Env, Label, Units};
use crate::runtime::memory::Remember as _;
use crate::runtime::overlay::CloseReason;
use crate::runtime::requests::ColorRequest;
use crate::sections::{GroupBox, HeaderStrength, Section};
use crate::style::{SurfaceKind, TypeRole};
use crate::tabs::{DialogTabLook, Tab, TabStrip, TabWidth};
use crate::text::TextField;
use craft_behavior::{ColumnWidth, DisplayOrder, EditEvent, IconId, ItemSource, Mixed, Proposal, Selection, SelectionChange, SizeHint};
use craft_i18n::matcher::Matcher;
use craft_theme::variant::Tone;
use egui::{Id, Response, Ui};
use std::hash::{DefaultHasher, Hash as _, Hasher as _};
use std::sync::Arc;

/// How a [`PreferencesPage`] lays out the host's pages. Each keeps the same rows and edits; where the search
/// field and Reset Section stand, if anywhere, is as each layout says.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum PreferencesLayout {
    /// A page list beside the shown page, each row's control in a field named by the row: WordCraft's preferences.
    #[default]
    Paged,
    /// One scrolling column of cards, a card per listed page with its groups, each row's label then its control on one
    /// line and a short choice as a segmented control ([`RowSpec::pills`](super::RowSpec::pills)); the search field
    /// shows its match count beside it, and the column brings the picked page into view once: PdfCraft's preferences.
    Cards,
    /// [`Paged`](Self::Paged) as a desktop preferences dialog draws it: the page list in a frame as tall as the page,
    /// no heading over the page, and each titled group a framed group box with its title on the frame; the window puts
    /// OK and Cancel in a column at the end edge, and its page steps
    /// ([`PreferencesWindow::page_steps`](super::PreferencesWindow::page_steps)) in the footer: PhotoCraft's preferences.
    Classic,
    /// [`Classic`](Self::Classic)'s framed page list and group boxes with the buttons across the foot and no search
    /// field: the window leads its footer with Help and Reset… (the shown page's Reset Section, keyed `<key>.reset`)
    /// and ends it with Cancel and OK, with no Apply: FilmCraft's preferences.
    ClassicFooter,
    /// A tab strip of the pages with equal-width tabs, the shown page below in a sunken container; no search, page
    /// list or Reset Section. A tab press sets the selected page and reports it in [`PreferencesPageOutput::page`].
    Tabs,
}

impl PreferencesLayout {
    /// Whether the page list stands in a frame and each titled group is a framed group box.
    fn framed(self) -> bool {
        matches!(self, PreferencesLayout::Classic | PreferencesLayout::ClassicFooter)
    }
}

/// A preferences page that applies each value at once, with search and Reset Section. [`PreferencesWindow`] shows its
/// body through this page, so one page path remains.
///
/// - **Pages and search.** The page lists the host's pages that match the search (the empty ones dimmed) and shows
///   the picked one, or the first listed when the search hides it. Up, Down and Enter in the search field go to the
///   page list. With [`PreferencesLayout::Classic`] a suggestion list opens under the field while it holds text: Up
///   and Down move its highlight, and Enter or a click on a setting shows that setting's page and keeps the text. Its
///   first row opens a panel of every match with its description; a pick there clears the text, shows the setting's
///   page and highlights its row for about two seconds. With [`PreferencesLayout::Cards`] every listed page shows as a card in one scrolling column instead,
///   the search field shows how many settings match, and a picked page the column has not scrolled to is brought
///   into view once.
/// - **Edits.** Each edit reaches [`PreferencesModel::set`] in the pass it lands in, and Reset Section reaches
///   [`PreferencesModel::reset_page`]; the page has no OK, Cancel or Apply of its own.
/// - **State.** The search, the picked page and the error live in the bound [`PreferencesState`]. A page that has just
///   appeared starts with no search and no error; an edit, a custom row's or page's change, or a Reset clears the
///   error.
///
/// [`PreferencesWindow`]: super::PreferencesWindow
#[derive(Pattern, Props)]
pub struct PreferencesPage<'a> {
    state: Bind<'a, PreferencesState>,
    /// Lays the pages out as `layout` says.
    #[prop]
    layout: PreferencesLayout,
    /// In the paged layout, give the search and page list a column of their own, with optional
    /// [page icons](PreferencesModel::page_icon) and roomier headings and rows. Narrow rooms keep the compact layout.
    #[prop]
    spacious: bool,
    /// Keys the page's controls under the key: Reset Section is `<key>.reset`, and in [`PreferencesLayout::Cards`],
    /// where each card has its own, `<key>.reset.<page id>`.
    #[prop(into)]
    automation_key: Option<Arc<str>>,
    /// Shows the search field in the room a dialog's title row keeps for it ([`Dialog::title_room`]), with the
    /// placeholder "Search Preferences", instead of over the page list. Only [`PreferencesLayout::Paged`] and
    /// [`PreferencesLayout::Classic`] move it.
    ///
    /// [`Dialog::title_room`]: crate::dialog::Dialog::title_room
    #[prop(name = "search_in")]
    search_slot: Option<TitleSlot>,
    /// Reports the description of the row with a visible focus ring or under the pointer
    /// ([`PreferencesPageOutput::description`]) for the host to show. The live region announces the description
    /// each time focus enters its row, regardless of whether the ring shows.
    #[prop(flag)]
    descriptions: bool,
    /// Shows the description in this line of the window, whose text comes after the named row in the Tab order. While
    /// the text has the focus, the page keeps naming its row as long as it shows the row, so the pointer resting on
    /// another row does not take the text away.
    #[prop(vis = "pub(super)")]
    line: Option<LineText>,
}

/// The text of the line a window shows the description in, as the page needs it.
#[derive(Clone, Copy)]
pub(super) struct LineText {
    /// The id of the text, under which the page keeps the text's place in the Tab order: after the named row.
    pub id: Id,
    /// The text has the keyboard focus.
    pub reading: bool,
}

/// What a [`PreferencesPage`] reports: its response, the colour the host should pick and the page shown.
#[derive(Debug)]
#[non_exhaustive]
pub struct PreferencesPageOutput {
    /// The page's response.
    pub response: Response,
    /// A colour row asked for the picker; the host answers through [`PreferencesModel::set_color`].
    pub pick_color: Option<ColorRequest>,
    /// The id of the page shown, `None` when the search lists no page. With [`PreferencesLayout::Cards`], the picked
    /// page while the search lists it, else the first card.
    pub page: Option<String>,
    /// The ids of the pages the search lists, in order: the pages the footer's Previous and Next
    /// ([`PreferencesWindow::page_steps`](super::PreferencesWindow::page_steps)) step through.
    pub pages: Vec<String>,
    /// Escape reached the suggestion list under the search field: the window cancels, as Escape in the field does
    /// while no list is open.
    pub escaped: bool,
    /// With [`descriptions`](PreferencesPage::descriptions), the description of the row with a visible focus ring, else of
    /// the row under the pointer, else of the row it last named while that row is still shown; `None` when that row has
    /// none, or there is no such row.
    pub description: Option<Label>,
}

impl Outcome for PreferencesPageOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// What the rows of one run ask of the host: the values they edited, the page whose Reset Section was pressed and
/// whether a custom page changed the draft.
#[derive(Default)]
struct BodyOut {
    rows: RowsOut,
    reset: Option<String>,
    custom_changed: bool,
    /// Escape reached the suggestion list.
    escaped: bool,
    /// The pass time the body runs at.
    now: f64,
    /// The row to highlight.
    mark: Option<results::Mark>,
}

/// What one run of the page's body did: the state it read and the state it leaves, and what the rows asked for.
struct PageRun {
    before: PreferencesState,
    work: PreferencesState,
    out: BodyOut,
    page: Option<String>,
    listed: Vec<String>,
    description: Option<Label>,
}

/// The page remembers the row named by the description line.
#[derive(Clone, Debug, Default, PartialEq)]
struct LineMemory {
    named: Option<String>,
}

/// Returns the description for the line under the page ([`RowsOut::described`]); `reading` when the line has the focus.
/// The live region announces a row's description once each time focus enters the row. Only the accepted pass remembers
/// the displayed row.
fn description_line(ui: &Ui, cx: &mut BodyCx<'_>, rows: &RowsOut, reading: bool) -> Option<Label> {
    let memory = cx.memory_at::<LineMemory>(LINE_PART).clone();
    let named = rows.described(memory.named.as_deref(), reading);
    if !ui.is_sizing_pass() {
        if let Some((key, description)) = rows.focused_description() {
            announce_focus_entry(ui.ctx(), cx.key(LINE_PART), cx.key((LINE_PART, key)), description.clone());
        }
        cx.remember_when_shown(LINE_PART, LineMemory { named: named.as_ref().map(|(key, _)| key.clone()) }, |_| {});
    }
    named.and_then(|(_, text)| text)
}

/// The memory part of a page's description line.
const LINE_PART: &str = "description line";

impl<'a> PreferencesPage<'a> {
    /// A page over the host's `state`, laid out as [`PreferencesLayout::Paged`].
    pub fn new(state: Bind<'a, PreferencesState>) -> Self {
        PreferencesPage {
            state,
            layout: PreferencesLayout::default(),
            spacious: false,
            automation_key: None,
            search_slot: None,
            descriptions: false,
            line: None,
        }
    }

    /// Shows the page for this pass over `host`. The values the rows edit and Reset Section reach the host once, after
    /// the body's real run, so a measuring run of the body applies nothing.
    pub fn show<H: PreferencesModel + ?Sized>(self, ui: &mut Ui, host: &mut H) -> PreferencesPageOutput {
        let PreferencesPage { mut state, layout, spacious, automation_key, search_slot, descriptions, line } = self;
        let key = automation_key.as_deref();
        let env = Env::of(ui);
        let words = env.words::<PreferencesWords>();
        let units = env.units();
        let title: Arc<str> = words.title.as_str().into();
        let mut shown = Stack::new().fill().show(ui, |ui, cx| {
            let before = match state.reborrow().read(cx) {
                Some(Mixed::Same(held)) => held,
                _ => PreferencesState::default(),
            };
            let mut work = before.clone();
            if cx.appeared() {
                work.search.clear();
                work.error = None;
                work.suggestions = SuggestionMemory::default();
                work.results = None;
                // A pick the panel made before the window was hidden must not start its highlight in this session.
                results::forget_session(cx, &mut work);
            }
            let now = results::expire(cx, &mut work);
            if !matches!(layout, PreferencesLayout::Paged | PreferencesLayout::Classic | PreferencesLayout::ClassicFooter) {
                // Only a page beside its list draws the highlight. A kept pick would start it once the layout changes.
                work.located = None;
            }
            if layout != PreferencesLayout::Classic {
                // Only the classic layout draws the results panel. A kept one would reopen once that layout returns.
                work.results = None;
            }
            let folder = env.folder();
            let mut out = BodyOut { now, ..BodyOut::default() };
            out.rows.describe = descriptions;
            out.rows.line_after = line.and_then(|line| Some((cx.memory_at::<LineMemory>(LINE_PART).named.clone()?, line.id)));
            let listed: Vec<String>;
            let responsive = spacious && layout == PreferencesLayout::Paged;
            let spacious = responsive && ui.available_width() >= env.tokens.size.dialog.columns;
            let look = Look { words: &words, units: &units, layout, spacious, responsive, key };
            let page = match layout {
                PreferencesLayout::Paged | PreferencesLayout::Classic | PreferencesLayout::ClassicFooter => {
                    let collator = env.collator();
                    let order = |a: &str, b: &str| collator.compare(a, b);
                    let order: Option<LabelOrder<'_>> = (layout == PreferencesLayout::Classic).then_some(&order);
                    let snap = show_body(ui, &mut *host, &mut work, &look, search_slot, &mut out, |host, work| {
                        snapshot(host, &Matcher::new(&folder, work.search.trim()), &work.selected, order, spacious)
                    });
                    results::wake(cx, &work);
                    listed = snap.list.iter().map(|entry| entry.id.clone()).collect();
                    snap.shown.map(|page| page.id)
                }
                PreferencesLayout::Cards => {
                    let snap = cards_snapshot(&*host, &Matcher::new(&folder, work.search.trim()));
                    show_cards(ui, &mut *host, &snap, &mut work, &look, &mut out);
                    listed = snap.shown.iter().map(|page| page.id.clone()).collect();
                    let shown = snap.shown.iter().find(|page| page.id == work.selected).or(snap.shown.first());
                    shown.map(|page| page.id.clone())
                }
                PreferencesLayout::Tabs => {
                    // The tabs have no search field, so no suggestions: every page is listed, whatever search another
                    // layout left.
                    let everything = Matcher::new(&env.folder(), "");
                    let snap = snapshot(&*host, &everything, &work.selected, None, false);
                    show_tabs(ui, &mut *host, &snap, &mut work, &look, &mut out);
                    listed = snap.list.iter().map(|entry| entry.id.clone()).collect();
                    snap.shown.map(|page| page.id)
                }
            };
            let description = if descriptions {
                description_line(ui, cx, &out.rows, line.is_some_and(|line| line.reading))
            } else {
                // A page that stops showing the line forgets it, so turning the line on again starts afresh.
                if !ui.is_sizing_pass() {
                    cx.remember_when_shown(LINE_PART, LineMemory::default(), |_| {});
                }
                None
            };
            PageRun { before, work, out, page, listed, description }
        });
        let pick_color = shown
            .settle(|cx, run| {
                let edits = std::mem::take(&mut run.out.rows.edits);
                if !edits.is_empty() || run.out.reset.is_some() || run.out.custom_changed || run.out.rows.custom_changed {
                    run.work.error = None;
                }
                for (key, value) in edits {
                    host.set(&key, value);
                }
                if let Some(page) = &run.out.reset {
                    host.reset_page(page);
                }
                if run.work != run.before {
                    let event = EditEvent::set(Mixed::Same(run.before.clone()), run.work.clone(), title.clone(), None);
                    let _ = state.reborrow().write(cx, &event);
                }
                run.out.rows.pick_color.take()
            })
            .flatten();
        let (page, pages, escaped, description) =
            shown.inner.map_or((None, Vec::new(), false, None), |run| (run.page, run.listed, run.out.escaped, run.description));
        PreferencesPageOutput { response: shown.output, pick_color, page, pages, escaped, description }
    }
}

/// One entry of the page list.
struct PageEntry {
    id: String,
    title: Label,
    /// [`PageSpec::hint`](super::PageSpec::hint): the tab's or list row's tooltip.
    hint: Option<Label>,
    /// Drawn before the title.
    icon: Option<IconId>,
    dimmed: bool,
}

/// A group of the shown page: its title and the rows the search keeps.
struct ShownGroup {
    title: Option<Label>,
    rows: Vec<ShownRow>,
}

/// The page to draw, copied from the host's model so that the host can be borrowed again to draw custom rows.
struct ShownPage {
    id: String,
    title: Label,
    custom: bool,
    resettable: bool,
    arrangement: PageArrangement,
    footnote: Option<Label>,
    groups: Vec<ShownGroup>,
}

/// What the host's pages look like under the search: the pages to list, the page to show and the settings the
/// suggestion list offers.
struct Snapshot {
    list: Vec<PageEntry>,
    shown: Option<ShownPage>,
    searching: bool,
    /// The offered settings with their page titles; empty without a suggestion list.
    suggestions: Vec<(search::Suggestion, Label)>,
}

impl Snapshot {
    fn entry(&self, key: &str) -> Option<&PageEntry> {
        self.list.iter().find(|entry| entry.id == key)
    }

    fn row(&self, key: &str) -> ListRow<'static> {
        let entry = self.entry(key);
        let mut row = ListRow::new(entry.map_or_else(Label::default, |entry| entry.title.clone()));
        if let Some(hint) = entry.and_then(|entry| entry.hint.clone()) {
            row = row.tooltip(hint);
        }
        let row = match entry.and_then(|entry| entry.icon.clone()) {
            Some(icon) => row.icon(IconSpec::svg(icon)),
            None => row,
        };
        if entry.is_some_and(|entry| entry.dimmed) { row.ink(RowInk::Dimmed) } else { row }
    }
}

/// What the host's pages look like under the search as cards: the cards to show, in order, and how many settings the
/// search matched.
struct CardsSnapshot {
    shown: Vec<ShownPage>,
    searching: bool,
    /// The settings the search matched: rows whose text matches and a custom page's own settings that match; a listed
    /// page that has none counts itself.
    matches: usize,
}

/// How the suggestion list sorts two labels: the scope's collation.
type LabelOrder<'a> = &'a dyn Fn(&str, &str) -> std::cmp::Ordering;

/// The listed pages of `host` under `matcher`, and the part of the selected page the search keeps (the first listed
/// page when the search hides the selected one). With an `order`, the settings the suggestion list offers, sorted
/// by it.
fn snapshot<H: PreferencesModel + ?Sized>(host: &H, matcher: &Matcher, selected: &str, order: Option<LabelOrder<'_>>, spacious: bool) -> Snapshot {
    let pages = host.pages();
    let listed = search::list_pages(&pages, matcher);
    let list = listed
        .iter()
        .map(|l| {
            let page = &pages[l.index];
            let icon = if spacious { host.page_icon(page.id) } else { None };
            PageEntry {
                id: page.id.to_owned(),
                title: Label::from(page.title.to_owned()),
                hint: page.hint.map(|hint| Label::from(hint.to_owned())),
                icon: icon.or_else(|| page.icon.clone()),
                dimmed: l.dimmed,
            }
        })
        .collect();
    let shown = search::shown_position(&listed, &pages, selected).map(|at| shown_page(matcher, &listed[at], &pages[listed[at].index]));
    let suggestions = order
        .map(|order| {
            search::suggestions(&pages, matcher, order)
                .into_iter()
                .map(|offered| {
                    let title =
                        pages.iter().find(|page| page.id == offered.page).map_or_else(Label::default, |page| Label::from(page.title.to_owned()));
                    (offered, title)
                })
                .collect()
        })
        .unwrap_or_default();
    Snapshot { list, shown, searching: !matcher.is_empty(), suggestions }
}

/// The cards of `host` under `matcher`: every listed page, each with the rows the search keeps.
fn cards_snapshot<H: PreferencesModel + ?Sized>(host: &H, matcher: &Matcher) -> CardsSnapshot {
    let pages = host.pages();
    let listed = search::list_pages(&pages, matcher);
    let searching = !matcher.is_empty();
    let mut matches = 0;
    let shown = listed
        .iter()
        .map(|l| {
            let page = &pages[l.index];
            if searching {
                let rows = page.groups.iter().flat_map(|g| &g.rows).filter(|r| r.visible && search::row_matches(matcher, r)).count();
                let own = page.own_settings().iter().filter(|setting| search::setting_matches(matcher, setting)).count();
                let found = rows + own;
                matches += found.max(usize::from(!page.has_content() || l.all_rows && found == 0));
            }
            shown_page(matcher, l, page)
        })
        .collect();
    CardsSnapshot { shown, searching, matches }
}

fn shown_page(matcher: &Matcher, listed: &Listed, page: &PageSpec<'_>) -> ShownPage {
    let groups = page
        .groups
        .iter()
        .filter_map(|group| {
            let rows: Vec<ShownRow> = group.rows.iter().filter(|row| search::row_shown(matcher, listed, row)).map(ShownRow::of).collect();
            (!rows.is_empty()).then(|| ShownGroup { title: group.title.map(|title| Label::from(title.to_owned())), rows })
        })
        .collect();
    ShownPage {
        id: page.id.to_owned(),
        title: Label::from(page.title.to_owned()),
        custom: page.custom,
        resettable: page.resettable,
        arrangement: page.arrangement,
        footnote: page.footnote.map(|note| Label::from(note.to_owned())),
        groups,
    }
}

/// What a body draws with: the words, the units, the layout and the key its controls are keyed under.
#[derive(Clone, Copy)]
struct Look<'a> {
    words: &'a PreferencesWords,
    units: &'a Units,
    layout: PreferencesLayout,
    spacious: bool,
    responsive: bool,
    key: Option<&'a str>,
}

/// The page list's rows: one per listed page, keyed by the page id.
struct Pages<'a> {
    entries: &'a [PageEntry],
    size: SizeHint,
}

impl DisplayOrder<String> for Pages<'_> {
    fn len(&self) -> usize {
        self.entries.len()
    }

    fn key(&self, at: usize) -> String {
        self.entries[at].id.clone()
    }

    fn text(&self, at: usize) -> Option<std::borrow::Cow<'_, str>> {
        Some(std::borrow::Cow::Borrowed(self.entries[at].title.as_str()))
    }
}

impl ItemSource<String> for Pages<'_> {
    fn size_hint(&self, _: usize) -> SizeHint {
        self.size
    }
}

/// Shows the search field (in `slot` when the window's title row keeps one for it), the page list and the page, and returns the snapshot `build` made of the host's pages
/// under the search. `state.search` and `state.selected` change as the user types and picks; the rows' edits and a
/// press of Reset Section go to `out`. The snapshot follows the search field in both layouts, so the list and the page
/// match the text the field holds now.
fn show_body<H: PreferencesModel + ?Sized>(
    ui: &mut Ui,
    host: &mut H,
    state: &mut PreferencesState,
    look: &Look<'_>,
    slot: Option<TitleSlot>,
    out: &mut BodyOut,
    build: impl Fn(&H, &PreferencesState) -> Snapshot,
) -> Snapshot {
    let words = look.words;
    let list_id = ui.scope_id().with("pages");
    let classic = look.layout == PreferencesLayout::Classic;
    if classic {
        state.suggestions.follow(&state.search);
    }
    // While the suggestion list is open the field drives it, else the page list. The field keeps the key focus either way.
    let suggestions_id = ui.scope_id().with("suggestions");
    let driven = if classic && suggesting(state) { suggestions_id } else { list_id };
    let in_column = look.spacious && slot.is_none();
    let search = |ui: &mut Ui, text: &mut String| {
        let mut field = TextField::search(words.search_label.clone(), Bind::bound(text)).keeps_on_escape().drives(driven);
        if look.responsive {
            // Resizing moves the field between the page and the navigation column.
            field = field.id(list_id.with("search"));
        }
        if in_column {
            field = field.sizing(Sizing::FillWidth);
        }
        match slot {
            // In the title row's room, left of the close action, as wide as the room.
            Some(slot) => slot.hold(ui, |ui, rect| field.placeholder(words.title_search_placeholder.clone()).show_at(ui, rect).response),
            None => field.placeholder(words.search_placeholder.clone()).show(ui).response,
        }
    };
    let field = (!in_column && look.layout != PreferencesLayout::ClassicFooter).then(|| search(ui, &mut state.search));
    let mut snap = build(&*host, state);
    out.mark = results::mark(ui, out.now, &*host, state, snap.shown.as_ref().map(|page| page.id.as_str()), words);
    if let Some(field) = field.as_ref().filter(|_| classic) {
        state.suggestions.follow(&state.search);
        out.escaped |= show_suggestions(ui, field, suggestions_id, &snap, state, words);
        results::show(ui, field, &*host, state, words);
    }
    let no_matches = |ui: &mut Ui| {
        Notice::new(Tone::Info, words.no_matches.clone()).layout(NoticeLayout::Centred).show(ui);
    };
    let mut picked = None;
    if !in_column && snap.shown.is_none() {
        no_matches(ui);
    } else if look.spacious {
        let tokens = &Env::of(ui).tokens;
        let body = &tokens.typography.body;
        let height = tokens.size.bar.options.max(tokens.size.row.item).max(tokens.size.row.tree);
        let size = SizeHint::Height(height.max(body.line_height).max(body.size));
        Row::new().fill().gap(Gap::Section).show(ui, |ui, cx| {
            // Keep the field in the same scope when the last match disappears. On an edit both
            // columns and the footer need the new snapshot before they handle this frame's input.
            Stack::new().sizing(Sizing::RoleWidthAtMost(LeastWidth::SideMenu)).gap(Gap::Section).show(ui, |ui, _| {
                if in_column {
                    let previous = state.search.clone();
                    search(ui, &mut state.search);
                    if state.search != previous {
                        snap = build(&*host, state);
                        out.mark = results::mark(ui, out.now, &*host, state, snap.shown.as_ref().map(|page| page.id.as_str()), words);
                    }
                }
                if let Some(page) = &snap.shown {
                    let source = Pages { entries: &snap.list, size };
                    let sections = SectionList::new(words.pages_label.clone(), &source, page.id.clone()).id(list_id);
                    if let Some(key) = sections.show_section_list(ui, cx, Sizing::Fill, |key| snap.row(key)) {
                        picked = Some(key);
                    }
                }
            });
            Divider::vertical().show(ui);
            let label = snap.shown.as_ref().map(|page| page.title.clone());
            section_body(cx, label).gap(Gap::Section).show(ui, |ui, _| match &snap.shown {
                Some(page) => show_page(ui, host, page, snap.searching, look, out),
                None => no_matches(ui),
            });
        });
    } else if let Some(page) = &snap.shown {
        let source = Pages { entries: &snap.list, size: SizeHint::Auto };
        let mut sections = SectionList::new(words.pages_label.clone(), &source, page.id.clone())
            .id(list_id)
            .body_label(page.title.clone())
            .select_when_narrow(|key| snap.entry(key).map_or_else(Label::default, |entry| entry.title.clone()));
        if look.layout.framed() {
            sections = sections.framed();
        }
        picked = sections.show(ui, |key| snap.row(key), |ui| show_page(ui, host, page, snap.searching, look, out));
    }
    if let Some(key) = picked {
        state.selected = key;
    }
    snap
}

/// What the suggestion list under the search field keeps between passes, all for one query: the exact search text it
/// last saw. Any edit of that text, clearing included, forgets the rest, so the list opens again with the see-all row
/// highlighted; passes with no edit keep both.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct SuggestionMemory {
    /// The search text the list last saw.
    query: String,
    /// Whether the list was closed (a pick, a press outside, focus leaving) at `query`.
    closed: bool,
    /// The highlighted row, which is the list's selected option.
    highlight: usize,
}

impl SuggestionMemory {
    /// Forgets the dismissal and the highlight when `search` is not the text the list last saw.
    fn follow(&mut self, search: &str) {
        if self.query != search {
            *self = Self { query: search.to_owned(), ..Self::default() };
        }
    }

    /// Closes the list for `search`, as a pick from it does: it opens again once the text changes.
    pub(super) fn close_at(&mut self, search: &str) {
        self.follow(search);
        self.closed = true;
    }

    /// A stamp of the query, so the list's own keyboard lead resets with the highlight.
    fn stamp(&self) -> u64 {
        let mut stamp = DefaultHasher::new();
        self.query.hash(&mut stamp);
        stamp.finish()
    }
}

/// Whether the suggestion list under the search field is open: there is search text, and the list was not closed
/// since the text last changed. The memory follows the search text first.
fn suggesting(state: &PreferencesState) -> bool {
    !state.search.trim().is_empty() && !state.suggestions.closed
}

/// A row of the suggestion list.
enum Offer {
    /// The first row: the typed text, to open the results panel.
    SeeAll,
    /// A setting, by its place in the snapshot's suggestions.
    Setting(usize),
    /// The only row when no setting matches.
    NoResults,
}

/// The suggestion list's rows by their labels, keyed by position.
struct Offers<'a>(&'a [Label]);

impl DisplayOrder<usize> for Offers<'_> {
    fn len(&self) -> usize {
        self.0.len()
    }

    fn key(&self, at: usize) -> usize {
        at
    }

    fn index_of(&self, key: &usize) -> Option<usize> {
        (*key < self.0.len()).then_some(*key)
    }

    fn text(&self, at: usize) -> Option<std::borrow::Cow<'_, str>> {
        Some(std::borrow::Cow::Borrowed(self.0[at].as_str()))
    }
}

impl ItemSource<usize> for Offers<'_> {}

/// The suggestion list under the search field `field` while there is search text: the see-all row, highlighted when
/// the list opens, then the offered settings, or a no-results row. The field keeps the key focus, so typing goes on
/// there, and drives the list: Up and Down move the highlight, which is the list's selected option. Enter or a click on a setting closes
/// the list and shows the setting's page with its page-list row selected, keeping the typed text, and announces the
/// page. Enter or a click on the see-all row closes the list and opens the results panel ([`results::show`]); on the
/// no-results row it changes nothing. Tab or a press outside closes the list; Escape,
/// which the list takes as the top layer, is reported (`true`), so the window cancels as Escape in the field does.
fn show_suggestions(
    ui: &mut Ui,
    field: &Response,
    list_id: egui::Id,
    snap: &Snapshot,
    state: &mut PreferencesState,
    words: &PreferencesWords,
) -> bool {
    let mut open = suggesting(state);
    if !open {
        return false;
    }
    let typed = state.search.trim().to_owned();
    let mut offers = Vec::with_capacity(snap.suggestions.len() + 1);
    let mut labels = Vec::with_capacity(snap.suggestions.len() + 1);
    if snap.suggestions.is_empty() {
        offers.push(Offer::NoResults);
        labels.push(Label::from(words.no_results.fill(&[("text", &typed)])));
    } else {
        offers.push(Offer::SeeAll);
        labels.push(Label::from(words.see_all.fill(&[("text", &typed)])));
        for (at, (offered, _)) in snap.suggestions.iter().enumerate() {
            offers.push(Offer::Setting(at));
            labels.push(Label::from(offered.label.clone()));
        }
    }
    let name = words.suggestions_label.clone();
    // The highlighted row is the list's selected option: the see-all row when the list opens or the text changes.
    let mut highlight = state.suggestions.highlight.min(labels.len().saturating_sub(1));
    let stamp = state.suggestions.stamp();
    let mut picked = None;
    // The list is as wide as the field: a longer label ends in an ellipsis.
    let wide = LeastWidth::Points(field.rect.width().round().clamp(0.0, f32::from(u16::MAX)) as u16);
    let shown = PopupList::new(name.clone(), Bind::bound(&mut open))
        .opened_by(field)
        .overlay(|mut overlay| {
            // The no-results row does not close the list.
            overlay.dismiss.on_activate = false;
            overlay.most_width(wide)
        })
        .show(ui, |ui, _| {
            let shown = List::<usize>::options(name.clone())
                .id(list_id)
                .selection(Bind::given(Selection::single(highlight)))
                .rows_stamp(stamp)
                .show_items(ui, &Offers(&labels), &mut |at, _| ListRow::new(labels[*at].clone()).option());
            for event in shown.events {
                match event {
                    CollectionEvent::Activate(at) => picked = Some(at),
                    CollectionEvent::LeadMoved { key, .. } => highlight = key,
                    _ => {}
                }
            }
        });
    state.suggestions.highlight = highlight;
    let picked = picked.and_then(|at| offers.get(at));
    if let Some(Offer::SeeAll) = picked {
        state.results = Some(typed);
        open = false;
    }
    if let Some(Offer::Setting(at)) = picked
        && let Some((offered, page)) = snap.suggestions.get(*at)
    {
        state.selected.clone_from(&offered.page);
        open = false;
        announce(ui.ctx(), words.page_shown.fill(&[("setting", &offered.label), ("page", page.as_str())]), Politeness::Polite);
    }
    if !open {
        state.suggestions.closed = true;
    }
    // Escape closes the whole window as Cancel, with the list open too: the list takes it as the top layer.
    shown.output.closed == Some(CloseReason::Escape)
}

/// Shows the pages as a strip of equal-width tabs over the shown page in a sunken panel. A tab press, or a pick from
/// the strip's overflow menu, sets `state.selected`; the rows' edits go to `out`. Each tab is keyed
/// `<key>.tab.<page id>`.
fn show_tabs<H: PreferencesModel + ?Sized>(
    ui: &mut Ui,
    host: &mut H,
    snap: &Snapshot,
    state: &mut PreferencesState,
    look: &Look<'_>,
    out: &mut BodyOut,
) {
    let Some(page) = &snap.shown else {
        // With no search, only a host without pages lists none.
        Notice::new(Tone::Info, look.words.empty_page.clone()).layout(NoticeLayout::Centred).show(ui);
        return;
    };
    let source = Pages { entries: &snap.list, size: SizeHint::Auto };
    let kind = Env::of(ui).get::<DialogTabLook>().kind();
    let strip = TabStrip::new(look.words.pages_label.clone()).kind(kind).width(TabWidth::Fill).shown(page.id.clone()).show_items(
        ui,
        &source,
        &mut |id: &String, _| {
            let entry = snap.list.iter().find(|entry| entry.id == *id);
            let mut tab = Tab::new(entry.map_or_else(Label::default, |entry| entry.title.clone()));
            if let Some(hint) = entry.and_then(|entry| entry.hint.clone()) {
                tab = tab.tooltip(hint);
            }
            match look.key {
                Some(owner) => tab.automation_key(part_key(owner, &format!("tab.{id}"))),
                None => tab,
            }
        },
    );
    for event in strip.response.events {
        if let CollectionEvent::Selection { change: SelectionChange::Set(keys), .. } = event
            && let Some(id) = keys.into_iter().last()
        {
            state.selected = id;
        }
    }
    if let Some(id) = strip.picked {
        state.selected = id;
    }
    Stack::new().fill_width().surface(SurfaceKind::Sunken).pad(Pad::Regular).label(page.title.clone()).show(ui, |ui, _| {
        show_page(ui, host, page, false, look, out);
    });
}

/// The page's title, groups, footnote and Reset Section.
fn show_page<H: PreferencesModel + ?Sized>(ui: &mut Ui, host: &mut H, page: &ShownPage, searching: bool, look: &Look<'_>, out: &mut BodyOut) {
    let Look { words, units, layout, spacious, key, .. } = *look;
    let classic = layout.framed();
    if out.mark.is_some() {
        results::note_page_top(ui);
    }
    // A framed page list names the page beside it, and the shown tab names the page over it.
    if !classic && layout != PreferencesLayout::Tabs {
        Text::new(page.title.clone()).role(if spacious { TypeRole::PageTitle } else { TypeRole::Title }).show(ui);
    }
    if page.custom {
        Stack::new().show(ui, |ui, _| out.custom_changed |= results::mark_for_host(ui, out.mark.as_ref(), |ui| host.custom_page(ui, &page.id)));
    } else if page.groups.is_empty() && !searching {
        Notice::new(Tone::Info, words.empty_page.clone()).layout(NoticeLayout::Centred).show(ui);
    }
    if !page.groups.is_empty() {
        let mut fields = FieldGroup::new(page.title.clone());
        if spacious {
            fields = fields.gap(Gap::PageSection);
        }
        fields.show(ui, |ui, _| {
            show_groups(ui, page.arrangement, page.groups.len(), |ui, at| {
                let group = &page.groups[at];
                let mut rows = |ui: &mut Ui| {
                    show_columns(ui, at, &group.rows, spacious, |ui, row| {
                        results::show_marked(ui, out.mark.as_ref(), &row.key, |ui| {
                            show_row(ui, host, row, units, (PreferencesLayout::Paged, key), &mut out.rows);
                        });
                    });
                };
                match &group.title {
                    Some(title) if classic => {
                        GroupBox::new(title.clone(), None).id_salt(at).show(ui, |ui, _| rows(ui));
                    }
                    Some(title) => {
                        let mut section = Section::fixed(title.clone()).id_salt(at);
                        if spacious {
                            section = section.strength(HeaderStrength::Heading).header_gap(Gap::PageHeading);
                        }
                        section.show(ui, |ui, _| rows(ui));
                    }
                    None => rows(ui),
                }
            });
        });
    }
    if let Some(note) = &page.footnote {
        Text::new(note.clone()).role(TypeRole::Caption).shade(Shade::Muted).show(ui);
    }
    // ClassicFooter's window carries the page's reset in its footer; the tabs offer none.
    if page.resettable
        && layout != PreferencesLayout::ClassicFooter
        && layout != PreferencesLayout::Tabs
        && !searching
        && (page.custom || !page.groups.is_empty())
        && reset_button(ui, words.reset_section.clone(), key.map(|key| format!("{key}.reset")))
    {
        out.reset = Some(page.id.clone());
    }
}

/// Shows the search field with its match count over the cards: one scrolling column, a card per page. `state.search`
/// changes as the user types; a `state.selected` the column has not scrolled to yet is brought into view once.
fn show_cards<H: PreferencesModel + ?Sized>(
    ui: &mut Ui,
    host: &mut H,
    snap: &CardsSnapshot,
    state: &mut PreferencesState,
    look: &Look<'_>,
    out: &mut BodyOut,
) {
    let words = look.words;
    Row::new().fill_width().show(ui, |ui, _| {
        TextField::search(words.search_label.clone(), Bind::bound(&mut state.search))
            .keeps_on_escape()
            .placeholder(words.search_placeholder.clone())
            .show(ui);
        if snap.searching {
            let env = Env::of(ui);
            let n = env.format().integer(snap.matches as u64);
            let text = if snap.matches == 1 { words.match_one.fill(&[("n", &n)]) } else { words.match_other.fill(&[("n", &n)]) };
            let shade = if snap.matches == 0 { Shade::Faint } else { Shade::Muted };
            Text::new(text).role(TypeRole::Caption).shade(shade).show(ui);
        }
    });
    if snap.shown.is_empty() {
        Notice::new(Tone::Info, words.no_matches.clone()).layout(NoticeLayout::Centred).show(ui);
        return;
    }
    // The scroll goes to the page the host named once, when it is first shown or changes.
    let jump = !state.selected.is_empty() && state.scrolled_to != state.selected && snap.shown.iter().any(|page| page.id == state.selected);
    Stack::new().fill().scroll(Scroll::vertical()).label(words.cards_label.clone()).show(ui, |ui, _| {
        for page in &snap.shown {
            // A contract scroll body ignores `scroll_to_rect`; a reveal mark at the card's top makes it glide there.
            Lazy::new(("card", page.id.as_str()), 0.0).reveal(jump && page.id == state.selected).mark(ui);
            show_card(ui, host, page, snap.searching, look, out);
        }
    });
    if jump {
        state.scrolled_to = state.selected.clone();
    }
}

/// One page as a card: its title, groups, footnote and Reset Section.
fn show_card<H: PreferencesModel + ?Sized>(ui: &mut Ui, host: &mut H, page: &ShownPage, searching: bool, look: &Look<'_>, out: &mut BodyOut) {
    let Look { words, units, key, .. } = *look;
    Stack::new().fill_width().surface(SurfaceKind::Raised).pad(Pad::Regular).label(page.title.clone()).id_salt(page.id.as_str()).show(ui, |ui, _| {
        Text::new(page.title.clone()).role(TypeRole::Heading).show(ui);
        if page.custom {
            Stack::new().show(ui, |ui, _| out.custom_changed |= host.custom_page(ui, &page.id));
        } else if page.groups.is_empty() && !searching {
            Notice::new(Tone::Info, words.empty_page.clone()).layout(NoticeLayout::Centred).show(ui);
        }
        show_groups(ui, page.arrangement, page.groups.len(), |ui, at| {
            let group = &page.groups[at];
            let mut rows = |ui: &mut Ui| {
                let name = group.title.clone().unwrap_or_else(|| page.title.clone());
                FieldGroup::new(name).show(ui, |ui, _| {
                    show_columns(ui, at, &group.rows, false, |ui, row| {
                        show_row(ui, host, row, units, (PreferencesLayout::Cards, key), &mut out.rows)
                    });
                });
            };
            match &group.title {
                Some(title) => {
                    Section::fixed(title.clone()).id_salt(at).show(ui, |ui, _| rows(ui));
                }
                None => rows(ui),
            }
        });
        if let Some(note) = &page.footnote {
            Text::new(note.clone()).role(TypeRole::Caption).shade(Shade::Muted).show(ui);
        }
        let reset_key = key.map(|key| format!("{key}.reset.{}", page.id));
        if page.resettable && !searching && (page.custom || !page.groups.is_empty()) && reset_button(ui, words.reset_section.clone(), reset_key) {
            out.reset = Some(page.id.clone());
        }
    });
}

/// The two equal columns of a [`PageArrangement::Two`] page.
const HALVES: [ColumnWidth; 2] = [ColumnWidth::fill(1.0), ColumnWidth::fill(1.0)];

/// Shows the rows of group `at`, each through `row`: in one stack, or, when some stand in the second column, in two
/// columns of equal width side by side, the other rows in order down the first and those down the second. Two columns
/// wider at their least than the room stand one under the other. One drag sets every check box of the group it crosses,
/// in either column and in the rows the host draws.
fn show_columns(ui: &mut Ui, at: usize, rows: &[ShownRow], spacious: bool, mut row: impl FnMut(&mut Ui, &ShownRow)) {
    let stack = || if spacious { Stack::new().gap(Gap::Item) } else { Stack::new() };
    if !rows.iter().any(|shown| shown.second_column) {
        stack().toggle_sweep().id_salt(at).show(ui, |ui, _| rows.iter().for_each(|shown| row(ui, shown)));
        return;
    }
    let columns = Grid::new(&HALVES).fill_width().gap(Gap::Section).cells(CellAlign::Top).fit(GridFit::Stack);
    columns.toggle_sweep().id_salt(at).show(ui, |ui, _| {
        for second in [false, true] {
            stack()
                .id_salt((at, second))
                .show(ui, |ui, _| rows.iter().filter(|shown| shown.second_column == second).for_each(|shown| row(ui, shown)));
        }
    });
}

/// Shows a page's `count` groups, each through `group`, as `arrangement` lays them out. In two columns each group is
/// measured at a column's width and goes to the column shorter so far, so the columns end as level as the groups'
/// order allows; a room narrower than `size.dialog.columns`, or a page of one group, stacks them in order, and two
/// columns that do not fit the room at their least widths stand one under the other.
fn show_groups(ui: &mut Ui, arrangement: PageArrangement, count: usize, mut group: impl FnMut(&mut Ui, usize)) {
    let room = ui.available_width();
    let two = arrangement == PageArrangement::Two && count > 1 && room.is_finite() && room >= Env::of(ui).tokens.size.dialog.columns;
    if !two {
        for at in 0..count {
            group(ui, at);
        }
        return;
    }
    let gap = Gap::Section.points(ui);
    let width = ((room - gap) / 2.0).max(0.0);
    let mut heights = [0.0_f32; 2];
    let mut columns: [Vec<usize>; 2] = [Vec::new(), Vec::new()];
    for at in 0..count {
        let height = Stack::new().id_salt(("measure", at)).with_changes(ui).measure_in(ui, Proposal::Width(width), |ui, _| group(ui, at)).y;
        let column = usize::from(heights[1] < heights[0]);
        heights[column] += height + gap;
        columns[column].push(at);
    }
    // Two columns wider at their least than the room (a line that neither wraps nor shrinks) go one under the other,
    // so neither runs past the page (`GridFit::Stack`).
    Grid::new(&HALVES).fill_width().gap(Gap::Section).cells(CellAlign::Top).fit(GridFit::Stack).show(ui, |ui, _| {
        for (side, groups) in columns.iter().enumerate() {
            Stack::new().fill_width().gap(Gap::Section).id_salt(side).show(ui, |ui, _| {
                for &at in groups {
                    group(ui, at);
                }
            });
        }
    });
}
