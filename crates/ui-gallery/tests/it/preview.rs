//! The preview under the open draft, the toggle that puts the draft at the root, and the Variants cards by theme,
//! contrast and size.

use craft_settings::{Location, OpenOptions, SettingsStore};
use craft_theme::{Appearance, ColorToken, Contrast, ContrastChoice, Mode, Size, TextSize, ThemeId};
use craft_theme_store::{Store, StoreOptions, SuiteClient, SuiteDir, SuiteWatch};
use craft_ui::runtime::access::Role;
use craft_ui::runtime::pending::finish_jobs;
use craft_ui::testing::style::root_token_resolves;
use craft_ui::testing::{
    Fixture, MemoRun, app_fixture, input, last_frame_derived_builds, last_frame_memo_runs, last_frame_memo_runs_by_pass, last_pass_memo_runs,
    pointer, trial,
};
use craft_ui_gallery::chrome::{Gallery, Persisted};
use craft_ui_gallery::viewer::{CHANGES_FLASH, Catalog, GallerySettings};
use egui::Vec2;
use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;

const TOGGLE: &str = "Preview Current Theme in ThemeCraft";

fn theme_json(id: &str) -> String {
    format!(
        r##"{{"schema":"craft-design-theme","schema_version":1,"id":"{id}","name":"{id}","variants":"dark",
        "seeds":{{"accent":"#4b8bf5","neutral":"#26262a","status":{{"good":"#3fd6b8","warn":"#ffc14d","bad":"#ff6259","info":"#4b8bf5"}}}}}}"##
    )
}

/// The gallery over `settings` with the suite folder `dir` (none: a library of nothing), shown in a fixture of `room`,
/// which runs the library's pass before each frame. The gallery stays readable from the test.
fn shown(dir: Option<&Path>, settings: impl FnOnce(&mut GallerySettings), room: Vec2) -> (Rc<RefCell<Gallery>>, Fixture) {
    let (mut store, report) = SettingsStore::<GallerySettings>::open_with(OpenOptions::new(Location::Memory));
    let mut saved = store.get().clone();
    saved.workspace = "components".to_owned();
    settings(&mut saved);
    store.set(saved);
    let suite = match dir {
        Some(dir) => SuiteClient::new(SuiteWatch::inline(Store::open(&SuiteDir::at(dir), StoreOptions::new("test 1.0")), || {})),
        None => SuiteClient::memory(),
    };
    let gallery = Rc::new(RefCell::new(Gallery::new(Catalog::linked(), Persisted::new(store, &report), suite)));
    let mut fixture = app_fixture(Rc::clone(&gallery));
    fixture.room(room).settle();
    (gallery, fixture)
}

/// The Variants view of the selected component, opened on `axis`: the number of its cards.
fn variants_cards(fixture: &mut Fixture, axis: &str) -> usize {
    let variants = fixture.by_label("Variants").expect("the Variants toggle");
    fixture.click(&variants).settle();
    let entry = fixture.by_label(axis).expect("the axis in the menu");
    fixture.click(&entry).settle();
    use_buttons(fixture).len()
}

fn use_buttons(fixture: &Fixture) -> Vec<craft_ui::testing::Target> {
    fixture.by_role(Role::BUTTON).into_iter().filter(|button| fixture.tree().name_of(button.node) == Some("Use")).collect()
}

fn with_component_selected(settings: &mut GallerySettings) {
    settings.level = "Controls".to_owned();
    // One component keeps the Overview behind the view small.
    settings.filter = "Divider".to_owned();
    settings.selected = Catalog::linked().components.iter().find(|component| component.name == "Divider").map(|c| c.type_name.to_owned()).unwrap();
}

/// Variants offers a card per listed theme.
#[trial]
fn variants_by_theme_has_a_card_per_listed_theme() {
    let (gallery, mut fixture) = shown(None, with_component_selected, Vec2::new(1400.0, 1400.0));
    let themes = gallery.borrow().viewer().theme_list.iter().count();
    assert_eq!(variants_cards(&mut fixture, "Every theme"), themes);
}

/// Variants offers two cards for size.
#[trial]
fn variants_by_size_has_two_cards() {
    let (_gallery, mut fixture) = shown(None, with_component_selected, Vec2::new(1400.0, 1400.0));
    assert_eq!(variants_cards(&mut fixture, "Every size (compact, comfortable)"), 2);
}

/// Variants offers two cards for contrast; Use on the High card sets the root's contrast.
#[trial]
fn variants_by_contrast_has_two_cards_and_use_sets_the_contrast() {
    let (gallery, mut fixture) = shown(None, with_component_selected, Vec2::new(1400.0, 1400.0));
    assert_eq!(variants_cards(&mut fixture, "Every contrast (standard, high)"), 2);
    // The Use button in the High card's header row.
    let title = fixture.texts().iter().find(|run| run.text == "High").expect("the High card's title").rect;
    let high = use_buttons(&fixture)
        .into_iter()
        .filter(|button| (button.center().y - title.center().y).abs() < 20.0 && button.center().x > title.center().x)
        .min_by(|a, b| a.center().x.total_cmp(&b.center().x))
        .expect("Use in the High card");
    fixture.click(&high).settle();
    assert_eq!(gallery.borrow().viewer().env.contrast, ContrastChoice::High);
}

// The trials below edit `surface.panel` through the Detail editor and read the fills the gallery paints.

type Shown = (Rc<RefCell<Gallery>>, Fixture);

/// The gallery in the developer workspace (it has the toggle) over the library theme "mine" in Dark, the toggle as given.
fn theme_workspace(tmp: &Path, show_edits: bool) -> Shown {
    Store::open(&SuiteDir::at(tmp), StoreOptions::new("test 1.0")).import(theme_json("mine").as_bytes(), false).unwrap();
    shown(
        Some(tmp),
        |settings| {
            settings.theme = "mine".to_owned();
            settings.workspace = "developer".to_owned();
            settings.mode = "dark".to_owned();
            settings.preview_modes = "dark".to_owned();
            settings.show_edits = show_edits;
            // Full motion whatever the host's reduced-motion setting: popovers fade in and out.
            settings.motion = "full".to_owned();
        },
        Vec2::new(1400.0, 900.0),
    )
}

/// Opens the Inspector tab and picks `surface.panel` in Roles (searched for).
fn pick_surface(fixture: &mut Fixture) {
    let tab = fixture.by_label("Inspector").expect("the Inspector tab");
    fixture.click(&tab);
    let search = fixture.by_label("Search roles").expect("the Roles search");
    fixture.click(&search).frame(vec![input::text("surface.panel")]).frame(Vec::new());
    // The search also lists the roles whose source is `surface.panel`: the row is the tree item of that name.
    let tree = fixture.tree();
    let row = fixture.by_role(Role::TREE_ITEM).into_iter().find(|row| tree.name_of(row.node) == Some("surface.panel")).expect("the role's row");
    fixture.click(&row);
}

/// Picks `surface.panel` and opens the colour popover of its dark column in the Inspector.
fn open_pin(fixture: &mut Fixture) {
    pick_surface(fixture);
    let well = fixture.by_label("Colour dark").expect("the colour well in the Inspector");
    fixture.click(&well);
}

/// The token `surface.panel` follows in the trials that need a committed edit: far from it in Dark, so the fills tell
/// the two apart.
const FOLLOWED: ColorToken = ColorToken::SurfaceInverse;

/// Makes `surface.panel` follow [`FOLLOWED`] in the Inspector: one committed edit, from its source field.
fn follow_surface(fixture: &mut Fixture) {
    pick_surface(fixture);
    follow(fixture, FOLLOWED);
}

/// Makes the picked role follow `token`: its code typed into the Inspector's source field and committed.
fn follow(fixture: &mut Fixture, token: ColorToken) {
    let source = fixture.by_label("Source dark").expect("the source field in the Inspector");
    fixture.click(&source);
    fixture
        .key(egui::Key::A, egui::Modifiers::COMMAND)
        .frame(vec![input::text(token.path())])
        .key(egui::Key::Enter, egui::Modifiers::NONE)
        .frame(Vec::new())
        .idle(2);
}

/// [`FOLLOWED`]'s colour in the saved theme, as the gallery shows it (Dark, standard contrast): what `surface.panel`
/// paints once it follows that token.
fn followed(gallery: &Rc<RefCell<Gallery>>) -> egui::Color32 {
    let gallery = gallery.borrow();
    let id = ThemeId::parse_user("mine").expect("a library id");
    let saved = gallery.viewer().themes.sessions.get(&id).expect("the library theme is open").saved();
    let appearance =
        Appearance { mode: Mode::Dark, contrast: Contrast::Standard, size: Size::Compact, text_size: TextSize::Small, reduced_motion: true };
    let [r, g, b, a] = craft_theme::resolve(saved, appearance, None).tokens.color(FOLLOWED).0;
    egui::Color32::from_rgba_unmultiplied(r, g, b, a)
}

/// Focuses the open popover's hex field with its text selected; the edit commits as soon as the typed colour is whole
/// ([`commit_hex`]).
fn focus_hex(fixture: &mut Fixture) {
    let hex = fixture.by_label("Hex color").expect("the picker's hex field");
    fixture.click(&hex);
    fixture.key(egui::Key::A, egui::Modifiers::COMMAND);
}

/// The frame that types the edited colour: the field proposes it as a running gesture's value.
fn type_hex(fixture: &mut Fixture) {
    fixture.frame(vec![input::text("336699")]);
}

/// The frame of the Enter press: the commit.
fn commit_hex(fixture: &mut Fixture) {
    fixture.frame(vec![input::key_press(egui::Key::Enter, egui::Modifiers::NONE)]);
}

fn toggle(fixture: &mut Fixture) {
    let toggle = fixture.by_label(TOGGLE).expect("the toggle");
    fixture.click(&toggle);
}

const BAR: egui::Rect = egui::Rect::from_min_max(egui::pos2(0.0, 860.0), egui::pos2(1400.0, 900.0));

/// The fills of `shapes` inside `region`: the rect's area and colour, largest first.
fn fills_in(shapes: impl IntoIterator<Item = egui::Shape>, region: egui::Rect) -> Vec<(f32, egui::Color32)> {
    let mut found: Vec<_> = shapes
        .into_iter()
        .filter_map(|shape| match shape {
            egui::Shape::Rect(rect) if rect.fill.a() == 255 && region.contains_rect(rect.rect) && rect.rect.area() > 2_000.0 => {
                Some((rect.rect.area(), rect.fill))
            }
            _ => None,
        })
        .collect();
    found.sort_by(|a, b| b.0.total_cmp(&a.0));
    found
}

/// The fills an idle frame paints inside `region`, largest first.
fn fills(fixture: &mut Fixture, region: egui::Rect) -> Vec<(f32, egui::Color32)> {
    fills_in(fixture.frame_clipped_shapes().into_iter().map(|(_, shape)| shape), region)
}

/// The chrome's `surface.panel`: the fill of the options bar, the largest shape in it. The developer and components
/// workspaces both show the bar; the components workspace has no status bar.
fn chrome(fixture: &mut Fixture) -> egui::Color32 {
    let bar = fixture.by_label("Appearance").expect("the options bar").rect;
    fills(fixture, bar).first().expect("the options bar paints a fill").1
}

/// The rect of the Preview panel's body: the dock tab's panel.
fn preview_rect(fixture: &Fixture) -> egui::Rect {
    let tab = fixture.by_label("Preview").expect("the Preview tab").rect;
    let window = fixture.shown();
    egui::Rect::from_min_max(egui::pos2(tab.left(), tab.bottom()), egui::pos2(window.right(), window.bottom()))
}

fn components_workspace(fixture: &mut Fixture) {
    let switch = fixture
        .texts()
        .iter()
        .filter(|run| run.text == "Components")
        .max_by(|a, b| a.rect.center().x.total_cmp(&b.rect.center().x))
        .expect("the workspace choice")
        .rect
        .center();
    fixture.click_at(switch);
}

/// The chrome's `surface.panel` is ThemeCraft's own colour with the toggle off and the draft's with it on; the components
/// workspace brings its own colour back and the toggle keeps its value.
#[trial]
fn the_root_holds_the_draft_only_while_the_toggle_is_on_in_the_theme_workspace() {
    let tmp = tempfile::tempdir().unwrap();
    let (gallery, mut fixture) = theme_workspace(tmp.path(), false);
    let saved = chrome(&mut fixture);
    let edited = followed(&gallery);
    assert_ne!(edited, saved, "the followed token paints another colour");
    follow_surface(&mut fixture);
    assert_eq!(chrome(&mut fixture), saved, "toggle off: the chrome shows ThemeCraft's own colour");
    toggle(&mut fixture);
    assert_eq!(chrome(&mut fixture), edited, "toggle on: the chrome shows the draft");
    toggle(&mut fixture);
    assert_eq!(chrome(&mut fixture), saved, "toggle off again: the chrome shows its own colour");
    toggle(&mut fixture);
    components_workspace(&mut fixture);
    assert!(gallery.borrow().viewer().show_edits, "the toggle keeps its value");
    assert_eq!(chrome(&mut fixture), saved, "the components workspace shows its own colour");
}

/// The root's theme is ThemeCraft's own choice with the toggle off, whichever document is open, and the open draft with
/// it on; a frame with the toggle on puts the draft at the root once and its idle frames resolve nothing.
#[trial]
fn the_root_theme_is_the_followed_choice_off_and_the_draft_on() {
    let tmp = tempfile::tempdir().unwrap();
    let (gallery, mut fixture) = theme_workspace(tmp.path(), false);
    let mine = ThemeId::parse_user("mine").expect("a library id");
    let root = |gallery: &Rc<RefCell<Gallery>>| gallery.borrow().viewer().env.theme_id().clone();
    assert_ne!(root(&gallery), mine, "toggle off: the open document is not the root's theme");
    follow_surface(&mut fixture);
    assert_ne!(root(&gallery), mine, "toggle off: an edit does not reach the root");
    toggle(&mut fixture);
    fixture.frame(Vec::new());
    assert_eq!(root(&gallery), mine, "toggle on: the draft is the root's theme");
    let resolves = root_token_resolves(fixture.ctx());
    fixture.frame(Vec::new()).frame(Vec::new());
    assert_eq!(root_token_resolves(fixture.ctx()), resolves, "toggle on: idle frames apply the root no more");
    toggle(&mut fixture);
    fixture.frame(Vec::new());
    assert_ne!(root(&gallery), mine, "toggle off again: ThemeCraft's own theme is back at once");
}

/// With the toggle off, a committed edit shows in the Preview body and not in the chrome around it.
#[trial]
fn with_the_toggle_off_the_preview_shows_the_edit_and_the_chrome_does_not() {
    let tmp = tempfile::tempdir().unwrap();
    let (gallery, mut fixture) = theme_workspace(tmp.path(), false);
    let saved = chrome(&mut fixture);
    let edited = followed(&gallery);
    let preview = preview_rect(&fixture);
    assert!(fills(&mut fixture, preview).iter().all(|(_, fill)| *fill != edited), "the saved theme paints no such fill in the Preview body");
    follow_surface(&mut fixture);
    let in_preview = fills(&mut fixture, preview);
    assert!(in_preview.iter().any(|(_, fill)| *fill == edited), "the Preview body paints the edit: {in_preview:?}");
    assert_eq!(chrome(&mut fixture), saved, "the chrome shows its own colour");
}

/// The views that may run in a commit frame: the preview's (cards and the mock), the theme panels keyed on the draft
/// (App sizes included) and the status bar, whose counts are keyed on it.
const KEYED_ON_THE_DRAFT: [&str; 13] = [
    "::StoryProps<",
    "::MarksProps<",
    "craft_ui_gallery::mock::",
    "::TokensProps<",
    "::DetailProps<",
    "::inspector::role::ColumnView<",
    "::inspector::role::FromView<",
    "::inspector::role::ContrastView<",
    "::inspector::used_by::UsedBy",
    "::ProblemsProps<",
    "::BasicsProps<",
    "::StatusProps<",
    "::SizesProps<",
];

fn ran(fixture: &Fixture) -> Vec<&'static str> {
    last_frame_memo_runs(fixture.ctx()).into_iter().filter(|(_, _, run)| *run == MemoRun::Ran).map(|(ty, _, _)| ty).collect()
}

/// The views the shown pass of the last frame ran, its real runs: a frame whose edit reruns the pass shows its last.
fn shown_ran(fixture: &Fixture) -> Vec<&'static str> {
    last_pass_memo_runs(fixture.ctx()).into_iter().filter(|(_, _, run)| *run == MemoRun::Ran).map(|(ty, _, _)| ty).collect()
}

/// The views of the developer dock's panel column (its tab rows and bars, and the theme panels in it, App sizes
/// included) and the status bar,
/// whose counts are keyed on the draft: each read the draft before the edit landed. The Inspector's mode column holds
/// the edited field, which takes the commit there.
const IN_THE_THEME_DOCK: [&str; 11] = [
    "::inspector::role::ColumnView<",
    "::StatusProps<",
    "::SizesProps<",
    "::TabRow<'_, craft_ui_gallery::viewer::layout::PanelId>",
    "::BarProps<'_, craft_ui_gallery::viewer::layout::PanelId>",
    "::TokensProps<",
    "::DetailProps<",
    "::ProblemsProps<",
    "::BasicsProps<",
    "::ChangesProps<",
    // The preview sides' outlines take the changed roles from the same draft read.
    "::MarksProps<",
];

/// The views the discarded passes of the last frame ran: its calls in every pass before the shown one, measuring runs
/// included.
fn discarded_runs(fixture: &Fixture) -> Vec<&'static str> {
    let shown = fixture.ctx().cumulative_pass_nr().saturating_sub(1);
    (last_frame_memo_runs_by_pass(fixture.ctx()).into_iter())
        .filter(|(pass, _, _, run)| *pass != shown && *run == MemoRun::Ran)
        .map(|(_, ty, _, _)| ty)
        .collect()
}

/// The frames of a proposal and its commit run the preview and panels keyed on the draft, and no options-bar or
/// dock-tab view.
#[trial]
fn a_draft_change_runs_only_the_preview_and_the_views_keyed_on_the_draft() {
    let tmp = tempfile::tempdir().unwrap();
    let (_gallery, mut fixture) = theme_workspace(tmp.path(), false);
    open_pin(&mut fixture);
    focus_hex(&mut fixture);
    let mut seen = Vec::new();
    type_hex(&mut fixture);
    seen.extend(shown_ran(&fixture));
    commit_hex(&mut fixture);
    seen.extend(shown_ran(&fixture));
    assert_eq!(fixture.passes(), 2, "the commit frame discards one pass: the edit lands after the dock read the draft");
    let discarded = discarded_runs(&fixture);
    for ty in &discarded {
        assert!(IN_THE_THEME_DOCK.iter().any(|name| ty.contains(name)), "{ty} ran in the commit frame's discarded pass");
    }
    assert!(seen.iter().any(|ty| ty.contains("::StoryProps<") || ty.contains("craft_ui_gallery::mock::")), "the preview ran: {seen:?}");
    for ty in &seen {
        assert!(KEYED_ON_THE_DRAFT.iter().any(|name| ty.contains(name)), "{ty} ran while the draft changed");
    }
}

/// The frame after a commit runs no memoized view in one pass, and neither does an idle frame once the popover's close
/// has settled: no timer of the closed popover or of the field that had the focus wakes the panels.
#[trial]
fn the_frames_after_a_commit_run_no_view() {
    let tmp = tempfile::tempdir().unwrap();
    let (_gallery, mut fixture) = theme_workspace(tmp.path(), false);
    open_pin(&mut fixture);
    focus_hex(&mut fixture);
    type_hex(&mut fixture);
    commit_hex(&mut fixture);
    let committed = fixture.ctx().input(|input| input.time);
    // The Problems panel's contrast jobs restart on the new draft; their results land in the pass after they finish,
    // and that run is the work, not idle. The frames after it run no view.
    assert!(finish_jobs(fixture.ctx(), std::time::Duration::from_secs(10)), "the contrast jobs finish");
    fixture.frame(Vec::new());
    fixture.frame(Vec::new());
    assert!(ran(&fixture).is_empty(), "the frame after the commit ran {:?}", ran(&fixture));
    assert_eq!(fixture.passes(), 1, "the frame after the commit runs one pass");
    // Highlight Changes outlines the changed places for a moment after the commit: the one wait left is its end.
    let flash_end = committed + CHANGES_FLASH;
    let now = |fixture: &Fixture| fixture.ctx().input(|input| input.time);
    let waits_for_flash =
        |fixture: &Fixture| fixture.repaint_delay().is_none_or(|delay| (now(fixture) + delay.as_secs_f64() - flash_end).abs() < 0.01);
    // The popover fades out inside the Detail panel, which runs while it does. Once it is gone, with the pointer
    // resting where the hex field was, no timer is left but the flash's end: not the field's caret, not a hover or
    // tooltip delay.
    fixture.key(egui::Key::Escape, egui::Modifiers::NONE);
    let mut frames = 0;
    while !(ran(&fixture).is_empty() && fixture.passes() == 1 && waits_for_flash(&fixture)) {
        assert!(frames < 30, "the close settles within half a second: the last frame ran {:?}", ran(&fixture));
        fixture.frame(Vec::new());
        frames += 1;
    }
    fixture.advance(flash_end - now(&fixture)).frame(Vec::new());
    assert_eq!(fixture.passes(), 1, "the flash's end runs one pass");
    assert_eq!(fixture.repaint_delay(), None, "once the flash has ended, nothing waits for a later frame");
    fixture.advance(2.0).frame(Vec::new());
    assert!(ran(&fixture).is_empty(), "a frame two seconds later ran {:?}", ran(&fixture));
    assert_eq!(fixture.passes(), 1, "a frame two seconds later runs one pass");
    assert!(!fixture.repaint_requested(), "a frame two seconds later asks for no repaint");
}

/// A new draft costs one root resolve when it first shows and none in the idle frames after it, with the toggle off and
/// on. With the toggle on the draft is the window's root, which takes it in the frame after the edit: the root's
/// environment is the frame's input.
#[trial]
fn each_new_draft_costs_one_root_resolve_and_its_idle_frames_none() {
    for show_edits in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let (_gallery, mut fixture) = theme_workspace(tmp.path(), show_edits);
        let before = root_token_resolves(fixture.ctx());
        follow_surface(&mut fixture);
        fixture.frame(Vec::new());
        let followed = root_token_resolves(fixture.ctx());
        assert_eq!(followed, before + 1, "toggle {show_edits}: the new draft resolves once");
        fixture.frame(Vec::new());
        assert_eq!(root_token_resolves(fixture.ctx()), followed, "toggle {show_edits}: an idle frame after it resolves nothing");
    }
}

#[trial]
fn a_popover_drag_moves_the_chrome_each_frame_and_builds_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let (_gallery, mut fixture) = theme_workspace(tmp.path(), true);
    open_pin(&mut fixture);
    let area = fixture.by_label("Saturation and brightness").expect("the popover's colour area");
    let mut at = area.rect.left_top() + area.rect.size() * 0.2;
    fixture.frame(vec![pointer::moved(at)]).frame(vec![pointer::press(at)]);
    let mut chromes = Vec::new();
    for step in 0..3 {
        at += area.rect.size() * 0.15;
        let shapes = fixture.frame_shapes_with(vec![pointer::moved(at)]);
        assert!(last_frame_derived_builds(fixture.ctx()).is_empty(), "update {step} built {:?}", last_frame_derived_builds(fixture.ctx()));
        chromes.push(fills_in(shapes, BAR).first().expect("the status bar paints a fill").1);
    }
    let shapes = fixture.frame_shapes_with(vec![pointer::moved(at)]);
    chromes.push(fills_in(shapes, BAR).first().expect("the status bar paints a fill").1);
    for pair in chromes.windows(2) {
        assert_ne!(pair[0], pair[1], "the chrome takes each update's colour: {chromes:?}");
    }
    fixture.frame(vec![pointer::release(at)]);
}
