//! An app's own icon takes the place of every mark components draw themselves (`OwnIcons`), in the box of the mark it
//! replaces, and names nothing differently.

use craft_behavior::kurbo::{Point, Rect as DocRect};
use craft_behavior::{CanvasView, IconId};
use craft_color_ui::ui::{ColorRamp, RampKind, RampPick};
use craft_theme::{Size, Srgba};
use craft_ui::buttons::{Button, IconButton, PopupMark};
use craft_ui::canvas::CanvasScrollbars;
use craft_ui::choice::{Checkbox, Segmented};
use craft_ui::contract::{Bind, CommandSet, Entry, Looks, Props as _, Show as _, ShowContainer as _, SideLabel, Trigger};
use craft_ui::controls::disclosure::Disclosure;
use craft_ui::form::Field;
use craft_ui::menu::{Menu, MenuItem};
use craft_ui::runtime::access::PopupKind;
use craft_ui::runtime::commands::CommandState;
use craft_ui::runtime::env::{Direction, Overrides, ThemeScope, with_env};
use craft_ui::style::{OwnIcons, marks};
use craft_ui::tabs::{DocumentTab, DocumentTabLook, DocumentTabs};
use craft_ui::testing::{Fixture, StoryRegistration, install_spec, trial};
use craft_ui::text::NumberField;
use craft_ui_gallery::viewer::display_name;
use egui::{Rect, Shape, TextureId, Ui, Vec2};
use std::cell::Cell;
use std::rc::Rc;

/// What draws a mark: the stories of some components, one of many stories, or a scene where no story shows it. A
/// scene's button named `Open` is clicked first.
#[derive(Clone, Copy)]
enum Drawn {
    By(&'static [&'static str]),
    /// One story of a component.
    Story(&'static str, &'static str),
    Scene(fn(&mut Ui)),
    /// A scene that needs the app set up, or used, before it draws the mark.
    Set(fn(&mut Ui), fn(&mut Fixture)),
}

/// A mark, a list that replaces it alone, and what draws it.
struct Row {
    mark: &'static str,
    list: fn(&mut Overrides),
    drawn: Drawn,
}

macro_rules! row {
    ($mark:ident, $($component:literal),+) => {
        row!($mark => Drawn::By(&[$($component),+]))
    };
    ($mark:ident => $drawn:expr) => {
        Row {
            mark: marks::$mark,
            list: |scope| {
                static STAR: OwnIcons = OwnIcons::new(concat!("test.", stringify!($mark)), &[(marks::$mark, "star")]);
                scope.own_icons(&STAR);
            },
            drawn: $drawn,
        }
    };
}

fn tool_group(ui: &mut Ui) {
    IconButton::new(IconId::new("plus")).label("Brush").popup(PopupKind::Menu).popup_mark(PopupMark::ToolGroup).show(ui);
}

/// The scroll bars of a document window, which have step arrows.
fn document_bars(ui: &mut Ui) {
    let rect = Rect::from_min_size(egui::pos2(12.0, 12.0), Vec2::new(400.0, 300.0));
    let mut view = CanvasView::new(rect, Point::new(200.0, 150.0), 1.0);
    let document = DocRect::new(0.0, 0.0, 2000.0, 1500.0);
    CanvasScrollbars::new("Scroll bars", Bind::bound(&mut view), document).document_chrome().show_at(ui, rect);
}

/// A menu taller than the window, with strips to scroll it.
fn tall_menu(ui: &mut Ui) {
    let opener = Button::new("Open").show(ui);
    Menu::new("Tall").opened_by(&opener, Trigger::Click).show(ui, |ui, _| {
        for at in 0..40 {
            MenuItem::new(format!("Row {at}")).show(ui);
        }
    });
}

/// A menu of radio rows, one of them not chosen.
fn radio_menu(ui: &mut Ui) {
    let opener = Button::new("Open").show(ui);
    Menu::new("Values").opened_by(&opener, Trigger::Click).show(ui, |ui, _| {
        MenuItem::new("One").radio_mark(true).show(ui);
        MenuItem::new("Two").radio_mark(false).show(ui);
    });
}

fn modified_tab(ui: &mut Ui) {
    let tabs = [DocumentTab::new(0_usize, "Untitled-1").modified(true), DocumentTab::new(1, "Photo.psd")];
    drop(DocumentTabs::new("Documents", &tabs).selected(1).show(ui));
}

/// The document tab look that shows a dot for a modified tab.
fn shrinking_tabs(fixture: &mut Fixture) {
    fixture.root_value(DocumentTabLook::Shrinking);
}

fn ramp(ui: &mut Ui) {
    let held = ui.make_persistent_id("ramp pick");
    let mut pick = ui.data(|data| data.get_temp(held)).unwrap_or_else(|| RampPick::new(Srgba::rgb(0.2, 0.5, 0.8), false));
    let marked = [pick.color; 2];
    ColorRamp::new("Color ramp", RampKind::Spectrum, Bind::bound(&mut pick)).marked(marked).show(ui);
    ui.data_mut(|data| data.insert_temp(held, pick));
}

/// A ramp shows its marker where it was last picked.
fn pick_on_ramp(fixture: &mut Fixture) {
    fixture.settle();
    if let Some(bar) = fixture.by_label("Color ramp") {
        fixture.click(&bar);
    }
}

fn marked_segment(ui: &mut Ui) {
    let entries = [Entry::new(0_u8, "Add").marked(true), Entry::new(1, "Subtract")];
    let mut picked = 1_u8;
    Segmented::new("Combine", Bind::bound(&mut picked), &entries).show(ui);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, CommandSet)]
#[command(prefix = "ownMarksTrial")]
#[non_exhaustive]
enum PanelCommand {
    #[command(label = "Show Brushes")]
    Brushes,
}

fn command_button(ui: &mut Ui) {
    IconButton::command(IconId::new("plus"), PanelCommand::Brushes).show(ui);
}

fn mark_command(fixture: &mut Fixture) {
    fixture.command_state(PanelCommand::Brushes, CommandState::new().marked(true));
}

fn reset_field(ui: &mut Ui, value: f64) {
    let mut value = Some(value);
    Field::new("Opacity").side(SideLabel::new().reset_dot(true)).show(ui, |ui, _| {
        NumberField::new("Opacity", Bind::bound(&mut value).reset(Some(25.0))).show(ui);
    });
}

fn away_from_reset(ui: &mut Ui) {
    reset_field(ui, 40.0);
}

fn at_reset(ui: &mut Ui) {
    reset_field(ui, 25.0);
}

fn rows() -> Vec<Row> {
    vec![
        row!(DISCLOSURE_CLOSED, "Disclosure"),
        row!(DISCLOSURE_OPEN, "Disclosure"),
        row!(SUBMENU => Drawn::Story("MenuItem", "menu_item_marks_and_submenu")),
        row!(DROPDOWN, "ComboBox"),
        row!(DROPDOWN => Drawn::Story("PaintChip", "paint_chip_menu_mark")),
        row!(MENU_BUTTON, "SplitButton", "IconButton"),
        row!(TOOL_GROUP => Drawn::Scene(tool_group)),
        row!(STEP_UP => Drawn::Story("NumberField", "number_field_step_arrows")),
        row!(STEP_DOWN => Drawn::Story("NumberField", "number_field_step_arrows")),
        row!(SCROLL_UP => Drawn::Scene(document_bars)),
        row!(SCROLL_UP => Drawn::Scene(tall_menu)),
        row!(SCROLL_DOWN => Drawn::Scene(document_bars)),
        row!(SCROLL_LEFT => Drawn::Scene(document_bars)),
        row!(SCROLL_RIGHT => Drawn::Scene(document_bars)),
        row!(CHECK, "Checkbox"),
        row!(MIXED, "Checkbox"),
        row!(MIXED => Drawn::Story("Swatch", "swatch_stroke")),
        row!(RADIO, "Radio", "RadioGroup"),
        row!(RADIO => Drawn::Story("MenuItem", "menu_item_marks_and_submenu")),
        row!(RADIO_EMPTY => Drawn::Scene(radio_menu)),
        row!(DOT, "FindingsSummary"),
        row!(DOT => Drawn::Set(modified_tab, shrinking_tabs)),
        row!(DOT => Drawn::Scene(marked_segment)),
        row!(DOT => Drawn::Set(command_button, mark_command)),
        row!(RESET_DIFFERS => Drawn::Scene(away_from_reset)),
        row!(RESET_AT_DEFAULT => Drawn::Scene(at_reset)),
        row!(MARKER, "ColorWheel"),
        row!(MARKER => Drawn::Set(ramp, pick_on_ramp)),
    ]
}

/// How far past what the shared marks painted an app's icon may reach: a catalog icon fills the box of a mark that the
/// shared shape leaves a margin in.
const REACH: f32 = 6.0;

/// The places in the texture of the icons `shape` draws, to the last digit: a printed vertex rounds them.
fn regions(shape: &Shape) -> Vec<(f32, f32)> {
    match shape {
        Shape::Vec(shapes) => shapes.iter().flat_map(regions).collect(),
        Shape::Mesh(mesh) if mesh.texture_id != TextureId::default() => mesh.vertices.iter().map(|vertex| (vertex.uv.x, vertex.uv.y)).collect(),
        _ => Vec::new(),
    }
}

/// The paint of a settled story and the names it reports.
fn shown(mut fixture: Fixture) -> (String, Rect, Vec<String>) {
    fixture.settle();
    if let Some(opener) = fixture.by_label("Open") {
        fixture.click(&opener).settle();
    }
    let shapes = fixture.frame_clipped_shapes();
    let bounds = shapes.iter().fold(Rect::NOTHING, |all, (clip, shape)| all.union(shape.visual_bounding_rect().intersect(*clip)));
    let paint = shapes.iter().map(|(_, shape)| format!("{shape:?} {:?}\n", regions(shape))).collect();
    let tree = fixture.tree();
    let mut names: Vec<String> = tree.keys().into_iter().filter_map(|key| tree.name_of(key).map(str::to_owned)).collect();
    names.sort();
    (paint, bounds, names)
}

/// Whether what `fixture` shows paints differently under the row's list, failing if it then leaves its place or
/// changes a name. `make` builds it, in a scope or not.
fn starred(row: &Row, what: &str, make: impl Fn(Option<fn(&mut Overrides)>) -> Fixture) -> bool {
    let (plain, inside, names) = shown(make(None));
    let (own, bounds, own_names) = shown(make(Some(row.list)));
    if own == plain {
        return false;
    }
    assert_eq!(own_names, names, "{what} under {}: names", row.mark);
    assert!(inside.expand(REACH).contains_rect(bounds), "{what} under {}: {bounds} leaves {inside}", row.mark);
    true
}

/// What a scene shows, in a scope or not.
fn staged(scene: fn(&mut Ui), scope: Option<fn(&mut Overrides)>) -> Fixture {
    Fixture::new(move |ui| match scope {
        Some(scope) => {
            with_env(ui, scope, scene);
        }
        None => scene(ui),
    })
}

/// What the row names that doesn't draw the app's icon: each component on its own, or the scene.
fn undrawn(row: &Row, stories: &[StoryRegistration]) -> Vec<&'static str> {
    let by_scene = |drawn: bool| if drawn { Vec::new() } else { vec!["its scene"] };
    let by_story = |component: &str, only: Option<&str>| {
        let named = |found: &&StoryRegistration| display_name((found.type_name)()) == component && only.is_none_or(|only| found.story.name == only);
        stories.iter().filter(named).any(|found| {
            starred(row, found.story.name, |scope| match scope {
                Some(scope) => Fixture::story_scoped(&found.story, scope),
                None => Fixture::story(&found.story),
            })
        })
    };
    match row.drawn {
        Drawn::By(components) => components.iter().copied().filter(|component| !by_story(component, None)).collect(),
        Drawn::Story(component, story) if by_story(component, Some(story)) => Vec::new(),
        Drawn::Story(_, story) => vec![story],
        Drawn::Scene(scene) => by_scene(starred(row, "its scene", |scope| staged(scene, scope))),
        Drawn::Set(scene, set) => by_scene(starred(row, "its scene", |scope| {
            let mut fixture = staged(scene, scope);
            set(&mut fixture);
            fixture
        })),
    }
}

/// Fails for each of the rows `ours` picks that doesn't draw the app's icon.
fn check(ours: impl Fn(&Row) -> bool) {
    let registry = craft_ui_gallery::registry();
    let unchanged: Vec<String> = rows()
        .iter()
        .enumerate()
        .filter(|(_, row)| ours(row))
        .flat_map(|(at, row)| undrawn(row, registry.stories()).into_iter().map(move |what| format!("{} (row {at}, {what})", row.mark)))
        .collect();
    assert!(unchanged.is_empty(), "nothing draws the app's icon for {unchanged:?}");
}

fn by_story(row: &Row) -> bool {
    matches!(row.drawn, Drawn::By(_) | Drawn::Story(..))
}

#[trial]
fn an_app_icon_takes_the_place_of_each_mark_in_a_story() {
    check(by_story);
}

#[trial]
fn an_app_icon_takes_the_place_of_each_mark_in_a_scene() {
    check(|row| !by_story(row));
}

/// Draws `star` and `plus` as a button's icon and as a check mark: each then has its own place in the texture, where the
/// first icon a window draws has the same place whichever it is.
fn place_icons(ui: &mut Ui) {
    static STAR: OwnIcons = OwnIcons::new("test.place-star", &[(marks::CHECK, "star")]);
    static PLUS: OwnIcons = OwnIcons::new("test.place-plus", &[(marks::CHECK, "plus")]);
    for (name, list) in [("star", &STAR), ("plus", &PLUS)] {
        IconButton::new(IconId::new(name)).label(name).show(ui);
        let scope = |scope: &mut Overrides| {
            scope.own_icons(list);
            scope.id_salt = Some(egui::Id::unique(name));
        };
        with_env(ui, scope, checked_box);
    }
}

/// Shows `inside` in a scope for each of `lists`, the first outermost.
fn scoped(ui: &mut Ui, lists: &[&'static OwnIcons], inside: &mut dyn FnMut(&mut Ui)) {
    match lists.split_first() {
        Some((list, rest)) => {
            with_env(
                ui,
                |o| {
                    let _ = o.own_icons(list);
                },
                |ui| scoped(ui, rest, inside),
            );
        }
        None => inside(ui),
    }
}

/// Where two lists name a mark the inner scope's icon is drawn. A name that is no icon is passed over: the outer list's
/// icon is drawn, or without one the shared mark.
#[trial]
fn the_inner_list_wins_and_an_unknown_icon_leaves_the_mark() {
    static OUTER: OwnIcons = OwnIcons::new("test.outer", &[(marks::CHECK, "star")]);
    static INNER: OwnIcons = OwnIcons::new("test.inner", &[(marks::CHECK, "plus")]);
    static UNKNOWN: OwnIcons = OwnIcons::new("test.unknown", &[(marks::CHECK, "test.none")]);
    let paint = |lists: &'static [&'static OwnIcons]| {
        shown(Fixture::new(move |ui| {
            place_icons(ui);
            scoped(ui, lists, &mut checked_box);
        }))
        .0
    };
    assert_eq!(paint(const { &[&OUTER, &INNER] }), paint(const { &[&INNER] }));
    assert_ne!(paint(const { &[&INNER] }), paint(const { &[&OUTER] }));
    assert_eq!(paint(const { &[&UNKNOWN] }), paint(&[]));
    assert_eq!(paint(const { &[&OUTER, &UNKNOWN] }), paint(const { &[&OUTER] }));
}

/// A scope that sets a theme and a list draws both, whichever it sets first.
#[trial]
fn a_scope_takes_its_list_and_its_theme_in_either_order() {
    static STAR: OwnIcons = OwnIcons::new("test.themed", &[(marks::CHECK, "star")]);
    fn theme(scope: &mut Overrides) {
        scope.theme = Some(ThemeScope::new().density(Size::Comfortable));
    }
    fn list(scope: &mut Overrides) {
        scope.own_icons(&STAR);
    }
    let paint = |set: fn(&mut Overrides)| shown(Fixture::new(move |ui| with_env(ui, set, checked_box))).0;
    let both = paint(|scope| {
        theme(scope);
        list(scope);
    });
    let list_first = paint(|scope| {
        list(scope);
        theme(scope);
    });
    assert_eq!(list_first, both);
    assert_ne!(paint(theme), both);
    assert_ne!(paint(list), both);
}

fn checked_box(ui: &mut Ui) {
    let mut checked = true;
    Checkbox::new(Bind::bound(&mut checked)).label("On").show(ui);
}

fn closed_section(ui: &mut Ui) {
    let mut open = false;
    Disclosure::new(Bind::bound(&mut open)).label("Details").show(ui);
}

#[trial]
fn a_catalog_icon_is_replaced_by_its_name() {
    static PLUS: OwnIcons = OwnIcons::new("test.plus", &[("plus", "star")]);
    let paint = |icon: &'static str, lists: &'static [&'static OwnIcons]| {
        shown(Fixture::new(move |ui| {
            place_icons(ui);
            scoped(ui, lists, &mut |ui| drop(IconButton::new(IconId::new(icon)).label("Brush").show(ui)));
        }))
        .0
    };
    assert_eq!(paint("plus", const { &[&PLUS] }), paint("star", const { &[] }));
    assert_ne!(paint("plus", const { &[&PLUS] }), paint("plus", &[]));
}

/// The paint of a check box in an app installed with `looks`, inside a scope for each of `lists`.
fn installed(looks: Looks, lists: &'static [&'static OwnIcons]) -> String {
    installed_showing(looks, lists, checked_box)
}

/// The paint of `show` in an app installed with `looks`, inside a scope for each of `lists`.
fn installed_showing(looks: Looks, lists: &'static [&'static OwnIcons], mut show: fn(&mut Ui)) -> String {
    let ctx = egui::Context::default();
    craft_ui::install(&ctx, install_spec().looks(looks)).unwrap();
    let screen = Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(400.0, 300.0));
    let mut paint = String::new();
    for _ in 0..3 {
        let mut output = ctx.run_ui(egui::RawInput { screen_rect: Some(screen), ..Default::default() }, |ui| {
            place_icons(ui);
            scoped(ui, lists, &mut show);
        });
        output.textures_delta.clear();
        paint = output.shapes.iter().map(|clipped| format!("{clipped:?} {:?}\n", regions(&clipped.shape))).collect();
    }
    paint
}

#[trial]
fn an_app_wide_list_draws_everywhere_and_a_scope_list_goes_over_it() {
    static STAR: OwnIcons = OwnIcons::new("test.app-star", &[(marks::CHECK, "star")]);
    static PLUS: OwnIcons = OwnIcons::new("test.scope-plus", &[(marks::CHECK, "plus")]);
    let looks = || {
        let mut looks = Looks::new();
        looks.own_icons(&STAR);
        looks
    };
    assert_ne!(installed(looks(), &[]), installed(Looks::new(), &[]));
    assert_eq!(installed(looks(), &[]), installed(Looks::new(), const { &[&STAR] }));
    assert_eq!(installed(looks(), const { &[&PLUS] }), installed(Looks::new(), const { &[&PLUS] }));
}

/// Under a theme with its own icons an app's list for the whole app leaves shared icons to the theme and still draws
/// the marks; a list for an area draws both.
#[trial]
fn a_theme_with_its_own_icons_draws_shared_icons_over_a_list_for_the_app() {
    static OWN: OwnIcons = OwnIcons::new("test.over-theme", &[("close", "star"), (marks::CHECK, "star")]);
    fn in_carbon(ui: &mut Ui, show: fn(&mut Ui)) {
        let mut theme = craft_theme::builtins()[0].clone();
        theme.icon_pack = craft_theme::IconPackId::parse("craft.carbon").ok();
        with_env(
            ui,
            |scope| scope.theme = Some(ThemeScope::new().theme(theme.into())),
            |ui| {
                // The star gets its place in the texture first, so another icon has a place of its own.
                IconButton::new(IconId::new("star")).label("Star").show(ui);
                show(ui);
            },
        );
    }
    let icon = |ui: &mut Ui| in_carbon(ui, |ui| drop(IconButton::new(IconId::new("close")).label("Close").show(ui)));
    let mark = |ui: &mut Ui| in_carbon(ui, checked_box);
    let app = || {
        let mut looks = Looks::new();
        looks.own_icons(&OWN);
        looks
    };
    let area: &'static [&'static OwnIcons] = const { &[&OWN] };
    let paint = |show: fn(&mut Ui)| {
        [installed_showing(Looks::new(), &[], show), installed_showing(app(), &[], show), installed_showing(Looks::new(), area, show)]
    };
    let [shared, in_app, in_area] = paint(icon);
    assert_eq!(in_app, shared, "the theme's icon shows over the list for the app");
    assert_ne!(in_area, shared, "the list for the area shows over the theme's icon");
    let [shared, in_app, in_area] = paint(mark);
    assert_ne!(in_app, shared, "the app's mark shows");
    assert_eq!(in_app, in_area);
}

/// The texture regions of the icons painted: an icon and its mirror image are two regions.
fn icons(fixture: &mut Fixture) -> Vec<String> {
    fixture.settle();
    let shapes = fixture.frame_clipped_shapes();
    shapes.iter().map(|(_, shape)| regions(shape)).filter(|places| !places.is_empty()).map(|places| format!("{places:?}")).collect()
}

#[trial]
fn right_to_left_mirrors_only_a_mark_that_points_along_the_line() {
    static SIDED: OwnIcons = OwnIcons::new("test.sided", &[(marks::DISCLOSURE_CLOSED, "undo"), (marks::CHECK, "undo")]);
    for (scene, flips) in [(closed_section as fn(&mut Ui), true), (checked_box, false)] {
        let mut fixture = Fixture::new(move |ui| {
            let mut scene = scene;
            scoped(ui, const { &[&SIDED] }, &mut scene);
        });
        let forward = icons(&mut fixture);
        fixture.direction(Direction::Rtl);
        let backward = icons(&mut fixture);
        assert_eq!(forward.len(), 1, "the app's icon alone");
        assert_eq!(backward.len(), 1, "the app's icon alone");
        assert_eq!(forward != backward, flips);
    }
}

/// In place of an arrow that flips, a catalog icon that points nowhere along the line stays as it is.
#[trial]
fn a_catalog_icon_flips_as_the_catalog_says() {
    static STAR: OwnIcons = OwnIcons::new("test.unsided", &[("chevron_right", "star")]);
    static UNDO: OwnIcons = OwnIcons::new("test.sided-icon", &[("chevron_right", "undo")]);
    for (lists, flips) in [(&[][..], true), (const { &[&UNDO] }, true), (const { &[&STAR] }, false)] {
        let mut fixture = Fixture::new(move |ui| {
            scoped(ui, lists, &mut |ui| drop(IconButton::new(IconId::new("chevron_right")).label("Next").show(ui)));
        });
        let forward = icons(&mut fixture);
        fixture.direction(Direction::Rtl);
        assert_eq!(forward != icons(&mut fixture), flips);
    }
}

#[trial]
fn the_shared_mark_is_back_in_the_frame_without_the_list() {
    static STAR: OwnIcons = OwnIcons::new("test.passing", &[(marks::CHECK, "star")]);
    let listed = Rc::new(Cell::new(false));
    let seen = Rc::clone(&listed);
    let mut fixture = Fixture::new(move |ui| {
        let listed = seen.get();
        with_env(
            ui,
            move |o| {
                if listed {
                    o.own_icons(&STAR);
                }
            },
            checked_box,
        );
    });
    let paint = |fixture: &mut Fixture| format!("{:?}", fixture.frame_clipped_shapes());
    fixture.settle();
    let shared = paint(&mut fixture);
    listed.set(true);
    assert_ne!(paint(&mut fixture), shared);
    listed.set(false);
    assert_eq!(paint(&mut fixture), shared);
}
