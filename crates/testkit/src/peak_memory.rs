//! Measures how far a call raises the peak memory of the process (`VmHWM`, Linux only), for tests that
//! keep a decoder within a memory limit.
//!
//! Call [`isolated`] from the test, and [`growth`] inside its closure:
//!
//! ```no_run
//! use craft_testkit::peak_memory;
//!
//! // The body of the test `tests::a_large_file_stays_small`.
//! peak_memory::isolated("tests::a_large_file_stays_small", || {
//!     let Some((data, grown)) = peak_memory::growth(|| vec![1_u8; 1 << 20]) else { return };
//!     assert!(grown < 2 << 20, "{} bytes raised the peak by {grown}", data.len());
//! });
//! ```

use std::io::Write;
use std::process::Command;

use crate::skip::{REQUIRED_VAR, skip};

const CHILD: &str = "CRAFT_TESTKIT_PEAK_MEMORY_CHILD";
const DONE: &str = "peak memory probe completed";

/// Runs `measure` in a new process that runs only the test named `test`, because nothing else may
/// allocate meanwhile. That test calls this function and does nothing else.
///
/// `test` is the name the test harness lists: the path of the test's module inside its crate, then the
/// function, such as `jxl::tests::a_tile_stays_small`.
///
/// `measure` must be a closure written in the calling test. If two tests pass the same function,
/// `isolated` cannot tell them apart when one names the other.
///
/// # Panics
///
/// Fails the calling test when the process cannot be started, when it fails, and when it ends without
/// running `measure`, which is what happens when `test` is the name of no test or of another test. Also
/// fails it when the variable that marks the new process is already set to something else.
#[allow(clippy::panic)]
pub fn isolated<F: FnOnce()>(test: &str, measure: F) {
    // The same in both processes, and different for each closure that measures.
    let probe = std::any::type_name::<F>();
    if let Some(marked) = std::env::var_os(CHILD) {
        assert!(marked == *probe, "{CHILD} is {marked:?}, and this test measures {probe}");
        measure();
        println!("{DONE}");
        return;
    }
    let output = std::env::current_exe()
        .and_then(|exe| Command::new(exe).args(["--exact", test, "--include-ignored", "--nocapture", "--test-threads=1"]).env(CHILD, probe).output())
        .unwrap_or_else(|error| panic!("cannot start the peak memory probe of {test}: {error}"));
    let stdout = String::from_utf8_lossy(&output.stdout);
    // Not `eprint!`, which the test harness captures: a `SKIPPED:` line of the child stays visible.
    let _ = std::io::stderr().write_all(&output.stderr);
    // A name that no test has selects zero tests, and the process exits successfully.
    assert!(output.status.success() && stdout.lines().any(|line| line.ends_with(DONE)), "the peak memory probe of {test} failed:\n{stdout}");
}

/// The result of `run` and how many bytes it raised the peak RSS above the RSS before it. When the
/// kernel does not let the process reset or read its peak, this prints a `SKIPPED:` line and returns
/// `None` without calling `run`.
///
/// `run` must not call `growth` because that resets the peak.
///
/// # Panics
///
/// Fails the calling test when the peak cannot be read after `run`, and instead of skipping when
/// [`REQUIRED_VAR`] is anything but unset or empty (see [`skip`](crate::skip)).
#[allow(clippy::panic)]
pub fn growth<T>(run: impl FnOnce() -> T) -> Option<(T, u64)> {
    // Writing 5 resets the peak RSS to the current RSS.
    let reset = std::fs::write("/proc/self/clear_refs", "5").ok();
    let Some(before) = reset.and_then(|()| peak_rss_bytes()) else {
        skip("the peak RSS of the process cannot be reset and read", REQUIRED_VAR);
        return None;
    };
    let result = run();
    let Some(after) = peak_rss_bytes() else { panic!("the peak RSS cannot be read after the measured call") };
    Some((result, after.saturating_sub(before)))
}

fn peak_rss_bytes() -> Option<u64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let line = status.lines().find(|l| l.starts_with("VmHWM:"))?;
    let kib: u64 = line.trim_start_matches("VmHWM:").trim().trim_end_matches("kB").trim().parse().ok()?;
    Some(kib * 1024)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn growth_counts_memory_that_was_freed_again() {
        isolated("peak_memory::tests::growth_counts_memory_that_was_freed_again", || {
            const BYTES: usize = 64 << 20;
            let Some((len, grown)) = growth(|| std::hint::black_box(vec![1_u8; BYTES]).len()) else { return };
            assert!(grown >= len as u64 / 2, "{len} bytes raised the peak by {grown}");
            let Some(((), idle)) = growth(|| ()) else { return };
            assert!(idle < BYTES as u64 / 4, "an earlier peak was counted: {idle}");
        });
    }

    #[test]
    #[should_panic(expected = "0 passed")]
    fn a_name_that_no_test_has_fails() {
        isolated("peak_memory::tests::no_such_test", || {});
    }

    #[test]
    #[should_panic(expected = "1 failed")]
    fn the_name_of_another_test_fails() {
        isolated("peak_memory::tests::growth_counts_memory_that_was_freed_again", || {});
    }

    #[test]
    #[should_panic(expected = "the peak memory probe of")]
    fn a_process_that_fails_after_the_measurement_fails_the_test() {
        isolated("peak_memory::tests::a_process_that_fails_after_the_measurement_fails_the_test", || {
            println!("{DONE}");
            std::process::exit(3);
        });
    }
}
