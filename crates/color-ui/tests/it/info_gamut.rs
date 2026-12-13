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
    let sampler = SamplerReadout::from_values(1, [3, 4], [201, 202, 203], [51, 62, 73, 84]);
    let mut fixture = Fixture::new(move |ui| {
        let (pointer_warning, sampler_warning) = shown.get();
        let sampler = [(sampler.with_cmyk_out_of_gamut(sampler_warning), [Label::from("3"), Label::from("4")])];
        let readings = InfoReadings::new().color(Some(pointer.with_cmyk_out_of_gamut(pointer_warning))).document(Some([8, 8])).samplers(&sampler);
        InfoPanel::new("Info", &readings).show(ui);
    });
    for state in [(false, false), (true, false), (false, true), (false, false)] {
        warnings.set(state);
        fixture.settle();
        for (values, warning) in [([13, 24, 35, 46], state.0), ([51, 62, 73, 84], state.1)] {
            for value in values {
                let (suffix, other) = if warning { ('!', '%') } else { ('%', '!') };
                let expected = format!("{value}{suffix}");
                assert!(fixture.texts().iter().any(|run| run.text == expected), "painted {expected}");
                assert!(!fixture.texts().iter().any(|run| run.text == format!("{value}{other}")), "the previous suffix is gone");
                let tree = fixture.tree();
                assert!(tree.keys().into_iter().any(|key| tree.value_of(key) == Some(expected.as_str())), "accessible value {expected}");
            }
        }
        for value in [101, 102, 103, 201, 202, 203] {
            assert!(fixture.texts().iter().any(|run| run.text == value.to_string()), "RGB is unchanged");
        }
    }
}
