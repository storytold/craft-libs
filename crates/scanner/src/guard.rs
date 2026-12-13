//! Keeps this process from overloading a scanner.
//!
//! A scanner runs one job at a time, and one whose job failed or was cancelled may still be finishing it: WSD
//! cancellation passes through a terminating state, and some eSCL scanners refuse new jobs until the old one is
//! cleared. Jobs sent quickly into that state are refused, and a stream of them can leave the device unresponsive
//! until it is power cycled. So each device runs one job at a time here, and after a job that did not end cleanly it
//! rests before this process sends it another, longer after each failure in a row, the capped exponential backoff of
//! the AWS Builders' Library ("Timeouts, retries and backoff with jitter") applied per device as a circuit breaker
//! (Azure Architecture Center, "Circuit Breaker pattern"). Retrying is the user's decision; nothing here resubmits.

use std::collections::HashMap;
use std::hash::{BuildHasher, Hasher};
use std::sync::{LazyLock, Mutex, PoisonError};
use std::time::{Duration, Instant};

use crate::{ErrorKind, ScanError};

/// The rest after the first job in a row that did not end cleanly; it doubles with each further one.
const REST: Duration = Duration::from_secs(5);
/// The longest rest.
const MAX_REST: Duration = Duration::from_secs(120);

#[derive(Default)]
struct Device {
    busy: bool,
    failures: u32,
    until: Option<Instant>,
}

#[derive(Default)]
struct Devices(HashMap<String, Device>);

impl Devices {
    fn begin(&mut self, key: &str, now: Instant) -> Result<(), ScanError> {
        let device = self.0.entry(key.to_owned()).or_default();
        if device.busy {
            return Err(ScanError::new(ErrorKind::Busy, "This scanner is already scanning. Wait for that scan to finish."));
        }
        if let Some(until) = device.until
            && now < until
        {
            let wait = until.saturating_duration_since(now).as_secs() + 1;
            return Err(ScanError::new(
                ErrorKind::Resting,
                format!("The scanner may still be finishing the last scan, which did not complete. Try again in {wait} seconds."),
            ));
        }
        device.busy = true;
        Ok(())
    }

    fn end(&mut self, key: &str, clean: bool, now: Instant) {
        let Some(device) = self.0.get_mut(key) else { return };
        device.busy = false;
        if clean {
            // Nothing is left to protect: the entry goes, so a process that scans many devices keeps no record of
            // each one it ever used.
            self.0.remove(key);
        } else {
            device.failures = device.failures.saturating_add(1);
            device.until = Some(now + rest(device.failures));
        }
    }
}

fn rest(failures: u32) -> Duration {
    REST.saturating_mul(1 << failures.saturating_sub(1).min(8)).min(MAX_REST)
}

static DEVICES: LazyLock<Mutex<Devices>> = LazyLock::new(Mutex::default);

fn devices() -> std::sync::MutexGuard<'static, Devices> {
    DEVICES.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The right to send one job to one device. Until [`Lease::finished`] says otherwise, the job counts as not having
/// ended cleanly, so an early return or a panic still leaves the device its rest.
pub(crate) struct Lease {
    key: String,
    clean: bool,
}

/// Take the device named `key` for one job, or explain why it cannot take one now.
pub(crate) fn lease(key: &str) -> Result<Lease, ScanError> {
    devices().begin(key, Instant::now())?;
    Ok(Lease { key: key.to_owned(), clean: false })
}

impl Lease {
    pub(crate) fn finished(mut self, clean: bool) {
        self.clean = clean;
    }

    /// Record how the job went without ending the lease, for a route that must close its own connection first.
    #[cfg(windows)]
    pub(crate) fn outcome(&mut self, clean: bool) {
        self.clean = clean;
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        devices().end(&self.key, self.clean, Instant::now());
    }
}

/// The wait before retry `attempt` (counting from 0) of a request the device asked to have repeated without saying
/// when: it doubles from `base` up to `cap`, and a random part keeps clients from retrying in step ("equal jitter").
pub(crate) fn backoff(attempt: u32, base: Duration, cap: Duration) -> Duration {
    let nominal = base.saturating_mul(1 << attempt.min(16)).min(cap);
    let half = nominal / 2;
    let mut random = std::hash::RandomState::new().build_hasher();
    random.write_u32(attempt);
    let spread = half.as_nanos().min(u128::from(u64::MAX)) as u64;
    half + Duration::from_nanos(if spread == 0 { 0 } else { random.finish() % (spread + 1) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_device_takes_one_job_at_a_time_and_others_are_independent() {
        let mut devices = Devices::default();
        let now = Instant::now();
        devices.begin("a", now).unwrap();
        assert!(devices.begin("a", now).unwrap_err().kind() == ErrorKind::Busy);
        devices.begin("b", now).expect("another device is not held by the first one's job");
        devices.end("a", true, now);
        devices.begin("a", now).expect("a clean finish frees the device at once");
    }

    #[test]
    fn only_devices_with_a_rest_or_a_job_are_remembered() {
        let mut devices = Devices::default();
        let now = Instant::now();
        for key in ["a", "b", "c"] {
            devices.begin(key, now).unwrap();
        }
        devices.end("a", true, now);
        devices.end("b", false, now);
        // "c" is still scanning and "b" rests; "a" finished cleanly and leaves nothing behind.
        let mut kept: Vec<_> = devices.0.keys().map(String::as_str).collect();
        kept.sort_unstable();
        assert_eq!(kept, ["b", "c"]);
        devices.begin("a", now).expect("a forgotten device takes a job as before");
    }

    #[test]
    fn a_job_that_did_not_end_cleanly_rests_the_device_longer_each_time_in_a_row() {
        let mut devices = Devices::default();
        let start = Instant::now();
        devices.begin("a", start).unwrap();
        devices.end("a", false, start);
        assert!(devices.begin("a", start).unwrap_err().kind() == ErrorKind::Resting);
        let first = rest(1);
        devices.begin("a", start + first).expect("the rest ends");
        devices.end("a", false, start + first);
        assert!(devices.begin("a", start + first + first).is_err(), "a second failure in a row rests longer than the first");
        assert!(rest(2) > rest(1) && rest(30) <= MAX_REST, "rests grow and stay capped");
        let later = start + first + rest(2);
        devices.begin("a", later).unwrap();
        devices.end("a", true, later);
        devices.begin("a", later).unwrap();
        devices.end("a", false, later);
        devices.begin("a", later + rest(1)).expect("a clean job resets the count");
    }

    #[test]
    fn a_lease_dropped_without_a_clean_finish_counts_as_a_failure() {
        let key = "guard-test-dropped-lease";
        drop(lease(key).unwrap());
        assert!(lease(key).is_err(), "an early return still rests the device");
        let clean = "guard-test-clean-lease";
        lease(clean).unwrap().finished(true);
        lease(clean).expect("a clean finish frees the device").finished(true);
    }

    #[test]
    fn retry_waits_grow_stay_capped_and_vary() {
        let (base, cap) = (Duration::from_millis(350), Duration::from_secs(5));
        for attempt in 0..20 {
            let wait = backoff(attempt, base, cap);
            let nominal = base.saturating_mul(1 << attempt.min(16)).min(cap);
            assert!(wait >= nominal / 2 && wait <= nominal, "attempt {attempt}: {wait:?} outside its band");
        }
        assert!(backoff(4, base, cap) > backoff(0, base, cap), "later retries wait longer");
        let waits: std::collections::HashSet<_> = (0..16).map(|_| backoff(6, base, cap)).collect();
        assert!(waits.len() > 1, "retries are spread out, not in step");
    }
}
