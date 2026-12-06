//! The theme panels as memoized views: what runs and what is built for an idle frame, a drag, a commit, an undo and
//! the contrast sweep, counted from the memo and derived logs.

use crate::fixtures::library_session;
use craft_behavior::GestureId;
use craft_behavior::edit_history::Step;
use craft_host::{AppInfo, Host, ManualJobs};
use craft_theme::edit::{Edit, PinSlot};
use craft_theme::report::contrast_report;
use craft_theme::{Appearance, ColorToken, Contrast, Mode, Rgba, Size, TextSize, ThemeId};
use craft_theme_editor::{SessionEdit, ThemePanel, ThemePanels, ThemeWorkspace, checking, summary};
use craft_ui::contract::ShowContainer as _;
use craft_ui::layout_components::Row;
use craft_ui::runtime::pending::finish_jobs;
use craft_ui::testing::{Fixture, MemoRun, last_frame_derived_builds, last_frame_memo_runs, trial};
use egui::Vec2;
use std::cell::RefCell;
use std::collections::BTreeSet;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

const DRAG: GestureId = GestureId::new(1);

/// The panel bodies by their props types.
const PANELS: [(&str, &str); 3] = [("::TokensProps<", "Tokens"), ("::DetailProps<", "Detail"), ("::ProblemsProps<", "Problems")];

fn appearance() -> Appearance {
    Appearance { mode: Mode::Dark, contrast: Contrast::Standard, size: Size::Compact, text_size: TextSize::Small, reduced_motion: false }
}

/// Tokens, Detail and Problems side by side over an editable library session, with a host whose jobs run only when a
/// trial finishes them; settled, the first sweep landed.
struct Panels {
    fixture: Fixture,
    workspace: Rc<RefCell<ThemeWorkspace>>,
    theme: ThemeId,
}

impl Panels {
    fn new() -> Panels {
        let workspace = Rc::new(RefCell::new(ThemeWorkspace::new()));
        let theme = workspace.borrow_mut().sessions.open(library_session()).id().clone();
        let (shown, id) = (Rc::clone(&workspace), theme.clone());
        let mut fixture = Fixture::new(move |ui| {
            let mut workspace = shown.borrow_mut();
            let mut panels = ThemePanels::new(&mut workspace, &id, appearance());
            Row::new().fill().show(ui, |ui, _| {
                for panel in [ThemePanel::Tokens, ThemePanel::Detail, ThemePanel::Problems] {
                    panels.show(ui, panel);
                }
            });
        });
        let jobs = Arc::new(ManualJobs::new());
        fixture.host(Arc::new(Host::builder(AppInfo { id: "trial", name: "Trial", version: "0" }).jobs(jobs).build()));
        fixture.room(Vec2::new(1200.0, 700.0)).settle();
        let mut panels = Panels { fixture, workspace, theme };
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

#[trial]
fn the_counts_read_checking_until_the_sweep_lands_while_the_list_is_current() {
    let mut panels = Panels::new();
    panels.edit(SessionEdit::set(dim_text(40), "Text colour"));
    panels.frame();
    assert!(panels.shows(&checking(Mode::Dark)), "the count line waits for the sweep");
    assert!(panels.shows("text.normal on "), "the list shows the new failing pair at once");
    let draft = Arc::clone(&**panels.workspace.borrow().sessions.get(&panels.theme).expect("the session is open").draft());
    let warnings =
        contrast_report(&draft).for_appearance(None, Mode::Dark, Contrast::Standard, Size::Compact).map_or(0, |found| found.warnings.len());
    panels.finish_sweep();
    assert!(panels.shows(&summary(Mode::Dark, Contrast::Standard, warnings)), "the count line reads the new sweep");
}
