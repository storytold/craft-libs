//! Info gamut markers supplied independently by the host; authored channel values, no profile or reference pixels.

use std::cell::Cell;
use std::rc::Rc;

use craft_color_ui::ui::{InfoColor, InfoPanel, InfoReadings, SamplerReadout};
use craft_ui::runtime::env::Label;
use craft_ui::testing::{Fixture, trial};

/// Each marked CMYK channel substitutes its suffix while RGB, another sample and every numeric value stay intact.
/// This also checks updates in both directions rather than leaving a stale warning on the next sample.
#[trial]
fn the_info_pointer_and_sampler_mark_their_own_cmyk_values_without_changing_the_numbers() {
    let warnings = Rc::new(Cell::new((false, false)));
    let shown = Rc::clone(&warnings);
    let pointer = InfoColor::from_parts([101, 102, 103], [13, 24, 35, 46]);
    let sampler = SamplerReadout::from_values(7, [3, 4], [201, 202, 203], [51, 62, 73, 84]);
    let mut fixture = Fixture::new(move |ui| {
        let (pointer_warning, sampler_warning) = shown.get();
        let other = SamplerReadout::from_values(3, [5, 6], [211, 212, 213], [12, 23, 34, 45]);
        let samplers = [(other, [Label::from("5"), Label::from("6")]), (sampler, [Label::from("3"), Label::from("4")])];
        let readings = InfoReadings::new().color(Some(pointer)).document(Some([8, 8])).samplers(&samplers);
        let panel = InfoPanel::new("Info", &readings);
        let panel = if pointer_warning || sampler_warning {
            panel.cmyk_gamut_warnings(pointer_warning, if sampler_warning { &[7] } else { &[] })
        } else {
            panel
        };
        panel.show(ui);
    });
    fixture.room(egui::vec2(600.0, 900.0));
    for state in [(false, false), (true, false), (false, true), (true, true), (false, false)] {
        warnings.set(state);
        fixture.settle();
        for (values, warning) in [([13, 24, 35, 46], state.0), ([51, 62, 73, 84], state.1), ([12, 23, 34, 45], false)] {
            for value in values {
                let (suffix, other) = if warning { ('!', '%') } else { ('%', '!') };
                let expected = format!("{value}{suffix}");
                assert!(fixture.texts().iter().any(|run| run.text == expected), "painted {expected}");
                assert!(!fixture.texts().iter().any(|run| run.text == format!("{value}{other}")), "the previous suffix is gone");
                let tree = fixture.tree();
                assert!(tree.keys().into_iter().any(|key| tree.value_of(key) == Some(expected.as_str())), "accessible value {expected}");
            }
        }
        for value in [101, 102, 103, 201, 202, 203, 211, 212, 213] {
            assert!(fixture.texts().iter().any(|run| run.text == value.to_string()), "RGB is unchanged");
        }
    }
}
