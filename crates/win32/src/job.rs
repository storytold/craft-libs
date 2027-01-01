//! A job object that holds a child process to a memory limit (`CreateJobObjectW`), for `craft-guard`.

use std::io;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::process::Child;
use std::ptr::{from_ref, null};

use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_JOB_MEMORY, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation, SetInformationJobObject,
};

/// A limit that Windows itself keeps: an allocation of the child above it fails. The child and the processes that it
/// starts end when this value goes away, also when this process ends without dropping it.
#[derive(Debug)]
pub struct MemoryJob {
    _job: OwnedHandle,
}

impl MemoryJob {
    /// Puts `child` in a new job whose processes can commit at most `bytes` of memory together. What the child did before
    /// this call is not held to the limit, and a process that it started before is not in the job.
    pub fn around(child: &Child, bytes: u64) -> io::Result<Self> {
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_JOB_MEMORY | JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        limits.JobMemoryLimit = usize::try_from(bytes).unwrap_or(usize::MAX);
        let size = u32::try_from(size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>()).map_err(io::Error::other)?;
        // SAFETY: a job without a name and with the usual access list needs no pointers.
        let job = unsafe { CreateJobObjectW(null(), null()) };
        if job.is_null() {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: the call above returned this open handle, and nothing else closes it.
        let job = unsafe { OwnedHandle::from_raw_handle(job) };
        // SAFETY: both handles are open during the calls, and `size` is the size of the structure behind the pointer.
        let done = unsafe {
            SetInformationJobObject(job.as_raw_handle(), JobObjectExtendedLimitInformation, from_ref(&limits).cast(), size) != 0
                && AssignProcessToJobObject(job.as_raw_handle(), child.as_raw_handle()) != 0
        };
        if done { Ok(Self { _job: job }) } else { Err(io::Error::last_os_error()) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::{Command, Stdio};

    #[test]
    fn a_child_ends_with_its_job() {
        let mut child = Command::new("cmd").args(["/d", "/c", "pause"]).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        // `pause` waits for as long as its input is open
        let _input = child.stdin.take();
        let mut output = child.stdout.take().unwrap();
        let job = MemoryJob::around(&child, 1 << 30).unwrap();
        assert!(child.try_wait().unwrap().is_none(), "the child must still wait");
        drop(job);
        // the output ends with the child
        io::copy(&mut output, &mut io::sink()).unwrap();
        child.wait().unwrap();
    }
}
