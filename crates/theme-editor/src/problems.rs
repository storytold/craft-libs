//! The Problems view: the contrast pairs the subject theme falls short on, and a table of every appearance.
//!
//! The list is the explanation's warnings for the shown appearance, current as soon as the draft is. The table has one
//! row per appearance of the theme (the theme itself and each app section, by mode, contrast and size); each row's
//! count comes from its own background job ([`craft_theme::report::appearance_report`]) keyed by the draft and the
//! appearance, so a newer draft drops the older jobs. Standard contrast reports pairs as warnings (below their
//! minimum); High contrast must meet every minimum, so its pairs are errors. Selecting a row asks the host to show that
//! appearance. A selected pair can be pinned to the nearest passing colour in the shown layer.

use super::chip::pair;
use super::editing::{ReadOnly, Refusal, refusal_help};
use super::fix_contrast::{self, fix_edit, fixes_for};
use super::scope::Scope;
use super::selection::{ContrastPair, Selection as Picked};
use super::session::SessionEdit;
use super::subject::{ModeExplained, ThemeSubject};
use super::uses::PlaceCounts;
use super::words::{FIX, SHOW_IN_PREVIEW, appearance_words, count_words};
use craft_behavior::{Selection, SelectionChange, keyed};
use craft_theme::edit::Key;
use craft_theme::report::appearance_report;
use craft_theme::{
    AppId, AppSizes, Appearance, ColorToken, Contrast, ContrastCheck, Explained, Mode, Size, TextSize, ThemeDef, Variants, explain_sized,
};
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
    /// The pair to select and show in the browser.
    pub picked: Option<Picked>,
    /// The appearance the user picked in the table.
    pub appearance: Option<ShownAppearance>,
    /// The pair whose places the preview shows and marks.
    pub show: Option<ContrastPair>,
    /// The edits of the fix buttons and the Fix Contrast dialog.
    pub edits: Vec<SessionEdit>,
    /// The Fix Contrast dialog closed in this pass.
    pub fix_closed: bool,
}

/// One failing pair across the theme's modes: the same foreground on the same background, in each mode that falls short.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct IssueGroup {
    /// The foreground role.
    pub fg: ColorToken,
    /// The background role.
    pub bg: ColorToken,
    /// The check in each mode the pair fails in.
    pub checks: Vec<(Mode, ContrastCheck)>,
}

impl IssueGroup {
    /// The lowest ratio over the modes.
    pub fn ratio(&self) -> f64 {
        self.checks.iter().map(|(_, check)| check.ratio).fold(f64::INFINITY, f64::min)
    }

    /// The highest minimum over the modes.
    pub fn minimum(&self) -> f64 {
        self.checks.iter().map(|(_, check)| check.minimum).fold(0.0, f64::max)
    }

    /// The modes it fails in as glyphs.
    pub fn modes(&self) -> String {
        self.checks.iter().map(|(mode, _)| if *mode == Mode::Light { "\u{2600}" } else { "\u{263E}" }).collect()
    }

    /// The pair as the row shows it: `fg / bg  3.9 < 4.5  modes  places`.
    pub fn words(&self, places: Option<u32>) -> String {
        let at = places.map_or(String::new(), |places| format!("  {places}"));
        format!("{} / {}  {:.1} < {:.1}  {}{at}", self.fg.path(), self.bg.path(), self.ratio(), self.minimum(), self.modes())
    }

    /// The pair as a selection.
    pub fn pair(&self) -> ContrastPair {
        ContrastPair { fg: self.fg, bg: self.bg }
    }
}

/// The failing pairs of the modes `views` explain, each pair once with the modes it fails in.
pub fn issue_groups(views: &[Arc<ModeExplained>]) -> Vec<IssueGroup> {
    group_checks(views.iter().map(|view| (view.mode, view.explained.resolved.warnings.as_slice())))
}

/// The checks of each mode grouped by pair.
fn group_checks<'a>(modes: impl Iterator<Item = (Mode, &'a [ContrastCheck])>) -> Vec<IssueGroup> {
    let mut groups: Vec<IssueGroup> = Vec::new();
    for (mode, checks) in modes {
        for check in checks {
            match groups.iter_mut().find(|group| (group.fg, group.bg) == (check.fg, check.bg)) {
                Some(group) => group.checks.push((mode, *check)),
                None => groups.push(IssueGroup { fg: check.fg, bg: check.bg, checks: vec![(mode, *check)] }),
            }
        }
    }
    groups
}

/// The failing pairs of `theme` in every mode it has at `contrast`, one line each: what Copy Report puts on the
/// clipboard.
pub(crate) fn report(theme: &ThemeDef, app: Option<&AppId>, sizes: &AppSizes, contrast: Contrast) -> String {
    let explained: Vec<(Mode, Explained)> = modes(theme.variants)
        .iter()
        .map(|&mode| {
            let appearance = Appearance { mode, contrast, size: Size::default(), text_size: TextSize::default(), reduced_motion: false };
            (mode, explain_sized(theme, appearance, app, sizes))
        })
        .collect();
    let groups = group_checks(explained.iter().map(|(mode, explained)| (*mode, explained.resolved.warnings.as_slice())));
    groups.iter().map(|group| group.words(None)).collect::<Vec<_>>().join("\n")
}

/// The pairs below their minimum in every mode of the theme, grouped by pair, a table of the appearances with their
/// counts, and the Fix Contrast dialog while it is open. Selecting a pair reports its foreground token; a pair's
/// buttons show its places in the preview and pin its foreground to the nearest passing colour in each mode it fails.
#[derive(Pattern)]
pub struct Problems<'a> {
    views: &'a [Arc<ModeExplained>],
    theme: &'a Tracked<Arc<ThemeDef>>,
    subject: ThemeSubject<'a>,
    appearance: Appearance,
    app: Option<&'a AppId>,
    read_only: Option<ReadOnly>,
    refused: Option<&'a Refusal>,
    fix_open: bool,
    places: PlaceCounts,
}

impl<'a> Problems<'a> {
    /// The problems of `subject`, with the modes `views` explain.
    pub fn new(views: &'a [Arc<ModeExplained>], subject: &ThemeSubject<'a>) -> Self {
        Problems {
            views,
            theme: subject.theme,
            subject: *subject,
            appearance: subject.appearance,
            app: subject.app,
            read_only: None,
            refused: None,
            fix_open: false,
            places: PlaceCounts::default(),
        }
    }

    /// The session is read-only: the fix buttons are disabled.
    #[must_use]
    pub fn read_only(mut self, read_only: Option<ReadOnly>) -> Self {
        self.read_only = read_only;
        self
    }

    /// The refusal of the last edit, shown under the list when it is the fix's.
    #[must_use]
    pub fn refused(mut self, refused: Option<&'a Refusal>) -> Self {
        self.refused = refused;
        self
    }

    /// The places each role shows in, which the rows list after the modes.
    #[must_use]
    pub fn places(mut self, places: PlaceCounts) -> Self {
        self.places = places;
        self
    }

    /// Whether the Fix Contrast dialog is open.
    #[must_use]
    pub fn fix_open(mut self, open: bool) -> Self {
        self.fix_open = open;
        self
    }

    /// Shows the view across the room offered.
    pub fn show(self, ui: &mut Ui) -> ProblemsOutput {
        let Problems { views, theme, subject, appearance, app, read_only, refused, fix_open, places } = self;
        let out = RefCell::new(ProblemsOutput::default());
        let groups = issue_groups(views);
        let severity = if appearance.contrast == Contrast::High { Severity::Error } else { Severity::Warning };
        let findings: Vec<Finding> =
            groups.iter().enumerate().map(|(at, group)| Finding::new(at as u64, severity, group.words(places.get(group.fg)))).collect();
        let editable = read_only.is_none();
        let cells = cells_of(theme);
        Stack::new().fill().show(ui, |ui, cx| {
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
            let session = cx.memory::<Session>();
            let at = session.selected.and_then(|chosen| groups.iter().position(|group| (group.fg, group.bg) == chosen));
            let mut selection = at.map_or_else(Selection::default, |at| Selection::single(at as u64));
            let source = Findings::new(&findings);
            let (shows, fixes) = (RefCell::new(None), RefCell::new(None));
            let (shows_ref, fixes_ref) = (&shows, &fixes);
            let events = FindingsList::new("Contrast problems")
                .selection(Bind::bound(&mut selection))
                .show_items(ui, &source, &mut |key, icx| {
                    let at = *key as usize;
                    let group = &groups[at];
                    let row = findings[at].row(&icx.words::<FindingsWords>());
                    let row = row.thumb(
                        ThumbSize::Small,
                        pair(views[0].explained.resolved.tokens.color(group.fg), views[0].explained.resolved.tokens.color(group.bg)),
                    );
                    let show = Button::new(format!("{SHOW_IN_PREVIEW}: {}", group.fg.path())).painted("\u{25CE}").id_salt(("show", at));
                    let fix =
                        Button::new(format!("{FIX} {} / {}", group.fg.path(), group.bg.path())).painted(FIX).enabled(editable).id_salt(("fix", at));
                    row.optional_field(show, move |response| {
                        if clicked(&response) {
                            *shows_ref.borrow_mut() = Some(at);
                        }
                    })
                    .trailing_field(fix, move |response| {
                        if clicked(&response) {
                            *fixes_ref.borrow_mut() = Some(at);
                        }
                    })
                })
                .events;
            for event in events {
                let key = match event {
                    CollectionEvent::Selection { change: SelectionChange::Set(keys), .. } => keys.last().copied(),
                    CollectionEvent::Activate(key) => Some(key),
                    _ => None,
                };
                if let Some(group) = key.and_then(|key| groups.get(key as usize)) {
                    cx.memory::<Session>().selected = Some((group.fg, group.bg));
                    out.borrow_mut().picked = Some(Picked::Issue(group.pair()));
                }
            }
            if let Some(group) = shows.into_inner().and_then(|at| groups.get(at)) {
                cx.memory::<Session>().selected = Some((group.fg, group.bg));
                let mut out = out.borrow_mut();
                out.picked = Some(Picked::Issue(group.pair()));
                out.show = Some(group.pair());
            }
            if let Some(group) = fixes.into_inner().and_then(|at| groups.get(at)) {
                let scope = Scope::new(app.cloned(), appearance.contrast);
                let fixes = fixes_for(views, std::slice::from_ref(group));
                out.borrow_mut().edits.push(fix_edit(theme, &scope, &fixes, FIX));
            }
            if let Some(Help::Status(_, message)) = refusal_help(refused, |key| matches!(key, Key::Pin(..))) {
                Text::new(message).role(TypeRole::Caption).shade(Shade::Muted).show(ui);
            }
            if fix_open {
                let scope = Scope::new(app.cloned(), appearance.contrast);
                let answer = fix_contrast::show(ui, cx, &subject, views, &groups, &scope, editable);
                if answer.closed {
                    out.borrow_mut().fix_closed = true;
                }
                out.borrow_mut().edits.extend(answer.edit);
            }
        });
        out.into_inner()
    }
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
