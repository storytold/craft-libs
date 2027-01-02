//! JPEG XL container metadata (ISO/IEC 18181-2): the `Exif` and `xml ` boxes.
//!
//! A JPEG XL file is either a bare codestream (`FF 0A`, no metadata) or an ISO base media file
//! that starts with the 12-byte `JXL ` signature box. Its metadata boxes may be stored as they
//! are, or wrapped in a `brob` box: the real box type followed by a Brotli stream of the payload.
//! An `Exif` payload starts with a four-byte big-endian `tiff_header_offset`: the TIFF header
//! begins that many bytes after the prefix.

use crate::container::Embedded;
use crate::cr3::{MAX_BOXES, be32, boxes};
use std::borrow::Cow;

/// The signature box every JPEG XL container starts with.
const SIGNATURE: &[u8; 12] = b"\0\0\0\x0cJXL \r\n\x87\n";

/// A decompressed `brob` payload larger than this is left out, as too large for metadata.
pub(crate) const MAX_BROB: usize = 32 << 20;

/// The per-file `brob` budget for bytes read and one maximum standard window per read error.
const MAX_BROB_TOTAL: usize = 4 * MAX_BROB;

/// The largest standard Brotli window in bytes (24 bits).
const MAX_BROTLI_WINDOW: usize = 1 << 24;

/// Whether `bytes` are a JPEG XL container (a bare codestream is not: it carries no metadata).
pub fn is_jxl_container(bytes: &[u8]) -> bool {
    bytes.starts_with(SIGNATURE)
}

/// Reads Exif and XMP blocks from a JPEG XL container, plain or inside `brob`. The first `Exif`
/// box whose offset leaves a nonempty payload supplies Exif. The first `xml ` box with valid UTF-8
/// supplies XMP. The reader checks the Exif offset and XMP encoding without parsing TIFF or XML.
/// If no readable `xml ` box has valid UTF-8, the first readable one is returned with replacement
/// characters in place of its invalid bytes.
/// A `brob` box is left out if it uses Brotli's large-window extension or exceeds the per-box or
/// remaining per-file budget. Each read error charges an extra 16 MiB against the 128 MiB per-file
/// budget.
pub fn metadata(bytes: &[u8]) -> Embedded {
    metadata_within(bytes, MAX_BROB_TOTAL)
}

/// [`metadata`] with a shared `brob_left` budget for all `brob` boxes.
fn metadata_within(bytes: &[u8], mut brob_left: usize) -> Embedded {
    let mut out = Embedded::default();
    if !is_jxl_container(bytes) {
        return out;
    }
    let mut damaged_xmp = None;
    let mut budget = MAX_BOXES;
    for b in boxes(bytes, SIGNATURE.len(), bytes.len(), &mut budget) {
        if out.exif.is_some() && out.xmp.is_some() {
            break;
        }
        let Some(payload) = bytes.get(b.body..b.end) else { break };
        let (kind, mut payload) = match &b.kind {
            b"brob" => {
                let (Some(kind), Some(stream)) = (payload.get(..4), payload.get(4..)) else { continue };
                let mut k = [0u8; 4];
                k.copy_from_slice(kind);
                if (&k == b"Exif" && out.exif.is_none()) || (&k == b"xml " && out.xmp.is_none()) {
                    let Some(data) = unbrotli(stream, &mut brob_left) else { continue };
                    (k, Cow::Owned(data))
                } else {
                    continue;
                }
            }
            k => (*k, Cow::Borrowed(payload)),
        };
        match &kind {
            b"Exif" if out.exif.is_none() => out.exif = exif_tiff(&payload).map(<[u8]>::to_vec),
            b"xml " if out.xmp.is_none() => match std::str::from_utf8(&payload) {
                Ok(packet) => out.xmp = Some(packet.trim_end_matches('\0').to_string()),
                Err(_) if damaged_xmp.is_none() => {
                    // `unbrotli` reserves the most a payload may take.
                    if let Cow::Owned(data) = &mut payload {
                        data.shrink_to_fit();
                    }
                    damaged_xmp = Some(payload);
                }
                Err(_) => {}
            },
            _ => {}
        }
    }
    if out.xmp.is_none() {
        out.xmp = damaged_xmp.map(|payload| String::from_utf8_lossy(&payload).trim_end_matches('\0').to_string());
    }
    out
}

/// The TIFF stream of an `Exif` box payload: after the four-byte prefix and the offset it holds.
/// `None` when the offset points past the payload, or at nothing.
pub(crate) fn exif_tiff(payload: &[u8]) -> Option<&[u8]> {
    let skip = be32(payload, 0).and_then(|v| usize::try_from(v).ok())?.checked_add(4)?;
    payload.get(skip..).filter(|b| !b.is_empty())
}

/// Decompress a `brob` stream like [`unbrotli`], to at most `max` bytes.
pub(crate) fn unbrotli_limit(stream: &[u8], mut max: usize) -> Option<Vec<u8>> {
    unbrotli(stream, &mut max)
}

/// Decompress a `brob` stream with a standard window and at most [`MAX_BROB`] bytes of output, or
/// `left` when that is less. Charge `left` for all bytes read, even past the cap, and one maximum
/// standard window on a read error to account for output still buffered in the decoder.
#[expect(clippy::disallowed_methods, reason = "`take` stops the read one byte past the limit")]
fn unbrotli(stream: &[u8], left: &mut usize) -> Option<Vec<u8>> {
    use std::io::Read;
    // The low seven bits mark the large-window extension.
    if stream.first().is_some_and(|first| first & 0x7f == 0x11) {
        return None;
    }
    let cap = MAX_BROB.min(*left);
    if cap == 0 {
        return None;
    }
    let limit = cap.checked_add(1)?;
    let mut out = Vec::new();
    // One reservation for all the output: a list that doubles holds a buffer of 32 MiB and one of
    // 64 MiB while it moves. Without the memory for it the list grows as it is filled.
    let _ = out.try_reserve_exact(limit);
    let read = brotli_decompressor::Decompressor::new(stream, 4096).take(u64::try_from(limit).ok()?).read_to_end(&mut out);
    *left = left.saturating_sub(out.len());
    if read.is_err() {
        *left = left.saturating_sub(MAX_BROTLI_WINDOW);
    }
    (read.is_ok() && out.len() <= cap).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::embedded;

    fn bx(kind: &[u8; 4], payload: &[u8]) -> Vec<u8> {
        let mut v = Vec::new();
        v.extend_from_slice(&u32::try_from(payload.len() + 8).unwrap().to_be_bytes());
        v.extend_from_slice(kind);
        v.extend_from_slice(payload);
        v
    }

    fn brob(kind: &[u8; 4], payload: &[u8]) -> Vec<u8> {
        use std::io::Write;
        let mut body = kind.to_vec();
        let mut w = brotli::CompressorWriter::new(&mut body, 4096, 5, 22);
        w.write_all(payload).unwrap();
        drop(w);
        bx(b"brob", &body)
    }

    /// A container whose codestream is a stand-in: the metadata reader never parses it.
    fn container(boxes: &[Vec<u8>]) -> Vec<u8> {
        let mut v = SIGNATURE.to_vec();
        v.extend(bx(b"ftyp", b"jxl \0\0\0\0jxl "));
        v.extend(bx(b"jxlc", &[0xff, 0x0a, 1, 2, 3]));
        for b in boxes {
            v.extend_from_slice(b);
        }
        v
    }

    /// A little-endian TIFF with one IFD0 entry: `Make` = `m`.
    fn tiff(make: &str) -> Vec<u8> {
        let m = format!("{make}\0");
        let mut v = b"II*\0\x08\0\0\0\x01\0\x0f\x01\x02\0".to_vec();
        v.extend_from_slice(&(m.len() as u32).to_le_bytes());
        v.extend_from_slice(&26u32.to_le_bytes());
        v.extend_from_slice(&[0; 4]);
        v.extend_from_slice(m.as_bytes());
        v
    }

    fn exif_box(tiff: &[u8], offset: u32) -> Vec<u8> {
        let mut p = offset.to_be_bytes().to_vec();
        p.extend(std::iter::repeat_n(0u8, offset as usize));
        p.extend_from_slice(tiff);
        p
    }

    const XMP: &str = "<x:xmpmeta xmlns:x='adobe:ns:meta/'><rdf:RDF xmlns:rdf='http://www.w3.org/1999/02/22-rdf-syntax-ns#'><rdf:Description xmlns:dc='http://purl.org/dc/elements/1.1/'><dc:title><rdf:Alt><rdf:li xml:lang='x-default'>Golden horizon</rdf:li></rdf:Alt></dc:title></rdf:Description></rdf:RDF></x:xmpmeta>";

    #[test]
    fn plain_exif_and_xml_boxes_are_read() {
        let t = tiff("NIKON CORPORATION");
        let f = container(&[bx(b"Exif", &exif_box(&t, 0)), bx(b"xml ", XMP.as_bytes())]);
        let e = embedded(&f);
        assert_eq!(e.exif.as_deref(), Some(t.as_slice()));
        assert_eq!(e.xmp.as_deref(), Some(XMP));
        let m = crate::extract(&f);
        assert_eq!(m.make.as_deref(), Some("NIKON CORPORATION"));
        assert_eq!(m.title.as_deref(), Some("Golden horizon"));
    }

    #[test]
    fn brotli_wrapped_boxes_are_read() {
        let t = tiff("SONY");
        let f = container(&[brob(b"Exif", &exif_box(&t, 0)), brob(b"xml ", XMP.as_bytes())]);
        let e = embedded(&f);
        assert_eq!(e.exif.as_deref(), Some(t.as_slice()));
        assert_eq!(e.xmp.as_deref(), Some(XMP));
    }

    #[test]
    fn compressed_exif_counts_against_the_budget_for_compressed_xmp() {
        let tiff = tiff("SONY");
        let exif = exif_box(&tiff, 0);
        let f = container(&[brob(b"Exif", &exif), brob(b"xml ", XMP.as_bytes())]);
        let limit = exif.len() + XMP.len();
        assert_eq!(metadata_within(&f, limit).xmp.as_deref(), Some(XMP));
        let limited = metadata_within(&f, limit - 1);
        assert_eq!(limited.exif.as_deref(), Some(tiff.as_slice()));
        assert_eq!(limited.xmp, None);
    }

    /// The `Exif` prefix is an offset to the TIFF header, not always 0.
    #[test]
    fn the_tiff_header_offset_is_honoured() {
        let t = tiff("Canon");
        let f = container(&[bx(b"Exif", &exif_box(&t, 6))]);
        assert_eq!(embedded(&f).exif.as_deref(), Some(t.as_slice()));
        assert_eq!(crate::extract(&f).make.as_deref(), Some("Canon"));
        // an offset past the payload yields nothing
        let f = container(&[bx(b"Exif", &[0, 0, 0, 100, 1, 2, 3, 4])]);
        assert_eq!(embedded(&f).exif, None);
        assert_eq!(exif_tiff(&[0, 0, 1, 0, 1, 2, 3]), None);
        assert_eq!(exif_tiff(&[0, 0]), None);
    }

    #[test]
    fn the_first_of_each_box_wins_and_the_bare_codestream_has_none() {
        let (a, b) = (tiff("A"), tiff("B"));
        let f = container(&[bx(b"Exif", &exif_box(&a, 0)), bx(b"Exif", &exif_box(&b, 0)), bx(b"xml ", b"<one/>"), bx(b"xml ", b"<two/>")]);
        let e = embedded(&f);
        assert_eq!(e.exif.as_deref(), Some(a.as_slice()));
        assert_eq!(e.xmp.as_deref(), Some("<one/>"));
        assert_eq!(embedded(&[0xff, 0x0a, 1, 2, 3, 4]), Embedded::default());
        assert!(!is_jxl_container(b"\0\0\0\x0cJXL \r\n\x87"));
    }

    #[test]
    fn a_valid_xml_box_wins_over_an_earlier_damaged_one() {
        let xmp = |boxes: &[Vec<u8>]| embedded(&container(boxes)).xmp;
        for damaged in [bx(b"xml ", b"<a\xff/>\0"), brob(b"xml ", b"<a\xff/>\0")] {
            for valid in [bx(b"xml ", b"<b/>\0"), brob(b"xml ", b"<b/>\0")] {
                assert_eq!(xmp(&[damaged.clone(), valid]).as_deref(), Some("<b/>"));
            }
            assert_eq!(xmp(&[damaged, bx(b"xml ", b"<b\xff/>")]).as_deref(), Some("<a\u{fffd}/>"));
        }
    }

    /// Refused payloads count too, so a file of damaged boxes can't make the reader decompress them all.
    #[test]
    fn all_brob_boxes_share_one_limit() {
        let damaged = brob(b"xml ", b"<a\xff/>");
        let valid = brob(b"xml ", b"<b/>");
        let xmp = |boxes: &[Vec<u8>], left| metadata_within(&container(boxes), left).xmp;
        assert_eq!(xmp(&[damaged.clone(), valid.clone()], 9).as_deref(), Some("<b/>"));
        assert_eq!(xmp(&[damaged.clone(), valid.clone()], 8).as_deref(), Some("<a\u{fffd}/>"));
        assert_eq!(xmp(&[damaged, bx(b"xml ", b"<b/>")], 5).as_deref(), Some("<b/>"), "a plain box is not decompressed");
        // A stream without its last byte. The size and the two kinds before the stream are 12 bytes.
        let noise: Vec<u8> = (0..100_000u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 24) as u8).collect();
        let whole = brob(b"xml ", &noise);
        let truncated = &whole[12..whole.len() - 1];
        let mut left = MAX_BROB_TOTAL;
        assert_eq!(unbrotli(truncated, &mut left), None);
        assert!(MAX_BROB_TOTAL - left >= MAX_BROTLI_WINDOW);

        let damaged = bx(b"brob", &whole[8..whole.len() - 1]);
        let windows = MAX_BROB_TOTAL / MAX_BROTLI_WINDOW;
        let mut boxes = vec![damaged.clone(); windows - 1];
        boxes.push(valid);
        assert_eq!(metadata(&container(&boxes)).xmp.as_deref(), Some("<b/>"));
        boxes.insert(windows - 1, damaged);
        assert_eq!(metadata(&container(&boxes)).xmp, None);
    }

    #[test]
    fn brob_with_large_window_extension_is_left_out() {
        // Each stream stores the same XML in an uncompressed meta-block.
        let normal = bx(b"brob", b"xml \x30\x00\x10<z/>\x03");
        let max_standard = bx(b"brob", b"xml \x8f\x01\x80<z/>\x03");
        assert_eq!(embedded(&container(&[normal])).xmp.as_deref(), Some("<z/>"));
        assert_eq!(embedded(&container(&[max_standard])).xmp.as_deref(), Some("<z/>"));
        // The extension with a window of 24 bits and of 25 bits. The box after it is read.
        for stream in [b"xml \x11\x18\x06\x00\x02<z/>\x03", b"xml \x11\x19\x06\x00\x02<z/>\x03"] {
            let file = container(&[bx(b"brob", stream), bx(b"xml ", b"<next/>")]);
            assert_eq!(embedded(&file).xmp.as_deref(), Some("<next/>"));
        }
    }

    /// Counts what the memory test measures.
    #[cfg(target_os = "linux")]
    #[global_allocator]
    static ALLOCATOR: craft_testkit::peak_memory::PeakAlloc = craft_testkit::peak_memory::PeakAlloc;

    /// A payload at the cap and one past it take the cap once, the 4 MiB window of the stream and 1 MiB
    /// for the rest.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_brob_payload_takes_the_memory_of_the_cap_once() {
        use craft_testkit::peak_memory;
        peak_memory::isolated("jxl::tests::a_brob_payload_takes_the_memory_of_the_cap_once", || {
            for (len, read) in [(MAX_BROB, Some(MAX_BROB)), (MAX_BROB + 1, None)] {
                let file = brob(b"xml ", &vec![0u8; len]);
                // After the size, the kind of the box and the kind of the payload.
                let mut left = MAX_BROB_TOTAL;
                let (payload, grown) = peak_memory::growth(|| unbrotli(&file[12..], &mut left));
                assert_eq!(payload.map(|p| p.len()), read);
                assert!(grown < (MAX_BROB as u64) + (5 << 20), "unpacking {len} bytes raised the peak by {grown} bytes");
            }
        });
    }

    #[test]
    fn broken_files_yield_nothing_without_panicking() {
        let t = tiff("X");
        let good = container(&[brob(b"Exif", &exif_box(&t, 0)), bx(b"xml ", XMP.as_bytes())]);
        for n in 0..good.len() {
            let _ = embedded(&good[..n]);
        }
        // a box that claims more than the file holds, a zero size, a 64-bit size and junk Brotli
        let mut huge = bx(b"Exif", &exif_box(&t, 0));
        huge[..4].copy_from_slice(&u32::MAX.to_be_bytes());
        assert_eq!(embedded(&container(&[huge])), Embedded::default());
        let mut zero = bx(b"xml ", b"<z/>");
        zero[..4].copy_from_slice(&[0; 4]);
        assert_eq!(embedded(&container(&[zero])).xmp.as_deref(), Some("<z/>"));
        let mut large = vec![0, 0, 0, 1];
        large.extend_from_slice(b"xml ");
        large.extend_from_slice(&(8u64 + 8 + 4).to_be_bytes());
        large.extend_from_slice(b"<l/>");
        assert_eq!(embedded(&container(&[large])).xmp.as_deref(), Some("<l/>"));
        assert_eq!(embedded(&container(&[bx(b"brob", b"Exif\x01\x02\x03\x04\x05"), bx(b"brob", b"xm")])), Embedded::default());
        // a brob that inflates past the cap is left out
        let big = vec![0u8; MAX_BROB + 1];
        assert_eq!(embedded(&container(&[brob(b"xml ", &big)])), Embedded::default());
    }
}
