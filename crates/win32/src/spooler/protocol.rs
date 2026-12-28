//! The order of the spooler's calls, independent of the platform calls so failures can be injected.

use std::io;

/// The most bytes given to one write.
pub(crate) const CHUNK: usize = 1 << 20;

/// `ERROR_INSUFFICIENT_BUFFER`.
const INSUFFICIENT_BUFFER: i32 = 122;

/// The most calls to read an answer.
const READS: usize = 4;

/// The largest answer in bytes.
const MAX_ANSWER: u32 = 16 * 1024 * 1024;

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
    fn abort(&mut self) -> io::Result<()>;
}

/// The first error and whether the abort succeeded.
#[derive(Debug)]
pub(crate) struct Failure {
    pub(crate) error: io::Error,
    pub(crate) aborted: bool,
}

/// Writes all of `data` to `document` and ends it. On failure, asks the spooler to abort the document.
pub(crate) fn send(document: &mut impl Document, data: &[u8]) -> Result<(), Failure> {
    write_all(document, data).map_err(|error| Failure { error, aborted: document.abort().is_ok() })
}

fn write_all(document: &mut impl Document, mut data: &[u8]) -> io::Result<()> {
    document.start_page()?;
    while !data.is_empty() {
        let chunk = &data[..data.len().min(CHUNK)];
        let written = document.write(chunk)?;
        if written == 0 {
            return Err(io::Error::new(io::ErrorKind::WriteZero, "the spooler accepted no bytes"));
        }
        if written > chunk.len() {
            return Err(io::Error::other("the spooler reported more bytes than it was given"));
        }
        data = &data[written..];
    }
    document.end_page()?;
    document.end_document()
}

/// Reads an answer of variable size. `read` gets a buffer and a place for the byte count it needs, and fails with
/// `ERROR_INSUFFICIENT_BUFFER` when the buffer is too small. The buffer is made of `u64` so that it is aligned for the
/// structures the spooler writes at its start. An answer that needs no buffer comes back empty.
pub(crate) fn read_sized(mut read: impl FnMut(&mut [u64], &mut u32) -> io::Result<()>) -> io::Result<Vec<u64>> {
    let mut buffer = Vec::new();
    for attempt in 1..=READS {
        let mut needed = 0;
        match read(&mut buffer, &mut needed) {
            Ok(()) => return Ok(buffer),
            Err(error) if error.raw_os_error() != Some(INSUFFICIENT_BUFFER) => return Err(error),
            Err(error) => {
                if needed > MAX_ANSWER {
                    return Err(io::Error::other("the spooler's answer exceeds 16 MiB"));
                }
                let words = (needed as usize).div_ceil(size_of::<u64>());
                if words <= buffer.len() {
                    return Err(error);
                }
                if attempt == READS {
                    break;
                }
                buffer = vec![0; words];
            }
        }
    }
    Err(io::Error::other("the spooler's answer kept growing while it was read"))
}
