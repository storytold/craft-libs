//! The Info panel's optional ruler-unit menu through its actual position block.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use craft_behavior::Mixed;
use craft_color_ui::ui::{InfoPanel, InfoReadings};
use craft_ui::contract::Role;
use craft_ui::runtime::env::UnitKind;
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers, vec2};

const MENU: &str = "Ruler Units";
const UNITS: [UnitKind; 7] =
    [UnitKind::Pixels, UnitKind::Inches, UnitKind::Centimetres, UnitKind::Millimetres, UnitKind::Points, UnitKind::Picas, UnitKind::Percent];

#[trial]
fn the_info_units_menu_opens_from_position_and_reports_one_choice() {
    let current = Rc::new(Cell::new(UnitKind::Inches));
    let picked = Rc::new(RefCell::new(Vec::new()));
    let (unit, seen) = (Rc::clone(&current), Rc::clone(&picked));
    let mut fixture = Fixture::new(move |ui| {
        let readings = InfoReadings::new().document(Some([640, 480]));
        if let (_, Some(choice)) = InfoPanel::new("Info", &readings).show_with_ruler_units(ui, &UNITS, unit.get()) {
            unit.set(choice);
            seen.borrow_mut().push(choice);
        }
    });
    fixture.room(vec2(320.0, 600.0)).settle();
    let opener = fixture.by_label(MENU).expect("the coordinate block's menu button");
    let x = fixture.by_label("X").expect("the position label");
    let width = fixture.by_label("W").expect("the extent label");
    assert!(opener.rect.right() <= x.rect.left(), "the opener is before the position readouts");
    assert!(x.rect.right() < width.rect.left(), "the extent remains in the other half of the block");
    assert_eq!(fixture.tree().role_of(opener.node), Some(Role::COMBO_BOX));
    assert_eq!(fixture.tree().value_of(opener.node), Some("Inches"));
    assert_eq!(fixture.by_role(Role::COMBO_BOX).len(), 1, "the extent has no menu button");

    fixture.click(&opener).settle();
    let rows = fixture.by_role(Role::MENU_ITEM_RADIO);
    let tree = fixture.tree();
    let names: Vec<_> = rows.iter().map(|row| tree.name_of(row.node).unwrap()).collect();
    assert_eq!(names, ["Pixels", "Inches", "Centimetres", "Millimetres", "Points", "Picas", "Percent"]);
    let checked: Vec<_> = rows.iter().filter_map(|row| (tree.toggled_of(row.node) == Some(Mixed::Same(true))).then_some(row.node)).collect();
    assert_eq!(checked, [rows[1].node]);
    assert_eq!(tree.expanded_of(opener.node), Some(true));
    assert!(picked.borrow().is_empty(), "opening changes no unit");

    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert!(fixture.by_role(Role::MENU_ITEM_RADIO).is_empty());
    assert_eq!(fixture.tree().focused_key(), opener.node, "Escape returns focus to the opener");
    assert!(picked.borrow().is_empty(), "Escape changes no unit");

    fixture.click(&opener).settle();
    let points = fixture.by_label("Points").expect("the menu reopened");
    fixture.click(&points).settle();
    assert_eq!(picked.borrow().as_slice(), [UnitKind::Points]);
    assert_eq!(current.get(), UnitKind::Points);
    assert_eq!(fixture.tree().value_of(opener.node), Some("Points"));
    assert!(fixture.by_role(Role::MENU_ITEM_RADIO).is_empty(), "the menu closes after a choice");
}

#[trial]
fn the_info_units_menu_is_opt_in_and_needs_a_document() {
    for (document, opt_in, units) in [(Some([640, 480]), false, &UNITS[..]), (None, true, &UNITS[..]), (Some([640, 480]), true, &[])] {
        let mut fixture = Fixture::new(move |ui| {
            let readings = InfoReadings::new().document(document);
            let panel = InfoPanel::new("Info", &readings);
            if opt_in {
                let (_, picked) = panel.show_with_ruler_units(ui, units, UnitKind::Pixels);
                assert!(picked.is_none());
            } else {
                let _ = panel.show(ui);
            }
        });
        fixture.settle();
        assert!(fixture.by_label(MENU).is_none());
        assert_eq!(fixture.by_label("X").is_some(), document.is_some());
        assert_eq!(fixture.by_label("No document").is_some(), document.is_none());
    }
}

/// The coordinate opener follows the dropdown preference and leaves the extent decorative.
#[trial]
fn the_info_units_triangle_points_down_beside_the_position() {
    use craft_ui::controls::disclosure::DropdownArrow;

    for (arrow, filled) in [(DropdownArrow::Chevron, false), (DropdownArrow::Triangle, true)] {
        let mut fixture = Fixture::new(|ui| {
            let readings = InfoReadings::new().document(Some([640, 480]));
            let _ = InfoPanel::new("Info", &readings).show_with_ruler_units(ui, &UNITS, UnitKind::Inches);
        });
        fixture.ctx().tessellation_options_mut(|options| options.feathering = false);
        fixture.root_value(arrow).settle();
        let opener = fixture.by_label(MENU).expect("the coordinate block's menu button");
        let x = fixture.by_label("X").expect("the position label");
        let y = fixture.by_label("Y").expect("the other position label");
        let w = fixture.by_label("W").expect("the width label");
        let h = fixture.by_label("H").expect("the height label");
        assert!(opener.rect.right() <= x.rect.left() && y.rect.right() < h.rect.left());
        assert!(x.rect.right() < w.rect.left());
        assert_eq!(fixture.by_role(Role::COMBO_BOX).len(), 1);
        assert_eq!(fixture.tree().role_of(opener.node), Some(Role::COMBO_BOX));
        if filled {
            let arrow_side = |point: egui::Pos2| opener.rect.contains(point) && point.x > opener.rect.center().x;
            let triangle = fixture.frame_shapes().iter().any(|shape| match shape {
                egui::Shape::Mesh(mesh) if mesh.texture_id == egui::TextureId::default()
                    && mesh.indices.len() == 3 && mesh.vertices.len() == 3 => {
                    let points: Vec<_> = mesh.vertices.iter().map(|vertex| vertex.pos).collect();
                    points.iter().copied().all(arrow_side)
                        && points.iter().any(|tip| points.iter().filter(|p| p.y < tip.y).count() == 2)
                }
                egui::Shape::Path(path) if path.closed && path.fill != egui::Color32::TRANSPARENT && path.points.len() == 3 => {
                    path.points.iter().copied().all(arrow_side)
                        && path.points.iter().any(|tip| path.points.iter().filter(|p| p.y < tip.y).count() == 2)
                }
                _ => false,
            });
            assert!(triangle, "a filled downward triangle lies beside the crosshair");
        }
    }
}