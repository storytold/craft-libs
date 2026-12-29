//! Measures the peak memory of a decode from the process's peak RSS (`VmHWM`, Linux only).

const CHILD: &str = "CRAFT_IMAGE_CODECS_PEAK_MEMORY_CHILD";
const DONE: &str = "peak memory probe completed";

/// Runs `measure` in a new process that runs only the test named `test` (`module::function`), because
/// nothing else may allocate meanwhile. That test calls this function and does nothing else.
pub fn isolated(test: &str, measure: impl FnOnce()) {
    if std::env::var_os(CHILD).is_some() {
        measure();
        println!("{DONE}");
        return;
    }
    let output = std::process::Command::new(std::env::current_exe().expect("image codec test executable"))
        .args(["--exact", test, "--nocapture", "--test-threads=1"])
        .env(CHILD, "1")
        .output()
        .expect("start isolated peak memory probe");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    // A stale filter can select zero tests and exit successfully.
    assert!(output.status.success() && stdout.lines().any(|line| line.ends_with(DONE)), "{stdout}\n{stderr}");
}

/// The result of `run` and how many bytes it raised peak RSS. Returns `None` if the peak cannot be
/// reset or read before `run`. Panics if the peak cannot be read afterward.
pub fn growth<T>(run: impl FnOnce() -> T) -> Option<(T, u64)> {
    // Writing 5 resets the peak RSS to the current RSS.
    std::fs::write("/proc/self/clear_refs", "5").ok()?;
    let before = peak_rss_bytes()?;
    let result = run();
    Some((result, peak_rss_bytes().expect("read peak RSS after measurement").saturating_sub(before)))
}

fn peak_rss_bytes() -> Option<u64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let line = status.lines().find(|l| l.starts_with("VmHWM:"))?;
    let kib: u64 = line.trim_start_matches("VmHWM:").trim().trim_end_matches("kB").trim().parse().ok()?;
    Some(kib * 1024)
}
