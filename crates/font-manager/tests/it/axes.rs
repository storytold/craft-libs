//! The axis sliders and the axes button: what the number fields keep across edit targets.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use craft_font_manager::axes::{AxesButton, AxisSliders, AxisValues, FontAxis, matching_instance, read_axes, read_named_instances};
use craft_ui::contract::{Bind, Role};
use craft_ui::testing::{Fixture, Target, trial};
use egui::{Key, Modifiers, vec2};

const WGHT: [u8; 4] = *b"wght";
const WDTH: [u8; 4] = *b"wdth";

/// The axes the tests show: Weight 100 to 900 and Width 75 to 100.
fn axes() -> [FontAxis; 2] {
    [FontAxis::new(WGHT, "Weight", 100.0, 400.0, 900.0), FontAxis::new(WDTH, "Width", 75.0, 100.0, 100.0)]
}

/// How the axes are shown.
#[derive(Clone, Copy, Debug)]
enum Shown {
    Sliders,
    Button,
}

/// The number field of the axis `name`.
fn field(fixture: &Fixture, name: &str) -> Target {
    let tree = fixture.tree();
    let key = tree.keys().into_iter().find(|key| tree.name_of(*key) == Some(name) && tree.role_of(*key) == Some(Role::SPIN_BUTTON));
    key.and_then(|key| fixture.target(key)).unwrap_or_else(|| panic!("no number field named {name}"))
}

/// A value typed into an axis's number field and not yet committed belongs to the edit target it was typed for: when
/// the target changes, the field drops it, though the new target has the same values, and Enter commits nothing. The
/// next value typed goes to the new target. The same holds for the sliders behind the axes button.
#[trial]
fn changing_the_edit_target_drops_an_unfinished_axis_value() {
    for shown in [Shown::Sliders, Shown::Button] {
        for (name, tag, typed, committed) in [("Weight", WGHT, "500+", 510.0), ("Width", WDTH, "80+", 90.0)] {
            let target = Rc::new(Cell::new(0_usize));
            let values: Rc<[RefCell<AxisValues>; 2]> = Rc::new([RefCell::new(Vec::new()), RefCell::new(Vec::new())]);
            let (shown_target, shown_values) = (target.clone(), values.clone());
            let mut fixture = Fixture::new(move |ui| {
                let current = shown_target.get();
                let axes = axes();
                let mut held = shown_values[current].borrow().clone();
                match shown {
                    Shown::Sliders => {
                        let _ = AxisSliders::new("Axes", &axes, Bind::bound(&mut held)).edit_target(current).show(ui);
                    }
                    Shown::Button => {
                        let _ = AxesButton::new("Variable Font", &axes, Bind::bound(&mut held)).edit_target(current).show(ui);
                    }
                }
                *shown_values[current].borrow_mut() = held;
            });
            fixture.room(vec2(400.0, 600.0)).settle();
            if matches!(shown, Shown::Button) {
                let button = fixture.by_label("Variable Font").unwrap_or_else(|| panic!("the axes button is shown"));
                fixture.click(&button).settle();
            }
            let at = field(&fixture, name);
            fixture.click(&at).settle();
            fixture.key(Key::A, Modifiers::COMMAND).type_text(typed).settle();
            assert!(fixture.texts().iter().any(|text| text.text == typed), "{shown:?} {name}: the typed value is shown");

            target.set(1);
            fixture.settle();
            assert!(!fixture.texts().iter().any(|text| text.text == typed), "{shown:?} {name}: the new target drops the typed value");
            fixture.key(Key::Enter, Modifiers::NONE).settle();
            assert_eq!((values[0].borrow().clone(), values[1].borrow().clone()), (vec![], vec![]), "{shown:?} {name}: Enter commits nothing");

            fixture.key(Key::A, Modifiers::COMMAND).type_text(&format!("{typed}10")).key(Key::Enter, Modifiers::NONE).settle();
            assert_eq!(
                (values[0].borrow().clone(), values[1].borrow().clone()),
                (vec![], vec![(tag, committed)]),
                "{shown:?} {name}: a value typed for the new target commits to it"
            );
        }
    }
}

const VARIABLE: &[u8] = include_bytes!("../../../font-subset/tests/data/orbitron/Orbitron[wght].ttf");

#[trial]
fn variable_face_styles_still_match_the_sliders() {
    let axes = read_axes(VARIABLE, 0);
    let instances = read_named_instances(VARIABLE, 0);
    let weight = axes.iter().find(|a| a.tag == *b"wght").unwrap();
    assert!(weight.min < weight.max && !weight.hidden);
    let bold = instances.iter().find(|i| i.name == "Bold").unwrap();
    assert_eq!(matching_instance(&instances, &[(weight.tag, 700.0)]), Some(bold));

    // The manager's public readers return an empty list rather than a parse error.
    assert!(read_axes(VARIABLE, 1).is_empty());
    assert!(read_named_instances(VARIABLE, 1).is_empty());
}
