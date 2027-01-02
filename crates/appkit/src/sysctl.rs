//! Values of the kernel (`sysctlbyname`), read in this process without the `sysctl` program.

use std::ffi::{CStr, c_void};

/// The longest text read, in bytes.
const MAX_TEXT: usize = 1024;

/// The text value `name`, such as `hw.model`. `None` when the kernel does not have it or it is longer than 1 KiB.
pub fn text(name: &CStr) -> Option<String> {
    let mut buffer = [0u8; MAX_TEXT];
    let length = read(name, &mut buffer)?;
    let value = CStr::from_bytes_until_nul(buffer.get(..length)?).ok()?;
    Some(value.to_string_lossy().into_owned())
}

/// The 32-bit number `name`, such as `kern.hv_vmm_present`. `None` when the kernel does not have it or it has another size.
pub fn number(name: &CStr) -> Option<i32> {
    let mut buffer = [0u8; size_of::<i32>()];
    let length = read(name, &mut buffer)?;
    (length == buffer.len()).then(|| i32::from_ne_bytes(buffer))
}

/// Writes the value `name` into `buffer` and returns its length.
fn read(name: &CStr, buffer: &mut [u8]) -> Option<usize> {
    let mut length = buffer.len();
    // SAFETY: `name` ends with a NUL, `buffer` has `length` writable bytes, and `length` is a live local that the kernel sets
    // to the number of bytes it wrote. A null new value of size 0 changes nothing.
    let result = unsafe { libc::sysctlbyname(name.as_ptr(), buffer.as_mut_ptr().cast::<c_void>(), &mut length, std::ptr::null_mut(), 0) };
    (result == 0).then_some(length)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_kernel_gives_texts_and_numbers_of_their_own_size_only() {
        assert!(text(c"hw.model").is_some_and(|model| !model.is_empty()));
        assert!(number(c"hw.ncpu").is_some_and(|count| count > 0));
        assert_eq!(text(c"craft.no.such.value"), None);
        // 64 bits do not fit into the number.
        assert_eq!(number(c"hw.memsize"), None);
    }
}
