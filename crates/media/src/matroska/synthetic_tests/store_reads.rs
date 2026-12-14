//! What an open from an [`crate::matroska::IndexStore`] reads of the file: no more of a block than
//! the scan did, and no element the scan did not read.

use super::*;
use std::sync::{Arc, PoisonError};

/// A file with a content version that counts its reads and the bytes they take.
struct Counted<'a> {
    bytes: &'a [u8],
    reads: Cell<u64>,
    read: Cell<u64>,
}

impl ByteSource for Counted<'_> {
    fn len(&self) -> u64 {
        self.bytes.len() as u64
    }
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> std::io::Result<()> {
        self.reads.set(self.reads.get() + 1);
        self.read.set(self.read.get() + buf.len() as u64);
        self.bytes.read_at(offset, buf)
    }
    fn content_version(&self) -> Option<Vec<u8>> {
        Some(vec![1])
    }
}

/// Opens `bytes` twice, the second time from the store, which gives the same file. Returns the
/// reads and the bytes read by the scan and by the open from the store.
fn scan_then_store(bytes: &[u8]) -> [(u64, u64); 2] {
    let _serial = STORE_TESTS.lock().unwrap_or_else(PoisonError::into_inner);
    let store = Arc::new(CountingStore::new(store_key(&Versioned(bytes)).unwrap()));
    let registered = Registered::new(store.clone());
    let open = || {
        let src = Counted { bytes, reads: Cell::new(0), read: Cell::new(0) };
        let file = open_with(&src, &OpenOptions::default()).unwrap();
        (scanned(&file), (src.reads.get(), src.read.get()))
    };
    let (scan, scan_cost) = open();
    let (from_store, store_cost) = open();
    drop(registered);
    assert_eq!(store.counts(), (2, 1), "the second open is from the store");
    assert_eq!(from_store, scan);
    [scan_cost, store_cost]
}

/// A `SeekHead` that only another `SeekHead` points at, in a part of the file the walk skips, lists
/// a second `Info`, with another title and timestamp scale. The scan reads that `SeekHead` last and
/// does not follow it to the `Info`, so an open from the store must not either.
#[test]
fn an_open_from_the_store_reads_no_element_the_scan_did_not() {
    let seek_head = |id: u32, position: u64| {
        let mut seek = Vec::new();
        el(&mut seek, SEEK_ID, &id.to_be_bytes());
        el(&mut seek, SEEK_POSITION, &position.to_be_bytes());
        el_to(SEEK_HEAD, &el_to(SEEK, &seek))
    };
    let info = |title: &str, scale: u64| {
        let mut info = Vec::new();
        el_uint(&mut info, TIMESTAMP_SCALE, scale);
        el_str(&mut info, TITLE, title);
        el_to(INFO, &info)
    };
    let mut v = Vec::new();
    el_uint(&mut v, TRACK_NUMBER, 1);
    el_uint(&mut v, TRACK_TYPE, 1);
    el_str(&mut v, CODEC_ID, "V_VP9");
    let rest = [info("first", 1_000_000), el_to(TRACKS, &el_to(TRACK_ENTRY, &v)), one_cluster_body(0)].concat();
    // positions from the Segment's data: the Void's content starts after its 1-byte ID and 1-byte size
    let second_head = (seek_head(SEEK_HEAD, 0).len() + rest.len() + 2) as u64;
    let second_info = second_head + seek_head(INFO, 0).len() as u64;
    let hidden = el_to(VOID, &[seek_head(INFO, second_info), info("second", 500_000)].concat());
    let mut f = el_to(EBML, &el_to(DOC_TYPE, b"matroska"));
    write_id(&mut f, SEGMENT);
    write_unknown_size(&mut f, 8);
    f.extend_from_slice(&[seek_head(SEEK_HEAD, second_head), rest, hidden].concat());

    let scan = open_with(&f[..], &OpenOptions::default()).unwrap();
    assert_eq!((scan.info.title.as_deref(), scan.seek_head.len(), scan.warnings.len()), (Some("first"), 2, 0));
    scan_then_store(&f);
}
