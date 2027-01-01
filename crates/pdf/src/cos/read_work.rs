//! How much reading the loads on a thread have done, whether or not they gave an object. A caller
//! that limits what it loads ([`crate::optional_content`]) cannot tell that from the objects: one
//! that fails to parse, or that is a null after megabytes of white space, holds nothing.

use std::cell::Cell;

/// What one byte of text costs to parse, in bytes decoded: a number takes two bytes of text.
const TEXT: usize = 8;
/// Bytes searched for an object header in the time one is decoded.
const SEARCHED: usize = 8;

thread_local! {
    static READ: Cell<u64> = const { Cell::new(0) };
}

/// Counts `n` bytes decoded, or `n` entries of an object stream's index looked at.
pub(super) fn note(n: usize) {
    READ.with(|read| read.set(read.get().saturating_add(u64::try_from(n).unwrap_or(u64::MAX))));
}

/// Counts text parsed, or given up on, from `start` to `end`.
pub(super) fn note_text(start: usize, end: usize) {
    note(end.saturating_sub(start).saturating_mul(TEXT));
}

/// Counts one search of `n` bytes for an object.
pub(super) fn note_search(n: usize) {
    note(n / SEARCHED);
}

/// What `f` gives, with the reading it did on this thread, in bytes.
#[cfg(feature = "optional-content")]
pub(crate) fn measured<T>(f: impl FnOnce() -> T) -> (T, usize) {
    let before = READ.with(Cell::get);
    let value = f();
    let read = READ.with(Cell::get).saturating_sub(before);
    (value, usize::try_from(read).unwrap_or(usize::MAX))
}

#[cfg(all(test, feature = "optional-content"))]
mod tests {
    use super::*;
    use crate::cos::{Document, ObjRef, OpenLimits};

    /// A file whose object 5 is in the object stream 4, after `space` spaces. It has no object 2,
    /// though it lists one.
    fn file(space: usize) -> Vec<u8> {
        file_storing(space, "", |text| text)
    }

    /// [`file`] with its object stream stored as `store` gives it, under the entry `filter`.
    fn file_storing(space: usize, filter: &str, store: impl Fn(Vec<u8>) -> Vec<u8>) -> Vec<u8> {
        let text = store(format!("5 0 {}null ", " ".repeat(space)).into_bytes());
        let mut file = b"%PDF-1.5\n1 0 obj\n<</Type/Catalog>>\nendobj\n".to_vec();
        let stream_at = u8::try_from(file.len()).unwrap_or(0);
        file.extend(format!("4 0 obj\n<</Type/ObjStm/N 1/First 4/Length {}{filter}>>\nstream\n", text.len()).bytes());
        file.extend(text);
        file.extend(b"\nendstream\nendobj\n");
        let table_at = file.len();
        file.extend(b"6 0 obj\n<</Type/XRef/Size 6/W[1 1 1]/Index[1 2 4 2]/Root 1 0 R/Length 12>>\nstream\n");
        file.extend([1, 9, 0, 1, 90, 0, 1, stream_at, 0, 2, 4, 0]);
        file.extend(format!("\nendstream\nendobj\nstartxref\n{table_at}\n%%EOF\n").bytes());
        file
    }

    #[test]
    fn an_object_stream_counts_when_it_is_decoded_and_not_when_it_is_at_hand() {
        let doc = Document::open(file(5000).into()).unwrap();
        let read = || measured(|| doc.get(ObjRef::new(5, 0))).1;
        let first = read();
        assert!(first > 5000 * TEXT + 5000, "{first} for 5,000 bytes decoded and parsed");
        assert_eq!(read(), 0);
    }

    #[test]
    fn a_failed_decoding_counts() {
        let limits = OpenLimits { stream_bytes: 4000, ..OpenLimits::default() };
        let doc = Document::open_with_limits(file(5000).into(), None, &limits).unwrap();
        let (object, read) = measured(|| doc.try_get(5));
        assert!(object.is_err() && read > 5000, "{read} for 5,000 bytes that are too many");
    }

    #[test]
    fn a_decoding_stopped_at_the_limit_counts_what_it_made() {
        let limits = OpenLimits { stream_bytes: 4000, ..OpenLimits::default() };
        let stored = file_storing(5000, "/Filter/FlateDecode", |text| crate::filters::encode_flate(&text));
        let doc = Document::open_with_limits(stored.into(), None, &limits).unwrap();
        let (object, read) = measured(|| doc.try_get(5));
        assert!(object.is_err() && read >= 4000, "{read} for a decoding stopped at 4,000 bytes");
    }

    #[test]
    fn a_search_of_the_file_for_an_object_counts() {
        // Listed at a place it is not at, nor anywhere else.
        let doc = Document::open(file(5000).into()).unwrap();
        let (object, read) = measured(|| doc.try_get(2));
        assert!(object.is_err() && read >= doc.bytes().len() / SEARCHED, "{read}");
    }

    #[test]
    fn the_text_a_stream_end_check_looks_at_counts_whatever_it_answers() {
        let digits = "1".repeat(20_000);
        // After `endobj` a next object's header is looked for; its numbers are read either way.
        for tail in [format!("{digits} 0 obj\n"), format!("{digits} junk\n")] {
            let data = format!("2 0 obj\n<</Length 5>>\nstream\nabcde\nendobj {tail}");
            let (object, read) = measured(|| crate::cos::parse_indirect(data.as_bytes(), 0, &|_| None));
            assert!(object.is_ok());
            assert!(read >= 20_000 * TEXT, "{read} for 20,000 digits");
        }
    }
}
