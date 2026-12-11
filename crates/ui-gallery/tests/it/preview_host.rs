//! The theme workspaces' preview host, over the context bar or the sides alone with a small scene: the bar and the View
//! commands share one state, each side resolves under its own scope, a held key shows the base in place of the
//! document, and the highlight outlines the traced places of a role.

use craft_behavior::Mixed;
use craft_theme::{AppId, AppOverrides, Appearance, ColorToken, Contrast, Mode, Rgba, Size, TextSize, ThemeDef, Variant, Variants};
use craft_theme_editor::{Inspector, Outlined, RoleUses, Selected, Selection, resolve};
use craft_ui::buttons::Button;
use craft_ui::contract::{CommandSet as _, Props as _, Show as _, ShowContainer as _, ThemeScope};
use craft_ui::display::Text;
use craft_ui::docking::FloatingGroup;
use craft_ui::layout_components::{Row as Line, Stack};
use craft_ui::runtime::access::Role;
use craft_ui::runtime::commands::{CommandStates, FireSource};
use craft_ui::runtime::frame::take_output;
use craft_ui::runtime::inspect::{self, Recorded};
use craft_ui::style::SlotState;
use craft_ui::tabs::{Tab, TabKind};
use craft_ui::testing::style::root_token_resolves;
use craft_ui::testing::{Fixture, MemoRun, input, last_frame_memo_runs, trial};
use craft_ui_gallery::chrome::{ContextBar, Legend, Marked, Menus, SidesLayout, document_tabs, group_places, places, show_sides};
use craft_ui_gallery::viewer::{Preview, PreviewFacts, PreviewModes, PreviewState, Row, Side, ViewCommands};
use egui::{Color32, Key, Modifiers, Ui, vec2};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

/// Two built-in themes with both modes and different accents: the document and its base.
fn themes() -> (Arc<ThemeDef>, Arc<ThemeDef>) {
    let both: Vec<&ThemeDef> = craft_theme::builtins().iter().filter(|theme| theme.variants == Variants::Both).collect();
    let document = both[0];
    let accent = |theme: &ThemeDef| colour(theme, Mode::Light, ColorToken::AccentStrong);
    let base = both.iter().find(|theme| accent(theme) != accent(document)).expect("a built-in with another accent");
    (Arc::new(document.clone()), Arc::new((*base).clone()))
}

/// `token`'s colour in `theme` and `mode`, as a side resolves it.
fn colour(theme: &ThemeDef, mode: Mode, token: ColorToken) -> Color32 {
    let appearance = Appearance { mode, contrast: Contrast::Standard, size: Size::default(), text_size: TextSize::default(), reduced_motion: false };
    let [r, g, b, a] = craft_theme::resolve(theme, appearance, None).tokens.color(token).0;
    Color32::from_rgba_unmultiplied(r, g, b, a)
}

/// The sides of `state` over `document`.
fn sides_of(state: &PreviewState, document: &Arc<ThemeDef>) -> Vec<Side> {
    state.sides(Row::new(ThemeScope::new().theme(Arc::clone(document)), document), None)
}

/// A primary Button, a plain one and a text: the scene of the trials.
fn scene(ui: &mut Ui, _: &Side) {
    Stack::new().show(ui, |ui, _| {
        Button::new("Copy").variant(Variant::PRIMARY).show(ui);
        Button::new("Paste").show(ui);
        Text::new("Clipboard").show(ui);
    });
}

/// The sides of `state` over `document`, with the places of `roles` outlined, in a fixture of their own.
fn host(state: &Rc<RefCell<PreviewState>>, document: Arc<ThemeDef>, roles: Vec<ColorToken>) -> Fixture {
    host_of(state, document, roles, scene)
}

/// [`host`] over the scene `shown`.
fn host_of(state: &Rc<RefCell<PreviewState>>, document: Arc<ThemeDef>, roles: Vec<ColorToken>, mut shown_scene: fn(&mut Ui, &Side)) -> Fixture {
    let shown = Rc::clone(state);
    let mut fixture = Fixture::new(move |ui| {
        let mut state = shown.borrow_mut();
        let sides = sides_of(&state, &document);
        let mut layout = SidesLayout::of(&state);
        layout.traced = true;
        show_sides(ui, &mut layout, &sides, &Marked::new(&roles, &[], None), &mut shown_scene);
        layout.store(&mut state);
    });
    fixture.room(vec2(640.0, 240.0)).settle();
    fixture
}

/// The primary Button's rest fill in the record of `side`.
fn fill(fixture: &Fixture, side: &Side) -> Color32 {
    let recorded = inspect::recorded(fixture.ctx(), side.region()).expect("the side's region ran");
    let button = recorded.elements.iter().find(|element| element.component == "Button" && element.part.is_none()).expect("the button");
    let trace = button.trace.as_ref().expect("the region traces");
    let at =
        trace.slots.iter().position(|slot| slot.slot == "surface.fill" && slot.state == SlotState::Off(craft_theme::State::Rest)).expect("a fill");
    button.colors.as_ref().expect("the region traces")[at].0
}

/// A scope that names an app resolves the app's own pins over the theme: the preview of a role the app sets itself paints
/// the app's value, and without the app it paints the theme's.
#[trial]
fn a_side_under_an_app_scope_paints_the_apps_values() {
    let (theme, _) = themes();
    let app = AppId::parse("wordcraft").expect("an app id");
    let pinned = Rgba::rgb(0x12, 0x9a, 0x34);
    let mut def = (*theme).clone();
    let mut overrides = AppOverrides::default();
    overrides.pins.light.colors.insert(ColorToken::AccentStrong, pinned);
    def.apps.insert(app.clone(), overrides);
    let document = Arc::new(def);
    let painted = |app: Option<&AppId>| {
        let state = Rc::new(RefCell::new(PreviewState::default()));
        state.borrow_mut().modes = PreviewModes::Light;
        let (shown, scope_app) = (Rc::clone(&state), app.cloned());
        let doc = Arc::clone(&document);
        let sides = move |state: &PreviewState| {
            let scope = ThemeScope::new().theme(Arc::clone(&doc));
            let scope = match &scope_app {
                Some(app) => scope.app(app.clone()),
                None => scope,
            };
            state.sides(Row::new(scope, &doc), None)
        };
        let mut fixture = Fixture::new(move |ui| {
            let mut state = shown.borrow_mut();
            let sides = sides(&state);
            let mut layout = SidesLayout::of(&state);
            layout.traced = true;
            show_sides(ui, &mut layout, &sides, &Marked::new(&[], &[], None), &mut scene);
            layout.store(&mut state);
        });
        fixture.room(vec2(640.0, 240.0)).settle();
        let side = state.borrow().sides(Row::new(ThemeScope::new().theme(Arc::clone(&document)), &document), None).remove(0);
        fill(&fixture, &side)
    };
    assert_eq!(painted(Some(&app)), Color32::from_rgb(0x12, 0x9a, 0x34), "the scoped app's pin paints");
    assert_ne!(painted(None), Color32::from_rgb(0x12, 0x9a, 0x34), "the theme's own value paints without the app");
}

/// Choosing an app shows the scene of that app; an app with no scene of its own leaves it.
#[trial]
fn an_app_has_its_scene() {
    let of = |id: &str| Preview::of_app(&AppId::parse(id).expect("an app id"));
    assert_eq!(of("wordcraft"), Some(Preview::Ribbon));
    assert_eq!(of("pdfcraft"), Some(Preview::Reader));
    assert_eq!(of("autocraft"), None);
}

/// Each side stands on the background surface of its own scope, so a scene without a ground of its own (the dark
/// mode's too) shows the theme's background.
#[trial]
fn a_side_paints_the_background_surface() {
    let (document, _) = themes();
    let state = Rc::new(RefCell::new(PreviewState::default()));
    state.borrow_mut().modes = PreviewModes::Both;
    let fixture = host(&state, Arc::clone(&document), Vec::new());
    for side in sides_of(&state.borrow(), &document) {
        let recorded = inspect::recorded(fixture.ctx(), side.region()).expect("the side's region ran");
        assert!(
            recorded.elements.iter().any(|element| element.trace.as_ref().is_some_and(|trace| trace.names(ColorToken::SurfaceBackground))),
            "the {:?} side paints surface.background",
            side.mode
        );
    }
}

/// Clicking Dark in the bar's mode segment sets the mode View › Dark checks, and View › Side by Side selects the side by
/// side entry in it. Each entry shows an icon, its label being its name.
#[trial]
fn the_mode_segment_and_view_mode_share_one_state() {
    let state = Rc::new(RefCell::new((Preview::CanvasApp, PreviewState::default(), None)));
    let shown = Rc::clone(&state);
    let mut fixture = Fixture::new(move |ui| {
        let (scene, look, app) = &mut *shown.borrow_mut();
        ContextBar::new(scene, look, app, &[]).show(ui);
    });
    fixture.room(vec2(900.0, 120.0)).settle();
    let dark = fixture.by_label("Dark").expect("the dark segment");
    fixture.click(&dark).settle();
    assert_eq!(state.borrow().1.modes, PreviewModes::Dark, "the segment sets the preview's modes");
    let mut states = CommandStates::default();
    state.borrow().1.states(&mut states, PreviewFacts::new(Some(Variants::Both), false, false));
    assert_eq!(states.get(&ViewCommands::Dark.into()).and_then(|state| state.is_checked()), Some(true), "View › Dark is checked");
    assert!(state.borrow_mut().1.run(ViewCommands::SideBySide, "", None));
    fixture.settle();
    let tree = fixture.tree();
    let both = fixture
        .by_role(Role::RADIO_BUTTON)
        .into_iter()
        .find(|segment| tree.name_of(segment.node) == Some("Light and dark side by side"))
        .expect("the side by side segment");
    assert_eq!(tree.toggled_of(both.node), Some(Mixed::Same(true)), "the segment shows View › Side by Side");
}

/// While Show Uses outlines a role, the bar's legend shows its swatch, its code and the place count; its × asks to
/// clear the outlines.
#[trial]
fn the_legend_names_the_outlines_and_its_close_asks_to_clear_them() {
    let state = Rc::new(RefCell::new((Preview::CanvasApp, PreviewState::default(), None, false)));
    let shown = Rc::clone(&state);
    let mut fixture = Fixture::new(move |ui| {
        let (scene, look, app, cleared) = &mut *shown.borrow_mut();
        let mut bar = ContextBar::new(scene, look, app, &[]);
        let mut legend = Legend::new("accent.strong", Some(craft_theme::Rgba([40, 90, 200, 255])), 3);
        legend.group = Some("Button \u{203a} surface.fill".to_owned());
        bar.legend = Some(legend);
        *cleared |= bar.show(ui);
    });
    fixture.room(vec2(1200.0, 120.0)).settle();
    assert!(fixture.by_label("accent.strong").is_some(), "the legend names the role");
    assert!(fixture.by_label("3").is_some(), "and counts its places");
    assert!(fixture.by_label("Colour of accent.strong").is_some(), "with its swatch");
    assert!(!state.borrow().3, "nothing asked to clear yet");
    let close = fixture.by_label("Clear outlines").expect("the legend's ×");
    fixture.click(&close).settle();
    assert!(state.borrow().3, "× asks to clear the outlines");
}

/// Nothing is outlined until asked for: selecting a role outlines nothing, Show Uses outlines that role, and any
/// other selection, a step back or the clear ends it.
#[trial]
fn outlines_come_on_request_and_end_with_the_selection() {
    let mut selected = Selected::default();
    selected.select(Selection::Role(ColorToken::AccentStrong));
    assert_eq!(selected.outlined(), None, "a selected role is not outlined");
    selected.outline(Some(Outlined::role(ColorToken::AccentStrong)));
    selected.select(Selection::Role(ColorToken::AccentStrong));
    assert!(selected.outlined().is_some(), "selecting the same role again keeps the outlines");
    selected.select(Selection::Role(ColorToken::SurfacePanel));
    assert_eq!(selected.outlined(), None, "another role ends them");
    selected.outline(Some(Outlined::role(ColorToken::SurfacePanel)));
    assert!(selected.back());
    assert_eq!(selected.outlined(), None, "stepping back ends them");
}

/// Show Uses is off for a seed, which has no one role to outline, and on for a role.
#[trial]
fn show_uses_is_disabled_for_a_seed() {
    let enabled = |seed: bool, outlined: bool| {
        let mut facts = PreviewFacts::new(Some(Variants::Both), false, false);
        facts.seed = seed;
        facts.outlined = outlined;
        let mut states = CommandStates::default();
        PreviewState::default().states(&mut states, facts);
        let state = states.get(&ViewCommands::ShowUses.into()).cloned().expect("the Show Uses state");
        (state.is_enabled(), state.is_checked())
    };
    assert_eq!(enabled(true, false), (false, Some(false)), "a seed disables it");
    assert_eq!(enabled(false, true), (true, Some(true)), "an outlined role checks it");
}

/// With an app chosen the bar names it and counts the roles it sets itself.
#[trial]
fn the_bar_counts_the_chosen_apps_own_roles() {
    let wordcraft = AppId::parse("wordcraft").expect("an app id");
    let state = Rc::new(RefCell::new((Preview::Ribbon, PreviewState::default(), Some(wordcraft.clone()))));
    let shown = Rc::clone(&state);
    let apps = [wordcraft];
    let mut fixture = Fixture::new(move |ui| {
        let (scene, look, app) = &mut *shown.borrow_mut();
        let mut bar = ContextBar::new(scene, look, app, &apps);
        bar.app_roles = Some(17);
        bar.show(ui);
    });
    fixture.room(vec2(1100.0, 120.0)).settle();
    assert!(fixture.texts().iter().any(|run| run.text.contains("17 own roles")), "the bar counts the app's roles");
}

/// The Mode and Contrast segments show icons, named by their labels: the segments are found by those names and no
/// text with them is painted.
#[trial]
fn the_mode_and_contrast_segments_carry_icons_not_text() {
    let state = Rc::new(RefCell::new((Preview::CanvasApp, PreviewState::default(), None)));
    let shown = Rc::clone(&state);
    let mut fixture = Fixture::new(move |ui| {
        let (scene, look, app) = &mut *shown.borrow_mut();
        ContextBar::new(scene, look, app, &[]).show(ui);
    });
    fixture.room(vec2(900.0, 120.0)).settle();
    let names = ["Light", "Dark", "Light and dark side by side", "Standard contrast", "High contrast"];
    for name in names {
        assert!(fixture.by_label(name).is_some(), "the segment {name} is named");
    }
    let painted: Vec<String> = fixture
        .frame_clipped_shapes()
        .into_iter()
        .filter_map(|(_, shape)| match shape {
            egui::Shape::Text(text) => Some(text.galley.job.text.clone()),
            _ => None,
        })
        .collect();
    for name in names {
        assert!(!painted.iter().any(|text| text == name), "{name} is an icon, not painted text: {painted:?}");
    }
}

/// A side's inspected region follows its mode, not its column: the dark side keeps one region whether it is the second
/// column of side by side or the only one, and the light side's region is not the dark side's.
#[trial]
fn a_sides_region_follows_its_mode_not_its_column() {
    let (document, _) = themes();
    let region_of = |modes: PreviewModes, mode: Mode| {
        let mut state = PreviewState::default();
        state.modes = modes;
        sides_of(&state, &document).into_iter().find(|side| side.mode == mode).expect("the mode is shown").region()
    };
    assert_eq!(region_of(PreviewModes::Both, Mode::Dark), region_of(PreviewModes::Dark, Mode::Dark), "the dark side keeps its region");
    assert_eq!(region_of(PreviewModes::Both, Mode::Light), region_of(PreviewModes::Light, Mode::Light));
    assert_ne!(region_of(PreviewModes::Both, Mode::Light), region_of(PreviewModes::Both, Mode::Dark), "the modes have their own regions");
}

/// Side by side shows the scene in each mode under its own scope; once settled, an idle frame runs no view and
/// resolves no tokens.
#[trial]
fn side_by_side_shows_two_scopes_and_an_idle_frame_resolves_nothing() {
    let (document, _) = themes();
    let state = Rc::new(RefCell::new(PreviewState::default()));
    state.borrow_mut().modes = PreviewModes::Both;
    let mut fixture = host(&state, Arc::clone(&document), Vec::new());
    let sides = sides_of(&state.borrow(), &document);
    assert_eq!(sides.len(), 2, "a side per mode");
    for side in &sides {
        assert_eq!(fill(&fixture, side), colour(&document, side.mode, ColorToken::AccentStrong), "the {:?} side resolves its mode", side.mode);
    }
    let resolves = root_token_resolves(fixture.ctx());
    fixture.idle(3);
    assert_eq!(root_token_resolves(fixture.ctx()), resolves, "idle frames resolve no tokens");
    let ran: Vec<_> = last_frame_memo_runs(fixture.ctx()).into_iter().filter(|(_, _, run)| *run == MemoRun::Ran).collect();
    assert!(ran.is_empty(), "an idle frame runs no view: {ran:?}");
}

/// While Shift+\ is held the document's side shows the base theme; its release brings the document back, and the same
/// command from a menu keeps the base until it runs again.
#[trial]
fn compare_with_base_shows_the_base_while_held() {
    let (document, base) = themes();
    let state = Rc::new(RefCell::new(PreviewState::default()));
    let shown = Rc::clone(&state);
    let (draft, based_on) = (Arc::clone(&document), Arc::clone(&base));
    let menus = Rc::new(RefCell::new(Menus::new()));
    let mut fixture = Fixture::new(move |ui| {
        // The menu bar puts the View commands and their keys in the window.
        menus.borrow_mut().show(ui);
        let mut state = shown.borrow_mut();
        let theme = state.in_place(&draft, Some(&based_on)).unwrap_or_else(|| Arc::clone(&draft));
        let sides = sides_of(&state, &theme);
        let mut layout = SidesLayout::of(&state);
        layout.traced = true;
        show_sides(ui, &mut layout, &sides, &Marked::new(&[], &[], None), &mut scene);
        layout.store(&mut state);
    });
    fixture.room(vec2(640.0, 320.0)).settle();
    let side = sides_of(&state.borrow(), &document).remove(0);
    let (draft_fill, base_fill) = (colour(&document, Mode::Light, ColorToken::AccentStrong), colour(&base, Mode::Light, ColorToken::AccentStrong));
    assert_eq!(fill(&fixture, &side), draft_fill, "the document shows");
    // What the shell does with fired commands: a key's press and release hold the comparison.
    let run = |fixture: &Fixture, state: &Rc<RefCell<PreviewState>>| {
        for fired in take_output(fixture.ctx()).fired {
            let Some(command) = ViewCommands::from_ref(&fired.command) else { continue };
            let key = (fired.source == FireSource::Key).then_some(fired.phase);
            state.borrow_mut().run(command, "", key);
        }
    };
    let _ = take_output(fixture.ctx());
    fixture.frame(vec![input::key_press(Key::Backslash, Modifiers::SHIFT)]);
    run(&fixture, &state);
    fixture.settle();
    assert_eq!(fill(&fixture, &side), base_fill, "the base shows while the key is held");
    let release = egui::Event::Key { key: Key::Backslash, physical_key: None, pressed: false, repeat: false, modifiers: Modifiers::SHIFT };
    fixture.frame(vec![release]);
    run(&fixture, &state);
    fixture.settle();
    assert_eq!(fill(&fixture, &side), draft_fill, "the release brings the document back");
    assert!(state.borrow_mut().run(ViewCommands::CompareBase, "", None));
    fixture.settle();
    assert_eq!(fill(&fixture, &side), base_fill, "the menu keeps the base");
}

/// With `accent.strong` highlighted, the outlined places are exactly the components whose style takes it: the primary
/// Button, once, and not its parts, the plain Button or the text. An idle frame replays the outlines.
#[trial]
fn a_highlight_outlines_exactly_the_traced_places_of_a_role() {
    let (document, _) = themes();
    let state = Rc::new(RefCell::new(PreviewState::default()));
    let roles = vec![ColorToken::AccentStrong];
    let mut fixture = host(&state, Arc::clone(&document), roles.clone());
    let sides = sides_of(&state.borrow(), &document);
    let recorded: Arc<Recorded> = inspect::recorded(fixture.ctx(), sides[0].region()).expect("the side's region ran");
    let marked: Vec<_> = places(&recorded, &roles).map(|at| &recorded.elements[at]).collect();
    assert_eq!(marked.len(), 1, "one place: {:?}", marked.iter().map(|element| element.component).collect::<Vec<_>>());
    assert_eq!(marked[0].component, "Button");
    let primary = recorded.elements.iter().find(|element| element.component == "Button" && element.part.is_none()).expect("the first button");
    assert_eq!(marked[0].id, primary.id, "the primary Button is the place");
    let uses = RoleUses::of(&[Arc::clone(recorded.traces())]);
    assert_eq!(uses.summary(&roles).places, 1, "the bar's count");
    fixture.idle(3);
    let ran: Vec<_> = last_frame_memo_runs(fixture.ctx()).into_iter().filter(|(_, _, run)| *run == MemoRun::Ran).collect();
    assert!(ran.is_empty(), "an idle frame runs no view: {ran:?}");
}

/// A plain Button and two text tabs, the second selected.
fn states_scene(ui: &mut Ui, _: &Side) {
    Stack::new().show(ui, |ui, _| {
        Button::new("Paste").show(ui);
        Line::new().show(ui, |ui, _| {
            Tab::new("Layers").kind(TabKind::Text).show(ui);
            Tab::new("Paths").kind(TabKind::Text).selected(true).show(ui);
        });
    });
}

/// A component is a place of a role only in the state it is drawn in. A role the plain Button takes only on hover
/// outlines nothing at rest, counts no place, and is listed as `also on hover`; the focus ring's role has no place
/// while nothing shows focus; a text tab's underline is a place on the selected tab only, and its Used by row names
/// the state. The pointer over the Button changes neither the record nor the uses.
#[trial]
fn a_role_used_only_on_hover_outlines_nothing_at_rest_and_is_listed() {
    let (document, _) = themes();
    let state = Rc::new(RefCell::new(PreviewState::default()));
    let mut fixture = host_of(&state, Arc::clone(&document), Vec::new(), states_scene);
    let side = sides_of(&state.borrow(), &document).remove(0);
    let recorded: Arc<Recorded> = inspect::recorded(fixture.ctx(), side.region()).expect("the side's region ran");
    let uses = RoleUses::of(&[Arc::clone(recorded.traces())]);
    let button = recorded.elements.iter().find(|element| element.component == "Button" && element.part.is_none()).expect("the button");
    let trace = button.trace.as_ref().expect("the region traces");
    let at_rest: Vec<ColorToken> = trace.shown(button.drawn.unwrap_or_default()).filter_map(|slot| slot.source.role()).collect();
    let hover_only = trace
        .slots
        .iter()
        .filter(|slot| slot.state == SlotState::Off(craft_theme::State::Hover))
        .filter_map(|slot| slot.source.role())
        .find(|token| !at_rest.contains(token) && uses.of_role(*token).iter().all(|used| !used.shown))
        .expect("a role the plain Button takes only on hover");
    assert_eq!(places(&recorded, &[hover_only]).count(), 0, "{} outlines nothing at rest", hover_only.path());
    assert_eq!(uses.summary(&[hover_only]).places, 0, "and counts no place");
    assert!(!uses.of_role(hover_only).is_empty(), "its use is kept");
    assert!(uses.also(hover_only).contains(&"hover".to_owned()), "and listed: {:?}", uses.also(hover_only));
    assert_eq!(places(&recorded, &[ColorToken::LineFocus]).count(), 0, "no focus ring shows");
    let tabs: Vec<usize> = recorded.elements.iter().enumerate().filter(|(_, e)| e.component == "Tab" && e.part.is_none()).map(|(at, _)| at).collect();
    assert_eq!(tabs.len(), 2, "two tabs");
    let underline = uses
        .groups(ColorToken::TextNormal)
        .into_iter()
        .find(|(group, _)| group.component == "Tab" && group.slot == "underline")
        .expect("the underline is a Used by row of text.normal");
    assert_eq!(underline.0.label(), "Tab \u{203a} underline \u{b7} selected");
    assert_eq!(underline.1, 1, "one place");
    let marked: Vec<usize> = group_places(&recorded, &underline.0).collect();
    assert_eq!(marked, vec![tabs[1]], "the selected tab only");
    // The pointer over the Button: no new record, no new uses.
    let over = fixture.by_label("Paste").expect("the button").center();
    fixture.frame(vec![craft_ui::testing::pointer::moved(over)]).settle();
    let again = inspect::recorded(fixture.ctx(), side.region()).expect("the side's region ran");
    assert!(Arc::ptr_eq(&recorded, &again), "a hover keeps the record");
}

/// What the trial's memoized scene shows: a count, as an app's tracked state.
#[derive(craft_ui::contract::MemoProps)]
struct CountProps<'a> {
    count: &'a craft_ui::contract::Tracked<u32>,
}

fn count_view(props: &mut CountProps<'_>, ui: &mut Ui) {
    Button::new(format!("Count {}", **props.count)).show(ui);
}

/// A scene that is one memoized view under the same id on every side, as the Components scene's Overview is: side by
/// side, each side runs its own view when the state changes, and an idle frame replays both.
#[trial]
fn side_by_side_runs_and_replays_a_memoized_scene_once_per_side() {
    let (document, _) = themes();
    let state = Rc::new(RefCell::new(PreviewState::default()));
    state.borrow_mut().modes = PreviewModes::Both;
    let count = Rc::new(RefCell::new(craft_ui::contract::Tracked::new(0u32)));
    let (shown, counted) = (Rc::clone(&state), Rc::clone(&count));
    let mut fixture = Fixture::new(move |ui| {
        let mut state = shown.borrow_mut();
        let sides = sides_of(&state, &document);
        let mut layout = SidesLayout::of(&state);
        let count = counted.borrow();
        show_sides(ui, &mut layout, &sides, &Marked::new(&[], &[], None), &mut |ui, _| {
            let _ = craft_ui::contract::MemoView::new("scene", CountProps { count: &count }, count_view).show(ui);
        });
        layout.store(&mut state);
    });
    fixture.room(vec2(640.0, 240.0)).settle();
    let ran = |fixture: &Fixture| -> Vec<egui::Id> {
        last_frame_memo_runs(fixture.ctx())
            .into_iter()
            .filter(|(ty, _, run)| ty.contains("CountProps") && *run == MemoRun::Ran)
            .map(|(_, id, _)| id)
            .collect()
    };
    let labels = |fixture: &Fixture, text: &str| {
        fixture.by_role(Role::BUTTON).into_iter().filter(|button| fixture.tree().name_of(button.node) == Some(text)).count()
    };
    assert_eq!(labels(&fixture, "Count 0"), 2, "each side shows the scene");
    **count.borrow_mut() = 1;
    fixture.frame(Vec::new());
    // A frame may run its pass more than once; each side's view runs under an id of its own.
    let mut runs = ran(&fixture);
    runs.sort_by_key(|id| id.value());
    runs.dedup();
    assert_eq!(runs.len(), 2, "each side runs its own view, under its own id");
    fixture.settle();
    assert_eq!(labels(&fixture, "Count 1"), 2, "both sides show the change");
    fixture.idle(2);
    assert!(ran(&fixture).is_empty(), "an idle frame replays both");
}

/// The pick tool's host: the sides with the tool as the dock sets it, a scene whose primary Button counts its clicks, and
/// the Inspector under them over the selection a click makes.
struct PickHost {
    state: Rc<RefCell<PreviewState>>,
    selected: Rc<RefCell<Selected>>,
    clicks: Rc<std::cell::Cell<u32>>,
    fixture: Fixture,
}

fn pick_host(document: Arc<ThemeDef>) -> PickHost {
    pick_host_with(document, true)
}

/// The pick tool's host with the tool `on` or off.
fn pick_host_with(document: Arc<ThemeDef>, on: bool) -> PickHost {
    let state = Rc::new(RefCell::new(PreviewState::default()));
    state.borrow_mut().pick = on;
    let selected = Rc::new(RefCell::new(Selected::default()));
    let clicks = Rc::new(std::cell::Cell::new(0u32));
    let (shown, chosen, counted) = (Rc::clone(&state), Rc::clone(&selected), Rc::clone(&clicks));
    let menus = Rc::new(RefCell::new(Menus::new()));
    let mut fixture = Fixture::new(move |ui| {
        // The menu bar puts the View commands and their keys in the window.
        menus.borrow_mut().show(ui);
        let mut state = shown.borrow_mut();
        let sides = sides_of(&state, &document);
        let mut layout = SidesLayout::of(&state);
        layout.picked = chosen.borrow().get().part().copied();
        layout.traced = true;
        let counted = Rc::clone(&counted);
        let mut scene = move |ui: &mut Ui, _: &Side| {
            Stack::new().show(ui, |ui, _| {
                if craft_ui::contract::clicked(&Button::new("Copy").variant(Variant::PRIMARY).show(ui)) {
                    counted.set(counted.get() + 1);
                }
                Text::new("Clipboard").show(ui);
            });
        };
        Stack::new().fill().show(ui, |ui, _| {
            ui.allocate_ui(vec2(640.0, 160.0), |ui| show_sides(ui, &mut layout, &sides, &Marked::new(&[], &[], None), &mut scene));
            let selected = chosen.borrow().clone();
            let out = Inspector::new(&selected, &[]).show(ui);
            if let Some(select) = out.select {
                chosen.borrow_mut().select(select);
            }
        });
        if let Some(part) = layout.pick_out {
            chosen.borrow_mut().select(Selection::Part(part));
        }
        layout.store(&mut state);
    });
    fixture.room(vec2(640.0, 480.0)).settle();
    PickHost { state, selected, clicks, fixture }
}

/// With the pick tool on, a click on the primary Button selects its part instead of pressing it. The part view names the
/// role of its fill, and following the role's link selects the role.
#[trial]
fn picking_a_primary_button_selects_its_part_and_the_part_view_names_its_fill() {
    let (document, _) = themes();
    let mut host = pick_host(Arc::clone(&document));
    let button = host.fixture.by_label("Copy").expect("the button");
    host.fixture.click(&button).settle();
    assert_eq!(host.clicks.get(), 0, "the scene's button takes no input while the tool is on");
    let selection = host.selected.borrow().get().clone();
    let Selection::Part(part) = selection else { panic!("a part is selected: {selection:?}") };
    let resolved = resolve(host.fixture.ctx(), &part).expect("the part resolves in its side's record");
    assert_eq!(resolved.recorded.elements[resolved.at].component, "Button");
    let trace = resolved.trace().expect("the region traces for the part");
    let fill = trace.slot("surface.fill", SlotState::Off(craft_theme::State::Rest)).expect("a fill");
    assert_eq!(fill.source, craft_ui::style::SlotSource::Role(ColorToken::AccentStrong));
    let row = host.fixture.by_label("surface.fill").expect("the part view's fill row");
    assert!(host.fixture.tree().name_of(row.node).is_some());
    let link = host.fixture.by_label("Select the role").expect("the fill row's link");
    host.fixture.click(&link).settle();
    assert!(matches!(host.selected.borrow().get(), Selection::Role(_)), "the link selects a role");
}

/// A secondary click on a part's colour row opens the role menu; Show Uses selects the role.
#[trial]
fn the_part_colour_row_menu_selects_its_role() {
    use craft_ui::testing::pointer;
    let (document, _) = themes();
    let mut host = pick_host(document);
    let button = host.fixture.by_label("Copy").expect("the button");
    host.fixture.click(&button).settle();
    let at = host.fixture.by_label("surface.fill").expect("the part view's fill row").center();
    host.fixture.frame(vec![pointer::moved(at)]).frame(vec![pointer::secondary(at, true)]).frame(vec![pointer::secondary(at, false)]).settle();
    assert!(host.fixture.by_label("Highlight").is_none(), "one Show Uses row, no Highlight row");
    let show = host.fixture.by_label("Show Uses").expect("the menu offers Show Uses");
    host.fixture.click(&show).settle();
    assert_eq!(*host.selected.borrow().get(), Selection::Role(ColorToken::AccentStrong), "the row's role is selected");
}

/// The fixture of a pick host, its state, the parts picked and the button's clicks.
type SmallPickHost = (Fixture, Rc<RefCell<PreviewState>>, Rc<std::cell::Cell<u32>>, Rc<std::cell::Cell<u32>>);

/// The sides alone with the tool `on` or off, a scene whose primary Button counts its clicks: what a pick left in the
/// state, the parts picked and the button's clicks.
fn small_pick_host(document: Arc<ThemeDef>, on: bool) -> SmallPickHost {
    let state = Rc::new(RefCell::new(PreviewState::default()));
    state.borrow_mut().pick = on;
    let (picks, clicks) = (Rc::new(std::cell::Cell::new(0u32)), Rc::new(std::cell::Cell::new(0u32)));
    let (shown, picked, counted) = (Rc::clone(&state), Rc::clone(&picks), Rc::clone(&clicks));
    let mut fixture = Fixture::new(move |ui| {
        let mut state = shown.borrow_mut();
        let sides = sides_of(&state, &document);
        let mut layout = SidesLayout::of(&state);
        layout.traced = true;
        let counted = Rc::clone(&counted);
        let mut scene = move |ui: &mut Ui, _: &Side| {
            if craft_ui::contract::clicked(&Button::new("Copy").variant(Variant::PRIMARY).show(ui)) {
                counted.set(counted.get() + 1);
            }
        };
        show_sides(ui, &mut layout, &sides, &Marked::new(&[], &[], None), &mut scene);
        if layout.pick_out.is_some() {
            picked.set(picked.get() + 1);
        }
        layout.store(&mut state);
    });
    fixture.room(vec2(400.0, 160.0)).settle();
    (fixture, state, picks, clicks)
}

/// One pick, then the tool is off and the scene's button takes its click; Cmd/Ctrl-click picks once with the tool off,
/// and leaves it off.
#[trial]
fn one_pick_turns_the_tool_off_and_cmd_click_picks_without_it() {
    let (document, _) = themes();
    let (mut fixture, state, picks, clicks) = small_pick_host(Arc::clone(&document), true);
    let button = fixture.by_label("Copy").expect("the button");
    fixture.click(&button).settle();
    assert_eq!(picks.get(), 1, "the click picked the part");
    assert!(!state.borrow().pick, "one pick turns the tool off");
    let button = fixture.by_label("Copy").expect("the button");
    fixture.click(&button).settle();
    assert_eq!((picks.get(), clicks.get()), (1, 1), "the next click presses the button and picks nothing");

    let (mut fixture, state, picks, clicks) = small_pick_host(document, false);
    fixture.hold(Modifiers::COMMAND);
    let button = fixture.by_label("Copy").expect("the button");
    fixture.click(&button).settle();
    fixture.hold(Modifiers::NONE);
    assert_eq!((picks.get(), clicks.get()), (1, 0), "Cmd-click picked with the tool off and the button took no click");
    assert!(!state.borrow().pick, "the tool stays off");
}

/// A float's place in the side: over the deep docked content at the side's top start.
const FLOAT: egui::Rect = egui::Rect { min: egui::pos2(10.0, 10.0), max: egui::pos2(230.0, 140.0) };

/// Docked content `depth` containers deep that fills the side: deeper than anything in the float over it.
fn deep(ui: &mut Ui, depth: u32) {
    Stack::new().fill().show(ui, |ui, _| {
        if depth > 0 {
            deep(ui, depth - 1);
        }
    });
}

/// What the floating-window pick host counts: the parts picked, the last one, the float button's clicks and the
/// float's moves, and the float button's id.
#[derive(Default)]
struct FloatSeen {
    picks: std::cell::Cell<u32>,
    picked: std::cell::Cell<Option<egui::Id>>,
    clicks: std::cell::Cell<u32>,
    moves: std::cell::Cell<u32>,
    inside: std::cell::Cell<Option<egui::Id>>,
}

/// The sides with the tool `on` or off and a scene of deep docked content under a floating window that holds the
/// Button "Inside".
fn float_pick_host(document: Arc<ThemeDef>, on: bool) -> (Fixture, Rc<RefCell<PreviewState>>, Rc<FloatSeen>) {
    let state = Rc::new(RefCell::new(PreviewState::default()));
    state.borrow_mut().pick = on;
    let seen = Rc::new(FloatSeen::default());
    let (shown, counted) = (Rc::clone(&state), Rc::clone(&seen));
    let mut fixture = Fixture::new(move |ui| {
        let mut state = shown.borrow_mut();
        let sides = sides_of(&state, &document);
        let mut layout = SidesLayout::of(&state);
        layout.traced = true;
        let seen = Rc::clone(&counted);
        let mut scene = move |ui: &mut Ui, _: &Side| {
            deep(ui, 10);
            let at = FLOAT.translate(ui.max_rect().min.to_vec2());
            let group = FloatingGroup::new("Float", at).show_group(ui, |ui, _| {
                let button = Button::new("Inside").show(ui);
                seen.inside.set(Some(button.id));
                if craft_ui::contract::clicked(&button) {
                    seen.clicks.set(seen.clicks.get() + 1);
                }
            });
            if group.output.placed.is_some() {
                seen.moves.set(seen.moves.get() + 1);
            }
        };
        show_sides(ui, &mut layout, &sides, &Marked::new(&[], &[], None), &mut scene);
        if let Some(part) = layout.pick_out {
            counted.picks.set(counted.picks.get() + 1);
            counted.picked.set(Some(part.element));
        }
        layout.store(&mut state);
    });
    fixture.room(vec2(400.0, 240.0)).settle();
    (fixture, state, seen)
}

/// The pick reaches a floating window in a side: with the tool on, a click on the float's button picks that button
/// (not the deeper docked content under it) and presses nothing, and a drag of its title row moves nothing; a Cmd-click
/// picks it with the tool off; with the tool off the button takes its click again.
#[trial]
fn a_pick_reaches_a_floating_window_in_a_side() {
    let (document, _) = themes();
    let (mut fixture, state, seen) = float_pick_host(Arc::clone(&document), true);
    let inside = fixture.by_label("Inside").expect("the float's button");
    fixture.click(&inside).settle();
    assert_eq!(seen.picks.get(), 1, "the click picked a part");
    assert_eq!(seen.picked.get(), seen.inside.get(), "the part is the float's button, over the docked content");
    assert_eq!(seen.clicks.get(), 0, "the float's button took no click");

    state.borrow_mut().pick = true;
    fixture.settle();
    let title = FLOAT.translate(fixture.shown().min.to_vec2()).center_top() + vec2(0.0, 6.0);
    fixture.drag_at(title, vec2(40.0, 30.0)).settle();
    assert_eq!(seen.moves.get(), 0, "a drag of the float's title row moves nothing while picking");

    state.borrow_mut().pick = false;
    fixture.settle();
    fixture.hold(Modifiers::COMMAND);
    let inside = fixture.by_label("Inside").expect("the float's button");
    fixture.click(&inside).settle();
    fixture.hold(Modifiers::NONE);
    assert_eq!((seen.picks.get(), seen.clicks.get()), (2, 0), "Cmd-click picked the float's button with the tool off");

    let inside = fixture.by_label("Inside").expect("the float's button");
    fixture.click(&inside).settle();
    assert_eq!((seen.picks.get(), seen.clicks.get()), (2, 1), "with the tool off the float's button takes its click");
}

/// With the pick tool off, Esc in the preview asks to clear the outlines (with the tool on it only ends the tool, as
/// the trial below shows).
#[trial]
fn esc_asks_to_clear_the_outlines_when_not_picking() {
    let (document, _) = themes();
    let state = Rc::new(RefCell::new(PreviewState::default()));
    let escaped = Rc::new(RefCell::new(Vec::new()));
    let (shown, seen) = (Rc::clone(&state), Rc::clone(&escaped));
    let doc = Arc::clone(&document);
    let mut fixture = Fixture::new(move |ui| {
        let mut state = shown.borrow_mut();
        let sides = sides_of(&state, &doc);
        let mut layout = SidesLayout::of(&state);
        show_sides(ui, &mut layout, &sides, &Marked::new(&[], &[], None), &mut scene);
        layout.store(&mut state);
        if layout.escaped {
            seen.borrow_mut().push(state.pick);
        }
    });
    fixture.room(vec2(640.0, 240.0)).settle();
    assert!(escaped.borrow().is_empty(), "no Esc, no request");
    fixture.frame(vec![input::key_press(Key::Escape, Modifiers::NONE)]).settle();
    assert!(!escaped.borrow().is_empty(), "Esc with the tool off asks to clear the outlines");
}

/// Esc ends the tool; after that the scene's button takes its click again.
#[trial]
fn esc_ends_the_pick_tool_and_the_scene_takes_input_again() {
    let (document, _) = themes();
    let mut host = pick_host(document);
    assert!(host.state.borrow().pick);
    host.fixture.frame(vec![input::key_press(Key::Escape, Modifiers::NONE)]);
    host.fixture.settle();
    assert!(!host.state.borrow().pick, "Esc turns the tool off");
    let button = host.fixture.by_label("Copy").expect("the button");
    host.fixture.click(&button).settle();
    assert_eq!(host.clicks.get(), 1, "the button takes the click");
    assert_eq!(*host.selected.borrow().get(), Selection::None);
}

/// With the tool on and a part picked, idle frames run no memoized view: the scene is the count scene, which replays.
#[trial]
fn idle_frames_with_the_pick_tool_on_run_no_view() {
    let (document, _) = themes();
    let state = Rc::new(RefCell::new(PreviewState::default()));
    state.borrow_mut().pick = true;
    let count = Rc::new(RefCell::new(craft_ui::contract::Tracked::new(0u32)));
    let (shown, counted) = (Rc::clone(&state), Rc::clone(&count));
    let mut fixture = Fixture::new(move |ui| {
        let mut state = shown.borrow_mut();
        let sides = sides_of(&state, &document);
        let mut layout = SidesLayout::of(&state);
        layout.pick = true;
        layout.traced = true;
        let count = counted.borrow();
        show_sides(ui, &mut layout, &sides, &Marked::new(&[], &[], None), &mut |ui, _| {
            let _ = craft_ui::contract::MemoView::new("scene", CountProps { count: &count }, count_view).show(ui);
        });
        layout.store(&mut state);
    });
    fixture.room(vec2(640.0, 240.0)).settle();
    fixture.idle(3);
    let ran: Vec<_> =
        last_frame_memo_runs(fixture.ctx()).into_iter().filter(|(ty, _, run)| ty.contains("CountProps") && *run == MemoRun::Ran).collect();
    assert!(ran.is_empty(), "an idle frame replays the scene: {ran:?}");
}

/// Highlight Changes traces the sides' styles by itself: with Uses off, a region marking changed roles still records
/// the traces its places come from.
#[trial]
fn marking_changed_roles_traces_the_regions_without_highlight_uses() {
    let (document, _) = themes();
    let state = Rc::new(RefCell::new(PreviewState::default()));
    let shown = Rc::clone(&state);
    let doc = Arc::clone(&document);
    let mut fixture = Fixture::new(move |ui| {
        let state = shown.borrow();
        let sides = sides_of(&state, &doc);
        let mut layout = SidesLayout::of(&state);
        layout.traced = true;
        show_sides(ui, &mut layout, &sides, &Marked::new(&[], &[ColorToken::AccentStrong], None), &mut scene);
    });
    fixture.room(vec2(640.0, 240.0)).settle();
    let side = sides_of(&state.borrow(), &document).remove(0);
    let recorded = inspect::recorded(fixture.ctx(), side.region()).expect("the side's region ran");
    assert!(places(&recorded, &[ColorToken::AccentStrong]).count() > 0, "the changed role has places in the traced record");
}

/// The Preview's document tabs: a tab's click goes to the shell, which shows its document, and a tab's × fires Close
/// on that tab's document, shown or not.
#[trial]
fn a_document_tab_s_click_goes_to_the_shell_and_its_close_fires_close_on_its_document() {
    use craft_theme::ThemeId;
    use craft_theme_editor::{SessionKey, ThemeCommands};
    use craft_ui::tabs::{DocumentTab, DocumentTabsEvent};
    let (mine, spare) = (SessionKey::Theme(ThemeId::parse_user("mine").unwrap()), SessionKey::Theme(ThemeId::parse_user("spare").unwrap()));
    let tabs = vec![DocumentTab::new(mine.clone(), "Mine"), DocumentTab::new(spare.clone(), "Spare")];
    let events = Rc::new(RefCell::new(Vec::new()));
    let (seen, shown) = (Rc::clone(&events), spare.clone());
    let menus = Rc::new(RefCell::new(Menus::new()));
    let mut fixture = Fixture::new(move |ui| {
        // The menu bar puts the File commands in the window.
        menus.borrow_mut().show(ui);
        seen.borrow_mut().extend(document_tabs(ui, &tabs, &shown));
    });
    fixture.room(vec2(640.0, 120.0)).settle();
    let _ = take_output(fixture.ctx());
    let tab = fixture.by_role(Role::TAB).into_iter().find(|tab| fixture.tree().name_of(tab.node) == Some("Mine")).expect("the Mine tab");
    fixture.click(&tab).settle();
    assert!(events.borrow().contains(&DocumentTabsEvent::Selected(mine.clone())), "the click goes to the shell");
    let _ = take_output(fixture.ctx());
    for (close, document) in [("Close Mine", &mine), ("Close Spare", &spare)] {
        let button = fixture.by_label(close).expect("each tab has a close button");
        fixture.click(&button);
        let fired: Vec<_> = take_output(fixture.ctx()).fired.into_iter().map(|fired| fired.command).collect();
        let closes: Vec<_> = fired.iter().filter(|command| ThemeCommands::from_ref(command) == Some(ThemeCommands::Close)).collect();
        assert_eq!(closes.len(), 1, "{close} fires Close once: {fired:?}");
        assert_eq!(ThemeCommands::document(closes[0]).as_ref(), Some(document), "on its tab's document");
        fixture.settle();
    }
}

/// The bar says what a click does and how to stop while the pick tool is on, and says nothing of it otherwise.
#[trial]
fn the_bar_shows_the_pick_hint_only_while_the_tool_is_on() {
    let hint = |pick: bool| {
        let state = Rc::new(RefCell::new((Preview::CanvasApp, PreviewState::default(), None)));
        let shown = Rc::clone(&state);
        let mut fixture = Fixture::new(move |ui| {
            let (scene, look, app) = &mut *shown.borrow_mut();
            let mut bar = ContextBar::new(scene, look, app, &[]);
            bar.pick = pick;
            bar.show(ui);
        });
        fixture.room(vec2(1200.0, 120.0)).settle();
        fixture.texts().iter().any(|run| run.text.contains("Esc to stop"))
    };
    assert!(hint(true), "the hint shows while picking");
    assert!(!hint(false), "no hint when the tool is off");
}
