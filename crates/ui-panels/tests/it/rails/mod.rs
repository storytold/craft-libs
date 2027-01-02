//! The rail's own logic: which tool a slot shows, what the rail remembers, where a drop goes, the flyout's hold and
//! click, a press dragged away, the flyout's tear-off bar and the window a torn-off group floats in.

pub(crate) mod drawer;
pub(crate) mod extras;
pub(crate) mod flyout_click_closes;
pub(crate) mod flyout_hold_threshold;
pub(crate) mod flyout_marks;
pub(crate) mod hover_open;
pub(crate) mod locate;
pub(crate) mod rule_looks;
pub(crate) mod script_row;
pub(crate) mod tool_settings;
pub(crate) mod work;

pub(crate) mod flyout_context_selects;

use craft_behavior::{GesturePhase, Mixed, PartKey};

use craft_theme::Size;
use craft_ui::buttons::IconButtonStyle;
use craft_ui::contract::overlay::{PlacementChange, PlacementKind};
use craft_ui::contract::{Props as _, Role, Show as _, Tracked};
use craft_ui::docking::{DockSizes, FloatingGroup, GroupDrag};
use craft_ui::rails::{FlyoutButton, FlyoutReleaseAway, LastUsed, RailDensity, RailTool, ToolRail, ToolSlot};
use craft_ui::runtime::commands::EditCommands;
use craft_ui::runtime::drag;
use craft_ui::runtime::env::{Overrides, RootEnv, ThemeScope, with_env};
use craft_ui::runtime::frame::take_output;
use craft_ui::style::{Adjust, StyleCx, TokenAdjust};
use craft_ui::testing::focus::AccessActionKind;
use craft_ui::testing::pointer::{moved, press, secondary};
use craft_ui::testing::{Fixture, Target, trial};
use egui::{Key, Modifiers, Pos2, Rect, Ui, Vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const UNDO: u8 = 1;
const REDO: u8 = 2;
const CUT: u8 = 3;
/// More than the 0.15 s a press must be held to open the flyout.
const HELD: f64 = 0.7;

fn tools(ids: &[u8]) -> Vec<RailTool<u8>> {
    let command = |id: u8| match id {
        UNDO => EditCommands::Undo,
        REDO => EditCommands::Redo,
        _ => EditCommands::Cut,
    };
    ids.iter().map(|id| RailTool::new(*id, command(*id))).collect()
}

struct Rig {
    fixture: Fixture,
    selected: Rc<RefCell<Vec<u8>>>,
    doubles: Rc<Cell<u32>>,
    activations: Rc<Cell<u32>>,
}

/// A button over the three tools that shows the tool last selected, with `click` as its click command.
fn build(hold_selects: bool, click: Option<EditCommands>) -> Rig {
    build_double(hold_selects, click, false)
}

fn build_double(hold_selects: bool, click: Option<EditCommands>, double_open: bool) -> Rig {
    let selected = Rc::new(RefCell::new(Vec::new()));
    let doubles = Rc::new(Cell::new(0_u32));
    let activations = Rc::new(Cell::new(0_u32));
    let shown = Rc::new(Cell::new(UNDO));
    let (seen, counted, current, activated) = (selected.clone(), doubles.clone(), shown, activations.clone());
    let mut fixture = Fixture::new(move |ui| {
        let all = tools(&[UNDO, REDO, CUT]);
        let at = current.get();
        let mut button = FlyoutButton::new(&all, &at).hold_selects(hold_selects).double_click_opens(double_open);
        if double_open {
            button = button.selected(true);
        }
        if let Some(command) = click {
            button = button.click(command);
        }
        let out = button.show(ui);
        if let Some(tool) = out.select {
            current.set(tool);
            seen.borrow_mut().push(tool);
        }
        if out.double_clicked {
            counted.set(counted.get() + 1);
        }
        if out.activated {
            activated.set(activated.get() + 1);
        }
    });
    fixture.settle();
    Rig { fixture, selected, doubles, activations }
}

fn rig(hold_selects: bool) -> Rig {
    build(hold_selects, None)
}

/// How many commands fired since the last call.
fn fired(rig: &Rig) -> usize {
    take_output(rig.fixture.ctx()).fired.len()
}

fn button(rig: &Rig) -> craft_ui::testing::Target {
    rig.fixture.by_role(Role::BUTTON).into_iter().next().expect("the flyout button shows")
}

/// Opting in to double-clicks must not give a single tool the drag gesture of a group.
#[trial]
fn a_first_drag_off_an_opted_in_one_tool_slot_keeps_the_flyout_closed() {
    use craft_ui::contract::Tracked;
    use craft_ui::rails::{LastUsed, ToolRail, ToolSlot};
    let slots = Tracked::new(vec![ToolSlot::new(0, tools(&[CUT]))]);
    let last = Tracked::new(LastUsed::default());
    let mut fixture = Fixture::new(move |ui| {
        let _ = ToolRail::new("Tools", &slots, &CUT, &last).double_click_flyouts().show_rail(ui, |_, _| {});
    });
    fixture.room(Vec2::new(500.0, 600.0)).settle();
    let slot = fixture.by_label("Cut").expect("the one-tool slot");
    let away = Vec2::new(slot.rect.width() * 1.5, 0.0);
    fixture.drag_hold_at(slot.center(), away).idle(2);
    assert!(fixture.by_role(Role::MENU).is_empty(), "the first drag cannot open the single row");
    fixture.release_at(slot.center() + away).idle(2);
    assert!(fixture.by_role(Role::MENU).is_empty());
}

/// A click on a button that a tool slot takes the place of, or a right click on the slot, is not the first click of a
/// double-click on the slot: the next press opens no flyout and reports no double-click, and the one after it does.
#[trial]
fn a_press_on_a_slot_that_follows_another_click_is_no_double_click() {
    use craft_ui::buttons::Button;
    let (slot, doubles) = (Rc::new(Cell::new(true)), Rc::new(Cell::new(0_u32)));
    let (shows_slot, counted) = (slot.clone(), doubles.clone());
    let mut fixture = Fixture::new(move |ui| {
        if !shows_slot.get() {
            let room = ui.max_rect();
            Button::new("Tools").show_at(ui, room);
            return;
        }
        let out = FlyoutButton::new(&tools(&[UNDO, REDO]), &UNDO).double_click_opens(true).selected(true).show(ui);
        counted.set(counted.get() + u32::from(out.double_clicked));
    });
    fixture.room(Vec2::new(400.0, 300.0)).settle();
    let at = fixture.by_label("Undo").expect("the slot").center();
    slot.set(false);
    fixture.settle();
    assert!(fixture.by_label("Tools").expect("the button shows").rect.contains(at), "the button covers the slot's place");
    fixture.click_at(at);
    slot.set(true);
    fixture.idle(2);
    fixture.click_at(at).idle(2);
    assert!(fixture.by_role(Role::MENU).is_empty() && doubles.get() == 0, "one press on the slot");
    fixture.click_at(at).idle(2);
    assert!(!fixture.by_role(Role::MENU).is_empty(), "two presses on the slot open its flyout");
    assert_eq!(doubles.get(), 1, "and report one double-click");
}

/// A double-click opens a slot's flyout only when the rail opts in, also when its first click selected the tool, and a
/// one-tool slot shows a one-row flyout; a single click opens nothing.
#[trial]
fn an_opted_in_rail_opens_the_checked_group_on_a_double_click() {
    use craft_ui::contract::Tracked;
    use craft_ui::rails::{LastUsed, ToolRail, ToolSlot};
    for (opted_in, initially, label, rows) in
        [(false, UNDO, "Undo", 0), (true, UNDO, "Undo", 2), (true, CUT, "Undo", 2), (true, UNDO, "Cut", 1), (false, UNDO, "Cut", 0)]
    {
        let current = Rc::new(Cell::new(initially));
        let picked = Rc::clone(&current);
        let slots = Tracked::new(vec![ToolSlot::new(0, tools(&[UNDO, REDO])), ToolSlot::new(1, tools(&[CUT]))]);
        let last = Tracked::new(LastUsed::default());
        let mut fixture = Fixture::new(move |ui| {
            let current = picked.get();
            let rail = ToolRail::new("Tools", &slots, &current, &last);
            let rail = if opted_in { rail.double_click_flyouts() } else { rail };
            let out = rail.show_rail(ui, |_, _| {});
            if let Some(tool) = out.select {
                picked.set(tool);
            }
        });
        fixture.room(Vec2::new(500.0, 600.0)).settle();
        let target = fixture.by_label(label).expect("the slot");
        fixture.click(&target).idle(2);
        assert!(fixture.by_role(Role::MENU).is_empty(), "a single click never opens the group");
        let tool = if label == "Cut" { CUT } else { UNDO };
        assert_eq!(current.get(), tool);
        fixture.click(&target).idle(3);
        let case = format!("opted_in={opted_in}, initially={initially:?}, label={label}");
        assert_eq!(fixture.by_role(Role::MENU).is_empty(), rows == 0, "{case}");
        if rows > 0 {
            let rows_shown = fixture.by_role(Role::MENU_ITEM_CHECK_BOX);
            assert_eq!(rows_shown.len(), rows, "{case}");
            let checked: Vec<_> = rows_shown
                .iter()
                .filter(|row| fixture.tree().toggled_of(row.node) == Some(Mixed::Same(true)))
                .map(|row| fixture.tree().name_of(row.node))
                .collect();
            assert_eq!(checked, [Some(label)], "{case}");
        }
    }
}

#[trial]
fn a_host_title_names_only_the_button_and_keeps_its_command_shortcut() {
    let mut fixture = Fixture::new(|ui| {
        let all = tools(&[UNDO]);
        FlyoutButton::new(&all, &UNDO).button_title(craft_ui::runtime::env::Label::from("Reverse the last edit")).show(ui);
    });
    fixture.settle();
    let button = fixture.by_label("Reverse the last edit").expect("the face uses the supplied name");
    let command = craft_ui::runtime::commands::resolve(fixture.ctx(), EditCommands::Undo);
    assert_eq!(command.label.as_ref(), "Undo", "the command keeps its own title");
    let chord = command.chord_text.as_deref().expect("Undo has a shortcut");
    let tip = format!("Reverse the last edit ({chord})");
    fixture.frame(vec![moved(button.center())]);
    fixture.advance(craft_ui::contract::tooltip::DELAY);
    fixture.settle();
    assert!(fixture.texts().iter().any(|run| run.text == tip), "the button shows the new title and its command's shortcut");

    fixture.click(&button);
    fixture.idle(2);
    let fired = take_output(fixture.ctx()).fired;
    assert_eq!(fired.len(), 1);
    assert_eq!(fired[0].command, EditCommands::Undo.into(), "the same command still fires");
}

#[trial]
fn a_click_selects_the_shown_tool_and_holding_opens_the_flyout() {
    let mut clicked_rig = rig(true);
    let target = button(&clicked_rig);
    clicked_rig.fixture.click(&target);
    clicked_rig.fixture.idle(3);
    assert_eq!(*clicked_rig.selected.borrow(), [UNDO], "a click selects the shown tool");
    assert!(clicked_rig.fixture.by_role(Role::MENU).is_empty(), "a click opens no flyout");

    let mut held = rig(true);
    let target = button(&held);
    held.fixture.press(&target);
    held.fixture.advance(HELD);
    held.fixture.idle(3);
    assert!(!held.fixture.by_role(Role::MENU).is_empty(), "a held press opens the flyout");
}

/// Dragging a press away from the button opens the flyout, and releasing that press over a row picks the row's tool.
#[trial]
fn dragging_a_press_away_opens_the_flyout_and_releasing_over_a_row_picks_it() {
    let mut dragged = rig(true);
    let target = button(&dragged);
    let away = egui::Vec2::new(target.rect.width() * 1.5, 0.0);
    dragged.fixture.drag_hold_at(target.center(), away);
    dragged.fixture.idle(2);
    assert!(!dragged.fixture.by_role(Role::MENU).is_empty(), "a press dragged off the button opens the flyout");
    let row = dragged.fixture.by_label("Redo").expect("the flyout lists Redo");
    dragged.fixture.frame(vec![craft_ui::testing::pointer::moved(row.center())]);
    dragged.fixture.release_at(row.center()).idle(2);
    assert_eq!(*dragged.selected.borrow(), [REDO], "releasing over Redo picks it and nothing else");
}

#[trial]
fn the_flyout_highlights_the_row_under_the_opening_press() {
    let mut held = rig(true);
    let target = button(&held);
    held.fixture.press(&target).advance(HELD).idle(3);
    let redo = held.fixture.by_label("Redo").expect("the held flyout lists Redo");
    let cut = held.fixture.by_label("Cut").expect("the held flyout lists Cut");
    let fills = |shapes: Vec<egui::Shape>, row: &Target| {
        shapes
            .into_iter()
            .filter_map(|shape| match shape {
                egui::Shape::Rect(shape) if shape.rect.contains(row.center()) && row.rect.expand(1.0).contains_rect(shape.rect) => Some(shape.fill),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let redo_idle = fills(held.fixture.frame_shapes(), &redo);
    let cut_idle = fills(held.fixture.frame_shapes(), &cut);
    let redo_hover = fills(held.fixture.frame_shapes_with(vec![moved(redo.center())]), &redo);
    assert_ne!(redo_hover, redo_idle, "a held pointer over Redo paints its row highlight");
    held.fixture.frame(vec![moved(cut.center())]);
    let redo_after_move = fills(held.fixture.frame_shapes(), &redo);
    let cut_hover = fills(held.fixture.frame_shapes(), &cut);
    assert_eq!(redo_after_move, redo_idle, "the old candidate clears when the pointer leaves it");
    assert_ne!(cut_hover, cut_idle, "the highlight follows the pointer to Cut");
    assert!(held.selected.borrow().is_empty(), "the held press has not selected a tool");
    held.fixture.frame(vec![craft_ui::testing::pointer::release(cut.center()), moved(redo.center())]).idle(2);
    assert_eq!(*held.selected.borrow(), [CUT], "release selects Cut even if the pointer moves again in the same frame");
}

/// Under `FlyoutReleaseAway::StaysOpen` (FilmCraft's) a flyout opened by dragging the press away stays open when that
/// press is released over neither the flyout nor the button: only a release over the bar or a row ends it, and the
/// release picks and fires nothing. The default closes it (photocraft#17831; `rails::extras`).
#[trial]
fn a_dragged_open_flyout_released_elsewhere_stays_open() {
    let mut dragged = rig(true);
    let mut root = RootEnv::default();
    root.values.set(FlyoutReleaseAway::StaysOpen);
    dragged.fixture.root(root);
    let target = button(&dragged);
    let away = Vec2::new(target.rect.width() * 1.5, 0.0);
    dragged.fixture.drag_hold_at(target.center(), away);
    dragged.fixture.idle(2);
    let flyout = dragged.fixture.by_role(Role::MENU).first().expect("a press dragged off the button opens the flyout").rect;
    let _ = fired(&dragged);
    // Under the button and past the flyout's bottom: over no row, no bar and not the button.
    let elsewhere = Pos2::new(target.rect.center().x, flyout.bottom().max(target.rect.bottom()) + target.rect.height());
    assert!(!flyout.contains(elsewhere) && !target.rect.contains(elsewhere), "{elsewhere:?} is off the flyout {flyout:?} and the button");
    dragged.fixture.frame(vec![moved(elsewhere)]);
    dragged.fixture.release_at(elsewhere).idle(2);
    assert!(!dragged.fixture.by_role(Role::MENU).is_empty(), "a release elsewhere leaves the flyout open");
    assert_eq!(fired(&dragged), 0, "a release elsewhere fires nothing");
    assert!(dragged.selected.borrow().is_empty(), "a release elsewhere selects no tool");
}

/// A rail keyed `tools` names each slot's button by the tool it shows, `tools.<tool>`, and with a flyout open each of
/// its rows `tools.select.<tool>`; a group's tool the button does not show has no key on the rail.
#[trial]
fn a_keyed_rail_names_its_slots_and_flyout_rows() {
    // The rail's keys need a `ToolRail`, which `rig` (a lone `FlyoutButton`) does not show; built as `locate.rs` does.
    let keyed = |ids: &[u8]| -> Vec<RailTool<u8>> {
        tools(ids)
            .into_iter()
            .map(|tool| {
                let name = match tool.id {
                    UNDO => "Undo",
                    REDO => "Redo",
                    _ => "Cut",
                };
                tool.key(name)
            })
            .collect()
    };
    let slots = Tracked::new(vec![ToolSlot::new(0, keyed(&[UNDO, REDO])), ToolSlot::new(1, keyed(&[CUT]))]);
    let last = Tracked::new(LastUsed::default());
    let mut fixture = Fixture::new(move |ui| {
        let _ = ToolRail::new("Tools", &slots, &UNDO, &last).automation_key("tools").show_rail(ui, |_, _| {});
    });
    fixture.settle();
    let undo = fixture.by_label("Undo").expect("the first slot shows Undo");
    let cut = fixture.by_label("Cut").expect("the second slot shows Cut");
    assert_eq!(fixture.tree().find_key("tools.Undo"), vec![undo.node], "a slot's button is keyed by the tool it shows");
    assert_eq!(fixture.tree().find_key("tools.Cut"), vec![cut.node], "every slot's button is keyed");
    assert!(fixture.tree().find_key("tools.Redo").is_empty(), "a group's tool the button does not show has no key on the rail");

    fixture.press(&undo);
    fixture.advance(HELD);
    fixture.idle(3);
    assert!(!fixture.by_role(Role::MENU).is_empty(), "a held press opens the flyout");
    let redo = fixture.by_label("Redo").expect("the flyout lists Redo");
    assert_eq!(fixture.tree().find_key("tools.select.Redo"), vec![redo.node], "the hidden tool's row is keyed under `select`");
    let undo_row = fixture.tree().find_key("tools.select.Undo");
    assert_eq!(undo_row.len(), 1, "the shown tool's row is keyed under `select` too");
    assert_ne!(undo_row[0], undo.node, "the shown tool's row is its own node, apart from the slot's button");
}

/// The flyout marks only the shown tool, with a check, as the reference application's tool flyouts do: the other
/// rows draw no mark, not the empty ring of an unchosen radio row (photocraft#17102).
#[trial]
fn the_flyout_checks_the_shown_tool_and_marks_no_other_row() {
    let mut held = rig(true);
    let target = button(&held);
    held.fixture.press(&target);
    held.fixture.advance(HELD);
    held.fixture.idle(3);
    assert!(!held.fixture.by_role(Role::MENU).is_empty(), "a held press opens the flyout");
    // The rows, not the rail button that also bears the shown tool's name.
    let checked = |fixture: &Fixture, label: &str| {
        let rows = fixture.by_role(Role::MENU_ITEM_CHECK_BOX);
        let row = rows.iter().find(|row| fixture.tree().name_of(row.node) == Some(label));
        fixture.tree().toggled_of(row.unwrap_or_else(|| panic!("the flyout lists {label}")).node)
    };
    assert_eq!(checked(&held.fixture, "Undo"), Some(Mixed::Same(true)), "the shown tool's row is checked");
    assert_eq!(checked(&held.fixture, "Redo"), Some(Mixed::Same(false)), "another tool's row is not");
    let rings = held
        .fixture
        .frame_shapes()
        .iter()
        .filter(|shape| matches!(shape, egui::Shape::Circle(circle) if circle.stroke.width > 0.0 && circle.fill == egui::Color32::TRANSPARENT))
        .count();
    assert_eq!(rings, 0, "no row of the flyout draws an empty ring");
}

/// A flyout of a tool low on the rail, too tall for the room under the tool's top, slides up to stay in the window
/// as PhotoCraft's tool flyouts do, rather than opening upward from the tool as a submenu does.
#[trial]
fn the_flyout_of_a_low_tool_slides_up_to_stay_in_the_window() {
    let all: Vec<RailTool<u8>> = (0..12u8).map(|id| RailTool::new(id, EditCommands::Cut)).collect();
    let mut fixture = Fixture::new(move |ui| {
        ui.add_space(440.0);
        FlyoutButton::new(&all, &0).show(ui);
    });
    fixture.settle();
    let target = fixture.by_role(Role::BUTTON).into_iter().next().expect("the flyout button shows");
    fixture.press(&target);
    fixture.advance(HELD);
    fixture.idle(3);
    let flyout = fixture.by_role(Role::MENU).first().expect("a held press opens the flyout").rect;
    let window = fixture.ctx().content_rect();
    assert!(target.rect.top() + flyout.height() > window.bottom(), "the flyout does not fit under the tool's top");
    assert!(window.contains_rect(flyout), "the flyout {flyout:?} stays in the window {window:?}");
    assert!(flyout.bottom() > target.rect.bottom() + 1.0, "it slides: its bottom {} is below the tool's {}", flyout.bottom(), target.rect.bottom());
}

/// A tool group's button is one access node: the corner mark is the pointer's and adds no node, so a screen reader
/// reads the tool once. The button reports that it opens a menu and whether the flyout is open, Expand and Collapse
/// on it open and close the flyout, and a press on the mark still opens it at once.
#[trial]
fn a_tool_groups_button_is_one_node_that_reports_and_opens_the_flyout() {
    let owner = Rc::new(Cell::new(None));
    let seen = owner.clone();
    let all = tools(&[UNDO, REDO, CUT]);
    let mut fixture = Fixture::new(move |ui| {
        let out = FlyoutButton::new(&all, &UNDO).show(ui);
        seen.set(Some(out.response.id));
    });
    fixture.settle();
    let named = |fixture: &Fixture| -> Vec<Target> {
        fixture.by_role(Role::BUTTON).into_iter().filter(|button| fixture.tree().name_of(button.node) == Some("Undo")).collect()
    };
    let buttons = named(&fixture);
    let rects: Vec<Rect> = buttons.iter().map(|button| button.rect).collect();
    assert_eq!(buttons.len(), 1, "one Button node is named after the tool: {rects:?}");
    let button = buttons[0];
    let menu = Some(craft_ui::contract::PopupKind::Menu);
    assert_eq!(fixture.tree().has_popup_of(button.node), menu, "the button says it opens a menu");
    assert_eq!(fixture.tree().expanded_of(button.node), Some(false), "the button reports the flyout closed");

    take_output(fixture.ctx());
    fixture.access(AccessActionKind::Expand, &button).idle(2);
    assert!(!fixture.by_role(Role::MENU).is_empty(), "Expand on the button opens the flyout");
    assert!(take_output(fixture.ctx()).fired.is_empty(), "Expand selects no tool");
    assert_eq!(fixture.tree().expanded_of(button.node), Some(true), "the button reports the flyout open");
    fixture.access(AccessActionKind::Collapse, &button).idle(2);
    assert!(fixture.by_role(Role::MENU).is_empty(), "Collapse on the button closes the flyout");
    assert_eq!(fixture.tree().expanded_of(button.node), Some(false), "the button reports the flyout closed again");

    let owner = owner.get().expect("the flyout button shows");
    let mark = fixture.part_rect(owner, PartKey::new("mark")).expect("the button has a corner mark");
    assert!(button.rect.contains_rect(mark), "the mark {mark:?} lies on the button {:?}", button.rect);
    fixture.frame(vec![moved(mark.center())]);
    fixture.frame(vec![press(mark.center())]).idle(2);
    assert!(!fixture.by_role(Role::MENU).is_empty(), "a press on the mark opens the flyout without a hold");
    assert_eq!(named(&fixture).len(), 1, "the open flyout leaves one node named after the tool");
}

/// A tool group's corner triangle is drawn with sides of at least 4 points in every density, and the corner a press
/// opens the flyout from holds the whole triangle. It leaves the glyph to the button, except in a dense rail, whose
/// buttons have no room for the triangle beside the glyph.
#[trial]
fn a_tool_groups_corner_triangle_is_large_enough_to_see_and_press() {
    let (compact, comfortable) = (craft_theme::Size::Compact, craft_theme::Size::Comfortable);
    let (regular, dense) = (RailDensity::Regular, RailDensity::Dense);
    for density in [(compact, regular), (compact, dense), (comfortable, regular), (comfortable, dense)] {
        let (size, rail) = density;
        let owner = Rc::new(Cell::new(None));
        let seen = owner.clone();
        let all = tools(&[UNDO, REDO]);
        let mut fixture = Fixture::new(move |ui| {
            let set = |env: &mut Overrides| {
                env.values.set(rail);
            };
            let out = with_env(ui, set, |ui| FlyoutButton::new(&all, &UNDO).show(ui));
            seen.set(Some(out.response.id));
        });
        fixture.density(size).settle();
        let button = fixture.by_label("Undo").expect("the rail button").rect;
        let shapes = fixture.frame_shapes();
        // Antialiasing moves the opaque vertices inward and the transparent fringe outward by the same amount, so the
        // triangle's own outline lies halfway between the two.
        let triangles: Vec<Rect> = shapes
            .iter()
            .filter_map(|shape| match shape {
                egui::Shape::Mesh(mesh) if mesh.texture_id == egui::TextureId::default() => {
                    let opaque =
                        Rect::from_points(&mesh.vertices.iter().filter(|vertex| vertex.color.a() > 0).map(|vertex| vertex.pos).collect::<Vec<_>>());
                    let fringe = mesh.calc_bounds();
                    Some(Rect::from_min_max(opaque.min.lerp(fringe.min, 0.5), opaque.max.lerp(fringe.max, 0.5)))
                }
                _ => None,
            })
            .filter(|bounds| button.contains_rect(*bounds) && bounds.width() < button.width() / 2.0 && bounds.min.x > button.center().x)
            .collect();
        let [triangle] = triangles[..] else { panic!("{density:?}: one corner triangle, not {triangles:?}") };
        assert!(triangle.width() >= 3.9 && triangle.height() >= 3.9, "{density:?}: the triangle {triangle:?} is too small to see");
        let mark = fixture.part_rect(owner.get().expect("the flyout button shows"), PartKey::new("mark")).expect("the corner mark");
        assert!(mark.expand(0.5).contains_rect(triangle), "{density:?}: the press area {mark:?} does not hold the triangle {triangle:?}");
        assert!(!mark.contains(button.center()), "{density:?}: the press area {mark:?} covers the middle of the button {button:?}");
        let glyph = glyph_bounds(&shapes, button);
        assert!(rail == dense || !mark.intersects(glyph.shrink(0.5)), "{density:?}: the press area {mark:?} overlaps the glyph {glyph:?}");
        assert!(fixture.by_role(Role::MENU).is_empty(), "{density:?}: the flyout starts closed");
        fixture.frame(vec![moved(triangle.center())]).frame(vec![press(triangle.center())]).idle(2);
        assert!(!fixture.by_role(Role::MENU).is_empty(), "{density:?}: a press on the triangle opens the flyout");
    }
}

/// The bounds of the textured glyph mesh drawn on `button`.
fn glyph_bounds(shapes: &[egui::Shape], button: Rect) -> Rect {
    let glyphs: Vec<Rect> = shapes
        .iter()
        .filter_map(|shape| match shape {
            egui::Shape::Mesh(mesh) if mesh.texture_id != egui::TextureId::default() => Some(mesh.calc_bounds()),
            _ => None,
        })
        .filter(|bounds| button.contains_rect(*bounds))
        .collect();
    let [glyph] = glyphs[..] else { panic!("one glyph on the button, not {glyphs:?}") };
    glyph
}

/// The color of the opaque vertices of the corner triangle and of the glyph drawn on `button`.
fn corner_and_glyph_colors(shapes: &[egui::Shape], button: Rect) -> (egui::Color32, egui::Color32) {
    let mut corner = None;
    let mut glyph = None;
    for shape in shapes {
        let egui::Shape::Mesh(mesh) = shape else { continue };
        let bounds = mesh.calc_bounds();
        if !button.contains_rect(bounds) {
            continue;
        }
        let Some(vertex) = mesh.vertices.iter().find(|vertex| vertex.color.a() > 0) else { continue };
        if mesh.texture_id != egui::TextureId::default() {
            glyph = Some(vertex.color);
        } else if bounds.width() < button.width() / 2.0 && bounds.min.x > button.center().x {
            corner = Some(vertex.color);
        }
    }
    (corner.expect("a corner triangle"), glyph.expect("a glyph"))
}

/// A tool group's corner triangle is drawn in the glyph's resting ink, selected or not, and keeps that ink while the
/// face is drawn unavailable.
#[trial]
fn a_tool_groups_corner_triangle_is_drawn_in_the_glyphs_ink() {
    for selected in [false, true] {
        let colors = |enabled: bool| {
            let all = tools(&[UNDO, REDO, CUT]);
            let mut fixture = Fixture::new(move |ui| {
                FlyoutButton::new(&all, &UNDO).selected(selected).enabled(enabled).show(ui);
            });
            fixture.settle();
            let button = fixture.by_role(Role::BUTTON).first().map(|node| node.rect).expect("the rail button");
            corner_and_glyph_colors(&fixture.frame_shapes(), button)
        };
        let (corner, glyph) = colors(true);
        assert_eq!(corner, glyph, "selected {selected}: the triangle is drawn in {corner:?}, the glyph in {glyph:?}");
        let (dimmed, _) = colors(false);
        assert_eq!(dimmed, glyph, "selected {selected}: the unavailable triangle is drawn in {dimmed:?}, not the glyph's ink {glyph:?}");
    }
}

/// A rail button tells assistive technology which tool is the current one: the current tool's button is pressed and
/// every other tool's button is not, as it paints.
#[trial]
fn the_current_tools_button_reports_pressed_and_the_others_not() {
    let (undo, cut) = (tools(&[UNDO]), tools(&[CUT]));
    let mut fixture = Fixture::new(move |ui| {
        FlyoutButton::new(&undo, &UNDO).id_salt("undo").selected(true).show(ui);
        FlyoutButton::new(&cut, &CUT).id_salt("cut").selected(false).show(ui);
    });
    fixture.settle();
    let pressed = |label: &str| {
        let button = fixture.by_label(label).unwrap_or_else(|| panic!("the {label} button shows"));
        fixture.tree().toggled_of(button.node)
    };
    assert_eq!(pressed("Undo"), Some(Mixed::Same(true)), "the current tool's button is pressed");
    assert_eq!(pressed("Cut"), Some(Mixed::Same(false)), "another tool's button reports that it is not");
}

/// A rail button with keyboard focus is ringed as a button is: a focus stroke of two points around its own rect.
#[trial]
fn a_focused_rail_button_shows_the_focus_ring_around_it() {
    let all = tools(&[UNDO, REDO]);
    let mut fixture = Fixture::new(move |ui| {
        FlyoutButton::new(&all, &UNDO).show(ui);
    });
    fixture.settle();
    let ring = |fixture: &mut Fixture| {
        fixture.frame_shapes().iter().find_map(|shape| match shape {
            egui::Shape::Rect(rect) if rect.stroke.width >= 2.0 => Some(rect.rect),
            _ => None,
        })
    };
    assert!(ring(&mut fixture).is_none(), "an unfocused rail button has no ring");
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.settle();
    assert!(fixture.focused().is_some(), "Tab focused the rail button");
    let target = fixture.by_role(Role::BUTTON).into_iter().next().expect("the rail button shows");
    let ring = ring(&mut fixture).expect("the focused rail button paints a focus ring");
    assert!(ring.expand(1.0).contains_rect(target.rect), "the ring {ring:?} goes around the button {:?}", target.rect);
}

/// With a click command a click, Enter or Space fires it and selects nothing; a hold, a drag away and a right click
/// list the tools, and the release that ends a hold fires nothing.
#[trial]
fn a_click_command_cycles_and_a_hold_lists_the_tools_without_firing_it() {
    let mut clicked = build(false, Some(EditCommands::Paste));
    let target = button(&clicked);
    clicked.fixture.click(&target);
    clicked.fixture.idle(3);
    assert_eq!(fired(&clicked), 1, "a click fires the click command");
    // A pointer click need not leave focus on the button; the keys act on the focused one.
    if clicked.fixture.focused_stop().is_none() {
        clicked.fixture.key(Key::Tab, Modifiers::NONE);
    }
    assert!(clicked.fixture.focused_stop().is_some(), "the button has focus for the keys");
    clicked.fixture.key(Key::Enter, Modifiers::NONE);
    assert_eq!(fired(&clicked), 1, "Enter fires it");
    clicked.fixture.key(Key::Space, Modifiers::NONE);
    assert_eq!(fired(&clicked), 1, "Space fires it");
    assert!(clicked.selected.borrow().is_empty(), "the click command selects no tool");
    assert!(clicked.fixture.by_role(Role::MENU).is_empty(), "a click opens no list");

    let mut held = build(false, Some(EditCommands::Paste));
    let target = button(&held);
    held.fixture.press(&target);
    held.fixture.advance(HELD);
    held.fixture.idle(3);
    assert!(!held.fixture.by_role(Role::MENU).is_empty(), "a hold lists the tools");
    held.fixture.release(&target);
    held.fixture.idle(3);
    assert_eq!(fired(&held), 0, "the release ending a hold fires nothing");
    assert!(held.selected.borrow().is_empty(), "the release ending a hold selects nothing");

    let mut dragged = build(false, Some(EditCommands::Paste));
    let target = button(&dragged);
    let away = egui::Vec2::new(target.rect.width() * 1.5, 0.0);
    dragged.fixture.drag_hold_at(target.center(), away);
    dragged.fixture.idle(2);
    assert!(!dragged.fixture.by_role(Role::MENU).is_empty(), "a drag away lists the tools");
    // Released on the button itself, not over a flyout row: a row release picks that row's tool by design, which
    // the drag trial above covers.
    dragged.fixture.release_at(target.center()).idle(2);
    assert_eq!(fired(&dragged), 0, "the release of a drag fires nothing");

    let mut context = build(false, Some(EditCommands::Paste));
    let at = button(&context).center();
    context.fixture.frame(vec![moved(at)]);
    context.fixture.frame(vec![secondary(at, true)]);
    context.fixture.frame(vec![secondary(at, false)]);
    context.fixture.idle(3);
    assert!(!context.fixture.by_role(Role::MENU).is_empty(), "a right click lists the tools");
    assert_eq!(fired(&context), 0, "a right click fires nothing");
}

/// Alt-click steps the slot to the next enabled tool and wraps; a modified click is never a double click, and a plain
/// click after one starts a new run.
#[trial]
fn alt_click_steps_a_slot_and_a_modified_click_is_never_a_double_click() {
    let mut rig = rig(true);
    let target = button(&rig);
    rig.fixture.hold(Modifiers::ALT);
    for _ in 0..3 {
        rig.fixture.click(&target);
        rig.fixture.idle(2);
    }
    assert_eq!(*rig.selected.borrow(), [REDO, CUT, UNDO], "each Alt-click picks the next tool, wrapping");
    assert!(rig.fixture.by_role(Role::MENU).is_empty(), "an Alt-click opens no flyout");
    assert_eq!(rig.doubles.get(), 0, "quick Alt-clicks are no double click");

    rig.fixture.hold(Modifiers::NONE);
    rig.fixture.click(&target);
    assert_eq!(rig.doubles.get(), 0, "a plain click after an Alt-click starts a new run");
    rig.fixture.click(&target);
    assert_eq!(rig.doubles.get(), 1, "two plain clicks are a double click");
}

/// The primary button going down or up at `pos` with `modifiers` in the event itself.
fn primary_with(pos: Pos2, pressed: bool, modifiers: Modifiers) -> egui::Event {
    egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers }
}

/// A quick Alt-click whose Alt is up again before the frame ends still steps the slot: the click reads the modifiers
/// of its release, not the ones held when the frame runs.
#[trial]
fn an_alt_click_whose_alt_goes_up_in_the_same_frame_steps_the_slot() {
    let mut rig = rig(true);
    let at = button(&rig).center();
    // Nothing is held when the frame runs; the press and the release carry Alt.
    rig.fixture.hold(Modifiers::NONE);
    rig.fixture.frame(vec![moved(at), primary_with(at, true, Modifiers::ALT), primary_with(at, false, Modifiers::ALT)]);
    rig.fixture.idle(2);
    assert_eq!(*rig.selected.borrow(), [REDO], "the Alt-click picks the next tool, not the shown one");
    assert!(rig.fixture.by_role(Role::MENU).is_empty(), "an Alt-click opens no flyout");
}

/// The name of the flyout's tear-off bar.
const TEAR_OFF: &str = "Tear Off Group";

/// A button over the three tools, with the tear-off bar when `tear_off` holds, and the pointers it reported torn off
/// and the tools it selected.
struct TearRig {
    fixture: Fixture,
    torn: Rc<RefCell<Vec<Pos2>>>,
    selected: Rc<RefCell<Vec<u8>>>,
}

fn tear_rig(tear_off: bool) -> TearRig {
    tear_rig_double(tear_off, false)
}

fn tear_rig_double(tear_off: bool, double_open: bool) -> TearRig {
    let (torn, selected) = (Rc::new(RefCell::new(Vec::new())), Rc::new(RefCell::new(Vec::new())));
    let (tears, picks) = (Rc::clone(&torn), Rc::clone(&selected));
    let mut fixture = Fixture::new(move |ui| {
        let all = tools(&[UNDO, REDO, CUT]);
        let mut button = FlyoutButton::new(&all, &UNDO);
        if double_open {
            button = button.double_click_opens(true).selected(true).hold_selects(false);
        }
        if tear_off {
            button = button.tear_off();
        }
        let out = button.show(ui);
        tears.borrow_mut().extend(out.torn_off);
        picks.borrow_mut().extend(out.select);
    });
    fixture.settle();
    TearRig { fixture, torn, selected }
}

/// The first button of `fixture`.
fn first_button(fixture: &Fixture) -> Target {
    fixture.by_role(Role::BUTTON).into_iter().next().expect("the flyout button shows")
}

/// Opens the flyout of the button at `at` by a right click, which leaves no press held.
fn open_by_context(fixture: &mut Fixture, at: Pos2) {
    fixture.frame(vec![moved(at)]);
    fixture.frame(vec![secondary(at, true)]);
    fixture.frame(vec![secondary(at, false)]);
    fixture.idle(3);
    assert!(!fixture.by_role(Role::MENU).is_empty(), "a right click opens the flyout");
}

fn bar(fixture: &Fixture) -> Target {
    fixture.by_label(TEAR_OFF).expect("the flyout shows its tear-off bar")
}

/// A press on the bar dragged past the slop, a click on it and the release over it of the hold that opened the flyout
/// each close the flyout and report the pointer once; a release over a row picks the row and tears nothing off; a
/// flyout without `tear_off` has no bar.
#[trial]
fn dragging_the_flyout_bar_clicking_it_or_releasing_a_hold_over_it_reports_the_tear_off_once() {
    let away = Vec2::new(0.0, 40.0);
    let mut dragged = tear_rig(true);
    let at = first_button(&dragged.fixture).center();
    open_by_context(&mut dragged.fixture, at);
    let from = bar(&dragged.fixture).center();
    dragged.fixture.drag_hold_at(from, away);
    dragged.fixture.release_at(from + away);
    let torn = dragged.torn.borrow().clone();
    assert_eq!(torn.len(), 1, "a drag on the bar tears the group off once: {torn:?}");
    assert!(torn[0] != from && torn[0].distance(from) <= away.length(), "where the drag passed the slop: {torn:?} from {from:?}");
    assert!(dragged.fixture.by_role(Role::MENU).is_empty(), "the drag closes the flyout");
    assert!(dragged.selected.borrow().is_empty(), "a tear-off selects no tool");

    let mut clicked = tear_rig(true);
    let at = first_button(&clicked.fixture).center();
    open_by_context(&mut clicked.fixture, at);
    let target = bar(&clicked.fixture);
    clicked.fixture.click(&target);
    clicked.fixture.idle(2);
    assert_eq!(*clicked.torn.borrow(), [target.center()], "a click on the bar tears the group off where it was clicked, once");
    assert!(clicked.fixture.by_role(Role::MENU).is_empty(), "the click closes the flyout");

    let mut held = tear_rig(true);
    let target = first_button(&held.fixture);
    held.fixture.press(&target);
    held.fixture.advance(HELD);
    held.fixture.idle(3);
    let over = bar(&held.fixture).center();
    held.fixture.frame(vec![moved(over)]);
    held.fixture.release_at(over).idle(2);
    assert_eq!(*held.torn.borrow(), [over], "the release of the hold over the bar tears the group off, once");
    assert!(held.selected.borrow().is_empty(), "the release over the bar picks no row");
    assert!(held.fixture.by_role(Role::MENU).is_empty(), "the release closes the flyout");

    let mut row = tear_rig(true);
    let target = first_button(&row.fixture);
    row.fixture.press(&target);
    row.fixture.advance(HELD);
    row.fixture.idle(3);
    let redo = row.fixture.by_label("Redo").expect("the flyout lists Redo").center();
    row.fixture.frame(vec![moved(redo)]);
    row.fixture.release_at(redo).idle(2);
    assert!(row.torn.borrow().is_empty(), "a release over a row tears nothing off");
    assert_eq!(*row.selected.borrow(), [REDO], "it picks the row");

    let mut plain = tear_rig(false);
    let at = first_button(&plain.fixture).center();
    open_by_context(&mut plain.fixture, at);
    assert!(plain.fixture.by_label(TEAR_OFF).is_none(), "a flyout without tear_off has no bar");
}

/// The flyout is wide enough for its tear-off bar: the bar is not clipped at the flyout's edge, and the three lines of
/// its grip paint whole inside the clip they paint under.
#[trial]
fn the_flyout_tear_off_bar_is_not_clipped_and_draws_its_grip() {
    let mut rig = tear_rig(true);
    let at = first_button(&rig.fixture).center();
    open_by_context(&mut rig.fixture, at);
    let bar = bar(&rig.fixture).rect;
    let grip: Vec<(Rect, Rect)> = rig
        .fixture
        .frame_clipped_shapes()
        .into_iter()
        .map(|(clip, shape)| (clip, shape.visual_bounding_rect()))
        .filter(|(_, bounds)| bounds.is_finite() && bounds.width() < bar.width() && bar.expand(1.0).contains_rect(*bounds))
        .collect();
    assert_eq!(grip.len(), 3, "the bar paints its three grip lines: {grip:?} in {bar:?}");
    for (clip, line) in &grip {
        assert!(clip.width() >= bar.width() - 0.5, "the bar's clip is as wide as the bar, not cut by the flyout's edge: {clip:?} for {bar:?}");
        assert!(clip.contains_rect(*line), "the grip line paints inside its clip: {line:?} under {clip:?}");
    }
}

/// An open flyout with its tear-off bar runs each idle frame once, and the bar runs down the whole height of the rows
/// beside it.
#[trial]
fn an_open_flyout_with_its_tear_off_bar_runs_each_idle_frame_once() {
    let mut rig = tear_rig(true);
    let at = first_button(&rig.fixture).center();
    open_by_context(&mut rig.fixture, at);
    let passes: Vec<usize> = (0..8).map(|_| rig.fixture.frame(Vec::new()).passes()).collect();
    assert_eq!(passes, [1; 8], "each idle frame of the open flyout runs one pass");
    let bar = bar(&rig.fixture).rect;
    let rows = rig.fixture.by_role(Role::MENU).into_iter().next().expect("the flyout shows its rows").rect;
    assert!((bar.top() - rows.top()).abs() <= 0.5 && (bar.bottom() - rows.bottom()).abs() <= 0.5, "the bar {bar:?} runs down the rows {rows:?}");
}

/// Where the pointer holds the window a group floats in, from its top left: on its title row.
const GRAB: Vec2 = Vec2::new(30.0, 8.0);
/// The size the window floats at.
const FLOAT: Vec2 = Vec2::new(140.0, 90.0);

/// What the host of a torn-off group keeps: the window's rect, the placement changes it reported, and the frames the
/// button reported a tear-off in.
#[derive(Default)]
struct Floated {
    rect: Cell<Option<Rect>>,
    changes: RefCell<Vec<PlacementChange>>,
    torn: RefCell<Vec<u64>>,
}

/// A button over the three tools with its tear-off bar, whose host floats a torn-off group in a window of the dock
/// model: in the pass that reports the tear-off the window continues the press at `GRAB`, a pass that runs twice.
fn floating_rig() -> (Fixture, Rc<Floated>) {
    let floated = Rc::new(Floated::default());
    let host = Rc::clone(&floated);
    let mut fixture = Fixture::new(move |ui| {
        let all = tools(&[UNDO, REDO, CUT]);
        let out = FlyoutButton::new(&all, &UNDO).tear_off().show(ui);
        if let Some(pointer) = out.torn_off {
            host.torn.borrow_mut().push(ui.ctx().cumulative_frame_nr());
            host.rect.set(Some(Rect::from_min_size(pointer - GRAB, FLOAT)));
            // The second pass of the frame has no input of its own: the press is the window's already.
            if ui.ctx().current_pass_index() == 0 {
                ui.ctx().request_discard("the tear-off pass runs twice");
            }
        }
        let Some(rect) = host.rect.get() else { return };
        let mut group = FloatingGroup::new("Edit", rect).window_of("Edit");
        if out.torn_off.is_some() {
            group = group.continue_move(GRAB);
        }
        let shown = group.show_group(ui, |_, _| {});
        if let Some(change) = shown.output.placed {
            host.rect.set(Some(change.rect));
            host.changes.borrow_mut().push(change);
        }
    });
    fixture.settle();
    (fixture, floated)
}

/// The window a group torn off by a drag of the bar floats in follows the press still held from its first pass,
/// keeping the pointer at the grab point, reports the move and runs the dock drag that docks it until the release
/// commits the move. The bar's press ends once: the release it hears when the window takes the press over is no click,
/// so nothing tears off again, also when the flyout opens again. A group torn off by a click, with no press held, floats
/// where it was put and does not move.
#[trial]
fn a_window_floated_from_a_torn_off_group_follows_the_held_press_and_docks_on_release() {
    let (mut fixture, floated) = floating_rig();
    let at = first_button(&fixture).center();
    open_by_context(&mut fixture, at);
    let from = bar(&fixture).center();
    fixture.frame(vec![moved(from)]);
    fixture.frame(vec![press(from)]);
    let path = [from + Vec2::new(0.0, 12.0), from + Vec2::new(40.0, 30.0), from + Vec2::new(90.0, 60.0)];
    for pointer in path {
        fixture.frame(vec![moved(pointer)]);
        let rect = floated.rect.get().expect("the torn-off group floats in a window");
        assert!((rect.min + GRAB).distance(pointer) < 1.0, "the window keeps the pointer at its grab point: {rect:?} at {pointer:?}");
    }
    assert!(drag::active::<GroupDrag<&'static str>>(fixture.ctx()).is_some(), "the move runs the window's dock drag");
    let moving = |change: &PlacementChange| change.kind == PlacementKind::Move && change.phase == GesturePhase::Update;
    assert!(floated.changes.borrow().iter().any(moving), "the window reports its move");
    fixture.release_at(path[2]).idle(2);
    let last = floated.changes.borrow().last().copied().expect("the window reported its move");
    assert!(last.kind == PlacementKind::Move && last.phase == GesturePhase::Commit, "the release commits the move: {last:?}");
    assert!(drag::active::<GroupDrag<&'static str>>(fixture.ctx()).is_none(), "the release ends the dock drag");
    // The flyout shown again runs the bar's arena, which reports any release it still owes the bar.
    open_by_context(&mut fixture, at);
    fixture.idle(2);
    let mut torn = floated.torn.borrow().clone();
    torn.dedup();
    assert_eq!(torn.len(), 1, "the drag tears the group off in one frame, and the end of the bar's press tears nothing more off: {torn:?}");

    let (mut fixture, floated) = floating_rig();
    let at = first_button(&fixture).center();
    open_by_context(&mut fixture, at);
    let target = bar(&fixture);
    fixture.click(&target);
    let put = floated.rect.get().expect("a click on the bar floats the group too");
    fixture.frame(vec![moved(target.center() + Vec2::new(60.0, 40.0))]).idle(2);
    assert!(floated.changes.borrow().is_empty(), "with no press held the window reports no move");
    assert_eq!(floated.rect.get(), Some(put), "with no press held the window stays where it was put");
}

/// Guards a greyed current tool showing as chosen: the slot of the current tool is pressed while the tool's command is
/// enabled and not while it is disabled.
#[trial]
fn a_rail_does_not_mark_a_disabled_current_tool() {
    use craft_ui::contract::Tracked;
    use craft_ui::rails::{LastUsed, ToolRail, ToolSlot};
    use craft_ui::runtime::commands::CommandState;
    let slots = Tracked::new(vec![ToolSlot::new(0, tools(&[CUT]))]);
    let last = Tracked::new(LastUsed::default());
    let mut fixture = Fixture::new(move |ui| {
        let _ = ToolRail::new("Tools", &slots, &CUT, &last).show_rail(ui, |_, _| {});
    });
    fixture.room(Vec2::new(300.0, 600.0)).settle();
    let pressed = |fixture: &Fixture| {
        let slot = fixture.by_role(Role::BUTTON).into_iter().next().expect("the slot's button");
        fixture.tree().toggled_of(slot.node) == Some(Mixed::Same(true))
    };
    fixture.command_state(EditCommands::Cut, CommandState::new().enabled(true)).settle();
    assert!(pressed(&fixture), "the usable current tool's slot is pressed");
    fixture.command_state(EditCommands::Cut, CommandState::new().enabled(false)).settle();
    assert!(!pressed(&fixture), "a disabled current tool's slot is not");
}

/// Opening a flyout on the second press must not turn that click into a hold activation.
#[trial]
fn double_click_open_keeps_click_command_and_no_hold_selection_semantics() {
    for command in [None, Some(EditCommands::Paste)] {
        let mut rig = build_double(false, command, true);
        let target = button(&rig);
        rig.fixture.click(&target).idle(2);
        assert_eq!(fired(&rig), 1);
        let expected_selected = if command.is_some() { Vec::new() } else { vec![UNDO] };
        assert_eq!(*rig.selected.borrow(), expected_selected);
        rig.fixture.press(&target).idle(2);
        assert!(!rig.fixture.by_role(Role::MENU).is_empty(), "the second press opens the popup");
        assert_eq!(fired(&rig), 0, "opening on Down never runs the click early");
        let before = rig.activations.get();
        rig.fixture.release(&target).idle(3);
        assert_eq!(fired(&rig), 1, "the second click activates once on release");
        assert!(rig.activations.get() > before, "the output reports the second click as an activation");
        let expected_selected = if command.is_some() { Vec::new() } else { vec![UNDO, UNDO] };
        assert_eq!(*rig.selected.borrow(), expected_selected);
    }
}

/// The press machine may owe Release after a Down/Up in one frame; delivery delay is not a dwell.
#[trial]
fn a_deferred_second_click_release_activates_once_without_becoming_a_hold() {
    for command in [None, Some(EditCommands::Paste)] {
        let mut rig = build_double(false, command, true);
        let target = button(&rig);
        rig.fixture.click(&target).idle(2);
        assert_eq!(fired(&rig), 1);
        let at = target.center();
        rig.fixture.frame(vec![press(at), craft_ui::testing::pointer::release(at)]);
        // Hold back the next component pass beyond the hold deadline with the physical button up.
        rig.fixture.advance(HELD).idle(3);
        assert_eq!(fired(&rig), 1, "the owed click activates once despite delivery delay");
        assert_eq!(rig.selected.borrow().len(), if command.is_some() { 0 } else { 2 });
        rig.fixture.idle(3);
        assert_eq!(fired(&rig), 0, "no repeated activation after the owed release");
    }
}

/// An owed release seen while a newer press holds the button belongs to the ended press, not to that newer one.
#[trial]
fn a_deferred_second_click_release_is_not_a_hold_when_a_newer_press_is_down() {
    for command in [None, Some(EditCommands::Paste)] {
        let mut rig = build_double(false, command, true);
        let target = button(&rig);
        rig.fixture.click(&target).idle(2);
        assert_eq!(fired(&rig), 1);
        let at = target.center();
        rig.fixture.frame(vec![press(at), craft_ui::testing::pointer::release(at)]);
        rig.fixture.advance(HELD).frame(vec![press(at)]);
        assert_eq!(fired(&rig), 1, "the owed click activates once although a newer press is down");
        assert_eq!(rig.selected.borrow().len(), if command.is_some() { 0 } else { 2 });
    }
}

/// A genuine hold, including the second press of a pair, still suppresses the click command.
#[trial]
fn real_holds_after_single_or_double_press_keep_their_release_suppression() {
    for command in [None, Some(EditCommands::Paste)] {
        for second in [false, true] {
            let mut rig = build_double(false, command, true);
            let target = button(&rig);
            if second {
                rig.fixture.click(&target).idle(2);
                assert_eq!(fired(&rig), 1);
            }
            let selected = rig.selected.borrow().clone();
            rig.fixture.press(&target).advance(HELD).idle(3);
            assert!(!rig.fixture.by_role(Role::MENU).is_empty());
            let before = rig.activations.get();
            rig.fixture.release(&target).idle(3);
            assert_eq!(fired(&rig), 0, "a genuine held release never activates the face");
            assert_eq!(rig.activations.get(), before, "the output reports no activation for a held release");
            assert_eq!(*rig.selected.borrow(), selected);
        }
    }
}

#[trial]
fn double_open_keeps_drag_context_row_and_tear_off_release_routing() {
    // A second press dragged away and back cancels face activation even though it opened on Down.
    let mut dragged = build_double(false, Some(EditCommands::Paste), true);
    let target = button(&dragged);
    dragged.fixture.click(&target).idle(2);
    assert_eq!(fired(&dragged), 1);
    dragged.fixture.press(&target).idle(2);
    dragged.fixture.frame(vec![moved(target.center() + egui::vec2(0.0, target.rect.height() * 2.0))]);
    dragged.fixture.frame(vec![moved(target.center())]);
    dragged.fixture.release(&target).idle(3);
    assert_eq!(fired(&dragged), 0, "a drag is not a second click");
    assert!(dragged.selected.borrow().is_empty());

    let mut context = build_double(false, Some(EditCommands::Paste), true);
    let at = button(&context).center();
    context.fixture.frame(vec![moved(at)]).frame(vec![secondary(at, true)]).frame(vec![secondary(at, false)]).idle(3);
    assert!(!context.fixture.by_role(Role::MENU).is_empty());
    assert_eq!(fired(&context), 0, "context opening is never a face click");

    let mut row = build_double(false, Some(EditCommands::Paste), true);
    let target = button(&row);
    row.fixture.click(&target).idle(2);
    assert_eq!(fired(&row), 1);
    row.fixture.press(&target).idle(2);
    let redo = row.fixture.by_label("Redo").unwrap().center();
    row.fixture.frame(vec![moved(redo)]).release_at(redo).idle(3);
    assert_eq!(*row.selected.borrow(), [REDO], "release over a row still selects that row alone");
    assert_eq!(fired(&row), 1);

    let mut torn = tear_rig_double(true, true);
    let target = first_button(&torn.fixture);
    torn.fixture.click(&target).idle(2);
    let selected = torn.selected.borrow().clone();
    torn.fixture.press(&target).idle(2);
    let at = bar(&torn.fixture).center();
    torn.fixture.frame(vec![moved(at)]).release_at(at).idle(3);
    assert_eq!(*torn.torn.borrow(), [at], "the same opening press can still tear off over its bar");
    assert_eq!(*torn.selected.borrow(), selected);
}

/// A change of a scope's settings.
type Change = fn(&mut Overrides);

/// Rail buttons twice as large.
static LARGE_BUTTONS: TokenAdjust = TokenAdjust::new("test.large-buttons", |tokens, _| tokens.size.rail.button *= 2.0);

/// A rail with a scope of its own counts its columns at the tokens the scopes around it changed.
#[trial]
fn a_rail_with_its_own_scope_counts_columns_at_the_tokens_around_it() {
    let columns = |adjusted: bool| {
        let slots = Tracked::new((0..6).map(|id| ToolSlot::new(id, tools(&[UNDO, REDO]))).collect::<Vec<_>>());
        let last = Tracked::new(LastUsed::default());
        let seen = Rc::new(Cell::new(0));
        let out = seen.clone();
        let mut fixture = Fixture::new(move |ui| {
            let rail = |ui: &mut Ui| {
                ToolRail::new("Tools", &slots, &UNDO, &last).theme(ThemeScope::new()).show_rail(ui, |_, footer| out.set(footer.columns));
            };
            if adjusted {
                with_env(ui, |scope| _ = scope.adjust_tokens(&LARGE_BUTTONS), rail);
            } else {
                rail(ui);
            }
        });
        fixture.room(egui::vec2(200.0, 600.0)).settle();
        seen.get()
    };
    let (plain, large) = (columns(false), columns(true));
    assert!(large >= 1 && large < plain, "{large} columns of large buttons against {plain}");
}

/// Code that asks for the dock sizes of a scope and code that asks for the root's each get their own: neither answer is
/// kept for the other, whichever is asked first.
#[trial]
fn dock_sizes_asked_for_in_a_scope_leave_the_roots_alone() {
    let heights = [false, true].map(|scope_first| {
        let seen = Rc::new(Cell::new([0.0_f32; 2]));
        let out = seen.clone();
        let mut fixture = Fixture::new(move |ui| {
            let scope = ThemeScope::new().density(Size::Compact);
            let inside = || StyleCx::with_root_scoped(ui.ctx(), &scope, DockSizes::style).title_row;
            let root = || DockSizes::of(ui.ctx()).title_row;
            out.set(if scope_first {
                let first = inside();
                [first, root()]
            } else {
                let first = root();
                [inside(), first]
            });
        });
        fixture.density(Size::Comfortable).settle();
        seen.get()
    });
    assert_eq!(heights[0], heights[1], "whichever is asked first");
    assert!(heights[0][0] < heights[0][1], "{heights:?}");
}

static LARGE_MARK: Adjust<IconButtonStyle> = Adjust::new("test.large-mark", |style, _| style.mark = 9.0);
static FAR_MARK: Adjust<IconButtonStyle> = Adjust::new("test.far-mark", |style, _| style.mark_inset = 4.0);
static SMALL_GLYPH: Adjust<IconButtonStyle> = Adjust::new("test.small-glyph", |style, _| style.glyph.side = 8.0);

/// The corner square that opens a flyout has the size of the mark the face paints: a larger or farther mark makes it larger, and
/// so does a smaller glyph, which leaves it more room.
#[trial]
fn the_corner_square_follows_the_mark_and_the_glyph_of_the_face() {
    let side = |change: Change| {
        let owner = Rc::new(Cell::new(None));
        let seen = Rc::clone(&owner);
        let mut fixture = Fixture::new(move |ui| {
            let all = tools(&[UNDO, REDO]);
            let out = with_env(ui, change, |ui| FlyoutButton::new(&all, &UNDO).show(ui));
            seen.set(Some(out.response.id));
        });
        fixture.density(Size::Compact).settle();
        fixture.part_rect(owner.get().expect("the flyout button shows"), PartKey::new("mark")).expect("the corner mark").width()
    };
    let shared = side(|_| {});
    let rows: [(&str, Change); 3] = [
        ("a larger mark", |scope| _ = scope.adjust(&LARGE_MARK)),
        ("a mark farther in", |scope| _ = scope.adjust(&FAR_MARK)),
        ("a smaller glyph", |scope| _ = scope.adjust(&SMALL_GLYPH)),
    ];
    for (name, change) in rows {
        let side = side(change);
        assert!(side > shared + 0.5, "{name}: the square is {side} wide, {shared} without the change");
    }
}
