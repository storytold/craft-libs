//! The Problems view: the contrast pairs the subject theme falls short on.
//!
//! The list is the explanation's warnings for the shown appearance, current as soon as the draft is. The count line of
//! each mode comes from the sweep ([`craft_theme::report::contrast_report`]), which resolves the theme for every mode,
//! contrast and size: a background job keyed by the draft, so a newer draft drops the older job. Standard contrast
//! reports pairs as warnings (below their minimum); High contrast must meet every minimum, so its pairs are errors.

use super::chip::pair;
use super::subject::{Pick, ThemeSubject};
use super::words::{checking, summary};
use craft_behavior::{Selection, SelectionChange};
use craft_theme::report::{ContrastReport, contrast_report};
use craft_theme::{Appearance, ColorToken, Contrast, ContrastCheck, Explained, Mode, ThemeDef, Variants};
use craft_ui::contract::{
    Bind, CollectionEvent, Job, MemoKey, Pattern, Pending, Show as _, ShowCollection as _, ShowContainer as _, Tracked, WordSetCx as _,
};
use craft_ui::display::{Shade, Text};
use craft_ui::layout_components::Stack;
use craft_ui::list::{Finding, Findings, FindingsList, FindingsSummary, FindingsWords, Severity, ThumbSize};
use craft_ui::runtime::memory::Remember as _;
use craft_ui::style::TypeRole;
use egui::Ui;
use std::sync::Arc;

/// The row selected, by its pair so that it survives a new report.
#[derive(Clone, Default)]
struct Session {
    selected: Option<(ColorToken, ColorToken)>,
}

/// What the Problems view reports: the foreground token of the pair the user selected or activated in this pass.
#[derive(Debug, Default)]
#[non_exhaustive]
pub struct ProblemsOutput {
    /// The token to show in the browser.
    pub picked: Option<Pick>,
}

/// The pairs below their minimum in the shown appearance, with a count line per mode of the theme and the list of
/// pairs. Selecting or activating a pair reports its foreground token. A count line reads "checking" until the sweep of
/// the shown draft has finished.
#[derive(Pattern)]
pub struct Problems<'a> {
    explained: &'a Explained,
    theme: &'a Tracked<Arc<ThemeDef>>,
    appearance: Appearance,
}

impl<'a> Problems<'a> {
    /// The problems of `subject`, with the warnings and colours of `explained`, its explanation.
    pub fn new(explained: &'a Explained, subject: &ThemeSubject<'a>) -> Self {
        Problems { explained, theme: subject.theme, appearance: subject.appearance }
    }

    /// Shows the view across the room offered.
    pub fn show(self, ui: &mut Ui) -> ProblemsOutput {
        let Problems { explained, theme, appearance } = self;
        let mut out = ProblemsOutput::default();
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
        Stack::new()
            .fill()
            .header(|ui, cx| {
                let swept = Arc::clone(&**theme);
                let report = match cx.pending(MemoKey::of(&theme), move || Job::new(move |_, _| Ok::<_, ()>(Arc::new(contrast_report(&swept))))) {
                    Pending::Ready(report) => Some(Arc::clone(report)),
                    _ => None,
                };
                for &mode in modes(theme.variants) {
                    let line = match &report {
                        Some(report) => summary(mode, appearance.contrast, warnings_of(report, mode, appearance).len()),
                        None => checking(mode),
                    };
                    Text::new(line).role(TypeRole::Caption).shade(Shade::Muted).show(ui);
                }
                FindingsSummary::new(&findings).show(ui);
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
                            Some(check) => row.thumb(
                                ThumbSize::Small,
                                pair(explained.resolved.tokens.color(check.fg), explained.resolved.tokens.color(check.bg)),
                            ),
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
                        out.picked = Some(Pick::Token(check.fg));
                    }
                }
            });
        out
    }
}

/// The warnings of `report` for `mode` at the contrast and size of `appearance`.
fn warnings_of(report: &ContrastReport, mode: Mode, appearance: Appearance) -> &[ContrastCheck] {
    report.for_appearance(None, mode, appearance.contrast, appearance.size).map_or(&[], |found| found.warnings.as_slice())
}

/// The modes a theme has.
fn modes(variants: Variants) -> &'static [Mode] {
    match variants {
        Variants::Both => &[Mode::Light, Mode::Dark],
        Variants::LightOnly => &[Mode::Light],
        Variants::DarkOnly => &[Mode::Dark],
    }
}
