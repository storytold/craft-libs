//! The memory of a process (`proc_pid_rusage`), for `craft-guard`.

use std::mem::MaybeUninit;

/// The memory footprint of the process `id`, in bytes: what Activity Monitor shows as its memory. The memory that the
/// process has on the graphics card counts on a Mac where the card shares the computer's memory, and the resident size of
/// `craft_memory::held_by` leaves it out. `None` when there is no such process or this user may not look at it.
pub fn memory_footprint(id: u32) -> Option<u64> {
    let id = i32::try_from(id).ok()?;
    let mut usage = MaybeUninit::<libc::rusage_info_v2>::zeroed();
    // SAFETY: the buffer has the type that `RUSAGE_INFO_V2` asks for, and lives during the call.
    let answer = unsafe { libc::proc_pid_rusage(id, libc::RUSAGE_INFO_V2, usage.as_mut_ptr().cast()) };
    if answer != 0 {
        return None;
    }
    // SAFETY: the call succeeded and filled the buffer. All bits zero are a valid value too.
    Some(unsafe { usage.assume_init() }.ri_phys_footprint)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_process_has_a_footprint_and_a_missing_one_has_none() {
        assert!(memory_footprint(std::process::id()).unwrap() > 256 << 10);
        assert_eq!(memory_footprint(i32::MAX.unsigned_abs()), None);
        assert_eq!(memory_footprint(u32::MAX), None);
    }
}
