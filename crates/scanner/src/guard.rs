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
    backoff_with(attempt, base, cap, getrandom::u64)
}

/// [`backoff`] with its random draw passed in, so the fallback can be tested. The jitter comes from the operating
/// system's entropy source. That source can fail (it is unavailable in some sandboxes and early in boot), and a failure
/// is not a reason to stop: the wait then takes the middle of its band, which is still inside `[half, nominal]` and
/// still doubles and stops at `cap`. It is only the spread between clients that is lost, and this path never panics.
fn backoff_with(attempt: u32, base: Duration, cap: Duration, draw: impl FnOnce() -> Result<u64, getrandom::Error>) -> Duration {
    let nominal = base.saturating_mul(1 << attempt.min(16)).min(cap);
    let half = nominal / 2;
    let spread = half.as_nanos().min(u128::from(u64::MAX)) as u64;
    let offset = if spread == 0 {
        0
    } else {
        match draw() {
            Ok(random) => spread.checked_add(1).map_or(random, |modulus| random % modulus),
            Err(_) => spread / 2,
        }
    };
    half + Duration::from_nanos(offset)
}

/// The first pause before a busy open is tried again; the pauses double from here up to [`BUSY_PAUSE_CAP`], as
/// [`backoff`] gives them.
#[cfg(any(windows, test))]
const BUSY_PAUSE: Duration = Duration::from_millis(250);
/// The longest pause between two tries of a busy open.
#[cfg(any(windows, test))]
const BUSY_PAUSE_CAP: Duration = Duration::from_secs(2);
/// The longest sleep between two checks of the cancel callback during a pause.
#[cfg(any(windows, test))]
const CANCEL_CHECK: Duration = Duration::from_millis(50);
/// The longest busy wait there is: a caller asking for longer is taken to ask for this, so an extreme `Duration`
/// cannot overflow the deadline or hold a device for ever.
#[cfg(any(windows, test))]
pub(crate) const MAX_BUSY_WAIT: Duration = Duration::from_secs(600);

/// One attempt of [`retry_busy`].
#[cfg(any(windows, test))]
pub(crate) enum Attempt<T> {
    /// The operation succeeded.
    Done(T),
    /// A refusal that another try may get past. An attempt reports one only when its operation had not started or had
    /// already ended, so trying again cannot run a job twice.
    Busy(ScanError),
    /// Any other refusal, or a failure while the operation may still be running: returned at once.
    Final(ScanError),
    /// The attempt was cut short by the budget it was given, and its operation was cancelled. The last busy refusal
    /// stands in for it when there was one.
    Expired(ScanError),
}

/// Make attempts at an operation a busy device refuses, for at most `wait`, counted from before the first attempt.
///
/// `attempt` receives the one absolute deadline the whole wait shares, or `None` when `wait` is zero, which makes
/// exactly one ordinary attempt and no retry. Between attempts it pauses as [`backoff`] gives, cut to the time left
/// before that deadline, checking `cancelled` at least every [`CANCEL_CHECK`]; no attempt starts at or after the
/// deadline or after a cancel came, and a positive wait already spent before the first attempt makes no attempt and
/// returns `expired`. A `wait` longer than [`MAX_BUSY_WAIT`] is taken as that. `now` and `sleep` are the clock, so
/// tests can run with a fake one. Cancellation and the budget
/// are cooperative: an attempt that cannot be interrupted is not a hard wall-clock limit, but its own polling sleeps
/// are cut to the deadline.
///
/// A success is returned, unless a cancel came while the attempt ran: then the value is dropped and the answer is
/// `Cancelled`. Any other refusal is returned as it is. A busy refusal left when the budget runs out is returned with
/// the time waited added to its message; it keeps its kind and Windows code.
#[cfg(any(windows, test))]
pub(crate) fn retry_busy<T>(
    wait: Duration,
    expired: ScanError,
    cancelled: &dyn Fn() -> bool,
    now: &dyn Fn() -> Instant,
    sleep: &dyn Fn(Duration),
    mut attempt: impl FnMut(Option<Instant>) -> Attempt<T>,
) -> Result<T, ScanError> {
    let wait = wait.min(MAX_BUSY_WAIT);
    let start = now();
    // Checked, so no caller-supplied wait can panic here: a deadline that cannot be represented is already spent.
    let deadline = (!wait.is_zero()).then(|| start.checked_add(wait).unwrap_or(start));
    let waited_so_far = || now().saturating_duration_since(start);
    let mut last_busy: Option<ScanError> = None;
    let mut pauses: u32 = 0;
    loop {
        if cancelled() {
            return Err(ScanError::cancelled());
        }
        // An attempt never starts at or after the shared deadline: the last busy refusal is the answer, or the
        // caller's expiry error when even the first attempt finds the wait already spent.
        if deadline.is_some_and(|deadline| now() >= deadline) {
            return Err(last_busy.map_or(expired, |busy| waited(busy, waited_so_far())));
        }
        let refusal = match attempt(deadline) {
            Attempt::Done(value) => return if cancelled() { Err(ScanError::cancelled()) } else { Ok(value) },
            Attempt::Final(error) => return Err(error),
            Attempt::Expired(error) => return Err(last_busy.map_or(error, |busy| waited(busy, waited_so_far()))),
            Attempt::Busy(error) => error,
        };
        if wait.is_zero() {
            return Err(refusal);
        }
        let pause = backoff(pauses, BUSY_PAUSE, BUSY_PAUSE_CAP).min(wait.saturating_sub(waited_so_far()));
        pauses = pauses.saturating_add(1);
        last_busy = Some(refusal);
        pause_for(pause, cancelled, now, sleep)?;
    }
}

/// Sleep for `pause`, in slices of at most [`CANCEL_CHECK`], and stop with `Cancelled` at the first check that sees a
/// cancel.
#[cfg(any(windows, test))]
fn pause_for(pause: Duration, cancelled: &dyn Fn() -> bool, now: &dyn Fn() -> Instant, sleep: &dyn Fn(Duration)) -> Result<(), ScanError> {
    let from = now();
    loop {
        if cancelled() {
            return Err(ScanError::cancelled());
        }
        let slept = now().saturating_duration_since(from);
        if slept >= pause {
            return Ok(());
        }
        sleep((pause - slept).min(CANCEL_CHECK));
    }
}

/// A busy refusal that ended without success, with the time waited, so a caller sees that it was retried.
#[cfg(any(windows, test))]
fn waited(mut error: ScanError, elapsed: Duration) -> ScanError {
    error.append_detail(&format!("It stayed busy after waiting {:.1} seconds.", elapsed.as_secs_f64()));
    error
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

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
    fn backoff_stays_in_its_band_for_extreme_inputs() {
        let bases = [Duration::ZERO, Duration::from_millis(350), Duration::MAX];
        let caps = [Duration::ZERO, Duration::from_secs(5), Duration::MAX];
        for base in bases {
            for cap in caps {
                for attempt in [0, 1, 16, 17, 31, 32, u32::MAX] {
                    let nominal = base.saturating_mul(1 << attempt.min(16)).min(cap);
                    let wait = backoff(attempt, base, cap);
                    assert!(wait >= nominal / 2 && wait <= nominal, "attempt {attempt}, base {base:?}, cap {cap:?}: {wait:?}");
                    assert!(wait <= cap, "attempt {attempt} waited past the cap");
                }
            }
        }
    }

    #[test]
    fn backoff_without_entropy_waits_inside_its_band() {
        let (base, cap) = (Duration::from_millis(350), Duration::from_secs(5));
        let nominal = base.saturating_mul(1 << 3).min(cap);
        let wait = backoff_with(3, base, cap, || Err(getrandom::Error::UNSUPPORTED));
        assert!(wait > nominal / 2 && wait < nominal, "the fallback {wait:?} is not inside the band");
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

    /// A clock the tests move: a pause or an attempt moves it on, so a wait takes no real time.
    struct FakeClock {
        origin: Instant,
        passed: Cell<Duration>,
    }

    impl FakeClock {
        fn new() -> Self {
            Self { origin: Instant::now(), passed: Cell::new(Duration::ZERO) }
        }

        fn now(&self) -> Instant {
            self.origin + self.passed.get()
        }

        fn pass(&self, time: Duration) {
            self.passed.set(self.passed.get() + time);
        }
    }

    const BUSY: i32 = 0x0100;
    const LOCKED: i32 = 0x0101;
    const WARMING: i32 = 0x0102;
    const OTHER: i32 = 0x0200;

    /// A busy refusal carrying a driver code, as the Windows adapter makes it.
    fn busy(code: i32) -> ScanError {
        ScanError::new(ErrorKind::Busy, "The scanner is busy with another job.").with_windows_code(Some(code))
    }

    /// The answer when a positive wait is spent before any attempt could be made.
    fn expired() -> ScanError {
        ScanError::new(ErrorKind::Offline, "Windows timed out opening the selected scanner.")
    }

    #[test]
    fn a_busy_then_locked_open_is_tried_again_until_it_succeeds_once() {
        let clock = FakeClock::new();
        let mut script = vec![Attempt::Busy(busy(BUSY)), Attempt::Busy(busy(LOCKED)), Attempt::Done("handle")].into_iter();
        let mut tries = 0;
        let result = retry_busy(Duration::from_secs(30), expired(), &|| false, &|| clock.now(), &|time| clock.pass(time), |_| {
            tries += 1;
            script.next().unwrap_or(Attempt::Final(busy(OTHER)))
        });
        assert_eq!(result.ok(), Some("handle"));
        assert_eq!(tries, 3, "each refusal was tried again, and the success was taken without another try");
    }

    #[test]
    fn a_busy_open_that_never_clears_returns_its_last_refusal_within_the_budget() {
        let clock = FakeClock::new();
        let wait = Duration::from_secs(3);
        let mut starts = Vec::new();
        let result: Result<(), ScanError> = retry_busy(wait, expired(), &|| false, &|| clock.now(), &|time| clock.pass(time), |deadline| {
            starts.push((clock.passed.get(), deadline));
            Attempt::Busy(busy(LOCKED))
        });
        let error = result.expect_err("a busy device never opened");
        assert_eq!((error.kind(), error.windows_code()), (ErrorKind::Busy, Some(LOCKED)), "the last refusal and its code stand");
        assert!(error.message().contains("waiting"), "the time waited is said: {}", error.message());
        assert!(clock.passed.get() <= wait, "the waiting went past its budget");
        assert!(starts.len() >= 2, "a busy refusal was not tried again");
        assert!(starts.len() as u128 <= 1 + wait.as_millis() / (BUSY_PAUSE.as_millis() / 2), "more attempts than the pauses allow");
        assert!(starts.iter().all(|(passed, _)| *passed < wait), "an attempt started after the budget was spent");
        assert!(
            starts.iter().all(|(_, deadline)| *deadline == Some(clock.origin + wait)),
            "an attempt was given a deadline other than the one shared deadline"
        );
    }

    #[test]
    fn a_zero_budget_makes_one_attempt_and_returns_its_busy_refusal_at_once() {
        let clock = FakeClock::new();
        let mut deadlines = Vec::new();
        let result: Result<(), ScanError> = retry_busy(Duration::ZERO, expired(), &|| false, &|| clock.now(), &|time| clock.pass(time), |deadline| {
            deadlines.push(deadline);
            Attempt::Busy(busy(BUSY))
        });
        assert_eq!(deadlines.len(), 1, "a zero wait retried");
        assert!(deadlines[0].is_none(), "a zero wait clamped an attempt");
        assert!(result.is_err_and(|e| e.kind() == ErrorKind::Busy && e.windows_code() == Some(BUSY) && !e.message().contains("waiting")));
    }

    #[test]
    fn a_final_refusal_is_returned_at_once_with_budget_left() {
        let clock = FakeClock::new();
        let refusals = [
            busy(OTHER),
            // A warming-up scanner is a busy kind the adapter marks final.
            busy(WARMING),
            // A refusal the guard makes itself, before any driver call.
            ScanError::new(ErrorKind::Busy, "This scanner is already scanning."),
            ScanError::new(ErrorKind::PaperJam, "The paper jammed."),
        ];
        for refusal in refusals {
            let mut tries = 0;
            let result: Result<(), ScanError> =
                retry_busy(Duration::from_secs(30), expired(), &|| false, &|| clock.now(), &|time| clock.pass(time), |_| {
                    tries += 1;
                    Attempt::Final(refusal.clone())
                });
            assert_eq!(tries, 1, "{} was tried again", refusal.message());
            assert_eq!(result.expect_err("a final refusal succeeded").message(), refusal.message());
        }
        assert_eq!(clock.passed.get(), Duration::ZERO, "a final refusal waited");
    }

    #[test]
    fn a_busy_refusal_names_its_stage_and_other_errors_keep_their_message() {
        let staged = busy(BUSY).at_stage("while configuring the scanner");
        assert_eq!((staged.kind(), staged.windows_code()), (ErrorKind::Busy, Some(BUSY)));
        assert!(staged.message().contains("while configuring the scanner"), "{}", staged.message());
        let jam = ScanError::new(ErrorKind::PaperJam, "The paper jammed.").with_windows_code(Some(OTHER));
        assert_eq!(jam.clone().at_stage("while configuring the scanner"), jam);
    }

    #[test]
    fn a_busy_probe_configure_or_submission_is_final_and_keeps_its_stage() {
        let clock = FakeClock::new();
        let stages = ["while reading the scanner's capabilities", "while configuring the scanner", "while submitting the scan job"];
        for stage in stages {
            let mut tries = 0;
            let result: Result<(), ScanError> =
                retry_busy(Duration::from_secs(30), expired(), &|| false, &|| clock.now(), &|time| clock.pass(time), |_| {
                    tries += 1;
                    Attempt::Final(busy(BUSY).at_stage(stage))
                });
            assert_eq!(tries, 1, "{stage}: a refusal after configuration or submission was tried again");
            let error = result.expect_err("a final refusal succeeded");
            assert_eq!((error.kind(), error.windows_code()), (ErrorKind::Busy, Some(BUSY)));
            assert!(error.message().contains(stage), "{stage} is not named: {}", error.message());
        }
    }

    #[test]
    fn a_cancel_before_the_first_attempt_makes_no_attempt() {
        let clock = FakeClock::new();
        let mut tries = 0;
        let result: Result<(), ScanError> =
            retry_busy(Duration::from_secs(30), expired(), &|| true, &|| clock.now(), &|time| clock.pass(time), |_| {
                tries += 1;
                Attempt::Done(())
            });
        assert_eq!(tries, 0);
        assert!(result.is_err_and(|e| e.kind() == ErrorKind::Cancelled));
    }

    #[test]
    fn a_cancel_during_a_pause_stops_promptly_with_no_further_attempt() {
        let clock = FakeClock::new();
        let stop = Cell::new(false);
        let slices = RefCell::new(Vec::new());
        let mut tries = 0;
        let result: Result<(), ScanError> = retry_busy(
            Duration::from_secs(30),
            expired(),
            &|| stop.get(),
            &|| clock.now(),
            &|time| {
                slices.borrow_mut().push(time);
                clock.pass(time);
                stop.set(true);
            },
            |_| {
                tries += 1;
                Attempt::Busy(busy(BUSY))
            },
        );
        assert_eq!(tries, 1, "an attempt started after the cancel");
        assert!(result.is_err_and(|e| e.kind() == ErrorKind::Cancelled));
        assert!(!slices.borrow().is_empty() && slices.borrow().iter().all(|slice| *slice <= CANCEL_CHECK), "a pause was not sliced");
    }

    #[test]
    fn a_cancel_after_a_ready_open_returns_cancelled_and_drops_the_handle() {
        let clock = FakeClock::new();
        let stop = Cell::new(false);
        let handle = Rc::new(());
        let result = retry_busy(Duration::from_secs(30), expired(), &|| stop.get(), &|| clock.now(), &|time| clock.pass(time), |_| {
            stop.set(true);
            Attempt::Done(Rc::clone(&handle))
        });
        assert!(result.is_err_and(|e| e.kind() == ErrorKind::Cancelled));
        assert_eq!(Rc::strong_count(&handle), 1, "the open that was cancelled kept its handle");
    }

    #[test]
    fn an_attempt_that_spends_the_budget_gets_no_second_attempt() {
        let clock = FakeClock::new();
        let wait = Duration::from_secs(3);
        let mut tries = 0;
        let result: Result<(), ScanError> = retry_busy(wait, expired(), &|| false, &|| clock.now(), &|time| clock.pass(time), |_| {
            tries += 1;
            clock.pass(wait);
            Attempt::Busy(busy(BUSY))
        });
        assert_eq!(tries, 1, "an attempt started after the budget was spent");
        assert!(result.is_err_and(|e| e.kind() == ErrorKind::Busy && e.windows_code() == Some(BUSY)));
    }

    #[test]
    fn an_attempt_cut_short_after_a_busy_refusal_gives_that_refusal() {
        let clock = FakeClock::new();
        let wait = Duration::from_secs(3);
        let mut tries = 0;
        let result: Result<(), ScanError> = retry_busy(wait, expired(), &|| false, &|| clock.now(), &|time| clock.pass(time), |deadline| {
            tries += 1;
            if tries == 1 {
                return Attempt::Busy(busy(BUSY));
            }
            clock.pass(deadline.map_or(Duration::ZERO, |deadline| deadline.saturating_duration_since(clock.now())));
            Attempt::Expired(ScanError::new(ErrorKind::Offline, "Windows timed out opening the selected scanner."))
        });
        assert_eq!(tries, 2);
        assert!(result.is_err_and(|e| e.kind() == ErrorKind::Busy && e.windows_code() == Some(BUSY)), "the timeout replaced the busy refusal");
    }

    #[test]
    fn an_attempt_cut_short_with_no_busy_refusal_gives_its_own_error() {
        let clock = FakeClock::new();
        let result: Result<(), ScanError> =
            retry_busy(Duration::from_secs(3), expired(), &|| false, &|| clock.now(), &|time| clock.pass(time), |_| {
                Attempt::Expired(ScanError::new(ErrorKind::Offline, "Windows timed out opening the selected scanner."))
            });
        assert!(result.is_err_and(|e| e.kind() == ErrorKind::Offline && e.windows_code().is_none()));
    }

    #[test]
    fn a_device_waiting_out_a_busy_open_refuses_its_own_lease_and_takes_another() {
        let (key, other) = (format!("guard-test-wait-{}", line!()), format!("guard-test-wait-other-{}", line!()));
        let clock = FakeClock::new();
        let held = settings_lease(&key, None).unwrap();
        let checked = Cell::new(0u32);
        let result: Result<(), ScanError> = retry_busy(
            Duration::from_secs(1),
            expired(),
            &|| false,
            &|| clock.now(),
            &|time| {
                clock.pass(time);
                assert!(lease(&key).is_err_and(|e| e.kind() == ErrorKind::Busy), "a job started beside the waiting open");
                lease(&other).expect("a wait on one device held another").unused();
                checked.set(checked.get() + 1);
            },
            |_| Attempt::Busy(busy(BUSY)),
        );
        assert!(checked.get() > 0, "no pause was checked");
        drop(held);
        assert!(result.is_err());
        lease(&key).expect("the waiting open kept its device after it ended").unused();
    }

    #[test]
    fn an_exhausted_or_cancelled_wait_leaves_an_unsent_lease_leasable_with_no_rest() {
        let clock = FakeClock::new();
        for cancel in [false, true] {
            let key = format!("guard-test-unsent-{}-{cancel}", line!());
            let job = lease(&key).unwrap().before_sending();
            let result: Result<(), ScanError> =
                retry_busy(Duration::from_secs(1), expired(), &|| cancel, &|| clock.now(), &|time| clock.pass(time), |_| Attempt::Busy(busy(BUSY)));
            assert!(result.is_err());
            drop(job);
            lease(&key).expect("an unsent open left the device resting or taken").unused();
        }
    }

    #[test]
    fn a_settings_wait_that_exhausts_leaves_an_existing_rest_as_it_was() {
        let key = format!("guard-test-rest-{}", line!());
        lease(&key).unwrap().finished(false);
        let before = devices().0.get(&key).map(|device| (device.until, device.failures));
        let clock = FakeClock::new();
        let held = settings_lease(&key, None).expect("a rest does not refuse settings");
        let result: Result<(), ScanError> =
            retry_busy(Duration::from_secs(1), expired(), &|| false, &|| clock.now(), &|time| clock.pass(time), |_| Attempt::Busy(busy(BUSY)));
        drop(held);
        assert!(result.is_err());
        let after = devices().0.get(&key).map(|device| (device.until, device.failures));
        assert!(before.is_some_and(|(until, _)| until.is_some()), "the test did not start a rest");
        assert_eq!(before, after, "the wait cleared or restarted the rest");
        assert!(lease(&key).is_err_and(|e| e.kind() == ErrorKind::Resting), "the device stopped resting");
    }

    #[test]
    fn a_millisecond_left_makes_no_further_attempt_and_the_wait_never_overshoots() {
        let clock = FakeClock::new();
        let wait = Duration::from_secs(3);
        let mut tries = 0;
        let result: Result<(), ScanError> = retry_busy(wait, expired(), &|| false, &|| clock.now(), &|time| clock.pass(time), |deadline| {
            tries += 1;
            assert_eq!(deadline, Some(clock.origin + wait), "the attempt did not get the shared deadline");
            // The attempt leaves one millisecond of the budget.
            clock.pass(wait - Duration::from_millis(1));
            Attempt::Busy(busy(BUSY))
        });
        assert_eq!(tries, 1, "an attempt started with a millisecond or less left after the pause");
        assert!(clock.passed.get() <= wait, "the pause overshot the deadline");
        assert!(result.is_err_and(|e| e.kind() == ErrorKind::Busy && e.windows_code() == Some(BUSY)));
    }

    #[test]
    fn a_positive_wait_spent_before_the_first_attempt_makes_no_attempt() {
        let clock = FakeClock::new();
        let mut tries = 0;
        // Checking for a cancel spends the whole wait, as a slow callback could: no attempt may start, and with no
        // busy refusal to stand, the caller's expiry error is the answer.
        let result: Result<(), ScanError> = retry_busy(
            Duration::from_millis(1),
            expired(),
            &|| {
                clock.pass(Duration::from_secs(1));
                false
            },
            &|| clock.now(),
            &|time| clock.pass(time),
            |_| {
                tries += 1;
                Attempt::Done(())
            },
        );
        assert_eq!(tries, 0, "an attempt started at or after the deadline");
        assert!(result.is_err_and(|e| e.kind() == ErrorKind::Offline), "the expiry error was not the answer");
    }

    #[test]
    fn an_extreme_wait_is_capped_and_cannot_overflow_the_deadline() {
        let clock = FakeClock::new();
        let mut script = vec![Attempt::Busy(busy(BUSY)), Attempt::Done("handle")].into_iter();
        let result = retry_busy(Duration::MAX, expired(), &|| false, &|| clock.now(), &|time| clock.pass(time), |deadline| {
            assert_eq!(deadline, Some(clock.origin + MAX_BUSY_WAIT), "an extreme wait was not capped");
            script.next().unwrap_or(Attempt::Final(busy(OTHER)))
        });
        assert_eq!(result.ok(), Some("handle"));
    }

    #[test]
    fn busy_pauses_grow_and_stay_capped() {
        for attempt in 0..40 {
            let pause = backoff(attempt, BUSY_PAUSE, BUSY_PAUSE_CAP);
            assert!(pause <= BUSY_PAUSE_CAP, "attempt {attempt} paused longer than the cap");
        }
        assert!(backoff(6, BUSY_PAUSE, BUSY_PAUSE_CAP) > backoff(0, BUSY_PAUSE, BUSY_PAUSE_CAP), "later pauses are not longer");
    }
}
