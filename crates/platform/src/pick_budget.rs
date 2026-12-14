//! The byte cap of a browser pick of several files, applied to each file's size before its bytes are read.

use std::future::Future;

/// One picked file as [`read_picked`] sees it: its name, its size as the browser reports it, and a read of its bytes.
pub(crate) trait PickedFile {
    /// The file's name.
    fn name(&self) -> String;
    /// The file's size in bytes as the browser `File` reports it, known before any byte is read.
    fn size(&self) -> f64;
    /// Reads the file's bytes.
    fn read(&self) -> impl Future<Output = Vec<u8>>;
}

/// Whether a file of `size` bytes fits beside `held` bytes under a cap of `cap` bytes.
fn fits(held: usize, size: f64, cap: usize) -> bool {
    size.is_finite() && size >= 0.0 && size <= cap.saturating_sub(held) as f64
}

/// Reads `files` in order. When `many` is true, the bytes waiting to be taken (`held()` from earlier picks plus this
/// pick's files so far) stay under `cap`: a file whose size would pass it answers empty and is never read, so the
/// feature reports that file on its own. A file that grew between the size check and the read is held to the same
/// cap by its length. A pick of one file is read whole.
pub(crate) async fn read_picked<F: PickedFile>(files: Vec<F>, many: bool, cap: usize, held: impl Fn() -> usize) -> Vec<(String, Vec<u8>)> {
    let mut read = Vec::new();
    let mut this_pick = 0usize;
    for file in files {
        let waiting = || held().saturating_add(this_pick);
        if many && !fits(waiting(), file.size(), cap) {
            read.push((file.name(), Vec::new()));
            continue;
        }
        let mut bytes = file.read().await;
        if many && waiting().saturating_add(bytes.len()) > cap {
            bytes = Vec::new();
        }
        this_pick = this_pick.saturating_add(bytes.len());
        read.push((file.name(), bytes));
    }
    read
}
