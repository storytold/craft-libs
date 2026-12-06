//! The Problems view: the contrast pairs the subject theme falls short on, and a table of every appearance.
//!
//! The list is the explanation's warnings for the shown appearance, current as soon as the draft is. The table has one
//! row per appearance of the theme (the theme itself and each app section, by mode, contrast and size); each row's
//! count comes from its own background job ([`craft_theme::report::appearance_report`]) keyed by the draft and the
//! appearance, so a newer draft drops the older jobs. Standard contrast reports pairs as warnings (below their
//! minimum); High contrast must meet every minimum, so its pairs are errors. Selecting a row asks the host to show that
//! appearance. A selected pair can be pinned to the nearest passing colour in the shown layer.

use super::chip::pair;
use super::editing::{EditLayer, ReadOnly, Refusal, refusal_help};
use super::session::SessionEdit;
use super::subject::{Pick, ThemeSubject};
use super::words::{NEAREST_PASSING, appearance_words, count_words};
use craft_behavior::{Selection, SelectionChange, keyed};
use craft_theme::edit::{Edit, Key};
use craft_theme::report::appearance_report;
use craft_theme::{AppId, Appearance, ColorToken, Contrast, ContrastCheck, Explained, Mode, Size, ThemeDef, Variants, ensure_contrast};
use craft_ui::buttons::Button;
use craft_ui::contract::{
    Bind, CollectionEvent, Job, MemoKey, Pattern, Pending, Props as _, SelectMode, Show as _, ShowCollection as _, ShowContainer as _, Tracked,
    WordSetCx as _, clicked,
};
use craft_ui::display::{Shade, Text};
use craft_ui::form::Help;
use craft_ui::layout_components::Stack;
use craft_ui::list::{Finding, Findings, FindingsList, FindingsSummary, FindingsWords, List, ListRow, Severity, ThumbSize};
use craft_ui::runtime::memory::Remember as _;
use craft_ui::style::TypeRole;
use egui::Ui;
use std::cell::RefCell;
use std::sync::Arc;

/// The row selected, by its pair so that it survives a new report.
#[derive(Clone, Default)]
struct Session {
    selected: Option<(ColorToken, ColorToken)>,
}

/// An appearance the table asked the host to show.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ShownAppearance {
    /// The mode.
    pub mode: Mode,
    /// The contrast.
    pub contrast: Contrast,
    /// The size.
    pub size: Size,
    /// The app section, `None` for the theme itself.
    pub app: Option<AppId>,
}

/// What the Problems view reports in one pass.
#[derive(Debug, Default)]
#[non_exhaustive]
pub struct ProblemsOutput {
    /// The token to show in the browser.
    pub picked: Option<Pick>,
    /// The appearance the user picked in the table.
    pub appearance: Option<ShownAppearance>,
    /// The edits of the fix button.
    pub edits: Vec<SessionEdit>,
}

/// The pairs below their minimum in the shown appearance, a table of the appearances with their counts, and the list of
/// pairs. Selecting or activating a pair reports its foreground token. A count reads "Checking…" until its job has
/// finished.
#[derive(Pattern)]
pub struct Problems<'a> {
    explained: &'a Explained,
    theme: &'a Tracked<Arc<ThemeDef>>,
    appearance: Appearance,
    app: Option<&'a AppId>,
    read_only: Option<ReadOnly>,
    refused: Option<&'a Refusal>,
}

impl<'a> Problems<'a> {
    /// The problems of `subject`, with the warnings and colours of `explained`, its explanation.
    pub fn new(explained: &'a Explained, subject: &ThemeSubject<'a>) -> Self {
        Problems { explained, theme: subject.theme, appearance: subject.appearance, app: subject.app, read_only: None, refused: None }
    }

    /// The session is read-only: the fix button is disabled.
    #[must_use]
    pub fn read_only(mut self, read_only: Option<ReadOnly>) -> Self {
        self.read_only = read_only;
        self
    }

    /// The refusal of the last edit, shown under the fix button when it is the fix's.
    #[must_use]
    pub fn refused(mut self, refused: Option<&'a Refusal>) -> Self {
        self.refused = refused;
        self
    }

    /// Shows the view across the room offered.
    pub fn show(self, ui: &mut Ui) -> ProblemsOutput {
        let Problems { explained, theme, appearance, app, read_only, refused } = self;
        let out = RefCell::new(ProblemsOutput::default());
        let warnings = explained.resolved.warnings.as_slice();
        let severity = if appearance.contrast == Contrast::High { Severity::Error } else { Severity::Warning };
        let findings: Vec<Finding> = warnings
            .iter()
            .enumerate()
            .map(|(at, check)| {
                Finding::new(at as u64, severity, format!("{} on {}", check.fg.path(), check.bg.path()))
                    .detail(format!("{:.1} of {:.1}", check.ratio, check.minimum))
            })
            .collect();
        let cells = cells_of(theme);
        Stack::new()
            .fill()
            .header(|ui, cx| {
                let counts: Vec<Option<usize>> = cells
                    .iter()
                    .map(|cell| {
                        let (swept, app) = (Arc::clone(&**theme), cell.app.clone());
                        let (mode, contrast, size) = (cell.mode, cell.contrast, cell.size);
                        let key = MemoKey::of(&(theme, appearance_words(cell.app.as_ref(), mode, contrast, size)));
                        match cx.pending(key, move || {
                            Job::new(move |_, _| Ok::<_, ()>(Arc::new(appearance_report(&swept, app.as_ref(), mode, contrast, size).warnings.len())))
                        }) {
                            Pending::Ready(count) => Some(**count),
                            _ => None,
                        }
                    })
                    .collect();
                let shown = cells.iter().position(|cell| cell.is(appearance, app));
                let mut selection = shown.map_or_else(Selection::default, |at| Selection::single(at as u64));
                let rows: Vec<u64> = (0..cells.len() as u64).collect();
                let source = keyed(&rows, |at: &u64| *at);
                let events = List::<u64>::new("Appearances")
                    .select(SelectMode::Single)
                    .natural_height(true)
                    .selection(Bind::bound(&mut selection))
                    .show_items(ui, &source, &mut |key, _| {
                        let at = *key as usize;
                        let cell = &cells[at];
                        ListRow::new(appearance_words(cell.app.as_ref(), cell.mode, cell.contrast, cell.size))
                            .trailing(count_words(counts[at], cell.contrast))
                    })
                    .events;
                for event in events {
                    if let CollectionEvent::Selection { change: SelectionChange::Set(keys), .. } = event {
                        if let Some(cell) = keys.last().and_then(|key| cells.get(*key as usize)).filter(|cell| !cell.is(appearance, app)) {
                            out.borrow_mut().appearance =
                                Some(ShownAppearance { mode: cell.mode, contrast: cell.contrast, size: cell.size, app: cell.app.clone() });
                        }
                    }
                }
                FindingsSummary::new(&findings).show(ui);
                let selected = cx.memory::<Session>().selected;
                let failing = selected.and_then(|chosen| warnings.iter().find(|check| (check.fg, check.bg) == chosen));
                let fix = Button::new(NEAREST_PASSING).enabled(failing.is_some() && read_only.is_none()).show(ui);
                if let (true, Some(check)) = (clicked(&fix), failing) {
                    out.borrow_mut().edits.push(nearest_passing(theme, explained, appearance, app, check));
                }
                if let Some(Help::Status(_, message)) = refusal_help(refused, &theme.id, |key| matches!(key, Key::Pin(..))) {
                    Text::new(message).role(TypeRole::Caption).shade(Shade::Muted).show(ui);
                }
            })
            .show(ui, |ui, cx| {
                let session = cx.memory::<Session>();
                let at = session.selected.and_then(|chosen| warnings.iter().position(|check| (check.fg, check.bg) == chosen));
                let mut selection = at.map_or_else(Selection::default, |at| Selection::single(at as u64));
                let source = Findings::new(&findings);
                let events = FindingsList::new("Contrast problems")
                    .selection(Bind::bound(&mut selection))
                    .show_items(ui, &source, &mut |key, icx| {
                        let at = *key as usize;
                        let row = findings[at].row(&icx.words::<FindingsWords>());
                        match warnings.get(at) {
                            Some(check) => row
                                .thumb(ThumbSize::Small, pair(explained.resolved.tokens.color(check.fg), explained.resolved.tokens.color(check.bg))),
                            None => row,
                        }
                    })
                    .events;
                for event in events {
                    let key = match event {
                        CollectionEvent::Selection { change: SelectionChange::Set(keys), .. } => keys.last().copied(),
                        CollectionEvent::Activate(key) => Some(key),
                        _ => None,
                    };
                    if let Some(check) = key.and_then(|key| warnings.get(key as usize)) {
                        cx.memory::<Session>().selected = Some((check.fg, check.bg));
                        out.borrow_mut().picked = Some(Pick::Token(check.fg));
                    }
                }
            });
        out.into_inner()
    }
}

/// The edit that pins the foreground of `check` to the nearest colour that passes, in the layer the shown appearance
/// writes: one undo step.
fn nearest_passing(theme: &ThemeDef, explained: &Explained, appearance: Appearance, app: Option<&AppId>, check: &ContrastCheck) -> SessionEdit {
    let layer = EditLayer::of(theme, appearance, app);
    let tokens = &explained.resolved.tokens;
    let color = ensure_contrast(tokens.color(check.fg).with_alpha(255), tokens.color(check.bg).with_alpha(255), check.minimum);
    SessionEdit::set(Edit::SetPin { slot: layer.slot, mode: layer.mode, token: check.fg, color }, NEAREST_PASSING)
}

/// One row of the table: an appearance of the theme or of one of its app sections.
struct Cell {
    app: Option<AppId>,
    mode: Mode,
    contrast: Contrast,
    size: Size,
}

impl Cell {
    fn is(&self, appearance: Appearance, app: Option<&AppId>) -> bool {
        self.mode == appearance.mode && self.contrast == appearance.contrast && self.size == appearance.size && self.app.as_ref() == app
    }
}

/// The appearances of `theme`: the theme itself, then each app; within each the modes it has, then contrast, then size.
fn cells_of(theme: &ThemeDef) -> Vec<Cell> {
    let mut cells = Vec::new();
    for app in std::iter::once(None).chain(theme.apps.keys().map(Some)) {
        for &mode in modes(theme.variants) {
            for contrast in [Contrast::Standard, Contrast::High] {
                for size in [Size::Compact, Size::Comfortable] {
                    cells.push(Cell { app: app.cloned(), mode, contrast, size });
                }
            }
        }
    }
    cells
}

/// The modes a theme has.
fn modes(variants: Variants) -> &'static [Mode] {
    match variants {
        Variants::Both => &[Mode::Light, Mode::Dark],
        Variants::LightOnly => &[Mode::Light],
        Variants::DarkOnly => &[Mode::Dark],
    }
}
