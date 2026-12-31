//! Shortcut presentation uses display ranks without changing the keymap.

use craft_keymap::{CommandDef, Keymap, Platform, Scope, Scopes};
use craft_menu::shortcuts::{Area, CommandRowStyle, DialogState, HostedShortcuts};
use craft_ui::contract::Role;
use craft_ui::dialog::DialogHost;
use craft_ui::runtime::env::with_env;
use craft_ui::style::Adjust;
use craft_ui::testing::{Fixture, trial};

use super::fixture::{Rig, options};

fn catalog() -> Keymap {
    let tool = |id: &str, label: &str| CommandDef::new(id, label, Scope::app()).with_path(vec!["Tools".into(), label.into()]);
    Keymap::new(
        vec![
            tool("tool.extra", "Extra Tool"),
            tool("tool.second", "Second Tool").with_icon("save"),
            tool("tool.tie", "Tied Tool"),
            tool("tool.first", "First Tool"),
            tool("tool.other", "Other Tool"),
        ],
        Scopes::new(),
        Platform::Mac,
    )
}

fn rank(command: &CommandDef) -> Option<usize> {
    match command.command.id.as_str() {
        "tool.first" => Some(0),
        "tool.second" | "tool.tie" => Some(1),
        _ => None,
    }
}

fn rig(ordered: bool) -> Rig {
    let mut opts = options();
    opts.own_areas = true;
    opts.area_tabs = true;
    let area = Area::new("tools", "Tools", |_| true);
    opts.areas = vec![if ordered { area.order_by(rank).with_icons() } else { area }, Area::new("other", "Other", |_| true)];
    Rig::new(catalog(), opts, None)
}

/// The labels' painted positions establish the visible order.
fn visible_order(rig: &Rig) -> Vec<&'static str> {
    let texts = rig.fixture.texts();
    let mut labels: Vec<_> = ["Extra Tool", "Second Tool", "Tied Tool", "First Tool", "Other Tool"]
        .into_iter()
        .filter_map(|label| texts.iter().find(|text| text.text == label).map(|text| (label, text.rect.top())))
        .collect();
    labels.sort_by(|a, b| a.1.total_cmp(&b.1));
    labels.into_iter().map(|(label, _)| label).collect()
}

#[trial]
fn area_order_is_stable_searchable_and_does_not_reorder_the_catalog() {
    let mut rig = rig(true);
    assert_eq!(visible_order(&rig), ["First Tool", "Second Tool", "Tied Tool", "Extra Tool", "Other Tool"]);
    let ids: Vec<_> = rig.shared.borrow().km.catalog().iter().map(|def| def.command.id.clone()).collect();
    assert_eq!(ids, ["tool.extra", "tool.second", "tool.tie", "tool.first", "tool.other"]);
    let search = rig.find("Search:");
    rig.fixture.click(&search);
    rig.fixture.type_text("Tool");
    rig.fixture.idle(2);
    assert_eq!(visible_order(&rig), ["First Tool", "Second Tool", "Tied Tool", "Extra Tool", "Other Tool"]);
    rig.click("Other");
    assert_eq!(visible_order(&rig), ["Extra Tool", "Second Tool", "Tied Tool", "First Tool", "Other Tool"]);
}

#[trial]
fn an_icon_reserves_visible_space_only_for_its_command() {
    let mut default = rig(false);
    let texts = default.fixture.texts();
    let left = |label: &str| texts.iter().find(|text| text.text == label).expect("painted label").rect.left();
    assert_eq!(left("Second Tool"), left("Extra Tool"), "icons are hidden by default");
    let row = default.named("Second Tool", craft_ui::contract::Role::ROW).rect;
    assert!(
        !default.fixture.frame_shapes().iter().any(|shape| {
            let rect = match shape {
                egui::Shape::Rect(rect) if shape.texture_id() != egui::TextureId::default() => rect.rect,
                egui::Shape::Mesh(mesh) if mesh.texture_id != egui::TextureId::default() => mesh.calc_bounds(),
                _ => return false,
            };
            row.contains(rect.center()) && rect.center().x < row.left() + 30.0
        }),
        "default area paints no icon"
    );
    let mut rig = rig(true);
    assert_eq!(visible_order(&rig), ["First Tool", "Second Tool", "Tied Tool", "Extra Tool", "Other Tool"]);
    let texts = rig.fixture.texts();
    let left = |label: &str| texts.iter().find(|text| text.text == label).expect("painted label").rect.left();
    assert!(left("Second Tool") > left("Extra Tool"), "the icon precedes the label");
    assert_eq!(left("Extra Tool"), left("Tied Tool"), "rows without icons keep their normal alignment");
    let label_left = left("Second Tool");
    let row = rig.named("Second Tool", craft_ui::contract::Role::ROW).rect;
    let shapes = rig.fixture.frame_shapes();
    let icon_drawn = shapes.iter().any(|shape| {
        let rect = match shape {
            egui::Shape::Rect(rect) if shape.texture_id() != egui::TextureId::default() => rect.rect,
            egui::Shape::Mesh(mesh) if mesh.texture_id != egui::TextureId::default() => mesh.calc_bounds(),
            _ => return false,
        };
        row.contains(rect.center()) && rect.center().x < label_left
    });
    assert!(icon_drawn, "the command icon is painted before its label");
}

#[trial]
fn duplicate_area_ids_include_rows_from_each_definition() {
    let mut opts = options();
    opts.own_areas = true;
    opts.areas = vec![Area::new("tools", "Tools", |b| b.command.id == "tool.first"), Area::new("tools", "Tools", |b| b.command.id == "tool.second")];
    let rig = Rig::new(catalog(), opts, None);
    assert_eq!(visible_order(&rig), ["Second Tool", "First Tool"]);
}

/// Whether a texture is painted inside the row named `label`, left of where its label text starts.
fn icon_before(rig: &mut Rig, label: &str) -> bool {
    let texts = rig.fixture.texts();
    let label_left = texts.iter().find(|text| text.text == label).expect("painted label").rect.left();
    // A table row, or a list's row: an item or an option of a selectable list.
    use craft_ui::contract::Role;
    let role = [Role::ROW, Role::LIST_BOX_OPTION, Role::LIST_ITEM].into_iter().find(|role| rig.has_role(*role, label)).expect("the row");
    let row = rig.named(label, role).rect;
    rig.fixture.frame_shapes().iter().any(|shape| {
        let rect = match shape {
            egui::Shape::Rect(rect) if shape.texture_id() != egui::TextureId::default() => rect.rect,
            egui::Shape::Mesh(mesh) if mesh.texture_id != egui::TextureId::default() => mesh.calc_bounds(),
            _ => return false,
        };
        row.contains(rect.center()) && rect.center().x < label_left
    })
}

/// The command lists layout shows an area's icons too: before the label of a command that has one, and none before
/// one that has none.
#[trial]
fn the_command_lists_show_an_areas_icons() {
    let mut opts = options();
    opts.own_areas = true;
    opts.layout = craft_menu::shortcuts::Layout::CommandLists;
    opts.areas = vec![Area::new("tools", "Tools", |_| true).order_by(rank).with_icons()];
    let mut rig = Rig::new(catalog(), opts, None);
    assert!(icon_before(&mut rig, "Second Tool"), "the command's icon is painted before its label");
    assert!(!icon_before(&mut rig, "Extra Tool"), "a command without an icon paints none");
}

/// Changing an area's order or icons while the dialog is open shows at once, as opening it with them does.
#[trial]
fn a_presentation_change_in_an_open_dialog_shows_at_once() {
    let mut rig = rig(false);
    assert_eq!(visible_order(&rig), ["Extra Tool", "Second Tool", "Tied Tool", "First Tool", "Other Tool"]);
    rig.shared.borrow_mut().options.areas[0] = Area::new("tools", "Tools", |_| true).order_by(rank).with_icons();
    rig.pass();
    assert_eq!(visible_order(&rig), ["First Tool", "Second Tool", "Tied Tool", "Extra Tool", "Other Tool"]);
    assert!(icon_before(&mut rig, "Second Tool"), "the icon shows without reopening");
}

/// Turning a display order on while a command is selected moves the keyboard lead with the rows: the next Down goes to
/// the command after the selected one in the new order, not to the row that took its old place.
#[trial]
fn a_new_display_order_starts_the_keyboard_from_the_selected_command() {
    let mut opts = options();
    opts.own_areas = true;
    opts.layout = craft_menu::shortcuts::Layout::CommandLists;
    opts.areas = vec![Area::new("tools", "Tools", |_| true)];
    let mut rig = Rig::new(catalog(), opts, None);
    rig.click("First Tool");
    rig.shared.borrow_mut().options.areas[0] = Area::new("tools", "Tools", |_| true).order_by(rank);
    rig.pass();
    rig.press(egui::Modifiers::NONE, egui::Key::ArrowDown);
    let selected = {
        let shared = rig.shared.borrow();
        shared.state.snapshot(&shared.km)
    }
    .expect("the dialog has shown")
    .selected;
    assert_eq!(selected, Some(craft_keymap::CommandRef::from("tool.second")), "Down goes to the next command in the new order");
}

/// An order that ranks nothing keeps the commands' order but drops the table's group headers, which moves every row
/// up: the next Down still goes to the command after the selected one, not to the row that took its old place.
#[trial]
fn dropping_the_group_headers_starts_the_keyboard_from_the_selected_command() {
    let mut opts = options();
    opts.own_areas = true;
    opts.areas = vec![Area::new("tools", "Tools", |_| true)];
    let mut rig = Rig::new(catalog(), opts, None);
    rig.click("Extra Tool");
    rig.shared.borrow_mut().options.areas[0] = Area::new("tools", "Tools", |_| true).order_by(|_| None);
    rig.pass();
    rig.press(egui::Modifiers::NONE, egui::Key::ArrowDown);
    let selected = {
        let shared = rig.shared.borrow();
        shared.state.snapshot(&shared.km)
    }
    .expect("the dialog has shown")
    .selected;
    assert_eq!(selected, Some(craft_keymap::CommandRef::from("tool.second")), "Down goes to the next command");
}

static ICON: Adjust<CommandRowStyle> = Adjust::new("test.command-icon", |style, _| style.icon *= 2.0);

/// The icon an app doubled is drawn inside its command's row.
#[trial]
fn a_commands_icon_stays_in_its_row() {
    let mut opts = options();
    opts.own_areas = true;
    opts.areas = vec![Area::new("tools", "Tools", |_| true).with_icons()];
    let mut host = DialogHost::new();
    host.open(HostedShortcuts::new(catalog()).options(opts).state(DialogState::new()));
    let mut fixture = Fixture::new(move |ui| with_env(ui, |scope| _ = scope.adjust(&ICON), |ui| host.run(ui)));
    fixture.room(egui::vec2(1000.0, 700.0)).settle();
    let label = fixture.texts().iter().find(|text| text.text == "Second Tool").expect("the command is painted").rect;
    let rows = fixture.by_role(Role::ROW);
    let row = rows.iter().map(|row| row.rect).find(|row| row.contains(label.center())).expect("the command's row");
    let shapes = fixture.frame_shapes();
    let icon = shapes.iter().filter(|shape| shape.texture_id() != egui::TextureId::default()).filter_map(|shape| match shape {
        egui::Shape::Text(_) => None,
        _ => Some(shape.visual_bounding_rect()),
    });
    let icon = icon.filter(|at| row.contains(at.center()) && at.center().x < label.left()).max_by(|a, b| a.height().total_cmp(&b.height()));
    let icon = icon.expect("the command's icon is drawn");
    let room = row.expand(0.5);
    assert!(room.contains_rect(icon), "the icon {icon:?} leaves the row {row:?}");
}
