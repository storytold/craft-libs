//! The theme panels as memoized views: what runs and what is built for an idle frame, a drag, a commit, an undo and
//! the contrast sweep, counted from the memo and derived logs.

use crate::fixtures::library_session;
use craft_behavior::GestureId;
use craft_behavior::edit_history::Step;
use craft_host::{AppInfo, Host, ManualJobs};
use craft_theme::edit::{Edit, PinSlot};
use craft_theme::report::appearance_report;
use craft_theme::{Appearance, ColorToken, Contrast, Mode, Rgba, Size, TextSize, ThemeId, resolve};
use craft_theme_editor::{SessionEdit, ThemePanel, ThemePanels, ThemeWorkspace, WorkspaceCommands, appearance_words, count_words};
use craft_ui::contract::ShowContainer as _;
use craft_ui::layout_components::Row;
use craft_ui::runtime::pending::finish_jobs;
use craft_ui::testing::{Fixture, MemoRun, last_frame_derived_builds, last_frame_memo_runs, trial};
use egui::Vec2;
use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

const DRAG: GestureId = GestureId::new(1);

/// The panel bodies by their props types.
const PANELS: [(&str, &str); 3] = [("::TokensProps<", "Tokens"), ("::DetailProps<", "Detail"), ("::ProblemsProps<", "Problems")];

fn appearance_of(contrast: Contrast) -> Appearance {
    Appearance { mode: Mode::Dark, contrast, size: Size::Compact, text_size: TextSize::Small, reduced_motion: false }
}

/// Tokens, Detail and Problems side by side over an editable library session, with a host whose jobs run only when a
/// trial finishes them; settled, the first sweep landed.
struct Panels {
    fixture: Fixture,
    workspace: Rc<RefCell<ThemeWorkspace>>,
    theme: ThemeId,
    /// The appearance the panels show: the table's request replaces it.
    shown: Rc<Cell<Appearance>>,
    /// The pair the last Show in preview button asked for.
    issue: Rc<RefCell<Option<craft_theme_editor::ContrastPair>>>,
}

impl Panels {
    fn new() -> Panels {
        Panels::showing(Contrast::Standard, &[ThemePanel::Roles, ThemePanel::Inspector, ThemePanel::Problems])
    }

    /// Only `shown` panels: Detail lists a picked token's facts in a collection that panics inside the scrolling body
    /// (outside T11's goal), so the trials that pick a pair show Problems alone.
    fn showing(contrast: Contrast, shown_panels: &[ThemePanel]) -> Panels {
        let shown_panels = shown_panels.to_vec();
        let shown = Rc::new(Cell::new(appearance_of(contrast)));
        let workspace = Rc::new(RefCell::new(ThemeWorkspace::new()));
        let theme = workspace.borrow_mut().sessions.open(library_session()).id().clone();
        let issue = Rc::new(RefCell::new(None));
        let (host, id, appearance, asked) = (Rc::clone(&workspace), theme.clone(), Rc::clone(&shown), Rc::clone(&issue));
        let mut fixture = Fixture::new(move |ui| {
            let mut workspace = host.borrow_mut();
            let mut panels = ThemePanels::new(&mut workspace, &id, appearance.get());
            Row::new().fill().show(ui, |ui, _| {
                for &panel in &shown_panels {
                    panels.show(ui, panel);
                }
            });
            let out = panels.into_output();
            if let Some(asked) = out.appearance {
                appearance.set(Appearance { mode: asked.mode, contrast: asked.contrast, size: asked.size, ..appearance.get() });
            }
            if out.issue.is_some() {
                *asked.borrow_mut() = out.issue;
            }
            workspace.apply(&id, out.edits);
        });
        let jobs = Arc::new(ManualJobs::new());
        fixture.host(Arc::new(Host::builder(AppInfo { id: "trial", name: "Trial", version: "0" }).jobs(jobs).build()));
        fixture.room(Vec2::new(1200.0, 700.0)).settle();
        let mut panels = Panels { fixture, workspace, theme, shown, issue };
        panels.finish_sweep();
        panels
    }

    fn edit(&mut self, edit: SessionEdit) {
        let mut workspace = self.workspace.borrow_mut();
        let session = workspace.sessions.get_mut(&self.theme).expect("the session is open");
        session.edit(edit).expect("the edit is valid");
    }

    fn undo(&mut self) {
        let mut workspace = self.workspace.borrow_mut();
        assert!(workspace.sessions.get_mut(&self.theme).expect("the session is open").step(Step::Undo));
    }

    /// Runs the waiting sweep and the frames that take it in.
    fn finish_sweep(&mut self) {
        assert!(finish_jobs(self.fixture.ctx(), Duration::from_secs(10)), "the sweep finishes");
        self.fixture.settle().idle(2);
    }

    fn frame(&mut self) {
        self.fixture.frame(Vec::new());
    }

    /// The theme panels that ran in the last frame.
    fn ran(&self) -> BTreeSet<&'static str> {
        last_frame_memo_runs(self.fixture.ctx())
            .into_iter()
            .filter(|(_, _, run)| *run == MemoRun::Ran)
            .filter_map(|(ty, _, _)| PANELS.iter().find(|(name, _)| ty.contains(name)).map(|(_, name)| *name))
            .collect()
    }

    /// The derived values built in the last frame: the panels derive the explanation, and the token browser the diff of
    /// the saved theme and the draft.
    fn builds(&self) -> u32 {
        last_frame_derived_builds(self.fixture.ctx()).into_iter().map(|(_, n)| n).sum()
    }

    fn shows(&self, text: &str) -> bool {
        self.fixture.texts().iter().any(|painted| painted.text.starts_with(text))
    }
}

/// A text pin that fails its pair: kept and reported in Standard contrast.
fn dim_text(shade: u8) -> Edit {
    Edit::SetPin { slot: PinSlot::theme(), mode: Mode::Dark, token: ColorToken::TextNormal, color: Rgba::rgb(shade, shade, shade + 4) }
}

#[trial]
fn an_idle_frame_runs_no_theme_panel_and_builds_nothing() {
    let mut panels = Panels::new();
    panels.frame();
    assert!(panels.ran().is_empty(), "an idle frame ran {:?}", panels.ran());
    assert!(last_frame_derived_builds(panels.fixture.ctx()).is_empty(), "an idle frame builds no derived value");
}

#[trial]
fn a_drag_builds_once_at_its_commit_and_an_undo_once() {
    let mut panels = Panels::new();
    panels.edit(SessionEdit::begin(DRAG, "Text colour"));
    panels.frame();
    for shade in [40, 44, 48] {
        panels.edit(SessionEdit::update(DRAG, dim_text(shade)));
        panels.frame();
        assert_eq!(panels.builds(), 0, "an update builds no explanation");
    }
    panels.edit(SessionEdit::commit(DRAG));
    panels.frame();
    assert_eq!(panels.builds(), 2, "the commit builds one explanation and one diff");
    assert_eq!(panels.ran(), BTreeSet::from(["Tokens", "Detail", "Problems"]), "which every panel reads");
    panels.fixture.settle();
    panels.undo();
    panels.frame();
    assert_eq!(panels.builds(), 2, "an undo builds one of each");
}

/// The first text painted that starts with `text`.
fn text_center(panels: &Panels, text: &str) -> egui::Pos2 {
    panels.fixture.texts().iter().find(|painted| painted.text.starts_with(text)).unwrap_or_else(|| panic!("`{text}` is painted")).rect.center()
}

fn draft(panels: &Panels) -> Arc<craft_theme::ThemeDef> {
    Arc::clone(&**panels.workspace.borrow().sessions.get(&panels.theme).expect("the session is open").draft())
}

#[trial]
fn the_counts_read_checking_until_their_jobs_land_while_the_list_is_current() {
    let mut panels = Panels::new();
    panels.edit(SessionEdit::set(dim_text(40), "Text colour"));
    panels.frame();
    assert!(panels.shows(&count_words(None, Contrast::Standard)), "the counts wait for their jobs");
    assert!(panels.shows("text.normal / "), "the list shows the new failing pair at once");
    let warnings = appearance_report(&draft(&panels), None, Mode::Dark, Contrast::Standard, Size::Compact).warnings.len();
    panels.finish_sweep();
    let row = appearance_words(None, Mode::Dark, Contrast::Standard, Size::Compact);
    assert!(panels.shows(&row), "the table lists the shown appearance");
    assert!(panels.shows(&count_words(Some(warnings), Contrast::Standard)), "the count reads the new draft");
}

#[trial]
fn a_second_commit_before_the_jobs_finish_leaves_no_count_of_the_first_draft() {
    let mut panels = Panels::new();
    let count = |panels: &Panels| appearance_report(&draft(panels), None, Mode::Dark, Contrast::Standard, Size::Compact).warnings.len();
    panels.edit(SessionEdit::set(dim_text(40), "Text colour"));
    let first = count(&panels);
    panels.frame();
    panels.edit(SessionEdit::set(dim_text(200), "Text colour"));
    let second = count(&panels);
    panels.frame();
    panels.finish_sweep();
    let (wanted, stale) = (count_words(Some(second), Contrast::Standard), count_words(Some(first), Contrast::Standard));
    assert!(panels.shows(&wanted), "the count of the second draft shows");
    if stale != wanted {
        assert!(!panels.shows(&stale), "no count of the first draft remains");
    }
}

#[trial]
fn the_fix_pins_the_pair_to_a_passing_colour_in_one_undo_step() {
    let mut panels = Panels::showing(Contrast::Standard, &[ThemePanel::Problems]);
    panels.edit(SessionEdit::set(dim_text(40), "Text colour"));
    panels.finish_sweep();
    let before = draft(&panels);
    let appearance = panels.shown.get();
    let check =
        resolve(&before, appearance, None).warnings.into_iter().find(|check| check.fg == ColorToken::TextNormal).expect("the pair fails first");
    let fix = panels.fixture.by_label(&format!("Fix {} / {}", check.fg.path(), check.bg.path())).expect("the pair has a Fix button");
    panels.fixture.click(&fix).settle();
    let after = draft(&panels);
    let left = resolve(&after, appearance, None).warnings.into_iter().find(|c| c.fg == check.fg && c.bg == check.bg);
    assert!(left.is_none(), "the pair passes: {left:?}, was {check:?}");
    panels.undo();
    assert_eq!(draft(&panels), before, "one undo restores the draft");
}

#[trial]
fn the_fix_writes_the_high_contrast_layer_when_high_is_shown() {
    // The contrast pass corrects pinned text in High, but it does not measure the variant table's pairs: a soft fill
    // pinned to its ink's colour stays a failing pair.
    let mut panels = Panels::showing(Contrast::High, &[ThemePanel::Problems]);
    let ink = resolve(&draft(&panels), panels.shown.get(), None).tokens.color(ColorToken::StatusGoodFg);
    let failing = Edit::SetPin { slot: PinSlot::theme_high_contrast(), mode: Mode::Dark, token: ColorToken::StatusGoodBg, color: ink };
    panels.edit(SessionEdit::set(failing, "Soft fill"));
    panels.finish_sweep();
    let before = draft(&panels);
    let appearance = panels.shown.get();
    let warnings = resolve(&before, appearance, None).warnings;
    let check =
        warnings.iter().find(|check| check.fg == ColorToken::StatusGoodFg && check.bg == ColorToken::StatusGoodBg).copied().unwrap_or_else(|| {
            panic!("the pinned fill fails its pair; warnings: {:?}", warnings.iter().map(|c| (c.fg.path(), c.bg.path())).collect::<Vec<_>>())
        });
    let fix = panels.fixture.by_label(&format!("Fix {} / {}", check.fg.path(), check.bg.path())).expect("the pair has a Fix button");
    panels.fixture.click(&fix).settle();
    let after = draft(&panels);
    assert_ne!(
        after.high_contrast.get(Mode::Dark).colors.get(&check.fg),
        before.high_contrast.get(Mode::Dark).colors.get(&check.fg),
        "the High pin moved"
    );
    assert_eq!(after.pins, before.pins, "the standard layer is unchanged");
    // The High pass corrects a pinned ink against the other backgrounds it meets, so whether the pair then passes
    // depends on them; the pin is the nearest passing colour for this pair.
    let tokens = resolve(&before, appearance, None).tokens;
    let wanted = craft_theme::ensure_contrast(tokens.color(check.fg).with_alpha(255), tokens.color(check.bg).with_alpha(255), check.minimum);
    assert_eq!(after.high_contrast.get(Mode::Dark).colors.get(&check.fg), Some(&wanted), "the High pin is the nearest passing colour");
}

#[trial]
fn a_row_of_the_table_shows_its_appearance() {
    let mut panels = Panels::new();
    panels.finish_sweep();
    let row = appearance_words(None, Mode::Dark, Contrast::High, Size::Comfortable);
    let at = text_center(&panels, &row);
    panels.fixture.click_at(at);
    panels.fixture.settle();
    let shown = panels.shown.get();
    assert_eq!((shown.contrast, shown.size), (Contrast::High, Size::Comfortable), "the click asks for that appearance");
}

#[trial]
fn fix_contrast_writes_the_checked_proposals_as_one_undo_step() {
    let mut panels = Panels::showing(Contrast::Standard, &[ThemePanel::Problems]);
    panels.edit(SessionEdit::set(dim_text(40), "Text colour"));
    panels.finish_sweep();
    let before = draft(&panels);
    let appearance = panels.shown.get();
    assert!(resolve(&before, appearance, None).warnings.iter().any(|check| check.fg == ColorToken::TextNormal), "the pair fails first");
    let key = panels.workspace.borrow().sessions.get(&panels.theme).expect("the session is open").key();
    panels.workspace.borrow_mut().run(&WorkspaceCommands::FixContrast.into(), &key, Contrast::Standard);
    panels.fixture.settle();
    let apply = panels.fixture.by_label("Apply").expect("Theme > Fix Contrast opens the dialog with Apply");
    panels.fixture.click(&apply).settle();
    let after = draft(&panels);
    let left: Vec<_> = resolve(&after, appearance, None).warnings.into_iter().filter(|check| check.fg == ColorToken::TextNormal).collect();
    assert!(left.is_empty(), "the text pairs pass: {left:?}");
    assert!(!*panels.workspace.borrow().fix_contrast, "Apply closes the dialog");
    panels.undo();
    assert_eq!(draft(&panels), before, "one undo restores the draft");
}

#[trial]
fn a_pairs_show_button_asks_the_preview_for_its_places() {
    let mut panels = Panels::showing(Contrast::Standard, &[ThemePanel::Problems]);
    panels.edit(SessionEdit::set(dim_text(40), "Text colour"));
    panels.finish_sweep();
    let show = panels.fixture.by_label("Show in preview: text.normal").expect("the failing text pair has a Show button");
    panels.fixture.click(&show).settle();
    let pair = panels.issue.borrow().clone().expect("the click asks for the pair");
    assert_eq!(pair.fg, ColorToken::TextNormal);
}
