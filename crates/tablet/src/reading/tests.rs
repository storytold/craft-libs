use super::*;
use crate::appkit::{RawEvent, State, device, event_type};

fn mapped(update: ReadingUpdate) -> Reading {
    let ReadingUpdate::Set(Some(reading)) = update else { panic!("pen reading") };
    reading
}
fn proximity(device_id: usize, entering: bool) -> RawEvent {
    RawEvent { kind: event_type::TABLET_PROXIMITY, device_id, entering, device: device::PEN, ..Default::default() }
}
fn point(device_id: usize, rotation: f32) -> RawEvent {
    RawEvent { kind: event_type::TABLET_POINT, device_id, pressure: 0.5, rotation, ..Default::default() }
}

#[test]
fn appkit_zero_without_evidence_is_unknown_and_each_visit_is_independent() {
    let mut state = State::default();
    assert_eq!(mapped(state.handle_reading(&proximity(1, true))).rotation_available, None);
    assert_eq!(mapped(state.handle_reading(&point(1, 0.0))).rotation_available, None);
    assert_eq!(mapped(state.handle_reading(&point(1, 90.0))).rotation_available, Some(true));
    assert_eq!(mapped(state.handle_reading(&point(1, 0.0))).rotation_available, Some(true));
    state.handle_reading(&proximity(2, true));
    assert_eq!(mapped(state.handle_reading(&point(2, 0.0))).rotation_available, None);
    assert_eq!(mapped(state.handle_reading(&point(1, 0.0))).rotation_available, Some(true));
    assert_eq!(state.handle_reading(&proximity(1, false)), ReadingUpdate::Set(None));
    state.handle_reading(&proximity(1, true));
    assert_eq!(mapped(state.handle_reading(&point(1, 0.0))).rotation_available, None);
    assert_eq!(mapped(state.handle_reading(&point(1, f32::NAN))).rotation_available, Some(false));
}

#[test]
fn appkit_envelope_preserves_the_legacy_numeric_mapping() {
    let mut legacy = State::default();
    let mut current = State::default();
    for event in [proximity(1, true), point(1, 90.0), point(1, 0.0), point(1, f32::NAN), proximity(1, false)] {
        let expected = legacy.handle(&event);
        let actual = current.handle_reading(&event);
        match (expected, actual) {
            (crate::pen::Update::Keep, ReadingUpdate::Keep) => {}
            (crate::pen::Update::Set(sample), ReadingUpdate::Set(reading)) => assert_eq!(sample, reading.map(|reading| reading.sample)),
            other => panic!("update kind changed: {other:?}"),
        }
    }
}
