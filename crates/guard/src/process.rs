//! Measuring and ending processes.

/// Ends this process at once, without the driver's own cleaning up, which can wait for the card.
#[cfg(unix)]
pub fn end_now(code: i32) -> ! {
    // SAFETY: `_exit` takes any number, touches no memory of this program and does not return.
    unsafe { libc::_exit(code) }
}

#[cfg(windows)]
pub fn end_now(code: i32) -> ! {
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, TerminateProcess};
    // SAFETY: the handle of the current process is always valid.
    unsafe { TerminateProcess(GetCurrentProcess(), code.unsigned_abs()) };
    std::process::abort()
}

/// The memory that the process `id` uses, in bytes. On a Mac it includes the memory of the graphics card.
#[cfg(target_os = "macos")]
pub fn size(id: u32) -> Option<u64> {
    let mut usage = std::mem::MaybeUninit::<libc::rusage_info_v2>::zeroed();
    let id = i32::try_from(id).ok()?;
    // SAFETY: the buffer has the type that `RUSAGE_INFO_V2` asks for, and lives during the call.
    let answer = unsafe { libc::proc_pid_rusage(id, libc::RUSAGE_INFO_V2, usage.as_mut_ptr().cast()) };
    // SAFETY: the call succeeded and filled the buffer. All bits zero are valid too.
    (answer == 0).then(|| unsafe { usage.assume_init() }.ri_phys_footprint)
}

/// The memory that the process `id` uses, in bytes.
#[cfg(windows)]
pub fn size(id: u32) -> Option<u64> {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::ProcessStatus::{
        K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
    };
    use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};

    let mut counters = PROCESS_MEMORY_COUNTERS_EX::default();
    let bytes = u32::try_from(size_of::<PROCESS_MEMORY_COUNTERS_EX>()).ok()?;
    let into = std::ptr::from_mut(&mut counters).cast::<PROCESS_MEMORY_COUNTERS>();
    // SAFETY: the handle is checked before use and closed once, and `bytes` is the size of the buffer.
    let filled = unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, id);
        if process.is_null() {
            return None;
        }
        let filled = K32GetProcessMemoryInfo(process, into, bytes);
        CloseHandle(process);
        filled
    };
    (filled != 0).then_some(counters.PrivateUsage as u64)
}

/// The memory that the process `id` uses, in bytes.
#[cfg(not(any(target_os = "macos", windows)))]
pub fn size(id: u32) -> Option<u64> {
    let id = sysinfo::Pid::from_u32(id);
    let mut system = sysinfo::System::new().ok()?;
    system.refresh_processes(sysinfo::ProcessesToUpdate::Some(&[id]), false);
    system.process(id).map(sysinfo::Process::memory)
}

/// A limit that Windows itself keeps: an allocation above it fails, and the child ends with its parent.
#[cfg(windows)]
pub struct Job(windows_sys::Win32::Foundation::HANDLE);

#[cfg(windows)]
impl Job {
    pub fn around(child: &std::process::Child, bytes: u64) -> std::io::Result<Self> {
        use std::os::windows::io::AsRawHandle as _;
        use windows_sys::Win32::System::JobObjects::{
            AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_JOB_MEMORY,
            JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
            JobObjectExtendedLimitInformation, SetInformationJobObject,
        };

        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_JOB_MEMORY | JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        limits.JobMemoryLimit = usize::try_from(bytes).unwrap_or(usize::MAX);
        let size = u32::try_from(size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>()).map_err(std::io::Error::other)?;
        // SAFETY: a job without a name and with the usual rights needs no pointers.
        let job = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
        if job.is_null() {
            return Err(std::io::Error::last_os_error());
        }
        // from here on the handle is closed when `job` goes away
        let job = Self(job);
        // SAFETY: both handles are open, and `size` is the size of the structure behind the pointer.
        let done = unsafe {
            SetInformationJobObject(job.0, JobObjectExtendedLimitInformation, std::ptr::from_ref(&limits).cast(), size)
                != 0
                && AssignProcessToJobObject(job.0, child.as_raw_handle()) != 0
        };
        if done { Ok(job) } else { Err(std::io::Error::last_os_error()) }
    }
}

#[cfg(windows)]
impl Drop for Job {
    fn drop(&mut self) {
        // SAFETY: the handle was opened by `around` and is closed only here.
        unsafe { windows_sys::Win32::Foundation::CloseHandle(self.0) };
    }
}
