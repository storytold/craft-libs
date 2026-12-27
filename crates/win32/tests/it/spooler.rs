//! The order of the spooler's calls and the reads of variable size.

use std::io;

#[path = "../../src/spooler/protocol.rs"]
mod protocol;

/// A document that records the calls and fails the one named `fails`. A write takes at most `takes` bytes.
struct Recorder {
    calls: Vec<&'static str>,
    data: Vec<u8>,
    largest: usize,
    takes: usize,
    fails: &'static str,
    fail_abort: bool,
    reported: Option<usize>,
}

impl Recorder {
    fn new(takes: usize, fails: &'static str) -> Self {
        Self { calls: Vec::new(), data: Vec::new(), largest: 0, takes, fails, fail_abort: false, reported: None }
    }

    fn call(&mut self, name: &'static str) -> io::Result<()> {
        // Several writes in a row count as one.
        if self.calls.last() != Some(&name) {
            self.calls.push(name);
        }
        if name == self.fails { Err(io::Error::other(name)) } else { Ok(()) }
    }
}

impl protocol::Document for Recorder {
    fn start_page(&mut self) -> io::Result<()> {
        self.call("start page")
    }
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.call("write")?;
        self.largest = self.largest.max(data.len());
        let taken = data.len().min(self.takes);
        self.data.extend_from_slice(&data[..taken]);
        Ok(self.reported.take().unwrap_or(taken))
    }
    fn end_page(&mut self) -> io::Result<()> {
        self.call("end page")
    }
    fn end_document(&mut self) -> io::Result<()> {
        self.call("end document")
    }
    fn abort(&mut self) -> io::Result<()> {
        self.calls.push("abort");
        if self.fail_abort { Err(io::Error::other("abort")) } else { Ok(()) }
    }
}

/// All bytes arrive in order when the spooler takes only a part of each write.
#[test]
fn a_job_is_written_whole_and_ended() {
    let data: Vec<u8> = (0..protocol::CHUNK + 100).map(|at| (at % 251) as u8).collect();
    let mut document = Recorder::new(protocol::CHUNK - 7, "");
    protocol::send(&mut document, &data).expect("no call fails");
    assert!(document.data == data, "the bytes arrive unchanged");
    assert_eq!(document.largest, protocol::CHUNK);
    assert_eq!(document.calls, ["start page", "write", "end page", "end document"]);
}

/// Ending the document prints what was written, so a job with a failed step is aborted without reaching that call.
#[test]
fn a_job_that_fails_is_aborted_and_not_ended() {
    let order = ["start page", "write", "end page", "end document"];
    for (at, fails) in order.into_iter().enumerate() {
        let mut document = Recorder::new(usize::MAX, fails);
        let failure = protocol::send(&mut document, b"%!PS").expect_err(fails);
        assert_eq!(failure.error.to_string(), fails);
        assert!(failure.aborted);
        let expected: Vec<_> = order[..=at].iter().copied().chain(["abort"]).collect();
        assert_eq!(document.calls, expected);
    }
}

#[test]
fn a_spooler_that_accepts_nothing_ends_the_job() {
    let mut document = Recorder::new(0, "");
    let failure = protocol::send(&mut document, b"%!PS").expect_err("nothing was written");
    assert_eq!(failure.error.kind(), io::ErrorKind::WriteZero);
    assert!(failure.aborted);
    assert_eq!(document.calls, ["start page", "write", "abort"]);
}

#[test]
fn a_failed_abort_keeps_the_first_error() {
    let mut document = Recorder::new(usize::MAX, "write");
    document.fail_abort = true;
    let failure = protocol::send(&mut document, b"%!PS").expect_err("the write failed");
    assert_eq!(failure.error.to_string(), "write");
    assert!(!failure.aborted);
    assert_eq!(document.calls, ["start page", "write", "abort"]);
}

#[test]
fn a_write_count_larger_than_the_chunk_aborts_the_job() {
    let data = vec![0; protocol::CHUNK + 2];
    let mut document = Recorder::new(usize::MAX, "");
    document.reported = Some(protocol::CHUNK + 1);
    let failure = protocol::send(&mut document, &data).expect_err("the spooler reported too many bytes");
    assert_eq!(failure.error.to_string(), "the spooler reported more bytes than it was given");
    assert!(failure.aborted);
    assert_eq!(document.calls, ["start page", "write", "abort"]);
}

/// What Windows answers when the buffer is too small (`ERROR_INSUFFICIENT_BUFFER`).
fn too_small() -> io::Error {
    io::Error::from_raw_os_error(122)
}

/// The driver list can grow between the call that asks for the size and the one that reads it.
#[test]
fn an_answer_that_grows_while_it_is_read_is_read_again() {
    let mut sizes = [9, 17, 17].into_iter();
    let buffer = protocol::read_sized(|buffer, needed| {
        *needed = sizes.next().expect("three calls are enough");
        if size_of_val(buffer) < *needed as usize {
            return Err(too_small());
        }
        buffer[2] = 5;
        Ok(())
    });
    assert_eq!(buffer.expect("the third call has room"), [0, 0, 5]);
}

#[test]
fn an_answer_larger_than_16_mib_is_refused() {
    let mut calls = 0;
    let result = protocol::read_sized(|buffer, needed| {
        calls += 1;
        assert!(buffer.is_empty());
        *needed = 16 * 1024 * 1024 + 1;
        Err(too_small())
    });
    assert!(result.is_err());
    assert_eq!(calls, 1);
}

#[test]
fn a_read_that_cannot_succeed_ends() {
    let mut calls = 0;
    let grows = protocol::read_sized(|buffer, needed| {
        calls += 1;
        *needed = size_of_val(buffer) as u32 + 1;
        Err(too_small())
    });
    assert!(grows.is_err());
    assert_eq!(calls, 4);

    let no_size = protocol::read_sized(|_, _| Err(too_small()));
    assert_eq!(no_size.expect_err("no size was given").raw_os_error(), Some(122));

    let refused = protocol::read_sized(|_, needed| {
        *needed = 8;
        Err(io::Error::from_raw_os_error(5))
    });
    assert_eq!(refused.expect_err("access is denied").raw_os_error(), Some(5));
}

/// The list of drivers of a computer without any.
#[test]
fn an_answer_without_data_is_empty() {
    assert!(protocol::read_sized(|_, _| Ok(())).expect("the call succeeds").is_empty());
}
