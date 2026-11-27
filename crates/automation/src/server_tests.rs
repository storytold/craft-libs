//! Admission guards that cannot be driven through a real TCP listener.

use std::cell::Cell;

use craft_ui::testing::trial;

use super::{MAX_REFUSING, Refusals, accepted};

// A failed accept must wait before retrying, without losing successful accepts between failures.
#[trial]
fn a_failed_accept_waits_before_the_next() {
    let failed = || Err(std::io::Error::other("no file descriptors left"));
    let waits = Cell::new(0);
    let incoming = [failed(), Ok(1), failed(), failed(), Ok(2)].into_iter().map(|result| {
        result.map(|connection| {
            let preceding_failures = if connection == 1 { 1 } else { 3 };
            assert_eq!(waits.get(), preceding_failures, "every failure waits before the next accept");
            connection
        })
    });
    let connections: Vec<_> = accepted(incoming, || waits.set(waits.get() + 1)).collect();
    assert_eq!(connections, [1, 2]);
    assert_eq!(waits.get(), 3);
}

// A silent refused peer holds one drain slot; excess peers cannot add threads, and a dropped slot is reusable.
#[trial]
fn a_refusal_past_the_drain_cap_closes_without_a_drain() {
    let refusals = Refusals::new();
    let mut permits: Vec<_> = (0..MAX_REFUSING).map(|_| refusals.try_acquire()).collect();
    assert!(permits.iter().all(Option::is_some), "every slot within the cap is granted");
    assert!(refusals.try_acquire().is_none(), "a peer past the cap closes without a drain");
    drop(permits.pop());
    let replacement = refusals.try_acquire();
    assert!(replacement.is_some(), "a finished drain frees its slot");
    assert!(refusals.try_acquire().is_none(), "reusing a slot still observes the cap");
}
