//! The editor core: compound edits in a scope and in linked modes, the selection's history, and a theme's base.

use crate::fixtures::two_mode_session;
use craft_behavior::edit_history::Step;
use craft_behavior::{GestureId, MotionMode};
use craft_theme::edit::{Edit, Key, PinSlot, Seed};
use craft_theme::{AppId, Appearance, ColorToken, Contrast, Mode, Rgba, Size, TextSize, ThemeDef};
use craft_theme_editor::{ModeLink, Modes, RoleWrite, Scope, Selection, SessionEdit, ThemePanel, ThemePanels, ThemeWorkspace, role_edit, seed_edit};
use craft_ui::contract::ShowContainer as _;
use craft_ui::layout_components::Row;
use craft_ui::testing::{Fixture, input, trial};
use egui::Vec2;
use std::cell::RefCell;
use std::rc::Rc;

const TOKEN: ColorToken = ColorToken::SurfacePanel;
const RED: Rgba = Rgba::rgb(0xC0, 0x30, 0x30);

fn app() -> AppId {
    AppId::parse("photocraft").expect("photocraft is an app id")
}

/// The colour pin `theme` holds for `TOKEN` in `slot` and `mode`.
fn pin(theme: &ThemeDef, slot: &PinSlot, mode: Mode) -> Option<Rgba> {
    let pins = match &slot.app {
        None if slot.high_contrast => &theme.high_contrast,
        None => &theme.pins,
        Some(app) => {
            let app = theme.apps.get(app)?;
            if slot.high_contrast { &app.high_contrast } else { &app.pins }
        }
    };
    pins.get(mode).colors.get(&TOKEN).copied()
}

#[trial]
fn a_linked_role_edit_writes_both_modes_in_one_step() {
    let mut session = two_mode_session();
    let scope = Scope::new(None, Contrast::Standard);
    let slot = scope.slot();
    let red = role_edit(session.draft(), &scope, Modes::Linked, TOKEN, RoleWrite::Color(RED));
    session.edit(SessionEdit::set(red, "Panel")).unwrap();
    for mode in [Mode::Light, Mode::Dark] {
        assert_eq!(pin(session.draft(), &slot, mode), Some(RED), "{mode:?} holds the pin");
    }
    assert!(session.step(Step::Undo), "one step");
    assert!([Mode::Light, Mode::Dark].iter().all(|mode| pin(session.draft(), &slot, *mode).is_none()), "the undo removes both");
    assert!(!session.can_undo());

    // A drag of a linked value shows both modes while it runs, and is one step.
    let drag = GestureId::new(7);
    session.edit(SessionEdit::begin(drag, "Panel")).unwrap();
    session.edit(SessionEdit::update(drag, role_edit(session.draft(), &scope, Modes::Linked, TOKEN, RoleWrite::Color(RED)))).unwrap();
    assert!([Mode::Light, Mode::Dark].iter().all(|mode| pin(session.shown(), &slot, *mode) == Some(RED)), "the live value has both");
    session.edit(SessionEdit::commit(drag)).unwrap();
    assert!(session.step(Step::Undo) && !session.can_undo(), "the drag is one step");

    // Unlinked, an edit writes the mode it is made in.
    let dark = role_edit(session.draft(), &scope, Modes::of(ModeLink::Unlinked, Mode::Dark), TOKEN, RoleWrite::Color(RED));
    session.edit(SessionEdit::set(dark, "Panel")).unwrap();
    assert_eq!(pin(session.draft(), &slot, Mode::Dark), Some(RED));
    assert_eq!(pin(session.draft(), &slot, Mode::Light), None, "light is unchanged");
}

#[trial]
fn a_refused_compound_writes_nothing() {
    let mut workspace = ThemeWorkspace::new();
    let id = workspace.sessions.open(two_mode_session()).key();
    let scope = Scope::new(None, Contrast::Standard);
    // `surface.raised` follows `TOKEN` in dark only; `TOKEN` following it in both modes closes a loop in dark.
    let follow = Edit::SetReference { slot: PinSlot::theme(), mode: Mode::Dark, token: ColorToken::SurfaceRaised, target: TOKEN };
    workspace.apply(&id, vec![SessionEdit::set(follow, "Follow")]);
    let before = workspace.sessions.get(&id).unwrap().draft().clone();
    let draft = &**workspace.sessions.get(&id).unwrap().draft();
    let back = role_edit(draft, &scope, Modes::Linked, TOKEN, RoleWrite::Reference(ColorToken::SurfaceRaised));
    workspace.apply(&id, vec![SessionEdit::set(back, "Follow")]);
    let session = workspace.sessions.get(&id).unwrap();
    assert_eq!(**session.draft(), *before, "neither mode is written");
    let refusal = (**session.refused()).clone().expect("the compound is refused");
    assert_eq!(refusal.keys, [Mode::Light, Mode::Dark].map(|mode| Key::Pin(PinSlot::theme(), mode, TOKEN)), "the refusal names both values");
}

#[trial]
fn an_app_scoped_edit_adds_and_prunes_the_app_section() {
    let mut session = two_mode_session();
    assert!(!session.draft().apps.contains_key(&app()), "the theme has no section for the app");
    let scope = Scope::new(Some(app()), Contrast::Standard);
    let red = role_edit(session.draft(), &scope, Modes::Linked, TOKEN, RoleWrite::Color(RED));
    session.edit(SessionEdit::set(red, "Panel")).unwrap();
    assert_eq!(pin(session.draft(), &scope.slot(), Mode::Dark), Some(RED), "the app holds the pin");
    assert_eq!(pin(session.draft(), &PinSlot::theme(), Mode::Dark), None, "the theme's pins are unchanged");
    assert!(session.step(Step::Undo) && !session.can_undo(), "the section and the pin are one step");
    assert!(!session.draft().apps.contains_key(&app()), "the undo removes the section");

    session.step(Step::Redo);
    let follow = role_edit(session.draft(), &scope, Modes::Linked, TOKEN, RoleWrite::Follow);
    session.edit(SessionEdit::set(follow, "Panel")).unwrap();
    assert!(!session.draft().apps.contains_key(&app()), "the last value gone, the section goes");

    let high = Scope::new(Some(app()), Contrast::High);
    let red = role_edit(session.draft(), &high, Modes::One(Mode::Dark), TOKEN, RoleWrite::Color(RED));
    session.edit(SessionEdit::set(red, "Panel")).unwrap();
    assert_eq!(pin(session.draft(), &high.slot(), Mode::Dark), Some(RED), "high contrast writes the app's high-contrast pins");
    assert_eq!(pin(session.draft(), &scope.slot(), Mode::Dark), None, "and not its standard ones");
}

#[trial]
fn a_linked_seed_edit_drops_the_mode_override() {
    let mut session = two_mode_session();
    let dark = seed_edit(session.draft(), Modes::One(Mode::Dark), Seed::Accent, RED);
    session.edit(SessionEdit::set(dark, "Accent")).unwrap();
    assert_eq!(session.draft().mode_seeds.dark.accent, Some(RED), "unlinked writes the mode's own value");
    let blue = Rgba::rgb(0x30, 0x60, 0xC0);
    let both = seed_edit(session.draft(), Modes::Linked, Seed::Accent, blue);
    session.edit(SessionEdit::set(both, "Accent")).unwrap();
    for mode in [Mode::Light, Mode::Dark] {
        assert_eq!(session.draft().seeds_for(mode).accent, blue, "{mode:?} shows the linked seed");
    }
    assert_eq!(session.draft().mode_seeds.dark.accent, None, "the override is gone");
}

/// The Tokens panel over a library session; the browser writes the workspace's selection.
struct Tokens {
    fixture: Fixture,
    workspace: Rc<RefCell<ThemeWorkspace>>,
}

impl Tokens {
    fn new() -> Tokens {
        let workspace = Rc::new(RefCell::new(ThemeWorkspace::new()));
        let theme = workspace.borrow_mut().sessions.open(two_mode_session()).key();
        let appearance =
            Appearance { mode: Mode::Dark, contrast: Contrast::Standard, size: Size::Compact, text_size: TextSize::Small, reduced_motion: false };
        let shown = Rc::clone(&workspace);
        let mut fixture = Fixture::new(move |ui| {
            let mut workspace = shown.borrow_mut();
            let mut panels = ThemePanels::new(&mut workspace, &theme, appearance);
            Row::new().fill().show(ui, |ui, _| panels.show(ui, ThemePanel::Tokens));
        });
        fixture.room(Vec2::new(500.0, 900.0)).motion(MotionMode::Reduced).settle();
        Tokens { fixture, workspace }
    }

    /// Filters the list to `token` and clicks its row.
    fn pick(&mut self, token: ColorToken) {
        let field = self.fixture.by_label("Filter by path").expect("the filter is shown");
        self.fixture.click(&field);
        self.fixture.key(egui::Key::A, egui::Modifiers::COMMAND).frame(vec![input::text(token.path())]).frame(Vec::new());
        let row = self.fixture.by_label(token.path()).unwrap_or_else(|| panic!("`{}` is listed", token.path()));
        self.fixture.click(&row);
    }

    fn selected(&self) -> Selection {
        self.workspace.borrow().selection.get().clone()
    }
}

#[trial]
fn the_selection_steps_back_and_forward() {
    let mut tokens = Tokens::new();
    tokens.pick(ColorToken::SurfacePanel);
    tokens.pick(ColorToken::SurfaceRaised);
    assert_eq!(tokens.selected(), Selection::Role(ColorToken::SurfaceRaised));
    let mut selection = (*tokens.workspace.borrow().selection).clone();
    assert!(selection.back(), "a selection to step back to");
    assert_eq!(*selection.get(), Selection::Role(ColorToken::SurfacePanel));
    assert!(!selection.back(), "nothing before the first");
    assert!(selection.forward());
    assert_eq!(*selection.get(), Selection::Role(ColorToken::SurfaceRaised));
    selection.back();
    selection.select(Selection::Seed(Seed::Accent));
    assert!(!selection.can_forward(), "a new selection drops the forward history");
    selection.select(Selection::Seed(Seed::Accent));
    assert!(selection.back() && !selection.can_back(), "selecting the current one again adds no entry");
}
