//! The Problems view: the contrast pairs the subject theme falls short on in the shown appearance (the context bar sets
//! the look), current as soon as the draft is. Standard contrast reports pairs as warnings (below their minimum); High
//! contrast must meet every minimum, so its pairs are errors. A selected pair can be pinned to the nearest passing colour
//! in the shown layer.

use super::chip::pair;
use super::editing::{ReadOnly, Refusal, refusal_help};
use super::fix_contrast::{self, fix_edit, fixes_for};
use super::scope::Scope;
use super::selection::{ContrastPair, Selection as Picked};
use super::session::SessionEdit;
use super::subject::{ModeExplained, ThemeSubject};
use super::uses::PlaceCounts;
use super::words::{FIX, SHOW_IN_PREVIEW};
use craft_behavior::{IconId, Selection, SelectionChange};
use craft_theme::edit::Key;
use craft_theme::{
    AppId, AppSizes, Appearance, ColorToken, Contrast, ContrastCheck, Explained, Mode, Size, TextSize, ThemeDef, Variants, explain_sized,
};
use craft_ui::buttons::{Button, IconButton};
use craft_ui::contract::{
    Bind, CollectionEvent, Pattern, Props as _, Show as _, ShowCollection as _, ShowContainer as _, Tracked, WordSetCx as _, clicked,
};
use craft_ui::display::{Shade, Text};
use craft_ui::form::Help;
use craft_ui::layout_components::Stack;
use craft_ui::list::{Finding, Findings, FindingsList, FindingsWords, Severity, ThumbSize};
use craft_ui::runtime::env::Label;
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

/// What the Problems view reports in one pass.
#[derive(Debug, Default)]
#[non_exhaustive]
pub struct ProblemsOutput {
    /// The pair to select and show in the browser.
    pub picked: Option<Picked>,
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

    /// The modes it fails in as words: `light dark`.
    pub fn modes(&self) -> String {
        self.checks.iter().map(|(mode, _)| crate::code::Mark::of_mode(*mode).word()).collect::<Vec<_>>().join(" ")
    }

    /// The pair as the report shows it: `fg / bg  3.9 < 4.5  modes  places`.
    pub fn words(&self, places: Option<u32>) -> String {
        let at = places.map_or(String::new(), |places| format!("  {places}"));
        format!("{} / {}  {:.1} < {:.1}  {}{at}", self.fg.path(), self.bg.path(), self.ratio(), self.minimum(), self.modes())
    }

    /// The pair as the row's text: `fg / bg  3.9 < 4.5  places`; the row marks the modes with icons.
    fn row_text(&self, places: Option<u32>) -> String {
        let at = places.map_or(String::new(), |places| format!("  {places}"));
        format!("{} / {}  {:.1} < {:.1}{at}", self.fg.path(), self.bg.path(), self.ratio(), self.minimum())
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
            groups.iter().enumerate().map(|(at, group)| Finding::new(at as u64, severity, group.row_text(places.get(group.fg)))).collect();
        let editable = read_only.is_none();
        Stack::new().fill().show(ui, |ui, cx| {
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
                    let mut row = findings[at].row(&icx.words::<FindingsWords>());
                    for (mode, _) in &group.checks {
                        let mark = crate::code::Mark::of_mode(*mode);
                        row = row.trailing_icon(mark.icon(), Label::from(mark.word()));
                    }
                    let row = row.thumb(
                        ThumbSize::Small,
                        pair(views[0].explained.resolved.tokens.color(group.fg), views[0].explained.resolved.tokens.color(group.bg)),
                    );
                    let show = IconButton::new(IconId::new(crate::code::Mark::Seen.icon_name()))
                        .label(format!("{SHOW_IN_PREVIEW}: {}", group.fg.path()))
                        .tooltip(SHOW_IN_PREVIEW)
                        .id_salt(("show", at));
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

/// The modes a theme has.
fn modes(variants: Variants) -> &'static [Mode] {
    match variants {
        Variants::Both => &[Mode::Light, Mode::Dark],
        Variants::LightOnly => &[Mode::Light],
        Variants::DarkOnly => &[Mode::Dark],
    }
}
