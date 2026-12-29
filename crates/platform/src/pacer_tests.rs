use crate::pacer::{GAP_MS, Pacer};

#[test]
fn downloads_in_a_burst_are_spaced_and_one_after_a_pause_starts_at_once() {
    let mut pacer = Pacer::new();
    let times = [0.0, 10.0, 20.0];
    let booked: Vec<_> = times.into_iter().map(|now| now + pacer.reserve(now)).collect();
    assert_eq!(booked[0], times[0]);
    assert!(booked.windows(2).all(|pair| pair[1] - pair[0] >= GAP_MS));
    assert!(booked[1] > times[1] && booked[2] > times[2]);
    assert_eq!(pacer.reserve(10_000.0), 0.0);
}
