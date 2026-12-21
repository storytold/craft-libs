//! Step 8, sense: part states from the sensing core and the wheel takers.

use crate::runtime::env::WheelScope;
use crate::runtime::wheel;
use crate::style::{Flags, StateSet};
use craft_theme::{State, StateMix};
use egui::{Id, Rect, Ui};

/// Registers a wheel taker for next pass's split (8.6): `sensed`, the taker the wheel bits of the component's sense
/// make (`WheelTaker::for_sense`). A component that senses no wheel bit takes no wheel, value control or not: the wheel
/// over a focused check box or text field scrolls the region around it, as native controls do, and a multi-line text
/// part whose text overflows registers its own scroll taker (`text_adapter`), which passes the wheel on at its ends.
/// Every value control that takes the wheel is a `WheelTaker::value` taker, in any scope: a wheel gesture it owns ends
/// with a `WheelPhase::End` share. A value control with a text part that steps by the wheel (a number field) is a field
/// (`WheelTaker::field`), which takes the plain wheel while focused wherever the pointer is (in a `WheelScope::Bar`
/// scope, only inside the scope's area). A value control takes the
/// wheel only while focused or armed, on the axes it senses; inside a `WheelScope::Free` scope one that senses the
/// wheel takes it without focus, unless it senses `Sense::WHEEL_Y_FOCUSED`, which no scope frees (a range whose wheel
/// steps its focused thumb). Inside a `WheelScope::Gated` scope every taker waits for focus or arming. A zoom zone that
/// takes no axis itself waits only for a gated scope: its wheel goes to the view around it. In a
/// `WheelScope::Directional` scope, a value control that senses the wheel also takes horizontal intent, and takes
/// vertical intent only while armed. In a `WheelScope::Bar` scope a value control without a text part is free as in
/// `Free`, and a field waits for focus and then takes the wheel only with the pointer inside `area`, the scope's. In a
/// `WheelScope::Scroll` scope a value control takes no wheel at all. In `WheelScope::AltStep`, a field steps
/// only on Alt-scroll under the pointer while focused.
pub(crate) fn register_wheel(
    ui: &Ui,
    sensed: Option<craft_behavior::WheelTaker<Id>>,
    value_control: bool,
    text: bool,
    scope: WheelScope,
    area: Option<Rect>,
) {
    let Some(taker) = sensed else { return };
    if value_control && scope == WheelScope::Scroll {
        return;
    }
    let field = value_control && text;
    // Ordinary focused fields take even a distant wheel. Alt-step fields route by position.
    let alt_step = field && scope == WheelScope::AltStep;
    let free = !taker.gated && (scope == WheelScope::Free || (scope == WheelScope::Bar && !field));
    let directional = value_control && scope == WheelScope::Directional;
    let zone = taker.zooms_view && !(taker.horizontal || taker.vertical || taker.zoom);
    wheel::register(
        ui.ctx(),
        taker
            .value(value_control)
            .field(field && !alt_step)
            .alt_step(alt_step)
            .field_area(if field && scope == WheelScope::Bar { area } else { None })
            .gated(taker.gated || scope == WheelScope::Gated || (value_control && !free && !zone))
            .horizontal(taker.horizontal || directional)
            .directional(directional),
        Some(ui.clip_rect()),
    );
}

/// The part states: each part's press and hover from the sensing core, with its own flags.
pub(crate) fn part_state(result: &crate::primitives::PartResult, enabled: bool, focus_visible: Option<bool>) -> StateSet {
    let mut flags = result.flags;
    if let Some(visible) = focus_visible {
        flags |= Flags::FOCUSED;
        if visible {
            flags |= Flags::FOCUS_VISIBLE;
        }
    }
    // A part whose popup is open (`Flags::OPEN`) shows the press it counts as.
    let pressed = result.pressed() || flags.contains(Flags::OPEN);
    let state = if !enabled || result.inactive {
        State::Disabled
    } else if pressed {
        State::Pressed
    } else if result.hovered {
        State::Hover
    } else {
        State::Rest
    };
    let on = flags.intersects(Flags::ON);
    StateSet::new(state, flags, StateMix::new(f32::from(u8::from(result.hovered)), f32::from(u8::from(pressed)), f32::from(u8::from(on))))
}

#[cfg(all(feature = "testing", any(test, feature = "suite")))]
pub(crate) mod tests {
    use crate::contract::{FooterSlot, Show};
    use crate::runtime::{memory::unique, wheel};
    use crate::testing::{Frames, trial};
    use craft_behavior::WheelTaker;
    use egui::{Rect, Ui};

    #[trial]
    fn positional_wheel_clipping_tracks_only_registered_takers() {
        let taker = unique("wheel taker");
        let mut frames = Frames::new();
        for cut in [false, true, false] {
            frames.frame(vec![], &mut |ui: &mut Ui| {
                if cut {
                    ui.set_clip_rect(Rect::NOTHING);
                }
                let slot = FooterSlot::new().show(ui).id;
                wheel::register(ui.ctx(), WheelTaker::new(taker, ui.max_rect()).vertical(true), Some(ui.clip_rect()));
                assert!(!wheel::position_is_hidden(ui.ctx(), slot), "a component with no wheel registration has no clipping entry");
                assert_eq!(wheel::position_is_hidden(ui.ctx(), taker), cut);
            });
        }
    }
}
