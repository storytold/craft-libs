//! `CommandPalette` (24.4): a search over the app's commands, in one modal box near the window's top, in place under a
//! search box, or docked in a panel.

use super::words::PanelWords;

use crate::buttons::{IconButton, Link};
use crate::contract::overlay::{Dismiss, FloatPlace, Outside, OverlayFit, Place, ViewportShare};
use crate::contract::{
    ActivateOn, Bind, BodyCx, CollectionEvent, LeadOnOpen, LeastWidth, Overlay, Pattern, Politeness, Props, SelectMode, Show as _,
    ShowCollection as _, ShowContainer as _, Sizing, announce, clicked,
};
use crate::display::{Kbd, Shade, Text};
use crate::layout_components::{Row, Stack};
use crate::list::{List, ListRow};
use crate::menu::search::{HelpEntry, SearchIndex, rank};
use crate::popover::{Popover, PopupList};
use crate::primitives::IconSpec;
use crate::runtime::commands::{self, CommandRef, FireSource, ResolvedCommand};
use crate::runtime::env::{Env, Label, WordTemplate};
use crate::runtime::focus::{self, FocusTarget};
use crate::runtime::keys;
use crate::runtime::memory::Remember as _;
use crate::runtime::overlay::{self, CloseReason};
use crate::runtime::words::common::CommonWords;
use crate::style::{FieldLook, Span, TypeRole};
use crate::text::TextField;
use callout::Pointed;
use craft_behavior::overlay::MinWidth;
use craft_behavior::{DisplayOrder, EditEvent, IconId, ItemSource, Mixed, Selection};
use craft_keymap::{Chord, Key};
use egui::{Id, Rect, Response, Ui};
use std::borrow::Cow;
use std::cell::RefCell;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

mod callout;
#[cfg(feature = "suite")]
pub(crate) mod stories;

/// The most commands the empty query lists when the app has run none.
const FIRST_ROWS: usize = 12;
/// The commands the empty query lists, newest first, of those remembered.
pub const RECENT: usize = 8;
/// The commands `CommandPalette::remember` keeps.
pub const RECENT_KEPT: usize = 20;
/// The most results a query lists.
pub const RESULTS: usize = 50;
/// The box's widest share of the window; its height is capped at the same share of the window's height.
const SHARE: ViewportShare = ViewportShare::new(0.6, 0.7);

/// The keys the docked face's field hands to the panel.
const ESCAPE: Chord = Chord::plain(Key::Escape);
const DOWN: Chord = Chord::plain(Key::Down);

/// The matches the results view shows before "View all".
const CARDS: usize = 3;

/// The query and selection shared by a palette and its host through an optional binding.
/// Without a binding, the palette keeps its own state.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct PaletteState {
    /// The palette's search query.
    pub query: String,
    /// The selected navigable displayed row, counted from zero without headings or dividers; disabled rows and
    /// the fallback count. `None` starts at the first row, an oversized ordinal clamps to the last, and no rows
    /// normalizes to `None`.
    pub selected: Option<usize>,
    /// Escape hid the docked face's results; the query stays. Editing the query or Down in the field shows them again.
    /// The other faces ignore it.
    pub results_hidden: bool,
    /// What the docked face shows of a query ([`CommandPalette::see_all`]). Editing the query, Escape and an empty
    /// query go back to the suggestions. The other faces ignore it.
    pub view: PaletteView,
}

/// What the docked face shows of a query.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum PaletteView {
    /// The rows under the field.
    #[default]
    Suggestions,
    /// The results view with its first matches.
    Results,
    /// The results view with every match.
    AllResults,
}

/// Where a query's "see all results" row stands. The first row is the active one, so this decides what Enter does.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum SeeAll {
    /// Before the matches: Enter opens the results view.
    First,
    /// After the matches: Enter picks the best match.
    Last,
}

/// Announcement and ranking metadata. Query and selection live only in `PaletteState`, bound by the host or kept
/// in the container for an unbound face.
#[derive(Clone, Default)]
struct Session {
    announced: Option<usize>,
    stamp: u64,
    /// The unbound list's entry identity keeps a result at the cap when ranking moves it down.
    active: Option<Line>,
    /// Counts the passes that listed no rows: the list keeps its lead per rows stamp, so a query typed again after the
    /// list was gone must not meet the lead of its last showing.
    hidden: u64,
}

/// The key of a row of the list: the suggested heading, a command by its position in the app's entries, the line that
/// sets the fallback row off from the commands, or the fallback row.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum Line {
    #[default]
    Heading,
    Entry(usize),
    Separator,
    Fallback,
    /// The row that opens the results view.
    SeeAll,
}

impl Line {
    /// The position of the row's command in the app's entries.
    fn entry(self) -> Option<usize> {
        if let Line::Entry(at) = self { Some(at) } else { None }
    }
}

/// What the dialog's footer says; the body decides it in the pass it lists, the footer reads it.
enum Status {
    /// Nothing to say: an empty query lists the recent commands.
    Quiet,
    /// The query matches no command.
    Empty,
    /// Why the active row does not run, or where its control is.
    Line(String),
    /// `shown` of the `total` matches are listed.
    Count { shown: usize, total: usize },
}

/// Where a [`CommandPalette`] shows its search.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum PaletteFace {
    /// A centred box.
    #[default]
    Dialog,
    /// A search box where it is laid out (the title bar) that opens to the field and its results in place.
    InPlace,
    /// The field over its results in the room the host gives it (a docked side panel): no layer, so the window beside
    /// it stays in use.
    Docked,
}

/// What a palette reports: its response, the command picked in this pass and how it closed.
#[derive(Debug)]
#[non_exhaustive]
pub struct PaletteOutput {
    /// The box's response.
    pub response: Response,
    /// The command the user picked in this pass. The palette has closed and fired it as `FireSource::Palette`.
    pub picked: Option<CommandRef>,
    /// How the palette closed in this pass; `None` while it stays open.
    pub closed: Option<CloseReason>,
    /// The query the fallback row handed back, when the user picked it in this pass.
    pub fallback: Option<String>,
    /// The disabled command of the active row Enter was pressed on in this pass: nothing ran and the palette stays
    /// open, its footer saying why. An app that closes the palette there and reports the reason itself reads it.
    pub refused: Option<CommandRef>,
    /// The command of the row under the pointer, disabled or not: a host that shows where a command lives reads it.
    pub hovered: Option<CommandRef>,
}

impl crate::contract::Outcome for PaletteOutput {
    type Value = crate::contract::NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// A search over the app's commands: a search field over the matching commands, in a centred modal box, in place or docked in a panel.
///
/// - Entries: [`HelpEntry`]s, found by label, English label, menu path, command id or words and ranked by [`rank`]
///   over the app's [`SearchIndex`], at most [`RESULTS`] of them; the active result keeps the last row when a better
///   one would push it past the end. A row is one line: the icon, the label, the entry's home or else its menu path
///   (dropped when the label would get too narrow) and the command's chord at the end. A command is enabled as the
///   window under the palette has it: the palette closes before the command runs, so its own modal layer blocks none.
///   A disabled command is listed and does not run.
/// - Compact rows ([`compact_rows`](Self::compact_rows)): a short list whose rows are the icon, the label and the
///   innermost menu in bold, with an action word on the active row.
/// - Faces: [`PaletteFace::Dialog`] is a centred modal box. [`PaletteFace::InPlace`] is a search box where it is laid
///   out, showing the `placeholder`; it opens to the field with the key focus in the pass that opens it and lists the
///   results in a popup under the field. The in-place field is the palette's face, so it is named by the palette's
///   `label`, closed and open; the dialog face's field, inside a box named `label`, keeps the generic search name.
///   [`PaletteFace::Docked`] fills the room it is shown in with the field and, under it, the results, and shows nothing
///   while `open` is false. It opens no layer and does not take the key focus: the window's keys stay the app's until
///   the user goes to the field. The host's panel names it, so its field keeps the generic search name as well.
/// - Width (dialog face): at least `least_width` ([`LeastWidth::Palette`] by default), so the box keeps its width as
///   the query changes its rows; at most 60% of the window's width, where a row wider than the box shortens its label.
/// - Place (dialog face): centered across the window, with its top 15% of the window's height down, so the field stays
///   put while the query changes the rows; the box grows and shrinks downward, at most 70% of the window's height.
/// - Empty query: with `suggested`, its heading and those commands; else the commands last run, newest first (the
///   `recents` binding), else the first entries.
///   The docked face lists only `suggested` there, and without it no list.
/// - Fallback: with `fallback`, a last row follows the matches of a query, or stands alone when nothing matches. Picking
///   it closes the palette and reports the query in the output's `fallback`; no command runs.
/// - Results view (docked face, with [`see_all`](Self::see_all)): a row of a query opens it and runs nothing. A back
///   button stands before the field; under it the query's title and the first matches as cards (icon, label, whole menu
///   path, chord), and "View all" lists every match. Back goes one step: to the first matches, then to the field with
///   the query kept and no list. A card is picked as a row is.
/// - Keys: the field keeps the focus; Up, Down, Page Up, Page Down move the active row (Up and Down wrap at the ends),
///   Enter picks it, Escape clears the query and, on an empty query, closes the box; a press outside closes it. The
///   number of results is announced politely.
/// - Keys (docked face): Escape in the field first hides the results and keeps the query, then clears the query, then
///   does nothing; each step is announced and the field keeps the focus. Editing the query or Down shows hidden results
///   again. Neither Escape nor a press outside closes it: its host does.
/// - Callout (dialog face): the control that shows the active row's command gets a ring and a box beside it; when the
///   control is out of view or under the palette, the footer names the entry's home instead. The footer also says why
///   a disabled active row does not run, else how many results there are. The in-place list says when nothing matches.
/// - Picking: the box closes, the command fires as `FireSource::Palette` (the app receives it as it receives a menu's)
///   and goes first in `recents`; [`CommandPalette::remember`] is the rule. The output's `picked` names it. Without a
///   binding the palette keeps `recents` for the session. The dialog face returns the focus to where it was before the
///   palette opened; the in-place face leaves it where the host puts it after the popup closes; the docked face,
///   when its search field holds the focus, gives it up at once, before the command runs, and judges the rows and fires
///   from the window without the search field's edits, so an edit command does not reach the search field and its
///   enabled state is the app's. When another component holds the focus (a click on a result keeps it there), the
///   docked face leaves it, and the rows and the command are judged from that component, with its edits, as a menu's
///   are. Its query stays for the next opening, bound or not.
#[derive(Pattern, Props)]
pub struct CommandPalette<'a> {
    label: Label,
    entries: &'a [HelpEntry],
    index: &'a SearchIndex,
    open: Bind<'a, bool>,
    /// The query and selection shared with the host: the bound state is the palette's query and selection authority,
    /// read and written each pass. Without this binding, the palette keeps its own state.
    #[prop]
    state: Option<Bind<'a, PaletteState>>,
    /// The pick counts that rank the results, 0 for a command never picked.
    #[prop]
    uses: Option<&'a dyn Fn(&CommandRef) -> u32>,
    /// The commands last run, newest first.
    #[prop]
    recents: Bind<'a, Vec<CommandRef>>,
    /// Where the search shows: a centred box, in place or docked.
    #[prop]
    face: PaletteFace,
    /// The in-place face's field look: [`FieldLook::Quiet`] is a bar's own field, with the window background
    /// (`surface.background`) and a light edge at rest, the field fill under the pointer and while open. The field is
    /// still named, and shows its search glyph and hint.
    #[prop]
    look: FieldLook,
    /// The hint the in-place search box shows while it is closed.
    #[prop(into)]
    placeholder: Option<Label>,
    /// The rows listed on an empty query, under a heading.
    #[prop(into)]
    suggested: Option<(Label, Vec<CommandRef>)>,
    /// The row that hands the query back; its text is the template filled with the query as `{text}`.
    #[prop]
    fallback: Option<WordTemplate>,
    /// The least width of the dialog face's content, from a size role; the box stays within its share of the window.
    #[prop]
    least_width: LeastWidth,
    /// The least width of the in-place face's result list, in points. The list is as wide as the search field, or this
    /// when the field is narrower, so a narrow field keeps each row's path and shortcut. Unset, the list is the
    /// field's width.
    #[prop(quantity = "least width of the in-place result list, in points")]
    popup_min_width: Option<f32>,
    /// Compact rows, at most this many for a query (at least one): the icon, the label and, in bold after it, the
    /// entry's home or else the innermost menu of its path, without the chord. The active row ends in the entry's
    /// action word ([`HelpEntry::with_action`]); the pointer over a row does not make it the active one.
    /// Unset, the rows show the whole path and the chord.
    #[prop]
    compact_rows: Option<usize>,
    /// The docked face's row that opens the results view, and where it stands. Unset, there is neither.
    #[prop]
    see_all: Option<SeeAll>,
}

impl<'a> CommandPalette<'a> {
    /// A palette named `label` over `entries`, ranked through `index` (which the app builds when its entries change),
    /// open while `open` is true.
    pub fn new(label: impl Into<Label>, entries: &'a [HelpEntry], index: &'a SearchIndex, open: Bind<'a, bool>) -> Self {
        CommandPalette {
            label: label.into(),
            entries,
            index,
            open,
            state: None,
            uses: None,
            recents: Bind::kept(),
            face: PaletteFace::default(),
            look: FieldLook::Normal,
            placeholder: None,
            suggested: None,
            fallback: None,
            least_width: LeastWidth::Palette,
            popup_min_width: None,
            compact_rows: None,
            see_all: None,
        }
    }

    /// Puts `command` first in `recents`, once, keeping the newest `RECENT_KEPT`.
    pub fn remember(recents: &mut Vec<CommandRef>, command: CommandRef) {
        recents.retain(|held| *held != command);
        recents.insert(0, command);
        recents.truncate(RECENT_KEPT);
    }

    /// Shows the palette while it is open.
    pub fn show(self, ui: &mut Ui) -> PaletteOutput {
        match self.face {
            PaletteFace::Dialog => self.show_dialog(ui),
            PaletteFace::InPlace => self.show_in_place(ui),
            PaletteFace::Docked => self.show_docked(ui),
        }
    }

    fn show_dialog(self, ui: &mut Ui) -> PaletteOutput {
        let CommandPalette {
            label, entries, index, open, state, uses, mut recents, placeholder, suggested, fallback, least_width, compact_rows, ..
        } = self;
        let bound = RefCell::new(state);
        let shared = RefCell::new(None::<PaletteState>);
        let initial = RefCell::new(None::<PaletteState>);
        let ctx = ui.ctx().clone();
        let env = Env::of(ui);
        let words = env.words::<PanelWords>();
        let list_id = ui.scope_id().with("palette-rows");
        let never_used = |_: &CommandRef| 0;
        let uses: &dyn Fn(&CommandRef) -> u32 = uses.unwrap_or(&never_used);
        let hint: Label = placeholder.unwrap_or_else(|| words.palette_placeholder.clone());
        let mut chosen = Chosen::default();
        // The box's width is its least width, or its widest row when that is wider, within the share of the window: the
        // rows a query lists come and go, and a box as wide as them would jump while the user types.
        let shown = Popover::new(label.clone(), open)
            .collection_body()
            .least_width(least_width)
            .overlay(|_| {
                // The box's top stays where a box of its whole capped height would sit centered, so the field holds
                // still while the rows under it come and go.
                let mut overlay = Overlay::modal()
                    .dismiss(Dismiss::new().outside(Outside::Close))
                    .place(Place::Float(FloatPlace::top_centered((1.0 - SHARE.y) / 2.0)));
                overlay.fit = OverlayFit::ContentCapped(SHARE);
                overlay
            })
            .show(ui, |ui, cx| {
                let recent = recent_of(&mut recents, cx);
                let palette_rect = cx.rect;
                let opening = overlay::opening(&ctx, cx.resolved.id);
                // The body decides the footer in the pass it lists; the footer region runs after it.
                let status = RefCell::new(Status::Quiet);
                // The field is the stack's header and the status its footer, so the list takes the room left in
                // the capped box and scrolls inside it. The three regions share the stack's memory, which is kept by
                // its id across a close, so each opening starts a fresh session in the header, the first region. The
                // stack, the field and the list span the box's width, which its least width can make wider than its
                // widest row: a content-sized stack left them at that row's width, in the box's start half, and the
                // stack's regions lie in the stack's own width, so it asks for the least width the box asks for.
                Stack::new()
                    .fill_width()
                    .least_width(least_width)
                    .header(|ui, stack| {
                        let mut incoming = bound
                            .borrow_mut()
                            .as_mut()
                            .map(|bind| bind.reborrow().read(stack).and_then(|value| value.same().cloned()).unwrap_or_default())
                            .unwrap_or_else(|| stack.memory::<PaletteState>().clone());
                        *initial.borrow_mut() = Some(incoming.clone());
                        if opening && bound.borrow().is_none() {
                            *stack.memory::<Session>() = Session::default();
                            incoming = PaletteState::default();
                        }
                        let before = incoming.query.clone();
                        TextField::search(words.palette_search.clone(), Bind::bound(&mut incoming.query))
                            .placeholder(hint.clone())
                            .drives(list_id)
                            .sizing(Sizing::FillWidth)
                            .show(ui);
                        if incoming.query != before {
                            incoming.selected = None;
                        }
                        *shared.borrow_mut() = Some(incoming);
                    })
                    .footer(|ui, stack| {
                        let format = stack.env.format();
                        let text = match &*status.borrow() {
                            Status::Quiet => return,
                            Status::Empty => words.palette_empty.clone(),
                            Status::Line(line) => Label::from(line.clone()),
                            Status::Count { shown, total } if shown < total => Label::from(
                                words.palette_count.fill(&[("shown", &format.integer(*shown as u64)), ("n", &format.integer(*total as u64))]),
                            ),
                            Status::Count { total, .. } => {
                                let n = *total as u64;
                                Label::from(words.palette_results.text(n, &format.integer(n)))
                            }
                        };
                        Text::new(text).role(TypeRole::Caption).shade(Shade::Muted).show(ui);
                    })
                    .show(ui, |ui, stack| {
                        let state = stack.memory::<Session>();
                        let input = RowsInput {
                            ctx: &ctx,
                            entries,
                            index,
                            uses,
                            words: &words,
                            list_id,
                            suggested: suggested.as_ref(),
                            fallback: fallback.as_ref(),
                            recent: &recent,
                            fill: true,
                            docked: false,
                            callout: Some(palette_rect),
                            compact: compact_rows,
                            see_all: None,
                        };
                        let before = initial.borrow().clone();
                        let mut value = shared.borrow().clone().unwrap_or_default();
                        let (picks, said) = show_rows(ui, &input, state, &cx.env, &mut value, bound.borrow().is_some());
                        chosen = picks;
                        *status.borrow_mut() = said;
                        if let Some(bind) = bound.borrow_mut().as_mut() {
                            if let Some(before) = before {
                                write_state(bind, stack, &label, before, value);
                            }
                        } else {
                            *stack.memory::<PaletteState>() = value;
                        }
                    });
                conclude(cx, &ctx, &chosen, &label, recent, &mut recents);
            });
        let closed = shown.output.closed;
        PaletteOutput {
            response: shown.output.response,
            picked: chosen.picked,
            closed,
            fallback: chosen.fallback,
            refused: chosen.refused,
            hovered: chosen.hovered,
        }
    }

    fn show_in_place(self, ui: &mut Ui) -> PaletteOutput {
        let CommandPalette {
            label,
            entries,
            index,
            mut open,
            state: mut bound,
            uses,
            mut recents,
            look,
            placeholder,
            suggested,
            fallback,
            popup_min_width,
            compact_rows,
            ..
        } = self;
        let ctx = ui.ctx().clone();
        let env = Env::of(ui);
        let words = env.words::<PanelWords>();
        let scope = ui.scope_id();
        let list_id = scope.with("palette-rows");
        let field_id = scope.with("palette-field");
        let never_used = |_: &CommandRef| 0;
        let uses: &dyn Fn(&CommandRef) -> u32 = uses.unwrap_or(&never_used);
        let face_hint: Label = placeholder.unwrap_or_else(|| words.palette_placeholder.clone());
        let mut chosen = Chosen::default();
        let mut closed = None;
        let shown = Row::new().show(ui, |ui, cx| {
            let is_open = open.reborrow().read(cx).and_then(|held| held.same().cloned()).unwrap_or(false);
            let was_open = std::mem::replace(&mut cx.memory::<WasOpen>().0, is_open);
            let opening = is_open && !was_open;
            if !is_open {
                let field =
                    TextField::search(label.clone(), Bind::given(String::new())).look(look).placeholder(face_hint.clone()).id(field_id).show(ui);
                // The text inside the field takes focus on press and handles its own click. The surrounding
                // field (including its search icon) reports a click on the component instead.
                let text_pressed = !ui.is_sizing_pass()
                    && field.response.enabled()
                    && focus::is_focused(&ctx, field_id)
                    && crate::runtime::pointer::hovers(&ctx, field_id)
                    && crate::runtime::pointer::press_state(&ctx).press.is_some_and(|p| p.button == craft_behavior::PointerButton::Primary);
                if clicked(&field.response) || text_pressed {
                    let name: Arc<str> = Arc::from(label.as_str());
                    let _ = open.reborrow().write(cx, &EditEvent::set(Mixed::Same(false), true, name, None));
                    // Show the editable field in a fresh pass. Both faces have the same component id.
                    crate::runtime::frame::discard_pass(&ctx, "the command search field opened");
                }
                return;
            }
            // The container's memory is kept by its id across a close, so each opening starts a fresh session: an
            // empty query and no active row.
            Row::new().show(ui, |ui, inner| {
                let mut shared = bound
                    .as_mut()
                    .map(|bind| bind.reborrow().read(inner).and_then(|value| value.same().cloned()).unwrap_or_default())
                    .unwrap_or_else(|| inner.memory::<PaletteState>().clone());
                let before = shared.clone();
                if opening {
                    if bound.is_none() {
                        *inner.memory::<Session>() = Session::default();
                        shared = PaletteState::default();
                    }
                    focus::request(&ctx, FocusTarget::Id(field_id));
                }
                let session = inner.memory::<Session>();
                let query_before = shared.query.clone();
                let field = TextField::search(label.clone(), Bind::bound(&mut shared.query))
                    .look(look)
                    .placeholder(face_hint.clone())
                    .id(field_id)
                    .show(ui)
                    .response;
                if shared.query != query_before {
                    shared.selected = None;
                }
                let mut list = PopupList::new(label.clone(), open.reborrowed()).opened_by(&field).list(list_id);
                if let Some(least) = popup_min_width {
                    let width = field.rect.width().max(least);
                    list = list.overlay(|overlay| overlay.min_width(MinWidth::Points(width)));
                }
                let popup = list.show(ui, |ui, popup| {
                    let recent = recent_of(&mut recents, popup);
                    let input = RowsInput {
                        ctx: &ctx,
                        entries,
                        index,
                        uses,
                        words: &words,
                        list_id,
                        suggested: suggested.as_ref(),
                        fallback: fallback.as_ref(),
                        recent: &recent,
                        fill: false,
                        docked: false,
                        callout: None,
                        compact: compact_rows,
                        see_all: None,
                    };
                    chosen = show_rows(ui, &input, session, &popup.env, &mut shared, bound.is_some()).0;
                    conclude(popup, &ctx, &chosen, &label, recent, &mut recents);
                });
                closed = popup.output.closed;
                if let Some(bind) = bound.as_mut() {
                    write_state(bind, inner, &label, before, shared);
                } else {
                    *inner.memory::<PaletteState>() = shared;
                }
            });
        });
        PaletteOutput {
            response: shown.output,
            picked: chosen.picked,
            closed,
            fallback: chosen.fallback,
            refused: chosen.refused,
            hovered: chosen.hovered,
        }
    }

    fn show_docked(self, ui: &mut Ui) -> PaletteOutput {
        let CommandPalette {
            label,
            entries,
            index,
            mut open,
            state: mut bound,
            uses,
            mut recents,
            look,
            placeholder,
            suggested,
            fallback,
            compact_rows,
            see_all,
            ..
        } = self;
        let ctx = ui.ctx().clone();
        let words = Env::of(ui).words::<PanelWords>();
        let list_id = ui.scope_id().with("palette-rows");
        let field_id = ui.scope_id().with("palette-field");
        let back_id = ui.scope_id().with("palette-back");
        let never_used = |_: &CommandRef| 0;
        let uses: &dyn Fn(&CommandRef) -> u32 = uses.unwrap_or(&never_used);
        let hint: Label = placeholder.unwrap_or_else(|| words.palette_placeholder.clone());
        let name: Arc<str> = Arc::from(label.as_str());
        let mut chosen = Chosen::default();
        let mut closed = None;
        let response = Stack::new().fill().show(ui, |ui, cx| {
            if !open.reborrow().read(cx).and_then(|held| held.same().copied()).unwrap_or(false) {
                return;
            }
            let mut shared = match bound.as_mut() {
                Some(bind) => bind.reborrow().read(cx).and_then(|value| value.same().cloned()).unwrap_or_default(),
                None => cx.memory::<PaletteState>().clone(),
            };
            let before = shared.clone();
            let blank = |state: &PaletteState| state.query.trim().is_empty();
            shared.results_hidden &= !blank(&shared);
            if see_all.is_none() || blank(&shared) || shared.results_hidden {
                shared.view = PaletteView::Suggestions;
            }
            // The field clears its text on Escape and hands Escape on an empty text to the host. The panel takes the
            // Escape that hides the results before the first, and the one that would leave the field after the last.
            while let Some(chord) = keys::take_first_claimed(&ctx, field_id, &[ESCAPE, DOWN]) {
                if chord == DOWN {
                    shared.results_hidden = false;
                } else if !blank(&shared) && !shared.results_hidden {
                    shared.results_hidden = true;
                    shared.view = PaletteView::Suggestions;
                    announce(&ctx, words.palette_hidden.as_str(), Politeness::Polite);
                }
            }
            let hidden = shared.results_hidden;
            let field = TextField::search(words.palette_search.clone(), Bind::bound(&mut shared.query))
                .look(look)
                .placeholder(hint.clone())
                .id(field_id)
                .sizing(Sizing::FillWidth);
            let in_results = shared.view != PaletteView::Suggestions;
            // While the results are hidden the field drives no list, so Enter runs no row the user does not see.
            let field = if hidden || in_results { field } else { field.drives(list_id) };
            if in_results {
                let mut back = false;
                let mut field = Some(field);
                Row::new().fill_width().show(ui, |ui, _| {
                    let name = words.palette_back.clone();
                    let button = IconButton::new(IconId::new("chevron_left")).label(name.clone()).tooltip(name).id(back_id);
                    back = clicked(&button.show(ui));
                    if let Some(field) = field.take() {
                        field.show(ui);
                    }
                });
                if back && shared.view == PaletteView::AllResults {
                    shared.view = PaletteView::Results;
                } else if back {
                    shared.view = PaletteView::Suggestions;
                    shared.results_hidden = true;
                    // The button goes with the view.
                    focus::request(&ctx, FocusTarget::Id(field_id));
                }
            } else {
                field.show(ui);
            }
            // Only the search field's own focus is the palette's to give up: a click on a result keeps the focus where
            // it was, in another editor perhaps, which the pick must leave alone.
            let in_field = focus::is_focused(&ctx, field_id);
            if shared.query != before.query {
                shared.selected = None;
                shared.results_hidden = false;
                shared.view = PaletteView::Suggestions;
                if hidden && shared.query.is_empty() {
                    announce(&ctx, words.palette_cleared.as_str(), Politeness::Polite);
                }
            }
            if shared.results_hidden {
                keys::claim(&ctx, field_id, DOWN);
            } else if !blank(&shared) || shared.query.is_empty() {
                keys::claim(&ctx, field_id, ESCAPE);
            }
            if blank(&shared) || shared.results_hidden {
                // The next results are announced, also when there are as many as the last ones.
                cx.memory::<Session>().announced = None;
            }
            // An empty query lists only suggestions that name an entry: none such lists nothing, not the usual fallback list.
            let suggests =
                suggested.as_ref().is_some_and(|(_, commands)| commands.iter().any(|command| entries.iter().any(|entry| entry.command() == command)));
            if !shared.results_hidden && (!blank(&shared) || suggests) {
                let recent = recent_of(&mut recents, cx);
                let input = RowsInput {
                    ctx: &ctx,
                    entries,
                    index,
                    uses,
                    words: &words,
                    list_id,
                    suggested: suggested.as_ref(),
                    fallback: fallback.as_ref(),
                    recent: &recent,
                    fill: true,
                    docked: in_field,
                    callout: None,
                    compact: compact_rows,
                    see_all,
                };
                let mut session = cx.memory::<Session>().clone();
                chosen = if shared.view == PaletteView::Suggestions {
                    show_rows(ui, &input, &mut session, &cx.env, &mut shared, bound.is_some()).0
                } else {
                    show_results(ui, &input, &mut session, &cx.env, &mut shared, back_id)
                };
                if chosen.see_all {
                    shared.view = PaletteView::Results;
                    session.announced = None;
                    crate::runtime::frame::discard_pass(&ctx, "the command search opened its results view");
                }
                *cx.memory::<Session>() = session;
                if chosen.picked.is_some() || chosen.fallback.is_some() {
                    let _ = open.reborrow().write(cx, &EditEvent::set(Mixed::Same(true), false, Arc::clone(&name), None));
                    closed = Some(CloseReason::Requested);
                }
                if chosen.picked.is_some() {
                    // The field holds the focus: an edit command must reach the window, not the search text, so the
                    // focus goes at once and the command fires from the window without the field's edits. With the
                    // focus elsewhere it stays there and the command fires from that component, as a menu's does.
                    if in_field {
                        focus::release_keyboard_now(&ctx);
                    }
                    run_pick(cx, &ctx, &chosen, &label, recent, &mut recents, in_field);
                }
            } else if blank(&shared) {
                // No rows are shown, so the last query's active result and stamp must not outlive it.
                let session = cx.memory::<Session>();
                *session = Session { hidden: session.hidden.wrapping_add(1), ..Session::default() };
                // No row is left to take the bound ordinal: a later list starts at its first row.
                shared.selected = None;
            }
            match bound.as_mut() {
                Some(bind) => write_state(bind, cx, &label, before, shared),
                None => *cx.memory::<PaletteState>() = shared,
            }
        });
        PaletteOutput {
            response: response.output,
            picked: chosen.picked,
            closed,
            fallback: chosen.fallback,
            refused: chosen.refused,
            hovered: chosen.hovered,
        }
    }
}

/// Whether the in-place face was open in the pass before, so the pass that opens it is known.
#[derive(Clone, Default)]
struct WasOpen(bool);

/// What a pass of the list chose.
#[derive(Default)]
struct Chosen {
    picked: Option<CommandRef>,
    fallback: Option<String>,
    refused: Option<CommandRef>,
    /// The "see all results" row.
    see_all: bool,
    /// The command of the row under the pointer.
    hovered: Option<CommandRef>,
}

/// What the list body reads, the same for every face.
struct RowsInput<'a> {
    ctx: &'a egui::Context,
    entries: &'a [HelpEntry],
    index: &'a SearchIndex,
    uses: &'a dyn Fn(&CommandRef) -> u32,
    words: &'a PanelWords,
    list_id: Id,
    suggested: Option<&'a (Label, Vec<CommandRef>)>,
    fallback: Option<&'a WordTemplate>,
    recent: &'a [CommandRef],
    /// The list fills the room its box leaves (the capped dialog) instead of the width alone (a popup that sizes to it).
    fill: bool,
    /// The docked face with its search field holding the focus: no modal layer, so the rows are judged from the window
    /// without the search field's edits. With the focus elsewhere the rows are judged as any component's.
    docked: bool,
    /// The dialog's box: the active row's control gets a callout clear of it, and the footer says what the list does
    /// not. `None` in place, where the list itself says when nothing matches.
    callout: Option<Rect>,
    /// The compact rows and the most of them a query lists (`CommandPalette::compact_rows`).
    compact: Option<usize>,
    /// Where the row that opens the results view stands; `None` for a face without that view.
    see_all: Option<SeeAll>,
}

impl RowsInput<'_> {
    /// The most commands a query lists.
    fn most(&self) -> usize {
        self.compact.map_or(RESULTS, |most| most.max(1))
    }
}

/// The commands last run, read through the `recents` binding.
fn recent_of(recents: &mut Bind<'_, Vec<CommandRef>>, cx: &mut BodyCx<'_>) -> Vec<CommandRef> {
    recents.reborrow().read(cx).and_then(|held| held.same().cloned()).unwrap_or_default()
}

fn write_state(bind: &mut Bind<'_, PaletteState>, cx: &mut BodyCx<'_>, label: &Label, before: PaletteState, after: PaletteState) {
    if before != after {
        let _ = bind.reborrow().write(cx, &EditEvent::set(Mixed::Same(before), after, Arc::from(label.as_str()), None));
    }
}

/// Shows `value`'s query and applies only this pass's field/list input. A second layout pass reads the value already
/// written by the first without turning its selected row into another navigation event.
fn show_rows(
    ui: &mut Ui,
    input: &RowsInput<'_>,
    state: &mut Session,
    env: &crate::runtime::env::EnvView<'_>,
    value: &mut PaletteState,
    bound: bool,
) -> (Chosen, Status) {
    let query = value.query.as_str();
    let found = query.trim().to_owned();
    let stamp = stamp_of(query);
    // A new query lists from the top; under the same one the active result keeps its row.
    let active_before = match state.active.filter(|_| !bound) {
        Some(Line::Entry(at)) if state.stamp == stamp => Some(at),
        _ => None,
    };
    let fresh = state.stamp != stamp;
    state.stamp = stamp;
    let suggested = input.suggested.map(|(_, commands)| commands.as_slice());
    let listed = layout(input, query, suggested, active_before);
    // A new query's active row is its first match, enabled or not: Enter on a disabled one runs nothing, and the footer
    // says why, rather than Enter running the next match.
    if fresh && !bound {
        value.selected = None;
    }
    // For [Heading, Entry(A), Entry(B), Separator, Fallback], host indices 0, 1, 2
    // name A, B, Fallback. Disabled commands stay navigable so their refusal can be explained.
    let mut selection = Selection::default();
    selection.lead = if !bound && !fresh {
        state.active.filter(|key| listed.keys.contains(key)).or_else(|| listed.lead(value.selected))
    } else {
        listed.lead(value.selected)
    };
    let heading = input.suggested.map(|(label, _)| env.resolve(label).as_str().to_owned()).unwrap_or_default();
    let fallback_text = input.fallback.map(|template| template.fill(&[("text", found.as_str())])).unwrap_or_default();
    let rows = row_data(input, &listed.keys, &heading, &fallback_text, &found, env);
    let source = Listed { keys: &listed.keys, rows: &rows };
    let mut lead = selection.lead;
    let mut list = List::options(input.words.palette_list.clone())
        .id(input.list_id)
        .arrows_wrap(true)
        .selection(Bind::bound(&mut selection))
        .rows_stamp(stamp.wrapping_add(state.hidden))
        .sizing(if input.fill { Sizing::Fill } else { Sizing::FillWidth });
    if input.compact.is_some() {
        // The pointer tints the row under it and leaves the active row, whose action word names what Enter does.
        list = list.hover_lead(crate::contract::HoverLead::Off);
    }
    if bound {
        // PLAN: assumed List::keyboard_lead(Bind<'_, Option<Line>>) -> Self (panels-w12)
        list = list.keyboard_lead(Bind::bound(&mut lead));
    }
    if input.callout.is_none() {
        list = list.empty(input.words.palette_empty.clone());
    }
    let out = list.show_items(ui, &source, &mut |key, item| rows[position(&listed.keys, *key)].row(item.row.lead, item.row.hovered));
    if bound {
        selection.lead = lead;
    }
    let command = |at: usize| input.entries.get(at).map(|entry| entry.command().clone());
    let mut chosen = Chosen { hovered: out.hovered.and_then(Line::entry).and_then(command), ..Chosen::default() };
    for event in out.events {
        match event {
            CollectionEvent::LeadMoved { key, .. } => selection.lead = Some(key),
            CollectionEvent::Activate(Line::Entry(at)) => chosen.picked = command(at),
            CollectionEvent::Activate(Line::SeeAll) => chosen.see_all = true,
            CollectionEvent::Activate(Line::Fallback) => chosen.fallback = Some(found.clone()),
            CollectionEvent::Refused(Line::Entry(at)) => chosen.refused = command(at),
            _ => {}
        }
    }
    let status = status_of(ui, input, &listed, &rows, selection.lead, found.is_empty(), env);
    let results = listed.results();
    if state.announced != Some(results) && !found.is_empty() {
        let n = results as u64;
        announce(input.ctx, input.words.palette_results.text(n, &env.format().integer(n)), Politeness::Polite);
    }
    state.announced = Some(results);
    value.selected = selection.lead.and_then(|lead| listed.navigable().position(|key| key == lead));
    state.active = (!bound).then_some(selection.lead).flatten();
    (chosen, status)
}

/// The docked face's results view under its field: the query's title, then the first matches or all of them as cards.
fn show_results(
    ui: &mut Ui,
    input: &RowsInput<'_>,
    state: &mut Session,
    env: &crate::runtime::env::EnvView<'_>,
    value: &mut PaletteState,
    back_id: Id,
) -> Chosen {
    let words = input.words;
    let found = value.query.trim();
    let all = value.view == PaletteView::AllResults;
    let mut matched = matches(input, &value.query);
    let total = matched.len();
    let count = env.format().integer(total as u64);
    let title = if all { &words.palette_all_title } else { &words.palette_results_title };
    Text::new(title.fill(&[("text", found)])).role(TypeRole::Title).show(ui);
    if state.announced != Some(total) {
        announce(input.ctx, words.palette_results.text(total as u64, &count), Politeness::Polite);
        state.announced = Some(total);
    }
    let mut chosen = Chosen::default();
    if total == 0 {
        Text::new(words.palette_empty.clone()).shade(Shade::Muted).show(ui);
        return chosen;
    }
    if !all {
        Row::new().fill_width().show(ui, |ui, _| {
            Text::new(words.palette_section.clone()).role(TypeRole::Caption).shade(Shade::Muted).show(ui);
            if total > CARDS && clicked(&Link::new(words.palette_view_all.fill(&[("n", &count)])).show(ui)) {
                value.view = PaletteView::AllResults;
                // The link goes with the view; the back button stays.
                focus::request(input.ctx, FocusTarget::Id(back_id));
            }
        });
        matched.truncate(CARDS);
    }
    let keys: Vec<Line> = matched.into_iter().map(Line::Entry).collect();
    let rows = row_data(&RowsInput { compact: None, ..*input }, &keys, "", "", "", env);
    let source = Listed { keys: &keys, rows: &rows };
    let out = List::new(words.palette_section.clone())
        .id(input.list_id.with(("results", all)))
        .select(SelectMode::Single)
        .activate(ActivateOn::Click)
        .lead_on_open(LeadOnOpen::First)
        .rows_stamp(stamp_of(&value.query))
        .sizing(Sizing::Fill)
        .show_items(ui, &source, &mut |key, _| rows[position(&keys, *key)].card());
    let command = |at: usize| input.entries.get(at).map(|entry| entry.command().clone());
    chosen.hovered = out.hovered.and_then(Line::entry).and_then(command);
    for event in out.events {
        match event {
            CollectionEvent::Activate(Line::Entry(at)) => chosen.picked = command(at),
            CollectionEvent::Refused(Line::Entry(at)) => chosen.refused = command(at),
            _ => {}
        }
    }
    chosen
}

/// What the dialog's footer says about the active row, else the first listed command: why a disabled one does not run,
/// where its control is when the callout can mark none, else the count of results. Marks the control it can. In place
/// there is no footer and no callout.
fn status_of(
    ui: &mut Ui,
    input: &RowsInput<'_>,
    listed: &Listing,
    rows: &[RowData],
    lead: Option<Line>,
    query_empty: bool,
    env: &crate::runtime::env::EnvView<'_>,
) -> Status {
    let Some(palette) = input.callout else { return Status::Quiet };
    let results = listed.results();
    let active = lead.filter(|key| listed.keys.contains(key)).or_else(|| listed.keys.iter().copied().find(|key| matches!(key, Line::Entry(_))));
    let Some(Line::Entry(at)) = active else {
        return if query_empty {
            Status::Quiet
        } else if results == 0 {
            Status::Empty
        } else {
            Status::Count { shown: results, total: listed.total }
        };
    };
    let entry = &input.entries[at];
    let row = &rows[position(&listed.keys, Line::Entry(at))];
    let pointed = callout::show(ui, entry.command(), palette);
    let home = entry.home().map(|home| env.resolve(home).as_str().to_owned()).filter(|home| !home.is_empty());
    match (row.hint.as_ref().filter(|_| !row.enabled), home) {
        (Some(hint), _) => Status::Line(hint.to_string()),
        (None, Some(home)) if pointed == Pointed::Nowhere => Status::Line(home),
        _ if query_empty => Status::Quiet,
        _ => Status::Count { shown: results, total: listed.total },
    }
}

/// Closes the palette for a pick or the fallback, fires the picked command and puts it first in `recents`.
fn conclude(
    cx: &mut BodyCx<'_>,
    ctx: &egui::Context,
    chosen: &Chosen,
    label: &Label,
    recent: Vec<CommandRef>,
    recents: &mut Bind<'_, Vec<CommandRef>>,
) {
    if chosen.fallback.is_some() || chosen.picked.is_some() {
        cx.request_close();
    }
    run_pick(cx, ctx, chosen, label, recent, recents, false);
}

/// Fires the picked command, if there is one, and puts it first in `recents`. `docked`: the docked face's search field
/// had the focus and has given it up, so the command fires from the window as the docked rows show it.
fn run_pick(
    cx: &mut BodyCx<'_>,
    ctx: &egui::Context,
    chosen: &Chosen,
    label: &Label,
    recent: Vec<CommandRef>,
    recents: &mut Bind<'_, Vec<CommandRef>>,
    docked: bool,
) {
    let Some(command) = &chosen.picked else { return };
    if docked {
        commands::fire_windowed(ctx, command.clone(), FireSource::Palette);
    } else {
        commands::fire_beneath(ctx, command.clone(), FireSource::Palette);
    }
    let before = recent.clone();
    let mut after = recent;
    CommandPalette::remember(&mut after, command.clone());
    let name: Arc<str> = Arc::from(label.as_str());
    let _ = recents.reborrow().write(cx, &EditEvent::set(Mixed::Same(before), after, name, None));
}

/// The rows the list shows, in display order, and how many commands matched in all.
struct Listing {
    keys: Vec<Line>,
    total: usize,
}

impl Listing {
    fn navigable(&self) -> impl Iterator<Item = Line> + '_ {
        self.keys.iter().copied().filter(|key| matches!(key, Line::Entry(_) | Line::Fallback | Line::SeeAll))
    }

    /// Host ordinals count only navigable rows; a missing ordinal starts at the first and an oversized one ends at
    /// the last. An empty list has no lead.
    fn lead(&self, selected: Option<usize>) -> Option<Line> {
        self.navigable().nth(selected.unwrap_or(0).min(self.navigable().count().saturating_sub(1)))
    }
    /// The commands listed: every row but the heading and the fallback.
    fn results(&self) -> usize {
        self.keys.iter().filter(|key| matches!(key, Line::Entry(_))).count()
    }
}

/// The entries `query` matches, by position in `entries`, best first; a command appears once.
fn matches(input: &RowsInput<'_>, query: &str) -> Vec<usize> {
    let entries = input.entries;
    once(entries, rank(input.index, query, &last_run(input), &|at: usize| (input.uses)(entries[at].command())))
}

/// The newest `RECENT` commands last run that have an entry, by position in `entries`.
fn last_run(input: &RowsInput<'_>) -> Vec<usize> {
    input.recent.iter().filter_map(|command| input.entries.iter().position(|entry| entry.command() == command)).take(RECENT).collect()
}

/// `candidates` with the first entry of each command.
fn once(entries: &[HelpEntry], candidates: Vec<usize>) -> Vec<usize> {
    let mut seen: Vec<&CommandRef> = Vec::new();
    candidates
        .into_iter()
        .filter(|at| {
            let command = entries[*at].command();
            let fresh = !seen.contains(&command);
            seen.push(command);
            fresh
        })
        .collect()
}

/// The entries the list shows, by position in `entries`, and how many matched in all: the matches for a query, best
/// first and at most `RowsInput::most`, else the newest `RECENT` commands last run that have an entry, else the first
/// entries. A command appears once. `active` is the entry the user is on: when better matches would push it past the cap it
/// takes the last row, so the list does not move under it.
fn listing(input: &RowsInput<'_>, query: &str, active: Option<usize>) -> (Vec<usize>, usize) {
    let entries = input.entries;
    let empty = query.trim().is_empty();
    let mut keys = if empty {
        let last = last_run(input);
        once(entries, if last.is_empty() { (0..entries.len()).collect() } else { last })
    } else {
        matches(input, query)
    };
    if empty {
        keys.truncate(RECENT.max(FIRST_ROWS));
        let total = keys.len();
        return (keys, total);
    }
    let total = keys.len();
    let held = active.filter(|key| keys.iter().position(|at| at == key).is_some_and(|at| at >= input.most()));
    keys.truncate(if held.is_some() { input.most() - 1 } else { input.most() });
    keys.extend(held);
    (keys, total)
}

/// The rows of the list in display order. An empty query with `suggested` lists the heading and the suggested commands
/// that are entries, and nothing else; a query lists its matches and, with a fallback, the fallback row last.
fn layout(input: &RowsInput<'_>, query: &str, suggested: Option<&[CommandRef]>, active: Option<usize>) -> Listing {
    let entries = input.entries;
    if query.trim().is_empty() {
        let mut at: Vec<usize> = Vec::new();
        for command in suggested.unwrap_or_default() {
            if let Some(found) = entries.iter().position(|entry| entry.command() == command)
                && !at.contains(&found)
            {
                at.push(found);
            }
        }
        // Suggestions that name no entry leave the empty query its usual list rather than "no results".
        if at.is_empty() {
            let (keys, total) = listing(input, query, active);
            return Listing { keys: keys.into_iter().map(Line::Entry).collect(), total };
        }
        let total = at.len();
        return Listing { keys: std::iter::once(Line::Heading).chain(at.into_iter().map(Line::Entry)).collect(), total };
    }
    let (keys, total) = listing(input, query, active);
    let mut keys: Vec<Line> = keys.into_iter().map(Line::Entry).collect();
    match input.see_all {
        Some(SeeAll::First) => keys.insert(0, Line::SeeAll),
        Some(SeeAll::Last) => keys.push(Line::SeeAll),
        None => {}
    }
    if input.fallback.is_some() {
        if !keys.is_empty() {
            keys.push(Line::Separator);
        }
        keys.push(Line::Fallback);
    }
    Listing { keys, total }
}

/// The position of the row `key` in the listing.
fn position(listed: &[Line], key: Line) -> usize {
    listed.iter().position(|at| *at == key).unwrap_or(0)
}

fn stamp_of(query: &str) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    query.trim().hash(&mut hasher);
    hasher.finish()
}

/// What one listed row shows.
struct RowData {
    label: String,
    /// The entry's home, else its menu path; a compact row's innermost menu.
    path: Option<String>,
    chord: Option<String>,
    /// The chord as a screen reader reads it.
    spoken: Option<String>,
    enabled: bool,
    icon: Option<IconSpec<'static>>,
    /// Why the command does not run now, when the app says.
    hint: Option<Arc<str>>,
    /// The row heads the rows after it.
    heading: bool,
    /// The row is the line between the commands and the fallback row.
    separator: bool,
    /// The path stands in bold after the label (`CommandPalette::compact_rows`).
    compact: bool,
    /// What running the row does, shown at the end of a compact row while it is the active one and can run.
    action: Option<String>,
    /// The label in parts, for the "see all results" row: the query as typed and the words around it in bold.
    spans: Vec<Span<'static>>,
}

impl RowData {
    /// A row of `label` alone: the heading, the separator or the fallback row.
    fn plain(label: &str, heading: bool, separator: bool) -> RowData {
        RowData {
            label: label.to_owned(),
            path: None,
            chord: None,
            spoken: None,
            enabled: true,
            icon: None,
            hint: None,
            heading,
            separator,
            compact: false,
            action: None,
            spans: Vec::new(),
        }
    }

    /// The row that opens the results view of `query`.
    fn see_all(text: &str, query: &str) -> RowData {
        let (before, after) = text.split_once(query).unwrap_or((text, ""));
        let parts = [Span::new(before.to_owned()).strong(), Span::new(query.to_owned()), Span::new(after.to_owned()).strong()];
        let spans = if text.contains(query) { parts.into() } else { Vec::new() };
        RowData { icon: Some(IconSpec::svg(IconId::new("search"))), compact: true, spans, ..RowData::plain(text, false, false) }
    }

    /// A card of the results view: the icon, the label over the whole menu path, and the chord as a key at the end.
    fn card(&self) -> ListRow<'static> {
        let mut row = ListRow::new(self.label.clone()).strong(true).enabled(self.enabled);
        if let Some(icon) = &self.icon {
            row = row.icon(icon.clone());
        }
        if let Some(path) = &self.path {
            row = row.detail(path.clone());
        }
        if let Some(spoken) = &self.spoken {
            row = row.shortcut(spoken.clone());
        }
        match &self.chord {
            Some(chord) => row.trailing_field(Kbd::new(chord.clone()).keycap(true).enabled(self.enabled), |_| ()),
            None => row,
        }
    }

    /// One line: the icon, the label, then the home or menu path, which drops out when the label would get too
    /// narrow, and the chord at the end. A compact row has the path in bold after the label, and while it is `active`
    /// its action word at the end; the pointer tints it, as it does not make it the active one.
    fn row(&self, active: bool, hovered: bool) -> ListRow<'static> {
        if self.heading {
            return ListRow::new(self.label.clone()).heading();
        }
        if self.separator {
            return ListRow::separator();
        }
        let place = self.path.as_ref().filter(|_| self.compact);
        let row = match place {
            Some(place) => ListRow::new(format!("{} {place}", self.label)).label_spans(vec![
                Span::new(self.label.clone()),
                Span::new(" "),
                Span::new(place.clone()).strong(),
            ]),
            None if !self.spans.is_empty() => ListRow::new(self.label.clone()).label_spans(self.spans.clone()),
            None => ListRow::new(self.label.clone()),
        };
        let row = row.option().command_row().enabled(self.enabled);
        let row = match &self.icon {
            Some(icon) => row.icon(icon.clone()),
            None => row,
        };
        if self.compact {
            let row = row.highlight(hovered && !active);
            return match self.action.as_ref().filter(|_| active && self.enabled) {
                Some(action) => row.trailing(action.clone()).description(action.clone()),
                None => row,
            };
        }
        // The row's path drops out of the line when it is narrow, but a screen reader still hears it, with the chord.
        let row = match &self.path {
            Some(path) => row.description(path.clone()),
            None => row,
        };
        let row = match &self.spoken {
            Some(spoken) => row.shortcut(spoken.clone()),
            None => row,
        };
        // The first trailing item is the outermost: the chord ends the row and the path sits before it.
        let row = match &self.chord {
            Some(chord) => row.trailing(chord.clone()),
            None => row,
        };
        match &self.path {
            Some(path) => row.optional(path.clone()),
            None => row,
        }
    }
}

/// The icon a command names, when it names one with a static name.
fn command_icon(command: &ResolvedCommand) -> Option<IconSpec<'static>> {
    match command.icon.as_ref()? {
        Cow::Borrowed(name) => Some(IconSpec::svg(IconId::new(name))),
        Cow::Owned(_) => None,
    }
}

fn row_data(
    input: &RowsInput<'_>,
    keys: &[Line],
    heading: &str,
    fallback: &str,
    query: &str,
    env: &crate::runtime::env::EnvView<'_>,
) -> Vec<RowData> {
    let (os, layout) = (env.shell().os, env.keyboard_layout());
    let separator = env.words::<CommonWords>().path_separator.as_str().to_owned();
    keys.iter()
        .map(|key| match key {
            Line::Heading => RowData::plain(heading, true, false),
            Line::Separator => RowData::plain("", false, true),
            Line::Fallback => RowData::plain(fallback, false, false),
            Line::SeeAll => RowData::see_all(&input.words.palette_see_all.fill(&[("text", query)]), query),
            Line::Entry(at) => {
                let entry = &input.entries[*at];
                let resolved = if input.docked {
                    commands::resolve_windowed(input.ctx, entry.command().clone())
                } else {
                    commands::resolve_beneath(input.ctx, entry.command().clone())
                };
                let compact = input.compact.is_some();
                let path = match entry.home() {
                    Some(home) => env.resolve(home).as_str().to_owned(),
                    None if compact => entry.path().last().map(|menu| env.resolve(menu).as_str().to_owned()).unwrap_or_default(),
                    None => entry.path().iter().map(|label| env.resolve(label).as_str().to_owned()).collect::<Vec<_>>().join(&separator),
                };
                RowData {
                    label: env.resolve(entry.label()).as_str().to_owned(),
                    path: Some(path).filter(|path| !path.is_empty()),
                    chord: resolved.chord.as_ref().map(|chord| chord.display_for(os, layout)),
                    spoken: resolved.chord.as_ref().map(|chord| chord.spoken(os)),
                    enabled: resolved.enabled,
                    icon: entry.icon().cloned().or_else(|| command_icon(&resolved)),
                    hint: resolved.hint.clone(),
                    heading: false,
                    separator: false,
                    compact,
                    spans: Vec::new(),
                    action: entry.action().map(|action| env.resolve(action).as_str().to_owned()),
                }
            }
        })
        .collect()
}

/// The listed rows as the options of the list.
struct Listed<'a> {
    keys: &'a [Line],
    rows: &'a [RowData],
}

impl DisplayOrder<Line> for Listed<'_> {
    fn len(&self) -> usize {
        self.keys.len()
    }

    fn key(&self, at: usize) -> Line {
        self.keys[at]
    }

    fn is_section(&self, at: usize) -> bool {
        self.rows[at].heading || self.rows[at].separator
    }

    fn enabled(&self, at: usize) -> bool {
        self.rows[at].enabled
    }

    fn text(&self, at: usize) -> Option<std::borrow::Cow<'_, str>> {
        (!self.is_section(at)).then(|| std::borrow::Cow::Borrowed(self.rows[at].label.as_str()))
    }
}

impl ItemSource<Line> for Listed<'_> {}
