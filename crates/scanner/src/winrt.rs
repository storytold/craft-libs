//! The Windows Runtime on threads that browse or watch scanners. Windows asks every thread that uses Windows Runtime objects
//! to initialize the runtime first, and to balance each successful initialization with an uninitialization on the
//! same thread. Discovery respects the caller's existing apartment.

use std::marker::PhantomData;

use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize};

/// The Windows Runtime, initialized on this thread in the multithreaded apartment while the guard lives. It cannot
/// leave the thread, so it is uninitialized where it was initialized.
pub(crate) struct WinRtThread {
    _this_thread: PhantomData<*const ()>,
}

impl WinRtThread {
    /// Initialize the runtime on this thread, or say why Windows would not (such as `E_OUTOFMEMORY`): the thread
    /// then must not use Windows Runtime objects, and nothing is to be undone.
    pub(crate) fn enter() -> windows::core::Result<Self> {
        // SAFETY: `RoInitialize` takes no pointers. A success, `S_FALSE` included, is balanced by the one
        // `RoUninitialize` in `Drop`, which runs on this thread because the guard is neither `Send` nor `Sync`.
        #[allow(unsafe_code)]
        unsafe { RoInitialize(RO_INIT_MULTITHREADED) }?;
        Ok(Self { _this_thread: PhantomData })
    }
}

impl Drop for WinRtThread {
    fn drop(&mut self) {
        // SAFETY: balances this guard's successful `RoInitialize`, on the same thread, once: a guard exists only
        // after one.
        #[allow(unsafe_code)]
        unsafe {
            RoUninitialize()
        };
    }
}

/// Whether this thread is in the multithreaded apartment because it joined it itself, rather than implicitly
/// (`APTTYPEQUALIFIER_IMPLICIT_MTA`) or not at all.
#[cfg(test)]
pub(crate) fn joined_the_multithreaded_apartment() -> bool {
    use windows::Win32::System::Com::{APTTYPE, APTTYPE_MTA, APTTYPEQUALIFIER, APTTYPEQUALIFIER_NONE, CoGetApartmentType};
    let (mut kind, mut qualifier) = (APTTYPE::default(), APTTYPEQUALIFIER::default());
    // SAFETY: both pointers are to live locals of the types the call writes.
    #[allow(unsafe_code)]
    let read = unsafe { CoGetApartmentType(&raw mut kind, &raw mut qualifier) };
    read.is_ok() && kind == APTTYPE_MTA && qualifier == APTTYPEQUALIFIER_NONE
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_thread_joins_the_runtime_only_while_its_guard_lives() {
        std::thread::spawn(|| {
            let outer = WinRtThread::enter().expect("a fresh thread initializes the runtime");
            assert!(joined_the_multithreaded_apartment());
            // A nested guard is balanced on its own, and leaves the outer one in place.
            drop(WinRtThread::enter().expect("a nested initialization succeeds"));
            assert!(joined_the_multithreaded_apartment());
            drop(outer);
            assert!(!joined_the_multithreaded_apartment(), "the thread was left initialized");
        })
        .join()
        .unwrap();
    }
}
