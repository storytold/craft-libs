//! Counts how far a call raises the peak of the memory that the process has allocated (Linux only), for
//! tests that keep a decoder within a memory limit.
//!
//! Install [`PeakAlloc`] in the test binary, call [`isolated`] from the test, and [`growth`] inside its
//! closure:
//!
//! ```no_run
//! use craft_testkit::peak_memory::{self, PeakAlloc};
//!
//! #[global_allocator]
//! static ALLOCATOR: PeakAlloc = PeakAlloc;
//!
//! // The body of the test `tests::a_large_file_stays_small`.
//! peak_memory::isolated("tests::a_large_file_stays_small", || {
//!     let (data, grown) = peak_memory::growth(|| vec![1_u8; 1 << 20]);
//!     assert!(grown < 2 << 20, "{} bytes raised the peak by {grown}", data.len());
//! });
//! ```
//!
//! The count is the bytes that the code asked for. The resident memory of the process is not used: how
//! much of an allocation is resident depends on the C library, and the kernel's figure for it can be
//! wrong by several MiB on a machine with many processors.

use std::io::Write;
use std::process::Command;

/// The allocator that [`growth`] reads. It counts a reallocation as a new buffer beside the old one,
/// which is what it takes when the buffer cannot grow in place.
pub use peak_alloc::PeakAlloc;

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
    // Not `eprint!`, which the test harness captures: what the child reports stays visible.
    let _ = std::io::stderr().write_all(&output.stderr);
    // A name that no test has selects zero tests, and the process exits successfully.
    assert!(output.status.success() && stdout.lines().any(|line| line.ends_with(DONE)), "the peak memory probe of {test} failed:\n{stdout}");
}

/// The result of `run` and how many bytes it raised the peak of the allocated memory above what was
/// allocated before it. Every thread of the process counts, and the thread of the test harness can add
/// a few hundred bytes.
///
/// `run` must not call `growth` because that resets the peak.
///
/// # Panics
///
/// Fails the calling test when [`PeakAlloc`] is not the global allocator of the test binary, because
/// nothing is counted then.
pub fn growth<T>(run: impl FnOnce() -> T) -> (T, u64) {
    let before = PeakAlloc.current_usage();
    // The test harness holds memory while it runs a test.
    assert!(before > 0, "the test binary does not install `PeakAlloc` as its global allocator");
    PeakAlloc.reset_peak_usage();
    let result = run();
    (result, PeakAlloc.peak_usage().saturating_sub(before) as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[global_allocator]
    static ALLOCATOR: PeakAlloc = PeakAlloc;

    /// More than the thread of the test harness allocates during a measurement.
    const HARNESS: usize = 4 << 10;

    #[test]
    fn growth_counts_memory_that_was_freed_again() {
        isolated("peak_memory::tests::growth_counts_memory_that_was_freed_again", || {
            const BYTES: usize = 64 << 20;
            let (len, grown) = growth(|| std::hint::black_box(vec![1_u8; BYTES]).len());
            assert_eq!(len, BYTES);
            assert!((BYTES as u64..(BYTES + HARNESS) as u64).contains(&grown), "{BYTES} bytes raised the peak by {grown}");
            let ((), idle) = growth(|| ());
            assert!(idle < HARNESS as u64, "an earlier peak was counted: {idle}");
        });
    }

    #[test]
    fn growth_counts_the_old_and_the_new_buffer_of_a_reallocation() {
        isolated("peak_memory::tests::growth_counts_the_old_and_the_new_buffer_of_a_reallocation", || {
            const BYTES: usize = 1 << 20;
            let (_, grown) = growth(|| {
                let mut data = vec![1_u8; BYTES];
                data.reserve_exact(BYTES);
                std::hint::black_box(data)
            });
            assert!((3 * BYTES as u64..(3 * BYTES + HARNESS) as u64).contains(&grown), "the two buffers raised the peak by {grown}");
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
