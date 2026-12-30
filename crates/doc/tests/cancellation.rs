//! Cancellation is observed inside reads, with no timing or worker-thread scheduling assumptions.

use super::common;

use std::cell::Cell;

use common::*;
use craft_doc::{
    Error, Limits, RenditionKind, info, info_with_cancel, outline, outline_with_cancel, rendition, rendition_with_cancel, renditions,
    renditions_with_cancel,
};

type Read = fn(&[u8], &Limits, &dyn Fn() -> bool) -> Result<(), Error>;

const READS: [Read; 4] = [
    |bytes, limits, cancel| info_with_cancel(bytes, limits, cancel).map(|_| ()),
    |bytes, limits, cancel| renditions_with_cancel(bytes, limits, cancel).map(|_| ()),
    |bytes, limits, cancel| outline_with_cancel(bytes, limits, cancel).map(|_| ()),
    |bytes, limits, cancel| rendition_with_cancel(bytes, RenditionKind::Pdf, limits, cancel).map(|_| ()),
];

#[test]
fn cancellation_interrupts_detection_before_an_unrecognized_result() {
    let json = format!(r#"{{"savedBy":"{}","unrelated":0}}"#, "\\n".repeat(1 << 20));
    // Optional filename and comment fields are consumed before the decoded prefix.
    let mut header = vec![0x1f, 0x8b, 8, 24, 0, 0, 0, 0, 0, 3];
    header.extend(std::iter::repeat_n(b'x', 60_000));
    header.push(0);
    header.extend(std::iter::repeat_n(b'x', 60_000));
    header.push(0);
    header.extend(&gzip(b"unrelated")[10..]);
    let entries: Vec<_> = (0..200).map(|_| store("other", b"")).collect();
    let archive = zip(&entries);
    // The truncated bundle forces detection to walk local headers instead of the directory.
    let local = &archive[..archive.len() / 4];
    for (case, bytes) in [json.as_bytes(), header.as_slice(), archive.as_slice(), local].into_iter().enumerate() {
        for read in READS {
            let threshold = if case == 1 { 3 } else { 10 };
            let polls = Cell::new(0);
            let cancel = || {
                polls.set(polls.get() + 1);
                polls.get() == threshold
            };
            assert_eq!(read(bytes, &Limits::default(), &cancel), Err(Error::Cancelled), "detection case {case}, polls {}", polls.get());
            assert_eq!(polls.get(), threshold);
        }
    }
}

#[test]
fn cancellation_after_work_starts_interrupts_plain_and_gzip_json() {
    let json = vectorcraft_json(4, &format!(r#""padding":"{}""#, "x".repeat(2 << 20)));
    for file in [json.as_bytes().to_vec(), gzip(json.as_bytes())] {
        for read in READS {
            let polls = Cell::new(0);
            let cancel = || {
                polls.set(polls.get() + 1);
                polls.get() >= 20
            };
            assert_eq!(read(&file, &Limits::default(), &cancel), Err(Error::Cancelled));
            assert_eq!(polls.get(), 20, "the request is latched instead of being polled again");
        }
    }
}

#[test]
fn cancellation_interrupts_zip_manifest_reads() {
    let json = pcraft_manifest(1, "[]", &format!(r#","padding":"{}""#, "x".repeat(2 << 20)));
    for entry in [store("manifest.json", json.as_bytes()), deflated("manifest.json", json.as_bytes())] {
        let file = zip(&[entry]);
        for read in READS {
            let polls = Cell::new(0);
            let cancel = || {
                polls.set(polls.get() + 1);
                polls.get() >= 20
            };
            assert_eq!(read(&file, &Limits::default(), &cancel), Err(Error::Cancelled));
        }
    }
}

#[test]
fn each_read_of_a_bundle_opens_its_archive_once() {
    const OTHERS: usize = 300;
    let layers = format!("[{}]", pcraft_layer("L", true, "Normal", 1.0, raster()));
    let json = pcraft_manifest(1, &layers, r#","thumbnail":"thumb.png""#);
    // The named entries come first, so looking one up does not visit the others.
    let file = |others: usize| {
        let mut entries = vec![store("manifest.json", json.as_bytes()), store("thumb.png", b"opaque")];
        entries.extend((0..others).map(|_| store("other", b"")));
        zip(&entries)
    };
    let (small, large) = (file(0), file(OTHERS));
    let mut reads = READS.to_vec();
    reads.push(|bytes, limits, cancel| craft_doc::pcraft_document_with_cancel::<serde::de::IgnoredAny>(bytes, limits, cancel).map(|_| ()));
    #[cfg(feature = "pcraft-pixels")]
    {
        reads.push(|bytes, limits, cancel| craft_doc::PcraftLayers::open_with_cancel(bytes, limits, cancel).map(|_| ()));
        reads.push(|bytes, limits, cancel| craft_doc::pcraft_layer_rgba_with_cancel(bytes, &[1], limits, cancel).map(|_| ()));
        reads.push(|bytes, limits, cancel| craft_doc::pcraft_icc_profile_with_cancel(bytes, limits, cancel).map(|_| ()));
    }
    for (i, read) in reads.into_iter().enumerate() {
        let polls = |bytes: &[u8]| {
            let polls = Cell::new(0);
            let cancel = || {
                polls.set(polls.get() + 1);
                false
            };
            assert_eq!(read(bytes, &Limits::default(), &cancel), Ok(()), "read {i}");
            polls.get()
        };
        // Opening an archive polls once for each entry of its directory.
        let visits = polls(&large) - polls(&small);
        assert!((OTHERS..2 * OTHERS).contains(&visits), "read {i} visited {visits} entries for {OTHERS} more in the archive");
    }
}

#[test]
fn a_bundle_whose_archive_does_not_open_gives_the_error_of_opening_it() {
    let file = pcraft(&png(1, 1, 0), &png(2, 2, 0));
    // Without its last byte the archive has no end record; its local headers still name a manifest.
    let cut = &file[..file.len() - 1];
    assert_eq!(craft_doc::sniff(cut), Some(craft_doc::Kind::PhotoCraft));
    for read in READS {
        assert!(matches!(read(cut, &Limits::default(), &|| false), Err(Error::Malformed(m)) if m.contains("end of central directory")));
    }
}

#[test]
fn cancellation_interrupts_the_effectcraft_header_parse() {
    let original = ecproj(2);
    let prefix = original.trim_end().strip_suffix('}').unwrap();
    let json = format!(r#"{prefix},"padding":"{}"}}"#, "x".repeat(2 << 20));
    // Allow the initial callback, input-size check and complete depth scan. Cancellation then
    // arrives after the header's own reader has consumed some input.
    let threshold = json.len().div_ceil(64 * 1024) + 6;
    let polls = Cell::new(0);
    let cancel = || {
        polls.set(polls.get() + 1);
        polls.get() >= threshold
    };
    assert_eq!(info_with_cancel(json.as_bytes(), &Limits::default(), &cancel), Err(Error::Cancelled));
}

#[test]
fn controlled_reads_keep_limit_and_malformed_input_errors() {
    let json = vectorcraft_json(4, r#""preview":{"mime":"image/png","data":"AQID"}"#);
    let files = [
        json.as_bytes().to_vec(),
        gzip(json.as_bytes()),
        json.as_bytes()[..json.len() - 1].to_vec(),
        vectorcraft_json(99, "").into_bytes(),
        pcraft(&png(1, 1, 0), &png(2, 2, 0)),
        ecproj(2).into_bytes(),
        vec![1],
    ];
    for file in files {
        let mut bounds = vec![Limits::default(); 6];
        bounds[1].max_json = 16;
        bounds[2].max_entry = 0;
        bounds[3].max_total = 8;
        bounds[4].max_depth = 1;
        bounds[5].max_items = 0;
        for limits in bounds {
            assert_eq!(info_with_cancel(&file, &limits, &|| false), info(&file, &limits));
            assert_eq!(renditions_with_cancel(&file, &limits, &|| false), renditions(&file, &limits));
            assert_eq!(outline_with_cancel(&file, &limits, &|| false), outline(&file, &limits));
            for kind in [RenditionKind::Pdf, RenditionKind::Thumbnail, RenditionKind::Composite] {
                assert_eq!(rendition_with_cancel(&file, kind, &limits, &|| false), rendition(&file, kind, &limits));
            }
        }
    }
}

#[test]
fn selected_pdf_read_skips_an_oversized_unrequested_preview() {
    // Synthetic document and payload bytes authored for this test.
    // The preview exceeds the entry limit; the requested PDF does not.
    let json = vectorcraft_json(
        4,
        r#""preview":{"mime":"image/png","data":"AQIDBA=="},
           "pdf":{"mime":"application/pdf","data":"AQID"}"#,
    );
    let limits = Limits { max_entry: 3, ..Default::default() };

    for file in [json.as_bytes().to_vec(), gzip(json.as_bytes())] {
        assert!(matches!(renditions_with_cancel(&file, &limits, &|| false), Err(Error::LimitExceeded(_))));

        let selected = rendition_with_cancel(&file, RenditionKind::Pdf, &limits, &|| false);
        let expected = rendition(&file, RenditionKind::Pdf, &limits);

        assert!(matches!(&expected, Ok(Some(pdf)) if pdf.bytes == [1, 2, 3]), "{expected:?}");
        assert_eq!(selected, expected);

        // Skipping the preview must not weaken its own entry limit.
        assert!(matches!(rendition_with_cancel(&file, RenditionKind::Thumbnail, &limits, &|| false), Err(Error::LimitExceeded(_))));
    }
}

#[test]
fn selected_pdf_read_can_cancel_during_payload_extraction() {
    // Original synthetic appended payloads. These are opaque bytes:
    // craft-doc extracts the rendition, but does not parse the PDF.
    fn document(size: usize) -> Vec<u8> {
        let json = vectorcraft_json(4, &format!(r#""pdf":{{"mime":"application/pdf","blob":[0,{size}]}}"#));
        let mut bytes = json.into_bytes();
        bytes.extend_from_slice(craft_vectorcraft_format::BLOB_MAGIC);
        bytes.resize(bytes.len() + size, 42);
        bytes
    }

    let limits = Limits::default();
    let small = document(1024);
    let large_size = 2 << 20;
    let large = document(large_size);

    for (small, large) in [(small.clone(), large.clone()), (gzip(&small), gzip(&large))] {
        let small_polls = Cell::new(0);

        let small_result = rendition_with_cancel(&small, RenditionKind::Pdf, &limits, &|| {
            small_polls.set(small_polls.get() + 1);
            false
        });

        assert!(matches!(small_result, Ok(Some(pdf)) if pdf.bytes.len() == 1024));

        let large_polls = Cell::new(0);

        let large_result = rendition_with_cancel(&large, RenditionKind::Pdf, &limits, &|| {
            large_polls.set(large_polls.get() + 1);
            false
        });

        assert!(matches!(
            large_result,
            Ok(Some(pdf))
                if pdf.bytes.len() == large_size
                && pdf.bytes.iter().all(|&byte| byte == 42)
        ));

        // A larger payload must provide more opportunities to cancel.
        // No wall-clock timings or thread scheduling assumptions.
        assert!(large_polls.get() > small_polls.get() + 2);

        let threshold = small_polls.get() + (large_polls.get() - small_polls.get()) / 2;

        let polls = Cell::new(0);

        let cancelled = rendition_with_cancel(&large, RenditionKind::Pdf, &limits, &|| {
            polls.set(polls.get() + 1);
            polls.get() == threshold
        });

        assert_eq!(cancelled, Err(Error::Cancelled));
        assert_eq!(polls.get(), threshold);
    }
}
