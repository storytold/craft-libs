//! The search's results panel in the classic layout, and the highlight of the setting picked from it.

use super::model::PreferencesModel;
use super::search;
use super::window::PreferencesState;
use super::words::PreferencesWords;
use crate::contract::overlay::{OverlayFit, ViewportShare};
use crate::contract::{ActivateOn, Animate as _, Bind, BodyCx, CollectionEvent, Lazy, LeadOnOpen, LeastWidth, Politeness, SelectMode};
use crate::contract::{Props as _, Show as _, ShowCollection as _, ShowContainer as _, announce, scrolled_down_around};
use crate::display::{TargetMark, Text};
use crate::list::{List, ListRow};
use crate::popover::Popover;
use crate::runtime::env::{Env, EnvValue, Label, with_env};
use crate::runtime::focus;
use crate::runtime::measure;
use crate::runtime::memory::{sub, unique, with_session};
use crate::style::TypeRole;
use craft_behavior::{DisplayOrder, ItemSource};
use craft_i18n::matcher::Matcher;
use egui::{Rect, Response, Ui, Vec2};

/// How long the picked setting's row stays highlighted, in seconds.
const HIGHLIGHT_SECONDS: f64 = 2.0;

/// The passes the scroll to the picked setting's row takes when each is longer than the scroll: one asks for it, one
/// finds the row, one starts the motion and one ends it.
const REVEAL_PASSES: u8 = 4;
/// The most of the window the panel covers; more results scroll in it.
const PANEL_SHARE: ViewportShare = ViewportShare::new(0.5, 0.6);

/// The most lines of a description a result shows.
const DESCRIPTION_LINES: u8 = 3;

/// The setting picked from the results, whose row is highlighted.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Located {
    page: String,
    key: String,
    /// When the highlight ends, in pass time; `None` until its page first shows.
    until: Option<f64>,
    /// The passes left before the time of the highlight runs, so that the scroll to the row ends in a window whose first
    /// passes are slower than the highlight.
    passes: u8,
    /// Whether the results panel made the pick, in the window's session. A pick the host queues from code, before
    /// the window shows or while it is hidden, is not.
    in_session: bool,
    /// Whether the row's control takes the keyboard focus, the first time the row is drawn with the highlight.
    focus: bool,
    /// The window appears in this pass, with the pick made before it.
    opens: bool,
}

impl Located {
    pub(super) fn new(page: &str, key: &str) -> Self {
        Located { page: page.to_owned(), key: key.to_owned(), until: None, passes: REVEAL_PASSES, in_session: false, focus: false, opens: false }
    }

    /// The pick also moves the keyboard focus to the row.
    pub(super) fn focused(mut self) -> Self {
        self.focus = true;
        self
    }

    /// Ties the pick to the session that made it: `forget_session` drops it when the window appears again.
    fn in_session(mut self) -> Self {
        self.in_session = true;
        self
    }
}

/// Drops a pick of the results panel, and a pick of the host whose highlight time passed while the window was hidden.
/// A pick the host queued and a highlight in progress stay: the opening frame can run again. Called in the pass the
/// window appears in.
pub(super) fn forget_session(cx: &BodyCx<'_>, state: &mut PreferencesState) {
    let now = cx.now();
    state.located.take_if(|located| located.in_session || located.until.is_some_and(|until| now >= until));
    if let Some(located) = &mut state.located {
        located.opens = true;
    }
}

/// The row to highlight in this pass.
#[derive(Clone, Debug, PartialEq, crate::contract::MemoProps)]
pub(super) struct Mark {
    page: String,
    key: String,
    /// The first pass of the highlight: the row scrolls into view.
    reveal: bool,
    /// The window appears in this pass.
    opens: bool,
}

/// Ends a highlight whose time is over, and gives the pass time.
pub(super) fn expire(cx: &BodyCx<'_>, state: &mut PreferencesState) -> f64 {
    let now = cx.now();
    state.located.take_if(|located| located.passes == 0 && located.until.is_some_and(|until| now >= until));
    now
}

/// Asks for the pass that ends a running highlight.
pub(super) fn wake(cx: &BodyCx<'_>, state: &PreferencesState) {
    if let Some(located) = &state.located
        && let Some(until) = located.until
    {
        // The passes of the scroll follow at once, so a page with nothing to scroll does not wait for them.
        cx.wake_at(if located.passes > 0 { cx.now() } else { until });
    }
}

/// The row to highlight on the page `shown` in a pass at `now`, if any. The highlight starts, and the page change is
/// announced, in the first pass that shows the setting's page; a search or another page ends it.
pub(super) fn mark<H: PreferencesModel + ?Sized>(
    ui: &Ui,
    now: f64,
    host: &H,
    state: &mut PreferencesState,
    shown: Option<&str>,
    words: &PreferencesWords,
) -> Option<Mark> {
    let located = state.located.as_mut()?;
    if !state.search.trim().is_empty() || shown != Some(located.page.as_str()) {
        state.located = None;
        return None;
    }
    // A measuring run starts nothing.
    let reveal = located.until.is_none() && !ui.is_sizing_pass();
    if reveal {
        // A setting the page does not show now (a hidden row) is neither scrolled to nor announced.
        let pages = host.pages();
        let shown_setting =
            pages.iter().find(|page| page.id == located.page).and_then(|page| page.setting_label(&located.key).map(|label| (label, page.title)));
        let Some((label, title)) = shown_setting else {
            state.located = None;
            return None;
        };
        announce(ui.ctx(), words.page_shown.fill(&[("setting", label), ("page", title)]), Politeness::Polite);
        with_session(ui.ctx(), RowSeen::slot(ui), |seen: &mut RowSeen| {
            // An ask for the same row that no pass has drawn yet ends with a pick that moves no focus.
            seen.focus.take_if(|ask| ask.page == located.page && ask.key == located.key);
            if located.focus {
                seen.focus = Some(FocusAsk { page: located.page.clone(), key: located.key.clone(), again: false });
            }
        });
    }
    if located.passes > 0 && !ui.is_sizing_pass() {
        located.passes -= 1;
        located.until = Some(now + HIGHLIGHT_SECONDS);
    }
    let opens = located.opens;
    if !ui.is_sizing_pass() {
        located.opens = false;
    }
    Some(Mark { page: located.page.clone(), key: located.key.clone(), reveal, opens })
}

/// The highlight as the rows of a page the host draws read it ([`setting_row`]).
#[derive(Clone, Debug, Default, PartialEq, crate::contract::MemoProps)]
struct HostMark(Option<Mark>);

impl EnvValue for HostMark {
    fn root() -> Self {
        Self::default()
    }
}

/// Runs `page`, which draws a custom page, with `mark` for the [`setting_row`]s in it.
pub(super) fn mark_for_host<R>(ui: &mut Ui, mark: Option<&Mark>, page: impl FnOnce(&mut Ui) -> R) -> R {
    let mark = HostMark(mark.cloned());
    with_env(
        ui,
        |scope| {
            scope.values.set(mark);
        },
        page,
    )
}

/// Draws the setting `key` of a custom page through `draw`. After a pick from the search's results
/// ([`PreferencesState::pick_result`]) it scrolls into view and has the highlight around it, as a row of any other page,
/// and after [`PreferencesState::focus_result`] its first control that Tab reaches has the keyboard focus.
pub fn setting_row<R>(ui: &mut Ui, key: &str, draw: impl FnOnce(&mut Ui) -> R) -> R {
    let mark = Env::of(ui).get::<HostMark>();
    show_marked(ui, mark.0.as_ref(), key, draw)
}

/// How far the content around the highlighted row is scrolled. Each top is below the top of its view, so it is negative
/// once the content is scrolled.
#[derive(Clone, Copy, Debug, Default)]
struct Scrolled {
    /// The top of the page.
    page: f32,
    /// The top of the content of the innermost scroll area around the row: the page's own, or one a custom page has.
    area: f32,
}

impl Scrolled {
    /// Whether the content moved from here to `now` toward the edge the row left its view through: the bottom edge when
    /// the row is `below` the view, else the top one. The scroll to the row moves the content the other way.
    fn left_row(self, now: Scrolled, below: bool) -> bool {
        [now.page - self.page, now.area - self.area].iter().any(|moved| if below { *moved > 0.5 } else { *moved < -0.5 })
    }
}

/// Where the highlighted row was in the window's last pass, to tell a resize that hides it from a scroll.
#[derive(Clone, Debug, Default)]
struct RowSeen {
    /// The window's size and the scroll in that pass, when it showed the row.
    shown: Option<(Vec2, Scrolled)>,
    /// How far the page's top is below the top of its view in this pass.
    page_top: f32,
    /// A resize hid the row at this scroll, below its view or above it: the next pass scrolls to the row again, unless
    /// the user scrolls away in it.
    hidden: Option<(Scrolled, bool)>,
    /// The row whose control takes the keyboard focus in the next pass that draws it. The window's own pages draw
    /// their rows out of view too, so the focus does not wait for the scroll.
    focus: Option<FocusAsk>,
}

/// A row whose control is to take the keyboard focus.
#[derive(Clone, Debug)]
struct FocusAsk {
    page: String,
    key: String,
    /// The pass before asked too, in a window that appeared in it.
    again: bool,
}

impl RowSeen {
    /// Whether the row `mark` names asks for the focus in this pass, where `opened` says that the focus is where the
    /// opening of a window put it. A dialog's first field takes the focus after the rows of its first pass are drawn,
    /// so the row asks again in the next pass, unless the user has moved the focus since.
    fn asks_focus(&mut self, mark: &Mark, opened: bool) -> bool {
        let Some(ask) = self.focus.take_if(|ask| ask.page == mark.page && ask.key == mark.key) else { return false };
        let asks = !ask.again || opened;
        if mark.opens {
            self.focus = Some(FocusAsk { again: true, ..ask });
        }
        asks
    }

    fn slot(ui: &Ui) -> egui::Id {
        sub(unique("preferences result row"), ui.ctx().viewport_id())
    }
}

/// Whether `ui` runs to be shown, not to be measured.
fn is_real(ui: &Ui) -> bool {
    !ui.is_sizing_pass() && ui.is_visible() && !measure::active(ui.ctx())
}

/// Notes where the page with the highlighted row starts in its view. Called at the page's top.
pub(super) fn note_page_top(ui: &Ui) {
    if is_real(ui) {
        let page_top = ui.cursor().min.y - ui.clip_rect().top();
        with_session(ui.ctx(), RowSeen::slot(ui), |seen: &mut RowSeen| seen.page_top = page_top);
    }
}

/// Draws the row `key` through `draw`, with the highlight around all of it when `mark` names it.
pub(super) fn show_marked<R>(ui: &mut Ui, mark: Option<&Mark>, key: &str, draw: impl FnOnce(&mut Ui) -> R) -> R {
    let Some(mark) = mark.filter(|mark| mark.key == key) else { return draw(ui) };
    let real = is_real(ui);
    let window = ui.ctx().content_rect().size();
    let slot = RowSeen::slot(ui);
    let area = -scrolled_down_around(ui).unwrap_or(0.0);
    let (scrolled, again) = if real {
        with_session(ui.ctx(), slot, |seen: &mut RowSeen| {
            let now = Scrolled { page: seen.page_top, area };
            (now, seen.hidden.take().is_some_and(|(was, below)| !was.left_row(now, below)))
        })
    } else {
        (Scrolled::default(), false)
    };
    // A contract scroll body ignores `scroll_to_rect`; a reveal mark at the row's top makes it glide there.
    Lazy::new(("result", key), 0.0).reveal(mark.reveal || again).mark(ui);
    let top = ui.cursor().min.y;
    let ctx = ui.ctx().clone();
    let (drawn, stops) = focus::stops_in(&ctx, || draw(ui));
    if !real {
        return drawn;
    }
    let opened = focus::focus_came_with_open(&ctx);
    if with_session(&ctx, slot, |seen: &mut RowSeen| seen.asks_focus(mark, opened))
        && let Some(control) = stops.first
    {
        focus::request(&ctx, control);
    }
    let bottom = ui.min_rect().bottom().max(top);
    let rect = Rect::from_x_y_ranges(ui.max_rect().x_range(), top..=bottom).intersect(ui.clip_rect());
    // A new system window can be larger in its first passes than the size it then takes. The scroll of those passes ends
    // where the larger window shows the row, so the next pass asks for it again when a resize hides the row. A row the
    // user scrolled away stays there, also when the window changes its size in the same pass or in the one before.
    let below = top >= ui.clip_rect().bottom();
    let hides = with_session(ui.ctx(), slot, |seen: &mut RowSeen| {
        let before = std::mem::replace(&mut seen.shown, rect.is_positive().then_some((window, scrolled)));
        let hides = !mark.reveal && !rect.is_positive() && before.is_some_and(|(size, was)| size != window && !was.left_row(scrolled, below));
        seen.hidden = hides.then_some((scrolled, below));
        hides
    });
    if hides {
        crate::runtime::frame::request_repaint(ui.ctx());
    }
    if rect.is_positive() {
        let to_global = ui.ctx().layer_transform_to_global(ui.layer_id()).unwrap_or_default();
        TargetMark::new(to_global * rect).id_salt("result mark").show_mark(ui);
    }
    drawn
}

/// A result's identity: the id of its page and its setting's key. A press kept while the results change activates the
/// same setting, or nothing when that setting no longer matches.
type ResultKey = (String, String);

/// The results by their labels, keyed by page and setting.
struct Results<'a>(&'a [search::Suggestion]);

impl Results<'_> {
    /// The result `key` names, if it is still among them.
    fn find(&self, key: &ResultKey) -> Option<&search::Suggestion> {
        self.0.iter().find(|result| result.page == key.0 && result.key == key.1)
    }
}

impl DisplayOrder<ResultKey> for Results<'_> {
    fn len(&self) -> usize {
        self.0.len()
    }

    fn key(&self, at: usize) -> ResultKey {
        (self.0[at].page.clone(), self.0[at].key.clone())
    }

    fn text(&self, at: usize) -> Option<std::borrow::Cow<'_, str>> {
        Some(std::borrow::Cow::Borrowed(self.0[at].label.as_str()))
    }
}

impl ItemSource<ResultKey> for Results<'_> {}

/// The results panel under the search field `field`, open for the text it was opened with: every matching setting with
/// its description. The list takes the key focus; Up and Down move through it, and Enter or a click picks a setting
/// ([`PreferencesState::pick_result`]). Escape or a press outside closes the panel alone, and Escape gives the focus
/// back to the field. An edit of the text closes it.
pub(super) fn show<H: PreferencesModel + ?Sized>(ui: &mut Ui, field: &Response, host: &H, state: &mut PreferencesState, words: &PreferencesWords) {
    let typed = state.search.trim().to_owned();
    if state.results.as_ref().is_some_and(|text| *text != typed) {
        state.results = None;
    }
    if state.results.is_none() {
        return;
    }
    let env = Env::of(ui);
    let collator = env.collator();
    let results = search::results(&host.pages(), &Matcher::new(&env.folder(), &typed), |a, b| collator.compare(a, b));
    let title = Label::from(words.results_for.fill(&[("text", &typed)]));
    let wide = LeastWidth::Points(field.rect.width().round().clamp(0.0, f32::from(u16::MAX)) as u16);
    // The field toggles nothing on a click, so a press back into it closes the panel here.
    let mut open = !field.is_pointer_button_down_on();
    let mut picked = None;
    Popover::new(title.clone(), Bind::bound(&mut open))
        .collection_body()
        .opened_by(field)
        .overlay(|overlay| overlay.most_width(wide).fit(OverlayFit::ContentCapped(PANEL_SHARE)))
        .header(|ui, _| {
            Text::new(title.clone()).role(TypeRole::BodyStrong).show(ui);
        })
        .show(ui, |ui, _| {
            // No selection: the list would keep it, and the next search would open on the last search's row.
            let list = List::<ResultKey>::new(title.clone())
                .select(SelectMode::None)
                .activate(ActivateOn::Click)
                .lead_on_open(LeadOnOpen::First)
                .reset_scroll_on_open(true);
            let shown_results = Results(&results);
            let shown = list.show_items(ui, &shown_results, &mut |at, _| {
                let Some(result) = shown_results.find(at) else { return ListRow::new(Label::Empty) };
                let row = ListRow::new(result.label.clone());
                match &result.description {
                    Some(text) => row.lines(text.clone()).line_limit(DESCRIPTION_LINES),
                    None => row,
                }
            });
            for event in shown.events {
                if let CollectionEvent::Activate(at) = event {
                    picked = Some(at);
                }
            }
        });
    if !open {
        state.results = None;
    }
    let found = Results(&results);
    if let Some(result) = picked.and_then(|key| found.find(&key)) {
        state.pick_result(&result.page, &result.key);
        state.located = state.located.take().map(Located::in_session);
        crate::runtime::frame::request_repaint(ui.ctx());
    }
}
