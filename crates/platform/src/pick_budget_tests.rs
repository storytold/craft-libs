use std::cell::RefCell;
use std::future::Future;
use std::pin::pin;
use std::task::{Context, Poll, Waker};

use crate::pick_budget::{PickedFile, read_picked};

/// The `bytes` of a file the browser cannot read.
const UNREADABLE: usize = usize::MAX;

/// A picked file whose reads are logged by name.
struct File<'a> {
    name: &'static str,
    size: f64,
    /// The length of the bytes a read answers, or [`UNREADABLE`].
    bytes: usize,
    reads: &'a RefCell<Vec<&'static str>>,
}

impl PickedFile for File<'_> {
    fn name(&self) -> String {
        self.name.to_owned()
    }

    fn size(&self) -> f64 {
        self.size
    }

    fn read(&self) -> impl Future<Output = Result<Vec<u8>, String>> {
        self.reads.borrow_mut().push(self.name);
        std::future::ready(if self.bytes == UNREADABLE { Err("file moved".to_owned()) } else { Ok(vec![0; self.bytes]) })
    }
}

fn file<'a>(name: &'static str, size: usize, reads: &'a RefCell<Vec<&'static str>>) -> File<'a> {
    File { name, size: size as f64, bytes: size, reads }
}

/// Runs a future whose reads answer at once.
fn run<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    match future.as_mut().poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("the reads answer at once"),
    }
}

fn lengths(read: &[(String, Vec<u8>)]) -> Vec<(&str, usize)> {
    read.iter().map(|(name, bytes)| (name.as_str(), bytes.len())).collect()
}

#[test]
fn a_file_past_the_pending_cap_answers_empty_without_being_read() {
    let reads = RefCell::new(Vec::new());
    let files = vec![file("a.png", 60, &reads), file("huge.pdf", 1000, &reads), file("b.png", 40, &reads), file("c.png", 1, &reads)];
    let read = run(read_picked(files, true, 100, None, || 0)).unwrap();
    assert_eq!(lengths(&read), [("a.png", 60), ("huge.pdf", 0), ("b.png", 40), ("c.png", 0)]);
    assert_eq!(*reads.borrow(), ["a.png", "b.png"], "a file over the cap is refused on its size, before its bytes are read");
}

#[test]
fn bytes_held_by_earlier_picks_count_against_the_cap() {
    let reads = RefCell::new(Vec::new());
    let read = run(read_picked(vec![file("a.png", 30, &reads), file("b.png", 20, &reads)], true, 100, None, || 75)).unwrap();
    assert_eq!(lengths(&read), [("a.png", 0), ("b.png", 20)]);
    assert_eq!(*reads.borrow(), ["b.png"]);
}

#[test]
fn a_file_larger_than_its_reported_size_is_still_held_to_the_cap() {
    let reads = RefCell::new(Vec::new());
    let grown = File { name: "grown.png", size: 10.0, bytes: 500, reads: &reads };
    let read = run(read_picked(vec![grown, file("b.png", 50, &reads)], true, 100, None, || 0)).unwrap();
    assert_eq!(lengths(&read), [("grown.png", 0), ("b.png", 50)]);
}

#[test]
fn a_size_the_browser_cannot_state_is_not_read() {
    let reads = RefCell::new(Vec::new());
    let odd = |name, size| File { name, size, bytes: 1, reads: &reads };
    let read = run(read_picked(vec![odd("nan", f64::NAN), odd("negative", -1.0), odd("inf", f64::INFINITY)], true, 100, None, || 0)).unwrap();
    assert_eq!(lengths(&read), [("nan", 0), ("negative", 0), ("inf", 0)]);
    assert!(reads.borrow().is_empty());
}

#[test]
fn a_pick_of_one_file_is_read_whole() {
    let reads = RefCell::new(Vec::new());
    let read = run(read_picked(vec![file("big.pdf", 1000, &reads)], false, 100, None, || 100)).unwrap();
    assert_eq!(lengths(&read), [("big.pdf", 1000)]);
}

#[test]
fn an_explicit_single_file_limit_is_checked_before_the_read() {
    let reads = RefCell::new(Vec::new());
    let rejected = run(read_picked(vec![file("too-large.ttf", 33, &reads)], false, 100, Some(32), || 0));
    assert!(rejected.unwrap_err().contains("32 bytes"));
    assert!(reads.borrow().is_empty());
    let accepted = run(read_picked(vec![file("fits.ttf", 32, &reads)], false, 100, Some(32), || 0)).unwrap();
    assert_eq!(lengths(&accepted), [("fits.ttf", 32)]);
    assert_eq!(*reads.borrow(), ["fits.ttf"]);
}

#[test]
fn a_file_over_the_read_limit_leaves_the_other_picked_files_readable() {
    let reads = RefCell::new(Vec::new());
    let odd = File { name: "odd.ttf", size: f64::NAN, bytes: 1, reads: &reads };
    let files = vec![file("big.ttf", 33, &reads), file("full.ttf", 32, &reads), odd, file("small.ttf", 5, &reads)];
    let read = run(read_picked(files, true, 100, Some(32), || 0)).unwrap();
    assert_eq!(lengths(&read), [("big.ttf", 0), ("full.ttf", 32), ("odd.ttf", 0), ("small.ttf", 5)]);
    assert_eq!(*reads.borrow(), ["full.ttf", "small.ttf"], "a file over the limit is refused on its size, before its bytes are read");
}

#[test]
fn a_file_that_grew_past_the_read_limit_answers_empty_and_uses_none_of_the_cap() {
    let reads = RefCell::new(Vec::new());
    let grown = File { name: "grown.ttf", size: 1., bytes: 33, reads: &reads };
    let read = run(read_picked(vec![grown, file("next.ttf", 32, &reads)], true, 40, Some(32), || 0)).unwrap();
    assert_eq!(lengths(&read), [("grown.ttf", 0), ("next.ttf", 32)]);
    assert_eq!(*reads.borrow(), ["grown.ttf", "next.ttf"]);
}

#[test]
fn the_only_file_of_a_pick_that_allows_several_fails_over_the_read_limit() {
    let reads = RefCell::new(Vec::new());
    for size in [33., 1.] {
        let only = File { name: "only.ttf", size, bytes: 33, reads: &reads };
        let error = run(read_picked(vec![only], true, 100, Some(32), || 0)).unwrap_err();
        assert!(error.contains("only.ttf") && error.contains("32 bytes"), "reported size {size}: {error}");
    }
    assert_eq!(*reads.borrow(), ["only.ttf"], "only the file that reports a size within the limit is read");
}

#[test]
fn a_file_the_browser_cannot_read_leaves_the_others_readable_and_fails_a_pick_of_one() {
    let reads = RefCell::new(Vec::new());
    let moved = || File { name: "moved.ttf", size: 5., bytes: UNREADABLE, reads: &reads };
    for limit in [None, Some(32)] {
        let read = run(read_picked(vec![moved(), file("small.ttf", 5, &reads)], true, 100, limit, || 0)).unwrap();
        assert_eq!(lengths(&read), [("moved.ttf", 0), ("small.ttf", 5)]);
        for many in [false, true] {
            let error = run(read_picked(vec![moved()], many, 100, limit, || 0)).unwrap_err();
            assert!(error.contains("moved.ttf") && error.contains("file moved"), "many {many}: {error}");
        }
    }
}

#[test]
fn a_bounded_pick_rejects_changed_sizes_and_leaves_cancellation_alone() {
    let reads = RefCell::new(Vec::new());
    let grown = File { name: "grown.ttf", size: 1., bytes: 33, reads: &reads };
    assert!(run(read_picked(vec![grown], false, 100, Some(32), || 0)).is_err());
    assert_eq!(*reads.borrow(), ["grown.ttf"]);
    assert!(run(read_picked::<File<'_>>(vec![], false, 100, Some(32), || 0)).unwrap().is_empty());
}
