//! Small synthetic cases for document-local ordinary stream expansion limits.
use super::*;
use crate::{LoadPdfError, Pdf};
use crate::content::UntypedIter;
use crate::content::ops::TypedInstruction;
use crate::filter::MAX_DECODED_STREAM;
use crate::object::stream::ImageDecodeParams;
use alloc::collections::BTreeMap;
use alloc::format;
use alloc::string::String;

fn run_length(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut at = 0;
    while at < data.len() {
        let mut run = 1;
        while run < 128 && at + run < data.len() && data[at + run] == data[at] {
            run += 1;
        }
        if run >= 3 {
            out.extend([u8::try_from(257 - run).unwrap(), data[at]]);
            at += run;
        } else {
            let start = at;
            at += run;
            while at < data.len() && at - start < 128 {
                if at + 2 < data.len() && data[at] == data[at + 1] && data[at] == data[at + 2] {
                    break;
                }
                at += 1;
            }
            out.push(u8::try_from(at - start - 1).unwrap());
            out.extend_from_slice(&data[start..at]);
        }
    }
    out.push(128);
    out
}

fn stream(data: &[u8], extra: &str) -> Vec<u8> {
    let encoded = run_length(data);
    let mut out = format!("<< /Length {} /Filter /RunLengthDecode {extra} >>\nstream\n", encoded.len()).into_bytes();
    out.extend_from_slice(&encoded);
    out.extend_from_slice(b"\nendstream");
    out
}

fn object(out: &mut Vec<u8>, offsets: &mut BTreeMap<u32, usize>, n: u32, bytes: &[u8]) {
    offsets.insert(n, out.len());
    out.extend_from_slice(format!("{n} 0 obj\n").as_bytes());
    out.extend_from_slice(bytes);
    out.extend_from_slice(b"\nendobj\n");
}

fn base() -> (Vec<u8>, BTreeMap<u32, usize>) {
    let mut out = b"%PDF-1.7\n".to_vec();
    let mut offsets = BTreeMap::new();
    object(&mut out, &mut offsets, 1, b"<< /Type /Catalog /Pages 2 0 R >>");
    object(&mut out, &mut offsets, 2, b"<< /Type /Pages /Count 1 /Kids [3 0 R] >>");
    object(&mut out, &mut offsets, 3, b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] >>");
    (out, offsets)
}

fn table(out: &mut Vec<u8>, offsets: &BTreeMap<u32, usize>, extra: &str) -> usize {
    let start = out.len();
    let size = offsets.keys().max().copied().unwrap_or(0) + 1;
    out.extend_from_slice(format!("xref\n0 {size}\n").as_bytes());
    for n in 0..size {
        match offsets.get(&n) {
            Some(at) => out.extend_from_slice(format!("{at:010} 00000 n \n").as_bytes()),
            None => out.extend_from_slice(b"0000000000 65535 f \n"),
        }
    }
    out.extend_from_slice(format!("trailer\n<< /Root 1 0 R /Size {size} {extra} >>\nstartxref\n{start}\n%%EOF\n").as_bytes());
    start
}

fn ordinary_stream_pdf() -> Vec<u8> {
    let (mut out, mut offsets) = base();
    object(&mut out, &mut offsets, 4, &stream(&vec![b'A'; 512], ""));
    table(&mut out, &offsets, "");
    out
}

fn object_stream_pdf(repair: bool) -> (Vec<u8>, usize, BTreeMap<u32, usize>) {
    let (mut out, mut offsets) = base();
    let header = b"40 0 41 1024 ";
    let mut payload = header.to_vec();
    payload.extend_from_slice(b"<< /Marker 123 >>");
    payload.resize(header.len() + 1024, b' ');
    payload.extend_from_slice(b"<< /Marker 456 >>");
    object(&mut out, &mut offsets, 10, &stream(&payload, &format!("/Type /ObjStm /N 2 /First {}", header.len())));
    if repair {
        // An invalid normal reference forces lazy repair to rediscover object 41 in its stream.
        offsets.insert(41, 0);
        let start = table(&mut out, &offsets, "");
        return (out, start, offsets);
    }
    let start = out.len();
    offsets.insert(11, start);
    let mut rows = Vec::new();
    for n in 0..42 {
        let (kind, a, b): (u8, u32, u16) = match n {
            40 => (2, 10, 0),
            41 => (2, 10, 1),
            n => offsets.get(&n).map_or((0, 0, 65535), |at| (1, u32::try_from(*at).unwrap(), 0)),
        };
        rows.push(kind);
        rows.extend_from_slice(&a.to_be_bytes());
        rows.extend_from_slice(&b.to_be_bytes());
    }
    object(&mut out, &mut offsets, 11, &stream(&rows, "/Type /XRef /Size 42 /Root 1 0 R /W [1 4 2]"));
    out.extend_from_slice(format!("startxref\n{start}\n%%EOF\n").as_bytes());
    (out, start, offsets)
}

fn marker(pdf: &Pdf, n: i32) -> Option<i32> {
    pdf.xref().get::<Dict<'_>>(ObjectIdentifier::new(n, 0))?.get::<i32>(b"Marker")
}

#[test]
fn decode_limits_default_and_lowering_are_bounded() {
    assert_eq!(DecodeLimits::default().max_decoded_stream(), MAX_DECODED_STREAM);
    let limits = DecodeLimits::default().with_max_decoded_stream(32);
    assert_eq!(limits.with_max_decoded_stream(usize::MAX), limits);
    assert_eq!(limits.with_max_decoded_stream(0).max_decoded_stream(), 0);
}

#[test]
fn structure_limits_have_their_defaults_and_go_both_ways() {
    let figures = |limits: DecodeLimits| (limits.max_xref_entries(), limits.max_xref_sections(), limits.max_page_tree_entries());
    assert_eq!(figures(DecodeLimits::default()), (8_388_607, 256, 100_000));
    for n in [0, usize::MAX] {
        let limits = DecodeLimits::default().with_max_xref_entries(n).with_max_xref_sections(n).with_max_page_tree_entries(n);
        assert_eq!(figures(limits), (n, n, n));
        // The limits of one image keep them.
        assert_eq!(figures(limits.for_image_data(10)), (n, n, n));
    }
}

/// Appends object `n` as `<< /Marker value >>` and returns its offset.
fn marker_object(out: &mut Vec<u8>, n: u32, value: usize) -> usize {
    let at = out.len();
    out.extend_from_slice(format!("{n} 0 obj << /Marker {value} >> endobj\n").as_bytes());
    at
}

/// Appends a cross-reference section with one row for each of `rows` and returns its offset.
fn section(out: &mut Vec<u8>, rows: &[(u32, usize)], extra: &str) -> usize {
    let start = out.len();
    out.extend_from_slice(b"xref\n");
    for (n, at) in rows {
        out.extend_from_slice(format!("{n} 1\n{at:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(format!("trailer\n<< /Root 1 0 R /Size 20 {extra} >>\n").as_bytes());
    start
}

/// A document of `sections` cross-reference sections. Object 4 is in every one, with the number of
/// its section as the marker, and object 5 is only in the oldest.
fn updated_pdf(sections: usize) -> Vec<u8> {
    let (mut out, offsets) = base();
    let mut rows: Vec<_> = offsets.into_iter().collect();
    rows.push((5, marker_object(&mut out, 5, 0)));
    let mut newest = None;
    for revision in 1..=sections {
        rows.push((4, marker_object(&mut out, 4, revision)));
        let prev = newest.map_or_else(String::new, |at| format!("/Prev {at}"));
        newest = Some(section(&mut out, &rows, &prev));
        rows.clear();
    }
    out.extend_from_slice(format!("startxref\n{}\n%%EOF\n", newest.unwrap()).as_bytes());
    out
}

#[test]
fn the_xref_section_limit_comes_from_the_caller() {
    let default = DecodeLimits::default();
    let read = |sections, limits| root_xref(updated_pdf(sections).into(), b"", limits).is_ok();
    assert!(read(256, default));
    assert!(!read(257, default));
    assert!(read(257, default.with_max_xref_sections(257)));
    assert!(!read(3, default.with_max_xref_sections(2)));
}

#[test]
fn a_long_xref_chain_is_read_without_deep_recursion() {
    // Far more sections than a call for each has room for on a test thread's stack.
    let sections = 20_000;
    let limits = DecodeLimits::default().with_max_xref_sections(sections);
    let bytes = updated_pdf(sections);
    assert!(root_xref(bytes.clone().into(), b"", limits).is_ok());
    let pdf = Pdf::new_with_limits(bytes, limits).unwrap();
    assert_eq!(marker(&pdf, 4), Some(20_000), "the newest section wins");
    assert_eq!(marker(&pdf, 5), Some(0), "the oldest section is read");
}

#[test]
fn the_xref_entry_limit_comes_from_the_caller_in_the_table_and_its_rebuild() {
    // Objects 1 to 5. Object 4 is in both sections and counts once.
    let bytes = updated_pdf(2);
    let limits = |max| DecodeLimits::default().with_max_xref_entries(max);
    assert!(root_xref(bytes.clone().into(), b"", limits(5)).is_ok());
    assert!(root_xref(bytes.clone().into(), b"", limits(4)).is_err());
    let rebuilt = |max| fallback_controlled(bytes.clone().into(), b"", limits(max), None).unwrap().len();
    assert_eq!((rebuilt(5), rebuilt(4)), (5, 4));
    // The document tells that its fifth object is missing.
    let left_out = |max| Pdf::new_with_limits(bytes.clone(), limits(max)).unwrap().objects_left_out_at_limit();
    assert_eq!((left_out(5), left_out(4)), (false, true));
}

#[test]
fn the_xref_stream_entry_limit_counts_normal_and_compressed_rows() {
    let (bytes, _, offsets) = object_stream_pdf(false);
    let non_free_rows = offsets.len() + 2; // Objects 40 and 41 are compressed.
    let limits = |max| DecodeLimits::default().with_max_xref_entries(max);
    assert!(root_xref(bytes.clone().into(), b"", limits(non_free_rows)).is_ok());
    assert!(root_xref(bytes.into(), b"", limits(non_free_rows - 1)).is_err());
}

#[test]
fn a_rebuilt_generation_zero_alias_needs_room_for_its_own_entry() {
    let (mut out, _) = base();
    out.extend_from_slice(b"4 1 obj << /Marker 7 >> endobj\n");
    let open = |max| {
        Pdf::new_with_limits(out.clone(), DecodeLimits::default().with_max_xref_entries(max)).unwrap()
    };
    let exact_marker = |pdf: &Pdf| {
        pdf.xref().get::<Dict<'_>>(ObjectIdentifier::new(4, 1))?.get::<i32>(b"Marker")
    };
    let full = open(4);
    assert_eq!((exact_marker(&full), marker(&full, 4)), (Some(7), None));
    assert!(full.objects_left_out_at_limit());
    let with_room = open(5);
    assert_eq!((exact_marker(&with_room), marker(&with_room, 4)), (Some(7), Some(7)));
    assert!(!with_room.objects_left_out_at_limit());
}

#[test]
fn a_rebuild_rejects_an_encryption_dictionary_left_out_at_the_entry_limit() {
    let (mut out, mut offsets) = base();
    let trailer = b"trailer\n<< /Root 1 0 R /Encrypt 4 0 R >>\n%%EOF\n";
    let mut missing = out.clone();
    missing.extend_from_slice(trailer);
    assert!(Pdf::new(missing).is_ok());

    object(&mut out, &mut offsets, 4, b"<< /Filter /Unsupported >>");
    out.extend_from_slice(trailer);

    let open = |max| Pdf::new_with_limits(out.clone(), DecodeLimits::default().with_max_xref_entries(max));
    assert!(matches!(open(3), Err(LoadPdfError::Invalid)));
    assert!(matches!(open(4), Err(LoadPdfError::Decryption(..))));
}

#[test]
fn a_lazy_rebuild_rejects_an_encryption_dictionary_left_out_at_the_entry_limit() {
    let (mut out, mut offsets) = base();
    // Object 5 is absent from the table but fills the fourth slot during the rebuild.
    marker_object(&mut out, 5, 0);
    object(&mut out, &mut offsets, 4, b"<< /Filter /Unsupported >>");
    let wrong_offset = offsets[&3];
    offsets.insert(4, wrong_offset);
    let start = table(&mut out, &offsets, "/Encrypt 4 0 R");

    let limits = |max| DecodeLimits::default().with_max_xref_entries(max);
    assert!(populate_xref_impl(&out, start, &mut XrefMap::default(), limits(4)).is_some());
    let open = |max| Pdf::new_with_limits(out.clone(), limits(max));
    assert!(matches!(open(4), Err(LoadPdfError::Invalid)));
    assert!(matches!(open(5), Err(LoadPdfError::Decryption(..))));
}

#[test]
fn a_cut_off_update_past_the_page_tree_limit_rejects_the_load() {
    let (mut out, mut offsets) = base();
    table(&mut out, &offsets, "");
    let limits = DecodeLimits::default().with_max_page_tree_entries(2);
    assert_eq!(Pdf::new_with_limits(out.clone(), limits).unwrap().pages().len(), 1);

    object(&mut out, &mut offsets, 2, b"<< /Type /Pages /Count 3 /Kids [3 0 R 4 0 R 5 0 R] >>");
    for n in 4..=5 {
        object(&mut out, &mut offsets, n, b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] >>");
    }
    // The update puts the older `startxref` outside the last 4096 bytes.
    out.resize(out.len() + 4096, b' ');

    assert!(matches!(Pdf::new_with_limits(out.clone(), limits), Err(LoadPdfError::Invalid)));
    assert_eq!(Pdf::new(out).unwrap().pages().len(), 3);
}

/// Appends object stream `n` with a `<< /Marker value >>` for each of `members`.
fn marker_stream(out: &mut Vec<u8>, n: u32, members: &[(u32, usize)]) {
    let (mut header, mut body) = (String::new(), String::new());
    for (id, value) in members {
        header.push_str(&format!("{id} {} ", body.len()));
        body.push_str(&format!("<< /Marker {value} >> "));
    }
    let extra = format!("/Type /ObjStm /N {} /First {}", members.len(), header.len());
    object(out, &mut BTreeMap::new(), n, &stream(format!("{header}{body}").as_bytes(), &extra));
}

/// Opens a file without cross-reference data, which holds objects 1 to 3, object 40 in object
/// stream 10 and then `last`, with room for these five objects.
fn rebuilt_with_five_objects(last: impl FnOnce(&mut Vec<u8>)) -> Pdf {
    let (mut out, _) = base();
    marker_stream(&mut out, 10, &[(40, 1)]);
    last(&mut out);
    out.extend_from_slice(b"trailer\n<< /Root 1 0 R >>\n%%EOF\n");
    Pdf::new_with_limits(out, DecodeLimits::default().with_max_xref_entries(5)).unwrap()
}

#[test]
fn an_object_stream_past_the_entry_limit_does_not_change_the_others() {
    let pdf = rebuilt_with_five_objects(|out| marker_stream(out, 11, &[(41, 2), (40, 3)]));
    assert_eq!((marker(&pdf, 40), marker(&pdf, 41)), (Some(1), None));
    assert!(pdf.objects_left_out_at_limit());
}

#[test]
fn a_full_table_still_takes_the_later_copy_of_an_object_in_an_object_stream() {
    let pdf = rebuilt_with_five_objects(|out| marker_stream(out, 10, &[(41, 2), (40, 3)]));
    assert_eq!((marker(&pdf, 40), marker(&pdf, 41)), (Some(3), None));
    assert!(pdf.objects_left_out_at_limit());
}

#[test]
fn a_rebuilt_stream_index_does_not_read_a_different_object() {
    let pdf = rebuilt_with_five_objects(|out| marker_stream(out, 10, &[(41, 2)]));
    assert_eq!((marker(&pdf, 40), marker(&pdf, 41)), (None, None));
}

#[test]
fn cancellation_interrupts_recovered_object_stream_insertions() {
    use core::fmt::Write as _;
    use core::sync::atomic::Ordering::Relaxed;

    const MEMBERS: usize = 512;
    let mut header = String::new();
    for index in 0..MEMBERS {
        write!(header, "{} {} ", 40 + index, 2 * index).unwrap();
    }
    // Hex keeps the encoded payload a single token for the recovery scanner.
    let mut hex = String::new();
    for byte in header.bytes().chain("7 ".bytes().cycle().take(2 * MEMBERS)) {
        write!(hex, "{byte:02x}").unwrap();
    }
    hex.push('>');
    let fixture = |count| {
        let (mut out, mut offsets) = base();
        let body = format!(
            "<< /Type /ObjStm /N {count:03} /First {} /Length {} /Filter /ASCIIHexDecode >>\nstream\n{hex}\nendstream",
            header.len(),
            hex.len(),
        );
        object(&mut out, &mut offsets, 10, body.as_bytes());
        out
    };
    let rebuild = |count, control| {
        fallback_controlled(fixture(count).into(), b"", DecodeLimits::default(), Some(control))
    };
    let (control, polls) = crate::cancel::stop_at(usize::MAX);
    assert_eq!(rebuild(0, control).unwrap().len(), 4);
    let outside = polls.load(Relaxed);
    assert!(outside < MEMBERS);
    let (control, _) = crate::cancel::stop_at(usize::MAX);
    assert_eq!(rebuild(MEMBERS, control).unwrap().len(), 4 + MEMBERS);

    // Without insertion polls, the full stream adds only one poll per index pair and the
    // index reader's initial checkpoint. The next poll falls within the MEMBERS insertion
    // polls because fewer than MEMBERS baseline polls can follow the loop.
    let stop = outside + MEMBERS + 2;
    let (control, polls) = crate::cancel::stop_at(stop);
    assert!(matches!(rebuild(MEMBERS, control), Err(XRefError::Unknown)));
    assert_eq!(polls.load(Relaxed), stop);
}

#[test]
fn a_hybrid_files_stream_comes_after_its_table_and_before_older_sections() {
    let (mut out, offsets) = base();
    let mut rows: Vec<_> = offsets.into_iter().collect();
    // Objects 5 to 7 are in the oldest section, 5 and 6 in the stream, and 5 in the newest table.
    rows.extend((5..8).map(|n| (n, marker_object(&mut out, n, 1))));
    let oldest = section(&mut out, &rows, "");
    let in_stream = [5, 6].map(|n| marker_object(&mut out, n, 2));
    let data: Vec<u8> = in_stream.iter().flat_map(|at| [&[1][..], &u32::try_from(*at).unwrap().to_be_bytes()].concat()).collect();
    let stream_at = out.len();
    object(&mut out, &mut BTreeMap::new(), 9, &stream(&data, "/Type /XRef /Size 20 /Index [5 2] /W [1 4 0]"));
    let own = marker_object(&mut out, 5, 3);
    let newest = section(&mut out, &[(5, own)], &format!("/Prev {oldest} /XRefStm {stream_at}"));
    out.extend_from_slice(format!("startxref\n{newest}\n%%EOF\n").as_bytes());

    assert!(root_xref(out.clone().into(), b"", DecodeLimits::default()).is_ok());
    let pdf = Pdf::new(out).unwrap();
    assert_eq!([5, 6, 7].map(|n| marker(&pdf, n)), [Some(3), Some(2), Some(1)]);
}

#[test]
fn ordinary_stream_expansion_is_document_local_and_keeps_caller_budget() {
    let bytes = ordinary_stream_pdf();
    let low = Pdf::new_with_limits(bytes.clone(), DecodeLimits::default().with_max_decoded_stream(32)).unwrap();
    let normal = Pdf::new(bytes).unwrap();
    let low_stream = low.xref().get::<Stream<'_>>(ObjectIdentifier::new(4, 0)).unwrap();
    let normal_stream = normal.xref().get::<Stream<'_>>(ObjectIdentifier::new(4, 0)).unwrap();
    assert!(low_stream.raw_data().len() < 32, "the compressed input itself fits");
    assert_eq!(low_stream.decoded().unwrap().as_ref(), &[b'A'; 32]);
    assert_eq!(normal_stream.decoded().unwrap().as_ref(), &[b'A'; 512]);
    assert_eq!(low_stream.decoded_within(7).unwrap().len(), 7);
    let (data, incomplete) = low_stream.decoded_raw_within(low_stream.raw_data(), 7).unwrap();
    assert_eq!(data.len(), 7);
    assert!(incomplete, "the caller's budget cut the data");
    // A second document or a clone of its xref cannot mutate the first document's limit.
    assert_eq!(low.decode_limits().max_decoded_stream(), 32);
    assert_eq!(normal.decode_limits(), DecodeLimits::default());
    assert_eq!(low.xref().clone().decode_limits(), low.decode_limits());
}

#[test]
fn uncanceled_open_preserves_stream_limits_and_repair_results() {
    let cancel = crate::Cancellation::new(|| false);
    for input in [ordinary_stream_pdf(), object_stream_pdf(false).0, object_stream_pdf(true).0] {
        for cap in [0, 32, 512, MAX_DECODED_STREAM] {
            let limits = DecodeLimits::default().with_max_decoded_stream(cap);
            let normal = Pdf::new_with_limits(input.clone(), limits);
            let controlled = Pdf::new_with_password_limits_and_cancel(input.clone(), "", limits, &cancel);
            match (normal, controlled) {
                (Ok(normal), Ok(controlled)) => {
                    assert_eq!(controlled.decode_limits(), normal.decode_limits());
                    assert_eq!(controlled.pages().len(), normal.pages().len());
                    for object in [40, 41] {
                        assert_eq!(marker(&controlled, object), marker(&normal, object));
                    }
                    let stream = |pdf: &Pdf| {
                        pdf.xref().get::<Stream<'_>>(ObjectIdentifier::new(4, 0)).map(|s| {
                            s.decoded().map(|bytes| bytes.into_owned()).map_err(|e| format!("{e:?}"))
                        })
                    };
                    assert_eq!(stream(&controlled), stream(&normal));
                }
                (Err(expected), Err(crate::CancellableLoadError::Load(actual))) => assert_eq!(actual, expected),
                _ => panic!("an uncanceled constructor changed the loading result"),
            }
        }
    }
}

#[test]
fn final_known_size_images_keep_their_distinct_pixel_budget() {
    let limits = DecodeLimits::default().with_max_decoded_stream(32);
    let params = ImageDecodeParams { width: 64, height: 1, bpc: Some(8), num_components: Some(1), ..Default::default() };
    assert_eq!(crate::filter::decode_limit(&params, false, limits), 32);
    assert_eq!(crate::filter::decode_limit(&params, true, limits), 128);
    assert_eq!(crate::filter::decode_limit(&ImageDecodeParams::default(), true, limits), 32);
}

/// `/Crypt` decodes nothing, so the filter that produces an image's samples has the image limit and
/// the image's rows wherever `/Crypt` stands in the chain.
#[test]
fn a_crypt_filter_does_not_change_which_filter_is_the_last() {
    let (mut out, mut offsets) = base();
    let mut image = |id, entries: &str, data: &[u8]| {
        let mut image = format!("<< /Length {} {entries} >>\nstream\n", data.len()).into_bytes();
        image.extend_from_slice(data);
        image.extend_from_slice(b"\nendstream");
        object(&mut out, &mut offsets, id, &image);
    };
    let samples: Vec<u8> = (0..16).collect();
    let run = run_length(&samples);
    // One stored Flate block of two rows without the tags that the predictor asks for.
    let mut stored = Vec::from([1, 16, 0, !16, !0]);
    stored.extend_from_slice(&samples);
    let predictor = "<< /Predictor 15 /Columns 8 >>";
    image(4, "/Filter /RunLengthDecode", &run);
    image(5, "/Filter [/RunLengthDecode /Crypt]", &run);
    image(6, "/Filter [/Crypt /RunLengthDecode]", &run);
    image(7, "/Filter [/Crypt /RunLengthDecode /Crypt /Crypt]", &run);
    image(8, &format!("/Filter /FlateDecode /DecodeParms {predictor}"), &stored);
    image(9, &format!("/Filter [/FlateDecode /Crypt] /DecodeParms [{predictor} null]"), &stored);
    image(10, &format!("/Filter [/Crypt /FlateDecode] /DecodeParms [null {predictor}]"), &stored);
    image(11, "/Filter [/Crypt]", &samples);
    table(&mut out, &offsets, "");
    let params = ImageDecodeParams { width: 8, height: 2, bpc: Some(8), num_components: Some(1), ..Default::default() };
    let decoded = |id, limits: DecodeLimits| {
        let pdf = Pdf::new_with_limits(out.clone(), limits).unwrap();
        let stream = pdf.xref().get::<Stream<'_>>(ObjectIdentifier::new(id, 0)).unwrap();
        stream.decoded_image(&params).unwrap().data.into_owned()
    };
    for id in 4..=11 {
        assert_eq!(decoded(id, DecodeLimits::default()), samples, "object {id}");
    }
    for id in 4..=7 {
        assert_eq!(decoded(id, DecodeLimits::default().with_max_decoded_image(10)), samples[..10], "object {id}");
    }
}

#[test]
fn image_limits_default_and_caller_figures() {
    let limits = DecodeLimits::default();
    assert_eq!((limits.max_decoded_image(), limits.max_image_pixels()), (1 << 30, 1 << 28));
    // An image of 31404 × 31403 RGB pixels: 2.96 GB, past the default.
    let params = ImageDecodeParams { width: 31_404, height: 31_403, bpc: Some(8), num_components: Some(3), ..Default::default() };
    assert_eq!(crate::filter::decode_limit(&params, true, limits) as u64, 1 << 30);
    let raised = limits.with_max_decoded_image(4 << 30).with_max_image_pixels(1 << 30);
    #[cfg(target_pointer_width = "64")]
    {
        assert_eq!((raised.max_decoded_image(), raised.max_image_pixels()), (4 << 30, 1 << 30));
        assert_eq!(crate::filter::decode_limit(&params, true, raised) as u64, 4 << 30);
        assert_eq!(raised.with_max_decoded_stream(32).max_decoded_image(), 4 << 30, "lowering the stream limit keeps the image limits");
        assert_eq!(limits.with_max_image_pixels(u64::MAX).max_image_pixels(), 1 << 32);
    }
    #[cfg(not(target_pointer_width = "64"))]
    assert_eq!(raised, limits, "a raise is clamped to the defaults");
    assert_eq!(raised.max_decoded_stream(), MAX_DECODED_STREAM, "the stream limit is kept");
    assert_eq!(raised.with_max_decoded_image(64).max_decoded_stream(), MAX_DECODED_STREAM);
    // A context made without a document keeps every limit it is given.
    for given in [limits, limits.with_max_decoded_stream(32), raised, limits.with_max_image_pixels(5), limits.with_image_pixels_raise(2, 1 << 20)] {
        assert_eq!(ReaderContext::dummy_with_limits(given).decode_limits(), given);
    }
    let small = ImageDecodeParams { width: 64, height: 1, bpc: Some(8), num_components: Some(1), ..Default::default() };
    assert_eq!(crate::filter::decode_limit(&small, true, limits.with_max_decoded_image(100)), 100);
}

/// The page's operators give an inline image the limits of the document, and an iterator over bytes
/// gives it the default limits until others are set. No `endstream` marks the end of its data, so
/// a raise for the data's length does not apply.
#[test]
fn inline_images_have_the_limits_of_their_document() {
    fn inline_image<'a>(mut ops: UntypedIter<'a>) -> Stream<'a> {
        while let Some(op) = ops.next() {
            if op.operator.as_ref() == b"BI" {
                return op.operands().next().cloned().and_then(Object::into_stream).expect("an inline image");
            }
        }
        panic!("no inline image")
    }
    let samples: Vec<u8> = (0..24).collect();
    let hex: String = run_length(&samples).iter().map(|b| format!("{b:02X}")).collect();
    // The second image has no filter, so its parameters give the length of its data.
    let content = format!("q BI /W 4 /H 2 /CS /RGB /BPC 8 /F [/AHx /RL] ID {hex}> EI BI /W 1 /H 1 /CS /G /BPC 8 ID x EI Q");
    let (mut out, mut offsets) = base();
    object(&mut out, &mut offsets, 3, b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Contents 4 0 R >>");
    object(&mut out, &mut offsets, 4, format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len()).as_bytes());
    table(&mut out, &offsets, "");
    let params = ImageDecodeParams { width: 4, height: 2, bpc: Some(8), num_components: Some(3), ..Default::default() };
    let decoded = |image: &Stream<'_>| image.decoded_image(&params).unwrap().data.to_vec();

    let low = DecodeLimits::default()
        .with_max_decoded_stream(1000)
        .with_max_decoded_image(10)
        .with_max_image_pixels(7);
    for limits in [DecodeLimits::default(), low, low.with_decoded_image_raise(8, 1000).with_image_pixels_raise(8, 1000)] {
        let pdf = Pdf::new_with_limits(out.clone(), limits).unwrap();
        let page = &pdf.pages()[0];
        let image = inline_image(page.operations());
        assert_eq!(image.decode_limits(), limits);
        assert_eq!(image.image_limits(), limits.for_image_data(0));
        let kept = if limits == DecodeLimits::default() { 24 } else { 10 };
        assert_eq!(decoded(&image), samples[..kept]);

        let mut typed = page.typed_operations();
        let mut images = Vec::new();
        while let Some(op) = typed.next() {
            if let TypedInstruction::InlineImage(image) = op {
                images.push((image.0.raw_data().len(), image.0.decode_limits()));
            }
        }
        assert_eq!(images, [(hex.len() + 2, limits), (1, limits)]);
    }

    let mut ops = UntypedIter::new(content.as_bytes());
    assert_eq!(ops.decode_limits(), None);
    assert_eq!(inline_image(ops.clone()).decode_limits(), DecodeLimits::default());
    ops.set_decode_limits(low);
    assert_eq!(ops.decode_limits(), Some(low));
    assert_eq!(decoded(&inline_image(ops)), samples[..10]);
}

#[test]
fn encoded_data_raises_the_image_limits_by_its_length() {
    let base = DecodeLimits::default().with_max_decoded_image(100).with_max_image_pixels(50);
    let figures = |limits: DecodeLimits, len| {
        let image = limits.for_image_data(len);
        (image.max_decoded_image(), image.max_image_pixels())
    };
    assert_eq!(figures(base, usize::MAX), (100, 50), "without a raise the length changes nothing");
    let raised = base.with_decoded_image_raise(8, 1000).with_image_pixels_raise(2, 300);
    assert_eq!((raised.max_decoded_image(), raised.max_image_pixels()), (100, 50), "the raise is for one image's data");
    assert_eq!(figures(raised, 0), (100, 50));
    assert_eq!(figures(raised, 12), (100, 50), "short data keeps the lower limits");
    assert_eq!(figures(raised, 40), (320, 80));
    assert_eq!(figures(raised, usize::MAX), (1000, 300), "long data stops at the highest limits");
    assert_eq!(raised.for_image_data(40).for_image_data(1 << 20), raised.for_image_data(40), "one image's limits are final");
    // A highest limit below the document's own does not lower it.
    assert_eq!(figures(base.with_decoded_image_raise(8, 10).with_image_pixels_raise(2, 10), 1 << 20), (100, 50));
    // The order the limits are set in does not matter.
    let other_order = DecodeLimits::default().with_image_pixels_raise(2, 300).with_decoded_image_raise(8, 1000);
    assert_eq!(other_order.with_max_image_pixels(50).with_max_decoded_image(100), raised);
    // A raise is clamped as the limits themselves are.
    let most = DecodeLimits::default().with_decoded_image_raise(u64::MAX, u64::MAX).with_image_pixels_raise(u64::MAX, u64::MAX);
    let highest = DecodeLimits::default().with_max_decoded_image(u64::MAX).with_max_image_pixels(u64::MAX);
    assert_eq!(figures(most, 2), (highest.max_decoded_image(), highest.max_image_pixels()));
}

/// One horizontal-mode row, three V0 rows, then EOFB: an all-black 8 × 4 Group 4 image.
#[cfg(feature = "images")]
const ALL_BLACK_8X4: [u8; 6] = [0x26, 0xa2, 0xfe, 0x00, 0x20, 0x02];

/// In one document, an image goes past the pixel limit only when its own data is long enough: the
/// other images, and the file's length, do not raise it. Data whose end had to be searched for may
/// hold a later object's bytes, and an ordinary read is not an image's: neither is raised.
#[cfg(feature = "images")]
#[test]
fn a_long_file_does_not_raise_the_pixel_limit_of_a_short_image() {
    let (mut out, mut offsets) = base();
    // The bytes after the end-of-block code are not decoded.
    let long = [ALL_BLACK_8X4.as_slice(), &[0xFF; 10]].concat();
    for (id, data, length) in [(4, ALL_BLACK_8X4.as_slice(), 6), (5, long.as_slice(), long.len()), (6, long.as_slice(), 1 << 20)] {
        let mut image = format!("<< /Length {length} /Filter /CCITTFaxDecode /DecodeParms << /K -1 /Columns 8 >> >>\nstream\n").into_bytes();
        image.extend_from_slice(data);
        image.extend_from_slice(b"\nendstream");
        object(&mut out, &mut offsets, id, &image);
    }
    table(&mut out, &offsets, "");
    assert!(out.len() > long.len() * 2, "the file is longer than any one image");
    let params = ImageDecodeParams { width: 8, height: 4, ..Default::default() };
    let decoded = |limits: DecodeLimits| {
        let pdf = Pdf::new_with_limits(out.clone(), limits).unwrap();
        [4, 5, 6].map(|id| {
            let stream = pdf.xref().get::<Stream<'_>>(ObjectIdentifier::new(id, 0)).unwrap();
            stream.decoded_image(&params).map(|r| r.data.len()).ok()
        })
    };
    assert_eq!(decoded(DecodeLimits::default()), [Some(32); 3]);
    let low = DecodeLimits::default().with_max_image_pixels(31);
    assert_eq!(decoded(low), [None; 3]);
    let raised = low.with_image_pixels_raise(2, 32);
    assert_eq!(decoded(raised), [None, Some(32), None]);
    assert_eq!(decoded(low.with_image_pixels_raise(6, 32)), [Some(32), Some(32), None]);

    // Without an image's size, the rows that fit the document's own limit are read.
    let ordinary = |limits: DecodeLimits| {
        let pdf = Pdf::new_with_limits(out.clone(), limits).unwrap();
        let stream = pdf.xref().get::<Stream<'_>>(ObjectIdentifier::new(5, 0)).unwrap();
        stream.decoded().unwrap().len()
    };
    assert!(ordinary(low) < 32);
    assert_eq!(ordinary(raised), ordinary(low));
}

/// A document's pixel limit reaches the CCITT decoder: an 8 × 4 Group 4 image decodes with the
/// default limit and with one of 32 pixels, and is refused with one of 31.
#[cfg(feature = "images")]
#[test]
fn a_documents_pixel_limit_reaches_the_ccitt_decoder() {
    let (mut out, mut offsets) = base();
    let mut image = format!("<< /Length {} /Filter /CCITTFaxDecode /DecodeParms << /K -1 /Columns 8 >> >>\nstream\n", ALL_BLACK_8X4.len()).into_bytes();
    image.extend_from_slice(&ALL_BLACK_8X4);
    image.extend_from_slice(b"\nendstream");
    object(&mut out, &mut offsets, 4, &image);
    table(&mut out, &offsets, "");
    let params = ImageDecodeParams { width: 8, height: 4, ..Default::default() };
    let decoded = |limits: DecodeLimits| {
        let pdf = Pdf::new_with_limits(out.clone(), limits).unwrap();
        let stream = pdf.xref().get::<Stream<'_>>(ObjectIdentifier::new(4, 0)).unwrap();
        stream.decoded_image(&params).map(|r| r.data.len()).ok()
    };
    assert_eq!(decoded(DecodeLimits::default()), Some(32));
    assert_eq!(decoded(DecodeLimits::default().with_max_image_pixels(32)), Some(32));
    assert_eq!(decoded(DecodeLimits::default().with_max_image_pixels(31)), None);
}

/// A document's pixel limit reaches the JBIG2 decoder: an embedded 8 × 4 page decodes with the
/// default limit and with one of 32 pixels, and is refused with one of 31.
#[cfg(feature = "images")]
#[test]
fn a_documents_pixel_limit_reaches_the_jbig2_decoder() {
    // A page information segment of 8 × 4 and nothing else: a blank page.
    let mut page = Vec::from([0, 0, 0, 0, 48, 0, 1, 0, 0, 0, 19, 0, 0, 0, 8, 0, 0, 0, 4]);
    page.extend_from_slice(&[0; 11]);
    let (mut out, mut offsets) = base();
    let mut image = format!("<< /Length {} /Filter /JBIG2Decode >>\nstream\n", page.len()).into_bytes();
    image.extend_from_slice(&page);
    image.extend_from_slice(b"\nendstream");
    object(&mut out, &mut offsets, 4, &image);
    table(&mut out, &offsets, "");
    let params = ImageDecodeParams { width: 8, height: 4, ..Default::default() };
    let decoded = |limits: DecodeLimits| {
        let pdf = Pdf::new_with_limits(out.clone(), limits).unwrap();
        let stream = pdf.xref().get::<Stream<'_>>(ObjectIdentifier::new(4, 0)).unwrap();
        stream.decoded_image(&params).map(|r| r.data.len()).ok()
    };
    assert_eq!(decoded(DecodeLimits::default()), Some(32));
    assert_eq!(decoded(DecodeLimits::default().with_max_image_pixels(32)), Some(32));
    assert_eq!(decoded(DecodeLimits::default().with_max_image_pixels(31)), None);
}

/// Craft patch (cut images): a limit that cuts the data of an earlier filter, or a JBIG2 image's
/// globals, cuts the image, whether or not it decodes then.
#[cfg(feature = "images")]
#[test]
fn a_cut_before_the_last_filter_is_told() {
    use crate::object::stream::DecodeCut;
    // A page information segment of 8 × 4, a blank page, then its end segment.
    let mut page = Vec::from([0, 0, 0, 0, 48, 0, 1, 0, 0, 0, 19, 0, 0, 0, 8, 0, 0, 0, 4]);
    page.extend_from_slice(&[0; 11]);
    page.extend_from_slice(&[0, 0, 0, 1, 49, 0, 1, 0, 0, 0, 0]);
    let (mut out, mut offsets) = base();
    let jbig2 = |params: &str| {
        let encoded = run_length(&page);
        let mut image = format!("<< /Length {} /Filter [/RunLengthDecode /JBIG2Decode] {params} >>\nstream\n", encoded.len()).into_bytes();
        image.extend_from_slice(&encoded);
        image.extend_from_slice(b"\nendstream");
        image
    };
    object(&mut out, &mut offsets, 4, &jbig2(""));
    object(&mut out, &mut offsets, 5, &jbig2("/DecodeParms [null << /JBIG2Globals 6 0 R >>]"));
    object(&mut out, &mut offsets, 6, &stream(&[0; 64], ""));
    // The PNG predictor's tags, then samples; the rows of an 8 × 2 image without tags are 16 bytes.
    let tagged = [[2; 9]; 2].concat();
    let mut stored = Vec::from([1, 18, 0, !18, !0]);
    stored.extend_from_slice(&tagged);
    let filtered = |data: &[u8], filter: &str, params: &str| {
        let encoded = run_length(data);
        let mut image = format!("<< /Length {} /Filter [/RunLengthDecode /{filter}] {params} >>\nstream\n", encoded.len()).into_bytes();
        image.extend_from_slice(&encoded);
        image.extend_from_slice(b"\nendstream");
        image
    };
    let png = |data: &[u8]| filtered(data, "FlateDecode", "/DecodeParms [null << /Predictor 15 /Columns 8 >>]");
    object(&mut out, &mut offsets, 7, &png(&stored));
    // Craft patch (cut images): the RunLength limit can cut trailing bytes after a complete Flate
    // stream. The length of its output still identifies the untagged rows.
    let untagged: Vec<u8> = (0..16).collect();
    let mut stored_untagged = Vec::from([1, 16, 0, !16, !0]);
    stored_untagged.extend_from_slice(&untagged);
    let flate_len = stored_untagged.len();
    stored_untagged.extend_from_slice(&[0; 4]);
    object(&mut out, &mut offsets, 8, &png(&stored_untagged));
    // Craft patch (cut images): a final fixed block with 'A' and its end code; LZW codes 256, 65,
    // and 257; one literal RunLength byte; four ASCII85 zero bytes followed by '~'; and two
    // ASCIIHex bytes, the second padded.
    let cases = [
        (9, "FlateDecode", b"\x73\x04\x00".as_slice(), 1),
        (10, "LZWDecode", b"\x80\x10\x60\x20", 1),
        (11, "RunLengthDecode", b"\x00A\x80", 1),
        (12, "ASCII85Decode", b"z~", 4),
        (13, "ASCIIHexDecode", b"414>", 2),
    ];
    for (id, filter, data, _) in cases {
        let mut padded = data.to_vec();
        padded.extend_from_slice(&[0; 2]);
        object(&mut out, &mut offsets, id, &filtered(&padded, filter, ""));
    }
    table(&mut out, &offsets, "");
    let decoded = |id, height, max| {
        let pdf = Pdf::new_with_limits(out.clone(), DecodeLimits::default().with_max_decoded_stream(max)).unwrap();
        let stream = pdf.xref().get::<Stream<'_>>(ObjectIdentifier::new(id, 0)).unwrap();
        let params = ImageDecodeParams { width: 8, height, bpc: Some(8), num_components: Some(1), ..Default::default() };
        let (image, cut) = stream.decoded_image_and_cut(&params);
        (image.ok().map(|image| image.data.into_owned()), cut)
    };
    let decoded_len = |id, height, max| {
        let (samples, cut) = decoded(id, height, max);
        (samples.map(|samples| samples.len()), cut)
    };
    assert_eq!(decoded_len(4, 4, page.len()), (Some(32), DecodeCut::None));
    assert_eq!(decoded_len(4, 4, 30), (Some(32), DecodeCut::CodecInput));
    assert_eq!(decoded_len(4, 4, 10), (None, DecodeCut::CodecInput));
    // The page fits either limit, and its globals only the higher one.
    assert_eq!(decoded_len(5, 4, 64).1, DecodeCut::None);
    assert_eq!(decoded_len(5, 4, 63).1, DecodeCut::CodecInput);
    // Cut to the 16 bytes of the image without tags, the data still has them.
    assert_eq!(decoded_len(7, 2, stored.len()), (Some(16), DecodeCut::None));
    assert_eq!(decoded(7, 2, stored.len() - 2), (Some(vec![2; 8]), DecodeCut::End));
    assert_eq!(decoded(8, 2, flate_len), (Some(untagged), DecodeCut::None));
    // Craft patch (cut images): cut after the end marker, then cut its last byte as well.
    for (id, filter, data, samples) in cases {
        let id = i32::try_from(id).unwrap();
        assert_eq!(decoded_len(id, 1, data.len()), (Some(samples), DecodeCut::None), "{filter}");
        assert_eq!(decoded_len(id, 1, data.len() - 1).1, DecodeCut::End, "{filter}");
    }
    // Craft patch (cut images): without the marker, the last digit could have had a partner.
    assert_eq!(decoded(13, 1, 4), (Some(vec![0x41, 0x40]), DecodeCut::None));
    assert_eq!(decoded(13, 1, 3), (Some(vec![0x41]), DecodeCut::End));
}

#[test]
fn object_stream_limit_applies_after_successful_root_xref() {
    let (bytes, _, _) = object_stream_pdf(false);
    // 512 permits the full 294-byte xref stream but cuts the 1052-byte object stream.
    let limits = DecodeLimits::default().with_max_decoded_stream(512);
    assert!(root_xref(bytes.clone().into(), b"", limits).is_ok());
    let low = Pdf::new_with_limits(bytes.clone(), limits).unwrap();
    let normal = Pdf::new(bytes).unwrap();
    assert_eq!(marker(&normal, 41), Some(456));
    assert_eq!(marker(&low, 40), Some(123));
    assert_eq!(marker(&low, 41), None);
}

#[test]
fn root_prev_and_hybrid_xref_streams_use_the_limit_before_xref_exists() {
    let (bytes, stream_at, offsets) = object_stream_pdf(false);
    let limits = DecodeLimits::default().with_max_decoded_stream(32);
    for via in ["root", "Prev", "XRefStm"] {
        let mut input = bytes.clone();
        if via != "root" {
            table(&mut input, &offsets, &format!("/{via} {stream_at}"));
        }
        assert!(root_xref(input.clone().into(), b"", DecodeLimits::default()).is_ok(), "{via}");
        assert!(root_xref(input.clone().into(), b"", limits).is_err(), "{via}: root decode escaped limit");
        // Best-effort open can rebuild ordinary offsets, but must retain the same limit.
        let repaired = Pdf::new_with_limits(input, limits).unwrap();
        assert_eq!(repaired.decode_limits(), limits);
        assert_eq!(marker(&repaired, 41), None, "{via}: fallback escaped limit");
    }
}

#[test]
fn lazy_xref_repair_keeps_the_document_limit() {
    let (bytes, _, _) = object_stream_pdf(true);
    let limits = DecodeLimits::default().with_max_decoded_stream(512);
    let low = Pdf::new_with_limits(bytes.clone(), limits).unwrap();
    let normal = Pdf::new(bytes).unwrap();
    assert_eq!(marker(&normal, 41), Some(456));
    assert_eq!(marker(&low, 41), None);
    low.xref().repair();
    assert_eq!(marker(&low, 41), None);
    assert_eq!(low.decode_limits(), limits);
}
