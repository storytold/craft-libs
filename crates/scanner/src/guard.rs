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
    check: Option<crate::DeviceCheck>,
}

#[derive(Default)]
struct Devices(HashMap<String, Device>);

impl Devices {
    fn begin(&mut self, key: &str, now: Instant) -> Result<(), ScanError> {
        let device = self.0.entry(key.to_owned()).or_default();
        if device.busy {
            return Err(ScanError::new(ErrorKind::Busy, "This scanner is already scanning. Wait for that scan to finish."));
        }
        if let Some(check) = device.check.as_ref().filter(|check| check.required()) {
            let kind = if device.until.is_some_and(|until| now < until) { ErrorKind::Resting } else { ErrorKind::CheckRequired };
            return Err(
                ScanError::new(kind, "The previous scan may still be running. Check that the scanner is idle before retrying.").with_check(check)
            );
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

    /// Take the device's slot only to change its settings: refused while a job or another change has it, or while a
    /// job that may still be running waits for its check, but not made to wait out a rest, which protects jobs, not
    /// settings.
    #[cfg(any(windows, target_os = "linux", test))]
    fn hold(&mut self, key: &str) -> Result<(), ScanError> {
        let device = self.0.entry(key.to_owned()).or_default();
        if device.busy {
            return Err(ScanError::new(ErrorKind::Busy, "This scanner is already scanning. Wait for that scan to finish."));
        }
        if let Some(check) = device.check.as_ref().filter(|check| check.required()) {
            return Err(ScanError::new(
                ErrorKind::CheckRequired,
                "The previous scan may still be running. Check that the scanner is idle before changing its settings.",
            )
            .with_check(check));
        }
        device.busy = true;
        Ok(())
    }

    /// Give back a slot taken by `hold`, or by a lease that sent no job, leaving the device's record of failed jobs as
    /// it was. A check the holder left (`Hold::unconfirmed`) stays with the device until the app has made it.
    fn release(&mut self, key: &str) {
        let Some(device) = self.0.get_mut(key) else { return };
        device.busy = false;
        let checking = device.check.as_ref().is_some_and(crate::DeviceCheck::required);
        if device.failures == 0 && device.until.is_none() && !checking {
            self.0.remove(key);
        }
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
    /// A second name the job holds for the same scanner ([`lease_with`]): checked and ended with `key`.
    also: Option<String>,
    clean: bool,
    unused: bool,
}

/// Manual addresses overlap all pins. A link-only address overlaps all
/// pins on that link. Never let an ambiguous caller clear another job.
pub(crate) fn endpoint_lease(key: &str) -> Result<Lease, ScanError> {
    let now = Instant::now();
    let (base, restriction) = key.split_once('#').unwrap_or((key, ""));
    let mut devices = devices();
    for (other, state) in &devices.0 {
        if other == key {
            continue;
        }
        let (service, route) = other.split_once('#').unwrap_or((other, ""));
        if service != base
            || !(restriction.is_empty()
                || route.is_empty()
                || route.strip_prefix(restriction).is_some_and(|s| s.starts_with('&'))
                || restriction.strip_prefix(route).is_some_and(|s| s.starts_with('&')))
        {
            continue;
        }
        let kind = if state.busy {
            ErrorKind::Busy
        } else if state.until.is_some_and(|until| now < until) {
            ErrorKind::Resting
        } else if state.check.as_ref().is_some_and(crate::DeviceCheck::required) {
            ErrorKind::CheckRequired
        } else {
            continue;
        };
        return Err(ScanError::new(kind, "A matching scan may still be running. Check the scanner using its original route before retrying."));
    }
    devices.begin(key, now)?;
    Ok(Lease { key: key.to_owned(), also: None, clean: false, unused: true })
}

/// Take the device named `key` for one job, or explain why it cannot take one now.
pub(crate) fn lease(key: &str) -> Result<Lease, ScanError> {
    #[cfg(windows)]
    crate::windows_scan::look_in_on_unwatched(key);
    devices().begin(key, Instant::now())?;
    Ok(Lease { key: key.to_owned(), also: None, clean: false, unused: false })
}

/// Take the device named `key` for one job and, when the job has a second name for the same scanner, `also`, such as
/// its physical device's beside its driver's own: one lease holds both, and both are checked and ended with it. A
/// refusal of either holds neither.
#[cfg(any(target_os = "linux", test))]
pub(crate) fn lease_with(key: &str, also: Option<&str>) -> Result<Lease, ScanError> {
    let mut held = lease(key)?;
    if let Some(also) = also.filter(|also| *also != key) {
        let taken = devices().begin(also, Instant::now());
        if let Err(refused) = taken {
            // The first name is given back as it was found: no job was sent.
            held.unused();
            return Err(refused);
        }
        held.also = Some(also.to_owned());
    }
    Ok(held)
}

/// Take the device named `key` and, when it has one, its second name `also`, only to read or try its settings, where
/// that starts a driver: refused while a job or another such read has either name, or while a job that may still be
/// running waits for its check, but not made to wait out a rest. It sends no job, so it ends as [`Lease::unused`]
/// does; it is a lease so that a driver still stopping can keep it until it has ended. A refusal of either name holds
/// neither.
#[cfg(any(target_os = "linux", test))]
pub(crate) fn settings_lease(key: &str, also: Option<&str>) -> Result<Lease, ScanError> {
    let also = also.filter(|also| *also != key);
    let mut devices = devices();
    devices.hold(key)?;
    if let Some(also) = also
        && let Err(refused) = devices.hold(also)
    {
        devices.release(key);
        return Err(refused);
    }
    Ok(Lease { key: key.to_owned(), also: also.map(str::to_owned), clean: false, unused: true })
}

/// The device held while its settings change, so a job cannot configure or submit in between; it is no job, so it
/// neither waits for nor changes the device's rest.
#[cfg(windows)]
pub(crate) struct Hold {
    key: String,
}

/// Hold the device named `key` while changing its settings, or say that a job or another change has it now.
#[cfg(windows)]
pub(crate) fn hold(key: &str) -> Result<Hold, ScanError> {
    crate::windows_scan::look_in_on_unwatched(key);
    devices().hold(key)?;
    Ok(Hold { key: key.to_owned() })
}

#[cfg(windows)]
impl Hold {
    /// The change may have left the device working, as a driver that did not close after its settings were read: the
    /// device takes no job and no other change, by any route, until the app has checked that it is idle. No job was
    /// sent, so no rest starts.
    pub(crate) fn unconfirmed(&self, check: &crate::DeviceCheck) {
        if let Some(device) = devices().0.get_mut(&self.key) {
            device.check = Some(check.clone());
        }
    }
}

#[cfg(windows)]
impl Drop for Hold {
    fn drop(&mut self) {
        devices().release(&self.key);
    }
}

impl Lease {
    #[cfg(windows)]
    pub(crate) fn key(&self) -> &str {
        &self.key
    }

    pub(crate) fn finished(mut self, clean: bool) {
        self.clean = clean;
        self.unused = false;
    }

    /// Hold the device while no job has been sent yet: until [`Lease::sent`], the lease ends as [`Lease::unused`] on
    /// every way out, a panic in a caller's callback included.
    pub(crate) fn before_sending(mut self) -> Self {
        self.unused = true;
        self
    }

    /// End the lease as its job went, if [`Lease::sent`] said one was sent; otherwise as [`Lease::unused`], so a scan
    /// stopped before its first submission starts no rest.
    #[cfg(any(windows, target_os = "linux", test))]
    pub(crate) fn ended(mut self, clean: bool) {
        self.clean = clean;
    }

    /// Mark the attempt before POST so cancellation or unwinding cannot lose an uncertain job.
    pub(crate) fn submitting(&mut self, check: &crate::DeviceCheck) {
        self.sent();
        let mut devices = devices();
        for key in std::iter::once(&self.key).chain(&self.also) {
            if let Some(device) = devices.0.get_mut(key) {
                device.check = Some(check.clone());
            }
        }
    }

    /// A job is being sent: from here the lease ends as a job does.
    pub(crate) fn sent(&mut self) {
        self.unused = false;
    }

    /// End the lease without a job having been sent: no rest starts, and an earlier one is kept.
    pub(crate) fn unused(mut self) {
        self.unused = true;
    }

    /// Record how the job went without ending the lease, for a route that must close its own connection first.
    #[cfg(windows)]
    pub(crate) fn outcome(&mut self, clean: bool) {
        self.clean = clean;
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        let mut devices = devices();
        for key in std::iter::once(&self.key).chain(&self.also) {
            if self.unused {
                devices.release(key);
            } else {
                devices.end(key, self.clean, Instant::now());
            }
        }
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
    fn a_settings_lease_takes_both_names_unless_a_job_or_its_check_has_one_and_starts_no_rest() {
        let (key, also) = (format!("guard-test-{}", line!()), format!("guard-test-device-{}", line!()));
        let free = |name: &str| lease(name).map(Lease::unused).is_ok();
        let held = settings_lease(&key, Some(&also)).unwrap();
        assert!(!free(&key) && !free(&also), "a job could start beside the settings being read");
        drop(held);
        assert!(free(&key) && free(&also), "reading the settings left a name taken or resting");
        // A job has the second name: neither is taken, so the first is still free.
        let job = lease(&also).unwrap();
        assert!(settings_lease(&key, Some(&also)).is_err_and(|e| e.kind() == ErrorKind::Busy));
        assert!(free(&key), "a refused read kept the first name");
        // The job ends unconfirmed: the rest alone would not stop a read, and the check does.
        let check = crate::DeviceCheck::pending();
        let mut job = job;
        job.submitting(&check);
        drop(job);
        let refused = settings_lease(&key, Some(&also)).err();
        assert_eq!(refused.as_ref().map(ScanError::kind), Some(ErrorKind::CheckRequired));
        assert_eq!(refused.as_ref().and_then(ScanError::check_before_retry), Some(&check));
        check.confirm_idle();
        assert!(settings_lease(&key, Some(&also)).is_ok(), "a rest alone kept the settings from being read");
    }

    #[test]
    fn a_lease_under_two_names_holds_checks_and_ends_both() {
        let name = |part: &str| format!("guard-test-{part}-{}", line!());
        let (driver, device) = (name("driver"), name("device"));
        // A refusal of the second name gives the first back as it was found.
        let other = lease(&device).unwrap();
        assert!(lease_with(&driver, Some(&device)).is_err_and(|e| e.kind() == ErrorKind::Busy));
        lease(&driver).expect("the first name stayed taken after the second was refused").unused();
        other.unused();
        // Held under both, neither takes another job, and a job that may still be running leaves its check with both.
        let mut held = lease_with(&driver, Some(&device)).unwrap();
        for key in [&driver, &device] {
            assert!(lease(key).is_err_and(|e| e.kind() == ErrorKind::Busy), "{key} took a second job");
        }
        let check = crate::DeviceCheck::pending();
        held.submitting(&check);
        drop(held);
        for key in [&driver, &device] {
            assert_eq!(lease(key).err().as_ref().and_then(ScanError::check_before_retry), Some(&check), "{key}");
        }
        // The same name twice is one name, and a lease that sent no job leaves both names free.
        let once = name("once");
        lease_with(&once, Some(&once)).unwrap().unused();
        let (first, second) = (name("first"), name("second"));
        lease_with(&first, Some(&second)).unwrap().unused();
        for key in [&once, &first, &second] {
            lease(key).unwrap_or_else(|e| panic!("{key} was left taken: {e}")).unused();
        }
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
    fn unconfirmed_job_requires_a_check_even_after_cooldown() {
        let mut devices = Devices::default();
        let now = Instant::now();
        devices.begin("scanner", now).unwrap();
        let first = crate::DeviceCheck::pending();
        devices.0.get_mut("scanner").unwrap().check = Some(first.clone());
        devices.end("scanner", false, now);
        let later = now + MAX_REST;
        let refused = devices.begin("scanner", later).unwrap_err();
        assert_eq!(refused.kind(), ErrorKind::CheckRequired);
        refused.check_before_retry().unwrap().confirm_idle();
        devices.begin("scanner", later).unwrap();
        let second = crate::DeviceCheck::pending();
        devices.0.get_mut("scanner").unwrap().check = Some(second.clone());
        devices.end("scanner", false, later);
        first.confirm_idle();
        assert_eq!(devices.begin("scanner", later + MAX_REST).unwrap_err().check_before_retry(), Some(&second));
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
    fn a_lease_that_never_sent_a_job_starts_no_rest_however_it_ends() {
        let key = "guard-test-never-sent";
        // Stopped before its first submission: the device is free at once.
        lease(key).unwrap().before_sending().ended(false);
        let mut sent = lease(key).expect("no rest after a scan that sent nothing").before_sending();
        // Once a job was sent, a failure rests the device.
        sent.sent();
        sent.ended(false);
        assert!(lease(key).is_err_and(|e| e.kind() == ErrorKind::Resting), "a failed job that was sent rests the device");
    }

    #[test]
    fn a_settings_change_waits_for_no_rest_but_never_runs_beside_a_job() {
        let mut devices = Devices::default();
        let now = Instant::now();
        // While a job configures and submits, a settings change is refused, and the other way round.
        devices.begin("a", now).unwrap();
        assert!(devices.hold("a").is_err_and(|e| e.kind() == ErrorKind::Busy), "a settings change ran beside the job");
        devices.end("a", false, now);
        // A resting device may have its settings tried, and that leaves its rest and failure count as they were.
        devices.hold("a").expect("a rest protects jobs, not settings");
        assert!(devices.begin("a", now).is_err_and(|e| e.kind() == ErrorKind::Busy), "a job ran beside a settings change");
        devices.release("a");
        assert!(devices.begin("a", now).is_err_and(|e| e.kind() == ErrorKind::Resting), "the change cleared the rest");
        devices.begin("a", now + rest(1)).unwrap();
        devices.end("a", false, now + rest(1));
        assert!(devices.begin("a", now + rest(1) + rest(1)).is_err(), "the change reset the count of failures in a row");
        // A device with no record is forgotten again once the change ends.
        devices.hold("b").unwrap();
        devices.release("b");
        assert!(!devices.0.contains_key("b"));
    }

    #[test]
    fn a_settings_change_waits_for_the_check_of_a_job_that_may_still_be_running() {
        let mut devices = Devices::default();
        let now = Instant::now();
        devices.begin("a", now).unwrap();
        let check = crate::DeviceCheck::pending();
        devices.0.get_mut("a").unwrap().check = Some(check.clone());
        devices.end("a", false, now);
        let refused = devices.hold("a").unwrap_err();
        assert_eq!(refused.kind(), ErrorKind::CheckRequired);
        assert_eq!(refused.check_before_retry(), Some(&check));
        check.confirm_idle();
        devices.hold("a").expect("a confirmed check frees the device for settings");
    }

    #[test]
    fn a_settings_change_that_leaves_a_check_keeps_the_device_from_jobs_and_starts_no_rest() {
        let mut devices = Devices::default();
        let now = Instant::now();
        devices.hold("a").unwrap();
        let check = crate::DeviceCheck::pending();
        devices.0.get_mut("a").unwrap().check = Some(check.clone());
        devices.release("a");
        // Neither a job nor another change, and each refusal names the check.
        assert_eq!(devices.begin("a", now).unwrap_err().check_before_retry(), Some(&check));
        assert_eq!(devices.hold("a").unwrap_err().check_before_retry(), Some(&check));
        // Once the app has checked, a job starts at once: the change sent none, so the device does not rest.
        check.confirm_idle();
        devices.begin("a", now).expect("a confirmed check frees the device");
        devices.end("a", true, now);
        assert!(devices.0.is_empty());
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
