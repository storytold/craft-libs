//! `PreferencesPage`: the preferences body without a window, applying each value at once.

#[cfg(feature = "suite")]
pub(crate) mod stories;

use super::model::{PageArrangement, PageSpec, PreferencesModel};
use super::rows::{RowsOut, ShownRow, reset_button, show_row};
use super::search::{self, Listed};
use super::window::PreferencesState;
use super::words::PreferencesWords;
use crate::contract::{Bind, BodyCx, Gap, Lazy, NoValue, Outcome, Pad, Pattern, Props, Scroll, Show as _, ShowContainer as _, Sizing};
use crate::display::{Shade, Text};
use crate::form::FieldGroup;
use crate::layout::{CellAlign, GridFit};
use crate::layout_components::{Grid, Row, Stack};
use crate::list::{ListRow, RowInk};
use crate::notices::{Notice, NoticeLayout};
use crate::patterns::form_dialogs::SectionList;
use crate::runtime::access::announce_focus_entry;
use crate::runtime::env::{Env, Label, Units};
use crate::runtime::memory::Remember;
use crate::runtime::requests::ColorRequest;
use crate::sections::{GroupBox, HeaderStrength, Section};
use crate::style::{SurfaceKind, TypeRole};
use crate::text::TextField;
use craft_behavior::{ColumnWidth, DisplayOrder, EditEvent, IconId, ItemSource, Mixed, Proposal, SizeHint};
use craft_i18n::matcher::Matcher;
use craft_theme::variant::Tone;
use egui::{Response, Ui};
use std::sync::Arc;

/// How a [`PreferencesPage`] lays out the host's pages. Both keep the same search, rows, edits and Reset Section.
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
///   page list. With [`PreferencesLayout::Cards`] every listed page shows as a card in one scrolling column instead,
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
    /// Reports the description of the row with a visible focus ring or under the pointer
    /// ([`PreferencesPageOutput::description`]) for the host to show. The live region announces the description
    /// each time focus enters its row, regardless of whether the ring shows.
    #[prop(flag)]
    descriptions: bool,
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

/// Returns the description for the line under the page ([`RowsOut::described`]). The live region announces a row's
/// description once each time focus enters the row. Only the accepted pass remembers the displayed row.
fn description_line(ui: &Ui, cx: &mut BodyCx<'_>, rows: &RowsOut) -> Option<Label> {
    let memory = cx.memory_at::<LineMemory>(LINE_PART).clone();
    let named = rows.described(memory.named.as_deref());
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
        PreferencesPage { state, layout: PreferencesLayout::default(), spacious: false, automation_key: None, descriptions: false }
    }

    /// Shows the page for this pass over `host`. The values the rows edit and Reset Section reach the host once, after
    /// the body's real run, so a measuring run of the body applies nothing.
    pub fn show<H: PreferencesModel + ?Sized>(self, ui: &mut Ui, host: &mut H) -> PreferencesPageOutput {
        let PreferencesPage { mut state, layout, spacious, automation_key, descriptions } = self;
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
            }
            let matcher = Matcher::new(&env.folder(), work.search.trim());
            let mut out = BodyOut::default();
            out.rows.describe = descriptions;
            let listed: Vec<String>;
            let scroll_list = spacious && layout == PreferencesLayout::Paged;
            let spacious = scroll_list && ui.available_width() >= env.tokens.size.dialog.columns;
            let look = Look { words: &words, units: &units, layout, spacious, scroll_list, key };
            let page = match layout {
                PreferencesLayout::Paged | PreferencesLayout::Classic | PreferencesLayout::ClassicFooter => {
                    let snap = snapshot(&*host, &matcher, &work.selected, spacious);
                    show_body(ui, &mut *host, &snap, &mut work, &look, &mut out);
                    listed = snap.list.iter().map(|entry| entry.id.clone()).collect();
                    snap.shown.map(|page| page.id)
                }
                PreferencesLayout::Cards => {
                    let snap = cards_snapshot(&*host, &matcher);
                    show_cards(ui, &mut *host, &snap, &mut work, &look, &mut out);
                    listed = snap.shown.iter().map(|page| page.id.clone()).collect();
                    let shown = snap.shown.iter().find(|page| page.id == work.selected).or(snap.shown.first());
                    shown.map(|page| page.id.clone())
                }
            };
            let description = if descriptions {
                description_line(ui, cx, &out.rows)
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
        let (page, pages, description) = shown.inner.map_or((None, Vec::new(), None), |run| (run.page, run.listed, run.description));
        PreferencesPageOutput { response: shown.output, pick_color, page, pages, description }
    }
}

/// One entry of the page list.
struct PageEntry {
    id: String,
    title: Label,
    dimmed: bool,
    icon: Option<IconId>,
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

/// What the host's pages look like under the search: the pages to list and the page to show.
struct Snapshot {
    list: Vec<PageEntry>,
    shown: Option<ShownPage>,
    searching: bool,
}

/// What the host's pages look like under the search as cards: the cards to show, in order, and how many settings the
/// search matched.
struct CardsSnapshot {
    shown: Vec<ShownPage>,
    searching: bool,
    /// The settings the search matched: rows whose text matches, and a listed page that has none counts itself.
    matches: usize,
}

/// The listed pages of `host` under `matcher`, and the part of the selected page the search keeps (the first listed
/// page when the search hides the selected one).
fn snapshot<H: PreferencesModel + ?Sized>(host: &H, matcher: &Matcher, selected: &str, spacious: bool) -> Snapshot {
    let pages = host.pages();
    let listed = search::list_pages(&pages, matcher);
    let list = listed
        .iter()
        .map(|l| {
            let page = &pages[l.index];
            PageEntry {
                id: page.id.to_owned(),
                title: Label::from(page.title.to_owned()),
                dimmed: l.dimmed,
                icon: if spacious { host.page_icon(page.id) } else { None },
            }
        })
        .collect();
    let shown = search::shown_position(&listed, &pages, selected).map(|at| shown_page(matcher, &listed[at], &pages[listed[at].index]));
    Snapshot { list, shown, searching: !matcher.is_empty() }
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
                matches += rows.max(usize::from(!page.has_content() || l.all_rows && rows == 0));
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
    scroll_list: bool,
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

/// Shows the search field, the page list and the page. `state.search` and `state.selected` change as the user types
/// and picks; the rows' edits and a press of Reset Section go to `out`.
fn show_body<H: PreferencesModel + ?Sized>(
    ui: &mut Ui,
    host: &mut H,
    snap: &Snapshot,
    state: &mut PreferencesState,
    look: &Look<'_>,
    out: &mut BodyOut,
) {
    let words = look.words;
    let list_id = ui.scope_id().with("pages");
    let mut search = |ui: &mut Ui| {
        let mut field = TextField::search(words.search_label.clone(), Bind::bound(&mut state.search))
            .keeps_on_escape()
            .placeholder(words.search_placeholder.clone())
            .drives(list_id);
        if look.scroll_list {
            // Resizing moves the field between the page and the navigation column.
            field = field.id(list_id.with("search"));
        }
        if look.spacious {
            field = field.sizing(Sizing::FillWidth);
        }
        field.show(ui);
    };
    let no_matches = |ui: &mut Ui| {
        Notice::new(Tone::Info, words.no_matches.clone()).layout(NoticeLayout::Centred).show(ui);
    };
    if !look.spacious {
        if look.layout != PreferencesLayout::ClassicFooter {
            search(ui);
        }
        if snap.shown.is_none() {
            no_matches(ui);
            return;
        }
    }
    let size = if look.spacious {
        let tokens = &Env::of(ui).tokens;
        let body = &tokens.typography.body;
        let height = tokens.size.bar.options.max(tokens.size.row.item);
        SizeHint::Height(height.max(body.line_height).max(body.size))
    } else {
        SizeHint::Auto
    };
    let source = Pages { entries: &snap.list, size };
    let selected = snap.shown.as_ref().map_or(&state.selected, |page| &page.id);
    let mut sections = SectionList::new(words.pages_label.clone(), &source, selected.clone()).id(list_id);
    if let Some(page) = &snap.shown {
        sections = sections.body_label(page.title.clone());
    }
    if look.spacious {
        // Keep the field in the same scope even when the last match disappears.
        sections = sections.spacious(search);
    } else if look.scroll_list {
        sections = sections.scroll_list();
    } else if look.layout.framed() {
        sections = sections.framed();
    }
    let picked = sections.show(
        ui,
        |key| {
            let Some(entry) = snap.list.iter().find(|entry| entry.id == *key) else {
                return ListRow::new(Label::default());
            };
            let mut row = ListRow::new(entry.title.clone());
            if let Some(icon) = &entry.icon {
                row = row.icon(icon.clone().into());
            }
            if entry.dimmed { row.ink(RowInk::Dimmed) } else { row }
        },
        |ui| match &snap.shown {
            Some(page) => show_page(ui, host, page, snap.searching, look, out),
            None => no_matches(ui),
        },
    );
    if let Some(key) = picked {
        state.selected = key;
    }
}

/// The page's title, groups, footnote and Reset Section.
fn show_page<H: PreferencesModel + ?Sized>(ui: &mut Ui, host: &mut H, page: &ShownPage, searching: bool, look: &Look<'_>, out: &mut BodyOut) {
    let Look { words, units, layout, spacious, key, .. } = *look;
    let classic = layout.framed();
    if !classic {
        Text::new(page.title.clone()).role(if spacious { TypeRole::PageTitle } else { TypeRole::Title }).show(ui);
    }
    if page.custom {
        Stack::new().show(ui, |ui, _| out.custom_changed |= host.custom_page(ui, &page.id));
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
                    let mut stack = Stack::new().id_salt(at);
                    if spacious {
                        stack = stack.gap(Gap::Item);
                    }
                    stack.show(ui, |ui, _| {
                        for row in &group.rows {
                            show_row(ui, host, row, units, (PreferencesLayout::Paged, key), &mut out.rows);
                        }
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
    // ClassicFooter's window carries the page's reset in its footer.
    if page.resettable
        && layout != PreferencesLayout::ClassicFooter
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
                    for row in &group.rows {
                        show_row(ui, host, row, units, (PreferencesLayout::Cards, key), &mut out.rows);
                    }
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
        let height = Stack::new().id_salt(("measure", at)).measure_in(ui, Proposal::Width(width), |ui, _| group(ui, at)).y;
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
