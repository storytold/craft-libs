//! Synthetic reports for the HID controller layout. No captured device data is required.
use super::*;

fn axes(event: Option<Report>) -> [i16; 6] {
    let Some(Report::Axes(axes)) = event else { panic!("expected motion") };
    axes
}

#[test]
fn combined_motion_reaches_the_view_and_a_zero_packet_stops_it() {
    let now = Instant::now();
    let mut state = State::default();
    let mut input = super::super::Input::default();
    let packet = hid::decode(&[1, 60, 0, 100, 0, 156, 255, 20, 0, 216, 255, 90, 0]);
    input.spatial(now, axes(state.update(packet, now, 3)));
    let later = now + Duration::from_millis(16);
    let step = input.take(later);
    let [right, down, pull, twist] = step.motion;
    assert!(right > 0.0 && down < 0.0 && pull > 0.0 && twist > 0.0);
    assert!(step.tilt_roll[0] > 0.0 && step.tilt_roll[1] < 0.0);
    input.spatial(later, axes(state.update(hid::decode(&[1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]), later, 3)));
    assert!(!input.take(later + Duration::from_millis(16)).moving);
}

#[test]
fn split_reports_keep_the_other_half_until_it_goes_silent() {
    let now = Instant::now();
    let mut state = State::default();
    let pan = hid::decode(&[1, 110, 0, 0, 0, 0, 0]);
    let twist = hid::decode(&[2, 0, 0, 0, 0, 88, 0]);
    let _ = state.update(twist, now, 3);
    let motion = axes(state.update(pan, now + Duration::from_millis(8), 3));
    assert!(motion[0] > 0 && motion[5] > 0);
    let next = axes(state.update(pan, now + Duration::from_millis(300), 3));
    assert!(next[0] > 0 && next[5] == 0);
    assert!(state.update(hid::decode(&[1, 3, 7]), now + Duration::from_millis(302), 3).is_none());
}

#[test]
fn only_button_transitions_in_the_requested_mask_are_delivered() {
    let mut state = State::default();
    let now = Instant::now();
    let mut buttons = |b| state.update(hid::decode(&[3, b, 0, 0, 0, 0, 0, 0]), now, 3);
    assert_eq!(buttons(4), None);
    assert_eq!(buttons(6), Some(Report::Buttons(2)));
    assert_eq!(buttons(2), None);
    assert_eq!(buttons(0), Some(Report::Buttons(0)));
}

#[test]
fn calibration_ignores_deflection_and_can_complete_without_idle_packets() {
    let start = Instant::now();
    let mut state = State { neutral: Some(start), ..State::default() };
    let held = hid::decode(&[1, 140, 0, 0, 0, 0, 0]);
    let released = hid::decode(&[1, 0, 0, 0, 0, 0, 0]);
    let now = start + Duration::from_secs(1);
    assert!(state.update(held, now, 3).is_none());
    assert!(state.update(released, now, 3).is_none());
    let end = now + Duration::from_secs(1);
    assert_eq!(state.update(None, end, 3), Some(Report::Device { connected: true }));
    assert!(axes(state.update(held, end, 3))[0] > 0);
}
