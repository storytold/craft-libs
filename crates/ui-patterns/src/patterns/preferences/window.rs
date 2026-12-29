//! `PreferencesWindow`: the preferences body in an app-modal `Dialog` that opens in its own OS window where windows
//! exist.

#[cfg(feature = "suite")]
pub(crate) mod stories;

use super::caption::CaptionText;
#[cfg(doc)]
use super::model::PreferencesModel;
use super::model::{Closed, PreferencesDraft, PreferencesOutput};
use super::page::{LineText, PreferencesLayout, PreferencesPage, SuggestionMemory};
use super::words::{PreferencesCaptionWords, PreferencesWords};
use crate::buttons::Button;
use crate::contract::{Bind, EnterConfirms, Props as _, SaveKey, Scroll, Show as _, ShowContainer as _, clicked, reset_scroll, scroll_extent};
use crate::dialog::{ButtonPlace, Dialog, DialogOutput};
use crate::display::Text;
use crate::layout_components::{Row, Stack};
use crate::notices::{Notice, NoticeLayout};
use crate::runtime::access::part_key;
use crate::runtime::env::{AppValues, Env, Label, with_values};
use crate::runtime::focus::{fill_slot, is_focused};
use crate::runtime::frame::request_repaint;
use crate::runtime::memory::{Remember as _, StageAccess};
use crate::runtime::overlay::{Backdrop, CloseReason};
use crate::runtime::windows::WindowSpec;
use crate::runtime::words::CommonWords;
use crate::sections::{DialogRole, FooterButton};
use crate::style::TypeRole;
use craft_behavior::{EditEvent, Mixed, Proposal};
use craft_host::target::WindowChrome;
use craft_theme::variant::Tone;
use egui::{Ui, Vec2, vec2};
use std::cell::RefCell;
use std::sync::Arc;

/// The size the window opens at until the user resizes it, with the page list ([`PreferencesLayout::Paged`]).
pub const DEFAULT_SIZE: Vec2 = vec2(1040.0, 800.0);
/// The least size the window may be resized to.
pub const MIN_SIZE: Vec2 = vec2(560.0, 400.0);
/// The size a window of cards ([`PreferencesLayout::Cards`]) opens at: one column of cards needs no room for a page
/// list.
const CARDS_SIZE: Vec2 = vec2(640.0, 720.0);
/// The least size a window of cards may be resized to.
const CARDS_MIN_SIZE: Vec2 = vec2(420.0, 320.0);
/// The size a [`PreferencesLayout::Classic`] window opens at: a desktop preferences dialog's.
const CLASSIC_SIZE: Vec2 = vec2(1030.0, 660.0);
/// The size a [`PreferencesLayout::ClassicFooter`] window opens at: with no button column beside the page, it needs
/// less width than [`CLASSIC_SIZE`].
const CLASSIC_FOOTER_SIZE: Vec2 = vec2(900.0, 690.0);
/// The width of a [`PreferencesLayout::Classic`] window's search field in its title bar: a desktop preferences
/// dialog's.
const CLASSIC_SEARCH_WIDTH: f32 = 275.0;

/// The footer buttons' key parts: each button's identity for `on_pick`, and its automation key under the window's.
const OK_PART: &str = "ok";
const CANCEL_PART: &str = "cancel";
const APPLY_PART: &str = "apply";
const HELP_PART: &str = "help";
/// The footer's Reset… key part under the window's key ([`PreferencesLayout::ClassicFooter`]): the page's Reset
/// Section's own key.
const RESET_PART: &str = "reset";
/// The page steps' key parts under the window's key, and their ids in the footer.
const PREV_PART: &str = "prev";
const NEXT_PART: &str = "next";

/// When preferences changes are applied.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum PreferencesMode {
    /// Keep a draft until OK or Apply.
    #[default]
    Staged,
    /// Apply changes as they happen; OK closes the window.
    Live,
    /// Applies each change immediately with OK and Cancel, without keeping opening values.
    LiveCancel,
}

/// What the window keeps between passes; the host owns it and binds it with [`PreferencesWindow::new`].
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct PreferencesState {
    /// The id of the page the user picked. While a search hides it another page shows, and this one returns when the
    /// search is cleared.
    pub selected: String,
    /// The text in the search field. Empty lists every page.
    pub search: String,
    /// The page the view last scrolled to for `selected`, so a page the host names is brought into view once.
    pub scrolled_to: String,
    /// The message of a failed Apply, shown in the footer until the next edit or Apply.
    pub error: Option<String>,
    /// The suggestion list under the field, keyed by the search text it last saw. Only
    /// [`PreferencesLayout::Classic`] has the list.
    pub(super) suggestions: SuggestionMemory,
    /// The search text whose results panel is open.
    pub(super) results: Option<String>,
    /// The setting picked from the results, while its row is highlighted.
    pub(super) located: Option<super::results::Located>,
}

impl PreferencesState {
    /// Shows the page `page` as a pick from the suggestion list under the search field does: the typed search
    /// stays, and the list closes until the text changes. A host's automation picks a page through it.
    pub fn pick_page(&mut self, page: &str) {
        page.clone_into(&mut self.selected);
        self.suggestions.close_at(&self.search);
    }

    /// Shows the setting `key` of the page `page` as a pick from the search's results panel does: the panel closes, the
    /// search clears, the page shows and the setting's row is highlighted for about two seconds. No value changes. A
    /// host's automation picks a result ([`results`](fn@super::results)) through it. [`PreferencesLayout::Cards`]
    /// brings the page's card into view, again when it was in view before, and highlights no row.
    /// [`PreferencesLayout::Tabs`] shows the page and highlights no row either. A pick the host queues here waits for
    /// the next pass that shows the page, also in a window shown later; a pick the results panel made is dropped when
    /// the host stops showing the window before its page shows, and starts nothing on reopening.
    pub fn pick_result(&mut self, page: &str, key: &str) {
        page.clone_into(&mut self.selected);
        self.scrolled_to.clear();
        self.search.clear();
        self.results = None;
        self.located = Some(super::results::Located::new(page, key));
    }

    /// [`pick_result`](Self::pick_result) that also gives the keyboard focus to the setting's control, for an app that
    /// opens the window at a setting (a Show Me button). The focus goes to the first control of the row when its page
    /// shows, instead of to the control the window opens on, and it stays where it is when the row has no control that
    /// takes it, as a disabled row. [`PreferencesLayout::Cards`] and [`PreferencesLayout::Tabs`], which highlight no
    /// row, move no focus either.
    pub fn focus_result(&mut self, page: &str, key: &str) {
        self.pick_result(page, key);
        self.located = self.located.take().map(super::results::Located::focused);
    }
}

/// The preferences window: a search field over a page list and the shown page, with OK, Cancel and Apply under them.
///
/// The body is a [`PreferencesPage`] over the window's state. The host keeps the model ([`PreferencesModel`] and
/// [`PreferencesDraft`]) and calls [`show`](PreferencesWindow::show) on every pass the window
/// should exist; it stops calling to close the window, and does so when the output says `closed`.
///
/// - **Pages and search.** The host builds the pages each pass; the window lists the pages that match the search (the
///   empty ones dimmed) and shows the picked one, or the first listed when the search hides it. Typing in the search
///   field filters; Up, Down and Enter in it go to the page list. [`PreferencesLayout::Classic`] shows the field in
///   the title bar, left of the close button, reading "Search Preferences", wherever the window draws its own title
///   bar; under an OS title bar it stays over the page list.
/// - **Rows.** Each row is the library's control for its `RowKind`; an edit goes to [`PreferencesModel::set`] and
///   nothing is saved before OK or Apply. Reset Section resets the shown page's rows in the draft.
/// - **Buttons.** OK applies and closes, Apply applies and stays (enabled while the draft differs), Cancel drops the
///   draft. A failed apply keeps the window open and shows its message in the footer. Enter activates OK and Escape
///   cancels, once the search text, a field's own gesture and a popup have had them. A click on a checkbox takes the
///   focus from the search field, and a closed list leaves Enter to OK ([`EnterConfirms`]). While
///   [`PreferencesDraft::ok_blocked`] gives a reason, OK, Enter and Apply are disabled and the footer shows the reason
///   (a failed apply's message takes its place while it shows). With [`help`](PreferencesWindow::help) a Help button
///   leads the footer: it opens its page and applies and closes nothing. The buttons are keyed `ok`, `cancel`, `apply`
///   and `help` under the window's key.
/// - **Layout.** [`layout`](PreferencesWindow::layout) passes a [`PreferencesLayout`] to the page:
///   [`PreferencesLayout::Cards`] shows one scrolling column of cards with the search's match count, and the window
///   opens narrower, as it needs no room for a page list. [`PreferencesLayout::ClassicFooter`] has no search field
///   and no Apply, and leads the footer with Help and Reset…, which resets the shown page in the draft.
/// - **Live modes.** [`PreferencesMode::Live`] applies changes as they occur and shows only OK, which closes without
///   applying again. [`PreferencesMode::LiveCancel`] also offers Cancel, reporting [`Closed::Cancel`] without a model
///   call; the app owns any restoration. A failed apply shows its message until another edit.
/// - **Page steps.** [`page_steps`](PreferencesWindow::page_steps) adds Previous and Next to the footer. They pick the
///   page before and after the shown one among the pages the search lists, and each is disabled at its end of the
///   list. They are keyed `prev` and `next` under the window's key. A window of cards, which scrolls from page to
///   page, does not show them, and [`PreferencesLayout::Classic`] shows its own Prev and Next instead: footer buttons
///   under OK and Cancel, keyed the same, which wrap from the last listed page to the first and back.
/// - **Descriptions.** With [`descriptions`](PreferencesWindow::descriptions), the line under the page shows the
///   description of the row with a visible focus ring or the row under the pointer, in that order. The line includes
///   disabled rows and rows the host draws. The live region announces a description each time focus enters its row.
///   Tab goes from the row to a description too long for the line, and Page Up, Page Down, Home and End scroll it.
///   By default, each description shows under its control.
/// - **Nested dialogs.** While [`PreferencesModel::nested_open`] is true the window takes no input and refuses to
///   close; [`PreferencesModel::nested`] draws the nested dialogs with the body's `Ui`, inside the window's own
///   viewport.
/// - **App-modal.** While the window is open the app's other windows take no input, show the blocked cursor and
///   refuse to close, and a press on one raises the window.
/// - **Placement.** The window opens in its own OS window where there are any, else as a modal dialog layer
///   ([`embedded`](PreferencesWindow::embedded) forces the layer). [`size`](PreferencesWindow::size) sets the size it
///   opens at. [`remember`](PreferencesWindow::remember) keeps its place and size across runs.
#[must_use = "show the window with `show`"]
#[derive(crate::contract::Pattern, crate::contract::Props)]
pub struct PreferencesWindow<'a> {
    state: Bind<'a, PreferencesState>,
    /// The window's title; the translated "Preferences" without it.
    #[prop(into)]
    title: Option<Label>,
    /// Draws the window as a dialog layer even where OS windows exist.
    #[prop(flag)]
    embedded: bool,
    /// What the window draws behind it. The default is [`Backdrop::Scrim`], which dims the app; [`Backdrop::None`] leaves
    /// it undimmed, for a host that judges its settings (theme, UI scale) against the page behind the window. Input
    /// below the window stays blocked either way. It only shows where the window is a layer in the app's window
    /// ([`embedded`](PreferencesWindow::embedded) or no OS windows), not in its own OS window.
    #[prop]
    backdrop: Option<Backdrop>,
    /// Keeps the window's place and size across runs under `key`.
    #[prop]
    remember: Option<SaveKey>,
    /// Selects staged changes, Live with OK, or LiveCancel with OK and Cancel.
    #[prop]
    mode: PreferencesMode,
    /// Lays the page out as `layout` says ([`PreferencesPage::layout`]); the default is [`PreferencesLayout::Paged`].
    #[prop]
    layout: PreferencesLayout,
    /// The size the window opens at until the user resizes it, in place of the layout's own ([`DEFAULT_SIZE`] for
    /// pages, a narrower one for cards). A size under the layout's least ([`MIN_SIZE`] for pages) opens at the least;
    /// a size that is not finite is ignored.
    #[prop(quantity = "points, the window's opening size")]
    size: Option<Vec2>,
    /// Escape keeps the typing in the focused field ([`Dialog::escape_keeps_typing`]): in [`PreferencesMode::Live`]
    /// and [`PreferencesMode::LiveCancel`] the typed value stays applied when Escape closes the window.
    /// Off by default: Escape cancels the typing.
    #[prop(flag)]
    escape_keeps_typing: bool,
    /// A Help footer button that opens `url` through `Cx::open_url`; the host opens nothing itself.
    #[prop(into)]
    help: Option<String>,
    /// Names the window for automation (its dialog takes the key), as the suite's other patterns do.
    #[prop(into)]
    automation_key: Option<std::sync::Arc<str>>,
    /// Adds Previous and Next to the footer, which pick the listed page before and after the shown one.
    /// [`PreferencesLayout::Cards`] does not show them, and [`PreferencesLayout::Classic`] always shows its own Prev
    /// and Next.
    #[prop(flag)]
    page_steps: bool,
    /// Leaves Apply out of a [`PreferencesMode::Staged`] window's footer: OK applies and closes, Cancel drops the draft
    /// (an app whose settings dialog never had Apply).
    #[prop(flag)]
    hide_apply: bool,
    /// Shows the description ([`RowSpec::description`](super::RowSpec::description)) under the page and above the
    /// buttons. The line names the row with a visible focus ring or the row under the pointer, in that order. Text
    /// wraps and scrolls beyond three caption lines or one third of the page's available height, whichever is less.
    /// Scrolling starts at the top whenever the description changes. Text the line cuts is the Tab stop after its row:
    /// Page Up, Page Down, Home and End scroll it, and the line keeps its row while the text has the focus.
    /// The line keeps naming that row while the pointer is between rows or off them. It clears when the row is no
    /// longer shown or the line names a row without a description. The live region announces the description once
    /// each time focus enters its row, regardless of whether the ring shows. By default, each description shows
    /// under its control after the help.
    #[prop(flag)]
    descriptions: bool,
}

/// What the body, the footer and the buttons' guard share during one pass: the host, the window's state as the pass
/// changes it, and what the buttons did. The state is read and written through its binding by the regions that have
/// the dialog's body context.
struct Session<'h, 'b, H: ?Sized> {
    host: &'h mut H,
    state: Bind<'b, PreferencesState>,
    title: Arc<str>,
    before: PreferencesState,
    work: PreferencesState,
    page: Option<String>,
    /// The listed pages before and after the shown one, which Previous and Next pick.
    steps: (Option<String>, Option<String>),
    applied: bool,
    /// The footer's Reset… was pressed in this pass: the shown page resets once the body has drawn.
    reset: bool,
}

/// The memory part of the description line under the page.
const DESCRIPTION_PART: &str = "description line";

/// The text last shown by the caption, whose scroll identity stays the same as the text changes.
#[derive(Clone, Debug, Default, PartialEq)]
struct DescriptionMemory {
    text: Option<Label>,
}

impl<H: PreferencesDraft + ?Sized> Session<'_, '_, H> {
    /// Clears search and moves `step` places from the shown page through all pages, wrapping at either end.
    fn step_page(&mut self, cx: &mut impl StageAccess, step: isize) {
        let pages: Vec<String> = self.host.pages().into_iter().map(|page| page.id.to_owned()).collect();
        self.work.search.clear();
        let Some(count) = isize::try_from(pages.len()).ok().filter(|count| *count > 0) else { return };
        let at = self.page.as_ref().and_then(|page| pages.iter().position(|id| id == page));
        let to = match at.and_then(|at| isize::try_from(at).ok()) {
            Some(at) => usize::try_from(at.saturating_add(step).rem_euclid(count)).unwrap_or(0),
            None => 0,
        };
        if let Some(id) = pages.get(to) {
            self.work.selected = id.clone();
            self.page = Some(id.clone());
        }
        self.commit(cx);
    }

    /// Reads the state at the start of the body. The page clears the search and the error of a window that has just
    /// opened.
    fn begin(&mut self, cx: &mut impl StageAccess) {
        self.before = match self.state.reborrow().read(cx) {
            Some(Mixed::Same(held)) => held,
            _ => PreferencesState::default(),
        };
        self.work = self.before.clone();
    }

    /// Writes the state the pass changed through the binding.
    fn commit(&mut self, cx: &mut impl StageAccess) {
        if self.work != self.before {
            let event = EditEvent::set(Mixed::Same(self.before.clone()), self.work.clone(), self.title.clone(), None);
            let _ = self.state.reborrow().write(cx, &event);
            self.before = self.work.clone();
        }
    }

    /// Applies the draft and records the outcome: the applied flag, or the message the footer shows.
    fn apply(&mut self, cx: &mut impl StageAccess) -> bool {
        let result = self.host.apply();
        let ok = result.is_ok();
        match result {
            Ok(()) => {
                self.applied = true;
                self.work.error = None;
            }
            Err(message) => self.work.error = Some(message),
        }
        self.commit(cx);
        ok
    }

    /// Picks the page `page` (Previous or Next) and writes the state, so the next pass shows it.
    fn step(&mut self, cx: &mut impl StageAccess, page: Option<String>) {
        if let Some(page) = page {
            self.work.selected = page;
            self.commit(cx);
        }
    }
}

/// The pages of `listed` before and after `shown`.
fn neighbors(listed: &[String], shown: Option<&str>) -> (Option<String>, Option<String>) {
    let Some(at) = listed.iter().position(|id| Some(id.as_str()) == shown) else { return (None, None) };
    let before = at.checked_sub(1).and_then(|at| listed.get(at));
    (before.cloned(), listed.get(at + 1).cloned())
}

impl<'a> PreferencesWindow<'a> {
    /// A window over the host's `state`.
    pub fn new(state: Bind<'a, PreferencesState>) -> Self {
        PreferencesWindow {
            state,
            title: None,
            embedded: false,
            backdrop: None,
            remember: None,
            mode: PreferencesMode::Staged,
            layout: PreferencesLayout::Paged,
            size: None,
            escape_keeps_typing: false,
            help: None,
            automation_key: None,
            page_steps: false,
            hide_apply: false,
            descriptions: false,
        }
    }

    /// Shows the window for this pass over `host`. The output's `closed` tells the host to stop showing it.
    pub fn show<H: PreferencesDraft + ?Sized>(self, ui: &mut Ui, host: &mut H) -> PreferencesOutput {
        let PreferencesWindow {
            state,
            title,
            embedded,
            backdrop,
            remember,
            mode,
            layout,
            size: asked,
            escape_keeps_typing,
            help,
            automation_key,
            page_steps,
            hide_apply,
            descriptions,
        } = self;
        // Cards scroll from page to page, a classic window has its own Prev and Next, and tabs step through the strip.
        let page_steps = page_steps && !matches!(layout, PreferencesLayout::Cards | PreferencesLayout::Classic | PreferencesLayout::Tabs);
        let env = Env::of(ui);
        let words = env.words::<PreferencesWords>();
        let common = env.words::<CommonWords>();

        let nested = host.nested_open();
        // Read before the host moves into the session: the footer shows it, and OK, Enter and Apply follow it.
        let blocked = host.ok_blocked();
        let can_ok = blocked.is_none() && !nested;
        let differs = host.differs() && blocked.is_none() && !nested;
        let title = title.unwrap_or_else(|| words.title.clone());
        let mut ok = FooterButton::new(common.ok.clone(), DialogRole::Accept).enabled(can_ok).key(OK_PART);
        if let Some(reason) = blocked.clone().or_else(|| nested.then(|| words.cannot_ok.clone())) {
            ok = ok.disabled_reason(reason);
        }
        let classic = layout == PreferencesLayout::Classic;
        // ClassicFooter leads its footer with Help and Reset… as the footer's own controls.
        let foot_leads = layout == PreferencesLayout::ClassicFooter;
        let live = matches!(mode, PreferencesMode::Live | PreferencesMode::LiveCancel);
        let mut buttons: Vec<FooterButton> = help
            .as_ref()
            .filter(|_| !foot_leads)
            .map(|_| FooterButton::new(words.help.clone(), DialogRole::Other).stays_open(true).key(HELP_PART))
            .into_iter()
            .collect();
        buttons.push(ok);
        if mode != PreferencesMode::Live {
            if mode == PreferencesMode::Staged && !hide_apply && !classic && !foot_leads {
                buttons.push(FooterButton::new(words.apply.clone(), DialogRole::Other).enabled(differs).stays_open(true).key(APPLY_PART));
            }
            buttons.push(FooterButton::new(common.cancel.clone(), DialogRole::Cancel).enabled(!nested).key(CANCEL_PART));
        }
        if classic {
            // A desktop preferences dialog steps through its pages instead of applying in place. Alt+N and Alt+P are
            // the access keys of Next and Prev: the footer takes them even while the search field holds the keys.
            let step = |label: &Label, part| FooterButton::new(label.clone(), DialogRole::Other).enabled(!nested).stays_open(true).key(part);
            buttons.extend([step(&words.prev, PREV_PART).letter('P'), step(&words.next, NEXT_PART).letter('N')]);
        }

        let (size, least) = match layout {
            PreferencesLayout::Paged | PreferencesLayout::Tabs => (DEFAULT_SIZE, MIN_SIZE),
            PreferencesLayout::Cards => (CARDS_SIZE, CARDS_MIN_SIZE),
            PreferencesLayout::Classic => (CLASSIC_SIZE, MIN_SIZE),
            PreferencesLayout::ClassicFooter => (CLASSIC_FOOTER_SIZE, MIN_SIZE),
        };
        let size = asked.filter(|asked| asked.is_finite()).unwrap_or(size);
        let mut open = true;
        // Filed by a swatch press in this pass.
        let mut pick_color = None;
        let session = RefCell::new(Session {
            host: &mut *host,
            state,
            title: title.as_str().into(),
            before: PreferencesState::default(),
            work: PreferencesState::default(),
            page: None,
            steps: (None, None),
            applied: false,
            reset: false,
        });
        let mut dialog = Dialog::new(title.clone())
            .id_source(crate::contract::IdSource::AutoFor(std::any::TypeId::of::<PreferencesWindow<'static>>()))
            .collection_body()
            .resizable(true)
            .overlay(|overlay| overlay.size(size).min_size(least))
            .close_on_enter(can_ok)
            .escape_keeps_typing(escape_keeps_typing)
            .on_pick(|button, cx| match button.part() {
                Some(APPLY_PART) if !nested => {
                    session.borrow_mut().apply(cx);
                }
                Some(PREV_PART) if classic && !nested => session.borrow_mut().step_page(cx, -1),
                Some(NEXT_PART) if classic && !nested => session.borrow_mut().step_page(cx, 1),
                Some(HELP_PART) => {
                    if let Some(url) = help.as_deref() {
                        cx.open_url(url, true);
                    }
                }
                _ => {}
            })
            .close_guard(|button, cx| live || button.role() != DialogRole::Accept || session.borrow_mut().apply(cx));
        if classic {
            dialog = dialog.button_place(ButtonPlace::Side).title_room(CLASSIC_SEARCH_WIDTH);
        }
        if !embedded {
            // The OS's frame and title bar, with its own close button, in every app: an inset frame would put the
            // title row under the traffic lights.
            dialog = dialog.viewport_with(WindowSpec::dialog().chrome(WindowChrome::Native)).os_title();
        }
        if let Some(backdrop) = backdrop {
            dialog = dialog.backdrop(backdrop);
        }
        if let Some(key) = remember {
            dialog = dialog.remember(key);
        }
        if let Some(key) = automation_key.clone() {
            dialog = dialog.automation_key(key);
        }
        let shown = dialog
            .footer(|ui, cx| {
                if foot_leads {
                    let (mut help_pressed, mut reset_pressed) = (false, false);
                    Row::new().show(ui, |ui, _| {
                        fn keyed<'b>(button: Button<'b>, key: Option<&str>, part: &str) -> Button<'b> {
                            match key {
                                Some(key) => button.automation_key(part_key(key, part)),
                                None => button,
                            }
                        }
                        let key = automation_key.as_deref();
                        if help.is_some() {
                            help_pressed = clicked(&keyed(Button::new(words.help.clone()).id_salt(HELP_PART), key, HELP_PART).show(ui));
                        }
                        let reset = Button::new(words.reset_page.clone()).enabled(!nested).id_salt(RESET_PART);
                        reset_pressed = clicked(&keyed(reset, key, RESET_PART).show(ui));
                    });
                    // The footer is measured in a sizing pass before it is shown; only the shown pass acts.
                    if !ui.is_sizing_pass() {
                        if let Some(url) = help.as_deref().filter(|_| help_pressed) {
                            cx.dialog().open_url(url, true);
                        }
                        if reset_pressed {
                            session.borrow_mut().reset = true;
                            request_repaint(ui.ctx());
                        }
                    }
                }
                if page_steps {
                    let (before, after) = session.borrow().steps.clone();
                    let mut picked = None;
                    Row::new().show(ui, |ui, _| {
                        for (label, part, page) in [(&words.previous, PREV_PART, &before), (&words.next, NEXT_PART, &after)] {
                            let button = Button::new(label.clone()).enabled(page.is_some() && !nested).id_salt(part);
                            let button = match &automation_key {
                                Some(key) => button.automation_key(part_key(key, part)),
                                None => button,
                            };
                            let button = button.show(ui);
                            if clicked(&button) {
                                picked.clone_from(page);
                            }
                        }
                    });
                    // The footer is measured in a sizing pass before it is shown; only the shown pass steps.
                    if !ui.is_sizing_pass() && picked.is_some() {
                        session.borrow_mut().step(cx.dialog(), picked);
                        request_repaint(ui.ctx());
                    }
                }
                let message = session.borrow().work.error.clone();
                if let Some(message) = message {
                    Notice::new(Tone::Bad, Label::from(message)).layout(NoticeLayout::Inline).show(ui);
                } else if let Some(reason) = &blocked {
                    Notice::new(Tone::Bad, reason.clone()).layout(NoticeLayout::Inline).show(ui);
                }
            })
            .opened(Bind::bound(&mut open))
            .buttons(buttons)
            .show(ui, |ui, cx| {
                let mut guard = session.borrow_mut();
                let session = &mut *guard;
                session.begin(cx);
                let search_slot = Dialog::title_slot(cx, ui);
                // While a nested dialog is open only the page is disabled: the nested dialog drawn after it takes input.
                let (mut color_request, mut page, mut pages, mut escaped) = (None, None, Vec::new(), false);
                // The page fills the space above the description. Both layout passes use the last description.
                let last = cx.memory_at::<DescriptionMemory>(DESCRIPTION_PART).clone();
                let caption_id = cx.key(DESCRIPTION_PART);
                let caption_text = cx.key((DESCRIPTION_PART, "text"));
                let reading = is_focused(ui.ctx(), caption_text);
                let mut description = None;
                Stack::new().fill().enabled(!nested).show(ui, |ui, body| {
                    let mut shown_page = PreferencesPage::new(Bind::bound(&mut session.work)).layout(layout);
                    if descriptions {
                        shown_page = shown_page.descriptions().line(LineText { id: caption_text, reading });
                    }
                    let shown_page = match search_slot {
                        Some(slot) => shown_page.search_in(slot),
                        None => shown_page,
                    };
                    let shown_page = match &automation_key {
                        Some(key) => shown_page.automation_key(key.clone()),
                        None => shown_page,
                    };
                    // Enter after a click on a checkbox, or on a closed list, is the window's OK, also in rows the host draws.
                    let confirms = |values: &mut AppValues| {
                        values.set(EnterConfirms::new(true));
                    };
                    let shown = with_values(ui, confirms, |ui| shown_page.show(ui, &mut *session.host));
                    (color_request, page, pages) = (shown.pick_color, shown.page, shown.pages);
                    escaped = shown.escaped;
                    description = shown.description;
                    if let Some(text) = last.text.as_ref().filter(|_| descriptions) {
                        let three_lines = Text::new("M\nM\nM").role(TypeRole::Caption).measure_in(ui, Proposal::Ideal).y;
                        let height = three_lines.min(body.rect.height().max(0.0) / 3.0);
                        let caption = Stack::new().id(caption_id).label(env.words::<PreferencesCaptionWords>().label.clone());
                        let caption = caption.fill_width().scroll(Scroll::vertical()).room_height(height);
                        // Tab reaches the text from the row it describes, before the rows whose focus replaces it.
                        fill_slot(&ui.ctx().clone(), caption_text, || {
                            caption.show(ui, |ui, _| {
                                // The text keeps a focus it has when the window grows until the whole of it shows.
                                let cut = scroll_extent(ui.ctx(), caption_id).y > height + 0.5;
                                CaptionText::new(text.clone(), cut || reading).id(caption_text).show(ui);
                            });
                        });
                    }
                });
                if let Some(request) = color_request {
                    pick_color = Some(request);
                }
                // Escape the search's suggestion list took cancels the window, as it does with no list open.
                if escaped && !nested {
                    cx.request_close();
                }
                session.host.nested(ui);
                // Each pass applies its own edits; a successful apply clears differs before any second pass. The block
                // is read again here, as this pass's edits can raise or clear it.
                if live && session.work.error.is_none() && session.host.differs() && session.host.ok_blocked().is_none() {
                    session.apply(cx);
                }
                if page_steps {
                    session.steps = neighbors(&pages, page.as_deref());
                }
                session.page = page;
                session.commit(cx);
                if description != last.text && !ui.is_sizing_pass() {
                    cx.remember_when_shown(DESCRIPTION_PART, DescriptionMemory { text: description }, move |ctx| reset_scroll(ctx, caption_id));
                    request_repaint(ui.ctx());
                }
            });

        let Session { host, page, applied, reset, .. } = session.into_inner();
        if let Some(page) = page.as_deref().filter(|_| reset) {
            host.reset_page(page);
        }
        let DialogOutput { response, closed, .. } = shown.output;
        let mut result = PreferencesOutput::new(response);
        result.page = page;
        result.applied = applied;
        result.pick_color = pick_color;
        match closed.filter(|_| !nested) {
            Some(CloseReason::Activated) => result.closed = Some(Closed::Ok),
            Some(_) => {
                if mode == PreferencesMode::Staged {
                    host.cancel();
                }
                result.closed = Some(Closed::Cancel);
            }
            None => {}
        }
        result
    }
}
