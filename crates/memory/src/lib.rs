//! The memory a program can still take ([`available`]), the memory it holds ([`held`], and
//! [`held_beyond_available`] for a sum with the first), the memory another process holds
//! ([`held_by`]) and the memory of the computer ([`installed`]), in bytes, on Linux, macOS and
//! Windows. All are `None` on other systems, the web among them, and when the system gives no
//! reading.

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

/// Physical memory, in bytes, that a program can take without the memory of other programs being
/// compressed or swapped out. 0 is a reading: nothing is left.
///
/// - Linux: `MemAvailable` in `/proc/meminfo`. The limits of the process's cgroup are not applied.
/// - macOS: the installed memory less the "Memory Used" of
///   [Activity Monitor](https://support.apple.com/guide/activity-monitor/view-memory-usage-actmntr1004/mac)
///   (app, wired and compressed memory). Cached files and purgeable memory count as available. The
///   memory that programs use counts as used, also the part that the system could compress.
/// - Windows: `ullAvailPhys` of
///   [`GlobalMemoryStatusEx`](https://learn.microsoft.com/en-us/windows/win32/api/sysinfoapi/ns-sysinfoapi-memorystatusex),
///   the memory that can be reused at once without writing its contents to disk first, and no more
///   than `ullAvailPageFile`, the memory that this process can still commit. An allocation past the
///   second figure fails while physical memory is free. The limits of a job object are not applied.
pub fn available() -> Option<u64> {
    #[cfg(target_os = "linux")]
    {
        kibibytes(&proc_text("/proc/meminfo")?, "MemAvailable:")
    }
    #[cfg(target_os = "macos")]
    {
        // `available_memory` counts the active pages of every program, which are in use.
        with_system(|system| {
            system.refresh_memory_specifics(sysinfo::MemoryRefreshKind::nothing().with_ram());
            total_less_used(system.total_memory(), system.used_memory())
        })
    }
    #[cfg(windows)]
    {
        winsafe::GlobalMemoryStatusEx().ok().map(|status| within_commit(status.ullAvailPhys, status.ullAvailPageFile))
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    {
        None
    }
}

/// Physical memory, in bytes, that this process holds: `VmRSS` in `/proc/self/status` on Linux, the
/// resident size on macOS, and the working set on Windows. On Linux and macOS a part of it can count
/// in [`available`] too: for the sum of both, use [`held_beyond_available`].
pub fn held() -> Option<u64> {
    #[cfg(target_os = "linux")]
    {
        kibibytes(&proc_text("/proc/self/status")?, "VmRSS:")
    }
    #[cfg(target_os = "macos")]
    {
        held_by(std::process::id())
    }
    #[cfg(windows)]
    {
        let counters = winsafe::HPROCESS::GetCurrentProcess().GetProcessMemoryInfo().ok()?;
        u64::try_from(counters.WorkingSetSize).ok()
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    {
        None
    }
}

/// Physical memory, in bytes, that the process `id` holds, by the measure of [`held`]. `None` also
/// when there is no such process, when it has ended, and when this user may not look at it.
pub fn held_by(id: u32) -> Option<u64> {
    #[cfg(target_os = "linux")]
    {
        kibibytes(&proc_text(&format!("/proc/{id}/status"))?, "VmRSS:")
    }
    #[cfg(target_os = "macos")]
    {
        use sysinfo::{ProcessRefreshKind, ProcessesToUpdate};
        let pid = sysinfo::Pid::from_u32(id);
        with_system(|system| {
            system.refresh_processes_specifics(ProcessesToUpdate::Some(&[pid]), true, ProcessRefreshKind::nothing().with_memory());
            // The figure is 0 until a call succeeds.
            Some(system.process(pid)?.memory()).filter(|&bytes| bytes > 0)
        })
    }
    #[cfg(windows)]
    {
        let process = winsafe::HPROCESS::OpenProcess(winsafe::co::PROCESS::QUERY_LIMITED_INFORMATION, false, id).ok()?;
        u64::try_from(process.GetProcessMemoryInfo().ok()?.WorkingSetSize).ok()
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    {
        let _ = id;
        None
    }
}

/// The physical memory of the computer, in bytes: `MemTotal` in `/proc/meminfo` on Linux, `hw.memsize`
/// on macOS, and `ullTotalPhys` of `GlobalMemoryStatusEx` on Windows.
pub fn installed() -> Option<u64> {
    #[cfg(target_os = "linux")]
    {
        kibibytes(&proc_text("/proc/meminfo")?, "MemTotal:")
    }
    #[cfg(target_os = "macos")]
    {
        with_system(|system| {
            system.refresh_memory_specifics(sysinfo::MemoryRefreshKind::nothing().with_ram());
            Some(system.total_memory()).filter(|&bytes| bytes > 0)
        })
    }
    #[cfg(windows)]
    {
        winsafe::GlobalMemoryStatusEx().ok().map(|status| status.ullTotalPhys)
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    {
        None
    }
}

/// The part of [`held`] to add to [`available`] for the physical memory that this process could have
/// in all.
///
/// - Linux: `RssAnon` and `RssShmem` in `/proc/self/status`. The pages of files that the process has
///   mapped (`RssFile`, its program and libraries among them) are page cache, which `MemAvailable`
///   [counts already](https://docs.kernel.org/filesystems/proc.html), so the sum counts them once.
///   It leaves out the few that `MemAvailable` does not count, such as locked ones: it is rather
///   too low than too high. `None` where the system does not give these lines.
/// - macOS: the resident size, as in [`held`]. The mapped file pages in it are not told apart, so
///   the sum counts them twice.
/// - Windows: the working set, as in [`held`]. `ullAvailPhys` does not count its pages.
pub fn held_beyond_available() -> Option<u64> {
    #[cfg(target_os = "linux")]
    {
        without_files(&proc_text("/proc/self/status")?)
    }
    #[cfg(not(target_os = "linux"))]
    {
        held()
    }
}

/// The text of a file in `/proc`. The name of a process in it can have any bytes.
#[cfg(target_os = "linux")]
fn proc_text(path: &str) -> Option<String> {
    Some(String::from_utf8_lossy(&std::fs::read(path).ok()?).into_owned())
}

/// The resident memory without the pages of mapped files, from the text of `/proc/self/status`.
#[cfg(any(target_os = "linux", test))]
fn without_files(status: &str) -> Option<u64> {
    kibibytes(status, "RssAnon:")?.checked_add(kibibytes(status, "RssShmem:")?)
}

/// Runs `read` with the one reader of this process. Each new `System` takes a reference to the host's
/// Mach port and does not release it, so a program that samples its memory keeps one. `sysinfo`
/// does not report a failed call, and the figures stay as they were: 0 when no call has succeeded,
/// which the callers read as no figure. The memory call
/// ([`host_statistics64`](https://github.com/apple-oss-distributions/xnu/blob/main/osfmk/kern/host.c))
/// fails only for a null port or a wrong count, and both stay the same for one reader, so it does
/// not start to fail after a success.
#[cfg(target_os = "macos")]
fn with_system<T>(read: impl FnOnce(&mut sysinfo::System) -> T) -> T {
    use std::sync::{LazyLock, Mutex, PoisonError};
    static SYSTEM: LazyLock<Mutex<sysinfo::System>> = LazyLock::new(|| Mutex::new(sysinfo::System::new()));
    read(&mut SYSTEM.lock().unwrap_or_else(PoisonError::into_inner))
}

/// The memory not in use, from the installed and the used memory. `None` when either is 0, as it
/// is until a call succeeds, or when more is used than installed.
#[cfg(any(target_os = "macos", test))]
fn total_less_used(total: u64, used: u64) -> Option<u64> {
    if total == 0 || used == 0 { None } else { total.checked_sub(used) }
}

/// The part of the free `physical` memory that the process can still commit.
#[cfg(any(windows, test))]
fn within_commit(physical: u64, commit: u64) -> u64 {
    physical.min(commit)
}

/// The bytes of the `key` line of a `/proc` file (`VmRSS:     1234 kB`).
#[cfg(any(target_os = "linux", test))]
fn kibibytes(text: &str, key: &str) -> Option<u64> {
    let mut words = text.lines().find_map(|line| line.strip_prefix(key))?.split_whitespace();
    let count: u64 = words.next()?.parse().ok()?;
    if words.next() == Some("kB") { count.checked_mul(1024) } else { None }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_memory_not_in_use_needs_both_figures() {
        assert_eq!(total_less_used(16 << 30, 6 << 30), Some(10 << 30));
        assert_eq!(total_less_used(16 << 30, 16 << 30), Some(0), "all of it in use is a reading");
        assert_eq!(total_less_used(16 << 30, 0), None, "a failed call leaves the used figure at 0");
        assert_eq!(total_less_used(0, 1 << 30), None, "a failed call leaves the total at 0");
        assert_eq!(total_less_used(1 << 30, 2 << 30), None, "more used than installed");
    }

    #[test]
    fn free_physical_memory_past_the_commit_limit_is_not_available() {
        assert_eq!(within_commit(8 << 30, 20 << 30), 8 << 30);
        assert_eq!(within_commit(8 << 30, 2 << 30), 2 << 30);
        assert_eq!(within_commit(8 << 30, 0), 0);
    }

    #[test]
    fn a_proc_line_is_read_in_kibibytes() {
        let status = "VmHWM:\t    4096 kB\nVmRSS:\t    2048 kB\nVmSwap:\t       0 kB\n";
        assert_eq!(kibibytes(status, "VmRSS:"), Some(2 << 20));
        assert_eq!(kibibytes(status, "VmSwap:"), Some(0), "0 is a reading");
        assert_eq!(kibibytes(status, "MemAvailable:"), None);
        for damaged in ["VmRSS:", "VmRSS: lots kB", "VmRSS: 2048", "VmRSS: 2048 MB", "VmRSS: 18446744073709551615 kB"] {
            assert_eq!(kibibytes(damaged, "VmRSS:"), None, "{damaged:?}");
        }
    }

    #[test]
    fn mapped_files_are_not_memory_beyond_what_is_available() {
        let status = "VmRSS:\t    2048 kB\nRssAnon:\t    1024 kB\nRssFile:\t     768 kB\nRssShmem:\t     256 kB\n";
        assert_eq!(without_files(status), Some(1280 << 10));
        assert_eq!(without_files("VmRSS:\t    2048 kB\n"), None, "without the lines, the overlap is not known");
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn a_process_whose_name_is_no_text_has_figures() {
        std::fs::write("/proc/self/comm", b"\xff").unwrap();
        let status = std::fs::read("/proc/self/status").unwrap();
        assert!(status.starts_with(b"Name:\t\xff\n"), "the test needs a name that is not UTF-8");
        assert!(held().is_some() && held_by(std::process::id()).is_some() && held_beyond_available().is_some());
    }

    /// Memory that the program fills itself is in the figure. The kernel can report it a little
    /// late, so half of it is enough.
    #[test]
    #[cfg(target_os = "linux")]
    fn memory_this_program_fills_is_held_beyond_what_is_available() {
        let filled = std::hint::black_box(vec![1_u8; 128 << 20]);
        let beyond = held_beyond_available().unwrap();
        assert!(beyond > 64 << 20, "{beyond} with {} filled", filled.len());
    }

    /// The figures are read on the three desktop systems. A wrong unit fails the bounds: this
    /// process holds more than 256 KiB and less than the installed memory.
    #[test]
    #[cfg(any(target_os = "linux", target_os = "macos", windows))]
    fn this_system_gives_its_figures() {
        let (available, installed) = (available().unwrap(), installed().unwrap());
        for held in [held().unwrap(), held_by(std::process::id()).unwrap()] {
            assert!(held > 256 << 10 && held < installed, "{held} held of {installed}");
        }
        assert!(available < installed, "{available} available of {installed}");
        assert_eq!(held_by(u32::MAX), None, "there is no such process");
    }
}
