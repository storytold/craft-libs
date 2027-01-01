//! Runs small children against small limits. The largest child takes 250 MB.
#![cfg(any(unix, windows))]

use std::io;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use craft_guard::{End, Limits, Machine, run, work};

const MB: u64 = 1_000_000;

fn plenty() -> Option<Machine> {
    Some(Machine { total: 32_000 * MB, free: 16_000 * MB })
}

fn little() -> Option<Machine> {
    Some(Machine { total: 32_000 * MB, free: 3_000 * MB })
}

/// Limits that a small child keeps, with one of them changed.
fn limits(change: impl FnOnce(&mut Limits)) -> Limits {
    let mut limits = Limits::new(Duration::from_secs(30), 150 * MB);
    (limits.device, limits.computer, limits.machine) = (7, 1_000 * MB, plenty);
    change(&mut limits);
    limits
}

fn child(mode: &str) -> Command {
    let mut command = Command::new(craft_testkit::bin_path!("guard-probe"));
    command.arg(mode);
    command
}

fn probe(mode: &str, limits: &Limits) -> (End, Vec<String>) {
    let mut lines = Vec::new();
    let end = run(&mut child(mode), limits, |line| {
        if lines.len() < 1000 {
            lines.push(line.to_owned());
        }
    });
    (end.unwrap(), lines)
}

#[test]
fn a_worker_gets_its_input_and_gives_records() {
    let input: Vec<u8> = (0..100_000u32).map(|n| (n % 251) as u8).collect();
    let (sent, mut kinds, mut back) = (input.clone(), Vec::new(), Vec::new());
    let end = work(&mut child("echo"), &limits(|_| ()), &|| false, Box::new(move |to| to.write_all(&sent)), |record| {
        kinds.push(record.kind);
        back.extend(record.bytes);
    });
    assert_eq!(end.unwrap(), End::Exit(Some(0)));
    assert_eq!(kinds, [1, 2]);
    assert!(back == input);
}

#[test]
fn an_input_error_ends_the_worker_and_is_returned() {
    let input = Box::new(|to: &mut dyn io::Write| {
        to.write_all(b"12345")?;
        Err(io::Error::other("The input failed."))
    });
    let error = work(&mut child("echo"), &limits(|_| ()), &|| false, input, |_| {}).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::Other);
    assert_eq!(error.to_string(), "The input failed.");
}

#[test]
fn a_successful_worker_must_end_with_a_complete_record() {
    let mut records = Vec::new();
    let end = work(&mut child("cut-off"), &limits(|_| ()), &|| false, Box::new(|_| Ok(())), |record| records.push((record.kind, record.bytes)));
    assert_eq!(records, [(1, b"good".to_vec())]);
    assert_eq!(end.unwrap_err().kind(), io::ErrorKind::InvalidData);
}

#[test]
fn a_child_ends_when_it_is_stopped() {
    let limits = limits(|_| ());
    let end = work(&mut child("wait"), &limits, &|| true, Box::new(|_| Ok(())), |_| {}).unwrap();
    assert_eq!(end, End::Stopped);
    assert_eq!(end.reason(&limits), None);
}

#[test]
fn a_child_that_gives_nothing_ends() {
    let limits = limits(|limits| limits.quiet = Duration::from_secs(1));
    let (end, _) = probe("wait", &limits);
    assert_eq!(end, End::Quiet);
    assert_eq!(end.reason(&limits).unwrap(), "it did not move on for 1 s");
}

/// `grow-alone` leaves the watching to the parent, and `grow` watches itself too.
#[cfg(any(target_os = "linux", target_os = "macos", windows))]
#[test]
fn a_child_that_grows_is_ended() {
    for mode in ["grow-alone", "grow"] {
        let (end, lines) = probe(mode, &limits(|_| ()));
        // on Windows the job object can refuse the memory first, and the child fails by itself
        let refused = cfg!(windows) && matches!(end, End::Exit(code) if code != Some(0));
        assert!(matches!(end, End::TooBig(_)) || refused, "{mode}: {end:?}");
        assert!(lines.is_empty(), "{lines:?}");
    }
}

#[test]
fn a_child_within_its_limits_ends_by_itself() {
    let (end, lines) = probe("watched", &limits(|_| ()));
    assert_eq!(end, End::Exit(Some(0)));
    assert_eq!(lines, ["watched 7"]);
}

#[test]
fn a_child_ends_when_the_computer_has_little_memory() {
    let (end, _) = probe("wait", &limits(|limits| limits.machine = little));
    assert_eq!(end, End::LittleFree(3_000 * MB));
}

/// The first look sees 16 GB of free memory, and each later one 14 GB.
fn dropping() -> Option<Machine> {
    static LOOKED: AtomicBool = AtomicBool::new(false);
    let free = if LOOKED.swap(true, Ordering::Relaxed) { 14_000 * MB } else { 16_000 * MB };
    Some(Machine { total: 32_000 * MB, free })
}

#[test]
fn a_child_ends_when_free_memory_drops() {
    let limits = limits(|limits| limits.machine = dropping);
    let (end, _) = probe("wait", &limits);
    assert_eq!(end, End::Dropped(2_000 * MB));
    assert_eq!(end.reason(&limits).unwrap(), "the computer's free memory dropped by 2.0 GB");
}

#[test]
fn a_child_ends_after_its_time() {
    for mode in ["wait", "chatter"] {
        let (end, _) = probe(mode, &limits(|limits| limits.time = Duration::from_secs(1)));
        assert_eq!(end, End::TimeUp, "{mode}");
    }
}

/// A worker ends by itself when its input closes. The time ends between two looks at the child here, so an input that
/// closed at that moment would give an exit code.
#[test]
fn the_input_of_a_child_stays_open_until_its_time_is_up() {
    let (end, _) = probe("wait", &limits(|limits| limits.time = Duration::from_millis(150)));
    assert_eq!(end, End::TimeUp);
}
