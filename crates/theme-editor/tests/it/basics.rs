//! The Basics panel over a session: its edits reach the draft as undo steps, "This mode only" writes the shown mode,
//! a refused edit shows at its field, a read-only session takes nothing, and a seed drag runs only Basics.

use crate::fixtures::{library_session, two_mode_session};
use craft_behavior::edit_history::Step;
use craft_behavior::{GestureId, MotionMode};
use craft_host::{AppInfo, Host, ManualJobs};
use craft_theme::edit::ModeLink;
use craft_theme::edit::{Edit, Key, PinSlot, Seed, ShapeField};
use craft_theme::graph::DependencyGraph;
use craft_theme::{
    AppId, AppSizes, Appearance, ColorToken, Contrast, EdgeSeed, Mode, Radius, Rgba, Size, TextSize, ThemeDef, ThemeId, builtins, explain_sized,
};
use craft_theme_editor::{LibraryHost, Selection, SessionEdit, ShapeKey, ThemePanel, ThemePanels, ThemeSession, ThemeWorkspace};
use craft_theme_store::{Store, StoreOptions, SuiteClient, SuiteDir, SuiteWatch};
use craft_ui::contract::{Role, ShowContainer as _};
use craft_ui::layout_components::Row;
use craft_ui::runtime::pending::finish_jobs;
use craft_ui::testing::{Fixture, MemoRun, input, last_frame_derived_builds, last_frame_memo_runs, last_pass_memo_runs, trial};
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
        Editor::with(session, &[ThemePanel::Basics], Vec2::new(480.0, 1600.0), None)
    }

    /// Basics beside Tokens, Detail and Problems over `session`; settled, the first sweep landed.
    fn all(session: ThemeSession) -> Editor {
        Editor::with(session, &[ThemePanel::Basics, ThemePanel::Roles, ThemePanel::Inspector, ThemePanel::Problems], Vec2::new(1600.0, 1600.0), None)
    }

    fn with(session: ThemeSession, shown_panels: &'static [ThemePanel], room: Vec2, library: Option<&SuiteClient>) -> Editor {
        let workspace = Rc::new(RefCell::new(ThemeWorkspace::new()));
        if let Some(client) = library {
            let workspace = &mut *workspace.borrow_mut();
            LibraryHost::new().refresh(&mut workspace.library, client, &craft_theme_editor::ThemeList::default());
        }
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
        self.click("accent");
        self.click("Hex color");
        self.retype(hex);
    }

    /// Overrides accent.solid in the shown mode, which the trial theme leaves to its seed.
    fn pin_accent_solid(&mut self) {
        let pin = Edit::SetPin { slot: PinSlot::theme(), mode: Mode::Dark, token: ColorToken::AccentSolid, color: Rgba::rgb(0x20, 0x40, 0x80) };
        self.edit(SessionEdit::set(pin, "Pin"));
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

    /// How many views whose props type name contains `view` ran in the last frame, each counted once.
    fn views_ran(&self, view: &str) -> usize {
        let ran: BTreeSet<_> = last_frame_memo_runs(self.fixture.ctx())
            .into_iter()
            .filter(|(ty, _, run)| *run == MemoRun::Ran && ty.contains(view))
            .map(|(_, id, _)| id.value())
            .collect();
        ran.len()
    }

    /// How many views whose props type name contains `view` ran in the last pass of the last frame (real runs only).
    fn views_ran_in_pass(&self, view: &str) -> usize {
        last_pass_memo_runs(self.fixture.ctx()).into_iter().filter(|(ty, _, run)| *run == MemoRun::Ran && ty.contains(view)).count()
    }

    fn builds(&self) -> u32 {
        last_frame_derived_builds(self.fixture.ctx()).into_iter().map(|(_, n)| n).sum()
    }
}

fn accent_solid(theme: &ThemeDef) -> Rgba {
    let explained = explain_sized(theme, appearance(), None, &AppSizes::default());
    explained.colors.iter().find(|origin| origin.token == ColorToken::AccentSolid).expect("every token is explained").value
}

/// In a 280 pt column the 12 steps of every seed's scale shrink to the column: each step is shown, whole, inside it.
#[trial]
fn the_scale_strips_fit_a_280_point_column() {
    const COLUMN: f32 = 280.0;
    let editor = Editor::with(library_session(), &[ThemePanel::Basics], Vec2::new(COLUMN, 1600.0), None);
    for seed in ["neutral", "accent", "good", "warn", "bad", "info"] {
        for step in 1..=12 {
            let name = format!("{seed}-{step}");
            let cell = editor.fixture.by_label(&name).unwrap_or_else(|| panic!("{name} is shown"));
            assert!(cell.rect.width() > 0.0 && cell.rect.right() <= COLUMN + 0.5, "{name} lies in the column: {:?}", cell.rect);
        }
    }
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
fn an_unlinked_seed_edit_writes_the_shown_modes_seed() {
    let mut editor = Editor::new(two_mode_session());
    let saved = editor.draft();
    editor.workspace.borrow_mut().link.edit(|link| *link = ModeLink::Unlinked);
    editor.type_accent("20c060");
    let draft = editor.draft();
    assert_eq!(draft.mode_seeds.dark.accent, Some(Rgba::rgb(0x20, 0xc0, 0x60)), "the shown mode gets its own seed");
    assert_eq!(draft.seeds.accent, saved.seeds.accent, "the shared seed stays");
    assert_eq!(draft.mode_seeds.light, saved.mode_seeds.light, "the other mode stays");
}

#[trial]
fn the_seed_wells_take_no_edit_while_an_app_is_in_scope() {
    let mut editor = Editor::new(library_session());
    let saved = editor.draft();
    *editor.workspace.borrow_mut().app = Some(craft_theme::AppId::parse("photocraft").unwrap());
    editor.fixture.settle();
    editor.click("accent");
    assert!(editor.fixture.by_label("Hex color").is_none(), "the well does not open its picker");
    assert_eq!(editor.draft().seeds, saved.seeds, "the seeds are as saved");
    *editor.workspace.borrow_mut().app = None;
    editor.fixture.settle();
    editor.click("accent");
    assert!(editor.fixture.by_label("Hex color").is_some(), "in all apps the well opens it");
}

#[trial]
fn clicking_a_seed_selects_it() {
    let mut editor = Editor::new(library_session());
    editor.click("accent seed");
    assert_eq!(editor.workspace.borrow().selection.get(), &Selection::Seed(Seed::Accent));
}

#[trial]
fn a_seed_whose_roles_fail_contrast_shows_the_count() {
    let mut editor = Editor::new(library_session());
    let failing = |theme: &ThemeDef| {
        let explained = explain_sized(theme, appearance(), None, &AppSizes::default());
        let graph = DependencyGraph::from_explained(&explained);
        let driven: Vec<_> = graph.driven_by(Seed::Accent).into_iter().map(|d| d.token).collect();
        explained.resolved.warnings.iter().filter(|c| driven.contains(&c.fg) || driven.contains(&c.bg)).count()
    };
    let shown = |editor: &Editor, count: usize| editor.fixture.texts().iter().any(|painted| painted.text == count.to_string());
    let before = failing(&editor.draft());
    editor.edit(SessionEdit::set(
        Edit::SetPin { slot: PinSlot::theme(), mode: Mode::Dark, token: ColorToken::TextOnAccent, color: accent_solid(&editor.draft()) },
        "Pin",
    ));
    let after = failing(&editor.draft());
    assert!(after > before, "the pin makes accent text fail");
    assert!(shown(&editor, after), "the Accent row shows its failing count");
}

#[trial]
fn buttons_edit_button_radius_in_one_undo_step_and_full_writes_full() {
    let mut editor = Editor::new(library_session());
    let saved = editor.draft();
    editor.click("Full");
    let off = editor.draft().shape.and_then(|s| s.button_radius).expect("Full off writes a number");
    assert!(off < Radius::Full.px());
    editor.click("Buttons");
    editor.retype("3");
    assert_eq!(editor.draft().shape.and_then(|s| s.button_radius), Some(3.0));
    editor.click("Full");
    assert_eq!(editor.draft().shape.and_then(|s| s.button_radius), Some(Radius::Full.px()), "Full is stored as full");
    let mut workspace = editor.workspace.borrow_mut();
    let session = workspace.sessions.get_mut(&editor.theme).expect("the session is open");
    let mut steps = 0;
    while session.can_undo() {
        assert!(session.step(Step::Undo));
        steps += 1;
    }
    assert!(steps >= 2, "the edits were steps of their own");
    assert_eq!(**session.draft(), saved, "undo restores the saved theme");
}

#[trial]
fn popups_and_panels_write_their_offset_keys() {
    let mut editor = Editor::new(library_session());
    editor.click("Popups");
    editor.retype("2");
    editor.click("Panels");
    editor.retype("3");
    let offset = editor.draft().shape.and_then(|s| s.radius_offset).expect("the offsets are written");
    assert_eq!((offset.surface, offset.panel, offset.control), (Some(2.0), Some(3.0), None));
    assert_eq!(editor.workspace.borrow().selection.get(), &Selection::Shape(ShapeKey::Panels));
}

/// Typing into one shape field runs that field's row and no other part of the form: in every frame of the edit, the
/// commit's included, one shape row runs and the seed rows, the sizes and the icons replay.
#[trial]
fn typing_in_one_shape_field_runs_only_its_row() {
    let mut editor = Editor::new(library_session());
    editor.click("Popups");
    let release = |key| egui::Event::Key { key, physical_key: None, pressed: false, repeat: false, modifiers: Modifiers::NONE };
    let frames = [
        vec![input::key_press(Pressed::A, Modifiers::COMMAND)],
        vec![release(Pressed::A)],
        vec![input::text("2")],
        vec![input::key_press(Pressed::Enter, Modifiers::NONE)],
        vec![release(Pressed::Enter)],
    ];
    const COMMIT: usize = 3;
    for (at, events) in frames.into_iter().enumerate() {
        editor.fixture.frame(events);
        assert_eq!(editor.views_ran_in_pass("::ShapeRowView<"), 1, "frame {at} runs the Popups row alone");
        for other in ["::SeedRow<", "::SizesView", "::IconsView<", "::HeaderView"] {
            assert_eq!(editor.views_ran_in_pass(other), 0, "frame {at} replays {other}");
        }
        // The commit's new draft gives the form a new key, and the containers in it measure their rows afresh; every
        // other frame calls no view but the Popups row.
        if at != COMMIT {
            let calls: usize =
                ["::ShapeRowView<", "::SeedRow<", "::SizesView", "::IconsView<", "::HeaderView"].iter().map(|view| editor.views_ran(view)).sum();
            assert_eq!(calls, 1, "frame {at} calls the Popups row alone");
        }
    }
    let offset = editor.draft().shape.and_then(|s| s.radius_offset).expect("the offset is written");
    assert_eq!(offset.surface, Some(2.0));
}

#[trial]
fn a_changed_shape_field_reverts_to_the_saved_value() {
    let mut editor = Editor::new(library_session());
    let saved = editor.draft();
    editor.click("Controls");
    editor.retype("2");
    assert_ne!(editor.draft(), saved);
    editor.click("Revert Controls");
    assert_eq!(editor.draft().shape, saved.shape, "the revert writes the saved shape back");
}

#[trial]
fn in_an_apps_scope_the_shape_rows_write_the_apps_shape() {
    let app = AppId::parse("wordcraft").expect("an app id");
    let mut editor = Editor::new(library_session());
    editor.workspace.borrow_mut().app.edit(|at| *at = Some(app.clone()));
    editor.fixture.frame(Vec::new());
    editor.click("Controls");
    editor.retype("2");
    let draft = editor.draft();
    let own = draft.apps.get(&app).and_then(|a| a.shape).and_then(|s| s.radius_offset).expect("the app has its own offset");
    assert_eq!(own.control, Some(2.0));
    assert_eq!(draft.shape.and_then(|s| s.radius_offset).and_then(|o| o.control), None, "the theme's shape stays");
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
    // The focus stays in the width field.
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
    for label in ["Bevel", "Tab"] {
        editor.click(label);
    }
    editor.click("accent");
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

const ROUNDED_PACK: &str = r#"{"schema":"craft-icon-pack","schema_version":1,"id":"rounded","name":"Rounded","icons":{"close":"<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 24 24\"><rect x=\"4\" y=\"4\" width=\"16\" height=\"16\"/></svg>"}}"#;

/// The Icons select offers the library's packs by name, and picking one names it in the draft. Once the pick's
/// animations end, idle frames run no view and derive nothing.
#[trial]
fn the_basics_icons_select_lists_a_library_pack_and_idle_frames_do_no_pack_work() {
    let tmp = tempfile::tempdir().unwrap();
    let mut store = Store::open(&SuiteDir::at(tmp.path()), StoreOptions::new("test 1.0"));
    store.import_icon_pack(ROUNDED_PACK.as_bytes(), false).unwrap();
    let client = SuiteClient::new(SuiteWatch::inline(store, || {}));
    let mut editor = Editor::with(library_session(), &[ThemePanel::Basics], Vec2::new(480.0, 1600.0), Some(&client));
    let select = editor
        .fixture
        .by_role(Role::COMBO_BOX)
        .into_iter()
        .find(|select| editor.fixture.tree().name_of(select.node) == Some("Icons"))
        .expect("Basics has the Icons select");
    editor.fixture.click(&select).settle();
    editor.click("Rounded");
    editor.fixture.settle();
    assert_eq!(editor.draft().icon_pack, Some(craft_theme::IconPackId::parse_user("rounded").unwrap()), "the draft names the pack");
    for _ in 0..30 {
        if !editor.fixture.repaint_requested() {
            break;
        }
        editor.fixture.idle(1);
    }
    for _ in 0..2 {
        editor.fixture.idle(1);
        let ran: Vec<_> =
            last_frame_memo_runs(editor.fixture.ctx()).into_iter().filter(|(_, _, run)| *run == MemoRun::Ran).map(|(name, ..)| name).collect();
        assert!(ran.is_empty(), "an idle frame runs no view: {ran:?}");
        assert_eq!(editor.builds(), 0, "an idle frame derives nothing");
    }
}

#[trial]
fn in_an_apps_scope_the_controls_selector_writes_the_apps_derivation_and_a_field_reverts_with_its_arrow() {
    let app = AppId::parse("wordcraft").expect("an app id");
    let mut editor = Editor::new(library_session());
    editor.workspace.borrow_mut().app.edit(|at| *at = Some(app.clone()));
    editor.fixture.frame(Vec::new());
    editor.click("distinct");
    assert_eq!(editor.draft().apps[&app].controls, craft_theme::ControlDerivation::Distinct);
    editor.click("Controls");
    editor.retype("2");
    editor.click("Revert Controls");
    let draft = editor.draft();
    assert_eq!(draft.apps[&app].shape.and_then(|s| s.radius_offset).and_then(|o| o.control), None, "the app's field is back to the theme's");
}

#[trial]
fn editing_a_seed_selects_it_and_its_row_counts_its_overrides() {
    let mut editor = Editor::new(library_session());
    editor.pin_accent_solid();
    assert!(editor.shows("1 override"), "a built-in pins accent.solid, so the accent row counts its override");
    editor.workspace.borrow_mut().selection.edit(|selection| selection.select(Selection::Seed(Seed::Neutral)));
    editor.type_accent("e0306a");
    assert_eq!(editor.workspace.borrow().selection.get(), &Selection::Seed(Seed::Accent), "the edit selects the seed");
}

#[trial]
fn a_seed_row_s_button_clears_its_overrides_in_one_undo_step() {
    let mut editor = Editor::new(library_session());
    editor.pin_accent_solid();
    let saved = editor.draft();
    editor.click("Clear overrides: accent drives these again");
    assert!(!editor.shows("1 override"), "the count goes away");
    let draft = editor.draft();
    assert_ne!(draft.pins, saved.pins, "the pins the accent would drive are gone");
    let mut workspace = editor.workspace.borrow_mut();
    let session = workspace.sessions.get_mut(&editor.theme).expect("the session is open");
    assert!(session.step(Step::Undo));
    assert_eq!(**session.draft(), saved, "one undo restores the theme");
}

/// The tooltip of a control in a memoized shape row hangs from the control, at its start edge just below it, also
/// after the pointer left the row and the row replayed.
#[trial]
fn a_basics_row_tooltip_hangs_from_its_control_after_the_row_replays() {
    use craft_ui::contract::tooltip::DELAY;
    use craft_ui::testing::pointer;
    let mut editor = Editor::with(library_session(), &[ThemePanel::Basics], Vec2::new(280.0, 1400.0), None);
    editor.click("Full");
    editor.fixture.settle();
    let revert = editor.fixture.by_label("Revert Buttons").expect("the edited row offers Revert").rect;
    let away = editor.fixture.by_label("neutral").expect("the neutral seed").rect.center();
    for _ in 0..2 {
        let fixture = &mut editor.fixture;
        fixture.frame(vec![pointer::moved(revert.center())]);
        fixture.advance(DELAY).settle();
        let tip = fixture.by_role(Role::TOOLTIP).first().map(|tip| tip.rect).expect("Revert shows its tooltip");
        assert!((tip.min.x - revert.min.x).abs() <= 1.0, "the tooltip at {tip:?} starts at its control at {revert:?}");
        assert!(tip.min.y >= revert.max.y - 1.0 && tip.min.y <= revert.max.y + 12.0, "and hangs just below it");
        fixture.frame(vec![pointer::moved(away)]);
        fixture.advance(DELAY).settle().idle(2);
    }
}

/// The labels of the Shape rows, in order.
const SHAPE_ROWS: [&str; 8] = ["Controls", "Popups", "Windows", "Panels", "Buttons", "Edge", "Knob", "Wells"];

/// Every node the panel shows, by key, with its name and rect.
fn node_rects(fixture: &Fixture) -> Vec<(craft_ui::testing::access::NodeKey, Option<String>, egui::Rect)> {
    let tree = fixture.tree();
    tree.keys().into_iter().filter_map(|key| Some((key, tree.name_of(key).map(str::to_owned), tree.bounds_of(key)?))).collect()
}

/// Nothing in Basics moves while the pointer crosses the Shape rows: the rows are memoized views in one label column,
/// and the column stays as wide as its widest label whichever rows run as the pointer passes.
#[trial]
fn shape_rows_hold_still_while_the_pointer_crosses_them() {
    use craft_ui::testing::pointer;
    let mut editor = Editor::with(library_session(), &[ThemePanel::Basics], Vec2::new(280.0, 1400.0), None);
    let settled = node_rects(&editor.fixture);
    let rows: Vec<egui::Pos2> = SHAPE_ROWS
        .iter()
        .map(|label| settled.iter().find(|(_, name, _)| name.as_deref() == Some(*label)).map(|(_, _, rect)| rect.center()))
        .map(|at| at.expect("Basics shows every Shape row"))
        .collect();
    for (label, at) in SHAPE_ROWS.iter().zip(rows) {
        for _ in 0..2 {
            // The panel measures its rows again in this frame, as a rerun pass does in the app, while the pointer runs
            // the rows it touches.
            craft_ui::testing::forget_measurements(editor.fixture.ctx());
            editor.fixture.frame(vec![pointer::moved(at)]);
            let now = node_rects(&editor.fixture);
            let moved: Vec<_> = settled
                .iter()
                .filter(|(key, _, rect)| now.iter().find(|(at, _, _)| at == key).is_some_and(|(_, _, now)| now != rect))
                .map(|(_, name, rect)| (name.clone(), *rect))
                .collect();
            assert!(moved.is_empty(), "with the pointer over {label}, these nodes moved: {moved:?}");
        }
    }
}
