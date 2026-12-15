use std::cell::RefCell;
use std::future::Future;
use std::pin::pin;
use std::task::{Context, Poll, Waker};

use crate::pick_budget::{PickedFile, read_picked};

/// A picked file whose reads are logged by name.
struct File<'a> {
    name: &'static str,
    size: f64,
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

    fn read(&self) -> impl Future<Output = Vec<u8>> {
        self.reads.borrow_mut().push(self.name);
        std::future::ready(vec![0; self.bytes])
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
fn a_bounded_pick_rejects_changed_sizes_and_leaves_cancellation_alone() {
    let reads = RefCell::new(Vec::new());
    let grown = File { name: "grown.ttf", size: 1., bytes: 33, reads: &reads };
    assert!(run(read_picked(vec![grown], false, 100, Some(32), || 0)).is_err());
    assert_eq!(*reads.borrow(), ["grown.ttf"]);
    assert!(run(read_picked::<File<'_>>(vec![], false, 100, Some(32), || 0)).unwrap().is_empty());
}
