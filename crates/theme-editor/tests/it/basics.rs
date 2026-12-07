//! The Basics panel over a session: its edits reach the draft as undo steps, "This mode only" writes the shown mode,
//! a refused edit shows at its field, a read-only session takes nothing, and a seed drag runs only Basics.

use crate::fixtures::library_session;
use craft_behavior::edit_history::Step;
use craft_behavior::{GestureId, MotionMode};
use craft_host::{AppInfo, Host, ManualJobs};
use craft_theme::edit::{Edit, Key, Seed, ShapeField};
use craft_theme::{AppSizes, Appearance, ColorToken, Contrast, EdgeSeed, Mode, Rgba, Size, TextSize, ThemeDef, ThemeId, builtins, explain_sized};
use craft_theme_editor::{SessionEdit, ThemePanel, ThemePanels, ThemeSession, ThemeWorkspace};
use craft_ui::contract::{Role, ShowContainer as _};
use craft_ui::layout_components::Row;
use craft_ui::runtime::pending::finish_jobs;
use craft_ui::testing::{Fixture, MemoRun, input, last_frame_derived_builds, last_frame_memo_runs, trial};
use egui::{Key as Pressed, Modifiers, Vec2};
use std::cell::RefCell;
use std::collections::BTreeSet;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

const DRAG: GestureId = GestureId::new(7);

/// The panel bodies by their props types.
const PANELS: [(&str, &str); 4] =
    [("::BasicsProps<", "Basics"), ("::TokensProps<", "Tokens"), ("::DetailProps<", "Detail"), ("::ProblemsProps<", "Problems")];

fn appearance() -> Appearance {
    Appearance { mode: Mode::Dark, contrast: Contrast::Standard, size: Size::Compact, text_size: TextSize::Small, reduced_motion: false }
}

/// Theme panels over one session, applying what they send as the host does, with a host whose jobs run only when a
/// trial finishes them.
struct Editor {
    fixture: Fixture,
    workspace: Rc<RefCell<ThemeWorkspace>>,
    theme: ThemeId,
    /// Every edit the panels sent.
    sent: Rc<RefCell<Vec<SessionEdit>>>,
}

impl Editor {
    /// Basics alone over `session`.
    fn new(session: ThemeSession) -> Editor {
        Editor::with(session, &[ThemePanel::Basics], Vec2::new(480.0, 1600.0))
    }

    /// Basics beside Tokens, Detail and Problems over `session`; settled, the first sweep landed.
    fn all(session: ThemeSession) -> Editor {
        Editor::with(session, &[ThemePanel::Basics, ThemePanel::Tokens, ThemePanel::Detail, ThemePanel::Problems], Vec2::new(1600.0, 1600.0))
    }

    fn with(session: ThemeSession, shown_panels: &'static [ThemePanel], room: Vec2) -> Editor {
        let workspace = Rc::new(RefCell::new(ThemeWorkspace::new()));
        let theme = workspace.borrow_mut().sessions.open(session).id().clone();
        let sent = Rc::new(RefCell::new(Vec::new()));
        let (shown, id, record) = (Rc::clone(&workspace), theme.clone(), Rc::clone(&sent));
        let mut fixture = Fixture::new(move |ui| {
            let mut workspace = shown.borrow_mut();
            let mut panels = ThemePanels::new(&mut workspace, &id, appearance());
            Row::new().fill().show(ui, |ui, _| {
                for panel in shown_panels {
                    panels.show(ui, *panel);
                }
            });
            let edits = panels.into_output().edits;
            record.borrow_mut().extend(edits.iter().cloned());
            workspace.apply(&id, edits);
        });
        let jobs = Arc::new(ManualJobs::new());
        fixture.host(Arc::new(Host::builder(AppInfo { id: "trial", name: "Trial", version: "0" }).jobs(jobs).build()));
        fixture.room(room).motion(MotionMode::Reduced).settle();
        assert!(finish_jobs(fixture.ctx(), Duration::from_secs(10)), "the sweep finishes");
        fixture.settle().idle(2);
        Editor { fixture, workspace, theme, sent }
    }

    fn draft(&self) -> Arc<ThemeDef> {
        Arc::clone(&**self.workspace.borrow().sessions.get(&self.theme).expect("the session is open").draft())
    }

    fn click(&mut self, label: &str) {
        let target = self.fixture.by_label(label).unwrap_or_else(|| panic!("{label} is shown"));
        self.fixture.click(&target);
    }

    /// Types `text` into the focused field over what it holds, and commits it with Enter.
    fn retype(&mut self, text: &str) {
        self.fixture.key(Pressed::A, Modifiers::COMMAND).frame(vec![input::text(text)]).key(Pressed::Enter, Modifiers::NONE).frame(Vec::new());
    }

    /// Opens the accent well and types `hex` into its picker's hex field.
    fn type_accent(&mut self, hex: &str) {
        self.click("Accent");
        self.click("Hex color");
        self.retype(hex);
    }

    fn shows(&self, text: &str) -> bool {
        self.fixture.texts().iter().any(|painted| painted.text.contains(text))
    }

    fn edit(&mut self, edit: SessionEdit) {
        let theme = self.theme.clone();
        self.workspace.borrow_mut().apply(&theme, vec![edit]);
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

    fn builds(&self) -> u32 {
        last_frame_derived_builds(self.fixture.ctx()).into_iter().map(|(_, n)| n).sum()
    }
}

fn accent_solid(theme: &ThemeDef) -> Rgba {
    let explained = explain_sized(theme, appearance(), None, &AppSizes::default());
    explained.colors.iter().find(|origin| origin.token == ColorToken::AccentSolid).expect("every token is explained").value
}

#[trial]
fn an_accent_typed_in_the_hex_field_moves_the_accent_in_one_undo_step() {
    let mut editor = Editor::new(library_session());
    let saved = editor.draft();
    editor.type_accent("e0306a");
    let draft = editor.draft();
    assert_eq!(draft.seeds.accent, Rgba::rgb(0xe0, 0x30, 0x6a));
    assert_ne!(accent_solid(&draft), accent_solid(&saved), "accent.solid follows the seed");
    let mut workspace = editor.workspace.borrow_mut();
    let session = workspace.sessions.get_mut(&editor.theme).expect("the session is open");
    assert!(session.step(Step::Undo));
    assert_eq!(**session.draft(), saved, "one undo restores the theme");
    assert!(!session.can_undo(), "the edit was one step");
}

#[trial]
fn this_mode_only_writes_the_shown_modes_seed() {
    let mut editor = Editor::new(library_session());
    let saved = editor.draft();
    let accent_box = editor.fixture.by_role(Role::CHECK_BOX)[Seed::ALL.iter().position(|s| *s == Seed::Accent).expect("accent is a seed")];
    editor.fixture.click(&accent_box);
    assert_eq!(editor.draft().mode_seeds.dark.accent, Some(saved.seeds.accent), "the box starts the mode's own seed at the shared one");
    editor.type_accent("20c060");
    let draft = editor.draft();
    assert_eq!(draft.mode_seeds.dark.accent, Some(Rgba::rgb(0x20, 0xc0, 0x60)));
    assert_eq!(draft.seeds.accent, saved.seeds.accent, "the shared seed stays");
    assert_eq!(draft.mode_seeds.light, saved.mode_seeds.light, "the other mode stays");
}

#[trial]
fn a_rename_keeps_the_id() {
    let mut editor = Editor::new(library_session());
    let saved = editor.draft();
    editor.click("Name");
    editor.retype("Renamed");
    let draft = editor.draft();
    assert_eq!(draft.name, "Renamed");
    assert_eq!(draft.id, saved.id);
}

#[trial]
fn a_zero_bevel_is_refused_at_the_edge_field_until_a_valid_width() {
    let mut editor = Editor::new(library_session());
    editor.click("Bevel");
    let bevel = editor.draft();
    assert!(matches!(bevel.shape.and_then(|s| s.edge), Some(EdgeSeed::Bevel { .. })));
    editor.click("Bevel width");
    editor.retype("0");
    assert_eq!(editor.draft(), bevel, "the draft is unchanged");
    let message = {
        let workspace = editor.workspace.borrow();
        let refused = workspace.sessions.get(&editor.theme).expect("the session is open").refused();
        let refusal = refused.as_ref().expect("the edit is refused");
        assert_eq!(refusal.keys, [Key::Shape(ShapeField::Edge)]);
        refusal.errors.0[0].message()
    };
    assert!(editor.shows(&message), "the refusal shows at the edge field");
    editor.click("Bevel width");
    editor.retype("2");
    assert!(
        editor.workspace.borrow().sessions.get(&editor.theme).expect("the session is open").refused().is_none(),
        "a valid width clears the refusal"
    );
    assert!(!editor.shows(&message));
    assert_eq!(editor.draft().shape.and_then(|s| s.edge), Some(EdgeSeed::Bevel { width: 2.0 }));
}

#[trial]
fn a_built_in_theme_takes_no_edit_from_the_basics() {
    let builtin = Arc::new(builtins()[0].clone());
    let mut editor = Editor::new(ThemeSession::builtin(Arc::clone(&builtin)));
    for label in ["Low", "Light only", "Bevel", "Tab"] {
        editor.click(label);
    }
    let first_box = editor.fixture.by_role(Role::CHECK_BOX)[0];
    editor.fixture.click(&first_box);
    editor.click("Name");
    editor.retype("Mine");
    editor.click("Accent");
    assert!(editor.sent.borrow().is_empty(), "the panel sent {:?}", editor.sent.borrow());
    assert_eq!(*editor.draft(), *builtin);
}

#[trial]
fn a_seed_drag_reruns_only_the_basics_and_builds_once_at_its_commit() {
    let mut editor = Editor::all(library_session());
    editor.edit(SessionEdit::begin(DRAG, "Accent seed"));
    for shade in [120, 140, 160] {
        editor.edit(SessionEdit::update(DRAG, Edit::SetSeed { seed: Seed::Accent, color: Rgba::rgb(shade, 60, 200) }));
        assert_eq!(editor.ran(), BTreeSet::from(["Basics"]), "an update reruns the basics alone");
        assert_eq!(editor.builds(), 0, "an update builds nothing");
    }
    editor.edit(SessionEdit::commit(DRAG));
    assert_eq!(editor.builds(), 2, "the commit builds one explanation and one diff, which the token browser reads");
}
