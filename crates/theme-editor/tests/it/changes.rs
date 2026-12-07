//! The Changes panel and the edited marks of the token browser, driven by clicks over an editable library session.

use crate::fixtures::stamped;
use craft_behavior::GestureId;
use craft_behavior::edit_history::Step;
use craft_theme::edit::{Edit, Key, Meta, PinSlot, Seed, apply, diff};
use craft_theme::{Appearance, ColorToken, Contrast, Mode, Rgba, Size, TextSize, ThemeDef, ThemeId, Variants};
use craft_theme_editor::{SessionEdit, ThemePanel, ThemePanels, ThemeSession, ThemeWorkspace};
use craft_ui::contract::ShowContainer as _;
use craft_ui::layout_components::Row;
use craft_ui::testing::{Fixture, last_frame_derived_builds, trial};
use egui::Vec2;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

const DRAG: GestureId = GestureId::new(1);

fn appearance() -> Appearance {
    Appearance { mode: Mode::Dark, contrast: Contrast::Standard, size: Size::Compact, text_size: TextSize::Small, reduced_motion: false }
}

fn accent() -> Edit {
    Edit::SetSeed { seed: Seed::Accent, color: Rgba::rgb(200, 60, 90) }
}

fn text_pin(shade: u8) -> Edit {
    Edit::SetPin { slot: PinSlot::theme(), mode: Mode::Dark, token: ColorToken::TextNormal, color: Rgba::rgb(shade, shade, shade + 4) }
}

/// An editable session whose saved theme has the dark text pin `text_pin(200)`.
fn session_with_pin() -> ThemeSession {
    let (mut file, stamp) = stamped();
    file.theme = apply(&file.theme, &text_pin(200)).expect("the pin is valid");
    ThemeSession::library(file, stamp)
}

/// The Tokens and Changes panels side by side over an editable library session; the edits the panels send are applied
/// in the same frame, as the gallery does.
struct Panels {
    fixture: Fixture,
    workspace: Rc<RefCell<ThemeWorkspace>>,
    theme: ThemeId,
}

impl Panels {
    fn new(session: ThemeSession) -> Panels {
        let workspace = Rc::new(RefCell::new(ThemeWorkspace::new()));
        let theme = workspace.borrow_mut().sessions.open(session).id().clone();
        let (shown, id) = (Rc::clone(&workspace), theme.clone());
        let mut fixture = Fixture::new(move |ui| {
            let mut workspace = shown.borrow_mut();
            let mut panels = ThemePanels::new(&mut workspace, &id, appearance());
            Row::new().fill().show(ui, |ui, _| {
                for panel in [ThemePanel::Roles, ThemePanel::Changes] {
                    panels.show(ui, panel);
                }
            });
            let edits = panels.into_output().edits;
            workspace.apply(&id, edits);
        });
        fixture.room(Vec2::new(1200.0, 700.0)).settle();
        Panels { fixture, workspace, theme }
    }

    /// Sends `edit` to the session as one step, and shows it.
    fn set(&mut self, edit: Edit) {
        self.send(SessionEdit::set(edit, "Edit"));
        self.fixture.settle();
    }

    /// Sends `edit` to the session and runs one frame.
    fn send(&mut self, edit: SessionEdit) {
        self.workspace.borrow_mut().apply(&self.theme, vec![edit]);
        self.fixture.frame(Vec::new());
    }

    fn draft(&self) -> Arc<ThemeDef> {
        Arc::clone(&**self.workspace.borrow().sessions.get(&self.theme).expect("the session is open").draft())
    }

    fn saved(&self) -> Arc<ThemeDef> {
        Arc::clone(&**self.workspace.borrow().sessions.get(&self.theme).expect("the session is open").saved())
    }

    /// The keys the draft differs from the saved theme at.
    fn changed(&self) -> Vec<Key> {
        diff(&self.saved(), &self.draft()).into_iter().map(|change| change.key).collect()
    }

    fn undo(&mut self) {
        let stepped = self.workspace.borrow_mut().sessions.get_mut(&self.theme).expect("the session is open").step(Step::Undo);
        assert!(stepped, "there is a step to undo");
        self.fixture.settle();
    }

    /// Clicks the control named `label`.
    fn click(&mut self, label: &str) {
        let target = self.fixture.by_label(label).unwrap_or_else(|| panic!("no control named {label:?}"));
        self.fixture.click(&target).settle();
    }

    fn shows(&self, text: &str) -> bool {
        self.fixture.texts().iter().any(|painted| painted.text.starts_with(text))
    }

    /// Whether the browser row of `token` is marked edited. The Set by Hand filter lists the pinned roles, groups open.
    fn marked(&self, token: ColorToken) -> bool {
        let row = self.fixture.by_label(token.path()).unwrap_or_else(|| panic!("no row for {}", token.path()));
        self.fixture.tree().description_of(row.node).is_some_and(|description| description.contains("edited"))
    }
}

#[trial]
fn reverting_one_row_leaves_the_other_rows() {
    let mut panels = Panels::new(session_with_pin());
    panels.set(accent());
    panels.set(text_pin(40));
    assert_eq!(panels.changed().len(), 2);
    panels.click("Revert accent");
    assert_eq!(panels.changed(), vec![Key::Pin(PinSlot::theme(), Mode::Dark, ColorToken::TextNormal)], "only the pin row is left");
    assert_eq!(panels.draft().seeds.accent, panels.saved().seeds.accent, "the seed is back");
}

#[trial]
fn revert_all_is_the_saved_theme_in_one_undo_step() {
    let mut panels = Panels::new(session_with_pin());
    panels.set(accent());
    panels.set(text_pin(40));
    let edited = panels.draft();
    panels.click("Revert all");
    assert!(panels.changed().is_empty());
    assert_eq!(*panels.draft(), *panels.saved());
    panels.undo();
    assert_eq!(*panels.draft(), *edited, "one undo brings both changes back");
}

#[trial]
fn a_row_revert_is_one_undo_step() {
    let mut panels = Panels::new(session_with_pin());
    panels.set(accent());
    panels.set(text_pin(40));
    let edited = panels.draft();
    panels.click("Revert accent");
    assert_ne!(*panels.draft(), *edited);
    panels.undo();
    assert_eq!(*panels.draft(), *edited, "the undo brings the row back");
    assert!(panels.shows("accent"), "and its row");
}

#[trial]
fn a_revert_the_theme_refuses_shows_at_its_row_and_changes_nothing() {
    let mut panels = Panels::new(session_with_pin());
    panels.set(Edit::SetMeta(Meta::Variants(Variants::LightOnly)));
    assert!(panels.changed().contains(&Key::Pin(PinSlot::theme(), Mode::Dark, ColorToken::TextNormal)), "the pin of the dropped mode is a change");
    let before = panels.draft();
    panels.click("Revert dark text.normal");
    assert_eq!(*panels.draft(), *before, "the draft is unchanged");
    let refusal =
        (**panels.workspace.borrow().sessions.get(&panels.theme).expect("the session is open").refused()).clone().expect("the refusal is kept");
    let message = refusal.errors.0.first().expect("a reason").message();
    assert!(panels.shows(&message), "the row shows {message:?}");
}

#[trial]
fn the_diff_builds_once_at_a_commit_and_never_during_a_drag() {
    let mut panels = Panels::new(session_with_pin());
    panels.send(SessionEdit::begin(DRAG, "Text colour"));
    for shade in [40, 44, 48] {
        panels.send(SessionEdit::update(DRAG, text_pin(shade)));
        assert!(last_frame_derived_builds(panels.fixture.ctx()).is_empty(), "an update builds nothing");
    }
    panels.send(SessionEdit::commit(DRAG));
    // The explanation and the diff, each once, though two panels read them.
    let builds: u32 = last_frame_derived_builds(panels.fixture.ctx()).into_iter().map(|(_, n)| n).sum();
    assert_eq!(builds, 2, "the commit builds the explanation and the diff once each");
    panels.fixture.settle();
    assert!(panels.shows("text.normal"), "and the row is there");
}

#[trial]
fn the_browser_marks_a_changed_token_until_its_revert() {
    let mut panels = Panels::new(session_with_pin());
    panels.click("Filter");
    panels.click("Set by Hand");
    assert!(!panels.marked(ColorToken::TextNormal), "a token as saved is not marked");
    panels.set(text_pin(40));
    assert!(panels.marked(ColorToken::TextNormal), "the edited token is");
    panels.click("Revert dark text.normal");
    assert!(!panels.marked(ColorToken::TextNormal), "the revert unmarks it");
}

#[trial]
fn the_base_comparison_lists_only_what_differs_from_the_base() {
    let mut panels = Panels::new(session_with_pin());
    panels.set(accent());
    let revert = |panels: &Panels, label: &str| panels.fixture.by_label(label).is_some();
    assert!(revert(&panels, "Revert accent"), "since saved lists the accent edit");
    assert!(!revert(&panels, "Revert dark text.normal"), "since saved leaves out the pin the saved theme already has");
    let (file, _) = stamped();
    *panels.workspace.borrow_mut().base = Some(Arc::new(file.theme));
    *panels.workspace.borrow_mut().changes_against = craft_theme_editor::Since::Base;
    panels.fixture.settle();
    assert!(revert(&panels, "Revert accent"), "since base lists the accent edit");
    assert!(revert(&panels, "Revert dark text.normal"), "since base lists the pin the base lacks");
}

/// A base that is `theme` under another name, as a copy's base is.
fn renamed(theme: &ThemeDef) -> Arc<ThemeDef> {
    Arc::new(apply(theme, &Edit::SetMeta(Meta::Name("Another name".to_owned()))).expect("a name is valid"))
}

#[trial]
fn the_base_comparison_leaves_out_the_theme_s_identity() {
    let mut panels = Panels::new(session_with_pin());
    let base = renamed(&panels.saved());
    *panels.workspace.borrow_mut().base = Some(base);
    *panels.workspace.borrow_mut().changes_against = craft_theme_editor::Since::Base;
    panels.fixture.settle();
    assert!(panels.fixture.by_label("Revert name").is_none(), "a copy's own name is not a change since its base");
    assert!(panels.shows("No differences from Another name"), "the draft equals its base apart from the name");
}

#[trial]
fn the_switch_names_the_saved_theme_and_the_base_and_a_summary_counts_the_changes() {
    let mut panels = Panels::new(session_with_pin());
    assert!(panels.fixture.by_label("Since last save").is_some(), "the saved comparison is named");
    assert!(panels.fixture.by_label("Since base").is_some(), "without a base the second segment is generic, and disabled");
    assert!(panels.shows("No changes since you last saved"), "the saved theme has no changes yet");
    let base = renamed(&panels.saved());
    *panels.workspace.borrow_mut().base = Some(base);
    panels.fixture.settle();
    assert!(panels.fixture.by_label("Since Another name").is_some(), "the base segment names the base");
}

#[trial]
fn revert_all_since_base_is_one_undo_step_and_keeps_the_theme_s_name() {
    let mut panels = Panels::new(session_with_pin());
    let base = renamed(&panels.saved());
    panels.set(accent());
    panels.set(text_pin(40));
    let edited = panels.draft();
    *panels.workspace.borrow_mut().base = Some(Arc::clone(&base));
    *panels.workspace.borrow_mut().changes_against = craft_theme_editor::Since::Base;
    panels.fixture.settle();
    panels.click("Revert all");
    let after = panels.draft();
    assert_eq!(after.seeds, base.seeds, "the seed is the base's");
    assert_eq!(after.name, edited.name, "the name stays");
    panels.undo();
    assert_eq!(*panels.draft(), *edited, "one undo brings every change back");
}

#[trial]
fn the_revert_all_to_base_command_is_one_undo_step_and_follows_the_changes() {
    let mut panels = Panels::new(session_with_pin());
    let key = craft_theme_editor::SessionKey::from(panels.theme.clone());
    let enabled = |panels: &Panels| {
        let mut states = craft_ui::runtime::commands::CommandStates::new();
        panels.workspace.borrow().command_states(&mut states, &key, &[], &craft_theme_editor::ThemeList::default(), 0);
        states.get(&craft_theme_editor::WorkspaceCommands::RevertAllToBase.into()).is_some_and(|state| state.is_enabled())
    };
    assert!(!enabled(&panels), "without a base there is nothing to revert to");
    *panels.workspace.borrow_mut().base = Some(renamed(&panels.saved()));
    assert!(!enabled(&panels), "the draft equals the base apart from its name");
    panels.set(accent());
    assert!(enabled(&panels), "an edit is a change since the base");
    let edited = panels.draft();
    panels.workspace.borrow_mut().run(&craft_theme_editor::WorkspaceCommands::RevertAllToBase.into(), &key, Contrast::Standard);
    assert_eq!(panels.draft().seeds, panels.saved().seeds, "the seed is back");
    panels.undo();
    assert_eq!(*panels.draft(), *edited, "one undo brings the draft back");
}
