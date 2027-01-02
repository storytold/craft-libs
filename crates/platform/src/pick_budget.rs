//! The byte cap of a browser pick of several files, applied to each file's size before its bytes are read.

use std::future::Future;

/// One picked file as [`read_picked`] sees it: its name, its size as the browser reports it, and a read of its bytes.
pub(crate) trait PickedFile {
    /// The file's name.
    fn name(&self) -> String;
    /// The file's size in bytes as the browser `File` reports it, known before any byte is read.
    fn size(&self) -> f64;
    /// Reads the file's bytes, or answers the technical cause when the browser cannot read them.
    fn read(&self) -> impl Future<Output = Result<Vec<u8>, String>>;
}

/// Whether a file of `size` bytes fits beside `held` bytes under a cap of `cap` bytes.
fn fits(held: usize, size: f64, cap: usize) -> bool {
    size.is_finite() && size >= 0.0 && size <= cap.saturating_sub(held) as f64
}

/// Reads `files` in order. When `many` is true, the bytes waiting to be taken (`held()` from earlier picks plus this
/// pick's files so far) stay under `cap`: a file whose size would pass it answers empty and is never read, so the
/// feature reports that file on its own. A file that grew between the size check and the read is held to the same
/// cap by its length.
///
/// An explicit `max_read_bytes` applies to each file, by its size before the read and by its length after it. When
/// `files` holds several, one that is over that limit or cannot be read also answers empty under its name and the
/// others are read. When `files` holds one, whatever `many` is, the answer is an error that names the file and the
/// limit or the cause.
pub(crate) async fn read_picked<F: PickedFile>(
    files: Vec<F>,
    many: bool,
    cap: usize,
    max_read_bytes: Option<usize>,
    held: impl Fn() -> usize,
) -> Result<Vec<(String, Vec<u8>)>, String> {
    let too_large = |file: &F, limit: usize| format!("Choose a file no larger than {limit} bytes. {} exceeds this limit.", file.name());
    let alone = files.len() == 1;
    let mut read = Vec::new();
    let mut this_pick = 0usize;
    for file in files {
        let waiting = || held().saturating_add(this_pick);
        if let Some(limit) = max_read_bytes
            && !fits(0, file.size(), limit)
        {
            if alone {
                return Err(too_large(&file, limit));
            }
            read.push((file.name(), Vec::new()));
            continue;
        }
        if many && !fits(waiting(), file.size(), cap) {
            read.push((file.name(), Vec::new()));
            continue;
        }
        let mut bytes = match file.read().await {
            Ok(bytes) => bytes,
            Err(cause) if alone => return Err(format!("{} could not be read: {cause}", file.name())),
            Err(_) => Vec::new(),
        };
        if let Some(limit) = max_read_bytes
            && bytes.len() > limit
        {
            if alone {
                return Err(too_large(&file, limit));
            }
            bytes = Vec::new();
        }
        if many && waiting().saturating_add(bytes.len()) > cap {
            bytes = Vec::new();
        }
        this_pick = this_pick.saturating_add(bytes.len());
        read.push((file.name(), bytes));
    }
    Ok(read)
}
