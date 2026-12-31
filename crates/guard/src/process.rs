//! Measuring and ending processes.

/// Ends this process at once, without the driver's own cleaning up, which can wait for the card.
#[cfg(unix)]
pub fn end_now(code: i32) -> ! {
    signal_hook::low_level::exit(code)
}

/// Ends this process at once, without the driver's own cleaning up, which can wait for the card.
#[cfg(windows)]
pub fn end_now(code: i32) -> ! {
    let _ = winsafe::HPROCESS::GetCurrentProcess().TerminateProcess(code.unsigned_abs());
    std::process::abort()
}

/// The memory that the process `id` uses, in bytes. On a Mac it includes the memory of the graphics card, and on
/// Windows it is what the process has committed. `None` when there is no such process.
pub fn size(id: u32) -> Option<u64> {
    #[cfg(target_os = "macos")]
    {
        craft_appkit::process::memory_footprint(id)
    }
    #[cfg(windows)]
    {
        let process = winsafe::HPROCESS::OpenProcess(winsafe::co::PROCESS::QUERY_LIMITED_INFORMATION, false, id).ok()?;
        u64::try_from(process.GetProcessMemoryInfo().ok()?.PrivateUsage).ok()
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        craft_memory::held_by(id)
    }
}
