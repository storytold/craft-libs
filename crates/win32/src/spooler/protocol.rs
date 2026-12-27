//! The order of the spooler's calls, independent of the platform calls so failures can be injected.

use std::io;

/// The most bytes given to one write.
pub(crate) const CHUNK: usize = 1 << 20;

/// `ERROR_INSUFFICIENT_BUFFER`.
const INSUFFICIENT_BUFFER: i32 = 122;

/// How often a read is repeated with a larger buffer when the answer grows between the calls.
const READS: usize = 4;

/// An open document of the spooler.
pub(crate) trait Document {
    /// Starts the document's only page.
    fn start_page(&mut self) -> io::Result<()>;
    /// Writes the start of `data` and returns how many bytes the spooler took.
    fn write(&mut self, data: &[u8]) -> io::Result<usize>;
    /// Ends the page.
    fn end_page(&mut self) -> io::Result<()>;
    /// Ends the document, which schedules the job for printing.
    fn end_document(&mut self) -> io::Result<()>;
    /// Deletes the job's spool file.
    fn abort(&mut self);
}

/// Writes all of `data` to `document` and ends it. After a failure the document is aborted and never ended, since
/// ending it would print the part that was written.
pub(crate) fn send(document: &mut impl Document, data: &[u8]) -> io::Result<()> {
    let sent = write_all(document, data);
    if sent.is_err() {
        document.abort();
    }
    sent
}

fn write_all(document: &mut impl Document, mut data: &[u8]) -> io::Result<()> {
    document.start_page()?;
    while !data.is_empty() {
        let written = document.write(&data[..data.len().min(CHUNK)])?;
        if written == 0 {
            return Err(io::Error::new(io::ErrorKind::WriteZero, "the spooler accepted no bytes"));
        }
        data = data.get(written..).ok_or_else(|| io::Error::other("the spooler reported more bytes than it was given"))?;
    }
    document.end_page()?;
    document.end_document()
}

/// Reads an answer of variable size. `read` gets a buffer and a place for the byte count it needs, and fails with
/// `ERROR_INSUFFICIENT_BUFFER` when the buffer is too small. The buffer is made of `u64` so that it is aligned for the
/// structures the spooler writes at its start. An answer that needs no buffer comes back empty.
pub(crate) fn read_sized(mut read: impl FnMut(&mut [u64], &mut u32) -> io::Result<()>) -> io::Result<Vec<u64>> {
    let mut buffer = Vec::new();
    for _ in 0..READS {
        let mut needed = 0;
        match read(&mut buffer, &mut needed) {
            Ok(()) => return Ok(buffer),
            Err(error) if error.raw_os_error() != Some(INSUFFICIENT_BUFFER) => return Err(error),
            Err(error) => {
                let words = (needed as usize).div_ceil(size_of::<u64>());
                if words <= buffer.len() {
                    return Err(error);
                }
                buffer = vec![0; words];
            }
        }
    }
    Err(io::Error::other("the spooler's answer kept growing while it was read"))
}
