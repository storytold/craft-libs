//! The Roles panel: the link toggle, the seed filter, hex search and source codes.

use crate::fixtures::two_mode_session;
use craft_behavior::MotionMode;
use craft_behavior::edit_history::Step;
use craft_theme::edit::{Edit, Key, PinSlot, Seed, Value, apply, read};
use craft_theme::graph::DependencyGraph;
use craft_theme::{AppId, Appearance, ColorToken, Contrast, Mode, Rgba, Size, TextSize, ThemeDef, ThemeId, explain};
use craft_theme_editor::code::{derived_code, moved_code, rule_step, source_code, step_code};
use craft_theme_editor::{Selection, ThemePanel, ThemePanels, ThemeWorkspace};
use craft_ui::contract::ShowContainer as _;
use craft_ui::layout_components::Row;
use craft_ui::testing::{Fixture, input, trial};
use egui::Vec2;
use std::cell::RefCell;
use std::collections::BTreeSet;
use std::rc::Rc;
use std::sync::Arc;

fn appearance() -> Appearance {
    Appearance { mode: Mode::Dark, contrast: Contrast::Standard, size: Size::Compact, text_size: TextSize::Small, reduced_motion: false }
}

/// The Roles panel over an editable session with both modes; its edits are applied in the frame they are sent.
struct Roles {
    fixture: Fixture,
    workspace: Rc<RefCell<ThemeWorkspace>>,
    theme: ThemeId,
}

impl Roles {
    fn new() -> Roles {
        let workspace = Rc::new(RefCell::new(ThemeWorkspace::new()));
        let theme = workspace.borrow_mut().sessions.open(two_mode_session()).id().clone();
        let (shown, id) = (Rc::clone(&workspace), theme.clone());
        let mut fixture = Fixture::new(move |ui| {
            let mut workspace = shown.borrow_mut();
            let mut panels = ThemePanels::new(&mut workspace, &id, appearance());
            Row::new().fill().show(ui, |ui, _| panels.show(ui, ThemePanel::Roles));
            let edits = panels.into_output().edits;
            workspace.apply(&id, edits);
        });
        fixture.room(Vec2::new(600.0, 6000.0)).motion(MotionMode::Reduced).settle();
        Roles { fixture, workspace, theme }
    }

    fn draft(&self) -> Arc<ThemeDef> {
        Arc::clone(&**self.workspace.borrow().sessions.get(&self.theme).expect("the session is open").draft())
    }

    fn search(&mut self, text: &str) {
        let field = self.fixture.by_label("Search roles").expect("the search is shown");
        self.fixture.click(&field);
        self.fixture.key(egui::Key::A, egui::Modifiers::COMMAND).frame(vec![input::text(text)]).settle();
    }

    fn click(&mut self, label: &str) {
        let target = self.fixture.by_label(label).unwrap_or_else(|| panic!("no control named {label:?}"));
        self.fixture.click(&target).settle();
    }

    fn undo(&mut self) {
        let stepped = self.workspace.borrow_mut().sessions.get_mut(&self.theme).expect("the session is open").step(Step::Undo);
        assert!(stepped, "there is a step to undo");
        self.fixture.settle();
    }

    fn pin(&self, mode: Mode, token: ColorToken) -> Option<Rgba> {
        match read(&self.draft(), &Key::Pin(PinSlot::theme(), mode, token)) {
            Some(Value::Pin(entry)) => entry.color,
            _ => None,
        }
    }

    /// The roles whose rows the panel lists.
    fn listed(&self) -> BTreeSet<&'static str> {
        ColorToken::ALL.iter().map(|token| token.path()).filter(|path| self.fixture.by_label(path).is_some()).collect()
    }
}

fn explained(theme: &ThemeDef, mode: Mode) -> craft_theme::Explained {
    explain(theme, Appearance { mode, ..appearance() }, None)
}

#[trial]
fn the_link_toggle_sets_a_following_role_by_hand_at_its_current_value_as_one_undo_step() {
    let mut roles = Roles::new();
    let token = ColorToken::SurfaceRaised;
    let before = roles.draft();
    let values = [Mode::Light, Mode::Dark].map(|mode| explained(&before, mode).resolved.tokens.color(token));
    let rule = derived_code(explained(&before, Mode::Dark).colors.iter().find(|origin| origin.token == token).expect("the role is explained"));
    roles.search(token.path());
    roles.click(&format!("Follows {rule}. Set {} by hand", token.path()));
    assert_eq!(roles.pin(Mode::Light, token), Some(values[0]), "light is set at its current value");
    assert_eq!(roles.pin(Mode::Dark, token), Some(values[1]), "and dark at its own");
    roles.click(&format!("Set by hand. Make {} follow {rule}", token.path()));
    assert_eq!((roles.pin(Mode::Light, token), roles.pin(Mode::Dark, token)), (None, None), "the broken link follows the source again");
    roles.undo();
    assert!(roles.pin(Mode::Light, token).is_some() && roles.pin(Mode::Dark, token).is_some(), "one undo brings back both pins");
    roles.undo();
    assert_eq!(*roles.draft(), *before, "and one more undoes the first step");
}

#[trial]
fn the_seed_filter_lists_exactly_what_the_seed_drives() {
    let mut roles = Roles::new();
    let draft = roles.draft();
    roles.workspace.borrow_mut().selection.edit(|selected| selected.select(Selection::Seed(Seed::Accent)));
    roles.fixture.settle();
    roles.click("Filter to accent");
    let mut driven = BTreeSet::new();
    for mode in [Mode::Light, Mode::Dark] {
        let graph = DependencyGraph::from_explained(&explained(&draft, mode));
        driven.extend(graph.driven_by(Seed::Accent).into_iter().map(|driven| driven.token.path()));
    }
    assert!(!driven.is_empty() && driven.len() < ColorToken::ALL.len(), "the seed drives some roles, not all");
    assert_eq!(roles.listed(), driven);
}

#[trial]
fn hex_search_finds_roles_by_resolved_colour() {
    let mut roles = Roles::new();
    let draft = roles.draft();
    let (light, dark) = (explained(&draft, Mode::Light), explained(&draft, Mode::Dark));
    let token = ColorToken::SurfaceRaised;
    let in_dark = dark.resolved.tokens.color(token).to_hex();
    roles.search(&in_dark.to_lowercase());
    let listed = roles.listed();
    assert!(listed.contains(token.path()), "the role is found by its dark colour");
    let other = ColorToken::ALL
        .iter()
        .find(|other| [&light, &dark].iter().all(|e| !e.resolved.tokens.color(**other).to_hex().eq_ignore_ascii_case(&in_dark)))
        .expect("some role has another colour");
    assert!(!listed.contains(other.path()), "a role of another colour is not");
    let in_light = light.resolved.tokens.color(ColorToken::TextNormal).to_hex();
    roles.search(&in_light);
    assert!(roles.listed().contains(ColorToken::TextNormal.path()), "a light colour finds its role too");
}

#[trial]
fn source_codes_read_as_steps_roles_and_hex() {
    let theme = two_mode_session().draft().as_ref().clone();
    let code = |theme: &ThemeDef, token: ColorToken| {
        source_code(explained(theme, Mode::Dark).colors.iter().find(|origin| origin.token == token).expect("the role is explained")).code
    };
    let step = code(&theme, ColorToken::StateSelected);
    assert!(step.starts_with("neutral-") || step.starts_with("accent-"), "a role on a scale reads as its step, not {step}");
    let color = Rgba::rgb(0x3A, 0x3A, 0x3A);
    let by_hand = apply(&theme, &Edit::SetPin { slot: PinSlot::theme(), mode: Mode::Dark, token: ColorToken::SurfacePanel, color }).expect("valid");
    assert!(code(&by_hand, ColorToken::SurfacePanel).eq_ignore_ascii_case("#3A3A3A"));
    let followed = apply(
        &theme,
        &Edit::SetReference { slot: PinSlot::theme(), mode: Mode::Dark, token: ColorToken::SurfaceRaised, target: ColorToken::StateSelected },
    )
    .expect("valid");
    assert_eq!(code(&followed, ColorToken::SurfaceRaised), "state.selected");
}

#[trial]
fn a_role_the_contrast_pass_moved_reads_from_its_step_to_the_step_it_landed_on() {
    let mut moved = 0;
    for theme in craft_theme::builtins() {
        for mode in [Mode::Light, Mode::Dark] {
            let explained = explained(theme, mode);
            for origin in explained.colors.iter().filter(|origin| origin.contrast_move.is_some()) {
                let Some((seed, from)) = rule_step(origin.source) else { continue };
                let code = moved_code(origin, &explained.ramps).expect("a moved role with a step has a code");
                assert!(code.starts_with(&step_code(seed, from)), "{} reads {code}", origin.token.path());
                moved += 1;
            }
        }
    }
    assert!(moved > 0, "some built-in role is moved by the pass");
}

fn photocraft() -> AppId {
    AppId::parse("photocraft").expect("an app id")
}

fn app_slot() -> PinSlot {
    PinSlot { app: Some(photocraft()), high_contrast: false }
}

#[trial]
fn in_an_app_scope_the_link_toggle_writes_the_app_slot_and_adds_its_section_in_one_undo_step() {
    let mut roles = Roles::new();
    let token = ColorToken::SurfaceRaised;
    let before = roles.draft();
    let rule = derived_code(explained(&before, Mode::Dark).colors.iter().find(|origin| origin.token == token).expect("the role is explained"));
    roles.workspace.borrow_mut().app.edit(|app| *app = Some(photocraft()));
    roles.search(token.path());
    roles.click(&format!("Follows {rule}. Set {} by hand", token.path()));
    let draft = roles.draft();
    assert!(matches!(read(&draft, &Key::Pin(app_slot(), Mode::Dark, token)), Some(Value::Pin(_))), "the app's slot holds the pin");
    assert_eq!(roles.pin(Mode::Dark, token), None, "the theme's pins are unchanged");
    assert!(draft.apps.contains_key(&photocraft()), "the section was added");
    roles.undo();
    assert_eq!(*roles.draft(), *before, "one undo removes the pin and the section");
}

#[trial]
fn the_set_in_this_app_filter_lists_exactly_the_apps_pins() {
    let mut roles = Roles::new();
    let token = ColorToken::SurfaceRaised;
    let pinned = Edit::SetPin { slot: app_slot(), mode: Mode::Dark, token, color: Rgba::rgb(10, 20, 30) };
    roles.workspace.borrow_mut().apply(&roles.theme, vec![craft_theme_editor::SessionEdit::set(pinned, "Pin")]);
    roles.workspace.borrow_mut().app.edit(|app| *app = Some(photocraft()));
    roles.fixture.settle();
    roles.click("Filter");
    roles.click("Set in photocraft");
    assert_eq!(roles.listed(), BTreeSet::from([token.path()]));
}

#[trial]
fn a_value_the_app_sets_is_marked_with_the_apps_icon_not_its_id_text() {
    let mut roles = Roles::new();
    let token = ColorToken::SurfaceRaised;
    let pinned = Edit::SetPin { slot: app_slot(), mode: Mode::Dark, token, color: Rgba::rgb(10, 20, 30) };
    roles.workspace.borrow_mut().apply(&roles.theme, vec![craft_theme_editor::SessionEdit::set(pinned, "Pin")]);
    roles.workspace.borrow_mut().app.edit(|app| *app = Some(photocraft()));
    roles.search(token.path());
    assert!(roles.fixture.by_label("photocraft").is_some(), "the row carries the app's icon, named by the app");
    assert!(!roles.fixture.texts().iter().any(|painted| painted.text == "photocraft"), "the app's id is no text of the row");
}
