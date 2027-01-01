use super::*;
use crate::{Reading, ReadingUpdate};

fn pen(id: u16, rotation: bool) -> Device {
    let mut axes = vec![(2, "Abs Pressure".into(), 0.0, 1.0)];
    if rotation {
        axes.push((3, "Abs Rotary Z".into(), -180.0, 180.0));
    }
    Device::new(id, "Pen", Some("STYLUS"), axes)
}
fn set(update: ReadingUpdate) -> Reading {
    let ReadingUpdate::Set(Some(reading)) = update else { panic!("pen reading") };
    reading
}

#[test]
fn zero_is_confirmed_only_after_a_rotation_reading() {
    let mut state = State::default();
    state.set_devices([pen(1, true), pen(2, false)]);
    assert_eq!(set(state.handle_reading(1, [(2, 0.5)])).rotation_available, Some(false));
    let zero = set(state.handle_reading(1, [(3, 0.0)]));
    assert_eq!((zero.sample.rotation, zero.rotation_available), (0.0, Some(true)));
    assert_eq!(set(state.handle_reading(1, [(2, 0.7)])).rotation_available, Some(true));
    assert_eq!(set(state.handle_reading(2, [(2, 0.7)])).rotation_available, Some(false));
    assert_eq!(set(state.handle_reading(1, [(3, f64::NAN)])).rotation_available, Some(false));
    assert_eq!(state.handle_reading(99, []), ReadingUpdate::Keep);
}

#[test]
fn changed_or_removed_devices_do_not_reuse_rotation_evidence() {
    let mut state = State::default();
    state.set_devices([pen(1, true)]);
    assert_eq!(set(state.handle_reading(1, [(3, 0.0)])).rotation_available, Some(true));
    state.set_devices([pen(1, true)]);
    assert_eq!(set(state.handle_reading(1, [])).rotation_available, Some(true));
    state.set_devices([pen(1, false)]);
    assert_eq!(set(state.handle_reading(1, [(2, 0.5)])).rotation_available, Some(false));
    state.set_devices([]);
    state.set_devices([pen(1, true)]);
    assert_eq!(set(state.handle_reading(1, [(2, 0.5)])).rotation_available, Some(false));
}

#[test]
fn reading_and_legacy_calls_keep_identical_numeric_samples() {
    let mut legacy = State::default();
    let mut current = State::default();
    legacy.set_devices([pen(1, true)]);
    current.set_devices([pen(1, true)]);
    for values in [vec![(2, 0.3)], vec![(3, 0.0)], vec![(2, 0.8), (3, 90.0)], vec![(3, f64::NAN)]] {
        let Update::Set(Some(expected)) = legacy.handle(1, values.clone()) else { panic!("legacy pen") };
        assert_eq!(set(current.handle_reading(1, values)).sample, expected);
    }
    // Existing exhaustive Sample struct literals remain valid and default to unknown provenance.
    let sample = Sample { pressure: 0.5, tilt: [0.0; 2], rotation: 0.0, eraser: false, wheel: None };
    assert_eq!(Reading::from(sample).rotation_available, None);
}

#[test]
fn companion_filter_retains_the_matching_reading_or_no_update() {
    let mut state = State::default();
    state.set_devices([pen(1, true)]);
    let reading = state.handle_reading(1, [(3, 0.0)]);
    let mut companions = crate::xi::PenCompanions::default();
    assert_eq!(companions.filter_reading(100, 0, true, reading), reading);
    assert_eq!(companions.filter_reading(100, 0, true, ReadingUpdate::Set(None)), ReadingUpdate::Keep);
    assert_eq!(companions.filter_reading(101, 0, true, ReadingUpdate::Set(None)), ReadingUpdate::Set(None));
}
