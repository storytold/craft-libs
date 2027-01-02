//! The processor that Windows itself runs on.

use std::ffi::c_void;
use std::mem::transmute;
use std::sync::LazyLock;

use windows_sys::Win32::System::Threading::GetCurrentProcess;
use winsafe as w;

/// `IsWow64Process2` (kernel32, Windows 10 1511 and later).
type IsWow64Process2 = unsafe extern "system" fn(process: *mut c_void, process_machine: *mut u16, native_machine: *mut u16) -> i32;

/// Looked up at run time: a static import of a function the system lacks stops the exe from loading at all.
static IS_WOW64_PROCESS_2: LazyLock<Option<IsWow64Process2>> = LazyLock::new(|| {
    let kernel32 = w::HINSTANCE::GetModuleHandle(Some("kernel32.dll")).ok()?;
    let found = kernel32.GetProcAddress("IsWow64Process2").ok()?;
    // SAFETY: the address is kernel32's `IsWow64Process2`, whose signature is `IsWow64Process2`; every process keeps
    // kernel32 loaded.
    Some(unsafe { transmute::<*const c_void, IsWow64Process2>(found) })
});

/// Whether Windows runs on an Arm64 processor, also when it translates this process. `None` when the system cannot
/// tell; a Windows without the function has no Arm64 version.
pub fn is_arm64() -> Option<bool> {
    /// `IMAGE_FILE_MACHINE_ARM64`.
    const ARM64: u16 = 0xAA64;
    let Some(is_wow64_process_2) = *IS_WOW64_PROCESS_2 else { return Some(false) };
    let (mut process, mut native) = (0, 0);
    // SAFETY: the pseudo handle of this process is always valid, and both results are live locals.
    let done = unsafe { is_wow64_process_2(GetCurrentProcess(), &mut process, &mut native) };
    (done != 0).then_some(native == ARM64)
}

#[cfg(test)]
mod tests {
    #[test]
    fn windows_tells_its_processor() {
        let arm64 = super::is_arm64();
        assert!(arm64.is_some());
        // An Arm64 build runs on nothing else.
        assert!(!cfg!(target_arch = "aarch64") || arm64 == Some(true));
    }
}
