//! The Inspector's role view: the source field in every mode, the link toggle, the loop guard, a refused edit, a
//! read-only session and the selection history.

use crate::fixtures::{library_session, two_mode_session};
use craft_behavior::MotionMode;
use craft_behavior::edit_history::Step;
use craft_theme::code::{SourceInput, SourceKind, parse, source_code};
use craft_theme::edit::ModeLink;
use craft_theme::edit::{self, Edit, Key, PinSlot, Seed, Value};
use craft_theme::graph::DependencyGraph;
use craft_theme::{AppId, Appearance, ColorToken, Contrast, Mode, Rgba, Size, TextSize, ThemeId, builtins};
use craft_theme_editor::{
    Selection, SessionEdit, ShowUses, ThemePanel, ThemePanels, ThemeSession, ThemeWorkspace, UseGroup, UsedBy, blocked_sources,
};
use craft_ui::contract::ShowContainer as _;
use craft_ui::layout_components::Row;
use craft_ui::style::{Flags, SlotState};
use craft_ui::testing::{Fixture, MemoRun, input, last_frame_memo_runs, last_pass_memo_runs, trial};
use egui::Vec2;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

const TOKEN: ColorToken = ColorToken::SurfacePanel;
const OTHER: ColorToken = ColorToken::SurfaceRaised;
const BLUE: Rgba = Rgba::rgb(0x33, 0x66, 0x99);

fn appearance(contrast: Contrast) -> Appearance {
    Appearance { mode: Mode::Dark, contrast, size: Size::Compact, text_size: TextSize::Small, reduced_motion: false }
}

/// The Detail panel (the Inspector) over `session` with `TOKEN` selected; its edits go to the session as the host
/// applies them.
struct Inspector {
    fixture: Fixture,
    workspace: Rc<RefCell<ThemeWorkspace>>,
    theme: ThemeId,
    /// The Show Uses requests the panels sent out.
    highlights: Rc<RefCell<Vec<ShowUses>>>,
}

impl Inspector {
    fn new(session: ThemeSession, contrast: Contrast) -> Inspector {
        Inspector::with_uses(session, contrast, UsedBy::default())
    }

    /// [`Inspector::new`] whose Used by section shows `uses`.
    fn with_uses(session: ThemeSession, contrast: Contrast, uses: UsedBy) -> Inspector {
        let workspace = Rc::new(RefCell::new(ThemeWorkspace::new()));
        let theme = workspace.borrow_mut().sessions.open(session).id().clone();
        workspace.borrow_mut().selection.edit(|selection| selection.select(Selection::Role(TOKEN)));
        let (shown, id) = (Rc::clone(&workspace), theme.clone());
        let highlights = Rc::new(RefCell::new(Vec::new()));
        let asked = Rc::clone(&highlights);
        let mut fixture = Fixture::new(move |ui| {
            let mut workspace = shown.borrow_mut();
            let mut panels = ThemePanels::new(&mut workspace, &id, appearance(contrast)).uses(uses.clone());
            Row::new().fill().show(ui, |ui, _| panels.show(ui, ThemePanel::Inspector));
            let output = panels.into_output();
            asked.borrow_mut().extend(output.show_uses);
            workspace.apply(&id, output.edits);
        });
        fixture.room(Vec2::new(500.0, 1200.0)).motion(MotionMode::Reduced).settle();
        Inspector { fixture, workspace, theme, highlights }
    }

    fn read(&self, key: &Key) -> Option<Value> {
        let workspace = self.workspace.borrow();
        edit::read(workspace.sessions.get(&self.theme).expect("the session is open").shown(), key)
    }

    fn pin(&self, mode: Mode) -> Option<Value> {
        self.read(&Key::Pin(PinSlot::theme(), mode, TOKEN))
    }

    fn color(&self, mode: Mode) -> Option<Rgba> {
        match self.pin(mode) {
            Some(Value::Pin(entry)) => entry.color,
            _ => None,
        }
    }

    fn click(&mut self, label: &str) {
        let target = self.fixture.by_label(label).unwrap_or_else(|| panic!("`{label}` is shown"));
        self.fixture.click(&target);
    }

    /// Types `text` into the source field of `column` and commits it.
    fn type_source(&mut self, column: &str, text: &str) {
        self.click(&format!("Source {column}"));
        self.fixture
            .key(egui::Key::A, egui::Modifiers::COMMAND)
            .frame(vec![input::text(text)])
            .key(egui::Key::Enter, egui::Modifiers::NONE)
            .frame(Vec::new())
            .idle(2);
    }

    fn selection(&self) -> Selection {
        self.workspace.borrow().selection.get().clone()
    }

    fn shows(&self, text: &str) -> bool {
        self.fixture.texts().iter().any(|painted| painted.text.contains(text))
    }

    fn undo(&self) -> bool {
        self.workspace.borrow_mut().sessions.get_mut(&self.theme).expect("open").step(Step::Undo)
    }
}

#[trial]
fn typing_a_code_sets_the_source_in_every_linked_mode_as_one_undo_step() {
    let mut inspector = Inspector::new(two_mode_session(), Contrast::Standard);
    inspector.type_source("dark", "accent-3");
    assert!(inspector.color(Mode::Light).is_some() && inspector.color(Mode::Dark).is_some(), "both modes hold a pin");
    assert!(inspector.undo(), "one step");
    assert!(inspector.pin(Mode::Light).is_none() && inspector.pin(Mode::Dark).is_none(), "the undo removes both");
}

/// Typing into a source field runs neither the From nor the Contrast section, nor the other mode's column: in every
/// frame until the code is whole, they replay and none is called.
#[trial]
fn typing_in_a_source_field_replays_the_from_and_contrast_sections() {
    let mut inspector = Inspector::new(two_mode_session(), Contrast::Standard);
    inspector.click("Source dark");
    let release = |key| egui::Event::Key { key, physical_key: None, pressed: false, repeat: false, modifiers: egui::Modifiers::NONE };
    let frames = [vec![input::key_press(egui::Key::A, egui::Modifiers::COMMAND)], vec![release(egui::Key::A)], vec![input::text("accent-")]];
    for (at, events) in frames.into_iter().enumerate() {
        inspector.fixture.frame(events);
        for view in ["::FromView", "::ContrastView"] {
            let count = |runs: Vec<(&'static str, egui::Id, MemoRun)>, how: MemoRun| {
                runs.into_iter().filter(|(ty, _, run)| *run == how && ty.contains(view)).count()
            };
            assert_eq!(count(last_pass_memo_runs(inspector.fixture.ctx()), MemoRun::Replayed), 1, "frame {at} replays {view}");
            assert_eq!(count(last_frame_memo_runs(inspector.fixture.ctx()), MemoRun::Ran), 0, "frame {at} calls no {view}");
        }
        // The ☀ column is shown first, before the ☾ column typed in.
        let columns = |runs: Vec<(&'static str, egui::Id, MemoRun)>| runs.into_iter().filter(|(ty, ..)| ty.contains("::ColumnView"));
        let light = columns(last_pass_memo_runs(inspector.fixture.ctx())).next().expect("the mode columns are views");
        assert_eq!(light.2, MemoRun::Replayed, "frame {at} replays the ☀ column");
        let ran = columns(last_frame_memo_runs(inspector.fixture.ctx())).filter(|(_, id, run)| *id == light.1 && *run == MemoRun::Ran).count();
        assert_eq!(ran, 0, "frame {at} calls only the edited column");
    }
    inspector.fixture.frame(vec![input::text("3")]).key(egui::Key::Enter, egui::Modifiers::NONE).frame(Vec::new());
    assert!(inspector.color(Mode::Light).is_some() && inspector.color(Mode::Dark).is_some(), "the code is set in both modes");
}

#[trial]
fn typing_a_hex_pins_and_the_broken_link_follows_the_source_again() {
    let mut inspector = Inspector::new(two_mode_session(), Contrast::Standard);
    inspector.type_source("dark", "#336699");
    assert_eq!([Mode::Light, Mode::Dark].map(|mode| inspector.color(mode)), [Some(BLUE); 2], "the hex is the colour in both modes");
    inspector.click("Source link dark");
    assert!(inspector.pin(Mode::Light).is_none() && inspector.pin(Mode::Dark).is_none(), "the pins are gone");
}

#[trial]
fn an_unlinked_edit_writes_the_mode_it_is_made_in() {
    let mut inspector = Inspector::new(two_mode_session(), Contrast::Standard);
    inspector.workspace.borrow_mut().link.edit(|link| *link = ModeLink::Unlinked);
    inspector.fixture.frame(Vec::new()).idle(2);
    inspector.type_source("dark", "#336699");
    assert_eq!(inspector.color(Mode::Dark), Some(BLUE));
    assert_eq!(inspector.pin(Mode::Light), None, "light is unchanged");
}

#[trial]
fn a_high_contrast_edit_writes_the_high_contrast_slot_only() {
    let mut inspector = Inspector::new(two_mode_session(), Contrast::High);
    inspector.type_source("dark hc", "#336699");
    let hc = inspector.read(&Key::Pin(PinSlot::theme_high_contrast(), Mode::Dark, TOKEN));
    assert!(matches!(hc, Some(Value::Pin(entry)) if entry.color == Some(BLUE)), "high_contrast.dark holds the pin");
    assert_eq!(inspector.pin(Mode::Dark), None, "pins.dark is unchanged");
}

#[trial]
fn a_follower_of_the_role_is_not_offered_or_accepted() {
    // `surface.raised` follows `TOKEN` in dark; the guard reads that from the dependency graph.
    let mut inspector = Inspector::new(two_mode_session(), Contrast::Standard);
    let follow = Edit::SetReference { slot: PinSlot::theme(), mode: Mode::Dark, token: OTHER, target: TOKEN };
    inspector.workspace.borrow_mut().apply(&inspector.theme, vec![SessionEdit::set(follow, "Follow")]);
    inspector.fixture.frame(Vec::new()).idle(2);
    let shown = inspector.workspace.borrow().sessions.get(&inspector.theme).expect("open").shown().clone();
    let graphs: Vec<DependencyGraph> = [Mode::Light, Mode::Dark]
        .map(|mode| DependencyGraph::from_explained(&craft_theme::explain(&shown, Appearance { mode, ..appearance(Contrast::Standard) }, None)))
        .into();
    let blocked = blocked_sources(&graphs, TOKEN);
    assert!(blocked.contains(&OTHER) && blocked.contains(&TOKEN), "the follower and the role itself are blocked");
    assert!(!blocked.contains(&ColorToken::AccentSolid), "an unrelated role is offered");

    let before = inspector.pin(Mode::Dark);
    inspector.type_source("dark", OTHER.path());
    assert_eq!(inspector.pin(Mode::Dark), before, "nothing is written");
    assert!(inspector.workspace.borrow().sessions.get(&inspector.theme).expect("open").refused().is_none(), "the session was never asked");
    assert!(inspector.shows_exactly(OTHER.path()), "the field shows the refused role beside its ban icon");
}

#[trial]
fn back_returns_to_the_previous_selection() {
    let mut inspector = Inspector::new(two_mode_session(), Contrast::Standard);
    let explained = craft_theme::explain(
        inspector.workspace.borrow().sessions.get(&inspector.theme).expect("open").shown(),
        appearance(Contrast::Standard),
        None,
    );
    let code = source_code(explained.color(TOKEN).expect("explained"));
    assert_eq!(code.kind, SourceKind::Derived);
    let Some(SourceInput::Step(seed, _)) = parse(&code.code) else { panic!("{} is a step", code.code) };
    inspector.click(&code.code);
    assert_eq!(inspector.selection(), Selection::Seed(seed), "the chain's step selects its seed");
    inspector.click("Back");
    assert_eq!(inspector.selection(), Selection::Role(TOKEN), "back returns to the role");
    inspector.click("Forward");
    assert_eq!(inspector.selection(), Selection::Seed(seed));
}

#[trial]
fn a_builtin_session_sends_no_edits() {
    let mut inspector = Inspector::new(ThemeSession::builtin(Arc::new(builtins()[0].clone())), Contrast::Standard);
    let before = inspector.pin(Mode::Dark);
    inspector.type_source("dark", "#336699");
    inspector.click("Source link dark");
    assert_eq!(inspector.pin(Mode::Dark), before);
}

#[trial]
fn a_library_session_shows_a_pin_as_a_hex_with_a_broken_link() {
    let mut inspector = Inspector::new(library_session(), Contrast::Standard);
    let pin = Edit::SetPin { slot: PinSlot::theme(), mode: Mode::Dark, token: TOKEN, color: BLUE };
    inspector.workspace.borrow_mut().apply(&inspector.theme, vec![SessionEdit::set(pin, "Pin")]);
    inspector.fixture.frame(Vec::new()).idle(2);
    assert!(inspector.shows("#336699"), "the source field shows the pin as a hex");
}

impl Inspector {
    fn select_seed(&mut self, seed: Seed) {
        self.workspace.borrow_mut().selection.edit(|selection| selection.select(Selection::Seed(seed)));
        self.fixture.frame(Vec::new()).idle(2);
    }

    /// The roles `seed` drives in light, as the dependency graph lists them.
    fn driven(&self, seed: Seed) -> Vec<craft_theme::graph::Driven> {
        let shown = self.workspace.borrow().sessions.get(&self.theme).expect("open").shown().clone();
        let appearance = Appearance { mode: Mode::Light, ..appearance(Contrast::Standard) };
        DependencyGraph::from_explained(&craft_theme::explain(&shown, appearance, None)).driven_by(seed)
    }

    fn shows_exactly(&self, text: &str) -> bool {
        self.fixture.texts().iter().any(|painted| painted.text == text)
    }
}

#[trial]
fn a_seed_shows_its_twelve_steps_with_the_roles_each_step_takes() {
    let mut inspector = Inspector::new(two_mode_session(), Contrast::Standard);
    inspector.select_seed(Seed::Accent);
    for glyph in ["light", "dark"] {
        assert!(inspector.fixture.by_label(&format!("Scale {glyph}")).is_some(), "a scale per mode");
    }
    let roles: Vec<&str> = inspector
        .driven(Seed::Accent)
        .iter()
        .filter(|driven| driven.reached == craft_theme::graph::Reached::Step(9))
        .map(|driven| driven.token.path())
        .collect();
    assert!(roles.contains(&"accent.solid"), "accent.solid takes step 9");
    let cell = format!("accent-9: {}", roles.join(", "));
    assert!(inspector.fixture.by_label(&cell).is_some(), "step 9 is named with its roles: {cell}");
}

#[trial]
fn the_drives_count_is_the_number_of_roles_the_graph_says_the_seed_drives() {
    let mut inspector = Inspector::new(two_mode_session(), Contrast::Standard);
    inspector.select_seed(Seed::Accent);
    let count = inspector.driven(Seed::Accent).len();
    assert!(count > 0);
    assert!(inspector.shows_exactly(&format!("Drives {count}")), "the header says {count}");
}

#[trial]
fn clicking_a_driven_role_selects_it() {
    let mut inspector = Inspector::new(two_mode_session(), Contrast::Standard);
    inspector.select_seed(Seed::Accent);
    inspector.click("accent.solid");
    assert_eq!(inspector.selection(), Selection::Role(ColorToken::AccentSolid));
    inspector.click("Back");
    assert_eq!(inspector.selection(), Selection::Seed(Seed::Accent));
}

#[trial]
fn a_seed_edit_lists_the_moved_roles_and_undo_clears_the_list() {
    let mut inspector = Inspector::new(two_mode_session(), Contrast::Standard);
    inspector.select_seed(Seed::Accent);
    assert!(!inspector.shows_exactly("Edit"), "no edit, no list");
    let edit = Edit::SetSeed { seed: Seed::Accent, color: Rgba::rgb(0xC0, 0x30, 0x30) };
    inspector.workspace.borrow_mut().apply(&inspector.theme, vec![SessionEdit::set(edit, "Set seed")]);
    inspector.fixture.frame(Vec::new()).idle(2);
    assert!(inspector.shows_exactly("Edit"), "the list follows the edit");
    assert!(inspector.fixture.by_label("accent.solid before").is_some() && inspector.fixture.by_label("accent.solid after").is_some());
    assert!(inspector.undo());
    inspector.fixture.frame(Vec::new()).idle(2);
    assert!(!inspector.shows_exactly("Edit"), "back at the first step there is nothing to compare with");
}

#[trial]
fn in_an_app_scope_each_column_shows_the_app_value_over_the_theme_value_and_its_link_returns_to_all_apps() {
    let mut inspector = Inspector::new(two_mode_session(), Contrast::Standard);
    let app = AppId::parse("photocraft").expect("an app id");
    let slot = PinSlot { app: Some(app.clone()), high_contrast: false };
    let pin = Edit::SetPin { slot, mode: Mode::Dark, token: TOKEN, color: BLUE };
    let (workspace, id) = (Rc::clone(&inspector.workspace), inspector.theme.clone());
    workspace.borrow_mut().apply(&id, vec![SessionEdit::set(pin, "Pin")]);
    workspace.borrow_mut().app.edit(|at| *at = Some(app));
    inspector.fixture.frame(Vec::new()).idle(2);
    assert!(inspector.shows("#336699"), "the app's value is shown");
    inspector.click("Theme value dark");
    inspector.fixture.idle(2);
    assert!((*workspace.borrow().app).is_none(), "the theme value's link switches to all apps");
}

/// Show Uses in the head asks the host to outline the selection's places.
#[trial]
fn the_show_uses_toggle_asks_the_host_to_outline_the_selection() {
    let mut inspector = Inspector::new(two_mode_session(), Contrast::Standard);
    inspector.click("Show Uses");
    assert_eq!(*inspector.highlights.borrow(), vec![ShowUses::Selection]);
}

/// The role view's Used by lists one row per component slot and state with its places, and the states nothing is
/// drawn in; a row's link asks the host to outline that row's places only.
#[trial]
fn a_used_by_row_asks_the_host_to_outline_its_places_only() {
    let group = UseGroup::new(TOKEN, "Tab", "underline", SlotState::When(Flags::SELECTED));
    let mut uses = UsedBy::default();
    uses.summary.places = 3;
    uses.summary.uses = 3;
    uses.summary.components = 1;
    uses.groups = vec![(group.clone(), 3)];
    uses.also = vec!["hover".to_owned()];
    let mut inspector = Inspector::with_uses(two_mode_session(), Contrast::Standard, uses);
    assert!(inspector.shows("also on hover"), "the states nothing is drawn in are listed");
    inspector.click("Tab \u{203a} underline \u{b7} selected");
    assert_eq!(*inspector.highlights.borrow(), vec![ShowUses::Group(group)]);
}

/// A shape field selection shows its row, the base's value and Used by.
#[trial]
fn a_shape_field_selection_shows_the_field_and_the_base() {
    let mut inspector = Inspector::new(two_mode_session(), Contrast::Standard);
    inspector.workspace.borrow_mut().selection.edit(|selection| selection.select(Selection::Shape(craft_theme_editor::ShapeKey::Controls)));
    inspector.fixture.settle();
    assert!(inspector.shows("Controls"), "the field's row");
    assert!(inspector.shows("Base") && inspector.shows("Used by"), "the base and Used by sections");
}

/// The part a role was followed from decides which mode the Inspector puts first.
#[trial]
fn a_role_followed_from_a_part_puts_the_parts_mode_first() {
    let part = craft_theme_editor::PickedPart::new(egui::Id::NULL.with("region"), Mode::Dark, egui::Id::NULL.with("element"));
    let mut selected = craft_theme_editor::Selected::default();
    selected.select(Selection::Role(TOKEN));
    assert_eq!(selected.first_mode(), None);
    selected.select(Selection::Part(part));
    assert_eq!(selected.first_mode(), Some(Mode::Dark), "the part's own mode");
    selected.select(Selection::Role(OTHER));
    assert_eq!(selected.first_mode(), Some(Mode::Dark), "the role followed from it");
    selected.select(Selection::Role(TOKEN));
    assert_eq!(selected.first_mode(), None, "a role after a role");
}

/// A failing dark pair of the selected foreground has a Fix for dark: it moves the foreground in dark only.
#[trial]
fn fix_in_the_contrast_section_moves_the_foreground_in_one_mode_only() {
    let mut inspector = Inspector::new(two_mode_session(), Contrast::Standard);
    let dim = Edit::SetPin { slot: PinSlot::theme(), mode: Mode::Dark, token: ColorToken::TextNormal, color: Rgba::rgb(40, 40, 44) };
    inspector.workspace.borrow_mut().apply(&inspector.theme, vec![SessionEdit::set(dim, "Text colour")]);
    inspector.workspace.borrow_mut().selection.edit(|selection| selection.select(Selection::Role(ColorToken::TextNormal)));
    inspector.fixture.settle();
    let key = |mode| Key::Pin(PinSlot::theme(), mode, ColorToken::TextNormal);
    let before = inspector.read(&key(Mode::Dark));
    let light = inspector.read(&key(Mode::Light));
    inspector.click("Fix dark");
    assert_ne!(inspector.read(&key(Mode::Dark)), before, "the dark colour moved");
    assert_eq!(inspector.read(&key(Mode::Light)), light, "the light colour is untouched");
}

#[trial]
fn clearing_a_seeds_overrides_unpins_its_roles_in_one_undo_step() {
    let mut inspector = Inspector::new(library_session(), Contrast::Standard);
    let pin = Edit::SetPin { slot: PinSlot::theme(), mode: Mode::Dark, token: ColorToken::AccentSolid, color: BLUE };
    inspector.workspace.borrow_mut().apply(&inspector.theme, vec![SessionEdit::set(pin, "Pin")]);
    inspector.select_seed(Seed::Accent);
    let counts = |inspector: &Inspector| {
        let shown = inspector.workspace.borrow().sessions.get(&inspector.theme).expect("open").shown().clone();
        let appearance = Appearance { mode: Mode::Light, ..appearance(Contrast::Standard) };
        let graph = DependencyGraph::from_explained(&craft_theme::explain(&shown, appearance, None));
        (graph.driven_by(Seed::Accent).len(), graph.hand_set_under(Seed::Accent).len())
    };
    let (driven, by_hand) = counts(&inspector);
    assert!(by_hand > 0, "the pinned accent.solid is an override");
    inspector.click("Clear overrides: accent drives these again");
    let (after, left) = counts(&inspector);
    assert_eq!(left, 0, "no role is overridden");
    assert!(after >= driven + by_hand, "each unpinned role is driven now, with the roles that follow it");
    assert!(inspector.undo());
    inspector.fixture.frame(Vec::new()).idle(2);
    assert_eq!(counts(&inspector), (driven, by_hand), "one undo restores both counts");
}
