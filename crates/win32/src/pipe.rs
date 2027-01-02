//! Whether the other end of a pipe is open (`PeekNamedPipe`), for `craft-ipc`'s connections.

use std::os::windows::io::{AsHandle, AsRawHandle};
use std::ptr::null_mut;

use windows_sys::Win32::System::Pipes::PeekNamedPipe;

/// Whether `pipe`, an end that can read, is open at its other end or still holds bytes to read.
///
/// A read of an empty nonblocking pipe and a read of a closed one can both come back as "no bytes". The process id of
/// the other end (`GetNamedPipeClientProcessId`) does not tell them apart: Windows gives it after that end has closed.
pub fn is_open(pipe: &impl AsHandle) -> bool {
    let pipe = pipe.as_handle();
    // SAFETY: `pipe` borrows an open handle, so it is valid during the call. No buffer is given, with a length of 0, and
    // Windows allows each of the three results to be null, so the call writes to no memory of this process.
    unsafe { PeekNamedPipe(pipe.as_raw_handle(), null_mut(), 0, null_mut(), null_mut(), null_mut()) != 0 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    #[test]
    fn a_pipe_is_open_until_its_other_end_closes_and_its_bytes_are_read() {
        let (mut reads, mut writes) = std::io::pipe().unwrap();
        assert!(is_open(&reads), "an empty pipe");
        writes.write_all(b"last").unwrap();
        drop(writes);
        assert!(is_open(&reads), "bytes wait to be read");
        reads.read_exact(&mut [0; 4]).unwrap();
        assert!(!is_open(&reads), "closed and empty");
    }
}
